//! `Document`, fragments, shadow roots, and making documents.

use crate::conv::{self, this_document, this_node};
use crate::element::{
    child_count, child_element, children, get_by_class, get_by_tag, get_by_tag_ns,
    good_element_name, split_name, PARENT_METHODS,
};
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface, INTERFACE};
use crate::lists::{collection, Query};
use crate::node::{pre_insert, NODE};
use crate::page::{page, wrap, wrap_or_null};
use kobo_dom::tree::{html_name, plain_name};
use kobo_dom::{
    local_name, ns, Data, DocumentData, Dom, LocalName, NodeId, QualName, Quirks, Text,
};
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::rc::Rc;

pub static DOCUMENT: Interface = Interface {
    name: "Document",
    parent: Some(&NODE),
    make: Some((0, make_document)),
    attrs: &[
        ro("implementation", implementation),
        ro("URL", info).with(0),
        ro("documentURI", info).with(0),
        ro("compatMode", info).with(1),
        ro("characterSet", info).with(2),
        ro("charset", info).with(2),
        ro("inputEncoding", info).with(2),
        ro("contentType", info).with(3),
        ro("readyState", info).with(4),
        ro("referrer", info).with(5),
        ro("lastModified", info).with(6),
        rw("domain", info, crate::location::set_domain).with(7),
        ro("doctype", doctype),
        ro("documentElement", parts).with(0),
        ro("head", parts).with(1),
        rw("body", parts, set_body).with(2),
        ro("rootElement", parts).with(3),
        rw("title", title, set_title),
        rw(
            "designMode",
            crate::editing::design_mode,
            crate::editing::set_design_mode,
        ),
        ro("defaultView", default_view),
        ro("currentScript", current_script),
        ro("children", children),
        ro("firstElementChild", child_element).with(0),
        ro("lastElementChild", child_element).with(1),
        ro("childElementCount", child_count),
        ro("images", known).with(0),
        ro("embeds", known).with(1),
        ro("plugins", known).with(1),
        ro("links", known).with(2),
        ro("forms", known).with(3),
        ro("scripts", known).with(4),
        ro("anchors", known).with(5),
        crate::handler::on("onreadystatechange"),
        crate::handler::on("onvisibilitychange"),
    ],
    methods: &[
        op("getElementById", 1, by_id),
        op("getElementsByTagName", 1, get_by_tag),
        op("getElementsByTagNameNS", 2, get_by_tag_ns),
        op("getElementsByClassName", 1, get_by_class),
        op("getElementsByName", 1, by_name),
        op("createElement", 1, create_element),
        op("createElementNS", 2, create_element_ns),
        op("createDocumentFragment", 0, create_fragment),
        op("createTextNode", 1, create_data).with(0),
        op("createCDATASection", 1, create_data).with(1),
        op("createComment", 1, create_data).with(2),
        op("createProcessingInstruction", 2, create_instruction),
        op("createAttribute", 1, create_attribute),
        op("createAttributeNS", 2, create_attribute_ns),
        op("createEvent", 1, crate::as_owner!(create_event)),
        op("createTreeWalker", 1, crate::traversal::create).with(0),
        op("createNodeIterator", 1, crate::traversal::create).with(1),
        op("createRange", 0, crate::range::create_range),
        op("getSelection", 0, crate::selection::of_document),
        op("importNode", 1, import_node),
        op("adoptNode", 1, adopt_node),
    ],
    later: Some(|vm, _, proto| {
        crate::idl::members(vm, proto, &[], PARENT_METHODS);
        crate::handler::install(vm, proto, crate::handler::GLOBAL);
    }),
    ..INTERFACE
};
pub static HTML_DOCUMENT: Interface = Interface {
    name: "HTMLDocument",
    parent: Some(&DOCUMENT),
    ..INTERFACE
};
pub static XML_DOCUMENT: Interface = Interface {
    name: "XMLDocument",
    parent: Some(&DOCUMENT),
    ..INTERFACE
};
pub static FRAGMENT: Interface = Interface {
    name: "DocumentFragment",
    parent: Some(&NODE),
    make: Some((0, make_fragment)),
    attrs: &[
        ro("children", children),
        ro("firstElementChild", child_element).with(0),
        ro("lastElementChild", child_element).with(1),
        ro("childElementCount", child_count),
    ],
    methods: &[op("getElementById", 1, by_id)],
    later: Some(|vm, _, proto| crate::idl::members(vm, proto, &[], PARENT_METHODS)),
    ..INTERFACE
};
pub static SHADOW_ROOT: Interface = Interface {
    name: "ShadowRoot",
    parent: Some(&FRAGMENT),
    ..INTERFACE
};
pub static IMPLEMENTATION: Interface = Interface {
    name: "DOMImplementation",
    methods: &[
        op("createDocumentType", 3, create_doctype),
        op("createDocument", 2, create_document),
        op("createHTMLDocument", 0, create_html_document),
        op("hasFeature", 0, |vm, c| {
            this_impl(vm, c).map(|_| Value::TRUE)
        }),
    ],
    ..INTERFACE
};
/// The class of `DOMImplementation` objects; the number is the document's.
pub const IMPL: u16 = 4;

