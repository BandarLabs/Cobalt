//! `caches`: answers that a site keeps by itself and looks up again.

use super::shelf::{self, Asked, Bytes, Loosely, Shared, Wanted};
use crate::conv;
use crate::error::dom_error;
use crate::fetch::body::Body;
use crate::fetch::headers::{Guard, Headers};
use crate::fetch::load::{Answer, Kind};
use crate::fetch::request::{self, Request, REQUEST};
use crate::fetch::response::{self, Response};
use crate::idl::{
    illegal_this, members, need, new_object, op, promised, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::streams::{as_promise, collect, hold, host_data, is, of, react, resolved};
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};
use std::sync::Arc;

struct Cache(Shared);
crate::idl::plain_data!(Cache);

pub static CACHE_STORAGE: Interface = Interface {
    name: "CacheStorage",
    methods: &[
        op("match", 1, match_any),
        op("has", 1, |vm, c| {
            by_name(vm, c, |vm, origin, name| {
                Ok(shelf::find(vm, origin, name).is_some().into())
            })
        }),
        op("open", 1, |vm, c| {
            by_name(vm, c, |vm, origin, name| {
                let c = shelf::open(vm, origin, name.clone())?;
                Ok(new_object(vm, &CACHE, Cache(c)).into())
            })
        }),
        op("delete", 1, |vm, c| {
            by_name(vm, c, |vm, origin, name| {
                Ok(shelf::delete(vm, origin, name).into())
            })
        }),
        op("keys", 0, |vm, c| {
            answered(vm, |vm| {
                this_single(vm, c, &CACHE_STORAGE)?;
                let origin = super::origin(vm)?;
                let mut names = Vec::new();
                for c in shelf::all(vm, &origin) {
                    let name = conv::value(vm, &shelf::name(&c));
                    names.push(vm.root(name));
                }
                Ok(vm.new_array(names).into())
            })
        }),
    ],
    ..INTERFACE
};
pub static CACHE: Interface = Interface {
    name: "Cache",
    methods: &[
        op("match", 1, |vm, c| {
            answered(vm, |vm| {
                let s = this(vm, c.this)?;
                need(vm, c, 1)?;
                let (r, how) = (c.arg(vm, 0), c.arg(vm, 1));
                let how = loosely(vm, how)?;
                let Some(want) = wanted(vm, r, how)? else {
                    return Ok(Value::UNDEFINED);
                };
                let found = shelf::first(vm, &s, &want, how);
                Ok(give(vm, &s, found)?.unwrap_or(Value::UNDEFINED))
            })
        }),
        op("matchAll", 0, |vm, c| {
            answered(vm, |vm| {
                let s = this(vm, c.this)?;
                let mut out = Vec::new();
                for i in several(vm, c, &s)? {
                    if let Some(v) = give(vm, &s, Some(i))? {
                        out.push(v);
                    }
                }
                Ok(vm.new_array(out).into())
            })
        }),
        op("add", 1, |vm, c| {
            promised(vm, |vm| {
                let s = this(vm, c.this)?;
                need(vm, c, 1)?;
                let r = c.arg(vm, 0);
                add(vm, s, vec![r])
            })
        }),
        op("addAll", 1, |vm, c| {
            promised(vm, |vm| {
                let s = this(vm, c.this)?;
                need(vm, c, 1)?;
                let all = c.arg(vm, 0);
                let mut list = Vec::new();
                conv::each(vm, all, |vm, v| {
                    let v = info(vm, v)?;
                    list.push(v);
                    Ok(())
                })?;
                for &v in &list {
                    vm.root(v);
                }
                add(vm, s, list)
            })
        }),
        op("put", 2, |vm, c| {
            promised(vm, |vm| {
                let s = this(vm, c.this)?;
                need(vm, c, 2)?;
                put(vm, c, s)
            })
        }),
        op("delete", 1, |vm, c| {
            answered(vm, |vm| {
                let s = this(vm, c.this)?;
                need(vm, c, 1)?;
                let (r, how) = (c.arg(vm, 0), c.arg(vm, 1));
                let how = loosely(vm, how)?;
                let Some(want) = wanted(vm, r, how)? else {
                    return Ok(false.into());
                };
                Ok(shelf::remove(vm, &s, &want, how).into())
            })
        }),
        op("keys", 0, |vm, c| {
            answered(vm, |vm| {
                let s = this(vm, c.this)?;
                let mut out = Vec::new();
                for i in several(vm, c, &s)? {
                    if let Some(a) = shelf::asked(&s, i) {
                        out.push(request_of(vm, &a)?.into());
                    }
                }
                Ok(vm.new_array(out).into())
            })
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &CACHE);
    crate::idl::install(vm, &CACHE_STORAGE);
    let g = vm.global;
    let caches = ro("caches", |vm, _| Ok(the_one(vm, &CACHE_STORAGE).into()));
    members(vm, g, &[caches], &[]);
}

// ---- What the methods have in common ----

/// Gives a promise for what is known at once.
fn answered(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    let r = run(vm);
    Ok(as_promise(vm, r)?.into())
}
fn by_name(
    vm: &mut Vm,
    c: &Call,
    run: fn(&mut Vm, &str, &kobo_dom::Text) -> Res<Value>,
) -> Res<Value> {
    answered(vm, |vm| {
        this_single(vm, c, &CACHE_STORAGE)?;
        need(vm, c, 1)?;
        let name = c.arg(vm, 0);
        let name = conv::text(vm, name)?;
        let origin = super::origin(vm)?;
        run(vm, &origin, &name)
    })
}
fn this(vm: &mut Vm, v: Value) -> Res<Shared> {
    match vm.host_data::<Cache>(v) {
        Some(c) => Ok(c.0.clone()),
        None => illegal_this(vm),
    }
}
/// `CacheQueryOptions`
fn loosely(vm: &mut Vm, d: Value) -> Res<Loosely> {
    Ok(Loosely {
        method: conv::member_bool(vm, d, "ignoreMethod", false)?,
        search: conv::member_bool(vm, d, "ignoreSearch", false)?,
        vary: conv::member_bool(vm, d, "ignoreVary", false)?,
    })
}
/// `RequestInfo`: a request, or anything else as a text.
fn info(vm: &mut Vm, v: Value) -> Res<Value> {
    if is::<Request>(vm, v).is_some() {
        return Ok(v);
    }
    let text = conv::usv(vm, v)?;
    let v = conv::value(vm, &text);
    Ok(vm.root(v))
}
/// A request object for what a script gave for one.
fn as_request(vm: &mut Vm, v: Value) -> Res<Obj> {
    if let Some(o) = is::<Request>(vm, v) {
        return Ok(o);
    }
    let r = request::read(vm, v, Value::UNDEFINED)?;
    Ok(new_object(vm, &REQUEST, r))
}
/// What a request is looked up by. `None` for one that nothing can be found
/// for.
fn wanted(vm: &mut Vm, v: Value, how: Loosely) -> Res<Option<Wanted>> {
    let o = as_request(vm, v)?;
    let r = of::<Request>(vm, o);
    if r.method != "GET" && !how.method {
        return Ok(None);
    }
    let (url, headers) = (r.url.href(), r.headers);
    Ok(Some(Wanted {
        url,
        headers: of::<Headers>(vm, headers).list.clone(),
    }))
}
/// What the arguments of `matchAll` and `keys` name.
fn several(vm: &mut Vm, c: &Call, s: &Shared) -> Res<Vec<usize>> {
    let (r, how) = (c.arg(vm, 0), c.arg(vm, 1));
    let how = loosely(vm, how)?;
    if r.is_undefined() {
        return Ok(shelf::matching(vm, s, None, how));
    }
    Ok(match wanted(vm, r, how)? {
        Some(want) => shelf::matching(vm, s, Some(&want), how),
        None => Vec::new(),
    })
}
/// Throws for what the window or worker would not get from the network either.
fn give(vm: &mut Vm, s: &Shared, at: Option<usize>) -> Res<Option<Value>> {
    let Some(at) = at else {
        return Ok(None);
    };
    let Some((answer, body)) = shelf::answer(vm, s, at) else {
        return Ok(None);
    };
    if answer.is_hidden() {
        let real = answer.behind.as_deref();
        let came = real.and_then(|b| b.urls.last().map(|u| (u.clone(), b.headers.clone())));
        let asked = shelf::asked(s, at).map_or(String::new(), |a| a.url);
        let lets = came
            .is_none_or(|(came, headers)| crate::embedding::may_have(vm, &asked, &came, &headers));
        if !lets {
            return Err(vm.type_error("The other site does not say that it lends the answer."));
        }
    }
    let body = body.map_or(Body::default(), |b| Body {
        some: true,
        data: Some(b),
        ..Body::default()
    });
    let made = response::new(vm, answer, body, Guard::Immutable);
    Ok(Some(made.into()))
}
/// `caches.match`
fn match_any(vm: &mut Vm, c: &Call) -> Res<Value> {
    answered(vm, |vm| {
        this_single(vm, c, &CACHE_STORAGE)?;
        need(vm, c, 1)?;
        let (r, d) = (c.arg(vm, 0), c.arg(vm, 1));
        let r = info(vm, r)?;
        let how = loosely(vm, d)?;
        let name = match conv::member(vm, d, "cacheName")? {
            Some(v) => Some(conv::text(vm, v)?),
            None => None,
        };
        let origin = super::origin(vm)?;
        let Some(want) = wanted(vm, r, how)? else {
            return Ok(Value::UNDEFINED);
        };
        for s in shelf::all(vm, &origin) {
            if name.as_ref().is_some_and(|n| *n != shelf::name(&s)) {
                continue;
            }
            let found = shelf::first(vm, &s, &want, how);
            if let Some(v) = give(vm, &s, found)? {
                return Ok(v);
            }
        }
        Ok(Value::UNDEFINED)
    })
}

// ---- Between requests and what is kept of them ----

/// What is kept of a request.
pub fn asked_of(vm: &mut Vm, o: Obj) -> Asked {
    let r = of::<Request>(vm, o);
    let headers = r.headers;
    let a = Asked {
        url: r.url.href(),
        headers: Vec::new(),
        mode: r.mode,
        credentials: r.credentials,
        cache: r.cache,
        redirect: r.redirect,
        referrer: r.referrer.clone(),
        policy: r.policy,
        integrity: r.integrity.clone(),
        keepalive: r.keepalive,
        cause: r.cause.clone(),
    };
    let headers = of::<Headers>(vm, headers).list.clone();
    Asked { headers, ..a }
}
/// A request object that nobody can change, from what is kept of one.
fn request_of(vm: &mut Vm, a: &Asked) -> Res<Obj> {
    request_with(vm, a, "GET".into(), Body::default())
}
/// The same for one that may have had another method, and a body.
pub fn request_with(vm: &mut Vm, a: &Asked, method: String, body: Body) -> Res<Obj> {
    let Some(url) = crate::url::Url::parse(&a.url, None) else {
        return Err(vm.type_error("The address of the request cannot be read."));
    };
    let headers = crate::fetch::headers::new(vm, a.headers.clone(), Guard::Immutable);
    let signal = crate::abort::dependent(vm, Vec::new())?;
    let r = Request {
        method,
        url,
        headers,
        body,
        mode: a.mode,
        credentials: a.credentials,
        cache: a.cache,
        redirect: a.redirect,
        referrer: a.referrer.clone(),
        policy: a.policy,
        integrity: a.integrity.clone(),
        keepalive: a.keepalive,
        signal,
        cause: a.cause.clone(),
    };
    Ok(new_object(vm, &REQUEST, r))
}
/// Throws for a request whose answer cannot be kept.
fn check(vm: &mut Vm, o: Obj) -> Res<()> {
    let r = of::<Request>(vm, o);
    let (web, reads) = (r.url.scheme.starts_with("http"), r.method == "GET");
    if !web {
        return Err(vm.type_error("Only what comes over HTTP can be kept."));
    }
    if !reads {
        return Err(vm.type_error("Only answers to the method GET can be kept."));
    }
    Ok(())
}
/// An answer with all that is behind it, and its body.
pub fn answer_of(vm: &mut Vm, o: Obj) -> (Answer, Body) {
    let r = of::<Response>(vm, o);
    let headers = r.headers;
    let (kind, urls) = (r.kind, r.urls.clone());
    let mut a = Answer::new(kind, urls, r.status, &r.reason, Vec::new());
    let mut body = r.body.clone();
    if let Some(b) = r.behind.clone() {
        a.behind = Some(Box::new(b.0));
        body = b.1;
    }
    a.headers.clone_from(&of::<Headers>(vm, headers).list);
    (a, body)
}
/// Takes an answer to be kept, without its body. Throws for one that cannot be:
/// a part of something would later pass for the whole. A hidden one is always
/// kept, as a refusal would tell what it is; see [`Answer::behind`].
fn take(vm: &mut Vm, o: Obj) -> Res<(Answer, Body)> {
    let (a, body) = answer_of(vm, o);
    if a.status == 206 {
        return Err(vm.type_error("A part of an answer cannot be kept."));
    }
    if shelf::vary(&a.headers).iter().any(|n| n == "*") {
        let message = "An answer that varies with everything cannot be kept.";
        return Err(vm.type_error(message));
    }
    if body.is_taken(vm) {
        return Err(vm.type_error("The body has been read already."));
    }
    Ok((a, body))
}
pub fn mark_used(vm: &mut Vm, o: Obj) {
    let r = of::<Response>(vm, o);
    match &mut r.behind {
        Some(b) => b.1.used = b.1.some,
        None => r.body.used = r.body.some,
    }
}

// ---- Putting something in ----

/// Answers on their way into a cache, all of them together.
struct Adding {
    promise: Obj,
    cache: Shared,
    all: Vec<One>,
    /// How many are still awaited.
    left: usize,
}
struct One {
    asked: Asked,
    answer: Option<Answer>,
    body: Option<Bytes>,
}
host_data!(Adding, |s, m| { m.object(s.promise) });
/// One of them, for whoever is called when there is more of it.
struct Place(Obj, usize);
host_data!(Place, |s, m| { m.object(s.0) });

fn put(vm: &mut Vm, c: &Call, cache: Shared) -> Res<Value> {
    let (r, a) = (c.arg(vm, 0), c.arg(vm, 1));
    let r = info(vm, r)?;
    let Some(response) = is::<Response>(vm, a) else {
        return Err(vm.type_error("The answer is not a 'Response'."));
    };
    let r = as_request(vm, r)?;
    check(vm, r)?;
    let asked = asked_of(vm, r);
    let promise = vm.new_promise();
    vm.root(promise.into());
    let all = vec![One {
        asked,
        answer: None,
        body: None,
    }];
    let adding = Adding {
        promise,
        cache,
        all,
        left: 1,
    };
    let adding = hold(vm, adding);
    keep_answer(vm, adding, 0, response)?;
    Ok(promise.into())
}
/// Has the answer of one of them, and reads its body.
fn keep_answer(vm: &mut Vm, adding: Obj, i: usize, response: Obj) -> Res<()> {
    let (answer, body) = take(vm, response)?;
    let some = body.some;
    of::<Adding>(vm, adding).all[i].answer = Some(answer);
    if let (true, Some(stream)) = (some, body.stream) {
        let place = hold(vm, Place(adding, i));
        return collect::read_all(vm, stream, has_body, place.into());
    }
    mark_used(vm, response);
    let bytes = some.then(|| body.data.unwrap_or_default());
    body_came(vm, adding, i, bytes)
}
fn has_body(vm: &mut Vm, place: Value, got: Result<Vec<u8>, Value>) -> Res<()> {
    let Some(&Place(adding, i)) = vm.host_data::<Place>(place) else {
        return Ok(());
    };
    match got {
        Ok(bytes) => body_came(vm, adding, i, Some(Arc::new(bytes))),
        Err(e) => {
            let p = of::<Adding>(vm, adding).promise;
            vm.reject_promise(p, e);
            Ok(())
        }
    }
}
fn body_came(vm: &mut Vm, adding: Obj, i: usize, body: Option<Bytes>) -> Res<()> {
    let a = of::<Adding>(vm, adding);
    a.all[i].body = body;
    a.left = a.left.saturating_sub(1);
    if a.left > 0 {
        return Ok(());
    }
    let (promise, cache) = (a.promise, a.cache.clone());
    if !crate::streams::is_pending(vm, promise) {
        return Ok(());
    }
    let all = std::mem::take(&mut of::<Adding>(vm, adding).all);
    let all = all.into_iter();
    let all: Vec<_> = all
        .filter_map(|o| Some((o.asked, o.answer?, o.body)))
        .collect();
    let done = if shelf::has_doubles(&all) {
        // One would be lost without a word.
        let message = "Two of the requests are for the same thing.";
        Err(dom_error(vm, "InvalidStateError", message))
    } else {
        shelf::put(vm, &cache, all)
    };
    match done {
        Ok(()) => vm.resolve_promise(promise, Value::UNDEFINED),
        Err(t) if t.is_stopped() => return Err(t),
        Err(Throw(e)) => {
            vm.root(e);
            vm.reject_promise(promise, e);
        }
    }
    Ok(())
}
/// Gets all of these from the network and keeps them.
fn add(vm: &mut Vm, cache: Shared, list: Vec<Value>) -> Res<Value> {
    super::origin(vm)?;
    let mut requests = Vec::new();
    for v in list {
        let r = as_request(vm, v)?;
        check(vm, r)?;
        requests.push(r);
    }
    if requests.is_empty() {
        return Ok(resolved(vm, Value::UNDEFINED).into());
    }
    let promise = vm.new_promise();
    vm.root(promise.into());
    let mut all = Vec::new();
    for &r in &requests {
        let asked = asked_of(vm, r);
        all.push(One {
            asked,
            answer: None,
            body: None,
        });
    }
    let left = all.len();
    let adding = Adding {
        promise,
        cache,
        all,
        left,
    };
    let adding = hold(vm, adding);
    for (i, r) in requests.into_iter().enumerate() {
        let p = crate::fetch::get(vm, r.into(), Value::UNDEFINED);
        let p = as_promise(vm, p)?;
        let place = hold(vm, Place(adding, i));
        react(vm, p, Some(came), Some(failed), place.into());
    }
    Ok(promise.into())
}
fn came(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (place, v) = (vm.captured(c, 0), c.arg(vm, 0));
    let (Some(&Place(adding, i)), Some(o)) = (vm.host_data::<Place>(place), is::<Response>(vm, v))
    else {
        return Ok(Value::UNDEFINED);
    };
    let r = of::<Response>(vm, o);
    let fine = r.kind != Kind::Error && (200..300).contains(&r.status);
    let done = if fine {
        keep_answer(vm, adding, i, o)
    } else {
        Err(vm.type_error("An answer was not a good one."))
    };
    if let Err(t) = done {
        if t.is_stopped() {
            return Err(t);
        }
        vm.root(t.value());
        let p = of::<Adding>(vm, adding).promise;
        vm.reject_promise(p, t.value());
    }
    Ok(Value::UNDEFINED)
}
fn failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (place, e) = (vm.captured(c, 0), c.arg(vm, 0));
    if let Some(&Place(adding, _)) = vm.host_data::<Place>(place) {
        let p = of::<Adding>(vm, adding).promise;
        vm.reject_promise(p, e);
    }
    Ok(Value::UNDEFINED)
}
