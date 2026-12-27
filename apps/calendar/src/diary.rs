//! The diary pages: a day, a week and a month.

use crate::agenda::{bars, fills, is_on_now, Agenda, Item};
use crate::pen::{black, lines, share, soft, wide, Room, Strip, TINT};
use crate::words::{self, drawable};
use kobo_ics::{Day, Moment};
use kobo_sdk::{action_id, ActionId, DisplayMetrics};
use kobo_ui::FontSize;

/// What a page needs to know apart from the events.
pub struct Look<'a> {
    pub metrics: DisplayMetrics,
    pub now: Moment,
    pub twelve: bool,
    /// The name of a calendar, for a day that mixes several.
    pub calendar: &'a dyn Fn(u32) -> Option<String>,
    /// What the timetables have on a day.
    pub lessons: &'a dyn Fn(Day) -> Vec<Lessons>,
    /// There are timetables and no calendars, so the days ahead are worth
    /// showing for what the timetables have on them.
    pub only_lessons: bool,
}

/// What one timetable has on a day.
///
/// It is the usual run of the week, so on the page of a day it stands under
/// the events, in smaller type and all in one block.
pub struct Lessons {
    /// The number of the timetable.
    pub id: u32,
    pub name: String,
    pub lines: Vec<Lesson>,
}

pub struct Lesson {
    /// Minutes from midnight. The end is past a whole day for a night shift.
    pub start: u16,
    pub end: u16,
    pub what: String,
    pub is_now: bool,
}

impl Look<'_> {
    fn edge(&self) -> i32 {
        self.metrics.tenth_mm(10)
    }

    fn time_width(&self, size: FontSize) -> i32 {
        let widest = if self.twelve { "12:00 pm" } else { "00:00" };
        wide(widest, size)
    }
}

/// The action of a tap on a day.
pub fn day_action(day: Day) -> ActionId {
    action_id(&format!("day-{}", day.number()))
}

/// The action of a tap on the event at this place in its day.
pub fn event_action(at: usize) -> ActionId {
    action_id(&format!("event-{at}"))
}

/// The action of a tap on what a timetable has on the page's own day.
pub fn lessons_action(id: u32) -> ActionId {
    action_id(&format!("lessons-{id}"))
}

