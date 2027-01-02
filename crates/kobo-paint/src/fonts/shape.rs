//! From letters to the shapes of a font, word by word.

use super::matching::holds;
use super::matching::Span;
use super::{bundled, formula, letters, signs, Bytes, Shelf, Style, WORDS};
use kobo_flow::clusters::{self, is_emoji, is_half_flag};
use kobo_flow::style::Pictured;
use kobo_flow::text::{draw_near, last_letter, stand_apart, APART};
use rustybuzz::script::COMMON;
use rustybuzz::ttf_parser::{GlyphId, Tag};
use rustybuzz::{Direction, Script, ShapePlan, UnicodeBuffer};
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::rc::Rc;
use unicode_bidi::{BidiInfo, Level};
use unicode_normalization::UnicodeNormalization;
use unicode_script::{Script as Of, UnicodeScript};

/// A word as its faces draw it. Lengths are in units of the em.
pub struct Word {
    pub width: f32,
    /// So many pictures in it are somebody else's, which are wider than ours as
    /// the text is smaller.
    pub lent: u16,
    pub parts: Box<[Part]>,
}
/// Letters of a word that come from one face.
pub struct Part {
    /// Which of the faces of the style.
    pub candidate: usize,
    /// How much smaller its shapes are than others of the style.
    pub shrink: f32,
    pub glyphs: Box<[Mark]>,
    /// The face it should be in is not here, and no other one will do.
    pub hidden: bool,
    /// No face has these letters. Each shape is a box, and its number says how
    /// wide that is, in thousandths of the em.
    pub boxes: bool,
}
/// One shape, from the start of its word.
#[derive(Clone, Copy)]
pub struct Mark {
    pub id: u16,
    pub at: [f32; 2],
    /// How many letters end with it. Room between letters goes behind it.
    pub ends: u8,
    /// There is nothing to be seen of it.
    pub blank: bool,
    /// It is a picture of somebody else, see [`super::pictures`].
    pub is_lent: bool,
}
pub enum Piece {
    Space(f32),
    Word(Rc<Word>),
}

/// What is kept from one word to the next.
#[derive(Default)]
pub struct Shaper {
    /// Faces of files that are always there.
    fixed: HashMap<usize, rustybuzz::Face<'static>>,
    plans: Plans,
    buffer: Option<UnicodeBuffer>,
}

/// Part of a word with one face and one script.
#[derive(Clone, Copy)]
struct Item {
    candidate: usize,
    script: Script,
    from: usize,
    to: usize,
    hidden: bool,
    missing: bool,
    /// Small capitals are to be shown.
    small: bool,
    kind: Kind,
}
/// What has to be done to a text before a face gets it.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    /// The face has not all marks of its letters as they are written.
    Marked,
    Picture,
}
/// Where a sign comes from.
#[derive(Clone, Copy)]
struct Choice {
    candidate: usize,
    hidden: bool,
    missing: bool,
    kind: Kind,
}
/// How large capitals are that stand for small ones, in faces that have none.
/// Their size is in whole pixels of the panel, as all sizes that nobody chose.
pub fn small_by(size: f32, density: f32) -> f32 {
    const SMALL: f32 = 0.7;
    match (size * density * SMALL).round() / (size * density) {
        by if by > 0.0 && by.is_finite() => by,
        _ => SMALL,
    }
}
/// Parts items where letters that are shown as small capitals begin and end.
fn part_small(items: Vec<Item>, text: &str, small: [bool; 2]) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    for i in items {
        let mut last = None;
        for (at, c) in text[i.from..i.to].char_indices() {
            let at = i.from + at;
            let is_small = match c.is_lowercase() {
                true => small[0],
                // Numbers and marks go with capitals.
                false => small[1],
            };
            let is_small = match last {
                Some(l) if follows(c) => l,
                _ => is_small,
            };
            if last != Some(is_small) {
                if let Some(o) = out.last_mut().filter(|_| last.is_some()) {
                    o.to = at;
                }
                out.push(Item {
                    from: at,
                    small: is_small,
                    ..i
                });
                last = Some(is_small);
            }
        }
    }
    out
}
fn has_feature(face: &rustybuzz::Face, tag: &[u8; 4]) -> bool {
    let tag = Tag::from_bytes(tag);
    let all = face.tables().gsub;
    all.is_some_and(|g| g.features.into_iter().any(|f| f.tag == tag))
}

