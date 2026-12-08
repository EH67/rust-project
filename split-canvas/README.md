# Split Canvas

A two-player drawing game. Each player draws one half of a canvas from a secret prompt and sees only their own half; the audience sees both halves but not the prompt. When the timer runs out, everyone sees the whole canvas and the prompt.

## Run it

From this folder:

```sh
rustup target add wasm32-unknown-unknown # once
cargo build --lib --release --target wasm32-unknown-unknown # rebuild after rasterizer changes
cargo run --bin server -- --seconds 30   # game server + presenter console
cargo run --bin client                   # read-only audience window (second terminal)
```

Open `http://127.0.0.1:8080/` in two browser tabs and join. Open `http://localhost:8081/` (or `http://127.0.0.1:8081/`) on the host, enter the admin token printed in the server terminal, assign the players and start. Keep the token private. The presenter console remains available; `help` lists its commands. Server options: `--port N` (still localhost only), `--seconds N` (default 90) and `--prompts FILE` (one prompt per line, used in order). The audience window takes an optional WebSocket URL, such as `ws://127.0.0.1:8090/ws`.

Both listeners bind only to 127.0.0.1. Do not expose the admin listener through a tunnel; the game listener is reserved for the Phase 10 tunnel test.

## Code

- `src/protocol.rs`: versioned JSON messages and validation.
- `src/rasterizer.rs`: the safe reference framebuffer and segment rasterizer; `src/wasm.rs` exports it to WebAssembly.
- `src/round.rs`: the serialized round state machine.
- `src/split_framebuffer.rs`: the crate's only `unsafe` code, one framebuffer whose two halves are written by two threads at once. The safety argument is in `SAFETY.md`.
- `src/renderer.rs`: one worker thread per half drawing accepted strokes into the split framebuffer, with snapshots that wait for both workers.
- `src/game.rs`: the authoritative event loop that owns the round, the deadline timer, the parallel renderer and session tokens, with one bounded, ordered queue per connection.
- `src/net.rs`: the public game listener: the player page and the `/ws` WebSocket, with message size and rate limits.
- `src/bin/server.rs`: the server and its presenter console. `src/bin/client.rs`: the audience window.
- `index.html`: the minimal player page. Its token lives in `sessionStorage` (per tab, never in a URL).

## Check it

```sh
cargo test                   # all tests; tests/net.rs uses real sockets
cargo test --test wasm_pixels -- --ignored # requires Node.js and the WASM build above
cargo clippy --all-targets
cargo fmt --check
cargo +nightly miri test --test split_framebuffer   # needs: rustup +nightly component add miri
cargo run --release --example bench_render         # safe vs parallel renderer timing
```

## Rasterizer demonstration

The player page and the separate local `/raster` demonstration use the Rust framebuffer compiled to WebAssembly. The server reads the module from this crate's `target/wasm32-unknown-unknown/release` directory, independent of the server's working directory. Rebuild the module after rasterizer changes. If the module is unavailable, the player page displays an error and does not join the game.
