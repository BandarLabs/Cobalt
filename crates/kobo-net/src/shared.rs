//! One connection to a host that all requests to it share.
//!
//! A page asks one host for thirty files, and over HTTP/1.1 a connection
//! carries one of them at a time. So six were opened, each with its own way to
//! the server and back three times and its own handshake, on a processor for
//! which the arithmetic of a handshake is work. HTTP/2 carries any number of
//! requests over one connection, sends headers that repeat only once, and is
//! what most large hosts speak.
//!
//! # Who does the work
//!
//! The protocol is the `h2` crate's. It is written for programs built around
//! an event loop, and this one is built of threads that each wait for one
//! answer. It does not need the loop, though: it reads and writes through a
//! trait, and only ever works when it is polled. So here it is given a
//! [`Pipe`] that never waits, everything that touches it happens under one
//! lock, and there is no runtime and no thread of its own.
//!
//! Somebody has to read from the socket. That is whichever request is waiting
//! and finds nobody at it. It reads outside the lock, hands what arrived to
//! the protocol, and thereby wakes the requests whose answers were in it. When
//! its own answer is complete it passes the place on. A connection that nobody
//! is waiting on costs nothing, just like an idle HTTP/1.1 one.
//!
//! # What stays as it was
//!
//! An answer is handed on in the form an HTTP/1.1 answer has, so everything
//! that is decided from one is decided in the same place for both: statuses,
//! redirects, limits, codings, what an application gets to see. The address of
//! a host is checked where it always was, before the socket is opened, and a
//! connection is only shared by requests that ask for no stricter check. A
//! connection belongs to one host and port. Another name that its certificate
//! would cover opens its own, so nothing meant for one host can reach another.
//!
//! Whenever this goes wrong before an answer has begun, the request goes out
//! over HTTP/1.1 as if this did not exist, unless it is one that must not be
//! sent twice and may have been read.

use super::{
    connect_ready, is_a_pause, Address, Held, Method, Reach, IDLE_CONNECTIONS, IDLE_LIMIT, IO_POLL,
    JUST_USED, MAX_HEADER_BYTES, RESPONSE_TIMEOUT,
};
use crate::exchanged::Verb;
use crate::moment::Moment;
use crate::way::Connected;
use bytes::Bytes;
use h2::client::{self, SendRequest};
use h2::{Ping, PingPong, Reason, RecvStream, SendStream};
use kobo_protocol::TaskError;
use std::future::Future;
use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// What is offered when a connection is opened, best first.
const OFFERED: [&[u8]; 2] = [b"h2", b"http/1.1"];

/// How much of one answer a server may send before it hears that it was read.
///
/// The protocol starts with 64 KB, which over a radio that takes a fifth of a
/// second there and back is 320 KB in a second, however fast it is. This is
/// what a good connection carries in that time. It is no memory set aside:
/// every byte of an answer is kept anyway, as part of the answer.
const STREAM_WINDOW: u32 = 1024 * 1024;

/// The same for all answers on a connection together, which bounds what may
/// be on its way for requests that have been cancelled.
const CONNECTION_WINDOW: u32 = 2 * 1024 * 1024;

/// How long what still arrives for a cancelled request is passed over in
/// silence. Everything that was on its way has come by then.
const RESETS_REMEMBERED: Duration = Duration::from_secs(30);

/// How long a server has to show that it is there, before it is sent a request
/// that cannot be sent again.
const SIGN_OF_LIFE: Duration = Duration::from_secs(4);

/// How many milliseconds a shared connection may be silent before the server is
/// asked whether it is there, and how many more it has to answer that.
static PATIENCE: AtomicU64 = AtomicU64::new(10_000);

/// Sets how soon a silent connection is asked for a sign of life, and given up
/// without one. Ten seconds each unless a program says otherwise.
///
/// That is right for a reader, whose radio sleeps between packets. On a computer
/// it only means that one connection that was lost without a word leaves a page
/// blank for twenty seconds before anything is asked for again.
pub fn be_patient_for(time: Duration) {
    let time = u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    PATIENCE.store(time, Ordering::Relaxed);
}

fn patience() -> Duration {
    Duration::from_millis(PATIENCE.load(Ordering::Relaxed))
}

/// The longest body that is sent this way. A longer one has a connection of its
/// own: while it leaves over a slow radio nothing else does, not even the
/// question whether the server is still there.
const LONGEST_BODY: usize = 64 * 1024;

