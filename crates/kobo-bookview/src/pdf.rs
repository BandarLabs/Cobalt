//! Shared fixed-layout reader for library and shelf PDFs.
mod cache;
mod layout;

use cache::{Cache, Region};
use kobo_sdk::{
    action_id, ActionId, Context, PictureHandle, Screen, ScreenBuilder, Task, TaskError, TaskId,
    TaskOutcome, TilePicture,
};
use layout::{Part, Place, Sheet, View, PROOF};
use std::fmt::Write as _;

const PAGE: PictureHandle = PictureHandle(4094);

#[derive(Clone, Copy)]
struct Request {
    target: Place,
    // None requests a small grey page to measure before rendering a region.
    render: Option<(Part, Region)>,
}

struct Raster<'a> {
    pages: u32,
    width: u16,
    height: u16,
    channels: u32,
    pixels: &'a [u8],
}

impl<'a> Raster<'a> {
    fn read(data: &'a [u8], page: u32) -> Option<Self> {
        let mut words = data
            .get(..16)?
            .chunks_exact(4)
            .map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]]));
        let pages = words.next()?;
        let width = u16::try_from(words.next()?).ok()?;
        let height = u16::try_from(words.next()?).ok()?;
        let channels = words.next()?;
        let pixels = &data[16..];
        if page >= pages
            || pages > 1_000_000
            || !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
            || !matches!(channels, 1 | 3)
            || pixels.len()
                != usize::from(width) * usize::from(height) * usize::try_from(channels).ok()?
        {
            return None;
        }
        Some(Self {
            pages,
            width,
            height,
            channels,
            pixels,
        })
    }
}

pub struct Pdf {
    id: String,
    title: String,
    shelf: bool,
    place: Place,
    pages: u32,
    picture: Option<TilePicture>,
    displayed: Option<Place>,
    controls: bool,
    error: Option<&'static str>,
    steps: u16,
    pending: Option<(TaskId, Request)>,
    cache: Cache,
    sheets: std::collections::VecDeque<(u32, Sheet)>,
}

impl Pdf {
    pub fn open(c: &mut Context, id: String, title: String, shelf: bool, page: u32) -> Self {
        Self::resume(c, id, title, shelf, (page, 0))
    }

    /// Restore the displayed page and its saved view, including old column positions.
    pub fn resume(
        c: &mut Context,
        id: String,
        title: String,
        shelf: bool,
        place: (u32, u32),
    ) -> Self {
        let mut pdf = Self {
            id,
            title,
            shelf,
            place: Place::restore(place),
            steps: 1,
            sheets: std::collections::VecDeque::new(),
            pages: 0,
            picture: None,
            displayed: None,
            controls: false,
            error: None,
            pending: None,
            cache: Cache::default(),
        };
        pdf.request(c, pdf.place);
        pdf
    }
    #[must_use]
    pub fn position(&self) -> Option<(u32, u32)> {
        self.displayed.map(|place| (place.page + 1, self.pages))
    }

    #[must_use]
    pub fn displayed_place(&self) -> Option<(u32, u32)> {
        self.displayed.map(Place::saved)
    }

    // True when the result is already visible, including a synchronous error.
    fn request(&mut self, c: &mut Context, target: Place) -> bool {
        let m = c.metrics();
        let mut colour = c.panel_shows_colour();
        let mut width = m.width.clamp(1, 4096);
        let mut height = m.height.clamp(1, 4096);
        // Leave space for the four-word raster header, also on colour panels.
        while width * height * if colour { 3 } else { 1 } > 4_194_288 {
            width = (width * 99 / 100).max(1);
            height = (height * 99 / 100).max(1);
        }
        let mut width = u16::try_from(width).unwrap_or(1);
        let mut height = u16::try_from(height).unwrap_or(1);
        let page = target.page;
        let part = if target.plain() {
            Some(Part::PAGE)
        } else {
            self.sheets
                .iter()
                .find(|(p, _)| *p == page)
                .map(|(_, sheet)| sheet.part(target, (width, height)))
        };
        let render = part.map(|part| {
            (
                part,
                Region {
                    page,
                    edges: part.edges,
                    width,
                    height,
                    colour,
                },
            )
        });
        if let Some((part, key)) = render {
            if let Some(data) = self.cache.get(key) {
                // A prefetch hit needs neither a worker nor a panel update.
                if target != self.place {
                    return false;
                }
                if let Some(image) = Raster::read(&data, page) {
                    self.present(c, part, &image);
                    return true;
                }
            }
        }
        let work = if let Some(region) = part.filter(|_| !target.plain()) {
            Task::PdfRegion {
                id: self.id.clone(),
                shelf: self.shelf,
                page,
                width,
                height,
                edges: region.edges,
                colour,
            }
        } else {
            if part.is_none() {
                width = PROOF;
                height = PROOF;
                colour = false;
            }
            Task::PdfPage {
                id: self.id.clone(),
                shelf: self.shelf,
                page,
                width,
                height,
                pane: 0,
                colour,
            }
        };
        self.pending = c.spawn(work).map(|id| (id, Request { target, render }));
        if self.pending.is_none() && self.place == target {
            self.error = Some("Could not start the PDF reader.");
            return true;
        }
        false
    }

