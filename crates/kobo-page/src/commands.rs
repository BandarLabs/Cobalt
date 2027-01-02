//! `document.execCommand` and its like, and the clipboard keys. A page may put
//! something on the clipboard this way, but never read what a person has there
//! unless that person pastes it.
//!
//! The keys of a keyboard go the same way: what Enter or a letter does to an
//! editable element is what the command of that name does.

mod blocks;
mod lines;
mod look;
#[cfg(test)]
mod tests;
mod work;
mod write;

use crate::conv::{self, text};
use crate::editing::{self, place, Edit, Unit};
use crate::error::dom_error;
use crate::event::{dispatch, trusted, How, Target, CLIPBOARD_EVENT};
use crate::idl::{op, Method};
use crate::page::page;
use crate::ui::Ui;
use blocks::Lists;
use kobo_dom::range::Point;
use kobo_dom::{NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
pub use look::Look;
use work::Work;
pub use write::Erase;

pub static METHODS: &[Method] = &[
    op("execCommand", 1, exec),
    op("queryCommandEnabled", 1, |vm, c| {
        let k = asked(vm, c)?;
        Ok(Value::bool(k.is_some_and(|k| enabled(vm, k))))
    }),
    op("queryCommandIndeterm", 1, |vm, c| {
        let k = asked(vm, c)?;
        Ok(Value::bool(k.is_some_and(|k| is_mixed(vm, k))))
    }),
    op("queryCommandState", 1, |vm, c| {
        let k = asked(vm, c)?;
        Ok(Value::bool(k.is_some_and(|k| is_on(vm, k))))
    }),
    op("queryCommandSupported", 1, |vm, c| {
        Ok(Value::bool(asked(vm, c)?.is_some()))
    }),
    op("queryCommandValue", 1, |vm, c| {
        let k = asked(vm, c)?;
        let v = k.map_or(String::new(), |k| value_of(vm, k));
        Ok(vm.new_str(&v))
    }),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Writes or takes away, in fields as well.
    Insert,
    /// Text that looks different, switched on and off.
    Toggle(Look),
    /// The same with a value that the page gives.
    Set(Look),
    List(&'static str),
    Justify(&'static str),
    Clip,
    /// Marks something, or changes how other commands work.
    Always,
    /// Whether it does again what was taken back.
    History(bool),
    /// Puts something in that is not only text.
    Put,
    Other,
}
/// The command, what `inputType` calls it, and what it does.
type Command = (&'static str, &'static str, Kind);
static COMMANDS: &[Command] = &[
    ("backcolor", "formatBackColor", Kind::Set(Look::Back)),
    ("bold", "formatBold", Kind::Toggle(Look::Bold)),
    ("copy", "", Kind::Clip),
    ("createlink", "insertLink", Kind::Set(Look::Link)),
    ("cut", "deleteByCut", Kind::Clip),
    ("defaultparagraphseparator", "", Kind::Always),
    ("delete", "", Kind::Insert),
    ("fontname", "formatFontName", Kind::Set(Look::Font)),
    ("fontsize", "", Kind::Set(Look::Size)),
    ("forecolor", "formatFontColor", Kind::Set(Look::Color)),
    ("formatblock", "", Kind::Other),
    ("forwarddelete", "", Kind::Insert),
    ("hilitecolor", "formatBackColor", Kind::Set(Look::Back)),
    ("indent", "formatIndent", Kind::Other),
    ("inserthorizontalrule", "insertHorizontalRule", Kind::Put),
    ("inserthtml", "", Kind::Insert),
    ("insertimage", "", Kind::Put),
    ("insertlinebreak", "", Kind::Insert),
    ("insertorderedlist", "insertOrderedList", Kind::List("ol")),
    ("insertparagraph", "", Kind::Insert),
    ("inserttext", "", Kind::Insert),
    (
        "insertunorderedlist",
        "insertUnorderedList",
        Kind::List("ul"),
    ),
    ("italic", "formatItalic", Kind::Toggle(Look::Italic)),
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
    ("selectall", "", Kind::Always),
    (
        "strikethrough",
        "formatStrikeThrough",
        Kind::Toggle(Look::Strike),
    ),
    ("stylewithcss", "", Kind::Always),
    ("subscript", "formatSubscript", Kind::Toggle(Look::Sub)),
    ("superscript", "formatSuperscript", Kind::Toggle(Look::Sup)),
    (
        "underline",
        "formatUnderline",
        Kind::Toggle(Look::Underline),
    ),
    ("undo", "historyUndo", Kind::History(false)),
    ("unlink", "", Kind::Other),
    ("unselect", "", Kind::Always),
    ("usecss", "", Kind::Always),
];
fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.0 == name)
}
/// The command that a page names, if there is one of that name.
fn asked(vm: &mut Vm, c: &Call) -> Res<Option<&'static Command>> {
    crate::idl::need(vm, c, 1)?;
    let doc = conv::this_document(vm, c)?;
    let v = c.arg(vm, 0);
    let name = text(vm, v)?.to_ascii_lower().to_str();
    if !page(vm).dom.is_html_doc(doc) {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "Only an HTML document has commands.",
        ));
    }
    Ok(find(&name))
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
    if enabled(vm, k) && editing::ask(vm, host, k.1, Value::NULL, Value::NULL, &[(a, b)])? {
        shape(vm, k, &Text::new())?;
    }
    Ok(())
}
fn enabled(vm: &mut Vm, k: &Command) -> bool {
    match (k.0, k.2) {
        // Only while a person has just done something.
        ("copy" | "cut", _) => crate::ui::activation(page(vm)).0 && !marked_text(vm).is_empty(),
        ("paste", _) => false,
        (_, Kind::Always) => true,
        (_, Kind::History(redo)) => target(vm).is_some_and(|n| crate::undo::can(page(vm), n, redo)),
        (_, Kind::Insert) => target(vm).is_some(),
        // Nothing but text goes into some.
        _ => work(vm, |w| {
            let host = w.host;
            !w.is_plain_host(host)
        })
        .unwrap_or(false),
    }
}
/// Works on what is marked, when that is in something to write in.
fn work<R>(vm: &mut Vm, f: impl FnOnce(&mut Work) -> R) -> Option<R> {
    let (host, a, b) = place(vm)?;
    let range = page(vm).dom.new_range(a, b);
    Some(f(&mut Work { vm, host, range }))
}
fn is_mixed(vm: &mut Vm, k: &Command) -> bool {
    work(vm, |w| match k.2 {
        // A link is on or not, and nobody asks whether links are the same.
        Kind::Set(Look::Link) => false,
        Kind::Toggle(l) | Kind::Set(l) => w.is_look_mixed(l),
        Kind::List(tag) => {
            let l = w.lists();
            l == Lists::Both || l == Lists::Some(tag)
        }
        Kind::Justify(how) => {
            let (some, all) = w.is_aligned(how);
            some && !all
        }
        Kind::Other if k.0 == "formatblock" => w.is_kind_mixed(),
        _ => false,
    })
    .unwrap_or(false)
}
fn is_on(vm: &mut Vm, k: &Command) -> bool {
    if k.0 == "stylewithcss" {
        return page(vm).part::<work::Writing>().by_css;
    }
    work(vm, |w| match k.2 {
        Kind::Toggle(l) => w.is_look_on(l),
        Kind::List(tag) => w.lists() == Lists::All(tag),
        Kind::Justify(how) => w.is_aligned(how).1,
        _ => false,
    })
    .unwrap_or(false)
}
fn value_of(vm: &mut Vm, k: &Command) -> String {
    if k.0 == "defaultparagraphseparator" {
        let in_p = page(vm).part::<work::Writing>().in_p;
        return if in_p { "p" } else { "div" }.into();
    }
    work(vm, |w| match k.2 {
        Kind::Set(Look::Link) => String::new(),
        Kind::Set(l) => w.look_value(l),
        Kind::Justify(_) => w.first_alignment().into(),
        Kind::Other if k.0 == "formatblock" => w.first_kind(),
        _ => String::new(),
    })
    .unwrap_or_default()
}
fn exec(vm: &mut Vm, c: &Call) -> Res<Value> {
    let k = asked(vm, c)?;
    let v = c.arg(vm, 2);
    let value = if v.is_undefined() {
        Text::new()
    } else if k.is_some_and(|k| k.0 == "inserthtml") {
        let html = crate::trusted::Markup::read(vm, v)?;
        crate::trusted::comply_text(vm, c.this, html, "Document execCommand")?
    } else {
        text(vm, v)?
    };
    let Some(k) = k.filter(|k| enabled(vm, k)) else {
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
        "stylewithcss" | "usecss" => {
            let off = value.eq_ignore_case("false");
            page(vm).part::<work::Writing>().by_css = off == (k.0 == "usecss");
            return Ok(true);
        }
        "defaultparagraphseparator" => {
            let v = value.to_ascii_lower().to_str();
            let known = matches!(&*v, "p" | "div");
            if known {
                page(vm).part::<work::Writing>().in_p = v == "p";
            }
            return Ok(known);
        }
        "inserthtml" if crate::field::focused(page(vm)).is_some() => {
            match words_of(page(vm), value) {
                Some(words) => Edit::Text(words),
                None => return Ok(false),
            }
        }
        _ => return shape(vm, k, value),
    };
    crate::typing::edit(vm, &e, true)
}
/// What a field takes of a piece of HTML, which is only what is written in it.
fn words_of(p: &mut crate::page::Page, html: &Text) -> Option<Text> {
    let n = crate::field::focused(p)?;
    let around = p.dom.parent(n).filter(|&u| p.dom.is_element(u))?;
    let how = kobo_dom::parse::Reading {
        scripting: true,
        inert: true,
        ..Default::default()
    };
    let f = kobo_dom::parse::parse_fragment(&mut p.dom, around, html, how);
    Some(p.dom.text_of(f))
}
/// The commands that change the shape or look of what is marked.
fn shape(vm: &mut Vm, k: &Command, value: &Text) -> Res<bool> {
    let Some((host, a, b)) = place(vm) else {
        return Ok(false);
    };
    let s = value.to_str();
    crate::undo::before_edit(vm, host, false);
    let done = in_place(vm, host, (a, b), |w| {
        // Some of these take what was marked apart, and what the next letter
        // will look like is not to be forgotten over that.
        let wants = match k.2 {
            Kind::Toggle(_) | Kind::Set(_) => Vec::new(),
            _ => w.all_wanted(),
        };
        let done = match (k.0, k.2) {
            (_, Kind::Toggle(l)) => {
                w.toggle(l);
                true
            }
            ("createlink", _) => w.link(&s),
            (_, Kind::Set(l)) => w.set_value(l, &s),
            (_, Kind::List(tag)) => {
                w.toggle_list(tag);
                true
            }
            (_, Kind::Justify(how)) => {
                w.align(how);
                true
            }
            ("unlink", _) => {
                w.unlink();
                true
            }
            ("removeformat", _) => {
                w.plain();
                true
            }
            ("indent", _) => {
                w.indent();
                true
            }
            ("outdent", _) => {
                w.outdent();
                true
            }
            ("formatblock", _) => w.make_kind(&s),
            ("inserthorizontalrule", _) => {
                w.rule();
                true
            }
            ("inserthtml", _) => {
                let host = w.host;
                if w.is_plain_host(host) {
                    w.plain_html(value);
                } else {
                    w.html(value);
                }
                true
            }
            ("insertimage", _) => w.picture(value),
            _ => false,
        };
        if !wants.is_empty() && w.is_caret() {
            w.give(&wants);
        }
        done
    });
    if !done {
        return Ok(false);
    }
    let data = match k.2 {
        Kind::Set(Look::Color | Look::Back) => {
            let shown = look::color_of(&s).map_or(s, |c| look::shown_color(&c));
            vm.new_str(&shown)
        }
        Kind::Set(_) => conv::value(vm, value),
        _ => Value::NULL,
    };
    vm.root(data);
    crate::changes::settle(vm)?;
    editing::told(vm, host, k.1, data, Value::NULL)?;
    Ok(true)
}
/// Works on a range and marks what has become of it.
pub fn in_place<R>(
    vm: &mut Vm,
    host: NodeId,
    (a, b): (Point, Point),
    f: impl FnOnce(&mut Work) -> R,
) -> R {
    let range = page(vm).dom.new_range(a, b);
    let mut w = Work { vm, host, range };
    let done = f(&mut w);
    let (a, b) = w.range.get();
    let wants = w.all_wanted();
    let dom = &page(vm).dom;
    if dom.contains(host, a.0) && dom.contains(host, b.0) {
        crate::selection::mark(vm, a, b);
        let w = page(vm).part::<work::Writing>();
        w.at = Some((a, b));
        w.wanted = wants;
    }
    done
}
/// Makes an edit in an editable element: `range` is what is marked, or what a
/// key takes away.
pub fn write(vm: &mut Vm, host: NodeId, range: (Point, Point), e: &Edit) {
    in_place(vm, host, range, |w| {
        let wants = match e {
            Edit::Delete { .. } | Edit::Paragraph | Edit::Line => w.all_wanted(),
            _ => Vec::new(),
        };
        match e {
            Edit::Text(t) => w.text(t, false),
            Edit::Paste(t, None) | Edit::Fallen(t) => w.text(t, true),
            Edit::Paste(_, Some(html)) => w.html(html),
            Edit::Paragraph => w.paragraph(),
            Edit::Line => w.line_break(),
            Edit::Delete { back: true, .. } => w.delete(),
            Edit::Delete { .. } => w.delete_forward(),
            Edit::Cut | Edit::Taken => w.erase(Erase::default()),
        }
        if !wants.is_empty() && w.is_caret() {
            w.give(&wants);
        }
    });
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
        let t = crate::transfer::text_in(vm, transfer, "text/plain");
        let html = crate::transfer::text_in(vm, transfer, "text/html");
        if t.is_some() || html.is_some() {
            crate::clipboard::put(vm, t, html, Vec::new());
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
pub(crate) fn marked_html(vm: &mut Vm) -> Option<Text> {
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
    crate::clipboard::put(vm, Some(t), html, Vec::new());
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
