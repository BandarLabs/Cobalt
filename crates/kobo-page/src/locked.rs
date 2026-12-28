//! Films that are locked, and the keys to them: `requestMediaKeySystemAccess()`
//! and what comes of it.
//!
//! Nothing is opened here, and no key is ever seen. The system of the computer
//! has a player of its own for such films. It writes a request that only the
//! seller of the film can read, the page carries that to them, and what they
//! answer goes back to the system, which can read it and nobody else. This is
//! the part that hands those letters on.
//!
//! Only for a program whose system has such a player.

use crate::conv::{self, dict, member};
use crate::error::dom_error;
use crate::event::{dispatch, fire, trusted, Target, EVENT_TARGET, QUIET};
use crate::handler::on;
use crate::idl::{illegal_this, members, new_object, op, promised, ro, Interface, INTERFACE};
use crate::kinds::{MEDIA_ENCRYPTED_EVENT, MEDIA_KEY_MESSAGE_EVENT};
use crate::page::{page, Part};
use crate::streams::{buffer, host_data, is, of, resolved};
use crate::task::queue_for;
use kobo_dom::NodeId;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// What a page wants of the player for locked films. Every set of keys has a
/// number, and so has every session in which one of them is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Keys {
    /// Says who the seller is, in a certificate that the system checks.
    Seller { set: u32, certificate: Vec<u8> },
    /// Asks for the request that is to be sent to the seller, for the key that
    /// has this name. The answer is [`Told::Request`].
    Ask {
        set: u32,
        session: u32,
        name: Vec<u8>,
        data: Vec<u8>,
    },
    /// What the seller has answered.
    Answer { session: u32, bytes: Vec<u8> },
    /// The page has no more use for the key.
    Close { session: u32 },
    /// The films of an element are opened with these keys. 0 is for none.
    For { node: NodeId, set: u32 },
}
/// What the system says about a session.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    /// This is to be sent to the seller.
    Request(Vec<u8>),
    /// How the key is doing, in the words of `MediaKeyStatus`.
    Status(&'static str),
    /// It will not open anything, for this reason.
    Failed(String),
}
fn wants(vm: &mut Vm, what: Keys) {
    crate::ask::ask(vm, crate::ask::Ask::Keys(what));
}

/// The names that the one system goes by which there is.
fn is_known(system: &str) -> bool {
    let rest = system.strip_prefix("com.apple.fps");
    rest.is_some_and(|r| matches!(r, "" | ".1_0" | ".2_0" | ".3_0"))
}

struct Access {
    system: String,
    chosen: Obj,
}
host_data!(Access, |s, m| {
    m.object(s.chosen);
});
struct Set(u32);
host_data!(Set, |_s, _m| {});
struct Session {
    set: u32,
    id: u32,
    begun: bool,
    /// The keys that were asked for, and how they are doing.
    names: Vec<Vec<u8>>,
    status: &'static str,
    /// What waits for the request to be there, and for an answer to be taken.
    asked: Option<Obj>,
    given: Option<Obj>,
    closed: Obj,
    is_closed: bool,
    map: Obj,
}
host_data!(Session, |s, m| {
    m.object(s.closed);
    m.object(s.map);
    s.asked.iter().chain(&s.given).for_each(|&o| m.object(o));
});
/// The statuses of the keys of this session.
struct Statuses(Option<Obj>);
host_data!(Statuses, |s, m| {
    s.0.iter().for_each(|&o| m.object(o));
});

#[derive(Default)]
struct All {
    last: u32,
    sessions: Vec<(u32, Obj)>,
    /// The keys of an element.
    of: Vec<(NodeId, Obj)>,
}
impl Part for All {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.sessions.iter().for_each(|s| m.object(s.1));
        self.of.iter().for_each(|s| m.object(s.1));
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|s| !gone(s.0));
    }
}

// ---- Whether there is a player for it ----

