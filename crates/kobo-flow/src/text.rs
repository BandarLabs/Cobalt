//! Text: how wide it is, and where a line may end in it.

use crate::clusters;
use crate::style::{Apart, Breaks, Font, Look, Space, Strict, Style, Turned};
use crate::words;
use unicode_linebreak::{break_property, BreakClass as Class};

/// How high the letters of a font are.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Metrics {
    /// Above and below the line they stand on.
    pub ascent: f32,
    pub descent: f32,
    /// How far apart lines are when nothing is said of it.
    pub line: f32,
    /// The height of a small letter.
    pub x_height: f32,
}

/// A sign of a formula that is larger than the letters.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Grown {
    pub wide: f32,
    pub high: f32,
    /// How far it goes above the line, where it grows along that.
    pub up: f32,
    /// How far its upper end leans beyond its width.
    pub lean: f32,
    /// How much of its width is only there because of the upper end, so that
    /// what is lowered beside it goes under that.
    pub tuck: f32,
}

/// Whoever knows the fonts.
pub trait Fonts: std::fmt::Debug {
    fn metrics(&self, font: &Font) -> Metrics;
    /// How far lines go above and below where the letters stand because of
    /// letters that come from other fonts, when nothing is said of the line.
    fn borrowed(&self, _font: &Font, _text: &str) -> Option<(f32, f32)> {
        None
    }
    /// The height of a small letter, the width of a zero and the height of a
    /// capital, as shares of the size of the font, where they are known.
    fn letters(&self, _font: &Font) -> Option<[f32; 3]> {
        None
    }
    /// The width of a piece of text without line breaks in it. What the style
    /// adds between letters and words is not asked for.
    fn width(&self, font: &Font, text: &str) -> f32;
    /// How many times the room between letters goes into a text. Signs that
    /// belong to the letter before them have none of their own.
    fn letters_in(&self, _font: &Font, text: &str) -> usize {
        text.chars().filter(|&c| !is_mark(c)).count()
    }
    /// The widths of all words of a text will be asked for. It costs less to
    /// find them out together. Says for how much of it that was done.
    fn prepare(&self, _font: &Font, text: &str) -> usize {
        text.len()
    }
    /// A sign that is at least so high, or so long if it does not stand
    /// upright. Below zero for a size that is one larger than usual. `None`
    /// where the letter is all there is. With `back` it stands on a line that
    /// goes from right to left, and looks the way it does there.
    fn grown(
        &self,
        _font: &Font,
        _sign: char,
        _upright: bool,
        _back: bool,
        _size: f32,
    ) -> Option<Grown> {
        None
    }
    /// How far the parts of a formula stand from each other in this font, `None`
    /// for one that formulas in books have.
    fn formula(&self, _font: &Font) -> Option<crate::sums::Shares> {
        None
    }
    /// How far the letters go above the line, and where they end below, as far
    /// above it, where that is known.
    fn ink(&self, _font: &Font, _text: &str) -> Option<[f32; 2]> {
        None
    }
    /// The width of a space between two letters, of which some draw nearer to
    /// each other than others.
    fn space(&self, font: &Font, _before: Option<char>, _after: Option<char>) -> f32 {
        self.width(font, " ")
    }
}

