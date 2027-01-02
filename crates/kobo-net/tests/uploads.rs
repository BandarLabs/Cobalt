//! Bodies that are not text, bodies that are sent while they arrive, and what
//! the owner has typed for a site, against real servers.

use kobo_net::{
    exchange_framed, trust_owner_root, Asking, Exchange, Exchanged, Piece, Reply, SignIn, Upload,
    Verb,
};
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

/// Starts a server for one connection, and gives its address.
fn serve<T: Send + 'static>(
    script: impl FnOnce(Tls) -> T + Send + 'static,
) -> (String, thread::JoinHandle<T>) {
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
    // Use the same address family as the client. Trying ::1 first against
    // an IPv4-only listener on Windows can outlast a different socket's read.
    let listener = TcpListener::bind(("localhost", 0)).unwrap();
    assert!(listener.local_addr().unwrap().ip().is_loopback());
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let session = ServerConnection::new(Arc::new(config)).unwrap();
        script(StreamOwned::new(session, socket))
    });
    (format!("https://localhost:{port}/upload"), server)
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

fn length(head: &str) -> usize {
    head.lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .unwrap()
        .parse()
        .unwrap()
}

fn say(stream: &mut Tls, answer: &str) {
    stream.write_all(answer.as_bytes()).unwrap();
    stream.flush().unwrap();
}

fn asking(verb: Verb) -> Asking<'static> {
    Asking {
        verb,
        headers: vec![("Content-Type", "application/octet-stream")],
        body: "",
    }
}

fn send(url: &str, exchange: &Exchange<'_>) -> Result<Vec<u8>, TaskError> {
    let never = AtomicBool::new(false);
    exchange_framed(url, exchange, 64 * 1024, false, &never)
}

fn bytes(length: usize) -> Vec<u8> {
    (0..length)
        .map(|at| u8::try_from(at * 31 % 251).unwrap())
        .collect()
}

/// Brings a body as an application does, each piece when the one before has
/// been taken, and says how many were.
fn bring(upload: &Arc<Upload>, body: Vec<u8>, piece: usize) -> thread::JoinHandle<usize> {
    let upload = Arc::clone(upload);
    thread::spawn(move || {
        for (at, piece) in body.chunks(piece).enumerate() {
            let (tell, told) = mpsc::channel();
            let reply = Reply::new(move |answer| tell.send(answer).unwrap());
            upload.bring(piece.to_vec(), reply);
            if told.recv().unwrap().is_err() {
                return at;
            }
        }
        body.len().div_ceil(piece)
    })
}

#[test]
fn bytes_that_are_no_text_arrive_as_they_are() {
    let (url, server) = serve(|mut stream| {
        let head = head(&mut stream);
        let mut body = vec![0; length(&head)];
        stream.read_exact(&mut body).unwrap();
        say(
            &mut stream,
            "HTTP/1.1 201 Made\r\nContent-Length: 2\r\n\r\nok",
        );
        (head, body)
    });
    let sent = bytes(40_000);
    let exchange = Exchange::from(asking(Verb::Put));
    let answer = send(&url, &exchange.with_bytes(sent.clone()).unwrap()).unwrap();
    let answer = Exchanged::parse(&answer).unwrap();
    assert_eq!((answer.status, answer.body), (201, &b"ok"[..]));
    let (head, body) = server.join().unwrap();
    assert!(head.starts_with("PUT /upload HTTP/1.1\r\n"));
    assert!(body == sent);
}

