#![cfg(debug_assertions)]
//! Requests that share one connection to a server that speaks HTTP/2, and what
//! becomes of them when it does not, or stops.

use bytes::Bytes;
use h2::server::{self, SendResponse};
use h2::{Reason, RecvStream, SendStream};
use http::{Request, Response};
use kobo_net::exchanged::REQUEST_TYPE;
use kobo_net::{Asking, Exchanged, Piece, RequestOptions, Verb, WriteMethod};
use kobo_protocol::TaskError;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::future::Future;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// How long the server thinks about each answer.
const DELAY: Duration = Duration::from_millis(20);

/// One request as the server saw it.
#[derive(Clone, Debug)]
struct Asked {
    connection: usize,
    is_shared: bool,
    method: String,
    path: String,
    authority: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Asked {
    fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(known, _)| known == name);
        found.map(|(_, value)| value.as_str())
    }
}

#[derive(Default)]
struct Seen {
    connections: AtomicUsize,
    asked: Mutex<Vec<Asked>>,
    /// Requests the client has called off.
    called_off: AtomicUsize,
    /// Connections up to this number are hung up as soon as they are idle.
    hung_up_below: AtomicUsize,
    /// Connections up to this number say nothing more, not even to a ping.
    silent_below: AtomicUsize,
    /// Connections up to this number are taken and hear nothing back, as where
    /// the network loses what is sent over them.
    stuck_below: AtomicUsize,
    /// Connections up to this number are cut before a word is said.
    cut_below: AtomicUsize,
    /// The server agrees to HTTP/2 and then talks nonsense.
    is_mad: AtomicBool,
    /// How many requests the server takes at once.
    most_at_once: AtomicUsize,
}

impl Seen {
    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

/// The one server of this process, and the turn of the test that uses it.
fn server() -> (MutexGuard<'static, ()>, &'static Seen) {
    static TURN: Mutex<()> = Mutex::new(());
    static SEEN: OnceLock<Arc<Seen>> = OnceLock::new();
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = SEEN.get_or_init(start);
    kobo_net::fixture::forget_hosts();
    kobo_net::be_patient_for(Duration::from_secs(10));
    seen.asked.lock().unwrap().clear();
    seen.connections.store(0, Ordering::SeqCst);
    seen.called_off.store(0, Ordering::SeqCst);
    seen.hung_up_below.store(0, Ordering::SeqCst);
    seen.silent_below.store(0, Ordering::SeqCst);
    seen.stuck_below.store(0, Ordering::SeqCst);
    seen.cut_below.store(0, Ordering::SeqCst);
    seen.is_mad.store(false, Ordering::SeqCst);
    seen.most_at_once.store(100, Ordering::SeqCst);
    (turn, seen)
}

fn start() -> Arc<Seen> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    kobo_net::fixture::install(&format!("localhost={}", listener.local_addr().unwrap())).unwrap();
    kobo_net::trust_owner_root(include_bytes!("fixtures/localhost-ca.der").to_vec()).unwrap();
    let mut config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(
                    include_bytes!("fixtures/localhost-cert.der").to_vec(),
                )],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                    include_bytes!("fixtures/localhost-key.der").to_vec(),
                )),
            )
            .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let config = Arc::new(config);
    let seen = Arc::new(Seen::default());
    let counted = Arc::clone(&seen);
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let (config, seen) = (Arc::clone(&config), Arc::clone(&counted));
            let number = seen.connections.fetch_add(1, Ordering::SeqCst) + 1;
            thread::spawn(move || serve(socket, config, &seen, number));
        }
    });
    seen
}

type Stream = StreamOwned<ServerConnection, TcpStream>;

