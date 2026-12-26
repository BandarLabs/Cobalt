//! What is done with a file that came from the computer.

use crate::incoming::Arrived;
use crate::link::{self, Links};
use crate::state::{Origin, Tab, MOST};
use crate::timetable::csv::{self, Found};
use crate::timetable::typed;
use crate::words::{count, drawable};
use crate::{CalendarApp, Sheet};
use kobo_ics::Calendar;
use kobo_sdk::prelude::*;
use kobo_sdk::BannerLevel;

/// What the owner should know about the last file that came in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Notice {
    pub level: BannerLevel,
    pub text: String,
}

/// What a file of words turned out to hold.
enum Told {
    Links(Links),
    Week(Found),
    /// Neither, and why it is no timetable.
    Neither(&'static str),
}

/// Tells a list of calendar links from a timetable by what is in it, since
/// both may come as plain text.
///
/// A web address settles it unless the text is a table with days and times in
/// it. No line with an address is ever tried as a line of a timetable, because
/// the title of an entry is drawn on the page and a private link must not be.
fn told(text: &str) -> Told {
    let table = csv::read(text);
    if let Ok(found) = &table {
        if !found.entries.is_empty() {
            return Told::Week(found.clone());
        }
    }
    if text.contains("://") {
        return Told::Links(link::read(text));
    }
    let week = typed::read_week(text);
    if !week.entries.is_empty() {
        return Told::Week(week);
    }
    Told::Neither(match table {
        Ok(_) => "It has no line with a day, a start and an end.",
        Err(why) => why,
    })
}

impl CalendarApp {
    /// Adds something to say on the page of calendars. What went wrong with an
    /// earlier file still stands beside it until it is closed.
    pub fn notify(&mut self, level: BannerLevel, text: &str) {
        let earlier = self
            .notice
            .take()
            .filter(|notice| notice.level != BannerLevel::Info && notice.text.len() < 200);
        self.notice = Some(match earlier {
            Some(earlier) if earlier.text.contains(text) => earlier,
            Some(earlier) => Notice {
                level: earlier.level.max(level),
                text: format!("{} {text}", earlier.text),
            },
            None => Notice {
                level,
                text: text.to_owned(),
            },
        });
    }

    pub fn tell(&mut self, text: impl AsRef<str>) {
        self.notify(BannerLevel::Info, text.as_ref());
    }

    /// Says what went wrong on the page of calendars, and goes there, because
    /// a file that was sent and is not seen again would look lost.
    pub fn tell_trouble(&mut self, text: impl AsRef<str>) {
        self.notify(BannerLevel::Error, text.as_ref());
        self.place.tab = Tab::Calendars;
        self.place.page = 0;
        self.sheet = Sheet::List;
    }

    /// Looks for a file because the owner asked, and owes an answer.
    pub fn look(&mut self, context: &mut Context) {
        self.looking = true;
        self.notice = None;
        self.incoming.look(context);
    }

    /// Works through the files that have come in until one has to wait for the
    /// reader's own copy of it to be safe.
    pub fn take(&mut self, context: &mut Context, arrived: Option<Arrived>) {
        let mut next = arrived;
        while let Some(arrived) = next {
            self.looking = false;
            if self.take_one(context, arrived) {
                return;
            }
            next = self.incoming.settle(context, true);
        }
        if self.incoming.is_idle() {
            if self.looking {
                self.looking = false;
                self.tell("No new file has come from the computer.");
            }
            self.refresh_if_due(context);
        }
    }

    /// The reader's copy of the last file is safe, or could not be made.
    pub fn settle(&mut self, context: &mut Context, done: bool) {
        let next = self.incoming.settle(context, done);
        self.take(context, next);
    }

