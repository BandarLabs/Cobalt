//! `WebSocket`: a connection over which both sides can say something at any
//! time.
//!
//! The page only knows what a script wants and what has come. The connection
//! itself is made by the program around the page, which finds what to do among
//! [`crate::ask::take`] and answers through [`tell`]. A program that says in
//! [`crate::shell::Shell::sockets`] that it has none is not asked: the script
//! is told what it would be of a server that cannot be reached.

use crate::ask::{self, Ask, Frame, Socket};
use crate::conv;
use crate::error::dom_error;
use crate::event::{
    dispatch, fire, trusted, Target, CLOSE_EVENT, EVENT_TARGET, MESSAGE_EVENT, QUIET,
};
use crate::handler::on;
use crate::idl::{illegal_this, need, op, ro, rw, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::shell::shell;
use crate::streams::{host_data, is, of};
use crate::task::queue_for;
use crate::url::Url;
use kobo_js::atom::sym;
use kobo_js::data::Kind;
use kobo_js::realm::RealmId;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::VecDeque;

const CONNECTING: u8 = 0;
const OPEN: u8 = 1;
const CLOSING: u8 = 2;
const CLOSED: u8 = 3;

/// What a connection that ended without a word is said to have ended with.
const LOST: u16 = 1006;
/// The longest reason that fits into the frame that closes a connection.
const REASON: usize = 123;

/// What has become of a connection, for [`tell`].
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// It is there, with what the server has chosen.
    Opened {
        protocol: String,
        extensions: String,
    },
    Message(Frame),
    /// So many bytes of what was to be sent have left.
    Sent(usize),
    /// It has ended, or never was. `clean` when both sides had agreed on it.
    Closed {
        clean: bool,
        /// 1005 when the other side gave none, 1006 when it said nothing.
        code: u16,
        reason: String,
    },
}

struct WebSocket {
    id: u32,
    state: u8,
    url: Url,
    protocols: Vec<String>,
    protocol: String,
    extensions: String,
    buffers: bool,
    waiting: usize,
    /// The program around the page knows of it.
    asked: bool,
    inbox: VecDeque<News>,
}
host_data!(WebSocket, |_s, _m| {}, |s| {
    let of = |n: &News| match n {
        News::Message(f) => 50 + f.len(),
        _ => 100,
    };
    300 + s.inbox.iter().map(of).sum::<usize>()
});
/// All that have not been closed. They hear from outside, so they stay though
/// no script knows them any more.
#[derive(Default)]
struct Sockets {
    all: Vec<(u32, Obj, RealmId)>,
    last: u32,
}
impl Part for Sockets {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.all.iter().for_each(|s| m.object(s.1));
    }
}

pub static WEB_SOCKET: Interface = Interface {
    name: "WebSocket",
    parent: Some(&EVENT_TARGET),
    make: Some((1, make)),
    attrs: &[
        ro("url", |vm, c| {
            let s = this(vm, c.this)?.1.url.href();
            Ok(vm.new_str(&s))
        }),
        ro("readyState", |vm, c| {
            let state = this(vm, c.this)?.1.state;
            Ok(Value::from_usize(usize::from(state)))
        }),
        ro("bufferedAmount", |vm, c| {
            Ok(Value::from_usize(this(vm, c.this)?.1.waiting))
        }),
        on("onopen"),
        on("onerror"),
        on("onclose"),
        ro("extensions", |vm, c| {
            let s = this(vm, c.this)?.1.extensions.clone();
            Ok(vm.new_str(&s))
        }),
        ro("protocol", |vm, c| {
            let s = this(vm, c.this)?.1.protocol.clone();
            Ok(vm.new_str(&s))
        }),
        on("onmessage"),
        rw(
            "binaryType",
            |vm, c| {
                let buffers = this(vm, c.this)?.1.buffers;
                Ok(vm.new_str(if buffers { "arraybuffer" } else { "blob" }))
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                let v = conv::text(vm, v)?.to_str();
                let s = this(vm, c.this)?.1;
                // Any other word changes nothing.
                match &*v {
                    "arraybuffer" => s.buffers = true,
                    "blob" => s.buffers = false,
                    _ => {}
                }
                Ok(Value::UNDEFINED)
            },
        ),
    ],
    methods: &[op("close", 0, close), op("send", 1, send)],
    consts: &[
        ("CONNECTING", CONNECTING as u32),
        ("OPEN", OPEN as u32),
        ("CLOSING", CLOSING as u32),
        ("CLOSED", CLOSED as u32),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &WEB_SOCKET);
}
fn this(vm: &mut Vm, v: Value) -> Res<(Obj, &mut WebSocket)> {
    match is::<WebSocket>(vm, v) {
        Some(o) => Ok((o, of(vm, o))),
        None => illegal_this(vm),
    }
}

fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor WebSocket requires 'new'"));
    }
    need(vm, c, 1)?;
    let address = c.arg(vm, 0);
    let address = conv::usv(vm, address)?.to_str();
    let protocols = c.arg(vm, 1);
    let protocols = protocols_of(vm, protocols)?;
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let mut url = Url::parse(&address, Url::parse(&base, None).as_ref());
    if let Some(u) = &mut url {
        match &*u.scheme {
            "http" => u.set_protocol("ws"),
            "https" => u.set_protocol("wss"),
            _ => {}
        }
    }
    let right = |u: &Url| matches!(&*u.scheme, "ws" | "wss") && u.fragment.is_none();
    let Some(url) = url.filter(right) else {
        let why = format!("'{address}' is not the address of a socket.");
        return Err(dom_error(vm, "SyntaxError", &why));
    };
    for (i, p) in protocols.iter().enumerate() {
        if !crate::fetch::mime::is_token(p)
            || protocols[..i].iter().any(|o| o.eq_ignore_ascii_case(p))
        {
            let why = format!("The protocol '{p}' is not valid, or is there twice.");
            return Err(dom_error(vm, "SyntaxError", &why));
        }
    }
    let proto = page(vm).proto_for(c, &WEB_SOCKET).resolve(vm)?;
    let sockets = page(vm).part::<Sockets>();
    sockets.last += 1;
    let id = sockets.last;
    let data = WebSocket {
        id,
        state: CONNECTING,
        url,
        protocols,
        protocol: String::new(),
        extensions: String::new(),
        buffers: false,
        waiting: 0,
        asked: false,
        inbox: VecDeque::new(),
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    let r = vm.realm_of(o);
    page(vm).part::<Sockets>().all.push((id, o, r));
    // The script may close it again before anybody has been bothered.
    queue_for(vm, o, connect, o.into());
    Ok(o.into())
}
/// One word, a list of them, or options with either.
fn protocols_of(vm: &mut Vm, v: Value) -> Res<Vec<String>> {
    if v.is_undefined() {
        return Ok(Vec::new());
    }
    if let Some(o) = v.as_object() {
        if !vm.get(o, sym::ITERATOR)?.is_nullish() {
            let mut all = Vec::new();
            conv::each(vm, v, |vm, v| {
                all.push(conv::text(vm, v)?.to_str());
                Ok(())
            })?;
            return Ok(all);
        }
        if let Some(v) = conv::member(vm, v, "targetAddressSpace")? {
            let s = vm.to_text(v)?.to_string();
            if !matches!(&*s, "public" | "local" | "loopback") {
                return Err(vm.type_error(&format!("'{s}' is no kind of address.")));
            }
        }
        let own = conv::member(vm, v, "protocols")?.unwrap_or(Value::UNDEFINED);
        // Options are not nested any further.
        return match own.is_object()
            && vm
                .get(own.as_object().unwrap_or(o), sym::ITERATOR)?
                .is_nullish()
        {
            true => Ok(vec![conv::text(vm, own)?.to_str()]),
            false => protocols_of(vm, own),
        };
    }
    Ok(vec![conv::text(vm, v)?.to_str()])
}
fn connect(vm: &mut Vm, v: Value) -> Res<()> {
    let Some(o) = v.as_object() else {
        return Ok(());
    };
    let s = of::<WebSocket>(vm, o);
    if s.state != CONNECTING {
        return Ok(());
    }
    let id = s.id;
    let url = s.url.clone();
    let origin = crate::handler::page_origin(vm);
    let r = vm.realm();
    let url = crate::safe::instead(page(vm), r, &url, false).unwrap_or(url);
    let is_open_to_all = crate::safe::refuses(page(vm), r, &url);
    let is_bad = url
        .port
        .is_some_and(|p| crate::fetch::load::BAD_PORTS.contains(&p));
    let is_ours = crate::csp::may_use_here(vm, crate::csp::What::Connect, &url.href());
    if !shell(vm).sockets() || is_open_to_all || is_bad || !is_ours {
        return lose(vm, o);
    }
    let front = crate::asker::front(page(vm), r);
    let s = of::<WebSocket>(vm, o);
    s.asked = true;
    let open = Socket::Open {
        id,
        url: url.href(),
        protocols: s.protocols.clone(),
        origin,
        front,
    };
    ask::ask(vm, Ask::Socket(open));
    Ok(())
}

