# Split Canvas: implementation guide

Status key: **Not Started**, In Progress, Blocked, Done. Every task starts Not Started; mark Done only after its acceptance checks pass. This is an implementation plan, not a claim that code exists.

## Final system at a glance

- **Rust server on the presenters' laptop:** owns the round, two player slots and ordered stroke history; validates strokes, enforces the timer, and renders a combined framebuffer with the planned safe wrapper around the unsafe component.
- **Public game URL:** a Cloudflare Quick Tunnel exposes the server's game interface. Two player clients connect through it; an audience client can also connect through it. Player clients see their own half during drawing and both halves after the round.
- **Audience display:** a separate window on the host shows both halves live and is projected to the class; it connects locally, while remote audience clients can use the public URL. The prompt stays hidden from the audience until the round ends.
- **Local admin page:** a private browser window on the host shows player connection status and lets presenters start and reset the game and manage slots. Its separate localhost-only interface is never routed through the public tunnel.

People join the lobby with display names; the presenter explicitly assigns two sessions to left and right slots. Names are labels, not authentication. Each client retains an unguessable session token for reconnect; the server restores the session's current assignment. The presenter can remove or replace an assigned player only in the lobby; during an active round the slot stays reserved for that player's reconnect.

## Proposal review and decisions

The intended demo is one timed round, two simultaneous remote players drawing separate halves, and a read-only audience display. One authoritative Rust server orders validated strokes, enforces the deadline, supports session-token reconnection, and reveals the prompt when the round ends. A shared rasterizer should make live and replayed results agree. HW3's `scheduler.rs` supplies a useful pattern: a small unsafe module with private, non-copyable region capabilities and a documented safety argument.

Resolve these before locking the protocol. Defaults below are planning assumptions, not changes to the proposal:

1. **Player privacy and reveal:** during the drawing phase, send each player only their own half and strokes, including on reconnect. Once the server ends the round for both players, send each player the complete drawing so both halves appear on their screens. The audience sees both halves throughout. Define and test the ordered transition from the private view to the complete view.
2. **Framebuffer location:** keep authoritative ordered stroke history on the server; each client owns a retained buffer, and the server also maintains a shared framebuffer for the unsafe parallel-rendering component. Define exactly how that server framebuffer is consumed and safely snapshotted before building it; it must not leak the other half to players before the round ends.
3. **Concurrency and ordering:** a single server task is authoritative for acceptance and ordering. Two rendering workers may work concurrently on separate halves, but preserve order within each half. A coherent snapshot must wait until both workers have applied all relevant commands through a specified sequence number. Cross-half operations commute only because their complete brush footprints are clipped to disjoint regions.
4. **Stack:** GUI, transport, canvas dimensions, timing and deployment details are unspecified. Choose the smallest suitable Rust stack after a short prototype; do not treat example module names below as fixed requirements.
5. **Failure boundary:** server memory and session tokens disappear on server restart; durable recovery, internet deployment, authentication beyond session tokens, multiple rooms and scoring are outside the proposed first version unless the team decides otherwise.

## Planned class demo topology

Run a server process, a separate audience window and a local admin page on the host laptop; project only the audience window to the classroom screen. Run one player client on each of two other laptops. The server runs on the host laptop; use a Cloudflare Quick Tunnel as the primary connection path, so players can connect over the internet from different networks. The audience window connects locally to the same server and displays both halves throughout the round. Player windows show their own half while drawing, then both halves after the round ends.

Assume campus Wi-Fi may block device-to-device connections. For the primary tunnel setup, the host and players need internet access but need not be on the same Wi-Fi. The game server should listen on `127.0.0.1:8080` on the host; the tunnel connects to that local endpoint, while players use the HTTPS tunnel URL (or its secure WebSocket endpoint). Choose HTTP/WebSocket networking and confirm the actual client supports TLS and WebSocket URLs. The port is an example, not an existing server command.

For a fallback, test a phone hotspot or direct campus LAN if it permits peer connections; a private router or wired network is another option if available. A direct connection requires a reachable host LAN address, a server bound to that interface, and an appropriate host firewall rule. No setup can guarantee connectivity without an end-to-end rehearsal.

### Cloudflare Quick Tunnel: host setup

