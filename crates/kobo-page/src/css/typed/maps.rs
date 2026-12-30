//! `StylePropertyMap`: the declarations of an element, a rule or a computed
//! style, by the name of the property.

use super::amount::Num;
use super::{is_list, is_open, objects, property, raw, read, text_of};
use crate::conv;
use crate::css::decl::Block;
use crate::css::grammar::{is_wide, resolve_math};
use crate::css::objects::Thing;
use crate::css::props::{self, Prop};
use crate::css::rules::Rule;
use crate::css::style::{change, computed, computed_names, names, text_of as written};
use crate::css::value::single;
use crate::css::{cascade, compute};
use crate::idl::{illegal_this, need, new_object, op, ro, same, Interface, INTERFACE};
use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

static READ_ONLY: Interface = Interface {
    name: "StylePropertyMapReadOnly",
    attrs: &[ro("size", |vm, c| {
        let of = this(vm, c)?;
        Ok(Value::from_usize(all_names(vm, &of)?.len()))
    })],
    methods: &[
        op("get", 1, |vm, c| {
            let all = values(vm, c)?;
            Ok(all.first().copied().unwrap_or(Value::UNDEFINED))
        }),
        op("getAll", 1, |vm, c| {
            let all = values(vm, c)?;
            Ok(vm.new_array(all).into())
        }),
        op("has", 1, |vm, c| {
            let of = this(vm, c)?;
            need(vm, c, 1)?;
            let name = c.arg(vm, 0);
            let (name, _) = property(vm, name)?;
            Ok(Value::bool(text(vm, &of, &name)?.is_some()))
        }),
    ],
    later: Some(|vm, i, proto| {
        crate::pairs::install(vm, i, proto, |vm, over, at| {
            let Some(m) = vm.host_data::<Map>(over) else {
                return illegal_this(vm);
            };
            let of = m.of.clone();
            if at == usize::MAX {
                return Ok(None);
            }
            let Some(name) = all_names(vm, &of)?.get(at).cloned() else {
                return Ok(None);
            };
            let text = text(vm, &of, &name)?.unwrap_or_default();
            let all = parts(vm, &of, props::find(&name), &name, &text)?;
            let all = vm.new_array(all).into();
            vm.root(all);
            Ok(Some((vm.new_str(&name), all)))
        });
    }),
    ..INTERFACE
};
pub static STYLE_MAP: Interface = Interface {
    name: "StylePropertyMap",
    parent: Some(&READ_ONLY),
    methods: &[
        op("set", 1, |vm, c| {
            let of = this(vm, c)?;
            need(vm, c, 1)?;
            let name = c.arg(vm, 0);
            let (name, p) = property(vm, name)?;
            let given = given(vm, c, &name, p)?;
            let Some(text) = joined(&given, p) else {
                return refused(vm, &name);
            };
            put(vm, &of, &name, &text)
        }),
        op("append", 1, append),
        op("delete", 1, |vm, c| {
            let of = this(vm, c)?;
            need(vm, c, 1)?;
            let name = c.arg(vm, 0);
            let (name, _) = property(vm, name)?;
            change(vm, &of, |b| b.remove(&name))?;
            Ok(Value::UNDEFINED)
        }),
        op("clear", 0, |vm, c| {
            let of = this(vm, c)?;
            change(vm, &of, |b| {
                let any = !b.list.is_empty();
                b.list.clear();
                any
            })?;
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
struct Map {
    of: Thing,
    /// What it is asked for on, which has to live as long.
    owner: Value,
}
impl HostData for Map {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.owner);
    }
}

pub fn install(vm: &mut Vm) {
    let map = ro("attributeStyleMap", |vm, c| {
        let n = conv::this_element(vm, c)?;
        let slot = page(vm).slots.style_map;
        kept(vm, c, slot, &STYLE_MAP, Thing::Inline(n))
    });
    for name in ["HTMLElement", "SVGElement", "MathMLElement"] {
        if let Some(proto) = page(vm).proto_named(name) {
            crate::idl::members(vm, proto, &[map], &[]);
        }
    }
    let computed = op("computedStyleMap", 0, |vm, c| {
        let n = conv::this_element(vm, c)?;
        let slot = page(vm).slots.computed_map;
        kept(vm, c, slot, &READ_ONLY, Thing::Computed(n, Some(0)))
    });
    if let Some(proto) = page(vm).proto_named("Element") {
        crate::idl::members(vm, proto, &[], &[computed]);
    }
}
/// `rule.styleMap`
pub fn of_rule(vm: &mut Vm, c: &Call, r: Rc<Rule>) -> Res<Value> {
    let slot = page(vm).slots.style_map;
    kept(vm, c, slot, &STYLE_MAP, Thing::Style(r))
}
fn kept(
    vm: &mut Vm,
    c: &Call,
    slot: kobo_js::atom::Atom,
    i: &'static Interface,
    of: Thing,
) -> Res<Value> {
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let owner = c.this;
    same(vm, o, slot, |vm| {
        Ok(new_object(vm, i, Map { of, owner }).into())
    })
}
fn this(vm: &mut Vm, c: &Call) -> Res<Thing> {
    match vm.host_data::<Map>(c.this) {
        Some(m) => Ok(m.of.clone()),
        None => illegal_this(vm),
    }
}

// ---- Reading ----

fn styled(vm: &mut Vm, n: NodeId) -> Res<bool> {
    use crate::layout::{wait_for, What};
    wait_for(vm, What::Styles)?;
    if cascade::hangs_on_boxes(vm, n) {
        wait_for(vm, What::Boxes)?;
    }
    Ok(cascade::is_styled(vm, n))
}
/// A computed value. Scripts that ask for one as text are told something else
/// for a few properties, as they always were.
fn worked_out(vm: &mut Vm, k: cascade::Key, name: &str) -> Option<String> {
    let text = by_itself(vm, k, name)?;
    // `auto` stays what it is, but for a box that has got another place.
    let is_far = text.contains("anchor")
        || crate::boxes::anchors::is_about(name)
            && &*cascade::named(vm, k, "position-try-fallbacks") != "none";
    let told = is_far
        .then(|| {
            let told = crate::css::style::placed(vm, k, name, &text);
            told.or_else(|| {
                let said = crate::boxes::anchors::size_said(page(vm), k.0, name)?;
                Some(resolve_math(&said, &cascade::base(vm, k).env))
            })
        })
        .flatten();
    Some(told.unwrap_or(text))
}
fn by_itself(vm: &mut Vm, k: cascade::Key, name: &str) -> Option<String> {
    let Some(Prop::Long(i)) = props::find(name) else {
        return computed(vm, k, name);
    };
    let is_line = compute::is_line_width(name);
    if !(is_line || props::long(i).colored() || name.starts_with("min-"))
        && !matches!(name, "transform" | "line-height" | "animation-duration")
    {
        return computed(vm, k, name);
    }
    let given = cascade::given(vm, k, i);
    let env = cascade::base(vm, k).env;
    match name {
        _ if is_line => return Some(compute::line_width(&given, 1.0, &env)),
        "transform" => return Some(resolve_math(&given, &env)),
        "line-height" => {
            let given = resolve_math(&given, &env);
            if single(&given).is_some_and(|n| n.1.is_empty()) {
                return Some(given);
            }
        }
        "color" => {}
        "animation-duration" if given.contains("auto") => return Some(given.to_string()),
        _ if matches!(&*given, "auto" | "currentcolor") => return Some(given.to_string()),
        _ => {}
    }
    computed(vm, k, name)
}
/// The value as text, `None` where there is none.
fn text(vm: &mut Vm, of: &Thing, name: &str) -> Res<Option<String>> {
    if let Thing::Computed(n, _) = *of {
        return Ok(match styled(vm, n)? {
            true => worked_out(vm, (n, 0), name),
            false => None,
        });
    }
    let v = written(vm, of, name);
    Ok(Some(v).filter(|v| !v.is_empty()))
}
fn all_names(vm: &mut Vm, of: &Thing) -> Res<Vec<Rc<str>>> {
    if let Thing::Computed(n, _) = *of {
        return Ok(match styled(vm, n)? {
            true => computed_names(vm, (n, 0)),
            false => Vec::new(),
        });
    }
    Ok(names(vm, of))
}
fn values(vm: &mut Vm, c: &Call) -> Res<Vec<Value>> {
    let of = this(vm, c)?;
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let (name, p) = property(vm, name)?;
    match text(vm, &of, &name)? {
        Some(t) => parts(vm, &of, p, &name, &t),
        None => Ok(Vec::new()),
    }
}
fn parts(vm: &mut Vm, of: &Thing, p: Option<Prop>, name: &str, text: &str) -> Res<Vec<Value>> {
    // Once worked out these are always for four sides, though one number may
    // say it for all.
    let sides = name.starts_with("border-image-") && name != "border-image-source";
    if sides && matches!(of, Thing::Computed(..)) {
        return Ok(vec![raw(vm, name, text)]);
    }
    if let (Thing::Computed(n, _), None) = (of, p) {
        if let Some((all, is)) = cascade::custom_items(vm, (*n, 0), name, text) {
            let mut out = Vec::new();
            for t in all {
                let v = super::typed_object(vm, name, &t, is)?;
                out.push(vm.root(v));
            }
            return Ok(out);
        }
    }
    if matches!(name, "background-size" | "mask-size") {
        // One number is the width, and that the height follows is only said in
        // text.
        let all = super::super::decl::commas(text).into_iter();
        let all = all.map(|t| t.strip_suffix(" auto").unwrap_or(t));
        let short = all.collect::<Vec<_>>().join(", ");
        return objects(vm, p, name, &short);
    }
    objects(vm, p, name, text)
}

// ---- Writing ----

fn refused<T>(vm: &mut Vm, name: &str) -> Res<T> {
    Err(vm.type_error(&format!("The property '{name}' does not take this value.")))
}
/// The arguments after the name as text, all of which the property takes.
fn given(vm: &mut Vm, c: &Call, name: &str, p: Option<Prop>) -> Res<Vec<String>> {
    let mut out = Vec::new();
    for i in 1..c.argc {
        let v = c.arg(vm, i);
        let text = match text_of(vm, v) {
            Some(s) => {
                let s = s?;
                let elsewhere = s.property.as_ref().is_some_and(|p| p != name);
                // What the page names itself has no shape, and takes only
                // what has none either.
                if elsewhere || p.is_none() && !s.is_open {
                    return refused(vm, name);
                }
                match (&s.number, p) {
                    (Some(n), Some(p)) => fitting(n, p),
                    _ => Some(s.text),
                }
            }
            None => Some(conv::usv(vm, v)?.to_str()),
        };
        let text = text.filter(|t| read(p, name, t).is_some());
        let Some(text) = text else {
            return refused(vm, name);
        };
        out.push(text);
    }
    Ok(out)
}
/// How a number is written for a property: one that is out of its range only
/// goes as a sum. `None` if the property wants numbers of another kind.
fn fitting(n: &Num, p: Prop) -> Option<String> {
    // What stands for several properties takes no single number, and neither
    // does a place where numbers are lines.
    if matches!(p, Prop::Short(_)) || super::is_named(props::name(p)) {
        return None;
    }
    let takes = |t: &str| crate::css::decl::parse(p, t).is_some();
    let text = n.write();
    let sum = format!("calc({text})");
    match n {
        // A bare zero would do for a length, though it is none.
        Num::Unit(0.0, "number") if !takes("1") && !takes("calc(1)") => None,
        Num::Unit(_, u) if !takes(&text) => (*u != "fr" && takes(&sum)).then_some(sum),
        _ => Some(text),
    }
}
/// Several values as one, for a property that is a list.
fn joined(all: &[String], p: Option<Prop>) -> Option<String> {
    match all {
        [] => None,
        [one] => Some(one.clone()),
        _ => {
            let alone = |t: &String| is_open(t) || is_wide(t.trim());
            let fits = p.is_some_and(is_list) && !all.iter().any(alone);
            fits.then(|| all.join(", "))
        }
    }
}
fn put(vm: &mut Vm, of: &Thing, name: &str, text: &str) -> Res<Value> {
    change(vm, of, |b: &mut Block| {
        let important = b.important(name);
        b.set(name, text, important)
    })?;
    Ok(Value::UNDEFINED)
}
fn append(vm: &mut Vm, c: &Call) -> Res<Value> {
    let of = this(vm, c)?;
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let (name, p) = property(vm, name)?;
    if !p.is_some_and(is_list) {
        return Err(vm.type_error(&format!("The property '{name}' is no list.")));
    }
    let mut all = given(vm, c, &name, p)?;
    if all.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    if let Some(t) = text(vm, &of, &name)? {
        all.insert(0, t);
    }
    if let [one] = &all[..] {
        if is_open(one) || is_wide(one) {
            return refused(vm, &name);
        }
    }
    match joined(&all, p) {
        Some(t) => put(vm, &of, &name, &t),
        None => refused(vm, &name),
    }
}
