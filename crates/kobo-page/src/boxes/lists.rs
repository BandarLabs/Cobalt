//! What stands before the items of a list.

use super::look::{Case, Dress, Shows};
use super::numerals::{usual_name, Numerals};
use crate::css::{cascade, props};
use crate::page::{page, Part};
use kobo_dom::token::Token;
use kobo_dom::{local_name, Dom, LocalName, NodeId};
use kobo_flow::style::{Bidi, Display, Look};
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::any::Any;
use std::rc::Rc;

/// The numbers of the items of all lists that somebody asked for, since every
/// item has to go by those before it. Good until the tree changes.
#[derive(Default)]
struct Numbers {
    version: u64,
    of: QuickMap<NodeId, i32>,
}
impl Part for Numbers {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The number of an item: one more than that of the item before, unless it
/// has its own.
pub fn number(vm: &mut Vm, n: NodeId) -> i32 {
    let p = page(vm);
    let version = p.dom.version;
    let known = p.part::<Numbers>();
    if known.version != version {
        *known = Numbers {
            version,
            of: QuickMap::default(),
        };
    }
    if let Some(i) = known.of.get(&n) {
        return *i;
    }
    let all = numbers(&p.dom, n);
    let known = p.part::<Numbers>();
    known.of.extend(all);
    *known.of.entry(n).or_insert(1)
}
/// The numbers of an item and of those beside it.
fn numbers(dom: &Dom, n: NodeId) -> Vec<(NodeId, i32)> {
    let value = |n: NodeId, name: &str| {
        let t = dom.attr(n, &LocalName::from(name))?;
        crate::number::integer(t).map(|x| x as i32)
    };
    let li = local_name!("li");
    let Some(list) = dom.parent(n) else {
        let own = value(n, "value").filter(|_| dom.is_html(n, &li));
        return vec![(n, own.unwrap_or(1))];
    };
    let ordered = dom.is_html(list, &local_name!("ol"));
    let back = ordered && dom.has_attr(list, &LocalName::from("reversed"));
    let items = || dom.child_elements(list).filter(|&k| dom.is_html(k, &li));
    let start = match value(list, "start").filter(|_| ordered) {
        Some(s) => s,
        None if back => items().count() as i32,
        None => 1,
    };
    let step = if back { -1 } else { 1 };
    let mut at = start;
    let mut out = Vec::new();
    for k in items() {
        at = value(k, "value").unwrap_or(at);
        out.push((k, at));
        at = at.saturating_add(step);
    }
    if !dom.is_html(n, &li) {
        out.push((n, start));
    }
    out
}
/// A number written the way a style has it.
pub fn written(i: i32, kind: &str) -> String {
    let letters = |first: char, count: u32| {
        if i < 1 {
            return i.to_string();
        }
        let mut left = i as u32;
        let mut out = Vec::new();
        while left > 0 {
            left -= 1;
            out.extend(char::from_u32(first as u32 + left % count));
            left /= count;
        }
        out.iter().rev().collect()
    };
    match kind {
        "decimal-leading-zero" if (0..10).contains(&i) => format!("0{i}"),
        "lower-alpha" | "lower-latin" => letters('a', 26),
        "upper-alpha" | "upper-latin" => letters('A', 26),
        "lower-roman" => roman(i).to_lowercase(),
        "upper-roman" => roman(i),
        _ => i.to_string(),
    }
}
fn roman(i: i32) -> String {
    const ALL: [(i32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if !(1..4000).contains(&i) {
        return i.to_string();
    }
    let mut left = i;
    let mut out = String::new();
    for (n, t) in ALL {
        while left >= n {
            out += t;
            left -= n;
        }
    }
    out
}
/// The mark that styles of its own have made for an item.
#[derive(Clone, Debug)]
pub struct Sign {
    pub dress: Rc<Dress>,
    pub says: Says,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Says {
    /// What the list has for all its items.
    Usual,
    Nothing,
    Text(String),
}

/// The sign of the marks that are the same for every item.
pub fn shape(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "disc" => "\u{2022}",
        "circle" => "\u{25e6}",
        "square" => "\u{25aa}",
        "disclosure-open" => "\u{25be}",
        "disclosure-closed" => "\u{25b8}",
        _ => return None,
    })
}
/// Whether the marks of a list tell the numbers of its items.
pub fn has_numbers(kind: &str) -> bool {
    kind != "none" && shape(kind).is_none() && !kind.starts_with(['"', '\''])
}
/// The mark of an item with the space after it, `None` for one without.
pub fn mark(vm: &mut Vm, n: NodeId, kind: &str) -> Option<String> {
    if let Some(t) = shape(kind) {
        return Some(format!("{t} "));
    }
    Some(match kind {
        "none" => return None,
        t if t.starts_with(['"', '\'']) => said(t),
        t => {
            let i = number(vm, n);
            numbered(vm, n, t, i)
        }
    })
}
/// Whether the mark of an item stands in its first line. One that is itself
/// only a part of a line has no place beside it.
pub fn is_inside(dress: &Dress) -> bool {
    dress.list.inside || dress.look.display == Display::Inline
}
/// The looks of a mark, where `dress` is what the rules for it come to, or that
/// of the item if there are none. It keeps to itself in the text of the item.
pub fn dress(vm: &mut Vm, own: Option<cascade::Key>, dress: &Dress) -> Rc<Dress> {
    let names = own.map(|k| cascade::names(vm, k));
    let has = |name: &str| names.is_some_and(|n| n.has(props::id(name)));
    let mut new = dress.clone();
    if !has("text-transform") {
        new.case = Case::AsIs;
    }
    let mut look = new.text.style.clone();
    look.display = Display::Inline;
    look.bidi = match has("unicode-bidi") {
        true => dress.look.bidi,
        false => Bidi::Isolate,
    };
    new.look = Look::new(look);
    Rc::new(new)
}
/// Whether the numbers of a list cannot be told by where its items stand.
pub fn is_odd(vm: &mut Vm, n: NodeId, dress: &Dress) -> bool {
    if dress.counts {
        return true;
    }
    // Items that do not show have no number, and others may be items too.
    let is_item = dress.shows == Shows::Box && dress.item;
    let dom = &page(vm).dom;
    let is_usual = dom.is_html(n, &local_name!("li"));
    let is_list = |up: NodeId| {
        let all = [local_name!("ol"), local_name!("ul"), local_name!("menu")];
        all.iter().any(|t| dom.is_html(up, t))
    };
    // One that stands deeper in its list counts with those beside the box it is
    // in. Where there is no list at all, what it stands in is taken for one.
    let is_deeper = |up: NodeId| {
        let around = || std::iter::successors(Some(up), |&n| dom.parent(n));
        !is_list(up) && around().any(is_list)
    };
    has_numbers(&dress.list.kind)
        && (is_item != is_usual || is_item && dom.parent(n).is_some_and(is_deeper))
        // The sign of a summary is no number unless it is asked for.
        && dom.is_element(n)
}
/// The mark of an item with this number.
pub fn numbered(vm: &mut Vm, n: NodeId, kind: &str, i: i32) -> String {
    let doc = page(vm).dom.node(n).doc;
    match Numerals::named(vm, doc, kind) {
        Some(own) => own.mark(vm, doc, i),
        None => format!("{}. ", written(i, &usual_name(kind))),
    }
}
/// What a mark that is given in quotes says.
fn said(t: &str) -> String {
    let toks = crate::css::value::tokens(t);
    match toks.first().map(|t| &t.t) {
        Some(Token::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{local_name, numbers, page, written};
    use crate::live::{LivePage, Options};
    #[test]
    fn numbers_of_a_list_go_on_from_those_that_items_have_of_their_own() {
        let mut p = LivePage::new(
            "https://a.test/",
            Options::default(),
            Box::new(crate::net::Offline::new()),
        );
        p.read("<ol reversed><li>a<li value=9>b<p>c</p><li>d</ol>");
        p.end();
        let li = local_name!("li");
        let page = page(&mut p.vm);
        let doc = page.main_doc();
        let all = page.dom.descendants(doc);
        let first = all.into_iter().find(|n| page.dom.is_html(*n, &li));
        let said = numbers(&page.dom, first.expect("a list"));
        let said: Vec<i32> = said.iter().map(|x| x.1).collect();
        assert_eq!(said, [3, 9, 8]);
    }
    #[test]
    fn numbers_of_lists_are_written_as_their_style_asks() {
        assert_eq!(written(28, "lower-alpha"), "ab");
        assert_eq!(written(1994, "upper-roman"), "MCMXCIV");
        assert_eq!(written(0, "lower-roman"), "0");
        assert_eq!(written(7, "decimal-leading-zero"), "07");
    }
}
