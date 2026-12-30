//! Whether a page and the windows it opens may know of each other, which the
//! server of each says in the header `Cross-Origin-Opener-Policy`.
//!
//! When the two do not agree, the window is cut loose as its page comes in: it
//! has nobody who opened it and no name, and for whoever holds on to it, it is
//! closed.

use super::{frame, frames, popup, Page, Rules};
use crate::net::Head;
use crate::windows::Origin;
use kobo_dom::{NodeId, Text};
use kobo_js::Vm;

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
/// The same with the origin of the page that asks for it.
#[derive(Clone)]
pub struct Contact {
    who: Who,
    origin: Origin,
}
impl Contact {
    /// What the server of a page says. Only one that nobody on the way can have
    /// changed counts.
    fn read(url: &str, origin: &Origin, headers: &[(String, String)]) -> Contact {
        let said = |name: &str| {
            let mut all = headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name));
            // Two of them are no answer at all.
            let first = all.next().filter(|_| all.next().is_none())?;
            word(&first.1)
        };
        let who = match said("cross-origin-opener-policy") {
            _ if !crate::window::comes_safely(url) => Who::Anybody,
            Some("same-origin") => match said("cross-origin-embedder-policy") {
                Some("require-corp" | "credentialless") => Who::OwnAlone,
                _ => Who::Own,
            },
            Some("same-origin-allow-popups") => Who::OwnAndOpened,
            Some("noopener-allow-popups") => Who::OnlyOpened,
            _ => Who::Anybody,
        };
        let origin = origin.clone();
        Contact { who, origin }
    }
    /// Whether the page that comes loses sight of whoever knows the window.
    /// `is_new` when nothing has been in it yet but the empty page it began
    /// with.
    fn is_cut_by(&self, next: &Contact, is_new: bool) -> bool {
        use Who::{Anybody, OnlyOpened, OwnAndOpened};
        if next.who == OnlyOpened {
            return true;
        }
        let agree = match (self.who, next.who) {
            (Anybody, Anybody) => true,
            (Anybody, _) | (_, Anybody) => false,
            (a, b) => a == b && self.origin == next.origin,
        };
        let was_opened = is_new && matches!(self.who, OwnAndOpened | OnlyOpened);
        !agree && !(was_opened && next.who == Anybody)
    }
}
/// The one word that a structured header consists of, but for its parameters.
fn word(text: &str) -> Option<&str> {
    let (word, params) = match text.split_once(';') {
        Some((word, params)) => (word, Some(params)),
        None => (text, None),
    };
    // Spaces are left out around the whole, but not before what follows a word.
    let word = match params {
        Some(_) => word.trim_start_matches(' '),
        None => word.trim_matches(' '),
    };
    let is_name = |t: &str| {
        let mut all = t.bytes();
        all.next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'*')
            && all.all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'.' | b'*')
            })
    };
    // A sign that ends a string within one is too rare to be looked for.
    let is_param = |p: &str| {
        let (name, value) = p.split_once('=').unwrap_or((p, "?1"));
        is_name(name.trim_start_matches(' ')) && !value.is_empty() && !value.contains([' ', ','])
    };
    let is_good = params.is_none_or(|p| p.trim_end_matches(' ').split(';').all(is_param));
    (is_good && !word.is_empty() && !word.contains([' ', ',', '"'])).then_some(word)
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
        false => Contact {
            who: Who::Anybody,
            origin: origin.clone(),
        },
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
pub(super) fn page_comes(vm: &mut Vm, n: NodeId, url: &str, origin: &Origin, head: &Head) -> bool {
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
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{word, Contact, Origin, Who};

    #[test]
    fn only_one_word_with_whole_parameters_says_something() {
        for text in [
            "same-origin",
            " same-origin ",
            "same-origin; a=b;c",
            "same-origin;report-to=\"x\"",
        ] {
            assert_eq!(word(text), Some("same-origin"), "{text}");
        }
        for text in [
            "",
            "\"same-origin\"",
            "same-origin, same-origin",
            "same-origin;",
            "same-origin ;a=b",
            "a b",
            "same-origin;=x",
        ] {
            assert_eq!(word(text), None, "{text}");
        }
    }
    #[test]
    fn a_window_is_cut_loose_where_the_two_pages_do_not_agree() {
        let site = |t: &str| Origin::known(format!("https://{t}"));
        let of = |who, t| Contact {
            who,
            origin: site(t),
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
