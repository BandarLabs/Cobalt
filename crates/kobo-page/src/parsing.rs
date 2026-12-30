//! Markup in and out: `innerHTML` and its many relatives, `DOMParser`,
//! `XMLSerializer`, and what `document.write` and `template` look like to
//! scripts.

use crate::conv::{self, this_document, this_element, this_node};
use crate::document::{blank_html, DOCUMENT, SHADOW_ROOT};
use crate::element::ELEMENT;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, ro, rw, Attr, Interface, Method, INTERFACE};
use crate::node::{pre_insert, CHARACTER_DATA};
use crate::page::{page, wrap, wrap_with};
use crate::sanitizer::{Options, Rules};
use crate::trusted::{comply, comply_streamed, comply_text, Asked, Markup};
use crate::windows::{for_owner, in_realm_of};
use kobo_dom::parse::{HtmlParser, Reading, Step};
use kobo_dom::stream::Place;
use kobo_dom::xml::XmlError;
use kobo_dom::{local_name, Data, DocumentData, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};

/// What the namespace of an error in XML has been called for longer than
/// anybody asks why.
const ERROR_NS: &str = "http://www.mozilla.org/newlayout/xml/parsererror.xml";

pub static DOM_PARSER: Interface = Interface {
    name: "DOMParser",
    make: Some((0, make_plain::<0>)),
    methods: &[op("parseFromString", 2, |vm, c| {
        for_owner(vm, c, parse_from_string)
    })],
    ..INTERFACE
};
pub static XML_SERIALIZER: Interface = Interface {
    name: "XMLSerializer",
    make: Some((0, make_plain::<1>)),
    methods: &[op("serializeToString", 1, serialize_to_string)],
    ..INTERFACE
};

static ELEMENT_ATTRS: &[Attr] = &[
    rw("innerHTML", inner_html, set_inner_html),
    rw("outerHTML", outer_html, set_outer_html),
];
static ROOT_ATTRS: &[Attr] = &[rw("innerHTML", inner_html, set_inner_html)];
/// In the number of a method: where the markup goes, and whether it is taken
/// as it is.
const UNSAFE: u32 = 8;
/// The markup is still to come, through a stream.
const STREAM: u32 = 16;
static INSIDE: &[Method] = &[
    op("setHTML", 1, place_html).with(0),
    op("appendHTML", 1, place_html).with(1),
    op("prependHTML", 1, place_html).with(2),
    op("setHTMLUnsafe", 1, place_html).with(UNSAFE),
    op("appendHTMLUnsafe", 1, place_html).with(UNSAFE | 1),
    op("prependHTMLUnsafe", 1, place_html).with(UNSAFE | 2),
    op("streamHTML", 0, place_streamed).with(STREAM),
    op("streamAppendHTML", 0, place_streamed).with(STREAM | 1),
    op("streamPrependHTML", 0, place_streamed).with(STREAM | 2),
    op("streamHTMLUnsafe", 0, place_streamed).with(STREAM | UNSAFE),
    op("streamAppendHTMLUnsafe", 0, place_streamed).with(STREAM | UNSAFE | 1),
    op("streamPrependHTMLUnsafe", 0, place_streamed).with(STREAM | UNSAFE | 2),
    op("getHTML", 0, get_html),
];
static BESIDE: &[Method] = &[
    op("beforeHTML", 1, place_html).with(3),
    op("afterHTML", 1, place_html).with(4),
    op("replaceWithHTML", 1, place_html).with(5),
    op("beforeHTMLUnsafe", 1, place_html).with(UNSAFE | 3),
    op("afterHTMLUnsafe", 1, place_html).with(UNSAFE | 4),
    op("replaceWithHTMLUnsafe", 1, place_html).with(UNSAFE | 5),
    op("streamBeforeHTML", 0, place_streamed).with(STREAM | 3),
    op("streamAfterHTML", 0, place_streamed).with(STREAM | 4),
    op("streamReplaceWithHTML", 0, place_streamed).with(STREAM | 5),
    op("streamBeforeHTMLUnsafe", 0, place_streamed).with(STREAM | UNSAFE | 3),
    op("streamAfterHTMLUnsafe", 0, place_streamed).with(STREAM | UNSAFE | 4),
    op("streamReplaceWithHTMLUnsafe", 0, place_streamed).with(STREAM | UNSAFE | 5),
];
static DOCUMENT_METHODS: &[Method] = &[
    op("open", 0, open),
    op("close", 0, close),
    op("write", 0, write).with(0),
    op("writeln", 0, write).with(1),
];
static DOCUMENT_STATICS: &[Method] = &[
    op("parseHTMLUnsafe", 1, parse_html).with(UNSAFE),
    op("parseHTML", 1, parse_html).with(0),
];
static TEMPLATE_ATTRS: &[Attr] = &[ro("content", template_content)];

