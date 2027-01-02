//! What is kept of where somebody has been: history, bookmarks, how large each
//! site is shown, and the tabs that were open.

use crate::address::host;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Something that was read or is to be found again. On the Mac it is written
/// down alike.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    /// Seconds since the beginning of 2001.
    pub at: f64,
    #[serde(default = "once")]
    pub count: u32,
}
fn once() -> u32 {
    1
}
/// Which tabs a window had.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tabs {
    pub urls: Vec<String>,
    pub front: usize,
}

const MOST: usize = 20_000;
/// As many as are offered to somebody who types.
const OFFERED: usize = 7;
const DAY: f64 = 86_400.0;
/// From 1970 to 2001.
const BEGINNING: f64 = 978_307_200.0;
pub fn now() -> f64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0.0, |s| s.as_secs_f64()) - BEGINNING
}

#[derive(Default)]
pub struct Library {
    /// None for private windows, of which nothing is written down.
    folder: Option<PathBuf>,
    /// The last one first.
    pub history: Vec<Entry>,
    pub bookmarks: Vec<Entry>,
    pub zooms: HashMap<String, f64>,
    pub windows: Vec<Tabs>,
    is_changed: bool,
    known: Option<Vec<Known>>,
}
impl Library {
    pub fn at(folder: PathBuf) -> Library {
        // Once it is written down here, the old one says nothing any more, even
        // if all of it has been deleted since.
        let is_new = |name| !folder.join(name).with_extension("json").exists();
        let (takes_history, takes_bookmarks) = (is_new("History"), is_new("Bookmarks"));
        let mut l = Library {
            history: read(&folder, "History"),
            bookmarks: read(&folder, "Bookmarks"),
            zooms: read(&folder, "Zoom"),
            windows: read(&folder, "Windows"),
            ..Library::default()
        };
        l.takes_over(&folder.join("library.json"), takes_history, takes_bookmarks);
        l.folder = Some(folder);
        l
    }
    /// What the first window for Linux has written, which knew no times.
    fn takes_over(&mut self, old: &Path, takes_history: bool, takes_bookmarks: bool) {
        #[derive(Deserialize)]
        struct Old {
            bookmarks: serde_json::Map<String, serde_json::Value>,
            history: serde_json::Map<String, serde_json::Value>,
        }
        if !takes_history && !takes_bookmarks {
            return;
        }
        let text = fs::read(old).ok();
        let Some(old) = text.and_then(|t| serde_json::from_slice::<Old>(&t).ok()) else {
            return;
        };
        let taken = |all: serde_json::Map<String, serde_json::Value>| {
            let all = all.into_iter().map(|(url, title)| Entry {
                title: title.as_str().unwrap_or("").into(),
                at: now(),
                count: 1,
                url,
            });
            all.collect::<Vec<_>>()
        };
        if takes_bookmarks {
            self.bookmarks = taken(old.bookmarks);
        }
        if takes_history {
            self.history = taken(old.history);
            self.history.reverse();
        }
        self.is_changed = true;
    }
    /// Writes down what is new. To be called now and then, and at the end.
    pub fn keep(&mut self) -> io::Result<()> {
        if !self.is_changed {
            return Ok(());
        }
        let Some(folder) = &self.folder else {
            return Ok(());
        };
        write(folder, "History", &self.history)?;
        write(folder, "Bookmarks", &self.bookmarks)?;
        write(folder, "Zoom", &self.zooms)?;
        write(folder, "Windows", &self.windows)?;
        // Only now. What could not be written is tried again the next time.
        self.is_changed = false;
        Ok(())
    }
    /// Whether there is something to write down.
    pub fn is_changed(&self) -> bool {
        self.is_changed && self.folder.is_some()
    }
    fn changes(&mut self) {
        (self.is_changed, self.known) = (true, None);
    }

