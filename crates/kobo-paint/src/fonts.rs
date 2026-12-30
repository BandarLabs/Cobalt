//! Faces: which one a style asks for, how wide text is in it, and which of
//! its letters stand where.
//!
//! A [`FontBook`] holds the faces that come with Browse and those the page
//! brought along. For each style it finds the faces its letters come from,
//! and shapes text word by word. A word is kept once it is shaped, for the
//! layout asks for the same ones over and over and they are painted later.
//! Everything kept is in units of the em, so a word is shaped once for all
//! sizes.

pub mod bundled;
mod colors;
mod formula;
mod ink;
mod letters;
pub mod matching;
pub mod pictures;
mod said;
mod shape;
mod signs;
pub mod web;
pub use kobo_faces::{brotli, woff};

use crate::scene::{Color, Glyph, Run};
use kobo_flow::style::{Apart, Font, FontDetails, Letters, Pictured};
use kobo_flow::sums::Shares;
use kobo_flow::text::Grown;
use kobo_flow::{Fonts, Metrics};
use matching::{holds, Request, Slope, Span, BOLD};
use rustybuzz::ttf_parser::{self, GlyphId, Tag};
use shape::{Shaper, Word};
use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering::Equal;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;
use tiny_skia::{Path, PathBuilder, Transform};
use web::{Found, Load, Rule, Status};

/// The number of a face in the book it came from. A file whose letters can be
/// drawn at any weight gives one face for each weight that is used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FaceId(pub u16);

