//! Bodies: what may become one, and the methods that `Request` and `Response`
//! have in common for reading theirs.

use super::form_data;
use super::headers::Headers;
use super::mime::{self, Mime};
use super::{files, request, response};
use crate::conv;
use crate::idl::{op, ro, Attr, Method};
use crate::streams::readable::{self, Readable, State};
use crate::streams::{self, buffer, collect, hold, host_data, of};
use encoding_rs::UTF_8;
use kobo_js::data::ElemKind;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Throw, Value, Vm};
use std::sync::Arc;

#[derive(Default, Clone)]
pub struct Body {
    /// False for no body at all, which is not the same as an empty one.
    pub some: bool,
    /// All of it, when it is known. A stream may have been made of it since.
    pub data: Option<Arc<Vec<u8>>>,
    /// The stream a script sees, made when it first asks for one.
    pub stream: Option<Obj>,
    /// Read without a stream.
    pub used: bool,
}
impl Body {
    pub fn weigh(&self) -> usize {
        let share = |d: &Arc<Vec<u8>>| d.len() / Arc::strong_count(d);
        self.data.as_ref().map_or(0, share)
    }
    pub fn of(data: Vec<u8>) -> Body {
        Body {
            some: true,
            data: Some(Arc::new(data)),
            ..Body::default()
        }
    }
    pub fn from_stream(stream: Obj) -> Body {
        Body {
            some: true,
            stream: Some(stream),
            ..Body::default()
        }
    }
    pub fn trace(&self, m: &mut Marker) {
        if let Some(s) = self.stream {
            m.object(s);
        }
    }
    pub fn is_used(&self, vm: &mut Vm) -> bool {
        self.used || self.stream.is_some_and(|s| of::<Readable>(vm, s).disturbed)
    }
    /// Read already, or about to be.
    pub fn is_taken(&self, vm: &mut Vm) -> bool {
        self.is_used(vm) || self.stream.is_some_and(|s| readable::is_locked(vm, s))
    }
}

/// Makes a body of what a script gave for one, and says what type it has.
pub fn extract(vm: &mut Vm, v: Value) -> Res<(Body, Option<String>)> {
    if let Some(s) = readable::as_stream(vm, v) {
        if of::<Readable>(vm, s).disturbed || readable::is_locked(vm, s) {
            return Err(vm.type_error("The stream is being read already."));
        }
        return Ok((Body::from_stream(s), None));
    }
    let (data, kind) = extract_data(vm, v)?;
    Ok((Body::of(data), kind))
}
/// The same for everything but streams.
pub fn extract_data(vm: &mut Vm, v: Value) -> Res<(Vec<u8>, Option<String>)> {
    if v.as_object().is_some() {
        if let Some((bytes, kind)) = files::of(vm, v) {
            return Ok((bytes, (!kind.is_empty()).then_some(kind)));
        }
        if let Some(bytes) = buffer::source(vm, v)? {
            return Ok((bytes, None));
        }
        if let Some(entries) = form_data::entries(vm, v) {
            let (bytes, boundary) = form_data::write(vm, &entries, encoding_rs::UTF_8);
            let kind = format!("multipart/form-data; boundary={boundary}");
            return Ok((bytes, Some(kind)));
        }
        if let Some(query) = crate::url_class::as_query(vm, v) {
            let kind = "application/x-www-form-urlencoded;charset=UTF-8";
            return Ok((query.into_bytes(), Some(kind.into())));
        }
    }
    let text = conv::usv(vm, v)?.to_str();
    Ok((text.into_bytes(), Some("text/plain;charset=UTF-8".into())))
}

pub static ATTRS: &[Attr] = &[ro("body", stream), ro("bodyUsed", used)];
const ARRAY_BUFFER: u32 = 0;
const BLOB: u32 = 1;
const BYTES: u32 = 2;
const FORM_DATA: u32 = 3;
const JSON: u32 = 4;
const TEXT: u32 = 5;
pub static METHODS: &[Method] = &[
    op("arrayBuffer", 0, read).with(ARRAY_BUFFER),
    op("blob", 0, read).with(BLOB),
    op("bytes", 0, read).with(BYTES),
    op("formData", 0, read).with(FORM_DATA),
    op("json", 0, read).with(JSON),
    op("text", 0, read).with(TEXT),
    op("textStream", 0, text_stream),
];

