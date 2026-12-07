//! Shared protocol for the future authoritative game server and clients.
#[cfg(not(target_arch = "wasm32"))]
pub mod game;
#[cfg(not(target_arch = "wasm32"))]
pub mod net;
pub mod protocol;
pub mod rasterizer;
pub mod round;
#[cfg(target_arch = "wasm32")]
mod wasm;
