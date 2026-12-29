//! `Request`

use super::body::{self, Body};
use super::headers::{self, Guard, Headers, List};
use super::load::{Ask, Credentials, Mode, Redirect, Referrer};
use super::policy;
use crate::conv;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::net::Rank;
use crate::page::page;
use crate::streams::{host_data, of};
use crate::url::Url;
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};

pub struct Request {
    pub method: String,
    pub url: Url,
    pub headers: Obj,
    pub body: Body,
    pub mode: Mode,
    pub credentials: Credentials,
    pub cache: &'static str,
    pub redirect: Redirect,
    pub referrer: Referrer,
    pub policy: &'static str,
    pub integrity: String,
    pub keepalive: bool,
    pub signal: Obj,
    #[cfg(feature = "offline")]
    pub cause: Cause,
}
/// What a request is for, as a service worker is told it. One that a script
/// makes is for nothing in particular.
#[cfg(feature = "offline")]
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Cause {
    pub dest: &'static str,
    pub reload: bool,
    pub history: bool,
    /// Another site leads to the page that it is for. A worker of the page's
    /// own that hands it on changes nothing about that, so that cookies which
    /// are for its own pages only stay where they are.
    pub crossed: bool,
    pub step: crate::cookies::Step,
    /// The same goes for what servers are told of those who have a hand in it:
    /// how near they are, and the origin that has sent a form.
    pub site: crate::net::Site,
    pub origin: Option<std::rc::Rc<str>>,
    /// Nobody hands it on: it is the page itself, asked for ahead.
    pub is_ahead: bool,
}
host_data!(
    Request,
    |s, m| {
        m.object(s.headers);
        m.object(s.signal);
        s.body.trace(m);
    },
    |s| 400 + s.body.weigh()
);

const METHOD: u32 = 0;
const URL: u32 = 1;
const HEADERS: u32 = 2;
const DESTINATION: u32 = 3;
const REFERRER: u32 = 4;
const POLICY: u32 = 5;
const MODE: u32 = 6;
const CREDENTIALS: u32 = 7;
const CACHE: u32 = 8;
const REDIRECT: u32 = 9;
const INTEGRITY: u32 = 10;
const KEEPALIVE: u32 = 11;
const RELOAD: u32 = 12;
const SIGNAL: u32 = 13;
const DUPLEX: u32 = 14;
const HISTORY: u32 = 15;

pub static REQUEST: Interface = Interface {
    name: "Request",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Request requires 'new'"));
        }
        need(vm, c, 1)?;
        let (input, init) = (c.arg(vm, 0), c.arg(vm, 1));
        let r = read(vm, input, init)?;
        let proto = page(vm).proto_for(c, &REQUEST).resolve(vm)?;
        Ok(vm.new_with(proto, Kind::host(r)).into())
    })),
    attrs: &[
        ro("method", get).with(METHOD),
        ro("url", get).with(URL),
        ro("headers", get).with(HEADERS),
        ro("destination", get).with(DESTINATION),
        ro("referrer", get).with(REFERRER),
        ro("referrerPolicy", get).with(POLICY),
        ro("mode", get).with(MODE),
        ro("credentials", get).with(CREDENTIALS),
        ro("cache", get).with(CACHE),
        ro("redirect", get).with(REDIRECT),
        ro("integrity", get).with(INTEGRITY),
        ro("keepalive", get).with(KEEPALIVE),
        ro("isReloadNavigation", get).with(RELOAD),
        ro("isHistoryNavigation", get).with(HISTORY),
        ro("signal", get).with(SIGNAL),
        ro("duplex", get).with(DUPLEX),
    ],
    methods: &[op("clone", 0, clone)],
    later: Some(|vm, _, proto| {
        crate::idl::members(vm, proto, body::ATTRS, body::METHODS);
    }),
    ..INTERFACE
};

