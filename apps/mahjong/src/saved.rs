//! The one record everything is kept in: the game on the table, and for each
//! layout the last deal and the number of games won.
//!
//! A game is saved as its layout, its number and its steps, and opened by
//! playing them again, so a damaged record is refused and never shown as an
//! impossible table.
use crate::board::{Game, DEALS, MOST_STEPS};
use crate::shapes;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};

pub const KEY: &str = "game";
pub const LIMIT: usize = 32 * 1024;
/// Four characters a step, and room for the rest of the record.
const _: () = assert!(MOST_STEPS * 4 + 2_048 < LIMIT);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shelf {
    pub game: Option<Game>,
    last: [u32; 6],
    wins: [u32; 6],
    /// Whether tiles that are not free are printed on grey.
    pub shade: bool,
}

impl Default for Shelf {
    fn default() -> Self {
        Self {
            game: None,
            last: [0; 6],
            wins: [0; 6],
            shade: true,
        }
    }
}

impl Shelf {
    pub fn start(&mut self, layout: usize, number: u32) {
        self.last[layout] = number;
        self.game = Some(Game::new(layout, number));
    }

    /// The deal after the last started, going round after the highest.
    pub const fn next(&self, layout: usize) -> u32 {
        self.last[layout] % DEALS + 1
    }

    pub const fn wins(&self, layout: usize) -> u32 {
        self.wins[layout]
    }

    pub fn add_win(&mut self, layout: usize) {
        self.wins[layout] = self.wins[layout].saturating_add(1);
    }
}

fn schema() -> Schema {
    Schema::new("mahjong.game", 1, LIMIT).expect("fixed schema")
}

/// # Errors
/// Refuses a game too long for the record, which leaves the last save whole.
pub fn encode(shelf: &Shelf) -> Result<Vec<u8>, Error> {
    let counts = |numbers: &[u32; 6]| {
        shapes::all()
            .iter()
            .zip(numbers)
            .fold(ObjectBuilder::new(), |object, (shape, &number)| {
                object.set(shape.key, number)
            })
            .build()
    };
    let mut record = ObjectBuilder::new()
        .set("last", counts(&shelf.last))
        .set("wins", counts(&shelf.wins))
        .set("shade", shelf.shade);
    if let Some(game) = &shelf.game {
        record = record.set(
            "game",
            ObjectBuilder::new()
                .set("layout", game.shape().key)
                .set("deal", game.number)
                .set("steps", game.write_steps())
                .build(),
        );
    }
    schema().encode(&record.build())
}

fn number(value: Option<&Value>) -> Option<u32> {
    u32::try_from(value?.as_i64()?).ok()
}

fn game(saved: &Value) -> Option<Game> {
    let key = saved.get("layout")?.as_str()?;
    let layout = shapes::all().iter().position(|shape| shape.key == key)?;
    let deal = number(saved.get("deal")).filter(|deal| (1..=DEALS).contains(deal))?;
    Game::read(layout, deal, saved.get("steps")?.as_str()?)
}

/// # Errors
/// Refuses anything this version cannot read whole. Nothing is written, so
/// the record stays as it was.
pub fn decode(bytes: &[u8]) -> Result<Shelf, Error> {
    let value = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?
        .payload;
    let mut shelf = Shelf::default();
    if let Some(saved) = value.get("game") {
        shelf.game = Some(game(saved).ok_or(Error::Corrupt)?);
    }
    // Records from before there was a choice do not say.
    shelf.shade = value.get("shade").and_then(Value::as_bool).unwrap_or(true);
    // A count that is missing starts at nothing: it is not worth refusing
    // the game over.
    for (at, shape) in shapes::all().iter().enumerate().take(6) {
        let count = |name: &str| number(value.get(name).and_then(|value| value.get(shape.key)));
        shelf.last[at] = count("last").unwrap_or(0).min(DEALS);
        shelf.wins[at] = count("wins").unwrap_or(0);
    }
    Ok(shelf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Step;

    fn played() -> Shelf {
        let mut shelf = Shelf::default();
        shelf.start(4, 12);
        shelf.add_win(4);
        shelf.start(1, 3);
        let game = shelf.game.as_mut().unwrap();
        for _ in 0..4 {
            let ((a, b), _) = game.hint(&mut Vec::new()).unwrap();
            assert!(game.play(Step::Pair(a, b)));
        }
        assert!(game.play(Step::Shuffle));
        shelf.shade = false;
        shelf
    }

    #[test]
    fn a_game_and_the_counts_come_back_as_they_were() {
        for shelf in [Shelf::default(), played()] {
            assert_eq!(decode(&encode(&shelf).unwrap()).unwrap(), shelf);
        }
        assert_eq!(played().next(4), 13);
        assert_eq!(played().next(0), 1);
    }

    #[test]
    fn a_record_without_the_counts_still_opens_its_game() {
        let text = String::from_utf8(encode(&played()).unwrap()).unwrap();
        let start = text.find("\"wins\":{").unwrap();
        let end = start + text[start..].find('}').unwrap() + 1;
        let older = format!("{}\"unknown\":0{}", &text[..start], &text[end..]);
        let older = older
            .replace(",\"shade\":false", "")
            .replace("\"shade\":false,", "");
        assert!(!older.contains("shade"));
        let shelf = decode(older.as_bytes()).unwrap();
        assert!(shelf.shade);
        assert_eq!(shelf.game, played().game);
        assert_eq!(shelf.wins(4), 0);
    }

    #[test]
    fn a_damaged_record_is_refused_and_never_half_read() {
        let text = String::from_utf8(encode(&played()).unwrap()).unwrap();
        for (from, to) in [
            ("----", "zzzz"),
            ("----", "---"),
            ("\"deal\":3", "\"deal\":0"),
            ("\"deal\":3", "\"deal\":10000"),
            ("\"layout\":\"courtyard\"", "\"layout\":\"pyramid\""),
        ] {
            let bad = text.replacen(from, to, 1);
            assert_ne!(bad, text, "{from}");
            assert!(decode(bad.as_bytes()).is_err(), "{from} to {to}");
        }
        assert!(decode(b"").is_err());
        assert!(decode(&text.as_bytes()[..text.len() / 2]).is_err());
    }
}
