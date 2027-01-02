//! The screens, drawn from what the app knows.

use crate::cal::{self, month_name, Day, Observance, FIRST_YEAR, LAST_YEAR};
use crate::cite::Psalm;
use crate::lectionary::{appointed, Appointed, Office, Sharing};
use crate::{names, DailyOffice, Tab, View, APP};
use kobo_sdk::{
    BannerLevel, CellTone, Chrome, DisplayMetrics, LayoutIssueKind, Screen, ScreenBuilder,
};

/// Whether all of a screen is drawn on this panel at this type size.
pub(crate) fn fits(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    !screen
        .diagnostics(metrics, &Chrome::measuring(true))
        .issues
        .iter()
        .any(|issue| {
            matches!(
                issue.kind,
                LayoutIssueKind::ContentOverflow { .. }
                    | LayoutIssueKind::Clipped
                    | LayoutIssueKind::InteractiveOffscreen
                    | LayoutIssueKind::TextOverflow
            )
        })
}

/// How much of the day's appointments the first screen spells out. The
/// largest type on the smallest panel has no room for all of it, and the
/// office itself names everything again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Detail {
    Full,
    /// The books the readings are from, without chapter and verse.
    Books,
    Psalms,
    /// The office due next with what it appoints, and a button for the other.
    One,
    Buttons,
}

/// The ways the first screen may be set, from the fullest. The second of each
/// says whether the day's name is a heading. The longest names take most of a
/// small panel as one, and then what is appointed matters more than their
/// size.
const ARRANGEMENTS: [(Detail, bool); 7] = [
    (Detail::Full, true),
    (Detail::Books, true),
    (Detail::Psalms, true),
    (Detail::One, true),
    (Detail::One, false),
    (Detail::Buttons, true),
    (Detail::Buttons, false),
];

/// The squares of a month's page: whole weeks, from the Sunday on or before
/// the first of the month.
pub(crate) fn month_days(year: i32, month: u8) -> Vec<Day> {
    let Some(first) = Day::new(year, month, 1) else {
        return Vec::new();
    };
    let start = first.plus(-i32::from(first.weekday()));
    let mut days = Vec::with_capacity(42);
    for week in 0..6 {
        let sunday = start.plus(week * 7);
        if week > 0 && sunday.date().1 != month {
            break;
        }
        days.extend((0..7).map(|weekday| sunday.plus(weekday)));
    }
    days
}

/// The name of a day's square, unlike every other square's.
pub(crate) fn day_name(day: Day) -> String {
    format!("day-{}", day.number())
}

fn neighbour(month: u8, forward: bool) -> &'static str {
    month_name(match (month, forward) {
        (12, true) => 1,
        (1, false) => 12,
        (month, true) => month + 1,
        (month, false) => month - 1,
    })
}

fn psalm_list(given: &Appointed) -> String {
    let mut psalms: Vec<String> = Vec::new();
    if given.whole_venite {
        psalms.push("95".to_owned());
    }
    psalms.extend(given.psalms.iter().map(Psalm::in_full));
    psalms.join(", ")
}

fn reading_list(given: &Appointed, detail: Detail) -> String {
    let readings: Vec<String> = given
        .readings
        .iter()
        .map(|reading| {
            if detail == Detail::Full {
                reading.citation.in_full()
            } else {
                reading.citation.book.to_owned()
            }
        })
        .collect();
    readings.join("; ")
}

impl DailyOffice {
    pub(crate) fn screen(&self, metrics: &DisplayMetrics) -> Screen {
        match self.view {
            View::Starting => ScreenBuilder::new(APP).top_bar("Daily Office").build(),
            View::Today => self.today_screen(metrics),
            View::Office(office) => self.book.screen(office.title()).map_or_else(
                || self.today_screen(metrics),
                |screen| screen.with_own_back(true),
            ),
            View::Calendar(year, month) => self.calendar_screen(year, month, metrics),
            View::Settings(tab) => self.settings_screen(tab, metrics),
        }
    }

    fn today_screen(&self, metrics: &DisplayMetrics) -> Screen {
        let seen = cal::observe(self.day);
        for (detail, headed) in ARRANGEMENTS {
            let screen = self.day_page(&seen, detail, headed);
            if fits(&screen, metrics) {
                return screen;
            }
        }
        self.day_page(&seen, Detail::Buttons, false)
    }