pub const MODES: &[(&str, Mode)] = &[
    ("navigate", Mode::Navigate),
    ("same-origin", Mode::SameOrigin),
    ("no-cors", Mode::NoCors),
    ("cors", Mode::Cors),
];
pub const CREDENTIAL_MODES: &[(&str, Credentials)] = &[
    ("omit", Credentials::Omit),
    ("same-origin", Credentials::SameOrigin),
    ("include", Credentials::Include),
];
pub const REDIRECTS: &[(&str, Redirect)] = &[
    ("follow", Redirect::Follow),
    ("error", Redirect::Error),
    ("manual", Redirect::Manual),
];
pub const CACHES: &[(&str, &str)] = &[
    ("default", "default"),
    ("no-store", "no-store"),
    ("reload", "reload"),
    ("no-cache", "no-cache"),
    ("force-cache", "force-cache"),
    ("only-if-cached", "only-if-cached"),
];
fn name_of<T: PartialEq + Copy>(list: &[(&'static str, T)], v: T) -> &'static str {
    list.iter().find(|x| x.1 == v).map_or("", |x| x.0)
}

/// A member whose value must be one of a few words.
fn choice<T: Copy>(vm: &mut Vm, dict: Value, name: &str, of: &[(&str, T)]) -> Res<Option<T>> {
    let Some(v) = conv::member(vm, dict, name)? else {
        return Ok(None);
    };
    let s = conv::text(vm, v)?.to_str();
    match of.iter().find(|x| x.0 == s) {
        Some(x) => Ok(Some(x.1)),
        None => Err(vm.type_error(&format!("'{s}' is not a value for '{name}'."))),
    }
}

/// `RequestInit`
struct Init {
    /// `None` for null and for what is missing.
    body: Option<(Body, Option<String>)>,
    streamed: bool,
    cache: Option<&'static str>,
    credentials: Option<Credentials>,
    duplex: bool,
    headers: Option<List>,
    integrity: Option<String>,
    keepalive: Option<bool>,
    method: Option<String>,
    mode: Option<Mode>,
    redirect: Option<Redirect>,
    referrer: Option<String>,
    policy: Option<&'static str>,
    signal: Option<Value>,
    window: bool,
}
impl Init {
    fn read(vm: &mut Vm, d: Value) -> Res<Init> {
        let body = match conv::member(vm, d, "body")? {
            Some(v) if !v.is_null() => {
                vm.root(v);
                Some(body::extract(vm, v)?)
            }
            _ => None,
        };
        if let Some(s) = body.as_ref().and_then(|b| b.0.stream) {
            vm.root(s.into());
        }
        let cache = choice(vm, d, "cache", CACHES)?;
        let credentials = choice(vm, d, "credentials", CREDENTIAL_MODES)?;
        let duplex = choice(vm, d, "duplex", &[("half", true)])?.is_some();
        let headers = match conv::member(vm, d, "headers")? {
            Some(v) => {
                vm.root(v);
                Some(headers::read_init(vm, v)?)
            }
            None => None,
        };
        let integrity = match conv::member(vm, d, "integrity")? {
            Some(v) => Some(conv::text(vm, v)?.to_str()),
            None => None,
        };
        let keepalive = conv::member(vm, d, "keepalive")?.map(|v| vm.truthy(v));
        let method = match conv::member(vm, d, "method")? {
            Some(v) => Some(headers::byte_string(vm, v)?),
            None => None,
        };
        let mode = choice(vm, d, "mode", MODES)?;
        choice(
            vm,
            d,
            "priority",
            &[("high", ()), ("low", ()), ("auto", ())],
        )?;
        let redirect = choice(vm, d, "redirect", REDIRECTS)?;
        let referrer = match conv::member(vm, d, "referrer")? {
            Some(v) => Some(conv::usv(vm, v)?.to_str()),
            None => None,
        };
        let policies: Vec<_> = policy::NAMES.iter().map(|&n| (n, n)).collect();
        let policy = choice(vm, d, "referrerPolicy", &policies)?;
        let signal = conv::member(vm, d, "signal")?;
        if let Some(v) = signal {
            vm.root(v);
            if !v.is_null() {
                crate::abort::is_aborted(vm, v)?;
            }
        }
        let window = conv::member(vm, d, "window")?;
        if window.is_some_and(|w| !w.is_null()) {
            return Err(vm.type_error("The window of a request can only be null."));
        }
        Ok(Init {
            streamed: body.as_ref().is_some_and(|b| b.0.data.is_none()),
            body,
            cache,
            credentials,
            duplex,
            headers,
            integrity,
            keepalive,
            method,
            mode,
            redirect,
            referrer,
            policy,
            signal,
            window: window.is_some(),
        })
    }
    /// Whether it says anything about the request itself. Then what another
    /// request had from its page is not taken over.
    fn is_empty(&self) -> bool {
        !(self.body.is_some()
            || self.cache.is_some()
            || self.credentials.is_some()
            || self.duplex
            || self.headers.is_some()
            || self.integrity.is_some()
            || self.keepalive.is_some()
            || self.method.is_some()
            || self.mode.is_some()
            || self.redirect.is_some()
            || self.referrer.is_some()
            || self.policy.is_some()
            || self.signal.is_some()
            || self.window)
    }
}

/// What `new Request(input, init)` comes to, and `fetch(input, init)` too.
pub fn read(vm: &mut Vm, input: Value, init: Value) -> Res<Request> {
    let from = vm
        .host_data::<Request>(input)
        .is_some()
        .then(|| input.as_object())
        .flatten();
    let address = match from {
        Some(_) => String::new(),
        None => conv::usv(vm, input)?.to_str(),
    };
    let init = Init::read(vm, init)?;
    let mut r = match from {
        Some(o) => {
            let old = of::<Request>(vm, o);
            Request {
                method: old.method.clone(),
                url: old.url.clone(),
                headers: old.headers,
                body: Body::default(),
                signal: old.signal,
                referrer: old.referrer.clone(),
                integrity: old.integrity.clone(),
                #[cfg(feature = "offline")]
                cause: old.cause.clone(),
                ..*old
            }
        }
        None => {
            let doc = page(vm).doc();
            let base = crate::document::base_url(vm, doc);
            let base = Url::parse(&base, None);
            let Some(mut url) = Url::parse(&address, base.as_ref()) else {
                return Err(vm.type_error(&format!("'{address}' is not an address.")));
            };
            if url.has_credentials() {
                return Err(vm.type_error("The address holds a name and a password."));
            }
            crate::blob::hold(vm, &mut url);
            Request {
                method: "GET".into(),
                url,
                headers: Obj::NONE,
                body: Body::default(),
                mode: Mode::Cors,
                credentials: Credentials::SameOrigin,
                cache: "default",
                redirect: Redirect::Follow,
                referrer: Referrer::Client,
                policy: "",
                integrity: String::new(),
                keepalive: false,
                signal: Obj::NONE,
                #[cfg(feature = "offline")]
                cause: Cause::default(),
            }
        }
    };
    if !init.is_empty() {
        if r.mode == Mode::Navigate {
            r.mode = Mode::SameOrigin;
        }
        r.referrer = Referrer::Client;
        r.policy = "";
        #[cfg(feature = "offline")]
        {
            r.cause = Cause {
                dest: r.cause.dest,
                ..Cause::default()
            };
        }
    }
    if let Some(text) = &init.referrer {
        r.referrer = referrer(vm, text)?;
    }
    if let Some(p) = init.policy {
        r.policy = p;
    }
    if init.mode == Some(Mode::Navigate) {
        return Err(vm.type_error("Only the reader itself can navigate."));
    }
    r.mode = init.mode.unwrap_or(r.mode);
    r.credentials = init.credentials.unwrap_or(r.credentials);
    r.cache = init.cache.unwrap_or(r.cache);
    if r.cache == "only-if-cached" && r.mode != Mode::SameOrigin {
        return Err(vm.type_error("'only-if-cached' needs the mode 'same-origin'."));
    }
    r.redirect = init.redirect.unwrap_or(r.redirect);
    if let Some(i) = init.integrity.clone() {
        r.integrity = i;
    }
    r.keepalive = init.keepalive.unwrap_or(r.keepalive);
    if let Some(m) = &init.method {
        r.method = match headers::method(m) {
            Ok(m) => m,
            Err(why) => return Err(vm.type_error(why)),
        };
    }
    // The signal of its own follows the one given, or the old request's.
    let follows = match init.signal {
        Some(s) if s.is_null() => Vec::new(),
        Some(s) => vec![s],
        None if from.is_some() => vec![r.signal.into()],
        None => Vec::new(),
    };
    r.signal = crate::abort::dependent(vm, follows)?;
    let mut guard = Guard::Request;
    if r.mode == Mode::NoCors {
        if !matches!(&*r.method, "GET" | "HEAD" | "POST") {
            return Err(vm.type_error("The mode 'no-cors' does not allow the method."));
        }
        guard = Guard::RequestNoCors;
    }
    let old_list = match from {
        Some(_) => of::<Headers>(vm, r.headers).list.clone(),
        None => List::new(),
    };
    let own = headers::new(vm, List::new(), guard);
    r.headers = own;
    if init.headers.is_some() || !init.is_empty() || guard == Guard::RequestNoCors {
        headers::fill(vm, own, init.headers.clone().unwrap_or(old_list))?;
    } else {
        of::<Headers>(vm, own).list = old_list;
    }
    let old_body = match from {
        Some(o) => of::<Request>(vm, o).body.clone(),
        None => Body::default(),
    };
    let body_wanted = init.body.is_some() || old_body.some;
    if body_wanted && matches!(&*r.method, "GET" | "HEAD") {
        return Err(vm.type_error("A request that only reads cannot have a body."));
    }
    if let Some((b, kind)) = init.body {
        if init.streamed && !init.duplex {
            return Err(vm.type_error("A stream as the body needs the member 'duplex'."));
        }
        if let Some(k) = kind {
            if !headers::has(&of::<Headers>(vm, own).list, "content-type") {
                headers::fill(vm, own, vec![("Content-Type".into(), k)])?;
            }
        }
        r.body = b;
        if init.streamed && !matches!(r.mode, Mode::SameOrigin | Mode::Cors) {
            return Err(vm.type_error("A stream as the body needs the mode 'cors'."));
        }
    } else if old_body.some {
        if old_body.is_taken(vm) {
            return Err(vm.type_error("The request's body has been read already."));
        }
        r.body = body::hand_on(vm, input)?;
        if let Some(s) = r.body.stream {
            vm.root(s.into());
        }
    }
    Ok(r)
}
fn referrer(vm: &mut Vm, text: &str) -> Res<Referrer> {
    if text.is_empty() {
        return Ok(Referrer::None);
    }
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let Some(url) = crate::url::resolve(&base, text) else {
        return Err(vm.type_error(&format!("'{text}' is not an address.")));
    };
    let own = crate::windows::address(vm);
    if url == "about:client" || !crate::url::same_origin(&url, &own) {
        return Ok(Referrer::Client);
    }
    Ok(Referrer::Url(url))
}

fn this(vm: &mut Vm, v: Value) -> Res<&mut Request> {
    if vm.host_data::<Request>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c.this)?;
    let s = match c.data {
        HEADERS => return Ok(r.headers.into()),
        SIGNAL => return Ok(r.signal.into()),
        KEEPALIVE => return Ok(r.keepalive.into()),
        #[cfg(feature = "offline")]
        RELOAD => return Ok(r.cause.reload.into()),
        #[cfg(feature = "offline")]
        HISTORY => return Ok(r.cause.history.into()),
        #[cfg(feature = "offline")]
        DESTINATION => r.cause.dest.into(),
        #[cfg(not(feature = "offline"))]
        RELOAD | HISTORY => return Ok(Value::bool(false)),
        METHOD => r.method.clone(),
        URL => r.url.href(),
        REFERRER => match &r.referrer {
            Referrer::None => String::new(),
            Referrer::Client => "about:client".into(),
            Referrer::Url(u) => u.clone(),
        },
        POLICY => r.policy.into(),
        MODE => name_of(MODES, r.mode).into(),
        CREDENTIALS => name_of(CREDENTIAL_MODES, r.credentials).into(),
        CACHE => r.cache.into(),
        REDIRECT => name_of(REDIRECTS, r.redirect).into(),
        INTEGRITY => r.integrity.clone(),
        DUPLEX => "half".into(),
        _ => String::new(),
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
    let (headers, signal) = (r.headers, r.signal);
    let new = Request {
        method: r.method.clone(),
        url: r.url.clone(),
        body: two,
        referrer: r.referrer.clone(),
        integrity: r.integrity.clone(),
        #[cfg(feature = "offline")]
        cause: r.cause.clone(),
        ..*r
    };
    if let Some(s) = new.body.stream {
        vm.root(s.into());
    }
    let h = of::<Headers>(vm, headers);
    let (list, guard) = (h.list.clone(), h.guard);
    let headers = headers::new(vm, list, guard);
    let signal = crate::abort::dependent(vm, vec![signal.into()])?;
    let proto = crate::idl::install(vm, &REQUEST);
    let new = Request {
        headers,
        signal,
        ..new
    };
    Ok(vm.new_with(proto, Kind::host(new)).into())
}

/// The request as the network gets it.
pub fn ask(vm: &mut Vm, r: &Request) -> Ask {
    Ask {
        initiator: "fetch",
        method: r.method.clone(),
        url: r.url.clone(),
        headers: of::<Headers>(vm, r.headers).list.clone(),
        body: r.body.data.clone(),
        mode: r.mode,
        credentials: r.credentials,
        cache: r.cache,
        redirect: r.redirect,
        referrer: r.referrer.clone(),
        policy: r.policy,
        keepalive: r.keepalive,
        watched: false,
        rank: Rank::Usual,
        #[cfg(feature = "offline")]
        integrity: r.integrity.clone(),
        #[cfg(feature = "offline")]
        cause: r.cause.clone(),
    }
}
