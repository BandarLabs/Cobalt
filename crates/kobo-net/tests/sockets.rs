//! Connections that stay open against real servers: what goes over the wire,
//! what comes back, and what a hostile, slow or dying server can make of it.

use kobo_net::sockets::{greet, Greeted, ROOM};
use kobo_net::{trust_owner_root, Asking, Exchange, Exchanged, Reply, SignIn, Sockets, Verb};
use kobo_protocol::sockets::{news, News, Said, MAX_HEARD, MAX_SOCKETS};
use kobo_protocol::TaskError;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Once};
use std::thread;
use std::time::{Duration, Instant};

type Tls = StreamOwned<ServerConnection, TcpStream>;

const PATIENCE: Duration = Duration::from_secs(20);

fn config() -> Arc<ServerConfig> {
    static TRUST: Once = Once::new();
    TRUST.call_once(|| {
        trust_owner_root(include_bytes!("fixtures/localhost-ca.der").to_vec()).unwrap();
    });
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
    Arc::new(config)
}

/// Starts a server that takes `visits` connections and does with each as
/// `script` says, and gives its address.
fn serve<T: Send + 'static>(
    visits: usize,
    script: impl Fn(Tls) -> T + Send + Sync + 'static,
) -> (String, thread::JoinHandle<Vec<T>>) {
    let config = config();
    // Use the same address family as the client. Trying ::1 first against
    // an IPv4-only listener on Windows can outlast a different socket's read.
    let listener = TcpListener::bind(("localhost", 0)).unwrap();
    assert!(listener.local_addr().unwrap().ip().is_loopback());
    let port = listener.local_addr().unwrap().port();
    let script = Arc::new(script);
    let server = thread::spawn(move || {
        let visits: Vec<_> = (0..visits)
            .map(|_| {
                let (socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(PATIENCE)).unwrap();
                socket.set_write_timeout(Some(PATIENCE)).unwrap();
                let tls =
                    StreamOwned::new(ServerConnection::new(Arc::clone(&config)).unwrap(), socket);
                let script = Arc::clone(&script);
                thread::spawn(move || script(tls))
            })
            .collect();
        visits.into_iter().map(|one| one.join().unwrap()).collect()
    });
    (format!("https://localhost:{port}/talk?room=1"), server)
}

fn head(stream: &mut Tls) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    String::from_utf8(head).unwrap()
}

fn say(stream: &mut Tls, bytes: &[u8]) {
    stream.write_all(bytes).unwrap();
    stream.flush().unwrap();
}

/// What the key in a greeting has to be answered with.
fn seal(head: &str) -> String {
    let key = head
        .lines()
        .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
        .unwrap();
    let digest = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    );
    // The same letters as a password is written in, which is tested apart.
    let mut text = String::new();
    for group in digest.as_ref().chunks(3) {
        let mut four = [0; 4];
        four[1..=group.len()].copy_from_slice(group);
        let bits = u32::from_be_bytes(four);
        for at in 0..4 {
            let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            text.push(if at <= group.len() {
                char::from(letters[(bits >> (18 - 6 * at)) as usize & 63])
            } else {
                '='
            });
        }
    }
    text
}

/// Answers a greeting as a good server does, and gives what it was.
fn welcome(stream: &mut Tls, more: &str) -> String {
    let head = head(stream);
    let seal = seal(&head);
    say(
        stream,
        format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Accept: {seal}\r\n{more}\r\n").as_bytes(),
    );
    head
}

