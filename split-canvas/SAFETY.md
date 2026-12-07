# Safety argument: the split framebuffer

`src/split_framebuffer.rs` is the only file that uses `unsafe`. The rest of the crate forbids it (`#![deny(unsafe_code)]` in `lib.rs`).

Two threads draw into one 1024 × 768 picture at the same time: one draws the left half, the other the right half. The picture is stored row by row, so every row has some left pixels followed by some right pixels, and the two halves are mixed together in memory. Normal Rust borrowing can't give each thread a `&mut` to "its half", so the pixels are stored as `UnsafeCell` bytes that both threads write through.

A `HalfWriter` is the permission to write one half. `claim(half)` hands one out, `apply` and `clear` draw with it, `HalfWriter::snapshot(&left, &right)` copies the whole picture, and dropping a writer gives its half back.

A safe version is possible: cut every row in two and hand out the pieces. But the threads would have to borrow the pieces again for every batch of strokes.

## Hazards

1. Two threads write the same pixel at the same time.
2. Someone reads the picture while a thread is writing to it.
3. A write lands outside the buffer.
4. The buffer is freed while a thread is still using it.
5. A half passes from one thread to another, and the new thread doesn't see what the old one wrote.
6. A writer from one picture is used with a different picture.

## Invariant

- **I1.** Each half has at most one writer, and its "taken" flag is set exactly while that writer exists.
- **I2.** A writer only writes pixels in its own half. The two halves don't overlap.
- **I3.** Writing needs `&mut` to the writer. Reading needs `&` to both writers.
- **I4.** Every writer keeps the buffer alive (it holds an `Arc` to it).

## Establish

`new` checks the size: at least 2 pixels wide, so each half gets a column, and at most 16384 in each direction. It computes the buffer length with checked multiplication. Both flags start as "free" and no writers exist, so I1 holds. The buffer is created inside an `Arc`, so every writer made later can hold it (I4).

## Maintain

- **I1.** `claim` flips the flag from free to taken in one atomic step. If the half is already taken, it returns `None`. Only `claim` can make a writer, because its fields are private, and writers can't be cloned. Only dropping a writer frees the flag, and that also happens if its thread panics.
- **I2.** Every write goes through one function, `write_pixel`. Before writing, it checks that the pixel is in the writer's columns and inside the picture, and panics if not. It then uses a bounds-checked slice. So even a bug in the stroke math can't reach the other half or leave the buffer. This rules out hazards 1 and 3.
- **I3.** `apply` and `clear` take `&mut self`. While `snapshot` holds `&left` and `&right`, Rust won't allow `&mut` to either, and by I1 there are no other writers. So nothing writes during the read. This rules out hazard 2.
- **I4.** The buffer is freed only after the last writer is gone. This rules out hazard 4.
- **Hazard 5.** Dropping a writer frees the flag with `Release`, and `claim` takes it with `Acquire`. That pair guarantees the new writer sees everything the old one wrote.
- **Hazard 6.** A writer only ever writes to the buffer it came from. `snapshot` checks that both writers come from the same picture and are the left and right ones, and returns an error otherwise.

Because of this, a bug in the code that uses this module can only cause wrong pixels, an error or a panic, never a data race or a write outside the buffer.
