//! Optional Chromium snapshots. Only the reader paired for Browse has this
//! capability. In particular the short code used by Deck cannot invoke it.
use crate::http::{respond_json, Request};
use command_group::CommandGroup;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LIMIT: usize = 512 * 1024;
static RENDER: Mutex<()> = Mutex::new(());

fn destination(request: &Request, token: &str) -> Option<String> {
    if request.method != "POST" || token.len() != 44 || request.body.len() > 8192 {
        return None;
    }
    let json = kobo_json::parse(std::str::from_utf8(&request.body).ok()?).ok()?;
    if json.get("token")?.as_str()? != token {
        return None;
    }
    let url = json.get("url")?.as_str()?;
    let address = kobo_net::parse(url).ok()?;
    (address.port == 443 && url.len() <= 4096 && !url.contains(['#', '?'])).then(|| url.to_owned())
}

pub fn route(request: &Request, stream: &mut impl Write) {
    let url = crate::state::state_directory()
        .ok()
        .and_then(|dir| std::fs::read_to_string(dir.join("browser-token")).ok())
        .and_then(|token| destination(request, &token));
    let Some(url) = url else {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    };
    if let Ok(_permit) = RENDER.try_lock() {
        if let Some(html) = render(&url) {
            if html.is_empty() {
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
                let _ = stream.flush();
                return;
            }
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", html.len());
            let _ = stream.write_all(&html);
            let _ = stream.flush();
            return;
        }
    }
    respond_json(stream, 503, "Unavailable", "{}");
}

fn render(url: &str) -> Option<Vec<u8>> {
    let mut child = Command::new(std::env::var_os("KOBO_NODE").unwrap_or_else(|| "node".into()))
        .args(["-e", include_str!("render.cjs")])
        .env("KOBO_SNAPSHOT_STDIN", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .group_spawn()
        .ok()?;
    let sent = child.inner().stdin.take()?.write_all(url.as_bytes());
    let stdout = child.inner().stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut html = Vec::new();
        stdout.take(LIMIT as u64 + 1).read_to_end(&mut html).ok()?;
        (html.is_empty() || (html.len() <= LIMIT && html.starts_with(b"<html"))).then_some(html)
    });
    let deadline = Instant::now() + Duration::from_secs(12);
    while sent.is_ok() && Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return reader.join().ok()?,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            _ => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_browser_pairing_can_request_an_https_page() {
        let token = "a".repeat(44);
        let request = |url: &str| Request {
            method: "POST".into(),
            target: "/browser/render".into(),
            body: format!(r#"{{"token":"{token}","url":"{url}"}}"#).into_bytes(),
        };
        let page = request("https://example.org/");
        assert_eq!(
            destination(&page, &token).as_deref(),
            Some("https://example.org/")
        );
        assert!(destination(&page, &"b".repeat(44)).is_none());
        for url in [
            "http://example.org",
            "https://me@example.org",
            "https://example.org:8443",
            "file:///tmp/page",
            "https://example.org/#secret",
            "https://example.org/?private=1",
        ] {
            assert!(destination(&request(url), &token).is_none());
        }
    }
}
