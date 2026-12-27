//! The parts of a page that lead somewhere else: an index at its foot, a
//! page out of a catalogue, and the line that turns to the next one.

use super::{first_lines, lines, one_line, Cut, Measures, Setting, Sheet, Type};

/// One line of an index: what is there and how much of it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    pub action: String,
    pub name: String,
    pub note: String,
    /// A few words of what is there, for the pages that have room for them.
    pub such_as: String,
}

impl Entry {
    pub fn new(
        action: impl Into<String>,
        name: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            action: action.into(),
            name: name.into(),
            note: note.into(),
            such_as: String::new(),
        }
    }

    pub fn such_as(mut self, words: impl Into<String>) -> Self {
        self.such_as = words.into();
        self
    }
}

/// One work in a catalogue, with the words it opens with.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Item {
    pub action: String,
    pub title: String,
    pub by: String,
    pub note: String,
    pub opening: String,
}

/// The name of the actions that turn a page of a list.
pub const EARLIER: &str = "list-earlier";
pub const LATER: &str = "list-later";

impl Sheet {
    /// An index in columns, its foot at `foot`. Returns where it starts.
    pub fn index(
        &mut self,
        face: &mut Type,
        entries: &[Entry],
        columns: i32,
        foot: i32,
        measures: &Measures,
    ) -> i32 {
        let count = i32::try_from(entries.len()).unwrap_or(0);
        let rows = (count + columns - 1) / columns.max(1);
        let top = foot - rows * measures.foot_row;
        let width = if columns > 1 {
            measures.column
        } else {
            measures.line
        };
        for (number, entry) in entries.iter().enumerate() {
            let number = i32::try_from(number).unwrap_or(0);
            // Down one column and then the next, as an index is read.
            let (column, row) = (number / rows.max(1), number % rows.max(1));
            let x = measures.margin + column * (measures.column + measures.gutter);
            let y = top + row * measures.foot_row;
            if row > 0 {
                self.rule(x, y, width, measures.light);
            }
            self.entry(face, entry, (x, y), width, measures);
        }
        if columns > 1 && count > rows {
            let x = measures.margin + measures.column + measures.gutter / 2;
            self.rule(
                x,
                top + measures.gap / 2,
                measures.light,
                foot - top - measures.gap,
            );
        }
        self.rule(
            measures.margin,
            top - measures.heavy,
            measures.line,
            measures.heavy,
        );
        top - measures.heavy
    }

    fn entry(
        &mut self,
        face: &mut Type,
        entry: &Entry,
        (x, y): (i32, i32),
        width: i32,
        measures: &Measures,
    ) {
        let (name, note) = (measures.entry, measures.entry_note);
        let middle = |setting: Setting| y + (measures.foot_row - setting.leading) / 2;
        let noted = face.width(&entry.note, note);
        let said = face.width(&entry.name, name);
        // The name is what is being looked for. The count goes first when
        // there is not room for both.
        let both = said + noted + measures.gap <= width;
        let shown = if said <= width {
            entry.name.clone()
        } else {
            one_line(face, &entry.name, width, name)
        };
        self.write(face, &shown, x, middle(name), name);
        if both && !entry.note.is_empty() {
            self.write(face, &entry.note, x + width - noted, middle(note), note);
        }
        let reach = measures.gutter / 2;
        self.place(
            entry.action.clone(),
            x - reach,
            y,
            width + 2 * reach,
            measures.foot_row,
        );
    }

    /// A contents page in columns between `top` and `foot`: what each part is
    /// called, how much is in it, and a few of the things that are.
    pub fn guide(
        &mut self,
        face: &mut Type,
        entries: &[Entry],
        columns: i32,
        (top, foot): (i32, i32),
        measures: &Measures,
    ) {
        let count = i32::try_from(entries.len()).unwrap_or(0);
        let rows = ((count + columns - 1) / columns.max(1)).max(1);
        let height = (foot - top) / rows;
        let width = if columns > 1 {
            measures.column
        } else {
            measures.line
        };
        let small = measures.entry_note;
        for (number, entry) in entries.iter().enumerate() {
            let number = i32::try_from(number).unwrap_or(0);
            let (column, row) = (number / rows, number % rows);
            let x = measures.margin + column * (measures.column + measures.gutter);
            let y = top + row * height;
            if row > 0 {
                self.rule(x, y, width, measures.light);
            }
            let room = height - measures.entry.leading - measures.mm(16);
            let most = usize::try_from(room / small.leading.max(1))
                .unwrap_or(0)
                .min(3);
            let set = lines(face, &entry.such_as, width, small);
            let set = first_lines(face, set, most, width, small);
            let set = if most == 0 { Vec::new() } else { set };
            let tall = i32::try_from(set.len()).unwrap_or(0) * small.leading;
            // The names stand at one height all the way across, whether two
            // lines or three come under them.
            let full = i32::try_from(most).unwrap_or(0) * small.leading;
            let used = measures.entry.leading + measures.mm(3) + tall.max(full);
            let mut at = y + (height - used).max(0) / 2;
            let noted = face.width(&entry.note, small);
            let name = one_line(face, &entry.name, width, measures.entry);
            self.write(face, &name, x, at, measures.entry);
            if face.width(&name, measures.entry) + noted + measures.gap <= width {
                let level = Setting {
                    leading: measures.entry.leading,
                    ..small
                };
                self.write(face, &entry.note, x + width - noted, at, level);
            }
            at += measures.entry.leading + measures.mm(3);
            for line in &set {
                self.write(face, &line.text, x, at, small);
                at += small.leading;
            }
            let reach = measures.gutter / 2;
            self.place(
                entry.action.clone(),
                x - reach,
                y,
                width + 2 * reach,
                height,
            );
        }
        if columns > 1 {
            let x = measures.margin + measures.column + measures.gutter / 2;
            let inset = measures.gap / 2;
            self.rule(x, top + inset, measures.light, foot - top - 2 * inset);
        }
    }