static ACCESS: Interface = Interface {
    name: "MediaKeySystemAccess",
    attrs: &[ro("keySystem", |vm, c| {
        match vm.host_data::<Access>(c.this) {
            Some(a) => {
                let name = a.system.clone();
                Ok(vm.new_str(&name))
            }
            None => illegal_this(vm),
        }
    })],
    methods: &[
        op("getConfiguration", 0, |vm, c| {
            match vm.host_data::<Access>(c.this) {
                Some(a) => Ok(a.chosen.into()),
                None => illegal_this(vm),
            }
        }),
        op("createMediaKeys", 0, |vm, c| {
            promised(vm, |vm| {
                if vm.host_data::<Access>(c.this).is_none() {
                    return illegal_this(vm);
                }
                let all = page(vm).part::<All>();
                all.last += 1;
                let set = Set(all.last);
                let o = new_object(vm, &KEYS, set);
                Ok(resolved(vm, o.into()).into())
            })
        }),
    ],
    ..INTERFACE
};
fn request_access(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        crate::idl::this_single(vm, c, &crate::location::NAVIGATOR)?;
        let system = c.arg(vm, 0);
        let system = conv::text(vm, system)?.to_str().to_string();
        let wanted = c.arg(vm, 1);
        let wanted = match wanted.is_object() {
            true => vm.collect(wanted)?,
            false => return Err(vm.type_error("What is wanted has to be a list.")),
        };
        if system.is_empty() || wanted.is_empty() {
            return Err(vm.type_error("Nothing is asked for."));
        }
        for one in wanted {
            let chosen = choose(vm, one)?;
            if let Some(chosen) = chosen.filter(|_| is_known(&system)) {
                let a = new_object(vm, &ACCESS, Access { system, chosen });
                return Ok(resolved(vm, a.into()).into());
            }
        }
        let why = "Films that are locked like this cannot be opened here.";
        Err(dom_error(vm, "NotSupportedError", why))
    })
}
/// The part of what a page wants that can be had, or nothing when it cannot do
/// without the rest.
fn choose(vm: &mut Vm, wanted: Value) -> Res<Option<Obj>> {
    let text = |vm: &mut Vm, of: Value, name: &str, missing: &str| -> Res<String> {
        Ok(match member(vm, of, name)? {
            Some(v) if !v.is_null() => conv::text(vm, v)?.to_str().to_string(),
            _ => missing.to_string(),
        })
    };
    let list = |vm: &mut Vm, name: &str| -> Res<Option<Vec<Value>>> {
        match member(vm, wanted, name)? {
            Some(v) => vm.collect(v).map(Some),
            None => Ok(None),
        }
    };
    let label = text(vm, wanted, "label", "")?;
    let mut out = vec![("label", vm.new_str(&label))];
    if let Some(all) = list(vm, "initDataTypes")? {
        let mut can = Vec::new();
        for v in all {
            let name = conv::text(vm, v)?.to_str().to_string();
            if matches!(&*name, "sinf" | "skd" | "cenc") {
                can.push(vm.new_str(&name));
            }
        }
        if can.is_empty() {
            return Ok(None);
        }
        let can = vm.new_array(can).into();
        vm.root(can);
        out.push(("initDataTypes", can));
    }
    let mut any = false;
    for name in ["audioCapabilities", "videoCapabilities"] {
        let all = list(vm, name)?.unwrap_or_default();
        let (many, mut can) = (all.len(), Vec::new());
        for v in all {
            let kind = text(vm, v, "contentType", "")?;
            let how = text(vm, v, "encryptionScheme", "cbcs")?;
            let strength = text(vm, v, "robustness", "")?;
            let is_one = crate::sound::can_stream(&kind) || is_list(&kind);
            if is_one && matches!(&*how, "cbcs" | "cbcs-1-9") && strength.is_empty() {
                let given = member(vm, v, "encryptionScheme")?.unwrap_or(Value::NULL);
                let all = [
                    ("contentType", vm.new_str(&kind)),
                    ("encryptionScheme", given),
                    ("robustness", vm.new_str("")),
                ];
                let one = dict(vm, &all);
                can.push(vm.root(one.into()));
            }
        }
        if many > 0 && can.is_empty() {
            return Ok(None);
        }
        any |= many > 0;
        let can = vm.new_array(can).into();
        vm.root(can);
        out.push((name, can));
    }
    for name in ["distinctiveIdentifier", "persistentState"] {
        let how = text(vm, wanted, name, "optional")?;
        if how == "required" {
            return Ok(None);
        }
        out.push((name, vm.new_str("not-allowed")));
    }
    if let Some(all) = list(vm, "sessionTypes")? {
        for v in all {
            if &*conv::text(vm, v)?.to_str() != "temporary" {
                return Ok(None);
            }
        }
    }
    let kinds = vec![vm.new_str("temporary")];
    let kinds = vm.new_array(kinds).into();
    vm.root(kinds);
    out.push(("sessionTypes", kinds));
    Ok(any.then(|| dict(vm, &out)))
}
/// A film that the player fetches by itself, which it does with locked ones too.
fn is_list(kind: &str) -> bool {
    kind.contains("mpegurl") && !crate::sound::can_show(kind).is_empty()
}

