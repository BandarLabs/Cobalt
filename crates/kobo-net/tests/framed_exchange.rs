//! A framed request against a real server: what goes over the wire, what
//! comes back, and what a hostile server can make of either.

use kobo_net::exchanged::REQUEST_TYPE;
use kobo_net::{
    fetch_from_controlled, trust_owner_root, write_controlled, Asking, Exchanged, RequestOptions,
    Verb, WriteMethod,
};
use kobo_protocol::TaskError;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const FRAMED: RequestOptions = RequestOptions {
    report_address: false,
    report_rate_limit: false,
    wait_until_cancelled: false,
    exchange: true,
    whole: false,
};

type Tls = StreamOwned<ServerConnection, TcpStream>;

/// One test at a time: they share the resolver's small queue.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    static TRUST: Once = Once::new();
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    TRUST.call_once(|| {
        trust_owner_root(include_bytes!("fixtures/localhost-ca.der").to_vec()).unwrap();
    });
    turn
}

struct Server {
    listener: TcpListener,
    config: Arc<ServerConfig>,
}

impl Server {
    fn accept(&self) -> Tls {
        let (socket, _) = self.listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        StreamOwned::new(
            ServerConnection::new(Arc::clone(&self.config)).unwrap(),
            socket,
        )
    }

    /// Whether anybody else knocks within a moment.
    fn is_left_alone(&self) -> bool {
        self.listener.set_nonblocking(true).unwrap();
        thread::sleep(Duration::from_millis(300));
        self.listener.accept().is_err()
    }
}

/// Starts a server that does as `script` says, and gives its address.
fn serve<T: Send + 'static>(
    script: impl FnOnce(Server) -> T + Send + 'static,
) -> (String, thread::JoinHandle<T>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let config =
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
    let server = Server {
        listener,
        config: Arc::new(config),
    };
    (
        format!("https://localhost:{port}/item"),
        thread::spawn(move || script(server)),
    )
}

/// Reads one request, head and body.
fn hear(stream: &mut Tls) -> String {
    let mut request = Vec::new();
    let mut byte = [0];
    while !request.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        request.push(byte[0]);
    }
    let head = String::from_utf8(request).unwrap();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    head + std::str::from_utf8(&body).unwrap()
}

fn say(stream: &mut Tls, answer: &str) {
    stream.write_all(answer.as_bytes()).unwrap();
    stream.flush().unwrap();
}

fn close(mut stream: Tls) {
    stream.conn.send_close_notify();
    let _ = stream.flush();
}

fn ask(url: &str, verb: Verb, headers: &[(&str, &str)], body: &str) -> Result<Vec<u8>, TaskError> {
    let asking = Asking {
        verb,
        headers: headers.to_vec(),
        body,
    };
    send(url, &asking.framed().unwrap(), &AtomicBool::new(false))
}

fn send(url: &str, framed: &str, cancel: &AtomicBool) -> Result<Vec<u8>, TaskError> {
    write_controlled(
        WriteMethod::Post,
        url,
        framed.as_bytes(),
        REQUEST_TYPE,
        None,
        &[],
        64 * 1024,
        FRAMED,
        cancel,
    )
}

#[test]
fn a_framed_request_is_sent_as_written_and_no_redirect_is_followed() {
    let _turn = turn();
    for location in [
        "http://localhost/plain",
        "https://192.168.0.1/admin",
        "https://127.0.0.1/",
        "/next",
    ] {
        let (url, server) = serve(move |server| {
            let mut stream = server.accept();
            let heard = hear(&mut stream);
            say(
                &mut stream,
                &format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nSet-Cookie: a=1; HttpOnly\r\nSet-Cookie: b=2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            );
            close(stream);
            (heard, server.is_left_alone())
        });
        let cookie = format!("session={}", "v".repeat(5000));
        let answer = ask(
            &url,
            Verb::Post,
            &[
                ("Cookie", &cookie),
                ("Origin", "https://localhost"),
                ("Sec-Fetch-Site", "same-origin"),
                ("User-Agent", "Browse"),
                ("Content-Type", "application/x-www-form-urlencoded"),
            ],
            "name=reader",
        )
        .unwrap();
        let seen = Exchanged::parse(&answer).unwrap();
        assert_eq!((seen.status, seen.address), (302, url.as_str()));
        assert_eq!(seen.header("location"), Some(location.as_bytes()));
        assert_eq!(seen.all("set-cookie").count(), 2);

        let (heard, alone) = server.join().unwrap();
        let host = url
            .strip_prefix("https://")
            .and_then(|rest| rest.strip_suffix("/item"))
            .unwrap();
        assert!(
            heard
                == format!(
                    "POST /item HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nAccept-Encoding: br, gzip\r\nCookie: {cookie}\r\nOrigin: https://localhost\r\nSec-Fetch-Site: same-origin\r\nUser-Agent: Browse\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 11\r\n\r\nname=reader"
                )
        );
        assert!(alone, "a redirect was followed");
    }
}

