//! One night on one page: when it is dark, what the Moon is doing, and when
//! each planet can be seen.

use crate::canvas::Area;
use crate::lettering::{Cut, Hold, Lettering, Size};
use crate::marks::{scale_of, Chart, FULL, QUIET, RULE};
use crate::moment::{clock_time, Moment, DAY};
use crate::sky::{
    crossings, magnitude, moon_lit, Body, Crossings, Observer, DISC_RISES, FULL_DARK, POINT_RISES,
};
use kobo_sdk::clock::{reader_time_format, TimeFormat};

/// A stretch of one night, as shares of the day that starts at noon.
type Stretch = (f64, f64);

pub struct PlanetRow {
    pub planet: Body,
    /// When it can be seen in a dark sky: "From 03:17".
    pub after_dark: String,
    pub seen: bool,
    pub rises: Option<String>,
    pub sets: Option<String>,
    pub magnitude: f64,
}

/// Everything the page says, worked out before any of it is drawn.
pub struct Night {
    pub sunset: String,
    pub dark_from: String,
    pub dark_until: String,
    pub sunrise: String,
    pub moon_lit: f64,
    pub moon: &'static str,
    /// "96% lit. Rises 19:36, sets 08:44."
    pub moon_line: String,
    pub planets: Vec<PlanetRow>,
    /// Which side of the Moon the lit part is on as seen from here.
    pub lit_on_the_right: bool,
}

/// Where the night is watched from.
#[derive(Clone, Copy, Debug)]
pub struct Post {
    pub latitude: f64,
    pub longitude: f64,
    /// Minutes the clock there is ahead of Greenwich.
    pub ahead: i16,
}

impl Night {
    /// The night the moment belongs to, from the noon before it.
    pub fn new(moment: Moment, post: Post) -> Self {
        let noon = moment.noon_before();
        let start = noon.julian_day(post.ahead);
        let of =
            |body: Body, height: f64| crossings(body, height, start, post.latitude, post.longitude);
        let clock = |share: f64| clock_time(DAY / 2 + (share * DAY as f64).round() as i64);
        let height = |body: Body, share: f64| {
            Observer::new(start + share, post.latitude, post.longitude).altitude(body)
        };
        let horizon = of(Body::Sun, DISC_RISES);
        let twilight = of(Body::Sun, FULL_DARK);
        let dark = dark_stretch(&twilight, height(Body::Sun, 0.5) < FULL_DARK);
        let none = || "None".to_owned();
        let first = |times: &[f64]| times.first().map_or_else(none, |share| clock(*share));

        // The Moon as it is at midnight, which is nearer to when it will be
        // looked at than noon is.
        let lit = moon_lit(start + 0.5);
        let waxing = moon_lit(start + 0.7) > lit;
        let moon_times = of(Body::Moon, DISC_RISES);
        let planets = Body::PLANETS
            .into_iter()
            .map(|planet| {
                let times = of(planet, POINT_RISES);
                let (after_dark, seen) = match dark {
                    None => ("No full dark".to_owned(), false),
                    Some(dark) => {
                        let up = |share: f64| height(planet, share) > POINT_RISES;
                        visible(&times, dark, up(dark.0), up(dark.1), &clock)
                    }
                };
                PlanetRow {
                    planet,
                    after_dark,
                    seen,
                    rises: times.up.first().map(|share| clock(*share)),
                    sets: times.down.first().map(|share| clock(*share)),
                    magnitude: magnitude(planet, start + 0.5),
                }
            })
            .collect();
        Self {
            sunset: first(&horizon.down),
            dark_from: if twilight.down.is_empty() && dark.is_some() {
                "All night".to_owned()
            } else {
                first(&twilight.down)
            },
            dark_until: if twilight.up.is_empty() && dark.is_some() {
                "All night".to_owned()
            } else {
                first(&twilight.up)
            },
            sunrise: first(&horizon.up),
            moon_lit: lit,
            moon: phase(lit, waxing),
            moon_line: moon_line(lit, &moon_times, &clock),
            planets,
            lit_on_the_right: waxing == (post.latitude >= 0.0),
        }
    }
}

