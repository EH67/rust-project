//! Authoritative game event loop: the single owner of [`Round`] and of the
//! [`ParallelRenderer`], whose two worker threads draw accepted strokes into the
//! halves of one shared framebuffer (the crate's `unsafe` component).
//!
//! **Trust boundary.** Every [`Handle`] method is trusted server code. Session IDs
//! and connection generations are issued only by this loop and wrapped in
//! [`ConnectionId`], whose fields callers cannot set. Client JSON never selects a
//! session, generation, half or sequence number. A session is resumed only with
//! its [`SessionToken`]: 256 random bits, issued once in `ServerMessage::Joined`
//! and never logged. Phase 8 must authenticate the presenter before calling the
//! admin methods.
//!
//! **Tokens.** Resuming with a token while its session is still connected
//! replaces the old connection, which first receives `Error { code: "replaced" }`.
//! Removing a player forgets the session and its token, so an old token cannot
//! reclaim the slot. When the lobby is full, the oldest disconnected, unassigned
//! session is forgotten to make room.
//!
//! **Ordering.** Each connection has one bounded outbound queue. The loop pushes
//! every message for that connection in the order the round produced it, replays
//! included. A connection whose queue is full or closed is disconnected instead of
//! skipping a message; its player slot stays reserved and it can resume with a
//! fresh replay.
//!
//! **Time.** The loop reads Tokio's monotonic clock, so tests can pause and advance
//! it. It sleeps until the round deadline, so a round ends even when nobody sends
//! anything, and it handles an elapsed deadline before any queued command.
use crate::{
    protocol::{validate_name, ClientMessage, Half, Phase, ServerMessage, HEIGHT, WIDTH},
    rasterizer::Framebuffer,
    renderer::ParallelRenderer,
    round::{Delivery, Round, SessionId},
};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::{sleep_until, Instant},
};

pub const DEFAULT_ROUND_DURATION: Duration = Duration::from_secs(90);
/// About 120 segments per second from each player for a 90-second round.
pub const DEFAULT_MAX_STROKES: usize = 20_000;
/// Sessions remembered at once, connected or not. A join beyond this evicts
/// the oldest disconnected, unassigned session, or fails if there is none.
pub const MAX_SESSIONS: usize = 32;
/// Upper bound for `Config::max_strokes`, which sizes every outbound queue.
pub const MAX_STROKES_LIMIT: usize = 1 << 20;
/// Each outbound queue holds a full replay (`max_strokes` acceptances) plus this
/// many other messages: Joined, RoundState, Prompt, ReplayStart, ReplayComplete,
/// RoundEnded, errors.
pub const QUEUE_HEADROOM: usize = 64;
const COMMAND_CAPACITY: usize = 1024;
const STOPPED: &str = "server stopped";

/// Counts the connections of one session; only the newest one is current.
type Generation = u64;

#[derive(Debug, Clone)]
pub struct Config {
    /// Presenter-provided prompts, used in order, one per round.
    pub prompts: Vec<String>,
    pub round_duration: Duration,
    /// Accepted strokes per round; later submissions are rejected. Each
    /// connection's queue holds `max_strokes + QUEUE_HEADROOM` messages.
    pub max_strokes: usize,
}

impl Config {
    pub fn new(prompts: Vec<String>) -> Self {
        Self {
            prompts,
            round_duration: DEFAULT_ROUND_DURATION,
            max_strokes: DEFAULT_MAX_STROKES,
        }
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.prompts.is_empty() || self.prompts.iter().any(|p| p.trim().is_empty()) {
            return Err("invalid prompts");
        }
        if self.round_duration.is_zero() {
            return Err("invalid round duration");
        }
        if !(1..=MAX_STROKES_LIMIT).contains(&self.max_strokes) {
            return Err("invalid stroke limit");
        }
        Ok(())
    }
}

/// One live connection of one session. Only the event loop creates these, and a
/// resume makes every earlier `ConnectionId` of the session stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectionId {
    session: SessionId,
    generation: Generation,
}

impl ConnectionId {
    pub fn session(self) -> SessionId {
        self.session
    }
}

