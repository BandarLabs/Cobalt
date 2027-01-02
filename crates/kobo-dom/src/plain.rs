//! Pieces of markup of the plainest kind, read without the whole parser.
//!
//! Pages that make themselves give their elements a few tags at a time, again
//! and again, and nearly always as tidy as a program writes them: each element
//! is closed where it ends and nothing stands where the parser would have to
//! move it. For those the parser would do the same as is done here, but ten
//! times as much work on the way. Whatever is not surely of that kind is left
//! to it: the markup is looked through first, and nothing is made before all
//! of it is known.

use crate::text::Text;
use crate::tree::{html_name, plain_name, Attribute, Change, Dom, NodeId};
use html5ever::{ns, LocalName};
use std::borrow::Cow;

/// Longer ones are read a piece at a time, so that they can be broken off.
const LONGEST: usize = 256 << 10;
/// The parser stops elements from being read into one another further down.
const DEEPEST: usize = 200;

enum Step<'a> {
    Open {
        name: Cow<'a, str>,
        /// How many of the attributes are its own.
        attrs: usize,
        /// Nothing can be in it.
        is_void: bool,
    },
    Text(Cow<'a, str>),
    Close,
}
struct Steps<'a> {
    depth: usize,
    steps: Vec<Step<'a>>,
    attrs: Vec<(Cow<'a, str>, Cow<'a, str>)>,
}

/// What opens a paragraph's end without a word where one is open.
fn ends_a_paragraph(name: &str) -> bool {
    matches!(
        name,
        "article"
            | "aside"
            | "blockquote"
            | "div"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "section"
            | "ul"
    )
}
fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}
fn is_within_text(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "b"
            | "button"
            | "cite"
            | "code"
            | "em"
            | "i"
            | "kbd"
            | "label"
            | "small"
            | "span"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "u"
    )
}
fn is_void(name: &str) -> bool {
    matches!(name, "br" | "hr" | "img" | "input" | "wbr")
}
/// Elements that change nothing about how their contents are read.
fn is_plain_place(name: &str) -> bool {
    is_within_text(name) || (ends_a_paragraph(name) && name != "hr") || name == "body"
}

/// Whether an element may begin where these are open, with nothing of them
/// ending for it.
fn may_begin(name: &str, open: &[Cow<str>]) -> bool {
    let has = |what: &str| open.iter().any(|o| o == what);
    if ends_a_paragraph(name) && has("p") {
        return false;
    }
    match name {
        "a" | "button" => !has(name),
        "li" => {
            // One ends the last, as far as the list that both are in.
            let mut out = open.iter().rev();
            let last = out.find(|o| *o == "li" || *o == "ul" || *o == "ol");
            last.is_none_or(|o| o != "li")
        }
        _ if is_heading(name) => !open.last().is_some_and(|o| is_heading(o)),
        _ => true,
    }
}

/// Puts in what stands for a character that means something in markup.
fn spelled(t: &str) -> Option<Cow<'_, str>> {
    if !t.contains('&') {
        return Some(Cow::Borrowed(t));
    }
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let (c, long) = [
            ("amp;", '&'),
            ("lt;", '<'),
            ("gt;", '>'),
            ("quot;", '"'),
            ("nbsp;", '\u{a0}'),
            ("#39;", '\''),
            ("#x27;", '\''),
        ]
        .iter()
        .find(|e| rest.starts_with(e.0))
        .map(|e| (e.1, e.0.len()))?;
        out.push(c);
        rest = &rest[long..];
    }
    out.push_str(rest);
    Some(Cow::Owned(out))
}
fn small(name: &str) -> Cow<'_, str> {
    match name.bytes().any(|b| b.is_ascii_uppercase()) {
        true => Cow::Owned(name.to_ascii_lowercase()),
        false => Cow::Borrowed(name),
    }
}
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\t' | 0x0c)
}

