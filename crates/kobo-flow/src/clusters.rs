//! What a reader takes for one sign: a letter with its marks, a syllable of
//! Korean written in parts, a flag, a picture that is joined from several.
//!
//! No line ends within one, nothing is cut there, and all of it is drawn with
//! one font. Unicode calls it a "grapheme cluster".

use unicode_bidi::{bidi_class, BidiClass};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// Whether a letter goes with the one before it, whatever that is.
pub fn extends(c: char) -> bool {
    // Nearly all text ends here.
    if c < '\u{300}' {
        return false;
    }
    match u32::from(c) {
        0x200c | 0x200d | 0xfe00..=0xfe0f | 0x1_f3fb..=0x1_f3ff => true,
        0xe0020..=0xe007f | 0xe0100..=0xe01ef => true,
        // Vowel signs with a width of their own. They are at the same places
        // in the scripts of India.
        n @ 0x900..=0xd7f => {
            let is_sign = matches!(n % 0x80, 2..=3 | 0x3a..=0x3c | 0x3e..=0x4f | 0x55..=0x57);
            is_sign && n != 0xd4f || bidi_class(c) == BidiClass::NSM
        }
        0xd81..=0xd83 | 0xdca..=0xddf | 0xdf2..=0xdf3 => true,
        0xe33 | 0xeb3 | 0xf3e..=0xf3f | 0xf7f => true,
        0x102b..=0x103e | 0x1056..=0x1059 | 0x1062..=0x1064 | 0x1067..=0x106d => true,
        0x1082..=0x108d | 0x108f | 0x109a..=0x109d | 0x17b4..=0x17d3 | 0x17dd => true,
        // Those that say which way text goes are signs of their own.
        0x200b..=0x206f => false,
        _ => bidi_class(c) == BidiClass::NSM,
    }
}
/// Half of a flag.
pub fn is_half_flag(c: char) -> bool {
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}')
}
/// Whether a sign is a picture in color elsewhere when nothing is said, and
/// not a letter. From the lists of Unicode 17 (`Emoji_Presentation`).
pub fn is_emoji(c: char) -> bool {
    let n = u32::from(c);
    if n < 0x231a {
        return false;
    }
    let after = EMOJI.partition_point(|s| s.0 <= n);
    after > 0 && n <= EMOJI[after - 1].1
}
#[rustfmt::skip]
const EMOJI: &[(u32, u32)] = &[
    (0x231a, 0x231b), (0x23e9, 0x23ec), (0x23f0, 0x23f0), (0x23f3, 0x23f3), (0x25fd, 0x25fe),
    (0x2614, 0x2615), (0x2648, 0x2653), (0x267f, 0x267f), (0x2693, 0x2693), (0x26a1, 0x26a1),
    (0x26aa, 0x26ab), (0x26bd, 0x26be), (0x26c4, 0x26c5), (0x26ce, 0x26ce), (0x26d4, 0x26d4),
    (0x26ea, 0x26ea), (0x26f2, 0x26f3), (0x26f5, 0x26f5), (0x26fa, 0x26fa), (0x26fd, 0x26fd),
    (0x2705, 0x2705), (0x270a, 0x270b), (0x2728, 0x2728), (0x274c, 0x274c), (0x274e, 0x274e),
    (0x2753, 0x2755), (0x2757, 0x2757), (0x2795, 0x2797), (0x27b0, 0x27b0), (0x27bf, 0x27bf),
    (0x2b1b, 0x2b1c), (0x2b50, 0x2b50), (0x2b55, 0x2b55), (0x1f004, 0x1f004), (0x1f0cf, 0x1f0cf),
    (0x1f18e, 0x1f18e), (0x1f191, 0x1f19a), (0x1f1e6, 0x1f1ff), (0x1f201, 0x1f201), (0x1f21a, 0x1f21a),
    (0x1f22f, 0x1f22f), (0x1f232, 0x1f236), (0x1f238, 0x1f23a), (0x1f250, 0x1f251), (0x1f300, 0x1f320),
    (0x1f32d, 0x1f335), (0x1f337, 0x1f37c), (0x1f37e, 0x1f393), (0x1f3a0, 0x1f3ca), (0x1f3cf, 0x1f3d3),
    (0x1f3e0, 0x1f3f0), (0x1f3f4, 0x1f3f4), (0x1f3f8, 0x1f43e), (0x1f440, 0x1f440), (0x1f442, 0x1f4fc),
    (0x1f4ff, 0x1f53d), (0x1f54b, 0x1f54e), (0x1f550, 0x1f567), (0x1f57a, 0x1f57a), (0x1f595, 0x1f596),
    (0x1f5a4, 0x1f5a4), (0x1f5fb, 0x1f64f), (0x1f680, 0x1f6c5), (0x1f6cc, 0x1f6cc), (0x1f6d0, 0x1f6d2),
    (0x1f6d5, 0x1f6d8), (0x1f6dc, 0x1f6df), (0x1f6eb, 0x1f6ec), (0x1f6f4, 0x1f6fc), (0x1f7e0, 0x1f7eb),
    (0x1f7f0, 0x1f7f0), (0x1f90c, 0x1f93a), (0x1f93c, 0x1f945), (0x1f947, 0x1f9ff), (0x1fa70, 0x1fa7c),
    (0x1fa80, 0x1fa8a), (0x1fa8e, 0x1fac6), (0x1fac8, 0x1fac8), (0x1facd, 0x1fadc), (0x1fadf, 0x1faea),
    (0x1faef, 0x1faf8),
];