/// The bytes of a font file.
#[derive(Clone)]
enum Bytes {
    Fixed(&'static [u8]),
    Web(Rc<[u8]>),
}
impl Bytes {
    fn get(&self) -> &[u8] {
        match self {
            Bytes::Fixed(b) => b,
            Bytes::Web(b) => b,
        }
    }
}

/// A font file and what is asked of it often.
struct File {
    bytes: Bytes,
    /// The letters it has. For most of them no file is asked at all.
    letters: Box<[Span]>,
    axes: Box<[Axis]>,
    height: Height,
    /// Its pictures are in color in a way that is not drawn here.
    is_colored: bool,
    /// Its letters are made of shapes that have colors of their own.
    has_layers: bool,
    /// Nothing of it was looked at yet, as it is packed: the number it has
    /// among those that come along.
    asleep: Option<usize>,
}
struct Axis {
    tag: [u8; 4],
    least: f32,
    usual: f32,
    most: f32,
}
/// Lengths of a face in units of the em.
#[derive(Clone, Copy, Debug, Default)]
struct Height {
    ascent: f32,
    descent: f32,
    gap: f32,
    x_height: f32,
    capital: f32,
    /// Lines are higher than that by a part, which goes above the text.
    is_raised: bool,
    extra: Extra,
}
/// What a file says that only a canvas asks for, in units of the em.
#[derive(Clone, Copy, Debug, Default)]
struct Extra {
    /// How far a square as large as the font goes up from the line and down.
    square: Option<[f32; 2]>,
    /// The file wants its lines to be as high as that square was before it was
    /// made as large as the font.
    typographic: Option<[f32; 2]>,
    /// Where letters hang from and where those of East Asia stand.
    hanging: Option<f32>,
    ideographic: Option<f32>,
}
impl Extra {
    fn read(face: &ttf_parser::Face, em: f32) -> Extra {
        let os2 = face.tables().os2;
        let typographic = os2.map(|t| {
            let down = -f32::from(t.typographic_descender());
            [f32::from(t.typographic_ascender()) / em, down / em]
        });
        let typographic = typographic.filter(|t| t[0] + t[1] > 0.0);
        // The bit has meant this since before there was a version that said so.
        let table = face.raw_face().table(Tag::from_bytes(b"OS/2"));
        let is_wanted = table.and_then(|t| t.get(63)).is_some_and(|b| b & 0x80 != 0);
        let [hanging, ideographic] = baselines(face)
            .unwrap_or_default()
            .map(|x| x.map(|x| f32::from(x) / em));
        Extra {
            square: typographic.map(|[up, down]| [up / (up + down), down / (up + down)]),
            typographic: typographic.filter(|_| is_wanted),
            hanging,
            ideographic,
        }
    }
}
/// The lines for hanging letters and for those of East Asia, of the first
/// script that a file tells them for.
fn baselines(face: &ttf_parser::Face) -> Option<[Option<i16>; 2]> {
    let table = face.raw_face().table(Tag::from_bytes(b"BASE"))?;
    let at = |i: usize| {
        let b = table.get(i..i.checked_add(2)?)?;
        Some(usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let across = at(4).filter(|&x| x > 0)?;
    let names = across + at(across)?;
    let scripts = across + at(across + 2)?;
    let script = scripts + at(scripts + 6)?;
    let values = script + at(script)?;
    let find = |name: &[u8]| {
        let place = |i: &usize| {
            let from = names + 2 + i * 4;
            table.get(from..from + 4) == Some(name)
        };
        let i = (0..at(names)?.min(100)).find(place)?;
        let value = values + at(values + 4 + i * 2)?;
        Some(at(value + 2)? as u16 as i16)
    };
    Some([find(b"hang"), find(b"ideo")])
}
/// The lines around letters in some font, in pixels from the line that they
/// stand on. Those above it count up and those below it down, but for the two
/// that a script may have its letters at, which both count up.
#[derive(Clone, Copy, Debug)]
pub struct Lines {
    pub ascent: f32,
    pub descent: f32,
    /// A square as large as the font.
    pub square: [f32; 2],
    pub hanging: f32,
    pub ideographic: f32,
}

impl Height {
    fn scaled(self, by: f32) -> Height {
        Height {
            ascent: self.ascent * by,
            descent: self.descent * by,
            gap: self.gap * by,
            x_height: self.x_height * by,
            capital: self.capital * by,
            extra: Extra {
                typographic: self.extra.typographic.map(|t| t.map(|x| x * by)),
                hanging: self.extra.hanging.map(|x| x * by),
                ideographic: self.extra.ideographic.map(|x| x * by),
                ..self.extra
            },
            ..self
        }
    }
}

/// A file at one setting of its axes.
struct Face {
    file: usize,
    axes: Vec<([u8; 4], f32)>,
}

/// A face that a style may take letters from.
struct Candidate {
    face: FaceId,
    file: usize,
    /// It is taken only for these letters, all that it has when there are
    /// none.
    only: Option<Rc<[Span]>>,
    /// The page does not name it. It has its letters because no other has.
    stands_in: bool,
    fake_bold: bool,
    fake_italic: bool,
    scale: f32,
    /// Room behind each letter, in units of the em.
    apart: f32,
    /// How wide each letter is made, where that is not up to the file.
    room: Option<letters::Room>,
    /// With what its rule says in place of the file, at the size of the text.
    height: Height,
    /// It has shaped letters in the places of the plain ones.
    shaped: bool,
    /// It is not here yet. The letters it is for show in another one, or not
    /// at all.
    waits: Option<Rc<str>>,
    hides: bool,
}

impl Candidate {
    /// Whether the page wants this letter from it.
    fn is_for(&self, letter: u32) -> bool {
        self.only.as_deref().is_none_or(|o| holds(o, letter))
    }
    /// Whether it says how high lines are, once those before it do not.
    fn is_first(&self) -> bool {
        self.waits.is_none() && self.is_for(0x20)
    }
}

/// Everything about a style that does not depend on the text.
struct Style {
    /// One that has faces of its own, or nothing.
    language: Box<str>,
    candidates: Vec<Candidate>,
    /// The one that has all letters of plain English, when none that comes
    /// before it could have any.
    plain: Option<usize>,
    /// The one with the pictures.
    pictures: usize,
    /// The first that is asked only after the signs that are drawn here.
    after_signs: usize,
    height: Height,
    features: Vec<rustybuzz::Feature>,
    /// The language whose forms of the letters are wanted.
    forms: Option<rustybuzz::Language>,
    /// Small letters, and capitals, are shown as small capitals.
    small: [bool; 2],
    /// How large those are, compared to the others.
    small_by: f32,
    /// How wide a space is, and whether that depends on what is beside it.
    space: f32,
    space_kerns: bool,
    /// Signs may come from the family of the interface.
    interface: bool,
    /// Signs that fill only half of their room keep the other half.
    keeps_halves: bool,
    /// What stands apart from letters of Chinese and Japanese.
    apart: Apart,
    /// Which signs are pictures.
    pictured: Pictured,
    /// What its first face says of formulas, once somebody has asked: nothing
    /// if formulas in books have it.
    formula: OnceCell<Option<Box<Shares>>>,
}
impl Style {
    fn waits_for(&self, url: &str) -> bool {
        self.candidates
            .iter()
            .any(|c| c.waits.as_deref() == Some(url))
    }
}

/// What tells two styles apart here.
#[derive(Clone, PartialEq)]
struct Asked {
    family: Rc<str>,
    weight: f32,
    italic: bool,
    stretch: f32,
    spaced: bool,
    details: Option<Rc<FontDetails>>,
    size: f32,
    /// It is drawn differently at each size.
    by_size: bool,
}

/// So many words are new before those that nobody has asked for since the last
/// time there were so many are let go. A long page has a few thousand
/// different ones, and a book open in a page more than that.
const WORDS: usize = if cfg!(feature = "large") {
    20_000
} else {
    3000
};

type Words = HashMap<Box<str>, Rc<Word>, BuildHasherDefault<WordHasher>>;

/// Takes four letters at a time. Every word of a page is looked up here each
/// time a line is made, and the usual hash turns numbers of 64 bits, which a
/// reader of 32 bits has to do in many steps. A page that chooses its words so
/// that they meet gains little: there are never more than [`WORDS`].
#[derive(Default)]
struct WordHasher(u32);
impl WordHasher {
    fn add(&mut self, n: u32) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9E37_79B9);
    }
}
impl Hasher for WordHasher {
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(4) {
            let mut four = [0; 4];
            four[..part.len()].copy_from_slice(part);
            self.add(u32::from_le_bytes(four));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.add(u32::from(n));
    }
    fn finish(&self) -> u64 {
        // The map takes its place from the low bits and a mark from the
        // highest seven of 64.
        let n = self.0 ^ (self.0 >> 15);
        (u64::from(n) << 32) | u64::from(n)
    }
}

#[derive(Default)]
struct Shelf {
    files: Vec<File>,
    /// Which file each of those that come along is, once it was needed.
    bundled: HashMap<usize, usize>,
    faces: Vec<Face>,
    asked: Vec<(Asked, usize)>,
    styles: Vec<Rc<Style>>,
    words: Vec<Words>,
    /// Those from before the last time there were too many.
    old_words: Vec<Words>,
    kept: usize,
    /// Words of styles that are made anew since a face has come.
    before: Vec<(Asked, Words)>,
    shaper: Shaper,
    rules: Vec<Rule>,
    loads: HashMap<Rc<str>, Load>,
    wanted: Vec<Rc<str>>,
    /// Files that scripts gave, and which each became.
    given: Vec<(Rc<[u8]>, Option<usize>)>,
    /// Bytes of all files that came with the page.
    taken: usize,
    /// Some face of the style that is being made is drawn differently at each
    /// size.
    sized: bool,
    /// Text is measured that is on no page, so no file is asked for.
    trying: bool,
    /// See [`FontBook::set_density`]. Nobody has said it while it is 0.
    density: f32,
    lent: pictures::Lent,
}
impl Shelf {
    /// How far the parts of a formula stand from each other in a font.
    fn shares(&mut self, font: &Font) -> Option<Shares> {
        let n = self.style(font);
        let style = self.styles[n].clone();
        let shares = style.formula.get_or_init(|| {
            let first = style.candidates.iter().find(|c| c.is_first())?;
            if self.is_of_formulas(first.file) {
                return None;
            }
            let x = style.height.x_height;
            self.parsed(first, |face| Box::new(said::shares(face, x)))
        });
        shares.as_deref().copied()
    }
    fn is_of_formulas(&self, file: usize) -> bool {
        formula::files().any(|n| self.bundled.get(&n) == Some(&file))
    }
    fn parsed<T>(&self, c: &Candidate, f: impl FnOnce(&ttf_parser::Face) -> T) -> Option<T> {
        let bytes = self.files.get(c.file)?.bytes.get();
        let mut face = ttf_parser::Face::parse(bytes, 0).ok()?;
        for (tag, v) in &self.faces.get(usize::from(c.face.0))?.axes {
            face.set_variation(Tag::from_bytes(tag), *v);
        }
        Some(f(&face))
    }
    /// A sign that has grown, in units of the em, and the face that the letter
    /// is from. A font that knows how its signs grow is asked first.
    fn grown(
        &mut self,
        font: &Font,
        sign: char,
        (upright, back): (bool, bool),
        size: f32,
    ) -> Option<(Grown, Vec<formula::Piece>, FaceId)> {
        let n = self.style(font);
        let style = self.styles[n].clone();
        let has = |c: &&Candidate| {
            let letter = sign.into();
            c.waits.is_none() && c.is_for(letter) && holds(&self.files[c.file].letters, letter)
        };
        let own = style.candidates.iter().find(has);
        if let Some(c) = own.filter(|c| !self.is_of_formulas(c.file)) {
            let grown = |face: &ttf_parser::Face| {
                said::has_signs(face).then(|| {
                    let turned = back.then(|| said::turned(face, sign)).flatten();
                    let own = turned.or_else(|| face.glyph_index(sign))?;
                    said::grown(face, own, upright, size)
                })
            };
            if let Some(grown) = self.parsed(c, grown).flatten() {
                return grown.map(|(g, all)| (g, all, c.face));
            }
        }
        let sign = if back { formula::turned(sign) } else { sign };
        let (g, all) = formula::grown(sign, upright, size)?;
        Some((g, all, FaceId::default()))
    }
}
/// Whether small letters, and capitals, are shown as small capitals.
fn small_capitals(details: &FontDetails) -> [bool; 2] {
    let has = |tags: &[&[u8; 4]]| {
        let mut all = details.features.iter();
        all.any(|f| f.1 != 0 && tags.contains(&&f.0))
    };
    [has(&[b"smcp", b"pcap"]), has(&[b"c2sc", b"c2pc", b"unic"])]
}

/// All faces a page can use: those that come with Browse and those the page
/// brought along.
pub struct FontBook {
    /// Pixels of the panel to one of CSS. The heights of lines are whole
    /// pixels of the panel.
    density: Cell<f32>,
    shelf: RefCell<Shelf>,
    colored: RefCell<colors::Kept>,
}
impl std::fmt::Debug for FontBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontBook").finish_non_exhaustive()
    }
}
impl Default for FontBook {
    fn default() -> Self {
        FontBook {
            density: Cell::new(2.0),
            colored: RefCell::default(),
            shelf: RefCell::default(),
        }
    }
}

