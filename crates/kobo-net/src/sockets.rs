//! Connections that stay open, over which both sides say something at any
//! time: `WebSocket`s.
//!
//! An application never has a socket. It names a connection, says what is to
//! be sent and asks what has come, in tasks: see [`kobo_protocol::sockets`].
//! This is the side that has the connections.
//!
//! # How one is opened
//!
//! The greeting is an HTTP request like any other, so it goes through what
//! every framed one goes through: the address is `https`, a name from outside
//! that leads into the house is refused, the certificate is checked, and the
//! same headers are the application's to set. The answer comes back framed too,
//! whatever it is, because a server may set a cookie with it.
//!
//! # Who does the work
//!
//! One thread for all connections of an application. It waits in the kernel
//! until one of them has something to read or room to write, or until the
//! application wants something, and not for a clock: a connection on which
//! nothing happens costs no processor time and no radio. When the last one has
//! closed the thread ends. Nothing is ever sent to find out whether a server
//! is still there, for that would wake the radio for nothing, many times an
//! hour. What a server asks is answered.
//!
//! # What waits where
//!
//! What has come waits here until the application asks for it, up to
//! [`ROOM`]. Then nothing more is read, the connection fills up, and the
//! server waits. What the application says waits in the application: it is
//! told when a message has left, and only then has room here for the next.

