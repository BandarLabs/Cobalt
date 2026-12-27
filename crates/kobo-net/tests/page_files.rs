#![cfg(debug_assertions)]
//! What the files of a web page need: packed answers, connections that are
//! used again, and none of it at the price of a request that goes missing.

use kobo_net::RequestOptions;
use kobo_protocol::TaskError;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{HandshakeKind, ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How long the server thinks about each answer.
const DELAY: Duration = Duration::from_millis(60);

#[derive(Default)]
struct Seen {
    connections: AtomicUsize,
    resumed: AtomicUsize,
    /// Connections are hung up after this answer, without a word about it.
    hangs_up: AtomicBool,
    /// Connections opened before the last time this was set say nothing more.
    silent_below: AtomicUsize,
    heads: Mutex<Vec<String>>,
}

/// The one server of this process, and the turn of the test that uses it: what
/// it has seen is counted.
fn server() -> (MutexGuard<'static, ()>, &'static Seen) {
    static TURN: Mutex<()> = Mutex::new(());
    static SEEN: OnceLock<Arc<Seen>> = OnceLock::new();
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = SEEN.get_or_init(start);
    seen.heads.lock().unwrap().clear();
    (turn, seen)
}

fn start() -> Arc<Seen> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    kobo_net::fixture::install(&format!("localhost={}", listener.local_addr().unwrap())).unwrap();
    kobo_net::trust_owner_root(include_bytes!("fixtures/localhost-ca.der").to_vec()).unwrap();
    let config = Arc::new(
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
            .unwrap(),
    );
    let seen = Arc::new(Seen::default());
    let counted = Arc::clone(&seen);
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let (config, seen) = (Arc::clone(&config), Arc::clone(&counted));
            let number = seen.connections.fetch_add(1, Ordering::SeqCst);
            thread::spawn(move || serve(socket, config, &seen, number));
        }
    });
    seen
}

fn serve(socket: TcpStream, config: Arc<ServerConfig>, seen: &Seen, number: usize) {
    let mut stream = StreamOwned::new(ServerConnection::new(config).unwrap(), socket);
    let mut is_first = true;
    loop {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            if !matches!(stream.read(&mut byte), Ok(1)) {
                return;
            }
            head.push(byte[0]);
        }
        if std::mem::take(&mut is_first)
            && stream.conn.handshake_kind() == Some(HandshakeKind::Resumed)
        {
            seen.resumed.fetch_add(1, Ordering::SeqCst);
        }
        let head = String::from_utf8(head).unwrap();
        seen.heads.lock().unwrap().push(head.clone());
        while number < seen.silent_below.load(Ordering::SeqCst) {
            thread::sleep(DELAY);
        }
        thread::sleep(DELAY);
        let answer = answer(&head);
        if stream
            .write_all(&answer)
            .and_then(|()| stream.flush())
            .is_err()
        {
            return;
        }
        if seen.hangs_up.load(Ordering::SeqCst) {
            return;
        }
    }
}

/// A page whose words are as many as its address asks for, packed or in pieces
/// when that is asked for too.
fn answer(head: &str) -> Vec<u8> {
    let path = head.split(' ').nth(1).unwrap();
    let words = text(path);
    if let Some(range) = head.split("Range: bytes=").nth(1) {
        let last: usize = range.split(['-', '\r']).nth(1).unwrap().parse().unwrap();
        let piece = &words.as_bytes()[..words.len().min(last + 1)];
        return framed("206 Partial Content", "", piece);
    }
    if head.contains("Accept-Encoding: br, gzip") {
        if path.contains("brotli") {
            let mut packed = Vec::new();
            brotli::CompressorWriter::new(&mut packed, 4096, 5, 22)
                .write_all(words.as_bytes())
                .unwrap();
            return framed("200 OK", "Content-Encoding: br\r\n", &packed);
        }
        let mut packed = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        packed.extend(miniz_oxide::deflate::compress_to_vec(words.as_bytes(), 6));
        packed.extend([0; 4]);
        packed.extend(u32::try_from(words.len()).unwrap().to_le_bytes());
        if path.contains("chunked") {
            let mut whole =
                b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n\r\n"
                    .to_vec();
            for piece in packed.chunks(1000) {
                whole.extend(format!("{:x}\r\n", piece.len()).as_bytes());
                whole.extend(piece);
                whole.extend(b"\r\n");
            }
            whole.extend(b"0\r\n\r\n");
            return whole;
        }
        return framed("200 OK", "Content-Encoding: gzip\r\n", &packed);
    }
    framed("200 OK", "", words.as_bytes())
}

