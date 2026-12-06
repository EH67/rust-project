//! Shared protocol for the future authoritative game server and clients.
pub mod protocol;
pub mod rasterizer;
pub mod round;
#[cfg(target_arch = "wasm32")]
mod wasm;