use super::exchanged::{base64, greeted, Exchange, Sending, Verb, SWITCHED};
use super::messages::{write_frame, Part, Reader, BYTES, CLOSE, NO_CODE, PONG, TEXT};
use super::{
    connect as connect_to, flush_cancellable, header, parse, write_all_cancellable, Address, Held,
    Reach, Reply, WriteFailure, MAX_HEADER_BYTES, MAX_RESPONSE_HEADERS, REQUEST_HEAD_TIMEOUT,
    USER_AGENT,
};
use kobo_protocol::channel;
use kobo_protocol::sockets::{add_news, News, Said, MAX_SOCKETS};
use kobo_protocol::TaskError;
use ring::rand::{SecureRandom as _, SystemRandom};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use std::fmt::Write as _;
use std::io::{self, ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How much may wait for an application that does not ask for it. One message
/// more may go over it, and one unfinished one for each connection is held
/// beside it.
pub const ROOM: usize = 512 * 1024;

/// How long a server may take to answer a greeting.
const GREETING: Duration = Duration::from_secs(30);

/// How long a server may take to say that it is done as well.
const FAREWELL: Duration = Duration::from_secs(5);

/// How long nothing at all of a message may leave before the connection is
/// taken for lost. This is how a reader that was carried out of range finds
/// out, and only when it has something to say.
const STALLED: Duration = Duration::from_secs(30);

/// How far this lets the rest of the reader go first, as other tasks do.
const NICENESS: i32 = 5;

/// How often one connection is read before the others have their turn.
const TURNS: usize = 16;

/// What an end is called that nobody announced.
const LOST: u16 = 1006;
/// What a server is told when an application is put away.
const LEAVING: u16 = 1001;

/// Added to the key of a greeting before it is digested, which shows that a
/// server knows what it is being asked. From RFC 6455.
const SEAL: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// What a server is told it may compress with.
const OFFERED: &str = "permessage-deflate; client_max_window_bits";

/// Headers of a greeting that say how the connection itself works.
const OWNED: [&str; 4] = [
    "sec-websocket-key",
    "sec-websocket-version",
    "sec-websocket-accept",
    "sec-websocket-extensions",
];

/// What came of greeting a server.
pub struct Greeted {
    /// Its answer, framed as every other is, with 101 for its status when the
    /// connection is open.
    pub answer: Vec<u8>,
    /// There when it is.
    pub open: Option<Open>,
}

/// An open connection that nobody looks after yet: see [`Sockets::keep`].
pub struct Open {
    held: Held,
    reader: Reader,
}

/// Greets the server at `url`, which begins with `https`.
///
/// `exchange` is a `GET` with whatever the application sends along. A header
/// that says how the connection works is refused, as in every request.
///
/// # Errors
///
/// As [`super::exchange_framed`], and [`TaskError::Unreachable`] for a server
/// that agrees to something else than it was asked.
pub fn greet(
    url: &str,
    exchange: &Exchange<'_>,
    cancel: &AtomicBool,
) -> Result<Greeted, TaskError> {
    let asking = &exchange.asking;
    let is_owned = |name: &str| OWNED.iter().any(|owned| name.eq_ignore_ascii_case(owned));
    if asking.verb != Verb::Get
        || !matches!(exchange.body, Sending::Text)
        || asking.headers.iter().any(|(name, _)| is_owned(name))
        || !exchange.may_go_to(url)
    {
        return Err(TaskError::Denied);
    }
    let address = parse(url)?;
    let mut key = [0; 16];
    SystemRandom::new()
        .fill(&mut key)
        .map_err(|_| TaskError::Unreachable)?;
    let key = base64(&key);
    let cancelled = || cancel.load(Ordering::SeqCst);
    let mut held = connect_to(&address, Reach::NotHome, &cancelled)?;
    let mut tls = rustls::Stream::new(&mut held.connection, &mut held.socket);
    let deadline = Instant::now() + REQUEST_HEAD_TIMEOUT;
    write_all_cancellable(
        &mut tls,
        greeting(&address, exchange, &key).as_bytes(),
        deadline,
        &cancelled,
    )
    .and_then(|()| flush_cancellable(&mut tls, deadline, &cancelled))
    .map_err(WriteFailure::task_error)?;
    let (response, end) = answer(&mut tls, &cancelled)?;

    let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    let _ = parsed.parse(&response);
    let status = parsed.code.ok_or(TaskError::Unreachable)?;
    let answer = greeted(status, url, parsed.headers)?;
    if status != SWITCHED {
        return Ok(Greeted { answer, open: None });
    }
    let wanted = asking
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-protocol"))
        .map_or("", |(_, value)| value);
    let may_pack = agreed(parsed.headers, &key, wanted).ok_or(TaskError::Unreachable)?;
    let mut reader = Reader::new(may_pack);
    // The first message may have come together with the answer.
    reader.feed(&response[end..]);
    Ok(Greeted {
        answer,
        open: Some(Open { held, reader }),
    })
}

fn greeting(address: &Address, exchange: &Exchange<'_>, key: &str) -> String {
    let mut head = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Extensions: {OFFERED}\r\n",
        address.path, address.authority
    );
    if !exchange.asking.names_the_client() {
        write!(head, "User-Agent: {USER_AGENT}\r\n").expect("writing to a String cannot fail");
    }
    for (name, value) in &exchange.asking.headers {
        write!(head, "{name}: {value}\r\n").expect("writing to a String cannot fail");
    }
    if let Some(sign_in) = exchange.sign_in {
        write!(head, "Authorization: {}\r\n", sign_in.value)
            .expect("writing to a String cannot fail");
    }
    head.push_str("\r\n");
    head
}

/// Reads the head of the answer, and gives it with where it ends. Whatever
/// came behind it is still there. What only announces an answer is dropped.
fn answer(
    tls: &mut impl Read,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, usize), TaskError> {
    let since = Instant::now();
    let mut response = Vec::new();
    let mut seen = 0;
    let mut piece = [0; 4096];
    loop {
        let mut headers = [httparse::EMPTY_HEADER; MAX_RESPONSE_HEADERS];
        let mut parsed = httparse::Response::new(&mut headers);
        match parsed.parse(&response) {
            Ok(httparse::Status::Complete(end)) => match parsed.code {
                Some(100 | 102..=199) => {
                    response.drain(..end);
                    continue;
                }
                _ => return Ok((response, end)),
            },
            Ok(httparse::Status::Partial) => {}
            Err(_) => return Err(TaskError::Unreachable),
        }
        if cancelled() || since.elapsed() >= GREETING {
            return Err(TaskError::TimedOut);
        }
        match tls.read(&mut piece) {
            Ok(0) => return Err(TaskError::Unreachable),
            Ok(read) => {
                seen += read;
                if seen > MAX_HEADER_BYTES {
                    return Err(TaskError::Unreachable);
                }
                response.extend_from_slice(&piece[..read]);
            }
            Err(error) if is_a_pause(&error) => {}
            Err(_) => return Err(TaskError::Unreachable),
        }
    }
}

