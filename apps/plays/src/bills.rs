//! The pages of the theatre: its front, the bill of one play, and the lists.
//!
//! They are set the way playbills are, in one typeface at many sizes, with
//! heavy and light rules between and dots from a name to its figure. Every
//! number on them was counted.

use crate::ink::{display, height, Cut, Face, Measures, Setting, Sheet};
use crate::press::Room;

/// What the front of the theatre says.
pub struct Front {
    pub plays: usize,
    pub kept: usize,
    /// The play that was read last: its title, who wrote it, and where the
    /// owner is in it.
    pub open: Option<(String, String, String)>,
    /// The plays that are on the reader from the start: action and title.
    pub shelf: Vec<(String, String)>,
    /// How many scenes for two there are, and the shortest and the longest.
    pub scenes: (usize, u32, u32),
    pub speeches: (usize, u32, u32),
    /// The index: action, label and figure.
    pub index: Vec<(&'static str, String, String)>,
}

/// Draws the front.
pub fn front(face: &mut Face, m: &Measures, room: Room, front: &Front) -> Sheet {
    let mut sheet = Sheet::new(room.width, room.height);
    let (left, right) = (m.margin, room.width - m.margin);
    let across = right - left;
    let mut y = m.mm(34);
    // The masthead, with a fact in each ear.
    let mast = Setting::new(m.mm(104), 100, Cut::Bold);
    let kept = format!("{} on the reader", front.kept);
    let mut ear = m.small.cut(Cut::Italic);
    // In the largest type the ears would reach the name between them.
    let beside = (across - face.width("PLAYS", mast)) / 2 - m.gap;
    while face.width(&kept, ear) > beside && ear.size > 14 {
        ear.size -= 1;
    }
    let ears = y + mast.leading - ear.leading - m.mm(14);
    sheet.write(face, &format!("{} plays", front.plays), left, ears, ear);
    sheet.ending(face, &kept, right, ears, ear);
    sheet.centred(face, "PLAYS", y, mast);
    y += mast.leading + m.mm(4);
    y = sheet.double_rule(left, y, across, m) + m.gap;

    // The index is measured from the foot up, and the play in the middle has
    // what is left.
    let rows = i32::try_from(front.index.len().div_ceil(2)).unwrap_or(1);
    let row = m.touch.max(m.body.leading + m.mm(16));
    let index = room.reach.min(room.height - m.mm(28)) - rows * row;
    let figures = Setting::new(m.mm(78), 100, Cut::Bold);
    let finders = figures.leading + m.kicker.leading + m.small.leading + m.mm(46);
    let foot = index - m.gap - finders;
    feature(face, m, &mut sheet, front, (y, foot - m.gap));

    y = sheet.double_rule(left, foot, across, m) + m.gap;
    let half = across / 2;
    let columns = [
        (left, "duets", "Scenes for two", front.scenes),
        (left + half, "speeches", "Speeches", front.speeches),
    ];
    for (x, action, label, (count, least, most)) in columns {
        let centre = |width: i32| x + (half - width) / 2;
        let mut y = y;
        let width = face.spaced_width(label, m.kicker);
        sheet.spaced(face, label, centre(width), y, m.kicker);
        y += m.kicker.leading;
        let count = thousands(count);
        let width = face.width(&count, figures);
        sheet.write(face, &count, centre(width), y, figures);
        // Clear of the tail of a comma.
        y += figures.leading + m.mm(6);
        let span = format!("from {least} to {most} minutes");
        let width = face.width(&span, ear);
        sheet.write(face, &span, centre(width), y, ear);
        sheet.link(action, x, foot, half, index - foot - m.light);
    }
    sheet.rule(left + half, y, m.light, index - y - m.gap);

    sheet.rule(left, index - m.light, across, m.light);
    let gutter = m.mm(50);
    let column = (across - gutter) / 2;
    for (number, (action, label, figure)) in (0..).zip(&front.index) {
        let x = left + (number / rows) * (column + gutter);
        let y = index + (number % rows) * row;
        let text = y + (row - m.body.leading) / 2;
        let end = x + face.width(label, m.name);
        sheet.write(face, label, x, text, m.name);
        if !figure.is_empty() {
            let from = sheet.ending(face, figure, x + column, text, m.body);
            sheet.leaders(face, end + m.mm(8), from - m.mm(8), text, m.body.light());
        }
        sheet.link(action, x - gutter / 2, y, column + gutter, row);
    }
    sheet
}

/// The middle of the front: the play that is being read, or the plays that
/// are on the reader when none has been opened yet.
fn feature(
    face: &mut Face,
    m: &Measures,
    sheet: &mut Sheet,
    front: &Front,
    (from, to): (i32, i32),
) {
    let across = sheet.width - 2 * m.margin;
    let tall = to - from;
    if let Some((title, author, place)) = &front.open {
        let under = m.body.cut(Cut::Italic);
        let small = m.kicker.leading + m.mm(24) + 2 * under.leading + m.mm(10);
        let lines = display(face, title, across, tall - small, m.mm(260), 4);
        let mut y = from + (tall - small - height(&lines)) / 2;
        sheet.spaced_centred(face, "Open at your place", y, m.kicker);
        y += m.kicker.leading + m.mm(12);
        for (line, setting) in &lines {
            sheet.centred(face, line, y, *setting);
            y += setting.leading;
        }
        y += m.mm(12);
        for line in [author, place] {
            let line = face.clipped(line, under, across);
            sheet.centred(face, &line, y, under);
            y += under.leading;
        }
        sheet.link("open", 0, from, sheet.width, tall);
        return;
    }
    let mut y = from;
    sheet.spaced_centred(face, "On the reader now", y, m.kicker);
    y += m.kicker.leading + m.mm(6);
    let count = i32::try_from(front.shelf.len()).unwrap_or(1).max(1);
    // Every other title is set large, as a bill gives its principals.
    let share = (to - y) / count;
    for (number, (action, title)) in (0..).zip(&front.shelf) {
        let tall = if number % 2 == 0 {
            share * 130 / 100
        } else {
            share * 70 / 100
        };
        if number % 2 == 0 {
            let line = display(face, title, across, tall, tall * 100 / 108, 1);
            let y = y + (tall - height(&line)) / 2;
            for (line, setting) in &line {
                sheet.centred(face, line, y, *setting);
            }
        } else {
            let setting = Setting::new((tall * 70 / 100).min(m.mm(50)), 110, Cut::Italic);
            let line = face.clipped(title, setting, across);
            sheet.centred(face, &line, y + (tall - setting.leading) / 2, setting);
        }
        sheet.link(action, 0, y, sheet.width, tall);
        y += tall;
    }
}

/// `1234` as `1,234`.
pub fn thousands(count: usize) -> String {
    if count < 1000 {
        count.to_string()
    } else {
        format!("{},{:03}", count / 1000, count % 1000)
    }
}

/// One person on a bill.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Role {
    pub action: String,
    pub name: String,
    pub about: String,
    pub speeches: usize,
    pub is_mine: bool,
}