    fn present(&mut self, c: &mut Context, part: Part, image: &Raster<'_>) {
        let w = u32::from(image.width);
        let h = u32::from(image.height);
        let picture = if image.channels == 1 {
            c.put_picture(PAGE, w, h, image.pixels.to_vec())
        } else {
            c.put_colour_picture(PAGE, w, h, image.pixels.to_vec())
        };
        if picture.is_none() {
            self.error = Some("This page could not be displayed.");
            return;
        }
        // The wire budget can shrink a colour raster. Reserve its full
        // on-screen size without allocating another copy of the pixels.
        let panel = c.metrics();
        let width = panel.width.clamp(1, 4096).unsigned_abs();
        let height = panel.height.clamp(1, 4096).unsigned_abs();
        let drawn = (
            width.min(height * w / h).max(1),
            height.min(width * h / w).max(1),
        );
        self.picture = Some(TilePicture::new(PAGE, drawn.0, drawn.1));
        self.pages = image.pages;
        self.steps = part.count;
        self.place.step = part.index;
        self.displayed = Some(self.place);
        if let Some(next) = self.place.neighbour(true, self.steps, self.pages) {
            self.request(c, next);
        }
    }

    /// Measurements and speculative frames never trigger a panel update.
    pub fn woke(&mut self, c: &mut Context, id: TaskId, outcome: &TaskOutcome) -> Option<bool> {
        let (_, request) = self.pending.filter(|(task, _)| *task == id)?;
        self.pending = None;
        let wanted = request.target == self.place;
        if let TaskOutcome::Completed(data) = outcome {
            if let Some(image) = Raster::read(data, request.target.page) {
                if let Some((part, key)) = request.render {
                    self.cache.insert(key, data);
                    if wanted {
                        self.present(c, part, &image);
                    }
                    return Some(wanted);
                }
                if let Some(sheet) = Sheet::measure(image.width, image.height, image.pixels) {
                    self.sheets.push_front((request.target.page, sheet));
                    self.sheets.truncate(3);
                    return Some(self.request(c, request.target));
                }
            }
        }
        if wanted {
            self.error = Some(match outcome {
                TaskOutcome::Failed(TaskError::Unauthorized) => {
                    "This PDF needs a password. Open an unlocked copy."
                }
                TaskOutcome::Failed(TaskError::NotFound) => {
                    "The file or PDF reader is unavailable."
                }
                _ => "This page could not be read.",
            });
        }
        Some(wanted)
    }