/// Whether the server has agreed to what it was asked, and then whether it
/// will compress. A proxy that knows nothing of any of this may well answer
/// 101, and what it sent next would be read as messages.
fn agreed(headers: &[httparse::Header<'_>], key: &str, wanted: &str) -> Option<bool> {
    let says = |name: &str, word: &str| {
        header(headers, name).is_some_and(|value| {
            value
                .split(',')
                .any(|one| one.trim().eq_ignore_ascii_case(word))
        })
    };
    let digest = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}{SEAL}").as_bytes(),
    );
    if !says("upgrade", "websocket")
        || !says("connection", "upgrade")
        || header(headers, "sec-websocket-accept").map(str::trim)
            != Some(base64(digest.as_ref()).as_str())
    {
        return None;
    }
    // One way of speaking at most, and one of those that were offered.
    let mut chosen = headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("sec-websocket-protocol"));
    if let Some(one) = chosen.next() {
        let one = std::str::from_utf8(one.value).ok()?.trim();
        if chosen.next().is_some() || !wanted.split(',').any(|offered| offered.trim() == one) {
            return None;
        }
    }
    let mut extensions = headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("sec-websocket-extensions"))
        .filter(|header| !header.value.trim_ascii().is_empty());
    let Some(extension) = extensions.next() else {
        return Some(false);
    };
    let extension = std::str::from_utf8(extension.value).ok()?;
    let mut words = extension.split(';').map(str::trim);
    let is_known = words.next()? == "permessage-deflate"
        && extensions.next().is_none()
        && words.all(|word| {
            // None of them matters here: nothing is compressed on the way
            // out, and what comes may refer as far back as it likes.
            let (name, _) = word.split_once('=').unwrap_or((word, ""));
            matches!(
                name.trim(),
                "server_no_context_takeover"
                    | "client_no_context_takeover"
                    | "server_max_window_bits"
                    | "client_max_window_bits"
            )
        });
    is_known.then_some(true)
}

fn is_a_pause(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

/// The connections of one application.
pub struct Sockets {
    shared: Arc<Shared>,
}

/// A connection's place among the few there are, held while it is opened.
/// Dropped, it is free again.
pub struct Place {
    shared: Arc<Shared>,
    socket: u32,
    serial: u64,
    is_kept: bool,
}

struct Shared {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    slots: Vec<Slot>,
    /// Tells a connection from an earlier one with the same name.
    serials: u64,
    /// What the thread has yet to do.
    orders: Vec<Order>,
    /// What has come, as an application reads it.
    news: Vec<u8>,
    hearing: Option<Reply>,
    /// Rings the thread, when there is one.
    bell: Option<channel::Stream>,
}

struct Slot {
    socket: u32,
    serial: u64,
    is_open: bool,
}

enum Order {
    Keep(Box<Line>),
    Say {
        serial: u64,
        messages: Vec<Said>,
        reply: Reply,
    },
}

impl Default for Sockets {
    fn default() -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::default(),
            }),
        }
    }
}

impl std::fmt::Debug for Sockets {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Sockets")
            .field("open", &self.count())
            .finish_non_exhaustive()
    }
}

impl Sockets {
    /// How many there are, with those that are being opened.
    #[must_use]
    pub fn count(&self) -> usize {
        self.shared.state().slots.len()
    }

    /// Takes a place for a connection called `socket`.
    ///
    /// # Errors
    ///
    /// [`TaskError::Denied`] when there are as many as there may be, or one of
    /// that name.
    pub fn place(&self, socket: u32) -> Result<Place, TaskError> {
        let mut state = self.shared.state();
        if state.slots.len() >= MAX_SOCKETS || state.slots.iter().any(|slot| slot.socket == socket)
        {
            return Err(TaskError::Denied);
        }
        state.serials += 1;
        let serial = state.serials;
        state.slots.push(Slot {
            socket,
            serial,
            is_open: false,
        });
        Ok(Place {
            shared: Arc::clone(&self.shared),
            socket,
            serial,
            is_kept: false,
        })
    }

