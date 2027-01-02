//! Links to a passage: `#:~:text=before-,begin,end,-after`.
//!
//! Searches give these for what they found. The words are looked for in the
//! text that the page shows, without a difference between capitals and small
//! letters, and any white space counts as one space. What names the passage is
//! for the browser alone: it is taken off an address before the page has it,
//! and kept here until the reader has been brought there.

use crate::page::{page, Page, Part};
use kobo_dom::tree::Data;
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;
use std::collections::{HashMap, HashSet};

const MARK: &str = ":~:";
/// So many bytes of text are looked through for one link. A page whose words
/// repeat without end would have the search take for ever otherwise.
const MOST: usize = 1 << 25;

/// A place in the page: a text, and how many units of 16 bits into it.
pub type Place = (NodeId, u32);

/// What the addresses of documents asked for beside what the page may know.
#[derive(Default)]
struct Asked {
    of: HashMap<NodeId, String>,
    /// Documents that want to be seen from their top when they come.
    from_top: HashSet<NodeId>,
}
impl Part for Asked {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|n, _| !gone(*n));
        self.from_top.retain(|n| !gone(*n));
    }
}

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
/// Remembers the passage that the address of a document asks for, in place of
/// any that it was asked for before, and gives the address without it.
pub fn take<'a>(p: &mut Page, doc: NodeId, url: &'a str) -> &'a str {
    let short = plain(url);
    if short.len() < url.len() {
        let asked = url[short.len() + MARK.len()..].to_string();
        p.part::<Asked>().of.insert(doc, asked);
    } else if p.part_ref::<Asked>().is_some() {
        p.part::<Asked>().of.remove(&doc);
    }
    short
}
/// What a server says of a document may keep the reader at the top of it.
pub fn heed(p: &mut Page, doc: NodeId, policy: Option<&str>) {
    let says = policy.is_some_and(|t| t.split(',').any(|t| t.trim() == "force-load-at-top"));
    if says {
        p.part::<Asked>().from_top.insert(doc);
    }
}
pub fn begins_at_top(p: &Page, doc: NodeId) -> bool {
    p.part_ref::<Asked>()
        .is_some_and(|a| a.from_top.contains(&doc))
}
/// While parsing, the first scroll can still find text later in the document.
/// With force-load-at-top only an explicit navigation can show the passage.
pub(super) fn waits_for_text(p: &Page, doc: NodeId) -> bool {
    let Some(a) = p.part_ref::<Asked>() else {
        return false;
    };
    !a.from_top.contains(&doc)
        && a.of
            .get(&doc)
            .is_some_and(|asked| asked.split('&').any(|s| s.starts_with("text=")))
}
/// The passage that a document has been asked for and that nobody has been
/// brought to so far. It is looked for once.
pub fn find(vm: &mut Vm, doc: NodeId) -> Option<(Place, Place)> {
    let p = page(vm);
    p.part_ref::<Asked>()?;
    let asked = p.part::<Asked>().of.remove(&doc)?;
    // Only what is meant to be read by people is looked through.
    let kind = p.dom.document(doc).map(|d| d.content_type.clone())?;
    if !matches!(&*kind, "text/html" | "text/plain" | "application/xhtml+xml") {
        return None;
    }
    let asked = asked.split('&').filter_map(|t| t.strip_prefix("text="));
    let mut asked = asked.filter_map(Passage::read).peekable();
    asked.peek()?;
    let text = Words::of(vm, doc)?;
    let mut left = MOST;
    let (from, to) = asked.find_map(|one| text.find(&one, &mut left))?;
    Some((
        text.place(page(vm), from, false)?,
        text.place(page(vm), to, true)?,
    ))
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
        if parts.len() > 1 {
            if let Some(t) = parts[0].strip_suffix('-') {
                out.before = clear(t);
                parts.remove(0);
            }
        }
        if parts.len() > 1 {
            if let Some(t) = parts[parts.len() - 1].strip_prefix('-') {
                out.after = clear(t);
                parts.pop();
            }
        }
        out.begin = clear(parts.first()?);
        out.end = parts.get(1).map(|t| clear(t)).unwrap_or_default();
        (!out.begin.is_empty() && parts.len() <= 2).then_some(out)
    }
}
/// The text that a page shows, in small letters, and where what is from each of
/// its nodes begins. Between two blocks there is the end of a line, which no
/// words go across.
struct Words {
    all: String,
    nodes: Vec<(usize, NodeId)>,
}
fn ends_blank(t: &str) -> bool {
    t.is_empty() || t.ends_with([' ', '\n'])
}
/// Adds a text in small letters, with one space for all white space.
fn put(t: &str, out: &mut String) {
    for c in t.chars() {
        if !c.is_whitespace() {
            out.extend(c.to_lowercase());
        } else if !ends_blank(out) {
            out.push(' ');
        }
    }
}
/// What holds text that is not read as part of the page around it.
fn is_apart(tag: &str) -> bool {
    matches!(
        tag,
        "audio"
            | "canvas"
            | "iframe"
            | "img"
            | "input"
            | "meter"
            | "noscript"
            | "object"
            | "progress"
            | "script"
            | "select"
            | "style"
            | "svg"
            | "template"
            | "textarea"
            | "video"
    )
}
/// Letters of scripts that are written without spaces, where a word may end
/// after any of them as far as can be told here.
fn is_unspaced(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0E00..=0x0EFF
            | 0x1000..=0x109F
            | 0x1780..=0x17FF
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x3FFFF
    )
}
/// Whether a word may begin or end at a place in a text.
fn is_edge(t: &str, at: usize) -> bool {
    let (mut back, mut on) = (t[..at].chars().rev(), t[at..].chars());
    let (Some(a), Some(b)) = (back.next(), on.next()) else {
        return true;
    };
    let is_in = |c: char| c.is_alphanumeric() || c == '_';
    if is_in(a) && is_in(b) {
        return is_unspaced(a) || is_unspaced(b);
    }
    // One of these between two letters, or two digits, belongs to the word.
    let joins = |a: Option<char>, sign: char, b: Option<char>| {
        let (Some(a), Some(b)) = (a, b) else {
            return false;
        };
        let both = |is: fn(char) -> bool| is(a) && is(b);
        match sign {
            '.' | '\'' | '\u{2018}' | '\u{2019}' | '\u{2024}' => {
                both(char::is_alphabetic) || both(char::is_numeric)
            }
            '\u{B7}' => both(char::is_alphabetic),
            ',' | ';' => both(char::is_numeric),
            _ => false,
        }
    };
    !joins(back.next(), a, Some(b)) && !joins(Some(a), b, on.next())
}

