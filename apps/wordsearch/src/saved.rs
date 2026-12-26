//! The saved record: which words are ringed in each puzzle, and where the
//! owner was.
//!
//! Words are kept by their letters and not by their place in the list, so a
//! later release can change a puzzle's list and every word still on it stays
//! found.

use crate::game::Progress;
use crate::puzzles::Puzzle;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};

pub const KEY: &str = "wordsearch-state";
/// Room for every puzzle finished, several times over.
pub const LIMIT: usize = 64 * 1024;

fn schema() -> Schema {
    Schema::new("wordsearch.games", 1, LIMIT).expect("fixed schema")
}

/// What a record says when it is read back.
#[derive(Debug, PartialEq)]
pub struct Saved {
    pub games: Vec<Progress>,
    pub current: usize,
    /// Whether the owner was in a puzzle rather than on the list.
    pub playing: bool,
}

pub fn encode(puzzles: &[Puzzle], games: &[Progress], current: usize, playing: bool) -> Vec<u8> {
    let records = puzzles
        .iter()
        .zip(games)
        .filter(|(_, game)| game.started() || game.solved_once)
        .map(|(puzzle, game)| {
            let found: Vec<Value> = puzzle
                .words
                .iter()
                .zip(&game.found)
                .filter(|(_, found)| **found)
                .map(|(word, _)| Value::from(word.letters()))
                .collect();
            ObjectBuilder::new()
                .set("id", puzzle.id.as_str())
                .set("found", Value::Array(found))
                .set("shown", game.shown)
                .set("solved", game.solved_once)
                .build()
        })
        .collect();
    schema()
        .encode(
            &ObjectBuilder::new()
                .set(
                    "current",
                    puzzles.get(current).map_or("", |puzzle| puzzle.id.as_str()),
                )
                .set("playing", playing)
                .set("games", Value::Array(records))
                .build(),
        )
        .expect("bounded games")
}

pub fn decode(puzzles: &[Puzzle], bytes: &[u8]) -> Result<Saved, Error> {
    let payload = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let mut games: Vec<Progress> = puzzles.iter().map(Progress::new).collect();
    let records = payload
        .get("games")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?;
    for record in records {
        let id = record
            .get("id")
            .and_then(Value::as_str)
            .ok_or(Error::Corrupt)?;
        let found = record
            .get("found")
            .and_then(Value::as_array)
            .ok_or(Error::Corrupt)?;
        // A puzzle a release has taken away leaves nothing to show, and that
        // is no reason to refuse the others.
        let Some(index) = puzzles.iter().position(|puzzle| puzzle.id == id) else {
            continue;
        };
        let game = &mut games[index];
        for (word, slot) in puzzles[index].words.iter().zip(&mut game.found) {
            let letters = word.letters();
            *slot = found
                .iter()
                .any(|kept| kept.as_str() == Some(letters.as_str()));
        }
        game.shown = record
            .get("shown")
            .and_then(Value::as_i64)
            .and_then(|count| u32::try_from(count).ok())
            .ok_or(Error::Corrupt)?;
        game.solved_once = record
            .get("solved")
            .and_then(Value::as_bool)
            .ok_or(Error::Corrupt)?
            || game.solved();
    }
    let place = payload
        .get("current")
        .and_then(Value::as_str)
        .and_then(|id| puzzles.iter().position(|puzzle| puzzle.id == id));
    Ok(Saved {
        games,
        current: place.unwrap_or(0),
        playing: place.is_some()
            && payload
                .get("playing")
                .and_then(Value::as_bool)
                .ok_or(Error::Corrupt)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::puzzles::all;

    #[test]
    fn what_was_found_comes_back_with_the_place() {
        let puzzles = all();
        let mut games: Vec<Progress> = puzzles.iter().map(Progress::new).collect();
        games[1].found[2] = true;
        games[1].shown = 3;
        games[4].found.fill(true);
        games[4].solved_once = true;
        let saved = decode(puzzles, &encode(puzzles, &games, 4, true)).unwrap();
        assert_eq!(saved.games, games);
        assert_eq!(saved.current, 4);
        assert!(saved.playing);
    }

    #[test]
    fn every_puzzle_finished_fits_in_the_record() {
        let puzzles = all();
        let games: Vec<Progress> = puzzles
            .iter()
            .map(|puzzle| Progress {
                found: vec![true; puzzle.words.len()],
                shown: 99,
                solved_once: true,
            })
            .collect();
        assert!(encode(puzzles, &games, 0, false).len() < LIMIT / 2);
    }

    #[test]
    fn a_word_or_puzzle_that_is_gone_is_passed_over_and_the_rest_is_kept() {
        let puzzles = all();
        let kept = puzzles[0].words[0].letters();
        let id = &puzzles[0].id;
        let record = format!(
            r#"{{"schema":"wordsearch.games","version":1,"payload":{{"current":"gone","playing":true,"games":[{{"id":"gone","found":["OAK"],"shown":0,"solved":true}},{{"id":"{id}","found":["{kept}","NOSUCHWORD"],"shown":1,"solved":false}}]}}}}"#
        );
        let saved = decode(puzzles, record.as_bytes()).unwrap();
        assert_eq!(saved.games[0].count(), 1);
        assert_eq!(saved.current, 0);
        assert!(!saved.playing, "a puzzle that is gone cannot be reopened");
    }

    #[test]
    fn damaged_and_newer_records_are_refused() {
        let puzzles = all();
        let games: Vec<Progress> = puzzles.iter().map(Progress::new).collect();
        let good = encode(puzzles, &games, 0, false);
        assert!(decode(puzzles, &good[..good.len() - 1]).is_err());
        assert!(decode(puzzles, b"").is_err());
        assert!(decode(puzzles, b"{}").is_err());
        let newer = String::from_utf8(good)
            .unwrap()
            .replace("\"version\":1", "\"version\":9");
        assert_eq!(decode(puzzles, newer.as_bytes()), Err(Error::NewerVersion));
    }
}
