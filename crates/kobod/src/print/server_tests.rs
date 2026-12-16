use super::*;
use crate::callers::{Answer, Desk, Ledger};
use crate::print::ipp::{operation, status, Request, Response, Value};
use crate::print::printer::Identity;
use crate::print::store::Pile;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "kobo-print-server-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ignored = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder");
    folder
}

/// A printer listening on this machine alone, with the gate held open for
/// it, whose owner has said `answer` about a sender on this machine.
fn listening(name: &str, answer: Option<Answer>) -> (Listener, PathBuf) {
    let folder = scratch(name);
    let senders = folder.join("senders");
    if let Some(answer) = answer {
        Ledger::open(&senders)
            .record(crate::print::SERVICE, "127.0.0.1", answer)
            .expect("an answer kept");
    }
    let printer = Printer::new(
        Identity {
            name: "Kobo <Clara> BW".to_owned(),
            id: [7; 16],
            panel: (1072, 1448),
        },
        Pile::new(&folder.join("pages")),
        Arc::new(Desk::open(&senders)),
        Box::new(|_| {}),
    )
    .waiting(Duration::from_millis(20));
    let listener = Listener::serve(
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port"),
        Arc::new(printer),
        Gate::new(|_, _| true),
    )
    .expect("a listener");
    (listener, folder)
}

fn connect(listener: &Listener) -> TcpStream {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, listener.port())).expect("connected");
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("a timeout");
    stream
}

/// One reply read off a connection: its first line and its body.
fn read_reply(stream: &mut BufReader<TcpStream>) -> (String, Vec<u8>) {
    let mut first = String::new();
    stream.read_line(&mut first).expect("a status line");
    let mut length = 0;
    loop {
        let mut line = String::new();
        stream.read_line(&mut line).expect("a header");
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().expect("a length");
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).expect("the body");
    (first.trim().to_owned(), body)
}

fn print_job(pages: u8) -> Vec<u8> {
    let mut request = Response::new((2, 0), operation::PRINT_JOB, 3);
    request.set("job-name", &[Value::Name("Tickets".to_owned())]);
    let mut bytes = request.finish();
    bytes.extend_from_slice(b"RaS2");
    for page in 0..pages {
        let mut header = vec![0_u8; 1796];
        let mut put =
            |at: usize, value: u32| header[at..at + 4].copy_from_slice(&value.to_be_bytes());
        put(372, 8);
        put(376, 4);
        put(384, 8);
        put(388, 8);
        put(392, 8);
        put(400, 18);
        bytes.extend(header);
        bytes.extend_from_slice(&[3, 7, page]);
    }
    bytes
}

fn head_of(text: &str) -> Head {
    read_head(&mut Cursor::new(text.as_bytes().to_vec()))
        .expect("a head")
        .expect("not the end")
}

#[test]
fn a_request_head_says_what_is_asked_and_how_the_body_comes() {
    let head = head_of(
        "POST /ipp/print HTTP/1.1\r\nHost: kobo-ab12cd.local:631\r\n\
         Content-Type: application/ipp\r\nContent-Length: 1234\r\nExpect: 100-continue\r\n\r\n",
    );
    assert_eq!(
        head,
        Head {
            method: "POST".to_owned(),
            path: "/ipp/print".to_owned(),
            host: "kobo-ab12cd.local:631".to_owned(),
            length: Some(1234),
            chunked: false,
            waiting: true,
            close: false,
        }
    );
    let chunked = head_of("POST /ipp/print HTTP/1.1\r\nTRANSFER-ENCODING: Chunked\r\n\r\n");
    assert!(chunked.chunked);
    assert_eq!(chunked.length, None);
    assert!(head_of("GET / HTTP/1.0\r\n\r\n").close);
    assert!(!head_of("GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n").close);
    assert!(head_of("GET / HTTP/1.1\r\nConnection: close\r\n\r\n").close);
}

