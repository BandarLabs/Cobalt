//! How much text a page and its frames lay out. Words, lines and what is
//! painted take many times as much memory as the letters they are made of, so
//! text has a limit of its own. It is that of a very long book. What is beyond
//! it is left out, and a mark stands where that begins.

use crate::text::Piece;
use std::cell::Cell;
use std::rc::Rc;

/// Bytes of text.
pub const LETTERS: usize = 5 << 20;
/// Words and the spaces between them.
pub const PIECES: usize = 1_500_000;
/// What they may take in memory together with all that is made of them, in
/// bytes. A reader has 256 MB of addresses, of which scripts may have 64. A
/// novel of half a million words fits, and a page with one letter on each line
/// ends after half a million lines.
pub const BUDGET: usize = 90 << 20;
/// What each of them takes: a word or a space, a byte of text, with what is
/// painted for it on the screen that is seen and on the one that is made, and
/// a piece of text that stands by itself, such as a line of it.
const EACH_PIECE: usize = 20;
const EACH_LETTER: usize = 17;
const EACH_PART: usize = 88;
/// So many parts of a box along lines take what one of a text does.
pub(crate) const BOXES: usize = 2;
/// More lines than this are too much, whatever is on them. No more of them are
/// made, as the text is about to end before.
pub(crate) const LINES: usize = BUDGET / (EACH_PART + EACH_LETTER) + 1;
/// With so many boxes a page is full. It gets no more of those that are only
/// made for looks, as each element may ask for some and nobody counts them with
/// it. All that the elements and texts of a page can have stay below this.
pub const FULL: usize = 100_000;
/// Stands where the rest of a text was left out.
pub const MARK: &str = " [\u{2026}]";

