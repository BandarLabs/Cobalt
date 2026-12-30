//! `Headers`, and what may be in them.

use super::mime::{is_token, Mime};
use crate::conv;
use crate::idl::{illegal_this, need, op, Interface, INTERFACE};
use crate::page::page;
use crate::streams::host_data;
use kobo_js::atom::{sym, View};
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};

/// Names and values, in the order they were added. A character stands for a
/// byte.
pub type List = Vec<(String, String)>;

/// Who may change the headers, and which.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Guard {
    None,
    Immutable,
    Request,
    RequestNoCors,
    Response,
}
pub struct Headers {
    pub list: List,
    pub guard: Guard,
}
host_data!(Headers, |_s, _m| {});

pub static HEADERS: Interface = Interface {
    name: "Headers",
    make: Some((0, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Headers requires 'new'"));
        }
        let init = c.arg(vm, 0);
        let mut list = List::new();
        if !init.is_undefined() {
            list = read_init(vm, init)?;
        }
        let proto = page(vm).proto_for(c, &HEADERS).resolve(vm)?;
        let o = new_with(vm, proto, List::new(), Guard::None);
        fill(vm, o, list)?;
        Ok(o.into())
    })),
    methods: &[
        op("append", 2, |vm, c| {
            this(vm, c.this)?;
            need(vm, c, 2)?;
            let (n, v) = (c.arg(vm, 0), c.arg(vm, 1));
            let n = byte_string(vm, n)?;
            let v = byte_string(vm, v)?;
            append(vm, c.this, n, &v)?;
            Ok(Value::UNDEFINED)
        }),
        op("delete", 1, delete),
        op("get", 1, |vm, c| {
            let n = name(vm, c)?;
            let v = get(&this(vm, c.this)?.list, &n);
            Ok(v.map_or(Value::NULL, |v| text(vm, &v)))
        }),
        op("getSetCookie", 0, |vm, c| {
            let mut all = Vec::new();
            for (n, v) in this(vm, c.this)?.list.clone() {
                if n.eq_ignore_ascii_case("set-cookie") {
                    let v = text(vm, &v);
                    all.push(vm.root(v));
                }
            }
            Ok(vm.new_array(all).into())
        }),
        op("has", 1, |vm, c| {
            let n = name(vm, c)?;
            Ok(has(&this(vm, c.this)?.list, &n).into())
        }),
        op("set", 2, set),
    ],
    later: Some(|vm, i, proto| crate::pairs::install(vm, i, proto, pair_at)),
    ..INTERFACE
};

/// `ByteString`
pub fn byte_string(vm: &mut Vm, v: Value) -> Res<String> {
    let s = vm.to_string(v)?;
    let out = match vm.heap.view(s) {
        View::Latin1(b) => Some(b.iter().map(|&b| char::from(b)).collect()),
        View::Wide(u) => u
            .iter()
            .map(|&u| u8::try_from(u).ok().map(char::from))
            .collect(),
    };
    match out {
        Some(s) => Ok(s),
        None => Err(vm.type_error("The value has characters that are not bytes.")),
    }
}
/// Text that stands for bytes, as a value.
pub fn text(vm: &mut Vm, s: &str) -> Value {
    vm.new_str(s)
}
pub fn trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, '\t' | '\n' | '\r' | ' '))
}
pub fn is_value(s: &str) -> bool {
    !s.contains(['\0', '\n', '\r'])
}
/// The values under a name, joined.
pub fn get(list: &List, name: &str) -> Option<String> {
    let mut found = list
        .iter()
        .filter(|h| h.0.eq_ignore_ascii_case(name))
        .map(|h| h.1.as_str());
    let first = found.next()?.to_string();
    Some(found.fold(first, |a, b| a + ", " + b))
}
pub fn has(list: &List, name: &str) -> bool {
    list.iter().any(|h| h.0.eq_ignore_ascii_case(name))
}
pub fn put(list: &mut List, name: &str, value: &str) {
    match list.iter().position(|h| h.0.eq_ignore_ascii_case(name)) {
        Some(i) => {
            list[i].1 = value.into();
            let mut at = 0;
            list.retain(|h| {
                at += 1;
                at <= i + 1 || !h.0.eq_ignore_ascii_case(name)
            });
        }
        None => list.push((name.into(), value.into())),
    }
}
pub fn remove(list: &mut List, name: &str) {
    list.retain(|h| !h.0.eq_ignore_ascii_case(name));
}
/// Sorted by name and joined, except cookies, which each stand alone.
pub fn sorted(list: &List) -> List {
    let mut names: Vec<String> = list.iter().map(|h| h.0.to_ascii_lowercase()).collect();
    names.sort();
    names.dedup();
    let mut out = List::new();
    for n in names {
        if n == "set-cookie" {
            out.extend(
                list.iter()
                    .filter(|h| h.0.eq_ignore_ascii_case(&n))
                    .map(|h| (n.clone(), h.1.clone())),
            );
        } else if let Some(v) = get(list, &n) {
            out.push((n, v));
        }
    }
    out
}

