//! The screens with words and controls on them. The charts themselves are
//! drawn in `whole`, `close` and `tonight`.

use crate::moment::{month_name, Moment, YEARS};
use crate::places::Place;
use crate::settings::{Faintest, Settings};
use kobo_sdk::keyboard::TextEntry;
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, Chrome, Glyph, Position};
use std::collections::VecDeque;

/// The most towns shown for one search. A longer list is a sign that the
/// search wants another letter.
pub const MOST_FOUND: usize = 6;

/// What was asked for in the search box and what came of it.
#[derive(Default)]
pub struct Search {
    pub typed: String,
    pub found: Vec<Place>,
    /// Which page of them is on screen, where larger type needs two.
    pub page: usize,
    pub problem: Option<String>,
}

/// The four sides offered for the foot of the chart.
pub const SIDES: [(u16, &str, &str); 4] = [
    (0, "face-n", "North"),
    (90, "face-e", "East"),
    (180, "face-s", "South"),
    (270, "face-w", "West"),
];

/// The sources and the one licence that has to be printed whole: what each
/// part is about, where that is said, and its words.
const SOURCES: [(&str, &str); 11] = [
    (
        "Stars",
        "HYG Database 4.1 by David Nash, CC BY-SA 4.0. Cut to the stars an eye can see and rounded.",
    ),
    (
        "Clusters, nebulae and galaxies",
        "OpenNGC by Mattia Verga, CC BY-SA 4.0. Thirty-six of them, named here.",
    ),
    (
        "Constellation lines and names",
        "d3-celestial by Olaf Frohn, under the licence that follows this list.",
    ),
    (
        "Milky Way",
        "NASA\u{2019}s Goddard Space Flight Center Scientific Visualization Studio, from Gaia DR2: ESA/Gaia/DPAC.",
    ),
    (
        "Towns",
        "Natural Earth, public domain.",
    ),
    (
        "Licence for the constellation lines",
        "Copyright (c) 2015, Olaf Frohn. All rights reserved. Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:",
    ),
    (
        "",
        "1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.",
    ),
    (
        "",
        "2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.",
    ),
    (
        "",
        "3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.",
    ),
    (
        "",
        "This software is provided by the copyright holders and contributors \u{201c}as is\u{201d} and any express or implied warranties, including, but not limited to, the implied warranties of merchantability and fitness for a particular purpose are disclaimed.",
    ),
    (
        "",
        "In no event shall the copyright holder or contributors be liable for any direct, indirect, incidental, special, exemplary, or consequential damages (including, but not limited to, procurement of substitute goods or services; loss of use, data, or profits; or business interruption) however caused and on any theory of liability, whether in contract, strict liability, or tort (including negligence or otherwise) arising in any way out of the use of this software, even if advised of the possibility of such damage.",
    ),
];

pub fn opening() -> Screen {
    ScreenBuilder::new("starchart-opening")
        .top_bar("Star Chart")
        .activity("Reading your place and time", None)
        .build()
}

fn warned(screen: ScreenBuilder, unsaved: bool) -> ScreenBuilder {
    if unsaved {
        screen.banner(
            BannerLevel::Attention,
            "The reader has no room to save this. It lasts until you close Star Chart.",
        )
    } else {
        screen
    }
}

/// "5:30 ahead of Greenwich".
pub fn clock_words(ahead: i16) -> String {
    let (hours, minutes) = (ahead.abs() / 60, ahead.abs() % 60);
    match ahead {
        0 => "The same as Greenwich".to_owned(),
        1.. => format!("{hours}:{minutes:02} ahead of Greenwich"),
        _ => format!("{hours}:{minutes:02} behind Greenwich"),
    }
}

