//! `Clear-Site-Data`: a server asks that what its site keeps here be forgotten,
//! for example once somebody has signed out.
//!
//! The cookies are seen to where they are kept, by [`crate::cookies`]. The rest
//! is here: what scripts have stored, the databases, the caches and the service
//! workers. A server clears only what a page of its own would find in the same
//! place, so in a frame of another site only what it keeps there.

use crate::net::Head;
use crate::page::{page, Page, Part};
use crate::windows::MAIN;
use kobo_js::{RealmId, Vm};
use std::any::Any;

/// Whether an answer asks for what scripts have stored to be forgotten.
fn wants(headers: &[(String, String)]) -> bool {
    let all = { headers.iter() }.filter(|h| h.0.eq_ignore_ascii_case("clear-site-data"));
    let mut all = all.flat_map(|h| h.1.split(','));
    all.any(|w| matches!(w.trim(), "\"storage\"" | "\"*\""))
}

/// The page itself has been looked at.
#[derive(Default)]
struct Seen(bool);
impl Part for Seen {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// The program that keeps things is there, and with it what the server of the
/// page has asked of it. A page that is only shown again asks for nothing:
/// what its site has kept since then is not what was meant.
pub fn page_came(vm: &mut Vm) {
    let p = page(vm);
    let is_seen = std::mem::replace(&mut p.part::<Seen>().0, true);
    if is_seen || p.options.shown_again || !wants(&p.options.headers) {
        return;
    }
    let url = p.dom.document(p.main_doc());
    let url = url.map_or(String::new(), |d| d.url.clone());
    forget(vm, None, &url);
}
/// The page for a frame has come, or for a window when `around` is `None`.
pub fn frame_came(vm: &mut Vm, around: Option<RealmId>, url: &str, head: &Head) {
    if wants(&head.headers) && is_from_server(head) {
        forget(vm, around, url);
    }
}
/// Something has come that a window or worker has asked for. `knows` says that
/// the server was told who the reader is: one that was not has nobody to
/// forget.
pub fn came(vm: &mut Vm, whose: RealmId, asked: &str, head: &Head, knows: bool) {
    if knows && wants(&head.headers) && is_from_server(head) {
        let url = if head.url.is_empty() {
            asked
        } else {
            &head.url
        };
        forget(vm, Some(whose), url);
    }
}
/// A service worker can write any header into the answers that it makes.
fn is_from_server(head: &Head) -> bool {
    #[cfg(feature = "offline")]
    {
        head.made().is_none()
    }
    #[cfg(not(feature = "offline"))]
    {
        let _ = head;
        true
    }
}
fn forget(vm: &mut Vm, around: Option<RealmId>, url: &str) {
    if !url.starts_with("http") || !crate::window::comes_safely(url) {
        return;
    }
    let key = key_in(page(vm), around, crate::url::origin(url));
    crate::storage::forget_site(vm, &key);
    // Whoever is told of it is told by the window in front.
    vm.in_realm(MAIN, |vm| {
        crate::idb::forget_site(vm, &key);
        #[cfg(feature = "offline")]
        {
            crate::offline::forget_site(vm, &key);
        }
    });
}
fn key_in(p: &Page, around: Option<RealmId>, origin: String) -> String {
    match around {
        Some(r) => crate::asker::kept_inside(p, r, origin),
        None => origin,
    }
}

#[cfg(test)]
mod tests {
    use crate::net::Offline;
    use crate::{LivePage, Options};

    #[test]
    fn only_the_quoted_words_ask_for_it() {
        let of = |v: &str| super::wants(&[("Clear-Site-Data".into(), v.into())]);
        assert!(of("\"cache\", \"storage\"") && of("\"*\""));
        assert!(!of("storage") && !of("\"cookies\"") && !of(""));
    }

    #[test]
    fn a_page_that_is_only_shown_again_leaves_what_its_site_has_kept() {
        for shown_again in [false, true] {
            let options = Options {
                headers: vec![("Clear-Site-Data".into(), "\"storage\"".into())],
                shown_again,
                ..Options::default()
            };
            let net = Box::new(Offline::new());
            let mut p = LivePage::new("https://example.com/", options, net);
            let _ = p.eval("localStorage.a = 1");
            p.act(|vm| {
                super::page_came(vm);
                Ok(())
            });
            let left = p.eval("localStorage.length").unwrap_or_default();
            assert_eq!(left, if shown_again { "1" } else { "0" });
        }
    }

    #[test]
    fn what_a_page_has_stored_goes_when_its_server_says_so() {
        let mut p = LivePage::new(
            "https://example.com/",
            Options::default(),
            Box::new(Offline::new()),
        );
        p.read("<script>localStorage.a = 1; sessionStorage.b = 2</script>");
        p.end();
        let left = "localStorage.length + ',' + sessionStorage.length";
        assert_eq!(p.eval(left).unwrap_or_default(), "1,1");
        let head = |url: &str| crate::net::Head {
            url: url.into(),
            headers: vec![("Clear-Site-Data".into(), "\"storage\"".into())],
            ..Default::default()
        };
        p.act(|vm| {
            let main = crate::windows::MAIN;
            super::came(vm, main, "", &head("https://example.com/x"), false);
            super::came(vm, main, "", &head("https://example.net/x"), true);
            Ok(())
        });
        assert_eq!(p.eval(left).unwrap_or_default(), "1,1");
        p.act(|vm| {
            let main = crate::windows::MAIN;
            super::came(vm, main, "", &head("https://example.com/x"), true);
            Ok(())
        });
        assert_eq!(p.eval(left).unwrap_or_default(), "0,0");
    }
}
