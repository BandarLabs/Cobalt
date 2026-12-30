//! `kobo mirror feed`: page after page, for a program that watches a screen.
//!
//! The program says what is in front of its owner. This turns it into
//! something the reader can show, and the work is arranged round one fact:
//! by the time a page's pictures have arrived the owner may be three tabs
//! further on. So the words go first when the pictures are slow, a page that
//! has been left is dropped wherever it had got to, and a page come back to
//! is sent from what was made the first time.

use super::helper::{Helper, News, Taken};
use super::page::{self, Made};
use crate::clip_delivery as delivery;
use kobo_article::{Answer, Fetch, Request};
use kobo_json::{ObjectBuilder, Value};
use kobo_mirror_format::{Header, Kind, Wish};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead as _, Write as _};
use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long the pictures that have come wait for the ones that have not.
///
/// One slow address used to hold back every other picture on the page. Now
/// the page goes out with what there is, and once more when the rest is in.
const STRAGGLERS_PATIENCE: Duration = Duration::from_millis(2500);

/// How much longer the rest are waited for before the page is left as it is.
const PICTURES_DEADLINE: Duration = Duration::from_secs(16);

/// Made pages kept, for going back to a tab.
const MOST_KEPT: usize = 24;

/// Pictures fetched side by side.
const FETCHERS: usize = 6;

/// The most fetched picture bytes held.
const MOST_PICTURE_BYTES: usize = 64 * 1024 * 1024;

/// What reaches the one thread that talks to the helper.
enum Event {
    Asked(Value),
    /// A page finished as far as `stage`, for the turn it was asked in.
    Ready {
        turn: u64,
        stage: Stage,
        made: Result<Made, String>,
    },
    /// Something asked for on the reader, and where the reader was.
    Wished(Wish, Option<IpAddr>),
    Finished,
}

/// How much of a page there is, from its words to all of it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd)]
enum Stage {
    Words,
    /// With the pictures that have come so far.
    Pictured,
    Whole,
}

/// The page in front, as the threads making it see it.
///
/// A page settles for a while after it has loaded: a menu opens, a button
/// goes. Each time it is asked for again, and that is a new turn, but the
/// pictures on their way are still wanted for as long as the page is the same.
#[derive(Default)]
struct Latest {
    turn: AtomicU64,
    page: AtomicU64,
}

/// A page being made, from being asked for to being shown whole.
struct Turn {
    header: Header,
    /// Where it is on the web, if it is.
    address: String,
    /// Names what the page was made from, to keep the result by.
    recipe: Option<String>,
    started: Instant,
    /// Which page it is, among all there have been.
    page: u64,
}

/// A page that has been shown, and may be come back to.
#[derive(Clone)]
struct Page {
    header: Header,
    address: String,
    made: Arc<Made>,
}

pub fn run() -> Result<(), String> {
    let helper = Arc::new(Helper::paired()?);
    let (sender, events) = mpsc::channel();
    listen(sender.clone());
    pass_on_news(Arc::clone(&helper), sender.clone());
    let mut feed = Feed {
        helper,
        sender,
        pictures: Arc::default(),
        latest: Arc::default(),
        kept: VecDeque::new(),
        turn: None,
        shown: None,
        stage: Stage::Words,
        keeping: None,
    };
    loop {
        match events.recv() {
            Ok(Event::Asked(request)) => feed.asked(&request),
            Ok(Event::Ready { turn, stage, made }) => feed.ready(turn, stage, made),
            Ok(Event::Wished(wish, from)) => feed.wished(&wish, from),
            Ok(Event::Finished) | Err(_) => {
                // Whatever was watching the screen has gone, so nobody is
                // keeping the page true any more.
                return feed.helper.clear();
            }
        }
    }
}

fn listen(sender: Sender<Event>) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            match kobo_json::parse(&line) {
                Ok(request) => {
                    if sender.send(Event::Asked(request)).is_err() {
                        return;
                    }
                }
                Err(_) => say(&trouble("not JSON")),
            }
        }
        let _ = sender.send(Event::Finished);
    });
}

