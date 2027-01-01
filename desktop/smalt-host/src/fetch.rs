//! Files that somebody wants to keep.

use crate::names::safe;
use crate::tab::Wish;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use ureq::http::{header, Uri};

const TURNS: usize = 10;
const PATIENCE: Duration = Duration::from_secs(30);
/// More than this is not held in memory.
pub const MOST_HELD: u64 = 64 << 20;

/// A file in the folder where nothing is yet. It has its name at once, so that
/// two that come together do not take the same.
struct Place {
    file: PathBuf,
    part: PathBuf,
    is_done: bool,
}
impl Place {
    fn new(folder: &Path, name: &str) -> io::Result<(Place, File)> {
        fs::create_dir_all(folder)?;
        let name = safe(name);
        let (base, end) = match name.rsplit_once('.') {
            Some((base, end)) if !base.is_empty() => (base.to_string(), format!(".{end}")),
            _ => (name, String::new()),
        };
        for n in 1..10_000 {
            let file = folder.join(match n {
                1 => format!("{base}{end}"),
                _ => format!("{base} {n}{end}"),
            });
            match File::create_new(&file) {
                Ok(_) => {
                    let part = file.with_file_name(format!("{base} {n}{end}.part"));
                    // What lies there may be somebody's, or lead elsewhere.
                    match File::create_new(&part) {
                        Ok(to) => {
                            let is_done = false;
                            return Ok((
                                Place {
                                    file,
                                    part,
                                    is_done,
                                },
                                to,
                            ));
                        }
                        Err(e) => {
                            let _ = fs::remove_file(&file);
                            if e.kind() != io::ErrorKind::AlreadyExists {
                                return Err(e);
                            }
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
    fn done(mut self) -> io::Result<PathBuf> {
        fs::rename(&self.part, &self.file)?;
        self.is_done = true;
        Ok(self.file.clone())
    }
}
/// What was not finished is not left lying about.
impl Drop for Place {
    fn drop(&mut self) {
        if !self.is_done {
            let _ = fs::remove_file(&self.part);
            let _ = fs::remove_file(&self.file);
        }
    }
}
/// Puts down something that is already here.
pub fn keep(folder: &Path, name: &str, body: &[u8]) -> io::Result<PathBuf> {
    let (place, mut to) = Place::new(folder, name)?;
    to.write_all(body)?;
    place.done()
}

fn wrong(why: impl ToString) -> io::Error {
    io::Error::other(why.to_string())
}
type Answer = ureq::http::Response<ureq::Body>;
/// Asks for it, and goes wherever the site says it is now.
// The engine has the same one, which newer versions of it advise against.
#[allow(deprecated)]
fn asked(wish: &Wish) -> io::Result<(Answer, String)> {
    let checks = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(checks)
        .max_redirects(0)
        .http_status_as_error(false)
        .https_only(true)
        .timeout_connect(Some(PATIENCE))
        .timeout_recv_response(Some(PATIENCE))
        .build()
        .into();
    let site = |url: &str| crate::address::host(url).to_lowercase();
    let first = site(&wish.url);
    let mut url = wish.url.clone();
    for _ in 0..TURNS {
        let mut r = agent.get(&url).header(header::USER_AGENT, &wish.agent);
        // What the first site has given is not for the next one.
        if !wish.cookies.is_empty() && site(&url) == first {
            r = r.header(header::COOKIE, &wish.cookies);
        }
        let answer = r.call().map_err(wrong)?;
        let status = answer.status();
        let to = answer.headers().get(header::LOCATION);
        match to.and_then(|v| v.to_str().ok()) {
            Some(to) if status.is_redirection() => {
                url = further(&url, to).ok_or_else(|| wrong("the site leads nowhere"))?
            }
            _ if status.is_success() => return Ok((answer, url)),
            _ => {
                return Err(wrong(format!(
                    "the site answered with error {}",
                    status.as_u16()
                )))
            }
        }
    }
    Err(wrong("the site leads around in a circle"))
}
/// Where `to` leads from `url`, if that is still a safe way.
fn further(url: &str, to: &str) -> Option<String> {
    let from: Uri = url.parse().ok()?;
    let site = from.authority()?;
    let to = match to {
        t if t.starts_with("//") => format!("https:{t}"),
        t if t.starts_with('/') => format!("https://{site}{t}"),
        t if has_way(t) => t.to_string(),
        t if t.starts_with('?') => format!("https://{site}{}{t}", from.path()),
        t => {
            let folder = from.path().rsplit_once('/').map_or("", |p| p.0);
            format!("https://{site}{folder}/{t}")
        }
    };
    to.to_lowercase().starts_with("https://").then_some(to)
}
/// Whether it begins with what an address begins with. One may also be a part
/// of another, as in `login?next=https://a.example/`.
fn has_way(t: &str) -> bool {
    let is_way = |w: &str| {
        w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    };
    t.split_once("://")
        .is_some_and(|(w, _)| !w.is_empty() && is_way(w))
}
/// The name that the site gives it, or the last part of its address.
fn named(wish: &Wish, url: &str, said: Option<&str>) -> String {
    if !wish.name.is_empty() {
        return wish.name.clone();
    }
    let parts = || said.unwrap_or("").split(';').map(str::trim);
    let of = |start: &str| {
        parts().find_map(|p| {
            let (name, value) = p.split_once('=')?;
            name.eq_ignore_ascii_case(start)
                .then(|| value.trim_matches('"').to_string())
        })
    };
    let long = of("filename*").and_then(|v| Some(plain(v.splitn(3, '\'').nth(2)?)));
    let way = url.split(['?', '#']).next().unwrap_or("");
    let last = way.splitn(4, '/').nth(3).and_then(|w| w.rsplit('/').next());
    long.or_else(|| of("filename"))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| plain(last.unwrap_or("")))
}
/// Without the escapes of an address.
fn plain(text: &str) -> String {
    let (mut out, mut rest) = (Vec::new(), text.as_bytes());
    while let [first, more @ ..] = rest {
        let two = more.get(..2).and_then(|t| std::str::from_utf8(t).ok());
        let byte = two.and_then(|t| u8::from_str_radix(t, 16).ok());
        (_, rest) = match (first, byte) {
            (b'%', Some(b)) => (out.push(b), &more[2..]),
            _ => (out.push(*first), more),
        };
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// Fetches it into the folder. `tells` how much of how much there is, until
/// `is_over` says that nobody wants it any more.
pub fn fetch(
    wish: &Wish,
    folder: &Path,
    is_over: &AtomicBool,
    tells: &mut dyn FnMut(u64, Option<u64>),
) -> io::Result<PathBuf> {
    let (answer, url) = asked(wish)?;
    let said = answer.headers().get(header::CONTENT_DISPOSITION);
    let name = named(wish, &url, said.and_then(|v| v.to_str().ok()));
    let all = answer.body().content_length();
    let (place, mut to) = Place::new(folder, &name)?;
    let mut from = answer.into_body().into_reader();
    let (mut room, mut have) = (vec![0; 1 << 16], 0);
    loop {
        if is_over.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = from.read(&mut room)?;
        if n == 0 {
            break;
        }
        to.write_all(&room[..n])?;
        have += n as u64;
        tells(have, all);
    }
    place.done()
}
/// Fetches it to hold it, and says what kind of thing it is.
pub fn held(wish: &Wish) -> io::Result<(Vec<u8>, String)> {
    let (answer, _) = asked(wish)?;
    let kind = answer.headers().get(header::CONTENT_TYPE);
    let kind = kind.and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let mut all = Vec::new();
    let from = answer.into_body().into_reader();
    from.take(MOST_HELD + 1).read_to_end(&mut all)?;
    match all.len() as u64 > MOST_HELD {
        true => Err(wrong("it is too large")),
        false => Ok((all, kind)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_never_takes_the_place_of_another() {
        let folder = std::env::temp_dir().join(format!("smalt-fetch-{}", std::process::id()));
        let names: Vec<PathBuf> = ["a.tar.gz", "a.tar.gz", ".profile", "../x"]
            .iter()
            .map(|n| keep(&folder, n, n.as_bytes()).unwrap())
            .collect();
        let are: Vec<&str> = names
            .iter()
            .map(|n| n.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(are, ["a.tar.gz", "a.tar 2.gz", "profile", "_x"]);
        assert_eq!(fs::read(&names[1]).unwrap(), b"a.tar.gz");
        let (place, _) = Place::new(&folder, "half.iso").unwrap();
        drop(place);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 4);
        // Nor does what is not finished yet, not even through a link.
        let other = folder.join("other");
        fs::write(&other, "mine").unwrap();
        std::os::unix::fs::symlink(&other, folder.join("r 1.pdf.part")).unwrap();
        let file = keep(&folder, "r.pdf", b"new").unwrap();
        assert_eq!(file.file_name().unwrap(), "r 2.pdf");
        assert_eq!(fs::read(&other).unwrap(), b"mine");
        assert!(!folder.join("r.pdf").exists());
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn it_is_named_by_the_site_or_else_by_its_address() {
        let of = |said: &str| {
            named(
                &Wish::default(),
                "https://a.example/b/c%20d.pdf?x=/y",
                Some(said),
            )
        };
        assert_eq!(of("attachment; filename=\"r.pdf\""), "r.pdf");
        assert_eq!(
            of("attachment; filename=r.pdf; filename*=UTF-8''%C3%A4.pdf"),
            "ä.pdf"
        );
        assert_eq!(of("attachment"), "c d.pdf");
        assert_eq!(named(&Wish::default(), "https://a.example", None), "");
        let mine = Wish {
            name: "mine".into(),
            ..Wish::default()
        };
        assert_eq!(named(&mine, "https://a.example/b", None), "mine");
        assert_eq!(plain("100%"), "100%");
        assert_eq!(plain("%zz%41"), "%zzA");
    }
    #[test]
    fn it_goes_on_only_over_a_safe_way() {
        let from = "https://a.example/b/c?d";
        for (to, is) in [
            ("/x", Some("https://a.example/x")),
            ("x?y", Some("https://a.example/b/x?y")),
            ("?x=1", Some("https://a.example/b/c?x=1")),
            (
                "x?next=https://b.example/",
                Some("https://a.example/b/x?next=https://b.example/"),
            ),
            ("//b.example/x", Some("https://b.example/x")),
            ("https://b.example/", Some("https://b.example/")),
            ("http://b.example/", None),
            ("file:///etc/passwd", None),
        ] {
            assert_eq!(further(from, to).as_deref(), is, "{to}");
        }
    }
}
