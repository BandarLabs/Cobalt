//! Shared comic reading controls. Apps own their shelves, imports and durable
//! save acknowledgements; this view owns page navigation and presentation.

use kobo_comic::{profile, profile::Profiles, reader::Reader, viewport::Fit, ComicError};
use kobo_read::{Measure, Pace, Progress};
use kobo_sdk::{
    action_id, ActionId, Context, DisplayMetrics, Glyph, PictureHandle, Screen, ScreenBuilder,
    TilePicture, TileShape,
};
use std::time::Instant;

const PAGE: PictureHandle = PictureHandle(2000);
const THUMB_BASE: u32 = 2001;
/// The zoom the viewport allows, in percent, so the stepper can say which
/// end has nowhere further to go.
const MIN_ZOOM: u16 = 100;
const MAX_ZOOM: u16 = 400;
/// A page of a comic, counted as this many characters, so the book reader's
/// pace (characters a minute) times comics too: pages up for between a
/// second and a half and forty seconds are learned from.
// ponytail: one weight for every page; a text-heavy page reads slower than a
// splash page, weigh by picture detail if times run wide.
const PAGE_WEIGHT: u32 = 100;
/// The header and footer choices of the Reading options: each count, its
/// action at the head and at the foot.
const PROGRESS_CHOICES: [(Measure, &str, &str); 4] = [
    (Measure::Pages, "comic-head-pages", "comic-foot-pages"),
    (Measure::Percent, "comic-head-percent", "comic-foot-percent"),
    (Measure::Time, "comic-head-time", "comic-foot-time"),
    (Measure::Off, "comic-head-off", "comic-foot-off"),
];

#[cfg(test)]
#[path = "comic_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Mode {
    #[default]
    Page,
    /// The stock reader's menu over the page: a bar of the pages along the
    /// foot and the place in the comic standing on it.
    Menu,
    /// What the three dots in the bar open: the details and the way out.
    More,
    /// The settings, in tabs.
    Controls,
    Options,
    /// What the header and footer say, and the bar.
    Progress,
    /// Where a tap turns the page, and what else does.
    Turns,
    Details,
    Pan,
    Pages,
    Jump,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Changed,
    /// A page of the whole comic that is not in this archive, counted from 0:
    /// the owning app opens the part that holds it. Only for a view told its
    /// place with [`ComicView::number_pages`].
    Jump(usize),
    RetrySave,
    Exit,
    Elsewhere,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SaveState {
    #[default]
    Saved,
    Pending,
    Failed,
}

#[derive(Debug)]
pub struct ComicView {
    reader: Reader,
    title: String,
    metrics: DisplayMetrics,
    mode: Mode,
    picture: Option<TilePicture>,
    previews: Vec<Option<TilePicture>>,
    preview_start: usize,
    number: String,
    orientation: kobo_ui::Orientation,
    notice: Option<String>,
    /// Why the page number typed was refused, said on the keypad it was
    /// typed on until the next key.
    jump_refused: Option<String>,
    save_state: SaveState,
    /// The way the owner last turned, which is the way the next page is
    /// drawn ahead: a manga is read the one way for pages together.
    heading: bool,
    /// How long recent turns took, stage by stage, newest last. Kept so the
    /// owning app can save it where it can be read off the reader.
    timings: std::collections::VecDeque<String>,
    /// How comics are read, by profile; the one in use takes every change
    /// made to the look of the page.
    profiles: Profiles,
    /// Whether the profiles changed since the owning app last kept them.
    profiles_changed: bool,
    /// Which part of the reading menu is open: page, layout or profile.
    tab: usize,
    /// Where this archive's first page falls in the whole comic, and how
    /// many pages that has, when the archive is one part of a larger one.
    numbering: Option<(usize, usize)>,
    /// The front light, when the owning app offers it: brightness and, on a
    /// light with a warm bank, warmth, each 0 to 100. [`None`] draws no light
    /// button at all.
    light: Option<(u8, Option<u8>)>,
    /// Whether the light's popover is open.
    light_open: bool,
    /// How fast the owner reads comics, learned while this one is open, and
    /// when the page on screen was turned to.
    pace: Pace,
    shown_at: Option<Instant>,
    /// Where a tap turns the page, the same for every comic and book.
    turn_style: kobo_ui::TurnStyle,
}

impl ComicView {
    /// Opens without taking ownership of persistence or claiming a save.
    ///
    /// # Errors
    /// Returns the bounded archive admission error.
    pub fn open(context: &mut Context, bytes: Vec<u8>, title: &str) -> Result<Self, ComicError> {
        let mut view = Self::open_unpainted(context, bytes, title)?;
        view.paint(context);
        Ok(view)
    }

    /// Opens without drawing a page. A caller that is about to set colour or
    /// restore a position, each of which draws, avoids drawing the page three
    /// times (decode, resize and upload each time) before the reader sees one.
    ///
    /// # Errors
    /// Returns the bounded archive admission error.
    pub fn open_unpainted(
        context: &mut Context,
        bytes: Vec<u8>,
        title: &str,
    ) -> Result<Self, ComicError> {
        let reader = Reader::open(bytes)?;
        let title = reader
            .comic()
            .metadata
            .title
            .clone()
            .unwrap_or_else(|| title.to_owned());
        let notice = reader.comic().metadata.warning.clone();
        let view = Self {
            reader,
            title,
            metrics: context.metrics(),
            mode: Mode::Page,
            picture: None,
            previews: Vec::new(),
            preview_start: 0,
            number: String::new(),
            orientation: kobo_ui::Orientation::Portrait,
            notice,
            jump_refused: None,
            save_state: SaveState::Saved,
            heading: true,
            timings: std::collections::VecDeque::new(),
            profiles: Profiles::default(),
            profiles_changed: false,
            tab: 0,
            numbering: None,
            light: None,
            light_open: false,
            pace: Pace::default(),
            shown_at: None,
            turn_style: kobo_ui::TurnStyle::default(),
        };
        Ok(view)
    }

    /// Where a tap turns the page, as the owning app keeps it for every
    /// comic and book.
    pub const fn set_turn_style(&mut self, style: kobo_ui::TurnStyle) {
        self.turn_style = style;
    }

