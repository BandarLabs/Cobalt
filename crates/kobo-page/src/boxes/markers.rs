//! Buttons that scroll an element, and marks that lead to places in it.
//!
//! Both are pseudo-elements that do not stand in the element they are made
//! for: buttons and the group of the marks stand beside what is scrolled, and
//! the marks of all that is in there stand in that group. So they are made
//! once all other boxes are there. Which button leads anywhere and which mark
//! is the one for what is seen is only known when all that is laid out, and
//! then the styles of those that are otherwise now are asked once more.

use super::counters::Counters;
use super::look::{self, Dress, Shows, Trade};
use super::scroll::{self, Pane, SIDES as EDGES};
use super::snap::Going;
use super::{glide, Boxes, Work};
use crate::css::cascade::{self, Mode};
use crate::css::{lays, matching, props, steers};
use crate::page::{page, Page, Part};
use kobo_dom::select::State;
use kobo_dom::{local_name, NodeId, Text};
use kobo_flow::style::{Overflow, Position};
use kobo_flow::{Id, Kind};
use kobo_js::shape::{QuickMap, QuickSet};
use kobo_js::Vm;
use std::any::Any;
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::LazyLock;

/// Where a mark stands to the one for what is seen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stand {
    Before,
    Now,
    After,
}
impl Stand {
    fn of(o: Ordering) -> Stand {
        match o {
            Ordering::Less => Stand::Before,
            Ordering::Equal => Stand::Now,
            Ordering::Greater => Stand::After,
        }
    }
}
/// Which of them something is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Group,
    Mark,
    /// The one for a side, from the upper one on.
    Button(u8),
    /// The mark of a column of the text.
    Column(Stand),
}

/// The numbers that these have among the boxes of an element.
pub const GROUP: u8 = 16;
const MARK: u8 = 17;
const BUTTON: u8 = 18;
const LAST_BUTTON: u8 = 21;
const COLUMN: u8 = 32;
/// So many columns of one text have marks, so that each has a number.
const MOST_COLUMNS: usize = 200;
/// So many marks are made in a document, and so many links looked after.
const MOST: usize = 1000;
/// So many boxes are passed on the way to what scrolls the marks.
const PATIENCE: usize = 1_000_000;
/// How often the styles are asked again after a layout. Each time could tell
/// of other states, as a page may have a button take the room that it needs.
const ROUNDS: usize = 3;
/// How much of what is seen goes by at the press of a button.
const PAGE_SHARE: f64 = 0.85;

type One = (NodeId, u8);

/// The boxes that an element has of this kind.
#[derive(Default)]
pub(super) struct Own {
    /// By their numbers, from that of the group on.
    ids: [Option<Id>; 6],
    columns: Vec<Id>,
    /// Its columns are to have marks. How many there are is found by laying
    /// them out.
    wants_columns: bool,
    count: usize,
    /// The column that is seen, below none if a mark before them is meant.
    column: i32,
    /// Its styles speak of buttons.
    has_buttons: bool,
    is_after: bool,
    /// The marks in its group, in the order of the page.
    marks: Vec<One>,
    /// The one of these that was pressed last, and where that leads. It is the
    /// one that is seen for as long as nobody scrolls elsewhere.
    chosen: Option<(One, (f64, f64))>,
}
impl Own {
    pub fn boxes(self) -> Vec<Id> {
        self.ids.into_iter().flatten().chain(self.columns).collect()
    }
    /// The boxes that stand before the element and after it.
    pub fn around(&self, m: kobo_flow::style::Mode) -> (Option<Id>, Vec<Id>) {
        let mode = Mode {
            vertical: m.vertical,
            block_from_far: m.from_right,
            upward: false,
            right_to_left: m.reversed,
            upright: false,
        };
        let group = self.ids[0];
        let sides = ["block-start", "inline-start", "inline-end", "block-end"];
        let buttons = sides.iter().filter_map(|s| {
            let i = steers::side(s, &mode)?;
            *self.ids.get(usize::from(BUTTON - GROUP) + i)?
        });
        let after = buttons.chain(group.filter(|_| self.is_after)).collect();
        (group.filter(|_| !self.is_after), after)
    }
}

