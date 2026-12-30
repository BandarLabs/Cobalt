//! Shared fixed-layout reader for library and shelf PDFs.
mod cache;
mod layout;
mod zoom;

use cache::{Cache, Region};
use kobo_sdk::{
    action_id, ActionId, Context, Orientation, PictureHandle, Screen, ScreenBuilder, Task,
    TaskError, TaskId, TaskOutcome, TilePicture,
};
use layout::{Part, Place, Sheet, View, PROOF};
use std::collections::VecDeque;
use std::fmt::Write as _;
use zoom::Zoom;

const PAGE: PictureHandle = PictureHandle(4094);

#[derive(Clone, Copy)]
struct Request {
    target: Place,
    // None requests a small grey page to measure before rendering a region.
    render: Option<(Part, Region)>,
}

#[derive(Clone, Copy)]
enum Turn {
    Forward,
    Backward,
    NextPage,
    PreviousPage,
}

impl Turn {
    fn from_action(a: ActionId) -> Option<Self> {
        if a == action_id(kobo_read::action::FORWARD) {
            Some(Self::Forward)
        } else if a == action_id(kobo_read::action::BACK) {
            Some(Self::Backward)
        } else if a == action_id("pdf-next") {
            Some(Self::NextPage)
        } else if a == action_id("pdf-previous") {
            Some(Self::PreviousPage)
        } else {
            None
        }
    }

    fn apply(self, from: Place, steps: u16, pages: u32) -> Place {
        match self {
            Self::Forward | Self::Backward => from
                .neighbour(matches!(self, Self::Forward), steps, pages)
                .unwrap_or(from),
            Self::NextPage | Self::PreviousPage => {
                let page = if matches!(self, Self::NextPage) {
                    (from.page + 1).min(pages - 1)
                } else {
                    from.page.saturating_sub(1)
                };
                Place {
                    page,
                    step: 0,
                    ..from
                }
            }
        }
    }
}

struct Raster<'a> {
    pages: u32,
    width: u16,
    height: u16,
    channels: u32,
    pixels: &'a [u8],
}

impl<'a> Raster<'a> {
    fn crop(&self, base: [u16; 4], edges: [u16; 4]) -> Option<(u32, u32, Vec<u8>)> {
        let axis = |i: usize, size: u16| {
            let scale = |n: u16| {
                u32::from(n - base[i]) * u32::from(size) / u32::from(base[i + 2] - base[i])
            };
            let low = scale(edges[i]);
            (low, scale(edges[i + 2]).max(low + 1))
        };
        let (l, r) = axis(0, self.width);
        let (t, b) = axis(1, self.height);
        let mut pixels =
            Vec::with_capacity(usize::try_from((r - l) * (b - t) * self.channels).ok()?);
        for y in t..b {
            let index = |x| usize::try_from((y * u32::from(self.width) + x) * self.channels).ok();
            pixels.extend_from_slice(self.pixels.get(index(l)?..index(r)?)?);
        }
        Some((r - l, b - t, pixels))
    }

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
    orientation: Orientation,
    automatic: bool,
    error: Option<&'static str>,
    steps: u16,
    zoom: Zoom,
    pending: Option<(TaskId, Request)>,
    cache: Cache,
    sheets: VecDeque<(u32, Sheet)>,
    turns: VecDeque<Turn>,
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
        let place = Place::restore(place);
        let mut pdf = Self {
            id,
            title,
            shelf,
            place,
            orientation: if place.landscape {
                Orientation::Landscape
            } else {
                Orientation::Portrait
            },
            steps: 1,
            zoom: Zoom::new(Part::PAGE),
            sheets: VecDeque::new(),
            turns: VecDeque::new(),
            pages: 0,
            picture: None,
            displayed: None,
            controls: false,
            automatic: false,
            error: None,
            pending: None,
            cache: Cache::default(),
        };
        c.watch_orientation(true);
        c.set_orientation(pdf.orientation);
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

