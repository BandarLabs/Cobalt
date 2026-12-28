//! Names of hosts written in other scripts, turned into the letters that the
//! name system knows.
//!
//! The standard describes this with a table of every character. That table is
//! large, and nearly all of it follows from things the engine has already:
//! compatibility composition, lower case and the character classes. What
//! follows here is that derivation with the few exceptions there are.

use kobo_js::regexp::unicode::{property, property_set, CodeSet};
use std::rc::Rc;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::UnicodeNormalization;

const JOINER: char = '\u{200D}';
const NON_JOINER: char = '\u{200C}';

/// A domain as ASCII, or `None` when it cannot be a name.
pub fn to_ascii(domain: &str) -> Option<String> {
    // Names that are ASCII already are taken as they are, whatever their
    // encoded labels may hold.
    if domain.is_ascii() {
        return Some(domain.to_ascii_lowercase());
    }
    let mapped = map(domain)?;
    let mut labels = Vec::new();
    for label in mapped.split('.') {
        match label.strip_prefix("xn--") {
            Some(code) => {
                let plain = decode(code)?;
                // What is encoded must need it and be in its final form.
                if plain.is_empty() || plain.is_ascii() || map(&plain)? != plain {
                    return None;
                }
                labels.push((label.to_string(), plain));
            }
            None if label.is_ascii() => labels.push((label.into(), label.into())),
            None => labels.push((format!("xn--{}", encode(label)?), label.into())),
        }
    }
    let bidi = labels.iter().any(|(_, l)| {
        l.chars()
            .any(|c| matches!(direction(c), Dir::Right | Dir::ArabicNumber))
    });
    for (_, plain) in &labels {
        if !valid(plain) || (bidi && !reads_one_way(plain)) {
            return None;
        }
    }
    let out: Vec<String> = labels.into_iter().map(|l| l.0).collect();
    Some(out.join("."))
}

fn set(name: &str, value: Option<&str>) -> Rc<CodeSet> {
    property_set(property(name, value, false).expect("a property of the standard"))
}
fn category(name: &str, c: char) -> bool {
    set("General_Category", Some(name)).contains(c as u32)
}

/// Lower case and compatible forms, without what is never seen.
fn map(s: &str) -> Option<String> {
    let ignorable = set("Default_Ignorable_Code_Point", None);
    let mut plain = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            JOINER | NON_JOINER => plain.push(c),
            // These hold a full stop, which would add a label nobody wrote.
            '\u{2488}'..='\u{249B}'
            | '\u{2024}'..='\u{2026}'
            | '\u{FE12}'
            | '\u{FE19}'
            | '\u{FE30}' => return None,
            // Marks that turn text around would hide what the name is.
            '\u{61C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FFFD}' => return None,
            '\u{E0000}'..='\u{E00FF}' | '\u{E01F0}'..='\u{E0FFF}' => return None,
            '\u{1E9E}' => plain.push('ß'),
            c if ignorable.contains(c as u32) => {}
            c => plain.push(c),
        }
    }
    let mut out = String::with_capacity(plain.len());
    for c in plain.nfkd() {
        match c {
            '\u{3002}' => out.push('.'),
            '\u{345}' => out.push('ι'),
            // Letters whose capital is the usual form.
            '\u{13A0}'..='\u{13F5}' => out.push(c),
            '\u{13F8}'..='\u{13FD}' => out.push(char::from_u32(c as u32 - 8)?),
            '\u{AB70}'..='\u{ABBF}' => out.push(char::from_u32(c as u32 - 0xAB70 + 0x13A0)?),
            '\u{1C80}'..='\u{1C88}' => {
                out.push(['в', 'д', 'о', 'с', 'т', 'т', 'ъ', 'ѣ', '\u{A64B}'][c as usize - 0x1C80])
            }
            c if ignorable.contains(c as u32) && !matches!(c, JOINER | NON_JOINER) => {}
            c => out.extend(c.to_lowercase()),
        }
    }
    Some(out.nfc().collect())
}

