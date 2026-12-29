//! `fetch` and what belongs to it.

pub mod body;
pub mod data;
pub mod files;
pub mod form_data;
pub mod headers;
pub mod later;
pub mod load;
pub mod mime;
pub mod policy;
pub mod request;
pub mod required;
pub mod response;
pub mod sha;
#[cfg(test)]
mod tests;

use crate::abort::{on_abort, Then};
use crate::idl::{need, op};
use crate::streams::{self, bytes, hold, host_data, of, readable};
use body::Body;
use headers::Guard;
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};
use load::{Answer, News};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &headers::HEADERS);
    crate::idl::install(vm, &request::REQUEST);
    crate::idl::install(vm, &response::RESPONSE);
    crate::idl::install(vm, &form_data::FORM_DATA);
    let global = vm.global;
    crate::idl::members(vm, global, &[], &[op("fetch", 1, fetch)]);
    later::install(vm);
}

/// One call of `fetch`.
struct Job {
    promise: Obj,
    signal: Value,
    load: u64,
    /// The stream the request's body is, if it is one.
    upload: Option<Obj>,
    /// The response's stream, while there is more to come.
    stream: Option<Obj>,
    integrity: String,
    /// The answer and its body, held back until the digest is known.
    held: Option<Box<(Answer, Vec<u8>)>>,
}
host_data!(Job, |s, m| {
    m.object(s.promise);
    m.value(s.signal);
    s.upload.iter().for_each(|&o| m.object(o));
    s.stream.iter().for_each(|&o| m.object(o));
});

