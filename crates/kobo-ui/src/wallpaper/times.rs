//! The Cobalt Times: a newspaper's front page for a reader that is asleep.
//!
//! One story leads across the whole page. Under it stand a picture and two
//! more stories, and under those another two, each with the section and the
//! publisher over it in italic. The news is only ever headlines, so the
//! page is built from what a headline can carry: size, weight, rules and
//! white. Nothing is on it that only means something to a hand, because
//! nobody can tap a sleeping page.
//!
//! It is on the panel for half a day at a time, so it is always a whole
//! page. When there are fewer stories than places, or none, the places are
//! taken by an almanac the reader works out for itself: the moon, the sun,
//! the season and the month.
//!
//! The page is set to its own words. Every size of headline is tried and
//! the largest arrangement that holds all of them is kept, so a short lead
//! is set to be read across a room and a long one still ends.

use super::almanac::moon_picture;
use super::desk::{
    DeskData, Page, Place, Rgb, BLUE, CLOUDS, CYPRESS, DANCE, EARTH, IRIS, ORCHARD, ORION, PAPER,
    TETONS, TOLEDO, WAVE, WING,
};
use super::moon::{lit_at, phases_between, Phase};
use super::scene::{day_number, day_of, page_width, put, weekday, MONTHS, WEEKDAYS};
use super::SleepMoment;
use crate::{with_typesetter, Cut, Face, Surface};

const NAME: &str = "The Cobalt Times";

/// Printed black. The other scenes use a softer ink; a front page is read
/// from further off than any of them.
const BLACK: Rgb = [0; 3];

/// Stories on the page, with the lead.
pub(super) const STORIES: usize = 5;

/// The hour the moon in the picture is lit for, on the reader's own clock.
const EVENING: i64 = 21;

/// Something with a headline, whether an editor wrote it or the reader
/// worked it out.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Story {
    kicker: String,
    headline: String,
}

/// One size of one cut of the type, and the distance between its lines. A
/// size is the height of a capital in pixels.
#[derive(Clone, Copy, Debug)]
struct Setting {
    cap: i32,
    leading: i32,
    cut: Cut,
}

impl Setting {
    const fn new(cap: i32, leading: i32, cut: Cut) -> Self {
        Self {
            cap,
            leading: cap * leading / 100,
            cut,
        }
    }
}

/// A headline broken into its lines, each with its width.
#[derive(Clone, Debug)]
struct Set {
    lines: Vec<(String, i32)>,
    setting: Setting,
}

impl Set {
    /// Room for the tails of the last line, over the usual gap.
    const fn tails(&self) -> i32 {
        self.setting.cap * 24 / 100
    }

    /// From the top of the first capitals to the foot of the last line.
    fn height(&self) -> i32 {
        let lines = i32::try_from(self.lines.len()).unwrap_or(1);
        self.setting.cap + (lines - 1).max(0) * self.setting.leading
    }
}

fn wide(words: &str, setting: Setting) -> i32 {
    with_typesetter(Face::Reading, |type_| {
        type_.measure_lettering(words, Face::Reading, setting.cut, setting.cap)
    })
    .flatten()
    .unwrap_or(0)
}

/// A headline and how wide each of its words is, for a capital
/// [`Self::CAP`] tall. A page tries ten sizes of every headline, and asking
/// the type for each of them would be most of the time it takes to set.
struct Measured<'a> {
    words: Vec<(&'a str, i32)>,
    space: i32,
}

impl<'a> Measured<'a> {
    const CAP: i32 = 200;

    fn new(words: &'a str, cut: Cut) -> Self {
        let setting = Setting::new(Self::CAP, 100, cut);
        Self {
            words: words
                .split_whitespace()
                .map(|word| (word, wide(word, setting)))
                .collect(),
            space: wide("a b", setting) - wide("ab", setting),
        }
    }

    /// The words in lines no wider than `room` at a size, each with its
    /// width, and the slack shared out over all of them. Filled one line at a
    /// time a headline leaves its last word by itself at the foot, and that
    /// is the line the eye goes to.
    fn broken(&self, room: i32, cap: i32) -> Vec<(String, i32)> {
        let at_size = |width: i32| (width * cap + Self::CAP / 2) / Self::CAP;
        let space = at_size(self.space);
        let count = self.words.len();
        let mut cost = vec![i64::MAX; count + 1];
        let mut stop = vec![(count, 0); count + 1];
        cost[count] = 0;
        for first in (0..count).rev() {
            let mut used = -space;
            for last in first..count {
                used += at_size(self.words[last].1) + space;
                if used > room && last > first {
                    break;
                }
                let slack = i64::from((room - used).max(0));
                let total = (slack * slack).saturating_add(cost[last + 1]);
                if total < cost[first] {
                    cost[first] = total;
                    stop[first] = (last + 1, used);
                }
            }
        }
        let mut lines = Vec::new();
        let mut at = 0;
        while at < count {
            let (end, width) = stop[at];
            let end = end.max(at + 1);
            let line: Vec<&str> = self.words[at..end].iter().map(|(word, _)| *word).collect();
            lines.push((line.join(" "), width));
            at = end;
        }
        lines
    }
}

