//! Sending a form: which of its controls have a say, how they are written, and
//! where they go.

use crate::ask::Navigation;
use crate::choice;
use crate::conv;
use crate::error::dom_error;
use crate::event::{dispatch, fire, trusted, How, Target, FORM_DATA_EVENT, QUIET};
use crate::fetch::form_data::{self, lines, Entries, Entry};
use crate::forms::{self, input_type, is_disabled, is_input, Type};
use crate::global::this_is;
use crate::html::FORM;
use crate::idl::op;
use crate::internals::FormValue;
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use crate::validity;
use encoding_rs::Encoding;
use kobo_dom::{local_name, Dom, LocalName, Near, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::HashSet;

const CANCELED: How = How {
    bubbles: true,
    cancelable: true,
    composed: false,
};

/// Forms that are in the middle of something that must not begin again inside
/// itself, and where an image button was tapped.
#[derive(Default)]
struct Busy {
    submitting: HashSet<NodeId>,
    listing: HashSet<NodeId>,
    resetting: HashSet<NodeId>,
    tapped: Option<(NodeId, i32, i32)>,
}
impl Part for Busy {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.tapped = self.tapped.filter(|t| !gone(t.0));
    }
}

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &FORM);
    crate::idl::members(
        vm,
        proto,
        &[],
        &[
            op("submit", 0, |vm, c| {
                let n = this_is(vm, c, &FORM)?;
                submit(vm, n, None, false)?;
                Ok(Value::UNDEFINED)
            }),
            op("requestSubmit", 0, request),
            op("reset", 0, |vm, c| {
                let n = this_is(vm, c, &FORM)?;
                reset(vm, n, false)?;
                Ok(Value::UNDEFINED)
            }),
            op("checkValidity", 0, |vm, c| {
                let n = this_is(vm, c, &FORM)?;
                Ok(Value::bool(validity::check_form(vm, n, false)?))
            }),
            op("reportValidity", 0, |vm, c| {
                let n = this_is(vm, c, &FORM)?;
                Ok(Value::bool(validity::check_form(vm, n, true)?))
            }),
        ],
    );
}
fn request(vm: &mut Vm, c: &Call) -> Res<Value> {
    let form = this_is(vm, c, &FORM)?;
    let v = c.arg(vm, 0);
    let mut button = None;
    if !v.is_nullish() {
        let n = conv::element(vm, v)?;
        let p = page(vm);
        if !forms::is_submit_button(p, n) {
            return Err(vm.type_error("The element is not a submit button."));
        }
        if forms::owner(p, n) != Some(form) {
            return Err(dom_error(
                vm,
                "NotFoundError",
                "The button does not belong to this form.",
            ));
        }
        button = Some(n);
    }
    submit(vm, form, button, true)?;
    Ok(Value::UNDEFINED)
}

/// `action` and `formAction`: the page itself when there is none.
pub fn form_action(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let name = if page(vm).dom.is_html(n, &local_name!("form")) {
        local_name!("action")
    } else {
        local_name!("formaction")
    };
    let p = page(vm);
    let t = p.dom.attr(n, &name).filter(|t| !t.is_empty()).cloned();
    let s = match t {
        None => {
            let doc = p.dom.node(n).doc;
            p.dom.document(doc).map_or(String::new(), |d| d.url.clone())
        }
        Some(t) => match crate::html::address(vm, n, &t) {
            Some(s) => s,
            None => return Ok(conv::value(vm, &t.well_formed())),
        },
    };
    Ok(vm.new_str(&s))
}

/// Whether a form can lead anywhere.
fn is_live(p: &Page, form: NodeId) -> bool {
    let node = p.dom.node(form);
    node.connected && crate::legacy::is_seen(p, node.doc)
}

