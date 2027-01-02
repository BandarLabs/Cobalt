//! Looks through the text of a page as it arrives, so that the sheets and
//! scripts nothing can go on without are asked for before the parser comes to
//! them. It stops at every script, and without this the next one would be asked
//! for only when the one before has run, each a way to the server and back.

use crate::css::sheets;
use crate::net::Rank;
use crate::page::{page, Part};
use kobo_dom::Text;
use kobo_js::Vm;
use std::any::Any;
use std::borrow::Cow;

/// So many files of a page are asked for ahead of the parser. Large shops have
/// more than fifty sheets, and scripts that can wait take the turn of those
/// nobody has asked for.
const MOST: usize = 96;
/// A tag that is longer has a file in it, and is no longer worth waiting for.
const TAG: usize = 64 * 1024;

#[derive(Default)]
pub struct Ahead {
    /// Text that ends within a tag.
    rest: String,
    /// What is in here is no markup, up to this.
    until: Option<&'static str>,
    base: Option<String>,
    in_body: bool,
    asked: usize,
}
impl Part for Ahead {
    fn weigh(&self) -> usize {
        self.rest.len()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// What is in these elements is text to the parser, or is not used for now.
const TEXT: &[(&str, &str)] = &[
    ("iframe", "</iframe"),
    ("noembed", "</noembed"),
    ("noframes", "</noframes"),
    ("noscript", "</noscript"),
    ("script", "</script"),
    ("style", "</style"),
    ("template", "</template"),
    ("textarea", "</textarea"),
    ("title", "</title"),
    ("xmp", "</xmp"),
];

struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
    /// Where it ends in the text.
    end: usize,
}
impl Tag<'_> {
    fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
    fn get(&self, name: &str) -> Option<String> {
        let mut all = self.attrs.iter();
        let found = all.find(|a| a.0.eq_ignore_ascii_case(name))?;
        Some(found.1.replace("&amp;", "&"))
    }
}
/// Reads the tag at the start of `t`, or nothing when it does not end there.
fn tag(t: &str) -> Option<Tag<'_>> {
    let b = t.as_bytes();
    let is_space = |c: u8| c.is_ascii_whitespace();
    let to = |from: usize, ends: &dyn Fn(u8) -> bool| {
        let rest = b.get(from..)?;
        Some(from + rest.iter().position(|c| ends(*c))?)
    };
    let mut at = to(1, &|c| is_space(c) || c == b'/' || c == b'>')?;
    let mut tag = Tag {
        name: &t[1..at],
        attrs: Vec::new(),
        end: 0,
    };
    loop {
        at = to(at, &|c| !is_space(c) && c != b'/')?;
        if b[at] == b'>' {
            tag.end = at + 1;
            return Some(tag);
        }
        // An attribute may begin with the sign that ends others.
        let end = to(at + 1, &|c| is_space(c) || matches!(c, b'/' | b'>' | b'='))?;
        let name = &t[at..end];
        at = to(end, &|c| !is_space(c))?;
        if b[at] != b'=' {
            tag.attrs.push((name, ""));
            continue;
        }
        at = to(at + 1, &|c| !is_space(c))?;
        let value = match b[at] {
            q @ (b'"' | b'\'') => {
                let from = at + 1;
                let end = to(from, &|c| c == q)?;
                at = end + 1;
                &t[from..end]
            }
            _ => {
                let from = at;
                at = to(from, &|c| is_space(c) || c == b'>')?;
                &t[from..at]
            }
        };
        tag.attrs.push((name, value));
    }
}
fn find_end(t: &str, end: &str) -> Option<usize> {
    let first = end.as_bytes()[0] as char;
    let mut at = 0;
    while let Some(i) = t[at..].find(first) {
        at += i;
        let there = t.as_bytes().get(at..at + end.len())?;
        if there.eq_ignore_ascii_case(end.as_bytes()) {
            return Some(at);
        }
        at += 1;
    }
    None
}