/// The title page of a play.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Bill {
    pub title: String,
    pub author: String,
    /// "A tragedy in five acts, in verse".
    pub sort: String,
    pub translator: String,
    /// What stands over the persons.
    pub kicker: String,
    pub roles: Vec<Role>,
    /// How long it is, who is wanted for it, and where the text is from.
    pub facts: Vec<String>,
}

/// Draws one page of a title page, and says how many pages it takes to name
/// everybody.
pub fn bill(face: &mut Face, m: &Measures, room: Room, bill: &Bill, page: usize) -> (Sheet, usize) {
    let mut sheet = Sheet::new(room.width, room.height);
    let (left, right) = (m.margin, room.width - m.margin);
    let across = right - left;
    let row = m.touch.max(m.body.leading + m.mm(14));
    let small = m.small.cut(Cut::Italic);
    let facts = i32::try_from(bill.facts.len()).unwrap_or(0) * small.leading + m.gap;

    // The first page has the title over the persons, and the others the
    // persons alone.
    let (head, top) = title_head(face, m, room, bill);

    let kicker = m.kicker.leading + m.mm(8);
    let turning = m.touch;
    let fits = |from: i32, foot: i32| usize::try_from((foot - from - kicker) / row).unwrap_or(0);
    let whole = fits(top, room.height - facts);
    let first = if bill.roles.len() <= whole {
        whole
    } else {
        fits(top, room.height - facts - turning).max(1)
    };
    let rest = fits(m.mm(16), room.height - turning).max(1);
    let pages = 1 + bill.roles.len().saturating_sub(first).div_ceil(rest);
    let page = page.min(pages - 1);
    let (mut y, shown) = if page == 0 {
        sheet = head;
        (top, &bill.roles[..bill.roles.len().min(first)])
    } else {
        let from = first + (page - 1) * rest;
        let to = bill.roles.len().min(from + rest);
        (m.mm(16), &bill.roles[from..to])
    };
    sheet.spaced(face, &bill.kicker, left, y, m.kicker);
    let speeches = "speeches";
    sheet.ending(face, speeches, right, y, small);
    y += kicker;
    for role in shown {
        let text = y + (row - m.body.leading) / 2;
        let name = face.clipped(&role.name, m.name, across * 6 / 10);
        // "Algernon Moncrieff" and not "Algernon, Algernon Moncrieff".
        let (before, after) = whole_name(&role.name, &role.about).unwrap_or_default();
        let mut end = left;
        if !before.is_empty() {
            sheet.write(face, before, end, text, m.body);
            end += face.width(&format!("{before} "), m.body);
        }
        sheet.write(face, &name, end, text, m.name);
        end += face.width(&name, m.name);
        if !after.is_empty() {
            let gap = if after.starts_with(',') { "" } else { " " };
            let after = format!("{gap}{after}");
            sheet.write(face, &after, end, text, m.body);
            end += face.width(&after, m.body);
        }
        let about = if before.len() + after.len() > 0 {
            ""
        } else {
            role.about.as_str()
        };
        let count = role.speeches.to_string();
        let from = right - face.width(&count, m.body);
        let about = if role.is_mine && about.is_empty() {
            "your part".to_owned()
        } else if role.is_mine {
            format!("{about}, your part")
        } else {
            about.to_owned()
        };
        if !about.is_empty() {
            let left = from - end - m.mm(60);
            let about = face.clipped(&format!(", {}", low(&about)), m.body, left.max(0));
            if about.chars().count() > 6 {
                sheet.write(face, &about, end, text, m.body);
                end += face.width(&about, m.body);
            }
        }
        sheet.leaders(face, end + m.mm(8), from - m.mm(8), text, m.body.light());
        sheet.write(face, &count, from, text, m.body);
        if role.is_mine {
            sheet.rule(left, text + m.body.leading, across, m.heavy);
        }
        sheet.link(&role.action, 0, y, room.width, row);
        y += row;
    }
    if page == 0 {
        let mut y = room.height - facts + m.gap;
        if pages > 1 {
            y -= turning;
        }
        // Under the last person when the page is not full, so that the foot
        // is a foot and not a line adrift.
        for line in &bill.facts {
            let line = face.clipped(line, small, across);
            sheet.centred(face, &line, y - m.mm(4), small);
            y += small.leading;
        }
    }
    if pages > 1 {
        turner(face, m, &mut sheet, page, pages);
    }
    (sheet, pages)
}

