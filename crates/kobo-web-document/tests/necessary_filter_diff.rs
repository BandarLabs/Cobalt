//! Differential test: the Page-view per-element negative filter must not
//! change any computed style, tag, text or flag versus the unfiltered walk.
use kobo_web_document::{style_tree::NECESSARY_FILTER, Limits, MediaContext, SupplyBudget};
use std::sync::atomic::Ordering;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[usize::try_from(self.next()).unwrap() % v.len()]
    }
}
const TAGS: &[&str] = &[
    "div", "p", "span", "a", "ul", "li", "b", "h2", "table", "tr", "td",
];
const CLS: &[&str] = &["a", "b", "c", "d", "mw", "x-y"];
const IDS: &[&str] = &["i1", "i2"];
const DECLS: &[&str] = &[
    "color:#f00",
    "color:#0a0",
    "background-color:#eee",
    "margin-left:4px",
    "font-size:20px",
    "font-weight:bold",
    "padding-top:3px",
    "display:block",
    "display:none",
];

fn compound(r: &mut Rng) -> String {
    let mut s = String::new();
    if r.next() % 2 == 0 {
        s += r.pick(TAGS);
    }
    for _ in 0..(r.next() % 3) {
        s += ".";
        s += r.pick(CLS);
    }
    if r.next() % 5 == 0 {
        s += "#";
        s += r.pick(IDS);
    }
    if r.next() % 7 == 0 {
        s += "[title]";
    }
    if r.next() % 9 == 0 {
        s += ":first-child";
    }
    if r.next() % 9 == 0 {
        s += ":nth-child(2n+1)";
    }
    if r.next() % 8 == 0 {
        s += &format!(":not(.{})", r.pick(CLS));
    }
    if s.is_empty() {
        s += "*";
    }
    s
}
fn selector(r: &mut Rng) -> String {
    let mut s = compound(r);
    for _ in 0..(r.next() % 4) {
        let comb = r.pick(&[" ", " > ", " + ", " ~ ", " "]);
        s = format!("{}{}{}", compound(r), comb, s);
    }
    s
}
fn node(r: &mut Rng, depth: u32, out: &mut String) {
    let tag = r.pick(TAGS);
    out.push('<');
    out.push_str(tag);
    if r.next() % 2 == 0 {
        out.push_str(" class='");
        for _ in 0..=(r.next() % 3) {
            out.push_str(r.pick(CLS));
            out.push(' ');
        }
        out.push('\'');
    }
    if r.next() % 6 == 0 {
        out.push_str(&format!(" id={}", r.pick(IDS)));
    }
    if r.next() % 6 == 0 {
        out.push_str(" title=t");
    }
    out.push('>');
    if depth < 5 {
        for _ in 0..(r.next() % 4) {
            node(r, depth + 1, out);
        }
    }
    out.push_str("txt");
    out.push_str(&format!("</{tag}>"));
}
fn run(html: &[u8]) -> String {
    let t = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        MediaContext::new(430).map(MediaContext::with_light_scheme),
        SupplyBudget::CANONICAL,
        None,
    );
    let mut s = format!("{} {} {}\n", t.truncated, t.unsupported, t.nodes.len());
    for n in &t.nodes {
        s += &format!("{:?}|{:?}|{:?}|{:?}\n", n.tag, n.text, n.parent, n.style);
    }
    s
}
#[test]
fn filter_changes_nothing_on_random_pages() {
    let mut r = Rng(0x00C0_B417);
    let mut nonempty = 0;
    for case in 0..400 {
        let mut css = String::new();
        for _ in 0..(5 + r.next() % 40) {
            css += &format!("{}{{{}}}", selector(&mut r), r.pick(DECLS));
        }
        let mut body = String::new();
        for _ in 0..=(r.next() % 4) {
            node(&mut r, 0, &mut body);
        }
        let html = format!(
            "<!doctype html><html><head><style>{css}</style></head><body>{body}</body></html>"
        );
        NECESSARY_FILTER.store(true, Ordering::SeqCst);
        let on = run(html.as_bytes());
        NECESSARY_FILTER.store(false, Ordering::SeqCst);
        let off = run(html.as_bytes());
        NECESSARY_FILTER.store(true, Ordering::SeqCst);
        assert_eq!(on, off, "case {case}\n{html}");
        if !on.starts_with("true") {
            nonempty += 1;
        }
    }
    assert!(nonempty > 300, "corpus too often truncated: {nonempty}");
}