#[test]
fn every_method_goes_out_under_its_own_name() {
    let _turn = turn();
    for (verb, line) in [
        (Verb::Get, "GET /item HTTP/1.1\r\n"),
        (Verb::Head, "HEAD /item HTTP/1.1\r\n"),
        (Verb::Post, "POST /item HTTP/1.1\r\n"),
        (Verb::Options, "OPTIONS /item HTTP/1.1\r\n"),
        (Verb::Put, "PUT /item HTTP/1.1\r\n"),
        (Verb::Patch, "PATCH /item HTTP/1.1\r\n"),
        (Verb::Delete, "DELETE /item HTTP/1.1\r\n"),
    ] {
        let (url, server) = serve(|server| {
            let mut stream = server.accept();
            let heard = hear(&mut stream);
            say(
                &mut stream,
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            close(stream);
            heard
        });
        let answer = ask(&url, verb, &[], "").unwrap();
        assert_eq!(Exchanged::parse(&answer).unwrap().status, 403);
        let heard = server.join().unwrap();
        assert!(heard.starts_with(line), "{heard}");
        assert!(!heard.contains("Range:"), "{heard}");
        assert_eq!(
            heard.contains("Content-Length: 0\r\n"),
            matches!(verb, Verb::Post | Verb::Put | Verb::Patch),
            "{heard}"
        );
    }
}

#[test]
fn a_request_that_changes_nothing_is_sent_again_when_the_kept_connection_was_dead() {
    let _turn = turn();
    for verb in [Verb::Get, Verb::Head, Verb::Options] {
        let (url, server) = serve(|server| {
            let answer = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
            let mut first = server.accept();
            hear(&mut first);
            say(&mut first, answer);
            // It hears the second request and hangs up without a word.
            hear(&mut first);
            close(first);
            let mut second = server.accept();
            hear(&mut second);
            say(&mut second, answer);
        });
        assert!(ask(&url, Verb::Get, &[], "").is_ok());
        assert!(ask(&url, verb, &[], "").is_ok());
        server.join().unwrap();
    }
}

#[test]
fn a_request_that_changes_something_is_never_sent_twice() {
    let _turn = turn();
    for verb in [Verb::Post, Verb::Put, Verb::Patch, Verb::Delete] {
        let (url, server) = serve(|server| {
            let mut kept = server.accept();
            hear(&mut kept);
            say(&mut kept, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            // The next one must not borrow the connection that is being kept.
            let mut stream = server.accept();
            hear(&mut stream);
            close(stream);
            server.is_left_alone()
        });
        assert!(ask(&url, Verb::Get, &[], "").is_ok());
        assert_eq!(ask(&url, verb, &[], "x"), Err(TaskError::Unreachable));
        assert!(server.join().unwrap(), "{verb:?} was sent twice");
    }
}

#[test]
fn what_a_server_sends_behind_an_answer_is_never_read_as_the_next_one() {
    let _turn = turn();
    let forged = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nforged";
    // A HEAD answered with a body a moment later, and a GET answered with
    // more than its length.
    for (verb, late) in [(Verb::Head, true), (Verb::Get, false)] {
        let (url, server) = serve(move |server| {
            let mut first = server.accept();
            hear(&mut first);
            let length = if late { forged.len() } else { 0 };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n");
            if late {
                say(&mut first, &head);
                thread::sleep(Duration::from_millis(100));
                let _ = first.write_all(forged.as_bytes());
                let _ = first.flush();
            } else {
                say(&mut first, &format!("{head}{forged}"));
            }
            let mut second = server.accept();
            hear(&mut second);
            say(
                &mut second,
                "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntrue",
            );
        });
        let answer = ask(&url, verb, &[], "").unwrap();
        assert_eq!(Exchanged::parse(&answer).unwrap().body, b"");
        thread::sleep(Duration::from_millis(200));
        let answer = ask(&url, Verb::Get, &[], "").unwrap();
        assert_eq!(Exchanged::parse(&answer).unwrap().body, b"true");
        server.join().unwrap();
    }
}

#[test]
fn announcements_before_an_answer_are_passed_over_but_not_for_ever() {
    let _turn = turn();
    let answered = |announced: String| {
        let (url, server) = serve(move |server| {
            let mut stream = server.accept();
            hear(&mut stream);
            let _ = stream.write_all(announced.as_bytes());
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nSet-Cookie: real=1\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
            let _ = stream.flush();
            close(stream);
        });
        let answer = ask(&url, Verb::Get, &[], "");
        server.join().unwrap();
        answer
    };
    let early =
        "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nSet-Cookie: early=1\r\n\r\n";
    let answer = answered(early.to_owned()).unwrap();
    let seen = Exchanged::parse(&answer).unwrap();
    assert_eq!((seen.status, seen.body), (200, &b"ok"[..]));
    assert!(seen.all("set-cookie").eq([&b"real=1"[..]]));

    assert_eq!(
        answered(early.repeat(600)),
        Err(TaskError::Unreachable),
        "a server may not announce for ever"
    );
    assert_eq!(
        answered("HTTP/1.1 101 Switching Protocols\r\nUpgrade: other\r\n\r\n".to_owned()),
        Err(TaskError::Unreachable)
    );
}

#[test]
fn a_framed_request_that_is_waiting_stops_when_it_is_cancelled() {
    let _turn = turn();
    let (release, wait) = mpsc::channel::<()>();
    let (heard, asked) = mpsc::channel();
    let (url, server) = serve(move |server| {
        let mut stream = server.accept();
        hear(&mut stream);
        heard.send(()).unwrap();
        let _ = wait.recv_timeout(Duration::from_secs(10));
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let waiting = thread::spawn(move || send(&url, "\0Cobalt-Request DELETE\n\n", &flag));
    asked.recv_timeout(Duration::from_secs(5)).unwrap();
    cancel.store(true, Ordering::SeqCst);
    let since = Instant::now();
    assert_eq!(waiting.join().unwrap(), Err(TaskError::TimedOut));
    assert!(since.elapsed() < Duration::from_secs(2));
    release.send(()).unwrap();
    server.join().unwrap();
}

#[test]
fn everything_wrong_with_a_framed_request_is_refused_before_the_address_is_read() {
    // An address nobody could ask makes the order visible: it would be
    // `NotFound`, and every refusal here must come before that.
    let nowhere = "not an address";
    let cancel = AtomicBool::new(false);
    let good = "\0Cobalt-Request GET\n\n";
    let write =
        |method, body: &[u8], content_type, credential, headers: &[(&str, &str)], options| {
            write_controlled(
                method,
                nowhere,
                body,
                content_type,
                credential,
                headers,
                1024,
                options,
                &cancel,
            )
        };
    let post = WriteMethod::Post;
    let good_bytes = good.as_bytes();
    assert_eq!(
        write(post, good_bytes, REQUEST_TYPE, None, &[], FRAMED),
        Err(TaskError::NotFound)
    );
    let denied = Err(TaskError::Denied);
    for body in [
        &b""[..],
        b"text",
        b"\0Cobalt-Request TRACE\n\n",
        b"\0Cobalt-Request GET\nhost: other.example\n\n",
        b"\0Cobalt-Request GET\nx: \xff\n\n",
    ] {
        assert_eq!(write(post, body, REQUEST_TYPE, None, &[], FRAMED), denied);
    }
    for method in [WriteMethod::Put, WriteMethod::Patch] {
        assert_eq!(
            write(method, good_bytes, REQUEST_TYPE, None, &[], FRAMED),
            denied
        );
    }
    assert_eq!(
        write(post, good_bytes, "text/plain", None, &[], FRAMED),
        denied
    );
    let key = Some(("Authorization", "Bearer fixture"));
    assert_eq!(
        write(post, good_bytes, REQUEST_TYPE, key, &[], FRAMED),
        denied
    );
    assert_eq!(
        write(
            post,
            good_bytes,
            REQUEST_TYPE,
            None,
            &[("Accept", "a/b")],
            FRAMED
        ),
        denied
    );
    for options in [
        RequestOptions {
            report_address: true,
            ..FRAMED
        },
        RequestOptions {
            report_rate_limit: true,
            ..FRAMED
        },
        RequestOptions {
            wait_until_cancelled: true,
            ..FRAMED
        },
    ] {
        assert_eq!(
            write(post, good_bytes, REQUEST_TYPE, None, &[], options),
            denied
        );
    }
    assert_eq!(
        fetch_from_controlled(nowhere, 0, 1024, None, &[], FRAMED, &cancel),
        denied
    );
    // Encryption is asked for as everywhere else.
    assert_eq!(
        send("http://localhost/item", good, &cancel),
        Err(TaskError::NotFound)
    );
}

#[test]
fn the_longest_address_goes_out_and_comes_back_whole() {
    let _turn = turn();
    let (url, server) = serve(|server| {
        let mut stream = server.accept();
        let asked = hear(&mut stream);
        say(
            &mut stream,
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        asked
    });
    let long = format!(
        "{url}?q={}",
        "x".repeat(kobo_protocol::MAX_TASK_URL_LEN - url.len() - 3)
    );
    let answer = ask(&long, Verb::Get, &[], "").unwrap();
    assert_eq!(Exchanged::parse(&answer).unwrap().address, long);
    let path = &long[long.find("/item").unwrap()..];
    let asked = server.join().unwrap();
    assert!(asked.starts_with(&format!("GET {path} HTTP/1.1\r\n")));
}

#[test]
fn a_connection_whose_address_nobody_checked_is_not_borrowed_for_a_framed_request() {
    let _turn = turn();
    let (url, server) = serve(|server| {
        let answer = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
        let mut first = server.accept();
        hear(&mut first);
        say(&mut first, answer);
        let mut second = server.accept();
        hear(&mut second);
        say(&mut second, answer);
        // What was checked for one framed request will do for the next.
        hear(&mut second);
        say(&mut second, answer);
    });
    let plain = RequestOptions::default();
    let never = AtomicBool::new(false);
    fetch_from_controlled(&url, 0, 1024, None, &[], plain, &never).unwrap();
    ask(&url, Verb::Get, &[], "").unwrap();
    ask(&url, Verb::Get, &[], "").unwrap();
    server.join().unwrap();
}

#[test]
fn a_request_that_asks_how_it_went_is_told_of_the_connection_only_if_it_opened_one() {
    let _turn = turn();
    let (url, server) = serve(|server| {
        let mut stream = server.accept();
        for early in ["HTTP/1.1 103 Early Hints\r\n\r\n", ""] {
            hear(&mut stream);
            if !early.is_empty() {
                say(&mut stream, early);
            }
            thread::sleep(Duration::from_millis(50));
            say(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n");
            thread::sleep(Duration::from_millis(50));
            say(&mut stream, "done");
        }
    });
    let asking = Asking {
        verb: Verb::Get,
        headers: Vec::new(),
        body: "",
    };
    let framed = asking.framed_with_way(None).unwrap();
    for is_first in [true, false] {
        let sent = Instant::now();
        let answer = send(&url, &framed, &AtomicBool::new(false)).unwrap();
        assert_eq!(Exchanged::parse(&answer).unwrap().body, b"done");
        let told = Exchanged::told(&answer, sent).unwrap();
        assert_eq!(told.line.is_some(), is_first);
        assert_eq!(told.early.is_some(), is_first);
        // The test server has no name that was looked up.
        assert_eq!((told.named, told.packed), (None, None));
        assert_eq!(told.speaks, Some("http/1.1"));
        let (asked, first) = (told.asked.unwrap(), told.first.unwrap());
        let last = told.last.unwrap();
        if let Some((from, safe, to)) = told.line {
            assert!(sent <= from && from <= safe && safe <= to && to <= asked);
        }
        assert!(told
            .early
            .is_none_or(|early| asked <= early && early < first));
        // The server waited before the first word of its answer and after it.
        assert!(first.duration_since(asked) >= Duration::from_millis(40));
        assert!(last.duration_since(first) >= Duration::from_millis(30));
    }
    server.join().unwrap();
}