/// Looks through the markup. `None` if it is not plain.
fn look_through(t: &str) -> Option<Steps<'_>> {
    let b = t.as_bytes();
    if b.len() > LONGEST || b.contains(&0) || b.contains(&b'\r') {
        return None;
    }
    let mut out = Steps {
        depth: 0,
        // Reserve for short repeated fragments, without committing memory
        // proportional to an unvalidated string or a single long text node.
        steps: Vec::with_capacity((b.len() / 12).min(128)),
        attrs: Vec::with_capacity((b.len() / 32).min(64)),
    };
    let mut open: Vec<Cow<str>> = Vec::new();
    let mut at = 0;
    while at < b.len() {
        if b[at] != b'<' {
            let end = t[at..].find('<').map_or(b.len(), |n| at + n);
            out.steps.push(Step::Text(spelled(&t[at..end])?));
            at = end;
            continue;
        }
        let ends = b.get(at + 1) == Some(&b'/');
        let from = at + 1 + usize::from(ends);
        let long = b[from..].iter().take_while(|b| b.is_ascii_alphanumeric());
        let long = long.count();
        if !b.get(from).is_some_and(u8::is_ascii_alphabetic) {
            return None;
        }
        let name = &t[from..from + long];
        at = from + long;
        if ends {
            if b.get(at) != Some(&b'>') || !open.pop()?.eq_ignore_ascii_case(name) {
                return None;
            }
            out.steps.push(Step::Close);
            at += 1;
            continue;
        }
        let name = small(name);
        let is_void = is_void(&name);
        let is_known = is_void || (is_plain_place(&name) && name != "body");
        if !is_known || open.len() >= DEEPEST || !may_begin(&name, &open) {
            return None;
        }
        let first = out.attrs.len();
        loop {
            let gap = b[at..].iter().take_while(|b| is_space(**b)).count();
            at += gap;
            match b.get(at)? {
                b'>' => {
                    at += 1;
                    break;
                }
                b'/' if is_void && b.get(at + 1) == Some(&b'>') => {
                    at += 2;
                    break;
                }
                _ if gap == 0 => return None,
                _ => {}
            }
            let is_part = |b: &&u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':');
            let long = b[at..].iter().take_while(is_part).count();
            let name = small(&t[at..at + long]);
            let is_known = |a: &(Cow<str>, Cow<str>)| a.0 == name;
            if long == 0
                || matches!(&*name, "is" | "customelementregistry" | "xmlns")
                || out.attrs[first..].iter().any(is_known)
            {
                return None;
            }
            at += long;
            let mut value = Cow::Borrowed("");
            if b.get(at) == Some(&b'=') {
                at += 1;
                let quote = *b.get(at)?;
                let (from, end) = if matches!(quote, b'"' | b'\'') {
                    let from = at + 1;
                    (from, from + b[from..].iter().position(|b| *b == quote)?)
                } else {
                    let is_part =
                        |b: &&u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
                    (at, at + b[at..].iter().take_while(is_part).count())
                };
                // One without quotes goes on over all but a gap and the end.
                let is_whole =
                    from != at || matches!(b.get(end), Some(c) if is_space(*c) || *c == b'>');
                if end == at || !is_whole {
                    return None;
                }
                value = spelled(&t[from..end])?;
                at = end + usize::from(from != at);
            }
            out.attrs.push((name, value));
        }
        out.steps.push(Step::Open {
            name: name.clone(),
            attrs: out.attrs.len() - first,
            is_void,
        });
        if !is_void {
            open.push(name);
            out.depth = out.depth.max(open.len());
        }
    }
    open.is_empty().then_some(out)
}

/// Reads markup for a place in the page. `None` if the parser has to do it,
/// and then nothing was made.
pub fn read(dom: &mut Dom, context: NodeId, text: &str) -> Option<NodeId> {
    let is_plain = dom.is_html_doc(context)
        && dom
            .element(context)
            .is_some_and(|e| e.name.ns == ns!(html) && is_plain_place(&e.name.local));
    if !is_plain || dom.is_full() {
        return None;
    }
    let all = look_through(text)?;
    let before = dom.changes.len();
    let doc = dom.node(context).doc;
    let fragment = dom.make_fragment(doc);
    populate(dom, doc, fragment, all);
    // Nobody is to hear how the fragment came about.
    crate::parse::fragment_changes(dom, before);
    Some(fragment)
}

