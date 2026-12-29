//! Counters and quotation marks in what styles put before and after elements.
//!
//! What a counter says hangs on everything before it in the page, so the texts
//! are only put together once all boxes are there, in one walk from the start.
//! Pages without counters never come here.

use super::look::Dress;
use super::numerals::Numerals;
use super::{flat_kids, lists, Shows, Work};
use crate::css::cascade::{self, Key};
use crate::css::props;
use crate::css::value::{tokens, Cur};
use crate::page::page;
use kobo_dom::token::Token;
use kobo_dom::{ns, NodeId};
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

/// Whether a `content` can only be written in the walk.
pub fn is_counted(t: &str) -> bool {
    t.contains("counter") || t.contains("-quote")
}

#[derive(Default)]
pub(super) struct Counters {
    /// The values of each name, the innermost last, with the depth of the
    /// element that began it.
    all: HashMap<String, Vec<(usize, i32)>>,
    /// The names that were begun at each depth.
    begun: Vec<Vec<String>>,
    quotes: usize,
    /// The elements around here that keep to themselves what is counted in
    /// them: how deep each is, and how many quotations were open before it.
    walls: Vec<(usize, usize)>,
}
impl Counters {
    fn begin(&mut self, name: &str, depth: usize, v: i32) {
        let list = self.all.entry(name.to_string()).or_default();
        match list.last_mut().filter(|l| l.0 == depth) {
            // One of an element beside it is replaced.
            Some(l) => l.1 = v,
            None => {
                list.push((depth, v));
                if self.begun.len() <= depth {
                    self.begun.resize(depth + 1, Vec::new());
                }
                self.begun[depth].push(name.to_string());
            }
        }
    }
    fn change(&mut self, name: &str, depth: usize, f: impl Fn(i32) -> i32) {
        // One that was begun outside of a wall can be read, but not changed.
        let wall = self.walls.last().map(|w| w.0);
        let last = self.all.get(name).and_then(|l| l.last());
        if last.is_none_or(|l| wall.is_some_and(|w| l.0 <= w)) {
            self.begin(name, depth, 0);
        }
        if let Some(l) = self.all.get_mut(name).and_then(|l| l.last_mut()) {
            l.1 = f(l.1);
        }
    }
    /// What is in an element at this depth does not count for others.
    fn close_in(&mut self, depth: usize) {
        self.walls.push((depth, self.quotes));
    }
    /// All elements at this depth within one other are done.
    fn end(&mut self, depth: usize) {
        while let Some(&(_, quotes)) = self.walls.last().filter(|w| w.0 + 1 >= depth) {
            self.quotes = quotes;
            self.walls.pop();
        }
        while self.begun.len() > depth {
            for n in self.begun.pop().unwrap_or_default() {
                if let Some(l) = self.all.get_mut(&n) {
                    l.pop();
                }
            }
        }
    }
    fn values(&self, name: &str) -> &[(usize, i32)] {
        self.all.get(name).map_or(&[], |l| &l[..])
    }
}
/// The numbers of what is asked of every element, looked up once.
static IDS: LazyLock<[u16; 3]> =
    LazyLock::new(|| ["counter-reset", "counter-increment", "counter-set"].map(props::id));

/// `name 2 other -1`, with what a missing number means.
fn pairs(t: &str, usual: i32) -> Vec<(String, i32)> {
    let toks = tokens(t);
    let mut out: Vec<(String, i32)> = Vec::new();
    for t in toks.iter() {
        match &t.t {
            Token::Ident(w) if !w.eq_ignore_ascii_case("none") => {
                out.push((w.to_string(), usual));
            }
            Token::Number(n) => {
                if let Some(l) = out.last_mut() {
                    l.1 = n.value as i32;
                }
            }
            _ => {}
        }
    }
    out
}

