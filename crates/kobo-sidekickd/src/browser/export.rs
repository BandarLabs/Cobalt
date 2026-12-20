//! Export to Reader in Browse, made on this computer.
//!
//! Browse makes a book of a page on the reader, from what the reader could
//! load and hold. A page that fills itself in with scripts, or is too big
//! for the reader, made a poor book or none. A reader paired for rendering
//! asks here first, at `POST /browser/export` with its rendering token and
//! the page's address. The companion makes the book the way `kobo clip`
//! makes any: it downloads the page, loads it in Chrome when the download
//! is not enough, and cuts the article out with the same clipper the send
//! queue uses. The book goes back in the answer, and Browse saves it where
//! it saves the books it makes itself.
//!
//! The book comes back in the answer, rather than over SSH the way the
//! queue delivers, so nothing waits on this computer for a reader that
//! already gave up and made the book itself, and nothing more than the
//! connection rendering already uses has to reach the reader.
//!
//! The same grant and the same address rule as rendering apply: turning
//! Browse rendering off revokes the grant, and with it this route. Chrome is
//! held to public addresses on every connection by the renderer's proxy;
//! the clipper's own download of the page is held to them here, before it
//! starts.

use crate::http::{respond_json, Request};
use command_group::CommandGroup;
use std::io::Write;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The largest book sent back: the most the reader's runtime hands an app
/// from one request, which is also the most Browse keeps for an article.
const MOST_BOOK: usize = 4 * 1024 * 1024;

/// How long the companion may take. Browse waits a minute for the answer,
/// over two addresses, so this leaves room for one that failed first.
const PATIENCE: Duration = Duration::from_secs(45);

/// One book at a time. A second request is told there is no book, and
/// Browse makes that one itself.
static EXPORT: Mutex<()> = Mutex::new(());

/// Tells apart the files of exports made close together.
static SERIAL: AtomicU32 = AtomicU32::new(0);

/// `POST /browser/export`.
pub fn route(request: &Request, stream: &mut impl Write) {
    let root = crate::state::state_directory().ok();
    route_with(root.as_deref(), request, stream, |url, colour| {
        let _permit = EXPORT.try_lock().ok()?;
        resolves_publicly(url).then(|| make(url, colour)).flatten()
    });
}

fn route_with(
    root: Option<&Path>,
    request: &Request,
    stream: &mut impl Write,
    make: impl FnOnce(&str, bool) -> Option<Vec<u8>>,
) {
    let asked = root
        .and_then(|root| super::paired_token(root, request, false))
        .and_then(|token| super::destination(request, &token));
    let Some((url, _)) = asked.filter(|(url, _)| public_name(url)) else {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    };
    let colour = std::str::from_utf8(&request.body)
        .ok()
        .and_then(|body| kobo_json::parse(body).ok())
        .and_then(|body| body.get("colour").and_then(kobo_json::Value::as_bool))
        .unwrap_or(false);
    let book = make(&url, colour).filter(|book| !book.is_empty() && book.len() <= MOST_BOOK);
    // Not found rather than unavailable: the reader tries its other address
    // for a computer that is unavailable, and making the same book again
    // there would only double the wait.
    let Some(book) = book else {
        respond_json(stream, 404, "Not Found", "{}");
        return;
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/epub+zip\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        book.len()
    );
    let _ = stream.write_all(&book);
    let _ = stream.flush();
}

/// Whether the page's host is a name the renderer would load: one with a
/// dot in it, never an address written out.
fn public_name(url: &str) -> bool {
    let Ok(address) = kobo_net::parse(url) else {
        return false;
    };
    let host = address.host.trim_start_matches('[').trim_end_matches(']');
    host.contains('.') && !host.ends_with('.') && host.parse::<IpAddr>().is_err()
}

/// Whether the page's host resolves, and only to addresses the renderer's
/// proxy would dial.
fn resolves_publicly(url: &str) -> bool {
    let Ok(address) = kobo_net::parse(url) else {
        return false;
    };
    let Ok(found) = (address.host.as_str(), 443).to_socket_addrs() else {
        return false;
    };
    let found: Vec<IpAddr> = found.map(|socket| socket.ip()).collect();
    !found.is_empty() && found.into_iter().all(public)
}

/// The renderer's list of addresses that are not on the public internet:
/// this computer, the home network, the tailnet, and the reserved ranges.
fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(a == 0
                || a == 10
                || (a == 100 && (64..128).contains(&b))
                || a == 127
                || (a == 169 && b == 254)
                || (a == 172 && (16..32).contains(&b))
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 192 && b == 88 && c == 99)
                || (a == 192 && b == 168)
                || (a == 198 && (18..20).contains(&b))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113)
                || a >= 224)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || first & 0xfe00 == 0xfc00
                || first & 0xffc0 == 0xfe80)
        }
    }
}