    /// Sends messages over a connection. `reply` is answered when they have
    /// all left, or cannot any more.
    ///
    /// Only one such lot is taken at a time for each connection, so that an
    /// application which says more than the radio carries keeps the rest
    /// itself.
    pub fn say(&self, socket: u32, messages: Vec<Said>, reply: Reply) {
        let mut state = self.shared.state();
        let slot = state.slots.iter().find(|slot| slot.socket == socket);
        let Some(serial) = slot.filter(|slot| slot.is_open).map(|slot| slot.serial) else {
            drop(state);
            return reply.give(Err(TaskError::NotFound));
        };
        state.orders.push(Order::Say {
            serial,
            messages,
            reply,
        });
        state.ring();
    }

    /// Asks for what has come. `reply` is answered at once when there is
    /// something, and with nothing when there is no connection to hear from.
    /// One that was still waiting is given up for it.
    pub fn hear(&self, reply: Reply) {
        let mut state = self.shared.state();
        let was_full = state.news.len() >= ROOM;
        let earlier = state.hearing.replace(reply);
        let ready = state.ready();
        if was_full {
            state.ring();
        }
        drop(state);
        drop(earlier);
        give(ready);
    }

    /// Gives up whoever waits for news. What comes later is kept for the next.
    pub fn hush(&self) {
        let waiting = self.shared.state().hearing.take();
        drop(waiting);
    }

    /// Ends every connection, and one that is being opened as soon as it is.
    /// The application hears of each that was open.
    ///
    /// For when it is put away, when the reader sleeps, and when Wi-Fi goes.
    pub fn close_all(&self) {
        self.shared.close_all();
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        self.close_all();
    }
}

impl Place {
    /// Looks after the connection from now on. An application has to have
    /// been told that it is open before this, or it may hear from one that it
    /// does not know.
    pub fn keep(mut self, open: Open) {
        self.is_kept = true;
        let line = Line::new(self.serial, open);
        let mut state = self.shared.state();
        let slot = state.slot(self.serial);
        let (Ok(line), Some(slot)) = (line, slot) else {
            // Everything was closed while this one was being opened. The
            // application was told that it is open, so it has to hear.
            add_news(&mut state.news, self.socket, &lost());
            state.slots.retain(|slot| slot.serial != self.serial);
            let ready = state.ready();
            drop(state);
            return give(ready);
        };
        slot.is_open = true;
        state.orders.push(Order::Keep(Box::new(line)));
        if state.bell.is_some() {
            state.ring();
            return;
        }
        let started = channel::pair().and_then(|(bell, rung)| {
            bell.set_nonblocking(true)?;
            rung.set_nonblocking(true)?;
            let shared = Arc::clone(&self.shared);
            thread::Builder::new()
                .name("kobo-sockets".into())
                .spawn(move || {
                    kobo_abi::give_way(NICENESS);
                    look_after(&shared, &rung);
                })?;
            Ok(bell)
        });
        if let Ok(bell) = started {
            state.bell = Some(bell);
        } else {
            drop(state);
            self.shared.close_all();
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if self.is_kept {
            return;
        }
        let mut state = self.shared.state();
        let serial = self.serial;
        state.slots.retain(|slot| slot.serial != serial);
        let ready = state.ready();
        drop(state);
        give(ready);
    }
}

fn lost() -> News {
    News::Closed {
        clean: false,
        code: LOST,
        reason: String::new(),
    }
}

/// Answers outside the lock: whoever is told may ask for more.
fn give(ready: Option<(Reply, Vec<u8>)>) {
    if let Some((reply, news)) = ready {
        reply.give(Ok(news));
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close_all(&self) {
        let mut state = self.state();
        for slot in std::mem::take(&mut state.slots) {
            if slot.is_open {
                add_news(&mut state.news, slot.socket, &lost());
            }
        }
        // Those that were to be said are answered as they are dropped.
        let orders = std::mem::take(&mut state.orders);
        let ready = state.ready();
        state.ring();
        drop(state);
        drop(orders);
        give(ready);
    }
}

impl State {
    fn slot(&mut self, serial: u64) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|slot| slot.serial == serial)
    }