// ---- What the standard forbids ----

fn is_forbidden_method(m: &str) -> bool {
    ["CONNECT", "TRACE", "TRACK"]
        .iter()
        .any(|x| m.eq_ignore_ascii_case(x))
}
/// Methods written in any case, the known ones in capitals. `None` for one
/// that is no name or not allowed; the message says which.
pub fn method(m: &str) -> Result<String, &'static str> {
    if !is_token(m) {
        return Err("The method is not a valid name.");
    }
    if is_forbidden_method(m) {
        return Err("The method is not allowed.");
    }
    let known = ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"];
    Ok(known
        .iter()
        .find(|x| m.eq_ignore_ascii_case(x))
        .map_or_else(|| m.to_string(), |x| (*x).to_string()))
}
/// Headers only the reader itself may send.
pub fn is_forbidden_request_header(name: &str, value: &str) -> bool {
    const NAMES: &[&str] = &[
        "accept-charset",
        "accept-encoding",
        "access-control-request-headers",
        "access-control-request-method",
        "access-control-request-private-network",
        "connection",
        "content-length",
        "cookie",
        "cookie2",
        "date",
        "dnt",
        "expect",
        "host",
        "keep-alive",
        "origin",
        "referer",
        "set-cookie",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "via",
    ];
    let name = name.to_ascii_lowercase();
    if NAMES.contains(&&*name) || name.starts_with("proxy-") || name.starts_with("sec-") {
        return true;
    }
    matches!(
        &*name,
        "x-http-method" | "x-http-method-override" | "x-method-override"
    ) && super::mime::split_header(value)
        .iter()
        .any(|m| is_forbidden_method(m))
}
fn is_forbidden_response_header(name: &str) -> bool {
    ["set-cookie", "set-cookie2"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}
/// Headers that may go to another site without asking it first.
pub fn is_safelisted(name: &str, value: &str) -> bool {
    if value.len() > 128 && value.chars().count() > 128 {
        return false;
    }
    let unsafe_byte = |c: char| (c < ' ' && c != '\t') || "\"():<>?@[\\]{}\u{7f}".contains(c);
    match &*name.to_ascii_lowercase() {
        "accept" => !value.contains(unsafe_byte),
        "accept-language" | "content-language" => value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " *,-.;=".contains(c)),
        "content-type" => {
            !value.contains(unsafe_byte)
                && Mime::parse(value).is_some_and(|m| {
                    matches!(
                        &*m.essence(),
                        "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
                    )
                })
        }
        "range" => is_simple_range(value),
        _ => false,
    }
}
fn is_simple_range(v: &str) -> bool {
    let Some((from, to)) = v.strip_prefix("bytes=").and_then(|v| v.split_once('-')) else {
        return false;
    };
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if from.is_empty() || !number(from) || !number(to) {
        return false;
    }
    match (from.parse::<u64>(), to.parse::<u64>()) {
        (Ok(a), Ok(b)) => a <= b,
        _ => to.is_empty(),
    }
}
/// Names of the headers another site has to agree to, sorted.
pub fn unsafe_names(list: &List) -> Vec<String> {
    let mut out = Vec::new();
    let mut size = 0;
    let mut safe = Vec::new();
    for (n, v) in list {
        if is_safelisted(n, v) {
            size += v.chars().count();
            safe.push(n.to_ascii_lowercase());
        } else {
            out.push(n.to_ascii_lowercase());
        }
    }
    if size > 1024 {
        out.extend(safe);
    }
    out.sort();
    out.dedup();
    out
}
fn is_no_cors_name(name: &str) -> bool {
    [
        "accept",
        "accept-language",
        "content-language",
        "content-type",
    ]
    .iter()
    .any(|n| name.eq_ignore_ascii_case(n))
}

// ---- The object ----

