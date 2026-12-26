//! The screens, from what the app knows.

use crate::diary::{self, Lesson, Lessons, Look};
use crate::fit::{self, paged, Piece};
use crate::pen::{Room, Strip};
use crate::state::{Source, Tab};
use crate::timetable::pages::table_name;
use crate::timetable::table::{Present, Table};
use crate::timetable::{self, pages};
use crate::words::{self, count, drawable};
use crate::{agenda, CalendarApp, Sheet, Showing};
use kobo_ics::{Day, Moment};
use kobo_sdk::prelude::*;
use kobo_sdk::{
    BannerLevel, Chrome, Glyph, PictureHandle, PictureLink, Position, QuoteRole, TilePicture,
};

pub const PAGE_PREVIOUS: &str = "page-previous";
pub const PAGE_NEXT: &str = "page-next";
/// The height limit of a drawn strip, in millimetres. The strips are already
/// made to fit, so this only has to be more than any of them.
const TALLEST_MM: u16 = 1000;

/// A strip as the screen takes it.
pub type Drawn = (TilePicture, Vec<PictureLink>);

pub fn source_action(id: u32) -> ActionId {
    action_id(&source_name(id))
}

fn source_name(id: u32) -> String {
    format!("calendar-{id}")
}

pub fn number(count: usize) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

/// Adds the line under a page's strips.
pub type Foot<'a> = dyn Fn(ScreenBuilder) -> ScreenBuilder + 'a;

/// Adds the strips of a page to a screen, then the line under them.
pub fn with_strips(mut screen: ScreenBuilder, strips: &[Drawn], foot: &Foot) -> Screen {
    for (picture, links) in strips {
        screen = screen.unframed_picture(*picture, TALLEST_MM);
        if !links.is_empty() {
            screen = screen.picture_links(links.clone());
        }
    }
    foot(screen).build()
}

/// How old the copies are is of no interest most days, so it is set small.
fn quiet(foot: Option<String>) -> impl Fn(ScreenBuilder) -> ScreenBuilder {
    move |screen| match &foot {
        Some(foot) => screen.secondary(foot.clone()),
        None => screen,
    }
}

/// How much of the page is left for strips.
///
/// The screen is laid out with one and then two strips a pixel high, which
/// tells what everything else on it takes and what stands between two strips.
/// Working either out by hand would go wrong the next time the layout changes.
pub fn room(context: &Context, screen: &ScreenBuilder, foot: &Foot, paged: bool) -> Room {
    let metrics = context.metrics();
    let speck: Drawn = (TilePicture::new(PictureHandle(0), 8, 1), Vec::new());
    let used = |strips: &[Drawn]| {
        with_strips(screen.clone(), strips, foot)
            .layout_with(&metrics, &Chrome::measuring(true))
            .content_used()
    };
    let one = used(std::slice::from_ref(&speck));
    let two = used(&[speck.clone(), speck.clone()]);
    let area = metrics.prose_area(true, true);
    let mut height = area.height - metrics.status_band_height() - (one - 1);
    if paged {
        height -= kobo_ui::with_text_scale(metrics.text_scale, || metrics.page_position_band());
    }
    Room {
        width: area.width.max(1),
        height: height.max(1),
        gap: (two - one - 1).max(0),
    }
}

impl CalendarApp {
    /// Whether the page of a day is on show, and not a week, a month or a list.
    fn is_on_a_day(&self) -> bool {
        match self.place.tab {
            Tab::Day => true,
            Tab::Week | Tab::Month => self.place.opened.is_some(),
            Tab::Timetable | Tab::Calendars => false,
        }
    }

    /// What on the page on show changes by itself as time goes by.
    pub fn present_now(&self) -> Option<Showing> {
        let now = self.now()?;
        Some(Showing {
            today: now.day,
            events: self.events_now(now),
            lessons: self.lessons_now(now),
        })
    }

