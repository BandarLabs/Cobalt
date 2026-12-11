//! What the reader has chosen: whether lists show covers, whether books are a
//! list or a grid, and how hard comics are squeezed. Kept in the store so they survive a restart, and read back
//! before anything is drawn.

/// The store key the choices are kept under.
pub const KEY: &str = "settings";

/// How hard the server squeezes a comic's pages before sending them. The
/// words are the ones the server's own routes use.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Quality {
    High,
    #[default]
    Balanced,
    Small,
    Tiny,
}

impl Quality {
    pub const ALL: [Self; 4] = [Self::High, Self::Balanced, Self::Small, Self::Tiny];

    /// The word the server's routes use.
    #[must_use]
    pub const fn param(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Balanced => "balanced",
            Self::Small => "small",
            Self::Tiny => "tiny",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::High => "High",
            Self::Balanced => "Balanced",
            Self::Small => "Small",
            Self::Tiny => "Tiny",
        }
    }

    /// What the choice costs and buys, in a line.
    #[must_use]
    pub const fn hint(self) -> &'static str {
        match self {
            Self::High => {
                "Colour, larger than the screen so you can zoom in. The biggest download."
            }
            Self::Balanced => "Colour, sized to this screen. A good place to start.",
            Self::Small => "Greyscale, sized to this screen. Much smaller than the original.",
            Self::Tiny => "Greyscale at a lower resolution. The smallest download.",
        }
    }

    #[must_use]
    pub fn from_param(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|quality| quality.param() == word)
    }

    /// The next choice, wrapping from the smallest back to the largest.
    #[must_use]
    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|q| *q == self).unwrap_or(1);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

/// A part of the Home tab. Each is shown or hidden, and they can be put in
/// any order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Reading,
    Recent,
    Device,
    Unread,
}

impl Section {
    pub const ALL: [Self; 4] = [Self::Reading, Self::Recent, Self::Device, Self::Unread];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Reading => "Continue reading",
            Self::Recent => "Recently added",
            Self::Device => "On this device",
            Self::Unread => "Up next",
        }
    }

    /// What the part holds, for the customise screen.
    #[must_use]
    pub const fn hint(self) -> &'static str {
        match self {
            Self::Reading => "Books you have started, latest first.",
            Self::Recent => "The newest books in your library.",
            Self::Device => "Downloaded books, which open with no Wi-Fi.",
            Self::Unread => "Books in your library you have not started.",
        }
    }

    pub const fn index(self) -> u8 {
        match self {
            Self::Reading => 0,
            Self::Recent => 1,
            Self::Device => 2,
            Self::Unread => 3,
        }
    }
}

/// The Home tab's parts, in order, each with whether it is shown.
pub type HomeLayout = [(Section, bool); 4];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    /// Whether audiobooks are listed. They are hidden until asked for.
    pub audiobooks: bool,
    /// The parts of Home, in the order they appear.
    pub home: HomeLayout,
    /// How many of Home's three columns each part spans (1 to 3), by
    /// [`Section::index`].
    pub span: [u8; 4],
    /// The shelf whose books are downloaded whenever the app opens.
    pub kept_shelf: Option<u64>,
    /// A small cover beside each book in a list.
    pub covers: bool,
    /// How comics are squeezed before they are sent.
    pub quality: Quality,
    /// Books laid out as a grid of covers rather than a list.
    pub grid: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            covers: true,
            quality: Quality::default(),
            grid: false,
            audiobooks: false,
            // Two rows of three columns: two and one, then one and two.
            home: [
                (Section::Reading, true),
                (Section::Recent, true),
                (Section::Device, true),
                (Section::Unread, true),
            ],
            span: [2, 1, 1, 2],
            kept_shelf: None,
        }
    }
}

impl Settings {
    #[must_use]
    pub fn encode(self) -> Vec<u8> {
        let at = Quality::ALL
            .iter()
            .position(|q| *q == self.quality)
            .unwrap_or(1);
        vec![
            if self.covers { b'1' } else { b'0' },
            b'0' + u8::try_from(at).unwrap_or(1),
            if self.grid { b'1' } else { b'0' },
        ]
        .into_iter()
        // Each part of Home is a letter: lower case when shown, upper when hidden.
        .chain(
            self.home
                .iter()
                .map(|(section, shown)| (if *shown { b'a' } else { b'A' }) + section.index()),
        )
        .chain([if self.audiobooks { b'1' } else { b'0' }])
        // Then how many columns each part spans, by its number.
        .chain(self.span.iter().map(|span| b'0' + span))
        // Then the kept shelf's number, when there is one.
        .chain(
            self.kept_shelf
                .map(|id| id.to_string())
                .unwrap_or_default()
                .into_bytes(),
        )
        .collect()
    }

    /// The parts of Home as saved, or the default if what is saved is not
    /// each part exactly once.
    fn decode_home(bytes: &[u8]) -> HomeLayout {
        let mut home = Self::default().home;
        if bytes.len() != home.len() {
            return home;
        }
        let mut seen = [false; 4];
        for (place, byte) in home.iter_mut().zip(bytes) {
            let (shown, at) = match byte {
                b'a'..=b'd' => (true, byte - b'a'),
                b'A'..=b'D' => (false, byte - b'A'),
                _ => return Self::default().home,
            };
            if std::mem::replace(&mut seen[usize::from(at)], true) {
                return Self::default().home;
            }
            *place = (Section::ALL[usize::from(at)], shown);
        }
        home
    }