// ---- Keys ----

static KEYS: Interface = Interface {
    name: "MediaKeys",
    methods: &[
        op("createSession", 0, |vm, c| {
            let Some(&Set(set)) = vm.host_data::<Set>(c.this) else {
                return illegal_this(vm);
            };
            let kind = c.arg(vm, 0);
            if !kind.is_undefined() && &*conv::text(vm, kind)?.to_str() != "temporary" {
                let why = "Keys are not kept here.";
                return Err(dom_error(vm, "NotSupportedError", why));
            }
            let map = new_object(vm, &STATUSES, Statuses(None));
            let closed = vm.new_promise();
            vm.root(closed.into());
            let all = page(vm).part::<All>();
            all.last += 1;
            let s = Session {
                set,
                id: all.last,
                begun: false,
                names: Vec::new(),
                status: "status-pending",
                asked: None,
                given: None,
                closed,
                is_closed: false,
                map,
            };
            let id = s.id;
            let o = new_object(vm, &SESSION, s);
            of::<Statuses>(vm, map).0 = Some(o);
            page(vm).part::<All>().sessions.push((id, o));
            Ok(o.into())
        }),
        op("setServerCertificate", 1, |vm, c| {
            promised(vm, |vm| {
                let Some(&Set(set)) = vm.host_data::<Set>(c.this) else {
                    return illegal_this(vm);
                };
                let certificate = bytes(vm, c, 0)?;
                wants(vm, Keys::Seller { set, certificate });
                Ok(resolved(vm, Value::TRUE).into())
            })
        }),
        op("getStatusForPolicy", 0, |vm, _| {
            promised(vm, |vm| {
                let status = vm.new_str("usable");
                Ok(resolved(vm, status).into())
            })
        }),
    ],
    ..INTERFACE
};
/// Bytes that a script has to give, and not none.
fn bytes(vm: &mut Vm, c: &Call, at: usize) -> Res<Vec<u8>> {
    let v = c.arg(vm, at);
    match buffer::source(vm, v)? {
        Some(b) if !b.is_empty() && b.len() <= 1 << 20 => Ok(b),
        _ => Err(vm.type_error("There have to be bytes, and not too many.")),
    }
}
static SESSION: Interface = Interface {
    name: "MediaKeySession",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("sessionId", |vm, c| {
            let s = session(vm, c)?.1;
            let id = if s.begun {
                s.id.to_string()
            } else {
                String::new()
            };
            Ok(vm.new_str(&id))
        }),
        ro("expiration", |vm, c| {
            session(vm, c)?;
            Ok(Value::num(f64::NAN))
        }),
        ro("closed", |vm, c| Ok(session(vm, c)?.1.closed.into())),
        ro("keyStatuses", |vm, c| Ok(session(vm, c)?.1.map.into())),
        on("onkeystatuseschange"),
        on("onmessage"),
    ],
    methods: &[
        op("generateRequest", 2, |vm, c| {
            promised(vm, |vm| begin(vm, c))
        }),
        op("load", 1, |vm, c| {
            promised(vm, |vm| {
                session(vm, c)?;
                Err(vm.type_error("Keys are not kept here."))
            })
        }),
        op("update", 1, |vm, c| {
            promised(vm, |vm| {
                let (o, _) = open(vm, c)?;
                let bytes = bytes(vm, c, 0)?;
                let p = vm.new_promise();
                vm.root(p.into());
                let s = of::<Session>(vm, o);
                let (session, before) = (s.id, s.given.replace(p));
                if let Some(before) = before {
                    vm.resolve_promise(before, Value::UNDEFINED);
                }
                wants(vm, Keys::Answer { session, bytes });
                Ok(p.into())
            })
        }),
        op("close", 0, |vm, c| {
            promised(vm, |vm| {
                let (o, s) = session(vm, c)?;
                let (session, closed) = (s.id, s.closed);
                if !std::mem::replace(&mut s.is_closed, true) {
                    let waiting = [s.asked.take(), s.given.take()];
                    s.names.clear();
                    for p in waiting.into_iter().flatten() {
                        let e = crate::error::exception(vm, "InvalidStateError", OVER);
                        vm.reject_promise(p, e);
                    }
                    page(vm).part::<All>().sessions.retain(|s| s.1 != o);
                    wants(vm, Keys::Close { session });
                    let why = vm.new_str("closed-by-application");
                    vm.resolve_promise(closed, why);
                    tell(vm, o, "keystatuseschange");
                }
                Ok(resolved(vm, Value::UNDEFINED).into())
            })
        }),
        op("remove", 0, |vm, c| {
            promised(vm, |vm| {
                let (o, s) = open(vm, c)?;
                let session = s.id;
                s.names.clear();
                wants(vm, Keys::Close { session });
                tell(vm, o, "keystatuseschange");
                Ok(resolved(vm, Value::UNDEFINED).into())
            })
        }),
    ],
    ..INTERFACE
};
const OVER: &str = "The session is over, or has not begun.";

