//! Columns that are filled one after the other. Where one ends decides how
//! what comes next is laid out: a box that is pushed on makes those around it
//! longer, a margin at the edge is cut off, and one place to break may be better
//! than another. So the breaks are found while the boxes are put in place.
//!
//! Heights are counted down one long column all the while, in which each column
//! begins right where the one before it ends. What has no room in one goes down
//! to the start of the next, and all around it grow with that by themselves.
//! Only afterwards the pieces go to where their columns stand.

use std::collections::HashMap;

use super::Axes;
use crate::block::Run;
use crate::floats::Floats;
use crate::lines::Stand;
use crate::style::{Display, Mode, Overflow};
use crate::{Ask, Edges, Flow, Got, Id, Kind, Len, Room};

const SLACK: f32 = 0.01;
/// No set has more columns than that.
pub(super) const COLUMNS: usize = 1000;
/// So often a break is taken back for a better one before it.
const TRIES: u32 = 2000;
/// So deep a break before the first thing in a box is looked for.
const DEEP: usize = 64;
/// So many boxes are looked at for what reaches out of one.
const DEEPEST: usize = 10_000;

/// How good a place is to end a column at, the worst first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Appeal {
    /// Nothing allows it, but what comes next has to go somewhere.
    Last,
    /// A style asks to avoid it.
    Avoid,
    /// Too few lines would stay together.
    Few,
    Good,
}
/// A place where a column may end.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Point {
    /// Right before this box, or before a line of the paragraph that begins
    /// with it.
    id: Id,
    /// 0 for the box, and one more than the number of the line else.
    line: u32,
    page: usize,
    y: f32,
    appeal: Appeal,
    /// All places are counted, so it is known which comes first.
    seq: u32,
}
/// How far it has come. Each box begins one of its own for what is in it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Spot {
    /// Where the contents of the box around begin.
    at: f32,
    /// Where the box begins that is laid out just now.
    box_at: f32,
    /// The column that was reached.
    page: usize,
    /// None is begun after this one.
    last: usize,
    /// A box around it is not to be divided.
    avoids: bool,
    /// The box around ends in the column it began in, whatever is in it.
    stays: bool,
    /// It is as high as what is in it, and nothing comes after that in the
    /// columns it is in.
    open: bool,
    /// A box around it ends in this column, however far down what is in it
    /// goes. What comes after that is not moved by it.
    ends: bool,
    /// Nothing was put into the box so far.
    first: bool,
    /// Whether what came last asks for a break after it, or for none.
    after: [bool; 2],
    /// The box went to a new column by itself.
    fresh: bool,
    /// It did so without anything between it and the end of the one before.
    slid: bool,
    /// It goes beside the rest, which does not wait for where it ends.
    aside: bool,
    /// The number of the place before the box.
    own: u32,
    /// The last column with something in it that was there before the box.
    most: usize,
    /// The first of what is on these lines, and how many there are.
    paragraph: Id,
    line: u32,
    /// The number of the first one in this column.
    begun: u32,
    /// So many are at least before a break, and after it.
    kept: [u32; 2],
    /// The last line that went to a new column, from which one, and the
    /// number of the first line there.
    broke: Option<(u32, usize, u32)>,
}
#[derive(Debug)]
pub(crate) struct Pages {
    height: f32,
    spot: Spot,
    /// Columns that end before they are full, by what comes next.
    early: Vec<Point>,
    found: Vec<Point>,
    /// Boxes in another column than the height they stand at tells.
    moved: HashMap<Id, usize>,
    /// Columns that something reaches out of which cannot be divided, and by
    /// how much. The next one is only counted from its end.
    tall: Vec<(usize, f32)>,
    /// So many of these were there from the start.
    given: usize,
    /// The last column with something in it.
    most: usize,
    /// The place to go back to.
    wanted: Option<Point>,
    /// There is something that cannot be laid out in this way.
    unfit: bool,
    tries: u32,
    seq: u32,
    /// What the set says about lines that stay together.
    kept: [u16; 2],
}
/// What there was before something is laid out that may have to begin once more.
pub(crate) struct Mark {
    stand: Stand,
    placed: usize,
    ends: usize,
    floats: Floats,
    spot: Spot,
    found: usize,
    tall: usize,
    seq: u32,
}
/// How far the columns were filled before a box is laid out that may have to
/// stand elsewhere once it is known how high it is.
#[derive(Clone, Copy)]
pub(crate) struct Here {
    spot: Spot,
    found: usize,
    tall: usize,
    seq: u32,
}
/// How a box takes the end of a column.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Goes {
    /// It is never divided.
    Whole,
    /// What is in it goes on in the next one.
    Parts,
    /// It lays out what is in it in a way of its own.
    Own,
}