impl FontBook {
    pub fn new() -> Self {
        Self::default()
    }
    /// How many pixels of the panel there are to one of CSS. It is 2 when
    /// nobody says.
    pub fn set_density(&self, density: f32) {
        self.density.set(density);
        self.shelf.borrow_mut().density = density;
    }

    pub fn density(&self) -> f32 {
        self.density.get()
    }
    fn heights(&self, size: f32, h: Height) -> Metrics {
        let d = self.density.get();
        let whole = |v: f32| (v * size * d).round() / d;
        let (mut ascent, descent) = (whole(h.ascent), whole(h.descent));
        if h.is_raised {
            ascent += ((ascent + descent) * d * 0.15).round() / d;
        }
        Metrics {
            ascent,
            descent,
            line: ascent + descent + whole(h.gap),
            x_height: h.x_height * size,
        }
    }

    /// The lines that text on a canvas can be put on.
    pub fn lines(&self, font: &Font) -> Lines {
        let height = {
            let mut shelf = self.shelf.borrow_mut();
            let n = shelf.style(font);
            shelf.styles[n].height
        };
        let m = self.heights(font.size, height);
        let extra = height.extra;
        let typographic = extra.typographic.map(|t| t.map(|x| x * font.size));
        let [ascent, descent] = typographic.unwrap_or([m.ascent, m.descent]);
        let all = (m.ascent + m.descent).max(1e-3);
        let square = extra.square;
        Lines {
            ascent,
            descent,
            square: square
                .unwrap_or([m.ascent / all, m.descent / all])
                .map(|x| x * font.size),
            hanging: extra.hanging.map_or(m.ascent * 0.8, |x| x * font.size),
            ideographic: extra.ideographic.map_or(-m.descent, |x| x * font.size),
        }
    }

    /// The fonts the page brings along, in the order of its rules. True when
    /// text may measure something else now.
    pub fn set_rules(&self, rules: Vec<Rule>) -> bool {
        let mut shelf = self.shelf.borrow_mut();
        if shelf.rules == rules {
            return false;
        }
        shelf.rules = rules;
        shelf.asked.clear();
        let shelf = &mut *shelf;
        let all = shelf.words.iter_mut().chain(&mut shelf.old_words);
        all.for_each(|w| *w = Words::default());
        shelf.kept = 0;
        true
    }
    /// Whether the page brings any along.
    pub fn has_rules(&self) -> bool {
        !self.shelf.borrow().rules.is_empty()
    }
    /// The addresses of files that text needs, or that were asked for. Each
    /// is told once.
    pub fn take_wanted(&self) -> Vec<Rc<str>> {
        self.shelf.borrow_mut().take_wanted()
    }
    /// A file has come, or there is none. True when text may measure
    /// something else now.
    pub fn arrived(&self, url: &str, bytes: Option<&[u8]>) -> bool {
        self.shelf.borrow_mut().arrived(url, bytes)
    }
    pub fn status(&self, rule: &Rule) -> Status {
        self.shelf.borrow_mut().status(rule)
    }
    /// Asks for the file of a rule, though no text needs it yet.
    pub fn load(&self, rule: &Rule) {
        let mut shelf = self.shelf.borrow_mut();
        if let Found::Waits(url) = shelf.find(rule) {
            shelf.want(&url);
        }
    }
    /// The numbers of the rules that a text in this style takes letters from.
    pub fn rules_for(&self, font: &Font, text: &str) -> Vec<usize> {
        let shelf = self.shelf.borrow();
        let mut out = Vec::new();
        let own = matching::families(&font.family).filter(|f| !f.1);
        for (name, _) in own {
            for n in shelf.nearest(&name, &Request::of(font)) {
                let letters = &shelf.rules[n].letters;
                let is_for = |c: char| letters.is_empty() || holds(letters, c.into());
                if text.chars().any(is_for) {
                    out.push(n);
                }
            }
        }
        out
    }

