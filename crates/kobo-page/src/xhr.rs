//! `XMLHttpRequest`, the older way for a script to load something.

pub mod event_source;

use crate::conv;
use crate::event::{Target, EVENT_TARGET, PROGRESS_EVENT, QUIET};
use crate::fetch::headers::{self, List};
use crate::fetch::load::{self, Answer, Ask, Credentials, News};
use crate::fetch::mime::{self, Mime};
use crate::fetch::{body, files};
use crate::handler::on;
use crate::idl::{illegal_this, need, op, ro, rw, Interface, INTERFACE};
use crate::page::page;
use crate::streams::{host_data, of};
use crate::url::Url;
use encoding_rs::{Encoding, UTF_8};
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::sync::Arc;
use std::time::Duration;

const UNSENT: u8 = 0;
const OPENED: u8 = 1;
const HEADERS_RECEIVED: u8 = 2;
const LOADING: u8 = 3;
const DONE: u8 = 4;

/// Milliseconds between two `progress` events.
const PACE: f64 = 50.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Default,
    Buffer,
    Blob,
    Document,
    Json,
    Text,
}
const WANTED: &[(&str, Wanted)] = &[
    ("", Wanted::Default),
    ("arraybuffer", Wanted::Buffer),
    ("blob", Wanted::Blob),
    ("document", Wanted::Document),
    ("json", Wanted::Json),
    ("text", Wanted::Text),
];

struct Xhr {
    state: u8,
    method: String,
    url: Option<Url>,
    headers: List,
    sync: bool,
    /// `send` has been called and there is more to come.
    sent: bool,
    timeout: u32,
    timer: Option<u32>,
    /// When it was sent, on the page's clock.
    since: f64,
    credentials: bool,
    wanted: Wanted,
    kind: Option<Mime>,
    upload: Obj,
    /// Somebody listened to the upload when it was sent.
    watched: bool,
    uploaded: bool,
    upload_size: usize,
    load: u64,
    /// `None` after an error, too.
    answer: Option<Answer>,
    received: f64,
    body: Vec<u8>,
    last_progress: f64,
    /// The size the last `progress` event told of.
    told: Option<usize>,
    /// What `response` or `responseXML` gave before.
    made: Option<Value>,
    /// The text of so many bytes of the body.
    text: Option<(usize, Value)>,
}
host_data!(
    Xhr,
    |s, m| {
        m.object(s.upload);
        s.made.iter().for_each(|v| m.value(*v));
        s.text.iter().for_each(|t| m.value(t.1));
    },
    |s| 500 + s.body.capacity()
);
struct Upload;
host_data!(Upload, |_s, _m| {});

