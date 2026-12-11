//! How comics are read, kept as a few named profiles rather than per volume.
//!
//! A reader of manga turns right to left in every volume, and asking for it
//! again in each one was the complaint. A profile is the look a reader
//! settles on (direction, one page or two, how the page is fitted, whether
//! the bar sits over it); the one in use takes every change made while
//! reading, and the next comic opens with it.

use crate::reader::Memory;
use crate::viewport::{Fit, Viewport};

/// Everything about the look of a page that is not where the reader is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Look {
    pub right_to_left: bool,
    pub spreads: bool,
    pub full_page: bool,
    pub fit: Fit,
    pub zoom: u16,
    /// Grey pages softened on a colour panel; see [`Memory::smooth`].
    pub smooth: bool,
    /// The header, footer and bar; see [`Memory::foot`].
    pub foot: u8,
}

impl Look {
    #[must_use]
    pub fn of(memory: &Memory) -> Self {
        Self {
            right_to_left: memory.right_to_left,
            spreads: memory.spreads,
            full_page: memory.full_page,
            fit: memory.viewport.fit,
            zoom: memory.viewport.zoom(),
            smooth: memory.smooth,
            foot: memory.foot,
        }
    }

    /// Puts this look on `memory`, keeping its page.
    pub fn apply(&self, memory: &mut Memory) {
        memory.right_to_left = self.right_to_left;
        memory.spreads = self.spreads;
        memory.full_page = self.full_page;
        memory.smooth = self.smooth;
        memory.foot = self.foot;
        if memory.viewport.fit != self.fit || memory.viewport.zoom() != self.zoom {
            memory.viewport = Viewport::new(self.fit, self.zoom, 0, 0);
        }
    }

    const fn new(right_to_left: bool, fit: Fit) -> Self {
        Self {
            right_to_left,
            spreads: false,
            full_page: true,
            fit,
            zoom: 100,
            smooth: true,
            foot: 0,
        }
    }
}

/// The profiles there are, in the order they are offered.
pub const NAMES: [&str; 3] = ["Comics", "Manga", "Webtoon"];

/// Each profile as it was first set, and as "Reset" puts it back.
pub const DEFAULTS: [Look; 3] = [
    Look::new(false, Fit::Page),
    Look::new(true, Fit::Page),
    Look::new(false, Fit::Width),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Profiles {
    /// Which profile is in use.
    pub active: usize,
    pub looks: [Look; 3],
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            active: 0,
            looks: DEFAULTS,
        }
    }
}

impl Profiles {
    #[must_use]
    pub fn look(&self) -> Look {
        self.looks[self.active]
    }

    /// Keeps `look` as the profile in use. True when that changed anything.
    pub fn remember(&mut self, look: Look) -> bool {
        let changed = self.looks[self.active] != look;
        self.looks[self.active] = look;
        changed
    }

    /// Ten bytes a profile and one for the one in use: direction, pages,
    /// bar, fit, the zoom as three digits, smoothing, and the header, footer
    /// and bar as two hex digits. A save from before smoothing, seven bytes a
    /// profile, reads as smoothed; one from before the line, eight, as no
    /// line; one from before the header, nine, keeps its one-digit style.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![b'0' + u8::try_from(self.active).unwrap_or(0)];
        for look in &self.looks {
            bytes.push(if look.right_to_left { b'r' } else { b'l' });
            bytes.push(if look.spreads { b'2' } else { b'1' });
            bytes.push(if look.full_page { b'f' } else { b'b' });
            bytes.push(if look.fit == Fit::Width { b'w' } else { b'p' });
            bytes.extend(format!("{:03}", look.zoom.min(999)).bytes());
            bytes.push(if look.smooth { b's' } else { b'x' });
            bytes.extend(format!("{:02x}", look.foot).bytes());
        }
        bytes
    }

    /// What was saved, or the defaults if it cannot be read.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        Self::parse(bytes).unwrap_or_default()
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let (&active, rest) = bytes.split_first()?;
        let active = usize::from(active.checked_sub(b'0')?);
        let width = match rest.len() {
            n if n == NAMES.len() * 10 => 10,
            n if n == NAMES.len() * 9 => 9,
            n if n == NAMES.len() * 8 => 8,
            n if n == NAMES.len() * 7 => 7,
            _ => return None,
        };
        if active >= NAMES.len() {
            return None;
        }
        let mut looks = DEFAULTS;
        for (look, chunk) in looks.iter_mut().zip(rest.chunks_exact(width)) {
            let flag = |byte: u8, yes: u8, no: u8| match byte {
                b if b == yes => Some(true),
                b if b == no => Some(false),
                _ => None,
            };
            let zoom: u16 = std::str::from_utf8(&chunk[4..7]).ok()?.parse().ok()?;
            let smooth = match chunk.get(7) {
                None => true,
                Some(&byte) => flag(byte, b's', b'x')?,
            };
            *look = Look {
                right_to_left: flag(chunk[0], b'r', b'l')?,
                spreads: flag(chunk[1], b'2', b'1')?,
                full_page: flag(chunk[2], b'f', b'b')?,
                fit: if flag(chunk[3], b'w', b'p')? {
                    Fit::Width
                } else {
                    Fit::Page
                },
                zoom: zoom.clamp(100, 400),
                smooth,
                foot: match chunk.get(8..) {
                    Some(hex @ [_, _]) => {
                        u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?
                    }
                    // A save from before the header: one digit, the style a
                    // tap on the foot had stepped to.
                    Some([digit]) => digit
                        .checked_sub(b'0')
                        .filter(|foot| *foot < 4)
                        .unwrap_or(0),
                    _ => 0,
                },
            };
        }
        Some(Self { active, looks })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_header_and_footer_are_kept_and_a_save_from_before_them_is_read() {
        let mut profiles = Profiles::default();
        profiles.looks[1].foot = 0x93;
        assert_eq!(Profiles::decode(&profiles.encode()), profiles);
        // Nine bytes a profile: the style "how far in" from before the header.
        let old = b"0r1fp100s2r1fp100s2r1fp100s2";
        assert_eq!(Profiles::decode(old).looks[0].foot, 2);
    }

    use super::*;

    #[test]
    fn a_change_is_kept_in_the_profile_in_use_and_survives_a_save() {
        let mut profiles = Profiles::default();
        let mut look = profiles.look();
        look.right_to_left = true;
        assert!(profiles.remember(look));
        assert!(!profiles.remember(look), "the same look is no change");
        profiles.active = 2;
        let back = Profiles::decode(&profiles.encode());
        assert_eq!(back, profiles);
        assert!(back.looks[0].right_to_left);
        assert_eq!(back.look().fit, Fit::Width);
    }

    #[test]
    fn a_save_from_before_smoothing_still_reads_and_is_smoothed() {
        let old = b"1r1fp100l1fp100l1fw100";
        let profiles = Profiles::decode(old);
        assert_eq!(profiles.active, 1);
        assert!(profiles.looks[0].right_to_left);
        assert!(profiles.looks.iter().all(|look| look.smooth));
    }

    #[test]
    fn an_unreadable_save_is_the_defaults() {
        for bad in [&b""[..], b"9", b"0lfp100", b"0x1fp100l1fp100l1fw100"] {
            assert_eq!(Profiles::decode(bad), Profiles::default(), "{bad:?}");
        }
    }
}
