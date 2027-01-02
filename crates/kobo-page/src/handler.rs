//! `onclick` and its like, as properties and as attributes in the HTML.

use crate::conv;
use crate::csp::What;
use crate::event::{data, Target};
use crate::idl::{rw, Attr};
use crate::page::{page, Listener};
use kobo_dom::{local_name, ns, LocalName, NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::cell::Cell;
use std::rc::Rc;

/// The handlers every element, document and window has.
pub static GLOBAL: &[&str] = &[
    "onabort",
    "onauxclick",
    "onbeforeinput",
    "onbeforematch",
    "onbeforetoggle",
    "onblur",
    "oncancel",
    "oncanplay",
    "oncanplaythrough",
    "onchange",
    "onclick",
    "onclose",
    "oncommand",
    "oncontentvisibilityautostatechange",
    "oncontextlost",
    "oncontextmenu",
    "oncontextrestored",
    "oncopy",
    "oncuechange",
    "oncut",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "ondurationchange",
    "onemptied",
    "onended",
    "onerror",
    "onfocus",
    "onformdata",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadstart",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onpaste",
    "onpause",
    "onplay",
    "onplaying",
    "onprogress",
    "onratechange",
    "onreset",
    "onresize",
    "onscroll",
    "onscrollend",
    "onsecuritypolicyviolation",
    "onseeked",
    "onseeking",
    "onselect",
    "onselectionchange",
    "onselectstart",
    "onslotchange",
    "onstalled",
    "onsubmit",
    "onsuspend",
    "ontimeupdate",
    "ontoggle",
    "onvolumechange",
    "onwaiting",
    "onwheel",
    "onanimationstart",
    "onanimationiteration",
    "onanimationend",
    "onanimationcancel",
    "ontransitionrun",
    "ontransitionstart",
    "ontransitionend",
    "ontransitioncancel",
    "ongotpointercapture",
    "onlostpointercapture",
    "onpointerdown",
    "onpointermove",
    "onpointerrawupdate",
    "onpointerup",
    "onpointercancel",
    "onpointerover",
    "onpointerout",
    "onpointerenter",
    "onpointerleave",
    "onwebkitanimationend",
    "onwebkitanimationiteration",
    "onwebkitanimationstart",
    "onwebkittransitionend",
    "ontouchstart",
    "ontouchend",
    "ontouchmove",
    "ontouchcancel",
];
/// Those of the window, which `body` and `frameset` pass on to it.
pub static WINDOW: &[&str] = &[
    "onafterprint",
    "onbeforeprint",
    "onbeforeunload",
    "onhashchange",
    "onlanguagechange",
    "onmessage",
    "onmessageerror",
    "onoffline",
    "ononline",
    "onpagehide",
    "onpagereveal",
    "onpageshow",
    "onpageswap",
    "onpopstate",
    "onrejectionhandled",
    "onstorage",
    "onunhandledrejection",
    "onunload",
];
/// Those of the elements that move something in a drawing.
pub static MOVING: &[&str] = &["onbegin", "onend", "onrepeat"];
/// Those a `body` passes on though every element has them.
static SHARED: &[&str] = &[
    "onblur", "onerror", "onfocus", "onload", "onresize", "onscroll",
];

/// A handler property for a table. The type is what follows `on`.
pub const fn on(name: &'static str) -> Attr {
    rw(name, get, set)
}
/// The event a handler is for. It is what follows `on`, but for a few old names
/// with capitals in them.
fn event_of(name: &str) -> &str {
    match name {
        "onwebkitanimationend" => "webkitAnimationEnd",
        "onwebkitanimationiteration" => "webkitAnimationIteration",
        "onwebkitanimationstart" => "webkitAnimationStart",
        "onwebkittransitionend" => "webkitTransitionEnd",
        "onbegin" => "beginEvent",
        "onend" => "endEvent",
        "onrepeat" => "repeatEvent",
        _ => &name[2..],
    }
}
/// Puts these handlers on an object.
pub fn install(vm: &mut Vm, o: Obj, names: &[&'static str]) {
    // Whether these are there is how most pages find out about a finger.
    let is_touched = !page(vm).options.desk;
    // Every single move of a pointer is only told where nobody else listens.
    let is_safe = crate::window::is_secure(vm);
    for name in names
        .iter()
        .filter(|n| is_touched || !n.starts_with("ontouch"))
        .filter(|n| is_safe || **n != "onpointerrawupdate")
    {
        let key = vm.intern(event_of(name));
        crate::idl::members(vm, o, &[on(name).with(key.0)], &[]);
    }
}

/// A handler written in the HTML that has not been compiled yet: stands in the
/// listener's place until the event first happens or a script asks.
const RAW: Value = Value::EMPTY;

fn kind_of(vm: &mut Vm, c: &Call) -> Atom {
    if c.data != 0 {
        return Atom(c.data);
    }
    // Declared with a bare `on("onabort")`: the name is the function's own,
    // "get onabort".
    let v = vm.get(c.func, Atom::NAME).unwrap_or(Value::UNDEFINED);
    let name = vm.to_text(v).unwrap_or_default();
    vm.intern(
        name.rsplit(' ')
            .next()
            .unwrap_or("")
            .trim_start_matches("on"),
    )
}

/// The object whose handler it really is.
fn owner(vm: &mut Vm, c: &Call, kind: Atom) -> Res<Option<Obj>> {
    let this = if c.this.is_nullish() {
        crate::windows::this(vm)
    } else {
        c.this
    };
    let Some(target) = Target::of(vm, this) else {
        // Old pages ask for these on objects that have no such thing.
        return match &*vm.heap.atoms.text(kind) {
            "mouseenter" | "mouseleave" | "readystatechange" => Ok(None),
            _ => crate::idl::illegal_this(vm),
        };
    };
    if let Target::Node(n) = target {
        if passes_on(vm, n, kind) {
            let p = page(vm);
            return Ok(p.window_showing(p.dom.node(n).doc));
        }
    }
    Ok(this.as_object().map(|o| crate::windows::behind(vm, o)))
}
fn passes_on(vm: &mut Vm, n: NodeId, kind: Atom) -> bool {
    let dom = &page(vm).dom;
    if !dom.is_html(n, &local_name!("body")) && !dom.is_html(n, &local_name!("frameset")) {
        return false;
    }
    let name = format!("on{}", vm.heap.atoms.text(kind));
    SHARED.contains(&&*name) || WINDOW.contains(&&*name)
}

pub fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let kind = kind_of(vm, c);
    let Some(o) = owner(vm, c, kind)? else {
        return Ok(Value::NULL);
    };
    current(vm, o, kind)
}
fn current(vm: &mut Vm, o: Obj, kind: Atom) -> Res<Value> {
    let list = page(vm).listeners.get(&o);
    let found = list.and_then(|l| l.iter().find(|l| l.handler && l.kind == kind));
    match found.map(|l| l.callback) {
        None => Ok(Value::NULL),
        Some(v) if v == RAW => {
            // Even one that turns out to be nothing keeps its turn.
            replace(vm, o, kind, Value::NULL);
            // An element may have moved to the page of another window, whose
            // names its handler sees then.
            let own = vm.realm_of(o);
            let now = conv::as_node(vm, o.into()).map(|n| page(vm).realm_of_node(n));
            let of = now.filter(|&r| r != crate::frame::NO_WINDOW).unwrap_or(own);
            let f = vm.in_realm(of, |vm| compile(vm, o, kind))?;
            replace(vm, o, kind, f);
            Ok(f)
        }
        Some(v) => Ok(v),
    }
}
pub fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let kind = kind_of(vm, c);
    if let Some(o) = owner(vm, c, kind)? {
        let v = c.arg(vm, 0);
        store(vm, o, kind, if v.is_object() { v } else { Value::NULL });
    }
    Ok(Value::UNDEFINED)
}
fn replace(vm: &mut Vm, o: Obj, kind: Atom, v: Value) {
    let list = page(vm).listeners.get_mut(&o);
    if let Some(l) = list.and_then(|l| l.iter_mut().find(|l| l.handler && l.kind == kind)) {
        l.callback = v;
    }
}
/// Puts a handler in place. One that is replaced keeps its turn among the
/// listeners.
fn store(vm: &mut Vm, o: Obj, kind: Atom, v: Value) {
    crate::event::heard(vm, kind);
    let from = crate::windows::caller(vm);
    let list = page(vm).listeners.entry(o).or_default();
    let at = list.iter().position(|l| l.handler && l.kind == kind);
    match (at, v.is_null()) {
        (Some(i), false) => (list[i].callback, list[i].from) = (v, from),
        (Some(i), true) => {
            list[i].removed.set(true);
            list.remove(i);
        }
        (None, true) => {}
        (None, false) => list.push(Listener {
            kind,
            callback: v,
            capture: false,
            passive: None,
            once: false,
            removed: Rc::new(Cell::new(false)),
            handler: true,
            from,
        }),
    }
    if page(vm).listeners.get(&o).is_some_and(Vec::is_empty) {
        page(vm).listeners.remove(&o);
    }
}