pub fn place(
    context: &Context,
    settings: &Settings,
    ahead: i16,
    (entry, search): (&TextEntry, &Search),
    unsaved: bool,
) -> Screen {
    let first = settings.place.is_none();
    let screen = ScreenBuilder::new("starchart-place")
        .top_bar(if first { "Star Chart" } else { "Place" })
        .owns_back(!first || entry.is_open());
    if entry.is_open() {
        return screen
            .text_entry_with_hint(
                entry,
                "Town, or latitude and longitude",
                "For example London, or 51.5, -0.12",
                "Find",
            )
            .build();
    }
    let mut screen = warned(screen, unsaved);
    // Once towns are listed the question has been answered, and the list needs
    // its room.
    if first && search.found.is_empty() {
        screen = screen
            .heading("Where are you?")
            .text("The sky depends on it. Your place stays on the reader.");
    }
    screen = screen.field(
        "find-place",
        search.typed.clone(),
        "Town, or latitude and longitude",
    );
    if let Some(problem) = &search.problem {
        screen = screen.field_error(problem.clone());
    }
    if !search.found.is_empty() {
        screen = towns(context, screen, search);
    } else if let Some(place) = &settings.place {
        let mut facts = vec![("Place", place.name.clone())];
        if !place.country.is_empty() {
            facts.push(("Country", place.country.clone()));
            facts.push(("Position", place.position()));
        }
        screen = screen
            .facts(facts)
            .section("Clock there")
            .stepper(
                clock_words(ahead),
                "clock-back",
                Glyph::Minus,
                "clock-on",
                Glyph::Plus,
            )
            .stepper_ends(ahead > -720, ahead < 840);
        if search.problem.is_none() {
            screen = screen.secondary(
                "Used for every date. Where summer time changes the clock, set it for the date you are looking at.",
            );
        }
    }
    screen.build()
}

/// The towns found, as many as there is room for under what is already there.
fn towns(context: &Context, screen: ScreenBuilder, search: &Search) -> ScreenBuilder {
    let lines: Vec<(&str, String)> = search
        .found
        .iter()
        .map(|place| {
            (
                place.name.as_str(),
                format!("{}. {}", place.country, place.position()),
            )
        })
        .collect();
    let words: Vec<(&str, &str)> = lines
        .iter()
        .map(|(name, fact)| (*name, fact.as_str()))
        .collect();
    let pages =
        context.paginate_rows_under(&words, false, Position::AtTheFoot, &screen.clone().build());
    let page = search.page.min(pages.len().saturating_sub(1));
    let shown = pages.get(page).map_or(&[][..], Vec::as_slice);
    let screen = screen.rows(shown.iter().map(|index| {
        let (name, fact) = &lines[*index];
        (format!("place-{index}"), *name, fact.clone(), Glyph::Globe)
    }));
    if pages.len() < 2 {
        return screen;
    }
    screen
        .page_turns("found-back", "found-on")
        .page_position(page as u16 + 1, pages.len() as u16)
}

pub fn moment(moment: Moment) -> Screen {
    let civil = moment.civil();
    ScreenBuilder::new("starchart-moment")
        .top_bar("Date and time")
        .owns_back(true)
        .heading(format!("{}, {}", moment.date(), moment.time()))
        .stepper(
            format!("Year {}", civil.year),
            "year-back",
            Glyph::Minus,
            "year-on",
            Glyph::Plus,
        )
        .stepper_ends(civil.year > YEARS.0, civil.year < YEARS.1)
        .stepper(
            format!("Month {}", month_name(civil.month)),
            "month-back",
            Glyph::Minus,
            "month-on",
            Glyph::Plus,
        )
        .stepper(
            format!("Day {}", civil.day),
            "day-back",
            Glyph::Minus,
            "day-on",
            Glyph::Plus,
        )
        .stepper(
            format!(
                "Hour {}",
                kobo_sdk::clock::reader_time_format().hour(u8::try_from(civil.hour).unwrap_or(0))
            ),
            "hour-back",
            Glyph::Minus,
            "hour-on",
            Glyph::Plus,
        )
        .stepper(
            format!("Minute {:02}", civil.minute),
            "minute-back",
            Glyph::Minus,
            "minute-on",
            Glyph::Plus,
        )
        .primary_button("whole-sky", "Show the sky")
        .button("now", "Follow the clock")
        .build()
}

/// What the options page holds: all of it, or one half where larger type
/// leaves no room for both.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Half {
    Both,
    Shown,
    Sky,
}

