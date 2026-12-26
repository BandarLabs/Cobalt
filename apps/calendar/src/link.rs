//! Private calendar links, and the text file they are sent in.
//!
//! Whoever holds one of these links can read the calendar behind it, so the
//! reader keeps them the way it would keep a password. The type below cannot be
//! printed by accident, and no message made here repeats any part of a link.

use kobo_sdk::MAX_URL_LEN;
use std::fmt;

/// The link to a calendar.
#[derive(Clone, Eq, PartialEq)]
pub struct Secret(String);

impl Secret {
    /// The link itself, for the request and for the reader's own store.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Takes a link from the owner's file.
    ///
    /// Calendars hand out `webcal` links, which are ordinary web addresses
    /// under another name. A link written without encryption is asked for with
    /// it: the address is a secret and must not cross the network in the open.
    pub fn read(written: &str) -> Result<Self, Unusable> {
        let (scheme, rest) = written.split_once("://").ok_or(Unusable::NotALink)?;
        if !SCHEMES
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
        {
            return Err(Unusable::NotALink);
        }
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if host.contains('@') {
            return Err(Unusable::SignIn);
        }
        let plain = rest
            .chars()
            .all(|letter| letter.is_ascii_graphic() && !matches!(letter, '"' | '<' | '>' | '\\'));
        if host.is_empty() || !plain {
            return Err(Unusable::NotALink);
        }
        // The part after a hash is for a browser and is never sent.
        let rest = rest.split('#').next().unwrap_or(rest);
        let link = format!("https://{rest}");
        if link.len() > MAX_URL_LEN {
            return Err(Unusable::TooLong);
        }
        Ok(Self(link))
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret")
    }
}

const SCHEMES: [&str; 4] = ["https", "webcal", "webcals", "http"];

/// Why a line of the file is not a link the reader can use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unusable {
    NotALink,
    SignIn,
    TooLong,
}

impl Unusable {
    pub const fn said(self) -> &'static str {
        match self {
            Self::NotALink => "has no calendar link the reader can use",
            Self::SignIn => "has a user name in its link, which the reader cannot use",
            Self::TooLong => "has a link that is too long",
        }
    }
}

/// One calendar named in the file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    /// What the owner wrote in front of the link, or nothing.
    pub name: String,
    pub link: Secret,
}

/// What a file of links holds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Links {
    pub links: Vec<Listed>,
    /// The number of each line that could not be used, counted from one, and
    /// why. The line itself is not kept, because it may hold most of a link.
    pub unusable: Vec<(usize, Unusable)>,
}

/// The longest name the reader keeps for a calendar.
pub const NAME_LETTERS: usize = 40;

/// Reads a text file with a link on each line and a name in front if wanted.
pub fn read(text: &str) -> Links {
    let mut found = Links::default();
    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = line
            .split_whitespace()
            .find(|word| word.contains("://"))
            .and_then(|word| line.find(word));
        let Some(at) = at else {
            found.unusable.push((index + 1, Unusable::NotALink));
            continue;
        };
        let (before, rest) = line.split_at(at);
        // A name can stand right against its link, as in `Family,https://`.
        let word = rest.split_whitespace().next().unwrap_or_default();
        let start = SCHEMES
            .iter()
            .filter_map(|scheme| word.to_ascii_lowercase().find(&format!("{scheme}://")))
            .min()
            .unwrap_or(0);
        let (joined, written) = word.split_at(start);
        let written =
            written.trim_matches(|letter: char| matches!(letter, '"' | '\'' | '<' | '>' | ','));
        match Secret::read(written) {
            Ok(secret) => {
                if !found.links.iter().any(|listed| listed.link == secret) {
                    found.links.push(Listed {
                        name: name(&format!("{before}{joined}")),
                        link: secret,
                    });
                }
            }
            Err(why) => found.unusable.push((index + 1, why)),
        }
    }
    found
}

/// A calendar's name as the reader keeps it: one line, no marks around it.
pub fn name(written: &str) -> String {
    let words = written.split_whitespace().collect::<Vec<_>>().join(" ");
    let edge = |letter: char| {
        letter.is_whitespace() || matches!(letter, ':' | '=' | ',' | ';' | '|' | '"' | '\'' | '<')
    };
    let short: String = words
        .trim_matches(edge)
        .chars()
        .filter(|letter| !letter.is_control())
        .take(NAME_LETTERS)
        .collect();
    short.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(text: &str) -> Listed {
        let found = read(text);
        assert!(found.unusable.is_empty());
        assert_eq!(found.links.len(), 1);
        found.links[0].clone()
    }

    #[test]
    fn a_link_can_stand_alone_or_after_a_name() {
        assert_eq!(only("https://a.example/x.ics").name, "");
        for line in [
            "Family https://a.example/x.ics",
            "Family: https://a.example/x.ics",
            "Family, https://a.example/x.ics",
            "Family,https://a.example/x.ics",
            "Family = \"https://a.example/x.ics\"",
            "\u{feff}Family\thttps://a.example/x.ics\r",
        ] {
            let listed = only(line);
            assert_eq!(listed.name, "Family", "{line}");
            assert_eq!(listed.link.expose(), "https://a.example/x.ics", "{line}");
        }
    }

    #[test]
    fn a_link_from_any_calendar_is_asked_for_over_an_encrypted_connection() {
        for scheme in ["webcal", "WEBCAL", "webcals", "http", "https"] {
            let link = Secret::read(&format!("{scheme}://a.example/x.ics")).expect("a link");
            assert_eq!(link.expose(), "https://a.example/x.ics");
        }
    }

    #[test]
    fn a_line_that_cannot_be_used_is_told_by_its_number_and_never_repeated() {
        let found = read(
            "# My calendars\n\nWork https://me:hush@a.example/private-1\nftp://a.example/private-2\nno link here\nhttps:///private-3",
        );
        assert!(found.links.is_empty());
        assert_eq!(
            found.unusable,
            [
                (3, Unusable::SignIn),
                (4, Unusable::NotALink),
                (5, Unusable::NotALink),
                (6, Unusable::NotALink)
            ]
        );
        let shown = format!("{found:?}");
        assert!(!shown.contains("private") && !shown.contains("hush"));
    }

    #[test]
    fn a_link_does_not_show_itself_when_it_is_printed() {
        let listed = only("Family https://a.example/private-abc/basic.ics");
        let shown = format!("{listed:?} {:?}", Some(&listed.link));
        assert!(!shown.contains("private-abc") && !shown.contains("a.example"));
    }

    #[test]
    fn a_link_too_long_to_send_is_refused() {
        let long = format!("https://a.example/{}", "x".repeat(MAX_URL_LEN));
        assert_eq!(Secret::read(&long), Err(Unusable::TooLong));
    }

    #[test]
    fn the_same_link_twice_is_one_calendar() {
        let found = read("One webcal://a.example/x\nTwo https://a.example/x#top");
        assert_eq!(found.links.len(), 1);
        assert_eq!(found.links[0].name, "One");
    }

    #[test]
    fn a_name_is_kept_short_and_on_one_line() {
        assert_eq!(name("  School \t run : "), "School run");
        assert_eq!(name(&"n".repeat(99)).chars().count(), NAME_LETTERS);
    }
}