enum Wanted {
    /// `across` is what `crossorigin` says.
    Sheet {
        url: String,
        across: Option<String>,
    },
    Script {
        url: String,
        across: Option<String>,
    },
}
impl Ahead {
    fn look(&mut self, text: &str) -> Vec<(Wanted, Option<String>, bool)> {
        let kept = std::mem::take(&mut self.rest);
        let t: Cow<str> = match kept.is_empty() {
            true => text.into(),
            false => (kept + text).into(),
        };
        let mut found = Vec::new();
        let mut at = 0;
        loop {
            if let Some(end) = self.until {
                let Some(i) = find_end(&t[at..], end) else {
                    // The end itself may have come in part.
                    at = at.max(t.len().saturating_sub(end.len()));
                    while !t.is_char_boundary(at) {
                        at += 1;
                    }
                    break;
                };
                at += i;
                self.until = None;
            }
            let Some(i) = t[at..].find('<') else {
                return found;
            };
            at += i;
            let rest = &t[at..];
            if rest.len() < 4 {
                break;
            }
            if rest.starts_with("<!--") {
                // Two of its signs may be those of its end.
                at += 2;
                self.until = Some("-->");
                continue;
            }
            if !rest.as_bytes()[1].is_ascii_alphabetic() {
                at += 1;
                continue;
            }
            let Some(tag) = tag(rest) else { break };
            at += tag.end;
            let is_text = TEXT.iter().find(|x| tag.is(x.0));
            self.until = is_text.map(|x| x.1);
            if tag.is("body") {
                self.in_body = true;
            } else if tag.is("base") && self.base.is_none() {
                self.base = tag.get("href");
            }
            let wanted = match tag.name.len() {
                4 if tag.is("link") => sheet(&tag),
                6 if tag.is("script") => script(&tag),
                _ => None,
            };
            found.extend(wanted.map(|(w, media)| (w, media, self.in_body)));
            if tag.is("style") && is_css(&tag) {
                let own = tag.get("media").unwrap_or_default();
                for (url, media) in imports(&t[at..]) {
                    let across = None;
                    let sheet = Wanted::Sheet { url, across };
                    // Both have to fit, and hardly ever does a page say both.
                    let media = if media.is_empty() { own.clone() } else { media };
                    found.push((sheet, Some(media), self.in_body));
                }
            }
        }
        if t.len() - at <= TAG {
            self.rest = t[at..].to_string();
        }
        found
    }
}
fn is_css(t: &Tag) -> bool {
    let kind = t.get("type").unwrap_or_default();
    kind.is_empty() || kind.eq_ignore_ascii_case("text/css")
}
/// The sheets that the text of a `style` begins with, and the media they are
/// for, as far as that has come. Only what stands before all else counts.
fn imports(text: &str) -> Vec<(String, String)> {
    let end = find_end(text, "</style").unwrap_or(text.len());
    let is_whole = end < text.len();
    let mut rest = &text[..end];
    let mut out = Vec::new();
    while out.len() < IMPORTS {
        rest = rest.trim_start();
        if let Some(more) = rest.strip_prefix("/*") {
            let Some(end) = more.find("*/") else { break };
            rest = &more[end + 2..];
            continue;
        }
        let begins = |word: &str| {
            let there = rest.as_bytes().get(..word.len());
            there.is_some_and(|there| there.eq_ignore_ascii_case(word.as_bytes()))
        };
        let is_import = begins("@import");
        if !is_import && !begins("@charset") && !begins("@layer") {
            break;
        }
        let Some((address, after)) = is_import.then(|| address(&rest[7..])).flatten() else {
            // A layer with something in it ends what may stand in front.
            match rest.find([';', '{']) {
                Some(at) if rest.as_bytes()[at] == b';' => rest = &rest[at + 1..],
                _ => break,
            }
            continue;
        };
        let (says, more) = match after.find(';') {
            Some(at) => (&after[..at], &after[at + 1..]),
            None if is_whole => (after, ""),
            None => break,
        };
        // In which layer it goes does not matter, and what it needs to be
        // understood here is seen when the page comes to it.
        let small = says.trim().to_ascii_lowercase();
        if !small.contains("layer") && !small.contains("supports") {
            out.push((address, small));
        }
        rest = more;
    }
    out
}
const IMPORTS: usize = 16;
/// The address after an `@import`, and what stands behind it.
fn address(t: &str) -> Option<(String, &str)> {
    let t = t.trim_start();
    let inner = match t.get(..4).is_some_and(|x| x.eq_ignore_ascii_case("url(")) {
        true => t[4..].trim_start(),
        false => t,
    };
    let is_bare = !inner.starts_with(['"', '\'']);
    let (url, rest) = match inner.chars().next()? {
        q @ ('"' | '\'') => inner[1..].split_once(q)?,
        _ if inner.len() < t.len() => inner.split_once(')')?,
        _ => return None,
    };
    let is_closed = is_bare || inner.len() == t.len();
    let rest = match is_closed {
        true => rest,
        false => rest.trim_start().strip_prefix(')')?,
    };
    // One with signs that stand for others is left to those who know them all.
    (!url.contains('\\')).then(|| (url.trim().to_string(), rest))
}
fn sheet(t: &Tag) -> Option<(Wanted, Option<String>)> {
    let rel = t.get("rel")?.to_ascii_lowercase();
    let has = |w: &str| rel.split_ascii_whitespace().any(|x| x == w);
    if !has("stylesheet") || has("alternate") || !is_css(t) || t.get("disabled").is_some() {
        return None;
    }
    let sheet = Wanted::Sheet {
        url: t.get("href").filter(|h| !h.is_empty())?,
        across: t.get("crossorigin"),
    };
    Some((sheet, Some(t.get("media").unwrap_or_default())))
}
fn script(t: &Tag) -> Option<(Wanted, Option<String>)> {
    let waits = ["async", "defer", "nomodule", "for", "event"];
    if waits.iter().any(|a| t.get(a).is_some()) {
        return None;
    }
    let word = |name: &str| t.get(name).map(Text::from);
    if !crate::script::is_classic(word("type"), word("language")) {
        return None;
    }
    let script = Wanted::Script {
        url: t.get("src").filter(|h| !h.is_empty())?,
        across: t.get("crossorigin"),
    };
    Some((script, None))
}

