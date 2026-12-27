//! What sites have sent and said may be used again, from one visit to the next.
//!
//! [`crate::fresh`] keeps style sheets, scripts, fonts and small pictures in
//! memory while Browse is open. Here they are also written to the reader's
//! storage, one file for each site in front, so that a site somebody reads
//! every morning does not send its design every morning. The file is read as
//! soon as a page of the site is asked for, which is quicker than its server.
//!
//! It lies where whoever has the reader on a cable can see it, so nothing that
//! was meant for one reader gets here: no answer that came with a cookie or is
//! `private`, and nothing that is neither design nor program. It goes when the
//! cookies go, since a file can have a mark in it that tells one reader from
//! another.

use crate::fresh::{Fresh, Kept, LONG_ENOUGH};
use kobo_page::digest::{digest, Sha};
use kobo_page::url::Url;
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreResult};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant, SystemTime};

/// Where it is written which files there are.
pub(crate) const KEY: &str = "shelved";
const PREFIX: &str = "shelved-";
/// How what is written begins. Another way of writing it gets another number.
const HEAD: &[u8] = b"shelved 2\n";
/// For one site. Reading it takes the reader a fifth of a second.
const ONE_SITE: usize = 3 << 20;
/// For all of them.
const ALL: u64 = 32 << 20;
/// How long a page is left alone before its files are written, and how long a
/// site waits after that. The flash wears.
const AFTER: Duration = Duration::from_secs(5);
const BETWEEN: Duration = Duration::from_secs(60);

struct Known {
    name: String,
    /// In seconds since 1970.
    used: u64,
    size: u64,
}

