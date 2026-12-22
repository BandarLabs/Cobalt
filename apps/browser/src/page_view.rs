//! Page view: the basic painter's output as paged, device-scale screens.
//!
//! Page view paints
//! the arriving page through `basic_page`, cuts the painted column into
//! screens at line boundaries, and rasters one screen at a time at the
//! panel's scale, so a 300 ppi panel gets text at reading size instead of
//! 1:1 CSS pixels. The census the painter returns decides whether the page
//! is shown this way at all: past a skip threshold the reader is the
//! honest presentation and the view falls back to it.
//!
//! Memory stays bounded by construction: the raster buffer is one screen,
//! not one page.

use kobo_text::page_font_session::PageFontSession;
use kobo_web_document::basic_page::{
    normalize_for_basic_full, paint_basic_column_families, PartialStats,
};
use kobo_web_document::box_tree::BoxTree;
use kobo_web_document::css_text_page::{FontProvider, NormalLineMetrics, PageCluster};
use kobo_web_document::display_list::{Command, Rect, Rgb};
use kobo_web_document::inline_lines::GlyphBitmap;
use kobo_web_document::style_tree::StyleTree;
#[cfg(test)]
use kobo_web_document::SupplyBudget;
use kobo_web_document::{
    parse_basic_style_tree, HistoryState, Limits, MediaContext, SnapshotState,
};

/// Device pixels per CSS pixel for the first profiles (Clara BW: 536 CSS px
/// across a 1072 px panel).
pub const DEFAULT_SCALE: u32 = 2;

/// How far below a screen's nominal foot to look for a cut no text line
/// crosses, in CSS px. Deeper backtracking costs more short screens than
/// the unsplit line is worth.
const CUT_BACKTRACK_CSS: u32 = 64;

/// Share of blocks skipped (of blocks attempted) at which the painted view
/// stops being the honest presentation and the reader takes over.
const FALLBACK_SKIP_PERCENT: usize = 25;

/// The largest single content height accepted, in CSS px. Matches the
/// harness clamp; a taller column is truncated paint, which the census
/// already records.
const MAX_CONTENT_HEIGHT_CSS: u32 = 100_000;

/// Lane B's page font session wrapped as the engine's `FontProvider`.
/// Best-effort by contract: coverage is checked before drawing and a
/// missing glyph draws the session's visible box, never a terminal error.
pub(crate) struct PageFontAdapter {
    session: std::rc::Rc<PageFontSession>,
}

// Reflows overlap while a sheet or image replaces the previous layout.
// Share the live faces, but let them go with the last tab using them.
thread_local! {
            static HAN_FACES: std::cell::RefCell<std::rc::Weak<PageFontSession>> = const {
                std::cell::RefCell::new(std::rc::Weak::new())
            };
    static PAGE_FACES: std::cell::RefCell<std::rc::Weak<PageFontSession>> = const {
        std::cell::RefCell::new(std::rc::Weak::new())
    };
}
thread_local! { static OPTIONAL_FONT:std::cell::RefCell<Option<Vec<u8>>>=const {std::cell::RefCell::new(None)}; }
pub(crate) fn install_optional_font(bytes: Vec<u8>) -> bool {
    let Some(mut test) = PageFontSession::bundled().ok() else {
        return false;
    };
    if !test.add_optional_fallback_bytes(bytes.clone()) {
        return false;
    }
    PAGE_FACES.with(|slot| *slot.borrow_mut() = std::rc::Weak::new());
    HAN_FACES.with(|slot| *slot.borrow_mut() = std::rc::Weak::new());
    OPTIONAL_FONT.with(|slot| *slot.borrow_mut() = Some(bytes));
    true
}
impl PageFontAdapter {
    /// The bundled licensed faces (Atkinson regular and bold). Complex
    /// scripts need a fallback face added on the session first.
    pub(crate) fn bundled() -> Option<Self> {
        Self::for_page(&[])
    }

    pub(crate) fn for_page(bytes: &[u8]) -> Option<Self> {
        let needs_han = std::str::from_utf8(bytes)
            .is_ok_and(|source| source.chars().any(kobo_text::is_han_or_kana));
        let faces = if needs_han { &HAN_FACES } else { &PAGE_FACES };
        if let Some(session) = faces.with(|slot| slot.borrow().upgrade()) {
            return Some(Self { session });
        }
        let mut session = PageFontSession::bundled().ok()?;
        let path = std::env::var_os("KOBO_PAGE_CJK_FONT").map_or_else(
            || std::path::PathBuf::from("/mnt/onboard/.adds/cobalt/data/browser/cjk.ttf"),
            std::path::PathBuf::from,
        );
        if let Some(bytes) = OPTIONAL_FONT.with(|slot| slot.borrow().clone()) {
            session.add_optional_fallback_bytes(bytes);
        } else {
            session.add_optional_fallback_file(&path);
        }
        if needs_han {
            session.add_optional_fallback_bytes(kobo_text::HAN_FONT.to_vec());
        }
        let session = std::rc::Rc::new(session);
        faces.with(|slot| *slot.borrow_mut() = std::rc::Rc::downgrade(&session));
        Some(Self { session })
    }

    fn load_monospace() -> Option<std::rc::Rc<PageFontSession>> {
        PageFontSession::from_bytes(kobo_text::MONO_FONT, kobo_text::MONO_BOLD_FONT)
            .ok()
            .map(std::rc::Rc::new)
    }

    /// One immutable regular/bold pair per app thread. No glyph cache or
    /// document data is retained. Failed construction is not cached.
    pub(crate) fn monospace() -> Option<Self> {
        thread_local! {
            static MONO: std::cell::RefCell<Option<std::rc::Rc<PageFontSession>>> = const { std::cell::RefCell::new(None) };
        }
        #[cfg(debug_assertions)]
        if std::env::var("KOBO_SIM_UNCACHED_MONO").as_deref() == Ok("1") {
            return Self::load_monospace().map(|session| Self { session });
        }
        MONO.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                *slot = Self::load_monospace();
            }
            slot.as_ref().map(|session| Self {
                session: std::rc::Rc::clone(session),
            })
        })
    }

    #[cfg(test)]
    pub(crate) fn monospace_uncached() -> Option<Self> {
        Self::load_monospace().map(|session| Self { session })
    }

    fn bitmap(&self, character: char, size: u32, bold: bool, italic: bool) -> Option<GlyphBitmap> {
        let glyph = self.session.raster(character, size, bold, italic)?;
        Some(GlyphBitmap {
            left: glyph.left,
            top: glyph.top,
            width: glyph.width,
            height: glyph.height,
            coverage: glyph.coverage,
        })
    }
}

impl FontProvider for PageFontAdapter {
    fn retain_page_text(&self) -> bool {
        true
    }

    fn page_advance(&self, character: char, size: u32, bold: bool, italic: bool) -> Option<u32> {
        self.session.advance(character, size, bold, italic)
    }

