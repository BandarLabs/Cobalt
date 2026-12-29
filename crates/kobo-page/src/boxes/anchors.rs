//! Boxes that are placed by another one, wherever that is on the page: menus
//! and hints by the button that opens them.
//!
//! They are placed after everything else, as the place of the other box has to
//! be known, with all that is scrolled counted in. Where a box does not fit,
//! what its styles name instead is tried in turn.

use super::{Boxes, Work};
use crate::css::cascade::{self, Key};
use crate::css::compute;
use crate::css::customs::Customs;
use crate::css::decl::{self, Holds, Name, Val};
use crate::css::props;
use crate::css::rules::What;
use crate::css::value::{number, single, Env};
use crate::page::{page, Page};
use crate::rect::Rect;
use kobo_dom::NodeId;
use kobo_flow::style::{AlignItems, Len, Look, Position, Style, Tracks};
use kobo_flow::{Stand, PAGE};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// What the styles of a box say of its place: names and values.
type Says = BTreeMap<&'static str, Rc<str>>;

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const MARGINS: [&str; 4] = ["margin-top", "margin-right", "margin-bottom", "margin-left"];
const SIZES: [[&str; 3]; 2] = [
    ["width", "min-width", "max-width"],
    ["height", "min-height", "max-height"],
];
/// Across and down.
const ALIGN: [&str; 2] = ["justify-self", "align-self"];
const AREA: &str = "position-area";
const ANCHOR: &str = "position-anchor";

/// More than anybody tries. A list may be of any length.
const TRIES: usize = 32;

// ---- Reading ----

/// Whether one of these properties makes a box one that is placed so.
pub fn speaks_of_it(name: &str, value: &str) -> bool {
    match name {
        AREA => value != "none",
        "align-self" | "justify-self" => value == "anchor-center",
        _ => value.contains("anchor(") || value.contains("anchor-size("),
    }
}
/// Who goes by which name.
type Names = HashMap<Rc<str>, Vec<NodeId>>;
/// Changes the words of a value, one by one. A dashed name is one word.
fn each_word(t: &str, change: impl Fn(&str) -> Option<&'static str>) -> String {
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii();
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while !rest.is_empty() {
        let end = rest.find(|c| !is_part(c)).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        out.push_str(change(word).unwrap_or(word));
        let next = after.chars().next();
        out.extend(next);
        rest = &after[next.map_or(0, char::len_utf8)..];
    }
    out
}
/// The first call of a function in a text: where it is, and what is between
/// its brackets.
fn call<'t>(t: &'t str, name: &str) -> Option<(usize, &'t str, usize)> {
    let mut from = 0;
    loop {
        let at = from + t[from..].find(name)?;
        let open = at + name.len();
        let before = t[..at].chars().next_back();
        let is_own = !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
        if is_own && t[open..].starts_with('(') {
            let mut depth = 0;
            for (i, c) in t[open..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    return Some((at, &t[open + 1..open + i], open + i + 1));
                }
            }
            return None;
        }
        from = open;
    }
}

// ---- Turning over ----