fn session<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Session)> {
    match is::<Session>(vm, c.this) {
        Some(o) => Ok((o, of(vm, o))),
        None => illegal_this(vm),
    }
}
/// One in which something was asked for.
fn open<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Session)> {
    let (o, s) = session(vm, c)?;
    if s.is_closed || !s.begun {
        return Err(dom_error(vm, "InvalidStateError", OVER));
    }
    Ok((o, of(vm, o)))
}
fn begin(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, s) = session(vm, c)?;
    if s.is_closed || s.begun {
        return Err(dom_error(vm, "InvalidStateError", OVER));
    }
    let kind = c.arg(vm, 0);
    let kind = conv::text(vm, kind)?.to_str().to_string();
    let data = bytes(vm, c, 1)?;
    let names = match &*kind {
        "sinf" => names(&data),
        "cenc" => names_in_front(&data),
        // The address of the key is its name.
        "skd" => vec![data.clone()],
        _ => {
            let why = "Keys are not asked for like this here.";
            return Err(dom_error(vm, "NotSupportedError", why));
        }
    };
    let Some(name) = names.first().cloned() else {
        return Err(vm.type_error("Nothing says which key is asked for."));
    };
    let p = vm.new_promise();
    vm.root(p.into());
    let s = of::<Session>(vm, o);
    (s.begun, s.names, s.asked) = (true, names, Some(p));
    let ask = Keys::Ask {
        set: s.set,
        session: s.id,
        name,
        data,
    };
    wants(vm, ask);
    Ok(p.into())
}
/// The names of the keys in what an `encrypted` event has given a page.
fn names(data: &[u8]) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(data);
    let mut all: Vec<Vec<u8>> = Vec::new();
    // Text between quotes that is a box in base 64.
    for word in text.split('"') {
        let box_ = crate::encoding::from_base64(word.encode_utf16()).unwrap_or_default();
        let at = box_.windows(4).position(|w| w == b"tenc");
        let name = at.and_then(|at| box_.get(at + 12..at + 28));
        all.extend(name.map(<[u8]>::to_vec));
    }
    all.dedup();
    all
}
/// The same from the box that stands in front of a film for every shop that
/// lends it. All of them are for the same keys.
fn names_in_front(data: &[u8]) -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = Vec::new();
    let mut rest = data;
    while let Some((size, inside)) = rest.split_first_chunk::<4>() {
        let size = u32::from_be_bytes(*size) as usize;
        // Its name, a version, whom it is for, how many keys, and those.
        let own = inside.get(..size.saturating_sub(4)).unwrap_or_default();
        if own.len() < 28 || !own.starts_with(b"pssh") {
            break;
        }
        if own[4] > 0 {
            let many = u32::from_be_bytes([own[24], own[25], own[26], own[27]]) as usize;
            for name in own[28..].chunks_exact(16).take(many) {
                if !all.iter().any(|a| a == name) {
                    all.push(name.to_vec());
                }
            }
        }
        rest = &rest[size..];
    }
    all
}