    /// The page-turn settings, which the reader can change here.
    #[must_use]
    pub const fn turn_style(&self) -> kobo_ui::TurnStyle {
        self.turn_style
    }

    /// The profiles the owning app kept. Their look is not put on the page:
    /// the app does that to the memory it restores, before the one drawing.
    pub fn use_profiles(&mut self, profiles: Profiles) {
        self.profiles = profiles;
    }

    /// The profiles, when they changed since this was last asked, for the
    /// owning app to keep.
    pub fn take_profiles(&mut self) -> Option<Profiles> {
        std::mem::take(&mut self.profiles_changed).then_some(self.profiles)
    }

    /// Puts a light button in the page's bar, opening brightness and warmth,
    /// set to these. Only for an app that holds the front light capability:
    /// the view sets the light itself.
    pub fn offer_light(&mut self, brightness: u8, warmth: Option<u8>) {
        self.light = Some((brightness.min(100), warmth.map(|w| w.min(100))));
    }

    /// The light's popover, on a page screen while it is open.
    fn light_popover(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let (Some((light, warmth)), true) = (self.light, self.light_open) else {
            return screen;
        };
        screen.popover("comic-light", move |popover| {
            let popover = popover
                .stepper(
                    format!("Brightness {light}%"),
                    "comic-light-dim",
                    Glyph::Minus,
                    "comic-light-brighten",
                    Glyph::Plus,
                )
                .stepper_ends(light > 0, light < 100);
            match warmth {
                Some(warmth) => popover
                    .stepper(
                        format!("Warmth {warmth}%"),
                        "comic-light-cooler",
                        Glyph::Minus,
                        "comic-light-warmer",
                        Glyph::Plus,
                    )
                    .stepper_ends(warmth > 0, warmth < 100),
                None => popover,
            }
        })
    }

    /// A tap meant for the light, if it was one: the button, the steppers,
    /// and the tap outside the open popover that closes it.
    fn light_action(&mut self, context: &mut Context, action: ActionId) -> Option<Outcome> {
        let (light, warmth) = self.light?;
        if action == action_id("comic-light") {
            self.light_open = !self.light_open;
            return Some(Outcome::Changed);
        }
        // The runtime set the light from the edge of the page: kept, and said
        // back to the device so the owning app hears the level as it always
        // does.
        if let Some(level) = (0..=100).find(|level| action == kobo_ui::light_level_action(*level)) {
            context.device().set_frontlight(level);
            self.light = Some((level, warmth));
            return Some(Outcome::Changed);
        }
        if !self.light_open {
            return None;
        }
        let step = |value: u8, up: bool| {
            if up {
                (value / 10 * 10 + 10).min(100)
            } else {
                value.saturating_sub(1) / 10 * 10
            }
        };
        if action == action_id("comic-light-dim") || action == action_id("comic-light-brighten") {
            let level = step(light, action == action_id("comic-light-brighten"));
            context.device().set_frontlight(level);
            self.light = Some((level, warmth));
        } else if let (Some(warm), true) = (
            warmth,
            action == action_id("comic-light-cooler") || action == action_id("comic-light-warmer"),
        ) {
            let level = step(warm, action == action_id("comic-light-warmer"));
            context.device().set_warmth(level);
            self.light = Some((light, Some(level)));
        } else {
            // Anything else closes it; a tap outside, which is back, does
            // only that.
            self.light_open = false;
            if action != ActionId::BACK {
                return None;
            }
        }
        Some(Outcome::Changed)
    }

    /// Numbers the pages as part of a larger comic: this archive's first
    /// page is page `first` (from 0) of `of`. A comic fetched in parts said
    /// "Page 3 of 30" of the part, not where the reader was in the book.
    pub fn number_pages(&mut self, first: usize, of: usize) {
        self.numbering = Some((first, of.max(first + self.reader.comic().pages.len())));
    }

    /// The page a page of this archive is in the whole comic, and how many
    /// pages there are.
    fn numbered(&self, page: usize) -> (usize, usize) {
        let (first, of) = self
            .numbering
            .unwrap_or((0, self.reader.comic().pages.len()));
        (first + page + 1, of)
    }

    /// Where this archive starts in the whole comic, and how many pages it has.
    fn span(&self) -> (usize, usize) {
        (
            self.numbering.map_or(0, |(first, _)| first),
            self.numbered(0).1,
        )
    }

    /// Keeps the look of the page in the profile in use.
    fn remember_look(&mut self) {
        let look = profile::Look::of(self.reader.memory());
        if self.profiles.remember(look) {
            self.profiles_changed = true;
        }
    }