fn swapped(t: &str, pairs: &[(&'static str, &'static str)]) -> String {
    each_word(t, |w| {
        pairs.iter().find_map(|&(a, b)| match w {
            _ if w == a => Some(b),
            _ if w == b => Some(a),
            _ => None,
        })
    })
}
fn exchange(s: &mut Says, a: &'static str, b: &'static str) {
    let (x, y) = (s.remove(a), s.remove(b));
    if let Some(x) = x {
        s.insert(b, x);
    }
    if let Some(y) = y {
        s.insert(a, y);
    }
}
fn change(s: &mut Says, name: &'static str, how: impl Fn(&str) -> String) {
    if let Some(v) = s.get_mut(name) {
        *v = how(v).into();
    }
}
/// `anchor(20%)` from the other side.
fn from_the_other_side(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some((_, inside, end)) = call(rest, "anchor") {
        let from = end - inside.len() - 1;
        out += &rest[..from];
        let (head, tail) = match inside.find(',') {
            Some(i) => inside.split_at(i),
            None => (inside, ""),
        };
        let words: Vec<String> = head
            .split_whitespace()
            .map(
                |w| match w.strip_suffix('%').and_then(|n| n.parse::<f64>().ok()) {
                    Some(n) => number(100.0 - n) + "%",
                    None => w.to_string(),
                },
            )
            .collect();
        out += &words.join(" ");
        out += tail;
        out.push(')');
        rest = &rest[end..];
    }
    out + rest
}
/// Upside down or left to right.
fn flipped(s: &mut Says, axis: usize) {
    let (a, b) = if axis == 0 { (3, 1) } else { (0, 2) };
    exchange(s, SIDES[a], SIDES[b]);
    exchange(s, MARGINS[a], MARGINS[b]);
    let sides = [
        (SIDES[a], SIDES[b]),
        ("start", "end"),
        ("self-start", "self-end"),
    ];
    for name in [SIDES[a], SIDES[b], MARGINS[a], MARGINS[b]] {
        change(s, name, |t| from_the_other_side(&swapped(t, &sides)));
    }
    let ends = [
        ("start", "end"),
        ("self-start", "self-end"),
        ("flex-start", "flex-end"),
        ("left", "right"),
    ];
    change(s, ALIGN[axis], |t| swapped(t, &ends));
    change(s, AREA, |t| {
        let area = Area::read(t, false);
        area.map_or_else(
            || t.to_string(),
            |mut a| {
                a.0[axis] = mirrored(a.0[axis]);
                a.text()
            },
        )
    });
}
/// Down for across.
fn turned(s: &mut Says) {
    let sides = [("top", "left"), ("bottom", "right"), ("width", "height")];
    for (a, b) in [(0, 3), (2, 1)] {
        exchange(s, SIDES[a], SIDES[b]);
        exchange(s, MARGINS[a], MARGINS[b]);
    }
    for (&w, &h) in SIZES[0].iter().zip(&SIZES[1]) {
        exchange(s, w, h);
    }
    exchange(s, ALIGN[0], ALIGN[1]);
    for name in SIDES.iter().chain(&MARGINS).chain(SIZES.iter().flatten()) {
        change(s, name, |t| swapped(t, &sides));
    }
    change(s, AREA, |t| {
        let area = Area::read(t, false);
        area.map_or_else(|| t.to_string(), |a| Area([a.0[1], a.0[0]]).text())
    });
}

/// Which of the three parts before, beside and after the other box are taken,
/// across and down: a bit for each.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Area([u8; 2]);
fn mirrored(bits: u8) -> u8 {
    bits & 2 | bits << 2 & 4 | bits >> 2 & 1
}
impl Area {
    fn read(t: &str, leftward: bool) -> Option<Area> {
        // The axis, where the word names one, the parts, and whether these are
        // counted in the direction of the text.
        let one = |w: &str| -> Option<(Option<usize>, u8)> {
            let (span, side) = match w.strip_prefix("span-") {
                Some(s) => (2, s),
                None => (0, w),
            };
            if w == "span-all" {
                return Some((None, 7));
            }
            if w == "center" {
                return Some((None, 2));
            }
            let side = side.strip_prefix("self-").unwrap_or(side);
            let inline = |bits: u8| if leftward { mirrored(bits) } else { bits };
            let (axis, bits) = match side {
                "left" | "x-start" => (Some(0), 1),
                "right" | "x-end" => (Some(0), 4),
                "top" | "y-start" | "block-start" => (Some(1), 1),
                "bottom" | "y-end" | "block-end" => (Some(1), 4),
                "inline-start" => (Some(0), inline(1)),
                "inline-end" => (Some(0), inline(4)),
                "start" => (None, 1),
                "end" => (None, 4),
                _ => return None,
            };
            Some((axis, bits | span))
        };
        let words: Vec<&str> = t.split_whitespace().collect();
        let turn = |bits: u8| if leftward { mirrored(bits) } else { bits };
        Some(Area(match words[..] {
            [w] => match one(w)? {
                (Some(0), b) => [b, 7],
                (Some(_), b) => [7, b],
                (None, b) => [turn(b), b],
            },
            [v, w] => match (one(v)?, one(w)?) {
                ((Some(0), a), (Some(1) | None, b)) => [a, b],
                ((Some(1), b), (Some(0), a)) => [a, b],
                ((Some(1), b), (None, a)) => [turn(a), b],
                ((None, b), (Some(0), a)) => [a, b],
                ((None, a), (Some(1), b)) => [turn(a), b],
                // Of two that name no axis the first is down the page.
                ((None, b), (None, a)) => [turn(a), b],
                _ => return None,
            },
            _ => return None,
        }))
    }
    fn text(self) -> String {
        const ACROSS: [&str; 8] = [
            "",
            "left",
            "center",
            "span-left",
            "right",
            "",
            "span-right",
            "span-all",
        ];
        const DOWN: [&str; 8] = [
            "",
            "top",
            "center",
            "span-top",
            "bottom",
            "",
            "span-bottom",
            "span-all",
        ];
        let [a, b] = self.0.map(usize::from);
        format!("{} {}", ACROSS[a], DOWN[b])
    }
}