pub static XHR_EVENT_TARGET: Interface = Interface {
    name: "XMLHttpRequestEventTarget",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        on("onloadstart"),
        on("onprogress"),
        on("onabort"),
        on("onerror"),
        on("onload"),
        on("ontimeout"),
        on("onloadend"),
    ],
    ..INTERFACE
};
pub static UPLOAD: Interface = Interface {
    name: "XMLHttpRequestUpload",
    parent: Some(&XHR_EVENT_TARGET),
    ..INTERFACE
};
pub static XHR: Interface = Interface {
    name: "XMLHttpRequest",
    parent: Some(&XHR_EVENT_TARGET),
    make: Some((0, make)),
    attrs: &[
        rw(
            "onreadystatechange",
            |vm, c| {
                this(vm, c.this)?;
                crate::handler::get(vm, c)
            },
            |vm, c| {
                this(vm, c.this)?;
                crate::handler::set(vm, c)
            },
        ),
        ro("readyState", |vm, c| {
            Ok(Value::from_usize(usize::from(this(vm, c.this)?.state)))
        }),
        rw(
            "timeout",
            |vm, c| Ok(Value::num(f64::from(this(vm, c.this)?.timeout))),
            set_timeout,
        ),
        rw(
            "withCredentials",
            |vm, c| Ok(this(vm, c.this)?.credentials.into()),
            |vm, c| {
                let v = c.arg(vm, 0);
                let on = vm.truthy(v);
                let x = this(vm, c.this)?;
                if x.sent || x.state > OPENED {
                    return Err(invalid_state(vm, "The request has been sent."));
                }
                x.credentials = on;
                Ok(Value::UNDEFINED)
            },
        ),
        ro("upload", |vm, c| Ok(this(vm, c.this)?.upload.into())),
        ro("responseURL", |vm, c| {
            let a = this(vm, c.this)?.answer.as_ref();
            let s = a.map(|a| a.url().to_string()).unwrap_or_default();
            Ok(vm.new_str(&s))
        }),
        ro("status", |vm, c| {
            let n = this(vm, c.this)?.answer.as_ref().map_or(0, |a| a.status);
            Ok(Value::from_usize(usize::from(n)))
        }),
        ro("statusText", |vm, c| {
            let a = this(vm, c.this)?.answer.as_ref();
            let s = a.map(|a| a.reason.clone()).unwrap_or_default();
            Ok(vm.new_str(&s))
        }),
        rw("responseType", get_type, set_type),
        ro("response", response),
        ro("responseText", response_text),
        ro("responseXML", response_xml),
    ],
    methods: &[
        op("open", 2, open),
        op("setRequestHeader", 2, set_header),
        op("send", 0, send),
        op("abort", 0, abort),
        op("getResponseHeader", 1, |vm, c| {
            this(vm, c.this)?;
            need(vm, c, 1)?;
            let n = c.arg(vm, 0);
            let n = headers::byte_string(vm, n)?;
            let v = this(vm, c.this)?.answer.as_ref().and_then(|a| a.header(&n));
            Ok(v.map_or(Value::NULL, |v| vm.new_str(&v)))
        }),
        op("getAllResponseHeaders", 0, all_headers),
        op("overrideMimeType", 1, |vm, c| {
            this(vm, c.this)?;
            need(vm, c, 1)?;
            let v = c.arg(vm, 0);
            let s = conv::text(vm, v)?.to_str();
            let x = this(vm, c.this)?;
            if x.state >= LOADING {
                return Err(invalid_state(vm, "The response is being read already."));
            }
            x.kind = Mime::parse(&s).or_else(|| Mime::parse("application/octet-stream"));
            Ok(Value::UNDEFINED)
        }),
    ],
    consts: &[
        ("UNSENT", UNSENT as u32),
        ("OPENED", OPENED as u32),
        ("HEADERS_RECEIVED", HEADERS_RECEIVED as u32),
        ("LOADING", LOADING as u32),
        ("DONE", DONE as u32),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &XHR_EVENT_TARGET);
    crate::idl::install(vm, &UPLOAD);
    let proto = crate::idl::install(vm, &XHR);
    if crate::workers::is_worker(vm) {
        // There are no documents in a worker. It can always be deleted.
        let name = vm.intern("responseXML");
        let _ = vm.delete(proto, name);
    }
    event_source::install(vm);
}

