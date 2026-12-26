//! The pages of this app that are set in type: the front with the story for
//! tonight, the kinds of story, the authors and a shelf.

use crate::sheet::{
    holds, lines, title_lines, Cell, Entry, Item, Measures, Printed, Setting, Sheet, Type,
};
use crate::stories::Story;
use kobo_sdk::DisplayMetrics;

/// The front of the app.
pub struct Front<'a> {
    pub facts: (&'a str, &'a str),
    pub story: &'a Story,
    pub action: &'a str,
    /// How the story opens, a paragraph to a line.
    pub opening: &'a str,
    pub lengths: &'a [Cell],
    pub index: &'a [Entry],
}

/// Room below everything that can be tapped. A target nearer the edge of the
/// panel than this is not one.
const FOOT: i32 = 42;

pub fn front(face: &mut Type, metrics: &DisplayMetrics, page: &Front<'_>) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let foot = sheet.height - measures.mm(FOOT);
    let index = sheet.index(face, page.index, 2, foot, &measures);
    let strip = index - strip_height(face, metrics, page.lengths, &measures);
    sheet.strip(face, page.lengths, None, strip, &measures);
    let top = sheet.nameplate(face, "Short Stories", page.facts, &measures);
    let room = strip - top;
    let kicker = measures.kicker;
    let mut y = top + measures.gap;
    y = sheet.centred(face, "Tonight\u{2019}s story", y, kicker);
    y += measures.mm(4);
    let (title, setting) = title_lines(
        face,
        page.story.title,
        measures.line,
        room * 38 / 100,
        &measures,
    );
    for line in &title {
        y = sheet.centred(face, &line.text, y, setting);
    }
    y += measures.mm(8);
    let by = format!("{}. {} minutes", page.story.by(), page.story.minutes());
    for line in lines(face, &by, measures.line, kicker).iter().take(2) {
        y = sheet.centred(face, &line.text, y, kicker);
    }
    y += measures.gap;
    let foot = strip - measures.gap;
    if foot - y >= 2 * measures.body.leading {
        sheet.prose(
            face,
            page.opening,
            (y, foot),
            columns(&measures),
            measures.body,
            &measures,
        );
    }
    sheet.place(page.action, 0, top, sheet.width, strip - top);
    sheet.finish()
}

/// How tall the row of lengths is. It is set once on a page nobody sees, so
/// that there is one place where its height is decided.
fn strip_height(
    face: &mut Type,
    metrics: &DisplayMetrics,
    cells: &[Cell],
    measures: &Measures,
) -> i32 {
    Sheet::new(metrics).strip(face, cells, None, 0, measures)
}

/// Two columns while a column has room for a few words, and one after that.
fn columns(measures: &Measures) -> i32 {
    let letter = i32::try_from(measures.body.size).unwrap_or(1).max(1);
    if measures.column / letter >= 11 {
        2
    } else {
        1
    }
}

/// Which length a page is narrowed to, and the others to change to.
pub struct Lengths<'a> {
    pub cells: &'a [Cell],
    pub chosen: usize,
}

/// The kinds of story, each with a few of its titles.
pub fn kinds(
    face: &mut Type,
    metrics: &DisplayMetrics,
    lengths: &Lengths<'_>,
    entries: &[Entry],
) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let top = measures.mm(6);
    let top = sheet.strip(face, lengths.cells, Some(lengths.chosen), top, &measures);
    let foot = sheet.height - measures.mm(4);
    sheet.guide(face, entries, 2, (top, foot), &measures);
    sheet.finish()
}

/// How many stories a page of a shelf holds.
pub fn shelf_holds(
    face: &mut Type,
    metrics: &DisplayMetrics,
    lengths: Option<&Lengths<'_>>,
) -> usize {
    let measures = Measures::of(metrics);
    let strip = lengths.map_or(0, |lengths| {
        strip_height(face, metrics, lengths.cells, &measures)
    });
    let room = metrics.height - measures.mm(12) - strip - measures.foot_row - measures.mm(4);
    holds(room, true, &measures)
}

pub fn shelf(
    face: &mut Type,
    metrics: &DisplayMetrics,
    lengths: Option<&Lengths<'_>>,
    items: &[Item],
    (page, pages): (usize, usize),
    each: usize,
) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let foot = sheet.pager(face, (page, pages), &measures);
    let mut top = measures.mm(6);
    if let Some(lengths) = lengths {
        top = sheet.strip(face, lengths.cells, Some(lengths.chosen), top, &measures);
    }
    sheet.catalogue(face, items, (top, foot), each, &measures);
    sheet.finish()
}

/// How many entries a page of an index in two columns holds.
pub fn index_holds(metrics: &DisplayMetrics) -> usize {
    let measures = Measures::of(metrics);
    let room = metrics.height - measures.mm(14) - measures.foot_row - measures.mm(4);
    usize::try_from(room / measures.foot_row * 2)
        .unwrap_or(1)
        .max(1)
}

/// A page that is all index: the authors.
pub fn index(
    face: &mut Type,
    metrics: &DisplayMetrics,
    entries: &[Entry],
    turned: (usize, usize),
) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    sheet.pager(face, turned, &measures);
    let rows = i32::try_from(entries.len().div_ceil(2)).unwrap_or(0);
    let foot = measures.mm(10) + rows * measures.foot_row;
    sheet.index(face, entries, 2, foot, &measures);
    sheet.finish()
}

/// The page that says where the texts come from, or nothing when the words
/// do not all go on one page at the size the owner reads at.
pub fn colophon(
    face: &mut Type,
    metrics: &DisplayMetrics,
    title: &str,
    words: &str,
    counts: &[Entry],
) -> Option<Printed> {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let mut foot = sheet.height - measures.mm(30);
    for entry in counts.iter().rev() {
        foot -= measures.foot_row;
        let level = Setting {
            leading: measures.foot_row,
            ..measures.entry
        };
        let quiet = Setting {
            leading: measures.foot_row,
            ..measures.entry_note
        };
        sheet.write(face, &entry.name, measures.margin, foot, level);
        let across = face.width(&entry.note, quiet);
        let x = measures.margin + measures.line - across;
        sheet.write(face, &entry.note, x, foot, quiet);
        sheet.rule(measures.margin, foot, measures.line, measures.light);
    }
    sheet.rule(measures.margin, foot, measures.line, measures.heavy);
    let mut y = measures.mm(24);
    let (set, setting) = title_lines(face, title, measures.line, sheet.height / 5, &measures);
    for line in &set {
        y = sheet.centred(face, &line.text, y, setting);
    }
    y += measures.mm(14);
    sheet.rule(measures.margin, y, measures.line, measures.heavy);
    y += measures.mm(20);
    let room = (y, foot - measures.mm(10));
    // The large size when it goes on the page, and the size of a text when
    // that does not.
    for size in [measures.large, measures.body] {
        let mut trial = Sheet::new(metrics);
        if trial.prose(face, words, room, 1, size, &measures) {
            sheet.prose(face, words, room, 1, size, &measures);
            return Some(sheet.finish());
        }
    }
    None
}
