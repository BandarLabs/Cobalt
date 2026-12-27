//! Trusted types: text that a page has looked at before it becomes HTML or a
//! script. A policy is a page's own function for that, and what comes out says
//! of which kind it is. Whoever takes HTML or a script here takes text and
//! these alike, so a page that uses them works, and one that asks its server
//! to allow nothing else is not held to that.

use crate::conv;
use crate::idl::{
    illegal_this, members, need, new_object, op, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::page::{page, Part};
use kobo_dom::Text;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// What has been looked at.
struct Seen(u32, Text);
crate::idl::plain_data!(Seen);
/// The name of a policy and its three functions.
struct Policy(Text, [Option<Value>; 3]);
impl HostData for Policy {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.1.iter().flatten().for_each(|v| m.value(*v));
    }
}
#[derive(Default)]
struct Usual(Option<Obj>);
impl Part for Usual {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(o) = self.0 {
            m.object(o);
        }
    }
}

macro_rules! seen {
    ($($id:ident $name:literal $n:literal)*) => {$(
        static $id: Interface = Interface {
            name: $name,
            methods: &[op("toString", 0, text).with($n), op("toJSON", 0, text).with($n)],
            ..INTERFACE
        };
    )*};
}
seen! {
    TRUSTED_HTML "TrustedHTML" 0
    TRUSTED_SCRIPT "TrustedScript" 1
    TRUSTED_SCRIPT_URL "TrustedScriptURL" 2
}
static KINDS: [&Interface; 3] = [&TRUSTED_HTML, &TRUSTED_SCRIPT, &TRUSTED_SCRIPT_URL];
fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Seen>(c.this) {
        Some(s) if s.0 == c.data => {
            let t = s.1.clone();
            Ok(conv::value(vm, &t))
        }
        _ => illegal_this(vm),
    }
}

static POLICY: Interface = Interface {
    name: "TrustedTypePolicy",
    attrs: &[ro("name", |vm, c| match vm.host_data::<Policy>(c.this) {
        Some(p) => {
            let t = p.0.clone();
            Ok(conv::value(vm, &t))
        }
        None => illegal_this(vm),
    })],
    methods: &[
        op("createHTML", 1, create).with(0),
        op("createScript", 1, create).with(1),
        op("createScriptURL", 1, create).with(2),
    ],
    ..INTERFACE
};
const MAKERS: [&str; 3] = ["createHTML", "createScript", "createScriptURL"];
fn create(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(p) = vm.host_data::<Policy>(c.this) else {
        return illegal_this(vm);
    };
    let make = p.1[c.data as usize];
    need(vm, c, 1)?;
    let Some(make) = make else {
        let name = MAKERS[c.data as usize];
        return Err(vm.type_error(&format!("The policy has no function {name}.")));
    };
    let mut args = c.args(vm);
    let first = conv::text(vm, args[0])?;
    args[0] = conv::value(vm, &first);
    vm.root(args[0]);
    let made = vm.call(make, Value::NULL, &args)?;
    vm.root(made);
    let t = match made.is_nullish() {
        true => Text::new(),
        false => conv::text(vm, made)?,
    };
    let kind = KINDS[c.data as usize];
    Ok(new_object(vm, kind, Seen(c.data, t)).into())
}

static FACTORY: Interface = Interface {
    name: "TrustedTypePolicyFactory",
    attrs: &[
        ro("emptyHTML", |vm, c| {
            this_single(vm, c, &FACTORY)?;
            Ok(new_object(vm, &TRUSTED_HTML, Seen(0, Text::new())).into())
        }),
        ro("emptyScript", |vm, c| {
            this_single(vm, c, &FACTORY)?;
            Ok(new_object(vm, &TRUSTED_SCRIPT, Seen(1, Text::new())).into())
        }),
        ro("defaultPolicy", |vm, c| {
            this_single(vm, c, &FACTORY)?;
            Ok(page(vm).part::<Usual>().0.map_or(Value::NULL, Into::into))
        }),
    ],
    methods: &[
        op("createPolicy", 1, |vm, c| {
            this_single(vm, c, &FACTORY)?;
            need(vm, c, 1)?;
            let (name, options) = (c.arg(vm, 0), c.arg(vm, 1));
            let name = conv::text(vm, name)?;
            let mut all = [None; 3];
            for (f, member) in all.iter_mut().zip(MAKERS) {
                if let Some(v) = conv::member(vm, options, member)? {
                    *f = Some(conv::callback(vm, v)?);
                }
            }
            let is_usual = name.to_str() == "default";
            if is_usual && page(vm).part::<Usual>().0.is_some() {
                return Err(vm.type_error("There is a default policy already."));
            }
            let p = new_object(vm, &POLICY, Policy(name, all));
            if is_usual {
                page(vm).part::<Usual>().0 = Some(p);
            }
            Ok(p.into())
        }),
        op("isHTML", 1, is_seen).with(0),
        op("isScript", 1, is_seen).with(1),
        op("isScriptURL", 1, is_seen).with(2),
        op("getAttributeType", 2, |vm, c| {
            let (tag, name) = names(vm, c)?;
            Ok(match (&*tag, &*name) {
                ("iframe", "srcdoc") => vm.new_str("TrustedHTML"),
                ("script", "src") => vm.new_str("TrustedScriptURL"),
                (_, n) if n.starts_with("on") && n.len() > 2 => vm.new_str("TrustedScript"),
                _ => Value::NULL,
            })
        }),
        op("getPropertyType", 2, |vm, c| {
            let (tag, name) = names(vm, c)?;
            Ok(match (&*tag, &*name) {
                (_, "innerhtml" | "outerhtml") | ("iframe", "srcdoc") => vm.new_str("TrustedHTML"),
                ("script", "src") => vm.new_str("TrustedScriptURL"),
                ("script", "text" | "textcontent" | "innertext") => vm.new_str("TrustedScript"),
                _ => Value::NULL,
            })
        }),
    ],
    ..INTERFACE
};
fn names(vm: &mut Vm, c: &Call) -> Res<(String, String)> {
    this_single(vm, c, &FACTORY)?;
    need(vm, c, 2)?;
    let (tag, name) = (c.arg(vm, 0), c.arg(vm, 1));
    let tag = conv::text(vm, tag)?.to_str().to_ascii_lowercase();
    let name = conv::text(vm, name)?.to_str().to_ascii_lowercase();
    Ok((tag, name))
}
fn is_seen(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &FACTORY)?;
    let v = c.arg(vm, 0);
    let is = vm.host_data::<Seen>(v).is_some_and(|s| s.0 == c.data);
    Ok(Value::bool(is))
}

pub fn install(vm: &mut Vm) {
    for i in KINDS.into_iter().chain([&POLICY, &FACTORY]) {
        crate::idl::install(vm, i);
    }
    let g = vm.global;
    let types = ro("trustedTypes", |vm, _| Ok(the_one(vm, &FACTORY).into()));
    members(vm, g, &[types], &[]);
}
