//! Read-only audience window. It joins as an ordinary unassigned session, so the
//! server sends it both halves and reveals the prompt only when the round ends.
//! It keeps its session token in memory and resumes after a dropped connection.
//! The full audience interface (timer, layout) is Phase 8.
use eframe::egui;
use futures_util::{SinkExt, StreamExt};
use split_canvas_phase1_prototype::protocol::{
    ClientMessage, Envelope, Phase, ServerMessage, HEIGHT, VERSION, WIDTH,
};
use split_canvas_phase1_prototype::rasterizer::Framebuffer;
use std::{sync::mpsc, time::Duration};
use tokio_tungstenite::tungstenite::Message;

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
    framebuffer: Framebuffer,
    texture: Option<egui::TextureHandle>,
    dirty: bool,
    deadline: Option<std::time::Instant>,
}

impl App {
    fn clear(&mut self) {
        self.framebuffer = Framebuffer::new(WIDTH, HEIGHT).expect("canvas dimensions");
        self.dirty = true;
    }
    fn apply(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::RoundState {
                round_id, phase, ..
            } => {
                if phase == Phase::Lobby || round_id != self.round_id {
                    self.clear();
                    self.prompt = None;
                }
                self.round_id = round_id;
                self.phase = phase;
            }
            ServerMessage::ReplayStart { .. } => self.clear(),
            ServerMessage::Timer {
                round_id,
                remaining_ms,
            } if round_id == self.round_id => {
                self.deadline =
                    std::time::Instant::now().checked_add(Duration::from_millis(remaining_ms));
            }
            ServerMessage::StrokeAccepted { author, stroke, .. } => {
                if self.framebuffer.apply(author, &stroke).is_ok() {
                    self.dirty = true;
                }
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
            if self.phase == Phase::Drawing {
                if let Some(deadline) = self.deadline {
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    ui.heading(format!(
                        "Time remaining: {}s",
                        (left.as_millis() + 999) / 1000
                    ));
                }
            }
            match &self.prompt {
                Some(prompt) => ui.heading(format!("The prompt was: {prompt}")),
                None => ui.label("The prompt is hidden until the round ends."),
            };
            // Scale the 1024×768 canvas to the window, keeping its aspect ratio.
            let available = ui.available_size();
            let scale = (available.x / WIDTH as f32).min(available.y / HEIGHT as f32);
            let size = egui::vec2(WIDTH as f32, HEIGHT as f32) * scale.max(0.01);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            if self.dirty || self.texture.is_none() {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [WIDTH as usize, HEIGHT as usize],
                    self.framebuffer.pixels(),
                );
                if let Some(texture) = &mut self.texture {
                    texture.set(image, egui::TextureOptions::NEAREST);
                } else {
                    self.texture =
                        Some(ctx.load_texture("canvas", image, egui::TextureOptions::NEAREST));
                }
                self.dirty = false;
            }
            if let Some(texture) = &self.texture {
                ui.painter().image(
                    texture.id(),
                    rect,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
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
            None => ClientMessage::JoinAudience,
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
                framebuffer: Framebuffer::new(WIDTH, HEIGHT).expect("canvas dimensions"),
                texture: None,
                dirty: true,
                deadline: None,
            }))
        }),
    )
}