fn serve(socket: TcpStream, config: Arc<ServerConfig>, seen: &Arc<Seen>, number: usize) {
    if number <= seen.cut_below.load(Ordering::SeqCst) {
        return;
    }
    while number <= seen.stuck_below.load(Ordering::SeqCst) {
        thread::sleep(DELAY);
    }
    let mut stream = StreamOwned::new(ServerConnection::new(config).unwrap(), socket);
    while stream.conn.is_handshaking() {
        if stream.conn.complete_io(&mut stream.sock).is_err() {
            return;
        }
    }
    if stream.conn.alpn_protocol() == Some(b"h2") {
        if seen.is_mad.load(Ordering::SeqCst) {
            // Only once it was asked for something. Whoever hears nonsense
            // before that has yet to ask, and may do so somewhere else.
            let mut said = Vec::new();
            let mut piece = [0; 4096];
            while !has_asked(&said) {
                match stream.read(&mut piece) {
                    Ok(read @ 1..) => said.extend_from_slice(&piece[..read]),
                    _ => return,
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 400 What is this\r\n\r\n");
            let _ = stream.flush();
            let _ = stream.read(&mut piece);
            return;
        }
        let _ = stream.sock.set_read_timeout(Some(Duration::from_millis(2)));
        serve_shared(stream, seen, number);
    } else {
        serve_alone(stream, seen, number);
    }
}

/// Whether a request is among what an HTTP/2 client has said: after its
/// greeting, a frame with the headers of one.
fn has_asked(said: &[u8]) -> bool {
    const GREETING: usize = 24;
    const HEADERS: u8 = 1;
    let mut rest = said.get(GREETING..).unwrap_or_default();
    while let [a, b, c, kind, ..] = *rest {
        if kind == HEADERS {
            return true;
        }
        let length = u32::from_be_bytes([0, a, b, c]) as usize;
        rest = rest.get(9 + length..).unwrap_or_default();
    }
    false
}

/// What the protocol's crate reads from and writes to on this side.
struct Pipe(Stream);

impl AsyncRead for Pipe {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.0.read(out.initialize_unfilled()) {
            Ok(read) => {
                out.advance(read);
                Poll::Ready(Ok(()))
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                Poll::Pending
            }
            Err(_) => Poll::Ready(Ok(())),
        }
    }
}

impl AsyncWrite for Pipe {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Poll::Ready(self.0.write(bytes))
    }

    fn poll_flush(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(self.0.flush())
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// A request that has yet to be answered.
struct Job {
    due: Instant,
    path: String,
    request: Request<RecvStream>,
    body: Vec<u8>,
    respond: SendResponse<Bytes>,
    is_noted: bool,
}

fn serve_shared(stream: Stream, seen: &Arc<Seen>, number: usize) {
    let mut context = Context::from_waker(Waker::noop());
    let most = u32::try_from(seen.most_at_once.load(Ordering::SeqCst)).unwrap();
    let mut greeting = Box::pin(
        server::Builder::new()
            .max_concurrent_streams(most)
            .handshake::<_, Bytes>(Pipe(stream)),
    );
    let mut connection = loop {
        match greeting.as_mut().poll(&mut context) {
            Poll::Ready(Ok(connection)) => break connection,
            Poll::Ready(Err(_)) => return,
            Poll::Pending => {}
        }
    };
    let mut jobs: Vec<Job> = Vec::new();
    let mut sending: Vec<SendStream<Bytes>> = Vec::new();
    let mut is_leaving = false;
    let mut has_served = false;
    loop {
        while number <= seen.silent_below.load(Ordering::SeqCst) {
            thread::sleep(DELAY);
        }
        match connection.poll_accept(&mut context) {
            Poll::Ready(Some(Ok((request, respond)))) => {
                let path = request.uri().path().to_owned();
                let wait = match path.split('/').nth(1) {
                    Some("slow") => 40,
                    Some("thoughtful") => 1500,
                    _ => 1,
                };
                jobs.push(Job {
                    due: Instant::now() + DELAY * wait,
                    path,
                    request,
                    body: Vec::new(),
                    respond,
                    is_noted: false,
                });
                continue;
            }
            Poll::Ready(_) => return,
            Poll::Pending => {}
        }
        let mut waiting = Vec::new();
        for mut job in jobs {
            while let Poll::Ready(Some(Ok(piece))) = job.request.body_mut().poll_data(&mut context)
            {
                job.body.extend_from_slice(&piece);
            }
            if matches!(job.respond.poll_reset(&mut context), Poll::Ready(_)) {
                seen.called_off.fetch_add(1, Ordering::SeqCst);
                continue;
            }
            if job.due > Instant::now() || !job.request.body().is_end_stream() {
                waiting.push(job);
                continue;
            }
            if !job.is_noted {
                job.is_noted = true;
                let asked = asked(&job, number);
                seen.asked.lock().unwrap().push(asked);
            }
            has_served = true;
            let before = seen.asked.lock().unwrap();
            let is_first = before.iter().filter(|asked| asked.path == job.path).count() == 1;
            drop(before);
            if job.path.starts_with("/never/") {
                waiting.push(job);
            } else if job.path.starts_with("/refused-once/") && is_first {
                job.respond.send_reset(Reason::REFUSED_STREAM);
            } else if job.path.starts_with("/reset/") {
                job.respond.send_reset(Reason::INTERNAL_ERROR);
            } else if job.path.starts_with("/hung-up-once/") && is_first {
                return;
            } else {
                if job.path.starts_with("/leaving/") && !is_leaving {
                    is_leaving = true;
                    connection.graceful_shutdown();
                }
                sending.extend(answer(&mut job));
            }
        }
        jobs = waiting;
        sending.retain_mut(|stream| !is_finished(stream, seen));
        if has_served
            && jobs.is_empty()
            && sending.is_empty()
            && number <= seen.hung_up_below.load(Ordering::SeqCst)
        {
            let _ = connection.poll_closed(&mut context);
            return;
        }
    }
}

/// Whether an answer has left, or was called off. Its end is only said when
/// everything before it has left, because the crate does not tell of a stream
/// that is called off after it.
fn is_finished(stream: &mut SendStream<Bytes>, seen: &Seen) -> bool {
    let mut context = Context::from_waker(Waker::noop());
    if stream.poll_reset(&mut context).is_ready() {
        seen.called_off.fetch_add(1, Ordering::SeqCst);
        return true;
    }
    let has_left = matches!(
        stream.poll_capacity(&mut context),
        Poll::Ready(Some(Ok(1..)))
    );
    if has_left {
        let _ = stream.send_data(Bytes::new(), true);
    }
    has_left
}

fn asked(job: &Job, connection: usize) -> Asked {
    let (uri, headers) = (job.request.uri(), job.request.headers());
    let text = |value: &http::HeaderValue| String::from_utf8_lossy(value.as_bytes()).into_owned();
    Asked {
        connection,
        is_shared: true,
        method: job.request.method().to_string(),
        path: uri.path().to_owned(),
        authority: uri.authority().unwrap().to_string(),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), text(value)))
            .collect(),
        body: job.body.clone(),
    }
}