    /// The spans as saved, or the default when they are not four of 1 to 3.
    fn decode_span(bytes: &[u8]) -> [u8; 4] {
        match bytes {
            [a, b, c, d] if [a, b, c, d].iter().all(|n| (b'1'..=b'3').contains(n)) => {
                [a - b'0', b - b'0', c - b'0', d - b'0']
            }
            _ => Self::default().span,
        }
    }

    /// How many columns of Home a part spans: 1 to 3.
    #[must_use]
    pub fn span(&self, section: Section) -> u8 {
        self.span[usize::from(section.index())]
    }

    /// Sets how many columns of Home a part spans, kept within 1 to 3.
    pub fn set_span(&mut self, section: Section, span: u8) {
        self.span[usize::from(section.index())] = span.clamp(1, 3);
    }

    /// The parts that are shown, in order.
    #[must_use]
    pub fn visible_sections(&self) -> Vec<Section> {
        self.home
            .iter()
            .filter(|(_, shown)| *shown)
            .map(|(section, _)| *section)
            .collect()
    }

    /// Shows a part that is hidden and hides one that is shown.
    pub fn toggle_section(&mut self, section: Section) {
        if let Some((_, shown)) = self.home.iter_mut().find(|(held, _)| *held == section) {
            *shown = !*shown;
        }
    }

    /// Moves a part one place up or down.
    pub fn shift_section(&mut self, section: Section, up: bool) {
        let Some(at) = self.home.iter().position(|(held, _)| *held == section) else {
            return;
        };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some(to) = to.filter(|to| *to < self.home.len()) {
            self.home.swap(at, to);
        }
    }

    /// Reads the choices back. Anything unreadable is the default, which is
    /// also what a reader who has never chosen anything gets; an older save
    /// with only the first byte keeps its covers choice.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let covers = !matches!(bytes.first(), Some(b'0'));
        let quality = bytes
            .get(1)
            .and_then(|b| b.checked_sub(b'0'))
            .and_then(|at| Quality::ALL.get(usize::from(at)))
            .copied()
            .unwrap_or_default();
        let grid = matches!(bytes.get(2), Some(b'1'));
        Self {
            covers,
            quality,
            grid,
            home: Self::decode_home(bytes.get(3..7).unwrap_or_default()),
            audiobooks: matches!(bytes.get(7), Some(b'1')),
            span: Self::decode_span(bytes.get(8..12).unwrap_or_default()),
            kept_shelf: bytes
                .get(12..)
                .and_then(|digits| std::str::from_utf8(digits).ok())
                .and_then(|digits| digits.parse().ok())
                .filter(|id| *id > 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_defaulted_until_made_and_survive() {
        assert!(Settings::default().covers);
        assert_eq!(Settings::default().quality, Quality::Balanced);
        assert_eq!(Settings::decode(b""), Settings::default());
        assert_eq!(Settings::decode(b"x"), Settings::default());
        let kept = Settings {
            kept_shelf: Some(4021),
            ..Settings::default()
        };
        assert_eq!(Settings::decode(&kept.encode()), kept);
        assert_eq!(
            Settings::decode(&Settings::default().encode()).kept_shelf,
            None
        );
        for covers in [true, false] {
            for quality in Quality::ALL {
                for grid in [true, false] {
                    let mut settings = Settings {
                        covers,
                        quality,
                        grid,
                        ..Settings::default()
                    };
                    settings.shift_section(Section::Unread, true);
                    settings.toggle_section(Section::Recent);
                    settings.audiobooks = grid;
                    assert_eq!(Settings::decode(&settings.encode()), settings);
                }
            }
        }
    }

    #[test]
    fn an_older_save_keeps_its_covers_choice_and_gets_the_default_quality() {
        assert_eq!(
            Settings::decode(b"0"),
            Settings {
                covers: false,
                quality: Quality::Balanced,
                grid: false,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn the_choices_cycle_and_are_the_servers_words() {
        assert_eq!(Quality::Tiny.next(), Quality::High);
        for quality in Quality::ALL {
            assert_eq!(Quality::from_param(quality.param()), Some(quality));
        }
        assert_eq!(Quality::from_param("best"), None);
    }

    #[test]
    fn home_parts_span_one_to_three_columns_and_it_is_remembered() {
        let mut settings = Settings::default();
        assert_eq!(settings.span(Section::Reading), 2);
        assert_eq!(settings.span(Section::Recent), 1);
        settings.set_span(Section::Recent, 3);
        settings.set_span(Section::Reading, 9);
        settings.shift_section(Section::Recent, true);
        let back = Settings::decode(&settings.encode());
        assert_eq!(back.span(Section::Recent), 3);
        assert_eq!(back.span(Section::Reading), 3);
        // A save from before spans existed, or a broken one, gets the default.
        assert_eq!(Settings::decode(b"11abcd0").span, Settings::default().span);
        assert_eq!(
            Settings::decode(b"11abcd01x2").span,
            Settings::default().span
        );
        assert_eq!(
            Settings::decode(b"11abcd04111").span,
            Settings::default().span
        );
    }

    #[test]
    fn home_parts_can_be_hidden_and_moved_and_a_bad_save_is_the_default() {
        let mut settings = Settings::default();
        settings.toggle_section(Section::Recent);
        settings.shift_section(Section::Device, true);
        assert_eq!(
            settings.visible_sections(),
            [Section::Reading, Section::Device, Section::Unread]
        );
        assert_eq!(Settings::decode(&settings.encode()).home, settings.home);
        // Moving the first up, or the last down, changes nothing.
        let before = settings.home;
        settings.shift_section(settings.home[0].0, true);
        settings.shift_section(settings.home[3].0, false);
        assert_eq!(settings.home, before);
        // A save that names a part twice is not trusted.
        assert_eq!(Settings::decode(b"1111aaBd").home, Settings::default().home);
    }
}