fn invalid_state(vm: &mut Vm, why: &str) -> kobo_js::Throw {
    crate::error::dom_error(vm, "InvalidStateError", why)
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor XMLHttpRequest requires 'new'"));
    }
    let proto = crate::idl::install(vm, &UPLOAD);
    let upload = vm.new_with(proto, Kind::host(Upload));
    vm.root(upload.into());
    let proto = page(vm).proto_for(c, &XHR).resolve(vm)?;
    let x = Xhr {
        state: UNSENT,
        method: String::new(),
        url: None,
        headers: List::new(),
        sync: false,
        sent: false,
        timeout: 0,
        timer: None,
        since: 0.0,
        credentials: false,
        wanted: Wanted::Default,
        kind: None,
        upload,
        watched: false,
        uploaded: false,
        upload_size: 0,
        load: 0,
        answer: None,
        received: 0.0,
        body: Vec::new(),
        last_progress: f64::NEG_INFINITY,
        told: None,
        made: None,
        text: None,
    };
    Ok(vm.new_with(proto, Kind::host(x)).into())
}
fn this(vm: &mut Vm, v: Value) -> Res<&mut Xhr> {
    if vm.host_data::<Xhr>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn object(vm: &mut Vm, v: Value) -> Res<Obj> {
    this(vm, v)?;
    Ok(v.as_object().expect("just looked"))
}
fn now(vm: &mut Vm) -> f64 {
    page(vm).time()
}

// ---- Events ----

fn changed(vm: &mut Vm, o: Obj) -> Res<()> {
    crate::event::fire(vm, Target::Obj(o), "readystatechange", QUIET).map(|_| ())
}
fn progress(vm: &mut Vm, at: Obj, kind: &str, loaded: usize, total: usize) -> Res<()> {
    let e = crate::event::trusted(
        vm,
        &PROGRESS_EVENT,
        kind,
        QUIET,
        &[
            ("lengthComputable", (total != 0).into()),
            ("loaded", Value::from_usize(loaded)),
            ("total", Value::from_usize(total)),
        ],
    );
    let mark = vm.mark();
    vm.root(e.into());
    crate::event::dispatch(vm, Target::Obj(at), e)?;
    vm.release(mark);
    Ok(())
}

// ---- The request ----

/// A frame that was taken out of the page asks for nothing any more.
fn has_window(vm: &mut Vm, o: Obj) -> Res<()> {
    let r = vm.realm_of(o);
    if !crate::frame::is_live(page(vm), r) {
        return Err(invalid_state(vm, "The window of the request is gone."));
    }
    Ok(())
}
fn open(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = object(vm, c.this)?;
    need(vm, c, 2)?;
    let (method, url) = (c.arg(vm, 0), c.arg(vm, 1));
    let method = headers::byte_string(vm, method)?;
    let url = conv::usv(vm, url)?.to_str();
    let wait = c.arg(vm, 2);
    let sync = c.argc > 2 && !vm.truthy(wait);
    let in_worker = crate::workers::is_worker(vm);
    let mut login = [None, None];
    for (i, l) in login.iter_mut().enumerate() {
        let v = c.arg(vm, 3 + i);
        if !v.is_nullish() {
            *l = Some(conv::usv(vm, v)?.to_str());
        }
    }
    has_window(vm, o)?;
    let method = match headers::method(&method) {
        Ok(m) => m,
        Err(why) => {
            let name = if mime::is_token(&method) {
                "SecurityError"
            } else {
                "SyntaxError"
            };
            return Err(crate::error::dom_error(vm, name, why));
        }
    };
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let charset = page(vm).dom.document(doc).map(|d| d.charset.clone());
    let encoding = charset
        .and_then(|c| Encoding::for_label(c.as_bytes()))
        .unwrap_or(UTF_8);
    let base = Url::parse(&base, None);
    let Some(mut url) = Url::parse_in(&url, base.as_ref(), encoding) else {
        let why = format!("'{url}' is not an address.");
        return Err(crate::error::dom_error(vm, "SyntaxError", &why));
    };
    crate::blob::hold(vm, &mut url);
    if url.host.is_some() {
        let [name, password] = login;
        if let Some(n) = name {
            url.set_username(&n);
        }
        if let Some(p) = password {
            url.set_password(&p);
        }
    }
    let x = of::<Xhr>(vm, o);
    if sync && !in_worker && (x.timeout != 0 || x.wanted != Wanted::Default) {
        return Err(crate::error::dom_error(
            vm,
            "InvalidAccessError",
            "A synchronous request can have neither a timeout nor a response type.",
        ));
    }
    stop(vm, o);
    let x = of::<Xhr>(vm, o);
    x.sent = false;
    x.watched = false;
    x.method = method;
    x.url = Some(url);
    x.sync = sync;
    x.headers.clear();
    forget(x);
    if x.state != OPENED {
        x.state = OPENED;
        changed(vm, o)?;
    }
    Ok(Value::UNDEFINED)
}
/// Drops the answer of the request before.
fn forget(x: &mut Xhr) {
    x.answer = None;
    x.body = Vec::new();
    x.made = None;
    x.text = None;
    x.last_progress = f64::NEG_INFINITY;
    x.told = None;
}
/// Ends what is going on at the network and the clock.
fn stop(vm: &mut Vm, o: Obj) {
    let x = of::<Xhr>(vm, o);
    let (id, timer) = (x.load, x.timer.take());
    load::cancel(vm, id);
    if let Some(t) = timer {
        crate::task::cancel(vm, t);
    }
}
fn set_header(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c.this)?;
    need(vm, c, 2)?;
    let (n, v) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = headers::byte_string(vm, n)?;
    let v = headers::byte_string(vm, v)?;
    let x = this(vm, c.this)?;
    if x.state != OPENED || x.sent {
        return Err(invalid_state(vm, "The request is not open."));
    }
    let v = headers::trim(&v);
    if !mime::is_token(&n) || !headers::is_value(v) {
        let why = "The header's name or value has characters that are not allowed.";
        return Err(crate::error::dom_error(vm, "SyntaxError", why));
    }
    if headers::is_forbidden_request_header(&n, v) {
        return Ok(Value::UNDEFINED);
    }
    match x.headers.iter_mut().find(|h| h.0.eq_ignore_ascii_case(&n)) {
        Some(h) => {
            h.1.push_str(", ");
            h.1.push_str(v);
        }
        None => x.headers.push((n, v.into())),
    }
    Ok(Value::UNDEFINED)
}
fn set_timeout(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = object(vm, c.this)?;
    let v = c.arg(vm, 0);
    let ms = conv::unsigned_long(vm, v)?;
    let in_worker = crate::workers::is_worker(vm);
    let x = of::<Xhr>(vm, o);
    if x.sync && x.state != UNSENT && !in_worker {
        return Err(crate::error::dom_error(
            vm,
            "InvalidAccessError",
            "A synchronous request cannot have a timeout.",
        ));
    }
    x.timeout = ms;
    if x.sent {
        set_timer(vm, o);
    }
    Ok(Value::UNDEFINED)
}
fn set_timer(vm: &mut Vm, o: Obj) {
    let past = now(vm);
    let x = of::<Xhr>(vm, o);
    let left = f64::from(x.timeout) - (past - x.since);
    let (ms, old) = (x.timeout, x.timer.take());
    if let Some(t) = old {
        crate::task::cancel(vm, t);
    }
    if ms != 0 {
        let t = crate::task::after(vm, left.max(0.0), timed_out, o.into());
        of::<Xhr>(vm, o).timer = Some(t);
    }
}
fn timed_out(vm: &mut Vm, v: Value) -> Res<()> {
    let o = object(vm, v)?;
    // Timers wait until everything that has arrived is dealt with, so a second
    // one lets an answer go first that came while a script kept the page busy.
    let t = crate::task::after(vm, 0.0, out_of_time, v);
    of::<Xhr>(vm, o).timer = Some(t);
    Ok(())
}
fn out_of_time(vm: &mut Vm, v: Value) -> Res<()> {
    let o = object(vm, v)?;
    let time = now(vm);
    let x = of::<Xhr>(vm, o);
    x.timer = None;
    let over = x.timeout != 0 && time - x.since >= f64::from(x.timeout);
    if !x.sent || !over {
        return Ok(());
    }
    stop(vm, o);
    failed(vm, o, "timeout")
}

