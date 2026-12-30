//! What is in a box with `content-visibility: hidden` is not laid out. A script
//! may still ask where it is, and from then on it is laid out like the rest,
//! only that nobody sees it and that the box around it does not grow.
//!
//! With `auto` the same goes for a box that is far from what is in view, as
//! long as nothing in it has the focus, is marked or lies on top of the page.
//! That is only done where the page is seen through a window that scrolls, see
//! [`Options::glides`](crate::Options::glides): whoever turns whole pages wants
//! all of them.

use crate::event::{dispatch, trusted, Target, QUIET};
use crate::kinds::AUTO_STATE_EVENT;
use crate::page::{page, wrap, Page, Part};
use kobo_dom::NodeId;
use kobo_js::shape::{QuickMap, QuickSet};
use kobo_js::{Res, Value, Vm};
use std::any::Any;

/// The elements that leave out their contents, and whether a script has asked
/// for something in there.
#[derive(Default)]
struct Unseen(QuickMap<NodeId, bool>);
impl Part for Unseen {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|n, _| !gone(*n));
    }
}
/// What is known of an element that leaves out its contents while nobody is
/// near.
#[derive(Clone, Copy, Default)]
struct Auto {
    /// It was in view or close to it when the last frame was drawn.
    near: bool,
    /// Something in it has the focus, is marked or lies on top of the page.
    kept: bool,
    /// A frame has looked where it is.
    judged: bool,
    /// What the page has been told last.
    told: Option<bool>,
}
impl Auto {
    fn matters(self) -> bool {
        self.near || self.kept
    }
}
#[derive(Default)]
struct Autos(QuickMap<NodeId, Auto>);
impl Part for Autos {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|n, _| !gone(*n));
    }
}
fn autos(p: &Page) -> Option<&QuickMap<NodeId, Auto>> {
    let all = p.part_ref::<Autos>().map(|a| &a.0);
    all.filter(|a| !a.is_empty())
}
/// Whether frames have to look which boxes are near.
pub fn is_any(p: &Page) -> bool {
    autos(p).is_some()
}
/// Whether what is in an element that leaves it out while nobody is near is to
/// be there now.
pub(super) fn matters(p: &Page, n: NodeId) -> bool {
    autos(p).is_some_and(|a| a.get(&n).is_some_and(|a| a.matters()))
}
/// How far from the window a box still counts as near, in heights of that.
const NEAR: f64 = 0.5;
/// Whether an element is near what is in view of its document. One in a frame
/// is only near if the frame is.
fn is_near(p: &Page, n: NodeId) -> bool {
    let mut at = n;
    // No page has frames in one another as deep as this.
    for _ in 0..100 {
        let Some(b) = crate::layout::element(p, at) else {
            return false;
        };
        let doc = p.dom.node(at).doc;
        let [width, height] = super::view_of(p, doc).unwrap_or_else(|| {
            let view = crate::layout::viewport(p);
            [view.width, view.height]
        });
        let r = b.border;
        let reaches = |from: f64, size: f64, view: f64| {
            from < view + NEAR * view && from + size >= -NEAR * view
        };
        if !(reaches(r.x, r.width, width) && reaches(r.y, r.height, height)) {
            return false;
        }
        match crate::frame::around(p, doc) {
            Some(f) => at = f,
            None => return true,
        }
    }
    false
}
/// Whether an element is in one that need not be drawn while it is far from
/// what is in view, and that is. Where all of the page is laid out nothing is
/// left out for that, but pages ask this to put off work of their own.
pub fn is_far_off(vm: &mut Vm, n: NodeId) -> bool {
    crate::layout::refresh_for_script(vm);
    let p = page(vm);
    if p.options.glides {
        return is_any(p) && is_left_out(p, n);
    }
    let ups: Vec<NodeId> = crate::focus::flat_ancestors(p, n)
        .filter(|&a| a != n && p.dom.is_element(a))
        .collect();
    let mut kept = None;
    for a in ups {
        if crate::css::value(vm, a, "content-visibility") != "auto" || is_near(page(vm), a) {
            continue;
        }
        if !kept.get_or_insert_with(|| keepers(page(vm))).contains(&a) {
            return true;
        }
    }
    false
}
/// All that have something in them that has the focus or lies on top of the
/// page.
fn keepers(p: &Page) -> QuickSet<NodeId> {
    let mut kept: QuickSet<NodeId> = QuickSet::default();
    let mut tops = crate::popover::top_layer(p);
    tops.extend(crate::focus::now(p));
    for top in tops {
        for n in std::iter::once(top).chain(crate::focus::flat_ancestors(p, top)) {
            kept.insert(n);
        }
    }
    kept
}
/// How often one frame looks again, as boxes that come to be there move others.
const TURNS: usize = 3;
/// More than these are not gone through one by one to see what is marked.
const MARKED: usize = 5000;

