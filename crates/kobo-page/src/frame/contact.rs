//! Whether a page and the windows it opens may know of each other, which the
//! server of each says in the header `Cross-Origin-Opener-Policy`.
//!
//! When the two do not agree, the window is cut loose as its page comes in: it
//! has nobody who opened it and no name, and for whoever holds on to it, it is
//! closed.

use super::{frame, frames, popup, Page, Rules};
use crate::embedding::said;
use crate::net::Head;
use crate::reporting::{self, Report, Says, Whom};
use crate::structured::{self, Bare};
use crate::windows::Origin;
use kobo_dom::{NodeId, Text};
use kobo_js::Vm;
use std::rc::Rc;

/// What the header asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Who {
    #[default]
    Anybody,
    /// Only pages of this very origin, but windows that this page opens may be
    /// of others that ask for nothing.
    OwnAndOpened,
    Own,
    /// The same, for a page that also wants to know what is brought into it.
    OwnAlone,
    /// Nobody who opens the page, wherever that is from.
    OnlyOpened,
}
impl Who {
    /// What a header asks for, by one of the names that it has. `cares` when
    /// the page also says with care what it takes in.
    fn read(headers: &[(String, String)], name: &str, cares: bool) -> Who {
        match said(headers, name).as_deref() {
            Some("same-origin") if cares => Who::OwnAlone,
            Some("same-origin") => Who::Own,
            Some("same-origin-allow-popups") => Who::OwnAndOpened,
            Some("noopener-allow-popups") => Who::OnlyOpened,
            _ => Who::Anybody,
        }
    }
    fn word(self) -> &'static str {
        match self {
            Who::Anybody => "unsafe-none",
            Who::OwnAndOpened => "same-origin-allow-popups",
            Who::Own => "same-origin",
            Who::OwnAlone => "same-origin-plus-coep",
            Who::OnlyOpened => "noopener-allow-popups",
        }
    }
}
/// Where the server of a page wants to hear of windows that are cut loose.
#[derive(Default)]
struct Ears {
    url: String,
    /// The headers that say what is behind the names.
    headers: Vec<(String, String)>,
    to: Option<String>,
    /// The same for what only would be.
    would_to: Option<String>,
}
/// The same with the origin of the page that asks for it.
#[derive(Clone)]
pub struct Contact {
    who: Who,
    /// What it would be by the rules that only tell.
    would: Who,
    origin: Origin,
    ears: Rc<Ears>,
}
const HOLDS: &str = "cross-origin-opener-policy";
const TELLS: &str = "cross-origin-opener-policy-report-only";
impl Contact {
    /// What the server of a page says. Only one that nobody on the way can have
    /// changed counts.
    fn read(url: &str, origin: &Origin, headers: &[(String, String)]) -> Contact {
        if !crate::window::comes_safely(url) {
            return Contact::of_nobody(origin);
        }
        let takes = |name| {
            let word = said(headers, name);
            matches!(word.as_deref(), Some("require-corp" | "credentialless"))
        };
        let cares = takes("cross-origin-embedder-policy");
        let would_care = cares || takes("cross-origin-embedder-policy-report-only");
        let to = |name| {
            let item = structured::item(&structured::joined(headers, name)?)?;
            let to = structured::param(&item.params, "report-to").and_then(Bare::text)?;
            Some(to.to_string())
        };
        let mut ears = Ears {
            to: to(HOLDS),
            would_to: to(TELLS),
            ..Ears::default()
        };
        if ears.to.is_some() || ears.would_to.is_some() {
            let names = |h: &&(String, String)| {
                let all = ["reporting-endpoints", "report-to"];
                all.iter().any(|n| h.0.eq_ignore_ascii_case(n))
            };
            ears.headers = headers.iter().filter(names).cloned().collect();
        }
        ears.url = url.into();
        Contact {
            who: Who::read(headers, HOLDS, cares),
            would: Who::read(headers, TELLS, would_care),
            origin: origin.clone(),
            ears: Rc::new(ears),
        }
    }
    /// A page that asks for nothing.
    fn of_nobody(origin: &Origin) -> Contact {
        Contact {
            who: Who::Anybody,
            would: Who::Anybody,
            origin: origin.clone(),
            ears: Rc::default(),
        }
    }
    /// Whether the page that comes loses sight of whoever knows the window.
    /// `is_new` when nothing has been in it yet but the empty page it began
    /// with.
    fn is_cut_by(&self, next: &Contact, is_new: bool) -> bool {
        self.is_cut(self.who, next, next.who, is_new)
    }
    /// Whether it would be if what only tells did hold for one of the two.
    fn would_be_cut_by(&self, next: &Contact, is_new: bool) -> bool {
        let both = self.is_cut(self.would, next, next.would, false);
        both && (self.is_cut(self.who, next, next.would, is_new)
            || self.is_cut(self.would, next, next.who, is_new))
    }
    fn is_cut(&self, who: Who, next: &Contact, next_who: Who, is_new: bool) -> bool {
        use Who::{Anybody, OnlyOpened, OwnAndOpened};
        if next_who == OnlyOpened {
            return true;
        }
        let agree = match (who, next_who) {
            (Anybody, Anybody) => true,
            (Anybody, _) | (_, Anybody) => false,
            (a, b) => a == b && self.origin == next.origin,
        };
        let was_opened = is_new && matches!(who, OwnAndOpened | OnlyOpened);
        !agree && !(was_opened && next_who == Anybody)
    }
}
/// What the page says that a frame is in, by whatever way.
fn above(p: &Page, own: Option<NodeId>) -> Contact {
    match popup::top_of(p, own).and_then(|n| popup::of(p, n)) {
        Some(w) => w.contact.clone(),
        None => Contact::read(
            &crate::windows::address_of(p, p.main_doc()),
            &main_origin(p),
            &p.options.headers,
        ),
    }
}
/// Whether that page keeps to itself with whatever is in it.
pub(super) fn is_alone_at(p: &Page, own: Option<NodeId>) -> bool {
    above(p, own).who == Who::OwnAlone
}
fn main_origin(p: &Page) -> Origin {
    let main = p.origin_of(crate::windows::MAIN);
    main.cloned().unwrap_or(Origin::Opaque(0))
}
/// What holds for a window that a page opens until a page comes into it, and
/// whether the two do not know of each other from the start. They do not if a
/// frame of another site opens it from within a page that keeps to itself.
pub(super) fn at_first(p: &Page, own: Option<NodeId>, origin: &Origin) -> (Contact, bool) {
    let around = above(p, own);
    let is_near = around.origin == *origin;
    let alone = !is_near && matches!(around.who, Who::Own | Who::OwnAlone);
    let contact = match is_near {
        true => around,
        false => Contact::of_nobody(origin),
    };
    (contact, alone)
}
/// Whether nobody is to know of a window that is opened from this one.
pub fn is_alone(p: &Page, from: kobo_js::RealmId) -> bool {
    let own = super::frame_at(p, from);
    p.origin_of(from).is_some_and(|o| at_first(p, own, o).1)
}
/// The answer for a window is there, and its page is about to be put into it.
/// `false` when the page asks for something that its window may not give, and is
/// not to be shown.
///
/// `asked` is where the window was sent, and `referrer` what the server there
/// was told of the page before.
pub(super) fn page_comes(
    vm: &mut Vm,
    n: NodeId,
    (asked, url): (&str, &str),
    origin: &Origin,
    head: &Head,
    referrer: &str,
) -> bool {
    let p = crate::page::page(vm);
    let (Some(f), Some(w)) = (frame(p, n), popup::of(p, n)) else {
        return true;
    };
    let next = Contact::read(url, origin, &head.headers);
    // One that a sandbox opened cannot keep to itself, as it would be out of it.
    if next.who != Who::Anybody && w.rules != Rules::FREE {
        return false;
    }
    let is_cut = w.contact.is_cut_by(&next, f.first);
    let before = super::kept::Before {
        contact: w.contact.clone(),
        group: w.group,
        was_opened: f.opener.is_some(),
    };
    let would_be = w.contact.would_be_cut_by(&next, f.first);
    if (is_cut || would_be) && has_others(p, n) {
        let way = Way {
            is_new: f.first,
            asked: asked.to_string(),
            referrer: reporting::bare(referrer),
        };
        if is_cut {
            tell_both(vm, &before.contact, &next, &way, true);
        }
        if would_be {
            tell_both(vm, &before.contact, &next, &way, false);
        }
    }
    let group = is_cut.then(|| super::new_group(vm));
    let Some(f) = frames(vm).of.get_mut(&n) else {
        return true;
    };
    if let Some(group) = group {
        f.opener = None;
        f.name = Text::default();
        // Whoever has its window keeps the one of the page that is gone, and
        // this page gets another.
        f.front = None;
        f.first = false;
        if let Some(w) = &mut f.popup {
            (w.group, w.maker) = (group, None);
        }
    }
    if let Some(w) = &mut f.popup {
        w.contact = next;
        w.before = Some(before);
    }
    true
}

