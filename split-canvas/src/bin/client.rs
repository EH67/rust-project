//! Read-only audience window. It joins as an ordinary unassigned session, so the
//! server sends it both halves and reveals the prompt only when the round ends.
//! It keeps its session token in memory and resumes after a dropped connection.
//! The full audience interface (timer, layout) is Phase 8.
use eframe::egui;
use futures_util::{SinkExt, StreamExt};
use split_canvas_phase1_prototype::protocol::{
    ClientMessage, Color, Envelope, Half, Phase, ServerMessage, Stroke, HEIGHT, VERSION, WIDTH,
};
use std::{sync::mpsc, time::Duration};
use tokio_tungstenite::tungstenite::Message;

const NAME: &str = "Audience display";

enum Event {
    Status(String),
    Server(ServerMessage),
}

struct App {
    events: mpsc::Receiver<Event>,
    status: String,
    round_id: u64,
    phase: Phase,
    prompt: Option<String>,
    strokes: Vec<(Half, Stroke)>,
}

fn color(color: Color) -> egui::Color32 {
    match color {
        Color::Black => egui::Color32::BLACK,
        Color::Red => egui::Color32::from_rgb(255, 0, 0),
        Color::Blue => egui::Color32::from_rgb(0, 0, 255),
        Color::Green => egui::Color32::from_rgb(0, 128, 0),
        Color::White => egui::Color32::WHITE,
    }
}

impl App {
    fn apply(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::RoundState {
                round_id, phase, ..
            } => {
                if phase == Phase::Lobby || round_id != self.round_id {
                    self.strokes.clear();
                    self.prompt = None;
                }
                self.round_id = round_id;
                self.phase = phase;
            }
            ServerMessage::ReplayStart { .. } => self.strokes.clear(),
            ServerMessage::StrokeAccepted { author, stroke, .. } => {
                self.strokes.push((author, stroke))
            }
            ServerMessage::RoundEnded { prompt, .. } => {
                self.phase = Phase::Ended;
                self.prompt = Some(prompt);
            }
            _ => {}
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Status(status) => self.status = status,
                Event::Server(message) => self.apply(message),
            }
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            let phase = match self.phase {
                Phase::Lobby => "Waiting for the round to start",
                Phase::Drawing => "Drawing",
                Phase::Ended => "Round over",
            };
            ui.label(format!("{} — {}", self.status, phase));
            match &self.prompt {
                Some(prompt) => ui.heading(format!("The prompt was: {prompt}")),
                None => ui.label("The prompt is hidden until the round ends."),
            };
            // Scale the 1024×768 canvas to the window, keeping its aspect ratio.
            let available = ui.available_size();
            let scale = (available.x / WIDTH as f32).min(available.y / HEIGHT as f32);
            let size = egui::vec2(WIDTH as f32, HEIGHT as f32) * scale.max(0.01);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, egui::Color32::WHITE);
            let at = |x: u32, y: u32| rect.min + egui::vec2(x as f32 + 0.5, y as f32 + 0.5) * scale;
            let split = rect.left() + (WIDTH / 2) as f32 * scale;
            for (author, stroke) in &self.strokes {
                let clip = match author {
                    Half::Left => {
                        egui::Rect::from_min_max(rect.min, egui::pos2(split, rect.bottom()))
                    }
                    Half::Right => {
                        egui::Rect::from_min_max(egui::pos2(split, rect.top()), rect.max)
                    }
                };
                let painter = painter.with_clip_rect(clip);
                let (a, b) = (
                    at(stroke.start.x, stroke.start.y),
                    at(stroke.end.x, stroke.end.y),
                );
                let width = f32::from(stroke.width) * scale;
                let fill = color(stroke.color);
                painter.line_segment([a, b], egui::Stroke::new(width, fill));
                painter.circle_filled(a, width / 2.0, fill);
                painter.circle_filled(b, width / 2.0, fill);
            }
            painter.line_segment(
                [
                    egui::pos2(split, rect.top()),
                    egui::pos2(split, rect.bottom()),
                ],
                egui::Stroke::new(1.0_f32, egui::Color32::LIGHT_GRAY),
            );
        });
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

/// Connect, join once, then resume with the same token after any drop.
async fn network(url: String, events: mpsc::Sender<Event>) {
    let mut token: Option<String> = None;
    loop {
        let status = |s: &str| events.send(Event::Status(s.into())).is_ok();
        let mut socket = match tokio_tungstenite::connect_async(&url).await {
            Ok((socket, _)) => socket,
            Err(_) => {
                if !status("Cannot reach the server; retrying") {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let hello = match &token {
            Some(token) => ClientMessage::Resume {
                token: token.clone(),
            },
            None => ClientMessage::Join { name: NAME.into() },
        };
        let text = serde_json::to_string(&Envelope {
            version: VERSION,
            message: hello,
        })
        .expect("serializable message");
        if socket.send(Message::Text(text.into())).await.is_ok() {
            status("Connected");
        }
        while let Some(Ok(message)) = socket.next().await {
            let Message::Text(text) = message else {
                continue;
            };
            let Ok(envelope) = serde_json::from_str::<Envelope<ServerMessage>>(text.as_str())
            else {
                continue;
            };
            match envelope.message {
                ServerMessage::Joined { token: issued } => token = Some(issued),
                ServerMessage::Error { code } if code == "invalid token" => token = None,
                ServerMessage::Error { code } if code == "replaced" => {
                    status("Another audience window took over this session");
                    return;
                }
                message => {
                    if events.send(Event::Server(message)).is_err() {
                        return;
                    }
                }
            }
        }
        if !status("Disconnected; reconnecting") {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

fn main() -> eframe::Result {
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "ws://127.0.0.1:8080/ws".into());
    let (sender, events) = mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(network(url, sender));
    });
    eframe::run_native(
        "Split Canvas audience",
        eframe::NativeOptions::default(),
        Box::new(move |_| {
            Ok(Box::new(App {
                events,
                status: "Connecting".into(),
                round_id: 0,
                phase: Phase::Lobby,
                prompt: None,
                strokes: Vec::new(),
            }))
        }),
    )
}
