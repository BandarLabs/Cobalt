//! What every sleeping picture that is drawn afresh at each sleep shares.
//!
//! A chosen photograph is prepared once and copied to the panel. A scene is
//! drawn at the moment the reader falls asleep, from what the reader knows
//! then, so it can say something about the day. That brings one rule the
//! photograph never needed: the reader does not wake to redraw, so the
//! picture may be looked at days after it was drawn, and nothing on it may
//! become false in that time. A scene shows what holds for as long as it is
//! likely to be up, and the one thing that is about the moment itself, when
//! the reader fell asleep, is said in those words at the foot.
//!
//! Each scene is a function of the same few things: the panel, whether it
//! shows colour, a [`SleepMoment`] and a note. What they share is here: the
//! moment and its calendar, type set at a share of the panel rather than at
//! the interface's sizes, and the foot of the page.

use super::almanac::{draw_almanac, Ground};
use super::{draw_logo_at, luminance, pixels, whole, LOGO};
use crate::{with_typesetter, Face, Surface};

/// A sleeping picture Cobalt draws afresh each time the reader falls asleep.
///
/// A closed set, as the accents are: the runtime draws what it is named,
/// and a name it does not know is no scene, so a choice written by a newer
/// Settings falls back to the usual picture and never to a blank panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SleepScene {
    /// The month and its moons on the dark of the sky.
    MoonsNight,
    /// The same on paper.
    MoonsPaper,
}

impl SleepScene {
    /// Every scene, in the order they are offered.
    pub const ALL: [Self; 2] = [Self::MoonsNight, Self::MoonsPaper];

    /// The name a choice of this scene is kept under, where a chosen
    /// picture's file name would be.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MoonsNight => "moons-night",
            Self::MoonsPaper => "moons-paper",
        }
    }

    /// What the owner sees it called.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::MoonsNight => "Moons, night",
            Self::MoonsPaper => "Moons, paper",
        }
    }

    /// The scene `name` names, if it names one.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scene| scene.name() == name)
    }

    /// The scene a kept choice names, read as the runtime reads it at every
    /// sleep: the file's bytes, or nothing when there is no file.
    #[must_use]
    pub fn from_kept(kept: Option<&[u8]>) -> Option<Self> {
        Self::from_name(std::str::from_utf8(kept?).ok()?.trim())
    }

    /// Draws the scene over the whole of `surface` as it stands at `moment`,
    /// with `note` at the foot when there is something the owner should know
    /// while the reader sleeps.
    pub fn draw(
        self,
        surface: &mut Surface,
        colour: bool,
        moment: SleepMoment,
        note: Option<&str>,
    ) {
        let ground = match self {
            Self::MoonsNight => Ground::Night,
            Self::MoonsPaper => Ground::Paper,
        };
        draw_almanac(surface, colour, moment, note, ground);
    }
}

/// The instant a reader falls asleep, and the offset its clock is read at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SleepMoment {
    /// Seconds since 1970.
    pub unix: i64,
    /// How far the reader's own time is ahead of that, in minutes.
    pub offset_minutes: i16,
}

/// A day of the calendar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Day {
    pub year: i64,
    /// From 1.
    pub month: u8,
    /// From 1.
    pub date: u8,
}

pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// From Monday, as [`weekday`] counts.
pub(super) const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

impl SleepMoment {
    /// Seconds since 1970 on the reader's own clock.
    fn local(self) -> i64 {
        self.unix + i64::from(self.offset_minutes) * 60
    }

    /// The reader's own day, counted from the first of 1970.
    pub(super) fn day_number(self) -> i64 {
        self.local().div_euclid(86_400)
    }

    /// The hour and minute on the reader's own clock.
    pub(super) fn clock(self) -> (u8, u8) {
        let seconds = self.local().rem_euclid(86_400);
        (
            u8::try_from(seconds / 3600).unwrap_or(0),
            u8::try_from(seconds % 3600 / 60).unwrap_or(0),
        )
    }

    /// The instant the reader's clock reads `hour` on the day numbered
    /// `day_number`.
    pub(super) fn instant(self, day_number: i64, hour: i64) -> i64 {
        day_number * 86_400 + hour * 3600 - i64::from(self.offset_minutes) * 60
    }

