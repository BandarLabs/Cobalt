//! What goes along lines: text, boxes among text, and where each line ends.

use crate::block::{shows_all, Ended, Run, Strut};
use crate::ends::Limit;
use crate::held::MARK;
use crate::order::Levels;
use crate::style::{
    Baseline, Breaks, Display, Edge, Font, Justify, RubyOverhang, Stands, TextAlign, VerticalAlign,
};
use crate::text::{self, Kind as Piece_, Piece};
use crate::{Ask, Edges, End, Flow, Fragment, Got, Id, Kind, Len, Room};
use std::rc::Rc;

/// What stands in the way of a line, in the order of the text.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Item {
    Open(Id),
    Close(Id),
    Text(Id, u32),
    Atom(Id),
    Float(Id),
    Out(Id),
    Break(Id),
    MayBreak,
    Block(Id),
}

/// A box that runs along a line.
#[derive(Clone, Debug)]
pub(crate) struct Open {
    pub id: Id,
    pub parent: Option<usize>,
    /// The number of the item that opened it on this line, if one did.
    pub opened: Option<usize>,
    pub closed: Option<usize>,
    pub start: f32,
    pub end: f32,
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum What {
    Text {
        from: u32,
        to: u32,
    },
    Space {
        from: u32,
        to: u32,
        goes: bool,
    },
    Atom {
        got: Got,
        /// How far it goes over what is before it and after it.
        over: [f32; 2],
    },
    Mark,
    /// The place of a box with nothing in it.
    Nothing,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Part {
    /// The box it is in, on this line.
    pub inside: Option<usize>,
    pub id: Id,
    pub x: f32,
    pub width: f32,
    pub what: What,
    /// Its place in the text of the paragraph, and which way it goes there.
    pub at: u32,
    pub level: u8,
}
#[derive(Default)]
pub(crate) struct Line {
    pub boxes: Vec<Open>,
    pub parts: Vec<Part>,
    pub x: f32,
    /// Boxes that would stand here if they were not taken out, by the item
    /// they are, with how far along and whether something came before.
    stood: Vec<(Id, usize, f32, bool)>,
    /// Something is in it that takes room, so it is a line.
    pub solid: bool,
    /// Whether a line may end after the last text at all.
    pub wraps: bool,
    /// It ends within a word that is parted by its language.
    is_parted: bool,
    /// Which way things go in the paragraph, if not all to the right.
    levels: Option<Rc<Levels>>,
    /// In so many of its parts no word can be parted, with that room.
    pub whole: (usize, f32),
    /// Tabs on it, by the item they are, with how wide each is.
    tabs: Vec<(usize, f32)>,
    /// How far small text goes over the blanks that the line ends with. Tabs
    /// among them are as wide as if it did not.
    over: f32,
    /// The last two letters of the words of an annotated text that the line
    /// ends with.
    annotated: [Option<char>; 2],
}
impl Line {
    /// The place of something of an item in the text of the paragraph.
    fn place(&self, item: usize, more: u32) -> u32 {
        self.levels.as_ref().map_or(0, |l| l.start(item) + more)
    }
    fn inside(&self) -> Option<usize> {
        self.open().next()
    }
    /// The boxes that are not closed yet, the innermost first. There may be
    /// very many beside them that are.
    fn open(&self) -> impl Iterator<Item = usize> + '_ {
        let last = self.boxes.len().checked_sub(1);
        let all = std::iter::successors(last, |&b| self.boxes[b].parent);
        all.filter(|&b| self.boxes[b].closed.is_none())
    }
    /// How much of its end is white space that does not count.
    fn loose(&self) -> f32 {
        let is_loose = |p: &&Part| matches!(p.what, What::Space { goes: true, .. });
        let end = self.parts.iter().rev().take_while(is_loose);
        end.map(|p| p.width).sum()
    }
    /// The letters that something goes right after, if there are any and a
    /// line may end there at all.
    fn last_letters(&self, flow: &Flow) -> [Option<char>; 2] {
        match self.parts.last() {
            Some(p) if self.wraps => match p.what {
                What::Text { to, .. } => flow.letters_before(p.id, to),
                What::Atom { .. } => self.annotated,
                _ => [None; 2],
            },
            _ => [None; 2],
        }
    }
    fn ends_loose(&self) -> bool {
        let last = self.parts.last();
        last.is_some_and(|p| matches!(p.what, What::Space { goes: true, .. }))
    }
}
/// A place the line may end at after all, once it turns out too long.
#[derive(Clone, Copy)]
pub(crate) struct Chance {
    pub item: usize,
    /// How much of the word of the item stays on the line.
    pub cut: u32,
    pub parts: usize,
    pub x: f32,
    pub solid: bool,
}

/// A long paragraph whose layout was broken off, right before one of its lines.
/// It goes on from there, as it may take longer than anybody is ready to wait.
pub(crate) struct Halfway {
    /// Where it began and how many items there were, by which it is known.
    from: Stand,
    count: usize,
    now: Stand,
    /// Boxes out of the flow that stand in the lines there are.
    stood: Vec<Id>,
    ends: Vec<Ended>,
    line: Line,
    indent: f32,
    item: usize,
    cut: u32,
    done_until: usize,
}
/// What there is of a [`Run`] when a line begins, where nothing floats.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Stand {
    owner: Id,
    line: f32,
    base: Option<f32>,
    left: f32,
    top: f32,
    y: f32,
    strut: Strut,
    lead: bool,
    near: crate::block::Near,
    cleared: bool,
    first: Option<f32>,
    last: Option<f32>,
    mixed: bool,
    high: f32,
    lined: f32,
    placed: usize,
}
impl Stand {
    pub(crate) fn of(run: &Run) -> Stand {
        Stand {
            owner: run.owner,
            line: run.line,
            base: run.base,
            left: run.left,
            top: run.top,
            y: run.y,
            strut: run.strut,
            lead: run.lead,
            near: run.near,
            cleared: run.cleared,
            first: run.first,
            last: run.last,
            mixed: run.mixed,
            high: run.high,
            lined: run.lined,
            placed: run.placed.len(),
        }
    }
    /// Where the first and the last line stand.
    pub(crate) fn lines(&self) -> [Option<f32>; 2] {
        [self.first, self.last]
    }
    pub(crate) fn put(self, run: &mut Run) {
        (run.y, run.strut, run.lead, run.near) = (self.y, self.strut, self.lead, self.near);
        (run.cleared, run.first, run.last) = (self.cleared, self.first, self.last);
        (run.mixed, run.high, run.lined) = (self.mixed, self.high, self.lined);
    }
}

const SLACK: f32 = 0.01;
/// So many boxes that neither begin nor end on a line have a place on it.
const THROUGH: usize = 64;
/// So many places of boxes that go through a line are kept in all. It is more
/// than a book has. Each box has its first and its last place even beyond that.
const ALL_THROUGH: usize = 200_000;
/// A line ends after so many words and spaces even where it may not. All of a
/// long text on one line would take several times the memory it takes else.
const LONGEST: usize = 100_000;
/// So many lines have to be there before it is worth to keep them apart from
/// the rest of the box.
const WORTH: usize = if cfg!(test) { 1 } else { 16 };
/// So many items without the end of a line are too long to wait for it.
const ENDLESS: u32 = 4096;