impl Words {
    fn of(vm: &mut Vm, doc: NodeId) -> Option<Words> {
        let body = page(vm).dom.body(doc)?;
        let mut out = Words {
            all: String::new(),
            nodes: Vec::new(),
        };
        // What the walk is in, with whether it is a block and is seen.
        let mut open = vec![(body, true, true)];
        let mut at = page(vm).dom.first(body);
        loop {
            let Some(n) = at else {
                let (up, is_block, _) = open.pop()?;
                if is_block {
                    out.end_line();
                }
                if open.is_empty() {
                    return Some(out);
                }
                at = page(vm).dom.next(up);
                continue;
            };
            let dom = &page(vm).dom;
            at = dom.next(n);
            let is_seen = open.last().is_none_or(|o| o.2);
            match &dom.node(n).data {
                Data::Text(t) if is_seen => {
                    let from = out.all.len();
                    put(&t.to_str(), &mut out.all);
                    if out.all.len() > from {
                        out.nodes.push((from, n));
                    }
                }
                Data::Element(e) => {
                    let is_out = is_apart(&e.name.local);
                    let is_break = &*e.name.local == "br";
                    let display = crate::css::value(vm, n, "display");
                    if &*display == "none" {
                        continue;
                    }
                    let along = ["inline", "ruby", "contents"];
                    let is_block = !along.iter().any(|a| display.starts_with(a));
                    if is_block {
                        out.end_line();
                    }
                    if is_out || is_break {
                        if is_break {
                            put(" ", &mut out.all);
                        }
                        if is_block {
                            out.end_line();
                        }
                        continue;
                    }
                    let is_seen = &*crate::css::value(vm, n, "visibility") == "visible";
                    open.push((n, is_block, is_seen));
                    at = page(vm).dom.first(n);
                }
                _ => {}
            }
        }
    }
    fn end_line(&mut self) {
        if !self.all.is_empty() && !self.all.ends_with('\n') {
            self.all.push('\n');
        }
    }
    /// Where some words come next. `left` is what may still be looked through.
    fn next(&self, words: &str, from: usize, edges: [bool; 2], left: &mut usize) -> Option<usize> {
        let mut from = from;
        loop {
            let i = self.all.get(from..)?.find(words);
            let went = i.unwrap_or(self.all.len() - from) + words.len();
            *left = left.checked_sub(went)?;
            let at = from + i?;
            if self.fits(at, at + words.len(), edges) {
                return Some(at);
            }
            from = self.after(at);
        }
    }
    fn fits(&self, from: usize, to: usize, [first, last]: [bool; 2]) -> bool {
        (!first || is_edge(&self.all, from)) && (!last || is_edge(&self.all, to))
    }
    /// The place after the letter at another.
    fn after(&self, at: usize) -> usize {
        let c = self.all[at..].chars().next();
        at + c.map_or(1, char::len_utf8)
    }
    /// The place where the text goes on behind white space.
    fn go_on(&self, at: usize) -> usize {
        self.all.len() - self.all[at..].trim_start().len()
    }
    /// The first passage like that. What stands in front of it begins with a
    /// word and what comes after it ends with one. The passage itself has to
    /// begin and end with a whole word wherever nothing is said of what is
    /// beside it.
    fn find(&self, p: &Passage, left: &mut usize) -> Option<(usize, usize)> {
        let is_whole = !p.end.is_empty() || p.after.is_empty();
        let mut look = 0;
        loop {
            let from = if p.before.is_empty() {
                let at = self.next(&p.begin, look, [true, is_whole], left)?;
                look = self.after(at);
                at
            } else {
                let at = self.next(&p.before, look, [true, false], left)?;
                look = self.after(at);
                let from = self.go_on(at + p.before.len());
                let to = from + p.begin.len();
                if !self.all[from..].starts_with(&p.begin)
                    || !self.fits(from, to, [false, is_whole])
                {
                    continue;
                }
                from
            };
            let mut to = from + p.begin.len();
            let mut look_on = to;
            loop {
                if !p.end.is_empty() {
                    // One that has no end here has none further down.
                    let edges = [true, p.after.is_empty()];
                    let at = self.next(&p.end, look_on, edges, left)?;
                    look_on = self.after(at);
                    to = at + p.end.len();
                }
                if p.after.is_empty() {
                    return Some((from, to));
                }
                let at = self.go_on(to);
                let is_there = self.all[at..].starts_with(&p.after);
                if is_there && self.fits(at, at + p.after.len(), [false, true]) {
                    return Some((from, to));
                }
                if p.end.is_empty() {
                    break;
                }
            }
        }
    }
    /// The place in the page of one in these words. With `behind` it is the one
    /// after the letter in front of it.
    fn place(&self, p: &Page, at: usize, behind: bool) -> Option<Place> {
        let at = if behind { at.checked_sub(1)? } else { at };
        let i = self.nodes.partition_point(|n| n.0 <= at).checked_sub(1)?;
        let (from, n) = self.nodes[i];
        let Data::Text(t) = &p.dom.node(n).data else {
            return None;
        };
        // The same steps as when the words were put together.
        let (mut now, mut units) = (from, 0);
        let mut is_blank = ends_blank(&self.all[..from]);
        for c in t.to_str().chars() {
            if !c.is_whitespace() {
                now += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                is_blank = false;
            } else if !is_blank {
                now += 1;
                is_blank = true;
            }
            let next = units + c.len_utf16() as u32;
            if now > at {
                return Some((n, if behind { next } else { units }));
            }
            units = next;
        }
        Some((n, units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options};

    fn read(html: &str) -> LivePage {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        p.read(html);
        p.end();
        p
    }
    fn found(p: &mut LivePage, asked: &str) -> Option<(Place, Place)> {
        let doc = p.page().doc();
        take(p.page(), doc, &format!("https://a.test/#x:~:text={asked}"));
        find(&mut p.vm, doc)
    }

    #[test]
    fn a_link_to_a_passage_finds_the_words_with_what_is_around_them() {
        let mut p = read(
            "<p id=a>One good day, and more.</p><p id=b>Another <b id=c>good\n day</b> of all.\
             </p><p id=d>Goodness</p>",
        );
        let mut at = |asked: &str| {
            let n = found(&mut p, asked)?.0 .0;
            let page = p.page();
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
        assert_eq!(at("more.%20another"), None);
        assert_eq!(at("more.-,another").as_deref(), Some("b"));
        assert_eq!(plain("https://a.test/#x:~:text=y"), "https://a.test/#x");
        assert_eq!(plain("https://a.test/a"), "https://a.test/a");
    }
    #[test]
    fn a_passage_is_told_by_where_it_begins_and_ends_in_its_texts() {
        let mut p = read("<p>  One   more <i>\u{c9}t\u{e9}</i> day</p>");
        let (from, to) = found(&mut p, "more%20%C3%A9t%C3%A9").unwrap();
        assert_eq!((from.1, to.1), (8, 3));
        assert_ne!(from.0, to.0);
    }
    #[test]
    fn only_whole_words_are_found_where_nothing_is_said_of_what_is_beside_them() {
        let mut p = read("<p>I won't say 3.5, he's jumped. z<i>z</i>z \u{5929}\u{6c17}</p>");
        let mut is_there = |asked: &str| found(&mut p, asked).is_some();
        for yes in ["he's", "jum,-ped", "ju-,mped", "3.5", "%E5%A4%A9"] {
            assert!(is_there(yes), "{yes}");
        }
        for no in ["he", "'t", "5", "3.", "z", "jum", "u-,mped", "jumped,-z"] {
            assert!(!is_there(no), "{no}");
        }
    }
    #[test]
    fn what_a_page_does_not_show_is_not_part_of_its_words() {
        let mut p = read(
            "<div>One <span style='display:none'>hidden</span> day \
             <span style='visibility:hidden'>or</span> two</div>",
        );
        assert!(found(&mut p, "one%20day%20two").is_some());
        assert!(found(&mut p, "hidden").is_none());
        assert!(found(&mut p, "or").is_none());
    }
}
