//! `Response`

use super::body::{self, Body};
use super::headers::{self, Guard, Headers, List};
#[cfg(feature = "offline")]
use super::load::Behind;
use super::load::{Answer, Kind as Sort};
use crate::conv;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::page::page;
use crate::streams::{host_data, of};
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};

pub struct Response {
    pub kind: Sort,
    pub urls: Vec<String>,
    pub status: u16,
    pub reason: String,
    pub headers: Obj,
    pub body: Body,
    /// What no script may see of it, with the real body.
    #[cfg(feature = "offline")]
    pub behind: Option<Box<(Behind, Body)>>,
}
host_data!(
    Response,
    |s, m| {
        m.object(s.headers);
        s.body.trace(m);
        #[cfg(feature = "offline")]
        s.behind.iter().for_each(|b| b.1.trace(m));
    },
    |s| 400 + s.body.weigh() + s.weigh_behind()
);
impl Response {
    #[cfg(feature = "offline")]
    fn weigh_behind(&self) -> usize {
        self.behind.as_ref().map_or(0, |b| 400 + b.1.weigh())
    }
    #[cfg(not(feature = "offline"))]
    fn weigh_behind(&self) -> usize {
        0
    }
}

const TYPE: u32 = 0;
const URL: u32 = 1;
const REDIRECTED: u32 = 2;
const STATUS: u32 = 3;
const OK: u32 = 4;
const STATUS_TEXT: u32 = 5;
const HEADERS: u32 = 6;

pub static RESPONSE: Interface = Interface {
    name: "Response",
    make: Some((0, make)),
    attrs: &[
        ro("type", get).with(TYPE),
        ro("url", get).with(URL),
        ro("redirected", get).with(REDIRECTED),
        ro("status", get).with(STATUS),
        ro("ok", get).with(OK),
        ro("statusText", get).with(STATUS_TEXT),
        ro("headers", get).with(HEADERS),
    ],
    methods: &[op("clone", 0, clone)],
    statics: &[
        op("error", 0, |vm, _| {
            let a = Answer::hidden(Sort::Error, Vec::new());
            Ok(new(vm, a, Body::default(), Guard::Immutable).into())
        }),
        op("redirect", 1, redirect),
        op("json", 1, json),
    ],
    later: Some(|vm, _, proto| {
        crate::idl::members(vm, proto, body::ATTRS, body::METHODS);
    }),
    ..INTERFACE
};

/// The body of an answer that is hidden is hidden as well.
pub fn new(vm: &mut Vm, a: Answer, body: Body, guard: Guard) -> Obj {
    #[cfg(feature = "offline")]
    let (body, behind) = match a.behind {
        Some(b) => (Body::default(), Some(Box::new((*b, body)))),
        None => (body, None),
    };
    let headers = headers::new(vm, a.headers, guard);
    let proto = crate::idl::install(vm, &RESPONSE);
    let r = Response {
        kind: a.kind,
        urls: a.urls,
        status: a.status,
        reason: a.reason,
        headers,
        body,
        #[cfg(feature = "offline")]
        behind,
    };
    let o = vm.new_with(proto, Kind::host(r));
    vm.root(o.into());
    o
}

