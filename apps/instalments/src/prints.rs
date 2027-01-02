//! The pages of this app that are set in type: the front with the novel of
//! the week, a shelf of novels, one novel, and today's part.

use crate::novels::Novel;
use crate::sheet::{
    first_lines, holds, lines, one_line, title_lines, Cut, Entry, Item, Measures, Printed, Setting,
    Sheet, Type,
};
use kobo_sdk::DisplayMetrics;

/// The front of the app.
pub struct Front<'a> {
    pub facts: (&'a str, &'a str),
    pub novel: &'a Novel,
    pub action: &'a str,
    /// Over the title and under the author.
    pub kicker: &'a str,
    pub length: &'a str,
    pub index: &'a [Entry],
}

pub fn front(face: &mut Type, metrics: &DisplayMetrics, page: &Front<'_>) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let foot = sheet.height - measures.mm(42);
    let index = sheet.index(face, page.index, 2, foot, &measures);
    let top = sheet.nameplate(face, "Instalments", page.facts, &measures);
    let room = index - top;
    let kicker = measures.kicker;
    let mut y = top + measures.gap;
    y = sheet.centred(face, page.kicker, y, kicker);
    y += measures.mm(4);
    let (title, setting) = title_lines(
        face,
        &page.novel.title,
        measures.line,
        room * 36 / 100,
        &measures,
    );
    for line in &title {
        y = sheet.centred(face, &line.text, y, setting);
    }
    y += measures.mm(8);
    let by = format!("{}. {}", page.novel.by(), page.length);
    for line in lines(face, &by, measures.line, kicker).iter().take(2) {
        y = sheet.centred(face, &line.text, y, kicker);
    }
    y += measures.gap;
    let foot = index - measures.gap;
    if !page.novel.opening.is_empty() && foot - y >= 2 * measures.body.leading {
        sheet.prose(
            face,
            &page.novel.opening,
            (y, foot),
            columns(&measures),
            measures.body,
            &measures,
        );
    }
    sheet.place(page.action, 0, top, sheet.width, index - top);
    sheet.finish()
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

/// How many novels a page of a shelf holds.
pub fn shelf_holds(metrics: &DisplayMetrics, openings: bool) -> usize {
    let measures = Measures::of(metrics);
    let room = metrics.height - measures.mm(12) - measures.foot_row - measures.mm(4);
    holds(room, openings, &measures)
}

pub fn shelf(
    face: &mut Type,
    metrics: &DisplayMetrics,
    items: &[Item],
    (page, pages): (usize, usize),
    each: usize,
) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let foot = sheet.pager(face, (page, pages), &measures);
    let top = measures.mm(6);
    sheet.catalogue(face, items, (top, foot), each, &measures);
    sheet.finish()
}

/// How many entries a page of an index in two columns holds.
pub fn index_holds(metrics: &DisplayMetrics, columns: i32) -> usize {
    let measures = Measures::of(metrics);
    let room = metrics.height - measures.mm(14) - measures.foot_row - measures.mm(4);
    usize::try_from(room / measures.foot_row * columns)
        .unwrap_or(1)
        .max(1)
}

/// A page that is all index, such as the authors.
pub fn index(
    face: &mut Type,
    metrics: &DisplayMetrics,
    entries: &[Entry],
    columns: i32,
    turned: (usize, usize),
) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    sheet.pager(face, turned, &measures);
    let count = i32::try_from(entries.len()).unwrap_or(0);
    let rows = (count + columns - 1) / columns;
    let foot = measures.mm(10) + rows * measures.foot_row;
    sheet.index(face, entries, columns, foot, &measures);
    sheet.finish()
}

/// One novel, before it is started or gone on with.
pub struct Plate<'a> {
    pub novel: &'a Novel,
    /// Each a line under the author.
    pub facts: &'a [String],
    pub index: &'a [Entry],
    /// The action, its words and what stands beside them.
    pub band: (&'a str, &'a str, &'a str),
}

