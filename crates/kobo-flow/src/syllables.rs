//! Words that are parted at the end of a line where their language allows it.
//! Which places those are is asked of the program, once for each word.

use crate::lines::{Chance, Item, Line, What};
use crate::style::Breaks;
use crate::text::{self, Kind as PieceKind};
use crate::{Flow, Id, Kind};
use std::collections::HashMap;
use std::rc::Rc;

/// Tells for a language and a word of it after which bytes it can be parted.
/// Nothing for a language that is not known.
pub type Hyphens = Rc<dyn Fn(&str, &str) -> Vec<usize>>;

/// So many words are kept at most. A page has a few thousand different ones.
const MOST: usize = 20_000;
/// No longer word is asked for: it is an address or no word at all.
const LONGEST: usize = 100;

#[derive(Default)]
pub(crate) struct Syllables {
    ask: Option<Hyphens>,
    /// What was told, by the language and the word.
    kept: HashMap<Rc<str>, HashMap<Box<str>, Rc<[u8]>>>,
    count: usize,
}
impl Syllables {
    fn of(&mut self, language: &Rc<str>, word: &str) -> Rc<[u8]> {
        if let Some(e) = self.kept.get(language).and_then(|w| w.get(word)) {
            return e.clone();
        }
        let Some(ask) = &self.ask else {
            return Rc::default();
        };
        let all = ask(language, word).into_iter();
        let is_place = |&n: &usize| n > 0 && n < word.len() && word.is_char_boundary(n);
        let ends: Rc<[u8]> = all
            .filter(is_place)
            .filter_map(|n| n.try_into().ok())
            .collect();
        if self.count >= MOST {
            self.kept.clear();
            self.count = 0;
        }
        self.count += 1;
        let words = self.kept.entry(language.clone()).or_default();
        words.insert(word.into(), ends.clone());
        ends
    }
}

impl Flow {
    /// Where words can be parted that are to be parted by their language.
    pub fn set_hyphens(&mut self, ask: Option<Hyphens>) {
        self.syllables = Syllables {
            ask,
            ..Syllables::default()
        };
    }
    fn parts_by_language(&self, id: Id) -> bool {
        let look = &self.node(id).look;
        let some = |p: &crate::style::Parting| p.by_language && !p.language.is_empty();
        self.syllables.ask.is_some()
            && matches!(look.breaks, Breaks::Usual | Breaks::Keep)
            && look.parting.as_deref().is_some_and(some)
    }
    /// The places in a piece of text at which a line may end within a word.
    pub(crate) fn syllables(&mut self, id: Id, from: u32, to: u32) -> Vec<u32> {
        if !self.parts_by_language(id) {
            return Vec::new();
        }
        let n = self.node(id);
        let look = n.look.clone();
        let (Some(p), Kind::Text(text)) = (&look.parting, &n.kind) else {
            return Vec::new();
        };
        let text = text.clone();
        let Some(part) = text.get(from as usize..to as usize) else {
            return Vec::new();
        };
        let [whole, before, after] = p.least.map(usize::from);
        // Names stay whole in English.
        let is_english = p.language.split('-').next() == Some("en");
        let mut out = Vec::new();
        let mut start = 0;
        for word in part.split(|c: char| !c.is_alphabetic()) {
            let at = start;
            start += word.len();
            // What parted the words is one letter.
            start += part[start..].chars().next().map_or(0, char::len_utf8);
            let is_name = || word.chars().next().is_some_and(char::is_uppercase);
            if word.len() < whole || word.len() > LONGEST || (is_english && is_name()) {
                continue;
            }
            let letters = word.chars().count();
            if letters < whole.max(before + after) {
                continue;
            }
            for &end in &*self.syllables.of(&p.language, word) {
                let first = word[..usize::from(end)].chars().count();
                if first >= before && letters - first >= after {
                    out.push(from + at as u32 + u32::from(end));
                }
            }
        }
        out
    }
    /// The last place in a piece of text, after this letter, at which a line
    /// may end within a word so that it has room with a hyphen. Tells how wide
    /// the letters up to there are.
    pub(crate) fn syllable(
        &mut self,
        id: Id,
        (from, to): (u32, u32),
        start: u32,
        room: f32,
    ) -> Option<(u32, f32)> {
        if !self.parts_by_language(id) {
            return None;
        }
        // Only the word at the end of the room matters. What has no space in it
        // may go on for many lines.
        let reach = start + self.cut_of(id, start, to, room).0;
        let Kind::Text(text) = &self.node(id).kind else {
            return None;
        };
        let (first, last) = (from as usize, to as usize);
        let far = |c: &char| c.is_alphabetic();
        let before = text
            .get(first..start as usize)?
            .chars()
            .rev()
            .take(LONGEST + 1);
        let before: usize = before.take_while(far).map(char::len_utf8).sum();
        let after = text.get(reach as usize..last)?.chars().take(LONGEST + 1);
        let after: usize = after.take_while(far).map(char::len_utf8).sum();
        let (from, to) = (start - before as u32, reach + after as u32);
        let mut ends = self.syllables(id, from, to);
        if ends.is_empty() && start > from {
            // The rest of a name that was cut is no name any more.
            ends = self.syllables(id, start, to);
        }
        ends.retain(|&e| e > start && e <= reach);
        if ends.is_empty() {
            return None;
        }
        let hyphen = text::hyphen(&*self.fonts, &self.node(id).look);
        ends.iter().rev().find_map(|&e| {
            let w = self.width_of(id, start, e);
            (w + hyphen <= room + 0.01).then_some((e, w))
        })
    }
    /// The same in the texts that are on the line already, after the first few
    /// things on it. The text is cut there, and what comes after it is up to
    /// the caller to take back.
    pub(crate) fn syllable_before(
        &mut self,
        line: &mut Line,
        items: &[Item],
        since: usize,
        room: f32,
    ) -> Option<Chance> {
        // A word may be made of very many texts, each of which comes here once
        // the line is too long.
        let since = match line.whole {
            (n, r) if r == room => since.max(n),
            _ => since,
        };
        line.whole = (line.parts.len(), room);
        let mut item = items.len();
        for i in (since..line.parts.len()).rev() {
            let p = line.parts[i];
            let What::Text { from, to } = p.what else {
                return None;
            };
            let mut whole = None;
            while item > 0 && whole.is_none() {
                item -= 1;
                if let Item::Text(id, at) = items[item] {
                    let piece = self.pieces(id)[at as usize];
                    let is_it = piece.kind == PieceKind::Word && piece.from <= from;
                    whole = (id == p.id && is_it && to <= piece.to).then_some(piece);
                }
            }
            let piece = whole?;
            let found = self.syllable(p.id, (piece.from, piece.to), from, room - p.x);
            if let Some((end, w)) = found.filter(|f| f.0 < to) {
                line.parts[i].what = What::Text { from, to: end };
                line.parts[i].width = w;
                return Some(Chance {
                    item,
                    cut: end - piece.from,
                    parts: i + 1,
                    x: p.x + w,
                    solid: true,
                });
            }
        }
        None
    }
}
