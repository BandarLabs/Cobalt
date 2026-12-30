//! Members that documents and some elements still have from the early days of
//! the web, and small ones that fit nowhere else.

use crate::conv;
use crate::document::DOCUMENT;
use crate::global::this_is;
use crate::html::{CANVAS, MAP, MARQUEE};
use crate::idl::{need, op, ro, rw, same, Attr, Interface, Method, INTERFACE};
use crate::lists::{collection, new_list, Query, Special};
use crate::page::{page, Page};
use kobo_dom::{local_name, ns, Dom, LocalName, NodeId, Text};
use kobo_js::heap::flag;
use kobo_js::{Call, Res, Value, Vm};
use std::rc::Rc;

/// `document.bgColor` and its like, with the attribute of `body` each is.
const COLOURS: [&str; 5] = ["text", "link", "vlink", "alink", "bgcolor"];

fn coloured(vm: &mut Vm, c: &Call) -> Res<(Option<NodeId>, LocalName)> {
    let doc = conv::this_document(vm, c)?;
    let dom = &page(vm).dom;
    let body = dom.root_child(doc, &local_name!("body"));
    Ok((body, LocalName::from(COLOURS[c.data as usize])))
}
fn colour(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (body, name) = coloured(vm, c)?;
    let t = body.and_then(|b| page(vm).dom.attr(b, &name).cloned());
    Ok(conv::value(vm, &t.unwrap_or_default()))
}
fn set_colour(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (body, name) = coloured(vm, c)?;
    let v = c.arg(vm, 0);
    let t = if v.is_null() {
        Text::new()
    } else {
        conv::text(vm, v)?
    };
    if let Some(b) = body {
        page(vm).dom.set_attr(b, name, t);
        crate::changes::settle(vm)?;
    }
    Ok(Value::UNDEFINED)
}
/// The `html` element, which `document.dir` speaks for.
fn html_of(vm: &mut Vm, c: &Call) -> Res<Option<NodeId>> {
    let doc = conv::this_document(vm, c)?;
    let dom = &page(vm).dom;
    let root = dom.document_element(doc);
    Ok(root.filter(|&r| dom.is_html(r, &local_name!("html"))))
}

static DOCUMENT_ATTRS: &[Attr] = &[
    rw(
        "dir",
        |vm, c| {
            let t = html_of(vm, c)?.and_then(|h| {
                let t = page(vm).dom.attr(h, &local_name!("dir"))?;
                let t = t.to_ascii_lower().to_str();
                matches!(&*t, "ltr" | "rtl" | "auto").then_some(t)
            });
            Ok(vm.new_str(&t.unwrap_or_default()))
        },
        |vm, c| {
            let h = html_of(vm, c)?;
            let v = c.arg(vm, 0);
            let t = conv::text(vm, v)?;
            if let Some(h) = h {
                page(vm).dom.set_attr(h, local_name!("dir"), t);
                crate::changes::settle(vm)?;
            }
            Ok(Value::UNDEFINED)
        },
    ),
    rw("fgColor", colour, set_colour).with(0),
    rw("linkColor", colour, set_colour).with(1),
    rw("vlinkColor", colour, set_colour).with(2),
    rw("alinkColor", colour, set_colour).with(3),
    rw("bgColor", colour, set_colour).with(4),
    ro("applets", |vm, c| {
        let doc = conv::this_document(vm, c)?;
        let slot = page(vm).slots.applets;
        let o = c.this.as_object().expect("a document");
        same(vm, o, slot, |vm| {
            Ok(collection(vm, Query::Below(doc, Rc::new(|_, _| false))))
        })
    }),
    ro("all", |vm, c| {
        let doc = conv::this_document(vm, c)?;
        let slot = page(vm).slots.all;
        let o = c.this.as_object().expect("a document");
        same(vm, o, slot, |vm| {
            let v = new_list(vm, &ALL, Query::Special(doc, &EVERYTHING));
            if let Some(o) = v.as_object() {
                // `if (document.all)` was how pages told browsers apart.
                vm.heap.obj_mut(o).flags |= flag::MASQUERADES;
            }
            Ok(v)
        })
    }),
];
fn nothing(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_document(vm, c)?;
    Ok(Value::UNDEFINED)
}
static DOCUMENT_METHODS: &[Method] = &[
    op("clear", 0, nothing),
    op("captureEvents", 0, nothing),
    op("releaseEvents", 0, nothing),
];