/// Passes on what is asked for on the reader, and tells the program whether
/// anybody is there to see what it sends.
fn pass_on_news(helper: Arc<Helper>, sender: Sender<Event>) {
    std::thread::spawn(move || {
        let mut last: Option<News> = None;
        let mut noticed = u64::MAX;
        loop {
            match helper.news(noticed, 20) {
                Ok(news) => {
                    let changed = last
                        .as_ref()
                        .is_none_or(|last| last.watching != news.watching);
                    if changed {
                        say(&ObjectBuilder::new()
                            .set("say", "watching")
                            .set("watching", news.watching)
                            .build());
                    }
                    for (wish, from) in &news.wishes {
                        let _ = sender.send(Event::Wished(wish.clone(), *from));
                    }
                    noticed = news.noticed;
                    last = Some(news);
                }
                Err(why) => {
                    if noticed != u64::MAX - 1 {
                        say(&trouble(&why));
                    }
                    noticed = u64::MAX - 1;
                    last = None;
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
    });
}

fn say(line: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", line.to_json());
    let _ = out.flush();
}

fn trouble(why: &str) -> Value {
    ObjectBuilder::new()
        .set("say", "trouble")
        .set("why", why)
        .build()
}

struct Feed {
    helper: Arc<Helper>,
    sender: Sender<Event>,
    pictures: Arc<Pictures>,
    /// The turn being worked on, read by the threads making pages so that
    /// one the owner has left stops where it is.
    latest: Arc<Latest>,
    /// Whole pages made lately, by what they were made from.
    kept: VecDeque<(String, Page)>,
    turn: Option<Turn>,
    shown: Option<Page>,
    /// How much of the page that is up there was of it.
    stage: Stage,
    /// The page to put among the owner's books when the rest of it has come,
    /// and where the reader that asked was.
    keeping: Option<(String, Option<IpAddr>)>,
}

impl Feed {
    fn asked(&mut self, request: &Value) {
        let word = |name: &str| {
            request
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match word("do").as_str() {
            "page" => self.page(&word, request),
            "place" => self.place(&word("key"), word("place")),
            "say" => self.tell(&word("word")),
            "clear" => {
                self.keep_what_there_is();
                self.next_turn();
                self.latest.page.fetch_add(1, Ordering::SeqCst);
                self.turn = None;
                self.shown = None;
                if let Err(why) = self.helper.clear() {
                    say(&trouble(&why));
                }
            }
            other => say(&trouble(&format!("cannot do {other}"))),
        }
    }

    fn next_turn(&self) -> u64 {
        self.latest.turn.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn page(&mut self, said: &dyn Fn(&str) -> String, request: &Value) {
        // The header is read by the crate every other side reads it with, so
        // a desktop's sections are checked the same way here as there.
        let asked = ObjectBuilder::new()
            .set("id", "asked")
            .set("key", said("key"))
            .set("title", said("title"))
            .set("source", said("source"))
            .set("kind", said("kind"))
            .set("place", said("place"))
            .set(
                "sections",
                request
                    .get("sections")
                    .cloned()
                    .unwrap_or_else(|| Value::Array(Vec::new())),
            )
            .build();
        let Some(header) = Header::from_value(&asked) else {
            say(&trouble("a page needs a kind"));
            return;
        };
        if self
            .keeping
            .as_ref()
            .is_some_and(|(key, _)| *key != header.key)
        {
            self.keep_what_there_is();
        }
        let turn = self.next_turn();
        let work = Work {
            kind: header.kind,
            title: header.title.clone(),
            address: said("address"),
            html: if said("markdown").is_empty() {
                said("html")
            } else {
                page::markdown(&said("markdown"))
            },
            seen: request
                .get("seen")
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            file: said("file"),
            folder: said("folder"),
        };
        let recipe = work.recipe();
        // The same page asked for again goes on from when it was first asked
        // for, so that one which never settles still gets its pictures.
        let since = match &self.turn {
            Some(turn) if turn.header.key == header.key => turn.started,
            _ => Instant::now(),
        };
        let same = self.turn.as_ref().map(|turn| &turn.header.key) == Some(&header.key)
            || self.shown.as_ref().map(|shown| &shown.header.key) == Some(&header.key);
        let page = self
            .latest
            .page
            .fetch_add(u64::from(!same), Ordering::SeqCst)
            + u64::from(!same);
        let mut now = Turn {
            header,
            address: work.address.clone(),
            recipe: None,
            started: since,
            page,
        };
        let kept = recipe
            .as_deref()
            .and_then(|recipe| self.kept.iter().find(|(held, _)| held == recipe))
            .map(|(_, page)| Arc::clone(&page.made));
        if let Some(made) = kept {
            self.show(&mut now, &made, Stage::Whole);
            self.turn = None;
            return;
        }
        now.recipe = recipe;
        let fetch = Current {
            page: now.page,
            latest: Arc::clone(&self.latest),
            pictures: Arc::clone(&self.pictures),
        };
        self.turn = Some(now);
        work.start(turn, since, &self.sender, fetch);
    }

    fn ready(&mut self, turn: u64, stage: Stage, made: Result<Made, String>) {
        if turn != self.latest.turn.load(Ordering::SeqCst) {
            return;
        }
        let Some(mut now) = self.turn.take() else {
            return;
        };
        match made {
            Err(why) => {
                if stage == Stage::Whole {
                    say(&ObjectBuilder::new()
                        .set("say", "unreadable")
                        .set("key", now.header.key.as_str())
                        .set("why", why)
                        .build());
                    self.keep_what_there_is();
                } else {
                    self.turn = Some(now);
                }
            }
            Ok(made) if stage == Stage::Whole => {
                self.show(&mut now, &Arc::new(made), stage);
                if let (Some(recipe), Some(page)) = (now.recipe, self.shown.clone()) {
                    self.kept.push_back((recipe, page));
                    if self.kept.len() > MOST_KEPT {
                        self.kept.pop_front();
                    }
                }
            }
            Ok(made) if stage == Stage::Pictured => {
                self.show(&mut now, &Arc::new(made), stage);
                self.turn = Some(now);
            }
            Ok(words) => {
                // When it is up with its pictures and has changed a little
                // they are here, and the whole of it is a moment away.
                if !self.has_pictures_of(&now) {
                    self.show(&mut now, &Arc::new(words), stage);
                }
                self.turn = Some(now);
            }
        }
    }

    /// Whether the page that is up is this one with pictures in it.
    fn has_pictures_of(&self, now: &Turn) -> bool {
        self.stage > Stage::Words
            && self
                .shown
                .as_ref()
                .is_some_and(|shown| shown.header.key == now.header.key)
    }

    fn show(&mut self, now: &mut Turn, made: &Arc<Made>, stage: Stage) {
        now.header.id = identity(&now.header, &made.bytes);
        if now.header.title.trim().is_empty() || made.kind == Kind::Book {
            now.header.title.clone_from(&made.title);
        }
        let same = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.header.id == now.header.id);
        let body: &[u8] = if same { &[] } else { &made.bytes };
        self.shown = Some(Page {
            header: now.header.clone(),
            address: now.address.clone(),
            made: Arc::clone(made),
        });
        self.stage = stage;
        if stage == Stage::Whole {
            self.keep_what_there_is();
        }
        match self.send(body) {
            Ok(()) => say(&ObjectBuilder::new()
                .set("say", "shown")
                .set("key", now.header.key.as_str())
                .set("title", now.header.title.as_str())
                .set("whole", stage == Stage::Whole)
                .set("bytes", u32::try_from(body.len()).unwrap_or(u32::MAX))
                .set(
                    "ms",
                    u32::try_from(now.started.elapsed().as_millis()).unwrap_or(u32::MAX),
                )
                .build()),
            Err(why) => say(&trouble(&why)),
        }
    }

    fn send(&self, body: &[u8]) -> Result<(), String> {
        let Some(Page { header, made, .. }) = &self.shown else {
            return Ok(());
        };
        if self.helper.show(header, body)? == Taken::SendWhole {
            self.helper.show(header, &made.bytes)?;
        }
        Ok(())
    }

    fn place(&mut self, key: &str, place: String) {
        if let Some(turn) = &mut self.turn {
            if turn.header.key == key {
                turn.header.place.clone_from(&place);
            }
        }
        match &mut self.shown {
            Some(Page { header, .. }) if header.key == key && header.place != place => {
                header.place = place;
            }
            _ => return,
        }
        if let Err(why) = self.send(&[]) {
            say(&trouble(&why));
        }
    }
}

impl Feed {
    /// A page the reader may still have, by what is being read in it.
    fn page_of(&self, key: &str) -> Option<&Page> {
        let kept = self.kept.iter().rev().map(|(_, page)| page);
        let mut pages = self.shown.iter().chain(kept);
        pages.find(|page| page.header.key == key)
    }

    /// Does what was asked for on the reader, or passes it to the program that
    /// can.
    fn wished(&mut self, wish: &Wish, from: Option<IpAddr>) {
        let to = |what: &str| ObjectBuilder::new().set("say", what);
        match wish {
            Wish::Read { page, section } => say(&to("chosen")
                .set("page", page.as_str())
                .set("section", section.as_str())
                .build()),
            // Only what is a link in a page this sent. Whoever holds the
            // pairing code may read what is shown here, and that is not leave
            // to open whatever address they like.
            Wish::Visit { key, address } => {
                let page = self.page_of(key);
                if page.is_some_and(|page| page::links_to(&page.made.bytes, address)) {
                    say(&to("visit")
                        .set("key", key.as_str())
                        .set("address", address.as_str())
                        .build());
                } else {
                    self.tell("Your computer no longer has the page this link is in.");
                }
            }
            Wish::Return { key } => say(&to("return").set("key", key.as_str()).build()),
            Wish::Keep { key } => {
                self.keeping = Some((key.clone(), from));
                // Its pictures may still be on their way.
                let coming = self
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.header.key == *key && turn.header.kind == Kind::Book);
                if !coming {
                    self.keep_what_there_is();
                }
            }
        }
    }

    fn tell(&self, word: &str) {
        if let Err(why) = self.helper.say(word) {
            say(&trouble(&why));
        }
    }

    /// Sends the page that is to be kept to the reader that asked for it, the
    /// way anything else is sent to a reader: it lands among the articles
    /// there, where the reader's own library and Books both have it, and one
    /// that cannot be reached now is sent when it can be.
    fn keep_what_there_is(&mut self) {
        let Some((key, from)) = self.keeping.take() else {
            return;
        };
        let Some(page) = self.page_of(&key).cloned() else {
            self.tell("Your computer no longer has this page.");
            return;
        };
        let helper = Arc::clone(&self.helper);
        std::thread::spawn(move || {
            let word = match send_to_keep(&page, from) {
                Ok(Kept::Sent) => "Saved to My Books.",
                Ok(Kept::Already) => "This page is in My Books already.",
                Ok(Kept::Waiting) => "Your computer will send this page when it can.",
                Err(why) => {
                    say(&trouble(&why));
                    "Your computer could not save this page."
                }
            };
            if let Err(why) = helper.say(word) {
                say(&trouble(&why));
            }
        });
    }
}

/// What became of a page to be kept.
enum Kept {
    Sent,
    Already,
    Waiting,
}

/// The page as something to send.
fn to_send(page: &Page) -> delivery::Article {
    let web = kobo_article::address::is_web_address(&page.address);
    delivery::Article {
        title: page.header.title.clone(),
        site: web.then(|| page.header.source.clone()),
        file_name: page.made.file_name.clone(),
        epub: page.made.bytes.clone(),
        url: web.then(|| page.address.clone()),
    }
}

fn send_to_keep(page: &Page, from: Option<IpAddr>) -> Result<Kept, String> {
    let article = to_send(page);
    // A reader asking from this computer is the simulator. It is given this
    // page and nothing else: what waits in the queue waits for a real one.
    let Some(from) = from.filter(|from| !from.is_loopback()) else {
        let patience = Duration::from_secs(20);
        return match delivery::deliver(&delivery::Reader::Simulator, &article, patience) {
            Ok(saved) if saved.wrote() => Ok(Kept::Sent),
            Ok(_) => Ok(Kept::Already),
            Err(delivery::Missed::Away(why) | delivery::Missed::Refused(why)) => Err(why),
        };
    };
    let queue = delivery::queue_folder();
    let entry = delivery::enqueue(&queue, &article, None)?;
    let sent = crate::clip::sync_to(&delivery::Reader::Device(from.to_string()), true);
    if let Err(why) = &sent {
        say(&trouble(why));
    }
    let waits = delivery::waiting(&queue)
        .iter()
        .any(|kept| kept.id == entry.id);
    Ok(match sent {
        Ok(report) if report.already.contains(&entry.id) => Kept::Already,
        Ok(_) if !waits => Kept::Sent,
        _ => Kept::Waiting,
    })
}

/// What a page is made from.
struct Work {
    kind: Kind,
    title: String,
    address: String,
    html: String,
    /// How the sentences on the screen begin.
    seen: Vec<String>,
    file: String,
    /// Where the page's own pictures are, for a page that was made here.
    folder: String,
}

impl Work {
    /// A name for the ingredients, or nothing for a picture: a screen is
    /// never the same twice, so there is nothing to come back to.
    fn recipe(&self) -> Option<String> {
        (self.kind == Kind::Book).then(|| {
            let mut all = self.html.clone().into_bytes();
            for part in [&self.address, &self.title, &self.file, &self.folder] {
                all.push(0);
                all.extend_from_slice(part.as_bytes());
            }
            page::digest(&all)
        })
    }

    fn has_pictures(&self) -> bool {
        self.folder.is_empty() && self.html.contains("<img")
    }

    /// Makes the page on threads of its own. `since` is when it was first
    /// asked for.
    fn start(self, turn: u64, since: Instant, sender: &Sender<Event>, fetch: Current) {
        let work = Arc::new(self);
        let book = work.kind == Kind::Book && work.file.is_empty();
        if book && work.has_pictures() {
            let (work, sender) = (Arc::clone(&work), sender.clone());
            let coming = Coming {
                pictures: Arc::clone(&fetch.pictures),
                sizes: sizes(&work.html),
            };
            std::thread::spawn(move || {
                let made = page::from_html(
                    &work.html,
                    &work.title,
                    &work.address,
                    &coming,
                    true,
                    &work.seen,
                );
                let _ = sender.send(Event::Ready {
                    turn,
                    stage: Stage::Words,
                    made,
                });
            });
        }
        let sender = sender.clone();
        std::thread::spawn(move || {
            let made = if book && !work.folder.is_empty() {
                page::from_folder(&work.html, &work.title, Path::new(&work.folder))
            } else if book {
                let fetch = Arc::new(fetch);
                let make = |fetch: &dyn Fetch| {
                    page::from_html(
                        &work.html,
                        &work.title,
                        &work.address,
                        fetch,
                        true,
                        &work.seen,
                    )
                };
                let fetching = fetch.ahead(&work.html, &work.address);
                let left = STRAGGLERS_PATIENCE.saturating_sub(since.elapsed());
                let slow = fetching.recv_timeout(left);
                if slow == Err(RecvTimeoutError::Timeout) {
                    let _ = sender.send(Event::Ready {
                        turn,
                        stage: Stage::Pictured,
                        made: make(&Fetched(&fetch.pictures)),
                    });
                    let _ = fetching.recv_timeout(PICTURES_DEADLINE);
                }
                make(&*fetch)
            } else {
                work.read_file()
            };
            let _ = sender.send(Event::Ready {
                turn,
                stage: Stage::Whole,
                made,
            });
        });
    }

    fn read_file(&self) -> Result<Made, String> {
        let bytes = std::fs::read(&self.file).map_err(|error| format!("{}: {error}", self.file))?;
        if self.kind == Kind::Book {
            let name = Path::new(&self.file).file_name().unwrap_or_default();
            return Ok(Made {
                title: self.title.clone(),
                file_name: name.to_string_lossy().into_owned(),
                kind: Kind::Book,
                bytes,
            });
        }
        page::picture(&bytes, &self.title, self.kind)
    }
}

/// Pictures fetched lately, by address. One that failed is kept as a
/// failure, so a page is not held up by it a second time.
#[derive(Default)]
struct Pictures {
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    answers: HashMap<String, Result<Answer, String>>,
    order: VecDeque<String>,
    bytes: usize,
}

impl Pictures {
    fn get(&self, address: &str) -> Option<Result<Answer, String>> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.answers.get(address).cloned()
    }

    fn put(&self, address: &str, answer: Result<Answer, String>) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.bytes += answer.as_ref().map_or(0, |answer| answer.body.len());
        if held.answers.insert(address.to_owned(), answer).is_none() {
            held.order.push_back(address.to_owned());
        }
        while held.bytes > MOST_PICTURE_BYTES {
            let Some(oldest) = held.order.pop_front() else {
                break;
            };
            if let Some(Ok(answer)) = held.answers.remove(&oldest) {
                held.bytes = held.bytes.saturating_sub(answer.body.len());
            }
        }
    }
}

/// Answers with the pictures that have come already and waits for none.
struct Fetched<'a>(&'a Pictures);