pub fn install(vm: &mut Vm) {
    use crate::idl::{install, more_members};
    install(vm, &DOM_PARSER);
    install(vm, &XML_SERIALIZER);
    let element = install(vm, &ELEMENT);
    more_members(vm, element, ELEMENT_ATTRS, INSIDE);
    more_members(vm, element, &[], BESIDE);
    let root = install(vm, &SHADOW_ROOT);
    more_members(vm, root, ROOT_ATTRS, INSIDE);
    let data = install(vm, &CHARACTER_DATA);
    more_members(vm, data, &[], BESIDE);
    let document = install(vm, &DOCUMENT);
    more_members(vm, document, &[], DOCUMENT_METHODS);
    let ctor = page(vm).ctor(&DOCUMENT);
    more_members(vm, ctor, &[], DOCUMENT_STATICS);
    let template = install(vm, &crate::html::TEMPLATE);
    more_members(vm, template, TEMPLATE_ATTRS, &[]);
}
fn make_plain<const WHICH: usize>(vm: &mut Vm, c: &Call) -> Res<Value> {
    let i = [&DOM_PARSER, &XML_SERIALIZER][WHICH];
    if !c.is_construct() {
        return Err(vm.type_error(&format!("Constructor {} requires 'new'", i.name)));
    }
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    Ok(vm.new_with(proto, kobo_js::data::Kind::PLAIN).into())
}

// ---- Whole documents ----