/// Whether there are other windows that could know of this one.
fn has_others(p: &Page, n: NodeId) -> bool {
    let own = super::group(p, Some(n));
    let in_it = |(&o, f): (&NodeId, &super::Frame)| {
        o != n && f.popup.as_ref().is_some_and(|w| w.group == own)
    };
    // The page itself is in the first group.
    let all = p.part_ref::<super::Frames>();
    own == 0 || all.is_some_and(|all| all.of.iter().any(in_it))
}
/// How a page has come into a window.
struct Way {
    is_new: bool,
    asked: String,
    referrer: String,
}
/// Tells the servers of the page that was there and of the one that comes that
/// the window is cut loose, or would be. Neither hears more of the other's
/// address than it could know anyway.
fn tell_both(vm: &mut Vm, before: &Contact, next: &Contact, way: &Way, holds: bool) {
    let is_near = before.origin == next.origin;
    let text = |t: &str| Says::Text(t.into());
    let how = || match holds {
        true => ("disposition", text("enforce")),
        false => ("disposition", text("reporting")),
    };
    let of = |c: &Contact| match holds {
        true => (c.ears.to.clone(), c.who.word()),
        false => (c.ears.would_to.clone(), c.would.word()),
    };
    if let (Some(to), word) = of(next) {
        let from = match is_near {
            true => reporting::bare(&before.ears.url),
            false => String::new(),
        };
        let body = vec![
            how(),
            ("effectivePolicy", text(word)),
            ("previousResponseURL", Says::Text(from)),
            ("referrer", text(&way.referrer)),
            ("type", text("navigation-to-response")),
        ];
        send(vm, &next.ears, &to, body);
    }
    if let (Some(to), word) = of(before) {
        // Whoever has opened the window knows where it was sent, and no more.
        let there = match (is_near, way.is_new) {
            (true, _) => reporting::bare(&next.ears.url),
            (false, true) => reporting::bare(&way.asked),
            (false, false) => String::new(),
        };
        let body = vec![
            how(),
            ("effectivePolicy", text(word)),
            ("nextResponseURL", Says::Text(there)),
            ("type", text("navigation-from-response")),
        ];
        send(vm, &before.ears, &to, body);
    }
}
fn send(vm: &mut Vm, ears: &Ears, to: &str, body: reporting::Body) {
    let report = Report::new("coop", reporting::bare(&ears.url), body);
    let page_came = (&*ears.url, &*ears.headers);
    reporting::send_for(vm, page_came, Whom::Named(to), &report);
}

