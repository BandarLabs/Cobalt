//! When a page has its first screen, so that it can be shown while the rest is
//! still being read and its later scripts have yet to run.
//!
//! What stands on the screen no longer moves once the place the parser has
//! come to lies well below it. The height of the page says less, as a column
//! may be there before the one beside it, and so does the number of lines, as
//! a long menu has as many as a story.

use crate::css::cascade;
use crate::flow::{self, Shown, Source};
use crate::page::{page, Page, Part};
use crate::reader::{self, Stage};
use kobo_dom::{local_name, NodeId};
use kobo_flow::style::Overflow;
use kobo_flow::{Id, Kind};
use kobo_js::Vm;
use std::any::Any;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// So many screens down has the place that is being read to be.
const DOWN: f32 = 1.4;
/// Lines on a screen that is not only a heading over nothing.
const LINES: usize = 3;
/// Lines on the first screen of a short page that still has something to do.
/// One with fewer mostly says that it is loading, or is a frame to be filled.
const SHORT: usize = 5;
/// A page whose next timer is no closer than this has nothing to do.
const SOON: Duration = Duration::from_millis(500);
/// The page is looked at for the first time when its tree has so many nodes.
const NODES: usize = 128;
/// And then whenever it is so much larger as the place that is being read has
/// yet to come down, but within these bounds. So looking in vain takes no more
/// than a part of what the page takes anyway, and little is read in vain.
const MORE: [f32; 2] = [1.15, 1.5];
/// After looking in vain for so long, a page rests from it this many times as
/// long. What is laid out for a look and has to be laid out once more later
/// takes no larger part of the page's time either.
const REST: u32 = 9;
/// So much may be laid out twice however little time has passed. A tenth of
/// the first seconds would forbid the second look, which on many pages is the
/// one that finds the first screen.
const FREE: Duration = Duration::from_millis(400);
/// So long the first screen waits for its fonts. In others every line would
/// move a moment later.
const FONTS: Duration = Duration::from_secs(1);
/// The same where the lines can be drawn again as soon as they have moved.
const FONTS_AT_LITTLE_COST: Duration = Duration::from_millis(100);

/// Nodes that are enough to look for a first screen in. While its style sheets
/// are on their way no more are read: an article has forty thousand, and all
/// that has been read is laid out before the top of it is seen.
const ENOUGH: usize = 4000;
/// But not for longer than this, as a sheet can stay away.
const SHEETS: Duration = Duration::from_secs(1);

/// So long scripts that can wait do so for the first screen, which may never
/// come: a sheet can stay away.
const HELD: Duration = Duration::from_secs(10);
/// A page that has loaded and stood still for so long is what it will be, even
/// if it has timers that go on without end.
const STILL: Duration = Duration::from_millis(400);
/// The same for one that still waits for an answer.
const ASKS: Duration = Duration::from_millis(1500);
/// And one that never stands still is shown so long after it has loaded.
const LOADED: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum How {
    #[default]
    Wanted,
    /// It is there but for its fonts, which it waits for until then.
    Fonts(Instant),
    Told,
}
/// A look in vain.
#[derive(Clone, Copy)]
struct Look {
    version: u64,
    nodes: usize,
    /// When it was over, and how long it took.
    at: Instant,
    took: Duration,
    /// The page had nothing left to do.
    rests: bool,
}
impl Look {
    fn again(&self) -> Instant {
        self.at + self.took * REST
    }
}
#[derive(Default)]
pub struct First {
    how: How,
    /// Nodes the tree has when it is worth looking again.
    next: usize,
    last: Option<Look>,
    /// How much of the time a look took the one after it took once more. Text
    /// that goes on below keeps what is above it, but one thing more in a grid
    /// moves all of them.
    redone: f32,
    /// How long has been spent on what had to be laid out again.
    wasted: Duration,
    /// When the page was first given time.
    begun: Option<Instant>,
    /// The version of the tree that was seen last, and since when.
    still: Option<(u64, Instant)>,
    /// When the page was first seen to have loaded.
    loaded: Option<Instant>,
    /// Scripts wait no longer.
    is_free: bool,
    /// The last look was broken off.
    is_broken: bool,
    /// More of the document can be read at once.
    goes_on: bool,
    /// What can be tapped on the page as it was shown last.
    targets: Vec<NodeId>,
}
impl First {
    /// Whether looking once more would lay out little that is laid out already,
    /// next to what the page has done so far.
    fn may_look(&self, now: Instant) -> bool {
        let Some(l) = self.last else {
            return true;
        };
        let spent = self.wasted + l.took.mul_f32(self.redone);
        let since = self
            .begun
            .map_or(Duration::ZERO, |b| now.saturating_duration_since(b));
        spent <= FREE.max(since / (REST + 1))
    }
    /// A look was in vain.
    fn note(&mut self, look: Look) {
        if let Some(l) = self.last {
            let grown = look.nodes.saturating_sub(l.nodes) as f32 / l.nodes.max(1) as f32;
            let new = l.took.mul_f32(grown);
            let again = look.took.saturating_sub(new).min(l.took);
            self.wasted += again;
            self.redone = again.as_secs_f32() / l.took.as_secs_f32().max(1e-9);
        }
        self.last = Some(look);
    }
}
impl Part for First {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    /// A page may change without being shown again at once. Until then none of
    /// these numbers may come to stand for another element, or a tap would do
    /// something else than what it says there.
    fn nodes(&self) -> Vec<NodeId> {
        self.targets.clone()
    }
}

