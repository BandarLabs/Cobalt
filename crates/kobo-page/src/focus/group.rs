//! Elements that are gone through with the arrow keys and are one stop of the
//! Tab key together, as `focusgroup` asks for.
//!
//! The first word of the attribute that names a widget says how the group is
//! gone through, and others change that. Everything in the group that the
//! keyboard can come to takes part, save for what is in a group of its own,
//! has opted out by `none` or lies over the page.

use super::reading::{shown_in, Flows};
use super::{flat_ancestors, flat_parent, is_focusable, tab_index};
use crate::boxes::scroll::{self, Pane};
use crate::boxes::{sizes, Boxes};
use crate::css::cascade::named;
use crate::element::token_list;
use crate::forms::{self, Type};
use crate::geometry;
use crate::idl::{rw, Attr};
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, LocalName, NodeId, Text};
use kobo_flow::style::Overflow;
use kobo_js::{Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The words that `focusgroup` knows.
pub const WORDS: [&str; 19] = [
    "toolbar",
    "tablist",
    "radiogroup",
    "listbox",
    "menu",
    "menubar",
    "feed",
    "grid",
    "none",
    "inline",
    "block",
    "wrap",
    "nowrap",
    "nomemory",
    "flow",
    "rowwrap",
    "colwrap",
    "rowflow",
    "colflow",
];

/// A widget: its word, which axes it is gone through along, whether it goes
/// around at its ends, and what somebody who cannot see it is told of one of
/// its items.
struct Kind {
    name: &'static str,
    axes: [bool; 2],
    wraps: bool,
    item: Option<&'static str>,
}
const fn kind(
    name: &'static str,
    axes: [bool; 2],
    wraps: bool,
    item: Option<&'static str>,
) -> Kind {
    Kind {
        name,
        axes,
        wraps,
        item,
    }
}
static KINDS: [Kind; 8] = [
    kind("toolbar", [true, false], false, None),
    kind("tablist", [true, false], true, Some("tab")),
    kind("radiogroup", [true, true], true, Some("radio")),
    kind("listbox", [false, true], false, Some("option")),
    kind("menu", [false, true], true, Some("menuitem")),
    kind("menubar", [true, false], true, Some("menuitem")),
    kind("feed", [false, true], false, Some("article")),
    kind("grid", [true, true], false, None),
];

/// What comes after the last item of a line.
#[derive(Clone, Copy, PartialEq, Debug)]
enum End {
    Stop,
    /// The first one of the same line.
    Wrap,
    /// The first one of the next line.
    Flow,
}
/// How a group is gone through, along the lines and across them.
#[derive(Clone, Copy)]
struct Manner {
    kind: &'static Kind,
    axes: [bool; 2],
    ends: [End; 2],
    remembers: bool,
}
/// What an element says of the group of what is in it.
enum Says {
    Nothing,
    /// It is in none.
    Out,
    In(Manner),
}
fn read(t: &Text) -> Says {
    let t = t.to_ascii_lower().to_str();
    let has = |w: &str| t.split_ascii_whitespace().any(|x| x == w);
    if has("none") {
        return Says::Out;
    }
    let mut words = t.split_ascii_whitespace();
    let Some(kind) = words.find_map(|w| KINDS.iter().find(|k| k.name == w)) else {
        return Says::Nothing;
    };
    let mut axes = kind.axes;
    let ends = if kind.name == "grid" {
        // Words that say different things of the same axis cancel each other.
        let end = |own: [&str; 2]| {
            let all = [
                (End::Stop, has("nowrap")),
                (End::Wrap, has("wrap") || has(own[0])),
                (End::Flow, has("flow") || has(own[1])),
            ];
            let mut said = all.iter().filter(|x| x.1).map(|x| x.0);
            match (said.next(), said.next()) {
                (Some(end), None) => end,
                _ => End::Stop,
            }
        };
        [end(["rowwrap", "rowflow"]), end(["colwrap", "colflow"])]
    } else {
        let own = [has("inline"), has("block")];
        if own != [false; 2] {
            axes = own;
        }
        let wraps = has("wrap") || kind.wraps && !has("nowrap");
        [if wraps { End::Wrap } else { End::Stop }; 2]
    };
    Says::In(Manner {
        kind,
        axes,
        ends,
        remembers: !has("nomemory"),
    })
}
fn says(p: &Page, n: NodeId, name: &LocalName) -> Says {
    match p.dom.attr(n, name).map_or(Says::Nothing, read) {
        // Without rows and cells the arrow keys would lead nowhere, and so
        // everything stays a stop of the Tab key.
        Says::In(m) if m.kind.name == "grid" && !is_table(p, n) => Says::Out,
        said => said,
    }
}
fn is_table(p: &Page, n: NodeId) -> bool {
    let known = p.part_ref::<Boxes>().and_then(|b| b.dress(n));
    known.map_or_else(
        || p.dom.is_html(n, &local_name!("table")),
        |d| d.look.display.is_table(),
    )
}

/// The groups that elements are in, each found once.
struct Groups {
    name: LocalName,
    /// What lies over the page is in no group from around it.
    over: HashSet<NodeId>,
    /// For what is right in an element.
    known: HashMap<NodeId, Option<NodeId>>,
}
impl Groups {
    fn new(p: &Page) -> Groups {
        Groups {
            name: LocalName::from("focusgroup"),
            over: crate::popover::top_layer(p).into_iter().collect(),
            known: HashMap::new(),
        }
    }
    /// The element that holds the group which this one is an item of.
    fn of(&mut self, p: &Page, n: NodeId) -> Option<NodeId> {
        if self.over.contains(&n) || matches!(says(p, n, &self.name), Says::Out) {
            return None;
        }
        let mut passed = Vec::new();
        let mut at = flat_parent(p, n);
        let found = loop {
            let Some(a) = at else { break None };
            if let Some(&known) = self.known.get(&a) {
                break known;
            }
            passed.push(a);
            match says(p, a, &self.name) {
                Says::In(_) => break Some(a),
                Says::Out => break None,
                Says::Nothing if self.over.contains(&a) => break None,
                Says::Nothing => at = flat_parent(p, a),
            }
        };
        self.known.extend(passed.into_iter().map(|a| (a, found)));
        found
    }
    fn manner(&self, p: &Page, holder: NodeId) -> Option<Manner> {
        match says(p, holder, &self.name) {
            Says::In(m) => Some(m),
            _ => None,
        }
    }
    /// Everything of a group that the keyboard comes to, in its order, and how
    /// many of these are before `from`.
    fn items(&self, p: &Page, holder: NodeId, from: NodeId, flows: &Flows) -> (Vec<NodeId>, usize) {
        let inside = |n: NodeId| {
            let own = flows.get(&n).cloned();
            own.unwrap_or_else(|| shown_in(p, n)).into_iter().rev()
        };
        let mut out = Vec::new();
        let mut before = 0;
        let mut open: Vec<NodeId> = inside(holder).collect();
        while let Some(n) = open.pop() {
            if n == from {
                before = out.len();
            }
            let said = says(p, n, &self.name);
            if self.over.contains(&n) || matches!(said, Says::Out) {
                continue;
            }
            if tab_index(p, n).is_none_or(|i| i >= 0)
                && is_focusable(p, n)
                && super::delegates(p, n).is_none()
            {
                out.push(n);
            }
            // A group in this one is an item at most.
            if matches!(said, Says::Nothing) {
                open.extend(inside(n));
            }
        }
        (out, before)
    }
}
/// Whether an element is an item of a group, or what is in it can be.
pub(super) fn is_in_one(p: &Page, n: NodeId) -> bool {
    Groups::new(p).of(p, n).is_some()
}

// ---- The Tab key ----

/// The item that each group was last left at.
#[derive(Default)]
struct Last(HashMap<NodeId, NodeId>);
impl Part for Last {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&holder, &mut n| !gone(holder) && !gone(n));
    }
    fn weigh(&self) -> usize {
        self.0.len() * 32
    }
}
/// An element has got the focus.
pub(super) fn remember(p: &mut Page, n: NodeId) {
    if let Some(holder) = Groups::new(p).of(p, n) {
        p.part::<Last>().0.insert(holder, n);
    }
}

