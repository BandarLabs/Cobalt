//! Local, non-scripted drawings. Decode only visible artwork. An unusually
//! tall PNG is unpacked row by row into bounded 4-bit strips, so neither
//! the decoder nor the display host needs a full-size RGBA allocation.
use crate::pictures::Prepared;
use kobo_web_document::{ImageRef, LocalPicture};
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};

const MAX_STRIP_PIXELS: u64 = 12 * 1024 * 1024;
const ROWS: u32 = 510;

// The Page fetch can end after its first MiB. IHDR is enough to
// choose the Reader decoder, which verifies the whole file before use.
pub(super) fn strip_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.len() > kobo_image::MAX_SOURCE_BYTES {
        return None;
    }
    let source_width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let source_height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    if !(128..=1536).contains(&source_width)
        || source_height < 4 * source_width
        || !(2000..=24_000).contains(&source_height)
        || u64::from(source_width) * u64::from(source_height) > MAX_STRIP_PIXELS
    {
        return None;
    }
    Some((source_width, source_height))
}

pub(super) fn strips(bytes: &[u8], image: &ImageRef) -> Option<Vec<ImageRef>> {
    let (source_width, source_height) = strip_size(bytes)?;
    let mut decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(bytes),
        png::Limits { bytes: 1024 * 1024 },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    if reader.info().interlaced || reader.info().animation_control.is_some() {
        return None;
    }
    let (colour, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight {
        return None;
    }
    let channels = colour.samples();
    let mut result = Vec::new();
    let mut left = source_height;
    // Distribute the last few rows instead of making a sliver at the foot.
    let rows = source_height.div_ceil(source_height.div_ceil(ROWS));
    while left > 0 {
        let height = left.min(rows);
        let mut packed =
            Vec::with_capacity(usize::try_from((source_width * height).div_ceil(2)).ok()?);
        let mut high = None;
        for _ in 0..height {
            let row = reader.next_row().ok()??;
            for p in row.data().chunks_exact(channels) {
                let grey = match p {
                    [y] => *y,
                    [y, a] => on_white(*y, *a),
                    [r, g, b, ..] => {
                        let y = u8::try_from(
                            (77 * u32::from(*r) + 150 * u32::from(*g) + 29 * u32::from(*b)) >> 8,
                        )
                        .ok()?;
                        on_white(y, p.get(3).copied().unwrap_or(255))
                    }
                    _ => return None,
                };
                if let Some(first) = high.take() {
                    packed.push(first | (grey >> 4));
                } else {
                    high = Some(grey & 0xf0);
                }
            }
        }
        if let Some(first) = high {
            packed.push(first);
        }
        result.push(ImageRef {
            src: image.src.clone(),
            alt: String::new(),
            link: image.link,
            width: Some(source_width),
            height: Some(height),
            local: Some(LocalPicture::Strip(packed.into())),
        });
        left -= height;
    }
    reader.finish().ok()?;
    Some(result)
}

fn on_white(y: u8, a: u8) -> u8 {
    255 - u8::try_from(u16::from(255 - y) * u16::from(a) / 255).unwrap_or(255)
}

fn fonts() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_font_data(kobo_text::TEXT_FONT.to_vec());
        db.load_font_data(kobo_text::MONO_FONT.to_vec());
        db.set_sans_serif_family("Atkinson Hyperlegible");
        db.set_serif_family("Atkinson Hyperlegible");
        db.set_monospace_family("DejaVu Sans Mono");
        Arc::new(db)
    })
    .clone()
}
pub(super) fn diagram(xml: &str, room: (u32, u32), asset: Option<&[u8]>) -> Option<Prepared> {
    if xml.len() > 65536 || xml.contains("<!") {
        return None;
    }
    // A page can carry clip paths that point at each other in a ring, which
    // would end the browser rather than leave out one picture.
    let document = kobo_svg::parse(xml, u32::MAX).ok()?;
    let options = usvg::Options {
        fontdb: fonts(),
        font_family: "Atkinson Hyperlegible".into(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| {
                let bytes = asset?;
                if bytes.len() > 1024 * 1024 {
                    return None;
                }
                let (w, h) = kobo_image::size(bytes).ok()?;
                if u64::from(w) * u64::from(h) > 1_048_576 {
                    return None;
                }
                if bytes.starts_with(&[255, 216, 255]) {
                    Some(usvg::ImageKind::JPEG(Arc::new(bytes.to_vec())))
                } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    Some(usvg::ImageKind::PNG(Arc::new(bytes.to_vec())))
                } else {
                    None
                }
            }),
            resolve_data: Box::new(|_, _, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&document, &options).ok()?;
    if tree.root().children().is_empty() {
        return None;
    }
    let width = room.0.min(1152);
    let height = room.1.min(720);
    let mut pixels = tiny_skia::Pixmap::new(width, height)?;
    pixels.fill(tiny_skia::Color::WHITE);
    let scale = (f32::from(u16::try_from(width).ok()?) / tree.size().width())
        .min(f32::from(u16::try_from(height).ok()?) / tree.size().height());
    if !(0.001..=32.0).contains(&scale) {
        return None;
    }
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let grey = pixels
        .data()
        .chunks_exact(4)
        .map(|p| {
            let v = (77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2])) >> 8;
            u8::try_from(v).unwrap_or(255)
        })
        .collect::<Vec<_>>();
    if grey.iter().all(|y| *y > 248) {
        return None;
    }
    Some(Prepared {
        width,
        height,
        colour: false,
        pixels: grey,
    })
}