pub fn install(vm: &mut Vm) {
    for i in [
        &DOCUMENT,
        &HTML_DOCUMENT,
        &XML_DOCUMENT,
        &FRAGMENT,
        &SHADOW_ROOT,
        &IMPLEMENTATION,
    ] {
        crate::idl::install(vm, i);
    }
}

pub fn blank_html(url: &str) -> DocumentData {
    DocumentData {
        html: true,
        content_type: "text/html".into(),
        url: url.into(),
        base: None,
        charset: "UTF-8".into(),
        quirks: Quirks::No,
        template_owner: None,
        has_window: false,
        registry: kobo_dom::NO_REGISTRY,
        declarative_shadows: false,
        realm: 0,
    }
}
fn blank_xml(url: &str) -> DocumentData {
    DocumentData {
        html: false,
        content_type: "application/xml".into(),
        ..blank_html(url)
    }
}

/// What relative addresses in a document are relative to.
fn fallback_base(dom: &Dom, doc: NodeId) -> String {
    let d = dom.document(doc);
    d.map(|d| d.base.clone().unwrap_or_else(|| d.url.clone()))
        .unwrap_or_default()
}
/// The `href` of a `base`, which does not itself follow any `base`.
pub fn base_href(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let dom = &page(vm).dom;
    let t = dom
        .attr(n, &local_name!("href"))
        .cloned()
        .unwrap_or_default();
    let base = fallback_base(dom, dom.node(n).doc);
    Ok(match crate::url::resolve(&base, &t.to_str()) {
        Some(s) => vm.new_str(&s),
        None => conv::value(vm, &t.well_formed()),
    })
}
/// Whether a node belongs to a page that was written before the standards, by
/// how it begins. Such a page keeps some of its old rules.
pub fn is_old(dom: &kobo_dom::Dom, n: NodeId) -> bool {
    dom.document(dom.node(n).doc)
        .is_some_and(|d| d.quirks == Quirks::Quirks)
}
pub fn base_url(vm: &mut Vm, doc: NodeId) -> String {
    let dom = &page(vm).dom;
    let base = dom.base_of(doc).map(Text::to_str);
    let fallback = fallback_base(dom, doc);
    // An address that holds its own content is no place to go on from.
    let usable = |b: &String| !b.starts_with("data:") && !b.starts_with("javascript:");
    // An empty page has no address that anything could be relative to.
    let own = dom.document(doc).map(|d| d.url.clone());
    let own = own.filter(|u| !u.starts_with("about:"));
    let own = own.unwrap_or_else(|| fallback.clone());
    let encoding = crate::location::encoding_of(vm, doc);
    let base = base.and_then(|b| crate::url::resolve_in(&own, &b, encoding));
    base.filter(usable)
        .filter(|b| crate::csp::may_use(vm, doc, crate::csp::What::Base, b))
        .unwrap_or(fallback)
}

// ---- Reading ----

/// Response documents retain their own metadata, even after their XHR
/// has been collected. Do not keep the documents themselves alive.
#[derive(Default)]
struct Modified(std::collections::HashMap<NodeId, f64>);
impl crate::page::Part for Modified {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&doc, _| !gone(doc));
    }
    fn weigh(&self) -> usize {
        self.0.capacity() * 24
    }
}

