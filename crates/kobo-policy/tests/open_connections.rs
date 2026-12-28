//! Tasks that are about a connection which stays open, or that bring a body in
//! pieces, from an application's side to a real server and back.

use kobo_net::{Asking, Exchanged, SignIn, Verb};
use kobo_policy::{Capability, TaskRunner};
use kobo_protocol::packed::pack;
use kobo_protocol::sockets::{news, said, News, Said, SOCKET_ADDRESS, SOCKET_HEADER};
use kobo_protocol::{
    Credential, Header, Task, TaskError, TaskId, TaskOutcome, BODY_HEADER, EXCHANGE_HEADER,
    MAX_PIECE, PIECE_HEADER,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Once};
use std::thread;
use std::time::Duration;

type Tls = StreamOwned<ServerConnection, TcpStream>;

const PATIENCE: Duration = Duration::from_secs(20);

/// Starts a server for `visits` connections, and gives its address.
fn serve<T: Send + 'static>(
    visits: usize,
    script: impl Fn(Tls) -> T + Send + 'static,
) -> (String, thread::JoinHandle<Vec<T>>) {
    static TRUST: Once = Once::new();
    TRUST.call_once(|| {
        let root = include_bytes!("../../kobo-net/tests/fixtures/localhost-ca.der");
        kobo_net::trust_owner_root(root.to_vec()).unwrap();
    });
    let config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(
                    include_bytes!("../../kobo-net/tests/fixtures/localhost-cert.der").to_vec(),
                )],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                    include_bytes!("../../kobo-net/tests/fixtures/localhost-key.der").to_vec(),
                )),
            )
            .unwrap();
    let config = Arc::new(config);
    // Use the same address family as the client. Trying ::1 first against
    // an IPv4-only listener on Windows can outlast a different socket's read.
    let listener = TcpListener::bind(("localhost", 0)).unwrap();
    assert!(listener.local_addr().unwrap().ip().is_loopback());
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        (0..visits)
            .map(|_| {
                let (socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(PATIENCE)).unwrap();
                let session = ServerConnection::new(Arc::clone(&config)).unwrap();
                script(StreamOwned::new(session, socket))
            })
            .collect()
    });
    (format!("https://localhost:{port}/"), server)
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

/// Answers a greeting, and gives what it was.
fn welcome(stream: &mut Tls) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let head = head(stream);
    let key = head.split("Sec-WebSocket-Key: ").nth(1).unwrap();
    let key = key.split_once("\r\n").unwrap().0;
    let digest = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    );
    // Twenty bytes, which leaves two in the last group.
    let mut seal = String::new();
    for group in digest.as_ref().chunks(3) {
        let mut four = [0; 4];
        four[1..=group.len()].copy_from_slice(group);
        let bits = u32::from_be_bytes(four);
        for at in 0..=group.len() {
            seal.push(char::from(LETTERS[(bits >> (18 - 6 * at)) as usize & 63]));
        }
    }
    say(
        stream,
        format!("HTTP/1.1 101 Yes\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {seal}=\r\n\r\n").as_bytes(),
    );
    head
}

/// Reads one short masked frame.
fn hear(stream: &mut Tls) -> Option<(u8, Vec<u8>)> {
    let mut front = [0; 6];
    stream.read_exact(&mut front).ok()?;
    let mut content = vec![0; usize::from(front[1] & 0x7f)];
    stream.read_exact(&mut content).ok()?;
    for (at, byte) in content.iter_mut().enumerate() {
        *byte ^= front[2 + at % 4];
    }
    Some((front[0], content))
}

fn runner(name: &str) -> TaskRunner {
    TaskRunner::simulated(".")
        .with_capabilities([Capability::Network])
        .with_post(Arc::new(kobo_net::post_controlled))
        .with_exchanges(Arc::new(kobo_net::exchange_framed))
        .with_sockets(Arc::new(kobo_net::sockets::greet))
        .for_app(name)
}

fn asking(verb: Verb) -> Asking<'static> {
    Asking {
        verb,
        headers: vec![("Origin", "https://localhost")],
        body: "",
    }
}

