//! Writing in elements that are open for it with `contenteditable`: what the
//! keys and the clipboard do to the tree there, and `document.execCommand`.
//!
//! There is no layout to ask what a line or a block is, so the names of the
//! elements decide.

use crate::changes::settle;
use crate::event::{dispatch, trusted, How, Target, INPUT_EVENT, TEXT_EVENT};
use crate::focus::{self, editing_host};
use crate::page::{page, wrap, Page};
use kobo_dom::range::{Point, Take};
use kobo_dom::tree::html_name;
use kobo_dom::{is_space, local_name, ns, Dom, NodeId, Text};
use kobo_js::{Obj, Res, Value, Vm};

/// How much a key takes away.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Char,
    Word,
    Line,
}
#[derive(Clone, Debug)]
pub enum Edit {
    Text(Text),
    /// Enter
    Paragraph,
    /// Shift and Enter
    Line,
    Delete {
        back: bool,
        unit: Unit,
    },
    /// Takes the marked text away; it went to the clipboard.
    Cut,
    /// Puts something from the clipboard in: its text, and the HTML of it when
    /// it was copied from this page.
    Paste(Text, Option<Text>),
}
impl Edit {
    /// What `inputType` calls it.
    pub fn name(&self, marked: bool) -> &'static str {
        use Unit::{Char, Line, Word};
        match self {
            Edit::Text(_) => "insertText",
            Edit::Paragraph => "insertParagraph",
            Edit::Line => "insertLineBreak",
            Edit::Cut => "deleteByCut",
            Edit::Paste(..) => "insertFromPaste",
            Edit::Delete { back, unit } => match (back, if marked { Char } else { *unit }) {
                (true, Char) => "deleteContentBackward",
                (false, Char) => "deleteContentForward",
                (true, Word) => "deleteWordBackward",
                (false, Word) => "deleteWordForward",
                (true, Line) => "deleteSoftLineBackward",
                (false, Line) => "deleteSoftLineForward",
            },
        }
    }
}

// ---- Pieces of text ----

fn unit_at(t: &Text, i: usize) -> u32 {
    let high = u32::from(t.at(i));
    if (0xD800..0xDC00).contains(&high) && i + 1 < t.len() {
        let low = u32::from(t.at(i + 1));
        if (0xDC00..0xE000).contains(&low) {
            return 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
        }
    }
    high
}
/// Marks that belong to the letter before them.
fn joins(c: u32) -> bool {
    matches!(
        c,
        0x300..=0x36F
            | 0x483..=0x489
            | 0x591..=0x5BD
            | 0x610..=0x61A
            | 0x64B..=0x65F
            | 0x200D
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0x1F3FB..=0x1F3FF
            | 0xE0020..=0xE007F
    )
}
/// The place one letter on from `i`, with all that is stacked on that letter.
pub fn char_after(t: &Text, i: usize) -> usize {
    let mut at = i;
    let mut glue = true;
    while at < t.len() {
        let c = unit_at(t, at);
        if !glue && !joins(c) {
            break;
        }
        glue = c == 0x200D;
        at += if c >= 0x10000 { 2 } else { 1 };
        if c == 13 && at < t.len() && t.at(at) == 10 {
            at += 1;
        }
    }
    at
}
pub fn char_before(t: &Text, i: usize) -> usize {
    let mut at = i;
    while at > 0 {
        at -= 1;
        if at > 0 && (0xDC00..0xE000).contains(&t.at(at)) {
            let c = unit_at(t, at - 1);
            if c >= 0x10000 {
                at -= 1;
            }
        }
        let glued = at > 0 && t.at(at - 1) == 0x200D;
        if !joins(unit_at(t, at)) && !glued {
            break;
        }
    }
    at
}
/// Letters that stand in a word together have the same kind. Scripts that are
/// written without a space in between are told apart, and signs are a kind of
/// their own.
fn kind_of(u: u16) -> u8 {
    match u {
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7FF => 2,
        0x3041..=0x309F => 3,
        0x30A0..=0x30FF | 0x31F0..=0x31FF => 4,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => 5,
        _ => {
            let c = char::from_u32(u32::from(u));
            u8::from(c.is_none_or(|c| c.is_alphanumeric() || c == '_'))
        }
    }
}
fn blank(u: u16) -> bool {
    is_space(u) || u == 0xA0
}
/// The place after the word that is at `i` or next.
pub fn word_after(t: &Text, i: usize) -> usize {
    let mut at = i;
    while at < t.len() && blank(t.at(at)) {
        at += 1;
    }
    let Some(kind) = (at < t.len()).then(|| kind_of(t.at(at))) else {
        return at;
    };
    while at < t.len() && !blank(t.at(at)) && kind_of(t.at(at)) == kind {
        at += 1;
    }
    at
}
pub fn word_before(t: &Text, i: usize) -> usize {
    let mut at = i;
    while at > 0 && blank(t.at(at - 1)) {
        at -= 1;
    }
    let Some(kind) = (at > 0).then(|| kind_of(t.at(at - 1))) else {
        return at;
    };
    while at > 0 && !blank(t.at(at - 1)) && kind_of(t.at(at - 1)) == kind {
        at -= 1;
    }
    at
}