    /// Whoever waits for news and what there is to tell, if both are there.
    fn ready(&mut self) -> Option<(Reply, Vec<u8>)> {
        if self.news.is_empty() && !self.slots.is_empty() {
            return None;
        }
        let reply = self.hearing.take()?;
        Some((reply, std::mem::take(&mut self.news)))
    }

    /// Has the thread look at what there is to do.
    fn ring(&mut self) {
        if let Some(bell) = &mut self.bell {
            // One that is full has been rung.
            let _ = bell.write(&[0]);
        }
    }
}

/// Moves what has come from every connection to the application and what it
/// says to the connections, until there are none.
fn look_after(shared: &Shared, mut bell: &channel::Stream) {
    let mut lines: Vec<Line> = Vec::new();
    loop {
        let mut ended = Vec::new();
        let (orders, room) = {
            let mut state = shared.state();
            let mut at = 0;
            while at < lines.len() {
                if state.slot(lines[at].serial).is_some() {
                    at += 1;
                } else {
                    ended.push(lines.swap_remove(at));
                }
            }
            if lines.is_empty() && state.orders.is_empty() {
                // Taken away with the lock held, so that whoever comes next
                // starts another thread.
                state.bell = None;
                drop(state);
                ended.into_iter().for_each(Line::leave);
                return;
            }
            let room = ROOM.saturating_sub(state.news.len());
            (std::mem::take(&mut state.orders), room)
        };
        ended.into_iter().for_each(Line::leave);
        take_orders(&mut lines, orders);

        let mut left = room;
        let mut fresh = Vec::new();
        for line in &mut lines {
            line.work(&mut left);
            fresh.push((
                line.serial,
                std::mem::take(&mut line.heard),
                line.end.take(),
            ));
        }
        let (ready, has_room) = {
            let mut state = shared.state();
            for (serial, heard, end) in fresh {
                let Some(socket) = state.slot(serial).map(|slot| slot.socket) else {
                    continue;
                };
                for one in heard.iter().chain(&end) {
                    add_news(&mut state.news, socket, one);
                }
                if end.is_some() {
                    state.slots.retain(|slot| slot.serial != serial);
                }
            }
            let ready = state.ready();
            // Looked at with the same lock and in the same way as by whoever
            // makes room, so that one of the two always notices.
            (ready, state.news.len() < ROOM)
        };
        give(ready);
        if left == 0 && has_room {
            // What was left unread is not in the socket any more, so waiting
            // for that would not find it.
            continue;
        }
        lines.retain(|line| !line.is_over);
        if lines.is_empty() {
            // Which may be the end of this thread.
            continue;
        }
        wait(&lines, bell, has_room);
        let mut rings = [0; 64];
        while bell.read(&mut rings).is_ok_and(|read| read == rings.len()) {}
    }
}

fn take_orders(lines: &mut Vec<Line>, orders: Vec<Order>) {
    for order in orders {
        match order {
            Order::Keep(line) => lines.push(*line),
            Order::Say {
                serial,
                messages,
                reply,
            } => match lines.iter_mut().find(|line| line.serial == serial) {
                Some(line) => line.take(messages, reply),
                None => reply.give(Err(TaskError::NotFound)),
            },
        }
    }
}