/// Whether a label may be a name, apart from its directions.
fn valid(label: &str) -> bool {
    let Some(first) = label.chars().next() else {
        return true;
    };
    if category("Mark", first) {
        return false;
    }
    let chars: Vec<char> = label.chars().collect();
    chars.iter().enumerate().all(|(i, &c)| match c {
        _ if c.is_ascii() => true,
        JOINER => i > 0 && canonical_combining_class(chars[i - 1]) == 9,
        NON_JOINER => {
            (i > 0 && canonical_combining_class(chars[i - 1]) == 9) || between_joining(&chars, i)
        }
        // Signs that describe how a character is drawn.
        '\u{2FF0}'..='\u{2FFF}' | '\u{31EF}' => false,
        _ => !category("Other", c) && !category("Separator", c),
    })
}

/// How a letter ties to its neighbors: before it, after it.
fn joins(c: char) -> Option<(bool, bool)> {
    if category("Nonspacing_Mark", c) || category("Enclosing_Mark", c) {
        return None;
    }
    let c = c as u32;
    let last_only = matches!(
        c,
        0x622..=0x625 | 0x627 | 0x629 | 0x62F..=0x632 | 0x648 | 0x671..=0x673 | 0x675..=0x677
            | 0x688..=0x699 | 0x6C0 | 0x6C3..=0x6CB | 0x6CD | 0x6CF | 0x6D2 | 0x6D3 | 0x6D5
            | 0x6EE | 0x6EF | 0x710 | 0x715..=0x719 | 0x71E | 0x728 | 0x72A | 0x72C | 0x72F
            | 0x74D | 0x759..=0x75B | 0x76B | 0x76C | 0x771 | 0x773 | 0x774 | 0x778 | 0x779
            | 0x8AA..=0x8AC | 0x8AE | 0x8B1 | 0x8B2 | 0x8B9
    );
    let both = matches!(
        c,
        0x620 | 0x626 | 0x628 | 0x62A..=0x647 | 0x649..=0x6D3 | 0x6FA..=0x6FF | 0x712..=0x74F
            | 0x750..=0x77F | 0x7CA..=0x7EA | 0x8A0..=0x8C8 | 0x1820..=0x1878 | 0x1887..=0x18AA
            | 0xA840..=0xA871
    ) && c != 0x674;
    if last_only {
        Some((true, false))
    } else {
        Some((both, both))
    }
}
fn between_joining(chars: &[char], at: usize) -> bool {
    let before = chars[..at].iter().rev().find_map(|&c| joins(c));
    let after = chars[at + 1..].iter().find_map(|&c| joins(c));
    before.is_some_and(|j| j.1) && after.is_some_and(|j| j.0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    Left,
    Right,
    Number,
    ArabicNumber,
    /// Marks that go with the letter before them.
    Mark,
    /// Signs that go either way.
    Neutral,
}
fn direction(c: char) -> Dir {
    if c.is_ascii() {
        return match c {
            '0'..='9' => Dir::Number,
            c if c.is_ascii_alphabetic() => Dir::Left,
            _ => Dir::Neutral,
        };
    }
    if category("Nonspacing_Mark", c) || category("Enclosing_Mark", c) {
        return Dir::Mark;
    }
    match c as u32 {
        0x6F0..=0x6F9 => Dir::Number,
        0x600..=0x605
        | 0x660..=0x669
        | 0x66B
        | 0x66C
        | 0x6DD
        | 0x8E2
        | 0x10D30..=0x10D39
        | 0x10E60..=0x10E7E => Dir::ArabicNumber,
        0x606..=0x607
        | 0x609..=0x60A
        | 0x60C
        | 0x60E..=0x60F
        | 0x6DE
        | 0x6E9
        | 0x7F6..=0x7F9
        | 0xFD3E..=0xFD4F
        | 0xFDFD..=0xFDFF
        | 0x1091F
        | 0x10B39..=0x10B3F => Dir::Neutral,
        0x590..=0x8FF
        | 0xFB1D..=0xFDFF
        | 0xFE70..=0xFEFF
        | 0x10800..=0x10FFF
        | 0x1E800..=0x1EFFF => Dir::Right,
        _ if category("Punctuation", c) || category("Symbol", c) || category("Other", c) => {
            Dir::Neutral
        }
        _ => Dir::Left,
    }
}
/// The rule that keeps a label from being shown in an order that misleads.
fn reads_one_way(label: &str) -> bool {
    let dirs: Vec<Dir> = label.chars().map(direction).collect();
    let Some(&first) = dirs.first() else {
        return true;
    };
    let last = dirs.iter().rev().find(|&&d| d != Dir::Mark).copied();
    let has = |d: Dir| dirs.contains(&d);
    match first {
        Dir::Right => {
            !has(Dir::Left)
                && matches!(last, Some(Dir::Right | Dir::Number | Dir::ArabicNumber))
                && !(has(Dir::Number) && has(Dir::ArabicNumber))
        }
        Dir::Left => {
            !has(Dir::Right)
                && !has(Dir::ArabicNumber)
                && matches!(last, Some(Dir::Left | Dir::Number))
        }
        _ => false,
    }
}

// ---- Punycode ----

fn adapt(delta: u32, points: u32, first: bool) -> u32 {
    let mut delta = if first { delta / 700 } else { delta / 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > 455 {
        delta /= 35;
        k += 36;
    }
    k + 36 * delta / (delta + 38)
}
fn threshold(k: u32, bias: u32) -> u32 {
    k.saturating_sub(bias).clamp(1, 26)
}
fn encode(label: &str) -> Option<String> {
    let points: Vec<u32> = label.chars().map(u32::from).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    if basic > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias, mut done) = (128u32, 0u32, 72, basic);
    while (done as usize) < points.len() {
        let next = points.iter().copied().filter(|&p| p >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(done + 1)?)?;
        n = next;
        for &p in &points {
            if p < n {
                delta = delta.checked_add(1)?;
            }
            if p == n {
                let mut q = delta;
                let mut k = 36;
                loop {
                    let t = threshold(k, bias);
                    if q < t {
                        break;
                    }
                    out.push(digit(t + (q - t) % (36 - t)));
                    q = (q - t) / (36 - t);
                    k += 36;
                }
                out.push(digit(q));
                bias = adapt(delta, done + 1, done == basic);
                delta = 0;
                done += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n += 1;
    }
    Some(out)
}
fn digit(d: u32) -> char {
    char::from(if d < 26 {
        b'a' + d as u8
    } else {
        b'0' + (d - 26) as u8
    })
}
fn decode(code: &str) -> Option<String> {
    if !code.is_ascii() {
        return None;
    }
    let (basic, rest) = code.rsplit_once('-').unwrap_or(("", code));
    let mut out: Vec<char> = basic.chars().collect();
    let (mut n, mut i, mut bias) = (128u32, 0u32, 72);
    let mut bytes = rest.bytes().peekable();
    while bytes.peek().is_some() {
        let start = i;
        let (mut w, mut k) = (1u32, 36);
        loop {
            let d = match bytes.next()? {
                b @ b'a'..=b'z' => b - b'a',
                b @ b'A'..=b'Z' => b - b'A',
                b @ b'0'..=b'9' => b - b'0' + 26,
                _ => return None,
            };
            let d = u32::from(d);
            i = i.checked_add(d.checked_mul(w)?)?;
            let t = threshold(k, bias);
            if d < t {
                break;
            }
            w = w.checked_mul(36 - t)?;
            k += 36;
        }
        let count = out.len() as u32 + 1;
        bias = adapt(i - start, count, start == 0);
        n = n.checked_add(i / count)?;
        i %= count;
        out.insert(i as usize, char::from_u32(n)?);
        i += 1;
    }
    Some(out.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_goes_through_punycode_and_back() {
        for (plain, code) in [
            ("bücher", "bcher-kva"),
            ("faß", "fa-hia"),
            ("日本語", "wgv71a119e"),
        ] {
            assert_eq!(encode(plain).as_deref(), Some(code));
            assert_eq!(decode(code).as_deref(), Some(plain));
        }
    }

    #[test]
    fn names_are_brought_into_one_form() {
        assert_eq!(
            to_ascii("BÜCHER。Example").as_deref(),
            Some("xn--bcher-kva.example")
        );
        assert_eq!(to_ascii("ｇｏ\u{AD}.é").as_deref(), Some("go.xn--9ca"));
    }

    #[test]
    fn a_label_that_mixes_directions_is_refused() {
        assert_eq!(to_ascii("אa.example"), None);
        assert!(to_ascii("אב.example").is_some());
    }
}