/// The part of the night with no light of the Sun in it.
///
/// `dark_at_midnight` settles only the nights the Sun never crosses the line.
/// Where the clock runs ahead of the Sun a short summer night can begin after
/// midnight, so midnight says nothing about the others.
fn dark_stretch(twilight: &Crossings, dark_at_midnight: bool) -> Option<Stretch> {
    let from = twilight.down.first().copied();
    let until = twilight.up.last().copied();
    let stretch = match (from, until) {
        (None, None) if !dark_at_midnight => return None,
        (from, until) => (from.unwrap_or(0.0), until.unwrap_or(1.0)),
    };
    (stretch.0 < stretch.1).then_some(stretch)
}

/// When a planet stands in a dark sky.
fn visible(
    times: &Crossings,
    dark: Stretch,
    up_at_first: bool,
    up_at_last: bool,
    clock: &dyn Fn(f64) -> String,
) -> (String, bool) {
    let within = |all: &[f64]| {
        all.iter()
            .copied()
            .find(|share| *share > dark.0 && *share < dark.1)
    };
    match (within(&times.up), within(&times.down)) {
        (None, None) if up_at_first && up_at_last => ("All night".to_owned(), true),
        (None, None) => ("Not up".to_owned(), false),
        (Some(rise), None) => (format!("From {}", clock(rise)), true),
        (None, Some(set)) => (format!("Until {}", clock(set)), true),
        (Some(rise), Some(set)) if rise < set => {
            (format!("{} to {}", clock(rise), clock(set)), true)
        }
        (Some(rise), Some(set)) => (format!("Until {}, from {}", clock(set), clock(rise)), true),
    }
}

fn phase(lit: f64, waxing: bool) -> &'static str {
    match (lit, waxing) {
        (lit, _) if lit < 0.015 => "New Moon",
        (lit, _) if lit > 0.985 => "Full Moon",
        (lit, true) if lit < 0.42 => "Waxing crescent",
        (lit, false) if lit < 0.42 => "Waning crescent",
        (lit, true) if lit <= 0.58 => "First quarter",
        (lit, false) if lit <= 0.58 => "Last quarter",
        (_, true) => "Waxing gibbous",
        (_, false) => "Waning gibbous",
    }
}

fn moon_line(lit: f64, times: &Crossings, clock: &dyn Fn(f64) -> String) -> String {
    let mut events: Vec<(f64, &str)> = Vec::new();
    events.extend(times.up.first().map(|share| (*share, "rises")));
    events.extend(times.down.first().map(|share| (*share, "sets")));
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let told: Vec<String> = events
        .iter()
        .map(|(share, word)| format!("{word} {}", clock(*share)))
        .collect();
    let lit = (lit * 100.0).round();
    match told.as_slice() {
        [] => format!("{lit:.0}% lit."),
        told => {
            let mut line = told.join(", ");
            line[..1].make_ascii_uppercase();
            format!("{lit:.0}% lit. {line}.")
        }
    }
}

/// What the Sun is doing at a moment, in the few words the chart has room
/// for: when the light goes, or when it comes back.
pub fn light(julian_day: f64, post: Post) -> String {
    let height = Observer::new(julian_day, post.latitude, post.longitude).altitude(Body::Sun);
    let clock = |share: f64| {
        let local = (julian_day - 2_440_587.5 + share) * DAY as f64 + f64::from(post.ahead);
        clock_time(local.round() as i64)
    };
    let next = |level: f64| crossings(Body::Sun, level, julian_day, post.latitude, post.longitude);
    if height >= DISC_RISES {
        return next(DISC_RISES).down.first().map_or_else(
            || "The Sun is up all day".to_owned(),
            |share| format!("Sunset at {}", clock(*share)),
        );
    }
    let dark = next(FULL_DARK);
    if height < FULL_DARK {
        return dark.up.first().map_or_else(
            || "Dark all day".to_owned(),
            |share| format!("Dark until {}", clock(*share)),
        );
    }
    let sunrise = next(DISC_RISES).up.first().copied();
    match (dark.down.first().copied(), sunrise) {
        (Some(dark), Some(rise)) if rise < dark => format!("Sunrise at {}", clock(rise)),
        (Some(dark), _) => format!("Dark from {}", clock(dark)),
        (None, Some(rise)) => format!("Sunrise at {}", clock(rise)),
        (None, None) => "Twilight all day".to_owned(),
    }
}