fn post(url: &str, body: String, headers: &[(&str, &str)]) -> Task {
    Task::Post {
        url: url.into(),
        body,
        content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
        credential: None,
        headers: headers
            .iter()
            .map(|(name, value)| Header::new(*name, *value))
            .collect(),
        max_bytes: 64 * 1024,
    }
}

fn open(url: &str) -> Task {
    let framed = asking(Verb::Get).framed().unwrap();
    post(url, framed, &[(SOCKET_HEADER, "open")])
}

fn say_to(socket: u32, messages: &[Said]) -> Task {
    let to = format!("say {socket}");
    post(SOCKET_ADDRESS, said(messages), &[(SOCKET_HEADER, &to)])
}

fn listen() -> Task {
    post(SOCKET_ADDRESS, String::new(), &[(SOCKET_HEADER, "hear")])
}

/// Submits a task and waits for its end. Nothing else may end before it.
#[track_caller]
fn finish(runner: &mut TaskRunner, task: u32, work: Task) -> TaskOutcome {
    runner.submit(TaskId(task), work).unwrap();
    let finished = runner.wait(PATIENCE).expect("an end");
    assert_eq!(finished.task, TaskId(task));
    finished.outcome
}

fn heard(outcome: TaskOutcome) -> Vec<(u32, News)> {
    match outcome {
        TaskOutcome::Completed(bytes) => news(&bytes).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn lost(socket: u32) -> (u32, News) {
    let news = News::Closed {
        clean: false,
        code: 1006,
        reason: String::new(),
    };
    (socket, news)
}

const DENIED: TaskOutcome = TaskOutcome::Failed(TaskError::Denied);
const GONE: TaskOutcome = TaskOutcome::Failed(TaskError::NotFound);

#[test]
fn an_application_opens_talks_listens_and_is_told_when_it_is_put_away() {
    let (url, server) = serve(2, |mut stream| {
        welcome(&mut stream);
        say(&mut stream, b"\x81\x05hello");
        let mut all = Vec::new();
        while let Some(frame) = hear(&mut stream) {
            all.push(frame);
        }
        all
    });
    let mut runner = runner("rss");
    for round in 0..2_u32 {
        let socket = round * 10 + 1;
        let TaskOutcome::Completed(answer) = finish(&mut runner, socket, open(&url)) else {
            panic!("not opened");
        };
        assert_eq!(Exchanged::parse(&answer).unwrap().status, 101);
        let first = heard(finish(&mut runner, socket + 1, listen()));
        assert!(first == [(socket, News::Text("hello".into()))]);
        let sent = say_to(socket, &[Said::Text("a".into()), Said::Bytes(vec![0])]);
        assert_eq!(
            finish(&mut runner, socket + 2, sent),
            TaskOutcome::Completed(Vec::new())
        );
        // It listens, which keeps nobody from anything.
        runner.submit(TaskId(socket + 3), listen()).unwrap();
        assert!(runner.wait(Duration::from_millis(200)).is_none());
        assert_eq!(runner.in_flight(), 0);
        if round == 0 {
            runner.put_away(true);
        } else {
            runner.pause();
        }
        let last = runner.wait(PATIENCE).unwrap();
        assert!(last.is_beside);
        assert!(heard(last.outcome) == [lost(socket)]);
        let late = say_to(socket, &[Said::Text("late".into())]);
        assert_eq!(finish(&mut runner, socket + 4, late), GONE);
        assert!(heard(finish(&mut runner, socket + 5, listen())).is_empty());
        // Until it is in front again it opens none either.
        let again = finish(&mut runner, socket + 6, open(&url));
        assert_eq!(again, TaskOutcome::Cancelled);
        runner.put_away(false);
    }
    assert!(runner.is_quiescent());
    for all in server.join().unwrap() {
        let wanted = [
            (0x81, b"a".to_vec()),
            (0x82, vec![0]),
            (0x88, b"\x03\xe9".to_vec()),
        ];
        assert_eq!(all, wanted);
    }
}

#[test]
fn what_came_after_an_application_stopped_listening_is_told_the_next_time() {
    let (url, server) = serve(1, |mut stream| {
        welcome(&mut stream);
        hear(&mut stream);
        say(&mut stream, b"\x81\x04late");
        hear(&mut stream)
    });
    let mut runner = runner("rss");
    finish(&mut runner, 1, open(&url));
    runner.submit(TaskId(2), listen()).unwrap();
    runner.cancel(TaskId(2));
    let stopped = runner.wait(PATIENCE).unwrap();
    assert_eq!(
        (stopped.task, stopped.outcome),
        (TaskId(2), TaskOutcome::Cancelled)
    );
    finish(&mut runner, 3, say_to(1, &[Said::Text("now".into())]));
    thread::sleep(Duration::from_millis(300));
    let all = heard(finish(&mut runner, 4, listen()));
    assert!(all == [(1, News::Text("late".into()))]);
    // The end of the application is the end of its connections.
    drop(runner);
    assert_eq!(server.join().unwrap(), [Some((0x88, b"\x03\xe9".to_vec()))]);
}

#[test]
fn losing_the_network_ends_every_connection() {
    let (url, server) = serve(1, |mut stream| {
        welcome(&mut stream);
        hear(&mut stream);
    });
    let mut runner = runner("rss");
    finish(&mut runner, 1, open(&url));
    let sent = say_to(1, &[Said::Text("a".into())]);
    let fault = Some(TaskError::Offline);
    runner.submit_with_fault(TaskId(2), sent, fault).unwrap();
    assert_eq!(runner.wait(PATIENCE).unwrap().outcome, GONE);
    assert!(heard(finish(&mut runner, 3, listen())) == [lost(1)]);
    runner
        .submit_with_fault(TaskId(4), open(&url), fault)
        .unwrap();
    assert_eq!(
        runner.wait(PATIENCE).unwrap().outcome,
        TaskOutcome::Failed(TaskError::Offline)
    );
    server.join().unwrap();
}

#[test]
fn only_so_many_are_open_and_each_place_is_free_again() {
    let mut runner = runner("rss");
    // Close after reading the greeting. Each open must fail and release
    // its place, even on hosts that take a long time to reject a TCP dial.
    let (closed, refusing) = serve(20, |mut stream| {
        head(&mut stream);
    });
    for task in 0..20 {
        let ended = finish(&mut runner, task, open(&closed));
        assert_eq!(ended, TaskOutcome::Failed(TaskError::Unreachable));
    }
    refusing.join().unwrap();
    let (url, server) = serve(6, |mut stream| {
        welcome(&mut stream);
        stream
    });
    for task in 0..6 {
        assert!(matches!(
            finish(&mut runner, task, open(&url)),
            TaskOutcome::Completed(_)
        ));
    }
    assert_eq!(finish(&mut runner, 6, open(&url)), DENIED);
    drop(server.join().unwrap());
    let mut ended = 0;
    while ended < 6 {
        ended += heard(finish(&mut runner, 7, listen())).len();
    }
}

#[test]
fn a_task_that_is_almost_about_a_connection_is_refused() {
    let framed = asking(Verb::Get).framed().unwrap();
    let elsewhere = "https://example.invalid/";
    let one = |headers| post(SOCKET_ADDRESS, String::new(), headers);
    let mut refused = vec![
        one(&[(SOCKET_HEADER, "listen")]),
        one(&[(SOCKET_HEADER, "say")]),
        one(&[(SOCKET_HEADER, "say x")]),
        one(&[(SOCKET_HEADER, "say +1")]),
        one(&[(SOCKET_HEADER, "say 99999999999")]),
        one(&[(SOCKET_HEADER, "hear"), (SOCKET_HEADER, "hear")]),
        one(&[(SOCKET_HEADER, "hear"), ("Cookie", "a=1")]),
        one(&[(PIECE_HEADER, "")]),
        one(&[(PIECE_HEADER, "1"), (EXCHANGE_HEADER, "framed")]),
        post(elsewhere, String::new(), &[(SOCKET_HEADER, "hear")]),
        post(elsewhere, String::new(), &[(PIECE_HEADER, "1")]),
        post(SOCKET_ADDRESS, "text".into(), &[(SOCKET_HEADER, "hear")]),
        // No request, one that is no greeting, and one with a header that is
        // the runtime's.
        post(elsewhere, String::new(), &[(SOCKET_HEADER, "open")]),
        post(
            "https://localhost:1/",
            asking(Verb::Post).framed().unwrap(),
            &[(SOCKET_HEADER, "open")],
        ),
        post(
            "https://localhost:1/",
            "\0Cobalt-Request GET\nRange: 1\n\n".into(),
            &[(SOCKET_HEADER, "open")],
        ),
        // Nothing said, something that cannot be read, and too much of it.
        one(&[(SOCKET_HEADER, "say 1")]),
        post(SOCKET_ADDRESS, "?".into(), &[(SOCKET_HEADER, "say 1")]),
        say_to(1, &[Said::Bytes(vec![0; 256 * 1024 + 1])]),
        post(SOCKET_ADDRESS, "\u{fc}".into(), &[(PIECE_HEADER, "1")]),
        // How a body comes says nothing without a framed request.
        post(elsewhere, String::new(), &[(BODY_HEADER, "packed")]),
        post(elsewhere, String::new(), &[(BODY_HEADER, "9")]),
    ];
    for value in ["", "0", "-1", "16777217", "Packed"] {
        let post_of = asking(Verb::Post).framed().unwrap();
        refused.push(post(
            elsewhere,
            post_of,
            &[(EXCHANGE_HEADER, "framed"), (BODY_HEADER, value)],
        ));
    }
    // A body where none may be, and one beside another.
    let with_packed = [(EXCHANGE_HEADER, "framed"), (BODY_HEADER, "packed")];
    refused.push(post(
        elsewhere,
        framed.clone() + &pack(b"body"),
        &with_packed,
    ));
    let text = Asking {
        body: "text",
        ..asking(Verb::Post)
    };
    refused.push(post(
        elsewhere,
        text.framed().unwrap(),
        &[(EXCHANGE_HEADER, "framed"), (BODY_HEADER, "9")],
    ));
    let mut named = open(elsewhere);
    if let Task::Post { credential, .. } = &mut named {
        *credential = Some(Credential::bearer("key"));
    }
    refused.push(named);
    let mut runner = runner("rss");
    for (at, work) in refused.into_iter().enumerate() {
        assert_eq!(finish(&mut runner, 1, work), DENIED, "case {at}");
    }
    // An address that is not `https` is no address at all here.
    assert_eq!(finish(&mut runner, 1, open("http://localhost:1/")), GONE);
    // Without the network there is nothing to connect to.
    let mut without = TaskRunner::simulated(".").for_app("rss");
    assert_eq!(finish(&mut without, 1, open(elsewhere)), DENIED);
}

/// Answers with what it was sent.
fn echo(mut stream: Tls) -> String {
    let head = head(&mut stream);
    let length: usize = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    let sum: u64 = body.iter().map(|byte| u64::from(*byte)).sum();
    let answer = format!("{length} {sum}");
    say(
        &mut stream,
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        )
        .as_bytes(),
    );
    head
}

fn body_of(outcome: TaskOutcome) -> String {
    let TaskOutcome::Completed(answer) = outcome else {
        panic!("{outcome:?}")
    };
    String::from_utf8(Exchanged::parse(&answer).unwrap().body.to_vec()).unwrap()
}

#[test]
fn a_body_travels_packed_or_in_pieces_and_arrives_whole() {
    let (url, server) = serve(2, echo);
    let mut runner = runner("rss");
    let framed = asking(Verb::Put).framed().unwrap();
    let bytes: Vec<u8> = (0..=255).collect();
    let short = post(
        &url,
        framed.clone() + &pack(&bytes),
        &[(EXCHANGE_HEADER, "framed"), (BODY_HEADER, "packed")],
    );
    assert_eq!(body_of(finish(&mut runner, 1, short)), "256 32640");

    let long = vec![3; MAX_PIECE * 9 + 5];
    let length = long.len().to_string();
    let work = post(
        &url,
        framed,
        &[(EXCHANGE_HEADER, "framed"), (BODY_HEADER, &length)],
    );
    assert!(!kobo_policy::tasks::may_repeat(&work));
    runner.submit(TaskId(2), work).unwrap();
    let bring = |piece: &[u8]| post(SOCKET_ADDRESS, pack(piece), &[(PIECE_HEADER, "2")]);
    for (at, piece) in long.chunks(MAX_PIECE).enumerate() {
        let task = 100 + u32::try_from(at).unwrap();
        assert_eq!(
            finish(&mut runner, task, bring(piece)),
            TaskOutcome::Completed(Vec::new())
        );
    }
    let ended = runner.wait(PATIENCE).unwrap();
    assert_eq!((ended.task, ended.is_beside), (TaskId(2), false));
    assert_eq!(
        body_of(ended.outcome),
        format!("{length} {}", long.len() * 3)
    );
    // Nobody waits for more of it.
    assert_eq!(finish(&mut runner, 3, bring(b"more")), GONE);
    server.join().unwrap();
}

#[test]
fn a_request_that_ends_early_takes_its_pieces_with_it() {
    let (ready, arrived) = std::sync::mpsc::channel();
    let (url, server) = serve(1, move |mut stream| {
        head(&mut stream);
        ready.send(()).unwrap();
        stream.read(&mut [0]).unwrap_or(0)
    });
    let mut runner = runner("rss");
    let work = post(
        &url,
        asking(Verb::Post).framed().unwrap(),
        &[(EXCHANGE_HEADER, "framed"), (BODY_HEADER, "9000000")],
    );
    runner.submit(TaskId(1), work).unwrap();
    // Cancelling before connect leaves the server in accept forever.
    arrived
        .recv_timeout(PATIENCE)
        .expect("the request reached the server");
    runner.cancel(TaskId(1));
    assert_eq!(
        runner.wait(PATIENCE).unwrap().outcome,
        TaskOutcome::Cancelled
    );
    let piece = post(SOCKET_ADDRESS, pack(b"late"), &[(PIECE_HEADER, "1")]);
    assert_eq!(finish(&mut runner, 2, piece), GONE);
    assert_eq!(server.join().unwrap(), [0]);
}

#[test]
fn only_the_browser_sends_what_was_typed_and_only_to_the_site_it_is_for() {
    let (url, server) = serve(2, |stream| {
        let mut stream = stream;
        let head = welcome_or_echo(&mut stream);
        head.contains("\r\nAuthorization: Basic YWRhOnB3\r\n")
    });
    let sign_in = SignIn::basic(&url, "ada", "pw").unwrap();
    let framed = asking(Verb::Get).framed_as(&sign_in).unwrap();
    let ask = |url: &str| post(url, framed.clone(), &[(EXCHANGE_HEADER, "framed")]);
    let greet = |url: &str| post(url, framed.clone(), &[(SOCKET_HEADER, "open")]);
    let mut other = runner("rss");
    let mut browser = runner(kobo_protocol::WEB_BROWSER);
    for work in [ask(&url), greet(&url)] {
        assert_eq!(finish(&mut other, 1, work), DENIED);
    }
    for work in [ask("https://localhost/"), greet("https://localhost/")] {
        assert_eq!(finish(&mut browser, 1, work), DENIED);
    }
    for work in [ask(&url), greet(&url)] {
        assert!(matches!(
            finish(&mut browser, 1, work),
            TaskOutcome::Completed(_)
        ));
    }
    assert_eq!(server.join().unwrap(), [true, true]);
}

/// Answers whichever of the two it is asked.
fn welcome_or_echo(stream: &mut Tls) -> String {
    let head = head(stream);
    say(
        stream,
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    head
}
