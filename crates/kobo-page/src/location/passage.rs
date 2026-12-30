//! Links to a passage: `#:~:text=before-,begin,end,-after`.
//!
//! Searches give these for what they found. The words are looked for in the
//! text of the page without a difference between capitals and small letters,
//! and any white space counts as one space.

use crate::page::Page;
use kobo_dom::tree::Data;
use kobo_dom::NodeId;

const MARK: &str = ":~:";

/// The address without what only names a passage.
pub fn plain(url: &str) -> &str {
    match url.split_once('#') {
        Some((_, name)) => match name.find(MARK) {
            Some(i) => &url[..url.len() - name.len() + i],
            None => url,
        },
        None => url,
    }
}
/// The element in which the first passage begins that an address asks for.
pub fn find(p: &Page, url: &str) -> Option<NodeId> {
    let asked = url.split_once('#')?.1.split_once(MARK)?.1;
    let mut text: Option<Text> = None;
    for one in asked.split('&') {
        let Some(one) = one.strip_prefix("text=") else {
            continue;
        };
        if text.is_none() {
            text = Some(Text::of(p)?);
        }
        let found = text.as_ref().and_then(|t| t.find(&Passage::read(one)?));
        if found.is_some() {
            return found;
        }
    }
    None
}
#[derive(Default, Debug, PartialEq)]
struct Passage {
    before: String,
    begin: String,
    end: String,
    after: String,
}
impl Passage {
    fn read(t: &str) -> Option<Passage> {
        let mut out = Passage::default();
        let mut parts: Vec<&str> = t.split(',').collect();
        let clear = |t: &str| {
            let t = crate::url::percent_decode(t.as_bytes());
            let mut out = String::new();
            put(&String::from_utf8_lossy(&t), &mut out);
            out.trim().to_string()
        };
        if parts.len() > 1 && parts[0].ends_with('-') {
            out.before = clear(parts.remove(0).trim_end_matches('-'));
        }
        if parts.len() > 1 && parts[parts.len() - 1].starts_with('-') {
            out.after = clear(parts.pop()?.trim_start_matches('-'));
        }
        out.begin = clear(parts.first()?);
        out.end = parts.get(1).map(|t| clear(t)).unwrap_or_default();
        (!out.begin.is_empty()).then_some(out)
    }
}
/// All text of a page, and where what is from each of its nodes begins.
struct Text {
    all: String,
    nodes: Vec<(usize, NodeId)>,
}
/// Adds a text in small letters, with one space for all white space.
fn put(t: &str, out: &mut String) {
    for c in t.chars() {
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.extend(c.to_lowercase());
        }
    }
}
impl Text {
    fn of(p: &Page) -> Option<Text> {
        let dom = &p.dom;
        let body = dom.body(p.document?)?;
        let mut out = Text {
            all: String::new(),
            nodes: Vec::new(),
        };
        let mut at = dom.following(body, body);
        while let Some(n) = at {
            match &dom.node(n).data {
                Data::Text(t) => {
                    let from = out.all.len();
                    put(&t.to_str(), &mut out.all);
                    if out.all.len() > from {
                        out.nodes.push((from, n));
                    }
                }
                Data::Element(e) => {
                    let tag = &*e.name.local;
                    if matches!(tag, "script" | "style" | "noscript" | "template") {
                        at = dom.after(n, body);
                        continue;
                    }
                    // Words of different blocks are different words.
                    const ALONG: &[&str] = &[
                        "a", "abbr", "b", "bdi", "bdo", "cite", "code", "em", "font", "i", "kbd",
                        "mark", "q", "s", "small", "span", "strong", "sub", "sup", "u", "var",
                        "wbr",
                    ];
                    if !ALONG.contains(&tag) {
                        put(" ", &mut out.all);
                    }
                }
                _ => {}
            }
            at = dom.following(n, body);
        }
        Some(out)
    }
    fn find(&self, p: &Passage) -> Option<NodeId> {
        let mut from = 0;
        while let Some(i) = self.all.get(from..)?.find(&p.begin) {
            let at = from + i;
            from = at + p.begin.len();
            let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
            let is_word = edge(self.all[..at].chars().next_back());
            let before = self.all[..at].trim_end().ends_with(&p.before);
            if !is_word || !before {
                continue;
            }
            let rest = &self.all[from..];
            let end = match p.end.is_empty() {
                true => Some(0),
                false => rest.find(&p.end).map(|i| i + p.end.len()),
            };
            // One that has no end here has none further down.
            let rest = &rest[end?..];
            if edge(rest.chars().next()) && rest.trim_start().starts_with(&p.after) {
                let i = self.nodes.partition_point(|n| n.0 <= at);
                return Some(self.nodes[i.checked_sub(1)?].1);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options};

    #[test]
    fn a_link_to_a_passage_finds_the_words_with_what_is_around_them() {
        let mut p = LivePage::new(
            "https://a.test/",
            Options::default(),
            Box::new(crate::net::Offline::new()),
        );
        p.read(
            "<p id=a>One good day, and more.</p><p id=b>Another <b id=c>good\n day</b> of all.\
             </p><p id=d>Goodness</p>",
        );
        p.end();
        let page = crate::page::page(&mut p.vm);
        let at = |asked: &str| {
            let n = find(page, &format!("https://a.test/#x:~:text={asked}"))?;
            let up = page.dom.parent(n)?;
            let id = page.dom.element(up)?.attrs.iter().next()?;
            Some(id.value.to_str().to_string())
        };
        assert_eq!(at("good%20day").as_deref(), Some("a"));
        assert_eq!(at("another-,Good%20Day").as_deref(), Some("c"));
        assert_eq!(at("good%20day,-of").as_deref(), Some("c"));
        assert_eq!(at("another,all").as_deref(), Some("b"));
        assert_eq!(at("good%20da"), None);
        assert_eq!(at("good,nothing"), None);
        assert_eq!(plain("https://a.test/#x:~:text=y"), "https://a.test/#x");
        assert_eq!(plain("https://a.test/a"), "https://a.test/a");
    }
}
