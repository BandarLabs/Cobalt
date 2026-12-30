//! `innerText` and `outerText`: the text of an element as it is read, with
//! line breaks where the page shows them.
//!
//! What is hidden and what is a block is told by the styles of the page.

use crate::boxes::look::Case;
use crate::cased::{self, Change, Tongue};
use crate::conv;
use crate::global::html_this;
use crate::page::page;
use kobo_dom::text::is_space;
use kobo_dom::{local_name, ns, Data, Dom, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use std::collections::HashSet;

type Point = (NodeId, u32);

/// How an element takes part in the flow of text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Display {
    None,
    Contents,
    Inline,
    /// In the line, but white space ends at its edges.
    InlineBlock,
    Block,
    Cell,
    Row,
    /// Tables and their sections, and captions.
    Table,
    InlineTable,
}
#[derive(Clone, Copy)]
struct Style {
    display: Display,
    visible: bool,
    /// `white-space`: spaces are kept, and line ends are kept.
    spaces: bool,
    lines: bool,
    case: Case,
    kana: bool,
    tongue: Tongue,
    /// In a `select` but not in one of its options, where text is not shown.
    loose: bool,
}
/// Drawings hold parts that are only there to be used by others.
fn is_drawn_text(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_none_or(|e| {
        e.name.ns != ns!(svg)
            || !matches!(
                &*e.name.local,
                "clipPath"
                    | "defs"
                    | "desc"
                    | "linearGradient"
                    | "marker"
                    | "mask"
                    | "metadata"
                    | "pattern"
                    | "radialGradient"
                    | "stop"
                    | "style"
                    | "script"
                    | "symbol"
                    | "title"
            )
    })
}
fn style_of(vm: &mut Vm, n: NodeId, loose: bool) -> Style {
    let mut says = |name| crate::css::value(vm, n, name);
    let space = says("white-space-collapse");
    let case = says("text-transform");
    let display = says("display");
    let mut s = Style {
        display: match &*display {
            "none" | "table-column" | "table-column-group" => Display::None,
            "contents" => Display::Contents,
            "inline-block" | "inline-flex" | "inline-grid" | "inline-grid-lanes" => {
                Display::InlineBlock
            }
            "table" | "table-row-group" | "table-header-group" | "table-footer-group"
            | "table-caption" => Display::Table,
            "inline-table" => Display::InlineTable,
            "table-row" => Display::Row,
            "table-cell" => Display::Cell,
            d if d.starts_with("inline") || d.starts_with("ruby") => Display::Inline,
            _ => Display::Block,
        },
        visible: says("visibility") == "visible",
        spaces: matches!(&*space, "preserve" | "break-spaces"),
        lines: space.starts_with("preserve") && space != "preserve-spaces"
            || space == "break-spaces",
        case: Case::read(&case),
        kana: case.contains("full-size-kana"),
        tongue: match &*case {
            "none" => Tongue::Other,
            _ => cased::tongue(vm, n),
        },
        loose,
    };
    if page(vm).dom.is_html(n, &local_name!("select")) {
        s.loose = !draws_itself(vm, n);
    }
    let p = page(vm);
    if p.dom.is_html(n, &local_name!("option")) {
        s.loose = false;
    }
    if !is_drawn_text(&p.dom, n) {
        s.display = Display::None;
    }
    if s.display == Display::Inline && is_replaced(&p.dom, n) {
        s.display = Display::InlineBlock;
    }
    if s.display != Display::None && is_shut(vm, n) {
        s.display = Display::None;
    }
    s
}
/// Whether a page draws a `select` itself, with what stands in its button.
fn draws_itself(vm: &mut Vm, select: NodeId) -> bool {
    crate::css::value(vm, select, "appearance") == "base-select"
}
/// What stands in the line like a letter, so that spaces beside it count.
fn is_replaced(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        e.name.ns == ns!(html)
            && matches!(
                &*e.name.local,
                "audio" | "canvas" | "embed" | "iframe" | "img" | "object" | "video"
            )
    })
}
/// Whether an element is kept out of sight by what it is in: closed `details`,
/// or a host that has no slot for it
/// or does not show it.
fn is_shut(vm: &mut Vm, n: NodeId) -> bool {
    let dom = &page(vm).dom;
    let Some(up) = dom.parent(n) else {
        return false;
    };
    let hosted = dom.element(up).is_some_and(|e| e.shadow.is_some());
    if dom.is_html(up, &local_name!("details")) && crate::css::cascade::is_left_out(vm, n) {
        return true;
    }
    if hosted {
        // Menus often hide the slot and not what is put into it.
        match page(vm).dom.assigned_slot(n) {
            Some(slot) if crate::css::is_shown(vm, slot) => {}
            _ => return true,
        }
    }
    page(vm).dom.is_element(up) && crate::css::value(vm, up, "content-visibility") == "hidden"
}