/// Secret that resumes a session: 32 random bytes as 64 hex characters. Its
/// `Debug` output is redacted so it cannot reach a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionToken(String);

impl SessionToken {
    fn generate() -> Result<Self, &'static str> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| "random source unavailable")?;
        Ok(Self(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(<redacted>)")
    }
}

/// Returned by join and resume. The network layer forwards `outbound` to the
/// socket in order and reports the end of the socket with [`Handle::disconnect`].
/// The queue closes when the loop replaces, removes or drops the connection.
#[derive(Debug)]
pub struct Connection {
    pub id: ConnectionId,
    pub outbound: mpsc::Receiver<ServerMessage>,
}

/// Presenter-facing view of the lobby. It contains no prompt.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    pub phase: Phase,
    pub round_id: u64,
    pub sessions: Vec<SessionStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionStatus {
    pub session: SessionId,
    pub name: String,
    pub connected: bool,
    pub half: Option<Half>,
    pub audience: bool,
}

type Reply<T> = oneshot::Sender<Result<T, &'static str>>;

enum Command {
    Join {
        name: String,
        audience: bool,
        reply: Reply<(Connection, SessionToken)>,
    },
    Resume {
        token: String,
        reply: Reply<Connection>,
    },
    Message {
        from: ConnectionId,
        message: ClientMessage,
    },
    Disconnect {
        from: ConnectionId,
    },
    Assign {
        session: SessionId,
        half: Half,
        reply: Reply<()>,
    },
    Remove {
        half: Half,
        reply: Reply<SessionId>,
    },
    Start {
        reply: Reply<()>,
    },
    Reset {
        reply: Reply<()>,
    },
    Status {
        reply: Reply<Status>,
    },
    Framebuffer {
        reply: Reply<Framebuffer>,
    },
}

/// Cloneable sender to the event loop. The loop stops when every handle is dropped.
#[derive(Clone)]
pub struct Handle {
    commands: mpsc::Sender<Command>,
}

/// Start the event loop on the current Tokio runtime. Panics outside a runtime.
pub fn spawn(config: Config) -> Result<Handle, &'static str> {
    config.validate()?;
    let (commands, receiver) = mpsc::channel(COMMAND_CAPACITY);
    let actor = Actor {
        config,
        round: Round::new(),
        renderer: ParallelRenderer::new(WIDTH, HEIGHT)?,
        sessions: BTreeMap::new(),
        tokens: HashMap::new(),
        next_session: 1,
    };
    tokio::spawn(actor.run(receiver));
    Ok(Handle { commands })
}

