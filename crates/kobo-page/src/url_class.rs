//! `URL` and `URLSearchParams`.

use crate::conv;
use crate::idl::{need, op, ro, rw, Interface, INTERFACE};
use crate::page::page;
use crate::url::Url;
use encoding_rs::UTF_8;
use kobo_dom::Text;
use kobo_js::atom::sym;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

struct Address {
    url: Url,
    /// Its `searchParams`, once somebody asked.
    params: Option<Obj>,
}
impl HostData for Address {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(o) = self.params {
            m.object(o);
        }
    }
}
/// Names and values, and the address whose query they are.
pub struct Params {
    pub list: Vec<(String, String)>,
    of: Option<Obj>,
}
impl HostData for Params {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        let pair = |p: &(String, String)| 50 + p.0.len() + p.1.len();
        100 + self.list.iter().map(pair).sum::<usize>()
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(o) = self.of {
            m.object(o);
        }
    }
}

const HREF: u32 = 0;
const ORIGIN: u32 = 1;
const PROTOCOL: u32 = 2;
const USERNAME: u32 = 3;
const PASSWORD: u32 = 4;
const HOST: u32 = 5;
const HOSTNAME: u32 = 6;
const PORT: u32 = 7;
const PATHNAME: u32 = 8;
const SEARCH: u32 = 9;
const HASH: u32 = 10;

pub static URL: Interface = Interface {
    name: "URL",
    make: Some((1, make_url)),
    attrs: &[
        rw("href", get, set).with(HREF),
        ro("origin", get).with(ORIGIN),
        rw("protocol", get, set).with(PROTOCOL),
        rw("username", get, set).with(USERNAME),
        rw("password", get, set).with(PASSWORD),
        rw("host", get, set).with(HOST),
        rw("hostname", get, set).with(HOSTNAME),
        rw("port", get, set).with(PORT),
        rw("pathname", get, set).with(PATHNAME),
        rw("search", get, set).with(SEARCH),
        ro("searchParams", search_params),
        rw("hash", get, set).with(HASH),
    ],
    methods: &[op("toJSON", 0, get), op("toString", 0, get)],
    statics: &[
        op("canParse", 1, parse).with(0),
        op("parse", 1, parse).with(1),
        crate::blob::URL_CREATE,
        crate::blob::URL_REVOKE,
    ],
    setup: Some(|vm, _, _, ctor| {
        // An address made here would be good for as long as a service worker
        // runs, which nobody can know.
        #[cfg(feature = "offline")]
        if crate::workers::is_service(vm) {
            for m in [crate::blob::URL_CREATE, crate::blob::URL_REVOKE] {
                let name = vm.intern(m.name);
                _ = vm.delete(ctor, name);
            }
        }
        if crate::workers::is_worker(vm) {
            return;
        }
        let global = vm.global;
        vm.def_value(global, "webkitURL", ctor.into(), attr::HIDDEN);
    }),
    ..INTERFACE
};
pub static URL_SEARCH_PARAMS: Interface = Interface {
    name: "URLSearchParams",
    make: Some((0, make_params)),
    attrs: &[ro("size", |vm, c| {
        Ok(Value::from_usize(params(vm, c.this)?.list.len()))
    })],
    methods: &[
        op("append", 2, append),
        op("delete", 1, delete),
        op("get", 1, find).with(0),
        op("getAll", 1, find).with(1),
        op("has", 1, has),
        op("set", 2, set_param),
        op("sort", 0, sort),
        op("toString", 0, |vm, c| {
            let s = crate::url::write_form(&params(vm, c.this)?.list, UTF_8);
            Ok(vm.new_str(&s))
        }),
    ],
    later: Some(|vm, i, proto| crate::pairs::install(vm, i, proto, pair_at)),
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &URL);
    crate::idl::install(vm, &URL_SEARCH_PARAMS);
}

pub fn is_url(vm: &Vm, v: Value) -> bool {
    vm.host_data::<Address>(v).is_some()
}
/// `USVString` as a Rust string.
fn usv(vm: &mut Vm, v: Value) -> Res<String> {
    Ok(conv::text(vm, v)?.to_str())
}

// ---- URL ----

