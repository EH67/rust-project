//! The parallel renderer's worker threads, compared with the safe reference on
//! the full 1024 x 768 canvas. Only the event loop takes snapshots, one at a time.
use split_canvas_phase1_prototype::{
    protocol::{Half, Stroke, HEIGHT, WIDTH},
    renderer::ParallelRenderer,
};

mod common;

fn log(seed: u64, count: usize) -> Vec<(Half, Stroke)> {
    common::log(seed, WIDTH, HEIGHT, count)
}

fn reference(log: &[(Half, Stroke)]) -> split_canvas_phase1_prototype::rasterizer::Framebuffer {
    common::reference(WIDTH, HEIGHT, log)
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
