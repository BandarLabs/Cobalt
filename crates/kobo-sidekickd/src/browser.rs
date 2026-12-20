//! Optional Chromium snapshots and live tabs. Only the reader paired for Browse has this
//! capability. In particular the short code used by Deck cannot invoke it.
pub mod export;
pub mod live;
use crate::http::{respond_json, Request};
use command_group::CommandGroup;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LIMIT: usize = 512 * 1024;
static RENDER: Mutex<()> = Mutex::new(());

fn destination(request: &Request, token: &str) -> Option<(String, Option<String>)> {
    if request.method != "POST" || token.len() != 44 || request.body.len() > 8192 {
        return None;
    }
    let json = kobo_json::parse(std::str::from_utf8(&request.body).ok()?).ok()?;
    if json.get("token")?.as_str()? != token {
        return None;
    }
    // The reader is paired with this computer by its owner, so a query or a
    // port is theirs to send. Whatever the page then loads is held to public
    // addresses by the renderer's proxy, not by refusing addresses here.
    let url = json.get("url")?.as_str()?;
    kobo_net::parse(url).ok()?;
    if url.len() > 4096 || url.contains('#') {
        return None;
    }
    let dimension = |name| {
        json.get(name)?
            .as_i64()
            .filter(|v| (320..=2400).contains(v) && v % 2 == 0)
    };
    let viewport = dimension("width")
        .zip(dimension("height"))
        .filter(|(w, h)| w * h <= 3 * 1024 * 1024)
        .map(|(w, h)| format!("{w}x{h}"));
    Some((url.to_owned(), viewport))
}

// Older readers all shared a token with no mode. Never infer a live grant
// from that credential or from a claim in a request.
fn paired_token(root: &std::path::Path, request: &Request, live: bool) -> Option<String> {
    use sha2::{Digest, Sha256};
    if request.method != "POST" || request.body.len() > 8192 {
        return None;
    }
    let body = kobo_json::parse(std::str::from_utf8(&request.body).ok()?).ok()?;
    let token = body.get("token")?.as_str()?;
    if token.len() != 44 {
        return None;
    }
    let key = format!("{:x}", Sha256::digest(token.as_bytes()));
    let grant = std::fs::read_to_string(root.join("browser-pairings").join(key)).ok();
    let granted = grant
        .as_deref()
        .and_then(|s| s.split_once('\n'))
        .is_some_and(|(mode, id)| {
            id.len() == 64
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && (mode == "live" || (!live && mode == "snapshot"))
        });
    let legacy = !live
        && !granted
        && std::fs::read_to_string(root.join("browser-token")).is_ok_and(|saved| saved == token);
    (granted || legacy).then(|| token.to_owned())
}