/// Whether an attribute of this name holds a script.
pub fn is_one(name: &str) -> bool {
    name.starts_with("on") && (GLOBAL.contains(&name) || WINDOW.contains(&name))
}
/// An element came into being with handlers in its attributes.
pub fn made(vm: &mut Vm, n: NodeId) {
    let Some(e) = page(vm).dom.element(n) else {
        return;
    };
    let on: Vec<(LocalName, Text)> = e
        .attrs
        .iter()
        .filter(|a| a.name.ns == ns!() && a.name.local.starts_with("on"))
        .map(|a| (a.name.local.clone(), a.value.clone()))
        .collect();
    for (name, value) in on {
        attribute_changed(vm, n, &name, Some(&value));
    }
}
/// An `on...` attribute was set, changed or taken away.
pub fn attribute_changed(vm: &mut Vm, n: NodeId, name: &LocalName, value: Option<&Text>) {
    let mut of_drawing = || {
        let e = page(vm).dom.element(n);
        MOVING.contains(&&**name) && e.is_some_and(|e| e.name.ns == ns!(svg))
    };
    if !is_one(name) && !of_drawing() {
        return;
    }
    let kind = vm.intern(event_of(name));
    let o = if passes_on(vm, n, kind) {
        let p = page(vm);
        if p.document != Some(p.dom.node(n).doc) {
            return;
        }
        vm.global
    } else if page(vm).realm_of_node(n) == crate::frame::NO_WINDOW {
        // Its scripts are off, so nobody will ever ask for it.
        return;
    } else {
        match crate::page::wrap(vm, n).as_object() {
            Some(o) => o,
            None => return,
        }
    };
    if o == vm.global {
        page(vm).body_handlers.insert(kind, n);
    }
    // The page hears of one that it does not allow when it is set, whether or
    // not anything ever happens there.
    let is_good = value.is_some_and(|text| {
        !crate::csp::has_rules(vm, n)
            || crate::csp::may_run(vm, Some(n), What::Handler, &text.to_str())
    });
    store(vm, o, kind, if is_good { RAW } else { Value::NULL });
}