/// Sleeps until there is something to do.
fn wait(lines: &[Line], bell: &channel::Stream, has_room: bool) {
    let mut watched = vec![PollFd::new(bell, PollFlags::IN)];
    let mut until: Option<Instant> = None;
    for line in lines {
        let mut wanted = PollFlags::empty();
        wanted.set(PollFlags::IN, has_room);
        wanted.set(PollFlags::OUT, line.held.connection.wants_write());
        // One of which nothing is wanted would still wake this when it breaks,
        // again and again.
        if !wanted.is_empty() {
            watched.push(PollFd::new(&line.held.socket, wanted));
        }
        until = until.into_iter().chain(line.deadline()).min();
    }
    // One millisecond more, because some systems round down.
    let limit = until.and_then(|until| {
        let left = until.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
        Timespec::try_from(left).ok()
    });
    if let Err(error) = poll(&mut watched, limit.as_ref()) {
        if error != rustix::io::Errno::INTR {
            // Nothing is known now. Better a slow look than a busy one.
            thread::sleep(super::IO_POLL);
        }
    }
}

/// One connection.
struct Line {
    serial: u64,
    held: Held,
    reader: Reader,
    random: SystemRandom,
    /// What is on its way out, and how much of it is encrypted already.
    out: Vec<u8>,
    sent: usize,
    /// Since when nothing of it has left.
    stuck: Option<Instant>,
    /// Told when all of it has.
    reply: Option<Reply>,
    /// Only the last question of the server needs an answer.
    pong: Option<Vec<u8>>,
    /// When this side said that it is done.
    parted: Option<Instant>,
    heard: Vec<News>,
    /// How it ended. Told once, and nothing after it.
    end: Option<News>,
    is_over: bool,
}

/// The connection cannot be used any more.
struct Broken;

impl Line {
    fn new(serial: u64, open: Open) -> io::Result<Self> {
        open.held.socket.set_nonblocking(true)?;
        Ok(Self {
            serial,
            held: open.held,
            reader: open.reader,
            random: SystemRandom::new(),
            out: Vec::new(),
            sent: 0,
            stuck: None,
            reply: None,
            pong: None,
            parted: None,
            heard: Vec::new(),
            end: None,
            is_over: false,
        })
    }

    fn deadline(&self) -> Option<Instant> {
        let farewell = self.parted.map(|parted| parted + FAREWELL);
        let stalled = self.stuck.map(|stuck| stuck + STALLED);
        farewell.into_iter().chain(stalled).min()
    }

    fn take(&mut self, messages: Vec<Said>, reply: Reply) {
        if self.is_over || self.reply.is_some() {
            return reply.give(Err(TaskError::Denied));
        }
        for message in messages {
            match message {
                Said::Text(text) => self.write(TEXT, text.as_bytes()),
                Said::Bytes(bytes) => self.write(BYTES, &bytes),
                Said::Close { code, reason } => {
                    let mut content = Vec::new();
                    if let Some(code) = code {
                        content.extend_from_slice(&code.to_be_bytes());
                        content.extend_from_slice(reason.as_bytes());
                    }
                    self.part(&content);
                }
            }
        }
        self.reply = Some(reply);
    }

    /// Says that this side is done, once.
    fn part(&mut self, content: &[u8]) {
        self.write(CLOSE, content);
        self.parted.get_or_insert_with(Instant::now);
    }

    fn write(&mut self, opcode: u8, content: &[u8]) {
        if self.parted.is_some() || self.is_over {
            return;
        }
        let mut mask = [0; 4];
        if self.random.fill(&mut mask).is_err() {
            return self.finish(lost());
        }
        write_frame(&mut self.out, opcode, content, mask);
    }

    fn finish(&mut self, end: News) {
        if !self.is_over {
            self.is_over = true;
            self.end = Some(end);
        }
    }

    /// Does all that can be done without waiting. `room` is how much more may
    /// be heard, and becomes smaller by what was.
    fn work(&mut self, room: &mut usize) {
        if self.is_over {
            return;
        }
        let worked = self
            .send()
            .and_then(|()| self.receive(room))
            .and_then(|()| {
                // What was heard may have to be answered.
                self.send()
            });
        let is_late = self
            .deadline()
            .is_some_and(|deadline| Instant::now() >= deadline);
        if worked.is_err() || is_late {
            self.finish(lost());
        }
        if self.is_over {
            self.hang_up();
        }
    }

