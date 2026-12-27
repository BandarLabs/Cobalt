//! The screens for the person who sets the board up.

use crate::board;
use crate::notes::{self, Note};
use crate::pages::{self, piece, Piece};
use crate::settings::{self, WhiteLetters};
use crate::time::{self, ClockFace, ClocksChange, Parts};
use crate::{DayBoard, Reading, View};
use kobo_ics::{Day, Moment};
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, Glyph};

/// The days of notes the settings list.
const LISTED_DAYS: i64 = 7;
const STEP: u16 = 30;
const SEND: &str = "kobo send FILE --to dayboard";

const CLOCKS: [(&str, &str, ClockFace); 3] = [
    ("clock-off", "Off", ClockFace::Off),
    ("clock-12", "12 hour", ClockFace::Twelve),
    ("clock-24", "24 hour", ClockFace::TwentyFour),
];

const WHITES: [(&str, &str, WhiteLetters); 3] = [
    ("white-never", "Never", WhiteLetters::Never),
    ("white-night", "At night", WhiteLetters::AtNight),
    ("white-always", "Always", WhiteLetters::Always),
];

const CHANGES: [&str; 5] = ["change-0", "change-1", "change-2", "change-3", "change-4"];

impl DayBoard {
    /// The settings screen now open.
    pub(crate) fn setup(&mut self, context: &Context) -> Screen {
        if self.entry.is_open() {
            return ScreenBuilder::new("typing")
                .top_bar("Calendar link")
                .owns_back(true)
                .text_entry_with_hint(
                    &self.entry,
                    "The calendar's private link",
                    self.link_error.unwrap_or(
                        "It usually ends in .ics, and begins with https:// or webcal://.",
                    ),
                    "Use this link",
                )
                .build();
        }
        let (title, pieces) = match self.view {
            View::Board | View::Home => ("Day Board", self.home()),
            View::Notes => ("Notes", self.coming()),
            View::Sending => ("Send notes", sending()),
            View::Link => ("Calendar link", self.link()),
            View::Looks => ("How the board looks", self.looks()),
            View::Parts => ("Times of day", self.parts()),
            View::Change => ("When the clocks change", self.change()),
        };
        let mut base = ScreenBuilder::new(title).top_bar(title).owns_back(true);
        if self.view == View::Home {
            base = base.bottom_action("show-board", "Show the board");
        }
        let (screen, page, _) =
            pages::paged(context, self.orientation(), &base, &pieces, self.page);
        self.page = page;
        screen
    }

    /// What needs seeing to before the board can be left alone.
    fn warnings(&self) -> Vec<Piece> {
        let mut pieces = Vec::new();
        if let Some(reason) = self.awake_refused {
            pieces.push(banner(match reason {
                DenyReason::WithheldForBattery => {
                    "The battery is low, so the reader will go to sleep. Put it on its charger."
                }
                _ => {
                    "The reader will go to sleep while the board shows. Close Day Board, open it \
                     again and turn auto-sleep off when it asks."
                }
            }));
        }
        if let Some(trouble) = &self.trouble {
            let trouble = trouble.clone();
            pieces.push(piece(move |screen| {
                screen
                    .banner(BannerLevel::Attention, trouble.clone())
                    .banner_action("trouble-seen", "Close")
            }));
        }
        pieces
    }

    fn home(&self) -> Vec<Piece> {
        let mut pieces = self.warnings();
        let now = self.now().map_or_else(
            || "The reader does not know the time.".to_owned(),
            |now| {
                format!(
                    "{} {}, {}",
                    time::weekday(now.day),
                    board::date(now.day, self.settings.month_first),
                    time::exact_time(now.minute, self.settings.clock)
                )
            },
        );
        pieces.push(piece(move |screen| {
            screen
                .section("The reader's clock")
                .text(now.clone())
                .secondary(
                    "If it is wrong, choose your city under Time zone in Cobalt Settings, then \
                     open Day Board again.",
                )
        }));
        let coming = self.this_week().len();
        let row = |action, title, now: String, glyph| Piece::Row {
            action,
            title,
            now,
            glyph,
        };
        pieces.push(row(
            "open-notes",
            "Notes",
            match coming {
                0 => "None in the next 7 days".to_owned(),
                count => format!("{count} in the next 7 days"),
            },
            Glyph::Note,
        ));
        pieces.push(row(
            "open-link",
            "Calendar link",
            match (&self.settings.link, &self.reading) {
                (None, _) => "Not set".to_owned(),
                (Some(link), Reading::Failed(_)) => {
                    format!("{}, could not be read", settings::host(link))
                }
                (Some(link), _) => settings::host(link).to_owned(),
            },
            Glyph::Globe,
        ));
        pieces.push(row(
            "open-looks",
            "How the board looks",
            format!(
                "{}, {}",
                match self.settings.clock {
                    ClockFace::Off => "No clock",
                    ClockFace::Twelve => "12 hour clock",
                    ClockFace::TwentyFour => "24 hour clock",
                },
                if self.settings.sideways {
                    "sideways"
                } else {
                    "upright"
                }
            ),
            Glyph::Reader,
        ));
        let at = |minute| time::exact_time(minute, self.settings.clock);
        let parts = self.settings.parts;
        pieces.push(row(
            "open-parts",
            "Times of day",
            format!(
                "Morning {}, evening {}, night {}",
                at(parts.morning),
                at(parts.evening),
                at(parts.night)
            ),
            Glyph::Light,
        ));
        pieces.push(row(
            "open-change",
            "When the clocks change",
            self.settings.change.name().to_owned(),
            Glyph::Clock,
        ));
        pieces
    }

