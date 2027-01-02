//! `Intl`: numbers, dates and words the way a language writes them.
//!
//! Nearly every page mentions this object and few use more than a corner of
//! it, so it is born empty. The first look at any of its properties fills it.
//! The methods of numbers, dates and strings that format text use the same
//! code without making any of its objects.
//!
//! Functions with more than one caller are kept out of line. Speed counts for
//! little here, and the copies took more than a hundred kilobytes of the
//! reader's.

mod calendars;
mod collator;
mod currency;
mod data;
mod dates;
mod decimal;
mod duration;
mod lists;
mod locale;
mod names;
mod numbers;
mod pattern;
mod plural;
mod relative;
mod segments;
mod tag;
mod tags;
mod units;
mod words;
mod zones;

pub(crate) use collator::{locale_compare, map_case};
pub(crate) use dates::{date_to_locale_string, thing_to_locale_string, Parts as DateParts};
pub(crate) use dates::{find_zone, own_zone, same_place};
pub(crate) use decimal::{Decimal, Mode, MODES};
pub(crate) use duration::to_locale_string as duration_to_locale_string;
pub(crate) use numbers::to_locale_string as number_to_locale_string;

use crate::atom::Atom;
use crate::data::{HostData, Kind};
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, HostClass, Intrinsics, NativeFn, Vm};
use data::{Entry, Locale};
use std::any::Any;
use std::rc::Rc;
use tag::Tag;

/// The class number of the object before it is filled, out of the host's way.
pub(crate) const EMPTY: u16 = u16::MAX;
/// Fills the object as soon as anybody looks into it.
pub(crate) const FILL: HostClass = HostClass {
    behind: false,
    item: None,
    get: |vm, o, _, _| {
        fill(vm, o);
        Ok(None)
    },
    set: Some(|vm, o, _, _, _| {
        fill(vm, o);
        Ok(None)
    }),
    delete: Some(|vm, o, _, _| {
        fill(vm, o);
        Ok(None)
    }),
    keys: Some(|vm, o, _| {
        fill(vm, o);
        Vec::new()
    }),
};

pub(crate) fn init(vm: &mut Vm) {
    vm.intr.intl = empty(vm, "Intl", 0);
    vm.intr.temporal = empty(vm, "Temporal", 1);
}

/// An object that is filled when somebody looks into it. The number says with
/// what.
#[inline(never)]
fn empty(vm: &mut Vm, name: &str, id: u32) -> Obj {
    let class = EMPTY;
    let o = vm.new_with(vm.intr.object_proto, Kind::Page { class, id });
    vm.def_value(vm.global, name, o.into(), attr::HIDDEN);
    o
}

type Methods = &'static [(&'static str, u8, NativeFn)];

/// One constructor with its prototype.
#[inline(never)]
fn service(
    vm: &mut Vm,
    home: Obj,
    name: &str,
    length: u8,
    make: NativeFn,
    methods: Methods,
) -> Obj {
    let proto = vm.new_object();
    let ctor = vm.new_class(name, length, make, proto);
    vm.def_value(home, name, ctor.into(), attr::HIDDEN);
    for (name, length, run) in methods {
        vm.def_fn(proto, name, *length, *run);
    }
    vm.def_tag(proto, &format!("Intl.{name}"));
    if name != "Locale" {
        let reach = match name {
            "PluralRules" => Reach::Counted,
            "Segmenter" => Reach::Known,
            _ => Reach::Table,
        };
        let data = reach as u32;
        vm.def_fn_data(ctor, "supportedLocalesOf", 1, supported_locales_of, data);
    }
    proto
}

