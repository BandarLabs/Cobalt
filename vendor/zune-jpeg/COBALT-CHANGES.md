# Cobalt changes

Vendored zune-jpeg 0.4.21 from the locked registry release. The release names MIT, Apache-2.0 and Zlib as its licences but holds no text of them, so the three files here are from the repository it was made in.

Why: a progressive JPEG that ends right after a restart marker was never done. The decoder looked for the next marker, found that there is no more data, noted that and went on with the restart marker it already had, again and again. Fuzzing made such a file, of 37 KB. In a page it would have stopped Browse, and in a book the reader, until the owner restarted it.

Cobalt changes:

- `decode_mcu_ycbcr_progressive` (src/mcu_prog.rs) ends when there is no other marker, as it already did after a scan. What was decoded until then is the picture. Later releases do the same.
- Cargo.toml gains an empty `[workspace]` so the crate builds as its own package; it is patched in, not a workspace member.

A picture that was decoded before comes out as it did. No other source is changed.

Tests: crates/kobo-image, src/lib.rs (`a_jpeg_that_ends_after_a_restart_marker_is_shown_as_far_as_it_goes`).

How to drop it again: release 0.5.5 has the fix, and the `image` crate uses that from 0.25.9 on, which also builds with this compiler. That is another decoder for every picture, so it is a step of its own, with pictures compared before and after. Once it is that new here, remove this folder and the `zune-jpeg` line in `[patch.crates-io]` of each workspace, and run that test.