    /// The notes of the coming days, in order, each on the day it begins.
    fn this_week(&self) -> Vec<Note> {
        let Some(now) = self.now() else {
            return Vec::new();
        };
        let last = now.day.add(LISTED_DAYS - 1);
        let mut notes: Vec<Note> = self
            .notes()
            .into_iter()
            .filter(|note| note.start.day <= last && note.end.unwrap_or(note.start).day >= now.day)
            .collect();
        notes.sort_by_key(|note| (note.start.day.max(now.day), !note.all_day, note.start));
        notes.dedup();
        notes
    }

    fn coming(&self) -> Vec<Piece> {
        let mut pieces: Vec<Piece> = self
            .unread
            .iter()
            .take(3)
            .map(|unread| {
                banner(&format!(
                    "Line {} of the sent list {}, so it is not shown.",
                    unread.line, unread.why
                ))
            })
            .collect();
        let today = self.now().map(|now| now.day);
        let mut under: Option<Day> = None;
        for note in self.this_week() {
            let day = today.map_or(note.start.day, |today| note.start.day.max(today));
            let line = format!(
                "{}{}",
                times(&note, self.settings.clock),
                kobo_sdk::drawable(&note.title)
            );
            let title = (under != Some(day)).then(|| {
                if today == Some(day) {
                    "Today".to_owned()
                } else {
                    format!("{} {} {}", time::weekday(day), day.day, time::month(day))
                }
            });
            under = Some(day);
            pieces.push(piece(move |screen| match &title {
                Some(title) => screen.section(title.clone()).text(line.clone()),
                None => screen.text(line.clone()),
            }));
        }
        if under.is_none() {
            pieces.push(piece(|screen| {
                screen.text("Nothing is noted for the next 7 days.")
            }));
        }
        pieces.push(Piece::Row {
            action: "open-sending",
            title: "Send notes from a computer",
            now: "A list or a calendar file".to_owned(),
            glyph: Glyph::Note,
        });
        if self.file.is_some() || !self.list.is_empty() {
            let asking = self.asking;
            pieces.push(piece(move |screen| {
                let screen = screen.button("ask-remove-sent", "Remove the sent notes");
                if asking {
                    screen.confirm_loss(
                        "Remove the sent notes?",
                        "They are deleted from this reader. The files on the computer stay.",
                        ("remove-sent", "Remove"),
                        ("keep", "Keep"),
                    )
                } else {
                    screen
                }
            }));
        }
        pieces
    }

    fn link(&self) -> Vec<Piece> {
        let Some(link) = &self.settings.link else {
            return vec![
                piece(|screen| {
                    screen.text(
                        "Day Board can show a calendar the family shares. In the calendar's own \
                         settings, look for its private link, which usually ends in .ics.",
                    )
                }),
                piece(|screen| screen.primary_button("type-link", "Type the link")),
                piece(|screen| {
                    screen
                        .section("Or send it from a computer")
                        .text("Put the link alone in a text file, then send that file:")
                        .command(SEND)
                }),
            ];
        };
        let host = settings::host(link).to_owned();
        let read = match &self.reading {
            Reading::Read(at) => self.said(*at),
            _ if self.fetch.is_some() => "Reading it now".to_owned(),
            _ => "Not since Day Board was opened".to_owned(),
        };
        let mut pieces = Vec::new();
        if let Reading::Failed(why) = &self.reading {
            let why = format!("{why} The board goes on with the notes it has.");
            pieces.push(piece(move |screen| {
                screen
                    .banner(BannerLevel::Attention, why.clone())
                    .banner_action("read-link", "Try again")
            }));
        }
        let asking = self.asking;
        pieces.push(piece(move |screen| {
            screen.facts([("Calendar", host.clone()), ("Last read", read.clone())])
        }));
        pieces.push(piece(|screen| {
            screen.secondary(
                "It is read every half hour while the board shows. Without the network, the \
                 board uses the next 90 days it has kept.",
            )
        }));
        pieces.push(piece(move |screen| {
            let screen = screen.buttons([
                ("type-link", "Change the link"),
                ("ask-remove-link", "Remove the link"),
            ]);
            if asking {
                screen.confirm_loss(
                    "Remove the link?",
                    "The calendar's notes leave the board. The calendar itself does not change.",
                    ("remove-link", "Remove"),
                    ("keep", "Keep"),
                )
            } else {
                screen
            }
        }));
        pieces
    }

