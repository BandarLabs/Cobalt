//! `localStorage` and `sessionStorage`.

use crate::conv;
use crate::error::dom_error;
use crate::event::{Target, QUIET, STORAGE_EVENT};
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::lists::{atom_of, atom_text};
use crate::page::{page, Part};
use crate::shell::shell;
use kobo_dom::NodeId;
use kobo_dom::Text;
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::vm::HostClass;
use kobo_js::vm::Prop;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

/// How much an origin may keep in one area, in units of text.
pub const QUOTA: usize = 5 << 20;

const LOCAL: usize = 0;
const SESSION: usize = 1;

/// What one origin keeps, for all its windows in the page.
#[derive(Clone, Default)]
struct Area {
    origin: String,
    session: bool,
    /// Whose session it is: that of the page, or of a window of its own.
    window: Option<NodeId>,
    /// Each value with a number that says when its key was first put in.
    items: HashMap<Text, (u64, Text)>,
    last: u64,
    used: usize,
    /// The keys in order, until one comes or goes.
    order: Option<Vec<Text>>,
}
impl Area {
    fn keys(&mut self) -> &[Text] {
        self.order.get_or_insert_with(|| {
            let mut all: Vec<_> = self.items.iter().map(|(k, v)| (v.0, k)).collect();
            all.sort_unstable_by_key(|x| x.0);
            all.into_iter().map(|x| x.1.clone()).collect()
        })
    }
    /// Whether it is no more than an origin may keep.
    fn fits(&self, key: &Text, value: &Text) -> bool {
        let was = self.items.get(key).map_or(0, |v| key.len() + v.1.len());
        self.used - was + key.len() + value.len() <= QUOTA
    }
    /// What was there before, or an error when it is too much.
    fn put(&mut self, key: &Text, value: Text) -> Result<Option<Text>, ()> {
        let old = self.items.get(key);
        let was = old.map_or(0, |v| key.len() + v.1.len());
        if !self.fits(key, &value) {
            return Err(());
        }
        self.used = self.used - was + key.len() + value.len();
        if let Some(old) = self.items.get_mut(key) {
            return Ok(Some(std::mem::replace(&mut old.1, value)));
        }
        self.last += 1;
        self.items.insert(key.clone(), (self.last, value));
        self.order = None;
        Ok(None)
    }
    fn remove(&mut self, key: &Text) -> Option<Text> {
        let (_, old) = self.items.remove(key)?;
        self.used -= key.len() + old.len();
        self.order = None;
        Some(old)
    }
    fn clear(&mut self) {
        self.items.clear();
        self.used = 0;
        self.order = None;
    }
}
#[derive(Default)]
struct Areas(Vec<Area>);
impl Part for Areas {
    fn weigh(&self) -> usize {
        self.0
            .iter()
            .map(|a| a.used * 2 + a.items.len() * 150)
            .sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// `localStorage` and `sessionStorage` of a window, once it has asked.
#[derive(Default)]
struct Opened([Option<(Obj, usize)>; 2]);
impl Part for Opened {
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
        self.0.iter().flatten().for_each(|o| m.object(o.0));
    }
}

pub static STORAGE: Interface = Interface {
    name: "Storage",
    attrs: &[ro("length", |vm, c| {
        Ok(Value::from_usize(this(vm, c)?.0.items.len()))
    })],
    methods: &[
        op("key", 1, |vm, c| {
            this(vm, c)?;
            need(vm, c, 1)?;
            let i = c.arg(vm, 0);
            let i = conv::unsigned_long(vm, i)?;
            let key = this(vm, c)?.0.keys().get(i as usize).cloned();
            Ok(conv::value_or_null(vm, key.as_ref()))
        }),
        op("getItem", 1, |vm, c| {
            let key = key(vm, c)?;
            let v = this(vm, c)?.0.items.get(&key).map(|v| v.1.clone());
            Ok(conv::value_or_null(vm, v.as_ref()))
        }),
        op("setItem", 2, |vm, c| {
            let which = this(vm, c)?.1;
            need(vm, c, 2)?;
            let key = c.arg(vm, 0);
            let key = conv::text(vm, key)?;
            let v = c.arg(vm, 1);
            let v = conv::text(vm, v)?;
            put(vm, which, &key, v)?;
            Ok(Value::UNDEFINED)
        }),
        op("removeItem", 1, |vm, c| {
            let key = key(vm, c)?;
            let which = this(vm, c)?.1;
            remove(vm, which, &key);
            Ok(Value::UNDEFINED)
        }),
        op("clear", 0, |vm, c| {
            let (a, which) = this(vm, c)?;
            if !a.items.is_empty() {
                a.clear();
                let (origin, session) = (a.origin.clone(), a.session);
                shell(vm).store(session, &origin, None, None);
                tell_others(vm, which, None, None, None);
            }
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};

fn area(vm: &mut Vm, at: usize) -> &mut Area {
    &mut page(vm).part::<Areas>().0[at]
}
fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<(&'a mut Area, usize)> {
    let class = page(vm).claim_class("storage");
    let which = match c.this.as_object().map(|o| &vm.heap.head(o).kind) {
        Some(&Kind::Page { class: c, id }) if c == class => id as usize,
        _ => return illegal_this(vm),
    };
    Ok((area(vm, which), which))
}
fn key(vm: &mut Vm, c: &Call) -> Res<Text> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let key = c.arg(vm, 0);
    conv::text(vm, key)
}
fn put(vm: &mut Vm, which: usize, key: &Text, value: Text) -> Res<()> {
    page(vm).charge(150 + (key.len() + value.len()) * 2);
    let a = area(vm, which);
    // The sessions of other windows are not the program's to keep. What is there
    // already needs no room.
    let is_known = a.items.get(key).is_some_and(|v| v.1 == value);
    if a.window.is_none() && !is_known && a.fits(key, &value) {
        let (origin, session) = (a.origin.clone(), a.session);
        if !shell(vm).has_room(session, &origin, key, &value) {
            return full(vm);
        }
    }
    let a = area(vm, which);
    match a.put(key, value.clone()) {
        Ok(Some(old)) if old == value => Ok(()),
        Ok(old) => {
            let (origin, session) = (a.origin.clone(), a.session);
            // The sessions of other windows end with them.
            if a.window.is_none() {
                shell(vm).store(session, &origin, Some(key), Some(&value));
            }
            tell_others(vm, which, Some(key), old, Some(value));
            Ok(())
        }
        Err(()) => full(vm),
    }
}
fn full(vm: &mut Vm) -> Res<()> {
    Err(dom_error(
        vm,
        "QuotaExceededError",
        "The page's storage is full.",
    ))
}
fn remove(vm: &mut Vm, which: usize, key: &Text) {
    let a = area(vm, which);
    if let Some(old) = a.remove(key) {
        let (origin, session) = (a.origin.clone(), a.session);
        if a.window.is_none() {
            shell(vm).store(session, &origin, Some(key), None);
        }
        tell_others(vm, which, Some(key), Some(old), None);
    }
}
/// Tells the other windows of the origin about a change, each in a while.
fn tell_others(vm: &mut Vm, at: usize, key: Option<&Text>, old: Option<Text>, new: Option<Text>) {
    let url = crate::handler::page_url(vm);
    let own = vm.realm();
    let a = area(vm, at);
    let of = (a.origin.clone(), a.session, a.window);
    tell(vm, &of, Some(own), &url, [key, old.as_ref(), new.as_ref()]);
}
/// Tells the windows of an origin but one that an area has changed, each in a
/// while: the key, what it had and what it has now.
fn tell(
    vm: &mut Vm,
    (origin, session, window): &(String, bool, Option<NodeId>),
    but: Option<RealmId>,
    url: &str,
    what: [Option<&Text>; 3],
) {
    // A page that is only kept hears of nothing until it is shown again.
    let p = page(vm);
    let mut others = crate::frame::windows(p);
    others.retain(|&r| Some(r) != but && crate::frame::is_live(p, r));
    for r in others {
        let p = page(vm);
        let own = p.origin_of(r).map(|o| o.text().to_string());
        let same = own.is_some_and(|o| crate::asker::kept_for(p, r, o) == *origin);
        let whose = crate::frame::popup::top_of(p, crate::frame::frame_at(p, r));
        if !same || *session && whose != *window {
            continue;
        }
        vm.in_realm(r, |vm| {
            let url = vm.new_str(url);
            vm.root(url);
            let mut all = vec![url, (*session).into()];
            for t in what {
                let v = conv::value_or_null(vm, t);
                all.push(vm.root(v));
            }
            let all = vm.new_array(all);
            crate::task::queue(
                vm,
                |vm, all| {
                    let v = vm.collect(all)?;
                    let which = if v[1] == Value::TRUE { SESSION } else { LOCAL };
                    say(vm, which, v[0], [v[2], v[3], v[4]])
                },
                all.into(),
            );
        });
    }
}
/// Another page has changed what an origin keeps in `localStorage`: takes the
/// change over and tells the windows of that origin. Without a key everything
/// is gone.
///
/// An area that nobody here has opened yet is read as it is by then, so only the
/// event is needed for it.
pub fn changed_elsewhere(
    vm: &mut Vm,
    origin: &str,
    key: Option<&Text>,
    value: Option<&Text>,
    url: &str,
) {
    let all = &mut page(vm).part::<Areas>().0;
    let known = all
        .iter_mut()
        .find(|a| !a.session && a.window.is_none() && a.origin == origin);
    let old = known.and_then(|a| match (key, value) {
        (Some(k), Some(v)) => a.put(k, v.clone()).unwrap_or_default(),
        (Some(k), None) => a.remove(k),
        (None, _) => {
            a.clear();
            None
        }
    });
    let of = (origin.to_string(), false, None);
    tell(vm, &of, None, url, [key, old.as_ref(), value]);
}
/// The reader has cleared what sites have left. What pages hold of it goes as
/// well: they would show it until they are loaded again, and might put it back.
pub fn forget(vm: &mut Vm) {
    let mut gone = Vec::new();
    for a in &mut page(vm).part::<Areas>().0 {
        if !a.items.is_empty() {
            a.clear();
            gone.push((a.origin.clone(), a.session, a.window));
        }
    }
    let url = crate::handler::page_url(vm);
    for of in gone {
        tell(vm, &of, None, &url, [None; 3]);
    }
}
/// The server of a site has asked that all of it be forgotten, also what no
/// window here has looked at.
pub fn forget_site(vm: &mut Vm, origin: &str) {
    for session in [false, true] {
        shell(vm).store(session, origin, None, None);
    }
    let mut gone = Vec::new();
    for a in &mut page(vm).part::<Areas>().0 {
        if a.origin == origin && !a.items.is_empty() {
            a.clear();
            gone.push((a.origin.clone(), a.session, a.window));
        }
    }
    let url = crate::handler::page_url(vm);
    for of in gone {
        tell(vm, &of, None, &url, [None; 3]);
    }
}
fn say(vm: &mut Vm, which: usize, url: Value, what: [Value; 3]) -> Res<()> {
    let object = opened(vm, which)?.0;
    let fields = [
        ("storageArea", object.into()),
        ("key", what[0]),
        ("oldValue", what[1]),
        ("newValue", what[2]),
        ("url", url),
    ];
    let e = crate::event::trusted(vm, &STORAGE_EVENT, "storage", QUIET, &fields);
    crate::event::dispatch(vm, Target::Obj(vm.global), e).map(|_| ())
}

/// The window whose session the running one is part of.
fn own_session(vm: &mut Vm) -> Option<NodeId> {
    let p = page(vm);
    crate::frame::popup::top_of(p, crate::frame::frame_at(p, p.realm))
}
/// A new window begins with what the session of the one that opened it holds.
pub fn copy_session(vm: &mut Vm, from: Option<NodeId>, to: NodeId) {
    // Values that the program keeps have to be there first.
    let _ = opened(vm, SESSION);
    let from = crate::frame::popup::top_of(page(vm), from);
    let all = &mut page(vm).part::<Areas>().0;
    let copies: Vec<Area> = all
        .iter()
        .filter(|a| a.session && a.window == from)
        .cloned()
        .map(|a| Area {
            window: Some(to),
            ..a
        })
        .collect();
    all.extend(copies);
}

/// The object for an area, with what the program around the page has kept.
fn open(vm: &mut Vm, which: usize) -> Res<Value> {
    Ok(opened(vm, which)?.0.into())
}
fn opened(vm: &mut Vm, which: usize) -> Res<(Obj, usize)> {
    if let Some(o) = page(vm).part::<Opened>().0[which] {
        return Ok(o);
    }
    let url = crate::handler::page_url(vm);
    let origin = match crate::handler::page_origin(vm) {
        o if o == "null" && url.starts_with("file:") => "file://".into(),
        o if o == "null" => {
            return Err(dom_error(
                vm,
                "SecurityError",
                "A page without an origin has no storage.",
            ))
        }
        o => o,
    };
    let r = vm.realm();
    let origin = crate::asker::kept_for(page(vm), r, origin);
    let session = which == SESSION;
    let window = if session { own_session(vm) } else { None };
    let all = &page(vm).part::<Areas>().0;
    let known = all
        .iter()
        .position(|a| a.origin == origin && a.session == session && a.window == window);
    let at = match known {
        Some(at) => at,
        None => {
            let mut a = Area {
                session,
                window,
                ..Area::default()
            };
            if window.is_none() {
                for (k, v) in shell(vm).stored(session, &origin) {
                    let _ = a.put(&k, v);
                }
            }
            a.origin = origin;
            let all = &mut page(vm).part::<Areas>().0;
            all.push(a);
            all.len() - 1
        }
    };
    let proto = crate::idl::install(vm, &STORAGE);
    let class = page(vm).claim_class("storage");
    let id = at as u32;
    let o = vm.new_with(proto, Kind::Page { class, id });
    vm.root(o.into());
    page(vm).part::<Opened>().0[which] = Some((o, at));
    Ok((o, at))
}

fn get_named(vm: &mut Vm, o: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    if key.is_symbol() {
        return Ok(None);
    }
    let name = atom_text(vm, key);
    let Some(v) = area(vm, id as usize).items.get(&name).map(|v| v.1.clone()) else {
        return Ok(None);
    };
    if vm.hidden_by_plain(o, key)? {
        return Ok(None);
    }
    let v = conv::value(vm, &v);
    Ok(Some(Prop::data(v, attr::ALL)))
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &STORAGE);
    let class = page(vm).claim_class("storage");
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: false,
            item: None,
            get: get_named,
            set: Some(|vm, _, id, key, v| {
                if key.is_symbol() {
                    return Ok(None);
                }
                let v = conv::text(vm, v)?;
                let name = atom_text(vm, key);
                put(vm, id as usize, &name, v)?;
                Ok(Some(true))
            }),
            delete: Some(|vm, o, id, key| {
                if get_named(vm, o, id, key)?.is_none() {
                    return Ok(None);
                }
                let name = atom_text(vm, key);
                remove(vm, id as usize, &name);
                Ok(Some(true))
            }),
            keys: Some(|vm, o, id| {
                let names = area(vm, id as usize).keys().to_vec();
                let mut keys = Vec::with_capacity(names.len());
                for t in names {
                    let key = atom_of(vm, &t);
                    if !vm.hidden_by_plain(o, key).unwrap_or(true) {
                        keys.push(key);
                    }
                }
                keys
            }),
        },
    );
    let g = vm.global;
    crate::idl::members(
        vm,
        g,
        &[
            ro("localStorage", |vm, _| open(vm, LOCAL)),
            ro("sessionStorage", |vm, _| open(vm, SESSION)),
        ],
        &[],
    );
}

#[cfg(test)]
mod tests {
    use super::{Area, QUOTA};
    use kobo_dom::Text;

    #[test]
    fn keys_stay_in_the_order_they_came() {
        let mut a = Area::default();
        for k in ["b", "a", "c"] {
            a.put(&k.into(), "1".into()).unwrap();
        }
        a.put(&"b".into(), "2".into()).unwrap();
        let names: Vec<String> = a.keys().iter().map(Text::to_str).collect();
        assert_eq!(names, ["b", "a", "c"]);
        a.remove(&"b".into());
        assert_eq!(a.keys().len(), 2);
        assert_eq!(a.used, 4);
    }
    #[test]
    fn a_value_that_does_not_fit_leaves_the_old_one() {
        let mut a = Area::default();
        a.put(&"k".into(), "old".into()).unwrap();
        let large = Text::from_latin1(&vec![b'x'; QUOTA]);
        assert!(a.put(&"k".into(), large).is_err());
        assert_eq!(a.items[&"k".into()].1.to_str(), "old");
    }
}
