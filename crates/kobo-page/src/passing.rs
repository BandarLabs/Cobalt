//! `document.startViewTransition`: a change of the page that is to be seen as
//! one picture passing into the next.
//!
//! Nothing passes on paper. The change is made and all that the page may wait
//! for has come at once, so that it goes on as if the pictures had passed.

use crate::conv;
use crate::idl::{illegal_this, members, new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, Part};
use crate::streams::{as_promise, call_for_promise, mark_handled, microtask, react};
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// The promises for the change, for the picture and for the end of it all.
struct Passing([Obj; 3], Value);
impl HostData for Passing {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.0.iter().for_each(|&o| m.object(o));
        m.value(self.1);
    }
}
static VIEW_TRANSITION: Interface = Interface {
    name: "ViewTransition",
    attrs: &[
        ro("updateCallbackDone", promise).with(0),
        ro("ready", promise).with(1),
        ro("finished", promise).with(2),
        ro("types", |vm, c| match vm.host_data::<Passing>(c.this) {
            Some(p) => Ok(p.1),
            None => illegal_this(vm),
        }),
    ],
    methods: &[op("skipTransition", 0, |vm, c| {
        match vm.host_data::<Passing>(c.this) {
            Some(_) => Ok(Value::UNDEFINED),
            None => illegal_this(vm),
        }
    })],
    ..INTERFACE
};
fn promise(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Passing>(c.this) {
        Some(p) => Ok(p.0[c.data as usize].into()),
        None => illegal_this(vm),
    }
}
/// The one that has not come to its end.
#[derive(Default)]
struct Now(Option<Obj>);
impl Part for Now {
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

fn start(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_document(vm, c)?;
    let given = c.arg(vm, 0);
    let mut types = Vec::new();
    let update = if vm.is_callable(given) || given.is_nullish() {
        given
    } else {
        if let Some(list) = conv::member(vm, given, "types")? {
            if !list.is_nullish() {
                types = conv::sequence(vm, list)?;
            }
        }
        conv::member(vm, given, "update")?.unwrap_or(Value::NULL)
    };
    if !update.is_nullish() {
        conv::callback(vm, update)?;
    }
    vm.root(update);
    let types = vm.new_array(types);
    vm.root(types.into());
    let set = vm.intern("Set");
    let types = match vm.get(vm.global, set) {
        Ok(set) => match set.as_object() {
            Some(set) => vm.construct(set, &[types.into()], set)?,
            None => types.into(),
        },
        Err(_) => types.into(),
    };
    vm.root(types);
    let all = std::array::from_fn(|i| {
        let p = vm.new_promise();
        vm.root(p.into());
        // What goes wrong is told once, by the promise for the change itself.
        if i > 0 {
            mark_handled(vm, p);
        }
        p
    });
    let t = new_object(vm, &VIEW_TRANSITION, Passing(all, types));
    page(vm).part::<Now>().0 = Some(t);
    // The page finishes what it is about first, as it would if a picture had
    // to be made of what is seen now.
    microtask(vm, change, t.into(), update);
    Ok(t.into())
}
fn promises(vm: &mut Vm, t: Value) -> Option<[Obj; 3]> {
    vm.host_data::<Passing>(t).map(|p| p.0)
}
fn change(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (t, update) = (vm.captured(c, 0), c.arg(vm, 0));
    let done = match update.is_nullish() {
        true => as_promise(vm, Ok(Value::UNDEFINED))?,
        false => call_for_promise(vm, update, Value::UNDEFINED, &[])?,
    };
    react(vm, done, Some(changed), Some(failed), t);
    Ok(Value::UNDEFINED)
}
fn changed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = vm.captured(c, 0);
    for p in promises(vm, t).into_iter().flatten() {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
    end(vm, t);
    Ok(Value::UNDEFINED)
}
fn failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (t, why) = (vm.captured(c, 0), c.arg(vm, 0));
    for p in promises(vm, t).into_iter().flatten() {
        vm.reject_promise(p, why);
    }
    end(vm, t);
    Ok(Value::UNDEFINED)
}
fn end(vm: &mut Vm, t: Value) {
    let now = page(vm).part::<Now>();
    if now.0.map(Value::from) == Some(t) {
        now.0 = None;
    }
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &VIEW_TRANSITION);
    let doc = crate::idl::install(vm, &crate::document::DOCUMENT);
    let now = ro("activeViewTransition", |vm, c| {
        conv::this_document(vm, c)?;
        Ok(page(vm).part::<Now>().0.map_or(Value::NULL, Into::into))
    });
    members(vm, doc, &[now], &[op("startViewTransition", 0, start)]);
}