// Decline macro definitions, external input, dimensions and recursive
// expansion before invoking the typesetter on network text.
fn supported_math(tex: &str) -> bool {
    if tex.len() > 384 || tex.contains(['#', '%', '&', '$']) {
        return false;
    }
    let mut depth = 0;
    for c in tex.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if !(0..=12).contains(&depth) {
            return false;
        }
    }
    depth == 0
        && tex.split('\\').skip(1).all(|s| {
            let name = s
                .split(|c: char| !c.is_ascii_alphabetic())
                .next()
                .unwrap_or("");
            supported_command(name)
        })
}

fn supported_command(name: &str) -> bool {
    matches!(
        name,
        "" | "displaystyle"
            | "textstyle"
            | "frac"
            | "dfrac"
            | "tfrac"
            | "sqrt"
            | "sum"
            | "int"
            | "prod"
            | "left"
            | "right"
            | "sin"
            | "cos"
            | "log"
            | "ln"
            | "exp"
            | "tan"
            | "lim"
            | "infty"
            | "pi"
            | "phi"
            | "varphi"
            | "alpha"
            | "beta"
            | "gamma"
            | "delta"
            | "epsilon"
            | "theta"
            | "lambda"
            | "mu"
            | "sigma"
            | "tau"
            | "omega"
            | "Delta"
            | "Sigma"
            | "Theta"
            | "Omega"
            | "cdot"
            | "times"
            | "div"
            | "pm"
            | "mp"
            | "approx"
            | "neq"
            | "equiv"
            | "le"
            | "ge"
            | "leq"
            | "geq"
            | "in"
            | "notin"
            | "to"
            | "rightarrow"
            | "ldots"
            | "dots"
            | "cdots"
            | "ldotp"
            | "quad"
            | "qquad"
            | "mathbf"
            | "mathbb"
            | "mathcal"
            | "mathrm"
            | "text"
            | "overline"
            | "hat"
            | "vec"
            | "partial"
            | "nabla"
            | "forall"
            | "exists"
            | "subset"
            | "cup"
            | "cap"
            | "mod"
            | "varepsilon"
            | "lceil"
            | "rceil"
            | "lfloor"
            | "rfloor"
            | "mid"
            | "big"
            | "max"
            | "min"
            | "bmod"
            | "pmod"
    )
}