/// Sends a form. `asked` is false for `form.submit()`, which nobody is told
/// about and which checks nothing.
pub fn submit(vm: &mut Vm, form: NodeId, button: Option<NodeId>, asked: bool) -> Res<()> {
    let p = page(vm);
    if !is_live(p, form) || p.part::<Busy>().listing.contains(&form) {
        return Ok(());
    }
    if !crate::frame::may_submit(p, form) {
        return Ok(());
    }
    if asked {
        if !p.part::<Busy>().submitting.insert(form) {
            return Ok(());
        }
        let go = announce(vm, form, button);
        page(vm).part::<Busy>().submitting.remove(&form);
        if !go? || !is_live(page(vm), form) {
            return Ok(());
        }
    }
    let encoding = encoding_of(page(vm), form);
    let Some(list) = entries(vm, form, button, encoding)? else {
        return Ok(());
    };
    // Whoever hears of the entries may have put the form into another page.
    if !is_live(page(vm), form) || !crate::frame::may_submit(page(vm), form) {
        return Ok(());
    }
    send(vm, form, button, encoding, list, asked)
}
/// Checks the form and sends `submit`. False when either stops it.
fn announce(vm: &mut Vm, form: NodeId, button: Option<NodeId>) -> Res<bool> {
    let dom = &page(vm).dom;
    let free = dom.has_attr(form, &local_name!("novalidate"))
        || button.is_some_and(|b| dom.has_attr(b, &local_name!("formnovalidate")));
    if !free && !validity::check_form(vm, form, true)? {
        return Ok(false);
    }
    let submitter = wrap_or_null(vm, button);
    // A button that names the form from another tree hears of it too.
    let how = How {
        composed: button.is_some(),
        ..CANCELED
    };
    let e = trusted(
        vm,
        &crate::event::SUBMIT_EVENT,
        "submit",
        how,
        &[("submitter", submitter)],
    );
    dispatch(vm, Target::Node(form), e)
}
/// Return in a text field sends the form as its first button would.
pub fn submit_by_return(vm: &mut Vm, field: NodeId) -> Res<()> {
    let p = page(vm);
    let Some(form) = forms::owner(p, field) else {
        return Ok(());
    };
    let all = forms::controls_of(p, form);
    if let Some(b) = all.iter().copied().find(|&n| forms::is_submit_button(p, n)) {
        if !is_disabled(&p.dom, b) {
            crate::ui::synthetic_click(vm, b, true)?;
        }
        return Ok(());
    }
    let fields = all.iter().filter(|&&n| {
        // Only the textarea whose soft keyboard explicitly sent the form
        // participates here. Other textareas retain their normal behavior.
        (n == field && p.dom.is_html(n, &local_name!("textarea")))
            || is_input(&p.dom, n) && {
                let ty = input_type(&p.dom, n);
                ty.is_text() || ty == Type::Number
            }
    });
    // With more than one the reader is hardly done, and without any it is not
    // plain that Return should send anything.
    if fields.copied().ne([field]) {
        return Ok(());
    }
    submit(vm, form, None, true)
}

///
/// Custom elements hear of it once all others are reset. When a click did it
/// that is only after the listeners of that click.
pub fn reset(vm: &mut Vm, form: NodeId, by_click: bool) -> Res<()> {
    if !page(vm).part::<Busy>().resetting.insert(form) {
        return Ok(());
    }
    let go = fire(vm, Target::Node(form), "reset", CANCELED);
    page(vm).part::<Busy>().resetting.remove(&form);
    if go? {
        for n in forms::controls_of(page(vm), form) {
            if by_click && forms::is_form_associated(&page(vm).dom, n) {
                let o = wrap(vm, n);
                crate::streams::microtask(vm, reset_later, Value::UNDEFINED, o);
            } else {
                forms::reset(vm, n)?;
            }
        }
    }
    crate::changes::settle(vm)
}
fn reset_later(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.arg(vm, 0);
    if let Some(n) = conv::as_node(vm, o) {
        forms::reset(vm, n)?;
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}

/// Remembers where on an image button a tap was.
pub fn tapped(p: &mut Page, n: NodeId, x: i32, y: i32) {
    p.part::<Busy>().tapped = Some((n, x, y));
}

// ---- What is sent ----

/// The first encoding of `accept-charset` that there is, or that of the page.
fn encoding_of(p: &Page, form: NodeId) -> &'static Encoding {
    let dom = &p.dom;
    let own = dom
        .attr(form, &local_name!("accept-charset"))
        .and_then(|t| {
            t.words()
                .iter()
                .find_map(|w| Encoding::for_label(w.to_str().as_bytes()))
        });
    own.or_else(|| {
        let d = dom.document(dom.node(form).doc)?;
        Encoding::for_label(d.charset.as_bytes())
    })
    .unwrap_or(encoding_rs::UTF_8)
    .output_encoding()
}

