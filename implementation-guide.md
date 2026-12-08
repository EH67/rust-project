# Split Canvas: implementation guide

Status key: **Not Started**, In Progress, Blocked, Done. Every task starts Not Started; mark Done only after its acceptance checks pass. This is an implementation plan, not a claim that code exists.

**Current state:** Phases 1–6 are implemented and tested, including the authoritative server, WebSocket connections, session tokens and reconnect. Phase 7's parallel framebuffer is implemented and tested, including Miri, but Emily's independent review of `split-canvas/SAFETY.md` and the API remains open. Phase 8's player, read-only audience and local admin interfaces are implemented; the user confirmed a complete local three-window round, reconnect, reset and resizing. Phase 9's player uses the shared Rust rasterizer compiled to WebAssembly, and fixed-log full-frame comparisons against the safe and parallel Rust renderers pass. Actual browser-canvas/server frame comparisons and network-throttling checks remain open. Phase 10 covers the final-game Mac, real-device, tunnel and demo rehearsals.

**Before exposing the game publicly:** the public WebSocket currently accepts audience joins, and unassigned sessions receive both halves during drawing. Anyone with the game URL can therefore open a separate spectator session to see both halves. Decide whether that is acceptable for the demo or restrict audience access; assigned-player filtering alone does not prevent it.

Phases 1–4 cover standalone components; marking them done does not mean the demo is complete. Integration, security, cross-device verification and deployment are explicit later milestones below.

## Final system at a glance

- **Rust server on the presenters' laptop:** owns the round, two player slots and ordered stroke history; validates strokes, enforces the timer, and renders a combined framebuffer with the safe parallel renderer around the unsafe component.
- **Public game URL:** a Cloudflare Quick Tunnel exposes the server's game interface. Two assigned players open it in web browsers and draw on a web canvas. Players see their own half during drawing and both halves after the round.
- **Audience display:** a separate, read-only Rust GUI window on the host shows both halves live and is projected to the class. It connects locally to the server and has no drawing controls. The prompt stays hidden from the audience until the round ends.
- **Local admin page:** a private browser window on the host shows player connection status and lets presenters start and reset the game and manage slots. Its separate localhost-only interface is never routed through the public tunnel.

People join the lobby with display names; the presenter explicitly assigns two sessions to left and right slots. Names are labels, not authentication. Each client retains an unguessable session token for reconnect; the server restores the session's current assignment. The presenter can remove or replace an assigned player only in the lobby; during an active round the slot stays reserved for that player's reconnect.

## Proposal review and decisions

The intended demo is one timed round, two simultaneous remote players drawing separate halves, and a read-only audience display. One authoritative Rust server orders validated strokes, enforces the deadline, supports session-token reconnection, and reveals the prompt when the round ends. A shared rasterizer should make live and replayed results agree. HW3's `scheduler.rs` supplies a useful pattern: a small unsafe module with private, non-copyable region capabilities and a documented safety argument.

The implemented architecture follows these decisions; the public audience-access caveat above still needs a decision:

1. **Player privacy and reveal:** during the drawing phase, send each player only their own half and strokes, including on reconnect. Once the server ends the round for both players, send each player the complete drawing so both halves appear on their screens. The audience sees both halves throughout. Define and test the ordered transition from the private view to the complete view.
2. **Framebuffer location:** keep authoritative ordered stroke history and a shared framebuffer on the Rust server for the unsafe parallel-rendering component; each browser retains its role-filtered view. The browser uses the shared Rust rasterizer compiled to WebAssembly; integrated browser/server pixel comparison remains to be verified. An assigned player connection receives only its own half before the round ends, but the separate public audience-access caveat above applies.
3. **Concurrency and ordering:** a single server task is authoritative for acceptance and ordering. Two rendering workers may work concurrently on separate halves, but preserve order within each half. A coherent snapshot must wait until both workers have applied all relevant commands through a specified sequence number. Cross-half operations commute only because their complete brush footprints are clipped to disjoint regions.
4. **Stack:** browser canvas, WebAssembly and WebSockets for players; Rust Tokio/axum for the server; a read-only native Rust audience GUI; and a local browser admin page. Cross-platform behavior still needs verification; see `phase1-architecture.md`.
5. **Failure boundary:** server memory and session tokens disappear on server restart; durable recovery, internet deployment, authentication beyond session tokens, multiple rooms and scoring are outside the proposed first version unless the team decides otherwise.

