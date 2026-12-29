//! `Clear-Site-Data`: a server asks that what its site keeps here be forgotten,
//! for example once somebody has signed out.
//!
//! The cookies are seen to where they are kept, by [`crate::cookies`]. The rest
//! is here: what scripts have stored, the databases, the caches, the service
//! workers, the pages that are kept for Back and those that were fetched ahead.
//! A server clears only what a page of its own would find in the same
//! place, so in a frame of another site only what it keeps there.

use crate::net::Head;
use crate::page::{page, Page, Part};
use crate::windows::MAIN;
use kobo_js::{RealmId, Vm};
use std::any::Any;

/// What an answer asks to be forgotten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Wants {
    /// What scripts have stored.
    storage: bool,
    /// Pages that are kept as they are for whoever goes back to them.
    kept: bool,
    /// Pages that were fetched before anybody went there.
    early: bool,
}
impl Wants {
    /// `None` when there is nothing of that here.
    fn read(headers: &[(String, String)]) -> Option<Wants> {
        let all = { headers.iter() }.filter(|h| h.0.eq_ignore_ascii_case("clear-site-data"));
        let mut wants = Wants::default();
        for w in all.flat_map(|h| h.1.split(',')) {
            match w.trim() {
                "\"*\"" => (wants.storage, wants.kept, wants.early) = (true, true, true),
                // A page that is kept holds what it has read of that.
                "\"storage\"" => (wants.storage, wants.kept) = (true, true),
                "\"cache\"" => (wants.kept, wants.early) = (true, true),
                "\"prefetchCache\"" | "\"prerenderCache\"" => wants.early = true,
                _ => {}
            }
        }
        (wants != Wants::default()).then_some(wants)
    }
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
    if is_seen || p.options.shown_again {
        return;
    }
    let Some(wants) = Wants::read(&p.options.headers) else {
        return;
    };
    let url = p.dom.document(p.main_doc());
    let url = url.map_or(String::new(), |d| d.url.clone());
    forget(vm, None, &url, wants);
}
/// The page for a frame has come, or for a window when `around` is `None`.
pub fn frame_came(vm: &mut Vm, around: Option<RealmId>, url: &str, head: &Head) {
    if let Some(wants) = Wants::read(&head.headers).filter(|_| is_from_server(head)) {
        forget(vm, around, url, wants);
    }
}
/// Something has come that a window or worker has asked for. `knows` says that
/// the server was told who the reader is: one that was not has nobody to
/// forget.
pub fn came(vm: &mut Vm, whose: RealmId, asked: &str, head: &Head, knows: bool) {
    if !knows || !is_from_server(head) {
        return;
    }
    if let Some(wants) = Wants::read(&head.headers) {
        let url = if head.url.is_empty() {
            asked
        } else {
            &head.url
        };
        forget(vm, Some(whose), url, wants);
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
fn forget(vm: &mut Vm, around: Option<RealmId>, url: &str, wants: Wants) {
    if !url.starts_with("http") || !crate::window::comes_safely(url) {
        return;
    }
    let key = key_in(page(vm), around, crate::url::origin(url));
    if wants.early {
        crate::speculation::forget_site(vm, &key);
    }
    if wants.kept {
        // Only pages in front are kept, and those go by their origin alone.
        crate::frame::forget_kept(vm, &key);
    }
    if !wants.storage {
        return;
    }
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
        let of = |v: &str| super::Wants::read(&[("Clear-Site-Data".into(), v.into())]);
        let all = of("\"*\"");
        assert!(all.is_some_and(|w| w.storage && w.kept && w.early));
        assert_eq!(of("\"cache\", \"storage\""), all);
        assert!(of("\"cache\"").is_some_and(|w| !w.storage));
        assert!(of("\"prefetchCache\"").is_some_and(|w| w.early && !w.kept));
        assert!(of("storage").is_none() && of("\"cookies\"").is_none() && of("").is_none());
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
