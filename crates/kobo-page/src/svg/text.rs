//! Where each letter of a text in a drawing stands. Charts measure their labels
//! before they place them, so the widths come from the fonts themselves.

use super::shape::{self, length, moved_by, shown, Outline};
use super::{is, outer};
use crate::css::cascade;
use crate::page::{page, Part};
use crate::rect::Rect;
use kobo_dom::{ns, Data, LocalName, NodeId};
use kobo_flow::style::Font;
use kobo_flow::text::{width, Fonts};
use kobo_js::Vm;
use kobo_paint::FontBook;
use std::any::Any;
use std::ops::Range;
use std::rc::Rc;

type P = (f64, f64);

/// One letter as scripts count them, in units of 16 bits. Those that are drawn
/// as one, such as a letter with its accent, share the place and the width of
/// the first of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Sign {
    /// The first of those it is drawn with.
    pub first: usize,
    /// Where the line it stands on begins.
    pub at: P,
    /// How far all of them go along the line together.
    pub wide: f64,
    /// How the line is turned, in degrees.
    pub turn: f64,
    /// How far the line of the letters is below that of the text.
    pub shift: f64,
    pub up: f64,
    pub down: f64,
    pub leftward: bool,
    /// It would stand beyond the end of the path it goes along, and is not
    /// drawn.
    pub is_gone: bool,
}
impl Sign {
    fn along(&self) -> P {
        let (s, c) = self.turn.to_radians().sin_cos();
        (c, s)
    }
    /// The point so far along the line and so far below it.
    fn there(&self, x: f64, y: f64) -> P {
        // A quarter turn leaves no dust.
        let near = |v: f64| if v.abs() < 1e-12 { 0.0 } else { v };
        let (c, s) = self.along();
        let (c, s) = (near(c), near(s));
        (self.at.0 + c * x - s * y, self.at.1 + s * x + c * y)
    }
    /// Where a reader comes to it and where they leave it.
    pub fn ends(&self) -> [P; 2] {
        let all = [self.there(0.0, 0.0), self.there(self.wide, 0.0)];
        match self.leftward {
            true => [all[1], all[0]],
            false => all,
        }
    }
    pub fn corners(&self) -> [P; 4] {
        let (top, low) = (self.shift - self.up, self.shift + self.down);
        [
            self.there(0.0, top),
            self.there(self.wide, top),
            self.there(self.wide, low),
            self.there(0.0, low),
        ]
    }
    pub fn holds(&self, (x, y): P) -> bool {
        if self.is_gone {
            return false;
        }
        let (c, s) = self.along();
        let (x, y) = (x - self.at.0, y - self.at.1);
        let (x, y) = (c * x + s * y, c * y - s * x);
        let (top, low) = (self.shift - self.up, self.shift + self.down);
        (0.0..=self.wide).contains(&x) && (top..=low).contains(&y)
    }
}
/// A text with all that is in it.
#[derive(Default)]
pub struct Laid {
    pub signs: Vec<Sign>,
    /// Which of them stand in each element, those further out first.
    pub parts: Vec<(NodeId, Range<usize>)>,
    /// The text each of them is from, and which of its letters it is.
    pub from: Vec<(NodeId, u32)>,
}
impl Laid {
    /// The places in the page before a letter of an element and after so many
    /// more.
    pub fn between(&self, n: NodeId, at: usize, many: usize) -> Option<[(NodeId, u32); 2]> {
        let own = self.parts.iter().find(|p| p.0 == n)?.1.clone();
        let own = self.from.get(own)?;
        let first = *own.get(at)?;
        if many == 0 {
            return Some([first; 2]);
        }
        let last = own.get(at.saturating_add(many - 1)).or(own.last())?;
        Some([first, (last.0, last.1 + 1)])
    }
    /// The letters of a node of text, each run of them that stands on one line
    /// by its corners.
    pub fn runs_of(&self, n: NodeId, letters: Range<u32>) -> Vec<Outline> {
        let mut out: Vec<Outline> = Vec::new();
        let mut before: Option<&Sign> = None;
        for (i, s) in self.signs.iter().enumerate() {
            let is_in = |f: &(NodeId, u32)| f.0 == n && letters.contains(&f.1);
            if s.is_gone || !self.from.get(i).is_some_and(is_in) {
                continue;
            }
            // What is drawn as one sign is there once, though only a part of
            // it may be asked for.
            let known = before.is_some_and(|b| b.first == s.first);
            if known {
                continue;
            }
            let near = |a: P, b: P| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
            let goes_on = before.is_some_and(|b| {
                let [ends, own] = [b.ends(), s.ends()];
                b.turn == s.turn && b.shift == s.shift && near(ends[1], own[0])
            });
            let corners = s.corners().to_vec();
            match out.last_mut().filter(|_| goes_on) {
                Some(run) => run.0.push(corners),
                None => out.push(Outline(vec![corners])),
            }
            before = Some(s);
        }
        out
    }
    /// The place in the text that is nearest to a point on one of the letters.
    pub fn place_at(&self, p: P) -> Option<(NodeId, u32)> {
        let i = self.signs.iter().rposition(|s| s.holds(p))?;
        let s = &self.signs[i];
        let ends = s.ends();
        let far = |e: P| (e.0 - p.0).hypot(e.1 - p.1);
        let (n, at) = *self.from.get(s.first)?;
        Some(match far(ends[0]) <= far(ends[1]) {
            true => (n, at),
            false => {
                let (n, last) = *self.from.get(i)?;
                (n, last + 1)
            }
        })
    }
    pub fn part(&self, n: NodeId) -> &[Sign] {
        let of = self.parts.iter().find(|p| p.0 == n);
        of.map_or(&[], |p| &self.signs[p.1.clone()])
    }
    /// The sign that a letter of an element is drawn with.
    pub fn first_of(&self, n: NodeId, i: usize) -> &Sign {
        &self.signs[self.part(n)[i].first]
    }
    /// How long the text of some letters of an element is, without what moves
    /// them apart.
    pub fn long(&self, n: NodeId, of: Range<usize>) -> f64 {
        let start = self.parts.iter().find(|p| p.0 == n);
        let start = start.map_or(0, |p| p.1.start);
        // Letters that are drawn as one sign count for the first of them.
        let all = self.part(n).iter().enumerate().take(of.end).skip(of.start);
        let all = all.filter(|(i, s)| s.first == start + i);
        all.map(|(_, s)| s.wide).sum::<f64>() + 0.0
    }
    /// The element whose own letter this is.
    pub fn owner(&self, sign: usize) -> Option<NodeId> {
        let all = self.parts.iter().rev();
        all.filter(|p| p.1.contains(&sign))
            .min_by_key(|p| p.1.len())
            .map(|p| p.0)
    }
}