/// Before a word whose letters go to the left whatever they are.
const FORCED: char = '\u{202e}';
/// Before a word whose letters go to the right whatever they are.
const STRAIGHT: char = '\u{202d}';
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{a0}')
}
/// How long a word may be, in bytes, that is shaped as a whole.
const LONGEST: usize = 2048;
/// How much of a text is shaped before the first width in it is given.
const AHEAD: usize = 1 << 14;
/// Where the word ends that a text begins with. One without an end, as only a
/// program writes it, is taken in parts: each letter of a word that is being
/// shaped takes fifty times its room.
fn end_of_word(text: &str) -> usize {
    // Few words get to the slower look at what goes with what.
    let mut last = None;
    for (at, c) in text.char_indices() {
        if is_space(c) {
            return at;
        }
        if at >= LONGEST {
            // A sign of several letters stays whole, unless it has no end either.
            let goes_on = last == Some('\u{200d}') || follows(c);
            if !goes_on || at >= 2 * LONGEST {
                return at;
            }
        }
        last = Some(c);
    }
    text.len()
}
/// Spaces of a width of their own. They are part of a word here, with nothing
/// to be seen of them.
fn is_wide_space(c: char) -> bool {
    matches!(
        c,
        '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}
/// Letters that only say how others are to be set.
fn is_unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
}
/// Letters that do not choose a face, as they belong to the one before.
fn follows(c: char) -> bool {
    matches!(c.script(), Of::Inherited) || is_unseen(c) || matches!(c, '\u{1f3fb}'..='\u{1f3ff}')
}
/// Says that a sign is to be a picture as others show it in color, or that it
/// is to be a plain one like the letters around it.
const AS_PICTURE: char = '\u{fe0f}';
const AS_LETTER: char = '\u{fe0e}';
/// Goes around the number before it and makes a key of it.
const KEY: char = '\u{20e3}';
/// Whether a sign is shown as a picture.
fn is_picture(sign: &str) -> bool {
    let mut chars = sign.chars();
    let (first, second) = (chars.next().unwrap_or(' '), chars.next());
    if second == Some(AS_LETTER) {
        return false;
    }
    if first.is_ascii() {
        return second == Some(AS_PICTURE) && chars.next() == Some(KEY);
    }
    is_emoji(first) || matches!(second, Some(AS_PICTURE | '\u{1f3fb}'..='\u{1f3ff}'))
}
/// What is drawn of pictures: all skins have one color here, and the face knows
/// joined pictures without the signs that only say that they are pictures.
fn plain_pictures(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let end = at + clusters::end(&text[at..]);
        let is_left_out = |n: usize, c: char| {
            matches!(c, AS_PICTURE | AS_LETTER) || (n > 0 && matches!(c, '\u{1f3fb}'..='\u{1f3ff}'))
        };
        let all = text[at..end].char_indices();
        out.extend(all.filter(|c| !is_left_out(c.0, c.1)).map(|c| c.1));
        at = end;
    }
    out
}
/// Whether a face can draw a sign with all its marks, written as it is or with
/// letter and mark in one.
fn holds_all(letters: &[Span], sign: &str) -> bool {
    let is_there = |c: char| is_unseen(c) || holds(letters, c.into());
    sign.chars().all(is_there) || sign.nfc().all(is_there) || sign.nfd().all(is_there)
}
/// A text without the marks that a face does not have. One without a shape
/// would leave a gap behind the letter it goes on.
fn without_lost_marks(letters: &[Span], text: &str) -> String {
    let is_there = |c: char| {
        let is_mark = clusters::extends(c) && !is_unseen(c);
        !is_mark || holds(letters, c.into()) || c.nfd().all(|p| holds(letters, p.into()))
    };
    text.nfc().filter(|&c| is_there(c)).collect()
}
/// Scripts written from right to left.
fn is_leftward_script(s: Script) -> bool {
    use rustybuzz::script::{ADLAM, ARABIC, HEBREW, MANDAIC, NKO, SAMARITAN, SYRIAC, THAANA};
    [
        HEBREW, ARABIC, SYRIAC, THAANA, NKO, SAMARITAN, MANDAIC, ADLAM,
    ]
    .contains(&s)
}
/// Scripts whose letters are written in one stroke, which no room parts.
fn is_joined(s: Script) -> bool {
    use rustybuzz::script::{
        ADLAM, ARABIC, HANIFI_ROHINGYA, MANDAIC, MANICHAEAN, MONGOLIAN, NKO, PHAGS_PA, SYRIAC,
    };
    [
        ADLAM,
        ARABIC,
        HANIFI_ROHINGYA,
        MANDAIC,
        MANICHAEAN,
        MONGOLIAN,
        NKO,
        PHAGS_PA,
        SYRIAC,
    ]
    .contains(&s)
}
fn is_leftward_letter(c: char) -> bool {
    !c.is_ascii() && c.is_alphabetic() && script_of(c).is_some_and(is_leftward_script)
}
fn script_of(c: char) -> Option<Script> {
    let s = c.script();
    if matches!(s, Of::Common | Of::Inherited | Of::Unknown) {
        return None;
    }
    let tag = s.short_name().as_bytes().try_into().ok()?;
    Script::from_iso15924_tag(Tag::from_bytes(tag))
}

