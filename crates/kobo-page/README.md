# Embed the Smalt page engine

Browse on Kobo and Smalt on macOS and Linux use this Rust crate. A host
supplies a document, fonts, a way to fetch resources and an event loop.
The engine runs scripts, builds the DOM, applies CSS, lays out the page
and paints into memory. No window system or browser shell is required.

Try the [standalone example](examples/offscreen.rs) from the repository root.

```sh
cargo run --locked --release -p kobo-page --example offscreen > page.ppm
```

The document sets its title and text with JavaScript. The program checks
the title, renders one frame and writes an RGB image to standard output.

## Use it from another Rust project

Check out Cobalt from `beta` next to the host project. Use a single checkout at a
pinned revision, keep the host’s Cargo.lock and update them together.
Cargo reads patches from the top-level workspace only. Include the following
in the host’s root Cargo.toml for the default engine features.

```toml
[dependencies]
kobo-page = { path = "../Cobalt/crates/kobo-page" }

[patch.crates-io]
html5ever = { path = "../Cobalt/vendor/html5ever" }
tiny-skia-path = { path = "../Cobalt/vendor/tiny-skia-path" }
heifer-av1-dec = { path = "../Cobalt/vendor/heifer-av1-dec" }
```

Use the example as src/main.rs. The crate is unpublished and its API can
change between revisions. See the repository [license](../../LICENSE).
Additional features can require more of the root workspace’s patches.

## Host responsibilities

- Share a `render::FontBook` between pages at the same density on one thread. Keep a
  `render::Painter` between frames and use `set_room` to size its image cache.
- Feed `LivePage::read` UTF-8 or `read_bytes` the response bytes, then call
  `end`. The example uses `net::Offline` and a bounded `run` for a static
  result. Interactive hosts drive `step` and handle timers, input, resource
  requests and navigation. Set `Options::scripting` to false for static HTML.
- `paint_window` returns owned, tightly packed rows of RGB8 or gray8.
  Width and height are output pixels. Top is in CSS pixels. Scale is the
  number of output pixels per CSS pixel. For a small display paint one
  strip at a time. For frequent scrolling reuse the scene and bands with
  the lower-level painter as Browse does.
- The byte limit applies to one output buffer. Set `Options::heap` for
  scripts and `Options::beside` for other tracked page allocations.
  These limits do not bound process memory. The host owns network policy,
  permissions, storage and process isolation for untrusted input.
- Start with the default feature set. Enable capabilities such as
  `movement`, `helpers`, `large` and `wasm` only when the host can support
  their cost. Keep fixes to web behavior in the shared crates.