fn framed(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

fn text(path: &str) -> String {
    use std::fmt::Write;
    let words: usize = path.rsplit('/').next().unwrap().parse().unwrap();
    (0..words).fold(String::new(), |mut all, n| {
        write!(all, "word {n} ").unwrap();
        all
    })
}

fn page(path: &str, max_bytes: u32) -> Result<String, TaskError> {
    page_or_none(path, max_bytes, false)
}

fn page_or_none(path: &str, max_bytes: u32, whole: bool) -> Result<String, TaskError> {
    let options = RequestOptions {
        report_address: true,
        whole,
        ..RequestOptions::default()
    };
    let cancel = AtomicBool::new(false);
    let url = format!("https://localhost{path}");
    let body = kobo_net::fetch_from_controlled(&url, 0, max_bytes, None, &[], options, &cancel)?;
    let body = String::from_utf8(body).unwrap();
    let address = format!("\0Cobalt-URL {url}\n");
    Ok(body.strip_prefix(&address).unwrap().to_owned())
}

/// Many files at once, as an application has them asked for.
fn all_at_once(lanes: usize, files: usize) -> Duration {
    let next = AtomicUsize::new(0);
    let began = Instant::now();
    thread::scope(|scope| {
        for _ in 0..lanes {
            scope.spawn(|| loop {
                let file = next.fetch_add(1, Ordering::SeqCst);
                if file >= files {
                    return;
                }
                let path = format!("/file{file}/{}", 100 + file);
                assert_eq!(page(&path, 1 << 20).unwrap(), text(&path));
            });
        }
    });
    began.elapsed()
}

/// It reaches the server as it is, and comes back in front of the page.
#[test]
fn a_page_with_the_longest_address_a_task_may_have_arrives() {
    let (_turn, seen) = server();
    let start = "https://localhost";
    let filler = kobo_protocol::MAX_TASK_URL_LEN - start.len() - "//100".len();
    let long = format!("/{}/100", "a".repeat(filler));
    assert_eq!(page(&long, 1 << 20).unwrap(), text(&long));
    assert_eq!(seen.heads.lock().unwrap().len(), 1);
}

#[test]
fn a_page_travels_packed_and_one_too_long_opens_cut_short() {
    let (_turn, seen) = server();
    for path in ["/plain/20000", "/chunked/20000", "/brotli/20000"] {
        assert_eq!(page(path, 1 << 20).unwrap(), text(path));
    }
    let heads = std::mem::take(&mut *seen.heads.lock().unwrap());
    assert_eq!(heads.len(), 3);
    for head in heads {
        assert!(head.contains("Accept-Encoding: br, gzip\r\n"), "{head}");
        assert!(!head.contains("Range:"), "{head}");
    }
    let cut = page("/plain/20000", 4096).unwrap();
    assert!(text("/plain/20000").starts_with(&cut));
    assert!((3900..4096).contains(&cut.len()), "{}", cut.len());
    let heads = seen.heads.lock().unwrap();
    assert!(heads[1].contains("Range: bytes=0-4095\r\n"), "{heads:?}");
    drop(heads);
    // Half a script is of no use, so it is not asked for.
    let whole = page_or_none("/plain/20000", 4096, true);
    assert_eq!(whole, Err(TaskError::TooLarge));
    assert_eq!(seen.heads.lock().unwrap().len(), 3);
}

#[test]
fn the_files_of_a_page_share_a_few_connections_and_later_ones_open_no_more() {
    let (_turn, seen) = server();
    let before = seen.connections.load(Ordering::SeqCst);
    let resumed = seen.resumed.load(Ordering::SeqCst);
    let first = all_at_once(6, 36);
    let opened = seen.connections.load(Ordering::SeqCst) - before;
    assert!(opened <= 6, "{opened} connections for six at once");
    let second = all_at_once(6, 36);
    let more = seen.connections.load(Ordering::SeqCst) - before - opened;
    assert_eq!(more, 0, "connections opened though six were kept");
    println!("36 files, six at once: {first:?}, then {second:?}");
    // Twelve at once open six more, and those need no whole handshake.
    all_at_once(12, 48);
    let resumed = seen.resumed.load(Ordering::SeqCst) - resumed;
    assert!(resumed >= 4, "only {resumed} handshakes were shortened");
}

#[test]
fn a_connection_that_the_server_has_closed_costs_no_request() {
    let (_turn, seen) = server();
    seen.hangs_up.store(true, Ordering::SeqCst);
    assert_eq!(page("/a/10", 4096).unwrap(), text("/a/10"));
    seen.hangs_up.store(false, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(page("/b/10", 4096).unwrap(), text("/b/10"));
    let heads = seen.heads.lock().unwrap();
    assert_eq!(heads.len(), 2, "each was sent once: {heads:?}");
}

#[test]
#[ignore = "waits for a connection to be given up, which takes a quarter of a minute"]
fn a_kept_connection_that_the_network_has_lost_is_given_up_for_a_new_one() {
    let (_turn, seen) = server();
    assert_eq!(page("/a/10", 4096).unwrap(), text("/a/10"));
    thread::sleep(Duration::from_secs(6));
    let all = seen.connections.load(Ordering::SeqCst);
    seen.silent_below.store(all, Ordering::SeqCst);
    let began = Instant::now();
    assert_eq!(page("/b/10", 4096).unwrap(), text("/b/10"));
    assert!(
        began.elapsed() < Duration::from_secs(40),
        "{:?}",
        began.elapsed()
    );
    seen.silent_below.store(0, Ordering::SeqCst);
}

/// Prints how long the files of a page take, to hold against the model.
#[test]
#[ignore = "a measurement"]
fn more_at_once_is_quicker_against_a_server_that_takes_its_time() {
    let (_turn, _seen) = server();
    for lanes in [1, 3, 4, 6, 8, 12] {
        println!(
            "{lanes:2} at once: 60 files in {:?}",
            all_at_once(lanes, 60)
        );
    }
}