pub fn plate(face: &mut Type, metrics: &DisplayMetrics, page: &Plate<'_>) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let foot = sheet.height - measures.mm(42);
    let index = sheet.index(face, page.index, 1, foot, &measures);
    let (action, words, note) = page.band;
    let band = sheet.band(face, action, (words, note), index - measures.gap, &measures);
    let room = band - measures.gap;
    let mut y = measures.mm(26);
    let (title, setting) = title_lines(
        face,
        &page.novel.title,
        measures.line,
        room * 34 / 100,
        &measures,
    );
    for line in &title {
        y = sheet.centred(face, &line.text, y, setting);
    }
    y += measures.mm(12);
    let author = Setting {
        cut: Cut::Italic,
        ..measures.large
    };
    if !page.novel.author.is_empty() {
        let by = one_line(face, &page.novel.author, measures.line, author);
        y = sheet.centred(face, &by, y, author);
    }
    if !page.novel.translator.is_empty() {
        let by = format!("Translated by {}", page.novel.translator);
        let by = one_line(face, &by, measures.line, measures.kicker);
        y = sheet.centred(face, &by, y, measures.kicker);
    }
    y += measures.gap;
    let small = measures.small;
    let tall = i32::try_from(page.facts.len()).unwrap_or(0) * small.leading + measures.mm(14);
    if room - y >= tall {
        sheet.rule(measures.margin, y, measures.line, measures.heavy);
        y += measures.heavy + measures.mm(7);
        for fact in page.facts {
            let words = one_line(face, fact, measures.line, small);
            y = sheet.centred(face, &words, y, small);
        }
        y += measures.mm(7);
        sheet.rule(measures.margin, y, measures.line, measures.light);
        y += measures.light + measures.mm(16);
    }
    if !page.novel.opening.is_empty() {
        let setting = roomy(face, &page.novel.opening, room - y, &measures);
        if room - y >= 2 * setting.leading {
            sheet.prose(face, &page.novel.opening, (y, room), 1, setting, &measures);
        }
    }
    sheet.finish()
}

/// Large type for an opening when all of it still fits, and the size of the
/// text when it does not.
fn roomy(face: &mut Type, text: &str, room: i32, measures: &Measures) -> Setting {
    let width = face.width(text, measures.large);
    // A large first letter and ragged ends take about a tenth.
    let rows = width * 11 / 10 / measures.line.max(1) + 2;
    if rows * measures.large.leading <= room {
        measures.large
    } else {
        measures.body
    }
}

/// Today's part, as the front of a paper that comes out once a day.
pub struct Daily<'a> {
    pub date: &'a str,
    pub number: &'a str,
    pub title: &'a str,
    pub author: &'a str,
    pub chapter: &'a str,
    /// How the part opens, a paragraph to a line.
    pub opening: &'a str,
    pub band: (&'a str, &'a str, &'a str),
    /// What comes after it, or what was read before it.
    pub next: &'a str,
    pub index: &'a [Entry],
}

pub fn daily(face: &mut Type, metrics: &DisplayMetrics, page: &Daily<'_>) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let foot = sheet.height - measures.mm(42);
    let index = sheet.index(face, page.index, 2, foot, &measures);
    let small = measures.small;
    let next = lines(face, page.next, measures.line, small);
    let tall = i32::try_from(next.len()).unwrap_or(1) * small.leading;
    let mut at = index - measures.mm(12) - tall;
    let (action, words, note) = page.band;
    let band = sheet.band(face, action, (words, note), at - measures.mm(10), &measures);
    for line in &next {
        at = sheet.centred(face, &line.text, at, small);
    }

    let mut y = measures.mm(24);
    sheet.rule(measures.margin, y, measures.line, measures.heavy);
    y += measures.heavy;
    y = sheet.fact_line(face, (page.date, page.number), y, &measures);
    y += measures.mm(16);
    let room = band - y;
    let (title, setting) = title_lines(face, page.title, measures.line, room * 36 / 100, &measures);
    for line in &title {
        y = sheet.centred(face, &line.text, y, setting);
    }
    y += measures.mm(8);
    let by = one_line(face, page.author, measures.line, measures.kicker);
    y = sheet.centred(face, &by, y, measures.kicker);
    y += measures.gap;
    if !page.chapter.is_empty() {
        sheet.rule(measures.margin, y, measures.line, measures.light);
        y += measures.mm(12);
        let head = measures.heading(35);
        let set = lines(face, page.chapter, measures.line, head);
        for line in first_lines(face, set, 2, measures.line, head) {
            y = sheet.centred(face, &line.text, y, head);
        }
    }
    y += measures.mm(12);
    let foot = band - measures.mm(14);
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
    sheet.place(
        page.band.0,
        0,
        measures.mm(135),
        sheet.width,
        band - measures.mm(135),
    );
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

/// The lengths, each with a few of the novels that are of it.
pub fn lengths(face: &mut Type, metrics: &DisplayMetrics, entries: &[Entry]) -> Printed {
    let measures = Measures::of(metrics);
    let mut sheet = Sheet::new(metrics);
    let top = measures.mm(10);
    sheet.rule(measures.margin, top, measures.line, measures.heavy);
    let foot = sheet.height - measures.mm(4);
    sheet.guide(face, entries, 1, (top + measures.heavy, foot), &measures);
    sheet.finish()
}
