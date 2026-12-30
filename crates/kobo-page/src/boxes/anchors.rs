//! Boxes that are placed by another one, wherever that is on the page: menus
//! and hints by the button that opens them.
//!
//! They are placed after everything else, as the place of the other box has to
//! be known, with all that is scrolled counted in. Where a box does not fit,
//! what its styles name instead is tried in turn.

use super::{Boxes, Work};
use crate::css::areas::{self, mirrored, Ways};
use crate::css::cascade::{self, Key};
use crate::css::compute;
use crate::css::containers::Taken;
use crate::css::customs::Customs;
use crate::css::decl::{self, Holds, Name, Val};
use crate::css::matching;
use crate::css::props::{self, Prop};
use crate::css::rules::What;
use crate::css::sized::OPENS;
use crate::css::value::{number, Env};
use crate::page::{page, Page};
use crate::rect::Rect;
use kobo_dom::NodeId;
use kobo_flow::style::{AlignItems, Len, Look, Mode, Position, Style, Tracks, Which};
use kobo_flow::{Stand, PAGE};
use kobo_js::Vm;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// What the styles of a box say of its place: names and values.
type Says = BTreeMap<&'static str, Rc<str>>;
/// An element, or with 1 the box before what is in it and with 2 the one after.
pub type One = (NodeId, u8);

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const MARGINS: [&str; 4] = ["margin-top", "margin-right", "margin-bottom", "margin-left"];
const SIZES: [[&str; 3]; 2] = [
    ["width", "min-width", "max-width"],
    ["height", "min-height", "max-height"],
];
/// Along the lines of the box around it, and across them.
const ALIGN: [&str; 2] = ["justify-self", "align-self"];
const AREA: &str = "position-area";
const ANCHOR: &str = "position-anchor";
const TRIES: &str = "position-try-fallbacks";
const SHOWN: &str = "position-visibility";

/// How far a page goes on where nothing stands yet, which is farther than
/// anything that is on it.
const MOST_FAR: f32 = 65_536.0;
/// More than anybody tries. A list may be of any length.
const MOST_TRIES: usize = 32;

// ---- Reading ----

/// Whether one of these properties makes a box one that is placed so.
pub fn speaks_of_it(name: &str, value: &str) -> bool {
    match name {
        AREA | TRIES => value != "none",
        ANCHOR => value.starts_with("--") || value == "match-parent",
        SHOWN => value.contains("no-overflow"),
        "align-self" | "justify-self" => is_by_the_middle(value),
        _ => value.contains("anchor(") || value.contains("anchor-size("),
    }
}
/// Whether a box is to stand beside the middle of another one, by what is said
/// of its place in one direction.
fn is_by_the_middle(value: &str) -> bool {
    value.rsplit(' ').next() == Some("anchor-center")
}
fn ways(mode: Mode) -> Ways {
    let mut far = [false; 2];
    far[mode.line()] = mode.reversed;
    far[mode.block()] = mode.vertical && mode.from_right;
    Ways {
        upright: mode.vertical,
        far,
    }
}
/// Who goes by which name, and the tree in whose sheets that is said.
type Names = HashMap<Rc<str>, Vec<(One, NodeId)>>;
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

/// Where the first comma is that is not between brackets.
fn comma(t: &str) -> Option<usize> {
    let mut depth = 0;
    t.char_indices().find_map(|(i, c)| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => return Some(i),
            _ => {}
        }
        None
    })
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
        let words: Vec<String> = decl::words(head)
            .into_iter()
            .map(
                |w| match w.strip_suffix('%').and_then(|n| n.parse::<f64>().ok()) {
                    Some(n) => number(100.0 - n) + "%",
                    None if w.ends_with(')') => format!("calc(100% - {w})"),
                    None => w,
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
/// The words for how a box stands along an axis of the page.
fn align_of(axis: usize, around: Ways) -> &'static str {
    ALIGN[usize::from((axis == 1) != around.upright)]
}
/// Which way the text goes in a box and in the one around it.
#[derive(Clone, Copy, Default)]
struct Both {
    around: Ways,
    own: Ways,
}
/// Upside down or left to right.
fn flipped(s: &mut Says, axis: usize, both: Both) {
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
        ("flow-start", "flow-end"),
        ("flex-start", "flex-end"),
        ("left", "right"),
    ];
    change(s, align_of(axis, both.around), |t| swapped(t, &ends));
    change_area(s, both, |mut a| {
        a[axis] = mirrored(a[axis]);
        a
    });
}
/// Down for across, so that the corner where its text begins stays where it is.
fn turned(s: &mut Says, both: Both) {
    let is_even = both.own.far[0] == both.own.far[1];
    let pairs = if is_even {
        [(0, 3), (2, 1)]
    } else {
        [(0, 1), (2, 3)]
    };
    let mut words = vec![
        ("width", "height"),
        ("block", "inline"),
        ("self-block", "self-inline"),
    ];
    for (a, b) in pairs {
        exchange(s, SIDES[a], SIDES[b]);
        exchange(s, MARGINS[a], MARGINS[b]);
        words.push((SIDES[a], SIDES[b]));
    }
    for (&w, &h) in SIZES[0].iter().zip(&SIZES[1]) {
        exchange(s, w, h);
    }
    // Nothing is to the left or the right of what goes across the lines.
    let from_far = !both.around.upright && both.around.far[0];
    change(s, ALIGN[0], |t| match (t, from_far) {
        ("left", false) | ("right", true) => "start".into(),
        ("right", false) | ("left", true) if !both.around.upright => "end".into(),
        ("left" | "right", _) => "start".into(),
        _ => t.into(),
    });
    exchange(s, ALIGN[0], ALIGN[1]);
    for name in SIDES.iter().chain(&MARGINS).chain(SIZES.iter().flatten()) {
        change(s, name, |t| swapped(t, &words));
    }
    change_area(s, both, |[a, b]| match is_even {
        true => [b, a],
        false => [mirrored(b), mirrored(a)],
    });
}
fn change_area(s: &mut Says, both: Both, how: impl Fn([u8; 2]) -> [u8; 2]) {
    change(s, AREA, |t| {
        let area = areas::parts(t, both.around, both.own);
        area.map_or_else(|| t.to_string(), |a| areas::text(how(a)))
    });
}

// ---- Placing ----

