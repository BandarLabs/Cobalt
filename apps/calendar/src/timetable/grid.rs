//! The whole week on one page: a column for each day, and time down the side.
//!
//! There are no boxes. A line shows where something starts, and one more where
//! it ends if nothing follows it, so the paper between the words stays paper.

use super::axis::Axis;
use super::table::{Entry, Present, Table};
use crate::pen::{black, lines, wide, Room, Strip};
use crate::words::{self, drawable};
use kobo_ics::Day;
use kobo_sdk::{action_id, ActionId, DisplayMetrics};
use kobo_ui::FontSize;

/// What the page is about.
pub struct Week<'a> {
    pub table: &'a Table,
    pub days: &'a [Day],
    pub today: Day,
    pub present: &'a Present,
    pub first: u8,
    pub twelve: bool,
}

pub struct Drawing {
    pub strips: Vec<Strip>,
    /// A day with more at the same time than there is width for.
    pub crowded: Option<Day>,
}

/// The most things side by side in one day.
const LANES: usize = 3;

/// The action of a tap on a column.
pub fn day_action(day: Day) -> ActionId {
    action_id(&day_name(day.weekday()))
}

pub fn day_name(weekday: u8) -> String {
    format!("column-{weekday}")
}

/// An entry and where in the width of its day it goes.
struct Placed<'a> {
    index: usize,
    entry: &'a Entry,
    lane: usize,
    lanes: usize,
}

/// Puts what is on at the same time side by side.
fn side_by_side<'a>(entries: &[(usize, &'a Entry)]) -> (Vec<Placed<'a>>, bool) {
    let mut placed: Vec<Placed> = Vec::new();
    let mut ends: Vec<u16> = Vec::new();
    let mut group = 0;
    let mut crowded = false;
    for &(index, entry) in entries {
        if ends.iter().all(|end| *end <= entry.start) {
            // Everything before is over, so the full width is free again.
            ends.clear();
            group = placed.len();
        }
        let lane = match ends.iter().position(|end| *end <= entry.start) {
            Some(free) => {
                ends[free] = entry.end;
                free
            }
            None if ends.len() < LANES => {
                ends.push(entry.end);
                ends.len() - 1
            }
            None => {
                crowded = true;
                continue;
            }
        };
        placed.push(Placed {
            index,
            entry,
            lane,
            lanes: 1,
        });
        for one in &mut placed[group..] {
            one.lanes = ends.len();
        }
    }
    (placed, crowded)
}

/// The measures of the page that do not change from strip to strip.
struct Sheet {
    metrics: DisplayMetrics,
    /// The width of the column of times.
    margin: i32,
    column: i32,
    edge: i32,
    size: FontSize,
}

impl Sheet {
    fn new(week: &Week, width: i32, metrics: DisplayMetrics) -> Self {
        let edge = metrics.tenth_mm(8);
        let widest = if week.twelve { "12:00" } else { "00:00" };
        let margin = wide(widest, FontSize::Caption) + edge;
        let columns = i32::try_from(week.days.len()).unwrap_or(1).max(1);
        let column = (width - margin) / columns;
        // The largest type in which no word has to be broken, so that a week
        // of short names can be read from across a room.
        let room = column - 2 * edge;
        let fits = |size: FontSize| {
            week.table
                .entries
                .iter()
                .flat_map(|entry| entry.title.split_whitespace())
                .all(|word| wide(word, size) <= room)
        };
        let size = [FontSize::Body, FontSize::Note]
            .into_iter()
            .find(|size| fits(*size))
            .unwrap_or(FontSize::Caption);
        Self {
            metrics,
            margin,
            column,
            edge,
            size,
        }
    }

    fn left(&self, column: usize) -> i32 {
        self.margin + self.column * i32::try_from(column).unwrap_or(0)
    }
}