pub fn controls(size: (usize, usize)) -> Vec<(&'static str, Area)> {
    let scale = scale_of(size);
    let (width, height) = (size.0 as f32, size.1 as f32);
    let top = height - 140.0 * scale;
    let button = 112.0 * scale;
    let from = width - 638.0 * scale;
    vec![
        ("whole-sky", Area::new(0.0, top, 400.0 * scale, height)),
        ("day-back", Area::new(from, top, from + button, height)),
        ("day-on", Area::new(width - button, top, width, height)),
    ]
}

/// The page while it is being set, with the words it is set in.
struct Sheet<'a> {
    chart: Chart<'a>,
    left: f32,
    right: f32,
}

const LABEL: Look = (Cut::Regular, Size::Small, 187);
const PLAIN: Look = (Cut::Regular, Size::Normal, QUIET);
const STRONG: Look = (Cut::Strong, Size::Normal, FULL);

type Look = (Cut, Size, u8);

impl Sheet<'_> {
    fn write(&mut self, text: &str, x: f32, y: f32, look: Look, hold: Hold) {
        let letters = self.chart.letters;
        letters.write(&mut self.chart.page, text, (x, y), look, hold);
    }

    fn rule(&mut self, y: f32) {
        let thick = 2.0 * self.chart.scale;
        self.chart
            .page
            .line((self.left, y), (self.right, y), thick, RULE);
    }

    /// Sunset, full dark and sunrise, side by side in the order they come.
    fn hours(&mut self, night: &Night, top: f32) {
        let scale = self.chart.scale;
        let hours = [
            ("Sunset", &night.sunset),
            ("Dark from", &night.dark_from),
            ("Dark until", &night.dark_until),
            ("Sunrise", &night.sunrise),
        ];
        for (column, (name, time)) in hours.into_iter().enumerate() {
            let x = self.left + 250.0 * scale * column as f32;
            self.write(name, x, top + 48.0 * scale, LABEL, Hold::Left);
            self.write(time, x, top + 98.0 * scale, STRONG, Hold::Left);
        }
    }

    fn moon(&mut self, night: &Night, top: f32) {
        let scale = self.chart.scale;
        let radius = 62.0 * scale;
        let towards = if night.lit_on_the_right {
            0.0
        } else {
            std::f32::consts::PI
        };
        let middle = (self.left + radius, top + 100.0 * scale);
        self.chart
            .moon_face(middle, radius, night.moon_lit as f32, towards);
        let beside = self.left + 164.0 * scale;
        self.write(night.moon, beside, top + 86.0 * scale, STRONG, Hold::Left);
        let room = self.right - beside;
        let letters = self.chart.letters;
        let line = letters.fitted(&night.moon_line, PLAIN.0, PLAIN.1, room);
        self.write(&line, beside, top + 136.0 * scale, PLAIN, Hold::Left);
    }

    /// The table of planets. Answers where it ends.
    fn planets(&mut self, night: &Night, top: f32) -> f32 {
        let scale = self.chart.scale;
        // "10:00 AM" is half as wide again as "10:00", so the columns of times
        // stand further apart when the owner has chosen twelve hours.
        let columns = match reader_time_format() {
            TimeFormat::Hours24 => [252.0, 700.0, 834.0, 976.0],
            TimeFormat::Hours12 => [206.0, 700.0, 862.0, 976.0],
        }
        .map(|column| self.left + column * scale);
        let heads = top + 52.0 * scale;
        let left = self.left;
        self.write(
            "Planets",
            left,
            heads,
            (Cut::Strong, Size::Small, FULL),
            Hold::Left,
        );
        self.write("After dark", columns[0], heads, LABEL, Hold::Left);
        for (name, x) in ["Rises", "Sets", "Mag."].into_iter().zip(&columns[1..]) {
            self.write(name, *x, heads, LABEL, Hold::Right);
        }
        let mut row = heads + 82.0 * scale;
        for planet in &night.planets {
            self.write(planet.planet.name(), left, row, STRONG, Hold::Left);
            let ink = if planet.seen { FULL } else { 170 };
            let dash = "\u{2013}";
            let bright = magnitude_words(planet.magnitude);
            let cells = [
                planet.rises.as_deref().unwrap_or(dash),
                planet.sets.as_deref().unwrap_or(dash),
                bright.as_str(),
            ];
            // A planet that sets and rises again in one night has two times
            // here, which twelve hours can make too long for the column.
            let letters = self.chart.letters;
            let room =
                columns[1] - letters.width(cells[0], PLAIN.0, PLAIN.1) - columns[0] - 16.0 * scale;
            let fits = letters.width(&planet.after_dark, Cut::Regular, Size::Normal) <= room;
            let size = if fits { Size::Normal } else { Size::Small };
            let when = (Cut::Regular, size, ink);
            self.write(&planet.after_dark, columns[0], row, when, Hold::Left);
            for (text, x) in cells.into_iter().zip(&columns[1..]) {
                self.write(text, *x, row, PLAIN, Hold::Right);
            }
            row += 82.0 * scale;
        }
        row - 30.0 * scale
    }

    /// The way back and the way to another night.
    fn foot(&mut self, date: &str) {
        let scale = self.chart.scale;
        let (left, right) = (self.left, self.right);
        let level = self.chart.page.height as f32 - 70.0 * scale;
        let back = (Cut::Regular, Size::Normal, FULL);
        self.write("Whole sky", left, level + 10.0 * scale, back, Hold::Left);
        let from = right - 542.0 * scale;
        self.chart.chevron(from + 34.0 * scale, level, false);
        self.chart.chevron(right - 34.0 * scale, level, true);
        let middle = (from + right) / 2.0;
        self.write(date, middle, level + 13.0 * scale, STRONG, Hold::Middle);
    }
}