pub fn route(request: &Request, stream: &mut impl Write) {
    let url = crate::state::state_directory()
        .ok()
        .and_then(|dir| paired_token(&dir, request, false))
        .and_then(|token| destination(request, &token));
    let Some((url, viewport)) = url else {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    };
    if let Ok(_permit) = RENDER.try_lock() {
        if let Some(html) = render(&url, viewport.as_deref()) {
            if html.is_empty() {
                let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
                let _ = stream.flush();
                return;
            }
            let mime = if html.starts_with(b"CBP1") {
                "application/octet-stream"
            } else {
                "text/html; charset=utf-8"
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", html.len());
            let _ = stream.write_all(&html);
            let _ = stream.flush();
            return;
        }
    }
    respond_json(stream, 503, "Unavailable", "{}");
}

/// Node, found once and kept while it is still there.
static NODE: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// The command that starts the renderer: Node by its whole path, told
/// which browser to drive.
///
/// The helper is usually started from the Mac app, whose PATH has none of
/// the folders Node is installed in, so `node` by name was not found and
/// Browse saw every page as unavailable. Node is looked for where its
/// installers put it, once, and looked for again only after it has gone,
/// so one installed while the helper runs is found at the next page. The
/// browser is found by the same rules the companion reports with and passed
/// on, so the renderer drives the browser the owner was told about.
pub(crate) fn renderer() -> Option<Command> {
    let node = {
        let mut known = NODE.lock().ok()?;
        if known.as_ref().is_none_or(|node| !node.is_file()) {
            *known = kobo_abi::programs::node();
        }
        known.clone()?
    };
    let mut command = Command::new(node);
    if std::env::var_os("KOBO_CHROMIUM").is_none() {
        if let Some(browser) = kobo_abi::programs::chromium() {
            command.env("KOBO_CHROMIUM", browser);
        }
    }
    Some(command)
}

fn render(url: &str, viewport: Option<&str>) -> Option<Vec<u8>> {
    let html = run_renderer(
        url,
        &[("KOBO_VIEWPORT", viewport.unwrap_or_default())],
        LIMIT,
        Duration::from_secs(12),
    )?;
    (html.is_empty() || html.starts_with(b"<html") || html.starts_with(b"CBP1")).then_some(html)
}

/// The most a whole page for the clipper may be, with the line in front
/// that says where it ended. The renderer keeps the page itself to 4 MiB.
const ARTICLE_LIMIT: usize = 4 * 1024 * 1024 + 8192;

/// `kobo-sidekickd --read-page URL --out FILE`: the page as Chrome shows it,
/// for `kobo clip` making a book that Export to Reader in Browse asked for.
///
/// It answers the way the clipper reads any page reader: the page in the
/// file, then the address the page ended at and its status on the output.
/// Only a page that loaded with a success status is written, so `status
/// 200` is all it ever says; any other ends with an error and the
/// clipper keeps what its own download found.
///
/// # Errors
///
/// When Node or a browser is missing, the page did not load, or the file
/// could not be written.
pub fn read_page(address: &str, out: &std::path::Path) -> Result<(), String> {
    let page = run_renderer(
        address,
        &[("KOBO_ARTICLE", "1")],
        ARTICLE_LIMIT,
        Duration::from_secs(20),
    )
    .ok_or("the page did not load in the browser")?;
    let (ended_at, html) = split_page(&page).ok_or("the page did not load in the browser")?;
    std::fs::write(out, html).map_err(|error| format!("{}: {error}", out.display()))?;
    println!("{ended_at}\nstatus 200");
    Ok(())
}

/// The address a whole page ended at and the page, from the renderer's
/// answer: the address on the first line, the page after it.
fn split_page(answer: &[u8]) -> Option<(&str, &[u8])> {
    let end = answer.iter().position(|byte| *byte == b'\n')?;
    let ended_at = std::str::from_utf8(&answer[..end]).ok()?;
    let html = &answer[end + 1..];
    (ended_at.starts_with("https://") && !html.is_empty()).then_some((ended_at, html))
}

/// Runs the renderer for `url` with `settings` in its environment and
/// returns what it printed, at most `limit` bytes, if it finished within
/// `patience`.
fn run_renderer(
    url: &str,
    settings: &[(&str, &str)],
    limit: usize,
    patience: Duration,
) -> Option<Vec<u8>> {
    let mut command = renderer()?;
    command
        .args(["-e", include_str!("render.cjs")])
        .env("KOBO_SNAPSHOT_STDIN", "1")
        .envs(settings.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.group_spawn().ok()?;
    let sent = child.inner().stdin.take()?.write_all(url.as_bytes());
    let stdout = child.inner().stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut html = Vec::new();
        stdout.take(limit as u64 + 1).read_to_end(&mut html).ok()?;
        (html.len() <= limit).then_some(html)
    });
    let deadline = Instant::now() + patience;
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
    fn live_rendering_requires_a_current_live_grant() {
        use sha2::{Digest, Sha256};
        let dir = std::env::temp_dir().join(format!("sidekick-grants-{}", std::process::id()));
        let grants = dir.join("browser-pairings");
        std::fs::create_dir_all(&grants).unwrap();
        let token = "x".repeat(44);
        let request = super::Request {
            method: "POST".into(),
            target: "/browser/live".into(),
            body: format!(r#"{{"token":"{token}","live":true}}"#).into_bytes(),
        };
        let allowed = |live| super::paired_token(&dir, &request, live).is_some();
        std::fs::write(dir.join("browser-token"), &token).unwrap();
        assert!(allowed(false) && !allowed(true));
        std::fs::remove_file(dir.join("browser-token")).unwrap();
        let grant = grants.join(format!("{:x}", Sha256::digest(token.as_bytes())));
        let id = "a".repeat(64);
        std::fs::write(&grant, format!("snapshot\n{id}")).unwrap();
        assert!(allowed(false) && !allowed(true));
        std::fs::write(&grant, format!("live\n{id}")).unwrap();
        assert!(allowed(false) && allowed(true));
        std::fs::remove_file(grant).unwrap();
        assert!(!allowed(false) && !allowed(true));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_renderer_looks_for_every_browser_the_companion_reports() {
        // The companion says a browser was found by the Rust list; the
        // renderer falls back on its own list, so each browser has to be in
        // both or the owner is told it works when it does not.
        let renderer = include_str!("render.cjs");
        for browser in kobo_abi::programs::MAC_BROWSERS {
            let (bundle, _) = browser.split_once('/').expect("an app bundle");
            assert!(renderer.contains(bundle), "{bundle} is not in render.cjs");
        }
        for program in kobo_abi::programs::FLATPAK_BROWSERS {
            assert!(renderer.contains(program), "{program} is not in render.cjs");
        }
        for program in [
            "msedge.exe",
            "brave.exe",
            "chrome.exe",
            "/usr/bin/brave-browser",
            "/opt/google/chrome/chrome",
        ] {
            assert!(renderer.contains(program), "{program} is not in render.cjs");
        }
    }

    #[test]
    fn a_whole_page_for_the_clipper_comes_with_the_address_it_ended_at() {
        let answer = b"https://example.org/story/\n<html><body>Story</body></html>";
        assert_eq!(
            split_page(answer),
            Some((
                "https://example.org/story/",
                &b"<html><body>Story</body></html>"[..]
            ))
        );
        assert_eq!(split_page(b""), None);
        assert_eq!(split_page(b"https://example.org/\n"), None);
        assert_eq!(split_page(b"<html>no address</html>"), None);
    }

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
            destination(&page, &token),
            Some(("https://example.org/".into(), None))
        );
        assert!(destination(&page, &"b".repeat(44)).is_none());
        for (w, h, expected) in [
            (1072, 1172, Some("1072x1172")),
            (1073, 1172, None),
            (2400, 2400, None),
            (0, 1172, None),
        ] {
            let mut screen = request("https://example.org/");
            screen.body.pop();
            screen
                .body
                .extend(format!(r#","width":{w},"height":{h}}}"#).as_bytes());
            assert_eq!(destination(&screen, &token).unwrap().1.as_deref(), expected);
        }
        for url in [
            "https://example.org/?category=science",
            "https://example.org:8443/",
        ] {
            assert_eq!(
                destination(&request(url), &token),
                Some((url.into(), None)),
                "{url}"
            );
        }
        for url in [
            "http://example.org",
            "https://me@example.org",
            "file:///tmp/page",
            "https://example.org/#secret",
        ] {
            assert!(destination(&request(url), &token).is_none());
        }
    }
}