    fn said(&self, at: Moment) -> String {
        let clock = time::exact_time(at.minute, self.settings.clock);
        if self.now().is_some_and(|now| now.day == at.day) {
            format!("Today at {clock}")
        } else {
            format!("{} at {clock}", time::weekday(at.day))
        }
    }

    fn looks(&self) -> Vec<Piece> {
        let settings = &self.settings;
        let clock = CLOCKS
            .iter()
            .position(|(_, _, clock)| *clock == settings.clock)
            .unwrap_or(0);
        let white = WHITES
            .iter()
            .position(|(_, _, white)| *white == settings.white)
            .unwrap_or(0);
        let switch = |name: &'static str, label: &'static str, summary: &'static str, on: bool| {
            piece(move |screen| screen.toggle(name, label, summary, on))
        };
        vec![
            piece(move |screen| {
                screen
                    .section("Clock")
                    .segmented(clock, CLOCKS.map(|(name, label, _)| (name, label)))
            }),
            piece(move |screen| {
                screen
                    .section("White letters on black")
                    .segmented(white, WHITES.map(|(name, label, _)| (name, label)))
            }),
            switch(
                "sideways",
                "Sideways",
                "Larger letters, and room for two notes instead of three",
                settings.sideways,
            ),
            switch(
                "month-first",
                "Month before the day",
                "December 25, 2026 instead of 25 December 2026",
                settings.month_first,
            ),
            switch(
                "tomorrow",
                "Tomorrow in the evening",
                "The evening board also names tomorrow's first note",
                settings.tomorrow,
            ),
            switch(
                "at-midnight",
                "New day at midnight",
                "When off, the small hours still belong to the night before",
                settings.at_midnight,
            ),
        ]
    }

    fn parts(&self) -> Vec<Piece> {
        let parts = self.settings.parts;
        let clock = self.settings.clock;
        let step = |word: &'static str, minute: u16, (first, last): (u16, u16), less, more| {
            let label = format!("{word} begins at {}", time::exact_time(minute, clock));
            piece(move |screen| {
                screen
                    .stepper(label.clone(), less, Glyph::Minus, more, Glyph::Plus)
                    .stepper_ends(minute > first, minute < last)
            })
        };
        let noon = format!(
            "The afternoon begins at {}. Each button moves a time by half an hour.",
            time::exact_time(time::NOON, clock)
        );
        vec![
            piece(move |screen| screen.text(noon.clone())),
            step(
                "Morning",
                parts.morning,
                Parts::MORNING,
                "morning-less",
                "morning-more",
            ),
            step(
                "Evening",
                parts.evening,
                Parts::EVENING,
                "evening-less",
                "evening-more",
            ),
            step(
                "Night",
                parts.night,
                Parts::NIGHT,
                "night-less",
                "night-more",
            ),
        ]
    }

    fn change(&self) -> Vec<Piece> {
        let mut pieces = vec![
            piece(|screen| {
                screen.text(
                    "The board learns the time zone once, when it opens. Choose where the reader \
                     is, and it will also be right after the clocks change.",
                )
            }),
            Piece::Section("Where this reader is"),
        ];
        // Rows, so that the largest text sizes can carry some to a second page.
        for (action, change) in CHANGES.into_iter().zip(ClocksChange::ALL) {
            let chosen = change == self.settings.change;
            pieces.push(Piece::Row {
                action,
                title: change.name(),
                now: String::new(),
                glyph: if chosen { Glyph::Check } else { Glyph::Circle },
            });
        }
        pieces
    }

    /// Carries out a tap on one of these screens, or on the way to them.
    pub(crate) fn chosen(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if action == ActionId::BACK {
            match self.view {
                _ if self.asking => self.asking = false,
                View::Home => context.exit(),
                View::Sending => self.go(context, View::Notes),
                _ => self.go(context, View::Home),
            }
        } else if self.view == View::Board {
            // Nothing on the board answers a tap.
        } else if is(pages::PREVIOUS) {
            self.page = self.page.saturating_sub(1);
        } else if is(pages::NEXT) {
            self.page += 1;
        } else if is("show-board") {
            self.go(context, View::Board);
            self.stay_awake(context);
        } else if is("trouble-seen") {
            self.trouble = None;
        } else if is("open-notes") {
            self.go(context, View::Notes);
        } else if is("open-sending") {
            self.go(context, View::Sending);
        } else if is("open-link") {
            self.go(context, View::Link);
        } else if is("open-looks") {
            self.go(context, View::Looks);
        } else if is("open-parts") {
            self.go(context, View::Parts);
        } else if is("open-change") {
            self.go(context, View::Change);
        } else if is("keep") {
            self.asking = false;
        } else if is("type-link") {
            self.link_error = None;
            self.entry.open();
        } else if is("read-link") {
            self.reading = Reading::NotYet;
            self.fetch_after = 0;
            self.fetch_if_due(context);
        } else if is("ask-remove-link") || is("ask-remove-sent") {
            self.asking = true;
        } else if is("remove-link") {
            self.asking = false;
            self.set_link(context, None);
        } else if is("remove-sent") {
            self.asking = false;
            self.forget_sent(context);
        } else {
            self.switched(context, action);
        }
    }

    fn switched(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let clock = CLOCKS.iter().find(|(name, _, _)| is(name));
        let white = WHITES.iter().find(|(name, _, _)| is(name));
        let change = CHANGES
            .iter()
            .position(|name| is(name))
            .and_then(|at| ClocksChange::ALL.get(at));
        if let Some((_, _, clock)) = clock {
            self.set(context, |settings| settings.clock = *clock);
        } else if let Some((_, _, white)) = white {
            self.set(context, |settings| settings.white = *white);
        } else if let Some(change) = change {
            self.set(context, |settings| settings.change = *change);
        } else if is("sideways") {
            self.set(context, |settings| settings.sideways = !settings.sideways);
        } else if is("month-first") {
            self.set(context, |settings| {
                settings.month_first = !settings.month_first;
            });
        } else if is("tomorrow") {
            self.set(context, |settings| settings.tomorrow = !settings.tomorrow);
        } else if is("at-midnight") {
            self.set(context, |settings| {
                settings.at_midnight = !settings.at_midnight;
            });
        } else if is("morning-less") || is("morning-more") {
            let more = is("morning-more");
            self.set(context, |settings| {
                settings.parts.morning = moved(settings.parts.morning, more, Parts::MORNING);
            });
        } else if is("evening-less") || is("evening-more") {
            let more = is("evening-more");
            self.set(context, |settings| {
                settings.parts.evening = moved(settings.parts.evening, more, Parts::EVENING);
            });
        } else if is("night-less") || is("night-more") {
            let more = is("night-more");
            self.set(context, |settings| {
                settings.parts.night = moved(settings.parts.night, more, Parts::NIGHT);
            });
        }
    }
}

