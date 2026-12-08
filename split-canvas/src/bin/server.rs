//! Game server: the public game listener on 127.0.0.1:8080 and, until the admin
//! page exists (Phase 8), a presenter console on this terminal's standard input.
use axum::{
    http::{header, StatusCode},
    response::{Html, IntoResponse},
    routing::get,
};
use split_canvas_phase1_prototype::{
    admin,
    game::{self, Config, Handle, Status},
    net,
    protocol::Half,
};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

const DEFAULT_PORT: u16 = 8080;
const DEFAULT_PROMPTS: &[&str] = &[
    "a lighthouse",
    "a cat wearing a hat",
    "a robot chef",
    "a volcano",
    "a castle on a hill",
    "a bicycle",
];
const USAGE: &str = "usage: server [--port N] [--seconds N] [--prompts FILE]
  --port N        listen on 127.0.0.1:N (default 8080; always localhost only)
  --seconds N     round length in seconds (default 90)
  --prompts FILE  one prompt per line, used in order (default: built-in list)";
const HELP: &str = "presenter commands:
  status                    list sessions, slots and the phase
  assign <session> left|right
  remove left|right         lobby only; the player must rejoin
  start                     start a round with the next prompt
  reset                     abort or finish the round, clear slots, back to lobby
  help";

fn options() -> Result<(Config, u16), String> {
    let mut config = Config::new(DEFAULT_PROMPTS.iter().map(|p| p.to_string()).collect());
    let mut port = DEFAULT_PORT;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().ok_or(format!("{arg} needs a value"))?;
        match arg.as_str() {
            "--port" => port = value.parse().map_err(|_| "invalid --port")?,
            "--seconds" => {
                let seconds: u64 = value.parse().map_err(|_| "invalid --seconds")?;
                config.round_duration = Duration::from_secs(seconds);
            }
            "--prompts" => {
                let text = std::fs::read_to_string(&value)
                    .map_err(|e| format!("cannot read {value}: {e}"))?;
                config.prompts = text
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(String::from)
                    .collect();
            }
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    Ok((config, port))
}

#[tokio::main]
async fn main() {
    let (config, port) = options().unwrap_or_else(|e| {
        eprintln!("{e}\n{USAGE}");
        std::process::exit(2);
    });
    let seconds = config.round_duration.as_secs();
    let handle = game::spawn(config).unwrap_or_else(|e| {
        eprintln!("invalid configuration: {e}");
        std::process::exit(2);
    });
    let app = net::router(handle.clone())
        .route(
            "/raster",
            get(|| async { Html(include_str!("../../raster.html")) }),
        )
        .route("/raster.wasm", get(raster_wasm));
    let address = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .unwrap_or_else(|e| {
            eprintln!("cannot listen on {address}: {e}");
            std::process::exit(1);
        });
    let admin_port = 8081;
    let admin_address = format!("127.0.0.1:{admin_port}");
    let admin_listener = tokio::net::TcpListener::bind(&admin_address)
        .await
        .unwrap_or_else(|e| {
            eprintln!("cannot listen on {admin_address}: {e}");
            std::process::exit(1)
        });
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).expect("secure random source");
    let token: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    println!("Admin page: http://localhost:{admin_port}/\nAdmin token: {token}");
    let admin_app = admin::router(handle.clone(), token, admin_port);
    tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .await
            .expect("admin serve");
    });
    println!("Game server: http://{address}/  ({seconds}-second rounds)");
    println!("Type `help` for presenter commands.");
    tokio::spawn(console(handle));
    axum::serve(listener, app).await.expect("serve");
}

async fn raster_wasm() -> impl IntoResponse {
    match tokio::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/target/wasm32-unknown-unknown/release/split_canvas_phase1_prototype.wasm"
    ))
    .await
    {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/wasm")],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            "Build the WebAssembly rasterizer first; see README.",
        )
            .into_response(),
    }
}

fn half(word: &str) -> Option<Half> {
    match word {
        "left" => Some(Half::Left),
        "right" => Some(Half::Right),
        _ => None,
    }
}

fn print_status(status: Status) {
    println!("phase {:?}, round {}", status.phase, status.round_id);
    if status.sessions.is_empty() {
        println!("  no sessions; open the page and join");
    }
    for s in status.sessions {
        let slot = match s.half {
            Some(Half::Left) => "left",
            Some(Half::Right) => "right",
            None => "-",
        };
        let link = if s.connected {
            "connected"
        } else {
            "disconnected"
        };
        // Names cannot contain control characters; escape anyway for the terminal.
        println!(
            "  #{:<3} {:<24} {:<12} {}",
            s.session,
            s.name.escape_debug(),
            link,
            slot
        );
    }
}

/// Local presenter console. Standard input is reachable only from this machine,
/// so these commands are never exposed through the game listener or a tunnel.
async fn console(handle: Handle) {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let words: Vec<&str> = line.split_whitespace().collect();
        let result = match words.as_slice() {
            [] => continue,
            ["help"] => {
                println!("{HELP}");
                continue;
            }
            ["status"] => handle.status().await.map(print_status),
            ["assign", session, side] => {
                match (session.trim_start_matches('#').parse(), half(side)) {
                    (Ok(session), Some(side)) => handle.assign(session, side).await,
                    _ => Err("usage: assign <session> left|right"),
                }
            }
            ["remove", side] => match half(side) {
                Some(side) => handle
                    .remove(side)
                    .await
                    .map(|session| println!("removed session #{session}")),
                None => Err("usage: remove left|right"),
            },
            ["start"] => handle.start().await,
            ["reset"] => handle.reset().await,
            _ => Err("unknown command; type help"),
        };
        match result {
            Ok(()) => println!("ok"),
            Err(e) => println!("error: {e}"),
        }
    }
}