#[derive(Default)]
struct Site {
    /// Its file has been read, or there is none.
    is_read: bool,
    written: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Shelved {
    /// `None` until the reader has said which there are.
    known: Option<Vec<Known>>,
    sites: HashMap<String, Site>,
    /// The site that was asked for before that.
    waits: Option<String>,
    reads: Vec<(String, ShelfDownload)>,
    writes: Option<ShelfUpload>,
    /// All is to go, also what there is not known of yet.
    is_cleared: bool,
    /// There was no room, so nothing more is written until Browse is opened
    /// again.
    is_full: bool,
}

fn seconds(at: SystemTime) -> u64 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Which sites somebody visits is not said in the names of files.
fn name(front: &str) -> String {
    let mut name = String::from(PREFIX);
    for byte in &digest(Sha::S256, front.as_bytes())[..16] {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

impl Shelved {
    pub(crate) fn is_theirs(name: &str) -> bool {
        name.starts_with(PREFIX)
    }

    pub(crate) fn start(context: &mut Context) {
        context.store().load(KEY);
    }

    /// The reader has said which files there are.
    pub(crate) fn opened(&mut self, context: &mut Context, value: Option<&[u8]>) {
        let known = value.and_then(read_known).unwrap_or_default();
        if std::mem::take(&mut self.is_cleared) {
            for one in known {
                context.shelf().remove(one.name);
            }
            self.known = Some(Vec::new());
            context.store().forget(KEY);
            return;
        }
        self.known = Some(known);
        if let Some(front) = self.waits.take() {
            self.ask(context, front);
        }
    }

    /// A page at this address has been asked for.
    pub(crate) fn ready(&mut self, context: &mut Context, url: &str) {
        let Some(url) = Url::parse(url, None) else {
            return;
        };
        self.ask(context, url.origin());
    }

    fn ask(&mut self, context: &mut Context, front: String) {
        let Some(known) = &mut self.known else {
            self.waits = Some(front);
            return;
        };
        let site = self.sites.entry(front.clone()).or_default();
        if std::mem::replace(&mut site.is_read, true) {
            return;
        }
        let name = name(&front);
        let Some(at) = known.iter().position(|k| k.name == name) else {
            return;
        };
        // The last one used is the last in the list.
        let mut one = known.remove(at);
        one.used = seconds(SystemTime::now());
        known.push(one);
        let mut read = ShelfDownload::new(name).at_most(2 * ONE_SITE);
        read.start(context);
        self.reads.push((front, read));
    }

    /// An answer for one of the files.
    pub(crate) fn heard(
        &mut self,
        context: &mut Context,
        fresh: &mut Fresh,
        name: &str,
        result: &StoreResult,
    ) {
        if let Some(at) = self.reads.iter().position(|r| r.1.name() == name) {
            match self.reads[at].1.advance(context, result) {
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
                ShelfProgress::Done => {
                    let (front, read) = self.reads.remove(at);
                    fresh.join(decode(&front, read.bytes()).unwrap_or_default());
                }
                ShelfProgress::Failed(_) => {
                    self.reads.remove(at);
                    self.forget(context, name);
                }
            }
            return;
        }
        let Some(write) = self.writes.as_mut().filter(|w| w.name() == name) else {
            return;
        };
        match write.advance(context, result) {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
            ShelfProgress::Done => self.writes = None,
            ShelfProgress::Failed(_) => {
                self.writes = None;
                self.is_full = true;
                self.forget(context, name);
            }
        }
    }

    /// Writes down what the site in front has sent, once it sends no more or
    /// when there is no later.
    pub(crate) fn keep(&mut self, context: &mut Context, fresh: &mut Fresh, now: bool) {
        if self.is_full || self.writes.is_some() || !self.reads.is_empty() {
            return;
        }
        let Some(known) = &mut self.known else {
            return;
        };
        let sites = &mut self.sites;
        let may = |front: &str| {
            let site = sites.get(front);
            let waits = |s: &Site| s.written.is_some_and(|at| at.elapsed() < BETWEEN);
            now || !site.is_some_and(waits)
        };
        let Some(front) = fresh.owes(if now { Duration::ZERO } else { AFTER }, may) else {
            return;
        };
        let Some(bytes) = encode(&front, fresh) else {
            return;
        };
        let name = name(&front);
        let site = sites.entry(front).or_default();
        (site.is_read, site.written) = (true, Some(Instant::now()));
        known.retain(|k| k.name != name);
        known.push(Known {
            name: name.clone(),
            used: seconds(SystemTime::now()),
            size: bytes.len() as u64,
        });
        while known.iter().map(|k| k.size).sum::<u64>() > ALL {
            context.shelf().remove(known.remove(0).name);
        }
        // First, so that no file is ever there that nobody knows of.
        context.store().save(KEY, write_known(known));
        let mut write = ShelfUpload::new(name, bytes);
        write.start(context);
        self.writes = Some(write);
    }

    fn forget(&mut self, context: &mut Context, name: &str) {
        context.shelf().remove(name);
        if let Some(known) = &mut self.known {
            known.retain(|k| k.name != name);
            context.store().save(KEY, write_known(known));
        }
    }

    pub(crate) fn clear(&mut self, context: &mut Context) {
        self.reads.clear();
        self.writes = None;
        self.waits = None;
        self.sites.clear();
        match &mut self.known {
            Some(known) => {
                for one in known.drain(..) {
                    context.shelf().remove(one.name);
                }
                context.store().forget(KEY);
            }
            None => self.is_cleared = true,
        }
    }
}

fn write_known(known: &[Known]) -> Vec<u8> {
    let mut out = String::new();
    for k in known {
        let _ = writeln!(out, "{} {} {}", k.name, k.used, k.size);
    }
    out.into_bytes()
}
fn read_known(bytes: &[u8]) -> Option<Vec<Known>> {
    let lines = std::str::from_utf8(bytes).ok()?.lines();
    let line = |l: &str| {
        let mut parts = l.split(' ');
        let name = parts.next().filter(|n| Shelved::is_theirs(n))?.to_owned();
        let mut number = || parts.next()?.parse().ok();
        Some(Known {
            name,
            used: number()?,
            size: number()?,
        })
    };
    let mut all: Vec<Known> = lines.filter_map(line).collect();
    all.sort_by_key(|k| k.used);
    Some(all)
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    let length = u32::try_from(bytes.len()).expect("no answer is that long");
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(bytes);
}
fn put_all(out: &mut Vec<u8>, headers: &[(String, String)]) {
    put(out, &[u8::try_from(headers.len()).unwrap_or(0)]);
    for (name, value) in headers.iter().take(255) {
        put(out, name.as_bytes());
        put(out, value.as_bytes());
    }
}

/// All of a site that may be written, up to its share. `None` when there is
/// nothing.
fn encode(front: &str, fresh: &Fresh) -> Option<Vec<u8>> {
    let mut out = HEAD.to_vec();
    put(&mut out, front.as_bytes());
    let empty = out.len();
    let now = SystemTime::now();
    for kept in fresh.of_site(front) {
        let left = kept.left().unwrap_or_default();
        if left < LONG_ENOUGH && !kept.is_of_use_later() {
            continue;
        }
        if out.len() + kept.size() > ONE_SITE || kept.answer.headers.len() > 255 {
            continue;
        }
        put(&mut out, kept.key.url.as_bytes());
        put(&mut out, kept.key.from.as_bytes());
        put(&mut out, &[u8::from(kept.key.credentials), kept.rank]);
        put_all(&mut out, &kept.key.headers);
        put(&mut out, &seconds(now).to_le_bytes());
        put(&mut out, &seconds(now + left).to_le_bytes());
        put(&mut out, kept.answer.url.as_bytes());
        put_all(&mut out, &kept.answer.headers);
        put(&mut out, &kept.answer.body);
    }
    (out.len() > empty).then_some(out)
}

struct From<'a>(&'a [u8]);

impl<'a> From<'a> {
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let (length, rest) = self.0.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
        let (bytes, rest) = rest.split_at_checked(length)?;
        self.0 = rest;
        Some(bytes)
    }
    fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }
    fn number(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes()?.try_into().ok()?))
    }
    fn headers(&mut self) -> Option<Vec<(String, String)>> {
        let count = *self.bytes()?.first()?;
        (0..count)
            .map(|_| Some((self.text()?, self.text()?)))
            .collect()
    }
}

