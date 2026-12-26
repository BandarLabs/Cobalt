//! Text: how wide it is, and where a line may end in it.

use crate::style::{Breaks, Font, Look, Space, Style};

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
/// Closing marks, which do not begin a line.
fn sticks_to_last(c: char) -> bool {
    matches!(
        c,
        '\u{3001}'
            | '\u{3002}'
            | '\u{3005}'
            | '\u{3009}'
            | '\u{300b}'
            | '\u{300d}'
            | '\u{300f}'
            | '\u{3011}'
            | '\u{3015}'
            | '\u{30fb}'
            | '\u{ff01}'
            | '\u{ff09}'
            | '\u{ff0c}'
            | '\u{ff0e}'
            | '\u{ff1a}'
            | '\u{ff1b}'
            | '\u{ff1f}'
    )
}
/// Opening marks, which do not end one.
fn sticks_to_next(c: char) -> bool {
    matches!(
        c,
        '\u{3008}' | '\u{300a}' | '\u{300c}' | '\u{300e}' | '\u{3010}' | '\u{3014}' | '\u{ff08}'
    )
}

/// Whether the first of two signs gives up the empty half that it has, as each
/// of them is as wide as a letter though only half of it shows something.
pub fn draw_near(a: char, b: char) -> bool {
    let closes = |c| {
        matches!(
            c,
            '\u{3001}'
                | '\u{3002}'
                | '\u{ff0c}'
                | '\u{ff0e}'
                | '\u{ff09}'
                | '\u{ff3d}'
                | '\u{ff5d}'
        ) || matches!(
            c,
            '\u{3009}'
                | '\u{300b}'
                | '\u{300d}'
                | '\u{300f}'
                | '\u{3011}'
                | '\u{3015}'
                | '\u{3017}'
        )
    };
    let opens = |c| {
        matches!(c, '\u{ff08}' | '\u{ff3b}' | '\u{ff5b}')
            || matches!(
                c,
                '\u{3008}'
                    | '\u{300a}'
                    | '\u{300c}'
                    | '\u{300e}'
                    | '\u{3010}'
                    | '\u{3014}'
                    | '\u{3016}'
            )
    };
    let is_empty = |c| matches!(c, '\u{3000}' | '\u{30fb}');
    (closes(a) && (closes(b) || opens(b) || is_empty(b)))
        || (opens(b) && (opens(a) || a == '\u{3000}'))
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
/// How wide a tab is that begins so far from where lines begin.
pub(crate) fn tab(fonts: &dyn Fonts, look: &Look, x: f32) -> f32 {
    let step = look.tab[0] + look.tab[1] * width(fonts, &look.font, " ");
    if step <= 0.0 {
        return 0.0;
    }
    let stop = ((x / step + 0.001).floor() + 1.0) * step;
    // One that nobody would see goes on to the next stop.
    match stop - x < fonts.width(&look.font, " ") / 2.0 {
        true => stop + step - x,
        false => stop - x,
    }
}
/// The width of the hyphen that a line ends with within a word.
pub(crate) fn hyphen(fonts: &dyn Fonts, look: &Look) -> f32 {
    fonts.width(&look.font, look.hyphen())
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

/// A text as it is drawn, with its white space made into plain spaces.
pub(crate) fn shown(part: &str, collapse: bool) -> std::borrow::Cow<'_, str> {
    let is_space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}');
    let mut last = false;
    let plain = part.chars().all(|c| {
        let again = std::mem::replace(&mut last, c == ' ');
        c != '\u{ad}' && (!is_space(c) || (c == ' ' && !(again && collapse)))
    });
    if plain {
        return part.into();
    }
    let mut out = String::with_capacity(part.len());
    let mut last = false;
    for c in part.chars() {
        if c == '\u{ad}' {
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
            '\t' if !collapse => {}
            '\n' | '\r' if !collapse => {}
            _ => out.push(' '),
        }
    }
    out.into()
}
/// How wide a text is, all in one line.
pub fn width(fonts: &dyn Fonts, font: &Font, text: &str) -> f32 {
    // Places where a word may be parted are not seen until it is.
    if !text.is_ascii() && text.contains('\u{ad}') {
        return width(fonts, font, &text.replace('\u{ad}', ""));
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
    look.metrics.get_or_init(|| fonts.metrics(&look.font))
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
    let space = width(fonts, font, " ");
    let mut chars = text.char_indices().peekable();
    let mut last: Option<char> = None;
    let mut first: Option<char> = None;
    while let Some(&(from, c)) = chars.peek().filter(|_| out.len() < most) {
        crate::held::grow(&mut out);
        let is_break = |c: char| matches!(c, '\n' | '\r');
        let piece = |kind, to: usize, width| Piece {
            kind,
            from: from as u32,
            to: to as u32,
            width,
            splits: false,
        };
        if is_break(c) && (keep_breaks || !collapse) {
            chars.next();
            if c == '\r' && matches!(chars.peek(), Some((_, '\n'))) {
                chars.next();
            }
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
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
            let (mut n, mut had_break) = (0.0, false);
            while let Some(&(_, c)) = chars.peek() {
                match c {
                    ' ' | '\u{c}' => n += 1.0,
                    '\t' if collapse => n += 1.0,
                    '\n' | '\r' if keep_breaks => {
                        had_break = true;
                        break;
                    }
                    '\n' | '\r' if collapse => n += 1.0,
                    _ => break,
                }
                chars.next();
            }
            let to = chars.peek().map_or(text.len(), |x| x.0);
            // Between two wide letters the end of a line in the markup is
            // nothing.
            let joins = collapse
                && last.is_some_and(is_wide)
                && chars.peek().is_some_and(|x| is_wide(x.1))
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
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                last = None;
                break;
            }
            if at > from && may_split(style, [first, last], c) {
                break;
            }
            first = last;
            last = Some(c);
            chars.next();
            to = at + c.len_utf8();
        }
        let mut w = width(fonts, font, &text[from..to]);
        if let (Some(a), Some(&(_, b))) = (last, chars.peek()) {
            // Two signs that draw nearer to each other may be in two pieces.
            if draw_near(a, b) {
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
        if matches!(
            chars.peek(),
            None | Some((_, ' ' | '\t' | '\n' | '\r' | '\u{c}'))
        ) {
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
/// The two before are told, the nearer one second.
pub(crate) fn may_split(style: &Style, before: [Option<char>; 2], next: char) -> bool {
    let [first, Some(last)] = before else {
        return false;
    };
    let breaks = style.breaks;
    if last == '\u{ad}' {
        return style.parting.as_ref().is_none_or(|p| p.at_soft);
    }
    if last == '\u{200b}' {
        return true;
    }
    if is_mark(next) {
        return false;
    }
    if breaks == Breaks::All {
        return true;
    }
    let is_opening = |c: char| matches!(c, '(' | '<' | '[' | '{');
    let holds_on = matches!(
        last,
        '\'' | '('
            | '['
            | '{'
            | '\u{a0}'
            | '\u{a1}'
            | '\u{ab}'
            | '\u{bb}'
            | '\u{bf}'
            | '\u{2011}'
            | '\u{2018}'..='\u{201f}' | '\u{2060}' | '\u{feff}'
    );
    let is_held = matches!(
        next,
        '!' | '"' | '\'' | ')' | ',' | '.' | '/' | ':' | ';' | '?' | ']' | '}' | '\u{a0}' | '\u{ab}'
            | '\u{bb}' | '\u{2010}'..='\u{2013}' | '\u{2018}'..='\u{201f}' | '\u{2026}' | '\u{2060}'
            | '\u{feff}'
    );
    if holds_on || is_held || sticks_to_next(last) || sticks_to_last(next) {
        return false;
    }
    if is_wide(last) || is_wide(next) {
        let is_sum =
            matches!(last, '$' | '+' | '\\' | '\u{20ac}') || (is_wide(last) && next == '%');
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
        '\u{2010}' | '\u{2013}' => next.is_ascii_digit() || before_sums,
        '\u{b0}' | '\u{20ac}' => before_sums,
        '!' | '}' | '|' => is_opening(next) || !next.is_ascii(),
        '"' | '#' | '&' | '*' | '=' | '>' | '~' | '%' | ')' | ',' | '.' | ':' | ';' | ']' | '+'
        | '\\' => is_opening(next),
        _ => false,
    }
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
        while !text.is_char_boundary(end) {
            end += 1;
        }
        long *= 2;
        done = end == text.len();
        Some(end)
    })
}
/// How much of a word, in bytes and at least one letter, goes into so much
/// room.
pub(crate) fn cut(fonts: &dyn Fonts, font: &Font, text: &str, room: f32) -> (usize, f32) {
    let first = text.chars().next().map_or(0, char::len_utf8);
    let mut good = (first, width(fonts, font, &text[..first]));
    let mut most = text.len();
    for end in ahead(text) {
        let w = width(fonts, font, &text[..end]);
        if w > room {
            most = end;
            break;
        }
        good = (end, w);
    }
    // Letters are measured by the group, halving where the end is.
    let from = good.0;
    let ends: Vec<usize> = text[from..most]
        .char_indices()
        .skip(1)
        .map(|x| from + x.0)
        .collect();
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