/// What a box is placed in and by.
struct Around<'a> {
    env: &'a Env,
    /// Width and height of the box it is measured from.
    whole: [f64; 2],
    /// How far what is in that reaches, if it can be scrolled there: left, top,
    /// width and height. This is the room for a box that goes by another one.
    all: [f64; 4],
    /// How far a box may go that has no room in its area, unless it is to be
    /// safe: what is out there can be scrolled to, or belongs to a grid.
    reach: [f64; 4],
    ways: Both,
    /// Where the box with this name is within that, or the usual one.
    find: &'a dyn Fn(Option<&str>) -> Option<[f64; 4]>,
}
/// Whether a property is about the width of things, and not their height.
fn is_across(name: &str) -> bool {
    matches!(
        name,
        "left" | "right" | "margin-left" | "margin-right" | "width" | "min-width" | "max-width"
    )
}
impl Around<'_> {
    /// Puts numbers in for what hangs on another box. `None` if there is no
    /// such box and nothing is said for that case. `room` is where the sides
    /// are counted from.
    fn filled(&self, name: &str, value: &str, room: [f64; 4]) -> Option<String> {
        let mut t = value.to_string();
        let axis = usize::from(!is_across(name));
        for size in [false, true] {
            let function = if size { "anchor-size" } else { "anchor" };
            while let Some((at, inside, end)) = call(&t, function) {
                let (head, other) = match comma(inside) {
                    Some(i) => (&inside[..i], Some(inside[i + 1..].trim().to_string())),
                    // `anchor-size(10px)` is that long if there is none.
                    None if size && compute::share(inside, self.env, 1.0).is_some() => {
                        ("", Some(inside.trim().to_string()))
                    }
                    None => (inside, None),
                };
                let mut whose = None;
                let mut word = String::new();
                for w in decl::words(head) {
                    match w.starts_with("--") {
                        true => whose = Some(w),
                        false => word = w,
                    }
                }
                let found = (self.find)(whose.as_deref()).and_then(|r| match size {
                    true => self.size(&word, axis, r),
                    false => self.side(&word, name, axis, r, room),
                });
                let is_all = at == 0 && end == t.len();
                let new = match found {
                    Some(n) => number(n) + "px",
                    None if is_all => other?,
                    None => format!("({})", other?),
                };
                t = format!("{}{}{}", &t[..at], new, &t[end..]);
            }
        }
        Some(t)
    }
    fn size(&self, word: &str, axis: usize, r: [f64; 4]) -> Option<f64> {
        let line = |w: Ways| usize::from(w.upright);
        let Both { around, own } = self.ways;
        let i = match word {
            "" => axis,
            "width" => 0,
            "height" => 1,
            "inline" => line(around),
            "block" => 1 - line(around),
            "self-inline" => line(own),
            "self-block" => 1 - line(own),
            _ => return None,
        };
        Some(r[2 + i])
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
        let from = |ways: Ways, share: f64| match ways.far[axis] {
            true => 1.0 - share,
            false => share,
        };
        let part = match word {
            "left" if axis == 0 => 0.0,
            "right" if axis == 0 => 1.0,
            "top" if axis == 1 => 0.0,
            "bottom" if axis == 1 => 1.0,
            "center" => 0.5,
            "inside" => f64::from(u8::from(far)),
            "outside" => f64::from(u8::from(!far)),
            "start" => from(self.ways.around, 0.0),
            "end" => from(self.ways.around, 1.0),
            "self-start" => from(self.ways.own, 0.0),
            "self-end" => from(self.ways.own, 1.0),
            w => from(self.ways.around, compute::share(w, self.env, 1.0)?),
        };
        let at = r[axis] + r[2 + axis] * part;
        Some(match far {
            false => at - room[axis],
            true => room[axis] + room[2 + axis] - at,
        })
    }
    /// The value of a property without anything that hangs on another box: what
    /// it is by itself if that box is missed.
    fn plain(&self, name: &'static str, value: &Rc<str>, room: [f64; 4]) -> Rc<str> {
        if !value.contains("anchor") || name == ANCHOR || ALIGN.contains(&name) {
            return value.clone();
        }
        let id = props::id(name);
        let read = |t: &str| decl::parse(Prop::Long(id), t)?.pop();
        let filled = self.filled(name, value, room);
        let as_sum = |t: String| read(&t).or_else(|| read(&format!("calc({t})")));
        match filled.and_then(as_sum) {
            Some((_, Val::Text(t))) => t,
            _ => props::long(id).initial.into(),
        }
    }
    fn length(&self, value: &str, whole: f64) -> Len {
        match value {
            "auto" | "none" | "normal" => return Len::Auto,
            "min-content" | "-webkit-min-content" => return Len::MinContent,
            "max-content" | "-webkit-max-content" => return Len::MaxContent,
            "fit-content" | "-webkit-fit-content" => return Len::FitContent,
            "stretch" | "-webkit-fill-available" => return Len::Stretch,
            t if t.starts_with("fit-content(") => return Len::FitContent,
            _ => {}
        }
        compute::share(value, self.env, whole).map_or(Len::Auto, |x| Len::Px(x as f32))
    }
}

/// Whether styles speak of the box that is meant when no name is given.
fn goes_by_the_usual(says: &Says) -> bool {
    if says.get(AREA).is_some_and(|t| **t != *"none") {
        return true;
    }
    let is_centered = |a: &&str| says.get(*a).is_some_and(|t| is_by_the_middle(t));
    if ALIGN.iter().any(is_centered) {
        return true;
    }
    let mut left: Vec<&str> = says.values().map(|t| &**t).collect();
    while let Some(t) = left.pop() {
        for name in ["anchor", "anchor-size"] {
            let mut rest = t;
            while let Some((_, inside, end)) = call(rest, name) {
                let (head, other) = match comma(inside) {
                    Some(i) => (&inside[..i], Some(&inside[i + 1..])),
                    None => (inside, None),
                };
                if !decl::words(head).iter().any(|w| w.starts_with("--")) {
                    return true;
                }
                left.extend(other);
                rest = &rest[end..];
            }
        }
    }
    false
}

