//! What the reader has chosen: pictures, how lists are drawn, and how much of
//! the account is kept to read without Wi-Fi. Kept in the store so it
//! survives a restart, and read back before anything is drawn.

/// The store key the switches are kept under.
pub const KEY: &str = "settings";

/// How many of the latest articles may be kept offline, to choose from.
pub const KEEP_CHOICES: [u8; 4] = [5, 10, 20, 40];
/// How old, in days, an article may be and still be kept; zero is any age.
pub const AGE_CHOICES: [u8; 5] = [1, 3, 7, 30, 0];

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    /// Pictures in articles. On until the reader turns them off.
    pub images: bool,
    /// A small picture beside each article in a list.
    pub thumbnails: bool,
    /// Articles and their pictures kept on the reader when the app opens, to
    /// be read without Wi-Fi.
    pub offline: bool,
    /// Lists of articles, feeds and bookmarks drawn as a grid of cards
    /// instead of rows.
    pub grid: bool,
    /// How many of the latest articles are kept when `offline` is on. Feeds
    /// set to be always available offline keep theirs on top of these.
    pub keep_latest: u8,
    /// An article published longer ago than this many days is not kept; zero
    /// keeps articles of any age.
    pub max_age_days: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            images: true,
            thumbnails: true,
            offline: false,
            grid: false,
            keep_latest: 10,
            max_age_days: 0,
        }
    }
}

impl Settings {
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        let bits: String = [self.images, self.thumbnails, self.offline, self.grid]
            .into_iter()
            .map(|on| if on { '1' } else { '0' })
            .collect();
        format!("{bits};{};{}", self.keep_latest, self.max_age_days).into_bytes()
    }

    /// Reads the settings back; anything else is the defaults, which is also
    /// what a reader who has never chosen anything gets.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Self::default();
        };
        // Three or four switches were kept before the limits existed.
        let mut parts = text.split(';');
        let (bits, keep, age) = (parts.next().unwrap_or_default(), parts.next(), parts.next());
        let bits = bits.as_bytes();
        let switch = |at: usize| match bits.get(at) {
            Some(b'1') => Some(true),
            Some(b'0') => Some(false),
            _ => None,
        };
        let (Some(images), Some(thumbnails), Some(offline)) = (switch(0), switch(1), switch(2))
        else {
            return Self::default();
        };
        if bits.len() > 4 || (bits.len() == 4 && switch(3).is_none()) || parts.next().is_some() {
            return Self::default();
        }
        let defaults = Self::default();
        Self {
            images,
            thumbnails,
            offline,
            grid: switch(3).unwrap_or(false),
            keep_latest: keep
                .and_then(|keep| keep.parse().ok())
                .filter(|keep| KEEP_CHOICES.contains(keep))
                .unwrap_or(defaults.keep_latest),
            max_age_days: age
                .and_then(|age| age.parse().ok())
                .filter(|age| AGE_CHOICES.contains(age))
                .unwrap_or(defaults.max_age_days),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_in_articles_and_lists_are_on_until_turned_off() {
        let settings = Settings::default();
        assert!(settings.images && settings.thumbnails && !settings.offline);
        assert_eq!(Settings::decode(b""), settings);
        assert_eq!(Settings::decode(b"1x0"), settings);
        // What an older version kept still reads, with the grid and limits at
        // their defaults.
        assert_eq!(Settings::decode(b"110"), settings);
        assert!(Settings::decode(b"0101").grid);
    }

    #[test]
    fn the_switches_and_limits_survive_a_round_trip() {
        for bits in 0..16u8 {
            for keep in KEEP_CHOICES {
                for age in AGE_CHOICES {
                    let settings = Settings {
                        images: bits & 1 != 0,
                        thumbnails: bits & 2 != 0,
                        offline: bits & 4 != 0,
                        grid: bits & 8 != 0,
                        keep_latest: keep,
                        max_age_days: age,
                    };
                    assert_eq!(Settings::decode(&settings.encode()), settings);
                }
            }
        }
    }

    #[test]
    fn a_limit_that_is_not_on_offer_reads_as_the_default() {
        let settings = Settings::decode(b"1100;7;2");
        assert_eq!(settings.keep_latest, Settings::default().keep_latest);
        assert_eq!(settings.max_age_days, Settings::default().max_age_days);
        assert_eq!(Settings::decode(b"1100;20;3;9"), Settings::default());
        assert_eq!(Settings::decode(b"1100;20;3").keep_latest, 20);
    }
}
