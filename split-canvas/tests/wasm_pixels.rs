//! Full-frame WASM/native comparison. Build the WASM module first; see README.
use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Point, Stroke, HEIGHT, WIDTH},
    rasterizer::Framebuffer,
    renderer::ParallelRenderer,
};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn wasm(log: &[(Half, Stroke)]) -> Vec<u8> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut process = Command::new("node")
        .arg(root.join("tests/wasm_pixels.cjs"))
        .arg(root.join("target/wasm32-unknown-unknown/release/split_canvas_phase1_prototype.wasm"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("Node.js required");
    process
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(log).unwrap())
        .unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success(), "WASM test failed");
    output.stdout
}

#[tokio::test]
#[ignore = "requires Node.js and a release WASM build; see README"]
async fn full_frames_match_for_live_and_replayed_strokes() {
    let stroke = |x0, y0, x1, y1, width, color| Stroke {
        start: Point { x: x0, y: y0 },
        end: Point { x: x1, y: y1 },
        width,
        color,
    };
    let log = vec![
        (Half::Left, stroke(511, 0, 511, 100, 32, Color::Red)),
        (Half::Right, stroke(512, 0, 512, 100, 32, Color::Blue)),
        (Half::Left, stroke(0, 767, 200, 650, 7, Color::Green)),
        (Half::Right, stroke(1023, 767, 700, 400, 8, Color::Black)),
        (Half::Left, stroke(511, 50, 511, 50, 5, Color::White)),
        (Half::Left, stroke(100, 100, 150, 130, 7, Color::Yellow)),
        (Half::Right, stroke(800, 110, 820, 140, 9, Color::Orange)),
        (Half::Left, stroke(200, 150, 220, 160, 5, Color::Pink)),
        (Half::Right, stroke(600, 250, 630, 280, 8, Color::Purple)),
        (Half::Left, stroke(300, 250, 310, 290, 4, Color::Brown)),
        (Half::Right, stroke(900, 300, 950, 330, 6, Color::Teal)),
    ];
    let renderer = ParallelRenderer::new(WIDTH, HEIGHT).unwrap();
    let mut reference = Framebuffer::new(WIDTH, HEIGHT).unwrap();
    for (i, (half, stroke)) in log.iter().enumerate() {
        reference.apply(*half, stroke).unwrap();
        renderer.submit(*half, stroke.clone()).unwrap();
        assert_eq!(
            wasm(&log[..=i]),
            reference.pixels(),
            "WASM live checkpoint {i}"
        );
        assert_eq!(
            renderer.snapshot().await.unwrap().pixels(),
            reference.pixels(),
            "parallel checkpoint {i}"
        );
    }
    assert_eq!(wasm(&log), reference.pixels(), "fresh WASM replay");
}