/// What the styles may ask about them. It stands apart, since styles are asked
/// for while the boxes are being made.
#[derive(Default)]
struct Stands {
    /// The sides of what is scrolled where there is more.
    open: QuickMap<NodeId, [bool; 4]>,
    marks: QuickMap<NodeId, Stand>,
    links: QuickMap<NodeId, Stand>,
    /// A pointer over the element itself need not be over its mark.
    hovered: Option<One>,
    hovered_group: Option<NodeId>,
    /// How far all was scrolled when this was found out.
    at: Vec<(f64, f64)>,
    /// It is being found out.
    busy: bool,
    /// A click on one of them is just being told of.
    pressed: bool,
}
impl Part for Stands {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.open.retain(|n, _| !gone(*n));
        self.marks.retain(|n, _| !gone(*n));
        self.links.retain(|n, _| !gone(*n));
        if self.hovered.is_some_and(|(n, _)| gone(n)) {
            self.hovered = None;
            self.hovered_group = None;
        }
        self.hovered_group = self.hovered_group.filter(|&n| !gone(n));
    }
}
fn is_stand(at: Option<Stand>, s: State) -> bool {
    match s {
        State::TargetBefore => at == Some(Stand::Before),
        State::TargetCurrent => at == Some(Stand::Now),
        State::TargetAfter => at == Some(Stand::After),
        _ => false,
    }
}
/// Whether one of these parts of an element is in a state.
pub fn is_in(p: &Page, n: NodeId, which: Which, s: State) -> bool {
    let all = p.part_ref::<Stands>();
    if matches!(s, State::Hover) {
        return all.is_some_and(|a| match which {
            Which::Group => a.hovered_group == Some(n),
            Which::Mark => a.hovered == Some((n, MARK)),
            Which::Button(i) => a.hovered == Some((n, BUTTON + i)),
            // Several columns can share one style for their position.
            Which::Column(_) => false,
        });
    }
    match which {
        Which::Group => false,
        Which::Mark => is_stand(all.and_then(|a| a.marks.get(&n).copied()), s),
        Which::Column(at) => is_stand(Some(at), s),
        Which::Button(i) => {
            let open = all.and_then(|a| a.open.get(&n)?.get(usize::from(i)).copied());
            let open = open.unwrap_or(true);
            match s {
                State::Enabled => open,
                State::Disabled => !open,
                _ => false,
            }
        }
    }
}
/// The states that links have as marks.
pub fn knows(p: &Page, n: NodeId, s: State) -> Option<bool> {
    let is_one = matches!(
        s,
        State::TargetBefore | State::TargetCurrent | State::TargetAfter
    );
    is_one.then(|| {
        let all = p.part_ref::<Stands>();
        is_stand(all.and_then(|a| a.links.get(&n).copied()), s)
    })
}
/// Whether a button leads nowhere. `None` for what is no button.
pub fn is_shut(p: &Page, n: NodeId, i: u8) -> Option<bool> {
    let side = i.checked_sub(BUTTON).filter(|i| *i < 4)?;
    Some(is_in(p, n, Which::Button(side), State::Disabled))
}

static CONTENT: LazyLock<u16> = LazyLock::new(|| props::id("content"));
static LEADS: LazyLock<u16> = LazyLock::new(|| props::id("scroll-target-group"));
static MARGINS: LazyLock<[u16; 4]> =
    LazyLock::new(|| EDGES.map(|s| props::id(&format!("scroll-margin-{s}"))));

/// An element with a box is looked at: whether something is to be made for it
/// here, and whether its links are marks.
pub(super) fn meet(vm: &mut Vm, b: &mut Boxes, n: NodeId, made: u8) {
    if made & lays::STEERS != 0 {
        b.parts.entry(n).or_default();
    }
    if cascade::names(vm, (n, 0)).has(*LEADS) {
        b.leads.insert(n);
    }
}

impl Boxes {
    pub(super) fn part_id(&self, (n, i): One) -> Option<Id> {
        let own = self.parts.get(&n)?;
        match i.checked_sub(COLUMN) {
            Some(c) => own.columns.get(usize::from(c)).copied(),
            None => *own.ids.get(usize::from(i.checked_sub(GROUP)?))?,
        }
    }
    /// What a box with such a number is.
    pub(crate) fn which_of(&self, n: NodeId, i: u8) -> Option<Which> {
        Some(match i {
            GROUP => Which::Group,
            MARK => Which::Mark,
            BUTTON..=LAST_BUTTON => Which::Button(i - BUTTON),
            COLUMN.. => {
                let now = self.parts.get(&n)?.column;
                Which::Column(Stand::of(i32::from(i - COLUMN).cmp(&now)))
            }
            _ => return None,
        })
    }
    /// How many columns there are in an element, and how far it is from the
    /// start of one to that of the next.
    fn columns_in(&self, p: &Page, n: NodeId) -> (usize, f64) {
        let id = self.rec(n).and_then(|r| r.id);
        let Some((d, id)) = self.doc(p, n).zip(id) else {
            return (0, 0.0);
        };
        let gaps = d.flow.between_columns(id).iter();
        let mut all: Vec<f32> = gaps.map(|g| g[0]).collect();
        all.sort_unstable_by(f32::total_cmp);
        all.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        let step = match all[..] {
            [a, b, ..] => b - a,
            [a] => a,
            [] => 0.0,
        };
        ((all.len() + 1).min(MOST_COLUMNS), f64::from(step))
    }
}

fn number_of(vm: &mut Vm, which: Which) -> u16 {
    cascade::pseudo(vm, &Rc::new(steers::name_of(which)))
}

// ---- Making them ----

