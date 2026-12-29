Vendored html5ever 0.40.1 from the locked registry release. Original MIT and Apache-2.0 licences retained in LICENSE-MIT and LICENSE-APACHE.

Cobalt changes:

- The names of a tag's attributes are kept in a set once there are more than 32 of them (`has_attribute` in `src/tokenizer/mod.rs`). The published crate compares each new attribute with all before it, and a tag with a hundred thousand of them held a reader for three minutes, in which no script limit and no stop button counts.
- A template leaves the "frameset-ok" flag of the page around it as it was (`frameset_ok_outside` in `src/tree_builder`), as the HTML standard has it now.
- The published crate's tests, benchmarks and examples are left out, with their entries in Cargo.toml and the dependencies only they had.
- Cargo.toml gains an empty `[workspace]` so the crate builds as its own package; it is patched in, not a workspace member.

No other source is changed.