/// Reads a whole page whose scripts never run.
pub fn read_html(vm: &mut Vm, doc: NodeId, text: &str) {
    read_html_by(vm, doc, text, None);
}
/// The same, but leaves out what some rules do not let through.
fn read_html_by(vm: &mut Vm, doc: NodeId, text: &str, rules: Option<Rules>) {
    let how = Reading {
        inert: true,
        // Only one who filters is asked, for a document says this itself.
        shadows: true,
        ..Reading::default()
    };
    let mut parser = match rules {
        Some(r) => HtmlParser::filtered(doc, how, Box::new(r)),
        None => HtmlParser::new(doc, how),
    };
    parser.push(text);
    parser.finish();
    let (watcher, over) = crate::boxes::watch(vm);
    let dom = &mut page(vm).dom;
    loop {
        match parser.step(dom) {
            Step::Hungry => break,
            Step::More if over.as_ref().is_some_and(|o| o()) => break,
            _ => {}
        }
    }
    parser.end(dom);
    if let Some(w) = watcher {
        vm.heed(&w);
    }
}
/// A document made from text, as `DOMParser` and `XMLHttpRequest` do it. With
/// `strict`, XML that is not well-formed gives nothing instead of a document
/// that says so.
pub fn read_document(
    vm: &mut Vm,
    text: &str,
    content_type: &str,
    url: &str,
    strict: bool,
) -> Option<NodeId> {
    let html = content_type == "text/html";
    let data = DocumentData {
        html,
        content_type: content_type.into(),
        ..blank_html(url)
    };
    let doc = page(vm).dom.make_document(data);
    if html {
        if !kobo_dom::parse::plain_document(&mut page(vm).dom, doc, text) {
            read_html(vm, doc, text);
        }
        return Some(doc);
    }
    if let Err(e) = kobo_dom::xml::parse_document(&mut page(vm).dom, doc, text) {
        if strict {
            return None;
        }
        page(vm).dom.replace_all(doc, None);
        say_error(vm, doc, None, &e);
    }
    Some(doc)
}
/// Puts what is wrong with XML into the document that should have come of it:
/// in front of what could be read, if that is a `root`.
pub fn say_error(vm: &mut Vm, doc: NodeId, root: Option<NodeId>, e: &XmlError) {
    let dom = &mut page(vm).dom;
    let name = kobo_dom::tree::prefixed(None, ERROR_NS.into(), "parsererror");
    let error = dom.make_element(doc, name);
    let what = format!("Line {}, column {}: {}", e.line, e.column, e.what);
    let what = dom.make_text(doc, Text::from(what.as_str()));
    dom.append(what, error);
    let into = root.unwrap_or(doc);
    let first = root.and_then(|r| dom.first(r));
    dom.insert(error, into, first);
}
/// The object for a document that text was read into. Only documents made
/// piece by piece are an `XMLDocument`.
pub fn wrap_document(vm: &mut Vm, doc: NodeId) -> Value {
    if page(vm).dom.is_html_doc(doc) {
        return wrap(vm, doc);
    }
    let proto = crate::idl::install(vm, &DOCUMENT);
    wrap_with(vm, doc, proto)
}
fn own_url(vm: &mut Vm) -> String {
    let p = page(vm);
    let doc = p.dom.document(p.doc());
    doc.map(|d| d.url.clone()).unwrap_or_default()
}
fn parse_from_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 2)?;
    let (text, kind) = (c.arg(vm, 0), c.arg(vm, 1));
    let text = Markup::read(vm, text)?;
    let kind = conv::text(vm, kind)?.to_str();
    if !matches!(
        &*kind,
        "text/html" | "text/xml" | "application/xml" | "application/xhtml+xml" | "image/svg+xml"
    ) {
        return Err(vm.type_error(&format!("'{kind}' is not a type of document to read.")));
    }
    let text = comply_text(vm, c.this, text, "DOMParser parseFromString")?;
    let url = own_url(vm);
    let doc =
        read_document(vm, &text.markup(), &kind, &url, false).expect("only a strict one fails");
    let v = wrap_document(vm, doc);
    crate::changes::settle(vm)?;
    Ok(v)
}
fn parse_html(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let (text, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let safe = c.data & UNSAFE == 0;
    let (text, options) = if safe {
        (conv::text(vm, text)?, Options::read(vm, options, false)?)
    } else {
        let (text, asked) = (Markup::read(vm, text)?, Asked::read(vm, options, false)?);
        comply(vm, c.this, text, asked, "Document parseHTMLUnsafe")?
    };
    let text = text.to_str();
    let rules = options.rules(vm, safe)?;
    let data = DocumentData {
        declarative_shadows: true,
        ..blank_html("about:blank")
    };
    let doc = page(vm).dom.make_document(data);
    let v = wrap(vm, doc);
    read_html_by(vm, doc, &text, rules);
    crate::changes::settle(vm)?;
    Ok(v)
}

/// Markup that somebody else may have written, without all that could run a
/// script where it is put in.
pub(crate) fn without_scripts(vm: &mut Vm, html: &str) -> Res<String> {
    let rules = Rules::harmless(vm)?;
    let mut now = html.to_string();
    // What is written out may be read in another way than it was the first
    // time, and there are people who make use of that.
    for _ in 0..5 {
        let doc = page(vm).dom.make_document(blank_html("about:blank"));
        wrap(vm, doc);
        read_html_by(vm, doc, &now, Some(rules.clone()));
        crate::changes::settle(vm)?;
        let dom = &page(vm).dom;
        let options = kobo_dom::write::Options::default();
        let mut next = String::new();
        if let Some(root) = dom.document_element(doc) {
            // The head and the body.
            for n in dom.children(root) {
                let part = kobo_dom::write::inner_html(dom, n, &options);
                next.push_str(&part.to_str());
            }
        }
        if next == now {
            return Ok(next);
        }
        now = next;
    }
    Ok(String::new())
}

fn serialize_to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let n = conv::node(vm, v)?;
    let t = xml_of(vm, [n], false)?;
    Ok(conv::value(vm, &t))
}
fn xml_of(vm: &mut Vm, nodes: impl IntoIterator<Item = NodeId>, strict: bool) -> Res<Text> {
    let mut out = Text::new();
    for n in nodes {
        match kobo_dom::write_xml::to_xml(&page(vm).dom, n, strict) {
            Ok(t) => out.push(&t),
            Err(why) => return Err(dom_error(vm, "InvalidStateError", why)),
        }
    }
    Ok(out)
}

// ---- Pieces ----

