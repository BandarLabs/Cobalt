//! Where a brief's stories come from, and which of those places are ticked.
//!
//! A brief used to be one of four lists from one site. It is a mix now: any
//! of a few feeds offered here, any feed the owner adds, and those four
//! lists, in whatever combination is ticked. The choice is kept apart from
//! the stories, under a key of its own, so that a refresh that fails cannot
//! lose it and a brief on the panel keeps saying where it came from while the
//! next one is being chosen.

use kobo_sdk::RowState;

/// The most feeds an owner may add. Each is a request at every refresh, and
/// past a dozen of them no feed gets a story into the brief at all.
pub const MAX_OWN: usize = 12;

const MAGIC: &str = "brief-sources-v1";

/// Where the lists and their stories are read from.
///
/// Hacker News, unless `KOBO_BRIEF_ORIGIN` names somewhere else. That exists
/// for fixtures and captures, which need a server they own; it is read once
/// per request and never written down, so a brief saved under a fixture cannot
/// quietly become a brief from somewhere the reader did not choose.
pub fn origin() -> String {
    std::env::var("KOBO_BRIEF_ORIGIN")
        .ok()
        .filter(|origin| origin.starts_with("https://"))
        .unwrap_or_else(|| "https://hacker-news.firebaseio.com".to_owned())
}

/// One of the public Hacker News lists.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum List {
    #[default]
    Top,
    Best,
    Ask,
    Show,
}

impl List {
    pub const ALL: [Self; 4] = [Self::Top, Self::Best, Self::Ask, Self::Show];

    pub fn index(self) -> String {
        let list = match self {
            Self::Top => "topstories",
            Self::Best => "beststories",
            Self::Ask => "askstories",
            Self::Show => "showstories",
        };
        format!("{}/v0/{list}.json", origin())
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Top => "Hacker News",
            Self::Best => "Best of Hacker News",
            Self::Ask => "Ask Hacker News",
            Self::Show => "Show Hacker News",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Self::Top => "What the front page has now",
            Self::Best => "What held up over several days",
            Self::Ask => "Questions put to the site",
            Self::Show => "Things people built",
        }
    }

    pub const fn saved(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Best => "best",
            Self::Ask => "ask",
            Self::Show => "show",
        }
    }

    pub fn from_saved(text: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|list| list.saved() == text)
            .unwrap_or_default()
    }
}

/// A feed the application offers without being told about it.
#[derive(Debug, Eq, PartialEq)]
pub struct Starter {
    saved: &'static str,
    label: &'static str,
    detail: &'static str,
    url: &'static str,
    /// Whether it is ticked on a reader that has never chosen.
    first: bool,
}

/// The feeds offered. Each publishes its articles whole and under a licence
/// that lets them be passed on, and none asks for an account.
const STARTERS: &[Starter] = &[
    Starter {
        saved: "global-voices",
        label: "Global Voices",
        detail: "World news by local writers",
        url: "https://globalvoices.org/feed/",
        first: true,
    },
    Starter {
        saved: "the-conversation",
        label: "The Conversation",
        detail: "Researchers explain the news",
        url: "https://theconversation.com/global/articles.atom",
        first: true,
    },
    Starter {
        saved: "nasa-science",
        label: "NASA Science",
        detail: "Space, Earth and discoveries",
        url: "https://science.nasa.gov/feed/",
        first: true,
    },
    Starter {
        saved: "public-domain-review",
        label: "The Public Domain Review",
        detail: "Curious art, books and history",
        url: "https://publicdomainreview.org/rss.xml",
        first: false,
    },
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    Starter(&'static Starter),
    /// A feed the owner added, by the name it gives itself.
    Own {
        name: String,
        url: String,
    },
    List(List),
}

impl Source {
    pub fn label(&self) -> &str {
        match self {
            Self::Starter(starter) => starter.label,
            Self::Own { name, .. } => name,
            Self::List(list) => list.label(),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::Starter(starter) => starter.detail.to_owned(),
            Self::Own { url, .. } => super::site_of(url),
            Self::List(list) => list.detail().to_owned(),
        }
    }

    /// What is asked for first: a list of item numbers, or a whole feed.
    pub fn url(&self) -> String {
        match self {
            Self::Starter(starter) => starter.url.to_owned(),
            Self::Own { url, .. } => url.clone(),
            Self::List(list) => list.index(),
        }
    }

    pub const fn is_own(&self) -> bool {
        matches!(self, Self::Own { .. })
    }
}

/// Every source there is, in the order they are listed, and whether each is
/// ticked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sources {
    entries: Vec<(Source, bool)>,
}

impl Default for Sources {
    /// What a reader that has never chosen gets: some of the world, some
    /// science and some technology, which is a better first morning than
    /// twelve stories about programming.
    fn default() -> Self {
        Self::with(|source| match source {
            Source::Starter(starter) => starter.first,
            Source::Own { .. } => false,
            Source::List(list) => *list == List::Top,
        })
    }
}

impl Sources {
    fn with(ticked: impl Fn(&Source) -> bool) -> Self {
        Self {
            entries: STARTERS
                .iter()
                .map(Source::Starter)
                .chain(List::ALL.into_iter().map(Source::List))
                .map(|source| {
                    let on = ticked(&source);
                    (source, on)
                })
                .collect(),
        }
    }

    /// One Hacker News list and nothing else, which is what every brief was
    /// before there was a choice of more.
    pub fn only(list: List) -> Self {
        Self::with(|source| *source == Source::List(list))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Source, bool)> {
        self.entries.iter().map(|(source, on)| (source, *on))
    }