fn whole(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

// ---- A week ----

/// Seven strips, a day each, with more height for the days that need it.
pub fn week(agenda: &Agenda, first: Day, room: Room, look: &Look) -> Vec<Strip> {
    let line = FontSize::Note.line_height();
    let head = FontSize::Heading.line_height();
    let pad = look.edge();
    let days: Vec<(Day, Vec<&Item>)> = (0..7)
        .map(|index| first.add(index))
        .map(|day| (day, agenda.on(day)))
        .collect();
    let needs: Vec<i32> = days
        .iter()
        .map(|(_, items)| 2 * pad + head.max(line.saturating_mul(whole(items.len()))))
        .collect();
    let least = (2 * pad + head).max(look.metrics.touch_target_minimum());
    let heights = share(&needs, least, line, room.height - 6 * room.gap);
    days.iter()
        .zip(heights)
        .map(|((day, items), height)| week_day(*day, items, (room.width, height), look))
        .collect()
}

fn week_day(day: Day, items: &[&Item], (width, height): (i32, i32), look: &Look) -> Strip {
    let mut strip = Strip::new(width, height);
    strip.rule(&look.metrics);
    strip.link_whole(day_action(day));

    let edge = look.edge();
    let head = FontSize::Heading.line_height();
    let line = FontSize::Note.line_height();
    let top = edge.min((height - head).max(0) / 2);
    let figures = wide("00", FontSize::Heading);
    let number = day.day.to_string();
    let at = edge + figures - wide(&number, FontSize::Heading);
    strip.words(&number, (at, top), width, black(FontSize::Heading));
    if day == look.now.day {
        strip.bar(edge / 2);
    }
    let name = words::short(words::weekday(day));
    let name_at = edge + figures + edge + edge / 2;
    let beside = top + (head - line) / 2;
    strip.words(name, (name_at, beside), width, black(FontSize::Note));

    let widest_name = (0..7)
        .map(|index| wide(words::short(words::weekday(day.add(index))), FontSize::Note))
        .max()
        .unwrap_or(0);
    let left = name_at + widest_name + 2 * edge;
    let fits = usize::try_from((height - 2 * top).max(line) / line).unwrap_or(1);
    let shown = if items.len() > fits {
        fits.saturating_sub(1)
    } else {
        items.len()
    };
    let lines = shown + usize::from(items.len() > shown);
    // A single line stands level with the number. More of them start at the
    // top, where the number does.
    let mut y = top + (head - line.saturating_mul(whole(lines))).max(0) / 2;
    let title = left + look.time_width(FontSize::Note) + edge;
    for item in &items[..shown] {
        let event = &item.event;
        let text = drawable(&event.title);
        if event.start.day < day && !fills(event, day) {
            // What is left of last night's event has no beginning today, and
            // its end in the column of times would be read as one.
            let end = words::time(event.end, look.twelve);
            let text = format!("{text}, until {end}");
            strip.words(&text, (title, y), width - title, black(FontSize::Note));
        } else if fills(event, day) {
            let room = width - left;
            let long = (wide(&text, FontSize::Note) + 2 * edge).min(room);
            strip.fill((left, y + 1), (long, line - 2), TINT);
            strip.words(
                &text,
                (left + edge, y),
                room - 2 * edge,
                black(FontSize::Note),
            );
        } else {
            let time = words::time(event.start, look.twelve);
            strip.words(&time, (left, y), title - left, black(FontSize::Note));
            strip.words(&text, (title, y), width - title, black(FontSize::Note));
        }
        y += line;
    }
    if items.len() > shown {
        let more = if shown == 0 {
            words::count(items.len(), "event", "events")
        } else {
            format!("{} more", items.len() - shown)
        };
        strip.words(&more, (title, y), width - title, soft(FontSize::Note));
    }
    strip.lighten();
    strip
}

// ---- A month ----

/// The first day on a month's page and how many weeks the page has.
pub fn month_grid(month: Day, first_weekday: u8) -> (Day, usize) {
    let first = month.month_start();
    let from = first.week_start(first_weekday);
    let days = from.days_until(first) + i64::from(first.month_length());
    let weeks = usize::try_from((days + 6) / 7).unwrap_or(6);
    (from, weeks)
}

/// The names of the days, then a strip for each week.
pub fn month(
    agenda: &Agenda,
    month: Day,
    first_weekday: u8,
    room: Room,
    look: &Look,
) -> Vec<Strip> {
    let (from, weeks) = month_grid(month, first_weekday);
    let caption = FontSize::Caption.line_height();
    let mut names = Strip::new(room.width, caption);
    for (index, day) in (0..7).map(|index| from.add(index)).enumerate() {
        let (x, width) = cell(index, room.width);
        names.words(
            words::short(words::weekday(day)),
            (x + look.edge() / 2, 0),
            width,
            soft(FontSize::Caption),
        );
    }
    let left = room.height - caption - room.gap * whole(weeks);
    let heights = share(&vec![0; weeks], 1, left.max(1), left);
    let mut strips = vec![names];
    strips.extend(heights.into_iter().enumerate().map(|(index, height)| {
        let first = from.add(7 * i64::from(whole(index)));
        month_week(agenda, first, month.month, (room.width, height), look)
    }));
    strips
}

/// Where one of seven columns begins and how wide it is.
fn cell(index: usize, width: i32) -> (i32, i32) {
    let at = |index: usize| width * whole(index) / 7;
    (at(index), at(index + 1) - at(index))
}

/// The measures shared by the seven cells of a week in a month.
#[derive(Clone, Copy)]
struct Cells {
    edge: i32,
    /// Where the number stands.
    top: i32,
    /// Where the lines under the number begin.
    under: i32,
    line: i32,
    /// How many of those lines fit.
    lanes: usize,
}

impl Cells {
    fn new(height: i32, metrics: &DisplayMetrics) -> Self {
        let edge = metrics.tenth_mm(5);
        let line = FontSize::Caption.line_height();
        let top = metrics.rule_thickness() + edge / 2;
        let under = top + FontSize::Body.line_height();
        Self {
            edge,
            top,
            under,
            line,
            lanes: usize::try_from((height - under).max(0) / line).unwrap_or(0),
        }
    }

    fn lane(&self, lane: usize) -> i32 {
        self.under + self.line * whole(lane)
    }
}

fn month_week(
    agenda: &Agenda,
    first: Day,
    month: u8,
    (width, height): (i32, i32),
    look: &Look,
) -> Strip {
    let mut strip = Strip::new(width, height);
    strip.rule(&look.metrics);
    let cells = Cells::new(height, &look.metrics);
    let bars = bars(agenda, first);
    for index in 0..7 {
        let day = first.add(i64::from(whole(index)));
        let (x, room) = cell(index, width);
        strip.link(day_action(day), (x, 0), (room, height));
        let number = day.day.to_string();
        let at = (x + cells.edge, cells.top);
        if day == look.now.day {
            strip.reversed(&number, at, FontSize::Body, cells.edge);
        } else if day.month == month {
            strip.words(&number, at, room, black(FontSize::Body));
        } else {
            strip.words(&number, at, room, soft(FontSize::Body));
        }
        let crossing: Vec<usize> = bars
            .iter()
            .filter(|bar| bar.first <= index && index <= bar.last)
            .map(|bar| bar.lane)
            .collect();
        let own: Vec<&Item> = agenda
            .on(day)
            .into_iter()
            .filter(|item| !bars.iter().any(|bar| std::ptr::eq(bar.item, *item)))
            .collect();
        month_day(&mut strip, day, &own, &crossing, (x, room), cells);
    }
    for bar in bars.iter().filter(|bar| bar.lane < cells.lanes) {
        let (x, _) = cell(bar.first, width);
        let (last_x, last_width) = cell(bar.last, width);
        let long = last_x + last_width - x - cells.edge;
        let y = cells.lane(bar.lane);
        strip.fill((x + cells.edge / 2, y + 1), (long, cells.line - 2), TINT);
        strip.words(
            &drawable(&bar.item.event.title),
            (x + cells.edge, y),
            long - cells.edge,
            black(FontSize::Caption),
        );
    }
    strip.lighten();
    strip
}

/// Writes a day's own events under the bars that cross it.
fn month_day(
    strip: &mut Strip,
    day: Day,
    own: &[&Item],
    crossing: &[usize],
    (x, width): (i32, i32),
    cells: Cells,
) {
    let edge = cells.edge;
    let start = crossing.iter().map(|lane| lane + 1).max().unwrap_or(0);
    let hidden = crossing.iter().filter(|lane| **lane >= cells.lanes).count();
    let free = cells.lanes.saturating_sub(start);
    let shown = if own.len() <= free {
        own.len()
    } else {
        free.saturating_sub(1)
    };
    let ink = black(FontSize::Caption);
    for (offset, item) in own[..shown].iter().enumerate() {
        let y = cells.lane(start + offset);
        if fills(&item.event, day) {
            strip.fill((x + edge / 2, y + 1), (width - edge, cells.line - 2), TINT);
        }
        let text = drawable(&item.event.title);
        strip.words(&text, (x + edge, y), width - 2 * edge, ink);
    }
    let more = own.len() - shown + hidden;
    if more == 0 {
        return;
    }
    let text = format!("+{more}");
    if free > 0 {
        strip.words(&text, (x + edge, cells.lane(start + shown)), width, ink);
    } else {
        // With no line free the count goes beside the number, because a day
        // must not look empty when it is the busiest of the week.
        let y = cells.top + (FontSize::Body.line_height() - cells.line) / 2;
        strip.ending(&text, (x + width - edge, y), ink);
    }
}

// ---- A day ----

/// Something on a day's page.
enum Piece<'a> {
    /// A later day's name, over what is on then.
    Heading(Day),
    Event {
        item: &'a Item,
        day: Day,
        /// Its place in the page's own day, or nothing for a later day.
        at: Option<usize>,
    },
}