/// Answers as the path asks. What is given back has more to send.
fn answer(job: &mut Job) -> Option<SendStream<Bytes>> {
    let content = content(&job.path);
    let respond = &mut job.respond;
    let head = Response::builder();
    if job.path.starts_with("/early/") {
        for _ in 0..3 {
            let hint = Response::builder().status(103).header("link", "</a.css>");
            respond.send_informational(hint.body(()).unwrap()).unwrap();
        }
    }
    let (head, body) = if job.path.starts_with("/brotli/") {
        let packed = packed(&content);
        (head.header("content-encoding", "br"), packed)
    } else if job.path.starts_with("/announced/") {
        (head.header("content-length", content.len()), content)
    } else if job.path.starts_with("/moved/") {
        let head = head
            .status(302)
            .header("location", "/plain/3")
            .header("set-cookie", "a=1; Path=/")
            .header("x-between", "yes")
            .header("set-cookie", "b=2");
        (head, Vec::new())
    } else if job.path.starts_with("/many-headers/") {
        let head = (0..80).fold(head, |head, n| head.header(format!("x-{n}"), "1"));
        (head, content)
    } else {
        (head, content)
    };
    let is_empty = body.is_empty() || job.request.method() == "HEAD";
    let Ok(mut stream) = respond.send_response(head.body(()).unwrap(), is_empty) else {
        return None;
    };
    if is_empty {
        return None;
    }
    let _ = stream.send_data(body.into(), false);
    stream.reserve_capacity(1);
    Some(stream)
}

fn packed(content: &[u8]) -> Vec<u8> {
    let mut packed = Vec::new();
    brotli::CompressorWriter::new(&mut packed, 4096, 5, 22)
        .write_all(content)
        .unwrap();
    packed
}

/// As many words as the path asks for.
fn content(path: &str) -> Vec<u8> {
    let words: usize = path.rsplit('/').next().unwrap().parse().unwrap();
    (0..words).fold(Vec::new(), |mut all, n| {
        write!(all, "word {n} ").unwrap();
        all
    })
}