pub fn draw(
    size: (usize, usize),
    letters: &Lettering,
    night: &Night,
    place: &str,
    date: &str,
    dark: bool,
) -> Vec<u8> {
    let chart = Chart::new(size, letters, dark);
    let scale = chart.scale;
    let (left, right) = (48.0 * scale, size.0 as f32 - 48.0 * scale);
    let mut sheet = Sheet { chart, left, right };
    let title = (Cut::Strong, Size::Large, FULL);
    sheet.write("Tonight", left, 78.0 * scale, title, Hold::Left);
    let place = letters.fitted(place, PLAIN.0, PLAIN.1, right - left);
    sheet.write(&place, left, 124.0 * scale, PLAIN, Hold::Left);

    let hours = 180.0 * scale;
    sheet.rule(hours);
    sheet.hours(night, hours);
    let moon = hours + 142.0 * scale;
    sheet.rule(moon);
    sheet.moon(night, moon);
    let planets = moon + 200.0 * scale;
    sheet.rule(planets);
    let end = sheet.planets(night, planets);
    sheet.rule(end);
    let note = (Cut::Italic, Size::Small, 187);
    let lines = [
        "Mag. is magnitude, or brightness. Lower is brighter, and",
        "6 is the faintest an eye sees in a dark sky.",
    ];
    for (line, text) in lines.into_iter().enumerate() {
        let level = end + (50.0 + 38.0 * line as f32) * scale;
        sheet.write(text, left, level, note, Hold::Left);
    }
    sheet.foot(date);
    sheet.chart.page.finish(dark)
}