/// Items of one group with no stop of anybody else between them.
struct Run {
    holder: NodeId,
    /// The popover they are in, if that is gone through somewhere else than
    /// where it stands.
    aside: Option<NodeId>,
    /// Places in the order.
    all: Vec<usize>,
}
/// Leaves one stop of each run of items: where the group was last left, the
/// item that asks for it, or the first. The run that somebody is in has none
/// besides, so that Tab leads out of it.
pub(super) fn gather(
    vm: &mut Vm,
    from: Option<NodeId>,
    order: Vec<NodeId>,
    aside: &HashSet<NodeId>,
) -> Vec<NodeId> {
    let p = page(vm);
    let mut groups = Groups::new(p);
    let holders: Vec<_> = order.iter().map(|&n| groups.of(p, n)).collect();
    if holders.iter().all(Option::is_none) {
        return order;
    }
    let mut runs: Vec<Run> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for (i, (&n, &holder)) in order.iter().zip(&holders).enumerate() {
        let is_aside = |a: &NodeId| aside.contains(a);
        let within = match aside.is_empty() {
            true => None,
            false => flat_ancestors(p, n).find(is_aside),
        };
        // What stands elsewhere in the page does not part the items here.
        open.retain(|&r| {
            Some(runs[r].holder) == holder || within.is_some() && runs[r].aside != within
        });
        let Some(holder) = holder else { continue };
        match open.iter().find(|&&r| runs[r].holder == holder) {
            Some(&r) => runs[r].all.push(i),
            None => {
                open.push(runs.len());
                runs.push(Run {
                    holder,
                    aside: within,
                    all: vec![i],
                });
            }
        }
    }
    let start = LocalName::from("focusgroupstart");
    let mut stays = vec![true; order.len()];
    for run in runs {
        run.all.iter().for_each(|&i| stays[i] = false);
        if let Some(at) = run.all.iter().position(|&i| Some(order[i]) == from) {
            stays[run.all[at]] = true;
            // The arrow keys do not lead on from here, so that Tab has to.
            if has_use(vm, order[run.all[at]], [true; 2]) {
                let beside = [at.checked_sub(1), Some(at + 1)];
                for i in beside.into_iter().flatten().filter_map(|x| run.all.get(x)) {
                    stays[*i] = true;
                }
            }
            continue;
        }
        let p = page(vm);
        let last = groups
            .manner(p, run.holder)
            .filter(|m| m.remembers)
            .and_then(|_| p.part_ref::<Last>()?.0.get(&run.holder).copied());
        let find = |is: &dyn Fn(NodeId) -> bool| run.all.iter().find(|&&i| is(order[i]));
        let stop = find(&|n| Some(n) == last)
            .or_else(|| find(&|n| p.dom.has_attr(n, &start)))
            .or(run.all.first());
        if let Some(&i) = stop {
            stays[i] = true;
        }
    }
    let kept = order.into_iter().zip(stays);
    kept.filter(|x| x.1).map(|x| x.0).collect()
}

