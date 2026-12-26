//! What is written down, and how it is read back.
//!
//! Three records: how the owner likes the clock, the game on it, and the
//! games that are over. A record that cannot be read is treated as missing.
//! A game is only taken back when every number in it is one a game can have.

use crate::face::{Kind, Layout};
use crate::game::{Event, Game};
use crate::presets::{self, Clock, Group};
use crate::timing::{Control, Method, Player, Stage};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Schema, MAX_RECORD_BYTES};

pub const SETTINGS: &str = "settings";
pub const GAME: &str = "game";
pub const GAMES: &str = "games";

/// The most clocks of their own an owner can have, a page of them.
pub const MOST_OWN: usize = 9;
pub const MOST_GAMES: usize = 30;
pub const LONGEST_NAME: usize = 24;
/// The longest main time a clock can have, ten hours.
pub const MOST_TIME: u64 = 36_000_000;

/// How often the running time is shown again while there is plenty of it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Pace {
    Second,
    #[default]
    TenSeconds,
    Minute,
}

impl Pace {
    pub const fn step(self) -> u64 {
        match self {
            Self::Second => 1_000,
            Self::TenSeconds => 10_000,
            Self::Minute => 60_000,
        }
    }
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a switch on the settings page"
)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settings {
    pub layout: Layout,
    pub kind: Kind,
    pub pace: Pace,
    /// A fallen flag stops both clocks.
    pub freeze: bool,
    /// The time left at which a half is marked, or zero for never.
    pub warn: u64,
    pub moves: bool,
    /// The whole half turns black while its clock runs.
    pub whole: bool,
    /// Page buttons press the clock.
    pub buttons: bool,
    /// White has the right half, or the lower one.
    pub white_second: bool,
    /// The names of White and of Black, empty when none was given.
    pub names: [String; 2],
    pub own: Vec<Clock>,
    pub group: Group,
    /// The clock chosen in each group.
    pub chosen: [usize; 3],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            layout: Layout::default(),
            kind: Kind::default(),
            pace: Pace::default(),
            freeze: true,
            warn: 60_000,
            moves: true,
            whole: false,
            buttons: false,
            white_second: false,
            names: [String::new(), String::new()],
            own: presets::examples(),
            group: Group::Chess,
            chosen: [4, 1, 0],
        }
    }
}

impl Settings {
    pub fn name(&self, player: Player) -> &str {
        let name = &self.names[player.index()];
        if name.is_empty() {
            player.word()
        } else {
            name
        }
    }
}

/// Who won.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Outcome {
    Won(Player),
    Draw,
    #[default]
    None,
}

/// A game with what was agreed about it.
#[derive(Clone, Debug)]
pub struct Record {
    pub clock: Clock,
    pub names: [String; 2],
    pub game: Game,
    pub outcome: Outcome,
    /// The outcome was settled by a flag and not chosen by hand.
    pub by_flag: bool,
    /// When it was last on the clock, in milliseconds since 1970.
    pub when: Option<u64>,
    /// Whether the clock was running when this was written.
    pub running: bool,
}

impl Record {
    pub fn name(&self, player: Player) -> &str {
        let name = &self.names[player.index()];
        if name.is_empty() {
            player.word()
        } else {
            name
        }
    }
}

fn number(ms: u64) -> Value {
    Value::from(u32::try_from(ms).unwrap_or(u32::MAX))
}

fn count(many: usize) -> Value {
    Value::from(u32::try_from(many).unwrap_or(u32::MAX))
}

fn whole(value: &Value, key: &str) -> Option<u64> {
    u64::try_from(value.get(key)?.as_i64()?).ok()
}

fn small(value: &Value, key: &str) -> Option<u32> {
    u32::try_from(whole(value, key)?).ok()
}

fn flag(value: &Value, key: &str) -> Option<bool> {
    value.get(key)?.as_bool()
}

fn text(value: &Value, key: &str) -> Option<String> {
    Some(short_name(value.get(key)?.as_str()?))
}

/// A name as it is kept: one line, no longer than the clock has room for.
pub fn short_name(typed: &str) -> String {
    let line: String = typed
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    line.trim().chars().take(LONGEST_NAME).collect()
}

const fn letter(player: Player) -> &'static str {
    match player {
        Player::White => "w",
        Player::Black => "b",
    }
}

fn player(value: &Value, key: &str) -> Option<Player> {
    match value.get(key)?.as_str()? {
        "w" => Some(Player::White),
        "b" => Some(Player::Black),
        _ => None,
    }
}