impl Fetch for Fetched<'_> {
    fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
        self.0
            .get(request.address)
            .unwrap_or_else(|| Err("The picture has not come yet.".to_owned()))
    }
}

/// Answers with the pictures that have come already, and says of the others
/// how large they will be, so that the words can go up at once and stay where
/// they are when the pictures come.
struct Coming {
    pictures: Arc<Pictures>,
    sizes: HashMap<String, (u32, u32)>,
}

impl Fetch for Coming {
    fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
        Fetched(&self.pictures).fetch(request)
    }

    fn on_its_way(&self, address: &str) -> Option<(u32, u32)> {
        let come = self.pictures.get(address).is_some();
        (!come).then(|| self.sizes.get(address).copied()).flatten()
    }
}

/// The size each picture on a page will be drawn at, for those the screen
/// gave one. A page asks for a picture twice as fine as the points it is
/// drawn across. One of a kind the reader is never sent has no place kept.
fn sizes(html: &str) -> HashMap<String, (u32, u32)> {
    let tags = html.split("<img").skip(1).filter_map(|rest| {
        let tag = rest.split_once('>')?.0;
        let word = |name: &str| {
            let (_, value) = tag.split_once(&format!(" {name}=\""))?;
            Some(value.split_once('"')?.0)
        };
        let source = word("src")?.replace("&amp;", "&");
        let plain = source.split(['?', '#']).next().unwrap_or_default();
        let drawn = plain.to_ascii_lowercase().ends_with(".svg");
        let side = |name: &str| Some(word(name)?.parse::<u32>().ok()?.min(4096) * 2);
        let both = (side("width")?, side("height")?);
        (!drawn).then_some((source, both))
    });
    tags.collect()
}

