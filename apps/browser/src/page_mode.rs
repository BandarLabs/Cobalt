//! Painted pages with a native Reader fallback.
use crate::page_view::{PageFontAdapter, PageView};
use kobo_sdk::keyboard::Keyboard;
use kobo_sdk::{Context, DisplayMetrics, PictureHandle, ScreenBuilder, TilePicture};

/// Bounded app profile: enough slots for common documentation themes, with an independent total cap.
pub(crate) const SHEET_BUDGET: kobo_web_document::SupplyBudget = kobo_web_document::SupplyBudget {
    max_linked_sheets: 16,
    max_sheet_bytes: 512 * 1024,
    max_aggregate_bytes: 4 * 1024 * 1024,
};
pub(crate) const SCROLL_BASE: kobo_sdk::ActionId = kobo_sdk::ActionId(0x7ffd_0000);
pub(crate) const HANDLE: PictureHandle = PictureHandle(0x7fff_0001);

pub(crate) struct PageMode {
    pub(crate) view: PageView,
    pub(crate) encoded_index: Option<Vec<u8>>,
    pub(crate) page: usize,
    pub(crate) metrics: DisplayMetrics,
    viewport: (u32, u32),
    scroll_top: Option<u32>,
    reading_anchor: Option<(usize, usize, u32)>,
}

pub(crate) fn frame(
    title: &str,
    width: u32,
    height: u32,
    page: usize,
    pages: usize,
    address: &str,
    typing: bool,
) -> ScreenBuilder {
    let builder = around(title, page, pages, address, typing);
    let picture = TilePicture::new(HANDLE, width, height);
    if width > 1 {
        // Under a keyboard too, where it is only cut off. In the margins of
        // prose it would be made smaller, which takes the reader longer for
        // each letter than all else on the screen.
        builder.full_bleed_picture(picture, 500)
    } else {
        builder.unframed_picture(picture, 500)
    }
}

/// The same without the page itself.
fn around(title: &str, page: usize, pages: usize, address: &str, typing: bool) -> ScreenBuilder {
    let builder =
        ScreenBuilder::new("browser-painted-page").top_bar(format!("{}/{pages} {title}", page + 1));
    let builder = if typing {
        builder
    } else {
        builder
            .top_bar_action("native-reader", "Reader")
            .top_bar_action("navigate", "Navigate")
    };
    // The transport row comes from the browser's own chrome, which replaces
    // whatever this screen sets here; setting one as well is a bar silently
    // lost to the other.
    builder
        .reading(true)
        .page_turns("previous-page", "next-page")
        .page_position(
            u16::try_from(page.saturating_add(1)).unwrap_or(u16::MAX),
            u16::try_from(pages.max(1)).unwrap_or(u16::MAX),
        )
        .field("edit-address", address, "Search or enter address")
        .field_kind(kobo_sdk::FieldKind::Address)
}

/// How much of a page of this size is seen above a keyboard. For that it is
/// put where it takes what is left and no more.
pub(crate) fn height_over(
    keyboard: &Keyboard,
    (width, height): (u32, u32),
    metrics: &DisplayMetrics,
) -> Option<u32> {
    let bars =
        around("", 0, 1, "", true).unframed_picture(TilePicture::new(HANDLE, width, height), 500);
    let preview =
        crate::browser_chrome::address_keys(crate::browser_chrome::toolbar(bars, 100, true), false)
            .keyboard(keyboard, "Go")
            .build();
    height_on(&preview, metrics)
}

/// What the runtime draws around a screen. A page that is read has no strip
/// with the clock above it, and measured with one it ended short of the bar.
pub(crate) fn drawn_around(screen: &kobo_sdk::Screen) -> kobo_ui::Chrome {
    if screen.reading {
        kobo_ui::Chrome::for_screen(screen, false, None)
    } else {
        kobo_ui::Chrome::measuring(true)
    }
}

