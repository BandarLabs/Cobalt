Vendored heifer-av1-dec 1.10.0 from the registry release. Original MIT and Apache-2.0 licences retained in LICENSE-MIT and LICENSE-APACHE.

Cobalt changes:

- It builds with Rust 1.85.1 instead of 1.88. Six conditions that tie a `let` to others are written one inside the other, and `as_chunks`, `as_chunks_mut` and `split_off` of slices, which the older standard library does not have, are in `src/chunks.rs`. The first two need `bytemuck` (Zlib OR Apache-2.0 OR MIT), which the drawing library has brought along already.
- `Decoder::with_luma_alone` makes the brightness of a picture without its colors. They are read, as what follows them needs that, but their samples are not made. A grey panel shows nothing else.
- `Decoder::without_filters` leaves out the filters that smooth a decoded picture, and its film grain, for one that is made much smaller at once. Nothing in a still picture is predicted from what they change.
- Both count only for a frame that stands alone and that no other refers to.
- The published crate's tests, with their entries in Cargo.toml, are left out.
- Cargo.toml gains an empty `[workspace]` so the crate builds as its own package; it is patched in, not a workspace member.

No other source is changed.