/// The same server for whoever would rather have HTTP/1.1.
fn serve_alone(mut stream: Stream, seen: &Arc<Seen>, number: usize) {
    loop {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            if !matches!(stream.read(&mut byte), Ok(1)) {
                return;
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let mut lines = head.lines();
        let mut first = lines.next().unwrap().split(' ');
        let headers: Vec<_> = lines
            .filter_map(|line| line.split_once(": "))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
            .collect();
        let find = |wanted: &str| {
            let found = headers.iter().find(|(name, _)| name == wanted);
            found.map_or(String::new(), |(_, value)| value.clone())
        };
        let mut body = vec![0; find("content-length").parse().unwrap_or(0)];
        stream.read_exact(&mut body).unwrap();
        let asked = Asked {
            connection: number,
            is_shared: false,
            method: first.next().unwrap().to_owned(),
            path: first.next().unwrap().to_owned(),
            authority: find("host"),
            headers,
            body,
        };
        let content = content(&asked.path);
        seen.asked.lock().unwrap().push(asked);
        let answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            content.len()
        );
        let answer = [answer.as_bytes(), &content].concat();
        if stream
            .write_all(&answer)
            .and_then(|()| stream.flush())
            .is_err()
        {
            return;
        }
    }
}

fn page(path: &str, max_bytes: u32) -> Result<Vec<u8>, TaskError> {
    page_until(path, max_bytes, &AtomicBool::new(false))
}

fn page_until(path: &str, max_bytes: u32, cancel: &AtomicBool) -> Result<Vec<u8>, TaskError> {
    let options = RequestOptions {
        report_address: true,
        whole: true,
        ..RequestOptions::default()
    };
    let url = format!("https://localhost{path}");
    let headers = [("Accept", "image/png")];
    let body =
        kobo_net::fetch_from_controlled(&url, 0, max_bytes, None, &headers, options, cancel)?;
    let address = format!("\0Cobalt-URL {url}\n");
    Ok(body.strip_prefix(address.as_bytes()).unwrap().to_owned())
}

fn is_whole(path: &str) -> bool {
    page(path, 8 << 20) == Ok(content(path))
}

fn framed(
    verb: Verb,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<Vec<u8>, TaskError> {
    let asking = Asking {
        verb,
        headers: headers.to_vec(),
        body,
    };
    let options = RequestOptions {
        exchange: true,
        ..RequestOptions::default()
    };
    kobo_net::write_controlled(
        WriteMethod::Post,
        &format!("https://localhost{path}"),
        asking.framed().unwrap().as_bytes(),
        REQUEST_TYPE,
        None,
        &[],
        1 << 20,
        options,
        &AtomicBool::new(false),
    )
}

/// Many files at once, as an application has them asked for.
fn all_at_once(lanes: usize, paths: &[String]) {
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..lanes {
            scope.spawn(|| {
                while let Some(path) = paths.get(next.fetch_add(1, Ordering::SeqCst)) {
                    assert!(is_whole(path), "{path}");
                }
            });
        }
    });
}

#[test]
fn the_files_of_a_page_share_one_connection_from_the_first_moment() {
    let (_turn, seen) = server();
    let kinds = ["plain", "brotli", "announced"];
    let paths: Vec<_> = (0..45)
        .map(|n| format!("/{}/{}", kinds[n % 3], 10 + n * 200))
        .collect();
    all_at_once(11, &paths);
    assert!(kobo_net::is_shared("LOCALHOST", 443));
    assert!(!kobo_net::is_shared("localhost", 444));
    assert_eq!(seen.asked().len(), 45);
    assert!(seen.asked().iter().all(|asked| asked.is_shared));
    assert_eq!(seen.connections(), 1);
}

#[test]
fn a_server_that_takes_two_requests_at_a_time_gets_the_rest_later() {
    let (_turn, seen) = server();
    seen.most_at_once.store(2, Ordering::SeqCst);
    let paths: Vec<_> = (0..24).map(|n| format!("/plain/{}", 10 + n)).collect();
    all_at_once(11, &paths);
    assert_eq!((seen.asked().len(), seen.connections()), (24, 1));
}

#[test]
fn as_many_requests_as_a_server_allows_go_over_one_connection_at_once() {
    let (_turn, seen) = server();
    let mut paths: Vec<_> = (0..90).map(|n| format!("/plain/{}", 10 + n * 90)).collect();
    paths.extend((0..6).map(|n| format!("/plain/{}", 200_000 + n)));
    all_at_once(paths.len(), &paths);
    assert_eq!((seen.asked().len(), seen.connections()), (96, 1));
}

