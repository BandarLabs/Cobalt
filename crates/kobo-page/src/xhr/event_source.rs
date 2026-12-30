//! `EventSource`: a connection on which a server says something now and then.

use crate::conv;
use crate::event::{Target, EVENT_TARGET, MESSAGE_EVENT, QUIET};
use crate::fetch::load::{self, Ask, Credentials, News};
use crate::fetch::mime;
use crate::handler::on;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::page::page;
use crate::streams::{host_data, of};
use crate::url::Url;
use encoding_rs::{Decoder, UTF_8};
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};

const CONNECTING: u8 = 0;
const OPEN: u8 = 1;
const CLOSED: u8 = 2;

/// The longest time between two attempts to reach a server that is away.
const LONGEST: f64 = 60_000.0;

struct EventSource {
    state: u8,
    url: Url,
    credentials: bool,
    load: u64,
    timer: Option<u32>,
    /// Milliseconds to wait before connecting again, and attempts in a row that
    /// came to nothing.
    pause: f64,
    failures: u32,
    origin: String,
    reader: Reader,
}
host_data!(EventSource, |_s, _m| {});

/// Takes a stream of text apart into events.
struct Reader {
    decoder: Decoder,
    line: String,
    /// The last thing read was a carriage return, which a line feed may follow
    /// without ending another line.
    after_return: bool,
    data: String,
    kind: String,
    /// The last event's number as read, and as it stands for reconnecting.
    id: String,
    last: String,
    pause: Option<f64>,
}
#[derive(Debug, PartialEq)]
struct Message {
    kind: String,
    data: String,
    id: String,
}
impl Reader {
    fn new(last: String) -> Reader {
        Reader {
            decoder: UTF_8.new_decoder_with_bom_removal(),
            line: String::new(),
            after_return: false,
            data: String::new(),
            kind: String::new(),
            id: last.clone(),
            last,
            pause: None,
        }
    }
    fn read(&mut self, bytes: &[u8]) -> Vec<Message> {
        let room = self.decoder.max_utf8_buffer_length(bytes.len());
        let mut text = String::with_capacity(room.unwrap_or(bytes.len() * 3 + 16));
        let _ = self.decoder.decode_to_string(bytes, &mut text, false);
        let mut out = Vec::new();
        let mut rest = text.as_str();
        while !rest.is_empty() {
            if std::mem::take(&mut self.after_return) {
                rest = rest.strip_prefix('\n').unwrap_or(rest);
            }
            let Some(i) = rest.find(['\n', '\r']) else {
                self.line.push_str(rest);
                break;
            };
            self.line.push_str(&rest[..i]);
            self.after_return = rest.as_bytes()[i] == b'\r';
            rest = &rest[i + 1..];
            let line = std::mem::take(&mut self.line);
            out.extend(self.line(&line));
        }
        out
    }
    fn line(&mut self, line: &str) -> Option<Message> {
        if line.is_empty() {
            self.last.clone_from(&self.id);
            let kind = std::mem::take(&mut self.kind);
            let mut data = std::mem::take(&mut self.data);
            data.pop()?;
            return Some(Message {
                kind: if kind.is_empty() {
                    "message".into()
                } else {
                    kind
                },
                data,
                id: self.last.clone(),
            });
        }
        let (name, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match name {
            "event" => self.kind = value.into(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "id" if !value.contains('\0') => self.id = value.into(),
            "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                self.pause = value.parse().ok();
            }
            _ => {}
        }
        None
    }
}

pub static EVENT_SOURCE: Interface = Interface {
    name: "EventSource",
    parent: Some(&EVENT_TARGET),
    make: Some((1, make)),
    attrs: &[
        ro("url", |vm, c| {
            let s = this(vm, c.this)?.url.href();
            Ok(vm.new_str(&s))
        }),
        ro("withCredentials", |vm, c| {
            Ok(this(vm, c.this)?.credentials.into())
        }),
        ro("readyState", |vm, c| {
            Ok(Value::from_usize(usize::from(this(vm, c.this)?.state)))
        }),
        on("onopen"),
        on("onmessage"),
        on("onerror"),
    ],
    methods: &[op("close", 0, |vm, c| {
        this(vm, c.this)?;
        if let Some(o) = c.this.as_object() {
            stop(vm, o);
        }
        Ok(Value::UNDEFINED)
    })],
    consts: &[
        ("CONNECTING", CONNECTING as u32),
        ("OPEN", OPEN as u32),
        ("CLOSED", CLOSED as u32),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &EVENT_SOURCE);
}
fn this(vm: &mut Vm, v: Value) -> Res<&mut EventSource> {
    if vm.host_data::<EventSource>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor EventSource requires 'new'"));
    }
    need(vm, c, 1)?;
    let (url, init) = (c.arg(vm, 0), c.arg(vm, 1));
    let url = conv::usv(vm, url)?.to_str();
    let credentials = conv::member_bool(vm, init, "withCredentials", false)?;
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let encoding = crate::location::encoding_of(vm, doc);
    let base = Url::parse(&base, None);
    let Some(url) = Url::parse_in(&url, base.as_ref(), encoding) else {
        let why = format!("'{url}' is not an address.");
        return Err(crate::error::dom_error(vm, "SyntaxError", &why));
    };
    let proto = page(vm).proto_for(c, &EVENT_SOURCE).resolve(vm)?;
    let data = EventSource {
        state: CONNECTING,
        url,
        credentials,
        load: 0,
        timer: None,
        pause: 3000.0,
        failures: 0,
        origin: String::new(),
        reader: Reader::new(String::new()),
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    connect(vm, o);
    Ok(o.into())
}
fn connect(vm: &mut Vm, o: Obj) {
    let s = of::<EventSource>(vm, o);
    let mut ask = Ask::get(s.url.clone());
    ask.cache = "no-store";
    ask.initiator = load::EVENTS;
    ask.headers = vec![("Accept".into(), "text/event-stream".into())];
    if !s.reader.last.is_empty() {
        // Headers hold bytes, one to a character.
        let id = s.reader.last.bytes().map(char::from).collect();
        ask.headers.push(("Last-Event-ID".into(), id));
    }
    if s.credentials {
        ask.credentials = Credentials::Include;
    }
    let id = load::start(vm, ask, tell, o.into());
    of::<EventSource>(vm, o).load = id;
}
fn stop(vm: &mut Vm, o: Obj) {
    let s = of::<EventSource>(vm, o);
    s.state = CLOSED;
    let (id, timer) = (s.load, s.timer.take());
    load::cancel(vm, id);
    if let Some(t) = timer {
        crate::task::cancel(vm, t);
    }
}
fn say(vm: &mut Vm, o: Obj, kind: &str) -> Res<()> {
    crate::event::fire(vm, Target::Obj(o), kind, QUIET).map(|_| ())
}
fn tell(vm: &mut Vm, owner: Value, news: News) -> Res<()> {
    let Some(o) = owner.as_object() else {
        return Ok(());
    };
    match news {
        News::Sent(_) => Ok(()),
        News::Head(a, _) => {
            let kind = mime::of_header(a.header("content-type").as_deref());
            let right = kind.is_some_and(|k| k.essence() == "text/event-stream");
            if a.status != 200 || !right {
                stop(vm, o);
                return say(vm, o, "error");
            }
            let s = of::<EventSource>(vm, o);
            s.state = OPEN;
            s.failures = 0;
            s.origin = crate::url::origin(a.url());
            say(vm, o, "open")
        }
        News::Data(d) => {
            let s = of::<EventSource>(vm, o);
            let all = s.reader.read(d);
            if let Some(p) = s.reader.pause {
                s.pause = p;
            }
            for m in all {
                if of::<EventSource>(vm, o).state == CLOSED {
                    break;
                }
                message(vm, o, &m)?;
            }
            Ok(())
        }
        News::Stopped => {
            stop(vm, o);
            say(vm, o, "error")
        }
        // It would be the same another time.
        News::Failed(_) if load::was_refused(vm) => {
            stop(vm, o);
            say(vm, o, "error")
        }
        News::Done | News::Failed(_) => {
            let s = of::<EventSource>(vm, o);
            if s.state == CLOSED {
                return Ok(());
            }
            s.state = CONNECTING;
            // What was read in part is dropped, but not the last number.
            s.reader = Reader::new(s.reader.last.clone());
            let wait = s.pause * f64::from(1u32 << s.failures.min(10));
            let wait = wait.min(LONGEST.max(s.pause));
            s.failures += 1;
            say(vm, o, "error")?;
            if of::<EventSource>(vm, o).state != CONNECTING {
                return Ok(());
            }
            let t = crate::task::after(
                vm,
                wait,
                |vm, v| {
                    if let Some(o) = v.as_object() {
                        of::<EventSource>(vm, o).timer = None;
                        connect(vm, o);
                    }
                    Ok(())
                },
                owner,
            );
            of::<EventSource>(vm, o).timer = Some(t);
            Ok(())
        }
    }
}
fn message(vm: &mut Vm, o: Obj, m: &Message) -> Res<()> {
    let mark = vm.mark();
    let origin = of::<EventSource>(vm, o).origin.clone();
    let mut texts = [Value::NULL; 3];
    for (v, s) in texts.iter_mut().zip([&m.data, &origin, &m.id]) {
        *v = vm.new_str(s);
        vm.root(*v);
    }
    let e = crate::event::trusted(
        vm,
        &MESSAGE_EVENT,
        &m.kind,
        QUIET,
        &[
            ("data", texts[0]),
            ("origin", texts[1]),
            ("lastEventId", texts[2]),
        ],
    );
    vm.root(e.into());
    crate::event::dispatch(vm, Target::Obj(o), e)?;
    vm.release(mark);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_that_the_rules_of_the_page_refuse_is_not_asked_for_again() {
        let options = crate::Options {
            headers: vec![(
                "Content-Security-Policy".into(),
                "connect-src 'self'".into(),
            )],
            ..Default::default()
        };
        let body = "<script>s = new EventSource('https://far.example/'); told = [];
            s.onerror = () => told.push(s.readyState)</script>";
        let mut p = crate::frame_tests::shown_with(options, body, "").0;
        let said = p.eval("told.join() + ' ' + s.readyState");
        assert_eq!(said.expect("a script of ours"), "2 2");
    }

    #[test]
    fn events_are_read_whatever_ends_the_lines_and_wherever_the_parts_break() {
        let text = "\u{feff}: hello\r\ndata: one\r\ndata:two\r\rid: 7\nevent: news\ndata\n\nretry: 50\nid: 8\n\ndata: cut off";
        let whole = Reader::new(String::new()).read(text.as_bytes());
        let message = |kind: &str, data: &str, id: &str| Message {
            kind: kind.into(),
            data: data.into(),
            id: id.into(),
        };
        assert_eq!(
            whole,
            [message("message", "one\ntwo", ""), message("news", "", "7")]
        );
        let mut r = Reader::new(String::new());
        let parts: Vec<Message> = text.bytes().flat_map(|b| r.read(&[b])).collect();
        assert_eq!(parts, whole);
        assert_eq!((r.pause, &*r.last), (Some(50.0), "8"));
    }
}