    fn day_page(&self, seen: &Observance, detail: Detail, headed: bool) -> Screen {
        let mut screen = ScreenBuilder::new(APP)
            .top_bar("Daily Office")
            .top_bar_action("calendar", "Calendar")
            .top_bar_action("settings", "Settings");
        if let Some(trouble) = self.trouble {
            screen = screen.banner(BannerLevel::Attention, trouble);
        } else if self.today.is_none() {
            screen = screen.banner(
                BannerLevel::Attention,
                "The reader has lost the date. Set it in the Kobo settings, or choose a day \
                 in the calendar.",
            );
        }
        let title = names::title(seen);
        screen = if headed {
            screen.heading(title).secondary(format!(
                "{}. {}.",
                seen.day.in_full(),
                names::standing(seen)
            ))
        } else {
            screen.text(title).secondary(seen.day.in_full())
        };
        let due = self.due();
        for office in Office::BOTH {
            let detail = match detail {
                Detail::One if office == due.unwrap_or(Office::Morning) => Detail::Full,
                Detail::One => Detail::Buttons,
                detail => detail,
            };
            screen = self.office_block(screen, seen, office, detail, due == Some(office));
        }
        let days: &[(&str, &str)] = if self.today.is_some() {
            &[
                ("day-before", "Day before"),
                ("today", "Today"),
                ("day-after", "Day after"),
            ]
        } else {
            &[("day-before", "Day before"), ("day-after", "Day after")]
        };
        screen
            .action_bar(days.iter().copied())
            .page_turns("day-before", "day-after")
            .build()
    }

    fn office_block(
        &self,
        screen: ScreenBuilder,
        seen: &Observance,
        office: Office,
        detail: Detail,
        due: bool,
    ) -> ScreenBuilder {
        let given = appointed(seen, office, self.settings.sharing, self.settings.optional);
        let mut screen = if detail == Detail::Buttons {
            screen
        } else {
            screen.section(match office {
                Office::Morning => "Morning",
                Office::Evening => "Evening",
            })
        };
        if office == Office::Evening && detail != Detail::Buttons {
            if let Some(eve) = names::eve(seen) {
                screen = screen.secondary(eve);
            }
        }
        let mut facts = Vec::new();
        if detail != Detail::Buttons {
            facts.push((
                if given.psalms.len() == 1 && !given.whole_venite {
                    "Psalm"
                } else {
                    "Psalms"
                },
                psalm_list(&given),
            ));
        }
        if matches!(detail, Detail::Full | Detail::Books) {
            facts.push((
                if given.readings.len() == 1 {
                    "Reading"
                } else {
                    "Readings"
                },
                reading_list(&given, detail),
            ));
        }
        screen = screen.facts(facts);
        let begun = self
            .left_at(office)
            .is_some_and(|memory| memory.at > 0 || memory.within > 0);
        let label = if begun {
            format!("Continue {}", office.title())
        } else {
            office.title().to_owned()
        };
        if due {
            screen.primary_button(office.name(), label)
        } else {
            screen.outlined_button(office.name(), label)
        }
    }

    fn calendar_screen(&self, year: i32, month: u8, metrics: &DisplayMetrics) -> Screen {
        let marked: Vec<(Day, String)> = month_days(year, month)
            .into_iter()
            .filter(|day| day.date().1 == month)
            .filter_map(|day| Some((day, names::marked(day)?)))
            .collect();
        let screen = self.month_page(year, month, &marked, true);
        if fits(&screen, metrics) {
            screen
        } else {
            self.month_page(year, month, &marked, false)
        }
    }

    /// A month, with the names of its holy days under it when there is room.
    fn month_page(&self, year: i32, month: u8, marked: &[(Day, String)], named: bool) -> Screen {
        let mut screen = ScreenBuilder::new(APP)
            .top_bar(format!("{} {year}", month_name(month)))
            .owns_back(true)
            .secondary("Weeks begin on Sunday. Shaded days are holy days.")
            .board_with_tones(
                7,
                month_days(year, month).into_iter().map(|day| {
                    let (_, its_month, date) = day.date();
                    let tone = if day == self.day {
                        CellTone::Solid
                    } else if its_month != month {
                        CellTone::Faded
                    } else if marked.iter().any(|(holy, _)| *holy == day) {
                        CellTone::Shaded
                    } else {
                        CellTone::Plain
                    };
                    (day_name(day), date.to_string(), tone)
                }),
            );
        if named {
            screen = screen.facts(
                marked
                    .iter()
                    .map(|(day, name)| (day.date().2.to_string(), name.clone())),
            );
        }
        let mut months = Vec::new();
        if (year, month) != (FIRST_YEAR, 1) {
            months.push(("month-before", neighbour(month, false)));
        }
        if self.today.is_some() {
            months.push(("this-month", "This month"));
        }
        if (year, month) != (LAST_YEAR, 12) {
            months.push(("month-after", neighbour(month, true)));
        }
        screen
            .action_bar(months)
            .page_turns("month-before", "month-after")
            .build()
    }

    fn settings_screen(&self, tab: Tab, metrics: &DisplayMetrics) -> Screen {
        let leaves = self.settings_leaves(tab, metrics);
        let last = leaves.len().saturating_sub(1);
        let leaf = self.leaf.min(last);
        let pieces = self.settings_pieces(tab);
        let shown = leaves.get(leaf).cloned().unwrap_or_default();
        settings_leaf(tab, &pieces[shown], (leaf, last))
    }