/// `ResponseInit`
struct Init {
    status: u16,
    reason: String,
    headers: List,
}
impl Init {
    fn read(vm: &mut Vm, d: Value) -> Res<Init> {
        let headers = match conv::member(vm, d, "headers")? {
            Some(v) => {
                vm.root(v);
                headers::read_init(vm, v)?
            }
            None => List::new(),
        };
        let status = match conv::member(vm, d, "status")? {
            Some(v) => conv::unsigned_short(vm, v)?,
            None => 200,
        };
        let reason = match conv::member(vm, d, "statusText")? {
            Some(v) => headers::byte_string(vm, v)?,
            None => String::new(),
        };
        Ok(Init {
            status,
            reason,
            headers,
        })
    }
}
fn build(vm: &mut Vm, init: Init, body: Option<(Body, Option<String>)>) -> Res<Response> {
    if !(200..600).contains(&init.status) {
        return Err(vm.range_error("The status must be between 200 and 599."));
    }
    let fine = |c: char| c == '\t' || (c >= ' ' && c != '\u{7f}');
    if !init.reason.chars().all(fine) {
        return Err(vm.type_error("The status text has characters that are not allowed."));
    }
    let headers = headers::new(vm, List::new(), Guard::Response);
    headers::fill(vm, headers, init.headers)?;
    let mut own = Body::default();
    if let Some((b, kind)) = body {
        if matches!(init.status, 204 | 205 | 304) {
            return Err(vm.type_error("A response with this status has no body."));
        }
        own = b;
        if let Some(k) = kind {
            if !headers::has(&of::<Headers>(vm, headers).list, "content-type") {
                headers::fill(vm, headers, vec![("Content-Type".into(), k)])?;
            }
        }
    }
    Ok(Response {
        kind: Sort::Default,
        urls: Vec::new(),
        status: init.status,
        reason: init.reason,
        headers,
        body: own,
        #[cfg(feature = "offline")]
        behind: None,
    })
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Response requires 'new'"));
    }
    let v = c.arg(vm, 0);
    let body = if v.is_nullish() {
        None
    } else {
        Some(body::extract(vm, v)?)
    };
    let init = c.arg(vm, 1);
    let init = Init::read(vm, init)?;
    let r = build(vm, init, body)?;
    let proto = page(vm).proto_for(c, &RESPONSE).resolve(vm)?;
    Ok(vm.new_with(proto, Kind::host(r)).into())
}
fn redirect(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let to = conv::usv(vm, v)?;
    let status = c.arg(vm, 1);
    let status = if status.is_undefined() {
        302
    } else {
        conv::unsigned_short(vm, status)?
    };
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let Some(url) = crate::url::resolve(&base, &to.to_str()) else {
        return Err(vm.type_error("The text is not an address."));
    };
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(vm.range_error("The status is not one of a redirect."));
    }
    let headers = vec![("Location".into(), url)];
    let a = Answer::new(Sort::Default, Vec::new(), status, "", headers);
    Ok(new(vm, a, Body::default(), Guard::Immutable).into())
}
fn json(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let text = vm.write_json(v)?;
    if text.is_undefined() {
        return Err(vm.type_error("The value has no JSON."));
    }
    vm.root(text);
    let text = conv::usv(vm, text)?.to_str();
    let init = c.arg(vm, 1);
    let init = Init::read(vm, init)?;
    let body = Body::of(text.into_bytes());
    let r = build(vm, init, Some((body, Some("application/json".into()))))?;
    let proto = crate::idl::install(vm, &RESPONSE);
    Ok(vm.new_with(proto, Kind::host(r)).into())
}

fn this(vm: &mut Vm, v: Value) -> Res<&mut Response> {
    if vm.host_data::<Response>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c.this)?;
    let s = match c.data {
        HEADERS => return Ok(r.headers.into()),
        STATUS => return Ok(Value::from_usize(usize::from(r.status))),
        OK => return Ok((200..300).contains(&r.status).into()),
        REDIRECTED => return Ok((r.urls.len() > 1).into()),
        STATUS_TEXT => r.reason.clone(),
        URL => r.urls.last().cloned().unwrap_or_default(),
        _ => match r.kind {
            Sort::Basic => "basic",
            Sort::Cors => "cors",
            Sort::Default => "default",
            Sort::Error => "error",
            Sort::Opaque => "opaque",
            Sort::OpaqueRedirect => "opaqueredirect",
        }
        .into(),
    };
    Ok(vm.new_str(&s))
}
fn clone(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut b = this(vm, c.this)?.body.clone();
    if b.is_taken(vm) {
        return Err(vm.type_error("The body has been read already."));
    }
    let two = body::split(vm, &mut b)?;
    let r = this(vm, c.this)?;
    r.body = b;
    let headers = r.headers;
    let (kind, urls) = (r.kind, r.urls.clone());
    let a = Answer::new(kind, urls, r.status, &r.reason, List::new());
    if let Some(s) = two.stream {
        vm.root(s.into());
    }
    let h = of::<Headers>(vm, headers);
    let (list, guard) = (h.list.clone(), h.guard);
    let o = new(vm, Answer { headers: list, ..a }, two, guard);
    #[cfg(feature = "offline")]
    if let Some(mut b) = this(vm, c.this)?.behind.clone() {
        if b.1.is_taken(vm) {
            return Err(vm.type_error("The body has been read already."));
        }
        let two = body::split(vm, &mut b.1)?;
        let head = b.0.clone();
        this(vm, c.this)?.behind = Some(b);
        of::<Response>(vm, o).behind = Some(Box::new((head, two)));
    }
    Ok(o.into())
}