/// Tries to fill an empty, inert HTML document. A plain start tag puts
/// the parser straight into the body, with an implied html and empty head.
/// Anything that could change that (even leading whitespace) takes the
/// full path. On false, nothing has been made.
pub fn plain_document(dom: &mut Dom, doc: NodeId, text: &str) -> bool {
    // Keep the uninterrupted work and temporary storage small.
    if text.len() > 32 * 1024 || !text.starts_with('<') || dom.is_full() || dom.first(doc).is_some()
    {
        return false;
    }
    let Some(d) = dom.document(doc) else {
        return false;
    };
    if !d.html || d.has_window || d.content_type != "text/html" || d.url == "about:srcdoc" {
        return false;
    }
    let Some(all) = look_through(text) else {
        return false;
    };
    if all.depth + 2 >= DEEPEST || !matches!(all.steps.first(), Some(Step::Open { .. })) {
        return false;
    }
    // The reserved slot and the document alone. A shared tree grows
    // across many parses, where its ordinary doubling costs less. Count
    // only here so fragments never pay for sizing the document.
    if dom.table_len() == 2 {
        let mut nodes = 3; // implied html, head and body
        let mut reads = 0;
        for step in &all.steps {
            match step {
                Step::Close => continue,
                Step::Open { name, attrs, .. }
                    if *attrs > 0 && matches!(&**name, "img" | "input") =>
                {
                    reads += 1
                }
                _ => {}
            }
            nodes += 1;
        }
        dom.prepare_plain(nodes, reads);
    }
    // No doctype. Unlike a fragment, this tree keeps all its changes.
    dom.document_mut(doc).expect("the empty document").quirks = crate::Quirks::Quirks;
    let html = dom.make_element(doc, html_name("html"));
    dom.append_plain(html, doc);
    let head = dom.make_element(doc, html_name("head"));
    dom.append_plain(head, html);
    let body = dom.make_element(doc, html_name("body"));
    dom.append_plain(body, html);
    populate(dom, doc, body, all);
    true
}