/// Makes the function an attribute describes. It sees the names of its element,
/// the element's form and the document as if they were variables.
fn compile(vm: &mut Vm, o: Obj, kind: Atom) -> Res<Value> {
    let on_window = o == vm.global;
    let node = if on_window {
        page(vm).body_handlers.get(&kind).copied()
    } else {
        conv::as_node(vm, o.into())
    };
    let Some(node) = node else {
        return Ok(Value::NULL);
    };
    let kind = vm.heap.atoms.text(kind);
    let name = match MOVING.iter().find(|n| *event_of(n) == *kind) {
        Some(n) => (*n).to_string(),
        None => format!("on{kind}").to_ascii_lowercase(),
    };
    let p = page(vm);
    let Some(body) = p.dom.attr(node, &LocalName::from(&*name)).cloned() else {
        return Ok(Value::NULL);
    };
    if p.document != Some(p.dom.node(node).doc) || !p.scripting {
        return Ok(Value::NULL);
    }
    let params = if on_window && name == "onerror" {
        "event, source, lineno, colno, error"
    } else {
        "event"
    };
    let doc = p.dom.node(node).doc;
    let form = p
        .dom
        .is_element(node)
        .then(|| crate::html::form_owner(p, node))
        .flatten()
        .filter(|_| {
            let image = p.dom.is_html(node, &local_name!("img"));
            image || crate::forms::is_listed(&p.dom, node)
        });
    let body = body.to_str();
    if !crate::csp::may_run(vm, Some(node), What::Handler, &body) {
        return Ok(Value::NULL);
    }
    // Alone first, so that a body cannot close the braces it is put between.
    let key = vm.intern("Function");
    let maker = vm.get(vm.global, key)?;
    let (a, b) = (vm.new_str(params), vm.new_str(&format!("{body}\n")));
    let Some(function) = maker.as_object() else {
        return Ok(Value::NULL);
    };
    let made = crate::csp::as_asked(vm, |vm| vm.construct(function, &[a, b], function));
    if let Err(t) = made {
        if t.is_stopped() {
            return Err(t);
        }
        let url = page_url(vm);
        if let Some(e) = t.value().as_object() {
            vm.set_place(e, &url);
        }
        crate::script::report(vm, t.value())?;
        return Ok(Value::NULL);
    }
    // Without names of its own, which would hide those of the page. A function
    // that has a name knows itself by it, but `onload()` in the attribute of a
    // `body` is a function of the page.
    let made = match on_window && body.contains(&name) {
        true => format!("({{{name}: function({params}) {{\n{body}\n}}}}).{name}"),
        false => format!("function {name}({params}) {{\n{body}\n}}"),
    };
    let source = format!(
        "(function(){{with(arguments[0]||{{}}){{with(arguments[1]||{{}}){{with(arguments[2]||{{}}){{return {made}}}}}}}}})"
    );
    let url = page_url(vm);
    let make = vm.eval_part(kobo_js::Script {
        // Its imports go by the page's base address of that moment.
        base: Some(""),
        ..kobo_js::Script::new(source, &url)
    })?;
    vm.root(make);
    let element = if on_window {
        Value::NULL
    } else {
        crate::page::wrap(vm, node)
    };
    let doc = if on_window {
        Value::NULL
    } else {
        crate::page::wrap(vm, doc)
    };
    let form = crate::page::wrap_or_null(vm, form);
    vm.call(make, Value::UNDEFINED, &[doc, form, element])
}
pub fn page_url(vm: &mut Vm) -> String {
    let p = page(vm);
    let doc = p.doc();
    p.dom
        .document(doc)
        .map(|d| d.url.clone())
        .unwrap_or_default()
}

