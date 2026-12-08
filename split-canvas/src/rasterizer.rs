//! Deterministic, non-antialiased reference renderer. Integer coordinates are pixel centers.
use crate::protocol::{Color, Half, Stroke};

/// Bound dimensions to keep arithmetic and allocations predictable on every target.
pub const MAX_DIMENSION: u32 = 16384;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framebuffer {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Framebuffer {
    pub fn new(width: u32, height: u32) -> Result<Self, &'static str> {
        if !(2..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
            return Err("invalid dimensions");
        }
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("dimensions overflow")?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(len)
            .map_err(|_| "allocation failed")?;
        pixels.resize(len, 255);
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    /// Row-major RGBA8 pixels, initially opaque white.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Apply one accepted segment, clipping its entire footprint to its owner's half.
    /// Invalid input is rejected without changing any pixels.
    pub fn apply(&mut self, half: Half, stroke: &Stroke) -> Result<(), &'static str> {
        let color = rgba(stroke.color);
        let width = self.width as usize;
        let pixels = &mut self.pixels;
        for_each_covered(self.width, self.height, half, stroke, |x, y| {
            let i = ((y as usize * width) + x as usize) * 4;
            pixels[i..i + 4].copy_from_slice(&color);
        })
    }

    /// Wrap row-major RGBA pixels, such as a snapshot of the parallel renderer.
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, &'static str> {
        let expected = Self::new(width, height)?.pixels.len();
        if pixels.len() != expected {
            return Err("pixel length does not match dimensions");
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }
}

/// RGBA bytes for a palette color.
pub fn rgba(color: Color) -> [u8; 4] {
    match color {
        Color::Black => [0, 0, 0, 255],
        Color::Red => [255, 0, 0, 255],
        Color::Blue => [0, 0, 255, 255],
        Color::Green => [0, 128, 0, 255],
        Color::White => [255, 255, 255, 255],
        Color::Yellow => [255, 210, 0, 255],
        Color::Orange => [255, 128, 0, 255],
        Color::Pink => [235, 72, 151, 255],
        Color::Purple => [139, 77, 205, 255],
        Color::Brown => [139, 83, 48, 255],
        Color::Teal => [0, 150, 150, 255],
    }
}

/// First and last column (inclusive) of `half` in a canvas `width` pixels wide.
/// Left owns `0..width/2`, right owns `width/2..width`; needs `width >= 2`.
pub fn half_columns(width: u32, half: Half) -> (u32, u32) {
    let split = width / 2;
    match half {
        Half::Left => (0, split - 1),
        Half::Right => (split, width - 1),
    }
}

/// Call `paint(x, y)` once for every pixel the stroke covers, with its whole
/// footprint clipped to `half` of a `width` x `height` canvas. The stroke is
/// checked first; if it is invalid, `paint` is never called. Pixels are visited
/// row by row, so every caller paints the same set in the same order.
pub fn for_each_covered(
    width: u32,
    height: u32,
    half: Half,
    stroke: &Stroke,
    mut paint: impl FnMut(u32, u32),
) -> Result<(), &'static str> {
    if !(2..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
        return Err("invalid dimensions");
    }
    if !(1..=32).contains(&stroke.width) {
        return Err("invalid brush width");
    }
    let (min_half, max_half) = half_columns(width, half);
    for p in [stroke.start, stroke.end] {
        if p.x < min_half || p.x > max_half || p.y >= height {
            return Err("endpoint outside assigned half");
        }
    }
    let radius = u32::from(stroke.width).div_ceil(2);
    let min_x = stroke
        .start
        .x
        .min(stroke.end.x)
        .saturating_sub(radius)
        .max(min_half);
    let max_x = stroke
        .start
        .x
        .max(stroke.end.x)
        .saturating_add(radius)
        .min(max_half);
    let min_y = stroke.start.y.min(stroke.end.y).saturating_sub(radius);
    let max_y = stroke
        .start
        .y
        .max(stroke.end.y)
        .saturating_add(radius)
        .min(height - 1);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if covered(x, y, stroke) {
                paint(x, y);
            }
        }
    }
    Ok(())
}

// Compare four times the squared distance with width squared. For projections
// inside the segment, use cross² / length²; endpoints use ordinary distance.
// The dimension cap keeps all intermediate values safely within i128.
fn covered(x: u32, y: u32, s: &Stroke) -> bool {
    let ax = i128::from(s.start.x);
    let ay = i128::from(s.start.y);
    let dx = i128::from(s.end.x) - ax;
    let dy = i128::from(s.end.y) - ay;
    let px = i128::from(x) - ax;
    let py = i128::from(y) - ay;
    let length = dx * dx + dy * dy;
    let dot = px * dx + py * dy;
    let width_sq = i128::from(s.width).pow(2);
    if length == 0 || dot <= 0 {
        return 4 * (px * px + py * py) <= width_sq;
    }
    if dot >= length {
        let ex = px - dx;
        let ey = py - dy;
        return 4 * (ex * ex + ey * ey) <= width_sq;
    }
    let cross = px * dy - py * dx;
    4 * cross * cross <= width_sq * length
}
