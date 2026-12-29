//! Keyframes as a script gives them: a list with an object for each, or one
//! object with a list of values for each property.
//!
//! A script can tell in which order it is asked for what, as any member may be
//! a function in disguise. So first comes all that is said of the keyframe as
//! a whole, then the properties by their names, and only then is any of it
//! looked at for what it means.

use super::{easing_read, offset_named, spread, told};
use crate::conv;
use crate::css::decl::{Block, Holds};
use crate::css::moving::Joins;
use crate::css::props::{self, Prop};
use crate::css::style::sheet_name;
use crate::css::typed;
use crate::timelines::Place;
use kobo_js::atom::{sym, Atom};
use kobo_js::{Obj, Res, Value, Vm};

/// Where a keyframe says it is.
#[derive(Clone)]
enum Offset {
    Open,
    At(f64),
    /// A place on a timeline that it names in place of a number.
    On(Place),
}
/// One keyframe: its place, how it goes on, how it joins what is under it, and
/// the properties with their values, by the names that scripts have for them.
struct Given {
    offset: Offset,
    easing: String,
    /// `None` for as its effect does.
    joins: Option<Joins>,
    says: Vec<(String, String)>,
}
/// What is said of keyframes as a whole, one for each of them.
struct Whole {
    joins: Vec<Option<Joins>>,
    easings: Vec<String>,
    offsets: Vec<Offset>,
}

/// The name in style sheets of a property that a script can have moved. How
/// something moves does not move itself, nor does what decides which way the
/// other values are meant.
pub(super) fn moved_name(name: &str) -> Option<String> {
    if name == "float" || name == "offset" {
        return None;
    }
    if name == "cssOffset" {
        return Some(name[3..].to_ascii_lowercase());
    }
    let name = sheet_name(name)?;
    let is_still = matches!(
        &*name,
        "contain"
            | "direction"
            | "text-combine-upright"
            | "text-orientation"
            | "unicode-bidi"
            | "will-change"
            | "writing-mode"
            | "animation"
            | "transition"
    );
    let is_still = is_still || name.starts_with("animation-") || name.starts_with("transition-");
    (!is_still).then_some(name)
}