fn options_page(settings: &Settings, unsaved: bool, half: Half) -> Screen {
    let shown = &settings.shown;
    let faintest = Faintest::ALL
        .iter()
        .position(|(faintest, ..)| *faintest == shown.faintest)
        .unwrap_or(0);
    let facing = settings.facing();
    // A corner between two sides can only be set by tapping the chart, so it
    // is shown here as the side it is nearer to going clockwise.
    let side = SIDES
        .iter()
        .rposition(|(bearing, ..)| *bearing <= facing)
        .unwrap_or(0);
    let mut screen = warned(
        ScreenBuilder::new("starchart-options")
            .top_bar("Options")
            .top_bar_action("sources", "Sources")
            .owns_back(true),
        unsaved,
    );
    if half != Half::Sky {
        screen = screen
            .toggle("figures", "Constellation lines", "", shown.figures)
            .toggle("names", "Constellation names", "", shown.names)
            .toggle("star-names", "Star names", "", shown.star_names)
            .toggle("milky-way", "Milky Way", "", shown.milky_way)
            .toggle("dark", "White on black", "", shown.dark);
    }
    if half != Half::Shown {
        screen = screen
            .section("Faintest stars, by where you are")
            .segmented(
                faintest,
                Faintest::ALL.map(|(_, name, label)| (name, label)),
            )
            .section("At the foot of the chart")
            .segmented(side, SIDES.map(|(_, name, label)| (name, label)));
    }
    if half != Half::Both {
        screen = screen
            .page_turns("options-back", "options-on")
            .page_position(if half == Half::Shown { 1 } else { 2 }, 2);
    }
    screen.build()
}

pub fn options(context: &Context, settings: &Settings, unsaved: bool, further: bool) -> Screen {
    let whole = options_page(settings, unsaved, Half::Both);
    if fits(context, &whole) {
        return whole;
    }
    let half = if further { Half::Sky } else { Half::Shown };
    options_page(settings, unsaved, half)
}

/// Whether a screen fits under the reader's clock and battery, whose line this
/// app is never told about but has to leave room for.
fn fits(context: &Context, screen: &Screen) -> bool {
    let chrome = Chrome::measuring(true);
    screen
        .diagnostics(&context.metrics(), &chrome)
        .issues
        .is_empty()
}

type Part = (&'static str, String);

fn source_page(parts: &[Part], page: usize, of: usize) -> Screen {
    let mut screen = ScreenBuilder::new("starchart-sources")
        .top_bar("Sources")
        .owns_back(true);
    for (title, words) in parts {
        if !title.is_empty() {
            screen = screen.section(*title);
        }
        screen = screen.text(words.as_str());
    }
    screen
        .page_turns("source-back", "source-on")
        .page_position(page as u16 + 1, of as u16)
        .build()
}

/// Shares the sources out over pages, each filled as far as it will go. The
/// licence is long and the type may be large, so a part that does not fit a
/// page of its own is carried on to the next one.
fn source_pages(context: &Context) -> Vec<Vec<Part>> {
    let fits = |parts: &[Part]| fits(context, &source_page(parts, 0, 2));
    let mut waiting: VecDeque<Part> = SOURCES
        .iter()
        .map(|(title, words)| (*title, (*words).to_owned()))
        .collect();
    let mut pages = Vec::new();
    let mut page: Vec<Part> = Vec::new();
    while let Some(part) = waiting.pop_front() {
        page.push(part);
        if fits(&page) {
            continue;
        }
        let (title, words) = page.pop().unwrap_or_default();
        if !page.is_empty() {
            waiting.push_front((title, words));
            pages.push(std::mem::take(&mut page));
            continue;
        }
        let words: Vec<&str> = words.split(' ').collect();
        let most = (1..words.len())
            .rev()
            .find(|most| fits(&[(title, words[..*most].join(" "))]))
            .unwrap_or(words.len());
        pages.push(vec![(title, words[..most].join(" "))]);
        if most < words.len() {
            waiting.push_front(("", words[most..].join(" ")));
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

/// The sources at `page`, or their last page, and which one that is.
pub fn sources(context: &Context, page: usize) -> (Screen, usize) {
    let pages = source_pages(context);
    let page = page.min(pages.len().saturating_sub(1));
    let parts = pages.get(page).map_or(&[][..], Vec::as_slice);
    (source_page(parts, page, pages.len()), page)
}