/// The title over the persons, and where it ends.
fn title_head(face: &mut Face, m: &Measures, room: Room, bill: &Bill) -> (Sheet, i32) {
    let across = room.width - 2 * m.margin;
    let mut head = Sheet::new(room.width, room.height);
    let mut y = m.mm(16);
    if !bill.author.is_empty() {
        let author = face.clipped(&bill.author, m.kicker, across * 8 / 10);
        head.spaced_centred(face, &author, y, m.kicker);
        y += m.kicker.leading + m.mm(10);
    }
    let lines = display(
        face,
        &bill.title,
        across,
        room.height * 30 / 100,
        m.mm(230),
        4,
    );
    for (line, setting) in &lines {
        head.centred(face, line, y, *setting);
        y += setting.leading;
    }
    y += m.mm(8);
    let under = m.body.cut(Cut::Italic);
    for line in [&bill.sort, &bill.translator] {
        if !line.is_empty() {
            for line in face.lines(line, under, across, 2) {
                head.centred(face, &line, y, under);
                y += under.leading;
            }
        }
    }
    y = head.double_rule(m.margin, y + m.gap, across, m) + m.gap;
    (head, y)
}

/// A description that goes on from a name: "Hamlet, son of the late King".
/// What stands before and after the name in the edition's fuller one: "Hon."
/// and "Fairfax" round Gwendolen. None when it says something else.
fn whole_name<'a>(name: &str, about: &'a str) -> Option<(&'a str, &'a str)> {
    let at = about.find(name)?;
    let (before, after) = (
        about[..at].trim_end(),
        about[at + name.len()..].trim_start(),
    );
    let is_apart = about[..at].is_empty() || about[..at].ends_with(' ');
    // Every other word of a name has a capital: "Hon. Gwendolen Fairfax".
    let is_name = |words: &str| {
        words
            .split_whitespace()
            .all(|word| word.starts_with(char::is_uppercase))
    };
    let ends =
        about[at + name.len()..].is_empty() || about[at + name.len()..].starts_with([' ', ',']);
    let is_short = about.chars().count() <= 40;
    (is_apart && ends && is_short && is_name(before) && is_name(after)).then_some((before, after))
}

