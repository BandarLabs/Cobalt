//! Glance is the screen the reader wakes to.
//!
//! The reader draws it while it sleeps, so it is the one screen a person sees
//! without opening anything: today's date as a calendar page, the weather
//! where they are, the list they are working through, and the book they left
//! open. Everything here was fetched or typed earlier and kept on the device,
//! because a sleeping reader has no network to reach for.

use kobo_json::Value;
use kobo_sdk::clock::{Clock, Date, Snapshot, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DeviceRequest, DeviceResult, Glyph, KoboApp, Screen,
    ScreenBuilder, StoreResult, Task, TaskError, TaskId, TaskOutcome,
};

/// The one store key. Places, which one is showing, and the list all live
/// together, so a reader never sees half of an update.
const STATE: &str = "glance";

/// Enough for a forecast or a short list of matching places.
const MAX_FETCH_BYTES: u32 = 64 * 1024;

/// The most places a reader can keep. A sleeping panel has one page and no
/// scrolling, and a forecast for a place nobody looks at is a fetch nobody
/// asked for.
const MAX_PLACES: usize = 5;

/// The location service the owner may ask Glance to consult, once, when they
/// choose to have the city found rather than add one by name.
///
/// Nothing is asked of it until the owner says so on the screen that says what
/// would be sent: the reader's network address, once, in exchange for a city
/// and its coordinates. Nothing else leaves the device, and no address is kept.
const IP_URL: &str = "https://ipapi.co/json/";

/// The forecast source. It needs no key, which is the whole reason a sleep
/// screen can show weather without an account.
const FORECAST_HOST: &str = "https://api.open-meteo.com/v1/forecast";

/// Finding a place by name, so a reader can add one without knowing where it
/// is on a map.
const GEOCODE_HOST: &str = "https://geocoding-api.open-meteo.com/v1/search";

/// The most list items the panel draws. A row costs a ninth of the panel and
/// the calendar has already spent half of it, so the rest of the list is
/// counted in the section value rather than dropped silently.
const MAX_TODOS: usize = 1;

/// How long a forecast stays good. Weather half an hour old is the weather; a
/// day old is a guess.
const FRESH_SECONDS: u64 = 30 * 60;

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// The line above the month page, so the columns can be read without
/// spending a row of the panel on them.
const WEEKDAY_INITIALS: &str =
    "Mo\u{a0}\u{a0}Tu\u{a0}\u{a0}We\u{a0}\u{a0}Th\u{a0}\u{a0}Fr\u{a0}\u{a0}Sa\u{a0}\u{a0}Su";

const MONTHS: [&str; 12] = [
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

/// One place the reader watches, with the last forecast fetched for it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Place {
    name: String,
    lat: f64,
    lon: f64,
    forecast: Option<Forecast>,
}

/// What the sky is doing now, and the next few days, as the forecast source
/// answered.
#[derive(Clone, Debug, PartialEq)]
struct Forecast {
    /// Unix seconds, for deciding whether this is still worth showing.
    at: u64,
    temp: f64,
    code: u8,
    days: Vec<Day>,
}

/// One day ahead: the shape of the day in three numbers and a label.
#[derive(Clone, Debug, PartialEq)]
struct Day {
    label: String,
    high: f64,
    low: f64,
    code: u8,
}

/// One line of the list. Kept beside the text rather than in the text, so the
/// tick is not something a person can type.
#[derive(Clone, Debug, PartialEq)]
struct TodoItem {
    done: bool,
    text: String,
}

/// The book the reader is in the middle of.
#[derive(Clone, Debug, PartialEq)]
struct Reading {
    title: String,
    author: String,
    percent: u8,
}

/// What an outstanding fetch is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pending {
    /// Where the reader is, guessed from the network.
    Ip,
    /// Places matching a name the reader typed.
    Search,
    /// The forecast for the place at this index.
    Forecast(usize),
}

/// The screen drawn over the panel, if one is. One field rather than a flag
/// each: two of them being up at once was never a state this application has.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Over {
    /// The Add menu.
    Menu,
    /// The places the reader watches.
    Places,
    /// The question asked before the reader's network address is sent.
    Asking,
}

/// Which keyboard is up, if any.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Purpose {
    Place,
    Todo,
}

#[derive(Debug)]
pub struct Glance {
    places: Vec<Place>,
    selected: usize,
    todos: Vec<TodoItem>,
    reading: Option<Reading>,
    /// One line under the title: something that happened, or something to
    /// know. `true` when it wants attention.
    note: Option<(bool, String)>,
    /// The fetch in flight, and what it is for. One at a time, so an answer
    /// can never be taken for a different question.
    task: Option<(Pending, TaskId)>,
    places_entry: TextEntry,
    todo_entry: TextEntry,
    typing: Option<Purpose>,
    /// The screen drawn over the panel, if one is.
    over: Option<Over>,
    /// Places a search found, waiting to be picked.
    found: Vec<Place>,
    /// Whether the saved state has been read, so an empty list on the first
    /// screen is not mistaken for a list the reader emptied.
    loaded: bool,
}

impl Default for Glance {
    fn default() -> Self {
        Self {
            places: Vec::new(),
            selected: 0,
            todos: Vec::new(),
            reading: None,
            note: None,
            task: None,
            places_entry: TextEntry::new().opened_by("add-place"),
            todo_entry: TextEntry::new().opened_by("add-todo"),
            typing: None,
            over: None,
            found: Vec::new(),
            loaded: false,
        }
    }
}

fn now_seconds() -> u64 {
    SystemClock::reader()
        .now()
        .ok()
        .map_or(0, |snapshot| snapshot.unix_millis / 1000)
}

fn weekday_index(day: i64) -> usize {
    // Day zero of the Unix epoch was a Thursday, which is index 3 when the
    // week starts on Monday.
    usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0)
}