    fn send(&mut self) -> Result<(), Broken> {
        loop {
            while self.sent < self.out.len() {
                // It takes a limited amount before that has to leave.
                let taken = self.held.connection.writer().write(&self.out[self.sent..]);
                match taken {
                    Ok(0) => break,
                    Ok(taken) => self.sent += taken,
                    Err(_) => return Err(Broken),
                }
            }
            if self.held.connection.wants_write() {
                match self.held.connection.write_tls(&mut self.held.socket) {
                    Ok(0) => return Err(Broken),
                    Ok(_) => self.stuck = None,
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) if is_a_pause(&error) => {
                        self.stuck.get_or_insert_with(Instant::now);
                        return Ok(());
                    }
                    Err(_) => return Err(Broken),
                }
            } else if self.sent == self.out.len() {
                self.out = Vec::new();
                self.sent = 0;
                if let Some(reply) = self.reply.take() {
                    reply.give(Ok(Vec::new()));
                }
                match self.pong.take() {
                    Some(question) => self.write(PONG, &question),
                    None => return Ok(()),
                }
                if self.out.is_empty() {
                    return Ok(());
                }
            }
        }
    }

    fn receive(&mut self, room: &mut usize) -> Result<(), Broken> {
        let mut piece = [0; 8 * 1024];
        let mut turns = 0;
        loop {
            while *room > 0 && !self.is_over {
                match self.reader.next() {
                    Ok(Some(part)) => self.hear(part, room),
                    Ok(None) => break,
                    Err(code) => {
                        self.part(&code.to_be_bytes());
                        self.finish(lost());
                    }
                }
            }
            if *room == 0 || self.is_over {
                return Ok(());
            }
            match self.held.connection.reader().read(&mut piece) {
                // Hanging up is not the same as saying goodbye.
                Ok(0) => return Err(Broken),
                Ok(read) => {
                    self.reader.feed(&piece[..read]);
                    continue;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return Err(Broken),
            }
            // Everything that was read has been looked at here, so whatever is
            // left is in the socket, where waiting for it finds it.
            if turns == TURNS {
                return Ok(());
            }
            turns += 1;
            match self.held.connection.read_tls(&mut self.held.socket) {
                // What the server says at the end is still in there.
                Ok(0) if self.held.connection.process_new_packets().is_err() => return Err(Broken),
                Ok(_) => {
                    if self.held.connection.process_new_packets().is_err() {
                        return Err(Broken);
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if is_a_pause(&error) => return Ok(()),
                Err(_) => return Err(Broken),
            }
        }
    }

    fn hear(&mut self, part: Part, room: &mut usize) {
        let news = match part {
            Part::Text(text) => News::Text(text),
            Part::Bytes(bytes) => News::Bytes(bytes),
            Part::Ping(question) => {
                self.pong = Some(question);
                return;
            }
            Part::Pong => return,
            Part::Close { code, reason } => {
                // Said back, which is what makes it an end for both.
                let same = code.map(u16::to_be_bytes);
                self.part(same.as_ref().map_or(&[], |code| &code[..]));
                return self.finish(News::Closed {
                    clean: true,
                    code: code.unwrap_or(NO_CODE),
                    reason,
                });
            }
        };
        // Whoever has said that it is done does not listen any more.
        if self.parted.is_some() {
            return;
        }
        let length = match &news {
            News::Text(text) => text.len(),
            News::Bytes(bytes) => bytes.len(),
            News::Closed { .. } => 0,
        };
        *room = room.saturating_sub(length + 9);
        self.heard.push(news);
    }

    /// Sends what fits of what is left to say, and closes.
    fn hang_up(&mut self) {
        let _ = self.send();
        self.held.connection.send_close_notify();
        let _ = self.held.connection.write_tls(&mut self.held.socket);
        self.reply = None;
    }

    /// Ends a connection that the application has been told is gone.
    fn leave(mut self) {
        if !self.is_over {
            self.part(&LEAVING.to_be_bytes());
            self.is_over = true;
            self.hang_up();
        }
    }
}