    /// Returns whether the file has to be kept until something is written.
    fn take_one(&mut self, context: &mut Context, arrived: Arrived) -> bool {
        let title = drawable(&arrived.title);
        let Some(bytes) = arrived.bytes else {
            self.tell_trouble(format!(
                "{title} is larger than 4 MB, which is more than the reader takes."
            ));
            return false;
        };
        let text = kobo_ics::text(&bytes);
        // The start of the file says what it is. Its name can be anything.
        if arrived.kind == "ics" || text.trim_start().starts_with("BEGIN:VCALENDAR") {
            return match Calendar::read(&text) {
                Ok(calendar) => {
                    drop(text);
                    self.take_calendar(context, arrived.title, calendar, bytes)
                }
                Err(error) => {
                    self.tell_trouble(format!("{title}: {error}"));
                    false
                }
            };
        }
        let text = csv::text(&bytes);
        match told(&text) {
            Told::Links(links) => self.take_links(context, &title, links),
            Told::Week(found) => {
                let Some(now) = self.now() else {
                    self.tell_trouble(
                        "The reader does not know the date. Join Wi-Fi once and send the file again.",
                    );
                    return false;
                };
                self.handing = self.take_table(context, &title, found, now.day);
                self.handing
            }
            Told::Neither(why) if arrived.kind == "csv" => {
                self.tell_trouble(format!("{title}: {why}"));
                false
            }
            Told::Neither(_) => {
                self.tell_trouble(format!(
                    "{title} has no calendar links and no timetable in it. A link begins with https:// or webcal://. A timetable has a day on one line and entries such as 8:50-9:40 Maths, Room 12 under it."
                ));
                false
            }
        }
    }

    fn take_calendar(
        &mut self,
        context: &mut Context,
        title: String,
        calendar: Calendar,
        bytes: Vec<u8>,
    ) -> bool {
        let origin = Origin::File(title);
        // The same file sent again is the same calendar, brought up to date.
        let known = self
            .book
            .sources
            .iter()
            .find(|source| source.origin == origin)
            .map(|source| source.id);
        let is_new = known.is_none();
        let Some(id) = known.or_else(|| self.book.add(String::new(), origin)) else {
            self.tell_trouble(too_many());
            return false;
        };
        let events = count(calendar.len(), "event", "events");
        let waits = self.keep(context, id, calendar, bytes, true);
        let name = self.book.find(id).map(crate::state::Source::title);
        self.tell(format!(
            "{}: {events}, {}.",
            name.unwrap_or_default(),
            if is_new {
                "added"
            } else {
                "brought up to date"
            }
        ));
        self.sheet = Sheet::List;
        waits
    }

    fn take_links(&mut self, context: &mut Context, title: &str, found: Links) -> bool {
        let mut added = 0;
        let mut renamed = 0;
        let mut left_out = 0;
        for listed in found.links {
            let origin = Origin::Link(listed.link);
            let known = self
                .book
                .sources
                .iter_mut()
                .find(|source| source.origin == origin);
            if let Some(source) = known {
                if !listed.name.is_empty() && source.name != listed.name {
                    source.name = listed.name;
                    renamed += 1;
                }
            } else if self.book.add(listed.name, origin).is_some() {
                added += 1;
            } else {
                left_out += 1;
            }
        }
        let unusable: Vec<String> = found
            .unusable
            .iter()
            .take(2)
            .map(|(line, why)| format!("Line {line} of {title} {}.", why.said()))
            .collect();
        if added + renamed > 0 {
            self.agenda = None;
            self.save_book(context);
            // The file is a list of secrets and goes as soon as the record of
            // them is written.
            self.handing = true;
            self.sheet = Sheet::List;
            let new: Vec<u32> = self
                .book
                .sources
                .iter()
                .filter(|source| source.is_linked() && source.copied.is_none())
                .map(|source| source.id)
                .collect();
            self.ask_for(context, &new);
        }
        if left_out > 0 {
            self.tell_trouble(too_many());
        } else if !unusable.is_empty() {
            self.tell_trouble(unusable.join(" "));
        } else if added > 0 {
            self.tell(format!("{} added.", count(added, "calendar", "calendars")));
        } else if renamed > 0 {
            self.tell(format!(
                "{} renamed.",
                count(renamed, "calendar", "calendars")
            ));
        } else if self.book.sources.is_empty() {
            self.tell_trouble(format!("{title} has no calendar links in it."));
        } else {
            self.tell("Those calendars are here already.");
        }
        self.handing
    }
}

fn too_many() -> String {
    format!("The reader keeps up to {MOST} calendars. Remove one and send the file again.")
}