#[cfg(test)]
mod tests {
    use super::{Contact, Origin, Who};

    #[test]
    fn what_only_tells_is_held_against_what_holds_on_the_other_side() {
        let read = |site: &str, holds: &str, tells: &str| {
            let headers = [
                (super::HOLDS.to_string(), holds.to_string()),
                (super::TELLS.to_string(), tells.to_string()),
            ];
            let site = format!("https://{site}");
            Contact::read(&site, &Origin::known(site.clone()), &headers)
        };
        let plain = read("a", "unsafe-none", "");
        let strict = read("a", "unsafe-none", "same-origin; report-to=\"x\"");
        assert_eq!(strict.ears.would_to.as_deref(), Some("x"));
        assert!(!plain.is_cut_by(&strict, true));
        assert!(plain.would_be_cut_by(&strict, true));
        assert!(strict.would_be_cut_by(&plain, true));
        assert!(!strict.would_be_cut_by(&strict, true));
        let far = read("b", "unsafe-none", "same-origin");
        assert!(strict.would_be_cut_by(&far, true));
    }

    #[test]
    fn a_window_is_cut_loose_where_the_two_pages_do_not_agree() {
        let site = |t: &str| Origin::known(format!("https://{t}"));
        let of = |who, t| Contact {
            who,
            ..Contact::of_nobody(&site(t))
        };
        use Who::{Anybody, OnlyOpened, Own, OwnAlone, OwnAndOpened};
        for (old, next, is_new, is_cut) in [
            ((Anybody, "a"), (Anybody, "b"), true, false),
            ((Anybody, "a"), (Own, "a"), true, true),
            ((Own, "a"), (Own, "a"), true, false),
            ((Own, "a"), (Own, "b"), true, true),
            ((Own, "a"), (OwnAlone, "a"), true, true),
            ((OwnAndOpened, "a"), (Anybody, "b"), true, false),
            ((OwnAndOpened, "a"), (Anybody, "b"), false, true),
            ((OnlyOpened, "a"), (Anybody, "b"), true, false),
            ((OnlyOpened, "a"), (OnlyOpened, "a"), true, true),
        ] {
            let was = of(old.0, old.1).is_cut_by(&of(next.0, next.1), is_new);
            assert_eq!(was, is_cut, "{old:?} {next:?}");
        }
    }
}
