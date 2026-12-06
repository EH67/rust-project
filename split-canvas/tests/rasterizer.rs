use split_canvas_phase1_prototype::{
    protocol::{Color, Half, Point, Stroke},
    rasterizer::Framebuffer,
};

fn stroke(a: (u32, u32), b: (u32, u32), width: u8, color: Color) -> Stroke {
    Stroke {
        start: Point { x: a.0, y: a.1 },
        end: Point { x: b.0, y: b.1 },
        width,
        color,
    }
}
fn pixel(f: &Framebuffer, x: usize, y: usize) -> &[u8] {
    let i = (y * f.width() as usize + x) * 4;
    &f.pixels()[i..i + 4]
}

#[test]
fn pixel_center_rule_and_inclusive_ties() {
    let mut f = Framebuffer::new(10, 8).unwrap();
    f.apply(Half::Left, &stroke((2, 3), (2, 3), 2, Color::Black))
        .unwrap();
    assert_eq!(pixel(&f, 2, 3), &[0, 0, 0, 255]);
    assert_eq!(pixel(&f, 3, 3), &[0, 0, 0, 255]);
    assert_eq!(pixel(&f, 3, 4), &[255, 255, 255, 255]);
}

#[test]
fn clips_thick_segments_on_both_sides_of_even_and_odd_seams() {
    for w in [8, 9] {
        for half in [Half::Left, Half::Right] {
            let mut f = Framebuffer::new(w, 7).unwrap();
            let split = w / 2;
            let x = if half == Half::Left { split - 1 } else { split };
            f.apply(half, &stroke((x, 0), (x, 6), 8, Color::Red))
                .unwrap();
            for y in 0..7 {
                for x in 0..w {
                    if (half == Half::Left && x >= split) || (half == Half::Right && x < split) {
                        assert_eq!(pixel(&f, x as usize, y as usize), &[255, 255, 255, 255]);
                    }
                }
            }
        }
    }
}

#[test]
fn segments_replay_in_order_and_clip_edges() {
    let log = [
        stroke((0, 0), (3, 0), 3, Color::Red),
        stroke((2, 0), (2, 5), 1, Color::Blue),
        stroke((0, 5), (3, 2), 2, Color::Green),
        stroke((2, 2), (2, 2), 1, Color::Black),
    ];
    let mut live = Framebuffer::new(8, 6).unwrap();
    for s in &log {
        live.apply(Half::Left, s).unwrap();
    }
    let mut replay = Framebuffer::new(8, 6).unwrap();
    for s in &log {
        replay.apply(Half::Left, s).unwrap();
    }
    assert_eq!(live, replay);
    assert_eq!(pixel(&live, 2, 0), &[0, 0, 255, 255]);
    let mut reverse = Framebuffer::new(8, 6).unwrap();
    for s in log.iter().rev() {
        reverse.apply(Half::Left, s).unwrap();
    }
    assert_ne!(live, reverse);
}

#[test]
fn invalid_input_does_not_mutate() {
    assert!(Framebuffer::new(1, 1).is_err());
    assert!(Framebuffer::new(u32::MAX, u32::MAX).is_err());
    let mut f = Framebuffer::new(8, 6).unwrap();
    let initial = f.clone();
    for s in [
        stroke((0, 0), (4, 0), 1, Color::Black),
        stroke((0, 0), (0, 0), 0, Color::Black),
        stroke((0, 0), (u32::MAX, 0), 32, Color::Black),
    ] {
        assert!(f.apply(Half::Left, &s).is_err());
        assert_eq!(f, initial);
    }
}
