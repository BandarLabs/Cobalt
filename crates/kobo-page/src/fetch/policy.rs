//! Which address a request says it comes from.

use crate::page::{page, Page};
use crate::url::Url;
use kobo_dom::{local_name, LocalName, NodeId, Text};
use kobo_js::Vm;

pub const NAMES: &[&str] = &[
    "",
    "no-referrer",
    "no-referrer-when-downgrade",
    "same-origin",
    "origin",
    "strict-origin",
    "origin-when-cross-origin",
    "strict-origin-when-cross-origin",
    "unsafe-url",
];
const USUAL: &str = "strict-origin-when-cross-origin";

pub fn known(s: &str) -> Option<&'static str> {
    NAMES.iter().copied().find(|n| s.eq_ignore_ascii_case(n))
}
/// The last policy in a `Referrer-Policy` header that is known here.
fn of_header(value: &str) -> Option<&'static str> {
    value
        .split(',')
        .filter_map(|p| known(p.trim()))
        .filter(|p| !p.is_empty())
        .last()
}
/// What the headers of an answer say, if they say anything. They are one list,
/// and one with something in it that cannot be a name is none at all.
pub fn of_answer(headers: &[(String, String)]) -> Option<&'static str> {
    let ours = headers.iter();
    let ours = ours.filter(|h| h.0.eq_ignore_ascii_case("referrer-policy"));
    let mut last = None;
    for (_, value) in ours {
        let is_name = |b: u8| b.is_ascii_alphabetic() || b == b'-';
        if !value.split(',').all(|p| p.trim().bytes().all(is_name)) {
            return None;
        }
        last = of_header(value).or(last);
    }
    last
}
/// Whether a server is not told by a policy where something comes from that it
/// is sent. `from` is the origin and whether that is a safe one.
pub fn hides_origin(policy: &str, (from, is_safe): (&str, bool), to: &Url) -> bool {
    match policy {
        "no-referrer" => true,
        "same-origin" => to.origin() != from,
        "origin" | "origin-when-cross-origin" | "unsafe-url" => false,
        _ => is_safe && !super::load::is_trustworthy(to),
    }
}
/// The policy of the running window's page.
pub fn of_page(vm: &mut Vm) -> &'static str {
    let p = page(vm);
    p.document.map_or("", |doc| of_doc(p, doc))
}
/// The policy of a document: what its server says, or the last
/// `<meta name=referrer>`. Empty when nobody says anything.
pub fn of_doc(p: &Page, doc: NodeId) -> &'static str {
    crate::csp::told_policy(p, doc)
}
/// What an element says for the one address that it names.
pub fn of_element(p: &Page, n: NodeId) -> &'static str {
    let own = p.dom.attr(n, &LocalName::from("referrerpolicy"));
    own.and_then(|own| crate::reflect::REFERRER.say(Some(own)))
        .unwrap_or("")
}
/// A `<meta>` came into the page, or says something else now.
pub fn meta(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let name = p.dom.attr(n, &local_name!("name"));
    if !name.is_some_and(|t| t.eq_ignore_case("referrer")) {
        return;
    }
    let doc = p.dom.node(n).doc;
    if p.dom.root(n) != doc {
        return;
    }
    let content = p.dom.attr(n, &local_name!("content")).map(Text::to_str);
    let content = content.unwrap_or_default().to_ascii_lowercase();
    let own = match &*content {
        "never" => "no-referrer",
        "default" => USUAL,
        "always" => "unsafe-url",
        "origin-when-crossorigin" => "origin-when-cross-origin",
        c => known(c).unwrap_or(""),
    };
    if !own.is_empty() {
        crate::csp::set_told_policy(p, doc, own);
    }
}
fn is_safe(u: &Url) -> bool {
    super::load::is_trustworthy(u)
}
/// The value of the `Referer` header for a request to `to`.
pub fn referrer(policy: &str, from: &str, to: &Url) -> Option<String> {
    let mut from = Url::parse(from, None)?;
    if !matches!(&*from.scheme, "http" | "https") {
        return None;
    }
    from.username.clear();
    from.password.clear();
    from.fragment = None;
    let origin = format!("{}/", from.origin());
    let mut whole = from.href();
    if whole.len() > 4096 {
        whole.clone_from(&origin);
    }
    let same = from.origin() == to.origin();
    let down = is_safe(&from) && !is_safe(to);
    match if policy.is_empty() { USUAL } else { policy } {
        "no-referrer" => None,
        "no-referrer-when-downgrade" => (!down).then_some(whole),
        "same-origin" => same.then_some(whole),
        "origin" => Some(origin),
        "strict-origin" => (!down).then_some(origin),
        "origin-when-cross-origin" => Some(if same { whole } else { origin }),
        "unsafe-url" => Some(whole),
        _ if same => Some(whole),
        _ => (!down).then_some(origin),
    }
}
