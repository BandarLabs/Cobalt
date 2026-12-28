Vendored dlmalloc 0.2.14 from the locked registry release. Original MIT and Apache-2.0 licences retained in LICENSE-MIT and LICENSE-APACHE.

Cobalt changes:

- As the allocator of a program, it leaves pieces of 128 KB and more to the system, which gets each back when it is freed (`src/global.rs`, with the size as `LARGE`). An application may map 256 MB. The published crate keeps such pieces among the small ones, and a page of a newspaper left holes there that nothing fitted: it came to 233 MB where the system's own allocator took 188.
- `tests/sizes.rs` tests that. The published crate's tests are left out, with their entries in Cargo.toml and the dependencies only they had.
- The feature for building it into the standard library is left out of Cargo.toml, which also gains an empty `[workspace]` so the crate builds as its own package; it is patched in, not a workspace member.

No other source is changed.