/// Everything for the host waits for that connection, and the file that a page
/// is made of was given up with it after ten seconds.
#[test]
fn a_connection_that_does_not_come_about_is_overtaken_by_a_second_one() {
    let (_turn, seen) = server();
    seen.stuck_below.store(1, Ordering::SeqCst);
    let began = Instant::now();
    let paths: Vec<_> = (0..12).map(|n| format!("/plain/{}", 10 + n)).collect();
    all_at_once(6, &paths);
    let took = began.elapsed();
    assert!((2..5).contains(&took.as_secs()), "{took:?}");
    assert_eq!((seen.asked().len(), seen.connections()), (12, 2));
    assert!(seen.asked().iter().all(|asked| asked.connection == 2));
    seen.stuck_below.store(0, Ordering::SeqCst);
}

#[test]
fn a_connection_that_is_cut_at_its_start_is_tried_once_more() {
    let (_turn, seen) = server();
    seen.cut_below.store(1, Ordering::SeqCst);
    assert!(is_whole("/100") && is_whole("/200"));
    assert_eq!(seen.connections(), 2);
    assert!(seen.asked().iter().all(|a| a.is_shared));
}
#[test]
fn a_request_that_is_cancelled_while_both_connections_are_stuck_ends_at_once() {
    let (_turn, seen) = server();
    seen.stuck_below.store(2, Ordering::SeqCst);
    let cancel = AtomicBool::new(false);
    thread::scope(|scope| {
        let never = scope.spawn(|| page_until("/plain/1", 4096, &cancel));
        thread::sleep(Duration::from_millis(2600));
        assert_eq!(seen.connections(), 2);
        let began = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(never.join().unwrap(), Err(TaskError::TimedOut));
        assert!(began.elapsed() < Duration::from_millis(700));
    });
    seen.stuck_below.store(0, Ordering::SeqCst);
}

/// Several times what may be on its way at once, for one answer and for all.
#[test]
fn long_answers_arrive_whole_beside_short_ones() {
    let (_turn, seen) = server();
    let mut paths: Vec<_> = (0..4).map(|n| format!("/plain/{}", 300_000 + n)).collect();
    paths.extend((0..20).map(|n| format!("/plain/{n}1")));
    all_at_once(6, &paths);
    assert_eq!(seen.connections(), 1);
}

#[test]
fn a_request_says_the_same_as_it_would_have_over_the_older_protocol() {
    let (_turn, seen) = server();
    assert!(is_whole("/plain/10"));
    let cookie = format!("session={}; shade=grey", "v".repeat(5000));
    let headers = [
        ("Accept", "text/html"),
        ("Cookie", cookie.as_str()),
        ("User-Agent", "Browse"),
    ];
    framed(Verb::Post, "/plain/3", &headers, "name=reader").unwrap();
    let asked = seen.asked();
    let of = |at: usize, name| asked[at].header(name);
    assert_eq!(of(0, "accept-encoding"), Some("br, gzip"));
    assert_eq!(of(0, "user-agent"), Some(kobo_net::USER_AGENT));
    assert_eq!(of(0, "priority"), Some("u=5, i"));
    for absent in ["host", "connection", "range", "cookie"] {
        assert_eq!(of(0, absent), None, "{absent}");
    }
    assert_eq!(
        (asked[1].method.as_str(), asked[1].authority.as_str()),
        ("POST", "localhost")
    );
    assert_eq!(of(1, "cookie"), Some(cookie.as_str()));
    assert_eq!(of(1, "user-agent"), Some("Browse"));
    assert_eq!(of(1, "content-length"), Some("11"));
    assert_eq!(of(1, "priority"), Some("u=0, i"));
    assert_eq!(asked[1].body, b"name=reader");
}

#[test]
fn an_exchange_shows_each_cookie_by_itself_and_follows_no_redirect() {
    let (_turn, seen) = server();
    let bytes = framed(Verb::Get, "/moved/1", &[], "").unwrap();
    let seen_by_app = Exchanged::parse(&bytes).unwrap();
    assert_eq!(seen_by_app.status, 302);
    assert_eq!(seen_by_app.header("location"), Some(&b"/plain/3"[..]));
    assert!(seen_by_app
        .all("set-cookie")
        .eq([&b"a=1; Path=/"[..], b"b=2"]));
    assert_eq!(seen.asked().len(), 1);
    // An ordinary request does follow it, over the connection that is there.
    assert_eq!(
        kobo_net::fetch("https://localhost/moved/1", 4096),
        Ok(content("/3"))
    );
    let bytes = framed(Verb::Head, "/announced/50", &[], "").unwrap();
    let head = Exchanged::parse(&bytes).unwrap();
    assert_eq!((head.status, head.body), (200, &b""[..]));
    assert_eq!(
        head.header("content-length"),
        Some(content("/50").len().to_string().as_bytes())
    );
}