/// `words` cut to `room`, with the cut marked. It falls between two words,
/// or inside the only one there is.
fn shortened(words: &str, room: i32, setting: Setting) -> String {
    if wide(words, setting) <= room {
        return words.to_owned();
    }
    let mut kept = words.trim_end_matches('…');
    while !kept.is_empty() {
        let marked = format!(
            "{}…",
            kept.trim_end_matches([' ', ',', '.', ':', ';', '-', '…'])
        );
        if wide(&marked, setting) <= room {
            return marked;
        }
        let end = kept
            .rfind(' ')
            .or_else(|| kept.char_indices().next_back().map(|(at, _)| at));
        kept = &kept[..end.unwrap_or(0)];
    }
    String::new()
}

/// `words` in at most `most` lines, and whether all of them are there. A
/// headline with more to say than the page has room for ends in an ellipsis,
/// and a word wider than its column is cut rather than run into the next one.
fn first_lines(words: &Measured<'_>, room: i32, setting: Setting, most: usize) -> (Set, bool) {
    let mut lines = words.broken(room, setting.cap);
    let whole = lines.len() <= most && lines.iter().all(|(_, width)| *width <= room);
    if !whole {
        if lines.len() > most {
            let rest = lines.split_off(most.saturating_sub(1));
            let rest: Vec<String> = rest.into_iter().map(|(line, _)| line).collect();
            lines.push((format!("{}…", rest.join(" ")), i32::MAX));
        }
        for (line, width) in &mut lines {
            if *width > room {
                *line = shortened(line, room, setting);
                *width = wide(line, setting);
            }
        }
    }
    (Set { lines, setting }, whole)
}

/// The page and the measures it is built from, all in pixels.
struct Sheet<'a> {
    page: Page<'a>,
    unit: f32,
    width: i32,
    height: i32,
    margin: i32,
    gutter: i32,
    column: i32,
    /// Whether the panel is wider than it is tall.
    spread: bool,
    heavy: i32,
    light: i32,
    /// Between a rule and what stands on either side of it.
    gap: i32,
    kicker: Setting,
    small: Setting,
}

impl<'a> Sheet<'a> {
    fn new(surface: &'a mut Surface) -> Self {
        let unit = page_width(surface.width, surface.height) / 1000.0;
        let measure = |units: f32| to_pixels(units * unit);
        let width = i32::try_from(surface.width).unwrap_or(i32::MAX);
        let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
        let spread = width > height;
        let margin = measure(44.0);
        let gutter = measure(38.0);
        Self {
            page: Page::over(surface),
            unit,
            width,
            height,
            margin,
            gutter,
            column: (width - 2 * margin - gutter) / 2,
            spread,
            heavy: measure(4.0).max(2),
            light: measure(1.3).max(1),
            gap: measure(20.0),
            kicker: Setting::new(measure(19.0).max(4), 100, Cut::Italic),
            small: Setting::new(measure(17.0).max(4), 190, Cut::Regular),
        }
    }

    fn units(&self, units: f32) -> i32 {
        to_pixels(units * self.unit)
    }

    /// The left edge of a column, counted from nothing.
    fn left(&self, column: i32) -> i32 {
        self.margin + column * (self.column + self.gutter)
    }

    fn rule(&mut self, x: i32, y: i32, width: i32, thick: i32) {
        self.page.rect(x, y, width, thick, BLACK);
    }

    /// A light rule down the middle of the gutter before `column`.
    fn divide(&mut self, column: i32, top: i32, foot: i32) {
        let x = self.left(column) - self.gutter / 2;
        self.page.rect(x, top, self.light, foot - top, BLACK);
    }

    fn say(&mut self, words: &str, (x, base): (i32, i32), setting: Setting, ink: Rgb) {
        let surface = &mut *self.page.surface;
        with_typesetter(Face::Reading, |type_| {
            type_.draw_lettering(
                words,
                (x, base),
                Face::Reading,
                setting.cut,
                setting.cap,
                &mut |x, y, coverage| {
                    if coverage > 0 {
                        put(surface, x, y, ink, coverage);
                    }
                },
            );
        });
    }

    /// Two facts at the two ends of a line. When they would meet, the one on
    /// the right is left out: a page cannot go without its date.
    fn ends(&mut self, left: &str, right: &str, base: i32, setting: Setting) {
        let line = self.width - 2 * self.margin;
        let across = wide(right, setting);
        self.say(
            &shortened(left, line, setting),
            (self.margin, base),
            setting,
            BLACK,
        );
        if wide(left, setting) + across + self.gutter <= line {
            self.say(
                right,
                (self.width - self.margin - across, base),
                setting,
                BLACK,
            );
        }
    }

