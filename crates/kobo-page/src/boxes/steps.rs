//! Styles and boxes of a page a piece at a time.
//!
//! A page is laid out in one go, however large it is, and while that lasts
//! nobody else has a turn. So whoever can wait has it done in steps: each is
//! broken off after a while, and the next goes on from there. What was found
//! out by then stays in the page: an element that was looked at is not looked
//! at again, and a box that was laid out keeps its place. Each step finishes at
//! least something, so that there is an end to them however short they are.
//!
//! What there is between two steps is good for nobody. Whoever asks for a box
//! then has the rest done first.

use super::Over;
use crate::page::{page, Part};
use kobo_js::{Res, Vm};
use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

/// What somebody waits for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Styles,
    Boxes,
}
impl What {
    fn bring(self, vm: &mut Vm) {
        match self {
            What::Styles => crate::css::matching::fresh(vm),
            What::Boxes => crate::layout::refresh_for_script(vm),
        }
    }
}
/// For what a script was put aside.
#[derive(Default)]
struct Waits(Option<What>);
impl Part for Waits {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Goes on with the styles and boxes of the page until they are up to date,
/// or it is so late, or whoever runs the page wants something else, which its
/// pulse says. Tells whether all is done.
pub fn step(vm: &mut Vm, until: Option<Instant>) -> bool {
    let what = page(vm).part::<Waits>().0.unwrap_or(What::Boxes);
    let is_done = within(vm, until, |vm| what.bring(vm)).is_some();
    if is_done {
        page(vm).part::<Waits>().0 = None;
    }
    is_done
}
/// Whether a script was put aside until styles or boxes are up to date, which
/// they are not yet. [`step`] goes on with them.
pub fn is_begun(vm: &mut Vm) -> bool {
    page(vm).part::<Waits>().0.is_some()
}
/// The script goes on now, whether all is done or not. It asks once more.
pub fn wait_no_more(vm: &mut Vm) {
    page(vm).part::<Waits>().0 = None;
}
/// Has styles or boxes brought up to date for a native function that a script
/// asks for one. It has to come before anything else that the function does:
/// when it takes too long the script is put aside, and calls the function once
/// more when all is done. Where that cannot be it is all done at once.
pub fn wait_for(vm: &mut Vm, what: What) -> Res<()> {
    let Some(w) = vm.rest_watcher().map(Rc::new) else {
        return Ok(());
    };
    let ask = w.clone();
    let is_done = unless(vm, Rc::new(move || ask.is_over()), |vm| what.bring(vm)).is_some();
    if is_done {
        return Ok(());
    }
    vm.heed(&w);
    page(vm).part::<Waits>().0 = Some(what);
    Err(vm.repeat_later())
}
/// Does something for which the page may have to be laid out while no script
/// waits for it. The pulse of the engine is asked meanwhile, as somebody may
/// have tapped the page. `None` if it is not laid out to the end, so that what
/// came out says nothing; the next time goes on from there.
pub fn giving_way<R>(vm: &mut Vm, what: impl FnOnce(&mut Vm) -> R) -> Option<R> {
    within(vm, None, what)
}
fn within<R>(vm: &mut Vm, until: Option<Instant>, what: impl FnOnce(&mut Vm) -> R) -> Option<R> {
    let own = page(vm).over.clone();
    let host = vm.watcher_of_host();
    let ask = own.or(host.map(|w| Rc::new(move || w.is_over()) as Over));
    let is_late = move || until.is_some_and(|t| kobo_js::clock::now() >= t);
    unless(
        vm,
        Rc::new(move || is_late() || ask.as_ref().is_some_and(|o| o())),
        what,
    )
}
fn unless<R>(vm: &mut Vm, over: Over, what: impl FnOnce(&mut Vm) -> R) -> Option<R> {
    let said = Rc::new(Cell::new(false));
    let says = said.clone();
    let all = Rc::new(move || {
        says.set(says.get() || over());
        says.get()
    });
    let old = page(vm).over.replace(all);
    let out = what(vm);
    page(vm).over = old;
    (!said.get()).then_some(out)
}
