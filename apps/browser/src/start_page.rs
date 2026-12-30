//! Which search site Browse opens on, and where the address bar's words go.
//!
//! One choice for both. Somebody who picks a search site has said whom they
//! want to ask, and an address bar that went on asking another one would send
//! their words to exactly the company they had just turned away from.

use super::{action_id, ActionId, Browser, Context, ScreenBuilder, Url};

/// Where the search site is kept, by [`Site::id`].
pub(crate) const SEARCHES: &str = "browser-search";

/// A search site that can be the first page.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Site {
    pub id: &'static str,
    pub name: &'static str,
    pub home: &'static str,
    /// What a query is appended to, encoded.
    pub search: &'static str,
}

/// In the order they are offered. The first is what a reader starts with.
pub(crate) const SITES: [Site; 4] = [
    Site {
        id: "kagi",
        name: "Kagi",
        home: "https://kagi.com/",
        search: kobo_browser_core::address::DEFAULT_SEARCH,
    },
    Site {
        id: "bing",
        name: "Bing",
        home: "https://www.bing.com/",
        search: "https://www.bing.com/search?q=",
    },
    Site {
        id: "google",
        name: "Google",
        home: "https://www.google.com/",
        search: "https://www.google.com/search?q=",
    },
    Site {
        id: "duckduckgo",
        name: "DuckDuckGo",
        home: "https://duckduckgo.com/",
        search: "https://duckduckgo.com/?q=",
    },
];

/// The site that was kept, or the first when nothing readable was.
pub(crate) fn kept(value: Option<&[u8]>) -> &'static Site {
    SITES
        .iter()
        .find(|site| value == Some(site.id.as_bytes()))
        .unwrap_or(&SITES[0])
}

fn choice(site: &Site) -> String {
    format!("start-{}", site.id)
}

impl Browser {
    /// The sites, with the one that opens marked. A page made the start with
    /// "Set as home" is listed too, so the marked line is always the truth.
    pub(crate) fn start_page_choice(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let home = self.home_page.as_ref();
        let chosen = SITES
            .iter()
            .position(|site| home.is_none_or(|url| url.to_string() == site.home));
        let mut options: Vec<(String, String)> = SITES
            .iter()
            .map(|site| (choice(site), site.name.to_owned()))
            .collect();
        if let (None, Some(url)) = (chosen, home) {
            options.push(("start-own".to_owned(), url.host().to_owned()));
        }
        let marked = chosen.unwrap_or(SITES.len());
        screen
            .choose("Start page", options)
            .chosen(marked)
            .secondary(format!(
                "Words typed in the address bar are searched on {}.",
                self.searches.name
            ))
    }

    /// Keeps the site `action` names as the start page and the one searched.
    /// Returns whether it named one.
    pub(crate) fn choose_start_page(&mut self, context: &mut Context, action: ActionId) -> bool {
        // The owner's own page is marked already and has nothing to change.
        if action == action_id("start-own") {
            return true;
        }
        let Some(site) = SITES.iter().find(|site| action == action_id(&choice(site))) else {
            return false;
        };
        self.searches = site;
        self.home_page = Url::parse(site.home).ok();
        context
            .store()
            .save("browser-home", site.home.as_bytes().to_vec());
        context.store().save(SEARCHES, site.id.as_bytes().to_vec());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_browser_core::address;

    /// The address written for a home page has to come back from the store as
    /// the one compared with, or the mark would leave the line it was put on.
    #[test]
    fn every_site_opens_and_searches_at_an_address_browse_can_read_back() {
        for site in &SITES {
            assert_eq!(Url::parse(site.home).unwrap().to_string(), site.home);
            let found = address::resolve("e ink", site.search).unwrap();
            assert_eq!(found.url().to_string(), format!("{}e+ink", site.search));
            assert_eq!(kept(Some(site.id.as_bytes())), site);
        }
    }

    #[test]
    fn missing_or_unknown_settings_open_and_search_kagi() {
        for value in [None, Some(&b""[..]), Some(&b"altavista"[..])] {
            assert_eq!(kept(value).home, "https://kagi.com/");
            assert_eq!(kept(value).search, address::DEFAULT_SEARCH);
            assert_eq!(kept(value).search, "https://kagi.com/search?q=");
        }
    }
}