fn all(p: &Page) -> Option<&QuickMap<NodeId, bool>> {
    let all = p.part_ref::<Unseen>().map(|u| &u.0);
    all.filter(|a| !a.is_empty())
}
/// An element has got its looks, by which it leaves out its contents or not,
/// and may do so only while nobody is near.
pub(super) fn note(p: &mut Page, n: NodeId, skips: bool, is_auto: bool) {
    if is_auto {
        if !autos(p).is_some_and(|a| a.contains_key(&n)) {
            p.part::<Autos>().0.insert(n, Auto::default());
            // The next frame looks where it is.
            p.tasks.draw();
        }
    } else if is_any(p) {
        p.part::<Autos>().0.remove(&n);
    }
    if skips {
        p.part::<Unseen>().0.entry(n).or_default();
    } else if all(p).is_some() {
        p.part::<Unseen>().0.remove(&n);
    }
}
/// Whether the contents that an element leaves out are laid out all the same.
pub(super) fn is_asked(p: &Page, n: NodeId) -> bool {
    all(p).is_some_and(|a| a.get(&n) == Some(&true))
}
/// Whether an element leaves out its contents, and nobody has asked for them.
pub(super) fn leaves_out(p: &Page, n: NodeId) -> bool {
    all(p).is_some_and(|a| a.get(&n) == Some(&false))
}
/// Whether an element is left out with others by one that it is in.
pub fn is_left_out(p: &Page, n: NodeId) -> bool {
    all(p).is_some_and(|a| crate::focus::flat_ancestors(p, n).any(|u| u != n && a.contains_key(&u)))
}
/// The same where it stays so wherever the page is scrolled to.
pub fn is_shut_away(p: &Page, n: NodeId) -> bool {
    let is_shut = |u: &NodeId| autos(p).is_none_or(|a| !a.contains_key(u));
    all(p).is_some_and(|a| {
        crate::focus::flat_ancestors(p, n).any(|u| u != n && a.contains_key(&u) && is_shut(&u))
    })
}
/// Whether an element leaves out what is in it.
pub fn is_shut(p: &Page, n: NodeId) -> bool {
    all(p).is_some_and(|a| a.contains_key(&n))
}
/// A script asks for the place of an element. True when it has none only since
/// it is left out, and will have one once the page is laid out again.
pub fn ask(vm: &mut Vm, n: NodeId) -> bool {
    crate::layout::refresh_for_script(vm);
    let p = page(vm);
    if all(p).is_none() || !is_left_out(p, n) {
        return false;
    }
    let ups: Vec<NodeId> = crate::focus::flat_ancestors(p, n)
        .filter(|&u| u != n && p.dom.is_element(u) && !is_asked(p, u))
        .collect();
    let new: Vec<NodeId> = ups
        .into_iter()
        .filter(
            |&u| match &*crate::css::value(vm, u, "content-visibility") {
                "hidden" => true,
                "auto" => page(vm).options.glides && !matters(page(vm), u),
                _ => false,
            },
        )
        .collect();
    let p = page(vm);
    p.part::<Unseen>().0.extend(new.iter().map(|&u| (u, true)));
    super::restyled(p, &new);
    !new.is_empty()
}