fn frame(first: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![first];
    match (u8::try_from(content.len()), u16::try_from(content.len())) {
        (Ok(short @ 0..=125), _) => out.push(short),
        (_, Ok(length)) => {
            out.push(126);
            out.extend(length.to_be_bytes());
        }
        _ => {
            out.push(127);
            out.extend((content.len() as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(content);
    out
}

/// Reads one frame of a client, which has to be masked.
fn hear_frame(stream: &mut Tls) -> std::io::Result<(u8, Vec<u8>)> {
    let mut two = [0; 2];
    stream.read_exact(&mut two)?;
    assert!(two[1] & 0x80 != 0, "a client has to mask what it sends");
    let length = match two[1] & 0x7f {
        126 => {
            let mut length = [0; 2];
            stream.read_exact(&mut length)?;
            usize::from(u16::from_be_bytes(length))
        }
        127 => {
            let mut length = [0; 8];
            stream.read_exact(&mut length)?;
            usize::try_from(u64::from_be_bytes(length)).unwrap()
        }
        short => usize::from(short),
    };
    let mut mask = [0; 4];
    stream.read_exact(&mut mask)?;
    let mut content = vec![0; length];
    stream.read_exact(&mut content)?;
    for (at, byte) in content.iter_mut().enumerate() {
        *byte ^= mask[at % 4];
    }
    Ok((two[0], content))
}

fn greet_with(url: &str, headers: &[(&str, &str)]) -> Result<Greeted, TaskError> {
    let asking = Asking {
        verb: Verb::Get,
        headers: headers.to_vec(),
        body: "",
    };
    greet(url, &Exchange::from(asking), &AtomicBool::new(false))
}

/// Opens a connection and has it looked after.
fn open(sockets: &Sockets, socket: u32, url: &str) {
    let place = sockets.place(socket).unwrap();
    place.keep(greet_with(url, &[]).unwrap().open.expect("open"));
}

type Heard = mpsc::Receiver<Result<Vec<u8>, TaskError>>;

fn reply() -> (Reply, Heard) {
    let (tell, told) = mpsc::channel();
    let reply = Reply::new(move |answer| {
        let _ = tell.send(answer);
    });
    (reply, told)
}

/// Asks for news and waits for them.
fn hear(sockets: &Sockets) -> Vec<(u32, News)> {
    let (reply, told) = reply();
    sockets.hear(reply);
    news(&told.recv_timeout(PATIENCE).unwrap().unwrap()).unwrap()
}

/// Asks for news until a connection has ended.
fn hear_out(sockets: &Sockets) -> Vec<News> {
    let mut all = Vec::new();
    while !matches!(all.last(), Some(News::Closed { .. })) {
        all.extend(hear(sockets).into_iter().map(|(_, one)| one));
    }
    all
}

fn send(sockets: &Sockets, socket: u32, messages: Vec<Said>) -> Heard {
    let (reply, told) = reply();
    sockets.say(socket, messages, reply);
    told
}

fn text(text: &str) -> News {
    News::Text(text.into())
}

fn closed(clean: bool, code: u16, reason: &str) -> News {
    News::Closed {
        clean,
        code,
        reason: reason.into(),
    }
}

#[test]
fn a_greeting_says_who_asks_and_both_sides_talk_until_one_says_goodbye() {
    let (url, server) = serve(1, |mut stream| {
        let head = welcome(
            &mut stream,
            "Sec-WebSocket-Protocol: chat.v2\r\nSet-Cookie: seat=4; Secure\r\nSet-Cookie: b=2\r\n",
        );
        let mut frames = Vec::new();
        for _ in 0..3 {
            frames.push(hear_frame(&mut stream).unwrap());
        }
        // One message in three parts, with a question in between.
        let parts = [
            frame(0x01, b"one "),
            frame(0x89, b"there?"),
            frame(0x00, b"after "),
            frame(0x80, b"another"),
            frame(0x82, &[0, 255]),
        ];
        say(&mut stream, &parts.concat());
        frames.push(hear_frame(&mut stream).unwrap());
        say(&mut stream, &frame(0x88, b"\x0f\xa0enough"));
        frames.push(hear_frame(&mut stream).unwrap());
        (head, frames)
    });
    let headers = [
        ("Origin", "https://localhost"),
        ("Cookie", "session=1"),
        ("Sec-WebSocket-Protocol", "chat.v1, chat.v2"),
        ("User-Agent", "Browse"),
    ];
    let greeted = greet_with(&url, &headers).unwrap();
    let answer = Exchanged::parse(&greeted.answer).unwrap();
    assert_eq!((answer.status, answer.address), (101, url.as_str()));
    assert_eq!(answer.all("set-cookie").count(), 2);
    assert_eq!(
        answer.header("sec-websocket-protocol"),
        Some(&b"chat.v2"[..])
    );
    assert_eq!(answer.body, b"");

    let sockets = Sockets::default();
    sockets.place(9).unwrap().keep(greeted.open.unwrap());
    let long = "x".repeat(70_000);
    let left = send(
        &sockets,
        9,
        vec![
            Said::Text("hello".into()),
            Said::Bytes(vec![1, 2, 3]),
            Said::Text(long.clone()),
        ],
    );
    assert_eq!(left.recv_timeout(PATIENCE).unwrap(), Ok(Vec::new()));
    let all = hear_out(&sockets);
    assert!(
        all == [
            text("one after another"),
            News::Bytes(vec![0, 255]),
            closed(true, 4000, "enough")
        ],
        "{all:?}"
    );
    assert_eq!(sockets.count(), 0);

    let (head, frames) = server.join().unwrap().remove(0);
    let port = url.split([':', '/']).nth(4).unwrap();
    let key = head.split("Sec-WebSocket-Key: ").nth(1).unwrap();
    let key = key.split_once("\r\n").unwrap().0;
    assert_eq!(
        head,
        format!("GET /talk?room=1 HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Extensions: permessage-deflate; client_max_window_bits\r\nOrigin: https://localhost\r\nCookie: session=1\r\nSec-WebSocket-Protocol: chat.v1, chat.v2\r\nUser-Agent: Browse\r\n\r\n")
    );
    let wanted = [
        (0x81, b"hello".to_vec()),
        (0x82, vec![1, 2, 3]),
        (0x81, long.into_bytes()),
        (0x8a, b"there?".to_vec()),
        (0x88, b"\x0f\xa0".to_vec()),
    ];
    assert!(frames == wanted);
}

#[test]
fn a_server_that_agrees_to_something_else_is_not_talked_to() {
    for (answer, why) in [
        ("HTTP/1.1 101 Sure\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n", "no seal"),
        ("HTTP/1.1 101 Sure\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: AAAA\r\n\r\n", "another seal"),
        ("HTTP/1.1 101 Sure\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: SEAL\r\n\r\n", "no upgrade"),
        ("HTTP/1.1 101 Sure\r\nUpgrade: h2c\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: SEAL\r\n\r\n", "another upgrade"),
        ("HTTP/1.1 101 Sure\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: SEAL\r\n\r\n", "no connection"),
        ("HTTP/1.1 101 Sure\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: SEAL\r\nSec-WebSocket-Protocol: other\r\n\r\n", "a way nobody offered"),
        ("HTTP/1.1 101 Sure\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: SEAL\r\nSec-WebSocket-Extensions: x-shout\r\n\r\n", "an extension nobody offered"),
        ("HTTP/1.1 101 Sure\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: SEAL\r\nSec-WebSocket-Extensions: permessage-deflate; odd=1\r\n\r\n", "a word nobody knows"),
        ("ICY 200 OK\r\n\r\n", "no HTTP"),
        ("\0\x01\x02\x03\r\n\r\n", "noise"),
        ("HTTP/1.1 101 Sure\r\nUpgra", "half an answer"),
        ("", "nothing"),
    ] {
        let (url, server) = serve(1, move |mut stream| {
            let head = head(&mut stream);
            say(&mut stream, answer.replace("SEAL", &seal(&head)).as_bytes());
            stream.conn.send_close_notify();
            let _ = stream.flush();
        });
        let greeted = greet_with(&url, &[("Sec-WebSocket-Protocol", "chat")]);
        assert_eq!(greeted.err(), Some(TaskError::Unreachable), "{why}");
        server.join().unwrap();
    }
    // More of a head than anything here reads.
    let (url, server) = serve(1, |mut stream| {
        head(&mut stream);
        let line = format!("X-Long: {}\r\n", "x".repeat(1000));
        let _ = stream.write_all(b"HTTP/1.1 101 Sure\r\n");
        let _ = stream.write_all(line.repeat(60).as_bytes());
        let _ = stream.flush();
    });
    assert_eq!(greet_with(&url, &[]).err(), Some(TaskError::Unreachable));
    server.join().unwrap();
}

#[test]
fn an_answer_that_is_no_welcome_comes_back_with_its_cookies_and_is_not_followed() {
    for (status, more) in [
        ("302 Found", "Location: https://elsewhere.example/\r\n"),
        (
            "401 Unauthorized",
            "WWW-Authenticate: Basic realm=\"x\"\r\n",
        ),
        ("200 OK", ""),
        ("503 Busy", ""),
    ] {
        let (url, server) = serve(1, move |mut stream| {
            head(&mut stream);
            say(
                &mut stream,
                format!("HTTP/1.1 103 Early\r\nLink: </x>\r\n\r\nHTTP/1.1 {status}\r\n{more}Set-Cookie: a=1\r\nContent-Length: 4\r\n\r\nbody").as_bytes(),
            );
        });
        let greeted = greet_with(&url, &[]).unwrap();
        assert!(greeted.open.is_none());
        let answer = Exchanged::parse(&greeted.answer).unwrap();
        assert!(status.starts_with(&answer.status.to_string()));
        assert_eq!(answer.header("set-cookie"), Some(&b"a=1"[..]));
        server.join().unwrap();
    }
}

#[test]
fn what_may_not_be_asked_is_refused_before_anybody_is_called() {
    for name in [
        "Sec-WebSocket-Key",
        "sec-websocket-version",
        "Sec-WebSocket-Extensions",
        "Sec-WebSocket-Accept",
    ] {
        let refused = greet_with("https://localhost:1/", &[(name, "x")]);
        assert_eq!(refused.err(), Some(TaskError::Denied), "{name}");
    }
    for url in [
        "http://localhost:1/",
        "wss://localhost:1/",
        "ws://a.example/",
    ] {
        assert!(greet_with(url, &[]).is_err(), "{url}");
    }
    let asking = |verb| Asking {
        verb,
        headers: Vec::new(),
        body: "",
    };
    let never = AtomicBool::new(false);
    let post = greet("https://localhost:1/", &asking(Verb::Post).into(), &never);
    assert_eq!(post.err(), Some(TaskError::Denied));
    // Typed for one site, and sent to another.
    let signed = asking(Verb::Get)
        .framed_as(&SignIn::basic("https://localhost:2/", "a", "b").unwrap())
        .unwrap();
    let sent = greet(
        "https://localhost:1/",
        &Exchange::parse(&signed).unwrap(),
        &never,
    );
    assert_eq!(sent.err(), Some(TaskError::Denied));
}

#[test]
fn a_server_that_says_nothing_can_be_left_at_any_time() {
    let (url, server) = serve(1, |mut stream| {
        head(&mut stream);
        // Until the other side goes.
        let _ = stream.read(&mut [0]);
    });
    let cancel = Arc::new(AtomicBool::new(false));
    let later = Arc::clone(&cancel);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        later.store(true, Ordering::SeqCst);
    });
    let began = Instant::now();
    let asking = Asking {
        verb: Verb::Get,
        headers: Vec::new(),
        body: "",
    };
    let left = greet(&url, &Exchange::from(asking), &cancel);
    assert_eq!(left.err(), Some(TaskError::TimedOut));
    assert!(began.elapsed() < Duration::from_secs(3));
    server.join().unwrap();
}

#[test]
fn an_application_that_does_not_ask_makes_the_server_wait() {
    const MESSAGES: usize = 200;
    const LENGTH: usize = 64 * 1024;
    let sent = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&sent);
    let (url, server) = serve(1, move |mut stream| {
        welcome(&mut stream, "");
        for number in 0..MESSAGES {
            let mut content = vec![0; LENGTH];
            content[..8].copy_from_slice(&(number as u64).to_be_bytes());
            say(&mut stream, &frame(0x82, &content));
            counted.fetch_add(1, Ordering::SeqCst);
        }
        say(&mut stream, &frame(0x88, b""));
        let _ = hear_frame(&mut stream);
    });
    let sockets = Sockets::default();
    open(&sockets, 1, &url);
    // TCP can still accept a write after the application queue fills.
    // Wait for a full second without progress, within the server's timeout.
    let began = Instant::now();
    loop {
        let before = sent.load(Ordering::SeqCst);
        assert!(before < MESSAGES, "all of it was taken");
        assert!(began.elapsed() < PATIENCE / 2, "still sending at {before}");
        thread::sleep(Duration::from_secs(1));
        if before >= ROOM / LENGTH && sent.load(Ordering::SeqCst) == before {
            break;
        }
    }

    let mut number = 0;
    loop {
        let all = hear(&sockets);
        let bytes: usize = all
            .iter()
            .map(|(_, one)| match one {
                News::Bytes(bytes) => bytes.len(),
                _ => 0,
            })
            .sum();
        assert!(bytes < ROOM + LENGTH + 1, "{bytes}");
        for (_, one) in &all {
            match one {
                News::Bytes(bytes) => {
                    assert_eq!(bytes[..8], (number as u64).to_be_bytes());
                    number += 1;
                }
                News::Closed { clean, code, .. } => {
                    assert_eq!((*clean, *code, number), (true, 1005, MESSAGES));
                    server.join().unwrap();
                    return;
                }
                News::Text(_) => panic!("nobody sent text"),
            }
        }
    }
}

#[test]
fn a_message_that_is_too_long_or_makes_no_sense_ends_its_connection() {
    let too_long = {
        let mut out = vec![0x82, 127];
        out.extend((MAX_HEARD as u64 + 1).to_be_bytes());
        out
    };
    for (what, code) in [
        (too_long, 1009_u16),
        (frame(0x83, b"odd"), 1002),
        (frame(0x81, &[0xff]), 1007),
    ] {
        let (url, server) = serve(1, move |mut stream| {
            welcome(&mut stream, "");
            say(&mut stream, &[frame(0x81, b"first"), what.clone()].concat());
            hear_frame(&mut stream).unwrap()
        });
        let sockets = Sockets::default();
        open(&sockets, 1, &url);
        let all = hear_out(&sockets);
        assert!(all == [text("first"), closed(false, 1006, "")], "{all:?}");
        let (first, content) = server.join().unwrap().remove(0);
        assert_eq!((first, content), (0x88, code.to_be_bytes().to_vec()));
    }
}

#[test]
fn what_a_server_has_compressed_is_unpacked() {
    let (url, server) = serve(1, |mut stream| {
        welcome(
            &mut stream,
            "Sec-WebSocket-Extensions: permessage-deflate; server_max_window_bits=12\r\n",
        );
        // The example of RFC 7692, and the same again as a reference to it.
        let hello = [0xf2, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00];
        let again = [0xf2, 0x00, 0x11, 0x00, 0x00];
        let all = [frame(0xc1, &hello), frame(0xc1, &again), frame(0x88, b"")];
        say(&mut stream, &all.concat());
        let _ = hear_frame(&mut stream);
    });
    let sockets = Sockets::default();
    open(&sockets, 1, &url);
    assert!(hear_out(&sockets) == [text("Hello"), text("Hello"), closed(true, 1005, "")]);
    server.join().unwrap();
}

#[test]
fn everything_closes_at_once_when_it_has_to_and_the_application_hears_of_it() {
    let (url, server) = serve(3, |mut stream| {
        welcome(&mut stream, "");
        let last = hear_frame(&mut stream).unwrap();
        // Nothing more comes, and the connection ends.
        (last, stream.read(&mut [0]).unwrap_or(0))
    });
    let sockets = Sockets::default();
    for socket in [4, 5, 6] {
        open(&sockets, socket, &url);
    }
    // One that is still being opened is not open afterwards either.
    let place = sockets.place(7).unwrap();
    let (waiting, told) = reply();
    sockets.hear(waiting);
    assert!(told.recv_timeout(Duration::from_millis(300)).is_err());
    let began = Instant::now();
    sockets.close_all();
    let all = news(&told.recv_timeout(PATIENCE).unwrap().unwrap()).unwrap();
    assert!(all == [4, 5, 6].map(|socket| (socket, closed(false, 1006, ""))));
    assert_eq!(sockets.count(), 0);
    drop(place);
    for (last, more) in server.join().unwrap() {
        assert_eq!(last, (0x88, 1001_u16.to_be_bytes().to_vec()));
        assert_eq!(more, 0);
    }
    assert!(began.elapsed() < Duration::from_secs(3));
    // Nobody is there to hear from, which is said rather than waited for.
    assert!(hear(&sockets).is_empty());
    let late = send(&sockets, 4, vec![Said::Text("late".into())]);
    assert_eq!(late.recv().unwrap(), Err(TaskError::NotFound));
}

#[test]
fn one_that_opens_while_everything_closes_is_closed_as_well() {
    let (url, server) = serve(1, |mut stream| {
        welcome(&mut stream, "");
        stream.read(&mut [0]).unwrap_or(0)
    });
    let sockets = Sockets::default();
    let place = sockets.place(1).unwrap();
    let open = greet_with(&url, &[]).unwrap().open.unwrap();
    sockets.close_all();
    place.keep(open);
    assert!(hear(&sockets) == [(1, closed(false, 1006, ""))]);
    assert_eq!(server.join().unwrap(), [0]);
}

#[test]
fn there_are_only_so_many_and_each_has_its_own_name() {
    let sockets = Sockets::default();
    let places: Vec<_> = (0..MAX_SOCKETS)
        .map(|at| sockets.place(u32::try_from(at).unwrap()).unwrap())
        .collect();
    assert_eq!(sockets.place(99).err(), Some(TaskError::Denied));
    drop(places);
    assert_eq!(sockets.count(), 0);
    let _one = sockets.place(1).unwrap();
    assert_eq!(sockets.place(1).err(), Some(TaskError::Denied));
    assert!(sockets.place(2).is_ok());
}

#[test]
fn what_is_said_is_answered_when_it_has_left_and_not_before() {
    let (go, wait) = mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    let (url, server) = serve(1, move |mut stream| {
        welcome(&mut stream, "");
        wait.lock().unwrap().recv().unwrap();
        let mut length = 0;
        while let Ok((_, content)) = hear_frame(&mut stream) {
            length += content.len();
        }
        length
    });
    let sockets = Sockets::default();
    open(&sockets, 1, &url);
    // More than the systems at both ends keep for a connection.
    let mut left = 0;
    let stuck = loop {
        let told = send(&sockets, 1, vec![Said::Bytes(vec![7; 256 * 1024])]);
        match told.recv_timeout(Duration::from_secs(1)) {
            Ok(answer) => {
                assert_eq!(answer, Ok(Vec::new()));
                left += 1;
            }
            Err(_) => break told,
        }
        assert!(left < 200, "a server that does not read was sent it all");
    };
    // Another lot has to wait for this one.
    let early = send(&sockets, 1, vec![Said::Text("early".into())]);
    assert_eq!(
        early.recv_timeout(PATIENCE).unwrap(),
        Err(TaskError::Denied)
    );
    go.send(()).unwrap();
    assert_eq!(stuck.recv_timeout(PATIENCE).unwrap(), Ok(Vec::new()));
    let end = Said::Close {
        code: Some(3000),
        reason: "done".into(),
    };
    send(&sockets, 1, vec![end]).recv().unwrap().unwrap();
    // The server hangs up without a word, which is not a clean end.
    drop(sockets);
    let heard = server.join().unwrap()[0];
    assert_eq!(heard, (left + 1) * 256 * 1024 + 6);
}

#[test]
fn an_application_may_say_goodbye_first() {
    let (url, server) = serve(2, |mut stream| {
        welcome(&mut stream, "");
        let last = hear_frame(&mut stream).unwrap();
        if last.1 == b"\x03\xe8bye" {
            // What was already on its way is not wanted any more.
            say(&mut stream, &frame(0x81, b"too late"));
            say(&mut stream, &frame(0x88, b"\x03\xe8so long"));
        }
        // The other one says nothing, and is not waited for without end.
        let _ = stream.read(&mut [0]);
    });
    let sockets = Sockets::default();
    let bye = |code, reason: &str| {
        vec![
            Said::Close {
                code,
                reason: reason.into(),
            },
            Said::Text("after the end".into()),
        ]
    };
    open(&sockets, 1, &url);
    send(&sockets, 1, bye(Some(1000), "bye"))
        .recv()
        .unwrap()
        .unwrap();
    assert!(hear_out(&sockets) == [closed(true, 1000, "so long")]);
    open(&sockets, 2, &url);
    let began = Instant::now();
    send(&sockets, 2, bye(None, "")).recv().unwrap().unwrap();
    assert!(hear_out(&sockets) == [closed(false, 1006, "")]);
    let took = began.elapsed();
    assert!(took > Duration::from_secs(4) && took < Duration::from_secs(8));
    server.join().unwrap();
}

#[test]
fn a_server_that_dies_or_talks_nonsense_ends_its_own_connection_only() {
    let (steady, steadies) = serve(1, |mut stream| {
        welcome(&mut stream, "");
        while let Ok((0x81, content)) = hear_frame(&mut stream) {
            say(&mut stream, &frame(0x81, &content));
        }
    });
    let sockets = Sockets::default();
    open(&sockets, 1000, &steady);
    for round in 0..40_u32 {
        let (url, server) = serve(1, move |mut stream| {
            welcome(
                &mut stream,
                "Sec-WebSocket-Extensions: permessage-deflate\r\n",
            );
            let mut seed = round.wrapping_mul(2_654_435_761) | 1;
            let noise: Vec<u8> = (0..round * 7)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    u8::try_from(seed & 0xff).unwrap()
                })
                .collect();
            let _ = stream.write_all(&noise);
            if round % 2 == 0 {
                stream.conn.send_close_notify();
            }
            let _ = stream.flush();
        });
        open(&sockets, round, &url);
        let ended = loop {
            let all = hear(&sockets);
            if let Some((socket, News::Closed { clean, .. })) = all.last() {
                break (*socket, *clean);
            }
        };
        assert_eq!(ended, (round, false));
        server.join().unwrap();
    }
    send(&sockets, 1000, vec![Said::Text("still here".into())])
        .recv()
        .unwrap()
        .unwrap();
    assert!(hear(&sockets) == [(1000, text("still here"))]);
    drop(sockets);
    steadies.join().unwrap();
}