fn low(about: &str) -> String {
    let mut words = about.split(' ');
    let first = words.next().unwrap_or_default();
    let opens = matches!(
        first,
        "A" | "An"
            | "The"
            | "In"
            | "Of"
            | "Afterwards"
            | "Commonly"
            | "Another"
            | "His"
            | "Her"
            | "Their"
            | "Son"
            | "Daughter"
            | "Brother"
            | "Sister"
            | "Father"
            | "Mother"
            | "Wife"
            | "Friend"
            | "Friends"
            | "Servant"
            | "Servants"
            | "Maid"
            | "Nurse"
            | "Widow"
            | "Attendant"
            | "Uncle"
            | "Aunt"
            | "Nephew"
            | "Niece"
            | "Cousin"
            | "One"
            | "Husband"
    );
    if opens {
        format!("{}{}", first.to_lowercase(), &about[first.len()..])
    } else {
        about.to_owned()
    }
}

/// The foot of a page that is one of several: where it is, and the way to the
/// ones beside it.
fn turner(face: &mut Face, m: &Measures, sheet: &mut Sheet, page: usize, pages: usize) {
    let row = m.touch;
    let y = sheet.height - row;
    let text = y + (row - m.small.leading) / 2;
    sheet.rule(m.margin, y, sheet.width - 2 * m.margin, m.light);
    sheet.centred(face, &format!("{} of {pages}", page + 1), text, m.small);
    let half = sheet.width / 2;
    if page > 0 {
        sheet.write(face, "Previous", m.margin, text, m.name);
        sheet.link("list-previous", 0, y, half, row);
    }
    if page + 1 < pages {
        let right = sheet.width - m.margin;
        sheet.ending(face, "Next", right, text, m.name);
        sheet.link("list-next", half, y, half, row);
    }
}

/// One entry of a list.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    pub action: String,
    pub title: String,
    /// Set at the end of the title's line.
    pub figure: String,
    pub under: String,
}

/// A line of things to choose between.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Control {
    /// Several words of which one is chosen: action and word.
    Choice(Vec<(String, String)>, usize),
    /// A number with a way to make it smaller and larger.
    Count {
        label: String,
        value: String,
        less: &'static str,
        more: &'static str,
    },
}

/// A list under its controls.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Roll {
    pub controls: Vec<Control>,
    /// What stands over the list, usually how many there are.
    pub heading: String,
    pub entries: Vec<Entry>,
    /// What is said in place of an empty list.
    pub none: String,
    /// The entry the owner is at.
    pub here: Option<usize>,
}

/// Asks for the page that holds the entry the owner is at.
pub const PAGE_OF_HERE: usize = usize::MAX;