## Planned class demo topology

Run a Rust server process, a separate read-only Rust audience GUI window and a local admin page on the host laptop; project only the audience window to the classroom screen. Each player opens the public URL in a browser on their laptop. The server runs on the host laptop; use a Cloudflare Quick Tunnel as the primary connection path, so players can connect over the internet from different networks. The audience window connects locally to the same server and displays both halves throughout the round. Player browsers show their own half while drawing, then both halves after the round ends.

Assume campus Wi-Fi may block device-to-device connections. For the primary tunnel setup, the host and players need internet access but need not be on the same Wi-Fi. The game server listens on `127.0.0.1:8080` by default; the tunnel connects to that endpoint, while players use the HTTPS tunnel URL and secure WebSocket. Confirm the actual tunnel and client connections in rehearsal.

For a fallback, test a phone hotspot or direct campus LAN if it permits peer connections; a private router or wired network is another option if available. The current game listener binds only to loopback, so a direct-LAN fallback would require an implementation/configuration change to bind a reachable interface and an appropriate host firewall rule. No setup can guarantee connectivity without an end-to-end rehearsal.

### Cloudflare Quick Tunnel: host setup

Only the host laptop needs `cloudflared`. A Quick Tunnel is free, needs no account or domain, and is intended for testing and demos. Install and test before class using [Cloudflare's downloads](https://developers.cloudflare.com/tunnel/downloads/) and [Quick Tunnel instructions](https://developers.cloudflare.com/tunnel/get-started/quick-tunnels/).

- [x] **Done** — On macOS, install Homebrew if needed, then run `brew install cloudflared` in Terminal and verify with `cloudflared --version`. Alternatively use the appropriate Darwin download from Cloudflare. Installed on the teammate's macOS laptop: `cloudflared version 2026.12.0`.
- [ ] **Not Started** — On Windows, download the appropriate Windows executable or MSI from Cloudflare's downloads page. For the executable, rename it `cloudflared.exe`, open PowerShell in its folder, and verify with `.\cloudflared.exe --version`. Cloudflare notes Windows installations do not automatically update.
- [ ] **Not Started** — Start the completed game server on `127.0.0.1:8080`. In a second terminal, run `cloudflared tunnel --url http://localhost:8080` on macOS or `.\cloudflared.exe tunnel --url http://localhost:8080` from the executable's directory on Windows. Keep both processes running. Supply the printed `https://...trycloudflare.com` URL to the player clients; connect the audience client locally. Use the real server's port if different.
- [ ] **Not Started** — Test both player clients through the URL, including WebSocket connection, live drawing, reconnect and reveal, from actual networks and machines. The URL changes on restart, Quick Tunnels have no uptime guarantee, and campus restrictions may block outbound tunnel connections. Rehearse a fallback; stop the tunnel with Ctrl+C after the demo.
- [ ] **Not Started** — Treat the URL as public: anyone who obtains it can send requests to the exposed game service. Validate all inputs and roles, restrict message sizes and resource use, use strong player session tokens and enforce prompt/stroke privacy on the server. Run the game under a normal user account with only necessary access; avoid exposing unrelated services. A tunnel is not a substitute for application security.

### Local admin interface

The server exposes a separate admin HTTP listener bound to `127.0.0.1:8081`; the presenter opens `http://localhost:8081` or `http://127.0.0.1:8081` on the host and enters the token printed in the server terminal. The listener checks the token and matching Host/Origin headers. Cloudflare must point only at the game listener on port 8080; never route the admin listener through it. Keep the admin page and token off the projected audience screen.

- [x] **Done** — The admin page lists sessions, connection status and both slots, and supports assignment, removal, Start and Reset through the authoritative event loop. Audience-role sessions cannot be assigned a slot.
- [x] **Done** — The server requires both assigned players to be connected before starting, limits removal and replacement to the lobby, and handles Reset by clearing the slots and returning to the lobby.
- [ ] **In Progress** — Automated local tests cover valid and invalid tokens, Host/Origin checks and separation from the game listener. Verify the same separation through the actual tunnel in Phase 10.

The proposed stack and first-pass rules are documented in `phase1-architecture.md`; exact dependency versions and command-line syntax depend on the prototype. Players need a compatible web browser, not a native Rust executable.

## 1. Establish requirements and architecture

- [x] **Done** — The team reviewed and approved the session resume and reset/lobby rules in `phase1-architecture.md`. Player removal and replacement are allowed only in the lobby.
- [x] **Done** — The team reviewed and approved the documented lifecycle, 90-second default, prompt source, roles and disconnect behavior.
- [x] **Done** — The user confirmed the local Windows prototype works as expected, including the audience window. The teammate also confirmed it locally on macOS 26.6.2 (Apple silicon, Rust 1.98.0): server, read-only audience window and drawing in two browser tabs. Actual-device, TLS/tunnel and casting checks are in Phase 10.
- [x] **Done** — The team approved the 1024 × 768 canvas and proposed bounds, palette and limits. The coverage rule is documented and implemented by the Phase 3 reference rasterizer.

**Acceptance met:** the team reviewed message recipients, round lifecycle and framebuffer ownership, and confirmed the local Windows prototype.

### Run the game locally

This runs the game on one computer: the server, local admin page, two browser players and the read-only Rust audience window. Install Rust and Cargo first. From the `rust-project` folder:

1. In the first terminal, start the server and leave it running. `--seconds 30` gives short rounds for testing (default 90):

   ```sh
   cd split-canvas
   rustup target add wasm32-unknown-unknown # once
   cargo build --lib --release --target wasm32-unknown-unknown
   cargo run --bin server -- --seconds 30
   ```

   Wait for `Game server: http://127.0.0.1:8080/`. If port 8080 is busy, stop the other process or add `--port 8090` and use that port below. This terminal is also the presenter console; type `help` there.

2. In a second terminal, open the audience window (add `ws://127.0.0.1:8090/ws` after `client` if you changed the port):

   ```sh
   cd split-canvas
   cargo run --bin client
   ```

3. Open `http://127.0.0.1:8080/` in two browser tabs and join with two names. Each tab is its own session.

4. Open `http://localhost:8081/` on the host, enter the admin token printed in the server terminal, assign the two players to left and right, and start the round. The audience display is marked read-only and cannot be assigned. The terminal console remains available as an alternative; type `help` for its commands.

5. Draw in each tab. Each player sees only their own half and the prompt; the audience window sees both halves and no prompt. Reload a tab mid-round: it reconnects to the same slot and restores its half. When time runs out, both tabs and the audience window show the full canvas and the prompt. Use Reset in the admin page to return to the lobby; press Ctrl+C in the server terminal to stop it. Rebuild the WebAssembly module after rasterizer or palette changes.

Keep it on localhost until the Phase 10 tunnel test. A successful local run does not verify cross-laptop networking, casting or the tunnel.

## 2. Bootstrap and shared types

- [x] **Done** — The prototype has a shared protocol library and integration-test structure, alongside the server, audience binary and browser assets.
- [x] **Done** — Define versioned messages for join, session resumption, round state, stroke submission/acceptance, replay completion, round end and errors. Accepted strokes carry round ID, half, global sequence and per-client command ID; the game rejects duplicate command IDs.
- [x] **Done** — Implement protocol parsing and stroke validation for bounded payloads, integer coordinates, color/width, assigned half, round and deadline using trusted server context; the real server invokes these checks.
- [x] **Done** — Round-trip and invalid-input tests cover the shared types; audience round-state messages contain no prompt. Recipient-specific delivery is integrated and tested in Phases 5–6.

**Acceptance met:** the project builds and protocol tests cover valid and malformed messages. Network enforcement is integrated in Phase 6.

## 3. Build the deterministic rasterizer

- [x] **Done** — Implemented the safe reference framebuffer and segment rasterizer with full footprint clipping. A WebAssembly build and separate local browser canvas demonstration use the same implementation. Automated WebAssembly spot checks pass; full-frame comparisons in the integrated game are in Phase 9.
- [x] **Done** — Tested horizontal, vertical, diagonal, zero-length and thick strokes at edges and seam, even/odd dimensions, both halves and invalid/overflow-prone inputs. Tests assert no pixel outside the assigned half changes.
- [x] **Done** — Replayed a fixed ordered stroke log into a fresh framebuffer and compared pixels with incremental application, including overlapping colors and a reversed-order comparison.

**Acceptance met:** reference live/replay pixel comparisons pass; seam tests show no cross-half writes. Integrated server/browser comparison remains in Phase 9.

## 4. Implement standalone round-state logic

- [x] **Done** — Added a standalone serialized `Round` state machine for joins, slots, strokes, disconnects, reconnects and deadlines, including per-session command ID rejection. The server event loop and network integration are in Phases 5–6. Later, connection state (connected or not, and which connection is current) moved into `game.rs` alone; `Round` keeps members, slots and the game rules.
- [x] **Done** — The state machine accepts an injected monotonic timestamp at its serialized decision point and rejects strokes processed at or after the deadline, even if queued earlier. The boundary is tested; the eventual event loop must provide the server clock.
- [x] **Done** — The state machine generates ordered, role-filtered deliveries and tests prompt and stroke privacy and continued drawing during disconnect. Actual delivery and queue ordering are in Phase 6.
- [x] **Done** — The state machine ends once, freezes its ordered log, and generates a full replay and prompt reveal; reset aborts without revealing. State tests cover deadline and reconnect boundaries. Client reveal and real connection races are in Phases 6 and 9.

**Acceptance met:** deterministic state-machine tests cover role ownership, validation, sequencing, deadlines, prompt secrecy and continued drawing after disconnect.

## 5. Integrate the authoritative server

- [x] **Done** — `src/game.rs` puts `Round` behind one Tokio task that owns it. Client messages and presenter actions (assign, remove, start, reset) arrive as commands through a `Handle`. The loop reads Tokio's monotonic clock and sleeps until the round deadline, so a round ends even with no traffic; an elapsed deadline is handled before any queued command. Prompts come from a presenter-provided list, used in order.
- [x] **Done** — The loop maintains the framebuffer, applies each accepted stroke in sequence order, and clears it on start and reset. The original safe framebuffer was replaced by the Phase 7 parallel renderer. `Handle::framebuffer` returns a copy for trusted local code only, since it holds both halves. Reset aborts without revealing the prompt or strokes.
- [x] **Done** — Session IDs and connection generations are issued only by the loop, inside a `ConnectionId` callers cannot construct. Each connection has one bounded outbound queue that receives its messages in order, replays included. Messages from a replaced connection are ignored; duplicate command IDs, late strokes and `join`/`resume` on an open connection get an `Error`. A full or closed queue disconnects that connection instead of skipping messages; a player's slot stays reserved.
- [x] **Done** — `tests/game.rs` runs 9 tests on a paused clock with internal connections: a full private-then-revealed round, the deadline firing with no traffic, a stroke queued before but processed at the deadline, reset races and timer cancellation, start requirements, stale connections and duplicates, removal, slow-client disconnection and config/name validation. Server pixels match a client-side replay of the accepted strokes. Disabling the timer makes the no-traffic test fail.

**Acceptance met:** a complete round runs through one authoritative event loop in tests, with the deadline enforced and ordered, role-filtered output. Phase 6 connects the real server to clients; Phase 7 replaces the initial safe server framebuffer with the parallel renderer.

Notes for Phase 6: call `Handle::resume` only after checking a session token. `MAX_SESSIONS` (32) counts disconnected lobby sessions too, so a public URL needs a way to evict abandoned unassigned sessions. Each outbound queue holds a full replay (`max_strokes` plus framing), so the stroke cap and the per-session rate limit must stay in step.

## 6. Add networking and reconnect

- [x] **Done** — `join` returns a 256-bit session token (`Joined { token }`), kept in the browser's `sessionStorage`, never in a URL or log. A reload or dropped connection resumes the same session. Resuming a live session replaces the old connection (`Error("replaced")`). Removal forgets the token. A full lobby (32 sessions) evicts the oldest disconnected, unassigned session.
- [x] **Done** — Reconnect is one event-loop operation: round state, prompt (players only, during drawing), `ReplayStart`, the authorized history, `ReplayComplete`, then live updates on the same queue. A client whose queue fills is disconnected, keeps its slot and resumes with a fresh replay.
- [x] **Done** — Each connection is one ordered stream. Strokes are sent at most once and drawn only when accepted; duplicate command IDs are rejected. Players see gaps in sequence numbers (the other half), which is expected.
- [x] **Done** — `tests/net.rs` uses real sockets for reconnect while the other player draws, reveal and post-round reconnect, audience catch-up, token errors, malformed or oversized input, flooding, audience-role assignment and a delayed reader.

Limits on the game listener: 16 KiB messages, 120 messages/s per connection after a 120-message burst, `join` or `resume` within 10 s. Presenters can use the local admin page or terminal. A player's canvas is their own half (512 × 768) until the round ends, then the combined picture.

**Acceptance met:** the reconnect race is tested over real connections, with no gaps, duplicates or premature cross-player disclosure, and a post-round reconnect restores both halves.

## 7. Implement and audit the unsafe framebuffer

- [x] **Done** — `split-canvas/SAFETY.md` holds the safety argument in HW3's format (hazards, invariants I1–I4, establish, maintain), written before the code. The safe `rasterizer::Framebuffer` stays the reference.
- [x] **Done** — `src/split_framebuffer.rs` is the only `unsafe` code (two blocks plus `unsafe impl Sync`; `lib.rs` denies `unsafe` elsewhere). `claim(half)` returns the only `HalfWriter` for a half; it cannot be cloned or forged (`compile_fail` doc tests), and dropping it releases the half.
- [x] **Done** — `renderer::ParallelRenderer` (safe) runs one worker thread per half. A snapshot borrows both writers back after each worker finishes its earlier jobs, so it holds exactly the strokes submitted before it. The event loop draws through it.
- [x] **Done** — `tests/split_framebuffer.rs` (8 tests) and `tests/renderer.rs` (2 tests) compare against the reference across canvas sizes, seam strokes and thread interleavings. Miri passes under Stacked and Tree Borrows and over 8 scheduler seeds; with the claim flag weakened to `Relaxed` it reports the predicted data race.
- [ ] **In Progress** — **Still needed:** Emily's independent review of `SAFETY.md` and the API. Benchmark (`cargo run --release --example bench_render`, 20,000 strokes): safe 18.2 ms, parallel 9.8 ms, about 1.85×, identical output.

**Acceptance:** safe callers cannot create overlapping live writers or race a snapshot; reference comparisons and supported safety checks pass, and the safety argument is reviewable. Met, except for the independent review.

## 8. Player, audience and admin interfaces

- [x] **Done** — Implemented the local admin interface, token and Host/Origin checks, and authoritative event-loop controls. Actual tunnel isolation remains for Phase 10.

- [x] **Done** — The player UI shows the assigned half and prompt, then the complete canvas at round end. It includes an expanded color palette, eraser, seam indicator, timer, connection status, ended state and viewport-fitting layout; it sends bounded segments and renders accepted events in server order. The fitted layout was checked at a simulated phone size; real phone touch behavior remains for Phase 10.
- [x] **Done** — The read-only native audience shows both halves, timer and connection status, hides the prompt until round end, and uses the shared rasterizer and ordered reconnect replay. The user confirmed the audience in the local three-window round.
- [ ] **In Progress** — Multiple strokes, reconnect, replay and resizing have been exercised; delayed-reader and stalled-client tests pass. Actual network throttling and UI responsiveness under it remain to be checked.

Implementation update: the private admin listener, token and Origin/Host checks, player brush controls and timers, and audience shared-rasterizer rendering are implemented. Automated admin security and existing network lifecycle tests cover the server paths. The user manually verified resizing, reconnect and a complete round with both players and the native audience, including private views, prompt secrecy, reveal and admin reset. Actual network throttling remains to be checked. The player now uses the shared WebAssembly rasterizer.

**Acceptance:** three windows on the intended machines display the correct authorized views and the audience reveals the prompt only after the server ends the round.

## 9. Integrated pixel and game verification

- [ ] **In Progress** — Integrated the shared Rust/WebAssembly rasterizer into the player interface; the server and audience use Rust rasterizers. Full-frame WASM, safe and parallel renderer comparisons pass for fixed strokes, both halves, seam clipping and replay. A local browser check confirmed drawing, reload replay and reveal for two players; the user verified resizing manually. Full browser/server frame comparisons remain to be checked.
- [ ] **In Progress** — Automated real-connection tests cover privacy, reconnect and reveal; a local browser test exercised two players, admin assignment, drawing, reload, deadline, reveal and reset. The user confirmed reconnect and a complete three-window round, including private player views, audience prompt secrecy, reveal and reset. A real-WebSocket delayed reader test (500 ms) and the actor's stalled-client queue test pass; actual network throttling remains to be checked.

**Acceptance:** integrated full-frame comparisons agree and the local game passes its real-connection lifecycle and privacy checks.

## 10. End-to-end verification and demo

- [ ] **Not Started** — Run formatting, linting and full automated tests; record toolchain, OS, commands and any unavailable checks. Verify release builds on all demo machines.
- [x] **Done** — Verified the phase 1 prototype locally on the teammate's macOS laptop: macOS 26.6.2 (arm64), Rust/Cargo 1.98.0; server, read-only audience window and browser pointer drawing in two tabs all worked. Browser name/version not yet recorded.
- [ ] **Not Started** — Verify the final game on the teammate's macOS laptop, including browser pointer input and the audience client where applicable; record versions and results.
- [ ] **Not Started** — Test the Cloudflare tunnel and chosen fallback with the actual three laptops, networks and classroom display. Verify executable compatibility and connection setup; then exercise connection loss, token-based rejoin, drawing by the other player during absence, seam clipping, deadline, prompt reveal and full-canvas reveal on both players' screens.
- [ ] **Not Started** — Compare audience halves with the corresponding player views and compare live pixels against a replay from accepted logs. Record known limitations, including in-memory recovery and any chosen retry/deduplication semantics.
- [ ] **In Progress** — The README has local setup/run instructions. Add a timed demo script covering server, tunnel, audience and local admin; both players joining; drawing, reconnect and reveal. Include the connectivity fallback and a concise safety explanation. Rehearse and record unresolved issues.

**Acceptance:** a clean checkout can be built and demonstrated using the documented steps, and the proposal's demo checks pass.
