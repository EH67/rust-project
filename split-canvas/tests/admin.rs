use split_canvas_phase1_prototype::{
    admin,
    game::{self, Config},
    net,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn request(addr: std::net::SocketAddr, request: String) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

fn post(addr: std::net::SocketAddr, origin: &str, token: &str, path: &str, body: &str) -> String {
    format!("POST {path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nX-Admin-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

#[tokio::test]
async fn admin_requires_valid_host_origin_and_token_and_is_not_public() {
    let handle = game::spawn(Config::new(vec!["secret".into()])).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = admin::router(handle.clone(), "secret-token".into(), addr.port());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let origin = format!("http://{addr}");
    let good = post(addr, &origin, "secret-token", "/api/status", "{}");
    assert!(request(addr, good.clone())
        .await
        .starts_with("HTTP/1.1 200"));
    let localhost = format!("localhost:{}", addr.port());
    let local_origin = format!("http://{localhost}");
    let local_request = post(addr, &local_origin, "secret-token", "/api/status", "{}")
        .replace(&format!("Host: {addr}"), &format!("Host: {localhost}"));
    assert!(request(addr, local_request.clone())
        .await
        .starts_with("HTTP/1.1 200"));
    assert!(request(
        addr,
        local_request.replace(
            &format!("Origin: {local_origin}"),
            &format!("Origin: {origin}")
        )
    )
    .await
    .starts_with("HTTP/1.1 403"));
    let page = format!("GET / HTTP/1.1\r\nHost: {localhost}\r\nConnection: close\r\n\r\n");
    assert!(request(addr, page).await.starts_with("HTTP/1.1 200"));
    assert!(request(
        addr,
        post(
            addr,
            &origin,
            "wrong",
            "/api/action",
            r#"{"action":"reset"}"#
        )
    )
    .await
    .starts_with("HTTP/1.1 403"));
    assert!(request(
        addr,
        post(
            addr,
            "https://evil.example",
            "secret-token",
            "/api/action",
            r#"{"action":"reset"}"#
        )
    )
    .await
    .starts_with("HTTP/1.1 403"));
    assert!(request(
        addr,
        good.replace(&format!("Host: {addr}"), "Host: attacker.example")
    )
    .await
    .starts_with("HTTP/1.1 403"));
    assert!(request(
        addr,
        post(
            addr,
            &origin,
            "secret-token",
            "/api/action",
            r#"{"action":"start"}"#
        )
    )
    .await
    .starts_with("HTTP/1.1 400"));
    assert!(request(
        addr,
        post(
            addr,
            &origin,
            "secret-token",
            "/api/action",
            r#"{"action":"reset"}"#
        )
    )
    .await
    .starts_with("HTTP/1.1 204"));
    let public = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let public_addr = public.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(public, net::router(handle)).await.unwrap() });
    assert!(request(
        public_addr,
        post(
            public_addr,
            &origin,
            "secret-token",
            "/api/action",
            r#"{"action":"reset"}"#
        )
    )
    .await
    .starts_with("HTTP/1.1 404"));
}