#[test]
fn a_head_that_is_not_a_web_request_or_goes_on_too_long_is_refused() {
    let read = |bytes: &[u8]| read_head(&mut Cursor::new(bytes.to_vec()));
    assert!(read(b"").expect("the end").is_none());
    assert!(read(b"\x16\x03\x01 a secure greeting\r\n\r\n").is_err());
    assert!(read(b"POST /ipp/print HTTP/1.1\r\nContent-Length: lots\r\n\r\n").is_err());
    assert!(read(b"POST /ipp/print HTTP/1.1\r\nHost: cut").is_err());
    let long = format!(
        "GET / HTTP/1.1\r\nX: {}\r\n\r\n",
        "x".repeat(MAX_HEAD_BYTES)
    );
    assert!(read(long.as_bytes()).is_err());
    let many = format!(
        "GET / HTTP/1.1\r\n{}\r\n",
        "X: y\r\n".repeat(MAX_HEAD_BYTES / 4)
    );
    assert!(read(many.as_bytes()).is_err());
}

#[test]
fn a_body_ends_where_its_length_says_and_leaves_the_next_request_alone() {
    let mut stream = Cursor::new(b"0123456789GET / HTTP/1.1\r\n\r\n".to_vec());
    let mut body = Body {
        stream: &mut stream,
        left: 10,
        chunked: false,
        ended: false,
        deadline: Instant::now() + REQUEST_LIFE,
    };
    let mut read = Vec::new();
    body.read_to_end(&mut read).expect("the body");
    assert_eq!(read, b"0123456789");
    assert!(body.ended);
    assert_eq!(head_of_stream(&mut stream).method, "GET");
}

fn head_of_stream(stream: &mut Cursor<Vec<u8>>) -> Head {
    read_head(stream).expect("a head").expect("not the end")
}

#[test]
fn a_body_sent_in_chunks_is_read_as_one_and_ends_at_the_empty_chunk() {
    let mut stream = Cursor::new(
        b"4\r\nWiki\r\n6;note=1\r\npedia \r\nE\r\nin \r\n\r\nchunks.\r\n0\r\nTrailer: x\r\n\r\nGET / HTTP/1.1\r\n\r\n"
            .to_vec(),
    );
    let mut body = Body {
        stream: &mut stream,
        left: 0,
        chunked: true,
        ended: false,
        deadline: Instant::now() + REQUEST_LIFE,
    };
    let mut read = Vec::new();
    body.read_to_end(&mut read).expect("the body");
    assert_eq!(read, b"Wikipedia in \r\n\r\nchunks.");
    assert!(body.ended);
    assert_eq!(head_of_stream(&mut stream).method, "GET");
}

#[test]
fn a_body_that_stops_short_or_runs_past_its_time_is_an_error_and_not_an_end() {
    let mut stream = Cursor::new(b"0123".to_vec());
    let mut short = Body {
        stream: &mut stream,
        left: 10,
        chunked: false,
        ended: false,
        deadline: Instant::now() + REQUEST_LIFE,
    };
    assert!(short.read_to_end(&mut Vec::new()).is_err());

    let mut stream = Cursor::new(b"0123456789".to_vec());
    let mut late = Body {
        stream: &mut stream,
        left: 10,
        chunked: false,
        ended: false,
        deadline: Instant::now(),
    };
    assert!(late.read_to_end(&mut Vec::new()).is_err());

    let mut stream = Cursor::new(b"zz\r\nWiki".to_vec());
    let mut garbled = Body {
        stream: &mut stream,
        left: 0,
        chunked: true,
        ended: false,
        deadline: Instant::now() + REQUEST_LIFE,
    };
    assert!(garbled.read_to_end(&mut Vec::new()).is_err());
}