#[inline(never)]
pub(crate) fn fill(vm: &mut Vm, home: Obj) {
    let object = vm.heap.obj_mut(home);
    let Kind::Page { class: EMPTY, id } = object.kind else {
        return;
    };
    object.kind = Kind::PLAIN;
    object.flags &= !crate::heap::flag::EXOTIC;
    // Somebody in another realm may be the first to look.
    let realm = vm.realm_of(home);
    vm.in_realm(realm, |vm| match id {
        0 => fill_here(vm, home),
        _ => super::temporal::fill(vm, home),
    });
}
fn fill_here(vm: &mut Vm, home: Obj) {
    let mark = vm.mark();
    vm.def_tag(home, "Intl");
    vm.def_fn(home, "getCanonicalLocales", 1, get_canonical_locales);
    vm.def_fn(home, "supportedValuesOf", 1, names::supported_values_of);

    vm.intr.intl_collator_proto = service(
        vm,
        home,
        "Collator",
        0,
        collator::construct,
        &[("resolvedOptions", 0, collator::resolved_options)],
    );
    getter(
        vm,
        vm.intr.intl_collator_proto,
        "compare",
        collator::compare,
    );
    vm.intr.intl_date_proto = service(
        vm,
        home,
        "DateTimeFormat",
        0,
        dates::construct,
        &[
            ("formatToParts", 1, dates::format_to_parts),
            ("resolvedOptions", 0, dates::resolved_options),
            ("formatRange", 2, dates::format_range),
            ("formatRangeToParts", 2, dates::format_range_to_parts),
        ],
    );
    getter(vm, vm.intr.intl_date_proto, "format", dates::format);
    vm.intr.intl_names_proto = service(
        vm,
        home,
        "DisplayNames",
        2,
        names::construct,
        &[
            ("of", 1, names::of),
            ("resolvedOptions", 0, names::resolved_options),
        ],
    );
    vm.intr.intl_duration_proto = service(
        vm,
        home,
        "DurationFormat",
        0,
        duration::construct,
        &[
            ("format", 1, duration::format),
            ("formatToParts", 1, duration::format_to_parts),
            ("resolvedOptions", 0, duration::resolved_options),
        ],
    );
    vm.intr.intl_list_proto = service(
        vm,
        home,
        "ListFormat",
        0,
        lists::construct,
        &[
            ("format", 1, lists::format),
            ("formatToParts", 1, lists::format_to_parts),
            ("resolvedOptions", 0, lists::resolved_options),
        ],
    );
    vm.intr.intl_locale_proto = service(vm, home, "Locale", 1, locale::construct, locale::METHODS);
    locale::define_getters(vm);
    vm.intr.intl_number_proto = service(
        vm,
        home,
        "NumberFormat",
        0,
        numbers::construct,
        &[
            ("formatToParts", 1, numbers::format_to_parts),
            ("resolvedOptions", 0, numbers::resolved_options),
            ("formatRange", 2, numbers::format_range),
            ("formatRangeToParts", 2, numbers::format_range_to_parts),
        ],
    );
    getter(vm, vm.intr.intl_number_proto, "format", numbers::format);
    vm.intr.intl_plural_proto = service(
        vm,
        home,
        "PluralRules",
        0,
        plural::construct,
        &[
            ("select", 1, plural::select),
            ("selectRange", 2, plural::select_range),
            ("resolvedOptions", 0, plural::resolved_options),
        ],
    );
    vm.intr.intl_relative_proto = service(
        vm,
        home,
        "RelativeTimeFormat",
        0,
        relative::construct,
        &[
            ("format", 2, relative::format),
            ("formatToParts", 2, relative::format_to_parts),
            ("resolvedOptions", 0, relative::resolved_options),
        ],
    );
    vm.intr.intl_segmenter_proto = service(
        vm,
        home,
        "Segmenter",
        0,
        segments::construct,
        &[
            ("segment", 1, segments::segment),
            ("resolvedOptions", 0, segments::resolved_options),
        ],
    );
    segments::define_results(vm);
    vm.release(mark);
}

#[inline(never)]
fn getter(vm: &mut Vm, on: Obj, name: &str, run: NativeFn) {
    let key = vm.intern(name);
    vm.def_getter(on, key, run);
}

// ---- Objects that carry what they resolved ----

/// What a formatter object holds: its settings, and the bound function its
/// getter handed out. The settings lose their type here, so that everything
/// below is there once and not ten times.
struct Service {
    data: Rc<dyn Any>,
    bound: Value,
}
impl HostData for Service {
    /// The settings are words and lists that nobody has counted.
    fn weigh(&self) -> usize {
        1500
    }
    #[inline(never)]
    fn as_any(&self) -> &dyn Any {
        self
    }
    #[inline(never)]
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    #[inline(never)]
    fn trace(&self, m: &mut crate::heap::Marker) {
        m.value(self.bound);
    }
}

#[inline(never)]
fn alloc(vm: &mut Vm, proto: Obj, data: Rc<dyn Any>) -> Value {
    let bound = Value::UNDEFINED;
    vm.new_with(proto, Kind::host(Service { data, bound }))
        .into()
}

/// The prototype for an object made by one of the constructors that insist on
/// `new`.
#[inline(never)]
fn proto_for_new(vm: &mut Vm, c: &Call, name: &str, usual: fn(&Intrinsics) -> Obj) -> Res<Obj> {
    if !c.is_construct() {
        return Err(vm.type_error(&format!("Constructor Intl.{name} requires 'new'")));
    }
    service_proto(vm, c, usual)
}
/// The prototype for a new object. The realm of `new_target` may not have
/// looked into its own `Intl` yet.
#[inline(never)]
pub(crate) fn service_proto(vm: &mut Vm, c: &Call, usual: fn(&Intrinsics) -> Obj) -> Res<Obj> {
    let proto = vm.proto_from(c.new_target, usual)?;
    let Some(target) = c.new_target.as_object().filter(|_| proto.is_none()) else {
        return Ok(proto);
    };
    let realm = vm.function_realm(target)?;
    let own = vm.intrinsics_of(realm);
    let (intl, temporal) = (own.intl, own.temporal);
    fill(vm, intl);
    if usual(vm.intrinsics_of(realm)).is_none() {
        fill(vm, temporal);
    }
    Ok(usual(vm.intrinsics_of(realm)))
}

#[inline(never)]
fn settings(vm: &Vm, v: Value) -> Option<Rc<dyn Any>> {
    Some(vm.host_data::<Service>(v)?.data.clone())
}
/// The settings of an object, if they are of this kind.
#[inline(never)]
fn held<T: 'static>(vm: &Vm, v: Value) -> Option<Rc<T>> {
    settings(vm, v)?.downcast().ok()
}
/// The settings of the object a method was called on.
#[inline(never)]
fn instance<T: 'static>(vm: &mut Vm, c: &Call, method: &str) -> Res<Rc<T>> {
    match held(vm, c.this) {
        Some(data) => Ok(data),
        None => Err(wrong_this(vm, c, method)),
    }
}
#[cold]
#[inline(never)]
fn wrong_this(vm: &mut Vm, c: &Call, method: &str) -> crate::value::Throw {
    let shown = vm.show(c.this);
    vm.type_error(&format!("Intl.{method} was called on {shown}"))
}