    fn panel(&self, c: &Context) -> (u16, u16) {
        let m = c.metrics().oriented(self.orientation);
        let colour = c.panel_shows_colour();
        let mut width = m.width.clamp(1, 4096);
        let mut height = m.height.clamp(1, 4096);
        // Leave space for the four-word raster header, also on colour panels.
        while width * height * if colour { 3 } else { 1 } > 4_194_288 {
            width = (width * 99 / 100).max(1);
            height = (height * 99 / 100).max(1);
        }
        (
            u16::try_from(width).unwrap_or(1),
            u16::try_from(height).unwrap_or(1),
        )
    }

    /// Follow a sensor once it reports a direction. A reader without one
    /// keeps the manual switch in the reading controls.
    pub fn held(&mut self, c: &mut Context, held: Option<Orientation>) -> bool {
        let Some(orientation) = held else {
            return false;
        };
        let hide_switch = !self.automatic && self.controls;
        self.automatic = true;
        self.rotate(c, orientation) || hide_switch
    }

    fn rotate(&mut self, c: &mut Context, orientation: Orientation) -> bool {
        if orientation == self.orientation {
            return false;
        }
        self.zoom = Zoom::new(Part::PAGE);
        self.orientation = orientation;
        c.set_orientation(orientation);
        // A proof is independent of the panel. Let it finish before mapping
        // a restored part to the new orientation.
        if self
            .pending
            .is_some_and(|(_, r)| r.target == self.place && r.render.is_none())
        {
            return false;
        }
        self.cancel_pending(c);
        self.error = None;
        self.request(c, self.place)
    }

    // True when the result is already visible, including a synchronous error.
    fn request(&mut self, c: &mut Context, target: Place) -> bool {
        let (width, height) = self.panel(c);
        // Resolve a burst in order, measuring only when a turn crosses into
        // a page whose part count is unknown. Never advance a prefetch.
        let mut target = target;
        if target == self.place && target.landscape != (self.orientation == Orientation::Landscape)
        {
            if let Some((_, sheet)) = self.sheets.iter().find(|(p, _)| *p == target.page) {
                target.step = sheet.reorient(target, (height, width), (width, height));
            }
            target.landscape = self.orientation == Orientation::Landscape;
            self.place = target;
        }
        let part = loop {
            let part = if target.plain() {
                Part::PAGE
            } else if let Some((_, sheet)) = self.sheets.iter().find(|(p, _)| *p == target.page) {
                sheet.part(target, (width, height))
            } else {
                break None;
            };
            if target != self.place {
                break Some(part);
            }
            let Some(turn) = self.turns.pop_front() else {
                break Some(part);
            };
            // Returning to the previous page uses a last-part sentinel.
            // Resolve it before applying another turn in either direction.
            target.step = part.index;
            target = turn.apply(target, part.count, self.pages);
            self.place = target;
        };
        self.render(c, target, part)
    }

    // Cache the rectangle the worker actually returned. On older sessions
    // one full-page raster serves every column, pinch and pan of that page.
    fn raster_edges(c: &Context, part: Part) -> [u16; 4] {
        if c.supports_pdf_regions() {
            part.edges
        } else {
            Part::PAGE.edges
        }
    }