/// The keyframes as a list of objects that have all there is to say of each.
pub(super) fn read(vm: &mut Vm, v: Value) -> Res<Value> {
    let Some(o) = v.as_object() else {
        if v.is_nullish() {
            return Ok(vm.new_array(Vec::new()).into());
        }
        return Err(vm.type_error("Keyframes are objects."));
    };
    let many = vm.get(o, sym::ITERATOR)?;
    // Ways to go on that no keyframe uses are to be some all the same.
    let mut unused: Vec<String> = Vec::new();
    let mut all = if many.is_nullish() {
        by_property(vm, o, &mut unused)?
    } else if vm.is_callable(many) {
        one_by_one(vm, v)?
    } else {
        return Err(vm.type_error("This is no list of keyframes."));
    };
    let mut furthest = f64::NEG_INFINITY;
    for g in &all {
        if let Offset::At(at) = g.offset {
            if at < furthest {
                return Err(vm.type_error("Keyframes are not in the order of their places."));
            }
            furthest = at;
        }
    }
    for g in &mut all {
        if matches!(g.offset, Offset::At(at) if !(0.0..=1.0).contains(&at)) {
            return Err(vm.type_error("Keyframes are between 0 and 1."));
        }
        g.says = g.says.drain(..).filter_map(understood).collect();
        g.easing = easing_read(vm, &g.easing)?;
    }
    for easing in &unused {
        easing_read(vm, easing)?;
    }
    as_objects(vm, all)
}
/// Leaves out a value that a property does not take, and spells the others as
/// styles do.
fn understood((name, v): (String, String)) -> Option<(String, String)> {
    let of_sheet = moved_name(&name)?;
    let mut b = Block::new(Holds::Keyframe);
    if !b.set(&of_sheet, &v, false) {
        return None;
    }
    Some((name, b.value(&of_sheet)))
}
fn one_by_one(vm: &mut Vm, v: Value) -> Res<Vec<Given>> {
    let mut all = Vec::new();
    conv::each(vm, v, |vm, v| {
        if v.as_object().is_none() && !v.is_nullish() {
            return Err(vm.type_error("Keyframes are objects."));
        }
        let mut whole = whole(vm, v, false)?;
        let mut says = Vec::new();
        if let Some(o) = v.as_object() {
            for (name, key) in names(vm, o)? {
                let v = vm.get(o, key)?;
                vm.root(v);
                let v = vm.to_text(v)?.to_string();
                says.push((name, v));
            }
        }
        all.push(Given {
            offset: whole.offsets.pop().unwrap_or(Offset::Open),
            easing: whole.easings.pop().unwrap_or_else(|| "linear".into()),
            joins: whole.joins.pop().flatten(),
            says,
        });
        Ok(())
    })?;
    Ok(all)
}
fn by_property(vm: &mut Vm, o: Obj, unused: &mut Vec<String>) -> Res<Vec<Given>> {
    let whole = whole(vm, o.into(), true)?;
    // Where each value is. Those of a property are spread evenly.
    let mut placed: Vec<(f64, String, String)> = Vec::new();
    for (name, key) in names(vm, o)? {
        let v = vm.get(o, key)?;
        vm.root(v);
        let mut values = Vec::new();
        if is_list(vm, v)? {
            conv::each(vm, v, |vm, v| {
                values.push(vm.to_text(v)?.to_string());
                Ok(())
            })?;
        } else {
            values.push(vm.to_text(v)?.to_string());
        }
        let last = values.len().saturating_sub(1) as f64;
        for (i, v) in values.into_iter().enumerate() {
            let at = if last == 0.0 { 1.0 } else { i as f64 / last };
            placed.push((at, name.clone(), v));
        }
    }
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut all: Vec<Given> = Vec::new();
    let mut before = f64::NAN;
    for (at, name, v) in placed {
        if at != before {
            let i = all.len();
            let nth = |n: usize| i % n.max(1);
            let easing = whole.easings.get(nth(whole.easings.len()));
            let joins = whole.joins.get(nth(whole.joins.len()));
            all.push(Given {
                offset: whole.offsets.get(i).cloned().unwrap_or(Offset::Open),
                easing: easing.cloned().unwrap_or_else(|| "linear".into()),
                joins: joins.copied().flatten(),
                says: Vec::new(),
            });
            before = at;
        }
        if let Some(one) = all.last_mut() {
            one.says.push((name, v));
        }
    }
    unused.extend(whole.easings.into_iter().skip(all.len()));
    Ok(all)
}
/// Whether a value is a list and not one thing. What the typed values of styles
/// are made of can be gone through too.
fn is_list(vm: &mut Vm, v: Value) -> Res<bool> {
    let Some(o) = v.as_object() else {
        return Ok(false);
    };
    if typed::said(vm, v).is_some() {
        return Ok(false);
    }
    Ok(!vm.get(o, sym::ITERATOR)?.is_nullish())
}
fn whole(vm: &mut Vm, v: Value, takes_lists: bool) -> Res<Whole> {
    Ok(Whole {
        joins: listed(vm, v, "composite", takes_lists, |vm, v| {
            let t = vm.to_text(v)?.to_string();
            match Joins::read(&t) {
                None if t != "auto" => Err(vm.type_error("Keyframes replace, add or accumulate.")),
                joins => Ok(joins),
            }
        })?,
        easings: listed(vm, v, "easing", takes_lists, |vm, v| {
            Ok(vm.to_text(v)?.to_string())
        })?,
        offsets: listed(vm, v, "offset", takes_lists, |vm, v| {
            if v.is_nullish() {
                return Ok(Offset::Open);
            }
            if v.as_num().is_some() {
                return Ok(Offset::At(conv::double(vm, v)?));
            }
            Ok(match offset_named(vm, v)? {
                Some(p) if p.on.is_some() => Offset::On(p),
                Some(p) => {
                    let share = typed::share(&p.far, false);
                    share.map_or(Offset::Open, |n| Offset::At(n / 100.0))
                }
                None => Offset::Open,
            })
        })?,
    })
}
fn listed<T>(
    vm: &mut Vm,
    v: Value,
    name: &str,
    takes_lists: bool,
    mut one: impl FnMut(&mut Vm, Value) -> Res<T>,
) -> Res<Vec<T>> {
    let Some(v) = conv::member(vm, v, name)? else {
        return Ok(Vec::new());
    };
    vm.root(v);
    if !takes_lists || !is_list(vm, v)? {
        return Ok(vec![one(vm, v)?]);
    }
    let mut out = Vec::new();
    conv::each(vm, v, |vm, v| {
        out.push(one(vm, v)?);
        Ok(())
    })?;
    Ok(out)
}
/// The properties that an object itself speaks of, sorted by their names.
/// Nothing else in it is asked for, as others may have names of their own there.
fn names(vm: &mut Vm, o: Obj) -> Res<Vec<(String, Atom)>> {
    let mut all = Vec::new();
    for key in vm.own_keys(o)? {
        let name = vm.atom_value(key);
        if !name.is_string() {
            continue;
        }
        let name = vm.heap.atoms.text(key).to_string();
        if moved_name(&name).is_none() {
            continue;
        }
        if vm.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
            all.push((name, key));
        }
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(all)
}
fn as_objects(vm: &mut Vm, all: Vec<Given>) -> Res<Value> {
    let numbers = all.iter().filter_map(|g| match g.offset {
        Offset::On(_) => None,
        Offset::At(at) => Some(Some(at)),
        Offset::Open => Some(None),
    });
    let mut places = spread(&numbers.collect::<Vec<_>>()).into_iter();
    let mut out: Vec<Value> = Vec::with_capacity(all.len());
    for one in all {
        let mut place = || places.next().map_or(Value::NULL, Value::num);
        let (said, at) = match &one.offset {
            Offset::On(p) => (told(vm, p)?, Value::NULL),
            Offset::At(at) => (Value::num(*at), place()),
            Offset::Open => (Value::NULL, place()),
        };
        let easing = vm.new_str(&one.easing);
        vm.root(easing);
        let joins = vm.new_str(one.joins.map_or("auto", Joins::name));
        vm.root(joins);
        let first = [
            ("offset", said),
            ("computedOffset", at),
            ("easing", easing),
            ("composite", joins),
        ];
        let o = conv::dict(vm, &first);
        vm.root(o.into());
        for (name, v) in &one.says {
            let v = vm.new_str(v);
            vm.def_value(o, name, v, kobo_js::shape::attr::ALL);
        }
        out.push(o.into());
    }
    Ok(vm.new_array(out).into())
}

/// The declarations of a keyframe as one text, in which what comes later has
/// more to say: a longhand more than a shorthand, one of few longhands more
/// than one of many, and a side of the page more than one of the text.
pub(super) fn in_order(mut says: Vec<(String, String)>) -> String {
    says.sort_by_cached_key(|(name, _)| {
        let (many, is_physical) = match props::find(name) {
            _ if name.starts_with("--") => (1, true),
            Some(Prop::Short(s)) => (props::longs_of(s).len(), false),
            Some(Prop::Long(i)) => (1, props::group(i).is_none() || !goes_by_text(name)),
            None => (1, true),
        };
        let first = std::cmp::Reverse(name.clone());
        (std::cmp::Reverse(many), is_physical, first)
    });
    let mut out = String::new();
    for (name, v) in says {
        // One value may not begin another declaration.
        if !v.contains([';', '{', '}']) {
            out.push_str(&format!("{name}:{v};"));
        }
    }
    out
}
/// Whether a side or a size is meant as the text runs.
fn goes_by_text(name: &str) -> bool {
    name.split('-').any(|w| w == "inline" || w == "block")
}
