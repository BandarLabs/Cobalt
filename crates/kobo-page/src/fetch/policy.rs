//! Which address a request says it comes from.

use crate::page::page;
use crate::url::Url;
use kobo_dom::{local_name, Text};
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
pub fn of_header(value: &str) -> Option<&'static str> {
    value
        .split(',')
        .filter_map(|p| known(p.trim()))
        .filter(|p| !p.is_empty())
        .last()
}
/// The policy of the page itself: the server's, or that of the last
/// `<meta name=referrer>`.
pub fn of_page(vm: &mut Vm) -> &'static str {
    in_page(page(vm))
}
pub fn in_page(p: &crate::page::Page) -> &'static str {
    let mut policy = p
        .options
        .headers
        .iter()
        .filter(|h| h.0.eq_ignore_ascii_case("referrer-policy"))
        .filter_map(|h| of_header(&h.1))
        .last()
        .unwrap_or("");
    let Some(head) = p.dom.root_child(p.doc(), &local_name!("head")) else {
        return policy;
    };
    for n in p.dom.descendants(head) {
        if !p.dom.is_html(n, &local_name!("meta")) {
            continue;
        }
        let name = p.dom.attr(n, &local_name!("name")).map(Text::to_str);
        if !name.is_some_and(|n| n.eq_ignore_ascii_case("referrer")) {
            continue;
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
            policy = own;
        }
    }
    policy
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