/// How high the page is on a screen.
pub(crate) fn height_on(screen: &kobo_sdk::Screen, metrics: &DisplayMetrics) -> Option<u32> {
    let layout = screen.layout_with(metrics, &drawn_around(screen));
    let mut all = layout.nodes.iter();
    let page = all.find(|n| matches!(n.kind, kobo_ui::LayoutKind::Picture(HANDLE)))?;
    u32::try_from(page.rect.height).ok()
}

// A page border or a solid banner can survive a bad CSS layout while
// every word and image ends up off screen. Check the existing first raster
// for detail within rows before replacing the readable document.
fn has_page_detail(rgb: &[u8], width: u32) -> bool {
    let row_bytes = width as usize * 3;
    if row_bytes < 24 {
        return true;
    }
    let required_rows = (rgb.len() / row_bytes / 100).clamp(4, 12);
    rgb.chunks_exact(row_bytes)
        .filter(|row| {
            row.chunks_exact(3)
                .zip(row[3..].chunks_exact(3))
                .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8))
                .take(5)
                .count()
                >= 5
        })
        .take(required_rows)
        .count()
        >= required_rows
}

// A solid diagram may have only one or two horizontal transitions.
// Require a sustained interior run, contrast within the same row and
// a bounded width. A full-width banner or page border is insufficient.
fn has_figure(rgb: &[u8], width: u32) -> bool {
    let w = width as usize;
    if w < 16 {
        return false;
    }
    let edge = (w / 50).max(2);
    let mut rows = 0;
    for row in rgb.chunks_exact(w * 3) {
        let mut span = 0;
        let mut largest = 0;
        let mut light = false;
        for pixel in row[edge * 3..(w - edge) * 3].chunks_exact(3) {
            if pixel.iter().all(|&channel| channel >= 240) {
                light = true;
                span = 0;
            } else {
                span += 1;
                largest = largest.max(span);
            }
        }
        if light && largest >= 8 && largest < w * 9 / 10 {
            rows += 1;
            if rows >= 8 {
                return true;
            }
        } else {
            rows = 0;
        }
    }
    false
}

#[test]
fn solid_figures_have_visible_area_even_without_text() {
    let mut pixels = vec![255; 64 * 64 * 3];
    for row in pixels.chunks_exact_mut(64 * 3).take(16) {
        row[..16 * 3].fill(0);
    }
    assert!(!has_page_detail(&pixels, 64));
    assert!(has_figure(&pixels, 64));
    assert!(!has_figure(&[0; 64 * 64 * 3], 64));
}
#[test]
fn a_border_and_banner_alone_do_not_make_a_readable_screen() {
    let mut pixels = vec![255; 30 * 30 * 3];
    pixels[..270].fill(80);
    for row in pixels.chunks_exact_mut(90) {
        row[..3].fill(0);
        row[87..].fill(0);
    }
    assert!(!has_page_detail(&pixels, 30));
    assert!(!has_figure(&pixels, 30));
    for row in pixels.chunks_exact_mut(90).skip(10).take(6) {
        row[12..21].fill(0);
        row[30..39].fill(0);
    }
    assert!(has_page_detail(&pixels, 30));
}

impl PageMode {
    pub(crate) fn build(bytes: &[u8], title: &str, metrics: &DisplayMetrics) -> Option<Self> {
        Self::build_zoom(bytes, title, metrics, 100)
    }

    pub(crate) fn build_zoom(
        bytes: &[u8],
        title: &str,
        metrics: &DisplayMetrics,
        zoom: u16,
    ) -> Option<Self> {
        Self::build_zoom_with_sheets(bytes, &[], title, metrics, zoom)
    }

    /// Keep the rightmost text and links clear of the scroll thumb. The
    /// picture itself remains full bleed, so the host never rescales it.
    fn page_width(metrics: &DisplayMetrics) -> Option<u32> {
        let panel = u32::try_from(metrics.width).ok()?;
        let margin = u32::try_from(metrics.screen_margin()).ok()?;
        let rail = (margin / 5).max(3);
        panel
            .checked_sub(rail + rail / 2 + 4)
            .map(|w| w & !1)
            .filter(|&w| w > 0)
    }