    /// Chooses colour for the pages to come, drawing nothing yet.
    pub fn use_colour(&mut self, supported: bool) {
        self.reader.set_colour(supported);
    }
    #[must_use]
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }

    /// A bounded cover preview for the owning app's shelf, without moving its page.
    ///
    /// # Errors
    /// Returns the cover page's archive or image decode error.
    pub fn cover_preview(&mut self) -> Result<kobo_image::Picture, ComicError> {
        self.reader
            .thumbnail(self.reader.comic().metadata.cover.unwrap_or(0))
    }

    /// Returns bytes for an acknowledged store write owned by the app.
    ///
    /// # Errors
    /// Refuses invalid or excessive reading memory.
    pub fn memory(&self) -> Result<Vec<u8>, String> {
        self.reader.memory().encode(self.reader.comic())
    }

    pub fn set_save_state(&mut self, state: SaveState) {
        self.save_state = state;
    }

    /// Restores a position, retaining the current page and showing guidance if
    /// its record is corrupt or from a newer app.
    pub fn restore(&mut self, context: &mut Context, bytes: Option<&[u8]>) {
        if let Err(error) = self.reader.restore(bytes) {
            self.notice = Some(error);
        }
        self.paint(context);
    }
    /// Call with the result of the host identity query, not an inferred model.
    pub fn set_colour(&mut self, context: &mut Context, supported: bool) {
        self.reader.set_colour(supported);
        self.paint(context);
        if self.mode == Mode::Pages {
            self.preview(context);
        }
    }

    pub fn set_direction(&mut self, context: &mut Context, rtl: bool) {
        self.reader.memory_mut().right_to_left = rtl;
        self.paint(context);
    }
    pub fn reflow(&mut self, context: &mut Context, metrics: DisplayMetrics) {
        self.metrics = metrics;
        self.paint(context);
    }
    pub fn close(&mut self, context: &mut Context) {
        context.set_orientation(kobo_ui::Orientation::Portrait);
        context.drop_picture(PAGE);
        for index in 0..4 {
            context.drop_picture(PictureHandle(
                THUMB_BASE + u32::try_from(index).unwrap_or(0),
            ));
        }
        self.picture = None;
        self.previews.clear();
    }

    /// Where the reader is, and whether that has been kept.
    fn position(&self) -> String {
        let visible = self.reader.visible_pages(self.target_without_header());
        let position = if visible.len() == 2 {
            let ((left, of), (right, _)) = (self.numbered(visible[0]), self.numbered(visible[1]));
            format!("Pages {left}–{right} of {of}")
        } else {
            let (page, of) = self.numbered(self.reader.memory().page);
            format!("Page {page} of {of}")
        };
        match self.save_state {
            SaveState::Saved => position,
            SaveState::Pending => format!("{position} · Saving"),
            SaveState::Failed => format!("{position} · Position not saved"),
        }
    }

    fn page_header(&self) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("comic-page")
            .top_bar(&self.title)
            // The stock reader's row, right to left: the rest, the settings,
            // the light and the turn of the panel.
            .top_bar_glyph("comic-more", "More", Glyph::More)
            .top_bar_glyph("comic-settings", "Settings", Glyph::Settings)
            .reading(true)
            .owns_back(true);
        if self.light.is_some() {
            screen = screen.top_bar_glyph("comic-light", "Light", Glyph::Light);
        }
        screen = screen.top_bar_glyph("comic-rotate", "Rotate", Glyph::Refresh);
        // On a page that has the panel the position moves to the controls,
        // a tap in the middle away: a caption above the art pushed it down
        // the panel. A position that could not be saved is still said here,
        // because that is something the reader needs to know unasked.
        // A header or footer says the position instead.
        let progress = self.progress();
        if let Some(line) = self.progress_line(progress.head, progress.clock) {
            screen = screen.caption(line);
        }
        let said = progress.head != Measure::Off || progress.foot != Measure::Off;
        if (self.full_page() || said) && self.save_state != SaveState::Failed {
            screen
        } else {
            screen.secondary(self.position())
        }
    }

    /// What the header and footer say and whether the bar is drawn. A comic
    /// kept before there was a header said its place in one line under the
    /// page, in the style a tap on it had stepped to.
    fn progress(&self) -> Progress {
        let kept = self.reader.memory().foot;
        let foot = |foot| Progress {
            foot,
            ..Progress::NOTHING
        };
        match kept {
            0 => Progress::NOTHING,
            1 => foot(Measure::Pages),
            2 => foot(Measure::Percent),
            3 => Progress {
                bar: true,
                ..foot(Measure::Pages)
            },
            _ => Progress::from_bits(kept),
        }
    }

    fn set_progress(&mut self, progress: Progress) {
        self.reader.memory_mut().foot = progress.bits();
    }

    /// The comic's name and where the reader is in it, counted as `measure`
    /// asks: the header or the footer. A comic has no chapters, so both
    /// count the whole comic, as the stock reader does for a book without
    /// them. The time of day follows when `clock` asks.
    fn progress_line(&self, measure: Measure, clock: bool) -> Option<String> {
        let (page, of) = self.numbered(self.reader.memory().page);
        if of <= 1 {
            return None;
        }
        let count = match measure {
            Measure::Off => return None,
            Measure::Pages => match self
                .reader
                .visible_pages(self.target_without_header())
                .as_slice()
            {
                [left, right] => format!(
                    "{}\u{2013}{} of {of}",
                    self.numbered(*left).0,
                    self.numbered(*right).0
                ),
                _ => format!("{page} of {of}"),
            },
            Measure::Percent => format!("{}%", page * 100 / of),
            Measure::Time => match self.pace.characters_a_minute() {
                Some(rate) => {
                    let left = u32::try_from(of + 1 - page)
                        .unwrap_or(u32::MAX)
                        .saturating_mul(PAGE_WEIGHT);
                    format!(
                        "{} left",
                        kobo_read::time_to_read(left.div_ceil(rate.max(1)))
                    )
                }
                None => "Timing your reading\u{2026}".to_owned(),
            },
        };
        let count = match clock.then(kobo_read::clock_now).flatten() {
            Some(time) => format!("{count} \u{b7} {time}"),
            None => count,
        };
        let width = self.metrics.width - 2 * self.metrics.screen_margin();
        kobo_read::caption_line(&self.title, &count, |line| {
            kobo_ui::with_text_scale(self.metrics.text_scale, || {
                kobo_ui::wrap_text_in(line, width, kobo_ui::FontSize::Note, kobo_ui::Face::Text)
                    .len()
                    == 1
            })
        })
    }

    /// The line under the page, in the style a tap on it stepped to, pushed
    /// to the foot when `fill`. Measured without the fill, which would
    /// count the whole page as taken.
    fn with_foot(&self, screen: ScreenBuilder, fill: bool) -> ScreenBuilder {
        let progress = self.progress();
        let line = self.progress_line(progress.foot, false);
        if line.is_none() && !progress.bar {
            return screen;
        }
        let mut screen = if fill { screen.fill() } else { screen };
        if let Some(line) = line {
            screen = screen.caption(line);
        }
        if progress.bar {
            let (page, of) = self.numbered(self.reader.memory().page);
            screen = screen.progress(u8::try_from(page * 100 / of.max(1)).unwrap_or(100));
        }
        screen
    }
    fn target_without_header(&self) -> (u32, u32) {
        (
            u32::try_from(self.metrics.width.max(1)).unwrap_or(1),
            u32::try_from(self.metrics.height.max(1)).unwrap_or(1),
        )
    }
    /// Whether the reader has asked for the page to have the panel to itself.
    ///
    /// Kept with the comic's own reading position rather than shared with the
    /// prose reader: the two keep separate records, and a page of art and a
    /// page of prose are not obliged to want the same thing.
    fn full_page(&self) -> bool {
        self.reader.memory().full_page
    }

    fn target(&self) -> (u32, u32) {
        // Decoded for the panel, not for the panel less a bar. A page fitted
        // under a header and then drawn without one is not bigger, it is the
        // same page with the header's height as white space beneath it: the
        // layout never scales a picture up to fill the room it is given.
        // Moving the page puts its controls under it whatever the page was
        // asked for, so they are measured in; a full page sized for the
        // whole panel pushed them off it.
        let alone = self.full_page() && self.mode != Mode::Pan;
        if alone && self.progress() == Progress::NOTHING {
            return self.target_without_header();
        }
        let mut header = self.page_header();
        if self.mode == Mode::Pan {
            header = header
                .buttons([("comic-left", "Left"), ("comic-right", "Right")])
                .buttons([("comic-up", "Up"), ("comic-down", "Down")])
                .bottom_action("comic-read", "Read");
        } else {
            header = self.with_foot(header, false);
        }
        let screen = header.build().with_auto_hidden_top_bar(alone);
        let layout = screen.layout_with(&self.metrics, &measured_chrome(&screen));
        (
            u32::try_from(layout.content.width.max(1)).unwrap_or(1),
            u32::try_from(
                (layout.content.height
                    - layout.content_used()
                    - 3 * self.metrics.space(kobo_ui::Space::Small))
                .max(1),
            )
            .unwrap_or(1),
        )
    }

    /// The reading controls, with the name of each group when `named`, and
    /// the three groups side by side when `columns`.
    /// The reading menu: the page, then tabs for where in the comic, how the
    /// page is laid out, and which profile it is read with. `preview` is the
    /// most the page may take, in millimetres, and 0 leaves it out. `paired`
    /// sets the layout choices two to a row, for a panel held sideways.
    #[allow(clippy::too_many_lines, reason = "one tabbed menu, built in one place")]
    /// The stock reader's menu over the page: the pages and a way to one
    /// along the foot, and where the comic is standing on them.
    fn menu(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let (at, of) = self.numbered(self.reader.memory().page);
        let read = u8::try_from(at.saturating_mul(100) / of.max(1))
            .unwrap_or(100)
            .min(100);
        screen
            .action_bar_marked([
                ("comic-pages", "All pages", Some(Glyph::Grid)),
                ("comic-jump", "Go to page", Some(Glyph::Book)),
            ])
            .popover("comic-pages", move |panel| {
                panel
                    .stepper(
                        self.position(),
                        "comic-previous",
                        Glyph::Previous,
                        "comic-next",
                        Glyph::Next,
                    )
                    .stepper_ends(at > 1, at < of)
                    .stepper_track(read)
            })
    }

    #[allow(clippy::too_many_lines)]
    fn controls(&self, preview: u16, paired: bool) -> Screen {
        let memory = self.reader.memory();
        let mut screen = ScreenBuilder::new("comic-controls")
            .top_bar("Reading")
            .top_bar_action("comic-close", "Close comic")
            .owns_back(true);
        if self.notice.is_some() {
            screen = screen.top_bar_action("comic-details", "Details");
        }
        if let (Some(picture), true) = (self.picture, preview > 0) {
            screen = screen.unframed_picture(picture, preview);
        }
        screen = screen.tabs(
            self.tab,
            [
                ("comic-tab-0", "Reading"),
                ("comic-tab-1", "Layout"),
                ("comic-tab-2", "Profile"),
            ],
        );
        screen = match self.tab {
            1 => {
                type Part = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>;
                let zoom = memory.viewport.zoom();
                let (rtl, spreads, width, alone) = (
                    usize::from(memory.right_to_left),
                    usize::from(memory.spreads),
                    usize::from(memory.viewport.fit != Fit::Page),
                    usize::from(memory.full_page),
                );
                let smooth = usize::from(memory.smooth);
                let mut parts: Vec<Part> = vec![
                    Box::new(move |s: ScreenBuilder| {
                        s.segmented(
                            rtl,
                            [
                                ("comic-ltr", "Left to right"),
                                ("comic-rtl", "Right to left"),
                            ],
                        )
                    }),
                    Box::new(move |s: ScreenBuilder| {
                        s.segmented(
                            spreads,
                            [("comic-single", "One page"), ("comic-two", "Two pages")],
                        )
                    }),
                    Box::new(move |s: ScreenBuilder| {
                        s.segmented(
                            width,
                            [
                                ("comic-fit-page", "Fit page"),
                                ("comic-fit-width", "Fit width"),
                            ],
                        )
                    }),
                    Box::new(move |s: ScreenBuilder| {
                        s.segmented(
                            alone,
                            [("comic-bar", "With bar"), ("comic-alone", "Page alone")],
                        )
                    }),
                    Box::new(move |s: ScreenBuilder| {
                        s.stepper(
                            format!("Zoom {zoom}%"),
                            "comic-zoom-out",
                            Glyph::Minus,
                            "comic-zoom-in",
                            Glyph::Plus,
                        )
                        .stepper_ends(zoom > MIN_ZOOM, zoom < MAX_ZOOM)
                    }),
                    Box::new(|s: ScreenBuilder| {
                        s.buttons([("comic-pan", "Move page"), ("comic-rotate", "Rotate")])
                    }),
                ];
                // Only a colour panel has a filter to make rainbows of fine
                // screentones, so only there is there a choice to offer.
                if self.reader.colour() {
                    parts.insert(
                        4,
                        Box::new(move |s: ScreenBuilder| {
                            s.segmented(
                                smooth,
                                [
                                    ("comic-sharp", "Sharp tones"),
                                    ("comic-smooth", "Smooth tones"),
                                ],
                            )
                        }),
                    );
                }
                if paired {
                    let mut parts = parts.into_iter();
                    let mut screen = screen;
                    while let Some(left) = parts.next() {
                        screen = match parts.next() {
                            Some(right) => screen.band(
                                kobo_sdk::BandAlign::Top,
                                [
                                    (kobo_sdk::SlotWidth::Fill, left),
                                    (kobo_sdk::SlotWidth::Fill, right),
                                ],
                            ),
                            None => left(screen),
                        };
                    }
                    screen
                } else {
                    parts.into_iter().fold(screen, |screen, part| part(screen))
                }
            }
            2 => screen
                .segmented(
                    self.profiles.active,
                    profile::NAMES
                        .iter()
                        .enumerate()
                        .map(|(n, name)| (format!("comic-profile-{n}"), *name)),
                )
                .secondary(
                    "What you change while reading is kept in this profile, \
                     and the next comic opens with it.",
                )
                .button("comic-profile-reset", "Reset this profile"),
            // Where the comic is and how to go elsewhere is the menu over the
            // page now, as in the stock reader.
            _ => screen.buttons([
                ("comic-progress", "Header and footer"),
                (kobo_read::turns::OPEN, "Page turns"),
            ]),
        };
        screen
            .bottom_action(
                if self.save_state == SaveState::Failed {
                    "comic-save-retry"
                } else {
                    "comic-read"
                },
                if self.save_state == SaveState::Failed {
                    "Retry saving"
                } else {
                    "Back to the page"
                },
            )
            .build()
    }

    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "one explicit map of reader modes to screens"
    )]
    pub fn screen(&self) -> Screen {
        match self.mode {
            Mode::Page | Mode::Pan | Mode::Menu | Mode::More => {
                let mut screen = self.page_header();
                if let Some(picture) = self.picture {
                    let max_mm = u16::try_from(
                        u64::from(self.target().1) * 254
                            / (u64::try_from(self.metrics.pixels_per_inch)
                                .unwrap_or(300)
                                .max(1)
                                * 10),
                    )
                    .unwrap_or(u16::MAX);
                    screen = if self.full_page()
                        && self.mode != Mode::Pan
                        && self.progress() == Progress::NOTHING
                    {
                        screen.full_bleed_picture(picture, max_mm)
                    } else {
                        screen.unframed_picture(picture, max_mm)
                    };
                } else {
                    screen = screen.text(self.notice.as_deref().unwrap_or(
                        "This page could not be shown. Use Reading to choose another page.",
                    ));
                }
                if self.mode == Mode::Pan {
                    return screen
                        .buttons([("comic-left", "Left"), ("comic-right", "Right")])
                        .buttons([("comic-up", "Up"), ("comic-down", "Down")])
                        .bottom_action("comic-read", "Read")
                        .build();
                }
                let (previous, next) = if self.reader.memory().right_to_left {
                    ("comic-next", "comic-previous")
                } else {
                    ("comic-previous", "comic-next")
                };
                let screen = match self.mode {
                    Mode::Menu => self.menu(screen),
                    Mode::More => screen.popover("comic-more", |more| {
                        let more = if self.notice.is_some() {
                            more.button("comic-details", "Details")
                        } else {
                            more
                        };
                        more.button("comic-close", "Close comic")
                    }),
                    _ => screen,
                };
                self.light_popover(self.with_foot(screen, true))
                    .page_turns(previous, next)
                    .reading_menu("comic-controls")
                    .turn_style(self.turn_style)
                    .edge_light()
                    // The strip at the foot steps the line under the page.
                    .reading_foot("comic-foot")
                    .build()
                    // Kept up while the light is open, so the popover has the
                    // button it hangs from.
                    .with_auto_hidden_top_bar(
                        self.full_page() && !self.light_open && self.mode == Mode::Page,
                    )
            }
            // Grouped by what each control is for: how large the page is
            // drawn, which page it is, and how the comic is read. Eight equal
            // buttons in a block gave the fit, which is a choice of two, the
            // look of two more commands, and the zoom, which is a number, the
            // look of two places to go. Back to the page is the one thing
            // set apart, at the foot. Where the panel is too short for the
            // group names, held sideways at the larger text sizes, the groups
            // keep their order and lose their names.
            // The page above, smaller, and the menu under it: as large a page
            // as leaves the menu room, and none at all when nothing else fits.
            Mode::Controls => {
                let fits = |screen: &Screen| {
                    !screen
                        .diagnostics(&self.metrics, &measured_chrome(screen))
                        .has_errors()
                };
                [(70, false), (55, false), (40, false), (0, false), (0, true)]
                    .into_iter()
                    .map(|(preview, paired)| self.controls(preview, paired))
                    .find(fits)
                    .unwrap_or_else(|| self.controls(0, true))
            }
            Mode::Details => ScreenBuilder::new("comic-details")
                .top_bar("Comic details")
                .owns_back(true)
                .text(self.notice.as_deref().unwrap_or("No further details."))
                .bottom_action("comic-read", "Read")
                .build(),
            // Each setting is a switch that says what it is and shows
            // whether it is on. Buttons named after the current state read as
            // the thing a tap would do, which was the opposite.
            // The stock reader's Reading progress: what the header and the
            // footer count, and the bar.
            Mode::Turns => {
                let mut screen = kobo_read::turns::screen(
                    "comic-turns",
                    self.turn_style,
                    kobo_read::short_panel(&self.metrics),
                );
                screen.owns_back = true;
                screen
            }
            Mode::Progress => {
                let progress = self.progress();
                let selected = |measure: Measure| {
                    PROGRESS_CHOICES
                        .iter()
                        .position(|choice| choice.0 == measure)
                        .unwrap_or(0)
                };
                let labels = Measure::CHOICES.map(|(_, _, _, label)| label);
                let mut screen = ScreenBuilder::new("comic-progress")
                    .top_bar("Reading progress")
                    .owns_back(true)
                    .section("Header")
                    .toggle(
                        "comic-head-shown",
                        "Show header",
                        "Where you are in the comic, over the page.",
                        progress.head != Measure::Off,
                    );
                if progress.head != Measure::Off {
                    screen = screen
                        .segmented(
                            selected(progress.head),
                            PROGRESS_CHOICES[..3]
                                .iter()
                                .zip(labels)
                                .map(|(&(_, head, _), label)| (head, label)),
                        )
                        .toggle("comic-head-clock", "Clock", "", progress.clock);
                }
                screen
                    .section("Footer")
                    .segmented(
                        selected(progress.foot),
                        PROGRESS_CHOICES
                            .iter()
                            .zip(labels)
                            .map(|(&(_, _, foot), label)| (foot, label)),
                    )
                    .toggle(
                        "comic-progress-bar",
                        "Progress bar",
                        "A bar along the foot of the page that fills as you read",
                        progress.bar,
                    )
                    .bottom_action("comic-read", "Read")
                    .build()
            }
            Mode::Options => {
                let memory = self.reader.memory();
                ScreenBuilder::new("comic-options")
                    .top_bar("Reading options")
                    .owns_back(true)
                    .toggle(
                        "comic-direction",
                        "Read right to left",
                        "For manga and other comics drawn that way",
                        memory.right_to_left,
                    )
                    .toggle(
                        "comic-spreads",
                        "Two-page spreads",
                        "With the page turned sideways. Covers stay on their own.",
                        memory.spreads,
                    )
                    .toggle(
                        "comic-full-page",
                        "Page on its own",
                        "No bar over the page until you tap the top",
                        memory.full_page,
                    )
                    .button("comic-rotate", "Rotate page")
                    .bottom_action("comic-read", "Read")
                    .build()
            }
            Mode::Pages => ScreenBuilder::new("comic-pages")
                .top_bar("Pages")
                .owns_back(true)
                .picture_tiles(
                    TileShape::Portrait,
                    (0..self.previews.len()).map(|index| {
                        (
                            format!("comic-page-{index}"),
                            format!("Page {}", self.numbered(self.preview_start + index).0),
                            Glyph::Book,
                            self.previews[index],
                        )
                    }),
                )
                .band(
                    kobo_sdk::BandAlign::Middle,
                    [
                        // Past either end of this part is the part beside it.
                        (
                            "comic-thumbs-previous",
                            "Previous",
                            self.preview_start > 0 || self.span().0 > 0,
                        ),
                        (
                            "comic-thumbs-next",
                            "Next",
                            self.numbered(self.preview_start + self.thumbs() - 1).0 < self.span().1,
                        ),
                    ]
                    .map(|(name, label, enabled)| {
                        (kobo_sdk::SlotWidth::Fill, move |slot: ScreenBuilder| {
                            slot.button_with_state(
                                name,
                                label,
                                if enabled {
                                    kobo_sdk::ControlState::Enabled
                                } else {
                                    kobo_sdk::ControlState::Disabled
                                },
                            )
                        })
                    }),
                )
                .bottom_action("comic-read", "Return to reading")
                .build(),
            Mode::Jump => ScreenBuilder::new("comic-jump")
                .top_bar("Go to page")
                .owns_back(true)
                .compose(|screen| match &self.jump_refused {
                    Some(refused) => {
                        screen.banner(kobo_sdk::BannerLevel::Attention, refused.clone())
                    }
                    None => screen,
                })
                .secondary(format!("Enter a page from 1 to {}", self.span().1))
                .heading(if self.number.is_empty() {
                    "Page number".into()
                } else {
                    self.number.clone()
                })
                .grid(
                    if self.metrics.width > self.metrics.height {
                        6
                    } else {
                        3
                    },
                    false,
                    (1..=9)
                        .map(|n| (format!("comic-digit-{n}"), n.to_string()))
                        .chain([
                            ("comic-delete".into(), "Delete".into()),
                            ("comic-digit-0".into(), "0".into()),
                            ("comic-go".into(), "Go".into()),
                        ]),
                )
                .build(),
        }
    }

    fn paint(&mut self, context: &mut Context) {
        let target = self.target();
        let started = std::time::Instant::now();
        let _ = self.reader.take_decode_time();
        match self.reader.render(target) {
            Ok(picture) => {
                let rendered = started.elapsed();
                let decoded = self.reader.take_decode_time();
                let (width, height, colour) = (
                    picture.width(),
                    picture.height(),
                    picture.colour().is_some(),
                );
                self.picture = put_page(context, PAGE, picture);
                self.note(format!(
                    "paint p{} ahead={} decode={}ms draw={}ms put={}ms {width}x{height}{}",
                    self.reader.memory().page + 1,
                    self.reader.last_was_ahead(),
                    decoded.as_millis(),
                    rendered.saturating_sub(decoded).as_millis(),
                    started.elapsed().saturating_sub(rendered).as_millis(),
                    if colour { " colour" } else { " grey" },
                ));
                if self.picture.is_none() {
                    self.notice = Some(
                        "There is not enough picture memory. Close and reopen this comic.".into(),
                    );
                }
            }
            Err(error) => {
                self.picture = None;
                self.notice = Some(error.to_string());
            }
        }
    }
    /// How many pages the page list shows at once: one row of portrait
    /// tiles, as many as the panel fits across.
    fn thumbs(&self) -> usize {
        self.metrics.grid_columns(TileShape::Portrait).clamp(2, 4)
    }

    /// Each page in the list is drawn at the size of its tile. Fitted to a
    /// fixed stamp, they came out a fraction of the tile on a Clara.
    fn preview(&mut self, context: &mut Context) {
        for handle in 0..4 {
            context.drop_picture(PictureHandle(THUMB_BASE + handle));
        }
        self.previews.clear();
        let thumbs = self.thumbs();
        let across = u32::try_from(thumbs).unwrap_or(2);
        let width = u32::try_from(self.metrics.content_width().max(1)).unwrap_or(1) / across;
        let height = width.saturating_mul(3) / 2;
        for index in
            self.preview_start..(self.preview_start + thumbs).min(self.reader.comic().pages.len())
        {
            let handle =
                PictureHandle(THUMB_BASE + u32::try_from(index - self.preview_start).unwrap_or(0));
            let preview = self
                .reader
                .thumbnail_within(index, width, height)
                .ok()
                .and_then(|p| put_page(context, handle, p));
            self.previews.push(preview);
        }
    }

    /// Draws the page the next turn will show while the owner is still on this
    /// one, so the turn does not wait for it. True when a page was drawn.
    pub fn prefetch(&mut self) -> bool {
        if self.mode != Mode::Page {
            return false;
        }
        let started = std::time::Instant::now();
        let _ = self.reader.take_decode_time();
        let drawn = self
            .reader
            .prefetch(self.heading, self.target())
            .unwrap_or(false);
        if drawn {
            let decoded = self.reader.take_decode_time();
            self.note(format!(
                "ahead decode={}ms draw={}ms",
                decoded.as_millis(),
                started.elapsed().saturating_sub(decoded).as_millis()
            ));
        }
        drawn
    }

    fn note(&mut self, line: String) {
        if self.timings.len() >= 60 {
            self.timings.pop_front();
        }
        self.timings.push_back(line);
    }

    /// Recent timings, one line each, for the owning app to keep.
    #[must_use]
    pub fn timings(&self) -> String {
        self.timings.iter().fold(String::new(), |mut all, line| {
            all.push_str(line);
            all.push('\n');
            all
        })
    }

    /// Adds a line of the owning app's own to the timings.
    pub fn note_timing(&mut self, line: String) {
        self.note(line);
    }

    pub fn turn(&mut self, context: &mut Context, forward: bool) -> bool {
        self.heading = forward;
        let pages = self
            .reader
            .visible_pages(self.target_without_header())
            .len()
            .max(1);
        let changed = self.reader.turn(forward, self.target());
        if changed {
            // How long the pages turned from were up says how fast the owner
            // reads, as a book's pages do.
            let now = Instant::now();
            if let (true, Some(shown)) = (forward, self.shown_at) {
                let millis =
                    u64::try_from(now.duration_since(shown).as_millis()).unwrap_or(u64::MAX);
                let weight = u32::try_from(pages)
                    .unwrap_or(1)
                    .saturating_mul(PAGE_WEIGHT);
                self.pace.took(weight, millis);
            }
            self.shown_at = Some(now);
            self.notice = None;
            self.paint(context);
        }
        changed
    }

    fn jump_action(&mut self, context: &mut Context, action: ActionId) -> Outcome {
        if let Some(digit) = (0..=9).find(|n| action == action_id(&format!("comic-digit-{n}"))) {
            if self.number.len() < 4 {
                self.number.push(char::from(b'0' + digit));
            }
        } else if action == action_id("comic-delete") {
            self.number.pop();
        } else if action == action_id("comic-go") {
            // Numbered in the whole comic: a page in another part is the
            // owning app's to open.
            let (first, total) = self.span();
            let here = first..first + self.reader.comic().pages.len();
            match self
                .number
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .filter(|&n| n < total)
            {
                Some(page) if here.contains(&page) => {
                    self.reader.jump(page - first);
                    self.mode = Mode::Page;
                    self.notice = None;
                    self.paint(context);
                }
                Some(page) => {
                    self.mode = Mode::Page;
                    self.number.clear();
                    return Outcome::Jump(page);
                }
                None => {
                    self.jump_refused = Some(format!("Choose a page from 1 to {total}."));
                    self.number.clear();
                }
            }
            return Outcome::Changed;
        } else {
            return Outcome::Elsewhere;
        }
        self.jump_refused = None;
        Outcome::Changed
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one exhaustive reader action dispatcher"
    )]
    pub fn act(&mut self, context: &mut Context, action: ActionId) -> Outcome {
        if action == action_id("comic-save-retry") && self.save_state == SaveState::Failed {
            return Outcome::RetrySave;
        }
        if matches!(self.mode, Mode::Menu | Mode::More) && action == action_id("comic-light") {
            self.mode = Mode::Page;
        }
        if self.mode == Mode::Page {
            if let Some(outcome) = self.light_action(context, action) {
                return outcome;
            }
        }
        if action == ActionId::BACK {
            if self.mode == Mode::Page {
                return Outcome::Exit;
            }
            self.mode = Mode::Page;
            self.paint(context);
            return Outcome::Changed;
        }
        // The way out from the controls: the page has no back button of its own.
        if action == action_id("comic-close") {
            return Outcome::Exit;
        }
        if self.mode == Mode::Jump {
            return self.jump_action(context, action);
        }
        for index in 0..self.previews.len() {
            if self.mode == Mode::Pages && action == action_id(&format!("comic-page-{index}")) {
                self.reader.jump(self.preview_start + index);
                self.mode = Mode::Page;
                self.notice = None;
                self.paint(context);
                return Outcome::Changed;
            }
        }
        let name = [
            "comic-controls",
            "comic-more",
            "comic-settings",
            "comic-options",
            "comic-details",
            "comic-pan",
            "comic-rotate",
            "comic-read",
            "comic-pages",
            "comic-jump",
            "comic-fit-page",
            "comic-fit-width",
            "comic-zoom-in",
            "comic-zoom-out",
            "comic-left",
            "comic-right",
            "comic-up",
            "comic-down",
            "comic-direction",
            "comic-spreads",
            "comic-full-page",
            "comic-next",
            "comic-previous",
            "comic-thumbs-next",
            "comic-thumbs-previous",
            "comic-ltr",
            "comic-rtl",
            "comic-single",
            "comic-two",
            "comic-bar",
            "comic-alone",
            "comic-profile-reset",
            "comic-sharp",
            "comic-smooth",
            "comic-foot",
            "comic-progress",
            "comic-progress-bar",
            "comic-head-shown",
            "comic-head-clock",
        ]
        .into_iter()
        .find(|name| action_id(name) == action);
        // The header and footer choices of the Reading options.
        if let Some(&(measure, head, _)) = PROGRESS_CHOICES
            .iter()
            .find(|(_, head, foot)| action == action_id(head) || action == action_id(foot))
        {
            let mut progress = self.progress();
            if action == action_id(head) {
                progress.head = measure;
            } else {
                progress.foot = measure;
            }
            self.set_progress(progress);
            self.remember_look();
            return Outcome::Changed;
        }
        // Where a tap turns the page, shared with the book reader.
        if action == action_id(kobo_read::turns::OPEN) {
            self.mode = Mode::Turns;
            return Outcome::Changed;
        }
        if let Some(style) = kobo_read::turns::names()
            .iter()
            .find(|name| action_id(name) == action)
            .and_then(|name| kobo_read::turns::apply(self.turn_style, name))
        {
            self.turn_style = style;
            return Outcome::Changed;
        }
        // The parts of the reading menu, and the profiles: numbered.
        if let Some(tab) = (0..3).find(|n| action == action_id(&format!("comic-tab-{n}"))) {
            self.tab = tab;
            return Outcome::Changed;
        }
        if let Some(chosen) =
            (0..profile::NAMES.len()).find(|n| action == action_id(&format!("comic-profile-{n}")))
        {
            if chosen != self.profiles.active {
                self.profiles.active = chosen;
                self.profiles_changed = true;
                self.profiles.look().apply(self.reader.memory_mut());
                self.paint(context);
            }
            return Outcome::Changed;
        }
        let Some(name) = name else {
            return Outcome::Elsewhere;
        };
        match name {
            // The middle of the page opens the menu, and puts it away again.
            "comic-controls" => {
                self.mode = if self.mode == Mode::Menu {
                    Mode::Page
                } else {
                    Mode::Menu
                };
            }
            "comic-more" => {
                self.mode = if self.mode == Mode::More {
                    Mode::Page
                } else {
                    Mode::More
                };
            }
            "comic-settings" => self.mode = Mode::Controls,
            "comic-options" => self.mode = Mode::Options,
            "comic-progress" => self.mode = Mode::Progress,
            "comic-details" => self.mode = Mode::Details,
            "comic-read" => self.mode = Mode::Page,
            "comic-pan" => self.mode = Mode::Pan,
            "comic-rotate" => {
                self.orientation = if self.orientation == kobo_ui::Orientation::Portrait {
                    kobo_ui::Orientation::Landscape
                } else {
                    kobo_ui::Orientation::Portrait
                };
                self.metrics = context.metrics().oriented(self.orientation);
                context.set_orientation(self.orientation);
                self.mode = Mode::Page;
            }
            "comic-pages" => {
                self.mode = Mode::Pages;
                self.preview_start = self.reader.memory().page / self.thumbs() * self.thumbs();
                self.preview(context);
            }
            "comic-jump" => {
                self.mode = Mode::Jump;
                self.number.clear();
                self.jump_refused = None;
            }
            "comic-fit-page" => self.reader.memory_mut().viewport.reset(Fit::Page),
            "comic-fit-width" => self.reader.memory_mut().viewport.reset(Fit::Width),
            "comic-zoom-in" => self.reader.memory_mut().viewport.zoom_by(25),
            "comic-zoom-out" => self.reader.memory_mut().viewport.zoom_by(-25),
            "comic-left" => {
                self.reader.memory_mut().viewport.pan(-2500, 0);
            }
            "comic-right" => {
                self.reader.memory_mut().viewport.pan(2500, 0);
            }
            "comic-up" => {
                self.reader.memory_mut().viewport.pan(0, -2500);
            }
            "comic-down" => {
                self.reader.memory_mut().viewport.pan(0, 2500);
            }
            "comic-ltr" => self.reader.memory_mut().right_to_left = false,
            "comic-rtl" => self.reader.memory_mut().right_to_left = true,
            "comic-single" => self.reader.memory_mut().spreads = false,
            "comic-two" => self.reader.memory_mut().spreads = true,
            "comic-sharp" => self.reader.memory_mut().smooth = false,
            "comic-smooth" => self.reader.memory_mut().smooth = true,
            "comic-foot" => {
                let mut progress = self.progress();
                progress.foot = progress.foot.next();
                self.set_progress(progress);
            }
            "comic-progress-bar" => {
                let mut progress = self.progress();
                progress.bar = !progress.bar;
                self.set_progress(progress);
            }
            "comic-head-shown" => {
                let mut progress = self.progress();
                progress.head = if progress.head == Measure::Off {
                    Measure::Pages
                } else {
                    Measure::Off
                };
                self.set_progress(progress);
            }
            "comic-head-clock" => {
                let mut progress = self.progress();
                progress.clock = !progress.clock;
                self.set_progress(progress);
            }
            "comic-bar" => self.reader.memory_mut().full_page = false,
            "comic-alone" => self.reader.memory_mut().full_page = true,
            "comic-profile-reset" => {
                profile::DEFAULTS[self.profiles.active].apply(self.reader.memory_mut());
            }
            "comic-direction" => {
                self.reader.memory_mut().right_to_left = !self.reader.memory().right_to_left;
            }
            "comic-spreads" => self.reader.memory_mut().spreads = !self.reader.memory().spreads,
            "comic-full-page" => {
                self.reader.memory_mut().full_page = !self.reader.memory().full_page;
            }
            "comic-next" => {
                self.turn(context, true);
                return Outcome::Changed;
            }
            "comic-previous" => {
                self.turn(context, false);
                return Outcome::Changed;
            }
            "comic-thumbs-next" => {
                let (first, total) = self.span();
                let len = self.reader.comic().pages.len();
                if self.preview_start + self.thumbs() < len {
                    self.preview_start += self.thumbs();
                    self.preview(context);
                } else if first + len < total {
                    self.mode = Mode::Page;
                    return Outcome::Jump(first + len);
                }
            }
            "comic-thumbs-previous" => {
                let first = self.span().0;
                if self.preview_start > 0 {
                    self.preview_start = self.preview_start.saturating_sub(self.thumbs());
                    self.preview(context);
                } else if first > 0 {
                    self.mode = Mode::Page;
                    return Outcome::Jump(first - 1);
                }
            }
            _ => {}
        }
        self.remember_look();
        if matches!(
            self.mode,
            Mode::Page | Mode::Menu | Mode::More | Mode::Controls | Mode::Pan
        ) {
            self.paint(context);
        }
        Outcome::Changed
    }
}

