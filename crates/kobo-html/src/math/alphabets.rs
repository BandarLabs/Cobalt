//! The styled alphabets Unicode keeps for mathematics.
//!
//! `𝝎`, `𝓛` and `𝔼` are characters of their own, and `MathML` spells a bold
//! omega or a script L with them. Hardly any font has them: not the reading
//! face and not the one formulae are typeset in, where each came out as a
//! blank the width of a letter. So a styled letter is always taken apart
//! here, into the letter and the style it is wearing.

/// What a styled letter is wearing, as the TeX command that puts it on.
pub(super) type Style = &'static str;

const BOLD: Style = r"\boldsymbol";
const UPRIGHT_BOLD: Style = r"\mathbf";
const SCRIPT: Style = r"\mathcal";
const FRAKTUR: Style = r"\mathfrak";
const DOUBLE: Style = r"\mathbb";
const SANS: Style = r"\mathsf";
const MONO: Style = r"\mathtt";
/// Italic is what mathematics is set in anyway.
const NONE: Style = "";

/// The letter `character` is drawn from, and the style it wears.
pub(super) fn unstyled(character: char) -> Option<(char, Style)> {
    let code = character as u32;
    match code {
        0x2100..=0x214F => letterlike(character),
        0x1D400..=0x1D6A3 => latin(code - 0x1D400),
        0x1D6A4 => Some(('\u{131}', NONE)),
        0x1D6A5 => Some(('\u{237}', NONE)),
        0x1D6A8..=0x1D7C9 => greek(code - 0x1D6A8),
        0x1D7CE..=0x1D7FF => digit(code - 0x1D7CE),
        _ => None,
    }
}

/// Thirteen alphabets of fifty-two letters, capitals first.
fn latin(at: u32) -> Option<(char, Style)> {
    const STYLES: [Style; 13] = [
        UPRIGHT_BOLD,
        NONE,
        BOLD,
        SCRIPT,
        SCRIPT,
        FRAKTUR,
        DOUBLE,
        FRAKTUR,
        SANS,
        SANS,
        SANS,
        SANS,
        MONO,
    ];
    let letter = at % 52;
    let first = if letter < 26 { 'A' } else { 'a' };
    let letter = char::from_u32(first as u32 + letter % 26)?;
    Some((letter, *STYLES.get(at as usize / 52)?))
}

/// Five alphabets of fifty-eight, each in the order of the Greek block with
/// the letter forms that have code points elsewhere tucked in.
fn greek(at: u32) -> Option<(char, Style)> {
    const ALPHABET: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΘΣΤΥΦΧΨΩ∇αβγδεζηθικλμνξοπρςστυφχψω∂ϵϑϰϕϱϖ";
    const STYLES: [Style; 5] = [BOLD, NONE, BOLD, BOLD, BOLD];
    let letter = ALPHABET.chars().nth(at as usize % 58)?;
    Some((letter, *STYLES.get(at as usize / 58)?))
}

/// Five runs of ten digits.
fn digit(at: u32) -> Option<(char, Style)> {
    const STYLES: [Style; 5] = [UPRIGHT_BOLD, DOUBLE, SANS, SANS, MONO];
    let digit = char::from_u32('0' as u32 + at % 10)?;
    Some((digit, *STYLES.get(at as usize / 10)?))
}

/// The letters that were given code points of their own before the alphabets
/// above existed.
///
/// `\mathcal{L}` is `ℒ`, not the `𝓛` of the run above, and `\mathbb{R}` is
/// `ℝ`: the letters mathematicians were already using went into Letterlike
/// Symbols, and the later block was left with holes where they would have
/// been. A paper whose loss is called `\mathcal{L}` says it on every second
/// line, and came out as a row of boxes where it had written a name.
///
/// Letters only. The block also holds `№`, `℃` and the ounce sign, none of
/// which is a letter wearing a style, and those are left as they are.
fn letterlike(character: char) -> Option<(char, Style)> {
    Some(match character {
        'ℂ' => ('C', DOUBLE),
        'ℍ' => ('H', DOUBLE),
        'ℕ' => ('N', DOUBLE),
        'ℙ' => ('P', DOUBLE),
        'ℚ' => ('Q', DOUBLE),
        'ℝ' => ('R', DOUBLE),
        'ℤ' => ('Z', DOUBLE),
        'ℬ' => ('B', SCRIPT),
        '\u{2107}' | 'ℰ' => ('E', SCRIPT),
        'ℱ' => ('F', SCRIPT),
        'ℋ' => ('H', SCRIPT),
        'ℐ' => ('I', SCRIPT),
        'ℒ' => ('L', SCRIPT),
        'ℳ' => ('M', SCRIPT),
        'ℛ' => ('R', SCRIPT),
        '\u{2118}' => ('P', SCRIPT),
        'ℯ' | '\u{2147}' => ('e', NONE),
        'ℊ' => ('g', NONE),
        'ℴ' => ('o', NONE),
        'ℭ' => ('C', FRAKTUR),
        'ℌ' => ('H', FRAKTUR),
        'ℑ' => ('I', FRAKTUR),
        'ℜ' => ('R', FRAKTUR),
        'ℨ' => ('Z', FRAKTUR),
        '\u{210E}' | '\u{210F}' => ('h', NONE),
        '\u{2113}' => ('l', NONE),
        // Canonically the Greek letter, which every face covers.
        '\u{2126}' => ('\u{3a9}', NONE),
        '\u{2145}' => ('D', NONE),
        '\u{2146}' => ('d', NONE),
        '\u{2148}' => ('i', NONE),
        '\u{2149}' => ('j', NONE),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::unstyled;

    #[test]
    fn a_styled_greek_letter_is_that_greek_letter() {
        // Bold omega was read as the Latin letter at the same place in the
        // run before it, and `|𝝎(B)|` reached the page as `|O(B)|`.
        assert_eq!(unstyled('𝝎'), Some(('ω', r"\boldsymbol")));
        assert_eq!(unstyled('𝛀'), Some(('Ω', r"\boldsymbol")));
        assert_eq!(unstyled('𝛼'), Some(('α', "")));
        assert_eq!(unstyled('𝜕'), Some(('∂', "")));
        assert_eq!(unstyled('𝜽'), Some(('θ', r"\boldsymbol")));
    }

    #[test]
    fn a_styled_latin_letter_or_digit_keeps_its_style_beside_it() {
        assert_eq!(unstyled('𝐱'), Some(('x', r"\mathbf")));
        assert_eq!(unstyled('𝔼'), Some(('E', r"\mathbb")));
        assert_eq!(unstyled('𝓛'), Some(('L', r"\mathcal")));
        assert_eq!(unstyled('𝔤'), Some(('g', r"\mathfrak")));
        assert_eq!(unstyled('𝟙'), Some(('1', r"\mathbb")));
        assert_eq!(unstyled('𝟎'), Some(('0', r"\mathbf")));
        assert_eq!(unstyled('ℒ'), Some(('L', r"\mathcal")));
    }

    #[test]
    fn a_character_that_is_not_a_styled_letter_is_left_alone() {
        for character in ['x', 'ω', '№', '℃', '∑'] {
            assert_eq!(unstyled(character), None, "{character}");
        }
    }
}