impl Shelf {
    /// Shapes the words of a text that are new. This is done for all of them
    /// together, since a face that came with the page has to be opened each
    /// time.
    ///
    /// Of a long text only the first words are, and how far that goes is
    /// given back: all its words at once may be more than there is memory for.
    pub fn prepare(&mut self, n: usize, text: &str) -> usize {
        let (known, old) = (&self.words[n], &self.old_words[n]);
        let mut new: Vec<&str> = Vec::new();
        let mut at = 0;
        while at < text.len() && at < AHEAD {
            let rest = &text[at..];
            let end = end_of_word(rest);
            let word = &rest[..end];
            if end > 0 && !known.contains_key(word) && !old.contains_key(word) {
                new.push(word);
            }
            at += end
                + rest[end..]
                    .chars()
                    .next()
                    .filter(|&c| is_space(c))
                    .map_or(0, char::len_utf8);
        }
        if new.len() > 1 {
            self.shape_all(n, &new);
        }
        at
    }
    /// Goes over a text word by word.
    pub fn each_word(&mut self, n: usize, text: &str, mut f: impl FnMut(Piece)) {
        let mut last = None;
        let mut rest = text;
        let mut unknown = text.len();
        while !rest.is_empty() {
            if rest.len() <= unknown {
                unknown = rest.len() - self.prepare(n, rest);
            }
            let end = end_of_word(rest);
            if end > 0 {
                f(Piece::Word(self.word(n, &rest[..end])));
                last = rest[..end].chars().next_back();
            }
            rest = &rest[end..];
            let mut chars = rest.chars();
            if chars.next().is_some_and(is_space) {
                rest = chars.as_str();
                let next = rest.chars().next().filter(|&c| !is_space(c));
                f(Piece::Space(self.space(n, last.take(), next)));
                last = None;
            }
        }
    }
    /// The pieces of a text as they stand from left to right. `leftward` says
    /// which way the paragraph is written; without it the first letter that
    /// has a direction decides.
    pub fn in_order(&mut self, n: usize, text: &str, leftward: Option<bool>) -> Vec<Piece> {
        let mut out = Vec::new();
        let turns = |c: char| matches!(u32::from(c), 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x1_0800..=0x1_0fff | 0x1_e800..=0x1_efff | 0x200f | 0x202b | 0x202e | 0x2067);
        if leftward != Some(true) && !text.chars().any(turns) {
            self.each_word(n, text, |p| out.push(p));
            return out;
        }
        let level = leftward.map(|l| if l { Level::rtl() } else { Level::ltr() });
        let info = BidiInfo::new(text, level);
        for p in &info.paragraphs {
            let (levels, runs) = info.visual_runs(p, p.range.clone());
            for run in runs {
                let is_leftward = levels[run.start].is_rtl();
                let part = &text[run];
                let start = out.len();
                if is_leftward {
                    self.each_leftward(n, part, &mut out);
                    out[start..].reverse();
                } else if part.chars().any(is_leftward_letter) {
                    // The levels say that something around it turned these.
                    self.each_straightened(n, part, &mut out);
                } else {
                    self.each_word(n, part, |p| out.push(p));
                }
            }
        }
        out
    }
    /// The pieces of a text that goes to the right though letters in it would
    /// go to the left by themselves.
    fn each_straightened(&mut self, n: usize, text: &str, out: &mut Vec<Piece>) {
        let mut rest = text;
        let mut last = None;
        while !rest.is_empty() {
            let end = end_of_word(rest);
            let word = &rest[..end];
            if word.chars().any(is_leftward_letter) {
                out.push(Piece::Word(self.word(n, &format!("{STRAIGHT}{word}"))));
            } else if !word.is_empty() {
                out.push(Piece::Word(self.word(n, word)));
            }
            last = word.chars().next_back().or(last);
            rest = &rest[end..];
            let mut chars = rest.chars();
            if chars.next().is_some_and(is_space) {
                rest = chars.as_str();
                let next = rest.chars().next().filter(|&c| !is_space(c));
                out.push(Piece::Space(self.space(n, last.take(), next)));
            }
        }
    }
    /// The pieces of a text that is written from right to left, in the order
    /// they are read.
    fn each_leftward(&mut self, n: usize, text: &str, out: &mut Vec<Piece>) {
        let turns = |c| script_of(c).is_some_and(is_leftward_script);
        let mut rest = text;
        let mut unknown = text.len();
        while !rest.is_empty() {
            if rest.len() <= unknown {
                unknown = rest.len() - self.prepare(n, rest);
            }
            let end = end_of_word(rest);
            let word = &rest[..end];
            if word.chars().any(turns) {
                out.push(Piece::Word(self.word(n, word)));
            } else if !word.is_empty() {
                // Only brackets and the like, which are turned around too, or
                // letters that go against their own direction.
                let is_forced = word.chars().any(char::is_alphabetic);
                let mark = if is_forced { FORCED } else { '\u{200f}' };
                out.push(Piece::Word(self.word(n, &format!("{mark}{word}"))));
            }
            let last = word.chars().next_back();
            rest = &rest[end..];
            let mut chars = rest.chars();
            if chars.next().is_some_and(is_space) {
                rest = chars.as_str();
                let next = rest.chars().next().filter(|&c| !is_space(c));
                out.push(Piece::Space(self.space(n, last, next)));
            }
        }
    }
    /// The width of a space between two letters. Some pairs with a space draw
    /// nearer to each other.
    pub fn space(&mut self, n: usize, before: Option<char>, after: Option<char>) -> f32 {
        if !self.styles[n].space_kerns {
            return self.styles[n].space;
        }
        // A space and at most two Unicode scalars fit in nine UTF-8 bytes.
        let mut bytes = [0; 9];
        let mut end = 0;
        for c in before.into_iter().chain([' ']).chain(after) {
            end += c.encode_utf8(&mut bytes[end..]).len();
        }
        let text = std::str::from_utf8(&bytes[..end]).expect("encoded characters");
        let mut width = self.word(n, text).width;
        for c in before.into_iter().chain(after) {
            width -= self.word(n, c.encode_utf8(&mut [0; 4])).width;
        }
        width
    }

