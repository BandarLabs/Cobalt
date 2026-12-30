//! Lines written from both sides. Which way each piece of a paragraph goes is
//! worked out for all of its text at once, across the boxes within its lines,
//! and each line is put in order once it is known what stands on it.

use crate::lines::{Item, Line, Part, What};
use crate::style::{Bidi, Len, Mode};
use crate::text::Kind;
use crate::{Flow, Id};
use unicode_bidi::{BidiInfo, Level};

/// The direction of all that goes along the lines of a paragraph: an even
/// number for what goes to the right and an odd one for what goes to the left.
#[derive(Debug)]
pub(crate) struct Levels {
    /// Where each item begins in `all`.
    starts: Vec<u32>,
    all: Vec<Level>,
    base: Level,
    /// Where paragraphs begin that go by their own letters, and which way each
    /// of them goes.
    each: Vec<(u32, Level)>,
}
impl Levels {
    pub fn start(&self, item: usize) -> u32 {
        self.starts[item]
    }
    /// Whether the paragraph of a line goes to the left as a whole.
    pub fn is_leftward(&self, line: &Line) -> bool {
        self.base_of(line).is_rtl()
    }
    fn base_of(&self, line: &Line) -> Level {
        if self.each.len() < 2 {
            return self.base;
        }
        let first = line.parts.iter().map(|p| p.at).min().unwrap_or(0);
        let after = self.each.partition_point(|e| e.0 <= first);
        let own = after.checked_sub(1).and_then(|i| self.each.get(i));
        own.map_or(self.base, |e| e.1)
    }
    fn at(&self, at: u32) -> Level {
        self.all.get(at as usize).copied().unwrap_or(self.base)
    }
    /// The outermost direction in between two places.
    fn between(&self, from: u32, to: u32) -> Option<Level> {
        self.all
            .get(from as usize..to as usize)?
            .iter()
            .min()
            .copied()
    }
}
/// Letters that may turn the order of a text around.
fn turns(c: char) -> bool {
    matches!(u32::from(c), 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x1_0800..=0x1_0fff
        | 0x1_e800..=0x1_efff | 0x200e..=0x200f | 0x202a..=0x202e | 0x2066..=0x2069)
}
/// See [`crate::text::directions`].
pub(crate) fn directions(text: &str, leftward: bool) -> Vec<(std::ops::Range<usize>, bool)> {
    if !leftward && !text.chars().any(turns) {
        return vec![(0..text.len(), false)];
    }
    let base = if leftward { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(text, Some(base));
    let mut out = Vec::new();
    for p in &info.paragraphs {
        let (levels, runs) = info.visual_runs(p, p.range.clone());
        out.extend(runs.into_iter().map(|r| {
            let is_leftward = levels[r.start].is_rtl();
            (r, is_leftward)
        }));
    }
    out
}
/// What a box puts around its text to say which way it goes.
fn marks(bidi: Bidi, leftward: bool) -> (&'static str, &'static str) {
    match (bidi, leftward) {
        (Bidi::Normal, _) => ("", ""),
        (Bidi::Embed, false) => ("\u{202a}", "\u{202c}"),
        (Bidi::Embed, true) => ("\u{202b}", "\u{202c}"),
        (Bidi::Override, false) => ("\u{202d}", "\u{202c}"),
        (Bidi::Override, true) => ("\u{202e}", "\u{202c}"),
        (Bidi::Isolate, false) => ("\u{2066}", "\u{2069}"),
        (Bidi::Isolate, true) => ("\u{2067}", "\u{2069}"),
        (Bidi::IsolateOverride, false) => ("\u{2066}\u{202d}", "\u{202c}\u{2069}"),
        (Bidi::IsolateOverride, true) => ("\u{2067}\u{202e}", "\u{202c}\u{2069}"),
        (Bidi::Plaintext, _) => ("\u{2068}", "\u{2069}"),
    }
}

/// What is left to be said of the levels in a paragraph once its letters have
/// theirs. A tab goes the way of the paragraph whatever it stands in, with the
/// white space before it. Signs that begin a direction or end one show nothing,
/// and go with the letters that they are about.
fn settle(all: &mut [Level], text: &str, range: std::ops::Range<usize>, base: Level) {
    let Some(text) = text.get(range.clone()) else {
        return;
    };
    if !text.contains([
        '\t', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}',
    ]) {
        return;
    }
    // From the end, so that what comes after is known.
    let (mut after, mut is_tab) = (base, false);
    for (i, c) in text.char_indices().rev() {
        let at = range.start + i;
        let Some(own) = all.get_mut(at..at + c.len_utf8()) else {
            return;
        };
        match c {
            '\t' => {
                is_tab = true;
                own.fill(base);
            }
            ' ' if is_tab => own.fill(base),
            '\u{202a}' | '\u{202b}' | '\u{202d}' | '\u{202e}' => {
                own.fill(after);
                continue;
            }
            '\u{202c}' | '\u{2066}'..='\u{2069}' => continue,
            _ => is_tab = false,
        }
        after = own.first().copied().unwrap_or(base);
    }
}