/// Holds on to what can be tapped in what is shown now.
pub fn keep_targets(p: &mut Page, all: impl Iterator<Item = u32>) {
    p.part::<First>().targets = all.filter_map(NodeId::from_raw).collect();
}
/// Whether the first screen is there but for its fonts. Reading on would only
/// make more to lay out when they come.
pub fn waits_for_fonts(p: &Page) -> bool {
    let f = p.part_ref::<First>();
    f.is_some_and(|f| matches!(f.how, How::Fonts(_)))
}
/// Whether enough has been read for a first screen that only waits for its
/// style sheets.
pub fn has_enough(p: &Page) -> bool {
    p.options.early
        && p.scripts.sheets > 0
        && !is_told(p)
        && p.dom.table_len() >= ENOUGH
        && goes_on_at(p).is_none_or(|t| p.tasks.now() < t)
}
/// When the parser waits for them no longer.
fn goes_on_at(p: &Page) -> Option<Instant> {
    let f = p.part_ref::<First>()?;
    f.begun.map(|b| b + SHEETS)
}
/// Whether the program has been told.
pub fn is_told(p: &Page) -> bool {
    p.part_ref::<First>().is_some_and(|f| f.how == How::Told)
}
/// Whether the tree has grown enough since it was last looked at, so that
/// nothing more is to be read before somebody asks.
pub fn is_due(p: &Page) -> bool {
    let f = p.part_ref::<First>();
    let next = f.map_or(0, |f| f.next).max(NODES);
    p.scripts.sheets == 0
        && !is_told(p)
        && p.dom.table_len() >= next
        && f.is_none_or(|f| f.may_look(p.tasks.now()))
}

/// Whether scripts that could as well have come later wait: those that are
/// `async`, or that a script asked for, and all that comes after the end of the
/// document. A page has megabytes of them, and what they do is seldom seen on
/// its first screen.
///
/// Once that is there they still let the parser go first with all it has. On a
/// slow device the document is there long before it is read, and scripts that
/// come from elsewhere count on what stands at its end.
pub fn holds_scripts(p: &Page) -> bool {
    p.options.early
        && p.part_ref::<First>()
            .is_none_or(|f| !f.is_free || f.goes_on)
}
fn let_scripts_run(vm: &mut Vm) {
    let p = page(vm);
    if !std::mem::replace(&mut p.part::<First>().is_free, true) {
        crate::script::run_held(vm);
    }
}
/// To be called again and again while the page works.
pub fn see_to_scripts(vm: &mut Vm) {
    let p = page(vm);
    if !p.options.early {
        return;
    }
    let held = holds_scripts(p);
    let goes_on = !reader::stands(vm);
    let p = page(vm);
    p.part::<First>().goes_on = goes_on;
    let now = p.tasks.now();
    let begun = *p.part::<First>().begun.get_or_insert(now);
    if now >= begun + HELD {
        let_scripts_run(vm);
    }
    // Those that came while the parser had something to read.
    let p = page(vm);
    if held && !holds_scripts(p) {
        crate::script::run_held(vm);
    }
}

