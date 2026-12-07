# Phase 1 feasibility prototype

This disposable prototype checks browser drawing and WebSocket broadcast only. It deliberately has no roles, security, persistence, ordering guarantees, reconnection, clipping, bounded client buffers, game logic or admin interface. Do not expose it to an untrusted network or use it for the final demo.

Run `cargo run --bin server`, then run `cargo run --bin client` in a second terminal to open the read-only Rust audience window. Open `http://127.0.0.1:8080/` in two browser tabs or windows. Dragging in either browser sends dots to all connected windows. The Rust audience window cannot draw. This only checks local behavior, not multiple laptops, casting or Cloudflare. A public tunnel must wait until authorization, validation and bounded resource handling have been implemented; do not tunnel this prototype as-is.

The server serves the browser page and relays messages; it does not itself open browser windows. The `client` binary is a separate native audience process, not the server.

The library in `src/protocol.rs` defines versioned JSON messages and validation for the future authoritative server. It is not connected to the prototype relay: the relay does not enforce roles or privacy. Run `cargo test` for protocol serialization and validation checks, and `cargo fmt --check` to check formatting. Stroke command IDs are included for future server-side deduplication; the prototype does not deduplicate them.

`src/round.rs` contains the tested serialized round state machine. `src/game.rs` runs it in a single authoritative Tokio event loop with the deadline timer, the safe reference framebuffer and one bounded, ordered outbound queue per connection; `tests/game.rs` drives it on a paused clock. The prototype server binary does not use the event loop yet, and the loop trusts its caller: tokens and presenter actions must be authenticated before reaching it.

The safe reference rasterizer is available as a separate local browser demonstration. Install the Rust WebAssembly target once with `rustup target add wasm32-unknown-unknown`, then run `cargo build --lib --release --target wasm32-unknown-unknown`. Start the server from this directory with `cargo run --bin server` and open `http://127.0.0.1:8080/raster`. This page draws locally using the Rust WebAssembly framebuffer; it is not connected to the WebSocket prototype or other clients. Rebuild the WebAssembly module after rasterizer changes.

For a controlled private LAN test, the prototype server must be changed to bind a LAN address, and the clients supplied `ws://HOST_IP:8080/ws`. Do this only on a trusted network. Secure `wss://` support and Cloudflare will need a separate protected test.