    fn go(&mut self, c: &mut Context, place: Place) {
        self.controls = false;
        self.error = None;
        self.place = place;
        if self.pending.is_some_and(|(_, r)| r.target == place) {
            return;
        }
        if let Some((id, _)) = self.pending.take() {
            c.cancel(id);
        }
        self.request(c, place);
    }
    pub fn close(self, c: &mut Context) {
        if let Some((id, _)) = self.pending {
            c.cancel(id);
        }
        c.drop_picture(PAGE);
    }
    /// True asks the enclosing app to return to its own shelf.
    pub fn act(&mut self, c: &mut Context, a: ActionId) -> bool {
        if a == ActionId::BACK || a == action_id("back") {
            if !self.controls {
                return true;
            }
            self.controls = false;
        } else if a == action_id("pdf-close") {
            return true;
        } else if a == action_id("pdf-menu") {
            self.controls = !self.controls;
        } else if a == action_id("pdf-start") {
            self.go(c, Place::restore((0, 0)));
        } else if a == action_id("pdf-retry") {
            self.go(c, self.place);
        } else if let Some(shown) = self.displayed {
            let mut target = shown;
            if a == action_id("pdf-fit")
                || a == action_id("pdf-width")
                || a == action_id("pdf-zoom")
            {
                target.view = if a == action_id("pdf-fit") {
                    View::Page
                } else if a == action_id("pdf-width") {
                    View::Width
                } else {
                    View::Columns
                };
                if target.view != shown.view {
                    target.step = 0;
                }
            } else if a == action_id("pdf-trim") {
                target.trim = !shown.trim;
                target.step = 0;
            } else if a == action_id("pdf-next") || a == action_id("pdf-previous") {
                target.page = if a == action_id("pdf-next") {
                    (shown.page + 1).min(self.pages - 1)
                } else {
                    shown.page.saturating_sub(1)
                };
                target.step = 0;
            } else {
                let next = a == action_id(kobo_read::action::FORWARD);
                if next || a == action_id(kobo_read::action::BACK) {
                    if let Some(place) = shown.neighbour(next, self.steps, self.pages) {
                        target = place;
                    }
                }
            }
            if target != shown {
                self.go(c, target);
            }
        }
        false
    }
    #[must_use]
    pub fn screen(&self) -> Screen {
        let b = ScreenBuilder::new("pdf-page")
            .top_bar(&self.title)
            .owns_back(true);
        if let Some(problem) = self.error {
            let b = b
                .heading("PDF")
                .text(problem)
                .inline_action("pdf-retry", "Try again");
            return if self.place.page == 0 && self.place.plain() {
                b.build()
            } else {
                b.inline_action("pdf-start", "Open first page").build()
            };
        }
        let (Some(pic), Some(shown)) = (self.picture, self.displayed) else {
            return b.activity("Opening PDF", None).build();
        };
        if self.controls {
            let mut position = format!("{} / {}", shown.page + 1, self.pages);
            if self.steps > 1 {
                let _ = write!(position, "  ·  Part {} of {}", shown.step + 1, self.steps);
            }
            return b
                .unframed_picture(pic, 52)
                .stepper(
                    position,
                    "pdf-previous",
                    kobo_sdk::Glyph::Previous,
                    "pdf-next",
                    kobo_sdk::Glyph::Next,
                )
                .stepper_ends(shown.page > 0, shown.page + 1 < self.pages)
                .stepper_track(
                    u8::try_from((shown.page + 1).saturating_mul(100) / self.pages.max(1))
                        .unwrap_or(100),
                )
                .tabs(
                    shown.view as usize,
                    [
                        ("pdf-fit", "Page"),
                        ("pdf-width", "Width"),
                        ("pdf-zoom", "Columns"),
                    ],
                )
                .toggle(
                    "pdf-trim",
                    "Trim margins",
                    "Use the printed area of each page",
                    shown.trim,
                )
                .action_bar([("pdf-menu", "Resume"), ("pdf-close", "Close")])
                .build();
        }
        b.reading(true)
            .full_bleed_picture(pic, 300)
            .page_turns(kobo_read::action::BACK, kobo_read::action::FORWARD)
            .reading_menu("pdf-menu")
            .pinch_zoom("pdf-zoom", "pdf-fit")
            .build()
            .with_auto_hidden_top_bar(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> TaskOutcome {
        let mut data = Vec::new();
        for n in [3_u32, 1, 1, 1] {
            data.extend(n.to_be_bytes());
        }
        data.push(255);
        TaskOutcome::Completed(data)
    }

    #[test]
    fn a_failed_resume_retries_the_saved_page() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 17);
        let task = pdf.pending.unwrap().0;
        pdf.woke(&mut c, task, &TaskOutcome::Failed(TaskError::Unreachable));
        assert!(pdf.error.is_some());
        assert_eq!(pdf.position(), None);
        pdf.act(&mut c, action_id("pdf-retry"));
        assert_eq!(pdf.pending.unwrap().1.target.saved(), (17, 0));
    }