impl Pages {
    pub(super) fn new(height: f32, kept: [u16; 2]) -> Pages {
        Pages {
            height,
            spot: Spot::default(),
            early: Vec::new(),
            found: Vec::new(),
            moved: HashMap::new(),
            tall: Vec::new(),
            given: 0,
            most: 0,
            wanted: None,
            unfit: false,
            tries: 0,
            seq: 0,
            kept,
        }
    }
    /// The same for columns that are there already, some of which are longer or
    /// shorter than that.
    pub(super) fn given(height: f32, kept: [u16; 2], tall: Vec<(usize, f32)>) -> Pages {
        Pages {
            given: tall.len(),
            tall,
            ..Pages::new(height, kept)
        }
    }
    /// Begins at the start again, with the breaks that are known by now.
    pub(super) fn begin(&mut self, at: f32, box_at: f32, page: usize, last: usize) {
        self.spot = Spot {
            at,
            box_at,
            page,
            last,
            first: true,
            ..Spot::default()
        };
        self.found.clear();
        self.moved.clear();
        self.tall.truncate(self.given);
        self.wanted = None;
        (self.seq, self.most) = (0, page);
    }
    /// What is laid out is a box out of the flow. Nothing comes before the first
    /// thing in it, so that stays where the box begins, and the column is as much
    /// longer as it reaches out of that.
    pub(super) fn begin_alone(&mut self) {
        (self.spot.stays, self.spot.open) = (true, true);
    }
    pub(super) fn is_unfit(&self) -> bool {
        self.unfit
    }
    pub(super) fn has_to_go_back(&self) -> bool {
        self.wanted.is_some()
    }
    /// Something goes as far as this column.
    pub(super) fn reach(&mut self, page: usize) {
        self.most = self.most.max(page);
    }
    pub(super) fn most(&self) -> usize {
        self.most
    }
    pub(super) fn moved(&self, id: Id) -> Option<usize> {
        self.moved.get(&id).copied()
    }
    /// Where a column begins.
    pub(super) fn start(&self, page: usize) -> f32 {
        let more = self.tall.iter().filter(|t| t.0 < page).map(|t| t.1);
        page as f32 * self.height + more.sum::<f32>()
    }
    /// The column that has this height.
    pub(super) fn page_of(&self, y: f32) -> usize {
        let y = y + SLACK;
        let more: f32 = self.tall.iter().map(|t| t.1.max(0.0)).sum();
        let least = ((y - more) / self.height).floor().max(0.0);
        let mut page = (least as usize).min(COLUMNS);
        while page < COLUMNS && self.start(page + 1) <= y {
            page += 1;
        }
        page
    }
    /// The column in which something ends there.
    pub(super) fn ends_in(&self, y: f32) -> usize {
        let page = self.page_of(y);
        match page > 0 && y <= self.start(page) + SLACK {
            true => page - 1,
            false => page,
        }
    }
    fn is_early(&self, id: Id, line: u32, page: usize) -> bool {
        let is_it = |p: &Point| p.id == id && p.line == line && p.page == page;
        self.early.iter().any(is_it)
    }
    /// The best place in a column, if it is better than this, and the last of
    /// those that are as good.
    fn best(&self, page: usize, than: Appeal) -> Option<Point> {
        let all = self.found.iter();
        let better = all.filter(|p| p.page == page && p.appeal > than);
        better.max_by_key(|p| (p.appeal, p.seq)).copied()
    }
    /// Ends a column before this. Breaks after it are no longer where they were.
    fn go_back(&mut self, to: Point) -> bool {
        self.tries += 1;
        if self.tries > TRIES {
            return false;
        }
        self.early.retain(|p| p.seq < to.seq);
        self.early.push(to);
        self.wanted = Some(to);
        true
    }
    /// Goes back if there is a better place than one like this.
    fn finds_better(&mut self, page: usize, than: Appeal) -> bool {
        match self.best(page, than) {
            Some(p) => self.go_back(p),
            None => false,
        }
    }
    /// Counts a place, and keeps it if a break there would gain anything.
    fn note(&mut self, id: Id, line: u32, appeal: Appeal, y: f32) {
        self.seq += 1;
        let page = self.spot.page;
        if appeal > Appeal::Last && page < self.spot.last && y - self.start(page) > SLACK {
            self.found.push(Point {
                id,
                line,
                page,
                y,
                appeal,
                seq: self.seq,
            });
        }
    }
    fn turns_back(&self) -> bool {
        self.unfit || self.wanted.is_some()
    }
    /// How good a break is before what comes next in a box.
    fn between(&self, avoid: bool) -> Appeal {
        let s = &self.spot;
        match (s.first, s.avoids || avoid || s.after[1]) {
            (true, _) => Appeal::Last,
            (_, true) => Appeal::Avoid,
            _ => Appeal::Good,
        }
    }
    /// Where a box begins that would stand at this height.
    fn begin_box(
        &mut self,
        id: Id,
        to: f32,
        [is_cleared, is_flat]: [bool; 2],
        asks: [bool; 2],
        lead: f32,
    ) -> f32 {
        let s = self.spot;
        let appeal = self.between(asks[1]);
        let mut to = to;
        (self.spot.fresh, self.spot.slid) = (false, false);
        if s.page < s.last {
            let next = self.start(s.page + 1);
            let natural = match is_flat {
                // Without any height it still has room at the very end.
                true => self.ends_in(to).max(s.page).min(s.last),
                false => self.page_of(to).min(s.last),
            };
            if !s.first && (asks[0] || s.after[0]) {
                // The margin above it belongs to the new column.
                to = next + lead;
                self.spot.fresh = true;
            } else if self.is_early(id, 0, s.page) {
                to = next;
                self.spot.fresh = true;
            } else if natural > s.page && is_cleared {
                self.spot.page = natural;
            } else if natural > s.page {
                if appeal < Appeal::Good && self.finds_better(s.page, appeal) {
                    return to;
                }
                self.spot.slid = to - next <= SLACK;
                // The rest of the margin is cut off with the column.
                to = next;
                self.spot.fresh = true;
            }
        }
        if self.spot.fresh {
            self.spot.page = s.page + 1;
            self.seq += 1;
        } else {
            self.note(id, 0, appeal, to);
        }
        (self.spot.own, self.spot.box_at) = (self.seq, to);
        self.spot.most = self.most;
        to
    }
    /// Where a line stands that is so high, and would do so at this height.
    fn put_line(&mut self, to: f32, height: f32, is_below: bool) -> f32 {
        let s = self.spot;
        let mut appeal = match s.line {
            0 => self.between(false),
            n if n - s.begun < s.kept[0] => Appeal::Few,
            _ => Appeal::Good,
        };
        if s.avoids {
            appeal = appeal.min(Appeal::Avoid);
        }
        let mut to = to;
        let mut page = s.page;
        if page < s.last {
            let next = self.start(page + 1);
            let natural = self.page_of(to).min(s.last);
            let is_asked = s.line == 0 && !s.first && s.after[0];
            let is_far = natural > page;
            let has_no_room = to + height > next + SLACK && to - self.start(page) > SLACK;
            if is_asked || self.is_early(s.paragraph, s.line + 1, page) {
                to = next;
                page += 1;
            } else if is_far && is_below {
                page = natural;
                // There may be no more room for it below the floats there.
                let next = self.start(page + 1);
                if page < s.last && to + height > next + SLACK && to - self.start(page) > SLACK {
                    to = next;
                    page += 1;
                }
            } else if is_far || has_no_room {
                if appeal < Appeal::Good && self.finds_better(page, appeal) {
                    return to;
                }
                to = next;
                page += 1;
            }
        }
        match page == s.page {
            true => self.note(s.paragraph, s.line + 1, appeal, to),
            false => self.seq += 1,
        }
        let end = self.start(page + 1);
        if page < s.last && !s.aside && to + height > end + SLACK {
            self.tall.push((page, to + height - end));
        }
        let spot = &mut self.spot;
        if page != s.page {
            if s.line > 0 {
                spot.broke = Some((s.line, s.page, s.begun));
            }
            spot.begun = s.line;
        }
        (spot.page, spot.first, spot.after) = (page, false, [false; 2]);
        spot.line += 1;
        self.most = self.most.max(page);
        to
    }
    /// Where a line would begin that is as high as a letter.
    fn line_ahead(&self, to: f32, height: f32, is_below: bool) -> f32 {
        let s = &self.spot;
        if s.page >= s.last {
            return to;
        }
        let next = self.start(s.page + 1);
        if self.page_of(to) > s.page {
            return if is_below { to } else { next };
        }
        let is_asked = s.line == 0 && !s.first && s.after[0];
        let has_no_room = to + height > next + SLACK && to - self.start(s.page) > SLACK;
        match is_asked || has_no_room || self.is_early(s.paragraph, s.line + 1, s.page) {
            true => next,
            false => to,
        }
    }
    /// Sees to it that enough lines of a paragraph are after its last break,
    /// once it is known how many there are. Those since a number are of it.
    fn end_lines(&mut self, since: u32) {
        let s = self.spot;
        let [before, after] = s.kept;
        let last = s.line.saturating_sub(after);
        for p in self.found.iter_mut().rev().take_while(|p| p.seq > since) {
            if p.id == s.paragraph && p.line > last + 1 {
                p.appeal = p.appeal.min(Appeal::Few);
            }
        }
        let Some((line, page, begun)) = s.broke else {
            return;
        };
        if s.line - line >= after {
            return;
        }
        let own = match s.avoids {
            true => Appeal::Avoid,
            false => Appeal::Few,
        };
        if self.finds_better(page, own) {
            return;
        }
        // As many as there can be, without leaving too few before the break.
        let to = last.max(begun + before);
        let is_it = |p: &&Point| p.id == s.paragraph && p.line == to + 1 && p.page == page;
        let point = self.found.iter().rev().find(is_it).copied();
        if let Some(p) = point.filter(|_| to < line) {
            self.go_back(p);
        }
    }
    /// Begins with what is in a box, and gives what there was before.
    fn enter(
        &mut self,
        id: Id,
        edges: [f32; 2],
        [known, limit]: [Option<f32>; 2],
        clips: Option<f32>,
    ) -> Spot {
        let outer = self.spot;
        let from = outer.box_at;
        let [border, before] = edges;
        let end = self.start(outer.page + 1);
        let has_room = border <= 0.0
            || outer.page >= outer.last
            || from + border <= end + SLACK
            || border > self.height
            || outer.fresh
            || from - self.start(outer.page) <= SLACK;
        if !has_room {
            // A border is not divided.
            let own = Point {
                id,
                line: 0,
                page: outer.page,
                y: from,
                appeal: Appeal::Last,
                seq: outer.own,
            };
            let to = self.best(outer.page, Appeal::Last).unwrap_or(own);
            self.go_back(to);
        }
        let mut last = outer.last;
        if let Some(limit) = clips {
            // Nothing is seen beyond where it ends, so no column begins there.
            last = last.min(self.ends_in(from + limit).max(outer.page));
        }
        let at = from + before;
        self.spot = Spot {
            at,
            box_at: at,
            page: self.ends_in(at).max(outer.page).min(last),
            last,
            avoids: outer.avoids,
            stays: match known {
                Some(h) => from + h <= end + SLACK,
                None => outer.first && outer.stays,
            },
            open: outer.open && known.is_none(),
            ends: outer.ends || limit.is_some_and(|h| from + h <= end + SLACK),
            first: true,
            aside: outer.aside,
            ..Spot::default()
        };
        outer
    }
    /// Ends with what is in a box: how far down it goes, given where the last
    /// thing ends, the margin that is open there and the padding and the border
    /// below that. They only count for a box that is as high as its contents.
    fn leave(&mut self, outer: Spot, y: f32, margin: f32, edges: Option<[f32; 2]>) -> f32 {
        let s = std::mem::replace(&mut self.spot, outer);
        let mut content = y + margin;
        if self.turns_back() || s.page >= s.last {
            return content;
        }
        let end = self.start(s.page + 1);
        if margin > 0.0 && s.at + y <= end + SLACK && s.at + content > end {
            content = (end - s.at).max(y);
        }
        let Some([padding, border]) = edges else {
            return content;
        };
        let (bottom, all) = (s.at + content, padding + border);
        let has_room = bottom + all <= end + SLACK;
        if all <= 0.0 || all > self.height || has_room || s.first {
            return content;
        }
        // They stay with the last of what is in it.
        if self.finds_better(s.page, Appeal::Last) {
            return content;
        }
        let edge = bottom + padding;
        if border > 0.0 && edge < end - SLACK && edge + border > end + SLACK {
            content += end - edge;
        }
        content
    }
}