    pub fn visited(&mut self, url: &str) {
        let found = self.history.iter().position(|e| e.url == url);
        let old = found.map(|at| self.history.remove(at));
        let (title, count) = old.map_or((String::new(), 0), |o| (o.title, o.count));
        let e = Entry {
            url: url.into(),
            title,
            at: now(),
            count: count + 1,
        };
        self.history.insert(0, e);
        self.history.truncate(MOST);
        self.changes();
    }
    pub fn named(&mut self, url: &str, title: &str) {
        let mut last = self.history.iter_mut().take(50);
        let Some(e) = last.find(|e| e.url == url) else {
            return;
        };
        if !title.is_empty() && e.title != title {
            e.title = title.into();
            self.changes();
        }
    }
    pub fn forgets(&mut self) {
        self.history.clear();
        self.changes();
    }
    pub fn is_marked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }
    /// Marks a page, or takes its mark away again.
    pub fn mark(&mut self, url: &str, title: &str) {
        match self.bookmarks.iter().position(|b| b.url == url) {
            Some(at) => _ = self.bookmarks.remove(at),
            None => self.bookmarks.push(Entry {
                url: url.into(),
                title: if title.is_empty() { url } else { title }.into(),
                at: now(),
                count: 1,
            }),
        }
        self.changes();
    }
    pub fn zoom(&self, url: &str) -> f64 {
        self.zooms.get(host(url)).copied().unwrap_or(1.0)
    }
    pub fn zooms_to(&mut self, url: &str, zoom: f64) {
        let host = host(url);
        if host.is_empty() {
            return;
        }
        match (zoom - 1.0).abs() < 1e-3 {
            true => _ = self.zooms.remove(host),
            false => _ = self.zooms.insert(host.into(), zoom),
        }
        self.is_changed = true;
    }
    pub fn has_open(&mut self, windows: Vec<Tabs>) {
        if self.windows != windows {
            (self.windows, self.is_changed) = (windows, true);
        }
    }
    /// What somebody who types this may mean, the likeliest first.
    pub fn meant(&mut self, typed: &str) -> Vec<Entry> {
        let known = self.known.get_or_insert_with(|| {
            let (history, bookmarks) = (&self.history, &self.bookmarks);
            Known::all(history, bookmarks, now())
        });
        meant(typed, known, OFFERED)
    }
}
fn read<T: DeserializeOwned + Default>(folder: &Path, name: &str) -> T {
    let file = folder.join(name).with_extension("json");
    let Ok(text) = fs::read(&file) else {
        return T::default();
    };
    serde_json::from_slice(&text).unwrap_or_else(|_| {
        // What cannot be read is put aside, or the next change would end it.
        let _ = fs::rename(&file, file.with_extension("unreadable.json"));
        T::default()
    })
}
/// Whoever reads it meanwhile has the old one or the new one, and nobody else
/// on this computer can read either.
fn write<T: Serialize>(folder: &Path, name: &str, what: &T) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let file = folder.join(name).with_extension("json");
    let new = file.with_extension("new");
    let mut how = fs::OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(0o600);
    let mut to = how.open(&new)?;
    to.write_all(&serde_json::to_vec(what)?)?;
    to.sync_all()?;
    fs::rename(new, file)
}

/// The rest of the name of a site that begins like this, or of an address on it
/// once a slash has been typed.
pub fn rest_of(typed: &str, found: &[Entry]) -> Option<String> {
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    let low = typed.to_lowercase();
    found.iter().find_map(|e| {
        let site = host(&e.url).to_lowercase();
        let bare = site
            .strip_prefix("www.")
            .filter(|_| !low.starts_with("www."));
        let mut name = bare.unwrap_or(&site).to_string();
        // Only the way to it: what comes after a question is seldom wanted.
        if low.contains('/') {
            let way = e.url.split_once("://").map_or("", |u| u.1);
            let way = way.find('/').map_or("", |at| &way[at..]);
            name.push_str(way.split(['?', '#']).next().unwrap_or(""));
        }
        let is_it = name.to_lowercase().starts_with(&low) && name.len() > low.len();
        is_it.then(|| name.get(low.len()..).map(str::to_string))?
    })
}

