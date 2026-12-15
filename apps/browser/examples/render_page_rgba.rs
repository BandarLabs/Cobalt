//! Render a page to a raw RGBA buffer for pixel comparison against Chrome.
//!
//!   cargo run -p <browser crate> --example `render_page_rgba` -- page.html width out.rgba [sheet.css ...]
//!
//! The Chrome half is `tools/chrome-probe.mjs <page.html> <width> --screenshot chrome.png`; convert
//! that PNG to RGBA and compare with /downloads/pdiff.py. This exists because the earlier measurement
//! harness lived in /tmp and was lost with the box, and a render comparison is only worth having if it
//! can be reproduced.
use kobo_text::page_font_session::PageFontSession;
use kobo_web_document::{
    basic_page::paint_basic_page,
    box_tree::BoxTree,
    css_text_page::FontProvider,
    display_list::{Command, DisplayList, Rgb},
    inline_lines::GlyphBitmap,
    Limits,
};
struct Face(PageFontSession);
impl FontProvider for Face {
    fn page_character_metrics(
        &self,
        ch: char,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Option<kobo_web_document::css_text_page::NormalLineMetrics> {
        let (height, baseline) = self.0.character_line_metrics(ch, size, bold, italic)?;
        Some(kobo_web_document::css_text_page::NormalLineMetrics { height, baseline })
    }
    fn page_shape(
        &self,
        text: &str,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Option<Vec<kobo_web_document::css_text_page::PageCluster>> {
        Some(
            self.0
                .shape(text, size, bold, italic)?
                .into_iter()
                .map(|c| kobo_web_document::css_text_page::PageCluster {
                    start: c.start,
                    end: c.end,
                    advance: c.glyph.advance,
                    missing: c.glyph.missing,
                    bitmap: GlyphBitmap {
                        left: c.glyph.left,
                        top: c.glyph.top,
                        width: c.glyph.width,
                        height: c.glyph.height,
                        coverage: c.glyph.coverage,
                    },
                })
                .collect(),
        )
    }
    fn has_glyph(&self, c: char, b: bool) -> Option<bool> {
        Some(self.0.has_glyph(c, b, false))
    }
    fn advance(&self, c: char, s: u32, b: bool) -> Option<u32> {
        self.0.advance(c, s, b, false)
    }
    fn line_height(&self, s: u32, b: bool) -> Option<u32> {
        Some(self.0.line_metrics(s, b, false)?.0)
    }
    fn baseline_offset(&self, s: u32, b: bool) -> Option<i32> {
        Some(self.0.line_metrics(s, b, false)?.1)
    }
    fn raster(&self, c: char, s: u32, b: bool) -> Option<GlyphBitmap> {
        self.page_raster(c, s, b, false)
    }
    fn page_advance(&self, c: char, s: u32, b: bool, i: bool) -> Option<u32> {
        self.0.advance(c, s, b, i)
    }
    fn page_raster(&self, c: char, s: u32, b: bool, i: bool) -> Option<GlyphBitmap> {
        let glyph = self.0.raster(c, s, b, i)?;
        Some(GlyphBitmap {
            left: glyph.left,
            top: glyph.top,
            width: glyph.width,
            height: glyph.height,
            coverage: glyph.coverage,
        })
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let page = std::fs::read(args.get(1).ok_or("input HTML required")?)?;
    let width: u32 = args.get(2).ok_or("width required")?.parse()?;
    let out_path = args.get(3).ok_or("output RGBA required")?;
    let sheets: Vec<Vec<u8>> = args
        .iter()
        .skip(4)
        .filter(|path| !path.starts_with("--"))
        .map(std::fs::read)
        .collect::<Result<_, _>>()?;
    let session = PageFontSession::bundled()?;
    // The device path folds the media queries at the real width before styling, so the comparison is
    // against the page the reader would actually lay out at this width, not a wider one.
    let raw = std::env::args().any(|a| a == "--raw");
    let fold = std::env::args().any(|a| a == "--fold");
    // The device folds the linked sheet's media queries at the REAL width before styling, which is
    // what makes the narrow-screen rules in a sheet apply. Without it the comparison is against a
    // page whose mobile header was never switched on.
    let html = if raw {
        page.clone()
    } else if fold {
        // `prefilter_linked_sheet_for_basic` returns the FOLDED SHEET, not the page: the page stays
        // as it is and the filtered CSS is handed to the parser as the single linked sheet.
        page.clone()
    } else {
        kobo_web_document::basic_page::normalize_for_basic(&page, width)
    };
    let mut css = Vec::new();
    for sheet in &sheets {
        css.extend_from_slice(sheet);
        css.push(b'\n');
    }
    let folded: Vec<Vec<u8>> = if fold {
        vec![kobo_web_document::basic_page::prefilter_linked_sheet_for_basic(&page, &css, width).0]
    } else {
        Vec::new()
    };
    let styled = kobo_web_document::parse_style_tree_with_inline_sheets_and_selectors(
        &html,
        if fold { &folded[..] } else { &sheets[..] },
        &Limits::DEFAULT,
        Some(kobo_web_document::MediaContext::new(width).ok_or("viewport")?),
        kobo_web_document::SupplyBudget {
            max_linked_sheets: 16,
            max_sheet_bytes: 1_048_576,
            max_aggregate_bytes: 4_194_304,
        },
    );
    let tree = BoxTree::from_style(&styled);
    let (commands, stats, height) = paint_basic_page(&tree, width, 20_000, &Face(session))?;
    // Only the top rows are compared (the header), and the display list charges a glyph budget for
    // every run on the page, which a full article exceeds. Draw commands entirely below the window
    // are dropped AFTER layout, so nothing about the layout changes; clips are kept.
    let rows: u32 = 200;
    let below = |top: i32| top >= i32::try_from(rows).unwrap_or(i32::MAX);
    let mut list = DisplayList::default();
    for c in commands {
        match c {
            Command::Fill { rect, .. } if below(rect.y) => {}
            Command::BgImage { area, .. } if below(area.y) => {}
            Command::GlyphRun { bounds, .. } if below(bounds.y) => {}
            Command::Fill {
                rect,
                color,
                source,
            } => list
                .fill(rect, color, source)
                .map_err(|e| format!("{e:?}"))?,
            Command::BgImage { area, spec, source } => list
                .bg_image(area, spec, source)
                .map_err(|e| format!("{e:?}"))?,
            Command::GlyphRun {
                text: _,
                bounds,
                layout,
                coverage,
                color,
                source,
            } => list
                .glyph_run(bounds, layout, coverage, color, source)
                .map_err(|e| format!("{e:?}"))?,
            Command::PushClip(r) => list.push_clip(r).map_err(|e| format!("{e:?}"))?,
            Command::PopClip => list.pop_clip().map_err(|e| format!("{e:?}"))?,
        }
    }
    // Only the top rows are compared (the header), and rasterising the whole page charges a glyph
    // budget for every run in it, so the buffer is the comparison window, not the page height.
    let height = u32::try_from(height.clamp(1, 20_000))?;
    let rgba = list
        .rasterize(width, rows.min(height), Rgb(255, 255, 255))
        .map_err(|e| format!("{e:?}"))?;
    std::fs::write(out_path, &rgba)?;
    // Diagnostics on stderr so stdout stays a clean number for scripts.
    let rows = rows.min(height);
    eprintln!(
        "rendered {width}x{rows} of {height} status={:?} approximations={:?} blocks={}",
        styled.status(),
        styled.approximation_counts(),
        stats.blocks_painted
    );
    println!("{width}x{rows}");
    Ok(())
}
