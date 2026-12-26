//! `document.execCommand` and its like, and the clipboard keys. A page may put
//! something on the clipboard this way, but never read what a person has there
//! unless that person pastes it.

use crate::conv::{self, text};
use crate::editing::{self, block_of, erase, is_block, place, Edit, Unit};
use crate::event::{dispatch, trusted, How, Target, CLIPBOARD_EVENT};
use crate::idl::{op, Method};
use crate::page::page;
use crate::ui::Ui;
use kobo_dom::range::Point;
use kobo_dom::tree::html_name;
use kobo_dom::{local_name, Dom, LocalName, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};

pub static METHODS: &[Method] = &[
    op("execCommand", 1, exec),
    op("queryCommandEnabled", 1, |vm, c| {
        let name = name_of(vm, c)?;
        let on = find(&name).is_some_and(|k| enabled(vm, k));
        Ok(Value::bool(on))
    }),
    op("queryCommandIndeterm", 1, |vm, c| {
        let name = name_of(vm, c)?;
        let marks = marks_of(vm, &name);
        Ok(Value::bool(
            marks.iter().any(|m| *m) && !marks.iter().all(|m| *m),
        ))
    }),
    op("queryCommandState", 1, |vm, c| {
        let name = name_of(vm, c)?;
        let marks = marks_of(vm, &name);
        Ok(Value::bool(!marks.is_empty() && marks.iter().all(|m| *m)))
    }),
    op("queryCommandSupported", 1, |vm, c| {
        let name = name_of(vm, c)?;
        Ok(Value::bool(find(&name).is_some()))
    }),
    op("queryCommandValue", 1, |vm, c| {
        let name = name_of(vm, c)?;
        let v = match &*name {
            "defaultparagraphseparator" => "div".to_string(),
            "formatblock" => match place(vm) {
                Some((host, at, _)) => {
                    let dom = &page(vm).dom;
                    let b = block_of(dom, at.0, host);
                    dom.local(b)
                        .filter(|_| b != host)
                        .map(ToString::to_string)
                        .unwrap_or_default()
                }
                None => String::new(),
            },
            _ => String::new(),
        };
        Ok(vm.new_str(&v))
    }),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Insert,
    /// Text that looks different: the element that does it.
    Look(&'static str),
    List(&'static str),
    Justify(&'static str),
    Style(&'static str),
    Clip,
    Select,
    Setting,
    /// Whether it does again what was taken back.
    History(bool),
    Other,
}
/// The command, what `inputType` calls it, and what it does.
type Command = (&'static str, &'static str, Kind);
static COMMANDS: &[Command] = &[
    (
        "backcolor",
        "formatBackColor",
        Kind::Style("background-color"),
    ),
    ("bold", "formatBold", Kind::Look("b")),
    ("copy", "", Kind::Clip),
    ("createlink", "insertLink", Kind::Other),
    ("cut", "deleteByCut", Kind::Clip),
    ("defaultparagraphseparator", "", Kind::Setting),
    ("delete", "", Kind::Insert),
    ("fontname", "formatFontName", Kind::Style("font-family")),
    ("fontsize", "", Kind::Style("font-size")),
    ("forecolor", "formatFontColor", Kind::Style("color")),
    ("formatblock", "", Kind::Other),
    ("forwarddelete", "", Kind::Insert),
    (
        "hilitecolor",
        "formatBackColor",
        Kind::Style("background-color"),
    ),
    ("indent", "formatIndent", Kind::Other),
    ("inserthorizontalrule", "insertHorizontalRule", Kind::Other),
    ("inserthtml", "", Kind::Other),
    ("insertimage", "", Kind::Other),
    ("insertlinebreak", "", Kind::Insert),
    ("insertorderedlist", "insertOrderedList", Kind::List("ol")),
    ("insertparagraph", "", Kind::Insert),
    ("inserttext", "", Kind::Insert),
    (
        "insertunorderedlist",
        "insertUnorderedList",
        Kind::List("ul"),
    ),
    ("italic", "formatItalic", Kind::Look("i")),
    (
        "justifycenter",
        "formatJustifyCenter",
        Kind::Justify("center"),
    ),
    ("justifyfull", "formatJustifyFull", Kind::Justify("justify")),
    ("justifyleft", "formatJustifyLeft", Kind::Justify("left")),
    ("justifyright", "formatJustifyRight", Kind::Justify("right")),
    ("outdent", "formatOutdent", Kind::Other),
    ("paste", "insertFromPaste", Kind::Clip),
    ("redo", "historyRedo", Kind::History(true)),
    ("removeformat", "formatRemove", Kind::Other),
    ("selectall", "", Kind::Select),
    ("strikethrough", "formatStrikeThrough", Kind::Look("strike")),
    ("stylewithcss", "", Kind::Setting),
    ("subscript", "formatSubscript", Kind::Look("sub")),
    ("superscript", "formatSuperscript", Kind::Look("sup")),
    ("underline", "formatUnderline", Kind::Look("u")),
    ("undo", "historyUndo", Kind::History(false)),
    ("unlink", "", Kind::Other),
    ("unselect", "", Kind::Select),
];
fn name_of(vm: &mut Vm, c: &Call) -> Res<String> {
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    Ok(text(vm, v)?.to_ascii_lower().to_str())
}
fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.0 == name)
}
/// The field or editable element that commands are for.
fn target(vm: &mut Vm) -> Option<NodeId> {
    crate::field::focused(page(vm)).or_else(|| place(vm).map(|p| p.0))
}
/// The keys for a command. The page may refuse it.
pub fn by_key(vm: &mut Vm, name: &str) -> Res<()> {
    let Some(k) = find(name) else { return Ok(()) };
    if let Kind::History(redo) = k.2 {
        if let Some(n) = target(vm) {
            crate::undo::go(vm, n, redo, false)?;
        }
        return Ok(());
    }
    if crate::field::focused(page(vm)).is_some() {
        return Ok(());
    }
    let Some((host, a, b)) = place(vm) else {
        return Ok(());
    };
    if editing::ask(vm, host, k.1, Value::NULL, Value::NULL, &[(a, b)])? {
        shape(vm, k, &Text::new())?;
    }
    Ok(())
}
fn enabled(vm: &mut Vm, k: &Command) -> bool {
    match (k.0, k.2) {
        // Only while a person has just done something.
        ("copy" | "cut", _) => crate::ui::activation(page(vm)).0 && !marked_text(vm).is_empty(),
        ("paste", _) => false,
        (_, Kind::Select | Kind::Setting) => true,
        (_, Kind::History(redo)) => target(vm).is_some_and(|n| crate::undo::can(page(vm), n, redo)),
        (_, Kind::Insert) if crate::field::focused(page(vm)).is_some() => true,
        _ => place(vm).is_some(),
    }
}
fn exec(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = name_of(vm, c)?;
    conv::this_document(vm, c)?;
    let v = c.arg(vm, 2);
    let value = if v.is_undefined() {
        Text::new()
    } else {
        text(vm, v)?
    };
    let Some(k) = find(&name).filter(|k| enabled(vm, k)) else {
        return Ok(Value::FALSE);
    };
    // One that a listener of the last one gives would never end.
    if page(vm).part::<Ui>().commanding > 8 {
        return Ok(Value::FALSE);
    }
    page(vm).part::<Ui>().commanding += 1;
    let done = run(vm, k, &value);
    page(vm).part::<Ui>().commanding -= 1;
    Ok(Value::bool(done?))
}
fn run(vm: &mut Vm, k: &Command, value: &Text) -> Res<bool> {
    let delete = |back| Edit::Delete {
        back,
        unit: Unit::Char,
    };
    let e = match k.0 {
        "inserttext" => Edit::Text(value.clone()),
        "insertparagraph" => Edit::Paragraph,
        "insertlinebreak" => Edit::Line,
        "delete" => delete(true),
        "forwarddelete" => delete(false),
        "undo" | "redo" => {
            return match target(vm) {
                Some(n) => crate::undo::go(vm, n, k.0 == "redo", true),
                None => Ok(false),
            }
        }
        "copy" => return clip(vm, "copy"),
        "cut" => return clip(vm, "cut"),
        "selectall" => {
            select_all(vm);
            return Ok(true);
        }
        "unselect" => {
            crate::selection::clear(vm);
            return Ok(true);
        }
        _ if k.2 == Kind::Setting => return Ok(true),
        _ => return shape(vm, k, value),
    };
    crate::typing::edit(vm, &e, true)
}

// ---- The clipboard ----

/// What is marked, in the control with the focus or on the page.
fn marked_text(vm: &mut Vm) -> Text {
    match crate::field::focused(page(vm)) {
        Some(n) => crate::field::marked(page(vm), n),
        None => crate::selection::selected_text(vm),
    }
}
fn clip_event(vm: &mut Vm, kind: &str, transfer: Value) -> Res<bool> {
    let n = crate::typing::listener(page(vm));
    let n = match crate::selection::ordered(vm) {
        Some((a, _)) if crate::field::focused(page(vm)).is_none() => {
            let dom = &page(vm).dom;
            if dom.is_element(a.0) {
                a.0
            } else {
                dom.parent(a.0).unwrap_or(n)
            }
        }
        _ => n,
    };
    let how = How {
        bubbles: true,
        cancelable: true,
        composed: true,
    };
    let e = trusted(
        vm,
        &CLIPBOARD_EVENT,
        kind,
        how,
        &[("clipboardData", transfer)],
    );
    dispatch(vm, Target::Node(n), e)
}
/// Copies or cuts what is marked.
pub fn clip(vm: &mut Vm, kind: &str) -> Res<bool> {
    let transfer = crate::transfer::empty(vm);
    if !clip_event(vm, kind, transfer.into())? {
        // The page brings something of its own.
        if let Some(t) = crate::transfer::text_in(vm, transfer, "text/plain") {
            let html = crate::transfer::text_in(vm, transfer, "text/html");
            keep(vm, t, html);
        }
        return Ok(true);
    }
    let t = marked_text(vm);
    if t.is_empty() {
        return Ok(false);
    }
    let html = marked_html(vm);
    keep(vm, t, html);
    if kind == "cut" {
        return crate::typing::edit(vm, &Edit::Cut, false);
    }
    Ok(true)
}
/// The HTML of what is marked on the page, with the elements around it that
/// decide how it looks.
fn marked_html(vm: &mut Vm) -> Option<Text> {
    if crate::field::focused(page(vm)).is_some() {
        return None;
    }
    let (a, b) = crate::selection::ordered(vm)?;
    let dom = &mut page(vm).dom;
    let mut around: Vec<NodeId> = Vec::new();
    let top = dom
        .ancestors(a.0)
        .find(|&n| dom.is_element(n) && dom.contains(n, b.0))?;
    let from = if a.0 == b.0 && dom.is_element(a.0) {
        a.0
    } else {
        top
    };
    let mut n = Some(from);
    while let Some(e) = n.filter(|&e| dom.is_element(e) && !editing::is_block(dom, e)) {
        around.push(e);
        n = dom.parent(e);
    }
    let taken = dom.take_contents(a, b, kobo_dom::range::Take::Copy).ok()?;
    let mut inside = taken.fragment;
    for e in around {
        let e = dom.clone_node(e, None, false);
        dom.append(inside, e);
        inside = e;
    }
    let options = kobo_dom::write::Options::default();
    Some(if dom.is_element(inside) {
        kobo_dom::write::outer_html(dom, inside, &options)
    } else {
        kobo_dom::write::inner_html(dom, inside, &options)
    })
}
fn keep(vm: &mut Vm, t: Text, html: Option<Text>) {
    page(vm).part::<Ui>().clipboard = (t.clone(), html);
    crate::ask::ask(vm, crate::ask::Ask::Copy(t.to_str()));
}
/// The person puts in what is on the clipboard.
pub fn paste(vm: &mut Vm, t: &Text) -> Res<bool> {
    // The HTML is known only for what was copied here.
    let own = &page(vm).part::<Ui>().clipboard;
    let html = own.1.clone().filter(|_| own.0 == *t);
    let transfer = crate::transfer::with_text(vm, t, html.as_ref());
    if !clip_event(vm, "paste", transfer.into())? {
        return Ok(false);
    }
    crate::typing::edit(vm, &Edit::Paste(t.clone(), html), false)
}
pub fn select_all(vm: &mut Vm) {
    match crate::field::focused(page(vm)) {
        Some(n) => crate::field::mark_all(vm, n),
        None => editing::select_all(vm),
    }
}

// ---- How it looks ----

/// The texts that are marked, cut off at the ends of the selection.
fn marked_texts(dom: &mut Dom, host: NodeId, start: Point, end: Point) -> Vec<NodeId> {
    let (mut start, mut end) = (start, end);
    if start == end {
        return Vec::new();
    }
    if dom.is_text(end.0) && end.1 > 0 && end.1 < dom.length(end.0) {
        let _ = dom.split_text(end.0, end.1);
    }
    if dom.is_text(start.0) && start.1 > 0 && start.1 < dom.length(start.0) {
        if let Ok(rest) = dom.split_text(start.0, start.1) {
            if end.0 == start.0 {
                end = (rest, end.1 - start.1);
            }
            start = (rest, 0);
        }
    }
    let stop = dom.first_after(end, host);
    let mut at = if dom.is_text(start.0) && start.1 < dom.length(start.0) {
        Some(start.0)
    } else {
        dom.first_after(start, host)
    };
    let mut out = Vec::new();
    while let Some(n) = at.filter(|_| at != stop) {
        let filler = dom
            .char_data(n)
            .is_none_or(|t| t.is_empty() || t.units().all(kobo_dom::is_space));
        if dom.is_text(n) && (!filler || dom.parent(n).is_some_and(|p| !is_block(dom, p))) {
            out.push(n);
        }
        at = dom.following(n, host);
    }
    if dom.is_text(end.0) && end.1 > 0 && !out.contains(&end.0) {
        out.push(end.0);
    }
    out
}
fn same_look(tag: &str, local: &str) -> bool {
    matches!(
        (tag, local),
        ("b", "b" | "strong")
            | ("i", "i" | "em")
            | ("u", "u")
            | ("strike", "strike" | "s" | "del")
            | ("sub", "sub")
            | ("sup", "sup")
    )
}
fn looks(dom: &Dom, host: NodeId, n: NodeId, tag: &str) -> Option<NodeId> {
    dom.ancestors(n)
        .take_while(|&a| a != host)
        .find(|&a| dom.local(a).is_some_and(|l| same_look(tag, l)))
}
/// For each marked text whether it already looks as a command would have it.
fn marks_of(vm: &mut Vm, name: &str) -> Vec<bool> {
    let Some((_, _, Kind::Look(tag))) = find(name) else {
        return Vec::new();
    };
    let Some((host, a, b)) = place(vm) else {
        return Vec::new();
    };
    let dom = &page(vm).dom;
    let stop = dom.first_after(b, host);
    let mut texts = vec![a.0];
    let mut at = dom.first_after(a, host);
    while let Some(n) = at.filter(|_| at != stop && a != b) {
        texts.push(n);
        at = dom.following(n, host);
    }
    texts.retain(|&n| dom.is_text(n));
    texts
        .into_iter()
        .map(|n| looks(dom, host, n, tag).is_some())
        .collect()
}
/// Takes `n` out of the element `around` it, which is split if need be.
fn lift(dom: &mut Dom, n: NodeId, around: NodeId) {
    // Split every element from there down, so that `n` is alone in it.
    loop {
        let Some(p) = dom.parent(n) else { return };
        let mut child = n;
        let mut p = p;
        while p != around {
            child = p;
            p = match dom.parent(p) {
                Some(p) => p,
                None => return,
            };
        }
        let Some(outer) = dom.parent(around) else {
            return;
        };
        // All that is before and behind goes into copies of their own.
        for before in [true, false] {
            let mut side = Vec::new();
            let step = |dom: &Dom, x| if before { dom.prev(x) } else { dom.next(x) };
            let mut at = step(dom, child);
            while let Some(x) = at {
                side.push(x);
                at = step(dom, x);
            }
            if side.is_empty() {
                continue;
            }
            if before {
                side.reverse();
            }
            let copy = dom.clone_node(around, None, false);
            let place = if before {
                Some(around)
            } else {
                dom.next(around)
            };
            dom.insert(copy, outer, place);
            for x in side {
                dom.append(x, copy);
            }
        }
        dom.insert(child, outer, Some(around));
        dom.remove(around);
        return;
    }
}
/// Puts an element around a node, in its place.
fn wrap_in(dom: &mut Dom, n: NodeId, tag: &str) -> Option<NodeId> {
    let p = dom.parent(n)?;
    let doc = dom.node(n).doc;
    let e = dom.make_element(doc, html_name(tag));
    dom.insert(e, p, Some(n));
    dom.append(n, e);
    Some(e)
}
fn style(dom: &mut Dom, n: NodeId, name: &str, value: &str) {
    let old = dom
        .attr(n, &local_name!("style"))
        .map(Text::to_str)
        .unwrap_or_default();
    let mut all: Vec<String> = old
        .split(';')
        .map(str::trim)
        .filter(|d| {
            let is = d.split(':').next().unwrap_or("").trim();
            !is.is_empty() && !is.eq_ignore_ascii_case(name)
        })
        .map(ToString::to_string)
        .collect();
    if !value.is_empty() {
        all.push(format!("{name}: {value}"));
    }
    let mut new = all.join("; ");
    if !new.is_empty() {
        new.push(';');
    }
    dom.set_attr(n, local_name!("style"), Text::from(&*new));
}

/// The blocks the selection touches, each a block of its own below `host`.
fn blocks(dom: &mut Dom, host: NodeId, start: Point, end: Point) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::new();
    let marker = dom.new_range(start, end);
    let mut at = dom.child_at(start.0, start.1).or(Some(start.0));
    let stop = dom.first_after(end, host);
    let mut first = true;
    while let Some(n) = at.filter(|_| first || at != stop) {
        first = false;
        at = dom.following(n, host);
        if n != host && dom.children(n).any(|c| is_block(dom, c)) {
            continue;
        }
        let mut b = block_of(dom, n, host);
        if b == host {
            let place = if n == host { marker.get().0 } else { (n, 0) };
            b = editing::wrap_line(dom, host, place, "div");
            at = dom.after(b, host).filter(|_| at.is_some());
        }
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// A color as it is told to the page: in numbers where it has them.
fn written_color(s: &str) -> String {
    use crate::css::color::{parse, Around, Color, BLACK};
    let around = Around {
        current: BLACK,
        dark: false,
    };
    let low = s.trim().to_ascii_lowercase();
    match parse(s) {
        Some(Color::Word("currentcolor")) => low,
        Some(c) => c.resolve(&around).map_or(low, |c| c.write()),
        None if matches!(&*low, "inherit" | "initial" | "unset" | "revert") => low,
        None => s.into(),
    }
}
/// The commands that change the shape or look of what is marked.
fn shape(vm: &mut Vm, k: &Command, value: &Text) -> Res<bool> {
    let Some((host, start, end)) = place(vm) else {
        return Ok(false);
    };
    let s = value.to_str();
    let link = local_name!("a");
    let mut data = Value::NULL;
    crate::undo::before_edit(vm, host, false);
    let dom = &mut page(vm).dom;
    let kept = dom.new_range(start, end);
    let mut caret = None;
    match (k.0, k.2) {
        (_, Kind::Look(tag)) => {
            let texts = marked_texts(dom, host, start, end);
            let on = texts.iter().all(|&t| looks(dom, host, t, tag).is_some());
            for &t in &texts {
                let other = match tag {
                    "sub" => "sup",
                    "sup" => "sub",
                    _ => "",
                };
                for tag in [other, if on { tag } else { "" }] {
                    while let Some(a) = looks(dom, host, t, tag) {
                        lift(dom, t, a);
                    }
                }
                if !on && looks(dom, host, t, tag).is_none() {
                    wrap_in(dom, t, tag);
                }
            }
        }
        (name, Kind::Style(property)) => {
            let shown = match name {
                "fontname" => s.clone(),
                "fontsize" => match s.trim().parse::<i32>().unwrap_or(3) {
                    ..=1 => "x-small",
                    2 => "small",
                    3 => "medium",
                    4 => "large",
                    5 => "x-large",
                    6 => "xx-large",
                    _ => "xxx-large",
                }
                .into(),
                _ => written_color(&s),
            };
            for t in marked_texts(dom, host, start, end) {
                let span = dom
                    .parent(t)
                    .filter(|&p| p != host && dom.is_html(p, &local_name!("span")))
                    .filter(|&p| dom.child_count(p) == 1);
                if let Some(e) = span.or_else(|| wrap_in(dom, t, "span")) {
                    style(dom, e, property, &shown);
                }
            }
            data = vm.new_str(&shown);
        }
        (_, Kind::Justify(how)) => {
            for b in blocks(dom, host, start, end) {
                style(dom, b, "text-align", how);
            }
        }
        (_, Kind::List(tag)) => {
            let all = blocks(dom, host, start, end);
            let items: Vec<NodeId> = all
                .iter()
                .map(|&b| {
                    std::iter::once(b)
                        .chain(dom.ancestors(b))
                        .take_while(|&a| a != host)
                        .find(|&a| dom.is_html(a, &local_name!("li")))
                        .unwrap_or(b)
                })
                .collect();
            let list_of = |dom: &Dom, n: NodeId| {
                dom.parent(n)
                    .filter(|&p| {
                        dom.is_html(p, &local_name!("ol")) || dom.is_html(p, &local_name!("ul"))
                    })
                    .filter(|&p| p != host)
            };
            let same = items.iter().all(|&i| {
                list_of(dom, i).is_some_and(|l| dom.local(l).is_some_and(|n| **n == *tag))
            });
            let doc = dom.node(host).doc;
            let mut made: Option<NodeId> = None;
            for i in items {
                match list_of(dom, i) {
                    // Asked for again, the list goes away.
                    Some(l) if same => {
                        lift(dom, i, l);
                        rename(dom, i, "div");
                    }
                    Some(l) => {
                        if dom.local(l).is_none_or(|n| **n != *tag) {
                            rename(dom, l, tag);
                        }
                    }
                    None => {
                        let Some(p) = dom.parent(i) else { continue };
                        let list = match made.filter(|&m| dom.prev(i) == Some(m)) {
                            Some(m) => m,
                            None => {
                                let l = dom.make_element(doc, html_name(tag));
                                dom.insert(l, p, Some(i));
                                l
                            }
                        };
                        dom.append(i, list);
                        rename(dom, i, "li");
                        made = Some(list);
                    }
                }
            }
        }
        ("createlink", _) => {
            if s.is_empty() || start == end {
                return Ok(false);
            }
            for t in marked_texts(dom, host, start, end) {
                let around = |dom: &Dom| {
                    dom.ancestors(t)
                        .take_while(|&a| a != host)
                        .find(|&a| dom.is_html(a, &link))
                };
                while let Some(a) = around(dom) {
                    lift(dom, t, a);
                }
                if let Some(a) = wrap_in(dom, t, "a") {
                    dom.set_attr(a, local_name!("href"), value.clone());
                }
            }
            data = conv::value(vm, value);
        }
        ("unlink", _) => {
            for t in marked_texts(dom, host, start, end) {
                let a = dom
                    .ancestors(t)
                    .take_while(|&a| a != host)
                    .find(|&a| dom.is_html(a, &link));
                if let Some(a) = a {
                    unwrap(dom, a);
                }
            }
        }
        ("removeformat", _) => {
            for t in marked_texts(dom, host, start, end) {
                loop {
                    let a = dom.ancestors(t).take_while(|&a| a != host).find(|&a| {
                        dom.local(a).is_some_and(|l| {
                            matches!(
                                &**l,
                                "b" | "strong"
                                    | "i"
                                    | "em"
                                    | "u"
                                    | "s"
                                    | "strike"
                                    | "del"
                                    | "sub"
                                    | "sup"
                                    | "font"
                                    | "span"
                                    | "big"
                                    | "small"
                                    | "tt"
                                    | "code"
                                    | "mark"
                            )
                        })
                    });
                    match a {
                        Some(a) => lift(dom, t, a),
                        None => break,
                    }
                }
            }
            for b in blocks(dom, host, start, end) {
                if dom.has_attr(b, &local_name!("style")) {
                    style(dom, b, "text-align", "");
                }
            }
        }
        ("indent", _) => {
            for b in blocks(dom, host, start, end) {
                wrap_in(dom, b, "blockquote");
            }
        }
        ("outdent", _) => {
            for b in blocks(dom, host, start, end) {
                let q = dom
                    .ancestors(b)
                    .take_while(|&a| a != host)
                    .find(|&a| dom.is_html(a, &local_name!("blockquote")));
                if let Some(q) = q {
                    lift(dom, b, q);
                }
            }
        }
        ("formatblock", _) => {
            let tag = s.trim_matches(['<', '>']).to_ascii_lowercase();
            const ALLOWED: &[&str] = &[
                "address",
                "article",
                "aside",
                "blockquote",
                "div",
                "dd",
                "dl",
                "dt",
                "figure",
                "footer",
                "h1",
                "h2",
                "h3",
                "h4",
                "h5",
                "h6",
                "header",
                "main",
                "nav",
                "p",
                "pre",
                "section",
            ];
            if !ALLOWED.contains(&&*tag) {
                return Ok(false);
            }
            for b in blocks(dom, host, start, end) {
                rename(dom, b, &tag);
            }
        }
        ("inserthorizontalrule" | "insertimage" | "inserthtml", _) => {
            let mut at = start;
            if start != end {
                at = erase(dom, host, start, end);
            }
            if k.0 == "inserthtml" {
                let f = kobo_dom::parse::parse_fragment(
                    dom,
                    host,
                    value,
                    kobo_dom::parse::Reading {
                        scripting: true,
                        inert: true,
                        ..Default::default()
                    },
                );
                caret = Some(put(dom, at, f));
            } else {
                let doc = dom.node(host).doc;
                let image = k.0 == "insertimage";
                let e = dom.make_element(doc, html_name(if image { "img" } else { "hr" }));
                if image {
                    dom.set_attr(e, local_name!("src"), value.clone());
                }
                caret = Some(put(dom, at, e));
            }
        }
        _ => return Ok(false),
    }
    vm.root(data);
    let (mut a, mut b) = kept.get();
    let dom = &page(vm).dom;
    // Texts that went elsewhere and back still are what was marked.
    let still = |p: Point| dom.is_text(p.0) && dom.contains(host, p.0) && p.1 <= dom.length(p.0);
    if still(start) && still(end) {
        (a, b) = (start, end);
    }
    let (a, b) = caret.map_or((a, b), |c| (c, c));
    if dom.contains(host, a.0) && dom.contains(host, b.0) {
        crate::selection::mark(vm, a, b);
    }
    crate::changes::settle(vm)?;
    editing::told(vm, host, k.1, data, Value::NULL)?;
    Ok(true)
}
/// Puts a node at a place, between the two halves of a text if need be.
pub fn put(dom: &mut Dom, at: Point, n: NodeId) -> Point {
    let at = editing::open_up(dom, at);
    let before = dom.child_count(at.0);
    let next = dom.child_at(at.0, at.1);
    dom.insert(n, at.0, next);
    (at.0, at.1 + dom.child_count(at.0) - before)
}
/// Takes an element away and leaves what was in it.
fn unwrap(dom: &mut Dom, e: NodeId) {
    let Some(p) = dom.parent(e) else { return };
    let children: Vec<NodeId> = dom.children(e).collect();
    for c in children {
        dom.insert(c, p, Some(e));
    }
    dom.remove(e);
    // `ab` and `c` are one text again, as they were before the link.
    dom.normalize(p);
}
/// Gives an element another name, which takes a new element.
fn rename(dom: &mut Dom, e: NodeId, tag: &str) {
    if dom.is_html(e, &LocalName::from(tag)) {
        return;
    }
    let Some(p) = dom.parent(e) else { return };
    let doc = dom.node(e).doc;
    let new = dom.make_element(doc, html_name(tag));
    let bare = dom.is_html(e, &local_name!("div")) && tag == "li";
    let attrs: Vec<_> = dom
        .element(e)
        .map(|x| x.attrs.iter().map(|a| (a.name.clone(), a.value.clone())))
        .into_iter()
        .flatten()
        .filter(|_| !bare)
        .collect();
    for (name, value) in attrs {
        dom.set_attr_named(new, name, value);
    }
    dom.insert(new, p, Some(e));
    let children: Vec<NodeId> = dom.children(e).collect();
    for c in children {
        dom.append(c, new);
    }
    dom.remove(e);
}
