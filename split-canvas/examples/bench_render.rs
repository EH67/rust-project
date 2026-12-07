//! Compare the safe single-threaded framebuffer with the parallel renderer on
//! one round's worth of strokes. Run with:
//! `cargo run --release --example bench_render`
use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Point, Stroke, HEIGHT, WIDTH},
    rasterizer::{half_columns, Framebuffer},
    renderer::ParallelRenderer,
};
use std::time::{Duration, Instant};

const STROKES: usize = 20_000;
const RUNS: usize = 5;

fn log() -> Vec<(Half, Stroke)> {
    let mut state = 1u64;
    let mut next = |bound: u32| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) % u64::from(bound)) as u32
    };
    (0..STROKES)
        .map(|i| {
            let half = if i % 2 == 0 { Half::Left } else { Half::Right };
            let (first, last) = half_columns(WIDTH, half);
            let x = first + next(last - first + 1);
            let y = next(HEIGHT);
            // Short segments, like pointer input sampled every few milliseconds.
            let end = Point {
                x: (x + next(9)).min(last),
                y: (y + next(9)).min(HEIGHT - 1),
            };
            let stroke = Stroke {
                start: Point { x, y },
                end,
                color: Color::Black,
                width: 1 + next(16) as u8,
            };
            (half, stroke)
        })
        .collect()
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

#[tokio::main]
async fn main() {
    let log = log();
    let mut safe_times = Vec::new();
    let mut parallel_times = Vec::new();
    let mut last = None;
    for _ in 0..RUNS {
        let start = Instant::now();
        let mut frame = Framebuffer::new(WIDTH, HEIGHT).unwrap();
        for (half, stroke) in &log {
            frame.apply(*half, stroke).unwrap();
        }
        safe_times.push(start.elapsed());

        let renderer = ParallelRenderer::new(WIDTH, HEIGHT).unwrap();
        let start = Instant::now();
        for (half, stroke) in &log {
            renderer.submit(*half, stroke.clone()).unwrap();
        }
        let snapshot = renderer.snapshot().await.unwrap();
        parallel_times.push(start.elapsed());
        assert_eq!(snapshot, frame, "outputs differ");
        last = Some(snapshot);
    }
    drop(last);
    let (safe, parallel) = (median(safe_times), median(parallel_times));
    println!("{STROKES} strokes on {WIDTH}x{HEIGHT}, median of {RUNS} runs (outputs identical):");
    println!("  safe, 1 thread:        {safe:?}");
    println!("  parallel, 2 workers:   {parallel:?}  (includes queueing and one snapshot)");
    println!(
        "  ratio safe/parallel:   {:.2}",
        safe.as_secs_f64() / parallel.as_secs_f64()
    );
}