/// The frame the runtime draws around `screen`, measured with its status
/// strip unless the screen is a reading page, which is drawn without one.
/// Measured with no strip at all, the controls fitted here and ran off the
/// panel on the reader.
fn measured_chrome(screen: &Screen) -> kobo_ui::Chrome {
    if screen.reading {
        kobo_ui::Chrome::for_screen(screen, false, None)
    } else {
        kobo_ui::Chrome::measuring(true)
    }
}

/// Keep RGB only when its bounded wire representation fits. Otherwise reduce
/// its dimensions, preserving aspect ratio and color instead of dropping it.
fn put_page(
    context: &mut Context,
    handle: PictureHandle,
    mut picture: kobo_image::Picture,
) -> Option<TilePicture> {
    if picture.colour().is_some() {
        let max_pixels = kobo_sdk::MAX_PICTURE_BYTES / 3;
        while picture.grey().len() > max_pixels {
            // The quick resampler: this runs on every page that is a little
            // too big for the wire, which a full panel of colour is.
            picture = picture
                .fit_page(
                    (picture.width() * 9 / 10).max(1),
                    (picture.height() * 9 / 10).max(1),
                )
                .ok()?;
        }
        context.put_colour_picture(
            handle,
            picture.width(),
            picture.height(),
            picture.into_colour()?,
        )
    } else {
        context.put_picture(
            handle,
            picture.width(),
            picture.height(),
            picture.into_grey(),
        )
    }
}
