//! Event-loop tests on a paused Tokio clock: time moves only when a test advances
//! it, or when every task is idle and the loop is waiting for its deadline timer.
use split_canvas_phase1_prototype::{
    game::{spawn, Config, Connection, Handle, SessionToken, Status, MAX_SESSIONS},
    protocol::{ClientMessage, Color, Half, Phase, Point, ServerMessage, Stroke, HEIGHT, WIDTH},
    rasterizer::Framebuffer,
};
use std::time::Duration;
use tokio::time::advance;

const ROUND: Duration = Duration::from_secs(90);

fn config() -> Config {
    Config::new(vec!["cat".into(), "dog".into()])
}

fn stroke(x: u32, color: Color) -> Stroke {
    Stroke {
        start: Point { x, y: 100 },
        end: Point { x: x + 5, y: 120 },
        color,
        width: 4,
    }
}

fn submit(round_id: u64, command_id: u64, stroke: Stroke) -> ClientMessage {
    ClientMessage::SubmitStroke {
        round_id,
        command_id,
        stroke,
    }
}

fn error(code: &str) -> ServerMessage {
    ServerMessage::Error { code: code.into() }
}

fn drain(connection: &mut Connection) -> Vec<ServerMessage> {
    let mut messages = Vec::new();
    while let Ok(message) = connection.outbound.try_recv() {
        messages.push(message);
    }
    messages
}

fn accepted(messages: &[ServerMessage]) -> Vec<(u64, Half)> {
    messages
        .iter()
        .filter_map(|m| match m {
            ServerMessage::StrokeAccepted {
                sequence, author, ..
            } => Some((*sequence, *author)),
            _ => None,
        })
        .collect()
}

fn reveals_prompt(messages: &[ServerMessage]) -> bool {
    messages.iter().any(|m| {
        matches!(
            m,
            ServerMessage::Prompt { .. } | ServerMessage::RoundEnded { .. }
        )
    })
}

fn blank() -> Framebuffer {
    Framebuffer::new(WIDTH, HEIGHT).unwrap()
}

/// What a client would draw from its messages, clearing at each replay.
fn replay(messages: &[ServerMessage]) -> Framebuffer {
    let mut framebuffer = blank();
    for message in messages {
        match message {
            ServerMessage::ReplayStart { .. } => framebuffer = blank(),
            ServerMessage::StrokeAccepted { author, stroke, .. } => {
                framebuffer.apply(*author, stroke).unwrap()
            }
            _ => {}
        }
    }
    framebuffer
}

/// Status is answered in order, so every earlier command has been processed.
async fn sync(handle: &Handle) -> Status {
    handle.status().await.unwrap()
}

struct Game {
    handle: Handle,
    left: Connection,
    right: Connection,
    audience: Connection,
    left_token: SessionToken,
}

impl Game {
    async fn lobby(config: Config) -> Self {
        let handle = spawn(config).unwrap();
        let (left, left_token) = handle.join("Ana".into()).await.unwrap();
        let (right, _) = handle.join("Ben".into()).await.unwrap();
        let (audience, _) = handle.join("Cam".into()).await.unwrap();
        handle.assign(left.id.session(), Half::Left).await.unwrap();
        handle
            .assign(right.id.session(), Half::Right)
            .await
            .unwrap();
        Self {
            handle,
            left,
            right,
            audience,
            left_token,
        }
    }

    async fn started(config: Config) -> Self {
        let game = Self::lobby(config).await;
        game.handle.start().await.unwrap();
        game
    }

    fn left_token(&self) -> String {
        self.left_token.as_str().to_owned()
    }

    fn drain_all(&mut self) {
        drain(&mut self.left);
        drain(&mut self.right);
        drain(&mut self.audience);
    }
}