/// Looks through what has come of the page's own document.
pub fn look(vm: &mut Vm, text: &str) {
    let p = page(vm);
    let doc = p.doc();
    if !(p.options.early || p.options.preloads) || !p.scripting || !p.dom.is_html_doc(doc) {
        return;
    }
    if p.part::<Ahead>().asked >= MOST {
        return;
    }
    let mut ahead = std::mem::take(p.part::<Ahead>());
    for (wanted, media, in_body) in ahead.look(text) {
        if ahead.asked >= MOST {
            break;
        }
        let mut base = crate::document::base_url(vm, doc);
        if let Some(b) = &ahead.base {
            base = crate::url::resolve(&base, b).unwrap_or(base);
        }
        let (Wanted::Sheet { url, .. } | Wanted::Script { url, .. }) = &wanted;
        let Some(url) = crate::url::resolve(&base, url).filter(|u| u.starts_with("http")) else {
            continue;
        };
        if media.is_some_and(|m| !sheets::is_for_screen(vm, &m)) {
            continue;
        }
        let what = match wanted {
            Wanted::Sheet { .. } => crate::csp::What::Sheet,
            Wanted::Script { .. } => crate::csp::What::Script,
        };
        if !crate::csp::is_worth_asking(vm, what, &url) {
            continue;
        }
        let mut request = match &wanted {
            Wanted::Sheet { across, .. } => sheets::request(&url, across.as_deref()),
            Wanted::Script { across, .. } => crate::script::request(&url, across.as_deref()),
        };
        // Scripts further down stand mostly below what is seen first.
        let is_late = in_body && matches!(wanted, Wanted::Script { .. });
        request.rank = if is_late { Rank::Usual } else { Rank::First };
        let request = page(vm).sign(request);
        page(vm).wire.borrow_mut().start_ahead(request);
        ahead.asked += 1;
    }
    *page(vm).part::<Ahead>() = ahead;
}
/// The document has been read, so nobody comes for what is left.
pub fn end(vm: &mut Vm) {
    page(vm).wire.borrow_mut().drop_ahead();
}

#[cfg(test)]
mod tests;
