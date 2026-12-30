//! `find()`: a script looks for words in its window and has them marked.
//!
//! Only what somebody can see and get to is gone through, in the order it is
//! shown in, with what stands in shadow trees and slots. All white space counts
//! as one space there, and the end of a block ends every word.

use crate::conv;
use crate::page::page;
use kobo_dom::range::Point;
use kobo_dom::tree::Data;
use kobo_dom::{Dom, NodeId};
use kobo_js::{Call, Res, Value, Vm};

/// How many letters of a page are looked through.
const MOST: usize = 2_000_000;
/// Between two blocks. White space is written as a space, so that nobody can
/// ask for this.
const EDGE: char = '\n';

/// The letters of a window, each with where it stands in its node.
#[derive(Default)]
struct Words {
    letters: Vec<(char, u32)>,
    /// The nodes with the number of their first letter.
    nodes: Vec<(usize, NodeId)>,
}
impl Words {
    fn edge(&mut self) {
        if self.letters.last().is_some_and(|l| l.0 != EDGE) {
            self.letters.push((EDGE, 0));
        }
    }
    fn add(&mut self, n: NodeId, text: &str, exact: bool) {
        self.nodes.push((self.letters.len(), n));
        let mut at = 0;
        for c in text.chars() {
            self.put(c, at, exact);
            at += c.len_utf16() as u32;
        }
    }
    fn put(&mut self, c: char, at: u32, exact: bool) {
        if c.is_whitespace() {
            if !matches!(self.letters.last(), None | Some((' ' | EDGE, _))) {
                self.letters.push((' ', at));
            }
        } else if exact {
            self.letters.push((c, at));
        } else {
            self.letters.extend(c.to_lowercase().map(|c| (c, at)));
        }
    }
    fn node_of(&self, letter: usize) -> Option<NodeId> {
        let i = self.nodes.partition_point(|n| n.0 <= letter);
        Some(self.nodes.get(i.checked_sub(1)?)?.1)
    }
    /// The number of the first letter that does not stand before a place.
    fn from(&self, dom: &Dom, place: Point) -> usize {
        let is_before = |p: Point| crate::selection::order(dom, p, place).is_lt();
        for (i, &(first, n)) in self.nodes.iter().enumerate() {
            let end = self.nodes.get(i + 1).map_or(self.letters.len(), |n| n.0);
            if !is_before((n, dom.length(n))) {
                let own = self.letters.get(first..end).unwrap_or_default();
                let passed = own
                    .iter()
                    .take_while(|l| l.0 != EDGE && is_before((n, l.1)));
                return first + passed.count();
            }
        }
        self.letters.len()
    }
    /// Where the words begin first at or after a letter, or last before it.
    fn find(&self, asked: &[(char, u32)], from: usize, back: bool) -> Option<usize> {
        let is = |i: usize, c: char| asked.get(i).is_some_and(|a| a.0 == c);
        // How much of the beginning is there again at each place in it, so that
        // no letter of the page is looked at more than about twice.
        let mut again = vec![0; asked.len()];
        let mut met = 0;
        for i in 1..asked.len() {
            while met > 0 && !is(met, asked[i].0) {
                met = again[met - 1];
            }
            met += usize::from(is(met, asked[i].0));
            again[i] = met;
        }
        let (start, end) = match back {
            true => (0, from.min(self.letters.len())),
            false => (from.min(self.letters.len()), self.letters.len()),
        };
        let mut found = None;
        met = 0;
        for i in start..end {
            let c = self.letters[i].0;
            while met > 0 && !is(met, c) {
                met = again[met - 1];
            }
            met += usize::from(is(met, c));
            if met == asked.len() {
                found = Some(i + 1 - met);
                if !back {
                    break;
                }
                met = again[met - 1];
            }
        }
        found
    }
}

