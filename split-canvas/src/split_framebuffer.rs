//! One RGBA framebuffer whose left and right halves two threads write at the
//! same time, without locks. This module is the crate's whole `unsafe`
//! boundary; the safety argument (hazards, invariants I1–I4, how they are
//! established and maintained) is in `SAFETY.md`.
//!
//! - [`SplitFramebuffer`] owns the pixels and one claim flag per half.
//! - [`HalfWriter`] is the capability to write one half. Only
//!   [`SplitFramebuffer::claim`] creates one, at most one per half at a time
//!   (I1). It cannot be built or cloned outside this module:
//!
//! ```compile_fail
//! # use split_canvas_phase1_prototype::{split_framebuffer::*, protocol::Half};
//! let frame = SplitFramebuffer::new(8, 4).unwrap();
//! let writer = frame.claim(Half::Left).unwrap();
//! let copy = writer.clone(); // HalfWriter is not Clone
//! ```
//!
//! ```compile_fail
//! # use split_canvas_phase1_prototype::{split_framebuffer::*, protocol::Half};
//! # use std::sync::Arc;
//! let frame = SplitFramebuffer::new(8, 4).unwrap();
//! let forged = HalfWriter { frame, half: Half::Left, first: 0, last: 3 }; // private fields
//! ```
//!
//! - Writes need `&mut HalfWriter` and stay inside the writer's columns (I2, I3).
//! - [`HalfWriter::snapshot`] reads the whole picture while borrowing both
//!   writers, so neither half can be written during the copy.
//!
//! The interface is sound however it is called: misuse can leave pixels
//! unpainted, return an error or panic, but cannot cause a data race or an
//! out-of-bounds access.
#![allow(unsafe_code)]

use crate::{
    protocol::{Half, Stroke},
    rasterizer::{for_each_covered, half_columns, rgba, MAX_DIMENSION},
};
use std::{
    cell::UnsafeCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

const WHITE: [u8; 4] = [255, 255, 255, 255];

/// Row-major RGBA pixels shared by the two half writers.
pub struct SplitFramebuffer {
    width: u32,
    height: u32,
    /// `width * height * 4` bytes. `UnsafeCell` because the two writers write
    /// their disjoint halves through shared references.
    pixels: Box<[UnsafeCell<u8>]>,
    /// `claimed[i]` is true exactly while a `HalfWriter` for half `i` exists (I1).
    claimed: [AtomicBool; 2],
}

// SAFETY: shared access to `pixels` happens only in `write_pixel`, called by
// the unique writer of a half (I1) for pixels of that half (I2) through
// `&mut HalfWriter`, and in `snapshot`, which holds both unique writers so no
// write can run concurrently (I3). Halves are disjoint, so no byte is written
// by two threads or written while read. See SAFETY.md.
unsafe impl Sync for SplitFramebuffer {}

fn slot(half: Half) -> usize {
    match half {
        Half::Left => 0,
        Half::Right => 1,
    }
}

impl SplitFramebuffer {
    /// A white canvas. Dimensions follow `rasterizer::Framebuffer::new`, so each
    /// half has at least one column.
    pub fn new(width: u32, height: u32) -> Result<Arc<Self>, &'static str> {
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
        pixels.resize_with(len, || UnsafeCell::new(255));
        Ok(Arc::new(Self {
            width,
            height,
            pixels: pixels.into_boxed_slice(),
            claimed: [AtomicBool::new(false), AtomicBool::new(false)],
        }))
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The writer for `half`, or `None` while another writer for it exists.
    pub fn claim(self: &Arc<Self>, half: Half) -> Option<HalfWriter> {
        // Acquire pairs with the Release in `HalfWriter::drop`: every write by
        // a previous writer of this half happens before this writer's writes.
        self.claimed[slot(half)]
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        let (first, last) = half_columns(self.width, half);
        Some(HalfWriter {
            frame: Arc::clone(self),
            half,
            first,
            last,
        })
    }

    /// Write one pixel of the half whose columns are `first..=last`.
    /// Callers: only `HalfWriter`, through `&mut self`.
    fn write_pixel(&self, first: u32, last: u32, x: u32, y: u32, color: [u8; 4]) {
        // I2 is checked here, on every write, so it does not rely on the
        // stroke arithmetic being correct.
        assert!(
            (first..=last).contains(&x) && y < self.height,
            "pixel ({x}, {y}) outside the writer's half"
        );
        let start = (y as usize * self.width as usize + x as usize) * 4;
        // Bounds-checked: a wrong index panics instead of leaving the buffer.
        let cells = &self.pixels[start..start + 4];
        // SAFETY: these 4 bytes belong to pixel (x, y), which lies in the
        // caller's half (checked above). That half has exactly one writer (I1),
        // which is calling through `&mut`, so no other thread writes these bytes
        // now, and `snapshot` cannot run while this `&mut` exists (I3). The other
        // half's bytes are disjoint. `color` is a local array, so it cannot
        // overlap the buffer.
        unsafe {
            std::ptr::copy_nonoverlapping(color.as_ptr(), UnsafeCell::raw_get(cells.as_ptr()), 4);
        }
    }
}

/// The capability to write one half of one [`SplitFramebuffer`]. At most one
/// exists per half at a time; dropping it releases the half.
pub struct HalfWriter {
    frame: Arc<SplitFramebuffer>,
    half: Half,
    first: u32,
    last: u32,
}

impl HalfWriter {
    pub fn half(&self) -> Half {
        self.half
    }

    /// Draw one stroke, clipped to this half, with the same pixel rule as the
    /// safe reference. An invalid stroke changes nothing.
    pub fn apply(&mut self, stroke: &Stroke) -> Result<(), &'static str> {
        let frame = &*self.frame;
        let (first, last, color) = (self.first, self.last, rgba(stroke.color));
        for_each_covered(frame.width, frame.height, self.half, stroke, |x, y| {
            frame.write_pixel(first, last, x, y, color)
        })
    }

    /// Paint this half white.
    pub fn clear(&mut self) {
        let frame = &*self.frame;
        for y in 0..frame.height {
            for x in self.first..=self.last {
                frame.write_pixel(self.first, self.last, x, y, WHITE);
            }
        }
    }

    /// Copy the whole picture as row-major RGBA. Holding `&` to both writers
    /// of one framebuffer means neither can write during the copy.
    pub fn snapshot(left: &HalfWriter, right: &HalfWriter) -> Result<Vec<u8>, &'static str> {
        if !Arc::ptr_eq(&left.frame, &right.frame) {
            return Err("writers belong to different framebuffers");
        }
        if left.half != Half::Left || right.half != Half::Right {
            return Err("snapshot needs the left and right writers");
        }
        Ok(left
            .frame
            .pixels
            .iter()
            // SAFETY: the caller holds `&` to the only writer of each half (I1),
            // and writes need `&mut` (I3), so no thread writes any byte while
            // this copy runs. Earlier writes happen before this read: the
            // writers reached this thread through some synchronizing handover
            // (a channel, a join), as every cross-thread move in safe Rust does.
            .map(|cell| unsafe { *cell.get() })
            .collect())
    }
}

impl Drop for HalfWriter {
    fn drop(&mut self) {
        // Release pairs with the Acquire in `claim` (see SAFETY.md, hazard 5).
        self.frame.claimed[slot(self.half)].store(false, Ordering::Release);
    }
}