    fn content_width(&self) -> u32 {
        if self.view.is_capture() {
            self.viewport.0
        } else {
            Self::page_width(&self.metrics)
                .unwrap_or(self.viewport.0)
                .min(self.viewport.0)
        }
    }

    /// CSS pixel width the painter uses at `zoom`; the sheet census must be evaluated at exactly this width.
    pub(crate) fn css_width(metrics: &DisplayMetrics, zoom: u16) -> Option<u32> {
        let room_width = Self::page_width(metrics)?;
        (zoom != 0).then(|| room_width * 100 / u32::from(zoom) / 2)
    }

    /// The external stylesheet links the painter will index for `bytes` at `zoom`: same normalised document, same
    /// light-scheme profile and same width as [`Self::build_zoom_with_sheets`]. Feed this to `SheetSupply::begin`
    /// and pass the Ready bodies back, unchanged and in order.
    pub(crate) fn sheet_census(
        bytes: &[u8],
        url: &kobo_web_document::Url,
        metrics: &DisplayMetrics,
        zoom: u16,
    ) -> Option<kobo_web_document::style_tree::HostSheetLinks> {
        let width = Self::css_width(metrics, zoom)?;
        let media = kobo_web_document::MediaContext::new(width)
            .map(kobo_web_document::MediaContext::with_light_scheme);
        let ((normalised, _), _, _) =
            kobo_web_document::basic_page::normalize_for_basic_full(bytes, 800);
        let limits = kobo_web_document::Limits {
            max_input_bytes: 8 * 1024 * 1024,
            ..kobo_web_document::Limits::DEFAULT
        };
        Some(kobo_web_document::host_stylesheet_links(
            &normalised,
            url,
            &limits,
            media,
        ))
    }

    pub(crate) fn build_zoom_with_sheets(
        bytes: &[u8],
        sheets: &[Vec<u8>],
        title: &str,
        metrics: &DisplayMetrics,
        zoom: u16,
    ) -> Option<Self> {
        Self::build_zoom_with_resources(
            bytes,
            sheets,
            &crate::page_images::External::new(),
            title,
            metrics,
            zoom,
        )
    }

    /// External image sources the painter can use for `bytes`, as `(authored src, address)` pairs, evaluated with
    /// the same sheets and width as the paint.
    pub(crate) fn external_image_sources(
        bytes: &[u8],
        sheets: &[Vec<u8>],
        url: &kobo_web_document::Url,
        metrics: &DisplayMetrics,
        zoom: u16,
    ) -> Vec<(String, kobo_web_document::Url)> {
        let Some(width) = Self::css_width(metrics, zoom) else {
            return Vec::new();
        };
        PageView::external_image_sources(
            bytes,
            sheets,
            width,
            url,
            crate::image_supply::MAX_IMAGES + 8,
        )
    }

    pub(crate) fn viewport(metrics: &DisplayMetrics, title: &str, zoom: u16) -> Option<(u32, u32)> {
        let width = u32::try_from(metrics.width).ok()?;
        let height = u32::try_from(metrics.height).ok()?;
        // Measure actual chrome, never subtract remembered toolbar dimensions.
        // A painted page has a scroll bar beside it. Without one, room would be
        // set aside for a page number that is never there.
        let placeholder = crate::browser_chrome::toolbar(
            frame(title, width, height, 0, 2, "", false).browser_scrollbar(0),
            zoom,
            false,
        )
        .build();
        // Full bleed removes horizontal margins, but the last line and its
        // links must remain above the transport controls.
        let layout = placeholder.layout_with(metrics, &drawn_around(&placeholder));
        let picture = layout
            .nodes
            .iter()
            .find(|node| matches!(node.kind, kobo_ui::LayoutKind::Picture(HANDLE)))?
            .rect;
        let room_height = u32::try_from(
            picture
                .height
                .min(layout.content.y + layout.content.height - picture.y),
        )
        .ok()?;
        let room_width = u32::try_from(metrics.width).ok()?;
        // Match the two-device-pixel text grid and bound the temporary RGB raster.
        let room_height = room_height & !1;
        if u64::from(room_width) * u64::from(room_height) > 3 * 1024 * 1024 {
            return None;
        }
        Some((room_width, room_height))
    }

