//! What follows from a change to the tree.
//!
//! Native functions change the tree freely and call [`settle`] before they go
//! back to the script. Here the page's own answers are given: a new script is
//! run, a handler attribute is taken up, and so on.

use crate::page::{page, Page};
use crate::windows::realm_around;
use kobo_dom::{local_name, Change, NodeId};
use kobo_js::shape::QuickSet;
use kobo_js::{Res, Vm};

/// Called with every change, in order, once the tree is at rest.
pub type Watcher = fn(&mut Vm, &Change) -> Res<()>;

/// Everyone who follows changes. Each sees all of them.
static WATCHERS: &[Watcher] = &[
    own,
    crate::ui::changed,
    crate::boxes::changed,
    crate::css::motion::changed,
    crate::performance::changed,
    crate::speculation::changed,
];

fn own(vm: &mut Vm, change: &Change) -> Res<()> {
    match change {
        Change::Attribute {
            target,
            name,
            ns,
            old,
            new,
        } => {
            if ns.is_empty() && name.starts_with("on") {
                crate::handler::attribute_changed(vm, *target, name, new.as_ref());
            }
            if ns.is_empty() {
                crate::html::attribute_changed(vm, *target, name, old.as_ref(), new.as_ref())?;
            }
            // An address may be written the old way.
            if *ns == kobo_dom::ns!(xlink) && !page(vm).dom.has_attr(*target, name) {
                crate::image::attribute_changed(vm, *target, name, [old.as_ref(), new.as_ref()])?;
            }
            if ns.is_empty() || *ns == kobo_dom::ns!(xlink) {
                crate::script::attribute_changed(vm, *target, name, old.is_none(), new.is_some())?;
            }
            Ok(())
        }
        Change::Handlers(n) => {
            crate::handler::made(vm, *n);
            Ok(())
        }
        Change::Read(n) => crate::html::read(vm, *n),
        Change::Filled(n) if page(vm).dom.is_style(*n) => {
            let done = crate::css::sheets::style(vm, *n);
            crate::held::look(vm, *n);
            done
        }
        Change::Filled(script) => crate::script::prepare(vm, *script),
        Change::Disconnected(top, old) => {
            crate::value_range::taken_off(page(vm), *top);
            crate::selected::left(vm, *top, *old);
            crate::html::disconnected(vm, *top)
        }
        Change::Moved(top, old) => {
            crate::selected::moved(vm, *top, *old);
            crate::forms::taken(page(vm), *top);
            crate::css::sheets::moved(vm, *top);
            Ok(())
        }
        Change::Adopted(top, old) => {
            crate::css::sheets::left_behind(vm);
            crate::custom::adopted(page(vm), *top);
            crate::image::adopted(vm, *top, *old)
        }
        Change::Children {
            target,
            added,
            removed,
            next,
            ..
        } => {
            crate::forms::placed_apart(page(vm), *target, added);
            crate::media::children_changed(vm, *target, added, removed);
            crate::forms::children_changed(page(vm), *target, added, removed);
            crate::image::children_changed(vm, *target, added, removed, *next)
        }
        _ => Ok(()),
    }
}
/// A node came into the document with all below it. The parser tells of each
/// node by itself when most of them are below another one already, so those
/// that had their turn are kept in `met` and passed over.
///
/// Scripts and frames are only noted in `late`. They have their turn once all
/// the others are settled in, so that a script finds the page with everything
/// that came along with it, the sheets behind it too.
fn connected(
    vm: &mut Vm,
    top: NodeId,
    met: &mut QuickSet<NodeId>,
    late: &mut Vec<NodeId>,
) -> Res<()> {
    if met.contains(&top) {
        return Ok(());
    }
    let all = with_shadows(page(vm), top);
    if all.len() > 1 {
        met.extend(&all);
    }
    let mut done = Ok(());
    for &n in &all {
        let p = page(vm);
        // What a `meta` says holds from its place on, so it waits for the
        // scripts in front of it that have come along.
        let is_meta = |n: NodeId| p.dom.is_html(n, &local_name!("meta"));
        let behind = |&m: &NodeId| crate::script::is_script(p, m) || is_meta(m);
        let waits = crate::script::is_script(p, n)
            || crate::frame::is_frame(&p.dom, n)
            || (is_meta(n) && late.last().is_some_and(behind));
        if waits {
            // An earlier one may take it away and forget it.
            p.held.push(n);
            late.push(n);
        } else if p.dom.node(n).connected {
            if crate::selected::waits(&p.dom, n) {
                p.held.push(n);
                late.push(n);
            }
            done = done.and(crate::html::connected(vm, n));
        }
    }
    done.and(crate::ui::joined(vm, all))
}
/// A node with all below it, in shadow trees as well.
fn with_shadows(p: &Page, top: NodeId) -> Vec<NodeId> {
    if p.dom.shadows {
        p.dom.composed_subtree(top).collect()
    } else {
        subtree(p, top)
    }
}
/// A node with all below it.
pub fn subtree(p: &Page, top: NodeId) -> Vec<NodeId> {
    let mut all = vec![top];
    if p.dom.first(top).is_some() {
        all.extend(p.dom.descendants(top));
    }
    all
}

