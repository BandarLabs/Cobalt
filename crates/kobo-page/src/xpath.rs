//! `document.evaluate`, `XPathExpression` and `XPathResult`.

use crate::conv;
use crate::error::dom_error;
use crate::idl::{need, op, ro, Interface, Method, INTERFACE};
use crate::page::{page, wrap, wrap_or_null};
use kobo_dom::xpath::{Answer, Place, XPath, XPathError};
use kobo_dom::{Data, Namespace, NodeId, Text};
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

struct Expression {
    read: Rc<XPath>,
    spaces: Rc<Vec<Namespace>>,
}
struct Outcome {
    kind: u16,
    answer: Answer,
    /// The next node an iterator gives.
    at: usize,
    /// The tree as it was then. An iterator is of no use after a change.
    version: u64,
}
macro_rules! host {
    ($name:ty) => {
        impl HostData for $name {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }
    };
}
host!(Expression);
host!(Outcome);
struct Evaluator;
host!(Evaluator);

const ANY: u16 = 0;
const NUMBER: u16 = 1;
const STRING: u16 = 2;
const BOOLEAN: u16 = 3;
const UNORDERED_ITERATOR: u16 = 4;
const ORDERED_ITERATOR: u16 = 5;
const UNORDERED_SNAPSHOT: u16 = 6;
const ORDERED_SNAPSHOT: u16 = 7;
const ANY_NODE: u16 = 8;
const FIRST_NODE: u16 = 9;

pub static RESULT: Interface = Interface {
    name: "XPathResult",
    consts: &[
        ("ANY_TYPE", ANY as u32),
        ("NUMBER_TYPE", NUMBER as u32),
        ("STRING_TYPE", STRING as u32),
        ("BOOLEAN_TYPE", BOOLEAN as u32),
        ("UNORDERED_NODE_ITERATOR_TYPE", UNORDERED_ITERATOR as u32),
        ("ORDERED_NODE_ITERATOR_TYPE", ORDERED_ITERATOR as u32),
        ("UNORDERED_NODE_SNAPSHOT_TYPE", UNORDERED_SNAPSHOT as u32),
        ("ORDERED_NODE_SNAPSHOT_TYPE", ORDERED_SNAPSHOT as u32),
        ("ANY_UNORDERED_NODE_TYPE", ANY_NODE as u32),
        ("FIRST_ORDERED_NODE_TYPE", FIRST_NODE as u32),
    ],
    attrs: &[
        ro("resultType", info).with(0),
        ro("numberValue", info).with(1),
        ro("stringValue", info).with(2),
        ro("booleanValue", info).with(3),
        ro("singleNodeValue", info).with(4),
        ro("invalidIteratorState", info).with(5),
        ro("snapshotLength", info).with(6),
    ],
    methods: &[
        op("iterateNext", 0, iterate),
        op("snapshotItem", 1, snapshot_item),
    ],
    ..INTERFACE
};
pub static EXPRESSION: Interface = Interface {
    name: "XPathExpression",
    methods: &[op("evaluate", 1, evaluate_again)],
    ..INTERFACE
};
/// What documents and evaluators can do.
static BASE: &[Method] = &[
    op("createExpression", 1, create),
    op("createNSResolver", 1, |vm, c| {
        this_evaluator(vm, c)?;
        need(vm, c, 1)?;
        let n = c.arg(vm, 0);
        conv::node(vm, n)?;
        Ok(n)
    }),
    op("evaluate", 2, evaluate),
];
pub static EVALUATOR: Interface = Interface {
    name: "XPathEvaluator",
    make: Some((0, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor XPathEvaluator requires 'new'"));
        }
        let proto = page(vm).proto_for(c, &EVALUATOR).resolve(vm)?;
        Ok(vm.new_with(proto, Kind::host(Evaluator)).into())
    })),
    methods: BASE,
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&RESULT, &EXPRESSION, &EVALUATOR] {
        crate::idl::install(vm, i);
    }
    let document = crate::idl::install(vm, &crate::document::DOCUMENT);
    crate::idl::members(vm, document, &[], BASE);
}

