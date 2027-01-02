//! What the Store says of an app where there is room for one line, and the
//! order the apps came in.
//!
//! The catalog's own summary is a sentence or two and is said on the app's
//! page. An app the list does not know came after this Cobalt: it is new, and
//! is described by that summary.

/// The apps in the order they were published, the newest first.
const PUBLISHED: [&str; 18] = [
    "mirror",
    "stash",
    "browser",
    "linkwarden",
    "draft",
    "readeck",
    "birds",
    "tailscale",
    "nonograms",
    "parlor",
    "inkling",
    "crossword",
    "habits",
    "verses",
    "pubquiz",
    "logicpack",
    "flashcards",
    "fanshelf",
];

/// How long ago an app came, as a place in a line: 0 for one that is newer
/// than this Cobalt.
pub fn age(id: &str) -> usize {
    if about(id).is_none() {
        return 0;
    }
    PUBLISHED
        .iter()
        .position(|known| *known == id)
        .unwrap_or(PUBLISHED.len())
        + 1
}

/// What somebody might type to look for an app, and what it does, in one line.
pub fn about(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "arxiv" => ("Science papers", "New papers from arXiv, with figures"),
        "audiobook" => ("Audiobooks", "Listen with Bluetooth headphones"),
        "backgammon" | "tictactoe" => ("Board game", "Against the Kobo or a friend"),
        "birds" => ("Birdwatching", "Birds heard by BirdNET-Go"),
        "books" => ("Your library", "Your books and saved articles"),
        "brief" => ("Daily news", "Today’s news, kept to read offline"),
        "browser" => ("For the web", "Web pages, turned a page at a time"),
        "calibre-web" => ("Your library", "Books from your calibre-web library"),
        "chat" => (
            "Questions and answers",
            "Ask a question and read the answer",
        ),
        "crossword" => ("Crosswords", "61 crosswords"),
        "deck" => ("Remote control", "Buttons that control your computer"),
        "draft" => ("For writing", "Write here or with a Bluetooth keyboard"),
        "fanshelf" => ("Fan fiction", "Works from AO3, kept to read offline"),
        "fieldbook" => ("Birdwatching", "A list of the birds you see"),
        "flashcards" => ("For studying", "Cards to review when they are due"),
        "frame" => ("Photo frame", "Photos sent from your computer"),
        "gallery" => ("For developers", "Every part a Cobalt app is made of"),
        "grimoire" => ("Tabletop games", "Rules and fights for tabletop games"),
        "gutenbird" => ("Free books", "Classics to download and keep"),
        "habits" => ("Daily habits", "Tick off habits and keep a streak"),
        "hn" => ("Tech news", "Technology stories and their comments"),
        "homepanel" => ("Smart home", "Lights and switches from Home Assistant"),
        "inkling" => ("Word puzzle", "One five-letter word a day"),
        "kitchencard" => ("Recipes and cooking", "Mealie recipes, one step at a time"),
        "lichess" => ("Chess", "Against the computer, or people online"),
        "linkwarden" => ("Bookmarks", "Links you saved in Linkwarden"),
        "logicpack" => ("Logic puzzles", "Minesweeper, Slitherlink and two more"),
        "magnet" => ("A small tool", "Finds the magnet sensor in your Kobo"),
        "mirror" => ("Computer screen", "Read what is open on your computer"),
        "morse" => ("A small tool", "Morse code with the front light"),
        "musicstand" => ("Music", "Sheet music, with half-page turns"),
        "needles" => ("For knitting", "Count rows and follow a pattern"),
        "nonograms" => ("Picture puzzles", "78 picture puzzles, or use a photo"),
        "panels" => ("Comics", "Comics copied from your computer"),
        "paperterm" => ("For developers", "Your computer’s terminal on the page"),
        "parlor" => ("Board games", "Reversi, draughts and two more"),
        "parser" => ("A story game", "A story you play by typing"),
        "post" => ("Letters", "Letters from Hermes, and your replies"),
        "pubquiz" => ("Trivia", "Trivia, alone or in a group"),
        "readeck" => ("Saved articles", "Articles you saved in Readeck"),
        "readlater" => ("Saved articles", "Articles you saved in Wallabag"),
        "rss" => ("News", "Follow websites and read them offline"),
        "rss-miniflux" => ("News", "Your Miniflux feeds"),
        "sidekick" => ("For developers", "Answer Claude Code and Codex from here"),
        "settings" => ("Cobalt", "How Cobalt looks and works"),
        "stash" => ("Saved articles", "Articles saved with Web Clipper"),
        "sudoku" => ("Number puzzles", "600 puzzles, with pencil notes"),
        "syncthing" => ("Shared folders", "Folders shared with your computer"),
        "tailscale" => ("Private network", "Reach your Kobo from any network"),
        "terminal" => ("For developers", "A command line on your Kobo"),
        "todo" => ("To-do list", "A list that stays on your Kobo"),
        "vault" => ("Notes", "Your notes, by folder and tag"),
        "verses" => ("Poetry", "A poem for each day"),
        "zotero-reader" => ("Research papers", "Papers from your Zotero library"),
        _ => return None,
    })
}

/// Whether an app is a part of Cobalt with a place of its own on the bar or
/// in Settings. The Store lists it with what is here, and offers it nowhere.
pub fn comes_with_cobalt(id: &str) -> bool {
    matches!(id, "books" | "settings" | "terminal")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_with_a_picture_has_its_line_and_no_other_has_one() {
        for shown in kobo_store_art::SHOWN {
            assert!(about(shown.id).is_some(), "{}", shown.id);
            assert!(!comes_with_cobalt(shown.id), "{}", shown.id);
        }
        assert!(about("an-app-from-next-year").is_none());
    }

    #[test]
    fn an_app_from_after_this_cobalt_is_newer_than_every_app_it_knows() {
        assert!(age("an-app-from-next-year") < age("mirror"));
        assert!(age("mirror") < age("stash"));
        assert!(age("stash") < age("todo"));
    }
}