/// Whether the markup of this node's document is HTML rather than XML.
fn is_html(vm: &mut Vm, n: NodeId) -> bool {
    page(vm).dom.is_html_doc(n)
}
fn scripting(vm: &mut Vm, n: NodeId) -> bool {
    let dom = &page(vm).dom;
    dom.document(dom.node(n).doc).is_some_and(|d| d.has_window)
}
/// Reads markup for one of the methods that were there before there were
/// options, as if it stood in `context`. `to` is the object it was given to,
/// and what the policies of the page call it. Scripts in it do not run unless
/// `run` says so, or a policy.
pub fn old_fragment(
    vm: &mut Vm,
    context: NodeId,
    html: Markup,
    (of, sink): (Value, &str),
    run: bool,
) -> Res<NodeId> {
    let (f, run) = if is_html(vm, context) {
        let (text, options) = comply(vm, of, html, Asked::always(run), sink)?;
        let run = options.run;
        let rules = options.rules(vm, false)?;
        (read_html_fragment(vm, context, &text, false, rules), run)
    } else {
        let text = comply_text(vm, of, html, sink)?;
        (read_xml_fragment(vm, context, &text)?, run)
    };
    if run {
        crate::script::revive(vm, f);
    }
    Ok(f)
}
fn read_xml_fragment(vm: &mut Vm, context: NodeId, text: &Text) -> Res<NodeId> {
    let context = context_of(vm, context);
    let read = kobo_dom::xml::parse_fragment(&mut page(vm).dom, context, &text.to_str());
    read.map_err(|e| {
        let what = format!("Line {}, column {}: {}", e.line, e.column, e.what);
        dom_error(vm, "SyntaxError", &what)
    })
}
fn read_html_fragment(
    vm: &mut Vm,
    context: NodeId,
    text: &Text,
    shadows: bool,
    rules: Option<Rules>,
) -> NodeId {
    // Inside a template nothing knows any custom elements.
    let dom = &page(vm).dom;
    let content = dom.element(context).and_then(|e| e.content);
    let registry = content.map(|c| dom.registry_at(c));
    let how = Reading {
        registry,
        scripting: scripting(vm, content.unwrap_or(context)),
        shadows,
        inert: true,
    };
    let (watcher, over) = crate::boxes::watch(vm);
    let is_over = || over.as_ref().is_some_and(|o| o());
    let dom = &mut page(vm).dom;
    use kobo_dom::parse::{parse_fragment_filtered, parse_fragment_unless};
    let read = match rules {
        Some(r) => parse_fragment_filtered(dom, context, text, how, Box::new(r), &is_over),
        None => parse_fragment_unless(dom, context, text, how, &is_over),
    };
    if let Some(w) = watcher {
        vm.heed(&w);
    }
    read
}
/// Something to stand for the element around markup where there is none.
pub fn body_like(vm: &mut Vm, place: NodeId) -> NodeId {
    let dom = &mut page(vm).dom;
    let (doc, registry) = (dom.node(place).doc, dom.registry_at(place));
    let body = dom.make_element(doc, kobo_dom::tree::html_name("body"));
    dom.element_mut(body).expect("just made").registry = registry;
    body
}
/// `range.createContextualFragment()`: the scripts in it do run.
pub fn contextual_fragment(vm: &mut Vm, node: NodeId, html: Markup) -> Res<NodeId> {
    let dom = &page(vm).dom;
    let around = match dom.node(node).data {
        Data::Element(_) => Some(node),
        _ if dom.char_data(node).is_some() => dom.parent_element(node),
        _ => None,
    };
    let context = around.filter(|&e| {
        let dom = &page(vm).dom;
        !(dom.is_html(e, &local_name!("html")) && dom.is_html_doc(e))
    });
    let context = match context {
        Some(e) => e,
        None => body_like(vm, node),
    };
    // It is the window of the node whose rules hold, not that of the range.
    let to = (wrap(vm, node), "Range createContextualFragment");
    let f = old_fragment(vm, context, html, to, true)?;
    crate::changes::settle(vm)?;
    Ok(f)
}

