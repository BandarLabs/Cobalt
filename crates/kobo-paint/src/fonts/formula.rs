//! The faces of formulas, and how large signs are put together from them.
//!
//! These are the faces that formulas in books have here. Brackets and roots
//! come in five heights; what is higher is made of an upper end, a lower end and
//! as many pieces between them as it takes.

use super::bundled::{Bundled, COUNT};
use super::matching::{holds, Span};
use kobo_flow::text::Grown;
use rustybuzz::ttf_parser::{Face, GlyphId};
use std::borrow::Cow;
use std::sync::OnceLock;

const NAMES: [(&str, f32, bool); 10] = [
    ("KaTeX_Main-Regular.ttf", 400.0, false),
    ("KaTeX_Main-Bold.ttf", 700.0, false),
    ("KaTeX_Main-Italic.ttf", 400.0, true),
    ("KaTeX_Math-Italic.ttf", 400.0, true),
    ("KaTeX_Math-BoldItalic.ttf", 700.0, true),
    ("KaTeX_AMS-Regular.ttf", 400.0, false),
    ("KaTeX_Size1-Regular.ttf", 400.0, false),
    ("KaTeX_Size2-Regular.ttf", 400.0, false),
    ("KaTeX_Size3-Regular.ttf", 400.0, false),
    ("KaTeX_Size4-Regular.ttf", 400.0, false),
];
const MAIN: usize = COUNT;
const SLANTED: usize = COUNT + 3;
/// Signs that few formulas have, and capitals with double lines.
pub const MORE: usize = COUNT + 5;
const TALLEST: usize = COUNT + 9;
/// The faces of plain letters.
pub static LETTERS: &[usize] = &[MAIN, MAIN + 1, MAIN + 2];

/// How high lines of formulas are.
pub const HEIGHT: [f32; 3] = [0.75, 0.25, 0.0];

/// A file by its number, which goes on after those of the others.
pub fn file(n: usize) -> &'static Bundled {
    static FILES: OnceLock<Vec<Bundled>> = OnceLock::new();
    let all = FILES.get_or_init(|| {
        let read = |&(name, weight, italic): &(&str, f32, bool)| {
            let bytes = ratex_katex_fonts::ttf_bytes(name).expect("it comes along");
            Bundled {
                bytes: match bytes {
                    Cow::Borrowed(b) => b,
                    // Programs that are made for trials read it from the disk.
                    Cow::Owned(b) => b.leak(),
                },
                weight,
                italic,
            }
        };
        NAMES.iter().map(read).collect()
    });
    &all[n - COUNT]
}

/// Letters that have a place of their own among all letters because of their
/// shape, and the face that has them in the place of the plain ones.
pub static SHAPED: &[(&[Span], usize)] = &[
    (
        &[(0x210e, 0x210e), (0x1d434, 0x1d467), (0x1d6e2, 0x1d71b)],
        SLANTED,
    ),
    (&[(0x1d400, 0x1d433), (0x1d7ce, 0x1d7d7)], MAIN + 1),
    (&[(0x1d468, 0x1d49b), (0x1d71c, 0x1d755)], SLANTED + 1),
    (
        &[
            (0x2102, 0x2102),
            (0x210d, 0x210d),
            (0x2115, 0x2115),
            (0x2119, 0x211a),
            (0x211d, 0x211d),
            (0x2124, 0x2124),
            (0x1d538, 0x1d551),
        ],
        MORE,
    ),
];
/// The plain letter that such a face has in place of a shaped one.
pub fn plain(c: char) -> char {
    let n = u32::from(c);
    let letter = |at: u32| match at {
        0..=25 => char::from(b'A' + at as u8),
        _ => char::from(b'a' + (at as u8 - 26).min(25)),
    };
    // Capitals from alpha on with one sign after the seventeenth, small ones,
    // and other forms of a few of them.
    let greek = |at: u32| {
        const LAST: [char; 7] = [
            '\u{2202}', '\u{3f5}', '\u{3d1}', '\u{3f0}', '\u{3d5}', '\u{3f1}', '\u{3d6}',
        ];
        match at {
            17 => Some('\u{3f4}'),
            0..=24 => char::from_u32(0x391 + at),
            25 => Some('\u{2207}'),
            26..=50 => char::from_u32(0x3b1 + at - 26),
            _ => LAST.get(at as usize - 51).copied(),
        }
    };
    match n {
        0x210e => 'h',
        0x2102 => 'C',
        0x210d => 'H',
        0x2115 => 'N',
        0x2119 => 'P',
        0x211a => 'Q',
        0x211d => 'R',
        0x2124 => 'Z',
        0x1d400..=0x1d433 => letter(n - 0x1d400),
        0x1d434..=0x1d467 => letter(n - 0x1d434),
        0x1d468..=0x1d49b => letter(n - 0x1d468),
        0x1d538..=0x1d551 => letter(n - 0x1d538),
        0x1d6e2..=0x1d71b => greek(n - 0x1d6e2).unwrap_or(c),
        0x1d71c..=0x1d755 => greek(n - 0x1d71c).unwrap_or(c),
        0x1d7ce..=0x1d7d7 => char::from(b'0' + (n - 0x1d7ce) as u8),
        _ => c,
    }
}
/// Whether the face has the plain letter of a shaped one.
pub fn has(letters: &[Span], c: u32) -> bool {
    char::from_u32(c).is_some_and(|c| holds(letters, plain(c).into()))
}