/// Draws a page of the list. Which page it was, of how many, comes back with it.
pub fn roll(
    face: &mut Face,
    m: &Measures,
    room: Room,
    roll: &Roll,
    page: usize,
) -> (Sheet, usize, usize) {
    let mut sheet = Sheet::new(room.width, room.height);
    let (left, right) = (m.margin, room.width - m.margin);
    let across = right - left;
    let mut y = m.mm(6);
    let mut counts = Vec::new();
    for control in &roll.controls {
        match control {
            Control::Choice(words, chosen) => {
                y += choice(face, m, &mut sheet, y, words, *chosen);
            }
            count @ Control::Count { .. } => counts.push(count),
        }
    }
    // Two to a line where the words leave room for it, as larger type may not.
    let half = across / 2 - m.gap;
    let are_beside = counts
        .iter()
        .all(|control| between(face, m, half, control) >= face.width("00", m.name) + m.gap);
    let (each, wide) = if are_beside { (2, half) } else { (1, across) };
    for line in counts.chunks(each) {
        for (x, control) in [left, left + across / 2 + m.gap].into_iter().zip(line) {
            count(face, m, &mut sheet, (x, y, wide), control);
        }
        y += sign(m) + m.mm(8);
    }
    if !roll.heading.is_empty() {
        y += m.mm(6);
        if roll.controls.is_empty() {
            sheet.spaced(face, &roll.heading, left, y, m.kicker);
            y += m.kicker.leading;
        } else {
            y = sheet.double_rule(left, y, across, m) + m.mm(8);
            sheet.spaced(face, &roll.heading, left, y, m.kicker);
            y += m.kicker.leading;
        }
        y += m.mm(4);
    }
    if roll.entries.is_empty() {
        let setting = m.body.cut(Cut::Italic);
        y += m.gap;
        for line in face.lines(&roll.none, setting, across, 4) {
            sheet.write(face, &line, left, y, setting);
            y += setting.leading;
        }
        return (sheet, 0, 1);
    }
    let has_under = roll.entries.iter().any(|entry| !entry.under.is_empty());
    let title = if has_under { m.title } else { m.name };
    let under = if has_under { m.small.leading } else { 0 };
    let row = m.touch.max(title.leading + under + m.mm(22));
    let foot = room.height - m.mm(10);
    let whole = usize::try_from((foot - y) / row).unwrap_or(0).max(1);
    let each = if roll.entries.len() <= whole {
        whole
    } else {
        usize::try_from((room.height - m.touch - m.mm(6) - y) / row)
            .unwrap_or(0)
            .max(1)
    };
    let pages = roll.entries.len().div_ceil(each);
    let page = match (page, roll.here) {
        (PAGE_OF_HERE, Some(here)) => here / each,
        (PAGE_OF_HERE, None) => 0,
        _ => page,
    };
    let page = page.min(pages - 1);
    let shown = &roll.entries[page * each..roll.entries.len().min((page + 1) * each)];
    // A full page is spread to its foot, and a short one is left as it is.
    let row = if pages > 1 {
        row.max((room.height - m.touch - m.mm(6) - y) / i32::try_from(each).unwrap_or(1))
    } else {
        row
    };
    for (number, entry) in shown.iter().enumerate() {
        if number > 0 {
            sheet.rule(left, y, across, m.light);
        }
        if roll.here == Some(page * each + number) {
            sheet.rule(left, y + row - m.heavy, across, m.heavy);
        }
        let text = y + (row - title.leading - under) / 2;
        let figure = m.body;
        let baseline = text + title.leading - figure.leading;
        let from = sheet.ending(face, &entry.figure, right, baseline, figure);
        let line = face.clipped(&entry.title, title, from - left - m.gap);
        sheet.write(face, &line, left, text, title);
        if !entry.under.is_empty() {
            let line = face.clipped(&entry.under, m.small, across);
            sheet.write(face, &line, left, text + title.leading, m.small);
        } else if !entry.figure.is_empty() {
            let end = left + face.width(&line, title) + m.mm(8);
            sheet.leaders(face, end, from - m.mm(8), baseline, figure.light());
        }
        sheet.link(&entry.action, 0, y, room.width, row);
        y += row;
    }
    if pages > 1 {
        turner(face, m, &mut sheet, page, pages);
    }
    (sheet, page, pages)
}

/// Words across the page with the chosen one reversed. They go on to a second
/// line when they have to. Returns the height it took.
fn choice(
    face: &mut Face,
    m: &Measures,
    sheet: &mut Sheet,
    from: i32,
    words: &[(String, String)],
    chosen: usize,
) -> i32 {
    let row = m.touch;
    let pad = m.mm(16);
    let right = sheet.width - m.margin + pad;
    let mut x = m.margin - pad;
    let mut y = from;
    for (number, (action, word)) in words.iter().enumerate() {
        let is_chosen = number == chosen;
        let setting = if is_chosen { m.name } else { m.body };
        let width = face.width(word, setting) + 2 * pad;
        if x + width > right && x > m.margin {
            x = m.margin - pad;
            y += row;
        }
        let text = y + (row - setting.leading) / 2;
        sheet.write(face, word, x + pad, text, setting);
        if is_chosen {
            let tall = setting.leading + m.mm(8);
            sheet.reverse(
                x + pad / 3,
                y + (row - tall) / 2,
                width - 2 * (pad / 3),
                tall,
            );
        }
        sheet.link(action, x, y, width, row);
        x += width;
    }
    y + row - from
}

/// The side of the box round a sign to tap.
fn sign(m: &Measures) -> i32 {
    m.touch.max(m.mm(90))
}

/// What is left for the number between its two signs, in a control `width` wide.
fn between(face: &mut Face, m: &Measures, width: i32, control: &Control) -> i32 {
    let Control::Count { label, .. } = control else {
        return 0;
    };
    (width - face.width(label, m.name) - 2 * sign(m)).min(m.mm(110))
}

