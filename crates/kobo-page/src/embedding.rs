//! What a page takes in from other sites when its server asks for care with
//! `Cross-Origin-Embedder-Policy`: only what the other site lends, or what it
//! gives to anybody because it is not told who asks.

use crate::net::Head;
use crate::page::{page, Page, Part};
use crate::reporting::{self, Report, Says};
use crate::structured::{self, Bare};
use kobo_dom::NodeId;
use kobo_js::{RealmId, Vm};
use std::any::Any;
use std::collections::HashMap;

/// Whose files and pages a document takes in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Embeds {
    #[default]
    Anything,
    /// What another site says that it lends.
    Lent,
    /// The same, and what it gives to somebody that it does not know.
    Nameless,
}
impl Embeds {
    pub fn read(url: &str, headers: &[(String, String)]) -> Embeds {
        Embeds::of(url, headers, HOLDS)
    }
    fn of(url: &str, headers: &[(String, String)], name: &str) -> Embeds {
        match said(headers, name).as_deref() {
            _ if !crate::window::comes_safely(url) => Embeds::Anything,
            Some("require-corp") => Embeds::Lent,
            Some("credentialless") => Embeds::Nameless,
            _ => Embeds::Anything,
        }
    }
}
const HOLDS: &str = "cross-origin-embedder-policy";
const TELLS: &str = "cross-origin-embedder-policy-report-only";