pub fn draw(week: &Week, room: Room, metrics: DisplayMetrics) -> Drawing {
    let sheet = Sheet::new(week, room.width, metrics);
    let mut crowded = None;
    let columns: Vec<Vec<Placed>> = week
        .days
        .iter()
        .map(|day| {
            let (placed, over) = side_by_side(&week.table.on(*day, week.first));
            if over {
                crowded = crowded.or(Some(*day));
            }
            placed
        })
        .collect();
    let spans: Vec<(u16, u16)> = columns
        .iter()
        .flatten()
        .map(|placed| (placed.entry.start, placed.entry.end))
        .collect();
    let head = head(week, &sheet, room.width);
    // The reader takes a picture taller than a third of the panel for a
    // photograph.
    let tallest = metrics.height / 3 - 1;
    let least = sheet.size.line_height() + sheet.edge / 2;
    // The line of text under the week needs a little air above it.
    let below = (room.height - head.height() - sheet.edge).min(enough(&spans, least, metrics));
    let mut strips = vec![head];
    // Every cut costs a gap, and the gaps come off the height that is cut.
    for count in 1..=6 {
        let axis = Axis::new(&spans, below - count * room.gap, least);
        let cuts = axis.cuts(tallest - sheet.edge);
        if i32::try_from(cuts.len()).is_ok_and(|cuts| cuts <= count) {
            strips.extend(cuts.into_iter().map(|(from, to)| {
                let air = if to == axis.bottom() { sheet.edge } else { 0 };
                body(week, &sheet, &columns, &axis, (from, to + air), room.width)
            }));
            break;
        }
    }
    Drawing { strips, crowded }
}

/// The most height a week is worth. One lesson alone would otherwise be drawn
/// as tall as the page.
fn enough(spans: &[(u16, u16)], least: i32, metrics: DisplayMetrics) -> i32 {
    let from = spans.iter().map(|span| span.0).min().unwrap_or(0);
    let to = spans.iter().map(|span| span.1).max().unwrap_or(0);
    let mut starts: Vec<u16> = spans.iter().map(|span| span.0).collect();
    starts.sort_unstable();
    starts.dedup();
    let starts = i32::try_from(starts.len()).unwrap_or(i32::MAX);
    let to_scale = i32::from(to.saturating_sub(from)) * metrics.tenth_mm(250) / 60;
    to_scale.max(starts.saturating_mul(3 * least))
}

/// The names of the days, with a bar under today's.
fn head(week: &Week, sheet: &Sheet, width: i32) -> Strip {
    let line = FontSize::Note.line_height();
    let height = (line + 2 * sheet.edge).max(sheet.metrics.touch_target_minimum());
    let mut strip = Strip::new(width, height);
    let room = sheet.column - 2 * sheet.edge;
    // All of them are written the same way: the longest that fits every day.
    let ways: [fn(&Day) -> String; 3] = [
        |day: &Day| format!("{} {}", words::weekday(*day), day.day),
        |day: &Day| format!("{} {}", words::short(words::weekday(*day)), day.day),
        |day: &Day| words::short(words::weekday(*day)).to_owned(),
    ];
    let fits = |way: &&fn(&Day) -> String| {
        let mut names = week.days.iter().map(way);
        names.all(|name| wide(&name, FontSize::Note) <= room)
    };
    let way = ways.iter().find(fits).unwrap_or(&ways[2]);
    for (at, day) in week.days.iter().enumerate() {
        let left = sheet.left(at);
        let name = way(day);
        let top = (height - line) / 2;
        strip.words(&name, (left + sheet.edge, top), room, black(FontSize::Note));
        if *day == week.today {
            let thick = sheet.edge / 2;
            strip.mark((left + sheet.edge, height - thick), (room, thick));
        }
        strip.link(day_action(*day), (left, 0), (sheet.column, height));
    }
    strip.lighten();
    strip
}

/// The page between two heights.
fn body(
    week: &Week,
    sheet: &Sheet,
    columns: &[Vec<Placed>],
    axis: &Axis,
    (from, to): (i32, i32),
    width: i32,
) -> Strip {
    let mut strip = Strip::new(width, to - from);
    hours(&mut strip, week, columns, axis, (from, to));
    for (at, (column, day)) in columns.iter().zip(week.days).enumerate() {
        let left = sheet.left(at);
        for placed in column {
            entry(
                &mut strip,
                week,
                sheet,
                axis,
                (from, to),
                (left, *day),
                placed,
            );
        }
        strip.link(day_action(*day), (left, 0), (sheet.column, to - from));
    }
    strip.lighten();
    strip
}