/// Where a piece comes from: one of the files that come along, or the font that
/// the letter itself is from.
#[derive(Clone, Copy, Debug)]
pub enum From {
    File(usize),
    Own,
}
/// A piece of a large sign: the shape, how much larger it is than the letters,
/// and where its line begins, from the first corner.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    pub from: From,
    pub glyph: u16,
    pub scale: f32,
    pub at: [f32; 2],
}
/// The sides of a shape and its width, in units of the em.
#[derive(Clone, Copy)]
pub struct Shape {
    pub glyph: u16,
    pub wide: f32,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl Shape {
    pub fn of(face: &Face, g: GlyphId) -> Option<Shape> {
        let b = face.glyph_bounding_box(g)?;
        let em = f32::from(face.units_per_em()).max(1.0);
        let part = |x: i16| f32::from(x) / em;
        Some(Shape {
            glyph: g.0,
            wide: f32::from(face.glyph_hor_advance(g)?) / em,
            left: part(b.x_min),
            top: part(b.y_max),
            right: part(b.x_max),
            bottom: part(b.y_min),
        })
    }
    pub fn high(&self) -> f32 {
        self.top - self.bottom
    }
}
fn shape(file_number: usize, c: char) -> Option<Shape> {
    let face = Face::parse(file(file_number).bytes, 0).ok()?;
    Shape::of(&face, face.glyph_index(c)?)
}
/// The sign that is drawn in place of another on a line that goes from right to
/// left.
pub fn turned(sign: char) -> char {
    const PAIRS: [(char, char); 22] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('<', '>'),
        ('\u{ab}', '\u{bb}'),
        ('\u{2039}', '\u{203a}'),
        ('\u{2208}', '\u{220b}'),
        ('\u{2264}', '\u{2265}'),
        ('\u{226a}', '\u{226b}'),
        ('\u{227a}', '\u{227b}'),
        ('\u{2282}', '\u{2283}'),
        ('\u{2286}', '\u{2287}'),
        ('\u{228f}', '\u{2290}'),
        ('\u{2291}', '\u{2292}'),
        ('\u{22a2}', '\u{22a3}'),
        ('\u{2308}', '\u{2309}'),
        ('\u{230a}', '\u{230b}'),
        ('\u{2329}', '\u{232a}'),
        ('\u{27e6}', '\u{27e7}'),
        ('\u{27e8}', '\u{27e9}'),
        ('\u{27ea}', '\u{27eb}'),
        ('\u{3008}', '\u{3009}'),
    ];
    let other = PAIRS.iter().find_map(|&(a, b)| match sign {
        s if s == a => Some(b),
        s if s == b => Some(a),
        _ => None,
    });
    other.unwrap_or(sign)
}

/// No sign is made larger than so many times the letters, whatever a page asks.
pub const MOST: f32 = 400.0;