    /// The letters of a piece of text on one line, with the line they stand
    /// on beginning at `at`. The room between letters and words that the
    /// style asks for is in it.
    ///
    /// Words that are written from right to left stand in that order. Which
    /// way the whole line goes, its first letter with a direction tells; see
    /// [`FontBook::runs_along`] for when it is known.
    pub fn runs(&self, font: &Font, text: &str, at: [f32; 2], color: Color) -> Vec<Run> {
        self.runs_along(font, text, at, color, None)
    }
    /// The same for a paragraph that goes to the left, or does not.
    pub fn runs_along(
        &self,
        font: &Font,
        text: &str,
        at: [f32; 2],
        color: Color,
        leftward: Option<bool>,
    ) -> Vec<Run> {
        let mut shelf = self.shelf.borrow_mut();
        let n = shelf.style(font);
        let style = shelf.styles[n].clone();
        let more = shelf.lent.more(font.size);
        let mut out: Vec<((usize, f32), Vec<Glyph>, f32)> = Vec::new();
        let mut x = 0.0;
        for piece in shelf.in_order(n, text, leftward) {
            match piece {
                shape::Piece::Space(width) => x += width * font.size + font.letter + font.word,
                shape::Piece::Word(word) => {
                    for part in &word.parts {
                        // One run for the whole line while the face stays.
                        let from = if part.boxes { BOXES } else { part.candidate };
                        let from = (from, part.shrink);
                        if out.last().is_none_or(|l| l.0 != from) {
                            out.push((from, Vec::new(), x));
                        }
                        let (_, glyphs, from) = out.last_mut().expect("just put there");
                        for g in &part.glyphs {
                            if !g.blank && !part.hidden {
                                glyphs.push(Glyph {
                                    id: g.id,
                                    at: [x - *from + g.at[0] * font.size, g.at[1] * font.size],
                                });
                            }
                            x += g.ends as f32 * font.letter;
                            if g.is_lent {
                                x += more;
                            }
                        }
                    }
                    x += word.width * font.size;
                }
            }
        }
        out.into_iter()
            .filter(|(_, glyphs, _)| !glyphs.is_empty())
            .map(|((n, shrink), glyphs, from)| {
                let c = style.candidates.get(n);
                Run {
                    face: c.map_or(FaceId(u16::MAX), |c| c.face),
                    size: font.size * c.map_or(1.0, |c| c.scale) * shrink,
                    at: [at[0] + from, at[1]],
                    glyphs: glyphs.into(),
                    color,
                    fake_bold: c.is_some_and(|c| c.fake_bold),
                    fake_italic: c.is_some_and(|c| c.fake_italic),
                    blur: 0.0,
                    stroke: 0.0,
                    edged: false,
                }
            })
            .collect()
    }

    /// The shapes of a sign that is larger than the letters, from its first
    /// corner; see [`Fonts::grown`]. The way it goes is whether it stands
    /// upright, and whether its line goes from right to left.
    pub fn grown_runs(
        &self,
        font: &Font,
        (sign, way, size): (char, (bool, bool), f32),
        at: [f32; 2],
        color: Color,
    ) -> Vec<Run> {
        let mut shelf = self.shelf.borrow_mut();
        let Some((_, pieces, own)) = shelf.grown(font, sign, way, size / font.size) else {
            return Vec::new();
        };
        let one = |p: formula::Piece| {
            let face = match p.from {
                formula::From::Own => own,
                formula::From::File(n) => {
                    let file = shelf.bundled(n);
                    shelf.face(file, Vec::new())
                }
            };
            Run {
                face,
                size: font.size * p.scale,
                at: [at[0] + p.at[0] * font.size, at[1] + p.at[1] * font.size],
                glyphs: [Glyph {
                    id: p.glyph,
                    at: [0.0; 2],
                }]
                .into(),
                color,
                fake_bold: false,
                fake_italic: false,
                blur: 0.0,
                stroke: 0.0,
                edged: false,
            }
        };
        pieces.into_iter().map(one).collect()
    }

    /// The box around what is to be seen of a text that starts at 0 on a line
    /// at 0: left, top, right and bottom.
    pub fn ink(&self, font: &Font, text: &str) -> [f32; 4] {
        self.ink_of(&self.runs(font, text, [0.0, 0.0], Color::default()))
    }
    /// The same of letters that were put in their places before.
    pub fn ink_of(&self, runs: &[Run]) -> [f32; 4] {
        let mut all: Option<[f32; 4]> = None;
        for run in runs {
            for g in run.glyphs.iter() {
                let Some(path) = self.outline(run.face, g.id) else {
                    continue;
                };
                let b = path.compute_tight_bounds().unwrap_or(path.bounds());
                let (x, y) = (run.at[0] + g.at[0], run.at[1] + g.at[1]);
                let (l, t) = (x + b.left() * run.size, y + b.top() * run.size);
                let (r, d) = (x + b.right() * run.size, y + b.bottom() * run.size);
                all = Some(all.map_or([l, t, r, d], |a| {
                    [a[0].min(l), a[1].min(t), a[2].max(r), a[3].max(d)]
                }));
            }
        }
        all.unwrap_or_default()
    }

    /// The shape of a letter in units of the em, standing on the line at 0
    /// with y pointing down. `None` for one that leaves no ink.
    pub fn outline(&self, face: FaceId, glyph: u16) -> Option<Path> {
        if face == FaceId(u16::MAX) {
            if glyph >= signs::FIRST {
                return signs::outline(glyph);
            }
            return box_shape(f32::from(glyph) / 1000.0);
        }
        let shelf = self.shelf.borrow();
        let glyph = shelf.lent(face, glyph).map_or(glyph, |[_, own]| own);
        let face = shelf.faces.get(usize::from(face.0))?;
        let mut parsed = ttf_parser::Face::parse(shelf.files[face.file].bytes.get(), 0).ok()?;
        for (tag, v) in &face.axes {
            parsed.set_variation(Tag::from_bytes(tag), *v);
        }
        let mut pen = Pen(PathBuilder::new());
        parsed.outline_glyph(GlyphId(glyph), &mut pen);
        let em = 1.0 / f32::from(parsed.units_per_em());
        pen.0.finish()?.transform(Transform::from_scale(em, -em))
    }
}