impl Work<'_> {
    /// By which the styles of one of these are known.
    pub(super) fn part_number(&mut self, (n, i): One) -> u16 {
        let which = self.b.which_of(n, i).unwrap_or(Which::Group);
        number_of(self.vm, which)
    }
    /// Makes the buttons and marks of a document, and takes away those that are
    /// not wanted any more.
    pub(super) fn steer(&mut self, doc: NodeId) {
        if self.b.parts.is_empty() {
            return;
        }
        let dom = &page(self.vm).dom;
        let keys = self.b.parts.keys().copied();
        let mut all: Vec<NodeId> = keys.filter(|n| dom.node(*n).doc == doc).collect();
        if all.is_empty() {
            return;
        }
        dom.sort(&mut all, |n| *n);
        for &n in &all {
            self.make_beside(n);
        }
        let mut lists: QuickMap<NodeId, Vec<One>> = QuickMap::default();
        let (mut left, mut patience) = (MOST, PATIENCE);
        for &n in &all {
            let around = self.scroller_of(n, &mut patience);
            if self.make_mark((n, MARK), around.filter(|_| left > 0)) {
                left -= 1;
                if let Some(s) = around {
                    lists.entry(s).or_default().push((n, MARK));
                }
            }
            // The columns of a text that scrolls by itself lead to places in
            // that, and not in what it is in.
            let into = match self.has_group(n) {
                true => Some(n),
                false => around,
            };
            let many = self.make_columns(n, into.filter(|_| left > 0));
            left = left.saturating_sub(many);
            if let Some(s) = into.filter(|_| many > 0) {
                let list = lists.entry(s).or_default();
                list.extend((0..many).map(|i| (n, COLUMN + i as u8)));
            }
        }
        for &n in &all {
            let marks = lists.remove(&n).unwrap_or_default();
            let ids: Vec<Id> = marks.iter().filter_map(|m| self.b.part_id(*m)).collect();
            let Some(own) = self.b.parts.get_mut(&n) else {
                continue;
            };
            own.marks = marks;
            let group = own.ids[0];
            if let Some((d, g)) = self.doc_of(n).zip(group) {
                d.flow.set_kids(g, ids);
            }
        }
        self.gather_all();
    }
    fn has_group(&self, n: NodeId) -> bool {
        let own = self.b.parts.get(&n);
        own.is_some_and(|o| o.ids[0].is_some())
    }
    /// The nearest element around one that scrolls it and has a group for the
    /// marks in it.
    fn scroller_of(&mut self, n: NodeId, patience: &mut usize) -> Option<NodeId> {
        let mut position = self.b.dress(n)?.look.position;
        let mut at = n;
        loop {
            *patience = patience.checked_sub(1)?;
            let Some(u) = self.around(at) else {
                // The page scrolls what is placed in it by hand, but not what
                // stays in the window.
                let is_in = at != n && position != Position::Fixed;
                return Some(at).filter(|a| is_in && self.has_group(*a));
            };
            at = u;
            let Some(r) = self.b.rec(u).filter(|r| r.id.is_some()) else {
                continue;
            };
            let Some(look) = r.dress.as_ref().map(|d| &d.look) else {
                continue;
            };
            let holds = match position {
                Position::Fixed => look.holds_fixed,
                Position::Absolute => look.holds_absolute(),
                _ => true,
            };
            if !holds {
                continue;
            }
            position = look.position;
            if look.overflow.into_iter().any(Overflow::scrolls) && self.has_group(u) {
                return Some(u);
            }
        }
    }
    /// The group of an element and its buttons, which stand beside it.
    fn make_beside(&mut self, n: NodeId) {
        let made = cascade::moving(self.vm, (n, 0)).made & lays::STEERS != 0;
        let outer = self.b.rec(n).and_then(|r| r.dress.clone());
        let Some(outer) = outer.filter(|_| made) else {
            let had = self.b.parts.remove(&n).map_or(Vec::new(), Own::boxes);
            if had.is_empty() {
                return;
            }
            if let Some(d) = self.doc_of(n) {
                had.into_iter().for_each(|id| d.remove(id));
            }
            return self.stand_beside(n);
        };
        let up = self.around(n);
        let is_root = up.is_none();
        let mut at = up;
        while let Some(u) = at.filter(|u| !self.b.has_box(*u)) {
            at = self.around(u);
        }
        let is_item = self.b.dress(at.unwrap_or(n)).is_some_and(|d| {
            let display = d.look.display;
            display.is_flex() || display.is_grid()
        });
        let scrolls = outer.look.overflow.into_iter().any(Overflow::scrolls);
        let scrolls = is_root || scrolls && self.b.has_box(n);
        let group = cascade::named(self.vm, (n, 0), "scroll-marker-group");
        let is_after = group.starts_with("after");
        let has_group = scrolls && &*group != "none";
        let old = self.b.parts.get(&n).map(|o| (o.ids, o.is_after));
        let (had, was_after) = old.unwrap_or_default();
        let mut ids = had;
        let mut has_buttons = false;
        for i in [GROUP, BUTTON, BUTTON + 1, BUTTON + 2, LAST_BUTTON] {
            let slot = usize::from(i - GROUP);
            let which = match i {
                GROUP => Which::Group,
                i => Which::Button(i - BUTTON),
            };
            let number = number_of(self.vm, which);
            let wanted = match i {
                GROUP => has_group,
                _ => cascade::names(self.vm, (n, number)).has(*CONTENT),
            };
            has_buttons |= wanted && i != GROUP;
            let trade = match (i, is_item) {
                (GROUP, false) => Trade::Mark,
                (GROUP, true) => Trade::MarkItem,
                (_, false) => Trade::Pusher,
                (_, true) => Trade::PusherItem,
            };
            let before = ids[slot];
            ids[slot] = match wanted {
                true => self.make_part((n, i), number, trade, &outer, before),
                false => self.drop_part((n, i), before),
            };
        }
        if let Some(own) = self.b.parts.get_mut(&n) {
            own.ids = ids;
            own.is_after = is_after;
            own.has_buttons = has_buttons;
        }
        if ids != had || is_after != was_after && ids[0].is_some() {
            self.stand_beside(n);
        }
    }
    /// The boxes beside an element are others now, so what is around it has to
    /// be asked for its own again.
    fn stand_beside(&mut self, n: NodeId) {
        match self.around(n) {
            Some(up) => self.gather_later(up),
            None => _ = self.gathers.insert(n),
        }
    }
    /// The mark of an element in the group of what scrolls it. Whether it has
    /// one.
    fn make_mark(&mut self, one: One, group: Option<NodeId>) -> bool {
        let n = one.0;
        let outer = self.b.rec(n).filter(|r| r.id.is_some());
        let outer = outer.and_then(|r| r.dress.clone());
        let Some(had) = self.b.parts.get(&n).map(|o| o.ids[1]) else {
            return false;
        };
        let number = number_of(self.vm, Which::Mark);
        let wanted = cascade::names(self.vm, (n, number)).has(*CONTENT);
        let id = match (outer, group.filter(|_| wanted)) {
            (Some(outer), Some(g)) => {
                let trade = self.trade_in(g);
                self.make_part(one, number, trade, &outer, had)
            }
            _ => self.drop_part(one, had),
        };
        if let Some(own) = self.b.parts.get_mut(&n) {
            own.ids[1] = id;
        }
        id.is_some()
    }
    /// Whether what stands in the group of an element is an item there.
    fn trade_in(&mut self, n: NodeId) -> Trade {
        let id = self.b.part_id((n, GROUP));
        let made = self.doc_of(n).and_then(|d| d.made.get(&id?));
        match made.map(|d| d.look.display) {
            Some(d) if d.is_flex() || d.is_grid() => Trade::MarkItem,
            _ => Trade::Mark,
        }
    }
    /// The marks of the columns of an element, and how many there are.
    fn make_columns(&mut self, n: NodeId, group: Option<NodeId>) -> usize {
        let outer = self.b.rec(n).and_then(|r| r.dress.clone());
        let outer = outer.filter(|d| d.look.columns.is_some());
        let Some(own) = self.b.parts.get_mut(&n) else {
            return 0;
        };
        if outer.is_none() && own.columns.is_empty() {
            own.wants_columns = false;
            return 0;
        }
        let (had, many) = (std::mem::take(&mut own.columns), own.count);
        let mut wanted = false;
        if outer.is_some() && group.is_some() {
            for s in [Stand::Before, Stand::Now, Stand::After] {
                let number = number_of(self.vm, Which::Column(s));
                wanted |= cascade::names(self.vm, (n, number)).has(*CONTENT);
            }
        }
        let mut ids = Vec::new();
        if let (Some(outer), Some(g)) = (outer, group.filter(|_| wanted)) {
            let trade = self.trade_in(g);
            for i in 0..many.min(MOST_COLUMNS) {
                let one = (n, COLUMN + i as u8);
                let number = self.part_number(one);
                let old = had.get(i).copied();
                match self.make_part(one, number, trade, &outer, old) {
                    Some(id) => ids.push(id),
                    None => break,
                }
            }
        }
        // One that its styles took away just now is gone, and is left alone.
        for (i, id) in had.into_iter().enumerate().skip(ids.len()) {
            self.drop_part((n, COLUMN + i.min(MOST_COLUMNS) as u8), Some(id));
        }
        let many = ids.len();
        if let Some(own) = self.b.parts.get_mut(&n) {
            own.columns = ids;
            own.wants_columns = wanted;
        }
        many
    }
    /// Makes one of these boxes, or gives the one there is its new looks.
    fn make_part(
        &mut self,
        one: One,
        number: u16,
        trade: Trade,
        outer: &Rc<Dress>,
        had: Option<Id>,
    ) -> Option<Id> {
        let n = one.0;
        let rules = cascade::moving(self.vm, (n, number));
        let doc = page(self.vm).dom.node(n).doc;
        let mut d = self.b.docs.remove(&doc)?;
        let dress = look::dress(
            self.vm,
            &mut d.wardrobe,
            &mut d.flow,
            (n, number),
            trade,
            &rules,
            Some(outer),
            None,
        );
        self.b.docs.insert(doc, d);
        let says = match dress.shows {
            Shows::None => None,
            _ if one.1 == GROUP => Some((None, Kind::Box)),
            _ => self.said(one, &dress),
        };
        let Some((text, kind)) = says else {
            return self.drop_part(one, had);
        };
        if dress.anchored {
            self.b.anchored.insert(one);
        } else {
            self.b.anchored.remove(&one);
        }
        if matches!(&*dress.anchor_name, "" | "none") {
            self.b.named.remove(&one);
        } else {
            self.b.named.insert(one);
        }
        let d = self.doc_of(n)?;
        let id = match had {
            Some(id) => {
                d.flow.set_look(id, dress.look.clone());
                d.flow.set_kind(id, kind);
                id
            }
            None => d.add(kind, dress.look.clone(), one),
        };
        d.made.insert(id, dress.clone());
        if let Some(text) = text {
            self.own_text(n, id, &text, &dress);
        }
        Some(id)
    }
    /// Takes one away if there is one. There is none afterwards.
    fn drop_part(&mut self, one: One, had: Option<Id>) -> Option<Id> {
        self.b.counted.remove(&one);
        if let Some(id) = had {
            self.b.anchored.remove(&one);
            self.b.named.remove(&one);
            // Its number may be that of another box by now.
            if let Some(d) = self.doc_of(one.0).filter(|d| d.of(id) == Some(one)) {
                d.remove(id);
            }
        }
        None
    }

    /// Writes the counters in what stands before an element, or after it.
    pub(super) fn say_beside(
        &mut self,
        c: &mut Counters,
        n: NodeId,
        depth: usize,
        before: bool,
        all: &QuickMap<One, Rc<Dress>>,
    ) {
        let Some(own) = self.b.parts.get(&n) else {
            return;
        };
        let has_group = own.ids[0].is_some() && own.is_after != before;
        let marks = match has_group {
            true => own.marks.clone(),
            false => Vec::new(),
        };
        if !before {
            for i in BUTTON..=LAST_BUTTON {
                self.say_part(c, (n, i), depth, all);
            }
        }
        if has_group {
            self.say_part(c, (n, GROUP), depth, all);
            for m in marks {
                self.say_part(c, m, depth + 1, all);
            }
            c.end(depth + 1);
        }
    }
    fn say_part(
        &mut self,
        c: &mut Counters,
        one: One,
        depth: usize,
        all: &QuickMap<One, Rc<Dress>>,
    ) {
        if let Some(id) = self.b.part_id(one) {
            let number = self.part_number(one);
            self.say_in(c, one, (id, number), depth, all);
        }
    }
}