/// Measure using the actual ink so pagination and painting agree. Repeated
/// expressions share their pixels, including across page boundaries.
pub(super) fn prepare_formulae(pieces: &mut [kobo_web_layout::Piece]) {
    use kobo_web_layout::{Formula, Piece};
    let mut cache = std::collections::BTreeMap::<Arc<str>, Arc<Formula>>::new();
    let mut remaining = 1024 * 1024;
    for piece in pieces {
        let Piece::Prose(runs) = piece else { continue };
        for formula in runs.iter_mut().filter_map(|r| r.formula.as_mut()) {
            if let Some(previous) = cache.get(&formula.tex) {
                *formula = previous.clone();
                continue;
            }
            // Keep these separate from photo indices and Page's tile handles.
            let handle = kobo_ui::PictureHandle(
                0x7000_0000 + u32::try_from(cache.len()).unwrap_or_default(),
            );
            if remaining > 0 && cache.len() < 128 && supported_math(&formula.tex) {
                let ink = kobo_html::math::raster_inline(&formula.tex, 38.0).and_then(|bytes| {
                    let (w, h) = kobo_image::size(&bytes).ok()?;
                    if usize::try_from(w.checked_mul(h)?).ok()? > remaining {
                        return None;
                    }
                    let picture = crate::pictures::prepare_for(&bytes, w, h, false)?;
                    remaining -= picture.pixels.len();
                    let tile = kobo_ui::TilePicture::new(handle, picture.width, picture.height);
                    Some((tile, picture.pixels.into()))
                });
                Arc::make_mut(formula).ink = ink;
            }
            cache.insert(formula.tex.clone(), formula.clone());
        }
    }
}