impl Flow {
    /// Whether what is laid out now comes to nothing, as a break before it is to
    /// be another one.
    pub(crate) fn turns_back(&self) -> bool {
        self.pages.as_ref().is_some_and(|p| p.turns_back())
    }
    pub(super) fn goes(&self, id: Id, mode: Mode) -> Goes {
        let n = self.node(id);
        let look = &n.look;
        let turned = look.mode.vertical != mode.vertical
            || (mode.vertical && look.mode.from_right != mode.from_right);
        if matches!(n.kind, Kind::Replaced(_))
            || turned
            || look.ignores_contents[mode.block()]
            || look.skips_contents
            || look.clamp.is_some()
            || look.overflow.iter().any(|o| o.scrolls())
            || self.is_formula(id)
        {
            return Goes::Whole;
        }
        let has_edges = || {
            let e = self.edges(id, None);
            e.inner_along(mode.block()) != 0.0
        };
        let repeats_edges = look.clones && has_edges();
        let is_plain = matches!(
            look.display,
            Display::Block | Display::ListItem | Display::FlowRoot
        ) && look.columns.is_none()
            && look.trim == [None; 2]
            && !look
                .tracks
                .as_ref()
                .is_some_and(|t| t.align_content.is_some())
            && !repeats_edges;
        match is_plain {
            true => Goes::Parts,
            false => Goes::Own,
        }
    }
    /// Whether a break is asked for before a box or after it, and whether one is
    /// to be avoided there. The first and the last block in it say so as well.
    fn asks_break(&self, id: Id, edge: usize) -> [bool; 2] {
        let mut out = [false; 2];
        let mut id = id;
        for _ in 0..DEEP {
            let n = self.node(id);
            let look = &n.look;
            out[0] |= look.column_breaks[edge];
            out[1] |= match edge {
                0 => look.avoid_column_before,
                _ => look.avoid_column_after,
            };
            if self.goes(id, look.mode) != Goes::Parts {
                break;
            }
            let counts = |k: &&Id| {
                let look = &self.node(**k).look;
                !look.is_out() && !look.floats() && !(self.is_inline(**k) && self.is_blank(**k))
            };
            let next = match edge {
                0 => n.kids.iter().find(counts),
                _ => n.kids.iter().rev().find(counts),
            };
            match next {
                Some(&k) if !self.is_inline(k) => id = k,
                _ => break,
            }
        }
        out
    }
    /// Whether anything in a box that lays out its contents by itself asks for
    /// a break, or for none.
    fn has_breaks_within(&self, id: Id) -> bool {
        if !self.has_forced_breaks && !self.has_kept_breaks {
            return false;
        }
        let mut work = vec![id];
        while let Some(i) = work.pop() {
            let n = self.node(i);
            let look = &n.look;
            let asks = look.column_breaks != [false; 2]
                || look.avoid_column_before
                || look.avoid_column_after;
            if i != id && asks {
                return true;
            }
            if n.look.columns.is_none() {
                work.extend(n.kids.iter().copied());
            }
        }
        false
    }
    /// Whether nothing but boxes out of the flow is in a box, so that it can be
    /// divided anywhere. One that has its edges again in each column takes more
    /// room there, which only what cuts it knows.
    pub(super) fn is_bare(&self, id: Id) -> bool {
        let is_out = |&k: &Id| {
            let is_blank = self.is_inline(k) && self.is_blank(k);
            self.node(k).look.is_out() || is_blank
        };
        let n = self.node(id);
        let is_open = !n.look.clones || {
            let e = self.edges(id, None);
            e.inner_along(n.look.mode.block()) == 0.0
        };
        is_open && n.kids.iter().all(is_out)
    }