// ---- Placing ----

/// What a box is placed in and by.
struct Around<'a> {
    env: &'a Env,
    /// Width and height of the box it is measured from.
    whole: [f64; 2],
    leftward: bool,
    /// Where the box with this name is within that, or the usual one.
    find: &'a dyn Fn(Option<&str>) -> Option<[f64; 4]>,
}
impl Around<'_> {
    /// Puts numbers in for what hangs on another box. `None` if there is no
    /// such box and nothing is said for that case. `room` is where the sides
    /// are counted from.
    fn filled(&self, name: &str, value: &str, room: [f64; 4]) -> Option<String> {
        let mut t = value.to_string();
        let axis = usize::from(!matches!(
            name,
            "left" | "right" | "margin-left" | "margin-right" | "width" | "min-width" | "max-width"
        ));
        for size in [false, true] {
            let function = if size { "anchor-size" } else { "anchor" };
            while let Some((at, inside, end)) = call(&t, function) {
                let (head, other) = match inside.find(',') {
                    Some(i) => (&inside[..i], Some(inside[i + 1..].trim().to_string())),
                    None => (inside, None),
                };
                let mut whose = None;
                let mut word = "";
                for w in head.split_whitespace() {
                    match w.starts_with("--") {
                        true => whose = Some(w),
                        false => word = w,
                    }
                }
                let found = (self.find)(whose).and_then(|r| match size {
                    true => self.size(word, axis, r),
                    false => self.side(word, name, axis, r, room),
                });
                let new = match found {
                    Some(n) => number(n) + "px",
                    None => format!("({})", other?),
                };
                t = format!("{}{}{}", &t[..at], new, &t[end..]);
            }
        }
        Some(t)
    }
    fn size(&self, word: &str, axis: usize, r: [f64; 4]) -> Option<f64> {
        Some(match word {
            "" => r[2 + axis],
            "width" | "inline" | "self-inline" => r[2],
            "height" | "block" | "self-block" => r[3],
            _ => return None,
        })
    }
    fn side(
        &self,
        word: &str,
        name: &str,
        axis: usize,
        r: [f64; 4],
        room: [f64; 4],
    ) -> Option<f64> {
        if !SIDES.contains(&name) {
            return None;
        }
        let far = matches!(name, "right" | "bottom");
        let from_right = axis == 0 && self.leftward;
        let part = match word {
            "left" if axis == 0 => 0.0,
            "right" if axis == 0 => 1.0,
            "top" if axis == 1 => 0.0,
            "bottom" if axis == 1 => 1.0,
            "center" => 0.5,
            "inside" => f64::from(u8::from(far)),
            "outside" => f64::from(u8::from(!far)),
            "start" | "self-start" => f64::from(u8::from(from_right)),
            "end" | "self-end" => f64::from(u8::from(!from_right)),
            w => {
                let n = w.strip_suffix('%')?.parse::<f64>().ok()? / 100.0;
                if from_right {
                    1.0 - n
                } else {
                    n
                }
            }
        };
        let at = r[axis] + r[2 + axis] * part;
        Some(match far {
            false => at - room[axis],
            true => room[axis] + room[2 + axis] - at,
        })
    }
    fn length(&self, name: &str, value: &str, room: [f64; 4], whole: f64) -> Len {
        let t = match value.contains("anchor") {
            true => match self.filled(name, value, room) {
                Some(t) if single(&t).is_some() => t,
                Some(t) => format!("calc({t})"),
                None if name.starts_with("margin") => return Len::ZERO,
                None => return Len::Auto,
            },
            false => value.to_string(),
        };
        match &*t {
            "auto" | "none" | "normal" => return Len::Auto,
            "min-content" | "-webkit-min-content" => return Len::MinContent,
            "max-content" | "-webkit-max-content" => return Len::MaxContent,
            "fit-content" | "-webkit-fit-content" => return Len::FitContent,
            "stretch" | "-webkit-fill-available" => return Len::Stretch,
            t if t.starts_with("fit-content(") => return Len::FitContent,
            _ => {}
        }
        compute::share(&t, self.env, whole).map_or(Len::Auto, |x| Len::Px(x as f32))
    }
}

