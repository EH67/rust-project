//! Tests of the unsafe split framebuffer against the safe reference rasterizer.
//! Small canvases keep them fast under Miri:
//! `cargo +nightly miri test --test split_framebuffer`.
use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Point, Stroke},
    rasterizer::Framebuffer,
    split_framebuffer::{HalfWriter, SplitFramebuffer},
};
use std::thread;

mod common;
use common::{log, only, reference};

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
    let left_log = only(&log, Half::Left);
    let expected = reference(8, 4, &left_log);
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
    assert_eq!(
        HalfWriter::snapshot(&left, &right).unwrap(),
        expected.pixels()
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
    assert_eq!(
        HalfWriter::snapshot(&left, &right).unwrap(),
        reference(width, height, &only(&log, Half::Right)).pixels()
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
