//! Text as scripts see it: sixteen-bit units, half pairs allowed.
//!
//! A page's script may cut a surrogate pair in two and put the halves in
//! different nodes, and must get them back. Rust's `str` cannot hold that. Most
//! text is plain Latin, which is kept in one byte a unit.

use std::fmt;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Text {
    Latin1(Vec<u8>),
    /// At least one unit is above 255.
    Wide(Vec<u16>),
}

fn loose_key(units: impl Iterator<Item = u16>) -> u64 {
    units.fold(0xcbf2_9ce4_8422_2325, |key, u| {
        let low = if (65..=90).contains(&u) { u + 32 } else { u };
        (key ^ u64::from(low)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The key of the word that starts at or after a place, which is then behind
/// that word.
fn next_word_key<T: Copy + Into<u16>>(
    s: &[T],
    at: &mut usize,
) -> Option<(u64, std::ops::Range<usize>)> {
    let from = *at + s[*at..].iter().position(|u| !is_space((*u).into()))?;
    // Hash while looking for the end. Keep the range in the original
    // units for exact comparisons and step past the separator we found.
    let mut to = from;
    let word = s[from..]
        .iter()
        .map(|u| (*u).into())
        .take_while(|&u| !is_space(u))
        .inspect(|_| to += 1);
    let key = loose_key(word);
    *at = to + usize::from(to < s.len());
    Some((key, from..to))
}

impl Default for Text {
    fn default() -> Self {
        Text::Latin1(Vec::new())
    }
}

impl Text {
    pub const fn new() -> Text {
        Text::Latin1(Vec::new())
    }
    pub fn from_units(units: Vec<u16>) -> Text {
        if units.iter().all(|&u| u < 256) {
            Text::Latin1(units.iter().map(|&u| u as u8).collect())
        } else {
            Text::Wide(units)
        }
    }
    pub fn from_latin1(bytes: &[u8]) -> Text {
        Text::Latin1(bytes.to_vec())
    }
    pub fn len(&self) -> usize {
        match self {
            Text::Latin1(s) => s.len(),
            Text::Wide(s) => s.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[inline]
    pub fn at(&self, i: usize) -> u16 {
        match self {
            Text::Latin1(s) => u16::from(s[i]),
            Text::Wide(s) => s[i],
        }
    }
    pub fn units(&self) -> impl DoubleEndedIterator<Item = u16> + ExactSizeIterator + '_ {
        (0..self.len()).map(move |i| self.at(i))
    }
    /// Units `from` to `to`; both must be within the text.
    #[must_use]
    pub fn slice(&self, from: usize, to: usize) -> Text {
        match self {
            Text::Latin1(s) => Text::Latin1(s[from..to].to_vec()),
            Text::Wide(s) => Text::from_units(s[from..to].to_vec()),
        }
    }
    pub fn push(&mut self, more: &Text) {
        match (&mut *self, more) {
            (Text::Latin1(a), Text::Latin1(b)) => a.extend_from_slice(b),
            (Text::Wide(a), Text::Wide(b)) => a.extend_from_slice(b),
            (Text::Wide(a), Text::Latin1(b)) => a.extend(b.iter().map(|&b| u16::from(b))),
            (Text::Latin1(a), Text::Wide(b)) => {
                let mut units: Vec<u16> = Vec::with_capacity(a.len() + b.len());
                units.extend(a.iter().map(|&b| u16::from(b)));
                units.extend_from_slice(b);
                *self = Text::Wide(units);
            }
        }
    }
    pub fn push_str(&mut self, more: &str) {
        if let (Text::Latin1(a), true) = (&mut *self, more.is_ascii()) {
            a.extend_from_slice(more.as_bytes());
        } else {
            self.push(&Text::from(more));
        }
    }
    /// Takes out `count` units at `at` and puts `with` there.
    pub fn splice(&mut self, at: usize, count: usize, with: &Text) {
        let mut out = self.slice(0, at);
        out.push(with);
        out.push(&self.slice(at + count, self.len()));
        *self = out;
    }
    /// Only ASCII has the same representation in Latin-1 and UTF-8.
    pub(crate) fn markup(&self) -> std::borrow::Cow<'_, str> {
        if let Text::Latin1(bytes) = self {
            if let Ok(s) = std::str::from_utf8(bytes) {
                if s.is_ascii() {
                    return std::borrow::Cow::Borrowed(s);
                }
            }
        }
        std::borrow::Cow::Owned(self.to_str())
    }
    /// Half pairs become U+FFFD.
    pub fn to_str(&self) -> String {
        let mut out = String::new();
        self.write_part(0, self.len(), &mut out);
        out
    }
    /// Adds the units `from` to `to` to a string, as [`Text::to_str`] has them.
    pub fn write_part(&self, from: usize, to: usize, out: &mut String) {
        match self {
            Text::Latin1(s) => match std::str::from_utf8(&s[from..to]) {
                Ok(t) if t.is_ascii() => out.push_str(t),
                _ => out.extend(s[from..to].iter().map(|&b| char::from(b))),
            },
            Text::Wide(s) => {
                out.reserve(to - from);
                let chars = char::decode_utf16(s[from..to].iter().copied());
                out.extend(chars.map(|c| c.unwrap_or('\u{FFFD}')));
            }
        }
    }
    /// Whether there is nothing but white space of any kind.
    pub fn is_blank(&self) -> bool {
        self.units()
            .all(|u| char::from_u32(u.into()).is_some_and(char::is_whitespace))
    }
    /// The lower-case units of the text as one number, for tables in which
    /// two texts may well share a place.
    pub fn loose_key(&self) -> u64 {
        loose_key(self.units())
    }
    /// The same for each word of it.
    pub fn loose_word_keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.word_ranges().map(|(key, _)| key)
    }
    /// Keep the word at hand when a key also needs an exact comparison.
    pub fn word_ranges(&self) -> impl Iterator<Item = (u64, std::ops::Range<usize>)> + '_ {
        let mut at = 0;
        std::iter::from_fn(move || match self {
            Text::Latin1(s) => next_word_key(s, &mut at),
            Text::Wide(s) => next_word_key(s, &mut at),
        })
    }
    /// The same text without half pairs (a `USVString`).
    #[must_use]
    pub fn well_formed(&self) -> Text {
        match self {
            Text::Latin1(_) => self.clone(),
            Text::Wide(_) => Text::from(self.to_str().as_str()),
        }
    }
    pub fn eq_str(&self, other: &str) -> bool {
        match self {
            Text::Latin1(s) if other.is_ascii() => s == other.as_bytes(),
            _ => self.units().eq(other.encode_utf16()),
        }
    }
    pub fn eq_ignore_case(&self, other: &str) -> bool {
        if let Text::Latin1(s) = self {
            // In UTF-8 nothing takes less room than in Latin-1.
            if s.len() > other.len() {
                return false;
            }
            if s.len() == other.len() && other.is_ascii() {
                return s.eq_ignore_ascii_case(other.as_bytes());
            }
        }
        let low = |u: u16| if (65..=90).contains(&u) { u + 32 } else { u };
        self.units().map(low).eq(other.encode_utf16().map(low))
    }
    #[must_use]
    pub fn to_ascii_lower(&self) -> Text {
        self.map_ascii(|b| b.to_ascii_lowercase())
    }
    #[must_use]
    pub fn to_ascii_upper(&self) -> Text {
        self.map_ascii(|b| b.to_ascii_uppercase())
    }
    fn map_ascii(&self, f: impl Fn(u8) -> u8) -> Text {
        match self {
            Text::Latin1(s) => Text::Latin1(s.iter().map(|&b| f(b)).collect()),
            Text::Wide(s) => Text::Wide(
                s.iter()
                    .map(|&u| u8::try_from(u).map_or(u, |b| u16::from(f(b))))
                    .collect(),
            ),
        }
    }
    /// Words between HTML white space.
    pub fn words(&self) -> Vec<Text> {
        let mut out = Vec::new();
        let mut start = None;
        for i in 0..=self.len() {
            let space = i == self.len() || is_space(self.at(i));
            match (space, start) {
                (false, None) => start = Some(i),
                (true, Some(from)) => {
                    out.push(self.slice(from, i));
                    start = None;
                }
                _ => {}
            }
        }
        out
    }
    #[must_use]
    pub fn trimmed(&self) -> Text {
        let from = self
            .units()
            .position(|u| !is_space(u))
            .unwrap_or(self.len());
        let to = self
            .units()
            .rposition(|u| !is_space(u))
            .map_or(from, |i| i + 1);
        self.slice(from, to)
    }
    pub fn bytes(&self) -> usize {
        match self {
            Text::Latin1(s) => s.capacity(),
            Text::Wide(s) => s.capacity() * 2,
        }
    }
}

/// HTML's white space: tab, line feed, form feed, carriage return and space.
pub fn is_space(u: u16) -> bool {
    matches!(u, 9 | 10 | 12 | 13 | 32)
}

impl From<std::borrow::Cow<'_, str>> for Text {
    fn from(value: std::borrow::Cow<'_, str>) -> Self {
        match value {
            std::borrow::Cow::Borrowed(s) => Self::from(s),
            std::borrow::Cow::Owned(s) => Self::from(s),
        }
    }
}
impl From<&str> for Text {
    fn from(s: &str) -> Text {
        if s.is_ascii() {
            Text::Latin1(s.as_bytes().to_vec())
        } else {
            Text::from_units(s.encode_utf16().collect())
        }
    }
}
impl From<String> for Text {
    fn from(s: String) -> Text {
        if s.is_ascii() {
            Text::Latin1(s.into_bytes())
        } else {
            Text::from(s.as_str())
        }
    }
}
impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for c in char::decode_utf16(self.units()) {
            fmt::Write::write_char(f, c.unwrap_or('\u{FFFD}'))?;
        }
        Ok(())
    }
}
impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_str(), f)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn markup_borrows_only_ascii() {
        use super::Text;
        assert!(matches!(
            Text::from("hi").markup(),
            std::borrow::Cow::Borrowed("hi")
        ));
        assert_eq!(Text::Latin1(vec![0xc3, 0xa9]).markup(), "\u{c3}\u{a9}");
        assert_eq!(Text::Wide(vec![0xd800, 0x5408]).markup(), "�合");
    }
    use super::*;

    #[test]
    fn half_a_pair_survives_being_cut_and_joined() {
        let whole = Text::from("a😀b");
        assert_eq!(whole.len(), 4);
        let (mut left, right) = (whole.slice(0, 2), whole.slice(2, 4));
        assert_eq!(left.to_str(), "a\u{FFFD}");
        left.push(&right);
        assert_eq!(left, whole);
    }

    #[test]
    fn text_goes_back_to_one_byte_a_unit_when_it_can() {
        let mut t = Text::from("é–x");
        assert!(matches!(t, Text::Wide(_)));
        t.splice(1, 1, &Text::new());
        assert_eq!(t, Text::from("éx"));
        assert!(matches!(t, Text::Latin1(_)));
    }

    #[test]
    fn word_keys_keep_the_exact_units() {
        for class in ["", " A\tb\u{a0}c  A ", "α\r\n🚀\x0cfoo"] {
            let t = Text::from(class);
            let found: Vec<_> = t
                .word_ranges()
                .map(|(key, r)| {
                    let word = t.slice(r.start, r.end);
                    assert_eq!(key, word.loose_key());
                    word
                })
                .collect();
            assert_eq!(found, t.words());
        }
    }

    #[test]
    fn keys_skip_separators_without_losing_the_next_word() {
        let text = Text::Wide(vec![32, 9, 65, 32, 97, 10, 13, 0xd800, 11, 12]);
        let a = Text::from("a").loose_key();
        let last = Text::Wide(vec![0xd800, 11]).loose_key();
        assert_eq!(
            text.word_ranges().collect::<Vec<_>>(),
            [(a, 2..3), (a, 4..5), (last, 7..9)]
        );
    }

    #[test]
    fn words_split_at_html_space_only() {
        let words = Text::from(" a\tb\u{a0}c\n ").words();
        assert_eq!(words, [Text::from("a"), Text::from("b\u{a0}c")]);
    }
}