    // ---- Going back ----

    fn page_mark(&self, run: &Run) -> Option<Mark> {
        let p = self.pages.as_deref()?;
        Some(Mark {
            stand: Stand::of(run),
            placed: run.placed.len(),
            ends: run.ends.len(),
            floats: run.floats.clone(),
            spot: p.spot,
            found: p.found.len(),
            tall: p.tall.len(),
            seq: p.seq,
        })
    }
    /// Whether the break that is wanted comes after a mark. Then all is as it
    /// was there.
    fn page_back(&mut self, run: &mut Run, mark: Mark) -> bool {
        let Some(p) = self.pages.as_deref_mut() else {
            return false;
        };
        if p.unfit || self.cut || p.wanted.is_none_or(|w| w.seq <= mark.seq) {
            return false;
        }
        p.wanted = None;
        p.found.truncate(mark.found);
        p.tall.truncate(mark.tall);
        (p.seq, p.spot) = (mark.seq, mark.spot);
        mark.stand.put(run);
        run.placed.truncate(mark.placed);
        run.ends.truncate(mark.ends);
        *run.floats = mark.floats;
        true
    }
    pub(crate) fn page_here(&self) -> Option<Here> {
        self.pages.as_deref().map(|p| Here {
            spot: p.spot,
            found: p.found.len(),
            tall: p.tall.len(),
            seq: p.seq,
        })
    }
    /// Has all be as it was there, unless a break before that has to be another
    /// one in any case.
    pub(crate) fn page_again(&mut self, here: Option<Here>) {
        let (Some(p), Some(here)) = (self.pages.as_deref_mut(), here) else {
            return;
        };
        if !p.turns_back() {
            p.found.truncate(here.found);
            p.tall.truncate(here.tall);
            (p.seq, p.spot) = (here.seq, here.spot);
        }
    }
    /// Puts one block below what is there, and does so again for as long as a
    /// break before it or in it turns out to be better elsewhere.
    pub(crate) fn block_in_page(&mut self, run: &mut Run, id: Id) {
        loop {
            let mark = self.page_mark(run);
            self.block(run, id);
            let Some(mark) = mark else { return };
            if !self.page_back(run, mark) {
                return;
            }
        }
    }
    /// The same for boxes on lines.
    pub(crate) fn lines_in_page(&mut self, run: &mut Run, kids: &[Id]) {
        let Some(&first) = kids.first() else { return };
        loop {
            let mark = self.page_mark(run);
            self.begin_lines(run.owner, first);
            self.lines(run, kids);
            let Some(mark) = mark else { return };
            if let Some(p) = self.pages.as_deref_mut().filter(|p| !p.turns_back()) {
                p.end_lines(mark.seq);
            }
            if !self.page_back(run, mark) {
                return;
            }
        }
    }
    /// Lines are counted anew from here on, those of a box after what is `first`
    /// or after a block among them.
    pub(crate) fn begin_lines(&mut self, owner: Id, first: Id) {
        let own = self.node(owner).look.kept;
        let Some(p) = self.pages.as_deref_mut() else {
            return;
        };
        let around = p.kept;
        let s = &mut p.spot;
        (s.paragraph, s.line, s.begun, s.broke) = (first, 0, 0, None);
        s.kept = [0, 1].map(|i| match (own[i], around[i]) {
            (0, 0) => 2,
            (0, n) | (n, _) => u32::from(n),
        });
    }