fn this_evaluator(vm: &mut Vm, c: &Call) -> Res<()> {
    if vm.host_data::<Evaluator>(c.this).is_none() {
        conv::this_document(vm, c)?;
    }
    Ok(())
}
fn failed<T>(vm: &mut Vm, e: XPathError) -> Res<T> {
    Err(match e {
        XPathError::Syntax => dom_error(vm, "SyntaxError", "This is not a valid XPath expression."),
        XPathError::Type => vm.type_error("The expression does not give nodes."),
        XPathError::TooLong => dom_error(vm, "OperationError", "The expression takes too long."),
    })
}

/// Reads an expression and finds out what its prefixes stand for.
fn read(vm: &mut Vm, source: Value, resolver: Value) -> Res<Expression> {
    let source = conv::text(vm, source)?.to_str();
    if !resolver.is_nullish() && !resolver.is_object() {
        return Err(vm.type_error("The resolver is not an object."));
    }
    let read = match XPath::parse(&source) {
        Ok(x) => x,
        Err(e) => return failed(vm, e),
    };
    let mut spaces = Vec::new();
    for prefix in &read.prefixes {
        let found = resolve(vm, resolver, prefix)?.filter(|ns| !ns.is_empty());
        let Some(ns) = found else {
            let message = format!("The prefix '{prefix}' stands for nothing.");
            return Err(dom_error(vm, "NamespaceError", &message));
        };
        spaces.push(Namespace::from(ns.to_str()));
    }
    Ok(Expression {
        read: Rc::new(read),
        spaces: Rc::new(spaces),
    })
}
fn resolve(vm: &mut Vm, resolver: Value, prefix: &str) -> Res<Option<Text>> {
    if resolver.is_nullish() {
        return Ok(None);
    }
    let prefix = conv::str(vm, prefix);
    vm.root(prefix);
    let found = if vm.is_callable(resolver) {
        vm.call(resolver, Value::UNDEFINED, &[prefix])?
    } else {
        let key = vm.intern("lookupNamespaceURI");
        let f = vm.get_v(resolver, key)?;
        vm.root(f);
        if !vm.is_callable(f) {
            return Err(vm.type_error("The resolver has no method 'lookupNamespaceURI'."));
        }
        vm.call(f, resolver, &[prefix])?
    };
    vm.root(found);
    conv::text_or_null(vm, found)
}

fn create(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_evaluator(vm, c)?;
    need(vm, c, 1)?;
    let (source, resolver) = (c.arg(vm, 0), c.arg(vm, 1));
    let e = read(vm, source, resolver)?;
    let proto = crate::idl::install(vm, &EXPRESSION);
    Ok(vm.new_with(proto, Kind::host(e)).into())
}
fn evaluate(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_evaluator(vm, c)?;
    need(vm, c, 2)?;
    let a: Vec<Value> = (0..5).map(|i| c.arg(vm, i)).collect();
    let node = conv::node(vm, a[1])?;
    let kind = conv::unsigned_short(vm, a[3])?;
    let e = read(vm, a[0], a[2])?;
    outcome(vm, &e, node, kind, a[4])
}
fn evaluate_again(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = match vm.host_data::<Expression>(c.this) {
        Some(e) => Expression {
            read: e.read.clone(),
            spaces: e.spaces.clone(),
        },
        None => return crate::idl::illegal_this(vm),
    };
    need(vm, c, 1)?;
    let (node, kind, old) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let node = conv::node(vm, node)?;
    let kind = conv::unsigned_short(vm, kind)?;
    outcome(vm, &e, node, kind, old)
}
fn outcome(vm: &mut Vm, e: &Expression, node: NodeId, kind: u16, old: Value) -> Res<Value> {
    if !old.is_nullish() && vm.host_data::<Outcome>(old).is_none() {
        return Err(vm.type_error("The argument is not of type 'XPathResult'."));
    }
    let dom = &page(vm).dom;
    if matches!(dom.node(node).data, Data::Doctype(_) | Data::Fragment(_)) {
        let message = "XPath knows no such nodes.";
        return Err(dom_error(vm, "NotSupportedError", message));
    }
    let answer = dom.xpath(&e.read, &e.spaces, node);
    vm.heap.worked_long();
    let dom = &page(vm).dom;
    let answer = match answer {
        Ok(a) => a,
        Err(e) => return failed(vm, e),
    };
    let (kind, answer) = match (kind, answer) {
        (ANY, a) => {
            let own = match a {
                Answer::Nodes(_) => UNORDERED_ITERATOR,
                Answer::Number(_) => NUMBER,
                Answer::Text(_) => STRING,
                Answer::Bool(_) => BOOLEAN,
            };
            (own, a)
        }
        (NUMBER, a) => (kind, Answer::Number(a.number(dom))),
        (STRING, a) => (kind, Answer::Text(a.text(dom))),
        (BOOLEAN, a) => (kind, Answer::Bool(a.truth())),
        (UNORDERED_ITERATOR..=FIRST_NODE, a @ Answer::Nodes(_)) => (kind, a),
        (UNORDERED_ITERATOR..=FIRST_NODE, _) => return failed(vm, XPathError::Type),
        _ => {
            let message = "There is no result of this type.";
            return Err(dom_error(vm, "NotSupportedError", message));
        }
    };
    let nodes = match &answer {
        Answer::Nodes(n) if kind >= ANY_NODE => n.iter().take(1).map(|p| p.0).collect(),
        Answer::Nodes(n) => n.iter().map(|p| p.0).collect(),
        _ => Vec::new(),
    };
    let version = dom.version;
    let answer = as_nodes(vm, answer);
    let proto = crate::idl::install(vm, &RESULT);
    let o = vm.new_with(
        proto,
        Kind::host(Outcome {
            kind,
            answer,
            at: 0,
            version,
        }),
    );
    page(vm).hold(o, move |held| held.extend(&nodes));
    Ok(o.into())
}
/// Puts `Attr` nodes for attributes: those numbers are only good until the
/// next change.
fn as_nodes(vm: &mut Vm, answer: Answer) -> Answer {
    let dom = &mut page(vm).dom;
    match answer {
        Answer::Nodes(places) => Answer::Nodes(
            places
                .into_iter()
                .map(|(n, attr)| match attr {
                    0 => (n, 0),
                    i => (dom.attr_node(n, i as usize - 1), 0),
                })
                .collect(),
        ),
        other => other,
    }
}