/// The origin of the running window, written out.
pub fn page_origin(vm: &mut Vm) -> String {
    page(vm).origin.text().into()
}

/// Runs a handler for an event, and does what its answer asks for.
pub fn call(vm: &mut Vm, o: Obj, callback: Value, e: Obj) -> Res<Value> {
    let ours = crate::rest::takes(vm);
    let kind = data(vm, e).kind;
    let f = if callback == RAW {
        current(vm, o, kind)?
    } else {
        callback
    };
    vm.root(f);
    if !vm.is_callable(f) {
        return Ok(Value::UNDEFINED);
    }
    let name = vm.heap.atoms.text(kind);
    let error = vm.intern("error");
    let this = crate::windows::shown(vm, o);
    let is_error = name == "error"
        && crate::windows::is_global(vm, o)
        && data(vm, e).fields.iter().any(|f| f.0 == error);
    let mut args = vec![e.into()];
    if is_error {
        args.clear();
        for n in ["message", "filename", "lineno", "colno", "error"] {
            let key = vm.intern(n);
            let v = data(vm, e).fields.iter().find(|f| f.0 == key).map(|f| f.1);
            args.push(v.unwrap_or(Value::UNDEFINED));
        }
    }
    let run = |vm: &mut Vm| crate::rest::script(vm, ours, |vm| vm.call(f, this, &args));
    crate::rest::then(vm, ours, &[e.into()], run, move |vm, answer, _| {
        let answer = answer?;
        if name == "beforeunload" {
            // Whatever a handler gives is meant for the reader to be asked, and
            // only the event of a page that is left does that.
            if !answer.is_nullish() {
                let text = Value::string(vm.to_string(answer)?);
                crate::event::Event::refuse_to_leave(vm, e, text);
            }
        } else if (is_error && answer == Value::TRUE) || (!is_error && answer == Value::FALSE) {
            data(vm, e).cancel();
        }
        Ok(answer)
    })
}