    /// The name across the whole measure, and the date and the edition on a
    /// line between two rules. Returns where the news begins.
    fn masthead(&mut self, date: &str, edition: &str) -> i32 {
        let line = self.width - 2 * self.margin;
        let mut name = Setting::new(self.units(90.0), 100, Cut::Heavy);
        let across = wide(NAME, name);
        // On an upright page the name fills the measure, less a letter's
        // width at each end. A page lying down has a wider measure than the
        // name can fill without taking the height the news needs.
        if across > line * 95 / 100 {
            name.cap = name.cap * (line * 95 / 100) / across;
        }
        let across = wide(NAME, name);
        let base = self.units(36.0) + name.cap;
        self.say(NAME, ((self.width - across) / 2, base), name, BLACK);
        let rule = base + self.units(29.0);
        self.rule(self.margin, rule, line, self.heavy);
        let small = self.small;
        let words = rule + self.heavy + self.units(15.0) + small.cap;
        self.ends(date, edition, words, small);
        let below = words + self.units(16.0);
        self.rule(self.margin, below, line, self.light);
        below + self.light
    }

    /// The last line of the page, under a heavy rule: where the headlines
    /// are from and a fact about the day. A note the owner needs to see takes
    /// the whole line, white on black. Returns the top of the rule.
    fn foot(&mut self, left: &str, right: &str, note: Option<&str>) -> i32 {
        let line = self.width - 2 * self.margin;
        let small = self.small;
        let base = self.height - self.margin;
        let rule = base - small.cap - self.units(18.0) - self.heavy;
        if let Some(note) = note {
            let foot = self.height - self.units(24.0);
            self.page.rect(self.margin, rule, line, foot - rule, BLACK);
            let mut loud = Setting::new(self.units(22.0).max(4), 100, Cut::Heavy);
            let room = line - 2 * self.gap;
            let across = wide(note, loud);
            if across > room {
                loud.cap = (loud.cap * room / across).max(4);
            }
            let note = shortened(note, room, loud);
            let across = wide(&note, loud);
            let base = rule + (foot - rule + loud.cap) / 2;
            self.say(&note, ((self.width - across) / 2, base), loud, PAPER);
        } else {
            self.rule(self.margin, rule, line, self.heavy);
            self.ends(left, right, base, small);
        }
        rule
    }

    /// From the top of a story to the foot of its last line.
    fn story_height(&self, set: &Set) -> i32 {
        self.kicker.cap + self.under_kicker(set.setting) + set.height()
    }

    /// Between a kicker's baseline and the capitals under it.
    fn under_kicker(&self, headline: Setting) -> i32 {
        self.units(11.0) + headline.cap * 30 / 100
    }

    fn story(&mut self, story: &Story, set: &Set, (x, top): (i32, i32), room: i32) {
        let kicker = self.kicker;
        let mut base = top + kicker.cap;
        self.say(
            &shortened(&story.kicker, room, kicker),
            (x, base),
            kicker,
            BLACK,
        );
        base += self.under_kicker(set.setting) + set.setting.cap;
        for (line, _) in &set.lines {
            self.say(line, (x, base), set.setting, BLACK);
            base += set.setting.leading;
        }
    }

    /// The picture and the words under it, to the foot of the room given.
    fn picture(&mut self, print: &Print<'_>, (x, top): (i32, i32), (width, height): (i32, i32)) {
        let small = self.small;
        let caption = Measured::new(&print.caption, small.cut);
        let caption = first_lines(&caption, width, small, 2).0.lines;
        let said = self.caption_height(caption.len());
        let height = (height - said).max(1);
        match print.art {
            Art::Plate(bytes) => {
                self.page.image(bytes, (x, top, width, height));
            }
            Art::Moon(at) => moon_picture(
                self.page.surface,
                (x, top),
                (width, height),
                lit_at(at.instant(at.day_number(), EVENING)),
            ),
        }
        let mut base = top + height + self.units(15.0) + small.cap;
        for (line, _) in &caption {
            self.say(line, (x, base), small, BLACK);
            base += small.leading;
        }
    }

    fn caption_height(&self, lines: usize) -> i32 {
        let lines = i32::try_from(lines).unwrap_or(1);
        self.units(15.0) + self.small.cap + (lines - 1).max(0) * self.small.leading
    }

