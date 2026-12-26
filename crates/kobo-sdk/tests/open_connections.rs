//! An application, the runtime's task runner and a real server together: a
//! conversation over an open connection, a long upload and a sign-in, each as
//! an application would write it.

use kobo_policy::{Capability, TaskRunner};
use kobo_sdk::{
    ActionId, AppRunner, Asking, Command, Context, Exchanged, Header, KoboApp, Offers, SignIn,
    SocketId, SocketMessage, SocketNews, Task, TaskId, TaskOutcome, Verb, EXCHANGE_HEADER,
    REQUEST_TYPE,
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

/// Starts a server for `visits` connections, and gives its host and port.
fn serve(visits: usize, script: fn(Tls)) -> (String, thread::JoinHandle<()>) {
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
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        for _ in 0..visits {
            let (socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(PATIENCE)).unwrap();
            let session = ServerConnection::new(Arc::clone(&config)).unwrap();
            script(StreamOwned::new(session, socket));
        }
    });
    (format!("localhost:{port}"), server)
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

/// Says back everything it hears.
fn echo(mut stream: Tls) {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let head = head(&mut stream);
    let key = head.split("Sec-WebSocket-Key: ").nth(1).unwrap();
    let key = key.split_once("\r\n").unwrap().0;
    let digest = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    );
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
        &mut stream,
        format!("HTTP/1.1 101 Yes\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {seal}=\r\nSec-WebSocket-Protocol: echo\r\nSet-Cookie: seat=4\r\n\r\n").as_bytes(),
    );
    loop {
        let mut two = [0; 2];
        if stream.read_exact(&mut two).is_err() {
            return;
        }
        let mut front = two.to_vec();
        let length = match two[1] & 0x7f {
            short @ 0..=125 => usize::from(short),
            long => {
                let mut bytes = vec![0; if long == 126 { 2 } else { 8 }];
                stream.read_exact(&mut bytes).unwrap();
                front.extend(&bytes);
                bytes
                    .iter()
                    .fold(0, |sum, byte| (sum << 8) | usize::from(*byte))
            }
        };
        let mut mask = [0; 4];
        stream.read_exact(&mut mask).unwrap();
        let mut content = vec![0; length];
        stream.read_exact(&mut content).unwrap();
        for (at, byte) in content.iter_mut().enumerate() {
            *byte ^= mask[at % 4];
        }
        front[1] &= 0x7f;
        say(&mut stream, &[front, content].concat());
        if two[0] == 0x88 {
            return;
        }
    }
}

/// Tells how long a body was and whether it was what it should be, to whoever
/// says who they are.
fn count(mut stream: Tls) {
    let head = head(&mut stream);
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    let is_right = body == bytes(length);
    let (status, says) = if head.contains("\r\nAuthorization: Basic YWRhOnB3\r\n") {
        ("200 OK", format!("{length} {is_right}"))
    } else {
        (
            "401 Who\r\nWWW-Authenticate: Basic realm=\"x\"",
            String::new(),
        )
    };
    say(
        &mut stream,
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{says}",
            says.len()
        )
        .as_bytes(),
    );
}

fn bytes(length: usize) -> Vec<u8> {
    (0..length)
        .map(|at| u8::try_from(at % 251).unwrap())
        .collect()
}

/// Passes on what an application and the runner say to each other, until the
/// application asks to end.
fn run<A: KoboApp>(app: A) -> AppRunner<A> {
    let mut tasks = TaskRunner::simulated(".")
        .with_capabilities([Capability::Network])
        .with_post(Arc::new(kobo_net::post_controlled))
        .with_exchanges(Arc::new(kobo_net::exchange_framed))
        .with_sockets(Arc::new(kobo_net::sockets::greet))
        .for_app("browser");
    let mut runner = AppRunner::new(app).offered(Offers::for_app("browser"));
    let mut commands = runner.start();
    loop {
        for command in commands {
            match command {
                Command::Spawn { task, work } => tasks.submit(task, work).unwrap(),
                Command::Cancel(task) => tasks.cancel(task),
                Command::Exit => return runner,
                _ => {}
            }
        }
        let ended = tasks.wait(PATIENCE).expect("something to end");
        commands = runner.task_outcome(ended.task, ended.outcome);
    }
}

struct Chat {
    host: String,
    socket: Option<SocketId>,
    log: Vec<String>,
    sent: usize,
}

