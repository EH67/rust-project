//! End-to-end tests over real WebSocket connections to the game listener, on
//! the real clock. Presenter actions go through the in-process `Handle`, as the
//! local console and the Phase 8 admin page will.
use futures_util::{SinkExt, StreamExt};
use split_canvas_phase1_prototype::{
    game::{self, Config, Handle},
    net,
    protocol::{
        ClientMessage, Color, Envelope, Half, Phase, Point, ServerMessage, Stroke,
        MAX_MESSAGE_BYTES, VERSION,
    },
};
use std::time::Duration;
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message, MaybeTlsStream, WebSocketStream};

mod common;
use common::{accepted, error, replay, reveals_prompt};

const WAIT: Duration = Duration::from_secs(5);
const PROMPT: &str = "lighthouse";

async fn server(round: Duration) -> (Handle, String) {
    let mut config = Config::new(vec![PROMPT.into()]);
    config.round_duration = round;
    let handle = game::spawn(config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    let app = net::router(handle.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (handle, url)
}

struct Client {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl Client {
    async fn open(url: &str) -> Self {
        let (ws, _) = connect_async(url).await.unwrap();
        Self { ws }
    }

    async fn join(url: &str, name: &str) -> (Self, String) {
        let mut client = Self::open(url).await;
        client.send(ClientMessage::Join { name: name.into() }).await;
        match client.recv().await {
            Some(ServerMessage::Joined { token }) => (client, token),
            other => panic!("expected Joined, got {other:?}"),
        }
    }

    async fn resume(url: &str, token: &str) -> Self {
        let mut client = Self::open(url).await;
        client
            .send(ClientMessage::Resume {
                token: token.into(),
            })
            .await;
        client
    }

    async fn send_text(&mut self, text: String) {
        self.ws.send(Message::Text(text.into())).await.unwrap();
    }

    async fn send(&mut self, message: ClientMessage) {
        let envelope = Envelope {
            version: VERSION,
            message,
        };
        self.send_text(serde_json::to_string(&envelope).unwrap())
            .await;
    }

    async fn draw(&mut self, command_id: u64, x: u32) {
        let stroke = Stroke {
            start: Point { x, y: 50 },
            end: Point { x: x + 3, y: 60 },
            color: Color::Blue,
            width: 3,
        };
        self.send(ClientMessage::SubmitStroke {
            round_id: 1,
            command_id,
            stroke,
        })
        .await;
    }

    /// Next server message, or `None` once the server closes the socket.
    async fn recv(&mut self) -> Option<ServerMessage> {
        loop {
            match timeout(WAIT, self.ws.next()).await.expect("timed out") {
                Some(Ok(Message::Text(text))) => {
                    let envelope: Envelope<ServerMessage> =
                        serde_json::from_str(text.as_str()).unwrap();
                    assert_eq!(envelope.version, VERSION);
                    return Some(envelope.message);
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    /// Messages up to and including the first that matches.
    async fn until(&mut self, done: impl Fn(&ServerMessage) -> bool) -> Vec<ServerMessage> {
        let mut messages = Vec::new();
        loop {
            let message = self.recv().await.expect("socket closed early");
            let stop = done(&message);
            messages.push(message);
            if stop {
                return messages;
            }
        }
    }

    async fn closed(&mut self) -> bool {
        self.recv().await.is_none()
    }
}

fn is_ended(m: &ServerMessage) -> bool {
    matches!(m, ServerMessage::RoundEnded { .. })
}

async fn assign(handle: &Handle, name: &str, half: Half) {
    let status = handle.status().await.unwrap();
    let session = status
        .sessions
        .iter()
        .find(|s| s.name == name)
        .expect("joined")
        .session;
    handle.assign(session, half).await.unwrap();
}

#[tokio::test]
async fn audience_role_survives_resume_and_cannot_be_assigned() {
    let (handle, url) = server(Duration::from_secs(30)).await;
    let mut audience = Client::open(&url).await;
    audience.send(ClientMessage::JoinAudience).await;
    let token = match audience.recv().await {
        Some(ServerMessage::Joined { token }) => token,
        other => panic!("expected token, got {other:?}"),
    };
    let status = handle.status().await.unwrap();
    let session = status.sessions.iter().find(|s| s.audience).unwrap().session;
    assert_eq!(
        handle.assign(session, Half::Left).await,
        Err("audience cannot be assigned")
    );
    audience.ws.close(None).await.unwrap();
    let mut resumed = Client::resume(&url, &token).await;
    let messages = resumed
        .until(|m| matches!(m, ServerMessage::RoundState { .. }))
        .await;
    assert!(messages
        .iter()
        .any(|m| matches!(m, ServerMessage::Identity { name } if name == "Audience display")));
    assert_eq!(
        handle.assign(session, Half::Right).await,
        Err("audience cannot be assigned")
    );
    let (_, player_token) = Client::join(&url, "Audience display").await;
    let player = handle
        .status()
        .await
        .unwrap()
        .sessions
        .into_iter()
        .find(|s| !s.audience)
        .unwrap();
    handle.assign(player.session, Half::Left).await.unwrap();
    assert!(!player_token.is_empty());
}

#[tokio::test]
async fn delayed_reader_receives_ordered_strokes_and_can_reconnect() {
    let (handle, url) = server(Duration::from_secs(30)).await;
    let (mut left, _) = Client::join(&url, "Slow test left").await;
    let (mut right, _) = Client::join(&url, "Slow test right").await;
    let mut audience = Client::open(&url).await;
    audience.send(ClientMessage::JoinAudience).await;
    let token = match audience.recv().await {
        Some(ServerMessage::Joined { token }) => token,
        other => panic!("expected audience token, got {other:?}"),
    };
    assign(&handle, "Slow test left", Half::Left).await;
    assign(&handle, "Slow test right", Half::Right).await;
    handle.start().await.unwrap();
    left.until(|m| matches!(m, ServerMessage::Prompt { .. }))
        .await;
    right
        .until(|m| matches!(m, ServerMessage::Prompt { .. }))
        .await;
    // Leave the audience socket unread while both players send accepted strokes.
    for i in 0..10 {
        left.draw(i + 1, 20 + i as u32 * 10).await;
        right.draw(i + 1, 600 + i as u32 * 10).await;
    }
    left.until(|m| matches!(m, ServerMessage::StrokeAccepted { command_id: 10, .. }))
        .await;
    right
        .until(|m| matches!(m, ServerMessage::StrokeAccepted { command_id: 10, .. }))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let messages = audience
        .until(|m| matches!(m, ServerMessage::StrokeAccepted { sequence: 20, .. }))
        .await;
    assert_eq!(
        accepted(&messages).iter().map(|s| s.0).collect::<Vec<_>>(),
        (1..=20).collect::<Vec<_>>()
    );
    assert!(!reveals_prompt(&messages));
    assert_eq!(replay(&messages), handle.framebuffer().await.unwrap());
    audience.ws.close(None).await.unwrap();
    let mut resumed = Client::resume(&url, &token).await;
    let replayed = resumed
        .until(|m| matches!(m, ServerMessage::ReplayComplete { .. }))
        .await;
    assert_eq!(accepted(&replayed).len(), 20);
    assert_eq!(replay(&replayed), handle.framebuffer().await.unwrap());
    assert!(!reveals_prompt(&replayed));
}

#[tokio::test]
async fn reconnect_during_live_drawing_keeps_order_and_privacy() {
    let (handle, url) = server(Duration::from_secs(4)).await;
    let (mut ana, ana_token) = Client::join(&url, "Ana").await;
    let (mut ben, _) = Client::join(&url, "Ben").await;
    let (mut cam, _) = Client::join(&url, "Cam").await; // unassigned: audience
    assign(&handle, "Ana", Half::Left).await;
    assign(&handle, "Ben", Half::Right).await;
    handle.start().await.unwrap();
    let prompt = ServerMessage::Prompt {
        round_id: 1,
        text: PROMPT.into(),
    };
    assert!(ana.until(|m| *m == prompt).await.contains(&prompt));
    ben.until(|m| *m == prompt).await;

    ana.draw(1, 100).await;
    ana.until(|m| !accepted(std::slice::from_ref(m)).is_empty())
        .await;
    ana.ws.close(None).await.unwrap();

    // Ben keeps drawing while Ana reconnects.
    let drawing = tokio::spawn(async move {
        for i in 0..20 {
            ben.draw(i + 1, 600 + i as u32 * 10).await;
        }
        ben
    });
    let mut ana = Client::resume(&url, &ana_token).await;
    let mut ben = drawing.await.unwrap();
    ana.draw(2, 120).await;

    // Ana: her replay, then her live stroke, and never Ben's half.
    let ana_view = ana
        .until(|m| {
            matches!(
                m,
                ServerMessage::StrokeAccepted {
                    command_id: 2,
                    author: Half::Left,
                    ..
                }
            )
        })
        .await;
    assert!(ana_view.contains(&ServerMessage::RoundState {
        round_id: 1,
        phase: Phase::Drawing,
        half: Some(Half::Left),
    }));
    assert!(ana_view.contains(&prompt));
    let through = ana_view
        .iter()
        .find_map(|m| match m {
            ServerMessage::ReplayComplete {
                through_sequence, ..
            } => Some(*through_sequence),
            _ => None,
        })
        .expect("replay boundary");
    let ana_strokes = accepted(&ana_view);
    assert_eq!(ana_strokes.first(), Some(&(1, Half::Left)));
    assert_eq!(ana_strokes.len(), 2);
    assert!(ana_strokes[1].0 > through, "live stroke after the boundary");
    assert!(ana_strokes.iter().all(|(_, half)| *half == Half::Left));

    // Ben sees exactly his own 20 strokes, in order.
    let mut ben_strokes = Vec::new();
    while ben_strokes.len() < 20 {
        let message = ben.recv().await.expect("open");
        assert!(!matches!(
            message,
            ServerMessage::StrokeAccepted {
                author: Half::Left,
                ..
            }
        ));
        ben_strokes.extend(accepted(&[message]));
    }
    assert!(ben_strokes.windows(2).all(|w| w[0].0 < w[1].0));

    // The audience sees all 22 strokes, contiguous and in order, and no prompt.
    let mut audience = Vec::new();
    while accepted(&audience).len() < 22 {
        audience.push(cam.recv().await.expect("open"));
    }
    let sequences: Vec<u64> = accepted(&audience).iter().map(|s| s.0).collect();
    assert_eq!(sequences, (1..=22).collect::<Vec<_>>());
    assert!(!reveals_prompt(&audience));

    // At the deadline both players get the full canvas, the audience the prompt.
    let ana_end = ana.until(is_ended).await;
    assert_eq!(accepted(&ana_end).len(), 22);
    let cam_end = cam.until(is_ended).await;
    assert_eq!(
        cam_end.last(),
        Some(&ServerMessage::RoundEnded {
            round_id: 1,
            prompt: PROMPT.into(),
        })
    );
    let server = handle.framebuffer().await.unwrap();
    assert_eq!(replay(&ana_end), server);
    assert_eq!(replay(&audience), server);

    // A reconnect after the reveal restores both halves.
    ana.ws.close(None).await.unwrap();
    let mut ana = Client::resume(&url, &ana_token).await;
    let after = ana.until(is_ended).await;
    assert_eq!(accepted(&after).len(), 22);
    assert_eq!(replay(&after), server);
}

/// Token rules are tested in `tests/game.rs`; this checks what the socket sees:
/// an error, then the server closing the connection.
#[tokio::test]
async fn bad_replaced_and_removed_tokens_close_the_socket() {
    let (handle, url) = server(Duration::from_secs(60)).await;
    let mut stranger = Client::resume(&url, "0123456789abcdef").await;
    assert_eq!(stranger.recv().await, Some(error("invalid token")));
    assert!(stranger.closed().await);

    let (mut ana, token) = Client::join(&url, "Ana").await;
    let mut ana2 = Client::resume(&url, &token).await;
    ana2.until(|m| matches!(m, ServerMessage::RoundState { .. }))
        .await;
    let last = ana
        .until(|m| matches!(m, ServerMessage::Error { .. }))
        .await;
    assert_eq!(last.last(), Some(&error("replaced")));
    assert!(ana.closed().await);

    assign(&handle, "Ana", Half::Left).await;
    handle.remove(Half::Left).await.unwrap();
    let last = ana2
        .until(|m| matches!(m, ServerMessage::Error { .. }))
        .await;
    assert_eq!(last.last(), Some(&error("removed")));
    assert!(ana2.closed().await);
    let mut reclaim = Client::resume(&url, &token).await;
    assert_eq!(reclaim.recv().await, Some(error("invalid token")));
    assert!(reclaim.closed().await);
}

#[tokio::test]
async fn round_end_during_reconnect_and_late_audience_catch_up() {
    let (handle, url) = server(Duration::from_secs(2)).await;
    let (mut ana, ana_token) = Client::join(&url, "Ana").await;
    let (mut ben, _) = Client::join(&url, "Ben").await;
    assign(&handle, "Ana", Half::Left).await;
    assign(&handle, "Ben", Half::Right).await;
    handle.start().await.unwrap();
    ana.draw(1, 10).await;
    ben.draw(1, 900).await;
    ana.until(|m| matches!(m, ServerMessage::StrokeAccepted { .. }))
        .await;
    ben.until(|m| matches!(m, ServerMessage::StrokeAccepted { .. }))
        .await;

    // A late audience member gets both halves so far, without the prompt.
    let (mut late, _) = Client::join(&url, "Late").await;
    let catch_up = late
        .until(|m| matches!(m, ServerMessage::ReplayComplete { .. }))
        .await;
    assert_eq!(accepted(&catch_up), [(1, Half::Left), (2, Half::Right)]);
    assert!(!reveals_prompt(&catch_up));

    // Ana is away when the round ends, then comes back to the reveal.
    ana.ws.close(None).await.unwrap();
    late.until(is_ended).await;
    let mut ana = Client::resume(&url, &ana_token).await;
    let back = ana.until(is_ended).await;
    assert!(back.contains(&ServerMessage::RoundState {
        round_id: 1,
        phase: Phase::Ended,
        half: Some(Half::Left),
    }));
    assert_eq!(accepted(&back), [(1, Half::Left), (2, Half::Right)]);
    ana.draw(2, 20).await;
    assert_eq!(ana.recv().await, Some(error("round closed or incorrect")));
}

#[tokio::test]
async fn malformed_oversized_and_flooding_input_is_contained() {
    let (_handle, url) = server(Duration::from_secs(60)).await;

    let mut early = Client::open(&url).await;
    early.draw(1, 10).await;
    assert_eq!(early.recv().await, Some(error("join or resume first")));
    assert!(early.closed().await);

    let mut bad_name = Client::open(&url).await;
    bad_name
        .send(ClientMessage::Join {
            name: "line\nbreak".into(),
        })
        .await;
    assert_eq!(bad_name.recv().await, Some(error("invalid name")));

    let (mut ana, _) = Client::join(&url, "Ana").await;
    ana.until(|m| matches!(m, ServerMessage::RoundState { .. }))
        .await;
    ana.send_text("not json".into()).await;
    assert_eq!(ana.recv().await, Some(error("invalid message")));
    ana.send_text(r#"{"version":2,"message":{"type":"join","name":"x"}}"#.into())
        .await;
    assert_eq!(ana.recv().await, Some(error("unsupported version")));
    ana.send(ClientMessage::Join { name: "x".into() }).await;
    assert_eq!(ana.recv().await, Some(error("already joined")));
    ana.draw(1, 10).await;
    assert_eq!(ana.recv().await, Some(error("not assigned")));

    // Every message gets one reply; beyond the burst, the reply is a refusal.
    let (mut ben, _) = Client::join(&url, "Ben").await;
    ben.until(|m| matches!(m, ServerMessage::RoundState { .. }))
        .await;
    for _ in 0..300 {
        ben.send_text("{}".into()).await;
    }
    let mut limited = 0;
    for _ in 0..300 {
        match ben.recv().await.expect("open") {
            ServerMessage::Error { code } if code == "rate limited" => limited += 1,
            ServerMessage::Error { code } => assert_eq!(code, "invalid message"),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(limited >= 100, "only {limited} refused");

    // An oversized message closes the connection.
    ana.send_text("x".repeat(MAX_MESSAGE_BYTES + 1)).await;
    assert!(ana.closed().await);
}
