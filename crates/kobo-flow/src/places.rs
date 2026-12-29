//! Which rows and columns the items of a grid stand in.

use crate::style::{Area, Ident, Len, List, Look, Most, Spot, Template, Track, Tracks};
use crate::tracks::is_share;
use crate::{Edges, Flow, Id};
use std::collections::HashMap;
use std::rc::Rc;

/// Rows and columns beyond this are drawn in, so that no page can ask for more
/// than there is memory for.
const FAR: i32 = 10_000;

/// Neighboring tracks: the first of them, and how many.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Span {
    pub at: usize,
    pub len: usize,
}
impl Span {
    pub fn end(self) -> usize {
        self.at + self.len
    }
    pub fn range(self) -> std::ops::Range<usize> {
        self.at..self.end()
    }
}
/// The tracks a grid within a grid has from the one it is in.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Given {
    pub names: Vec<Vec<Ident>>,
    /// Nothing as long as nobody knows.
    pub sizes: Vec<f32>,
    /// How much each of those is less than nothing, where gaps of its own are
    /// wider than its tracks. What comes after one begins so much sooner.
    pub short: Vec<f32>,
    pub count: usize,
    pub gap: f32,
    /// Items that stand on one line with others outside, from which end of
    /// their tracks that is counted, and how far they go in from there.
    pub shims: Vec<(Id, (bool, f32))>,
}
/// The columns and the rows of a grid, in that order wherever there are two,
/// and where its items are in them.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub items: Vec<(Id, [Span; 2])>,
    pub tracks: [Vec<Track>; 2],
    /// Tracks nothing stands in that take no room.
    pub empty: [Vec<bool>; 2],
    /// The names of the lines that were asked for.
    pub names: [Vec<Vec<Ident>>; 2],
    /// How many tracks were added before those.
    pub lead: [usize; 2],
    /// How often those came that come as often as there is room.
    pub times: [usize; 2],
    /// The way items follow each other in lanes, if it has those.
    pub stack: Option<usize>,
    /// Which items may stand in any lane, as long as they have none.
    pub loose: Vec<bool>,
    /// The same, but it stays when they have one. Names of lines are not for
    /// those, since which lines they come to is not known when names count.
    pub nameless: Vec<bool>,
}

/// Which cells are taken, a bit for each, line after line along the way the
/// items go.
#[derive(Default)]
struct Taken {
    rows: Vec<Vec<u64>>,
}
/// The bits of a word of a row that a span has in it.
fn bits(s: Span, word: usize) -> u64 {
    let start = word * 64;
    let from = s.at.saturating_sub(start).min(64);
    let to = s.end().saturating_sub(start).min(64);
    let below = |n: usize| if n == 64 { u64::MAX } else { (1 << n) - 1 };
    below(to) & !below(from)
}
/// The first place in a row, no nearer than `from`, where `len` cells are free
/// one after the other. Behind its end all are.
fn free_in(row: &[u64], from: usize, len: usize) -> usize {
    // The next cell from one on that is taken, or that is not.
    let next = |at: usize, is_taken: bool| {
        let first = row.get(at / 64)?;
        let kind = |w: &u64| if is_taken { *w } else { !*w };
        let rest = kind(first) & (u64::MAX << (at % 64));
        if rest != 0 {
            return Some(at / 64 * 64 + rest.trailing_zeros() as usize);
        }
        let i = at / 64 + 1;
        let more = row.get(i..)?.iter().position(|w| kind(w) != 0)?;
        Some((i + more) * 64 + kind(&row[i + more]).trailing_zeros() as usize)
    };
    let mut at = from;
    while let Some(taken) = next(at, true) {
        if taken - at >= len {
            break;
        }
        at = next(taken, false).unwrap_or(row.len() * 64);
    }
    at
}
fn add(all: &mut Vec<u64>, row: &[u64]) {
    if all.len() < row.len() {
        all.resize(row.len(), 0);
    }
    all.iter_mut().zip(row).for_each(|(a, r)| *a |= r);
}
impl Taken {
    /// The first place from one on, row after row, for something that goes over
    /// so many rows and columns of a grid that is so wide.
    ///
    /// The rows are looked at from the last one up. Where there is no room in
    /// those seen so far, the next place to try is below the upper one of them:
    /// large items in a full grid pass many rows at once.
    fn next_place(
        &self,
        (mut row, mut col): (usize, usize),
        [down, len]: [usize; 2],
        across: usize,
    ) -> (usize, usize) {
        let mut all = Vec::new();
        'rows: loop {
            if col + len > across {
                (row, col) = (row + 1, 0);
            }
            all.clear();
            for r in (row..(row + down).min(self.rows.len())).rev() {
                add(&mut all, &self.rows[r]);
                if free_in(&all, 0, len) + len > across {
                    (row, col) = (r + 1, 0);
                    continue 'rows;
                }
            }
            col = free_in(&all, col, len);
            if col + len <= across {
                return (row, col);
            }
        }
    }
    /// The same where the columns are known.
    fn next_row(&self, mut row: usize, down: usize, minor: Span) -> usize {
        let is_free = |r: &usize| {
            let words = self.rows[*r].iter().enumerate();
            words
                .skip(minor.at / 64)
                .all(|(i, w)| w & bits(minor, i) == 0)
        };
        loop {
            let mut all = row..(row + down).min(self.rows.len());
            match all.rfind(|r| !is_free(r)) {
                Some(r) => row = r + 1,
                None => return row,
            }
        }
    }
    /// The first free columns in rows that are known.
    fn next_column(&self, major: Span, from: usize, len: usize) -> usize {
        let mut all = Vec::new();
        for r in major.at..major.end().min(self.rows.len()) {
            add(&mut all, &self.rows[r]);
        }
        free_in(&all, from, len)
    }
    fn take(&mut self, major: Span, minor: Span) {
        if self.rows.len() < major.end() {
            self.rows.resize(major.end(), Vec::new());
        }
        let words = minor.end().div_ceil(64);
        for row in &mut self.rows[major.range()] {
            if row.len() < words {
                row.resize(words, 0);
            }
            for (i, w) in row[..words].iter_mut().enumerate().skip(minor.at / 64) {
                *w |= bits(minor, i);
            }
        }
    }
}