fn populate(dom: &mut Dom, doc: NodeId, root: NodeId, all: Steps<'_>) {
    let mut attrs = all.attrs.into_iter();
    let mut open = Vec::with_capacity(all.depth + 1);
    open.push(root);
    for step in all.steps {
        if dom.is_full() {
            dom.cut_short();
            break;
        }
        let parent = *open.last().expect("balanced markup");
        match step {
            Step::Text(t) => {
                let n = dom.make_text(doc, Text::from(t));
                dom.append_plain(n, parent);
            }
            Step::Close => {
                open.pop();
            }
            Step::Open {
                name,
                attrs: count,
                is_void,
            } => {
                let n = dom.make_element(doc, html_name(&name));
                if count > 0 {
                    let mut handlers = false;
                    let own = attrs.by_ref().take(count).map(|(name, value)| {
                        handlers |= name.starts_with("on");
                        Attribute {
                            name: plain_name(LocalName::from(&*name)),
                            value: Text::from(value),
                            node: None,
                        }
                    });
                    dom.element_mut(n).expect("just made").attrs = own.collect();
                    if handlers {
                        dom.changes.push(Change::Handlers(n));
                    }
                    if matches!(&*name, "img" | "input") {
                        dom.changes.push(Change::Read(n));
                    }
                }
                dom.append_plain(n, parent);
                if !is_void {
                    open.push(n);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{parse_anything, Reading};

    /// All that is in a node, one line for each with its attributes.
    fn told(dom: &Dom, n: NodeId, deep: usize, out: &mut String) {
        for c in dom.children(n) {
            let node = dom.node(c);
            let data = match dom.element(c) {
                Some(e) => format!("{:?} {:?} {:?} {}", e.name, e.attrs, e.registry, e.script),
                None => format!("{:?}", dom.char_data(c).map(|t| t.to_string())),
            };
            out.push_str(&format!(
                "{deep} {:?} {} {data}\n",
                node.doc, node.connected
            ));
            told(dom, c, deep + 1, out);
        }
    }

    #[test]
    fn plain_markup_becomes_what_the_parser_makes_of_it() {
        let mut dice = 5u32;
        let mut throw = |n: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 17;
            dice ^= dice << 5;
            dice as usize % n
        };
        let names = [
            "div", "p", "li", "ul", "a", "b", "button", "span", "h1", "h2", "label", "section",
            "hr", "br", "input", "img", "SPAN", "ol", "em", "table", "x-y", "svg", "select",
        ];
        let attrs = [
            " class=\"a b\"",
            " ID='x'",
            " checked",
            " data-a=1",
            " title=\"&lt;&amp;\"",
            "\n href=\"/a?b=c&amp;d\"",
            " onclick=\"go()\"",
            " value=\"\"",
            " src=x.png",
            " alt=\"&copy;\"",
            " is=\"a\"",
            " a=1 a=2",
        ];
        let texts = [
            "one",
            " ",
            "a &amp; b",
            "\n  ",
            "&nbsp;&#39;",
            "é — ü",
            "&ltx",
            "a > b",
            "\u{1f600}",
        ];
        let (mut dom, page) = crate::tests::page("<body>");
        let root = dom.document_element(page).expect("it has one");
        let body = dom.children(root).last().expect("a body");
        let mut count = 0;
        for round in 0..6000 {
            let mut t = String::new();
            let mut open: Vec<&str> = Vec::new();
            // Most of it is tidy, and the rest is anything.
            let few = if round % 3 == 0 { names.len() } else { 19 };
            for _ in 0..throw(14) {
                match throw(4) {
                    0 => t.push_str(texts[throw(texts.len())]),
                    1 if !open.is_empty() => {
                        let last = match throw(40) {
                            0 => names[throw(names.len())],
                            _ => open.pop().expect("one is open"),
                        };
                        t.push_str(&format!("</{last}>"));
                    }
                    _ => {
                        let name = names[throw(few)];
                        t.push_str(&format!("<{name}"));
                        for _ in 0..throw(3) {
                            t.push_str(attrs[throw(attrs.len())]);
                        }
                        t.push_str(["", " "][throw(2)]);
                        let is_void = is_void(name);
                        t.push_str(if is_void && throw(2) == 0 { "/>" } else { ">" });
                        if !is_void {
                            open.push(name);
                        }
                    }
                }
            }
            for o in open.iter().rev() {
                t.push_str(&format!("</{o}>"));
            }
            let place = dom.make_element(page, html_name(names[throw(12)]));
            dom.append(place, body);
            dom.changes.clear();
            let Some(own) = read(&mut dom, place, &t) else {
                assert!(dom.changes.is_empty(), "{t}");
                dom.remove(place);
                continue;
            };
            count += 1;
            let ours: Vec<String> = dom.changes.drain(..).map(kind).collect();
            let other = parse_anything(&mut dom, place, &t, Reading::default(), None, &|| false);
            let theirs: Vec<String> = dom.changes.drain(..).map(kind).collect();
            let [mut a, mut b] = [String::new(), String::new()];
            told(&dom, own, 0, &mut a);
            told(&dom, other, 0, &mut b);
            assert_eq!(a, b, "{t}");
            assert_eq!(ours, theirs, "{t}");
            dom.remove(place);
        }
        assert!(count > 1500, "{count}");
    }
    fn inert() -> (Dom, NodeId) {
        let (mut dom, page) = crate::tests::page("");
        let mut data = dom.document(page).unwrap().clone();
        data.has_window = false;
        data.registry = crate::NO_REGISTRY;
        data.quirks = crate::Quirks::No;
        let doc = dom.make_document(data);
        dom.changes.clear();
        (dom, doc)
    }

    #[test]
    fn watching_children_does_not_expose_the_building_of_a_fragment() {
        let (mut dom, doc) = inert();
        dom.watched = true;
        let place = dom.make_element(doc, html_name("div"));
        dom.append(place, doc);
        dom.changes.clear();
        let before = dom.version;
        let fragment = read(&mut dom, place, "<p>one<input onclick='go()'></p><br>").unwrap();
        assert_eq!(dom.version, before + 4);
        assert!(dom
            .changes
            .iter()
            .all(|c| matches!(c, Change::Read(_) | Change::Handlers(_) | Change::Made(_))));
        let p = dom.first(fragment).unwrap();
        assert!(!dom.node(p).connected);
        dom.append(fragment, place);
        assert!(dom.node(p).connected);
        assert!(dom.changes.iter().any(|c| matches!(c, Change::Children { target, added, .. } if *target == place && added.len() == 2)));
    }

    #[test]
    fn plain_documents_keep_the_same_tree_mode_and_notifications() {
        use crate::parse::{HtmlParser, Step};
        let mut accepted = 0;
        for start in ["<li id=x>", "<div>", "<span>", "<p>", "<button>", "<ul>"] {
            let tag = start[1..].split([' ', '>']).next().unwrap();
            for child in [
                "<input checked type=checkbox>",
                "<img src=x>",
                "é &amp; &#39;",
                "<li>two</li>",
                "<label onclick='go()'>one</label>",
                "<button></button>",
                "<br> ",
                "<b>i</b>",
            ] {
                for end in ["", " <hr>", "tail", "<p>x</p>"] {
                    let text = format!("{start}{child}</{tag}>{end}");
                    let (mut dom, doc) = inert();
                    if !plain_document(&mut dom, doc, &text) {
                        assert!(dom.first(doc).is_none() && dom.changes.is_empty());
                        continue;
                    }
                    accepted += 1;
                    let (mut other, root) = inert();
                    let mut parser = HtmlParser::new(
                        root,
                        Reading {
                            inert: true,
                            shadows: true,
                            ..Reading::default()
                        },
                    );
                    parser.push(&text);
                    parser.finish();
                    while parser.step(&mut other) != Step::Hungry {}
                    parser.end(&mut other);
                    let [mut a, mut b] = [String::new(), String::new()];
                    told(&dom, doc, 0, &mut a);
                    told(&other, root, 0, &mut b);
                    assert_eq!(a, b, "{text}");
                    assert_eq!(
                        dom.document(doc).unwrap().quirks,
                        other.document(root).unwrap().quirks,
                        "{text}"
                    );
                    assert_eq!(
                        format!("{:?}", dom.changes),
                        format!("{:?}", other.changes),
                        "{text}"
                    );
                }
            }
        }
        assert!(accepted > 140);
    }

    fn fresh() -> (Dom, NodeId) {
        let (old, doc) = inert();
        let mut dom = Dom::new();
        let doc = dom.make_document(old.document(doc).unwrap().clone());
        assert_eq!(dom.table_len(), 2);
        (dom, doc)
    }

    #[test]
    fn repeated_rows_keep_all_plain_document_notifications() {
        let (mut dom, doc) = fresh();
        let text = "<li><input checked><label onclick='go()'>one</label></li>".repeat(128);
        assert!(plain_document(&mut dom, doc, &text));
        let mut connected = 0;
        let mut reads = 0;
        let mut handlers = 0;
        for change in &dom.changes {
            match change {
                Change::Connected(_) => connected += 1,
                Change::Read(_) => reads += 1,
                Change::Handlers(_) => handlers += 1,
                _ => {}
            }
        }
        assert_eq!((connected, reads, handlers), (3 + 4 * 128, 128, 128));
    }

    #[test]
    fn a_small_budget_does_not_reserve_a_whole_large_document() {
        let (mut dom, doc) = fresh();
        dom.room = dom.grown + crate::weight::ELEMENT * 4;
        let text = "<br>".repeat(8192);
        assert!(plain_document(&mut dom, doc, &text));
        assert!(dom.is_cut);
        assert!(dom.changes.capacity() < 8192);
    }

    #[test]
    fn whole_document_fallback_leaves_an_empty_document() {
        let (mut dom, doc) = inert();
        for text in [
            "",
            " <div></div>",
            "<!doctype html>",
            "<p>a<p>b",
            "<html></html>",
            "<template></template>",
            "<i></i><script></script>",
            "<svg></svg>",
            "<ul><li></ul>",
            "<div is='x-y'></div>",
            "<span>&copy;</span>",
        ] {
            assert!(!plain_document(&mut dom, doc, text));
        }
        assert!(!plain_document(&mut dom, doc, &"<br>".repeat(8193)));
        assert!(dom.first(doc).is_none() && dom.changes.is_empty());
        assert_eq!(dom.document(doc).unwrap().quirks, crate::Quirks::No);
    }

    /// What a change is about, without which node.
    fn kind(c: Change) -> String {
        let all = format!("{c:?}");
        all.split('(').next().unwrap_or_default().to_string()
    }
}