/// The names and values of a form, `None` while they are being put together
/// already. The page may change them before they are used.
pub fn entries(
    vm: &mut Vm,
    form: NodeId,
    button: Option<NodeId>,
    encoding: &'static Encoding,
) -> Res<Option<Entries>> {
    if !page(vm).part::<Busy>().listing.insert(form) {
        return Ok(None);
    }
    let list = collect(vm, form, button, encoding);
    let data = form_data::new(vm, list);
    vm.root(data);
    let how = How {
        bubbles: true,
        ..QUIET
    };
    let e = trusted(vm, &FORM_DATA_EVENT, "formdata", how, &[("formData", data)]);
    let r = dispatch(vm, Target::Node(form), e);
    page(vm).part::<Busy>().listing.remove(&form);
    r?;
    Ok(form_data::entries(vm, data))
}
/// `new FormData(form, button)`
pub fn entries_for_script(vm: &mut Vm, form: Value, button: Value) -> Res<Entries> {
    let Some(f) =
        conv::as_node(vm, form).filter(|&n| page(vm).dom.is_html(n, &local_name!("form")))
    else {
        return Err(vm.type_error("The argument is not a form."));
    };
    let mut b = None;
    if !button.is_nullish() {
        let n = conv::as_node(vm, button).filter(|&n| page(vm).dom.is_element(n));
        let Some(n) = n else {
            return Err(vm.type_error("The button is not an element."));
        };
        let p = page(vm);
        if !forms::is_submit_button(p, n) {
            return Err(vm.type_error("The element is no button that sends a form."));
        }
        if forms::owner(p, n) != Some(f) {
            return Err(dom_error(
                vm,
                "NotFoundError",
                "The button belongs to another form.",
            ));
        }
        b = Some(n);
    }
    match entries(vm, f, b, encoding_rs::UTF_8)? {
        Some(list) => Ok(list),
        None => Err(dom_error(
            vm,
            "InvalidStateError",
            "The entries of this form are being put together.",
        )),
    }
}
fn collect(
    vm: &mut Vm,
    form: NodeId,
    button: Option<NodeId>,
    encoding: &'static Encoding,
) -> Entries {
    let mut out = Vec::new();
    let all = forms::controls_of(page(vm), form);
    for n in all {
        let p = page(vm);
        let dom = &p.dom;
        if dom.nearest(Near::DataList, n).is_some() || is_disabled(dom, n) {
            continue;
        }
        let ty = is_input(dom, n).then(|| input_type(dom, n));
        let is_button = matches!(
            ty,
            Some(Type::Submit | Type::Image | Type::Reset | Type::Button)
        ) || dom.is_html(n, &local_name!("button"));
        if is_button && button != Some(n) {
            continue;
        }
        if matches!(ty, Some(Type::Checkbox | Type::Radio)) && !forms::is_checked(p, n) {
            continue;
        }
        let name = dom
            .attr(n, &local_name!("name"))
            .cloned()
            .unwrap_or_default();
        if ty == Some(Type::Image) {
            let (x, y) = match p.part::<Busy>().tapped.take() {
                Some((at, x, y)) if at == n => (x, y),
                _ => (0, 0),
            };
            let name = name.well_formed().to_str();
            let dot = if name.is_empty() { "" } else { "." };
            out.push((format!("{name}{dot}x"), Entry::Text(x.to_string())));
            out.push((format!("{name}{dot}y"), Entry::Text(y.to_string())));
            continue;
        }
        if forms::is_form_associated(dom, n) {
            let own = crate::internals::form_value(vm, n).0;
            let FormValue::Of(v) = own else { continue };
            if let Some(all) = form_data::entries(vm, v) {
                out.extend(all);
            } else if !name.is_empty() {
                let key = name.well_formed().to_str();
                let e = if v.is_string() {
                    Entry::Text(vm.to_text(v).unwrap_or_default())
                } else {
                    Entry::File(v)
                };
                out.push((key, e));
            }
            continue;
        }
        if name.is_empty() {
            continue;
        }
        let key = name.well_formed().to_str();
        let mut add = |t: &Text| out.push((key.clone(), Entry::Text(t.well_formed().to_str())));
        match dom.local(n).map(|l| &**l) {
            Some("select") => {
                for o in choice::chosen(p, n) {
                    if !choice::is_disabled(&p.dom, o) {
                        add(&choice::value_of(&p.dom, o));
                    }
                }
            }
            Some("input") if ty == Some(Type::File) => {
                let files = forms::files_of(vm, n)
                    .and_then(|v| crate::blob::files_in(vm, v))
                    .unwrap_or_default();
                if files.is_empty() {
                    let kind = "application/octet-stream";
                    let none = crate::fetch::files::file(vm, Vec::new(), kind, "");
                    out.push((key, Entry::File(vm.root(none))));
                } else {
                    let files = files.into_iter();
                    out.extend(files.map(|f| (key.clone(), Entry::File(f))));
                }
                continue;
            }
            Some("input") if ty == Some(Type::Hidden) && name.eq_ignore_case("_charset_") => {
                add(&encoding.name().into());
            }
            Some("textarea") => add(&wrapped(p, n)),
            Some("input") => add(&forms::value_of(p, n)),
            Some("button") => {
                let v = dom.attr(n, &local_name!("value")).cloned();
                add(&v.unwrap_or_default());
            }
            _ => {}
        }
        let p = page(vm);
        let says_way = forms::shows_own_text(&p.dom, n);
        let way_name = p.dom.attr(n, &local_name!("dirname"));
        if let Some(d) = way_name.filter(|d| says_way && !d.is_empty()) {
            let way = crate::global::direction(p, n).word();
            out.push((d.well_formed().to_str(), Entry::Text(way.into())));
        }
    }
    out
}