/// The lines of one direction, to find those that are named.
struct Lines<'a> {
    names: &'a [Vec<Ident>],
}
impl Lines<'_> {
    fn count(&self) -> i32 {
        self.names.len() as i32
    }
    fn nth(&self, name: &str, n: i32) -> i32 {
        let has = |l: &Vec<Ident>| l.iter().any(|x| **x == *name);
        let mut left = n.abs();
        let mut all = 0;
        let count = self.names.len();
        for i in 0..count {
            let i = if n < 0 { count - 1 - i } else { i };
            if has(&self.names[i]) {
                left -= 1;
                all += 1;
                if left == 0 {
                    return i as i32;
                }
            }
        }
        // All lines beyond those that were asked for have every name.
        let more = n.abs() - all;
        match n < 0 {
            true => -more,
            false => self.count() - 1 + more,
        }
    }
    /// The line a style names. Which side of the item it is for says which
    /// side of an area is meant.
    fn find(&self, s: &Spot, is_end: bool) -> Option<i32> {
        let line = match s {
            Spot::Line(n) if *n > 0 => n - 1,
            Spot::Line(n) => self.count() + n,
            Spot::Named(name, None) => {
                let side = if is_end { "end" } else { "start" };
                let of_area = format!("{name}-{side}");
                let at = self
                    .names
                    .iter()
                    .position(|l| l.iter().any(|x| **x == *of_area));
                at.map_or_else(|| self.nth(name, 1), |i| i as i32)
            }
            Spot::Named(name, Some(n)) => self.nth(name, *n),
            _ => return None,
        };
        Some(line.clamp(-FAR, FAR))
    }
    /// The line a span goes to, from another one. Beyond the tracks that were
    /// asked for all lines count as named, but only on the side it goes to.
    fn reach(&self, from: i32, name: &str, n: i32, back: bool) -> i32 {
        let mut left = n;
        let mut at = from;
        while left > 0 && at.abs() < FAR {
            at += if back { -1 } else { 1 };
            let here = usize::try_from(at).ok().and_then(|i| self.names.get(i));
            let is_named = match here {
                Some(l) => l.iter().any(|x| **x == *name),
                None => back == (at < 0),
            };
            left -= i32::from(is_named);
        }
        at
    }
    /// The first line of an item, if its style says that, and how many tracks
    /// it goes over.
    fn resolve(&self, [start, end]: &[Spot; 2]) -> (Option<i32>, usize) {
        let span = |s: &Spot| match s {
            Spot::Span(n) => Some((None, i32::from(*n).max(1))),
            Spot::SpanTo(name, n) => Some((Some(name.clone()), i32::from(*n).max(1))),
            _ => None,
        };
        let far = |from: i32, s: &Spot, back: bool| match span(s) {
            Some((None, n)) => from + if back { -n } else { n },
            Some((Some(name), n)) => self.reach(from, &name, n, back),
            None => from + if back { -1 } else { 1 },
        };
        match (self.find(start, false), self.find(end, true)) {
            (Some(a), Some(b)) => match a.cmp(&b) {
                std::cmp::Ordering::Less => (Some(a), (b - a) as usize),
                std::cmp::Ordering::Equal => (Some(a), 1),
                std::cmp::Ordering::Greater => (Some(b), (a - b) as usize),
            },
            (Some(a), None) => (Some(a), (far(a, end, false) - a).max(1) as usize),
            (None, Some(b)) => {
                let a = far(b, start, true);
                (Some(a), (b - a).max(1) as usize)
            }
            // To a name from nowhere is over one track.
            (None, None) => match span(start).or_else(|| span(end)) {
                Some((None, n)) => (None, n.min(FAR) as usize),
                _ => (None, 1),
            },
        }
    }
}

