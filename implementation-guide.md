# Split Canvas: implementation guide

Status key: **Not Started**, In Progress, Blocked, Done. Every task starts Not Started; mark Done only after its acceptance checks pass. This is an implementation plan, not a claim that code exists.

**Current state:** Phases 1–4 are complete as foundation milestones: the team reviewed the design, the prototype was confirmed on Windows and macOS, and shared protocol, safe rasterizer and round-state components have been implemented and tested. Phases 5–6 are complete: the server binary now runs the real game through one authoritative event loop (`src/game.rs`), with WebSocket clients, session tokens, reconnect, rate and size limits, and a presenter console on its terminal. The browser page and audience window are minimal clients for the new protocol; the full interfaces and admin page are Phase 8, and the WebAssembly rasterizer is not yet used by the player page (Phase 9). Phase 7 is implemented and tested: the server draws with the `unsafe` split framebuffer (`src/split_framebuffer.rs`, argued in `split-canvas/SAFETY.md`); it awaits a teammate's soundness review. Begin Phase 8 next. Final-game macOS, real-device and deployment checks remain in Phase 10.

Phases 1–4 cover standalone components; marking them done does not mean the demo is complete. Integration, security, cross-device verification and deployment are explicit later milestones below.

## Final system at a glance

- **Rust server on the presenters' laptop:** owns the round, two player slots and ordered stroke history; validates strokes, enforces the timer, and renders a combined framebuffer with the planned safe wrapper around the unsafe component.
- **Public game URL:** a Cloudflare Quick Tunnel exposes the server's game interface. Two assigned players open it in web browsers and draw on a web canvas. Players see their own half during drawing and both halves after the round.
- **Audience display:** a separate, read-only Rust GUI window on the host shows both halves live and is projected to the class. It connects locally to the server and has no drawing controls. The prompt stays hidden from the audience until the round ends.
- **Local admin page:** a private browser window on the host shows player connection status and lets presenters start and reset the game and manage slots. Its separate localhost-only interface is never routed through the public tunnel.

People join the lobby with display names; the presenter explicitly assigns two sessions to left and right slots. Names are labels, not authentication. Each client retains an unguessable session token for reconnect; the server restores the session's current assignment. The presenter can remove or replace an assigned player only in the lobby; during an active round the slot stays reserved for that player's reconnect.

## Proposal review and decisions

The intended demo is one timed round, two simultaneous remote players drawing separate halves, and a read-only audience display. One authoritative Rust server orders validated strokes, enforces the deadline, supports session-token reconnection, and reveals the prompt when the round ends. A shared rasterizer should make live and replayed results agree. HW3's `scheduler.rs` supplies a useful pattern: a small unsafe module with private, non-copyable region capabilities and a documented safety argument.

Resolve these before locking the protocol. Defaults below are planning assumptions, not changes to the proposal:

1. **Player privacy and reveal:** during the drawing phase, send each player only their own half and strokes, including on reconnect. Once the server ends the round for both players, send each player the complete drawing so both halves appear on their screens. The audience sees both halves throughout. Define and test the ordered transition from the private view to the complete view.
2. **Framebuffer location:** keep authoritative ordered stroke history and a shared framebuffer on the Rust server for the unsafe parallel-rendering component; each browser retains its authorized view. Plan a shared Rust rasterizer compiled to WebAssembly for consistent browser pixels, subject to verification. The server must not leak the other half to players before the round ends.
3. **Concurrency and ordering:** a single server task is authoritative for acceptance and ordering. Two rendering workers may work concurrently on separate halves, but preserve order within each half. A coherent snapshot must wait until both workers have applied all relevant commands through a specified sequence number. Cross-half operations commute only because their complete brush footprints are clipped to disjoint regions.
4. **Stack:** browser canvas and WebSockets for players; Rust Tokio/axum for the server; a read-only native Rust audience GUI; and a local browser admin page. A shared Rust rasterizer compiled to WebAssembly is proposed for exact pixel consistency. Verify cross-platform behavior; see `phase1-architecture.md`.
5. **Failure boundary:** server memory and session tokens disappear on server restart; durable recovery, internet deployment, authentication beyond session tokens, multiple rooms and scoring are outside the proposed first version unless the team decides otherwise.

## Planned class demo topology

