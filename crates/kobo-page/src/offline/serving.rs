//! `FetchEvent` and `respondWith`: a request of a page gets to its worker, and
//! the worker's answer to the page.

use super::cache;
use super::events::{self, Sort, What, FETCH};
use super::registry::{self, registry};
use super::shelf::Asked;
use crate::error::dom_error;
use crate::event::{self, CANCELABLE};
use crate::fetch::body::Body;
use crate::fetch::load::{Credentials, Kind, Redirect, Referrer};
use crate::fetch::request::Cause;
use crate::fetch::response::Response;
use crate::net::{mismatch, Arrival, Caught, Mode, Request, Step};
use crate::page::page;
use crate::streams::readable::{self, Got};
use crate::streams::{buffer, hold, host_data, is, mark_handled, of, react, resolved};
use crate::task;
use kobo_js::{Call, Obj, RealmId, Res, Value, Vm};

/// What a worker still has to give of an answer.
struct Feed {
    wire: u64,
    event: u32,
    stream: Obj,
    reader: Obj,
}
host_data!(Feed, |s, m| {
    m.object(s.stream);
    m.object(s.reader);
});

/// Tells the workers of the requests that have come for them.
pub fn look(vm: &mut Vm) {
    let wire = page(vm).wire.clone();
    let (new, gone) = wire.borrow_mut().newly_caught();
    for id in new {
        let version = wire.borrow().caught(id).map(|c| c.by.version);
        let Some(version) = version else { continue };
        if !events::send(vm, version, What::Fetch(id)) {
            wire.borrow_mut().pass_on(id);
        }
    }
    for id in gone {
        let feeds = &mut registry(page(vm)).feeds;
        let Some(at) = feeds.iter().position(|f| f.0 == id) else {
            continue;
        };
        let (_, r, feed) = feeds.swap_remove(at);
        vm.root(feed.into());
        task::queue_in(vm, r, nobody_wants, feed.into());
    }
}

// ---- The event ----

/// The headers that say who asks and what for, which a worker finds in the
/// other members of a request.
fn is_told_otherwise(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(&*name, "referer" | "origin" | "cookie") || name.starts_with("sec-")
}
fn about(c: &Caught) -> Asked {
    if let Some(a) = &c.by.about {
        return (**a).clone();
    }
    let r: &Request = &c.request;
    let headers = r.headers.iter().filter(|h| !is_told_otherwise(&h.0));
    let is_page = r.step != Step::No;
    let credentials = match r.mode {
        Mode::Cors if !r.includes => Credentials::SameOrigin,
        Mode::SameOrigin => Credentials::SameOrigin,
        _ => Credentials::Include,
    };
    Asked {
        url: r.url.clone() + &c.by.hash,
        headers: headers.cloned().collect(),
        mode: r.mode,
        credentials,
        cache: "default",
        redirect: match is_page {
            true => Redirect::Manual,
            false => Redirect::Follow,
        },
        referrer: match r.referrer() {
            Some(u) => Referrer::Url(u.into()),
            None => Referrer::None,
        },
        policy: r.policy,
        integrity: String::new(),
        keepalive: r.report,
        cause: Cause {
            dest: r.dest,
            ..Cause::default()
        },
    }
}
/// The event for a request on the wire. `handled` is its promise of the same
/// name.
pub fn event(vm: &mut Vm, wire: u64, handled: Obj) -> Res<Obj> {
    let wire_of = page(vm).wire.clone();
    let found = wire_of.borrow().caught(wire).map(|c| {
        let is_page = c.request.step != Step::No;
        let body = c.request.body.clone();
        let method = c.request.method.clone();
        let post = !matches!(&*method, "GET" | "HEAD") && !body.is_empty();
        let body = Body {
            some: post,
            data: post.then_some(body),
            ..Body::default()
        };
        (about(c), method, body, c.by.realm, c.by.is_other, is_page)
    });
    let Some((asked, method, body, from, is_other, is_page)) = found else {
        return Err(vm.type_error("Nobody waits for the answer any more."));
    };
    let request = cache::request_with(vm, &asked, method, body)?;
    vm.root(request.into());
    let p = page(vm);
    let client = match is_page {
        true => None,
        false => registry::client(p, from).map(|c| c.id.clone()),
    };
    let next = is_other.then(crate::misc::random_uuid);
    if let Some(id) = &next {
        registry(p).reserved.insert(wire, id.clone());
    }
    let mut text = |s: Option<String>| {
        let v = vm.new_str(&s.unwrap_or_default());
        vm.root(v)
    };
    let (client, next) = (text(client), text(next));
    let none = resolved(vm, Value::UNDEFINED);
    vm.root(none.into());
    let fields = [
        ("request", request.into()),
        ("preloadResponse", none.into()),
        ("clientId", client),
        ("resultingClientId", next),
        ("handled", handled.into()),
    ];
    Ok(event::trusted(vm, &FETCH, "fetch", CANCELABLE, &fields))
}

// ---- The answer ----