/// The body of a request or a response, with its headers.
fn holder(vm: &mut Vm, v: Value) -> Option<(&mut Body, Obj)> {
    if vm.host_data::<response::Response>(v).is_some() {
        let r = vm.host_data_mut::<response::Response>(v)?;
        return Some((&mut r.body, r.headers));
    }
    let r = vm.host_data_mut::<request::Request>(v)?;
    Some((&mut r.body, r.headers))
}
fn stream(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((b, _)) = holder(vm, c.this) else {
        return crate::idl::illegal_this(vm);
    };
    if !b.some {
        return Ok(Value::NULL);
    }
    let b = b.clone();
    let s = as_stream(vm, &b)?;
    if let Some((b, _)) = holder(vm, c.this) {
        b.stream = Some(s);
    }
    Ok(s.into())
}
/// The body's stream, made now if there is none yet.
pub fn as_stream(vm: &mut Vm, b: &Body) -> Res<Obj> {
    if let Some(s) = b.stream {
        return Ok(s);
    }
    if b.used {
        // It looks as if the stream had been read, by a reader still on it.
        let s = streams::from_bytes(vm, Vec::new())?;
        of::<Readable>(vm, s).disturbed = true;
        readable::acquire(vm, s, false)?;
        return Ok(s);
    }
    let data = b.data.as_ref().map_or(Vec::new(), |d| d.to_vec());
    streams::from_bytes(vm, data)
}
fn used(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((b, _)) = holder(vm, c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let b = b.clone();
    Ok(b.is_used(vm).into())
}

/// A script waiting for a whole body.
struct Reading {
    promise: Obj,
    what: u32,
    kind: Option<Mime>,
    /// Where whoever's body it is comes from, whose kinds of objects it gives.
    realm: RealmId,
}
host_data!(Reading, |s, m| { m.object(s.promise) });

fn read(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::promised(vm, |vm| {
        let Some((b, headers)) = holder(vm, c.this) else {
            return crate::idl::illegal_this(vm);
        };
        let b = b.clone();
        if b.is_taken(vm) {
            return Err(vm.type_error("The body has been read already."));
        }
        let kind = super::headers::get(&of::<Headers>(vm, headers).list, "content-type");
        let kind = mime::of_header(kind.as_deref());
        let p = vm.new_promise();
        vm.root(p.into());
        let r = Reading {
            promise: p,
            what: c.data,
            kind,
            realm: c.this.as_object().map_or(vm.realm(), |o| vm.realm_of(o)),
        };
        let r = hold(vm, r);
        if let Some(s) = b.stream {
            collect::read_all(vm, s, finish, r.into())?;
        } else {
            if let (true, Some((b, _))) = (b.some, holder(vm, c.this)) {
                b.used = true;
            }
            // Nobody else holds the bytes as a rule, so they need no copy.
            let data = match holder(vm, c.this) {
                Some((x, _)) if b.some => {
                    drop(b);
                    x.data.take()
                }
                _ => None,
            };
            let data = data.map(|d| Arc::try_unwrap(d).unwrap_or_else(|d| d.to_vec()));
            finish(vm, r.into(), Ok(data.unwrap_or_default()))?;
        }
        Ok(p.into())
    })
}
/// The body as a stream of strings.
fn text_stream(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((b, _)) = holder(vm, c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let b = b.clone();
    if b.is_taken(vm) {
        return Err(vm.type_error("The body has been read already."));
    }
    let from = if b.some {
        let s = as_stream(vm, &b)?;
        if let Some((b, _)) = holder(vm, c.this) {
            b.stream = Some(s);
        }
        s
    } else {
        streams::from_bytes(vm, Vec::new())?
    };
    let state = hold(vm, Decoding(UTF_8.new_decoder_with_bom_removal()));
    let t = streams::transform::native(
        vm,
        streams::transform::Transformer::Native {
            state: state.into(),
            transform: |vm, state, chunk, controller| {
                let Some(view) = buffer::view(vm, chunk).filter(|v| v.kind == Some(ElemKind::U8))
                else {
                    return Err(vm.type_error("The stream gave something else than bytes."));
                };
                let bytes = buffer::slice(vm, view.buffer, view.offset, view.len);
                decode(vm, state, &bytes, false, controller)
            },
            flush: |vm, state, controller| decode(vm, state, &[], true, controller),
        },
    )?;
    let (out, into) = streams::transform::sides(vm, t);
    let p = streams::pipe::join(vm, from, into)?;
    streams::mark_handled(vm, p);
    Ok(out.into())
}
struct Decoding(encoding_rs::Decoder);
host_data!(Decoding, |_s, _m| {});
fn decode(vm: &mut Vm, state: Value, bytes: &[u8], last: bool, controller: Obj) -> Res<()> {
    let Some(d) = vm.host_data_mut::<Decoding>(state) else {
        return Ok(());
    };
    let room = d.0.max_utf8_buffer_length(bytes.len()).unwrap_or(16);
    let mut out = String::with_capacity(room);
    let _ = d.0.decode_to_string(bytes, &mut out, last);
    if out.is_empty() {
        return Ok(());
    }
    let v = vm.new_str(&out);
    vm.root(v);
    streams::transform::enqueue(vm, controller, v)
}

fn finish(vm: &mut Vm, state: Value, got: Result<Vec<u8>, Value>) -> Res<()> {
    let Some(r) = vm.host_data_mut::<Reading>(state) else {
        return Ok(());
    };
    let (p, what, kind, realm) = (r.promise, r.what, r.kind.take(), r.realm);
    vm.root(p.into());
    match streams::caught(match got {
        Ok(bytes) => vm.in_realm(realm, |vm| package(vm, what, kind.as_ref(), bytes)),
        Err(e) => Err(Throw(e)),
    })? {
        Ok(v) => {
            vm.root(v);
            vm.resolve_promise(p, v);
        }
        Err(e) => {
            vm.root(e);
            vm.reject_promise(p, e);
        }
    }
    Ok(())
}
fn package(vm: &mut Vm, what: u32, kind: Option<&Mime>, bytes: Vec<u8>) -> Res<Value> {
    Ok(match what {
        ARRAY_BUFFER => vm.new_buffer(bytes).into(),
        BYTES => vm.new_bytes(bytes).into(),
        BLOB => {
            let kind = kind.map_or(String::new(), Mime::write);
            files::blob(vm, bytes, &kind)
        }
        FORM_DATA => form_data::read(vm, kind, &bytes)?,
        JSON => vm.parse_json(&UTF_8.decode_with_bom_removal(&bytes).0)?,
        _ => vm.new_str(&UTF_8.decode_with_bom_removal(&bytes).0),
    })
}

/// Splits a body in two for `clone`. The first part goes back where it was.
pub fn split(vm: &mut Vm, b: &mut Body) -> Res<Body> {
    if let (Some(s), true) = (b.stream, b.some) {
        let (one, two) = streams::tee::tee(vm, s, true)?;
        b.stream = Some(one);
        return Ok(Body {
            stream: Some(two),
            ..b.clone()
        });
    }
    Ok(b.clone())
}
/// Hands a body on, so that the one it came from counts as read.
pub fn hand_on(vm: &mut Vm, from: Value) -> Res<Body> {
    let Some((b, _)) = holder(vm, from) else {
        return Ok(Body::default());
    };
    let b = b.clone();
    if !b.some {
        return Ok(b);
    }
    let Some(s) = b.stream else {
        if let Some((x, _)) = holder(vm, from) {
            x.used = true;
        }
        return Ok(b);
    };
    let t = streams::transform::native(
        vm,
        streams::transform::Transformer::Native {
            state: Value::UNDEFINED,
            transform: |vm, _, chunk, controller| {
                streams::transform::enqueue(vm, controller, chunk)
            },
            flush: |_, _, _| Ok(()),
        },
    )?;
    let (out, into) = streams::transform::sides(vm, t);
    let p = streams::pipe::join(vm, s, into)?;
    streams::mark_handled(vm, p);
    Ok(Body {
        stream: Some(out),
        ..b
    })
}
/// Whether a stream can still give something.
pub fn is_open(vm: &mut Vm, s: Obj) -> bool {
    readable::state(vm, s) == State::Readable
}