/// What can be offered, taken apart once and not at every letter.
struct Known {
    entry: Entry,
    /// The address and all names it has, in small letters.
    url: String,
    names: String,
    /// Where the name of the site begins.
    start: usize,
    /// The likelier it is, the more, without what is typed.
    worth: f64,
}
impl Known {
    fn of(e: &Entry, mark: Option<&Entry>, now: f64) -> Known {
        let url = e.url.to_lowercase();
        let names = match mark {
            Some(m) => format!("{}\n{}", e.title, m.title).to_lowercase(),
            None => e.title.to_lowercase(),
        };
        let mut start = url.find("://").map_or(0, |at| at + 3);
        if url[start..].starts_with("www.") {
            start += 4;
        }
        let way = url[start..]
            .find('/')
            .map_or(0, |at| url.len() - start - at);
        let days = ((now - e.at) / DAY).max(0.0);
        let worth = (f64::from(e.count) + 1.0).log2() * 4.0 - (days + 1.0).log2() * 2.0
            + if mark.is_some() { 6.0 } else { 0.0 }
            + if way <= 1 { 3.0 } else { 0.0 };
        Known {
            entry: e.clone(),
            url,
            names,
            start,
            worth,
        }
    }
    fn all(history: &[Entry], bookmarks: &[Entry], now: f64) -> Vec<Known> {
        let mut marks: HashMap<&str, &Entry> =
            bookmarks.iter().rev().map(|b| (&*b.url, b)).collect();
        let mut all: Vec<Known> = history
            .iter()
            .map(|e| Known::of(e, marks.remove(&*e.url), now))
            .collect();
        for b in bookmarks {
            all.extend(marks.remove(&*b.url).map(|b| Known::of(b, Some(b), now)));
        }
        all
    }
}
fn meant(typed: &str, all: &[Known], most: usize) -> Vec<Entry> {
    let low = typed.to_lowercase();
    let words: Vec<&str> = low.split_whitespace().collect();
    let Some(first) = words.first() else {
        return Vec::new();
    };
    let mut best: Vec<(f64, &Known)> = Vec::new();
    for k in all {
        let begins = k.url[k.start..].starts_with(first);
        let worth = k.worth + if begins { 12.0 } else { 0.0 };
        // Most are not looked into, as there are better ones already.
        if best.len() == most && worth <= best[most - 1].0 {
            continue;
        }
        if !words
            .iter()
            .all(|w| k.url.contains(w) || k.names.contains(w))
        {
            continue;
        }
        let at = best.iter().position(|b| b.0 < worth).unwrap_or(best.len());
        best.insert(at, (worth, k));
        best.truncate(most);
    }
    best.into_iter().map(|b| b.1.entry.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(url: &str, title: &str, count: u32, days: f64) -> Entry {
        Entry {
            url: url.into(),
            title: title.into(),
            at: now() - days * DAY,
            count,
        }
    }
    fn been(all: &[&str]) -> Vec<Entry> {
        all.iter().map(|u| entry(u, "", 1, 0.0)).collect()
    }
    fn found(typed: &str, history: &[Entry], bookmarks: &[Entry]) -> Vec<String> {
        let all = Known::all(history, bookmarks, now());
        let found = meant(typed, &all, OFFERED);
        found.into_iter().map(|e| e.url).collect()
    }
    /// A folder of its own, which is gone afterwards.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let own = format!("smalt-host-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().join(own);
            fs::create_dir_all(&folder).unwrap();
            Folder(folder)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_rest_of_a_known_name_is_offered() {
        let all = been(&[
            "https://www.example.com/a/b?q=1",
            "https://news.example.org/",
        ]);
        for (typed, rest) in [
            ("exa", "mple.com"),
            ("EXA", "mple.com"),
            ("www.e", "xample.com"),
            ("example.com/a", "/b"),
            ("ne", "ws.example.org"),
        ] {
            assert_eq!(rest_of(typed, &all).as_deref(), Some(rest));
        }
    }
    #[test]
    fn nothing_is_offered_where_it_would_be_in_the_way() {
        let all = been(&["https://www.example.com/"]);
        for typed in ["", "ample", "example of", "example.com"] {
            assert_eq!(rest_of(typed, &all), None);
        }
    }
    #[test]
    fn the_likeliest_ones_are_offered_first() {
        let all = [
            entry("https://a.example/news", "", 1, 0.0),
            entry("https://www.news.example/", "Daily", 9, 2.0),
            entry("https://b.example/x", "Old NEWS", 1, 90.0),
            entry("https://c.example/École", "ÉCOLE", 1, 0.0),
        ];
        let first = [
            "https://www.news.example/",
            "https://a.example/news",
            "https://b.example/x",
        ];
        assert_eq!(found("news", &all, &[]), first);
        assert_eq!(found("example news", &all, &[]).len(), 3);
        assert_eq!(found("école", &all, &[]), ["https://c.example/École"]);
        assert!(found("nowhere", &all, &[]).is_empty() && found("  ", &all, &[]).is_empty());
        // One that is marked too is there once, by either of its names.
        let marks = [
            entry("https://b.example/x", "My favourite", 1, 0.0),
            entry("https://d.example/", "Other", 1, 0.0),
        ];
        assert_eq!(found("favourite", &all, &marks), ["https://b.example/x"]);
        assert_eq!(found("example/x", &all, &marks), ["https://b.example/x"]);
        assert_eq!(found("d.ex", &all, &marks), ["https://d.example/"]);
        let many: Vec<_> = (0..50).map(|n| format!("https://e{n}.example/")).collect();
        let many = been(&many.iter().map(|u| &**u).collect::<Vec<_>>());
        assert_eq!(found("e", &many, &[]).len(), OFFERED);
    }
    /// Every letter asks, so it must be done well before the next one.
    #[test]
    fn a_long_history_is_searched_while_one_types() {
        let history: Vec<_> = (0..MOST)
            .map(|n| {
                let url = format!("https://site{}.example.com/page/{n}", n % 900);
                entry(&url, &format!("Page {n} of many"), n as u32 % 7, 0.0)
            })
            .collect();
        let all = Known::all(&history, &[], now());
        for typed in ["a", "e", "site1", "site4 page 904", "noresult"] {
            let from = std::time::Instant::now();
            let _ = meant(typed, &all, OFFERED);
            let took = from.elapsed().as_millis();
            assert!(took < 500, "{typed} took {took} ms");
        }
    }
    #[test]
    fn what_was_kept_is_there_again() {
        let folder = Folder::new("kept");
        let mut l = Library::at(folder.0.clone());
        l.visited("https://a.example/");
        l.visited("https://b.example/");
        l.visited("https://a.example/");
        l.named("https://a.example/", "A");
        l.mark("https://b.example/", "");
        l.zooms_to("https://b.example/x", 1.5);
        l.has_open(vec![Tabs {
            urls: vec!["https://a.example/".into()],
            front: 0,
        }]);
        l.keep().unwrap();
        let mut again = Library::at(folder.0.clone());
        assert_eq!(
            (&again.history, &again.bookmarks),
            (&l.history, &l.bookmarks)
        );
        assert_eq!((again.history.len(), again.history[0].count), (2, 2));
        assert_eq!(again.zoom("https://b.example/y"), 1.5);
        assert_eq!(again.windows, l.windows);
        assert!(again.is_marked("https://b.example/"));
        again.mark("https://b.example/", "");
        again.zooms_to("https://b.example/", 1.0);
        again.keep().unwrap();
        let last = Library::at(folder.0.clone());
        assert!(last.bookmarks.is_empty() && last.zooms.is_empty());
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(folder.0.join("History.json")).unwrap();
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    }
    #[test]
    fn a_file_that_cannot_be_read_is_put_aside_and_not_written_over() {
        let folder = Folder::new("broken");
        fs::write(folder.0.join("History.json"), "[{]").unwrap();
        let mut l = Library::at(folder.0.clone());
        assert!(l.history.is_empty());
        l.visited("https://a.example/");
        l.keep().unwrap();
        let aside = fs::read_to_string(folder.0.join("History.unreadable.json"));
        assert_eq!(aside.unwrap(), "[{]");
    }
    #[test]
    fn what_the_first_window_for_linux_has_kept_is_taken_over_once() {
        let folder = Folder::new("old");
        let old = r#"{"bookmarks":{"https://a.example/":"A"},"history":{"https://b.example/":""}}"#;
        fs::write(folder.0.join("library.json"), old).unwrap();
        let mut l = Library::at(folder.0.clone());
        assert!(l.is_marked("https://a.example/"));
        assert_eq!(l.history[0].url, "https://b.example/");
        l.mark("https://a.example/", "");
        l.forgets();
        l.keep().unwrap();
        let again = Library::at(folder.0.clone());
        assert!(again.bookmarks.is_empty() && again.history.is_empty());
    }
    #[test]
    fn what_could_not_be_written_is_tried_again() {
        let folder = Folder::new("full");
        let mut l = Library::at(folder.0.clone());
        l.visited("https://a.example/");
        // Nothing can be put in the place of a folder that is not empty.
        let taken = folder.0.join("Zoom.json");
        fs::create_dir_all(taken.join("x")).unwrap();
        assert!(l.keep().is_err() && l.is_changed());
        fs::remove_dir_all(taken).unwrap();
        l.keep().unwrap();
        assert!(!l.is_changed());
        assert_eq!(Library::at(folder.0.clone()).history.len(), 1);
    }
    #[test]
    fn nothing_of_a_private_window_is_written_down() {
        let mut l = Library::default();
        l.visited("https://a.example/");
        assert!(l.keep().is_ok());
    }
}