// ---- The arrow keys ----

/// Whether an element does something itself with the arrow keys, across or up
/// and down.
fn has_use(vm: &mut Vm, n: NodeId, axes: [bool; 2]) -> bool {
    let p = page(vm);
    if crate::ui::takes_text(p, n) || crate::choice::is_select(&p.dom, n) {
        return true;
    }
    if forms::is_input(&p.dom, n) {
        return matches!(forms::input_type(&p.dom, n), Type::Radio | Type::Range);
    }
    let plays = [local_name!("audio"), local_name!("video")];
    if super::is_html_of(p, n, &plays) && p.dom.has_attr(n, &local_name!("controls")) {
        return true;
    }
    let ways = geometry::ask(vm, |b, _| b.dress(n).map(|d| d.look.overflow)).flatten();
    let ways = ways.map(|w| w.map(|o| o == Overflow::Scroll));
    let Some(ways) = ways.filter(|w| w[0] && axes[0] || w[1] && axes[1]) else {
        return false;
    };
    let room = scroll::room(page(vm), Pane::Element(n));
    room.is_some_and(|r| (0..2).any(|i| axes[i] && ways[i] && r[i].1 - r[i].0 >= 1.0))
}

/// What a key asks for.
#[derive(Clone, Copy)]
enum Ask {
    /// The next or last one along the lines (0) or across them (1).
    Step(usize, bool),
    /// The first or the last of all.
    End(bool),
}
fn ask_of(vm: &mut Vm, n: NodeId, key: &str) -> Option<Ask> {
    let (across, on) = match key {
        "ArrowLeft" => (true, false),
        "ArrowRight" => (true, true),
        "ArrowUp" => (false, false),
        "ArrowDown" => (false, true),
        "Home" => return Some(Ask::End(false)),
        "End" => return Some(Ask::End(true)),
        _ => return None,
    };
    // The keys mean what they do where the focus is.
    let mode = named(vm, (n, 0), "writing-mode");
    let is_back = &*named(vm, (n, 0), "direction") == "rtl";
    let is_level = mode.starts_with("horizontal");
    Some(if across == is_level {
        let is_back = is_back != (&*mode == "sideways-lr");
        Ask::Step(0, on != is_back)
    } else {
        Ask::Step(1, on != mode.ends_with("-rl"))
    })
}
/// Moves the focus to another item of the group that it is in, if the key
/// asks for one that is there. False when it is left to others.
pub fn go(vm: &mut Vm, key: &str) -> Res<bool> {
    if !matches!(
        key,
        "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End"
    ) {
        return Ok(false);
    }
    let p = page(vm);
    let Some(n) = super::focused(p) else {
        return Ok(false);
    };
    let mut groups = Groups::new(p);
    let Some(holder) = groups.of(p, n) else {
        return Ok(false);
    };
    let Some(manner) = groups.manner(p, holder) else {
        return Ok(false);
    };
    let across = matches!(key, "ArrowLeft" | "ArrowRight");
    if has_use(vm, n, [across, !across]) {
        return Ok(false);
    }
    let Some(ask) = ask_of(vm, n, key) else {
        return Ok(false);
    };
    if matches!(ask, Ask::Step(axis, _) if !manner.axes[axis]) {
        return Ok(false);
    }
    let flows = super::reading::flows(vm);
    let (all, before) = groups.items(page(vm), holder, n, &flows);
    let to = if manner.kind.name == "grid" {
        Table::of(vm, holder, &all, n).and_then(|t| t.go(ask, manner.ends))
    } else {
        let is_item = all.get(before) == Some(&n);
        match ask {
            Ask::End(last) => (if last { all.last() } else { all.first() }).copied(),
            Ask::Step(axis, on) => {
                let next = match on {
                    true => all.get(before + usize::from(is_item)),
                    false => before.checked_sub(1).and_then(|i| all.get(i)),
                };
                let around = if on { all.first() } else { all.last() };
                let wraps = manner.ends[axis] == End::Wrap;
                next.or(around.filter(|_| wraps)).copied()
            }
        }
    };
    let Some(to) = to.filter(|&to| to != n) else {
        return Ok(false);
    };
    super::set(vm, Some(to), true)?;
    if super::now(page(vm)) == Some(to) {
        super::come_into_sight(vm, to);
    }
    Ok(true)
}

