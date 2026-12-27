//! One bounded record keeps puzzle identity, marks, settings and 64 undo steps.
use super::game::{Game, Position, Puzzle};
use crate::grid::{digit_text, digits, Level, CELLS, HISTORY};
use crate::record::{flag, notes, notes_text, selected, selected_text, text};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::VecDeque;
pub const KEY: &str = "game";
pub const LIMIT: usize = 48 * 1024;
fn schema() -> Schema {
    Schema::new("sudoku.game", 1, LIMIT).expect("fixed schema")
}
fn position_value(position: &Position) -> Value {
    ObjectBuilder::new()
        .set("board", digit_text(&position.board))
        .set("notes", notes_text(&position.notes))
        .set("selected", selected_text(position.selected))
        .set("hints", u32::from(position.hints))
        .build()
}
pub fn encode(game: &Game, puzzles: &[Puzzle]) -> Result<Vec<u8>, Error> {
    schema().encode(
        &ObjectBuilder::new()
            .set("puzzle", game.puzzle.to_string())
            .set("clues", digit_text(&puzzles[game.puzzle].clues))
            .set("position", position_value(&game.position))
            .set("pencil", game.pencil)
            .set("checking", game.checking)
            .set("landscape", game.landscape)
            .set("recent", recent_value(game))
            .set(
                "undo",
                Value::Array(game.undo.iter().map(position_value).collect()),
            )
            .build(),
    )
}
fn recent_value(game: &Game) -> Value {
    Level::ALL
        .into_iter()
        .zip(game.recent)
        .filter_map(|(level, last)| Some((level, last?)))
        .fold(ObjectBuilder::new(), |object, (level, last)| {
            object.set(&level.key(), last.to_string())
        })
        .build()
}
/// Reads where New game should carry on at each difficulty.
///
/// The field arrived with the larger pack and records from before it have
/// none, so its absence is normal rather than damage. An entry that names a
/// puzzle this pack does not have at that difficulty is dropped instead of
/// refusing the whole game, because at worst it changes which puzzle comes
/// next, and refusing would hide the board the player is part way through.
fn recent(value: &Value, puzzle: usize, puzzles: &[Puzzle]) -> [Option<usize>; 3] {
    let Some(recorded) = value.get("recent") else {
        return Game::recent_before(puzzle, puzzles);
    };
    Level::ALL.map(|level| {
        recorded
            .get(&level.key())
            .and_then(Value::as_str)
            .and_then(|text| text.parse::<usize>().ok())
            .filter(|&i| puzzles.get(i).is_some_and(|p| p.level == level))
    })
}
fn position(v: &Value, puzzle: &Puzzle) -> Result<Position, Error> {
    let board = digits(text(v, "board")?).ok_or(Error::Corrupt)?;
    let notes = notes(text(v, "notes")?, &board)?;
    if (0..CELLS).any(|cell| puzzle.clues[cell] != 0 && board[cell] != puzzle.clues[cell]) {
        return Err(Error::Corrupt);
    }
    let selected = selected(text(v, "selected")?)?;
    let hints = v
        .get("hints")
        .and_then(Value::as_f64)
        .ok_or(Error::Corrupt)?;
    if hints.fract() != 0.0 || !(0.0..=f64::from(u16::MAX)).contains(&hints) {
        return Err(Error::Corrupt);
    }
    let hints = v
        .get("hints")
        .and_then(Value::as_i64)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or(Error::Corrupt)?;
    Ok(Position {
        board,
        notes,
        selected,
        hints,
    })
}
pub fn decode(bytes: &[u8], puzzles: &[Puzzle]) -> Result<Game, Error> {
    let value = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let puzzle = text(&value, "puzzle")?
        .parse::<usize>()
        .map_err(|_| Error::Corrupt)?;
    let spec = puzzles.get(puzzle).ok_or(Error::Corrupt)?;
    if text(&value, "clues")? != digit_text(&spec.clues) {
        return Err(Error::Corrupt);
    }
    let current = position(value.get("position").ok_or(Error::Corrupt)?, spec)?;
    let steps = value
        .get("undo")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?;
    if steps.len() > HISTORY {
        return Err(Error::Corrupt);
    }
    let undo = steps
        .iter()
        .map(|v| position(v, spec))
        .collect::<Result<VecDeque<_>, _>>()?;
    Ok(Game {
        puzzle,
        position: current,
        undo,
        pencil: flag(&value, "pencil")?,
        checking: flag(&value, "checking")?,
        landscape: flag(&value, "landscape")?,
        recent: recent(&value, puzzle, puzzles),
    })
}
