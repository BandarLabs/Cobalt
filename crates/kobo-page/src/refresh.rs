//! `<meta http-equiv=refresh>`: a page that goes elsewhere, or loads itself
//! again, after a while.

use crate::page::{page, Part};
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Res, Value, Vm};
use std::any::Any;

/// Where the page is to go and after how long. The first one counts.
#[derive(Default)]
pub struct Refresh {
    to: Option<(f64, String)>,
    loaded: bool,
}
impl Part for Refresh {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The seconds and the address in `content`, which may be empty.
fn parse(s: &str) -> Option<(f64, String)> {
    let space = |c: char| c.is_ascii_whitespace();
    let s = s.trim_start_matches(space);
    let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (time, rest) = s.split_at(digits);
    if time.is_empty() && !rest.starts_with('.') {
        return None;
    }
    let time = if time.is_empty() {
        0.0
    } else {
        time.parse().ok()?
    };
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    if rest.is_empty() {
        return Some((time, String::new()));
    }
    if !rest.starts_with(|c| space(c) || c == ';' || c == ',') {
        return None;
    }
    let rest = rest.trim_start_matches(space);
    let rest = rest.strip_prefix([';', ',']).unwrap_or(rest);
    let mut rest = rest.trim_start_matches(space);
    let named = rest
        .get(..3)
        .filter(|w| w.eq_ignore_ascii_case("url"))
        .and_then(|_| rest[3..].trim_start_matches(space).strip_prefix('='));
    if let Some(after) = named {
        rest = after.trim_start_matches(space);
    }
    if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        rest = &rest[1..];
        rest = rest.split(quote).next().unwrap_or("");
    }
    Some((time, rest.to_string()))
}

/// What the server has said about it.
fn header(vm: &mut Vm) -> Option<String> {
    let p = page(vm);
    match crate::frame::frame_at(p, p.realm) {
        Some(n) => crate::frame::refresh_of(p, n),
        None => p.options.header("refresh").map(str::to_string),
    }
}
/// A `meta` came into the page.
pub fn meta(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    let doc = p.doc();
    let says = p.dom.attr(n, &local_name!("http-equiv"));
    let ours =
        p.dom.root(n) == doc && says.is_some_and(|v| v.to_str().eq_ignore_ascii_case("refresh"));
    let content = p.dom.attr(n, &local_name!("content"));
    let Some(content) = content.filter(|_| ours).cloned() else {
        return Ok(());
    };
    if header(vm).is_some_and(|h| parse(&h).is_some()) {
        // The server has said it before the page could.
        return Ok(());
    }
    let first = page(vm).part::<Refresh>().to.is_none();
    note(vm, n, &content.to_str());
    let r = page(vm).part::<Refresh>();
    if first && r.loaded {
        start(vm);
    }
    Ok(())
}
/// Keeps what a `meta` or the server says, unless something was said before.
fn note(vm: &mut Vm, near: NodeId, says: &str) {
    let Some((time, to)) = parse(says) else {
        return;
    };
    let to = Text::from(to.as_str());
    let url = if to.is_empty() {
        Some(crate::handler::page_url(vm))
    } else {
        crate::html::address(vm, near, &to)
    };
    // An address with a script in it would run without anybody asking.
    let Some(url) = url.filter(|u| !u.starts_with("javascript:")) else {
        return;
    };
    let r = page(vm).part::<Refresh>();
    if r.to.is_none() {
        r.to = Some((time, url));
    }
}
/// The page has loaded, which is when the time begins.
pub fn loaded(vm: &mut Vm) {
    page(vm).part::<Refresh>().loaded = true;
    let doc = page(vm).doc();
    if let Some(says) = header(vm) {
        note(vm, doc, &says);
    }
    start(vm);
}
fn start(vm: &mut Vm) {
    let Some((time, _)) = page(vm).part::<Refresh>().to else {
        return;
    };
    crate::task::after(vm, time * 1000.0, go, Value::UNDEFINED);
}
fn go(vm: &mut Vm, _: Value) -> Res<()> {
    let Some((_, url)) = page(vm).part::<Refresh>().to.clone() else {
        return Ok(());
    };
    let own = vm.realm();
    // The same page once more. What the whole page asks for goes to the program
    // as any other address, which says how often a page may do so by itself.
    if own != crate::windows::MAIN && url == crate::handler::page_url(vm) {
        // The frame itself sent the refresh, so its document supplies the
        // referrer and decides how much of it may be sent.
        return crate::location::reload_from(vm, Some(own));
    }
    crate::location::navigate(vm, &url, true, own)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn a_refresh_says_when_and_where() {
        let gives = |s, time, to: &str| assert_eq!(parse(s), Some((time, to.into())), "{s}");
        gives("5", 5.0, "");
        gives("1; url=a", 1.0, "a");
        gives(" 1 , URL = 'a b'c", 1.0, "a b");
        gives("1.9 a", 1.0, "a");
        gives(".5;url=\"a'b", 0.0, "a'b");
        gives("1; urla", 1.0, "urla");
        for bad in ["", "a", "-1", "1a", ";a"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