/// What to send, and what type it has. A document says so in its own way.
fn payload(vm: &mut Vm, v: Value) -> Res<(Vec<u8>, Option<String>, bool)> {
    if let Some(n) = conv::as_node(vm, v) {
        let dom = &page(vm).dom;
        if dom.document(n).is_some() {
            if dom.is_html_doc(n) {
                let text = kobo_dom::write::outer_html(dom, n, &Default::default());
                let text = text.well_formed().to_str();
                return Ok((
                    text.into_bytes(),
                    Some("text/html;charset=UTF-8".into()),
                    true,
                ));
            }
            return match kobo_dom::write_xml::to_xml(dom, n, false) {
                Ok(t) => Ok((
                    t.well_formed().to_str().into_bytes(),
                    Some("application/xml;charset=UTF-8".into()),
                    true,
                )),
                Err(why) => Err(crate::error::dom_error(vm, "InvalidStateError", why)),
            };
        }
    }
    let special = v.as_object().is_some();
    let (bytes, kind) = body::extract_data(vm, v)?;
    let text = !special
        || kind
            .as_deref()
            .is_some_and(|k| k.contains(";charset=UTF-8"));
    Ok((bytes, kind, text))
}
fn send(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = object(vm, c.this)?;
    let v = c.arg(vm, 0);
    // The argument is converted before anything is looked at.
    let sent = if v.is_nullish() {
        None
    } else {
        Some(payload(vm, v)?)
    };
    has_window(vm, o)?;
    let x = of::<Xhr>(vm, o);
    if x.state != OPENED || x.sent {
        return Err(invalid_state(vm, "The request is not open."));
    }
    let mut list = x.headers.clone();
    let mut data = None;
    if let (false, Some((bytes, kind, text))) = (matches!(&*x.method, "GET" | "HEAD"), sent) {
        match headers::get(&list, "content-type") {
            None => {
                if let Some(k) = kind {
                    list.push(("Content-Type".into(), k));
                }
            }
            Some(own) if text => {
                if let Some(mut m) = Mime::parse(&own) {
                    let other = m
                        .param("charset")
                        .is_some_and(|c| !c.eq_ignore_ascii_case("utf-8"));
                    if other {
                        m.set_param("charset", "UTF-8");
                        headers::put(&mut list, "Content-Type", &m.write());
                    }
                }
            }
            Some(_) => {}
        }
        data = Some(Arc::new(bytes));
    }
    let upload = of::<Xhr>(vm, o).upload;
    let watched = page(vm)
        .listeners
        .get(&upload)
        .is_some_and(|l| !l.is_empty());
    let since = now(vm);
    let x = of::<Xhr>(vm, o);
    x.watched = watched && data.is_some() && !x.sync;
    x.uploaded = data.is_none();
    x.upload_size = data.as_ref().map_or(0, |d| d.len());
    x.sent = true;
    x.since = since;
    let Some(url) = x.url.clone() else {
        return Ok(Value::UNDEFINED);
    };
    let ask = Ask {
        method: x.method.clone(),
        headers: list,
        body: data,
        credentials: if x.credentials {
            Credentials::Include
        } else {
            Credentials::SameOrigin
        },
        watched: x.watched,
        initiator: "xmlhttprequest",
        ..Ask::get(url)
    };
    if x.sync {
        if !may_wait(vm) {
            let x = of::<Xhr>(vm, o);
            (x.sent, x.state) = (false, DONE);
            forget(x);
            let why = "The page's own rules do not allow it to wait for an answer.";
            return Err(crate::error::dom_error(vm, "NetworkError", why));
        }
        return send_now(vm, o, ask).map(|()| Value::UNDEFINED);
    }
    let size = x.upload_size;
    let tell_upload = x.watched && !x.uploaded;
    progress(vm, o, "loadstart", 0, 0)?;
    if tell_upload {
        progress(vm, upload, "loadstart", 0, size)?;
    }
    let x = of::<Xhr>(vm, o);
    if x.state != OPENED || !x.sent {
        return Ok(Value::UNDEFINED);
    }
    let id = load::start(vm, ask, tell, o.into());
    of::<Xhr>(vm, o).load = id;
    set_timer(vm, o);
    Ok(Value::UNDEFINED)
}
/// Whether the document whose scripts run now may stand still for a request.
/// A worker keeps nobody waiting.
fn may_wait(vm: &mut Vm) -> bool {
    let doc = page(vm).document;
    let Some(doc) = doc.filter(|_| !crate::workers::is_worker(vm)) else {
        return true;
    };
    crate::allow::may(vm, doc, "sync-xhr") && crate::document_policy::may_wait(vm, doc)
}
fn send_now(vm: &mut Vm, o: Obj, ask: Ask) -> Res<()> {
    let ms = of::<Xhr>(vm, o).timeout;
    let limit = (ms != 0).then(|| Duration::from_millis(u64::from(ms)));
    let got = if crate::workers::is_worker(vm) {
        crate::workers::wait_for(vm, o, ask, limit)?
    } else {
        let from = kobo_js::clock::now();
        let got = load::now(vm, ask, limit);
        crate::performance::waited(page(vm), kobo_js::clock::now() - from);
        got
    };
    answered(vm, o, got)
}
/// A request that was waited for is over.
pub fn answered(vm: &mut Vm, o: Obj, got: Result<(Answer, Vec<u8>), String>) -> Res<()> {
    let received = (vm.clock)();
    let x = of::<Xhr>(vm, o);
    x.sent = false;
    x.state = DONE;
    match got {
        Ok((answer, body)) => {
            x.received = received;
            x.answer = Some(answer);
            x.body = body;
            finished(vm, o)
        }
        Err(why) => {
            forget(x);
            let name = if why == "timed out" && of::<Xhr>(vm, o).timeout != 0 {
                "TimeoutError"
            } else {
                "NetworkError"
            };
            let why = format!("The request failed: {why}.");
            Err(crate::error::dom_error(vm, name, &why))
        }
    }
}
fn abort(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = object(vm, c.this)?;
    stop(vm, o);
    let x = of::<Xhr>(vm, o);
    if (x.state == OPENED && x.sent) || matches!(x.state, HEADERS_RECEIVED | LOADING) {
        failed(vm, o, "abort")?;
    }
    let x = of::<Xhr>(vm, o);
    if x.state == DONE {
        x.state = UNSENT;
        forget(x);
    }
    Ok(Value::UNDEFINED)
}