fn this(vm: &mut Vm, v: Value) -> Res<&mut Address> {
    if vm.host_data::<Address>(v).is_none() {
        return crate::idl::illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn read(vm: &mut Vm, c: &Call) -> Res<Result<Url, String>> {
    need(vm, c, 1)?;
    let a = c.arg(vm, 0);
    let a = usv(vm, a)?;
    let base = c.arg(vm, 1);
    if base.is_undefined() {
        return Ok(Url::parse(&a, None).ok_or(a));
    }
    let base = usv(vm, base)?;
    Ok(match Url::parse(&base, None) {
        Some(b) => Url::parse(&a, Some(&b)).ok_or(a),
        None => Err(base),
    })
}
fn new_url(vm: &mut Vm, proto: Obj, url: Url) -> Value {
    let data = Address { url, params: None };
    vm.new_with(proto, Kind::host(data)).into()
}
fn make_url(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor URL requires 'new'"));
    }
    match read(vm, c)? {
        Ok(url) => {
            let proto = page(vm).proto_for(c, &URL).resolve(vm)?;
            Ok(new_url(vm, proto, url))
        }
        Err(a) => Err(vm.type_error(&format!("Invalid URL: '{a}'"))),
    }
}
fn parse(vm: &mut Vm, c: &Call) -> Res<Value> {
    let got = read(vm, c)?;
    Ok(match (c.data, got) {
        (0, got) => Value::bool(got.is_ok()),
        (_, Ok(url)) => {
            let proto = crate::idl::install(vm, &URL);
            new_url(vm, proto, url)
        }
        (_, Err(_)) => Value::NULL,
    })
}
/// One part of an address, by its number above. Links use this too.
pub fn part(u: &Url, which: u32) -> String {
    match which {
        ORIGIN => u.origin(),
        PROTOCOL => format!("{}:", u.scheme),
        USERNAME => u.username.clone(),
        PASSWORD => u.password.clone(),
        HOST => u.host_text(),
        HOSTNAME => u.hostname(),
        PORT => u.port_text(),
        PATHNAME => u.pathname(),
        SEARCH => u.search(),
        HASH => u.hash(),
        _ => u.href(),
    }
}
/// Changes one part, all but the whole and the origin.
pub fn set_part(u: &mut Url, which: u32, v: &str, encoding: &'static encoding_rs::Encoding) {
    match which {
        PROTOCOL => u.set_protocol(v),
        USERNAME => u.set_username(v),
        PASSWORD => u.set_password(v),
        HOST => u.set_host(v),
        HOSTNAME => u.set_hostname(v),
        PORT => u.set_port(v),
        PATHNAME => u.set_pathname(v),
        SEARCH => u.set_search(v, encoding),
        HASH => u.set_hash(v),
        _ => {}
    }
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = part(&this(vm, c.this)?.url, c.data);
    Ok(vm.new_str(&s))
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c.this)?;
    let v = c.arg(vm, 0);
    let v = usv(vm, v)?;
    let a = this(vm, c.this)?;
    if c.data == HREF {
        match Url::parse(&v, None) {
            Some(u) => a.url = u,
            None => return Err(vm.type_error(&format!("Invalid URL: '{v}'"))),
        }
    } else {
        set_part(&mut a.url, c.data, &v, UTF_8);
    }
    if matches!(c.data, HREF | SEARCH) {
        let query = a.url.query.clone().unwrap_or_default();
        if let Some(p) = a.params {
            params(vm, p.into())?.list = crate::url::parse_form(query.as_bytes());
        }
    }
    Ok(Value::UNDEFINED)
}
fn search_params(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = this(vm, c.this)?;
    if let Some(p) = a.params {
        return Ok(p.into());
    }
    let list = crate::url::parse_form(a.url.query.as_deref().unwrap_or("").as_bytes());
    let proto = crate::idl::install(vm, &URL_SEARCH_PARAMS);
    let data = Params {
        list,
        of: c.this.as_object(),
    };
    let o = vm.new_with(proto, Kind::host(data));
    this(vm, c.this)?.params = Some(o);
    Ok(o.into())
}

// ---- URLSearchParams ----

