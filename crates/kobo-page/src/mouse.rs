//! What a mouse does to a page by itself: it marks the text it is drawn over,
//! moves sliders, and carries things from one place to another.
//!
//! None of this is for a tap of a finger, which says nothing but what it
//! touched.

mod pull;

use crate::editing::{self, Unit};
use crate::event::{fire, Target};
use crate::focus::{editing_host, flat_ancestors};
use crate::forms::{self, Type};
use crate::page::{page, Page, Part};
use crate::transfer::{self, Hands};
use crate::ui::{self, Shot};
use crate::windows::in_realm_of;
use kobo_dom::range::Point;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Marker, Obj, Res, Vm};
use std::any::Any;

type At = (f64, f64);

/// A hand shakes, so a press that moves less than this is only a press.
pub const SHAKES: f64 = 3.0;

#[derive(Default)]
struct Mouse {
    doing: Doing,
}
#[derive(Default)]
enum Doing {
    #[default]
    Nothing,
    /// Text is marked from what was pressed to where the mouse is.
    Marking {
        from: At,
        first: (Point, Point),
        by: Unit,
        drawn: bool,
    },
    /// The same in a field, whose letters are counted.
    Writing {
        field: NodeId,
        from: At,
        first: (usize, usize),
        by: Unit,
        drawn: bool,
    },
    Sliding {
        slider: NodeId,
        before: Text,
    },
    /// Something was pressed that is carried away if the mouse moves.
    Holding {
        what: Held,
        from: At,
    },
    Carrying(Load),
    /// A box is made larger or smaller by its corner.
    Pulling(pull::Pull),
}
#[derive(Clone, Copy)]
enum Held {
    Thing(NodeId),
    /// What is marked in a field, and the letter that was pressed.
    Typed(NodeId, usize),
    /// What is marked on the page, and the place in it that was pressed.
    Marked(Point),
}
impl Held {
    fn node(self) -> NodeId {
        match self {
            Held::Thing(n) | Held::Typed(n, _) | Held::Marked((n, _)) => n,
        }
    }
}
/// Where text that is carried comes from, for when it goes and does not only
/// send a copy.
#[derive(Clone, Copy)]
enum Source {
    Typed(NodeId, usize, usize),
    /// A range that stays with its text while the page changes.
    Marked(Obj),
}
struct Load {
    thing: NodeId,
    data: Obj,
    source: Option<Source>,
    /// What was told that something is over it.
    over: Option<NodeId>,
    /// What would become of it here.
    effect: &'static str,
}
impl Part for Mouse {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Doing::Carrying(l) = &self.doing {
            m.object(l.data);
            if let Some(Source::Marked(range)) = l.source {
                m.object(range);
            }
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        match &self.doing {
            Doing::Nothing => Vec::new(),
            Doing::Marking { first, .. } => vec![first.0 .0, first.1 .0],
            Doing::Sliding { slider, .. } => vec![*slider],
            Doing::Writing { field, .. } => vec![*field],
            Doing::Holding { what, .. } => vec![what.node()],
            Doing::Pulling(p) => vec![p.of],
            Doing::Carrying(l) => {
                let field = match l.source {
                    Some(Source::Typed(n, ..)) => Some(n),
                    _ => None,
                };
                l.over.into_iter().chain(field).chain([l.thing]).collect()
            }
        }
    }
}
fn doing(vm: &mut Vm) -> &mut Doing {
    &mut page(vm).part::<Mouse>().doing
}
/// Whether the mouse has something with it. It then marks nothing.
pub fn is_carrying(vm: &mut Vm) -> bool {
    matches!(doing(vm), Doing::Carrying(_))
}