pub fn new(vm: &mut Vm, list: List, guard: Guard) -> Obj {
    let proto = crate::idl::install(vm, &HEADERS);
    new_with(vm, proto, list, guard)
}
fn new_with(vm: &mut Vm, proto: Obj, list: List, guard: Guard) -> Obj {
    let o = vm.new_with(proto, Kind::host(Headers { list, guard }));
    vm.root(o.into());
    o
}
fn this(vm: &mut Vm, v: Value) -> Res<&mut Headers> {
    if vm.host_data::<Headers>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
/// `HeadersInit`: a list of pairs or an object's own properties.
pub fn read_init(vm: &mut Vm, v: Value) -> Res<List> {
    let Some(o) = v.as_object() else {
        return Err(vm.type_error("The headers are neither a list nor an object."));
    };
    let mut list = List::new();
    let method = vm.get(o, sym::ITERATOR)?;
    if method.is_nullish() {
        for key in vm.own_keys(o)? {
            if !vm.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
                continue;
            }
            let n = vm.atom_value(key);
            let n = byte_string(vm, n)?;
            let v = vm.get(o, key)?;
            let v = byte_string(vm, v)?;
            match list.iter_mut().find(|h| h.0 == n) {
                Some(h) => h.1 = v,
                None => list.push((n, v)),
            }
        }
        return Ok(list);
    }
    for pair in conv::sequence(vm, v)? {
        let pair = conv::sequence(vm, pair)?;
        let [n, v] = pair[..] else {
            return Err(vm.type_error("Each header must have a name and a value."));
        };
        list.push((byte_string(vm, n)?, byte_string(vm, v)?));
    }
    Ok(list)
}
pub fn fill(vm: &mut Vm, o: Obj, list: List) -> Res<()> {
    for (n, v) in list {
        append(vm, o.into(), n, &v)?;
    }
    Ok(())
}
/// Whether a change is allowed. False means it is quietly left out.
fn check(vm: &mut Vm, o: Value, name: &str, value: &str) -> Res<bool> {
    if !is_token(name) {
        return Err(vm.type_error(&format!("'{name}' is not a valid name for a header.")));
    }
    if !is_value(value) {
        return Err(vm.type_error("The header's value has characters that are not allowed."));
    }
    match this(vm, o)?.guard {
        Guard::Immutable => Err(vm.type_error("These headers cannot be changed.")),
        Guard::Request => Ok(!is_forbidden_request_header(name, value)),
        Guard::Response => Ok(!is_forbidden_response_header(name)),
        Guard::None | Guard::RequestNoCors => Ok(true),
    }
}
fn append(vm: &mut Vm, o: Value, name: String, value: &str) -> Res<()> {
    let value = trim(value);
    if !check(vm, o, &name, value)? {
        return Ok(());
    }
    let h = this(vm, o)?;
    if h.guard == Guard::RequestNoCors {
        let all = match get(&h.list, &name) {
            Some(old) => format!("{old}, {value}"),
            None => value.into(),
        };
        if !is_no_cors_name(&name) || !is_safelisted(&name, &all) {
            return Ok(());
        }
    }
    // A name keeps the case it was first written in.
    let name = h
        .list
        .iter()
        .find(|x| x.0.eq_ignore_ascii_case(&name))
        .map_or(name, |x| x.0.clone());
    h.list.push((name, value.into()));
    drop_privileged(h);
    Ok(())
}
/// `Range` is only kept while nothing but the reader has touched it.
fn drop_privileged(h: &mut Headers) {
    if h.guard == Guard::RequestNoCors {
        remove(&mut h.list, "range");
    }
}
fn name(vm: &mut Vm, c: &Call) -> Res<String> {
    this(vm, c.this)?;
    need(vm, c, 1)?;
    let n = c.arg(vm, 0);
    let n = byte_string(vm, n)?;
    if is_token(&n) {
        return Ok(n);
    }
    Err(vm.type_error(&format!("'{n}' is not a valid name for a header.")))
}
fn delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = name(vm, c)?;
    if !check(vm, c.this, &n, "")? {
        return Ok(Value::UNDEFINED);
    }
    let h = this(vm, c.this)?;
    if h.guard == Guard::RequestNoCors && !is_no_cors_name(&n) && !n.eq_ignore_ascii_case("range") {
        return Ok(Value::UNDEFINED);
    }
    remove(&mut h.list, &n);
    drop_privileged(h);
    Ok(Value::UNDEFINED)
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c.this)?;
    need(vm, c, 2)?;
    let (n, v) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = byte_string(vm, n)?;
    let v = byte_string(vm, v)?;
    let v = trim(&v);
    if !check(vm, c.this, &n, v)? {
        return Ok(Value::UNDEFINED);
    }
    let h = this(vm, c.this)?;
    if h.guard == Guard::RequestNoCors && (!is_no_cors_name(&n) || !is_safelisted(&n, v)) {
        return Ok(Value::UNDEFINED);
    }
    put(&mut h.list, &n, v);
    drop_privileged(h);
    Ok(Value::UNDEFINED)
}
fn pair_at(vm: &mut Vm, v: Value, i: usize) -> Res<Option<(Value, Value)>> {
    let list = &this(vm, v)?.list;
    if i == usize::MAX {
        return Ok(None);
    }
    let Some((n, v)) = sorted(list).into_iter().nth(i) else {
        return Ok(None);
    };
    let n = text(vm, &n);
    vm.root(n);
    Ok(Some((n, text(vm, &v))))
}