impl Flow {
    pub(crate) fn pieces(&mut self, id: Id) -> Rc<Vec<Piece>> {
        let n = self.node(id);
        if let Some(p) = &n.pieces {
            return p.clone();
        }
        let Kind::Text(t) = &n.kind else {
            return Rc::default();
        };
        let rest = t.get(n.taken as usize..).unwrap_or_default();
        let most = self.held.pieces_left();
        let is_apart = self
            .nodes
            .get(n.parent as usize)
            .is_some_and(|up| up.look.display == Display::Inline);
        let one = text::as_one(&*self.fonts, &n.look, rest, is_apart).filter(|_| most > 0);
        let mut all = match one {
            Some(p) => vec![p],
            None => text::split(&*self.fonts, &n.look, rest, most),
        };
        let mut end = all.last().map_or(0, |p| p.to);
        if all.len() >= most && (end as usize) < rest.len() {
            // It ends here from now on, with a mark that says so.
            let mark = if most > 0 { MARK } else { "" };
            for p in text::split(&*self.fonts, &n.look, mark, usize::MAX) {
                all.push(Piece {
                    from: end + p.from,
                    to: end + p.to,
                    ..p
                });
            }
            end += n.taken;
            let cut = t[..end as usize].to_string() + mark;
            self.held.note_cut();
            self.held.count_letters(cut.len(), t.len());
            self.node_mut(id).kind = Kind::Text(cut.into());
        }
        let taken = self.node(id).taken;
        for p in &mut all {
            p.from += taken;
            p.to += taken;
        }
        // It is there for as long as the text is.
        all.shrink_to_fit();
        let all = Rc::new(all);
        self.held.count_pieces(all.len(), 0);
        self.node_mut(id).pieces = Some(all.clone());
        all
    }
    /// The last two letters of a text up to there, the nearer one second.
    pub(crate) fn letters_before(&self, id: Id, to: u32) -> [Option<char>; 2] {
        let Kind::Text(t) = &self.node(id).kind else {
            return [None; 2];
        };
        let mut back = t.get(..to as usize).unwrap_or_default().chars().rev();
        let last = back.next();
        [back.next(), last]
    }
    pub(crate) fn letter_at(&self, id: Id, at: u32) -> Option<char> {
        match &self.node(id).kind {
            Kind::Text(t) => t.get(at as usize..)?.chars().next(),
            _ => None,
        }
    }
    /// Whether lines may end right after a box within the lines.
    pub(crate) fn wraps_after(&self, id: Id) -> bool {
        let parent = self.node(id).parent;
        parent != crate::PAGE && self.node(parent).look.space.wrap
    }
    /// Whether what is around a box lets a long word be cut, so that a line
    /// may end before the box and after it if need be, and whether that counts
    /// for the narrowest width too.
    pub(crate) fn cuts_around(&self, id: Id) -> [bool; 2] {
        let parent = self.node(id).parent;
        if parent == crate::PAGE {
            return [false; 2];
        }
        let look = &self.node(parent).look;
        let (cuts, counts) = look.cut_words;
        [cuts || counts, counts].map(|is| is && look.space.wrap)
    }
    /// How much of the end of a line is white space that does not count, and
    /// how much of it counts for as long as there is room for it.
    fn hanging(&self, line: &Line) -> [f32; 2] {
        let mut out = [0.0; 2];
        for p in line.parts.iter().rev() {
            let how = self.node(p.id).look.space;
            let (from, to) = match p.what {
                What::Mark | What::Space { goes: true, .. } => continue,
                What::Space { .. } if how.wrap && !how.break_spaces => {
                    out[1] += p.width;
                    continue;
                }
                What::Text { from, to } if !how.break_spaces => (from, to),
                _ => break,
            };
            let Kind::Text(t) = &self.node(p.id).kind else {
                break;
            };
            let Some(t) = t.get(from as usize..to as usize) else {
                break;
            };
            let tail = text::blank_tail(t) as u32;
            if from + tail == to || !(how.collapse || how.wrap) {
                break;
            }
            let width = match tail {
                0 => p.width,
                _ => p.width - self.width_of(p.id, from, from + tail),
            };
            out[usize::from(!how.collapse)] += width;
            if tail > 0 {
                break;
            }
        }
        out
    }
    /// How wide the empty half is that a sign has which closes something, where
    /// a text ends with one before a place.
    fn half_at_end(&self, id: Id, to: u32) -> f32 {
        let font = &self.node(id).look.font;
        let last = self.letters_before(id, to)[1];
        match last.filter(|_| !font.keeps_halves()) {
            Some(c) if text::closes_wide(c) => font.size / 2.0,
            _ => 0.0,
        }
    }
    /// Where a phrase that has no room on a line of its own ends that line, and
    /// how wide it is up to there.
    fn within_phrase(&self, id: Id, from: u32, to: u32, room: f32) -> Option<(u32, f32)> {
        let n = self.node(id);
        let Kind::Text(text) = &n.kind else {
            return None;
        };
        let usual = crate::style::Style {
            breaks: Breaks::Usual,
            ..n.look.style.clone()
        };
        let mut last = None;
        for (i, next) in text.get(from as usize..to as usize)?.char_indices().skip(1) {
            let at = from + i as u32;
            if !text::may_split(&usual, self.letters_before(id, at), next) {
                continue;
            }
            let width = self.width_of(id, from, at);
            if last.is_some() && width > room {
                break;
            }
            last = Some((at, width));
        }
        last
    }
    /// Whether a piece of text is white space that has room beyond the end of
    /// a line.
    fn is_hanging(&self, id: Id, from: u32, to: u32) -> bool {
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else { return false };
        let t = t.get(from as usize..to as usize);
        let how = n.look.space;
        how.wrap && !how.break_spaces && t.is_some_and(|t| text::blank_tail(t) == 0)
    }
    /// Whether a line may end between a letter and the beginning of a text.
    pub(crate) fn parts_before(&self, before: [Option<char>; 2], id: Id) -> bool {
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else { return false };
        let rest = t.get(n.taken as usize..).unwrap_or_default();
        let next = rest.chars().next();
        next.is_some_and(|c| text::may_split(&n.look, before, c))
    }
    /// All there is along the lines of these boxes, with those within them.
    pub(crate) fn items(&mut self, kids: &[Id]) -> Vec<Item> {
        let mut out = Vec::new();
        let mut work: Vec<(Id, bool)> = kids.iter().rev().map(|&k| (k, false)).collect();
        while let Some((id, is_end)) = work.pop() {
            if is_end {
                out.push(Item::Close(id));
                continue;
            }
            if matches!(self.node(id).kind, Kind::Box) && !self.node(id).kids.is_empty() {
                self.flow_boxes(id);
            }
            let n = self.node(id);
            if n.look.is_out() {
                out.push(Item::Out(id));
                continue;
            }
            if n.look.floats() {
                out.push(Item::Float(id));
                continue;
            }
            match &n.kind {
                Kind::Text(_) => {
                    let count = self.pieces(id).len() as u32;
                    out.extend((0..count).map(|i| Item::Text(id, i)));
                }
                Kind::Break => out.push(Item::Break(id)),
                Kind::MayBreak => out.push(Item::MayBreak),
                Kind::Box if n.look.display == Display::Inline => {
                    out.push(Item::Open(id));
                    work.push((id, true));
                    let kids = n.boxes.clone().unwrap_or_else(|| n.kids.clone());
                    work.extend(kids.iter().rev().map(|&k| (k, false)));
                    // A block within may have told so before the boxes around
                    // this one were laid out again.
                    self.node_mut(id).parted = false;
                }
                _ if n.look.display.is_inline() => out.push(Item::Atom(id)),
                _ => {
                    out.push(Item::Block(id));
                    let mut up = n.parent;
                    while up != crate::PAGE && self.is_in_lines(up) && !self.node(up).parted {
                        let n = self.node_mut(up);
                        n.parted = true;
                        up = n.parent;
                    }
                }
            }
        }
        out
    }