/// A sign at least so high, or so long, in units of the em; see
/// [`kobo_flow::Fonts::grown`].
pub fn grown(sign: char, upright: bool, size: f32) -> Option<(Grown, Vec<Piece>)> {
    let size = size.min(MOST);
    match upright {
        true => high(sign, size),
        false => long(sign, size),
    }
}
fn one(file: usize, s: Shape, scale: f32) -> (Grown, Vec<Piece>) {
    let grown = Grown {
        wide: s.wide * scale,
        high: s.high() * scale,
        up: s.top * scale,
        ..Grown::default()
    };
    let piece = Piece {
        from: From::File(file),
        glyph: s.glyph,
        scale,
        at: [0.0, s.top * scale],
    };
    (grown, vec![piece])
}
/// The numbers of the files that formulas have here.
pub fn files() -> impl Iterator<Item = usize> {
    COUNT..COUNT + NAMES.len()
}
fn high(sign: char, size: f32) -> Option<(Grown, Vec<Piece>)> {
    if sign == '\u{2aff}' && size > 0.0 {
        // A bar with a hollow middle is a box, and that is two brackets.
        let (left, mut all) = high('[', size)?;
        let (right, more) = high(']', size)?;
        let by = left.wide * 0.6;
        all.extend(more.into_iter().map(|p| Piece {
            at: [p.at[0] + by, p.at[1]],
            ..p
        }));
        return Some((
            Grown {
                wide: by + right.wide,
                ..left
            },
            all,
        ));
    }
    let c = match sign {
        '|' | '\u{2758}' => '\u{2223}',
        '\u{2016}' => '\u{2225}',
        '\u{2329}' | '\u{3008}' => '\u{27e8}',
        '\u{232a}' | '\u{3009}' => '\u{27e9}',
        c => c,
    };
    let is_whole = !matches!(
        c,
        '\u{2223}'
            | '\u{2225}'
            | '\u{2191}'
            | '\u{2193}'
            | '\u{2195}'
            | '\u{21d1}'
            | '\u{21d3}'
            | '\u{21d5}'
    );
    if size < 0.0 {
        let (n, s) = [COUNT + 7, MAIN, MORE]
            .into_iter()
            .find_map(|n| Some((n, shape(n, c)?)))?;
        let (mut g, pieces) = one(n, s, 1.0);
        // Only integrals lean, and they are narrower than their shape.
        g.lean = (s.right - s.wide).max(0.0);
        return Some((g, pieces));
    }
    let sizes = [MAIN, COUNT + 6, COUNT + 7, COUNT + 8, TALLEST];
    let sizes = if is_whole { &sizes[..] } else { &sizes[..1] };
    let mut largest = None;
    for &n in sizes {
        let Some(s) = shape(n, c) else { continue };
        if s.high() >= size - 0.01 {
            let (mut g, pieces) = one(n, s, 1.0);
            if matches!(c, '\u{222b}'..='\u{2233}') {
                g.lean = (s.right - s.wide).max(0.0);
            }
            return Some((g, pieces));
        }
        largest = Some((n, s));
    }
    if let Some(p) = parts(c) {
        return stack(&p, size);
    }
    // The largest there is, and nothing for what has one size only.
    let (n, s) = largest.filter(|l| l.0 != MAIN)?;
    Some(one(n, s, 1.0))
}
/// Upper end, middle, lower end and what goes between them.
type Parts = [Option<(usize, char)>; 4];
fn parts(c: char) -> Option<Parts> {
    let tall = |c| Some((TALLEST, c));
    let small = |c| Some((COUNT + 6, c));
    Some(match c {
        '(' => [tall('\u{239b}'), None, tall('\u{239d}'), tall('\u{239c}')],
        ')' => [tall('\u{239e}'), None, tall('\u{23a0}'), tall('\u{239f}')],
        '[' => [tall('\u{23a1}'), None, tall('\u{23a3}'), tall('\u{23a2}')],
        ']' => [tall('\u{23a4}'), None, tall('\u{23a6}'), tall('\u{23a5}')],
        '\u{2308}' => [tall('\u{23a1}'), None, None, tall('\u{23a2}')],
        '\u{2309}' => [tall('\u{23a4}'), None, None, tall('\u{23a5}')],
        '\u{230a}' => [None, None, tall('\u{23a3}'), tall('\u{23a2}')],
        '\u{230b}' => [None, None, tall('\u{23a6}'), tall('\u{23a5}')],
        '{' => [
            tall('\u{23a7}'),
            tall('\u{23a8}'),
            tall('\u{23a9}'),
            tall('\u{23aa}'),
        ],
        '}' => [
            tall('\u{23ab}'),
            tall('\u{23ac}'),
            tall('\u{23ad}'),
            tall('\u{23aa}'),
        ],
        '\u{221a}' => [tall('\u{e001}'), None, tall('\u{23b7}'), tall('\u{e000}')],
        '\u{2223}' | '\u{2225}' => [None, None, None, small(c)],
        '\u{2191}' => [small('\u{2191}'), None, None, small('\u{23d0}')],
        '\u{2193}' => [None, None, small('\u{2193}'), small('\u{23d0}')],
        '\u{2195}' => [
            small('\u{2191}'),
            None,
            small('\u{2193}'),
            small('\u{23d0}'),
        ],
        '\u{21d1}' => [small('\u{21d1}'), None, None, small('\u{2016}')],
        '\u{21d3}' => [None, None, small('\u{21d3}'), small('\u{2016}')],
        '\u{21d5}' => [
            small('\u{21d1}'),
            None,
            small('\u{21d3}'),
            small('\u{2016}'),
        ],
        _ => return None,
    })
}
/// Pieces that go over each other so far leave no gap between them.
const OVER: f32 = 0.02;
fn stack(parts: &Parts, size: f32) -> Option<(Grown, Vec<Piece>)> {
    let read = |p: &Option<(usize, char)>| p.and_then(|(n, c)| Some((n, shape(n, c)?)));
    let [top, middle, bottom, between] = [0, 1, 2, 3].map(|i| read(&parts[i]));
    let between = between?;
    let high = |p: &Option<(usize, Shape)>| p.map_or(0.0, |p| p.1.high());
    let least = high(&top) + high(&bottom) + high(&middle);
    let size = size.max(least - OVER);
    let mut out = Vec::new();
    let mut put = |(file, s): (usize, Shape), y: f32| {
        out.push(Piece {
            from: From::File(file),
            glyph: s.glyph,
            scale: 1.0,
            at: [0.0, y + s.top],
        });
    };
    let fill = |put: &mut dyn FnMut((usize, Shape), f32), from: f32, to: f32| {
        let step = between.1.high() - OVER;
        let mut y = from - OVER;
        while y + between.1.high() < to {
            put(between, y);
            y += step;
        }
        put(between, (to + OVER - between.1.high()).max(0.0));
    };
    let (a, b) = (high(&top), size - high(&bottom));
    match middle {
        Some(m) => {
            let at = (size - m.1.high()) / 2.0;
            fill(&mut put, a, at);
            fill(&mut put, at + m.1.high(), b);
            put(m, at);
        }
        None => fill(&mut put, a, b),
    }
    if let Some(t) = top {
        put(t, 0.0);
    }
    if let Some(l) = bottom {
        put(l, b);
    }
    let grown = Grown {
        wide: between.1.wide,
        high: size,
        ..Grown::default()
    };
    Some((grown, out))
}
fn long(sign: char, size: f32) -> Option<(Grown, Vec<Piece>)> {
    let wide = match sign {
        // Those of a keyboard stay as they are everywhere, and pages that want
        // them wider see to that themselves.
        '\u{2c6}' | '\u{302}' => Some('\u{2c6}'),
        '\u{2dc}' | '\u{303}' => Some('\u{2dc}'),
        _ => None,
    };
    if let Some(c) = wide {
        let sizes = [COUNT + 6, COUNT + 7, COUNT + 8, TALLEST];
        let all = sizes.into_iter().filter_map(|n| Some((n, shape(n, c)?)));
        let mut best = None;
        for (n, s) in all {
            if best.is_none() || s.wide <= size + 0.1 {
                best = Some((n, s));
            }
        }
        return best.map(|(n, s)| one(n, s, 1.0));
    }
    // The arrow over a letter is one of its own, which has no width.
    if sign == '\u{2192}' && size < 0.8 {
        let s = shape(MAIN, '\u{20d7}')?;
        let (mut g, mut pieces) = one(MAIN, s, 1.0);
        g.wide = s.right - s.left;
        pieces[0].at[0] = -s.left;
        return Some((g, pieces));
    }
    // The ends, and what goes between them.
    let (left, right, between, middle) = match sign {
        '\u{af}' | '_' | '\u{203e}' | '\u{2c9}' | '\u{2cd}' | '\u{304}' | '\u{305}' | '\u{332}'
        | '-' | '\u{2212}' | '\u{2500}' => (None, None, '\u{2212}', None),
        '\u{2192}' | '\u{27f6}' | '\u{20d7}' => (None, Some('\u{2192}'), '\u{2212}', None),
        '\u{2190}' | '\u{27f5}' => (Some('\u{2190}'), None, '\u{2212}', None),
        '\u{2194}' | '\u{27f7}' => (Some('\u{2190}'), Some('\u{2192}'), '\u{2212}', None),
        '\u{21d2}' | '\u{27f9}' => (None, Some('\u{21d2}'), '=', None),
        '\u{21d0}' | '\u{27f8}' => (Some('\u{21d0}'), None, '=', None),
        '\u{21d4}' | '\u{27fa}' => (Some('\u{21d0}'), Some('\u{21d2}'), '=', None),
        '\u{23de}' => (
            Some('\u{e150}'),
            Some('\u{e151}'),
            '\u{e154}',
            Some(['\u{e153}', '\u{e152}']),
        ),
        '\u{23df}' => (
            Some('\u{e152}'),
            Some('\u{e153}'),
            '\u{e154}',
            Some(['\u{e151}', '\u{e150}']),
        ),
        _ => return None,
    };
    let n = if middle.is_some() { TALLEST } else { MAIN };
    let left = left.and_then(|c| shape(n, c));
    let right = right.and_then(|c| shape(n, c));
    let between = shape(n, between)?;
    let middle = middle.and_then(|m| Some([shape(n, m[0])?, shape(n, m[1])?]));
    let ink = |s: &Shape| s.right - s.left;
    let all = || {
        [left, right]
            .into_iter()
            .flatten()
            .chain(middle.into_iter().flatten())
    };
    let least: f32 = all().map(|s| ink(&s)).sum();
    let size = size.max(least).max(0.3);
    // Lines that are no arrows are as high as they are thick.
    let top = all().map(|s| s.top).fold(between.top, f32::max);
    let bottom = all().map(|s| s.bottom).fold(between.bottom, f32::min);
    let mut out = Vec::new();
    let mut put = |s: Shape, x: f32, scale: f32| {
        out.push(Piece {
            from: From::File(n),
            glyph: s.glyph,
            scale,
            at: [x - s.left * scale, top],
        });
    };
    let fill = |put: &mut dyn FnMut(Shape, f32, f32), from: f32, to: f32| {
        let mut x = from;
        while x + ink(&between) < to {
            put(between, x, 1.0);
            x += ink(&between) - OVER;
        }
        put(between, (to - ink(&between)).max(0.0), 1.0);
    };
    let from = left.map_or(0.0, |s| ink(&s) * 0.8);
    let to = size - right.map_or(0.0, |s| ink(&s) * 0.8);
    match middle {
        Some([a, b]) => {
            let half = size / 2.0;
            fill(&mut put, from, half - ink(&a) * 0.9);
            fill(&mut put, half + ink(&b) * 0.9, to);
            put(a, half - ink(&a) + 0.01, 1.0);
            put(b, half - 0.01, 1.0);
        }
        None => fill(&mut put, from, to),
    }
    if let Some(s) = left {
        put(s, 0.0, 1.0);
    }
    if let Some(s) = right {
        put(s, size - ink(&s), 1.0);
    }
    let grown = Grown {
        wide: size,
        high: top - bottom,
        up: top,
        ..Grown::default()
    };
    Some((grown, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_and_roots_are_as_high_as_they_are_asked_to_be_whatever_that_is() {
        for c in "()[]{}|\u{2225}\u{2308}\u{230b}\u{221a}\u{2191}\u{21d5}".chars() {
            let mut last = 0.0;
            for size in [0.5, 1.1, 1.7, 2.3, 2.9, 3.5, 7.0, 40.0] {
                let (g, pieces) = grown(c, true, size).expect("there is one");
                assert!(g.high >= size - 0.02 && g.high >= last, "{c} {size}: {g:?}");
                assert!(
                    g.high < size + 1.6 && !pieces.is_empty(),
                    "{c} {size}: {g:?}"
                );
                last = g.high;
            }
        }
        // One that leans cannot be made of pieces, so there is a largest one.
        let (g, _) = grown('\u{27e8}', true, 9.0).expect("there is one");
        assert!(g.high > 2.9);
        // Nobody can ask for one that takes all the memory.
        let (g, pieces) = grown('(', true, f32::INFINITY).expect("there is one");
        assert!(g.high <= MOST + 1.0 && pieces.len() < 1000);
    }
    #[test]
    fn brackets_look_the_other_way_on_lines_that_go_from_right_to_left() {
        assert_eq!([turned('('), turned('\u{27e9}')], [')', '\u{27e8}']);
        assert_eq!([turned('+'), turned('\u{221a}')], ['+', '\u{221a}']);
    }
    #[test]
    fn arrows_lines_and_braces_are_as_long_as_what_they_stand_over() {
        for c in "\u{2192}\u{2190}\u{2194}\u{21d2}\u{203e}\u{23de}\u{23df}".chars() {
            for size in [2.0, 5.0, 30.0] {
                let (g, _) = grown(c, false, size).expect("there is one");
                assert!((g.wide - size).abs() < 0.01, "{c} {size}: {g:?}");
            }
        }
        assert!(grown('x', false, 3.0).is_none() && grown('x', true, 3.0).is_none());
    }
    #[test]
    fn letters_of_formulas_are_in_the_places_of_the_plain_ones() {
        assert_eq!(plain('\u{1d44e}'), 'a');
        assert_eq!(plain('\u{210e}'), 'h');
        assert_eq!(plain('\u{1d6fc}'), '\u{3b1}');
        assert_eq!(plain('\u{211d}'), 'R');
        assert_eq!(plain('\u{1d7d0}'), '2');
        assert_eq!(plain('+'), '+');
    }
}
