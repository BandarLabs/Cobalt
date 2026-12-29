//! `FetchEvent` and `respondWith`: a request of a page gets to its worker, and
//! the worker's answer to the page.

use super::cache;
use super::events::{self, Sort, What, FETCH};
use super::registry::{self, registry};
use super::shelf::Asked;
use crate::error::dom_error;
use crate::event::{self, CANCELABLE};
use crate::fetch::body::Body;
use crate::fetch::load::{Answer, Credentials, Redirect, Referrer};
use crate::fetch::request::Cause;
use crate::fetch::response::Response;
use crate::net::{leads_on, mismatch, Arrival, By, Caught, Head, Mode, Next, Request, Step};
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
/// What a page's own requests say that they take, where nobody else says it.
fn takes(dest: &str) -> &'static str {
    match dest {
        "document" | "frame" | "iframe" => {
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
        }
        "image" => "image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5",
        "style" => "text/css,*/*;q=0.1",
        _ => "*/*",
    }
}
fn about(c: &Caught) -> Asked {
    if let Some(a) = &c.by.about {
        return (**a).clone();
    }
    let r: &Request = &c.request;
    let headers = r.headers.iter().filter(|h| !is_told_otherwise(&h.0));
    let mut headers: Vec<_> = headers.cloned().collect();
    if !crate::fetch::headers::has(&headers, "accept") {
        headers.push(("Accept".into(), takes(r.dest).into()));
    }
    let is_page = r.step != Step::No;
    let credentials = match r.mode {
        Mode::Cors if !r.includes => Credentials::SameOrigin,
        Mode::SameOrigin => Credentials::SameOrigin,
        _ => Credentials::Include,
    };
    Asked {
        url: r.url.clone() + &c.by.hash,
        headers,
        mode: r.mode,
        credentials,
        cache: match c.by.cause.reload {
            true => "no-cache",
            false => "default",
        },
        redirect: match is_page {
            true => Redirect::Manual,
            false => Redirect::Follow,
        },
        referrer: match r.referrer() {
            Some(u) => Referrer::Url(u.into()),
            None => Referrer::None,
        },
        policy: match r.policy {
            "" => "strict-origin-when-cross-origin",
            policy => policy,
        },
        integrity: String::new(),
        keepalive: r.report,
        cause: Cause {
            crossed: r.why().is_crossed(&r.url),
            step: r.step,
            site: match is_page {
                true => r.site,
                false => Default::default(),
            },
            origin: { r.headers.iter() }
                .find(|h| is_page && h.0.eq_ignore_ascii_case("origin"))
                .map(|h| h.1.as_str().into()),
            ..c.by.cause.clone()
        },
    }
}
/// Takes what a server says to a page on its way that only sends it on. True
/// when that is all there is to it.
pub fn sent_on(vm: &mut Vm, wire: u64, what: &Arrival) -> bool {
    let (is_taken, head) = page(vm).wire.borrow_mut().turns(wire, what);
    if let Some(head) = head {
        lead_on(vm, wire, &head);
    }
    is_taken
}
/// Goes on where an answer sends a request to.
fn lead_on(vm: &mut Vm, wire: u64, head: &Head) {
    let to = crate::fetch::headers::get(&head.headers, "location");
    let to = to.and_then(|to| crate::url::resolve(&head.url, &to));
    let to = to.unwrap_or_default();
    let on_wire = page(vm).wire.clone();
    let here = on_wire.borrow().caught(wire).map(|c| c.request.url.clone());
    let here = here.or_else(|| on_wire.borrow().way(wire).map(|w| w.url().to_string()));
    // Another site hears nothing of who it was before.
    if !here.is_some_and(|here| crate::url::same_origin(&to, &here)) {
        registry::nobody_came(page(vm), wire);
    }
    let around = on_wire.borrow().way(wire).map(|w| w.around);
    if let Some(around) = around {
        registry::know_for(vm, around, &to);
    }
    let next = |next: Next| {
        let p = page(vm);
        match next {
            Next::Page(way) => registry::asked_for_page(p, way),
            Next::Worker(by, url) => {
                let key = registry::key_of(p, by.realm)?;
                let version = registry::known(p)?.serves(&key, url)?;
                registry::answers(p, version).then_some(By { version, ..by })
            }
        }
    };
    on_wire.borrow_mut().lead_on(wire, head, next);
}
/// The promise for a page that is fetched while its worker gets going, where the
/// site wants that. Its server knows by a header that a worker is there which
/// may need only a part of the page.
fn ahead(vm: &mut Vm, asked: &Asked) -> Res<Option<Value>> {
    let r = vm.realm();
    let v = super::version_at(page(vm), r);
    let of = v.and_then(|v| registry(page(vm)).owner(v));
    let Some(header) = of.filter(|r| r.preload).map(|r| r.preload_header.clone()) else {
        return Ok(None);
    };
    let mut asked = asked.clone();
    let name = "Service-Worker-Navigation-Preload".to_string();
    asked.headers.push((name, header));
    asked.cause.is_ahead = true;
    let request = cache::request_with(vm, &asked, "GET".into(), Body::default())?;
    vm.root(request.into());
    let p = crate::fetch::get(vm, request.into(), Value::UNDEFINED)?;
    if let Some(p) = p.as_object() {
        mark_handled(vm, p);
    }
    Ok(Some(p))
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
    let asked_ahead = is_page && method == "GET";
    let request = cache::request_with(vm, &asked, method, body)?;
    vm.root(request.into());
    let p = page(vm);
    let client = match is_page {
        true => None,
        false => registry::client(p, from).map(|c| c.id.clone()),
    };
    let next = is_other.then(|| registry::reserve(p, wire));
    let mut text = |s: Option<String>| {
        let v = vm.new_str(&s.unwrap_or_default());
        vm.root(v)
    };
    let (client, next) = (text(client), text(next));
    let ahead = if asked_ahead {
        ahead(vm, &asked)?
    } else {
        None
    };
    let ahead = ahead.unwrap_or_else(|| resolved(vm, Value::UNDEFINED).into());
    vm.root(ahead);
    let fields = [
        ("request", request.into()),
        ("preloadResponse", ahead),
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
    let p = events::extend(vm, id, v)?;
    if let Some(e) = events::event(page(vm), id) {
        e.is_open = true;
    }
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
    events::answered(vm, id);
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
        events::answered(vm, id);
    }
    Ok(Value::UNDEFINED)
}
/// What an answer says that sends whoever gets it elsewhere, be it one that a
/// server has given to the worker or one that the worker has made up.
fn sends_on(answer: &Answer) -> Option<Head> {
    let (status, headers, urls) = match answer.behind.as_deref() {
        Some(b) => (b.status, &b.headers, &b.urls),
        None => (answer.status, &answer.headers, &answer.urls),
    };
    leads_on(status, headers).then(|| Head {
        status,
        url: urls.last().cloned().unwrap_or_default(),
        headers: headers.clone(),
        ..Head::default()
    })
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
    let known = { on_wire.borrow().caught(wire) }.map(|c| (about(c), c.request.is_own_affair));
    let Some((asked, is_own)) = known else {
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
    if let Some(head) = sends_on(&answer).filter(|_| !is_own) {
        // One that is made up has no address that another could start from.
        let to = crate::fetch::headers::get(&head.headers, "location");
        let is_whole = to.is_some_and(|to| crate::url::resolve("", &to).is_some());
        if head.url.is_empty() && !is_whole {
            refuse(vm, id, "it leads nowhere");
            return Ok(false);
        }
        let head = Head {
            url: match head.url.is_empty() {
                true => asked.url,
                false => head.url,
            },
            ..head
        };
        lead_on(vm, wire, &head);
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
    events::answered(vm, event);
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