    fn page_character_metrics(
        &self,
        character: char,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Option<NormalLineMetrics> {
        let (height, baseline) = self
            .session
            .character_line_metrics(character, size, bold, italic)?;
        Some(NormalLineMetrics { height, baseline })
    }

    fn page_shape(
        &self,
        text: &str,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Option<Vec<PageCluster>> {
        Some(
            self.session
                .shape(text, size, bold, italic)?
                .into_iter()
                .map(|cluster| PageCluster {
                    start: cluster.start,
                    end: cluster.end,
                    advance: cluster.glyph.advance,
                    missing: cluster.glyph.missing,
                    bitmap: GlyphBitmap {
                        left: cluster.glyph.left,
                        top: cluster.glyph.top,
                        width: cluster.glyph.width,
                        height: cluster.glyph.height,
                        coverage: cluster.glyph.coverage,
                    },
                })
                .collect(),
        )
    }

    fn page_raster(
        &self,
        character: char,
        size: u32,
        bold: bool,
        italic: bool,
    ) -> Option<GlyphBitmap> {
        self.bitmap(character, size, bold, italic)
    }

    fn has_glyph(&self, character: char, bold: bool) -> Option<bool> {
        Some(self.session.has_glyph(character, bold, false))
    }

    fn normal_line_metrics(&self, size: u32, bold: bool) -> Option<NormalLineMetrics> {
        let (height, baseline) = self.session.line_metrics(size, bold, false)?;
        Some(NormalLineMetrics { height, baseline })
    }

    fn advance(&self, character: char, size: u32, bold: bool) -> Option<u32> {
        self.session.advance(character, size, bold, false)
    }

    fn line_height(&self, size: u32, bold: bool) -> Option<u32> {
        self.session.line_metrics(size, bold, false).map(|(h, _)| h)
    }

    fn baseline_offset(&self, size: u32, bold: bool) -> Option<i32> {
        self.session.line_metrics(size, bold, false).map(|(_, b)| b)
    }

    fn raster(&self, character: char, size: u32, bold: bool) -> Option<GlyphBitmap> {
        self.bitmap(character, size, bold, false)
    }
}

/// A painted page, laid out once and rastered per screen.
pub(crate) struct PageView {
    // Two four-bit panel pixels per byte, accepted from the paired helper only.
    capture: Option<Vec<u8>>,
    pub(crate) faces: Option<[PageFontAdapter; 2]>,
    commands: Vec<Command>,
    stats: PartialStats,
    images: std::collections::BTreeMap<usize, (Rgb, Option<kobo_image::Picture>)>,
    /// Decoded CSS background bitmaps by style node. Empty means every
    /// `Command::BgImage` paints nothing.
    pub(crate) bg_bitmaps: std::collections::BTreeMap<usize, kobo_web_document::bg_image::Bitmap>,
    /// Link targets in first-paint order; `TapMap` actions index this.
    links: Vec<String>,
    /// Tap targets resolved at paint time: `(rect, link index)`.
    targets: Vec<(Rect, usize)>,
    /// Whole painted column, CSS px.
    content_height: u32,
    css_width: u32,
    scale: u32,
    /// Screen height in CSS px (panel height / scale, less chrome).
    page_height_css: u32,
    /// Page start offsets in the painted column; page `i` spans
    /// `cuts[i]..cuts.get(i+1).unwrap_or(content_height)`.
    cuts: Vec<u32>,
}

// Each Page view render has a fresh, empty CSS history. Navigation history
// stays in the app and is never exposed to selectors or image discovery.
fn page_snapshot() -> SnapshotState {
    SnapshotState {
        history: Some(HistoryState::FreshNoHistory),
        ..SnapshotState::default()
    }
}

impl PageView {
    pub(crate) fn captured(
        width: u32,
        height: u32,
        count: u32,
        pixels: Vec<u8>,
        links: Vec<String>,
        targets: Vec<(Rect, usize)>,
    ) -> Self {
        Self {
            capture: Some(pixels),
            faces: None,
            commands: Vec::new(),
            stats: PartialStats::default(),
            images: std::collections::BTreeMap::new(),
            bg_bitmaps: std::collections::BTreeMap::new(),
            links,
            targets,
            content_height: count * height,
            css_width: width,
            scale: 1,
            page_height_css: height,
            cuts: (0..count).map(|i| i * height).collect(),
        }
    }

    pub(crate) fn is_capture(&self) -> bool {
        self.capture.is_some()
    }

    /// Paints `bytes` (already fetched; linked sheets the caller already
    /// holds are passed in) at `css_width` and cuts the column into
    /// screens of `page_height_css`.
    pub(crate) fn paint<F: FontProvider>(
        bytes: &[u8],
        css_width: u32,
        page_height_css: u32,
        scale: u32,
        serif: &F,
        sans: &F,
        mono: &F,
    ) -> Result<Self, &'static str> {
        Self::paint_with_sheets(
            bytes,
            &[],
            css_width,
            page_height_css,
            scale,
            serif,
            sans,
            mono,
        )
    }

    /// Like [`Self::paint`], with the page's external stylesheets. `sheets` must be exactly the bodies of
    /// `page_mode::sheet_census(..).links`, in that order (the host supply contract); a count mismatch makes the
    /// engine refuse the style tree, so pass `&[]` only for a page without external sheets.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_with_sheets<F: FontProvider>(
        bytes: &[u8],
        sheets: &[Vec<u8>],
        css_width: u32,
        page_height_css: u32,
        scale: u32,
        serif: &F,
        sans: &F,
        mono: &F,
    ) -> Result<Self, &'static str> {
        Self::paint_with_resources(
            bytes,
            sheets,
            &crate::page_images::External::new(),
            css_width,
            page_height_css,
            scale,
            serif,
            sans,
            mono,
        )
    }

    /// External `img` sources of the document, in document order, first occurrence only, as `(authored src, address)`
    /// pairs: the exact inventory [`Self::paint_with_resources`] can use. `display:none` images are excluded (the
    /// same sheets drive both), only `https` addresses without credentials are kept, and at most `limit` are returned.
    pub(crate) fn external_image_sources(
        bytes: &[u8],
        sheets: &[Vec<u8>],
        css_width: u32,
        base: &kobo_web_document::Url,
        limit: usize,
    ) -> Vec<(String, kobo_web_document::Url)> {
        let ((bytes, _), _, _) = normalize_for_basic_full(bytes, css_width);
        let limits = Limits {
            max_input_bytes: 8 * 1024 * 1024,
            ..Limits::DEFAULT
        };
        let Some(media) = MediaContext::new(css_width) else {
            return Vec::new();
        };
        let media = media.with_light_scheme();
        let sheets: Vec<Vec<u8>> = sheets
            .iter()
            .map(|sheet| {
                kobo_web_document::basic_page::prefilter_linked_sheet_for_basic(
                    &bytes, sheet, css_width,
                )
                .0
            })
            .collect();
        let tree = parse_basic_style_tree(
            &bytes,
            &sheets,
            &limits,
            Some(media),
            crate::page_mode::SHEET_BUDGET,
            Some(&page_snapshot()),
        );
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        // StyleTree parents precede their children. Keep inherited display:none
        // state so hidden subtrees never use the image fetch budget.
        let mut hidden = Vec::with_capacity(tree.nodes.len());
        for node in &tree.nodes {
            if out.len() >= limit {
                break;
            }
            let is_hidden = node.style.display == kobo_web_document::computed_style::Display::None
                || node
                    .parent
                    .and_then(|parent| hidden.get(parent))
                    .copied()
                    .unwrap_or(false);
            hidden.push(is_hidden);
            if is_hidden {
                continue;
            }
            let Some(facts) = &node.image else {
                continue;
            };
            let Some(src) = facts.src_external.as_ref() else {
                continue;
            };
            if !seen.insert(src.clone()) {
                continue;
            }
            if let Ok(url) = base.join(src) {
                if url.scheme() == kobo_web_document::Scheme::Https && !url.host().contains('@') {
                    // Keep the authored key for layout. A full-resolution logo
                    // can otherwise exhaust the decoded-pixel budget before
                    // the first article illustration arrives.
                    let slot = match node.style.width {
                        kobo_web_document::computed_style::Length::Px(w) if w > 0 => {
                            w.min(css_width)
                        }
                        _ => css_width,
                    };
                    let selected = facts
                        .srcset
                        .as_deref()
                        .and_then(|list| base.responsive_image(&url, list, slot))
                        .map_or(url, |(_, candidate)| candidate);
                    out.push((src.clone(), selected.without_fragment()));
                }
            }
        }
        for src in kobo_web_document::bg_requests::sources(&tree) {
            if out.len() >= limit {
                break;
            }
            if src.starts_with("data:") || !seen.insert(src.to_string()) {
                continue;
            }
            if let Ok(url) = base.join(src) {
                if url.scheme() == kobo_web_document::Scheme::Https && !url.host().contains('@') {
                    out.push((src.to_string(), url.without_fragment()));
                }
            }
        }
        out
    }

    /// Like [`Self::paint_with_sheets`], with fetched external image bodies keyed by authored `src`.
    #[expect(
        clippy::too_many_arguments,
        reason = "the three typefaces and viewport are independent resources"
    )]
    pub(crate) fn paint_with_resources<F: FontProvider>(
        bytes: &[u8],
        sheets: &[Vec<u8>],
        external: &crate::page_images::External,
        css_width: u32,
        page_height_css: u32,
        scale: u32,
        serif: &F,
        sans: &F,
        mono: &F,
    ) -> Result<Self, &'static str> {
        if css_width == 0 || page_height_css == 0 || scale == 0 {
            return Err("viewport");
        }
        let ((bytes, _prefilter), _rows, _chrome) = normalize_for_basic_full(bytes, css_width);
        let budget = crate::page_mode::SHEET_BUDGET;
        let limits = Limits {
            max_input_bytes: 8 * 1024 * 1024,
            ..Limits::DEFAULT
        };
        let media = MediaContext::new(css_width)
            .ok_or("viewport")?
            .with_height(page_height_css)
            .with_light_scheme();
        let sheets: Vec<Vec<u8>> = sheets
            .iter()
            .map(|sheet| {
                kobo_web_document::basic_page::prefilter_linked_sheet_for_basic(
                    &bytes, sheet, css_width,
                )
                .0
            })
            .collect();
        let mut tree = parse_basic_style_tree(
            &bytes,
            &sheets,
            &limits,
            Some(media),
            budget,
            Some(&page_snapshot()),
        );
        let icons = crate::page_images::size_external(&mut tree, external);
        // Incomplete intake cannot become a publishable page. In particular,
        // do not lay out a long unstyled column while its CSS is still pending.
        if tree
            .diagnostics
            .count(kobo_web_document::style_diagnostics::RefusalReason::MissingStylesheet)
            > 0
        {
            return Err("pending stylesheet");
        }
        let mut boxes = BoxTree::from_style(&tree);
        crate::page_images::fit_placeholders(&mut boxes, css_width, page_height_css);

        // Only a change to intrinsic image geometry needs another layout.
        let paint = |tree: &BoxTree| {
            paint_basic_column_families(tree, css_width, MAX_CONTENT_HEIGHT_CSS, serif, sans, mono)
        };
        // A hidden document element suppresses the entire box tree,
        // including its background. Keep the Reader fallback for empty
        // screens, but do not report a malformed tree or expose its text.
        let hidden_root = !tree.truncated
            && boxes.roots.is_empty()
            && tree.nodes.first().is_some_and(|root| {
                root.parent.is_none()
                    && root.tag == "html"
                    && root.style.display == kobo_web_document::computed_style::Display::None
            });
        let (mut commands, mut stats, mut measured) = if hidden_root {
            (
                Vec::new(),
                PartialStats::default(),
                i64::from(page_height_css),
            )
        } else {
            paint(&boxes)?
        };
        let mut image_stats = PartialStats::default();
        let images = crate::page_images::prepare(&boxes, &mut image_stats, external, &icons);
        drop(icons);
        if crate::page_images::fit_geometry(&mut boxes, &commands, &images) {
            // Release the first column's glyph masks before laying it out again.
            drop(commands);
            (commands, stats, measured) = paint(&boxes)?;
        }
        extend_canvas(&boxes, &mut commands, css_width, page_height_css);
        let measured = u32::try_from(measured)
            .unwrap_or(MAX_CONTENT_HEIGHT_CSS)
            .min(MAX_CONTENT_HEIGHT_CSS);
        for (key, count) in image_stats.skips {
            *stats.skips.entry(key).or_default() += count;
        }
        for (key, count) in image_stats.approximations {
            *stats.approximations.entry(key).or_default() += count;
        }
        let content_height = painted_height(&commands, measured);
        let cuts = paginate(&commands, content_height, page_height_css);
        let bg_bitmaps = crate::page_images::bg_bitmaps(&tree, &commands, external, &mut stats);
        let (links, targets) = link_targets(&tree, &mut commands);
        Ok(Self {
            capture: None,
            faces: None,
            commands,
            stats,
            images,
            bg_bitmaps,
            links,
            targets,
            content_height,
            css_width,
            scale,
            page_height_css,
            cuts,
        })
    }

    /// The painter's census, for the fallback decision and for reporting.
    pub(crate) const fn stats(&self) -> &PartialStats {
        &self.stats
    }

    pub(crate) fn pages(&self) -> usize {
        self.cuts.len()
    }

    /// Screen dimensions in device pixels: `(width, height)`.
    pub(crate) fn screen_device_px(&self) -> (u32, u32) {
        (
            self.css_width * self.scale,
            self.page_height_css * self.scale,
        )
    }

    /// End an address-editing preview between text lines without reflowing it.
    pub(crate) fn preview_height(&self, page: usize, room: u32) -> u32 {
        let top = self.cuts.get(page).copied().unwrap_or(0);
        let nominal = top.saturating_add(room / self.scale.max(1));
        let mut cut = nominal;
        while cut > top && nominal - cut < CUT_BACKTRACK_CSS {
            let crosses = self.commands.iter().any(|command| match command {
                Command::GlyphRun { layout, .. } => {
                    i64::from(layout.y) < i64::from(cut)
                        && i64::from(layout.y) + i64::from(layout.height) > i64::from(cut)
                }
                _ => false,
            });
            if !crosses {
                return (cut - top).saturating_mul(self.scale).max(1);
            }
            cut -= 1;
        }
        room.max(1)
    }

    /// Whether the reader is the honest presentation for this page: the
    /// intake itself was cut short, or too much of the page never painted.
    pub(crate) fn falls_back_to_reader(&self) -> bool {
        falls_back(&self.stats)
            || text_needs_reflow(
                &self.commands,
                self.css_width,
                self.page_height_css.saturating_mul(3),
            )
            || (self.images.values().all(|(_, picture)| picture.is_none())
                && self.bg_bitmaps.is_empty()
                && !self.commands.iter().any(|cmd| {
                    // A CSS illustration can consist solely of painted boxes.
                    // Ignore the canvas itself, blank backgrounds and offscreen ink.
                    let bounds = match cmd {
                        Command::GlyphRun { bounds, .. } if bounds.height >= 6 => bounds,
                        Command::Fill { rect, color, .. }
                            if *color != Rgb(255, 255, 255)
                                && rect.width >= 2
                                && rect.height >= 2
                                && !(rect.x <= 0
                                    && rect.y <= 0
                                    && rect.width >= self.css_width
                                    && rect.height >= self.page_height_css) =>
                        {
                            rect
                        }
                        _ => return false,
                    };
                    i64::from(bounds.x) < i64::from(self.css_width)
                        && i64::from(bounds.y) < i64::from(self.page_height_css)
                        && i64::from(bounds.x) + i64::from(bounds.width) > 0
                        && i64::from(bounds.y) + i64::from(bounds.height) > 0
                }))
    }

    /// Rasters one screen as greyscale, one byte per device pixel, white
    /// where nothing painted. `page` is clamped to the last screen.
    pub(crate) fn raster_page_grey(&self, page: usize) -> Vec<u8> {
        let rgb = self.raster_page_rgb(page);
        rgb.chunks_exact(3)
            .map(|px| luma(px[0], px[1], px[2]))
            .collect()
    }

    /// Rasters one screen as RGB, three bytes per device pixel.
    pub(crate) fn raster_page_rgb(&self, page: usize) -> Vec<u8> {
        self.raster_window_rgb(self.page_top(page), self.page_bottom(page))
    }
    pub(crate) fn page_top(&self, page: usize) -> u32 {
        self.cuts
            .get(page.min(self.pages().saturating_sub(1)))
            .copied()
            .unwrap_or(0)
    }
    pub(crate) fn page_bottom(&self, page: usize) -> u32 {
        self.cuts
            .get(page + 1)
            .copied()
            .unwrap_or(self.content_height)
    }
    pub(crate) fn viewport_height(&self) -> u32 {
        self.page_height_css
    }
    pub(crate) fn max_scroll(&self) -> u32 {
        self.content_height.saturating_sub(self.page_height_css)
    }
    /// UTF-8 source byte at the first visible painted text fragment.
    pub(crate) fn reading_anchor(&self, top: u32) -> Option<(usize, usize, u32)> {
        for c in &self.commands {
            if let Command::GlyphRun { layout, source, .. } = c {
                let (Some(node), Some((start, _))) = (source.node, source.text_range) else {
                    continue;
                };
                if i64::from(layout.y) + i64::from(layout.height) > i64::from(top) {
                    let clipped =
                        u32::try_from(i64::from(top).saturating_sub(i64::from(layout.y)).max(0))
                            .unwrap_or(u32::MAX);
                    return Some((
                        node,
                        start,
                        clipped.saturating_mul(1000) / layout.height.max(1),
                    ));
                }
            }
        }
        None
    }
    pub(crate) fn anchor_top(&self, anchor: (usize, usize, u32)) -> Option<u32> {
        self.commands.iter().find_map(|c| {
            let Command::GlyphRun { layout, source, .. } = c else {
                return None;
            };
            let (start, end) = source.text_range?;
            if source.node != Some(anchor.0) || anchor.1 < start || anchor.1 >= end {
                return None;
            }
            Some(
                u32::try_from(
                    (i64::from(layout.y) + i64::from(layout.height) * i64::from(anchor.2) / 1000)
                        .max(0),
                )
                .unwrap_or(u32::MAX),
            )
        })
    }

    pub(crate) fn page_at(&self, top: u32) -> usize {
        self.cuts
            .partition_point(|cut| *cut <= top)
            .saturating_sub(1)
    }
    pub(crate) fn raster_window_rgb(&self, top: u32, bottom: u32) -> Vec<u8> {
        self.raster_at(top, bottom, self.screen_device_px())
    }

    pub(crate) fn raster_at(&self, top: u32, bottom: u32, panel: (u32, u32)) -> Vec<u8> {
        self.raster_content(top, bottom, panel, panel.0)
    }

    /// Keep the full picture stride while mapping the page into its usable
    /// width. The unpainted edge leaves room for browser controls.
    #[expect(
        clippy::too_many_lines,
        reason = "all display commands share one clip stack"
    )]
    pub(crate) fn raster_content(
        &self,
        top: u32,
        bottom: u32,
        panel: (u32, u32),
        content_width: u32,
    ) -> Vec<u8> {
        let (width, height) = panel;
        if let Some(packed) = &self.capture {
            let mut rgb = vec![255; width as usize * height as usize * 3];
            if panel == self.screen_device_px() {
                let offset = top as usize * width as usize / 2;
                for (pair, &ink) in rgb
                    .chunks_exact_mut(6)
                    .zip(packed.get(offset..).unwrap_or_default())
                {
                    pair[..3].fill((ink >> 4) * 17);
                    pair[3..].fill((ink & 15) * 17);
                }
            }
            return rgb;
        }
        let grid = Grid {
            panel: (content_width.min(width), height),
            css: (self.css_width, self.page_height_css),
        };
        let mut buffer = vec![255u8; width as usize * height as usize * 3];
        let mut clips: Vec<Rect> = vec![Rect {
            x: 0,
            y: 0,
            width: self.css_width,
            height: bottom.saturating_sub(top),
        }];
        for command in &self.commands {
            match command {
                Command::Fill {
                    rect,
                    color,
                    source,
                } => {
                    let image_rect = *rect;
                    let Some(rect) = shift(rect, top, bottom) else {
                        continue;
                    };
                    if let Some((marker, image)) =
                        source.node.and_then(|node| self.images.get(&node))
                    {
                        if color == marker {
                            fill_rect(
                                &mut buffer,
                                width,
                                height,
                                &rect,
                                grid,
                                Rgb(255, 255, 255),
                                &clips,
                            );
                            if let Some(image) = image {
                                paint_image(
                                    &mut buffer,
                                    width,
                                    height,
                                    &image_rect,
                                    top,
                                    grid,
                                    image,
                                    &clips,
                                );
                            }
                            continue;
                        }
                        // Alt-text decoration shares the image source too.
                        if image.is_some() {
                            continue;
                        }
                    }
                    fill_rect(&mut buffer, width, height, &rect, grid, *color, &clips);
                }
                Command::GlyphRun {
                    bounds,
                    coverage,
                    text,
                    color,
                    source,
                    ..
                } => {
                    // The image node's text is its alt fallback. Keep it for
                    // refusals, but do not draw it over a decoded picture.
                    if source
                        .node
                        .and_then(|node| self.images.get(&node))
                        .is_some_and(|(_, image)| image.is_some())
                    {
                        continue;
                    }
                    let Some(bounds) = shift(bounds, top, bottom) else {
                        continue;
                    };
                    if let (Some(faces), Some(run)) = (&self.faces, text) {
                        let face = &faces[usize::from(run.monospace)];
                        if paint_device_text(
                            &mut buffer,
                            width,
                            height,
                            &bounds,
                            run,
                            grid,
                            *color,
                            &clips,
                            face,
                        ) {
                            continue;
                        }
                    }
                    paint_glyphs(
                        &mut buffer,
                        width,
                        height,
                        &bounds,
                        coverage,
                        grid,
                        *color,
                        &clips,
                    );
                }
                Command::BgImage { area, spec, source } => {
                    let Some(bitmap) = source.node.and_then(|node| self.bg_bitmaps.get(&node))
                    else {
                        continue;
                    };
                    let Some(shifted) = shift(area, top, bottom) else {
                        continue;
                    };
                    if let Some(clip) = clip_bounds(&clips, grid, width, height) {
                        kobo_web_document::bg_image::composite_mapped(
                            &mut buffer,
                            width,
                            3,
                            clip,
                            |n| grid.x(n),
                            |n| grid.y(n),
                            (
                                i64::from(shifted.x),
                                i64::from(shifted.y),
                                shifted.width,
                                shifted.height,
                            ),
                            spec,
                            bitmap,
                        );
                    }
                }
                Command::PushClip(rect) => {
                    clips.push(shift(rect, top, bottom).unwrap_or(Rect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    }));
                }
                Command::PopClip => {
                    if clips.len() > 1 {
                        clips.pop();
                    }
                }
            }
        }
        buffer
    }

    /// A tap map over the painted column: every command carrying a source
    /// action contributes its rect. Resolution expands each target to a
    /// minimum tap size and refuses ambiguous clusters. The app uses the
    /// scoped Links list for ambiguous targets.
    pub(crate) fn tap_map(&self) -> TapMap {
        TapMap {
            targets: self.targets.clone(),
        }
    }

    /// Visible link regions in source pixels of the uploaded picture. Clip
    /// before scaling, matching the raster crop and keyboard preview exactly.
    pub(crate) fn picture_links(
        &self,
        page: usize,
        width: u32,
        height: u32,
        full_height: u32,
    ) -> Vec<(kobo_sdk::PictureLink, usize)> {
        self.window_links(
            self.page_top(page),
            self.page_bottom(page),
            width,
            height,
            full_height,
        )
    }
    pub(crate) fn window_links(
        &self,
        top: u32,
        bottom: u32,
        width: u32,
        height: u32,
        full_height: u32,
    ) -> Vec<(kobo_sdk::PictureLink, usize)> {
        let (sw, sh) = self.screen_device_px();
        let sx = |n: i64| {
            u32::try_from(
                u64::try_from(n.max(0))
                    .unwrap_or(u64::MAX)
                    .saturating_mul(u64::from(self.scale))
                    .saturating_mul(u64::from(width))
                    / u64::from(sw.max(1)),
            )
            .unwrap_or(u32::MAX)
        };
        let sy = |n: i64| {
            u32::try_from(
                u64::try_from(n.max(0))
                    .unwrap_or(u64::MAX)
                    .saturating_mul(u64::from(self.scale))
                    .saturating_mul(u64::from(full_height))
                    / u64::from(sh.max(1)),
            )
            .unwrap_or(u32::MAX)
        };
        self.targets
            .iter()
            .filter_map(|(r, index)| {
                let x0 = sx(i64::from(r.x).max(0)).min(width);
                let x1 = sx((i64::from(r.x) + i64::from(r.width)).min(i64::from(self.css_width)))
                    .min(width);
                let y0 = sy(i64::from(r.y).max(i64::from(top)) - i64::from(top)).min(height);
                let y1 = sy(
                    (i64::from(r.y) + i64::from(r.height)).min(i64::from(bottom)) - i64::from(top),
                )
                .min(height);
                (x1 > x0 && y1 > y0).then_some((
                    kobo_sdk::PictureLink {
                        action: kobo_sdk::ActionId(0),
                        x: x0,
                        y: y0,
                        width: x1.saturating_sub(x0),
                        height: y1.saturating_sub(y0),
                    },
                    *index,
                ))
            })
            .take(kobo_sdk::MAX_PICTURE_LINKS)
            .collect()
    }

    /// Link actions with visible geometry on this screen, in paint order.
    pub(crate) fn screen_links(&self, page: usize) -> Vec<usize> {
        self.window_screen_links(self.page_top(page), self.page_bottom(page))
    }
    pub(crate) fn window_screen_links(&self, top: u32, bottom: u32) -> Vec<usize> {
        let mut links = Vec::new();
        for (rect, action) in &self.targets {
            if i64::from(rect.y) < i64::from(bottom)
                && i64::from(rect.y) + i64::from(rect.height) > i64::from(top)
                && !links.contains(action)
            {
                links.push(*action);
            }
        }
        links
    }

    /// The page's link targets in first-paint order, for the Links list.
    pub(crate) fn links(&self) -> &[String] {
        &self.links
    }
}