/// What is read from the socket at a time: as much as one piece of a TLS
/// stream can hold.
const READ_BYTES: usize = 16 * 1024;

/// How much may have arrived and not been looked at. More only waits when
/// something that has to be sent first cannot be.
const INBOX_LIMIT: usize = 128 * 1024;

/// How long a host that speaks only HTTP/1.1, or with which this did not work,
/// is not asked again.
const OLD_LIMIT: Duration = Duration::from_secs(10 * 60);

/// How many such hosts are remembered.
const OLD_KEPT: usize = 64;

/// Why a request that was given to a shared connection has no answer.
pub(crate) enum Lost {
    /// It may be given to another. Either the server never looked at it, or
    /// nobody knows and asking twice is the same as asking once.
    Again,
    /// The same, for HTTP/1.1. With this protocol it would end like this again.
    Elsewhere,
    /// It would have ended like this over any connection, or it may have been
    /// acted on and must not be sent again.
    Real(TaskError),
}

/// How to reach a host.
pub(crate) enum Way {
    /// With how it was opened, for the one request that this was done for.
    Shared(Arc<Line>, Option<Connected>),
    /// Over HTTP/1.1, and on this connection if finding that out opened one.
    Alone(Option<Box<Held>>),
}

/// The connections that can be shared, and what is known of other hosts.
struct Hosts {
    lines: Vec<Known>,
    old: Vec<(String, u16, Moment)>,
}

struct Known {
    host: String,
    port: u16,
    reach: Reach,
    link: Link,
}

enum Link {
    /// Somebody is opening it. If that fails, whoever has waited for it hears
    /// why instead of trying the same again one after another.
    Opening(Arc<OnceLock<TaskError>>),
    Open(Arc<Line>),
}

static HOSTS: Mutex<Hosts> = Mutex::new(Hosts {
    lines: Vec::new(),
    old: Vec::new(),
});

/// Told whenever a connection has been opened, or has not.
static OPENED: Condvar = Condvar::new();

fn hosts() -> MutexGuard<'static, Hosts> {
    HOSTS.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hosts {
    fn is_old(&mut self, address: &Address) -> bool {
        self.old.retain(|(_, _, since)| since.age() < OLD_LIMIT);
        self.old
            .iter()
            .any(|(host, port, _)| address.host.eq_ignore_ascii_case(host) && *port == address.port)
    }

    fn set_old(&mut self, address: &Address) {
        if !self.is_old(address) {
            if self.old.len() >= OLD_KEPT {
                self.old.remove(0);
            }
            self.old
                .push((address.host.clone(), address.port, Moment::now()));
        }
    }

    fn find(&mut self, address: &Address, reach: Reach) -> Option<&Link> {
        self.lines.retain(|known| match &known.link {
            Link::Opening(_) => true,
            Link::Open(line) => line.takes_more(),
        });
        // The newest, where one that may go further was opened beside another.
        self.lines
            .iter()
            .rfind(|known| {
                known.host.eq_ignore_ascii_case(&address.host)
                    && known.port == address.port
                    && known.reach.covers(reach)
            })
            .map(|known| &known.link)
    }

    /// Puts what came of opening a connection in the place that was held for
    /// it, and lets the longest idle one go when there are too many.
    fn settle(&mut self, opening: &Arc<OnceLock<TaskError>>, line: Option<&Arc<Line>>) {
        let ours = |known: &Known| matches!(&known.link, Link::Opening(other) if Arc::ptr_eq(opening, other));
        let Some(at) = self.lines.iter().position(ours) else {
            return;
        };
        let mut known = self.lines.remove(at);
        let Some(line) = line else {
            return;
        };
        let idle = |known: &Known| matches!(&known.link, Link::Open(line) if line.is_idle());
        if self.lines.iter().filter(|known| idle(known)).count() >= IDLE_CONNECTIONS {
            if let Some(oldest) = self.lines.iter().position(idle) {
                self.lines.remove(oldest);
            }
        }
        known.link = Link::Open(Arc::clone(line));
        self.lines.push(known);
    }
}

/// Whether a host has a connection open that any number of requests can share.
///
/// Whoever decides how many requests go to one host at once asks this: more
/// than six connections would be rude, and more than six requests on one are
/// what it is for.
#[must_use]
pub fn is_shared(host: &str, port: u16) -> bool {
    hosts().lines.iter().any(|known| {
        known.port == port
            && known.host.eq_ignore_ascii_case(host)
            && matches!(&known.link, Link::Open(line) if line.takes_more())
    })
}