// ---- Places in the tree ----

pub fn is_block(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        e.name.ns == ns!(html)
            && matches!(
                &*e.name.local,
                "address"
                    | "article"
                    | "aside"
                    | "blockquote"
                    | "body"
                    | "caption"
                    | "center"
                    | "dd"
                    | "details"
                    | "dialog"
                    | "dir"
                    | "div"
                    | "dl"
                    | "dt"
                    | "fieldset"
                    | "figcaption"
                    | "figure"
                    | "footer"
                    | "form"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "header"
                    | "hgroup"
                    | "html"
                    | "legend"
                    | "li"
                    | "listing"
                    | "main"
                    | "menu"
                    | "nav"
                    | "ol"
                    | "p"
                    | "plaintext"
                    | "pre"
                    | "search"
                    | "section"
                    | "summary"
                    | "table"
                    | "tbody"
                    | "td"
                    | "tfoot"
                    | "th"
                    | "thead"
                    | "tr"
                    | "ul"
                    | "xmp"
            )
    })
}
/// Things that go as a whole.
fn is_solid(dom: &Dom, n: NodeId) -> bool {
    let Some(e) = dom.element(n) else {
        return false;
    };
    if e.name.ns != ns!(html) {
        return true;
    }
    let shut = dom
        .attr(n, &local_name!("contenteditable"))
        .is_some_and(|v| v.eq_ignore_case("false"));
    shut || matches!(
        &*e.name.local,
        "audio"
            | "br"
            | "button"
            | "canvas"
            | "embed"
            | "hr"
            | "iframe"
            | "img"
            | "input"
            | "meter"
            | "object"
            | "progress"
            | "select"
            | "textarea"
            | "video"
    )
}
fn is_br(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("br"))
}
/// The block a place is in, `host` at the most.
pub fn block_of(dom: &Dom, n: NodeId, host: NodeId) -> NodeId {
    std::iter::once(n)
        .chain(dom.ancestors(n))
        .take_while(|&a| a != host)
        .find(|&a| is_block(dom, a))
        .unwrap_or(host)
}
/// White space between blocks, which nobody sees.
fn is_filler(dom: &Dom, n: NodeId) -> bool {
    let Some(t) = dom.char_data(n) else {
        return false;
    };
    if !dom.is_text(n) || t.is_empty() {
        return true;
    }
    let between_cells = || {
        dom.parent(n).and_then(|p| dom.element(p)).is_some_and(|e| {
            let parts = ["colgroup", "table", "tbody", "tfoot", "thead", "tr"];
            e.name.ns == ns!(html) && parts.contains(&&*e.name.local)
        })
    };
    let beside = || dom.prev(n).into_iter().chain(dom.next(n));
    t.units().all(is_space) && (beside().any(|x| is_block(dom, x)) || between_cells())
}
/// The `<br>` that keeps an empty line open, or ends a line that ends anyway.
fn is_padding(dom: &Dom, br: NodeId) -> bool {
    if !is_br(dom, br) {
        return false;
    }
    let mut at = br;
    loop {
        let mut next = dom.next(at);
        while let Some(n) = next.filter(|&n| dom.is_text(n) && dom.length(n) == 0) {
            next = dom.next(n);
        }
        match (next, dom.parent(at)) {
            (Some(n), _) => return is_block(dom, n),
            (None, Some(p)) if !is_block(dom, p) && dom.is_element(p) => at = p,
            _ => return true,
        }
    }
}

