//! A safe page and what it asks for over an open line.
//!
//! Whoever is on the way of such a line can read what goes over it and put
//! something else in its place. A script that came that way would undo all that
//! makes the page around it safe. So nothing is fetched for a safe page from an
//! address that is not: pictures, sound and film are asked for at the safe
//! address of the same name instead, and the rest fails. A page may also ask
//! for this to be done for all it names, whatever it is, and then for the pages
//! in its frames as well.
//!
//! Every request passes here when it is signed, and what is asked by the page's
//! own rules is asked of the address that comes of it.

use crate::fetch::load::is_trustworthy;
use crate::page::Page;
use crate::url::{Host, Url};
use kobo_dom::{local_name, NodeId};
use kobo_js::RealmId;

/// What a page says that wants all its addresses to be made safe.
pub const WISH: &str = "upgrade-insecure-requests";

fn is_open(url: &Url) -> bool {
    matches!(&*url.scheme, "http" | "ws") && !is_trustworthy(url)
}
/// The same address over a line that nobody can listen on.
pub fn made_safe(url: Url) -> Url {
    if !is_open(&url) {
        return url;
    }
    let scheme = if url.scheme == "ws" { "wss" } else { "https" };
    // The usual port of the one is not that of the other, and is not said.
    Url {
        scheme: scheme.into(),
        ..url
    }
}
/// Whether two addresses are one, but for the second being the safe one of the
/// first.
pub fn is_safe_twin(open: &str, safe: &str) -> bool {
    match (open.split_once(':'), safe.split_once(':')) {
        (Some(("http", a)), Some(("https", b))) => a == b,
        _ => false,
    }
}

/// Whether an open line gives way to a safe one for a window. `shown` is said of
/// what is only looked at or listened to.
pub fn is_made(p: &Page, r: RealmId, url: &Url, shown: bool) -> bool {
    let by_name = !matches!(url.host, Some(Host::V4(_) | Host::V6(_)));
    wishes(p, r) || shown && by_name && is_around(p, r)
}
/// The address that is asked instead of this one for a window, if it is another
/// one.
pub fn instead(p: &Page, r: RealmId, url: &Url, shown: bool) -> Option<Url> {
    (is_open(url) && is_made(p, r, url, shown)).then(|| made_safe(url.clone()))
}
/// Makes the address safe to which a window sends the reader, where a page says
/// that of its own site. A form is always sent that way, whoever gets it. `by`
/// is the form or link.
pub fn lead(p: &Page, from: RealmId, by: Option<NodeId>, address: &mut String) {
    // Only what somebody could listen to is of interest, which most is not.
    if !address.starts_with("http:") || !wishes(p, from) {
        return;
    }
    let Some(url) = Url::parse(address, None) else {
        return;
    };
    let is_its_own = |r: &RealmId| {
        let doc = p.doc_of(*r).filter(|&d| crate::csp::says(p, d, WISH));
        let own = doc.and_then(|d| Url::parse(&crate::windows::address_of(p, d), None));
        own.is_some_and(|own| own.host == url.host && own.port == url.port)
    };
    let is_form = by.is_some_and(|n| p.dom.is_html(n, &local_name!("form")));
    if is_form || crate::asker::realms_around(p, from).iter().any(is_its_own) {
        *address = made_safe(url).href();
    }
}
/// Whether a window, or a page around it, wants all its addresses made safe.
pub fn wishes(p: &Page, r: RealmId) -> bool {
    crate::asker::realms_around(p, r)
        .iter()
        .any(|&r| p.doc_of(r).is_some_and(|d| crate::csp::says(p, d, WISH)))
}
/// Whether a window is a safe page or stands in one.
pub fn is_around(p: &Page, r: RealmId) -> bool {
    crate::asker::realms_around(p, r).iter().any(|&r| {
        // One in a sandbox is nobody's, and as safe as its address.
        let doc = p.doc_of(r).and_then(|d| p.dom.document(d));
        doc.is_some_and(|d| d.url.starts_with("https:"))
            || crate::asker::origin(p, r).starts_with("https:")
    })
}
/// Whether a window must not have what is at an address.
pub fn refuses(p: &Page, r: RealmId, url: &Url) -> bool {
    is_open(url) && is_around(p, r)
}