impl Flow {
    /// Nothing when all goes to the right, which is most of what there is. The
    /// box around it all may say that the first letter that has a direction
    /// tells it for the rest, or that no letter has a say.
    pub(crate) fn levels(&mut self, items: &[Item], mode: Mode, by: Bidi) -> Option<Levels> {
        let mut is_plain = !mode.reversed;
        for i in items {
            is_plain &= match i {
                Item::Text(id, 0) => match &self.node(*id).kind {
                    crate::Kind::Text(t) => t.is_ascii() || !t.chars().any(turns),
                    _ => true,
                },
                Item::Open(id) => {
                    let look = &self.node(*id).look;
                    // Its first edge is on the right even around letters that go
                    // the usual way.
                    let has_edges = || {
                        let zero = |l: &Len| matches!(l, Len::Px(0.0));
                        look.border != [0.0; 4]
                            || !look.padding.iter().all(zero)
                            || !look.margin.iter().all(zero)
                    };
                    !look.mode.reversed || look.bidi == Bidi::Normal && !has_edges()
                }
                _ => true,
            };
        }
        if is_plain {
            return None;
        }
        let mut text = String::new();
        let mut starts = Vec::with_capacity(items.len());
        let mut open: Vec<(&str, &str)> = Vec::new();
        if matches!(by, Bidi::Override | Bidi::IsolateOverride) {
            // It is set anew in each paragraph, like those of the boxes within.
            let m = marks(Bidi::Override, mode.reversed);
            text.push_str(m.0);
            open.push(m);
        }
        for i in items {
            starts.push(text.len() as u32);
            // Each paragraph begins anew, within the same boxes.
            let mut end = false;
            match *i {
                Item::Open(id) => {
                    let look = &self.node(id).look;
                    let m = marks(look.bidi, look.mode.reversed);
                    text.push_str(m.0);
                    open.push(m);
                    // The box itself begins inside.
                }
                Item::Close(_) => text.push_str(open.pop().unwrap_or_default().1),
                Item::Text(id, at) => {
                    let piece = self.pieces(id)[at as usize];
                    let look = &self.node(id).look;
                    let crate::Kind::Text(t) = &self.node(id).kind else {
                        continue;
                    };
                    match piece.kind {
                        Kind::Break => end = true,
                        Kind::Space if look.space.collapse => text.push(' '),
                        _ => text.push_str(&t[piece.from as usize..piece.to as usize]),
                    }
                }
                Item::Atom(_) => text.push('\u{fffc}'),
                Item::Break(_) | Item::Block(_) => end = true,
                Item::Float(_) | Item::Out(_) | Item::MayBreak => {}
            }
            if end {
                text.push('\u{2029}');
                open.iter().for_each(|m| text.push_str(m.0));
            }
        }
        let base = match mode.reversed {
            true => Level::rtl(),
            false => Level::ltr(),
        };
        if by == Bidi::Plaintext {
            let info = BidiInfo::new(&text, None);
            let base = info.paragraphs.first().map_or(base, |p| p.level);
            let each = info.paragraphs.iter();
            let each = each.map(|p| (p.range.start as u32, p.level)).collect();
            let mut all = info.levels;
            for p in &info.paragraphs {
                settle(&mut all, &text, p.range.clone(), p.level);
            }
            return Some(Levels {
                starts,
                all,
                base,
                each,
            });
        }
        let mut all = BidiInfo::new(&text, Some(base)).levels;
        settle(&mut all, &text, 0..text.len(), base);
        Some(Levels {
            starts,
            all,
            base,
            each: Vec::new(),
        })
    }