/// How many days after its own a day's page looks for something to show.
pub const AHEAD: i64 = 14;

/// The pages of a day. The last one goes on to the days after it while there
/// is room, since a page that is half empty can as well say what is next.
pub fn day(agenda: &Agenda, day: Day, room: Room, numbered: Room, look: &Look) -> Vec<Vec<Strip>> {
    let own: Vec<Piece> = agenda
        .on(day)
        .into_iter()
        .enumerate()
        .map(|(at, item)| Piece::Event {
            item,
            day,
            at: Some(at),
        })
        .collect();
    let mut strips: Vec<Strip> = own
        .iter()
        .map(|piece| draw_piece(piece, room.width, look))
        .collect();
    for lessons in (look.lessons)(day) {
        let action = lessons_action(lessons.id);
        strips.append(&mut lesson_strips(&lessons, action, room.width, look));
    }
    let total: i32 = strips.iter().map(|strip| strip.height() + room.gap).sum();
    let height = if total - room.gap <= room.height {
        room.height
    } else {
        numbered.height
    };
    let mut pages: Vec<Vec<Strip>> = vec![Vec::new()];
    let mut left = height;
    for strip in strips {
        let needs = strip.height() + room.gap;
        if needs - room.gap > left && pages.last().is_some_and(|page| !page.is_empty()) {
            pages.push(Vec::new());
            left = height;
        }
        left -= needs;
        if let Some(page) = pages.last_mut() {
            page.push(strip);
        }
    }
    if let Some(page) = pages.last_mut() {
        if page.is_empty() {
            let nothing = nothing_on(room.width, look);
            left -= nothing.height() + room.gap;
            page.push(nothing);
        }
        coming_up(agenda, day, left, room, look, page);
    }
    pages
}