// ---- Results ----

fn this_outcome<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Outcome> {
    if vm.host_data::<Outcome>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Outcome>(c.this).expect("just found"))
}
fn wrong_kind<T>(vm: &mut Vm) -> Res<T> {
    Err(vm.type_error("The result is of another type."))
}
fn info(vm: &mut Vm, c: &Call) -> Res<Value> {
    let version = page(vm).dom.version;
    let r = this_outcome(vm, c)?;
    let changed = r.version != version;
    Ok(match (c.data, r.kind, &r.answer) {
        (0, kind, _) => Value::from_u32(kind.into()),
        (1, _, Answer::Number(n)) => Value::num(*n),
        (2, _, Answer::Text(t)) => {
            let t = t.clone();
            conv::str(vm, &t)
        }
        (3, _, Answer::Bool(b)) => Value::bool(*b),
        (4, ANY_NODE | FIRST_NODE, Answer::Nodes(n)) => {
            let first = n.first().map(|p| p.0);
            wrap_or_null(vm, first)
        }
        (5, kind, _) => {
            Value::bool(changed && matches!(kind, UNORDERED_ITERATOR | ORDERED_ITERATOR))
        }
        (6, UNORDERED_SNAPSHOT | ORDERED_SNAPSHOT, Answer::Nodes(n)) => Value::from_usize(n.len()),
        _ => return wrong_kind(vm),
    })
}
fn iterate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let version = page(vm).dom.version;
    let r = this_outcome(vm, c)?;
    let (UNORDERED_ITERATOR | ORDERED_ITERATOR, Answer::Nodes(nodes)) = (r.kind, &r.answer) else {
        return wrong_kind(vm);
    };
    if r.version != version {
        let message = "The document has changed since the result was made.";
        return Err(dom_error(vm, "InvalidStateError", message));
    }
    let next: Option<&Place> = nodes.get(r.at);
    let next = next.map(|p| p.0);
    r.at += 1;
    Ok(next.map_or(Value::NULL, |n| wrap(vm, n)))
}
fn snapshot_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_outcome(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = conv::unsigned_long(vm, i)? as usize;
    let r = this_outcome(vm, c)?;
    let (UNORDERED_SNAPSHOT | ORDERED_SNAPSHOT, Answer::Nodes(nodes)) = (r.kind, &r.answer) else {
        return wrong_kind(vm);
    };
    let found = nodes.get(i).map(|p| p.0);
    Ok(wrap_or_null(vm, found))
}