fn params(vm: &mut Vm, v: Value) -> Res<&mut Params> {
    if vm.host_data::<Params>(v).is_none() {
        return crate::idl::illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
/// The query as a form writes it, when the value is a `URLSearchParams`.
pub fn as_query(vm: &Vm, v: Value) -> Option<String> {
    vm.host_data::<Params>(v)
        .map(|p| crate::url::write_form(&p.list, UTF_8))
}
fn make_params(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor URLSearchParams requires 'new'"));
    }
    let init = c.arg(vm, 0);
    let mut list = Vec::new();
    if let Some(o) = init.as_object() {
        let method = vm.get(o, sym::ITERATOR)?;
        if method.is_nullish() {
            conv::record(vm, o, |vm, name, v| {
                let v = usv(vm, v)?;
                let name = name.to_str();
                // Names that become the same are one name, as in any object.
                match list.iter_mut().find(|(n, _)| *n == name) {
                    Some(p) => p.1 = v,
                    None => list.push((name, v)),
                }
                Ok(())
            })?;
        } else {
            for pair in conv::sequence(vm, init)? {
                vm.root(pair);
                let pair = conv::sequence(vm, pair)?;
                let [name, value] = pair[..] else {
                    return Err(vm.type_error("Each pair must have a name and a value."));
                };
                vm.root(name);
                vm.root(value);
                list.push((usv(vm, name)?, usv(vm, value)?));
            }
        }
    } else if !init.is_undefined() {
        let s = usv(vm, init)?;
        // Every pair has two texts of its own.
        let pairs = s.bytes().filter(|&b| b == b'&').count();
        vm.reserve(s.len() + pairs * 100)?;
        list = crate::url::parse_form(s.strip_prefix('?').unwrap_or(&s).as_bytes());
    }
    let proto = page(vm).proto_for(c, &URL_SEARCH_PARAMS).resolve(vm)?;
    let data = Params { list, of: None };
    Ok(vm.new_with(proto, Kind::host(data)).into())
}
fn pair_at(vm: &mut Vm, v: Value, i: usize) -> Res<Option<(Value, Value)>> {
    let Some((n, v)) = params(vm, v)?.list.get(i).cloned() else {
        return Ok(None);
    };
    let n = vm.new_str(&n);
    vm.root(n);
    Ok(Some((n, vm.new_str(&v))))
}
/// Writes a changed list back into the address it belongs to.
fn update(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = params(vm, c.this)?;
    if let Some(of) = p.of {
        let query = crate::url::write_form(&p.list, UTF_8);
        this(vm, of.into())?.url.query = (!query.is_empty()).then_some(query);
    }
    Ok(Value::UNDEFINED)
}
fn args(vm: &mut Vm, c: &Call, n: usize) -> Res<(String, Option<String>)> {
    params(vm, c.this)?;
    need(vm, c, n)?;
    let name = c.arg(vm, 0);
    let name = usv(vm, name)?;
    let value = c.arg(vm, 1);
    let value = if n < 2 && value.is_undefined() {
        None
    } else {
        Some(usv(vm, value)?)
    };
    Ok((name, value))
}
fn append(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (name, value) = args(vm, c, 2)?;
    params(vm, c.this)?
        .list
        .push((name, value.unwrap_or_default()));
    update(vm, c)
}
fn delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (name, value) = args(vm, c, 1)?;
    params(vm, c.this)?
        .list
        .retain(|(n, v)| *n != name || value.as_ref().is_some_and(|x| x != v));
    update(vm, c)
}
fn find(vm: &mut Vm, c: &Call) -> Res<Value> {
    params(vm, c.this)?;
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = usv(vm, name)?;
    let mut found: Vec<String> = Vec::new();
    for (n, v) in &params(vm, c.this)?.list {
        if *n == name {
            found.push(v.clone());
        }
    }
    if c.data == 0 {
        return Ok(found.first().map_or(Value::NULL, |s| vm.new_str(s)));
    }
    let mut all = Vec::new();
    for s in found {
        let v = vm.new_str(&s);
        all.push(vm.root(v));
    }
    Ok(vm.new_array(all).into())
}
fn has(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (name, value) = args(vm, c, 1)?;
    let list = &params(vm, c.this)?.list;
    let found = list
        .iter()
        .any(|(n, v)| *n == name && value.as_ref().is_none_or(|x| x == v));
    Ok(Value::bool(found))
}
fn set_param(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (name, value) = args(vm, c, 2)?;
    let value = value.unwrap_or_default();
    let list = &mut params(vm, c.this)?.list;
    match list.iter().position(|(n, _)| *n == name) {
        Some(i) => {
            list[i].1 = value;
            let mut at = 0;
            list.retain(|(n, _)| {
                at += 1;
                at <= i + 1 || *n != name
            });
        }
        None => list.push((name, value)),
    }
    update(vm, c)
}
fn sort(vm: &mut Vm, c: &Call) -> Res<Value> {
    // By sixteen-bit units, which puts some characters before others that have
    // a smaller number.
    params(vm, c.this)?
        .list
        .sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    update(vm, c)
}

/// An address given by a script, seen from the page. Throws a SyntaxError
/// when it is none.
pub fn resolved(vm: &mut Vm, address: &Text) -> Res<String> {
    match found(vm, address) {
        Some(u) => Ok(u),
        None => refuse(vm),
    }
}
/// The same without an error, for those that throw it in another window.
pub fn found(vm: &mut Vm, address: &Text) -> Option<String> {
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let encoding = crate::location::encoding_of(vm, doc);
    crate::url::resolve_in(&base, &address.to_str(), encoding)
}
pub fn refuse<T>(vm: &mut Vm) -> Res<T> {
    Err(crate::error::dom_error(
        vm,
        "SyntaxError",
        "The address is not valid.",
    ))
}