/// The field that a press on `n` is in, and before which of its letters it is.
pub fn typed_at(vm: &mut Vm, n: NodeId, at: At) -> Option<(NodeId, usize)> {
    let p = page(vm);
    let field = flat_ancestors(p, n).find(|&a| crate::field::is_field(p, a))?;
    if forms::is_disabled(&p.dom, field) {
        return None;
    }
    let letter = crate::boxes::typed::letter(vm, field, at)?;
    Some((field, letter))
}
/// The first button went down on `n`, for the `detail`th time in a row, and no
/// script had anything against it. True when the caret needs no other place.
pub fn pressed(vm: &mut Vm, n: NodeId, s: Shot, typed: Option<(NodeId, usize)>) -> Res<bool> {
    let (at, count) = (s.at, s.detail);
    *doing(vm) = Doing::Nothing;
    let p = page(vm);
    if let Some(slider) = slider_at(p, n) {
        let before = forms::value_of(p, slider);
        *doing(vm) = Doing::Sliding { slider, before };
        slide(vm, slider, at)?;
        return Ok(true);
    }
    if let Some(pull) = pull::grab(vm, n, at) {
        *doing(vm) = Doing::Pulling(pull);
        return Ok(true);
    }
    let p = page(vm);
    if let Some((field, letter)) = typed.filter(|t| p.dom.node(t.0).connected) {
        return pressed_in_field(vm, field, letter, s);
    }
    if flat_ancestors(p, n).any(|a| is_worked(p, a)) {
        return Ok(false);
    }
    if crate::popover::in_top_layer(p, n) && !crate::geometry::is_over(vm, n, at) {
        // It is the shade around it that is under the mouse.
        return Ok(true);
    }
    // Listeners may have moved what was pressed away from under the mouse, and
    // what is there now is taken hold of.
    let there = ui::look_at(vm, Some(n), s.place).map_or(n, |t| t.0);
    let p = page(vm);
    if let Some(thing) = thing_at(p, there) {
        let what = Held::Thing(thing);
        *doing(vm) = Doing::Holding {
            what,
            from: s.place,
        };
        // Nothing else happens until it is known what this will be.
        return Ok(editing_host(page(vm), n).is_none());
    }
    if is_control(p, n) {
        return Ok(false);
    }
    if crate::selection::is_kept_out(vm, n) {
        return Ok(true);
    }
    let Some(letter) = crate::caret_at::letter(vm, at) else {
        return Ok(false);
    };
    if count <= 1 && !shift(vm) && is_marked(vm, letter, at) {
        *doing(vm) = Doing::Holding {
            what: Held::Marked(letter),
            from: s.place,
        };
        return Ok(true);
    }
    let host = editing_host(page(vm), n);
    let letter = match host.is_some() && page(vm).dom.is_element(letter.0) && letter.1 == 0 {
        // Nothing is written there yet, and what will be belongs to the
        // element that is waiting for it.
        true => editing::start_of(&page(vm).dom, letter.0),
        false => letter,
    };
    // Where there is no text at all, there is nothing to mark.
    let is_text = page(vm).dom.is_text(letter.0);
    if editing_host(page(vm), letter.0) != host || (host.is_none() && !is_text) {
        return Ok(false);
    }
    if !fire(vm, Target::Node(letter.0), "selectstart", STARTS)? {
        return Ok(true);
    }
    if !page(vm).dom.node(letter.0).connected {
        return Ok(false);
    }
    let by = by_count(count);
    let first = around(page(vm), letter, by);
    let goes_on = shift(vm) && by == Unit::Char;
    let anchor = crate::selection::sides(vm).filter(|_| goes_on);
    let (first, tip) = match anchor {
        Some((a, _)) => ((a, a), first.1),
        None => (first, first.1),
    };
    crate::selection::mark(vm, first.0, tip);
    *doing(vm) = Doing::Marking {
        from: s.place,
        first,
        by,
        drawn: false,
    };
    Ok(true)
}
fn shift(vm: &mut Vm) -> bool {
    page(vm).part::<ui::Ui>().mods.shift
}
/// What is marked at once by so many presses in a row.
fn by_count(count: i32) -> Unit {
    match count {
        ..=1 => Unit::Char,
        2 => Unit::Word,
        _ => Unit::Line,
    }
}
/// Whether a place in view is on text that is marked, which can be carried off.
fn is_marked(vm: &mut Vm, letter: Point, at: At) -> bool {
    let Some((a, b)) = crate::selection::ordered(vm).filter(|(a, b)| a != b) else {
        return false;
    };
    let dom = &page(vm).dom;
    if dom.root(a.0) != dom.root(letter.0) || !dom.is_text(letter.0) {
        return false;
    }
    if dom.order_points(letter, a).is_lt() || dom.order_points(letter, b).is_gt() {
        return false;
    }
    // Beside the text it is only near.
    let is_in = |from: f64, long: f64, x: f64| (from..=from + long).contains(&x);
    let all = crate::geometry::marked(vm);
    all.iter()
        .any(|r| is_in(r.x, r.width, at.0) && is_in(r.y, r.height, at.1))
}
/// The same for a field, before one of its letters.
fn pressed_in_field(vm: &mut Vm, n: NodeId, letter: usize, s: Shot) -> Res<bool> {
    let by = by_count(s.detail);
    let (_, a, b) = crate::field::content(page(vm), n);
    let (a, b) = (a as usize, b as usize);
    let is_plain = by == Unit::Char && !shift(vm);
    if is_plain && a < b && (a..=b).contains(&letter) {
        // It is not known yet whether what is marked is let go of or carried.
        *doing(vm) = Doing::Holding {
            what: Held::Typed(n, letter),
            from: s.place,
        };
        return Ok(true);
    }
    if !fire(vm, Target::Node(n), "selectstart", STARTS)? || !page(vm).dom.node(n).connected {
        return Ok(true);
    }
    let first = crate::field::around(page(vm), n, letter, by);
    let first = match by == Unit::Char && shift(vm) {
        // More is marked, from the end that is further away.
        true if letter < a => (b, b),
        true => (a, a),
        false => first,
    };
    let tip = if by == Unit::Char { letter } else { first.1 };
    crate::field::mark(vm, n, first.0, tip);
    *doing(vm) = Doing::Writing {
        field: n,
        from: s.place,
        first,
        by,
        drawn: false,
    };
    Ok(true)
}
const STARTS: crate::event::How = crate::event::How {
    bubbles: true,
    cancelable: true,
    composed: false,
};
/// What does something with the mouse that is drawn over it, and so is not
/// carried off by it.
fn is_worked(p: &Page, n: NodeId) -> bool {
    use Type::{Button, Image, Reset, Submit};
    match p.dom.local(n).map(|t| &**t) {
        Some("select" | "textarea") => true,
        Some("input") => !matches!(
            forms::input_type(&p.dom, n),
            Button | Image | Reset | Submit
        ),
        _ => false,
    }
}
/// Those have text of their own, or do something when they are pressed.
fn is_control(p: &Page, n: NodeId) -> bool {
    let all = ["button", "input", "meter", "progress", "select", "textarea"];
    flat_ancestors(p, n).any(|a| all.iter().any(|&t| p.dom.is_html(a, &t.into())))
}
/// The stretch of text around a letter that is marked at once.
fn around(p: &Page, (n, i): Point, by: Unit) -> (Point, Point) {
    match by {
        Unit::Char => ((n, i), (n, i)),
        Unit::Word => match p.dom.char_data(n) {
            Some(t) => {
                let (a, b) = editing::word_at(t, i as usize);
                ((n, a as u32), (n, b as u32))
            }
            None => ((n, i), (n, i)),
        },
        Unit::Line => {
            let top = p.dom.document_element(p.dom.root(n)).unwrap_or(n);
            let block = editing::block_of(&p.dom, n, top);
            (
                editing::end_of(&p.dom, block, true),
                editing::end_of(&p.dom, block, false),
            )
        }
    }
}