/// Fetches for one page, for as long as it is the page in front.
struct Current {
    page: u64,
    latest: Arc<Latest>,
    pictures: Arc<Pictures>,
}

impl Current {
    fn left(&self) -> bool {
        self.latest.page.load(Ordering::SeqCst) != self.page
    }

    /// Fetches the page's pictures side by side before the book asks for
    /// them one after another. What it returns hangs up when they are done.
    fn ahead(self: &Arc<Self>, html: &str, address: &str) -> mpsc::Receiver<()> {
        let base = if address.is_empty() {
            page::NOWHERE.to_owned()
        } else {
            address.to_owned()
        };
        let mut wanted: Vec<String> = Vec::new();
        for tag in html.split("<img").skip(1) {
            let source = tag
                .split_once("src=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map(|(source, _)| source.replace("&amp;", "&"));
            if let Some(source) = source {
                let known = wanted.contains(&source) || self.pictures.get(&source).is_some();
                if source.starts_with("http") && !known && wanted.len() < 24 {
                    wanted.push(source);
                }
            }
        }
        let (busy, done) = mpsc::channel();
        let fetchers = FETCHERS.min(wanted.len());
        let queue = Arc::new(Mutex::new(wanted.into_iter()));
        for _ in 0..fetchers {
            let (this, queue, base, busy) = (
                Arc::clone(self),
                Arc::clone(&queue),
                base.clone(),
                busy.clone(),
            );
            std::thread::spawn(move || {
                let next = || queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                while let Some(picture) = next() {
                    if this.left() {
                        break;
                    }
                    let _ = this.fetch(&Request {
                        address: &picture,
                        referer: Some(&base),
                        kind: kobo_article::Kind::Picture,
                        max_bytes: 10 * 1024 * 1024,
                        timeout: Duration::from_secs(8),
                    });
                }
                // The last of them to let go is what says they are done.
                drop(busy);
            });
        }
        done
    }
}

impl Fetch for Current {
    fn fetch(&self, request: &Request<'_>) -> Result<Answer, String> {
        if let Some(answer) = self.pictures.get(request.address) {
            return answer;
        }
        if self.left() {
            return Err("The page is no longer in front.".to_owned());
        }
        let answer = kobo_article::Web.fetch(request);
        self.pictures.put(request.address, answer.clone());
        answer
    }
}

/// What tells one page from another on the way to the reader, which is not sent
/// a page it has.
///
/// The desktop goes by its list as well as its picture. Where nobody may have
/// a picture of the desktop, all of its pictures are the same.
fn identity(header: &Header, bytes: &[u8]) -> String {
    if header.sections.is_empty() {
        return page::digest(bytes);
    }
    let list = header.sections.iter().flat_map(|section| {
        let area = section.area.map(|part| part.to_string()).join(",");
        [
            section.id.clone(),
            section.title.clone(),
            section.source.clone(),
            area,
        ]
    });
    let list = list.collect::<Vec<_>>().join("\n");
    page::digest(&[bytes, list.as_bytes()].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_mirror_format::Section;

    #[test]
    fn a_picture_that_has_not_come_keeps_its_place_and_one_that_has_is_itself() {
        let html = "<p>One</p><img alt=\"a\" src=\"https://a.org/1.jpg?a=1&amp;b=2\" \
                    width=\"600\" height=\"400\" class=\"wide\"><img alt=\"\" \
                    src=\"https://a.org/2.jpg\"><img src=\"https://a.org/3.svg\" \
                    width=\"600\" height=\"400\">";
        let coming = Coming {
            pictures: Arc::default(),
            sizes: sizes(html),
        };
        let first = "https://a.org/1.jpg?a=1&b=2";
        assert_eq!(coming.on_its_way(first), Some((1200, 800)));
        assert_eq!(coming.on_its_way("https://a.org/2.jpg"), None, "no size");
        assert_eq!(coming.on_its_way("https://a.org/3.svg"), None, "never sent");
        coming.pictures.put(first, Err("gone".to_owned()));
        assert_eq!(coming.on_its_way(first), None, "it has come");
    }

    /// A page read off the screen, as it is held once it has been shown.
    fn page(title: &str, address: &str, html: &str) -> Page {
        let coming = Arc::default();
        let made = page::from_html(html, title, address, &Fetched(&coming), false, &[]);
        Page {
            header: Header {
                id: "1".into(),
                key: address.into(),
                title: title.into(),
                source: "example.org".into(),
                kind: Kind::Book,
                place: String::new(),
                sections: Vec::new(),
            },
            address: address.into(),
            made: Arc::new(made.expect("a page")),
        }
    }

    #[test]
    fn two_documents_with_one_name_are_both_kept_and_one_of_them_only_once() {
        let folder = std::env::temp_dir().join(format!("cobalt-keep-test-{}", std::process::id()));
        let keep = |page: &Page| {
            let (card, inbox) = (folder.join("card"), folder.join("inbox"));
            delivery::deliver_to_folders(&card, &inbox, &to_send(page)).expect("saved")
        };
        let first = page("Untitled", "", "<p>Milk</p><p>Eggs</p>");
        let second = page("Untitled", "", "<p>Present: all of us.</p>");
        assert_eq!(keep(&first), delivery::Saved::New("Untitled.epub".into()));
        assert!(matches!(keep(&second), delivery::Saved::New(name) if name != "Untitled.epub"));
        assert!(!keep(&first).wrote(), "it is there already");
        std::fs::remove_dir_all(&folder).expect("cleared");
    }

    #[test]
    fn a_desktop_with_another_list_is_another_page_though_it_looks_the_same() {
        let window = |title: &str| Section {
            id: "window-1".into(),
            title: title.into(),
            source: "Browser".into(),
            area: [0, 0, 10_000, 10_000],
        };
        let listed = |titles: &[&str]| Header {
            kind: Kind::Desktop,
            sections: titles.iter().map(|title| window(title)).collect(),
            ..Header::default()
        };
        let (one, two) = (listed(&["Herons"]), listed(&["Herons", "Terns"]));
        assert_eq!(identity(&one, b"dot"), identity(&one, b"dot"));
        assert_ne!(identity(&one, b"dot"), identity(&two, b"dot"));
        assert_ne!(identity(&one, b"dot"), identity(&one, b"another"));
        assert_eq!(identity(&Header::default(), b"dot"), page::digest(b"dot"));
    }

    #[test]
    fn only_what_is_a_link_in_a_page_may_be_opened_from_it() {
        let html = "<p>See <a href=\"https://example.org/a?b=1&amp;c=2\">the tables</a>.</p>";
        let made = page("Notes", "", html).made;
        assert!(page::links_to(&made.bytes, "https://example.org/a?b=1&c=2"));
        for other in [
            "https://example.org/a",
            "https://example.com/",
            "",
            "the tables",
        ] {
            assert!(!page::links_to(&made.bytes, other), "{other}");
        }
    }

    fn asking(address: &str) -> Request<'_> {
        Request {
            address,
            referer: None,
            kind: kobo_article::Kind::Picture,
            max_bytes: 1024,
            timeout: Duration::from_secs(1),
        }
    }

    #[test]
    fn a_picture_that_has_not_come_is_left_out_and_not_waited_for() {
        let pictures = Pictures::default();
        pictures.put("https://example.org/a.png", Err("Not found.".to_owned()));
        let began = Instant::now();
        let fetched = Fetched(&pictures);
        assert_eq!(
            fetched
                .fetch(&asking("https://example.org/a.png"))
                .err()
                .as_deref(),
            Some("Not found.")
        );
        assert!(fetched.fetch(&asking("https://example.org/b.png")).is_err());
        assert!(began.elapsed() < Duration::from_millis(200));
        // Nothing was written down about it, so it is still fetched later.
        assert!(pictures.get("https://example.org/b.png").is_none());
    }

    #[test]
    fn a_page_with_no_pictures_to_fetch_is_not_kept_waiting() {
        let fetch = Arc::new(Current {
            page: 0,
            latest: Arc::default(),
            pictures: Arc::default(),
        });
        let done = fetch.ahead(
            "<p>Only words, and <img src=\"data:image/png;base64,AA\"></p>",
            "",
        );
        assert_eq!(
            done.recv_timeout(STRAGGLERS_PATIENCE),
            Err(RecvTimeoutError::Disconnected)
        );
    }
}
