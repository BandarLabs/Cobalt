//! Raised and lowered characters.
//!
//! Unicode has a superscript and a subscript for the digits, the signs and
//! most of the Latin letters, and for little else. That covers most of what a
//! paper raises: a power, an index, a unit, a confidence interval. The rest
//! has to be spelled with `^` and `_`.
//!
//! A script is written one way or the other as a whole. `x^(q2)` is plain and
//! `x^q²` is wrong, so a single character with no raised form of its own
//! sends the whole of it back to the marker.
//!
//! Short ones only. The reading face has `¹²³` and borrows the rest from a
//! fixed-pitch face, where each takes a full letter's width. `10⁻¹²` carries
//! that well and a word does not: `max` comes apart into three letters.

const RAISED: [(char, char); 68] = [
    ('0', '⁰'),
    ('1', '¹'),
    ('2', '²'),
    ('3', '³'),
    ('4', '⁴'),
    ('5', '⁵'),
    ('6', '⁶'),
    ('7', '⁷'),
    ('8', '⁸'),
    ('9', '⁹'),
    ('+', '⁺'),
    ('-', '⁻'),
    ('\u{2212}', '⁻'),
    ('=', '⁼'),
    ('a', 'ᵃ'),
    ('b', 'ᵇ'),
    ('c', 'ᶜ'),
    ('d', 'ᵈ'),
    ('e', 'ᵉ'),
    ('f', 'ᶠ'),
    ('g', 'ᵍ'),
    ('h', 'ʰ'),
    ('i', 'ⁱ'),
    ('j', 'ʲ'),
    ('k', 'ᵏ'),
    ('l', 'ˡ'),
    ('m', 'ᵐ'),
    ('n', 'ⁿ'),
    ('o', 'ᵒ'),
    ('p', 'ᵖ'),
    ('r', 'ʳ'),
    ('s', 'ˢ'),
    ('t', 'ᵗ'),
    ('u', 'ᵘ'),
    ('v', 'ᵛ'),
    ('w', 'ʷ'),
    ('x', 'ˣ'),
    ('y', 'ʸ'),
    ('z', 'ᶻ'),
    ('A', 'ᴬ'),
    ('B', 'ᴮ'),
    ('D', 'ᴰ'),
    ('E', 'ᴱ'),
    ('G', 'ᴳ'),
    ('H', 'ᴴ'),
    ('I', 'ᴵ'),
    ('J', 'ᴶ'),
    ('K', 'ᴷ'),
    ('L', 'ᴸ'),
    ('M', 'ᴹ'),
    ('N', 'ᴺ'),
    ('O', 'ᴼ'),
    ('P', 'ᴾ'),
    ('R', 'ᴿ'),
    ('T', 'ᵀ'),
    ('U', 'ᵁ'),
    ('V', 'ⱽ'),
    ('W', 'ᵂ'),
    ('\u{2032}', '\u{2032}'),
    ('\u{b0}', '\u{b0}'),
    // Marks that are drawn small and high already, or are read as raised.
    ('\u{2218}', '\u{b0}'),
    ('\u{22a4}', 'ᵀ'),
    ('*', '*'),
    ('\u{2217}', '*'),
    ('\u{22c6}', '\u{22c6}'),
    ('\u{2020}', '\u{2020}'),
    ('\u{2021}', '\u{2021}'),
    ('\u{2033}', '\u{2033}'),
];

const LOWERED: [(char, char); 33] = [
    ('0', '₀'),
    ('1', '₁'),
    ('2', '₂'),
    ('3', '₃'),
    ('4', '₄'),
    ('5', '₅'),
    ('6', '₆'),
    ('7', '₇'),
    ('8', '₈'),
    ('9', '₉'),
    ('+', '₊'),
    ('-', '₋'),
    ('\u{2212}', '₋'),
    ('=', '₌'),
    ('a', 'ₐ'),
    ('e', 'ₑ'),
    ('h', 'ₕ'),
    ('i', 'ᵢ'),
    ('j', 'ⱼ'),
    ('k', 'ₖ'),
    ('l', 'ₗ'),
    ('m', 'ₘ'),
    ('n', 'ₙ'),
    ('o', 'ₒ'),
    ('p', 'ₚ'),
    ('r', 'ᵣ'),
    ('s', 'ₛ'),
    ('t', 'ₜ'),
    ('u', 'ᵤ'),
    ('v', 'ᵥ'),
    ('x', 'ₓ'),
    // The sun, in a solar mass: nothing else is ever set there.
    ('\u{2299}', '\u{2299}'),
    ('\u{2032}', '\u{2032}'),
];

/// The longest script set in small characters.
const LONGEST: usize = 3;

fn all_of(text: &str, table: &[(char, char)]) -> Option<String> {
    let of = |wanted: fn(&char) -> bool| text.chars().filter(wanted).count();
    if of(|c| !c.is_whitespace()) > LONGEST || of(|c| c.is_alphabetic()) == LONGEST {
        return None;
    }
    text.chars()
        .filter(|character| !character.is_whitespace())
        .map(|character| {
            table
                .iter()
                .find(|(plain, _)| *plain == character)
                .map(|(_, small)| *small)
        })
        .collect()
}

/// `text` in superscript characters, when every one of it has one.
pub(super) fn raised(text: &str) -> Option<String> {
    all_of(text, &RAISED)
}

/// `text` in subscript characters, when every one of it has one.
pub(super) fn lowered(text: &str) -> Option<String> {
    all_of(text, &LOWERED)
}
