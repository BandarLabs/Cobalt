//! What stands before the items of a list.

use super::look::Dress;
use super::numerals::Numerals;
use crate::page::{page, Part};
use kobo_dom::{local_name, Dom, LocalName, NodeId};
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
        "lower-greek" => {
            // Without the form of sigma that ends words.
            const ALL: &str = "αβγδεζηθικλμνξοπρστυφχψω";
            match usize::try_from(i - 1).ok().and_then(|i| ALL.chars().nth(i)) {
                Some(c) => c.to_string(),
                None => i.to_string(),
            }
        }
        "cjk-ideographic" | "trad-chinese-informal" | "simp-chinese-informal" => spoken(i, true),
        "japanese-informal" => spoken(i, false),
        _ => i.to_string(),
    }
}
/// A number below ten thousand as it is said in Chinese or in Japanese, where
/// a one before a ten and a gap between digits are not spoken.
fn spoken(i: i32, chinese: bool) -> String {
    const DIGITS: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    if i == 0 {
        return if chinese { "零" } else { "〇" }.into();
    }
    let mut out = String::new();
    let mut gap = false;
    for (tens, name) in [(1000, "千"), (100, "百"), (10, "十"), (1, "")] {
        let digit = (i / tens % 10) as usize;
        if digit == 0 {
            gap = !out.is_empty();
            continue;
        }
        if gap && chinese {
            out.push_str(DIGITS[0]);
        }
        gap = false;
        let is_silent = digit == 1
            && match chinese {
                true => tens == 10 && out.is_empty(),
                false => tens > 1,
            };
        if !is_silent {
            out.push_str(DIGITS[digit]);
        }
        out.push_str(name);
    }
    out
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

/// The mark of an item with the space after it, `None` for one without.
pub fn mark(vm: &mut Vm, n: NodeId, kind: &str) -> Option<String> {
    Some(match kind {
        "none" => return None,
        "disc" => "\u{2022} ".into(),
        "circle" => "\u{25e6} ".into(),
        "square" => "\u{25aa} ".into(),
        "disclosure-open" => "\u{25be} ".into(),
        "disclosure-closed" => "\u{25b8} ".into(),
        t if t.starts_with(['"', '\'']) => t[1..t.len() - 1].to_string(),
        t => {
            let doc = page(vm).dom.node(n).doc;
            let i = number(vm, n);
            match Numerals::named(vm, doc, t) {
                Some(own) => own.mark(vm, doc, i),
                None => format!("{}. ", written(i, t)),
            }
        }
    })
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
        let all = [10, 11, 25, 101, 110, 2024].map(|i| written(i, "cjk-ideographic"));
        assert_eq!(
            all,
            [
                "十",
                "十一",
                "二十五",
                "一百零一",
                "一百一十",
                "二千零二十四"
            ]
        );
        assert_eq!(written(1111, "japanese-informal"), "千百十一");
    }
}
