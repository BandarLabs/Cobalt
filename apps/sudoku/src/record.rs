//! The parts of a saved game both kinds of puzzle write the same way.
use crate::grid::CELLS;
use kobo_json::Value;
use kobo_state::record::Error;
use std::fmt::Write;

/// All nine digits as notes, in bits 0 to 8.
const EVERY_NOTE: u16 = 0x1ff;

pub fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Error> {
    value.get(key).and_then(Value::as_str).ok_or(Error::Corrupt)
}

pub fn flag(value: &Value, key: &str) -> Result<bool, Error> {
    value
        .get(key)
        .and_then(Value::as_bool)
        .ok_or(Error::Corrupt)
}

/// The notes of a whole board, three hexadecimal figures to a square.
pub fn notes_text(notes: &[u16; CELLS]) -> String {
    let mut text = String::with_capacity(CELLS * 3);
    for note in notes {
        write!(text, "{note:03x}").expect("string write");
    }
    text
}

/// Reads [`notes_text`] back. A square holds an answer or notes, never both.
pub fn notes(raw: &str, board: &[u8; CELLS]) -> Result<[u16; CELLS], Error> {
    if raw.len() != CELLS * 3 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Corrupt);
    }
    let mut notes = [0; CELLS];
    for (cell, note) in notes.iter_mut().enumerate() {
        *note =
            u16::from_str_radix(&raw[cell * 3..cell * 3 + 3], 16).map_err(|_| Error::Corrupt)?;
        if *note > EVERY_NOTE || (board[cell] != 0 && *note != 0) {
            return Err(Error::Corrupt);
        }
    }
    Ok(notes)
}

pub fn selected_text(selected: Option<usize>) -> String {
    selected.map_or_else(|| "none".into(), |cell| cell.to_string())
}

pub fn selected(text: &str) -> Result<Option<usize>, Error> {
    match text {
        "none" => Ok(None),
        cell => index(cell, CELLS).map(Some),
    }
}

/// A place in a list of `count`, written as a number.
pub fn index(text: &str, count: usize) -> Result<usize, Error> {
    text.parse::<usize>()
        .ok()
        .filter(|&n| n < count)
        .ok_or(Error::Corrupt)
}