/// Where the sign ends that a text begins with, in bytes.
pub fn end(text: &str) -> usize {
    let mut chars = text.char_indices();
    let _ = chars.next();
    match chars.next() {
        // Letters of Europe, one after the other.
        Some((end, next)) if next < '\u{300}' => end,
        Some(_) => text.graphemes(true).next().map_or(0, str::len),
        None => text.len(),
    }
}

/// The first place from there on that is not within a sign.
pub fn edge(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at += 1;
    }
    let mut cursor = GraphemeCursor::new(at, text.len(), true);
    match cursor.is_boundary(text, 0) {
        Ok(false) => cursor.next_boundary(text, 0).ok().flatten(),
        _ => Some(at),
    }
    .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signs(mut text: &str) -> Vec<&str> {
        let mut out = Vec::new();
        while !text.is_empty() {
            let (one, rest) = text.split_at(end(text));
            out.push(one);
            text = rest;
        }
        out
    }

    #[test]
    fn what_a_reader_takes_for_one_sign_stays_in_one_piece() {
        for whole in [
            "e\u{301}",
            "Z\u{338}\u{322}\u{31b}",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
            "\u{1f44d}\u{1f3fd}",
            "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
            "1\u{fe0f}\u{20e3}",
            "\u{1f1e9}\u{1f1ea}",
            "\u{1112}\u{1161}\u{11ab}",
            "\u{915}\u{94d}\u{937}",
            "\u{e01}\u{e33}",
            "\u{1780}\u{17d2}\u{179a}\u{17bb}",
        ] {
            assert_eq!(signs(whole), [whole]);
            let twice = whole.repeat(2);
            assert_eq!(signs(&twice), [whole, whole]);
        }
    }
    #[test]
    fn signs_that_only_stand_beside_each_other_are_several() {
        assert_eq!(signs("ab\u{e9}"), ["a", "b", "\u{e9}"]);
        assert_eq!(signs("\u{d55c}\u{ad6d}"), ["\u{d55c}", "\u{ad6d}"]);
        assert_eq!(signs("a\u{200d}\u{1f469}"), ["a\u{200d}", "\u{1f469}"]);
        assert_eq!(signs("\u{ad}\u{301}").len(), 2);
        assert_eq!(signs("").len(), 0);
    }
    #[test]
    fn an_edge_is_never_within_a_sign() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        let text = format!("ab{family}e\u{301}");
        assert_eq!(edge(&text, 1), 1);
        for at in 3..=2 + family.len() {
            assert_eq!(edge(&text, at), 2 + family.len());
        }
        assert_eq!(edge(&text, text.len() - 1), text.len());
        assert_eq!(edge(&text, text.len()), text.len());
    }
    #[test]
    fn a_picture_is_told_from_a_sign_that_may_be_one() {
        assert!(is_emoji('\u{1f600}') && is_emoji('\u{2705}') && is_emoji('\u{1faf8}'));
        assert!(!is_emoji('\u{2764}') && !is_emoji('\u{263a}') && !is_emoji('a'));
        assert!(EMOJI
            .windows(2)
            .all(|w| w[0].0 <= w[0].1 && w[0].1 < w[1].0));
    }
}
