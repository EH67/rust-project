//! Tests of the unsafe split framebuffer against the safe reference rasterizer.
//! Small canvases keep them fast under Miri:
//! `cargo +nightly miri test --test split_framebuffer`.
use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Point, Stroke},
    rasterizer::{half_columns, Framebuffer},
    split_framebuffer::{HalfWriter, SplitFramebuffer},
};
use std::thread;

/// Deterministic pseudo-random numbers, so every run checks the same logs.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % u64::from(bound)) as u32
    }
}

const COLORS: [Color; 5] = [
    Color::Black,
    Color::Red,
    Color::Blue,
    Color::Green,
    Color::White,
];

/// A stroke with both endpoints in `half`, biased toward the seam so thick
/// brushes test clipping there.
fn stroke(rng: &mut Lcg, width: u32, height: u32, half: Half) -> Stroke {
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
        color: COLORS[rng.next(5) as usize],
        width: 1 + rng.next(12) as u8,
    }
}

/// An ordered log of accepted strokes over both halves.
fn log(seed: u64, width: u32, height: u32, count: usize) -> Vec<(Half, Stroke)> {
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

fn reference(width: u32, height: u32, log: &[(Half, Stroke)]) -> Framebuffer {
    let mut frame = Framebuffer::new(width, height).unwrap();
    for (half, stroke) in log {
        frame.apply(*half, stroke).unwrap();
    }
    frame
}

/// Draw each half's strokes, in log order, on its own thread. `pause` picks
/// strokes after which a thread yields, to vary the interleaving.
fn parallel(width: u32, height: u32, log: &[(Half, Stroke)], pause: u64) -> Vec<u8> {
    let frame = SplitFramebuffer::new(width, height).unwrap();
    let mut left = frame.claim(Half::Left).unwrap();
    let mut right = frame.claim(Half::Right).unwrap();
    thread::scope(|scope| {
        for writer in [&mut left, &mut right] {
            scope.spawn(move || {
                let half = writer.half();
                for (i, (_, stroke)) in log.iter().filter(|(h, _)| *h == half).enumerate() {
                    writer.apply(stroke).unwrap();
                    if (i as u64 + pause).is_multiple_of(3) {
                        thread::yield_now();
                    }
                }
            });
        }
    });
    HalfWriter::snapshot(&left, &right).unwrap()
}

fn sizes() -> &'static [(u32, u32)] {
    if cfg!(miri) {
        &[(2, 1), (5, 3), (8, 4)]
    } else {
        &[(2, 1), (3, 3), (5, 2), (8, 4), (9, 7), (16, 9), (33, 20)]
    }
}

fn strokes() -> usize {
    if cfg!(miri) {
        12
    } else {
        200
    }
}

#[test]
fn parallel_output_matches_the_safe_reference() {
    for &(width, height) in sizes() {
        for seed in 0..if cfg!(miri) { 2 } else { 8 } {
            let log = log(seed, width, height, strokes());
            let expected = reference(width, height, &log);
            for pause in 0..3 {
                assert_eq!(
                    parallel(width, height, &log, pause),
                    expected.pixels(),
                    "{width}x{height}, seed {seed}, pause {pause}"
                );
            }
        }
    }
}

#[test]
fn strokes_of_one_half_are_drawn_in_order() {
    let red = Stroke {
        start: Point { x: 1, y: 1 },
        end: Point { x: 2, y: 2 },
        color: Color::Red,
        width: 3,
    };
    let blue = Stroke {
        color: Color::Blue,
        ..red.clone()
    };
    let forward = [(Half::Left, red.clone()), (Half::Left, blue.clone())];
    let backward = [(Half::Left, blue), (Half::Left, red)];
    let (a, b) = (parallel(8, 4, &forward, 0), parallel(8, 4, &backward, 0));
    assert_ne!(a, b, "overlapping strokes: order matters");
    assert_eq!(a, reference(8, 4, &forward).pixels());
    assert_eq!(b, reference(8, 4, &backward).pixels());
}

#[test]
fn each_half_has_one_writer_until_it_is_dropped() {
    let frame = SplitFramebuffer::new(8, 4).unwrap();
    let left = frame.claim(Half::Left).unwrap();
    assert!(frame.claim(Half::Left).is_none());
    let right = frame.claim(Half::Right).unwrap();
    assert!(frame.claim(Half::Right).is_none());
    drop(left);
    let left = frame.claim(Half::Left).expect("released by drop");
    assert_eq!((left.half(), right.half()), (Half::Left, Half::Right));
}