static STATUSES: Interface = Interface {
    name: "MediaKeyStatusMap",
    attrs: &[ro("size", |vm, c| {
        Ok(Value::from_usize(statuses(vm, c)?.0.len()))
    })],
    methods: &[
        op("has", 1, |vm, c| {
            Ok(Value::bool(status_of(vm, c)?.is_some()))
        }),
        op("get", 1, |vm, c| {
            Ok(match status_of(vm, c)? {
                Some(s) => vm.new_str(s),
                None => Value::UNDEFINED,
            })
        }),
        op("forEach", 1, |vm, c| {
            let f = c.arg(vm, 0);
            let f = conv::callback(vm, f)?;
            let this = c.arg(vm, 1);
            for (key, status) in pairs(vm, c)? {
                vm.call(f, this, &[status, key, c.this])?;
            }
            Ok(Value::UNDEFINED)
        }),
        op("entries", 0, walk),
        op("keys", 0, walk).with(1),
        op("values", 0, walk).with(2),
    ],
    later: Some(|vm, _, proto| {
        let entries = vm.intern("entries");
        let f = vm.get(proto, entries).unwrap_or(Value::UNDEFINED);
        let key = kobo_js::atom::sym::ITERATOR;
        vm.put_new(proto, key, f, kobo_js::shape::attr::HIDDEN);
    }),
    ..INTERFACE
};
fn statuses(vm: &mut Vm, c: &Call) -> Res<(Vec<Vec<u8>>, &'static str)> {
    let Some(s) = vm.host_data::<Statuses>(c.this) else {
        return illegal_this(vm);
    };
    let Some(o) = s.0 else {
        return Ok((Vec::new(), ""));
    };
    let s = of::<Session>(vm, o);
    // Nothing is known about a key that nobody has answered for.
    let names = match s.status {
        "status-pending" => Vec::new(),
        _ => s.names.clone(),
    };
    Ok((names, s.status))
}
fn status_of(vm: &mut Vm, c: &Call) -> Res<Option<&'static str>> {
    let (names, status) = statuses(vm, c)?;
    let key = bytes(vm, c, 0)?;
    Ok(names.contains(&key).then_some(status))
}
fn pairs(vm: &mut Vm, c: &Call) -> Res<Vec<(Value, Value)>> {
    let (names, status) = statuses(vm, c)?;
    let pair = |name| {
        let key = vm.new_buffer(name).into();
        vm.root(key);
        let status = vm.new_str(status);
        (key, vm.root(status))
    };
    Ok(names.into_iter().map(pair).collect())
}
fn walk(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut all = Vec::new();
    for (key, status) in pairs(vm, c)? {
        all.push(match c.data {
            1 => key,
            2 => status,
            _ => vm.new_array(vec![key, status]).into(),
        });
        vm.root(*all.last().expect("just put there"));
    }
    let list = vm.new_array(all);
    vm.root(list.into());
    let values = vm.intern("values");
    let f = vm.get(list, values)?;
    vm.call(f, list.into(), &[])
}
fn tell(vm: &mut Vm, o: Obj, kind: &'static str) {
    let kind = vm.new_str(kind);
    vm.root(kind);
    let job = vm.new_array(vec![o.into(), kind]);
    queue_for(
        vm,
        o,
        |vm, v| {
            let v = vm.collect(v)?;
            let kind = vm.to_text(v[1])?;
            match v[0].as_object() {
                Some(o) => fire(vm, Target::Obj(o), &kind, QUIET).map(|_| ()),
                None => Ok(()),
            }
        },
        job.into(),
    );
}

/// The program says what the system has said about a session. What it says of
/// one that is over is not heard.
pub fn told(vm: &mut Vm, session: u32, what: Told) {
    let all = &page(vm).part::<All>().sessions;
    let Some(o) = all.iter().find(|s| s.0 == session).map(|s| s.1) else {
        return;
    };
    match what {
        Told::Request(bytes) => {
            let s = of::<Session>(vm, o);
            let is_first = s.asked.is_some();
            if let Some(p) = s.asked.take() {
                vm.resolve_promise(p, Value::UNDEFINED);
            }
            let kind = vm.new_str(if is_first {
                "license-request"
            } else {
                "license-renewal"
            });
            vm.root(kind);
            let b = vm.new_buffer(bytes).into();
            vm.root(b);
            let job = vm.new_array(vec![o.into(), kind, b]);
            queue_for(
                vm,
                o,
                |vm, v| {
                    let v = vm.collect(v)?;
                    let Some(o) = v[0].as_object() else {
                        return Ok(());
                    };
                    let fields = [("messageType", v[1]), ("message", v[2])];
                    let e = trusted(vm, &MEDIA_KEY_MESSAGE_EVENT, "message", QUIET, &fields);
                    dispatch(vm, Target::Obj(o), e).map(|_| ())
                },
                job.into(),
            );
        }
        Told::Status(status) => {
            let s = of::<Session>(vm, o);
            let is_new = std::mem::replace(&mut s.status, status) != status;
            let given = s.given.take();
            if is_new {
                tell(vm, o, "keystatuseschange");
            }
            if let Some(p) = given {
                vm.resolve_promise(p, Value::UNDEFINED);
            }
        }
        Told::Failed(why) => {
            let s = of::<Session>(vm, o);
            let was_asked = s.asked.is_some();
            let is_new = !was_asked
                && std::mem::replace(&mut s.status, "internal-error") != "internal-error";
            let waiting = [s.asked.take(), s.given.take()];
            for p in waiting.into_iter().flatten() {
                let e = match was_asked {
                    true => crate::error::exception(vm, "NotSupportedError", &why),
                    false => crate::error::exception(vm, "InvalidAccessError", &why),
                };
                vm.reject_promise(p, e);
            }
            if is_new {
                tell(vm, o, "keystatuseschange");
            }
        }
    }
}