/// Widths as they are on average, for when no font is at hand.
#[derive(Clone, Copy, Debug, Default)]
pub struct Average;
impl Fonts for Average {
    fn metrics(&self, font: &Font) -> Metrics {
        Metrics {
            ascent: (font.size * 0.9).round(),
            descent: (font.size * 0.22).round(),
            line: (font.size * 1.15).round(),
            x_height: font.size * 0.45,
        }
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        let fixed = font.family.contains("mono") || font.family.contains("courier");
        let one = |c: char| match c {
            _ if is_mark(c) => 0.0,
            _ if is_wide(c) => 1.0,
            _ if fixed => 0.6,
            ' ' | '\u{a0}' => 0.25,
            'i' | 'j' | 'l' | '|' | '.' | ',' | ':' | ';' | '\'' | '!' | '`' => 0.26,
            'f' | 't' | 'r' | 'I' | '(' | ')' | '[' | ']' | '{' | '}' | '/' | '\\' | '-' => 0.33,
            'm' | 'w' => 0.75,
            'M' | 'W' | '@' | '%' | '\u{2014}' => 0.92,
            'A'..='Z' => 0.67,
            _ => 0.48,
        };
        let sum: f32 = text.chars().map(one).sum();
        sum * font.size * if font.weight >= 600.0 { 1.06 } else { 1.0 }
    }
}
/// Letters that stand over or under another one, and those that are not seen.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{591}'..='\u{5bd}' | '\u{64b}'..='\u{65f}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ad}')
}
/// Letters as wide as they are high, between which a line may end.
pub(crate) fn is_wide(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{115f}' | '\u{2e80}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7a3}'
        | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}' | '\u{ff00}'..='\u{ff60}'
        | '\u{ffe0}'..='\u{ffe6}' | '\u{1f300}'..='\u{1faff}' | '\u{20000}'..='\u{3fffd}')
}
/// Letters of Chinese and Japanese, but not of Korean, which has spaces.
fn is_wide_without_spaces(c: char) -> bool {
    let is_korean =
        matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7a3}');
    is_wide(c) && !is_korean && c < '\u{1f000}'
}
/// What kind of sign it is for the end of a line, in the words of Unicode.
/// Those of ASCII go by a table of their own.
fn kind(c: char) -> Option<Class> {
    (!c.is_ascii()).then(|| break_property(c.into()))
}
/// Letters and pictures that stand for themselves, so that a line may end
/// before and after each.
fn stands_alone(c: char) -> bool {
    use Class::{
        ConditionalJapaneseStarter as SmallKana, EmojiBase, EmojiModifier, HangulLJamo,
        HangulLvSyllable, HangulLvtSyllable, Ideographic, RegionalIndicator,
    };
    let is_letter = matches!(
        kind(c),
        Some(
            Ideographic
                | SmallKana
                | HangulLJamo
                | HangulLvSyllable
                | HangulLvtSyllable
                | EmojiBase
                | EmojiModifier
                | RegionalIndicator
        )
    );
    // A bracket that takes the room of a letter has it before it.
    is_letter || c >= '\u{3000}' && kind(c) == Some(Class::OpenPunctuation)
}
/// Closing marks, which do not begin a line.
fn sticks_to_last(c: char) -> bool {
    use Class::{
        After, CloseParenthesis, ClosePunctuation, Exclamation, InfixSeparator, Inseparable,
        NonBreakingGlue, NonStarter, Quotation, WordJoiner,
    };
    matches!(
        kind(c),
        Some(
            After
                | ClosePunctuation
                | CloseParenthesis
                | Exclamation
                | InfixSeparator
                | Inseparable
                | NonBreakingGlue
                | NonStarter
                | Quotation
                | WordJoiner
        )
    )
}
/// Opening marks, which do not end one.
fn sticks_to_next(c: char) -> bool {
    use Class::{Before, NonBreakingGlue, OpenPunctuation, Quotation, WordJoiner};
    matches!(
        kind(c),
        Some(Before | NonBreakingGlue | OpenPunctuation | Quotation | WordJoiner)
    )
}
/// Quotation marks that begin or end something, in most languages.
fn opens_quote(c: char) -> bool {
    matches!(c, '\u{ab}' | '\u{2018}' | '\u{201a}'..='\u{201c}' | '\u{201e}'..='\u{201f}' | '\u{2039}')
}
fn closes_quote(c: char) -> bool {
    matches!(c, '\u{bb}' | '\u{2019}' | '\u{201d}' | '\u{203a}')
}