    #[test]
    fn prefetch_is_silent_and_position_tracks_only_displayed_pages() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "0/Harbour.pdf".into(), "Harbour".into(), false, 0);
        let first = pdf.pending.unwrap().0;
        assert_eq!(pdf.position(), None);
        assert_eq!(pdf.woke(&mut c, first, &page()), Some(true));
        let next = pdf.pending.unwrap().0;
        assert_eq!(pdf.woke(&mut c, next, &page()), Some(false));
        assert_eq!(pdf.position(), Some((1, 3)));
        pdf.act(&mut c, action_id(kobo_read::action::FORWARD));
        assert_eq!(pdf.position(), Some((2, 3)));
        let last = pdf.pending.unwrap().0;
        pdf.act(&mut c, action_id(kobo_read::action::FORWARD));
        assert_eq!(pdf.position(), Some((2, 3)));
        assert_eq!(pdf.woke(&mut c, last, &page()), Some(true));
        assert_eq!(pdf.position(), Some((3, 3)));
        assert!(pdf.pending.is_none());
    }

    #[test]
    fn reversing_a_turn_uses_both_cached_pages_without_starting_a_worker() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 0);
        for _ in 0..3 {
            pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
            if pdf.position() == Some((1, 3)) {
                pdf.act(&mut c, action_id(kobo_read::action::FORWARD));
            }
        }
        assert_eq!(pdf.position(), Some((2, 3)));
        pdf.act(&mut c, action_id(kobo_read::action::BACK));
        assert_eq!(pdf.position(), Some((1, 3)));
        assert!(pdf.pending.is_none());
        pdf.act(&mut c, action_id(kobo_read::action::FORWARD));
        assert_eq!(pdf.position(), Some((2, 3)));
        assert!(pdf.pending.is_none());
    }

    #[test]
    fn a_proof_can_resolve_to_a_cached_page_and_must_redraw() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 0);
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        pdf.act(&mut c, action_id("pdf-trim"));
        let proof = pdf.pending.unwrap().0;
        // A white page keeps the full rectangle, even when trimmed.
        assert_eq!(pdf.woke(&mut c, proof, &page()), Some(true));
        assert!(pdf.displayed.unwrap().trim);
        pdf.act(&mut c, action_id("pdf-trim"));
        assert!(!pdf.displayed.unwrap().trim);
        assert_eq!(pdf.position(), Some((1, 3)));
    }

    #[test]
    fn changing_views_cancels_the_old_render_and_does_not_save_a_measurement() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "map.pdf".into(), "Map".into(), false, 0);
        let first = pdf.pending.unwrap().0;
        pdf.woke(&mut c, first, &page());
        let stale = pdf.pending.unwrap().0;
        pdf.act(&mut c, action_id("pdf-trim"));
        assert_eq!(pdf.woke(&mut c, stale, &page()), None);
        let proof = pdf.pending.unwrap().0;
        let mut proof_data = Vec::new();
        for n in [3_u32, 10, 10, 1] {
            proof_data.extend(n.to_be_bytes());
        }
        proof_data.extend([255; 100]);
        proof_data[16 + 44] = 0;
        assert_eq!(
            pdf.woke(&mut c, proof, &TaskOutcome::Completed(proof_data)),
            Some(false)
        );
        assert_eq!(pdf.displayed_place(), Some((0, 0)));
        let crop = pdf.pending.unwrap().0;
        assert_eq!(pdf.woke(&mut c, crop, &page()), Some(true));
        let restored = Place::restore(pdf.displayed_place().unwrap());
        assert_eq!(restored.view, View::Page);
        assert!(restored.trim);
        assert_eq!(restored.step, 0);
    }

    #[test]
    fn opening_a_password_protected_file_does_not_advance_the_saved_position() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "0/Harbour.pdf".into(), "Harbour".into(), false, 7);
        let task = pdf.pending.unwrap().0;
        pdf.woke(&mut c, task, &TaskOutcome::Failed(TaskError::Unauthorized));
        assert!(pdf.error.unwrap().contains("password"));
        assert_eq!(pdf.position(), None);
        assert!(pdf.pending.is_none());
    }
}