/// The start of a text, if it has far more than could ever be laid out. For
/// those who would make copies of it.
pub fn at_most(t: &str) -> &str {
    start(t, LETTERS + 100)
}
fn start(t: &str, most: usize) -> &str {
    let mut to = most.min(t.len());
    while !t.is_char_boundary(to) {
        to -= 1;
    }
    &t[..to]
}
/// What all layouts have that belong together.
#[derive(Default, Debug)]
pub struct Held {
    letters: Cell<usize>,
    pieces: Cell<usize>,
    /// So many parts, as far as they were counted.
    parts: Cell<usize>,
    boxes: Cell<usize>,
    /// Something was left out.
    cut: Cell<bool>,
    /// That was because of what it costs.
    spent: Cell<bool>,
    /// So much of the budget is not for text, as the page has much else.
    less: Cell<usize>,
}
impl Held {
    fn cost(&self) -> usize {
        // They are counted from time to time only, and there may be less by now.
        let letters = self.letters.get();
        cost(letters, self.pieces.get(), self.parts.get().min(letters))
    }
    /// Says how many bytes the text may take. A page with much else has less for
    /// it, but always a third.
    pub fn set_budget(&self, bytes: usize) {
        self.less.set(BUDGET - bytes.clamp(BUDGET / 3, BUDGET));
    }
    fn budget(&self) -> usize {
        BUDGET - self.less.get()
    }
    /// How many boxes there are.
    pub fn boxes(&self) -> usize {
        self.boxes.get()
    }
    /// Whether there is room for boxes that are only made for looks.
    pub fn has_room_for_looks(&self) -> bool {
        self.boxes.get() < FULL
    }
    /// About how many bytes the text takes with all that is made of it.
    pub fn takes(&self) -> usize {
        self.cost()
    }
    /// Whether some text is not there. Where it ends goes by what else was
    /// there when it came.
    pub fn is_cut(&self) -> bool {
        self.cut.get()
    }
    /// Whether so much has gone since something was left out that all texts
    /// are worth another look. It says so once.
    pub fn has_room_again(&self) -> bool {
        let is_half = self.letters.get() < LETTERS / 2 && self.pieces.get() < PIECES / 2;
        let has_room = is_half && self.cost() < self.budget() / 2 && self.cut.take();
        if has_room {
            self.spent.set(false);
        }
        has_room
    }
}
/// What so many bytes, words and parts take.
pub(crate) fn cost(letters: usize, pieces: usize, parts: usize) -> usize {
    letters * EACH_LETTER + pieces * EACH_PIECE + parts * EACH_PART
}
/// The part of one layout in it.
#[derive(Default)]
pub(crate) struct Share {
    all: Rc<Held>,
    letters: usize,
    pieces: usize,
    parts: usize,
    boxes: usize,
}
impl Share {
    pub fn new(all: Rc<Held>) -> Share {
        Share {
            all,
            ..Share::default()
        }
    }
    /// A text with as much of it as there is room for, if that is not all.
    pub fn fitting(&self, t: &str) -> Option<Rc<str>> {
        let room = LETTERS.saturating_sub(self.all.letters.get());
        if t.len() <= room {
            return None;
        }
        self.note_cut();
        Some(match room {
            0 => "".into(),
            room => (start(t, room).to_string() + MARK).into(),
        })
    }
    /// Whether a text that was cut would be cut the same again.
    pub fn is_cut_from(&self, t: &str, whole: &str) -> bool {
        let is_full = self.all.letters.get() >= LETTERS
            || self.all.pieces.get() >= PIECES
            || (self.all.spent.get() && self.all.cost() > self.all.budget() / 2);
        let start = t.strip_suffix(MARK).or(t.is_empty().then_some(""));
        is_full && start.is_some_and(|s| t.len() < whole.len() && whole.starts_with(s))
    }
    pub fn note_cut(&self) {
        self.all.cut.set(true);
    }
    /// Whether all could be too much, going by the most parts there can be.
    pub fn may_be_too_much(&self) -> bool {
        let (letters, pieces) = (self.all.letters.get(), self.all.pieces.get());
        cost(letters, pieces, letters) > self.all.budget()
    }
    /// How much less this has to take, now that its parts are counted.
    pub fn too_much(&mut self, parts: usize) -> Option<usize> {
        self.count_parts(parts);
        let more = self.all.cost().saturating_sub(self.all.budget());
        if more == 0 {
            return None;
        }
        self.note_cut();
        self.all.spent.set(true);
        // The mark takes something as well.
        Some(cost(self.letters, self.pieces, self.parts).saturating_sub(more + 1000))
    }
    fn count_parts(&mut self, now: usize) {
        let all = self.all.parts.get() + now - self.parts;
        self.all.parts.set(all);
        self.parts = now;
    }
    /// Says how many boxes this has now.
    pub fn count_boxes(&mut self, now: usize) {
        self.all.boxes.set(self.all.boxes.get() + now - self.boxes);
        self.boxes = now;
    }
    pub fn pieces_left(&self) -> usize {
        PIECES.saturating_sub(self.all.pieces.get())
    }
    pub fn count_letters(&mut self, more: usize, less: usize) {
        self.letters = self.letters + more - less;
        self.all.letters.set(self.all.letters.get() + more - less);
    }
    pub fn count_pieces(&mut self, more: usize, less: usize) {
        self.pieces = self.pieces + more - less;
        self.all.pieces.set(self.all.pieces.get() + more - less);
    }
}
impl Drop for Share {
    fn drop(&mut self) {
        let (letters, pieces) = (self.letters, self.pieces);
        self.count_letters(0, letters);
        self.count_pieces(0, pieces);
        self.count_parts(0);
        self.count_boxes(0);
    }
}
pub(crate) fn count(pieces: Option<Rc<Vec<Piece>>>) -> usize {
    pieces.map_or(0, |p| p.len())
}
/// Makes room for one more. A long list grows by a quarter, not to twice its
/// length, as half of that might stay empty for good.
pub(crate) fn grow<T>(list: &mut Vec<T>) {
    if list.len() == list.capacity() && list.len() >= 64 {
        list.reserve_exact(list.len() / 4);
    }
}