#[test]
fn only_the_room_the_reader_is_in_is_let_connect() {
    let gate = Gate::local_network();
    let takes = |peer: &str, local: &str| {
        (gate.0)(
            format!("{peer}:50000").parse().expect("a peer"),
            format!("{local}:631").parse().expect("an address"),
        )
    };
    assert!(takes("192.168.1.20", "192.168.1.7"));
    assert!(takes("10.0.0.9", "10.0.0.2"));
    // From a tunnel to the owner's other devices, at either end.
    assert!(!takes("100.101.102.103", "192.168.1.7"));
    assert!(!takes("100.101.102.103", "100.64.0.9"));
    assert!(!takes("192.168.1.20", "100.64.0.9"));
    // Relayed in by a program on the reader itself.
    assert!(!takes("127.0.0.1", "127.0.0.1"));
    assert!(!takes("192.168.1.7", "192.168.1.7"));
    // From the wide world, were the reader ever given an address on it.
    assert!(!takes("203.0.113.5", "192.168.1.7"));
    assert!(!takes("192.168.1.20", "203.0.113.9"));
}

#[test]
fn the_name_said_back_to_a_sender_is_the_one_it_used_when_that_is_safe() {
    let local: SocketAddr = "192.168.1.7:631".parse().expect("an address");
    let named = |host: &str| {
        host_named(
            &Head {
                host: host.to_owned(),
                ..Head::default()
            },
            local,
        )
    };
    assert_eq!(named("kobo-ab12cd.local:631"), "kobo-ab12cd.local:631");
    assert_eq!(named("192.168.1.7:631"), "192.168.1.7:631");
    assert_eq!(named(""), "192.168.1.7:631");
    assert_eq!(named("evil/ipp/print?x="), "192.168.1.7:631");
    assert_eq!(named(&"a".repeat(300)), "192.168.1.7:631");
}

