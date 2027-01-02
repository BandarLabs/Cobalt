//! How the reader writes a time of day: 14:30, or 2:30 PM.
//!
//! One choice for the whole reader, made in Settings. It lives here, under
//! everything else, because the sleeping pictures draw times as well as the
//! band and the applications, and all of them have to agree. Times that are
//! kept or sent stay in the 24-hour form; only what is shown changes.

/// The owner's choice of how a time of day is written.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TimeFormat {
    /// 14:30. What a reader that was never asked shows.
    #[default]
    Hours24,
    /// 2:30 PM.
    Hours12,
}

impl TimeFormat {
    /// The word kept for this choice.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Hours24 => "24",
            Self::Hours12 => "12",
        }
    }

    /// The choice a kept word stands for. Anything else is no choice.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::Hours24, Self::Hours12]
            .into_iter()
            .find(|format| format.word() == word.trim())
    }

    /// A time of day as the owner reads it. Midnight is 12:00 AM and midday
    /// is 12:00 PM, as a clock with twelve hours on it has them.
    #[must_use]
    pub fn time(self, hour: u8, minute: u8) -> String {
        match self {
            Self::Hours24 => format!("{hour:02}:{minute:02}"),
            Self::Hours12 => {
                let half = if hour % 24 < 12 { "AM" } else { "PM" };
                let hour = match hour % 12 {
                    0 => 12,
                    hour => hour,
                };
                format!("{hour}:{minute:02} {half}")
            }
        }
    }

    /// An hour on its own, for a choice of hours: "14" or "2 PM".
    #[must_use]
    pub fn hour(self, hour: u8) -> String {
        match self {
            Self::Hours24 => format!("{hour:02}"),
            Self::Hours12 => self.time(hour, 0).replace(":00", ""),
        }
    }

    /// `text` with every 24-hour time in it written the owner's way.
    ///
    /// For times that arrive already written, such as an appointment in an
    /// imported list, and for sentences of our own that name an hour. Only
    /// two digits, a colon and two digits that make a real time are touched,
    /// and not when more of a figure is attached, so a length such as
    /// 01:02:03 is left alone.
    #[must_use]
    pub fn rewrite(self, text: &str) -> String {
        if self == Self::Hours24 {
            return text.to_owned();
        }
        let bytes = text.as_bytes();
        let attached = |at: Option<usize>| {
            at.and_then(|at| bytes.get(at))
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b':')
        };
        let two = |at: usize| match bytes.get(at..at + 2) {
            Some(&[tens @ b'0'..=b'9', ones @ b'0'..=b'9']) => {
                Some((tens - b'0') * 10 + ones - b'0')
            }
            _ => None,
        };
        let mut written = String::with_capacity(text.len() + 8);
        let mut copied = 0;
        let mut at = 0;
        while at + 5 <= bytes.len() {
            let time = (bytes[at + 2] == b':')
                .then(|| two(at).zip(two(at + 3)))
                .flatten()
                .filter(|(hour, minute)| *hour < 24 && *minute < 60)
                .filter(|_| !attached(at.checked_sub(1)) && !attached(Some(at + 5)));
            if let Some((hour, minute)) = time {
                written.push_str(&text[copied..at]);
                written.push_str(&self.time(hour, minute));
                at += 5;
                copied = at;
            } else {
                at += 1;
            }
        }
        written.push_str(&text[copied..]);
        written
    }
}

#[cfg(test)]
mod tests {
    use super::TimeFormat::{self, Hours12, Hours24};

    #[test]
    fn midnight_and_midday_are_twelve() {
        for (hour, minute, long, short) in [
            (0, 0, "00:00", "12:00 AM"),
            (0, 5, "00:05", "12:05 AM"),
            (9, 41, "09:41", "9:41 AM"),
            (11, 59, "11:59", "11:59 AM"),
            (12, 0, "12:00", "12:00 PM"),
            (13, 7, "13:07", "1:07 PM"),
            (23, 59, "23:59", "11:59 PM"),
        ] {
            assert_eq!(Hours24.time(hour, minute), long);
            assert_eq!(Hours12.time(hour, minute), short);
        }
        assert_eq!(Hours24.hour(0), "00");
        assert_eq!(
            [0, 9, 12, 20].map(|hour| Hours12.hour(hour)),
            ["12 AM", "9 AM", "12 PM", "8 PM"]
        );
    }

    #[test]
    fn a_kept_word_is_read_back_and_anything_else_is_no_choice() {
        for format in [Hours24, Hours12] {
            assert_eq!(TimeFormat::from_word(format.word()), Some(format));
        }
        assert_eq!(TimeFormat::from_word("12\n"), Some(Hours12));
        assert_eq!(TimeFormat::from_word("13"), None);
        assert_eq!(TimeFormat::from_word(""), None);
    }

    #[test]
    fn only_times_of_day_in_a_line_are_rewritten() {
        let line = "06:00 weather, 16:00 daylight, midnight moons.";
        assert_eq!(Hours24.rewrite(line), line);
        assert_eq!(
            Hours12.rewrite(line),
            "6:00 AM weather, 4:00 PM daylight, midnight moons."
        );
        assert_eq!(Hours12.rewrite("13:30"), "1:30 PM");
        for left in ["01:02:03", "AA:12:30", "24:00", "12:60", "9:30", "café", ""] {
            assert_eq!(Hours12.rewrite(left), left);
        }
        assert_eq!(Hours12.rewrite("São Paulo – 18:20"), "São Paulo – 6:20 PM");
    }
}
