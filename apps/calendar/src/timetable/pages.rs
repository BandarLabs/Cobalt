//! The timetable's screens, from what the app knows.

use super::grid::{self, Week};
use super::table::{Entry, Table, Turn, MOST_TABLES};
use super::{name, Asked};
use crate::fit::Piece;
use crate::screens::{number, room, with_strips, PAGE_NEXT, PAGE_PREVIOUS};
use crate::words::{self, clock, count, drawable};
use crate::{CalendarApp, Sheet};
use kobo_ics::{Day, Moment};
use kobo_sdk::prelude::*;
use kobo_sdk::{Glyph, Position, RowLead};

pub fn table_name(id: u32) -> String {
    format!("table-{id}")
}

pub fn entry_name(at: usize) -> String {
    format!("entry-{at}")
}

pub fn weekday_name(day: u8) -> String {
    format!("on-{day}")
}

pub const fn turn_name(turn: Turn) -> &'static str {
    match turn {
        Turn::Every => "every-week",
        Turn::A => "week-a",
        Turn::B => "week-b",
    }
}

/// "Maya, week A", or only the name if every week is alike.
pub fn with_week(name: &str, turn: Turn) -> String {
    match turn {
        Turn::Every => name.to_owned(),
        Turn::A => format!("{name}, week A"),
        Turn::B => format!("{name}, week B"),
    }
}

/// The title of a day in fewer and fewer words. With several timetables it
/// says whose day it is while there is room for that.
fn day_titles(dates: &[String], turn: Turn, whose: Option<String>) -> Vec<String> {
    let mut titles: Vec<String> = Vec::new();
    if let Some(whose) = whose {
        titles.extend(
            dates[..3]
                .iter()
                .map(|date| with_week(&format!("{whose}, {date}"), turn)),
        );
    }
    titles.extend(dates.iter().map(|date| with_week(date, turn)));
    titles.push(dates[2].clone());
    titles
}

impl CalendarApp {
    pub fn timetable_page(&mut self, context: &mut Context, now: Moment) -> Screen {
        self.pages = 1;
        let Some(table) = self.timetable.tables.shown().cloned() else {
            self.sheet = Sheet::List;
            return self.add_table_sheet(context, false);
        };
        if self.sheet == Sheet::Table(table.id) {
            return self.table_sheet(context, &table, now.day);
        }
        self.sheet = Sheet::List;
        if let Some(entry) = self.timetable.open_entry().cloned() {
            return self.entry_page(context, &entry, table.rota.is_some());
        }
        self.timetable.spot.entry = None;
        if self.timetable.spot.day.is_some() {
            self.lesson_page(context, &table, now)
        } else {
            self.whole_week(context, &table, now)
        }
    }

    fn time(&self, minute: u16) -> String {
        clock(minute, self.settings.twelve)
    }

    // ---- The week ----

    fn whole_week(&mut self, context: &mut Context, table: &Table, now: Moment) -> Screen {
        let start = self.lesson_week(now.day);
        let first = self.settings.first_weekday();
        let turn = table.turn(start, first);
        let mut screen = self
            .frame("timetable-week", with_week(&name(table), turn))
            .top_bar_glyph("this-table", "About this timetable", Glyph::Settings);
        // The weeks of all the timetables are turned through like pages.
        let (at, all) = self.timetable.leaf();
        let is_numbered = self.timetable.tables.tables.len() > 1;
        if turn != Turn::Every {
            screen = screen.top_bar_action("other", turn.other().label());
        }
        if all > 1 {
            screen = screen.page_turns(PAGE_PREVIOUS, PAGE_NEXT);
        }
        let numbered = |screen: ScreenBuilder| {
            if is_numbered {
                screen.page_position(number(at + 1), number(all))
            } else {
                screen
            }
        };
        if table.entries.is_empty() {
            return numbered(screen)
                .splash(
                    None,
                    "Nothing in this week yet",
                    "Add to it a day at a time.",
                )
                .primary_button("add-entry", format!("Add to {}", words::weekday(now.day)))
                .build();
        }
        let days = table.columns(start);
        let present = self.timetable_present(now);
        let week = Week {
            table,
            days: &days,
            today: now.day,
            present: &present,
            first,
            twelve: self.settings.twelve,
        };
        let metrics = context.metrics();
        let draw = |foot: &str| {
            let foot = |screen: ScreenBuilder| screen.text(foot);
            let room = room(context, &screen, &foot, is_numbered);
            kobo_ui::with_text_scale(metrics.text_scale, || grid::draw(&week, room, metrics))
        };
        let mut foot = self.now_and_next(table, now);
        let mut drawing = draw(&foot);
        if let Some(day) = drawing.crowded {
            foot = format!(
                "{} has more at the same time than fits here. Tap it to see all of it.",
                words::weekday(day)
            );
            drawing = draw(&foot);
        }
        let strips = self.put(context, drawing.strips);
        with_strips(numbered(screen), &strips, &|screen| {
            screen.text(foot.as_str())
        })
    }

