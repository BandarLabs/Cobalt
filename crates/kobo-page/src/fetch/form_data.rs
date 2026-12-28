//! `FormData`, and how forms are written down for the network.

use super::files;
use super::mime::Mime;
use crate::conv;
use crate::idl::{illegal_this, need, op, Interface, INTERFACE};
use crate::page::page;
use crate::streams::host_data;
use encoding_rs::{Encoding, UTF_8};
use kobo_js::data::Kind;
use kobo_js::{Call, Res, Value, Vm};
use std::hash::{BuildHasher, Hasher};

#[derive(Clone)]
pub enum Entry {
    Text(String),
    /// A `File`.
    File(Value),
}
pub type Entries = Vec<(String, Entry)>;
struct FormData(Entries);
host_data!(FormData, |s, m| {
    for (_, e) in &s.0 {
        if let Entry::File(v) = e {
            m.value(*v);
        }
    }
});

pub static FORM_DATA: Interface = Interface {
    name: "FormData",
    make: Some((0, make)),
    methods: &[
        op("append", 2, put).with(0),
        op("delete", 1, |vm, c| {
            let n = name(vm, c)?;
            this(vm, c.this)?.0.retain(|e| e.0 != n);
            Ok(Value::UNDEFINED)
        }),
        op("get", 1, |vm, c| {
            let n = name(vm, c)?;
            let e = this(vm, c.this)?.0.iter().find(|e| e.0 == n).cloned();
            Ok(e.map_or(Value::NULL, |e| value(vm, &e.1)))
        }),
        op("getAll", 1, |vm, c| {
            let n = name(vm, c)?;
            let mut all = Vec::new();
            for e in this(vm, c.this)?.0.clone() {
                if e.0 == n {
                    let v = value(vm, &e.1);
                    all.push(vm.root(v));
                }
            }
            Ok(vm.new_array(all).into())
        }),
        op("has", 1, |vm, c| {
            let n = name(vm, c)?;
            Ok(this(vm, c.this)?.0.iter().any(|e| e.0 == n).into())
        }),
        op("set", 2, put).with(1),
    ],
    later: Some(|vm, i, proto| crate::pairs::install(vm, i, proto, pair_at)),
    ..INTERFACE
};

fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor FormData requires 'new'"));
    }
    let (form, button) = (c.arg(vm, 0), c.arg(vm, 1));
    let list = if form.is_undefined() {
        Entries::new()
    } else {
        crate::submit::entries_for_script(vm, form, button)?
    };
    let proto = page(vm).proto_for(c, &FORM_DATA).resolve(vm)?;
    Ok(vm.new_with(proto, Kind::host(FormData(list))).into())
}
/// A `FormData` with these entries.
pub fn new(vm: &mut Vm, list: Entries) -> Value {
    let proto = crate::idl::install(vm, &FORM_DATA);
    vm.new_with(proto, Kind::host(FormData(list))).into()
}
/// What is in a `FormData`, `None` for anything else.
pub fn entries(vm: &mut Vm, v: Value) -> Option<Entries> {
    vm.host_data::<FormData>(v).map(|f| f.0.clone())
}
fn this(vm: &mut Vm, v: Value) -> Res<&mut FormData> {
    if vm.host_data::<FormData>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn value(vm: &mut Vm, e: &Entry) -> Value {
    match e {
        Entry::Text(s) => vm.new_str(s),
        Entry::File(v) => *v,
    }
}
fn name(vm: &mut Vm, c: &Call) -> Res<String> {
    this(vm, c.this)?;
    need(vm, c, 1)?;
    let n = c.arg(vm, 0);
    Ok(conv::usv(vm, n)?.to_str())
}
fn put(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c.this)?;
    need(vm, c, 2)?;
    let (n, v) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = conv::usv(vm, n)?.to_str();
    let file_name = c.arg(vm, 2);
    let given = if file_name.is_undefined() {
        None
    } else {
        Some(conv::usv(vm, file_name)?.to_str())
    };
    let e = match (files::is_blob(vm, v), given) {
        (true, None) if files::name(vm, v).is_some() => Entry::File(v),
        (true, given) => {
            let name = given.as_deref().unwrap_or("blob");
            let f = files::renamed(vm, v, name).unwrap_or(v);
            Entry::File(vm.root(f))
        }
        (false, Some(_)) => {
            return Err(vm.type_error("Only a Blob can have a file name."));
        }
        (false, None) => Entry::Text(conv::usv(vm, v)?.to_str()),
    };
    let list = &mut this(vm, c.this)?.0;
    match list.iter().position(|x| x.0 == n) {
        Some(i) if c.data == 1 => {
            list[i].1 = e;
            let mut at = 0;
            list.retain(|x| {
                at += 1;
                at <= i + 1 || x.0 != n
            });
        }
        _ => list.push((n, e)),
    }
    Ok(Value::UNDEFINED)
}
fn file(vm: &mut Vm, bytes: Vec<u8>, kind: &str, name: &str) -> Entry {
    let f = files::file(vm, bytes, kind, name);
    Entry::File(vm.root(f))
}
fn pair_at(vm: &mut Vm, v: Value, i: usize) -> Res<Option<(Value, Value)>> {
    let Some((n, e)) = this(vm, v)?.0.get(i).cloned() else {
        return Ok(None);
    };
    let n = vm.new_str(&n);
    vm.root(n);
    Ok(Some((n, value(vm, &e))))
}

