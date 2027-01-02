//! Which group every app belongs to, and what a group offers.
//!
//! The bundles name a few apps for somebody who has none. The rest of the
//! catalog is given one of the same groups here, so that an app can be told
//! from a tool before it is suggested to anybody. One the list does not know
//! counts as a tool, and is only never suggested.
use crate::{Pick, BUNDLES};

/// The groups as the home page shows them, by the bundle each is offered as.
/// The last holds the tools and offers nothing.
pub const GROUPS: [&str; 6] = ["puzzles", "books", "games", "news", "habits", TOOLS];

/// Apps that are never suggested: Store, Terminal, and whatever
/// needs a computer.
pub const TOOLS: &str = "tools";

/// The group an app belongs to, by its catalog identifier.
#[must_use]
pub fn group_of(id: &str) -> &'static str {
    let bundled = BUNDLES
        .iter()
        .find(|bundle| bundle.picks.iter().any(|pick| pick.id == id))
        .map(|bundle| bundle.id);
    if let Some(group) = bundled.and_then(|id| GROUPS.iter().find(|group| **group == id)) {
        return group;
    }
    match id {
        "fanshelf" | "calibre-web" | "arxiv" | "zotero-reader" => "books",
        "grimoire" | "parser" => "games",
        "brief" | "rss-miniflux" | "readlater" | "readeck" | "linkwarden" | "stash" => "news",
        "fieldbook" | "needles" | "kitchencard" | "musicstand" | "vault" | "birds" => "habits",
        _ => TOOLS,
    }
}

/// What a group is called.
#[must_use]
pub fn title(group: &str) -> &'static str {
    crate::bundle(group).map_or("Tools", |bundle| bundle.title)
}

/// The apps offered to somebody who has none of a group's: the ones that do
/// something as soon as they are installed.
pub fn offered(group: &str) -> impl Iterator<Item = &'static Pick> {
    crate::bundle(group)
        .map_or(&[][..], |bundle| bundle.picks)
        .iter()
        .filter(|pick| pick.ticked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_but_the_tools_is_a_bundle_that_offers_something() {
        for group in GROUPS {
            assert_eq!(offered(group).next().is_none(), group == TOOLS, "{group}");
            assert_eq!(title(group) == "Tools", group == TOOLS, "{group}");
        }
    }

    #[test]
    fn an_app_is_in_the_group_it_was_offered_with() {
        for group in GROUPS {
            for pick in offered(group) {
                assert_eq!(group_of(pick.id), group, "{}", pick.id);
            }
        }
    }

    #[test]
    fn an_app_nobody_has_placed_is_still_somewhere() {
        assert_eq!(group_of("an-app-from-next-year"), TOOLS);
        assert_eq!(group_of("frame"), TOOLS);
    }
}