    /// The month, with today picked out. It fills the room it is given up to
    /// a comfortable size.
    fn month(&mut self, day: i64, (x, top): (i32, i32), (width, height): (i32, i32)) {
        let date = day_of(day);
        let start = day_number(date.year, date.month, 1);
        let first = i32::try_from(weekday(start)).unwrap_or(0);
        let days = month_length(start);
        let title = Setting::new(self.units(28.0), 100, Cut::Heavy);
        let name = MONTHS[usize::from(date.month) - 1];
        self.say(name, (x, top + title.cap), title, BLACK);
        let names = Setting::new(self.units(15.0).max(4), 100, Cut::Italic);
        let weeks = (first + days + 6) / 7;
        let head = title.cap + self.units(30.0) + names.cap;
        let row = ((height - head) / weeks.max(1)).min(self.units(108.0));
        let number = Setting::new((row * 36 / 100).min(self.units(24.0)), 100, Cut::Regular);
        // The first and last figures stand on the edges of the column, as
        // everything else on the page does.
        let cell = |slot: i32| x + width * (2 * slot + 1) / 14;
        for (slot, name) in (0..7).zip(WEEKDAYS) {
            let name = &name[..1];
            let across = wide(name, names);
            self.say(name, (cell(slot) - across / 2, top + head), names, BLACK);
        }
        for n in 0..days {
            let slot = first + n;
            let (centre, middle) = (
                cell(slot % 7),
                top + head + self.units(8.0) + slot / 7 * row + row / 2,
            );
            let today = n + 1 == i32::from(date.date);
            let mut figure = number;
            if today {
                figure.cut = Cut::Heavy;
                self.page
                    .dot(centre, middle, (row * 47 / 100).min(width / 14), BLACK);
            }
            let words = (n + 1).to_string();
            let across = wide(&words, figure);
            self.say(
                &words,
                (centre - across / 2, middle + figure.cap / 2),
                figure,
                if today { PAPER } else { BLACK },
            );
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "a length on a panel is a few thousand pixels"
)]
fn to_pixels(length: f32) -> i32 {
    length.round() as i32
}

fn month_length(start: i64) -> i32 {
    let month = day_of(start).month;
    (28..31)
        .find(|n| day_of(start + i64::from(*n)).month != month)
        .unwrap_or(31)
}

/// What the picture is of, and the words under it.
struct Print<'a> {
    art: Art<'a>,
    caption: String,
}

enum Art<'a> {
    Plate(&'a [u8]),
    /// Tonight's moon as it will stand lit.
    Moon(SleepMoment),
}

/// The day's picture. The feed's own photographs belong to its publishers,
/// so a page with news on it carries one from the reader's collection, under
/// a rule of its own and with a caption that says what it is.
fn print(day: i64) -> Print<'static> {
    let plates: [(&[u8], &str); 12] = [
        (
            WAVE,
            "Under the Wave off Kanagawa, Katsushika Hokusai, The Met",
        ),
        (EARTH, "The Earth from a million miles away, NASA"),
        (
            CYPRESS,
            "Wheat Field with Cypresses, Vincent van Gogh, The Met",
        ),
        (TETONS, "The Tetons and the Snake River, Ansel Adams"),
        (IRIS, "Irises, Vincent van Gogh, The Met"),
        (ORION, "The Orion Nebula, NASA"),
        (DANCE, "The Dance Class, Edgar Degas, The Met"),
        (CLOUDS, "Clouds from the Apollo-Soyuz flight, NASA"),
        (ORCHARD, "The Flowering Orchard, Vincent van Gogh, The Met"),
        (BLUE, "The Earth from Apollo 7, NASA"),
        (TOLEDO, "View of Toledo, El Greco, The Met"),
        (WING, "The Small Magellanic Cloud, NASA"),
    ];
    let index = usize::try_from(day.rem_euclid(12)).unwrap_or(0);
    let (plate, caption) = plates[index];
    Print {
        art: Art::Plate(plate),
        caption: caption.into(),
    }
}

/// A day as it would be said on `today`.
fn when(day: i64, today: i64) -> String {
    let date = day_of(day);
    match day - today {
        0 => "today".into(),
        1 => "tomorrow".into(),
        2..=6 => format!("on {}", WEEKDAYS[weekday(day)]),
        _ => format!(
            "on {} {} {}",
            WEEKDAYS[weekday(day)],
            date.date,
            MONTHS[usize::from(date.month) - 1]
        ),
    }
}

/// The next of the moon's four phases that `wanted` accepts.
fn next_phase(at: SleepMoment, wanted: impl Fn(Phase) -> bool) -> Option<Story> {
    let today = at.day_number();
    let from = at.instant(today, 0);
    let (phase, unix) = phases_between(from, from + 32 * 86_400)
        .into_iter()
        .find(|(phase, _)| wanted(*phase))?;
    let name = match phase {
        Phase::New => "New moon",
        Phase::FirstQuarter => "First quarter",
        Phase::Full => "Full moon",
        Phase::LastQuarter => "Last quarter",
    };
    Some(Story {
        kicker: "The moon".into(),
        headline: format!("{name} {}", when(at.read(unix).0, today)),
    })
}

