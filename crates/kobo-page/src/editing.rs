//! Writing in elements that are open for it with `contenteditable`: what the
//! keys and the clipboard do to the tree there, and `document.execCommand`.
//!
//! There is no layout to ask what a line or a block is, so the names of the
//! elements decide.

use crate::changes::settle;
use crate::event::{dispatch, trusted, How, Target, INPUT_EVENT, TEXT_EVENT};
use crate::focus::{self, editing_host};
use crate::page::{page, wrap, Page, Part};
use kobo_dom::range::Point;
use kobo_dom::{is_space, local_name, ns, Dom, NodeId, Text};
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashSet;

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
    /// Takes the marked text away; it was carried to another place.
    Taken,
    /// Puts something from the clipboard in: its text, and the HTML of it when
    /// it was copied from this page.
    Paste(Text, Option<Text>),
    /// Something that was carried here was let fall.
    Fallen(Text),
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
            Edit::Taken => "deleteByDrag",
            Edit::Paste(..) => "insertFromPaste",
            Edit::Fallen(_) => "insertFromDrop",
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
/// The word that a place is in or next to, or the space there.
pub fn word_at(t: &Text, i: usize) -> (usize, usize) {
    let len = t.len();
    let here = (i < len && !blank(t.at(i))).then_some(i);
    let before = i.checked_sub(1).filter(|&b| b < len && !blank(t.at(b)));
    let Some(at) = here.or(before) else {
        let i = i.min(len);
        let from = (0..i).rev().take_while(|&k| blank(t.at(k))).count();
        let to = (i..len).take_while(|&k| blank(t.at(k))).count();
        return (i - from, i + to);
    };
    let kind = kind_of(t.at(at));
    let is_in = |k: &usize| !blank(t.at(*k)) && kind_of(t.at(*k)) == kind;
    let from = (0..at).rev().take_while(is_in).count();
    let to = (at..len).take_while(is_in).count();
    (at - from, at + to)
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
                    let (a, b) = if back { (to, i) } else { (i, to) };
                    let begun = (a..b).any(|k| !blank(t.at(k)));
                    return Some(ends((n, off), word_goes_on(dom, host, n, back, begun)));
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
/// one, as in `wo<b>rld</b>`. When it has not `begun`, there were only spaces.
fn word_goes_on(dom: &Dom, host: NodeId, n: NodeId, back: bool, begun: bool) -> Point {
    let (mut n, mut begun) = (n, begun);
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
        if begun && (blank(here) || blank(there) || kind_of(here) != kind_of(there)) {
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
        begun |= t.units().any(|u| !blank(u));
        n = m;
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
fn takes_text_only(dom: &Dom, n: NodeId) -> bool {
    let v = dom.attr(n, &local_name!("contenteditable"));
    v.is_some_and(|v| v.eq_ignore_case("plaintext-only"))
}
/// The innermost place at the start of something.
pub fn start_of(dom: &Dom, block: NodeId) -> Point {
    let mut n = block;
    while let Some(c) = dom.first(n) {
        if is_solid(dom, c) || dom.char_data(c).is_some() && !dom.is_text(c) {
            break;
        }
        n = c;
    }
    (n, 0)
}
// ---- Whole documents ----

/// The documents that are open for writing as a whole.
#[derive(Default)]
struct Designed(HashSet<NodeId>);
impl Part for Designed {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&n| !gone(n));
    }
}
/// The root of a document whose `designMode` is on, for a node in it.
pub fn designed_root(p: &Page, n: NodeId) -> Option<NodeId> {
    let doc = p.dom.root(n);
    let all = p.part_ref::<Designed>()?;
    if !all.0.contains(&doc) {
        return None;
    }
    p.dom.document_element(doc)
}
/// Where the text of a host is: a document has its text in the body.
fn room(dom: &Dom, host: NodeId) -> NodeId {
    if dom.is_html(host, &local_name!("html")) {
        dom.child_elements(host)
            .find(|&c| dom.is_html(c, &local_name!("body")))
            .unwrap_or(host)
    } else {
        host
    }
}
/// `document.designMode`
pub fn design_mode(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = crate::conv::this_document(vm, c)?;
    let on = page(vm).part::<Designed>().0.contains(&doc);
    Ok(vm.new_str(if on { "on" } else { "off" }))
}
pub fn set_design_mode(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = crate::conv::this_document(vm, c)?;
    let v = c.arg(vm, 0);
    let v = crate::conv::text(vm, v)?;
    let all = &mut page(vm).part::<Designed>().0;
    if v.eq_ignore_case("on") {
        if all.insert(doc) && page(vm).doc() == doc {
            let dom = &page(vm).dom;
            if let Some(root) = dom.document_element(doc) {
                let at = start_of(dom, room(dom, root));
                crate::selection::mark(vm, at, at);
            }
        }
    } else if v.eq_ignore_case("off") {
        all.remove(&doc);
    }
    Ok(Value::UNDEFINED)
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
        if page(vm).dom.contains(host, h) {
            return;
        }
    }
    let dom = &page(vm).dom;
    let at = start_of(dom, room(dom, host));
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
    let rich = !is_plain(&page(vm).dom, host);
    let edit = match edit {
        // Where nothing but text goes, Enter ends a line and no more.
        Edit::Paragraph if !by_script && takes_text_only(&page(vm).dom, host) => &Edit::Line,
        edit => edit,
    };
    let input = edit.name(marked);
    let (data, transfer) = match edit {
        Edit::Text(t) => (crate::conv::value(vm, t), Value::NULL),
        Edit::Paste(t, html) if rich => {
            let transfer = crate::transfer::with_text(vm, t, html.as_ref());
            (Value::NULL, transfer.into())
        }
        Edit::Paste(t, _) => (crate::conv::value(vm, t), Value::NULL),
        Edit::Fallen(t) if rich => {
            let transfer = crate::transfer::with_text(vm, t, None);
            (Value::NULL, transfer.into())
        }
        Edit::Fallen(t) => (crate::conv::value(vm, t), Value::NULL),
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
    let Some(range) = (match (edit, place(vm)) {
        // A key that takes a letter away finds out itself what is to go.
        (
            Edit::Delete {
                unit: Unit::Char, ..
            },
            Some((_, a, b)),
        ) => Some((a, b)),
        _ => reach(vm),
    }) else {
        // Nothing to take away; the page hears of the key all the same.
        if !by_script {
            told(vm, host, input, data, transfer)?;
        }
        return Ok(true);
    };
    let typing = matches!(edit, Edit::Text(_));
    crate::undo::before_edit(vm, host, typing);
    crate::commands::write(vm, host, range, edit);
    settle(vm)?;
    crate::undo::after_edit(vm, host, typing);
    told(vm, host, input, data, transfer)?;
    Ok(true)
}
/// A text line by line, however the lines end.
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
    // One that has the focus needs no caret in it yet.
    let host = host.or_else(|| focus::focused(p).filter(|&n| editing_host(p, n) == Some(n)));
    let doc = p.doc();
    let Some(n) = host.or_else(|| p.dom.body(doc)) else {
        return;
    };
    let (from, to) = match host {
        Some(_) => {
            let n = room(&p.dom, n);
            (start_of(&p.dom, n), last_place(&p.dom, n))
        }
        None => ((n, 0), (n, p.dom.child_count(n))),
    };
    crate::selection::mark(vm, from, to);
}

/// Whether the focus is where the caret is, so that typing goes there.
pub fn is_active(vm: &mut Vm) -> bool {
    let Some((host, ..)) = place(vm) else {
        return false;
    };
    let p = page(vm);
    match focus::focused(p) {
        // One of these may be in another, with something that cannot be written
        // in between. What is typed goes where the caret is.
        Some(a) => {
            p.dom.contains(host, a) || p.dom.contains(a, host) && editing_host(p, a) == Some(a)
        }
        None => p.dom.document_element(p.doc()) == Some(host),
    }
}

/// For tests and programs that want to see where the caret is.
pub fn caret(vm: &mut Vm) -> Option<(Value, u32)> {
    let (_, focus) = crate::selection::sides(vm)?;
    Some((wrap(vm, focus.0), focus.1))
}
