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
    pub(crate) page: usize,
    pub(crate) metrics: DisplayMetrics,
    viewport: (u32, u32),
    scroll_top: Option<u32>,
    reading_anchor: Option<(usize, usize, u32)>,
}

fn frame(
    title: &str,
    width: u32,
    height: u32,
    page: usize,
    pages: usize,
    address: &str,
    typing: bool,
) -> ScreenBuilder {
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
    let builder = builder
        .reading(true)
        .page_turns("previous-page", "next-page")
        .page_position(
            u16::try_from(page.saturating_add(1)).unwrap_or(u16::MAX),
            u16::try_from(pages.max(1)).unwrap_or(u16::MAX),
        )
        .field("edit-address", address, "Search or enter address")
        .field_kind(kobo_sdk::FieldKind::Address);
    let picture = TilePicture::new(HANDLE, width, height);
    if width > 1 && !typing {
        builder.full_bleed_picture(picture, 500)
    } else {
        builder.unframed_picture(picture, 500)
    }
}

// A page border or a solid banner can survive a bad CSS layout while
// every word and image ends up off screen. Check the existing first raster
// for detail within rows before replacing the readable document.
fn has_page_detail(rgb: &[u8], width: u32) -> bool {
    let row_bytes = width as usize * 3;
    if row_bytes < 24 {
        return true;
    }
    rgb.chunks_exact(row_bytes)
        .filter(|row| {
            row.chunks_exact(3)
                .zip(row[3..].chunks_exact(3))
                .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8))
                .take(5)
                .count()
                >= 5
        })
        .take(4)
        .count()
        >= 4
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

    /// CSS pixel width the painter uses at `zoom`; the sheet census must be evaluated at exactly this width.
    pub(crate) fn css_width(metrics: &DisplayMetrics, zoom: u16) -> Option<u32> {
        let room_width = u32::try_from(metrics.width).ok()?;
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

    pub(crate) fn build_zoom_with_resources(
        bytes: &[u8],
        sheets: &[Vec<u8>],
        external: &crate::page_images::External,
        title: &str,
        metrics: &DisplayMetrics,
        zoom: u16,
    ) -> Option<Self> {
        let width = u32::try_from(metrics.width).ok()?;
        let height = u32::try_from(metrics.height).ok()?;
        // Measure actual chrome, never subtract remembered toolbar dimensions.
        let placeholder = crate::browser_chrome::toolbar(
            frame(title, width, height, 0, 2, "", false),
            zoom,
            false,
        )
        .build();
        // Full bleed removes horizontal margins, but the last line and its
        // links must remain above the page indicator and transport controls.
        let layout = placeholder.layout_with(metrics, &kobo_ui::Chrome::measuring(true));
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
        #[cfg(debug_assertions)]
        let profile_start = std::time::Instant::now();
        let face = PageFontAdapter::bundled()?;
        let mono = PageFontAdapter::monospace()?;
        let mut view = PageView::paint_with_resources(
            bytes,
            sheets,
            external,
            room_width * 100 / u32::from(zoom) / 2,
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
        let (width, height) = self.viewport;
        let Some(keyboard) = keyboard else {
            return height;
        };
        let preview = crate::browser_chrome::address_keys(crate::browser_chrome::toolbar(
            frame("", width, height, 0, 1, "", true),
            100,
            true,
        ))
        .keyboard(keyboard, "Go")
        .build();
        kobo_web_layout::picture_box(&preview, &self.metrics, HANDLE).map_or(1, |(_, room)| {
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
        let regions = if self.scroll_top.is_some() {
            self.view
                .window_links(self.top(), self.bottom(), width, height, self.viewport.1)
        } else {
            self.view
                .picture_links(self.page, width, height, self.viewport.1)
        };
        let links: Vec<_> = regions
            .into_iter()
            .filter_map(|(mut region, index)| {
                region.action = resolve(index)?;
                Some(region)
            })
            .collect();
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
        let (source_width, source_height) = self.view.screen_device_px();
        // Never ask the raster for rows it does not have. The room is a whole
        // number of device pixels and the page slice is a whole number of CSS
        // pixels, so at some zooms the slice is a row short of the room; the
        // picture is then drawn a row short, and what it does draw is a
        // byte-for-byte copy rather than a resampled one.
        let height = self.visible_height(keyboard).min(source_height);
        let colour = colour
            && u64::from(width) * u64::from(height) * 3 <= kobo_sdk::MAX_PICTURE_BYTES as u64;
        let source = if self.scroll_top.is_some() {
            self.view.raster_window_rgb(self.top(), self.bottom())
        } else {
            self.view.raster_page_rgb(self.page)
        };
        if self.top() == 0 && keyboard.is_none() && !has_page_detail(&source, source_width) {
            return false;
        }
        // Exact-width transfer is what happens at 100% zoom, and it is a
        // copy: the raster already has the pixel grid the panel wants, and
        // resampling it would only blur the text. A picture shorter than the
        // raster (the keyboard takes rows off the bottom) is the top of it,
        // cropped, for the same reason -- a squeezed page is unreadable text,
        // not a smaller one.
        if source_width == width {
            let end = (width as usize) * (height as usize) * 3;
            let Some(rows) = source.get(..end) else {
                return false;
            };
            return if colour {
                context
                    .put_colour_picture(HANDLE, width, height, rows.to_vec())
                    .is_some()
            } else {
                context
                    .put_picture(
                        HANDLE,
                        width,
                        height,
                        rows.chunks_exact(3)
                            .map(|p| {
                                ((u32::from(p[0]) * 77
                                    + u32::from(p[1]) * 150
                                    + u32::from(p[2]) * 29
                                    + 128)
                                    >> 8) as u8
                            })
                            .collect(),
                    )
                    .is_some()
            };
        }
        let mut pixels =
            Vec::with_capacity(width as usize * height as usize * if colour { 3 } else { 1 });
        for y in 0..height {
            for x in 0..width {
                let rgb = sample_rgb(
                    &source,
                    source_width,
                    source_height,
                    x,
                    y,
                    width,
                    self.viewport.1,
                );
                if colour {
                    pixels.extend_from_slice(&rgb);
                } else {
                    pixels.push(
                        ((u32::from(rgb[0]) * 77
                            + u32::from(rgb[1]) * 150
                            + u32::from(rgb[2]) * 29
                            + 128)
                            >> 8) as u8,
                    );
                }
            }
        }
        if colour {
            context
                .put_colour_picture(HANDLE, width, height, pixels)
                .is_some()
        } else {
            context.put_picture(HANDLE, width, height, pixels).is_some()
        }
    }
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

/// Pixel-centred bilinear reconstruction. Identity sampling remains byte exact.
#[expect(
    clippy::cast_possible_truncation,
    reason = "interpolation is a weighted average of bytes"
)]
fn sample_rgb(source: &[u8], sw: u32, sh: u32, x: u32, y: u32, dw: u32, dh: u32) -> [u8; 3] {
    fn axis(at: u32, source: u32, dest: u32) -> (usize, usize, u64) {
        let position = ((u64::from(at) * 2 + 1) * u64::from(source) * 256 / u64::from(dest))
            .saturating_sub(256);
        let left = (position / 512).min(u64::from(source - 1));
        (
            usize::try_from(left).expect("bounded by source"),
            usize::try_from((left + 1).min(u64::from(source - 1))).expect("bounded by source"),
            position % 512,
        )
    }
    let (x0, x1, fx) = axis(x, sw, dw);
    let (y0, y1, fy) = axis(y, sh, dh);
    let pixel = |x: usize, y: usize, c: usize| u64::from(source[(y * sw as usize + x) * 3 + c]);
    let mut result = [0; 3];
    for (c, out) in result.iter_mut().enumerate() {
        let top = pixel(x0, y0, c) * (512 - fx) + pixel(x1, y0, c) * fx;
        let bottom = pixel(x0, y1, c) * (512 - fx) + pixel(x1, y1, c) * fx;
        *out = ((top * (512 - fy) + bottom * fy + 131_072) / 262_144) as u8;
    }
    result
}

#[cfg(test)]
mod sampling_tests {
    use super::sample_rgb;
    #[test]
    fn zoom_sampling_interpolates_without_changing_identity() {
        let pixels = [0, 0, 0, 255, 255, 255];
        assert_eq!(sample_rgb(&pixels, 2, 1, 0, 0, 2, 1), [0; 3]);
        assert_eq!(sample_rgb(&pixels, 2, 1, 1, 0, 2, 1), [255; 3]);
        assert_eq!(sample_rgb(&pixels, 2, 1, 1, 0, 4, 1), [64; 3]);
        assert_eq!(sample_rgb(&pixels, 2, 1, 2, 0, 4, 1), [191; 3]);
    }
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