/// In place of the number of a face, for boxes that stand for letters.
const BOXES: usize = usize::MAX;
/// A frame of some width, room at both sides of it included.
fn box_shape(width: f32) -> Option<Path> {
    const LINE: f32 = 0.04;
    let (left, right) = (0.07, (width - 0.07).max(0.15));
    let mut pen = PathBuilder::new();
    let mut frame = |by: f32, is_inner: bool| {
        let (l, r, t, b) = (left + by, right - by, -0.7 + by, -by);
        pen.move_to(l, t);
        // The hole goes around the other way.
        let far = if is_inner {
            [(l, b), (r, b), (r, t)]
        } else {
            [(r, t), (r, b), (l, b)]
        };
        for (x, y) in far {
            pen.line_to(x, y);
        }
        pen.close();
    };
    frame(0.0, false);
    frame(LINE, true);
    pen.finish()
}

impl Fonts for FontBook {
    fn metrics(&self, font: &Font) -> Metrics {
        let mut shelf = self.shelf.borrow_mut();
        let n = shelf.style(font);
        let height = shelf.styles[n].height;
        self.heights(font.size, height)
    }
    fn letters(&self, font: &Font) -> Option<[f32; 3]> {
        let height = {
            let mut shelf = self.shelf.borrow_mut();
            let n = shelf.style(font);
            shelf.styles[n].height
        };
        let zero = self.width(font, "0") / font.size;
        Some([height.x_height, zero, height.capital])
    }
    fn borrowed(&self, font: &Font, text: &str) -> Option<(f32, f32)> {
        // Only what is written in other letters than ours comes from faces
        // that are of another height.
        if text.chars().all(|c| c < '\u{590}') {
            return None;
        }
        let mut shelf = self.shelf.borrow_mut();
        let n = shelf.style(font);
        let style = shelf.styles[n].clone();
        let mut all: Option<(f32, f32)> = None;
        let mut add = |h: Height| {
            let m = self.heights(font.size, h);
            let more = m.line - m.ascent - m.descent;
            let d = self.density.get();
            let above = (more / 2.0 * d).floor() / d;
            let (up, down) = (m.ascent + above, m.descent + more - above);
            all = Some(all.map_or((up, down), |a| (a.0.max(up), a.1.max(down))));
        };
        let mut is_elsewhere = false;
        shelf.each_word(n, text, |piece| {
            let shape::Piece::Word(word) = piece else {
                return;
            };
            for p in &*word.parts {
                let c = &style.candidates[p.candidate];
                match p.boxes || c.stands_in {
                    true => is_elsewhere = true,
                    false => add(c.height),
                }
            }
        });
        if is_elsewhere {
            for [ascent, descent, gap] in text.chars().filter_map(|c| {
                bundled::height_of(c, &style.language)
                    .or_else(|| bundled::height_of_sign(c, style.interface))
            }) {
                add(Height {
                    ascent,
                    descent,
                    gap,
                    ..Height::default()
                });
            }
        }
        all
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        let mut shelf = self.shelf.borrow_mut();
        let n = shelf.style(font);
        let (mut sum, mut lent) = (0.0, 0);
        shelf.each_word(n, text, |piece| {
            sum += match piece {
                shape::Piece::Space(width) => width,
                shape::Piece::Word(word) => {
                    lent += word.lent;
                    word.width
                }
            }
        });
        sum * font.size + f32::from(lent) * shelf.lent.more(font.size)
    }
    fn letters_in(&self, font: &Font, text: &str) -> usize {
        let mut shelf = self.shelf.borrow_mut();
        let n = shelf.style(font);
        let mut sum = 0;
        shelf.each_word(n, text, |piece| {
            sum += match piece {
                shape::Piece::Space(_) => 1,
                shape::Piece::Word(word) => {
                    let all = word.parts.iter().flat_map(|p| p.glyphs.iter());
                    all.map(|g| usize::from(g.ends)).sum()
                }
            }
        });
        sum
    }
    fn grown(
        &self,
        font: &Font,
        sign: char,
        upright: bool,
        back: bool,
        size: f32,
    ) -> Option<Grown> {
        let mut shelf = self.shelf.borrow_mut();
        let (g, ..) = shelf.grown(font, sign, (upright, back), size / font.size)?;
        Some(Grown {
            wide: g.wide * font.size,
            high: g.high * font.size,
            up: g.up * font.size,
            lean: g.lean * font.size,
            tuck: g.tuck * font.size,
        })
    }
    fn formula(&self, font: &Font) -> Option<Shares> {
        self.shelf.borrow_mut().shares(font)
    }
    fn ink(&self, font: &Font, text: &str) -> Option<[f32; 2]> {
        // No mark stands on a long text, and each letter has to be looked at.
        let box_of = || {
            let [_, top, _, bottom] = FontBook::ink(self, font, text);
            [-top, -bottom]
        };
        (text.len() < 32).then(box_of)
    }
    fn prepare(&self, font: &Font, text: &str) -> usize {
        let mut shelf = self.shelf.borrow_mut();
        let n = shelf.style(font);
        shelf.prepare(n, text)
    }
    fn space(&self, font: &Font, before: Option<char>, after: Option<char>) -> f32 {
        let mut shelf = self.shelf.borrow_mut();
        let n = shelf.style(font);
        shelf.space(n, before, after) * font.size
    }
}

impl Shelf {
    /// The number of a bundled file, which is looked into when it is first
    /// needed.
    fn bundled(&mut self, n: usize) -> usize {
        if let Some(&at) = self.bundled.get(&n) {
            return at;
        }
        let file = match bundled::file(n).is_packed() {
            true => File::asleep(n),
            false => File::ours(n),
        };
        self.files.push(file);
        self.bundled.insert(n, self.files.len() - 1);
        self.files.len() - 1
    }
    /// Unpacks a file of ours, if that has not been done.
    fn wake(&mut self, file: usize) {
        if let Some(n) = self.files[file].asleep {
            self.files[file] = File::ours(n);
        }
    }
    fn face(&mut self, file: usize, axes: Vec<([u8; 4], f32)>) -> FaceId {
        let is_same = |f: &Face| f.file == file && f.axes == axes;
        // Faces are few, and a number is never given to another one, for what
        // is painted may still speak of it.
        let at = self.faces.iter().position(is_same).unwrap_or_else(|| {
            self.faces.push(Face { file, axes });
            self.faces.len() - 1
        });
        FaceId(at as u16)
    }

