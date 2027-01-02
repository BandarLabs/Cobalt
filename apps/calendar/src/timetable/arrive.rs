//! What is done with a week that has come in, from a file or a calendar.

use super::table::{Table, Tables, Turn, MOST_ENTRIES, MOST_TABLES};
use super::{csv::Found, name, table};
use crate::sent::Notice;
use crate::state::Tab;
use crate::words::count;
use crate::{CalendarApp, Sheet};
use kobo_ics::Day;
use kobo_sdk::prelude::*;
use kobo_sdk::BannerLevel;

pub fn too_many() -> String {
    format!("The reader keeps up to {MOST_TABLES} timetables. Remove one first.")
}

/// Puts new entries in a timetable that was here already.
///
/// Its name, its settings and which of two weeks is called A stay as the owner
/// has them. Entries made from dates know their own weeks, so theirs are
/// renamed to fit.
fn replace(known: &mut Table, mut new: Table, is_dated: bool) {
    if let (Some(anchor), true) = (new.rota, is_dated) {
        if known.turn(anchor, 0) == Turn::B {
            for entry in &mut new.entries {
                entry.turn = entry.turn.other();
            }
        }
    }
    known.rota = new.rota.and(known.rota).or(new.rota);
    known.entries = new.entries;
    known.sort();
}

/// Adds a timetable, or brings the one it is a newer copy of up to date.
fn put(
    tables: &mut Tables,
    new: Table,
    is_dated: bool,
    is_same: impl Fn(&Table) -> bool,
) -> Option<u32> {
    let known = tables.tables.iter_mut().find(|table| is_same(table));
    let id = match known {
        Some(known) => {
            replace(known, new, is_dated);
            known.id
        }
        None => tables.add(new)?,
    };
    tables.current = id;
    Some(id)
}

impl CalendarApp {
    /// Takes the entries of a sent file. Returns whether the file has to be
    /// kept until the timetables are written.
    pub fn take_table(
        &mut self,
        context: &mut Context,
        title: &str,
        found: Found,
        today: Day,
    ) -> bool {
        let takes_turns = found.entries.iter().any(|entry| entry.turn != Turn::Every);
        let more = found.problems.len().saturating_sub(2);
        let mut remarks: Vec<String> = found.problems.into_iter().take(2).collect();
        if more > 0 {
            remarks.push(format!(
                "{} left out too.",
                count(more, "more line was", "more lines were")
            ));
        }
        let table = Table {
            name: table::title(title),
            entries: found.entries,
            rota: takes_turns.then_some(today),
            ..Table::default()
        };
        // The same file sent again is the same timetable, brought up to date.
        let name = table.name.to_lowercase();
        self.import(context, table, false, remarks, |known| {
            known.name.to_lowercase() == name
        })
    }

    /// Keeps a timetable that has come in and shows it. Returns whether there
    /// is a writing of it to wait for.
    pub fn import(
        &mut self,
        context: &mut Context,
        mut table: Table,
        is_dated: bool,
        mut remarks: Vec<String>,
        is_same: impl Fn(&Table) -> bool,
    ) -> bool {
        if table.entries.len() > MOST_ENTRIES {
            remarks.push(format!(
                "Only the first {MOST_ENTRIES} entries of the week are kept."
            ));
        }
        table.sort();
        let said = format!(
            "{}: {}.",
            name(&table),
            count(table.entries.len(), "entry", "entries")
        );
        let tables = &mut self.timetable.tables;
        let known = tables.tables.iter().find(|table| is_same(table));
        let was_settled = known.is_some_and(|table| table.rota.is_some());
        if table.rota.is_some() && !was_settled {
            remarks.push(if is_dated {
                "Two weeks take turns in it. The first is called week A here.".to_owned()
            } else {
                "This week is taken as week A. Change that here if it is week B.".to_owned()
            });
        }
        let Some(id) = put(tables, table, is_dated, is_same) else {
            self.tell_trouble(too_many());
            return false;
        };
        self.save_tables(context);

        // A timetable that needs no explaining is shown at once, unless
        // another file has already given something to say.
        let is_warned = |notice: &Notice| notice.level != BannerLevel::Info;
        let was_warned = self.notice.as_ref().is_some_and(is_warned);
        if remarks.is_empty() && !was_warned {
            self.notice = None;
            self.go(Tab::Timetable);
        } else {
            remarks.insert(0, said);
            self.notify(BannerLevel::Attention, &remarks.join(" "));
            if was_warned {
                self.go(Tab::Calendars);
            } else {
                self.go(Tab::Timetable);
                self.sheet = Sheet::Table(id);
            }
        }
        self.save_place(context);
        true
    }
}