    pub(crate) fn captured(view: PageView, metrics: DisplayMetrics, encoded: &[u8]) -> Self {
        Self {
            viewport: view.screen_device_px(),
            encoded_index: (view.links().len() >= 8).then(|| encoded.to_vec()),
            view,
            page: 0,
            metrics,
            scroll_top: None,
            reading_anchor: None,
        }
    }

    pub(crate) fn build_zoom_with_resources(
        bytes: &[u8],
        sheets: &[Vec<u8>],
        external: &crate::page_images::External,
        title: &str,
        metrics: &DisplayMetrics,
        zoom: u16,
    ) -> Option<Self> {
        let (room_width, room_height) = Self::viewport(metrics, title, zoom)?;
        #[cfg(debug_assertions)]
        let profile_start = std::time::Instant::now();
        let face = PageFontAdapter::for_page(bytes)?;
        let mono = PageFontAdapter::monospace()?;
        let mut view = PageView::paint_with_resources(
            bytes,
            sheets,
            external,
            Self::css_width(metrics, zoom)?,
            room_height * 100 / u32::from(zoom) / 2,
            2,
            &face,
            &face,
            &mono,
        )
        .ok()?;
        #[cfg(debug_assertions)]
        if std::env::var_os("KOBO_SIM_FONT_PHASE").is_some() {
            eprintln!("page-font-paint-us={}", profile_start.elapsed().as_micros());
        }
        view.faces = Some([face, mono]);
        if view.falls_back_to_reader() {
            return None;
        }
        Some(Self {
            view,
            page: 0,
            metrics: *metrics,
            viewport: (room_width, room_height),
            encoded_index: None,
            scroll_top: None,
            reading_anchor: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn top_for_test(&self) -> u32 {
        self.top()
    }
    #[cfg(test)]
    pub(crate) fn is_window_for_test(&self) -> bool {
        self.scroll_top.is_some()
    }
    pub(crate) fn scroll_position(&self) -> u32 {
        self.top()
    }
    pub(crate) fn reading_anchor(&self) -> Option<(usize, usize, u32)> {
        self.reading_anchor
            .or_else(|| self.view.reading_anchor(self.top()))
    }
    pub(crate) fn restore_anchor(&mut self, anchor: (usize, usize, u32)) {
        if let Some(top) = self.view.anchor_top(anchor) {
            self.restore_scroll(top);
            self.reading_anchor = Some(anchor);
        }
    }
    pub(crate) fn restore_scroll(&mut self, top: u32) {
        self.reading_anchor = None;
        // The last paginated screen may be shorter than the viewport. Its
        // exact cut is valid even beyond the continuous scrolling limit.
        let page = self.view.page_at(top);
        if self.view.page_top(page) == top {
            self.turn_to(page);
            return;
        }
        let top = top.min(self.view.max_scroll());
        self.page = self.view.page_at(top);
        // A page-button boundary must use its complete-line pagination again,
        // rather than a continuous window exposing a clipped next line.
        self.scroll_top = (top != self.view.page_top(self.page)).then_some(top);
    }
    fn top(&self) -> u32 {
        self.scroll_top
            .unwrap_or_else(|| self.view.page_top(self.page))
    }
    fn bottom(&self) -> u32 {
        self.top().saturating_add(self.view.viewport_height())
    }
    pub(crate) fn visible_links(&self) -> Vec<usize> {
        if self.scroll_top.is_some() {
            self.view.window_screen_links(self.top(), self.bottom())
        } else {
            self.view.screen_links(self.page)
        }
    }
    pub(crate) fn turn_to(&mut self, page: usize) {
        self.page = page.min(self.view.pages().saturating_sub(1));
        self.scroll_top = None;
        self.reading_anchor = None;
    }
    pub(crate) fn scroll(&mut self, amount: i32) {
        self.reading_anchor = None;
        let delta = i64::from(amount) * i64::from(self.view.viewport_height()) / 100;
        let top = u32::try_from(i64::from(self.top()) + delta)
            .unwrap_or(if delta < 0 { 0 } else { u32::MAX })
            .min(self.view.max_scroll());
        self.scroll_top = Some(top);
        self.page = self.view.page_at(top);
    }
    fn visible_height(&self, keyboard: Option<&Keyboard>) -> u32 {
        let (_, height) = self.viewport;
        let Some(keyboard) = keyboard else {
            return height;
        };
        height_over(keyboard, self.viewport, &self.metrics).map_or(1, |room| {
            if self.scroll_top.is_some() {
                return room.min(height).max(1);
            }
            self.view.preview_height(
                self.page,
                room.min(height) * self.view.screen_device_px().1 / height,
            ) * height
                / self.view.screen_device_px().1
        })
    }

    pub(crate) fn screen(
        &self,
        title: &str,
        address: &str,
        keyboard: Option<&Keyboard>,
        resolve: impl Fn(usize) -> Option<kobo_sdk::ActionId>,
    ) -> ScreenBuilder {
        let (width, _) = self.viewport;
        let height = self.visible_height(keyboard);
        let content_width = self.content_width();
        let regions = if self.scroll_top.is_some() {
            self.view.window_links(
                self.top(),
                self.bottom(),
                content_width,
                height,
                self.viewport.1,
            )
        } else {
            self.view
                .picture_links(self.page, content_width, height, self.viewport.1)
        };
        let mut links: Vec<_> = regions
            .into_iter()
            .filter_map(|(mut region, index)| {
                region.action = resolve(index)?;
                Some(region)
            })
            .collect();
        pad_link_targets(
            &mut links,
            content_width,
            height,
            self.metrics.pixels_per_inch,
        );
        let screen = frame(
            title,
            width,
            height,
            self.page,
            self.view.pages(),
            address,
            keyboard.is_some(),
        );
        screen.picture_links(links)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "luminance weights sum to 256 before the eight-bit shift"
    )]
    pub(crate) fn publish(
        &self,
        context: &mut Context,
        colour: bool,
        keyboard: Option<&Keyboard>,
    ) -> bool {
        let (width, _) = self.viewport;
        // Raster glyphs once at their final size. Cropping for the keyboard
        // must preserve the same baselines and link coordinates.
        let height = self.visible_height(keyboard);
        let bottom = if self.scroll_top.is_some() {
            self.bottom()
        } else {
            self.view.page_bottom(self.page)
        };
        let mut source =
            self.view
                .raster_content(self.top(), bottom, self.viewport, self.content_width());
        if self.top() == 0 && keyboard.is_none() {
            // A footer or floating promotion at the bottom of an otherwise
            // empty first screen must not hide the readable document.
            let rows = if self.view.pages() > 1 {
                height * 3 / 4
            } else {
                height
            };
            let visible = &source[..rows as usize * width as usize * 3];
            // A skip link or menu glyph at the top is not article content.
            // Retain Reader if the rest of the opening viewport is empty.
            let body_start = (rows / 3) as usize * width as usize * 3;
            if self.view.pages() > 2 && !has_page_detail(&visible[body_start..], width) {
                return false;
            }
            if !(has_page_detail(visible, width)
                || (self.view.pages() == 1
                    && self.view.stats().text_blocks_painted == 0
                    && has_figure(visible, width)))
            {
                return false;
            }
        }
        source.truncate(width as usize * height as usize * 3);
        if colour && source.len() <= kobo_sdk::MAX_PICTURE_BYTES {
            context
                .put_colour_picture(HANDLE, width, height, source)
                .is_some()
        } else {
            let pixels = source
                .chunks_exact(3)
                .map(|p| {
                    ((u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29 + 128)
                        >> 8) as u8
                })
                .collect();
            context.put_picture(HANDLE, width, height, pixels).is_some()
        }
    }
}

/// Give a finger a little space around each painted run. Stop halfway to
/// another destination so padding never steals an exact hit. The page-turn
/// zones still own the empty margins.
pub(crate) fn pad_link_targets(
    links: &mut [kobo_sdk::PictureLink],
    width: u32,
    height: u32,
    ppi: i32,
) {
    let pad = u32::try_from(ppi).unwrap_or(0).min(600) / 16;
    let original = links.to_vec();
    for link in links {
        let (x, y) = (link.x, link.y);
        let (right, bottom) = (x + link.width, y + link.height);
        let mut left = x.saturating_sub(pad);
        let mut top = y.saturating_sub(pad);
        let mut end = right.saturating_add(pad).min(width);
        let mut base = bottom.saturating_add(pad).min(height);
        for other in &original {
            if other.action == link.action {
                continue;
            }
            let ox = other.x + other.width;
            let oy = other.y + other.height;
            // Separate different lines vertically, neighbouring words horizontally.
            if oy <= y {
                top = top.max(y - (y - oy) / 2);
            } else if bottom <= other.y {
                base = base.min(bottom + (other.y - bottom) / 2);
            } else if ox <= x {
                left = left.max(x - (x - ox) / 2);
            } else if right <= other.x {
                end = end.min(right + (other.x - right) / 2);
            }
        }
        link.x = left;
        link.y = top;
        link.width = end - left;
        link.height = base - top;
    }
}

#[test]
fn close_links_share_space_without_stealing_neighbouring_taps() {
    let rect = |id, x, y| kobo_sdk::PictureLink {
        action: kobo_sdk::ActionId(id),
        x,
        y,
        width: 50,
        height: 20,
    };
    let mut links = [
        rect(1, 0, 0),
        rect(2, 60, 0),
        rect(3, 0, 26),
        rect(3, 0, 52),
    ];
    pad_link_targets(&mut links, 120, 74, 300);
    let hit = |x, y| {
        links
            .iter()
            .find(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            .map(|r| r.action.0)
    };
    assert!(links.iter().all(|r| r.fits((120, 74))));
    assert_eq!(hit(54, 5), Some(1));
    assert_eq!(hit(55, 5), Some(2));
    assert_eq!(hit(12, 22), Some(1));
    assert_eq!(hit(12, 23), Some(3));
    assert_eq!(hit(12, 49), Some(3));
    assert_eq!(hit(115, 72), None);
}

/// The styled path builds a second tree and measures the entire column on
/// every resource pass. Keep long documents on the incremental reader path.
pub(crate) fn retain_source(
    bytes: &[u8],
    document: &kobo_web_document::Document,
) -> Option<Vec<u8>> {
    use kobo_web_document::Warning;
    let clipped = document.warnings.iter().any(|warning| {
        matches!(
            warning,
            Warning::InputTruncated
                | Warning::TooManyNodes
                | Warning::TextTruncated
                | Warning::TooManyBlocks
                | Warning::TooManyLinks
        )
    });
    (bytes.len() <= 512 * 1024 && document.links.len() < 2000 && !clipped).then(|| bytes.to_vec())
}

#[test]
fn reading_a_large_or_truncated_document_never_retains_a_second_layout() {
    let mut doc = kobo_web_document::Document::default();
    assert!(retain_source(b"<p>Page</p>", &doc).is_some());
    assert!(retain_source(&vec![0; 512 * 1024 + 1], &doc).is_none());
    doc.warnings.push(kobo_web_document::Warning::TooManyLinks);
    assert!(retain_source(b"clipped", &doc).is_none());
}

#[cfg(test)]
mod sheet_supply_plumbing_tests {
    use super::*;
    use kobo_web_document::Url;

    const PAGE: &[u8] = b"<!DOCTYPE html><html><head><title>t</title>\
<link rel=\"stylesheet\" href=\"https://example.test/a.css\">\
<link rel=\"stylesheet\" media=\"(prefers-color-scheme: dark)\" href=\"https://example.test/dark.css\">\
<link rel=\"stylesheet\" href=\"https://example.test/b.css\"></head>\
<body><h1>Head</h1><p>one two three</p></body></html>";

    fn metrics() -> DisplayMetrics {
        kobo_ui::CLARA_BW_METRICS
    }

    #[test]
    #[ignore = "manual interleaved cached/uncached font cost probe"]
    fn interleaved_mono_cache_probe() {
        use std::time::Instant;
        let html = b"<!doctype html><h1>External stylesheet journey</h1><p>Readable before delayed styles.</p><a href=/next>Next page</a>";
        // Warm once, separately reported by the first-construction test.
        let _ = PageFontAdapter::monospace().unwrap();
        for rep in 0..5 {
            for cached in if rep % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            } {
                let face = PageFontAdapter::bundled().unwrap();
                let start = Instant::now();
                let mono = if cached {
                    PageFontAdapter::monospace()
                } else {
                    PageFontAdapter::monospace_uncached()
                }
                .unwrap();
                let construct_us = start.elapsed().as_micros();
                let start = Instant::now();
                let view = PageView::paint_with_sheets(html, &[], 489, 524, 2, &face, &face, &mono)
                    .unwrap();
                eprintln!("CACHE rep={rep} cached={cached} construct_us={construct_us} paint_us={} scroll={}",start.elapsed().as_micros(),view.max_scroll());
            }
        }
    }

    #[test]
    #[ignore = "manual interleaved construction/paint cost probe"]
    fn interleaved_font_phase_probe() {
        use std::time::Instant;
        let html = b"<!doctype html><title>Delayed styles</title><link rel=stylesheet href=/sheet0.css><link rel=stylesheet href=/sheet1.css><link rel=stylesheet href=/sheet2.css><link rel=stylesheet href=/sheet3.css><link rel=stylesheet href=/sheet4.css><h1>External stylesheet journey</h1><p>Readable before delayed styles.</p><a href=/next>Next page</a>";
        let sheets = vec![
            b"h1{color:red;font-size:36px}".to_vec(),
            b"p{color:blue;margin-top:70px}".to_vec(),
            b"h1{margin-bottom:2px}".to_vec(),
            b"h1{margin-bottom:3px}".to_vec(),
            b"h1{margin-bottom:4px}".to_vec(),
        ];
        for rep in 0..5 {
            for real_mono in if rep % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            } {
                let start = Instant::now();
                let face = PageFontAdapter::bundled().unwrap();
                let bundled_us = start.elapsed().as_micros();
                let start = Instant::now();
                let mono = real_mono.then(|| PageFontAdapter::monospace_uncached().unwrap());
                let mono_us = start.elapsed().as_micros();
                let start = Instant::now();
                let view = PageView::paint_with_sheets(
                    html,
                    &sheets,
                    489,
                    524,
                    2,
                    &face,
                    &face,
                    mono.as_ref().unwrap_or(&face),
                )
                .unwrap();
                eprintln!("PHASE rep={rep} mono={real_mono} bundled_us={bundled_us} mono_us={mono_us} paint_us={} height={}", start.elapsed().as_micros(),view.max_scroll());
            }
        }
    }

    #[test]
    fn census_matches_the_painter_width_and_skips_dark_scheme_links() {
        let url = Url::parse("https://example.test/p.html").unwrap();
        let census = PageMode::sheet_census(PAGE, &url, &metrics(), 100).expect("census");
        assert!(census.complete);
        assert_eq!(census.unknown_media, 0);
        let hosts: Vec<String> = census
            .links
            .iter()
            .map(|l| l.as_ref().unwrap().to_string())
            .collect();
        assert_eq!(
            hosts,
            ["https://example.test/a.css", "https://example.test/b.css"]
        );
        assert_eq!(census.link_takes_host_slot, [true, false, true]);
        assert!(PageMode::css_width(&metrics(), 0).is_none());
        let (half, full) = (
            PageMode::css_width(&metrics(), 200).unwrap() * 2,
            PageMode::css_width(&metrics(), 100).unwrap(),
        );
        assert!(half.abs_diff(full) <= 1, "{half} vs {full}");
    }

    #[test]
    fn supplied_sheets_change_the_painted_page_and_mismatched_counts_do_not_panic() {
        kobo_text::install(kobo_ui::CLARA_BW_METRICS).expect("fonts");
        let face = PageFontAdapter::bundled().expect("bundled font");
        assert!(
            PageView::paint(PAGE, 400, 100, 2, &face, &face, &face).is_err(),
            "missing CSS must not trigger a doomed full layout"
        );
        let plain = PageView::paint_with_sheets(
            PAGE,
            &[Vec::new(), Vec::new()],
            400,
            100,
            2,
            &face,
            &face,
            &face,
        )
        .expect("plain");
        let tall = b"h1{margin-top:200px;font-size:40px} p{margin:80px 0}".to_vec();
        let styled = PageView::paint_with_sheets(
            PAGE,
            &[tall.clone(), b"p{color:red}".to_vec()],
            400,
            100,
            2,
            &face,
            &face,
            &face,
        )
        .expect("styled");
        assert!(
            styled.max_scroll() > plain.max_scroll(),
            "{} vs {}",
            styled.max_scroll(),
            plain.max_scroll()
        );
        // The host owes exactly census.links.len() bodies; a wrong count is refused by the engine, never a panic.
        let _ = PageView::paint_with_sheets(PAGE, &[tall], 400, 100, 2, &face, &face, &face);
    }
}

#[test]
fn zoom_publishes_the_whole_panel_without_stretching_a_shorter_picture() {
    let metrics = kobo_ui::CLARA_BW_METRICS;
    kobo_text::install(metrics).unwrap();
    let html = b"<h1>Reading</h1><p>Text with a <a href='/next'>link</a>.</p>";
    let runner = kobo_sdk::AppRunner::with_metrics(crate::Browser::default(), metrics);
    for zoom in [75, 100, 125, 150, 175, 200] {
        let mode = PageMode::build_zoom(html, "Zoom", &metrics, zoom).unwrap();
        let mut context = runner.context();
        assert!(mode.publish(&mut context, false, None));
        let commands = context.take_commands();
        let (width, height) = mode.viewport;
        assert!(
            commands.iter().any(|command| matches!(command,
                kobo_sdk::Command::PutPicture { handle: HANDLE, width: w, height: h, pixels, .. }
                if (*w, *h) == (width, height) && pixels.len() == width as usize * height as usize
            )),
            "incomplete raster at {zoom}%"
        );
    }
}

#[test]
fn native_page_keeps_right_aligned_ink_and_links_out_of_the_scrollbar() {
    let metrics = kobo_ui::CLARA_BW_METRICS;
    kobo_text::install(metrics).unwrap();
    let html=br#"<!doctype html><style>body{margin:0;text-align:right;background:#ddd}div{height:1800px}</style><a href="/about">About</a><div></div>"#;
    for zoom in [75, 100, 125, 200] {
        let mode = PageMode::build_zoom(html, "Page", &metrics, zoom).unwrap();
        let (width, height) = mode.viewport;
        let room = mode.content_width();
        assert!(width - room >= 13 && width - room < 32);
        let rgb = mode
            .view
            .raster_content(mode.top(), mode.bottom(), mode.viewport, room);
        assert!(rgb
            .chunks_exact(3 * width as usize)
            .all(|row| row[3 * room as usize..].iter().all(|&v| v == 255)));
        let links = mode.view.picture_links(0, room, height, height);
        assert!(!links.is_empty());
        assert!(
            links.iter().all(|(region, id)| *id == 0
                && region.x + region.width <= room
                && region.x > room / 2),
            "{links:?}"
        );
    }
}
