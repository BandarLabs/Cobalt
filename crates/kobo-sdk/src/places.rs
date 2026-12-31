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
    Library,
    Articles,
    Audio,
    Settings,
}

impl Place {
    /// As they stand on the bar.
    pub const ALL: [Self; 5] = [
        Self::Home,
        Self::Library,
        Self::Articles,
        Self::Audio,
        Self::Settings,
    ];

    /// The action a tap on it sends.
    #[must_use]
    pub const fn action(self) -> &'static str {
        match self {
            Self::Home => "place-home",
            Self::Library => "place-library",
            Self::Articles => "place-articles",
            Self::Audio => "place-audio",
            Self::Settings => "place-settings",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Library => "Library",
            Self::Articles => "Articles",
            Self::Audio => "Audio",
            Self::Settings => "Settings",
        }
    }

    const fn glyph(self) -> Glyph {
        match self {
            Self::Home => Glyph::House,
            Self::Library => Glyph::Books,
            Self::Articles => Glyph::News,
            Self::Audio => Glyph::Headphones,
            Self::Settings => Glyph::Settings,
        }
    }

    /// The application it is in, and what that application calls it.
    const fn kept_by(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Home => ("launcher", None),
            Self::Library => ("books", Some("shelf-library")),
            Self::Articles => ("books", Some("shelf-articles")),
            Self::Audio => ("audiobook", None),
            Self::Settings => ("settings", None),
        }
    }

    /// The place a tap names, when it names one.
    #[must_use]
    pub fn tapped(action: ActionId) -> Option<Self> {
        Self::ALL
            .into_iter()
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