fn clock_value(clock: &Clock) -> Value {
    let Control {
        time,
        method,
        stages,
    } = &clock.control;
    let (kind, a, b) = match *method {
        Method::Increment(bonus) => ("increment", bonus, 0),
        Method::Delay(wait) => ("delay", wait, 0),
        Method::Bronstein(wait) => ("bronstein", wait, 0),
        Method::Hourglass => ("hourglass", 0, 0),
        Method::Byoyomi { periods, period } => ("byoyomi", period, u64::from(periods)),
        Method::Canadian { stones, time } => ("canadian", time, u64::from(stones)),
    };
    let stages: Vec<Value> = stages
        .iter()
        .map(|stage| {
            ObjectBuilder::new()
                .set("after", stage.after)
                .set("add", number(stage.add))
                .build()
        })
        .collect();
    ObjectBuilder::new()
        .set("name", clock.name.as_str())
        .set("white", number(time[0]))
        .set("black", number(time[1]))
        .set("method", kind)
        .set("each", number(a))
        .set("many", number(b))
        .set("stages", stages)
        .set("first", letter(clock.first))
        .build()
}

fn clock_from(value: &Value) -> Option<Clock> {
    let time = [whole(value, "white")?, whole(value, "black")?];
    let (each, many) = (whole(value, "each")?, small(value, "many")?);
    let in_reach = |ms: u64| (1_000..=MOST_TIME).contains(&ms);
    let method = match value.get("method")?.as_str()? {
        "increment" => Method::Increment(each),
        "delay" => Method::Delay(each),
        "bronstein" => Method::Bronstein(each),
        "hourglass" => Method::Hourglass,
        "byoyomi" if in_reach(each) && (1..=99).contains(&many) => Method::Byoyomi {
            periods: many,
            period: each,
        },
        "canadian" if in_reach(each) && (1..=99).contains(&many) => Method::Canadian {
            stones: many,
            time: each,
        },
        _ => return None,
    };
    let stages: Option<Vec<Stage>> = value
        .get("stages")?
        .as_array()?
        .iter()
        .take(3)
        .map(|stage| {
            Some(Stage {
                after: small(stage, "after")?,
                add: whole(stage, "add").filter(|add| *add <= MOST_TIME)?,
            })
        })
        .collect();
    if !time.iter().all(|ms| in_reach(*ms)) || each > MOST_TIME {
        return None;
    }
    Some(Clock {
        name: text(value, "name")?,
        control: Control {
            time,
            method,
            stages: stages?,
        },
        first: player(value, "first")?,
    })
}

/// The presses as one line: a number for each turn, and a letter before a
/// correction.
fn events_line(events: &[Event]) -> String {
    let words: Vec<String> = events
        .iter()
        .map(|event| match event {
            Event::Press(spent) => spent.to_string(),
            Event::Adjust(player, by) => format!("{}{by}", letter(*player)),
        })
        .collect();
    words.join(" ")
}

fn events_from(line: &str) -> Option<Vec<Event>> {
    line.split_whitespace()
        .map(|word| {
            Some(match word.as_bytes().first()? {
                b'w' => Event::Adjust(Player::White, word[1..].parse().ok()?),
                b'b' => Event::Adjust(Player::Black, word[1..].parse().ok()?),
                _ => Event::Press(word.parse().ok()?),
            })
        })
        .collect()
}

fn names_value(names: &[String; 2]) -> Value {
    Value::from(
        names
            .iter()
            .map(|name| Value::from(name.as_str()))
            .collect::<Vec<_>>(),
    )
}

fn names_from(value: &Value) -> Option<[String; 2]> {
    let name = |at: usize| Some(short_name(value.get("names")?.index(at)?.as_str()?));
    Some([name(0)?, name(1)?])
}

/// `now` is needed because a running clock is written as it stands then.
fn record_value(record: &Record, now: u64) -> Value {
    let game = &record.game;
    let when = record.when.map_or(Value::Null, |when| {
        // Seconds, which a JSON number holds without rounding.
        Value::from(u32::try_from(when / 1_000).unwrap_or(u32::MAX))
    });
    ObjectBuilder::new()
        .set("clock", clock_value(&record.clock))
        .set("names", names_value(&record.names))
        .set("freeze", game.freezes())
        .set("started", game.started())
        .set("running", game.running())
        .set("spent", number(game.spent(now)))
        .set("turns", events_line(game.events()))
        .set(
            "outcome",
            match record.outcome {
                Outcome::Won(player) => letter(player),
                Outcome::Draw => "draw",
                Outcome::None => "none",
            },
        )
        .set("by_flag", record.by_flag)
        .set("when", when)
        .build()
}

fn record_from(value: &Value) -> Option<Record> {
    let clock = clock_from(value.get("clock")?)?;
    let game = Game::restored(
        clock.control.clone(),
        clock.first,
        flag(value, "freeze")?,
        events_from(value.get("turns")?.as_str()?)?,
        flag(value, "started")?,
        whole(value, "spent")?,
    )?;
    Some(Record {
        clock,
        names: names_from(value)?,
        game,
        outcome: match value.get("outcome")?.as_str()? {
            "w" => Outcome::Won(Player::White),
            "b" => Outcome::Won(Player::Black),
            "draw" => Outcome::Draw,
            _ => Outcome::None,
        },
        by_flag: flag(value, "by_flag")?,
        when: whole(value, "when").map(|seconds| seconds * 1_000),
        running: flag(value, "running")?,
    })
}