/// Adds the days after `day` to a page until it is full.
fn coming_up(
    agenda: &Agenda,
    day: Day,
    mut left: i32,
    room: Room,
    look: &Look,
    page: &mut Vec<Strip>,
) {
    for later in (1..=AHEAD).map(|days| day.add(days)) {
        let items = agenda.on(later);
        let lessons = (look.lessons)(later);
        if items.is_empty() && (lessons.is_empty() || !look.only_lessons) {
            continue;
        }
        let heading = draw_piece(&Piece::Heading(later), room.width, look);
        let mut needs = heading.height() + room.gap;
        let mut strips = vec![heading];
        for item in items {
            let piece = Piece::Event {
                item,
                day: later,
                at: None,
            };
            let strip = draw_piece(&piece, room.width, look);
            needs += strip.height() + room.gap;
            strips.push(strip);
        }
        for lessons in lessons {
            let drawn = if look.only_lessons {
                lesson_strips(&lessons, day_action(later), room.width, look)
            } else {
                vec![lessons_in_a_line(&lessons, later, room.width, look)]
            };
            for strip in drawn {
                needs += strip.height() + room.gap;
                strips.push(strip);
            }
        }
        // A day is shown whole or not at all. Half of one would read as if
        // that were everything on it.
        if needs - room.gap > left {
            return;
        }
        left -= needs;
        page.append(&mut strips);
    }
}

fn nothing_on(width: i32, look: &Look) -> Strip {
    let line = FontSize::Body.line_height();
    let mut strip = Strip::new(width, line + 2 * look.edge());
    strip.words(
        "Nothing on this day.",
        (look.edge(), look.edge()),
        width,
        black(FontSize::Body),
    );
    strip.lighten();
    strip
}

fn draw_piece(piece: &Piece, width: i32, look: &Look) -> Strip {
    match piece {
        Piece::Heading(day) => heading(*day, width, look),
        Piece::Event { item, day, at } => day_event(item, *day, *at, width, look),
    }
}

fn heading(day: Day, width: i32, look: &Look) -> Strip {
    let edge = look.edge();
    let line = FontSize::Title.line_height();
    let height = (line + 3 * edge).max(look.metrics.touch_target_minimum());
    let mut strip = Strip::new(width, height);
    strip.link_whole(day_action(day));
    let before = if look.now.day.add(1) == day {
        "Tomorrow, "
    } else {
        ""
    };
    // At the largest text the whole date is wider than the page, and a date
    // cut short would lose its month.
    let mut texts: Vec<String> = words::dates(day, look.now.day)
        .iter()
        .map(|date| format!("{before}{date}"))
        .collect();
    let fits = texts
        .iter()
        .position(|text| wide(text, FontSize::Title) <= width - edge);
    let text = texts.swap_remove(fits.unwrap_or(texts.len() - 1));
    strip.words(
        &text,
        (edge, height - line - edge / 2),
        width,
        black(FontSize::Title),
    );
    strip.lighten();
    strip
}

/// Where the words begin on the page of a day, clear of the column of times.
fn beside_times(look: &Look) -> i32 {
    let column = look
        .time_width(FontSize::Body)
        .max(wide("All day", FontSize::Body))
        .max(wide("Until", FontSize::Body));
    column + 3 * look.edge()
}