// ---- The film ----

/// Tells a page that a film is locked, with what it has to say about the key.
pub fn found(vm: &mut Vm, n: NodeId, lock: &crate::stream::mp4::Lock) {
    // Some players look for the box and others for what is in it, right at the
    // beginning. Both find it when the one follows the other.
    let both = [&lock.said[..], &lock.said[8..]].concat();
    let data = format!("{{\"sinf\":[\"{}\"]}}", crate::encoding::base64(&both));
    encrypted(vm, n, "sinf", data.into_bytes());
}
/// The same for one that the system fetches by itself. It has come to a part
/// for which the key is at this address.
pub fn found_at(vm: &mut Vm, n: NodeId, address: Vec<u8>) {
    encrypted(vm, n, "skd", address);
}
fn encrypted(vm: &mut Vm, n: NodeId, kind: &str, data: Vec<u8>) {
    let Some(o) = crate::page::wrap(vm, n).as_object() else {
        return;
    };
    let kind = vm.new_str(kind);
    vm.root(kind);
    let data = vm.new_buffer(data).into();
    vm.root(data);
    let job = vm.new_array(vec![o.into(), kind, data]);
    queue_for(
        vm,
        o,
        |vm, v| {
            let v = vm.collect(v)?;
            let n = conv::node(vm, v[0])?;
            let fields = [("initDataType", v[1]), ("initData", v[2])];
            let e = trusted(vm, &MEDIA_ENCRYPTED_EVENT, "encrypted", QUIET, &fields);
            dispatch(vm, Target::Node(n), e).map(|_| ())
        },
        job.into(),
    );
}
fn keys_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = crate::media::this(vm, c)?;
    let all = &page(vm).part::<All>().of;
    let own = all.iter().find(|s| s.0 == n);
    Ok(own.map_or(Value::NULL, |s| s.1.into()))
}
fn set_keys(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let n = crate::media::this(vm, c)?;
        let v = c.arg(vm, 0);
        let keys = is::<Set>(vm, v);
        if keys.is_none() && !v.is_null() {
            return Err(vm.type_error("The value is not of type 'MediaKeys'."));
        }
        let set = keys.map_or(0, |o| of::<Set>(vm, o).0);
        let all = &mut page(vm).part::<All>().of;
        all.retain(|s| s.0 != n);
        all.extend(keys.map(|o| (n, o)));
        wants(vm, Keys::For { node: n, set });
        Ok(resolved(vm, Value::UNDEFINED).into())
    })
}

pub fn install(vm: &mut Vm) {
    if !crate::window::is_secure(vm) {
        return;
    }
    let all = [&ACCESS, &KEYS, &SESSION, &STATUSES];
    let events = [&MEDIA_ENCRYPTED_EVENT, &MEDIA_KEY_MESSAGE_EVENT];
    for i in all.into_iter().chain(events) {
        crate::idl::install(vm, i);
    }
    let navigator = crate::idl::install(vm, &crate::location::NAVIGATOR);
    let ask = op("requestMediaKeySystemAccess", 2, request_access);
    members(vm, navigator, &[], &[ask]);
    let media = crate::idl::install(vm, &crate::html::MEDIA);
    let attrs = [
        ro("mediaKeys", keys_of),
        on("onencrypted"),
        on("onwaitingforkey"),
    ];
    members(vm, media, &attrs, &[op("setMediaKeys", 1, set_keys)]);
}

#[cfg(test)]
mod tests;