/// Resolves every command's source node to the nearest ancestor `a` href,
/// interning targets in first-paint order. The walk is depth-bounded: the
/// tree comes from an untrusted document.
fn link_targets(tree: &StyleTree, commands: &mut [Command]) -> (Vec<String>, Vec<(Rect, usize)>) {
    let mut links: Vec<String> = Vec::new();
    let mut targets: Vec<(Rect, usize)> = Vec::new();
    for command in commands {
        let (rect, source) = match command {
            Command::Fill { rect, source, .. } => (rect, source),
            Command::GlyphRun { layout, source, .. } => (layout, source),
            Command::BgImage { .. } | Command::PushClip(_) | Command::PopClip => continue,
        };
        let Some(node) = source.node else {
            continue;
        };
        let mut at = Some(node);
        let mut depth = 0;
        let href = loop {
            let Some(i) = at else { break None };
            let Some(styled) = tree.nodes.get(i) else {
                break None;
            };
            if let Some(href) = &styled.href {
                break Some(href.clone());
            }
            depth += 1;
            if depth >= 64 {
                break None;
            }
            at = styled.parent;
        };
        if let Some(href) = href {
            let action = links
                .iter()
                .position(|known| known == &href)
                .unwrap_or_else(|| {
                    links.push(href);
                    links.len() - 1
                });
            source.action = Some(action);
            targets.push((*rect, action));
        }
    }
    (links, targets)
}

fn clips_multiple_lines(commands: &[Command], width: u32, height: u32) -> bool {
    // Page can scroll vertically, but it cannot pan a desktop layout.
    // Count partial lines on distinct rows. Fully offscreen menus and a
    // single overflowing URL are not evidence that the article is clipped.
    let mut clipped = std::collections::BTreeSet::new();
    for command in commands.iter().take(2048) {
        let Command::GlyphRun { bounds, .. } = command else {
            continue;
        };
        let x = i64::from(bounds.x);
        let y = i64::from(bounds.y);
        let end = x + i64::from(bounds.width);
        let span = end.min(i64::from(width)) - x.max(0);
        if bounds.height >= 6
            && bounds.width >= 24
            && y >= 0
            && y < i64::from(height)
            && span > 0
            && span * 4 < i64::from(bounds.width) * 3
        {
            clipped.insert(y);
            if clipped.len() >= 4 {
                return true;
            }
        }
    }
    false
}