/// Finds out in which boxes something is that keeps their contents there: it
/// has the focus, is marked or lies on top of the page. This is done before the
/// page is laid out for anybody.
pub(super) fn settle(vm: &mut Vm) {
    if !is_any(page(vm)) {
        return;
    }
    let marked = crate::selection::ordered(vm).filter(|(from, to)| from != to);
    let p = page(vm);
    let kept = keepers(p);
    let mut all = std::mem::take(&mut p.part::<Autos>().0);
    let mut turned = Vec::new();
    let marked = marked.filter(|_| all.len() <= MARKED);
    for (&n, a) in &mut all {
        let was = a.matters();
        a.kept = kept.contains(&n) || marked.is_some_and(|m| crate::range::touches(&p.dom, m, n));
        if a.matters() != was {
            turned.push(n);
        }
    }
    p.part::<Autos>().0 = all;
    turned.sort_unstable();
    super::restyled(p, &turned);
}
/// Looks in a frame that is laid out which boxes are near what is in view, and
/// lays out what is in those that have come near.
pub fn look_near(vm: &mut Vm) {
    for _ in 0..TURNS {
        let p = page(vm);
        if !is_any(p) {
            return;
        }
        let mut all = std::mem::take(&mut p.part::<Autos>().0);
        let mut turned = Vec::new();
        all.retain(|&n, a| {
            if !p.dom.node(n).connected {
                // It starts anew when it comes back.
                return false;
            }
            if is_left_out(p, n) || crate::layout::element(p, n).is_none() {
                return true;
            }
            let was = a.matters();
            a.near = is_near(p, n);
            a.judged = true;
            if a.matters() != was {
                turned.push(n);
            }
            true
        });
        p.part::<Autos>().0 = all;
        if turned.is_empty() {
            return;
        }
        turned.sort_unstable();
        super::restyled(p, &turned);
        crate::layout::refresh(vm);
    }
}
/// Has the page told of the boxes that have begun or ceased to leave out what
/// is in them.
pub fn tell(vm: &mut Vm) {
    let p = page(vm);
    if !is_any(p) {
        return;
    }
    let mut news: Vec<(NodeId, bool)> = Vec::new();
    for (&n, a) in &mut p.part::<Autos>().0 {
        let skips = !a.matters();
        if a.judged && a.told != Some(skips) {
            a.told = Some(skips);
            news.push((n, skips));
        }
    }
    news.retain(|x| p.dom.node(x.0).connected);
    p.dom.sort(&mut news, |x| x.0);
    for (n, skips) in news {
        let target = wrap(vm, n);
        let job = vm.new_array(vec![target, Value::bool(skips)]);
        crate::task::queue(vm, told, job.into());
    }
}
fn told(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = crate::conv::node(vm, v[0])?;
    if !page(vm).dom.node(n).connected {
        return Ok(());
    }
    let kind = "contentvisibilityautostatechange";
    let e = trusted(vm, &AUTO_STATE_EVENT, kind, QUIET, &[("skipped", v[1])]);
    dispatch(vm, Target::Node(n), e).map(|_| ())
}

#[cfg(test)]
mod tests {
    use crate::glide_tests::{page_of, say};
    use std::time::Duration;

    const FAR: &str = "<style>body { margin: 0 } #gap { height: 9000px }
        #a, #b { content-visibility: auto; contain-intrinsic-size: 10px 70px }
        #a div, #b div { height: 20px }</style>
        <div id=a><div>1</div></div><div id=gap></div>
        <div id=b><div id=in tabindex=0>2</div></div>
        <script>const told = []; for (const x of [a, b]) x.addEventListener(
            'contentvisibilityautostatechange', e => told.push(x.id + e.skipped))</script>";

    #[test]
    fn what_is_far_from_the_window_is_left_out_until_somebody_comes_near() {
        let mut p = page_of(FAR, true);
        let ask = "[a.offsetHeight, b.offsetHeight, b.innerText].join()";
        assert_eq!(say(&mut p, ask), "20,70,");
        assert_eq!(say(&mut p, "told.sort().join()"), "afalse,btrue");
        say(&mut p, "scrollTo(0, 9000); told.length = 0");
        p.run(Duration::from_millis(60));
        assert_eq!(say(&mut p, ask), "20,20,2");
        assert_eq!(say(&mut p, "told.sort().join()"), "atrue,bfalse");
    }
    #[test]
    fn what_has_the_focus_or_is_marked_is_never_left_out() {
        let mut p = page_of(FAR, true);
        let script = "getSelection().selectAllChildren(b); const all = [b.offsetHeight];
            getSelection().empty(); all.push(b.offsetHeight);
            document.getElementById('in').focus({preventScroll: true});
            all.push(b.offsetHeight); all.join()";
        assert_eq!(say(&mut p, script), "20,70,20");
    }
    #[test]
    fn a_page_is_told_the_same_of_what_is_far_off_however_it_is_shown() {
        let script = "window.far = n => document.getElementById(n).checkVisibility(
                {contentVisibilityAuto: true});
            [far('in'), far('b'), a.firstElementChild.checkVisibility(
                {contentVisibilityAuto: true})].join()";
        for glides in [true, false] {
            let mut p = page_of(FAR, glides);
            assert_eq!(say(&mut p, script), "false,true,true", "{glides}");
            let focus = "document.getElementById('in').focus({preventScroll: true}); far('in')";
            assert_eq!(say(&mut p, focus), "true", "{glides}");
        }
    }
    #[test]
    fn whoever_turns_whole_pages_has_all_of_them() {
        let mut p = page_of(FAR, false);
        assert_eq!(say(&mut p, "b.offsetHeight + b.innerText"), "202");
    }
}