#[cfg(debug_assertions)]
pub(crate) fn forget() {
    let mut hosts = hosts();
    hosts.lines.clear();
    hosts.old.clear();
}

/// Holds the place of a connection that is being opened, and gives it up
/// however that ends.
struct Place(Arc<OnceLock<TaskError>>);

impl Drop for Place {
    fn drop(&mut self) {
        hosts().settle(&self.0, None);
        OPENED.notify_all();
    }
}

/// Finds the way to a host, and opens it when there is none.
///
/// The files of a page are asked for in one moment. Only the first request
/// opens a connection, and the others wait for what it turns out to be.
pub(crate) fn way(
    address: &Address,
    reach: Reach,
    cancelled: &dyn Fn() -> bool,
) -> Result<Way, TaskError> {
    let place = {
        let mut hosts = hosts();
        loop {
            if cancelled() {
                return Err(TaskError::TimedOut);
            }
            if hosts.is_old(address) {
                return Ok(Way::Alone(None));
            }
            let opening = match hosts.find(address, reach) {
                Some(Link::Open(line)) => return Ok(Way::Shared(Arc::clone(line), None)),
                Some(Link::Opening(opening)) => Arc::clone(opening),
                None => {
                    let opening = Arc::new(OnceLock::new());
                    hosts.lines.push(Known {
                        host: address.host.clone(),
                        port: address.port,
                        reach,
                        link: Link::Opening(Arc::clone(&opening)),
                    });
                    break Place(opening);
                }
            };
            hosts = OPENED
                .wait_timeout(hosts, IO_POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            if let Some(error) = opening.get() {
                return Err(*error);
            }
        }
    };
    match open(address, reach, cancelled) {
        Ok(Opened::Shared(line, opened)) => {
            hosts().settle(&place.0, Some(&line));
            Ok(Way::Shared(line, Some(opened)))
        }
        Ok(Opened::Alone(held)) => {
            hosts().set_old(address);
            Ok(Way::Alone(held))
        }
        Err(error) => {
            // One that was cancelled says nothing about the host, and where a
            // request may not go says nothing about the others.
            if !cancelled() && error != TaskError::Denied {
                let _ = place.0.set(error);
            }
            Err(error)
        }
    }
}

/// Leaves a host to HTTP/1.1 for a while, because sharing did not work.
fn give_up_on(address: &Address) {
    hosts().set_old(address);
}

enum Opened {
    Shared(Arc<Line>, Connected),
    Alone(Option<Box<Held>>),
}

/// The configuration that every connection has, with the offer of HTTP/2. The
/// tickets that shorten a handshake are shared with it.
fn config() -> Result<Arc<rustls::ClientConfig>, TaskError> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(Arc::clone(config));
    }
    let mut config = rustls::ClientConfig::clone(&*super::tls_config()?);
    config.alpn_protocols = OFFERED.map(<[u8]>::to_vec).to_vec();
    Ok(Arc::clone(CONFIG.get_or_init(|| Arc::new(config))))
}

fn open(
    address: &Address,
    reach: Reach,
    cancelled: &dyn Fn() -> bool,
) -> Result<Opened, TaskError> {
    let Some(held) = connect_ready(&config()?, address, reach, cancelled)? else {
        return Ok(Opened::Alone(None));
    };
    if held.connection.alpn_protocol() != Some(OFFERED[0]) {
        return Ok(Opened::Alone(Some(Box::new(held))));
    }
    let opened = held.opened;
    Ok(Line::start(held).map_or(Opened::Alone(None), |line| {
        Opened::Shared(Arc::new(line), opened)
    }))
}

/// The encrypted side of a connection.
struct Wire {
    tls: rustls::ClientConnection,
    socket: Arc<TcpStream>,
    /// What has arrived and not been decrypted. It is, as soon as the protocol
    /// asks for it, so that no more than one piece is ever held in the clear.
    inbox: Vec<u8>,
    /// The server has closed its side.
    ended: bool,
}

