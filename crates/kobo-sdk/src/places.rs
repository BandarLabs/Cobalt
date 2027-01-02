//! The five places along the foot of Cobalt's own screens.
//!
//! They belong to four applications, and somebody going from one to the next
//! should not be able to tell. So the bar is said once, here, and every one of
//! those applications draws it and answers it the same way.

use crate::{action_id, ActionId, Context, Glyph, ScreenBuilder};

/// One of them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Home,
    Apps,
    Library,
    Store,
    Articles,
    Browse,
    Settings,
}

/// The application Browse is, which is fetched from the Store rather than
/// kept with Cobalt, so its place can be tapped before there is anything in it.
pub const BROWSER: &str = kobo_protocol::WEB_BROWSER;

/// What Home is asked for by when somebody taps Browse and it is not here yet.
pub const GET_BROWSER: &str = "get-browser";

/// The transfer guide in Settings. Opening it never turns on printing.
pub const SEND_GUIDE: &str = "send-guide";
/// The same guide opened from Library. Back returns to the shelf.
pub const LIBRARY_SEND_GUIDE: &str = "library-send-guide";

/// The install question shared by Home and the other places.
#[must_use]
pub fn browse_question(screen: ScreenBuilder) -> ScreenBuilder {
    screen.confirm(
        "Get Browse?",
        "Read websites on your Kobo. Download Browse for free over Wi-Fi.",
        ("browse-get", "Get Browse"),
        ("browse-later", "Not now"),
    )
}

/// The host sends the question back to the current place when Browse is absent.
/// Keep the page live underneath, including any background progress updates.
#[derive(Debug, Default)]
pub struct BrowsePrompt(bool);

impl BrowsePrompt {
    /// Handles the host's fallback without opening a different page.
    pub fn ask(&mut self, place: &str) -> bool {
        self.0 = place == "ask-browser";
        self.0
    }

    /// While the question is up, only its affirmative answer opens the Store.
    pub fn answer(&mut self, action: ActionId) -> Option<bool> {
        std::mem::take(&mut self.0).then(|| action == action_id("browse-get"))
    }

    /// Attach the question to an already built page.
    #[must_use]
    pub fn over(&self, mut screen: crate::Screen) -> crate::Screen {
        if self.0 {
            let mut builder = ScreenBuilder::new("browse-question");
            // Keep the dialog's IDs separate from the page's low, sequential IDs.
            builder.next_node = 1 << 30;
            screen.overlay = browse_question(builder).build().overlay;
        }
        screen
    }
}

/// What Browse calls the page it opens on from the bar.
pub const BROWSER_START: &str = "start";

impl Place {
    /// As they stand on the bar.
    pub const ALL: [Self; 5] = [
        Self::Home,
        Self::Apps,
        Self::Library,
        Self::Store,
        Self::Settings,
    ];

    /// The action a tap on it sends.
    #[must_use]
    pub const fn action(self) -> &'static str {
        match self {
            Self::Home => "place-home",
            Self::Apps => "place-apps",
            Self::Store => "place-store",
            Self::Library => "place-library",
            Self::Articles => "place-articles",
            Self::Browse => "place-browse",
            Self::Settings => "place-settings",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Apps => "Apps",
            Self::Store => "Store",
            Self::Library => "Library",
            Self::Articles => "Articles",
            Self::Browse => "Browse",
            Self::Settings => "Settings",
        }
    }

    const fn glyph(self) -> Glyph {
        match self {
            Self::Home => Glyph::House,
            Self::Apps => Glyph::Grid,
            Self::Store => Glyph::Download,
            Self::Library => Glyph::Books,
            Self::Articles => Glyph::News,
            Self::Browse => Glyph::Globe,
            Self::Settings => Glyph::Settings,
        }
    }

    /// The application it is in, and what that application calls it.
    #[must_use]
    pub const fn kept_by(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Home => ("launcher", None),
            Self::Apps => ("launcher", Some("apps")),
            Self::Store => ("store", None),
            // Not one of the tabs. Books picks the first there is.
            Self::Library => ("books", Some(LIBRARY)),
            Self::Articles => ("books", Some("shelf-articles")),
            // A launcher shortcut opens the start page, a link opens its URL.
            Self::Browse => (BROWSER, Some(BROWSER_START)),
            Self::Settings => ("settings", None),
        }
    }

    /// The place a tap names, when it names one.
    #[must_use]
    pub fn tapped(action: ActionId) -> Option<Self> {
        Self::ALL
            .into_iter()
            .chain([Self::Browse, Self::Articles])
            .find(|place| action == action_id(place.action()))
    }

    /// Goes there from another application.
    pub fn open(self, context: &mut Context) {
        match self.kept_by() {
            (app, Some(place)) => context.launch_at(app, place),
            (app, None) => context.launch(app),
        }
    }
}