    /// A word in a style, shaped when it is new.
    pub fn word(&mut self, n: usize, text: &str) -> Rc<Word> {
        if let Some(w) = self.words[n].get(text) {
            return w.clone();
        }
        // One of those that were kept before stays, as it is in use.
        if let Some((text, w)) = self.old_words[n].remove_entry(text) {
            self.kept += 1 + text.len() / 16;
            self.words[n].insert(text, w.clone());
            return w;
        }
        self.shape_all(n, &[text]);
        self.words[n][text].clone()
    }

    /// Which face each letter comes from, and which script it is in.
    fn itemize(&mut self, style: &Style, text: &str) -> Vec<Item> {
        // Even an ASCII face covering every printable character can have
        // no ink for a control. Send those through the ordinary itemizer.
        if let Some(candidate) = style
            .plain
            .filter(|_| text.bytes().all(|b| matches!(b, b' '..=b'~')))
        {
            return vec![Item {
                candidate,
                script: rustybuzz::script::LATIN,
                from: 0,
                to: text.len(),
                hidden: false,
                missing: false,
                small: false,
                kind: Kind::Plain,
            }];
        }
        let mut items: Vec<Item> = Vec::new();
        // The script of the item, when a letter has told it yet.
        let mut known = false;
        let mut at = 0;
        while at < text.len() {
            let sign = &text[at..at + clusters::end(&text[at..])];
            let (from, end) = (at, at + sign.len());
            at = end;
            let c = sign.chars().next().unwrap_or(' ');
            if let (true, Some(last)) = (follows(c) && !is_emoji(c), items.last_mut()) {
                last.to = end;
                continue;
            }
            let script = script_of(c);
            let choice = self.choose_for(style, sign);
            if let Some(last) = items.last_mut() {
                let is_same = (last.candidate, last.hidden, last.missing)
                    == (choice.candidate, choice.hidden, choice.missing)
                    && (last.kind == Kind::Picture) == (choice.kind == Kind::Picture)
                    // The second letter of one flag and the first of the next
                    // may look like a flag too.
                    && !is_half_flag(c);
                if is_same && script.is_none_or(|s| !known || s == last.script) {
                    if choice.kind == Kind::Marked {
                        last.kind = Kind::Marked;
                    }
                    if let (false, Some(s)) = (known, script) {
                        last.script = s;
                        known = true;
                    }
                    last.to = end;
                    continue;
                }
            }
            known = script.is_some();
            items.push(Item {
                candidate: choice.candidate,
                script: script.unwrap_or(COMMON),
                from,
                to: end,
                hidden: choice.hidden,
                missing: choice.missing,
                small: false,
                kind: choice.kind,
            });
        }
        items
    }
    /// The face for a letter with all its marks, or for a picture with all it
    /// is made of.
    fn choose_for(&mut self, style: &Style, sign: &str) -> Choice {
        let c = sign.chars().next().unwrap_or(' ');
        // CSS Text §4 requires visible ink for the remaining Cc characters.
        // Tabs and line breaks have already been separated from the words.
        // Use our missing-glyph box even if the font maps a control to a
        // blank glyph. Keep its original offsets in the text.
        if c.is_control() && !is_space(c) {
            return Choice {
                candidate: style.plain.unwrap_or(0),
                hidden: false,
                missing: true,
                kind: Kind::Plain,
            };
        }
        if self.is_picture(style, sign) {
            if let Some((candidate, hidden)) = self.choose_picture(style, c.into(), sign) {
                return Choice {
                    candidate,
                    hidden,
                    missing: false,
                    kind: Kind::Picture,
                };
            }
        }
        let is = |(candidate, hidden, missing), kind| Choice {
            candidate,
            hidden,
            missing,
            kind,
        };
        let has_marks = sign.chars().skip(1).any(|c| !is_unseen(c));
        if !has_marks {
            let one = self.choose(style, c, |l| holds(l, c.into()));
            // One that no face has may be there in parts.
            if !one.2 || c < '\u{c0}' || c.nfd().eq([c]) {
                return is(one, Kind::Plain);
            }
        }
        let all = self.choose(style, c, |l| holds_all(l, sign));
        if !all.2 {
            return is(all, Kind::Marked);
        }
        // Without its marks a letter still says most of it.
        let base = c.nfd().next().unwrap_or(c);
        is(
            self.choose(style, c, |l| holds(l, c.into()) || holds(l, base.into())),
            Kind::Marked,
        )
    }
    /// Whether a sign is a picture in a style. What the text says of it itself
    /// counts more.
    fn is_picture(&mut self, style: &Style, sign: &str) -> bool {
        let mut chars = sign.chars();
        let is_alone = chars.next().is_some() && chars.next().is_none();
        match style.pictured {
            Pictured::Never if is_alone => false,
            Pictured::Always if is_alone && !is_picture(sign) => {
                let c = sign.chars().next().unwrap_or(' ');
                if !matches!(c, '\u{a9}' | '\u{ae}') && (c < '\u{2000}' || c.is_alphanumeric()) {
                    return false;
                }
                let file = style.candidates[style.pictures].file;
                self.wake(file);
                holds(&self.files[file].letters, c.into())
            }
            _ => is_picture(sign),
        }
    }
    /// The face for a picture: one that the page brought for it, or ours.
    fn choose_picture(&mut self, style: &Style, c: u32, sign: &str) -> Option<(usize, bool)> {
        let mut hidden = false;
        for (n, x) in style.candidates.iter().enumerate() {
            let is_for = x.only.as_deref().is_none_or(|o| holds(o, c));
            if x.stands_in || !is_for {
                continue;
            }
            if let Some(url) = &x.waits {
                hidden |= x.hides;
                if !self.trying {
                    self.want(url);
                }
                break;
            }
            let file = &self.files[x.file];
            // The pictures of some others are not drawn here, and without them
            // their letters are empty.
            let is_of_page = matches!(file.bytes, Bytes::Web(_)) && !file.is_colored;
            if is_of_page && holds(&file.letters, c) {
                return Some((n, hidden));
            }
        }
        let file = style.candidates[style.pictures].file;
        self.wake(file);
        let is_lent = || {
            self.lent
                .by
                .as_ref()
                .is_some_and(|p| p.number(sign).is_some())
        };
        let is_there = holds(&self.files[file].letters, c) || is_lent();
        is_there.then_some((style.pictures, hidden))
    }
    /// The first face that has a letter, and whether it is not to be seen
    /// since one before it is still on its way, and whether no face has it.
    fn choose(
        &mut self,
        style: &Style,
        letter: char,
        has: impl Fn(&[Span]) -> bool,
    ) -> (usize, bool, bool) {
        let c = u32::from(letter);
        let (mut hidden, mut waits) = (false, false);
        let mut there = None;
        // A sign without a meaning of its own is one of a face that the page
        // brought, if any has it. That one also shows that it is missing.
        let is_private = matches!(c, 0xe000..=0xf8ff | 0xf_0000..=0x10_fffd);
        let mut of_page = None;
        for (n, x) in style.candidates.iter().enumerate() {
            if x.only.as_deref().is_some_and(|o| !holds(o, c)) {
                continue;
            }
            if let Some(url) = &x.waits {
                hidden |= x.hides;
                // One at a time: the next is needed only if this one turns
                // out not to have the letter.
                if !waits && !self.trying {
                    self.want(url);
                }
                waits = true;
                continue;
            }
            there = there.or(Some(n));
            if is_private && matches!(self.files[x.file].bytes, Bytes::Web(_)) {
                of_page = of_page.or(Some(n));
            }
            if n >= style.after_signs && signs::number(letter).is_some() {
                break;
            }
            self.wake(x.file);
            if x.shaped && formula::has(&self.files[x.file].letters, c) {
                return (n, hidden, false);
            }
            if has(&self.files[x.file].letters) {
                return (n, hidden, false);
            }
            // A face further down would give a space the width of its own
            // letters, as one with letters that are all equally wide does.
            if is_wide_space(letter) {
                return (n, hidden, true);
            }
        }
        // A sign that only one face knows, and that one is missing, says
        // nothing to a reader, so there is no box for it.
        (of_page.or(there).unwrap_or(0), hidden, !is_private)
    }