#[tokio::test(start_paused = true)]
async fn complete_round_is_private_until_the_deadline_reveals_it() {
    let mut g = Game::started(config()).await;
    let prompt = ServerMessage::Prompt {
        round_id: 1,
        text: "cat".into(),
    };
    let left_start = drain(&mut g.left);
    assert!(left_start.contains(&ServerMessage::RoundState {
        round_id: 1,
        phase: Phase::Drawing,
        half: Some(Half::Left),
    }));
    assert!(left_start.contains(&prompt));
    assert!(drain(&mut g.right).contains(&prompt));
    assert!(!reveals_prompt(&drain(&mut g.audience)));
    assert_eq!(g.handle.remove(Half::Left).await, Err("not lobby"));

    let (l, r) = (g.left.id, g.right.id);
    g.handle
        .send(l, submit(1, 1, stroke(100, Color::Red)))
        .await
        .unwrap();
    g.handle
        .send(r, submit(1, 1, stroke(700, Color::Blue)))
        .await
        .unwrap();
    g.handle
        .send(l, submit(1, 2, stroke(102, Color::Black)))
        .await
        .unwrap();
    sync(&g.handle).await;

    // Players see only their own half; the audience sees both, in order.
    assert_eq!(
        accepted(&drain(&mut g.left)),
        [(1, Half::Left), (3, Half::Left)]
    );
    assert_eq!(accepted(&drain(&mut g.right)), [(2, Half::Right)]);
    let audience_live = drain(&mut g.audience);
    let all = [(1, Half::Left), (2, Half::Right), (3, Half::Left)];
    assert_eq!(accepted(&audience_live), all);
    assert!(!reveals_prompt(&audience_live));

    advance(ROUND).await;
    assert_eq!(sync(&g.handle).await.phase, Phase::Ended);
    let left_end = drain(&mut g.left);
    assert_eq!(
        left_end.first(),
        Some(&ServerMessage::ReplayStart { round_id: 1 })
    );
    assert_eq!(accepted(&left_end), all);
    let ended = ServerMessage::RoundEnded {
        round_id: 1,
        prompt: "cat".into(),
    };
    assert_eq!(left_end.last(), Some(&ended));
    assert_eq!(drain(&mut g.audience), [ended]);

    // The server canvas matches what both kinds of client reconstruct.
    let server = g.handle.framebuffer().await.unwrap();
    assert_ne!(server, blank());
    assert_eq!(server, replay(&audience_live));
    assert_eq!(server, replay(&left_end));
    assert_eq!(server, replay(&drain(&mut g.right)));
}

#[tokio::test(start_paused = true)]
async fn deadline_fires_without_any_traffic() {
    let mut g = Game::started(config()).await;
    g.drain_all();
    let started = tokio::time::Instant::now();
    // No more commands: only the loop's own timer can end the round. The outer
    // timeout turns a missing timer into a failure instead of a hang.
    let ended = tokio::time::timeout(ROUND * 2, async {
        loop {
            match g.audience.outbound.recv().await {
                Some(ServerMessage::RoundEnded { prompt, .. }) => break prompt,
                Some(_) => {}
                None => panic!("audience queue closed"),
            }
        }
    });
    let prompt = ended.await.expect("round did not end on its own");
    assert_eq!(prompt, "cat");
    assert_eq!(started.elapsed(), ROUND);
}

#[tokio::test(start_paused = true)]
async fn stroke_processed_at_the_deadline_is_rejected_even_if_queued_earlier() {
    let mut g = Game::started(config()).await;
    g.drain_all();
    advance(ROUND - Duration::from_millis(1)).await;
    let l = g.left.id;
    g.handle
        .send(l, submit(1, 1, stroke(10, Color::Red)))
        .await
        .unwrap();
    sync(&g.handle).await;
    assert_eq!(accepted(&drain(&mut g.left)), [(1, Half::Left)]);

    // Queued 1 ms before the deadline; the loop runs only after the clock moves.
    g.handle
        .send(l, submit(1, 2, stroke(20, Color::Red)))
        .await
        .unwrap();
    advance(Duration::from_millis(1)).await;
    assert_eq!(sync(&g.handle).await.phase, Phase::Ended);
    let messages = drain(&mut g.left);
    assert_eq!(accepted(&messages), [(1, Half::Left)], "only the replay");
    assert_eq!(messages.last(), Some(&error("round closed or incorrect")));
}

#[tokio::test(start_paused = true)]
async fn reset_aborts_without_reveal_and_cancels_the_timer() {
    let mut g = Game::started(config()).await;
    let l = g.left.id;
    g.handle
        .send(l, submit(1, 1, stroke(10, Color::Red)))
        .await
        .unwrap();
    sync(&g.handle).await;
    g.drain_all();

    g.handle.reset().await.unwrap();
    let lobby = ServerMessage::RoundState {
        round_id: 1,
        phase: Phase::Lobby,
        half: None,
    };
    for connection in [&mut g.left, &mut g.right, &mut g.audience] {
        assert_eq!(drain(connection), std::slice::from_ref(&lobby));
    }
    assert_eq!(g.handle.framebuffer().await.unwrap(), blank());

    // A late stroke from the aborted round, and the old deadline, do nothing.
    g.handle
        .send(l, submit(1, 2, stroke(10, Color::Red)))
        .await
        .unwrap();
    advance(ROUND * 2).await;
    assert_eq!(sync(&g.handle).await.phase, Phase::Lobby);
    assert_eq!(drain(&mut g.left), [error("not assigned")]);
    assert!(drain(&mut g.audience).is_empty());
    assert_eq!(g.handle.framebuffer().await.unwrap(), blank());

    // Reset cleared the slots; the next round needs new assignments and prompt.
    assert_eq!(g.handle.start().await, Err("players not connected"));
    g.handle.assign(l.session(), Half::Left).await.unwrap();
    g.handle
        .assign(g.right.id.session(), Half::Right)
        .await
        .unwrap();
    g.handle.start().await.unwrap();
    assert!(drain(&mut g.left).contains(&ServerMessage::Prompt {
        round_id: 2,
        text: "dog".into(),
    }));
    g.handle
        .send(l, submit(1, 3, stroke(10, Color::Red)))
        .await
        .unwrap();
    sync(&g.handle).await;
    assert_eq!(drain(&mut g.left), [error("round closed or incorrect")]);
}

