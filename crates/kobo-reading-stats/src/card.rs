//! The drawing: a year of days, and what has been read of books and of
//! articles under it.

use crate::{calendar, grouped, Stats, Year};
use kobo_image::Picture;
use kobo_sdk::{BandAlign, ScreenBuilder, SlotWidth, Space};
use kobo_ui::{Chrome, DisplayMetrics, Drawing, Inks, Letters, Part, Room, Surface, TextScale};

/// Kept pages of a day in grey and in Cobalt's blue, from none to most.
const GREYS: [[u8; 3]; 5] = [[238; 3], [187; 3], [136; 3], [85; 3], [0; 3]];
const BLUES: [[u8; 3]; 5] = [
    [238; 3],
    [0xBB, 0xCC, 0xEE],
    [0x66, 0x99, 0xDD],
    [0x33, 0x66, 0xCC],
    [0x11, 0x33, 0x88],
];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// What the picture is called, and its size in pixels.
pub const TITLE: &str = "My reading";
pub const WIDTH: u32 = 1080;
pub const HEIGHT: u32 = 1350;

impl Stats {
    /// The same numbers as words on an ordinary screen, for a reader whose text
    /// is set too large for a drawn page.
    #[must_use]
    pub fn summary(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let row = |screen: ScreenBuilder, values: [(usize, &'static str); 3]| {
            screen.band(
                BandAlign::Top,
                values.map(|(n, label)| {
                    (SlotWidth::Fill, move |slot: ScreenBuilder| {
                        slot.heading(grouped(n)).secondary(label)
                    })
                }),
            )
        };
        let screen = row(
            screen.section_with_value("Books", books(self.books)),
            [
                (self.opened, "Opened"),
                (self.opened.saturating_sub(self.finished), "In progress"),
                (self.finished, "Finished"),
            ],
        );
        let screen = row(
            screen,
            [
                (self.bookmarks, "Bookmarks"),
                (self.highlights, "Highlights"),
                (self.notes, "Notes"),
            ],
        );
        if self.articles_read + self.unread == 0 {
            return screen;
        }
        let words = usize::try_from(self.words).unwrap_or(usize::MAX);
        row(
            screen.spacer(Space::Medium).section("Articles"),
            [
                (self.articles_read, "Read"),
                (self.unread, "Unread"),
                (words, "Words"),
            ],
        )
    }

    /// The page as a picture. `None` when this reader cannot say what day it
    /// is, or has nothing to set words with.
    #[must_use]
    pub fn drawn(&self, room: impl Into<Room>, colour: bool) -> Option<Picture> {
        self.page(room.into(), colour)?.finish()
    }

    /// The same page, not yet a picture, for whoever has to know what on it
    /// stays as it is on a dark screen.
    #[must_use]
    pub fn page(&self, room: Room, colour: bool) -> Option<Drawing> {
        let Year { year, levels } = self.year.as_ref()?;
        let mut page = Drawing::new(room, colour)?;
        let edge = page.across() - 48;
        // The days fill the width of the page; the words stay the size of
        // words. Half a year is at most twenty-seven weeks.
        let pitch = PITCH.max((edge - 92) / 27);
        let square = pitch * SQUARE / PITCH;
        let quiet = [85; 3];
        let black = [0; 3];
        let streak = if self.in_a_row() > 1 {
            format!("{} days in a row", self.in_a_row())
        } else {
            String::new()
        };
        let left = page.words_to((edge, 26), &streak, Letters::Plain, 30, quiet);
        let days_read = self.year.as_ref()?.days_read();
        let days = if days_read == 1 { "day" } else { "days" };
        let title = format!("{days_read} {days} read in {year}");
        let fit = page.unbroken(&title.replace(' ', "_"), Letters::Title, 50, left - 72);
        page.words((48, 2), &title, Letters::Title, fit, black);
        let shades = if colour { &BLUES } else { &GREYS };
        let mut y = 92;
        let lengths = calendar::months(*year).map(usize::from);
        let first = calendar::new_year(*year);
        for half in [0..6, 6..12] {
            let begins: usize = lengths[..half.start].iter().sum();
            let ends: usize = lengths[..half.end].iter().sum();
            let weekday = calendar::weekday(first + i64::try_from(begins).ok()?);
            for (row, letter) in [(0, "M"), (2, "W"), (4, "F")] {
                let at = (48, y + 33 + row * pitch);
                page.words(at, letter, Letters::Plain, 24, quiet);
            }
            page.days(
                (92, y + 36),
                (pitch, square),
                weekday,
                levels.get(begins..ends)?,
                shades,
            );
            let mut day = 0;
            for month in half {
                // Over the first week that is the month's from its Monday.
                let place = day + weekday;
                let week = i32::try_from(place.div_ceil(7)).ok()?;
                let at = (92 + week * pitch, y - 2);
                page.words(at, MONTHS[month], Letters::Plain, 25, black);
                day += lengths[month];
            }
            y += 36 + 7 * pitch + 18;
        }
        let said = "Pages and articles read each day";
        page.words((92, y - 4), said, Letters::Plain, 25, quiet);
        let more = page.words_to((edge, y - 4), "More", Letters::Plain, 25, quiet);
        let from = more - 5 * pitch - 8;
        for (nth, shade) in (0..).zip(shades) {
            page.fill(Part::new(from + nth * pitch, y - 2, square, square), *shade);
        }
        page.words_to((from - 12, y - 4), "Less", Letters::Plain, 25, quiet);
        self.halves(&mut page, y + 52, colour);
        Some(page)
    }

    fn halves(&self, page: &mut Drawing, top: i32, colour: bool) {
        let (dark, light) = if colour {
            ([0x11, 0x33, 0x88], [0xDD, 0xEE, 0xFF])
        } else {
            ([51; 3], [221; 3])
        };
        let of = |n: usize| grouped(n);
        half(
            page,
            (0, top),
            dark,
            [119; 3],
            ("Books", self.pages, "page"),
            &[
                ("Finished".to_owned(), of(self.finished)),
                (
                    "In progress".to_owned(),
                    of(self.opened.saturating_sub(self.finished)),
                ),
                ("Highlights".to_owned(), of(self.highlights)),
                ("Bookmarks".to_owned(), of(self.bookmarks)),
                ("Notes".to_owned(), of(self.notes)),
            ],
        );
        let mut rows = vec![
            ("Read".to_owned(), of(self.articles_read)),
            ("Unread".to_owned(), of(self.unread)),
        ];
        rows.extend(self.sites.iter().map(|(site, n)| (site.clone(), of(*n))));
        half(
            page,
            (page.across() / 2, top),
            light,
            [153; 3],
            ("Articles", self.words, "word"),
            &rows,
        );
    }

    /// The picture to keep or share, as a PNG. The page's own drawing, in
    /// colour whatever the reader's panel shows.
    #[must_use]
    pub fn png(&self) -> Option<Vec<u8>> {
        // The card deliberately omits titles, passages, filenames, the names
        // of sites and system chrome.
        let unnamed = Self {
            sites: Vec::new(),
            ..self.clone()
        };
        if let Some(card) = unnamed.drawn((WIDTH, HEIGHT), true) {
            return kobo_image::encode_png_rgb(WIDTH, HEIGHT, card.colour()?).ok();
        }
        let metrics = DisplayMetrics::for_panel(1080, 1350, 300, TextScale::Default);
        let screen = self
            .summary(
                ScreenBuilder::new("reading-card")
                    .fill()
                    .heading(TITLE)
                    .spacer(Space::Large),
            )
            .spacer(Space::Large)
            .divider()
            .secondary("Cobalt")
            .fill()
            .build();
        let mut surface = Surface::new(1080, 1350);
        kobo_ui::render_with(
            &screen,
            &metrics,
            &Chrome::with_back(false),
            &mut surface,
            None,
        );
        kobo_image::encode_png_grey(WIDTH, HEIGHT, &surface.pixels).ok()
    }
}

/// How far apart the days are, and how large each is.
const PITCH: i32 = 34;
const SQUARE: i32 = 29;

fn books(count: usize) -> String {
    if count == 1 {
        "1 book".to_owned()
    } else {
        format!("{count} books")
    }
}

/// Half of the page from `at` down: a name, the one number that says most,
/// and the rest under it.
fn half(
    page: &mut Drawing,
    at: (i32, i32),
    ground: [u8; 3],
    rule: [u8; 3],
    (name, number, of): (&str, u64, &str),
    rows: &[(String, String)],
) {
    let (left, top) = at;
    let height = page.height() - top;
    let width = page.across() / 2;
    page.block(Part::new(left, top, width, height), ground);
    let inks = Inks::on(ground);
    // A tint takes contrast from the paper, so its quiet words give up less.
    let quiet = if inks.title == [255; 3] {
        inks.quiet
    } else {
        [68; 3]
    };
    let x = left + 48;
    let right = left + width - 48;
    page.words((x, top + 30), name, Letters::Plain, 30, quiet);
    let unit = if number == 1 {
        of.to_owned()
    } else {
        format!("{of}s")
    };
    let number = grouped(usize::try_from(number).unwrap_or(usize::MAX));
    let room = right - x - 12 - page.width(&unit, Letters::Plain, 30);
    let size = page.unbroken(&number, Letters::Title, 88, room);
    // Every size stands on the line the largest would.
    let y = top + 58 + (88 - size) * 1177 / 1000;
    page.words((x - 3, y), &number, Letters::Title, size, inks.title);
    let after = x + page.width(&number, Letters::Title, size) + 12;
    page.words((after, top + 118), &unit, Letters::Plain, 30, quiet);
    let from = top + 190;
    let count = i32::try_from(rows.len().max(1)).unwrap_or(1);
    let each = ((page.height() - from - 8) / count).clamp(44, 66);
    for (nth, (label, value)) in (0..).zip(rows) {
        let y = from + nth * each;
        page.fill(Part::new(x, y, right - x, 2), rule);
        let at = page.words_to((right, y + 13), value, Letters::Plain, 32, inks.title);
        let label = page.shortened(label, Letters::Plain, 30, at - 16 - x);
        page.words((x, y + 14), &label, Letters::Plain, 30, quiet);
    }
}
