//! The feeds a paper is made from: a short list that has been checked, and
//! whatever the owner sends.
//!
//! Every starter feed was read over HTTPS on 25 December 2026 and carries its
//! stories whole. A feed of headlines makes a list of links, and a paper has
//! nowhere to send anybody. `tools/check-feeds.py` runs the same check again.

use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::clock::Snapshot;

/// The sections a paper can have, in the order it prints them.
pub const SECTIONS: [&str; 7] = [
    "World",
    "Reporting",
    "Science",
    "Environment",
    "Technology",
    "Arts and ideas",
    YOURS,
];

/// The section stories from the owner's own feeds go in.
pub const YOURS: &str = "Your feeds";

/// The most feeds of the owner's own that are kept. Every one of them is
/// asked each morning, and a paper that takes ten minutes to make is not read.
pub const MOST_OWN: usize = 60;

/// One checked feed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Starter {
    /// What the choice is saved under. Never reused for another feed.
    pub key: &'static str,
    pub section: &'static str,
    pub name: &'static str,
    /// What the publisher prints, in a few words.
    pub about: &'static str,
    pub url: &'static str,
    /// Ticked the first time the app opens.
    pub first: bool,
}

const fn starter(
    key: &'static str,
    section: &'static str,
    name: &'static str,
    about: &'static str,
    url: &'static str,
    first: bool,
) -> Starter {
    Starter {
        key,
        section,
        name,
        about,
        url,
        first,
    }
}

/// The checked list, a section at a time.
pub const STARTERS: [Starter; 16] = [
    starter(
        "globalvoices",
        "World",
        "Global Voices",
        "Reports by local writers, many of them translated",
        "https://globalvoices.org/feed/",
        true,
    ),
    starter(
        "conversation",
        "World",
        "The Conversation",
        "News explained by academics",
        "https://theconversation.com/global/articles.atom",
        false,
    ),
    starter(
        "propublica",
        "Reporting",
        "ProPublica",
        "Investigations, United States",
        "https://www.propublica.org/feeds/propublica/main",
        true,
    ),
    starter(
        "19th",
        "Reporting",
        "The 19th",
        "Politics and policy, United States",
        "https://19thnews.org/feed/",
        false,
    ),
    starter(
        "mitnews",
        "Science",
        "MIT News",
        "Research from the university",
        "https://news.mit.edu/rss/feed",
        true,
    ),
    starter(
        "conversation-health",
        "Science",
        "The Conversation, health",
        "Medicine explained by academics",
        "https://theconversation.com/us/health/articles.atom",
        false,
    ),
    starter(
        "grist",
        "Environment",
        "Grist",
        "Climate reporting, United States",
        "https://grist.org/feed/",
        true,
    ),
    starter(
        "conversation-environment",
        "Environment",
        "The Conversation, environment",
        "Climate and nature explained by academics",
        "https://theconversation.com/uk/environment/articles.atom",
        false,
    ),
    starter(
        "spectrum",
        "Technology",
        "IEEE Spectrum",
        "Engineering and computing",
        "https://spectrum.ieee.org/feeds/feed.rss",
        true,
    ),
    starter(
        "eff",
        "Technology",
        "Electronic Frontier Foundation",
        "Privacy and law online",
        "https://www.eff.org/rss/updates.xml",
        false,
    ),
    starter(
        "register",
        "Technology",
        "The Register",
        "Computing industry news",
        "https://www.theregister.com/headlines.atom",
        false,
    ),
    starter(
        "conversation-technology",
        "Technology",
        "The Conversation, technology",
        "Technology explained by academics",
        "https://theconversation.com/us/technology/articles.atom",
        false,
    ),
    starter(
        "jstor",
        "Arts and ideas",
        "JSTOR Daily",
        "History and ideas, with their sources",
        "https://daily.jstor.org/feed/",
        true,
    ),
    starter(
        "lithub",
        "Arts and ideas",
        "Literary Hub",
        "Books and writers",
        "https://lithub.com/feed/",
        false,
    ),
    starter(
        "openculture",
        "Arts and ideas",
        "Open Culture",
        "Film, music, art and history",
        "https://www.openculture.com/feed",
        false,
    ),
    starter(
        "conversation-arts",
        "Arts and ideas",
        "The Conversation, arts",
        "Culture explained by academics",
        "https://theconversation.com/uk/arts/articles.atom",
        false,
    ),
];