/// What the reader can say about the day with no network, in the order it is
/// wanted. The place never leaves the reader.
fn almanac(at: SleepMoment, place: Option<&Place>) -> Vec<Story> {
    let today = at.day_number();
    let mut stories = Vec::new();
    stories.extend(next_phase(at, |phase| {
        matches!(phase, Phase::New | Phase::Full)
    }));
    if let Some(place) = place {
        let (rise, set) = super::sky::sun(at, place);
        stories.push(Story {
            kicker: format!("The sun, {}", place.name),
            headline: match set - rise {
                0 => "The sun does not rise today".into(),
                1440 => "The sun does not set today".into(),
                _ => format!(
                    "Up at {}, down at {}",
                    super::sky::clock(rise, at.time_format),
                    super::sky::clock(set, at.time_format)
                ),
            },
        });
    }
    let (season, unix) = super::seasons::next(at.instant(today, 0));
    stories.push(Story {
        kicker: "The season".into(),
        headline: format!("{season} {}", when(at.read(unix).0, today)),
    });
    stories.extend(next_phase(at, |phase| {
        matches!(phase, Phase::FirstQuarter | Phase::LastQuarter)
    }));
    stories
}

/// The headlines of the feed as stories. The feed's top stories have no
/// subject to name, so only their publisher is given.
fn news(data: &DeskData) -> Vec<Story> {
    data.headlines
        .iter()
        .zip(&data.sources)
        .take(STORIES)
        .map(|(headline, (section, publisher))| {
            let mut section = section.clone();
            if let Some(first) = section.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            Story {
                kicker: if section.is_empty() || section == "Top" {
                    publisher.clone()
                } else {
                    format!("{section}, {publisher}")
                },
                headline: headline.clone(),
            }
        })
        .collect()
}

/// Everything the page says, before any of it is set.
struct Edition {
    stories: Vec<Story>,
    /// Whether the month takes the place of the two stories by the picture.
    month: bool,
    name: String,
    left: String,
    right: String,
}

fn edition(at: SleepMoment, data: &DeskData, live: bool) -> Edition {
    let today = at.day_number();
    let year = day_of(today).year;
    let first = day_number(year, 1, 1);
    let next = day_number(year + 1, 1, 1);
    let count = format!("Day {} of {}", today - first + 1, next - first);
    let mut worked_out = almanac(at, data.place.as_ref());
    if !live {
        worked_out.truncate(3);
        return Edition {
            stories: worked_out,
            month: true,
            name: "Almanac edition".into(),
            left: count,
            right: match next - today - 1 {
                0 => format!("The last day of {year}"),
                1 => format!("One day left in {year}"),
                days => format!("{days} days left in {year}"),
            },
        };
    }
    let mut stories = news(data);
    let news = stories.len();
    let month = news < 2;
    let places = if month { 3 } else { STORIES };
    // The moon is the fact of the day a full page has room for, on its last
    // line. When it has a headline of its own the count of days stands there.
    let right = match worked_out.first() {
        Some(moon) if news >= places => moon.headline.clone(),
        _ => count,
    };
    stories.extend(worked_out.into_iter().take(places.saturating_sub(news)));
    // The paper comes out twice a day, when it asks for its headlines.
    let part = if at.clock().0 < 12 {
        "morning"
    } else {
        "evening"
    };
    Edition {
        stories,
        month,
        name: if data.sample {
            "Sample edition".into()
        } else if data.caption.is_empty() {
            format!("{}{} edition", part[..1].to_uppercase(), &part[1..])
        } else {
            format!("{}, {part} edition", data.caption)
        },
        left: if data.sample {
            "Sample headlines".into()
        } else {
            "Headlines from Google News".into()
        },
        right,
    }
}

/// The day as the paper prints it under its name.
fn dated(day: i64) -> String {
    let date = day_of(day);
    format!(
        "{} {} {} {}",
        WEEKDAYS[weekday(day)],
        date.date,
        MONTHS[usize::from(date.month) - 1],
        date.year
    )
}

/// Draws the page over the whole of `surface`, which is already white.
pub(super) fn draw(
    surface: &mut Surface,
    at: SleepMoment,
    note: Option<&str>,
    data: &DeskData,
    live: bool,
) {
    let mut sheet = Sheet::new(surface);
    let today = at.day_number();
    let edition = edition(at, data, live);
    let print = if live {
        print(today)
    } else {
        let lit = lit_at(at.instant(today, EVENING));
        Print {
            art: Art::Moon(at),
            caption: format!("The moon tonight, {}% lit", to_pixels(lit.fraction * 100.0)),
        }
    };
    let top = sheet.masthead(&dated(today), &edition.name) + sheet.gap;
    let foot = sheet.foot(&edition.left, &edition.right, note) - sheet.gap;
    if edition.stories.is_empty() || foot <= top {
        return;
    }
    if sheet.spread {
        spread(&mut sheet, &edition, &print, today, (top, foot));
    } else {
        upright(&mut sheet, &edition, &print, today, (top, foot));
    }
}