/// The mouse is somewhere else now. True when the page is to hear nothing of it
/// as of a mouse, because it carries something.
pub fn moved(vm: &mut Vm, under: Option<NodeId>, s: Shot) -> Res<bool> {
    let far = |from: At| (s.place.0 - from.0).hypot(s.place.1 - from.1) > SHAKES;
    match std::mem::take(doing(vm)) {
        Doing::Nothing => Ok(false),
        Doing::Marking {
            from,
            first,
            by,
            drawn,
        } => {
            let drawn = drawn || far(from);
            *doing(vm) = Doing::Marking {
                from,
                first,
                by,
                drawn,
            };
            if drawn {
                let at = ui::place_in(vm, first.0 .0, s.place);
                draw(vm, first, by, at);
            }
            Ok(false)
        }
        Doing::Writing {
            field,
            from,
            first,
            by,
            drawn,
        } => {
            let drawn = drawn || far(from);
            *doing(vm) = Doing::Writing {
                field,
                from,
                first,
                by,
                drawn,
            };
            if drawn && page(vm).dom.node(field).connected {
                draw_in_field(vm, field, first, by, s.place);
            }
            Ok(false)
        }
        Doing::Sliding { slider, before } => {
            *doing(vm) = Doing::Sliding { slider, before };
            let at = ui::place_in(vm, slider, s.place);
            slide(vm, slider, at)?;
            Ok(false)
        }
        Doing::Pulling(mut pull) => {
            let at = ui::place_in(vm, pull.of, s.place);
            pull.to(vm, at)?;
            *doing(vm) = Doing::Pulling(pull);
            Ok(false)
        }
        Doing::Holding { what, from } if far(from) => {
            let begun = begin(vm, what, Shot { place: from, ..s })?;
            if begun {
                // The page may look different since.
                let there = ui::look_at(vm, under, s.place);
                carry(vm, there.map(|t| t.0).or(under), s)?;
            }
            Ok(begun)
        }
        Doing::Holding { what, from } => {
            *doing(vm) = Doing::Holding { what, from };
            Ok(false)
        }
        Doing::Carrying(l) => {
            *doing(vm) = Doing::Carrying(l);
            carry(vm, under, s)?;
            Ok(true)
        }
    }
}
/// Marks from what was pressed to a place in view.
fn draw(vm: &mut Vm, first: (Point, Point), by: Unit, at: At) {
    let Some(letter) = crate::caret_at::letter(vm, at) else {
        return;
    };
    let p = page(vm);
    if p.dom.root(letter.0) != p.dom.root(first.0 .0) || !p.dom.node(letter.0).connected {
        return;
    }
    let mut tip = around(p, letter, by);
    let host = editing_host(p, first.0 .0);
    if host != editing_host(p, letter.0) {
        // What is written in is marked by itself.
        let Some(host) = host else { return };
        let before = p.dom.order_points(tip.0, first.0).is_lt();
        let end = editing::end_of(&p.dom, host, before);
        tip = (end, end);
    } else if crate::selection::is_kept_out(vm, letter.0) {
        return;
    }
    let dom = &page(vm).dom;
    let (anchor, tip) = if dom.order_points(tip.0, first.0).is_lt() {
        (first.1, tip.0)
    } else {
        (first.0, tip.1)
    };
    crate::selection::mark(vm, anchor, tip);
}
/// The same in a field, whose text is never marked together with other text.
fn draw_in_field(vm: &mut Vm, n: NodeId, first: (usize, usize), by: Unit, place: At) {
    let at = ui::place_in(vm, n, place);
    let Some(letter) = crate::boxes::typed::letter(vm, n, at) else {
        return;
    };
    let tip = crate::field::around(page(vm), n, letter, by);
    let (root, tip) = match tip.0 < first.0 {
        true => (first.1, tip.0),
        false => (first.0, tip.1),
    };
    crate::field::mark(vm, n, root, tip);
}