    /// How wide the box is for a letter of a script that nothing is known of:
    /// as wide as all others where they are equal, and else as it mostly is.
    fn box_width(&self, style: &Style, candidate: usize) -> f32 {
        let c = &style.candidates[candidate];
        ttf_parser::Face::parse(self.files[c.file].bytes.get(), 0)
            .ok()
            .filter(ttf_parser::Face::is_monospaced)
            .and_then(|f| {
                let width = f.glyph_hor_advance(ttf_parser::GlyphId(0))?;
                Some(f32::from(width) / f32::from(f.units_per_em()) * c.scale)
            })
            .unwrap_or(0.75)
    }

    /// Shapes words and keeps them.
    pub fn shape_all(&mut self, n: usize, words: &[&str]) {
        // One word alone does not push out those that were just shaped with it.
        let most = if words.len() > 1 { WORDS } else { 2 * WORDS };
        if self.kept >= most {
            self.kept = 0;
            for (new, old) in self.words.iter_mut().zip(&mut self.old_words) {
                *old = std::mem::take(new);
            }
        }
        let style = self.styles[n].clone();
        // Files of the page are held on to while their faces are open.
        let of_page = |c: &super::Candidate| match &self.files[c.file].bytes {
            Bytes::Fixed(_) => None,
            Bytes::Web(b) => Some(b.clone()),
        };
        let bytes: Vec<Option<Rc<[u8]>>> = style.candidates.iter().map(of_page).collect();
        let mut opened: Vec<Option<rustybuzz::Face>> = bytes.iter().map(|_| None).collect();
        for text in words {
            let mut items = self.itemize(&style, text);
            if style.small != [false; 2] {
                items = part_small(items, text, style.small);
            }
            // A word that is written leftward begins at its last part.
            // Numbers go to the right in every script.
            let leftward = text.starts_with(['\u{200f}', FORCED])
                || (!text.starts_with(STRAIGHT) && text.chars().any(is_leftward_letter));
            let is_forced = text.starts_with(FORCED);
            if leftward {
                items.reverse();
            }
            let mut parts: Vec<Part> = Vec::with_capacity(items.len());
            let (mut x, mut count) = (0.0, 0);
            let word = text;
            for i in &items {
                if style.apart.is_any() && !leftward && i.from > 0 {
                    let (before, after) = text.split_at(i.from);
                    if let (Some(a), Some(b)) = (last_letter(before), after.chars().next()) {
                        if stand_apart(style.apart, a, b) {
                            x += APART;
                        }
                    }
                }
                if i.missing {
                    let usual = self.box_width(&style, i.candidate);
                    let mut glyphs = Vec::new();
                    x = boxes(&text[i.from..i.to], usual, x, &mut glyphs);
                    parts.push(Part {
                        candidate: i.candidate,
                        shrink: 1.0,
                        glyphs: glyphs.into(),
                        hidden: i.hidden,
                        boxes: true,
                    });
                    continue;
                }
                let from = &style.candidates[i.candidate];
                let scale = from.scale;
                let id = usize::from(from.face.0);
                let file = &self.files[from.file];
                let face: &rustybuzz::Face = match (&bytes[i.candidate], &file.bytes) {
                    (Some(b), _) => {
                        let axes = &self.faces[id].axes;
                        &*opened[i.candidate].get_or_insert_with(|| open(b, axes))
                    }
                    (None, Bytes::Fixed(b)) => {
                        &*(self.shaper.fixed.entry(id)).or_insert_with(|| open(b, &[]))
                    }
                    (None, Bytes::Web(_)) => unreachable!("it was held on to"),
                };
                let mut glyphs = Vec::new();
                let key = (n, id, i.script, leftward, is_forced);
                let mut text = Cow::from(&text[i.from..i.to]);
                match i.kind {
                    Kind::Plain => {}
                    Kind::Marked => text = without_lost_marks(&file.letters, &text).into(),
                    Kind::Picture => text = plain_pictures(&text).into(),
                }
                if style.candidates[i.candidate].shaped {
                    text = text.chars().map(formula::plain).collect::<String>().into();
                }
                let mut shrink = 1.0;
                if i.small && !has_feature(face, b"smcp") {
                    text = text.to_uppercase().into();
                    shrink = style.small_by;
                }
                let plans = &mut self.shaper.plans;
                let buffer = &mut self.shaper.buffer;
                let mut set = |text: &str, x, glyphs: &mut Vec<Mark>| {
                    shape(face, plans, buffer, key, &style, text, i, shrink, x, glyphs)
                };
                let lent = self.lent.by.clone();
                let lent =
                    lent.filter(|_| i.kind == Kind::Picture && i.candidate == style.pictures);
                match lent {
                    None => x = set(&text, x, &mut glyphs),
                    Some(from) => {
                        for sign in signs(&word[i.from..i.to], leftward) {
                            let (at, first) = (x, glyphs.len());
                            x = set(&plain_pictures(sign), x, &mut glyphs);
                            let own = glyphs.get(first).map_or(0, |g| g.id);
                            let number = from.number(sign);
                            let Some(id) = number.and_then(|n| self.lent.add(n, own)) else {
                                continue;
                            };
                            glyphs.truncate(first);
                            glyphs.push(Mark {
                                id,
                                at: [at, 0.0],
                                ends: 1,
                                blank: false,
                                is_lent: true,
                            });
                            count += 1;
                            // Ours are as wide as the text is high.
                            x = at + scale / bundled::PICTURES;
                        }
                    }
                }
                parts.push(Part {
                    candidate: i.candidate,
                    shrink,
                    glyphs: glyphs.into(),
                    hidden: i.hidden,
                    boxes: false,
                });
            }
            let word = Word {
                width: x,
                lent: count,
                parts: parts.into(),
            };
            // Long ones count for several.
            self.kept += 1 + text.len() / 16;
            self.words[n].insert((*text).into(), Rc::new(word));
        }
    }
}
/// The signs of a text in the order they stand.
fn signs(text: &str, leftward: bool) -> Vec<&str> {
    let mut all = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let end = at + clusters::end(&text[at..]);
        all.push(&text[at..end]);
        at = end;
    }
    if leftward {
        all.reverse();
    }
    all
}
/// A box for each letter that no face has. Signs that are put together from
/// several letters, as many pictures and all flags are, have one box.
fn boxes(text: &str, usual: f32, mut x: f32, out: &mut Vec<Mark>) -> f32 {
    let (mut joined, mut half) = (false, false);
    for c in text.chars() {
        let goes_on = out.last().is_some() && (follows(c) || joined || (half && is_half_flag(c)));
        half = !goes_on && is_half_flag(c);
        joined = c == '\u{200d}';
        if goes_on || is_unseen(c) {
            continue;
        }
        let (id, width) = signs::number(c).unwrap_or_else(|| {
            let width = bundled::box_width(c).unwrap_or(usual);
            ((width * 1000.0).round() as u16, width)
        });
        out.push(Mark {
            id,
            at: [x, 0.0],
            ends: 1,
            blank: is_space(c) || is_wide_space(c),
            is_lent: false,
        });
        x += width;
    }
    x
}
fn open<'a>(bytes: &'a [u8], axes: &[([u8; 4], f32)]) -> rustybuzz::Face<'a> {
    let mut face = rustybuzz::Face::from_slice(bytes, 0).expect("it was read before");
    for (tag, v) in axes {
        face.set_variation(Tag::from_bytes(tag), *v);
    }
    face
}