/// The sizes a lead is tried at, in thousandths of the page, and the most
/// lines it may take. The largest stays under the name of the paper, which
/// is the largest thing on the page.
const LEADS: [(f32, usize); 10] = [
    (62.0, 4),
    (58.0, 4),
    (54.0, 4),
    (51.0, 4),
    (48.0, 4),
    (45.0, 4),
    (42.0, 5),
    (39.0, 5),
    (36.0, 5),
    (33.0, 5),
];
/// The same for every other headline.
const SECONDS: [(f32, usize); 10] = [
    (40.0, 4),
    (37.0, 4),
    (34.0, 4),
    (31.0, 5),
    (29.0, 5),
    (27.0, 5),
    (25.0, 5),
    (23.0, 6),
    (21.0, 6),
    (21.0, 4),
];

/// Headlines set at one size, and how many of them had to be cut short.
struct Choice {
    sets: Vec<Set>,
    cut: i32,
}

impl Choice {
    fn cap(&self) -> i32 {
        self.sets.first().map_or(0, |set| set.setting.cap)
    }

    /// What this size is worth: large is good, all of the words is better,
    /// and lines that reach across the column are what make a page look set
    /// rather than filled in.
    fn worth(&self, room: i32, weight: i32) -> i32 {
        let lines = self
            .sets
            .iter()
            .flat_map(|set| set.lines.iter().map(|(_, width)| width * 100 / room.max(1)));
        let count = i32::try_from(lines.clone().count()).unwrap_or(1).max(1);
        self.cap() * weight + lines.sum::<i32>() * 2 / count - self.cut * 90
    }
}

/// `headlines` at every size worth trying. They are always one size: two
/// sizes side by side would say that one story matters more, and the feed
/// never said so.
fn choices(
    sheet: &Sheet<'_>,
    sizes: &[(f32, usize)],
    leading: i32,
    stories: &[Story],
    room: i32,
) -> Vec<Choice> {
    let headlines: Vec<Measured<'_>> = stories
        .iter()
        .map(|story| Measured::new(&story.headline, Cut::Heavy))
        .collect();
    sizes
        .iter()
        .map(|(cap, most)| {
            let setting = Setting::new(sheet.units(*cap).max(4), leading, Cut::Heavy);
            let mut cut = 0;
            let sets = headlines
                .iter()
                .map(|headline| {
                    let (set, whole) = first_lines(headline, room, setting, *most);
                    cut += i32::from(!whole);
                    set
                })
                .collect();
            Choice { sets, cut }
        })
        .collect()
}

/// Large type needs less between its lines than small type does.
const LEAD_LEADING: i32 = 152;
const SECOND_LEADING: i32 = 160;

/// A page held upright: the lead across it, then the picture beside two
/// stories, then two more.
fn upright(
    sheet: &mut Sheet<'_>,
    edition: &Edition,
    print: &Print<'_>,
    today: i64,
    (top, foot): (i32, i32),
) {
    let line = sheet.width - 2 * sheet.margin;
    let Some((lead, others)) = edition.stories.split_first() else {
        return;
    };
    let beside = if edition.month {
        0
    } else {
        2.min(others.len())
    };
    let leads = choices(
        sheet,
        &LEADS,
        LEAD_LEADING,
        std::slice::from_ref(lead),
        line,
    );
    let seconds = choices(sheet, &SECONDS, SECOND_LEADING, others, sheet.column);
    let between = 2 * sheet.gap + sheet.light;
    // A picture shallower than this is a strip, and a month any closer
    // together is hard to read a day off.
    let least = sheet.units(if edition.month { 390.0 } else { 300.0 });
    // What is left for the picture and what stands beside it, and the depth
    // of the row below them.
    let room = |lead: &Set, sets: &[Set]| {
        let tall = |set: &Set| sheet.story_height(set);
        let below = sets[beside..].iter().map(tall).max().unwrap_or(0);
        let middle = foot - top - tall(lead) - lead.tails() - below - 2 * between;
        let pair = sets[..beside].iter().map(tall).sum::<i32>() + between;
        (middle, below, middle >= pair.max(least))
    };
    let mut best = (i32::MIN, leads.len() - 1, seconds.len() - 1);
    let worth: Vec<i32> = seconds
        .iter()
        .map(|choice| choice.worth(sheet.column, 5))
        .collect();
    for (n, lead) in leads.iter().enumerate() {
        let lead_worth = lead.worth(line, 2);
        for (m, second) in seconds.iter().enumerate() {
            let (middle, below, fits) = room(&lead.sets[0], &second.sets);
            // The lead has to look like one.
            if !fits || second.cap() * 100 > lead.cap() * 68 {
                continue;
            }
            // A picture much deeper than it is wide has taken room the words
            // could have had.
            let deep = (middle - sheet.column * 12 / 10).max(0) / 2;
            // Two stories side by side look best when they end together.
            let shortest = second.sets[beside..]
                .iter()
                .map(|set| sheet.story_height(set))
                .min()
                .unwrap_or(below);
            let score = lead_worth + worth[m] - deep - (below - shortest) / 6;
            if score > best.0 {
                best = (score, n, m);
            }
        }
    }
    let (set, sets) = (&leads[best.1].sets[0], &seconds[best.2].sets);
    let (middle, below, _) = room(set, sets);
    let middle = middle.max(1);
    let (left, right) = (sheet.left(0), sheet.left(1));

    sheet.story(lead, set, (left, top), line);
    let rule = top + sheet.story_height(set) + sheet.gap + set.tails();
    sheet.rule(left, rule, line, sheet.light);
    let head = rule + sheet.light + sheet.gap;
    let end = head + middle;
    sheet.picture(print, (left, head), (sheet.column, middle));
    sheet.divide(1, head, end);
    if edition.month {
        sheet.month(today, (right, head), (sheet.column, middle));
    } else {
        stack(
            sheet,
            &others[..beside],
            &sets[..beside],
            (right, sheet.column),
            (head, end),
        );
    }
    if others.len() > beside {
        let rule = end + sheet.gap;
        sheet.rule(left, rule, line, sheet.light);
        let head = rule + sheet.light + sheet.gap;
        for ((story, set), x) in others[beside..]
            .iter()
            .zip(&sets[beside..])
            .zip([left, right])
        {
            sheet.story(story, set, (x, head), sheet.column);
        }
        sheet.divide(1, head, head + below.max(1));
    }
}