    fn render(&mut self, c: &mut Context, target: Place, part: Option<Part>) -> bool {
        let (mut width, mut height) = self.panel(c);
        let mut colour = c.panel_shows_colour();
        let page = target.page;
        let render = part.map(|part| {
            (
                part,
                Region {
                    page,
                    edges: Self::raster_edges(c, part),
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
        let region =
            part.filter(|_| c.supports_pdf_regions() && (!target.plain() || self.zoom.active()));
        let work = if let Some(region) = region {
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
        let base = Self::raster_edges(c, part);
        let (w, h, pixels) = if base == part.edges {
            (
                u32::from(image.width),
                u32::from(image.height),
                image.pixels.to_vec(),
            )
        } else if let Some(crop) = image.crop(base, part.edges) {
            crop
        } else {
            self.error = Some("This page could not be displayed.");
            return;
        };
        let picture = if image.channels == 1 {
            c.put_picture(PAGE, w, h, pixels)
        } else {
            c.put_colour_picture(PAGE, w, h, pixels)
        };
        if picture.is_none() {
            self.error = Some("This page could not be displayed.");
            return;
        }
        // The wire budget can shrink a colour raster. Reserve its full
        // on-screen size without allocating another copy of the pixels.
        let panel = c.metrics().oriented(self.orientation);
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
        if self.zoom.active() {
            return;
        }
        self.zoom = Zoom::new(part);
        if let Some(next) = self.place.neighbour(true, self.steps, self.pages) {
            self.request(c, next);
        }
    }

    /// Measurements and speculative frames never trigger a panel update.
    pub fn woke(&mut self, c: &mut Context, id: TaskId, outcome: &TaskOutcome) -> Option<bool> {
        let (_, request) = self.pending.filter(|(task, _)| *task == id)?;
        self.pending = None;
        let wanted = request.target == self.place;
        if wanted
            && self.zoom.active()
            && request
                .render
                .is_some_and(|(part, _)| part != self.zoom.current())
        {
            // The fingers have moved on. Even a failure belongs to the
            // superseded crop, so render only the latest section now.
            return Some(self.render(c, self.place, Some(self.zoom.current())));
        }
        if let TaskOutcome::Completed(data) = outcome {
            if let Some(image) = Raster::read(data, request.target.page) {
                if let Some((part, key)) = request.render {
                    self.cache.insert(key, data);
                    if wanted && !self.turns.is_empty() {
                        return Some(self.request(c, request.target));
                    }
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

    fn navigate_picture(&mut self, c: &mut Context, action: ActionId) {
        let Some(pic) = self.picture else { return };
        // Don't apply a gesture on the old page to an incoming turn.
        if self.controls
            || self.error.is_some()
            || self.displayed != Some(self.place)
            || (!self.zoom.active() && self.pending.is_some_and(|(_, r)| r.target == self.place))
        {
            return;
        }
        let part = if let Some((x, y, zoom_in)) = action.picture_pinch() {
            self.zoom.step((x, y), pic.source, zoom_in)
        } else {
            action
                .picture_pan()
                .and_then(|delta| self.zoom.pan(delta, pic.source))
        };
        let Some(part) = part else { return };
        // Cancelled tasks keep their slots until the worker replies. Keep
        // one render running and coalesce motion in the cached preview.
        if self.zoom.active() && self.pending.is_some_and(|(_, r)| r.target == self.place) {
            self.preview(c, part);
            return;
        }
        self.cancel_pending(c);
        if !self.render(c, self.place, Some(part)) {
            self.preview(c, part);
        }
    }

    // Show the section immediately from the cached overview. Only the
    // matching worker reply may replace it with full resolution detail.
    fn preview(&mut self, c: &mut Context, part: Part) {
        let Some((_, key)) = self.pending.and_then(|(_, r)| r.render) else {
            return;
        };
        let base = Self::raster_edges(c, self.zoom.base());
        let Some(data) = self.cache.get(Region { edges: base, ..key }) else {
            return;
        };
        let Some(image) = Raster::read(&data, key.page) else {
            return;
        };
        if let Some((w, h, pixels)) = image.crop(base, part.edges) {
            if image.channels == 1 {
                c.put_picture(PAGE, w, h, pixels);
            } else {
                c.put_colour_picture(PAGE, w, h, pixels);
            }
        }
    }

    fn cancel_pending(&mut self, c: &mut Context) {
        if let Some((id, _)) = self.pending.take() {
            c.cancel(id);
        }
    }

    fn go(&mut self, c: &mut Context, place: Place) {
        self.turns.clear();
        self.controls = false;
        self.error = None;
        self.place = place;
        if !self.zoom.active() && self.pending.is_some_and(|(_, r)| r.target == place) {
            return;
        }
        self.zoom = Zoom::new(Part::PAGE);
        self.cancel_pending(c);
        self.request(c, place);
    }
    pub fn close(self, c: &mut Context) {
        if let Some((id, _)) = self.pending {
            c.cancel(id);
        }
        c.watch_orientation(false);
        if self.orientation == Orientation::Landscape {
            c.set_orientation(Orientation::Portrait);
        }
        c.drop_picture(PAGE);
    }
    /// True asks the enclosing app to return to its own shelf.
    pub fn act(&mut self, c: &mut Context, a: ActionId) -> bool {
        if a.picture_pinch().is_some() || a.picture_pan().is_some() {
            self.navigate_picture(c, a);
        } else if a == ActionId::BACK || a == action_id("back") {
            if self.controls {
                self.controls = false;
            } else if self.zoom.active() {
                self.go(c, self.place);
            } else {
                return true;
            }
        } else if a == action_id("pdf-close") {
            return true;
        } else if a == action_id("pdf-menu") {
            self.controls = !self.controls;
        } else if a == action_id("pdf-start") {
            self.go(
                c,
                Place {
                    landscape: self.place.landscape,
                    ..Place::restore((0, 0))
                },
            );
        } else if a == action_id("pdf-landscape") && !self.automatic {
            self.controls = false;
            let next = if self.orientation == Orientation::Landscape {
                Orientation::Portrait
            } else {
                Orientation::Landscape
            };
            self.rotate(c, next);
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
            } else if let Some(turn) = Turn::from_action(a) {
                if !self.zoom.active() && self.pending.is_some_and(|(_, r)| r.target == self.place)
                {
                    self.controls = false;
                    self.turns.push_back(turn);
                    return false;
                }
                target = turn.apply(shown, self.steps, self.pages);
            } else {
                return false;
            }
            if target != shown || self.zoom.active() {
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
            let b = if self.orientation == Orientation::Landscape {
                b
            } else {
                b.unframed_picture(pic, 32)
            };
            let b = b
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
                );
            let b = if self.automatic {
                b
            } else {
                b.toggle(
                    "pdf-landscape",
                    "Landscape",
                    "Turn the page sideways",
                    self.orientation == Orientation::Landscape,
                )
            };
            return b
                .action_bar([("pdf-menu", "Resume"), ("pdf-close", "Close")])
                .build();
        }
        b.reading(true)
            .full_bleed_picture(pic, 300)
            .page_turns(kobo_read::action::BACK, kobo_read::action::FORWARD)
            .reading_menu("pdf-menu")
            .build()
            .with_picture_pinch(self.zoom.active())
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

    struct EarlierReader;

    impl kobo_sdk::KoboApp for EarlierReader {
        fn protocol_version() -> u8 {
            kobo_sdk::SWEEP_VERSION
        }

        fn on_start(&mut self, _: &mut Context) {}
        fn on_action(&mut self, _: &mut Context, _: ActionId) {}
    }

    #[test]
    fn earlier_sessions_crop_pdf_zoom_from_a_cached_or_fresh_page() {
        use kobo_sdk::Command;

        for evict in [false, true] {
            let mut c = kobo_sdk::AppRunner::new(EarlierReader).context();
            let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), true, 0);
            let mut data = [1_u32, 8, 8, 1]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect::<Vec<_>>();
            data.extend(0..64);
            let image = TaskOutcome::Completed(data);
            pdf.woke(&mut c, pdf.pending.unwrap().0, &image);
            let _ = c.take_commands();
            if evict {
                pdf.cache = Cache::default();
            }
            let pinch = pdf
                .screen()
                .layout_for(&c.metrics())
                .hit_pinch(536, 536, true)
                .unwrap();
            pdf.act(&mut c, pinch);
            if evict {
                let (id, request) = pdf.pending.unwrap();
                assert_eq!(request.render.unwrap().1.edges, Part::PAGE.edges);
                assert!(c.take_commands().iter().any(|cmd| matches!(
                    cmd,
                    Command::Spawn {
                        work: Task::PdfPage { pane: 0, .. },
                        ..
                    }
                )));
                pdf.woke(&mut c, id, &image);
            }
            assert!(pdf.pending.is_none());
            assert!(pdf.zoom.active());
            assert!(c.take_commands().iter().any(|cmd| matches!(
                cmd,
                Command::PutPicture { width: 5, height: 5, pixels, .. }
                    if pixels.len() == 25 && pixels[0] == 9 && pixels[24] == 45
            )));
        }
    }

    #[test]
    fn a_picture_pinch_preserves_taps_and_tracks_the_point_in_both_orientations() {
        for orientation in [Orientation::Portrait, Orientation::Landscape] {
            let mut c = Context::default();
            let mut place = Place::restore((2, 0));
            place.landscape = orientation == Orientation::Landscape;
            let mut pdf = Pdf::resume(
                &mut c,
                "doc.pdf".into(),
                "Book".into(),
                false,
                place.saved(),
            );
            pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
            let saved = pdf.displayed_place();
            let metrics = c.metrics().oriented(orientation);
            let layout = pdf.screen().layout_for(&metrics);
            let left = (metrics.width - 1072) / 2;
            let x = left + 804;
            assert_eq!(
                layout.hit_test(x, 268),
                Some(action_id(kobo_read::action::FORWARD))
            );
            assert_eq!(
                layout.hit_test(left + 536, 268),
                Some(action_id("pdf-menu"))
            );
            assert_eq!(layout.hit_pinch(left - 1, 268, true), None);
            assert_eq!(layout.hit_pinch(x, 1080, true), None);
            let spread = layout.hit_pinch(x, 268, true).unwrap();
            assert_eq!(spread.picture_pinch(), Some((804, 268, true)));
            let pinch = layout.hit_pinch(x, 268, false).unwrap();
            pdf.act(&mut c, pinch);
            assert!(pdf.pending.is_none());
            pdf.act(&mut c, spread);
            let first = pdf.pending.unwrap().0;
            for _ in 0..5 {
                pdf.act(&mut c, spread);
            }
            for _ in 0..4 {
                pdf.act(&mut c, pinch);
            }
            assert_eq!(pdf.pending.unwrap().0, first);
            assert_eq!(
                pdf.woke(&mut c, first, &TaskOutcome::Cancelled),
                Some(false)
            );
            assert!(c.take_commands().iter().any(|cmd| matches!(
                cmd,
                kobo_sdk::Command::Spawn {
                    work: Task::PdfRegion {
                        edges: [3750, 1250, 8750, 6250],
                        ..
                    },
                    ..
                }
            )));
            pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
            assert!(pdf.pending.is_none());
            pdf.act(&mut c, pinch);
            let stale = pdf.pending.unwrap().0;
            pdf.act(&mut c, pinch);
            assert_eq!(pdf.woke(&mut c, stale, &page()), None);
            assert!(!pdf.zoom.active());
            assert_eq!(pdf.displayed_place(), saved);
            assert!(pdf.pending.is_none());
            assert!(pdf.error.is_none());
        }
    }

    #[test]
    fn dragging_a_zoomed_picture_never_turns_and_a_tap_cancels_its_render() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 0);
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        let layout = pdf.screen().layout_for(&c.metrics());
        assert!(!layout.pans_picture());
        let spread = layout.hit_pinch(536, 536, true).unwrap();
        pdf.act(&mut c, spread);
        let layout = pdf.screen().layout_for(&c.metrics());
        let drag = layout.hit_pan((800, 268), (268, 800)).unwrap();
        assert_eq!(drag.picture_pan(), Some((-532, 532)));
        pdf.act(&mut c, drag);
        let id = pdf.pending.unwrap().0;
        assert_eq!(pdf.zoom.current().edges, [2929, 0, 10000, 7071]);
        pdf.act(&mut c, drag);
        assert_eq!(pdf.pending.unwrap().0, id);
        pdf.act(&mut c, action_id("pdf-menu"));
        assert_eq!(
            pdf.screen()
                .layout_for(&c.metrics())
                .hit_pinch(536, 536, true),
            None
        );
        pdf.act(&mut c, action_id("pdf-menu"));
        pdf.act(&mut c, layout.hit_test(900, 536).unwrap());
        assert_eq!(pdf.woke(&mut c, id, &page()), None);
        assert_eq!(pdf.pending.unwrap().1.target.page, 1);
        assert!(!pdf.zoom.active());
        pdf.act(&mut c, spread);
        assert_eq!(pdf.pending.unwrap().1.render.unwrap().0, Part::PAGE);
    }

    #[test]
    fn previews_copy_the_right_rows_and_preserve_all_colour_channels() {
        let pixels = (0..24).collect::<Vec<u8>>();
        let image = Raster {
            pages: 1,
            width: 4,
            height: 2,
            channels: 3,
            pixels: &pixels,
        };
        assert_eq!(
            image.crop([100, 200, 500, 400], [200, 200, 400, 400]),
            Some((2, 2, vec![3, 4, 5, 6, 7, 8, 15, 16, 17, 18, 19, 20]))
        );
    }

    #[test]
    fn a_sensor_turn_cancels_stale_pixels_and_restores_the_cached_portrait_page() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "charts.pdf".into(), "Charts".into(), false, 1);
        assert!(c
            .take_commands()
            .contains(&kobo_sdk::Command::WatchOrientation(true)));
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        let stale = pdf.pending.unwrap().0;
        assert!(!pdf.held(&mut c, Some(Orientation::Landscape)));
        assert_eq!(pdf.woke(&mut c, stale, &page()), None);
        assert_eq!(pdf.displayed_place(), Some((1, 0)));
        let (id, request) = pdf.pending.unwrap();
        let (_, region) = request.render.unwrap();
        assert_eq!((region.width, region.height), (1448, 1072));
        assert!(!pdf.held(&mut c, Some(Orientation::Landscape)));
        assert_eq!(pdf.pending.unwrap().0, id);
        let mut data: Vec<_> = [3_u32, 1448, 1072, 1]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        data.resize(16 + 1448 * 1072, 255);
        pdf.woke(&mut c, id, &TaskOutcome::Completed(data));
        assert_eq!(pdf.picture.unwrap().source, (1448, 1072));
        pdf.act(&mut c, action_id("pdf-menu"));
        let layout = pdf
            .screen()
            .layout_for(&c.metrics().oriented(Orientation::Landscape));
        assert!(layout.rect_of_action(action_id("pdf-landscape")).is_none());
        assert!(pdf.held(&mut c, Some(Orientation::Portrait)));
        assert_eq!(pdf.displayed_place(), Some((1, 0)));
    }

    #[test]
    fn manual_landscape_is_saved_for_this_document_and_closing_resets_the_panel() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "charts.pdf".into(), "Charts".into(), false, 2);
        assert!(!pdf.held(&mut c, None));
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        for orientation in [Orientation::Portrait, Orientation::Landscape] {
            pdf.act(&mut c, action_id("pdf-menu"));
            let metrics = c.metrics().oriented(orientation);
            let layout = pdf.screen().layout_for(&metrics);
            for name in ["pdf-landscape", "pdf-trim", "pdf-close", "pdf-zoom"] {
                let rect = layout.rect_of_action(action_id(name)).unwrap();
                assert!(rect.y >= 0 && rect.y + rect.height <= metrics.height);
            }
            if orientation == Orientation::Portrait {
                pdf.act(&mut c, action_id("pdf-landscape"));
                pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
            }
        }
        let saved = pdf.displayed_place().unwrap();
        assert!(Place::restore(saved).landscape);
        let _ = c.take_commands();
        pdf.close(&mut c);
        let commands = c.take_commands();
        assert!(commands.contains(&kobo_sdk::Command::WatchOrientation(false)));
        assert!(commands.contains(&kobo_sdk::Command::SetOrientation(Orientation::Portrait)));
        let reopened = Pdf::resume(&mut c, "charts.pdf".into(), "Charts".into(), false, saved);
        assert_eq!(reopened.orientation, Orientation::Landscape);
        assert_eq!(reopened.place.page, 2);
    }

    #[test]
    fn rotating_during_a_proof_keeps_the_right_column_and_the_queued_turn() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "charts.pdf".into(), "Charts".into(), false, 0);
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        let target = Place {
            view: View::Columns,
            step: 2,
            ..pdf.place
        };
        pdf.go(&mut c, target);
        let proof = pdf.pending.unwrap().0;
        pdf.act(&mut c, action_id(kobo_read::action::FORWARD));
        assert!(!pdf.held(&mut c, Some(Orientation::Landscape)));
        assert_eq!(pdf.woke(&mut c, proof, &page()), Some(false));
        let (_, request) = pdf.pending.unwrap();
        let (part, region) = request.render.unwrap();
        assert_eq!(part.index, part.count / 2 + 1);
        assert!(region.width > region.height);
        assert_eq!(pdf.displayed_place(), Some((0, 0)));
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
    fn a_second_tap_during_the_first_turn_reaches_the_third_page() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 0);
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        let next = pdf.pending.unwrap().0;
        for _ in 0..2 {
            pdf.act(&mut c, action_id(kobo_read::action::FORWARD));
        }
        assert_eq!(pdf.pending.unwrap().0, next);
        assert_eq!(pdf.woke(&mut c, next, &page()), Some(false));
        assert_eq!(pdf.displayed_place(), Some((0, 0)));
        let last = pdf.pending.unwrap();
        assert_eq!(last.1.target.page, 2);
        assert_eq!(pdf.woke(&mut c, last.0, &page()), Some(true));
        assert_eq!(pdf.displayed_place(), Some((2, 0)));
        assert!(pdf.pending.is_none());
    }

    #[test]
    fn rapid_turns_respect_direction_and_clamp_each_tap_at_the_boundary() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 2);
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        for action in [
            kobo_read::action::BACK,
            kobo_read::action::BACK,
            kobo_read::action::BACK,
            kobo_read::action::FORWARD,
        ] {
            pdf.act(&mut c, action_id(action));
        }
        assert_eq!(
            pdf.woke(&mut c, pdf.pending.unwrap().0, &page()),
            Some(true)
        );
        assert_eq!(pdf.position(), Some((2, 3)));
        assert!(pdf.turns.is_empty());
    }

    #[test]
    fn rapid_column_turns_wait_for_the_previous_pages_part_count() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 2);
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        pdf.act(&mut c, action_id("pdf-zoom"));
        // Both back taps arrive while the first measurement is pending.
        for _ in 0..2 {
            pdf.act(&mut c, action_id(kobo_read::action::BACK));
        }
        for _ in 0..2 {
            let proof = pdf.pending.unwrap();
            assert!(proof.1.render.is_none());
            assert_eq!(pdf.woke(&mut c, proof.0, &page()), Some(false));
        }
        let (_, next) = pdf.pending.unwrap();
        assert_eq!(next.target.page, 1);
        let (part, _) = next.render.unwrap();
        assert_eq!(part.index + 2, part.count);
        assert_eq!(pdf.displayed_place(), Some((2, 0)));
    }

    #[test]
    fn changing_view_discards_deferred_turns_and_their_late_reply() {
        let mut c = Context::default();
        let mut pdf = Pdf::open(&mut c, "doc.pdf".into(), "Book".into(), false, 0);
        pdf.woke(&mut c, pdf.pending.unwrap().0, &page());
        let stale = pdf.pending.unwrap().0;
        pdf.act(&mut c, action_id("pdf-next"));
        pdf.act(&mut c, action_id(kobo_read::action::FORWARD));
        assert_eq!(pdf.turns.len(), 1);
        pdf.act(&mut c, action_id("pdf-width"));
        assert!(pdf.turns.is_empty());
        assert_eq!(pdf.woke(&mut c, stale, &page()), None);
        assert_eq!(pdf.place.page, 0);
        assert_eq!(pdf.place.view, View::Width);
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