pub(super) fn draw(image: &ImageRef, room: (u32, u32)) -> Option<Prepared> {
    match image.local.as_ref()? {
        LocalPicture::Svg(svg, _) => diagram(svg, room, None),
        LocalPicture::Formula(tex) => {
            if !supported_math(tex) {
                return None;
            }
            // Long expressions can exceed the reader's decode width at
            // full size. Limit the initial raster before scaling to the slot.
            let em = if tex.len() > 52 { 27.0 } else { 38.0 };
            let bytes = kobo_html::math::raster(tex, em)?;
            let (w, h) = kobo_image::size(&bytes).ok()?;
            crate::pictures::prepare_for(&bytes, w.min(room.0), h.min(room.1), false)
        }
        LocalPicture::Strip(data) => {
            let (width, height) = (image.width?, image.height?);
            let count = usize::try_from(width.checked_mul(height)?).ok()?;
            if count > 1536 * 510 || count.div_ceil(2) != data.len() {
                return None;
            }
            let pixels = data
                .iter()
                .flat_map(|b| [(b >> 4) * 17, (b & 15) * 17])
                .take(count)
                .collect();
            Some(Prepared {
                width,
                height,
                colour: false,
                pixels,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_web_document::{parse_document, Limits, Url};
    use std::fmt::Write as _;

    fn images(input: &str) -> Vec<ImageRef> {
        let base = Url::parse("https://example.org/posts/article").unwrap();
        let doc = parse_document(input.as_bytes(), &base, &Limits::DEFAULT);
        doc.images().into_iter().cloned().collect()
    }

    #[test]
    fn strips_keep_odd_rows_and_alpha_without_an_rgba_page() {
        let src = images(r#"<img src="/picture.png" alt="A comic">"#);
        let frame = image::ImageBuffer::from_fn(129, 2003, |x, y| {
            image::LumaA([
                if x % 2 == 0 { 0_u8 } else { 255 },
                if y == 2002 { 0 } else { 255 },
            ])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        frame.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let png = bytes.into_inner();
        let tiles = strips(&png, &src[0]).unwrap();
        assert_eq!(tiles.len(), 4);
        let mut rows = 0;
        for tile in tiles {
            let p = draw(&tile, (800, 600)).unwrap();
            assert!(p.height <= ROWS);
            assert_eq!(p.width, 129);
            for row in p.pixels.chunks_exact(129) {
                assert_eq!(row[0], if rows == 2002 { 255 } else { 0 });
                assert_eq!(row[1], 255);
                rows += 1;
            }
        }
        assert_eq!(rows, 2003);
        assert!(strips(&png[..png.len() / 2], &src[0]).is_none());
        let mut invalid = png;
        invalid[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(strips(&invalid, &src[0]).is_none());
    }

    #[test]
    fn diagram_inherits_page_paint_and_rejects_external_content() {
        let art = images(
            r##"<style>.box {fill:white} .ink {fill:black}</style>
            <svg width="120" height="80" aria-label="Box">
            <rect width="120" height="80" class="box"/>
            <rect x="20" y="20" width="20" height="20" class="ink"/>
            <image href="https://third.example/pixel" width="1" height="1"/>
            <use href="#loop" id="loop"/><script>alert(1)</script></svg>"##,
        );
        let Some(LocalPicture::Svg(xml, None)) = &art[0].local else {
            panic!("expected local diagram")
        };
        for denied in ["script", "third.example", "loop"] {
            assert!(!xml.contains(denied));
        }
        let pixels = draw(&art[0], (120, 80)).unwrap().pixels;
        assert_eq!(pixels[0], 255);
        assert_eq!(pixels[30 * 120 + 30], 0);
    }

    #[test]
    fn reader_selects_responsive_vectors_and_separates_block_labels() {
        let base = Url::parse("https://example.org/article").unwrap();
        let html = br"<style>.narrow{display:none}.note span{display:block}
            @media(max-width:600px){.narrow{display:block}.wide{display:none}}</style>
            <svg class='narrow' viewBox='0 0 120 80'><rect width='120' height='80' fill='black'/></svg>
            <div class='wide'>Wide alternative</div><div class='note'>Alpha<span>Beta</span></div>";
        let parse = |width| {
            kobo_web_document::parse_reader_document(
                html,
                &base,
                &Limits::DEFAULT,
                false,
                kobo_web_document::MediaContext::new(width),
            )
        };
        let small = parse(536);
        assert!(small.visible_text().contains("Alpha Beta"));
        assert!(!small.visible_text().contains("Wide alternative"));
        assert!(draw(small.images()[0], (120, 80)).is_some());
        let large = parse(800);
        assert!(large.images().is_empty());
        assert!(large.visible_text().contains("Wide alternative"));
    }

    #[test]
    fn display_math_and_mathml_produce_ink_with_no_script_engine() {
        for input in [
            r"<p>A <em>spiral</em> $$r =a e^{b\theta},$$ where $e$ is the base.</p>",
            r"<p>$$b=\frac{\ln{\phi}}{(\pi/2)}=0.3063489...$$ where $ \phi$ is a ratio.</p>",
            r"<p>Before \[ x^2 + y^2 \] after.</p>",
            r"<p>$$N=1+\lceil 1/\varepsilon\rceil$$</p>",
            r"<p>$$\mathrm{rad}(m)=\prod_{p\mid m}p$$</p>",
            r"<p>$$1 - ax_{i+1} = 1 - a(x_i(2 - ax_i)) = 1 - 2ax_i + a^2x_i^2 = (1 - ax_i)^2$$</p>",
            r"<p>$$\phi = \frac{1+\sqrt{5}}{2}$$</p>",
            "<math display='block'><mfrac><mi>x</mi><mn>2</mn></mfrac></math>",
        ] {
            let art = images(input);
            assert_eq!(art.len(), 1, "{input}");
            let picture = draw(&art[0], (800, 160)).unwrap();
            assert!(picture.pixels.iter().any(|y| *y < 160));
            assert!(picture.pixels.contains(&255));
        }
        for denied in [
            r"\def\x{\x}\x",
            r"\input{file}",
            r"\rule{1in}{50in}",
            "{{{",
            "$",
        ] {
            assert!(!supported_math(denied));
        }
    }

    /// A drawing that refers to itself once ended the whole app. A refused
    /// one is left out of the page, like any other picture that cannot be read.
    fn refused(svg: &str) {
        assert!(diagram(svg, (120, 80), None).is_none());
    }

    #[test]
    fn three_masks_that_use_each_other_are_not_drawn() {
        refused(include_str!(
            "../../../crates/kobo-svg/drawings/three-masks.svg"
        ));
    }

    #[test]
    fn three_clip_paths_that_use_each_other_are_not_drawn() {
        refused(include_str!(
            "../../../crates/kobo-svg/drawings/three-clip-paths.svg"
        ));
    }

    #[test]
    fn a_pattern_inside_the_shape_it_fills_is_not_drawn() {
        refused(include_str!(
            "../../../crates/kobo-svg/drawings/pattern-in-its-own-fill.svg"
        ));
    }

    #[test]
    fn a_clip_path_and_a_mask_that_use_each_other_are_not_drawn() {
        refused(include_str!(
            "../../../crates/kobo-svg/drawings/clip-path-and-mask.svg"
        ));
    }

    #[test]
    fn a_ring_through_a_clip_path_a_mask_and_a_pattern_is_not_drawn() {
        refused(include_str!(
            "../../../crates/kobo-svg/drawings/clip-path-mask-and-pattern.svg"
        ));
    }

    #[test]
    fn nine_thousand_nested_groups_are_not_drawn() {
        refused(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{}<rect width="9" height="9"/>{}</svg>"#,
            "<g>".repeat(9000),
            "</g>".repeat(9000)
        ));
    }

    #[test]
    fn a_long_chain_of_masks_that_never_closes_is_not_drawn() {
        let mut chain = String::new();
        for at in 0..500 {
            let next = at + 1;
            write!(
                chain,
                r#"<mask id="{at}"><path d="M0 0h9v9z" mask="url(#{next})"/></mask>"#
            )
            .unwrap();
        }
        refused(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{chain}<mask id="500"><path d="M0 0h9v9z"/></mask><rect width="9" height="9" mask="url(#0)"/></svg>"#
        ));
    }

    /// The page's own markup, taken all the way to the painter: a page keeps
    /// its clip paths when a drawing is copied out of it.
    fn page_draws(contents: &str) -> bool {
        let art = images(&format!(
            r#"<svg width="120" height="80" viewBox="0 0 9 9">{contents}</svg>"#
        ));
        assert_eq!(art.len(), 1, "the drawing never left the page");
        draw(&art[0], (120, 80)).is_some()
    }

    #[test]
    fn a_web_page_with_an_ordinary_clip_path_still_shows_its_drawing() {
        assert!(page_draws(
            r#"<style>.a{clip-path:url(#a)}.b{fill:black}</style>
            <g class="a"><clipPath id="a"><rect class="b" width="5" height="5"/></clipPath>
            <rect class="b" width="9" height="9"/></g>"#
        ));
    }

    #[test]
    fn a_web_page_with_clip_paths_in_a_ring_shows_no_drawing() {
        assert!(!page_draws(
            r#"<clipPath id="a" clip-path="url(#b)"><rect width="9" height="9"/></clipPath>
            <clipPath id="b" clip-path="url(#c)"><rect width="9" height="9"/></clipPath>
            <clipPath id="c" clip-path="url(#a)"><rect width="9" height="9"/></clipPath>
            <rect width="9" height="9" clip-path="url(#a)"/>"#
        ));
    }

    #[test]
    fn a_web_page_with_a_ring_in_its_style_rules_shows_no_drawing() {
        assert!(!page_draws(
            r#"<style>.a{clip-path:url(#b)}.b{clip-path:url(#c)}.c{clip-path:url(#a)}</style>
            <clipPath id="a" class="a"><rect width="9" height="9"/></clipPath>
            <clipPath id="b" class="b"><rect width="9" height="9"/></clipPath>
            <clipPath id="c" class="c"><rect width="9" height="9"/></clipPath>
            <rect width="9" height="9" class="c"/>"#
        ));
    }
}