/// What lies next to a place within a host: the range a key takes away there.
/// The range joins two blocks when nothing but their border is in between.
pub fn beside(
    dom: &Dom,
    host: NodeId,
    at: Point,
    back: bool,
    unit: Unit,
) -> Option<(Point, Point)> {
    let (mut n, mut off) = at;
    let mut crossed = false;
    let ends = |a: Point, b: Point| if back { (b, a) } else { (a, b) };
    loop {
        if let Some(t) = dom.char_data(n) {
            let (i, len) = (off as usize, t.len());
            if !is_filler(dom, n) && if back { i > 0 } else { i < len } {
                if crossed {
                    return Some(ends(at, (n, off)));
                }
                let to = match (back, unit) {
                    (true, Unit::Char) => char_before(t, i),
                    (false, Unit::Char) => char_after(t, i),
                    (true, Unit::Word) => word_before(t, i),
                    (false, Unit::Word) => word_after(t, i),
                    (true, Unit::Line) => 0,
                    (false, Unit::Line) => len,
                };
                let far = if back { to == 0 } else { to == len };
                if far && unit == Unit::Word {
                    return Some(ends((n, off), word_goes_on(dom, host, n, back)));
                }
                return Some(ends((n, off), (n, to as u32)));
            }
        } else if let Some(c) = if back {
            off.checked_sub(1).and_then(|i| dom.child_at(n, i))
        } else {
            dom.child_at(n, off)
        } {
            let past = if back { off - 1 } else { off + 1 };
            if crate::selection::is_unseen(dom, c) {
                off = past;
                continue;
            }
            if is_solid(dom, c) {
                if is_padding(dom, c) && !back && !crossed {
                    (off, crossed) = (past, true);
                    continue;
                }
                let from = if crossed { at } else { (n, off) };
                let to = if !crossed || is_br(dom, c) { past } else { off };
                return Some(ends(from, (n, to)));
            }
            crossed |= is_block(dom, c);
            off = if back { dom.length(c) } else { 0 };
            n = c;
            continue;
        }
        if n == host {
            return None;
        }
        crossed |= is_block(dom, n);
        off = dom.index_of(n) + u32::from(!back);
        n = dom.parent(n)?;
    }
}

/// The end of a word that reaches the edge of a text and may go on in the next
/// one, as in `wo<b>rld</b>`.
fn word_goes_on(dom: &Dom, host: NodeId, mut n: NodeId, back: bool) -> Point {
    loop {
        let edge = if back { 0 } else { dom.length(n) };
        let last = |n: NodeId, back: bool| {
            let t = dom.char_data(n)?;
            let i = if back { 0 } else { t.len().checked_sub(1)? };
            (i < t.len()).then(|| t.at(i))
        };
        let next = beside(dom, host, (n, edge), back, Unit::Char)
            .filter(|(a, b)| a.0 == b.0 && a.0 != n && dom.char_data(a.0).is_some())
            .map(|(a, _)| a.0);
        let (Some(m), Some(here)) = (next, last(n, back)) else {
            return (n, edge);
        };
        let Some(there) = last(m, !back) else {
            return (n, edge);
        };
        if blank(here) || blank(there) || kind_of(here) != kind_of(there) {
            return (n, edge);
        }
        let Some(t) = dom.char_data(m) else {
            return (n, edge);
        };
        let to = if back {
            word_before(t, t.len())
        } else {
            word_after(t, 0)
        };
        if to != if back { 0 } else { t.len() } {
            return (m, to as u32);
        }
        n = m;
    }
}

// ---- Changing the tree ----

/// Leaves no line that has nothing in it, as it would vanish.
fn pad(dom: &mut Dom, block: NodeId, host: NodeId) {
    if block == host || !dom.is_element(block) {
        return;
    }
    let empty = dom
        .descendants(block)
        .all(|n| dom.is_element(n) && !is_solid(dom, n) || dom.is_text(n) && dom.length(n) == 0);
    if empty {
        let doc = dom.node(block).doc;
        let br = dom.make_element(doc, html_name("br"));
        // Inside the innermost element, so that the next letter looks the same.
        let mut inner = block;
        while let Some(c) = dom.child_elements(inner).next() {
            inner = c;
        }
        dom.append(br, inner);
    }
}
/// Takes a range away, and joins the lines at its ends into one. Gives the
/// place that is left.
pub fn erase(dom: &mut Dom, host: NodeId, start: Point, end: Point) -> Point {
    let (left, right) = (block_of(dom, start.0, host), block_of(dom, end.0, host));
    let marker = dom.new_range(start, end);
    let _ = dom.take_contents(start, end, Take::Away);
    let (mut at, tail) = marker.get();
    if start.0 != at.0 && dom.is_text(start.0) && dom.contains(host, start.0) {
        at = (start.0, start.1.min(dom.length(start.0)));
    }
    // `<b></b>` is of no use where the end of the range was, unless the caret
    // is in it: then the next letter is bold.
    let mut e = Some(tail.0)
        .filter(|&n| dom.is_element(n))
        .or(dom.parent(tail.0));
    while let Some(n) = e.filter(|&n| {
        n != host
            && !is_block(dom, n)
            && !is_solid(dom, n)
            && !dom.contains(n, at.0)
            && dom.contains(host, n)
            && dom
                .children(n)
                .all(|c| dom.is_text(c) && dom.length(c) == 0)
    }) {
        e = dom.parent(n);
        dom.remove(n);
    }
    if left != right && dom.contains(host, left) && dom.contains(host, right) {
        join(dom, host, at, left, tail, right);
    }
    if !dom.contains(host, at.0) {
        at = (host, 0);
    }
    pad(dom, left, host);
    at
}
/// Moves the rest of the line at `tail`, in the block `right`, to the end of
/// the line at `at`, in the block `left`.
fn join(dom: &mut Dom, host: NodeId, at: Point, left: NodeId, tail: Point, right: NodeId) {
    let up_to = |dom: &Dom, n: NodeId, top: NodeId| {
        std::iter::once(n)
            .chain(dom.ancestors(n))
            .find(|&a| dom.parent(a) == Some(top))
    };
    // Where the line on the left ends.
    let before = if at.0 == left {
        dom.child_at(left, at.1)
    } else {
        up_to(dom, at.0, left).and_then(|n| dom.next(n))
    };
    let first = if tail.0 == right {
        dom.child_at(right, tail.1)
    } else {
        up_to(dom, tail.0, right)
    };
    let mut line = Vec::new();
    let mut next = first;
    while let Some(n) = next {
        if is_block(dom, n) || Some(n) == before {
            break;
        }
        next = dom.next(n);
        if is_br(dom, n) {
            dom.remove(n);
            break;
        }
        line.push(n);
    }
    // A `<br>` that held the left line open is no longer needed.
    if let Some(b) = before.filter(|&b| is_br(dom, b) && !line.is_empty()) {
        let after = dom.next(b);
        dom.remove(b);
        for n in line {
            dom.insert(n, left, after);
        }
    } else {
        for n in line {
            dom.insert(n, left, before);
        }
    }
    drop_empty(dom, right, host, left);
}
/// Takes away a block that has nothing left in it, and what only held it.
fn drop_empty(dom: &mut Dom, block: NodeId, host: NodeId, keep: NodeId) {
    let mut n = block;
    while n != host && !dom.contains(n, keep) {
        let holds = dom.children(n).any(|c| {
            !(dom.is_text(c) && dom.char_data(c).is_some_and(|t| t.units().all(is_space)))
        });
        let Some(p) = dom.parent(n).filter(|_| !holds) else {
            return;
        };
        dom.remove(n);
        n = p;
    }
}