/// How far the texts of a document have been written, for as long as nothing
/// in it changes.
pub(super) enum Count {
    /// Broken off. This is what the counters say there and what is left.
    Begun(Counters, Vec<Step>),
    Done,
}
pub(super) enum Step {
    Enter(NodeId, usize),
    After(NodeId, usize),
    End(usize),
}
impl Work<'_> {
    /// Writes the texts of a document that hold counters or quotation marks.
    pub(super) fn count(&mut self, doc: NodeId) {
        let all = std::mem::take(&mut self.b.counted);
        let dom = &page(self.vm).dom;
        if !all.keys().any(|k| dom.node(k.0).doc == doc) {
            self.b.counted = all;
            return;
        }
        let Some(root) = page(self.vm).dom.document_element(doc) else {
            self.b.counted = all;
            return;
        };
        let (mut c, mut work) = match self.b.counts.remove(&doc) {
            Some(Count::Done) => (Counters::default(), Vec::new()),
            Some(Count::Begun(c, work)) => (c, work),
            None => (Counters::default(), vec![Step::Enter(root, 0)]),
        };
        let named = ["before", "after"].map(|name| {
            let which = kobo_dom::select::PseudoElement {
                name: name.into(),
                arg: None,
            };
            cascade::pseudo(self.vm, &Rc::new(which))
        });
        while let Some(s) = work.pop() {
            if self.is_over() {
                work.push(s);
                break;
            }
            match s {
                Step::End(depth) => c.end(depth),
                Step::After(n, depth) => self.say(&mut c, (n, 1, named[1]), depth, &all),
                Step::Enter(n, depth) => {
                    let Some(r) = self.b.rec(n) else { continue };
                    if r.dress.as_ref().is_none_or(|d| d.shows == Shows::None)
                        || !page(self.vm).dom.is_element(n)
                    {
                        continue;
                    }
                    let is_alone = r.dress.as_ref().is_some_and(|d| d.counts_alone);
                    self.step(&mut c, (n, 0), depth);
                    if is_alone {
                        c.close_in(depth);
                    }
                    if let Some(dress) = all.get(&(n, 2)) {
                        self.say_sign(&mut c, n, dress);
                    }
                    self.say(&mut c, (n, 0, named[0]), depth + 1, &all);
                    work.push(Step::End(depth + 1));
                    work.push(Step::After(n, depth + 1));
                    let at = work.len();
                    let kids = flat_kids(&page(self.vm).dom, n);
                    work.extend(kids.into_iter().map(|k| Step::Enter(k, depth + 1)));
                    work[at..].reverse();
                }
            }
        }
        // Those made while this was written are the same ones.
        self.b.counted = all;
        let how = match work.is_empty() {
            true => Count::Done,
            false => Count::Begun(c, work),
        };
        self.b.counts.insert(doc, how);
    }
    /// What an element or pseudo-element does to the counters.
    fn step(&mut self, c: &mut Counters, k: Key, depth: usize) {
        let names = cascade::names(self.vm, k);
        let mut own = |id: u16, usual: i32| {
            if !names.has(id) {
                return Vec::new();
            }
            // All lists say something here. Mostly it is written out in a rule
            // for many, and need not be worked out for each of them.
            match cascade::plain(self.vm, k, id) {
                Some(t) if !t.contains('(') => pairs(&t, usual),
                _ => pairs(&cascade::value(self.vm, k, id), usual),
            }
        };
        let [reset, increment, set] = *IDS;
        let resets = own(reset, 0);
        let more = own(increment, 1);
        let sets = own(set, 0);
        let is_list = resets.iter().any(|r| r.0 == "list-item");
        for (n, v) in resets {
            c.begin(&n, depth, v);
        }
        if k.1 == 0 {
            let e = page(self.vm).dom.element(k.0);
            let kind = e.filter(|e| e.name.ns == ns!(html)).map(|e| &*e.name.local);
            if matches!(kind, Some("ol" | "ul" | "menu")) {
                if !is_list {
                    c.begin("list-item", depth, 0);
                }
            } else if kind == Some("li") && !more.iter().any(|m| m.0 == "list-item") {
                let n = lists::number(self.vm, k.0);
                c.change("list-item", depth, |_| n);
            }
        }
        for (n, by) in more {
            c.change(&n, depth, |v| v.saturating_add(by));
        }
        for (n, v) in sets {
            c.change(&n, depth, |_| v);
        }
    }
    fn say(
        &mut self,
        c: &mut Counters,
        (n, i, which): (NodeId, usize, u16),
        depth: usize,
        all: &QuickMap<(NodeId, u8), Rc<Dress>>,
    ) {
        let Some(id) = self.b.rec(n).and_then(|r| r.made()[i]) else {
            return;
        };
        let k = (n, which);
        self.step(c, k, depth);
        let Some(dress) = all.get(&(n, i as u8)) else {
            return;
        };
        // A long rule can match thousands of boxes. Bound the content
        // before scanning it for quotes on every one of them.
        let content = super::within(&page(self.vm).dom, &dress.content);
        let quotes = match content.contains("-quote") {
            true => quotes(self.vm, k),
            false => Vec::new(),
        };
        let text = written(self.vm, n, content, c, &quotes);
        let text = super::bounded(&page(self.vm).dom, text);
        self.own_text(n, id, &text, dress);
    }
}
impl Work<'_> {
    /// The same for the mark of an item of a list.
    fn say_sign(&mut self, c: &mut Counters, n: NodeId, dress: &Dress) {
        let text = written(self.vm, n, &dress.content, c, &[]);
        let text = super::bounded(&page(self.vm).dom, text);
        let id = self.b.rec(n).and_then(|r| r.made()[2]);
        let Some(d) = self.doc_of(n) else { return };
        if let Some(id) = id {
            d.flow
                .set_kind(id, kobo_flow::Kind::Text(text.as_str().into()));
        }
        if let Some(s) = d.signs.get_mut(&n) {
            s.says = lists::Says::Text(text);
        }
    }
}
/// The pairs of marks, the outermost first.
fn quotes(vm: &mut Vm, k: Key) -> Vec<[String; 2]> {
    let t = cascade::named(vm, k, "quotes");
    match &*t {
        "none" => return Vec::new(),
        "auto" | "match-parent" => {
            return vec![
                ["\u{201c}".into(), "\u{201d}".into()],
                ["\u{2018}".into(), "\u{2019}".into()],
            ]
        }
        _ => {}
    }
    let toks = tokens(&t);
    let all: Vec<String> = toks
        .iter()
        .filter_map(|t| match &t.t {
            Token::Str(s) => Some(s.to_string()),
            _ => None,
        })
        .collect();
    let pair = |p: &[String]| Some([p.first()?.clone(), p.get(1)?.clone()]);
    all.chunks(2).filter_map(pair).collect()
}
fn written(vm: &mut Vm, n: NodeId, t: &str, c: &mut Counters, quotes: &[[String; 2]]) -> String {
    let toks = tokens(t);
    let mut cur = Cur::new(&toks);
    let mut out = String::new();
    let mark = |depth: usize, side: usize| {
        let q = quotes.get(depth).or(quotes.last());
        q.map_or("", |q| &q[side])
    };
    while !cur.done() {
        if let Some(name) = cur.function() {
            let Some(inner) = cur.enter() else { break };
            match &*name {
                "attr" => out += &super::attribute(&page(vm).dom, n, &inner),
                "counter" | "counters" => out += &counter(vm, n, &inner, name == "counters", c),
                _ => {}
            }
            continue;
        }
        match cur.next() {
            Some(Token::Str(s)) => out += s,
            Some(Token::Ident(w)) => match &*w.to_ascii_lowercase() {
                "open-quote" => {
                    out += mark(c.quotes, 0);
                    c.quotes += 1;
                }
                "close-quote" if c.quotes > 0 => {
                    c.quotes -= 1;
                    out += mark(c.quotes, 1);
                }
                "no-open-quote" => c.quotes += 1,
                "no-close-quote" => c.quotes = c.quotes.saturating_sub(1),
                _ => {}
            },
            Some(Token::Delim('/')) => break,
            _ => {}
        }
    }
    out
}
fn counter(vm: &mut Vm, n: NodeId, args: &Cur, all: bool, c: &Counters) -> String {
    let parts = crate::scene::read::parts(args.toks);
    let word = |i: usize| match parts.get(i)?.peek() {
        Some(Token::Ident(w)) => Some(w.to_string()),
        _ => None,
    };
    let Some(name) = word(0) else {
        return String::new();
    };
    let between = match parts.get(1).and_then(|c| c.peek()) {
        Some(Token::Str(s)) if all => s.to_string(),
        _ => String::new(),
    };
    let style = word(if all { 2 } else { 1 }).unwrap_or_else(|| "decimal".into());
    let doc = page(vm).dom.node(n).doc;
    // Only names that a page gave itself are told apart by their size.
    let own = match &*style {
        "decimal" => None,
        s => Numerals::named(vm, doc, s),
    };
    let style = style.to_ascii_lowercase();
    let mut one = |v: i32| match (&*style, &own) {
        (_, Some(own)) => own.write(vm, doc, v),
        ("none", _) => String::new(),
        ("disc", _) => "\u{2022}".into(),
        ("circle", _) => "\u{25e6}".into(),
        ("square", _) => "\u{25aa}".into(),
        (s, _) => lists::written(v, s),
    };
    let values = c.values(&name);
    match values.last() {
        None => one(0),
        Some(l) if !all => one(l.1),
        _ => values
            .iter()
            .map(|v| one(v.1))
            .collect::<Vec<_>>()
            .join(&between),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_counter_that_is_begun_within_another_counts_by_itself() {
        let mut c = Counters::default();
        c.begin("s", 1, 0);
        c.change("s", 2, |v| v + 1);
        c.begin("s", 3, 0);
        c.change("s", 3, |v| v + 1);
        c.change("s", 3, |v| v + 1);
        let now = |c: &Counters| c.values("s").iter().map(|v| v.1).collect::<Vec<_>>();
        assert_eq!(now(&c), [1, 2]);
        c.end(3);
        c.change("s", 2, |v| v + 1);
        assert_eq!(now(&c), [2]);
    }
    #[test]
    fn what_is_counted_within_a_wall_is_not_told_outside() {
        let mut c = Counters::default();
        c.change("s", 1, |v| v + 7);
        c.quotes = 1;
        c.close_in(1);
        c.quotes += 1;
        let now = |c: &Counters| c.values("s").iter().map(|v| v.1).collect::<Vec<_>>();
        assert_eq!(now(&c), [7], "it can be read there");
        c.change("s", 2, |v| v + 1);
        c.change("s", 2, |v| v + 1);
        assert_eq!(now(&c), [7, 2]);
        c.end(3);
        assert_eq!((now(&c), c.quotes), (vec![7, 2], 2));
        c.end(2);
        assert_eq!((now(&c), c.quotes), (vec![7], 1));
        c.change("s", 1, |v| v + 1);
        assert_eq!(now(&c), [8]);
    }
    #[test]
    fn a_list_of_counters_has_a_number_for_those_that_have_one() {
        let want = [("a".to_string(), 1), ("b".to_string(), 5)];
        assert_eq!(pairs("a b 5", 1), want);
    }
    #[test]
    fn a_picture_that_is_put_there_may_have_quotes_in_its_address() {
        let t = r#"url("data:image/svg+xml,<svg width=\"9\"/>") / "a sign""#;
        let is = crate::boxes::picture_in(t);
        assert_eq!(is.as_deref(), Some("data:image/svg+xml,<svg width=\"9\"/>"));
        assert_eq!(crate::boxes::picture_in("\"url(x)\""), None);
    }
}