    /// The number of a style.
    fn style(&mut self, font: &Font) -> usize {
        let details = font.details.as_deref();
        let has_small = details.is_some_and(|d| small_capitals(d) != [false; 2]);
        let asked = Asked {
            family: font.family.clone(),
            weight: font.weight,
            italic: font.italic,
            stretch: font.stretch,
            spaced: font.letter != 0.0,
            details: font.details.clone(),
            size: font.size,
            by_size: has_small,
        };
        // Most elements share the list of families itself.
        let is_same = |a: &Asked| {
            a.weight == asked.weight
                && a.italic == asked.italic
                && a.stretch == asked.stretch
                && a.spaced == asked.spaced
                && (!a.by_size || a.size == asked.size)
                && (Rc::ptr_eq(&a.family, &asked.family) || a.family == asked.family)
                && a.details == asked.details
        };
        if let Some(at) = self.asked.iter().position(|(a, _)| is_same(a)) {
            // The styles in use stay in front.
            self.asked[..=at].rotate_right(1);
            return self.asked[0].1;
        }
        self.sized = false;
        let style = self.make_style(font);
        let n = self.styles.len();
        self.styles.push(Rc::new(style));
        self.words.push(Words::default());
        self.old_words.push(Words::default());
        self.measure_space(n);
        if let Some(at) = self.before.iter().position(|b| is_same(&b.0)) {
            // A face has come, and everything written in this style is
            // measured again.
            let words = self.before.swap_remove(at).1;
            let words: Vec<&str> = words.keys().map(|w| &**w).collect();
            self.shape_all(n, &words);
        }
        let by_size = asked.by_size || self.sized;
        self.asked.insert(0, (Asked { by_size, ..asked }, n));
        n
    }
    /// The rules of a family that are for this style, the last first. There
    /// may be several, each for other letters.
    fn nearest(&self, family: &str, wanted: &Request) -> Vec<usize> {
        let of = |r: &Rule| wanted.distance(r.stretch, r.slope, r.weight);
        let all = || self.rules.iter().enumerate().rev();
        let all = || all().filter(|(_, r)| r.family == family);
        let Some(best) = all().min_by(|a, b| of(a.1).partial_cmp(&of(b.1)).unwrap_or(Equal)) else {
            return Vec::new();
        };
        let is_as_good = |r: &Rule| {
            (r.weight, r.stretch, r.slope) == (best.1.weight, best.1.stretch, best.1.slope)
        };
        all().filter(|r| is_as_good(r.1)).map(|r| r.0).collect()
    }
    fn make_style(&mut self, font: &Font) -> Style {
        let wanted = Request::of(font);
        let usual = FontDetails::default();
        let details = font.details.as_deref().unwrap_or(&usual);
        let mut candidates = Vec::new();
        let mut features = Vec::new();
        let mut turn = |tag: &[u8; 4], value| {
            features.push(rustybuzz::Feature::new(Tag::from_bytes(tag), value, ..));
        };
        if font.letter != 0.0 {
            // Letters that are set apart do not grow together.
            turn(b"liga", 0);
            turn(b"clig", 0);
        }
        let mut has_told = false;
        let mut rare = Vec::new();
        let language = matching::language(&font.family);
        let is_bold = wanted.weight >= BOLD;
        let apart = |name: &str| bundled::room_in_style(name, is_bold, wanted.italic);
        let has = |tag: &[u8; 4]| details.features.iter().any(|f| f.0 == *tag && f.1 != 0);
        let room = |name: &str| {
            let of = [wanted.weight, font.size];
            let mut room = letters::Room::new(name, of, is_bold, wanted.italic)?;
            room.leaves_numbers = has(b"pnum");
            if has(b"tnum") {
                room.line_up_numbers();
            }
            Some(room)
        };
        for (name, is_kind) in matching::families(&font.family) {
            let rules = match is_kind {
                true => Vec::new(),
                false => self.nearest(&name, &wanted),
            };
            // In quotes it is a family of that name, which nobody has.
            if rules.is_empty() && !is_kind && matching::is_kind(&name) {
                continue;
            }
            if rules.is_empty() && matches!(&*name, "math" | "ui-math") {
                self.of_formulas(&mut candidates, &wanted, details);
                continue;
            }
            if rules.is_empty() {
                // The faces of a language are as wide in every style.
                let there = || {
                    let mut f = bundled::family(&name)?;
                    f.apart += apart(&name);
                    f.height = bundled::height_in_style(&name, is_bold, wanted.italic).or(f.height);
                    Some(f)
                };
                let of_language = bundled::family_in(language, &name);
                let room = room(&name).filter(|_| of_language.is_none());
                if let Some(f) = of_language.or_else(there) {
                    let mut c = self.of_family(&f, &wanted, details);
                    self.sized |= room.is_some() && letters::is_sized(&name);
                    c.room = room;
                    match f.is_rare {
                        true => rare.push(c),
                        false => candidates.push(c),
                    }
                }
            }
            for n in rules {
                let rule = self.rules[n].clone();
                candidates.extend(self.of_rule(&rule, font, &wanted, details));
                if !std::mem::replace(&mut has_told, true) {
                    for (tag, value) in &rule.features {
                        turn(tag, *value);
                    }
                }
            }
        }
        candidates.append(&mut rare);
        let of_language = bundled::family_in(language, "");
        let room = room("serif").filter(|_| of_language.is_none());
        let usual = of_language.unwrap_or_else(|| {
            let mut f = bundled::USUAL;
            f.apart += apart("serif");
            f
        });
        let mut c = self.of_family(&usual, &wanted, details);
        c.room = room;
        candidates.push(c);
        let after_signs = candidates.len() + bundled::AFTER_SIGNS;
        for (spans, files) in bundled::FALLBACK {
            candidates.push(self.of_bundled(files, Some(spans), &wanted, details));
        }
        // Pictures are as wide as they are elsewhere, and neither bold nor
        // slanted.
        let pictures = candidates.len() - 1;
        let c = &mut candidates[pictures];
        c.scale = bundled::PICTURES;
        (c.fake_bold, c.fake_italic) = (false, false);
        for (tag, value) in &details.features {
            turn(tag, *value);
        }
        if let Some((letters, share)) = details.adjust {
            let high = |c: &Candidate| match letters {
                Letters::Small => c.height.x_height,
                Letters::Capital => c.height.capital,
            };
            let is_here = |c: &&mut Candidate| c.waits.is_none() && high(c) > 0.0;
            let first = candidates.iter_mut().find(is_here).map(|c| high(c));
            let share = share.or(first).unwrap_or(0.5);
            for c in candidates.iter_mut().filter(is_here) {
                // A size of nothing has no shapes at all.
                let by = (share / high(c)).max(0.001);
                c.scale *= by;
                c.apart *= by;
                if let Some(r) = &mut c.room {
                    r.scale(by);
                }
                c.height = c.height.scaled(by);
            }
        }
        let density = if self.density > 0.0 {
            self.density
        } else {
            2.0
        };
        let letters = |c: &Candidate| &self.files[c.file].letters;
        let first = candidates.iter().find(|c| c.is_first());
        let height = first.map_or(Height::default(), |c| c.height);
        let mut ascii = 0x20..0x7f_u32;
        let any = |c: &Candidate| ascii.clone().any(|l| c.is_for(l));
        let plain = candidates.iter().position(any).filter(|&n| {
            let c = &candidates[n];
            c.waits.is_none() && ascii.all(|l| c.is_for(l) && holds(letters(c), l))
        });
        let of_interface = |c: &Candidate| c.room.as_ref().is_some_and(|r| r.is_interface);
        let interface = candidates.iter().any(of_interface);
        Style {
            language: language.into(),
            plain,
            pictures,
            after_signs,
            height,
            features,
            forms: details.forms.parse().ok(),
            small: small_capitals(details),
            small_by: shape::small_by(font.size, density),
            candidates,
            space: 0.0,
            space_kerns: false,
            formula: OnceCell::new(),
            interface,
            keeps_halves: details.keeps_halves,
            apart: details.apart,
            pictured: details.pictured,
        }
    }
    fn of_family(
        &mut self,
        family: &bundled::Family,
        wanted: &Request,
        details: &FontDetails,
    ) -> Candidate {
        let mut c = self.of_bundled(family.files, None, wanted, details);
        c.scale = family.scale;
        c.apart = family.apart;
        c.height = c.height.scaled(family.scale);
        if let Some([ascent, descent, gap]) = family.height {
            c.height = Height {
                ascent,
                descent,
                gap,
                is_raised: family.is_raised,
                ..c.height
            };
        }
        c
    }
    /// The faces of formulas: plain letters, those with a shape of their own, and
    /// signs that few formulas have.
    fn of_formulas(&mut self, out: &mut Vec<Candidate>, wanted: &Request, details: &FontDetails) {
        let [ascent, descent, gap] = formula::HEIGHT;
        let mut c = self.of_bundled(formula::LETTERS, None, wanted, details);
        c.height = Height {
            ascent,
            descent,
            gap,
            ..c.height
        };
        let height = c.height;
        out.push(c);
        for (spans, file) in formula::SHAPED {
            let mut c = self.of_bundled(&[*file], Some(spans), wanted, details);
            (c.shaped, c.stands_in, c.height) = (true, false, height);
            (c.fake_italic, c.fake_bold) = (false, c.fake_bold && *file != formula::MORE);
            out.push(c);
        }
        let mut c = self.of_bundled(&[formula::MORE], Some(&[(0x2190, 0x2aff)]), wanted, details);
        (c.stands_in, c.height) = (false, height);
        out.push(c);
    }
    fn of_bundled(
        &mut self,
        files: &[usize],
        only: Option<&[Span]>,
        wanted: &Request,
        details: &FontDetails,
    ) -> Candidate {
        let n = bundled::best(files, wanted);
        let from = bundled::file(n);
        let file = self.bundled(n);
        Candidate {
            face: self.face(file, Vec::new()),
            file,
            only: only.map(Rc::from),
            stands_in: only.is_some(),
            fake_bold: wanted.weight >= BOLD && from.weight < BOLD && details.fake_bold,
            fake_italic: wanted.italic && !from.italic && details.fake_italic,
            scale: 1.0,
            apart: 0.0,
            room: None,
            height: self.files[file].height,
            shaped: false,
            waits: None,
            hides: false,
        }
    }
    fn of_rule(
        &mut self,
        rule: &Rule,
        font: &Font,
        wanted: &Request,
        details: &FontDetails,
    ) -> Option<Candidate> {
        let (file, waits) = match self.find(rule) {
            Found::File(n) => (n, None),
            Found::Waits(url) => (0, Some(url)),
            Found::Nothing => return None,
        };
        let mut c = Candidate {
            face: FaceId(0),
            file,
            only: Some(rule.letters.clone()).filter(|l| !l.is_empty()),
            stands_in: false,
            fake_bold: wanted.weight >= BOLD && rule.weight.1 < BOLD && details.fake_bold,
            fake_italic: wanted.italic && rule.slope == Slope::Normal && details.fake_italic,
            scale: rule.scale,
            apart: 0.0,
            room: None,
            height: Height::default(),
            hides: rule.hides,
            shaped: false,
            waits,
        };
        if c.waits.is_some() {
            return Some(c);
        }
        let f = &self.files[file];
        c.height = Height {
            ascent: rule.ascent.unwrap_or(f.height.ascent),
            descent: rule.descent.unwrap_or(f.height.descent),
            gap: rule.gap.unwrap_or(f.height.gap),
            x_height: f.height.x_height,
            capital: f.height.capital,
            is_raised: false,
            extra: Extra {
                typographic: match (rule.ascent, rule.descent) {
                    (None, None) => f.height.extra.typographic,
                    _ => None,
                },
                ..f.height.extra
            },
        }
        .scaled(c.scale);
        let mut axes = Vec::new();
        let within = |v: f32, r: (f32, f32)| v.max(r.0).min(r.1.max(r.0));
        for a in &f.axes {
            let told =
                |list: &[([u8; 4], f32)]| list.iter().rev().find(|x| x.0 == a.tag).map(|x| x.1);
            let by_style = match &a.tag {
                b"wght" => Some(within(wanted.weight, rule.weight)),
                b"wdth" => Some(within(wanted.stretch, rule.stretch)),
                b"ital" if wanted.italic && rule.slope != Slope::Normal => Some(1.0),
                b"slnt" => match rule.slope {
                    Slope::Oblique(low, high) if wanted.italic => Some(-within(14.0, (low, high))),
                    _ => None,
                },
                b"opsz" if details.optical => {
                    self.sized = true;
                    Some(font.size)
                }
                _ => None,
            };
            let v = told(&details.axes)
                .or_else(|| told(&rule.axes))
                .or(by_style);
            let v = v.unwrap_or(a.usual).max(a.least).min(a.most);
            if v != a.usual {
                axes.push((a.tag, v));
            }
        }
        c.face = self.face(file, axes);
        Some(c)
    }
    fn measure_space(&mut self, n: usize) {
        self.trying = true;
        const NEXT: [&str; 9] = ["A", "T", "Y", "1", "P", "L", "V", "W", "F"];
        let with = |c: &&str| [c.to_string(), format!(" {c}"), format!("{c} ")];
        let all: Vec<String> = NEXT.iter().flat_map(with).collect();
        let all: Vec<&str> = all.iter().map(|w| &**w).chain([" "]).collect();
        self.shape_all(n, &all);
        let alone = self.word(n, " ").width;
        let mut kerns = false;
        for c in NEXT {
            let sum = alone + self.word(n, c).width;
            let (before, after) = (format!(" {c}"), format!("{c} "));
            let off = |w: f32| (w - sum).abs() > 1e-4;
            kerns |= off(self.word(n, &before).width) || off(self.word(n, &after).width);
        }
        self.trying = false;
        // Text with the same letters asks for their files.
        self.words[n].clear();
        self.old_words[n].clear();
        let s = Rc::get_mut(&mut self.styles[n]).expect("nobody else knows it yet");
        s.space = alone;
        // Beside capitals that are all small a space keeps its width.
        s.space_kerns = kerns && !s.small[1];
    }
}