#[test]
fn a_panicking_worker_releases_its_half() {
    let frame = SplitFramebuffer::new(8, 4).unwrap();
    let writer = frame.claim(Half::Left).unwrap();
    let worker = thread::spawn(move || {
        let _writer = writer;
        panic!("simulated worker failure");
    });
    assert!(worker.join().is_err());
    assert!(frame.claim(Half::Left).is_some());
}

#[test]
fn a_half_reclaimed_on_another_thread_sees_earlier_writes() {
    // The first writer draws and is dropped on another thread, with no join
    // before the half is claimed again here. Only the Release/Acquire pair on
    // the claim flag orders those writes before the snapshot's reads; Miri's
    // race detector would report a race without it.
    let log = log(7, 8, 4, 6);
    let left_log: Vec<_> = log
        .iter()
        .filter(|(h, _)| *h == Half::Left)
        .cloned()
        .collect();
    let frame = SplitFramebuffer::new(8, 4).unwrap();
    let mut first = frame.claim(Half::Left).unwrap();
    let worker = thread::spawn(move || {
        for (_, stroke) in &left_log {
            first.apply(stroke).unwrap();
        }
    });
    let left = loop {
        if let Some(writer) = frame.claim(Half::Left) {
            break writer;
        }
        thread::yield_now();
    };
    let right = frame.claim(Half::Right).unwrap();
    let left_only: Vec<_> = log
        .iter()
        .filter(|(h, _)| *h == Half::Left)
        .cloned()
        .collect();
    assert_eq!(
        HalfWriter::snapshot(&left, &right).unwrap(),
        reference(8, 4, &left_only).pixels()
    );
    worker.join().unwrap();
}

#[test]
fn snapshot_needs_both_writers_of_the_same_framebuffer() {
    let a = SplitFramebuffer::new(8, 4).unwrap();
    let b = SplitFramebuffer::new(8, 4).unwrap();
    let (a_left, a_right) = (a.claim(Half::Left).unwrap(), a.claim(Half::Right).unwrap());
    let b_right = b.claim(Half::Right).unwrap();
    assert_eq!(
        HalfWriter::snapshot(&a_left, &b_right).err(),
        Some("writers belong to different framebuffers")
    );
    assert_eq!(
        HalfWriter::snapshot(&a_right, &a_left).err(),
        Some("snapshot needs the left and right writers")
    );
    assert!(HalfWriter::snapshot(&a_left, &a_right).is_ok());
}

#[test]
fn invalid_strokes_change_nothing() {
    let frame = SplitFramebuffer::new(8, 4).unwrap();
    let mut left = frame.claim(Half::Left).unwrap();
    let right = frame.claim(Half::Right).unwrap();
    let mut bad = Stroke {
        start: Point { x: 1, y: 1 },
        end: Point { x: 4, y: 1 }, // column 4 is the right half's
        color: Color::Red,
        width: 2,
    };
    assert!(left.apply(&bad).is_err());
    bad.end.x = 2;
    bad.width = 0;
    assert!(left.apply(&bad).is_err());
    bad.width = 2;
    bad.end.y = 4; // below the canvas
    assert!(left.apply(&bad).is_err());
    let blank = Framebuffer::new(8, 4).unwrap();
    assert_eq!(HalfWriter::snapshot(&left, &right).unwrap(), blank.pixels());
}

#[test]
fn clear_whitens_only_its_own_half() {
    let (width, height) = (9, 5);
    let log = log(3, width, height, 30);
    let frame = SplitFramebuffer::new(width, height).unwrap();
    let mut left = frame.claim(Half::Left).unwrap();
    let mut right = frame.claim(Half::Right).unwrap();
    for (half, stroke) in &log {
        match half {
            Half::Left => left.apply(stroke).unwrap(),
            Half::Right => right.apply(stroke).unwrap(),
        }
    }
    left.clear();
    let right_only: Vec<_> = log
        .iter()
        .filter(|(h, _)| *h == Half::Right)
        .cloned()
        .collect();
    assert_eq!(
        HalfWriter::snapshot(&left, &right).unwrap(),
        reference(width, height, &right_only).pixels()
    );
}

#[test]
fn invalid_dimensions_are_rejected() {
    assert!(
        SplitFramebuffer::new(1, 4).is_err(),
        "each half needs a column"
    );
    assert!(SplitFramebuffer::new(8, 0).is_err());
    assert!(SplitFramebuffer::new(16385, 1).is_err());
}