/// The times down the side: every start there is room for, and the last end.
fn hours(
    strip: &mut Strip,
    week: &Week,
    columns: &[Vec<Placed>],
    axis: &Axis,
    (from, to): (i32, i32),
) {
    let entries = || columns.iter().flatten().map(|placed| placed.entry);
    let mut starts: Vec<u16> = entries().map(|entry| entry.start).collect();
    starts.sort_unstable();
    starts.dedup();
    let line = FontSize::Caption.line_height();
    let label = |minute: u16| {
        let text = words::clock(minute, week.twelve);
        // Down the side there is no room for am and pm, and no need of them.
        text.split(' ').next().unwrap_or_default().to_owned()
    };
    let last = entries().map(|entry| entry.end).max().unwrap_or(0);
    let last_top = axis.at(last) - line;
    let mut free = from;
    for start in starts {
        let top = axis.at(start);
        if top < free || top >= to || top + line > to {
            continue;
        }
        strip.words(
            &label(start),
            (0, top - from),
            strip.width(),
            black(FontSize::Caption),
        );
        free = top + line;
    }
    if last_top >= free && last_top + line <= to {
        strip.words(
            &label(last),
            (0, last_top - from),
            strip.width(),
            black(FontSize::Caption),
        );
    }
}

/// One entry, or as much of it as is on this strip.
fn entry(
    strip: &mut Strip,
    week: &Week,
    sheet: &Sheet,
    axis: &Axis,
    (from, to): (i32, i32),
    (left, day): (i32, Day),
    placed: &Placed,
) {
    let Placed {
        index,
        entry,
        lane,
        lanes,
    } = placed;
    let (top, bottom) = (axis.at(entry.start), axis.at(entry.end));
    if bottom <= from || top >= to {
        return;
    }
    let lane_width = (sheet.column - sheet.edge) / i32::try_from(*lanes).unwrap_or(1).max(1);
    let x = left + sheet.edge / 2 + lane_width * i32::try_from(*lane).unwrap_or(0);
    let width = lane_width - sheet.edge / 4;
    let (part_top, part_bottom) = (top.max(from) - from, bottom.min(to) - from);

    if top >= from {
        strip.rule_at((x, part_top), width, &sheet.metrics);
    }
    let is_followed = week
        .table
        .on(day, week.first)
        .iter()
        .any(|(_, other)| other.start == entry.end);
    if bottom <= to && !is_followed {
        // As high as the line of something starting then in the next column.
        let lowest = strip.height() - sheet.metrics.rule_thickness();
        strip.rule_at((x, part_bottom.min(lowest)), width, &sheet.metrics);
    }
    // The bar stands in the space between two columns, clear of the words.
    let thick = sheet.edge / 2;
    let bar = ((x - thick, part_top), (thick, part_bottom - part_top));
    if week.present.now.contains(&(*index, day)) {
        strip.mark(bar.0, bar.1);
    } else if week.present.next == Some((*index, day)) {
        strip.dashes(bar.0, bar.1);
    }

    // The words go on the first strip with room for a line of them.
    let line = sheet.size.line_height();
    let here = part_bottom - part_top;
    let has_room_above = top < from && from - top >= line;
    let has_room = top >= from && (here >= line || bottom <= to);
    if has_room_above || !(has_room || top < from) {
        return;
    }
    let indent = x + sheet.edge / 2 + sheet.edge / 4;
    let room = x + width - indent;
    let small = FontSize::Caption.line_height();
    let pad = ((here - line) / 2).clamp(0, sheet.edge / 4);
    let mut y = part_top + pad;
    let left_over = here - pad;
    let with_place = !entry.place.is_empty() && left_over >= line + small;
    let for_title = left_over - if with_place { small } else { 0 };
    let most = usize::try_from(for_title / line).unwrap_or(1).max(1);
    for words in lines(&drawable(&entry.title), room, sheet.size, most) {
        strip.words(&words, (indent, y), room, black(sheet.size));
        y += line;
    }
    if with_place {
        let most = usize::try_from((part_bottom - y) / small).unwrap_or(1);
        for words in lines(&drawable(&entry.place), room, FontSize::Caption, most) {
            strip.words(&words, (indent, y), room, black(FontSize::Caption));
            y += small;
        }
    }
}

#[cfg(test)]
#[path = "grid_tests.rs"]
mod tests;