/// What is right in a node as it is shown.
fn inside(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    if dom.is_slot(n) {
        let taken = dom.flattened_nodes(n);
        if !taken.is_empty() {
            return taken;
        }
    }
    let shadow = dom.element(n).and_then(|e| e.shadow);
    dom.children(shadow.unwrap_or(n)).collect()
}
fn words(vm: &mut Vm, exact: bool) -> Words {
    enum Work {
        Look(NodeId),
        Edge,
    }
    let mut out = Words::default();
    let doc = page(vm).doc();
    let mut work: Vec<Work> = page(vm)
        .dom
        .document_element(doc)
        .map(Work::Look)
        .into_iter()
        .collect();
    while let Some(w) = work.pop() {
        let n = match w {
            Work::Look(n) => n,
            Work::Edge => {
                out.edge();
                continue;
            }
        };
        if out.letters.len() > MOST {
            break;
        }
        if page(vm).dom.is_element(n) {
            let display = crate::css::value(vm, n, "display");
            if display == "none" {
                continue;
            }
            let goes_on = display.starts_with("inline") || display == "contents";
            if !goes_on {
                out.edge();
                work.push(Work::Edge);
            }
            let mut all = inside(&page(vm).dom, n);
            all.reverse();
            work.extend(all.into_iter().map(Work::Look));
            continue;
        }
        let dom = &page(vm).dom;
        let Data::Text(t) = &dom.node(n).data else {
            continue;
        };
        let text = t.to_str();
        let Some(around) = dom.composed_parent(n) else {
            continue;
        };
        let p = page(vm);
        let is_there = crate::focus::is_shown(p, around) && !crate::focus::is_inert(p, around);
        // A slot and a shadow tree have no style that says so of their text.
        let is_seen = !page(vm).dom.is_element(around)
            || crate::css::value(vm, around, "visibility") == "visible";
        if is_there && is_seen {
            out.add(n, &text, exact);
        }
    }
    out
}

/// `find(text, exact, back, around)`. Goes on from what is marked, and marks
/// what it finds.
pub fn find(vm: &mut Vm, c: &Call) -> Res<Value> {
    let text = c.arg(vm, 0);
    if text.is_undefined() {
        return Ok(Value::FALSE);
    }
    let text = conv::text(vm, text)?;
    let mut flags = [false; 3];
    for (i, f) in flags.iter_mut().enumerate() {
        let v = c.arg(vm, i + 1);
        *f = vm.truthy(v);
    }
    let [exact, back, around] = flags;
    let mut asked = Words::default();
    for c in text.to_str().chars() {
        asked.put(c, 0, exact);
    }
    let asked = asked.letters;
    if asked.is_empty() || asked.len() > MOST {
        return Ok(Value::FALSE);
    }
    let all = words(vm, exact);
    let end = all.letters.len();
    let from = match crate::selection::ordered(vm) {
        Some((start, _)) if back => all.from(&page(vm).dom, start),
        Some((_, end)) => all.from(&page(vm).dom, end),
        None if back => end,
        None => 0,
    };
    let mut found = all.find(&asked, from, back);
    if found.is_none() && around {
        found = all.find(&asked, if back { end } else { 0 }, back);
    }
    let Some(first) = found else {
        return Ok(Value::FALSE);
    };
    let last = first + asked.len() - 1;
    let (Some(a), Some(b)) = (all.node_of(first), all.node_of(last)) else {
        return Ok(Value::FALSE);
    };
    let (from, to) = (all.letters[first].1, all.letters[last]);
    let to = to.1 + to.0.len_utf16() as u32;
    let to = to.min(page(vm).dom.length(b));
    crate::selection::mark(vm, (a, from), (b, to));
    Ok(Value::TRUE)
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    fn found(html: &str, script: &str) -> String {
        let options = Options {
            width: 500,
            height: 600,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/page", options, net);
        p.read(html);
        p.end();
        let (Ok(v) | Err(v)) = p.eval(script);
        v
    }

    #[test]
    fn words_are_found_one_after_the_other_and_marked() {
        let html = "<p>One good\n day, <b>go</b>od</p><p>day. Goodness</p>";
        let script = "const all = [];
            while (find('GOOD') && all.length < 9) all.push(String(getSelection()));
            all.push(find('good', false, true), find('good', true, false, true),
                find('good day'), find('od day'));
            all.join()";
        assert_eq!(found(html, script), "good,good,Good,true,true,false,false");
    }
    #[test]
    fn what_nobody_can_get_to_is_not_found() {
        let html = "<style>.off{display:none} .out{visibility:hidden}</style>
            <p class=off>first</p><p class=out>second</p><p inert>third</p><p>fourth</p>";
        let script = "['first', 'second', 'third', 'fourth'].map(w => {
            getSelection().removeAllRanges(); return find(w) }).join()";
        assert_eq!(found(html, script), "false,false,false,true");
    }
    #[test]
    fn words_in_a_shadow_tree_are_found_where_they_are_shown() {
        let html = "<div id=h>light</div>";
        let script = "h.attachShadow({mode: 'open'}).innerHTML = '<i>dark </i><slot></slot>';
            [find('dark light'), find('dark')].join()";
        assert_eq!(found(html, script), "true,false");
    }
}