    // ---- Lines ----

    /// Where a line is going to begin, for what floats beside it.
    pub(crate) fn line_ahead(&self, y: f32, height: f32, is_below: bool) -> f32 {
        match self.pages.as_deref() {
            Some(p) => p.line_ahead(p.spot.at + y, height, is_below) - p.spot.at,
            None => y,
        }
    }
    /// Where a line stands once it is known how high it is.
    pub(crate) fn line_in_page(&mut self, y: f32, height: f32, is_below: bool) -> f32 {
        match self.pages.as_deref_mut().filter(|p| !p.turns_back()) {
            Some(p) => p.put_line(p.spot.at + y, height, is_below) - p.spot.at,
            None => y,
        }
    }
    /// Keeps in mind the column of something without a height that stands here, or
    /// would if it were in the flow.
    pub(crate) fn stands_in_page(&mut self, id: Id, y: f32) {
        let Some(p) = self.pages.as_deref_mut() else {
            return;
        };
        let at = p.spot.at + y;
        let natural = p.page_of(at);
        // It stays at the end of a column that is full.
        let page = p.ends_in(at).max(p.spot.page).min(p.spot.last);
        match page == natural {
            true => p.moved.remove(&id),
            false => p.moved.insert(id, page),
        };
    }

    // ---- Blocks ----

