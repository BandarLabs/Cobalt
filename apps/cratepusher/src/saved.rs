//! One bounded record: the level on the floor with every turn made in it, the
//! unfinished levels set aside, and the best result for each solved one.
use super::game::{Best, Game, Play, PARKED};
use super::levels::Level;
use super::yard::Yard;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::BTreeMap;

pub const KEY: &str = "game";
pub const LIMIT: usize = 192 * 1024;

fn schema() -> Schema {
    Schema::new("cratepusher.game", 1, LIMIT).expect("fixed schema")
}

fn play_value(level: &Level, play: &Play) -> ObjectBuilder {
    ObjectBuilder::new()
        .set("level", level.key)
        .set("turns", play.turns.join(" "))
        .set("shown", play.shown)
}

/// Writes the game, giving up the oldest set aside levels if a record would
/// otherwise pass its bound. The one being played is never given up.
pub fn encode(game: &Game, levels: &[Level]) -> Result<Vec<u8>, Error> {
    let solved: Vec<String> = game
        .solved
        .iter()
        .map(|(key, best)| match best {
            Some(pushes) => format!("{key}={pushes}"),
            None => format!("{key}=shown"),
        })
        .collect();
    let mut parked = game.parked.as_slice();
    loop {
        let record = schema().encode(
            &play_value(&levels[game.level], &game.play)
                .set("solved", solved.join(" "))
                .set(
                    "parked",
                    Value::Array(
                        parked
                            .iter()
                            .map(|(level, play)| play_value(&levels[*level], play).build())
                            .collect(),
                    ),
                )
                .build(),
        );
        match (record, parked.split_first()) {
            (Err(Error::TooLarge), Some((_, rest))) => parked = rest,
            (record, _) => return record,
        }
    }
}

fn play(value: &Value, levels: &[Level]) -> Option<(usize, Yard, Play)> {
    let key = value.get("level")?.as_str()?;
    let level = levels.iter().position(|level| level.key == key)?;
    let turns = value.get("turns")?.as_str()?;
    let turns = turns.split_whitespace().map(str::to_owned).collect();
    let (yard, play) = Play::replay(&levels[level], turns, value.get("shown")?.as_bool()?)?;
    Some((level, yard, play))
}

/// Results for a level this version does not have are kept as they are: they
/// cost a few bytes, and a later version may have the level again.
fn solved(text: &str) -> Option<BTreeMap<String, Best>> {
    text.split_whitespace()
        .map(|entry| {
            let (key, best) = entry.split_once('=')?;
            let best = match best {
                "shown" => None,
                pushes => Some(pushes.parse().ok()?),
            };
            Some((key.to_owned(), best))
        })
        .collect()
}

/// Reads a record back, playing every turn again by the rules.
///
/// Damage to the level on the floor or to the results refuses the record, so
/// that the owner is told. A set aside level that cannot be read is dropped on
/// its own: refusing the rest for it would hide more than it saves.
pub fn decode(bytes: &[u8], levels: &[Level]) -> Result<Game, Error> {
    let value = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let (level, yard, now) = play(&value, levels).ok_or(Error::Corrupt)?;
    let results = value
        .get("solved")
        .and_then(Value::as_str)
        .and_then(solved)
        .ok_or(Error::Corrupt)?;
    let mut parked: Vec<(usize, Play)> = Vec::new();
    let entries = value.get("parked").and_then(Value::as_array);
    for entry in entries.into_iter().flatten().take(PARKED) {
        if let Some((other, _, kept)) = play(entry, levels) {
            if other != level && parked.iter().all(|(seen, _)| *seen != other) {
                parked.push((other, kept));
            }
        }
    }
    Ok(Game {
        level,
        yard,
        play: now,
        solved: results,
        parked,
        before: None,
    })
}