// ---- What they stand for ----

/// What the buttons and marks of an element scroll.
fn pane_for(p: &Page, n: NodeId) -> Pane {
    let doc = p.dom.node(n).doc;
    match p.dom.document_element(doc) == Some(n) {
        true => Pane::Window(doc),
        false => Pane::Element(n),
    }
}
fn is_any(p: &Page) -> bool {
    let b = p.part_ref::<Boxes>();
    b.is_some_and(|b| !(b.parts.is_empty() && b.leads.is_empty()))
}
/// At the start of a frame, when all that is scrolled has moved.
pub fn in_frame(vm: &mut Vm) {
    let p = page(vm);
    if !steers::is_any() || !is_any(p) || !super::is_on(p) {
        return;
    }
    let Some(b) = p.part_ref::<Boxes>() else {
        return;
    };
    let mut at = vec![glide::bound_for(p, Pane::Window(p.main_doc()))];
    let mut all: Vec<NodeId> = b.parts.keys().chain(b.scrolls.keys()).copied().collect();
    all.sort_unstable();
    all.dedup();
    at.extend(all.into_iter().map(|n| glide::bound_for(p, pane_for(p, n))));
    let s = p.part::<Stands>();
    if s.at != at {
        s.at = at;
        crate::layout::refresh_for_script(vm);
        settle(vm);
    }
}
/// Finds out which buttons lead anywhere, how many columns there are and which
/// mark is the one for what is seen. Those that are otherwise now get other
/// looks.
pub fn settle(vm: &mut Vm) {
    let p = page(vm);
    if !steers::is_any() || !is_any(p) || super::is_half_done(p) {
        return;
    }
    if std::mem::replace(&mut p.part::<Stands>().busy, true) {
        return;
    }
    for _ in 0..ROUNDS {
        let new = look_around(vm);
        if new.is_empty() {
            break;
        }
        matching::look_at(vm, &new);
        let p = page(vm);
        super::restyled(p, &new);
        p.part::<Boxes>().seen_none();
        crate::layout::changed(p);
        super::refresh(vm);
        if super::is_half_done(page(vm)) {
            break;
        }
    }
    page(vm).part::<Stands>().busy = false;
}
/// The elements that have something here which is otherwise than before.
fn look_around(vm: &mut Vm) -> Vec<NodeId> {
    let Some(b) = page(vm).part_ref::<Boxes>() else {
        return Vec::new();
    };
    let mut all: Vec<NodeId> = b.parts.keys().copied().collect();
    all.sort_unstable();
    let mut new = QuickSet::default();
    for &n in &all {
        let p = page(vm);
        let own = p.part_ref::<Boxes>().and_then(|b| b.parts.get(&n));
        let Some((buttons, columns)) = own.map(|o| (o.has_buttons, o.wants_columns)) else {
            continue;
        };
        if buttons {
            let pane = pane_for(p, n);
            let open = open_sides(p, pane);
            let old = p.part::<Stands>().open.insert(n, open);
            if old.unwrap_or([true; 4]) != open {
                new.insert(n);
            }
        }
        if columns {
            let many = p.part_ref::<Boxes>().map_or(0, |b| b.columns_in(p, n).0);
            if let Some(own) = p.part::<Boxes>().parts.get_mut(&n) {
                if own.count != many {
                    own.count = many;
                    new.insert(n);
                }
            }
        }
    }
    for n in all {
        look_at_marks(vm, n, &mut new);
    }
    look_at_links(vm, &mut new);
    let mut new: Vec<NodeId> = new.into_iter().collect();
    new.sort_unstable();
    new
}
/// The sides on which there is more in what is scrolled.
fn open_sides(p: &mut Page, pane: Pane) -> [bool; 4] {
    let Some([x, y]) = scroll::room(p, pane) else {
        return [false; 4];
    };
    let at = glide::bound_for(p, pane);
    let more = |to: f64, from: f64| to - from >= 1.0;
    [
        more(at.1, y.0),
        more(x.1, at.0),
        more(y.1, at.1),
        more(at.0, x.0),
    ]
}
fn look_at_marks(vm: &mut Vm, n: NodeId, new: &mut QuickSet<NodeId>) {
    let p = page(vm);
    let own = p.part_ref::<Boxes>().and_then(|b| b.parts.get(&n));
    let Some((marks, chosen)) = own.map(|o| (o.marks.clone(), o.chosen)) else {
        return;
    };
    if marks.is_empty() {
        return;
    }
    let pane = pane_for(p, n);
    let chosen = chosen.filter(|c| c.1 == glide::bound_for(p, pane));
    let chosen = chosen.and_then(|c| marks.iter().position(|m| *m == c.0));
    let now = match chosen {
        Some(i) => i,
        None => {
            if let Some(own) = p.part::<Boxes>().parts.get_mut(&n) {
                own.chosen = None;
            }
            nearest(vm, pane, &marks)
        }
    };
    let p = page(vm);
    for (i, &(m, which)) in marks.iter().enumerate() {
        if which == MARK {
            let stand = Stand::of(i.cmp(&now));
            if p.part::<Stands>().marks.insert(m, stand) != Some(stand) {
                new.insert(m);
            }
        } else if which == COLUMN {
            // The marks of all its columns follow this one.
            let column = now as i32 - i as i32;
            if let Some(own) = p.part::<Boxes>().parts.get_mut(&m) {
                let column = column.clamp(-1, own.count as i32);
                if own.column != column {
                    own.column = column;
                    new.insert(m);
                }
            }
        }
    }
}
/// Links are marks of what they lead to where the styles of something around
/// them say so.
fn look_at_links(vm: &mut Vm, new: &mut QuickSet<NodeId>) {
    let p = page(vm);
    let b = p.part_ref::<Boxes>();
    let mut leads: Vec<NodeId> = b.map_or(Vec::new(), |b| b.leads.iter().copied().collect());
    let had = p.part_ref::<Stands>().is_some_and(|s| !s.links.is_empty());
    if leads.is_empty() && !had {
        return;
    }
    p.dom.sort(&mut leads, |n| *n);
    let mut stands: QuickMap<NodeId, Stand> = QuickMap::default();
    let mut left = MOST;
    for n in leads {
        let is_one = page(vm).dom.node(n).connected
            && &*cascade::named(vm, (n, 0), "scroll-target-group") == "auto";
        if !is_one {
            page(vm).part::<Boxes>().leads.remove(&n);
            continue;
        }
        let p = page(vm);
        let links = links_in(p, n, &mut left);
        let Some(pane) = links.iter().find_map(|l| scroll::pane_around(p, l.1)) else {
            continue;
        };
        let targets: Vec<One> = links.iter().map(|l| (l.1, MARK)).collect();
        let now = nearest(vm, pane, &targets);
        for (i, l) in links.iter().enumerate() {
            stands.insert(l.0, Stand::of(i.cmp(&now)));
        }
    }
    let p = page(vm);
    let s = p.part::<Stands>();
    let old = std::mem::replace(&mut s.links, stands);
    let mut any = false;
    for n in old.keys().chain(s.links.keys()) {
        if old.get(n) != s.links.get(n) {
            new.insert(*n);
            any = true;
        }
    }
    if any {
        // Selectors may ask for this of what is around others as well.
        p.states += 1;
    }
}
/// The links in an element that lead to places in the same page, with those.
fn links_in(p: &Page, n: NodeId, left: &mut usize) -> Vec<(NodeId, NodeId)> {
    let dom = &p.dom;
    let doc = dom.node(n).doc;
    let own = dom.document(doc).map_or("", |d| &*d.url);
    let own = own.split('#').next().unwrap_or("");
    let mut out = Vec::new();
    for a in dom.descendants(n) {
        if *left == 0 {
            break;
        }
        if !dom.is_html(a, &local_name!("a")) {
            continue;
        }
        let Some(to) = dom.attr(a, &local_name!("href")) else {
            continue;
        };
        *left -= 1;
        let to = to.trimmed().to_str();
        let Some((address, name)) = to.split_once('#') else {
            continue;
        };
        if !address.is_empty() && address != own {
            continue;
        }
        let place = dom.by_id(doc, &Text::from(name));
        out.extend(place.map(|t| (a, t)));
    }
    out
}