    /// Puts the parts of a line where they are seen, counted from the side
    /// where the line begins. Gives the stretches each box covers then.
    pub(crate) fn put_in_order(
        &mut self,
        line: &mut Line,
        levels: &Levels,
        mode: Mode,
        whole: f32,
    ) -> Vec<Vec<[f32; 2]>> {
        let base = levels.base_of(line);
        self.part_by_direction(line, levels);
        add_empty(line);
        // White space at the end stands where the line ends.
        for p in line.parts.iter_mut().rev() {
            if !matches!(p.what, What::Space { .. } | What::Mark) {
                break;
            }
            p.level = base.number();
        }
        let number = |p: &Part| Level::new(p.level).unwrap_or(base);
        let given: Vec<Level> = line.parts.iter().map(number).collect();
        let mut order = visual(&line.parts, &given, levels);
        if mode.reversed {
            order.reverse();
        }

        // The first and the last place each box covers.
        let mut ends: Vec<Option<(usize, usize)>> = vec![None; line.boxes.len()];
        for (k, &p) in order.iter().enumerate() {
            for b in around(line, p) {
                ends[b] = Some((ends[b].map_or(k, |e| e.0), k));
            }
        }
        // The edges at either end: what is outside of it and what within.
        let mut edges = Vec::with_capacity(line.boxes.len());
        for b in &line.boxes {
            let e = self.edges(b.id, Some(whole));
            let (margin, inner) = (mode.sides(e.margin), mode.sides(e.inner()));
            let mut shown = [b.opened.is_some(), b.closed.is_some()];
            if self.node(b.id).look.mode.reversed != mode.reversed {
                shown.reverse();
            }
            let keep = |is: bool, a: f32, b: f32| if is { (a, b) } else { (0.0, 0.0) };
            edges.push([
                keep(shown[0], margin.start, inner.start),
                keep(shown[1], margin.end, inner.end),
            ]);
        }

        let mut out = vec![Vec::new(); line.boxes.len()];
        let mut x = 0.0;
        // The boxes around the part before this one, around this one and
        // around the next, the outermost first.
        let mut here = Vec::new();
        let boxes_at = |line: &Line, k: usize| {
            let mut all: Vec<usize> = match order.get(k) {
                Some(&p) => around(line, p).collect(),
                None => Vec::new(),
            };
            all.reverse();
            all
        };
        let mut next = boxes_at(line, 0);
        for (k, &p) in order.iter().enumerate() {
            let before = std::mem::replace(&mut here, std::mem::take(&mut next));
            next = boxes_at(line, k + 1);
            for &b in &here {
                let is_first = ends[b].is_some_and(|e| e.0 == k);
                if !is_first && before.binary_search(&b).is_ok() {
                    continue;
                }
                let (outer, inner) = if is_first { edges[b][0] } else { (0.0, 0.0) };
                x += outer;
                out[b].push([x, x]);
                x += inner;
            }
            if k > 0 {
                let prev = &line.parts[order[k - 1]];
                let part = &line.parts[p];
                // Kerning in logical order is lost when rebuilding the line.
                // Only the edges that are adjacent after reordering can join.
                if prev.level == part.level && prev.level % 2 == 1 && prev.x + prev.width == x {
                    let (left, right) = if mode.reversed {
                        (part, prev)
                    } else {
                        (prev, part)
                    };
                    x += self.reversed_pair(left, right);
                }
            }
            line.parts[p].x = x;
            x += line.parts[p].width;
            for &b in here.iter().rev() {
                let is_last = ends[b].is_some_and(|e| e.1 == k);
                if !is_last && next.binary_search(&b).is_ok() {
                    continue;
                }
                let (outer, inner) = if is_last { edges[b][1] } else { (0.0, 0.0) };
                x += inner;
                if let Some(s) = out[b].last_mut() {
                    s[1] = x;
                }
                x += outer;
            }
        }
        for (b, spans) in line.boxes.iter().zip(&mut out) {
            // The first one has the edge where the box itself begins.
            if self.node(b.id).look.mode.reversed != mode.reversed {
                spans.reverse();
            }
        }
        line.parts.retain(|p| !matches!(p.what, What::Nothing));
        out
    }

    /// A right-to-left override can bring two Latin letters together at a
    /// text-node boundary. They appear in reverse order within each part.
    /// Leave contextual shaping of other scripts to the font engine.
    fn reversed_pair(&self, left: &Part, right: &Part) -> f32 {
        if left.id == right.id {
            return 0.0;
        }
        let text = |p: &Part| {
            let crate::Kind::Text(t) = &self.node(p.id).kind else {
                return None;
            };
            let What::Text { from, to } = p.what else {
                return None;
            };
            t.get(from as usize..to as usize)
        };
        let (Some(a), Some(b)) = (
            text(left).and_then(|t| t.chars().next()),
            text(right).and_then(|t| t.chars().next_back()),
        ) else {
            return 0.0;
        };
        if !a.is_ascii_alphabetic() || !b.is_ascii_alphabetic() {
            return 0.0;
        }
        let font = &self.node(left.id).look.font;
        if font != &self.node(right.id).look.font {
            return 0.0;
        }
        let pair = [a as u8, b as u8];
        let Ok(pair) = std::str::from_utf8(&pair) else {
            return 0.0;
        };
        let width = |s| self.fonts.width(font, s);
        width(pair) - width(&pair[..1]) - width(&pair[1..])
    }