#[test]
fn of_requests_on_one_connection_only_the_first_took_time_to_open_it() {
    let (_turn, _seen) = server();
    let asking = Asking {
        verb: Verb::Get,
        headers: Vec::new(),
        body: "",
    };
    let framed = asking.framed_with_way(None).unwrap();
    let options = RequestOptions {
        exchange: true,
        ..RequestOptions::default()
    };
    for is_first in [true, false] {
        let sent = Instant::now();
        let answer = kobo_net::write_controlled(
            WriteMethod::Post,
            "https://localhost/plain/3",
            framed.as_bytes(),
            REQUEST_TYPE,
            None,
            &[],
            1 << 20,
            options,
            &AtomicBool::new(false),
        );
        let told = Exchanged::told(&answer.unwrap(), sent).unwrap();
        assert_eq!((told.line.is_some(), told.speaks), (is_first, Some("h2")));
        assert!(told.asked < told.first && told.first <= told.last);
    }
}

/// Its address was checked for less than an exchange asks.
#[test]
fn a_connection_whose_address_nobody_checked_is_not_shared_with_an_exchange() {
    let (_turn, seen) = server();
    assert!(is_whole("/plain/1"));
    framed(Verb::Get, "/plain/2", &[], "").unwrap();
    assert!(is_whole("/plain/3"));
    framed(Verb::Get, "/plain/4", &[], "").unwrap();
    let by: Vec<_> = seen.asked().iter().map(|asked| asked.connection).collect();
    assert_eq!((by[0], by[1], by[3]), (1, 2, 2));
}

#[test]
fn the_longest_address_a_task_may_have_arrives() {
    let (_turn, seen) = server();
    let filler = kobo_protocol::MAX_TASK_URL_LEN - "https://localhost//100".len();
    let long = format!("/{}/100", "a".repeat(filler));
    assert!(is_whole(&long));
    let asked = seen.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].is_shared && asked[0].path == long);
}

#[test]
fn announcements_in_front_of_an_answer_are_passed_over() {
    let (_turn, seen) = server();
    assert!(is_whole("/early/100"));
    assert!(seen.asked()[0].is_shared);
}

#[test]
fn an_answer_past_its_limit_is_refused_and_called_off() {
    let (_turn, seen) = server();
    for path in ["/announced/200000", "/plain/200000"] {
        assert_eq!(page(path, 4096), Err(TaskError::TooLarge), "{path}");
    }
    // Short enough on its way, and too long once it is unpacked.
    assert_eq!(page("/brotli/20000", 40_000), Err(TaskError::TooLarge));
    assert_eq!(page("/many-headers/1", 40_000), Err(TaskError::Unreachable));
    assert!(is_whole("/plain/7"));
    assert_eq!(seen.connections(), 1);
    assert_eq!(seen.called_off.load(Ordering::SeqCst), 2);
}

#[test]
fn an_answer_whose_head_is_not_wanted_is_called_off() {
    let (_turn, seen) = server();
    let ask = |path: &str| {
        let get = Asking {
            verb: Verb::Get,
            headers: Vec::new(),
            body: "",
        };
        let exchange = kobo_net::Exchange::from(get)
            .if_wanted(|head| !String::from_utf8_lossy(head).contains("content-length"));
        let url = format!("https://localhost{path}");
        kobo_net::exchange_framed(&url, &exchange, 8 << 20, true, &AtomicBool::new(false))
    };
    assert_eq!(ask("/announced/200000"), Err(TaskError::TooLarge));
    assert!(ask("/plain/20000").is_ok());
    assert_eq!(seen.connections(), 1);
    assert_eq!(seen.called_off.load(Ordering::SeqCst), 1);
}