#[tokio::test(start_paused = true)]
async fn start_requires_both_players_and_keeps_a_disconnected_slot() {
    let mut g = Game::lobby(config()).await;
    g.handle.disconnect(g.right.id).await.unwrap();
    assert_eq!(g.handle.start().await, Err("players not connected"));
    let status = sync(&g.handle).await;
    assert_eq!(status.phase, Phase::Lobby);
    let right = &status.sessions[1];
    assert_eq!(
        (right.name.as_str(), right.connected, right.half),
        ("Ben", false, Some(Half::Right))
    );
    assert!(
        g.right.outbound.recv().await.is_some(),
        "queued lobby state"
    );
}

#[tokio::test(start_paused = true)]
async fn stale_connections_and_duplicate_commands_are_rejected() {
    let mut g = Game::started(config()).await;
    g.drain_all();
    let (old, r) = (g.left.id, g.right.id);
    g.handle
        .send(old, submit(1, 7, stroke(10, Color::Red)))
        .await
        .unwrap();
    g.handle
        .send(old, submit(1, 7, stroke(30, Color::Red)))
        .await
        .unwrap();
    g.handle
        .send(r, submit(1, 1, stroke(700, Color::Blue)))
        .await
        .unwrap();
    sync(&g.handle).await;
    let messages = drain(&mut g.left);
    assert_eq!(accepted(&messages), [(1, Half::Left)]);
    assert_eq!(messages.last(), Some(&error("duplicate command")));

    // Resuming with the token replaces the still-open connection.
    let mut left = g.handle.resume(g.left_token()).await.unwrap();
    assert_ne!(left.id, old);
    assert_eq!(drain(&mut g.left), [error("replaced")]);
    assert!(g.left.outbound.recv().await.is_none(), "old queue closed");
    let replay = drain(&mut left);
    assert_eq!(accepted(&replay), [(1, Half::Left)], "own half only");
    assert!(replay.contains(&ServerMessage::ReplayComplete {
        round_id: 1,
        through_sequence: 2,
    }));
    assert!(replay.contains(&ServerMessage::Prompt {
        round_id: 1,
        text: "cat".into(),
    }));

    // The replaced connection can no longer draw or disconnect the session.
    let before = g.handle.framebuffer().await.unwrap();
    g.handle
        .send(old, submit(1, 8, stroke(40, Color::Red)))
        .await
        .unwrap();
    g.handle.disconnect(old).await.unwrap();
    let status = sync(&g.handle).await;
    assert!(status.sessions[0].connected);
    assert_eq!(g.handle.framebuffer().await.unwrap(), before);
    assert!(drain(&mut left).is_empty());
    drain(&mut g.audience);

    g.handle
        .send(left.id, submit(1, 8, stroke(40, Color::Red)))
        .await
        .unwrap();
    g.handle
        .send(left.id, ClientMessage::Join { name: "Ana".into() })
        .await
        .unwrap();
    sync(&g.handle).await;
    let messages = drain(&mut left);
    assert_eq!(accepted(&messages), [(3, Half::Left)]);
    assert_eq!(messages.last(), Some(&error("already joined")));
    assert_eq!(accepted(&drain(&mut g.audience)), [(3, Half::Left)]);
}

#[tokio::test(start_paused = true)]
async fn removed_player_is_closed_and_cannot_resume() {
    let mut g = Game::lobby(config()).await;
    let session = g.left.id.session();
    assert_eq!(g.handle.remove(Half::Left).await, Ok(session));
    assert_eq!(drain(&mut g.left).last(), Some(&error("removed")));
    assert!(g.left.outbound.recv().await.is_none());
    assert_eq!(
        g.handle.resume(g.left_token()).await.err(),
        Some("invalid token")
    );
    let status = sync(&g.handle).await;
    assert_eq!(status.sessions.len(), 2);
    assert!(status.sessions.iter().all(|s| s.session != session));
}