/// A timetable's day: its name, and a line for each thing in it.
///
/// A long day is cut into more strips, because the reader takes a picture
/// taller than a third of the panel for a photograph.
fn lesson_strips(lessons: &Lessons, action: ActionId, width: i32, look: &Look) -> Vec<Strip> {
    let edge = look.edge();
    let line = FontSize::Note.line_height() + edge / 4;
    let tallest = look.metrics.height / 3 - 1;
    let most = usize::try_from((tallest - 2 * edge) / line - 1)
        .unwrap_or(1)
        .max(1);
    let left = beside_times(look);
    let mut strips = Vec::new();
    for (part, lines) in lessons.lines.chunks(most).enumerate() {
        let head = if part == 0 { line } else { 0 };
        let height = head + line * whole(lines.len()) + 2 * edge;
        let height = height.max(look.metrics.touch_target_default());
        let mut strip = Strip::new(width, height);
        strip.link_whole(action);
        let mut y = edge;
        if part == 0 {
            strip.rule(&look.metrics);
            let name = drawable(&lessons.name);
            strip.words(&name, (left, y), width - left, soft(FontSize::Note));
            y += line;
        }
        for lesson in lines {
            if lesson.is_now {
                strip.mark((0, y), (edge / 2, line));
            }
            let time = words::clock(lesson.start, look.twelve);
            strip.words(&time, (edge, y), left - edge, black(FontSize::Note));
            let what = drawable(&lesson.what);
            strip.words(&what, (left, y), width - left, black(FontSize::Note));
            y += line;
        }
        strip.lighten();
        strips.push(strip);
    }
    strips
}

/// When a timetable's day begins and ends, for a day that is only listed for
/// its events.
fn lessons_in_a_line(lessons: &Lessons, day: Day, width: i32, look: &Look) -> Strip {
    let edge = look.edge();
    let line = FontSize::Note.line_height();
    let height = (line + 2 * edge).max(look.metrics.touch_target_minimum());
    let mut strip = Strip::new(width, height);
    strip.rule(&look.metrics);
    strip.link_whole(day_action(day));
    let start = lessons.lines.iter().map(|lesson| lesson.start).min();
    let end = lessons.lines.iter().map(|lesson| lesson.end).max();
    let left = beside_times(look);
    let y = (height - line) / 2;
    let time = words::clock(start.unwrap_or(0), look.twelve);
    strip.words(&time, (edge, y), left - edge, black(FontSize::Note));
    let until = words::clock(end.unwrap_or(0), look.twelve);
    let text = format!("{}, until {until}", drawable(&lessons.name));
    strip.words(&text, (left, y), width - left, soft(FontSize::Note));
    strip.lighten();
    strip
}

fn day_event(item: &Item, day: Day, at: Option<usize>, width: i32, look: &Look) -> Strip {
    let event = &item.event;
    let edge = look.edge();
    let line = FontSize::Body.line_height();
    let note = FontSize::Note.line_height();
    let (start, end) = words::beside(event, day, look.twelve);
    let left = beside_times(look);
    let room = width - left;
    let title = lines(&drawable(&event.title), room, FontSize::Body, 2);
    let place = drawable(&event.location);
    let calendar = (look.calendar)(item.source).unwrap_or_default();
    let has_foot = !place.is_empty() || !calendar.is_empty();
    let right = line * whole(title.len()) + if has_foot { note } else { 0 };
    let beside = line + if end.is_empty() { 0 } else { note };
    let height = (right.max(beside) + 2 * edge).max(look.metrics.touch_target_default());

    let mut strip = Strip::new(width, height);
    strip.rule(&look.metrics);
    strip.link_whole(at.map_or_else(|| day_action(day), event_action));
    let mut y = edge;
    if is_on_now(event, look.now) && day == look.now.day {
        strip.bar(edge / 2);
    }
    let times = left - 2 * edge;
    strip.words(&start, (edge, y), times, black(FontSize::Body));
    strip.words(&end, (edge, y + line), times, soft(FontSize::Note));
    for text in &title {
        strip.words(text, (left, y), room, black(FontSize::Body));
        y += line;
    }
    let name = wide(&calendar, FontSize::Note).min(room / 2);
    if !calendar.is_empty() {
        let x = if place.is_empty() { left } else { width - name };
        strip.words(&calendar, (x, y), name + 1, soft(FontSize::Note));
    }
    if !place.is_empty() {
        let place_room = if calendar.is_empty() {
            room
        } else {
            room - name - 2 * edge
        };
        strip.words(&place, (left, y), place_room, black(FontSize::Note));
    }
    strip.lighten();
    strip
}

#[cfg(test)]
#[path = "diary_tests.rs"]
mod diary_tests;
