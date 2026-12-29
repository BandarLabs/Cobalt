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
const SHAKES: f64 = 3.0;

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
    Sliding {
        slider: NodeId,
        before: Text,
    },
    /// Something was pressed that is carried away if the mouse moves.
    Holding {
        thing: NodeId,
        from: At,
    },
    Carrying(Load),
    /// A box is made larger or smaller by its corner.
    Pulling(pull::Pull),
}
struct Load {
    thing: NodeId,
    data: Obj,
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
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        match &self.doing {
            Doing::Nothing => Vec::new(),
            Doing::Marking { first, .. } => vec![first.0 .0, first.1 .0],
            Doing::Sliding { slider, .. } => vec![*slider],
            Doing::Holding { thing, .. } => vec![*thing],
            Doing::Pulling(p) => vec![p.of],
            Doing::Carrying(l) => l.over.into_iter().chain([l.thing]).collect(),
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

/// The first button went down on `n`, for the `count`th time in a row, and no
/// script had anything against it. True when the caret needs no other place.
pub fn pressed(vm: &mut Vm, n: NodeId, at: At, count: i32) -> Res<bool> {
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
    if flat_ancestors(p, n).any(|a| is_worked(p, a)) {
        return Ok(false);
    }
    if crate::popover::in_top_layer(p, n) && !crate::geometry::is_over(vm, n, at) {
        // It is the shade around it that is under the mouse.
        return Ok(true);
    }
    let p = page(vm);
    if let Some(thing) = thing_at(p, n) {
        *doing(vm) = Doing::Holding { thing, from: at };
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
    let by = match count {
        ..=1 => Unit::Char,
        2 => Unit::Word,
        _ => Unit::Line,
    };
    let first = around(page(vm), letter, by);
    let goes_on = page(vm).part::<ui::Ui>().mods.shift && by == Unit::Char;
    let anchor = crate::selection::sides(vm).filter(|_| goes_on);
    let (first, tip) = match anchor {
        Some((a, _)) => ((a, a), first.1),
        None => (first, first.1),
    };
    crate::selection::mark(vm, first.0, tip);
    *doing(vm) = Doing::Marking {
        from: at,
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
    let far = |from: At| (s.at.0 - from.0).hypot(s.at.1 - from.1) > SHAKES;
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
                draw(vm, first, by, s.at);
            }
            Ok(false)
        }
        Doing::Sliding { slider, before } => {
            *doing(vm) = Doing::Sliding { slider, before };
            slide(vm, slider, s.at)?;
            Ok(false)
        }
        Doing::Pulling(mut pull) => {
            pull.to(vm, s.at)?;
            *doing(vm) = Doing::Pulling(pull);
            Ok(false)
        }
        Doing::Holding { thing, from } if far(from) => {
            let begun = begin(vm, thing, Shot { at: from, ..s })?;
            if begun {
                // The page may look different since.
                let under = crate::geometry::hit(vm, under, s.at).or(under);
                carry(vm, under, s)?;
            }
            Ok(begun)
        }
        Doing::Holding { thing, from } => {
            *doing(vm) = Doing::Holding { thing, from };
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

/// The button is up again. True when that ended something other than a press,
/// of which no click comes.
pub fn let_go(vm: &mut Vm, under: Option<NodeId>, s: Shot) -> Res<bool> {
    match std::mem::take(doing(vm)) {
        Doing::Sliding { slider, before } => {
            let p = page(vm);
            if p.dom.node(slider).connected && forms::value_of(p, slider) != before {
                fire(vm, Target::Node(slider), "change", crate::event::BUBBLES)?;
            }
            Ok(false)
        }
        Doing::Pulling(pull) => Ok(pull.has_moved),
        Doing::Carrying(l) => {
            let over = l.over;
            *doing(vm) = Doing::Carrying(l);
            let under = crate::geometry::hit(vm, under, s.at).or(under);
            if under != over {
                carry(vm, under, s)?;
            }
            drop(vm, s)?;
            Ok(true)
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
/// The value of a slider follows the mouse.
fn slide(vm: &mut Vm, n: NodeId, at: At) -> Res<()> {
    let Some(r) = crate::geometry::ask(vm, |b, p| b.border(p, n)).flatten() else {
        return Ok(());
    };
    let upright = &*crate::css::value(vm, n, "writing-mode") != "horizontal-tb";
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
    in_realm_of(vm, n, |vm| {
        let given = transfer::lend(vm, data, hands, effect);
        let went = ui::send_drag(vm, kind, n, s, given.into());
        let effect = transfer::take_back(vm, given, data, hands);
        Ok((went?, effect))
    })
}
fn begin(vm: &mut Vm, thing: NodeId, s: Shot) -> Res<bool> {
    if !page(vm).dom.node(thing).connected {
        return Ok(false);
    }
    let address = [local_name!("href"), local_name!("src")]
        .iter()
        .find_map(|a| {
            let p = page(vm);
            let is_own = p.dom.is_html(thing, &local_name!("a"))
                || p.dom.is_html(thing, &local_name!("img"));
            let v = p.dom.attr(thing, a).filter(|_| is_own)?.clone();
            crate::html::address(vm, thing, &v)
        });
    let data = transfer::load(vm, address.as_deref());
    *doing(vm) = Doing::Carrying(Load {
        thing,
        data,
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
    let (thing, was, data) = (l.thing, l.over, l.data);
    let (goes, _) = tell(vm, "drag", thing, (Hands::Closed, "none"), s)?;
    if !goes {
        if let Doing::Carrying(l) = doing(vm) {
            l.effect = "none";
        }
        return drop(vm, s);
    }
    let allowed = transfer::allowed(vm, data);
    let first = usual(allowed);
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
            effect = if allows(allowed, "copy") {
                "copy"
            } else if allows(allowed, "move") {
                "move"
            } else {
                "none"
            };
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
    let over = over.filter(|&n| page(vm).dom.node(n).connected);
    match over {
        Some(n) if effect == "none" => {
            tell(vm, "dragleave", n, (Hands::Closed, "none"), s)?;
        }
        Some(n) => {
            let (goes, wish) = tell(vm, "drop", n, (Hands::Reading, effect), s)?;
            if !goes {
                effect = wish;
            } else if let Some(t) = transfer::text_in(vm, data, "text/plain") {
                if takes_text(page(vm), n) {
                    let_fall(vm, n, s.at, &t)?;
                } else {
                    effect = "none";
                }
            } else {
                effect = "none";
            }
        }
        None => effect = "none",
    }
    let s = Shot { buttons: 0, ..s };
    tell(vm, "dragend", thing, (Hands::Closed, effect), s)?;
    *doing(vm) = Doing::Nothing;
    Ok(())
}
/// Text that falls into something to write in is written there.
fn let_fall(vm: &mut Vm, n: NodeId, at: At, t: &Text) -> Res<()> {
    in_realm_of(vm, n, |vm| {
        crate::focus::focus(vm, n, false)?;
        if !crate::field::is_field(page(vm), n) {
            if let Some(p) = crate::caret_at::letter(vm, at) {
                crate::selection::mark(vm, p, p);
            }
        }
        crate::typing::edit(vm, &editing::Edit::Fallen(t.clone()), false).map(|_| ())
    })
}