/// Stories one over the other from `x`, with a rule between, and the room
/// left over shared equally under each.
fn stack(
    sheet: &mut Sheet<'_>,
    stories: &[Story],
    sets: &[Set],
    (x, width): (i32, i32),
    (top, foot): (i32, i32),
) {
    let count = i32::try_from(stories.len()).unwrap_or(1).max(1);
    let between = 2 * sheet.gap + sheet.light;
    let tall: i32 = sets.iter().map(|set| sheet.story_height(set)).sum();
    let spare = ((foot - top - tall - (count - 1) * between) / count).max(0);
    let mut y = top;
    for (n, (story, set)) in stories.iter().zip(sets).enumerate() {
        if n > 0 {
            sheet.rule(x, y + sheet.gap, width, sheet.light);
            y += between;
        }
        sheet.story(story, set, (x, y), width);
        y += sheet.story_height(set) + spare;
    }
}

/// A page lying on its side: the lead and the picture on the left half, and
/// everything else down the right.
fn spread(
    sheet: &mut Sheet<'_>,
    edition: &Edition,
    print: &Print<'_>,
    today: i64,
    (top, foot): (i32, i32),
) {
    let half = sheet.column;
    let Some((lead, others)) = edition.stories.split_first() else {
        return;
    };
    let leads = choices(
        sheet,
        &LEADS,
        LEAD_LEADING,
        std::slice::from_ref(lead),
        half,
    );
    let set = leads
        .iter()
        .filter(|choice| foot - top - sheet.story_height(&choice.sets[0]) >= sheet.units(470.0))
        .max_by_key(|choice| choice.worth(half, 2))
        .unwrap_or(&leads[leads.len() - 1]);
    let set = &set.sets[0];
    let (left, right) = (sheet.left(0), sheet.left(1));
    sheet.story(lead, set, (left, top), half);
    let rule = top + sheet.story_height(set) + sheet.gap + set.tails();
    sheet.rule(left, rule, half, sheet.light);
    let head = rule + sheet.light + sheet.gap;
    sheet.picture(print, (left, head), (half, foot - head));
    sheet.divide(1, top, foot);

    let between = 2 * sheet.gap + sheet.light;
    let month = if edition.month { sheet.units(430.0) } else { 0 };
    let tall = |sets: &[Set]| {
        sets.iter()
            .map(|set| sheet.story_height(set) + between)
            .sum::<i32>()
    };
    let seconds = choices(sheet, &SECONDS, SECOND_LEADING, others, half);
    let sets = seconds
        .iter()
        .filter(|choice| {
            choice.cap() * 100 <= set.setting.cap * 68
                && tall(&choice.sets) - between <= foot - top - month
        })
        .max_by_key(|choice| choice.worth(half, 5))
        .unwrap_or(&seconds[seconds.len() - 1]);
    let sets = &sets.sets;
    if edition.month {
        let end = top + tall(sets);
        stack(sheet, others, sets, (right, half), (top, end - between));
        sheet.rule(right, end - sheet.gap - sheet.light, half, sheet.light);
        sheet.month(today, (right, end), (half, foot - end));
    } else {
        stack(sheet, others, sets, (right, half), (top, foot));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One in the afternoon in Bengaluru on 26 December 2026.
    const NOW: SleepMoment = SleepMoment {
        unix: 1_798_270_200,
        offset_minutes: 330,
        time_format: crate::TimeFormat::Hours24,
    };

    fn paper(stories: usize) -> DeskData {
        DeskData {
            caption: "India".into(),
            place: Place::parse("12.97,77.59,Bengaluru"),
            headlines: (0..stories).map(|n| format!("Story {n}")).collect(),
            sources: (0..stories)
                .map(|_| ("science".into(), "The Hindu".into()))
                .collect(),
            ..DeskData::default()
        }
    }

    #[test]
    fn every_number_of_stories_fills_the_page_and_the_almanac_takes_the_rest() {
        let headlines = |stories| -> Vec<String> {
            let page = edition(NOW, &paper(stories), true);
            assert_eq!(page.month, stories == 1);
            assert_eq!(page.stories.len(), if page.month { 3 } else { STORIES });
            page.stories.into_iter().map(|s| s.headline).collect()
        };
        let moon = "New moon on Friday 8 January";
        assert_eq!(
            headlines(1),
            ["Story 0", moon, "Up at 06:39, down at 18:01"]
        );
        assert_eq!(headlines(3)[2..4], ["Story 2", moon]);
        assert_eq!(headlines(5)[4], "Story 4");
        assert_eq!(headlines(8), headlines(5));
    }

    #[test]
    fn sunrise_and_sunset_are_written_the_way_the_owner_chose() {
        let at = SleepMoment {
            time_format: crate::TimeFormat::Hours12,
            ..NOW
        };
        let page = edition(at, &paper(1), true);
        assert_eq!(page.stories[2].headline, "Up at 6:39 AM, down at 6:01 PM");
    }

    #[test]
    fn the_last_line_never_repeats_a_headline_the_page_already_has() {
        assert_eq!(edition(NOW, &paper(4), true).right, "Day 360 of 365");
        assert_eq!(
            edition(NOW, &paper(5), true).right,
            "New moon on Friday 8 January"
        );
    }

    #[test]
    fn the_paper_names_its_edition_and_its_half_of_the_day() {
        assert_eq!(edition(NOW, &paper(5), true).name, "India, evening edition");
        let early = SleepMoment {
            unix: NOW.instant(NOW.day_number(), 0),
            ..NOW
        };
        let page = edition(early, &paper(5), true);
        assert_eq!(page.name, "India, morning edition");
        assert_eq!(page.stories[0].kicker, "Science, The Hindu");
        let mut top = paper(1);
        top.sources[0].0 = "top".into();
        assert_eq!(news(&top)[0].kicker, "The Hindu");
    }

    #[test]
    fn a_page_without_news_is_an_almanac_that_needs_no_place_and_names_no_feed() {
        let page = edition(NOW, &DeskData::default(), false);
        assert_eq!(page.name, "Almanac edition");
        assert_eq!(page.left, "Day 360 of 365");
        assert_eq!(page.right, "5 days left in 2026");
        let said: Vec<String> = page.stories.into_iter().map(|s| s.headline).collect();
        assert_eq!(
            said,
            [
                "New moon on Friday 8 January",
                "Equinox on Sunday 21 March",
                "Last quarter on Thursday"
            ]
        );
        let last = SleepMoment {
            unix: NOW.unix + 5 * 86_400,
            ..NOW
        };
        assert_eq!(
            edition(last, &DeskData::default(), false).right,
            "The last day of 2026"
        );
    }

    #[test]
    fn a_day_is_named_as_it_would_be_said() {
        let today = NOW.day_number();
        assert_eq!(when(today, today), "today");
        assert_eq!(when(today + 1, today), "tomorrow");
        assert_eq!(when(today + 6, today), "on Friday");
        assert_eq!(when(today + 7, today), "on Saturday 2 January");
    }

    #[test]
    fn a_headline_is_broken_evenly_and_never_leaves_a_word_by_itself() {
        // Words of one width, so where each line ends can be read off.
        let headline = Measured {
            words: ["one", "two", "ten", "six", "for"]
                .map(|word| (word, 100))
                .to_vec(),
            space: 0,
        };
        let lines = |room| -> Vec<String> {
            headline
                .broken(room, Measured::CAP)
                .into_iter()
                .map(|(line, width)| {
                    assert!(width <= room);
                    line
                })
                .collect()
        };
        assert_eq!(lines(400), ["one two", "ten six for"]);
        assert_eq!(lines(500), ["one two ten six for"]);
    }

    #[test]
    fn the_page_is_drawn_at_any_size_and_with_any_words() {
        // With no typeface in, as here, every word is nothing wide. The page
        // still has to end.
        for (width, height) in [(100, 135), (758, 1024), (1448, 1072)] {
            for data in [DeskData::default(), paper(1), paper(2), paper(9)] {
                let mut panel = Surface::new(width, height);
                panel.clear(255);
                draw(
                    &mut panel,
                    NOW,
                    Some("A note"),
                    &data,
                    !data.headlines.is_empty(),
                );
                assert!(panel.pixels.contains(&0));
            }
        }
    }
}
