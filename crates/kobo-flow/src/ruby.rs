//! Small text above words: which words it goes with, how far it goes over what
//! is beside them, and where lines end around it.

use crate::lines::{Item, Line, What};
use crate::style::{Display, RubyOverhang, TextAlign};
use crate::text::{self, Kind as PieceKind, Piece};
use crate::{Flow, Id, Kind, PAGE};

/// The blank that is as wide as a letter.
const WIDE: char = '\u{3000}';

impl Flow {
    /// The small text of a box that was made for a pair, and the words it goes
    /// with.
    pub(crate) fn ruby_of(&self, id: Id) -> Option<(Id, Id)> {
        let n = self.node(id);
        let (Kind::Anonymous, [a, b]) = (&n.kind, &n.kids[..]) else {
            return None;
        };
        let is_small = |k: Id| self.node(k).look.display == Display::RubyText;
        match (is_small(*a), is_small(*b)) {
            (true, false) => Some((*a, *b)),
            (false, true) => Some((*b, *a)),
            _ => None,
        }
    }
    /// The first letter of the words small text goes with, and the last two,
    /// if they begin and end with letters.
    pub(crate) fn letters_around(&mut self, words: Id) -> (Option<char>, [Option<char>; 2]) {
        let kids = self.node(words).kids.clone();
        let items = self.items(&kids);
        let is_content = |i: &&Item| !matches!(i, Item::Open(_) | Item::Close(_) | Item::Out(_));
        let first = match items.iter().find(is_content) {
            Some(&Item::Text(id, at)) => self.word_at(id, at).map(|p| (id, p)),
            _ => None,
        };
        let last = match items.iter().rev().find(is_content) {
            Some(&Item::Text(id, at)) => self.word_at(id, at).map(|p| (id, p)),
            _ => None,
        };
        (
            first.and_then(|(id, p)| self.letter_at(id, p.from)),
            last.map_or([None; 2], |(id, p)| self.letters_before(id, p.to)),
        )
    }
    fn word_at(&mut self, id: Id, at: u32) -> Option<Piece> {
        let piece = self.pieces(id).get(at as usize).copied();
        piece.filter(|p| p.kind == PieceKind::Word)
    }
    /// Whether what comes next among these is a word.
    pub(crate) fn is_text_next(&mut self, items: &[Item]) -> bool {
        let is_content = |i: &&Item| !matches!(i, Item::Open(_) | Item::Close(_) | Item::Out(_));
        match items.iter().find(is_content) {
            Some(&Item::Text(id, at)) => self.word_at(id, at).is_some(),
            _ => false,
        }
    }
    /// Whether nothing is seen of a piece of a text.
    pub(crate) fn is_blank_piece(&self, id: Id, piece: Piece) -> bool {
        let Kind::Text(text) = &self.node(id).kind else {
            return false;
        };
        let part = text.get(piece.from as usize..piece.to as usize);
        part.is_some_and(|t| t.chars().all(text::is_blank))
    }
    /// How much room there is before and after the words of a pair whose small
    /// text is wider.
    fn ruby_sides(&mut self, id: Id, axis: usize) -> [f32; 2] {
        let Some((small, words)) = self.ruby_of(id) else {
            return [0.0; 2];
        };
        // Across its own lines it is as wide as it was laid out, and to ask for
        // that would lay it out once more.
        if self.node(small).look.mode.line() != axis {
            return [0.0; 2];
        }
        let extra = self.wide_outside(small, axis)[1] - self.wide_outside(words, axis)[1];
        if extra <= 0.0 {
            return [0.0; 2];
        }
        let half = extra / 2.0;
        let align = self.node(words).look.align;
        match align {
            TextAlign::Start => [0.0, extra],
            TextAlign::Around => [half / self.gaps_in(words) as f32; 2],
            TextAlign::Between if self.gaps_in(words) > 1 => [0.0; 2],
            _ => [half; 2],
        }
    }
    /// How many parts words have that are set apart from each other when they
    /// are spread.
    fn gaps_in(&mut self, words: Id) -> usize {
        let kids = self.node(words).kids.clone();
        let (mut count, mut last, mut is_spaced) = (1, None, false);
        for item in self.items(&kids) {
            match item {
                Item::Text(id, at) => {
                    let Some(piece) = self.word_at(id, at) else {
                        is_spaced |= last.take().is_some();
                        continue;
                    };
                    count += usize::from(std::mem::take(&mut is_spaced));
                    let first = self.letter_at(id, piece.from);
                    if let (Some(a), Some(b)) = (last, first) {
                        count += usize::from(text::is_wide(a) || text::is_wide(b));
                    }
                    if let Kind::Text(t) = &self.node(id).kind {
                        let part = t.get(piece.from as usize..piece.to as usize);
                        count += usize::from(part.and_then(text::gap_at_end).is_some());
                    }
                    last = self.letters_before(id, piece.to)[1];
                }
                Item::Open(_) | Item::Close(_) | Item::Out(_) => {}
                _ => last = None,
            }
        }
        count
    }
    /// How far small text goes over the blanks beside its words, and over the
    /// empty half of a bracket that comes after those.
    ///
    /// Tabs before it are told with how wide they are, and `right` is where
    /// the pair would end if it did not go over anything: tabs after it go on
    /// from there.
    pub(crate) fn space_overhang(
        &mut self,
        id: Id,
        axis: usize,
        items: &[Item],
        index: usize,
        tabs: &[(usize, f32)],
        right: f32,
    ) -> [f32; 2] {
        let [before, after] = self.ruby_sides(id, axis);
        let mut out = [0.0; 2];
        if before > 0.0 {
            out[0] = self.blanks_before(axis, items, index, tabs, before);
        }
        if after > 0.0 {
            out[1] = self.blanks_after(items, index + 1, right - out[0], after);
        }
        out
    }
    fn blanks_before(
        &mut self,
        axis: usize,
        items: &[Item],
        index: usize,
        tabs: &[(usize, f32)],
        most: f32,
    ) -> f32 {
        let mut sum = 0.0;
        // The blank before what is looked at is as wide as a letter.
        let mut is_wide = false;
        for (i, item) in items[..index].iter().enumerate().rev() {
            if sum >= most {
                break;
            }
            match *item {
                Item::Text(id, at) => {
                    let piece = self.pieces(id)[at as usize];
                    if self.is_tab(id, piece.from) {
                        let known = tabs.iter().rev().find(|t| t.0 == i);
                        sum += known.map_or(piece.width, |t| t.1);
                        is_wide = false;
                        continue;
                    }
                    let (blank, is_all) = self.blank_end(id, piece, true, is_wide);
                    sum += blank;
                    if !is_all {
                        break;
                    }
                    is_wide = self.letter_at(id, piece.from) == Some(WIDE);
                }
                // Another one may be over the same blanks already.
                Item::Atom(id) => {
                    if self.node(id).look.ruby_overhang == RubyOverhang::Spaces {
                        sum -= self.ruby_sides(id, axis)[1].min(sum);
                    }
                    break;
                }
                Item::Open(id) if self.has_side(id, 0) => break,
                Item::Close(id) if self.has_side(id, 1) => break,
                Item::Open(_) | Item::Close(_) | Item::Out(_) => {}
                _ => break,
            }
        }
        sum.min(most)
    }
    fn blanks_after(&mut self, items: &[Item], from: usize, right: f32, most: f32) -> f32 {
        let mut sum = 0.0;
        // How much of it is gone if the line ends there.
        let mut loose = 0.0;
        let mut is_wide = false;
        for item in &items[from.min(items.len())..] {
            if sum >= most && loose == 0.0 {
                return most;
            }
            match *item {
                Item::Text(id, at) => {
                    let piece = self.pieces(id)[at as usize];
                    if piece.kind == PieceKind::Break {
                        break;
                    }
                    if self.is_tab(id, piece.from) {
                        let look = &self.node(id).look;
                        let block = &self.node(self.block_around(id)).look;
                        sum += text::tab(&*self.fonts, look, block, right + sum);
                        (loose, is_wide) = (0.0, false);
                        continue;
                    }
                    let (blank, is_all) = self.blank_end(id, piece, false, is_wide);
                    sum += blank;
                    if !is_all {
                        return sum.min(most);
                    }
                    let goes = piece.kind == PieceKind::Space && self.node(id).look.space.collapse;
                    loose = if goes { loose + blank } else { 0.0 };
                    is_wide = self.letters_before(id, piece.to)[1] == Some(WIDE);
                }
                Item::Open(id) if self.has_side(id, 0) => return sum.min(most),
                Item::Close(id) if self.has_side(id, 1) => return sum.min(most),
                Item::Open(_) | Item::Close(_) | Item::Out(_) => {}
                Item::Atom(_) => return sum.min(most),
                _ => break,
            }
        }
        (sum - loose).clamp(0.0, most)
    }
    /// The block whose lines a text is on, or the text itself if there is none.
    fn block_around(&self, text: Id) -> Id {
        let mut up = self.node(text).parent;
        while up != PAGE && self.node(up).look.display == Display::Inline {
            up = self.node(up).parent;
        }
        match up {
            PAGE => text,
            _ => up,
        }
    }
    /// How much of a piece of a text is blank at its end, or at its start, and
    /// whether all of it is. `is_wide` says that a blank as wide as a letter
    /// is right beside it.
    fn blank_end(&self, id: Id, piece: Piece, at_end: bool, is_wide: bool) -> (f32, bool) {
        if piece.kind == PieceKind::Space {
            return (piece.width, true);
        }
        let n = self.node(id);
        let Kind::Text(text) = &n.kind else {
            return (0.0, false);
        };
        let (from, to) = (piece.from as usize, piece.to as usize);
        let part = text.get(from..to).unwrap_or("");
        let (rest, start, end) = match at_end {
            true => {
                let rest = part.trim_end_matches(text::is_blank);
                (rest, from + rest.len(), to)
            }
            false => {
                let rest = part.trim_start_matches(text::is_blank);
                (rest, from, to - rest.len())
            }
        };
        let blank = match start < end {
            true => self.width_of(id, start as u32, end as u32),
            false => 0.0,
        };
        // Only a mark that no blank has drawn near to has its empty half.
        let letter = match at_end {
            true => rest.chars().next_back(),
            false => rest.chars().next(),
        };
        let beside = text.get(start..end).unwrap_or("");
        let beside = match at_end {
            true => beside.chars().next(),
            false => beside.chars().next_back(),
        };
        let is_wide = beside.map_or(is_wide, |c| c == WIDE);
        let is_near = is_wide && !n.look.font.keeps_halves();
        let share = match letter {
            Some(c) if !is_near => text::empty_side(c, at_end),
            _ => 0.0,
        };
        (blank + share * n.look.font.size, rest.is_empty())
    }
    /// How far small text that is wider than what it stands above goes over
    /// the words before and after it, unless those are larger: half of one of
    /// its letters at most, or half of a space.
    pub(crate) fn overhang(&mut self, id: Id, axis: usize, line: &Line, next: &[Item]) -> [f32; 2] {
        let sides = self.ruby_sides(id, axis);
        let Some((small, words)) = self.ruby_of(id).filter(|_| sides != [0.0; 2]) else {
            return [0.0; 2];
        };
        let half = self.node(small).look.font.size / 2.0;
        let most = sides.map(|s| s.min(half));
        let size = self.node(words).look.font.size;
        let is_small = |flow: &Flow, id: Id| flow.node(id).look.font.size <= size;
        let mut next = next
            .iter()
            .filter(|i| !matches!(i, Item::Open(_) | Item::Close(_)));
        let after = match next.next() {
            Some(&Item::Text(id, at)) if is_small(self, id) => {
                let p = self.pieces(id)[at as usize];
                match p.kind {
                    PieceKind::Word => most[1].min(p.width),
                    PieceKind::Space => most[1].min(p.width / 2.0),
                    PieceKind::Break => 0.0,
                }
            }
            _ => 0.0,
        };
        // Another one may be over the same word already.
        let taken = match line.parts.iter().rev().nth(1).map(|p| p.what) {
            Some(What::Atom { over, .. }) => over[1],
            _ => 0.0,
        };
        let before = match line.parts.last() {
            Some(p) if is_small(self, p.id) => match p.what {
                What::Text { .. } => most[0].min((p.width - taken).max(0.0)),
                What::Space { .. } => most[0].min(p.width / 2.0),
                _ => 0.0,
            },
            _ => 0.0,
        };
        [before, after]
    }
}
