//! From `calc-size()` to what the layout goes by: the size that it looks for,
//! and a sum for what comes of that.

use super::look::{word, FAR};
use super::Boxes;
use crate::css::compute;
use crate::css::sized::{come_to, Basis, Resized, OPENS};
use crate::css::value::{Calc, Env};
use crate::layout::ElementBox;
use crate::page::{page, Page};
use kobo_dom::NodeId;
use kobo_flow::style::Which;
use kobo_flow::{Flow, Len, Look, Style};
use kobo_js::Vm;
use std::rc::Rc;

fn near(x: f64) -> f32 {
    x.clamp(-FAR, FAR) as f32
}
fn has_share(c: &Calc) -> bool {
    c.has(&|c| matches!(c, Calc::Num(_, "%")))
}
/// A value whose lengths are in pixels. `None` if it is none of these.
pub fn read(flow: &mut Flow, t: &str) -> Option<(Len, Option<u32>)> {
    let (basis, sums) = Resized::of(t)?.steps();
    let has_shares = sums.iter().any(has_share);
    let run = move |size: f64, whole: f64| sums.iter().fold(size, |s, c| come_to(c, s, whole));
    let from = match basis {
        Basis::Word(w) => {
            let run = move |size: f32, whole: f32| near(run(size.into(), whole.into()));
            let by = flow.resizing(Rc::new(run));
            return Some((word(&w).unwrap_or(Len::Auto), Some(by)));
        }
        Basis::Sum(c) => c,
        _ => Calc::Num(0.0, "px"),
    };
    let is_share = has_share(&from);
    if !is_share && !has_shares {
        return Some((Len::Px(near(run(come_to(&from, 0.0, 0.0), 0.0))), None));
    }
    // What a share is of may be known or not. If not, the size that it stands
    // for is found by the contents, but one without a share is what it is.
    let run = Rc::new(run);
    let (all, known) = (run.clone(), from.clone());
    let l = flow.math(Rc::new(move |whole| {
        let whole = f64::from(whole);
        near(all(come_to(&known, 0.0, whole), whole))
    }));
    let by = flow.resizing(Rc::new(move |size, whole| {
        let size = match is_share {
            true => size.into(),
            false => come_to(&from, 0.0, 0.0),
        };
        near(run(size, whole.into()))
    }));
    Some((l, Some(by)))
}
/// What a value comes to in pixels without knowing more than what percentages
/// are of.
pub fn alone(t: &str, whole: f64) -> Option<f32> {
    let (basis, sums) = Resized::of(t)?.steps();
    let from = match basis {
        Basis::Word(_) => return None,
        Basis::Sum(c) => come_to(&c, 0.0, whole),
        _ => 0.0,
    };
    Some(near(sums.iter().fold(from, |s, c| come_to(c, s, whole))))
}
/// Looks at the box of an element as it would be if its style said another
/// size across or down. The page is laid out for how it is in the end, and what
/// a word comes to on the way there is nothing that it has seen.
pub fn as_if(vm: &mut Vm, n: NodeId, axis: usize, t: &str) -> Option<ElementBox> {
    let env = crate::css::cascade::base(vm, (n, 0)).env;
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    let mut b = std::mem::take(p.part::<Boxes>());
    let found = look_at(&mut b, p, (doc, n), axis, (t, env));
    *p.part::<Boxes>() = b;
    found
}
fn look_at(
    b: &mut Boxes,
    p: &Page,
    (doc, n): (NodeId, NodeId),
    axis: usize,
    (t, env): (&str, Env),
) -> Option<ElementBox> {
    if b.placed.contains_key(&(n, 0)) {
        // One that goes by another box has been put there by hand.
        return None;
    }
    let id = b.rec(n)?.id?;
    let flow = &mut b.docs.get_mut(&doc)?.flow;
    let sums = flow.sums();
    let (l, by) = match word(t) {
        Some(l) => (l, None),
        None if t.starts_with(OPENS) => read(flow, t)?,
        None => {
            compute::share(t, &env, 100.0)?;
            let t = t.to_string();
            let sum = move |whole: f32| near(compute::share(&t, &env, whole.into()).unwrap_or(0.0));
            (flow.math(Rc::new(sum)), None)
        }
    };
    let old = flow.look(id).clone();
    let mut style: Style = old.style.clone();
    style.size[axis] = l;
    style.resizes(Which::Own, axis, by);
    flow.set_look(id, Look::new(style));
    flow.lay_out();
    let found = b.element(p, n);
    let flow = &mut b.docs.get_mut(&doc)?.flow;
    flow.set_look(id, old);
    flow.lay_out();
    // A script may ask this many times a second.
    flow.forget_sums(sums);
    found
}