Only the host laptop needs `cloudflared`. A Quick Tunnel is free, needs no account or domain, and is intended for testing and demos. Install and test before class using [Cloudflare's downloads](https://developers.cloudflare.com/tunnel/downloads/) and [Quick Tunnel instructions](https://developers.cloudflare.com/tunnel/get-started/quick-tunnels/).

- [ ] **Not Started** — On macOS, install Homebrew if needed, then run `brew install cloudflared` in Terminal and verify with `cloudflared --version`. Alternatively use the appropriate Darwin download from Cloudflare.
- [ ] **Not Started** — On Windows, download the appropriate Windows executable or MSI from Cloudflare's downloads page. For the executable, rename it `cloudflared.exe`, open PowerShell in its folder, and verify with `.\cloudflared.exe --version`. Cloudflare notes Windows installations do not automatically update.
- [ ] **Not Started** — Start the completed game server on `127.0.0.1:8080`. In a second terminal, run `cloudflared tunnel --url http://localhost:8080` on macOS or `.\cloudflared.exe tunnel --url http://localhost:8080` from the executable's directory on Windows. Keep both processes running. Supply the printed `https://...trycloudflare.com` URL to the player clients; connect the audience client locally. Use the real server's port if different.
- [ ] **Not Started** — Test both player clients through the URL, including WebSocket connection, live drawing, reconnect and reveal, from actual networks and machines. The URL changes on restart, Quick Tunnels have no uptime guarantee, and campus restrictions may block outbound tunnel connections. Rehearse a fallback; stop the tunnel with Ctrl+C after the demo.
- [ ] **Not Started** — Treat the URL as public: anyone who obtains it can send requests to the exposed game service. Validate all inputs and roles, restrict message sizes and resource use, use strong player session tokens and enforce prompt/stroke privacy on the server. Run the game under a normal user account with only necessary access; avoid exposing unrelated services. A tunnel is not a substitute for application security.

### Local admin interface

The server exposes a separate admin HTTP listener bound to `127.0.0.1:8081` (example port), and the presenter opens `http://127.0.0.1:8081` on the host. Cloudflare points only at the game listener on port 8080; never route the admin listener or its endpoints through that public interface. Protect admin actions with a strong local admin token and appropriate browser Origin/CSRF checks, since localhost alone does not prevent other local programs or web pages from attempting requests. Keep the admin page and token off the projected audience screen. Exact listener setup and commands will be implemented later.

- [ ] **Not Started** — Add an admin page listing joined sessions by display name and short distinguishing ID, with connection status and explicit assignment to left or right slots. Show both slots; provide Start Round, Reset and removal/reassignment controls. Require valid admin authorization on the server and validate each action against the current state.
- [ ] **Not Started** — Allow Start only when both player slots are connected and the round is ready. The server, not the page, starts the timer and sends prompts. Enforce removal and replacement only in the lobby, and define how a presenter returns there from an active or finished round, including reset effects.
- [ ] **Not Started** — Test that ordinary player/audience requests and the public tunnel cannot invoke or reach admin controls, that invalid tokens and cross-origin requests are rejected, and that valid local admin actions work without exposing the token or prompt to the audience.

The exact GUI toolkit, transport, command-line syntax and packaging are still to be selected. The current plan assumes a native Rust client executable on each laptop, so build or distribute a compatible executable and dependencies for each OS beforehand; a browser client would be a separate stack decision, not something already implemented.

## 1. Establish requirements and architecture

- [ ] **Not Started** — Agree on the remaining decisions above, including exact session resume behavior and the reset/lobby flow. Player removal and replacement are allowed only in the lobby; define how the presenter ends or resets a round to return there.
- [ ] **Not Started** — Define round lifecycle (lobby, drawing, ended), start conditions, one-round reset/restart behavior, prompt source, timer duration and connection roles. Define the expected UX for duplicate role claims, invalid tokens and disconnects.
- [ ] **Not Started** — Select Rust GUI and network transport; prototype three windows across the LAN and confirm drawing input, display refresh and casting work on the demo laptops. Record dependencies, toolchain and run commands.
- [ ] **Not Started** — Specify coordinate system, canvas size, seam ownership (including odd widths), colors, brush width limits, input rate/message size limits and deterministic pixel rules. Define whether end coordinates are inclusive and how zero-length strokes behave.

**Acceptance:** both teammates can explain message recipients, round lifecycle and the location/ownership of each framebuffer without contradictions.

## 2. Bootstrap and shared types

- [ ] **Not Started** — Create a Cargo project/workspace with shared protocol and rasterizer modules, server and client entry points, and integration tests. Follow HW3's library/binary separation and `tests/` layout where useful; document commands in README.
- [ ] **Not Started** — Define versioned messages for joining a role, session resumption, round state, stroke submission/acceptance, replay completion, round end and errors. Include round ID, author/half and global sequence number on accepted strokes; define a per-client command ID if retry deduplication is required.
- [ ] **Not Started** — Specify serialization and validation: finite coordinates, valid color/width, bounded payloads, correct role and round, assigned half, and rejection after the server deadline. Never trust a client-supplied role or sequence number.
- [ ] **Not Started** — Add round-trip serialization and invalid-input tests; ensure messages intended for the audience during a round do not contain the secret prompt.

**Acceptance:** the project builds, and the protocol tests cover valid and malformed messages and role-specific data.

## 3. Build the deterministic rasterizer

- [ ] **Not Started** — Implement a safe, single-threaded reference framebuffer and segment rasterizer. Clip the entire brush footprint to the author's half, including the center seam and outer edges; use the same implementation for live application and replay.
- [ ] **Not Started** — Test horizontal, vertical, diagonal, zero-length and thick strokes at edges and seam; test even/odd dimensions, both halves and invalid/overflow-prone inputs. Assert no pixel outside the assigned half changes.
- [ ] **Not Started** — Replay a fixed ordered stroke log into a fresh framebuffer and compare pixels with incremental application. Include overlapping same-half strokes with different colors to verify order matters.

**Acceptance:** exact pixel comparisons pass for live versus replay; seam tests show no cross-half writes.

## 4. Implement authoritative round state

- [ ] **Not Started** — Implement one server-owned event loop for lobby join, presenter slot assignment/removal, draw, disconnect, reconnect and timer events. Allow more than two lobby/audience sessions, but only two assigned player slots; reject drawing from unassigned sessions. Validate drawing against the server-side assigned slot, accept/reject against the server's deadline, assign monotonic sequence numbers and append accepted strokes to the in-memory log. Reserve disconnected players' slots for token-based reconnect until the presenter removes them or resets, according to the defined lifecycle.
- [ ] **Not Started** — Specify the deadline boundary using a monotonic server clock and one serialized decision point. Define queued-before-deadline versus processed-after-deadline behavior, then test that exact rule.
- [ ] **Not Started** — Deliver accepted strokes in order to the originating player and audience; during drawing, do not send the other player's strokes to a player or the secret prompt to the audience. Ensure one player's disconnect does not stop the other.
- [ ] **Not Started** — End the round once, reject later drawing, freeze the final result, reveal the prompt to the audience and deliver the complete final canvas or authorized full history to both players. Handle start/end and disconnect races with explicit tests, including players reconnecting after the reveal.

**Acceptance:** deterministic state-machine tests cover role ownership, validation, sequencing, deadlines, prompt secrecy and continued drawing after disconnect.

## 5. Add networking and reconnect

- [ ] **Not Started** — Implement lobby joins with display names and server-generated unguessable session tokens. Persist tokens on the client (browser local storage or a local file for a native client), keep them out of URLs and logs, and use them to resume the session's current assignment. Names do not authenticate. Define behavior when a token is reused while an old connection is active, and ensure a removed player cannot reclaim the released slot or its private view with an old token.
- [ ] **Not Started** — Implement reconnect as one serialized state-loop operation: queue the history authorized for the current phase and round state through a known sequence boundary, then queue later live updates on the same ordered connection. During drawing a player receives only their own history; after round end they may receive both halves. Define bounded outbound queues and disconnect slow clients rather than silently dropping ordered strokes.
- [ ] **Not Started** — Handle duplicate or missing sequence numbers and reconnect interruption. If submissions can be retried, use a stable command ID and deduplicate server-side; otherwise document the delivery semantics and visible limitation.
- [ ] **Not Started** — Write integration tests with real connections: presenter assigns two named sessions and leaves a third unassigned; disconnect A, continue B, reconnect A while strokes arrive, and verify A gets its authorized history and live updates in order. Verify removal/reassignment is rejected during an active round and succeeds in the lobby; test reconnecting with an old token, duplicate display names, audience catch-up, invalid tokens, round-end during reconnect and prompt visibility.

**Acceptance:** the reconnect race is tested, with no gaps, duplicates or premature cross-player disclosure under the selected protocol semantics; post-round reconnect restores both halves.

## 6. Implement and audit the unsafe framebuffer

- [ ] **Not Started** — First write a safe baseline and define why the unsafe implementation is needed. Design a private `UnsafeCell`-backed framebuffer and two owner-bound, non-cloneable, non-forgeable half capabilities; prevent two live writers for the same half, including after reconnect or worker failure.
- [ ] **Not Started** — Specify the safety proof before implementation: hazards, invariants, how construction establishes them, and how every public method maintains them. Cover checked allocation/index arithmetic, bounds, full brush clipping, aliasing, thread ownership, allocation lifetime, panic/shutdown, and the justification for any `unsafe impl Sync` or raw pointer access.
- [ ] **Not Started** — Decide a snapshot protocol that never reads a pixel while any writer can mutate it. For example, pause/drain both workers through a known sequence barrier, acquire exclusive read access, copy the framebuffer, then resume. A sequence counter or relaxed atomic claim alone does not make concurrent reads safe.
- [ ] **Not Started** — Implement the smallest unsafe boundary behind a safe API. Preserve same-half stroke ordering; scope or join worker threads before buffer destruction or unrestricted reading. Prevent tokens from being used with the wrong framebuffer and prevent unsafe aliases from escaping.
- [ ] **Not Started** — Compare unsafe parallel output with the safe reference over deterministic stroke logs and varied interleavings, seam positions and odd dimensions. Test repeated claims, cross-owner misuse, panic/shutdown and snapshot barriers. Run Miri on compatible focused tests where available, and document its limits; stress tests and Miri do not prove soundness.
- [ ] **Not Started** — Review every unsafe block and safety comment against the proof and HW3's `scheduler.rs`; independently review the API for soundness before exposing it. Benchmark against the safe baseline only after correctness; avoid claiming a speedup without measurements.

**Acceptance:** safe callers cannot create overlapping live writers or race a snapshot; reference comparisons and supported safety checks pass, and the safety argument is reviewable.

## 7. Player and audience interfaces

- [ ] **Not Started** — Build player UI: show only the assigned half and prompt during the round, then show the complete canvas once the server ends the round. Include a basic brush/palette, timer, connection status and a clear ended state. Convert input to bounded segments; apply accepted events in server order rather than silently treating unconfirmed local input as authoritative.
- [ ] **Not Started** — Build audience UI: show both halves, timer and connection status; hide the prompt until round end. Apply the same rasterizer and ordered events, and support replay on reconnect.
- [ ] **Not Started** — Exercise multiple strokes, slow connections, disconnect/reconnect and window resizing; confirm UI updates do not block networking and that replay preserves the correct half and sequence.

**Acceptance:** three windows on the intended machines display the correct authorized views and the audience reveals the prompt only after the server ends the round.

## 8. End-to-end verification and demo

- [ ] **Not Started** — Run formatting, linting and full automated tests; record toolchain, OS, commands and any unavailable checks. Verify release builds on all demo machines.
- [ ] **Not Started** — Test the Cloudflare tunnel and chosen fallback with the actual three laptops, networks and classroom display. Verify executable compatibility and connection setup; then exercise connection loss, token-based rejoin, drawing by the other player during absence, seam clipping, deadline, prompt reveal and full-canvas reveal on both players' screens.
- [ ] **Not Started** — Compare audience halves with the corresponding player views and compare live pixels against a replay from accepted logs. Record known limitations, including in-memory recovery and any chosen retry/deduplication semantics.
- [ ] **Not Started** — Write README setup/run instructions and a timed demo script: launch server, tunnel, audience and local admin; have both players join; start the round from admin; demonstrate drawing, reconnect and reveal. Include the connectivity fallback and a concise safety explanation. Rehearse and record unresolved issues.

**Acceptance:** a clean checkout can be built and demonstrated using the documented steps, and the proposal's demo checks pass.