    /// The pages one tab of the settings takes on this panel at this type
    /// size, as runs of its pieces. One, unless the type is large and the
    /// panel small.
    pub(crate) fn settings_leaves(
        &self,
        tab: Tab,
        metrics: &DisplayMetrics,
    ) -> Vec<std::ops::Range<usize>> {
        let pieces = self.settings_pieces(tab);
        if fits(&settings_leaf(tab, &pieces, (0, 0)), metrics) {
            return std::iter::once(0..pieces.len()).collect();
        }
        let mut leaves = Vec::new();
        let mut from = 0;
        while from < pieces.len() {
            let mut to = from + 1;
            // Measured with both page buttons, which is the most that any of
            // these pages has to make room for.
            while to < pieces.len()
                && fits(&settings_leaf(tab, &pieces[from..=to], (1, 2)), metrics)
            {
                to += 1;
            }
            leaves.push(from..to);
            from = to;
        }
        leaves
    }

    fn settings_pieces(&self, tab: Tab) -> Vec<Piece> {
        let settings = &self.settings;
        let switch = |name, label, on: bool, (yes, no): (&'static str, &'static str)| {
            Piece::Switch(name, label, if on { yes } else { no }, on)
        };
        match tab {
            Tab::Readings => vec![
                Piece::Sharing(settings.sharing),
                switch(
                    "optional",
                    "Optional psalms and verses",
                    settings.optional,
                    ("Included", "Left out"),
                ),
                switch(
                    "numbers",
                    "Verse numbers",
                    settings.numbers,
                    ("Printed in the readings", "Not printed in the readings"),
                ),
            ],
            Tab::Prayers => vec![
                switch(
                    "confession",
                    "Confession of Sin",
                    settings.confession,
                    ("Said near the beginning", "Left out"),
                ),
                switch(
                    "priest",
                    "Absolution by a priest",
                    settings.priest,
                    (
                        "The priest says \u{201c}you\u{201d}",
                        "A deacon or lay person says \u{201c}us\u{201d}",
                    ),
                ),
                switch(
                    "contemporary",
                    "Contemporary Lord\u{2019}s Prayer",
                    settings.contemporary,
                    ("Our Father in heaven", "Our Father, who art in heaven"),
                ),
                switch(
                    "suffrages",
                    "Suffrages B",
                    settings.second_suffrages,
                    ("Said in place of Suffrages A", "Suffrages A are said"),
                ),
            ],
            Tab::Sources => SOURCES.map(Piece::Words).to_vec(),
        }
    }
}

const SOURCES: [&str; 4] = [
    "The order of service, psalms, collects, calendar and lectionary are those of The Book of \
     Common Prayer, 1979, Rite Two. It is in the public domain.",
    "This copy has not been certified by the Custodian of the Standard Book.",
    "The readings are from the World English Bible, which is in the public domain.",
    "Where the lectionary begins or ends a reading part of the way through a verse, the whole \
     verse is given.",
];

/// One thing on a page of the settings, which is never divided.
#[derive(Clone, Copy)]
enum Piece {
    Sharing(Sharing),
    /// A switch: its name, its label, what it now does, and whether it is on.
    Switch(&'static str, &'static str, &'static str, bool),
    Words(&'static str),
}

impl Piece {
    fn put(self, screen: ScreenBuilder) -> ScreenBuilder {
        match self {
            Self::Sharing(sharing) => screen
                .section("Readings in a day")
                .segmented(
                    Sharing::ALL
                        .iter()
                        .position(|one| *one == sharing)
                        .unwrap_or(0),
                    [
                        (Sharing::Three.name(), "Three"),
                        (Sharing::Four.name(), "Four"),
                        (Sharing::All.name(), "All at one"),
                    ],
                )
                .secondary(match sharing {
                    Sharing::Three => {
                        "Two in the morning and one in the evening. The Gospel is read in the \
                         evening in Year One and in the morning in Year Two."
                    }
                    Sharing::Four => {
                        "Two at each office. The evening\u{2019}s first is the Old Testament \
                         reading of the other year."
                    }
                    Sharing::All => {
                        "All three at each office, for a day when only one of them is said."
                    }
                }),
            Self::Switch(name, label, summary, on) => screen.toggle(name, label, summary, on),
            Self::Words(words) => screen.text(words),
        }
    }
}

/// A page of one tab, `leaf` of those up to `last`.
fn settings_leaf(tab: Tab, pieces: &[Piece], (leaf, last): (usize, usize)) -> Screen {
    let mut screen = ScreenBuilder::new(APP)
        .top_bar("Settings")
        .owns_back(true)
        .tabs(
            Tab::ALL.iter().position(|one| *one == tab).unwrap_or(0),
            [
                (Tab::Readings.name(), "Readings"),
                (Tab::Prayers.name(), "Prayers"),
                (Tab::Sources.name(), "Sources"),
            ],
        );
    for piece in pieces {
        screen = piece.put(screen);
    }
    if last > 0 {
        let (before, after) = (
            ("leaf-before", "Previous page"),
            ("leaf-after", "Next page"),
        );
        screen = if leaf == 0 {
            screen.bottom_action(after.0, after.1)
        } else if leaf == last {
            screen.bottom_action(before.0, before.1)
        } else {
            screen.action_bar([before, after])
        };
        screen = screen.page_turns(before.0, after.0);
    }
    screen.build()
}