fn moved(minute: u16, more: bool, (first, last): (u16, u16)) -> u16 {
    let minute = if more {
        minute + STEP
    } else {
        minute.saturating_sub(STEP)
    };
    minute.clamp(first, last)
}

fn banner(words: &str) -> Piece {
    let words = words.to_owned();
    piece(move |screen| screen.banner(BannerLevel::Attention, words.clone()))
}

/// The time in front of a note in the list, or nothing for one all day.
fn times(note: &Note, clock: ClockFace) -> String {
    if note.all_day {
        return match note.end {
            Some(end) if end.day > note.start.day => {
                format!("Until {}: ", notes::dated(end.day, note.start.day))
            }
            _ => String::new(),
        };
    }
    let start = time::exact_time(note.start.minute, clock);
    match note.end {
        Some(end) => format!("{start} to {}: ", time::exact_time(end.minute, clock)),
        None => format!("{start}: "),
    }
}

fn sending() -> Vec<Piece> {
    let example = |words: &'static str| piece(move |screen| screen.text(words));
    vec![
        piece(|screen| {
            screen
                .text("Write one note on each line of a text file, then send the file:")
                .command(SEND)
        }),
        piece(|screen| {
            screen
                .section("What a line looks like")
                .text("2026-12-27 14:00-16:00 Sarah is coming for tea")
        }),
        example("2026-12-28 The boiler will be mended"),
        example("2026-12-28 to 2026-12-30 Tom is in Spain"),
        example("every Tuesday 10:00-15:00 Day centre"),
        example("every day 08:00 Anna comes to help"),
        piece(|screen| {
            screen.secondary(
                "A new list takes the place of the one before it. A calendar file, which ends in \
                 .ics, is sent the same way.",
            )
        }),
    ]
}