// ---- document.all ----

pub static ALL: Interface = Interface {
    name: "HTMLAllCollection",
    attrs: &[ro("length", |vm, c| {
        Ok(Value::from_usize(every(vm, c)?.1.len()))
    })],
    methods: &[
        op("item", 0, |vm, c| {
            let (doc, all) = every(vm, c)?;
            let v = c.arg(vm, 0);
            if c.argc == 0 || v.is_undefined() {
                return Ok(Value::NULL);
            }
            let key = vm.to_key(v)?;
            if let Some(i) = vm.array_index(key) {
                let n = all.get(i as usize).copied();
                return Ok(crate::page::wrap_or_null(vm, n));
            }
            let name = crate::lists::atom_text(vm, key);
            Ok(called(vm, doc, &name).unwrap_or(Value::NULL))
        }),
        op("namedItem", 1, |vm, c| {
            let (doc, _) = every(vm, c)?;
            need(vm, c, 1)?;
            let v = c.arg(vm, 0);
            let name = conv::text(vm, v)?;
            Ok(called(vm, doc, &name).unwrap_or(Value::NULL))
        }),
    ],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static EVERYTHING: Special = Special {
    items: |p, doc| {
        let dom = &p.dom;
        dom.descendants(doc)
            .filter(|&n| dom.is_element(n))
            .collect()
    },
    named: Some(called),
    set: None,
};
fn every(vm: &mut Vm, c: &Call) -> Res<(NodeId, Rc<Vec<NodeId>>)> {
    match (crate::lists::special_of(vm, c.this), vm.page_thing(c.this)) {
        (Some((doc, s)), Some((_, id))) if std::ptr::eq(s, &EVERYTHING) => {
            Ok((doc, crate::lists::items(page(vm), id)))
        }
        _ => crate::idl::illegal_this(vm),
    }
}
/// Whether `document.all` finds an element under a name.
fn goes_by(dom: &Dom, n: NodeId, name: &Text) -> bool {
    if dom.attr(n, &local_name!("id")) == Some(name) {
        return true;
    }
    dom.attr(n, &local_name!("name")) == Some(name)
        && dom.element(n).is_some_and(|e| {
            e.name.ns == ns!(html)
                && matches!(
                    &*e.name.local,
                    "a" | "button"
                        | "embed"
                        | "form"
                        | "frame"
                        | "frameset"
                        | "iframe"
                        | "img"
                        | "input"
                        | "map"
                        | "meta"
                        | "object"
                        | "select"
                        | "textarea"
                )
        })
}
fn called(vm: &mut Vm, doc: NodeId, name: &Text) -> Option<Value> {
    if name.is_empty() {
        return None;
    }
    let dom = &page(vm).dom;
    let found: Vec<NodeId> = dom
        .descendants(doc)
        .filter(|&n| goes_by(dom, n, name))
        .take(2)
        .collect();
    let first = *found.first()?;
    if found.len() == 1 {
        return Some(crate::page::wrap(vm, first));
    }
    let name = name.clone();
    let pick = Rc::new(move |d: &Dom, n: NodeId| goes_by(d, n, &name));
    Some(collection(vm, Query::Below(doc, pick)))
}

// ---- Elements ----

fn canvas(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    this_is(vm, c, &CANVAS)
}
static CANVAS_METHODS: &[Method] = &[
    op("getContext", 1, |vm, c| {
        canvas(vm, c)?;
        crate::canvas::context(vm, c)
    }),
    op("toDataURL", 0, |vm, c| {
        let n = canvas(vm, c)?;
        let (kind, quality) = (c.arg(vm, 0), c.arg(vm, 1));
        crate::canvas::address(vm, n, kind, quality)
    }),
    op("transferControlToOffscreen", 0, |vm, c| {
        canvas(vm, c)?;
        crate::canvas::offscreen::hand_over(vm, c.this)
    }),
    op("toBlob", 1, |vm, c| {
        let n = canvas(vm, c)?;
        need(vm, c, 1)?;
        let f = c.arg(vm, 0);
        if !vm.is_callable(f) {
            return Err(vm.type_error("The callback is not a function."));
        }
        // Made now, since more may be drawn before it is handed over.
        let (kind, quality) = (c.arg(vm, 1), c.arg(vm, 2));
        let file = match crate::canvas::file(vm, n, kind, quality)? {
            Some((f, kind)) => crate::blob::new_blob(vm, f, kind.into()).into(),
            None => Value::NULL,
        };
        let both = vm.new_array(vec![f, file]).into();
        crate::task::queue(
            vm,
            |vm, both| {
                let all = conv::sequence(vm, both)?;
                match vm.call(all[0], Value::UNDEFINED, &[all[1]]) {
                    Err(t) if !t.is_stopped() => crate::script::report_of(vm, all[0], t.value()),
                    r => r.map(|_| ()),
                }
            },
            both,
        );
        Ok(Value::UNDEFINED)
    }),
];
fn still(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_is(vm, c, &MARQUEE)?;
    Ok(Value::UNDEFINED)
}
/// How often a marquee goes round: without end, which is -1, unless it says a
/// number.
fn rounds(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &MARQUEE)?;
    let said = page(vm).dom.attr(n, &local_name!("loop"));
    let said = said.and_then(crate::focus::integer).filter(|&i| i >= 1);
    Ok(Value::num(f64::from(said.unwrap_or(-1))))
}
fn set_rounds(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &MARQUEE)?;
    let v = c.arg(vm, 0);
    let i = vm.to_int32(v)?;
    if i == 0 || i < -1 {
        return Err(crate::error::dom_error(
            vm,
            "IndexSizeError",
            "It cannot go round so often.",
        ));
    }
    page(vm)
        .dom
        .set_attr(n, local_name!("loop"), i.to_string().into());
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
static MAP_ATTRS: &[Attr] = &[ro("areas", |vm, c| {
    let n = this_is(vm, c, &MAP)?;
    let slot = page(vm).slots.areas;
    let o = c.this.as_object().expect("an element");
    same(vm, o, slot, |vm| {
        let pick = Rc::new(|d: &Dom, n: NodeId| d.is_html(n, &local_name!("area")));
        Ok(collection(vm, Query::Below(n, pick)))
    })
})];

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &DOCUMENT);
    crate::idl::members(vm, proto, DOCUMENT_ATTRS, DOCUMENT_METHODS);
    crate::idl::install(vm, &ALL);
    let proto = crate::idl::install(vm, &CANVAS);
    crate::idl::more_members(vm, proto, &[], CANVAS_METHODS);
    let proto = crate::idl::install(vm, &MAP);
    crate::idl::members(vm, proto, MAP_ATTRS, &[]);
    let proto = crate::idl::install(vm, &MARQUEE);
    let still = [op("start", 0, still), op("stop", 0, still)];
    crate::idl::members(vm, proto, &[rw("loop", rounds, set_rounds)], &still);
}

/// Whether a document is one the reader is looking at: that of the page or
/// one in a frame of it.
pub fn is_seen(p: &Page, doc: NodeId) -> bool {
    doc == p.main_doc() || crate::frame::frame_of(p, doc).is_some()
}
