//! Game listener: the player page and the `/ws` WebSocket, carrying version-1
//! JSON envelopes between clients and the event loop.
//!
//! Everything arriving here is untrusted: this is the listener a public tunnel
//! exposes, and it has no admin route. A connection's first message must be
//! `join` or `resume`; after that only strokes are meaningful. Messages are
//! limited in size and rate, and rejections are answered with `Error`.
//!
//! Session tokens travel only inside WebSocket messages, never in URLs, cookies
//! or logs. Because a socket carries no ambient credential, a page on another
//! origin that opens one gains nothing a direct visitor would not, so the game
//! listener needs no Origin check. The admin listener (Phase 8) will.
use crate::{
    game::{Connection, Handle},
    protocol::{parse_client, ClientMessage, Envelope, ServerMessage, MAX_MESSAGE_BYTES, VERSION},
};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use futures_util::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use std::time::Duration;
use tokio::time::{timeout, Instant};

/// Time allowed between opening a socket and sending `join` or `resume`.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Sustained client messages per second, per connection.
pub const MESSAGES_PER_SECOND: f64 = 120.0;
/// Messages a connection may send in a burst before the rate applies.
pub const MESSAGE_BURST: f64 = 120.0;

/// Routes for the public game listener: `/` (player page) and `/ws`.
pub fn router(handle: Handle) -> Router {
    Router::new()
        .route("/", get(|| async { Html(include_str!("../index.html")) }))
        .route("/ws", get(upgrade))
        .with_state(handle)
}

async fn upgrade(ws: WebSocketUpgrade, State(handle): State<Handle>) -> impl IntoResponse {
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| serve(socket, handle))
}

type Sink = SplitSink<WebSocket, Message>;

async fn send(sink: &mut Sink, message: ServerMessage) -> Result<(), ()> {
    let envelope = Envelope {
        version: VERSION,
        message,
    };
    let text = serde_json::to_string(&envelope).map_err(|_| ())?;
    sink.send(Message::Text(text.into())).await.map_err(|_| ())
}

fn error(code: &str) -> ServerMessage {
    ServerMessage::Error { code: code.into() }
}

async fn serve(socket: WebSocket, handle: Handle) {
    let (mut sink, mut stream) = socket.split();
    let Some(connection) = hello(&mut sink, &mut stream, &handle).await else {
        let _ = sink.send(Message::Close(None)).await;
        return;
    };
    let Connection { id, mut outbound } = connection;
    let mut limiter = RateLimiter::new(Instant::now());
    loop {
        tokio::select! {
            message = outbound.recv() => match message {
                Some(message) => {
                    if send(&mut sink, message).await.is_err() {
                        break;
                    }
                }
                // The loop replaced, removed or dropped this connection.
                None => break,
            },
            incoming = stream.next() => {
                let reply = match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if !limiter.allow(Instant::now()) {
                            Some(error("rate limited"))
                        } else {
                            match parse_client(text.as_bytes()) {
                                Ok(message) => {
                                    if handle.send(id, message).await.is_err() {
                                        break;
                                    }
                                    None
                                }
                                Err(code) => Some(error(code)),
                            }
                        }
                    }
                    Some(Ok(Message::Binary(_))) => Some(error("invalid message")),
                    // Ping and pong are answered by the WebSocket layer.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => None,
                    // Close, end of stream, or an error such as an oversized message.
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                };
                if let Some(reply) = reply {
                    if send(&mut sink, reply).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    let _ = handle.disconnect(id).await;
    let _ = sink.send(Message::Close(None)).await;
}

/// Wait for `join` or `resume`. On failure the client gets an `Error` and the
/// caller closes the socket.
async fn hello(
    sink: &mut Sink,
    stream: &mut SplitStream<WebSocket>,
    handle: &Handle,
) -> Option<Connection> {
    let first = match timeout(HELLO_TIMEOUT, stream.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => text,
        Ok(Some(Ok(_))) => {
            let _ = send(sink, error("join or resume first")).await;
            return None;
        }
        Ok(_) => return None,
        Err(_) => {
            let _ = send(sink, error("timed out")).await;
            return None;
        }
    };
    let result = match parse_client(first.as_bytes()) {
        // The token reaches the client as the first message on its queue.
        Ok(ClientMessage::Join { name }) => handle.join(name).await.map(|(c, _)| c),
        Ok(ClientMessage::JoinAudience) => handle.join_audience().await.map(|(c, _)| c),
        Ok(ClientMessage::Resume { token }) => handle.resume(token).await,
        Ok(ClientMessage::SubmitStroke { .. }) => Err("join or resume first"),
        Err(code) => Err(code),
    };
    match result {
        Ok(connection) => Some(connection),
        Err(code) => {
            let _ = send(sink, error(code)).await;
            None
        }
    }
}

/// Token bucket: `MESSAGE_BURST` messages at once, refilled at
/// `MESSAGES_PER_SECOND`. Excess messages are answered with an error and dropped.
struct RateLimiter {
    available: f64,
    last: Instant,
}

impl RateLimiter {
    fn new(now: Instant) -> Self {
        Self {
            available: MESSAGE_BURST,
            last: now,
        }
    }

    fn allow(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.available = (self.available + elapsed * MESSAGES_PER_SECOND).min(MESSAGE_BURST);
        if self.available >= 1.0 {
            self.available -= 1.0;
            true
        } else {
            false
        }
    }
}