#[tokio::test(start_paused = true)]
async fn slow_client_is_disconnected_instead_of_missing_messages() {
    let mut config = config();
    config.max_strokes = 2;
    config.outbound_capacity = 10;
    let mut g = Game::started(config).await;
    drain(&mut g.audience);
    // The left client never reads: Joined plus 4 lobby/start messages are
    // queued, then 2 acceptances and 8 "stroke limit reached" errors overflow 10.
    let l = g.left.id;
    for command_id in 0..10 {
        g.handle
            .send(
                l,
                submit(1, command_id, stroke(100 + command_id as u32, Color::Red)),
            )
            .await
            .unwrap();
    }
    let status = sync(&g.handle).await;
    assert_eq!(
        (status.sessions[0].connected, status.sessions[0].half),
        (false, Some(Half::Left))
    );
    assert_eq!(drain(&mut g.left).len(), 10);
    assert!(g.left.outbound.recv().await.is_none());
    assert_eq!(
        accepted(&drain(&mut g.audience)),
        [(1, Half::Left), (2, Half::Left)]
    );

    // The reserved slot resumes with a complete replay.
    let mut left = g.handle.resume(g.left_token()).await.unwrap();
    assert_eq!(
        accepted(&drain(&mut left)),
        [(1, Half::Left), (2, Half::Left)]
    );
}

#[tokio::test]
async fn invalid_configuration_and_names_are_rejected() {
    assert_eq!(spawn(Config::new(vec![])).err(), Some("invalid prompts"));
    assert_eq!(
        spawn(Config::new(vec![" ".into()])).err(),
        Some("invalid prompts")
    );
    let mut short = config();
    short.round_duration = Duration::ZERO;
    assert_eq!(spawn(short).err(), Some("invalid round duration"));
    let mut small = config();
    small.outbound_capacity = small.max_strokes;
    assert_eq!(
        spawn(small).err(),
        Some("outbound queue must hold a full replay")
    );

    let handle = spawn(config()).unwrap();
    assert_eq!(handle.join("  ".into()).await.err(), Some("invalid name"));
    assert_eq!(
        handle.join("x".repeat(257)).await.err(),
        Some("invalid name")
    );
    assert_eq!(
        handle.join("tab\there".into()).await.err(),
        Some("invalid name")
    );
    assert!(sync(&handle).await.sessions.is_empty());
}

#[tokio::test(start_paused = true)]
async fn join_issues_a_unique_secret_token_first() {
    let handle = spawn(config()).unwrap();
    let (mut a, token_a) = handle.join("Ana".into()).await.unwrap();
    let (_b, token_b) = handle.join("Ana".into()).await.unwrap();
    assert_ne!(token_a, token_b, "duplicate names get separate sessions");
    assert_eq!(token_a.as_str().len(), 64);
    assert!(token_a.as_str().bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(!format!("{token_a:?}").contains(token_a.as_str()));
    let first = a.outbound.recv().await.unwrap();
    assert_eq!(
        first,
        ServerMessage::Joined {
            token: token_a.as_str().into()
        }
    );
    let status = sync(&handle).await;
    assert_eq!(status.sessions.len(), 2);
    assert!(status.sessions.iter().all(|s| s.name == "Ana"));
    assert_eq!(
        handle.resume("not a token".into()).await.err(),
        Some("invalid token")
    );
}

#[tokio::test(start_paused = true)]
async fn a_full_lobby_evicts_the_oldest_abandoned_session() {
    let g = Game::lobby(config()).await;
    let mut others = Vec::new();
    for i in 3..MAX_SESSIONS {
        others.push(g.handle.join(format!("guest {i}")).await.unwrap());
    }
    assert_eq!(
        g.handle.join("one too many".into()).await.err(),
        Some("server full")
    );

    // Assigned players are kept even when disconnected; the audience is not.
    g.handle.disconnect(g.left.id).await.unwrap();
    g.handle.disconnect(g.audience.id).await.unwrap();
    let (_late, _) = g.handle.join("late".into()).await.unwrap();
    let status = sync(&g.handle).await;
    assert_eq!(status.sessions.len(), MAX_SESSIONS);
    assert!(status.sessions.iter().any(|s| s.name == "Ana"));
    assert!(!status.sessions.iter().any(|s| s.name == "Cam"));
    assert!(g.handle.resume(g.left_token()).await.is_ok());
    assert_eq!(
        g.handle.join("still full".into()).await.err(),
        Some("server full")
    );
}
