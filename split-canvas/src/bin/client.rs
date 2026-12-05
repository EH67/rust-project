use eframe::egui;
use futures_util::StreamExt;
use std::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

struct App {
    rx: mpsc::Receiver<String>,
    points: Vec<[f32; 2]>,
    status: String,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(text) = self.rx.try_recv() {
            if let Some(status) = text.strip_prefix("status:") {
                self.status = status.to_owned();
                continue;
            }
            let mut parts = text.split(',');
            if let (Some(Ok(x)), Some(Ok(y))) = (
                parts.next().map(str::parse::<f32>),
                parts.next().map(str::parse::<f32>),
            ) {
                if x.is_finite()
                    && y.is_finite()
                    && (0.0..=1.0).contains(&x)
                    && (0.0..=1.0).contains(&y)
                {
                    self.points.push([x, y]);
                }
            }
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.label(format!("Phase 1 prototype — {}", self.status));
            ui.label("Read-only audience view. Draw in a browser window.");
            let (rect, _response) =
                ui.allocate_exact_size(egui::vec2(640.0, 480.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, egui::Color32::WHITE);
            for [x, y] in &self.points {
                ui.painter().circle_filled(
                    egui::pos2(
                        rect.left() + x * rect.width(),
                        rect.top() + y * rect.height(),
                    ),
                    3.0,
                    egui::Color32::BLACK,
                );
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

fn main() -> eframe::Result {
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "ws://127.0.0.1:8080/ws".into());
    let (incoming, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async move {
            let (socket, _) = match tokio_tungstenite::connect_async(&url).await {
                Ok(result) => result,
                Err(err) => {
                    let _ = incoming.send(format!("status:connection failed: {err}"));
                    return;
                }
            };
            let _ = incoming.send("status:connected".into());
            let mut stream = socket;
            while let Some(Ok(message)) = stream.next().await {
                if let Message::Text(text) = message {
                    let _ = incoming.send(text.to_string());
                }
            }
            let _ = incoming.send("status:disconnected".into());
        });
    });
    eframe::run_native(
        "Split Canvas prototype",
        eframe::NativeOptions::default(),
        Box::new(move |_| {
            Ok(Box::new(App {
                rx,
                points: Vec::new(),
                status: "connecting".into(),
            }))
        }),
    )
}