/// A box as one set of styles puts it.
struct Attempt {
    look: Rc<Look>,
    stand: Stand,
    /// Where its margins may reach.
    bounds: [f32; 4],
    /// The styles, with nothing in them that hangs on another box.
    says: Says,
}
fn attempt(says: &Says, style: &Style, a: &Around) -> Attempt {
    let ways = a.ways.around;
    let area = says
        .get(AREA)
        .and_then(|t| areas::parts(t, ways, a.ways.own));
    let by = (a.find)(None);
    let within = match by {
        Some(_) => a.all,
        None => [0.0, 0.0, a.whole[0], a.whole[1]],
    };
    let mut room = within;
    let mut usual = [None; 2];
    if let (Some(area), Some(by)) = (area, by) {
        for i in 0..2 {
            let (from, to) = (by[i], by[i] + by[i + 2]);
            let (first, last) = (within[i], within[i] + within[i + 2]);
            let edges = [from.min(first), from, to, last.max(to)];
            let bits = area[i];
            let first = bits.trailing_zeros() as usize;
            let last = 8 - bits.leading_zeros() as usize;
            room[i] = edges[first.min(3)];
            room[i + 2] = edges[last.min(3)] - room[i];
            // Towards the other box, on the side where nothing is taken.
            usual[i] = Some(match (bits, ways.far[i]) {
                (1 | 3, false) | (4 | 6, true) => AlignItems::End,
                (4 | 6, false) | (1 | 3, true) => AlignItems::Start,
                _ => AlignItems::Center,
            });
        }
    }
    let says: Says = says
        .iter()
        .map(|(name, t)| (*name, a.plain(name, t, room)))
        .collect();
    let text = |name: &str| says.get(name).map_or("", |t| &**t);
    let mut s = style.clone();
    for i in 0..4 {
        let axis = if i % 2 == 1 { 0 } else { 1 };
        s.inset[i] = a.length(text(SIDES[i]), room[2 + axis]);
        s.margin[i] = a.length(text(MARGINS[i]), room[2 + usize::from(ways.upright)]);
    }
    let mut limits = within;
    let mut center = [None; 2];
    let mut tracks: Tracks = s.tracks.as_deref().cloned().unwrap_or_default();
    for i in 0..2 {
        for (name, which) in SIZES[i].iter().zip([Which::Own, Which::Least, Which::Most]) {
            let t = text(name);
            let l = match t.starts_with(OPENS) {
                true => match super::resized::alone(t, room[2 + i]) {
                    Some(x) => Len::Px(x),
                    // What goes by the contents is in the style already.
                    None => continue,
                },
                false => a.length(t, room[2 + i]),
            };
            match which {
                Which::Least => s.min[i] = l,
                Which::Most => s.max[i] = l,
                _ => s.size[i] = l,
            }
            s.resizes(which, i, None);
        }
        let own = text(align_of(i, ways));
        let is_safe = own.starts_with("safe ");
        let mut is_unsafe = own.starts_with("unsafe ");
        let is_usual = matches!(own.rsplit(' ').next().unwrap_or(""), "" | "auto" | "normal");
        let ends = if i == 0 { [3, 1] } else { [0, 2] };
        // With one side said, it stands at that one, whether it fits or not.
        let said = ends.map(|k| s.inset[k] != Len::Auto);
        if is_usual && usual[i].is_some() && said[0] != said[1] {
            usual[i] = Some(match said[0] != ways.far[i] {
                true => AlignItems::Start,
                false => AlignItems::End,
            });
            is_unsafe = true;
        }
        if by.is_some() && !is_safe {
            let last = (within[i] + within[i + 2]).max(a.reach[i] + a.reach[i + 2]);
            limits[i] = within[i].min(a.reach[i]);
            limits[i + 2] = last - limits[i];
        }
        let middle = by.map(|b| (b[i] + b[i + 2] / 2.0 - room[i]) as f32);
        let all = area.is_some_and(|x| x[i] == 7) && said[0] == said[1];
        if middle.is_some() && (is_by_the_middle(own) || is_usual && all) {
            center[i] = middle;
        }
        if area.is_some() && by.is_some() || center[i].is_some() {
            // Whatever is left to the box is nothing then.
            for k in ends {
                for x in [&mut s.inset[k], &mut s.margin[k]] {
                    if *x == Len::Auto {
                        *x = Len::ZERO;
                    }
                }
            }
        }
        let align = match own {
            _ if is_usual => usual[i],
            _ => super::look::align_items(own),
        };
        let n = usize::from(align_of(i, ways) == ALIGN[1]);
        match n {
            0 => tracks.justify_self = align,
            _ => tracks.align_self = align,
        }
        // Another place that is tried may say this otherwise.
        tracks.safe.own[n] = is_safe && !is_usual;
        tracks.safe.own_unsafe[n] = is_unsafe;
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
        stand: Stand {
            area,
            within: limits.map(|x| x as f32),
            center,
        },
        bounds,
        says,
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

/// How a box was placed.
pub(super) struct Placed {
    /// All that was tried, in that order, and the list that names it.
    tries: Vec<Says>,
    list: Rc<str>,
    /// What each is called there, nothing for the first, and which way the
    /// text goes that this may hang on.
    called: Vec<Rc<str>>,
    both: Both,
    /// Which of them it is now, whether it fits, and which it was when that
    /// was drawn. It stays with that one for as long as it can.
    now: usize,
    fits: bool,
    drawn: Option<usize>,
    /// The styles it was placed with.
    says: Says,
}

impl Boxes {
    /// The box of an element, or one made beside its contents, and its dress.
    fn own_dress(&self, p: &Page, (n, i): One) -> Option<(kobo_flow::Id, Rc<super::Dress>)> {
        let r = self.rec(n)?;
        if i == 0 {
            return r.id.zip(r.dress.clone());
        }
        let id = self.own_id((n, i))?;
        let doc = self.docs.get(&p.dom.node(n).doc)?;
        Some((id, doc.made.get(&id)?.clone()))
    }
    fn own_id(&self, (n, i): One) -> Option<kobo_flow::Id> {
        let r = self.rec(n)?;
        match i {
            0 => r.id,
            i if i >= super::markers::GROUP => self.part_id((n, i)),
            i => *r.made().get(usize::from(i) - 1)?,
        }
    }
    /// Whether an element has its place before a box is placed by it. It has to
    /// be in what that is measured from. What is taken out of the flow has its
    /// place in the order of the page, together with all that is in it, and
    /// what lies over the page comes last.
    fn stands_before(&self, p: &Page, a: One, one: One) -> bool {
        if crate::popover::in_top_layer(p, one.0) {
            return true;
        }
        let (Some(d), Some(id)) = (self.docs.get(&p.dom.node(a.0).doc), self.own_id(one)) else {
            return true;
        };
        let around = d.flow.holder(id);
        let Some(own) = self.own_id(a) else {
            return true;
        };
        if own == around {
            return false;
        }
        let mut out = None;
        let mut at = own;
        // What is taken out of the flow is not in all boxes that are around it.
        while at != around {
            // Only the last step counts: what is within the others came along.
            let is_out = d.flow.look(at).is_out();
            out = is_out.then_some(at);
            at = match is_out {
                true => d.flow.holder(at),
                false => d.flow.above(at).next().unwrap_or(PAGE),
            };
            if at == PAGE && around != PAGE {
                return false;
            }
        }
        match out.and_then(|o| d.of(o)) {
            Some(o) => in_order(p, o, one).is_lt(),
            None => true,
        }
    }
    /// The one that goes by a name for whoever is placed by it: of several the
    /// last, but none inside of the box itself.
    fn anchor(
        &self,
        p: &Page,
        (n, i): One,
        name: &str,
        all: &[(One, NodeId)],
        trees: &[NodeId],
    ) -> Option<One> {
        let doc = p.dom.node(n).doc;
        let root = p.dom.root(n);
        let mut fits = all
            .iter()
            .rev()
            // A tree does not tell those around it of its names.
            .filter(|a| trees.contains(&a.1))
            .filter(|a| p.dom.node(a.0 .0).doc == doc && self.own_id(a.0).is_some())
            // What stands before or after the contents has none of them in it.
            .filter(|a| i != 0 || !p.dom.contains(n, a.0 .0))
            .filter(|a| self.is_in_reach(p, a.0 .0, name, a.1, n))
            .map(|a| a.0)
            .filter(|&a| self.stands_before(p, a, (n, i)));
        // Names in the same tree come first.
        let near = fits.clone().find(|a| p.dom.root(a.0) == root);
        near.or_else(|| fits.next())
    }
    /// Whether nothing around `a` or `one` keeps the name to what is in there.
    /// That is about the names of one tree only.
    fn is_in_reach(&self, p: &Page, a: NodeId, name: &str, tree: NodeId, one: NodeId) -> bool {
        if self.scoped.is_empty() {
            return true;
        }
        // What a slot shows is in what is around the slot.
        let up = |n: NodeId| p.dom.assigned_slot(n).or_else(|| p.dom.composed_parent(n));
        let above = |n: NodeId| std::iter::successors(Some(n), move |&n| up(n));
        let said_in = |n: &NodeId| match self.scope_trees.get(n) {
            Some(&tree) => tree,
            None => p.dom.root(*n),
        };
        let keeps = |n: &NodeId| {
            let scope = || Some(self.dress(*n)?.anchor_scope.clone());
            self.scoped.contains(n)
                && said_in(n) == tree
                && scope().is_some_and(|s| *s == *"all" || s.split(',').any(|w| w.trim() == name))
        };
        // Neither is it seen from outside of that, nor does what is in there see
        // the same name outside.
        above(a).find(keeps) == above(one).find(keeps)
    }
    /// Everything that has a name, by its names and in the order of the page.
    fn by_name(&self, p: &Page, trees: &HashMap<One, NodeId>) -> Names {
        let mut out = Names::new();
        for &one in &self.named {
            let tree = trees.get(&one).copied();
            let tree = tree.unwrap_or_else(|| p.dom.root(one.0));
            let Some((_, d)) = self.own_dress(p, one) else {
                continue;
            };
            for name in d.anchor_name.split(',') {
                out.entry(name.trim().into()).or_default().push((one, tree));
            }
        }
        for all in out.values_mut() {
            p.dom.sort(all, |a| a.0 .0);
            // What stands after the contents of an element is in the wrong
            // place now, and all else is right.
            if all.iter().any(|a| a.0 .1 != 0) {
                all.sort_by(|a, b| in_order(p, a.0, b.0));
            }
        }
        out
    }
    /// Whether a box is not shown, with all that is in it.
    pub fn is_veiled(&self, d: &super::Doc, id: kobo_flow::Id) -> bool {
        !self.veiled.is_empty() && d.of(id).is_some_and(|one| self.veiled.contains(&one))
    }
    /// The same for an element, by itself or with one that it is in.
    pub fn is_in_veiled(&self, p: &Page, n: NodeId) -> bool {
        let mut all = std::iter::once(n).chain(crate::focus::flat_ancestors(p, n));
        !self.veiled.is_empty() && all.any(|a| self.veiled.contains(&(a, 0)))
    }
    /// Whether anything of a box can be seen by one that is placed by it. What
    /// is cut off only together with that one, further out, is still seen.
    fn is_in_sight(&self, p: &Page, a: One, one: One) -> bool {
        let is_hidden = self.own_dress(p, a).is_some_and(|(_, d)| !d.visible);
        let above = std::iter::successors(Some(a.0), |&n| p.dom.composed_parent(n));
        let is_veiled = !self.veiled.is_empty()
            && (self.veiled.contains(&a) || { above }.any(|n| self.veiled.contains(&(n, 0))));
        if is_hidden || is_veiled {
            return false;
        }
        let Some(r) = self.seen_at(p, a) else {
            return true;
        };
        let doc = p.dom.node(one.0).doc;
        let own = self.docs.get(&doc).zip(self.own_id(one));
        let around = own.and_then(|(d, id)| Boxes::holder(d, id));
        let is_far = |n: NodeId| around.is_some_and(|h| p.dom.contains(n, h));
        let size = [r.width, r.height];
        let mut left = [[r.x, r.x + r.width], [r.y, r.y + r.height]];
        let mut at = match a.1 {
            0 => self.around(p, a.0).and_then(|x| x.1),
            _ => Some(a.0),
        };
        let mut steps = 0;
        while let Some(n) = at.filter(|&n| !is_far(n) && steps < 10_000) {
            steps += 1;
            let Some((clip, up)) = self.around(p, n) else {
                break;
            };
            if let Some(c) = clip {
                let c = c.rect;
                let cut = [[c.x, c.x + c.width], [c.y, c.y + c.height]];
                for i in 0..2 {
                    left[i] = [left[i][0].max(cut[i][0]), left[i][1].min(cut[i][1])];
                    // One without any size is there as long as its place is.
                    let least = if size[i] > 0.0 { 1.0 / 64.0 } else { 0.0 };
                    if left[i][1] - left[i][0] < least {
                        return false;
                    }
                }
            }
            at = up;
        }
        true
    }
    /// Which of the places its styles name an element has got.
    pub(super) fn taken(&self, n: NodeId) -> Taken {
        let Some(x) = self.placed.get(&(n, 0)) else {
            return Taken::default();
        };
        Taken {
            name: x.called[x.now].clone(),
            around: x.both.around,
            own: x.both.own,
        }
    }
    /// The same for a box that `holder` holds, which may stand in columns too.
    fn seen_from(&self, p: &Page, one: One, holder: kobo_flow::Id) -> Option<Rect> {
        let mut r = match one.1 {
            0 => self.anchor_border(p, one.0, holder)?,
            _ => self.seen_at(p, one)?,
        };
        // Whoever is in the same columns is placed before it goes to them.
        let d = self.docs.get(&p.dom.node(one.0).doc);
        if let Some((d, id)) = d.zip(self.own_id(one)) {
            let [x, y] = d.flow.column_shift(id, holder).map(f64::from);
            (r.x, r.y) = (r.x - x, r.y - y);
        }
        Some(r)
    }
    /// Where a box is seen, or one made beside the contents of an element.
    fn seen_at(&self, p: &Page, one: One) -> Option<Rect> {
        match one.1 {
            0 => self.border(p, one.0),
            _ => self.border_of(p, p.dom.node(one.0).doc, self.own_id(one)?),
        }
    }
}
/// Whether some box may stay where it was when it was drawn last. A page that
/// names no other places for its boxes has none, and else a frame has to know
/// where they are even if nobody has asked.
pub fn is_any(_: &Page) -> bool {
    areas::has_tries()
}
/// A frame is drawn with every box where it is now.
pub fn drawn(p: &mut Page) {
    if !is_any(p) {
        return;
    }
    for x in p.part::<Boxes>().placed.values_mut().filter(|x| x.fits) {
        x.drawn = Some(x.now);
    }
}
/// In the order of the page, where a box made after what is in an element
/// comes behind all of that.
fn in_order(p: &Page, a: One, b: One) -> Ordering {
    if a.0 == b.0 {
        return a.1.cmp(&b.1);
    }
    let is_behind = |a: One, b: One| a.1 == 2 && p.dom.contains(a.0, b.0);
    match (is_behind(a, b), is_behind(b, a)) {
        (true, _) => Ordering::Greater,
        (_, true) => Ordering::Less,
        _ => p.dom.order(a.0, b.0),
    }
}
/// Whether a property may be another one because of where such a box is.
pub fn is_about(name: &str) -> bool {
    let logical = ["inset-", "margin-", "min-", "max-"];
    let logical = logical.iter().any(|l| name.starts_with(l)) || name.ends_with("-size");
    let own = [AREA, ANCHOR, ALIGN[0], ALIGN[1], "width", "height"];
    logical && name != "font-size" || SIDES.contains(&name) || own.contains(&name)
}
/// Whether a box is to stand beside the middle of another one.
pub fn is_centered(vm: &mut Vm, k: Key) -> bool {
    ALIGN
        .iter()
        .any(|a| is_by_the_middle(&cascade::named(vm, k, a)))
}
/// How wide or high an element that is placed by another one is told to be, once
/// that is known.
pub fn size_said(p: &Page, n: NodeId, name: &str) -> Option<String> {
    let placed = &p.part_ref::<Boxes>()?.placed;
    let is_size = SIZES.iter().any(|s| s[0] == name);
    let says = &placed.get(&(n, 0)).filter(|_| is_size)?.says;
    says.get(name).map(|t| t.to_string())
}
/// The value of a property of a box that is placed by another one, where that
/// is not what its own styles say. The layout is up to date.
pub fn told(vm: &mut Vm, k: Key, name: &str) -> Option<String> {
    let i = match k.1 {
        0 => 0,
        of => (0..2).find(|&i| super::beside(vm, i) == of)? as u8 + 1,
    };
    let p = page(vm);
    let b = p.part_ref::<Boxes>()?;
    let one = (k.0, i);
    let says = &b.placed.get(&one)?.says;
    let (id, _) = b.own_dress(p, one)?;
    let d = b.docs.get(&p.dom.node(k.0).doc)?;
    let look = d.flow.look(id);
    let px = |x: f32| Some(number((f64::from(x) * 64.0).round() / 64.0) + "px");
    let place = d.flow.place(id);
    if !look.is_out() {
        return None;
    }
    if let Some(i) = SIDES.iter().position(|s| *s == name) {
        return match look.inset[i] {
            Len::Px(x) => px(x),
            _ => Some(number(b.insets_of(d, id)?.0[i]) + "px"),
        };
    }
    if let Some(i) = MARGINS.iter().position(|s| *s == name) {
        return px(place.margin[i]);
    }
    if let (Some(i), true) = (SIZES.iter().position(|s| s[0] == name), i != 0) {
        let (b, q) = (place.border, place.padding);
        let edges = match (look.border_box, i) {
            (true, _) => 0.0,
            (_, 0) => b[1] + b[3] + q[1] + q[3],
            _ => b[0] + b[2] + q[0] + q[2],
        };
        return px((place.size[i] - edges).max(0.0));
    }
    let own = says
        .get(name)
        .filter(|_| !SIZES.iter().any(|s| s[0] == name));
    // The least it may be is nothing at all if nobody says more.
    let is_least = name.starts_with("min-");
    own.map(|t| match &**t {
        "auto" if is_least => "0px".into(),
        t => t.to_string(),
    })
}

impl Work<'_> {
    /// Places all boxes that go by another one.
    pub(super) fn place_by_others(&mut self) {
        let p = page(self.vm);
        let main = p.main_doc();
        self.b.stood = (self.b.window_scroll(p, main), self.b.scrolls.clone());
        self.filled.clear();
        if self.b.anchored.is_empty() {
            self.b.veiled.clear();
            return;
        }
        let mut all: Vec<One> = self.b.anchored.iter().copied().collect();
        {
            let p = page(self.vm);
            let b = &self.b;
            all.retain(|&o| {
                p.dom.node(o.0).connected && b.own_dress(p, o).is_some_and(|d| d.1.anchored)
            });
            all.sort_unstable_by_key(|o| o.1);
            p.dom.sort(&mut all, |o| o.0);
        }
        // Most elements are spoken of by the sheets of their own tree only.
        let p = page(self.vm);
        let is_apart = |n: NodeId| {
            let has = p.dom.element(n).is_some_and(|e| e.shadow.is_some());
            has || p.dom.shadow(p.dom.root(n)).is_some() || p.dom.assigned_slot(n).is_some()
        };
        let named = self.b.named.iter().copied();
        let apart: Vec<One> = named.filter(|a| is_apart(a.0)).collect();
        let scoped = self.b.scoped.iter().copied();
        let scopes: Vec<NodeId> = scoped.filter(|&n| is_apart(n)).collect();
        let mut trees = HashMap::new();
        for a in apart {
            let k = self.key_of(a);
            let all = cascade::said_in(self.vm, k, "anchor-name");
            trees.insert(a, all[0]);
        }
        self.b.scope_trees.clear();
        for n in scopes {
            let all = cascade::said_in(self.vm, (n, 0), "anchor-scope");
            self.b.scope_trees.insert(n, all[0]);
        }
        let names = self.b.by_name(page(self.vm), &trees);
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
        let anchored = &self.b.anchored;
        self.b.placed.retain(|one, _| anchored.contains(one));
        self.b.veiled.retain(|one| anchored.contains(one));
    }
    /// All that the styles of a box name for its place: its own first, and then
    /// what is tried when it does not fit there.
    fn tries(&mut self, k: Key, dress: &super::Dress, both: Both) -> (Vec<Says>, Vec<Rc<str>>) {
        let mode = cascade::base(self.vm, k).mode;
        let mut says = Says::new();
        let sides = SIDES.iter().chain(&MARGINS).chain(SIZES.iter().flatten());
        for &name in sides.chain(&ALIGN).chain(&[AREA, ANCHOR]) {
            says.insert(name, cascade::named(self.vm, k, name));
        }
        // Whatever box goes for the parent goes for this one too.
        let mut up = Some(k);
        while says.get(ANCHOR).is_some_and(|t| **t == *"match-parent") {
            up = up.and_then(|u| cascade::above(self.vm, u));
            let own = up.map_or("normal".into(), |u| cascade::named(self.vm, u, ANCHOR));
            says.insert(ANCHOR, own);
        }
        let list = cascade::named(self.vm, k, TRIES);
        let mut tries = vec![says.clone()];
        let mut called: Vec<Rc<str>> = vec!["".into()];
        if &*list == "none" {
            return (tries, called);
        }
        let trees = cascade::said_in(self.vm, k, TRIES);
        for one in decl::commas(&list) {
            if tries.len() > MOST_TRIES {
                break;
            }
            let mut s = says.clone();
            let mut words = decl::words(one).into_iter().peekable();
            if let Some(name) = words.next_if(|w| w.starts_with("--")) {
                let Some(r) = cascade::position_try(self.vm, &trees, &name) else {
                    continue;
                };
                let What::PositionTry { body, .. } = &r.what else {
                    continue;
                };
                for (name, t) in says_of(&body.get(), &dress.customs, mode) {
                    if cascade::is_held(self.vm, k, name) {
                        continue;
                    }
                    let t = match &*t {
                        "revert-layer" => continue,
                        "initial" | "unset" | "revert" => {
                            props::long(props::id(name)).initial.into()
                        }
                        "inherit" => match cascade::above(self.vm, k) {
                            Some(up) => cascade::named(self.vm, up, name),
                            None => continue,
                        },
                        _ => t,
                    };
                    s.insert(name, t);
                }
            }
            let line = usize::from(both.own.upright);
            let mut area = Vec::new();
            for w in words {
                match &*w {
                    "flip-block" => flipped(&mut s, 1 - line, both),
                    "flip-inline" => flipped(&mut s, line, both),
                    "flip-x" => flipped(&mut s, 0, both),
                    "flip-y" => flipped(&mut s, 1, both),
                    "flip-start" => turned(&mut s, both),
                    _ => area.push(w),
                }
            }
            if !area.is_empty() {
                s.insert(AREA, area.join(" ").into());
            }
            tries.push(s);
            called.push(one.into());
        }
        (tries, called)
    }
    fn key_of(&mut self, (n, i): One) -> Key {
        match i {
            0 => (n, 0),
            i if i >= super::markers::GROUP => (n, self.part_number((n, i))),
            i => (n, super::beside(self.vm, usize::from(i) - 1)),
        }
    }
    fn place_by_other(&mut self, one: One, names: &Names) {
        let n = one.0;
        self.b.veiled.remove(&one);
        let k = self.key_of(one);
        let p = page(self.vm);
        let doc = p.dom.node(n).doc;
        let Some((id, dress)) = self.b.own_dress(p, one) else {
            return;
        };
        let Some(d) = self.b.docs.get(&doc) else {
            return;
        };
        if !dress.look.is_out() {
            self.b.placed.remove(&one);
            return;
        }
        // The box it is measured from, as it is seen.
        let holder = d.flow.holder(id);
        let view = d.flow.view().map(f64::from);
        let mut around = if holder == PAGE {
            let (x, y) = match dress.look.position {
                Position::Fixed => (0.0, 0.0),
                _ => self.b.window_scroll(p, doc),
            };
            Rect::new(-x, -y, view[0], view[1])
        } else {
            self.b.padding_seen(p, doc, holder)
        };
        let whole = [around.width, around.height];
        let area = d.flow.area_of(id, holder).map(|a| a.map(f64::from));
        if let Some([x, y, w, h]) = area {
            around = Rect::new(around.x + x, around.y + y, w, h);
        }
        // What is fixed to the window is not scrolled with the page.
        let is_scrolled = match holder {
            PAGE => dress.look.position != Position::Fixed,
            h if d.flow.is_in_lines(h) => false,
            h => d.flow.look(h).overflow.iter().any(|o| o.scrolls()),
        };
        let all = match is_scrolled && area.is_none() {
            true => {
                let filled = self.filled.entry((doc, holder));
                let [l, t, r, b] = filled
                    .or_insert_with(|| d.flow.room_within(holder))
                    .map(f64::from);
                [l, t, r - l, b - t]
            }
            false => [0.0, 0.0, around.width, around.height],
        };
        let outer = match holder {
            PAGE => d.flow.root(),
            h => Some(h),
        };
        let both = Both {
            around: outer.map_or(Ways::default(), |h| ways(d.flow.look(h).mode)),
            own: ways(dress.look.mode),
        };
        let mut reach = match (area, holder) {
            // An area of a grid is no wall for what stands beside something.
            (Some([x, y, ..]), _) => [-x, -y, whole[0], whole[1]],
            (None, PAGE) if dress.look.position == Position::Fixed => {
                let (x, y) = self.b.window_scroll(p, doc);
                let [l, t, r, b] = d.flow.room_within(PAGE).map(f64::from);
                [l - x, t - y, r - l, b - t]
            }
            _ => all,
        };
        if holder == PAGE && dress.look.position != Position::Fixed {
            // The page grows with what is placed on it.
            for i in 0..2 {
                reach[i + 2] += f64::from(MOST_FAR);
                if both.around.far[i] {
                    reach[i] -= f64::from(MOST_FAR);
                }
            }
        }
        // Which of them it goes by when no name is given: for a box made beside
        // the contents of an element that is the element.
        let source = match one.1 {
            0 => crate::popover::source(p, n),
            _ => Some(n),
        };
        let env = dress.env;
        let (mut tries, mut called) = self.tries(k, &dress, both);
        // Names of its own tree and those around it, and of the one it holds.
        let own = page(self.vm).dom.root(n);
        let mut trees = matching::outward(self.vm, own);
        let dom = &page(self.vm).dom;
        trees.extend(dom.element(n).and_then(|e| e.shadow));
        trees.extend(dom.assigned_slot(n).map(|s| dom.root(s)));
        let p: &Page = page(self.vm);
        let make = |b: &Boxes, s: &Says| {
            let own = s.get(ANCHOR).map(|t| &**t).filter(|t| t.starts_with("--"));
            // As usual the element goes for it only where an area is asked for.
            let has_area = s.get(AREA).is_some_and(|t| **t != *"none");
            let is_none = s.get(ANCHOR).is_some_and(|t| match &**t {
                "none" => true,
                "normal" => !has_area,
                _ => false,
            });
            let find = |name: Option<&str>| -> Option<[f64; 4]> {
                let a = match name.or(own) {
                    Some(name) => b.anchor(p, one, name, names.get(name)?, &trees)?,
                    None => (source.filter(|_| !is_none)?, 0),
                };
                let r = b.seen_from(p, a, holder)?;
                Some([r.x - around.x, r.y - around.y, r.width, r.height])
            };
            let a = Around {
                env: &env,
                whole: [around.width, around.height],
                all,
                reach,
                ways: both,
                find: &find,
            };
            attempt(s, &dress.look.style, &a)
        };
        let mut made: Vec<Attempt> = tries.iter().map(|s| make(&self.b, s)).collect();
        if made.len() > 1 {
            let order = cascade::named(self.vm, k, "position-try-order");
            let line = usize::from(both.around.upright);
            let axis = match &*order {
                "most-width" => Some(0),
                "most-height" => Some(1),
                "most-inline-size" => Some(line),
                "most-block-size" => Some(1 - line),
                _ => None,
            };
            if let Some(i) = axis {
                let names = tries.into_iter().zip(called);
                let mut all: Vec<_> = made.into_iter().zip(names).collect();
                all.sort_by(|a, b| b.0.bounds[2 + i].total_cmp(&a.0.bounds[2 + i]));
                let names: Vec<_>;
                (made, names) = all.into_iter().unzip();
                (tries, called) = names.into_iter().unzip();
            }
        }
        let Some(d) = self.b.docs.get_mut(&doc) else {
            return;
        };
        let from = area.map_or([0.0; 2], |a| [a[0] as f32, a[1] as f32]);
        let mut fits = |i: usize| {
            let a = &made[i];
            d.flow.stand(id, a.look.clone(), a.stand);
            let [x, y, w, h] = d.flow.stood(id);
            let [left, top] = d.flow.column_shift(id, holder);
            let (x, y) = (x - left - from[0], y - top - from[1]);
            let [l, t, r, b] = a.bounds;
            let near = 1.0 / 16.0;
            x >= l - near && y >= t - near && x + w <= l + r + near && y + h <= t + b + near
        };
        let list = cascade::named(self.vm, k, TRIES);
        let old = self.b.placed.remove(&one);
        let old = old.filter(|o| o.list == list && o.tries == tries);
        let drawn = old.and_then(|o| o.drawn);
        let is_single = made.len() == 1;
        let found = match is_single {
            true => fits(0).then_some(0),
            false => drawn.into_iter().chain(0..made.len()).find(|&i| fits(i)),
        };
        // If none of them fits it stays where it was drawn, or in the first.
        let now = found.or(drawn).unwrap_or(0);
        if found.is_none() && !is_single {
            fits(now);
        }
        let shown = cascade::named(self.vm, k, SHOWN);
        let is_shown = &*shown == "always" || {
            let p: &Page = page(self.vm);
            let own = tries[now].get(ANCHOR).map(|t| &**t);
            let by = match own {
                Some(name) if name.starts_with("--") => names
                    .get(name)
                    .and_then(|all| self.b.anchor(p, one, name, all, &trees)),
                Some("none") => None,
                Some("normal") if tries[now].get(AREA).is_none_or(|t| **t == *"none") => None,
                _ => source.map(|s| (s, 0)),
            };
            let goes_by = goes_by_the_usual(&tries[now]);
            shown.split(' ').all(|w| match w {
                "no-overflow" => found.is_some(),
                "anchor-valid" | "anchors-valid" => !goes_by || by.is_some(),
                "anchor-visible" | "anchors-visible" => {
                    !goes_by || by.is_none_or(|a| self.b.is_in_sight(p, a, one))
                }
                _ => true,
            })
        };
        if !is_shown {
            self.b.veiled.insert(one);
        }
        let placed = Placed {
            tries,
            list,
            called,
            both,
            now,
            fits: found.is_some(),
            drawn,
            says: std::mem::take(&mut made[now].says),
        };
        self.b.placed.insert(one, placed);
    }
}
/// So many boxes are moved with those that are placed by others, and no more.
const MOST_MOVED: usize = if cfg!(test) { 2_000 } else { 200_000 };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LivePage, Options};

    /// A page of 500 by 400.
    fn page_of(html: &str) -> LivePage {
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
        p
    }
    /// Its answer to a script.
    fn asked(html: &str, js: &str) -> String {
        page_of(html).eval(js).expect("the page answers")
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
    fn a_box_goes_out_of_sight_with_the_one_it_is_placed_by() {
        let html = "<!DOCTYPE html><style>body { margin: 0 }
            .s { overflow: hidden; height: 50px } .a { anchor-name: --a; height: 20px }
            .t { position: absolute; position-anchor: --a; top: anchor(top); left: 100px;
                 width: 40px; height: 20px }
            .o { position-visibility: no-overflow; width: 9999px }
            .v { position-anchor: --none; top: anchor(top, 0px); left: 200px }</style>
            <div class=s><div class=a></div><div style='height: 500px'></div></div>
            <div class=t id=t></div><div class='t o' id=o></div>
            <div class='t v' id=v style='position-visibility: anchor-valid'></div>";
        let js = "const at = x => document.elementFromPoint(x, 10).id;
            const now = () => [at(110), at(210)].join();
            const first = now(); document.querySelector('.s').scrollTop = 20;
            document.querySelector('#t').style.top = '0'; const same = now();
            document.querySelector('#t').style.top = '';
            document.querySelector('#t').style.top = 'calc(anchor(top) + 20px)';
            [first, same, now()].join(' ')";
        // Nothing hangs on the other box while the top is said outright.
        assert_eq!(asked(html, js), "t, t, ,");
    }
    #[test]
    fn a_box_that_goes_beyond_its_room_is_put_away_without_another_one_to_go_by() {
        let html = "<!DOCTYPE html><style>body { margin: 0 }
            .c { position: relative; width: 200px; height: 50px }
            .t { position: absolute; top: 0; left: 0; width: 40px; height: 60px;
                 position-visibility: no-overflow }</style>
            <div class=c><div class=t></div></div>
            <div class=c><div class=t id=b style='height: 50px'></div></div>";
        let js = "[10, 60].map(y => document.elementFromPoint(10, y).id).join()";
        assert_eq!(asked(html, js), ",b");
    }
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
    fn a_box_in_columns_goes_to_the_one_where_the_other_box_is() {
        let html = "<!DOCTYPE html><style>
            body {margin:0}
            .columns {columns:2; width:100px; height:40px; gap:0; column-fill:auto}
            .anchor {anchor-name:--a; width:20px; height:20px}
            .m {position:absolute; position-anchor:--a; top:anchor(top); left:anchor(right);
                width:10px; height:10px}
            </style><div class=columns><div style='height:10px'></div>
            <div style='position:relative'><div style='height:40px'></div>
            <div class=anchor></div><div class=m></div></div></div>";
        assert_eq!(asked(html, WHERE), "70,10,10,10");
    }

    #[test]
    fn names_are_kept_in_only_by_the_tree_that_gave_them() {
        let html = "<!DOCTYPE html><style>
            body {margin:0; position:relative}
            .anchor {height:10px; anchor-name:--a}
            .m {position:absolute; position-anchor:--a; top:anchor(bottom, 1px); left:0;
                width:5px; height:5px}
            #far::part(scope) {anchor-scope:all}
            </style><div class=anchor></div>
            <div id=near><template shadowrootmode=open><style>div {anchor-scope:--a}</style>
            <div><slot></slot></div></template><div class=m></div></div>
            <div id=far><template shadowrootmode=open><div part=scope><slot></slot></div>
            </template><div class=m></div></div>";
        assert_eq!(asked(html, WHERE), "0,10,5,5 0,1,5,5");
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
    fn a_place_can_be_turned_upside_down() {
        let mut s = Says::new();
        s.insert("top", "calc(anchor(--top bottom) + 4px)".into());
        s.insert("bottom", "auto".into());
        s.insert("left", "anchor(20%, 3px)".into());
        s.insert("right", "auto".into());
        s.insert(AREA, "span-left bottom".into());
        flipped(&mut s, 1, Both::default());
        assert_eq!(&*s["bottom"], "calc(anchor(--top top) + 4px)");
        assert_eq!(&*s["top"], "auto");
        assert_eq!(&*s[AREA], "span-left top");
        flipped(&mut s, 0, Both::default());
        assert_eq!(&*s["right"], "anchor(80%, 3px)");
        assert_eq!(&*s[AREA], "span-right top");
    }

    #[test]
    fn a_box_turned_on_its_corner_swaps_its_sides_and_its_sizes() {
        let mut s = Says::new();
        s.insert("left", "anchor(right)".into());
        s.insert("top", "anchor(calc(10% + 20%))".into());
        s.insert("width", "anchor-size(height)".into());
        s.insert("height", "5px".into());
        s.insert("justify-self", "right".into());
        s.insert("align-self", "center".into());
        turned(&mut s, Both::default());
        assert_eq!(&*s["top"], "anchor(bottom)");
        assert_eq!(&*s["height"], "anchor-size(width)");
        assert_eq!(&*s["width"], "5px");
        assert_eq!([&*s["justify-self"], &*s["align-self"]], ["center", "end"]);
        flipped(&mut s, 0, Both::default());
        assert_eq!(&*s["right"], "anchor(calc(100% - calc(10% + 20%)))");
    }

    #[test]
    fn what_hangs_on_another_box_is_only_taken_where_it_means_something() {
        let takes = |p: &str, v: &str| {
            let js = format!("CSS.supports('{p}', '{v}')");
            asked("<!DOCTYPE html>", &js) == "true"
        };
        assert!(takes("left", "anchor(right)"));
        assert!(takes("top", "calc(anchor(--a 20%, 3px) + 1px)"));
        assert!(takes("width", "anchor-size(10px)"));
        assert!(takes("margin-left", "anchor-size(--a width)"));
        assert!(!takes("left", "anchor()"));
        assert!(!takes("left", "anchor(near)"));
        assert!(!takes("width", "anchor(right)"));
        assert!(!takes("border-left-width", "anchor-size(width)"));
        assert!(!takes("position-try-fallbacks", "flip-x flip-x"));
        assert!(takes(
            "position-try",
            "most-width flip-x, --a flip-y, top left"
        ));
    }

    #[test]
    fn a_box_that_is_too_large_for_its_area_uses_the_room_around_that() {
        let page = "<!DOCTYPE html><style>
            #c { position: relative; width: 200px; height: 200px }
            #a { position: absolute; top: 90px; left: 50px; width: 40px; height: 30px; anchor-name: --a }
            #m { position: absolute; position-anchor: --a; position-area: bottom; width: 40px }
            </style><div id=c><div id=a></div><div id=m></div></div>";
        let at = |h: u32| asked(page, &format!("m.style.height = '{h}px'; m.offsetTop"));
        assert_eq!([at(50), at(100), at(300)], ["120", "100", "0"]);
    }

    #[test]
    fn a_box_with_one_side_said_stands_there_whether_it_fits_or_not() {
        let page = "<!DOCTYPE html><style>
            #c { position: relative; width: 200px; height: 200px }
            #a { position: absolute; top: 100px; left: 100px; width: 40px; height: 40px; anchor-name: --a }
            #m { position: absolute; position-anchor: --a; position-area: top left; width: 50px;
                 height: 50px }
            </style><div id=c><div id=a></div><div id=m></div></div>";
        let js = "const out = []; for (const [k, v] of [['top', '100%'], ['right', '10px'],
            ['placeSelf', 'safe anchor-center'], ['placeSelf', 'unsafe anchor-center']]) {
            m.style = ''; m.style[k] = v; out.push(m.offsetLeft + ' ' + m.offsetTop) } out.join()";
        assert_eq!(asked(page, js), "50 100,40 50,50 50,95 95");
    }

    #[test]
    fn a_box_on_the_page_may_go_where_that_can_be_scrolled() {
        let at = |position: &str, align: &str, height: &str| {
            let page = format!(
                "<!DOCTYPE html><style>html {{ height: {height} }} body {{ margin: 0 }}
                 #a {{ position: absolute; top: 80vh; width: 40px; height: 20px; anchor-name: --a }}
                 #m {{ position: {position}; position-anchor: --a; position-area: bottom center;
                      place-self: {align}; width: 10px; height: 40vh }}</style>
                 <div id=a></div><div id=m></div>"
            );
            let is = "m.offsetTop === a.offsetTop + 20 ? 'below' :
                Math.abs(m.offsetTop + m.offsetHeight - innerHeight) < 2 ? 'within' : m.offsetTop";
            asked(&page, is)
        };
        assert_eq!(at("absolute", "normal", "auto"), "below");
        assert_eq!(at("fixed", "normal", "auto"), "within");
        assert_eq!(at("fixed", "unsafe normal", "auto"), "below");
        assert_eq!(at("fixed", "normal", "200vh"), "below");
        assert_eq!(at("fixed", "safe normal", "200vh"), "within");
    }

    #[test]
    fn a_name_is_only_found_among_boxes_in_what_the_box_is_measured_from() {
        let cb = "<div style='position: relative; width: 300px'>
            <div style='anchor-name: --a; height: 10px; width: WIDTH'></div>
            <div class=t style='position: absolute; height: 1px; width: anchor-size(--a width, 7px)'>
            </div></div>";
        let page = ["20px", "30px"].map(|w| cb.replace("WIDTH", w)).concat();
        let page = format!("<!DOCTYPE html>{page}");
        let wide = "[...document.querySelectorAll('.t')].map(e => e.offsetWidth).join()";
        assert_eq!(asked(&page, wide), "20,30");
    }

    #[test]
    fn a_box_stays_in_the_place_where_it_was_drawn_until_it_does_not_fit_there() {
        let page = "<!DOCTYPE html><style>
            #c { position: relative; width: 400px; height: 400px }
            #a { position: relative; top: 100px; width: 100px; height: 100px; anchor-name: --a }
            #m { position: absolute; position-anchor: --a; position-area: top;
                position-try-fallbacks: flip-block; width: 50px; height: 200px;
                container-type: anchored }
            @container anchored(fallback: flip-block) { b { --at: below } }
            </style><div id=c><div id=a></div><div id=m><b id=b></b></div></div>";
        let mut p = page_of(page);
        let mut told = Vec::new();
        for top in ["100px", "150px", "200px"] {
            let js = format!(
                "a.style.top = '{top}';
                    [m.offsetTop, getComputedStyle(b).getPropertyValue('--at')].join('')"
            );
            told.push(p.eval(&js).expect("the page answers"));
            crate::layout::in_frame(&mut p.vm, 0.0).expect("nothing stops it");
        }
        assert_eq!(told, ["200below", "200below", "0"]);
    }

    #[test]
    fn another_place_does_not_change_what_a_style_says_is_important() {
        let page = "<!DOCTYPE html><style>
            #c { position: relative; width: 100px; height: 100px }
            #m { position: absolute; left: 10px !important; top: 0; width: 150px; height: 20px;
                position-try-fallbacks: --t }
            @position-try --t { left: 50px; top: 60px; width: 30px; --x: 1 }
            </style><div id=c><div id=m></div></div>";
        let js = "[m.offsetLeft, m.offsetTop, m.offsetWidth, getComputedStyle(m).minWidth,
            document.styleSheets[0].cssRules[2].style.length].join()";
        assert_eq!(asked(page, js), "10,60,30,0px,3");
    }

    #[test]
    fn names_do_not_leave_the_tree_they_are_given_in() {
        let page = "<!DOCTYPE html><style>body { margin: 0 } #m { position: absolute;
                left: anchor(--in left, 3px); top: anchor(--out top, 4px);
                position-try-fallbacks: none } #o { anchor-name: --out; height: 9px }</style>
            <div id=h></div><div id=o></div><div id=m></div>";
        let js = "const r = h.attachShadow({ mode: 'open' });
            r.innerHTML = `<style>div { anchor-name: --in; margin-left: 30px; height: 40px }
                p { position: absolute; margin: 0; left: 9999px; position-try-fallbacks: --t }
                @position-try --t { left: 6px }</style><div></div><p>x</p>`;
            [m.offsetLeft, m.offsetTop, r.querySelector('p').offsetLeft].join()";
        assert_eq!(asked(page, js), "3,40,6");
    }

    #[test]
    fn a_page_that_goes_to_the_left_can_be_scrolled_there() {
        let page = "<!DOCTYPE html><html dir=rtl><style>body { margin: 0 }</style>
            <div style='width: 900px; height: 10px'>";
        let js = "scrollTo(-100, 0); const a = [scrollX, document.documentElement.scrollWidth];
            scrollTo(50, 0); a.push(scrollX); scrollTo(-9999, 0); [...a, scrollX].join()";
        assert_eq!(asked(page, js), "-100,900,0,-400");
    }

    #[test]
    fn a_box_beside_another_one_has_all_the_room_that_can_be_scrolled_to() {
        let page = "<!DOCTYPE html><style>
            #s { position: relative; overflow: hidden; width: 80px; height: 80px; padding: 10px }
            #f { width: 180px; height: 180px } #a { anchor-name: --a; width: 50px; height: 50px }
            #m, #n { position: absolute; inset: 0 } #m { position-anchor: --a }
            </style><div id=s><div id=f><div id=a></div></div><div id=m></div><div id=n></div></div>";
        let js = "const at = e => [e.offsetWidth, e.offsetHeight];
            const all = [at(m), at(n)]; m.style.positionArea = 'bottom right';
            [...all, m.offsetLeft, m.offsetTop, s.scrollHeight].join()";
        assert_eq!(asked(page, js), "200,200,100,100,60,60,200");
    }

    #[test]
    fn a_box_far_down_a_long_page_stands_below_the_other_one() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }
            #a { anchor-name: --a; margin-top: 1500px; height: 20px }
            #m { position: absolute; position-anchor: --a; position-area: bottom; height: 90px }
            </style><div id=a></div><div style='height: 300px'></div><div id=m></div>";
        assert_eq!(asked(page, "m.offsetTop"), "1520");
    }

    #[test]
    fn a_box_in_a_line_with_a_border_is_measured_from_within_that() {
        let page = "<!DOCTYPE html><span style='position: relative; border: 10px solid'><i id=a
            style='anchor-name: --a; display: inline-block; width: 10px; height: 10px'></i><i id=m
            style='position: absolute; left: anchor(--a right); top: anchor(--a bottom)'></i></span>";
        let js = "const r = e => e.getBoundingClientRect();
            [r(m).left - r(a).right, r(m).top - r(a).bottom].join()";
        assert_eq!(asked(page, js), "0,0");
    }

    #[test]
    fn scripts_read_the_sizes_of_a_box_in_pixels() {
        let page = "<!DOCTYPE html><div style='position: absolute; width: 20px; anchor-name: --a'>
            </div><div id=m style='position: absolute; width: calc(anchor-size(--a width) * 2)'></div>";
        let js = "[m.computedStyleMap().get('width'), getComputedStyle(m).width].join()";
        assert_eq!(asked(page, js), "40px,40px");
    }
}