/// The element or shadow tree a member of either was called on.
fn this_place(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_node(vm, c)?;
    let dom = &page(vm).dom;
    if dom.is_element(n) || dom.shadow(n).is_some() {
        return Ok(n);
    }
    illegal_this(vm)
}
/// What policies call the kind of place this is.
fn interface_of(vm: &mut Vm, n: NodeId) -> &'static str {
    match page(vm).dom.shadow(n) {
        Some(_) => "ShadowRoot",
        None => "Element",
    }
}
/// The element that markup in this place is read inside of.
fn context_of(vm: &mut Vm, n: NodeId) -> NodeId {
    page(vm).dom.shadow(n).map_or(n, |s| s.host)
}
/// Where the children of a place are: those of a template are in its contents.
fn children_of(vm: &mut Vm, n: NodeId) -> NodeId {
    let content = page(vm).dom.element(n).and_then(|e| e.content);
    content.unwrap_or(n)
}
fn inner_html(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_place(vm, c)?;
    let t = if is_html(vm, n) {
        let options = kobo_dom::write::Options {
            scripting: scripting(vm, n),
            ..Default::default()
        };
        kobo_dom::write::inner_html(&page(vm).dom, n, &options)
    } else {
        let from = children_of(vm, n);
        let children: Vec<NodeId> = page(vm).dom.children(from).collect();
        xml_of(vm, children, true)?
    };
    Ok(conv::value(vm, &t))
}
fn outer_html(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let t = if is_html(vm, n) {
        let options = kobo_dom::write::Options {
            scripting: scripting(vm, n),
            ..Default::default()
        };
        kobo_dom::write::outer_html(&page(vm).dom, n, &options)
    } else {
        xml_of(vm, [n], true)?
    };
    Ok(conv::value(vm, &t))
}
fn set_inner_html(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_place(vm, c)?;
    let v = c.arg(vm, 0);
    let html = Markup::read_or_null(vm, v)?;
    let sink = format!("{} innerHTML", interface_of(vm, n));
    let f = old_fragment(vm, n, html, (c.this, &sink), false)?;
    let into = children_of(vm, n);
    page(vm).dom.replace_all(into, Some(f));
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn set_outer_html(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let v = c.arg(vm, 0);
    let html = Markup::read_or_null(vm, v)?;
    let Some(parent) = page(vm).dom.parent(n) else {
        comply_text(vm, c.this, html, "Element outerHTML")?;
        return Ok(Value::UNDEFINED);
    };
    let context = match page(vm).dom.node(parent).data {
        Data::Document(_) => {
            // The page is told of it even though nothing comes of it.
            comply_text(vm, c.this, html, "Element outerHTML")?;
            return Err(dom_error(
                vm,
                "NoModificationAllowedError",
                "The root element cannot be replaced this way.",
            ));
        }
        Data::Fragment(_) => body_like(vm, parent),
        _ => parent,
    };
    let f = old_fragment(vm, context, html, (c.this, "Element outerHTML"), false)?;
    page(vm).dom.replace(f, n);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn get_html(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_place(vm, c)?;
    let options = c.arg(vm, 0);
    let serializable = conv::member_bool(vm, options, "serializableShadowRoots", false)?;
    let mut roots = Vec::new();
    if let Some(v) = conv::member(vm, options, "shadowRoots")? {
        for v in conv::sequence(vm, v)? {
            let root = conv::as_node(vm, v).filter(|&n| page(vm).dom.shadow(n).is_some());
            match root {
                Some(r) => roots.push(r),
                None => return Err(vm.type_error("The value is not of type 'ShadowRoot'.")),
            }
        }
    }
    let scripting = scripting(vm, n);
    let dom = &page(vm).dom;
    let wanted = |r: NodeId| {
        (serializable && dom.shadow(r).is_some_and(|s| s.serializable)) || roots.contains(&r)
    };
    let options = kobo_dom::write::Options {
        scripting,
        shadow: Some(&wanted),
        ..Default::default()
    };
    let t = kobo_dom::write::inner_html(dom, n, &options);
    Ok(conv::value(vm, &t))
}

/// `setHTML()`, `beforeHTML()` and the others of their kind, which always read
/// HTML and may bring shadow trees along.
/// What it gives and throws is of the window that the node is in.
fn place_streamed(vm: &mut Vm, c: &Call) -> Res<Value> {
    for_owner(vm, c, place_html)
}
fn place_html(vm: &mut Vm, c: &Call) -> Res<Value> {
    let inside = c.data & 7 < 3;
    let n = if inside {
        this_place(vm, c)?
    } else {
        this_node(vm, c)?
    };
    let stream = c.data & STREAM != 0;
    let safe = c.data & UNSAFE == 0;
    let (text, options) = if stream {
        (Markup::join([]), c.arg(vm, 0))
    } else {
        need(vm, c, 1)?;
        let (text, options) = (c.arg(vm, 0), c.arg(vm, 1));
        let text = match safe {
            true => Markup::plain(conv::text(vm, text)?),
            false => Markup::read(vm, text)?,
        };
        (text, options)
    };
    let (text, options) = if safe {
        (text.text, Options::read(vm, options, false)?)
    } else {
        let asked = Asked::read(vm, options, true)?;
        let all = INSIDE.iter().chain(BESIDE);
        let name = all.filter(|m| m.data == c.data).map(|m| m.name).next();
        let whose = if inside { interface_of(vm, n) } else { "Node" };
        let sink = format!("{whose} {}", name.unwrap_or_default());
        match stream {
            true => (Text::new(), comply_streamed(vm, c.this, asked, &sink)?),
            false => comply(vm, c.this, text, asked, &sink)?,
        }
    };
    let run = options.run;
    if stream {
        let p = page(vm);
        let r = p.realm_of_node(n);
        if r != crate::frame::NO_WINDOW && !crate::frame::is_live(p, r) {
            return Err(crate::streaming::gone(vm));
        }
    }

    let into = if inside {
        children_of(vm, n)
    } else {
        match page(vm).dom.parent(n) {
            Some(p) => p,
            None if stream => return Err(no_place(vm)),
            None => return Ok(Value::UNDEFINED),
        }
    };
    let dom = &page(vm).dom;
    let context = match &dom.node(into).data {
        Data::Fragment(Some(_)) => Some(into),
        Data::Fragment(None) => dom.template_of(into),
        Data::Element(_) => Some(into),
        _ => None,
    };
    if (safe || stream) && crate::script::is_script(page(vm), into) {
        if stream {
            return Err(dom_error(
                vm,
                "NotSupportedError",
                "A script cannot be written piece by piece.",
            ));
        }
        // Nothing that could go into a script is safe.
        return Ok(Value::UNDEFINED);
    }
    let dom = &page(vm).dom;
    let html = local_name!("html");
    // Only the whole of an `html` element can be given anew: what would come
    // of a part of it depends on the rest.
    // And nothing stands in a template itself, as opposed to its contents.
    let holds = |e: NodeId| !inside && dom.element(e).is_some_and(|e| e.content.is_some());
    let context = context
        .filter(|&e| c.data & 7 == 0 || !dom.is_html(e, &html))
        .filter(|&e| e != into || !holds(e));
    let Some(context) = context else {
        return Err(no_place(vm));
    };
    let rules = options.rules(vm, safe)?;
    if stream {
        let dom = &mut page(vm).dom;
        let before = match c.data & 7 {
            2 => dom.first(into),
            3 => Some(n),
            4 | 5 => dom.next(n),
            _ => None,
        };
        match c.data & 7 {
            0 => dom.replace_all(into, None),
            5 => dom.remove(n),
            _ => {}
        }
        crate::changes::settle(vm)?;
        let place = Place {
            parent: into,
            before,
        };
        let how = (scripting(vm, context), run);
        let s = crate::streaming::open(vm, context, place, rules, how)?;
        return Ok(s.into());
    }
    let f = read_html_fragment(vm, context, &text, true, rules);
    if run {
        crate::script::revive(vm, f);
    }
    match c.data & 7 {
        0 => page(vm).dom.replace_all(into, Some(f)),
        5 => page(vm).dom.replace(f, n),
        place => {
            let dom = &page(vm).dom;
            let before = match place {
                2 => dom.first(into),
                3 => Some(n),
                4 => dom.next(n),
                _ => None,
            };
            pre_insert(vm, f, into, before)?;
        }
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}

fn no_place(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(
        vm,
        "HierarchyRequestError",
        "There is no element here that markup could stand in.",
    )
}

fn template_content(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    match page(vm).dom.element(n).and_then(|e| e.content) {
        Some(f) => Ok(wrap(vm, f)),
        None => illegal_this(vm),
    }
}

// ---- Writing into a document ----

fn open(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    if c.argc >= 3 {
        // With three arguments it is the window's `open()`.
        if !page(vm).dom.document(doc).is_some_and(|d| d.has_window) {
            return Err(dom_error(
                vm,
                "InvalidAccessError",
                "This document is not shown in a window.",
            ));
        }
        let args = c.args(vm);
        return in_realm_of(vm, doc, |vm| crate::window::open_member(vm, "open", &args));
    }
    crate::reader::open(vm, doc)?;
    crate::frame::opened(vm, doc);
    Ok(c.this)
}
fn close(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    crate::reader::close(vm, doc)?;
    Ok(Value::UNDEFINED)
}
fn write(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let all: Res<Vec<Markup>> = c
        .args(vm)
        .into_iter()
        .map(|v| Markup::read(vm, v))
        .collect();
    let sink = ["Document write", "Document writeln"][c.data as usize];
    let mut text = comply_text(vm, c.this, Markup::join(all?), sink)?
        .to_str()
        .to_string();
    if c.data == 1 {
        text.push('\n');
    }
    crate::reader::write(vm, doc, &text)?;
    Ok(Value::UNDEFINED)
}