/// Text being put together, with the breaks that are still owed.
#[derive(Default)]
struct Out {
    text: Text,
    /// Line breaks wanted before the next text: as many as the most any of
    /// those in a row asked for.
    breaks: u8,
    /// A space that only counts if something follows it in the line.
    space: bool,
    /// Something has been said in this line.
    begun: bool,
}
impl Out {
    fn want(&mut self, breaks: u8) {
        self.breaks = self.breaks.max(breaks);
        self.space = false;
        self.begun = false;
    }
    /// Writes the breaks and the space that are due.
    fn due(&mut self) {
        if !self.text.is_empty() {
            for _ in 0..self.breaks {
                self.text.push_str("\n");
            }
        }
        self.breaks = 0;
        if std::mem::take(&mut self.space) {
            self.text.push_str(" ");
        }
    }
    /// `inside` tells that it goes on within a word.
    fn write(&mut self, t: &Text, s: Style, inside: bool) {
        let changed;
        let t = if s.case == Case::AsIs && !s.kana {
            t
        } else {
            let x = t.to_str();
            changed = Text::from(match s.case {
                Case::Name => crate::boxes::leaning(&x).unwrap_or_else(|| x.to_string()),
                case => {
                    let change = Change {
                        case,
                        kana: s.kana,
                        tongue: s.tongue,
                        inside,
                        keeps: false,
                    };
                    change.of(&x).into_owned()
                }
            });
            &changed
        };
        if s.spaces {
            if !t.is_empty() {
                self.due();
                self.text.push(t);
                self.begun = t.at(t.len() - 1) != 10;
            }
            return;
        }
        let mut run: Vec<u16> = Vec::new();
        for u in t.units() {
            if s.lines && u == 10 {
                self.space = false;
                self.flush(&mut run);
                self.due();
                self.text.push_str("\n");
                self.begun = false;
            } else if is_space(u) && u != 12 {
                self.flush(&mut run);
                self.space = self.begun;
            } else {
                run.push(u);
            }
        }
        self.flush(&mut run);
    }
    fn flush(&mut self, run: &mut Vec<u16>) {
        if run.is_empty() {
            return;
        }
        self.due();
        self.text.push(&Text::from_units(std::mem::take(run)));
        self.begun = true;
    }
    fn exact(&mut self, s: &str) {
        self.space = false;
        self.due();
        self.text.push_str(s);
        self.begun = false;
    }
}