/// What is still of use in a file. `None` when it is not one of these, or of
/// another site.
fn decode(front: &str, bytes: &[u8]) -> Option<Vec<Kept>> {
    let mut from = From(bytes.strip_prefix(HEAD)?);
    if from.bytes()? != front.as_bytes() {
        return None;
    }
    let now = seconds(SystemTime::now());
    let mut all = Vec::new();
    while !from.0.is_empty() {
        let (url, asks) = (from.text()?, from.text()?);
        let &[credentials, rank] = from.bytes()? else {
            return None;
        };
        let headers = from.headers()?;
        let (written, until) = (from.number()?, from.number()?);
        let (address, said) = (from.text()?, from.headers()?);
        let body = from.bytes()?;
        // A clock that has been set back cannot say how old anything is.
        if written > now {
            continue;
        }
        let key = crate::fresh::Key {
            front: front.to_owned(),
            url,
            from: asks,
            credentials: credentials == 1,
            headers,
        };
        let answer = crate::jar::Answer {
            status: 200,
            url: address,
            headers: said,
            body: body.to_vec(),
        };
        let left = Duration::from_secs(until.saturating_sub(now));
        let kept = Kept::again(key, answer, left, rank);
        if kept.is_of_use() {
            all.push(kept);
        }
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fresh::Key;
    use crate::jar::Answer;
    use kobo_page::net::Rank;
    use kobo_page::net::Request;

    const ONE: &str = "https://one.example";

    fn answer(headers: &[(&str, &str)], size: usize) -> Answer {
        let own = |h: &(&str, &str)| (h.0.to_owned(), h.1.to_owned());
        Answer {
            status: 200,
            url: "https://one.example/a.css".into(),
            headers: headers.iter().map(own).collect(),
            body: (0..=250).cycle().take(size).collect(),
        }
    }
    fn key(front: &str, url: &str) -> Key {
        Key::of(front, &Request::get(url)).unwrap()
    }
    const DAY: (&str, &str) = ("Cache-Control", "public, max-age=86400");
    const CSS: (&str, &str) = ("Content-Type", "text/css; charset=utf-8");

    #[test]
    fn what_is_written_for_a_site_comes_back_as_it_was() {
        let mut fresh = Fresh::default();
        let of = key(ONE, "https://cdn.example/a.css");
        fresh.keep(of.clone(), &answer(&[DAY, CSS], 5000), false, Rank::Usual);
        let bytes = encode(ONE, &fresh).unwrap();
        let mut next = Fresh::default();
        next.join(decode(ONE, &bytes).unwrap());
        let (then, now) = (fresh.find(&of).unwrap(), next.find(&of).unwrap());
        assert_eq!((then.body, then.headers), (now.body, now.headers));
        assert!(decode("https://two.example", &bytes).is_none());
        assert!(encode("https://two.example", &fresh).is_none());
        // Half of a file is no file, wherever it ends.
        for end in 0..bytes.len() {
            let half = decode(ONE, &bytes[..end]);
            assert!(half.is_none_or(|all| all.is_empty()), "{end}");
        }
    }

    #[test]
    fn what_was_meant_for_one_reader_or_not_for_long_is_not_written() {
        let kind = |k: &'static str| ("Content-Type", k);
        for other in [
            vec![DAY, CSS, ("Set-Cookie", "a=1")],
            vec![CSS, ("Cache-Control", "private, max-age=86400")],
            vec![CSS, ("Cache-Control", "max-age=300")],
            vec![DAY, kind("application/json")],
            vec![DAY, kind("text/html")],
            vec![DAY],
        ] {
            let mut fresh = Fresh::default();
            fresh.keep(
                key(ONE, "https://one.example/a"),
                &answer(&other, 9),
                false,
                Rank::Usual,
            );
            assert!(encode(ONE, &fresh).is_none(), "{other:?}");
            assert!(fresh.owes(Duration::ZERO, |_| true).is_none(), "{other:?}");
        }
        for fits in [
            "text/javascript",
            "application/javascript",
            "font/woff2",
            "image/svg+xml",
        ] {
            let mut fresh = Fresh::default();
            fresh.keep(
                key(ONE, "https://one.example/a"),
                &answer(&[DAY, kind(fits)], 9),
                false,
                Rank::Usual,
            );
            assert_eq!(
                fresh.owes(Duration::ZERO, |_| true).as_deref(),
                Some(ONE),
                "{fits}"
            );
        }
    }

    #[test]
    fn a_site_writes_what_was_used_last_and_no_more_than_its_share() {
        let mut fresh = Fresh::with_room(32 << 20, 1 << 20);
        for n in 0..8 {
            let of = key(ONE, &format!("https://one.example/{n}.css"));
            fresh.keep(of, &answer(&[DAY, CSS], 1 << 20), false, Rank::Usual);
        }
        let bytes = encode(ONE, &fresh).unwrap();
        assert!(bytes.len() <= ONE_SITE);
        let urls: Vec<_> = decode(ONE, &bytes)
            .unwrap()
            .into_iter()
            .map(|k| k.key.url)
            .collect();
        assert_eq!(
            urls,
            ["https://one.example/7.css", "https://one.example/6.css"]
        );
    }

    #[test]
    fn what_a_page_cannot_be_shown_without_is_written_before_anything_else() {
        let mut fresh = Fresh::with_room(32 << 20, 1 << 20);
        let all = [
            Rank::First,
            Rank::Later,
            Rank::Font,
            Rank::Usual,
            Rank::First,
        ];
        for (n, rank) in all.into_iter().enumerate() {
            let of = key(ONE, &format!("https://one.example/{n}"));
            fresh.keep(of, &answer(&[DAY, CSS], 900 << 10), false, rank);
        }
        let read = |fresh: &Fresh| {
            let all = decode(ONE, &encode(ONE, fresh).unwrap()).unwrap();
            all.iter().map(|k| k.key.url.clone()).collect::<Vec<_>>()
        };
        let kept = ["4", "0", "2"].map(|n| format!("https://one.example/{n}"));
        assert_eq!(read(&fresh), kept);
        // They have their places also after they have been read again.
        let mut next = Fresh::with_room(32 << 20, 1 << 20);
        next.join(decode(ONE, &encode(ONE, &fresh).unwrap()).unwrap());
        assert_eq!(read(&next), kept);
    }

    #[test]
    fn a_name_that_a_site_no_longer_uses_makes_room_for_those_it_uses() {
        let mut fresh = Fresh::with_room(32 << 20, 1 << 20);
        let of = |n: u32| key(ONE, &format!("https://one.example/{n}"));
        for n in 0..3 {
            fresh.keep(of(n), &answer(&[DAY, CSS], 900 << 10), false, Rank::First);
        }
        let mut next = Fresh::with_room(32 << 20, 1 << 20);
        next.join(decode(ONE, &encode(ONE, &fresh).unwrap()).unwrap());
        next.keep(of(9), &answer(&[DAY, CSS], 900 << 10), false, Rank::Usual);
        assert!(next.find(&of(0)).is_some());
        let all = decode(ONE, &encode(ONE, &next).unwrap()).unwrap();
        let urls: Vec<_> = all.iter().map(|k| k.key.url.as_str()).collect();
        assert_eq!(urls[..2], [of(0).url, of(9).url]);
    }

    #[test]
    fn what_is_cleared_before_the_list_has_come_goes_when_it_comes() {
        let known = [Known {
            name: name(ONE),
            used: 1,
            size: 9,
        }];
        let mut shelved = Shelved::default();
        let mut context = Context::default();
        shelved.ready(&mut context, "https://one.example/a");
        shelved.clear(&mut context);
        assert!(context.take_commands().is_empty());
        shelved.opened(&mut context, Some(&write_known(&known)));
        let said = format!("{:?}", context.take_commands());
        assert!(
            said.contains("ShelfRemove") && said.contains(&name(ONE)),
            "{said}"
        );
        assert!(
            said.contains("Forget") && !said.contains("ShelfRead"),
            "{said}"
        );
        assert!(shelved.known.unwrap().is_empty());
    }

    #[test]
    fn the_list_of_files_is_read_as_it_was_written() {
        let known = |used: u64| Known {
            name: name(&used.to_string()),
            used,
            size: 9,
        };
        let written = write_known(&[known(5), known(3)]);
        let read = read_known(&written).unwrap();
        assert_eq!(read.iter().map(|k| k.used).collect::<Vec<_>>(), [3, 5]);
        assert!(kobo_sdk::is_valid_key(&read[0].name));
        assert!(!read[0].name.contains("one"));
        assert!(read_known(b"cjk.ttf 1 2\nshelved-1 x 2\n")
            .unwrap()
            .is_empty());
    }
}