    /// What is on now and what comes next, in words.
    fn now_and_next(&self, table: &Table, now: Moment) -> String {
        let present = table.present(now, self.settings.first_weekday());
        let mut said: Vec<String> = present
            .now
            .iter()
            .filter_map(|(at, _)| table.entries.get(*at))
            .map(|entry| {
                let until = format!(
                    "Now {} until {}",
                    drawable(&entry.title),
                    self.time(entry.end)
                );
                with_place(until, entry)
            })
            .collect();
        let next = present
            .next
            .and_then(|(at, day)| Some((table.entries.get(at)?, day)));
        if let Some((entry, day)) = next {
            let title = drawable(&entry.title);
            let start = self.time(entry.start);
            said.push(match now.day.days_until(day) {
                0 => with_place(format!("Next {title} at {start}"), entry),
                1 => format!("Next {title} tomorrow at {start}."),
                ahead if ahead < 7 => {
                    format!("Next {title} on {} at {start}.", words::weekday(day))
                }
                _ => format!("Next {title} on {} at {start}.", words::date(day, now.day)),
            });
        }
        said.join(" ")
    }

    // ---- A day ----

    fn lesson_page(&mut self, context: &Context, table: &Table, now: Moment) -> Screen {
        let day = self.lesson_day(now.day);
        let first = self.settings.first_weekday();
        let present = table.present(now, first);
        let mut rows: Vec<(String, String, String, RowLead)> = table
            .on(day, first)
            .into_iter()
            .enumerate()
            .map(|(place, (at, entry))| {
                let mark = if present.now.contains(&(at, day)) {
                    "Now, "
                } else if present.next == Some((at, day)) {
                    "Next, "
                } else {
                    ""
                };
                let mut summary = format!("{mark}{}", self.times_of(entry));
                if !entry.place.is_empty() {
                    summary = format!("{summary}, {}", drawable(&entry.place));
                }
                if table.rota.is_some() && entry.turn != Turn::Every {
                    summary = with_week(&summary, entry.turn);
                }
                (
                    entry_name(at),
                    context.one_line_row(&drawable(&entry.title), true),
                    context.clamped_row(&summary, 2, true),
                    RowLead::Number(number(place + 1)),
                )
            })
            .collect();
        rows.push((
            "add-entry".to_owned(),
            format!("Add to {}", words::weekday(day)),
            String::new(),
            RowLead::Icon(Glyph::Plus),
        ));
        let owner = (self.timetable.tables.tables.len() > 1).then(|| name(table));
        let titles = day_titles(&words::dates(day, now.day), table.turn(day, first), owner);
        let base = |app: &Self| {
            app.turning(context, "timetable-day", &titles, "day")
                .owns_back(true)
        };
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
            screen = screen.page_position(number(self.place.page + 1), number(self.pages));
        }
        screen
            .rows(shown.into_iter().map(|row| rows[row].clone()))
            .build()
    }

    fn times_of(&self, entry: &Entry) -> String {
        let night = if entry.end > super::times::DAY {
            " the next day"
        } else {
            ""
        };
        format!(
            "{} to {}{night}",
            self.time(entry.start),
            self.time(entry.end)
        )
    }

    fn entry_page(&mut self, context: &Context, entry: &Entry, rota: bool) -> Screen {
        let base = self
            .frame("timetable-entry", drawable(&entry.title))
            .owns_back(true);
        let when = self.times_of(entry);
        let mut pieces: Vec<Piece> = vec![
            Box::new(|screen: ScreenBuilder| {
                screen
                    .field("what", drawable(&entry.title), "")
                    .field_label("What")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen
                    .field("where", drawable(&entry.place), "No place")
                    .field_label("Where")
                    .field_clear("no-place")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen.field("when", when.clone(), "").field_label("When")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen.grid_with_selection(
                    7,
                    false,
                    (0..7).map(|day| {
                        (
                            weekday_name(day),
                            words::short(words::day_name(day)),
                            day == entry.day,
                        )
                    }),
                )
            }),
        ];
        if rota {
            pieces.push(Box::new(|screen: ScreenBuilder| {
                let selected = Turn::ALL.iter().position(|turn| *turn == entry.turn);
                screen.segmented(
                    selected.unwrap_or(0),
                    Turn::ALL.map(|turn| (turn_name(turn), turn.label())),
                )
            }));
        }
        pieces.push(Box::new(|screen: ScreenBuilder| {
            screen.button("remove", "Remove")
        }));
        let screen = self.in_pieces(context, &base, &pieces);
        if !self.timetable.removing {
            return screen.build();
        }
        screen
            .confirm_loss(
                format!("Remove {}?", drawable(&entry.title)),
                format!("It leaves {}, {when}.", words::day_name(entry.day)),
                ("remove-now", "Remove"),
                ("keep", "Keep"),
            )
            .build()
    }

    // ---- Typing ----

    pub fn typing(&self, today: Day) -> Screen {
        let line = if self.timetable.has_rota() {
            "Such as 8:50-9:40 Maths, Room 12. End with week A or week B if it is not in both."
        } else {
            "Such as 8:50-9:40 Maths, Room 12."
        };
        let (title, prompt, hint) = match self.timetable.asked {
            Asked::NewEntry => (
                format!("Add to {}", words::weekday(self.lesson_day(today))),
                "The times, what it is, and where",
                line,
            ),
            Asked::What => ("What".to_owned(), "What it is", ""),
            Asked::Where => ("Where".to_owned(), "The room or place", ""),
            Asked::When => (
                "When".to_owned(),
                "The start and the end",
                "Such as 8:50-9:40.",
            ),
            Asked::NewTable => (
                "New timetable".to_owned(),
                "Whose week it is, or what for",
                "",
            ),
            Asked::TableName(_) => ("Name".to_owned(), "The name of this timetable", ""),
        };
        ScreenBuilder::new("timetable-typing")
            .top_bar(title)
            .owns_back(true)
            .text_entry_with_hint(
                &self.timetable.keyboard,
                prompt,
                self.timetable.refusal.unwrap_or(hint),
                "Save",
            )
            .build()
    }

    // ---- A timetable's own page, and the page for a new one ----

    pub fn add_table_sheet(&mut self, context: &Context, owns_back: bool) -> Screen {
        let base = self.noticed(
            self.frame("timetable-add", "Add a timetable")
                .owns_back(owns_back),
        );
        let is_full = self.timetable.tables.tables.len() >= MOST_TABLES;
        let pieces: Vec<Piece> = vec![
            Box::new(move |screen: ScreenBuilder| {
                if is_full {
                    screen.text(format!(
                        "The reader has all {MOST_TABLES} timetables it keeps. A file with the name of one of them brings it up to date."
                    ))
                } else {
                    screen
                        .text("Type a school or work week here, a line for each entry.")
                        .primary_button("type-one", "Type a week")
                }
            }),
            Box::new(|screen: ScreenBuilder| {
                screen
                    .text("Or send it from the computer. The timetable gets the name of the file.")
                    .command("kobo send FILE --to calendar")
                    .button("look", "Check for a sent file")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen.text("A spreadsheet is saved as CSV first. It can be the timetable itself, with the days along the top and the times down the side.")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen
                    .text("Or it can be a list, with these names on its first line. The week is A, B or empty.")
                    .secondary("day,start,end,title,place,week")
                    .secondary("Mon,08:50,09:40,Maths,Room 12,A")
            }),
            Box::new(|screen: ScreenBuilder| {
                screen
                    .text("A plain text file has each day on a line and its entries under it.")
                    .secondary("Monday")
                    .secondary("8:50-9:40 Maths, Room 12")
            }),
        ];
        self.in_pieces(context, &base, &pieces).build()
    }

    pub fn table_sheet(&mut self, context: &Context, table: &Table, today: Day) -> Screen {
        let title = name(table);
        let base = self.noticed(self.frame("timetable-one", title.clone()).owns_back(true));
        let shown = self.timetable.tables.shown().map(|shown| shown.id);
        let turn = table.turn(today, self.settings.first_weekday());
        let mut pieces: Vec<Piece> = Vec::new();
        if shown != Some(table.id) {
            pieces.push(Box::new(|screen: ScreenBuilder| {
                screen.primary_button("show", "Show this one")
            }));
        }
        pieces.push(Box::new(|screen: ScreenBuilder| {
            screen
                .field("name", drawable(&table.name), "No name")
                .field_label("Name")
        }));
        pieces.push(Box::new(|screen: ScreenBuilder| {
            screen.toggle(
                "with-day",
                "Show on the page of a day",
                "Under the events of that day",
                !table.apart,
            )
        }));
        pieces.push(Box::new(move |screen: ScreenBuilder| {
            let screen = screen.toggle(
                "rota",
                "Two weeks",
                "Week A and week B take turns",
                turn != Turn::Every,
            );
            if turn == Turn::Every {
                return screen;
            }
            screen.text("This week is").segmented(
                usize::from(turn == Turn::B),
                [("this-a", "Week A"), ("this-b", "Week B")],
            )
        }));
        pieces.push(Box::new(|screen: ScreenBuilder| {
            screen.button("remove", "Remove")
        }));
        let screen = self.in_pieces(context, &base, &pieces);
        if !self.timetable.removing {
            return screen.build();
        }
        screen
            .confirm_loss(
                format!("Remove {title}?"),
                format!(
                    "{} will be gone from this reader.",
                    count(table.entries.len(), "entry", "entries")
                ),
                ("remove-now", "Remove"),
                ("keep", "Keep"),
            )
            .build()
    }
}

/// Ends a sentence about an entry with its place, if it has one.
fn with_place(said: String, entry: &Entry) -> String {
    if entry.place.is_empty() {
        said + "."
    } else {
        format!("{said}, {}.", drawable(&entry.place))
    }
}