/// A box as one set of styles puts it.
struct Attempt {
    look: Rc<Look>,
    stand: Stand,
    /// Where its margins may reach.
    bounds: [f32; 4],
}
fn attempt(says: &Says, style: &Style, a: &Around) -> Attempt {
    let text = |name: &str| says.get(name).map_or("", |t| &**t);
    let mut room = [0.0, 0.0, a.whole[0], a.whole[1]];
    let area = Area::read(text(AREA), a.leftward);
    let by = (a.find)(None);
    let mut usual = [None; 2];
    if let (Some(area), Some(by)) = (area, by) {
        for i in 0..2 {
            let (from, to) = (by[i], by[i] + by[i + 2]);
            let edges = [from.min(0.0), from, to, a.whole[i].max(to)];
            let bits = area.0[i];
            let first = bits.trailing_zeros() as usize;
            let last = 8 - bits.leading_zeros() as usize;
            room[i] = edges[first];
            room[i + 2] = edges[last] - edges[first];
            // Towards the other box, on the side where nothing is taken.
            usual[i] = Some(match bits {
                1 | 3 => AlignItems::End,
                4 | 6 => AlignItems::Start,
                _ => AlignItems::Center,
            });
        }
    }
    let mut s = style.clone();
    for i in 0..4 {
        let axis = if i % 2 == 1 { 0 } else { 1 };
        s.inset[i] = a.length(SIDES[i], text(SIDES[i]), room, room[2 + axis]);
        s.margin[i] = a.length(MARGINS[i], text(MARGINS[i]), room, room[2]);
    }
    let mut center = [None; 2];
    let mut tracks: Tracks = s.tracks.as_deref().cloned().unwrap_or_default();
    for i in 0..2 {
        let [size, least, most] = SIZES[i];
        s.size[i] = a.length(size, text(size), room, room[2 + i]);
        s.min[i] = a.length(least, text(least), room, room[2 + i]);
        s.max[i] = a.length(most, text(most), room, room[2 + i]);
        let own = text(ALIGN[i]);
        let is_usual = matches!(own, "" | "auto" | "normal");
        let far = if i == 0 { 1 } else { 2 };
        let near = if i == 0 { 3 } else { 0 };
        let middle = by.map(|b| (b[i] + b[i + 2] / 2.0 - room[i]) as f32);
        let all = area.is_some_and(|x| x.0[i] == 7);
        if middle.is_some() && (own == "anchor-center" || is_usual && all) {
            center[i] = middle;
        }
        if area.is_some() && by.is_some() || center[i].is_some() {
            for k in [near, far] {
                if s.inset[k] == Len::Auto {
                    s.inset[k] = Len::ZERO;
                }
            }
        }
        let align = match is_usual {
            true => usual[i],
            false => super::look::align_items(own),
        };
        match i {
            0 => tracks.justify_self = align,
            _ => tracks.align_self = align,
        }
    }
    s.tracks = Some(Rc::new(tracks));
    let px = |l: Len| match l {
        Len::Px(x) => x,
        _ => 0.0,
    };
    let area = room.map(|x| x as f32);
    let inset = s.inset.map(px);
    let bounds = [
        area[0] + inset[3],
        area[1] + inset[0],
        area[2] - inset[3] - inset[1],
        area[3] - inset[0] - inset[2],
    ];
    Attempt {
        look: Look::new(s),
        stand: Stand { area, center },
        bounds,
    }
}

/// All that a declaration block says of the place of a box.
fn says_of(block: &decl::Block, customs: &Rc<Customs>, mode: cascade::Mode) -> Says {
    let text = block.text();
    let Some(text) = cascade::filled(&text, customs) else {
        return Says::new();
    };
    let block = decl::block_of(&text, Holds::Place);
    let far = mode.right_to_left != mode.upward;
    let mut out = Says::new();
    for d in block.list() {
        if let (Name::Long(p), Val::Text(t)) = (&d.name, &d.val) {
            let p = props::physical(*p, mode.vertical, mode.block_from_far, far);
            out.insert(props::long(p).name, t.clone());
        }
    }
    out
}