/// The text that was asked for last. Scripts ask for one letter after another.
#[derive(Default)]
struct Last(Option<(NodeId, Now, Rc<Laid>)>);
type Now = (u64, (u64, u32, u32));
impl Part for Last {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn is_text(tag: &str) -> bool {
    matches!(tag, "text" | "tspan" | "textPath" | "a")
}
/// The whole text that an element is in or is.
fn whole(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let dom = &page(vm).dom;
    let mut at = n;
    loop {
        if is(dom, at, "text") {
            return Some(at);
        }
        let e = dom.element(at).filter(|e| e.name.ns == ns!(svg))?;
        if !is_text(&e.name.local) {
            return None;
        }
        at = dom.composed_parent(at)?;
    }
}
/// The text around an element, laid out. Nothing for one that is not drawn.
pub fn of(vm: &mut Vm, n: NodeId) -> Rc<Laid> {
    let Some(top) = whole(vm, n) else {
        return Rc::default();
    };
    let sheets = cascade::sheets_now(vm);
    let now = (page(vm).dom.version, sheets);
    if let Some((of, then, laid)) = &page(vm).part::<Last>().0 {
        if *of == top && *then == now {
            return laid.clone();
        }
    }
    let laid = Rc::new(lay(vm, top));
    page(vm).part::<Last>().0 = Some((top, now, laid.clone()));
    laid
}
/// The boxes of the letters in an element.
pub fn cells(vm: &mut Vm, n: NodeId) -> Outline {
    let laid = of(vm, n);
    let all = laid.part(n).iter().enumerate();
    let first = laid
        .parts
        .iter()
        .find(|p| p.0 == n)
        .map_or(0, |p| p.1.start);
    let all = all.filter(|(i, s)| s.first == first + i && !s.is_gone);
    Outline(all.map(|(_, s)| s.corners().to_vec()).collect())
}
/// The box around one letter.
pub fn extent(s: &Sign) -> Rect {
    let all = s.corners();
    let low = |f: fn(&P) -> f64| all.iter().map(f).fold(f64::INFINITY, f64::min);
    let high = |f: fn(&P) -> f64| all.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    let (x, y) = (low(|p| p.0), low(|p| p.1));
    Rect::new(x, y, high(|p| p.0) - x, high(|p| p.1) - y)
}

/// The letters of a text as they are left once white space is done with.
struct Letters {
    text: String,
    /// The element each letter is in, by its number in `parts`.
    of: Vec<usize>,
    parts: Vec<(NodeId, Range<usize>)>,
    /// Where each of them is in the page.
    from: Vec<(NodeId, u32)>,
}
/// Whether white space is kept as it is.
fn keeps(vm: &mut Vm, n: NodeId) -> bool {
    let p = crate::css::props::id("white-space-collapse");
    let v = cascade::value(vm, (n, 0), p);
    if &*v != "collapse" {
        return v.starts_with("pre") || v.starts_with("break");
    }
    let dom = &page(vm).dom;
    let name = LocalName::from("space");
    let mut at = Some(n);
    while let Some(e) = at {
        if let Some(v) = dom.attr_ns(e, &ns!(xml), &name) {
            return &*v.to_str() == "preserve";
        }
        at = dom.parent(e);
    }
    false
}
fn gather(vm: &mut Vm, top: NodeId) -> Letters {
    enum Step {
        In(NodeId),
        Out(usize),
    }
    let mut out = Letters {
        text: String::new(),
        of: Vec::new(),
        parts: Vec::new(),
        from: Vec::new(),
    };
    let display = crate::css::props::id("display");
    let mut units = 0;
    // Those around the place that is looked at, and whether they keep space.
    let mut open: Vec<(usize, bool)> = Vec::new();
    // Where in the text and by its units the last space is that would go if
    // nothing came after it.
    let mut loose: Option<(usize, usize)> = None;
    let mut after_space = true;
    let mut work = vec![Step::In(top)];
    while let Some(step) = work.pop() {
        let n = match step {
            Step::In(n) => n,
            Step::Out(i) => {
                out.parts[i].1.end = units;
                open.pop();
                continue;
            }
        };
        match &page(vm).dom.node(n).data {
            Data::Text(t) | Data::CData(t) => {
                let Some(&(of, keeps)) = open.last() else {
                    continue;
                };
                let mut next = 0;
                for c in t.to_str().chars() {
                    let at = next;
                    next += c.len_utf16() as u32;
                    let is_space = matches!(c, ' ' | '\n' | '\t' | '\r' | '\u{c}');
                    if is_space && !keeps {
                        if after_space {
                            continue;
                        }
                        loose = Some((out.text.len(), units));
                    } else {
                        loose = None;
                    }
                    after_space = is_space && !keeps;
                    out.text.push(if is_space { ' ' } else { c });
                    units += c.len_utf16();
                    out.of.resize(units, of);
                    out.from.extend((at..next).map(|i| (n, i)));
                }
            }
            Data::Element(e) => {
                let tag = &*e.name.local;
                if e.name.ns != ns!(svg) || !is_text(tag) || (tag == "text" && n != top) {
                    continue;
                }
                let names = cascade::names(vm, (n, 0));
                if names.has(display) && &*cascade::value(vm, (n, 0), display) == "none" {
                    continue;
                }
                let keeps = keeps(vm, n);
                let i = out.parts.len();
                out.parts.push((n, units..units));
                open.push((i, keeps));
                work.push(Step::Out(i));
                let kids: Vec<NodeId> = page(vm).dom.children(n).collect();
                work.extend(kids.into_iter().rev().map(Step::In));
            }
            _ => {}
        }
    }
    // Space at the end is not there.
    if let Some((at, unit)) = loose {
        out.text.truncate(at);
        out.of.truncate(unit);
        out.from.truncate(unit);
        for p in &mut out.parts {
            p.1.start = p.1.start.min(unit);
            p.1.end = p.1.end.min(unit);
        }
    }
    out
}

/// What the attributes say of each letter.
#[derive(Clone, Copy, Default)]
struct Said {
    x: Option<f64>,
    y: Option<f64>,
    dx: f64,
    dy: f64,
    turn: Option<f64>,
}
fn lengths(vm: &mut Vm, n: NodeId, name: &str) -> Vec<f64> {
    let Some(text) = shown(vm, n, name) else {
        return Vec::new();
    };
    let parts = text.split(|c: char| c.is_ascii_whitespace() || c == ',');
    let parts = parts.filter(|p| !p.is_empty()).take(100_000);
    let mut out = Vec::new();
    for p in parts {
        match shape::read(vm, n, name, p) {
            Some(v) => out.push(v),
            None => return Vec::new(),
        }
    }
    out
}
fn said(vm: &mut Vm, l: &Letters) -> Vec<Said> {
    let mut all = vec![Said::default(); l.of.len()];
    for (n, range) in &l.parts {
        let to = &mut all[range.clone()];
        if to.is_empty() || is(&page(vm).dom, *n, "a") {
            continue;
        }
        if !is(&page(vm).dom, *n, "textPath") {
            for (s, v) in to.iter_mut().zip(lengths(vm, *n, "x")) {
                s.x = Some(v);
            }
            for (s, v) in to.iter_mut().zip(lengths(vm, *n, "y")) {
                s.y = Some(v);
            }
            for (s, v) in to.iter_mut().zip(lengths(vm, *n, "dx")) {
                s.dx = v;
            }
            for (s, v) in to.iter_mut().zip(lengths(vm, *n, "dy")) {
                s.dy = v;
            }
        }
        let turns = shown(vm, *n, "rotate");
        let turns = turns.map_or(Vec::new(), |t| super::numbers(&t));
        // The last one is for all that come after it.
        if let Some(&last) = turns.last() {
            for (i, s) in to.iter_mut().enumerate() {
                s.turn = Some(turns.get(i).copied().unwrap_or(last));
            }
        }
    }
    all
}

/// How an element writes.
#[derive(Clone)]
struct Hand {
    font: Font,
    up: f64,
    down: f64,
    shift: f64,
}
/// The font of an element in the units of the drawing.
fn font_of(vm: &mut Vm, n: NodeId) -> Font {
    let base = cascade::base(vm, (n, 0));
    let zoom = if base.zoom > 0.0 { base.zoom } else { 1.0 };
    let get = |vm: &mut Vm, name: &str| cascade::named(vm, (n, 0), name);
    let px = |t: Rc<str>| crate::css::compute::pixels(&t).unwrap_or(0.0) as f32;
    let mut font = Font {
        family: get(vm, "font-family").to_ascii_lowercase().into(),
        size: (base.env.em / zoom) as f32,
        weight: base.weight as f32,
        italic: &*get(vm, "font-style") != "normal",
        letter: px(get(vm, "letter-spacing")),
        word: px(get(vm, "word-spacing")),
        ..Font::default()
    };
    crate::fonts::read::more(&mut font, |name| get(vm, name));
    font
}
fn hand(vm: &mut Vm, book: &FontBook, n: NodeId) -> Hand {
    let font = font_of(vm, n);
    let l = book.lines(&font);
    let (up, down) = (f64::from(l.ascent), f64::from(l.descent));
    let low = f64::from(kobo_flow::text::Fonts::metrics(book, &font).x_height);
    let line = cascade::named(vm, (n, 0), "dominant-baseline");
    let mut shift = match &*line {
        "middle" => low / 2.0,
        "central" => (up - down) / 2.0,
        "hanging" => f64::from(l.hanging),
        "mathematical" => up / 2.0,
        "text-top" => up,
        "text-bottom" | "ideographic" => -down,
        _ => 0.0,
    };
    let em = f64::from(font.size);
    let raised = cascade::named(vm, (n, 0), "baseline-shift");
    shift += match &*raised {
        "sub" => em * 0.2,
        "super" => -em * 0.4,
        t => match shape::number(t) {
            Some((v, "%")) => -v / 100.0 * em,
            Some((v, _)) => -v,
            None => 0.0,
        },
    };
    Hand {
        font,
        up,
        down,
        shift,
    }
}

/// The letters that are drawn as one: where they are in the text and by its
/// units, and how wide they are.
struct Cluster {
    units: Range<usize>,
    wide: f64,
    /// Room after it that is not its own, as a text that is stretched has it.
    after: f64,
}
/// Words longer than this are taken letter by letter.
const LONG: usize = 64;
/// The letters of a piece of text in one font.
fn clusters(book: &FontBook, font: &Font, text: &str, mut unit: usize, out: &mut Vec<Cluster>) {
    let mut rest = text;
    let mut before: Option<char> = None;
    while !rest.is_empty() {
        if let Some(more) = rest.strip_prefix(' ') {
            let next = more.chars().next();
            let wide = book.space(font, before, next) + font.letter + font.word;
            out.push(Cluster {
                units: unit..unit + 1,
                wide: f64::from(wide),
                after: 0.0,
            });
            (rest, before) = (more, Some(' '));
            unit += 1;
            continue;
        }
        let word = &rest[..rest.find(' ').unwrap_or(rest.len())];
        let (mut at, mut many) = (0, 0);
        // Each letter is as wide as the word grows by it, so letters that draw
        // near to each other are as near here.
        let (mut wide, mut signs) = (0.0, 0);
        while at < word.len() {
            let end = at + kobo_flow::clusters::end(&word[at..]).max(1);
            let long = word[at..end].encode_utf16().count();
            many += 1;
            if many > LONG {
                out.push(Cluster {
                    units: unit..unit + long,
                    wide: f64::from(width(book, font, &word[at..end])),
                    after: 0.0,
                });
            } else {
                let now = f64::from(width(book, font, &word[..end]));
                let n = book.letters_in(font, &word[..end]);
                match out.last_mut().filter(|_| at > 0 && n <= signs) {
                    // Grown together with the one before.
                    Some(last) => {
                        last.units.end += long;
                        last.wide += now - wide;
                    }
                    None => out.push(Cluster {
                        units: unit..unit + long,
                        wide: now - wide,
                        after: 0.0,
                    }),
                }
                (wide, signs) = (now, n);
            }
            (at, unit) = (end, unit + long);
        }
        before = word.chars().next_back();
        rest = &rest[word.len()..];
    }
}

fn lay(vm: &mut Vm, top: NodeId) -> Laid {
    if !shape::is_measured(vm, top) {
        return Laid::default();
    }
    crate::fonts::renew(vm);
    let Some(book) = crate::fonts::book(vm) else {
        return Laid::default();
    };
    let l = gather(vm, top);
    let said = said(vm, &l);
    let mut hands = Vec::with_capacity(l.parts.len());
    for i in 0..l.parts.len() {
        hands.push(hand(vm, &book, l.parts[i].0));
    }
    // Pieces in one font, which end where a letter has a place of its own. One
    // that is only moved or turned is still written with those before it.
    let mut all: Vec<Cluster> = Vec::new();
    let mut byte = 0;
    let (mut from, mut start) = (0, 0);
    let mut unit = 0;
    let is_set = |s: &Said| s.x.is_some() || s.y.is_some();
    while byte <= l.text.len() {
        let end = byte + kobo_flow::clusters::end(&l.text[byte..]).max(1);
        let is_end = byte == l.text.len();
        if is_end || (unit > start && (l.of[unit] != l.of[start] || is_set(&said[unit]))) {
            if unit > start {
                let font = &hands[l.of[start]].font;
                clusters(&book, font, &l.text[from..byte], start, &mut all);
            }
            (from, start) = (byte, unit);
        }
        if is_end {
            break;
        }
        unit += l.text[byte..end].encode_utf16().count();
        byte = end;
    }
    stretch(vm, &l, &said, &mut all);
    let laid = put(vm, &l, &said, &hands, all);
    crate::fonts::fetch(vm);
    laid
}
/// `textLength`: a text is as long as its author found it to be.
fn stretch(vm: &mut Vm, l: &Letters, said: &[Said], all: &mut [Cluster]) {
    let mut done: Vec<Range<usize>> = Vec::new();
    // Those within come last and are done first.
    for (n, range) in l.parts.iter().rev() {
        let Some(want) = length(vm, *n, "textLength").filter(|w| *w >= 0.0) else {
            continue;
        };
        if range.is_empty()
            || done
                .iter()
                .any(|d| d.start < range.end && range.start < d.end)
        {
            continue;
        }
        done.push(range.clone());
        let first = all.partition_point(|c| c.units.start < range.start);
        let last = all.partition_point(|c| c.units.start < range.end);
        let own = &mut all[first..last];
        let moved: f64 = own.iter().map(|c| said[c.units.start].dx).sum();
        let long: f64 = own.iter().map(|c| c.wide).sum::<f64>() + moved;
        if shown(vm, *n, "lengthAdjust").as_deref() == Some("spacingAndGlyphs") {
            if long > 0.0 {
                own.iter_mut().for_each(|c| c.wide *= want / long);
            }
        } else if own.len() > 1 {
            let each = (want - long) / (own.len() - 1) as f64;
            let but_last = own.len() - 1;
            own[..but_last].iter_mut().for_each(|c| c.after = each);
        }
    }
}
/// The order in which pieces of a text are seen from left to right, and which
/// of them are read leftward.
fn order(text: &str, all: &[Range<usize>], leftward: bool) -> Vec<(usize, bool)> {
    let runs = kobo_flow::text::directions(text, leftward);
    let mut out = Vec::with_capacity(all.len());
    for (run, turned) in runs {
        let first = all.partition_point(|c| c.start < run.start);
        let last = all.partition_point(|c| c.start < run.end);
        let own = first..last;
        match turned {
            true => out.extend(own.rev().map(|i| (i, true))),
            false => out.extend(own.map(|i| (i, false))),
        }
    }
    out
}
fn put(vm: &mut Vm, l: &Letters, said: &[Said], hands: &[Hand], all: Vec<Cluster>) -> Laid {
    let Some(&(top, _)) = l.parts.first() else {
        return Laid::default();
    };
    let base = cascade::base(vm, (top, 0));
    let (downward, leftward) = (base.mode.vertical, base.mode.right_to_left);
    // Lines may also be read from the bottom to the top.
    let down = if base.mode.upward { -1.0 } else { 1.0 };
    // Letters on a path go along it.
    let mut paths: Vec<(Range<usize>, Outline, f64, f64)> = Vec::new();
    for (n, range) in &l.parts {
        if is(&page(vm).dom, *n, "textPath") && !range.is_empty() {
            let (path, told) = path_under(vm, *n).unwrap_or_default();
            let long = path.length();
            let start = shown(vm, *n, "startOffset").unwrap_or_default();
            let start = match shape::number(&start) {
                Some((v, "%")) => v / 100.0 * long,
                _ => {
                    let v = shape::read(vm, *n, "startOffset", &start).unwrap_or(0.0);
                    // An author may count the path as longer than it is. If it
                    // is said to have no length, all but its start is beyond.
                    match told {
                        Some(told) if v != 0.0 => (v * long / told).clamp(-1e9, 1e9),
                        _ => v,
                    }
                }
            };
            paths.push((range.clone(), path, start, long));
        }
    }
    let path_at = |unit: usize| paths.iter().position(|p| p.0.contains(&unit));
    let mut signs: Vec<Sign> = Vec::with_capacity(l.of.len());
    signs.resize(
        l.of.len(),
        Sign {
            first: 0,
            at: (0.0, 0.0),
            wide: 0.0,
            turn: 0.0,
            shift: 0.0,
            up: 0.0,
            down: 0.0,
            leftward: false,
            is_gone: false,
        },
    );
    // How far the text has been gone through.
    let mut byte = 0;
    let is_plain = !leftward && l.text.is_ascii();
    let mut pen: P = (0.0, 0.0);
    let mut i = 0;
    while i < all.len() {
        // A piece that is placed as a whole, up to the next one with a place of
        // its own.
        let path = path_at(all[i].units.start);
        let mut end = i + 1;
        while end < all.len() {
            let unit = all[end].units.start;
            let s = &said[unit];
            if s.x.is_some() || s.y.is_some() || path_at(unit) != path {
                break;
            }
            end += 1;
        }
        let first = said[all[i].units.start];
        pen = match path {
            Some(p) => (paths[p].2, 0.0),
            None => (first.x.unwrap_or(pen.0), first.y.unwrap_or(pen.1)),
        };
        let units = all[i].units.start..all[end - 1].units.end;
        let own = &all[i..end];
        let seen: Vec<(usize, bool)> = if is_plain {
            (0..own.len()).map(|k| (k, false)).collect()
        } else {
            let from = byte;
            let mut places = Vec::with_capacity(own.len());
            for c in own {
                let start = byte - from;
                let mut left = c.units.len();
                while let Some(c) = l.text[byte..].chars().next().filter(|_| left > 0) {
                    left = left.saturating_sub(c.len_utf16());
                    byte += c.len_utf8();
                }
                places.push(start..byte - from);
            }
            order(&l.text[from..byte], &places, leftward)
        };
        // How long it is says where it begins.
        let (mut long, mut along) = (0.0, Vec::with_capacity(own.len()));
        for &(k, turned) in &seen {
            let c = &own[k];
            let s = &said[c.units.start];
            long += if downward { s.dy * down } else { s.dx };
            along.push((k, long, turned));
            long += c.wide + c.after;
        }
        long -= own.last().map_or(0.0, |c| c.after);
        let anchor = anchor_of(vm, l, units.start);
        let back = match (anchor, leftward) {
            (Anchor::Middle, _) => long / 2.0,
            (Anchor::Start, false) | (Anchor::End, true) => 0.0,
            _ => long,
        };
        let mut aside = 0.0;
        let mut places: Vec<(usize, f64, bool)> = along;
        places.sort_by_key(|p| p.0);
        for (k, at, turned) in places {
            let c = &own[k];
            let s = &said[c.units.start];
            aside += if downward { s.dx } else { s.dy };
            let h = &hands[l.of[c.units.start]];
            let at = at - back;
            let own_turn = s.turn.unwrap_or(0.0);
            let mut is_gone = false;
            let (at, turn) = match (path, downward) {
                (Some(p), _) => {
                    let middle = pen.0 + at + c.wide / 2.0;
                    is_gone = !(0.0..=paths[p].3).contains(&middle);
                    let (mid, way) = paths[p].1.along(middle);
                    let (s, co) = way.to_radians().sin_cos();
                    let half = c.wide / 2.0;
                    let x = mid.0 - co * half - s * aside;
                    let y = mid.1 - s * half + co * aside;
                    ((x, y), way + own_turn)
                }
                (None, true) => ((pen.0 + aside, pen.1 + down * at), 90.0 * down + own_turn),
                (None, false) => ((pen.0 + at, pen.1 + aside), own_turn),
            };
            for u in c.units.clone() {
                signs[u] = Sign {
                    first: c.units.start,
                    at,
                    wide: c.wide,
                    turn,
                    shift: h.shift,
                    up: h.up,
                    down: h.down,
                    leftward: turned,
                    is_gone,
                };
            }
        }
        pen = match (path, downward) {
            (Some(p), _) => paths[p].1.along(f64::INFINITY).0,
            (None, true) => (pen.0 + aside, pen.1 + down * (long - back)),
            (None, false) => (pen.0 + long - back, pen.1 + aside),
        };
        i = end;
    }
    Laid {
        signs,
        parts: l.parts.clone(),
        from: l.from.clone(),
    }
}
enum Anchor {
    Start,
    Middle,
    End,
}
fn anchor_of(vm: &mut Vm, l: &Letters, unit: usize) -> Anchor {
    let n = l.parts[l.of[unit]].0;
    match &*cascade::named(vm, (n, 0), "text-anchor") {
        "middle" => Anchor::Middle,
        "end" => Anchor::End,
        _ => Anchor::Start,
    }
}
/// The path that a text goes along, where the text is, and how long its author
/// says it is.
fn path_under(vm: &mut Vm, n: NodeId) -> Option<(Outline, Option<f64>)> {
    if let Some(d) = shown(vm, n, "path") {
        // One that is wrong from the start is as good as none.
        let own = Outline::of_path(&d);
        if !own.0.is_empty() {
            return Some((own, None));
        }
    }
    let name = shown(vm, n, "href")?;
    let dom = &page(vm).dom;
    let found = dom.by_id(dom.root(n), &name.trim().strip_prefix('#')?.into())?;
    outer(dom, found)?;
    let own = shape::outline(vm, found);
    let told = shown(vm, found, "pathLength");
    let told = told.and_then(|t| shape::number(&t).filter(|n| n.1.is_empty()));
    let told = told.map(|n| n.0).filter(|n| *n >= 0.0);
    let own = match moved_by(vm, found) {
        Some(m) => own.placed(&m),
        None => own,
    };
    Some((own, told))
}