/// White space of any width, whether it is kept or not.
pub(crate) fn is_blank(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\r' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}
/// Which share of its room a sign that is as wide as a letter leaves empty at
/// its end, or at its start.
pub(crate) fn empty_side(c: char, at_end: bool) -> f32 {
    match at_end {
        _ if c == '\u{30fb}' => 0.25,
        true if closes_wide(c) => 0.5,
        false if opens_wide(c) => 0.5,
        _ => 0.0,
    }
}
/// Signs that show something only in the first half of their room.
pub(crate) fn closes_wide(c: char) -> bool {
    matches!(
        c,
        '\u{3001}'
            | '\u{3002}'
            | '\u{ff0c}'
            | '\u{ff0e}'
            | '\u{ff09}'
            | '\u{ff3d}'
            | '\u{ff5d}'
            | '\u{ff60}'
    ) || matches!(
        c,
        '\u{3009}'
            | '\u{300b}'
            | '\u{300d}'
            | '\u{300f}'
            | '\u{3011}'
            | '\u{3015}'
            | '\u{3017}'
            | '\u{3019}'
            | '\u{301b}'
            | '\u{301e}'
            | '\u{301f}'
    )
}
/// Those that do so only in the second.
fn opens_wide(c: char) -> bool {
    matches!(c, '\u{ff08}' | '\u{ff3b}' | '\u{ff5b}' | '\u{ff5f}')
        || matches!(
            c,
            '\u{3008}'
                | '\u{300a}'
                | '\u{300c}'
                | '\u{300e}'
                | '\u{3010}'
                | '\u{3014}'
                | '\u{3016}'
                | '\u{3018}'
                | '\u{301a}'
                | '\u{301d}'
        )
}

/// Whether the first of two signs gives up the empty half that it has, as each
/// of them is as wide as a letter though only half of it shows something.
pub fn draw_near(a: char, b: char) -> bool {
    let is_empty = |c| matches!(c, '\u{3000}' | '\u{30fb}' | '\u{ff1a}' | '\u{ff1b}');
    (closes_wide(a) && (closes_wide(b) || opens_wide(b) || is_empty(b)))
        || (opens_wide(b) && (opens_wide(a) || is_empty(a)))
}
/// Of two signs that draw near, whether the first gives up its empty half.
pub(crate) fn is_first_nearer(a: char, b: char) -> bool {
    closes_wide(a) && !opens_wide(b)
}
/// How much less room two signs take at this place in a text than each by
/// itself. The font is asked, as it may not have them. For `prefix` only what
/// the first gives up counts: the second does so on the other side of the cut.
pub(crate) fn pair_change(
    fonts: &dyn Fonts,
    font: &Font,
    text: &str,
    at: usize,
    prefix: bool,
) -> f32 {
    let Some((left, right)) = text.split_at_checked(at) else {
        return 0.0;
    };
    let last = left.chars().next_back().filter(|&c| c >= '\u{3000}');
    let (Some(a), Some(b)) = (last, right.chars().next()) else {
        return 0.0;
    };
    let is_first = is_first_nearer(a, b);
    let is_turned = matches!(font.turned(), Turned::Together | Turned::Upright);
    if !draw_near(a, b) || prefix && !is_first || font.keeps_halves() || is_turned {
        return 0.0;
    }
    let (from, to) = (at - a.len_utf8(), at + b.len_utf8());
    let wide = |t: &str| fonts.width(font, t);
    wide(&text[from..to]) - wide(&text[from..at]) - wide(&text[at..to])
}
/// Whether some room goes between two letters, since one of them is of Chinese
/// or Japanese and the other is not.
pub fn stand_apart(apart: Apart, a: char, b: char) -> bool {
    let other = match (is_ideograph(a), is_ideograph(b)) {
        (true, false) => b,
        (false, true) => a,
        _ => return false,
    };
    match other {
        '0'..='9' => apart.numbers,
        c if c.is_ascii() => apart.letters && c.is_ascii_alphabetic(),
        // As wide as those they stand between, or in a circle.
        c if is_wide(c) || matches!(c, '\u{2100}'..='\u{2bff}') => false,
        c if c.is_alphabetic() => apart.letters,
        c => {
            let is_share = matches!(c, '\u{b2}' | '\u{b3}' | '\u{b9}' | '\u{bc}'..='\u{be}'
                | '\u{2070}'..='\u{209f}');
            apart.numbers && c.is_numeric() && !is_share
        }
    }
}
/// How much room that is, as a share of the size of the letters.
pub const APART: f32 = 0.125;
/// Letters of Chinese and Japanese, but not their signs.
fn is_ideograph(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{2fd5}' | '\u{3005}' | '\u{3007}' | '\u{3021}'..='\u{3029}'
        | '\u{3038}'..='\u{303b}' | '\u{3041}'..='\u{309f}' | '\u{30a1}'..='\u{30fa}'
        | '\u{30fc}'..='\u{30ff}' | '\u{31c0}'..='\u{31ff}' | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3fffd}')
}
/// Whether a sign only says which way the letters go that are around it.
pub(crate) fn is_way(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
/// The last letter of a text, whatever marks are on it.
pub fn last_letter(text: &str) -> Option<char> {
    text.chars()
        .rev()
        .find(|&c| !is_mark(c) && !clusters::extends(c))
}
/// Whether a box in the line that comes after this letter stays with it.
pub(crate) fn keeps(last: Option<char>) -> bool {
    last.is_some_and(|c| {
        matches!(
            c,
            '(' | '[' | '{' | '\u{a0}' | '\u{202f}' | '\u{2060}' | '\u{feff}'
        )
    })
}
/// Where the white space of other widths than usual begins that a text ends
/// with. It stands beyond the end of a line and does not count.
pub(crate) fn blank_tail(text: &str) -> usize {
    let is_it = |c: char| {
        matches!(c, '\u{1680}' | '\u{2000}'..='\u{2006}' | '\u{2008}'..='\u{200a}'
            | '\u{205f}' | '\u{3000}')
    };
    text.trim_end_matches(is_it).len()
}
/// Where a text that ends with such blanks after a wide letter may be spread
/// between the two.
pub(crate) fn gap_at_end(text: &str) -> Option<usize> {
    let at = blank_tail(text);
    let last = text.get(..at)?.chars().next_back()?;
    (at < text.len() && is_wide(last)).then_some(at)
}
/// How wide a tab is that begins so far from where lines begin. The stops are
/// those of the block that the lines are in, whatever font the tab is in.
pub(crate) fn tab(fonts: &dyn Fonts, look: &Look, block: &Look, x: f32) -> f32 {
    let step = look.tab[0] + look.tab[1] * width(fonts, &block.font, " ");
    if step <= 0.0 {
        return 0.0;
    }
    let stop = ((x / step + 0.001).floor() + 1.0) * step;
    // One that nobody would see goes on to the next stop.
    let font = &block.font;
    let zero = match font.turned() {
        Turned::Upright => font.size,
        _ => fonts
            .letters(font)
            .map_or_else(|| fonts.width(font, " "), |l| l[1] * font.size),
    };
    match stop - x < zero / 2.0 {
        true => stop + step - x,
        false => stop - x,
    }
}
/// The width of the hyphen that a line ends with within a word.
pub(crate) fn hyphen(fonts: &dyn Fonts, look: &Look) -> f32 {
    standing(fonts, &look.font, look.hyphen())
        .unwrap_or_else(|| fonts.width(&look.font, look.hyphen()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Word,
    /// White space that may go at the end of a line.
    Space,
    /// The line ends here.
    Break,
}
/// A piece of text that no line ends within, unless it is cut.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Piece {
    pub kind: Kind,
    /// Bytes of the text.
    pub from: u32,
    pub to: u32,
    pub width: f32,
    /// A line may end before it, even without a space.
    pub splits: bool,
}

/// These take part in the paragraph bidi algorithm, but once the runs
/// have been resolved they have neither ink nor advance. In particular an
/// embedding control must not select a font for the letters beside it.
fn hidden(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200e}' | '\u{200f}'
             | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
/// A leftward letter inside a rightward fragment was explicitly
/// overridden when the paragraph was laid out.
pub fn has_leftward_letter(t: &str) -> bool {
    use unicode_bidi::BidiClass::{AL, R};
    !t.is_ascii()
        && t.chars()
            .any(|c| matches!(unicode_bidi::bidi_class(c), AL | R))
}
/// A text as it is drawn, with its white space made into plain spaces.
pub(crate) fn shown(part: &str, collapse: bool) -> std::borrow::Cow<'_, str> {
    let is_space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
    let mut last = false;
    let plain = part.chars().all(|c| {
        let again = std::mem::replace(&mut last, c == ' ');
        !hidden(c) && (!is_space(c) || (c == ' ' && !(again && collapse)))
    });
    if plain {
        return part.into();
    }
    let mut out = String::with_capacity(part.len());
    let mut last = false;
    for c in part.chars() {
        if hidden(c) {
            continue;
        }
        if !is_space(c) {
            out.push(c);
            last = false;
            continue;
        }
        let again = std::mem::replace(&mut last, true);
        match c {
            _ if collapse && again => {}
            // It is a piece of its own that shows nothing.
            '\t' | '\n' if !collapse => {}
            _ => out.push(' '),
        }
    }
    out.into()
}
/// How much of a line that runs downwards letters take that stand on it, each
/// for itself or all of them together.
fn standing(fonts: &dyn Fonts, font: &Font, text: &str) -> Option<f32> {
    match font.turned() {
        Turned::Together => Some(if text.is_empty() { 0.0 } else { font.size }),
        Turned::Upright => {
            let m = fonts.metrics(font);
            let one = |c: char| match c {
                _ if is_mark(c) => 0.0,
                ' ' | '\u{a0}' => fonts.width(font, " ") + font.letter + font.word,
                _ if stands(c) => font.size + font.letter,
                _ => m.ascent + m.descent + font.letter,
            };
            Some(text.chars().map(one).sum())
        }
        _ => None,
    }
}
/// Whether a letter stands on a line that runs downwards when nothing is said
/// about it, and does not lie on its side.
pub fn stands(c: char) -> bool {
    is_wide(c)
        || matches!(c, '\u{a9}' | '\u{ae}' | '\u{2160}'..='\u{2188}' | '\u{2460}'..='\u{24ff}'
        | '\u{25a0}'..='\u{27bf}' | '\u{203b}' | '\u{2042}' | '\u{2051}')
}
/// The pieces of a line as they stand from left to right, and which of them are
/// read to the left.
pub fn directions(text: &str, leftward: bool) -> Vec<(std::ops::Range<usize>, bool)> {
    crate::order::directions(text, leftward)
}
/// How wide a text is, all in one line.
pub fn width(fonts: &dyn Fonts, font: &Font, text: &str) -> f32 {
    if font.details.is_some() {
        if let Some(w) = standing(fonts, font, text) {
            return w;
        }
    }
    // Places where a word may be parted are not seen until it is.
    if !text.is_ascii() && text.contains(hidden) {
        return width(fonts, font, &text.replace(hidden, ""));
    }
    let mut w = fonts.width(font, text);
    if font.letter != 0.0 {
        let n = match text.is_ascii() {
            true => text.len(),
            false => fonts.letters_in(font, text),
        };
        w += font.letter * n as f32;
    }
    if font.word != 0.0 {
        w += font.word * text.chars().filter(|c| matches!(c, ' ' | '\u{a0}')).count() as f32;
    }
    w
}
pub fn metrics<'a>(fonts: &dyn Fonts, look: &'a Look) -> &'a Metrics {
    look.metrics.get_or_init(|| {
        let m = fonts.metrics(&look.font);
        let lies = matches!(look.font.turned(), Turned::Sideways | Turned::Upward);
        if !look.mode.vertical || lies {
            return m;
        }
        // Letters that stand below each other have their middles on one line.
        let half = (m.ascent + m.descent) / 2.0;
        Metrics {
            ascent: half,
            descent: half,
            ..m
        }
    })
}
/// How high a line of nothing but this text is.
pub fn line_height(fonts: &dyn Fonts, look: &Look) -> f32 {
    look.line_height.unwrap_or_else(|| {
        let m = metrics(fonts, look);
        match look.display {
            // It stands as near as it can.
            crate::style::Display::RubyText => m.ascent + m.descent,
            _ => m.line,
        }
    })
}

