# Split Canvas

Two-player drawing game. The application lives in [`split-canvas`](split-canvas).

## Prerequisites

- Rust/Cargo (via [rustup](https://rustup.rs/))
- A current web browser
- `cloudflared` only to share the game publicly: [install](https://developers.cloudflare.com/tunnel/downloads/)
- Node.js only for the optional WASM pixel test

## Setup

```sh
cd split-canvas
rustup target add wasm32-unknown-unknown
cargo build --lib --release --target wasm32-unknown-unknown
```

## Commands

```sh
# Start the game server (also prints the admin token)
cargo run --bin server -- --seconds 30

# Start the local read-only audience window (second terminal)
cargo run --bin client

# Expose only the game server publicly (third terminal; optional)
cloudflared tunnel --url http://localhost:8080

# Rebuild after rasterizer/palette changes
cargo build --lib --release --target wasm32-unknown-unknown

# Checks
cargo test
cargo test --test wasm_pixels -- --ignored
cargo clippy --all-targets
cargo fmt --check
```

## Websites

- Players: `http://127.0.0.1:8080/`, or the `https://…trycloudflare.com` URL printed by `cloudflared`.
- Admin (host only): `http://localhost:8081/`. Copy the `Admin token:` printed by the server terminal; keep it private.
- Cloudflare tunnel download: <https://developers.cloudflare.com/tunnel/downloads/>