/// True once, when the page can be shown for the first time. Costs next to
/// nothing while nothing has changed.
pub fn ask(vm: &mut Vm) -> bool {
    let p = page(vm);
    if !crate::boxes::is_on(p) {
        let_scripts_run(vm);
        return false;
    }
    if p.scripts.sheets > 0 {
        return false;
    }
    match p.part::<First>().how {
        How::Told => return false,
        How::Fonts(until) => {
            return (p.tasks.now() >= until || !crate::fonts::are_coming(vm)) && tell(vm);
        }
        How::Wanted => {}
    }
    let version = p.dom.version;
    let stage = reader::stage(vm);
    let is_read = stage != Stage::Reading;
    note_changes(page(vm), stage == Stage::Loaded);
    let stands = is_read || reader::stands(vm);
    let p = page(vm);
    let due = is_due(p);
    let last = p.part::<First>().last;
    let now = p.tasks.now();
    // What the end of the document has to wait for is this look.
    let is_held = !p.part::<First>().is_free;
    let is_new = is_read && is_held
        || last.is_none_or(|l| {
            // Once a page rests nothing is held up by a look.
            is_read && !l.rests && rests(p) || now >= l.again() && l.version != version
        });
    if !(due || stands && is_new) {
        return false;
    }
    let from = kobo_js::clock::now();
    let rests = is_read && rests(p);
    // Somebody may have tapped what was read before. The next look goes on.
    // Where drawing costs little, whatever there is may be seen while the page
    // has to wait anyway.
    let is_all = is_read || stands && p.options.draws_often;
    let there = crate::boxes::giving_way(vm, |vm| look(vm, is_all, rests));
    let p = page(vm);
    p.part::<First>().is_broken = there.is_none();
    let Some((there, more)) = there else {
        return false;
    };
    if there == There::Nothing {
        let version = p.dom.version;
        let nodes = p.dom.table_len();
        let now = p.tasks.now();
        let f = p.part::<First>();
        f.next = (nodes.max(NODES) as f32 * more) as usize;
        f.note(Look {
            version,
            nodes,
            at: now,
            took: kobo_js::clock::now() - from,
            rests,
        });
        if is_read {
            let_scripts_run(vm);
        }
        return false;
    }
    if there == There::Shapes || !crate::fonts::are_coming(vm) {
        return tell(vm);
    }
    let p = page(vm);
    let until = p.tasks.now()
        + match p.options.draws_often {
            true => FONTS_AT_LITTLE_COST,
            false => FONTS,
        };
    p.part::<First>().how = How::Fonts(until);
    false
}
fn tell(vm: &mut Vm) -> bool {
    page(vm).part::<First>().how = How::Told;
    // Where its pictures go is known by now. Those that wait to be near would
    // else do so until the next frame, which is far off while there are
    // scripts to run.
    let _ = crate::image::look_near(vm);
    crate::image::hurry(vm);
    let_scripts_run(vm);
    true
}
/// When whoever sleeps has to come back and ask again at the latest.
pub fn until(p: &Page) -> Option<Instant> {
    let f = p.part_ref::<First>()?;
    match f.how {
        How::Fonts(until) => Some(until),
        How::Told => None,
        How::Wanted if f.is_broken => Some(p.tasks.now()),
        How::Wanted if !p.options.early => None,
        How::Wanted => {
            let now = p.tasks.now();
            let held = f.begun.filter(|_| !f.is_free).map(|b| b + HELD);
            let last = f.last.filter(|_| p.scripts.sheets == 0);
            let changed = last.filter(|l| l.version != p.dom.version);
            let over = last.filter(|l| !l.rests).and(f.begun).map(|b| b + HELD);
            let still = last.filter(|l| !l.rests).and(settles(p));
            let sheets = goes_on_at(p).filter(|_| has_enough(p));
            let all = [held, changed.map(|l| l.again()), over, still, sheets];
            all.into_iter().flatten().filter(|t| *t > now).min()
        }
    }
}

