//! Star Chart: the whole sky for any place, date and hour, on one page.
//!
//! A paper star wheel does one thing a phone does badly: it can be read in the
//! dark without spoiling the eyes for the sky. This is that wheel, printed
//! white on black, with the planets and the Moon worked out for the moment and
//! a closer page behind every constellation.
//!
//! The charts are pictures drawn here and handed to the runtime whole. The
//! controls under them are part of the drawing, because a white bar at the
//! foot of a black page would undo the reason for the black page.

// The charts turn angles into pixels and stars into bytes. Every such cast is
// of a value already held inside the page or the panel's range of greys.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
// The orbital formulas keep the letters their published sources use.
#![allow(clippy::many_single_char_names, clippy::similar_names)]

mod canvas;
mod catalogue;
mod close;
mod lettering;
mod marks;
mod moment;
mod pages;
mod places;
mod settings;
mod sky;
mod tonight;
mod whole;

use catalogue::Catalogue;
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::{PictureHandle, PictureLink};
use lettering::Lettering;
use moment::{Moment, DAY};
use pages::{Search, MOST_FOUND};
use places::Place;
use settings::{Faintest, Settings};
use sky::Observer;
use std::process::ExitCode;
use tonight::{Night, Post};
use whole::{Captions, Dome, COMPASS};

const SETTINGS: &str = "settings";
/// Not typeset: the chart has its own white on black setting, and a page already
/// black would turn white on a dark screen.
const CHART: PictureHandle = PictureHandle(1);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Page {
    #[default]
    Sky,
    /// One constellation, by its place in the catalogue.
    Close(usize),
    Tonight,
    Moment,
    Place,
    /// Whether the second half is on screen, where there are two.
    Options(bool),
    Sources(usize),
}

struct App {
    clock: Box<dyn Clock>,
    sky: Catalogue,
    /// The faces, and the scale they were built for.
    letters: Option<(f32, Lettering)>,
    settings: Settings,
    /// Set once the saved settings have been read. Nothing is drawn or saved
    /// before, so that a slow read cannot lose the owner's place.
    ready: bool,
    unsaved: bool,
    page: Page,
    entry: TextEntry,
    search: Search,
}

impl App {
    fn new(clock: Box<dyn Clock>) -> Self {
        Self {
            clock,
            sky: Catalogue::load(),
            letters: None,
            settings: Settings::default(),
            ready: false,
            unsaved: false,
            page: Page::Sky,
            entry: TextEntry::new().opened_by("find-place"),
            search: Search::default(),
        }
    }

    /// Minutes the clock at the place is ahead of Greenwich: the owner's
    /// figure, or the reader's own.
    fn ahead(&self) -> i16 {
        self.settings.ahead.unwrap_or_else(|| {
            self.clock
                .now()
                .map_or(0, |snapshot| snapshot.utc_offset_minutes)
        })
    }

    fn now(&self) -> Moment {
        let unix = self
            .clock
            .now()
            .map_or(0, |snapshot| snapshot.unix_millis / 60_000);
        let unix = i64::try_from(unix).unwrap_or(0);
        Moment::from_minutes(unix + i64::from(self.ahead()))
    }

    fn moment(&self) -> Moment {
        self.settings.chosen.unwrap_or_else(|| self.now())
    }

    fn post(&self) -> Post {
        let place = self.settings.place.as_ref();
        Post {
            latitude: place.map_or(0.0, |place| place.latitude),
            longitude: place.map_or(0.0, |place| place.longitude),
            ahead: self.ahead(),
        }
    }

    /// Goes back to following the clock when the chosen hour is more than a
    /// day gone. Last week's sky is not what anybody opens a chart for, while
    /// a night picked out ahead of time should still be there.
    fn drop_a_past_moment(&mut self) {
        let yesterday = self.now().moved(-DAY);
        if self
            .settings
            .chosen
            .is_some_and(|chosen| chosen < yesterday)
        {
            self.settings.chosen = None;
        }
    }

    fn save(&self, context: &mut Context) {
        context.store().save(SETTINGS, self.settings.encode());
    }