#[test]
fn an_answer_is_heard_piece_by_piece_or_comes_whole_as_its_listener_likes() {
    let (_turn, seen) = server();
    let ask = |path: &str, wants: bool| {
        let get = Asking {
            verb: Verb::Get,
            headers: Vec::new(),
            body: "",
        };
        let mut heard = Vec::new();
        let mut listener = |piece: Piece<'_>| {
            if let Piece::Body(more) = piece {
                heard.push(more.to_vec());
            }
            wants
        };
        let url = format!("https://localhost{path}");
        let never = AtomicBool::new(false);
        let whole =
            kobo_net::exchange_arriving(&url, get.into(), 8 << 20, &never, &mut listener).unwrap();
        (heard, whole)
    };
    for path in ["/announced/300000", "/brotli/300000", "/plain/300000"] {
        let (heard, whole) = ask(path, true);
        assert!(whole.is_none() && heard.len() > 1, "{path} {}", heard.len());
        assert!(heard.concat() == content("/300000"), "{path}");
        let (heard, whole) = ask(path, false);
        assert!(heard.is_empty());
        let whole = whole.unwrap();
        assert!(Exchanged::parse(&whole).unwrap().body == content("/300000"));
    }
    assert_eq!(seen.connections(), 1);
}

#[test]
fn a_cancelled_request_is_called_off_and_the_others_go_on() {
    let (_turn, seen) = server();
    assert!(is_whole("/plain/7"));
    let cancel = AtomicBool::new(false);
    thread::scope(|scope| {
        let never = scope.spawn(|| page_until("/never/1", 4096, &cancel));
        let slow = scope.spawn(|| is_whole("/slow/50"));
        thread::sleep(Duration::from_millis(200));
        let began = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(never.join().unwrap(), Err(TaskError::TimedOut));
        assert!(began.elapsed() < Duration::from_millis(700));
        assert!(slow.join().unwrap());
    });
    assert!(is_whole("/plain/8"));
    assert_eq!(seen.called_off.load(Ordering::SeqCst), 1);
    assert_eq!(seen.connections(), 1);
}

#[test]
fn a_connection_that_was_closed_while_idle_costs_no_request() {
    let (_turn, seen) = server();
    seen.hung_up_below.store(1, Ordering::SeqCst);
    assert!(is_whole("/plain/7"));
    thread::sleep(Duration::from_millis(100));
    framed(Verb::Post, "/plain/8", &[], "once").unwrap();
    assert!(is_whole("/plain/9"));
    let paths: Vec<_> = seen
        .asked()
        .iter()
        .map(|asked| asked.path.clone())
        .collect();
    assert_eq!(paths, ["/plain/7", "/plain/8", "/plain/9"]);
}

/// A server that is about to restart answers what it has and takes no more.
#[test]
fn a_connection_that_a_server_is_leaving_is_finished_and_replaced() {
    let (_turn, seen) = server();
    let paths: Vec<_> = (0..30)
        .map(|n| format!("/{}/{}", if n == 8 { "leaving" } else { "plain" }, 100 + n))
        .collect();
    all_at_once(6, &paths);
    assert_eq!(seen.connections(), 2);
    assert!(seen.asked().iter().all(|asked| asked.is_shared));
}

#[test]
fn a_request_the_server_says_it_has_not_read_is_sent_again_whatever_it_is() {
    let (_turn, seen) = server();
    framed(Verb::Post, "/refused-once/8", &[], "once").unwrap();
    assert!(is_whole("/refused-once/9"));
    assert_eq!(seen.asked().len(), 4);
}

#[test]
fn a_request_that_may_have_been_read_is_sent_again_only_if_it_changes_nothing() {
    let (_turn, seen) = server();
    assert!(is_whole("/plain/1"));
    assert!(is_whole("/hung-up-once/1"));
    assert_eq!((seen.asked().len(), seen.connections()), (3, 2));
    let post = |path| framed(Verb::Post, path, &[], "once");
    assert!(framed(Verb::Get, "/plain/1", &[], "").is_ok());
    let before = seen.asked().len();
    assert_eq!(post("/hung-up-once/2"), Err(TaskError::Unreachable));
    assert_eq!(seen.asked().len(), before + 1);
    kobo_net::fixture::forget_hosts();
    assert_eq!(post("/reset/3"), Err(TaskError::Unreachable));
    assert_eq!(seen.asked().len(), before + 2);
}

