# Phase 1: requirements and architecture

This document records implementation defaults for the agreed one-round demo. They are adjustable; status in the implementation guide distinguishes a design from an implemented or hardware-tested system.

## Participants and displays

The host runs a Rust server, a local admin page, and an audience window. Remote participants connect through the public game URL and enter a display name. Names are labels, not credentials. A presenter assigns two connected sessions to the left and right slots; additional sessions may watch but cannot draw. The audience sees both halves without the prompt while drawing. Each assigned player receives the prompt and only their own half during drawing; after the round ends, both players may receive the full canvas and the audience sees the prompt.

## Round and session lifecycle

The server actor owns `Lobby`, `Drawing`, and `Ended`. In Lobby, authenticated admin actions assign/remove slots. Start succeeds only with both assigned sessions connected. The server selects one prompt from a local, presenter-provided list and starts a monotonic timer (proposed default: 90 seconds, configurable). It alone decides the deadline. A stroke is accepted if processed before the deadline while the connection currently owns a player slot. The actor serializes timer and stroke events and checks the clock on every stroke; events processed at or after the deadline are rejected even if enqueued earlier.

In Drawing, disconnect reserves the slot and the other player may continue. Replacement and removal are refused until Lobby. A session reconnects using a random server-issued token persisted by its client; successful reconnect replaces the old connection, invalidates its connection generation, and replays only that role's authorized state through a sequence boundary before live updates. Invalid or expired tokens do not reclaim a role. A removed player may rejoin the lobby but cannot reclaim the slot using the former token. Tokens are never sent in URLs or logs. End occurs exactly once at the deadline, freezes strokes, reveals the prompt and complete canvas, and remains observable on reconnect. Admin Reset discards the current round, clears both assignments and returns to Lobby; connected sessions remain lobby participants, with no access to a new prompt until reassigned. Reset during Drawing deliberately aborts the round and does not reveal its prompt.

## Architecture and transport

Players draw in web browsers; the host runs a separate read-only native Rust audience window and a local browser admin page. Proposed stack: Rust `tokio` and `axum` for server HTTP/WebSocket, `serde`/`serde_json` for messages, HTML/JavaScript canvas and browser WebSocket for players, and `eframe`/`egui` for the Rust audience window. Players open the public URL without installing a Rust client. The Rust backend serves browser assets and communicates with both browser clients and the audience process. Verify browser behavior, secure WebSocket connectivity, and deployment before locking versions.

The game listener binds to `127.0.0.1:8080`; a Quick Tunnel forwards only this listener to the public. The admin listener binds separately to `127.0.0.1:8081`; no admin route is registered on the game listener. Require an admin secret and validate browser Origin/CSRF protections for mutations. A local audience client can connect directly to the game listener. The two remote player clients use the tunnel's HTTPS/WSS address. A single ordered channel per connection carries replay and live events; global sequence numbers may have gaps for private player views, so use role-filtered replay boundaries rather than interpreting every global gap as a lost message.

## Rendering and ordering

The server's actor validates and logs segments, then routes each half to a dedicated renderer in acceptance order. Each renderer owns a unique capability to its half of one server framebuffer. A consistent combined snapshot requires draining both workers to a specified barrier and preventing reads concurrent with writes. Browser clients retain their own views and replay accepted strokes; plan to compile the same safe Rust reference rasterizer to WebAssembly and render its pixel output into the browser canvas, so live and replay use the same implementation. Confirm WebAssembly toolchain and browser integration in phase 3; ordinary Canvas stroke APIs alone do not guarantee identical pixels across platforms. Audience updates come from the accepted stroke stream; the server framebuffer supplies the verified combined snapshot, especially for the final reveal. This is a design to validate, not an implemented unsafe abstraction.

## Initial drawing contract

The initial canvas is 1024 by 768 pixels, with integer coordinates in the full canvas and origin at top left. Scale its display to fit the device while preserving its aspect ratio; map pointer input back to canvas coordinates. In general, for width `W`, left owns `0 <= x < floor(W/2)` and right owns `floor(W/2) <= x < W`; reject dimensions too small to give both sides a pixel. Player UI converts its local coordinates to the assigned region. Accepted endpoints are bounded canvas coordinates; the server attaches the authenticated half and clips the entire footprint, not only the endpoints.

A segment includes both endpoints; a zero-length segment renders one brush stamp. Treat integer coordinates as pixel centers. Paint a pixel when the squared distance from its center to the closed line segment is less than or equal to `(width / 2)^2`; equality is included, including at circular end caps. This defines ties for even and odd widths without antialiasing. Use exact integer or fixed-point comparisons with checked arithmetic, clip the full footprint to the assigned half, and validate this rule with the safe reference implementation in phase 3 before implementing the unsafe renderer. Initial palette: black, red, blue, green and white; initial integer brush widths: 1 through 32 pixels. Treat white as painting white, not a special erase operation.

Proposed resource limits: 16 KiB maximum message, 256-character maximum display name after UTF-8 validation (prefer a smaller UI limit), and 120 submitted segments per second per session with a bounded burst; reject excessive input rather than grow an unbounded queue. Tune these limits after input testing. Server-side validation must reject invalid coordinates, width, colors, roles, non-finite values if any floating fields are introduced, and malformed or oversized messages.

## Phase 1 prototype and hardware checks

The `split-canvas` project currently serves a prototype browser drawing page, relays dots over WebSocket and has a separate read-only Rust audience window. The local prototype was confirmed on Windows and on the teammate's macOS laptop (macOS 26.6.2, arm64, Rust 1.98.0). Then test a secure, access-controlled prototype through the tunnel after authentication, validation and resource limits exist. Run host plus two clients on the intended laptops, and project the Rust audience window without exposing admin. Record browser versions and results. The actual classroom network, casting and three devices cannot be verified by source inspection alone.

## References

- HW3 `src/scheduler.rs`: private, non-copyable tile capabilities and an explicit `UnsafeCell` safety boundary; adapt its invariants to long-lived half writers and snapshot barriers, rather than copying it blindly.
- [axum WebSocket module](https://docs.rs/axum/latest/axum/extract/ws/index.html).