/// A feed the owner sent in a list of their own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Own {
    pub name: String,
    pub url: String,
    pub on: bool,
}

/// One feed to be asked this morning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Source {
    pub section: &'static str,
    pub name: String,
    pub url: String,
}

/// How long a paper may be, in minutes.
pub const LENGTHS: [u32; 4] = [15, 30, 45, 60];

/// What the owner has chosen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Choices {
    /// The keys of the starter feeds that are ticked.
    pub starters: Vec<String>,
    pub own: Vec<Own>,
    pub minutes: u32,
    pub pictures: bool,
    /// Whether the front page is the printed one or a list.
    pub printed: bool,
    /// Whether the owner has been through the first choice. Until then no
    /// paper is made, because nobody has said what should be in it.
    pub settled: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            starters: STARTERS
                .iter()
                .filter(|starter| starter.first)
                .map(|starter| starter.key.to_owned())
                .collect(),
            own: Vec::new(),
            minutes: 30,
            pictures: true,
            printed: true,
            settled: false,
        }
    }
}

impl Choices {
    #[must_use]
    pub fn has(&self, key: &str) -> bool {
        self.starters.iter().any(|chosen| chosen == key)
    }

    /// Ticks a starter feed, or takes the tick away.
    pub fn flip(&mut self, key: &str) {
        if self.has(key) {
            self.starters.retain(|chosen| chosen != key);
        } else {
            self.starters.push(key.to_owned());
        }
    }

    /// How many feeds a paper would be made from.
    #[must_use]
    pub fn count(&self) -> usize {
        STARTERS
            .iter()
            .filter(|starter| self.has(starter.key))
            .count()
            + self.own.iter().filter(|own| own.on).count()
    }

    /// The feeds to ask, in the order the sections are printed.
    #[must_use]
    pub fn sources(&self) -> Vec<Source> {
        let starters = STARTERS
            .iter()
            .filter(|starter| self.has(starter.key))
            .map(|starter| Source {
                section: starter.section,
                name: starter.name.to_owned(),
                url: starter.url.to_owned(),
            });
        let own = self.own.iter().filter(|own| own.on).map(|own| Source {
            section: YOURS,
            name: own.name.clone(),
            url: own.url.clone(),
        });
        starters.chain(own).collect()
    }

    /// Adds the feeds in a list the owner sent. Returns how many were new.
    ///
    /// Only addresses over HTTPS are taken, because the runtime fetches
    /// nothing else, and a feed that could never be read would be reported
    /// missing from every paper.
    pub fn add(&mut self, feeds: &[kobo_opml::Feed]) -> usize {
        let before = self.own.len();
        for feed in feeds {
            let known = self.own.iter().any(|own| own.url == feed.url)
                || STARTERS.iter().any(|starter| starter.url == feed.url);
            if known || self.own.len() >= MOST_OWN || !feed.url.starts_with("https://") {
                continue;
            }
            let name = feed.title.split_whitespace().collect::<Vec<_>>().join(" ");
            let name = crate::tidy::cut(&name, 80);
            self.own.push(Own {
                name: if name.is_empty() {
                    host(&feed.url).to_owned()
                } else {
                    name.to_owned()
                },
                url: feed.url.clone(),
                on: true,
            });
        }
        self.own.len() - before
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let own: Vec<Value> = self
            .own
            .iter()
            .map(|own| {
                ObjectBuilder::new()
                    .set("name", own.name.as_str())
                    .set("url", own.url.as_str())
                    .set("on", own.on)
                    .build()
            })
            .collect();
        let starters: Vec<Value> = self
            .starters
            .iter()
            .map(|key| Value::from(key.as_str()))
            .collect();
        ObjectBuilder::new()
            .set("version", 1_u32)
            .set("starters", starters)
            .set("own", own)
            .set("minutes", self.minutes)
            .set("pictures", self.pictures)
            .set("printed", self.printed)
            .set("settled", self.settled)
            .build()
            .to_json()
            .into_bytes()
    }