#[test]
fn pages_posted_over_a_connection_land_in_the_pile() {
    let (listener, folder) = listening("posted", Some(Answer::Allowed));
    let stream = connect(&listener);
    let job = print_job(2);
    let mut writer = stream.try_clone().expect("a second handle");
    let mut reader = BufReader::new(stream);
    write!(
        writer,
        "POST /ipp/print HTTP/1.1\r\nHost: localhost:{}\r\nContent-Type: application/ipp\r\n\
         Content-Length: {}\r\nExpect: 100-continue\r\n\r\n",
        listener.port(),
        job.len()
    )
    .expect("the head sent");
    let mut go_on = String::new();
    reader.read_line(&mut go_on).expect("told to go on");
    assert_eq!(go_on, "HTTP/1.1 100 Continue\r\n");
    reader.read_line(&mut go_on).expect("the blank line");
    writer.write_all(&job).expect("the job sent");

    let (first, body) = read_reply(&mut reader);
    assert_eq!(first, "HTTP/1.1 200 OK");
    let answer = Request::read(&mut body.as_slice()).expect("an answer");
    assert_eq!(answer.operation, status::OK);
    assert_eq!(answer.integer("job-state"), Some(9));
    assert_eq!(
        answer.text("job-printer-uri"),
        Some(format!("ipp://localhost:{}/ipp/print", listener.port()))
    );
    let documents = Pile::new(&folder.join("pages")).documents();
    assert_eq!(
        (documents[0].title.as_str(), documents[0].pages),
        ("Tickets", 2)
    );

    // The same connection takes the next request, sent in chunks this time.
    let mut ask = Response::new((2, 0), operation::GET_PRINTER_ATTRIBUTES, 4).finish();
    let tail = ask.split_off(10);
    write!(
        writer,
        "POST /ipp/print HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        ask.len()
    )
    .expect("the head sent");
    writer.write_all(&ask).expect("a chunk");
    write!(writer, "\r\n{:x}\r\n", tail.len()).expect("a length");
    writer.write_all(&tail).expect("a chunk");
    writer.write_all(b"\r\n0\r\n\r\n").expect("the end");
    let (first, body) = read_reply(&mut reader);
    assert_eq!(first, "HTTP/1.1 200 OK");
    let answer = Request::read(&mut body.as_slice()).expect("an answer");
    assert_eq!(answer.id, 4);
    assert_eq!(answer.integer("printer-state"), Some(3));
    drop(listener);
    let _ignored = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_refused_sender_gets_its_answer_though_it_sent_a_whole_document() {
    let (listener, folder) = listening("refused", Some(Answer::Refused));
    let stream = connect(&listener);
    let mut job = print_job(1);
    // A long document, most of which the printer has no reason to read.
    job.extend(std::iter::repeat_n(0_u8, 2 * 1024 * 1024));
    let mut writer = stream.try_clone().expect("a second handle");
    let mut reader = BufReader::new(stream);
    write!(
        writer,
        "POST /ipp/print HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        job.len()
    )
    .expect("the head sent");
    writer.write_all(&job).expect("the whole job sent");
    let (first, body) = read_reply(&mut reader);
    assert_eq!(first, "HTTP/1.1 200 OK");
    let answer = Request::read(&mut body.as_slice()).expect("an answer");
    assert_eq!(answer.operation, status::FORBIDDEN);
    assert!(Pile::new(&folder.join("pages")).documents().is_empty());
    drop(listener);
    let _ignored = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_printers_own_page_is_its_name_and_other_paths_are_not_found() {
    let (listener, folder) = listening("page", None);
    let mut writer = connect(&listener);
    let mut reader = BufReader::new(writer.try_clone().expect("a second handle"));
    writer
        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .expect("sent");
    let (first, body) = read_reply(&mut reader);
    assert_eq!(first, "HTTP/1.1 200 OK");
    let page = String::from_utf8(body).expect("text");
    assert!(page.contains("<p>Kobo &lt;Clara&gt; BW</p>"), "{page}");

    writer
        .write_all(b"GET /admin HTTP/1.1\r\nHost: x\r\n\r\n")
        .expect("sent");
    assert_eq!(read_reply(&mut reader).0, "HTTP/1.1 404 Not Found");

    let mut writer = connect(&listener);
    let mut reader = BufReader::new(writer.try_clone().expect("a second handle"));
    writer
        .write_all(b"DELETE /ipp/print HTTP/1.1\r\n\r\n")
        .expect("sent");
    assert_eq!(read_reply(&mut reader).0, "HTTP/1.1 405 Method Not Allowed");

    let mut writer = connect(&listener);
    let mut reader = BufReader::new(writer.try_clone().expect("a second handle"));
    writer
        .write_all(b"POST /ipp/print HTTP/1.1\r\n\r\n")
        .expect("sent");
    assert_eq!(read_reply(&mut reader).0, "HTTP/1.1 411 Length Required");
    drop(listener);
    let _ignored = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_connection_the_gate_does_not_take_is_closed_unread() {
    let folder = scratch("gated");
    let printer = Printer::new(
        Identity {
            name: "Kobo".to_owned(),
            id: [7; 16],
            panel: (1072, 1448),
        },
        Pile::new(&folder.join("pages")),
        Arc::new(Desk::open(&folder.join("senders"))),
        Box::new(|_| {}),
    );
    // This machine reaching itself is exactly what the real gate refuses.
    let listener = Listener::serve(
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port"),
        Arc::new(printer),
        Gate::local_network(),
    )
    .expect("a listener");
    let mut stream = connect(&listener);
    let _ignored = stream.write_all(b"GET / HTTP/1.1\r\n\r\n");
    let mut reply = Vec::new();
    let _ignored = stream.read_to_end(&mut reply);
    assert!(reply.is_empty(), "a refused connection was answered");
    drop(listener);
    let _ignored = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_port_is_free_again_once_the_listener_is_let_go() {
    let (listener, folder) = listening("stopped", None);
    let port = listener.port();
    drop(listener);
    assert!(
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok(),
        "the port is still held after the listener was dropped"
    );
    let _ignored = std::fs::remove_dir_all(&folder);
}