    /// The foot of a page that is one of several. Returns where it starts.
    pub fn pager(
        &mut self,
        face: &mut Type,
        (page, pages): (usize, usize),
        measures: &Measures,
    ) -> i32 {
        let foot = self.height - measures.mm(4);
        if pages < 2 {
            return foot;
        }
        let height = measures.foot_row;
        let top = foot - height;
        self.rule(measures.margin, top, measures.line, measures.light);
        let setting = Setting {
            leading: height,
            ..measures.small
        };
        let words = format!("{} of {pages}", page + 1);
        self.centred(face, &words, top, setting);
        let strong = Setting {
            cut: Cut::Heading,
            ..setting
        };
        let third = self.width / 3;
        if page > 0 {
            self.write(face, "Earlier", measures.margin, top, strong);
            self.place(EARLIER, 0, top, third, height);
        }
        if page + 1 < pages {
            let across = face.width("Later", strong);
            let x = measures.margin + measures.line - across;
            self.write(face, "Later", x, top, strong);
            self.place(LATER, 2 * third, top, third, height);
        }
        top
    }

    /// Works one under another between `top` and `foot`, each with its title,
    /// who wrote it and how it opens. The room is shared out evenly between
    /// as many as `measures` says a page holds.
    pub fn catalogue(
        &mut self,
        face: &mut Type,
        items: &[Item],
        (top, foot): (i32, i32),
        holds: usize,
        measures: &Measures,
    ) {
        let height = (foot - top) / i32::try_from(holds.max(1)).unwrap_or(1);
        for (number, item) in items.iter().take(holds).enumerate() {
            let y = top + i32::try_from(number).unwrap_or(0) * height;
            if number > 0 {
                self.rule(measures.margin, y, measures.line, measures.light);
            }
            self.item(face, item, y, height, measures);
        }
    }

    fn item(&mut self, face: &mut Type, item: &Item, y: i32, height: i32, measures: &Measures) {
        let shape = ItemShape::of(measures);
        let small = measures.small;
        let rows = if item.opening.is_empty() {
            0
        } else {
            (height - shape.bare()) / small.leading
        };
        let used = shape.bare() + rows * small.leading;
        let mut at = y + (height - used) / 2 + shape.above;
        let noted = face.width(&item.note, small);
        let room = measures.line - noted - measures.gutter;
        let mut title = shape.title;
        if face.width(&item.title, title) > room {
            title = shape.smaller;
        }
        let words = one_line(face, &item.title, room, title);
        let line = Setting {
            leading: shape.title.leading,
            ..title
        };
        self.write(face, &words, measures.margin, at, line);
        let x = measures.margin + measures.line - noted;
        let level = Setting {
            leading: shape.title.leading,
            ..small
        };
        self.write(face, &item.note, x, at, level);
        at += shape.title.leading;
        let by = one_line(face, &item.by, measures.line, measures.kicker);
        self.write(face, &by, measures.margin, at, measures.kicker);
        at += measures.kicker.leading + shape.under;
        if rows > 0 {
            let foot = at + rows * small.leading;
            self.prose_plain(face, &item.opening, (at, foot), small, measures);
        }
        self.place(item.action.clone(), 0, y, self.width, height);
    }
}

/// The measures of one work in a catalogue.
struct ItemShape {
    title: Setting,
    smaller: Setting,
    above: i32,
    under: i32,
    by: i32,
}

impl ItemShape {
    fn of(measures: &Measures) -> Self {
        Self {
            title: measures.heading(38),
            smaller: measures.heading(31),
            above: measures.mm(12),
            under: measures.mm(4),
            by: measures.kicker.leading,
        }
    }

    /// How tall it is without the words it opens with.
    fn bare(&self) -> i32 {
        2 * self.above + self.title.leading + self.by + self.under
    }
}

/// How many works fit between two heights, with two lines of each opening
/// or with none.
pub fn holds(room: i32, openings: bool, measures: &Measures) -> usize {
    let lines = if openings { 2 } else { 0 };
    let height = ItemShape::of(measures).bare() + lines * measures.small.leading;
    usize::try_from(room / height.max(1)).unwrap_or(1).max(1)
}