type Key = (usize, usize, Script, bool, bool);
type Plans = HashMap<Key, ShapePlan, BuildHasherDefault<super::WordHasher>>;
/// Shapes letters of one face and one script, and says where they end.
#[allow(clippy::too_many_arguments)]
fn shape(
    face: &rustybuzz::Face,
    plans: &mut Plans,
    buffer: &mut Option<UnicodeBuffer>,
    key: Key,
    style: &Style,
    text: &str,
    item: &Item,
    shrink: f32,
    mut x: f32,
    out: &mut Vec<Mark>,
) -> f32 {
    let (leftward, is_forced) = (key.3, key.4);
    let is_free = item.script == COMMON || is_leftward_script(item.script);
    let direction = if leftward && (is_free || is_forced) {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    };
    let plan = plans.entry(key).or_insert_with(|| {
        let forms = style.forms.as_ref();
        ShapePlan::new(face, direction, Some(item.script), forms, &style.features)
    });
    let mut b = buffer.take().unwrap_or_default();
    b.push_str(text);
    b.set_direction(direction);
    b.set_script(item.script);
    let shaped = rustybuzz::shape_with_plan(face, plan, b);
    let em = style.candidates[item.candidate].scale / face.units_per_em() as f32 * shrink;
    let infos = shaped.glyph_infos();
    for (k, (info, p)) in infos.iter().zip(shaped.glyph_positions()).enumerate() {
        let next = infos.get(k + 1).map(|i| i.cluster);
        let first = text[info.cluster as usize..].chars().next();
        // Something that is not seen, and that the face does not have. It is
        // as if it were not there.
        let is_lost = info.glyph_id == 0 && first.is_some_and(follows);
        let is_last = next != Some(info.cluster);
        let last = k.checked_sub(1).map(|k| infos[k].cluster);
        let from = &style.candidates[item.candidate];
        // A directional override changes the order of Latin letters, not
        // the advances of the family this face stands in for. In a reversed
        // run the previous glyph delimits the cluster in logical order.
        // Dots and brackets keep their room among letters that go to the left
        // too, or a line would be drawn wider than it was measured.
        let is_turned = direction == Direction::RightToLeft
            && first.is_some_and(|c| c.is_ascii_graphic() && (is_forced || !c.is_alphabetic()));
        let is_alone = is_last
            && last != Some(info.cluster)
            && (direction == Direction::LeftToRight || is_turned);
        let room = from.room.as_ref().filter(|_| is_alone);
        let room = room.and_then(|r| {
            let end = if is_turned { last } else { next };
            let of = text.get(info.cluster as usize..end.map_or(text.len(), |n| n as usize))?;
            let all = of.chars().filter(|&c| !follows(c)).map(|c| r.of(c));
            let own = face.glyph_hor_advance(GlyphId(info.glyph_id as u16));
            let own = i32::from(own?);
            // Two small letters keep their distance in nearly every family.
            let after = next.and_then(|n| text[n as usize..].chars().next());
            let is_small = |c: Option<char>| c.is_none_or(char::is_lowercase);
            let fixed_pair = first.is_some_and(|c| c.is_ascii_digit())
                && after.is_some_and(|c| c.is_ascii_digit())
                && r.tabular();
            let draws_near = r.kerned && !fixed_pair && !(is_small(first) && is_small(after));
            let nearer = if draws_near { p.x_advance - own } else { 0 };
            Some((
                all.sum::<Option<f32>>()? * shrink,
                own as f32 * em,
                nearer as f32 * em,
            ))
        });
        // A sign that the family does not have is as wide as where it comes from
        // elsewhere, unless the page asks for a picture of it.
        let sign = || {
            let wide = letters::sign(first?, style.interface)? * shrink;
            let own = f32::from(face.glyph_hor_advance(GlyphId(info.glyph_id as u16))?) * em;
            Some((wide, own, 0.0))
        };
        let is_picture = item.candidate == style.pictures;
        let is_sign = room.is_none() && from.stands_in && is_alone && !is_picture;
        let room = room.or_else(|| sign().filter(|_| is_sign));
        // A letter stands in the middle of its room.
        let (before, advance) = room.map_or_else(
            || {
                let apart = if is_last { from.apart * shrink } else { 0.0 };
                (0.0, p.x_advance as f32 * em + apart)
            },
            |(room, own, nearer)| ((room - own) / 2.0, room + nearer),
        );
        out.push(Mark {
            id: info.glyph_id as u16,
            at: [x + before + p.x_offset as f32 * em, -p.y_offset as f32 * em],
            ends: u8::from(is_last && !first.is_some_and(follows) && !is_joined(item.script)),
            blank: first.is_some_and(|c| is_space(c) || is_unseen(c)) || info.glyph_id == 0,
            is_lent: false,
        });
        if !is_lost {
            x += advance;
            let second = text[info.cluster as usize..].chars().nth(1);
            if let (Some(a), Some(b)) = (first, second.filter(|_| !leftward)) {
                if !style.keeps_halves && draw_near(a, b) {
                    x -= p.x_advance as f32 * em / 2.0;
                }
            }
            if style.apart.is_any() && !leftward && is_last {
                let after = next.and_then(|n| text.get(n as usize..)?.chars().next());
                let before = next.and_then(|n| last_letter(text.get(..n as usize)?));
                if let (Some(a), Some(b)) = (before, after) {
                    if stand_apart(style.apart, a, b) {
                        x += APART;
                    }
                }
            }
        }
    }
    *buffer = Some(shaped.clear());
    x
}
