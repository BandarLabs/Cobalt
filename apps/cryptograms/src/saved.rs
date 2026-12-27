//! The saved record: the letters put into each cryptogram, and where the
//! owner was.

use crate::game::Progress;
use crate::quotes::{capital, Quote};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};

pub const KEY: &str = "cryptograms-state";
/// Room for every cryptogram solved, several times over.
pub const LIMIT: usize = 128 * 1024;

fn schema() -> Schema {
    Schema::new("cryptograms.games", 1, LIMIT).expect("fixed schema")
}

/// What a record says when it is read back.
#[derive(Debug, PartialEq)]
pub struct Saved {
    pub games: Vec<Progress>,
    pub current: usize,
    /// Whether the owner was in a cryptogram rather than on the list.
    pub playing: bool,
}

/// Twenty six characters, one for each code letter, with a stop for none.
fn written(guesses: &[Option<usize>; 26]) -> String {
    guesses
        .iter()
        .map(|guess| guess.map_or('.', capital))
        .collect()
}

fn read(text: &str) -> Result<[Option<usize>; 26], Error> {
    let letters: [u8; 26] = text.as_bytes().try_into().map_err(|_| Error::Corrupt)?;
    let mut guesses = [None; 26];
    for (guess, letter) in guesses.iter_mut().zip(letters) {
        *guess = match letter {
            b'.' => None,
            b'A'..=b'Z' => Some(usize::from(letter - b'A')),
            _ => return Err(Error::Corrupt),
        };
    }
    Ok(guesses)
}

pub fn encode(quotes: &[Quote], games: &[Progress], current: usize, playing: bool) -> Vec<u8> {
    let records = quotes
        .iter()
        .zip(games)
        .filter(|(_, game)| **game != Progress::default())
        .map(|(quote, game)| {
            ObjectBuilder::new()
                .set("id", quote.id.as_str())
                .set("letters", written(&game.guesses))
                .set("at", u32::try_from(game.at).unwrap_or(0))
                .set("shown", game.shown)
                .set("checked", game.checked)
                .set("solved", game.solved_once)
                .build()
        })
        .collect();
    schema()
        .encode(
            &ObjectBuilder::new()
                .set(
                    "current",
                    quotes.get(current).map_or("", |quote| quote.id.as_str()),
                )
                .set("playing", playing)
                .set("games", Value::Array(records))
                .build(),
        )
        .expect("bounded games")
}

fn number(record: &Value, name: &str) -> Result<u32, Error> {
    record
        .get(name)
        .and_then(Value::as_i64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(Error::Corrupt)
}

pub fn decode(quotes: &[Quote], bytes: &[u8]) -> Result<Saved, Error> {
    let payload = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let mut games = vec![Progress::default(); quotes.len()];
    for record in payload
        .get("games")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?
    {
        let text = |name: &str| {
            record
                .get(name)
                .and_then(Value::as_str)
                .ok_or(Error::Corrupt)
        };
        let id = text("id")?;
        let mut game = Progress {
            guesses: read(text("letters")?)?,
            at: number(record, "at")? as usize,
            shown: number(record, "shown")?,
            checked: number(record, "checked")?,
            solved_once: record
                .get("solved")
                .and_then(Value::as_bool)
                .ok_or(Error::Corrupt)?,
        };
        // A quotation a release has taken out leaves nothing to show, and
        // that is no reason to refuse the others.
        if let Some(index) = quotes.iter().position(|quote| quote.id == id) {
            if game.at >= quotes[index].letters().count() {
                game.at = 0;
            }
            games[index] = game;
        }
    }
    let place = payload
        .get("current")
        .and_then(Value::as_str)
        .and_then(|id| quotes.iter().position(|quote| quote.id == id));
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
    use crate::quotes::all;

    #[test]
    fn the_letters_and_the_place_come_back() {
        let quotes = all();
        let mut games = vec![Progress::default(); quotes.len()];
        games[3].enter(&quotes[3], 7);
        games[3].checked = 2;
        games[5].solved_once = true;
        let saved = decode(quotes, &encode(quotes, &games, 3, true)).unwrap();
        assert_eq!(saved.games, games);
        assert_eq!(saved.current, 3);
        assert!(saved.playing);
    }

    #[test]
    fn every_cryptogram_solved_fits_in_the_record() {
        let quotes = all();
        let games = vec![
            Progress {
                guesses: [Some(25); 26],
                at: 99,
                shown: 99,
                checked: 99,
                solved_once: true,
            };
            quotes.len()
        ];
        assert!(encode(quotes, &games, 0, true).len() < LIMIT / 2);
    }

    #[test]
    fn a_quotation_that_is_gone_is_passed_over_and_a_place_past_the_end_goes_to_the_start() {
        let quotes = all();
        let letters = ".".repeat(26);
        let game = |id: &str| {
            format!(
                r#"{{"id":"{id}","letters":"{letters}","at":999,"shown":1,"checked":0,"solved":true}}"#
            )
        };
        let record = format!(
            r#"{{"schema":"cryptograms.games","version":1,"payload":{{"current":"gone","playing":true,"games":[{},{}]}}}}"#,
            game("gone"),
            game(&quotes[0].id)
        );
        let saved = decode(quotes, record.as_bytes()).unwrap();
        assert!(saved.games[0].solved_once);
        assert_eq!(saved.games[0].at, 0);
        assert!(
            !saved.playing,
            "a quotation that is gone cannot be reopened"
        );
    }

    #[test]
    fn damaged_and_newer_records_are_refused() {
        let quotes = all();
        let mut games = vec![Progress::default(); quotes.len()];
        games[0].enter(&quotes[0], 1);
        let good = String::from_utf8(encode(quotes, &games, 0, false)).unwrap();
        assert!(decode(quotes, &good.as_bytes()[..good.len() - 1]).is_err());
        assert!(decode(quotes, b"").is_err());
        assert!(decode(
            quotes,
            good.replace("\"letters\":\"", "\"letters\":\"?").as_bytes()
        )
        .is_err());
        assert_eq!(
            decode(
                quotes,
                good.replace("\"version\":1", "\"version\":2").as_bytes()
            ),
            Err(Error::NewerVersion)
        );
    }
}
