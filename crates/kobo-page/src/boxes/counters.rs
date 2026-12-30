//! Counters and quotation marks in what styles put before and after elements.
//!
//! What a counter says hangs on everything before it in the page, so the texts
//! are only put together once all boxes are there, in one walk from the start.
//! Pages without counters never come here.

use super::look::Dress;
use super::numerals::Numerals;
use super::{boxed_kids, lists, Shows, Work};
use crate::css::cascade::{self, Key};
use crate::css::props;
use crate::css::value::{tokens, Cur};
use crate::page::page;
use kobo_dom::token::Token;
use kobo_dom::NodeId;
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
    /// The values of each name, the innermost last.
    all: HashMap<String, Vec<One>>,
    /// The names that were begun at each depth.
    begun: Vec<Vec<String>>,
    quotes: usize,
    /// The elements around here that keep to themselves what is counted in
    /// them: how deep each is, and how many quotations were open before it.
    walls: Vec<(usize, usize)>,
    /// Where those begin that go down to nothing without saying from where,
    /// once somebody has asked.
    starts: Option<Starts>,
    /// What is found out about them, while one walks the page for that alone.
    sums: Option<Vec<(Key, String, Sum)>>,
}
type Starts = HashMap<(Key, String), i32>;
/// One counter of a name.
struct One {
    /// How deep the element is that began it.
    depth: usize,
    value: i32,
    /// Items of a list count down by themselves.
    reversed: bool,
    /// Where it is among the sums.
    sum: Option<usize>,
}
/// What the elements that change a counter come to, for one that is to end at
/// nothing, or where it is first set.
#[derive(Default)]
struct Sum {
    all: i64,
    last: i64,
    is_done: bool,
}
impl Sum {
    fn add(&mut self, by: i64, set: Option<i32>) {
        if self.is_done {
            return;
        }
        if by != 0 {
            self.last = by.saturating_neg();
        }
        let more = set.map_or(by.saturating_neg(), i64::from);
        self.all = self.all.saturating_add(more);
        self.is_done = set.is_some();
    }
    fn start(&self) -> i32 {
        let v = self.all.saturating_add(self.last);
        v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}
impl Counters {
    fn begin(&mut self, name: &str, depth: usize, value: i32) {
        self.begin_one(
            name,
            One {
                depth,
                value,
                reversed: false,
                sum: None,
            },
        );
    }
    fn begin_one(&mut self, name: &str, one: One) {
        let depth = one.depth;
        let list = self.all.entry(name.to_string()).or_default();
        match list.last_mut().filter(|l| l.depth == depth) {
            // One of an element beside it is replaced.
            Some(l) => *l = one,
            None => {
                list.push(one);
                if self.begun.len() <= depth {
                    self.begun.resize(depth + 1, Vec::new());
                }
                self.begun[depth].push(name.to_string());
            }
        }
    }
    fn change(&mut self, name: &str, depth: usize, f: impl Fn(i32) -> i32) {
        // One that was begun outside of a wall can be read, but not changed.
        let last = self.all.get(name).and_then(|l| l.last());
        if last.is_none_or(|l| self.is_walled(name, l)) {
            self.begin(name, depth, 0);
        }
        if let Some(l) = self.all.get_mut(name).and_then(|l| l.last_mut()) {
            l.value = f(l.value);
        }
    }
    fn is_reversed(&self, name: &str) -> bool {
        // Within a wall another one is begun, which counts up.
        let last = self.all.get(name).and_then(|l| l.last());
        last.is_some_and(|l| l.reversed && !self.is_walled(name, l))
    }
    /// Whether a counter was begun outside of the innermost wall. A list that
    /// is a wall itself still says where its items begin.
    fn is_walled(&self, name: &str, one: &One) -> bool {
        let wall = self.walls.last().map(|w| w.0);
        wall.is_some_and(|w| one.depth < w || one.depth == w && name != ITEMS)
    }
    /// What an element does to its innermost counters, for the sums.
    fn note(&mut self, depth: usize, more: &[Change], sets: &[Change]) {
        let mut names: Vec<&str> = Vec::new();
        for c in more.iter().chain(sets) {
            if !names.contains(&&*c.name) {
                names.push(&c.name);
            }
        }
        for name in names {
            // One that nobody began is begun by who changes it.
            self.change(name, depth, |v| v);
            let of = |all: &[Change]| -> Vec<i32> {
                let own = all.iter().filter(|c| c.name == name);
                own.map(|c| c.by.unwrap_or(0)).collect()
            };
            let by: i64 = of(more).into_iter().map(i64::from).sum();
            let one = self.all.get(name).and_then(|l| l.last());
            let Some(at) = one.and_then(|o| o.sum) else {
                continue;
            };
            if let Some(s) = self.sums.as_mut().and_then(|s| s.get_mut(at)) {
                s.2.add(by, of(sets).last().copied());
            }
        }
    }
    /// What is in an element at this depth does not count for others.
    fn close_in(&mut self, depth: usize) {
        self.walls.push((depth, self.quotes));
    }
    /// All elements at this depth within one other are done.
    pub(super) fn end(&mut self, depth: usize) {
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
    fn values(&self, name: &str) -> &[One] {
        self.all.get(name).map_or(&[], |l| &l[..])
    }
}
/// The numbers of what is asked of every element, looked up once.
static IDS: LazyLock<[u16; 4]> = LazyLock::new(|| {
    [
        "counter-reset",
        "counter-increment",
        "counter-set",
        "display",
    ]
    .map(props::id)
});

/// The name of a counter with what is done to it.
#[derive(Clone, PartialEq, Debug)]
struct Change {
    name: String,
    /// `None` for `reversed()` without a number.
    by: Option<i32>,
    reversed: bool,
}
/// `name 2 other -1`, with what a missing number means.
fn changes(t: &str, usual: i32) -> Vec<Change> {
    let toks = tokens(t);
    let mut cur = Cur::new(&toks);
    let mut out: Vec<Change> = Vec::new();
    while !cur.done() {
        if cur.function().is_some() {
            let Some(mut inner) = cur.enter() else { break };
            if let Some(Token::Ident(w)) = inner.next() {
                out.push(Change {
                    name: w.to_string(),
                    by: None,
                    reversed: true,
                });
            }
            continue;
        }
        match cur.next() {
            Some(Token::Ident(w)) if !w.eq_ignore_ascii_case("none") => out.push(Change {
                name: w.to_string(),
                by: Some(usual),
                reversed: false,
            }),
            Some(Token::Number(n)) => {
                if let Some(l) = out.last_mut() {
                    l.by = Some(n.value as i32);
                }
            }
            _ => {}
        }
    }
    out
}
const ITEMS: &str = "list-item";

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
    Slot(NodeId, usize, usize),
    /// The buttons and marks that stand after an element and scroll it.
    Beside(NodeId, usize),
    End(usize),
}
impl Work<'_> {
    /// Writes the texts of a document that hold counters or quotation marks.
    pub(super) fn count(&mut self, doc: NodeId) {
        let all = std::mem::take(&mut self.b.counted);
        let dom = &page(self.vm).dom;
        let numbers = self.b.docs.get(&doc).is_some_and(|d| d.numbers.is_some());
        if !numbers && !all.keys().any(|k| dom.node(k.0).doc == doc) {
            self.b.counted = all;
            return;
        }
        let Some(root) = page(self.vm).dom.document_element(doc) else {
            self.b.counted = all;
            return;
        };
        let had = self.b.counts.remove(&doc);
        if let (None, Some(d)) = (&had, self.b.docs.get_mut(&doc)) {
            // Those of items that are gone are not kept.
            if let Some(all) = &mut d.numbers {
                all.clear();
                d.made_numbers.clear();
            }
        }
        let (mut c, mut work) = match had {
            Some(Count::Done) => (Counters::default(), Vec::new()),
            Some(Count::Begun(c, work)) => (c, work),
            None => (Counters::default(), vec![Step::Enter(root, 0)]),
        };
        let named = named(self.vm);
        while let Some(s) = work.pop() {
            if self.is_over() {
                work.push(s);
                break;
            }
            match s {
                Step::End(depth) => c.end(depth),
                Step::After(n, depth) => {
                    self.say(&mut c, (n, 4, named[4]), depth, &all);
                    self.say(&mut c, (n, 1, named[1]), depth, &all);
                }
                Step::Slot(n, i, depth) => self.say(&mut c, (n, i, named[i]), depth, &all),
                Step::Beside(n, depth) => self.say_beside(&mut c, n, depth, false, &all),
                Step::Enter(n, depth) => {
                    let Some(shows) = self.shows(n) else { continue };
                    if self.b.parts.contains_key(&n) {
                        self.say_beside(&mut c, n, depth, true, &all);
                        work.push(Step::Beside(n, depth));
                    }
                    if shows == Shows::Contents {
                        // It has no box, and only what is in it counts, as if
                        // that stood in its place.
                        self.say(&mut c, (n, 0, named[0]), depth, &all);
                        work.push(Step::After(n, depth));
                        self.kids_of(n, depth, &mut work);
                        continue;
                    }
                    self.step(&mut c, (n, 0), depth);
                    if self.counts_alone(n) {
                        c.close_in(depth);
                    }
                    if let Some(dress) = all.get(&(n, 2)) {
                        self.say_sign(&mut c, (n, named[2]), dress);
                    } else if numbers {
                        self.say_number(&c, n);
                    }
                    self.say(&mut c, (n, 3, named[3]), depth + 1, &all);
                    self.say(&mut c, (n, 0, named[0]), depth + 1, &all);
                    work.push(Step::End(depth + 1));
                    work.push(Step::After(n, depth + 1));
                    self.kids_of(n, depth + 1, &mut work);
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
    /// How an element shows, `None` for one that does not and for a text.
    fn shows(&mut self, n: NodeId) -> Option<Shows> {
        let shows = self.b.rec(n)?.dress.as_ref()?.shows;
        (shows != Shows::None && page(self.vm).dom.is_element(n)).then_some(shows)
    }
    /// Whether what is counted in an element is nothing to those outside.
    fn counts_alone(&self, n: NodeId) -> bool {
        let dress = self.b.rec(n).and_then(|r| r.dress.as_ref());
        dress.is_some_and(|d| d.counts_alone)
    }
    fn kids_of(&mut self, n: NodeId, depth: usize, work: &mut Vec<Step>) {
        let dom = &page(self.vm).dom;
        let mut kids = boxed_kids(dom, n).into_iter();
        let Some(slot) = self
            .b
            .rec(n)
            .and_then(|r| r.more.as_ref()?.details.as_ref())
        else {
            work.extend(kids.rev().map(|k| Step::Enter(k, depth)));
            return;
        };
        // Just like boxes_in, count the summary before the content slot.
        let summary = match kids.as_slice().first() {
            Some(&k) if cascade::first_summary(dom, k) => kids.next(),
            _ => None,
        };
        let boxed = slot.shows == Shows::Box;
        let within = depth + usize::from(boxed);
        if boxed {
            work.push(Step::End(within));
        }
        if slot.shows != Shows::None && !slot.look.skips_contents {
            work.push(Step::Slot(n, super::SLOT_AFTER, within));
            work.extend(kids.rev().map(|k| Step::Enter(k, within)));
            work.push(Step::Slot(n, super::SLOT_BEFORE, within));
        }
        if boxed {
            work.push(Step::Slot(n, super::DETAILS, depth));
        }
        work.extend(summary.map(|k| Step::Enter(k, depth)));
    }
    /// Where the counters of a document begin that go down to nothing. One walk
    /// tells it for all of them, as each hangs only on what comes after it.
    fn starts(&mut self, doc: NodeId) -> Starts {
        let Some(root) = page(self.vm).dom.document_element(doc) else {
            return Starts::default();
        };
        let named = named(self.vm);
        let mut c = Counters {
            sums: Some(Vec::new()),
            ..Counters::default()
        };
        let mut work = vec![Step::Enter(root, 0)];
        while let Some(s) = work.pop() {
            match s {
                Step::End(depth) => c.end(depth),
                Step::After(n, depth) => {
                    self.step_made(&mut c, (n, 4, named[4]), depth);
                    self.step_made(&mut c, (n, 1, named[1]), depth);
                }
                Step::Slot(n, i, depth) => self.step_made(&mut c, (n, i, named[i]), depth),
                // The marks that scroll a box count nothing down.
                Step::Beside(..) => {}
                Step::Enter(n, depth) => {
                    let Some(shows) = self.shows(n) else { continue };
                    let mut within = depth;
                    if shows != Shows::Contents {
                        self.step(&mut c, (n, 0), depth);
                        if self.counts_alone(n) {
                            c.close_in(depth);
                        }
                        within += 1;
                        work.push(Step::End(within));
                    }
                    self.step_made(&mut c, (n, 3, named[3]), within);
                    self.step_made(&mut c, (n, 0, named[0]), within);
                    work.push(Step::After(n, within));
                    self.kids_of(n, within, &mut work);
                }
            }
        }
        let sums = c.sums.unwrap_or_default();
        let start = |(k, name, sum): (Key, String, Sum)| ((k, name), sum.start());
        sums.into_iter().map(start).collect()
    }
    fn step_made(&mut self, c: &mut Counters, (n, i, which): (NodeId, usize, u16), depth: usize) {
        if self.b.rec(n).and_then(|r| r.made()[i]).is_some() {
            self.step(c, (n, which), depth);
        }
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
                Some(t) if !t.contains('(') => changes(&t, usual),
                _ => changes(&cascade::value(self.vm, k, id), usual),
            }
        };
        let [reset, increment, set, display] = *IDS;
        let resets = own(reset, 0);
        let mut more = own(increment, 1);
        let sets = own(set, 0);
        for r in resets {
            let mut one = One {
                depth,
                value: r.by.unwrap_or(0),
                reversed: r.reversed,
                sum: None,
            };
            if r.by.is_none() {
                match &mut c.sums {
                    Some(all) => {
                        one.sum = Some(all.len());
                        all.push((k, r.name.clone(), Sum::default()));
                    }
                    None => one.value = self.start_of(c, k, &r.name),
                }
            }
            c.begin_one(&r.name, one);
        }
        // An item of a list counts by itself, unless it says how.
        if names.has(display) && !more.iter().any(|m| m.name == ITEMS) {
            let shown = match cascade::plain(self.vm, k, display) {
                Some(t) => t.contains(ITEMS),
                None => cascade::value(self.vm, k, display).contains(ITEMS),
            };
            if shown {
                more.push(Change {
                    name: ITEMS.into(),
                    by: Some(if c.is_reversed(ITEMS) { -1 } else { 1 }),
                    reversed: false,
                });
            }
        }
        if c.sums.is_some() {
            return c.note(depth, &more, &sets);
        }
        for m in more {
            // What would be too large is left as it is.
            let by = m.by.unwrap_or(0);
            c.change(&m.name, depth, |v| v.checked_add(by).unwrap_or(v));
        }
        for s in sets {
            c.change(&s.name, depth, |_| s.by.unwrap_or(0));
        }
    }
    fn start_of(&mut self, c: &mut Counters, k: Key, name: &str) -> i32 {
        if c.starts.is_none() {
            let doc = page(self.vm).dom.node(k.0).doc;
            c.starts = Some(self.starts(doc));
        }
        let at = (k, name.to_string());
        let start = c.starts.as_ref().and_then(|s| s.get(&at));
        start.copied().unwrap_or(0)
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
        self.say_in(c, (n, i as u8), (id, which), depth, all);
    }
    /// Writes the text of any box that styles make for an element.
    pub(super) fn say_in(
        &mut self,
        c: &mut Counters,
        at: (NodeId, u8),
        (id, which): (kobo_flow::Id, u16),
        depth: usize,
        all: &QuickMap<(NodeId, u8), Rc<Dress>>,
    ) {
        let n = at.0;
        let k = (n, which);
        self.step(c, k, depth);
        if let (Some(i), Some(d)) = (c.values(ITEMS).last().map(|v| v.value), self.doc_of(n)) {
            let is_item = |d: &Rc<Dress>| d.item && lists::has_numbers(&d.list.kind);
            if d.numbers.is_some() && d.made.get(&id).is_some_and(is_item) {
                d.made_numbers.insert(id, i);
            }
        }
        let Some(dress) = all.get(&at) else {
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
    fn say_sign(&mut self, c: &mut Counters, k: Key, dress: &Dress) {
        let n = k.0;
        let quotes = match dress.content.contains("-quote") {
            true => quotes(self.vm, k),
            false => Vec::new(),
        };
        let text = written(self.vm, n, &dress.content, c, &quotes);
        let text = super::bounded(&page(self.vm).dom, text);
        let id = self.b.rec(n).and_then(|r| r.made()[2]);
        if let Some(id) = id {
            self.own_text(n, id, &text, dress);
        }
        let Some(d) = self.doc_of(n) else { return };
        if let Some(s) = d.signs.get_mut(&n) {
            s.says = lists::Says::Text(text);
        }
    }
    /// The number of an item in a document whose lists are not counted in the
    /// usual way.
    fn say_number(&mut self, c: &Counters, n: NodeId) {
        let Some(dress) = self.b.rec(n).and_then(|r| r.dress.clone()) else {
            return;
        };
        let kind = &dress.list.kind;
        if !dress.item || !lists::has_numbers(kind) {
            return;
        }
        let Some(i) = c.values(ITEMS).last().map(|v| v.value) else {
            return;
        };
        let inside = self.b.rec(n).and_then(|r| r.made()[2]);
        let text = inside.map(|_| lists::numbered(self.vm, n, kind, i));
        let Some(d) = self.doc_of(n) else { return };
        if let Some(all) = &mut d.numbers {
            all.insert(n, i);
        }
        let is_usual = |s: &lists::Sign| matches!(s.says, lists::Says::Usual);
        if let (Some(id), Some(t)) = (inside, text) {
            if d.signs.get(&n).is_none_or(is_usual) {
                let own = d.signs.get(&n).map(|s| s.dress.clone());
                let dress = own.unwrap_or_else(|| lists::dress(self.vm, None, &dress));
                self.own_text(n, id, &t, &dress);
            }
        }
    }
}
/// The numbers that styles know the boxes in [`super::EXTRAS`] by.
fn named(vm: &mut Vm) -> [u16; super::EXTRAS.len()] {
    super::EXTRAS.map(|name| {
        let which = kobo_dom::select::PseudoElement {
            name: name.into(),
            arg: None,
        };
        cascade::pseudo(vm, &Rc::new(which))
    })
}
/// The pairs of marks, the outermost first.
fn quotes(vm: &mut Vm, k: Key) -> Vec<[String; 2]> {
    let t = cascade::named(vm, k, "quotes");
    match &*t {
        "none" => return Vec::new(),
        "auto" | "match-parent" => return super::quotes::usual(vm, k.0),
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
    let at = if all { 2 } else { 1 };
    let style = word(at).unwrap_or_else(|| "decimal".into());
    let doc = page(vm).dom.node(n).doc;
    let signs = parts.get(at).and_then(|c| c.clone().enter());
    // Only names that a page gave itself are told apart by their size.
    let own = match &*style {
        _ if signs.is_some() => signs.map(|s| Numerals::of_those(&s)),
        "decimal" => None,
        s => Numerals::named(vm, doc, s),
    };
    let style = super::numerals::usual_name(&style);
    let mut one = |v: i32| match (&own, lists::shape(&style)) {
        (Some(own), _) => own.write(vm, doc, v),
        (_, Some(sign)) => sign.into(),
        _ if *style == *"none" => String::new(),
        _ => lists::written(v, &style),
    };
    let values = c.values(&name);
    match values.last() {
        None => one(0),
        Some(l) if !all => one(l.value),
        _ => values
            .iter()
            .map(|v| one(v.value))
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
        let now = |c: &Counters| c.values("s").iter().map(|v| v.value).collect::<Vec<_>>();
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
        let now = |c: &Counters| c.values("s").iter().map(|v| v.value).collect::<Vec<_>>();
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
        // The items of a list go by it even where it keeps all else in.
        c.begin(ITEMS, 1, 3);
        c.close_in(1);
        c.change(ITEMS, 2, |v| v + 1);
        let items: Vec<i32> = c.values(ITEMS).iter().map(|v| v.value).collect();
        assert_eq!(items, [4]);
    }
    #[test]
    fn a_list_of_counters_has_a_number_for_those_that_have_one() {
        let of = |t: &str, usual| -> Vec<_> {
            let all = changes(t, usual).into_iter();
            all.map(|c| (c.name, c.by, c.reversed)).collect()
        };
        let one = |n: &str, by, back| (n.to_string(), by, back);
        assert_eq!(
            of("a b 5", 1),
            [one("a", Some(1), false), one("b", Some(5), false)]
        );
        let back = [one("a", None, true), one("b", Some(4), true)];
        assert_eq!(of("reversed(a) reversed(b) 4", 0), back);
        assert!(of("none", 0).is_empty());
    }
    #[test]
    fn a_counter_that_ends_at_nothing_begins_with_all_that_is_taken_away() {
        let start = |all: &[(i64, Option<i32>)]| {
            let mut s = Sum::default();
            all.iter().for_each(|a| s.add(a.0, a.1));
            s.start()
        };
        assert_eq!(start(&[(-1, None); 3]), 4);
        assert_eq!(start(&[(-3, None), (-1, None), (-8, None)]), 20);
        // Nothing after one that is set counts.
        assert_eq!(
            start(&[(-1, None), (-1, None), (-1, Some(7)), (-1, None)]),
            10
        );
        assert_eq!(start(&[]), 0);
    }
    #[test]
    fn a_picture_that_is_put_there_may_have_quotes_in_its_address() {
        let t = r#"url("data:image/svg+xml,<svg width=\"9\"/>") / "a sign""#;
        let is = crate::boxes::picture_in(t);
        assert_eq!(is.as_deref(), Some("data:image/svg+xml,<svg width=\"9\"/>"));
        assert_eq!(crate::boxes::picture_in("\"url(x)\""), None);
    }
}