// ---- multipart/form-data ----

/// Ends every line with both characters, as mail does.
pub fn lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            c => out.push(c),
        }
    }
    out
}
fn escaped(s: &str) -> String {
    s.replace('\r', "%0D")
        .replace('\n', "%0A")
        .replace('"', "%22")
}
/// The entries as one body, and the line that separates them.
pub fn write(vm: &mut Vm, list: &Entries, encoding: &'static Encoding) -> (Vec<u8>, String) {
    // Seeded anew by the system, so that no content can guess it.
    let mut boundary = String::from("----formdata-");
    for i in 0..2u8 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u8(i);
        boundary.push_str(&format!("{:016x}", h.finish()));
    }
    let mut out = Vec::new();
    for (name, e) in list {
        let name = escaped(&lines(name));
        let head = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"");
        out.extend_from_slice(&encoding.encode(&head).0);
        match e {
            Entry::Text(s) => {
                out.extend(b"\r\n\r\n");
                out.extend_from_slice(&encoding.encode(&lines(s)).0);
            }
            Entry::File(v) => {
                let (bytes, kind) = files::of(vm, *v).unwrap_or_default();
                let file = escaped(&files::name(vm, *v).unwrap_or_default());
                let kind = if kind.is_empty() {
                    "application/octet-stream"
                } else {
                    &kind
                };
                let head = format!("; filename=\"{file}\"\r\nContent-Type: {kind}\r\n\r\n");
                out.extend_from_slice(&encoding.encode(&head).0);
                out.extend(bytes);
            }
        }
        out.extend(b"\r\n");
    }
    out.extend(format!("--{boundary}--\r\n").bytes());
    (out, boundary)
}
struct Part {
    name: String,
    file: Option<String>,
    kind: String,
    body: Vec<u8>,
}
/// Takes a body apart. `None` when it is not what it says.
fn parse(mut b: &[u8], boundary: &[u8]) -> Option<Vec<Part>> {
    let line = [b"--", boundary].concat();
    let inner = [b"\r\n", &line[..]].concat();
    let mut parts = Vec::new();
    // Mail lets something stand before the first line; browsers' forms do not.
    b = b.strip_prefix(b"\r\n").unwrap_or(b);
    loop {
        b = b.strip_prefix(&line[..])?;
        if let Some(end) = b.strip_prefix(b"--") {
            return (end.is_empty() || end.starts_with(b"\r\n")).then_some(parts);
        }
        // Mail programs may pad the line.
        while let [b' ' | b'\t', rest @ ..] = b {
            b = rest;
        }
        b = b.strip_prefix(b"\r\n")?;
        let mut name = None;
        let mut file = None;
        let mut kind = String::from("text/plain");
        loop {
            let end = find(b, b"\r\n")?;
            let (l, rest) = b.split_at(end);
            b = &rest[2..];
            if l.is_empty() {
                break;
            }
            let colon = l.iter().position(|&c| c == b':')?;
            let header = String::from_utf8_lossy(&l[..colon]).to_ascii_lowercase();
            let value = l[colon + 1..].trim_ascii();
            match &*header {
                "content-disposition" => {
                    (name, file) = disposition(value)?;
                }
                "content-type" => kind = value.iter().map(|&c| char::from(c)).collect(),
                _ => {}
            }
        }
        let end = find(b, &inner)?;
        parts.push(Part {
            name: name?,
            file,
            kind,
            body: b[..end].to_vec(),
        });
        b = &b[end + 2..];
    }
}
/// The name of an entry and that of its file.
fn disposition(v: &[u8]) -> Option<(Option<String>, Option<String>)> {
    let kind = b"form-data";
    let (start, mut v) = v.split_at_checked(kind.len())?;
    if !start.eq_ignore_ascii_case(kind) {
        return None;
    }
    let (mut name, mut file) = (None, None);
    loop {
        v = v.trim_ascii_start();
        if v.is_empty() {
            return Some((name, file));
        }
        v = v.strip_prefix(b";")?.trim_ascii_start();
        let equals = v.iter().position(|&c| c == b'=')?;
        let key = v[..equals].to_ascii_lowercase();
        v = &v[equals + 1..];
        let value = if let Some(rest) = v.strip_prefix(b"\"") {
            let (s, rest) = quoted(rest)?;
            v = rest;
            s
        } else {
            let end = v.iter().position(|&c| c == b';').unwrap_or(v.len());
            let s = String::from_utf8_lossy(v[..end].trim_ascii()).into_owned();
            v = &v[end..];
            s
        };
        match &*key {
            b"name" => name = Some(value),
            b"filename" => file = Some(value),
            _ => {}
        }
    }
}
fn quoted(v: &[u8]) -> Option<(String, &[u8])> {
    let end = v.iter().position(|&c| c == b'"')?;
    let s = UTF_8.decode_without_bom_handling(&v[..end]).0;
    let s = s
        .replace("%0A", "\n")
        .replace("%0D", "\r")
        .replace("%22", "\"");
    Some((s, &v[end + 1..]))
}
fn find(b: &[u8], what: &[u8]) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = b[from..].iter().position(|&c| c == what[0]) {
        if b[from + i..].starts_with(what) {
            return Some(from + i);
        }
        from += i + 1;
    }
    None
}
/// A body of this type as a `FormData`.
pub fn read(vm: &mut Vm, kind: Option<&Mime>, bytes: &[u8]) -> Res<Value> {
    let essence = kind.map(Mime::essence).unwrap_or_default();
    let list = match &*essence {
        "multipart/form-data" => {
            let boundary = kind.and_then(|k| k.param("boundary"));
            let boundary = boundary.map(|b| b.chars().map(|c| c as u8).collect::<Vec<_>>());
            let Some(parts) = boundary.and_then(|b| parse(bytes, &b)) else {
                return Err(vm.type_error("The body is not a form."));
            };
            let mut list = Entries::new();
            for p in parts {
                let e = match p.file {
                    Some(name) => file(vm, p.body, &p.kind, &name),
                    None => Entry::Text(UTF_8.decode_without_bom_handling(&p.body).0.into()),
                };
                list.push((p.name, e));
            }
            list
        }
        "application/x-www-form-urlencoded" => crate::url::parse_form(bytes)
            .into_iter()
            .map(|(n, v)| (n, Entry::Text(v)))
            .collect(),
        _ => return Err(vm.type_error("The body is not a form.")),
    };
    Ok(new(vm, list))
}
