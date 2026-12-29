//! Where lines end beyond what fits: lines that are about as long as each
//! other.

use crate::block::Run;
use crate::lines::Item;
use crate::style::Ends;
use crate::text::Kind as PieceKind;
use crate::{Flow, Id, Kind};

/// How much shorter lines are kept than there is room.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Limit {
    None,
    /// Each is as long as this at most.
    All(f32),
    /// The line of this number is.
    Line(usize, f32),
    /// These many from the line of this number on each have their own.
    Each(usize, [f32; FEW]),
}
/// How lines come out when they are to be about as long as each other.
enum Even {
    Each([f32; FEW]),
    /// There would be more of them than now.
    Never,
    /// Something is among them that nothing is known of here.
    Unknown,
}

/// So many lines at most are made about as long as each other. More than that
/// are text to read, where it would only cost room and time.
const FEW: usize = 6;

impl Flow {
    /// Whether what begins there in a text is a tab that has a width.
    pub(crate) fn is_tab(&self, id: Id, at: u32) -> bool {
        let n = self.node(id);
        match &n.kind {
            Kind::Text(t) if !n.look.space.collapse => {
                t.as_bytes().get(at as usize) == Some(&b'\t')
            }
            _ => false,
        }
    }
    /// Puts these boxes on lines, below what is there.
    pub(crate) fn lines(&mut self, run: &mut Run, kids: &[Id]) {
        let items = self.items(kids);
        let wanted = self.node(run.owner).look.ends;
        // Lines beside something else have each their own room.
        let is_plain = |i: &Item| !matches!(i, Item::Float(_) | Item::Block(_));
        if wanted == Ends::Full
            || !items.iter().all(is_plain)
            || run.floats.reaches(run.top + run.next_y())
        {
            return self.fill(run, &items, Limit::None);
        }
        let start = (run.y, run.strut, run.lead, run.first, run.last);
        let (placed, ended) = (run.placed.len(), run.ends.len());
        let again = |flow: &mut Flow, run: &mut Run, limit| {
            (run.y, run.strut, run.lead, run.first, run.last) = start;
            run.placed.truncate(placed);
            run.ends.truncate(ended);
            flow.fill(run, &items, limit);
            run.ends.len() - ended
        };
        let count = again(self, run, Limit::None);
        if count < 2 {
            return;
        }
        if wanted == Ends::Balanced {
            if count > FEW {
                return;
            }
            match self.even(run, &items, count) {
                Even::Each(widths) => {
                    if again(self, run, Limit::Each(ended, widths)) != count {
                        again(self, run, Limit::None);
                    }
                    return;
                }
                Even::Never => return,
                Even::Unknown => {}
            }
            // The shortest lines of which there are no more than now.
            let longest = run.ends[ended..].iter().map(|e| e.width);
            let mut high = longest.fold(0.0, f32::max);
            let mut low = high / count as f32;
            let mut best = None;
            while high - low > 1.0 {
                let mid = (low + high) / 2.0;
                let n = again(self, run, Limit::All(mid));
                let is_within = run.ends[ended..].iter().all(|e| e.width <= mid + 0.01);
                match n <= count && is_within {
                    true => {
                        high = mid;
                        best = Some(mid);
                    }
                    false => low = mid,
                }
            }
            again(self, run, best.map_or(Limit::None, Limit::All));
            return;
        }
        // A word that is alone on the last line gets the one before it for
        // company.
        let [before, last] = [run.ends[ended + count - 2], run.ends[ended + count - 1]];
        if last.has_words || !before.has_words || last.width > run.line / 3.0 {
            return;
        }
        let limit = Limit::Line(ended + count - 2, before.width - 0.5);
        if again(self, run, limit) != count {
            again(self, run, Limit::None);
        }
    }

    /// How long each of so many lines is when the room that is left on them,
    /// squared and taken together, is the least there can be. Only for words
    /// and boxes around them; lines end between words.
    fn even(&mut self, run: &Run, items: &[Item], count: usize) -> Even {
        let owner = self.node(run.owner).look.clone();
        if self.len(owner.indent, None).unwrap_or(0.0) != 0.0 {
            return Even::Unknown;
        }
        // The width of each word, with that of the space before it.
        let mut words: Vec<[f32; 2]> = Vec::new();
        let (mut space, mut ends, mut sides) = (0.0, true, 0.0);
        for item in items {
            match *item {
                Item::Open(id) | Item::Close(id) => {
                    let mode = self.node(id).look.mode;
                    let e = self.edges(id, None);
                    let (m, inner) = (mode.sides(e.margin), mode.sides(e.inner()));
                    let w = match item {
                        Item::Open(_) => m.start + inner.start,
                        _ => m.end + inner.end,
                    };
                    match words.last_mut() {
                        Some(last) if !ends => last[1] += w,
                        _ => sides += w,
                    }
                }
                Item::Text(id, at) => {
                    let p = self.pieces(id)[at as usize];
                    let how = self.node(id).look.space;
                    match p.kind {
                        PieceKind::Space if how.collapse && how.wrap => {
                            if !ends {
                                (space, ends) = (p.width, true);
                            }
                        }
                        PieceKind::Word => {
                            if p.splits && how.wrap && !ends {
                                (space, ends) = (0.0, true);
                            }
                            match words.last_mut() {
                                Some(last) if !ends => last[1] += p.width,
                                _ => words.push([space, sides + p.width]),
                            }
                            (space, ends, sides) = (0.0, false, 0.0);
                        }
                        _ => return Even::Unknown,
                    }
                }
                Item::Out(_) => {}
                _ => return Even::Unknown,
            }
        }
        // So many on a few lines are not words that anybody reads.
        if words.len() > 500 || words.iter().any(|w| w[1] > run.line) {
            return Even::Unknown;
        }
        // For so many lines and words: the least room, how many words are on
        // the lines before the last, and how long that is.
        let none = (f32::INFINITY, 0, 0.0);
        let mut best = vec![vec![none; words.len() + 1]; count + 1];
        best[0][0].0 = 0.0;
        for n in 1..=count {
            for to in 1..=words.len() {
                let mut width = 0.0;
                for from in (0..to).rev() {
                    width += words[from][1];
                    if width > run.line + 0.01 {
                        break;
                    }
                    let all = best[n - 1][from].0 + (run.line - width).powi(2);
                    if all < best[n][to].0 {
                        best[n][to] = (all, from, width);
                    }
                    width += words[from][0];
                }
            }
        }
        if best[count][words.len()].0 == f32::INFINITY {
            return Even::Never;
        }
        let mut out = [f32::MAX; FEW];
        let mut to = words.len();
        for n in (1..=count).rev() {
            let (_, from, width) = best[n][to];
            // Letters may draw a little nearer than was counted here.
            out[n - 1] = width + 0.25;
            to = from;
        }
        Even::Each(out)
    }
}