#[test]
fn a_long_body_is_sent_while_it_arrives_and_waits_for_a_slow_server() {
    const LENGTH: usize = 6 * 1024 * 1024;
    const PIECE: usize = 224 * 1024;
    let (url, server) = serve(|mut stream| {
        let head = head(&mut stream);
        // A moment in which nothing is read, so that what is sent piles up.
        thread::sleep(Duration::from_secs(1));
        let mut body = vec![0; length(&head)];
        stream.read_exact(&mut body).unwrap();
        // The body is all that is sent.
        stream
            .sock
            .set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        assert!(stream.read(&mut [0]).is_err());
        say(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        body
    });
    let sent = bytes(LENGTH);
    let upload = Upload::new(u32::try_from(LENGTH).unwrap());
    let bringing = bring(&upload, sent.clone(), PIECE);
    let exchange = Exchange::from(asking(Verb::Post));
    let answer = send(&url, &exchange.with_upload(&upload).unwrap()).unwrap();
    assert_eq!(Exchanged::parse(&answer).unwrap().status, 200);
    assert_eq!(bringing.join().unwrap(), LENGTH.div_ceil(PIECE));
    assert!(server.join().unwrap() == sent);
}

#[test]
fn an_answer_that_comes_before_the_end_is_heard_and_the_rest_is_not_sent() {
    for (answer, goes_on) in [
        (
            "HTTP/1.1 413 Too long\r\nContent-Length: 4\r\nConnection: close\r\n\r\nlong",
            false,
        ),
        ("HTTP/1.1 100 Continue\r\n\r\n", true),
    ] {
        let (url, server) = serve(move |mut stream| {
            let head = head(&mut stream);
            let length = length(&head);
            let mut piece = vec![0; 100_000];
            stream.read_exact(&mut piece).unwrap();
            say(&mut stream, answer);
            let mut read = piece.len();
            while read < length {
                match stream.read(&mut piece) {
                    Ok(0) | Err(_) => return read,
                    Ok(more) => read += more,
                }
            }
            say(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            read
        });
        let sent = bytes(4 * 1024 * 1024);
        let upload = Upload::new(u32::try_from(sent.len()).unwrap());
        // Slower than the answer comes.
        let slowly = Arc::clone(&upload);
        let taken = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&taken);
        let body = sent.clone();
        let bringing = thread::spawn(move || {
            for piece in body.chunks(224 * 1024) {
                let (tell, told) = mpsc::channel();
                slowly.bring(
                    piece.to_vec(),
                    Reply::new(move |answer| tell.send(answer).unwrap()),
                );
                if told.recv().unwrap().is_err() {
                    return;
                }
                counted.fetch_add(1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(30));
            }
        });
        let exchange = Exchange::from(asking(Verb::Post));
        let heard = send(&url, &exchange.with_upload(&upload).unwrap()).unwrap();
        upload.end();
        bringing.join().unwrap();
        let heard = Exchanged::parse(&heard).unwrap();
        let read = server.join().unwrap();
        if goes_on {
            assert_eq!((heard.status, read), (200, sent.len()));
        } else {
            assert_eq!((heard.status, heard.body), (413, &b"long"[..]));
            assert!(read < sent.len());
            assert!(taken.load(Ordering::SeqCst) < sent.len().div_ceil(224 * 1024));
        }
    }
}

#[test]
fn an_upload_ends_when_its_server_dies_and_when_it_is_cancelled() {
    // One that hangs up in the middle.
    let (url, server) = serve(|mut stream| {
        head(&mut stream);
        stream.read_exact(&mut [0; 1000]).unwrap();
    });
    let upload = Upload::new(3_000_000);
    let bringing = bring(&upload, bytes(3_000_000), 224 * 1024);
    let exchange = Exchange::from(asking(Verb::Post));
    assert!(send(&url, &exchange.with_upload(&upload).unwrap()).is_err());
    upload.end();
    assert!(bringing.join().unwrap() < 14);
    server.join().unwrap();

    // One whose body never comes, and which is then given up.
    let (url, server) = serve(|mut stream| {
        head(&mut stream);
        stream.read(&mut [0]).unwrap_or(0)
    });
    let upload = Upload::new(9);
    let cancel = Arc::new(AtomicBool::new(false));
    let later = Arc::clone(&cancel);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        later.store(true, Ordering::SeqCst);
    });
    let began = Instant::now();
    let exchange = Exchange::from(asking(Verb::Post));
    let left = exchange_framed(
        &url,
        &exchange.with_upload(&upload).unwrap(),
        1024,
        false,
        &cancel,
    );
    assert_eq!(left, Err(TaskError::TimedOut));
    assert!(began.elapsed() < Duration::from_secs(3));
    assert_eq!(server.join().unwrap(), 0);
}