impl Boxes {
    /// Whether an element has its place before a box is placed by it. What is
    /// taken out of the flow has that in the order of the page, together with
    /// all that is in it, and what lies over the page comes last.
    fn stands_before(&self, p: &Page, a: NodeId, one: (NodeId, u8)) -> bool {
        if crate::popover::in_top_layer(p, one.0) {
            return true;
        }
        let (Some(d), Some((id, _))) = (self.docs.get(&p.dom.node(a).doc), self.own_dress(p, one))
        else {
            return true;
        };
        let around = d.flow.holder(id);
        let Some(own) = self.rec(a).and_then(|r| r.id) else {
            return true;
        };
        let up = std::iter::once(own).chain(d.flow.above(own));
        let within = up.take_while(|&u| u != around);
        let out = within.filter(|&u| d.flow.look(u).is_out()).last();
        let Some(o) = out.and_then(|o| d.of(o)) else {
            return true;
        };
        if p.dom.contains(one.0, o.0) && one.0 != o.0 {
            return one.1 == 2;
        }
        p.dom.order(o.0, one.0).then(o.1.cmp(&one.1)).is_lt()
    }
    /// The one that goes by a name for whoever is placed by it: of several the
    /// last, but none inside of the box itself.
    fn anchor(&self, p: &Page, (n, i): (NodeId, u8), all: &[NodeId]) -> Option<NodeId> {
        let doc = p.dom.node(n).doc;
        let root = p.dom.root(n);
        let mut fits = all
            .iter()
            .rev()
            .copied()
            .filter(|&a| p.dom.node(a).doc == doc && self.has_box(a))
            // What stands before or after the contents has none of them in it.
            .filter(|&a| i != 0 || !p.dom.contains(n, a))
            .filter(|&a| self.stands_before(p, a, (n, i)));
        // Names in the same tree come first.
        let near = fits.clone().find(|&a| p.dom.root(a) == root);
        near.or_else(|| fits.next())
    }
    /// The box of an element, or one made beside its contents, and its dress.
    fn own_dress(
        &self,
        p: &Page,
        (n, i): (NodeId, u8),
    ) -> Option<(kobo_flow::Id, Rc<super::Dress>)> {
        let r = self.rec(n)?;
        if i == 0 {
            return r.id.zip(r.dress.clone());
        }
        let id = r.made()[usize::from(i) - 1]?;
        let doc = self.docs.get(&p.dom.node(n).doc)?;
        Some((id, doc.made.get(&id)?.clone()))
    }
    /// Everything that has a name, by its names and in the order of the page.
    fn by_name(&self, p: &Page) -> Names {
        let mut out = Names::new();
        for &n in &self.named {
            let Some(d) = self.dress(n) else { continue };
            for name in d.anchor_name.split(',') {
                out.entry(name.trim().into()).or_default().push(n);
            }
        }
        for all in out.values_mut() {
            p.dom.sort(all, |&n| n);
        }
        out
    }
}

