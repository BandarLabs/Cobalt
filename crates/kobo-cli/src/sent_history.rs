//! What this computer sent to the reader, and what it could not.
//!
//! The Send page listed only what was waiting, so something that landed at
//! once left no trace, and a page that could not be made into a book left
//! none either: from the browser it looked as if nothing had happened. This
//! keeps a short account of both, newest last, beside the queue it belongs
//! to: what it was, the page it came from, and whether it reached the reader
//! or why not.
//!
//! It is a log and nothing reads it to decide anything. A line that cannot be
//! read is skipped, a file that cannot be written loses a line of history,
//! and neither ever stops a send.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The file, inside the queue folder. The queue reads only `.json` records,
/// so this is never taken for something waiting.
const FILE: &str = "sent-history.jsonl";

/// How many entries are kept. Older ones are dropped as new ones arrive.
const KEEP: usize = 200;

/// Both interfaces show the same newest transfers in the same order.
pub const HISTORY_SHOWN: usize = 50;

pub fn history_json(entries: &[Entry]) -> serde_json::Value {
    entries.iter().map(Entry::json).collect()
}

/// What became of one thing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// It is on the reader.
    Sent,
    /// It could not be made into a book or sent, for the reason in `note`.
    Failed,
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Failed => "failed",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        match word {
            "sent" => Some(Self::Sent),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// One entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// Names this entry and no other, so two sent in the same second with
    /// the same title are still two rows.
    pub id: String,
    /// When it happened, in seconds since 1970.
    pub at: u64,
    pub title: String,
    /// The page it came from, for an article.
    pub url: Option<String>,
    pub site: Option<String>,
    /// "article" or "book".
    pub kind: String,
    pub outcome: Outcome,
    /// Why it failed, or something worth saying about a send.
    pub note: Option<String>,
}

impl Entry {
    /// An entry dated now.
    #[must_use]
    pub fn now(title: &str, kind: &str, outcome: Outcome) -> Self {
        Self {
            id: fresh_id(),
            at: seconds_now(),
            title: title.to_owned(),
            url: None,
            site: None,
            kind: kind.to_owned(),
            outcome,
            note: None,
        }
    }

    fn line(&self) -> String {
        let mut record = kobo_json::ObjectBuilder::new()
            .set("id", self.id.as_str())
            .set("at", self.at.to_string())
            .set("title", self.title.as_str())
            .set("kind", self.kind.as_str())
            .set("outcome", self.outcome.word());
        if let Some(url) = &self.url {
            record = record.set("url", kept_address(url));
        }
        if let Some(site) = &self.site {
            record = record.set("site", site.as_str());
        }
        if let Some(note) = &self.note {
            record = record.set("note", note.as_str());
        }
        record.build().to_json()
    }

    fn read(line: &str) -> Option<Self> {
        let record = kobo_json::parse(line).ok()?;
        let text = |key: &str| {
            record
                .get(key)
                .and_then(kobo_json::Value::as_str)
                .map(str::to_owned)
        };
        let at: u64 = text("at")?.parse().ok()?;
        Some(Self {
            // A line from before entries had their own name is named by its
            // place in the file, which is enough to keep two rows apart.
            id: text("id").unwrap_or_default(),
            at,
            title: text("title")?,
            url: text("url"),
            site: text("site"),
            kind: text("kind")?,
            outcome: Outcome::from_word(&text("outcome")?)?,
            note: text("note"),
        })
    }

    /// The entry as the window is given it.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "at": self.at,
            "title": self.title,
            "url": self.url,
            "site": self.site,
            "kind": self.kind,
            "outcome": self.outcome.word(),
            "note": self.note,
        })
    }
}

/// A name no other entry has: the moment to the nanosecond, the process, and
/// a count within it.
fn fresh_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!(
        "{nanos}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn seconds_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn path(queue: &Path) -> PathBuf {
    queue.join(FILE)
}