#[test]
fn pieces_that_do_not_fit_are_refused_and_every_one_is_answered() {
    let bring = |upload: &Upload, length: usize| {
        let (tell, told) = mpsc::channel();
        upload.bring(
            vec![1; length],
            Reply::new(move |answer| tell.send(answer).unwrap()),
        );
        told
    };
    let upload = Upload::new(10);
    assert_eq!(bring(&upload, 0).recv().unwrap(), Err(TaskError::Denied));
    assert_eq!(bring(&upload, 11).recv().unwrap(), Err(TaskError::Denied));
    let waiting = bring(&upload, 6);
    assert!(waiting.try_recv().is_err());
    // Before the first has been taken, and more than there is to be.
    assert_eq!(bring(&upload, 1).recv().unwrap(), Err(TaskError::Denied));
    upload.end();
    assert_eq!(waiting.recv().unwrap(), Err(TaskError::NotFound));
    assert_eq!(bring(&upload, 4).recv().unwrap(), Err(TaskError::NotFound));
}

#[test]
fn what_the_owner_typed_goes_to_its_site_and_nowhere_else() {
    let (url, server) = serve(|mut stream| {
        let head = head(&mut stream);
        // Where it is told to go next, it is not taken along.
        say(
            &mut stream,
            "HTTP/1.1 302 Found\r\nLocation: https://elsewhere.example/\r\nContent-Length: 0\r\n\r\n",
        );
        head
    });
    let sign_in = SignIn::basic(&url, "Aladdin", "open sesame").unwrap();
    let framed = asking(Verb::Get).framed_as(&sign_in).unwrap();
    let exchange = Exchange::parse(&framed).unwrap();
    let answer = send(&url, &exchange).unwrap();
    assert_eq!(Exchanged::parse(&answer).unwrap().status, 302);
    let head = server.join().unwrap();
    assert!(head.contains("\r\nAuthorization: Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==\r\n"));
    assert!(!head.contains("x-cobalt"));
    for elsewhere in [
        "https://elsewhere.example/".to_owned(),
        url.replace("https:", "http:"),
        "https://localhost/".to_owned(),
    ] {
        assert_eq!(send(&elsewhere, &exchange), Err(TaskError::Denied));
    }
}

#[test]
fn an_answer_whose_head_is_not_wanted_is_left_at_once() {
    let (url, server) = serve(|mut stream| {
        let _ = head(&mut stream);
        say(
            &mut stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: 9000\r\n\r\nPK",
        );
        // Nothing more comes, and nobody waits for it.
        stream.read(&mut [0]).unwrap_or(0)
    });
    let get = Asking {
        verb: Verb::Get,
        headers: Vec::new(),
        body: "",
    };
    let exchange = Exchange::from(get).if_wanted(|head| {
        let head = String::from_utf8_lossy(head);
        assert!(head.starts_with("HTTP/1.1 200") && head.ends_with("\r\n\r\n"));
        !head.contains("application/zip")
    });
    assert_eq!(send(&url, &exchange), Err(TaskError::TooLarge));
    assert_eq!(server.join().unwrap(), 0);
}

#[test]
fn a_page_is_heard_of_while_its_server_still_works_on_the_rest() {
    let (go_on, waits) = std::sync::mpsc::channel::<()>();
    let (url, server) = serve(move |mut stream| {
        let _ = head(&mut stream);
        say(
            &mut stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
             Transfer-Encoding: chunked\r\n\r\n5\r\n<h1>T\r\n",
        );
        // Without the first part nobody would ever ask for the second.
        let asked = waits.recv_timeout(Duration::from_secs(5)).is_ok();
        say(&mut stream, "2\r\nop\r\n0\r\n\r\n");
        asked
    });
    let get = Asking {
        verb: Verb::Get,
        headers: Vec::new(),
        body: "",
    };
    let mut received = Vec::new();
    let mut listener = |piece: Piece<'_>| {
        match piece {
            Piece::Head(head) => assert_eq!(head.header("content-type"), Some(&b"text/html"[..])),
            Piece::Body(more) => {
                received.extend_from_slice(more);
                let _ = go_on.send(());
            }
        }
        true
    };
    let never = AtomicBool::new(false);
    let exchange = Exchange::from(get);
    let whole = kobo_net::exchange_arriving(&url, exchange, 4096, &never, &mut listener);
    assert_eq!(whole, Ok(None));
    assert_eq!(received, b"<h1>Top");
    assert!(server.join().unwrap());
}