    /// `unix` as a day number and a clock reading on the reader's own clock,
    /// to the nearest minute as an almanac prints a time.
    pub(super) fn read(self, unix: i64) -> (i64, (u8, u8)) {
        let at = Self {
            unix: unix + 30,
            offset_minutes: self.offset_minutes,
        };
        (at.day_number(), at.clock())
    }
}

/// The calendar day numbered `day_number` from the first of 1970.
pub(super) fn day_of(day_number: i64) -> Day {
    // The civil calendar in eras of four hundred years, each starting on the
    // first of March so the leap day is the last day of a year.
    let shifted = day_number + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 {
        march_month + 3
    } else {
        march_month - 9
    };
    Day {
        year: year_of_era + era * 400 + i64::from(month <= 2),
        month: u8::try_from(month).unwrap_or(1),
        date: u8::try_from(day).unwrap_or(1),
    }
}

/// The number of the day `year`, `month`, `day` from the first of 1970.
pub(super) fn day_number(year: i64, month: u8, day: u8) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let march_month = (i64::from(month) + 9) % 12;
    let of_year = (153 * march_month + 2) / 5 + i64::from(day) - 1;
    let of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + of_year;
    era * 146_097 + of_era - 719_468
}

/// The day of the week of a day number, from 0 for Monday.
pub(super) fn weekday(day_number: i64) -> usize {
    // The first of 1970 was a Thursday.
    usize::try_from((day_number + 3).rem_euclid(7)).unwrap_or(0)
}

/// The width a scene sets its type and its margins by: the panel's own on
/// every reader held upright, and on a panel wider than it is tall the width
/// of an upright page of the same height, so type is no larger there than
/// the height can hold.
pub(super) fn page_width(width: usize, height: usize) -> f32 {
    pixels(width).min(pixels(height) * 0.76)
}

/// The colours a scene is drawn in: the ground it stands on and the tones
/// of what is set on it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Palette {
    /// The whole panel, behind everything.
    pub ground: [u8; 3],
    /// What is read first.
    pub ink: [u8; 3],
    /// What is read second: the days, the foot.
    pub quiet: [u8; 3],
    /// The one thing picked out.
    pub mark: [u8; 3],
}

/// Fills the whole of `surface` with `rgb`, with a colour plane when
/// `colour`, so that every later mark lands in both.
pub(super) fn ground(surface: &mut Surface, colour: bool, rgb: [u8; 3]) {
    surface.clear(luminance(rgb));
    surface.chroma = colour.then(|| {
        let mut plane = Vec::with_capacity(surface.width * surface.height * 3);
        for _ in 0..surface.width * surface.height {
            plane.extend_from_slice(&rgb);
        }
        plane
    });
}

/// Mixes `rgb` into one pixel by `coverage`, in grey on a grey panel.
pub(super) fn put(surface: &mut Surface, x: i32, y: i32, rgb: [u8; 3], coverage: u8) {
    if surface.chroma.is_some() {
        surface.blend_colour(x, y, rgb, coverage);
    } else {
        surface.blend(x, y, luminance(rgb), coverage);
    }
}

/// How wide `text` is with its capitals `cap` pixels tall.
///
/// Scenes set their type at a share of the panel, as the logo is drawn,
/// rather than at the interface's sizes: a picture should be the same
/// picture on every reader, and the size an owner reads menus at has no
/// bearing on it.
pub(super) fn text_width(text: &str, face: Face, cap: i32) -> i32 {
    with_typesetter(face, |typesetter| {
        typesetter.measure_initial(text, face, cap)
    })
    .flatten()
    .unwrap_or(0)
}

/// Sets `text` standing on `baseline` with its left edge at `x`.
pub(super) fn text(
    surface: &mut Surface,
    text: &str,
    (x, baseline): (i32, i32),
    face: Face,
    cap: i32,
    rgb: [u8; 3],
) {
    with_typesetter(face, |typesetter| {
        typesetter.draw_initial(text, x, baseline, face, cap, &mut |at_x, at_y, coverage| {
            if coverage > 0 {
                put(surface, at_x, at_y, rgb, coverage);
            }
        });
    });
}

/// Sets `text` centred on `centre`.
pub(super) fn text_centred(
    surface: &mut Surface,
    words: &str,
    (centre, baseline): (i32, i32),
    face: Face,
    cap: i32,
    rgb: [u8; 3],
) {
    let across = text_width(words, face, cap);
    text(
        surface,
        words,
        (centre - across / 2, baseline),
        face,
        cap,
        rgb,
    );
}

