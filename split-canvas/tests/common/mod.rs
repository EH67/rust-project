//! Helpers shared by the integration tests. Each test file uses only some of
//! them, hence `dead_code`.
#![allow(dead_code)]
use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Point, ServerMessage, Stroke, HEIGHT, WIDTH},
    rasterizer::{half_columns, Framebuffer},
};

// ----- Server messages -----

pub fn error(code: &str) -> ServerMessage {
    ServerMessage::Error { code: code.into() }
}

/// `(sequence, author)` of every accepted stroke, in order.
pub fn accepted(messages: &[ServerMessage]) -> Vec<(u64, Half)> {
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

pub fn reveals_prompt(messages: &[ServerMessage]) -> bool {
    messages.iter().any(|m| {
        matches!(
            m,
            ServerMessage::Prompt { .. } | ServerMessage::RoundEnded { .. }
        )
    })
}

pub fn blank() -> Framebuffer {
    Framebuffer::new(WIDTH, HEIGHT).unwrap()
}

/// What a client would draw from its messages, clearing at each replay.
pub fn replay(messages: &[ServerMessage]) -> Framebuffer {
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

// ----- Deterministic stroke logs -----

/// Deterministic pseudo-random numbers, so every run checks the same logs.
pub struct Lcg(pub u64);

impl Lcg {
    pub fn next(&mut self, bound: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % u64::from(bound)) as u32
    }
}

const COLORS: [Color; 11] = [
    Color::Black,
    Color::Red,
    Color::Blue,
    Color::Green,
    Color::White,
    Color::Yellow,
    Color::Orange,
    Color::Pink,
    Color::Purple,
    Color::Brown,
    Color::Teal,
];

/// A stroke with both endpoints in `half`, biased toward the seam so thick
/// brushes test clipping there.
pub fn stroke(rng: &mut Lcg, width: u32, height: u32, half: Half) -> Stroke {
    let (first, last) = half_columns(width, half);
    let seam = if half == Half::Left { last } else { first };
    let mut x = || {
        if rng.next(3) == 0 {
            seam
        } else {
            first + rng.next(last - first + 1)
        }
    };
    let (x0, x1) = (x(), x());
    Stroke {
        start: Point {
            x: x0,
            y: rng.next(height),
        },
        end: Point {
            x: x1,
            y: rng.next(height),
        },
        color: COLORS[rng.next(COLORS.len() as u32) as usize],
        width: 1 + rng.next(12) as u8,
    }
}

/// An ordered log of accepted strokes over both halves.
pub fn log(seed: u64, width: u32, height: u32, count: usize) -> Vec<(Half, Stroke)> {
    let mut rng = Lcg(seed);
    (0..count)
        .map(|_| {
            let half = if rng.next(2) == 0 {
                Half::Left
            } else {
                Half::Right
            };
            (half, stroke(&mut rng, width, height, half))
        })
        .collect()
}

/// The safe single-threaded framebuffer after applying `log` in order.
pub fn reference(width: u32, height: u32, log: &[(Half, Stroke)]) -> Framebuffer {
    let mut frame = Framebuffer::new(width, height).unwrap();
    for (half, stroke) in log {
        frame.apply(*half, stroke).unwrap();
    }
    frame
}

/// Strokes of `log` that belong to `half`, in order.
pub fn only(log: &[(Half, Stroke)], half: Half) -> Vec<(Half, Stroke)> {
    log.iter().filter(|(h, _)| *h == half).cloned().collect()
}
