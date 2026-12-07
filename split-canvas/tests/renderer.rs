//! The parallel renderer's worker threads, compared with the safe reference on
//! the full 1024 x 768 canvas.
use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Point, Stroke, HEIGHT, WIDTH},
    rasterizer::{half_columns, Framebuffer},
    renderer::ParallelRenderer,
};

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

fn log(seed: u64, count: usize) -> Vec<(Half, Stroke)> {
    let colors = [
        Color::Black,
        Color::Red,
        Color::Blue,
        Color::Green,
        Color::White,
    ];
    let mut rng = Lcg(seed);
    (0..count)
        .map(|_| {
            let half = if rng.next(2) == 0 {
                Half::Left
            } else {
                Half::Right
            };
            let (first, last) = half_columns(WIDTH, half);
            let mut point = || Point {
                x: first + rng.next(last - first + 1),
                y: rng.next(HEIGHT),
            };
            let (start, end) = (point(), point());
            let stroke = Stroke {
                start,
                end,
                color: colors[rng.next(5) as usize],
                width: 1 + rng.next(32) as u8,
            };
            (half, stroke)
        })
        .collect()
}

fn reference(log: &[(Half, Stroke)]) -> Framebuffer {
    let mut frame = Framebuffer::new(WIDTH, HEIGHT).unwrap();
    for (half, stroke) in log {
        frame.apply(*half, stroke).unwrap();
    }
    frame
}

#[tokio::test]
async fn every_snapshot_contains_exactly_the_strokes_submitted_before_it() {
    let renderer = ParallelRenderer::new(WIDTH, HEIGHT).unwrap();
    let log = log(42, 1500);
    let mut submitted = 0;
    for checkpoint in [0, 1, 10, 500, 1500] {
        for (half, stroke) in &log[submitted..checkpoint] {
            renderer.submit(*half, stroke.clone()).unwrap();
        }
        submitted = checkpoint;
        assert_eq!(
            renderer.snapshot().await.unwrap(),
            reference(&log[..checkpoint]),
            "after {checkpoint} strokes"
        );
    }
}

#[tokio::test]
async fn clear_follows_the_strokes_queued_before_it() {
    let renderer = ParallelRenderer::new(WIDTH, HEIGHT).unwrap();
    let (before, after) = (log(1, 300), log(2, 300));
    for (half, stroke) in &before {
        renderer.submit(*half, stroke.clone()).unwrap();
    }
    renderer.clear().unwrap();
    for (half, stroke) in &after {
        renderer.submit(*half, stroke.clone()).unwrap();
    }
    assert_eq!(renderer.snapshot().await.unwrap(), reference(&after));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_snapshots_do_not_deadlock_or_tear() {
    let renderer = std::sync::Arc::new(ParallelRenderer::new(WIDTH, HEIGHT).unwrap());
    let log = log(9, 400);
    for (half, stroke) in &log {
        renderer.submit(*half, stroke.clone()).unwrap();
    }
    let expected = reference(&log);
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let renderer = renderer.clone();
            tokio::spawn(async move { renderer.snapshot().await.unwrap() })
        })
        .collect();
    for task in tasks {
        assert_eq!(task.await.unwrap(), expected);
    }
}