/// The constructors from before there were classes may be called on an object
/// that inherits from them, which then holds the real thing under a symbol.
#[inline(never)]
fn construct_old(vm: &mut Vm, c: &Call, proto: Obj, made: Value) -> Res<Value> {
    if c.is_construct() || !inherits(vm, c.this, proto)? {
        return Ok(made);
    }
    let Some(this) = c.this.as_object() else {
        return Ok(made);
    };
    let key = fallback_symbol(vm);
    let d = crate::vm::Desc::data(made, 0);
    vm.define_or_throw(this, key, &d)?;
    Ok(c.this)
}
#[inline(never)]
fn inherits(vm: &mut Vm, v: Value, proto: Obj) -> Res<bool> {
    let Some(mut o) = v.as_object() else {
        return Ok(false);
    };
    let mark = vm.mark();
    while let Some(up) = vm.proto_of(o)? {
        if up == proto {
            return Ok(true);
        }
        vm.tick()?;
        vm.release(mark);
        vm.root(up.into());
        o = up;
    }
    Ok(false)
}
/// The other half: the real formatter behind `this`, and its settings.
#[inline(never)]
fn unwrap_old<T: 'static>(vm: &mut Vm, c: &Call, proto: Obj, method: &str) -> Res<(Value, Rc<T>)> {
    let mut this = c.this;
    if held::<T>(vm, this).is_none() && inherits(vm, this, proto)? {
        let key = fallback_symbol(vm);
        this = vm.get_v(this, key)?;
    }
    match held(vm, this) {
        Some(data) => Ok((this, data)),
        None => Err(wrong_this(vm, c, method)),
    }
}
#[inline(never)]
fn fallback_symbol(vm: &mut Vm) -> Atom {
    let realm = vm.realm();
    if let Some(known) = vm.intl_fallback.iter().find(|f| f.0 == realm) {
        return known.1;
    }
    let name: Vec<u16> = "IntlLegacyConstructedSymbol".encode_utf16().collect();
    let name = crate::atom::JsStr::from_units(&name);
    let symbol = vm.heap.atoms.new_symbol(Some(name), false, false);
    vm.intl_fallback.push((realm, symbol));
    symbol
}

/// The function a getter such as `format` hands out: always the same one, and
/// it works without the object.
#[inline(never)]
fn bound(vm: &mut Vm, this: Value, length: u8, run: NativeFn) -> Value {
    if let Some(s) = vm.host_data::<Service>(this) {
        if !s.bound.is_undefined() {
            return s.bound;
        }
    }
    let name = vm.intern("");
    let id = vm.register(name, length, run);
    let f = vm.new_closure(id, vec![this]);
    if let Some(s) = vm.host_data_mut::<Service>(this) {
        s.bound = f.into();
    }
    f.into()
}

// ---- Options ----

/// The object with the wishes of a caller, or nothing.
pub(crate) struct Options(Option<Obj>);

/// `CoerceOptionsToObject`
#[inline(never)]
fn coerce_options(vm: &mut Vm, v: Value) -> Res<Options> {
    if v.is_undefined() {
        return Ok(Options(None));
    }
    let o = vm.to_object(v)?;
    vm.root(o.into());
    Ok(Options(Some(o)))
}
/// `GetOptionsObject`: the newer constructors take nothing but objects.
#[inline(never)]
pub(crate) fn strict_options(vm: &mut Vm, v: Value) -> Res<Options> {
    match v.as_object() {
        Some(o) => Ok(Options(Some(o))),
        None if v.is_undefined() => Ok(Options(None)),
        None => {
            let shown = vm.show(v);
            Err(vm.type_error(&format!("The options must be an object, not {shown}")))
        }
    }
}

impl Options {
    #[inline(never)]
    pub fn get(&self, vm: &mut Vm, name: &str) -> Res<Value> {
        let Some(o) = self.0 else {
            return Ok(Value::UNDEFINED);
        };
        let key = vm.intern(name);
        vm.get(o, key)
    }
    #[inline(never)]
    pub fn text(&self, vm: &mut Vm, name: &str) -> Res<Option<String>> {
        let v = self.get(vm, name)?;
        if v.is_undefined() {
            return Ok(None);
        }
        vm.to_text(v).map(Some)
    }
    /// One of a few words.
    #[inline(never)]
    pub fn one_of(
        &self,
        vm: &mut Vm,
        name: &str,
        words: &[&'static str],
    ) -> Res<Option<&'static str>> {
        let Some(text) = self.text(vm, name)? else {
            return Ok(None);
        };
        match words.iter().find(|w| **w == text) {
            Some(word) => Ok(Some(word)),
            None => Err(not_a_choice(vm, name, &text)),
        }
    }
    #[inline(never)]
    pub fn choice(
        &self,
        vm: &mut Vm,
        name: &str,
        words: &[&'static str],
        usual: &'static str,
    ) -> Res<&'static str> {
        Ok(self.one_of(vm, name, words)?.unwrap_or(usual))
    }
    #[inline(never)]
    pub fn switch(&self, vm: &mut Vm, name: &str) -> Res<Option<bool>> {
        let v = self.get(vm, name)?;
        Ok((!v.is_undefined()).then(|| vm.truthy(v)))
    }
    #[inline(never)]
    pub fn number(&self, vm: &mut Vm, name: &str, least: usize, most: usize) -> Res<Option<usize>> {
        let v = self.get(vm, name)?;
        in_range(vm, name, v, least, most)
    }
    /// Read by every constructor and without effect: there is one way to find
    /// a language here.
    #[inline(never)]
    pub fn matcher(&self, vm: &mut Vm) -> Res<()> {
        self.one_of(vm, "localeMatcher", &["lookup", "best fit"])?;
        Ok(())
    }
    /// A calendar, numbering system or the like: any word of the right form.
    #[inline(never)]
    pub fn keyword(&self, vm: &mut Vm, name: &str) -> Res<Option<String>> {
        let Some(text) = self.text(vm, name)? else {
            return Ok(None);
        };
        if !tag::is_keyword_value(&text) {
            return Err(not_a_choice(vm, name, &text));
        }
        Ok(Some(text.to_ascii_lowercase()))
    }
}
#[cold]
#[inline(never)]
fn not_a_choice(vm: &mut Vm, name: &str, text: &str) -> crate::value::Throw {
    vm.range_error(&format!("{text} is not a value for the option {name}"))
}

