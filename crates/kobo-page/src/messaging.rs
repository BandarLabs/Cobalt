//! `postMessage`, `MessageChannel` and `BroadcastChannel`.

use crate::cloning::{read, transfer_list, transfer_option, write, Message, Mover, Packed};
use crate::conv;
use crate::error::dom_error;
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, MESSAGE_EVENT, QUIET};
use crate::idl::{need, op, plain_data, ro, rw, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::url::Url;
use crate::windows::Origin;
use kobo_dom::Text;
use kobo_js::atom::sym;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

pub static MESSAGE_PORT: Interface = Interface {
    name: "MessagePort",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        rw("onmessage", crate::handler::get, |vm, c| {
            let v = crate::handler::set(vm, c)?;
            start_port(vm, c.this);
            Ok(v)
        }),
        crate::handler::on("onmessageerror"),
        crate::handler::on("onclose"),
    ],
    methods: &[
        op("postMessage", 1, post_to_port),
        op("start", 0, |vm, c| {
            port_id(vm, c)?;
            start_port(vm, c.this);
            Ok(Value::UNDEFINED)
        }),
        op("close", 0, close_port),
    ],
    ..INTERFACE
};
pub static MESSAGE_CHANNEL: Interface = Interface {
    name: "MessageChannel",
    make: Some((0, make_channel)),
    attrs: &[ro("port1", port_of).with(0), ro("port2", port_of).with(1)],
    ..INTERFACE
};
pub static BROADCAST_CHANNEL: Interface = Interface {
    name: "BroadcastChannel",
    parent: Some(&EVENT_TARGET),
    make: Some((1, make_broadcast)),
    attrs: &[
        ro("name", |vm, c| {
            let name = broadcast(vm, c)?.name.clone();
            Ok(conv::value(vm, &name))
        }),
        crate::handler::on("onmessage"),
        crate::handler::on("onmessageerror"),
    ],
    methods: &[
        op("postMessage", 1, post_broadcast),
        op("close", 0, |vm, c| {
            broadcast(vm, c)?.closed = true;
            let this = c.this.as_object();
            part(vm).channels.retain(|c| Some(c.0) != this);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
#[cfg(feature = "offline")]
pub fn is_port(vm: &mut Vm, v: Value) -> bool {
    vm.host_data::<PortObject>(v).is_some()
}

/// A port, whichever object stands for it now.
#[derive(Default)]
struct Port {
    /// The other end, while there is one.
    peer: Option<u32>,
    queue: VecDeque<Message>,
    object: Option<Obj>,
    /// Where that object is from.
    realm: RealmId,
    started: bool,
}
/// What a port's object knows: nothing once the port was handed on or closed.
struct PortObject {
    id: Option<u32>,
    closed: bool,
    /// Native code that hears of the messages in place of any listeners.
    native: Option<(Receiver, Value)>,
}
/// Gets its state and a message, `None` for one that cannot be read.
pub type Receiver = fn(&mut Vm, Value, Option<Value>) -> Res<()>;
impl HostData for PortObject {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.native.iter().for_each(|n| m.value(n.1));
    }
}
struct Channel([Obj; 2]);
struct Broadcast {
    name: Text,
    closed: bool,
}
plain_data!(Broadcast);
impl HostData for Channel {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.0.iter().for_each(|&o| m.object(o));
    }
}

/// A message that is on its way to something other than a port.
enum Posted {
    Window(Box<ToWindow>),
    Broadcast(Obj, Rc<RefCell<Message>>),
}
struct ToWindow {
    message: Message,
    /// The origin it is meant for alone.
    only: Option<Origin>,
    /// Who sent it.
    origin: String,
    /// Which one that is, when its origin is like no other.
    number: Option<u32>,
    source: Value,
}
#[derive(Default)]
struct Messages {
    ports: HashMap<u32, Port>,
    last: u32,
    /// The channels that are open, with where they are from.
    channels: Vec<(Obj, RealmId)>,
    posted: HashMap<u32, Posted>,
    sent: u32,
}
impl Part for Messages {
    fn weigh(&self) -> usize {
        let ports = self.ports.values();
        let queued = ports.map(|p| 200 + p.queue.iter().map(Message::weigh).sum::<usize>());
        let posted = self.posted.values().map(|p| match p {
            Posted::Window(w) => 200 + w.message.weigh(),
            Posted::Broadcast(_, m) => 100 + m.borrow().weigh() / Rc::strong_count(m),
        });
        queued.chain(posted).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.channels.iter().for_each(|c| m.object(c.0));
        for p in self.posted.values() {
            match p {
                Posted::Broadcast(o, _) => m.object(*o),
                Posted::Window(w) => m.value(w.source),
            }
        }
        // One that has messages will hear of them, and so may answer.
        for p in self.ports.values() {
            if let (Some(o), true, false) = (p.object, p.started, p.queue.is_empty()) {
                m.object(o);
            }
        }
    }
    /// A port that listens lives as long as somebody can send to it.
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        for p in self.ports.values() {
            let (Some(o), true, Some(peer)) = (p.object, p.started, p.peer) else {
                continue;
            };
            let peer = self.ports.get(&peer).and_then(|p| p.object);
            if !m.has_object(o) && peer.is_none_or(|p| m.has_object(p)) {
                m.object(o);
                more = true;
            }
        }
        more
    }
    fn swept(&mut self, m: &Marker) {
        let gone = |p: &Port| p.object.is_some_and(|o| !m.has_object(o));
        let dead: Vec<u32> = self
            .ports
            .iter()
            .filter(|(_, p)| gone(p))
            .map(|(&id, _)| id)
            .collect();
        for id in dead {
            let peer = self.ports.remove(&id).and_then(|p| p.peer);
            if let Some(p) = peer.and_then(|p| self.ports.get_mut(&p)) {
                p.peer = None;
            }
        }
    }
}
fn part(vm: &mut Vm) -> &mut Messages {
    page(vm).part()
}

// ---- Events ----

/// What is in a message, with the ports that came along. `None` when it cannot
/// be made sense of here.
pub fn open(vm: &mut Vm, m: &mut Message) -> Res<Option<(Value, Vec<Value>)>> {
    match read(vm, m) {
        Ok((v, moved)) => {
            let ports = moved
                .into_iter()
                .filter(|&v| vm.host_data::<PortObject>(v).is_some())
                .collect();
            Ok(Some((v, ports)))
        }
        Err(t) if t.is_stopped() => Err(t),
        Err(_) => Ok(None),
    }
}
/// Has an object hear of a message, in its own realm.
pub fn send(vm: &mut Vm, to: Obj, m: &mut Message, origin: &str, source: Value) -> Res<()> {
    send_to_window(vm, to, m, (origin, None), source)
}
/// The name under which a message keeps [`ToWindow::number`]. No attribute has a
/// name like this, so scripts only find it through `Origin.from`.
pub const NUMBER: &str = "origin number";
fn send_to_window(
    vm: &mut Vm,
    to: Obj,
    m: &mut Message,
    (origin, number): (&str, Option<u32>),
    source: Value,
) -> Res<()> {
    let (kind, data, ports) = match open(vm, m)? {
        Some((v, ports)) => ("message", v, ports),
        None => ("messageerror", Value::NULL, Vec::new()),
    };
    let ports = conv::frozen(vm, ports)?;
    vm.root(ports);
    let origin = vm.new_str(origin);
    vm.root(origin);
    let fields = [
        ("data", data),
        ("origin", origin),
        ("source", source),
        ("ports", ports),
    ];
    let e = trusted(vm, &MESSAGE_EVENT, kind, QUIET, &fields);
    if let Some(number) = number {
        let key = vm.intern(NUMBER);
        let fields = &mut crate::event::data(vm, e).fields;
        fields.push((key, Value::from_u32(number)));
    }
    dispatch(vm, Target::Obj(to), e).map(|_| ())
}
/// Tells a worker of somebody new, with the port that came along.
pub fn connect(vm: &mut Vm, to: Obj, m: &mut Message) -> Res<()> {
    let (_, moved) = read(vm, m)?;
    let Some(&port) = moved.first() else {
        return Ok(());
    };
    vm.root(port);
    let ports = conv::frozen(vm, vec![port])?;
    vm.root(ports);
    let data = vm.new_str("");
    let fields = [("data", data), ("source", port), ("ports", ports)];
    let e = trusted(vm, &MESSAGE_EVENT, "connect", QUIET, &fields);
    dispatch(vm, Target::Obj(to), e).map(|_| ())
}
/// Whether something out of this realm may still hear of a message.
pub fn listens(p: &Page, r: RealmId) -> bool {
    let Some(all) = p.part_ref::<Messages>() else {
        return false;
    };
    all.channels.iter().any(|c| c.1 == r)
        || all
            .ports
            .values()
            .any(|p| p.object.is_some() && p.realm == r && p.peer.is_some())
}
/// Takes back a message to a channel that has not been handed on.
pub fn take_back(p: &mut Page, id: Value) {
    if let Some(id) = id.as_num() {
        p.part::<Messages>().posted.remove(&(id as u32));
    }
}
fn post(vm: &mut Vm, p: Posted) {
    let size = match &p {
        Posted::Window(w) => w.message.weigh(),
        Posted::Broadcast(..) => 0,
    };
    page(vm).charge(200 + size);
    let all = part(vm);
    all.sent = all.sent.wrapping_add(1);
    let id = all.sent;
    let id_of = Value::from_u32(id);
    let to = match &p {
        Posted::Window(_) => vm.global,
        Posted::Broadcast(o, _) => *o,
    };
    part(vm).posted.insert(id, p);
    crate::task::queue_for(vm, to, deliver, id_of);
}
/// Nothing that is from this realm hears of anything any more.
pub fn forget(p: &mut Page, r: RealmId) {
    let all: &mut Messages = p.part();
    all.channels.retain(|c| c.1 != r);
    let of = |x: &(&u32, &Port)| x.1.object.is_some() && x.1.realm == r;
    let ports: Vec<u32> = all.ports.iter().filter(of).map(|x| *x.0).collect();
    let mut left = Vec::new();
    for id in ports {
        let peer = all.ports.remove(&id).and_then(|p| p.peer);
        if let Some(peer) = peer.and_then(|p| all.ports.get_mut(&p)) {
            peer.peer = None;
            left.extend(peer.object.map(|o| (o, peer.realm)));
        }
    }
    for (o, to) in left {
        if to != r {
            p.tasks.add(to, tell_closed, o.into());
        }
    }
}
fn page_origin(vm: &mut Vm) -> String {
    crate::handler::page_origin(vm)
}
fn deliver(vm: &mut Vm, id: Value) -> Res<()> {
    let ours = crate::rest::takes_turn(vm);
    let id = vm.to_uint32(id)?;
    match part(vm).posted.remove(&id) {
        Some(Posted::Window(mut w)) => {
            if w.only.is_some_and(|o| o != page(vm).origin) {
                return Ok(());
            }
            let g = vm.global;
            let own = vm.realm();
            if let Some(r) = crate::windows::realm_behind(vm, w.source) {
                w.source = crate::windows::seen_from(vm, r, own);
            }
            vm.root(w.source);
            let source = w.source;
            crate::rest::opened(vm, ours, |vm| {
                send_to_window(vm, g, &mut w.message, (w.origin.as_str(), w.number), source)
            })
        }
        Some(Posted::Broadcast(to, m)) => {
            vm.root(to.into());
            let closed = vm
                .host_data::<Broadcast>(to.into())
                .is_none_or(|b| b.closed);
            if closed {
                return Ok(());
            }
            let origin = page_origin(vm);
            let mut m = m.borrow_mut();
            crate::rest::opened(vm, ours, |vm| send(vm, to, &mut m, &origin, Value::NULL))
        }
        None => Ok(()),
    }
}

// ---- window.postMessage ----

/// Whether what follows the message is a list of things to hand over, and not
/// a dictionary that says more.
fn is_list(vm: &mut Vm, v: Value) -> Res<bool> {
    match v.as_object() {
        Some(o) => Ok(!vm.get(o, sym::ITERATOR)?.is_nullish()),
        None => Ok(false),
    }
}
pub fn post_to_window(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    // The script that calls it is the sender, whichever window this is.
    let sender = crate::windows::caller(vm);
    let (second, third) = (c.arg(vm, 1), c.arg(vm, 2));
    let options = c.argc < 3 && (second.is_nullish() || second.is_object());
    let (origin, transfer) = if options {
        let origin = match conv::member(vm, second, "targetOrigin")? {
            Some(v) => conv::usv(vm, v)?.to_str(),
            None => "/".into(),
        };
        (origin, transfer_option(vm, second)?)
    } else {
        let origin = conv::usv(vm, second)?.to_str();
        let transfer = if third.is_undefined() {
            Vec::new()
        } else {
            transfer_list(vm, third)?
        };
        (origin, transfer)
    };
    let only = match &*origin {
        "*" => None,
        "/" => page(vm).origin_of(sender).cloned(),
        s => match Url::parse(s, None) {
            Some(u) => Some(Origin::known(u.origin())),
            None => {
                return Err(dom_error(
                    vm,
                    "SyntaxError",
                    "The target origin is not an address.",
                ))
            }
        },
    };
    let v = c.arg(vm, 0);
    let m = write(vm, v, &transfer)?;
    let origin = page(vm).origin_of(sender);
    let w = ToWindow {
        message: m,
        only,
        origin: origin.map_or("null", Origin::text).into(),
        number: match origin {
            Some(Origin::Opaque(n)) => Some(*n),
            _ => None,
        },
        source: vm.global_this_of(sender),
    };
    post(vm, Posted::Window(Box::new(w)));
    Ok(Value::UNDEFINED)
}

// ---- Ports ----

fn new_port(vm: &mut Vm, id: u32) -> Obj {
    let o = crate::idl::new_object(
        vm,
        &MESSAGE_PORT,
        PortObject {
            id: Some(id),
            closed: false,
            native: None,
        },
    );
    let r = vm.realm();
    let port = part(vm).ports.entry(id).or_default();
    (port.object, port.realm) = (Some(o), r);
    o
}
/// Two ports, each of which gets what is sent to the other.
pub fn new_pair(vm: &mut Vm) -> [Obj; 2] {
    let p = part(vm);
    let (a, b) = (p.last + 1, p.last + 2);
    p.last = b;
    p.ports.entry(a).or_default().peer = Some(b);
    p.ports.entry(b).or_default().peer = Some(a);
    [new_port(vm, a), new_port(vm, b)]
}
fn make_channel(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ports = new_pair(vm);
    crate::idl::construct(vm, c, &MESSAGE_CHANNEL, Channel(ports))
}
fn port_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Channel>(c.this) {
        Some(x) => Ok(x.0[c.data as usize].into()),
        None => crate::idl::illegal_this(vm),
    }
}
fn port_id(vm: &mut Vm, c: &Call) -> Res<Option<u32>> {
    match vm.host_data::<PortObject>(c.this) {
        Some(p) => Ok(p.id),
        None => crate::idl::illegal_this(vm),
    }
}
fn start_port(vm: &mut Vm, v: Value) {
    let Some(id) = vm.host_data::<PortObject>(v).and_then(|p| p.id) else {
        return;
    };
    let Some(p) = part(vm).ports.get_mut(&id) else {
        return;
    };
    if !std::mem::replace(&mut p.started, true) {
        let r = p.realm;
        for _ in 0..p.queue.len() {
            crate::task::queue_in(vm, r, deliver_to_port, Value::from_u32(id));
        }
    }
}
fn deliver_to_port(vm: &mut Vm, id: Value) -> Res<()> {
    let ours = crate::rest::takes_turn(vm);
    let id = id.as_num().unwrap_or(0.0) as u32;
    let Some(p) = part(vm).ports.get_mut(&id) else {
        return Ok(());
    };
    let (true, Some(o)) = (p.started, p.object) else {
        return Ok(());
    };
    let Some(mut m) = p.queue.pop_front() else {
        return Ok(());
    };
    vm.root(o.into());
    let native = vm.host_data::<PortObject>(o.into()).and_then(|p| p.native);
    if let Some((run, state)) = native {
        vm.root(state);
        return match read(vm, &mut m) {
            Ok((v, _)) => {
                vm.root(v);
                run(vm, state, Some(v))
            }
            Err(t) if t.is_stopped() => Err(t),
            Err(_) => run(vm, state, None),
        };
    }
    crate::rest::opened(vm, ours, |vm| send(vm, o, &mut m, "", Value::NULL))
}
/// Lets native code hear of what a port gets, from now on.
pub fn receive(vm: &mut Vm, port: Obj, run: Receiver, state: Value) {
    if let Some(p) = vm.host_data_mut::<PortObject>(port.into()) {
        p.native = Some((run, state));
    }
    start_port(vm, port.into());
}
/// Takes a port apart for the way, and puts it together again.
pub fn pack(vm: &mut Vm, port: Obj) -> Res<Packed> {
    (MOVER.pack)(vm, port)
}
pub fn unpack(vm: &mut Vm, p: &Packed) -> Res<Obj> {
    let v = (MOVER.unpack)(vm, p)?;
    v.and_then(Value::as_object)
        .ok_or_else(|| dom_error(vm, "DataCloneError", "The port is gone."))
}
/// Sends to the other end of a port, for a script or for a stream.
pub fn send_from(vm: &mut Vm, port: Value, v: Value, transfer: &[Value]) -> Res<()> {
    if transfer.contains(&port) {
        return Err(dom_error(
            vm,
            "DataCloneError",
            "A port cannot be sent through itself.",
        ));
    }
    let id = vm.host_data::<PortObject>(port).and_then(|p| p.id);
    let peer_of = |vm: &mut Vm| id.and_then(|id| part(vm).ports.get(&id)?.peer);
    // Sent along its own channel the other end would be out of reach.
    let peer = peer_of(vm);
    let lost = peer.is_some()
        && transfer
            .iter()
            .any(|&t| vm.host_data::<PortObject>(t).is_some_and(|p| p.id == peer));
    let m = write(vm, v, transfer)?;
    // Writing may have run a script that closed the port.
    let Some(peer) = peer_of(vm).filter(|_| !lost) else {
        return Ok(());
    };
    if let Some(p) = part(vm).ports.get_mut(&peer) {
        let (size, started, r) = (m.weigh(), p.started, p.realm);
        p.queue.push_back(m);
        page(vm).charge(size);
        if started {
            crate::task::queue_in(vm, r, deliver_to_port, Value::from_u32(peer));
        }
    }
    Ok(())
}
/// The second argument of a `postMessage`: what is handed over, as a list or
/// in a dictionary.
pub fn transfer_of(vm: &mut Vm, c: &Call) -> Res<Vec<Value>> {
    let second = c.arg(vm, 1);
    if is_list(vm, second)? {
        transfer_list(vm, second)
    } else {
        transfer_option(vm, second)
    }
}
fn post_to_port(vm: &mut Vm, c: &Call) -> Res<Value> {
    port_id(vm, c)?;
    need(vm, c, 1)?;
    let transfer = transfer_of(vm, c)?;
    let v = c.arg(vm, 0);
    send_from(vm, c.this, v, &transfer)?;
    Ok(Value::UNDEFINED)
}
fn close_port(vm: &mut Vm, c: &Call) -> Res<Value> {
    port_id(vm, c)?;
    if let Some(o) = c.this.as_object() {
        disentangle(vm, o);
    }
    Ok(Value::UNDEFINED)
}
/// Closes a port. What it has sent still arrives.
pub fn disentangle(vm: &mut Vm, port: Obj) {
    let Some(p) = vm.host_data_mut::<PortObject>(port.into()) else {
        return;
    };
    p.closed = true;
    p.native = None;
    let Some(id) = p.id else { return };
    let ports = &mut part(vm).ports;
    let peer = ports.get_mut(&id).and_then(|p| p.peer.take());
    if let Some(peer) = peer {
        if let Some(p) = ports.get_mut(&peer) {
            p.peer = None;
            if let Some(o) = p.object {
                crate::task::queue_for(vm, o, tell_closed, o.into());
            }
        }
    }
}
fn tell_closed(vm: &mut Vm, port: Value) -> Res<()> {
    let Some(o) = port.as_object() else {
        return Ok(());
    };
    crate::event::fire(vm, Target::Obj(o), "close", QUIET).map(|_| ())
}
pub static MOVER: Mover = Mover {
    free: |vm, o| {
        let p = vm.host_data::<PortObject>(o.into())?;
        Some(p.id.is_some() && !p.closed)
    },
    pack: |vm, o| {
        let id = vm
            .host_data_mut::<PortObject>(o.into())
            .and_then(|p| p.id.take());
        if let Some(p) = id.and_then(|id| part(vm).ports.get_mut(&id)) {
            p.object = None;
            p.started = false;
        }
        let packed: Packed = Rc::new(id);
        Ok(packed)
    },
    unpack: |vm, p| {
        let Some(&id) = p.downcast_ref::<Option<u32>>() else {
            return Ok(None);
        };
        Ok(Some(match id {
            Some(id) => new_port(vm, id).into(),
            None => Value::NULL,
        }))
    },
};

