//! One bounded record: the board in play with its undo steps, the puzzles
//! solved, and every board left part way through.
//!
//! One record rather than one for each puzzle, so choosing another puzzle is a
//! single write that either happened or did not. Only the board in play keeps
//! its undo steps, which is what keeps the record small.
use super::game::{Game, Position, Puzzle};
use crate::grid::{digit_text, digits, CELLS, HISTORY};
use crate::record::{flag, index, notes, notes_text, selected, selected_text, text};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const KEY: &str = "killer";
/// Room for every puzzle begun at once and a full run of undo steps, with
/// half as much again to spare.
pub const LIMIT: usize = 128 * 1024;

fn schema() -> Schema {
    Schema::new("sudoku.killer", 1, LIMIT).expect("fixed schema")
}

fn position_value(position: &Position) -> Value {
    // A board with no notes is the usual one to be left behind, and saying so
    // in no characters saves most of its size.
    let notes = if position.notes.iter().any(|&note| note != 0) {
        notes_text(&position.notes)
    } else {
        String::new()
    };
    ObjectBuilder::new()
        .set("board", digit_text(&position.board))
        .set("notes", notes)
        .set("selected", selected_text(position.selected))
        .set("shown", u32::from(position.shown))
        .build()
}

pub fn encode(game: &Game) -> Result<Vec<u8>, Error> {
    let kept = game
        .kept
        .iter()
        .map(|(puzzle, position)| {
            ObjectBuilder::new()
                .set("puzzle", puzzle.to_string())
                .set("position", position_value(position))
                .build()
        })
        .collect();
    let solved: Vec<String> = game.solved.iter().map(ToString::to_string).collect();
    schema().encode(
        &ObjectBuilder::new()
            .set("puzzle", game.puzzle.to_string())
            .set("position", position_value(&game.position))
            .set("pencil", game.pencil)
            .set("checking", game.checking)
            .set("solved", solved.join(","))
            .set("kept", Value::Array(kept))
            .set(
                "undo",
                Value::Array(game.undo.iter().map(position_value).collect()),
            )
            .build(),
    )
}

fn position(value: &Value) -> Result<Position, Error> {
    let board = digits(text(value, "board")?).ok_or(Error::Corrupt)?;
    let raw = text(value, "notes")?;
    let notes = if raw.is_empty() {
        [0; CELLS]
    } else {
        notes(raw, &board)?
    };
    let selected = selected(text(value, "selected")?)?;
    let shown = value
        .get("shown")
        .and_then(Value::as_i64)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or(Error::Corrupt)?;
    Ok(Position {
        board,
        notes,
        selected,
        shown,
    })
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
            .map(|part| index(part, count))
            .collect(),
    }
}

fn kept(value: &Value, count: usize) -> Result<BTreeMap<usize, Position>, Error> {
    let Some(list) = value.get("kept") else {
        return Ok(BTreeMap::new());
    };
    list.as_array()
        .ok_or(Error::Corrupt)?
        .iter()
        .map(|entry| {
            let puzzle = index(text(entry, "puzzle")?, count)?;
            let left = position(entry.get("position").ok_or(Error::Corrupt)?)?;
            Ok((puzzle, left))
        })
        .collect()
}

pub fn decode(bytes: &[u8], puzzles: &[Puzzle]) -> Result<Game, Error> {
    let value = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let puzzle = index(text(&value, "puzzle")?, puzzles.len())?;
    let steps = value
        .get("undo")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?;
    if steps.len() > HISTORY {
        return Err(Error::Corrupt);
    }
    Ok(Game {
        puzzle,
        position: position(value.get("position").ok_or(Error::Corrupt)?)?,
        undo: steps
            .iter()
            .map(position)
            .collect::<Result<VecDeque<_>, _>>()?,
        pencil: flag(&value, "pencil")?,
        checking: flag(&value, "checking")?,
        solved: solved(&value, puzzles.len())?,
        kept: kept(&value, puzzles.len())?,
    })
}