    /// Where a block begins that would stand at a height among others.
    pub(crate) fn start_in_page(&mut self, run: &Run, id: Id, y: f32, is_cleared: bool) -> f32 {
        let Some(s) = self.pages.as_deref().map(|p| p.spot) else {
            return y;
        };
        if self.turns_back() {
            return y;
        }
        let asks = self.asks_break(id, 0);
        let lead = match !s.first && (asks[0] || s.after[0]) {
            true => self.own_lead(run, id).max(0.0),
            false => 0.0,
        };
        let is_flat = self.is_flat(id, run.mode);
        match self.pages.as_deref_mut() {
            Some(p) => p.begin_box(id, s.at + y, [is_cleared, is_flat], asks, lead) - s.at,
            None => y,
        }
    }
    /// Whether the style of a box alone says that it has no height.
    fn is_flat(&self, id: Id, mode: Mode) -> bool {
        let n = self.node(id);
        let look = &n.look;
        let b = mode.block();
        let is_none = |l: Len| self.len(l, None) == Some(0.0);
        (is_none(look.size[b]) || is_none(look.max[b]))
            && (look.min[b].is_auto() || is_none(look.min[b]))
            && self.edges(id, None).inner_along(b) == 0.0
    }
    /// How far down from the upper edge of a box the lowest thing in it reaches
    /// that is in the flow and can be seen.
    pub(super) fn deepest_in(&self, id: Id, mode: Mode) -> f32 {
        let b = mode.block();
        let mut deepest = 0.0f32;
        let mut work = vec![(id, 0.0)];
        for _ in 0..DEEPEST {
            let Some((at, top)) = work.pop() else { break };
            let n = self.node(at);
            let (look, size) = (&n.look, n.place.size[b]);
            deepest = deepest.max(top + size);
            let is_seen = look.overflow[b] == Overflow::Visible;
            if !is_seen || look.mode != mode || look.ignores_contents[b] || look.skips_contents {
                continue;
            }
            let axes = Axes::in_box(mode, n.place.size);
            let inner = match look.display.is_table() {
                true => self.within_table(at),
                false => self.within_block(at),
            };
            for k in inner {
                let kid = self.node(k);
                if kid.look.is_out() {
                    continue;
                }
                if self.is_in_lines(k) {
                    let line = self.around(k, b, axes);
                    for f in &kid.place.fragments {
                        deepest = deepest.max(top + line(f)[1]);
                    }
                    continue;
                }
                let p = &kid.place;
                work.push((k, top + axes.in_flow(p.at, p.moved, p.size[b])));
            }
        }
        deepest
    }
    /// A block that takes no room is not moved by the end of a column.
    pub(crate) fn hollow_in_page(&mut self, y: f32) {
        if let Some(p) = self.pages.as_deref_mut() {
            p.seq += 1;
            let s = &mut p.spot;
            (s.box_at, s.own) = (s.at + y, p.seq);
            (s.fresh, s.slid) = (false, false);
        }
    }
    /// A block went further down, below floats that leave it no room. There is
    /// something between it and what comes before then, so a column may end
    /// there even if it is the first in its box.
    pub(crate) fn lower_in_page(&mut self, id: Id, y: f32) -> f32 {
        let Some(p) = self.pages.as_deref_mut() else {
            return y;
        };
        let to = p.spot.at + y;
        if p.turns_back() || to <= p.spot.box_at + SLACK {
            return y;
        }
        let page = p.page_of(to).max(p.spot.page).min(p.spot.last);
        (p.spot.page, p.spot.box_at) = (page, to);
        (p.spot.fresh, p.spot.slid) = (false, false);
        if page < p.spot.last && p.is_early(id, 0, page) {
            let next = p.start(page + 1);
            p.seq += 1;
            (p.spot.page, p.spot.box_at, p.spot.own) = (page + 1, next, p.seq);
            p.spot.fresh = true;
            return next - p.spot.at;
        }
        let appeal = match p.spot.avoids {
            true => Appeal::Avoid,
            false => Appeal::Good,
        };
        p.note(id, 0, appeal, to);
        p.spot.own = p.seq;
        y
    }
    /// A box stands at `to` beside floats, or below them, though it could begin
    /// at `from`. If nothing floats in the rest of that column, only what went
    /// on to a later one is in its way. It begins there all the same and leaves
    /// that out further on, which this way of filling columns cannot do.
    pub(crate) fn beside_in_page(
        &mut self,
        run: &mut Run,
        id: Id,
        here: Option<Here>,
        [from, to]: [f32; 2],
    ) {
        if to <= from + SLACK || self.goes(id, run.mode) != Goes::Parts {
            return;
        }
        let (Some(p), Some(here)) = (self.pages.as_deref_mut(), here) else {
            return;
        };
        let s = here.spot;
        let left = p.start(s.page + 1) - s.at - from;
        if s.page >= s.last || left <= 2.0 * SLACK {
            return;
        }
        // A little short of the end, where those in the next column begin.
        let free = run.free(from, left - SLACK);
        if free.0 <= 0.0 && free.1 >= run.line {
            p.unfit = true;
        }
    }
    /// Lays out a box that nothing around it reaches into, if what is in it goes
    /// from column to column.
    pub(crate) fn closed_in_page(&mut self, id: Id, mode: Mode, ask: Ask) -> Option<Got> {
        let is_divided = self.pages.is_some() && self.goes(id, mode) == Goes::Parts;
        is_divided.then(|| self.by_columns(id, ask))
    }
    /// A block is laid out: how much of the column it takes.
    pub(crate) fn end_in_page(&mut self, id: Id, mode: Mode, size: f32, is_hollow: bool) -> f32 {
        if self.pages.is_none() || self.turns_back() {
            return size;
        }
        let after = self.asks_break(id, 1);
        // What is in one that lays that out by itself may be further down.
        let deepest = match self.goes(id, mode) == Goes::Own && !is_hollow {
            true => size.max(self.deepest_in(id, mode)),
            false => size,
        };
        if is_hollow {
            let before = self.asks_break(id, 0);
            let y = self
                .pages
                .as_deref()
                .map_or(0.0, |p| p.spot.box_at - p.spot.at);
            self.stands_in_page(id, y);
            if let Some(p) = self.pages.as_deref_mut() {
                let s = &mut p.spot;
                s.first = false;
                s.after[0] |= before[0] | after[0];
                s.after[1] |= after[1];
            }
            return size;
        }
        let mut goes = self.goes(id, mode);
        let look = &self.node(id).look;
        let unbroken = look.unbroken;
        // Nobody sees what is in it further down than where it ends.
        let clips = look.overflow[mode.block()] == Overflow::Clip;
        let is_own = goes == Goes::Own;
        let is_bare = is_own && self.is_bare(id);
        let has_breaks = is_own && self.has_breaks_within(id);
        let Some(p) = self.pages.as_deref_mut() else {
            return size;
        };
        let s = p.spot;
        let from = s.box_at;
        let end = p.start(s.page + 1);
        let crosses = s.page < s.last && from + size > end + SLACK;
        // Something comes before it in this column.
        let is_deep = !s.fresh && from - p.start(s.page) > SLACK;
        let mut used = size;
        let mut start = s.page;
        let mut page = s.page;
        if is_own {
            let reaches = s.page < s.last && from + deepest > end + SLACK;
            if has_breaks || (reaches && !is_bare && !(unbroken && deepest <= p.height)) {
                p.unfit = true;
                return size;
            }
            goes = match is_bare && !unbroken {
                true => Goes::Parts,
                false => Goes::Whole,
            };
        }
        match goes {
            Goes::Parts | Goes::Own => {
                if crosses && unbroken && is_deep && p.finds_better(s.page, Appeal::Avoid) {
                    return size;
                }
                page = p.ends_in(from + size).max(s.page).min(s.last);
                if s.slid && size <= SLACK {
                    // It turned out to have no height, so it had room before.
                    start = s.page.saturating_sub(1);
                    page = start;
                }
                // What reaches out of it goes beside what comes next, which
                // cannot begin anywhere among that.
                let own = p.found.partition_point(|f| f.seq <= s.own);
                let beyond = from + size + SLACK;
                if p.found[own..].iter().any(|f| f.y > beyond) {
                    p.found.retain(|f| f.seq <= s.own || f.y <= beyond);
                }
            }
            Goes::Whole if crosses => {
                let stays = s.first && s.stays;
                if is_deep && !stays {
                    let own = Point {
                        id,
                        line: 0,
                        page: s.page,
                        y: from,
                        appeal: Appeal::Last,
                        seq: s.own,
                    };
                    let to = p.best(s.page, Appeal::Last).unwrap_or(own);
                    if p.go_back(to) {
                        return size;
                    }
                }
                match (is_deep && !(stays && s.open)) || s.aside || s.ends {
                    // What comes next goes to the next column.
                    true => used = (end - from).max(0.0),
                    false => p.tall.push((s.page, from + size - end)),
                }
            }
            Goes::Whole => {
                if s.slid && size <= SLACK {
                    // Without any size it still has room at the very end.
                    start = s.page.saturating_sub(1);
                    page = start;
                }
            }
        }
        match p.page_of(from) == start {
            true => p.moved.remove(&id),
            false => p.moved.insert(id, start),
        };
        p.most = match clips {
            true => s.most.max(page),
            false => p.most.max(page),
        };
        let s = &mut p.spot;
        (s.page, s.first, s.after) = (page, false, after);
        (s.fresh, s.slid) = (false, false);
        used
    }
    /// Begins with what is in a box, given how high it is, if that is known, and
    /// how high it may be at most.
    pub(crate) fn enter_page(
        &mut self,
        id: Id,
        e: &Edges,
        known: Option<f32>,
        most: f32,
    ) -> Option<Spot> {
        let look = &self.node(id).look;
        let mode = look.mode;
        let clips = (look.overflow[mode.block()] == Overflow::Clip)
            .then(|| known.or(most.is_finite().then_some(most)))
            .flatten();
        let unbroken = look.unbroken;
        let edges = [mode.sides(e.border).before, mode.sides(e.inner()).before];
        let limit = known.unwrap_or(f32::INFINITY).min(most);
        let limit = limit.is_finite().then_some(limit);
        let p = self.pages.as_deref_mut()?;
        let outer = p.enter(id, edges, [known, limit], clips);
        p.spot.avoids |= unbroken;
        Some(outer)
    }
    /// Ends with it: how far down its contents go.
    pub(crate) fn leave_page(
        &mut self,
        outer: Option<Spot>,
        y: f32,
        margin: f32,
        edges: Option<[f32; 2]>,
    ) -> f32 {
        match (self.pages.as_deref_mut(), outer) {
            (Some(p), Some(outer)) => p.leave(outer, y, margin, edges),
            _ => y + margin,
        }
    }