/// How far a line of nothing but this text goes above and below where the
/// letters stand. What is left over goes in whole dots above.
pub(crate) fn around(fonts: &dyn Fonts, look: &Look, dot: f32) -> (f32, f32) {
    let m = *metrics(fonts, look);
    let more = line_height(fonts, look) - m.ascent - m.descent;
    let above = (more / 2.0 / dot).floor() * dot;
    (m.ascent + above, m.descent + more - above)
}

/// Letters that stand side by side in the room of one, spaces and all. White
/// space alone does so only where it is said of nothing else, as there is also
/// some between blocks.
pub(crate) fn as_one(
    fonts: &dyn Fonts,
    style: &Style,
    text: &str,
    is_apart: bool,
) -> Option<Piece> {
    let font = &*style.font;
    if font.turned() != Turned::Together || text.is_empty() {
        return None;
    }
    let space = &style.space;
    let ends = |c: char| c == '\n' && (space.keep_breaks || !space.collapse);
    if text.contains(ends) || (space.collapse && !is_apart && text.trim().is_empty()) {
        return None;
    }
    Some(Piece {
        kind: Kind::Word,
        from: 0,
        to: text.len() as u32,
        width: width(fonts, font, text),
        splits: false,
    })
}

/// Not more than `most` of them, and nothing of the text after these.
pub(crate) fn split(fonts: &dyn Fonts, style: &Style, text: &str, most: usize) -> Vec<Piece> {
    let mut out = Vec::new();
    let Space {
        collapse,
        keep_breaks,
        ..
    } = style.space;
    let font = &*style.font;
    let mut prepared = 0;
    // Where words end in letters that have no spaces between them, and how far
    // that is known.
    let (mut unspaced, mut ends) = (0, Vec::new());
    let space = width(fonts, font, " ");
    let (keeps_halves, apart) = (font.keeps_halves(), font.apart());
    let mut chars = text.char_indices().peekable();
    let mut last: Option<char> = None;
    let mut first: Option<char> = None;
    while let Some(&(from, c)) = chars.peek().filter(|_| out.len() < most) {
        crate::held::grow(&mut out);
        let piece = |kind, to: usize, width| Piece {
            kind,
            from: from as u32,
            to: to as u32,
            width,
            splits: false,
        };
        // HTML parsing has already normalized source newlines. A CR
        // left in the DOM (for example from &#13;) behaves like a space.
        if c == '\n' && (keep_breaks || !collapse) {
            chars.next();
            let to = chars.peek().map_or(text.len(), |x| x.0);
            out.push(piece(Kind::Break, to, 0.0));
            last = None;
            continue;
        }
        if c == '\t' && !collapse {
            // How wide it is hangs on where it stands.
            chars.next();
            last = None;
            out.push(piece(Kind::Space, from + 1, space * 8.0));
            continue;
        }
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            let (mut n, mut had_break) = (0.0, false);
            while let Some(&(_, c)) = chars.peek() {
                match c {
                    ' ' | '\r' => n += 1.0,
                    '\t' if collapse => n += 1.0,
                    '\n' if keep_breaks => {
                        had_break = true;
                        break;
                    }
                    '\n' if collapse => n += 1.0,
                    _ => break,
                }
                chars.next();
                if style.space.break_spaces {
                    break;
                }
            }
            let to = chars.peek().map_or(text.len(), |x| x.0);
            // Between two wide letters the end of a line in the markup is
            // nothing.
            let joins = collapse
                && last.is_some_and(is_wide_without_spaces)
                && chars.peek().is_some_and(|x| is_wide_without_spaces(x.1))
                && text[from..to].contains('\n');
            last = None;
            if (collapse && had_break) || joins {
                continue;
            }
            let w = if collapse { space } else { space * n };
            out.push(piece(Kind::Space, to, w));
            continue;
        }
        // A word, up to where a line may end.
        if from >= prepared {
            prepared = from + fonts.prepare(font, &text[from..]);
        }
        let splits = last.is_some();
        let mut to = from;
        while let Some(&(at, c)) = chars.peek() {
            if matches!(c, ' ' | '\t' | '\n' | '\r') {
                last = None;
                break;
            }
            if at > from {
                let is_within =
                    at < unspaced && !matches!(style.breaks, Breaks::All | Breaks::Anywhere);
                let splits = match is_within {
                    true => ends.binary_search(&at).is_ok(),
                    false => {
                        let inner = text[at + c.len_utf8()..].chars().next();
                        may_split(style, [first, last], c)
                            && !(opens_quote(c) && inner.is_some_and(|c| !is_wide(c)))
                    }
                };
                if splits {
                    break;
                }
            }
            if at >= unspaced && words::is_unspaced(c) {
                let (long, found) = words::ends(&text[at..]);
                unspaced = at + long;
                ends = found;
                ends.iter_mut().for_each(|e| *e += at);
            }
            first = last;
            last = Some(c);
            to = at + clusters::end(&text[at..]);
            let mut end = c;
            while let Some((_, mark)) = chars.next_if(|x| x.0 < to) {
                end = mark;
            }
            // What joins to the next letter counts, and what a line may end
            // after. Other marks do not.
            if matches!(end, '\u{200d}' | '\u{1b44}' | '\u{a9c0}')
                || end != c && kind(end) == Some(Class::After)
            {
                last = Some(end);
            }
        }
        let mut w = width(fonts, font, &text[from..to]);
        if let (Some(a), Some(&(_, b))) = (last, chars.peek()) {
            // Two signs that draw nearer to each other, or stand apart, may be
            // in two pieces, and so may two letters of one word.
            let is_soft = a == '\u{ad}';
            let a = first.filter(|_| is_soft).unwrap_or(a);
            let is_one = is_soft && a.is_alphabetic() && b.is_alphabetic();
            if (!keeps_halves && draw_near(a, b)) || stand_apart(apart, a, b) || is_one {
                let both: String = [a, b].iter().collect();
                let (a, b) = both.split_at(a.len_utf8());
                let one = |t: &str| fonts.width(font, t);
                w += one(&both) - one(a) - one(b);
            }
        }
        out.push(Piece {
            splits,
            ..piece(Kind::Word, to, w)
        });
        if matches!(chars.peek(), None | Some((_, ' ' | '\t' | '\n' | '\r'))) {
            last = None;
        }
    }
    // Some letters draw nearer to a space.
    {
        let letter = |p: &Piece| {
            Some(&text[p.from as usize..p.to as usize]).filter(|_| p.kind == Kind::Word)
        };
        for i in 0..out.len() {
            let p = &out[i];
            let is_tab = !collapse && text[p.from as usize..].starts_with('\t');
            if p.kind != Kind::Space || is_tab {
                continue;
            }
            let before = i
                .checked_sub(1)
                .and_then(|i| letter(&out[i])?.chars().next_back());
            let after = out.get(i + 1).and_then(|p| letter(p)?.chars().next());
            if before.is_some() || after.is_some() {
                out[i].width += fonts.space(font, before, after) - fonts.space(font, None, None);
            }
        }
    }
    out
}
/// Whether a line may end between two letters.
///
/// The two before are told, the nearer one second. Letters of ASCII go by what
/// the usual browser does, which has a table of its own for them, and all
/// others by the rules of Unicode.
pub(crate) fn may_split(style: &Style, before: [Option<char>; 2], next: char) -> bool {
    let [first, Some(last)] = before else {
        return false;
    };
    let breaks = style.breaks;
    if last == '\u{ad}' {
        return breaks != Breaks::Phrases && style.parting.as_ref().is_none_or(|p| p.at_soft);
    }
    if last == '\u{200b}' {
        return true;
    }
    if is_mark(next) || clusters::extends(next) || last == '\u{200d}' {
        return false;
    }
    // A preserved ideographic space occupies a full advance and is a
    // break opportunity even before another space of the same kind.
    if style.space.break_spaces && last == '\u{3000}' {
        return true;
    }
    if breaks == Breaks::Anywhere || is_syllable(last, next) {
        return true;
    }
    if words::is_unspaced(last) && words::is_unspaced(next) {
        // Two texts meet here, of which one is a link or the like. Those begin
        // and end where words do.
        return true;
    }
    // Where any letter may end a line it is treated like an ideograph, after
    // which these may begin one in the loosest way.
    if breaks == Breaks::All
        && style.strict == Strict::No
        && last.is_alphanumeric()
        && matches!(next, '\u{2010}' | '\u{2013}')
    {
        return true;
    }
    let is_opening = |c: char| matches!(c, '(' | '<' | '[' | '{');
    let holds_on = matches!(last, '\'' | '(' | '[' | '{') || sticks_to_next(last);
    let is_held = sticks_to_last(next)
        || matches!(
            next,
            '!' | '"' | '\'' | ')' | ',' | '.' | '/' | ':' | ';' | '?' | ']' | '}'
        );
    // Between letters of Chinese and Japanese a quotation has no spaces around
    // it, so lines end where it begins and where it is over.
    if is_wide(last) && opens_quote(next) {
        return !sticks_to_next(last);
    }
    if is_wide(next) && closes_quote(last) && first.is_some_and(is_wide) {
        return !sticks_to_last(next);
    }
    if is_wide(last) && may_begin(style, next) {
        return !holds_on;
    }
    if holds_on
        || is_held
        || style.strict == Strict::Yes && kind(next) == Some(Class::ConditionalJapaneseStarter)
    {
        return false;
    }
    if breaks == Breaks::All {
        return next != '-';
    }
    if breaks == Breaks::Phrases && is_in(style, &["ja"]) {
        // A phrase is a word with the endings after it, which are written in
        // round letters where the next word seldom begins with one.
        let is_round = |c| matches!(c, '\u{3041}'..='\u{309f}');
        if is_ideograph(last) && is_ideograph(next) {
            return is_round(last) && !is_round(next);
        }
    }
    if stands_alone(last) || stands_alone(next) {
        let is_sum = matches!(last, '$' | '+' | '\\')
            || (is_wide(last) && next == '%')
            || kind(last) == Some(Class::Prefix)
            || kind(next) == Some(Class::Postfix);
        // Words that are kept whole still end at signs between them.
        let is_sign = |c| {
            matches!(c, '\u{3000}'..='\u{3004}' | '\u{3008}'..='\u{301f}' | '\u{30fb}')
                || matches!(c, '\u{ff01}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff65}')
        };
        let keeps = breaks == Breaks::Keep && !is_sign(last) && !is_sign(next);
        return !keeps && !is_sum;
    }
    if next == '\u{2014}' {
        return last != '"';
    }
    let before_sums = matches!(next, '$' | '%' | '(' | '+' | '[' | '\\' | '{');
    match last {
        '?' | '\u{2014}' | '\u{2026}' => true,
        // Before a number it may be a minus, but not right after a letter.
        '-' if next.is_ascii_digit() => first.is_some_and(|c| c.is_ascii_alphanumeric()),
        '-' => next != '$',
        '\u{b0}' | '\u{20ac}' => before_sums,
        '!' | '}' | '|' => is_opening(next) || !next.is_ascii(),
        '"' | '#' | '&' | '*' | '=' | '>' | '~' | '%' | ')' | ',' | '.' | ':' | ';' | ']' | '+'
        | '\\' => is_opening(next),
        // Hyphens and dashes, and what ends words and sentences elsewhere.
        _ if kind(next) == Some(Class::Before) => true,
        _ => matches!(
            kind(last),
            Some(
                Class::Inseparable
                    | Class::After
                    | Class::ClosePunctuation
                    | Class::Exclamation
                    | Class::NonStarter
            )
        ),
    }
}
/// Whether two letters of a script are parted that has no spaces and whose
/// lines may end after any syllable. A sign that joins the next letter to the
/// one before it stands for that one here.
fn is_syllable(last: char, next: char) -> bool {
    let script = |c| match c {
        '\u{1b05}'..='\u{1b33}' | '\u{1b45}'..='\u{1b4c}' => 1,
        '\u{1bc0}'..='\u{1be5}' => 2,
        '\u{a984}'..='\u{a9b2}' => 3,
        '\u{aa00}'..='\u{aa28}' => 4,
        _ => 0,
    };
    script(last) != 0 && script(last) == script(next)
}
/// Whether the page says that a text is in one of these languages.
fn is_in(style: &Style, all: &[&str]) -> bool {
    let first = style
        .parting
        .as_ref()
        .and_then(|p| p.language.split('-').next());
    first.is_some_and(|l| all.contains(&l))
}
/// Whether a sign that usually stands with what is before it may come first in
/// a line, since the page does not want the strictest of those rules.
fn may_begin(style: &Style, next: char) -> bool {
    if matches!(next, '\u{301c}' | '\u{30a0}') && style.strict != Strict::Yes {
        return is_in(style, &["ja", "zh"]);
    }
    if style.strict != Strict::No {
        return false;
    }
    let is_repeated = matches!(
        next,
        '\u{3005}' | '\u{303b}' | '\u{309d}' | '\u{309e}' | '\u{30fd}' | '\u{30fe}'
    );
    let is_other = matches!(
        next,
        // Dashes, dots and colons between words, and marks that end a sentence.
        '\u{2010}'
            | '\u{2013}'
            | '\u{30fb}'
            | '\u{ff1a}'
            | '\u{ff1b}'
            | '\u{ff65}'
            | '\u{203c}'
            | '\u{2047}'
            ..='\u{2049}' | '\u{ff01}' | '\u{ff1f}'
            // Units after a number.
            | '\u{b0}' | '\u{2030}' | '\u{2032}' | '\u{2033}' | '\u{2035}' | '\u{2103}'
            | '\u{2109}' | '\u{fe6a}' | '\u{ff05}' | '\u{ffe0}'
    );
    is_repeated || is_other && is_in(style, &["ja", "zh"])
}
/// Pieces of a text from its start on, each twice as long as the one before,
/// and at last all of it. What a line takes of a very long word is found with
/// the first few, without looking at the rest of the word for every line.
fn ahead(text: &str) -> impl Iterator<Item = usize> + '_ {
    let mut long = 32;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let mut end = long.min(text.len());
        // Not between a letter and its marks.
        end = clusters::edge(text, end);
        long *= 2;
        done = end == text.len();
        Some(end)
    })
}
/// How much of a word, in bytes and at least one letter with its marks, goes
/// into so much room.
pub(crate) fn cut(fonts: &dyn Fonts, font: &Font, text: &str, room: f32) -> (usize, f32) {
    let first = clusters::end(text);
    let mut good = (first, width(fonts, font, &text[..first]));
    let mut most = text.len();
    for end in ahead(text).skip_while(|&e| e <= first) {
        let w = width(fonts, font, &text[..end]);
        if w > room {
            most = end;
            break;
        }
        good = (end, w);
    }
    // Letters are measured by the group, halving where the end is.
    let mut from = good.0;
    let mut ends: Vec<usize> = Vec::new();
    while from < most {
        from += clusters::end(&text[from..]);
        ends.push(from);
    }
    ends.pop();
    let (mut low, mut high) = (0, ends.len());
    while low < high {
        let mid = (low + high) / 2;
        let w = width(fonts, font, &text[..ends[mid]]);
        if w <= room {
            good = (ends[mid], w);
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    good
}
/// How wide a text is, or nothing where its first part does not go into the
/// room already.
pub(crate) fn width_within(fonts: &dyn Fonts, font: &Font, text: &str, room: f32) -> Option<f32> {
    // Letters may draw nearer to each other, but not by that much.
    let (room, narrows) = (room + font.size, font.letter < 0.0 || font.word < 0.0);
    for end in ahead(text) {
        let w = width(fonts, font, &text[..end]);
        if end == text.len() {
            return Some(w);
        }
        if w > room && !narrows {
            return None;
        }
    }
    Some(0.0)
}

#[test]
fn carriage_returns_are_spaces_and_form_feeds_keep_their_offsets() {
    for (collapse, keep_breaks, break_spaces) in [
        (true, false, false),
        (true, true, false),
        (false, true, false),
        (false, true, true),
    ] {
        let style = Style {
            space: Space {
                collapse,
                keep_breaks,
                break_spaces,
                wrap: true,
            },
            ..Style::default()
        };
        let parts = |t: &str| split(&Average, &style, t, 32);
        assert_eq!(parts("a\r\rb\rc"), parts("a  b c"));
        assert_eq!(shown("a\r\rb", collapse), shown("a  b", collapse));
        let form = parts("\u{c}");
        assert_eq!(form.len(), 1);
        assert_eq!((form[0].kind, form[0].from, form[0].to), (Kind::Word, 0, 1));
        assert_eq!(shown("\u{c}", collapse), "\u{c}");
        if keep_breaks {
            assert_eq!(parts("\n")[0].kind, Kind::Break);
        }
    }
}
