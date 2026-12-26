//! How formulas are laid out: what no sheet could say of their elements.
//!
//! They are made of the boxes that everything else is made of. A fraction is a
//! block over another one, a table of equations is a table, and brackets that
//! grow are drawn by a picture as high as what they stand around. That can be
//! read as easily as a printed one, though not every gap is as wide.

use super::decl::Block;
use kobo_dom::tree::Data;
use kobo_dom::{ns, Dom, NodeId};

/// Not more than so many neighbors are looked at for one, in rows of any
/// length.
const NEAR: usize = 100;

pub fn hints(b: &mut Block, dom: &Dom, n: NodeId) {
    let Some(tag) = dom.local(n) else { return };
    let attr = |name: &str| attribute(dom, n, name);
    let mut set = |p: &str, v: &str| {
        b.set(p, v, false);
    };
    match &**tag {
        "math" if attr("display").as_deref() == Some("block") => {
            set("display", "block");
            set("text-align", "center");
            set("margin", "0.6em 0");
        }
        "mi" => {
            let is_one = text(dom, n).chars().count() == 1;
            if is_one && attr("mathvariant").is_none() {
                set("font-style", "italic");
            }
        }
        "mo" => operator(&mut set, dom, n),
        "mrow" if stretches(dom, n) => {
            // The brackets are as high as the row, and what is in it has its
            // middle where theirs is.
            set("display", "inline-flex");
            set("flex-wrap", "wrap");
            set("align-items", "center");
            set("vertical-align", "middle");
        }
        "msup" | "msub" if first(dom, n).is_some_and(|f| is_tall(dom, f)) => {
            set("display", "inline-flex");
            set("vertical-align", "middle");
            let end = if **tag == *"msup" { "start" } else { "end" };
            set("align-items", &format!("flex-{end}"));
        }
        "mover"
            if dom
                .children(n)
                .any(|c| place(dom, c) == 1 && accent(dom, c).is_some()) =>
        {
            set("display", "inline-block");
            set("position", "relative");
            set("vertical-align", "baseline");
            set("margin", "0.15em 0 0");
        }
        "mspace" => {
            if let Some(w) = attr("width") {
                set("display", "inline-block");
                set("width", &w);
            }
        }
        "mtd" => {
            if let Some(a) = aligned(dom, n) {
                set("text-align", &a);
            }
        }
        _ => {}
    }
    for (p, v) in part(dom, n) {
        set(p, v);
    }
    if let Some(v) = attr("mathvariant") {
        let is = |w: &str| v.contains(w);
        set("font-style", if is("italic") { "italic" } else { "normal" });
        if is("bold") {
            set("font-weight", "bold");
        }
        if is("monospace") {
            set("font-family", "monospace");
        }
        if is("sans-serif") {
            set("font-family", "sans-serif");
        }
    }
    for (name, p) in [
        ("mathcolor", "color"),
        ("mathbackground", "background-color"),
        ("mathsize", "font-size"),
    ] {
        if let Some(v) = attr(name) {
            set(p, &v);
        }
    }
}
/// How a part of a formula stands in what it is a part of, which goes by its
/// place there. A sheet could say so too, but its rules would then be looked at
/// for every element of every page, for the sake of the few with formulas.
fn part(dom: &Dom, n: NodeId) -> Vec<(&'static str, &'static str)> {
    let Some(up) = dom.parent(n) else {
        return Vec::new();
    };
    let Some(tag) = dom.local(up).filter(|_| is_part(dom, up)) else {
        return Vec::new();
    };
    let small = |line: &'static str| vec![("font-size", "0.72em"), ("line-height", line)];
    let with = |mut a: Vec<_>, b: &[(&'static str, &'static str)]| {
        a.extend_from_slice(b);
        a
    };
    match (&**tag, place(dom, n)) {
        ("semantics" | "maction", 1..) => vec![("display", "none")],
        ("mfrac", i) => {
            let line = attribute(dom, up, "linethickness");
            let none = |l: String| {
                let l = l.trim_end_matches(|c: char| c.is_alphabetic() || c == '%');
                l.parse::<f32>() == Ok(0.0)
            };
            let own = dom.local(n).map_or("", |t| &**t);
            // The line is as wide as the wider of the two, and is the border
            // of the one below. A root has a border for itself.
            let mut out = match own {
                "msqrt" | "mroot" | "mtable" => vec![
                    ("display", if own == "mtable" { "table" } else { "block" }),
                    ("width", "fit-content"),
                    ("margin", "0.1em auto"),
                ],
                _ => vec![
                    ("display", if stretches(dom, n) { "flex" } else { "block" }),
                    ("justify-content", "center"),
                    ("padding", "0.1em 0.25em"),
                ],
            };
            let is_root = |n: NodeId| {
                dom.local(n)
                    .is_some_and(|t| matches!(&**t, "msqrt" | "mroot" | "mtable"))
            };
            let last = || {
                dom.children(up)
                    .filter(|c| dom.element(*c).is_some())
                    .nth(1)
            };
            if !line.is_some_and(none) {
                match i {
                    0 if last().is_some_and(is_root) => out.push(("border-bottom", "1px solid")),
                    1 if !is_root(n) => out.push(("border-top", "1px solid")),
                    _ => {}
                }
            }
            out
        }
        ("msup", 1) => with(small("1"), &[("vertical-align", "super")]),
        ("msub", 1) => with(small("1"), &[("vertical-align", "sub")]),
        ("mmultiscripts", i @ 1..) => {
            let side = if i % 2 == 1 { "sub" } else { "super" };
            with(small("1"), &[("vertical-align", side)])
        }
        ("msubsup", 0) => vec![("grid-area", "1 / 1 / 3 / 2")],
        ("msubsup", 1) => with(
            small("1.1"),
            &[
                ("grid-area", "2 / 2"),
                ("align-self", "end"),
                ("padding-left", "0.1em"),
            ],
        ),
        ("msubsup", 2) => with(
            small("1.1"),
            &[
                ("grid-area", "1 / 2"),
                ("align-self", "start"),
                ("padding-left", "0.1em"),
            ],
        ),
        ("munder" | "munderover", 1) => small("1.1"),
        ("munderover", 2) => with(small("1"), &[("order", "-1")]),
        ("mover", 1) => match accent(dom, n) {
            // It is drawn over the letter, which keeps its place in the line.
            Some(up) => vec![
                ("position", "absolute"),
                ("left", "0"),
                ("right", "0"),
                ("margin", "0"),
                ("text-align", "center"),
                ("top", up),
            ],
            None => with(small("1"), &[("order", "-1")]),
        },
        ("mroot", 1) => vec![
            ("position", "absolute"),
            ("left", "-0.3em"),
            ("top", "0"),
            ("font-size", "0.6em"),
            ("line-height", "1"),
        ],
        _ => Vec::new(),
    }
}
/// How far up a sign over a letter has to go from where it stands in a line.
fn accent(dom: &Dom, n: NodeId) -> Option<&'static str> {
    let t = text(dom, n);
    let mut all = t.chars();
    let c = all.next().filter(|_| all.next().is_none())?;
    Some(match c {
        '\u{af}' | '^' | '\u{2c6}'..='\u{2dd}' | '\u{a8}' | '\u{b4}' | '`' | '\u{203e}' => "-0.1em",
        '~' | '-' | '\u{2190}'..='\u{2194}' | '\u{2015}' | '\u{2212}' => "-0.6em",
        '.' | '_' => "-0.85em",
        _ => return None,
    })
}
/// How many elements stand before one, or many if that would take long.
fn place(dom: &Dom, n: NodeId) -> usize {
    let mut nth = 0;
    let mut before = dom.node(n).prev;
    while let Some(b) = before.filter(|_| nth < NEAR) {
        nth += usize::from(dom.element(b).is_some());
        before = dom.node(b).prev;
    }
    nth
}
fn operator(set: &mut dyn FnMut(&str, &str), dom: &Dom, n: NodeId) {
    let t = text(dom, n);
    let Some(c) = t.chars().next() else { return };
    let up = dom.parent(n);
    let kind = Kind::of(c);
    if t.chars().count() == 1 {
        let grows = attribute(dom, n, "stretchy").as_deref() != Some("false");
        if let Some(shape) = shape(c).filter(|_| grows && up.is_some_and(|u| stretches(dom, u))) {
            let picture = format!(
                "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' \
                 viewBox='0 0 10 100' preserveAspectRatio='none'><path fill='none' \
                 stroke='black' stroke-width='1.6' d='{shape}'/></svg>\")"
            );
            set("align-self", "stretch");
            set("width", "0.45em");
            set("overflow", "hidden");
            set("-webkit-text-fill-color", "transparent");
            set("background-color", "currentcolor");
            set("mask-image", &picture);
            set("mask-size", "100% 100%");
            return;
        }
    }
    match kind {
        Kind::Unseen => set("display", "none"),
        Kind::Large => {
            set("font-size", "1.4em");
            set("line-height", "1");
            set("vertical-align", "-0.12em");
        }
        Kind::Comma => set("margin-right", "0.2em"),
        Kind::Between if !(is_plus(c) && is_sign(dom, n)) => {
            // Lines may end beside it, as they may beside a box.
            set("display", "inline-block");
            set("margin", "0 0.25em");
        }
        _ => {}
    }
}
#[derive(PartialEq)]
enum Kind {
    /// It stands between two others: `=`, `+`.
    Between,
    Comma,
    /// The signs of sums and integrals.
    Large,
    Bracket,
    /// Says that things are multiplied or applied, for those who read aloud.
    Unseen,
    Other,
}
impl Kind {
    fn of(c: char) -> Kind {
        match c {
            '\u{2061}'..='\u{2064}' => Kind::Unseen,
            ',' | ';' => Kind::Comma,
            '\u{220f}'..='\u{2211}' | '\u{222b}'..='\u{2233}' | '\u{22c0}'..='\u{22c3}' => {
                Kind::Large
            }
            '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '|'
            | '\u{2016}'
            | '\u{27e8}'
            | '\u{27e9}'
            | '\u{2308}'..='\u{230b}' => Kind::Bracket,
            '=' | '+' | '-' | '<' | '>' | '*' | ':' | '\u{b1}' | '\u{d7}' | '\u{f7}' => {
                Kind::Between
            }
            // Arrows, relations and what else is among the signs.
            '\u{2190}'..='\u{21ff}'
            | '\u{2208}'..='\u{220d}'
            | '\u{2212}'..='\u{2219}'
            | '\u{2223}'..='\u{222a}'
            | '\u{2234}'..='\u{22bf}'
            | '\u{22c4}'..='\u{22ee}'
            | '\u{27f5}'..='\u{27ff}'
            | '\u{2a7d}'..='\u{2ab0}' => Kind::Between,
            _ => Kind::Other,
        }
    }
}
/// The path of a bracket in a field of 10 by 100.
fn shape(c: char) -> Option<&'static str> {
    Some(match c {
        '(' => "M9 1C-1 30 -1 70 9 99",
        ')' => "M1 1C11 30 11 70 1 99",
        '[' => "M8 1H3V99H8",
        ']' => "M2 1H7V99H2",
        '{' => "M9 1C4 1 5 10 5 25S5 49 1 50C5 51 5 60 5 75S4 99 9 99",
        '}' => "M1 1C6 1 5 10 5 25S5 49 9 50C5 51 5 60 5 75S6 99 1 99",
        '|' => "M5 0V100",
        '\u{2016}' => "M3 0V100M7 0V100",
        '\u{27e8}' => "M8 1L2 50L8 99",
        '\u{27e9}' => "M2 1L8 50L2 99",
        '\u{2308}' => "M8 1H3V100",
        '\u{2309}' => "M2 1H7V100",
        '\u{230a}' => "M3 0V99H8",
        '\u{230b}' => "M7 0V99H2",
        _ => return None,
    })
}
/// Whether it may stand before a thing as well as between two.
fn is_plus(c: char) -> bool {
    matches!(c, '+' | '-' | '\u{2212}' | '\u{b1}' | '\u{2213}')
}
/// Whether it stands before one thing and not between two, as in `-1`.
fn is_sign(dom: &Dom, n: NodeId) -> bool {
    let mut before = dom.node(n).prev;
    while let Some(b) = before {
        if dom.element(b).is_some() {
            let is_operator = dom.local(b).is_some_and(|t| &**t == "mo");
            let last = text(dom, b).chars().last();
            return is_operator && !last.is_some_and(|c| matches!(c, ')' | ']' | '}' | '|' | '!'));
        }
        before = dom.node(b).prev;
    }
    true
}
/// Whether brackets in a row are to be higher than a line.
fn stretches(dom: &Dom, row: NodeId) -> bool {
    if dom.local(row).is_none_or(|t| &**t != "mrow") {
        return false;
    }
    let (mut tall, mut bracket) = (false, false);
    for c in dom.children(row).take(NEAR) {
        let Some(tag) = dom.local(c) else { continue };
        if &**tag == "mo" {
            let sign = text(dom, c).chars().next();
            bracket |= sign.is_some_and(|c| shape(c).is_some())
                && attribute(dom, c, "stretchy").as_deref() != Some("false");
        } else {
            tall |= is_tall(dom, c);
        }
    }
    tall && bracket
}
/// Whether something is higher than a line, as far as its first few parts
/// tell.
fn is_tall(dom: &Dom, n: NodeId) -> bool {
    let mut work = vec![(n, 0)];
    let mut seen = 0;
    while let Some((n, depth)) = work.pop() {
        let Some(tag) = dom.local(n) else { continue };
        if matches!(&**tag, "mfrac" | "mtable" | "munderover" | "munder") {
            return true;
        }
        seen += 1;
        if seen > NEAR {
            return false;
        }
        if depth < 4
            && matches!(
                &**tag,
                "mrow" | "mstyle" | "mpadded" | "msup" | "msub" | "msqrt"
            )
        {
            work.extend(dom.children(n).take(NEAR).map(|c| (c, depth + 1)));
        }
    }
    false
}
fn first(dom: &Dom, n: NodeId) -> Option<NodeId> {
    dom.children(n).find(|c| dom.element(*c).is_some())
}
/// Where the text of a cell stands, by itself, its row or its table.
fn aligned(dom: &Dom, cell: NodeId) -> Option<String> {
    let row = dom.parent(cell)?;
    let nth = place(dom, cell);
    if let Some(a) = attribute(dom, cell, "columnalign") {
        return Some(a);
    }
    let all = attribute(dom, row, "columnalign")
        .or_else(|| attribute(dom, dom.parent(row)?, "columnalign"))?;
    let all: Vec<&str> = all.split_whitespace().collect();
    all.get(nth).or(all.last()).map(|a| a.to_string())
}
fn attribute(dom: &Dom, n: NodeId, name: &str) -> Option<String> {
    let e = dom.element(n)?;
    let a = e.attrs.iter().find(|a| &*a.name.local == name)?;
    Some(a.value.to_str().trim().to_string())
}
/// The sign or the name that an element is, without the room around it.
fn text(dom: &Dom, n: NodeId) -> String {
    let mut t = String::new();
    for c in dom.children(n).take(4) {
        if let Data::Text(s) = &dom.node(c).data {
            t += &s.to_str();
        }
    }
    t.trim().to_string()
}
pub fn is_part(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.name.ns == ns!(mathml))
}
