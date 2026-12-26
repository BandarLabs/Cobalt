//! `DOMException`.

use crate::cloning::{copy_of, Cloner, Packed};
use crate::conv;
use crate::idl::{ro, Interface, INTERFACE};
use crate::page::page;
use kobo_dom::{DomError, DomResult, Text};
use kobo_js::data::{ErrorData, HostData, Kind};
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};
use std::any::Any;

struct Exception {
    name: Text,
    message: Text,
    /// How much there may be and how much was asked for, of a
    /// `QuotaExceededError`.
    quota: Option<[Option<f64>; 2]>,
}
impl HostData for Exception {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn headline(&self) -> Option<String> {
        let (name, message) = (self.name.to_str(), self.message.to_str());
        Some(if message.is_empty() {
            name
        } else {
            format!("{name}: {message}")
        })
    }
}

/// The names that have a number from the days before names.
const CODES: &[(&str, &str, u32)] = &[
    ("IndexSizeError", "INDEX_SIZE_ERR", 1),
    ("", "DOMSTRING_SIZE_ERR", 2),
    ("HierarchyRequestError", "HIERARCHY_REQUEST_ERR", 3),
    ("WrongDocumentError", "WRONG_DOCUMENT_ERR", 4),
    ("InvalidCharacterError", "INVALID_CHARACTER_ERR", 5),
    ("", "NO_DATA_ALLOWED_ERR", 6),
    (
        "NoModificationAllowedError",
        "NO_MODIFICATION_ALLOWED_ERR",
        7,
    ),
    ("NotFoundError", "NOT_FOUND_ERR", 8),
    ("NotSupportedError", "NOT_SUPPORTED_ERR", 9),
    ("InUseAttributeError", "INUSE_ATTRIBUTE_ERR", 10),
    ("InvalidStateError", "INVALID_STATE_ERR", 11),
    ("SyntaxError", "SYNTAX_ERR", 12),
    ("InvalidModificationError", "INVALID_MODIFICATION_ERR", 13),
    ("NamespaceError", "NAMESPACE_ERR", 14),
    ("InvalidAccessError", "INVALID_ACCESS_ERR", 15),
    ("", "VALIDATION_ERR", 16),
    ("TypeMismatchError", "TYPE_MISMATCH_ERR", 17),
    ("SecurityError", "SECURITY_ERR", 18),
    ("NetworkError", "NETWORK_ERR", 19),
    ("AbortError", "ABORT_ERR", 20),
    ("URLMismatchError", "URL_MISMATCH_ERR", 21),
    ("QuotaExceededError", "QUOTA_EXCEEDED_ERR", 22),
    ("TimeoutError", "TIMEOUT_ERR", 23),
    ("InvalidNodeTypeError", "INVALID_NODE_TYPE_ERR", 24),
    ("DataCloneError", "DATA_CLONE_ERR", 25),
];

pub static DOM_EXCEPTION: Interface = Interface {
    name: "DOMException",
    make: Some((0, construct)),
    attrs: &[ro("name", name), ro("message", message), ro("code", code)],
    setup: Some(setup),
    ..INTERFACE
};

pub static QUOTA_EXCEEDED: Interface = Interface {
    name: "QuotaExceededError",
    parent: Some(&DOM_EXCEPTION),
    make: Some((0, construct_quota)),
    attrs: &[ro("quota", quota).with(0), ro("requested", quota).with(1)],
    ..INTERFACE
};

