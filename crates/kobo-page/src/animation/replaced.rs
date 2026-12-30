//! Animations that are over and go on having an effect which nobody sees, as
//! others that came after them have the say in all that they move.
//!
//! A page that moves something with the pointer makes a new animation each
//! time, and all of them would be kept for as long as the element is there.
//! Such a one is let go, and the page is told of it.

use super::{about, playing, this, Animation, Running};
use crate::css::cascade::Key;
use crate::css::decl::Name;
use crate::page::page;
use crate::timelines;
use kobo_js::{Obj, Res, Value, Vm};
use std::collections::{HashMap, HashSet};

/// Whether an animation has been let go for others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Replaced {
    No,
    Gone,
    /// A script wants it to be kept.
    Never,
}
impl Replaced {
    pub fn name(self) -> &'static str {
        match self {
            Replaced::No => "active",
            Replaced::Gone => "removed",
            Replaced::Never => "persisted",
        }
    }
}

/// Lets go of all that others have the say in now, and gives them.
pub fn look(vm: &mut Vm) -> Vec<Value> {
    let version = page(vm).dom.version;
    let known = page(vm).part::<Running>();
    (known.may_replace, known.looked_at) = (false, version);
    if known.all.len() < 2 {
        return Vec::new();
    }
    let mut all: Vec<(u64, Obj)> = Vec::new();
    for o in known.all.clone() {
        if let Some(order) = is_settled(vm, o) {
            all.push((order, o));
        }
    }
    if all.len() < 2 {
        return Vec::new();
    }
    // The last one has the most to say.
    all.sort_unstable_by_key(|x| std::cmp::Reverse(x.0));
    let mut said: HashMap<Key, HashSet<Name>> = HashMap::new();
    let mut gone: Vec<Value> = Vec::new();
    for (_, o) in all {
        let Some((k, names)) = about(vm, o.into()) else {
            continue;
        };
        let above = said.get(&k);
        let is_covered = above.is_some_and(|a| names.iter().all(|n| a.contains(n)));
        let Some(a) = vm.host_data::<Animation>(o.into()) else {
            continue;
        };
        let may_go = a.replaced == Replaced::No;
        if is_covered && may_go && page(vm).dom.node(k.0).connected {
            if let Some(a) = vm.host_data_mut::<Animation>(o.into()) {
                a.replaced = Replaced::Gone;
            }
            gone.push(vm.root(o.into()));
        } else {
            said.entry(k).or_default().extend(names);
        }
    }
    if !gone.is_empty() {
        let is_gone = |o: &Obj| gone.contains(&Value::from(*o));
        page(vm).part::<Running>().all.retain(|o| !is_gone(o));
        super::show(vm);
    }
    // They hear of it in the order in which they were made.
    gone.reverse();
    gone
}
/// The place among others of an animation that is over but still has an effect,
/// where no style has a say in that.
fn is_settled(vm: &mut Vm, o: Obj) -> Option<u64> {
    let a = vm.host_data::<Animation>(o.into())?;
    let (order, timeline) = (a.order, a.timeline);
    if a.sheet.as_ref().is_some_and(|s| s.is_on) || !timelines::is_known(vm, timeline) {
        return None;
    }
    let is_over = !playing::is_scrolled(vm, o.into()) && playing::state(vm, o.into()) == "finished";
    if !is_over {
        return None;
    }
    playing::progress(vm, o.into()).map(|_| order)
}
/// At the start of a frame scripts have had their say, and what is covered now
/// stays so.
pub fn in_frame(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    let version = p.dom.version;
    let is_due = p
        .part_ref::<Running>()
        .is_some_and(|r| r.all.len() > 1 && (r.may_replace || r.looked_at != version));
    if !is_due {
        return Ok(());
    }
    let gone = look(vm);
    if gone.is_empty() {
        return Ok(());
    }
    crate::script::checkpoint(vm)?;
    gone.into_iter().try_for_each(|v| tell(vm, v))
}
pub fn tell(vm: &mut Vm, v: Value) -> Res<()> {
    this(vm, v)?;
    playing::happened(vm, v, "remove")
}