pub fn fetch(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::promised(vm, |vm| {
        need(vm, c, 1)?;
        let (input, init) = (c.arg(vm, 0), c.arg(vm, 1));
        get(vm, input, init)
    })
}
/// The promise that `fetch` gives for these.
pub fn get(vm: &mut Vm, input: Value, init: Value) -> Res<Value> {
    let r = request::read(vm, input, init)?;
    let promise = vm.new_promise();
    vm.root(promise.into());
    let signal: Value = r.signal.into();
    let job = hold(
        vm,
        Job {
            promise,
            signal,
            load: 0,
            upload: r.body.stream,
            stream: None,
            integrity: r.integrity.clone(),
            held: None,
        },
    );
    if let Some(reason) = crate::abort::reason_of(vm, signal)? {
        aborted(vm, job.into(), reason)?;
        return Ok(promise.into());
    }
    if r.body.some && r.body.data.is_none() && &*r.url.scheme != "data" {
        // Bodies of unknown length need a newer protocol than the one
        // there may be, and nobody here can tell which it is. The script still
        // has its turn to call the request off for a reason of its own.
        on_abort(vm, signal, Then::Run(aborted, job.into()));
        crate::task::queue(vm, refuse, job.into());
        return Ok(promise.into());
    }
    let ask = request::ask(vm, &r);
    let id = load::start(vm, ask, tell, job.into());
    of::<Job>(vm, job).load = id;
    on_abort(vm, signal, Then::Run(aborted, job.into()));
    Ok(promise.into())
}
/// Says that a stream cannot be sent, unless nobody waits for it any more.
fn refuse(vm: &mut Vm, job: Value) -> Res<()> {
    let o = job.as_object().expect("a job");
    let promise = of::<Job>(vm, o).promise;
    if !streams::is_pending(vm, promise) {
        return Ok(());
    }
    fail(vm, o, "a stream cannot be sent")
}
fn aborted(vm: &mut Vm, job: Value, reason: Value) -> Res<()> {
    let o = job.as_object().expect("a job");
    let j = of::<Job>(vm, o);
    let (promise, id) = (j.promise, j.load);
    let (upload, stream) = (j.upload.take(), j.stream.take());
    load::cancel(vm, id);
    if streams::is_pending(vm, promise) {
        vm.reject_promise(promise, reason);
    }
    if let Some(s) = upload {
        if body::is_open(vm, s) {
            let p = readable::cancel(vm, s, reason)?;
            streams::mark_handled(vm, p);
        }
    }
    if let Some(s) = stream {
        if body::is_open(vm, s) {
            readable::fail(vm, s, reason)?;
        }
    }
    Ok(())
}
fn fail(vm: &mut Vm, job: Obj, why: &str) -> Res<()> {
    let Throw(e) = vm.type_error(&format!("The request failed: {why}."));
    vm.root(e);
    finished(vm, job);
    aborted(vm, job.into(), e)
}
/// The signal need not know of the job any more.
fn finished(vm: &mut Vm, job: Obj) {
    let signal = of::<Job>(vm, job).signal;
    crate::abort::off_abort(vm, signal, job.into());
}
fn tell(vm: &mut Vm, owner: Value, news: News) -> Res<()> {
    let job = owner.as_object().expect("a job");
    match news {
        News::Sent(_) => Ok(()),
        News::Failed(why) => fail(vm, job, &why),
        News::Stopped => {
            let e = crate::error::dom_error(vm, "AbortError", "The page was stopped.").0;
            vm.root(e);
            finished(vm, job);
            aborted(vm, job.into(), e)
        }
        News::Head(answer, has_body) => {
            let j = of::<Job>(vm, job);
            let is_told = !answer.is_hidden() && sha::is_described(&answer.headers);
            if is_told || sha::names_any(&j.integrity) {
                if answer.is_hidden() {
                    let id = j.load;
                    load::cancel(vm, id);
                    return fail(vm, job, "the digest of the answer cannot be checked");
                }
                j.held = Some(Box::new((answer, Vec::new())));
                return Ok(());
            }
            #[cfg(feature = "offline")]
            let has_body = has_body || answer.behind.as_ref().is_some_and(|b| b.some);
            let mut body = Body::default();
            if has_body {
                let source = readable::Source::Native {
                    state: owner,
                    pull: None,
                    cancel: Some(canceled),
                };
                let s = bytes::new_native(vm, source, 0.0)?;
                of::<Job>(vm, job).stream = Some(s);
                body = Body::from_stream(s);
            }
            respond(vm, job, answer, body);
            Ok(())
        }
        News::Data(d) => {
            let j = of::<Job>(vm, job);
            if let Some(h) = &mut j.held {
                h.1.extend_from_slice(d);
                return Ok(());
            }
            let Some(s) = j.stream else { return Ok(()) };
            let chunk = vm.new_bytes(d.to_vec());
            vm.root(chunk.into());
            bytes::enqueue_to(vm, s, chunk)
        }
        News::Done => {
            finished(vm, job);
            let j = of::<Job>(vm, job);
            if let Some(h) = j.held.take() {
                let fits = sha::matches(&h.1, &j.integrity) && sha::is_as_sent(&h.0.headers, &h.1);
                if !fits {
                    return fail(vm, job, "the digest of the answer is another");
                }
                let body = if matches!(h.0.status, 204 | 205 | 304) {
                    Body::default()
                } else {
                    Body::of(h.1)
                };
                respond(vm, job, h.0, body);
                return Ok(());
            }
            match j.stream.take() {
                Some(s) if body::is_open(vm, s) => bytes::close_stream(vm, s),
                _ => Ok(()),
            }
        }
    }
}
fn respond(vm: &mut Vm, job: Obj, answer: Answer, body: Body) {
    let r = response::new(vm, answer, body, Guard::Immutable);
    let promise = of::<Job>(vm, job).promise;
    vm.resolve_promise(promise, r.into());
}
/// Nobody wants the rest of the body.
fn canceled(vm: &mut Vm, state: Value, _: Value) -> Res<Obj> {
    if let Some(o) = state.as_object() {
        let j = of::<Job>(vm, o);
        j.stream = None;
        let id = j.load;
        finished(vm, o);
        load::cancel(vm, id);
    }
    Ok(streams::resolved(vm, Value::UNDEFINED))
}