    pub fn ticked(&self) -> Vec<Source> {
        self.iter()
            .filter(|(_, on)| *on)
            .map(|(source, _)| source.clone())
            .collect()
    }

    pub fn state(on: bool) -> RowState {
        if on {
            RowState::Checked
        } else {
            RowState::Unchecked
        }
    }

    pub fn toggle(&mut self, at: usize) {
        if let Some((_, on)) = self.entries.get_mut(at) {
            *on = !*on;
        }
    }

    fn own(&self) -> usize {
        self.iter().filter(|(source, _)| source.is_own()).count()
    }

    pub fn is_full(&self) -> bool {
        self.own() >= MAX_OWN
    }

    /// Adds a feed, ticked, after the ones offered and above the lists, and
    /// says where it went. A feed already listed is ticked where it is.
    pub fn add(&mut self, name: &str, url: &str) -> usize {
        let known = self.iter().position(|(source, _)| source.url() == url);
        if let Some(at) = known {
            self.entries[at].1 = true;
            return at;
        }
        let at = STARTERS.len() + self.own();
        let name = super::clean(name.trim());
        let name = if name.is_empty() {
            super::site_of(url)
        } else {
            name
        };
        let url = url.to_owned();
        self.entries.insert(at, (Source::Own { name, url }, true));
        at
    }

    /// Takes a feed the owner added off the list. The ones offered stay.
    pub fn remove(&mut self, at: usize) {
        if self
            .entries
            .get(at)
            .is_some_and(|(source, _)| source.is_own())
        {
            self.entries.remove(at);
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{MAGIC}\n");
        for (source, on) in self.iter() {
            out.push_str(if on { "on" } else { "off" });
            match source {
                Source::Starter(starter) => out.push_str(&format!("\t{}", starter.saved)),
                Source::List(list) => out.push_str(&format!("\t{}", list.saved())),
                Source::Own { name, url } => out.push_str(&format!("\tfeed\t{name}\t{url}")),
            }
            out.push('\n');
        }
        out.into_bytes()
    }

    /// What was written down, or nothing when it is not a list of sources.
    ///
    /// A feed offered since the choice was made comes back unticked. Nobody
    /// chose it.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if lines.next()? != MAGIC {
            return None;
        }
        let mut read = Self::with(|_| false);
        for line in lines {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                [on, "feed", name, url] if !read.is_full() && url.starts_with("https://") => {
                    let at = read.add(name, url);
                    read.entries[at].1 = on == "on";
                }
                [on, saved] => {
                    let found = read.entries.iter_mut().find(|(source, _)| match source {
                        Source::Starter(starter) => starter.saved == saved,
                        Source::List(list) => list.saved() == saved,
                        Source::Own { .. } => false,
                    });
                    if let Some((_, ticked)) = found {
                        *ticked = on == "on";
                    }
                }
                _ => {}
            }
        }
        Some(read)
    }
}

#[cfg(test)]
mod tests {
    use super::{List, Source, Sources, MAX_OWN};

    #[test]
    fn a_reader_that_never_chose_gets_a_mix_rather_than_one_site() {
        let names: Vec<_> = Sources::default()
            .ticked()
            .iter()
            .map(|source| source.label().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                "Global Voices",
                "The Conversation",
                "NASA Science",
                "Hacker News"
            ]
        );
    }

    #[test]
    fn a_choice_reads_back_as_it_was_written() {
        let mut sources = Sources::default();
        let at = sources.add("The Tide\tLetter", "https://tide.example/feed");
        sources.toggle(0);
        let off = sources.add("Another", "https://another.example/feed");
        sources.toggle(off);
        let read = Sources::decode(&sources.encode()).expect("the choice was lost");
        assert_eq!(read, sources);
        assert_eq!(read.entries[at].0.label(), "The Tide Letter");
        assert!(Sources::decode(b"something else").is_none());
        assert!(Sources::decode(b"\xff").is_none());
    }

    #[test]
    fn a_feed_added_twice_is_ticked_where_it_already_is() {
        let mut sources = Sources::only(List::Ask);
        let at = sources.add("Tide", "https://tide.example/feed");
        sources.toggle(at);
        assert_eq!(sources.add("Tide", "https://tide.example/feed"), at);
        assert!(sources.entries[at].1);
        assert_eq!(sources.add("NASA", "https://science.nasa.gov/feed/"), 2);
        assert_eq!(sources.own(), 1);
    }

    #[test]
    fn only_a_feed_the_owner_added_can_be_taken_off_the_list() {
        let mut sources = Sources::default();
        let offered = sources.entries.len();
        sources.remove(0);
        assert_eq!(sources.entries.len(), offered);
        let at = sources.add("Tide", "https://tide.example/feed");
        sources.remove(at);
        assert_eq!(sources.entries.len(), offered);
    }

    #[test]
    fn a_saved_list_of_too_many_feeds_is_cut_to_what_fits() {
        let mut text = "brief-sources-v1\n".to_owned();
        for index in 0..MAX_OWN + 4 {
            text.push_str(&format!(
                "on\tfeed\tTide {index}\thttps://t{index}.example/\n"
            ));
        }
        let read = Sources::decode(text.as_bytes()).unwrap();
        assert_eq!(read.own(), MAX_OWN);
        assert!(!read
            .iter()
            .any(|(source, on)| on && matches!(source, Source::List(_))));
    }
}