fn count(
    face: &mut Face,
    m: &Measures,
    sheet: &mut Sheet,
    (x, y, width): (i32, i32, i32),
    control: &Control,
) {
    let Control::Count {
        label,
        value,
        less,
        more,
    } = control
    else {
        return;
    };
    let side = sign(m);
    let text = y + (side - m.name.leading) / 2;
    sheet.write(face, label, x, text, m.name);
    let end = x + width;
    let middle = between(face, m, width, control);
    let boxes = [
        (end - 2 * side - middle, false, less),
        (end - side, true, more),
    ];
    #[cfg(test)]
    if boxes[0].0 < x + face.width(label, m.name) {
        sheet.faults.push(format!("{label} under its sign"));
    }
    for (x, is_more, action) in boxes {
        let (arm, thick) = (m.mm(30), m.heavy);
        let (across, down) = (x + side / 2, y + side / 2);
        sheet.rule(across - arm / 2, down - thick / 2, arm, thick);
        if is_more {
            sheet.rule(across - thick / 2, down - arm / 2, thick, arm);
        }
        sheet.link(action, x, y, side, side);
    }
    let from = end - side - middle + (middle - face.width(value, m.name)) / 2;
    sheet.write(face, value, from, text, m.name);
}

/// The page of one scene for two, or of one speech.
pub struct PieceBill<'a> {
    pub play: &'a str,
    pub author: &'a str,
    pub names: &'a [String],
    /// How a speech begins. A scene has none.
    pub opening: &'a str,
    pub facts: &'a [String],
    pub abouts: &'a [String],
}

pub fn piece(face: &mut Face, m: &Measures, room: Room, bill: &PieceBill<'_>) -> Sheet {
    let mut sheet = Sheet::new(room.width, room.height);
    let across = room.width - 2 * m.margin;
    let italic = m.body.cut(Cut::Italic);
    let mut y = m.mm(16);
    if !bill.author.is_empty() {
        sheet.spaced_centred(face, bill.author, y, m.kicker);
        y += m.kicker.leading + m.mm(6);
    }
    for line in face.lines(bill.play, m.title.cut(Cut::Italic), across, 2) {
        sheet.centred(face, &line, y, m.title.cut(Cut::Italic));
        y += m.title.leading;
    }
    y = sheet.double_rule(m.margin, y + m.mm(8), across, m);

    // The foot first, and the names in the middle of what is left.
    let foot = i32::try_from(bill.facts.len()).unwrap_or(0) * italic.leading;
    let mut abouts = Vec::new();
    for about in bill.abouts {
        abouts.extend(face.lines(about, m.small, across, 2));
    }
    let below = i32::try_from(abouts.len()).unwrap_or(0) * m.small.leading;
    let end = room.height - foot - below - m.mm(40);
    let mut under = end;
    for about in &abouts {
        sheet.centred(face, about, under, m.small);
        under += m.small.leading;
    }
    sheet.rule(m.margin, end + below + m.gap, across, m.light);
    under = end + below + m.gap + m.mm(10);
    for fact in bill.facts {
        sheet.centred(face, fact, under, italic);
        under += italic.leading;
    }

    let quote = m.title.cut(Cut::Text);
    let opening = if bill.opening.is_empty() {
        Vec::new()
    } else {
        face.lines(
            &format!("{}\u{2026}", bill.opening),
            quote,
            across * 8 / 10,
            3,
        )
    };
    let quoted = i32::try_from(opening.len()).unwrap_or(0) * quote.leading;
    let and = m.title.cut(Cut::Italic);
    let joins = i32::try_from(bill.names.len().saturating_sub(1)).unwrap_or(0);
    let count = i32::try_from(bill.names.len()).unwrap_or(1).max(1);
    let share = (end - y - m.mm(60) - quoted - joins * and.leading) / count;
    let names: Vec<_> = bill
        .names
        .iter()
        .map(|name| display(face, name, across, share, m.mm(220), 3))
        .collect();
    let tall: i32 = names.iter().map(height).sum::<i32>() + joins * and.leading + quoted;
    y += (end - y - tall - m.mm(20)) / 2;
    for (number, lines) in names.iter().enumerate() {
        if number > 0 {
            sheet.centred(face, "and", y, and);
            y += and.leading;
        }
        for (line, setting) in lines {
            sheet.centred(face, line, y, *setting);
            y += setting.leading;
        }
    }
    y += m.mm(20);
    for line in opening {
        sheet.centred(face, &line, y, quote);
        y += quote.leading;
    }
    sheet
}