/// How many places a table may have. A few numbers could ask for millions.
const MOST: usize = 1 << 18;
struct Cell {
    /// Its first row and column, and how many it goes over.
    at: [usize; 2],
    spans: [usize; 2],
    item: Option<NodeId>,
}
struct Table {
    cells: Vec<Cell>,
    /// The cell at each place, row by row.
    rows: Vec<Vec<Option<usize>>>,
    wide: usize,
    /// The cell with the focus.
    from: usize,
}
impl Table {
    fn of(vm: &mut Vm, holder: NodeId, items: &[NodeId], from: NodeId) -> Option<Table> {
        let mut parts: [Vec<Vec<NodeId>>; 3] = Default::default();
        // Rows that are in no group of rows go on with those before them.
        let mut is_loose = false;
        for (n, display) in shown_parts(vm, holder) {
            let place = match &*display {
                "table-header-group" if parts[0].is_empty() => 0,
                "table-footer-group" if parts[2].is_empty() => 2,
                "table-header-group" | "table-footer-group" | "table-row-group" => 1,
                "table-row" => {
                    if !std::mem::replace(&mut is_loose, true) {
                        parts[1].push(Vec::new());
                    }
                    if let Some(rows) = parts[1].last_mut() {
                        rows.push(n);
                    }
                    continue;
                }
                _ => continue,
            };
            is_loose = false;
            let inside = shown_parts(vm, n).into_iter();
            let rows = inside.filter(|r| &*r.1 == "table-row").map(|r| r.0);
            parts[place].push(rows.collect());
        }
        let mut t = Table {
            cells: Vec::new(),
            rows: Vec::new(),
            wide: 0,
            from: 0,
        };
        let mut cell_of: HashMap<NodeId, usize> = HashMap::new();
        let mut left = MOST;
        for rows in parts.into_iter().flatten() {
            let first = t.rows.len();
            t.rows.resize(first + rows.len(), Vec::new());
            for (r, row) in rows.into_iter().enumerate() {
                let mut c = 0;
                for (n, display) in shown_parts(vm, row) {
                    if &*display != "table-cell" {
                        continue;
                    }
                    let taken = |c: usize| t.rows[first + r].get(c).is_some_and(|x| x.is_some());
                    while taken(c) {
                        c += 1;
                    }
                    let [across, down] = sizes::spans(page(vm), n).map(usize::from);
                    let down = down.min(t.rows.len() - first - r);
                    left = left.checked_sub(across * down)?;
                    for line in &mut t.rows[first + r..first + r + down] {
                        if line.len() < c + across {
                            line.resize(c + across, None);
                        }
                        line[c..c + across].fill(Some(t.cells.len()));
                    }
                    cell_of.insert(n, t.cells.len());
                    t.cells.push(Cell {
                        at: [first + r, c],
                        spans: [down, across],
                        item: None,
                    });
                    c += across;
                    t.wide = t.wide.max(c);
                }
            }
        }
        let p = page(vm);
        let cell = |n: NodeId| flat_ancestors(p, n).find_map(|a| cell_of.get(&a).copied());
        t.from = cell(from)?;
        for &n in items {
            if let Some(cell) = cell(n).and_then(|c| t.cells.get_mut(c)) {
                cell.item.get_or_insert(n);
            }
        }
        Some(t)
    }
    /// The item at a place of a row, or of a column when `axis` is 1.
    fn item(&self, axis: usize, line: usize, i: usize) -> Option<NodeId> {
        let (r, c) = if axis == 0 { (line, i) } else { (i, line) };
        let cell = self.rows.get(r)?.get(c).copied().flatten()?;
        self.cells.get(cell)?.item
    }
    fn go(&self, ask: Ask, ends: [End; 2]) -> Option<NodeId> {
        let own = self.cells.get(self.from)?;
        let (axis, on, to_end) = match ask {
            Ask::Step(axis, on) => (axis, on, false),
            Ask::End(last) => (0, last, true),
        };
        let [lines, long] = match axis {
            0 => [self.rows.len(), self.wide],
            _ => [self.wide, self.rows.len()],
        };
        // The row it begins in, or the column.
        let line = own.at[axis];
        let whole = |line: usize| match on {
            true => (0..long).find_map(|i| self.item(axis, line, i)),
            false => (0..long).rev().find_map(|i| self.item(axis, line, i)),
        };
        if to_end {
            return match on {
                true => (0..long).rev().find_map(|i| self.item(axis, line, i)),
                false => (0..long).find_map(|i| self.item(axis, line, i)),
            };
        }
        let first = own.at[1 - axis];
        let next = match on {
            true => {
                let after = first + own.spans[1 - axis];
                (after..long).find_map(|i| self.item(axis, line, i))
            }
            false => (0..first).rev().find_map(|i| self.item(axis, line, i)),
        };
        next.or_else(|| match ends[axis] {
            End::Stop => None,
            End::Wrap => whole(line),
            End::Flow => (1..=lines).find_map(|k| {
                let on_to = if on { line + k } else { line + lines - k };
                whole(on_to % lines)
            }),
        })
    }
}
/// The elements that an element is made of as boxes go, each with its
/// `display`.
fn shown_parts(vm: &mut Vm, n: NodeId) -> Vec<(NodeId, Rc<str>)> {
    let mut out = Vec::new();
    let mut open = shown_in(page(vm), n);
    open.reverse();
    while let Some(c) = open.pop() {
        let display = named(vm, (c, 0), "display");
        if &*display == "contents" {
            open.extend(shown_in(page(vm), c).into_iter().rev());
        } else {
            out.push((c, display));
        }
    }
    out
}