/// The tabs under Library's title.
///
/// The audiobooks are one of them and are kept by an application of their
/// own, which draws the same title and tabs over its page. Only Books knows
/// which of the rest there are, so it says so when it opens the other.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // One for each tab, and any may be missing.
pub struct LibraryTabs {
    pub recent: bool,
    pub kobo_reader: bool,
    pub printed: bool,
    /// Left out where no sound can be played.
    pub audiobooks: bool,
}

/// What a tap on the tab of the audiobooks sends, and the start of what their
/// application calls that page.
pub const AUDIOBOOKS: &str = "shelf-audio";
/// Library as a whole, which opens on the first of its tabs. It was the name
/// of the page of every book while that was the first one, so applications
/// from before then come out at the right page as well.
pub const LIBRARY: &str = "shelf-library";
/// The page of every book there is.
pub const ALL_BOOKS: &str = "shelf-books";
const RECENT: &str = "shelf-recent";
const KOBO_READER: &str = "shelf-kobo-reader";
const PRINTED: &str = "shelf-printed";

impl LibraryTabs {
    /// Each tab's action and label, in order. All but the audiobooks' own is
    /// also what Books calls that page.
    #[must_use]
    pub fn all(self) -> Vec<(&'static str, &'static str)> {
        [
            // What somebody comes back for is nearly always what they opened
            // last, so that is the first page and the whole shelf the next.
            (self.recent, (RECENT, "Recent")),
            (true, (ALL_BOOKS, "Books")),
            (true, ("shelf-articles", "Articles")),
            (self.audiobooks, (AUDIOBOOKS, "Audiobooks")),
            (
                self.kobo_reader,
                (
                    KOBO_READER,
                    if self.printed && self.audiobooks && self.recent {
                        "Kobo"
                    } else {
                        "Kobo reader"
                    },
                ),
            ),
            (self.printed, (PRINTED, "Printed")),
        ]
        .into_iter()
        .filter_map(|(there, tab)| there.then_some(tab))
        .collect()
    }

    /// The page of the audiobooks under these tabs, by the name their
    /// application is given it by.
    #[must_use]
    pub fn page(self) -> String {
        let mut page = AUDIOBOOKS.to_owned();
        for (there, letter) in [
            (self.recent, "-r"),
            (self.kobo_reader, "-k"),
            (self.printed, "-p"),
        ] {
            if there {
                page.push_str(letter);
            }
        }
        page
    }

    /// The tabs `page` was named for, or `None` when it names none.
    #[must_use]
    pub fn of(page: &str) -> Option<Self> {
        let said = page.strip_prefix(AUDIOBOOKS)?;
        if !said.is_empty() && !said.starts_with('-') {
            return None;
        }
        let there = |letter| said.split('-').any(|one| one == letter);
        Some(Self {
            recent: there("r"),
            kobo_reader: there("k"),
            printed: there("p"),
            audiobooks: true,
        })
    }

    /// Goes to the audiobooks, from Library or from anywhere else. Named so
    /// that it comes out at the shelf, and not at the player a book opened
    /// from Home was left on.
    pub fn open_audiobooks(self, context: &mut Context) {
        context.launch_at("audiobook", &self.page());
    }

    /// Goes to the page of Books a tap on one of the other tabs names. Says
    /// whether it was one.
    pub fn open_books(self, context: &mut Context, action: ActionId) -> bool {
        let named = self
            .all()
            .into_iter()
            .find(|(name, _)| *name != AUDIOBOOKS && action == action_id(name));
        if let Some((name, _)) = named {
            context.launch_at("books", name);
        }
        named.is_some()
    }
}

impl ScreenBuilder {
    /// Puts the five places along the foot, with `here` the one in use.
    #[must_use]
    pub fn places(self, here: Place) -> Self {
        self.nav_bar_marked(
            Place::ALL.iter().position(|place| *place == here),
            Place::ALL.map(|place| (place.action(), place.label(), place.glyph())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tabs_books_has_are_the_ones_the_audiobooks_are_told_of() {
        for nth in 0..8 {
            let tabs = LibraryTabs {
                recent: nth & 1 > 0,
                kobo_reader: nth & 2 > 0,
                printed: nth & 4 > 0,
                audiobooks: true,
            };
            let page = tabs.page();
            assert!(kobo_protocol::place_in(format!("audiobook#{page}"))
                .1
                .is_some());
            assert_eq!(LibraryTabs::of(&page), Some(tabs));
        }
        assert_eq!(LibraryTabs::of("left-0"), None);
    }

    #[test]
    fn every_place_is_on_the_bar_once_and_a_tap_on_it_names_it() {
        for here in Place::ALL {
            let screen = ScreenBuilder::new("any").places(here).build();
            let bar = screen.nav_bar.expect("a bar");
            assert_eq!(bar.destinations.len(), 5);
            assert_eq!(
                bar.destinations[bar.selected.expect("one is in use")].label,
                here.label()
            );
            assert_eq!(Place::tapped(action_id(here.action())), Some(here));
        }
        assert_eq!(Place::tapped(action_id("next")), None);
    }
}