fn weekday_name(day: i64) -> &'static str {
    WEEKDAYS[weekday_index(day)]
}

fn long_date(date: Date) -> String {
    let month = MONTHS
        .get(usize::from(date.month.saturating_sub(1)))
        .copied()
        .unwrap_or("");
    format!("{} {} {}", date.day, month, date.year)
}

fn leap(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        2 if leap(year) => 29,
        2 => 28,
        _ => 30,
    }
}

/// The month as a seven-column page: blanks up to the first of the month,
/// then the days, with today picked out. The weekday initials are the line
/// above the page rather than a row of it, which is a whole week of the panel
/// that the rest of a glance needs.
fn month_cells(date: Date, today: i64) -> Vec<(String, String, bool)> {
    let mut cells: Vec<(String, String, bool)> = Vec::new();
    let first = today - i64::from(date.day.saturating_sub(1));
    let leading = usize::try_from((first + 3).rem_euclid(7)).unwrap_or(0);
    for index in 0..leading {
        // A cell with no text at all lays out nothing, which reads as a
        // control the panel cannot reach. A space keeps the column and says
        // nothing, which is what a blank day of the month is.
        cells.push((format!("pad.{index}"), "\u{a0}".to_string(), false));
    }
    for day in 1..=days_in_month(date.year, date.month) {
        cells.push((format!("day.{day}"), day.to_string(), day == date.day));
    }
    cells
}

/// The words for a WMO weather code, in the order a person would say them.
fn describe(code: u8) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 => "Light snow",
        73 => "Snow",
        75 => "Heavy snow",
        77 => "Snow grains",
        80 | 81 => "Showers",
        82 => "Heavy showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96 | 99 => "Thunderstorm with hail",
        _ => "Weather",
    }
}

/// A temperature as the whole number a forecast row shows. Whole degrees are
/// what a glance needs; the tenths stay in what is stored.
#[allow(clippy::cast_possible_truncation)]
fn degrees(value: f64) -> String {
    format!("{}\u{b0}", value.round() as i64)
}

/// A WMO code, which is a small whole number whatever shape the JSON gave it.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn weather_code(value: &Value) -> u8 {
    number(value).map_or(0, |code| code.max(0.0) as u8)
}

#[allow(clippy::cast_precision_loss)]
fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_i64().map(|n| n as f64))
}

/// `2026-12-11` as a person reads a date in a forecast row: `11 Dec`.
fn short_date(time: &str) -> String {
    let mut parts = time.split('-');
    let _year = parts.next();
    let month = parts
        .next()
        .and_then(|month| month.parse::<usize>().ok())
        .and_then(|month| MONTHS.get(month.saturating_sub(1)))
        .map_or("", |name| &name[..3.min(name.len())]);
    let day = parts.next().unwrap_or_default();
    format!("{day} {month}")
}

fn parse_forecast(text: &str, at: u64) -> Option<Forecast> {
    let value = kobo_json::parse(text).ok()?;
    let current = value.get("current")?;
    let temp = number(current.get("temperature_2m")?)?;
    let code = weather_code(current.get("weather_code")?);
    let mut days = Vec::new();
    if let Some(daily) = value.get("daily") {
        let times = daily.get("time").and_then(Value::as_array).unwrap_or(&[]);
        let codes = daily
            .get("weather_code")
            .and_then(Value::as_array)
            .unwrap_or(&[]);
        let highs = daily
            .get("temperature_2m_max")
            .and_then(Value::as_array)
            .unwrap_or(&[]);
        let lows = daily
            .get("temperature_2m_min")
            .and_then(Value::as_array)
            .unwrap_or(&[]);
        // Today is already the screen's first line, so the days start at one.
        for index in 1..times.len().min(4) {
            let (Some(time), Some(high), Some(low), Some(code)) = (
                times.get(index).and_then(Value::as_str),
                highs.get(index).and_then(number),
                lows.get(index).and_then(number),
                codes.get(index).map(weather_code),
            ) else {
                continue;
            };
            days.push(Day {
                label: short_date(time),
                high,
                low,
                code,
            });
        }
    }
    Some(Forecast {
        at,
        temp,
        code,
        days,
    })
}

fn parse_places(text: &str) -> Vec<Place> {
    let Ok(value) = kobo_json::parse(text) else {
        return Vec::new();
    };
    let Some(results) = value.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    results
        .iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(Value::as_str)?;
            let lat = number(item.get("latitude")?)?;
            let lon = number(item.get("longitude")?)?;
            let admin = item.get("admin1").and_then(Value::as_str).unwrap_or("");
            let country = item.get("country").and_then(Value::as_str).unwrap_or("");
            let mut label = name.to_string();
            if !admin.is_empty() && admin != name {
                label.push_str(", ");
                label.push_str(admin);
            } else if !country.is_empty() {
                label.push_str(", ");
                label.push_str(country);
            }
            Some(Place {
                name: label,
                lat,
                lon,
                forecast: None,
            })
        })
        .take(MAX_PLACES)
        .collect()
}

fn parse_ip_place(text: &str) -> Option<Place> {
    let value = kobo_json::parse(text).ok()?;
    let lat = number(value.get("latitude")?)?;
    let lon = number(value.get("longitude")?)?;
    let city = value
        .get("city")
        .and_then(Value::as_str)
        .filter(|city| !city.is_empty());
    let region = value.get("region").and_then(Value::as_str).unwrap_or("");
    let name = city.unwrap_or(region).to_string();
    if name.is_empty() {
        return None;
    }
    Some(Place {
        name,
        lat,
        lon,
        forecast: None,
    })
}

fn forecast_url(place: &Place) -> String {
    format!(
        "{FORECAST_HOST}?latitude={:.4}&longitude={:.4}&current=temperature_2m,weather_code&daily=weather_code,temperature_2m_max,temperature_2m_min&forecast_days=4&timezone=auto",
        place.lat, place.lon
    )
}