/// `respondWith`
pub fn respond(vm: &mut Vm, id: u32, v: Value) -> Res<()> {
    let e = events::event(page(vm), id);
    let fine = e.filter(|e| e.is_sent && !e.is_answered);
    let Some(e) = fine else {
        let message = "The event was answered already, or is over.";
        return Err(dom_error(vm, "InvalidStateError", message));
    };
    e.is_answered = true;
    if let Some(o) = e.object {
        event::stop_now(vm, o);
    }
    let p = events::extend(vm, id, v);
    // It lasts for as long as there is more of the answer to be given.
    events::hold(vm, id);
    react(vm, p, Some(came), Some(failed), Value::from_u32(id));
    Ok(())
}
fn wire_of(vm: &mut Vm, id: u32) -> Option<u64> {
    match events::event(page(vm), id)?.sort {
        Sort::Fetch(wire) => Some(wire),
        _ => None,
    }
}
fn failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = vm.captured(c, 0);
    let id = vm.to_uint32(id)?;
    refuse(vm, id, "the promise for the answer was rejected");
    events::release(vm, id);
    Ok(Value::UNDEFINED)
}
fn refuse(vm: &mut Vm, id: u32, why: &str) {
    if let Some(wire) = wire_of(vm, id) {
        let line = format!("A service worker's answer was no good: {why}.");
        page(vm).console.push(line);
        page(vm).wire.borrow_mut().refuse(wire, why);
    }
    events::not_handled(vm, id);
}
fn came(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (id, v) = (vm.captured(c, 0), c.arg(vm, 0));
    let id = vm.to_uint32(id)?;
    if !answer(vm, id, v)? {
        events::release(vm, id);
    }
    Ok(Value::UNDEFINED)
}
/// Gives an answer to whoever waits for it. True when there is more of it to
/// come.
fn answer(vm: &mut Vm, id: u32, v: Value) -> Res<bool> {
    let Some(wire) = wire_of(vm, id) else {
        return Ok(false);
    };
    let Some(response) = is::<Response>(vm, v) else {
        refuse(vm, id, "it is not a 'Response'");
        return Ok(false);
    };
    let on_wire = page(vm).wire.clone();
    let known = { on_wire.borrow().caught(wire) }.map(|c| (about(c), c.request.step != Step::No));
    let Some((asked, is_page)) = known else {
        // Nobody waits for it any more.
        events::handled(vm, id);
        return Ok(false);
    };
    let (answer, body) = cache::answer_of(vm, response);
    let why = match body.is_taken(vm) {
        true => Some("its body was read already"),
        false => mismatch(&asked, &answer),
    };
    if let Some(why) = why {
        refuse(vm, id, why);
        return Ok(false);
    }
    cache::mark_used(vm, response);
    events::handled(vm, id);
    if is_page && answer.kind == Kind::OpaqueRedirect {
        if let Some(real) = &answer.behind {
            on_wire.borrow_mut().lead_on(wire, real);
        }
        return Ok(false);
    }
    on_wire.borrow_mut().answer(wire, &answer);
    if let Some(stream) = body.stream {
        let reader = readable::acquire(vm, stream, false)?;
        let feed = Feed {
            wire,
            event: id,
            stream,
            reader,
        };
        let feed = hold(vm, feed);
        let r = vm.realm();
        registry(page(vm)).feeds.push((wire, r, feed));
        more(vm, feed.into())?;
        return Ok(true);
    }
    let mut on_wire = on_wire.borrow_mut();
    if let Some(data) = body.data.filter(|d| !d.is_empty()) {
        on_wire.feed(wire, Arrival::Data(data.to_vec()));
    }
    on_wire.feed(wire, Arrival::Done);
    Ok(false)
}
/// Reads the next part of a body. Each has a turn of its own, so that a stream
/// without end does not fill the memory before anybody has seen any of it.
fn more(vm: &mut Vm, feed: Value) -> Res<()> {
    let Some(f) = vm.host_data::<Feed>(feed) else {
        return Ok(());
    };
    let (wire, reader) = (f.wire, f.reader);
    if !registry(page(vm)).feeds.iter().any(|f| f.0 == wire) {
        return Ok(());
    }
    readable::read(vm, reader, readable::Request::Native(got, feed))
}
fn got(vm: &mut Vm, feed: Value, got: Got) -> Res<()> {
    let Some(o) = feed.as_object() else {
        return Ok(());
    };
    let wire = of::<Feed>(vm, o).wire;
    let what = match got {
        Got::Chunk(v) => match buffer::view(vm, v) {
            Some(w) if w.kind == Some(kobo_js::data::ElemKind::U8) => {
                let part = buffer::slice(vm, w.buffer, w.offset, w.len);
                page(vm).charge(part.len());
                Arrival::Data(part)
            }
            _ => Arrival::Failed("the answer is not made of bytes".into()),
        },
        Got::Close(_) => Arrival::Done,
        Got::Error(_) => Arrival::Failed("the answer broke off".into()),
    };
    let goes_on = matches!(what, Arrival::Data(_));
    page(vm).wire.borrow_mut().feed(wire, what);
    if goes_on {
        task::queue(vm, more, feed);
    } else {
        over(vm, o);
    }
    Ok(())
}
fn over(vm: &mut Vm, feed: Obj) {
    let (wire, event) = {
        let f = of::<Feed>(vm, feed);
        (f.wire, f.event)
    };
    registry(page(vm)).feeds.retain(|f| f.0 != wire);
    events::release(vm, event);
}
/// Whoever has asked does not want the rest.
fn nobody_wants(vm: &mut Vm, feed: Value) -> Res<()> {
    let Some(o) = feed.as_object() else {
        return Ok(());
    };
    let stream = of::<Feed>(vm, o).stream;
    let why = dom_error(vm, "AbortError", "Nobody wants the answer any more.").value();
    vm.root(why);
    let p = readable::cancel(vm, stream, why)?;
    mark_handled(vm, p);
    over(vm, o);
    Ok(())
}
/// A worker's realm is no more.
pub fn realm_gone(all: &mut registry::Registry, r: RealmId) {
    all.feeds.retain(|f| f.1 != r);
}
