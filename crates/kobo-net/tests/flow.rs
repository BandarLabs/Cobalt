#![cfg(debug_assertions)]
//! Sound read as it arrives, from a server that behaves in the ways the hosts
//! of podcasts and radio stations do.

use kobo_net::flow;
use kobo_protocol::TaskError;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Tls = StreamOwned<ServerConnection, TcpStream>;

/// What is served, long enough not to fit in one record.
fn sound() -> Vec<u8> {
    (0..200_000_u32)
        .map(|n| u8::try_from(n % 251).expect("small"))
        .collect()
}

fn from(request: &str) -> usize {
    let range = request.split("Range: bytes=").nth(1).expect("a range");
    range.split('-').next().unwrap().parse().unwrap()
}

fn answer(stream: &mut Tls, request: &str) -> std::io::Result<()> {
    let sound = sound();
    let path = request.split(' ').nth(1).unwrap();
    let from = from(request);
    let mut say = |head: &str| stream.write_all(format!("HTTP/1.1 {head}\r\n\r\n").as_bytes());
    match path {
        "/hop/0" => say("302 Found\r\nLocation: //localhost/file%20name.mp3")?,
        "/hop/1" => say("301 Moved\r\nLocation: https://localhost/hop/0")?,
        "/blank" => say("302 Found\r\nLocation: /file name.mp3")?,
        "/round" => say("302 Found\r\nLocation: /round")?,
        "/plain" => {
            say("200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 200000")?;
            stream.write_all(&sound)?;
        }
        "/station" => {
            say("200 OK\r\nContent-Type: audio/mpeg\r\nicy-name: Night")?;
            stream.write_all(&sound)?;
        }
        "/chunked" => {
            say("200 OK\r\nTransfer-Encoding: chunked")?;
            for part in sound.chunks(30_011) {
                stream.write_all(format!("{:x};note=1\r\n", part.len()).as_bytes())?;
                stream.write_all(part)?;
                stream.write_all(b"\r\n")?;
            }
            stream.write_all(b"0\r\n\r\n")?;
        }
        "/broken" => {
            say("206 Partial\r\nContent-Range: bytes 0-199999/200000\r\nContent-Length: 200000")?;
            stream.write_all(&sound[..50_000])?;
        }
        "/silent" => {
            say("200 OK\r\nContent-Length: 200000")?;
            stream.write_all(&sound[..100])?;
            stream.flush()?;
            std::thread::sleep(Duration::from_secs(3));
        }
        "/gone" => say("410 Gone\r\nContent-Length: 0")?,
        "/private" => say("403 Forbidden\r\nContent-Length: 0")?,
        _ if from >= sound.len() => {
            say("416 Range\r\nContent-Range: bytes */200000\r\nContent-Length: 0")?;
        }
        _ => {
            say(&format!(
                "206 Partial\r\nContent-Type: audio/mpeg\r\nContent-Range: bytes {from}-199999/200000\r\nContent-Length: {}",
                sound.len() - from
            ))?;
            stream.write_all(&sound[from..])?;
        }
    }
    stream.conn.send_close_notify();
    stream.flush()
}

fn serve() {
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
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let config = Arc::clone(&config);
            std::thread::spawn(move || {
                let mut stream =
                    StreamOwned::new(ServerConnection::new(config).unwrap(), socket.unwrap());
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    if stream.read_exact(&mut byte).is_err() {
                        return;
                    }
                    request.push(byte[0]);
                }
                // Whoever has heard enough hangs up in the middle.
                let _ = answer(&mut stream, &String::from_utf8(request).unwrap());
            });
        }
    });
}

fn open(path: &str, from: u64) -> Result<flow::Flow, TaskError> {
    let cancel = Arc::new(AtomicBool::new(false));
    flow::open(&format!("https://localhost{path}"), from, &cancel)
}

fn read(mut flow: flow::Flow) -> Vec<u8> {
    let mut out = Vec::new();
    flow.body.read_to_end(&mut out).expect("the whole body");
    out
}

/// One test, because the address of the server is given to the whole process.
#[test]
fn sound_is_read_as_it_arrives_from_every_kind_of_server() {
    serve();
    let sound = sound();

    // From the middle, through hosts that only count.
    let flow = open("/hop/1", 150_000).unwrap();
    assert_eq!(flow.address, "https://localhost/file%20name.mp3");
    assert_eq!((flow.start, flow.total), (150_000, Some(200_000)));
    assert!(flow.ranges && !flow.station);
    assert_eq!(flow.content_type.as_deref(), Some("audio/mpeg"));
    assert_eq!(read(flow), sound[150_000..]);
    let flow = open("/blank", 0).unwrap();
    assert_eq!(flow.address, "https://localhost/file%20name.mp3");
    assert_eq!(open("/round", 0).err(), Some(TaskError::Unreachable));

    // From beyond the end there is nothing, and that is no fault.
    let flow = open("/file", 200_000).unwrap();
    assert_eq!((flow.start, flow.total), (200_000, Some(200_000)));
    assert!(read(flow).is_empty());

    // Without ranges it starts at the beginning, whatever was asked for.
    let flow = open("/plain", 1_000).unwrap();
    assert_eq!((flow.start, flow.total), (0, Some(200_000)));
    assert!(!flow.ranges);
    assert_eq!(read(flow), sound);

    // Without a length it ends when the server hangs up.
    let flow = open("/station", 0).unwrap();
    assert!(flow.station);
    assert_eq!(flow.total, None);
    assert_eq!(read(flow), sound);
    let flow = open("/chunked", 0).unwrap();
    assert!(!flow.station);
    assert_eq!(flow.total, None);
    assert_eq!(read(flow), sound);

    // Less than was promised is a lost connection and not the end.
    let mut flow = open("/broken", 0).unwrap();
    let mut out = Vec::new();
    assert!(flow.body.read_to_end(&mut out).is_err());
    assert_eq!(out, sound[..50_000]);

    assert_eq!(open("/gone", 0).err(), Some(TaskError::NotFound));
    assert_eq!(open("/private", 0).err(), Some(TaskError::Unauthorized));
    assert!(flow::open(
        "http://localhost/file",
        0,
        &Arc::new(AtomicBool::new(false))
    )
    .is_err());

    // A read that waits for the server ends soon after it is called off.
    let cancel = Arc::new(AtomicBool::new(false));
    let mut flow = flow::open("https://localhost/silent", 0, &cancel).unwrap();
    flow.body.read_exact(&mut [0; 100]).unwrap();
    let off = Arc::clone(&cancel);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        off.store(true, Ordering::SeqCst);
    });
    let began = Instant::now();
    let error = flow.body.read(&mut [0; 100]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ConnectionAborted);
    assert!(began.elapsed() < Duration::from_secs(2));
}