fn note_changes(p: &mut Page, has_loaded: bool) {
    let (version, now) = (p.dom.version, p.tasks.now());
    let f = p.part::<First>();
    if f.still.is_none_or(|(v, _)| v != version) {
        f.still = Some((version, now));
    }
    if has_loaded {
        f.loaded.get_or_insert(now);
    }
}
/// When a page that has loaded counts as being what it will be.
fn settles(p: &Page) -> Option<Instant> {
    let f = p.part_ref::<First>()?;
    let loaded = f.loaded?;
    let is_wanted = p.wire.borrow().is_wanted();
    let since = f.still.map_or(loaded, |(_, t)| t.max(loaded));
    Some((since + if is_wanted { ASKS } else { STILL }).min(loaded + LOADED))
}

/// Whether a page has nothing left to do that could put something on it, or
/// has had time enough for it.
fn rests(p: &Page) -> bool {
    let now = p.tasks.now();
    let begun = p.part_ref::<First>().and_then(|f| f.begun);
    let is_far = |t: Instant| t > now + SOON;
    // One whose scripts are off does nothing of what they still had to do.
    let has_run =
        p.scripts.count() == 0 && !p.tasks.has_ready() && p.tasks.next_timer().is_none_or(is_far);
    let is_done = (has_run || !p.scripting) && !p.wire.borrow().is_wanted();
    is_done || settles(p).is_some_and(|t| now >= t) || begun.is_some_and(|b| now >= b + HELD)
}
/// What there is of a first screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum There {
    Nothing,
    /// Only what needs no fonts.
    Shapes,
    Text,
}
/// Looks for the first screen, and if it is not there, tells how much larger
/// the tree should be before anybody looks again.
fn look(vm: &mut Vm, is_read: bool, rests: bool) -> (There, f32) {
    let rests = rests || is_read && page(vm).options.draws_often;
    let mut more = MORE[1];
    let seen = flow::read(vm, |vm, tree| {
        let d = tree.page()?;
        // All there is may have a place of its own.
        let reached = place(d).unwrap_or(0.0);
        let wanted = DOWN * d.view()[1];
        let is_far = reached >= wanted;
        more = (wanted / reached.max(1.0)).clamp(MORE[0], MORE[1]);
        if !is_far && !is_read {
            return Some(There::Nothing);
        }
        let wanted = match () {
            () if is_far => LINES,
            () if rests => 1,
            () => SHORT,
        };
        if lines(vm, d, d.view()[1], wanted) >= wanted {
            return Some(There::Text);
        }
        // Text that begins below the screen is all there is when nothing more
        // comes.
        Some(match () {
            () if !rests => There::Nothing,
            () if has_marks(vm, d) => There::Shapes,
            () if lines(vm, d, f32::INFINITY, 1) > 0 => There::Text,
            () => There::Nothing,
        })
    });
    (seen.flatten().unwrap_or(There::Nothing), more)
}
/// How far down the last thing stands that has been read. What is placed by
/// itself may be anywhere, so it does not count.
fn place(d: Shown) -> Option<f32> {
    let mut work = vec![(d.root()?, false)];
    while let Some((id, is_done)) = work.pop() {
        if !is_done {
            if !d.look(id).is_out() {
                work.push((id, true));
                work.extend(d.kids(id).iter().map(|k| (*k, false)));
            }
            continue;
        }
        if d.is_in_lines(id) || matches!(d.kind(id), Kind::Text(_)) {
            let wide = |f: &kobo_flow::Fragment| f.size[0] > 0.0 && f.size[1] > 0.0;
            if let Some(f) = d.fragments(id).iter().rev().find(|f| wide(f)) {
                return Some(f.at[1]);
            }
            continue;
        }
        let [_, y, w, h] = d.rect(id);
        if w > 0.0 && h > 0.0 {
            return Some(y);
        }
    }
    None
}
/// How many lines of text can be seen from the top of the page down to `end`.
/// Nothing is counted once there are `most`.
fn lines(vm: &mut Vm, d: Shown, end: f32, most: usize) -> usize {
    let mut found: Vec<f32> = Vec::new();
    // Boxes whose insides are known to be seen.
    let mut open = HashSet::new();
    let mut work: Vec<Id> = d.root().into_iter().collect();
    while let Some(id) = work.pop() {
        work.extend(d.kids(id).iter().rev());
        if !matches!(d.kind(id), Kind::Text(_)) {
            continue;
        }
        let mut seen = None;
        for f in d.fragments(id) {
            let [x, y] = f.at;
            let is_on = x + f.size[0] > 0.0 && x < d.view()[0] && y >= 0.0 && y < end;
            // Letters of other sizes stand on the same line.
            let is_new = found.iter().all(|b| (b - f.base).abs() > 2.0);
            if !is_on || !is_new || f.size[0] <= 0.0 {
                continue;
            }
            if !*seen.get_or_insert_with(|| is_seen(vm, d, id, &mut open)) {
                break;
            }
            found.push(f.base);
            if found.len() >= most {
                return found.len();
            }
        }
    }
    found.len()
}
/// Whether there is anything on the screen but text: a picture, or a box that
/// has a colour or an edge. The colour of the page itself is not anything.
///
/// Some pages never have more, and some have only a grey shape for what a
/// script never brings. Whoever waits for one should still see that it is there.
fn has_marks(vm: &mut Vm, d: Shown) -> bool {
    let mut open = HashSet::new();
    let mut work: Vec<Id> = d.root().into_iter().collect();
    while let Some(id) = work.pop() {
        work.extend(d.kids(id).iter().rev());
        let is_picture = matches!(d.kind(id), Kind::Replaced(_));
        if !is_picture && !matches!(d.kind(id), Kind::Box) || d.is_in_lines(id) && !is_picture {
            continue;
        }
        let [x, y, w, h] = d.rect(id);
        let is_on = x + w > 0.0 && x < d.view()[0] && y + h > 0.0 && y < d.view()[1];
        if !is_on || w <= 1.0 || h <= 1.0 {
            continue;
        }
        let is_drawn = is_picture
            || match d.source(id) {
                Some(Source::Element(n)) => !is_page(vm, n) && has_colour(vm, d, id),
                _ => false,
            };
        if is_drawn && is_seen(vm, d, id, &mut open) {
            return true;
        }
    }
    false
}
/// Whether an element is the page as a whole, whose colour lies behind all.
fn is_page(vm: &mut Vm, n: NodeId) -> bool {
    let whole = [local_name!("html"), local_name!("body")];
    whole.iter().any(|name| page(vm).dom.is_html(n, name))
}
fn has_colour(vm: &mut Vm, d: Shown, id: Id) -> bool {
    let Some(k) = d.key(vm, id) else {
        return false;
    };
    let colour = cascade::named(vm, k, "background-color");
    let colour = crate::scene::read::color(&colour);
    colour.is_some_and(|c| c.0[3] > 0)
        || &*cascade::named(vm, k, "background-image") != "none"
        || d.place(id).border.iter().any(|e| *e > 0.0)
}
/// Whether text is not hidden, by itself or by something it is in. Pages often
/// hide all of themselves until a script has run, and have text for those who
/// listen to them in boxes of one dot.
fn is_seen(vm: &mut Vm, d: Shown, id: Id, open: &mut HashSet<Id>) -> bool {
    let Some(k) = d.key(vm, id) else {
        return false;
    };
    if &*cascade::named(vm, k, "visibility") != "visible" {
        return false;
    }
    let mut at = d.parent(id);
    let mut way = Vec::new();
    // What has a place of its own is only cut by what it is measured from, and
    // by what that is in. Often it is all there is, in a page of no height.
    let mut until = None;
    while at != kobo_flow::PAGE && !open.contains(&at) {
        let look = d.look(at);
        let [w, h] = d.place(at).size;
        until = until.filter(|&u| u != at);
        let is_cut =
            until.is_none() && look.overflow != [Overflow::Visible; 2] && !d.is_in_lines(at);
        if is_cut && (w <= 1.0 || h <= 1.0) {
            return false;
        }
        if let Some(k) = d.key(vm, at) {
            if cascade::named(vm, k, "opacity").parse() == Ok(0.0f32) {
                return false;
            }
        }
        if until.is_none() {
            way.push(at);
            until = look.is_out().then(|| d.place(at).holder);
        }
        at = d.parent(at);
    }
    open.extend(way);
    true
}

#[cfg(test)]
mod tests;