#[test]
fn a_request_that_fails_only_over_this_protocol_goes_over_the_older_one() {
    let (_turn, seen) = server();
    assert!(is_whole("/plain/1"));
    assert!(is_whole("/reset/2"));
    assert!(is_whole("/plain/3"));
    let how: Vec<_> = seen.asked().iter().map(|asked| asked.is_shared).collect();
    assert_eq!(how, [true, true, false, true]);
}

#[test]
fn a_server_that_agrees_to_this_protocol_and_cannot_speak_it_is_not_asked_twice() {
    let (_turn, seen) = server();
    seen.is_mad.store(true, Ordering::SeqCst);
    assert!(is_whole("/plain/1"));
    assert!(is_whole("/plain/2"));
    assert!(!kobo_net::is_shared("localhost", 443));
    assert!(seen.asked().iter().all(|asked| !asked.is_shared));
    // One to find out, and one that both requests used in turn.
    assert_eq!(seen.connections(), 2);
}

#[test]
fn a_long_upload_has_a_connection_of_its_own() {
    let (_turn, seen) = server();
    framed(Verb::Get, "/plain/1", &[], "").unwrap();
    framed(Verb::Post, "/plain/2", &[], &"b".repeat(60_000)).unwrap();
    framed(Verb::Post, "/plain/3", &[], &"b".repeat(70_000)).unwrap();
    let asked = seen.asked();
    let how: Vec<_> = asked
        .iter()
        .map(|asked| (asked.is_shared, asked.body.len()))
        .collect();
    assert_eq!(how, [(true, 0), (true, 60_000), (false, 70_000)]);
}

#[test]
#[ignore = "waits for connections to be given up, which takes half a minute"]
fn a_connection_that_the_network_has_lost_is_given_up_for_a_new_one() {
    let (_turn, seen) = server();
    let lose = |all: usize| {
        thread::sleep(Duration::from_secs(6));
        seen.silent_below.store(all, Ordering::SeqCst);
        thread::sleep(DELAY * 5);
        Instant::now()
    };
    framed(Verb::Get, "/plain/1", &[], "").unwrap();
    let began = lose(1);
    framed(Verb::Get, "/plain/2", &[], "").unwrap();
    let took = began.elapsed();
    assert!((9..12).contains(&took.as_secs()), "{took:?}");
    // One that may go out only once is not even given to such a connection,
    // so finding out takes less time.
    let began = lose(2);
    framed(Verb::Post, "/plain/3", &[], "once").unwrap();
    let took = began.elapsed();
    assert!((3..6).contains(&took.as_secs()), "{took:?}");
    let asked = seen.asked();
    let by: Vec<_> = asked.iter().map(|asked| asked.connection).collect();
    assert_eq!(by, [1, 2, 3]);
    assert!(asked.iter().all(|asked| asked.is_shared));
}

#[test]
fn a_program_in_a_hurry_gives_a_lost_connection_up_sooner() {
    let (_turn, seen) = server();
    kobo_net::be_patient_for(Duration::from_millis(400));
    framed(Verb::Get, "/plain/1", &[], "").unwrap();
    seen.silent_below.store(1, Ordering::SeqCst);
    thread::sleep(DELAY * 5);
    let began = Instant::now();
    framed(Verb::Get, "/plain/2", &[], "").unwrap();
    let took = began.elapsed();
    assert!((700..2500).contains(&took.as_millis()), "{took:?}");
    let by: Vec<_> = seen.asked().iter().map(|asked| asked.connection).collect();
    assert_eq!(by, [1, 2]);
}

/// A server that takes its time over an answer still says that it is there.
#[test]
#[ignore = "waits longer than a silent connection is trusted, which is half a minute"]
fn a_server_that_thinks_for_long_is_not_taken_for_a_lost_one() {
    let (_turn, seen) = server();
    assert!(is_whole("/thoughtful/5"));
    assert_eq!((seen.asked().len(), seen.connections()), (1, 1));
}

#[test]
#[ignore = "waits for as long as an idle connection is kept, which is a minute"]
fn a_connection_that_was_idle_for_a_minute_is_not_used_again() {
    let (_turn, seen) = server();
    assert!(is_whole("/plain/1"));
    thread::sleep(Duration::from_secs(50));
    assert!(is_whole("/plain/2"));
    assert_eq!(seen.connections(), 1);
    thread::sleep(Duration::from_secs(61));
    assert!(!kobo_net::is_shared("localhost", 443));
    assert!(is_whole("/plain/3"));
    assert_eq!(seen.connections(), 2);
}