    fn show(&mut self, context: &mut Context) {
        // Without a place there is no sky to draw, so asking for it is the
        // first screen and the only one until it is answered.
        let page = if self.settings.place.is_none() {
            Page::Place
        } else {
            self.page
        };
        let screen = match page {
            Page::Sky | Page::Close(_) | Page::Tonight => self.chart(context, page),
            Page::Moment => pages::moment(self.moment()),
            Page::Place => pages::place(
                context,
                &self.settings,
                self.ahead(),
                (&self.entry, &self.search),
                self.unsaved,
            ),
            Page::Options(further) => {
                pages::options(context, &self.settings, self.unsaved, further)
            }
            Page::Sources(page) => {
                let (screen, page) = pages::sources(context, page);
                self.page = Page::Sources(page);
                screen
            }
        };
        context.set_screen(screen);
    }

    /// Has the faces ready at the size this page needs them.
    fn load_letters(&mut self, context: &Context, size: (usize, usize)) {
        // Larger type is honoured half way: the stars leave only so much room
        // between them, and a name twice as wide covers what it names.
        let larger = (context.metrics().text_scale.percent() - 100) as f32 / 200.0;
        let scale = marks::scale_of(size) * (1.0 + larger.clamp(-0.1, 0.2));
        let built = self
            .letters
            .as_ref()
            .is_some_and(|(built, _)| (built - scale).abs() < 0.001);
        if !built {
            self.letters = Some((scale, Lettering::new(scale)));
        }
    }

    /// Draws one of the three charts and wraps it in a screen.
    fn chart(&mut self, context: &mut Context, page: Page) -> Screen {
        let size = panel(context);
        self.load_letters(context, size);
        let moment = self.moment();
        let post = self.post();
        let shown = self.settings.shown;
        let facing = self.settings.facing();
        let place = self
            .settings
            .place
            .as_ref()
            .map_or("", |place| place.name.as_str());
        let Some((_, letters)) = &self.letters else {
            return pages::opening();
        };
        let julian_day = moment.julian_day(post.ahead);
        let (pixels, controls, name) = match page {
            Page::Close(index) => {
                let observer = Observer::new(julian_day, post.latitude, post.longitude);
                let time = moment.time();
                (
                    close::draw(size, letters, &self.sky, &observer, index, shown, &time),
                    close::controls(size),
                    "starchart-close",
                )
            }
            Page::Tonight => {
                let night = Night::new(moment, post);
                let date = moment.noon_before().date();
                (
                    tonight::draw(size, letters, &night, place, &date, shown.dark),
                    tonight::controls(size),
                    "starchart-tonight",
                )
            }
            _ => {
                let observer = Observer::new(julian_day, post.latitude, post.longitude);
                let captions = Captions {
                    place,
                    light: &tonight::light(julian_day, post),
                    time: &moment.time(),
                    date: &moment.date(),
                };
                let dome = Dome::new(size, facing);
                (
                    whole::draw(size, letters, &self.sky, &observer, dome, shown, &captions),
                    whole::controls(size, facing),
                    "starchart-sky",
                )
            }
        };
        wrapped(context, name, page, size, pixels, controls)
    }

    /// Opens the constellation nearest a tap on the whole sky.
    fn open_close_view(&mut self, context: &mut Context, x: u32, y: u32) -> bool {
        let size = panel(context);
        let dome = Dome::new(size, self.settings.facing());
        let Some(over) = dome.over(x as f32, y as f32) else {
            return false;
        };
        let post = self.post();
        let observer = Observer::new(
            self.moment().julian_day(post.ahead),
            post.latitude,
            post.longitude,
        );
        self.page = Page::Close(self.sky.nearest(observer.catalogue(over)));
        true
    }

    fn find(&mut self, typed: String) {
        self.search = Search::default();
        match places::coordinates(&typed) {
            Some(Ok(place)) => {
                self.settle(place);
                return;
            }
            Some(Err(problem)) => self.search.problem = Some(problem.to_owned()),
            None => {
                self.search.found = places::search(&typed, MOST_FOUND);
                if self.search.found.is_empty() {
                    self.search.problem = Some(
                        "No town here is called that. Try a larger one nearby, or type latitude and longitude."
                            .to_owned(),
                    );
                }
            }
        }
        self.search.typed = typed;
    }

