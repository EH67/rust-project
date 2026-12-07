//! Serialized authoritative round state. A single owner must call these methods
//! with a monotonic clock; networking, authentication and timers are separate.
use crate::protocol::{
    validate_submission, ClientMessage, Half, Phase, ServerMessage, Stroke, SubmissionContext,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub type SessionId = u64;
pub type Generation = u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub session: SessionId,
    pub generation: Generation,
    pub message: ServerMessage,
}

#[derive(Debug)]
struct Session {
    connected: bool,
    generation: Generation,
}

/// One instance is owned by one event loop. IDs and generations are internal
/// capabilities; the network layer must authenticate before invoking methods.
pub struct Round {
    sessions: BTreeMap<SessionId, Session>,
    slots: [Option<SessionId>; 2],
    phase: Phase,
    round_id: u64,
    deadline: Option<Instant>,
    prompt: Option<String>,
    strokes: Vec<(SessionId, ServerMessage)>,
}

impl Default for Round {
    fn default() -> Self {
        Self::new()
    }
}
impl Round {
    pub fn new() -> Self {
        Self {
            sessions: BTreeMap::new(),
            slots: [None, None],
            phase: Phase::Lobby,
            round_id: 0,
            deadline: None,
            prompt: None,
            strokes: Vec::new(),
        }
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn round_id(&self) -> u64 {
        self.round_id
    }
    /// Deadline of the round in progress, for the owner's timer.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
    /// The half currently assigned to a session, if any.
    pub fn assigned_half(&self, id: SessionId) -> Option<Half> {
        self.half(id)
    }
    /// Number of accepted strokes in the current round.
    pub fn stroke_count(&self) -> usize {
        self.strokes.len()
    }
    fn slot(half: Half) -> usize {
        match half {
            Half::Left => 0,
            Half::Right => 1,
        }
    }
    fn half(&self, id: SessionId) -> Option<Half> {
        if self.slots[0] == Some(id) {
            Some(Half::Left)
        } else if self.slots[1] == Some(id) {
            Some(Half::Right)
        } else {
            None
        }
    }
    fn connected(&self, id: SessionId, generation: Generation) -> bool {
        self.sessions
            .get(&id)
            .is_some_and(|s| s.connected && s.generation == generation)
    }
    fn delivery(&self, id: SessionId, message: ServerMessage) -> Option<Delivery> {
        let s = self.sessions.get(&id)?;
        s.connected.then_some(Delivery {
            session: id,
            generation: s.generation,
            message,
        })
    }
    fn broadcast(&self, message: ServerMessage) -> Vec<Delivery> {
        self.sessions
            .keys()
            .filter_map(|id| self.delivery(*id, message.clone()))
            .collect()
    }
    /// Register an already-authenticated unique session and connection.
    pub fn join(&mut self, id: SessionId) -> Result<Generation, &'static str> {
        if self.sessions.contains_key(&id) {
            return Err("session exists");
        }
        self.sessions.insert(
            id,
            Session {
                connected: true,
                generation: 1,
            },
        );
        Ok(1)
    }
    pub fn disconnect(
        &mut self,
        id: SessionId,
        generation: Generation,
    ) -> Result<(), &'static str> {
        if !self.connected(id, generation) {
            return Err("stale connection");
        }
        self.sessions.get_mut(&id).unwrap().connected = false;
        Ok(())
    }
    /// Reconnect invalidates the previous generation. The returned ordered
    /// snapshot and future deliveries must be queued on the same connection.
    pub fn reconnect(
        &mut self,
        id: SessionId,
        now: Instant,
    ) -> Result<(Generation, Vec<Delivery>), &'static str> {
        if !self.sessions.contains_key(&id) {
            return Err("unknown session");
        }
        let ended = self.advance(now);
        let session = self.sessions.get_mut(&id).unwrap();
        session.generation = session
            .generation
            .checked_add(1)
            .ok_or("generation overflow")?;
        session.connected = true;
        let generation = session.generation;
        let mut output = ended;
        output.extend(self.snapshot(id));
        Ok((generation, output))
    }
    pub fn assign(&mut self, id: SessionId, half: Half) -> Result<(), &'static str> {
        if self.phase != Phase::Lobby {
            return Err("not lobby");
        }
        if !self.sessions.get(&id).is_some_and(|s| s.connected) {
            return Err("session not connected");
        }
        if self.slots[Self::slot(half)].is_some() || self.half(id).is_some() {
            return Err("slot or session already assigned");
        }
        self.slots[Self::slot(half)] = Some(id);
        Ok(())
    }
    /// Forget a disconnected, unassigned session, freeing room in the lobby.
    pub fn forget(&mut self, id: SessionId) -> Result<(), &'static str> {
        if self.half(id).is_some() {
            return Err("session assigned");
        }
        match self.sessions.get(&id) {
            Some(session) if session.connected => Err("session connected"),
            Some(_) => {
                self.sessions.remove(&id);
                Ok(())
            }
            None => Err("unknown session"),
        }
    }
    /// Removal invalidates the session; an old token must not map to it again.
    pub fn remove(&mut self, half: Half) -> Result<SessionId, &'static str> {
        if self.phase != Phase::Lobby {
            return Err("not lobby");
        }
        let id = self.slots[Self::slot(half)].take().ok_or("empty slot")?;
        self.sessions.remove(&id);
        Ok(id)
    }
    pub fn start(
        &mut self,
        prompt: String,
        duration: Duration,
        now: Instant,
    ) -> Result<Vec<Delivery>, &'static str> {
        if self.phase != Phase::Lobby {
            return Err("not lobby");
        }
        if prompt.trim().is_empty() || duration.is_zero() {
            return Err("invalid round settings");
        }
        if !self.slots.iter().all(|id| {
            id.and_then(|id| self.sessions.get(&id))
                .is_some_and(|s| s.connected)
        }) {
            return Err("players not connected");
        }
        let deadline = now.checked_add(duration).ok_or("deadline overflow")?;
        let round_id = self.round_id.checked_add(1).ok_or("round id overflow")?;
        self.round_id = round_id;
        self.phase = Phase::Drawing;
        self.deadline = Some(deadline);
        self.prompt = Some(prompt.clone());
        self.strokes.clear();
        let mut out = Vec::new();
        for id in self.sessions.keys().copied() {
            if let Some(d) = self.delivery(
                id,
                ServerMessage::RoundState {
                    round_id,
                    phase: self.phase,
                    half: self.half(id),
                },
            ) {
                out.push(d);
            }
            if self.half(id).is_some() {
                if let Some(d) = self.delivery(
                    id,
                    ServerMessage::Prompt {
                        round_id,
                        text: prompt.clone(),
                    },
                ) {
                    out.push(d);
                }
            }
        }
        Ok(out)
    }
    /// Applies timeout first. At or after the deadline the stroke is rejected,
    /// even if it entered the queue earlier. Deliveries include timeout events.
    pub fn submit(
        &mut self,
        id: SessionId,
        generation: Generation,
        round_id: u64,
        command_id: u64,
        stroke: Stroke,
        now: Instant,
    ) -> (Result<(), &'static str>, Vec<Delivery>) {
        let mut out = self.advance(now);
        if !self.connected(id, generation) {
            return (Err("stale connection"), out);
        }
        let half = self.half(id);
        let request = ClientMessage::SubmitStroke {
            round_id,
            command_id,
            stroke: stroke.clone(),
        };
        let context = SubmissionContext {
            round_id: self.round_id,
            phase: self.phase,
            assigned_half: half,
            before_deadline: self.deadline.is_some_and(|deadline| now < deadline),
        };
        if let Err(e) = validate_submission(&request, &context) {
            return (Err(e), out);
        }
        if self.strokes.iter().any(|(author, message)| *author == id && matches!(message, ServerMessage::StrokeAccepted { command_id: old, .. } if *old == command_id)) { return (Err("duplicate command"), out); }
        let Some(sequence) = (self.strokes.len() as u64).checked_add(1) else {
            return (Err("sequence overflow"), out);
        };
        let message = ServerMessage::StrokeAccepted {
            round_id,
            sequence,
            author: half.unwrap(),
            command_id,
            stroke,
        };
        self.strokes.push((id, message.clone()));
        for recipient in self.sessions.keys().copied() {
            if self.half(recipient).is_none() || recipient == id {
                if let Some(d) = self.delivery(recipient, message.clone()) {
                    out.push(d);
                }
            }
        }
        (Ok(()), out)
    }
    /// Deadline event; idempotent. Reveal includes the full ordered log for
    /// players before the round-ended event, allowing reconstruction of both halves.
    pub fn advance(&mut self, now: Instant) -> Vec<Delivery> {
        if self.phase != Phase::Drawing || !self.deadline.is_some_and(|d| now >= d) {
            return Vec::new();
        }
        self.phase = Phase::Ended;
        self.deadline = None;
        let mut out = Vec::new();
        for id in self.slots.into_iter().flatten() {
            if let Some(d) = self.delivery(
                id,
                ServerMessage::ReplayStart {
                    round_id: self.round_id,
                },
            ) {
                out.push(d);
            }
            for (_, msg) in &self.strokes {
                if let Some(d) = self.delivery(id, msg.clone()) {
                    out.push(d);
                }
            }
            if let Some(d) = self.delivery(
                id,
                ServerMessage::ReplayComplete {
                    round_id: self.round_id,
                    through_sequence: self.strokes.len() as u64,
                },
            ) {
                out.push(d);
            }
        }
        out.extend(self.broadcast(ServerMessage::RoundEnded {
            round_id: self.round_id,
            prompt: self.prompt.clone().unwrap(),
        }));
        out
    }
    /// Callers must clear client framebuffer before applying this snapshot.
    pub fn snapshot(&self, id: SessionId) -> Vec<Delivery> {
        if !self.sessions.get(&id).is_some_and(|s| s.connected) {
            return Vec::new();
        }
        let half = self.half(id);
        let mut messages = vec![ServerMessage::RoundState {
            round_id: self.round_id,
            phase: self.phase,
            half,
        }];
        if self.phase == Phase::Drawing && half.is_some() {
            messages.push(ServerMessage::Prompt {
                round_id: self.round_id,
                text: self.prompt.clone().unwrap(),
            });
        }
        if self.phase != Phase::Lobby {
            messages.push(ServerMessage::ReplayStart {
                round_id: self.round_id,
            });
            for (author, message) in &self.strokes {
                if self.phase == Phase::Ended || half.is_none() || *author == id {
                    messages.push(message.clone());
                }
            }
            messages.push(ServerMessage::ReplayComplete {
                round_id: self.round_id,
                through_sequence: self.strokes.len() as u64,
            });
        }
        if self.phase == Phase::Ended {
            messages.push(ServerMessage::RoundEnded {
                round_id: self.round_id,
                prompt: self.prompt.clone().unwrap(),
            });
        }
        messages
            .into_iter()
            .filter_map(|m| self.delivery(id, m))
            .collect()
    }
    pub fn reset(&mut self) -> Vec<Delivery> {
        self.phase = Phase::Lobby;
        self.deadline = None;
        self.prompt = None;
        self.strokes.clear();
        self.slots = [None, None];
        self.broadcast(ServerMessage::RoundState {
            round_id: self.round_id,
            phase: Phase::Lobby,
            half: None,
        })
    }
}