fn sealed(name: &str, payload: &Value) -> Option<Vec<u8>> {
    let schema = Schema::new(&format!("chessclock.{name}"), 1, MAX_RECORD_BYTES).ok()?;
    schema.encode(payload).ok()
}

fn opened(name: &str, bytes: Option<&[u8]>) -> Option<Value> {
    let schema = Schema::new(&format!("chessclock.{name}"), 1, MAX_RECORD_BYTES).ok()?;
    let restored = schema.restore(bytes, |_, value| Ok(value)).ok()??;
    Some(restored.payload)
}

pub fn write_game(record: Option<&Record>, now: u64) -> Option<Vec<u8>> {
    let payload = record.map_or(Value::Null, |record| record_value(record, now));
    sealed(GAME, &ObjectBuilder::new().set("game", payload).build())
}

pub fn read_game(bytes: Option<&[u8]>) -> Option<Record> {
    record_from(opened(GAME, bytes)?.get("game")?)
}

/// Writes the games that are over, newest first, and leaves out the oldest
/// when together they are more than one record can hold.
pub fn write_games(games: &[Record]) -> Option<Vec<u8>> {
    let mut values: Vec<Value> = games.iter().map(|game| record_value(game, 0)).collect();
    loop {
        let payload = ObjectBuilder::new().set("games", values.clone()).build();
        if let Some(bytes) = sealed(GAMES, &payload) {
            return Some(bytes);
        }
        values.pop()?;
    }
}

/// A game that cannot be read is left out, and the others stay.
pub fn read_games(bytes: Option<&[u8]>) -> Vec<Record> {
    let Some(payload) = opened(GAMES, bytes) else {
        return Vec::new();
    };
    payload
        .get("games")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(record_from)
        .take(MOST_GAMES)
        .collect()
}

pub fn write_settings(settings: &Settings) -> Option<Vec<u8>> {
    let payload = ObjectBuilder::new()
        .set(
            "layout",
            match settings.layout {
                Layout::Between => "between",
                Layout::Beside => "beside",
                Layout::Above => "above",
            },
        )
        .set("dials", settings.kind == Kind::Dials)
        .set("pace", number(settings.pace.step()))
        .set("freeze", settings.freeze)
        .set("warn", number(settings.warn))
        .set("moves", settings.moves)
        .set("whole", settings.whole)
        .set("buttons", settings.buttons)
        .set("white_second", settings.white_second)
        .set("names", names_value(&settings.names))
        .set(
            "own",
            settings.own.iter().map(clock_value).collect::<Vec<_>>(),
        )
        .set(
            "group",
            match settings.group {
                Group::Chess => "chess",
                Group::Go => "go",
                Group::Own => "own",
            },
        )
        .set("chosen", settings.chosen.map(count).to_vec())
        .build();
    sealed(SETTINGS, &payload)
}

/// Each setting is read by itself, so one that is damaged falls back to how
/// it was at first and takes nothing else with it.
pub fn read_settings(bytes: Option<&[u8]>) -> Settings {
    let mut settings = Settings::default();
    let Some(value) = opened(SETTINGS, bytes) else {
        return settings;
    };
    let word = |key: &str| value.get(key).and_then(Value::as_str);
    settings.layout = match word("layout") {
        Some("beside") => Layout::Beside,
        Some("above") => Layout::Above,
        _ => Layout::Between,
    };
    if flag(&value, "dials") == Some(true) {
        settings.kind = Kind::Dials;
    }
    settings.pace = match whole(&value, "pace") {
        Some(1_000) => Pace::Second,
        Some(60_000) => Pace::Minute,
        _ => Pace::TenSeconds,
    };
    for (key, slot) in [
        ("freeze", &mut settings.freeze),
        ("moves", &mut settings.moves),
        ("whole", &mut settings.whole),
        ("buttons", &mut settings.buttons),
        ("white_second", &mut settings.white_second),
    ] {
        *slot = flag(&value, key).unwrap_or(*slot);
    }
    if let Some(warn) = whole(&value, "warn").filter(|warn| *warn <= MOST_TIME) {
        settings.warn = warn;
    }
    if let Some(names) = names_from(&value) {
        settings.names = names;
    }
    if let Some(own) = value.get("own").and_then(Value::as_array) {
        settings.own = own.iter().filter_map(clock_from).take(MOST_OWN).collect();
    }
    settings.group = match word("group") {
        Some("go") => Group::Go,
        Some("own") => Group::Own,
        _ => Group::Chess,
    };
    for (at, slot) in settings.chosen.iter_mut().enumerate() {
        let kept = value
            .get("chosen")
            .and_then(|chosen| chosen.index(at)?.as_i64())
            .and_then(|kept| usize::try_from(kept).ok());
        *slot = kept.unwrap_or(*slot);
    }
    settings
}