// ---- What others see ----

/// What an element is taken for on account of a group, when it says nothing
/// of that itself: the widget that it holds, or an item of the one it is in.
pub fn role(vm: &mut Vm, n: NodeId, is_button: bool) -> Option<&'static str> {
    let p = page(vm);
    let groups = LocalName::from("focusgroup");
    if !is_button {
        if let Says::In(m) = says(p, n, &groups) {
            return Some(m.kind.name);
        }
    }
    if !is_focusable(p, n) {
        return None;
    }
    let mut groups = Groups::new(p);
    let holder = groups.of(p, n)?;
    let kind = groups.manner(p, holder)?.kind;
    // A button in a feed is still pressed like one.
    let item = kind.item.filter(|_| !is_button || kind.name != "feed")?;
    (crate::aloud::role(vm, holder) == kind.name).then_some(item)
}
/// `focusGroup` and `focusGroupStart`.
pub static ATTRS: &[Attr] = &[
    rw(
        "focusGroup",
        |vm, c| {
            let slot = page(vm).slots.focus_group;
            token_list(vm, c, "focusgroup", slot)
        },
        |vm, c| crate::idl::forward(vm, c, "focusGroup", "value"),
    ),
    rw(
        "focusGroupStart",
        |vm, c| {
            let n = crate::conv::this_element(vm, c)?;
            let name = LocalName::from("focusgroupstart");
            Ok(Value::bool(page(vm).dom.has_attr(n, &name)))
        },
        |vm, c| {
            let n = crate::conv::this_element(vm, c)?;
            let v = c.arg(vm, 0);
            let name = LocalName::from("focusgroupstart");
            if vm.truthy(v) {
                page(vm).dom.set_attr(n, name, Text::new());
            } else {
                page(vm).dom.remove_attr(n, &name);
            }
            crate::changes::settle(vm)?;
            Ok(Value::UNDEFINED)
        },
    ),
];
