//! Light, dark, or whichever suits the hour: the owner's choice in Settings.
//!
//! One word in the Settings application's own saved state, like the other
//! choices it keeps there, so Settings changes it with an ordinary save and
//! no request of its own. The runtime reads it back whenever it looks at the
//! clock, which is what lets "auto" turn the screen at dusk with nothing
//! asking it to.

use std::path::Path;

use kobo_policy::sun::Night;
use kobo_ui::Scheme;

/// Where Settings keeps the choice, under the installation.
pub const APPEARANCE_FILE: &str = "state/settings/appearance";

/// The key Settings saves the choice under.
pub const APPEARANCE_KEY: &str = "appearance";

/// What the owner picked.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Choice {
    /// Ink on paper, always. What a reader that was never asked does.
    #[default]
    Light,
    /// Paper on ink, always.
    Dark,
    /// Dark from sunset to sunrise.
    Auto,
}

impl Choice {
    /// The word kept for this choice.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Auto => "auto",
        }
    }

    /// The choice a kept word stands for. Anything else is no choice.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::Light, Self::Dark, Self::Auto]
            .into_iter()
            .find(|choice| choice.word() == word.trim())
    }
}

/// The owner's choice, read afresh. A missing file, or one holding anything
/// but one of the three words, is a reader nobody asked, and stays light.
#[must_use]
pub fn chosen(root: &Path) -> Choice {
    std::fs::read_to_string(root.join(APPEARANCE_FILE))
        .ok()
        .and_then(|text| Choice::from_word(&text))
        .unwrap_or_default()
}

/// How the screen is shown at `minute` of the local day.
#[must_use]
pub const fn scheme(choice: Choice, night: Night, minute: u16) -> Scheme {
    match choice {
        Choice::Light => Scheme::Light,
        Choice::Dark => Scheme::Dark,
        Choice::Auto => {
            if night.holds(minute) {
                Scheme::Dark
            } else {
                Scheme::Light
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_nobody_asked_stays_light() {
        let root = std::env::temp_dir().join(format!("kobod-appearance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(chosen(&root), Choice::Light);

        let file = root.join(APPEARANCE_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "midnight blue\n").unwrap();
        assert_eq!(
            chosen(&root),
            Choice::Light,
            "a word nobody offered is no choice"
        );

        for choice in [Choice::Light, Choice::Dark, Choice::Auto] {
            std::fs::write(&file, format!("{}\n", choice.word())).unwrap();
            assert_eq!(chosen(&root), choice);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn light_and_dark_do_not_look_at_the_clock() {
        for minute in [0, 6 * 60, 12 * 60, 23 * 60 + 59] {
            assert_eq!(
                scheme(Choice::Light, Night::BY_THE_CLOCK, minute),
                Scheme::Light
            );
            assert_eq!(
                scheme(Choice::Dark, Night::BY_THE_CLOCK, minute),
                Scheme::Dark
            );
        }
    }

    #[test]
    fn an_automatic_screen_is_dark_from_the_evening_through_midnight_to_the_morning() {
        let at =
            |hour: u16, minute: u16| scheme(Choice::Auto, Night::BY_THE_CLOCK, hour * 60 + minute);
        assert_eq!(at(18, 59), Scheme::Light);
        assert_eq!(at(19, 0), Scheme::Dark);
        assert_eq!(at(23, 59), Scheme::Dark);
        assert_eq!(at(0, 0), Scheme::Dark);
        assert_eq!(at(6, 59), Scheme::Dark);
        assert_eq!(at(7, 0), Scheme::Light);
        assert_eq!(at(12, 0), Scheme::Light);
    }
}