/// The text of a `textarea`, with the lines cut where `wrap=hard` has them cut:
/// after the last space that fits, or else in the middle of a word.
fn wrapped(p: &Page, n: NodeId) -> Text {
    let t = forms::value_of(p, n);
    let hard = p.dom.attr(n, &local_name!("wrap"));
    if !hard.is_some_and(|w| w.eq_ignore_case("hard")) {
        return t;
    }
    let cols = p.dom.attr(n, &local_name!("cols"));
    let cols = crate::reflect::unsigned(cols, 1.0, 20) as usize;
    let mut out = String::new();
    for (i, line) in t.to_str().split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut left: Vec<char> = line.chars().collect();
        while left.len() > cols {
            let space = left[..cols].iter().rposition(|&c| c == ' ');
            let rest = left.split_off(space.map_or(cols, |s| s + 1));
            out.extend(left);
            out.push('\n');
            left = rest;
        }
        out.extend(left);
    }
    Text::from(out)
}

/// What the button says, or else the form.
fn setting(dom: &Dom, form: NodeId, button: Option<NodeId>, on_button: &str, name: &str) -> String {
    let own = button.and_then(|b| dom.attr(b, &LocalName::from(on_button)));
    own.or_else(|| dom.attr(form, &LocalName::from(name)))
        .map(Text::to_str)
        .unwrap_or_default()
}
fn send(
    vm: &mut Vm,
    form: NodeId,
    button: Option<NodeId>,
    encoding: &'static Encoding,
    list: Entries,
    asked: bool,
) -> Res<()> {
    let dom = &page(vm).dom;
    let method = setting(dom, form, button, "formmethod", "method").to_ascii_lowercase();
    if method == "dialog" {
        let dialog = dom
            .ancestors(form)
            .find(|&a| dom.is_html(a, &local_name!("dialog")));
        let Some(d) = dialog.filter(|&d| dom.has_attr(d, &local_name!("open"))) else {
            return Ok(());
        };
        let image = button.filter(|&b| is_input(dom, b) && input_type(dom, b) == Type::Image);
        let mut result = button.and_then(|b| dom.attr(b, &local_name!("value")).cloned());
        if image.is_some() {
            let at = page(vm).part::<Busy>().tapped.take();
            result = at.map(|t| Text::from(format!("{},{}", t.1, t.2)));
        }
        return crate::dialog::close(vm, d, result, button);
    }
    let own = setting(dom, form, button, "formtarget", "target");
    let target = target_of(dom, form, own);
    let rel = dom.attr(form, &local_name!("rel")).map(Text::words);
    let enctype = setting(dom, form, button, "formenctype", "enctype").to_ascii_lowercase();
    let action = setting(dom, form, button, "formaction", "action");
    let doc = dom.node(form).doc;
    let action = action
        .trim_matches(['\t', '\n', '\x0C', '\r', ' '])
        .to_string();
    let url = if action.is_empty() {
        // The page's own address, whatever `base` says.
        dom.document(doc).map(|d| d.url.clone())
    } else {
        crate::html::address(vm, form, &Text::from(action))
    };
    let Some(mut url) = url.and_then(|u| crate::url::Url::parse(&u, None)) else {
        return Ok(());
    };
    let mut go = Navigation::get("");
    go.target = target;
    let rel = rel.unwrap_or_default();
    let says = |word: &str| rel.iter().any(|w| w.eq_ignore_case(word));
    go.referrer = !says("noreferrer");
    go.alone = says("noopener")
        || !go.referrer
        || go.target.eq_ignore_ascii_case("_blank") && !says("opener");
    let web = matches!(&*url.scheme, "http" | "https");
    if method == "post" && web {
        go.method = "POST".into();
        let (kind, body) = write(vm, &enctype, encoding, &list);
        go.content_type = Some(kind);
        go.body = body.into();
    } else if web || method != "post" && matches!(&*url.scheme, "file" | "data" | "about") {
        let query = crate::url::write_form(&as_text(vm, &list), encoding);
        url.query = Some(query);
    }
    go.url = url.href();
    let form_doc = page(vm).dom.node(form).doc;
    if !crate::csp::may_use(vm, form_doc, crate::csp::What::Form, &go.url) {
        return Ok(());
    }
    // Scripts that send a form on while the page loads mean another page.
    let itself = go.target.is_empty() || go.target.eq_ignore_ascii_case("_self");
    go.replace = itself && !page(vm).settled;
    let sent = Some(&list).filter(|_| go.method == "POST");
    let by_person = crate::navigation::was_pressed(vm);
    crate::navigation::note(vm, form, by_person, button, sent);
    crate::frame::follow(vm, form, go, asked)
}

