//! Minimal single-threaded browser ABI. The pixel pointer remains valid until reset.
// `#[no_mangle]` counts as unsafe code because exported symbol names could
// clash at link time. These three names are unique to this module, and it has
// no `unsafe` blocks.
#![allow(unsafe_code)]
use crate::{
    protocol::{Color, Half, Point, Stroke},
    rasterizer::Framebuffer,
};
use std::cell::RefCell;

thread_local! { static FRAME: RefCell<Option<Framebuffer>> = const { RefCell::new(None) }; }

#[no_mangle]
pub extern "C" fn canvas_init(width: u32, height: u32) -> u32 {
    match Framebuffer::new(width, height) {
        Ok(frame) => {
            FRAME.with(|f| *f.borrow_mut() = Some(frame));
            1
        }
        Err(_) => 0,
    }
}

#[no_mangle]
pub extern "C" fn canvas_pixels() -> *const u8 {
    FRAME.with(|f| {
        f.borrow()
            .as_ref()
            .map_or(std::ptr::null(), |frame| frame.pixels().as_ptr())
    })
}

#[no_mangle]
pub extern "C" fn canvas_stroke(
    half: u32,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    width: u32,
    color: u32,
) -> u32 {
    let half = match half {
        0 => Half::Left,
        1 => Half::Right,
        _ => return 0,
    };
    let color = match color {
        0 => Color::Black,
        1 => Color::Red,
        2 => Color::Blue,
        3 => Color::Green,
        4 => Color::White,
        5 => Color::Yellow,
        6 => Color::Orange,
        7 => Color::Pink,
        8 => Color::Purple,
        9 => Color::Brown,
        10 => Color::Teal,
        _ => return 0,
    };
    let Ok(width) = u8::try_from(width) else {
        return 0;
    };
    let stroke = Stroke {
        start: Point { x: x0, y: y0 },
        end: Point { x: x1, y: y1 },
        width,
        color,
    };
    FRAME.with(|f| {
        u32::from(
            f.borrow_mut()
                .as_mut()
                .is_some_and(|frame| frame.apply(half, &stroke).is_ok()),
        )
    })
}
