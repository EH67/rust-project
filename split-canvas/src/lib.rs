//! Split Canvas: shared protocol, rasterizers, round logic and server.
//!
//! `unsafe` is denied everywhere except `split_framebuffer`, which is the whole
//! unsafe boundary (see SAFETY.md), and `wasm`, which needs `#[no_mangle]`.
#![deny(unsafe_code)]
#[cfg(not(target_arch = "wasm32"))]
pub mod admin;
#[cfg(not(target_arch = "wasm32"))]
pub mod game;
#[cfg(not(target_arch = "wasm32"))]
pub mod net;
pub mod protocol;
pub mod rasterizer;
#[cfg(not(target_arch = "wasm32"))]
pub mod renderer;
pub mod round;
pub mod split_framebuffer;
#[cfg(target_arch = "wasm32")]
mod wasm;