/// Adds an entry. Never fails a send: a line that cannot be written is lost.
pub fn record(queue: &Path, entry: &Entry) {
    // Tests drive the real sending paths, some with the real queue folder,
    // and must never write into the owner's own history.
    #[cfg(test)]
    if !queue.starts_with(std::env::temp_dir()) {
        return;
    }
    if crate::clip_delivery::make_private_folder(queue).is_err() {
        return;
    }
    let file = path(queue);
    // Held across the append and the trim. Without it one writer could read
    // the file to trim it, another could append, and the first could then
    // put back its older copy over the other's line. Waited for briefly;
    // a writer that cannot have it still appends and leaves the trim.
    let held = Lock::take(&queue.join(LOCK));
    if let Ok(mut out) = private_append(&file) {
        let _ = writeln!(out, "{}", entry.line());
    }
    if held.is_some() {
        trim(&file);
    }
}

/// The lock beside the history, a file that exists while it is held.
const LOCK: &str = "sent-history.lock";

/// A held history lock, given back when dropped.
struct Lock(PathBuf);

impl Lock {
    /// Waits up to two seconds for the lock. One older than half a minute was
    /// left by a writer that stopped and is taken over.
    fn take(path: &Path) -> Option<Self> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .is_ok()
            {
                return Some(Self(path.to_owned()));
            }
            let stale = fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(30));
            if stale {
                let _ = fs::remove_file(path);
                continue;
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Keeps the newest [`KEEP`] lines, rewriting the file only when it has
/// grown well past them, so most records cost one append.
fn trim(file: &Path) {
    let Ok(text) = fs::read_to_string(file) else {
        return;
    };
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= KEEP + KEEP / 4 {
        return;
    }
    let kept = lines[lines.len() - KEEP..].join("\n") + "\n";
    let temporary = file.with_extension("jsonl.new");
    let written = crate::clip_delivery::create_private(&temporary)
        .and_then(|mut out| out.write_all(kept.as_bytes()));
    if written.is_ok() {
        let _ = fs::rename(&temporary, file);
    }
}

/// Opens the history to add to it, readable by this computer's owner alone
/// where the file system can say so. A history an older companion left open
/// to everyone is closed as it is next written.
fn private_append(file: &Path) -> std::io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(0o600);
        let out = options.open(file)?;
        out.set_permissions(fs::Permissions::from_mode(0o600))?;
        Ok(out)
    }
    #[cfg(not(unix))]
    {
        options.open(file)
    }
}

/// The address as the history keeps it: everything the page needs to be
/// opened again, and nothing that only the owner should see.
///
/// The query stays, because the window reopens a page from this address
/// and some pages are known only by their query. A name and password before
/// the host, and the fragment after the page, are taken off: the first is a
/// secret, and a fragment is where some sign-ins leave their token, while
/// neither changes which page is opened.
///
/// A query parameter whose name says it carries a secret is taken off too.
/// Private feeds and shared links put their token there, and a history file
/// that kept it would hand the account to whoever reads the file. Such a
/// link still opens without it for anyone signed in, and one that does not
/// was never the history's to reopen.
pub(crate) fn kept_address(url: &str) -> String {
    let url = url.split_once('#').map_or(url, |(page, _)| page);
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, after) = rest.split_at(end);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let Some((path, query)) = after.split_once('?') else {
        return format!("{scheme}://{host}{after}");
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && !carries_a_secret(pair))
        .collect();
    if kept.is_empty() {
        format!("{scheme}://{host}{path}")
    } else {
        format!("{scheme}://{host}{path}?{}", kept.join("&"))
    }
}

/// Whether a `name=value` pair is named for a secret: a token, a key, a
/// password, a signature or a session.
///
/// Decided by the name alone, since a token's value looks like any other
/// identifier. The list is the names in common use and nothing broader, so
/// a page's own parameters, such as `id` or `page`, are never caught.
fn carries_a_secret(pair: &str) -> bool {
    const NAMES: [&str; 10] = [
        "key",
        "api_key",
        "apikey",
        "auth",
        "pass",
        "pwd",
        "sid",
        "sig",
        "session",
        "sessionid",
    ];
    const PARTS: [&str; 5] = ["token", "secret", "password", "signature", "credential"];
    let name = pair
        .split_once('=')
        .map_or(pair, |(name, _)| name)
        .to_ascii_lowercase();
    NAMES.contains(&name.as_str()) || PARTS.iter().any(|part| name.contains(part))
}