pub fn response_time(vm: &mut Vm, doc: NodeId, modified: Option<String>, received: f64) {
    let time = modified
        .map(|v| kobo_js::date::parse(kobo_js::atom::View::Latin1(v.as_bytes()), &vm.zone))
        .filter(|t| t.is_finite())
        .unwrap_or(received);
    page(vm).part::<Modified>().0.insert(doc, time);
}
/// `lastModified`: when the server says the page was changed, or now when it
/// does not, by the reader's clock.
fn last_modified(vm: &mut Vm, main: bool, doc: NodeId) -> String {
    let zone = vm.zone.clone();
    let sent = if main {
        page(vm)
            .options
            .header("last-modified")
            .map(|v| kobo_js::date::parse(kobo_js::atom::View::Latin1(v.as_bytes()), &zone))
    } else {
        page(vm)
            .part_ref::<Modified>()
            .and_then(|m| m.0.get(&doc))
            .copied()
    };
    let t = sent
        .filter(|t| t.is_finite())
        .unwrap_or_else(|| (vm.clock)());
    let f = kobo_js::date::fields(t + zone.offset_utc(t));
    let (month, date, year) = (f.month + 1, f.date, f.year);
    let (hour, minute, second) = (f.hour, f.minute, f.second);
    format!("{month:02}/{date:02}/{year:04} {hour:02}:{minute:02}:{second:02}")
}
fn info(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let p = page(vm);
    let main = Some(doc) == p.document;
    let d = p.dom.document(doc).expect("checked");
    if c.data == 6 {
        let s = last_modified(vm, main, doc);
        return Ok(vm.new_str(&s));
    }
    let s = match c.data {
        0 => d.url.clone(),
        1 if d.quirks == Quirks::Quirks => "BackCompat".into(),
        1 => "CSS1Compat".into(),
        2 => d.charset.clone(),
        3 => d.content_type.clone(),
        4 if main => p.ready_state.into(),
        4 => "complete".into(),
        5 => crate::frame::referrer_of(p, doc),
        // Whatever a script makes has the origin of its page.
        7 => p.origin.host(),
        _ => String::new(),
    };
    Ok(vm.new_str(&s))
}
fn doctype(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let dom = &page(vm).dom;
    let n = dom
        .children(doc)
        .find(|&n| matches!(dom.node(n).data, Data::Doctype(_)));
    Ok(wrap_or_null(vm, n))
}
fn parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let dom = &page(vm).dom;
    let n = match c.data {
        0 => dom.document_element(doc),
        1 => dom.root_child(doc, &local_name!("head")),
        3 => dom.document_element(doc).filter(|&n| {
            dom.element(n)
                .is_some_and(|e| e.name.ns == ns!(svg) && &*e.name.local == "svg")
        }),
        _ => dom.body(doc),
    };
    Ok(wrap_or_null(vm, n))
}
fn set_body(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let v = c.arg(vm, 0);
    let new = conv::as_node(vm, v);
    let is_html = new.is_some_and(|n| {
        let e = page(vm).dom.element(n);
        e.is_some_and(|e| e.name.ns == ns!(html))
    });
    if !is_html && !v.is_nullish() {
        return Err(vm.type_error("The value is not of type 'HTMLElement'."));
    }
    let dom = &page(vm).dom;
    let new = new.filter(|&n| {
        dom.is_html(n, &local_name!("body")) || dom.is_html(n, &local_name!("frameset"))
    });
    let Some(new) = new else {
        return Err(dom_error(
            vm,
            "HierarchyRequestError",
            "This is not a body element.",
        ));
    };
    match (dom.body(doc), dom.document_element(doc)) {
        (Some(old), _) if old == new => {}
        (Some(old), _) => {
            page(vm).dom.replace(new, old);
            crate::changes::settle(vm)?;
        }
        (None, Some(root)) => pre_insert(vm, new, root, None)?,
        (None, None) => {
            return Err(dom_error(
                vm,
                "HierarchyRequestError",
                "There is no root element.",
            ))
        }
    }
    Ok(Value::UNDEFINED)
}
/// The root of a document that is a drawing.
fn drawing(dom: &kobo_dom::Dom, doc: NodeId) -> Option<NodeId> {
    let root = dom.document_element(doc)?;
    let name = &dom.element(root)?.name;
    (name.ns == ns!(svg) && name.local == local_name!("svg")).then_some(root)
}
fn title_element(vm: &mut Vm, doc: NodeId) -> Option<NodeId> {
    let dom = &page(vm).dom;
    if let Some(root) = drawing(dom, doc) {
        return dom.child_elements(root).find(|&n| {
            dom.element(n)
                .is_some_and(|e| e.name.ns == ns!(svg) && e.name.local == local_name!("title"))
        });
    }
    dom.descendants(doc)
        .find(|&n| dom.is_html(n, &local_name!("title")))
}
/// The title of a document for the program that shows it. Empty without one.
pub(crate) fn title_of(p: &crate::page::Page, doc: NodeId) -> String {
    let dom = &p.dom;
    let mut all = dom.descendants(doc);
    let found = all.find(|&n| dom.is_html(n, &local_name!("title")));
    let text = found.map(|n| dom.child_text(n).to_str().to_string());
    let text = text.unwrap_or_default();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn title(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let Some(n) = title_element(vm, doc) else {
        return Ok(vm.new_str(""));
    };
    let words = page(vm).dom.child_text(n).words();
    let mut t = Text::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            t.push_str(" ");
        }
        t.push(w);
    }
    Ok(conv::value(vm, &t))
}
fn set_title(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let dom = &page(vm).dom;
    let root = dom.document_element(doc).and_then(|r| dom.element(r));
    let is_page = root.is_some_and(|e| e.name.ns == ns!(html));
    if !is_page && drawing(dom, doc).is_none() {
        // No other kind of document has a title that can be written.
        return Ok(Value::UNDEFINED);
    }
    let n = match title_element(vm, doc) {
        Some(n) => n,
        None => {
            let dom = &mut page(vm).dom;
            let svg = drawing(dom, doc);
            let (into, name) = match svg {
                Some(r) => (r, QualName::new(None, ns!(svg), local_name!("title"))),
                None => match dom.root_child(doc, &local_name!("head")) {
                    Some(h) => (h, html_name("title")),
                    None => return Ok(Value::UNDEFINED),
                },
            };
            let n = dom.make_element(doc, name);
            let before = svg.and_then(|r| dom.first(r));
            dom.insert(n, into, before);
            n
        }
    };
    page(vm).dom.set_text(n, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn default_view(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let p = page(vm);
    let of = p.realm_of_doc(doc);
    Ok(if p.is_shown(doc) {
        vm.global_this_of(of)
    } else {
        Value::NULL
    })
}
fn current_script(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let p = page(vm);
    let n = p.scripts.current.filter(|_| p.document == Some(doc));
    Ok(wrap_or_null(vm, n))
}
fn known(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let s = page(vm).slots;
    let slot = [s.images, s.embeds, s.links, s.forms, s.scripts, s.anchors][c.data as usize];
    let which = c.data;
    same(vm, o, slot, |vm| {
        Ok(collection(
            vm,
            Query::Below(
                doc,
                Rc::new(move |d, n| match which {
                    0 => d.is_html(n, &local_name!("img")),
                    1 => d.is_html(n, &local_name!("embed")),
                    2 => {
                        (d.is_html(n, &local_name!("a")) || d.is_html(n, &local_name!("area")))
                            && d.has_attr(n, &local_name!("href"))
                    }
                    3 => d.is_html(n, &local_name!("form")),
                    4 => d.is_html(n, &local_name!("script")),
                    _ => d.is_html(n, &local_name!("a")) && d.has_attr(n, &local_name!("name")),
                }),
            ),
        ))
    })
}
pub fn by_id(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let id = conv::text(vm, v)?;
    let found = page(vm).dom.by_id(n, &id);
    Ok(wrap_or_null(vm, found))
}
fn by_name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let name = conv::text(vm, v)?;
    Ok(crate::lists::new_list(
        vm,
        &crate::lists::NODE_LIST,
        Query::Below(
            doc,
            Rc::new(move |d, n| {
                d.element(n).is_some_and(|e| e.name.ns == ns!(html))
                    && d.attr(n, &local_name!("name")) == Some(&name)
            }),
        ),
    ))
}

// ---- Making nodes ----

/// `is` out of the second argument of `createElement`.
fn create_element(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 1)?;
    let (name, options) = (c.arg(vm, 0), c.arg(vm, 1));
    // The same few names come again and again.
    let html = page(vm).dom.is_html_doc(doc);
    let word = name.as_string().filter(|_| html);
    let word = word.map(|s| vm.heap.str_atom(s));
    let known = word.and_then(|w| page(vm).element_names.get(&w).cloned());
    if let Some(name) = known {
        let wanted = crate::custom::creation_options(vm, doc, options)?;
        let name = QualName::new(None, ns!(html), name);
        return crate::custom::create(vm, doc, name, wanted);
    }
    let name = conv::text(vm, name)?.to_str();
    if !good_element_name(&name) {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This is not a valid element name.",
        ));
    }
    let wanted = crate::custom::creation_options(vm, doc, options)?;
    let d = page(vm).dom.document(doc).expect("checked");
    let xhtml = d.content_type == "application/xhtml+xml";
    let name = if d.html {
        name.to_ascii_lowercase()
    } else {
        name
    };
    let ns = if d.html || xhtml { ns!(html) } else { ns!() };
    let name = QualName::new(None, ns, LocalName::from(name));
    if let Some(w) = word {
        page(vm).element_names.insert(w, name.local.clone());
    }
    crate::custom::create(vm, doc, name, wanted)
}
fn create_element_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 2)?;
    let (ns, name, options) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let ns = conv::text_or_null(vm, ns)?;
    let name = conv::text(vm, name)?.to_str();
    let name = split_name(vm, ns, &name, true)?;
    let wanted = crate::custom::creation_options(vm, doc, options)?;
    crate::custom::create(vm, doc, name, wanted)
}
fn create_fragment(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let n = page(vm).dom.make_fragment(doc);
    Ok(wrap(vm, n))
}
fn make_fragment(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor DocumentFragment requires 'new'"));
    }
    let proto = page(vm).proto_for(c, &FRAGMENT).resolve(vm)?;
    let doc = page(vm).doc();
    let n = page(vm).dom.make_fragment(doc);
    Ok(crate::page::wrap_with(vm, n, proto))
}
fn create_data(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let data = match c.data {
        0 => Data::Text(t),
        1 => {
            if page(vm).dom.is_html_doc(doc) {
                return Err(dom_error(
                    vm,
                    "NotSupportedError",
                    "HTML has no CDATA sections.",
                ));
            }
            if t.to_str().contains("]]>") {
                return Err(dom_error(
                    vm,
                    "InvalidCharacterError",
                    "The text ends the section.",
                ));
            }
            Data::CData(t)
        }
        _ => Data::Comment(t),
    };
    let n = page(vm).dom.make(Some(doc), data);
    Ok(wrap(vm, n))
}
/// An XML name.
pub fn is_name(s: &str) -> bool {
    let start = |c: char| {
        c == ':'
            || c == '_'
            || c.is_ascii_alphabetic()
            || matches!(c as u32, 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2FF | 0x370..=0x37D
                | 0x37F..=0x1FFF | 0x200C..=0x200D | 0x2070..=0x218F | 0x2C00..=0x2FEF
                | 0x3001..=0xD7FF | 0xF900..=0xFDCF | 0xFDF0..=0xFFFD | 0x10000..=0xEFFFF)
    };
    let more = |c: char| {
        start(c)
            || c.is_ascii_digit()
            || matches!(c, '-' | '.' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
    };
    s.chars().next().is_some_and(start) && s.chars().all(more)
}
fn create_instruction(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 2)?;
    let (target, data) = (c.arg(vm, 0), c.arg(vm, 1));
    let (target, data) = (conv::text(vm, target)?, conv::text(vm, data)?);
    let data = instruction(vm, target, data)?;
    let n = page(vm).dom.make(Some(doc), data);
    Ok(wrap(vm, n))
}
/// A processing instruction, if there can be one of this target and data.
pub fn instruction(vm: &mut Vm, target: Text, data: Text) -> Res<Data> {
    // A lone surrogate would look like a character that is allowed.
    let good = target.well_formed() == target && is_name(&target.to_str());
    if !good || data.to_str().contains("?>") {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This cannot be an instruction.",
        ));
    }
    Ok(Data::Instruction(Box::new((target, data))))
}
fn attribute(vm: &mut Vm, doc: NodeId, name: QualName) -> Value {
    let data = Data::Attr {
        owner: None,
        name: Box::new(name),
        value: Text::new(),
    };
    let n = page(vm).dom.make(Some(doc), data);
    wrap(vm, n)
}
fn create_attribute(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let mut name = conv::text(vm, v)?.to_str();
    if !crate::element::good_attr_name(&name) {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This is not a valid attribute name.",
        ));
    }
    if page(vm).dom.is_html_doc(doc) {
        name.make_ascii_lowercase();
    }
    Ok(attribute(vm, doc, plain_name(LocalName::from(name))))
}
fn create_attribute_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 2)?;
    let (ns, name) = (c.arg(vm, 0), c.arg(vm, 1));
    let ns = conv::text_or_null(vm, ns)?;
    let name = conv::text(vm, name)?.to_str();
    let name = split_name(vm, ns, &name, false)?;
    Ok(attribute(vm, doc, name))
}
/// The names `createEvent` still knows.
fn create_event(vm: &mut Vm, c: &Call) -> Res<Value> {
    use crate::event as e;
    this_document(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let name = conv::text(vm, v)?.to_ascii_lower().to_str();
    let i = match &*name {
        "beforeunloadevent" => &e::BEFORE_UNLOAD_EVENT,
        "compositionevent" => &e::COMPOSITION_EVENT,
        "customevent" => &e::CUSTOM_EVENT,
        "dragevent" => &e::DRAG_EVENT,
        "event" | "events" | "htmlevents" | "svgevents" => &e::EVENT,
        "focusevent" => &e::FOCUS_EVENT,
        "hashchangeevent" => &e::HASH_CHANGE_EVENT,
        "keyboardevent" => &e::KEYBOARD_EVENT,
        "messageevent" => &e::MESSAGE_EVENT,
        "mouseevent" | "mouseevents" => &e::MOUSE_EVENT,
        "storageevent" => &e::STORAGE_EVENT,
        "textevent" => &e::TEXT_EVENT,
        "touchevent" => &e::TOUCH_EVENT,
        "uievent" | "uievents" => &e::UI_EVENT,
        _ => {
            return Err(dom_error(
                vm,
                "NotSupportedError",
                "There is no such kind of event.",
            ))
        }
    };
    Ok(e::create_uninitialized(vm, i).into())
}
fn import_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 1)?;
    let (v, deep) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = conv::node(vm, v)?;
    let dom = &page(vm).dom;
    if dom.document(n).is_some() || dom.shadow(n).is_some() {
        return Err(dom_error(
            vm,
            "NotSupportedError",
            "This kind of node cannot be imported.",
        ));
    }
    let of_doc = page(vm).dom.registry_at(doc);
    let (deep, registry) = if deep.is_object() {
        let given = conv::member(vm, deep, "customElementRegistry")?;
        let registry = match given {
            Some(v) if v.is_null() => {
                return Err(vm.type_error("The value is not a CustomElementRegistry."))
            }
            Some(v) => crate::custom::registry_or_null(vm, v)?,
            None => of_doc,
        };
        let deep = !conv::member_bool(vm, deep, "selfOnly", false)?;
        if of_doc != registry && page(vm).dom.is_of_window(registry) {
            return Err(dom_error(
                vm,
                "NotSupportedError",
                "This registry belongs to another document.",
            ));
        }
        (deep, registry)
    } else {
        (vm.truthy(deep), of_doc)
    };
    let copy = page(vm).dom.clone_with(n, Some(doc), deep, registry);
    crate::html::cloned(vm, n, copy, deep)?;
    let v = wrap(vm, copy);
    crate::changes::settle(vm)?;
    Ok(v)
}
fn adopt_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let n = conv::node(vm, v)?;
    let dom = &page(vm).dom;
    if dom.document(n).is_some() {
        return Err(dom_error(
            vm,
            "NotSupportedError",
            "A document cannot be adopted.",
        ));
    }
    if dom.shadow(n).is_some() {
        return Err(dom_error(
            vm,
            "HierarchyRequestError",
            "A shadow root cannot be adopted.",
        ));
    }
    if let Some((owner, i)) = dom.attr_node_place(n) {
        page(vm).dom.remove_attr_at(owner, i);
    }
    page(vm).dom.adopt(n, doc);
    crate::changes::settle(vm)?;
    Ok(v)
}