/// The button is up again. True when that ended something other than a press,
/// of which no click comes.
pub fn let_go(vm: &mut Vm, under: Option<NodeId>, s: Shot) -> Res<bool> {
    match std::mem::take(doing(vm)) {
        Doing::Sliding { slider, before } => {
            has_slid(vm, slider, &before)?;
            Ok(false)
        }
        Doing::Pulling(pull) => Ok(pull.has_moved),
        Doing::Carrying(l) => {
            let over = l.over;
            *doing(vm) = Doing::Carrying(l);
            let there = ui::look_at(vm, under, s.place);
            let under = there.map(|t| t.0).or(under);
            if under != over {
                carry(vm, under, s)?;
            }
            drop(vm, s)?;
            Ok(true)
        }
        // It was a press after all, and the caret goes there.
        Doing::Holding { what, .. } if page(vm).dom.node(what.node()).connected => {
            match what {
                Held::Thing(_) => {}
                Held::Typed(n, letter) => crate::field::mark(vm, n, letter, letter),
                Held::Marked(at) => in_realm_of(vm, at.0, |vm| {
                    let at = (at.0, at.1.min(page(vm).dom.length(at.0)));
                    crate::selection::mark(vm, at, at);
                }),
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}
/// The system took the mouse away.
pub fn canceled(vm: &mut Vm, s: Shot) -> Res<()> {
    if let Doing::Carrying(l) = doing(vm) {
        l.effect = "none";
        return drop(vm, s);
    }
    *doing(vm) = Doing::Nothing;
    Ok(())
}

// ---- Sliders ----

fn slider_at(p: &Page, n: NodeId) -> Option<NodeId> {
    let is_slider = p.dom.is_html(n, &local_name!("input"))
        && forms::input_type(&p.dom, n) == Type::Range
        && !forms::is_disabled(&p.dom, n);
    is_slider.then_some(n)
}
/// The slider that `n` is, and whether it goes up and down.
pub fn slider_under(vm: &mut Vm, n: NodeId) -> Option<(NodeId, bool)> {
    let slider = slider_at(page(vm), n)?;
    Some((slider, is_upright(vm, slider)))
}
fn is_upright(vm: &mut Vm, slider: NodeId) -> bool {
    &*crate::css::value(vm, slider, "writing-mode") != "horizontal-tb"
}
/// A finger has got hold of a slider, or moves on with it.
pub fn slide_to(vm: &mut Vm, slider: NodeId, place: At) -> Res<()> {
    let p = page(vm);
    if !p.dom.node(slider).connected {
        return Ok(());
    }
    if !matches!(&p.part::<Mouse>().doing, Doing::Sliding { slider: s, .. } if *s == slider) {
        let before = forms::value_of(p, slider);
        *doing(vm) = Doing::Sliding { slider, before };
    }
    let at = ui::place_in(vm, slider, place);
    in_realm_of(vm, slider, |vm| slide(vm, slider, at))
}
/// The finger has let go of its slider.
pub fn slider_left(vm: &mut Vm) -> Res<()> {
    match std::mem::take(doing(vm)) {
        Doing::Sliding { slider, before } => {
            in_realm_of(vm, slider, |vm| has_slid(vm, slider, &before))
        }
        other => {
            *doing(vm) = other;
            Ok(())
        }
    }
}
fn has_slid(vm: &mut Vm, slider: NodeId, before: &Text) -> Res<()> {
    let p = page(vm);
    if p.dom.node(slider).connected && forms::value_of(p, slider) != *before {
        fire(vm, Target::Node(slider), "change", crate::event::BUBBLES)?;
    }
    Ok(())
}
/// The value of a slider follows the mouse.
fn slide(vm: &mut Vm, n: NodeId, at: At) -> Res<()> {
    let Some(r) = crate::geometry::ask(vm, |b, p| b.border(p, n)).flatten() else {
        return Ok(());
    };
    let upright = is_upright(vm, n);
    let leftward = &*crate::css::value(vm, n, "direction") == "rtl";
    // The middle of the knob does not reach the ends.
    let knob = (r.width.min(r.height) / 2.0).min(8.0);
    let part = if upright {
        (at.1 - r.y - knob) / (r.height - 2.0 * knob).max(1.0)
    } else {
        (at.0 - r.x - knob) / (r.width - 2.0 * knob).max(1.0)
    };
    let part = part.clamp(0.0, 1.0);
    let part = if leftward { 1.0 - part } else { part };
    let p = page(vm);
    let l = forms::Limits::of(&p.dom, n, Type::Range);
    let (min, max) = (l.min.unwrap_or(0.0), l.max.unwrap_or(100.0));
    let old = forms::value_of(p, n);
    let new = min + part * (max - min).max(0.0);
    forms::set_value(p, n, &Text::from(&*crate::number::to_text(new)));
    if forms::value_of(page(vm), n) == old {
        return Ok(());
    }
    let how = crate::event::How {
        bubbles: true,
        cancelable: false,
        composed: true,
    };
    fire(vm, Target::Node(n), "input", how).map(|_| ())
}

// ---- Carrying ----

/// What would be carried from `n`: something that the page says can be, or a
/// picture or link.
fn thing_at(p: &Page, n: NodeId) -> Option<NodeId> {
    // What is written in is marked and not carried off, whatever is around it.
    let host = editing_host(p, n);
    let within = flat_ancestors(p, n).take_while(|&a| Some(a) != host);
    within.into_iter().find(|&a| {
        let own = p.dom.attr(a, &local_name!("draggable"));
        if !p.dom.is_element(a) {
            return false;
        }
        if own.is_some_and(|v| v.eq_ignore_case("true")) {
            return true;
        }
        let bars = own.is_some_and(|v| v.eq_ignore_case("false")) || host.is_some();
        !bars
            && (p.dom.is_html(a, &local_name!("img")) && p.dom.has_attr(a, &local_name!("src"))
                || p.dom.is_html(a, &local_name!("a")) && p.dom.has_attr(a, &local_name!("href")))
    })
}
/// Whether a thing may become part of what takes it, by what both sides say.
fn allows(allowed: &str, effect: &str) -> bool {
    match allowed {
        "uninitialized" | "all" => effect != "none",
        "copyLink" => matches!(effect, "copy" | "link"),
        "copyMove" => matches!(effect, "copy" | "move"),
        "linkMove" => matches!(effect, "link" | "move"),
        one => one == effect && effect != "none",
    }
}
/// What the script that is asked finds as the effect at first.
fn usual(allowed: &str) -> &'static str {
    match allowed {
        "none" => "none",
        "link" | "linkMove" => "link",
        "move" => "move",
        _ => "copy",
    }
}
/// Sends one event of a thing that is carried. `hands` says what a script may
/// do with the data. Gives whether nobody canceled it, and the effect they
/// wished for.
fn tell(
    vm: &mut Vm,
    kind: &str,
    n: NodeId,
    (hands, effect): (Hands, &'static str),
    s: Shot,
) -> Res<(bool, &'static str)> {
    let Doing::Carrying(l) = doing(vm) else {
        return Ok((true, "none"));
    };
    let data = l.data;
    // The page that it was taken from may have been left meanwhile.
    let p = page(vm);
    if !crate::legacy::is_seen(p, p.dom.node(n).doc) {
        return Ok((true, "none"));
    }
    // Each document counts from its own corner.
    let at = ui::place_in(vm, n, s.place);
    let s = Shot { at, ..s };
    in_realm_of(vm, n, |vm| {
        let given = transfer::lend(vm, data, hands, effect);
        let went = ui::send_drag(vm, kind, n, s, given.into());
        let effect = transfer::take_back(vm, given, data, hands);
        Ok((went?, effect))
    })
}
/// The data of what is held, and where that comes from if it is text.
fn load(vm: &mut Vm, what: Held) -> Option<(Obj, Option<Source>)> {
    match what {
        Held::Thing(thing) => {
            let address = [local_name!("href"), local_name!("src")]
                .iter()
                .find_map(|a| {
                    let p = page(vm);
                    let is_own = p.dom.is_html(thing, &local_name!("a"))
                        || p.dom.is_html(thing, &local_name!("img"));
                    let v = p.dom.attr(thing, a).filter(|_| is_own)?.clone();
                    crate::html::address(vm, thing, &v)
                });
            Some((transfer::load(vm, address.as_deref()), None))
        }
        Held::Typed(n, _) => {
            let t = crate::field::marked(page(vm), n);
            if t.is_empty() {
                return None;
            }
            let (_, a, b) = crate::field::content(page(vm), n);
            let from = Source::Typed(n, a as usize, b as usize);
            Some((transfer::with_text(vm, &t, None), Some(from)))
        }
        Held::Marked(_) => {
            let (a, b) = crate::selection::ordered(vm)?;
            let t = crate::selection::selected_text(vm);
            if t.is_empty() {
                return None;
            }
            let html = crate::commands::marked_html(vm);
            let range = crate::range::new_range(vm, a, b);
            vm.root(range.into());
            let data = transfer::with_text(vm, &t, html.as_ref());
            Some((data, Some(Source::Marked(range))))
        }
    }
}
/// Whether text goes from where it was to where it falls, as it does out of
/// what can be written in unless a key asks for a copy.
fn is_moved(vm: &mut Vm, source: Option<Source>) -> bool {
    let mods = page(vm).part::<ui::Ui>().mods;
    if mods.ctrl || mods.alt {
        return false;
    }
    match source {
        None => false,
        Some(Source::Typed(n, ..)) => {
            let dom = &page(vm).dom;
            !crate::validity::is_read_only(dom, n) && !forms::is_disabled(dom, n)
        }
        Some(Source::Marked(range)) => host_of(vm, range).is_some(),
    }
}
/// What is written in and has all of a range in it.
fn host_of(vm: &mut Vm, range: Obj) -> Option<NodeId> {
    let (a, b) = crate::range::ends_of(vm, range.into())?.get();
    let p = page(vm);
    let host = editing_host(p, a.0)?;
    (editing_host(p, b.0) == Some(host) && a != b).then_some(host)
}
fn begin(vm: &mut Vm, what: Held, s: Shot) -> Res<bool> {
    let thing = what.node();
    if !page(vm).dom.node(thing).connected {
        return Ok(false);
    }
    let Some((data, source)) = load(vm, what) else {
        return Ok(false);
    };
    *doing(vm) = Doing::Carrying(Load {
        thing,
        data,
        source,
        over: None,
        effect: "none",
    });
    let (goes, _) = tell(vm, "dragstart", thing, (Hands::Free, "none"), s)?;
    if !goes {
        *doing(vm) = Doing::Nothing;
        return Ok(false);
    }
    ui::hand_over(vm, s)?;
    Ok(true)
}
/// The thing that is carried is over `under` now.
fn carry(vm: &mut Vm, under: Option<NodeId>, s: Shot) -> Res<()> {
    let Doing::Carrying(l) = doing(vm) else {
        return Ok(());
    };
    let (thing, was, data, source) = (l.thing, l.over, l.data, l.source);
    let (goes, _) = tell(vm, "drag", thing, (Hands::Closed, "none"), s)?;
    if !goes {
        if let Doing::Carrying(l) = doing(vm) {
            l.effect = "none";
        }
        return drop(vm, s);
    }
    let allowed = transfer::allowed(vm, data);
    let moves = is_moved(vm, source);
    let first = match allowed {
        "uninitialized" if moves => "move",
        allowed => usual(allowed),
    };
    let connected = |vm: &mut Vm, n: Option<NodeId>| n.filter(|&n| page(vm).dom.node(n).connected);
    let under = connected(vm, under);
    let mut over = was;
    if under != was {
        if let Some(n) = under {
            // Whether it is canceled makes no difference: nearly every browser
            // asks `dragover` alone.
            let s = Shot { related: was, ..s };
            tell(vm, "dragenter", n, (Hands::Closed, first), s)?;
        }
        over = under;
        if let Doing::Carrying(l) = doing(vm) {
            l.over = over;
        }
        if let Some(n) = connected(vm, was) {
            let s = Shot {
                related: under,
                ..s
            };
            tell(vm, "dragleave", n, (Hands::Closed, "none"), s)?;
        }
    }
    let mut effect = "none";
    if let Some(n) = connected(vm, over) {
        let (goes, wish) = tell(vm, "dragover", n, (Hands::Closed, first), s)?;
        if !goes {
            effect = if allows(allowed, wish) { wish } else { "none" };
        } else if takes_text(page(vm), n) && transfer::text_in(vm, data, "text/plain").is_some() {
            let wishes = if moves {
                ["move", "copy"]
            } else {
                ["copy", "move"]
            };
            let fits = wishes.into_iter().find(|w| allows(allowed, w));
            effect = fits.unwrap_or("none");
        }
    }
    if let Doing::Carrying(l) = doing(vm) {
        l.effect = effect;
    }
    Ok(())
}
/// Whether text can be let fall into it.
fn takes_text(p: &Page, n: NodeId) -> bool {
    ui::takes_text(p, n) && !forms::is_disabled(&p.dom, n)
}
/// What is carried falls where it is.
fn drop(vm: &mut Vm, s: Shot) -> Res<()> {
    let Doing::Carrying(l) = doing(vm) else {
        return Ok(());
    };
    let (thing, over, data, mut effect) = (l.thing, l.over, l.data, l.effect);
    let source = l.source;
    let over = over.filter(|&n| page(vm).dom.node(n).connected);
    match over {
        Some(n) if effect == "none" => {
            tell(vm, "dragleave", n, (Hands::Closed, "none"), s)?;
        }
        Some(n) => {
            let (goes, wish) = tell(vm, "drop", n, (Hands::Reading, effect), s)?;
            if !goes {
                effect = wish;
            } else if takes_text(page(vm), n) {
                // Elsewhere nothing happens by itself, and what was agreed on
                // while it was carried stands.
                match transfer::text_in(vm, data, "text/plain") {
                    Some(t) => {
                        let at = ui::place_in(vm, n, s.place);
                        let source = source.filter(|_| effect == "move");
                        let_fall(vm, n, at, &t, source)?;
                    }
                    None => effect = "none",
                }
            }
        }
        None => effect = "none",
    }
    let s = Shot { buttons: 0, ..s };
    tell(vm, "dragend", thing, (Hands::Closed, effect), s)?;
    *doing(vm) = Doing::Nothing;
    Ok(())
}
/// Text that falls into something to write in is written there. It is taken
/// away from its `source` if it has moved.
fn let_fall(vm: &mut Vm, n: NodeId, at: At, t: &Text, source: Option<Source>) -> Res<()> {
    let p = page(vm);
    let field = flat_ancestors(p, n).find(|&a| crate::field::is_field(p, a));
    if let Some(field) = field {
        return fall_into_field(vm, field, at, t, source);
    }
    in_realm_of(vm, n, |vm| {
        let to = crate::caret_at::letter(vm, at);
        // The place is kept in a range, as taking text away may move it.
        let held = to.map(|to| {
            let range = crate::range::new_range(vm, to, to);
            vm.root(range.into());
            range
        });
        if let (Some(Source::Marked(from)), Some(to)) = (source, to) {
            let ends = crate::range::ends_of(vm, from.into()).map(|r| r.get());
            let dom = &page(vm).dom;
            let is_same = ends.is_some_and(|(a, b)| {
                dom.root(a.0) == dom.root(to.0)
                    && dom.order_points(a, to).is_le()
                    && dom.order_points(to, b).is_le()
            });
            if is_same {
                return Ok(());
            }
        }
        take_from(vm, source)?;
        if !page(vm).dom.node(n).connected {
            return Ok(());
        }
        crate::focus::focus(vm, n, false)?;
        let to = held.and_then(|r| crate::range::ends_of(vm, r.into()));
        if let Some((to, _)) = to.map(|r| r.get()) {
            crate::selection::mark(vm, to, to);
        }
        crate::typing::edit(vm, &editing::Edit::Fallen(t.clone()), false).map(|_| ())
    })
}
fn fall_into_field(vm: &mut Vm, n: NodeId, at: At, t: &Text, source: Option<Source>) -> Res<()> {
    in_realm_of(vm, n, |vm| {
        let mut to = crate::boxes::typed::letter(vm, n, at);
        let own = match source {
            Some(Source::Typed(f, a, b)) if f == n => Some((a, b)),
            _ => None,
        };
        if let (Some((a, b)), Some(to)) = (own, to) {
            if (a..=b).contains(&to) {
                return Ok(());
            }
        }
        let is_gone = take_from(vm, source)?;
        if let (Some((a, b)), Some(to), true) = (own, &mut to, is_gone) {
            if *to > b {
                *to -= b - a;
            }
        }
        if !page(vm).dom.node(n).connected {
            return Ok(());
        }
        crate::focus::focus(vm, n, false)?;
        if let Some(to) = to {
            let most = crate::field::content(page(vm), n).0.len();
            crate::field::mark(vm, n, to.min(most), to.min(most));
        }
        crate::field::edit(vm, n, &editing::Edit::Fallen(t.clone()), false).map(|_| ())
    })
}
/// Takes text away from where it was carried from. False when it stays there.
fn take_from(vm: &mut Vm, source: Option<Source>) -> Res<bool> {
    let gone = editing::Edit::Taken;
    match source {
        None => Ok(false),
        Some(Source::Typed(n, a, b)) => {
            let long = crate::field::content(page(vm), n).0.len();
            if !page(vm).dom.node(n).connected || b > long {
                return Ok(false);
            }
            in_realm_of(vm, n, |vm| {
                crate::field::mark(vm, n, a, b);
                crate::field::edit(vm, n, &gone, false)
            })
        }
        Some(Source::Marked(range)) => {
            if host_of(vm, range).is_none() {
                return Ok(false);
            }
            let Some(ends) = crate::range::ends_of(vm, range.into()) else {
                return Ok(false);
            };
            let (a, b) = ends.get();
            if !page(vm).dom.node(a.0).connected {
                return Ok(false);
            }
            in_realm_of(vm, a.0, |vm| {
                crate::selection::mark(vm, a, b);
                editing::edit(vm, &gone, false)
            })
        }
    }
}