/// A space at the end of a line is not shown, so one before the caret there
/// has to be one that does not break. Once a letter follows it is a common one
/// again, or lines could not be broken anywhere.
fn keep_space(dom: &mut Dom, host: NodeId, at: Point) {
    if is_plain(dom, host) {
        return;
    }
    let Some(t) = dom.char_data(at.0) else { return };
    let i = at.1 as usize;
    let last = i.checked_sub(1).map(|i| t.at(i));
    let change = if last == Some(0x20) && i == t.len() {
        let next = beside(dom, host, at, false, Unit::Char);
        let ends = next.is_none_or(|(a, b)| block_of(dom, a.0, host) != block_of(dom, b.0, host));
        ends.then_some((i - 1, "\u{A0}"))
    } else if i > 2 && t.at(i - 2) == 0xA0 && !blank(t.at(i - 1)) && !blank(t.at(i - 3)) {
        Some((i - 2, " "))
    } else {
        None
    };
    if let Some((i, with)) = change {
        let _ = dom.replace_data(at.0, i as u32, 1, &with.into());
    }
}
/// Whether the white space in a host is kept as it is.
fn is_plain(dom: &Dom, n: NodeId) -> bool {
    std::iter::once(n).chain(dom.ancestors(n)).any(|a| {
        dom.is_html(a, &local_name!("pre"))
            || dom
                .attr(a, &local_name!("contenteditable"))
                .is_some_and(|v| v.eq_ignore_case("plaintext-only"))
    })
}
/// Puts text at a place. Gives the place behind it.
pub fn insert_text(dom: &mut Dom, at: Point, text: &Text) -> Point {
    let doc = dom.node(at.0).doc;
    let (n, off) = if dom.char_data(at.0).is_some() {
        at
    } else {
        let before = at.1.checked_sub(1).and_then(|i| dom.child_at(at.0, i));
        let after = dom.child_at(at.0, at.1);
        match (before, after) {
            (Some(t), _) if dom.is_text(t) => (t, dom.length(t)),
            (_, Some(t)) if dom.is_text(t) => (t, 0),
            _ => {
                let t = dom.make_text(doc, Text::new());
                dom.insert(t, at.0, after);
                (t, 0)
            }
        }
    };
    let mut units: Vec<u16> = text.units().collect();
    let old = dom.char_data(n).cloned().unwrap_or_default();
    if old.is_empty() && !text.is_empty() {
        if let Some(br) = dom.next(n).filter(|&b| is_padding(dom, b)) {
            dom.remove(br);
        }
    }
    let i = off as usize;
    if !is_plain(dom, n) {
        const HARD: u16 = 0xA0;
        // A space at the edge of a line, or next to another, would not show.
        let mut last = if i == 0 { 32 } else { old.at(i - 1) };
        let next = if i < old.len() { old.at(i) } else { 32 };
        let count = units.len();
        for (k, u) in units.iter_mut().enumerate() {
            let at_end = k + 1 == count && next == 32;
            if *u == 32 && (last == 32 || at_end) {
                *u = HARD;
            }
            last = *u;
        }
        // One that was made hard only because it was the last is soft again.
        let soft = units.first().is_some_and(|&u| !blank(u))
            && i > 1
            && old.at(i - 1) == HARD
            && !blank(old.at(i - 2));
        if soft {
            let _ = dom.replace_data(n, off - 1, 1, &Text::from(" "));
        }
    }
    let added = Text::from_units(units);
    let _ = dom.replace_data(n, off, 0, &added);
    (n, off + added.len() as u32)
}
/// A place between children, splitting a text if need be.
pub fn open_up(dom: &mut Dom, at: Point) -> Point {
    if dom.char_data(at.0).is_none() {
        return at;
    }
    let (Some(p), i) = (dom.parent(at.0), dom.index_of(at.0)) else {
        return at;
    };
    if at.1 == 0 {
        return (p, i);
    }
    if at.1 < dom.length(at.0) {
        let _ = dom.split_text(at.0, at.1);
    }
    (p, i + 1)
}
pub fn insert_break(dom: &mut Dom, host: NodeId, at: Point) -> Point {
    if is_plain(dom, at.0) {
        let block = block_of(dom, at.0, host);
        let last = beside(dom, block, at, false, Unit::Char).is_none();
        let to = insert_text(dom, at, &Text::from(if last { "\n\n" } else { "\n" }));
        return (to.0, to.1 - u32::from(last));
    }
    let (p, i) = open_up(dom, at);
    let doc = dom.node(p).doc;
    let next = dom.child_at(p, i);
    let br = dom.make_element(doc, html_name("br"));
    dom.insert(br, p, next);
    if is_padding(dom, br) {
        // The last one of a line does not show.
        let more = dom.make_element(doc, html_name("br"));
        dom.insert(more, p, next);
    }
    (p, i + 1)
}
/// Puts a run of a line that lies loose in `parent` into a block of its own.
pub fn wrap_line(dom: &mut Dom, parent: NodeId, at: Point, name: &str) -> NodeId {
    let doc = dom.node(parent).doc;
    let mut first = if at.0 == parent {
        let i = at.1;
        dom.child_at(parent, i)
            .filter(|&c| !is_block(dom, c))
            .or_else(|| i.checked_sub(1).and_then(|i| dom.child_at(parent, i)))
            .filter(|&c| !is_block(dom, c))
    } else {
        std::iter::once(at.0)
            .chain(dom.ancestors(at.0))
            .find(|&a| dom.parent(a) == Some(parent))
    };
    let loose = |dom: &Dom, n: NodeId| !is_block(dom, n) && !is_br(dom, n);
    while let Some(p) = first.and_then(|f| dom.prev(f)).filter(|&p| loose(dom, p)) {
        first = Some(p);
    }
    let block = dom.make_element(doc, html_name(name));
    let before = first.or_else(|| dom.child_at(parent, if at.0 == parent { at.1 } else { 0 }));
    dom.insert(block, parent, before);
    let mut next = first;
    while let Some(n) = next.filter(|&n| !is_block(dom, n)) {
        next = dom.next(n);
        dom.append(n, block);
        if is_br(dom, n) {
            break;
        }
    }
    block
}
/// What Enter does: ends a paragraph and begins the next.
fn insert_paragraph(dom: &mut Dom, host: NodeId, at: Point) -> Point {
    let divides = dom.local(host).is_some_and(|l| {
        matches!(
            &**l,
            "article"
                | "aside"
                | "blockquote"
                | "body"
                | "center"
                | "dd"
                | "details"
                | "div"
                | "fieldset"
                | "figcaption"
                | "figure"
                | "footer"
                | "form"
                | "header"
                | "li"
                | "main"
                | "nav"
                | "section"
                | "td"
                | "th"
        )
    });
    let mut block = block_of(dom, at.0, host);
    if is_plain(dom, at.0) || (block == host && !divides) {
        return insert_break(dom, host, at);
    }
    let holds_others = dom
        .local(block)
        .is_some_and(|l| matches!(&**l, "td" | "th" | "caption" | "blockquote" | "dd" | "dl"));
    let mut at = at;
    if block == host || holds_others {
        let in_text = dom.char_data(at.0).is_some();
        let child = (!in_text && at.0 == block)
            .then(|| dom.child_at(block, at.1))
            .flatten();
        let made = wrap_line(dom, block, at, "div");
        if at.0 == block {
            at = match child.filter(|&c| dom.parent(c) == Some(made)) {
                Some(c) => (made, dom.index_of(c)),
                None => (made, dom.child_count(made)),
            };
        }
        block = made;
    }
    let bare = beside(dom, block, at, true, Unit::Char).is_none()
        && beside(dom, block, at, false, Unit::Char).is_none();
    let is_item = dom.is_html(block, &local_name!("li"));
    if is_item && bare {
        return leave_list(dom, host, block);
    }
    let end = (block, dom.child_count(block));
    let last = beside(dom, block, at, false, Unit::Char).is_none();
    let rest = dom.take_contents(at, end, Take::Out);
    let heading = dom
        .local(block)
        .is_some_and(|l| matches!(&**l, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"));
    let doc = dom.node(block).doc;
    let next = if heading && last {
        dom.make_element(doc, html_name("div"))
    } else {
        let copy = dom.clone_node(block, None, false);
        dom.remove_attr(copy, &local_name!("id"));
        copy
    };
    if let Ok(t) = rest {
        dom.append(t.fragment, next);
    }
    if let Some(p) = dom.parent(block) {
        let after = dom.next(block);
        dom.insert(next, p, after);
    }
    pad(dom, block, host);
    pad(dom, next, host);
    start_of(dom, next)
}
/// The first place in a block where a letter can go.
fn start_of(dom: &Dom, block: NodeId) -> Point {
    let mut n = block;
    while let Some(c) = dom.first(n) {
        if is_solid(dom, c) || dom.char_data(c).is_some() && !dom.is_text(c) {
            break;
        }
        n = c;
    }
    (n, 0)
}
/// Enter in an empty item ends the list.
fn leave_list(dom: &mut Dom, host: NodeId, item: NodeId) -> Point {
    let doc = dom.node(item).doc;
    let Some(list) = dom.parent(item).filter(|&l| l != host) else {
        return (item, 0);
    };
    let Some(out) = dom.parent(list) else {
        return (item, 0);
    };
    let nested = dom.is_html(out, &local_name!("li"));
    let new = dom.make_element(doc, html_name(if nested { "li" } else { "div" }));
    let rest: Vec<NodeId> = std::iter::successors(dom.next(item), |&n| dom.next(n)).collect();
    let (parent, at) = if nested {
        (dom.parent(out).unwrap_or(out), dom.next(out))
    } else {
        (out, dom.next(list))
    };
    if rest.iter().any(|&n| dom.is_element(n)) {
        let tail = dom.clone_node(list, None, false);
        for n in rest {
            dom.append(n, tail);
        }
        if nested {
            dom.append(tail, new);
            dom.insert(new, parent, at);
        } else {
            dom.insert(tail, parent, at);
            dom.insert(new, parent, Some(tail));
        }
    } else {
        dom.insert(new, parent, at);
    }
    dom.remove(item);
    drop_empty(dom, list, host, new);
    let first = dom.first(new);
    if first.is_none_or(|f| is_block(dom, f)) {
        let br = dom.make_element(doc, html_name("br"));
        dom.insert(br, new, first);
    }
    (new, 0)
}

// ---- With the selection ----

/// The host with the selection in it, where the selection begins and ends.
pub fn place(vm: &mut Vm) -> Option<(NodeId, Point, Point)> {
    let (a, b) = crate::selection::ordered(vm)?;
    let p = page(vm);
    let host = editing_host(p, a.0)?;
    (editing_host(p, b.0) == Some(host)).then_some((host, a, b))
}
/// The caret goes into a host that has just got the focus, unless it is there.
pub fn enter(vm: &mut Vm, host: NodeId) {
    if let Some((h, ..)) = place(vm) {
        if h == host {
            return;
        }
    }
    let at = start_of(&page(vm).dom, host);
    crate::selection::mark(vm, at, at);
}
/// The place behind the last letter in an element.
fn last_place(dom: &Dom, n: NodeId) -> Point {
    let mut n = n;
    while let Some(c) = dom.children(n).last().filter(|&c| !is_solid(dom, c)) {
        n = c;
    }
    let len = dom.length(n);
    let ends = len > 0 && dom.child_at(n, len - 1).is_some_and(|c| is_padding(dom, c));
    (n, len - u32::from(ends))
}
/// The caret goes to where the person pressed: into `n`, after so many letters
/// or children of it, or behind all of it when that is not known.
pub fn put_caret(vm: &mut Vm, n: NodeId, offset: Option<u32>) {
    let dom = &page(vm).dom;
    let at = match offset {
        Some(o) => (n, o.min(dom.length(n))),
        None => last_place(dom, n),
    };
    crate::selection::mark(vm, at, at);
}

fn tell(
    vm: &mut Vm,
    n: NodeId,
    kind: &str,
    input: &str,
    data: Value,
    transfer: Value,
    ranges: Value,
) -> Res<bool> {
    let how = How {
        bubbles: true,
        cancelable: kind == "beforeinput",
        composed: true,
    };
    let name = vm.new_str(input);
    let fields = [
        ("view", crate::windows::this(vm)),
        ("inputType", name),
        ("data", data),
        ("dataTransfer", transfer),
        ("targetRanges", ranges),
    ];
    let e = trusted(vm, &INPUT_EVENT, kind, how, &fields);
    dispatch(vm, Target::Node(n), e)
}
/// Asks the page whether an edit may go on. `ranges` are what it will touch.
pub fn ask(
    vm: &mut Vm,
    n: NodeId,
    input: &str,
    data: Value,
    transfer: Value,
    ranges: &[(Point, Point)],
) -> Res<bool> {
    let mut list = Vec::new();
    for &(a, b) in ranges {
        list.push(crate::range::new_static(vm, a, b).into());
    }
    let list: Obj = vm.new_array(list);
    vm.root(list.into());
    tell(vm, n, "beforeinput", input, data, transfer, list.into())
}
/// Sends `textInput`, which came before `beforeinput` and is still listened to.
pub fn text_event(vm: &mut Vm, n: NodeId, t: &Text) -> Res<bool> {
    let how = How {
        bubbles: true,
        cancelable: true,
        composed: true,
    };
    let data = crate::conv::value(vm, t);
    let fields = [("view", crate::windows::this(vm)), ("data", data)];
    let e = trusted(vm, &TEXT_EVENT, "textInput", how, &fields);
    dispatch(vm, Target::Node(n), e)
}
/// Tells the page that an edit was made.
pub fn told(vm: &mut Vm, n: NodeId, input: &str, data: Value, transfer: Value) -> Res<()> {
    let list = vm.new_array(Vec::new());
    vm.root(list.into());
    tell(vm, n, "input", input, data, transfer, list.into()).map(|_| ())
}

/// Makes an edit where the selection is. `by_script` for `execCommand`, of
/// which only `input` tells. False when nothing was done.
pub fn edit(vm: &mut Vm, edit: &Edit, by_script: bool) -> Res<bool> {
    let Some((host, start, end)) = place(vm) else {
        return Ok(false);
    };
    let marked = start != end;
    let input = edit.name(marked);
    let rich = !is_plain(&page(vm).dom, host);
    let (data, transfer) = match edit {
        Edit::Text(t) => (crate::conv::value(vm, t), Value::NULL),
        Edit::Paste(t, html) if rich => {
            let transfer = crate::transfer::with_text(vm, t, html.as_ref());
            (Value::NULL, transfer.into())
        }
        Edit::Paste(t, _) => (crate::conv::value(vm, t), Value::NULL),
        _ => (Value::NULL, Value::NULL),
    };
    vm.root(data);
    let reach = |vm: &mut Vm| -> Option<(Point, Point)> {
        let (h, a, b) = place(vm)?;
        match edit {
            Edit::Delete { back, unit } if a == b => beside(&page(vm).dom, h, a, *back, *unit),
            _ => Some((a, b)),
        }
    };
    let range = reach(vm);
    if !by_script {
        let ranges: Vec<_> = range.into_iter().collect();
        if !ask(vm, host, input, data, transfer, &ranges)? {
            return Ok(false);
        }
    }
    if !by_script {
        // The older event for the same thing.
        let t = match edit {
            Edit::Text(t) => Some(t.clone()),
            Edit::Paragraph | Edit::Line => Some("\n".into()),
            _ => None,
        };
        if let Some(t) = t {
            if !text_event(vm, host, &t)? {
                return Ok(false);
            }
        }
    }
    // The page may have moved the selection or taken the host away.
    let Some((host, ..)) = place(vm) else {
        return Ok(false);
    };
    let Some((start, end)) = reach(vm) else {
        // Nothing to take away; the page hears of the key all the same.
        if !by_script {
            told(vm, host, input, data, transfer)?;
        }
        return Ok(false);
    };
    let typing = matches!(edit, Edit::Text(_));
    crate::undo::before_edit(vm, host, typing);
    let dom = &mut page(vm).dom;
    let mut at = start;
    if start != end {
        at = erase(dom, host, start, end);
    }
    let copied = match edit {
        Edit::Paste(_, Some(html)) if rich => fragment_for(dom, host, at, html),
        _ => None,
    };
    match edit {
        Edit::Paste(..) if copied.is_some() => {
            if let Some(f) = copied {
                at = crate::commands::put(dom, at, f);
            }
        }
        Edit::Text(t) | Edit::Paste(t, _) => {
            for (i, line) in lines(t).iter().enumerate() {
                if i > 0 {
                    at = insert_break(dom, host, at);
                }
                if !line.is_empty() {
                    at = insert_text(dom, at, line);
                }
            }
        }
        Edit::Paragraph => at = insert_paragraph(dom, host, at),
        Edit::Line => at = insert_break(dom, host, at),
        Edit::Delete { .. } | Edit::Cut => {}
    }
    if !matches!(edit, Edit::Paste(..)) {
        keep_space(dom, host, at);
    }
    crate::selection::mark(vm, at, at);
    settle(vm)?;
    crate::undo::after_edit(vm, host, typing);
    told(vm, host, input, data, transfer)?;
    Ok(true)
}
/// A text line by line, however the lines end.
/// HTML as nodes to put at a place. Blocks do not go into a paragraph, so then
/// it is only the text.
fn fragment_for(dom: &mut Dom, host: NodeId, at: Point, html: &Text) -> Option<NodeId> {
    let how = kobo_dom::parse::Reading {
        scripting: true,
        inert: true,
        ..Default::default()
    };
    let f = kobo_dom::parse::parse_fragment(dom, host, html, how);
    let blocks = dom.descendants(f).any(|n| is_block(dom, n));
    (!blocks || block_of(dom, at.0, host) == host).then_some(f)
}

pub fn lines(t: &Text) -> Vec<Text> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut i = 0;
    while i < t.len() {
        let u = t.at(i);
        if u == 10 || u == 13 {
            out.push(t.slice(from, i));
            if u == 13 && i + 1 < t.len() && t.at(i + 1) == 10 {
                i += 1;
            }
            from = i + 1;
        }
        i += 1;
    }
    out.push(t.slice(from, t.len()));
    out
}
/// Moves the caret, or with `extend` only the end that is being drawn.
pub fn go(vm: &mut Vm, back: bool, unit: Unit, extend: bool) -> bool {
    match place(vm) {
        Some((host, ..)) => go_in(vm, host, back, unit, extend),
        None => false,
    }
}
/// The same for a selection that need not be in something to write in: `host`
/// is what it cannot leave.
pub fn go_in(vm: &mut Vm, host: NodeId, back: bool, unit: Unit, extend: bool) -> bool {
    let Some((anchor, focus)) = crate::selection::sides(vm) else {
        return false;
    };
    let dom = &page(vm).dom;
    let to = if anchor != focus && !extend && unit != Unit::Line {
        let (a, b) = crate::selection::ordered(vm).unwrap_or((anchor, focus));
        if back {
            a
        } else {
            b
        }
    } else {
        let mut at = focus;
        loop {
            let Some((a, b)) = beside(dom, host, at, back, unit) else {
                break at;
            };
            let next = if back { a } else { b };
            // A line may be written in several pieces.
            let same = block_of(dom, next.0, host) == block_of(dom, at.0, host);
            let cut = |n: NodeId| dom.is_element(n);
            if unit != Unit::Line {
                break next;
            }
            if !same || cut(next.0) || next == at {
                break at;
            }
            at = next;
        }
    };
    crate::selection::mark(vm, if extend { anchor } else { to }, to);
    true
}
/// The first or the last place for the caret in a host.
pub fn end_of(dom: &Dom, host: NodeId, first: bool) -> Point {
    let texts = |n: &NodeId| dom.is_text(*n) && !is_filler(dom, *n);
    let found = if first {
        dom.descendants(host).find(texts)
    } else {
        let mut last = host;
        while let Some(n) = dom.node(last).last {
            last = n;
        }
        std::iter::successors(Some(last), |&n| dom.preceding(n, host)).find(texts)
    };
    match found {
        Some(n) if first => (n, 0),
        Some(n) => (n, dom.length(n)),
        None if first => (host, 0),
        None => (host, dom.child_count(host)),
    }
}
/// Marks all there is in the host, or on the page.
pub fn select_all(vm: &mut Vm) {
    let host = place(vm).map(|p| p.0);
    let p: &mut Page = page(vm);
    let doc = p.doc();
    let Some(n) = host.or_else(|| p.dom.body(doc)) else {
        return;
    };
    let (from, to) = match host {
        Some(_) => (start_of(&p.dom, n), last_place(&p.dom, n)),
        None => ((n, 0), (n, p.dom.child_count(n))),
    };
    crate::selection::mark(vm, from, to);
}

/// Whether the focus is where the caret is, so that typing goes there.
pub fn is_active(vm: &mut Vm) -> bool {
    let Some((host, ..)) = place(vm) else {
        return false;
    };
    let at = focus::focused(page(vm));
    at.is_some_and(|a| page(vm).dom.contains(host, a) || a == host)
}

/// For tests and programs that want to see where the caret is.
pub fn caret(vm: &mut Vm) -> Option<(Value, u32)> {
    let (_, focus) = crate::selection::sides(vm)?;
    Some((wrap(vm, focus.0), focus.1))
}