// ---- What comes back ----

/// The length the server announced, or zero.
/// The size that the site gave for the body, 0 when it cannot be compared with
/// what arrives because that was packed on the way.
fn announced(x: &Xhr) -> usize {
    let packed = x.answer.as_ref().and_then(|a| a.header("content-encoding"));
    if packed.is_some_and(|p| !p.trim().eq_ignore_ascii_case("identity")) {
        return 0;
    }
    let v = x.answer.as_ref().and_then(|a| a.header("content-length"));
    let v = v.unwrap_or_default();
    let mut all = v.split(',').map(str::trim);
    let first = all.next().unwrap_or("");
    if all.all(|s| s == first) && first.bytes().all(|b| b.is_ascii_digit()) {
        first.parse().unwrap_or(0)
    } else {
        0
    }
}
fn upload_done(vm: &mut Vm, o: Obj) -> Res<()> {
    let x = of::<Xhr>(vm, o);
    if x.uploaded {
        return Ok(());
    }
    x.uploaded = true;
    if !x.watched {
        return Ok(());
    }
    let (at, size) = (x.upload, x.upload_size);
    for kind in ["progress", "load", "loadend"] {
        progress(vm, at, kind, size, size)?;
    }
    Ok(())
}
fn tell(vm: &mut Vm, owner: Value, news: News) -> Res<()> {
    let o = object(vm, owner)?;
    match news {
        News::Sent(n) => {
            let time = now(vm);
            let x = of::<Xhr>(vm, o);
            // The end is only told of with the answer, for the host knows what
            // it handed on and not what has reached the other side.
            if n >= x.upload_size || x.uploaded || !x.watched || time - x.last_progress < PACE {
                return Ok(());
            }
            x.last_progress = time;
            let (at, size) = (x.upload, x.upload_size);
            progress(vm, at, "progress", n, size)
        }
        News::Head(answer, _) => {
            upload_done(vm, o)?;
            let received = (vm.clock)();
            let x = of::<Xhr>(vm, o);
            if x.state != OPENED || !x.sent {
                return Ok(());
            }
            x.received = received;
            x.answer = Some(answer);
            x.last_progress = f64::NEG_INFINITY;
            x.state = HEADERS_RECEIVED;
            changed(vm, o)
        }
        News::Data(d) => {
            let time = now(vm);
            let x = of::<Xhr>(vm, o);
            x.body.extend_from_slice(d);
            if time - x.last_progress < PACE {
                return Ok(());
            }
            x.last_progress = time;
            x.state = LOADING;
            changed(vm, o)?;
            let x = of::<Xhr>(vm, o);
            if x.state != LOADING {
                return Ok(());
            }
            let (loaded, total) = (x.body.len(), announced(x));
            x.told = Some(loaded);
            progress(vm, o, "progress", loaded, total)
        }
        News::Done => {
            stop(vm, o);
            let x = of::<Xhr>(vm, o);
            let (loaded, total) = (x.body.len(), announced(x));
            if x.told != Some(loaded) {
                progress(vm, o, "progress", loaded, total)?;
            }
            let x = of::<Xhr>(vm, o);
            x.state = DONE;
            x.sent = false;
            finished(vm, o)
        }
        News::Failed(_) => {
            stop(vm, o);
            failed(vm, o, "error")
        }
        News::Stopped => {
            stop(vm, o);
            failed(vm, o, "abort")
        }
    }
}
fn finished(vm: &mut Vm, o: Obj) -> Res<()> {
    let x = of::<Xhr>(vm, o);
    let (loaded, total) = (x.body.len(), announced(x));
    changed(vm, o)?;
    progress(vm, o, "load", loaded, total)?;
    progress(vm, o, "loadend", loaded, total)
}
/// Ends the request with an error, a timeout or because it was aborted.
fn failed(vm: &mut Vm, o: Obj, kind: &str) -> Res<()> {
    let x = of::<Xhr>(vm, o);
    x.state = DONE;
    x.sent = false;
    forget(x);
    changed(vm, o)?;
    let x = of::<Xhr>(vm, o);
    if !x.uploaded {
        x.uploaded = true;
        let at = x.upload;
        if x.watched {
            progress(vm, at, kind, 0, 0)?;
            progress(vm, at, "loadend", 0, 0)?;
        }
    }
    progress(vm, o, kind, 0, 0)?;
    progress(vm, o, "loadend", 0, 0)
}