/// The first line of an item and how many tracks it goes over, as far as its
/// style says that, among lines with these names.
pub(crate) fn span_of(spots: &[Spot; 2], names: &[Vec<Ident>]) -> (Option<i32>, usize) {
    Lines { names }.resolve(spots)
}

impl Flow {
    /// How often the tracks come that come as often as there is room. The room
    /// is what is within the box, or the least that is within it. Then come the
    /// least and the most that contents want of a track that is as large as they
    /// are.
    pub(crate) fn repeats(
        &self,
        t: &Template,
        room: (Option<f32>, f32),
        gap: f32,
        [narrow, wide]: [f32; 2],
    ) -> usize {
        let Some(a) = &t.again else { return 0 };
        let (room, least) = room;
        // Where only the least room is known, shares are of that.
        let whole = room.or((least > 0.0).then_some(least));
        let size = |t: &Track| {
            let least = self.len(t.least, whole);
            let most = match t.most {
                // Its least size counts if only that is a number.
                Most::Is(l) => match (self.len(l, whole), least) {
                    (Some(x), _) | (None, Some(x)) => x,
                    _ if l == Len::MinContent => narrow,
                    _ => wide,
                },
                Most::Fit(l) => self.len(l, whole).unwrap_or(wide).min(wide),
                Most::Part(_) => 0.0,
            };
            most.max(least.unwrap_or(narrow)).max(0.0)
        };
        let sum = |l: &List| l.tracks.iter().map(size).sum::<f32>();
        let others = t.before.tracks.len() + t.after.tracks.len();
        let used = sum(&t.before) + sum(&t.after) + others as f32 * gap - gap;
        // Each counts for a dot at least, so that they come to an end.
        let one = a.list.tracks.iter().map(|t| size(t).max(1.0) + gap);
        let one = one.sum::<f32>().max(1.0);
        let n = match room {
            Some(r) => ((r - used + 0.01) / one).floor(),
            None => ((least - used - 0.01) / one).ceil(),
        };
        let most = FAR as usize / a.list.tracks.len().max(1);
        (n.max(1.0) as usize).min(most.max(1))
    }
    /// How much wider a grid is than its contents say whose columns come as often
    /// as its largest size lets them, where that is a share of a room only those
    /// around it know.
    pub(crate) fn by_repeats(&mut self, id: Id, axis: usize, whole: Option<f32>, e: &Edges) -> f32 {
        let look = self.node(id).look.clone();
        let is_open = is_share(look.max[axis]) || look.max[axis] == Len::Stretch;
        if whole.is_none() || !is_open || !look.display.is_grid() || axis != look.mode.line() {
            return 0.0;
        }
        let Some(all) = &look.tracks else { return 0.0 };
        let t = &all.columns;
        // Those that go away when they are empty hang on what stands in them.
        let Some(a) = t.again.as_ref().filter(|a| !a.fits && !t.follows) else {
            return 0.0;
        };
        let Some(most) = self.named(id, look.max[axis], axis, whole, e) else {
            return 0.0;
        };
        let inner = e.inner_along(axis);
        let least = self.named(id, look.min[axis], axis, None, e);
        let least = least.map_or(0.0, |w| (w - inner).max(0.0));
        let room = (most - inner).max(least);
        let gap = self.len(look.gap[1], Some(0.0)).unwrap_or(0.0).max(0.0);
        let items = self.track_items(id);
        let wants = self.wants_of_lanes(&look, &items, t, 0, gap);
        let few = self.repeats(t, (None, least), gap, wants);
        let many = self.repeats(t, (Some(room), least), gap, wants);
        let size = |t: &Track| {
            let most = match t.most {
                Most::Is(l) | Most::Fit(l) => self.len(l, None),
                Most::Part(_) => None,
            };
            let least = self.len(t.least, None).or(most);
            least.unwrap_or(wants[0]) + gap
        };
        let one = a.list.tracks.iter().map(size).sum::<f32>();
        many.saturating_sub(few) as f32 * one
    }
    /// Which tracks a grid has, and what stands where.
    pub(crate) fn plan(
        &mut self,
        look: &Look,
        items: &[Id],
        rooms: [(Option<f32>, f32); 2],
        gap: [f32; 2],
        given: &[Option<Rc<Given>>; 2],
    ) -> Plan {
        let none = Rc::<Tracks>::default();
        let t = look.tracks.as_ref().unwrap_or(&none);
        let mut plan = Plan::default();
        let mut again: [Option<(Span, bool)>; 2] = [None; 2];
        let mut count = [0usize; 2];
        let asked = [&t.columns, &t.rows];
        for i in 0..2 {
            let mut list = asked[i].before.clone();
            if let (true, Some(g)) = (asked[i].follows, &given[i]) {
                // Names of its own come beside those of the grid it is in.
                let mut names = g.names.clone();
                names.resize(g.count + 1, Vec::new());
                let own = follow_names(asked[i], names.len());
                for (n, more) in names.iter_mut().zip(own) {
                    n.extend(more);
                }
                list = List {
                    tracks: vec![Track::AUTO; g.count],
                    names,
                };
            } else if asked[i].follows {
                list = List::default();
            } else {
                if let Some(a) = &asked[i].again {
                    let wants = self.wants_of_lanes(look, items, asked[i], i, gap[i]);
                    let n = self.repeats(asked[i], rooms[i], gap[i], wants);
                    let at = list.tracks.len();
                    plan.times[i] = n;
                    for _ in 0..n {
                        list.join(&a.list);
                    }
                    let len = list.tracks.len() - at;
                    again[i] = Some((Span { at, len }, a.fits));
                }
                list.join(&asked[i].after);
            }
            // Areas name the lines around them, and may go beyond the tracks.
            // In a grid that has its tracks from another one they end with those.
            let last = match (asked[i].follows, &given[i]) {
                (true, Some(g)) => g.count,
                _ => usize::MAX,
            };
            let end = |a: &Area| usize::from([a.columns, a.rows][i][1]).min(last);
            count[i] = t.areas.iter().map(end).max().unwrap_or(0);
            count[i] = count[i].max(list.tracks.len());
            list.names.resize(count[i] + 1, Vec::new());
            for a in t.areas.iter().filter(|a| *a.name != *".") {
                let [from, to] = [a.columns, a.rows][i].map(|l| usize::from(l).min(last));
                list.names[from].push(format!("{}-start", a.name).into());
                list.names[to].push(format!("{}-end", a.name).into());
            }
            plan.tracks[i] = list.tracks;
            plan.names[i] = list.names;
        }
        // Where the styles say that something stands.
        type Asked = (Id, [(Option<i32>, usize); 2]);
        let mut asked_for: Vec<Asked> = Vec::with_capacity(items.len());
        let (mut least, mut most) = ([0i32; 2], count.map(|c| c as i32));
        for &k in items {
            let own = self.node(k).look.tracks.clone();
            let mut both = [(None, 1); 2];
            if let Some(own) = own {
                for (i, s) in [&own.column, &own.row].into_iter().enumerate() {
                    if *s == [Spot::Auto, Spot::Auto] {
                        continue;
                    }
                    let names = &plan.names[i];
                    both[i] = Lines { names }.resolve(s);
                    let (at, len) = &mut both[i];
                    if let (Some(g), Some(a)) = (&given[i], at.as_mut()) {
                        // What is beyond the tracks of another grid stands in
                        // the last of them, and keeps others out of there.
                        let count = g.count.max(1) as i32;
                        *a = (*a).min(count - 1);
                        *len = (*len).min((count - *a) as usize);
                    }
                    if let Some(a) = *at {
                        least[i] = least[i].min(a);
                        most[i] = most[i].max(a + *len as i32);
                    }
                }
            }
            asked_for.push((k, both));
        }
        plan.lead = least.map(|l| l.unsigned_abs() as usize);
        if let Some(stack) = Self::stacks(look) {
            // Items in lanes find their places once the lanes are sized.
            let i = 1 - stack;
            let count = given[i].as_ref().map(|g| g.count.max(1));
            let first = if count.is_some() { 0 } else { least[i] };
            let mut total = [0; 2];
            total[i] = count.unwrap_or((most[i] - least[i]) as usize);
            for (k, both) in asked_for {
                let (at, len) = both[i];
                let mut spans = [Span { at: 0, len: 1 }; 2];
                spans[i] = Span {
                    at: at.map_or(0, |a| (a - first).max(0) as usize),
                    len: len.min(count.unwrap_or(len)),
                };
                total[i] = total[i].max(spans[i].end());
                plan.items.push((k, spans));
                plan.loose.push(at.is_none());
                plan.nameless.push(at.is_none());
            }
            if count.is_some() {
                plan.lead[i] = 0;
                let last = total[i].min(count.unwrap_or(total[i]));
                for (_, s) in &mut plan.items {
                    s[i].at = s[i].at.min(last - s[i].len);
                }
                total[i] = last;
            }
            (plan.tracks[stack], plan.names[stack]) = (Vec::new(), vec![Vec::new(); 2]);
            (plan.lead[stack], plan.times[stack]) = (0, 0);
            (plan.stack, again[stack]) = (Some(stack), None);
            Self::add_tracks(&mut plan, t, &again, total);
            (plan.tracks[stack], plan.empty[stack]) = (vec![Track::AUTO], vec![false]);
            return plan;
        }
        let (major, minor) = if t.by_column { (0, 1) } else { (1, 0) };
        let mut taken = Taken::default();
        let mut found = vec![[None::<Span>; 2]; items.len()];
        let at = |a: Option<i32>, i: usize, len: usize| {
            a.map(|a| Span {
                at: (a - least[i]).max(0) as usize,
                len,
            })
        };
        for (f, (_, both)) in found.iter_mut().zip(&asked_for) {
            *f = std::array::from_fn(|i| at(both[i].0, i, both[i].1));
            if let [Some(_), Some(_)] = f {
                if let (Some(a), Some(b)) = (f[major], f[minor]) {
                    taken.take(a, b);
                }
            }
        }
        // Then those that have their line along the way the items go.
        let mut last: HashMap<usize, usize> = HashMap::new();
        for (f, (_, both)) in found.iter_mut().zip(&asked_for) {
            let (Some(line), None) = (f[major], f[minor]) else {
                continue;
            };
            let len = both[minor].1;
            let from = match t.dense {
                true => 0,
                false => last.get(&line.at).copied().unwrap_or(0),
            };
            let at = taken.next_column(line, from, len);
            taken.take(line, Span { at, len });
            last.insert(line.at, at + len);
            f[minor] = Some(Span { at, len });
        }
        // Across that way, the grid is as large as it has to be by now.
        let mut across = (most[minor] - least[minor]) as usize;
        for (f, (_, both)) in found.iter().zip(&asked_for) {
            across = across.max(f[minor].map_or(both[minor].1, Span::end));
        }
        let across = across.max(1);
        let (mut row, mut col) = (0, 0);
        // Nothing gets free again, so the search goes on where the last one
        // for the same size ended, or for a smaller one, which had no place
        // before that either.
        let mut rows: HashMap<[usize; 3], usize> = HashMap::new();
        let mut ends: Vec<([usize; 2], (usize, usize))> = Vec::new();
        for (f, (_, both)) in found.iter_mut().zip(&asked_for) {
            if f[major].is_some() {
                continue;
            }
            let (down, len) = (both[major].1, both[minor].1);
            if self.is_over() {
                // This plan is not used, but has to have a place for each.
                f[major] = Some(Span { at: 0, len: down });
                f[minor].get_or_insert(Span { at: 0, len });
                continue;
            }
            if let Some(minor) = f[minor] {
                if t.dense {
                    row = rows.get(&[down, len, minor.at]).copied().unwrap_or(0);
                } else if minor.at < col {
                    row += 1;
                }
                col = minor.at;
                row = taken.next_row(row, down, minor);
                rows.insert([down, len, col], row);
            } else {
                if t.dense {
                    let smaller = ends.iter().filter(|e| e.0[0] <= down && e.0[1] <= len);
                    (row, col) = smaller.map(|e| e.1).max().unwrap_or_default();
                }
                (row, col) = taken.next_place((row, col), [down, len], across);
                if t.dense {
                    ends.retain(|e| e.0[0] < down || e.0[1] < len || e.1 > (row, col));
                    ends.push(([down, len], (row, col)));
                }
            }
            let here = Span { at: row, len: down };
            f[major] = Some(here);
            taken.take(here, Span { at: col, len });
            if f[minor].replace(Span { at: col, len }).is_none() {
                col += len;
            }
        }
        for i in 0..2 {
            let Some(g) = &given[i] else { continue };
            // Nothing leaves tracks that are those of another. What has no
            // place in them stands in the first or the last.
            let count = g.count.max(1) as i32;
            for s in found.iter_mut().filter_map(|f| f[i].as_mut()) {
                let at = s.at as i32 + least[i];
                let end = (at + s.len as i32).clamp(1, count);
                let at = at.clamp(0, count - 1);
                s.at = at as usize;
                s.len = (end - at).max(1) as usize;
            }
            (least[i], most[i], plan.lead[i]) = (0, count, 0);
        }
        let mut total = [0usize; 2];
        if given[minor].is_none() {
            total[minor] = across;
        }
        for i in 0..2 {
            total[i] = total[i].max((most[i] - least[i]) as usize);
            let ends = found.iter().filter_map(|f| f[i].map(Span::end));
            total[i] = total[i].max(ends.max().unwrap_or(0));
            if count[i] == 0 && items.is_empty() {
                total[i] = 0;
            }
        }
        for (&k, f) in items.iter().zip(&found) {
            plan.items.push((k, f.map(Option::unwrap_or_default)));
        }
        Self::add_tracks(&mut plan, t, &again, total);
        plan
    }
    /// Adds the tracks that nobody asked for but that something stands in, and
    /// tells which of those that come as often as there is room are empty.
    fn add_tracks(
        plan: &mut Plan,
        t: &Tracks,
        again: &[Option<(Span, bool)>; 2],
        total: [usize; 2],
    ) {
        for i in 0..2 {
            let more = [&t.auto_columns, &t.auto_rows][i];
            let auto = |n: i32| match more.len() {
                0 => Track::AUTO,
                l => more[n.rem_euclid(l as i32) as usize],
            };
            let lead = plan.lead[i];
            let own = std::mem::take(&mut plan.tracks[i]);
            let known = lead + own.len();
            let before = (0..lead).map(|n| auto(n as i32 - lead as i32));
            let after = (known..total[i]).map(|n| auto((n - known) as i32));
            plan.tracks[i] = before.chain(own).chain(after).collect();
            plan.empty[i] = vec![false; plan.tracks[i].len()];
            if let Some((span, true)) = again[i] {
                let empty = &mut plan.empty[i];
                empty[lead + span.at..lead + span.end()].fill(true);
                let mut used = vec![false; empty.len()];
                let is_loose = |n: usize| plan.loose.get(n) == Some(&true);
                let fixed = plan.items.iter().enumerate().filter(|(n, _)| !is_loose(*n));
                for (_, (_, s)) in fixed {
                    used[s[i].range()].fill(true);
                }
                // Those that may stand in any lane count for the first ones.
                let loose = plan.items.iter().enumerate().filter(|(n, _)| is_loose(*n));
                let sum = loose.fold(0usize, |sum, (_, (_, s))| sum.saturating_add(s[i].len));
                let end = sum.min(used.len());
                match t.lanes.is_some_and(|l| l.tracks_back) {
                    true => used.iter_mut().rev().take(end).for_each(|u| *u = true),
                    false => used[..end].fill(true),
                }
                empty.iter_mut().zip(used).for_each(|(e, u)| *e &= !u);
            }
        }
    }
    /// The box a box placed by hand is measured from in a grid, by the lines
    /// its style names: the first and the last of each direction.
    pub(crate) fn lines_of(&self, id: Id, kept: &crate::grid::Lines) -> [[Option<usize>; 2]; 2] {
        let Some(own) = self.node(id).look.tracks.clone() else {
            return Default::default();
        };
        std::array::from_fn(|i| {
            let s = [&own.column, &own.row][i];
            let lines = Lines {
                names: &kept.names[i],
            };
            let (a, b) = (lines.find(&s[0], false), lines.find(&s[1], true));
            let (a, b) = match (a, b) {
                (None, None) => return [None; 2],
                (Some(a), None) if matches!(s[1], Spot::Auto) => (Some(a), None),
                (None, Some(b)) if matches!(s[0], Spot::Auto) => (None, Some(b)),
                _ => match lines.resolve(s) {
                    (Some(a), len) => (Some(a), Some(a + len as i32)),
                    _ => return [None; 2],
                },
            };
            let count = kept.sizes[i].len();
            let line = |l: i32| {
                let l = usize::try_from(l + kept.lead[i] as i32).ok()?;
                (l <= count).then_some(l)
            };
            [a.and_then(line), b.and_then(line)]
        })
    }
}
/// The names a page gave to the lines of a template, one list for each line,
/// where some of its tracks came so many times.
pub(crate) fn told_names(t: &Template, times: usize) -> Vec<Vec<Ident>> {
    let mut names = t.before.names.clone();
    let mut join = |more: &[Vec<Ident>]| {
        if let (Some(last), Some((first, rest))) = (names.last_mut(), more.split_first()) {
            last.extend(first.iter().cloned());
            names.extend(rest.iter().cloned());
        }
    };
    if let Some(a) = &t.again {
        for _ in 0..times {
            join(&a.list.names);
        }
        join(&t.after.names);
    }
    names
}
/// The names a grid gives to the lines it has from the one it is in.
pub(crate) fn follow_names(t: &Template, count: usize) -> Vec<Vec<Ident>> {
    let mut names = t.before.names.clone();
    if let Some(a) = &t.again {
        let after = &t.after.names;
        let others = names.len() + after.len();
        let each = a.list.names.len().max(1);
        for _ in 0..count.saturating_sub(others) / each {
            names.extend(a.list.names.iter().cloned());
        }
        names.extend(after.iter().cloned());
    }
    names.truncate(count);
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_those_that_a_look_at_each_cell_would_find() {
        let mut seed = 7u64;
        let mut below = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % n
        };
        for across in [5, 64, 70, 130] {
            let mut taken = Taken::default();
            let mut cells: Vec<Vec<bool>> = vec![vec![false; across]; 9000];
            for i in 0..200 {
                let (down, len) = (1 + below(9), 1 + below(across.min(40)));
                let is_free = |row: usize, col: usize| {
                    let mut rows = cells[row..row + down].iter();
                    rows.all(|r| !r[col..col + len].contains(&true))
                };
                let from = (below(3), below(across));
                let mut all = (from.0..).flat_map(|r| (0..=across - len).map(move |c| (r, c)));
                let place = all.find(|&at| at >= from && is_free(at.0, at.1));
                let place = place.expect("it is free further down");
                let found = taken.next_place(from, [down, len], across);
                assert_eq!(found, place, "{down} by {len} from {from:?} in {across}");
                let col = below(across - len + 1);
                let row = (from.0..).find(|&r| is_free(r, col)).expect("so it is");
                let columns = Span { at: col, len };
                assert_eq!(taken.next_row(from.0, down, columns), row);
                let rows = Span {
                    at: from.0,
                    len: down,
                };
                let along = (0..=across - len).find(|&c| is_free(from.0, c));
                let free = Some(taken.next_column(rows, 0, len));
                assert_eq!(free.filter(|c| c + len <= across), along);
                // Not all of them, so that there are gaps as well.
                if i % 3 != 0 {
                    let (row, at) = place;
                    taken.take(Span { at: row, len: down }, Span { at, len });
                    for r in &mut cells[row..row + down] {
                        r[at..at + len].fill(true);
                    }
                }
            }
        }
    }
}