    /// Makes a place the one the chart is for.
    fn settle(&mut self, place: Place) {
        // The reader's clock is right for where the reader is. For a place
        // far from there the Sun gives a better first guess, and the owner
        // can put it right in quarters of an hour.
        self.settings.ahead = None;
        if !place.clock_could_be(self.ahead()) {
            self.settings.ahead = Some(place.clock_by_the_sun());
        }
        self.settings.place = Some(place);
        self.settings.facing = None;
        self.search = Search::default();
        self.page = Page::Sky;
    }

    /// Applies a tap. Answers whether anything the owner chose has changed,
    /// or `None` when the tap was not one of ours.
    fn apply(&mut self, action: ActionId) -> Option<bool> {
        if self.step_time(action) || self.set_option(action) || self.pick_place(action) {
            return Some(true);
        }
        self.turn_to(action).then_some(false)
    }

    /// The controls that move the hour, the date or the clock.
    fn step_time(&mut self, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        let steps = [
            ("hour-back", -60),
            ("hour-on", 60),
            ("day-back", -DAY),
            ("day-on", DAY),
            ("minute-back", -10),
            ("minute-on", 10),
        ];
        if let Some((_, minutes)) = steps.iter().find(|(name, _)| is(name)) {
            self.settings.chosen = Some(self.moment().moved(*minutes));
            return true;
        }
        let months = [
            ("month-back", -1),
            ("month-on", 1),
            ("year-back", -12),
            ("year-on", 12),
        ];
        if let Some((_, months)) = months.iter().find(|(name, _)| is(name)) {
            self.settings.chosen = Some(self.moment().moved_months(*months));
            return true;
        }
        for (name, by) in [("clock-back", -15), ("clock-on", 15)] {
            if is(name) {
                self.settings.ahead = Some((self.ahead() + by).clamp(-720, 840));
                return true;
            }
        }
        if is("now") {
            self.settings.chosen = None;
            self.page = Page::Sky;
            return true;
        }
        false
    }

    /// The controls that change what the chart shows and which way up it is.
    fn set_option(&mut self, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        for ((name, _), eighth) in COMPASS.iter().zip(0_u16..) {
            if is(name) {
                self.settings.facing = Some(eighth * 45);
                return true;
            }
        }
        for (faintest, name, _) in Faintest::ALL {
            if is(name) {
                self.settings.shown.faintest = faintest;
                return true;
            }
        }
        let shown = &mut self.settings.shown;
        for (name, flag) in [
            ("figures", &mut shown.figures),
            ("names", &mut shown.names),
            ("star-names", &mut shown.star_names),
            ("milky-way", &mut shown.milky_way),
            ("dark", &mut shown.dark),
        ] {
            if is(name) {
                *flag = !*flag;
                return true;
            }
        }
        false
    }

    /// A town picked from the ones a search found.
    fn pick_place(&mut self, action: ActionId) -> bool {
        let chosen = (0..self.search.found.len())
            .find(|index| action == action_id(&format!("place-{index}")));
        let Some(index) = chosen else {
            return false;
        };
        let place = self.search.found.swap_remove(index);
        self.settle(place);
        true
    }

    /// The controls that only go somewhere.
    fn turn_to(&mut self, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        for (page, name) in [
            (Page::Sky, "whole-sky"),
            (Page::Tonight, "tonight"),
            (Page::Moment, "set-time"),
            (Page::Moment, "set-date"),
            (Page::Place, "place"),
            (Page::Options(false), "options"),
            (Page::Options(false), "options-back"),
            (Page::Options(true), "options-on"),
            (Page::Sources(0), "sources"),
        ] {
            if is(name) {
                self.page = page;
                return true;
            }
        }
        if !self.search.found.is_empty() {
            if is("found-on") {
                self.search.page = (self.search.page + 1).min(self.search.found.len() - 1);
                return true;
            }
            if is("found-back") {
                self.search.page = self.search.page.saturating_sub(1);
                return true;
            }
        }
        let Page::Sources(page) = self.page else {
            return false;
        };
        if is("source-on") {
            self.page = Page::Sources(page + 1);
        } else if is("source-back") {
            self.page = Page::Sources(page.saturating_sub(1));
        } else {
            return false;
        }
        true
    }
}