fn setup(vm: &mut Vm, _: &'static Interface, proto: Obj, ctor: Obj) {
    let parent = vm.intr.error_proto;
    let _ = vm.set_proto(proto, Some(parent));
    for &(_, name, n) in CODES {
        for o in [proto, ctor] {
            vm.def_value(o, name, Value::from_u32(n), kobo_js::shape::attr::E);
        }
    }
}
fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("DOMException constructor: 'new' is required"));
    }
    let message = match c.arg(vm, 0) {
        v if v.is_undefined() => Text::new(),
        v => conv::text(vm, v)?,
    };
    let name = match c.arg(vm, 1) {
        v if v.is_undefined() => Text::from("Error"),
        v => conv::text(vm, v)?,
    };
    let proto = page(vm).proto_for(c, &DOM_EXCEPTION);
    let proto = proto.resolve(vm)?;
    Ok(new(vm, proto, name, message, None).into())
}
fn construct_quota(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("QuotaExceededError constructor: 'new' is required"));
    }
    let message = match c.arg(vm, 0) {
        v if v.is_undefined() => Text::new(),
        v => conv::text(vm, v)?,
    };
    let options = c.arg(vm, 1);
    let mut sizes = [None, None];
    for (size, name) in sizes.iter_mut().zip(["quota", "requested"]) {
        if let Some(v) = conv::member(vm, options, name)? {
            let n = vm.to_number(v)?;
            if !n.is_finite() {
                return Err(vm.type_error("The number is not finite."));
            }
            if n < 0.0 {
                return Err(vm.range_error("A size cannot be negative."));
            }
            *size = Some(n);
        }
    }
    if let [Some(quota), Some(requested)] = sizes {
        if requested < quota {
            return Err(vm.range_error("Less was asked for than there may be."));
        }
    }
    let proto = page(vm).proto_for(c, &QUOTA_EXCEEDED).resolve(vm)?;
    let name = "QuotaExceededError".into();
    Ok(new(vm, proto, name, message, Some(sizes)).into())
}
fn quota(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Exception>(c.this).and_then(|e| e.quota) {
        Some(sizes) => Ok(sizes[c.data as usize].map_or(Value::NULL, Value::num)),
        None => crate::idl::illegal_this(vm),
    }
}
fn new(vm: &mut Vm, proto: Obj, name: Text, message: Text, quota: Option<[Option<f64>; 2]>) -> Obj {
    let data = Exception {
        name,
        message,
        quota,
    };
    let o = vm.new_error_with(proto, Some(Box::new(data)));
    vm.root(o.into());
    o
}
fn name(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Exception>(c.this) {
        Some(e) => {
            let t = e.name.clone();
            Ok(conv::value(vm, &t))
        }
        None => crate::idl::illegal_this(vm),
    }
}
fn message(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Exception>(c.this) {
        Some(e) => {
            let t = e.message.clone();
            Ok(conv::value(vm, &t))
        }
        None => crate::idl::illegal_this(vm),
    }
}
fn code(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Exception>(c.this) {
        Some(e) => {
            let code = CODES
                .iter()
                .find(|x| !x.0.is_empty() && e.name.eq_str(x.0))
                .map_or(0, |x| x.2);
            Ok(Value::from_u32(code))
        }
        None => crate::idl::illegal_this(vm),
    }
}

type Copied = (Text, Text, Option<[Option<f64>; 2]>, ErrorData);
/// Copies one into a message and out again.
pub static CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let e = vm.host_data::<Exception>(o.into());
        let Some((name, message, quota)) = e.map(|e| (e.name.clone(), e.message.clone(), e.quota))
        else {
            return Ok(None);
        };
        let made = match &vm.heap.head(o).kind {
            Kind::Error(e) => copy_of(e),
            _ => ErrorData::default(),
        };
        let packed: Packed = std::rc::Rc::new((name, message, quota, made));
        Ok(Some(packed))
    },
    unpack: |vm, p| {
        let Some((name, message, quota, made)) = p.downcast_ref::<Copied>() else {
            return Ok(None);
        };
        let i = if quota.is_some() {
            &QUOTA_EXCEEDED
        } else {
            &DOM_EXCEPTION
        };
        let proto = crate::idl::install(vm, i);
        let o = new(vm, proto, name.clone(), message.clone(), *quota);
        if let Kind::Error(e) = &mut vm.heap.obj_mut(o).kind {
            let made = copy_of(made);
            (e.trace, e.place) = (made.trace, made.place);
        }
        Ok(Some(o.into()))
    },
};

/// Too much was asked for: thrown as a `QuotaExceededError`.
pub fn quota_error(vm: &mut Vm, message: &str, quota: f64, requested: f64) -> Throw {
    let proto = crate::idl::install(vm, &QUOTA_EXCEEDED);
    let sizes = [Some(quota), Some(requested)];
    let name = "QuotaExceededError".into();
    Throw(new(vm, proto, name, message.into(), Some(sizes)).into())
}
/// A `DOMException` object that is not thrown.
pub fn exception(vm: &mut Vm, name: &str, message: &str) -> Value {
    let (interface, quota) = if name == "QuotaExceededError" {
        (&QUOTA_EXCEEDED, Some([None, None]))
    } else {
        (&DOM_EXCEPTION, None)
    };
    let proto = crate::idl::install(vm, interface);
    new(vm, proto, name.into(), message.into(), quota).into()
}
/// The throw of a `DOMException`.
#[cold]
pub fn dom_error(vm: &mut Vm, name: &str, message: &str) -> Throw {
    vm.throw_here();
    Throw(exception(vm, name, message))
}
/// Turns what the tree refused into a throw.
pub fn check<T>(vm: &mut Vm, r: DomResult<T>) -> Res<T> {
    r.map_err(|DomError(name, message)| dom_error(vm, name, message))
}