/// `DefaultNumberOption`
#[inline(never)]
fn in_range(vm: &mut Vm, name: &str, v: Value, least: usize, most: usize) -> Res<Option<usize>> {
    if v.is_undefined() {
        return Ok(None);
    }
    let x = vm.to_number(v)?;
    if !(x >= least as f64 && x <= most as f64) {
        return Err(vm.range_error(&format!("{name} value is out of range")));
    }
    Ok(Some(x.floor() as usize))
}

/// The object `resolvedOptions` answers with.
pub(crate) struct Report(Obj);
impl Report {
    pub fn new(vm: &mut Vm) -> Report {
        Report(vm.new_object())
    }
    #[inline(never)]
    pub fn value(&mut self, vm: &mut Vm, name: &str, v: Value) {
        vm.def_value(self.0, name, v, attr::ALL);
    }
    #[inline(never)]
    pub fn text(&mut self, vm: &mut Vm, name: &str, text: &str) {
        let v = vm.new_str(text);
        self.value(vm, name, v);
    }
    #[inline(never)]
    pub fn number(&mut self, vm: &mut Vm, name: &str, n: usize) {
        self.value(vm, name, Value::from_usize(n));
    }
    #[inline(never)]
    pub fn done(self) -> Value {
        self.0.into()
    }
}

