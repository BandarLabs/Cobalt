//! Going to a page that was fetched before anybody went there; see
//! [`crate::speculation`].

use super::{arrived, fetch, frame, frames, popup, Bytes, Coming};
use crate::ask::Navigation;
use crate::navigation::Kind;
use crate::net::Arrival;
use crate::page::{page, Page, Part};
use crate::speculation::{is_page_there, varies::Varies, Found};
use crate::url::Url;
use kobo_dom::NodeId;
use kobo_js::{RealmId, Vm};
use std::any::Any;
use std::collections::HashMap;

/// A window that goes to a page which was asked for early, and of which nothing
/// has come yet. Only its head says whether it will do.
struct Waiting {
    frame: NodeId,
    turn: u32,
    to: Navigation,
    from: RealmId,
    /// What was found.
    asked: Url,
    referrer: String,
    policy: &'static str,
}
#[derive(Default)]
struct All(HashMap<u64, Waiting>);
impl Part for All {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.0.values().map(|w| w.frame).collect()
    }
}

/// Shows a window what is there of a page already, or has it wait for the
/// rest. False when the server has to be asked. That is so for whoever wants
/// the page once more, or goes back to it, and for all that is in a frame.
pub(super) fn takes(vm: &mut Vm, n: NodeId, turn: u32, to: &Navigation, from: RealmId) -> bool {
    let p = page(vm);
    if !p.speculates || to.method != "GET" || popup::of(p, n).is_none() {
        return false;
    }
    // One that has come since then answers for the pages of its site.
    #[cfg(feature = "offline")]
    if crate::offline::registry::has_any(p) {
        return false;
    }
    let is_again = frame(p, n).is_none_or(|f| f.again);
    let how = crate::location::coming(p, n);
    if is_again || matches!(how, Some(Kind::Reload | Kind::Traverse)) || !vm.has_realm(from) {
        return false;
    }
    let Some(url) = Url::parse(&to.url, None) else {
        return false;
    };
    let found = vm.in_realm(from, |vm| crate::speculation::take(vm, &url));
    let Some(found) = found else { return false };
    let Found { id, got, .. } = found;
    let w = Waiting {
        frame: n,
        turn,
        to: to.clone(),
        from,
        asked: found.url,
        referrer: found.referrer,
        policy: found.policy,
    };
    if got.is_empty() {
        page(vm).part::<All>().0.insert(id, w);
        page(vm)
            .wire
            .borrow_mut()
            .hurry(id, crate::net::Rank::First);
    } else {
        show(vm, id, w);
    }
    // It comes once more and in its turn, as if it had just been asked for.
    page(vm).wire.borrow_mut().again(id, got);
    true
}
fn show(vm: &mut Vm, id: u64, w: Waiting) {
    let c = Coming {
        frame: w.frame,
        turn: w.turn,
        asked: w.to.url.clone(),
        url: w.to.url,
        kind: String::new(),
        bytes: Bytes::default(),
        size: 0,
        missing: false,
        into: None,
        text: String::new(),
        picture: None,
        plain: false,
        referrer: w.referrer,
        policy: w.policy,
        // It has a server that says what goes for it.
        handed: crate::csp::Handed::default(),
        early: Some(w.asked.without_fragment()),
    };
    frames(vm).coming.insert(id, c);
}
/// Whether a window waits for the head of what comes under this number.
pub(super) fn waits_for(p: &Page, id: u64) -> bool {
    p.speculates && p.part_ref::<All>().is_some_and(|a| a.0.contains_key(&id))
}
/// Something came that is for no page that is being read. False when it is not
/// for one that a window waits for either.
pub(super) fn came(vm: &mut Vm, id: u64, what: &Arrival) -> bool {
    let is_ours = waits_for(page(vm), id);
    if !is_ours || matches!(what, Arrival::Sent(_)) {
        return is_ours;
    }
    let Some(w) = page(vm).part::<All>().0.remove(&id) else {
        return false;
    };
    let is_stale = frame(page(vm), w.frame).is_none_or(|f| f.turn != w.turn);
    let will_do = match what {
        Arrival::Head(h) if is_page_there(h) => {
            let to = Url::parse(&w.to.url, None);
            to.is_some_and(|to| Varies::of_headers(&h.headers).are_same(&w.asked, &to))
        }
        _ => false,
    };
    if will_do && !is_stale {
        show(vm, id, w);
        return arrived(vm, id, what);
    }
    page(vm).wire.borrow_mut().cancel(id);
    if !is_stale {
        fetch(vm, w.frame, w.turn, w.to, Some(w.from));
    }
    true
}