/// The book of the page at `url`, made by the companion.
fn make(url: &str, colour: bool) -> Option<Vec<u8>> {
    let out = std::env::temp_dir().join(format!(
        "cobalt-export-{}-{}.epub",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut command = clip_command(&crate::articles::companion(), url, &out, colour);
    if let Some(reader) = chrome_page_reader() {
        command.env("KOBO_PAGE_READER", reader);
    }
    let finished = run(command);
    let book = if finished {
        std::fs::read(&out).ok()
    } else {
        None
    };
    let _ = std::fs::remove_file(&out);
    book
}

/// The companion's command that makes the book of `url` into `out`.
fn clip_command(companion: &Path, url: &str, out: &Path, colour: bool) -> Command {
    let mut command = Command::new(companion);
    command
        .args(["clip", "for-browse", url, "--out"])
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if colour {
        command.arg("--colour");
    }
    command
}

/// This helper, as the program `kobo clip` loads a page with, when there is
/// Node and a browser for it to drive.
///
/// The clipper otherwise loads a page only on a Mac, through the Cobalt
/// app, so on Linux and Windows a page that needs scripts made no book.
/// Where Chrome cannot run, the clipper is left to what it would do anyway.
fn chrome_page_reader() -> Option<PathBuf> {
    kobo_abi::programs::node()?;
    if std::env::var_os("KOBO_CHROMIUM").is_none() {
        kobo_abi::programs::chromium()?;
    }
    std::env::current_exe().ok()
}

/// Runs `command` to the end, or stops it and everything it started once
/// [`PATIENCE`] runs out. Whether it finished well.
fn run(mut command: Command) -> bool {
    let Ok(mut child) = command.group_spawn() else {
        return false;
    };
    let started = Instant::now();
    while started.elapsed() < PATIENCE {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::cell::Cell;

    fn granted(name: &str, token: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("sidekick-export-{name}-{}", std::process::id()));
        let grants = root.join("browser-pairings");
        std::fs::create_dir_all(&grants).expect("grants folder");
        std::fs::write(
            grants.join(format!("{:x}", Sha256::digest(token.as_bytes()))),
            format!("snapshot\n{}", "a".repeat(64)),
        )
        .expect("grant");
        root
    }

    fn export(token: &str, url: &str, colour: bool) -> Request {
        Request {
            method: "POST".into(),
            target: "/browser/export".into(),
            body: format!(r#"{{"token":"{token}","url":"{url}","colour":{colour}}}"#).into_bytes(),
        }
    }

    fn head_of(written: &[u8]) -> String {
        let text = String::from_utf8_lossy(written);
        text.split("\r\n\r\n").next().unwrap_or_default().to_owned()
    }

    #[test]
    fn a_paired_reader_gets_the_book_the_companion_made_for_its_page() {
        let token = "t".repeat(44);
        let root = granted("book", &token);
        let asked = Cell::new(None);
        let mut wire = Vec::new();
        route_with(
            Some(&root),
            &export(&token, "https://example.org:8443/story?q=books", true),
            &mut wire,
            |url, colour| {
                asked.set(Some((url.to_owned(), colour)));
                Some(b"PK book".to_vec())
            },
        );
        assert_eq!(
            asked.take(),
            Some(("https://example.org:8443/story?q=books".to_owned(), true))
        );
        assert!(head_of(&wire).starts_with("HTTP/1.1 200 OK"));
        assert!(head_of(&wire).contains("Content-Type: application/epub+zip"));
        assert!(wire.ends_with(b"\r\n\r\nPK book"));
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn a_reader_without_a_rendering_grant_is_refused_before_anything_is_made() {
        let token = "t".repeat(44);
        let root = granted("refused", &token);
        for request in [
            export(&"u".repeat(44), "https://example.org/story", false),
            export(&token, "https://192.168.1.4/admin", false),
            export(&token, "https://[fd7a:115c:a1e0::1]/admin", false),
            export(&token, "https://printer/status", false),
            export(&token, "https://example.org/story#private", false),
            export(&token, "http://example.org/story", false),
        ] {
            let mut wire = Vec::new();
            route_with(Some(&root), &request, &mut wire, |_, _| {
                panic!("nothing is made for a refused request")
            });
            assert!(
                head_of(&wire).starts_with("HTTP/1.1 403"),
                "{}",
                head_of(&wire)
            );
        }
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn turning_rendering_off_turns_export_off_with_it() {
        let token = "t".repeat(44);
        let root = granted("off", &token);
        std::fs::remove_dir_all(root.join("browser-pairings")).expect("revoke");
        let mut wire = Vec::new();
        route_with(
            Some(&root),
            &export(&token, "https://example.org/story", false),
            &mut wire,
            |_, _| panic!("a revoked grant makes nothing"),
        );
        assert!(head_of(&wire).starts_with("HTTP/1.1 403"));
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn no_book_or_one_too_large_for_the_reader_is_not_found_so_browse_makes_its_own() {
        let token = "t".repeat(44);
        let root = granted("unavailable", &token);
        for made in [None, Some(Vec::new()), Some(vec![0; MOST_BOOK + 1])] {
            let mut wire = Vec::new();
            route_with(
                Some(&root),
                &export(&token, "https://example.org/story", false),
                &mut wire,
                |_, _| made.clone(),
            );
            assert!(head_of(&wire).starts_with("HTTP/1.1 404"));
        }
        std::fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn only_public_addresses_are_ones_the_clipper_may_download_from() {
        for address in ["93.184.215.14", "2606:2800:21f:cb07:6820:80da:af6b:8b2c"] {
            assert!(public(address.parse().expect("an address")), "{address}");
        }
        for address in [
            "0.0.0.0",
            "10.0.0.2",
            "100.100.100.100",
            "127.0.0.1",
            "169.254.169.254",
            "172.31.1.2",
            "192.168.1.3",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "::ffff:192.168.1.3",
        ] {
            assert!(!public(address.parse().expect("an address")), "{address}");
        }
    }

    #[test]
    fn the_companion_is_asked_for_the_book_into_a_file_with_the_readers_colour() {
        let command = clip_command(
            Path::new("kobo"),
            "https://example.org/story",
            Path::new("book.epub"),
            true,
        );
        let arguments: Vec<_> = command
            .get_args()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            arguments,
            [
                "clip",
                "for-browse",
                "https://example.org/story",
                "--out",
                "book.epub",
                "--colour"
            ]
        );
    }
}