    /// Reads saved choices back. Anything missing takes its usual value, so a
    /// choice added later does not cost the owner the ones already made.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        root.get("version")?.as_i64()?;
        let usual = Self::default();
        let truth = |key: &str, otherwise: bool| {
            root.get(key).and_then(Value::as_bool).unwrap_or(otherwise)
        };
        let starters = match root.get("starters").and_then(Value::as_array) {
            Some(keys) => keys
                .iter()
                .filter_map(Value::as_str)
                // A feed taken off the list in a later version is let go of.
                .filter(|key| STARTERS.iter().any(|starter| starter.key == *key))
                .map(str::to_owned)
                .collect(),
            None => usual.starters,
        };
        let own = root
            .get("own")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|own| {
                Some(Own {
                    name: own.get("name")?.as_str()?.to_owned(),
                    url: own.get("url")?.as_str()?.to_owned(),
                    on: own.get("on").and_then(Value::as_bool).unwrap_or(true),
                })
            })
            .take(MOST_OWN)
            .collect();
        let minutes = root
            .get("minutes")
            .and_then(Value::as_i64)
            .and_then(|minutes| u32::try_from(minutes).ok())
            .filter(|minutes| LENGTHS.contains(minutes))
            .unwrap_or(usual.minutes);
        Some(Self {
            starters,
            own,
            minutes,
            pictures: truth("pictures", usual.pictures),
            printed: truth("printed", usual.printed),
            settled: truth("settled", usual.settled),
        })
    }
}

/// The site an address is on, for a feed that came without a name.
#[must_use]
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

/// The hour a paper's day begins. Somebody still up at one in the morning is
/// reading last night's paper, not early for the next one.
const DAY_BEGINS: u64 = 4;

/// The moment whose calendar day is the day of the paper made at `now`.
#[must_use]
pub fn paper_day(now: Snapshot) -> Snapshot {
    Snapshot {
        unix_millis: now.unix_millis.saturating_sub(DAY_BEGINS * 3_600_000),
        ..now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(url: &str, title: &str) -> kobo_opml::Feed {
        kobo_opml::Feed {
            url: url.to_owned(),
            title: title.to_owned(),
            site: String::new(),
        }
    }

    #[test]
    fn every_starter_feed_is_read_over_https_and_is_in_a_section() {
        for starter in STARTERS {
            assert!(starter.url.starts_with("https://"), "{}", starter.name);
            assert!(SECTIONS.contains(&starter.section), "{}", starter.name);
            assert_eq!(
                STARTERS
                    .iter()
                    .filter(|other| other.key == starter.key || other.url == starter.url)
                    .count(),
                1,
                "{}",
                starter.name
            );
        }
    }

    #[test]
    fn choices_come_back_as_they_were_left() {
        let mut choices = Choices {
            minutes: 45,
            pictures: false,
            settled: true,
            ..Choices::default()
        };
        choices.flip("eff");
        choices.flip("grist");
        choices.add(&[feed(
            "https://harbour.example/feed",
            "Harbour \u{201c}News\u{201d}",
        )]);
        choices.own[0].on = false;
        assert_eq!(Choices::decode(&choices.encode()), Some(choices));
    }

    #[test]
    fn choices_saved_by_an_older_version_take_the_usual_values_for_the_rest() {
        let old = Choices::decode(br#"{"version":1,"starters":["eff","gone-feed"],"minutes":7}"#)
            .expect("choices");
        assert_eq!(old.starters, ["eff"]);
        assert_eq!(old.minutes, 30);
        assert!(old.pictures && old.printed && !old.settled);
        assert_eq!(Choices::decode(b"not json"), None);
        assert_eq!(Choices::decode(b"{}"), None);
    }

    #[test]
    fn a_sent_list_adds_each_new_secure_feed_once() {
        let mut choices = Choices::default();
        let sent = [
            feed("https://one.example/rss", "One"),
            feed("https://one.example/rss", "One again"),
            feed("http://plain.example/rss", "Not secure"),
            feed("https://www.two.example/feed", "  "),
            feed(STARTERS[0].url, "Already on the list"),
        ];
        assert_eq!(choices.add(&sent), 2);
        assert_eq!(choices.own[1].name, "two.example");
        assert_eq!(choices.add(&sent), 0);
        assert_eq!(
            choices.sources().last().map(|source| source.section),
            Some(YOURS)
        );
    }

    #[test]
    fn a_paper_opened_after_midnight_still_belongs_to_the_day_before() {
        let at = |stamp: &str| {
            paper_day(Snapshot {
                unix_millis: kobo_sdk::when::stamp_millis(stamp).expect("a stamp"),
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .date()
            .expect("a date")
            .day
        };
        assert_eq!(at("2026-12-25T01:30:00Z"), 24);
        assert_eq!(at("2026-12-25T04:00:00Z"), 25);
    }
}