    fn lessons_now(&self, now: Moment) -> Vec<(u32, Present)> {
        if self.is_on_a_day() {
            let first = self.settings.first_weekday();
            let tables = self.timetable.beside();
            return tables
                .map(|table| {
                    let now = table.present(now, first).now;
                    (table.id, Present { now, next: None })
                })
                .collect();
        }
        let is_timetable = self.place.tab == Tab::Timetable
            && self.sheet == Sheet::List
            && self.timetable.spot.entry.is_none();
        match self.timetable.tables.shown() {
            Some(table) if is_timetable => vec![(table.id, self.timetable_present(now))],
            _ => Vec::new(),
        }
    }

    fn events_now(&self, now: Moment) -> Vec<usize> {
        if !self.is_on_a_day() {
            return Vec::new();
        }
        match &self.agenda {
            Some(agenda) if agenda.covers(now.day, now.day) => agenda
                .on(now.day)
                .iter()
                .enumerate()
                .filter(|(_, item)| agenda::is_on_now(&item.event, now))
                .map(|(at, _)| at)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// What the timetables have on a day, for the page of that day.
    fn lessons_on(&self, day: Day, now: Moment) -> Vec<Lessons> {
        let first = self.settings.first_weekday();
        let lessons = self.timetable.beside().map(|table| {
            let present = table.present(now, first);
            let lines = table.on(day, first).into_iter().map(|(at, entry)| Lesson {
                start: entry.start,
                end: entry.end,
                what: if entry.place.is_empty() {
                    entry.title.clone()
                } else {
                    format!("{}, {}", entry.title, entry.place)
                },
                is_now: present.now.contains(&(at, day)),
            });
            Lessons {
                id: table.id,
                name: pages::with_week(&timetable::name(table), table.turn(day, first)),
                lines: lines.collect(),
            }
        });
        lessons
            .filter(|lessons| !lessons.lines.is_empty())
            .collect()
    }

    /// Draws what has changed behind the page. A keyboard covers all of it.
    pub fn draw_unless_typing(&mut self, context: &mut Context) {
        if !self.timetable.is_typing() {
            self.draw(context);
        }
    }

    pub fn draw(&mut self, context: &mut Context) {
        if self.away {
            return;
        }
        let old = std::mem::take(&mut self.pictures);
        let screen = self.screen(context);
        context.set_screen(screen);
        for picture in old {
            context.drop_picture(picture);
        }
        self.present = self.present_now();
    }

    fn screen(&mut self, context: &mut Context) -> Screen {
        if self.loading > 0 || self.is_reading() {
            return ScreenBuilder::new("calendar-opening")
                .top_bar("Calendar")
                .splash(
                    Some(Glyph::Clock),
                    "Opening your calendars",
                    count(self.book.sources.len(), "calendar", "calendars"),
                )
                .build();
        }
        let Some(now) = self.now() else {
            return ScreenBuilder::new("calendar-no-date")
                .top_bar("Calendar")
                .splash(
                    Some(Glyph::Clock),
                    "The reader does not know the date",
                    "Join Wi-Fi once so that it can set its clock, then open Calendar again.",
                )
                .build();
        };
        if self.timetable.is_typing() {
            return self.typing(now.day);
        }
        if self.place.tab == Tab::Calendars {
            return self.sheet(context, now);
        }
        if self.place.tab == Tab::Timetable {
            return self.timetable_page(context, now);
        }
        let shown = self.day(now.day);
        if self.place.opened.is_some() || self.place.tab == Tab::Day {
            let is_empty = self.book.sources.is_empty() && self.timetable.tables.tables.is_empty();
            if is_empty && self.place.tab == Tab::Day {
                return self.first_run(context, now.day);
            }
            self.prepare(shown, shown.add(diary::AHEAD));
            if let Some(at) = self.place.event {
                if let Some(screen) = self.event(context, shown, at, now) {
                    return screen;
                }
                // The event has gone from the calendar since it was opened.
                self.place.event = None;
            }
            return self.day_page(context, shown, now);
        }
        if self.place.tab == Tab::Week {
            self.week_page(context, shown, now)
        } else {
            self.month_page(context, shown, now)
        }
    }

    pub fn frame(&self, id: &str, title: impl Into<String>) -> ScreenBuilder {
        let selected = Tab::ALL
            .iter()
            .position(|tab| *tab == self.place.tab)
            .unwrap_or(0);
        ScreenBuilder::new(id)
            .top_bar(title)
            .nav_bar(selected, Tab::ALL.map(|tab| (tab.name(), tab.label())))
    }

    /// A page that can be left for the one before it or after it.
    pub fn turning(
        &self,
        context: &Context,
        id: &str,
        titles: &[String],
        what: &str,
    ) -> ScreenBuilder {
        fit::titled(&context.metrics(), titles, |title| {
            self.frame(id, title)
                // The bar is filled from the right, so the later one goes first.
                .top_bar_glyph("later", format!("Next {what}"), Glyph::Next)
                .top_bar_glyph("earlier", format!("Previous {what}"), Glyph::Previous)
                .page_turns(PAGE_PREVIOUS, PAGE_NEXT)
        })
    }

    pub fn put(&mut self, context: &mut Context, strips: Vec<Strip>) -> Vec<Drawn> {
        strips
            .into_iter()
            .filter_map(|strip| {
                // Every drawing gets a number of its own. A screen that names
                // the same picture as the last one is not painted again.
                self.next_picture = self.next_picture.wrapping_add(1).max(1);
                let handle = PictureHandle(self.next_picture);
                let width = u32::try_from(strip.surface.width).ok()?;
                let height = u32::try_from(strip.surface.height).ok()?;
                let picture = context.put_picture(handle, width, height, strip.surface.pixels)?;
                self.pictures.push(handle);
                Some((picture, strip.links))
            })
            .collect()
    }

    /// The names of the calendars, when there is more than one to tell apart.
    fn names(&self) -> Vec<(u32, String)> {
        let shown: Vec<&Source> = self
            .book
            .sources
            .iter()
            .filter(|source| source.shown)
            .collect();
        if shown.len() < 2 {
            return Vec::new();
        }
        shown
            .into_iter()
            .map(|source| (source.id, source.title()))
            .collect()
    }

    // ---- The diary ----

    fn day_page(&mut self, context: &mut Context, day: Day, now: Moment) -> Screen {
        let screen = self
            .turning(context, "calendar-day", &words::dates(day, now.day), "day")
            .owns_back(self.place.opened.is_some());
        let foot = quiet(self.foot(now));
        let whole = room(context, &screen, &foot, false);
        let numbered = room(context, &screen, &foot, true);
        let names = self.names();
        let look = Look {
            metrics: context.metrics(),
            now,
            twelve: self.settings.twelve,
            calendar: &|id| {
                names
                    .iter()
                    .find(|(known, _)| *known == id)
                    .map(|(_, name)| name.clone())
            },
            lessons: &|day| self.lessons_on(day, now),
            only_lessons: self.book.sources.is_empty(),
        };
        let mut pages = match &self.agenda {
            Some(agenda) => kobo_ui::with_text_scale(look.metrics.text_scale, || {
                diary::day(agenda, day, whole, numbered, &look)
            }),
            None => Vec::new(),
        };
        self.pages = pages.len().max(1);
        self.place.page = self.place.page.min(self.pages - 1);
        let strips = if pages.is_empty() {
            Vec::new()
        } else {
            pages.swap_remove(self.place.page)
        };
        let drawn = self.put(context, strips);
        let screen = if self.pages > 1 {
            screen.page_position(number(self.place.page + 1), number(self.pages))
        } else {
            screen
        };
        with_strips(screen, &drawn, &foot)
    }

    fn week_page(&mut self, context: &mut Context, shown: Day, now: Moment) -> Screen {
        let first = shown.week_start(self.settings.first_weekday());
        self.prepare(first, first.add(6));
        let screen = self.turning(context, "calendar-week", &words::weeks(first), "week");
        self.drawn_page(context, screen, now, |app, room, look| {
            app.agenda
                .as_ref()
                .map(|agenda| diary::week(agenda, first, room, look))
        })
    }

    fn month_page(&mut self, context: &mut Context, shown: Day, now: Moment) -> Screen {
        let first_weekday = self.settings.first_weekday();
        let (from, weeks) = diary::month_grid(shown, first_weekday);
        let days = 7 * i64::try_from(weeks).unwrap_or(6);
        self.prepare(from, from.add(days - 1));
        let screen = self.turning(context, "calendar-month", &words::months(shown), "month");
        self.drawn_page(context, screen, now, |app, room, look| {
            app.agenda
                .as_ref()
                .map(|agenda| diary::month(agenda, shown, first_weekday, room, look))
        })
    }

    fn drawn_page(
        &mut self,
        context: &mut Context,
        screen: ScreenBuilder,
        now: Moment,
        draw: impl Fn(&Self, Room, &Look) -> Option<Vec<Strip>>,
    ) -> Screen {
        self.pages = 1;
        let foot = quiet(self.foot(now));
        let room = room(context, &screen, &foot, false);
        let look = Look {
            metrics: context.metrics(),
            now,
            twelve: self.settings.twelve,
            calendar: &|_| None,
            lessons: &|_| Vec::new(),
            only_lessons: false,
        };
        let strips = kobo_ui::with_text_scale(look.metrics.text_scale, || draw(self, room, &look));
        let drawn = self.put(context, strips.unwrap_or_default());
        with_strips(screen, &drawn, &foot)
    }

    /// The line under a page: how old the copies are and what kept them so.
    fn foot(&self, now: Moment) -> Option<String> {
        if self.book.sources.is_empty() {
            // The page of a day has the timetables on it and lacks nothing.
            let has_lessons = self.is_on_a_day() && self.timetable.beside().next().is_some();
            return (!has_lessons).then(|| "No calendars yet.".to_owned());
        }
        if let Some(agenda) = &self.agenda {
            let source = agenda.too_many.first().and_then(|id| self.book.find(*id));
            if let Some(source) = source {
                return Some(format!(
                    "{} has too many events on these days to show.",
                    source.title()
                ));
            }
        }
        let shown = || self.book.sources.iter().filter(|source| source.shown);
        if shown().next().is_none() {
            return Some("Every calendar is hidden.".to_owned());
        }
        if let Some(source) = shown().find(|source| source.is_linked() && source.copied.is_none()) {
            return Some(match self.failures.get(&source.id) {
                Some(why) => format!("No copy of {} yet. {why}", source.title()),
                None => format!("Getting {}.", source.title()),
            });
        }
        let oldest = shown()
            .filter(|source| source.is_linked())
            .min_by_key(|source| source.copied)?;
        let copied = format!("Last copy {}.", self.copied(oldest, now)?);
        Some(match self.failures.get(&oldest.id) {
            Some(why) => format!("{copied} {why}"),
            None => copied,
        })
    }

    /// When a calendar's copy was made, in words.
    fn copied(&self, source: &Source, now: Moment) -> Option<String> {
        let offset = self.snapshot()?.utc_offset_minutes;
        let at = Moment::from_millis(source.copied?, offset);
        Some(words::copied(at, now.day, self.settings.twelve))
    }

    fn event(&mut self, context: &Context, day: Day, at: usize, now: Moment) -> Option<Screen> {
        let item = (*self.agenda.as_ref()?.on(day).get(at)?).clone();
        let event = &item.event;
        let mut facts = vec![(
            "When".to_owned(),
            words::when(event, now.day, self.settings.twelve),
        )];
        if !event.location.is_empty() {
            facts.push(("Where".to_owned(), drawable(&event.location)));
        }
        if let Some(source) = self.book.find(item.source) {
            facts.push(("Calendar".to_owned(), source.title()));
        }
        let frame = |app: &Self| {
            fit::titled(&context.metrics(), &words::dates(day, now.day), |title| {
                app.frame("calendar-event", title)
                    .owns_back(true)
                    .page_turns(PAGE_PREVIOUS, PAGE_NEXT)
            })
        };
        // A title can be a paragraph long. Past three lines it would leave no
        // room for when and where.
        let metrics = context.metrics();
        let title = kobo_ui::with_text_scale(metrics.text_scale, || {
            let width = metrics.prose_area(true, true).width;
            kobo_ui::clamp_lines(
                &drawable(&event.title),
                width,
                kobo_ui::FontSize::Heading,
                3,
            )
        });
        let head =
            |screen: ScreenBuilder| screen.heading(title.clone()).facts(facts.iter().cloned());
        let notes: Vec<String> = event
            .notes
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(drawable)
            .collect();
        let paragraphs: Vec<(u32, u8, QuoteRole, &str)> = notes
            .iter()
            .map(|line| (0, 0, QuoteRole::Body, line.as_str()))
            .collect();
        let pages = if paragraphs.is_empty() {
            Vec::new()
        } else {
            context.paginate_tagged_under(&paragraphs, true, &head(frame(self)).build())
        };
        self.pages = pages.len().max(1);
        self.event_page = self.event_page.min(self.pages - 1);
        let mut screen = frame(self);
        if self.event_page == 0 {
            screen = head(screen);
        }
        for (_, _, _, line) in pages.into_iter().nth(self.event_page).unwrap_or_default() {
            screen = screen.text(line);
        }
        if self.pages > 1 {
            screen = screen.page_position(number(self.event_page + 1), number(self.pages));
        }
        Some(screen.build())
    }

    fn first_run(&self, context: &Context, today: Day) -> Screen {
        let titles = words::dates(today, today);
        fit::titled(&context.metrics(), &titles, |title| {
            self.frame("calendar-first", title)
        })
        .splash(
            None,
            "No calendars yet",
            "Add a calendar by its private link, or a timetable for a week that repeats.",
        )
        .primary_button("add", "Add a calendar")
        .button("add-table", "Add a timetable")
        .build()
    }

    // ---- The page of calendars ----

    fn sheet(&mut self, context: &Context, now: Moment) -> Screen {
        self.pages = 1;
        let one = |id: u32| self.book.find(id).cloned();
        match self.sheet {
            Sheet::Add => self.add_sheet(context, true),
            Sheet::List
                if self.book.sources.is_empty() && self.timetable.tables.tables.is_empty() =>
            {
                self.add_sheet(context, false)
            }
            Sheet::List => self.list_sheet(context, now),
            Sheet::Settings => self.settings_sheet(context),
            Sheet::AddTable => self.add_table_sheet(context, true),
            Sheet::Table(id) => match self.timetable.tables.find(id).cloned() {
                Some(table) => self.table_sheet(context, &table, now.day),
                None => self.list_sheet(context, now),
            },
            Sheet::One(id) => match one(id) {
                Some(source) => self.one_sheet(context, &source, now, false),
                None => self.list_sheet(context, now),
            },
            Sheet::Remove(id) => match one(id) {
                Some(source) => self.one_sheet(context, &source, now, true),
                None => self.list_sheet(context, now),
            },
        }
    }

    pub fn noticed(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match &self.notice {
            Some(notice) => screen
                .banner(notice.level, notice.text.clone())
                .banner_action("dismiss", "Close"),
            None => screen,
        }
    }

    /// Builds a screen of pieces and remembers which page of it is on show.
    pub fn in_pieces(
        &mut self,
        context: &Context,
        base: &ScreenBuilder,
        pieces: &[Piece],
    ) -> ScreenBuilder {
        let paged = paged(context, base, pieces, self.place.page);
        self.pages = paged.of;
        self.place.page = paged.page;
        paged.screen
    }

    fn add_sheet(&mut self, context: &Context, owns_back: bool) -> Screen {
        let base = self
            .frame("calendar-add", "Add a calendar")
            .owns_back(owns_back);
        let notice = self.noticed(base.clone());
        let pieces: Vec<Piece> = vec![
            Box::new(|screen: ScreenBuilder| {
                screen.text("In your calendar's settings on the web, copy its private link. It may be called a secret address, an iCal link or a webcal link.")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen
                    .text("Put it in a text file on your computer, one link on each line, with a name in front.")
                    .secondary("Family https://example.com/family.ics")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen
                    .text("Send the file to the reader.")
                    .command("kobo send FILE --to calendar")
                    .button("look", "Check for a sent file")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen.secondary("The links are kept on this reader and never shown. A calendar file ending in .ics can be sent the same way.")
            }),
        ];
        self.in_pieces(context, &notice, &pieces).build()
    }

    fn list_sheet(&mut self, context: &Context, now: Moment) -> Screen {
        let mut rows: Vec<(String, String, String, Glyph)> = self
            .book
            .sources
            .iter()
            .map(|source| {
                let glyph = if source.is_linked() {
                    Glyph::Globe
                } else {
                    Glyph::Folder
                };
                (
                    source_name(source.id),
                    context.one_line_row(&source.title(), true),
                    context.clamped_row(&self.state_of(source, now), 3, true),
                    glyph,
                )
            })
            .collect();
        let shown = self.timetable.tables.shown().map(|table| table.id);
        let is_choice = self.timetable.tables.tables.len() > 1;
        rows.extend(self.timetable.tables.tables.iter().map(|table| {
            let is_shown = is_choice && shown == Some(table.id);
            (
                table_name(table.id),
                context.one_line_row(&timetable::name(table), true),
                context.clamped_row(&state_of_table(table, is_shown), 3, true),
                Glyph::Note,
            )
        }));
        for (name, title) in [("add", "Add a calendar"), ("add-table", "Add a timetable")] {
            rows.push((
                name.to_owned(),
                title.to_owned(),
                String::new(),
                Glyph::Plus,
            ));
        }
        let titles: &[String] = &if self.timetable.tables.tables.is_empty() {
            vec!["Calendars".to_owned()]
        } else {
            vec![
                "Calendars and timetables".to_owned(),
                "Calendars".to_owned(),
            ]
        };
        let base = |app: &Self, title: &str| {
            let mut screen = app.frame("calendar-list", title);
            if app.book.sources.iter().any(Source::is_linked) {
                screen = screen.top_bar_glyph("refresh", "Get new copies", Glyph::Refresh);
            }
            app.noticed(screen.top_bar_glyph("settings", "Settings", Glyph::Settings))
        };
        let base = |app: &Self| fit::titled(&context.metrics(), titles, |title| base(app, title));
        let measured: Vec<(&str, &str)> = rows
            .iter()
            .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
            .collect();
        let prefix = base(self).build();
        let whole = context.paginate_rows_under(&measured, true, Position::Elsewhere, &prefix);
        let pages = if whole.len() > 1 {
            context.paginate_rows_under(&measured, true, Position::AtTheFoot, &prefix)
        } else {
            whole
        };
        self.pages = pages.len().max(1);
        self.place.page = self.place.page.min(self.pages - 1);
        let shown = pages.get(self.place.page).cloned().unwrap_or_default();
        let mut screen = base(self);
        if self.pages > 1 {
            screen = screen
                .page_turns(PAGE_PREVIOUS, PAGE_NEXT)
                .page_position(number(self.place.page + 1), number(self.pages));
        }
        screen
            .rows(shown.into_iter().map(|row| rows[row].clone()))
            .build()
    }

    /// One line about a calendar for the list of them.
    fn state_of(&self, source: &Source, now: Moment) -> String {
        let hidden = if source.shown { "" } else { "Hidden. " };
        let copied = self.copied(source, now);
        if let Some(why) = self.failures.get(&source.id) {
            return match copied {
                Some(copied) => format!("{hidden}Last copy {copied}. {why}"),
                None => format!("{hidden}{why}"),
            };
        }
        match copied {
            Some(copied) if source.is_linked() => format!("{hidden}Last copy {copied}"),
            Some(copied) => format!("{hidden}File sent {copied}"),
            None => format!("{hidden}Getting the first copy"),
        }
    }

    /// What is known about one calendar.
    fn facts_of(&self, source: &Source, now: Moment) -> Vec<(String, String)> {
        let mut facts = Vec::new();
        if let Some(copied) = self.copied(source, now) {
            let label = if source.is_linked() {
                "Last copy"
            } else {
                "File sent"
            };
            facts.push((label.to_owned(), copied));
        }
        if let Some(calendar) = self.calendars.get(&source.id) {
            facts.push(("Events".to_owned(), calendar.len().to_string()));
            if calendar.unreadable() > 0 {
                let left_out = count(calendar.unreadable(), "event", "events");
                facts.push((
                    "Left out".to_owned(),
                    format!("{left_out} the reader could not read"),
                ));
            }
        }
        facts
    }

    fn one_sheet(
        &mut self,
        context: &Context,
        source: &Source,
        now: Moment,
        removing: bool,
    ) -> Screen {
        let base = self.frame("calendar-one", source.title()).owns_back(true);
        let failure = self.failures.get(&source.id).cloned();
        let facts = self.facts_of(source, now);
        let is_asking = self.asking.is_some_and(|(_, id)| id == source.id);
        let mut pieces: Vec<Piece> = Vec::new();
        if let Some(why) = failure {
            pieces.push(Box::new(move |screen: ScreenBuilder| {
                screen.banner(BannerLevel::Error, why.clone())
            }));
        }
        pieces.push(Box::new(move |screen: ScreenBuilder| {
            screen.facts(facts.clone())
        }));
        pieces.push(Box::new(|screen: ScreenBuilder| {
            screen.toggle(
                "show",
                "Show in Calendar",
                "On the day, week and month",
                source.shown,
            )
        }));
        if source.is_linked() {
            pieces.push(Box::new(move |screen: ScreenBuilder| {
                if is_asking {
                    screen.disabled_button("refresh", "Getting a new copy")
                } else {
                    screen.button("refresh", "Get a new copy")
                }
            }));
        }
        if self.timetable.repeats == Some(source.id) {
            let made = |table: &Table| table.made_from == Some(source.id);
            let label = if self.timetable.tables.tables.iter().any(made) {
                "Bring its timetable up to date"
            } else {
                "Make a timetable of its week"
            };
            pieces.push(Box::new(move |screen: ScreenBuilder| {
                screen.button("make-table", label)
            }));
        }
        pieces.push(Box::new(|screen: ScreenBuilder| {
            screen.button("remove", "Remove")
        }));
        let screen = self.in_pieces(context, &base, &pieces);
        if !removing {
            return screen.build();
        }
        let question = if source.is_linked() {
            "Its link and its copy leave this reader. The calendar itself is not touched."
        } else {
            "Its copy leaves this reader. The file on your computer is not touched."
        };
        screen
            .confirm_loss(
                format!("Remove {}?", source.title()),
                question,
                ("remove-now", "Remove"),
                ("keep", "Keep"),
            )
            .build()
    }

    fn settings_sheet(&mut self, context: &Context) -> Screen {
        let base = self.frame("calendar-settings", "Settings").owns_back(true);
        let settings = self.settings;
        let refused = self.awake_refused;
        let mut pieces: Vec<Piece> = vec![
            Box::new(move |screen: ScreenBuilder| {
                screen.toggle(
                    "sunday",
                    "Weeks begin on Sunday",
                    "Otherwise on Monday",
                    settings.sunday,
                )
            }),
            Box::new(move |screen: ScreenBuilder| {
                screen.toggle(
                    "twelve",
                    "12-hour clock",
                    "Times such as 2:30 pm",
                    settings.twelve,
                )
            }),
            Box::new(move |screen: ScreenBuilder| {
                screen.toggle(
                    "stay",
                    "Keep the page on show",
                    "No sleep while Calendar is open",
                    settings.stay,
                )
            }),
        ];
        if settings.stay {
            pieces.push(Box::new(move |screen: ScreenBuilder| match refused {
                Some(DenyReason::WithheldForBattery) => screen.banner(
                    BannerLevel::Attention,
                    "The battery is low, so the reader may go to sleep. Charge it to keep the page on show.",
                ),
                Some(_) => screen.banner(
                    BannerLevel::Attention,
                    "This reader would not stay awake for Calendar.",
                ),
                None => screen.secondary("The battery runs down faster than usual."),
            }));
        }
        self.in_pieces(context, &base, &pieces).build()
    }
}

/// One line about a timetable for the list of them.
fn state_of_table(table: &Table, is_shown: bool) -> String {
    let mut state = count(table.entries.len(), "entry", "entries");
    // One without a name is called that already.
    if !table.name.is_empty() {
        state.insert_str(0, "Timetable, ");
    }
    if table.rota.is_some() {
        state.push_str(", two weeks");
    }
    if is_shown {
        state.push_str(", on show");
    }
    state
}
