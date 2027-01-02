//! The keys of a database: what a script may use as one, their order, and the
//! paths that lead to one inside of a value.

use crate::cloning::bytes::{In, Out};
use crate::error::dom_error;
use crate::{conv, streams};
use kobo_dom::Text;
use kobo_js::data::Kind;
use kobo_js::{Obj, Res, Value, Vm};
use std::cmp::Ordering;

#[derive(Clone, Debug)]
pub enum Key {
    Number(f64),
    Date(f64),
    Text(Text),
    Bytes(Vec<u8>),
    List(Vec<Key>),
}
impl Key {
    fn rank(&self) -> u8 {
        match self {
            Key::Number(_) => 0,
            Key::Date(_) => 1,
            Key::Text(_) => 2,
            Key::Bytes(_) => 3,
            Key::List(_) => 4,
        }
    }
    pub fn weigh(&self) -> usize {
        match self {
            Key::Number(_) | Key::Date(_) => 32,
            Key::Text(t) => 32 + t.bytes(),
            Key::Bytes(b) => 32 + b.len(),
            Key::List(l) => 32 + l.iter().map(Key::weigh).sum::<usize>(),
        }
    }
    pub fn value(&self, vm: &mut Vm) -> Value {
        let v = match self {
            Key::Number(n) => Value::num(*n),
            Key::Date(t) => {
                let proto = vm.intr.date_proto;
                vm.new_with(proto, Kind::date(*t)).into()
            }
            Key::Text(t) => conv::value(vm, t),
            Key::Bytes(b) => vm.new_buffer(b.clone()).into(),
            Key::List(l) => {
                let all = l.iter().map(|k| k.value(vm)).collect();
                vm.new_array(all).into()
            }
        };
        vm.root(v)
    }
    pub fn write(&self, o: &mut Out) {
        o.byte(self.rank());
        match self {
            Key::Number(n) | Key::Date(n) => o.number(*n),
            Key::Text(t) => o.text(t),
            Key::Bytes(b) => o.bytes(b),
            Key::List(l) => {
                o.count(l.len());
                l.iter().for_each(|k| k.write(o));
            }
        }
    }
    pub fn read(i: &mut In) -> Option<Key> {
        Key::read_in(i, 0)
    }
    fn read_in(i: &mut In, depth: usize) -> Option<Key> {
        let number = |i: &mut In| i.number().filter(|n| !n.is_nan());
        Some(match i.byte()? {
            0 => Key::Number(number(i)?),
            1 => Key::Date(number(i)?),
            2 => Key::Text(i.text()?),
            3 => Key::Bytes(i.bytes()?.to_vec()),
            4 if depth < DEPTH => Key::List(i.list(|i| Key::read_in(i, depth + 1))?),
            _ => return None,
        })
    }
}
impl Ord for Key {
    fn cmp(&self, other: &Key) -> Ordering {
        match (self, other) {
            // There is no key that is not a number, and 0 is the same as -0.
            (Key::Number(a), Key::Number(b)) | (Key::Date(a), Key::Date(b)) => {
                a.partial_cmp(b).unwrap_or(Ordering::Equal)
            }
            (Key::Text(Text::Latin1(a)), Key::Text(Text::Latin1(b))) => a.cmp(b),
            (Key::Text(a), Key::Text(b)) => a.units().cmp(b.units()),
            (Key::Bytes(a), Key::Bytes(b)) => a.cmp(b),
            (Key::List(a), Key::List(b)) => a.cmp(b),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Key) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Key {}

/// Lists in lists go no deeper than this.
const DEPTH: usize = 200;

/// The key a value stands for, or `None` when it cannot be one.
pub fn of_value(vm: &mut Vm, v: Value) -> Res<Option<Key>> {
    convert(vm, v, &mut Vec::new(), false)
}
/// The same for an index that has an entry for each thing in a list: those
/// that cannot be keys are left out.
pub fn several(vm: &mut Vm, v: Value) -> Res<Vec<Key>> {
    let mut all = match convert(vm, v, &mut Vec::new(), true)? {
        Some(Key::List(l)) if vm.is_array(v)? => l,
        Some(k) => vec![k],
        None => Vec::new(),
    };
    all.sort();
    all.dedup();
    Ok(all)
}
fn convert(vm: &mut Vm, v: Value, seen: &mut Vec<Obj>, loose: bool) -> Res<Option<Key>> {
    if let Some(n) = v.as_num() {
        return Ok((!n.is_nan()).then_some(Key::Number(n)));
    }
    if v.is_string() {
        return Ok(Some(Key::Text(conv::text(vm, v)?)));
    }
    let Some(o) = v.as_object() else {
        return Ok(None);
    };
    if let Kind::Date(t) = vm.heap.obj(o).kind {
        let t = t.0;
        return Ok((!t.is_nan()).then_some(Key::Date(t)));
    }
    // Its bytes are copied here and now, so it does not matter who else can
    // write to them later.
    let bytes = match crate::isolation::is_shared(vm, v) {
        true => vm.buffer_bytes(o).map(<[u8]>::to_vec),
        false => streams::buffer::source(vm, v)?,
    };
    if let Some(b) = bytes {
        let buffer = streams::buffer::view(vm, v).map_or(o, |w| w.buffer);
        let gone = streams::buffer::is_detached(vm, buffer);
        return Ok((!gone).then_some(Key::Bytes(b)));
    }
    if !matches!(vm.heap.obj(o).kind, Kind::Array(_)) || seen.contains(&o) || seen.len() >= DEPTH {
        return Ok(None);
    }
    seen.push(o);
    let n = vm.length_of(o)?;
    let mut all = Vec::new();
    let mut i = 0.0;
    while i < n {
        vm.tick()?;
        let at = vm.to_key(Value::num(i))?;
        i += 1.0;
        let there = vm.has_own(o, at)?;
        let entry = match there {
            true => {
                let v = vm.get(o, at)?;
                vm.root(v);
                convert(vm, v, seen, false)?
            }
            false => None,
        };
        match entry {
            Some(k) => all.push(k),
            None if loose => {}
            None => return Ok(None),
        }
    }
    seen.pop();
    Ok(Some(Key::List(all)))
}
/// The key of an argument that has to be one.
pub fn need(vm: &mut Vm, v: Value) -> Res<Key> {
    match of_value(vm, v)? {
        Some(k) => Ok(k),
        None => Err(not_a_key(vm)),
    }
}
pub fn not_a_key(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(vm, "DataError", "The value cannot be a key.")
}

/// Where a key is in a value.
#[derive(Clone, Debug, PartialEq)]
pub enum Path {
    One(Text),
    Several(Vec<Text>),
}
impl Path {
    /// `None` when the text is no path. An array gives a path of several.
    pub fn of_value(vm: &mut Vm, v: Value) -> Res<Option<Path>> {
        let path = if v.is_object() && vm.is_array(v)? {
            let mut all = Vec::new();
            conv::each(vm, v, |vm, v| {
                all.push(conv::text(vm, v)?);
                Ok(())
            })?;
            Path::Several(all)
        } else {
            Path::One(conv::text(vm, v)?)
        };
        let sound = match &path {
            Path::One(t) => is_path(t),
            Path::Several(all) => !all.is_empty() && all.iter().all(is_path),
        };
        Ok(sound.then_some(path))
    }
    pub fn value(&self, vm: &mut Vm) -> Value {
        match self {
            Path::One(t) => conv::value(vm, t),
            Path::Several(all) => {
                let all = all
                    .iter()
                    .map(|t| {
                        let v = conv::value(vm, t);
                        vm.root(v)
                    })
                    .collect();
                vm.new_array(all).into()
            }
        }
    }
    /// The key it leads to: `None` when nothing is there, and `Some(None)` when
    /// that cannot be a key.
    pub fn key_in(&self, vm: &mut Vm, v: Value) -> Res<Option<Option<Key>>> {
        match self.find(vm, v)? {
            Some(v) => of_value(vm, v).map(Some),
            None => Ok(None),
        }
    }
    pub fn find(&self, vm: &mut Vm, v: Value) -> Res<Option<Value>> {
        match self {
            Path::One(t) => follow(vm, v, t),
            Path::Several(all) => {
                let mut out = Vec::new();
                for t in all {
                    match follow(vm, v, t)? {
                        Some(v) => out.push(v),
                        None => return Ok(None),
                    }
                }
                let list = vm.new_array(out).into();
                Ok(Some(vm.root(list)))
            }
        }
    }
    /// Whether a key that the store makes up can be put there.
    pub fn takes_key(&self, vm: &mut Vm, v: Value) -> Res<bool> {
        let Path::One(path) = self else {
            return Ok(false);
        };
        let path = path.to_str();
        let mut at = v;
        for name in path.split('.') {
            let Some(o) = at.as_object() else {
                return Ok(false);
            };
            let key = vm.intern(name);
            if !vm.has_own(o, key)? {
                return Ok(true);
            }
            at = vm.get(o, key)?;
            vm.root(at);
        }
        // Something is there that is no key, or this would not be asked.
        Ok(true)
    }
    pub fn put_key(&self, vm: &mut Vm, v: Value, k: &Key) -> Res<()> {
        let Path::One(path) = self else {
            return Ok(());
        };
        let path = path.to_str();
        let names: Vec<&str> = path.split('.').collect();
        let mut at = v;
        for (i, name) in names.iter().enumerate() {
            let Some(o) = at.as_object() else {
                return Ok(());
            };
            let key = vm.intern(name);
            if i + 1 == names.len() {
                let k = k.value(vm);
                vm.create_data(o, key, k)?;
            } else if vm.has_own(o, key)? {
                at = vm.get(o, key)?;
                vm.root(at);
            } else {
                at = vm.new_object().into();
                vm.root(at);
                vm.create_data(o, key, at)?;
            }
        }
        Ok(())
    }
    pub fn write(&self, o: &mut Out) {
        match self {
            Path::One(t) => {
                o.byte(1);
                o.text(t);
            }
            Path::Several(all) => {
                o.byte(2);
                o.count(all.len());
                all.iter().for_each(|t| o.text(t));
            }
        }
    }
    pub fn read(i: &mut In) -> Option<Path> {
        match i.byte()? {
            1 => Some(Path::One(i.text()?)),
            2 => Some(Path::Several(i.list(In::text)?)),
            _ => None,
        }
    }
}
/// Names with dots between them, or nothing at all.
fn is_path(t: &Text) -> bool {
    let s = t.to_str();
    let begins = |c: char| c == '$' || c == '_' || c.is_alphabetic();
    let goes_on = |c: char| begins(c) || c.is_alphanumeric() || "\u{200c}\u{200d}".contains(c);
    s.is_empty()
        || s.split('.').all(|name| {
            let mut all = name.chars();
            all.next().is_some_and(begins) && all.all(goes_on)
        })
}
fn follow(vm: &mut Vm, v: Value, path: &Text) -> Res<Option<Value>> {
    if path.is_empty() {
        return Ok(Some(v));
    }
    let mut at = v;
    for name in path.to_str().split('.') {
        if at.is_string() && name == "length" {
            at = Value::from_usize(conv::text(vm, at)?.len());
            continue;
        }
        let Some(o) = at.as_object() else {
            return Ok(None);
        };
        if let Some(b) = crate::blob::contents(vm, at) {
            let found = match (name, &b.file) {
                ("size", _) => Some(Value::from_usize(b.data.len())),
                ("type", _) => Some(vm.new_str(&b.kind)),
                ("name", Some((name, _))) => Some(conv::value(vm, name)),
                ("lastModified", Some((_, time))) => Some(Value::num(*time)),
                _ => None,
            };
            match found {
                Some(v) => at = vm.root(v),
                None => return Ok(None),
            }
            continue;
        }
        let key = vm.intern(name);
        if !vm.has_own(o, key)? {
            return Ok(None);
        }
        at = vm.get(o, key)?;
        vm.root(at);
        if at.is_undefined() {
            return Ok(None);
        }
    }
    Ok(Some(at))
}

/// The keys from one to another. `true` leaves the end itself out.
#[derive(Clone, Debug, Default)]
pub struct Range {
    pub lower: Option<(Key, bool)>,
    pub upper: Option<(Key, bool)>,
}
impl Range {
    pub fn only(k: Key) -> Range {
        Range {
            lower: Some((k.clone(), false)),
            upper: Some((k, false)),
        }
    }
    pub fn holds(&self, k: &Key) -> bool {
        !self.is_before(k) && !self.is_after(k)
    }
    /// Whether a key comes before all of them.
    pub fn is_before(&self, k: &Key) -> bool {
        match &self.lower {
            Some((l, open)) => k < l || (*open && k == l),
            None => false,
        }
    }
    pub fn is_after(&self, k: &Key) -> bool {
        match &self.upper {
            Some((u, open)) => k > u || (*open && k == u),
            None => false,
        }
    }
}
