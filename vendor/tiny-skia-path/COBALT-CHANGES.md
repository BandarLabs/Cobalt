Vendored tiny-skia-path 0.11.4 from the locked registry release. Original BSD-3-Clause licence retained in LICENSE.

Why: this crate holds the rectangles and lengths of every drawing (SVG) a page shows. Some of its conversions unwrapped a result that is `None` for numbers a file can hold, and release builds abort on panic, so one such drawing closed Browse. Example: a line 0.00001 wide at x = 100 with a pattern a tenth as wide. The next number after 100 is further away than the pattern is wide, so the rectangle had no width. This happens while the file is read, before a caller can look at anything.

Cobalt changes:

- `NonZeroRect::bbox_transform`, `NonZeroRect::to_rect`, `Rect::bbox_transform` (src/rect.rs) and `Size::to_non_zero_rect` (src/size.rs) give the nearest rectangle there is when the numbers make none: it stays where it is, its width and height are the smallest that can be told apart there, and all numbers are finite.
- `NonZeroRect::to_int_rect` (src/rect.rs) and `IntSize::to_int_rect` (src/size.rs) cut a rectangle that ends beyond what an i32 can say.
- `Size::scale_to` and `Size::expand_to` (`size_scale_f64` in src/size.rs) give the size they were asked to reach when the ratio is too far from 1 for an f32.
- `find_quad_max_curvature` (src/path_geometry.rs) takes the start of a curve when its points are so far out that the answer is no number.
- Cargo.toml gains an empty `[workspace]` so the crate builds as its own package; it is patched in, not a workspace member.

The result for every input that did not panic is unchanged. No other source is changed, and no unsafe code is added.

The other unwraps, each looked at once:

- `IntRect::to_rect` (src/rect.rs): cannot fail. An IntRect ends within i32, so its ends are finite and in order as f32.
- `NonZeroRect::size` (src/rect.rs): cannot fail. The ends are finite, not the same, and their distance was checked when the rectangle was made.
- `IntSize::to_size`, `Size::to_int_size` and both in `size_scale` (src/size.rs): cannot fail. They need a whole number above zero, and get one from `max(1, ..)` or from rounding a positive number up.
- `PathBuilder::conic_to` (src/path_builder.rs): cannot fail. The line before it makes sure that there is a point.
- `cubic_perp_ray` (src/stroker.rs): cannot fail. The branches before it take the values at 0 and 1, and the type of `t` has no others outside.
- `unreachable!` in src/stroker.rs (`check_cubic_linear`): not reached. A cubic has at most three places of greatest curvature, and there is a case for each count.
- All others are in the crate's own tests.

Tests: crates/kobo-paint, src/pens.rs (`shapes_too_thin_for_their_place_are_read_and_painted` and the random drawings).

How to drop it again: when a published release no longer unwraps these, remove this folder and the `tiny-skia-path` line in `[patch.crates-io]` of each workspace, and run those tests.
