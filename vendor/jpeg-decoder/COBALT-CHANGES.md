Vendored jpeg-decoder 0.3.2 from the locked registry release. Original MIT and Apache-2.0 licences retained in LICENSE-MIT and LICENSE-APACHE.

Cobalt changes:

- Every component is decoded on the thread that asked. The published crate starts a thread for each colour component of a picture more than 128 dots across and waits for its answer. Applications in Cobalt may not start threads, so every such picture failed, and on a reader where the refusal was not reported the application waited for good. There is one core on most readers, so a second thread gained nothing there. `src/worker/multithreaded.rs`, `src/worker/rayon.rs` and the `rayon` feature are removed.
- The published crate's tests, benchmarks and examples are left out, with their entries in Cargo.toml.
- Cargo.toml gains an empty `[workspace]` so the crate builds as its own package; it is patched in, not a workspace member.

No other source is changed.