/// What a page that never became a book is listed as: its host and path.
///
/// There is no title to show, since the page was never read, and the whole
/// address would put whatever its query carries in the list.
pub(crate) fn host_and_path(url: &str) -> String {
    let page = kept_address(url);
    let page = page.split_once('?').map_or(page.as_str(), |(page, _)| page);
    let page = page.split_once("://").map_or(page, |(_, rest)| rest);
    page.strip_suffix('/').unwrap_or(page).to_owned()
}

/// The newest entries first, at most `limit` of them.
#[must_use]
pub fn recent(queue: &Path, limit: usize) -> Vec<Entry> {
    let Ok(text) = fs::read_to_string(path(queue)) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    lines
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(place, line)| {
            Entry::read(line).map(|mut entry| {
                if entry.id.is_empty() {
                    entry.id = format!("line-{place}");
                }
                entry
            })
        })
        .take(limit.min(KEEP))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("kobo-sent-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn entries_come_back_newest_first_with_their_page_and_reason() {
        let queue = folder("order");
        let mut sent = Entry::now("Tides", "article", Outcome::Sent);
        sent.url = Some("https://example.org/tides".into());
        sent.site = Some("example.org".into());
        record(&queue, &sent);
        let mut failed = Entry::now("https://example.org/app", "article", Outcome::Failed);
        failed.url = Some("https://example.org/app".into());
        failed.note = Some("No article was found on this page.".into());
        record(&queue, &failed);
        let back = recent(&queue, 10);
        assert_eq!(back, vec![failed, sent]);
        assert_eq!(back[1].json()["url"], "https://example.org/tides");
        let _ = fs::remove_dir_all(queue);
    }

    #[test]
    fn only_the_newest_are_kept_and_a_bad_line_is_skipped() {
        let queue = folder("trim");
        fs::create_dir_all(&queue).expect("queue");
        fs::write(path(&queue), "not json\n").expect("seed");
        for number in 0..(KEEP + KEEP / 4 + 5) {
            record(
                &queue,
                &Entry::now(&format!("Paper {number}"), "article", Outcome::Sent),
            );
        }
        let back = recent(&queue, usize::MAX);
        assert_eq!(back.len(), KEEP);
        assert_eq!(back[0].title, format!("Paper {}", KEEP + KEEP / 4 + 4));
        let _ = fs::remove_dir_all(queue);
    }

    /// Two entries in the same second with the same title are still two.
    #[test]
    fn every_entry_has_a_name_of_its_own() {
        let queue = folder("ids");
        let first = Entry::now("Tides", "article", Outcome::Sent);
        let second = Entry::now("Tides", "article", Outcome::Sent);
        assert_ne!(first.id, second.id);
        record(&queue, &first);
        record(&queue, &second);
        // A line written before entries had names is named by its place.
        fs::write(
            path(&queue),
            fs::read_to_string(path(&queue)).expect("read")
                + "{\"at\":\"5\",\"title\":\"Old\",\"kind\":\"book\",\"outcome\":\"sent\"}\n",
        )
        .expect("old line");
        let back = recent(&queue, 10);
        let ids: Vec<&str> = back.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[0], "line-2");
        assert!(ids[1] != ids[2]);
        assert!(!queue.join(LOCK).exists(), "the lock was left behind");
        let _ = fs::remove_dir_all(queue);
    }

    /// Writers in several threads lose none of each other's lines.
    #[test]
    fn writers_at_the_same_time_lose_nothing() {
        let queue = folder("together");
        let threads: Vec<_> = (0..4)
            .map(|writer| {
                let queue = queue.clone();
                std::thread::spawn(move || {
                    for number in 0..20 {
                        record(
                            &queue,
                            &Entry::now(&format!("{writer}-{number}"), "article", Outcome::Sent),
                        );
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("writer");
        }
        assert_eq!(recent(&queue, usize::MAX).len(), 80);
        let _ = fs::remove_dir_all(queue);
    }

    /// The queue reads `.json` records only, so the history beside them is
    /// never taken for something waiting to be sent.
    #[test]
    fn the_history_is_not_a_queue_record() {
        assert_ne!(
            Path::new(FILE)
                .extension()
                .and_then(std::ffi::OsStr::to_str),
            Some("json")
        );
    }

    #[test]
    fn the_history_keeps_the_query_but_never_a_password_or_a_fragment() {
        assert_eq!(
            kept_address("https://ann:secret@example.org/read?id=42#access_token=abc"),
            "https://example.org/read?id=42"
        );
        assert_eq!(
            kept_address("https://example.org/a@b?who=me@example.org"),
            "https://example.org/a@b?who=me@example.org",
            "an @ after the host is part of the page"
        );
        assert_eq!(
            kept_address("https://ann@example.org"),
            "https://example.org"
        );
    }

    #[test]
    fn the_history_takes_a_token_out_of_the_query_and_keeps_the_rest() {
        assert_eq!(
            kept_address("https://example.org/feed?id=42&token=abc&page=2"),
            "https://example.org/feed?id=42&page=2"
        );
        assert_eq!(
            kept_address("https://example.org/read?access_token=abc"),
            "https://example.org/read",
            "a query that was only a secret leaves no bare ?"
        );
        assert_eq!(
            kept_address(
                "https://bucket.example.org/a.html?X-Amz-Credential=c&X-Amz-Signature=s&v=1"
            ),
            "https://bucket.example.org/a.html?v=1"
        );
        assert_eq!(
            kept_address("https://example.org/s?key=k&keyword=tides&monkey=1"),
            "https://example.org/s?keyword=tides&monkey=1",
            "a name that only contains key is the page's own"
        );
        assert_eq!(
            kept_address("https://example.org/?id=1&&page=2"),
            "https://example.org/?id=1&page=2"
        );
    }

    #[test]
    fn the_history_file_never_holds_a_login_a_fragment_or_a_query_token() {
        let queue = folder("scrubbed");
        let mut sent = Entry::now("Tides", "article", Outcome::Sent);
        sent.url = Some("https://ann:secret@example.org/tides?page=2&token=t0k3n#frag".into());
        record(&queue, &sent);
        let back = recent(&queue, 1);
        assert_eq!(
            back[0].url.as_deref(),
            Some("https://example.org/tides?page=2")
        );
        let file = fs::read_to_string(path(&queue)).expect("the history");
        for secret in ["secret", "t0k3n", "frag"] {
            assert!(!file.contains(secret), "{secret} reached the file: {file}");
        }
        let _ = fs::remove_dir_all(queue);
    }

    #[test]
    fn a_page_that_failed_is_listed_by_its_host_and_path_alone() {
        assert_eq!(
            host_and_path("https://ann:secret@example.org/app/page?token=abc#x"),
            "example.org/app/page"
        );
        assert_eq!(host_and_path("https://example.org/"), "example.org");
    }

    #[cfg(unix)]
    #[test]
    fn the_history_is_readable_by_the_owner_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let queue = folder("private");
        fs::create_dir_all(&queue).expect("queue");
        // A history an older companion left open to everyone.
        fs::write(path(&queue), "").expect("seed");
        fs::set_permissions(path(&queue), fs::Permissions::from_mode(0o644)).expect("open");
        record(&queue, &Entry::now("Tides", "article", Outcome::Sent));
        let mode = |file: &Path| fs::metadata(file).expect("there").permissions().mode() & 0o777;
        assert_eq!(mode(&path(&queue)), 0o600);
        assert_eq!(mode(&queue), 0o700);
        let _ = fs::remove_dir_all(queue);
    }
}