/// Where something leads to: how far its pane is scrolled then, if there is
/// room for that. A side of the pane can be kept clear of it, and so can its
/// own sides.
fn goal(vm: &mut Vm, pane: Pane, (n, which): One, pads: &[f64; 4]) -> Option<[f64; 2]> {
    let p = page(vm);
    let port = scroll::room_of(p, pane);
    let (vertical, back) = scroll::flows(p, pane).unwrap_or_default();
    let [(x, w), (y, h)] = match pane {
        Pane::Element(e) if e == n => [(0.0, 0.0); 2],
        _ => scroll::place_in(p, pane, n)?,
    };
    let b = p.part_ref::<Boxes>()?;
    if let Some(c) = which.checked_sub(COLUMN) {
        let mode = b.dress(n)?.look.mode;
        let (_, step) = b.columns_in(p, n);
        let far = f64::from(c) * step;
        let far = if mode.reversed { -far } else { far };
        let mut to = [x - pads[3], y - pads[0]];
        to[mode.line()] += far;
        return Some(to);
    }
    let align = b.snap(n).map(|s| s.align.clone());
    let align = align.filter(|a| !a.is_empty() && &**a != "none");
    let mut words = align.as_deref().unwrap_or("start").split(' ');
    let block = words.next().unwrap_or("start").to_string();
    let along = words.next().unwrap_or(&block).to_string();
    let names = cascade::names(vm, (n, 0));
    let more = match MARGINS.iter().any(|m| names.has(*m)) {
        true => EDGES.map(|s| scroll::length(vm, n, &format!("scroll-margin-{s}"), 0.0)),
        false => [0.0; 4],
    };
    let one = |i: usize| {
        let (near, far) = [(3, 1), (0, 2)][i];
        let (at, size) = [(x, w), (y, h)][i];
        let (from, end) = (at - more[near], at + size + more[far]);
        let (first, last) = (pads[near], port[i] - pads[far]);
        let word = match vertical == (i == 0) {
            true => &*block,
            false => &*along,
        };
        match (word, back[i]) {
            ("center", _) => (from + end - first - last) / 2.0,
            ("end", false) | ("start" | "none", true) => end - last,
            _ => from - first,
        }
    };
    Some([one(0), one(1)])
}
fn pads_of(vm: &mut Vm, pane: Pane) -> [f64; 4] {
    let p = page(vm);
    let port = scroll::room_of(p, pane);
    let Some(h) = scroll::holder(p, pane) else {
        return [0.0; 4];
    };
    EDGES.map(|s| {
        let all = port[usize::from(matches!(s, "top" | "bottom"))];
        scroll::length(vm, h, &format!("scroll-padding-{s}"), all)
    })
}
/// The place among these that is the one for what is seen: the nearest one, as
/// text goes on. One that is still to come counts from the middle of what is
/// seen on.
fn nearest(vm: &mut Vm, pane: Pane, all: &[One]) -> usize {
    let p = page(vm);
    let Some(room) = scroll::room(p, pane) else {
        return 0;
    };
    let at = glide::bound_for(p, pane);
    let at = [at.0, at.1];
    let port = scroll::room_of(p, pane);
    let (vertical, _) = scroll::flows(p, pane).unwrap_or_default();
    let block = usize::from(!vertical);
    let first = match room[block].1 - room[block].0 >= 1.0 {
        true => block,
        false => 1 - block,
    };
    // Where text begins at the far side, what is still to come is before it.
    let way = match room[first].0 < 0.0 && room[first].1 <= 0.0 {
        true => -1.0,
        false => 1.0,
    };
    let pads = pads_of(vm, pane);
    let mut best: Option<(usize, [f64; 4])> = None;
    for (i, &one) in all.iter().enumerate() {
        let Some(goal) = goal(vm, pane, one, &pads) else {
            continue;
        };
        let to = |k: usize| goal[k].max(room[k].0).min(room[k].1);
        let far = |x: f64, k: usize| (x - at[k]).abs().round();
        let is_ahead = (to(first) - at[first]) * way > port[first] / 2.0;
        let rank = [
            f64::from(u8::from(is_ahead)),
            far(to(first), first),
            far(to(1 - first), 1 - first),
            far(goal[first], first),
        ];
        if best.is_none_or(|b| rank < b.1) {
            best = Some((i, rank));
        }
    }
    best.map_or(0, |b| b.0)
}

