//! Apps grouped by what somebody wants to do with their Kobo.
//!
//! A bundle is a list of apps the Store already carries, a drawing and a
//! sentence. It is not a package: nothing here is signed, downloaded or
//! installed as one thing, and the catalog knows nothing of it. The welcome a
//! new owner sees and the top of the Store both read this one list, so what
//! somebody is offered on the first day is what they find again later.

mod art;
mod figure;
pub mod groups;
mod pages;
pub mod welcome;

pub use art::{Art, Picture};

use kobo_sdk::{AppInfo, Capability};

/// One app in a bundle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pick {
    /// The catalog's identifier for it.
    pub id: &'static str,
    /// Its name, for before the catalog has arrived.
    pub name: &'static str,
    /// What it is for, in a few plain words.
    pub note: &'static str,
    /// Whether choosing the bundle ticks it. One that needs files or a
    /// computer before it does anything is listed and left to the owner.
    pub ticked: bool,
}

const fn ticked(id: &'static str, name: &'static str, note: &'static str) -> Pick {
    Pick {
        id,
        name,
        note,
        ticked: true,
    }
}

const fn listed(id: &'static str, name: &'static str, note: &'static str) -> Pick {
    Pick {
        id,
        name,
        note,
        ticked: false,
    }
}

/// A few apps that answer one wish.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bundle {
    pub id: &'static str,
    pub title: &'static str,
    pub art: Art,
    pub picks: &'static [Pick],
}

/// Every bundle, in the order they are offered.
///
/// What needs nothing but the Kobo comes first. What needs a computer comes
/// last, because most owners have no use for it.
pub const BUNDLES: &[Bundle] = &[
    Bundle {
        id: "books",
        title: "Books and audiobooks",
        art: Art::Turtle,
        picks: &[
            ticked(
                "gutenbird",
                "Gutenbird",
                "Free classics to download and read offline.",
            ),
            ticked(
                "audiobook",
                "Audiobooks",
                "Plays your audiobooks through Bluetooth headphones.",
            ),
            ticked("verses", "Verses", "A poem for each day."),
            listed("panels", "Panels", "Comics copied from your computer."),
        ],
    },
    Bundle {
        id: "puzzles",
        title: "Puzzles",
        art: Art::Humpty,
        picks: &[
            ticked("sudoku", "Sudoku", "600 puzzles at three levels."),
            ticked(
                "crossword",
                "Crossword",
                "61 crosswords. Your progress is saved.",
            ),
            ticked("inkling", "Inkling", "A new five-letter word each day."),
            ticked(
                "nonograms",
                "Nonograms",
                "Pictures to uncover from number clues.",
            ),
            listed("logicpack", "Logic Pack", "Four more logic games."),
        ],
    },
    Bundle {
        id: "games",
        title: "Board games",
        art: Art::Chessmen,
        picks: &[
            ticked(
                "lichess",
                "Lichess",
                "Chess against the Kobo, or people online.",
            ),
            ticked("backgammon", "Backgammon", "Against the Kobo or a friend."),
            ticked("parlor", "Parlor", "Reversi, draughts and two older games."),
            ticked("pubquiz", "Pub Quiz", "Trivia, alone or in a group."),
            listed("tictactoe", "Tic-tac-toe", "For two players."),
        ],
    },
    Bundle {
        id: "news",
        title: "News and articles",
        art: Art::Train,
        picks: &[
            ticked(
                "rss",
                "Feeds",
                "Follows websites and saves new articles to read offline.",
            ),
            ticked("browser", "Browse", "Browse the web a page at a time."),
            listed(
                "hn",
                "Hacker News",
                "Technology stories and their discussions.",
            ),
        ],
    },
    Bundle {
        id: "habits",
        title: "Habits and notes",
        art: Art::Rabbit,
        picks: &[
            ticked(
                "habits",
                "Habits",
                "Tick off daily habits and keep a streak.",
            ),
            ticked("todo", "Todo", "A to-do list."),
            ticked(
                "draft",
                "Draft",
                "Write on the screen or with a Bluetooth keyboard.",
            ),
            listed(
                "flashcards",
                "Flashcards",
                "Study cards when they are due for review.",
            ),
        ],
    },
    Bundle {
        id: "home",
        title: "Computer and home",
        art: Art::Footmen,
        picks: &[
            ticked("frame", "Frame", "Photos sent from your computer."),
            ticked("deck", "Deck", "Buttons that control your computer."),
            ticked(
                "paperterm",
                "Paperterm",
                "Your computer's terminal, Claude Code included.",
            ),
            ticked(
                "tailscale",
                "Tailscale",
                "Reach your Kobo from any network.",
            ),
            listed(
                "sidekick",
                "Sidekick",
                "Answer Claude Code or Codex when it asks permission.",
            ),
            listed(
                "homepanel",
                "Home Panel",
                "Lights and switches from Home Assistant.",
            ),
        ],
    },
];

/// The bundle called `id`.
#[must_use]
pub fn bundle(id: &str) -> Option<&'static Bundle> {
    BUNDLES.iter().find(|bundle| bundle.id == id)
}

/// Whether an app is of no use on a reader that cannot play sound. The
/// browser asks to play it as well, for the pages that have some, and is a
/// browser without it.
#[must_use]
pub fn plays_only_sound(app: &AppInfo) -> bool {
    app.id != kobo_sdk::places::BROWSER
        && app
            .capabilities
            .iter()
            .any(|name| Capability::parse(name) == Some(Capability::BluetoothAudio))
}

/// What some apps may do, as the end of a sentence that begins "Can", or
/// nothing when they ask for nothing.
///
/// Made from what the apps declare and never written beside them, because
/// installing is agreeing to it. Every permission has its words here, and a
/// new one does not build until somebody has written them.
#[must_use]
pub fn may<'a>(capabilities: impl IntoIterator<Item = &'a String>) -> Option<String> {
    let mut said: Vec<&str> = Vec::new();
    for name in capabilities {
        let words = match Capability::parse(name) {
            Some(Capability::Network) => "go online",
            Some(Capability::BackgroundNetwork) => "go online in the background",
            Some(Capability::HoldWifi) => "keep Wi-Fi on",
            Some(Capability::KeepAwake) => "keep the reader awake",
            Some(Capability::ScheduledWake) => "wake up on a timer",
            Some(Capability::BatteryRead) => "read the battery level",
            Some(Capability::FrontlightControl) => "adjust the front light",
            Some(Capability::Audio | Capability::BluetoothAudio | Capability::BluetoothControl) => {
                "use Bluetooth"
            }
            Some(Capability::WifiControl) => "turn Wi-Fi on or off",
            Some(Capability::SleepScreen) => "draw the sleep screen",
            Some(Capability::Notifications) => "show notifications",
            Some(Capability::SharedFiles) => "use a shared folder",
            Some(Capability::Library) => "read your books",
            Some(Capability::CoverSensor) => "tell when the cover closes",
            Some(Capability::Shell) => "run any command on this reader",
            None => "do something this version cannot name",
        };
        if !said.contains(&words) {
            said.push(words);
        }
    }
    match said.as_slice() {
        [] => None,
        [one] => Some((*one).to_owned()),
        [first @ .., last] => Some(format!("{} and {last}", first.join(", "))),
    }
}

/// A pick's own words and then what its app may do.
#[must_use]
pub fn described(pick: &Pick, capabilities: &[String]) -> String {
    may(capabilities).map_or_else(
        || pick.note.to_owned(),
        |may| format!("{} Can {may}.", pick.note),
    )
}