impl Handle {
    async fn request<T>(
        &self,
        command: impl FnOnce(Reply<T>) -> Command,
    ) -> Result<T, &'static str> {
        let (reply, response) = oneshot::channel();
        self.commands
            .send(command(reply))
            .await
            .map_err(|_| STOPPED)?;
        response.await.map_err(|_| STOPPED)?
    }

    async fn notify(&self, command: Command) -> Result<(), &'static str> {
        self.commands.send(command).await.map_err(|_| STOPPED)
    }

    /// Admit a new lobby session. Its queue starts with `Joined { token }`, then
    /// the current round state, including the audience replay if a round is
    /// under way. The token is also returned for in-process callers.
    pub async fn join(&self, name: String) -> Result<(Connection, SessionToken), &'static str> {
        self.request(|reply| Command::Join {
            name,
            audience: false,
            reply,
        })
        .await
    }

    pub async fn join_audience(&self) -> Result<(Connection, SessionToken), &'static str> {
        self.request(|reply| Command::Join {
            name: "Audience display".into(),
            audience: true,
            reply,
        })
        .await
    }

    /// Resume the session that owns `token` on a new connection and replay its
    /// authorized view. Any previous connection of the session is replaced.
    pub async fn resume(&self, token: String) -> Result<Connection, &'static str> {
        self.request(|reply| Command::Resume { token, reply }).await
    }

    /// Submit a parsed client message. A rejection is sent to the connection as
    /// `ServerMessage::Error`; messages from stale connections are ignored.
    pub async fn send(
        &self,
        from: ConnectionId,
        message: ClientMessage,
    ) -> Result<(), &'static str> {
        self.notify(Command::Message { from, message }).await
    }

    pub async fn disconnect(&self, from: ConnectionId) -> Result<(), &'static str> {
        self.notify(Command::Disconnect { from }).await
    }

    pub async fn assign(&self, session: SessionId, half: Half) -> Result<(), &'static str> {
        self.request(|reply| Command::Assign {
            session,
            half,
            reply,
        })
        .await
    }

    /// Remove an assigned player in the lobby and close their connection. The
    /// session is forgotten, so it cannot be resumed.
    pub async fn remove(&self, half: Half) -> Result<SessionId, &'static str> {
        self.request(|reply| Command::Remove { half, reply }).await
    }

    pub async fn start(&self) -> Result<(), &'static str> {
        self.request(|reply| Command::Start { reply }).await
    }

    /// Abort any round without revealing it, clear both slots and return to the lobby.
    pub async fn reset(&self) -> Result<(), &'static str> {
        self.request(|reply| Command::Reset { reply }).await
    }

    /// Also a barrier: it is answered after every earlier command from this task.
    pub async fn status(&self) -> Result<Status, &'static str> {
        self.request(|reply| Command::Status { reply }).await
    }

    /// Copy of the server's combined canvas after every stroke accepted so far.
    /// It holds both halves, so only trusted local code may use it while a
    /// round is being drawn.
    pub async fn framebuffer(&self) -> Result<Framebuffer, &'static str> {
        self.request(|reply| Command::Framebuffer { reply }).await
    }
}

/// Everything the loop knows about one session's identity and connection. The
/// round knows only membership and halves.
struct SessionInfo {
    name: String,
    audience: bool,
    token: String,
    /// The current (or last) connection's generation.
    generation: Generation,
    /// The current connection's queue; `None` while disconnected.
    queue: Option<mpsc::Sender<ServerMessage>>,
}

struct Actor {
    config: Config,
    round: Round,
    renderer: ParallelRenderer,
    sessions: BTreeMap<SessionId, SessionInfo>,
    tokens: HashMap<String, SessionId>,
    next_session: SessionId,
}

