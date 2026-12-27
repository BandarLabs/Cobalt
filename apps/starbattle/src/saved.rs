//! One bounded record: the board in play with its undo steps, the puzzles
//! solved, and every board left part way through.
//!
//! One record rather than one for each puzzle, so choosing another puzzle is a
//! single write that either happened or did not. Only the board in play keeps
//! its undo steps, which is what keeps the record small.
use crate::game::{holds, one, Game, Position, Puzzle, Tool, HISTORY};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const KEY: &str = "game";
/// Room for every puzzle begun at once and a full run of undo steps, with
/// half as much again to spare.
pub const LIMIT: usize = 64 * 1024;

fn schema() -> Schema {
    Schema::new("starbattle.game", 1, LIMIT).expect("fixed schema")
}

/// The marks as one character a square, in reading order: a star, a dot, or a
/// dash for a square with nothing on it.
fn position_value(position: &Position, puzzle: &Puzzle) -> Value {
    let marks: String = (0..puzzle.squares())
        .map(|cell| {
            if holds(position.stars, cell) {
                '*'
            } else if holds(position.dots, cell) {
                '.'
            } else {
                '-'
            }
        })
        .collect();
    ObjectBuilder::new()
        .set("marks", marks)
        .set("shown", u32::from(position.shown))
        .build()
}

pub fn encode(game: &Game, puzzles: &[Puzzle]) -> Result<Vec<u8>, Error> {
    let kept = game
        .kept
        .iter()
        .map(|(&index, position)| {
            ObjectBuilder::new()
                .set("puzzle", index.to_string())
                .set("position", position_value(position, &puzzles[index]))
                .build()
        })
        .collect();
    let solved: Vec<String> = game.solved.iter().map(ToString::to_string).collect();
    let puzzle = &puzzles[game.puzzle];
    schema().encode(
        &ObjectBuilder::new()
            .set("puzzle", game.puzzle.to_string())
            .set("position", position_value(&game.position, puzzle))
            .set("dotting", game.tool == Tool::Dot)
            .set("checking", game.checking)
            .set("auto", game.dotting)
            .set("plain", game.plain)
            .set("solved", solved.join(","))
            .set("kept", Value::Array(kept))
            .set(
                "undo",
                Value::Array(
                    game.undo
                        .iter()
                        .map(|position| position_value(position, puzzle))
                        .collect(),
                ),
            )
            .build(),
    )
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Error> {
    value.get(key).and_then(Value::as_str).ok_or(Error::Corrupt)
}

fn number(value: &str, count: usize) -> Result<usize, Error> {
    value
        .parse::<usize>()
        .ok()
        .filter(|&n| n < count)
        .ok_or(Error::Corrupt)
}

fn position(value: &Value, puzzle: &Puzzle) -> Result<Position, Error> {
    let marks = text(value, "marks")?;
    if marks.len() != puzzle.squares() {
        return Err(Error::Corrupt);
    }
    let mut position = Position {
        shown: value
            .get("shown")
            .and_then(Value::as_i64)
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(Error::Corrupt)?,
        ..Position::default()
    };
    for (cell, mark) in marks.bytes().enumerate() {
        match mark {
            b'*' => position.stars |= one(cell),
            b'.' => position.dots |= one(cell),
            b'-' => {}
            _ => return Err(Error::Corrupt),
        }
    }
    Ok(position)
}

/// The puzzles solved. Missing means none, so a record written before the
/// list was kept still opens.
fn solved(value: &Value, count: usize) -> Result<BTreeSet<usize>, Error> {
    match value.get("solved") {
        None => Ok(BTreeSet::new()),
        Some(list) => list
            .as_str()
            .ok_or(Error::Corrupt)?
            .split(',')
            .filter(|part| !part.is_empty())
            .map(|part| number(part, count))
            .collect(),
    }
}

fn kept(value: &Value, puzzles: &[Puzzle]) -> Result<BTreeMap<usize, Position>, Error> {
    let Some(list) = value.get("kept") else {
        return Ok(BTreeMap::new());
    };
    list.as_array()
        .ok_or(Error::Corrupt)?
        .iter()
        .map(|entry| {
            let index = number(text(entry, "puzzle")?, puzzles.len())?;
            let left = entry.get("position").ok_or(Error::Corrupt)?;
            Ok((index, position(left, &puzzles[index])?))
        })
        .collect()
}

pub fn decode(bytes: &[u8], puzzles: &[Puzzle]) -> Result<Game, Error> {
    let value = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let index = number(text(&value, "puzzle")?, puzzles.len())?;
    let puzzle = &puzzles[index];
    let steps = value
        .get("undo")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?;
    if steps.len() > HISTORY {
        return Err(Error::Corrupt);
    }
    let flag = |key| {
        value
            .get(key)
            .and_then(Value::as_bool)
            .ok_or(Error::Corrupt)
    };
    // Records from before these two settings had neither, and an older app
    // passes over them.
    let setting = |key| value.get(key).and_then(Value::as_bool).unwrap_or(false);
    Ok(Game {
        puzzle: index,
        position: position(value.get("position").ok_or(Error::Corrupt)?, puzzle)?,
        undo: steps
            .iter()
            .map(|step| position(step, puzzle))
            .collect::<Result<VecDeque<_>, _>>()?,
        tool: if flag("dotting")? {
            Tool::Dot
        } else {
            Tool::Star
        },
        checking: flag("checking")?,
        dotting: setting("auto"),
        plain: setting("plain"),
        solved: solved(&value, puzzles.len())?,
        kept: kept(&value, puzzles)?,
    })
}