    // ---- Floats ----

    /// Puts a float as high as it may go. One that has no room in its column, or
    /// is not to be divided, goes to the next without what comes after it.
    pub(crate) fn float_in_page(&mut self, run: &mut Run, id: Id, y: f32) {
        run.mixed = true;
        if run.lead {
            let mut near = run.near;
            self.add_near(id, &mut near, run.line, run.mode);
            run.near = near;
        }
        let mode = run.mode;
        let (l, b) = (mode.line(), mode.block());
        let e = self.edges(id, Some(run.line));
        let m = mode.sides(e.margin);
        let mut whole = [Some(run.line); 2];
        whole[b] = self.base_for(run, id);
        let mut room = [Room::Most; 2];
        room[l] = Room::Is((run.line - m.along()).max(0.0));
        let mut ask = Ask {
            known: [None; 2],
            room,
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        if self.lies_across(id, mode) {
            self.turn(id, b, &e, &mut ask);
        }
        let look = self.node(id).look.clone();
        let goes = self.goes(id, mode);
        let is_flat = self.is_flat(id, mode);
        let mut from = run.top + y;
        if look.clear.is_any() {
            from = run.floats.below(look.clear).map_or(from, |c| c.max(from));
        }
        let Some(outer) = self.pages.as_deref().map(|p| p.spot) else {
            return;
        };
        // From a height among the floats to one in the columns.
        let more = outer.at - run.top;
        let sides = [run.left, run.left + run.line];
        let mut guess = from;
        for turn in 0.. {
            let Some(p) = self.pages.as_deref_mut() else {
                return;
            };
            let (found, tall, seq) = (p.found.len(), p.tall.len(), p.seq + 1);
            let natural = match is_flat {
                true => p.ends_in(guess + more),
                false => p.page_of(guess + more),
            };
            let page = natural.max(outer.page).min(outer.last);
            let top = guess + more + m.before;
            let deep = guess + more - p.start(page) > SLACK;
            let end = p.start(page + 1);
            p.spot = Spot {
                box_at: top,
                page,
                avoids: false,
                stays: false,
                aside: true,
                first: false,
                after: [false; 2],
                ..outer
            };
            if deep {
                p.note(id, 0, Appeal::Good, top);
            } else {
                p.seq += 1;
                p.spot.fresh = true;
            }
            p.spot.own = seq;
            let is_early = p.is_early(id, 0, page);
            let got = match goes {
                Goes::Parts => self.by_columns(id, ask),
                _ => self.by_itself(id, ask),
            };
            let Some(p) = self.pages.as_deref_mut() else {
                return;
            };
            p.spot = outer;
            if p.unfit || self.cut {
                return;
            }
            let high = got.size[b];
            let crosses = page < outer.last && top + high > end + SLACK;
            let may_go = page < outer.last && deep && turn < 100;
            // One that comes to its end in a column has room for its margin too.
            let bottom = top + high;
            let hangs = !crosses && m.after > 0.0 && bottom + m.after > end + SLACK;
            let is_whole = goes != Goes::Parts || look.unbroken;
            if may_go && (is_early || hangs || (crosses && is_whole)) {
                p.wanted = None;
                p.found.truncate(found);
                p.tall.truncate(tall);
                p.seq = seq - 1;
                from = end - more;
                guess = from;
                continue;
            }
            if p.wanted.is_some_and(|w| w.seq >= seq) && turn < 100 {
                // Another break in it, or before all of it.
                p.wanted = None;
                p.seq = seq - 1;
                p.found.truncate(found);
                p.tall.truncate(tall);
                continue;
            }
            let is_divided = goes == Goes::Parts || self.is_bare(id);
            let deepest = match goes == Goes::Own && !is_divided {
                true => high.max(self.deepest_in(id, mode)),
                false => high,
            };
            let reaches = page < outer.last && top + deepest > end + SLACK;
            let Some(p) = self.pages.as_deref_mut() else {
                return;
            };
            if reaches && goes == Goes::Own && !is_divided {
                p.unfit = true;
                return;
            }
            p.found.truncate(found);
            p.tall.truncate(tall);
            // A column cuts off the margin below it, and what reaches out of
            // one that is not divided.
            let mut reach = m.before + high + m.after;
            let bottom = top + high;
            let last = match is_divided {
                true => p.ends_in(bottom).max(page).min(outer.last),
                false => page,
            };
            let edge = p.start(last + 1);
            if last < outer.last && bottom + m.after > edge && (m.after > 0.0 || bottom > edge) {
                reach = (edge - guess - more).max(0.0);
            }
            let size = [got.size[l] + m.along(), reach];
            let [upper, right, lower, left] = e.margin;
            let mut shown = [got.size[0] + left + right, got.size[1] + upper + lower];
            shown[b] = reach;
            let form = look.around.as_ref();
            let form = form.map(|a| a.form(shown, [e.margin, e.border, e.padding], mode));
            let mut floats = run.floats.clone();
            let (x, at) = floats.put(id, look.float, from, size, sides, form);
            if (at - guess).abs() > SLACK && turn < 100 {
                p.seq = seq - 1;
                guess = at;
                // It goes on from there, and never up again.
                from = from.max(at);
                continue;
            }
            *run.floats = floats;
            match p.page_of(top) == page {
                true => p.moved.remove(&id),
                false => p.moved.insert(id, page),
            };
            p.most = p.most.max(last);
            let moved = self.moved(id, whole);
            let place = &mut self.node_mut(id).place;
            place.at = [run.start_of(x, size[0]) + m.start, at - run.top + m.before];
            place.margin = e.margin;
            place.moved = moved;
            run.placed.push(id);
            return;
        }
    }
}