// ---- Pressing them ----

/// The button or the mark of an element at a place in view, if nothing lies
/// over it.
pub fn under(vm: &mut Vm, n: NodeId, at: (f64, f64)) -> Option<One> {
    let p = page(vm);
    if !steers::is_any() || !is_any(p) {
        return None;
    }
    part_at(vm, n, at).filter(|&(_, i)| i != GROUP)
}

fn part_at(vm: &mut Vm, n: NodeId, at: (f64, f64)) -> Option<One> {
    let doc = page(vm).dom.node(n).doc;
    let found = crate::geometry::ask(vm, |b, p| b.at(p, doc, at, false))?;
    let first = found.iter().find(|f| f.is_touched)?;
    Some((n, first.part.filter(|_| first.node == n)?))
}

/// A mark stands in its group, even though the two belong to different
/// elements. Moving between a mark and its element changes only the part.
pub fn hover(vm: &mut Vm, over: Option<NodeId>, at: (f64, f64)) {
    if !steers::is_any() {
        return;
    }
    let p = page(vm);
    let Some(boxes) = p.part_ref::<Boxes>() else {
        return;
    };
    let target = over.filter(|n| boxes.parts.contains_key(n));
    if target.is_none() && p.part_ref::<Stands>().is_none_or(|s| s.hovered.is_none()) {
        return;
    }
    let hit = target.and_then(|n| part_at(vm, n, at));
    let p = page(vm);
    let group = hit.and_then(|one @ (n, i)| {
        if i == GROUP {
            return Some(n);
        }
        let b = p.part_ref::<Boxes>()?;
        let d = b.doc(p, n)?;
        let parent = d.flow.parent(b.part_id(one)?);
        d.of(parent).filter(|&(_, part)| part == GROUP).map(|x| x.0)
    });
    let s = p.part::<Stands>();
    if (s.hovered, s.hovered_group) == (hit, group) {
        return;
    }
    let moved = [s.hovered, hit].map(|h| h.map(|x| x.0));
    let mut changed: Vec<_> = moved
        .into_iter()
        .chain([s.hovered_group, group])
        .flatten()
        .collect();
    changed.sort_unstable();
    changed.dedup();
    s.hovered = hit;
    s.hovered_group = group;
    matching::look_at(vm, &changed);
    super::restyled(page(vm), &changed);
    crate::layout::changed(page(vm));
}
/// From when to when a click on one of them is told of.
pub fn press(p: &mut Page, on: bool) {
    p.part::<Stands>().pressed = on;
}
/// Whether that is so. The link that a mark belongs to is not followed then.
pub fn is_pressed(p: &Page) -> bool {
    p.part_ref::<Stands>().is_some_and(|s| s.pressed)
}
/// Goes where a button or a mark leads.
pub fn follow(vm: &mut Vm, one: One) {
    crate::layout::refresh_for_script(vm);
    let p = page(vm);
    let (n, which) = one;
    if let Some(i) = which.checked_sub(BUTTON).filter(|i| *i < 4) {
        let pane = pane_for(p, n);
        if !open_sides(p, pane)[usize::from(i)] {
            return;
        }
        let [w, h] = scroll::room_of(p, pane).map(|x| x * PAGE_SHARE);
        let (x, y) = glide::bound_for(p, pane);
        let to = match i {
            0 => (x, y - h),
            1 => (x + w, y),
            2 => (x, y + h),
            _ => (x - w, y),
        };
        scroll::go_as(vm, pane, to, Going::By, glide::Pace::Auto);
        return settle(vm);
    }
    let own = p.part_ref::<Boxes>().and_then(|b| {
        let mut all = b.parts.iter();
        all.find(|o| o.1.marks.contains(&one)).map(|o| *o.0)
    });
    let Some(scroller) = own else {
        return;
    };
    let pane = pane_for(p, scroller);
    let pads = pads_of(vm, pane);
    let Some([x, y]) = goal(vm, pane, one, &pads) else {
        return;
    };
    scroll::go_as(vm, pane, (x, y), Going::To, glide::Pace::Auto);
    let p = page(vm);
    let to = glide::bound_for(p, pane);
    if let Some(own) = p.part::<Boxes>().parts.get_mut(&scroller) {
        own.chosen = Some((one, to));
    }
    settle(vm);
}
