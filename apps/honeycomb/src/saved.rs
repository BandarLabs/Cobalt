//! One bounded record for each way to play keeps the open puzzle and what was
//! found in every one.
//!
//! Words are saved as words and puzzles as their letters, not as places in a
//! list, so a later collection in another order still finds them.
use super::game::{Game, Progress, Puzzle, Way};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};

/// Says which way was played last. It is a word and not a record: one that is
/// lost costs a tap.
pub const LAST: &str = "way";
pub const LIMIT: usize = 256 * 1024;

/// Where the puzzles of a way are kept. Neither can write over the other, and
/// one that is damaged leaves the other to be played.
pub const fn key(way: Way) -> &'static str {
    match way {
        Way::Middle => "game",
        Way::Once => "once",
    }
}

pub fn last_way(saved: &[u8]) -> Option<Way> {
    Way::ALL
        .into_iter()
        .find(|way| key(*way).as_bytes() == saved)
}

fn schema(way: Way) -> Schema {
    let name = match way {
        Way::Middle => "honeycomb.game",
        Way::Once => "honeycomb.once",
    };
    Schema::new(name, 1, LIMIT).expect("fixed schema")
}

fn words(list: &[&'static str], places: &[usize]) -> String {
    let words: Vec<&str> = places.iter().map(|&place| list[place]).collect();
    words.join(" ")
}

fn progress_value(puzzle: &Puzzle, progress: &Progress, others: bool) -> Value {
    let sums: Vec<String> = progress
        .unlisted
        .iter()
        .map(|sum| format!("{sum:08x}"))
        .collect();
    let object = ObjectBuilder::new()
        .set("letters", puzzle.key())
        .set("found", words(&puzzle.needed, &progress.found))
        .set("shown", words(&puzzle.needed, &progress.shown));
    if others {
        object
            .set("others", words(&puzzle.others, &progress.others))
            .set("unlisted", sums.join(" "))
            .build()
    } else {
        object.build()
    }
}

fn payload(game: &Game, puzzles: &[Puzzle], others: bool) -> Value {
    let progress = puzzles
        .iter()
        .zip(&game.progress)
        .filter(|(_, progress)| progress.started())
        .map(|(puzzle, progress)| progress_value(puzzle, progress, others))
        .collect();
    // A refused word is not one to come back to.
    let typed = if game.entered {
        String::new()
    } else {
        game.word()
    };
    ObjectBuilder::new()
        .set("puzzle", puzzles[game.puzzle].key())
        .set("order", game.order.as_str())
        .set("typed", typed)
        .set("hints", game.hints)
        .set("progress", Value::Array(progress))
        .build()
}

/// The record for this game. Somebody who had typed nearly every rare word in
/// nearly every puzzle would pass the limit, so then those are left out and
/// the words that finish a puzzle are kept.
pub fn encode(game: &Game, puzzles: &[Puzzle]) -> Result<Vec<u8>, Error> {
    match schema(game.way).encode(&payload(game, puzzles, true)) {
        Err(Error::TooLarge) => schema(game.way).encode(&payload(game, puzzles, false)),
        other => other,
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Error> {
    value.get(key).and_then(Value::as_str).ok_or(Error::Corrupt)
}

/// A field newer than the record may be missing; a field of the wrong kind is
/// damage.
fn optional<'a>(value: &'a Value, key: &str) -> Result<&'a str, Error> {
    match value.get(key) {
        None => Ok(""),
        Some(field) => field.as_str().ok_or(Error::Corrupt),
    }
}

/// The places of saved words. A word the lists no longer have is dropped, and
/// one written twice counts once.
fn places(list: &[&'static str], saved: &str, taken: &[usize]) -> Vec<usize> {
    let mut places = Vec::new();
    for word in saved.split_whitespace() {
        if let Some(place) = list.iter().position(|known| *known == word) {
            if !places.contains(&place) && !taken.contains(&place) {
                places.push(place);
            }
        }
    }
    places
}

/// What was found, put where the lists have it now. A later collection may ask
/// for a word that used to be an extra one, or the other way about, and it was
/// found all the same.
fn progress(value: &Value, puzzle: &Puzzle) -> Result<Progress, Error> {
    let words = format!("{} {}", text(value, "found")?, optional(value, "others")?);
    let found = places(&puzzle.needed, &words, &[]);
    let shown = places(&puzzle.needed, optional(value, "shown")?, &found);
    let others = places(&puzzle.others, &words, &[]);
    let mut unlisted = Vec::new();
    for sum in optional(value, "unlisted")?.split_whitespace() {
        let sum = u32::from_str_radix(sum, 16).map_err(|_| Error::Corrupt)?;
        if puzzle.is_unlisted(sum) && !unlisted.contains(&sum) {
            unlisted.push(sum);
        }
    }
    Ok(Progress {
        found,
        shown,
        others,
        unlisted,
    })
}

pub fn decode(bytes: &[u8], puzzles: &[Puzzle]) -> Result<Game, Error> {
    let mut game = Game::new(puzzles);
    let value = schema(game.way)
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let keys: Vec<String> = puzzles.iter().map(Puzzle::key).collect();
    game.hints = match value.get("hints") {
        None => false,
        Some(field) => field.as_bool().ok_or(Error::Corrupt)?,
    };
    for entry in value
        .get("progress")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?
    {
        let letters = text(entry, "letters")?;
        // A puzzle this collection does not have cannot be shown. It is left
        // out rather than taking the whole record with it.
        if let Some(index) = keys.iter().position(|known| known == letters) {
            game.progress[index] = progress(entry, &puzzles[index])?;
        }
    }
    let open = text(&value, "puzzle")?;
    let Some(index) = keys.iter().position(|known| known == open) else {
        return Ok(game);
    };
    game.open(index, puzzles);
    let order = optional(&value, "order")?;
    if !order.is_empty() {
        if game.way.key(order) != keys[index] {
            return Err(Error::Corrupt);
        }
        order.clone_into(&mut game.order);
    }
    for letter in optional(&value, "typed")?.chars() {
        let place = game
            .order
            .chars()
            .enumerate()
            .position(|(place, known)| known == letter && game.free(place))
            .ok_or(Error::Corrupt)?;
        game.take(place);
    }
    Ok(game)
}