fn search_url(query: &str) -> String {
    let mut encoded = String::new();
    for byte in query.trim().bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(byte));
            }
            b' ' => encoded.push_str("%20"),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    format!("{GEOCODE_HOST}?name={encoded}&count=5&language=en&format=json")
}

/// A place name or a list item, as it is safe to keep in the line format.
fn clean(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '|' | '\n' | '\r' => ' ',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn temperature_line(place: &Place) -> String {
    place.forecast.as_ref().map_or_else(
        || "Not fetched yet".to_string(),
        |forecast| format!("{} now", degrees(forecast.temp)),
    )
}

fn weather_facts(place: &Place, room_for_a_day: bool) -> Vec<(String, String)> {
    let Some(forecast) = &place.forecast else {
        return vec![("Weather".to_string(), "Not fetched yet".to_string())];
    };
    let mut facts = vec![(
        describe(forecast.code).to_string(),
        format!("{} now", degrees(forecast.temp)),
    )];
    // One day ahead is what a glance can hold beside the calendar, the list
    // and the book, with room for the line that says what just happened. The
    // rest of the forecast is fetched and kept anyway.
    //
    // The line that says what just happened is a banner, and a banner costs a
    // row: while one is up the panel keeps the current reading and gives up
    // tomorrow, so the list row underneath it is drawn whole instead of being
    // cut off by the bottom of the panel.
    for day in forecast.days.iter().take(usize::from(room_for_a_day)) {
        facts.push((
            format!("{} {}", day.label, describe(day.code).to_lowercase()),
            format!("{} / {}", degrees(day.high), degrees(day.low)),
        ));
    }
    facts
}

impl Glance {
    fn show(&mut self, context: &mut Context) {
        let screen = if self.typing.is_some() {
            self.keyboard_screen()
        } else {
            match self.over {
                Some(Over::Menu) => self.menu_screen(),
                Some(Over::Places) => self.places_screen(),
                Some(Over::Asking) => Self::asking_screen(),
                None if self.found.is_empty() => self.panel(),
                None => self.found_screen(),
            }
        };
        context.set_screen(screen);
    }

    fn keyboard_screen(&self) -> Screen {
        match self.typing {
            Some(Purpose::Todo) => ScreenBuilder::new("glance")
                .top_bar("Add an item")
                .owns_back(true)
                .text_entry_with_hint(&self.todo_entry, "What is it?", "", "Add")
                .build(),
            _ => ScreenBuilder::new("glance")
                .top_bar("Add a place")
                .owns_back(true)
                .text_entry_with_hint(&self.places_entry, "Search for a city", "", "Search")
                .build(),
        }
    }

    fn places_screen(&self) -> Screen {
        let screen = ScreenBuilder::new("glance")
            .top_bar("Places")
            .owns_back(true)
            .bottom_action("add-place", "Add a place");
        if self.places.is_empty() {
            return screen
                .secondary("No place yet. Add one by name.")
                .bottom_action("find-city", "Find my city")
                .build();
        }
        screen
            .rows(
                self.places
                    .iter()
                    .enumerate()
                    .map(|(index, place)| {
                        (
                            format!("place.{index}"),
                            place.name.clone(),
                            temperature_line(place),
                            if index == self.selected {
                                Glyph::Check
                            } else {
                                Glyph::Globe
                            },
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .build()
    }

    /// What Add offers: the places already watched, and a new list item. The
    /// places are here rather than on the panel because a row costs a ninth of
    /// it and the calendar has already spent half.
    fn menu_screen(&self) -> Screen {
        let place = self
            .places
            .get(self.selected)
            .map_or_else(|| "None yet".to_string(), |place| place.name.clone());
        ScreenBuilder::new("glance")
            .top_bar("Add")
            .owns_back(true)
            .rows([
                ("places", "Places", place, Glyph::Globe),
                (
                    "add-todo",
                    "Add an item",
                    "Write it down".to_string(),
                    Glyph::Circle,
                ),
            ])
            .build()
    }

    /// The question asked before the reader's network address is sent
    /// anywhere: what would be sent, once, and what comes back.
    ///
    /// It is a screen of its own rather than a line on the panel because it is
    /// the owner's decision, and a decision made by tapping a row while looking
    /// at the weather is not one they were asked for.
    fn asking_screen() -> Screen {
        ScreenBuilder::new("glance")
            .top_bar("Find your city?")
            .owns_back(true)
            .secondary(
                "Glance can send the reader's network address once to a location service, \
                 which answers with the city and its coordinates. Nothing else is sent, and \
                 the address is not kept. You can add a place by name instead.",
            )
            .rows([
                (
                    "find-city-yes",
                    "Send it once",
                    "Find the city".to_string(),
                    Glyph::Check,
                ),
                (
                    "find-city-no",
                    "Not now",
                    "Add a place by name".to_string(),
                    Glyph::Circle,
                ),
            ])
            .build()
    }

    fn found_screen(&self) -> Screen {
        ScreenBuilder::new("glance")
            .top_bar("Which place?")
            .owns_back(true)
            .rows(
                self.found
                    .iter()
                    .enumerate()
                    .map(|(index, place)| {
                        (
                            format!("found.{index}"),
                            place.name.clone(),
                            format!("{:.2}, {:.2}", place.lat, place.lon),
                            Glyph::Globe,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
            .build()
    }

    fn panel(&self) -> Screen {
        let mut screen = ScreenBuilder::new("glance")
            .top_bar("Glance")
            .top_bar_action("refresh", "Refresh")
            .top_bar_action("add", "Add");
        if self.places.is_empty() {
            // The one thing the panel cannot do without a place is say where
            // the reader is, so the way to ask for it is on the panel itself.
            screen = screen.bottom_action("find-city", "Find my city");
        }
        if let Some((attention, text)) = &self.note {
            screen = screen.banner(
                if *attention {
                    BannerLevel::Attention
                } else {
                    BannerLevel::Info
                },
                text.clone(),
            );
        }
        let clock = SystemClock::reader();
        let now = clock.now().ok();
        let today = now.and_then(Snapshot::local_day).unwrap_or_default();
        if let Some(date) = now.and_then(Snapshot::date) {
            screen = screen
                .heading(format!("{} {}", weekday_name(today), long_date(date)))
                .secondary(WEEKDAY_INITIALS)
                .grid_with_selection(7, false, month_cells(date, today));
        }

        screen = self.weather_section(screen);

        screen = self.reading_section(screen);

        screen = self.list_section(screen);
        screen.build()
    }

    fn weather_section(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match self.places.get(self.selected) {
            Some(place) => screen
                .section_with_value("Weather", place.name.clone())
                .facts(weather_facts(place, self.note.is_none())),
            None => screen
                .section("Weather")
                .facts([("Where".to_string(), "Not set up yet".to_string())]),
        }
    }

    /// The book, as one line under the list: a title and how far through it
    /// the reader is. A section of its own would cost the list a row.
    fn reading_section(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match &self.reading {
            Some(reading) => screen.secondary(format!(
                "Reading {} \u{b7} {}%",
                reading.title, reading.percent
            )),
            // Nothing open is the ordinary state of a reader between books,
            // and a line saying so costs the list its room on the panel.
            None => screen,
        }
    }

    fn list_section(&self, screen: ScreenBuilder) -> ScreenBuilder {
        // An empty list is one line, with no heading over it: the panel has
        // one page and the calendar has already spent most of it.
        if self.todos.is_empty() {
            return screen.secondary("Nothing on the list.");
        }
        let open = self.todos.iter().filter(|todo| !todo.done).count();
        let screen = screen.section_with_value("List", format!("{open} left"));
        // A line about what just happened is worth a row of the list: the
        // count in the heading still says how many are left.
        let shown = if self.note.is_some() { 1 } else { MAX_TODOS };
        // The action names the task rather than the row it was drawn in: the
        // rows move as tasks are ticked, and a tap has to land on the task it
        // was aimed at.
        let rows = self
            .list_order(shown)
            .into_iter()
            .map(|index| {
                let todo = &self.todos[index];
                (
                    format!("todo.{index}"),
                    todo.text.clone(),
                    String::new(),
                    todo.done,
                )
            })
            .collect::<Vec<_>>();
        screen.checklist(rows)
    }

    /// The tasks to draw, in the order the panel draws them, as their own
    /// indices.
    ///
    /// What is left to do comes first and what is done after it. The panel has
    /// one row for the list, so a ticked row that stayed at the top would push
    /// every task still to do out of reach: ticking the first of two left the
    /// completed one as the only row, and the second could not be reached at
    /// all while the reader was awake. Done tasks keep their place at the end
    /// of the order so they can be unticked once nothing is left.
    fn list_order(&self, shown: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.todos.len())
            .filter(|index| !self.todos[*index].done)
            .chain((0..self.todos.len()).filter(|index| self.todos[*index].done))
            .collect();
        order.truncate(shown);
        order
    }

    /// What the panel holds while the reader sleeps.
    ///
    /// The glance itself, without the controls that belong to a screen someone
    /// is using: no top bar, no buttons, no line about what just happened. A
    /// reading screen has no status band either, so the clock and the battery
    /// the runtime draws over an application's screen are not left frozen on
    /// the panel for as long as the reader sleeps.
    fn sleeping_panel(&self) -> Screen {
        let mut screen = ScreenBuilder::new("glance-sleeping").reading(true);
        let clock = SystemClock::reader();
        let now = clock.now().ok();
        let today = now.and_then(Snapshot::local_day).unwrap_or_default();
        if let Some(date) = now.and_then(Snapshot::date) {
            screen = screen
                .heading(format!("{} {}", weekday_name(today), long_date(date)))
                .secondary(WEEKDAY_INITIALS)
                .grid_with_selection(7, false, month_cells(date, today));
        }
        screen = self.weather_section(screen);
        screen = self.reading_section(screen);
        self.list_section(screen).build()
    }

    fn save(&self, context: &mut Context) {
        context.store().save(STATE, self.encode());
    }

    fn encode(&self) -> String {
        let mut out = format!("sel|{}\n", self.selected);
        for place in &self.places {
            out.push_str(&format!(
                "place|{}|{:.5}|{:.5}",
                clean(&place.name),
                place.lat,
                place.lon
            ));
            if let Some(forecast) = &place.forecast {
                out.push_str(&format!(
                    "|{}|{}|{}",
                    forecast.at, forecast.temp, forecast.code
                ));
                for day in &forecast.days {
                    out.push_str(&format!(
                        "|{}|{}|{}|{}",
                        clean(&day.label),
                        day.high,
                        day.low,
                        day.code
                    ));
                }
            }
            out.push('\n');
        }
        for todo in &self.todos {
            out.push_str(&format!(
                "todo|{}|{}\n",
                u8::from(todo.done),
                clean(&todo.text)
            ));
        }
        out
    }

    fn decode(&mut self, text: &str) {
        self.places.clear();
        self.todos.clear();
        self.selected = 0;
        for line in text.lines() {
            let mut fields = line.split('|');
            match fields.next() {
                Some("sel") => {
                    self.selected = fields
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0);
                }
                Some("place") => {
                    let Some(name) = fields.next() else { continue };
                    let Some(lat) = fields.next().and_then(|value| value.parse().ok()) else {
                        continue;
                    };
                    let Some(lon) = fields.next().and_then(|value| value.parse().ok()) else {
                        continue;
                    };
                    let at = fields.next().and_then(|value| value.parse::<u64>().ok());
                    let temp = fields.next().and_then(|value| value.parse::<f64>().ok());
                    let code = fields.next().and_then(|value| value.parse::<u8>().ok());
                    let forecast = match (at, temp, code) {
                        (Some(at), Some(temp), Some(code)) => {
                            let mut days = Vec::new();
                            while let (Some(label), Some(high), Some(low), Some(code)) = (
                                fields.next(),
                                fields.next().and_then(|value| value.parse::<f64>().ok()),
                                fields.next().and_then(|value| value.parse::<f64>().ok()),
                                fields.next().and_then(|value| value.parse::<u8>().ok()),
                            ) {
                                days.push(Day {
                                    label: label.to_string(),
                                    high,
                                    low,
                                    code,
                                });
                            }
                            Some(Forecast {
                                at,
                                temp,
                                code,
                                days,
                            })
                        }
                        _ => None,
                    };
                    self.places.push(Place {
                        name: name.to_string(),
                        lat,
                        lon,
                        forecast,
                    });
                }
                Some("todo") => {
                    let done = fields.next().is_some_and(|value| value == "1");
                    let Some(text) = fields.next() else { continue };
                    if !text.trim().is_empty() {
                        self.todos.push(TodoItem {
                            done,
                            text: text.to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        if self.selected >= self.places.len() {
            self.selected = self.places.len().saturating_sub(1);
        }
    }

    fn fetch(&mut self, context: &mut Context, url: String, pending: Pending) {
        if self.task.is_some() {
            return;
        }
        if let Some(task) = context.spawn(Task::Fetch {
            url,
            offset: 0,
            max_bytes: MAX_FETCH_BYTES,
            credential: None,
            headers: Vec::new(),
        }) {
            self.task = Some((pending, task));
        } else {
            self.note = Some((
                true,
                "Glance cannot reach the network, so there is no weather.".to_string(),
            ));
        }
    }

    /// Fetches the weather for the place on screen.
    ///
    /// With no place set up there is nothing to fetch and nothing is asked: the
    /// reader's network address goes to a location service only when its owner
    /// has asked for the city to be found, on [`Glance::asking_screen`]. A
    /// sleeping reader that came online in the night must not announce where it
    /// is because a forecast went stale.
    fn refresh(&mut self, context: &mut Context) {
        if self.task.is_some() || self.places.is_empty() {
            return;
        }
        if self.selected >= self.places.len() {
            self.selected = self.places.len() - 1;
        }
        let url = forecast_url(&self.places[self.selected]);
        self.fetch(context, url, Pending::Forecast(self.selected));
    }

    fn stale(&self) -> bool {
        let now = now_seconds();
        match self
            .places
            .get(self.selected)
            .and_then(|place| place.forecast.as_ref())
        {
            Some(forecast) => now.saturating_sub(forecast.at) > FRESH_SECONDS,
            None => true,
        }
    }

    fn search(&mut self, context: &mut Context, query: &str) {
        let query = query.trim();
        if query.is_empty() {
            self.note = None;
            return;
        }
        self.note = Some((false, format!("Looking for \u{201c}{query}\u{201d}.")));
        let url = search_url(query);
        self.fetch(context, url, Pending::Search);
    }

    fn add_place(&mut self, context: &mut Context, place: Place) {
        self.found.clear();
        if self.places.len() >= MAX_PLACES
            && !self.places.iter().any(|known| known.name == place.name)
        {
            self.note = Some((
                true,
                format!("Glance keeps {MAX_PLACES} places. Remove one first."),
            ));
            return;
        }
        if let Some(index) = self
            .places
            .iter()
            .position(|known| known.name == place.name)
        {
            self.selected = index;
        } else {
            self.places.push(place);
            self.selected = self.places.len() - 1;
        }
        self.note = None;
        self.save(context);
        self.refresh(context);
    }

    fn received(&mut self, context: &mut Context, pending: Pending, text: &str) {
        match pending {
            Pending::Ip => match parse_ip_place(text) {
                Some(place) => {
                    let name = place.name.clone();
                    self.places.push(place);
                    self.selected = self.places.len() - 1;
                    self.note = Some((false, format!("Weather is for {name}.")));
                    self.save(context);
                    self.refresh(context);
                }
                None => {
                    self.note = Some((
                        true,
                        "Could not tell where the reader is. Add a place.".to_string(),
                    ));
                }
            },
            Pending::Search => {
                self.found = parse_places(text);
                if self.found.is_empty() {
                    self.note = Some((true, "No place goes by that name.".to_string()));
                } else if self.found.len() == 1 {
                    let place = self.found[0].clone();
                    self.add_place(context, place);
                } else {
                    self.note = None;
                }
            }
            Pending::Forecast(index) => match parse_forecast(text, now_seconds()) {
                Some(forecast) => {
                    if let Some(place) = self.places.get_mut(index) {
                        place.forecast = Some(forecast);
                    }
                    self.note = None;
                    self.save(context);
                }
                None => {
                    self.note = Some((
                        true,
                        "The forecast came back in a shape Glance does not know.".to_string(),
                    ));
                }
            },
        }
    }
}

impl KoboApp for Glance {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(STATE);
        context.device().read_now();
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let StoreResult::Loaded { key: stored, value } = result {
            if stored == STATE || key == STATE {
                if let Some(bytes) = value {
                    self.decode(&String::from_utf8_lossy(&bytes));
                }
                self.loaded = true;
                if self.stale() {
                    self.refresh(context);
                }
                self.show(context);
            }
        }
    }

    fn on_foreground(&mut self, context: &mut Context) {
        context.device().read_now();
        if self.loaded && self.stale() {
            self.refresh(context);
        }
        self.show(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.on_foreground(context);
    }

    fn on_suspend(&mut self, context: &mut Context) {
        // The whole point of this application: the panel keeps Glance rather
        // than the cover it would otherwise fall back to. What it keeps is
        // drawn for sleeping rather than left as the screen the reader was
        // using, which would hold a top bar, its buttons and a status band
        // whose clock stops the moment the reader does.
        context.set_screen(self.sleeping_panel());
        context.sleep_screen();
        self.save(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if !matches!(request, DeviceRequest::ReadNow) {
            return;
        }
        match result {
            DeviceResult::ReadingNow(reading) => {
                self.reading = Some(Reading {
                    title: reading.title,
                    author: reading.author,
                    percent: reading.percent,
                });
            }
            _ => {
                self.reading = None;
            }
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let Some((pending, asked)) = self.task.take() else {
            return;
        };
        if asked != task {
            self.task = Some((pending, asked));
            return;
        }
        match outcome {
            TaskOutcome::Completed(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                self.received(context, pending, &text);
            }
            TaskOutcome::Failed(error) => {
                self.note = Some((
                    true,
                    format!(
                        "{}. The weather will come back with the network.",
                        problem(error)
                    ),
                ));
            }
            TaskOutcome::Cancelled => {}
        }
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if (self.typing.is_some() || self.over.is_some() || !self.found.is_empty())
            && action == ActionId::BACK
        {
            self.typing = None;
            self.over = None;
            self.found.clear();
            self.show(context);
            return;
        }
        if let Some(event) = self.places_entry.handle(action) {
            self.typing = Some(Purpose::Place);
            self.over = None;
            match event {
                Typing::Submitted(query) => {
                    self.typing = None;
                    self.search(context, &query);
                }
                Typing::Cancelled => self.typing = None,
                Typing::Changed | Typing::Saved | Typing::Refused(_) => {}
            }
            self.show(context);
            return;
        }
        if let Some(event) = self.todo_entry.handle(action) {
            self.typing = Some(Purpose::Todo);
            self.over = None;
            match event {
                Typing::Submitted(text) => {
                    self.typing = None;
                    let text = clean(&text);
                    if !text.is_empty() {
                        self.todos.push(TodoItem { done: false, text });
                        self.note = None;
                        self.save(context);
                    }
                }
                Typing::Cancelled => self.typing = None,
                Typing::Changed | Typing::Saved | Typing::Refused(_) => {}
            }
            self.show(context);
            return;
        }
        self.panel_action(context, action);
    }
}

impl Glance {
    /// The panel's own controls, once the keyboards have had their turn.
    fn panel_action(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("add") {
            self.over = Some(Over::Menu);
            self.show(context);
            return;
        }
        if action == action_id("places") {
            self.over = Some(Over::Places);
            self.show(context);
            return;
        }
        if action == action_id("find-city") {
            self.over = Some(Over::Asking);
            self.show(context);
            return;
        }
        if action == action_id("find-city-yes") {
            // The owner asked for it, on the screen that says what it sends.
            self.over = None;
            self.note = Some((false, "Asking where the reader is.".to_string()));
            self.fetch(context, IP_URL.to_string(), Pending::Ip);
            self.show(context);
            return;
        }
        if action == action_id("find-city-no") {
            self.over = None;
            self.show(context);
            return;
        }
        if action == action_id("refresh") {
            self.note = None;
            self.refresh(context);
            self.show(context);
            return;
        }
        for index in 0..self.todos.len() {
            if action == action_id(&format!("todo.{index}")) {
                if let Some(todo) = self.todos.get_mut(index) {
                    todo.done = !todo.done;
                }
                self.save(context);
                self.show(context);
                return;
            }
        }
        for index in 0..self.places.len() {
            if action == action_id(&format!("place.{index}")) {
                self.selected = index;
                self.over = None;
                self.save(context);
                if self.stale() {
                    self.refresh(context);
                }
                self.show(context);
                return;
            }
        }
        for index in 0..self.found.len() {
            if action == action_id(&format!("found.{index}")) {
                let place = self.found[index].clone();
                self.add_place(context, place);
                self.show(context);
                return;
            }
        }
    }
}

fn problem(error: TaskError) -> &'static str {
    match error {
        TaskError::Denied => "Glance is not allowed to use the network",
        TaskError::Offline => "There is no connection",
        _ => "The request failed",
    }
}

fn main() -> std::process::ExitCode {
    kobo_sdk::run("glance", Glance::default()).map_or_else(
        |error| {
            eprintln!("glance: {error}");
            std::process::ExitCode::FAILURE
        },
        |()| std::process::ExitCode::SUCCESS,
    )
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;

    fn date(year: u16, month: u8, day: u8) -> Date {
        Date { year, month, day }
    }

    #[test]
    fn a_month_page_starts_on_the_first_weekday_and_picks_out_today() {
        // 10 December 2026 is a Thursday.
        let today = 20_797;
        assert_eq!(weekday_name(today), "Thursday");
        let cells = month_cells(date(2026, 12, 10), today);
        // December 2026 opens on a Tuesday, so one blank precedes the 1st.
        assert_eq!(cells[0].1, "\u{a0}");
        assert_eq!(cells[1].1, "1");
        let picked: Vec<&(String, String, bool)> = cells.iter().filter(|cell| cell.2).collect();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].1, "10");
        assert_eq!(cells.len(), 1 + 31);
    }

    #[test]
    fn a_forecast_keeps_todays_numbers_and_the_three_days_after() {
        let body = r#"{"current":{"temperature_2m":21.4,"weather_code":3},
            "daily":{"time":["2026-12-10","2026-12-11","2026-12-12","2026-12-13"],
            "weather_code":[3,61,0,2],
            "temperature_2m_max":[24.2,23.9,26.0,25.1],
            "temperature_2m_min":[17.1,16.4,15.9,16.2]}}"#;
        let forecast = parse_forecast(body, 100).expect("a forecast");
        assert_eq!(forecast.temp, 21.4);
        assert_eq!(forecast.code, 3);
        assert_eq!(forecast.days.len(), 3);
        assert_eq!(forecast.days[0].label, "11 Dec");
        assert_eq!(forecast.days[0].code, 61);
        assert_eq!(forecast.days[2].high, 25.1);
    }

    #[test]
    fn a_place_search_reads_the_names_a_person_recognises() {
        let body = r#"{"results":[
            {"name":"Bengaluru","admin1":"Karnataka","country":"India","latitude":12.97,"longitude":77.59},
            {"name":"Bengaluru","admin1":"Karnataka","country":"India","latitude":12.9,"longitude":77.6}]}"#;
        let places = parse_places(body);
        assert_eq!(places.len(), 2);
        assert_eq!(places[0].name, "Bengaluru, Karnataka");
        assert_eq!(places[0].lat, 12.97);
    }

    #[test]
    fn what_is_saved_is_what_comes_back() {
        let mut glance = Glance::default();
        glance.places.push(Place {
            name: "Bengaluru, Karnataka".to_string(),
            lat: 12.97,
            lon: 77.59,
            forecast: Some(Forecast {
                at: 1_000,
                temp: 21.4,
                code: 3,
                days: vec![Day {
                    label: "11 Dec".to_string(),
                    high: 23.9,
                    low: 16.4,
                    code: 61,
                }],
            }),
        });
        glance.todos.push(TodoItem {
            done: true,
            text: "Post the letter | and the parcel".to_string(),
        });
        let saved = glance.encode();
        let mut back = Glance::default();
        back.decode(&saved);
        assert_eq!(back.places.len(), 1);
        assert_eq!(back.places[0].name, "Bengaluru, Karnataka");
        assert_eq!(back.places[0].forecast, glance.places[0].forecast);
        assert_eq!(back.todos.len(), 1);
        assert!(back.todos[0].done);
        assert_eq!(back.todos[0].text, "Post the letter   and the parcel");
    }

    fn sample() -> Glance {
        let mut glance = Glance::default();
        glance.places.push(Place {
            name: "Bengaluru, Karnataka".to_string(),
            lat: 12.97,
            lon: 77.59,
            forecast: Some(Forecast {
                at: now_seconds(),
                temp: 24.4,
                code: 2,
                days: vec![
                    Day {
                        label: "11 Dec".to_string(),
                        high: 27.0,
                        low: 17.0,
                        code: 0,
                    },
                    Day {
                        label: "12 Dec".to_string(),
                        high: 26.0,
                        low: 16.0,
                        code: 61,
                    },
                    Day {
                        label: "13 Dec".to_string(),
                        high: 25.0,
                        low: 16.0,
                        code: 3,
                    },
                ],
            }),
        });
        glance.todos = vec![
            TodoItem {
                done: false,
                text: "Send the Cobalt pull request".to_string(),
            },
            TodoItem {
                done: true,
                text: "Post the letter".to_string(),
            },
        ];
        glance.reading = Some(Reading {
            title: "The Sleepwalkers".to_string(),
            author: "Christopher Clark".to_string(),
            percent: 42,
        });
        glance
    }

    #[test]
    fn the_panel_holds_everything_a_sleep_screen_should_with_room_to_tap() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        for book in [true, false] {
            for empty in [false, true] {
                for ticked in [false, true] {
                    for note in [
                        None,
                        Some((false, "Looking for \u{201c}bengaluru\u{201d}.")),
                        Some((
                            true,
                            "The forecast came back in a shape Glance does not know.",
                        )),
                    ] {
                        let mut glance = sample();
                        if !book {
                            glance.reading = None;
                        }
                        if empty {
                            glance.todos.clear();
                        } else {
                            glance.todos[0].done = ticked;
                            glance.todos[0].text = "post the cobalt pull request".to_string();
                        }
                        glance.note = note.map(|(attention, text)| (attention, text.to_string()));
                        let diagnostics = glance
                            .panel()
                            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true));
                        assert!(
                            diagnostics.issues.is_empty(),
                            "book {book}, empty {empty}, ticked {ticked}, note {:?}: {:?}",
                            glance.note,
                            diagnostics.issues
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_panel_gives_up_tomorrow_while_a_banner_is_up() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        let mut glance = sample();
        glance.reading = None;
        glance.todos = vec![TodoItem {
            done: true,
            text: "post the cobalt pull request".to_string(),
        }];
        glance.note = Some((
            false,
            "Looking for \u{201c}springfield\u{201d}.".to_string(),
        ));
        let panel = glance.panel();
        let diagnostics = panel.diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true));
        assert!(diagnostics.issues.is_empty(), "{:?}", diagnostics.issues);
        let with_a_banner = format!(
            "{:?}",
            panel.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(
            with_a_banner.contains("post the cobalt pull request"),
            "the ticked row is drawn whole under the banner"
        );
        assert!(
            !with_a_banner.contains("11 Dec"),
            "tomorrow is what the banner costs"
        );

        glance.note = None;
        let calm = format!(
            "{:?}",
            glance
                .panel()
                .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(
            calm.contains("11 Dec"),
            "with no banner the day ahead is back"
        );
    }

    #[test]
    fn ticking_the_first_of_three_leaves_the_rest_on_the_panel_and_reachable() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        let mut glance = sample();
        glance.reading = None;
        glance.todos = [
            "Post the letter",
            "Water the plants",
            "Send the pull request",
        ]
        .iter()
        .map(|text| TodoItem {
            done: false,
            text: (*text).to_string(),
        })
        .collect();
        let drawn = |glance: &Glance| {
            format!(
                "{:?}",
                glance
                    .panel()
                    .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
            )
        };
        assert!(drawn(&glance).contains("Post the letter"));
        // The owner ticks the first, which used to leave the ticked row as the
        // only one on the panel and the other two out of reach.
        glance.todos[0].done = true;
        let after = drawn(&glance);
        assert!(
            after.contains("Water the plants"),
            "the next task is not on the panel: {after}"
        );
        assert!(
            !after.contains("Post the letter"),
            "the ticked task kept the row: {after}"
        );
        assert!(after.contains("2 left"));
        // Every task is still named by its own action, in the order drawn, so a
        // tap lands on the task it was aimed at.
        assert_eq!(glance.list_order(MAX_TODOS), vec![1]);
        assert_eq!(glance.list_order(3), vec![1, 2, 0]);
        // With everything ticked the completed ones come back to be unticked.
        glance.todos.iter_mut().for_each(|todo| todo.done = true);
        assert_eq!(glance.list_order(2), vec![0, 1]);
        assert!(drawn(&glance).contains("0 left"));
    }

    #[test]
    fn a_sleep_from_the_editor_leaves_no_keyboard_and_no_unfinished_entry() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        let mut glance = sample();
        glance.todo_entry.open_with("call the dentist about the th");
        glance.typing = Some(Purpose::Todo);
        // The editor is what the reader is looking at when the reader sleeps.
        let editor = format!(
            "{:?}",
            glance
                .keyboard_screen()
                .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(
            editor.contains("call the dentist"),
            "the editor test proves nothing if the draft is not on it"
        );
        // What the panel keeps is the glance, and nothing of the entry.
        let sleeping = glance.sleeping_panel();
        let kept = format!(
            "{:?}",
            sleeping.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(
            !kept.contains("call the dentist"),
            "the owner's half-written entry is on the sleeping panel: {kept}"
        );
        for keyboard in ["Add an item", "What is it?", "Add"] {
            assert!(
                !kept.contains(keyboard),
                "{keyboard} is part of the editor, not of a sleeping panel"
            );
        }
        assert!(sleeping
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .issues
            .is_empty());
        // And the draft is still there for the owner when the reader wakes:
        // the entry belongs to the application, and a sleep does not clear it.
        assert_eq!(glance.todo_entry.text(), "call the dentist about the th");
        assert_eq!(glance.typing, Some(Purpose::Todo));
    }

    #[test]
    fn a_long_list_is_counted_rather_than_pushed_off_the_panel() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        let mut glance = sample();
        glance.todos = (0..7)
            .map(|index| TodoItem {
                done: false,
                text: format!("Item {index}"),
            })
            .collect();
        let screen = glance.panel();
        assert!(screen
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .issues
            .is_empty());
        let layout = format!(
            "{:?}",
            screen.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(layout.contains("7 left"), "the count is on the panel");
        assert!(layout.contains("Item 0"), "the first item is on the panel");
        assert!(
            !layout.contains("Item 1"),
            "the rest are counted, not drawn"
        );
    }

    #[test]
    fn a_place_search_result_screen_holds_five_places() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        let mut glance = sample();
        glance.found = (0..MAX_PLACES)
            .map(|index| Place {
                name: format!("Bengaluru {index}, Karnataka"),
                lat: 12.97,
                lon: 77.59,
                forecast: None,
            })
            .collect();
        let diagnostics = glance
            .found_screen()
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true));
        assert!(diagnostics.issues.is_empty(), "{:?}", diagnostics.issues);
    }

    #[test]
    fn the_sleeping_panel_keeps_the_glance_and_gives_up_every_control() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        let glance = sample();
        let sleeping = glance.sleeping_panel();
        assert!(
            sleeping.reading,
            "a sleep screen with a status band freezes the clock on the panel"
        );
        assert!(sleeping
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .issues
            .is_empty());
        let drawn = format!(
            "{:?}",
            sleeping.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        // Everything the glance is for is still there.
        for kept in [
            "Bengaluru, Karnataka",
            "The Sleepwalkers",
            "Send the Cobalt",
        ] {
            assert!(
                drawn.contains(kept),
                "{kept} is missing from the sleep screen"
            );
        }
        // And nothing that belongs to a screen someone is using.
        for gone in ["Refresh", "Add", "Find my city"] {
            assert!(
                !drawn.contains(gone),
                "{gone} is a control on a sleeping panel"
            );
        }
        let awake = format!(
            "{:?}",
            glance
                .panel()
                .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(awake.contains("Refresh"), "the panel lost its own controls");
    }

    #[test]
    fn the_panel_asks_before_the_readers_network_address_is_sent_anywhere() {
        use kobo_ui::{Chrome, CLARA_BW_METRICS};
        // Nothing has been sent by the time the panel is drawn, and the way to
        // send it is an action the owner has to take.
        let glance = Glance::default();
        assert!(
            glance.over.is_none(),
            "the question was up without being asked"
        );
        let panel = format!(
            "{:?}",
            glance
                .panel()
                .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(
            panel.contains("Find my city"),
            "the panel offers no way to find the city"
        );
        // The question says what it sends, and offers a way out.
        let asking = Glance::asking_screen();
        let drawn = format!(
            "{:?}",
            asking.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(drawn.contains("network address"), "{drawn}");
        assert!(drawn.contains("Send it once"), "{drawn}");
        assert!(drawn.contains("Not now"), "{drawn}");
        assert!(asking
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .issues
            .is_empty());
        // A reader with a place set up has nothing to ask about.
        let mut placed = sample();
        placed.selected = 0;
        let placed_panel = format!(
            "{:?}",
            placed
                .panel()
                .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        );
        assert!(
            !placed_panel.contains("Find my city"),
            "a reader with a place was still offered the network"
        );
    }

    #[test]
    fn a_city_name_is_encoded_for_the_search_url() {
        let url = search_url("S\u{e3}o Paulo");
        assert!(url.contains("name=S%C3%A3o%20Paulo"), "{url}");
    }
}
