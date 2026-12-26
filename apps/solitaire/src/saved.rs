//! The one record everything is kept in: a game of each kind, the settings,
//! and which deal comes next.
//!
//! A game is saved as its number and its steps, and opened by playing them
//! again, so a record that has been damaged cannot put an impossible table in
//! front of the player: it is refused instead.
use crate::rules::{Game, Variant};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema, MAX_RECORD_BYTES};

pub const KEY: &str = "games";
pub const LIMIT: usize = MAX_RECORD_BYTES;

/// Klondike, `FreeCell` and Spider each keep a game of their own.
pub const FAMILIES: usize = 3;

pub const fn family(variant: Variant) -> usize {
    match variant {
        Variant::KlondikeOne | Variant::KlondikeThree => 0,
        Variant::FreeCell => 1,
        Variant::SpiderOne | Variant::SpiderTwo | Variant::SpiderFour => 2,
    }
}

fn place(variant: Variant) -> usize {
    Variant::ALL
        .iter()
        .position(|&other| other == variant)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shelf {
    pub games: [Option<Game>; FAMILIES],
    /// The game on the table, or none before the first.
    pub open: Option<usize>,
    /// The version of each game the player last chose.
    pub chosen: [Variant; FAMILIES],
    /// The last deal started and the games won, for every variant.
    last: [u32; 6],
    wins: [u32; 6],
    pub one_tap: bool,
    pub send_safe: bool,
}

impl Default for Shelf {
    fn default() -> Self {
        Self {
            games: [None, None, None],
            open: None,
            chosen: [
                Variant::KlondikeThree,
                Variant::FreeCell,
                Variant::SpiderOne,
            ],
            last: [0; 6],
            wins: [0; 6],
            one_tap: false,
            send_safe: true,
        }
    }
}

impl Shelf {
    pub fn game(&self) -> Option<&Game> {
        self.games[self.open?].as_ref()
    }

    pub fn game_mut(&mut self) -> Option<&mut Game> {
        self.games[self.open?].as_mut()
    }

    /// Puts a fresh deal on the table in place of that game's last one.
    pub fn start(&mut self, variant: Variant, number: u32) {
        let family = family(variant);
        self.games[family] = Some(Game::new(variant, number));
        self.chosen[family] = variant;
        self.last[place(variant)] = number;
        self.open = Some(family);
    }

    /// The deal New game offers: the one after the last started.
    pub fn next(&self, variant: Variant) -> u32 {
        variant.after(self.last[place(variant)])
    }

    pub fn wins(&self, variant: Variant) -> u32 {
        self.wins[place(variant)]
    }

    pub fn add_win(&mut self, variant: Variant) {
        let wins = &mut self.wins[place(variant)];
        *wins = wins.saturating_add(1);
    }
}

fn schema() -> Schema {
    Schema::new("solitaire.games", 1, LIMIT).expect("fixed schema")
}

/// # Errors
/// Refuses games too long for the record, which leaves the last save whole.
pub fn encode(shelf: &Shelf) -> Result<Vec<u8>, Error> {
    let games = shelf
        .games
        .iter()
        .flatten()
        .map(|game| {
            ObjectBuilder::new()
                .set("game", game.variant().key())
                .set("deal", game.number)
                .set("steps", game.write_steps())
                .build()
        })
        .collect();
    let counts = |numbers: &[u32; 6]| {
        Variant::ALL
            .iter()
            .zip(numbers)
            .fold(ObjectBuilder::new(), |object, (variant, &number)| {
                object.set(variant.key(), number)
            })
            .build()
    };
    let open = shelf.game().map_or("none", |game| game.variant().key());
    schema().encode(
        &ObjectBuilder::new()
            .set("open", open)
            .set("games", Value::Array(games))
            .set(
                "chosen",
                Value::Array(shelf.chosen.map(|v| Value::from(v.key())).to_vec()),
            )
            .set("last", counts(&shelf.last))
            .set("wins", counts(&shelf.wins))
            .set("one_tap", shelf.one_tap)
            .set("send_safe", shelf.send_safe)
            .build(),
    )
}

fn variant(value: Option<&Value>) -> Result<Variant, Error> {
    let key = value.and_then(Value::as_str).ok_or(Error::Corrupt)?;
    Variant::ALL
        .into_iter()
        .find(|variant| variant.key() == key)
        .ok_or(Error::Corrupt)
}

fn number(value: Option<&Value>) -> Result<u32, Error> {
    value
        .and_then(Value::as_i64)
        .and_then(|number| u32::try_from(number).ok())
        .ok_or(Error::Corrupt)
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
    let games = value
        .get("games")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?;
    for saved in games {
        let variant = variant(saved.get("game"))?;
        let deal = number(saved.get("deal"))?;
        let steps = saved
            .get("steps")
            .and_then(Value::as_str)
            .ok_or(Error::Corrupt)?;
        if !variant.has(deal) {
            return Err(Error::Corrupt);
        }
        let slot = &mut shelf.games[family(variant)];
        if slot.is_some() {
            return Err(Error::Corrupt);
        }
        *slot = Some(Game::read(variant, deal, steps).ok_or(Error::Corrupt)?);
    }
    if value.get("open").and_then(Value::as_str) != Some("none") {
        let open = variant(value.get("open"))?;
        shelf.open = Some(family(open));
        if shelf.game().map(Game::variant) != Some(open) {
            return Err(Error::Corrupt);
        }
    }
    let chosen = value
        .get("chosen")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?;
    for saved in chosen {
        let variant = variant(Some(saved))?;
        shelf.chosen[family(variant)] = variant;
    }
    // A count for a game this version does not know is not worth refusing
    // the games over; one it knows and cannot find starts at nothing.
    for (at, variant) in Variant::ALL.into_iter().enumerate() {
        let count = |name: &str| number(value.get(name).and_then(|v| v.get(variant.key())));
        shelf.last[at] = count("last").unwrap_or(0).min(variant.deals());
        shelf.wins[at] = count("wins").unwrap_or(0);
    }
    let flag = |name: &str, usual: bool| value.get(name).and_then(Value::as_bool).unwrap_or(usual);
    shelf.one_tap = flag("one_tap", false);
    shelf.send_safe = flag("send_safe", true);
    Ok(shelf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Step;

    fn played() -> Shelf {
        let mut shelf = Shelf::default();
        shelf.start(Variant::SpiderTwo, 4);
        shelf.start(Variant::FreeCell, 617);
        shelf.start(Variant::KlondikeOne, 9);
        for _ in 0..5 {
            assert!(shelf.game_mut().unwrap().play(Step::Turn));
        }
        shelf.add_win(Variant::SpiderTwo);
        shelf.one_tap = true;
        shelf
    }

    #[test]
    fn three_games_and_the_settings_come_back_as_they_were() {
        let shelf = played();
        assert_eq!(decode(&encode(&shelf).unwrap()).unwrap(), shelf);
        let empty = Shelf::default();
        assert_eq!(decode(&encode(&empty).unwrap()).unwrap(), empty);
        assert_eq!(shelf.next(Variant::FreeCell), 618);
        assert_eq!(shelf.next(Variant::KlondikeOne), 10);
        assert_eq!(shelf.next(Variant::KlondikeThree), 1);
    }

    #[test]
    fn a_record_with_no_settings_in_it_still_opens_its_games() {
        let text = String::from_utf8(encode(&played()).unwrap()).unwrap();
        let older = text
            .replace(",\"one_tap\":true", "")
            .replace(",\"send_safe\":true", "");
        assert_ne!(older, text);
        let shelf = decode(older.as_bytes()).unwrap();
        assert!(shelf.send_safe && !shelf.one_tap);
        assert_eq!(shelf.games, played().games);
    }

    #[test]
    fn a_damaged_record_is_refused_and_never_half_read() {
        let text = String::from_utf8(encode(&played()).unwrap()).unwrap();
        for (from, to) in [
            ("ss1ss1", "aa1ss1"),
            ("\"deal\":617", "\"deal\":99999"),
            ("\"deal\":617", "\"deal\":-1"),
            ("\"open\":\"klondike-one\"", "\"open\":\"spider-one\""),
            ("\"game\":\"freecell\"", "\"game\":\"whist\""),
            ("\"game\":\"freecell\"", "\"game\":\"spider-two\""),
        ] {
            let bad = text.replacen(from, to, 1);
            assert_ne!(bad, text, "{from}");
            assert!(decode(bad.as_bytes()).is_err(), "{from} to {to}");
        }
        assert!(decode(b"").is_err());
        assert!(decode(&text.as_bytes()[..text.len() / 2]).is_err());
    }

    #[test]
    fn the_longest_game_allowed_still_fits_the_record() {
        use crate::rules::MOST_STEPS;
        // Four characters is the most a step takes, in all three games.
        const { assert!(MOST_STEPS * 4 * FAMILIES + 4096 < LIMIT) }
    }
}
