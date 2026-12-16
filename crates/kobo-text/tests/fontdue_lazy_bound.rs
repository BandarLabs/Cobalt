//! The font rasteriser's glyph cache is bounded, and this proves it on the
//! face the reader actually sets.
//!
//! The device this reader runs on has half a gigabyte of memory. A cache that
//! grows with every glyph a book asks for is the difference between reading a
//! book and being killed for the memory, so the vendored fontdue keeps at most
//! 256 glyphs and one mebibyte of geometry, dropping the oldest as it goes.
//! Without this test that bound is a comment in a vendored crate.

use fontdue::{Font, FontSettings};

#[test]
fn the_glyph_cache_stays_within_its_bound_however_much_text_is_set() {
    let bytes = std::fs::read("fonts/Literata-Regular.ttf").expect("the reading face");
    let font = Font::from_bytes_lazy(bytes, FontSettings::default()).expect("a lazy face");
    assert!(
        font.lazy_geometry_usage().is_some(),
        "a face loaded lazily has to report what it is holding"
    );

    // Every printable ASCII character at four sizes: far more than the cache
    // may keep, so the bound is reached and then has to hold.
    for px in [12.0_f32, 18.0, 24.0, 32.0] {
        for byte in 0x20_u8..0x7f {
            let _ = font.rasterize(char::from(byte), px);
            let (glyphs, geometry) = font.lazy_geometry_usage().expect("still lazy");
            assert!(glyphs <= 256, "the cache held {glyphs} glyphs");
            assert!(
                geometry <= 1_048_576,
                "the cache held {geometry} bytes of geometry"
            );
        }
    }

    // And it did keep something: a bound that holds because nothing is cached
    // is not a cache.
    let (glyphs, geometry) = font.lazy_geometry_usage().expect("still lazy");
    assert!(glyphs > 0 && geometry > 0, "nothing was retained at all");
}