fn text_needs_reflow(commands: &[Command], width: u32, height: u32) -> bool {
    if clips_multiple_lines(commands, width, height) {
        return true;
    }
    let visible = commands.iter().filter_map(|command| {
        let Command::GlyphRun {
            bounds,
            source,
            coverage,
            ..
        } = command
        else {
            return None;
        };
        let x = i64::from(bounds.x);
        let y = i64::from(bounds.y);
        let right = (x + i64::from(bounds.width)).min(i64::from(width));
        let bottom = (y + i64::from(bounds.height)).min(i64::from(height));
        let (left, top) = (x.max(0), y.max(0));
        (right - left >= 8 && bottom - top >= 6).then_some((
            left,
            top,
            right,
            bottom,
            source.node,
            bounds,
            coverage.as_slice(),
        ))
    });
    let mut seen = Vec::new();
    // Over-constrained columns can break a heading into a vertical stack
    // of one- and two-letter lines. Let Reader reflow these instead.
    let mut narrow = std::collections::BTreeMap::new();
    let mut columns = std::collections::BTreeMap::new();
    // The first screen can be a masthead. Check the opening article too,
    // with a fixed limit on both comparisons and glyph-mask reads.
    let mut budget = 128 * 1024usize;
    for (x, y, right, bottom, node, bounds, mask) in visible.take(256) {
        // A desktop sidebar can leave an entire paragraph with a few
        // characters per line. Group by source so separate labels, list
        // items and neighbouring table cells do not look like one paragraph.
        if let Some(node) = node {
            let (left, end, lines) = columns
                .entry(node)
                .or_insert_with(|| (x, right, std::collections::BTreeSet::new()));
            *left = (*left).min(x);
            *end = (*end).max(right);
            lines.insert(y);
        }
        if bottom - y >= 17 && right - x <= 3 * (bottom - y) && width >= 320 {
            let lines = narrow
                .entry(x)
                .or_insert_with(std::collections::BTreeSet::new);
            lines.insert(y);
            if lines.len() >= 6 {
                return true;
            }
        }
        for &(l, t, r, b, previous, pixels) in &seen {
            let shared_width = right.min(r) - x.max(l);
            let shared_height = bottom.min(b) - y.max(t);
            if 2 * shared_width >= (right - x).min(r - l)
                && 2 * shared_height >= (bottom - y).min(b - t)
            {
                // Reordered text can wrap around another run on the same
                // line. Its bounding box includes whitespace between spans.
                let ink = |rect: &Rect, data: &[u8], px: i64, py: i64| {
                    let index =
                        (py - i64::from(rect.y)) * i64::from(rect.width) + px - i64::from(rect.x);
                    usize::try_from(index)
                        .ok()
                        .and_then(|i| data.get(i))
                        .is_none_or(|&v| v > 32)
                };
                let mut common = 0;
                for py in y.max(t)..bottom.min(b) {
                    for px in x.max(l)..right.min(r) {
                        if budget == 0 {
                            return true;
                        }
                        budget -= 1;
                        if ink(bounds, mask, px, py) && ink(previous, pixels, px, py) {
                            common += 1;
                            if common >= 3 {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        seen.push((x, y, right, bottom, bounds, mask));
    }
    width >= 320
        && columns.values().any(|(left, right, lines)| {
            lines.len() >= 5 && (right - left) * 5 < i64::from(width) * 2
        })
}

/// The fallback decision on a census alone, so the app can ask before it
/// keeps a painted view around.
pub(crate) fn falls_back(stats: &PartialStats) -> bool {
    if stats.intake_truncated || stats.output_truncated {
        return true;
    }
    let skipped: usize = stats.skips.values().sum();
    let attempted = skipped + stats.blocks_painted;
    attempted > 0 && skipped * 100 >= FALLBACK_SKIP_PERCENT * attempted
}

fn extend_canvas(boxes: &BoxTree, commands: &mut [Command], css_width: u32, page_height_css: u32) {
    // The column painter only knows the document height. A propagated
    // canvas background also covers the rest of a short first screen.
    if let (Some(&root), Some(Command::Fill { rect, source, .. })) =
        (boxes.roots.first(), commands.first_mut())
    {
        let node = &boxes.boxes[root];
        let canvas = boxes.canvas_background();
        if canvas.is_some()
            && source.node == node.source
            && rect.x == 0
            && rect.y == 0
            && rect.width == css_width
        {
            rect.height = rect.height.max(page_height_css);
        }
    }
}

// Bottom margins and empty table rows can spill onto a screen of their
// own. Preserve the position of every painted line, image and link.
fn painted_height(commands: &[Command], measured: u32) -> u32 {
    commands
        .iter()
        .filter_map(|command| {
            let rect = match command {
                Command::GlyphRun { bounds, .. } => bounds,
                Command::BgImage { area, .. } => area,
                Command::Fill {
                    color: Rgb(255, 255, 255),
                    source,
                    ..
                } if source.action.is_none() => return None,
                Command::Fill { rect, .. } => rect,
                Command::PushClip(_) | Command::PopClip => return None,
            };
            u32::try_from(
                (i64::from(rect.y) + i64::from(rect.height))
                    .clamp(1, i64::from(MAX_CONTENT_HEIGHT_CSS)),
            )
            .ok()
        })
        .max()
        .unwrap_or(measured)
}

/// Page start offsets: cut at the nominal screen foot, or just above it
/// where no painted rect crosses. When every candidate in the backtrack
/// window is crossed, the cut lands on the nominal foot and whatever
/// crosses it is split.
fn paginate(commands: &[Command], content_height: u32, page_height: u32) -> Vec<u32> {
    let mut ink: Vec<(i64, i64)> = Vec::new();
    let has_text = commands
        .iter()
        .any(|command| matches!(command, Command::GlyphRun { .. }));
    for command in commands {
        let rect = match command {
            Command::GlyphRun { layout, .. } => Some(layout),
            Command::Fill { rect, .. } if !has_text => Some(rect),
            Command::Fill { .. }
            | Command::BgImage { .. }
            | Command::PushClip(_)
            | Command::PopClip => None,
        };
        if let Some(rect) = rect {
            ink.push((
                i64::from(rect.y),
                i64::from(rect.y) + i64::from(rect.height),
            ));
        }
    }
    let mut cuts = vec![0];
    let mut foot = u64::from(page_height);
    while foot < u64::from(content_height) {
        let target = i64::try_from(foot).unwrap_or(i64::MAX);
        let floor = target - i64::from(CUT_BACKTRACK_CSS);
        let mut cut = target;
        while cut > floor && crosses(&ink, cut) {
            cut -= 1;
        }
        if crosses(&ink, cut) {
            // The whole backtrack window is crossed (a rect taller than a
            // screen): hard-cut on the nominal foot.
            cut = target;
        }
        let previous = i64::from(*cuts.last().unwrap_or(&0));
        cuts.push(u32::try_from(cut.max(previous + 1)).unwrap_or(content_height));
        foot = u64::from(*cuts.last().unwrap_or(&0)) + u64::from(page_height);
    }
    cuts
}

fn crosses(ink: &[(i64, i64)], y: i64) -> bool {
    ink.iter().any(|&(top, bottom)| top < y && y < bottom)
}

/// Translates a CSS-px rect into screen coordinates for the page spanning
/// `top..bottom`, dropping what the page does not show.
fn shift(rect: &Rect, top: u32, bottom: u32) -> Option<Rect> {
    let y = i64::from(rect.y) - i64::from(top);
    if y + i64::from(rect.height) <= 0 || y >= i64::from(bottom) - i64::from(top) {
        return None;
    }
    Some(Rect {
        x: rect.x,
        y: i32::try_from(y).ok()?,
        width: rect.width,
        height: rect.height,
    })
}

fn luma(r: u8, g: u8, b: u8) -> u8 {
    // ITU-R 601 luma, the weights the reader's picture path already uses.
    u8::try_from((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29 + 128) >> 8)
        .unwrap_or(u8::MAX)
}

fn blend(pixel: &mut [u8], color: Rgb, coverage: u8) {
    if coverage == 0 {
        return;
    }
    if coverage == 255 {
        pixel[0] = color.0;
        pixel[1] = color.1;
        pixel[2] = color.2;
        return;
    }
    let a = u32::from(coverage);
    let inv = 255 - a;
    for (channel, ink) in pixel.iter_mut().zip([color.0, color.1, color.2]) {
        *channel = u8::try_from((u32::from(*channel) * inv + u32::from(ink) * a + 127) / 255)
            .unwrap_or(u8::MAX);
    }
}

/// Map CSS edges to the final picture, including fractional zoom and
/// the remainder when the viewport is not a whole number of CSS pixels.
#[derive(Clone, Copy)]
struct Grid {
    panel: (u32, u32),
    css: (u32, u32),
}

impl Grid {
    fn x(self, n: i64) -> i64 {
        n.saturating_mul(i64::from(self.panel.0))
            .div_euclid(i64::from(self.css.0))
    }
    fn y(self, n: i64) -> i64 {
        n.saturating_mul(i64::from(self.panel.1))
            .div_euclid(i64::from(self.css.1))
    }
}

/// The clip stack intersected with the screen, in device px.
fn clip_bounds(
    clips: &[Rect],
    grid: Grid,
    width: u32,
    height: u32,
) -> Option<(i64, i64, i64, i64)> {
    let mut bounds = (0i64, 0i64, i64::from(width), i64::from(height));
    for clip in clips {
        let (x0, y0) = (grid.x(i64::from(clip.x)), grid.y(i64::from(clip.y)));
        let (x1, y1) = (
            grid.x(i64::from(clip.x) + i64::from(clip.width)),
            grid.y(i64::from(clip.y) + i64::from(clip.height)),
        );
        bounds.0 = bounds.0.max(x0);
        bounds.1 = bounds.1.max(y0);
        bounds.2 = bounds.2.min(x1);
        bounds.3 = bounds.3.min(y1);
    }
    (bounds.0 < bounds.2 && bounds.1 < bounds.3).then_some(bounds)
}

fn fill_rect(
    buffer: &mut [u8],
    width: u32,
    height: u32,
    rect: &Rect,
    grid: Grid,
    color: Rgb,
    clips: &[Rect],
) {
    let Some((clip_left, clip_top, clip_right, clip_bottom)) =
        clip_bounds(clips, grid, width, height)
    else {
        return;
    };
    let x0 = grid.x(i64::from(rect.x)).max(clip_left);
    let y0 = grid.y(i64::from(rect.y)).max(clip_top);
    let x1 = grid
        .x(i64::from(rect.x) + i64::from(rect.width))
        .min(clip_right);
    let y1 = grid
        .y(i64::from(rect.y) + i64::from(rect.height))
        .min(clip_bottom);
    // clip_bounds keeps these within the screen, so the conversions hold on
    // 32-bit targets too.
    let (x0, x1) = (
        usize::try_from(x0).unwrap_or(0),
        usize::try_from(x1).unwrap_or(0),
    );
    let (y0, y1) = (
        usize::try_from(y0).unwrap_or(0),
        usize::try_from(y1).unwrap_or(0),
    );
    let stride = width as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let at = (y * stride + x) * 3;
            buffer[at] = color.0;
            buffer[at + 1] = color.1;
            buffer[at + 2] = color.2;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_image(
    buffer: &mut [u8],
    width: u32,
    height: u32,
    rect: &Rect,
    top: u32,
    grid: Grid,
    image: &kobo_image::Picture,
    clips: &[Rect],
) {
    let Some((left, ct, right, cb)) = clip_bounds(clips, grid, width, height) else {
        return;
    };
    let ox = grid.x(i64::from(rect.x));
    let oy = grid.y(i64::from(rect.y) - i64::from(top));
    let available_w = rect.width.min(image.width());
    let available_h = rect.height;
    let (fit_w, fit_h) =
        kobo_image::fitted_size((image.width(), image.height()), available_w, available_h);
    let rw = grid.x(i64::from(rect.x) + i64::from(fit_w)) - ox;
    let rh = grid.y(i64::from(rect.y) - i64::from(top) + i64::from(fit_h)) - oy;
    if rw == 0 || rh == 0 {
        return;
    }
    let Some(rgb) = image.colour() else {
        return;
    };
    for y in oy.max(ct)..(oy + rh).min(cb) {
        for x in ox.max(left)..(ox + rw).min(right) {
            let sx = usize::try_from((x - ox) * i64::from(image.width()) / rw).unwrap_or(0);
            let sy = usize::try_from((y - oy) * i64::from(image.height()) / rh).unwrap_or(0);
            let source = (sy * image.width() as usize + sx) * 3;
            let dest = (usize::try_from(y).unwrap_or(0) * width as usize
                + usize::try_from(x).unwrap_or(0))
                * 3;
            buffer[dest..dest + 3].copy_from_slice(&rgb[source..source + 3]);
        }
    }
}

/// Keep line breaks and hit boxes in CSS pixels. Only the visible line's
/// glyphs are shaped at panel resolution, so a long document never holds
/// an entire second set of enlarged masks.
#[allow(clippy::too_many_arguments)]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "both loops intersect the glyph with the unsigned viewport before indexing"
)]
fn paint_device_text(
    buffer: &mut [u8],
    width: u32,
    height: u32,
    bounds: &Rect,
    run: &kobo_web_document::display_list::TextRun,
    grid: Grid,
    color: Rgb,
    clips: &[Rect],
    face: &PageFontAdapter,
) -> bool {
    let Some((left, top, right, bottom)) = clip_bounds(clips, grid, width, height) else {
        return true;
    };
    let Ok(size) = u32::try_from(
        (u64::from(run.size) * u64::from(grid.panel.0) + u64::from(grid.css.0) / 2)
            / u64::from(grid.css.0),
    ) else {
        return false;
    };
    // The line breaker collapses ASCII controls to a space. Keep the same
    // byte offsets for the stored pens when reshaping at panel resolution.
    let normalized;
    let text = if run
        .text
        .bytes()
        .any(|b| b.is_ascii_whitespace() && b != b' ')
    {
        normalized = run.text.replace(['\n', '\r', '\t', '\x0c'], " ");
        &normalized
    } else {
        &run.text
    };
    let Some(clusters) = face.session.shape(text, size, run.bold, run.italic) else {
        return false;
    };
    let pen = |byte| {
        run.pens
            .binary_search_by_key(&byte, |entry| entry.0)
            .ok()
            .map(|index| run.pens[index].1)
    };
    // Decide whether the whole run is usable before drawing the first glyph.
    if clusters
        .iter()
        .any(|c| c.glyph.missing || pen(c.start).is_none())
    {
        return false;
    }
    let baseline = grid.y(i64::from(bounds.y) + i64::from(run.baseline));
    for cluster in clusters {
        let glyph = cluster.glyph;
        let x = grid.x(i64::from(bounds.x) + i64::from(pen(cluster.start).unwrap_or_default()))
            + i64::from(glyph.left);
        let y = baseline + i64::from(glyph.top);
        for row in top.max(y)..bottom.min(y + i64::from(glyph.height)) {
            for col in left.max(x)..right.min(x + i64::from(glyph.width)) {
                let pixel = (row as usize * width as usize + col as usize) * 3;
                let mask = (row - y) as usize * glyph.width as usize + (col - x) as usize;
                blend(&mut buffer[pixel..pixel + 3], color, glyph.coverage[mask]);
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn paint_glyphs(
    buffer: &mut [u8],
    width: u32,
    height: u32,
    bounds: &Rect,
    coverage: &[u8],
    grid: Grid,
    color: Rgb,
    clips: &[Rect],
) {
    let Some((clip_left, clip_top, clip_right, clip_bottom)) =
        clip_bounds(clips, grid, width, height)
    else {
        return;
    };
    let mask_w = i64::from(bounds.width);
    let mask_h = i64::from(bounds.height);
    if mask_w <= 0 || mask_h <= 0 || i64::try_from(coverage.len()).ok() != Some(mask_w * mask_h) {
        return;
    }
    let base_x = grid.x(i64::from(bounds.x));
    let base_y = grid.y(i64::from(bounds.y));
    let w = grid.x(i64::from(bounds.x) + mask_w) - base_x;
    let h = grid.y(i64::from(bounds.y) + mask_h) - base_y;
    let x0 = base_x.max(clip_left);
    let y0 = base_y.max(clip_top);
    let x1 = (base_x + w).min(clip_right);
    let y1 = (base_y + h).min(clip_bottom);
    for y in y0..y1 {
        let mask_y = ((y - base_y) * 256 + 128) * mask_h / h - 128;
        let Ok(row) = usize::try_from(y) else {
            continue;
        };
        for x in x0..x1 {
            let mask_x = ((x - base_x) * 256 + 128) * mask_w / w - 128;
            let Ok(col) = usize::try_from(x) else {
                continue;
            };
            let a = sample_coverage(
                coverage,
                bounds.width as usize,
                bounds.height as usize,
                mask_x,
                mask_y,
            );
            let at = (row * width as usize + col) * 3;
            blend(&mut buffer[at..at + 3], color, a);
        }
    }
}

fn sample_coverage(mask: &[u8], width: usize, height: usize, x: i64, y: i64) -> u8 {
    let x0 = x.div_euclid(256);
    let y0 = y.div_euclid(256);
    let fx = u32::from(x.to_le_bytes()[0]);
    let fy = u32::from(y.to_le_bytes()[0]);
    let at = |x: i64, y: i64| -> u32 {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return 0;
        };
        if x >= width || y >= height {
            0
        } else {
            u32::from(mask[y * width + x])
        }
    };
    let top = at(x0, y0) * (256 - fx) + at(x0 + 1, y0) * fx;
    let bottom = at(x0, y0 + 1) * (256 - fx) + at(x0 + 1, y0 + 1) * fx;
    u8::try_from((top * (256 - fy) + bottom * fy + 32768) / 65536)
        .expect("weighted average of bytes")
}

/// Tap targets over a painted column, in CSS px.
pub(crate) struct TapMap {
    /// `(rect, action)` in paint order; ambiguous actions refuse the hit.
    targets: Vec<(Rect, usize)>,
}

/// Half the minimum tap target, in CSS px. A 44 CSS px target at 2x is
/// 88 device px, about 7.5 mm at 300 ppi.
const MIN_TAP_RADIUS_CSS: i32 = 22;

impl TapMap {
    pub(crate) fn from_commands(commands: &[Command]) -> Self {
        let mut targets = Vec::new();
        for command in commands {
            let (rect, source) = match command {
                Command::Fill { rect, source, .. } => (rect, source),
                Command::GlyphRun { layout, source, .. } => (layout, source),
                Command::BgImage { .. } | Command::PushClip(_) | Command::PopClip => continue,
            };
            if let Some(action) = source.action {
                targets.push((*rect, action));
            }
        }
        Self { targets }
    }

    /// The action at `(x, y)` in CSS px, or `None` when nothing is there
    /// or the tap lands in an overlap of two different expanded targets (a
    /// dense cluster, which the caller offers as a link list instead).
    pub(crate) fn resolve(&self, x: i32, y: i32) -> Option<usize> {
        let mut hit: Option<usize> = None;
        for (rect, action) in &self.targets {
            let x0 = rect.x - MIN_TAP_RADIUS_CSS;
            let y0 = rect.y - MIN_TAP_RADIUS_CSS;
            let x1 = rect.x + i32::try_from(rect.width).ok()? + MIN_TAP_RADIUS_CSS;
            let y1 = rect.y + i32::try_from(rect.height).ok()? + MIN_TAP_RADIUS_CSS;
            if x >= x0 && x < x1 && y >= y0 && y < y1 {
                if hit.is_some_and(|prior| prior != *action) {
                    return None;
                }
                hit = Some(*action);
            }
        }
        hit
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_web_document::display_list::Source;

    fn fill(x: i32, y: i32, w: u32, h: u32, action: Option<usize>) -> Command {
        Command::Fill {
            rect: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            color: Rgb(0, 0, 0),
            source: Source {
                node: None,
                action,
                text_range: None,
            },
        }
    }

    fn glyph_line(y: i32, h: u32) -> Command {
        Command::GlyphRun {
            text: None,
            bounds: Rect {
                x: 0,
                y,
                width: 100,
                height: h,
            },
            layout: Rect {
                x: 0,
                y,
                width: 100,
                height: h,
            },
            coverage: vec![255; (100 * h) as usize],
            color: Rgb(0, 0, 0),
            source: Source {
                node: None,
                action: None,
                text_range: None,
            },
        }
    }

    #[test]
    fn reflow_when_a_wide_layout_cuts_lines_at_the_viewport_edge() {
        let lines = |x| {
            (0..6)
                .map(|n| {
                    let mut line = glyph_line(n * 20, 14);
                    if let Command::GlyphRun { bounds, .. } = &mut line {
                        bounds.x = x;
                    }
                    line
                })
                .collect::<Vec<_>>()
        };
        assert!(text_needs_reflow(&lines(-60), 527, 600));
        assert!(text_needs_reflow(&lines(500), 527, 600));
        assert!(!text_needs_reflow(&lines(-60)[..1], 527, 600));
        assert!(!text_needs_reflow(&lines(600), 527, 600));
        assert!(!text_needs_reflow(&lines(40), 527, 600));
    }

    #[test]
    fn overlapping_menu_text_is_distinct_from_adjacent_lines() {
        let check = |y| text_needs_reflow(&[glyph_line(6, 15), glyph_line(y, 12)], 536, 524);
        assert!(check(10));
        assert!(!check(20));
        assert!(!check(600));
        assert!(!text_needs_reflow(
            &[glyph_line(-30, 15), glyph_line(-30, 12)],
            536,
            524
        ));
    }

    #[test]
    fn overlapping_run_bounds_do_not_mean_the_glyphs_overlap() {
        let mut a = glyph_line(10, 14);
        let mut b = glyph_line(10, 14);
        for (run, middle) in [(&mut a, false), (&mut b, true)] {
            if let Command::GlyphRun { coverage, .. } = run {
                for (i, px) in coverage.iter_mut().enumerate() {
                    if (20..80).contains(&(i % 100)) != middle {
                        *px = 0;
                    }
                }
            }
        }
        assert!(!text_needs_reflow(&[a, b], 536, 600));
        assert!(text_needs_reflow(
            &[glyph_line(750, 13), glyph_line(751, 13)],
            536,
            1800
        ));
    }

    #[test]
    fn a_pending_linked_scan_leaves_room_to_turn_the_page() {
        let face = PageFontAdapter::bundled().unwrap();
        let html = br#"<a href="/scan"><img src="/image" width="1429" height="1898"></a><p>Caption and story.</p>"#;
        let page = PageView::paint(html, 536, 600, 2, &face, &face, &face).unwrap();
        assert_eq!(page.links(), ["/scan"]);
        let links = page.picture_links(0, 1072, 1200, 1200);
        assert!(!links.is_empty());
        assert!(links.iter().all(|(r, _)| r.height < 1000));
        assert_eq!(page.pages(), 1);
    }

    #[test]
    fn narrow_paragraphs_reflow_but_separate_labels_do_not() {
        let lines = |same_node| {
            (0..10)
                .map(|line| {
                    let mut run = glyph_line(line * 20, 14);
                    if let Command::GlyphRun { source, .. } = &mut run {
                        source.node = Some(if same_node {
                            0
                        } else {
                            usize::try_from(line).unwrap()
                        });
                    }
                    run
                })
                .collect::<Vec<_>>()
        };
        assert!(text_needs_reflow(&lines(true), 536, 524));
        assert!(!text_needs_reflow(&lines(false), 536, 524));
        assert!(!text_needs_reflow(&lines(true), 536, 80));
        assert!(text_needs_reflow(&lines(true), 536, 100));
        assert!(!text_needs_reflow(&lines(true), 299, 524));
    }

    #[test]
    fn trailing_whitespace_does_not_make_an_empty_last_screen() {
        let mut commands = vec![glyph_line(182, 16)];
        let mut background = fill(0, 0, 100, 214, None);
        if let Command::Fill { color, .. } = &mut background {
            *color = Rgb(255, 255, 255);
        }
        commands.push(background);
        assert_eq!(
            paginate(&commands, painted_height(&commands, 214), 200),
            vec![0]
        );
        commands.push(fill(10, 201, 90, 12, Some(1)));
        assert_eq!(
            paginate(&commands, painted_height(&commands, 214), 200),
            vec![0, 200]
        );
    }

    #[test]
    fn pagination_cuts_between_lines() {
        // Ten 25px lines with 5px gaps, screen 200px: the foot lands inside
        // the line at 180..205, so the cut must move up to its top (y=180).
        let mut commands = Vec::new();
        for line in 0..10 {
            commands.push(glyph_line(line * 30, 25));
        }
        let cuts = paginate(&commands, 300, 200);
        assert_eq!(cuts, vec![0, 180]);
        for &cut in &cuts[1..] {
            for line in 0..10 {
                let (top, bottom) = (line * 30, line * 30 + 25);
                assert!(!(top < i64::from(cut) && i64::from(cut) < bottom));
            }
        }
    }

    #[test]
    fn pagination_hard_cuts_a_wall_of_text() {
        // One line taller than the backtrack window: the cut lands on the
        // nominal foot rather than search forever.
        let cuts = paginate(&[glyph_line(10, 500)], 600, 200);
        assert_eq!(cuts, vec![0, 200, 400]);
    }

    #[test]
    fn pagination_ignores_backgrounds_and_does_not_repeat_next_line() {
        let commands = vec![fill(0, 0, 100, 200, None), glyph_line(80, 30)];
        assert_eq!(paginate(&commands, 200, 100), vec![0, 80, 180]);
        let view = PageView {
            capture: None,
            faces: None,
            commands,
            stats: PartialStats::default(),
            images: std::collections::BTreeMap::default(),
            bg_bitmaps: std::collections::BTreeMap::default(),
            links: vec![],
            targets: vec![],
            content_height: 200,
            css_width: 100,
            scale: 1,
            page_height_css: 100,
            cuts: vec![0, 80, 180],
        };
        let pixels = view.raster_page_grey(0);
        // The first screen ends before the next line, rather than showing it twice.
        assert!(pixels[80 * 100..].iter().all(|pixel| *pixel == 255));
    }

    #[test]
    fn raster_scales_fills_and_upsizes_the_screen() {
        let view = PageView {
            capture: None,
            faces: None,
            commands: vec![fill(5, 5, 10, 10, None)],
            stats: PartialStats::default(),
            images: std::collections::BTreeMap::default(),
            bg_bitmaps: std::collections::BTreeMap::default(),
            links: Vec::new(),
            targets: Vec::new(),
            content_height: 100,
            css_width: 100,
            scale: 2,
            page_height_css: 50,
            cuts: vec![0, 50],
        };
        assert_eq!(view.screen_device_px(), (200, 100));
        assert_eq!(view.pages(), 2);
        let rgb = view.raster_page_rgb(0);
        assert_eq!(rgb.len(), 200 * 100 * 3);
        // The 10x10 CSS fill at (5,5) covers device (10..30, 10..30).
        let at = |x: usize, y: usize| &rgb[(y * 200 + x) * 3..(y * 200 + x) * 3 + 3];
        assert_eq!(at(15, 15), &[0, 0, 0]);
        assert_eq!(at(29, 29), &[0, 0, 0]);
        assert_eq!(at(9, 15), &[255, 255, 255]);
        assert_eq!(at(30, 15), &[255, 255, 255]);
    }

    #[test]
    fn raster_translates_the_second_screen() {
        let view = PageView {
            capture: None,
            faces: None,
            commands: vec![fill(0, 60, 20, 10, None)],
            stats: PartialStats::default(),
            images: std::collections::BTreeMap::default(),
            bg_bitmaps: std::collections::BTreeMap::default(),
            links: Vec::new(),
            targets: Vec::new(),
            content_height: 100,
            css_width: 50,
            scale: 2,
            page_height_css: 50,
            cuts: vec![0, 50],
        };
        let rgb = view.raster_page_rgb(1);
        let at = |x: usize, y: usize| &rgb[(y * 100 + x) * 3..(y * 100 + x) * 3 + 3];
        // Fill at CSS y 60 lands at screen y 10 -> device 20.
        assert_eq!(at(10, 25), &[0, 0, 0]);
        assert_eq!(at(10, 5), &[255, 255, 255]);
    }

    #[test]
    fn grey_conversion_darkens_ink() {
        assert_eq!(luma(255, 255, 255), 255);
        assert_eq!(luma(0, 0, 0), 0);
        let grey = PageView {
            capture: None,
            faces: None,
            commands: vec![fill(0, 0, 4, 4, None)],
            stats: PartialStats::default(),
            images: std::collections::BTreeMap::default(),
            bg_bitmaps: std::collections::BTreeMap::default(),
            links: Vec::new(),
            targets: Vec::new(),
            content_height: 10,
            css_width: 10,
            scale: 1,
            page_height_css: 10,
            cuts: vec![0],
        }
        .raster_page_grey(0);
        assert_eq!(grey.len(), 100);
        assert_eq!(grey[0], 0);
    }

    #[test]
    fn fallback_on_truncated_output() {
        assert!(falls_back(&PartialStats {
            output_truncated: true,
            ..PartialStats::default()
        }));
    }

    #[test]
    fn fallback_on_truncated_intake() {
        let stats = PartialStats {
            intake_truncated: true,
            ..PartialStats::default()
        };
        assert!(falls_back(&stats));
    }

    #[test]
    fn fallback_on_skip_share() {
        let mut stats = PartialStats {
            blocks_painted: 100,
            ..PartialStats::default()
        };
        assert!(!falls_back(&stats));
        stats.blocks_painted = 75;
        stats.skips.insert("non-ascii-text", 25);
        assert!(falls_back(&stats));
    }

    #[test]
    fn page_character_metrics_grow_only_for_used_fallbacks() {
        let face = PageFontAdapter::bundled().expect("faces");
        let latin = face
            .page_character_metrics('A', 24, false, false)
            .expect("Latin");
        let indic = face
            .page_character_metrics('ह', 24, false, false)
            .expect("Indic");
        assert_ne!(latin, indic);
        assert!(indic.height >= latin.height);
    }

    #[test]
    fn shaped_missing_glyph_is_not_lost_by_adapter() {
        let face = PageFontAdapter::bundled().expect("faces");
        let clusters = face.page_shape("日本語", 24, false, false).expect("shaped");
        assert!(clusters.iter().any(|cluster| cluster.missing));
    }

    #[test]
    fn page_shape_clusters_complex_script() {
        let face = PageFontAdapter::bundled().expect("bundled faces");
        let text = "हिन्दी";
        let clusters = face.page_shape(text, 24, false, false).expect("shaped");
        assert_eq!(clusters.first().expect("first").start, 0);
        assert_eq!(clusters.last().expect("last").end, text.len());
        assert!(clusters.len() < text.chars().count());
        assert!(clusters.iter().all(|c| !c.bitmap.coverage.is_empty()));
    }

    #[test]
    fn mono_cache_reuses_one_immutable_pair_and_uncached_path_is_distinct() {
        let a = PageFontAdapter::monospace().unwrap();
        let b = PageFontAdapter::monospace().unwrap();
        let c = PageFontAdapter::monospace_uncached().unwrap();
        assert!(std::rc::Rc::ptr_eq(&a.session, &b.session));
        assert!(!std::rc::Rc::ptr_eq(&a.session, &c.session));
        for bold in [false, true] {
            assert_eq!(
                a.bitmap('W', 20, bold, false).unwrap().coverage,
                c.bitmap('W', 20, bold, false).unwrap().coverage
            );
        }
    }

    #[test]
    fn production_mono_adapter_has_fixed_advance_and_real_bold_ink() {
        let face = PageFontAdapter::monospace().expect("mono faces");
        let advance = face.page_advance('i', 20, false, false);
        assert_eq!(advance, face.page_advance('W', 20, false, false));
        assert_eq!(advance, face.page_advance('W', 20, true, false));
        let regular = face.bitmap('W', 20, false, false).expect("regular");
        let bold = face.bitmap('W', 20, true, false).expect("bold");
        assert_ne!(regular.coverage, bold.coverage);
    }

    #[test]
    fn screen_links_follow_source_actions_and_page_boundaries() {
        let face = PageFontAdapter::bundled().expect("faces");
        let view = PageView::paint(
            b"<p><a href='/first'>First</a></p><div style='height:800px'></div><p><a href='/last'>Last</a></p>",
            536, 300, 2, &face, &face, &face,
        ).expect("paint");
        assert_eq!(view.screen_links(0), vec![0]);
        assert!(!view.screen_links(0).contains(&1));
        assert!(view.commands.iter().any(|command| matches!(command,
            Command::GlyphRun { source, .. } if source.action == Some(1))));
        assert!((1..view.pages()).any(|page| view.screen_links(page).contains(&1)));
    }

    #[test]
    fn separate_restores_cell_spacing_under_a_collapsed_parent() {
        let face = PageFontAdapter::bundled().unwrap();
        let raster = |rules: &str| {
            let html = format!("<!doctype html><style>table{{border-spacing:10px}}td{{background:black}}{rules}</style><table><tr><td>A</td><td>B</td></tr></table>");
            PageView::paint(html.as_bytes(), 320, 200, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let separate = raster("");
        assert_ne!(separate, raster("body{border-collapse:collapse}"));
        assert_eq!(
            separate,
            raster("body{border-collapse:collapse}table{border-collapse:separate}")
        );
    }

    #[test]
    fn empty_bordered_inline_stays_between_words() {
        let face = PageFontAdapter::bundled().unwrap();
        let html = b"<style>p{border:3px solid}em{border:inherit;color:red}</style><p>left <em></em> right</p>";
        let rgb = PageView::paint(html, 320, 160, 1, &face, &face, &face)
            .unwrap()
            .raster_page_rgb(0);
        let x: Vec<_> = rgb
            .chunks_exact(3)
            .enumerate()
            .filter_map(|(i, p)| (p == [255, 0, 0]).then_some(i % 320))
            .collect();
        let left = *x.iter().min().unwrap();
        assert!(left > 20 && left < 150);
        assert_eq!(*x.iter().max().unwrap() - left + 1, 6);
    }

    #[test]
    fn relative_font_sizes_resolve_once_before_inheritance() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |size: &str, child: &str| {
            let html = format!("<!doctype html><style>body{{font-size:16px}}p{{font-size:{size};border:medium solid}}span{{font-size:{child}}}em{{border:inherit;color:red}}</style><p>A <span>word</span> <em></em> here</p>");
            PageView::paint(html.as_bytes(), 320, 120, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let larger = draw("larger", "inherit");
        assert!(larger == draw("19px", "19px"));
        assert!(larger != draw("16px", "16px"));
        assert!(larger.chunks_exact(3).any(|rgb| rgb == [255, 0, 0]));
        assert!(draw("larger", "smaller") == draw("19px", "16px"));
        assert!(draw("larger", "smaller") != larger);
    }

    #[test]
    fn scroll_inherits_through_inline_ancestors_with_an_empty_first_line_rule() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |overflow: &str| {
            let html = format!("<!doctype html><style>.a:first-line{{}}.a{{overflow:{overflow}}}.b,.c{{overflow:inherit}}.c{{height:0}}</style><div class=a><span class=b><div class=c><div style='height:16px;background:red'></div></div></span></div><div style='width:20px;height:4px;background:green'></div>");
            PageView::paint(html.as_bytes(), 160, 120, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let hidden = draw("hidden");
        assert_eq!(
            hidden.chunks_exact(3).filter(|p| *p == [0, 128, 0]).count(),
            80
        );
        assert!(!hidden.chunks_exact(3).any(|p| p == [255, 0, 0]));
        assert!(hidden != draw("visible"));
        for overflow in [
            "scroll",
            "scroll auto",
            "hidden scroll",
            "visible;overflow-x:scroll",
            "visible;overflow-y:scroll",
        ] {
            assert!(draw(overflow) == hidden, "{overflow}");
        }
        assert!(draw("scroll;overflow:visible") == draw("visible"));
    }

    #[test]
    fn headings_default_to_bold_and_allow_author_overrides() {
        let face = PageFontAdapter::bundled().unwrap();
        let paint = |style: &str| {
            let html = format!("<h2 style='{style}'>Heading</h2>");
            PageView::paint(html.as_bytes(), 320, 120, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let default = paint("");
        assert!(default == paint("font-weight:bold"));
        assert!(default != paint("font-weight:normal"));
    }

    #[test]
    fn fixed_parent_shrinks_to_the_wrapping_flex_box() {
        // The upstream white-on-white reference cannot distinguish a correctly
        // covered parent from an empty page. Make both regions observable.
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |width: &str| {
            let html = format!(
                "<!doctype html><style>body{{margin:0}}\
                 #box{{position:fixed;top:10px;left:10px;background:red;width:{width}}}\
                 div div{{background:green;width:300px;display:flex;flex-wrap:wrap}}\
                 p{{margin:1em;width:200px;height:10px;color:white}}</style>\
                 <div id=box><div>{}</div></div>",
                "<p>item</p>".repeat(5)
            );
            PageView::paint(html.as_bytes(), 400, 260, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        for (width, outside) in [("auto", [255, 255, 255]), ("360px", [255, 0, 0])] {
            let pixels = draw(width);
            let pixel = |x: usize, y: usize| {
                let offset = (400 * y + x) * 3;
                &pixels[offset..offset + 3]
            };
            for y in [10, 110, 219] {
                assert_eq!(pixel(309, y), [0, 128, 0]);
                assert_eq!(pixel(310, y), outside);
            }
            assert_eq!(pixel(309, 220), [255, 255, 255]);
        }
    }

    #[test]
    fn the_first_visible_child_cannot_replace_the_body_as_canvas_background() {
        let face = PageFontAdapter::bundled().unwrap();
        for (body, canvas) in [("block", [0, 128, 0]), ("none", [255, 255, 255])] {
            let html = format!("<!doctype html><style>head{{display:block;height:20px;background:red}}body{{display:{body};margin:0;background:green}}</style><body></body>");
            let pixels = PageView::paint(html.as_bytes(), 160, 120, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0);
            let (head, rest) = pixels.split_at(160 * 20 * 3);
            assert!(head.chunks_exact(3).all(|p| p == [255, 0, 0]));
            assert!(rest.chunks_exact(3).all(|p| p == canvas));
        }
    }

    #[test]
    fn canvas_reaches_the_viewport_and_hidden_roots_emit_no_ink() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |html: &[u8]| {
            PageView::paint(html, 160, 120, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let hidden = draw(b"<style>html{display:none;background:red}</style><p>Hidden</p>");
        assert_eq!(hidden.len(), 160 * 120 * 3);
        assert!(hidden.iter().all(|&c| c == 255));
        let bg = draw(b"<style>body{background:green}</style><div></div>");
        assert!(bg.chunks_exact(3).all(|p| p == [0, 128, 0]));
    }

    #[test]
    fn table_digits_align_unless_the_author_selects_proportional_figures() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |css: &str| {
            PageView::paint(format!("<style>table{{{css}}}</style><table><tr><td>1111</td><td>Next</td></tr><tr><td>2222</td></tr></table>").as_bytes(),320,180,1,&face,&face,&face).unwrap().raster_page_rgb(0)
        };
        let normal = draw("");
        assert!(normal == draw("font-variant-numeric:tabular-nums"));
        assert!(normal != draw("font-variant-numeric:proportional-nums"));
    }

    #[test]
    fn generated_counters_respect_hidden_subtrees_and_content_priority() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |html: &str| {
            PageView::paint(html.as_bytes(), 480, 600, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let styled = draw(
            r#"<style>article{counter-reset:item 25}div{counter-increment:item}div:before{content:counter(item,lower-alpha) ". "}div:last-child:before{content:none}</style><article><div>One</div><section style="display:none"><div>Skip</div></section><div>Two</div><div>End</div></article>"#,
        );
        let reference =
            draw("<article><div>z. One</div><div>aa. Two</div><div>End</div></article>");
        assert!(styled == reference);
        assert!(styled != draw("<article><div>One</div><div>Two</div><div>End</div></article>"));
    }

    #[test]
    fn first_line_ink_and_indent_stop_at_a_forced_break() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |html: &str| {
            PageView::paint(html.as_bytes(), 480, 600, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let styled=draw("<style>div:first-line{color:green}div{text-indent:1pc}</style><div>First<br>Second</div>");
        assert!(
            styled
                == draw("<div style='margin-left:16px;color:green'>First</div><div>Second</div>")
        );
        assert!(styled != draw("<div style='color:green'>First Second</div>"));
    }

    #[test]
    fn css_only_content_survives_reader_fallback_without_blank_canvas_matches() {
        let face = PageFontAdapter::bundled().unwrap();
        let page = |html: &str| {
            PageView::paint(html.as_bytes(), 320, 320, 1, &face, &face, &face).unwrap()
        };
        for html in [
            "<body style='background:white'></body>",
            "<div style='height:50px;width:50px;background:white'></div>",
            "<div style='position:absolute;left:-300px;width:20px;height:20px;background:red'></div>",
        ] {
            assert!(page(html).falls_back_to_reader());
        }
        let grid = page("<style>body{margin:0}main{display:grid;grid-template-columns:30px 40px;grid-template-rows:25px;gap:5px}div{background:blue}</style><main><div></div><div></div></main>");
        assert!(!grid.falls_back_to_reader());
        let ink = grid.raster_page_rgb(0);
        let pixel = |x: usize| &ink[x * 3..x * 3 + 3];
        assert_eq!(pixel(0), [0, 0, 255]);
        assert_eq!(pixel(32), [255, 255, 255]);
        assert_eq!(pixel(74), [0, 0, 255]);
        assert_eq!(pixel(75), [255, 255, 255]);
    }

    #[test]
    fn page_paints_shapes_instead_of_matching_two_empty_references() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |html: &str| {
            PageView::paint(html.as_bytes(), 320, 320, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let count = |html: &str, color: [u8; 3]| {
            draw(html).chunks_exact(3).filter(|px| *px == color).count()
        };
        assert_eq!(
            count(
                "<div style='height:40px;width:60px;box-shadow:5px 5px green inset'></div>",
                [0, 128, 0]
            ),
            475
        );
        assert_eq!(count("<div style='display:flex;flex-flow:column;gap:10px;width:40px;height:80px;background:green'><div style='flex:1;background:blue'></div><div style='flex:1;background:blue'></div></div>",[0,128,0]),400);
        let columns=draw("<div style='width:32px;height:64px;columns:1;column-fill:auto;gap:0'><div style='height:128px;background:green'></div></div>");
        assert!(columns == draw("<div style='width:64px;height:64px;background:green'></div>"));
        assert_eq!(
            columns
                .chunks_exact(3)
                .filter(|px| *px == [0, 128, 0])
                .count(),
            4096
        );
        let script=draw("<math><mover><mspace width='60px' height='8px' mathbackground='blue'/><mspace width='20px' height='6px' mathbackground='red'/></mover></math>");
        let red = script
            .chunks_exact(3)
            .position(|px| px == [255, 0, 0])
            .unwrap();
        let blue = script
            .chunks_exact(3)
            .position(|px| px == [0, 0, 255])
            .unwrap();
        assert_eq!(red % 320, blue % 320 + 20);
        assert_eq!(red / 320 + 6, blue / 320);
    }

    #[test]
    fn native_gauges_clamp_to_their_html_range() {
        let face = PageFontAdapter::bundled().unwrap();
        let filled = |tag: &str, range: &str, ink: [u8; 3]| {
            let html =
                format!("<{tag} {range} style='display:block;width:100px;height:40px'></{tag}>");
            PageView::paint(html.as_bytes(), 320, 240, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
                .chunks_exact(3)
                .filter(|px| *px == ink)
                .count()
        };
        let meter = [16, 125, 24];
        let progress = [16, 101, 205];
        assert_eq!(filled("meter", "min=2 max=6 value=3", meter), 500);
        assert_eq!(filled("meter", "min=2 max=6 value=-1", meter), 0);
        assert_eq!(filled("progress", "max=20 value=30", progress), 2000);
        assert_eq!(filled("progress", "max=20 value=10", progress), 1000);
    }

    #[test]
    fn panel_reshaping_preserves_collapsed_space_around_generated_content() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |html: &str| {
            PageView::paint(html.as_bytes(), 400, 300, 1, &face, &face, &face)
                .unwrap()
                .raster_at(0, 300, (1072, 804))
        };
        let document = |separator: &str| {
            draw(&format!(
                "<style>details::details-content::before{{content:'[before]'}}\
                 details::details-content::after{{content:'[after]'}}</style>\
                 <details open><summary>summary</summary> contents{separator}</details>"
            ))
        };
        let expected = document(" ");
        let generated = document("\n");
        assert!(expected.contains(&0));
        assert!(generated == expected);
    }

    #[test]
    fn disclosure_marker_and_contents_follow_the_open_attribute() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |state: &str| {
            PageView::paint(format!("<details {state}><summary>Title</summary><div style='background:green;height:24px'></div></details>").as_bytes(),320,320,1,&face,&face,&face).unwrap().raster_page_rgb(0)
        };
        let closed = draw("");
        let open = draw("open");
        assert!(closed.chunks_exact(3).all(|px| px != [0, 128, 0]));
        assert!(open.chunks_exact(3).any(|px| px == [0, 128, 0]));
        assert!(closed[..320 * 20 * 3] != open[..320 * 20 * 3]);
    }

    #[test]
    fn percentage_height_and_physical_units_resolve_before_paint() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |html: &str| {
            PageView::paint(html.as_bytes(), 480, 600, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let styled=draw("<style>section{width:2.54cm;height:1in}div{height:50%;background:green}</style><section><div></div></section>");
        assert!(styled == draw("<div style='width:96px;height:48px;background:green'></div>"));
        assert!(styled.iter().any(|&v| v != 255));
    }

    #[test]
    fn css_table_headers_and_footers_keep_their_visual_order() {
        let face = PageFontAdapter::bundled().unwrap();
        let draw = |html: &str| {
            PageView::paint(html.as_bytes(), 480, 600, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let styled=draw("<style>section{display:table}span{display:table-row}b{display:table-cell;font-weight:normal}footer{display:table-footer-group}header{display:table-header-group}</style><section><footer><span><b>End</b></span></footer><span><b>Middle</b></span><header><span><b>Start</b></span></header></section>");
        assert!(styled == draw("<div>Start</div><div>Middle</div><div>End</div>"));
        assert!(styled != draw("<div>End</div><div>Middle</div><div>Start</div>"));
    }

    #[test]
    fn adjoining_margins_match_collapsed_group_edges() {
        let face = PageFontAdapter::bundled().unwrap();
        let raster = |html: &[u8]| {
            PageView::paint(html, 480, 600, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let flow = raster(
            br"<style>div{background:black}div div{margin-top:2px;background:white}</style>
            <p>Heading</p><div><div>One</div><div>Two</div><div>Three</div></div>",
        );
        let grid = raster(br"<style>table{width:100%;border-collapse:collapse}td{padding:0}
            thead{border-bottom:1px solid black}tbody{border-top:2px solid black;border-bottom:2px solid black}
            tfoot{border-top:1px solid black}</style>
            <p>Heading</p><table><thead><tr><td>One</td></tr></thead>
            <tfoot><tr><td>Three</td></tr></tfoot><tbody><tr><td>Two</td></tr></tbody></table>");
        assert!(flow == grid);
    }

    #[test]
    fn first_letter_wraps_punctuation_and_combining_marks_only_once() {
        let face = PageFontAdapter::bundled().unwrap();
        let raster = |html: &str| {
            PageView::paint(html.as_bytes(), 480, 600, 1, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let expected = raster("<style>span{font-size:36px;color:green;line-height:2}</style><div><span>“A\u{301}”</span>bc</div>");
        let plain = raster("<div>“A\u{301}”bc</div>");
        assert!(plain != expected);
        for pseudo in [":first-letter", "::first-letter"] {
            let result = raster(&format!("<style>div{pseudo}{{font-size:36px;color:green;line-height:2}}</style><div>“A\u{301}”bc</div>"));
            assert!(expected == result);
        }
    }

    #[test]
    fn full_width_table_with_no_spacing_matches_stacked_blocks() {
        let face = PageFontAdapter::bundled().unwrap();
        let raster = |html: &[u8]| {
            PageView::paint(html, 536, 600, 2, &face, &face, &face)
                .unwrap()
                .raster_page_rgb(0)
        };
        let reference = raster(br"<!doctype html><div style='border:1px solid black'><div>First</div><div>Second</div></div>");
        let table = raster(br"<!doctype html><style><![CDATA[table { border:1px solid black; width:100%; border-spacing:0px } td { padding:0 }]]></style><table><tr><td>First</td></tr><tr><td>Second</td></tr></table>");
        assert!(reference.iter().any(|&channel| channel != 255));
        assert!(
            reference == table,
            "cell positions and the outer border must coincide"
        );
    }

    #[test]
    fn final_row_span_stops_at_the_row_group_and_keeps_links() {
        let face = PageFontAdapter::bundled().unwrap();
        let html = br#"<!doctype html><table><thead><tr><th rowspan=2><a href="/header">Header</a></th></tr></thead><tbody><tr><td><a href="/cell">Cell</a></td></tr></tbody></table>"#;
        let view = PageView::paint(html, 536, 724, 2, &face, &face, &face).unwrap();
        assert_eq!(view.links(), &["/header".to_string(), "/cell".to_string()]);
        assert_eq!(view.screen_links(0), vec![0, 1]);
        assert!(!view
            .stats
            .approximations
            .contains_key("table-stacked-fallback"));
        assert_eq!(view.stats.text_blocks_painted, 2);
    }

    #[test]
    fn native_table_links_survive_grid_and_spanning_fallback() {
        let face = PageFontAdapter::bundled().expect("bundled faces");
        let html = br#"<!doctype html><table><tr><td><a href="/grid">Grid link</a></td><td>Second</td></tr></table><table><caption>Caption retained</caption><tr><td rowspan=2><a href="/stack">Stack link</a></td></tr><tr></tr></table><p>After</p>"#;
        let view = PageView::paint(html, 536, 724, 2, &face, &face, &face).expect("paint");
        assert_eq!(view.links(), &["/grid".to_string(), "/stack".to_string()]);
        assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
        assert_eq!(
            view.stats.approximations.get("table-stacked-fallback"),
            Some(&1)
        );
        assert_eq!(view.stats.text_blocks_painted, 5);
        assert_eq!(view.screen_links(0).len(), 2);
    }

    #[test]
    fn authored_colour_survives_regular_bold_italic_code_links_and_backgrounds() {
        let face = PageFontAdapter::bundled().unwrap();
        let html=br"<!doctype html><style>body{margin:0;font-size:16px}p{margin:0;color:#cc2040}strong{color:#2070c0}em{color:#208040}code{color:#8040c0}a{color:#d07010}div{background-color:#20c0d0;width:80px;height:12px}</style><p>Regular</p><p><strong>Bold</strong></p><p><em>Italic</em></p><p><code>Code</code></p><p><a href='/target'>Link</a></p><div></div>";
        let view = PageView::paint(html, 200, 200, 1, &face, &face, &face).unwrap();
        let rgb = view.raster_page_rgb(0);
        for colour in [
            [204, 32, 64],
            [32, 112, 192],
            [32, 128, 64],
            [128, 64, 192],
            [208, 112, 16],
            [32, 192, 208],
        ] {
            assert!(
                rgb.chunks_exact(3).any(|pixel| pixel == colour),
                "missing {colour:?}"
            );
        }
        assert_eq!(view.screen_links(0), vec![0]);
        assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
        if let Ok(path) = std::env::var("COBALT_COLOUR_FONT_PREVIEW_OUT") {
            std::fs::write(path, kobo_image::encode_png_rgb(200, 200, &rgb).unwrap()).unwrap();
        }
    }

    #[test]
    fn native_png_data_image_paints_real_rgb_not_marker_black() {
        let face = PageFontAdapter::bundled().expect("bundled faces");
        let png = kobo_image::encode_png_rgb(2, 1, &[220, 20, 40, 20, 100, 220]).unwrap();
        let uri = format!("data:image/png;base64,{}", test_base64(&png));
        let html = format!("<!doctype html><style>body{{margin:0}}</style><a href='/image'><img src='{uri}' width='2' height='1' alt='ALT'></a>");
        let view = PageView::paint(html.as_bytes(), 100, 80, 1, &face, &face, &face).unwrap();
        let rgb = view.raster_page_rgb(0);
        assert!(rgb.chunks_exact(3).any(|p| p == [220, 20, 40]));
        assert!(rgb.chunks_exact(3).any(|p| p == [20, 100, 220]));
        assert_eq!(view.screen_links(0), vec![0]);
        assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
        // No alt glyphs or link underline remain below the one-pixel image.
        assert!(rgb[100 * 3..].iter().all(|p| *p == 255));
    }

    #[test]
    fn linked_svg_is_discovered_and_painted_with_the_sites_link_style() {
        let face = PageFontAdapter::bundled().unwrap();
        let html = br"<!doctype html><style>body{margin:0}a:link{color:#225544;text-decoration:none}a:visited{color:red}</style>
            <a href='/'><img src='logo.svg' width=18 height=18></a>
            <a href='/login'>Login</a><img src='logo.svg' width=18 height=18>";
        let base = kobo_web_document::Url::parse("https://example.org/").unwrap();
        let sources = PageView::external_image_sources(html, &[], 240, &base, 16);
        assert_eq!(sources.len(), 1);
        let svg = br##"<svg width="18" height="18" xmlns="http://www.w3.org/2000/svg"><path d="M0 0H18V18H0Z" fill="#ff6600"/></svg>"##;
        let mut external = crate::page_images::External::new();
        external.insert(sources[0].0.clone(), svg.to_vec());
        let view =
            PageView::paint_with_resources(html, &[], &external, 240, 100, 1, &face, &face, &face)
                .unwrap();
        assert_eq!(
            view.images
                .values()
                .filter(|(_, image)| image.is_some())
                .count(),
            2
        );
        let rgb = view.raster_page_rgb(0);
        assert!(rgb.chunks_exact(3).any(|p| p == [255, 102, 0]));
        assert!(rgb.chunks_exact(3).any(|p| p == [34, 85, 68]));
        assert!(!rgb
            .chunks_exact(3)
            .any(|p| p == [255, 0, 0] || p == [0, 0, 255]));
        assert_eq!(view.screen_links(0).len(), 2);
    }

    #[test]
    fn unsupported_native_image_is_counted_without_black_marker() {
        let face = PageFontAdapter::bundled().unwrap();
        let html = br"<!doctype html><style>body{margin:0}</style><img src='data:image/svg+xml;base64,PHN2Zy8+' width=20 height=20>";
        let view = PageView::paint(html, 100, 80, 1, &face, &face, &face).unwrap();
        assert_eq!(view.stats.skips.get("native-image-unavailable"), Some(&1));
        assert!(view
            .raster_page_rgb(0)
            .chunks_exact(3)
            .all(|p| p == [255, 255, 255]));
    }

    #[test]
    fn native_image_raster_handles_pagination_clips_and_sampling() {
        let image = kobo_image::Picture::from_rgb(
            2,
            2,
            vec![220, 20, 40, 20, 100, 220, 40, 180, 60, 240, 200, 20],
        )
        .unwrap();
        let rect = Rect {
            x: 0,
            y: 49,
            width: 2,
            height: 2,
        };
        let mut buffer = vec![255; 4 * 4 * 3];
        super::paint_image(
            &mut buffer,
            4,
            4,
            &rect,
            50,
            super::Grid {
                panel: (4, 4),
                css: (2, 2),
            },
            &image,
            &[Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            }],
        );
        assert_eq!(&buffer[..3], &[40, 180, 60]);
        assert_eq!(&buffer[6..9], &[240, 200, 20]);
        assert!(buffer[24..].iter().all(|p| *p == 255));
    }

    #[test]
    fn native_image_preview_when_requested() {
        let Ok(path) = std::env::var("COBALT_IMAGE_PREVIEW_OUT") else {
            return;
        };
        let face = PageFontAdapter::bundled().unwrap();
        let mut rgb = Vec::new();
        for y in 0..80 {
            for x in 0..240 {
                rgb.extend_from_slice(if x < 80 {
                    &[220, 20, 40]
                } else if x < 160 {
                    &[20, 100, 220]
                } else if y < 40 {
                    &[40, 180, 60]
                } else {
                    &[240, 200, 20]
                });
            }
        }
        let png = kobo_image::encode_png_rgb(240, 80, &rgb).unwrap();
        let html=format!("<!doctype html><style>body{{margin:10px;font-size:18px}}</style><h2>Native data image</h2><a href='/image'><img src='data:image/png;base64,{}' width=240 height=80></a><p>Text after the decoded image.</p>",test_base64(&png));
        let view = PageView::paint(html.as_bytes(), 400, 300, 2, &face, &face, &face).unwrap();
        std::fs::write(
            path,
            kobo_image::encode_png_rgb(800, 600, &view.raster_page_rgb(0)).unwrap(),
        )
        .unwrap();
        eprintln!(
            "image-preview skips={:?} approximations={:?}",
            view.stats.skips, view.stats.approximations
        );
    }

    #[test]
    fn native_wide_image_reserves_fitted_height_inside_its_container() {
        let face = PageFontAdapter::bundled().unwrap();
        let png = kobo_image::encode_png_rgb(400, 200, &vec![160; 400 * 200 * 3]).unwrap();
        let uri = format!("data:image/png;base64,{}", test_base64(&png));
        let html = format!("<!doctype html><style>body{{margin:0}}div{{width:80px}}</style><div><img src='{uri}' alt='ALT'></div>");
        let view = PageView::paint(html.as_bytes(), 200, 100, 1, &face, &face, &face).unwrap();
        assert_eq!(view.content_height, 40);
        assert_eq!(view.pages(), 1);
        assert!(view.stats.skips.is_empty());
        let rgb = view.raster_page_rgb(0);
        assert!(rgb[..80 * 3].chunks_exact(3).all(|p| p == [160, 160, 160]));
        assert!(rgb[40 * 200 * 3..].iter().all(|p| *p == 255));
        if let Ok(path) = std::env::var("COBALT_FITTED_IMAGE_PREVIEW_OUT") {
            std::fs::write(path, kobo_image::encode_png_rgb(200, 100, &rgb).unwrap()).unwrap();
        }
    }

    #[test]
    fn decoded_image_relayout_preserves_links_following_text_and_page_cuts() {
        let face = PageFontAdapter::bundled().unwrap();
        let png = kobo_image::encode_png_rgb(40, 240, &vec![160; 40 * 240 * 3]).unwrap();
        let uri = format!("data:image/png;base64,{}", test_base64(&png));
        let html = format!("<!doctype html><style>body{{margin:0}}p{{margin:0}}</style><a href='/image'><img src='{uri}' alt='ALT'></a><p>After</p>");
        let view = PageView::paint(html.as_bytes(), 100, 80, 1, &face, &face, &face).unwrap();
        assert_eq!(view.pages(), 4);
        assert_eq!(view.screen_links(0), vec![0]);
        assert_eq!(view.screen_links(2), vec![0]);
        for page in 0..3 {
            let rgb = view.raster_page_rgb(page);
            assert_eq!(&rgb[..3], &[160, 160, 160]);
        }
        assert!(view.commands.iter().any(|command| matches!(command,Command::GlyphRun{layout,..} if (240..265).contains(&layout.y))));
    }

    #[test]
    fn decoded_image_fit_tracks_nested_edges_and_exif_orientation() {
        let face = PageFontAdapter::bundled().unwrap();
        let bytes = include_bytes!("../tests/images/rotated-exif.jpg");
        let image = kobo_image::decode_colour(bytes).unwrap();
        assert_eq!((image.width(), image.height()), (240, 320));
        let uri = format!("data:image/jpeg;base64,{}", test_base64(bytes));
        let html = format!("<!doctype html><style>body{{margin:0}}.outer{{width:100px;padding:10px;border:2px solid black}}.inner{{width:60px}}</style><div class='outer'><div class='inner'><img src='{uri}' alt='ALT'></div></div>");
        let view = PageView::paint(html.as_bytes(), 200, 100, 1, &face, &face, &face).unwrap();
        assert_eq!(view.content_height, 104);
        assert_eq!(view.pages(), 2);
        assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
        let rgb = view.raster_page_rgb(0);
        assert_eq!(
            &rgb[(12 * 200 + 12) * 3..][..3],
            &image.colour().unwrap()[..3]
        );
        if let Ok(path) = std::env::var("COBALT_NESTED_IMAGE_PREVIEW_OUT") {
            std::fs::write(path, kobo_image::encode_png_rgb(200, 100, &rgb).unwrap()).unwrap();
        }
    }

    #[test]
    fn decoded_image_in_zero_width_container_has_no_reserved_height() {
        let face = PageFontAdapter::bundled().unwrap();
        let png = kobo_image::encode_png_rgb(40, 40, &vec![160; 40 * 40 * 3]).unwrap();
        let uri = format!("data:image/png;base64,{}", test_base64(&png));
        let html = format!("<!doctype html><style>body{{margin:0}}div{{width:0}}</style><div><img src='{uri}' alt='ALT'></div>");
        let view = PageView::paint(html.as_bytes(), 100, 80, 1, &face, &face, &face).unwrap();
        assert_eq!(view.content_height, 1);
        assert!(view.raster_page_rgb(0).iter().all(|p| *p == 255));
    }

    #[test]
    fn native_image_large_attributes_do_not_panic_or_wrap_geometry() {
        let face = PageFontAdapter::bundled().unwrap();
        let png = kobo_image::encode_png_rgb(1, 1, &[220, 20, 40]).unwrap();
        let uri = format!("data:image/png;base64,{}", test_base64(&png));
        for (width, height) in [(801, u32::MAX), (u32::MAX, u32::MAX)] {
            let html =
                format!("<!doctype html><img src='{uri}' width='{width}' height='{height}'>");
            let view = PageView::paint(html.as_bytes(), 100, 80, 1, &face, &face, &face).unwrap();
            assert!(view.content_height <= 4200);
            assert_eq!(
                view.images
                    .values()
                    .filter(|(_, image)| image.is_some())
                    .count(),
                1
            );
        }
    }

    #[test]
    fn native_jpeg_variants_decode_and_malformed_payload_falls_back() {
        let face = PageFontAdapter::bundled().unwrap();
        for bytes in [
            include_bytes!("../tests/images/baseline.jpg").as_slice(),
            include_bytes!("../tests/images/cmyk.jpg").as_slice(),
            include_bytes!("../tests/images/grey.jpg").as_slice(),
            include_bytes!("../tests/images/rotated-exif.jpg").as_slice(),
        ] {
            let uri = format!("data:image/jpeg;base64,{}", test_base64(bytes));
            let html = format!("<!doctype html><img src='{uri}' width=80 height=60 alt='JPEG'>");
            let view = PageView::paint(html.as_bytes(), 100, 80, 1, &face, &face, &face).unwrap();
            assert_eq!(
                view.images
                    .values()
                    .filter(|(_, image)| image.is_some())
                    .count(),
                1
            );
            assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
            assert!(view
                .raster_page_rgb(0)
                .chunks_exact(3)
                .any(|p| p != [255, 255, 255]));
        }
        let progressive = include_bytes!("../tests/images/progressive.jpg");
        let uri = format!("data:image/jpeg;base64,{}", test_base64(progressive));
        let html = format!(
            "<!doctype html><img src='{uri}' width=20 height=20 alt='Progressive fallback'>"
        );
        let view = PageView::paint(html.as_bytes(), 100, 80, 1, &face, &face, &face).unwrap();
        // This used to be the unavailable case, with the alt text standing in.
        // The decoder reads progressive files now, so the picture arrives, and
        // what bounds it is the header check every JPEG goes through: source
        // bytes and claimed pixels, both refused before a pixel is allocated.
        assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
        assert_eq!(
            view.images
                .values()
                .filter(|(_, image)| image.is_some())
                .count(),
            1
        );
        let html = br"<!doctype html><img src='data:image/jpeg;base64,AQID' width=20 height=20 alt='Fallback'>";
        let view = PageView::paint(html, 100, 80, 1, &face, &face, &face).unwrap();
        assert_eq!(view.stats.skips.get("native-image-unavailable"), Some(&1));
        assert!(view.images.values().all(|(_, image)| image.is_none()));
        assert!(view.stats.text_blocks_painted > 0);
    }

    #[test]
    fn native_image_compressed_budget_is_shared_across_images() {
        let png = kobo_image::encode_png_rgb(1, 1, &[220, 20, 40]).unwrap();
        let uri = format!("data:image/png;base64,{}", test_base64(&png));
        let html = format!(
            "<!doctype html><img src='{uri}' width=1 height=1><img src='{uri}' width=1 height=1>"
        );
        let tree = parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let mut boxes = BoxTree::from_style(&tree);
        let mut padded = png;
        padded.resize(2 * 1024 * 1024 + 1, 0);
        let uri = format!("data:image/png;base64,{}", test_base64(&padded));
        // Exercise preparation directly: DOM resource-attribute retention
        // has a separate, lower bound and must not be relaxed for this test.
        for node in &mut boxes.boxes {
            if node.kind == kobo_web_document::box_tree::BoxKind::Image {
                node.image.as_mut().unwrap().src_data_uri = Some(uri.clone());
            }
        }
        let mut stats = PartialStats::default();
        let images = crate::page_images::prepare(
            &boxes,
            &mut stats,
            &crate::page_images::External::new(),
            &crate::page_images::Icons::new(),
        );
        assert_eq!(images.len(), 2);
        assert_eq!(
            images.values().filter(|(_, image)| image.is_some()).count(),
            1
        );
        assert_eq!(stats.skips.get("native-image-unavailable"), Some(&1));
    }

    #[test]
    fn native_image_budget_is_aggregate_and_refuses_large_headers() {
        let face = PageFontAdapter::bundled().unwrap();
        for (w, h, count, good, bad) in [(800, 800, 2, 1, 1), (1025, 1024, 1, 0, 1)] {
            let pixels = vec![160; w * h * 3];
            let png = kobo_image::encode_png_rgb(
                u32::try_from(w).unwrap(),
                u32::try_from(h).unwrap(),
                &pixels,
            )
            .unwrap();
            let uri = format!("data:image/png;base64,{}", test_base64(&png));
            let image = format!("<img src='{uri}' width=20 height=20>");
            let html = format!(
                "<!doctype html><style>body{{margin:0}}</style>{}",
                image.repeat(count)
            );
            let view = PageView::paint(html.as_bytes(), 100, 80, 1, &face, &face, &face).unwrap();
            assert_eq!(
                view.images
                    .values()
                    .filter(|(_, image)| image.is_some())
                    .count(),
                good
            );
            assert_eq!(view.stats.skips.get("native-image-unavailable"), Some(&bad));
        }
    }

    #[test]
    fn proof_background_image_pixels() {
        let face = PageFontAdapter::bundled().unwrap();
        let png = kobo_image::encode_png_rgb(
            2,
            2,
            &[220, 20, 40, 20, 100, 220, 20, 100, 220, 220, 20, 40],
        )
        .unwrap();
        let png_uri = format!("data:image/png;base64,{}", test_base64(&png));
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><path d='M0 0L16 0L8 16Z' fill='#006400'/></svg>";
        let svg_uri = format!("data:image/svg+xml;base64,{}", test_base64(svg.as_bytes()));
        let html = format!("<!doctype html><style>body{{margin:0}} div{{width:120px;height:40px;margin:4px;border:0}} .a{{background-image:url('{svg_uri}');background-repeat:repeat-x}} .b{{background-color:#eee;background-image:url({png_uri});background-size:8px 8px;background-position:center}} .c{{background-image:url('{svg_uri}');background-size:40px 40px;background-repeat:no-repeat;background-position:right top}}</style><div class=a>A</div><div class=b>B</div><div class=c>C</div>");
        let view = PageView::paint(html.as_bytes(), 140, 160, 2, &face, &face, &face).unwrap();
        assert_eq!(view.bg_bitmaps.len(), 3, "{:?}", view.stats);
        let rgb = view.raster_page_rgb(0);
        let w = 140 * 2;
        let h = rgb.len() / 3 / w as usize;
        std::fs::write(
            std::env::temp_dir().join("bgproof.png"),
            kobo_image::encode_png_rgb(w, u32::try_from(h).unwrap(), &rgb).unwrap(),
        )
        .unwrap();
        assert!(rgb.chunks_exact(3).any(|p| p == [0, 100, 0]));
        assert!(rgb.chunks_exact(3).any(|p| p == [220, 20, 40]));
    }

    #[test]
    fn fetched_background_svg_and_alpha_png_use_paint_order_and_bounded_inventory() {
        let face = PageFontAdapter::bundled().unwrap();
        let svg=br##"<svg width="16" height="16" xmlns="http://www.w3.org/2000/svg"><path d="M0 0L16 0L16 16L0 16z" fill="#006400"/></svg>"##;
        let mut data = Vec::new();
        let pixel = image::RgbaImage::from_raw(1, 1, vec![255, 0, 0, 128]).unwrap();
        image::DynamicImage::ImageRgba8(pixel)
            .write_to(
                &mut std::io::Cursor::new(&mut data),
                image::ImageFormat::Png,
            )
            .unwrap();
        let html=br"<style>body{margin:0}div{width:30px;height:30px;background-color:#0000ff;background-repeat:no-repeat}.a{background-image:url('/icon.svg')}.b{background-image:url('/alpha.png')}</style><div class=a></div><div class=b></div>";
        let mut external = crate::page_images::External::new();
        external.insert("/icon.svg".into(), svg.to_vec());
        external.insert("/alpha.png".into(), data);
        let view =
            PageView::paint_with_resources(html, &[], &external, 80, 100, 2, &face, &face, &face)
                .unwrap();
        assert_eq!(view.bg_bitmaps.len(), 2);
        let rgb = view.raster_page_rgb(0);
        assert!(rgb.chunks_exact(3).any(|p| p == [0, 100, 0]));
        assert!(rgb.chunks_exact(3).any(|p| p[0] >= 127
            && p[0] <= 129
            && p[1] == 0
            && p[2] >= 126
            && p[2] <= 128));
        let sources = PageView::external_image_sources(
            html,
            &[],
            80,
            &kobo_web_document::Url::parse("https://example.org/page").unwrap(),
            16,
        );
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].0, "/icon.svg");
    }

    #[test]
    fn responsive_inventory_keeps_the_authored_key_and_limits_decoded_pixels() {
        let html = br#"<img style="width:200px" src="/logo" srcset="/logo-large 1024w, /logo-small 500w">
          <img src="/diagram" srcset="/small 320w, /medium 768w, /large 1024w, https://elsewhere.org/x 540w">
          <img src="/photo" srcset="/double 2x">
          <img src="/fallback" srcset="https://elsewhere.org/x 540w, /huge 3000w">"#;
        let base = kobo_web_document::Url::parse("https://example.org/post").unwrap();
        let sources = PageView::external_image_sources(html, &[], 536, &base, 16);
        assert_eq!(sources.len(), 4);
        for ((key, url), (src, expected)) in sources.iter().zip([
            ("/logo", "/logo-small"),
            ("/diagram", "/medium"),
            ("/photo", "/photo"),
            ("/fallback", "/fallback"),
        ]) {
            assert_eq!(key, src);
            assert_eq!(url, &base.join(expected).unwrap());
        }
    }

    #[test]
    fn rejected_external_image_leaves_room_for_the_article() {
        let face = PageFontAdapter::bundled().unwrap();
        let mut external = crate::page_images::External::new();
        let png = kobo_image::encode_png_rgb(1025, 1024, &vec![155; 1025 * 1024 * 3]).unwrap();
        external.insert("/photo".into(), png);
        let html = br#"<a href="/original"><img src="/photo" width="1025" height="1024"></a><p>The article continues here.</p>"#;
        let view =
            PageView::paint_with_resources(html, &[], &external, 536, 600, 1, &face, &face, &face);
        let view = view.unwrap();
        assert_eq!(view.stats.skips.get("native-image-unavailable"), Some(&1));
        assert_eq!(view.pages(), 1);
        assert!(view
            .commands
            .iter()
            .any(|c| matches!(c, Command::GlyphRun{ bounds, .. } if bounds.y < 150)));
        assert!(!view.links.is_empty());
    }

    fn test_base64(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = (u32::from(chunk[0]) << 16)
                | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                | u32::from(*chunk.get(2).unwrap_or(&0));
            for shift in [18, 12] {
                out.push(char::from(A[((n >> shift) & 63) as usize]));
            }
            out.push(if chunk.len() > 1 {
                char::from(A[((n >> 6) & 63) as usize])
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                char::from(A[(n & 63) as usize])
            } else {
                '='
            });
        }
        out
    }

    #[test]
    fn native_cell_wrapper_keeps_link_geometry_without_stacking() {
        let face = PageFontAdapter::bundled().expect("bundled faces");
        let html = br#"<!doctype html><table><tr><td><div><a href="/wrapped">Wrapped link</a></div></td><td>Peer</td></tr></table>"#;
        let view = PageView::paint(html, 536, 724, 2, &face, &face, &face).expect("paint");
        assert_eq!(view.links(), &["/wrapped".to_string()]);
        assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
        assert!(!view
            .stats
            .approximations
            .contains_key("table-stacked-fallback"));
        assert_eq!(view.screen_links(0), vec![0]);
    }

    #[test]
    fn native_caption_and_colspan_keep_links_without_stacking() {
        let face = PageFontAdapter::bundled().expect("bundled faces");
        let html = br#"<!doctype html><table><caption><a href="/caption">Caption link</a></caption><tr><td colspan=2><a href="/span">Spanning link</a></td></tr><tr><td>First</td><td>Second</td></tr></table>"#;
        let view = PageView::paint(html, 536, 724, 2, &face, &face, &face).expect("paint");
        assert_eq!(view.links(), &["/caption".to_string(), "/span".to_string()]);
        assert!(view.stats.skips.is_empty(), "{:?}", view.stats.skips);
        assert!(!view
            .stats
            .approximations
            .contains_key("table-stacked-fallback"));
        assert_eq!(view.stats.text_blocks_painted, 4);
        assert_eq!(view.screen_links(0).len(), 2);
    }

    #[test]
    fn painted_page_collects_link_targets() {
        let face = PageFontAdapter::bundled().expect("bundled faces");
        let html = b"<html><body><p><a href='https://x.invalid/first'>one</a></p>                     <p><a href='https://x.invalid/second'>two</a></p></body></html>";
        let view = PageView::paint(html, 536, 724, 2, &face, &face, &face).expect("paint");
        assert_eq!(
            view.links(),
            &[
                "https://x.invalid/first".to_string(),
                "https://x.invalid/second".to_string()
            ]
        );
        let map = view.tap_map();
        assert!(!map.is_empty());
        let (rect, action) = map.targets[0];
        assert_eq!(view.links()[action], "https://x.invalid/first");
        assert_eq!(map.resolve(rect.x, rect.y), Some(action));
    }

    #[test]
    fn tap_map_resolves_and_refuses_clusters() {
        let map = TapMap::from_commands(&[
            fill(10, 10, 20, 10, Some(0)),
            fill(200, 10, 20, 10, Some(1)),
        ]);
        assert_eq!(map.resolve(15, 15), Some(0));
        assert_eq!(map.resolve(205, 15), Some(1));
        assert_eq!(map.resolve(100, 100), None);
        // Expanded targets overlap between the two links: refuse, so the
        // caller can offer a list rather than guess.
        let dense =
            TapMap::from_commands(&[fill(10, 10, 20, 10, Some(0)), fill(34, 10, 20, 10, Some(1))]);
        assert_eq!(dense.resolve(32, 15), None);
    }

    #[test]
    fn tap_map_ignores_actionless_commands() {
        let map = TapMap::from_commands(&[fill(0, 0, 100, 100, None)]);
        assert!(map.is_empty());
        assert_eq!(map.resolve(5, 5), None);
    }

    #[test]
    fn bundled_page_font_measures_and_rasters() {
        let face = PageFontAdapter::bundled().expect("bundled faces");
        let advance = face.page_advance('A', 16, false, false);
        assert!(advance.is_some_and(|a| a > 0));
        let bitmap = face.page_raster('A', 16, false, false).expect("glyph");
        assert_eq!(
            bitmap.coverage.len(),
            bitmap.width as usize * bitmap.height as usize
        );
        let metrics = face.normal_line_metrics(16, false).expect("metrics");
        assert!(metrics.height > 0 && metrics.baseline > 0);
    }
}

#[cfg(test)]
mod coverage_tests {
    #[test]
    fn reconstruction_has_subpixel_edges_not_repeated_blocks() {
        assert_eq!(super::sample_coverage(&[0, 255], 2, 1, 0, 0), 0);
        assert_eq!(super::sample_coverage(&[0, 255], 2, 1, 64, 0), 64);
        assert_eq!(super::sample_coverage(&[0, 255], 2, 1, 192, 0), 191);
        assert_eq!(super::sample_coverage(&[255], 1, 1, 0, 0), 255);
    }
}

#[cfg(test)]
mod picture_region_tests {
    use super::*;
    #[test]
    fn page_cuts_scale_and_keyboard_crop_keep_links_on_visible_pixels() {
        let view = PageView {
            capture: None,
            faces: None,
            commands: Vec::new(),
            images: std::collections::BTreeMap::default(),
            bg_bitmaps: std::collections::BTreeMap::default(),
            targets: vec![
                (
                    Rect {
                        x: 10,
                        y: 90,
                        width: 30,
                        height: 30,
                    },
                    0,
                ),
                (
                    Rect {
                        x: 70,
                        y: 170,
                        width: 20,
                        height: 20,
                    },
                    1,
                ),
            ],
            links: Vec::new(),
            css_width: 100,
            content_height: 200,
            page_height_css: 100,
            cuts: vec![0, 100],
            scale: 2,
            stats: PartialStats::default(),
        };
        let regions = view.picture_links(1, 400, 200, 400);
        assert_eq!(regions.len(), 1);
        let (r, index) = regions[0];
        assert_eq!(index, 0);
        assert_eq!((r.x, r.y, r.width, r.height), (40, 0, 120, 80));
        let regions = view.picture_links(0, 400, 400, 400);
        assert_eq!(regions.len(), 1);
        assert_eq!((regions[0].0.y, regions[0].0.height), (360, 40));
    }
}

#[cfg(test)]
mod light_scheme_regression {
    use super::*;
    #[test]
    fn page_view_uses_light_scheme_for_embedded_media_rules() {
        let face = PageFontAdapter::bundled().unwrap();
        let view=PageView::paint(b"<!doctype html><style>p{color:red}@media(prefers-color-scheme:dark){p{color:blue}}</style><p>Light page</p>",400,600,1,&face,&face,&face).unwrap();
        assert!(view.commands.iter().any(|command| matches!(
            command,
            Command::GlyphRun {
                color: Rgb(255, 0, 0),
                ..
            }
        )));
        assert!(!view.commands.iter().any(|command| matches!(
            command,
            Command::GlyphRun {
                color: Rgb(0, 0, 255),
                ..
            }
        )));
    }
}

#[cfg(test)]
mod panel_text_tests {
    use super::*;

    #[test]
    fn fractional_zoom_uses_the_fonts_final_pixel_mask() {
        let face = PageFontAdapter::bundled().unwrap();
        let bounds = Rect {
            x: 10,
            y: 5,
            width: 20,
            height: 20,
        };
        let run = kobo_web_document::display_list::TextRun {
            text: "R".into(),
            pens: vec![(0, 0)],
            baseline: 15,
            size: 16,
            bold: false,
            italic: false,
            monospace: false,
        };
        let grid = Grid {
            panel: (100, 100),
            css: (40, 40),
        };
        let mut rgb = vec![255; 100 * 100 * 3];
        assert!(paint_device_text(
            &mut rgb,
            100,
            100,
            &bounds,
            &run,
            grid,
            Rgb(0, 0, 0),
            &[],
            &face
        ));
        let glyph = face
            .session
            .shape("R", 40, false, false)
            .unwrap()
            .remove(0)
            .glyph;
        assert!(glyph.coverage.contains(&255));
        for (index, alpha) in glyph.coverage.iter().enumerate() {
            let x = usize::try_from(25 + glyph.left).unwrap() + index % glyph.width as usize;
            let y = usize::try_from(50 + glyph.top).unwrap() + index / glyph.width as usize;
            assert_eq!(rgb[(y * 100 + x) * 3], 255 - alpha);
        }
    }
}
