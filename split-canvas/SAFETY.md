# Safety argument: the split framebuffer

`src/split_framebuffer.rs` is the only module in the crate allowed to use `unsafe` (`lib.rs` has `#![deny(unsafe_code)]`; `src/wasm.rs` opts back in only for `#[no_mangle]` exports and has no `unsafe` blocks). It lets two threads draw into the left and right halves of one RGBA framebuffer at the same time, without locks. Its structure follows HW3's `scheduler.rs`: a buffer of `UnsafeCell`s, plus capabilities that cannot be forged or copied and that decide who may write where.

## Why `unsafe`

The server keeps one combined 1024 × 768 picture. Its pixels are stored row by row, so each row holds a stretch of left-half pixels followed by a stretch of right-half pixels. The two halves interleave in memory, so the borrow checker cannot hand out one `&mut` covering "the left half" and another covering "the right half": `split_at_mut` splits a slice only once, at a single point.

A safe version is possible: split each row with `chunks_exact_mut` and `split_at_mut`, and give each thread a `Vec<&mut [u8]>` of its row pieces. But those borrows last only for one scope, so long-lived worker threads would have to re-borrow the buffer for every batch of strokes. The course project asks for an `unsafe` partition of one shared buffer. This module keeps that `unsafe` part small and puts a safe interface around it. The safe, single-threaded `rasterizer::Framebuffer` remains the reference that every result is compared against.

## Interface

- `SplitFramebuffer::new(width, height) -> Arc<SplitFramebuffer>`: white RGBA pixels in `Box<[UnsafeCell<u8>]>`, and one claim flag per half.
- `SplitFramebuffer::claim(half) -> Option<HalfWriter>`: the only way to get a writer. It fails while another writer for that half exists.
- `HalfWriter::apply(&mut self, stroke)` and `HalfWriter::clear(&mut self)`: write pixels of this writer's half only.
- `HalfWriter::snapshot(left: &HalfWriter, right: &HalfWriter) -> Vec<u8>`: copies the whole picture. It needs both writers of the same framebuffer.
- Dropping a `HalfWriter` releases its claim.

`HalfWriter` has private fields and is neither `Clone` nor `Copy`. Doc tests in the module check that code outside it cannot construct or clone one.

## Hazards

1. **Data race between writers:** two threads write the same byte, for example if one half has two writers or a stroke from one half reaches the other half's columns.
2. **Read during a write:** reading pixels (a snapshot) while a writer may be changing them.
3. **Out-of-bounds access:** an index past the end of the buffer, including from arithmetic overflow.
4. **Use after free:** the buffer is freed while a writer still uses it.
5. **Unsynchronized handover:** a half's writer is dropped on one thread and the half is claimed again on another. Without synchronization, the old writes and the new writes would race.
6. **Wrong buffer:** a writer, or a pair of writers in a snapshot, used with a buffer other than the one it came from.

## Invariants

- **I1 (one writer per half):** for each half, at most one `HalfWriter` exists at any time. The half's claim flag is `true` exactly while it exists.
- **I2 (writes stay in the half):** a writer writes only bytes of pixels `(x, y)` with `y < height` and `x` in its half's columns: `0 ≤ x < ⌊W/2⌋` for left, `⌊W/2⌋ ≤ x < W` for right. The two column ranges do not overlap.
- **I3 (writes need `&mut`):** every write goes through a `&mut HalfWriter`, and reads happen only in `snapshot`, which holds `&` to both writers.
- **I4 (the buffer outlives its writers):** every `HalfWriter` owns an `Arc` to its framebuffer.

## Establish

`new` checks `2 ≤ width ≤ 16384` and `1 ≤ height ≤ 16384`, so each half has at least one column. It computes the byte length `width × height × 4` with checked multiplication and allocates it fallibly. Both claim flags start `false`, and no writer exists yet, so I1 holds. The buffer is created inside an `Arc`, so I4 holds for every writer made later.

## Maintain