fn close(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = this(vm, c.this)?;
    let (code, reason) = (c.arg(vm, 0), c.arg(vm, 1));
    let code = match code.is_undefined() {
        true => None,
        false => {
            let n = vm.to_number(code)?;
            let n = if n.is_nan() {
                0.0
            } else {
                n.clamp(0.0, 65535.0)
            };
            Some(n.round_ties_even() as u16)
        }
    };
    let reason = match reason.is_undefined() {
        true => String::new(),
        false => conv::usv(vm, reason)?.to_str(),
    };
    if code.is_some_and(|c| c != 1000 && !(3000..5000).contains(&c)) {
        let why = "The code has to be 1000 or one from 3000 to 4999.";
        return Err(dom_error(vm, "InvalidAccessError", why));
    }
    if reason.len() > REASON {
        let why = "The reason may take 123 bytes at most.";
        return Err(dom_error(vm, "SyntaxError", why));
    }
    let s = of::<WebSocket>(vm, o);
    let (id, asked, state) = (s.id, s.asked, s.state);
    if state >= CLOSING {
        return Ok(Value::UNDEFINED);
    }
    s.state = CLOSING;
    if asked {
        ask::ask(vm, Ask::Socket(Socket::Close { id, code, reason }));
    }
    if state == CONNECTING {
        // Nobody has to be waited for: there is no connection yet.
        queue_for(
            vm,
            o,
            |vm, v| match v.as_object() {
                Some(o) => lose(vm, o),
                None => Ok(()),
            },
            o.into(),
        );
    }
    Ok(Value::UNDEFINED)
}
fn send(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = this(vm, c.this)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let frame = if let Some(b) = crate::blob::contents(vm, v) {
        Frame::Bytes(b.data.get().to_vec())
    } else if let Some(b) = crate::streams::buffer::source(vm, v)? {
        Frame::Bytes(b)
    } else {
        Frame::Text(conv::usv(vm, v)?.to_str())
    };
    let s = of::<WebSocket>(vm, o);
    let id = s.id;
    if s.state == CONNECTING {
        let why = "The connection is still being made.";
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    // What is said after the end counts as waiting for ever.
    s.waiting += frame.len();
    if s.state == OPEN {
        page(vm).charge(frame.len() + 100);
        ask::ask(vm, Ask::Socket(Socket::Send { id, frame }));
    }
    Ok(Value::UNDEFINED)
}

/// The program around the page says what has become of a connection. What it
/// says of one that is over is not heard.
pub fn tell(vm: &mut Vm, id: u32, news: News) {
    let all = &page(vm).part::<Sockets>().all;
    let Some(o) = all.iter().find(|s| s.0 == id).map(|s| s.1) else {
        return;
    };
    let s = of::<WebSocket>(vm, o);
    if let News::Sent(n) = news {
        s.waiting = s.waiting.saturating_sub(n);
        return;
    }
    let size = match &news {
        News::Message(f) => f.len(),
        _ => 0,
    };
    s.inbox.push_back(news);
    page(vm).charge(size + 100);
    // It is heard in the turn of the window or worker that the socket is from.
    queue_for(vm, o, hear, o.into());
}
fn hear(vm: &mut Vm, v: Value) -> Res<()> {
    let Some(o) = v.as_object() else {
        return Ok(());
    };
    let s = of::<WebSocket>(vm, o);
    let id = s.id;
    match s.inbox.pop_front() {
        Some(News::Opened {
            protocol,
            extensions,
        }) => {
            if s.state != CONNECTING {
                return Ok(());
            }
            if !protocol.is_empty() && !s.protocols.contains(&protocol) {
                // The server speaks in a way that nobody has asked for.
                s.state = CLOSING;
                let close = Socket::Close {
                    id,
                    code: None,
                    reason: String::new(),
                };
                ask::ask(vm, Ask::Socket(close));
                return lose(vm, o);
            }
            (s.state, s.protocol, s.extensions) = (OPEN, protocol, extensions);
            fire(vm, Target::Obj(o), "open", QUIET).map(|_| ())
        }
        Some(News::Message(f)) if s.state == OPEN => message(vm, o, f),
        Some(News::Closed {
            clean,
            code,
            reason,
        }) => over(vm, o, clean, code, &reason),
        Some(News::Message(_) | News::Sent(_)) | None => Ok(()),
    }
}
fn message(vm: &mut Vm, o: Obj, f: Frame) -> Res<()> {
    let s = of::<WebSocket>(vm, o);
    let (origin, buffers) = (s.url.origin(), s.buffers);
    let data = match f {
        Frame::Text(t) => vm.new_str(&t),
        Frame::Bytes(b) if buffers => vm.new_buffer(b).into(),
        Frame::Bytes(b) => crate::blob::new_blob(vm, b, String::new()).into(),
    };
    vm.root(data);
    let origin = vm.new_str(&origin);
    vm.root(origin);
    let fields = [("data", data), ("origin", origin)];
    let e = trusted(vm, &MESSAGE_EVENT, "message", QUIET, &fields);
    dispatch(vm, Target::Obj(o), e).map(|_| ())
}
/// There is no connection, and nobody can say why.
fn lose(vm: &mut Vm, o: Obj) -> Res<()> {
    over(vm, o, false, LOST, "")
}
fn over(vm: &mut Vm, o: Obj, clean: bool, code: u16, reason: &str) -> Res<()> {
    let s = of::<WebSocket>(vm, o);
    if s.state == CLOSED {
        return Ok(());
    }
    s.state = CLOSED;
    let id = s.id;
    page(vm).part::<Sockets>().all.retain(|s| s.0 != id);
    if !clean {
        fire(vm, Target::Obj(o), "error", QUIET)?;
    }
    let reason = vm.new_str(reason);
    vm.root(reason);
    let fields = [
        ("wasClean", Value::bool(clean)),
        ("code", Value::from_usize(usize::from(code))),
        ("reason", reason),
    ];
    let e = trusted(vm, &CLOSE_EVENT, "close", QUIET, &fields);
    dispatch(vm, Target::Obj(o), e).map(|_| ())
}

/// Whether a window has a connection that is not closed.
pub fn has(p: &Page, r: RealmId) -> bool {
    p.part_ref::<Sockets>()
        .is_some_and(|s| s.all.iter().any(|s| s.2 == r))
}
/// A window or worker is gone, and its connections with it.
pub fn window_gone(p: &mut Page, r: RealmId) {
    if p.part_ref::<Sockets>().is_none_or(|s| s.all.is_empty()) {
        return;
    }
    let all = &mut p.part::<Sockets>().all;
    let gone: Vec<u32> = all.iter().filter(|s| s.2 == r).map(|s| s.0).collect();
    all.retain(|s| s.2 != r);
    for id in gone {
        ask::leave(
            p,
            Ask::Socket(Socket::Close {
                id,
                code: Some(1001),
                reason: String::new(),
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Offline;
    use crate::shell::{set_shell, Shell};
    use crate::{LivePage, Options};
    use std::time::Duration;

    struct Connected;
    impl Shell for Connected {
        fn sockets(&mut self) -> bool {
            true
        }
    }
    const START: &str = "<script>
        var log = [];
        const watch = s => {
            for (const k of ['open', 'message', 'error', 'close']) s.addEventListener(k, e =>
                log.push(k + (e.data ?? '') + (e.code ? e.code + e.reason + e.wasClean : '')));
            return s;
        };
        const name = f => { try { f(); return 'fine'; } catch (e) { return e.name; } };
    </script>";
    fn open(url: &str, connected: bool) -> LivePage {
        let mut p = LivePage::new(url, Options::default(), Box::new(Offline::new()));
        if connected {
            set_shell(&mut p.vm, Box::new(Connected));
        }
        p.read(START);
        p.end();
        p
    }
    fn page_at_home() -> LivePage {
        open("https://example.com/a/", true)
    }
    #[track_caller]
    fn says(p: &mut LivePage, script: &str, want: &str) {
        assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        p.run(Duration::from_secs(1));
    }
    fn sockets(p: &mut LivePage) -> Vec<Socket> {
        let of = |a| match a {
            Ask::Socket(s) => Some(s),
            _ => None,
        };
        p.asks().into_iter().filter_map(of).collect()
    }
    fn news(p: &mut LivePage, id: u32, news: News) {
        p.act(|vm| {
            tell(vm, id, news);
            Ok(())
        });
        p.run(Duration::from_secs(1));
    }
    fn opened(protocol: &str) -> News {
        News::Opened {
            protocol: protocol.into(),
            extensions: String::new(),
        }
    }

    #[test]
    fn without_a_connection_a_socket_reports_an_error_and_closes() {
        let mut p = open("https://example.com/", false);
        says(
            &mut p,
            "var s = watch(new WebSocket('/x')); s.readyState + s.url",
            "0wss://example.com/x",
        );
        says(&mut p, "log + s.readyState", "error,close1006false3");
        assert!(p.asks().is_empty());
        // A page that came safely does not open a connection anybody can read.
        let mut p = page_at_home();
        says(
            &mut p,
            "watch(new WebSocket('ws://example.com')).url",
            "ws://example.com/",
        );
        says(
            &mut p,
            "watch(new WebSocket('wss://example.com:25')).url",
            "wss://example.com:25/",
        );
        says(
            &mut p,
            "log.join()",
            "error,close1006false,error,close1006false",
        );
        assert!(p.asks().is_empty());
    }
    #[test]
    fn a_connection_is_made_used_and_closed_through_the_program() {
        let mut p = page_at_home();
        says(
            &mut p,
            "var s = watch(new WebSocket('wss://example.org/y?z', ['a', 'b']));
            name(() => s.send('x')) + s.binaryType + s.protocol",
            "InvalidStateErrorblob",
        );
        let want = Socket::Open {
            id: 1,
            url: "wss://example.org/y?z".into(),
            protocols: vec!["a".into(), "b".into()],
            origin: "https://example.com".into(),
            front: "https://example.com".into(),
        };
        assert_eq!(sockets(&mut p), [want]);
        news(&mut p, 1, opened("b"));
        says(
            &mut p,
            "s.send('häh'); s.send(new Uint8Array([1, 2]).subarray(1)); s.send(new Blob(['xy']));
            [log, s.readyState, s.protocol, s.bufferedAmount].join()",
            "open,1,b,7",
        );
        let sent = |frame| Socket::Send { id: 1, frame };
        let want = [
            sent(Frame::Text("häh".into())),
            sent(Frame::Bytes(vec![2])),
            sent(Frame::Bytes(b"xy".to_vec())),
        ];
        assert_eq!(sockets(&mut p), want);
        news(&mut p, 1, News::Sent(5));
        news(&mut p, 1, News::Message(Frame::Text("hello".into())));
        news(&mut p, 1, News::Message(Frame::Bytes(vec![1])));
        says(
            &mut p,
            "s.binaryType = 'none'; s.binaryType = 'arraybuffer'; s.bufferedAmount",
            "2",
        );
        news(&mut p, 1, News::Message(Frame::Bytes(vec![1, 2, 3])));
        let want = "open,messagehello,message[object Blob],message[object ArrayBuffer]";
        says(&mut p, "log.join()", want);
        says(
            &mut p,
            "log = [];
            [name(() => s.close(1001)), name(() => s.close(1000, 'x'.repeat(124))),
                name(() => s.close(3000, 'done')), name(() => s.close()), s.readyState].join()",
            "InvalidAccessError,SyntaxError,fine,fine,2",
        );
        let want = Socket::Close {
            id: 1,
            code: Some(3000),
            reason: "done".into(),
        };
        assert_eq!(sockets(&mut p), [want]);
        // What still comes is not heard.
        news(&mut p, 1, News::Message(Frame::Text("late".into())));
        let closed = News::Closed {
            clean: true,
            code: 3000,
            reason: "done".into(),
        };
        news(&mut p, 1, closed.clone());
        news(&mut p, 1, closed);
        says(
            &mut p,
            "s.send('abc'); log.join() + s.readyState + s.bufferedAmount",
            "close3000donetrue35",
        );
        assert!(p.asks().is_empty());
    }
    #[test]
    fn only_addresses_and_protocols_that_can_be_are_taken() {
        let mut p = page_at_home();
        for (args, want) in [
            ("'ftp://example.com/'", "SyntaxError"),
            ("'wss://example.com/#x'", "SyntaxError"),
            ("'wss://'", "SyntaxError"),
            ("'/', ['a', 'a']", "SyntaxError"),
            ("'/', 'a b'", "SyntaxError"),
            ("'/', ''", "SyntaxError"),
            ("", "TypeError"),
            ("'https://example.com', []", "fine"),
        ] {
            says(&mut p, &format!("name(() => new WebSocket({args}))"), want);
        }
        says(
            &mut p,
            "name(() => WebSocket('/')) + WebSocket.CLOSED",
            "TypeError3",
        );
    }
    #[test]
    fn a_connection_can_be_given_up_before_it_is_there() {
        let mut p = page_at_home();
        says(&mut p, "watch(new WebSocket('/')).close()", "undefined");
        assert!(p.asks().is_empty());
        says(
            &mut p,
            "var s = watch(new WebSocket('/')); log.join()",
            "error,close1006false",
        );
        assert_eq!(sockets(&mut p).len(), 1);
        says(&mut p, "log = []; s.close(); s.readyState", "2");
        assert!(matches!(sockets(&mut p)[..], [Socket::Close { id: 2, .. }]));
        news(&mut p, 2, opened(""));
        says(&mut p, "log.join()", "error,close1006false");
        // Nor is one kept whose server speaks as nobody has asked.
        says(&mut p, "log = []; watch(new WebSocket('/')); 1", "1");
        news(&mut p, 3, opened("other"));
        says(&mut p, "log.join()", "error,close1006false");
        assert_eq!(sockets(&mut p).len(), 2);
    }
    #[test]
    fn a_worker_has_sockets_that_end_with_it() {
        let mut p = page_at_home();
        says(
            &mut p,
            "const code = `const s = new WebSocket('wss://example.org/');
                s.onmessage = e => { postMessage(e.data); s.send('back'); }`;
            var w = new Worker(URL.createObjectURL(new Blob([code])));
            w.onmessage = e => log.push(e.data); 1",
            "1",
        );
        assert!(matches!(sockets(&mut p)[..], [Socket::Open { .. }]));
        news(&mut p, 1, opened(""));
        news(&mut p, 1, News::Message(Frame::Text("there".into())));
        says(&mut p, "log.join()", "there");
        assert!(matches!(sockets(&mut p)[..], [Socket::Send { id: 1, .. }]));
        says(&mut p, "w.terminate()", "undefined");
        assert!(matches!(sockets(&mut p)[..], [Socket::Close { id: 1, .. }]));
    }
    #[test]
    fn no_word_to_a_socket_is_lost_however_many_there_are() {
        let mut p = page_at_home();
        says(&mut p, "var s = new WebSocket('/'); 1", "1");
        news(&mut p, 1, opened(""));
        p.asks();
        says(
            &mut p,
            "for (let i = 0; i < 1000; i++) { s.send(i); history.replaceState(i, '', '#' + i); } 1",
            "1",
        );
        assert_eq!(sockets(&mut p).len(), 1000);
    }
}