impl File {
    fn ours(n: usize) -> File {
        let bytes = Bytes::Fixed(bundled::bytes(n));
        File::read(bytes).expect("the faces that come along are whole")
    }
    /// One that is not unpacked yet. The heights are those of its family; they
    /// count only where a page asks for letters of equal height.
    fn asleep(n: usize) -> File {
        File {
            bytes: Bytes::Fixed(&[]),
            letters: Box::default(),
            axes: Box::default(),
            height: Height {
                ascent: 1.069,
                descent: 0.293,
                x_height: 0.536,
                capital: 0.714,
                ..Height::default()
            },
            is_colored: false,
            has_layers: false,
            asleep: Some(n),
        }
    }
    fn read(bytes: Bytes) -> Option<File> {
        let face = ttf_parser::Face::parse(bytes.get(), 0).ok()?;
        let em = f32::from(face.units_per_em());
        let (ascent, descent, gap) = {
            let h = face.tables().hhea;
            (h.ascender, h.descender, h.line_gap)
        };
        let os2 = face.tables().os2;
        // Files say it twice. The other place counts only when this one is
        // empty, whatever they ask for: so it is where pages are tried out.
        let typographic = os2.filter(|_| ascent == 0 && descent == 0);
        let (ascent, descent, gap) = typographic.map_or((ascent, descent, gap), |t| {
            (
                t.typographic_ascender(),
                t.typographic_descender(),
                t.typographic_line_gap(),
            )
        });
        let top_of = |c| {
            let c = face.glyph_index(c)?;
            Some(face.glyph_bounding_box(c)?.y_max)
        };
        let x_height = os2.and_then(|t| t.x_height()).filter(|&x| x > 0);
        let x_height = x_height
            .or_else(|| top_of('x'))
            .map_or(0.5, |x| f32::from(x) / em);
        let capital = os2.and_then(|t| t.capital_height()).filter(|&x| x > 0);
        let capital = capital
            .or_else(|| top_of('H'))
            .map_or(0.7, |x| f32::from(x) / em);
        let axes = face.variation_axes().into_iter().map(|a| Axis {
            tag: a.tag.to_bytes(),
            least: a.min_value,
            usual: a.def_value,
            most: a.max_value,
        });
        let has = |tag: &[u8; 4]| face.raw_face().table(Tag::from_bytes(tag)).is_some();
        // One for older readers comes with it in some files, and is not needed.
        let has_layers = face.tables().colr.is_some();
        Some(File {
            has_layers,
            // Those of points are left out when a file is unpacked, and then it
            // has no shapes at all.
            is_colored: !has_layers && [b"CBDT", b"sbix", b"SVG "].into_iter().any(has)
                || ![b"glyf", b"CFF ", b"CFF2"].into_iter().any(has),
            asleep: None,
            letters: letters(&face),
            axes: axes.collect(),
            height: Height {
                ascent: f32::from(ascent) / em,
                // Some give it as a length and not as a place.
                descent: f32::from(descent).abs() / em,
                gap: f32::from(gap).max(0.0) / em,
                x_height,
                capital,
                is_raised: false,
                extra: Extra::read(&face, em),
            },
            bytes,
        })
    }
}
/// The letters that a face has.
fn letters(face: &ttf_parser::Face) -> Box<[Span]> {
    let mut all: Vec<u32> = Vec::new();
    let Some(cmap) = face.tables().cmap else {
        return Box::default();
    };
    for table in cmap.subtables {
        // Signs by numbers of their own, which are asked for as if they were
        // in the private area.
        let is_symbols =
            table.platform_id == ttf_parser::PlatformId::Windows && table.encoding_id == 0;
        if table.is_unicode() {
            table.codepoints(|c| {
                if table.glyph_index(c).is_some_and(|g| g.0 != 0) {
                    all.push(c);
                }
            });
        } else if is_symbols {
            table.codepoints(|c| all.extend([c, c & 0xff]));
        }
    }
    all.sort_unstable();
    all.dedup();
    let mut spans: Vec<Span> = Vec::new();
    for c in all {
        match spans.last_mut() {
            Some(s) if s.1 + 1 == c => s.1 = c,
            _ => spans.push((c, c)),
        }
    }
    spans.into()
}

struct Pen(PathBuilder);
impl ttf_parser::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

#[cfg(test)]
mod tests;
