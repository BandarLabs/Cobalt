//! What the commands that change a text have in common: which nodes may be
//! changed, which are seen, where lines begin and end, and how a node goes
//! elsewhere while the selection stays with it.
//!
//! The standard for `execCommand` says all this by what the page looks like
//! while a command is under way. Styles are therefore asked for as they are at
//! that moment; where a line ends is told from the nodes, not from a layout.

use crate::page::{page, Part};
use kobo_dom::range::Point;
use kobo_dom::tree::{html_name, RangeEnds};
use kobo_dom::{is_space, local_name, ns, Dom, LocalName, NodeId, Text};
use kobo_js::Vm;
use std::any::Any;
use std::rc::Rc;

/// How deep the steps that call themselves for children go down. A text that
/// somebody writes is not nested like this, and a page may be nested without
/// end.
pub const DEEP: u32 = 250;

/// What the next letter will look like, set while nothing was marked.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    State(bool),
    Value(String),
}
/// The settings of the commands, and what is wanted of the next letter.
#[derive(Default)]
pub struct Writing {
    /// Enter makes a `p` and not a `div`.
    pub in_p: bool,
    /// Looks are made with styles and not with elements such as `b`.
    pub by_css: bool,
    pub wanted: Vec<(super::Look, Want)>,
    /// Where the selection was then. Elsewhere none of it holds.
    pub at: Option<(Point, Point)>,
}
impl Part for Writing {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        if self.at.is_some_and(|(a, b)| gone(a.0) || gone(b.0)) {
            self.at = None;
            self.wanted.clear();
        }
    }
}

/// A command at work.
pub struct Work<'v> {
    pub vm: &'v mut Vm,
    /// The element that is written in as a whole.
    pub host: NodeId,
    /// What is marked. It follows the tree as the command changes it.
    pub range: Rc<RangeEnds>,
}

/// What stands on one side of a `br` or of a place in a line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Beside {
    /// The line begins or ends there.
    Edge,
    Break,
    Seen,
}

/// The names of elements that do not go into a paragraph.
const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "listing",
    "menu",
    "nav",
    "ol",
    "p",
    "plaintext",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
    "xmp",
];
/// The names of elements that hold only what stands in lines.
const INLINE: &[&str] = &[
    "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "blink", "cite", "code", "dfn", "em", "font",
    "h1", "h2", "h3", "h4", "h5", "h6", "i", "kbd", "listing", "mark", "marquee", "nobr", "p",
    "pre", "q", "rp", "rt", "ruby", "s", "samp", "small", "span", "strike", "strong", "sub", "sup",
    "tt", "u", "var", "xmp",
];
const TABLE_PARTS: &[&str] = &[
    "caption", "col", "colgroup", "tbody", "td", "tfoot", "th", "thead", "tr",
];
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Something that may go into an element, by its name if it is HTML.
pub enum Kid {
    Tag(LocalName),
    /// Text, and whether it is only white space.
    Text(bool),
    Other,
}

/// Whether the children of an element may be of a kind, going by its name.
fn tag_may_hold(parent: &str, child: &str) -> bool {
    match parent {
        "colgroup" => return child == "col",
        "table" => return TABLE_PARTS.contains(&child),
        "tbody" | "thead" | "tfoot" => return matches!(child, "td" | "th" | "tr"),
        "tr" => return matches!(child, "td" | "th"),
        "dl" => return matches!(child, "dt" | "dd"),
        "dir" | "ol" | "ul" => return matches!(child, "dir" | "li" | "ol" | "ul"),
        "hgroup" => return HEADINGS.contains(&child),
        _ => {}
    }
    if TABLE_PARTS.contains(&child) || matches!(child, "body" | "frame" | "frameset" | "head") {
        return false;
    }
    if matches!(child, "html" | "dd" | "dt" | "li") {
        return false;
    }
    let is_twice = match parent {
        "a" | "nobr" => parent == child,
        p if HEADINGS.contains(&p) => HEADINGS.contains(&child),
        _ => false,
    };
    !is_twice && !(INLINE.contains(&parent) && BLOCKS.contains(&child))
}

