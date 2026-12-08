//! Private presenter listener. It is never mounted on the public router.
use crate::{game::Handle, protocol::Half};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;

#[derive(Clone)]
struct Admin {
    handle: Handle,
    token: String,
    port: u16,
}

pub fn router(handle: Handle, token: String, port: u16) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/api/status", post(status))
        .route("/api/action", post(action))
        .with_state(Admin {
            handle,
            token,
            port,
        })
}

fn valid_host(headers: &HeaderMap, state: &Admin) -> bool {
    let host = headers.get("host").and_then(|v| v.to_str().ok());
    host == Some(format!("127.0.0.1:{}", state.port).as_str())
        || host == Some(format!("localhost:{}", state.port).as_str())
}
fn authorized(headers: &HeaderMap, state: &Admin) -> bool {
    let host = headers.get("host").and_then(|v| v.to_str().ok());
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    valid_host(headers, state)
        && host.is_some_and(|h| origin == Some(format!("http://{h}").as_str()))
        && headers.get("x-admin-token").and_then(|v| v.to_str().ok()) == Some(state.token.as_str())
}
async fn page(State(state): State<Admin>, headers: HeaderMap) -> impl IntoResponse {
    if !valid_host(&headers, &state) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ([(axum::http::header::CACHE_CONTROL, "no-store"), (axum::http::header::CONTENT_SECURITY_POLICY, "default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors 'none'")], Html(include_str!("../admin.html"))).into_response()
}
async fn status(State(state): State<Admin>, headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers, &state) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.handle.status().await {
        Ok(s) => Json(s).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Assign { session: u64, half: Half },
    Remove { half: Half },
    Start,
    Reset,
}
async fn action(
    State(state): State<Admin>,
    headers: HeaderMap,
    Json(action): Json<Action>,
) -> impl IntoResponse {
    if !authorized(&headers, &state) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let result = match action {
        Action::Assign { session, half } => state.handle.assign(session, half).await,
        Action::Remove { half } => state.handle.remove(half).await.map(|_| ()),
        Action::Start => state.handle.start().await,
        Action::Reset => state.handle.reset().await,
    };
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}