impl Wire {
    /// Sends what is encrypted. `false` when the socket takes no more now.
    fn flush(&mut self) -> io::Result<bool> {
        while self.tls.wants_write() {
            match self.tls.write_tls(&mut &*self.socket) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if is_a_pause(&error) => return Ok(false),
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }

    /// Decrypts more of what has arrived. `false` when there is nothing.
    fn open_more(&mut self) -> io::Result<bool> {
        if self.inbox.is_empty() {
            return Ok(false);
        }
        let taken = self.tls.read_tls(&mut self.inbox.as_slice())?;
        self.inbox.drain(..taken);
        self.tls
            .process_new_packets()
            .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
        Ok(taken > 0)
    }

    fn read(&mut self, out: &mut ReadBuf<'_>) -> io::Result<bool> {
        loop {
            match self.tls.reader().read(out.initialize_unfilled()) {
                Ok(read) => {
                    // None is the end that the server announced.
                    out.advance(read);
                    return Ok(true);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
            if !self.open_more()? {
                // Whether an answer is whole is said in the protocol, so an
                // end that was not announced is no worse than one that was.
                return Ok(self.ended);
            }
        }
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<Option<usize>> {
        loop {
            // It takes a limited amount before that has to be sent.
            let taken = self.tls.writer().write(bytes)?;
            if taken > 0 || bytes.is_empty() {
                return Ok(Some(taken));
            }
            if !self.flush()? {
                return Ok(None);
            }
        }
    }
}

/// What the protocol reads from and writes to. It never waits.
struct Pipe(Arc<Mutex<Wire>>);

impl Pipe {
    fn wire(&self) -> MutexGuard<'_, Wire> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whoever polls does it again after everything that could change the answer,
/// so nothing is kept to wake it with.
fn ready_or_not<T>(answer: Option<T>) -> Poll<io::Result<T>> {
    answer.map_or(Poll::Pending, |answer| Poll::Ready(Ok(answer)))
}

impl AsyncRead for Pipe {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let is_ready = self.wire().read(out)?;
        ready_or_not(is_ready.then_some(()))
    }
}

impl AsyncWrite for Pipe {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let taken = self.wire().write(bytes)?;
        ready_or_not(taken)
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let is_sent = self.wire().flush()?;
        ready_or_not(is_sent.then_some(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut wire = self.wire();
        wire.tls.send_close_notify();
        // Said once, and not waited for: the socket is closed right after.
        let _ = wire.flush();
        Poll::Ready(Ok(()))
    }
}

/// Says that the protocol has more to do.
#[derive(Default)]
struct Bell(AtomicBool);

impl Wake for Bell {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Wakes the thread of a request.
struct Sleeper(Thread);

impl Wake for Sleeper {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// One connection, for as many requests at once as the server allows.
pub(crate) struct Line {
    inner: Mutex<Inner>,
    socket: Arc<TcpStream>,
    /// How many requests it carries.
    carried: AtomicUsize,
    /// It takes no further requests. Those it carries may still be answered.
    is_closed: AtomicBool,
    used: Mutex<Moment>,
}

struct Inner {
    /// `None` once it has ended.
    connection: Option<client::Connection<Pipe, Bytes>>,
    sender: SendRequest<Bytes>,
    pings: Option<PingPong>,
    wire: Arc<Mutex<Wire>>,
    bell: Arc<Bell>,
    /// Somebody is at the socket.
    is_read: bool,
    waiting: Vec<Thread>,
    /// When the server last sent anything at all.
    heard: Instant,
    /// When it was asked whether it is there, if it has yet to answer.
    pinged: Option<Instant>,
    /// It has answered a request, so it can.
    has_answered: bool,
}

impl Line {
    fn start(held: Held) -> Option<Self> {
        let socket = Arc::new(held.socket);
        let wire = Arc::new(Mutex::new(Wire {
            tls: held.connection,
            socket: Arc::clone(&socket),
            inbox: Vec::new(),
            ended: false,
        }));
        let mut greeting = Box::pin(
            client::Builder::new()
                .enable_push(false)
                .initial_window_size(STREAM_WINDOW)
                .initial_connection_window_size(CONNECTION_WINDOW)
                .max_header_list_size(u32::try_from(MAX_HEADER_BYTES).unwrap_or(u32::MAX))
                .reset_stream_duration(RESETS_REMEMBERED)
                .handshake::<_, Bytes>(Pipe(Arc::clone(&wire))),
        );
        // It waits for nothing but room for its own few bytes, and there is
        // room, so the first request leaves together with it.
        let greeted = greeting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        let Poll::Ready(Ok((sender, mut connection))) = greeted else {
            return None;
        };
        let pings = connection.ping_pong();
        Some(Self {
            inner: Mutex::new(Inner {
                connection: Some(connection),
                sender,
                pings,
                wire,
                bell: Arc::default(),
                is_read: false,
                waiting: Vec::new(),
                heard: Instant::now(),
                pinged: None,
                has_answered: false,
            }),
            socket,
            carried: AtomicUsize::new(0),
            is_closed: AtomicBool::new(false),
            used: Mutex::new(Moment::now()),
        })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_idle(&self) -> bool {
        self.carried.load(Ordering::SeqCst) == 0
    }

    fn close(&self) {
        self.is_closed.store(true, Ordering::SeqCst);
    }

    /// Whether another request may be given to it. Not once nobody has used it
    /// for a while, by either clock.
    fn takes_more(&self) -> bool {
        let used = *self.used.lock().unwrap_or_else(PoisonError::into_inner);
        !self.is_closed.load(Ordering::SeqCst) && (!self.is_idle() || used.age() <= IDLE_LIMIT)
    }

    /// Sends one request and waits for its answer, which comes back as the
    /// bytes that HTTP/1.1 would have sent.
    pub(crate) fn ask(
        &self,
        address: &Address,
        method: &Method<'_>,
        max_bytes: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, Lost> {
        // An upload would hold up what others are waiting for.
        if method.body().is_some_and(|body| body.len() > LONGEST_BODY) {
            return Err(Lost::Elsewhere);
        }
        let request = written(address, method, max_bytes).ok_or(Lost::Elsewhere)?;
        // Given back, with the place at the socket, however this ends.
        let _seat = Seat::take(self);
        let mut errand = Errand {
            line: self,
            address,
            waker: Waker::from(Arc::new(Sleeper(thread::current()))),
            cancelled,
            began: Instant::now(),
            progress: Instant::now(),
        };
        let repeats = method.repeats();
        let answered = errand.send(request, method, repeats)?;
        let first = errand.progress;
        let limit = (max_bytes as usize).saturating_add(MAX_HEADER_BYTES);
        let answer = errand.receive(answered, method, limit)?;
        method.note(|steps| {
            (steps.first, steps.last) = (Some(first), Some(errand.progress));
            steps.speaks = Some("h2");
        });
        Ok(answer)
    }
}

/// A request's place on a connection.
struct Seat<'a>(&'a Line);

impl<'a> Seat<'a> {
    fn take(line: &'a Line) -> Self {
        line.carried.fetch_add(1, Ordering::SeqCst);
        Self(line)
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        let mut inner = self.0.inner();
        // An answer that was given up is only called off when this has run.
        inner.drive();
        if inner.connection.is_none() {
            self.0.close();
        }
        // Somebody else has to be at the socket now.
        if !inner.is_read {
            if let Some(next) = inner.waiting.first() {
                next.unpark();
            }
        }
        drop(inner);
        *self.0.used.lock().unwrap_or_else(PoisonError::into_inner) = Moment::now();
        self.0.carried.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Inner {
    /// Lets the protocol do everything it can do without waiting.
    fn drive(&mut self) {
        let waker = Waker::from(Arc::clone(&self.bell));
        while let Some(connection) = &mut self.connection {
            self.bell.0.store(false, Ordering::SeqCst);
            let mut context = Context::from_waker(&waker);
            if Pin::new(connection).poll(&mut context).is_ready() {
                self.connection = None;
            } else if !self.bell.0.load(Ordering::SeqCst) {
                break;
            }
        }
        let answered = self
            .pings
            .as_mut()
            .map(|pings| pings.poll_pong(&mut Context::from_waker(Waker::noop())));
        if matches!(answered, Some(Poll::Ready(_))) {
            self.pinged = None;
        }
        // An answer to the other side's TLS is not the protocol's to send.
        let _ = self.wire().flush();
    }

    fn wire(&self) -> MutexGuard<'_, Wire> {
        self.wire.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes what came from the socket. `false` when nothing more will.
    fn arrived(&mut self, read: &io::Result<usize>, piece: &[u8]) -> bool {
        let goes_on = match read {
            Ok(0) => false,
            Ok(read) => {
                self.wire().inbox.extend_from_slice(&piece[..*read]);
                self.heard = Instant::now();
                true
            }
            Err(error) => is_a_pause(error),
        };
        if !goes_on {
            self.wire().ended = true;
        }
        goes_on
    }

    /// Takes what arrived while nobody was waiting, which is where a server
    /// says that it has closed the connection.
    fn catch_up(&mut self, mut socket: &TcpStream) {
        if self.is_read || socket.set_nonblocking(true).is_err() {
            return;
        }
        let mut piece = [0; READ_BYTES];
        loop {
            let read = socket.read(&mut piece);
            if !self.arrived(&read, &piece) || read.is_err() {
                break;
            }
            self.drive();
        }
        if socket.set_nonblocking(false).is_err() {
            self.wire().ended = true;
        }
        self.drive();
    }

    /// Asks the server whether it is there, unless that is being asked.
    fn ping(&mut self) {
        if self.pinged.is_none() {
            let sent = self
                .pings
                .as_mut()
                .is_some_and(|pings| pings.send_ping(Ping::opaque()).is_ok());
            if sent {
                self.pinged = Some(Instant::now());
            }
        }
    }

    /// Gives a connection up that has been silent for too long, also when it
    /// was asked. A server that only takes its time over an answer still says
    /// that it is there. Wi-Fi that went away and came back leaves connections
    /// on which nobody does.
    fn check_for_life(&mut self, began: Instant) {
        match self.pinged {
            Some(asked) if self.heard.max(asked).elapsed() >= patience() => {
                self.connection = None;
            }
            None if self.heard.max(began).elapsed() >= patience() => {
                self.ping();
                self.drive();
            }
            Some(_) | None => {}
        }
    }
}

/// One request on its way.
struct Errand<'a> {
    line: &'a Line,
    address: &'a Address,
    waker: Waker,
    cancelled: &'a dyn Fn() -> bool,
    began: Instant,
    /// When anything last came of it.
    progress: Instant,
}

impl<'a> Errand<'a> {
    fn send(
        &mut self,
        request: http::Request<()>,
        method: &Method<'_>,
        repeats: bool,
    ) -> Result<(http::Response<RecvStream>, Option<SendStream<Bytes>>), Lost> {
        let body = method.body();
        let mut inner = self.line.inner();
        inner.catch_up(&self.line.socket);
        if inner.heard.elapsed() >= JUST_USED {
            inner.ping();
            inner.drive();
        }
        // One that goes out once is not trusted to a connection that may have
        // been lost without a word. Asking is one way there and back, and
        // opening another would be three.
        while !repeats && inner.pinged.is_some_and(|asked| inner.heard < asked) {
            if self.began.elapsed() >= SIGN_OF_LIFE {
                inner.connection = None;
            }
            inner = self.wait(inner)?;
            if inner.connection.is_none() {
                break;
            }
        }
        let mut sender = inner.sender.clone();
        let mut context = Context::from_waker(&self.waker);
        if inner.connection.is_none()
            || !matches!(sender.poll_ready(&mut context), Poll::Ready(Ok(())))
        {
            self.line.close();
            return Err(Lost::Again);
        }
        // It may have waited for a sign that the server is still there.
        method.note(|steps| steps.asked = Some(Instant::now()));
        // What the crate itself refuses never left. The connection was good a
        // moment ago, so it is the request that is not.
        let Ok((mut coming, mut sending)) = sender.send_request(request, body.is_none()) else {
            return Err(Lost::Elsewhere);
        };
        if let Some(body) = body {
            // Held back by the protocol until the server has room for it.
            if sending
                .send_data(Bytes::copy_from_slice(body), true)
                .is_err()
            {
                return Err(self.failed(&mut inner, None, repeats));
            }
        }
        inner.drive();
        loop {
            match Pin::new(&mut coming).poll(&mut context) {
                Poll::Ready(Ok(response)) => {
                    inner.has_answered = true;
                    self.progress = Instant::now();
                    return Ok((response, body.map(|_| sending)));
                }
                Poll::Ready(Err(error)) => {
                    return Err(self.failed(&mut inner, Some(&error), repeats));
                }
                Poll::Pending => {}
            }
            if inner.connection.is_none() {
                return Err(self.failed(&mut inner, None, repeats));
            }
            inner = self.wait(inner)?;
        }
    }

    /// What it means that there is no answer.
    fn failed(&self, inner: &mut Inner, error: Option<&h2::Error>, repeats: bool) -> Lost {
        if let Some(error) = error.filter(|error| error.is_reset()) {
            // The one thing a server says that means it has not looked at it.
            if error.is_remote() && error.reason() == Some(Reason::REFUSED_STREAM) {
                return Lost::Again;
            }
            if error.is_library() || error.reason() == Some(Reason::HTTP_1_1_REQUIRED) {
                give_up_on(self.address);
            }
            return if repeats {
                Lost::Elsewhere
            } else {
                Lost::Real(TaskError::Unreachable)
            };
        }
        // The connection itself. One that has never brought an answer is not
        // likely to on the next try either.
        self.line.close();
        if !inner.has_answered || error.is_some_and(h2::Error::is_library) {
            give_up_on(self.address);
        }
        inner.drive();
        if repeats {
            Lost::Again
        } else {
            Lost::Real(TaskError::Unreachable)
        }
    }

    fn receive(
        &mut self,
        (response, _sending): (http::Response<RecvStream>, Option<SendStream<Bytes>>),
        method: &Method<'_>,
        limit: usize,
    ) -> Result<Vec<u8>, Lost> {
        let (head, mut body) = response.into_parts();
        let mut answer = front(&head).map_err(Lost::Real)?;
        let is_bodyless = method.framed() == Some(Verb::Head);
        if !body.is_end_stream() && !method.wants(&answer) {
            return Err(Lost::Real(TaskError::TooLarge));
        }
        let length = head
            .headers
            .get(http::header::CONTENT_LENGTH)
            .and_then(|length| length.to_str().ok()?.parse::<usize>().ok())
            .filter(|_| !is_bodyless && !body.is_end_stream());
        if let Some(length) = length {
            // Known before it is sent, so nobody waits for what is refused.
            if length > limit.saturating_sub(answer.len()) {
                return Err(Lost::Real(TaskError::TooLarge));
            }
            answer.reserve_exact(length);
        }
        let mut inner = self.line.inner();
        let mut context = Context::from_waker(&self.waker);
        let mut told = 0;
        loop {
            match body.poll_data(&mut context) {
                Poll::Ready(Some(Ok(piece))) => {
                    self.progress = Instant::now();
                    if piece.len() > limit.saturating_sub(answer.len()) {
                        return Err(Lost::Real(TaskError::TooLarge));
                    }
                    answer.extend_from_slice(&piece);
                    let _ = body.flow_control().release_capacity(piece.len());
                    continue;
                }
                Poll::Ready(None) => return Ok(answer),
                Poll::Ready(Some(Err(error))) => {
                    // Part of an answer has come, so it is not asked for again
                    // here. The next time it goes another way.
                    if error.is_library() {
                        give_up_on(self.address);
                    }
                    return Err(Lost::Real(TaskError::Unreachable));
                }
                Poll::Pending => {}
            }
            if answer.len() > told && method.is_heard() {
                told = answer.len();
                // Nobody else has to wait while that is made use of.
                drop(inner);
                method.hears(&answer).map_err(Lost::Real)?;
                inner = self.line.inner();
                continue;
            }
            // Room for more is only announced when this has run, and running
            // it may bring more, which must not be waited for at the socket.
            if inner.connection.is_some() && inner.bell.0.load(Ordering::SeqCst) {
                inner.drive();
            } else {
                inner = self.wait(inner)?;
            }
        }
    }

    /// Waits until something may have changed: at the socket if nobody is
    /// there, and otherwise until whoever is has something for this request.
    fn wait(&self, mut inner: MutexGuard<'a, Inner>) -> Result<MutexGuard<'a, Inner>, Lost> {
        if (self.cancelled)() || self.progress.elapsed() >= RESPONSE_TIMEOUT {
            return Err(Lost::Real(TaskError::TimedOut));
        }
        if inner.connection.is_none() {
            return Ok(inner);
        }
        let is_full = inner.wire().inbox.len() >= INBOX_LIMIT;
        if inner.is_read || is_full {
            inner.waiting.push(thread::current());
            drop(inner);
            thread::park_timeout(IO_POLL);
            inner = self.line.inner();
            let me = thread::current().id();
            inner.waiting.retain(|waiting| waiting.id() != me);
            if is_full {
                inner.drive();
            }
        } else {
            inner.is_read = true;
            drop(inner);
            let mut piece = [0; READ_BYTES];
            let read = (&*self.line.socket).read(&mut piece);
            inner = self.line.inner();
            inner.is_read = false;
            inner.arrived(&read, &piece);
            inner.drive();
        }
        inner.check_for_life(self.began);
        if inner.connection.is_none() {
            self.line.close();
        }
        Ok(inner)
    }
}

/// The request as this protocol has it, made from the very bytes that would
/// have been sent otherwise, so that both ways ask for the same thing.
fn written(address: &Address, method: &Method<'_>, max_bytes: u32) -> Option<http::Request<()>> {
    let head = super::head(address, method, max_bytes);
    let mut headers = [httparse::EMPTY_HEADER; crate::exchanged::MAX_REQUEST_HEADERS + 16];
    let mut parsed = httparse::Request::new(&mut headers);
    parsed.parse(head.as_bytes()).ok()?;
    let mut request = http::Request::builder()
        .version(http::Version::HTTP_2)
        .method(method.verb())
        .uri(format!("https://{}{}", address.authority, address.path));
    let secret = match method {
        Method::Get { credential, .. } | Method::Body { credential, .. } => *credential,
        Method::Framed(exchange) => exchange
            .sign_in
            .map(|sign_in| ("authorization", sign_in.value)),
    };
    let mut accepted: &[u8] = &[];
    let mut has_priority = false;
    for header in parsed.headers {
        let name = header.name.parse::<http::HeaderName>().ok()?;
        // The first is part of the address here, and the second of nothing.
        if name == http::header::HOST || name == http::header::CONNECTION {
            continue;
        }
        let mut value = http::HeaderValue::from_bytes(header.value).ok()?;
        // Not to be kept in the table that shortens headers which repeat.
        value.set_sensitive(
            secret.is_some_and(|(secret, _)| secret.eq_ignore_ascii_case(name.as_str())),
        );
        if name == http::header::ACCEPT {
            accepted = header.value;
        }
        has_priority |= name == "priority";
        request = request.header(name, value);
    }
    if let Some(priority) = priority(accepted).filter(|_| !has_priority) {
        request = request.header("priority", priority);
    }
    request.body(()).ok()
}

/// How soon an answer is needed, of those on one connection.
///
/// HTTP/1.1 had no way to say it, and needed none: whatever was asked for
/// first came first. Here the server decides what to send next, and unless it
/// is told, pictures take the radio from the text they belong to. What a
/// request accepts says what it is for. Everything else is in the middle.
fn priority(accepted: &[u8]) -> Option<&'static str> {
    if accepted.starts_with(b"text/html") {
        Some("u=0, i")
    } else if accepted.starts_with(b"text/css") {
        Some("u=0")
    } else if accepted.starts_with(b"image/") {
        Some("u=5, i")
    } else {
        None
    }
}

/// The head of an answer as HTTP/1.1 writes it.
///
/// The protocol has made sure that no value holds a line break, that no body is
/// said to come in chunks, and that a length which is given is the true one.
fn front(head: &http::response::Parts) -> Result<Vec<u8>, TaskError> {
    let mut front = format!("HTTP/1.1 {} \r\n", head.status.as_str()).into_bytes();
    for (name, value) in &head.headers {
        front.extend_from_slice(name.as_str().as_bytes());
        front.extend_from_slice(b": ");
        front.extend_from_slice(value.as_bytes());
        front.extend_from_slice(b"\r\n");
    }
    front.extend_from_slice(b"\r\n");
    if front.len() > MAX_HEADER_BYTES {
        return Err(TaskError::Unreachable);
    }
    Ok(front)
}

#[cfg(test)]
mod tests {
    use super::{front, priority, MAX_HEADER_BYTES};
    use kobo_protocol::TaskError;

    #[test]
    fn pages_and_styles_come_before_pictures_and_the_rest_is_in_between() {
        assert_eq!(priority(b"text/html,*/*;q=0.8"), Some("u=0, i"));
        assert_eq!(priority(b"text/css,*/*;q=0.1"), Some("u=0"));
        assert_eq!(priority(b"image/png"), Some("u=5, i"));
        for middle in [&b"*/*"[..], b"application/json", b"font/woff2", b""] {
            assert_eq!(priority(middle), None);
        }
    }

    fn head(headers: &[(&str, &str)]) -> http::response::Parts {
        let head = http::Response::builder().status(404);
        let head = headers
            .iter()
            .fold(head, |h, (name, value)| h.header(*name, *value));
        head.body(()).expect("an answer").into_parts().0
    }

    #[test]
    fn the_head_of_an_answer_reads_like_an_older_one_and_keeps_its_limit() {
        let given = head(&[("set-cookie", "a=1"), ("x-b", ""), ("set-cookie", "c=2")]);
        let text = front(&given).expect("a head");
        let told = "HTTP/1.1 404 \r\nset-cookie: a=1\r\nset-cookie: c=2\r\nx-b: \r\n\r\n";
        assert_eq!(String::from_utf8_lossy(&text), told);
        let long = "v".repeat(MAX_HEADER_BYTES);
        assert_eq!(
            front(&head(&[("x-long", &long)])),
            Err(TaskError::Unreachable)
        );
    }
}
