//! What the person who set the board up chose, and how it is kept.

use crate::time::{ClockFace, ClocksChange, Parts};
use kobo_json::{ObjectBuilder, Value};

/// The longest link the reader can fetch.
pub const LONGEST_LINK: usize = 2048;

/// When the board is white letters on black.
///
/// The board is a picture, which the reader's dark appearance leaves as it is,
/// so the board has a choice of its own.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WhiteLetters {
    #[default]
    Never,
    AtNight,
    Always,
}

// Each of these is a separate switch on the settings screen.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Settings {
    /// A calendar's private address, always `https://`.
    pub link: Option<String>,
    pub clock: ClockFace,
    /// "December 2, 2026" in place of "2 December 2026".
    pub month_first: bool,
    /// The day's name changes at midnight in place of when morning begins.
    pub at_midnight: bool,
    pub sideways: bool,
    pub tomorrow: bool,
    pub parts: Parts,
    pub change: ClocksChange,
    pub white: WhiteLetters,
    /// Somebody has shown the board once, so the app opens on it.
    pub ready: bool,
}

impl Settings {
    pub fn encode(&self) -> String {
        let clock = match self.clock {
            ClockFace::Off => "off",
            ClockFace::Twelve => "12",
            ClockFace::TwentyFour => "24",
        };
        let change = ClocksChange::ALL
            .iter()
            .position(|change| *change == self.change)
            .and_then(|at| u32::try_from(at).ok())
            .unwrap_or(0);
        ObjectBuilder::new()
            .set("link", self.link.as_deref().unwrap_or_default())
            .set("clock", clock)
            .set("month_first", self.month_first)
            .set("at_midnight", self.at_midnight)
            .set("sideways", self.sideways)
            .set("tomorrow", self.tomorrow)
            .set("morning", u32::from(self.parts.morning))
            .set("evening", u32::from(self.parts.evening))
            .set("night", u32::from(self.parts.night))
            .set("change", change)
            .set(
                "white",
                match self.white {
                    WhiteLetters::Never => "never",
                    WhiteLetters::AtNight => "night",
                    WhiteLetters::Always => "always",
                },
            )
            .set("ready", self.ready)
            .build()
            .to_json()
    }

    /// Reads kept settings. Anything missing or out of bounds takes the value
    /// a new board has, so a record from an older version still opens.
    pub fn decode(text: &str) -> Option<Self> {
        let kept = kobo_json::parse(text).ok()?;
        if !matches!(kept, Value::Object(_)) {
            return None;
        }
        let on = |key: &str| kept.get(key).and_then(Value::as_bool).unwrap_or(false);
        let minute = |key: &str, (first, last): (u16, u16), usual: u16| {
            kept.get(key)
                .and_then(Value::as_i64)
                .and_then(|minute| u16::try_from(minute).ok())
                .filter(|minute| (first..=last).contains(minute))
                .unwrap_or(usual)
        };
        let usual = Parts::default();
        Some(Self {
            link: kept
                .get("link")
                .and_then(Value::as_str)
                .and_then(|link| secure_link(link).ok()),
            clock: match kept.get("clock").and_then(Value::as_str) {
                Some("off") => ClockFace::Off,
                Some("24") => ClockFace::TwentyFour,
                _ => ClockFace::Twelve,
            },
            month_first: on("month_first"),
            at_midnight: on("at_midnight"),
            sideways: on("sideways"),
            tomorrow: on("tomorrow"),
            parts: Parts {
                morning: minute("morning", Parts::MORNING, usual.morning),
                evening: minute("evening", Parts::EVENING, usual.evening),
                night: minute("night", Parts::NIGHT, usual.night),
            },
            change: kept
                .get("change")
                .and_then(Value::as_i64)
                .and_then(|at| usize::try_from(at).ok())
                .and_then(|at| ClocksChange::ALL.get(at).copied())
                .unwrap_or_default(),
            white: match kept.get("white").and_then(Value::as_str) {
                Some("night") => WhiteLetters::AtNight,
                Some("always") => WhiteLetters::Always,
                _ => WhiteLetters::Never,
            },
            ready: on("ready"),
        })
    }
}