/// The node that a change has happened to.
fn about(c: &Change) -> NodeId {
    match c {
        Change::Connected(n)
        | Change::Disconnected(n, _)
        | Change::Adopted(n, _)
        | Change::Moved(n, _)
        | Change::Filled(n)
        | Change::Made(n)
        | Change::Text(n)
        | Change::Read(n)
        | Change::Handlers(n)
        | Change::Attribute { target: n, .. }
        | Change::Data { target: n, .. }
        | Change::Children { target: n, .. } => *n,
    }
}

/// Deals with what has changed. Scripts may run in here, and change more. When
/// one of them is ended, the rest of the page's own work is done all the same:
/// others count on knowing of every change.
pub fn settle(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    if !p.dom.owned.is_empty() {
        let pairs = std::mem::take(&mut p.dom.owned);
        crate::forms::associate(p, pairs);
    }
    let mut all = Ok(());
    if !page(vm).dom.unstyled.is_empty() {
        all = crate::shadow::sheets::give(vm);
    }
    while !page(vm).dom.changes.is_empty() {
        let changes = std::mem::take(&mut page(vm).dom.changes);
        let keep = page(vm).held.len();
        for c in &changes {
            let p = page(vm);
            p.held.push(about(c));
            if let Change::Children { added, removed, .. } = c {
                p.held.extend(added.iter().chain(removed));
            }
        }
        crate::observer::record(vm, &changes);
        crate::shadow::changed(vm, &changes);
        let waiting = crate::custom::follow(vm, &changes);
        let mut out = Ok(());
        let (mut met, mut late) = (QuickSet::default(), Vec::new());
        for c in &changes {
            // The window that has the document follows it up.
            let r = realm_around(page(vm), about(c));
            let done = vm.in_realm(r, |vm| {
                let first = match c {
                    Change::Connected(top) => connected(vm, *top, &mut met, &mut late),
                    // What went away may have come back since.
                    Change::Disconnected(..) | Change::Adopted(..) | Change::Moved(..) => {
                        met.clear();
                        Ok(())
                    }
                    _ => Ok(()),
                };
                WATCHERS.iter().fold(first, |done, w| {
                    let next = w(vm, c);
                    done.and(next)
                })
            });
            out = out.and(done);
        }
        let mut new = crate::selected::Newcomers::new(page(vm), &late);
        for (i, n) in late.into_iter().enumerate() {
            let dom = &page(vm).dom;
            if dom.node(n).connected {
                let shows = crate::selected::waits(dom, n);
                let run = |vm: &mut Vm| match shows {
                    true => new.turn(vm, i, n),
                    false => crate::html::connected(vm, n),
                };
                out = out.and(crate::windows::in_realm_of(vm, n, run));
            }
        }
        out = out.and(new.end(vm));
        if !waiting.is_empty() {
            out = out.and(crate::custom::react(vm, waiting));
        }
        page(vm).held.truncate(keep);
        crate::selection::look(vm);
        all = all.and(out);
        if !page(vm).dom.unstyled.is_empty() {
            all = all.and(crate::shadow::sheets::give(vm));
        }
    }
    all
}