fn now() -> std::time::Instant {
    Instant::now().into_std()
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

impl Actor {
    async fn run(mut self, mut commands: mpsc::Receiver<Command>) {
        loop {
            let deadline = self.round.deadline().map(Instant::from_std);
            tokio::select! {
                biased;
                () = until(deadline) => {
                    let out = self.round.advance(now());
                    self.dispatch(out);
                }
                command = commands.recv() => match command {
                    // The snapshot waits for both render workers to catch up.
                    Some(Command::Framebuffer { reply }) => {
                        let _ = reply.send(self.renderer.snapshot().await);
                    }
                    Some(command) => self.handle(command),
                    None => break,
                },
            }
        }
    }

    fn handle(&mut self, command: Command) {
        // A requester that stopped waiting is not an error for the loop.
        match command {
            Command::Join {
                name,
                audience,
                reply,
            } => {
                let _ = reply.send(self.join(name, audience));
            }
            Command::Resume { token, reply } => {
                let _ = reply.send(self.resume(&token));
            }
            Command::Message { from, message } => self.message(from, message),
            Command::Disconnect { from } => {
                if self.is_current(from) {
                    self.detach(from.session);
                }
            }
            Command::Assign {
                session,
                half,
                reply,
            } => {
                let _ = reply.send(self.assign(session, half));
            }
            Command::Remove { half, reply } => {
                let _ = reply.send(self.remove(half));
            }
            Command::Start { reply } => {
                let _ = reply.send(self.start());
            }
            Command::Reset { reply } => {
                let out = self.round.reset();
                self.clear_canvas();
                self.dispatch(out);
                let _ = reply.send(Ok(()));
            }
            Command::Status { reply } => {
                let _ = reply.send(Ok(self.status()));
            }
            Command::Framebuffer { .. } => unreachable!("answered in run"),
        }
    }

    fn join(
        &mut self,
        name: String,
        audience: bool,
    ) -> Result<(Connection, SessionToken), &'static str> {
        validate_name(&name)?;
        if self.sessions.len() >= MAX_SESSIONS {
            self.evict_abandoned()?;
        }
        // 256 random bits: a collision with an existing token is not a concern.
        let token = SessionToken::generate()?;
        let session = self.next_session;
        self.next_session = session.checked_add(1).ok_or("session id overflow")?;
        self.round.join(session)?;
        self.tokens.insert(token.0.clone(), session);
        self.sessions.insert(
            session,
            SessionInfo {
                name: name.trim().to_owned(),
                audience,
                token: token.0.clone(),
                generation: 0,
                queue: None,
            },
        );
        let connection = self.attach(session);
        let mut out = vec![Delivery {
            session,
            message: ServerMessage::Joined {
                token: token.0.clone(),
            },
        }];
        out.push(Delivery {
            session,
            message: ServerMessage::Identity {
                name: name.trim().to_owned(),
            },
        });
        out.extend(self.round.snapshot(session));
        self.dispatch(out);
        Ok((connection, token))
    }

    fn evict_abandoned(&mut self) -> Result<(), &'static str> {
        let oldest = self
            .sessions
            .keys()
            .copied()
            .find(|&id| !self.connected(id) && self.round.assigned_half(id).is_none())
            .ok_or("server full")?;
        self.round.forget(oldest)?;
        self.forget(oldest);
        Ok(())
    }

    /// Drop a session's name, token and connection; the round must already
    /// have released it.
    fn forget(&mut self, session: SessionId) {
        if let Some(info) = self.sessions.remove(&session) {
            self.tokens.remove(&info.token);
        }
    }

    fn resume(&mut self, token: &str) -> Result<Connection, &'static str> {
        let session = *self.tokens.get(token).ok_or("invalid token")?;
        // End an overdue round first, while any old connection is still current,
        // so the new connection gets exactly one replay: its snapshot.
        let ended = self.round.advance(now());
        self.dispatch(ended);
        if let Some(old) = self.sessions.get(&session).and_then(|s| s.queue.as_ref()) {
            let _ = old.try_send(ServerMessage::Error {
                code: "replaced".into(),
            });
        }
        let connection = self.attach(session);
        let mut snapshot = vec![Delivery {
            session,
            message: ServerMessage::Identity {
                name: self.sessions[&session].name.clone(),
            },
        }];
        snapshot.extend(self.round.snapshot(session));
        self.dispatch(snapshot);
        Ok(connection)
    }

    /// Open a new connection for `session`. Replacing the queue closes any old
    /// connection, and the new generation makes its `ConnectionId` stale.
    fn attach(&mut self, session: SessionId) -> Connection {
        let (queue, outbound) = mpsc::channel(self.config.max_strokes + QUEUE_HEADROOM);
        let info = self.sessions.get_mut(&session).expect("known session");
        info.generation += 1;
        info.queue = Some(queue);
        Connection {
            id: ConnectionId {
                session,
                generation: info.generation,
            },
            outbound,
        }
    }

    /// Close the session's connection. Its slot, if any, stays reserved.
    fn detach(&mut self, session: SessionId) {
        if let Some(info) = self.sessions.get_mut(&session) {
            info.queue = None;
        }
    }

    fn connected(&self, session: SessionId) -> bool {
        self.sessions
            .get(&session)
            .is_some_and(|s| s.queue.is_some())
    }

    fn is_current(&self, id: ConnectionId) -> bool {
        self.connected(id.session) && self.sessions[&id.session].generation == id.generation
    }

    fn message(&mut self, from: ConnectionId, message: ClientMessage) {
        if !self.is_current(from) {
            return;
        }
        let result = match message {
            ClientMessage::SubmitStroke {
                round_id,
                command_id,
                stroke,
            } => self.submit(from, round_id, command_id, stroke),
            ClientMessage::Join { .. }
            | ClientMessage::JoinAudience
            | ClientMessage::Resume { .. } => Err("already joined"),
        };
        if let Err(code) = result {
            self.dispatch(vec![Delivery {
                session: from.session,
                message: ServerMessage::Error { code: code.into() },
            }]);
        }
    }

    fn submit(
        &mut self,
        from: ConnectionId,
        round_id: u64,
        command_id: u64,
        stroke: crate::protocol::Stroke,
    ) -> Result<(), &'static str> {
        if self.round.stroke_count() >= self.config.max_strokes {
            return Err("stroke limit reached");
        }
        let half = self.round.assigned_half(from.session);
        let (result, out) =
            self.round
                .submit(from.session, round_id, command_id, stroke.clone(), now());
        if let (Ok(()), Some(half)) = (result, half) {
            // Accepted strokes reach each half's worker in sequence order. A
            // failure means a worker panicked; later snapshots report it.
            let queued = self.renderer.submit(half, stroke);
            debug_assert!(queued.is_ok(), "renderer worker stopped");
        }
        self.dispatch(out);
        result
    }

    fn assign(&mut self, session: SessionId, half: Half) -> Result<(), &'static str> {
        if self.sessions.get(&session).is_some_and(|s| s.audience) {
            return Err("audience cannot be assigned");
        }
        if !self.connected(session) {
            return Err("session not connected");
        }
        self.round.assign(session, half)?;
        // Tell the player which half they hold; the prompt waits for the start.
        let snapshot = self.round.snapshot(session);
        self.dispatch(snapshot);
        Ok(())
    }

    fn remove(&mut self, half: Half) -> Result<SessionId, &'static str> {
        let session = self.round.remove(half)?;
        if let Some(queue) = self.sessions.get(&session).and_then(|s| s.queue.as_ref()) {
            let _ = queue.try_send(ServerMessage::Error {
                code: "removed".into(),
            });
        }
        self.forget(session);
        Ok(session)
    }

    fn start(&mut self) -> Result<(), &'static str> {
        let players_connected = [Half::Left, Half::Right]
            .into_iter()
            .all(|half| self.round.player(half).is_some_and(|id| self.connected(id)));
        if !players_connected {
            return Err("players not connected");
        }
        let prompts = &self.config.prompts;
        let index = self.round.round_id() % prompts.len() as u64;
        let prompt = prompts[index as usize].clone();
        let out = self
            .round
            .start(prompt, self.config.round_duration, now())?;
        self.clear_canvas();
        self.dispatch(out);
        Ok(())
    }

    fn clear_canvas(&self) {
        let cleared = self.renderer.clear();
        debug_assert!(cleared.is_ok(), "renderer worker stopped");
    }

    fn status(&self) -> Status {
        Status {
            phase: self.round.phase(),
            round_id: self.round.round_id(),
            sessions: self
                .sessions
                .iter()
                .map(|(&session, info)| SessionStatus {
                    session,
                    name: info.name.clone(),
                    connected: info.queue.is_some(),
                    half: self.round.assigned_half(session),
                    audience: info.audience,
                })
                .collect(),
        }
    }

    /// Queue each delivery on its connection in order. A full or closed queue
    /// disconnects that connection, so it never silently misses a message.
    fn dispatch(&mut self, deliveries: Vec<Delivery>) {
        for delivery in deliveries {
            let timer = if matches!(
                delivery.message,
                ServerMessage::RoundState {
                    phase: Phase::Drawing,
                    ..
                }
            ) {
                self.round.deadline().map(|deadline| ServerMessage::Timer {
                    round_id: self.round.round_id(),
                    remaining_ms: deadline
                        .saturating_duration_since(now())
                        .as_millis()
                        .min(u64::MAX as u128) as u64,
                })
            } else {
                None
            };
            let Some(info) = self.sessions.get_mut(&delivery.session) else {
                continue;
            };
            let Some(queue) = &info.queue else {
                continue;
            };
            if queue.try_send(delivery.message).is_err() {
                info.queue = None;
            } else if let Some(timer) = timer {
                if queue.try_send(timer).is_err() {
                    info.queue = None;
                }
            }
        }
    }
}
