//! The same fixed-layout page and page-turn behaviour in Books and Browse.
use kobo_sdk::{
    action_id, ActionId, Context, PictureHandle, Screen, ScreenBuilder, Task, TaskError, TaskId,
    TaskOutcome, TilePicture,
};
const PAGE: PictureHandle = PictureHandle(4094);
type Place = (u32, u8);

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
    pending: Option<(TaskId, Place)>,
    ahead: Option<(Place, Vec<u8>)>,
}

impl Pdf {
    pub fn open(c: &mut Context, id: String, title: String, shelf: bool, page: u32) -> Self {
        Self::resume(c, id, title, shelf, (page, 0))
    }

    /// Resume at the last displayed page and column, both in worker coordinates.
    pub fn resume(
        c: &mut Context,
        id: String,
        title: String,
        shelf: bool,
        place: (u32, u8),
    ) -> Self {
        let mut pdf = Self {
            id,
            title,
            shelf,
            place,
            pages: 0,
            picture: None,
            displayed: None,
            controls: false,
            error: None,
            pending: None,
            ahead: None,
        };
        pdf.request(c, pdf.place);
        pdf
    }
    #[must_use]
    pub fn position(&self) -> Option<(u32, u32)> {
        self.displayed.map(|(page, _)| (page + 1, self.pages))
    }

    #[must_use]
    pub fn displayed_place(&self) -> Option<(u32, u8)> {
        self.displayed
    }

    fn request(&mut self, c: &mut Context, place: Place) {
        let m = c.metrics();
        let colour = c.panel_shows_colour();
        let mut width = m.width.clamp(1, 4096);
        let mut height = m.height.clamp(1, 4096);
        // One answer fits in a task frame even on a large colour panel.
        while width * height * if colour { 3 } else { 1 } > 4_194_288 {
            width = width * 99 / 100;
            height = height * 99 / 100;
        }
        let work = Task::PdfPage {
            id: self.id.clone(),
            shelf: self.shelf,
            page: place.0,
            pane: place.1,
            width: u16::try_from(width).unwrap_or(1),
            height: u16::try_from(height).unwrap_or(1),
            colour,
        };
        self.pending = c.spawn(work).map(|id| (id, place));
        if self.pending.is_none() && self.place == place {
            self.error = Some("Could not start the PDF reader.");
        }
    }

    fn neighbour(&self, forward: bool) -> Option<Place> {
        let (page, section) = self.place;
        match (forward, section) {
            (true, 1..=3) => Some((page, section + 1)),
            (false, 2..=4) => Some((page, section - 1)),
            (true, _) if page + 1 < self.pages => Some((page + 1, u8::from(section > 0))),
            (false, _) if page > 0 => Some((page - 1, if section > 0 { 4 } else { 0 })),
            _ => None,
        }
    }
    fn present(&mut self, c: &mut Context, data: &[u8]) {
        let Some(header) = data.get(..16) else {
            self.error = Some("This page could not be read.");
            return;
        };
        let mut values = header
            .chunks_exact(4)
            .map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]]));
        let (count, w, h, channels) = (
            values.next().unwrap_or(0),
            values.next().unwrap_or(0),
            values.next().unwrap_or(0),
            values.next().unwrap_or(0),
        );
        if count <= self.place.0 || count > 1_000_000 {
            self.error = Some("This page could not be read.");
            return;
        }
        self.pages = count;
        self.picture = match channels {
            1 => c.put_picture(PAGE, w, h, data[16..].to_vec()),
            3 => c.put_colour_picture(PAGE, w, h, data[16..].to_vec()),
            _ => None,
        };
        if self.picture.is_none() {
            self.error = Some("This page could not be displayed.");
            return;
        }
        self.displayed = Some(self.place);
        if let Some(next) = self.neighbour(true) {
            self.request(c, next);
        }
    }
    /// A speculative result never triggers a panel update.
    pub fn woke(&mut self, c: &mut Context, id: TaskId, outcome: &TaskOutcome) -> Option<bool> {
        let (_, place) = self.pending.filter(|(task, _)| *task == id)?;
        self.pending = None;
        if place != self.place {
            if let TaskOutcome::Completed(bytes) = outcome {
                self.ahead = Some((place, bytes.clone()));
            }
            return Some(false);
        }
        match outcome {
            TaskOutcome::Completed(data) => self.present(c, data),
            TaskOutcome::Failed(TaskError::Unauthorized) => {
                self.error = Some("This PDF needs a password. Open an unlocked copy.");
            }
            TaskOutcome::Failed(TaskError::NotFound) => {
                self.error = Some("The file or PDF reader is unavailable.");
            }
            _ => self.error = Some("This page could not be read."),
        }
        Some(true)
    }

    fn go(&mut self, c: &mut Context, place: Place) {
        self.controls = false;
        self.error = None;
        self.place = place;
        if self.pending.is_some_and(|(_, p)| p == place) {
            return;
        }
        if let Some((id, _)) = self.pending.take() {
            c.cancel(id);
        }
        if let Some((_, data)) = self.ahead.take().filter(|(p, _)| *p == place) {
            self.present(c, &data);
        } else {
            self.request(c, place);
        }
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
        } else if a == action_id("pdf-zoom") || a == action_id("pdf-fit") {
            let pane = u8::from(a == action_id("pdf-zoom"));
            if pane != self.place.1 {
                self.go(c, (self.place.0, pane));
            }
        } else if a == action_id("pdf-next") || a == action_id("pdf-previous") {
            let page = if a == action_id("pdf-next") {
                self.place.0.saturating_add(1)
            } else {
                self.place.0.saturating_sub(1)
            };
            if page < self.pages {
                self.go(c, (page, 0));
            }
        } else if a == action_id("pdf-start") {
            self.go(c, (0, 0));
        } else if a == action_id("pdf-retry") {
            self.go(c, self.place);
        } else {
            let next = a == action_id(kobo_read::action::FORWARD);
            if next || a == action_id(kobo_read::action::BACK) {
                if let Some(place) = self.neighbour(next) {
                    self.go(c, place);
                }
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
            return if self.place == (0, 0) {
                b.build()
            } else {
                b.inline_action("pdf-start", "Open first page").build()
            };
        }
        let Some(pic) = self.picture else {
            return b.activity("Opening PDF", None).build();
        };
        if self.controls {
            let zoom = self.place.1 > 0;
            return b
                .unframed_picture(pic, 72)
                .stepper(
                    format!("{} / {}", self.place.0 + 1, self.pages),
                    "pdf-previous",
                    kobo_sdk::Glyph::Previous,
                    "pdf-next",
                    kobo_sdk::Glyph::Next,
                )
                .stepper_ends(self.place.0 > 0, self.place.0 + 1 < self.pages)
                .stepper_track(
                    u8::try_from((self.place.0 + 1).saturating_mul(100) / self.pages.max(1))
                        .unwrap_or(100),
                )
                .action_bar([
                    ("pdf-menu", "Resume"),
                    (
                        if zoom { "pdf-fit" } else { "pdf-zoom" },
                        if zoom { "Fit page" } else { "Read columns" },
                    ),
                    ("pdf-close", "Close"),
                ])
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
        assert_eq!(pdf.pending.unwrap().1, (17, 0));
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