impl KoboApp for Chat {
    fn on_start(&mut self, context: &mut Context) {
        let headers = [
            ("Origin", "https://localhost"),
            ("Sec-WebSocket-Protocol", "other, echo"),
        ];
        let url = format!("wss://{}/chat", self.host);
        self.socket = context.open_socket(&url, &headers, None);
    }

    fn on_action(&mut self, _: &mut Context, _: ActionId) {}

    fn on_socket(&mut self, context: &mut Context, socket: SocketId, news: SocketNews) {
        assert_eq!(Some(socket), self.socket);
        match news {
            SocketNews::Answered(answer) => {
                let answer = Exchanged::parse(&answer).unwrap();
                let cookie = answer.header("set-cookie").unwrap();
                self.log.push(String::from_utf8(cookie.to_vec()).unwrap());
            }
            SocketNews::Opened { protocol, .. } => {
                self.log.push(protocol);
                assert!(context.say(socket, SocketMessage::Text("hello".into())));
                // More than goes in one lot.
                for _ in 0..8 {
                    assert!(context.say(socket, SocketMessage::Bytes(bytes(200_000))));
                }
                assert!(context.say(socket, SocketMessage::Text("last".into())));
            }
            SocketNews::Text(text) => {
                if text == "last" {
                    assert!(context.close_socket(socket, Some(1000), "bye"));
                }
                self.log.push(text);
            }
            SocketNews::Bytes(got) => {
                assert!(got == bytes(200_000));
                self.log.push("bytes".into());
            }
            SocketNews::Sent(length) => self.sent += length,
            SocketNews::Closed {
                clean,
                code,
                reason,
            } => {
                self.log.push(format!("{clean} {code} {reason}"));
                context.exit();
            }
        }
    }
}

#[test]
fn a_conversation_goes_through_all_of_it_in_order() {
    let (host, server) = serve(1, echo);
    let ran = run(Chat {
        host,
        socket: None,
        log: Vec::new(),
        sent: 0,
    });
    let mut wanted = vec!["seat=4", "echo", "hello"];
    wanted.extend(["bytes"; 8]);
    wanted.extend(["last", "true 1000 bye"]);
    assert_eq!(ran.app().log, wanted);
    assert_eq!(ran.app().sent, 9 + 8 * 200_000);
    server.join().unwrap();
}

struct Sender {
    host: String,
    body: Arc<Vec<u8>>,
    task: Option<TaskId>,
    log: Vec<(u16, String)>,
}

impl Sender {
    /// As a browser asks: first without a word of who it is.
    fn send(&mut self, context: &mut Context, sign_in: Option<&SignIn>) {
        let asking = Asking {
            verb: Verb::Post,
            headers: vec![("Content-Type", "application/octet-stream")],
            body: "",
        };
        let framed = match sign_in {
            Some(sign_in) => asking.framed_as(sign_in),
            None => asking.framed(),
        };
        let work = Task::Post {
            url: format!("https://{}/count", self.host),
            body: framed.unwrap(),
            content_type: REQUEST_TYPE.into(),
            credential: None,
            headers: vec![Header::new(EXCHANGE_HEADER, "framed")],
            max_bytes: 1000,
        };
        self.task = context.spawn_with_body(work, Arc::clone(&self.body));
        assert!(self.task.is_some());
    }
}

impl KoboApp for Sender {
    fn on_start(&mut self, context: &mut Context) {
        self.send(context, None);
    }

    fn on_action(&mut self, _: &mut Context, _: ActionId) {}

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        assert_eq!(Some(task), self.task);
        let TaskOutcome::Completed(answer) = outcome else {
            panic!("{outcome:?}");
        };
        let answer = Exchanged::parse(&answer).unwrap();
        let says = String::from_utf8(answer.body.to_vec()).unwrap();
        self.log.push((answer.status, says));
        if answer.status == 401 {
            assert!(context.may_sign_in());
            let sign_in = SignIn::basic(answer.address, "ada", "pw").unwrap();
            self.send(context, Some(&sign_in));
        } else {
            context.exit();
        }
    }
}

#[test]
fn a_body_of_any_length_is_sent_and_sent_again_with_a_name() {
    for length in [0, 9, 60_000, 3_000_000] {
        let (host, server) = serve(2, count);
        let ran = run(Sender {
            host,
            body: Arc::new(bytes(length)),
            task: None,
            log: Vec::new(),
        });
        assert_eq!(
            ran.app().log,
            [(401, String::new()), (200, format!("{length} true"))]
        );
        server.join().unwrap();
    }
}
