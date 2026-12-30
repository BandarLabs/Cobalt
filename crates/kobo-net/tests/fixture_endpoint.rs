#![cfg(debug_assertions)]

use kobo_net::{LineStreamAction, LineStreams, RequestOptions};
use kobo_protocol::TaskError;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn loopback_route_preserves_tls_http_and_streams_and_denies_other_destinations() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    kobo_net::fixture::install(&format!("localhost={}", listener.local_addr().unwrap())).unwrap();
    kobo_net::trust_owner_root(include_bytes!("fixtures/localhost-ca.der").to_vec()).unwrap();
    let config = loopback_config();
    let server = std::thread::spawn(move || {
        for (method, path, body) in [
            ("GET", "/api/account", "{\"id\":\"fixture\"}"),
            ("POST", "/api/action", "{\"ok\":true}"),
            ("GET", "/api/stream/event", "{\"type\":\"gameStart\"}\n"),
            ("GET", "/partial/identity", ""),
            ("GET", "/partial/identity", ""),
            ("GET", "/partial/chunked", ""),
            ("GET", "/partial/chunked", ""),
        ] {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut stream =
                StreamOwned::new(ServerConnection::new(Arc::clone(&config)).unwrap(), socket);
            let request = read_request(&mut stream);
            assert!(request.starts_with(&format!("{method} {path} HTTP/1.1\r\n")));
            assert!(request.contains("\r\nHost: localhost\r\n"));
            assert_eq!(stream.conn.server_name(), Some("localhost"));
            if method == "POST" {
                assert!(request.contains("\r\nAuthorization: Bearer fixture-only\r\n"));
                let mut body = [0; 3];
                stream.read_exact(&mut body).unwrap();
                assert_eq!(&body, b"x=1");
            }
            answer(&mut stream, path, body);
        }
    });
    assert_eq!(
        kobo_net::fetch("https://localhost/api/account", 1024).unwrap(),
        br#"{"id":"fixture"}"#
    );
    assert_eq!(
        kobo_net::post(
            "https://localhost/api/action",
            b"x=1",
            "application/x-www-form-urlencoded",
            Some(("Authorization", "Bearer fixture-only")),
            &[],
            1024
        )
        .unwrap(),
        br#"{"ok":true}"#
    );
    let streams = LineStreams::default();
    let cancel = AtomicBool::new(false);
    let request = |action| {
        streams.request(
            action,
            "https://localhost/api/stream/event",
            1024,
            None,
            &[("Accept", "application/x-ndjson")],
            RequestOptions::default(),
            &cancel,
        )
    };
    request(LineStreamAction::Open).unwrap();
    assert_eq!(
        request(LineStreamAction::Next).unwrap(),
        br#"{"type":"gameStart"}"#
    );
    request(LineStreamAction::Close).unwrap();
    for path in ["/partial/identity", "/partial/chunked"] {
        let url = format!("https://localhost{path}");
        let fetch = |partial| {
            kobo_net::fetch_from_controlled(
                &url,
                0,
                1024,
                None,
                &[],
                RequestOptions {
                    partial,
                    ..RequestOptions::default()
                },
                &cancel,
            )
        };
        assert_eq!(fetch(true).unwrap(), b"feed".repeat(256), "{path}");
        assert_eq!(fetch(false), Err(TaskError::TooLarge), "{path}");
    }
    server.join().unwrap();
    assert_eq!(
        kobo_net::fetch("https://example.org/api/account", 1024),
        Err(TaskError::Denied)
    );
    assert_eq!(
        kobo_net::fetch("https://localhost:8443/api/account", 1024),
        Err(TaskError::Denied)
    );
    assert!(kobo_net::fixture::install("localhost=127.0.0.1:9999").is_err());
}

/// The loopback fixture's one certificate, served for every route.
fn loopback_config() -> Arc<ServerConfig> {
    Arc::new(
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
    )
}

/// Reads one request head, byte by byte, the way a hostile client would.
fn read_request(stream: &mut StreamOwned<ServerConnection, std::net::TcpStream>) -> String {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        request.push(byte[0]);
        assert!(request.len() < 4096);
    }
    String::from_utf8(request).unwrap()
}

/// Answers one fixture route. The partial routes outlive their answer: both
/// fetches of a path can close the connection at the wire ceiling, before the
/// server has sent the end of the first chunk, so their writes are not flushed
/// expecting a reader.
fn answer(stream: &mut StreamOwned<ServerConnection, std::net::TcpStream>, path: &str, body: &str) {
    if path == "/partial/identity" {
        let body = "feed".repeat(512);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream.flush().unwrap();
    } else if path == "/partial/chunked" {
        let body = "feed".repeat(10 * 1024);
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        );
    } else {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream.flush().unwrap();
        stream.conn.send_close_notify();
        stream.flush().unwrap();
    }
}