impl Work<'_> {
    /// Places all boxes that go by another one.
    pub(super) fn place_by_others(&mut self) {
        let p = page(self.vm);
        let main = p.main_doc();
        self.b.stood = (self.b.window_scroll(p, main), self.b.scrolls.clone());
        if self.b.anchored.is_empty() {
            return;
        }
        let mut all: Vec<(NodeId, u8)> = self.b.anchored.iter().copied().collect();
        {
            let p = page(self.vm);
            let b = &self.b;
            all.retain(|&o| {
                p.dom.node(o.0).connected && b.own_dress(p, o).is_some_and(|d| d.1.anchored)
            });
            all.sort_unstable_by_key(|o| o.1);
            p.dom.sort(&mut all, |o| o.0);
        }
        let names = self.b.by_name(page(self.vm));
        let mut moved = 0;
        for &n in &all {
            // Each takes along what is in it. Where very many are in each other
            // the rest stay where they are.
            if moved > MOST_MOVED {
                break;
            }
            self.place_by_other(n, &names);
            let doc = page(self.vm).dom.node(n.0).doc;
            let flow = self.b.docs.get_mut(&doc).map(|d| &mut d.flow);
            moved += flow.map_or(0, |f| f.count_followed());
        }
        self.b.anchored = all.into_iter().collect();
    }
    fn place_by_other(&mut self, one: (NodeId, u8), names: &Names) {
        let n = one.0;
        let k: Key = match one.1 {
            0 => (n, 0),
            i => (n, super::beside(self.vm, usize::from(i) - 1)),
        };
        let p = page(self.vm);
        let doc = p.dom.node(n).doc;
        let Some((id, dress)) = self.b.own_dress(p, one) else {
            return;
        };
        let Some(d) = self.b.docs.get(&doc) else {
            return;
        };
        if !dress.look.is_out() {
            return;
        }
        // The box it is measured from, as it is seen.
        let holder = d.flow.holder(id);
        let view = d.flow.view().map(f64::from);
        let around = if holder == PAGE {
            let (x, y) = match dress.look.position {
                Position::Fixed => (0.0, 0.0),
                _ => self.b.window_scroll(p, doc),
            };
            Rect::new(-x, -y, view[0], view[1])
        } else {
            self.b.padding_seen(p, doc, holder)
        };
        // Which of them it goes by when no name is given.
        let source = crate::popover::source(p, n).filter(|_| k.1 == 0);
        let env = dress.env;
        let base = cascade::base(self.vm, k);
        let mode = base.mode;
        let mut says = Says::new();
        let sides = SIDES.iter().chain(&MARGINS).chain(SIZES.iter().flatten());
        for &name in sides.chain(&ALIGN).chain(&[AREA, ANCHOR]) {
            says.insert(name, cascade::named(self.vm, k, name));
        }
        // What is tried when that does not fit.
        let list = cascade::named(self.vm, k, "position-try-fallbacks");
        let mut tries = vec![says.clone()];
        for one in decl::commas(&list).into_iter().take(TRIES) {
            let words: Vec<&str> = one.split_whitespace().collect();
            let mut s = says.clone();
            let mut turns = Vec::new();
            let mut area = Vec::new();
            for &w in &words {
                match w {
                    "none" => {}
                    "flip-block" | "flip-y" => turns.push(1),
                    "flip-inline" | "flip-x" => turns.push(0),
                    "flip-start" => turns.push(2),
                    w if w.starts_with("--") => {
                        let Some(r) = cascade::position_try(self.vm, doc, w) else {
                            area = vec!["?"];
                            break;
                        };
                        if let What::PositionTry { body, .. } = &r.what {
                            s.extend(says_of(&body.get(), &dress.customs, mode));
                        }
                    }
                    w => area.push(w),
                }
            }
            if words == ["none"] {
                continue;
            }
            if !area.is_empty() {
                let t = area.join(" ");
                if Area::read(&t, false).is_none() {
                    continue;
                }
                s.insert(AREA, t.into());
            }
            for t in turns {
                match t {
                    2 => turned(&mut s),
                    axis => flipped(&mut s, axis),
                }
            }
            if !tries.contains(&s) {
                tries.push(s);
            }
        }
        let mut best: Option<Attempt> = None;
        let order = cascade::named(self.vm, k, "position-try-order");
        let p: &Page = page(self.vm);
        let mut made: Vec<Attempt> = Vec::with_capacity(tries.len());
        for s in &tries {
            let own = says_name(s);
            let find = |name: Option<&str>| -> Option<[f64; 4]> {
                let a = match name.or(own) {
                    Some(name) => self.b.anchor(p, one, names.get(name)?)?,
                    None => source?,
                };
                let r = self.b.anchor_border(p, a, holder)?;
                Some([r.x - around.x, r.y - around.y, r.width, r.height])
            };
            let a = Around {
                env: &env,
                whole: [around.width, around.height],
                leftward: mode.right_to_left && !mode.vertical,
                find: &find,
            };
            made.push(attempt(s, &dress.look.style, &a));
        }
        let axis = match &*order {
            "most-width" | "most-inline-size" => Some(2),
            "most-height" | "most-block-size" => Some(3),
            _ => None,
        };
        if let Some(i) = axis {
            made.sort_by(|a, b| b.bounds[i].total_cmp(&a.bounds[i]));
        }
        let Some(d) = self.b.docs.get_mut(&doc) else {
            return;
        };
        let single = made.len() == 1;
        for a in made {
            d.flow.stand(id, a.look.clone(), a.stand);
            let [x, y, w, h] = d.flow.stood(id);
            let [l, t, r, b] = a.bounds;
            let near = 1.0 / 16.0;
            let fits =
                x >= l - near && y >= t - near && x + w <= l + r + near && y + h <= t + b + near;
            if fits || single {
                return;
            }
            best.get_or_insert(a);
        }
        // None of them fits, and the first counts again.
        if let Some(a) = best {
            d.flow.stand(id, a.look, a.stand);
        }
    }
}
/// So many boxes are moved with those that are placed by others, and no more.
const MOST_MOVED: usize = if cfg!(test) { 2_000 } else { 200_000 };
/// The box a set of styles goes by, if it has a name.
fn says_name(s: &Says) -> Option<&str> {
    s.get(ANCHOR).map(|t| &**t).filter(|t| t.starts_with("--"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LivePage, Options};

    /// A page of 500 by 400 with its answer to a script.
    fn asked(html: &str, js: &str) -> String {
        let options = Options {
            width: 500,
            height: 400,
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(html);
        p.end();
        p.run(std::time::Duration::from_millis(300));
        p.eval(js).expect("the page answers")
    }
    const PAGE: &str = "<!DOCTYPE html><style>
        body { margin: 0; height: 2000px }
        #b { position: absolute; left: 200px; top: 300px; width: 60px; height: 20px }
        #b { anchor-name: --b }
        .m { position: fixed; position-anchor: --b; width: 80px; height: 50px; margin: 0; border: 0;
             padding: 0; inset: auto }
        @position-try --beside { left: anchor(right); top: anchor(top); width: anchor-size(width) }
        </style><button id=b popovertarget=m></button>";
    const WHERE: &str = "[...document.querySelectorAll('.m')].map(e => {
        const r = e.getBoundingClientRect(); return [r.x, r.y, r.width, r.height] }).join(' ')";

    #[test]
    fn a_box_does_not_go_by_one_that_has_its_place_only_later() {
        let html = "<!DOCTYPE html><style>body { margin: 0 } div { position: absolute }
            .n { anchor-name: --n } .m { position-anchor: --n; left: anchor(left) }</style>
            <div class=m></div><p class=n style='margin: 0 30px'>x</p>
            <div style='left: 90px'><i class=n>y</i><i class=m></i></div><div class=m></div>";
        let left = "[...document.querySelectorAll('div.m')].map(e => e.offsetLeft).join()";
        assert_eq!(asked(html, left), "30,90");
    }
    #[test]
    fn an_external_anchor_target_uses_all_column_fragments() {
        let html = "<!DOCTYPE html><style>
            body {margin:0; position:relative}
            .columns {columns:2; width:180px; height:40px; column-gap:20px; column-fill:auto}
            .anchor {anchor-name:--a; width:20px; height:40px}
            .m {position:absolute; position-anchor:--a; inset:anchor(inside)}
            </style><div class=columns><div style='height:20px'></div><div class=anchor></div></div>
            <div class=m></div>";
        assert_eq!(asked(html, WHERE), "0,0,120,40");
    }

    #[test]
    fn a_menu_stands_by_the_button_it_belongs_to() {
        let at = |css: &str| asked(&format!("{PAGE}<div class=m style='{css}'>"), WHERE);
        assert_eq!(
            at("top: anchor(bottom); left: anchor(left)"),
            "200,320,80,50"
        );
        assert_eq!(
            at("bottom: calc(anchor(top) + 5px); right: anchor(right)"),
            "180,245,80,50"
        );
        assert_eq!(at("position-area: bottom"), "190,320,80,50");
        assert_eq!(at("position-area: top span-right"), "200,250,80,50");
        assert_eq!(
            at("left: anchor(right); align-self: anchor-center"),
            "260,285,80,50"
        );
        assert_eq!(at("top: anchor(--none top, 7px); left: 3px"), "3,7,80,50");
    }

    #[test]
    fn only_so_many_boxes_are_taken_along_by_those_that_others_place() {
        let places = |within: usize| {
            let one = format!(
                "<div class=m style='left: anchor(left)'>{}</div>",
                "<p></p>".repeat(within)
            );
            asked(
                &format!("{PAGE}{}", one.repeat(10)),
                "[...document.querySelectorAll('.m')]
                    .map(e => e.getBoundingClientRect().x).join(' ')",
            )
        };
        assert_eq!(places(20), ["200"; 10].join(" "));
        let all = places(500);
        assert!(
            all.starts_with("200 200 ") && all.ends_with(" 0 0"),
            "{all}"
        );
    }

    #[test]
    fn a_box_made_before_the_contents_may_lie_over_one_of_them() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }
            ul { position: relative; margin: 50px; padding: 0; width: 200px; list-style: none }
            ul::before { content: ''; position: absolute; position-anchor: --on; z-index: 1;
                inset: anchor(top) anchor(right) anchor(bottom) anchor(left) }
            li { height: 20px; width: 80px } .on { anchor-name: --on }</style>
            <ul id=u><li id=x><li id=y class=on><li id=z></ul>";
        let at = "[60, 80, 100].map(y => document.elementFromPoint(60, y).id).join()";
        assert_eq!(asked(page, at), "x,u,z");
        let moved = format!("y.className = ''; z.className = 'on'; {at}");
        assert_eq!(asked(page, &moved), "x,y,u");
    }

    #[test]
    fn where_a_menu_does_not_fit_the_next_place_is_tried() {
        let at = |css: &str| {
            let css = format!("height: 90px; {css}");
            asked(&format!("{PAGE}<div class=m style='{css}'>"), WHERE)
        };
        let below = "top: anchor(bottom); left: anchor(left)";
        assert_eq!(at(below), "200,320,80,90");
        assert_eq!(
            at(&format!("{below}; position-try-fallbacks: flip-block")),
            "200,210,80,90"
        );
        assert_eq!(
            at("position-area: bottom; position-try-fallbacks: top right, span-bottom"),
            "260,210,80,90"
        );
        assert_eq!(
            at("position-area: bottom; position-try-fallbacks: span-bottom, top right"),
            "190,300,80,90",
            "beside the button there is room enough"
        );
        assert_eq!(
            at(&format!("{below}; position-try-fallbacks: --beside")),
            "260,300,60,90"
        );
        // If nothing fits, the first place is as good as any.
        assert_eq!(
            at(&format!(
                "{below}; height: 390px; position-try-fallbacks: flip-block"
            )),
            "200,320,80,390"
        );
    }

    #[test]
    fn a_popover_goes_by_its_button_and_stays_with_it_when_the_page_is_scrolled() {
        let html = format!("{PAGE}<div id=m popover class=m>")
            .replace("position-anchor: --b;", "position-area: bottom span-right;");
        let js = format!("b.click(); const a = {WHERE}; scrollTo(0, 100); a + ' ' + {WHERE}");
        assert_eq!(asked(&html, &js), "200,320,80,50 200,220,80,50");
    }

    #[test]
    fn an_area_is_told_by_one_word_or_two_in_any_order() {
        let read = |t: &str| Area::read(t, false).map(|a| a.0);
        assert_eq!(read("top"), Some([7, 1]));
        assert_eq!(read("bottom span-right"), Some([6, 4]));
        assert_eq!(read("span-left top"), Some([3, 1]));
        assert_eq!(read("center"), Some([2, 2]));
        assert_eq!(read("end start"), Some([1, 4]));
        assert_eq!(read("block-end span-inline-end"), Some([6, 4]));
        assert_eq!(
            Area::read("block-end span-inline-end", true),
            Some(Area([3, 4]))
        );
        assert_eq!(read("top bottom"), None);
    }

    #[test]
    fn a_place_can_be_turned_upside_down() {
        let mut s = Says::new();
        s.insert("top", "calc(anchor(--top bottom) + 4px)".into());
        s.insert("bottom", "auto".into());
        s.insert("left", "anchor(20%, 3px)".into());
        s.insert("right", "auto".into());
        s.insert(AREA, "span-left bottom".into());
        flipped(&mut s, 1);
        assert_eq!(&*s["bottom"], "calc(anchor(--top top) + 4px)");
        assert_eq!(&*s["top"], "auto");
        assert_eq!(&*s[AREA], "span-left top");
        flipped(&mut s, 0);
        assert_eq!(&*s["right"], "anchor(80%, 3px)");
        assert_eq!(&*s[AREA], "span-right top");
    }
}