/// A magnitude to one place. Mars is close to nought for weeks at a time, and
/// "-0.0" is not a number anybody writes.
fn magnitude_words(magnitude: f64) -> String {
    let words = format!("{magnitude:.1}");
    if words == "-0.0" {
        "0.0".to_owned()
    } else {
        words.replace('-', "\u{2212}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moment::Civil;

    fn night(year: i64, month: i64, day: i64, post: Post) -> Night {
        let moment = Moment::from_civil(Civil {
            year,
            month,
            day,
            hour: 21,
            minute: 0,
        });
        Night::new(moment, post)
    }

    const BENGALURU: Post = Post {
        latitude: 12.97,
        longitude: 77.59,
        ahead: 330,
    };
    const TROMSO: Post = Post {
        latitude: 69.65,
        longitude: 18.96,
        ahead: 60,
    };

    #[test]
    fn a_magnitude_of_nothing_has_no_sign() {
        assert_eq!(magnitude_words(-0.04), "0.0");
        assert_eq!(magnitude_words(-0.06), "\u{2212}0.1");
        assert_eq!(magnitude_words(0.84), "0.8");
    }

    #[test]
    fn a_night_in_the_tropics_reads_as_the_almanac_has_it() {
        let night = night(2026, 12, 25, BENGALURU);
        // The Naval Observatory gives sunset 18:01 on the 25th and sunrise
        // 06:40 on the 26th.
        assert_eq!(night.sunset, "18:01");
        assert!(["06:39", "06:40"].contains(&night.sunrise.as_str()));
        assert_eq!(night.moon, "Waning gibbous");
        let row = |body: Body| {
            night
                .planets
                .iter()
                .find(|row| row.planet == body)
                .expect("a row")
        };
        assert_eq!(row(Body::Mercury).after_dark, "Not up");
        assert!(row(Body::Venus).after_dark.starts_with("From 03:"));
        assert!(row(Body::Saturn).after_dark.starts_with("Until 00:"));
    }

    #[test]
    fn a_summer_without_night_says_so_instead_of_inventing_one() {
        let night = night(2026, 6, 21, TROMSO);
        assert_eq!(night.sunset, "None");
        assert_eq!(night.dark_from, "None");
        assert!(night.planets.iter().all(|row| !row.seen));
        assert!(night
            .planets
            .iter()
            .all(|row| row.after_dark == "No full dark"));
    }

    #[test]
    fn a_winter_without_sunrise_still_has_its_dark_hours() {
        let night = night(2026, 12, 21, TROMSO);
        assert_eq!(night.sunrise, "None");
        assert_ne!(night.dark_from, "None");
        assert_ne!(night.dark_until, "None");
    }

    #[test]
    fn the_light_is_told_by_what_comes_next() {
        let at = |hour: i64| {
            let moment = Moment::from_civil(Civil {
                year: 2026,
                month: 12,
                day: 25,
                hour,
                minute: 45,
            });
            light(moment.julian_day(330), BENGALURU)
        };
        assert_eq!(at(12), "Sunset at 18:01");
        assert!(at(18).starts_with("Dark from 19:"));
        assert!(at(21).starts_with("Dark until 05:"));
        assert!(at(5).starts_with("Sunrise at 06:"));
    }

    #[test]
    fn the_moon_goes_through_its_phases_in_order() {
        let mut names = Vec::new();
        for day in 0..30 {
            let moment = Moment::from_civil(Civil {
                year: 2026,
                month: 1,
                day: 19,
                hour: 21,
                minute: 0,
            })
            .moved(day * DAY);
            let night = Night::new(moment, BENGALURU);
            if names.last() != Some(&night.moon) {
                names.push(night.moon);
            }
        }
        names.dedup();
        let order = [
            "New Moon",
            "Waxing crescent",
            "First quarter",
            "Waxing gibbous",
            "Full Moon",
            "Waning gibbous",
            "Last quarter",
            "Waning crescent",
        ];
        let first = order.iter().position(|name| *name == names[0]).unwrap();
        for (step, name) in names.iter().enumerate() {
            assert_eq!(*name, order[(first + step) % 8]);
        }
        assert!(names.len() >= 8);
    }

    #[test]
    fn the_page_draws_at_every_size() {
        let night = night(2026, 12, 25, BENGALURU);
        for size in [(1072, 1448), (758, 1024), (1404, 1872)] {
            let letters = Lettering::new(scale_of(size) * 1.2);
            let page = draw(size, &letters, &night, "Bengaluru", "25 Dec 2026", true);
            assert_eq!(page.len(), size.0 * size.1);
            // The margins stay clear even at a larger text size.
            let edge = (30.0 * scale_of(size)) as usize;
            for row in page.chunks_exact(size.0) {
                assert!(row[..edge].iter().all(|grey| *grey == 0));
                assert!(row[size.0 - edge..].iter().all(|grey| *grey == 0));
            }
        }
    }
}