// ---- Making documents ----

fn implementation(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_document(vm, c)?;
    let (Some(o), slot) = (c.this.as_object(), page(vm).slots.implementation) else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        let proto = crate::idl::install(vm, &IMPLEMENTATION);
        let i = vm.new_with(
            proto,
            Kind::Page {
                class: IMPL,
                id: doc.raw(),
            },
        );
        vm.root(i.into());
        crate::element::keep(vm, i, c.this);
        Ok(i.into())
    })
}
fn this_impl(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    match vm.page_thing(c.this) {
        Some((IMPL, id)) => Ok(NodeId::from_raw(id).expect("made from a document")),
        _ => illegal_this(vm),
    }
}
fn create_doctype(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = this_impl(vm, c)?;
    need(vm, c, 3)?;
    let mut parts = [Text::new(), Text::new(), Text::new()];
    for (i, p) in parts.iter_mut().enumerate() {
        let v = c.arg(vm, i);
        *p = conv::text(vm, v)?;
    }
    if parts[0]
        .to_str()
        .contains(['\t', '\n', '\x0C', '\r', ' ', '\0', '>'])
    {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This is not a valid doctype name.",
        ));
    }
    let n = page(vm).dom.make(Some(doc), Data::Doctype(Box::new(parts)));
    Ok(wrap(vm, n))
}
fn make_document(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Document requires 'new'"));
    }
    let proto = page(vm).proto_for(c, &DOCUMENT).resolve(vm)?;
    let n = page(vm).dom.make_document(blank_xml("about:blank"));
    let made = crate::page::wrap_with(vm, n, proto);
    if let Some(o) = made.as_object() {
        crate::location::on_made(vm, o);
    }
    Ok(made)
}
fn create_document(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_impl(vm, c)?;
    let implementation = c.this.as_object().unwrap_or(vm.global);
    need(vm, c, 2)?;
    let (ns, name, doctype) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let ns = conv::text_or_null(vm, ns)?;
    let name = conv::text_null_empty(vm, name)?.to_str();
    let doctype = conv::node_or_null(vm, doctype)?;
    if doctype.is_some_and(|n| !matches!(page(vm).dom.node(n).data, Data::Doctype(_))) {
        return Err(vm.type_error("The argument is not of type 'DocumentType'."));
    }
    let content_type = match ns.as_ref().map(Text::to_str).as_deref() {
        Some("http://www.w3.org/1999/xhtml") => "application/xhtml+xml",
        Some("http://www.w3.org/2000/svg") => "image/svg+xml",
        _ => "application/xml",
    };
    let root = if name.is_empty() {
        None
    } else {
        Some(split_name(vm, ns, &name, true)?)
    };
    let of = vm.realm_of(implementation);
    let dom = &mut page(vm).dom;
    let doc = dom.make_document(DocumentData {
        content_type: content_type.into(),
        ..blank_xml("about:blank")
    });
    if let Some(d) = dom.document_mut(doc) {
        d.realm = of;
    }
    if let Some(d) = doctype {
        dom.append(d, doc);
    }
    if let Some(name) = root {
        let e = dom.make_element(doc, name);
        dom.append(e, doc);
    }
    let v = wrap(vm, doc);
    crate::changes::settle(vm)?;
    Ok(v)
}
fn create_html_document(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_impl(vm, c)?;
    let implementation = c.this.as_object().unwrap_or(vm.global);
    let title = c.arg(vm, 0);
    let title = if title.is_undefined() {
        None
    } else {
        Some(conv::text(vm, title)?)
    };
    let of = vm.realm_of(implementation);
    let dom = &mut page(vm).dom;
    let doc = dom.make_document(blank_html("about:blank"));
    if let Some(d) = dom.document_mut(doc) {
        d.realm = of;
    }
    let name = [Text::from("html"), Text::new(), Text::new()];
    let doctype = dom.make(Some(doc), Data::Doctype(Box::new(name)));
    dom.append(doctype, doc);
    let [html, head, body] = ["html", "head", "body"].map(|n| dom.make_element(doc, html_name(n)));
    dom.append(html, doc);
    dom.append(head, html);
    if let Some(t) = title {
        let e = dom.make_element(doc, html_name("title"));
        dom.append(e, head);
        let t = dom.make_text(doc, t);
        dom.append(t, e);
    }
    dom.append(body, html);
    let v = wrap(vm, doc);
    crate::changes::settle(vm)?;
    Ok(v)
}
/// The object the page's scripts know as `document`.
pub fn object(vm: &mut Vm) -> Option<Obj> {
    let doc = page(vm).doc();
    wrap(vm, doc).as_object()
}