// ---- BroadcastChannel ----

fn broadcast<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Broadcast> {
    if vm.host_data::<Broadcast>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    Ok(vm.host_data_mut(c.this).expect("just looked"))
}
fn make_broadcast(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.is_construct() {
        need(vm, c, 1)?;
    }
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let data = Broadcast {
        name,
        closed: false,
    };
    let v = crate::idl::construct(vm, c, &BROADCAST_CHANNEL, data)?;
    if let Some(o) = v.as_object() {
        let r = vm.realm_of(o);
        part(vm).channels.push((o, r));
    }
    Ok(v)
}
fn post_broadcast(vm: &mut Vm, c: &Call) -> Res<Value> {
    let b = broadcast(vm, c)?;
    let (name, closed) = (b.name.clone(), b.closed);
    need(vm, c, 1)?;
    if closed {
        return Err(dom_error(vm, "InvalidStateError", "The channel is closed."));
    }
    let v = c.arg(vm, 0);
    let m = Rc::new(RefCell::new(write(vm, v, &[])?));
    let own = page(vm).origin.clone();
    for (o, r) in part(vm).channels.clone() {
        if page(vm).origin_of(r) != Some(&own) {
            continue;
        }
        let same = vm
            .host_data::<Broadcast>(o.into())
            .is_some_and(|b| b.name == name);
        if same && Some(o) != c.this.as_object() {
            post(vm, Posted::Broadcast(o, m.clone()));
        }
    }
    Ok(Value::UNDEFINED)
}

/// What workers have of this too. Their own `postMessage` is another one.
pub fn install_channels(vm: &mut Vm) {
    for i in [&MESSAGE_PORT, &MESSAGE_CHANNEL, &BROADCAST_CHANNEL] {
        crate::idl::install(vm, i);
    }
}
pub fn install(vm: &mut Vm) {
    install_channels(vm);
    let g = vm.global;
    crate::idl::members(vm, g, &[], &[op("postMessage", 1, post_to_window)]);
}