/// What is left to do once an element's insides are done.
enum After {
    Nothing,
    Breaks(u8),
    /// A cell or a row, which ends with this if another follows it.
    End(&'static str),
    /// White space may follow it, unlike at the edge of a line.
    Closed,
}
/// Whether something after this in the same table or row is shown too.
fn has_next_like(vm: &mut Vm, n: NodeId, s: Style, end: NodeId) -> bool {
    let mut at = n;
    loop {
        let mut next = page(vm).dom.next(at);
        while let Some(x) = next {
            if page(vm).dom.is_element(x) {
                let d = style_of(vm, x, false).display;
                if d == s.display {
                    return true;
                }
                if s.display == Display::Row && d == Display::Table && has_row(vm, x) {
                    return true;
                }
            }
            next = page(vm).dom.next(x);
        }
        // A row may be the last of its section but not of the table.
        let dom = &page(vm).dom;
        match dom.parent(at) {
            Some(up)
                if s.display == Display::Row
                    && up != end
                    && dom.is_element(up)
                    && !dom.is_html(up, &local_name!("table")) =>
            {
                at = up
            }
            _ => return false,
        }
    }
}
fn has_row(vm: &mut Vm, section: NodeId) -> bool {
    let mut at = page(vm).dom.following(section, section);
    while let Some(n) = at {
        if page(vm).dom.is_element(n) && style_of(vm, n, false).display == Display::Row {
            return true;
        }
        at = page(vm).dom.following(n, section);
    }
    false
}

/// A part of a page from one place in it to another.
struct Cut {
    ends: (Point, Point),
    /// The first node that is in it and the first that is behind it.
    first: Option<NodeId>,
    behind: Option<NodeId>,
    /// What the ends are in, with those nodes themselves.
    to_first: HashSet<NodeId>,
    to_last: HashSet<NodeId>,
    begun: bool,
    /// The last element that was asked about, and whether it keeps its text
    /// from being marked.
    kept: Option<(NodeId, bool)>,
}
enum Part {
    Out,
    /// It may hold a part that is in it.
    Around,
    In,
    Behind,
}
impl Cut {
    fn new(dom: &Dom, ends: (Point, Point), root: NodeId) -> Self {
        let first = match dom.is_text(ends.0 .0) {
            true => Some(ends.0 .0),
            false => dom.first_after(ends.0, root),
        };
        let behind = dom.first_after(ends.1, root);
        let way = |n: NodeId| std::iter::once(n).chain(dom.ancestors(n));
        Cut {
            ends,
            first,
            behind,
            to_first: first.into_iter().flat_map(way).collect(),
            to_last: { way(ends.1 .0).chain(behind.into_iter().flat_map(|n| dom.ancestors(n))) }
                .collect(),
            // No node follows a start at the end of the document.
            begun: false,
            kept: None,
        }
    }
    fn part(&mut self, n: NodeId) -> Part {
        if Some(n) == self.behind {
            return Part::Behind;
        }
        self.begun |= Some(n) == self.first;
        match self.begun {
            true => Part::In,
            false if self.to_first.contains(&n) => Part::Around,
            false => Part::Out,
        }
    }
    /// An element is not shown, with all that is in it. True if the end is too.
    fn skips(&mut self, n: NodeId) -> bool {
        self.begun |= self.to_first.contains(&n);
        self.to_last.contains(&n)
    }
}

pub fn text(vm: &mut Vm, top: NodeId) -> Text {
    text_of(vm, top, None)
}
/// The text between two places, without what pages keep out of what is marked.
pub fn text_between(vm: &mut Vm, ends: (Point, Point)) -> Text {
    let dom = &page(vm).dom;
    let root = dom.root(ends.0 .0);
    if root != dom.root(ends.1 .0) {
        return Text::new();
    }
    let up = |n: NodeId| std::iter::once(n).chain(dom.ancestors(n));
    let to_end: HashSet<NodeId> = up(ends.1 .0).collect();
    let Some(top) = up(ends.0 .0).find(|n| to_end.contains(n) && !dom.is_text(*n)) else {
        return Text::new();
    };
    let cut = Cut::new(dom, ends, root);
    text_of(vm, top, Some(cut))
}

fn text_of(vm: &mut Vm, top: NodeId, mut cut: Option<Cut>) -> Text {
    let p = page(vm);
    // The document has no style, and nor has the root of what a host shows.
    let is_root = cut.is_some() && !p.dom.is_element(top);
    let unseen = !p.dom.node(top).connected || !is_drawn_text(&p.dom, top);
    if !is_root && (unseen || !crate::css::is_shown(vm, top)) {
        return match cut {
            Some(_) => Text::new(),
            None => page(vm).dom.text_of(top),
        };
    }
    if skips_inside(&page(vm).dom, top) {
        return Text::new();
    }
    let mut out = Out::default();
    let dom = &page(vm).dom;
    let choice = [local_name!("select"), local_name!("option")];
    let near = std::iter::successors(dom.parent(top), |&n| dom.parent(n))
        .find(|&n| choice.iter().any(|c| dom.is_html(n, c)));
    // One that the page draws itself shows what stands in its button.
    let near = near.filter(|&n| dom.is_html(n, &choice[0]));
    let loose = near.is_some_and(|n| !draws_itself(vm, n));
    let own = match is_root {
        true => Style {
            display: Display::Block,
            visible: true,
            spaces: false,
            lines: false,
            case: Case::AsIs,
            kana: false,
            tongue: Tongue::Other,
            loose,
        },
        false => style_of(vm, top, loose),
    };
    // The elements being read, with their styles and what follows them.
    let mut open: Vec<(NodeId, Style, After)> = vec![(top, own, After::Nothing)];
    let mut at = if !is_root && is_shut_inside(vm, top) {
        None
    } else {
        page(vm).dom.first(top)
    };
    loop {
        let Some(n) = at else {
            let Some((n, _, after)) = open.pop() else {
                break;
            };
            match after {
                After::Nothing => {}
                After::Breaks(b) => out.want(b),
                After::End(s) => out.exact(s),
                After::Closed => {
                    out.space = false;
                    out.begun = true;
                }
            }
            if open.is_empty() {
                break;
            }
            at = page(vm).dom.next(n);
            continue;
        };
        let (parent, up, _) = open.last().expect("the top is still there");
        let (parent, up) = (*parent, *up);
        let dom = &page(vm).dom;
        at = dom.next(n);
        match cut.as_mut().map(|c| c.part(n)) {
            Some(Part::Behind) => break,
            Some(Part::Out) => continue,
            _ => {}
        }
        match &dom.node(n).data {
            Data::Text(t) => {
                let mut part = None;
                let mut begun = false;
                if let Some(c) = &mut cut {
                    let (from, to) = c.ends;
                    let start = if n == from.0 { from.1 as usize } else { 0 };
                    begun = up.case == Case::Words
                        && start > 0
                        && cased::ends_inside(&t.slice(0, start.min(t.len())).to_str());
                    let end = if n == to.0 { to.1 as usize } else { t.len() };
                    part = Some(t.slice(start, end.max(start)));
                    if c.kept.is_none_or(|k| k.0 != parent) {
                        c.kept = Some((parent, crate::selection::is_kept_out(vm, parent)));
                    }
                    if c.kept.is_some_and(|k| k.1) {
                        part = Some(Text::new());
                    }
                }
                let is_cut = cut.as_ref().is_some_and(|c| {
                    let from = c.ends.0;
                    from.0 == n && from.1 > 0
                });
                let inside = match up.case {
                    Case::Words if !is_cut => cased::goes_on(vm, n),
                    _ => begun,
                };
                if page(vm).dom.is_html(parent, &local_name!("details"))
                    && crate::css::cascade::is_left_out(vm, n)
                {
                    continue;
                }
                let dom = &page(vm).dom;
                let Data::Text(t) = &dom.node(n).data else {
                    continue;
                };
                let t = part.as_ref().unwrap_or(t);
                let in_table = matches!(
                    up.display,
                    Display::Table | Display::Row | Display::InlineTable
                ) && t.units().all(is_space);
                if up.visible && !in_table && !up.loose && !keeps_text(dom, parent) {
                    out.write(t, up, inside);
                }
                if cut.as_ref().is_some_and(|c| c.ends.1 .0 == n) {
                    break;
                }
            }
            Data::Element(e) => {
                let html = e.name.ns == ns!(html);
                let is_break = html && e.name.local == local_name!("br");
                let is_paragraph = html && e.name.local == local_name!("p");
                let skips = skips_inside(dom, n);
                let s = style_of(vm, n, up.loose);
                if s.display == Display::None {
                    if cut.as_mut().is_some_and(|c| c.skips(n)) {
                        break;
                    }
                    continue;
                }
                if is_break {
                    if s.visible {
                        out.exact("\n");
                    }
                    continue;
                }
                let after = match s.display {
                    _ if !s.visible => After::Nothing,
                    Display::Block | Display::Table => {
                        let b = if is_paragraph { 2 } else { 1 };
                        out.want(b);
                        After::Breaks(b)
                    }
                    Display::Cell if has_next_like(vm, n, s, top) => After::End("\t"),
                    Display::Row if has_next_like(vm, n, s, top) => After::End("\n"),
                    Display::InlineBlock | Display::InlineTable => {
                        if std::mem::take(&mut out.space) {
                            out.due();
                            out.text.push_str(" ");
                        }
                        out.begun = false;
                        After::Closed
                    }
                    _ => After::Nothing,
                };
                if skips || is_shut_inside(vm, n) {
                    match after {
                        After::Closed => out.begun = true,
                        After::Breaks(b) => out.want(b),
                        After::End(s) => out.exact(s),
                        After::Nothing => {}
                    }
                    if cut.as_mut().is_some_and(|c| c.skips(n)) {
                        break;
                    }
                    continue;
                }
                open.push((n, s, after));
                at = page(vm).dom.first(n);
            }
            _ => {}
        }
    }
    out.text
}
/// Whether text right inside an element is not shown, unlike elements in it.
fn keeps_text(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.shadow.is_some())
}
/// Whether an element shows nothing of what it holds.
fn is_shut_inside(vm: &mut Vm, n: NodeId) -> bool {
    crate::boxes::unseen::is_shut(page(vm), n)
        || crate::css::value(vm, n, "content-visibility") == "hidden"
}
/// Elements whose insides are only shown when they themselves are not.
fn skips_inside(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        e.name.ns == ns!(html)
            && matches!(
                &*e.name.local,
                "audio"
                    | "canvas"
                    | "iframe"
                    | "img"
                    | "input"
                    | "meter"
                    | "object"
                    | "progress"
                    | "textarea"
                    | "video"
            )
    })
}