Run a Rust server process, a separate read-only Rust audience GUI window and a local admin page on the host laptop; project only the audience window to the classroom screen. Each player opens the public URL in a browser on their laptop. The server runs on the host laptop; use a Cloudflare Quick Tunnel as the primary connection path, so players can connect over the internet from different networks. The audience window connects locally to the same server and displays both halves throughout the round. Player browsers show their own half while drawing, then both halves after the round ends.

Assume campus Wi-Fi may block device-to-device connections. For the primary tunnel setup, the host and players need internet access but need not be on the same Wi-Fi. The game server should listen on `127.0.0.1:8080` on the host; the tunnel connects to that local endpoint, while players use the HTTPS tunnel URL (or its secure WebSocket endpoint). Choose HTTP/WebSocket networking and confirm the actual client supports TLS and WebSocket URLs. The port is an example, not an existing server command.

For a fallback, test a phone hotspot or direct campus LAN if it permits peer connections; a private router or wired network is another option if available. A direct connection requires a reachable host LAN address, a server bound to that interface, and an appropriate host firewall rule. No setup can guarantee connectivity without an end-to-end rehearsal.

### Cloudflare Quick Tunnel: host setup

Only the host laptop needs `cloudflared`. A Quick Tunnel is free, needs no account or domain, and is intended for testing and demos. Install and test before class using [Cloudflare's downloads](https://developers.cloudflare.com/tunnel/downloads/) and [Quick Tunnel instructions](https://developers.cloudflare.com/tunnel/get-started/quick-tunnels/).

- [x] **Done** — On macOS, install Homebrew if needed, then run `brew install cloudflared` in Terminal and verify with `cloudflared --version`. Alternatively use the appropriate Darwin download from Cloudflare. Installed on the teammate's macOS laptop: `cloudflared version 2026.12.0`.
- [ ] **Not Started** — On Windows, download the appropriate Windows executable or MSI from Cloudflare's downloads page. For the executable, rename it `cloudflared.exe`, open PowerShell in its folder, and verify with `.\cloudflared.exe --version`. Cloudflare notes Windows installations do not automatically update.
- [ ] **Not Started** — Start the completed game server on `127.0.0.1:8080`. In a second terminal, run `cloudflared tunnel --url http://localhost:8080` on macOS or `.\cloudflared.exe tunnel --url http://localhost:8080` from the executable's directory on Windows. Keep both processes running. Supply the printed `https://...trycloudflare.com` URL to the player clients; connect the audience client locally. Use the real server's port if different.
- [ ] **Not Started** — Test both player clients through the URL, including WebSocket connection, live drawing, reconnect and reveal, from actual networks and machines. The URL changes on restart, Quick Tunnels have no uptime guarantee, and campus restrictions may block outbound tunnel connections. Rehearse a fallback; stop the tunnel with Ctrl+C after the demo.
- [ ] **Not Started** — Treat the URL as public: anyone who obtains it can send requests to the exposed game service. Validate all inputs and roles, restrict message sizes and resource use, use strong player session tokens and enforce prompt/stroke privacy on the server. Run the game under a normal user account with only necessary access; avoid exposing unrelated services. A tunnel is not a substitute for application security.

### Local admin interface

The server exposes a separate admin HTTP listener bound to `127.0.0.1:8081` (example port), and the presenter opens `http://127.0.0.1:8081` on the host. Cloudflare points only at the game listener on port 8080; never route the admin listener or its endpoints through that public interface. Protect admin actions with a strong local admin token and appropriate browser Origin/CSRF checks, since localhost alone does not prevent other local programs or web pages from attempting requests. Keep the admin page and token off the projected audience screen. Exact listener setup and commands will be implemented later.

- [ ] **Not Started** — Add an admin page listing joined sessions by display name and short distinguishing ID, with connection status and explicit assignment to left or right slots. Show both slots; provide Start Round, Reset and removal/reassignment controls. Require valid admin authorization on the server and validate each action against the current state.
- [ ] **Not Started** — Allow Start only when both player slots are connected and the round is ready. The server, not the page, starts the timer and sends prompts. Enforce removal and replacement only in the lobby, and define how a presenter returns there from an active or finished round, including reset effects.
- [ ] **Not Started** — Test that ordinary player/audience requests and the public tunnel cannot invoke or reach admin controls, that invalid tokens and cross-origin requests are rejected, and that valid local admin actions work without exposing the token or prompt to the audience.

The proposed stack and first-pass rules are documented in `phase1-architecture.md`; exact dependency versions and command-line syntax depend on the prototype. Players need a compatible web browser, not a native Rust executable.

## 1. Establish requirements and architecture

- [x] **Done** — The team reviewed and approved the session resume and reset/lobby rules in `phase1-architecture.md`. Player removal and replacement are allowed only in the lobby.
- [x] **Done** — The team reviewed and approved the documented lifecycle, 90-second default, prompt source, roles and disconnect behavior.
- [x] **Done** — The user confirmed the local Windows prototype works as expected, including the audience window. The teammate also confirmed it locally on macOS 26.6.2 (Apple silicon, Rust 1.98.0): server, read-only audience window and drawing in two browser tabs. Actual-device, TLS/tunnel and casting checks are in Phase 10.
- [x] **Done** — The team approved the 1024 × 768 canvas and proposed bounds, palette and limits. The coverage rule is documented and implemented by the Phase 3 reference rasterizer.

**Acceptance met:** the team reviewed message recipients, round lifecycle and framebuffer ownership, and confirmed the local Windows prototype.

### Run the game locally

This runs the real game on one computer: the server with its presenter console, two browser players and the read-only Rust audience window. Install Rust and Cargo first. From the `rust-project` folder:

1. In the first terminal, start the server and leave it running. `--seconds 30` gives short rounds for testing (default 90):

   ```sh
   cd split-canvas
   cargo run --bin server -- --seconds 30
   ```

   Wait for `Game server: http://127.0.0.1:8080/`. If port 8080 is busy, stop the other process or add `--port 8090` and use that port below. This terminal is also the presenter console; type `help` there.

2. In a second terminal, open the audience window (add `ws://127.0.0.1:8090/ws` after `client` if you changed the port):

   ```sh
   cd split-canvas
   cargo run --bin client
   ```

3. Open `http://127.0.0.1:8080/` in two browser tabs and join with two names. Each tab is its own session.

4. In the server terminal, type `status` to see session numbers, then `assign 1 left`, `assign 2 right` and `start`. The audience window also joins as a session; leave it unassigned.

5. Draw in each tab. Each player sees only their own half and the prompt; the audience window sees both halves and no prompt. Reload a tab mid-round: it reconnects to the same slot and restores its half. When time runs out, both tabs and the audience window show the full canvas and the prompt. Type `reset` to return to the lobby; press Ctrl+C to stop the server.

Keep it on localhost until the Phase 10 tunnel test. A successful local run does not verify cross-laptop networking, casting or the tunnel.

## 2. Bootstrap and shared types

- [x] **Done** — The prototype has a shared protocol library and integration-test structure, alongside the server, audience binary and browser assets.
- [x] **Done** — Define versioned messages for join, session resumption, round state, stroke submission/acceptance, replay completion, round end and errors. Accepted strokes carry round ID, half, global sequence and per-client command ID. Server-side deduplication remains for later phases.
- [x] **Done** — Specify and implement protocol parsing and stroke validation for bounded payloads, integer coordinates, color/width, assigned half, round and deadline using trusted server context. The prototype relay does not yet invoke it.
- [x] **Done** — Round-trip and invalid-input tests cover the shared types; audience round-state messages contain no prompt. Recipient-specific delivery is integrated and tested in Phases 5–6.

**Acceptance met:** the project builds and protocol tests cover valid and malformed messages. Network enforcement is a later milestone.

## 3. Build the deterministic rasterizer

- [x] **Done** — Implemented the safe reference framebuffer and segment rasterizer with full footprint clipping. A WebAssembly build and separate local browser canvas demonstration use the same implementation. Automated WebAssembly spot checks pass; full-frame comparisons in the integrated game are in Phase 9.
- [x] **Done** — Tested horizontal, vertical, diagonal, zero-length and thick strokes at edges and seam, even/odd dimensions, both halves and invalid/overflow-prone inputs. Tests assert no pixel outside the assigned half changes.
- [x] **Done** — Replayed a fixed ordered stroke log into a fresh framebuffer and compared pixels with incremental application, including overlapping colors and a reversed-order comparison.

**Acceptance met:** reference live/replay pixel comparisons pass; seam tests show no cross-half writes. Integrated server/browser comparison remains in Phase 9.

## 4. Implement standalone round-state logic

- [x] **Done** — Added a standalone serialized `Round` state machine for joins, slots, strokes, disconnects, reconnects and deadlines, including per-session command ID rejection. The server event loop and network integration are in Phases 5–6.
- [x] **Done** — The state machine accepts an injected monotonic timestamp at its serialized decision point and rejects strokes processed at or after the deadline, even if queued earlier. The boundary is tested; the eventual event loop must provide the server clock.
- [x] **Done** — The state machine generates ordered, role-filtered deliveries and tests prompt and stroke privacy and continued drawing during disconnect. Actual delivery and queue ordering are in Phase 6.
- [x] **Done** — The state machine ends once, freezes its ordered log, and generates a full replay and prompt reveal; reset aborts without revealing. State tests cover deadline and reconnect boundaries. Client reveal and real connection races are in Phases 6 and 9.

**Acceptance met:** deterministic state-machine tests cover role ownership, validation, sequencing, deadlines, prompt secrecy and continued drawing after disconnect.

## 5. Integrate the authoritative server

- [x] **Done** — `src/game.rs` puts `Round` behind one Tokio task that owns it. Client messages and presenter actions (assign, remove, start, reset) arrive as commands through a `Handle`. The loop reads Tokio's monotonic clock and sleeps until the round deadline, so a round ends even with no traffic; an elapsed deadline is handled before any queued command. Prompts come from a presenter-provided list, used in order.
- [x] **Done** — The loop owns the safe reference `Framebuffer`, applies each accepted stroke in sequence order, and clears it on start and reset. `Handle::framebuffer` returns a copy for trusted local code only, since it holds both halves. Reset aborts without revealing the prompt or strokes.
- [x] **Done** — Session IDs and connection generations are issued only by the loop, inside a `ConnectionId` callers cannot construct. Each connection has one bounded outbound queue that receives its messages in order, replays included. Messages from a replaced connection are ignored; duplicate command IDs, late strokes and `join`/`resume` on an open connection get an `Error`. A full or closed queue disconnects that connection instead of skipping messages; a player's slot stays reserved.
- [x] **Done** — `tests/game.rs` runs 9 tests on a paused clock with internal connections: a full private-then-revealed round, the deadline firing with no traffic, a stroke queued before but processed at the deadline, reset races and timer cancellation, start requirements, stale connections and duplicates, removal, slow-client disconnection and config/name validation. Server pixels match a client-side replay of the accepted strokes. Disabling the timer makes the no-traffic test fail.

**Acceptance met:** a complete round runs through one authoritative event loop in tests, with the deadline enforced, the safe framebuffer maintained and ordered, role-filtered output. The server binary is still the dot prototype until Phase 6 connects real clients.

Notes for Phase 6: call `Handle::resume` only after checking a session token. `MAX_SESSIONS` (32) counts disconnected lobby sessions too, so a public URL needs a way to evict abandoned unassigned sessions. Each outbound queue holds a full replay (`max_strokes` plus framing), so the stroke cap and the per-session rate limit must stay in step.

## 6. Add networking and reconnect

- [x] **Done** — A `join` with a display name creates a session and returns `Joined { token }` first: 32 random bytes from the OS (`getrandom`), as 64 hex characters, redacted from `Debug` output and never logged. The browser keeps it in `sessionStorage`, so a reload or dropped connection resumes the same session while separate tabs stay separate; it never appears in a URL. Names are labels; duplicates are separate sessions. Resuming with a token that is still connected replaces the old connection, which receives `Error("replaced")` and stops reconnecting. Removal forgets the session and its token, so an old token gets `Error("invalid token")`. When 32 sessions exist, a join evicts the oldest disconnected, unassigned session; assigned players are never evicted.
- [x] **Done** — Reconnect runs in the event loop as one operation: it ends the round first if the deadline has passed, then queues the round state, the prompt (to an assigned player during drawing), `ReplayStart`, the authorized history and `ReplayComplete { through_sequence }`, followed by live updates on the same queue. Outbound queues are bounded (a full replay fits); a client that falls behind is disconnected, keeps its slot and resumes with a fresh replay.
- [x] **Done** — Delivery semantics: each connection is one ordered stream, and a client rebuilds its view from `ReplayStart` onward. Global sequence numbers have gaps for players during drawing (the other half's strokes); this is expected. Strokes are submitted at most once: the client does not retry, so a segment sent just as the connection drops may be lost, and the client only ever draws strokes the server accepted. Command IDs are unique per session and round, and duplicates are rejected; after a reload the page continues numbering from its highest accepted command ID.
- [x] **Done** — `tests/net.rs` runs 4 tests over real WebSocket connections: two assigned players and an unassigned audience; the left player disconnects and resumes while the right player sends 20 strokes, then gets only its own history and live strokes in order; the audience sees all 22 sequences contiguously and no prompt; both players get the full canvas at the deadline, and a reconnect after the reveal restores both halves. Other tests cover invalid, replaced and removed tokens, duplicate names, removal and reassignment refused during a round and allowed in the lobby, late audience catch-up, the round ending during a disconnect, malformed and oversized messages, and rate limiting. All 27 tests passed 5 runs in a row.

The game listener accepts 16 KiB messages at most and 120 messages per second per connection after a 120-message burst; excess messages get `Error("rate limited")`. The first message must be `join` or `resume` within 10 seconds. No admin route exists on this listener; until Phase 8, presenter commands are typed into the server's terminal, which is reachable only on the host. On the player page, a player's own half is their whole canvas (512 × 768, scaled to the window), so they can draw anywhere on it; it switches to the combined 1024 × 768 picture when the round ends, while unassigned viewers always see the combined picture. The browser page and audience window are minimal clients (black 6-pixel brush, Canvas 2D drawing); Phase 8 builds the real interfaces and Phase 9 switches the page to the WebAssembly rasterizer.

**Acceptance met:** the reconnect race is tested over real connections, with no gaps, duplicates or premature cross-player disclosure, and a post-round reconnect restores both halves.

## 7. Implement and audit the unsafe framebuffer

- [x] **Done** — The safe `rasterizer::Framebuffer` stays the reference. `SAFETY.md` explains why `unsafe` is used: the halves interleave in row-major memory, and the only safe alternative re-borrows row slices for every batch. `SplitFramebuffer` holds `Box<[UnsafeCell<u8>]>` and one claim flag per half. `claim(half)` returns the only `HalfWriter` for that half, which cannot be cloned or forged (checked by `compile_fail` doc tests); dropping it, including during a worker panic, releases the half.
- [x] **Done** — `split-canvas/SAFETY.md`, written before the code in HW3's format: hazards (writer races, reading during writes, bounds and overflow, use after free, unsynchronized handover, wrong buffer); invariants I1–I4; how `new` establishes them; how every method maintains them; the `unsafe impl Sync` justification; the Release/Acquire handover; panics and shutdown.
- [x] **Done** — Snapshot protocol: each worker owns its half's writer. A snapshot asks both workers to lend their writers; each finishes every earlier job first, so the snapshot contains exactly the strokes submitted before it. `HalfWriter::snapshot(&left, &right)` reads only while holding both writers, so by the borrow rules no write can run. It rejects writers from different buffers or in the wrong roles.
- [x] **Done** — The only `unsafe` code is two blocks in `src/split_framebuffer.rs` (one pixel write, one snapshot read) plus `unsafe impl Sync`; `lib.rs` has `#![deny(unsafe_code)]`. Every write checks its column and row before a bounds-checked index. `renderer::ParallelRenderer` (safe code) runs one worker thread per half with FIFO job queues, which keeps each half's strokes in order; dropping it joins both threads. The event loop now sends accepted strokes to it, and `Handle::framebuffer` returns its snapshot.
- [x] **Done** — `tests/split_framebuffer.rs` (9 tests) compares parallel output with the reference over deterministic logs, 7 canvas sizes including odd widths and 2-pixel widths, seam-heavy thick strokes and varied yields. It also checks order within a half, exclusive claims, release on drop and on panic, a reclaim handover on another thread, mismatched snapshots, invalid strokes and `clear`. `tests/renderer.rs` (3 tests) checks snapshot barriers, clear ordering and concurrent snapshots on the full canvas. The event-loop and network tests now run through the parallel renderer and still match client replays. All 41 tests pass. Miri (`cargo +nightly miri test --test split_framebuffer`) passes under Stacked Borrows and Tree Borrows, and the handover test passes over 8 scheduler seeds. With the claim flag weakened to `Relaxed`, Miri reports a data race in that test, as the argument predicts. Miri only checks the executions it runs; the renderer and network tests cannot run under it.
- [ ] **In Progress** — Every `unsafe` block has a `SAFETY:` comment tied to the invariants, and the design follows HW3's `scheduler.rs`. **Still needed:** Emily's independent review of `SAFETY.md` and the API. Benchmark (`cargo run --release --example bench_render`, 20,000 strokes, outputs identical): safe 18.2 ms, parallel 9.8 ms, median of 5 runs, about 1.85× on an Apple M2 Pro. A full round's strokes take milliseconds either way, so this does not change the game's responsiveness.

**Acceptance:** safe callers cannot create overlapping live writers or race a snapshot; reference comparisons and supported safety checks pass, and the safety argument is reviewable. Met, except for the independent review.

## 8. Player, audience and admin interfaces

- [ ] **Not Started** — Implement the local admin interface and security checks described in the Local admin interface section above; connect it to the authoritative event loop.

- [ ] **In Progress** — Extend the prototype browser dot input into the player UI: show only the assigned half and prompt during the round, then show the complete canvas once the server ends the round. Include a basic brush/palette, timer, connection status and a clear ended state. Convert input to bounded segments; apply accepted events in server order rather than silently treating unconfirmed local input as authoritative.
- [ ] **In Progress** — Extend the read-only native Rust audience prototype into the audience UI: show both halves, timer and connection status; hide the prompt until round end. Apply the same rasterizer and ordered events, support replay on reconnect, and provide no drawing input.
- [ ] **Not Started** — Exercise multiple strokes, slow connections, disconnect/reconnect and window resizing; confirm UI updates do not block networking and that replay preserves the correct half and sequence.

**Acceptance:** three windows on the intended machines display the correct authorized views and the audience reveals the prompt only after the server ends the round.

## 9. Integrated pixel and game verification

- [ ] **Not Started** — Integrate the shared Rust/WebAssembly rasterizer into the player interface and the safe/unsafe server and audience paths. Compare full-frame server and browser pixels for fixed ordered logs, both halves, clipping, live drawing and replay; test reveal and resizing.
- [ ] **Not Started** — Exercise the complete local game with two players, audience and admin, including real-connection privacy, reconnect, deadline, reset and reveal. Resolve any differences before the device rehearsal.

**Acceptance:** integrated full-frame comparisons agree and the local game passes its real-connection lifecycle and privacy checks.

## 10. End-to-end verification and demo

- [ ] **Not Started** — Run formatting, linting and full automated tests; record toolchain, OS, commands and any unavailable checks. Verify release builds on all demo machines.
- [x] **Done** — Verified the phase 1 prototype locally on the teammate's macOS laptop: macOS 26.6.2 (arm64), Rust/Cargo 1.98.0; server, read-only audience window and browser pointer drawing in two tabs all worked. Browser name/version not yet recorded.
- [ ] **Not Started** — Verify the final game on the teammate's macOS laptop, including browser pointer input and the audience client where applicable; record versions and results.
- [ ] **Not Started** — Test the Cloudflare tunnel and chosen fallback with the actual three laptops, networks and classroom display. Verify executable compatibility and connection setup; then exercise connection loss, token-based rejoin, drawing by the other player during absence, seam clipping, deadline, prompt reveal and full-canvas reveal on both players' screens.
- [ ] **Not Started** — Compare audience halves with the corresponding player views and compare live pixels against a replay from accepted logs. Record known limitations, including in-memory recovery and any chosen retry/deduplication semantics.
- [ ] **Not Started** — Write README setup/run instructions and a timed demo script: launch server, tunnel, audience and local admin; have both players join; start the round from admin; demonstrate drawing, reconnect and reveal. Include the connectivity fallback and a concise safety explanation. Rehearse and record unresolved issues.

**Acceptance:** a clean checkout can be built and demonstrated using the documented steps, and the proposal's demo checks pass.