    /// Cuts words in which the direction changes, a number in brackets for
    /// one, and notes the direction of each part.
    fn part_by_direction(&mut self, line: &mut Line, levels: &Levels) {
        let old = std::mem::take(&mut line.parts);
        for p in old {
            let What::Text { from, to } = p.what else {
                let level = levels.at(p.at).number();
                line.parts.push(Part { level, ..p });
                continue;
            };
            let ends = self.changes(p.id, from, to, p.at, levels);
            let mut x = p.x;
            for (i, end) in ends.iter().enumerate() {
                let start = if i == 0 { from } else { ends[i - 1] };
                let width = match ends.len() {
                    1 => p.width,
                    _ => self.width_of(p.id, start, *end),
                };
                let at = p.at + start - from;
                line.parts.push(Part {
                    x,
                    width,
                    at,
                    level: levels.at(at).number(),
                    what: What::Text {
                        from: start,
                        to: *end,
                    },
                    ..p
                });
                x += width;
            }
        }
    }
    /// Where in a text the direction changes, and its end.
    fn changes(&self, id: Id, from: u32, to: u32, at: u32, levels: &Levels) -> Vec<u32> {
        let mut out = Vec::new();
        if let crate::Kind::Text(t) = &self.node(id).kind {
            let part = &t[from as usize..to as usize];
            let first = levels.at(at);
            let mut last = first;
            for (i, _) in part.char_indices() {
                let l = levels.at(at + i as u32);
                if l != last {
                    out.push(from + i as u32);
                    last = l;
                }
            }
        }
        out.push(to);
        out
    }
}

/// The order in which the parts are seen. What stands around an isolated text
/// goes the way of the text outside of it, and keeps it apart from what is
/// beside it even where both go the same way. No part of the line shows it, so
/// it takes a place of its own for as long as the parts are put in order.
fn visual(parts: &[Part], given: &[Level], levels: &Levels) -> Vec<usize> {
    let mut all: Vec<Level> = Vec::with_capacity(given.len());
    let mut of: Vec<Option<usize>> = Vec::with_capacity(given.len());
    for (i, (part, level)) in parts.iter().zip(given).enumerate() {
        if let Some((before, last)) = i
            .checked_sub(1)
            .and_then(|b| parts.get(b).zip(given.get(b)))
        {
            let least = levels.between(before.at, part.at);
            if let Some(l) = least.filter(|l| l < last && l < level) {
                all.push(l);
                of.push(None);
            }
        }
        all.push(*level);
        of.push(Some(i));
    }
    let order = BidiInfo::reorder_visual(&all);
    order.into_iter().filter_map(|i| of[i]).collect()
}

/// The boxes around a part, the innermost first.
fn around(line: &Line, part: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(line.parts[part].inside, |&b| line.boxes[b].parent)
}

/// A box with nothing in it stands somewhere too: before the first part that
/// is as far along. All of them are put in at once, as there may be very many.
fn add_empty(line: &mut Line) {
    let mut is_covered = vec![false; line.boxes.len()];
    let mut empty = Vec::new();
    let boxes = &line.boxes;
    let cover = |is_covered: &mut [bool], mut at: Option<usize>| {
        while let Some(b) = at.filter(|b| !std::mem::replace(&mut is_covered[*b], true)) {
            at = boxes[b].parent;
        }
    };
    for p in &line.parts {
        cover(&mut is_covered, p.inside);
    }
    // The inner ones first: what is around one of these is not empty.
    for b in (0..boxes.len()).rev() {
        if !is_covered[b] {
            empty.push(b);
            cover(&mut is_covered, Some(b));
        }
    }
    if empty.is_empty() {
        return;
    }
    // How far along the parts up to each one get.
    let mut most = f32::MIN;
    let far: Vec<f32> = line
        .parts
        .iter()
        .map(|p| {
            most = most.max(p.x);
            most
        })
        .collect();
    let place = |b: usize| {
        let x = boxes[b].start;
        (far.partition_point(|f| *f < x), x, b)
    };
    let mut empty: Vec<(usize, f32, usize)> = empty.into_iter().map(place).collect();
    empty.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    let old = std::mem::take(&mut line.parts);
    let mut new = Vec::with_capacity(old.len() + empty.len());
    let mut empty = empty.into_iter().peekable();
    for i in 0..=old.len() {
        let beside = old.get(i.saturating_sub(1));
        while let Some((_, x, b)) = empty.next_if(|e| e.0 == i) {
            new.push(Part {
                inside: Some(b),
                id: boxes[b].id,
                x,
                width: 0.0,
                what: What::Nothing,
                at: u32::MAX,
                level: beside.map_or(0, |p| p.level),
            });
        }
        new.extend(old.get(i).copied());
    }
    line.parts = new;
}
