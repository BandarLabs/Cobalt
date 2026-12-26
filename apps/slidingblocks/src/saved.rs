//! One bounded record: the puzzle on the board with every slide made in it,
//! the unfinished puzzles set aside, and the best result for each solved one.
use super::game::{Best, Game, Play, PARKED};
use super::puzzles::{slides_read, slides_text, Puzzle};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::BTreeMap;

pub const KEY: &str = "game";
pub const LIMIT: usize = 192 * 1024;

fn schema() -> Schema {
    Schema::new("slidingblocks.game", 1, LIMIT).expect("fixed schema")
}

fn play_value(puzzle: usize, play: &Play) -> ObjectBuilder {
    ObjectBuilder::new()
        .set("puzzle", puzzle.to_string())
        .set(
            "slides",
            slides_text(play.slides.iter().map(|slide| (slide.block, slide.to))),
        )
        .set("hints", play.hints.to_string())
}

/// Writes the game, giving up the oldest set aside puzzles if a record would
/// otherwise pass its bound. The one being played is never given up.
pub fn encode(game: &Game, puzzles: &[Puzzle]) -> Result<Vec<u8>, Error> {
    let solved: Vec<String> = game
        .solved
        .iter()
        .map(|(puzzle, best)| match best {
            Some(moves) => format!("{puzzle}={moves}"),
            None => format!("{puzzle}=shown"),
        })
        .collect();
    let mut parked = game.parked.as_slice();
    loop {
        let record = schema().encode(
            &play_value(game.puzzle, &game.play)
                .set("board", puzzles[game.puzzle].text)
                .set("solved", solved.join(" "))
                .set(
                    "parked",
                    Value::Array(
                        parked
                            .iter()
                            .map(|(puzzle, play)| play_value(*puzzle, play).build())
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

fn number(value: &Value, key: &str) -> Option<usize> {
    value.get(key)?.as_str()?.parse().ok()
}

fn play(value: &Value, puzzles: &[Puzzle]) -> Option<(usize, super::puzzles::Board, Play)> {
    let puzzle = number(value, "puzzle")?;
    let slides = slides_read(value.get("slides")?.as_str()?)?;
    let (board, play) = Play::replay(puzzles.get(puzzle)?, &slides, number(value, "hints")?)?;
    Some((puzzle, board, play))
}

fn solved(text: &str, puzzles: &[Puzzle]) -> Option<BTreeMap<usize, Best>> {
    text.split_whitespace()
        .map(|entry| {
            let (puzzle, best) = entry.split_once('=')?;
            let puzzle: usize = puzzle.parse().ok()?;
            let fewest = puzzles.get(puzzle)?.fewest;
            let best = match best {
                "shown" => None,
                moves => Some(moves.parse().ok().filter(|moves| *moves >= fewest)?),
            };
            Some((puzzle, best))
        })
        .collect()
}

/// Reads a record back, playing every slide again by the rules.
///
/// Damage to the puzzle on the board or to the results refuses the record, so
/// that the owner is told. A set aside puzzle that cannot be read is dropped
/// on its own: refusing the rest for it would hide more than it saves.
pub fn decode(bytes: &[u8], puzzles: &[Puzzle]) -> Result<Game, Error> {
    let value = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let (puzzle, board, now) = play(&value, puzzles).ok_or(Error::Corrupt)?;
    if value.get("board").and_then(Value::as_str) != Some(puzzles[puzzle].text) {
        return Err(Error::Corrupt);
    }
    let results = value
        .get("solved")
        .and_then(Value::as_str)
        .and_then(|text| solved(text, puzzles))
        .ok_or(Error::Corrupt)?;
    let mut parked: Vec<(usize, Play)> = Vec::new();
    let entries = value.get("parked").and_then(Value::as_array);
    for entry in entries.into_iter().flatten().take(PARKED) {
        if let Some((other, _, kept)) = play(entry, puzzles) {
            if other != puzzle && parked.iter().all(|(seen, _)| *seen != other) {
                parked.push((other, kept));
            }
        }
    }
    Ok(Game {
        puzzle,
        board,
        play: now,
        solved: results,
        parked,
        before: None,
    })
}
