//! Version 1 wire messages. The prototype relay does not yet use this protocol.
use serde::{Deserialize, Serialize};

pub const VERSION: u8 = 1;
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024;
pub const WIDTH: u32 = 1024;
pub const HEIGHT: u32 = 768;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Half {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    Black,
    Red,
    Blue,
    Green,
    White,
    Yellow,
    Orange,
    Pink,
    Purple,
    Brown,
    Teal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Lobby,
    Drawing,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stroke {
    pub start: Point,
    pub end: Point,
    pub color: Color,
    pub width: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMessage {
    Join {
        name: String,
    },
    JoinAudience,
    Resume {
        token: String,
    },
    SubmitStroke {
        round_id: u64,
        command_id: u64,
        stroke: Stroke,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerMessage {
    Joined {
        token: String,
    },
    Identity {
        name: String,
    },
    RoundState {
        round_id: u64,
        phase: Phase,
        half: Option<Half>,
    },
    Prompt {
        round_id: u64,
        text: String,
    },
    Timer {
        round_id: u64,
        remaining_ms: u64,
    },
    StrokeAccepted {
        round_id: u64,
        sequence: u64,
        author: Half,
        command_id: u64,
        stroke: Stroke,
    },
    /// Clear the current view before applying the ordered replay that follows.
    ReplayStart {
        round_id: u64,
    },
    ReplayComplete {
        round_id: u64,
        through_sequence: u64,
    },
    RoundEnded {
        round_id: u64,
        prompt: String,
    },
    Error {
        code: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope<T> {
    pub version: u8,
    pub message: T,
}

/// Trusted state supplied by the server actor, never by the client.
pub struct SubmissionContext {
    pub round_id: u64,
    pub phase: Phase,
    pub assigned_half: Option<Half>,
    pub before_deadline: bool,
}

pub fn parse_client(bytes: &[u8]) -> Result<ClientMessage, &'static str> {
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err("message too large");
    }
    let envelope: Envelope<ClientMessage> =
        serde_json::from_slice(bytes).map_err(|_| "invalid message")?;
    if envelope.version != VERSION {
        return Err("unsupported version");
    }
    match &envelope.message {
        ClientMessage::Join { name } => validate_name(name)?,
        ClientMessage::Resume { token } if token.is_empty() || token.len() > 256 => {
            return Err("invalid token")
        }
        _ => {}
    }
    Ok(envelope.message)
}

pub const MAX_NAME_CHARS: usize = 256;

/// Display names are labels, not credentials: non-blank, bounded and free of
/// control characters, so they are safe to print in a terminal or a page.
pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        Err("invalid name")
    } else {
        Ok(())
    }
}

/// Validate against authoritative assignment and deadline at the actor's decision point.
pub fn validate_submission(
    message: &ClientMessage,
    context: &SubmissionContext,
) -> Result<(), &'static str> {
    let ClientMessage::SubmitStroke {
        round_id, stroke, ..
    } = message
    else {
        return Err("not a stroke");
    };
    let half = context.assigned_half.ok_or("not assigned")?;
    if context.phase != Phase::Drawing || !context.before_deadline || *round_id != context.round_id
    {
        return Err("round closed or incorrect");
    }
    if !(1..=32).contains(&stroke.width) {
        return Err("invalid width");
    }
    for p in [stroke.start, stroke.end] {
        if p.x >= WIDTH
            || p.y >= HEIGHT
            || (half == Half::Left && p.x >= WIDTH / 2)
            || (half == Half::Right && p.x < WIDTH / 2)
        {
            return Err("point outside assigned half");
        }
    }
    Ok(())
}

/// Construct a phase update without embedding a secret prompt. Prompt and reveal
/// messages must be routed by the authoritative actor to authorized recipients.
pub fn audience_state(round_id: u64, phase: Phase) -> ServerMessage {
    ServerMessage::RoundState {
        round_id,
        phase,
        half: None,
    }
}