/// The panel in whole pixels.
fn panel(context: &Context) -> (usize, usize) {
    let metrics = context.metrics();
    (
        usize::try_from(metrics.width).unwrap_or(1).max(1),
        usize::try_from(metrics.height).unwrap_or(1).max(1),
    )
}

/// Hands a finished chart over and builds the screen that is nothing else.
fn wrapped(
    context: &mut Context,
    name: &str,
    page: Page,
    size: (usize, usize),
    pixels: Vec<u8>,
    controls: Vec<(&'static str, canvas::Area)>,
) -> Screen {
    let (width, height) = (size.0 as u32, size.1 as u32);
    let margin = margin(context);
    let mut links = Vec::new();
    if page == Page::Sky {
        // First, so that the controls over it win.
        links.push(PictureLink {
            action: ActionId::PICTURE_POINT,
            x: 0,
            y: margin,
            width,
            height: height.saturating_sub(2 * margin),
        });
    }
    links.extend(
        controls
            .into_iter()
            .filter_map(|(name, area)| link(name, area, (width, height), margin)),
    );
    let screen = ScreenBuilder::new(name).top_bar("Star Chart");
    let Some(picture) = context.put_picture(CHART, width, height, pixels) else {
        return screen
            .splash(
                None,
                "The chart does not fit this screen",
                "Star Chart draws one page the size of the panel, and this panel is larger than a page may be.",
            )
            .build();
    };
    screen
        .owns_back(page != Page::Sky)
        .full_bleed_picture(picture, 500)
        .picture_links(links)
        .build()
        .with_reading(true)
        .with_auto_hidden_top_bar(true)
}

/// The strip along the top and the foot of the panel where the runtime lets
/// nothing be tapped. It leaves out a control that reaches into it, whole.
fn margin(context: &Context) -> u32 {
    u32::try_from(context.metrics().screen_margin()).unwrap_or(0)
}

/// A control as the runtime takes it, in whole pixels, cut to the part of the
/// page that can be tapped.
fn link(name: &str, area: canvas::Area, page: (u32, u32), margin: u32) -> Option<PictureLink> {
    let cut = |value: f32, most: u32| value.round().clamp(0.0, most as f32) as u32;
    let (left, right) = (cut(area.left, page.0), cut(area.right, page.0));
    let foot = page.1.saturating_sub(margin);
    let top = cut(area.top, page.1).max(margin);
    let bottom = cut(area.bottom, page.1).min(foot);
    let link = PictureLink {
        action: action_id(name),
        x: left,
        y: top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    };
    link.fits(page).then_some(link)
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.set_screen(pages::opening());
        context.store().load(SETTINGS);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != SETTINGS || self.ready {
            return;
        }
        if let StoreResult::Loaded {
            value: Some(bytes), ..
        } = &result
        {
            self.settings = Settings::decode(bytes);
        }
        self.ready = true;
        self.drop_a_past_moment();
        self.show(context);
    }

    fn on_save(&mut self, _context: &mut Context, key: &str, result: StoreResult) {
        if key == SETTINGS {
            self.unsaved = matches!(result, StoreResult::Denied(_));
        }
    }

    fn on_foreground(&mut self, context: &mut Context) {
        // The clock has moved on since this was last looked at.
        if self.ready {
            self.drop_a_past_moment();
            self.show(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if !self.ready {
            return;
        }
        if let Some(typing) = self.entry.handle(action) {
            if let Typing::Submitted(typed) = typing {
                self.find(typed);
                self.save(context);
            }
            self.show(context);
            return;
        }
        if action == ActionId::BACK {
            self.entry.close();
            self.search = Search::default();
            self.page = match self.page {
                Page::Sources(_) => Page::Options(false),
                _ => Page::Sky,
            };
            self.show(context);
            return;
        }
        if let Some((x, y)) = action.picture_point() {
            // Counted from the corner of what can be tapped, not of the page.
            let y = y + margin(context);
            if self.page == Page::Sky && self.open_close_view(context, x, y) {
                self.show(context);
            }
            return;
        }
        if let Some(changed) = self.apply(action) {
            if changed {
                self.save(context);
            }
            self.show(context);
        }
    }
}

fn main() -> ExitCode {
    let app = App::new(Box::new(SystemClock::reader()));
    match kobo_sdk::run("starchart", app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-starchart: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