/// The foot every scene shares: when the reader fell asleep on the left,
/// with `note` under it when there is one, and the logo on the right.
///
/// The words are what keep a scene honest. Everything above them was true
/// when it was drawn and is chosen to stay true; this line is the only one
/// about the moment, and it says which moment.
pub(super) fn foot(
    surface: &mut Surface,
    colour: bool,
    moment: SleepMoment,
    note: Option<&str>,
    palette: &Palette,
    margin: i32,
) {
    let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
    let page = page_width(surface.width, surface.height);
    let cap = i32::try_from(whole(page * 17.0 / 1072.0))
        .unwrap_or(i32::MAX)
        .max(10);
    let day = day_of(moment.day_number());
    let (hour, minute) = moment.clock();
    let asleep = format!(
        "Asleep since {} {} {}, {hour:02}:{minute:02}",
        WEEKDAYS[weekday(moment.day_number())],
        day.date,
        MONTHS[usize::from(day.month) - 1],
    );
    let last = height - margin * 7 / 10;
    let step = cap * 21 / 10;
    let first = if note.is_some() { last - step } else { last };
    text(
        surface,
        &asleep,
        (margin, first),
        Face::Text,
        cap,
        palette.quiet,
    );
    if let Some(note) = note {
        text(surface, note, (margin, last), Face::Text, cap, palette.ink);
    }
    // The logo at about a quarter of the page, in thirds of a logo unit.
    // Its thinnest strokes are three units wide, so at any number of thirds
    // every one of them is the same whole number of pixels: two on the
    // smallest panel, three on most, four on the largest.
    let unit = ((page * 0.252 / pixels(LOGO.0) * 3.0).floor() / 3.0).max(2.0 / 3.0);
    let across = whole(pixels(LOGO.0) * unit);
    let down = whole(pixels(LOGO.1) * unit);
    let left = surface
        .width
        .saturating_sub(usize::try_from(margin).unwrap_or(0) + across);
    let top = usize::try_from(last)
        .unwrap_or(0)
        .saturating_sub(down)
        .saturating_add(whole(unit));
    draw_logo_at(surface, (left, top), unit, colour, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_is_found_by_the_name_it_is_kept_under_and_nothing_else_is() {
        for scene in SleepScene::ALL {
            assert_eq!(SleepScene::from_name(scene.name()), Some(scene));
            let kept = format!("{}\n", scene.name());
            assert_eq!(SleepScene::from_kept(Some(kept.as_bytes())), Some(scene));
        }
        assert_eq!(SleepScene::from_kept(Some(b"cobalt")), None);
        assert_eq!(
            SleepScene::from_kept(Some(b"picture-moons-night.jpg")),
            None
        );
        assert_eq!(SleepScene::from_kept(Some(&[0xFF, 0xFE])), None);
        assert_eq!(SleepScene::from_kept(None), None);
    }

    #[test]
    fn a_day_number_and_its_calendar_day_name_each_other() {
        for (number, year, month, day) in [
            (0, 1970, 1, 1),
            (20_788, 2026, 12, 1),
            (19_782, 2024, 2, 29),
            (-1, 1969, 12, 31),
        ] {
            assert_eq!(
                day_of(number),
                Day {
                    year,
                    month,
                    date: day
                }
            );
            assert_eq!(day_number(year, month, day), number);
        }
    }

    #[test]
    fn the_week_is_counted_from_monday() {
        // The first of December 2026 is a Tuesday.
        assert_eq!(weekday(20_788), 1);
        assert_eq!(WEEKDAYS[weekday(0)], "Thursday");
    }

    #[test]
    fn a_moment_is_read_on_the_readers_own_clock() {
        // Half past six in the evening in Greenwich is midnight in a zone
        // five and a half hours ahead, on the next day.
        let moment = SleepMoment {
            unix: 20_788 * 86_400 + 18 * 3600 + 30 * 60,
            offset_minutes: 330,
        };
        assert_eq!(moment.day_number(), 20_789);
        assert_eq!(moment.clock(), (0, 0));
        assert_eq!(moment.instant(20_789, 0), moment.unix);
    }
}