/// What the server of a document wants to be told of what its page is not
/// given, and what it would not be given by rules that only tell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Told {
    to: Option<String>,
    pub tells: Embeds,
    tells_to: Option<String>,
}
impl Told {
    fn read(url: &str, headers: &[(String, String)]) -> Told {
        let to = |name| {
            said(headers, name)?;
            let item = structured::item(&structured::joined(headers, name)?)?;
            let to = structured::param(&item.params, "report-to").and_then(Bare::text)?;
            Some(to.to_string())
        };
        Told {
            to: to(HOLDS),
            tells: Embeds::of(url, headers, TELLS),
            tells_to: to(TELLS),
        }
    }
}
#[derive(Default)]
struct AllTold(HashMap<NodeId, Told>);
impl Part for AllTold {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&n, _| !gone(n));
    }
}
/// What came with a document.
pub fn given(p: &mut Page, doc: NodeId, url: &str, headers: &[(String, String)]) {
    let told = Told::read(url, headers);
    if told != Told::default() {
        p.part::<AllTold>().0.insert(doc, told);
    }
}
pub fn inherit(p: &mut Page, doc: NodeId, from: NodeId) {
    let told = told(p, from);
    if told != Told::default() {
        p.part::<AllTold>().0.insert(doc, told);
    }
}
/// Takes back what a document has from another one.
pub fn forget(p: &mut Page, doc: NodeId) {
    p.part::<AllTold>().0.remove(&doc);
}
pub fn told(p: &Page, doc: NodeId) -> Told {
    let own = p.part_ref::<AllTold>().and_then(|all| all.0.get(&doc));
    match own {
        Some(own) => own.clone(),
        None if doc == p.main_doc() => {
            let url = p.dom.document(doc).map_or("", |d| &d.url);
            Told::read(url, &p.options.headers)
        }
        None => Told::default(),
    }
}
/// Something of another site that a window has not been given, or would not
/// have been by the rules that only tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Withheld {
    pub realm: RealmId,
    /// What went wrong with it, in the words of the reports.
    pub what: &'static str,
    /// The address that the page itself has asked for. Where a server has led
    /// on to from there is not for the page to know.
    pub url: String,
    /// What it was to be, for what is not a page of its own.
    pub dest: Option<&'static str>,
    pub holds: bool,
    pub tells: bool,
}
/// Tells the page and its server of what has been withheld.
pub fn tell(vm: &mut Vm, it: Withheld) {
    let p = page(vm);
    let Some(doc) = p.doc_of(it.realm) else {
        return;
    };
    let told = told(p, doc);
    let url = reporting::address(p, doc);
    for (is, how, to) in [
        (it.tells, "reporting", &told.tells_to),
        (it.holds, "enforce", &told.to),
    ] {
        if !is {
            continue;
        }
        let mut body = vec![
            ("type", Says::Text(it.what.into())),
            ("blockedURL", Says::Text(reporting::bare(&it.url))),
            ("disposition", Says::Text(how.into())),
        ];
        body.extend(it.dest.map(|d| ("destination", Says::Text(d.into()))));
        let report = Report::new("coep", url.clone(), body);
        reporting::file(vm, doc, to.as_deref(), report);
    }
}
/// Whether the running window may have an answer that it cannot look into and
/// that somebody has kept: when it was fetched, it may have been for a page
/// that took less care.
#[cfg(feature = "offline")]
pub fn may_have(vm: &mut Vm, asked: &str, came: &str, headers: &[(String, String)]) -> bool {
    let p = page(vm);
    let realm = p.realm;
    let Some(doc) = p.doc_of(realm) else {
        return true;
    };
    let (holds, tells) = (crate::csp::embeds(p, doc), told(p, doc).tells);
    if holds == Embeds::Anything && tells == Embeds::Anything {
        return true;
    }
    let head = Head {
        url: came.into(),
        headers: headers.to_vec(),
        ..Head::default()
    };
    let from = crate::asker::origin(p, realm);
    let Some(came) = crate::url::Url::parse(came, None) else {
        return true;
    };
    if !head.lends_to(&from, &came, false) {
        return false;
    }
    if head.lends_to(&from, &came, true) {
        return true;
    }
    // Whether the other site knew the reader when it was asked is not kept, so
    // it counts as if it had.
    let is_held = holds != Embeds::Anything;
    let it = Withheld {
        realm,
        what: "corp",
        url: asked.into(),
        dest: Some(""),
        holds: is_held,
        tells: tells != Embeds::Anything,
    };
    tell(vm, it);
    !is_held
}
/// Whether a page may be shown in a frame of one that takes care. It has to
/// take care itself, or it would be a way around, and it has to be lent if it
/// is of another site. The page around it hears of one that may not.
///
/// `next` is what the page itself takes in, and `asked` where the frame was
/// sent.
pub fn lets_in(
    vm: &mut Vm,
    around: NodeId,
    next: Embeds,
    head: &Head,
    (url, asked): (&str, &str),
) -> bool {
    let p = page(vm);
    let (holds, tells) = (crate::csp::embeds(p, around), told(p, around).tells);
    if holds == Embeds::Anything && tells == Embeds::Anything {
        return true;
    }
    let realm = p.realm_of_doc(around);
    let from = crate::asker::origin(p, realm);
    let came = crate::url::Url::parse(url, None);
    let came = came.filter(|u| matches!(&*u.scheme, "http" | "https"));
    let is_lent = came.is_none_or(|u| head.lends_to(&from, &u, true));
    let is_careful = next != Embeds::Anything;
    let (holds, tells) = (holds != Embeds::Anything, tells != Embeds::Anything);
    let it = |what, dest| Withheld {
        realm,
        what,
        url: asked.into(),
        dest,
        holds,
        tells,
    };
    if !is_lent {
        tell(vm, it("corp", Some("iframe")));
        if holds {
            return false;
        }
    }
    if !is_careful {
        tell(vm, it("navigation", None));
        return !holds;
    }
    true
}
/// The word that a header consists of, but for its parameters. Two such headers
/// are no answer at all.
pub fn said(headers: &[(String, String)], name: &str) -> Option<String> {
    let mut all = headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name));
    let first = all.next().filter(|_| all.next().is_none())?;
    word(&first.1).map(String::from)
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

#[cfg(test)]
mod tests {
    use super::{word, Embeds, Told};

    #[test]
    fn a_server_names_where_it_wants_to_hear_of_it_in_quotes() {
        let of = |held: &str, told: &str| {
            let headers = [
                (super::HOLDS.to_string(), held.to_string()),
                (super::TELLS.to_string(), told.to_string()),
            ];
            Told::read("https://a.example/", &headers)
        };
        let all = of("require-corp;report-to=\"a\"", "credentialless;report-to=b");
        assert_eq!(all.to.as_deref(), Some("a"));
        assert_eq!((all.tells, all.tells_to), (Embeds::Nameless, None));
        assert_eq!(of("unsafe-none", "\"require-corp\""), Told::default());
    }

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
}