// ---- Reading the answer ----

fn all_headers(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = this(vm, c.this)?;
    let mut list = x
        .answer
        .as_ref()
        .map(|a| headers::sorted(&a.headers))
        .unwrap_or_default();
    // In the order their names have in capitals, which old scripts rely on.
    list.sort_by_key(|h| h.0.to_ascii_uppercase());
    let mut s = String::new();
    for (n, v) in list {
        s.push_str(&format!("{n}: {v}\r\n"));
    }
    Ok(vm.new_str(&s))
}
fn get_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    let w = this(vm, c.this)?.wanted;
    let name = WANTED.iter().find(|x| x.1 == w).map_or("", |x| x.0);
    Ok(vm.new_str(name))
}
fn set_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c.this)?;
    let v = c.arg(vm, 0);
    let s = conv::text(vm, v)?.to_str();
    let Some(&(_, w)) = WANTED.iter().find(|x| x.0 == s) else {
        return Ok(Value::UNDEFINED);
    };
    // Workers have no documents.
    let in_worker = crate::workers::is_worker(vm);
    if w == Wanted::Document && in_worker {
        return Ok(Value::UNDEFINED);
    }
    let x = this(vm, c.this)?;
    if x.state >= LOADING {
        return Err(invalid_state(vm, "The response is being read already."));
    }
    if x.sync && x.state != UNSENT && !in_worker {
        return Err(crate::error::dom_error(
            vm,
            "InvalidAccessError",
            "A synchronous request cannot have a response type.",
        ));
    }
    x.wanted = w;
    Ok(Value::UNDEFINED)
}
fn own_mime(x: &Xhr) -> Mime {
    let v = x.answer.as_ref().and_then(|a| a.header("content-type"));
    mime::of_header(v.as_deref()).unwrap_or_else(|| Mime {
        kind: "text".into(),
        sub: "xml".into(),
        params: Vec::new(),
    })
}
fn final_mime(x: &Xhr) -> Mime {
    x.kind.clone().unwrap_or_else(|| own_mime(x))
}
fn final_charset(x: &Xhr) -> Option<&'static Encoding> {
    let own = own_mime(x);
    let label = x.kind.as_ref().and_then(|k| k.param("charset"));
    let label = label.or_else(|| own.param("charset"))?;
    Encoding::for_label(label.as_bytes())
}
fn text_of(vm: &mut Vm, o: Obj) -> Value {
    let x = of::<Xhr>(vm, o);
    if let Some((n, v)) = x.text {
        if n == x.body.len() {
            return v;
        }
    }
    let encoding = match final_charset(x) {
        Some(e) => e,
        None if x.wanted == Wanted::Default && final_mime(x).is_xml() => {
            crate::charset::encoding_of(&x.body, None, true, None)
        }
        None => UTF_8,
    };
    let n = x.body.len();
    let text = encoding.decode(&x.body).0.into_owned();
    let v = vm.new_str(&text);
    of::<Xhr>(vm, o).text = Some((n, v));
    v
}
fn response_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = object(vm, c.this)?;
    let x = of::<Xhr>(vm, o);
    if !matches!(x.wanted, Wanted::Default | Wanted::Text) {
        return Err(invalid_state(vm, "The response is not wanted as text."));
    }
    if x.state < LOADING || x.answer.is_none() {
        return Ok(vm.new_str(""));
    }
    Ok(text_of(vm, o))
}
fn response(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = object(vm, c.this)?;
    let x = of::<Xhr>(vm, o);
    if matches!(x.wanted, Wanted::Default | Wanted::Text) {
        return response_text(vm, c);
    }
    if x.state != DONE || x.answer.is_none() {
        return Ok(Value::NULL);
    }
    if let Some(v) = x.made {
        return Ok(v);
    }
    let v = match x.wanted {
        Wanted::Document => return document(vm, o),
        // The bytes are given away: nothing else can ask for them any more.
        Wanted::Buffer => {
            let bytes = std::mem::take(&mut x.body);
            vm.new_buffer(bytes).into()
        }
        Wanted::Blob => {
            let kind = final_mime(x).write();
            let bytes = std::mem::take(&mut x.body);
            files::blob(vm, bytes, &kind)
        }
        _ => {
            let text = UTF_8.decode_with_bom_removal(&x.body).0.into_owned();
            if text.is_empty() {
                return Ok(Value::NULL);
            }
            match crate::streams::caught(vm.parse_json(&text))? {
                Ok(v) => v,
                Err(_) => Value::NULL,
            }
        }
    };
    of::<Xhr>(vm, o).made = Some(v);
    Ok(v)
}
fn response_xml(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = object(vm, c.this)?;
    let x = of::<Xhr>(vm, o);
    if !matches!(x.wanted, Wanted::Default | Wanted::Document) {
        return Err(invalid_state(
            vm,
            "The response is not wanted as a document.",
        ));
    }
    if x.state != DONE || x.answer.is_none() {
        return Ok(Value::NULL);
    }
    document(vm, o)
}
fn document(vm: &mut Vm, o: Obj) -> Res<Value> {
    let x = of::<Xhr>(vm, o);
    if let Some(v) = x.made {
        return Ok(v);
    }
    let kind = final_mime(x);
    let html = kind.is_html();
    let right = kind.is_xml() || (html && x.wanted == Wanted::Document);
    if !right {
        return Ok(Value::NULL);
    }
    let encoding = match final_charset(x) {
        Some(e) => e,
        None => crate::charset::encoding_of(&x.body, None, !html, Some(UTF_8)),
    };
    let (text, encoding, _) = encoding.decode(&x.body);
    let text = text.into_owned();
    let url = x.answer.as_ref().map_or("", Answer::url).to_string();
    let essence = kind.essence();
    let modified = x
        .answer
        .as_ref()
        .and_then(|a| headers::get(&a.headers, "last-modified"));
    let received = x.received;
    let made = crate::parsing::read_document(vm, &text, &essence, &url, true);
    let v = match made {
        Some(doc) => {
            if let Some(d) = page(vm).dom.document_mut(doc) {
                d.charset = encoding.name().into();
            }
            crate::document::response_time(vm, doc, modified, received);
            let v = crate::parsing::wrap_document(vm, doc);
            vm.root(v);
            crate::changes::settle(vm)?;
            v
        }
        None => Value::NULL,
    };
    of::<Xhr>(vm, o).made = Some(v);
    Ok(v)
}