impl Work<'_> {
    pub fn dom(&mut self) -> &mut Dom {
        &mut page(self.vm).dom
    }
    pub fn writing(&mut self) -> &mut Writing {
        page(self.vm).part::<Writing>()
    }
    pub fn css(&mut self, n: NodeId, name: &str) -> String {
        crate::css::value(self.vm, n, name)
    }

    // ---- Names ----

    pub fn is(&mut self, n: NodeId, names: &[&str]) -> bool {
        let e = self.dom().element(n);
        e.is_some_and(|e| e.name.ns == ns!(html) && names.contains(&&*e.name.local))
    }
    pub fn is_br(&mut self, n: NodeId) -> bool {
        self.dom().is_html(n, &local_name!("br"))
    }
    pub fn is_list(&mut self, n: NodeId) -> bool {
        self.is(n, &["ol", "ul"])
    }
    pub fn is_item(&mut self, n: NodeId) -> bool {
        self.is(n, &["li", "dt", "dd"])
    }
    /// Does not go into a paragraph.
    pub fn is_big(&mut self, n: NodeId) -> bool {
        self.is(n, BLOCKS)
    }
    /// Holds one line of text and is not part of a list.
    pub fn is_line_holder(&mut self, n: NodeId) -> bool {
        const NAMES: &[&str] = &[
            "address", "div", "h1", "h2", "h3", "h4", "h5", "h6", "listing", "p", "pre", "xmp",
        ];
        self.is(n, NAMES)
    }
    pub fn is_holder(&mut self, n: NodeId) -> bool {
        self.is_line_holder(n) || self.is_item(n)
    }

    // ---- What may be changed ----

    fn own_host(&mut self, n: NodeId) -> Option<NodeId> {
        crate::focus::editing_host(page(self.vm), n)
    }
    /// The element that a node is written in with, that element for itself.
    pub fn host_of(&mut self, n: NodeId) -> Option<NodeId> {
        let host = self.own_host(n)?;
        // Within a drawing or a formula there is nothing to write.
        let dom = self.dom();
        let top = dom.is_element(n).then_some(n).or(dom.parent(n));
        let foreign = |e: NodeId| dom.element(e).is_some_and(|e| e.name.ns != ns!(html));
        let inside =
            top.is_some_and(|t| foreign(t) && (t != n || dom.parent(n).is_some_and(foreign)));
        (!inside).then_some(host)
    }
    pub fn editable(&mut self, n: NodeId) -> bool {
        self.host_of(n).is_some_and(|h| h != n)
    }
    /// Editable, or what is edited as a whole.
    pub fn open(&mut self, n: NodeId) -> bool {
        self.host_of(n).is_some()
    }
    pub fn same_host(&mut self, a: NodeId, b: NodeId) -> bool {
        let host = self.host_of(a);
        host.is_some() && host == self.host_of(b)
    }
    /// May be taken away: also a thing in the text that is not open itself,
    /// such as the name of a person that a page puts in as one piece.
    pub fn may_go(&mut self, n: NodeId) -> bool {
        if self.editable(n) {
            return true;
        }
        let up = self.dom().parent(n);
        self.host_of(n).is_none() && up.is_some_and(|p| self.open(p))
    }
    /// An element in the text that is not open for writing.
    pub fn is_island(&mut self, n: NodeId) -> bool {
        self.dom().is_element(n) && !self.open(n) && self.may_go(n)
    }

    // ---- Blocks and lines ----

    pub fn is_block(&mut self, n: NodeId) -> bool {
        if !self.dom().is_element(n) {
            let d = self.dom();
            return !d.is_text(n) && d.char_data(n).is_none();
        }
        !matches!(
            &*self.css(n, "display"),
            "inline" | "inline-block" | "inline-table" | "none"
        )
    }
    pub fn is_inline(&mut self, n: NodeId) -> bool {
        !self.is_block(n)
    }
    /// The block that a node is or is in.
    pub fn block_of(&mut self, n: NodeId) -> NodeId {
        let mut at = n;
        while self.is_inline(at) {
            match self.dom().parent(at) {
                Some(p) => at = p,
                None => break,
            }
        }
        at
    }
    /// Whether spaces are shown as they are written around a node.
    pub fn keeps_space(&mut self, n: NodeId) -> bool {
        let v = self.css(n, "white-space-collapse");
        matches!(&*v, "preserve" | "break-spaces")
    }
    /// Text that has nothing in it but space that may be left out.
    fn is_blank(&mut self, n: NodeId) -> bool {
        let dom = self.dom();
        let Some(t) = dom.char_data(n).filter(|_| dom.is_text(n)) else {
            return false;
        };
        if t.is_empty() {
            return true;
        }
        if !t.units().all(is_space) {
            return false;
        }
        let breaks = t.units().any(|u| u == 10);
        match &*self.css(n, "white-space-collapse") {
            "collapse" => true,
            "preserve-breaks" => !breaks,
            _ => false,
        }
    }
    /// Shown as a whole, whatever is in it.
    fn is_thing(&mut self, n: NodeId) -> bool {
        let dom = self.dom();
        let Some(e) = dom.element(n) else {
            return false;
        };
        if e.name.ns != ns!(html) {
            return dom
                .parent_element(n)
                .is_some_and(|p| dom.element(p).is_some_and(|p| p.name.ns == ns!(html)));
        }
        matches!(
            &*e.name.local,
            "audio"
                | "button"
                | "canvas"
                | "embed"
                | "iframe"
                | "img"
                | "input"
                | "meter"
                | "object"
                | "progress"
                | "select"
                | "textarea"
                | "video"
        ) || self.is_island(n)
    }
    /// What comes first on one side of a node or place, up to the end of its
    /// block. `from` is the node itself, or the parent and what follows the
    /// place in it.
    fn beside(&mut self, from: NodeId, back: bool) -> (Beside, Option<NodeId>) {
        let mut at = from;
        loop {
            let next = if back {
                self.dom().prev(at)
            } else {
                self.dom().next(at)
            };
            let Some(mut n) = next else {
                let Some(p) = self.dom().parent(at) else {
                    return (Beside::Edge, None);
                };
                if self.is_block(p) || p == self.host {
                    return (Beside::Edge, None);
                }
                at = p;
                continue;
            };
            // Down to the first thing there is on that side.
            loop {
                if self.dom().is_element(n) {
                    if self.is_br(n) {
                        return (Beside::Break, Some(n));
                    }
                    if self.is_thing(n) {
                        return (Beside::Seen, Some(n));
                    }
                    if &*self.css(n, "display") == "none" {
                        break;
                    }
                    if self.is_block(n) {
                        return (Beside::Edge, None);
                    }
                } else if self.dom().is_text(n) && !self.is_blank(n) {
                    return (Beside::Seen, Some(n));
                }
                let down = if back {
                    self.dom().node(n).last
                } else {
                    self.dom().first(n)
                };
                match down {
                    Some(d) => n = d,
                    None => break,
                }
            }
            at = n;
        }
    }
    /// White space that the page does not show, for it stands where a line
    /// begins or ends.
    fn is_lost_space(&mut self, n: NodeId) -> bool {
        if !self.is_blank(n) {
            return false;
        }
        if self.dom().length(n) == 0 || self.dom().parent(n).is_none() {
            return true;
        }
        [true, false]
            .into_iter()
            .any(|back| self.beside(n, back).0 != Beside::Seen)
    }
    /// A `br` that begins a line with nothing else in it.
    pub fn is_bare_break(&mut self, br: NodeId) -> bool {
        self.is_br(br) && self.beside(br, false).0 == Beside::Edge
    }
    /// A `br` that could as well not be there.
    pub fn is_idle_break(&mut self, br: NodeId) -> bool {
        if !self.is_bare_break(br) {
            return false;
        }
        match self.beside(br, true) {
            (Beside::Seen, Some(n)) => {
                // Text that ends in a line of its own has begun the next one.
                let ends = |t: &Text| t.len().checked_sub(1).is_some_and(|i| t.at(i) == 10);
                let broken = self.dom().char_data(n).is_some_and(ends);
                !broken || &*self.css(n, "white-space-collapse") == "collapse"
            }
            _ => false,
        }
    }
    pub fn is_seen(&mut self, n: NodeId) -> bool {
        if !crate::css::is_shown(self.vm, n) && self.dom().node(n).connected {
            return false;
        }
        let mut at = Some(n);
        while let Some(x) = at {
            let hidden = self.dom().is_element(x) && &*self.css(x, "display") == "none";
            if !hidden {
                let is_text = self.dom().is_text(x);
                if is_text && !self.is_lost_space(x) {
                    return true;
                }
                if !is_text && self.dom().char_data(x).is_none() {
                    let br = self.is_br(x);
                    let seen = if br {
                        !self.is_idle_break(x)
                    } else {
                        self.is_block(x) || self.is_thing(x)
                    };
                    if seen {
                        return true;
                    }
                }
            }
            at = if hidden {
                self.dom().after(x, n)
            } else {
                self.dom().following(x, n)
            };
        }
        false
    }
    pub fn is_unseen(&mut self, n: NodeId) -> bool {
        !self.is_seen(n)
    }
    pub fn has_seen_child(&mut self, n: NodeId) -> bool {
        let mut at = self.dom().first(n);
        while let Some(c) = at {
            if self.is_seen(c) {
                return true;
            }
            at = self.dom().next(c);
        }
        false
    }
    /// A `br` that holds an empty line open, with whatever is only around it.
    pub fn is_prop(&mut self, n: NodeId) -> bool {
        let mut n = n;
        for _ in 0..DEEP {
            if self.is_br(n) {
                return self.is_bare_break(n) && !self.is_idle_break(n);
            }
            if !self.dom().is_element(n) || self.is_block(n) || self.is_thing(n) {
                return false;
            }
            let mut held = None;
            for c in self.children(n) {
                if self.is_seen(c) && held.replace(c).is_some() {
                    return false;
                }
            }
            match held {
                Some(c) => n = c,
                None => return false,
            }
        }
        false
    }

    // ---- Places ----

    /// Behind something that begins a line.
    fn begins_block(&mut self, (n, i): Point) -> bool {
        if self.dom().parent(n).is_none() && i == 0 {
            return true;
        }
        let before = i.checked_sub(1).and_then(|i| self.dom().child_at(n, i));
        before.is_some_and(|c| (self.is_block(c) || self.is_br(c)) && self.is_seen(c))
    }
    fn ends_block(&mut self, (n, i): Point) -> bool {
        if self.dom().parent(n).is_none() && i == self.dom().length(n) {
            return true;
        }
        let next = self.dom().child_at(n, i);
        next.is_some_and(|c| self.is_block(c) && self.is_seen(c))
    }
    pub fn is_border(&mut self, p: Point) -> bool {
        self.begins_block(p) || self.ends_block(p)
    }
    /// The place before a node, or the one behind it.
    pub fn place_of(&mut self, n: NodeId, behind: bool) -> Option<Point> {
        let dom = self.dom();
        Some((dom.parent(n)?, dom.index_of(n) + u32::from(behind)))
    }
    /// The range drawn out to whole lines.
    pub fn whole_lines(&mut self, range: (Point, Point)) -> (Point, Point) {
        let (mut start, mut end) = range;
        let item = |w: &mut Self, n: NodeId| {
            let dom = w.dom();
            let all = std::iter::once(n).chain(dom.ancestors(n));
            let mut found = None;
            for a in all {
                if dom.is_html(a, &local_name!("li")) {
                    found = Some(a);
                    break;
                }
            }
            found
        };
        if let Some(p) = item(self, start.0).and_then(|li| self.place_of(li, false)) {
            start = p;
        }
        if !self.begins_block(start) {
            loop {
                if start.1 == 0 {
                    match self.place_of(start.0, false) {
                        Some(p) => start = p,
                        None => break,
                    }
                } else {
                    start.1 -= 1;
                }
                if self.is_border(start) {
                    break;
                }
            }
        }
        while start.1 == 0 {
            match self.place_of(start.0, false) {
                Some(p) => start = p,
                None => break,
            }
        }
        if let Some(p) = item(self, end.0).and_then(|li| self.place_of(li, true)) {
            end = p;
        }
        if !self.ends_block(end) {
            loop {
                if end.1 >= self.dom().length(end.0) {
                    match self.place_of(end.0, true) {
                        Some(p) => end = p,
                        None => break,
                    }
                } else {
                    end.1 += 1;
                }
                if self.is_border(end) {
                    break;
                }
            }
        }
        while end.1 >= self.dom().length(end.0) {
            match self.place_of(end.0, true) {
                Some(p) => end = p,
                None => break,
            }
        }
        (start, end)
    }
    /// Whether a node stands where a line begins.
    pub fn begins_line(&mut self, n: NodeId) -> bool {
        self.meets_border(n, true)
    }
    pub fn ends_line(&mut self, n: NodeId) -> bool {
        self.meets_border(n, false)
    }
    /// Goes from the inner edge of a node outwards until something is seen or
    /// a block begins or ends.
    fn meets_border(&mut self, n: NodeId, back: bool) -> bool {
        let mut at = (n, if back { 0 } else { self.dom().length(n) });
        while !self.is_border(at) {
            let i = if back {
                at.1.checked_sub(1)
            } else {
                Some(at.1)
            };
            let near = i.and_then(|i| self.dom().child_at(at.0, i));
            match near {
                Some(c) => {
                    if self.is_seen(c) {
                        return false;
                    }
                    at = (c, if back { self.dom().length(c) } else { 0 });
                    let len = self.dom().length(c);
                    if self.dom().char_data(c).is_some() || len == 0 {
                        match self.place_of(c, !back) {
                            Some(p) => at = p,
                            None => return true,
                        }
                    }
                }
                None => match self.place_of(at.0, !back) {
                    Some(p) => at = p,
                    None => return true,
                },
            }
        }
        true
    }
    /// The same place one node further out or in, on the way back or forth.
    fn same_place(&mut self, (n, i): Point, back: bool) -> Option<Point> {
        let len = self.dom().length(n);
        if len == 0 {
            return None;
        }
        if i == if back { 0 } else { len } && self.is_inline(n) {
            if let Some(p) = self.place_of(n, !back) {
                return Some(p);
            }
        }
        let i = if back { i.checked_sub(1)? } else { i };
        let c = self.dom().child_at(n, i)?;
        let len = self.dom().length(c);
        (len > 0 && self.is_inline(c)).then_some((c, if back { len } else { 0 }))
    }
    pub fn first_same(&mut self, p: Point) -> Point {
        let mut p = p;
        while let Some(q) = self.same_place(p, true) {
            p = q;
        }
        p
    }
    pub fn last_same(&mut self, p: Point) -> Point {
        let mut p = p;
        while let Some(q) = self.same_place(p, false) {
            p = q;
        }
        p
    }
    pub fn before(&mut self, a: Point, b: Point) -> bool {
        self.dom().order_points(a, b).is_lt()
    }

    // ---- The range ----

    pub fn start(&self) -> Point {
        self.range.get().0
    }
    pub fn end(&self) -> Point {
        self.range.get().1
    }
    pub fn is_caret(&self) -> bool {
        self.start() == self.end()
    }
    pub fn mark(&mut self, a: Point, b: Point) {
        let turned = self.before(b, a);
        self.range.set(if turned { (b, a) } else { (a, b) });
    }
    pub fn caret(&mut self, p: Point) {
        self.range.set((p, p));
    }
    pub fn to_end(&mut self, forward: bool) {
        let (a, b) = self.range.get();
        self.caret(if forward { a } else { b });
    }
    /// All nodes that lie in a range as a whole and that `fits` takes, in the
    /// order of the page. With `tops`, none that is inside another of them.
    pub fn contained(
        &mut self,
        (a, b): (Point, Point),
        tops: bool,
        fits: &mut dyn FnMut(&mut Self, NodeId) -> bool,
    ) -> Vec<NodeId> {
        let dom = self.dom();
        let root = dom.root(a.0);
        let mut at = dom.first_after(a, root);
        // What the end is in begins in the range and does not end there.
        let cut: Vec<NodeId> = std::iter::once(b.0).chain(dom.ancestors(b.0)).collect();
        let stop = dom.first_after(b, root);
        let mut out = Vec::new();
        while let Some(n) = at.filter(|_| at != stop) {
            let whole = !cut.contains(&n);
            let take = whole && fits(self, n);
            if take {
                out.push(n);
            }
            at = if take && tops {
                self.dom().after(n, root)
            } else {
                self.dom().following(n, root)
            };
        }
        // Gone past the end when what was skipped held it.
        out
    }

    // ---- Changing the tree ----

    pub fn children(&mut self, n: NodeId) -> Vec<NodeId> {
        self.dom().children(n).collect()
    }
    pub fn make(&mut self, name: &str) -> NodeId {
        let host = self.host;
        let dom = self.dom();
        let doc = dom.node(host).doc;
        dom.make_element(doc, html_name(name))
    }
    /// A node goes elsewhere, and what is marked in it stays marked.
    pub fn put(&mut self, n: NodeId, parent: NodeId, before: Option<NodeId>) {
        self.dom().insert_keeping_ranges(n, parent, before);
    }
    pub fn put_last(&mut self, n: NodeId, parent: NodeId) {
        self.put(n, parent, None);
    }
    pub fn remove(&mut self, n: NodeId) {
        self.dom().remove(n);
    }
    pub fn add_break(&mut self, parent: NodeId, before: Option<NodeId>) -> NodeId {
        let br = self.make("br");
        self.dom().insert(br, parent, before);
        br
    }
    /// Gives an element another name, which takes a new element.
    pub fn rename(&mut self, e: NodeId, name: &str) -> NodeId {
        let dom = self.dom();
        if dom.is_html(e, &LocalName::from(name)) {
            return e;
        }
        let Some(p) = dom.parent(e) else { return e };
        let doc = dom.node(e).doc;
        let new = dom.make_element(doc, html_name(name));
        dom.insert(new, p, Some(e));
        self.copy_attributes(e, new);
        for c in self.children(e) {
            self.put_last(c, new);
        }
        self.remove(e);
        new
    }
    pub fn copy_attributes(&mut self, from: NodeId, to: NodeId) {
        let dom = self.dom();
        let all: Vec<_> = dom
            .element(from)
            .map(|x| x.attrs.iter().map(|a| (a.name.clone(), a.value.clone())))
            .into_iter()
            .flatten()
            .collect();
        for (name, value) in all {
            dom.set_attr_named(to, name, value);
        }
    }
    pub fn has_attributes(&mut self, n: NodeId) -> bool {
        self.dom().element(n).is_some_and(|e| !e.attrs.is_empty())
    }
    /// Puts a node at a place, between the halves of a text if need be. The
    /// selection takes it in when it was there.
    pub fn insert_at(&mut self, n: NodeId) {
        let range = self.range.clone();
        let _ = self.dom().insert_at_range(&range, n);
    }

    fn drop_idle_breaks_before(&mut self, n: NodeId) {
        let Some(mut r) = self.dom().prev(n) else {
            return;
        };
        let up = self.dom().parent(n);
        while let Some(l) = self.dom().node(r).last {
            r = l;
        }
        while Some(r) != up && !self.is_idle_break(r) && self.is_unseen(r) {
            let root = self.dom().root(r);
            match self.dom().preceding(r, root) {
                Some(p) => r = p,
                None => return,
            }
        }
        if self.is_idle_break(r) && self.editable(r) {
            self.remove(r);
        }
    }
    pub fn drop_idle_breaks_at_end(&mut self, n: NodeId) {
        let mut r = n;
        while let Some(l) = self.dom().node(r).last {
            r = l;
        }
        while r != n && !self.is_idle_break(r) && self.is_unseen(r) {
            match self.dom().preceding(r, n) {
                Some(p) => r = p,
                None => break,
            }
        }
        if self.is_idle_break(r) && self.editable(r) {
            while let Some(p) = self.dom().parent(r) {
                if !self.editable(p) || self.is_seen(p) {
                    break;
                }
                r = p;
            }
            self.remove(r);
        }
    }
    pub fn drop_idle_breaks(&mut self, n: NodeId) {
        self.drop_idle_breaks_before(n);
        self.drop_idle_breaks_at_end(n);
    }

    /// Puts nodes that follow one another into one element: one next to them
    /// that `joins` takes, or one that `make` gives.
    pub fn wrap(
        &mut self,
        nodes: &[NodeId],
        joins: &mut dyn FnMut(&mut Self, NodeId) -> bool,
        make: &mut dyn FnMut(&mut Self) -> Option<NodeId>,
    ) -> Option<NodeId> {
        let mut nodes = nodes.to_vec();
        let (&first, &last) = (nodes.first()?, nodes.last()?);
        let mut idle = true;
        for &n in &nodes {
            if self.is_seen(n) || self.is_br(n) {
                idle = false;
                break;
            }
        }
        let parent = self.dom().parent(first).filter(|_| !idle)?;
        if !self.is_br(last) && self.is_inline(last) {
            if let Some(br) = self.dom().next(last) {
                if self.is_br(br) {
                    nodes.push(br);
                }
            }
        }
        while let Some(p) = self.dom().prev(nodes[0]) {
            if self.is_seen(p) {
                break;
            }
            nodes.insert(0, p);
        }
        while let Some(n) = nodes.last().and_then(|&l| self.dom().next(l)) {
            if self.is_seen(n) {
                break;
            }
            nodes.push(n);
        }
        let (first, last) = (nodes[0], *nodes.last()?);
        let near = [self.dom().prev(first), self.dom().next(last)];
        let mut new = None;
        for n in near.into_iter().flatten() {
            if self.editable(n) && joins(self, n) {
                new = Some(n);
                break;
            }
        }
        let new = new.or_else(|| make(self))?;
        if self.dom().parent(new).is_none() {
            let at = self.place_of(first, false)?;
            self.dom().insert(new, parent, Some(first));
            // What was marked from here on is marked in the new element.
            let (mut a, mut b) = self.range.get();
            for p in [&mut a, &mut b] {
                if *p == at {
                    p.1 += 1;
                }
            }
            self.range.set((a, b));
        }
        let is_first = self.dom().order(new, first).is_lt();
        let is_block = self.is_block(new);
        if is_first {
            let end = self.last_seen_child(new);
            let begin = self.first_seen(&nodes);
            self.part_lines(new, is_block, end, begin, None);
            for &n in &nodes {
                self.put_last(n, new);
            }
        } else {
            let begin = self.first_seen_child(new);
            let end = self.last_seen(&nodes);
            if is_block && self.both_inline(begin, end) && !self.is_br(last) {
                let at = self.dom().first(new);
                self.add_break(new, at);
            }
            for &n in nodes.iter().rev() {
                let at = self.dom().first(new);
                self.put(n, new, at);
            }
        }
        if self.dom().first(parent).is_none() && self.editable(parent) {
            self.remove(parent);
        }
        if let Some(next) = self.dom().next(new) {
            if self.editable(next) && joins(self, next) {
                let (end, begin) = (self.dom().node(new).last, self.dom().first(next));
                self.part_lines(new, is_block, end, begin, None);
                for c in self.children(next) {
                    self.put_last(c, new);
                }
                self.remove(next);
            }
        }
        self.drop_idle_breaks(new);
        Some(new)
    }
    /// Two lines that come to stand in one block stay two lines.
    fn part_lines(
        &mut self,
        into: NodeId,
        is_block: bool,
        end: Option<NodeId>,
        begin: Option<NodeId>,
        before: Option<NodeId>,
    ) {
        let last = self.dom().node(into).last;
        if is_block && self.both_inline(end, begin) && !last.is_some_and(|l| self.is_br(l)) {
            self.add_break(into, before);
        }
    }
    fn both_inline(&mut self, a: Option<NodeId>, b: Option<NodeId>) -> bool {
        a.is_some_and(|n| self.is_inline(n)) && b.is_some_and(|n| self.is_inline(n))
    }
    pub fn first_seen(&mut self, nodes: &[NodeId]) -> Option<NodeId> {
        nodes.iter().copied().find(|&n| self.is_seen(n))
    }
    fn last_seen(&mut self, nodes: &[NodeId]) -> Option<NodeId> {
        nodes.iter().rev().copied().find(|&n| self.is_seen(n))
    }
    fn first_seen_child(&mut self, n: NodeId) -> Option<NodeId> {
        let all = self.children(n);
        self.first_seen(&all)
    }
    fn last_seen_child(&mut self, n: NodeId) -> Option<NodeId> {
        let all = self.children(n);
        self.last_seen(&all)
    }

    /// Takes nodes that follow one another out of their parent, which is
    /// parted around them.
    pub fn split_parent(&mut self, nodes: &[NodeId]) {
        let (Some(&first), Some(&last)) = (nodes.first(), nodes.last()) else {
            return;
        };
        let Some(parent) = self.dom().parent(first) else {
            return;
        };
        let Some(outer) = self.dom().parent(parent) else {
            return;
        };
        if !self.editable(parent) {
            return;
        }
        let at_start = self.dom().first(parent) == Some(first);
        let at_end = self.dom().node(parent).last == Some(last);
        if at_start {
            self.drop_idle_breaks_before(parent);
        }
        let begins = at_start && self.begins_line(parent);
        let ends = at_end && self.ends_line(parent);
        if !at_start && at_end {
            for &n in nodes.iter().rev() {
                let next = self.dom().next(parent);
                self.put(n, outer, next);
            }
            if ends && !self.ends_line(last) {
                let next = self.dom().next(last);
                if let Some(up) = self.dom().parent(last) {
                    self.add_break(up, next);
                }
            }
            self.drop_idle_breaks_at_end(parent);
            return;
        }
        if !at_start {
            let copy = self.dom().clone_node(parent, None, false);
            self.dom().remove_attr(parent, &local_name!("id"));
            self.dom().insert(copy, outer, Some(parent));
            while let Some(c) = self.dom().first(parent).filter(|&c| c != first) {
                self.put_last(c, copy);
            }
        }
        for &n in nodes {
            self.put(n, outer, Some(parent));
        }
        if begins && !self.begins_line(first) {
            if let Some(up) = self.dom().parent(first) {
                self.add_break(up, Some(first));
            }
        }
        if let Some(br) = self.dom().first(parent) {
            if !self.is_br(last) && self.is_inline(last) && self.is_br(br) && self.is_block(parent)
            {
                self.remove(br);
            }
        }
        if self.dom().first(parent).is_none() {
            self.remove(parent);
            if ends && !self.ends_line(last) {
                let next = self.dom().next(last);
                if let Some(up) = self.dom().parent(last) {
                    self.add_break(up, next);
                }
            }
        } else {
            self.drop_idle_breaks_before(parent);
        }
        if self.dom().next(last).is_none() {
            if let Some(up) = self.dom().parent(last) {
                self.drop_idle_breaks_at_end(up);
            }
        }
    }
    /// Takes an element away and leaves what is in it.
    pub fn unwrap(&mut self, n: NodeId) {
        let all = self.children(n);
        if all.is_empty() {
            self.remove(n);
        } else {
            self.split_parent(&all);
        }
    }

    // ---- What goes where ----

    pub fn kid(&mut self, n: NodeId) -> Option<Kid> {
        let dom = self.dom();
        if let Some(e) = dom.element(n) {
            return Some(match e.name.ns == ns!(html) {
                true => Kid::Tag(e.name.local.clone()),
                false => Kid::Other,
            });
        }
        let t = dom.char_data(n)?;
        Some(match dom.is_text(n) {
            true => Kid::Text(t.units().all(is_space)),
            false => Kid::Other,
        })
    }
    /// Whether something may stand in an element of the page.
    pub fn may_hold(&mut self, parent: NodeId, child: &Kid) -> bool {
        let dom = self.dom();
        let Some(e) = dom.element(parent) else {
            return !dom.is_text(parent);
        };
        let html = e.name.ns == ns!(html);
        let name = e.name.local.clone();
        if html && !name_may_hold(&name, child) {
            return false;
        }
        let Kid::Tag(tag) = child else { return true };
        if !html {
            return true;
        }
        let is_block = BLOCKS.contains(&&**tag);
        let is_heading = HEADINGS.contains(&&**tag);
        if &**tag == "a" || is_block || is_heading {
            for a in std::iter::once(parent).chain(dom.ancestors(parent)) {
                let Some(n) = dom.local(a) else { continue };
                if (&**tag == "a" && &**n == "a")
                    || (is_block && INLINE.contains(&&**n))
                    || (is_heading && HEADINGS.contains(&&**n))
                {
                    return false;
                }
            }
        }
        true
    }
    pub fn may_hold_node(&mut self, parent: NodeId, child: NodeId) -> bool {
        self.kid(child).is_some_and(|k| self.may_hold(parent, &k))
    }
    /// The same for an element that is not there yet, by its name.
    pub fn goes_into(&mut self, child: NodeId, name: &str) -> bool {
        self.kid(child).is_some_and(|k| name_may_hold(name, &k))
    }
    /// Whether a node may stand somewhere on the way up to its host.
    pub fn has_a_place(&mut self, n: NodeId) -> bool {
        let Some(kid) = self.kid(n) else { return true };
        let mut at = self.dom().parent(n);
        while let Some(a) = at.filter(|&a| self.same_host(a, n)) {
            if self.may_hold(a, &kid) {
                return true;
            }
            at = self.dom().parent(a);
        }
        false
    }
    pub fn separator(&mut self) -> &'static str {
        if self.writing().in_p {
            "p"
        } else {
            "div"
        }
    }
    /// Moves a node out of what it may not be in, or makes it something that
    /// may be there.
    pub fn fix_place(&mut self, n: NodeId) {
        self.fix_place_within(n, 0);
    }
    fn fix_place_within(&mut self, n: NodeId, deep: u32) {
        if deep > DEEP || !self.editable(n) {
            return;
        }
        if !self.has_a_place(n) {
            if self.is(n, &["dd", "dt"]) {
                self.wrap(
                    &[n],
                    &mut |w, s| w.is(s, &["dl"]) && !w.has_attributes(s),
                    &mut |w| Some(w.make("dl")),
                );
                return;
            }
            let Some(host) = self.host_of(n) else { return };
            if !self.may_hold(host, &Kid::Tag(LocalName::from("p"))) || !self.is_big(n) {
                return;
            }
            let name = self.separator();
            let n = self.rename(n, name);
            self.fix_place_within(n, deep + 1);
            for c in self.children(n) {
                if self.is_big(c) {
                    let values = self.record(&[c]);
                    self.split_parent(&[c]);
                    self.restore(&values);
                }
            }
            return;
        }
        let values = self.record(&[n]);
        while let Some(p) = self.dom().parent(n) {
            if self.may_hold_node(p, n) || !self.editable(p) {
                break;
            }
            self.split_parent(&[n]);
        }
        self.restore(&values);
    }
}

fn name_may_hold(parent: &str, child: &Kid) -> bool {
    match child {
        Kid::Text(blank) => {
            *blank
                || !matches!(
                    parent,
                    "colgroup" | "table" | "tbody" | "tfoot" | "thead" | "tr"
                )
        }
        _ if matches!(parent, "script" | "style" | "plaintext" | "xmp") => false,
        Kid::Tag(t) => tag_may_hold(parent, t),
        Kid::Other => true,
    }
}
