use axum::{
    extract::{
        ws::{Message, WebSocketUpgrade},
        State,
    },
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::broadcast;

async fn socket(
    ws: WebSocketUpgrade,
    State(tx): State<broadcast::Sender<String>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| async move {
        let (mut sink, mut stream) = socket.split();
        let mut rx = tx.subscribe();
        loop {
            tokio::select! {
                incoming = stream.next() => match incoming {
                    Some(Ok(Message::Text(text))) if text.len() <= 128 => { let _ = tx.send(text.to_string()); }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                },
                outgoing = rx.recv() => match outgoing {
                    Ok(text) => if sink.send(Message::Text(text.into())).await.is_err() { break; },
                    Err(_) => break,
                }
            }
        }
    })
}

#[tokio::main]
async fn main() {
    let (tx, _) = broadcast::channel(256);
    let app = Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../../index.html")) }),
        )
        .route(
            "/raster",
            get(|| async { Html(include_str!("../../raster.html")) }),
        )
        .route(
            "/raster.wasm",
            get(|| async {
                match tokio::fs::read(
                    "target/wasm32-unknown-unknown/release/split_canvas_phase1_prototype.wasm",
                )
                .await
                {
                    Ok(bytes) => (
                        axum::http::StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/wasm")],
                        bytes,
                    )
                        .into_response(),
                    Err(_) => (
                        axum::http::StatusCode::NOT_FOUND,
                        "Build the WebAssembly rasterizer first; see README.",
                    )
                        .into_response(),
                }
            }),
        )
        .route("/ws", get(socket))
        .with_state(tx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080")
        .await
        .expect("bind server");
    println!("Browser prototype: http://127.0.0.1:8080/");
    axum::serve(listener, app).await.expect("serve");
}