    /// How far a box is moved along a line, with those around it, which come
    /// before it and have their own sum by then.
    fn moved_along(&self, b: &Open, all: &[Open], whole: [Option<f32>; 2]) -> [f32; 2] {
        let own = self.moved(b.id, whole);
        let up = |p: usize| self.node(all[p].id).place.moved;
        let outer = b.parent.map_or([0.0; 2], up);
        [own[0] + outer[0], own[1] + outer[1]]
    }
    /// Fills lines with these boxes, below what is there. Lines may be kept
    /// shorter than there is room.
    pub(crate) fn fill(&mut self, run: &mut Run, items: &[Item], limit: Limit) {
        let from = Stand::of(run);
        // Only the last one that was broken off is kept, and only its lines are
        // still as they were left.
        let halfway = self.halfway.take_if(|h| h.from.owner == run.owner);
        let known = |h: &Halfway| h.from == from && h.count == items.len();
        let is_plain = matches!(limit, Limit::None) && self.pages.is_none();
        let halfway = halfway.filter(|h| is_plain && run.floats.is_empty() && known(h));
        for i in items {
            if let Item::Open(id) | Item::Text(id, 0) | Item::Break(id) = i {
                if halfway.is_none() {
                    self.node_mut(*id).place.fragments.clear();
                }
                run.placed.push(*id);
            }
        }
        let owner = self.node(run.owner).look.clone();
        let strut = text::line_height(&*self.fonts, &owner);
        let full = match owner.indent {
            Len::Px(0.0) => 0.0,
            l => self.len(l, Some(run.line)).unwrap_or(0.0),
        };
        let mut indent = match owner.indents(run.first.is_none(), false) {
            true => full,
            false => 0.0,
        };
        let mut line = Line {
            levels: self.levels(items, run.mode, owner.bidi).map(Rc::new),
            ..Line::default()
        };
        let mut chance: Option<Chance> = None;
        // The one before the space that the line ends with so far.
        let mut spaced: Option<Chance> = None;
        // The same place right after the last text, for when what comes next
        // shows that a line may end there.
        let mut after: Option<Chance> = None;
        // That place when the last text may be cut anywhere if need be.
        let mut loose: Option<Chance> = None;
        // Floats that are placed already, for lines that are taken back.
        let mut done_until = 0;
        // Those that go below the line, by the item they are.
        let mut later: Vec<(usize, Id)> = Vec::new();
        let mut i = 0;
        // Whether some boxes have an end on every line they are on.
        let clones = items.iter().any(|i| match i {
            Item::Open(id) => self.node(*id).look.clones,
            _ => false,
        });
        // How much of a word went into lines before.
        let mut cut = 0;
        // Room below floats that a wide word had to go to.
        let mut below: Option<f32> = None;
        // How many lines there are, and how many items since the last of them.
        let (mut lines, mut since) = (0, 0);
        let listed = run.placed.len();
        if let Some(h) = halfway {
            h.now.put(run);
            run.placed.extend(h.stood);
            run.ends = h.ends;
            let levels = line.levels.take();
            line = Line { levels, ..h.line };
            (indent, i, cut, done_until) = (h.indent, h.item, h.cut, h.done_until);
        }
        // The line is over before this item.
        macro_rules! end {
            ($last:expr) => {{
                self.finish(run, &mut line, indent, $last, below.take());
                if line.solid {
                    indent = match owner.indents(false, $last) {
                        true => full,
                        false => 0.0,
                    };
                }
                chance = None;
                spaced = None;
                after = None;
                loose = None;
                let mut boxes: Vec<Open> = Vec::new();
                let mut map: Vec<Option<usize>> = Vec::new();
                let mut x = 0.0;
                for b in &line.boxes {
                    if b.closed.is_some() {
                        map.push(None);
                        continue;
                    }
                    map.push(Some(boxes.len()));
                    boxes.push(Open {
                        parent: b.parent.and_then(|p| map[p]),
                        opened: None,
                        start: x,
                        ..b.clone()
                    });
                    if clones {
                        x += self.cloned(b.id, run.mode).0;
                    }
                }
                line = Line {
                    boxes,
                    levels: line.levels.take(),
                    x,
                    ..Line::default()
                };
                for (item, f) in std::mem::take(&mut later) {
                    if item >= i {
                        // What it stands in went to the next line after all.
                        done_until = done_until.min(item);
                        continue;
                    }
                    let y = run.next_y();
                    self.float(run, f, y);
                }
                (lines, since) = (lines + 1, 0);
                // A block ends the line before it once more.
                let is_block = matches!(items.get(i), Some(Item::Block(_)));
                // What is in a line may have been broken off itself.
                let is_whole = is_plain && !is_block && !self.cut;
                #[allow(clippy::modulo_one, reason = "it is one only in tests")]
                let is_time = lines % WORTH == 0;
                if is_time && is_whole && run.floats.is_empty() {
                    if self.may_end_here(WORTH as u32) {
                        self.halfway = Some(Box::new(Halfway {
                            from,
                            count: items.len(),
                            now: Stand::of(run),
                            stood: run.placed[listed..].to_vec(),
                            ends: run.ends.clone(),
                            line: Line {
                                levels: None,
                                ..line
                            },
                            indent,
                            item: i,
                            cut,
                            done_until,
                        }));
                        return;
                    }
                }
            }};
        }
        let mut steps = 0_u32;
        while i < items.len() {
            steps += 1;
            since += 1;
            // Better between two lines, unless one has no end.
            let waits = is_plain && run.floats.is_empty() && since < ENDLESS;
            if self.cut || steps % 8 == 0 && !waits && self.is_over() {
                return;
            }
            if run.ends.len() > crate::held::LINES || self.turns_back() {
                return;
            }
            if line.parts.len() > LONGEST {
                end!(false);
            }
            let item = items[i];
            // A float goes no higher than this, whatever column the line is in.
            let high = below.unwrap_or_else(|| run.next_y());
            let y = self.line_ahead(high, strut, below.is_some());
            let (from, to) = run.free(y, strut);
            let mut room = match limit {
                Limit::None => to - from - indent,
                Limit::All(most) => (to - from - indent).min(most),
                Limit::Line(n, most) if n == run.ends.len() => (to - from - indent).min(most),
                Limit::Line(..) => to - from - indent,
                Limit::Each(first, all) => {
                    let most = run.ends.len().checked_sub(first).and_then(|n| all.get(n));
                    (to - from - indent).min(most.copied().unwrap_or(f32::MAX))
                }
            };
            if clones {
                let open = line.open().map(|b| line.boxes[b].id);
                room -= open.map(|b| self.cloned(b, run.mode).1).sum::<f32>();
            }
            // The width that goes in next, and whether a line may end before.
            let take_back = |line: &mut Line, chance: Chance, i: &mut usize, cut: &mut u32| {
                line.parts.truncate(chance.parts);
                line.stood.retain(|s| s.1 < chance.item);
                line.x = chance.x;
                line.solid = chance.solid;
                while line
                    .boxes
                    .last()
                    .is_some_and(|b| b.opened.is_some_and(|o| o >= chance.item))
                {
                    line.boxes.pop();
                }
                for b in &mut line.boxes {
                    if b.closed.is_some_and(|c| c >= chance.item) {
                        b.closed = None;
                    }
                }
                *i = chance.item;
                *cut = chance.cut;
            };
            let here = |line: &Line, item: usize| Chance {
                item,
                cut: 0,
                parts: line.parts.len(),
                x: line.x,
                solid: line.solid,
            };
            match item {
                Item::Open(id) => {
                    let is_after =
                        matches!(line.parts.last().map(|p| p.what), Some(What::Text { .. }));
                    if is_after && self.cuts_around(id)[0] {
                        loose = Some(here(&line, i));
                    }
                    let e = self.edges(id, Some(run.line));
                    self.store_edges(id, &e);
                    let mode = run.mode;
                    let start = mode.sides(e.margin).start;
                    let edge = mode.sides(e.inner()).start;
                    let parent = line.inside();
                    line.x += start;
                    line.boxes.push(Open {
                        id,
                        parent,
                        opened: Some(i),
                        closed: None,
                        start: line.x,
                        end: 0.0,
                    });
                    line.x += edge;
                    line.solid |= start != 0.0 || edge != 0.0;
                }
                Item::Close(id) => {
                    let e = self.edges(id, Some(run.line));
                    let edge = run.mode.sides(e.inner()).end;
                    let margin = run.mode.sides(e.margin).end;
                    line.x += edge;
                    if clones {
                        // Its end was set aside, and stands here now.
                        room += self.cloned(id, run.mode).1;
                    }
                    // Its edge has to go in with the last word. A space before
                    // it is gone when the line ends here.
                    let margin_back = margin.min(0.0);
                    if edge > 0.0 && line.x + margin_back - line.loose() > room + SLACK {
                        // The line may end after the space, but the edge would
                        // not go along with what comes next: it stays, or if
                        // nothing comes the last word goes with it.
                        let is_spaced =
                            line.ends_loose() && chance.is_some_and(|c| c.item == i && c.cut == 0);
                        let back = match is_spaced {
                            false => chance,
                            true => spaced.filter(|_| self.is_closing(&items[i + 1..])),
                        };
                        if let Some(c) = back.filter(|c| c.parts > 0) {
                            line.x -= edge;
                            take_back(&mut line, c, &mut i, &mut cut);
                            end!(false);
                            continue;
                        }
                    }
                    line.solid |= margin != 0.0 || edge != 0.0;
                    if let Some(b) = line.boxes.iter_mut().rfind(|b| b.id == id) {
                        b.closed = Some(i);
                        b.end = line.x;
                    }
                    line.x += margin;
                    line.wraps = self.wraps_after(id);
                    // What ends before a line does stays on that line.
                    for c in [&mut chance, &mut after, &mut loose].into_iter().flatten() {
                        if c.item == i && c.cut == 0 {
                            c.item = i + 1;
                            c.x = line.x;
                            c.solid = line.solid;
                        }
                    }
                    let is_after =
                        matches!(line.parts.last().map(|p| p.what), Some(What::Text { .. }));
                    if is_after && self.cuts_around(id)[0] {
                        loose = Some(here(&line, i + 1));
                    }
                }
                Item::Text(id, at) => {
                    let mut piece = self.pieces(id)[at as usize];
                    let look = self.node(id).look.clone();
                    if self.is_tab(id, piece.from) {
                        let x = line.x + indent + line.over;
                        piece.width = text::tab(&*self.fonts, &look, &owner, x);
                        line.tabs.push((i, piece.width));
                    }
                    let wraps = look.space.wrap;
                    if at == 0 && cut == 0 && self.is_right_after(&line, &items[..i]) {
                        let p = line.parts.last().expect("it is after one");
                        if let What::Text { to, .. } | What::Space { to, .. } = p.what {
                            line.x += self.nearness((p.id, to), id);
                        }
                    }
                    match piece.kind {
                        Piece_::Break => {
                            let what = What::Mark;
                            line.parts.push(Part {
                                inside: line.inside(),
                                at: line.place(i, 0),
                                level: 0,
                                id,
                                x: line.x,
                                width: 0.0,
                                what,
                            });
                            line.solid = true;
                            i += 1;
                            end!(true);
                            continue;
                        }
                        Piece_::Space => {
                            // break-spaces neither collapses nor hangs a space.
                            // A break is possible *after* each of them, so the
                            // first can still overflow with the preceding word.
                            if look.space.break_spaces
                                && wraps
                                && line.x + piece.width > room + SLACK
                            {
                                if let Some(c) = chance.filter(|c| c.solid) {
                                    take_back(&mut line, c, &mut i, &mut cut);
                                    end!(false);
                                    continue;
                                }
                            }
                            let goes = look.space.collapse;
                            // Spaces at the start of a line, and after another
                            // one, are nothing.
                            let is_first =
                                !line.parts.iter().any(|p| !matches!(p.what, What::Mark));
                            let skip = goes && (is_first || line.ends_loose());
                            if !skip {
                                spaced = chance;
                                line.parts.push(Part {
                                    inside: line.inside(),
                                    at: line.place(i, 0),
                                    level: 0,
                                    id,
                                    x: line.x,
                                    width: piece.width,
                                    what: What::Space {
                                        from: piece.from,
                                        to: piece.to,
                                        goes,
                                    },
                                });
                                line.x += piece.width;
                                line.solid |= !goes;
                            }
                            // The line would end at the first of them, and
                            // what begins after that goes to the next.
                            let known = chance.is_some_and(|c| {
                                let is_new =
                                    |b: usize| line.boxes[b].opened.is_some_and(|o| o >= c.item);
                                c.parts == line.parts.len() && line.open().any(is_new)
                            });
                            // Nothing does in a box that holds no more than
                            // this, which stays where the line ends.
                            let holds = !matches!(items.get(i + 1), Some(Item::Close(_)));
                            if wraps && !(skip && known && holds) {
                                chance = Some(here(&line, i + 1));
                            }
                        }
                        Piece_::Word => {
                            if line.over > 0.0 && !self.is_blank_piece(id, piece) {
                                line.over = 0.0;
                            }
                            let start = piece.from + cut;
                            // What is left of a long word is not measured to
                            // its end on each of its lines.
                            let known = match cut {
                                0 => Some(piece.width),
                                _ => self.width_within(id, start, piece.to, room - line.x),
                            };
                            let width = known.unwrap_or(f32::INFINITY);
                            if piece.splits && cut == 0 && wraps && !line.parts.is_empty() {
                                // A hyphen that shows then has to fit as well.
                                let more = match line.last_letters(self)[1] {
                                    Some('\u{ad}') => text::hyphen(&*self.fonts, &look),
                                    _ => 0.0,
                                };
                                if chance.is_none() || line.x + more <= room + SLACK {
                                    chance = Some(here(&line, i));
                                }
                            } else if at == 0 && cut == 0 {
                                // Whether it may is up to the text before.
                                if self.parts_before(line.last_letters(self), id) {
                                    chance = after;
                                }
                            }
                            // White space of other widths has room beyond the
                            // end of the line.
                            // So has the empty half of a sign that closes
                            // something.
                            let hangs = cut == 0
                                && line.x + width > room + SLACK
                                && !line.parts.is_empty()
                                && (self.is_hanging(id, start, piece.to)
                                    || line.x + width - self.half_at_end(id, piece.to)
                                        <= room + SLACK);
                            // A hyphen that will show has to fit too, and there
                            // may be more room for it below what floats here.
                            let next = items.get(i + 1);
                            if !line.solid
                                && cut == 0
                                && wraps
                                && run.floats.reaches(run.top + y)
                                && self.letters_before(id, piece.to)[1] == Some('\u{ad}')
                                && matches!(next, Some(Item::Text(n, _)) if *n == id)
                            {
                                let more = self.pieces(id).get(at as usize + 1).map(|p| p.width);
                                let hyphen = text::hyphen(&*self.fonts, &look);
                                let is_out = |w: f32| line.x + width + w > room + SLACK;
                                if is_out(hyphen) && more.is_some_and(is_out) {
                                    let next = run.under_next(y);
                                    if let Some(next) = next.filter(|_| to - from < run.line) {
                                        below = Some(next);
                                        continue;
                                    }
                                }
                            }
                            // What must stay with the word counts too.
                            if line.x + width > room + SLACK
                                && !hangs
                                && line.x
                                    + width
                                    + self.taken_back(run, (id, piece.to), &items[i + 1..])
                                    > room + SLACK
                            {
                                // Lines that are to be about as long as each
                                // other end between words.
                                let mut parts =
                                    wraps && matches!(limit, Limit::None | Limit::Line(..));
                                // The last word of all stays whole if it can
                                // go to a line of its own, and if the line can
                                // end right before it in the same text.
                                if at > 0 && chance.is_some_and(|c| c.item == i && c.parts > 0) {
                                    parts &= !self.is_end(&items[i + 1..]);
                                }
                                let left = room - line.x;
                                let whole = (piece.from, piece.to);
                                let part = move |w: f32, n: u32, line: &mut Line| {
                                    line.parts.push(Part {
                                        inside: line.inside(),
                                        at: line.place(i, start - piece.from),
                                        level: 0,
                                        id,
                                        x: line.x,
                                        width: w,
                                        what: What::Text { from: start, to: n },
                                    });
                                    line.x += w;
                                    line.solid = true;
                                };
                                let last = match parts {
                                    true => self.syllable(id, whole, start, left),
                                    false => None,
                                };
                                if let Some((to, w)) = last {
                                    part(w, to, &mut line);
                                    line.is_parted = true;
                                    cut = to - piece.from;
                                    end!(false);
                                    continue;
                                }
                                // A word that began in a box before this one
                                // may be parted there.
                                let since = chance.map_or(0, |c| c.parts);
                                let before = match parts {
                                    true => {
                                        self.syllable_before(&mut line, &items[..i], since, room)
                                    }
                                    false => None,
                                };
                                if let Some(c) = before {
                                    take_back(&mut line, c, &mut i, &mut cut);
                                    line.is_parted = true;
                                    end!(false);
                                    continue;
                                }
                                if let Some(c) = chance.filter(|c| c.parts > 0 || c.solid) {
                                    take_back(&mut line, c, &mut i, &mut cut);
                                    end!(false);
                                    continue;
                                }
                                let is_empty = !line.solid;
                                if is_empty && run.floats.reaches(run.top + y) {
                                    let next = run.under_next(y);
                                    if let Some(next) = next.filter(|_| to - from < run.line) {
                                        below = Some(next);
                                        continue;
                                    }
                                }
                                let cuts = wraps
                                    && (look.cut_words.0
                                        || look.cut_words.1
                                        || look.breaks == Breaks::Anywhere);
                                if let Some(c) = loose.filter(|_| !cuts) {
                                    take_back(&mut line, c, &mut i, &mut cut);
                                    end!(false);
                                    continue;
                                }
                                if cuts {
                                    let left = room - line.x;
                                    let (n, w) = self.cut_of(id, start, piece.to, left);
                                    let fits = w <= left + SLACK;
                                    if !fits && line.solid {
                                        end!(false);
                                        continue;
                                    }
                                    if start + n < piece.to {
                                        part(w, start + n, &mut line);
                                        cut += n;
                                        end!(false);
                                        continue;
                                    }
                                } else if let Some(&to) = self
                                    .syllables(id, piece.from, piece.to)
                                    .iter()
                                    .find(|&&to| parts && to > start)
                                {
                                    // Not even its first part has room.
                                    part(self.width_of(id, start, to), to, &mut line);
                                    line.is_parted = true;
                                    cut = to - piece.from;
                                    end!(false);
                                    continue;
                                } else if look.breaks == Breaks::Phrases && wraps {
                                    // A phrase that is longer than a line is
                                    // broken like any other text.
                                    let left = room - line.x;
                                    if let Some((to, w)) =
                                        self.within_phrase(id, start, piece.to, left)
                                    {
                                        part(w, to, &mut line);
                                        let last = self.letters_before(id, to)[1];
                                        line.is_parted = last == Some('\u{ad}');
                                        cut = to - piece.from;
                                        end!(false);
                                        continue;
                                    }
                                }
                            }
                            let width = known.unwrap_or_else(|| self.width_of(id, start, piece.to));
                            line.parts.push(Part {
                                inside: line.inside(),
                                at: line.place(i, start - piece.from),
                                level: 0,
                                id,
                                x: line.x,
                                width,
                                what: What::Text {
                                    from: start,
                                    to: piece.to,
                                },
                            });
                            line.x += width;
                            line.solid = true;
                            cut = 0;
                            line.wraps = wraps;
                            after = Some(here(&line, i + 1));
                            if hangs {
                                chance = after;
                            }
                            let cuts = look.cut_words.0 || look.cut_words.1;
                            if wraps && cuts {
                                loose = after;
                            }
                        }
                    }
                }
                Item::Atom(id) => {
                    let mode = run.mode;
                    let l = mode.line();
                    let wraps = owner.space.wrap;
                    let e = self.edges(id, Some(run.line));
                    let m = mode.sides(e.margin);
                    let mut whole = [Some(run.line); 2];
                    whole[1 - l] = self.base_for(run, id);
                    let mut rooms = [Room::Most; 2];
                    rooms[l] = Room::Is((run.line - m.along()).max(0.0));
                    let mut ask = Ask {
                        known: [None; 2],
                        room: rooms,
                        whole,
                        own: true,
                        lift: 0.0,
                        loose: false,
                    };
                    if self.lies_across(id, mode) {
                        self.turn(id, 1 - l, &e, &mut ask);
                    }
                    let got = self.by_itself(id, ask);
                    let mut width = got.size[l] + m.along();
                    // A tall inline box can meet a sloped float farther
                    // down than the line's initial font strut.
                    let height = got.size[1 - l] + m.across();
                    let (from, to) = if height > strut && run.floats.reaches(run.top + y) {
                        let edges = run.free(y, height);
                        room = room.min(edges.1 - edges.0 - indent);
                        edges
                    } else {
                        (from, to)
                    };
                    let ruby = self.ruby_of(id);
                    let over = match self.node(id).look.ruby_overhang {
                        _ if ruby.is_none() => [0.0; 2],
                        RubyOverhang::Auto => self.overhang(id, l, &line, &items[i + 1..]),
                        RubyOverhang::None => [0.0; 2],
                        RubyOverhang::Spaces => {
                            let right = line.x + indent + width;
                            let mut amount =
                                self.space_overhang(id, l, items, i, &line.tabs, right);
                            if !line.solid {
                                amount[0] = 0.0;
                            }
                            amount
                        }
                    };
                    width -= over[0] + over[1];
                    // Lines end between annotated words and others as if there
                    // were no small text.
                    let letters = ruby.map(|r| self.letters_around(r.1));
                    let before = line.last_letters(self);
                    let may_end = match letters {
                        Some((Some(first), _)) if before[1].is_some() => {
                            let look = self.node(id).look.clone();
                            text::may_split(&look, before, first)
                        }
                        _ => !text::keeps(before[1]),
                    };
                    if wraps && line.solid && !line.parts.is_empty() && may_end {
                        // The start of a box stays with the first thing in it,
                        // so the line may end only before that box.
                        let opens = match i.checked_sub(1).map(|n| &items[n]) {
                            Some(&Item::Open(up)) => self.has_side(up, 0),
                            _ => false,
                        };
                        chance = match opens {
                            true => [chance, after].into_iter().flatten().max_by_key(|c| c.item),
                            false => Some(here(&line, i)),
                        };
                    }
                    if line.x + width > room + SLACK {
                        if let Some(c) = chance.filter(|c| c.solid) {
                            take_back(&mut line, c, &mut i, &mut cut);
                            end!(false);
                            continue;
                        }
                        if !line.solid && run.floats.reaches(run.top + y) {
                            let next = run.under_next(y);
                            if let Some(next) = next.filter(|_| to - from < run.line) {
                                below = Some(next);
                                continue;
                            }
                        }
                    }
                    let moved = self.moved(id, whole);
                    let p = &mut self.node_mut(id).place;
                    p.margin = e.margin;
                    p.moved = moved;
                    line.parts.push(Part {
                        inside: line.inside(),
                        at: line.place(i, 0),
                        level: 0,
                        id,
                        x: line.x,
                        width,
                        what: What::Atom { got, over },
                    });
                    line.x += width;
                    line.solid = true;
                    line.over = over[1];
                    line.annotated = letters.map_or([None; 2], |l| l.1);
                    let is_said = line.annotated[1].is_some();
                    if is_said {
                        line.wraps = wraps;
                        after = Some(here(&line, i + 1));
                    }
                    if wraps && !(is_said && self.is_text_next(&items[i + 1..])) {
                        chance = Some(here(&line, i + 1));
                    }
                }
                Item::Float(id) => {
                    if i >= done_until {
                        done_until = i + 1;
                        let width = self.float_width(run, id);
                        let used = line.x - line.loose();
                        // Lines already begun make room only for what fits.
                        if later.is_empty() && (!line.solid || used + width <= room + SLACK) {
                            self.float(run, id, high);
                        } else {
                            later.push((i, id));
                        }
                    }
                }
                Item::Out(id) => {
                    line.stood.push((id, i, line.x, line.solid));
                    // Where the line may end before it, it may end after it too.
                    if let Some(c) = chance.as_mut().filter(|c| c.item == i && c.cut == 0) {
                        c.item = i + 1;
                    }
                }
                Item::Break(id) => {
                    line.parts.push(Part {
                        inside: line.inside(),
                        at: line.place(i, 0),
                        level: 0,
                        id,
                        x: line.x,
                        width: 0.0,
                        what: What::Mark,
                    });
                    line.solid = true;
                    i += 1;
                    end!(true);
                    let look = self.node(id).look.clone();
                    if look.clear.left || look.clear.right {
                        if let Some(y) = run.floats.below(look.clear) {
                            run.mixed = true;
                            run.y = run.y.max(y - run.top);
                        }
                    }
                    continue;
                }
                Item::MayBreak => chance = Some(here(&line, i + 1)),
                Item::Block(id) => {
                    end!(true);
                    self.block_in_page(run, id);
                    self.begin_lines(run.owner, id);
                    // The boxes it stands in take it along.
                    let mut whole = [Some(run.line); 2];
                    whole[run.mode.block()] = run.base;
                    let mut up = line.inside();
                    while let Some(b) = up {
                        let more = self.moved(line.boxes[b].id, whole);
                        let p = &mut self.node_mut(id).place;
                        p.moved = [p.moved[0] + more[0], p.moved[1] + more[1]];
                        up = line.boxes[b].parent;
                    }
                }
            }
            i += 1;
        }
        let _ = chance;
        self.finish(run, &mut line, indent, true, below);
        // Whatever took up room keeps the margins around it apart.
        for (_, f) in later {
            let y = run.next_y();
            self.float(run, f, y);
        }
    }
    /// By how much what must stay on the line with a word makes that shorter
    /// again: boxes may end right after it with a margin that is less than
    /// nothing. Never more than nothing.
    fn taken_back(&mut self, run: &Run, word: (Id, u32), items: &[Item]) -> f32 {
        /// Further on nobody looks for such a margin.
        const NEAR: usize = 32;
        let mut last = word;
        let mut sum = 0.0;
        for item in items.iter().take(NEAR) {
            match *item {
                Item::Close(id) => {
                    let e = self.edges(id, Some(run.line));
                    sum += run.mode.sides(e.inner()).end + run.mode.sides(e.margin).end;
                }
                Item::Text(id, at) => {
                    let piece = self.pieces(id)[at as usize];
                    let parts = match at {
                        0 => self.parts_before(self.letters_before(last.0, last.1), id),
                        _ => piece.splits,
                    };
                    if parts || piece.kind != Piece_::Word {
                        break;
                    }
                    sum += piece.width;
                    last = (id, piece.to);
                }
                _ => break,
            }
        }
        sum.min(0.0)
    }
    /// How much nearer the first letter of a text draws to the last one of the
    /// text before, when both are in the same font. Only when nothing but the
    /// ends of boxes without any room is between them.
    pub(crate) fn nearness(&self, last: (Id, u32), id: Id) -> f32 {
        let (a, b) = (&self.node(last.0).look.font, &self.node(id).look.font);
        let more = match a.apart().is_any() && b.apart().is_any() {
            true => self.apart(last, id, a, b),
            false => 0.0,
        };
        let is_same = Rc::ptr_eq(a, b) || a == b;
        if !is_same && a.keeps_halves() == b.keeps_halves() {
            return more;
        }
        let blank = |c: char| match matches!(c, ' ' | '\t' | '\n' | '\r') {
            true => ' ',
            false => c,
        };
        let before = self.letters_before(last.0, last.1)[1].map(blank);
        let start = self.node(id).taken;
        let (Some(x), Some(c)) = (before, self.letter_at(id, start).map(blank)) else {
            return 0.0;
        };
        if more > 0.0 {
            return more;
        }
        if x == ' ' && c == ' ' {
            return 0.0;
        }
        let font = match is_same {
            true => b,
            false => match gives_way(x, c, a, b) {
                Some(font) => font,
                None => return 0.0,
            },
        };
        let both: String = [x, c].iter().collect();
        let (first, second) = both.split_at(x.len_utf8());
        let of = |t: &str| self.fonts.width(font, t);
        of(&both) - of(first) - of(second)
    }
    /// The room between the last letter of a text up to there and the first
    /// one of another, where one of them is of Chinese or Japanese and the
    /// other is not.
    fn apart(&self, last: (Id, u32), id: Id, a: &Font, b: &Font) -> f32 {
        let Kind::Text(t) = &self.node(last.0).kind else {
            return 0.0;
        };
        let before = t.get(..last.1 as usize).and_then(text::last_letter);
        let after = self.letter_at(id, self.node(id).taken);
        match (before, after) {
            (Some(x), Some(y)) if text::stand_apart(b.apart(), x, y) => {
                // It is a share of the letter that is as wide as it is high.
                let size = if text::is_wide(x) { a.size } else { b.size };
                size * text::APART
            }
            _ => 0.0,
        }
    }
    /// Whether the last thing on a line is right before what comes after some
    /// items: only the ends of boxes that take no room may be between.
    fn is_right_after(&mut self, line: &Line, items: &[Item]) -> bool {
        let Some(last) = line.parts.last().map(|p| p.id) else {
            return false;
        };
        for item in items.iter().rev() {
            match *item {
                Item::Text(id, _) => return id == last,
                Item::Open(id) if self.has_side(id, 0) => return false,
                Item::Close(id) if self.has_side(id, 1) => return false,
                Item::Open(_) | Item::Close(_) => {}
                _ => return false,
            }
        }
        false
    }
    /// Whether a box within a line takes room at its start or its end.
    pub(crate) fn has_side(&mut self, id: Id, end: usize) -> bool {
        let mode = self.node(id).look.mode;
        let e = self.edges(id, None);
        let (m, inner) = (mode.sides(e.margin), mode.sides(e.inner()));
        let room = match end {
            0 => [m.start, inner.start],
            _ => [m.end, inner.end],
        };
        room != [0.0; 2]
    }
    /// Whether nothing but white space comes there.
    fn is_end(&mut self, items: &[Item]) -> bool {
        items.iter().all(|i| match *i {
            Item::Text(id, at) => self.pieces(id)[at as usize].kind == Piece_::Space,
            _ => false,
        })
    }
    /// Whether only the ends of boxes come there, and white space.
    fn is_closing(&mut self, items: &[Item]) -> bool {
        items.iter().all(|i| match *i {
            Item::Text(id, at) => self.pieces(id)[at as usize].kind == Piece_::Space,
            Item::Close(_) => true,
            _ => false,
        })
    }
    fn float_width(&mut self, run: &Run, id: Id) -> f32 {
        let l = run.mode.line();
        let e = self.edges_first(id, Some(run.line));
        let m = run.mode.sides(e.margin).along();
        let mut whole = [Some(run.line); 2];
        whole[1 - l] = self.base_for(run, id);
        let mut room = [Room::Most; 2];
        room[l] = Room::Is((run.line - m).max(0.0));
        let mut ask = Ask {
            known: [None; 2],
            room,
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        if self.lies_across(id, run.mode) {
            self.turn(id, 1 - l, &e, &mut ask);
        }
        self.by_itself(id, ask).size[l] + m
    }
    pub(crate) fn width_of(&self, id: Id, from: u32, to: u32) -> f32 {
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else { return 0.0 };
        text::width(&*self.fonts, &n.look.font, &t[from as usize..to as usize])
    }
    fn width_within(&self, id: Id, from: u32, to: u32, room: f32) -> Option<f32> {
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else {
            return Some(0.0);
        };
        let t = &t[from as usize..to as usize];
        text::width_within(&*self.fonts, &n.look.font, t, room)
    }
    pub(crate) fn cut_of(&self, id: Id, from: u32, to: u32, room: f32) -> (u32, f32) {
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else {
            return (0, 0.0);
        };
        let (at, w) = text::cut(
            &*self.fonts,
            &n.look.font,
            &t[from as usize..to as usize],
            room,
        );
        (at as u32, w)
    }

    /// The sides of a box at which its lines begin and end, if each of them
    /// has its own.
    fn cloned(&self, id: Id, mode: crate::style::Mode) -> (f32, f32) {
        let n = self.node(id);
        if !n.look.clones {
            return (0.0, 0.0);
        }
        let e = Edges {
            padding: n.place.padding,
            border: n.place.border,
            ..Edges::default()
        };
        let sides = mode.sides(e.inner());
        (sides.start, sides.end)
    }
    /// Puts what is on a line where it goes, and moves on below it.
    fn finish(
        &mut self,
        run: &mut Run,
        line: &mut Line,
        indent: f32,
        is_last: bool,
        below: Option<f32>,
    ) {
        let owner = self.node(run.owner).look.clone();
        let y = below.unwrap_or_else(|| run.next_y());
        // Small text does not go over the end of a line.
        if let Some(Part {
            what: What::Atom { over, .. },
            x,
            width,
            ..
        }) = line.parts.last_mut()
        {
            let more = std::mem::take(&mut over[1]);
            if more > 0.0 {
                let end = *x + *width;
                *width += more;
                line.x += more;
                for b in &mut line.boxes {
                    if b.closed.is_some() && b.end >= end - SLACK {
                        b.end += more;
                    }
                }
            }
        }
        // One that ends within a word says so.
        let hyphen = line.parts.len().wrapping_sub(1);
        let hyphen = match line.parts.last().copied() {
            Some(p)
                if line.is_parted || (!is_last && line.last_letters(self)[1] == Some('\u{ad}')) =>
            {
                let w = text::hyphen(&*self.fonts, &self.node(p.id).look);
                line.parts[hyphen].width += w;
                line.x += w;
                for b in &mut line.boxes {
                    if b.closed.is_some() && b.end >= p.x + p.width - SLACK {
                        b.end += w;
                    }
                }
                Some(hyphen)
            }
            _ => None,
        };
        // White space at the end is as if it were not there, before what ends
        // the line as well.
        let mut end = line.x;
        for i in (0..line.parts.len()).rev() {
            let p = line.parts[i];
            match p.what {
                What::Space { goes: true, .. } => {}
                What::Mark => continue,
                _ => break,
            }
            let w = std::mem::take(&mut line.parts[i].width);
            end -= w;
            for q in &mut line.parts[i + 1..] {
                q.x -= w;
            }
            for b in &mut line.boxes {
                if b.closed.is_some() && b.end >= p.x + w - SLACK {
                    b.end -= w;
                }
                if b.start >= p.x + w - SLACK {
                    b.start -= w;
                }
            }
        }
        // What stands beyond the end of the line without counting. Where no
        // other line follows it, what has room does count.
        let [mut hangs, some] = match owner.ruby_base {
            // The words that small text stands above go on with those after
            // them, and no line ends there.
            true => [0.0; 2],
            false => self.hanging(line),
        };
        let free = run.free(y, text::line_height(&*self.fonts, &owner));
        let beyond = (end - hangs - (free.1 - free.0 - indent)).max(0.0);
        hangs += if is_last { some.min(beyond) } else { some };
        if beyond > SLACK && hangs == 0.0 && !owner.ruby_base {
            let last = line.parts.last();
            let half = last.map_or(0.0, |p| match p.what {
                What::Text { to, .. } => self.half_at_end(p.id, to),
                _ => 0.0,
            });
            // It gives way only where all the rest has room then.
            if beyond <= half + SLACK {
                hangs = half;
            }
        }
        // The inner ones end first.
        for b in line.boxes.iter_mut().rev() {
            if b.closed.is_none() {
                end += self.cloned(b.id, run.mode).1;
                b.end = end;
            }
        }
        let align = match (is_last, owner.align_last, owner.align) {
            _ if owner.display == Display::RubyText => owner.ruby_align,
            (true, Some(a), _) => a,
            (true, None, TextAlign::Justify) => TextAlign::Start,
            (.., a) => a,
        };
        // A paragraph that goes by its own letters may begin at the other side.
        let is_turned = line
            .levels
            .as_ref()
            .is_some_and(|l| l.is_leftward(line) != run.mode.reversed);
        let align = match align {
            TextAlign::Justify if owner.justify == Justify::None => TextAlign::Start,
            a => a,
        };
        let align = match align {
            TextAlign::Start if is_turned => TextAlign::End,
            TextAlign::End if is_turned => TextAlign::Start,
            a => a,
        };
        // What is left on lines that run upwards is at the bottom.
        let is_upward = owner.font.turned() == crate::style::Turned::Upward;
        let starts_left = run.mode.reversed == (run.mode.vertical && is_upward);
        let share = match align {
            TextAlign::Start | TextAlign::Justify | TextAlign::Around | TextAlign::Between => 0.0,
            TextAlign::Left if starts_left => 0.0,
            TextAlign::Right if !starts_left => 0.0,
            TextAlign::End | TextAlign::Left | TextAlign::Right => 1.0,
            TextAlign::Center => 0.5,
        };
        if !line.solid {
            if !line.stood.is_empty() {
                let (from, to) = run.free(y, text::line_height(&*self.fonts, &owner));
                let x = from + indent + (to - from - indent).max(0.0) * share;
                for (id, ..) in std::mem::take(&mut line.stood) {
                    let p = &mut self.node_mut(id);
                    p.place.still = [if p.look.was_inline { x } else { 0.0 }, y];
                    self.stands_in_page(id, y);
                    run.placed.push(id);
                }
            }
            // Nothing is on it that anybody would see.
            let mut whole = [Some(run.line); 2];
            whole[run.mode.block()] = run.base;
            for b in &line.boxes {
                let moved = self.moved_along(b, &line.boxes, whole);
                let n = self.node_mut(b.id);
                n.place.moved = moved;
                if b.closed.is_some() && (n.parted || n.place.fragments.is_empty()) {
                    n.place.add(Fragment {
                        at: [0.0, y],
                        ..Fragment::default()
                    });
                }
            }
            return;
        }
        crate::held::grow(&mut run.ends);
        run.ends.push(Ended {
            width: end - hangs,
            room: free.1 - free.0 - indent,
            has_words: line
                .parts
                .iter()
                .any(|p| matches!(p.what, What::Space { .. }) && p.width > 0.0),
        });
        let spans = match line.levels.clone() {
            Some(l) => self.put_in_order(line, &l, run.mode, run.line),
            None => {
                let whole = |b: &Open| vec![[b.start, b.end]];
                line.boxes.iter().map(whole).collect()
            }
        };
        // How high each box stands: `shift` is how far its own line is below
        // that of the first one.
        #[derive(Clone, Copy, Default)]
        struct Stand {
            shift: f32,
            /// The box it hangs together with, if it goes to the top or the
            /// bottom of the line.
            loose: Option<(usize, bool)>,
        }
        let fonts = self.fonts.clone();
        let base = *text::metrics(&*fonts, &owner);
        let dot = self.dot;
        let half = |look: &crate::Look| {
            let (up, down) = text::around(&*fonts, look, dot);
            if look.marks == [0.0; 2] {
                return (up, down);
            }
            let m = text::metrics(&*fonts, look);
            let [over, under] = look.marks;
            (up.max(m.ascent + over), down.max(m.descent + under))
        };
        // In documents of old only boxes that have text of their own make a
        // line higher, and that goes for the block it is in too.
        // Items of lists have always been as high as their own line.
        let is_old = self.old && owner.display != Display::ListItem;
        let mut has_text = Vec::new();
        if is_old {
            has_text.resize(line.boxes.len() + 1, false);
            // White space that has gone is not text.
            let is_text = |p: &Part| match p.what {
                What::Atom { .. } => false,
                What::Space { goes, .. } => !goes || p.width > 0.0,
                _ => true,
            };
            // The end of a line counts where nothing comes before it.
            let is_within = |p: &Part, b: Option<usize>| {
                let mut up = p.inside;
                while up.is_some() && up != b {
                    up = up.and_then(|u| line.boxes[u].parent);
                }
                up == b
            };
            for (n, p) in line.parts.iter().enumerate().filter(|(_, p)| is_text(p)) {
                let is_last = matches!(p.what, What::Mark);
                if !(is_last && line.parts[..n].iter().any(|q| is_within(q, p.inside))) {
                    has_text[p.inside.map_or(0, |b| b + 1)] = true;
                }
            }
        }
        let counts = |b: Option<usize>, flow: &Flow| {
            let has_edges = b.is_some_and(|b| {
                let p = &flow.node(line.boxes[b].id).place;
                p.border.iter().chain(&p.padding).any(|x| *x != 0.0)
            });
            !is_old || has_edges || has_text[b.map_or(0, |b| b + 1)]
        };
        let mut groups: Vec<(f32, f32)> = vec![match counts(None, self) {
            true => half(&owner),
            false => (0.0, 0.0),
        }];
        let mut stands: Vec<Stand> = Vec::with_capacity(line.boxes.len());
        let place = |stands: &[Stand],
                     groups: &mut Vec<(f32, f32)>,
                     inside: Option<&crate::Look>,
                     parent: Option<usize>,
                     look: &crate::Look,
                     (up, down): (f32, f32),
                     flow: &Flow| {
            let outer = parent.map_or(Stand::default(), |p| stands[p]);
            let outer_look = inside.unwrap_or(&owner);
            let om = match inside {
                Some(l) => *text::metrics(&*fonts, l),
                None => base,
            };
            let mut s = outer;
            let by = match look.vertical_align {
                VerticalAlign::Baseline => 0.0,
                VerticalAlign::Sub => outer_look.font.size / 5.0 + dot,
                VerticalAlign::Super => -(outer_look.font.size / 3.0 + dot),
                VerticalAlign::Middle => -om.x_height / 2.0 + (up - down) / 2.0,
                VerticalAlign::MiddleOnLine => (up - down) / 2.0,
                VerticalAlign::TextTop => up - om.ascent,
                VerticalAlign::TextBottom => om.descent - down,
                VerticalAlign::Raise(l) => {
                    let whole = text::line_height(&*fonts, look);
                    -flow.len(l, Some(whole)).unwrap_or(0.0)
                }
                v @ (VerticalAlign::Top | VerticalAlign::Bottom) => {
                    groups.push((up, down));
                    return Stand {
                        shift: 0.0,
                        loose: Some((groups.len() - 1, v == VerticalAlign::Bottom)),
                    };
                }
            };
            s.shift += by;
            let g = &mut groups[s.loose.map_or(0, |l| l.0)];
            g.0 = g.0.max(up - s.shift);
            g.1 = g.1.max(down + s.shift);
            s
        };
        for (i, b) in line.boxes.iter().enumerate() {
            let look = self.node(b.id).look.clone();
            let inside = b.parent.map(|p| self.node(line.boxes[p].id).look.clone());
            let s = place(
                &stands,
                &mut groups,
                inside.as_deref(),
                b.parent,
                &look,
                match counts(Some(i), self) {
                    true => half(&look),
                    false => (0.0, 0.0),
                },
                self,
            );
            stands.push(s);
        }
        let b = run.mode.block();
        // Lines may follow each other towards their upper sides.
        let from_below = run.mode.vertical
            && !run.mode.from_right
            && owner.font.turned() != crate::style::Turned::Upward;
        let mut atoms: Vec<(usize, Stand, f32)> = Vec::new();
        for (i, p) in line.parts.iter().enumerate() {
            let What::Atom { got, .. } = p.what else {
                continue;
            };
            let n = self.node(p.id);
            let look = n.look.clone();
            let mut m = run.mode.sides(n.place.margin);
            let height = got.size[b];
            let [mut first, mut last] = self.lines_from(p.id, &got, run.mode);
            let rare = n.rare.as_ref();
            if rare.is_some_and(|r| r.lineless[0] && r.has_one_row) {
                // A table with one row and no line in it is like an empty box.
                // Among several the first one still says where it stands.
                (first, last) = (None, None);
            }
            if from_below {
                std::mem::swap(&mut m.before, &mut m.after);
                [first, last] = [first, last].map(|y| y.map(|y| height - y));
            }
            // An empty one, one that cuts off what is in it and a picture all
            // stand on the line with their lower edge.
            let last = match look.display {
                _ if matches!(n.kind, Kind::Replaced(_)) => last,
                _ if look.baseline == Baseline::First => first.or(last),
                _ if look.baseline == Baseline::Last => last.or(first),
                Display::InlineBlock if look.stands == Stands::Middle => {
                    // With nothing in it, it stands on the edge of its inside.
                    let p = &n.place;
                    last.or(Some(height - p.border[2] - p.padding[2]))
                }
                Display::InlineBlock if !shows_all(look.overflow) => None,
                Display::InlineBlock => last,
                _ => first.or(last),
            };
            let (up, down) = match last {
                Some(base) => (base + m.before, height - base + m.after),
                None => {
                    let below = (height + m.across()) * crate::tracks::made_below(&owner);
                    (height + m.across() - below, below)
                }
            };
            let inside = p.inside.map(|x| self.node(line.boxes[x].id).look.clone());
            let s = place(
                &stands,
                &mut groups,
                inside.as_deref(),
                p.inside,
                &look,
                (up, down),
                self,
            );
            atoms.push((i, s, up));
        }
        // Letters that come from another font make a line higher that nothing
        // is said about.
        for p in &line.parts {
            let What::Text { from, to } = p.what else {
                continue;
            };
            let Kind::Text(text) = &self.node(p.id).kind else {
                continue;
            };
            let Some(text) = text.get(from as usize..to as usize) else {
                continue;
            };
            let look = &self.node(p.id).look;
            // An element that has no box itself may give its text a font that
            // nothing around it has. The words below small text are as near to
            // that as they can be, whatever their own lines are like.
            let around = match p.inside {
                Some(b) => &self.node(line.boxes[b].id).look,
                None => &owner,
            };
            let is_same = Rc::ptr_eq(&look.font, &around.font) || look.font == around.font;
            let is_near = p.inside.is_none() && owner.ruby_base;
            if !is_near && (!is_same || look.line_height != around.line_height) {
                let (up, down) = half(look);
                let s = p.inside.map_or(Stand::default(), |b| stands[b]);
                let g = &mut groups[s.loose.map_or(0, |l| l.0)];
                g.0 = g.0.max(up - s.shift);
                g.1 = g.1.max(down + s.shift);
            }
            // Small text and what it stands above are as near as they can.
            let is_above = owner.display == Display::RubyText || owner.ruby_base;
            if text.is_ascii() || look.line_height.is_some() || is_above {
                continue;
            }
            if let Some((mut up, mut down)) = fonts.borrowed(&look.font, text) {
                if look.mode.vertical {
                    up = (up + down) / 2.0;
                    down = up;
                }
                let s = p.inside.map_or(Stand::default(), |b| stands[b]);
                let g = &mut groups[s.loose.map_or(0, |l| l.0)];
                g.0 = g.0.max(up - s.shift);
                g.1 = g.1.max(down + s.shift);
            }
        }
        let (mut up, mut down) = groups[0];
        let mut is_bottom = vec![false; groups.len()];
        for s in stands.iter().chain(atoms.iter().map(|a| &a.1)) {
            if let Some((g, true)) = s.loose {
                is_bottom[g] = true;
            }
        }
        for (i, g) in groups.iter().enumerate().skip(1) {
            let height = g.0 + g.1;
            if height > up + down {
                match is_bottom[i] {
                    true => up = height - down,
                    false => down = height - up,
                }
            }
        }
        let height = up + down;
        let y = self.line_in_page(y, height, below.is_some());
        // From how far below the upper side of the line something is to how far
        // it is from where the line begins, which may be its lower side.
        let across = |top: f32, size: f32| match from_below {
            true => 2.0 * y + height - top - size,
            false => top,
        };
        let (from, to) = run.free(y, height);
        let stand_y = |s: &Stand| {
            y + s.shift
                + match s.loose {
                    None => up,
                    Some((g, false)) => groups[g].0,
                    Some((g, true)) => height - groups[g].1,
                }
        };

        // Along the line.
        let left = (to - from - indent - (end - hangs)).max(0.0);
        let mut stretch = 0.0;
        // Spaces that keep words together get wider too.
        let mut gaps: Vec<f32> = Vec::new();
        // Room between letters of scripts without spaces, by where the second
        // one begins.
        let mut between: Vec<f32> = Vec::new();
        let by_letter = align == TextAlign::Justify && owner.justify == Justify::Letters;
        if by_letter {
            // Room goes between all signs, whatever they are.
            for p in &line.parts {
                let (from, to) = match p.what {
                    What::Text { from, to } => (from, to),
                    What::Space { .. } if p.width > 0.0 => (0, 0),
                    _ => continue,
                };
                between.push(p.x);
                let Kind::Text(t) = &self.node(p.id).kind else {
                    continue;
                };
                let t = &t[from as usize..to as usize];
                let mut at = 0;
                while at < t.len() {
                    at += crate::clusters::end(&t[at..]).max(1);
                    if at < t.len() {
                        between.push(p.x + self.width_of(p.id, from, from + at as u32));
                    }
                }
            }
            between.sort_by(f32::total_cmp);
            // There is none before the first.
            between = between.split_off(1.min(between.len()));
        } else if matches!(
            align,
            TextAlign::Justify | TextAlign::Around | TextAlign::Between
        ) {
            let mut before = None;
            for p in &line.parts {
                if let (What::Text { from, to }, Kind::Text(t)) = (p.what, &self.node(p.id).kind) {
                    // Signs that only say which way letters go are none.
                    let t = t.get(from as usize..to as usize).unwrap_or_default();
                    let mut seen = t.chars().filter(|c| !text::is_way(*c));
                    if let Some(b) = seen.next() {
                        let last = seen.next_back().unwrap_or(b);
                        let by_word = owner.justify == Justify::Words;
                        let is_wide = |a: char| text::is_wide(a) || text::is_wide(b);
                        if !by_word && before.replace(last).is_some_and(is_wide) {
                            between.push(p.x);
                        }
                        if let Some(at) = text::gap_at_end(t).filter(|_| !by_word) {
                            let at = from + at as u32;
                            between.push(p.x + self.width_of(p.id, from, at));
                        }
                    }
                } else {
                    before = None;
                }
                match p.what {
                    // Each of those that are kept gets wider for itself.
                    What::Space {
                        from,
                        to,
                        goes: false,
                    } if p.width > 0.0 && !self.is_tab(p.id, from) => {
                        let one = p.width / to.saturating_sub(from).max(1) as f32;
                        gaps.extend((0..to.saturating_sub(from)).map(|n| p.x + one * n as f32));
                    }
                    What::Space { .. } if p.width > 0.0 => gaps.push(p.x),
                    What::Text { from, to } => {
                        let Kind::Text(t) = &self.node(p.id).kind else {
                            continue;
                        };
                        let t = &t[from as usize..to as usize];
                        for (at, _) in t.match_indices('\u{a0}') {
                            gaps.push(p.x + self.width_of(p.id, from, from + at as u32));
                        }
                    }
                    _ => {}
                }
            }
        }
        // What stands beyond the end gets no wider.
        if hangs > 0.0 {
            let counts = |x: &f32| match is_turned {
                true => *x >= hangs - SLACK,
                false => *x < end - hangs - SLACK,
            };
            gaps.retain(counts);
            between.retain(counts);
        }
        let offset = left * share - if is_turned { hangs } else { 0.0 }
            + match align {
                TextAlign::Justify if gaps.len() + between.len() > 0 => {
                    stretch = left / (gaps.len() + between.len()) as f32;
                    0.0
                }
                TextAlign::Around => {
                    stretch = left / (gaps.len() + between.len() + 1) as f32;
                    stretch / 2.0
                }
                TextAlign::Between if gaps.len() + between.len() > 0 => {
                    stretch = left / (gaps.len() + between.len()) as f32;
                    0.0
                }
                TextAlign::Between => left / 2.0,
                _ => 0.0,
            };
        // They are in the order of the text, which may not be that of the line.
        gaps.sort_by(f32::total_cmp);
        between.sort_by(f32::total_cmp);
        // A margin that draws what follows nearer moves nothing before it.
        let is_kept = |p: &&Part| !matches!(p.what, What::Space { goes: true, .. });
        let last = line.parts.iter().rev().find(is_kept);
        let stops = last.map_or(end, |p| end.max(p.x + p.width));
        // Where something stands that begins, or ends, so far along the line.
        let at = |x: f32, begins: bool| {
            let mut before = gaps.partition_point(|&g| g < x - SLACK);
            let own = if begins { SLACK } else { -SLACK };
            before += between.partition_point(|&g| g < x + own);
            from + indent + offset + x + stretch * before as f32
        };
        for (id, _, x, solid) in std::mem::take(&mut line.stood) {
            let p = &mut self.node_mut(id);
            p.place.still = match p.look.was_inline {
                // White space before it would have gone at the end.
                true => [at(x.min(stops), true), y],
                // A block would have begun a line of its own.
                false if solid => [0.0, y + height],
                false => [0.0, y],
            };
            let y = p.place.still[1];
            self.stands_in_page(id, y);
            run.placed.push(id);
        }
        // Where the white space begins that nobody has to scroll to.
        let edge = match hangs > 0.0 && !is_turned {
            true => at(end - hangs, false),
            false => f32::INFINITY,
        };
        let mut whole = [Some(run.line); 2];
        whole[b] = run.base;
        // Boxes with the break in them that ends the line.
        let mut broken = vec![false; line.boxes.len()];
        let end = line.parts.last().filter(|p| matches!(p.what, What::Mark));
        let mut around = end.and_then(|p| p.inside);
        while let Some(b) = around {
            broken[b] = true;
            around = line.boxes[b].parent;
        }
        // A thousand of them in each other over a thousand lines would be a
        // million places to keep. Those that so many others go on through as well
        // have one where they begin and one where they end.
        let goes_through = |o: &Open| o.opened.is_none() && o.closed.is_none();
        let through = line.boxes.iter().filter(|o| goes_through(o)).count();
        let kept = match self.through < ALL_THROUGH {
            true => through.min(THROUGH),
            false => 0,
        };
        self.through += kept;
        let mut left_out = through - kept;
        for (i, ((o, s), spans)) in line.boxes.iter().zip(&stands).zip(&spans).enumerate() {
            let look = self.node(o.id).look.clone();
            let mut m = *text::metrics(&*fonts, &look);
            if look.trim != [None; 2] && !run.mode.vertical {
                if let Some(e) = look.trim[0] {
                    m.ascent = self.edge_above(&look, e);
                }
                if look.trim[1].is_some_and(|e| e != Edge::Letters) {
                    m.descent = 0.0;
                }
            }
            let moved = self.moved_along(o, &line.boxes, whole);
            let n = self.node_mut(o.id);
            let e = Edges {
                padding: n.place.padding,
                border: n.place.border,
                ..Edges::default()
            };
            let inner = run.mode.sides(e.inner());
            n.place.moved = moved;
            if left_out > 0 && goes_through(o) {
                left_out -= 1;
                if !n.place.fragments.is_empty() {
                    continue;
                }
            }
            for &[start, end] in spans {
                let (x0, x1) = (at(start, true), at(end, false));
                let mut f = Fragment::default();
                f.size[run.mode.line()] = (x1 - x0).max(0.0);
                f.size[b] = m.ascent + m.descent + inner.across();
                let above = m.ascent
                    + if from_below {
                        inner.after
                    } else {
                        inner.before
                    };
                f.at = [x0, across(stand_y(s) - above, f.size[b])];
                f.base = f.at[1] + above;
                // One that only begins or ends here shows nothing of itself,
                // unless what goes between that and the rest of it is a block,
                // or a break.
                let goes_on = !n.parted
                    && !broken[i]
                    && (o.closed.is_none() || o.opened.is_none() || !n.place.fragments.is_empty());
                if goes_on && x1 - x0 < SLACK && inner.start == 0.0 && inner.end == 0.0 {
                    continue;
                }
                n.place.add(f);
            }
        }
        // The pieces of a text stay in its order wherever they stand.
        let mut by_text: Vec<&Part> = Vec::new();
        if line.levels.is_some() {
            by_text.extend(&line.parts);
            by_text.sort_by_key(|p| p.at);
        }
        let as_they_are = line.parts.iter().filter(|_| line.levels.is_none());
        for p in by_text.into_iter().chain(as_they_are) {
            let (from, to) = match p.what {
                What::Text { from, to } | What::Space { from, to, .. } => (from, to),
                What::Mark => (0, 0),
                What::Atom { .. } | What::Nothing => continue,
            };
            let look = self.node(p.id).look.clone();
            let m = *text::metrics(&*fonts, &look);
            let s = p.inside.map_or(Stand::default(), |i| stands[i]);
            let moved = p
                .inside
                .map_or([0.0; 2], |i| self.node(line.boxes[i].id).place.moved);
            let (x0, x1) = (at(p.x, true), at(p.x + p.width, false));
            let y = across(stand_y(&s) - m.ascent, m.ascent + m.descent);
            let l = run.mode.line();
            let n = self.node_mut(p.id);
            n.place.moved = moved;
            let kind = &n.kind;
            let is_tab = |at: u32| match kind {
                Kind::Text(t) if !look.space.collapse => {
                    t.as_bytes().get(at as usize) == Some(&b'\t')
                }
                _ => false,
            };
            let leftward = p.level % 2 == 1;
            let end = match hyphen {
                Some(n) if line.parts[n].id == p.id && line.parts[n].at == p.at => End::Hyphen,
                _ => End::None,
            };
            // White space that has gone would stand before the words when they
            // are drawn, and move them.
            if leftward && p.width == 0.0 && matches!(p.what, What::Space { goes: true, .. }) {
                continue;
            }
            // Words that stand side by side make one piece.
            if let Some(f) = n.place.fragments.last_mut() {
                let right = f.at[0] + f.size[l];
                let goes_on = f.at[1] == y
                    && f.to == from
                    && f.leftward == leftward
                    && !is_tab(from)
                    && !is_tab(f.from);
                if goes_on && (right - x0).abs() < 0.05 {
                    f.size[l] = x1 - f.at[0];
                    f.hangs = (x1 - edge).max(0.0);
                    f.to = to;
                    f.end = end;
                    continue;
                }
                if goes_on && (x1 - f.at[0]).abs() < 0.05 {
                    f.size[l] = right - x0;
                    f.at[0] = x0;
                    f.to = to;
                    f.end = end;
                    continue;
                }
            }
            let mut size = [0.0; 2];
            size[l] = x1 - x0;
            size[b] = m.ascent + m.descent;
            n.place.add(Fragment {
                at: [x0, y],
                size,
                from,
                to,
                base: y + m.ascent,
                stretch,
                by_letter,
                leftward,
                end,
                hangs: (x1 - edge).max(0.0),
            });
        }
        for (i, s, above) in atoms {
            let p = line.parts[i];
            let m = run.mode.sides(self.node(p.id).place.margin);
            let mut over = match p.what {
                What::Atom { over, .. } => over,
                _ => [0.0; 2],
            };
            if line.levels.is_some() && (p.level % 2 == 1) != run.mode.reversed {
                over.reverse();
            }
            let x = at(p.x, true) - over[0] + m.start;
            let high = self.node(p.id).place.size[b];
            let before = if from_below { m.after } else { m.before };
            let top = across(stand_y(&s) - above + before, high);
            let moved = p
                .inside
                .map_or([0.0; 2], |i| self.node(line.boxes[i].id).place.moved);
            let place = &mut self.node_mut(p.id).place;
            place.at = [x, top];
            place.moved = [place.moved[0] + moved[0], place.moved[1] + moved[1]];
            run.placed.push(p.id);
        }
        let stands_at = y + if from_below { down } else { up };
        run.first = run.first.or(Some(stands_at));
        run.last = Some(stands_at);
        run.y = y + height;
        run.lined = run.y;
        run.strut = Strut::default();
        run.lead = false;
    }
}
/// The font of the one of two signs that gives up half of its room, where only
/// one of the two is to keep it and nothing else about their fonts differs.
fn gives_way<'a>(x: char, y: char, a: &'a Font, b: &'a Font) -> Option<&'a Font> {
    if !text::draw_near(x, y) {
        return None;
    }
    let (own, other) = match text::is_first_nearer(x, y) {
        true => (a, b),
        false => (b, a),
    };
    if own.keeps_halves() {
        return None;
    }
    let mut plain = other.clone();
    if let Some(d) = &mut plain.details {
        Rc::make_mut(d).keeps_halves = false;
        if **d == Default::default() {
            plain.details = None;
        }
    }
    (plain == *own).then_some(own)
}