- **I1:** `claim` sets the flag with `compare_exchange(false, true)`, so at most one caller can succeed while the flag is `true`. Only `claim` creates a writer, because the fields are private. A writer cannot be cloned, and its `Drop` is the only place that clears the flag. A panic on a worker thread drops the writer while unwinding, which releases the claim, so a replacement worker can claim the half again (hazard 5 below covers the ordering).
- **I2:** writes go through one private function, `write_pixel`. Before every write it checks `x` against the writer's column range and `y < height`, and panics if either check fails. It then indexes the buffer with a bounds-checked slice. So I2 does not depend on the stroke math being correct. The pixels come from the same `rasterizer::for_each_covered` function the safe reference uses, which is what makes the outputs identical.
- **I3:** `apply` and `clear` take `&mut self`, so while any `&HalfWriter` exists, that writer cannot write. `snapshot` takes `&left` and `&right`, so neither can write during the copy. By I1 no other writer exists, so no byte is written during the read (hazard 2).
- **I4:** each writer holds an `Arc`, so the buffer is freed only after the last writer and the last other handle are dropped (hazard 4).
- **Hazard 3:** column and row checks come before indexing. The byte index `(y × W + x) × 4` is at most `16384² × 4`, far below `usize::MAX` on 64-bit targets. Slice indexing is bounds-checked, so a mistake panics instead of writing out of bounds.
- **Hazard 5:** `Drop` clears the flag with `Release`, and `claim` sets it with `Acquire`. All writes by the old writer therefore happen before any write by the new writer. A writer moved to another thread, for example over a channel, is synchronized by that move: safe Rust offers no way to move a value between threads without synchronization. So the snapshot thread sees all earlier writes.
- **Hazard 6:** a writer reaches the buffer only through its own `Arc`; no method takes a writer together with another buffer. `snapshot` checks that both writers share the same buffer (`Arc::ptr_eq`) and are the left and right writers, and returns an error otherwise.

## Snapshot protocol

`renderer::ParallelRenderer` runs one worker thread per half, and each worker owns its half's `HalfWriter`. The event loop sends accepted strokes to the matching worker in acceptance order, over a FIFO channel, so each half is drawn in sequence order. To read the picture, the event loop sends both workers a "lend" job. Each worker finishes every job queued before it, sends its writer back, and waits. The event loop now owns both writers, calls `HalfWriter::snapshot`, and returns them. The snapshot therefore contains exactly the strokes submitted before it. The workers cannot write during it: by the borrow rules they no longer hold their writers. A sequence counter alone would not give this guarantee; owning the writers does.

## Panics and shutdown

A panic in `write_pixel` means a bug in this module. It can leave pixels half-drawn, but it cannot cause a data race or an out-of-bounds write. The writer is dropped while unwinding, which releases its claim. The renderer then reports that the worker is gone, and later snapshots return an error. Dropping `ParallelRenderer` closes both job channels and joins both threads.

## Checks and their limits

- `tests/split_framebuffer.rs` compares the parallel output with the safe reference, pixel for pixel. It uses deterministic stroke logs, varied thread interleavings, both halves, strokes across the seam, and even and odd widths. It also tests exclusive claims, release after a drop and after a panic, mismatched snapshots, invalid strokes and `clear`.
- `tests/renderer.rs` checks per-half ordering through the worker threads, the snapshot barrier and `clear`.
- Miri (`cargo +nightly miri test --test split_framebuffer`) runs the framebuffer tests with smaller inputs and checks them for undefined behaviour and data races, under Stacked Borrows by default. Miri only checks the executions it runs, so it is evidence, not proof. The renderer and network tests use Tokio and real threads, and do not run under Miri.
- Results (Rust 1.98.0, Apple M2 Pro): all tests pass. Miri passes under Stacked Borrows and Tree Borrows (`MIRIFLAGS=-Zmiri-tree-borrows`), and the handover test passes over 8 scheduler seeds (`MIRIFLAGS=-Zmiri-many-seeds=0..8`). As a check on the checks: with the claim flag's `Release`/`Acquire` weakened to `Relaxed`, Miri reports a data race in the handover test on 4 of those 8 seeds, which is hazard 5.
- Performance (`cargo run --release --example bench_render`): 20,000 strokes take about 18 ms on the safe framebuffer and about 10 ms on the parallel renderer, with identical output. That is about 1.85× on this machine. A round's strokes arrive over 90 seconds, so this does not change how the game feels.
- Neither the tests nor Miri prove soundness. The argument above does, and it should be reviewed by a teammate.