/// A calendar link in the one form the reader can fetch.
///
/// Calendar services hand out `webcal://` for the same address, and people
/// leave the front off when they type one.
pub fn secure_link(typed: &str) -> Result<String, &'static str> {
    let typed = typed.trim();
    let lower = typed.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        return Err("The link has to begin with https://.");
    } else if lower.starts_with("https://") {
        &typed["https://".len()..]
    } else if lower.starts_with("webcal://") {
        &typed["webcal://".len()..]
    } else if lower.contains("://") {
        return Err("The link has to begin with https://.");
    } else {
        typed
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let named =
        host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && !host.contains('@');
    if !named
        || rest
            .chars()
            .any(|letter| letter.is_whitespace() || letter.is_control())
    {
        return Err("That is not a web address. Copy the calendar's link again.");
    }
    let link = format!("https://{rest}");
    if link.len() > LONGEST_LINK {
        return Err("That link is too long for the reader.");
    }
    Ok(link)
}

/// The host a link points at, which is all of it the settings show.
///
/// The rest of a private calendar link opens the calendar for anybody who
/// reads it, so it is not left on a screen in a shared room.
pub fn host(link: &str) -> &str {
    link.trim_start_matches("https://")
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
}

/// The link in a sent text file that holds nothing else.
pub fn only_a_link(text: &str) -> Option<String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let lower = text.to_ascii_lowercase();
    let linked = lower.starts_with("https://") || lower.starts_with("webcal://");
    (linked && !text.contains(char::is_whitespace))
        .then(|| secure_link(text).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_as_they_were_kept() {
        let settings = Settings {
            link: Some("https://calendar.example/private/basic.ics".to_owned()),
            clock: ClockFace::TwentyFour,
            month_first: true,
            at_midnight: true,
            sideways: true,
            tomorrow: true,
            parts: Parts {
                morning: 7 * 60,
                evening: 17 * 60 + 30,
                night: 21 * 60,
            },
            change: ClocksChange::NewZealand,
            white: WhiteLetters::AtNight,
            ready: true,
        };
        assert_eq!(Settings::decode(&settings.encode()), Some(settings));
    }

    #[test]
    fn an_older_or_damaged_record_opens_with_the_usual_values() {
        let old = Settings::decode(r#"{"clock":"24","ready":true}"#).expect("an older record");
        assert_eq!(old.clock, ClockFace::TwentyFour);
        assert_eq!(old.parts, Parts::default());
        assert!(old.ready);
        let wild = Settings::decode(r#"{"morning":1400,"night":-3,"change":99,"link":"ftp://x"}"#)
            .expect("a record with wild values");
        assert_eq!(
            wild,
            Settings {
                link: None,
                ..Settings::default()
            }
        );
        assert_eq!(Settings::decode("not a record"), None);
        assert_eq!(Settings::decode("[1,2]"), None);
    }

    #[test]
    fn a_link_is_kept_only_in_the_form_the_reader_can_fetch() {
        assert_eq!(
            secure_link(" webcal://calendar.example/a.ics "),
            Ok("https://calendar.example/a.ics".to_owned())
        );
        assert_eq!(
            secure_link("calendar.example/a.ics"),
            Ok("https://calendar.example/a.ics".to_owned())
        );
        assert!(secure_link("http://calendar.example/a.ics").is_err());
        assert!(secure_link("file:///etc/passwd").is_err());
        assert!(secure_link("my calendar").is_err());
        assert!(secure_link("").is_err());
        assert!(secure_link("https://user@calendar.example/a").is_err());
        assert!(secure_link(&format!("https://a.example/{}", "x".repeat(LONGEST_LINK))).is_err());
    }

    #[test]
    fn only_the_host_of_a_private_link_is_shown() {
        assert_eq!(
            host("https://calendar.example/private-1234/basic.ics"),
            "calendar.example"
        );
    }

    #[test]
    fn a_text_file_is_a_link_only_when_it_holds_nothing_else() {
        assert_eq!(
            only_a_link("webcal://calendar.example/a.ics\n"),
            Some("https://calendar.example/a.ics".to_owned())
        );
        assert_eq!(
            only_a_link("2026-12-27 See https://calendar.example/a.ics"),
            None
        );
        assert_eq!(
            only_a_link("https://a.example/one\nhttps://a.example/two"),
            None
        );
    }
}