/// A formatted text in pieces, each with the name of what it is.
pub(crate) type Pieces = Vec<(&'static str, String)>;

/// Adds a piece. Kept out of line, as there are many places that do.
#[inline(never)]
fn put(out: &mut Pieces, kind: &'static str, text: String) {
    out.push((kind, text));
}
#[inline(never)]
fn add(out: &mut Pieces, kind: &'static str, text: &str) {
    out.push((kind, text.to_owned()));
}

#[inline(never)]
fn join(pieces: &Pieces) -> String {
    pieces.iter().map(|p| p.1.as_str()).collect()
}
/// The pieces of a range, and which end each belongs to: `x` and `y` with
/// their first `head` and last `tail` pieces written once.
#[inline(never)]
fn ranged(x: &Pieces, y: &Pieces, head: usize, tail: usize, between: &str) -> Range {
    let mut out = Pieces::new();
    let mut source = Vec::new();
    for (i, p) in x[..x.len() - tail].iter().enumerate() {
        add(&mut out, p.0, &p.1);
        source.push(if i < head { "shared" } else { "startRange" });
    }
    add(&mut out, "literal", between);
    source.push("shared");
    for (i, p) in y.iter().enumerate().skip(head) {
        add(&mut out, p.0, &p.1);
        let shared = i >= y.len() - tail;
        source.push(if shared { "shared" } else { "endRange" });
    }
    (out, source)
}
type Range = (Pieces, Vec<&'static str>);

/// The array `formatToParts` gives. `extra` adds a property to every piece.
#[inline(never)]
fn pieces_to_array(
    vm: &mut Vm,
    pieces: &[(&'static str, String)],
    extra: &dyn Fn(usize) -> Option<(&'static str, &'static str)>,
) -> Value {
    let mut list = Vec::with_capacity(pieces.len());
    for (i, (kind, text)) in pieces.iter().enumerate() {
        let mut o = Report::new(vm);
        o.text(vm, "type", kind);
        o.text(vm, "value", text);
        if let Some((name, value)) = extra(i) {
            o.text(vm, name, value);
        }
        list.push(o.done());
    }
    vm.new_array(list).into()
}

// ---- Languages ----

#[cold]
#[inline(never)]
fn bad_tag(vm: &mut Vm, text: &str) -> crate::value::Throw {
    vm.range_error(&format!("Incorrect locale information provided: {text}"))
}

/// `CanonicalizeLocaleList`
#[inline(never)]
fn read_locales(vm: &mut Vm, v: Value) -> Res<Vec<Tag>> {
    let mut out: Vec<Tag> = Vec::new();
    if v.is_undefined() {
        return Ok(out);
    }
    if v.is_string() || held::<locale::Data>(vm, v).is_some() {
        out.push(read_locale(vm, v)?);
        return Ok(out);
    }
    let o = vm.to_object(v)?;
    let mark = vm.mark();
    vm.root(o.into());
    let len = vm.length_of(o)?;
    let mut k = 0.0;
    while k < len {
        let key = vm.index_key(k);
        k += 1.0;
        vm.tick()?;
        if !vm.has(o, key)? {
            continue;
        }
        let v = vm.get(o, key)?;
        if !v.is_string() && !v.is_object() {
            let shown = vm.show(v);
            return Err(vm.type_error(&format!("A locale must be a string or object, not {shown}")));
        }
        let tag = read_locale(vm, v)?;
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    vm.release(mark);
    Ok(out)
}
#[inline(never)]
fn read_locale(vm: &mut Vm, v: Value) -> Res<Tag> {
    if let Some(l) = held::<locale::Data>(vm, v) {
        return Ok(l.tag.clone());
    }
    let text = vm.to_text(v)?;
    match Tag::parse(&text) {
        Some(tag) => Ok(tag),
        None => Err(bad_tag(vm, &text)),
    }
}

/// The reader's own language as far as the table has it, else English.
#[inline(never)]
fn usual(vm: &Vm) -> (&'static Locale, Tag) {
    let own = Tag::parse(&vm.locale).and_then(|t| data::best(&t));
    own.map_or_else(|| (data::english(), english()), |(e, t)| (e.locale(), t))
}

/// The language a request ends up with.
pub(crate) struct Found {
    pub data: &'static Locale,
    /// The tag, with the extensions that had an effect.
    pub locale: String,
    /// One value for each key asked about, empty where none was given.
    pub values: Vec<String>,
}

/// One keyword of a tag that a service listens to.
struct Key<'a> {
    name: &'static str,
    /// The option of the same meaning, which goes before the tag.
    option: Option<&'a str>,
    /// The value as the service knows it, or nothing if it does not. An empty
    /// text stands for a key without a value.
    known: &'a dyn Fn(&'static Locale, &str) -> Option<String>,
}

/// The languages a service has.
#[derive(Clone, Copy, PartialEq)]
enum Reach {
    /// Those with an entry in the table.
    Table,
    /// Those whose way of counting is known.
    Counted,
    /// Every language there is; its rules are the same for all.
    Known,
}
impl Reach {
    /// The longest beginning of a tag the service has.
    #[inline(never)]
    fn best(self, tag: &Tag) -> Option<(&'static Entry, Tag)> {
        if let Some(found) = data::best(tag) {
            return Some(found);
        }
        let more = match self {
            Reach::Counted => plural::MORE.split(' ').any(|l| l == tag.language),
            Reach::Known => tag::lookup(tags::LANGUAGES, &tag.language).is_some(),
            _ => false,
        };
        more.then(|| (data::english_entry(), Tag::of(&tag.language, "", "")))
    }
}

/// `ResolveLocale`
#[inline(never)]
fn resolve(vm: &Vm, requested: &[Tag], keys: &[Key<'_>]) -> Found {
    resolve_among(vm, requested, keys, Reach::Table)
}
#[inline(never)]
fn resolve_among(vm: &Vm, requested: &[Tag], keys: &[Key<'_>], reach: Reach) -> Found {
    let hit = requested.iter().find_map(|t| Some((reach.best(t)?, t)));
    let ((data, mut tag), asked) = match hit {
        Some(((entry, tag), asked)) => ((entry.locale(), tag), Some(asked)),
        None => (usual(vm), None),
    };
    let mut values = Vec::with_capacity(keys.len());
    for key in keys {
        let mut value = String::new();
        let mut shown = false;
        if let Some(given) = asked.and_then(|t| t.keyword(key.name)) {
            if let Some(known) = (key.known)(data, given) {
                value = known;
                shown = true;
            }
        }
        if let Some(known) = key.option.and_then(|o| {
            let o = tag::canonical_value(key.name, o);
            (key.known)(data, if o.is_empty() { "true" } else { &o })
        }) {
            if known != value {
                value = known;
                shown = false;
            }
        }
        if shown {
            tag.set_keyword(key.name, &value);
        }
        values.push(value);
    }
    Found {
        data,
        locale: tag.to_string(),
        values,
    }
}
fn english() -> Tag {
    Tag::of("en", "", "US")
}

fn known_numbering(_: &'static Locale, name: &str) -> Option<String> {
    data::numbering(name).map(str::to_owned)
}

#[inline(never)]
fn tags_to_array(vm: &mut Vm, tags: &[Tag]) -> Value {
    let list = tags.iter().map(|t| vm.new_str(&t.to_string())).collect();
    vm.new_array(list).into()
}

fn get_canonical_locales(vm: &mut Vm, c: &Call) -> Res<Value> {
    let tags = read_locales(vm, c.arg(vm, 0))?;
    Ok(tags_to_array(vm, &tags))
}

fn supported_locales_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut tags = read_locales(vm, c.arg(vm, 0))?;
    let options = coerce_options(vm, c.arg(vm, 1))?;
    options.matcher(vm)?;
    let all = [Reach::Table, Reach::Counted, Reach::Known];
    let reach = all[c.data as usize];
    tags.retain(|t| reach.best(t).is_some());
    Ok(tags_to_array(vm, &tags))
}

#[cfg(test)]
mod tests {
    use super::EMPTY;
    use crate::data::Kind;
    use crate::date::Zone;
    use crate::{Limits, Vm};

    fn run(vm: &mut Vm, text: &str) -> String {
        match vm.eval_script(text, "test") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        }
    }
    fn check(list: &[(&str, &str)]) {
        let mut vm = Vm::new(Limits::default());
        for (text, expected) in list {
            assert_eq!(run(&mut vm, text), *expected, "{text}");
        }
    }

    #[test]
    fn the_object_is_filled_by_the_first_look_and_not_before() {
        let mut vm = Vm::new(Limits::default());
        let is_empty = |vm: &mut Vm| {
            let Ok(v) = vm.eval_script("Intl", "test") else {
                panic!("it is not there");
            };
            let o = v.as_object().expect("it is an object");
            matches!(vm.heap.obj(o).kind, Kind::Page { class: EMPTY, .. })
        };
        assert!(is_empty(&mut vm));
        assert_eq!(run(&mut vm, "(1234.5).toLocaleString('de')"), "1.234,5");
        assert!(is_empty(&mut vm));
        let names = "Object.getOwnPropertyNames(Intl).length";
        assert_eq!(run(&mut vm, names), "12");
        assert!(!is_empty(&mut vm));
    }

    #[test]
    fn an_object_of_another_realm_is_filled_with_its_own_library() {
        let mut vm = Vm::new(Limits::default());
        let (r, ()) = vm.new_realm(|_| ());
        let other = vm.global_of(r);
        let global = vm.global;
        vm.def_value(global, "other", other.into(), 7);
        let text = "const N = other.Intl.NumberFormat;
            [N !== Intl.NumberFormat, new N() instanceof N,
             Object.getPrototypeOf(N) === other.Function.prototype].join()";
        assert_eq!(run(&mut vm, text), "true,true,true");
    }

    #[test]
    fn numbers_are_written_as_the_language_does() {
        let of = "new Intl.NumberFormat";
        let list = [
            ("()", "1234.5", "1,234.5"),
            ("('fr')", "1234567.891", "1\u{202f}234\u{202f}567,891"),
            ("('en-IN')", "1234567", "12,34,567"),
            ("('es')", "1234", "1234"),
            ("('ar-EG')", "123", "\u{661}\u{662}\u{663}"),
            (
                "('en', {style: 'currency', currency: 'USD'})",
                "-3",
                "-$3.00",
            ),
            (
                "('ja', {style: 'currency', currency: 'JPY'})",
                "1234.5",
                "￥1,235",
            ),
            ("('en', {style: 'percent'})", "0.256", "26%"),
            ("('en', {notation: 'compact'})", "999999", "1M"),
            ("('de', {notation: 'compact'})", "1500000", "1,5\u{a0}Mio."),
            (
                "('en', {style: 'unit', unit: 'kilometer-per-hour'})",
                "50",
                "50 km/h",
            ),
            // Libraries look at this one to see whether all of it is there.
            (
                "('en', {style: 'unit', unit: 'bit', unitDisplay: 'long', notation: 'scientific'})",
                "10000",
                "1E4 bits",
            ),
            ("('en', {maximumSignificantDigits: 3})", "123456", "123,000"),
            ("('en', {signDisplay: 'exceptZero'})", "-0.0001", "0"),
            (
                "()",
                "'12345678901234567890.12'",
                "12,345,678,901,234,567,890.12",
            ),
        ];
        let list: Vec<_> = list
            .iter()
            .map(|(how, x, out)| (format!("{of}{how}.format({x})"), *out))
            .collect();
        let list: Vec<_> = list.iter().map(|(a, b)| (a.as_str(), *b)).collect();
        check(&list);
    }

    #[test]
    fn dates_are_written_as_the_language_does_and_in_the_zone_asked_for() {
        check(&[
            (
                "const d = new Date(Date.UTC(2026, 11, 25, 15, 4, 5));
                 const f = (l, o) => new Intl.DateTimeFormat(l, {timeZone: 'UTC', ...o}).format(d);
                 f('en')",
                "12/25/2026",
            ),
            ("f('de', {dateStyle: 'full'})", "Freitag, 25. Dezember 2026"),
            ("f('ja', {dateStyle: 'long'})", "2026年12月25日"),
            ("f('en', {weekday: 'short', day: 'numeric'})", "25 Fri"),
            ("f('en', {calendar: 'buddhist'})", "12/25/2569 BE"),
            (
                "f('en', {timeZone: 'america/new_york', timeStyle: 'long'})",
                "10:04:05 AM EST",
            ),
            (
                "f('en', {timeZone: 'Asia/Kolkata', hour: 'numeric'})",
                "8 PM",
            ),
            (
                "new Intl.DateTimeFormat('en', {timeZone: 'UTC', dateStyle: 'medium'})
                     .formatRange(d, +d + 3 * 864e5).replace(/\\s/g, ' ')",
                "Dec 25 – 28, 2026",
            ),
            (
                "d.toLocaleDateString('fr', {month: 'long', day: 'numeric'})",
                "25 décembre",
            ),
            ("new Date(NaN).toLocaleString('de')", "Invalid Date"),
            (
                "f('en', {timeZone: 'No/Where'})",
                "RangeError: Invalid time zone specified: No/Where",
            ),
        ]);
    }

    #[test]
    fn the_host_gives_the_language_the_zone_and_the_history_of_zones() {
        let mut vm = Vm::new(Limits::default());
        vm.locale = "de-AT".into();
        vm.zone = std::rc::Rc::new(Zone::utc().with_id("Europe/Vienna"));
        let text = "const o = new Intl.DateTimeFormat().resolvedOptions();
            [o.locale, o.timeZone, (0.5).toLocaleString()].join()";
        assert_eq!(run(&mut vm, text), "de-AT,Europe/Vienna,0,5");
        // One zone without any change of its offset, seven hours ahead.
        vm.zone_data = |name| {
            let mut file = b"TZif\0".to_vec();
            file.resize(20, 0);
            for count in [0_u32, 0, 0, 0, 1, 4] {
                file.extend(count.to_be_bytes());
            }
            file.extend(25200_i32.to_be_bytes());
            file.extend(b"\0\0+07\0");
            (name == "Europe/Paris").then_some(file)
        };
        let text = "new Date(0).toLocaleTimeString('en-GB', {timeZone: 'europe/paris'})";
        assert_eq!(run(&mut vm, text), "07:00:00");
    }

    #[test]
    fn collations_fall_back_only_without_a_matching_locale_or_preference() {
        check(&[
            (
                "const orders = tag => new Intl.Locale(tag).getCollations().join();
                 orders('und-Latn-US')",
                "emoji,eor",
            ),
            ("orders('abcdefgh')", "emoji,eor"),
            ("orders('und-u-co-phonebk')", "phonebk"),
            ("orders('de-BR')", "eor,phonebk"),
        ]);
    }

    #[test]
    fn languages_that_are_not_there_are_not_claimed() {
        check(&[
            (
                "const at = (C, l, o) => new Intl[C](l, o).resolvedOptions().locale;
                 at('NumberFormat', 'de-BR')",
                "de",
            ),
            ("at('NumberFormat', ['zxx', 'pt-PT'])", "pt-PT"),
            ("at('RelativeTimeFormat', 'de')", "de"),
            ("at('DisplayNames', 'fr', {type: 'region'})", "fr"),
            (
                "Intl.DisplayNames.supportedLocalesOf(['de', 'zxx', 'en-GB']).join()",
                "de,en-GB",
            ),
            (
                "at('DateTimeFormat', 'de-u-ca-hebrew-nu-arab')",
                "de-u-ca-hebrew-nu-arab",
            ),
        ]);
    }

    #[test]
    fn words_lists_and_sorting_work_from_a_script() {
        check(&[
            (
                "new Intl.DateTimeFormat('en-u-ca-hebrew', {timeZone: 'UTC'}).format(0) + '|' +
                 new Intl.DateTimeFormat('ar-SA-u-ca-islamic-umalqura',
                                         {timeZone: 'UTC', dateStyle: 'long'}).format(0) +
                 '|' + new Intl.DateTimeFormat('fa', {timeZone: 'UTC'}).format(0)",
                "23 Tevet 5730|٢٢ شوال ١٣٨٩ هـ|۱۳۴۸/۱۰/۱۱",
            ),
            (
                "new Temporal.PlainYearMonth(2024, 2, 'gregory').toLocaleString('de')",
                "2.2024",
            ),
            (
                "new Intl.NumberFormat('ja', {style: 'unit', unit: 'kilometer-per-hour',
                                             unitDisplay: 'long'}).format(3)",
                "時速 3 キロメートル",
            ),
            (
                "new Intl.RelativeTimeFormat('pl').format(3, 'month')",
                "za 3 miesiące",
            ),
            (
                "const r = new Intl.RelativeTimeFormat('en', {numeric: 'auto'});
                 [r.format(-1, 'day'), r.format(2, 'weeks')].join()",
                "yesterday,in 2 weeks",
            ),
            (
                "new Intl.ListFormat('es').format(['a', 'b', 'c'])",
                "a, b y c",
            ),
            (
                "new Intl.PluralRules('en', {type: 'ordinal'}).select(22)",
                "two",
            ),
            (
                "['z', 'ä', 'a'].sort(new Intl.Collator('sv').compare).join()",
                "a,z,ä",
            ),
            (
                "['a10', 'a9'].sort(new Intl.Collator('en', {numeric: true}).compare).join()",
                "a9,a10",
            ),
            ("'a'.localeCompare('Á', 'en', {sensitivity: 'base'})", "0"),
            ("'ii'.toLocaleUpperCase('tr')", "İİ"),
            ("'άλφα'.toLocaleUpperCase('el')", "ΑΛΦΑ"),
            (
                "[...new Intl.Segmenter('en', {granularity: 'word'}).segment('Hi, you')]
                     .filter((s) => s.isWordLike).map((s) => s.segment + s.index).join()",
                "Hi0,you4",
            ),
            (
                "new Intl.DisplayNames('en', {type: 'region'}).of('jp')",
                "Japan",
            ),
            (
                "new Intl.Locale('zh-tw').maximize().toString()",
                "zh-Hant-TW",
            ),
            (
                "Intl.getCanonicalLocales(['EN-us', 'iw']).join()",
                "en-US,he",
            ),
            (
                "[1.5, new Date(0)].toLocaleString('de', {timeZone: 'UTC'})",
                "1,5,1.1.1970, 00:00:00",
            ),
        ]);
    }

    #[test]
    fn an_old_call_without_new_leaves_the_formatter_on_the_object() {
        check(&[
            (
                "function Mine() { Intl.NumberFormat.call(this, 'de'); }
                 Mine.prototype = Object.create(Intl.NumberFormat.prototype);
                 new Mine().format(1.5)",
                "1,5",
            ),
            ("typeof Intl.DateTimeFormat().format(0)", "string"),
        ]);
    }

    #[test]
    fn a_short_number_takes_the_word_and_the_count_of_its_language() {
        check(&[
            (
                "const short = (l, n, d) =>
                     new Intl.NumberFormat(l, {notation: 'compact', compactDisplay: d}).format(n);
                 ['en-GB', 'en-IN', 'es', 'de', 'bn'].map(l => short(l, 2e8)).join()",
                "200m,20Cr,200\u{a0}M,200\u{a0}Mio.,২০\u{a0}কো",
            ),
            (
                "[1e6, 2e6].map(n => short('ca', n, 'long')).join()",
                "1 milió,2 milions",
            ),
            ("short('az', 3e9)", "3G"),
        ]);
    }

    #[test]
    fn a_region_writes_money_and_dates_in_its_own_way() {
        check(&[
            (
                "const at = new Date(Date.UTC(2026, 8, 5, 15, 4, 9));
                 const day = (l, o) =>
                     new Intl.DateTimeFormat(l, {timeZone: 'UTC', ...o}).format(at);
                 ['en-US', 'en-GB', 'en-CA', 'en-NZ', 'es-CL', 'fr-CA'].map(l => day(l)).join()",
                "9/5/2026,05/09/2026,2026-09-05,5/09/2026,05-09-2026,2026-09-05",
            ),
            (
                "const money = (l, c) =>
                     new Intl.NumberFormat(l, {style: 'currency', currency: c}).format(-1234.5);
                 ['de', 'de-AT', 'de-CH'].map(l => money(l, 'EUR')).join('|')",
                "-1.234,50\u{a0}€|-€\u{a0}1.234,50|EUR-1'234.50",
            ),
        ]);
    }

    #[test]
    fn a_weekday_stands_where_the_language_puts_it() {
        check(&[
            (
                "const at = new Date(Date.UTC(2026, 8, 5, 15, 4, 9));
                 const day = (l, o) =>
                     new Intl.DateTimeFormat(l, {timeZone: 'UTC', ...o}).format(at);
                 const full = {dateStyle: 'full'};
                 ['ur', 'fa', 'vi', 'lt'].map(l => day(l, full)).join('|')",
                "ہفتہ، 5 ستمبر، 2026|۱۴۰۵ شهریور ۱۴, شنبه|Thứ Bảy, 5 tháng 9, 2026|\
                 2026 m. rugsėjo 5 d., šeštadienis",
            ),
            ("day('en', {weekday: 'short', day: 'numeric'})", "5 Sat"),
        ]);
    }

    #[test]
    fn a_date_and_a_time_are_joined_with_the_words_of_the_language() {
        check(&[(
            "const at = new Date(Date.UTC(2026, 8, 5, 15, 4, 9));
                 const both = l => new Intl.DateTimeFormat(l,
                     {timeZone: 'UTC', dateStyle: 'long', timeStyle: 'short'}).format(at);
                 ['en', 'de', 'vi', 'hi'].map(both).join('|')",
            "September 5, 2026 at 3:04 PM|5. September 2026 um 15:04|\
                 lúc 15:04 5 tháng 9, 2026|5 सितंबर 2026 को 3:04 pm बजे",
        )]);
    }

    #[test]
    fn a_sign_keeps_its_mark_of_direction_and_two_digits_their_pattern() {
        check(&[
            (
                "const plus = l => new Intl.NumberFormat(l, {signDisplay: 'always'}).format(5);
                 [plus('he'), plus('de'), plus('fa')].join()",
                "\u{200e}+5,+5,\u{200e}+۵",
            ),
            (
                "const two = l => new Intl.DateTimeFormat(l,
                     {month: '2-digit', day: '2-digit', timeZone: 'UTC'}).format(0);
                 ['es', 'en-ZA', 'tr', 'de'].map(two).join()",
                "1/1,01/01,01/01,01.01.",
            ),
        ]);
    }

    #[test]
    fn regions_languages_and_currencies_have_names_in_many_languages() {
        check(&[
            (
                "const name = (l, type, code) => new Intl.DisplayNames(l, {type}).of(code);
                 [name('de', 'region', 'DE'), name('fr', 'language', 'en-GB'),
                  name('es', 'language', 'fr-SN'), name('ja', 'region', 'US'),
                  name('pt-PT', 'region', 'IR'), name('sr-Latn', 'region', 'RS')].join('|')",
                "Deutschland|anglais britannique|francés (Senegal)|アメリカ合衆国|Irão|Srbija",
            ),
            (
                "const money = (l, n) => new Intl.NumberFormat(l, {style: 'currency',
                     currency: 'USD', currencyDisplay: 'name', maximumFractionDigits: 0}).format(n);
                 [money('ru', 1), money('ru', 3), money('ru', 5), money('ja', 5)].join('|')",
                "1 доллар США|3 доллара США|5 долларов США|5米ドル",
            ),
            // What has no name of its own is told in English.
            (
                "name('de', 'currency', 'BAM')",
                "Bosnia-Herzegovina Convertible Mark",
            ),
        ]);
    }

    #[test]
    fn a_language_with_two_scripts_is_written_in_the_one_asked_for() {
        check(&[(
            "const long = l => new Intl.DateTimeFormat(l,
                 {dateStyle: 'long', timeZone: 'UTC'}).format(0);
             [long('sr'), long('sr-Latn')].join()",
            "1. јануар 1970.,1. januar 1970.",
        )]);
    }
}