/// The entries for the ways of writing that know no files, which then stand
/// for themselves by their names.
fn as_text(vm: &mut Vm, list: &Entries) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, e)| {
            let v = match e {
                Entry::Text(v) => lines(v),
                Entry::File(f) => lines(&crate::fetch::files::name(vm, *f).unwrap_or_default()),
            };
            (lines(k), v)
        })
        .collect()
}
/// The body of a request and its type.
fn write(
    vm: &mut Vm,
    enctype: &str,
    encoding: &'static Encoding,
    list: &Entries,
) -> (String, Vec<u8>) {
    if enctype == "multipart/form-data" {
        let (body, line) = form_data::write(vm, list, encoding);
        return (format!("multipart/form-data; boundary={line}"), body);
    }
    let pairs = as_text(vm, list);
    if enctype == "text/plain" {
        let mut s = String::new();
        for (k, v) in pairs {
            s.push_str(&format!("{k}={v}\r\n"));
        }
        let s = crate::url::without_shifts(&s, encoding);
        return ("text/plain".into(), encoding.encode(&s).0.into_owned());
    }
    let body = crate::url::write_form(&pairs, encoding).into_bytes();
    ("application/x-www-form-urlencoded".into(), body)
}
/// Where a link or form of a page goes: where it says itself, or where all of
/// the page do that do not say.
pub fn target_of(dom: &Dom, n: NodeId, own: String) -> String {
    let of_page = || {
        dom.descendants(dom.node(n).doc)
            .filter(|&n| dom.is_html(n, &local_name!("base")))
            .find_map(|n| dom.attr(n, &local_name!("target")))
            .map(Text::to_str)
            .unwrap_or_default()
    };
    let target = if own.is_empty() { of_page() } else { own };
    // A name like this is a piece of the page that an attribute somebody left
    // open has swallowed, and would tell another site of it.
    if target.contains('<') && target.contains(['\t', '\n', '\r']) {
        return "_blank".into();
    }
    target
}