pub fn inner_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::layout::wait_for(vm, crate::layout::What::Styles)?;
    let n = html_this(vm, c)?;
    // What one around it leaves out is not laid out, though it has styles.
    let is_shut = crate::boxes::unseen::is_left_out(page(vm), n)
        || !crate::css::is_shown(vm, n) && crate::css::cascade::would_show(vm, n);
    let t = match is_shut {
        true => Text::default(),
        false => text(vm, n),
    };
    Ok(conv::value(vm, &t))
}
/// A fragment with text for the lines and `br` between them.
pub fn lines(vm: &mut Vm, near: NodeId, t: &Text) -> NodeId {
    let dom = &mut page(vm).dom;
    let doc = dom.node(near).doc;
    let f = dom.make_fragment(doc);
    let t = crate::forms::plain_newlines(t);
    let units: Vec<u16> = t.units().collect();
    for (i, line) in units.split(|&u| u == 10).enumerate() {
        if i > 0 {
            let br = dom.make_element(doc, kobo_dom::tree::html_name("br"));
            dom.append(br, f);
        }
        if !line.is_empty() {
            let t = dom.make_text(doc, Text::from_units(line.to_vec()));
            dom.append(t, f);
        }
    }
    f
}
pub fn set_inner_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text_null_empty(vm, v)?;
    let f = lines(vm, n, &t);
    page(vm).dom.replace_all(n, Some(f));
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
pub fn set_outer_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text_null_empty(vm, v)?;
    let Some(parent) = page(vm).dom.parent(n) else {
        return Err(crate::error::dom_error(
            vm,
            "NoModificationAllowedError",
            "The element is in nothing that could hold the text instead.",
        ));
    };
    let f = lines(vm, n, &t);
    let dom = &mut page(vm).dom;
    let (prev, next) = (dom.prev(n), dom.next(n));
    if dom.first(f).is_none() {
        let doc = dom.node(n).doc;
        let t = dom.make_text(doc, Text::new());
        dom.append(t, f);
    }
    if dom.parent(n) == Some(parent) {
        dom.replace(f, n);
    }
    // Text on both sides grows together with what was put in.
    if let Some(before_next) = next.and_then(|x| dom.prev(x)) {
        join_next(dom, before_next);
    } else if let Some(last) = dom.children(parent).last() {
        join_next(dom, last);
    }
    if let Some(prev) = prev {
        join_next(dom, prev);
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn join_next(dom: &mut Dom, n: NodeId) {
    let Some(next) = dom.next(n).filter(|&x| dom.is_text(x) && dom.is_text(n)) else {
        return;
    };
    let more = dom.char_data(next).cloned().unwrap_or_default();
    let mut all = dom.char_data(n).cloned().unwrap_or_default();
    all.push(&more);
    dom.set_data(n, &all);
    dom.remove(next);
}
