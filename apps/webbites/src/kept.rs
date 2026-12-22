//! Articles kept on the reader to be read without Wi-Fi.
//!
//! One file per article on the shelf (the words and the pictures, in
//! Cobalt's own kept-article format), and one store value naming what is
//! there. An article counts as kept only once its file and the index naming
//! it have both been acknowledged, so a story shown as kept opens with the
//! radio off.
//!
//! Cobalt's own keeper fetches pictures only from the page's own host, and an
//! article's pictures live on the publisher's servers, so this does the
//! fetching itself, with no credential: the account key never leaves
//! `api.webbites.io`.

use crate::{
    api,
    model::{self, Detail},
};
use kobo_bookview::offline::{Kept, ARTICLE_BYTES};
use kobo_bookview::MAX_PICTURE_BYTES;
use kobo_sdk::{
    Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreResult, Task, TaskError, TaskId,
    TaskOutcome,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The store value that names what is kept.
pub const KEY: &str = "kept-v1";
/// The start of every file this keeps on the shelf.
const PREFIX: &str = "webbites-kept";
/// The most bookmarks kept, across every board kept offline.
pub const MOST_BOOKMARKS: usize = 40;
/// The most files kept at once, however many the reader asks for: the latest
/// articles, the feeds kept whole, and the bookmarks.
const MOST: usize = 1000;
/// What a bookmark's id is written as, so it cannot be an article's.
const BOOKMARK: &str = "bm:";

#[must_use]
pub fn bookmark_key(id: &str) -> String {
    format!("{BOOKMARK}{id}")
}
/// The most pictures kept with one article.
const PICTURES: usize = 10;
/// What one article may weigh, pictures included.
const WEIGHT: usize = 3 * 1024 * 1024;
const INDEX_MAGIC: &str = "webbites-kept-v1\n";

/// What an answer meant to the keeper.
#[derive(Debug)]
pub enum Heard {
    /// Not the keeper's.
    Elsewhere,
    /// The keeper's, and nothing a reader can see has changed.
    Quiet,
    /// What is kept changed.
    Changed,
    /// A kept article was read back and can be opened.
    Opened(String, Kept),
    /// A kept article could not be read back; it is no longer kept.
    Unreadable(String),
}

#[derive(Debug)]
enum Step {
    Detail,
    File(String),
    /// Asked the service to fetch the full text, which the feed has on but
    /// this article has not got to. The article is read again afterwards.
    Extract,
    /// The front of `figures` is the one being fetched.
    Figures,
}

#[derive(Debug)]
struct Job {
    id: String,
    /// The article's own page, which pictures with no host are resolved on.
    origin: String,
    detail: Option<Detail>,
    markup: String,
    step: Step,
    task: Option<TaskId>,
    /// Whether the full text has been asked for already, so it is asked once.
    extracted: bool,
    figures: VecDeque<(String, String)>,
    pictures: Vec<(String, Vec<u8>)>,
    weight: usize,
    upload: Option<ShelfUpload>,
    size: u64,
}

#[derive(Debug, Default)]
pub struct Keeper {
    index: BTreeMap<String, u64>,
    saved: BTreeMap<String, u64>,
    loaded: bool,
    writing: Option<BTreeMap<String, u64>>,
    queue: VecDeque<String>,
    job: Option<Job>,
    reading: Option<(String, ShelfDownload)>,
    /// Whether what is kept carries its pictures.
    images: bool,
    /// The articles of feeds that have full-text extraction on: asked for
    /// their full text when the service has not fetched it yet.
    extract: BTreeSet<String>,
}

impl Keeper {
    pub fn start(context: &mut Context) {
        context.store().load(KEY);
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.index.len()
    }

    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.index.values().sum()
    }

    #[must_use]
    pub fn owns(&self, task: TaskId) -> bool {
        self.job.as_ref().is_some_and(|job| job.task == Some(task))
    }

    /// Makes what is kept be these articles, newest first: the ones already
    /// here stay, the ones not wanted any more go, and the rest are fetched
    /// one at a time. `extract` names the ones whose feed has full-text
    /// extraction on. `images` is whether a kept article carries its
    /// pictures; a change of it keeps everything again.
    pub fn want(
        &mut self,
        context: &mut Context,
        ids: &[String],
        extract: BTreeSet<String>,
        images: bool,
    ) {
        if !self.loaded {
            return;
        }
        self.extract = extract;
        if self.images != images {
            self.clear(context);
            self.images = images;
        }
        let ids = &ids[..ids.len().min(MOST)];
        self.drop_where(context, |id| !ids.iter().any(|wanted| wanted == id));
        self.queue = ids
            .iter()
            .filter(|id| !self.index.contains_key(*id))
            .filter(|id| self.job.as_ref().is_none_or(|job| &job.id != *id))
            .cloned()
            .collect();
        self.pump(context);
    }

    /// Takes everything off the device.
    pub fn clear(&mut self, context: &mut Context) {
        self.drop_where(context, |_| true);
    }

    fn drop_where(&mut self, context: &mut Context, gone: impl Fn(&str) -> bool) {
        self.queue.retain(|id| !gone(id));
        if self.job.as_ref().is_some_and(|job| gone(&job.id)) {
            if let Some(task) = self.job.take().and_then(|job| job.task) {
                context.cancel(task);
            }
        }
        let removed: Vec<String> = self.index.keys().filter(|id| gone(id)).cloned().collect();
        if removed.is_empty() {
            return;
        }
        for id in &removed {
            self.index.remove(id);
        }
        // The index first, then the files: a power cut in between costs space
        // rather than an article the index promised.
        self.flush(context);
        for id in removed {
            context.shelf().remove(file(&id));
        }
    }

    /// Reads a kept article back. The answer is [`Heard::Opened`].
    pub fn open(&mut self, context: &mut Context, id: &str) -> bool {
        if !self.index.contains_key(id) {
            return false;
        }
        let mut read = ShelfDownload::new(file(id)).at_most(WEIGHT + ARTICLE_BYTES);
        read.start(context);
        self.reading = Some((id.to_owned(), read));
        true
    }

    pub fn stop_opening(&mut self) {
        self.reading = None;
    }

    /// Starts the next article if none is under way, and asks for the next
    /// thing the one under way needs when a lane is free.
    pub fn pump(&mut self, context: &mut Context) {
        if self.job.is_none() {
            let Some(id) = self.queue.pop_front() else {
                return;
            };
            self.job = Some(Job {
                id,
                origin: String::new(),
                detail: None,
                markup: String::new(),
                step: Step::Detail,
                task: None,
                extracted: false,
                figures: VecDeque::new(),
                pictures: Vec::new(),
                weight: 0,
                upload: None,
                size: 0,
            });
        }
        self.advance(context);
    }

    fn advance(&mut self, context: &mut Context) {
        let Some(job) = self.job.as_mut() else {
            return;
        };
        if job.task.is_some() || job.upload.is_some() {
            return;
        }
        match &job.step {
            Step::Detail => {
                job.task = context.spawn(match job.id.strip_prefix(BOOKMARK) {
                    Some(bookmark) => api::bookmark(bookmark),
                    None => api::item(&job.id),
                });
            }
            Step::File(url) => job.task = context.spawn(api::file(url)),
            Step::Extract => job.task = context.spawn(api::extract(&job.id)),
            Step::Figures => {
                if let Some((_, url)) = job.figures.front() {
                    job.task = context.spawn(Task::Fetch {
                        url: url.clone(),
                        offset: 0,
                        max_bytes: MAX_PICTURE_BYTES,
                        credential: None,
                        headers: Vec::new(),
                    });
                    return;
                }
                let kept = Kept {
                    origin: std::mem::take(&mut job.origin),
                    html: std::mem::take(&mut job.markup),
                    pictures: std::mem::take(&mut job.pictures),
                };
                let bytes = kept.encode();
                job.size = bytes.len() as u64;
                let mut upload = ShelfUpload::new(file(&job.id), bytes);
                upload.start(context);
                job.upload = Some(upload);
            }
        }
    }

    /// Gives up on the article under way, to be tried again at the next sync.
    /// When the radio is gone the rest would fail the same way.
    fn abandon(&mut self, context: &mut Context, offline: bool) -> Heard {
        self.job = None;
        if offline {
            self.queue.clear();
        }
        self.pump(context);
        Heard::Quiet
    }

    /// Takes a finished task, if it was the keeper's.
    pub fn task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> Heard {
        let images = self.images;
        let Some(job) = self.job.as_mut().filter(|job| job.task == Some(task)) else {
            return Heard::Elsewhere;
        };
        job.task = None;
        let lost = match outcome {
            TaskOutcome::Completed(_) => None,
            TaskOutcome::Failed(error) => Some(*error),
            TaskOutcome::Cancelled => return self.abandon(context, false),
        };
        match (&job.step, outcome) {
            // Whatever the service said, the article is read again: it has
            // the full text now, or it has the feed's own, which is what a
            // feed the service could not extract is kept with.
            (Step::Extract, _) => {
                if lost == Some(TaskError::Offline) {
                    return self.abandon(context, true);
                }
                job.step = Step::Detail;
            }
            (Step::Detail, TaskOutcome::Completed(bytes)) => {
                let is_bookmark = job.id.starts_with(BOOKMARK);
                let parsed = if is_bookmark {
                    api::parse_bookmark_detail(bytes)
                } else {
                    api::parse_detail(bytes)
                };
                let Ok(detail) = parsed else {
                    return self.abandon(context, false);
                };
                job.origin.clone_from(&detail.link);
                if detail.extracted_url.is_none()
                    && detail.extracted_text.trim().is_empty()
                    && !job.extracted
                    && !is_bookmark
                    && self.extract.contains(&job.id)
                {
                    job.extracted = true;
                    job.step = Step::Extract;
                } else if let Some(url) = detail.extracted_url.clone() {
                    job.step = Step::File(url);
                    job.detail = Some(detail);
                } else {
                    job.markup = detail.markup(None, images);
                    job.begin_figures(images);
                }
            }
            (Step::File(_), TaskOutcome::Completed(bytes)) => {
                let file = (bytes.len() <= model::MAX_BODY)
                    .then(|| String::from_utf8_lossy(bytes).into_owned());
                let Some(detail) = job.detail.take() else {
                    return self.abandon(context, false);
                };
                job.markup = detail.markup(file.as_deref(), images);
                job.begin_figures(images);
            }
            (Step::Figures, _) => {
                let name = job.figures.pop_front().map(|(name, _)| name);
                match (outcome, name) {
                    (TaskOutcome::Completed(bytes), Some(name)) => {
                        if kobo_image::size(bytes).is_ok() && job.weight + bytes.len() <= WEIGHT {
                            job.weight += bytes.len();
                            job.pictures.push((name, bytes.clone()));
                        }
                    }
                    // Writing the article now would keep it without the
                    // pictures still to come and call it kept.
                    (TaskOutcome::Failed(error), _) if error.worth_retrying() => {
                        return self.abandon(context, *error == TaskError::Offline);
                    }
                    // A picture the site will not give is read as its caption.
                    _ => {}
                }
            }
            _ => {
                return self.abandon(context, lost == Some(TaskError::Offline));
            }
        }
        self.advance(context);
        Heard::Quiet
    }

    pub fn loaded(&mut self, context: &mut Context, result: &StoreResult) -> Heard {
        if let StoreResult::Loaded { value, .. } = result {
            if let Some(index) = decode_index(value.as_deref().unwrap_or_default()) {
                self.saved.clone_from(&index);
                self.index = index;
                self.loaded = true;
                self.pump(context);
            }
        }
        Heard::Changed
    }

    pub fn saved(&mut self, context: &mut Context, result: &StoreResult) -> Heard {
        if let Some(written) = self.writing.take() {
            if matches!(result, StoreResult::Saved { .. }) {
                self.saved = written;
                self.flush(context);
            }
        }
        Heard::Changed
    }

    /// Takes a shelf answer, if it was for one of the keeper's files.
    pub fn shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> Heard {
        if !name.starts_with(PREFIX) {
            return Heard::Elsewhere;
        }
        if let Some((id, read)) = self
            .reading
            .as_mut()
            .filter(|(_, read)| read.name() == name)
        {
            let id = id.clone();
            match read.advance(context, result) {
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => return Heard::Quiet,
                ShelfProgress::Done => {
                    let bytes = self.reading.take().map(|(_, read)| read.take());
                    if let Some(kept) = bytes.as_deref().and_then(Kept::decode) {
                        return Heard::Opened(id, kept);
                    }
                }
                ShelfProgress::Failed(_) => self.reading = None,
            }
            // A file that would not read stops being claimed, so it can be
            // kept again.
            self.drop_where(context, |known| known == id);
            return Heard::Unreadable(id);
        }
        let Some(job) = self.job.as_mut() else {
            return Heard::Quiet;
        };
        let Some(upload) = job.upload.as_mut().filter(|upload| upload.name() == name) else {
            return Heard::Quiet;
        };
        match upload.advance(context, result) {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => Heard::Quiet,
            ShelfProgress::Done => {
                let (id, size) = (job.id.clone(), job.size);
                self.job = None;
                self.index.insert(id, size);
                self.flush(context);
                self.pump(context);
                Heard::Changed
            }
            // No room: left for the next sync rather than asked again now.
            ShelfProgress::Failed(_) => {
                self.job = None;
                self.queue.clear();
                Heard::Quiet
            }
        }
    }

    fn flush(&mut self, context: &mut Context) {
        if !self.loaded || self.writing.is_some() || self.index == self.saved {
            return;
        }
        context.store().save(KEY, encode_index(&self.index));
        self.writing = Some(self.index.clone());
    }
}

impl Job {
    fn begin_figures(&mut self, images: bool) {
        self.step = Step::Figures;
        if !images {
            return;
        }
        self.figures = model::figure_sources(&self.markup)
            .into_iter()
            .filter_map(|name| {
                let url = model::picture_address(&self.origin, &name)?;
                Some((name, url))
            })
            .take(PICTURES)
            .collect();
    }
}

fn file(id: &str) -> String {
    let digest = kobo_net::sha256::hex_digest(id.as_bytes());
    format!("{PREFIX}-{}", &digest[..40])
}

fn encode_index(index: &BTreeMap<String, u64>) -> Vec<u8> {
    let mut out = String::from(INDEX_MAGIC);
    for (id, size) in index {
        out.push_str(&format!("{id}\t{size}\n"));
    }
    out.into_bytes()
}

fn decode_index(bytes: &[u8]) -> Option<BTreeMap<String, u64>> {
    if bytes.is_empty() {
        return Some(BTreeMap::new());
    }
    let mut index = BTreeMap::new();
    for line in std::str::from_utf8(bytes)
        .ok()?
        .strip_prefix(INDEX_MAGIC)?
        .lines()
    {
        let (id, size) = line.split_once('\t')?;
        if id.is_empty() || index.insert(id.to_owned(), size.parse().ok()?).is_some() {
            return None;
        }
    }
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_survives_a_round_trip_and_refuses_anything_else() {
        let index: BTreeMap<String, u64> =
            [("AbC123".to_owned(), 4096), ("Zz9".to_owned(), 1)].into();
        assert_eq!(decode_index(&encode_index(&index)), Some(index));
        assert_eq!(decode_index(b""), Some(BTreeMap::new()));
        assert_eq!(decode_index(b"not an index"), None);
        assert_eq!(decode_index(b"webbites-kept-v1\nA\t1\nA\t2\n"), None);
    }

    use kobo_sdk::{action_id, AppRunner, Command, Credential, KoboApp};

    /// The smallest app that routes answers to a keeper, so its whole round
    /// trip can be driven the way the runtime would drive it.
    #[derive(Default)]
    struct Probe {
        keeper: Keeper,
        opened: Option<Kept>,
    }

    impl KoboApp for Probe {
        fn on_start(&mut self, context: &mut Context) {
            Keeper::start(context);
        }
        fn on_action(&mut self, context: &mut Context, action: kobo_sdk::ActionId) {
            if action == action_id("keep") {
                self.keeper
                    .want(context, &["ArticleA01".to_owned()], BTreeSet::new(), true);
            } else if action == action_id("keep-full") {
                self.keeper.want(
                    context,
                    &["ArticleA01".to_owned()],
                    BTreeSet::from(["ArticleA01".to_owned()]),
                    true,
                );
            } else if action == action_id("drop") {
                self.keeper.want(context, &[], BTreeSet::new(), true);
            } else {
                self.keeper.open(context, "ArticleA01");
            }
        }
        fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
            self.keeper.task(context, task, &outcome);
        }
        fn on_load(&mut self, context: &mut Context, _: &str, result: StoreResult) {
            self.keeper.loaded(context, &result);
        }
        fn on_save(&mut self, context: &mut Context, _: &str, result: StoreResult) {
            self.keeper.saved(context, &result);
        }
        fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
            if let Heard::Opened(_, kept) = self.keeper.shelf(context, name, &result) {
                self.opened = Some(kept);
            }
        }
    }

    fn spawned(commands: &[Command]) -> (TaskId, &Task) {
        let all: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                Command::Spawn { task, work } => Some((*task, work)),
                _ => None,
            })
            .collect();
        assert_eq!(all.len(), 1, "{all:?}");
        all[0]
    }

    fn fetched(task: &Task) -> (&str, Option<&Credential>) {
        match task {
            Task::Fetch {
                url, credential, ..
            } => (url, credential.as_ref()),
            other => panic!("{other:?}"),
        }
    }

    fn png() -> Vec<u8> {
        vec![
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 0, 0, 0, 0, 58, 126, 155, 85, 0, 0, 0, 10, 73, 68, 65, 84, 120, 156, 99, 104, 0, 0,
            0, 130, 0, 129, 119, 205, 114, 182, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ]
    }

    fn written(commands: &[Command]) -> Option<(String, u32)> {
        commands.iter().find_map(|c| match c {
            Command::Store(kobo_sdk::StoreRequest::ShelfWrite { name, bytes, .. }) => {
                Some((name.clone(), u32::try_from(bytes.len()).expect("small")))
            }
            _ => None,
        })
    }

    /// An article is fetched, its picture fetched from the publisher's own
    /// host with no credential, written to the shelf, and counted as kept
    /// only once the index naming it is acknowledged. Then it reads back
    /// whole with the network not asked at all.
    #[test]
    fn an_article_is_kept_with_its_picture_and_reads_back_without_the_network() {
        let mut runner = AppRunner::new(Probe::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: KEY.into(),
            value: None,
        });
        let commands = runner.action(action_id("keep"));
        let (task, work) = spawned(&commands);
        let (url, credential) = fetched(work);
        assert!(url.ends_with("/v1/rss/items/ArticleA01"));
        assert_eq!(credential, Some(&Credential::bearer("webbites")));
        let detail = r#"{"item":{"id":"ArticleA01","title":"Story","link":"https://news.example/story",
            "extractedFileUrl":"https://files.webbites.io/a1.html","aiSummary":null}}"#;
        let commands = runner.task_outcome(task, TaskOutcome::Completed(detail.into()));
        let (task, work) = spawned(&commands);
        assert_eq!(fetched(work).0, "https://files.webbites.io/a1.html");
        assert_eq!(fetched(work).1, None);
        let page = r#"<p>Words.</p><img src="//cdn.example/cat.png" alt="A cat">"#;
        let commands = runner.task_outcome(task, TaskOutcome::Completed(page.into()));
        let (task, work) = spawned(&commands);
        assert_eq!(fetched(work), ("https://cdn.example/cat.png", None));
        let commands = runner.task_outcome(task, TaskOutcome::Completed(png()));
        let (name, size) = written(&commands).expect("the article is written to the shelf");
        assert!(
            !runner.app().keeper.index.contains_key("ArticleA01"),
            "not kept yet"
        );
        let commands = runner.store_result(StoreResult::ShelfWritten { name, size });
        assert!(commands.iter().any(|c| matches!(c,
            Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == KEY)));
        assert_eq!(runner.app().keeper.count(), 1);
        runner.store_result(StoreResult::Saved { key: KEY.into() });

        let commands = runner.action(action_id("open"));
        let Some(Command::Store(kobo_sdk::StoreRequest::ShelfRead { name, .. })) = commands
            .iter()
            .find(|c| matches!(c, Command::Store(kobo_sdk::StoreRequest::ShelfRead { .. })))
        else {
            panic!("the file is read back from the shelf");
        };
        assert!(commands.iter().all(|c| !matches!(c, Command::Spawn { .. })));
        let file = {
            let mut up = Vec::new();
            // What was written is what reads back: encode it the same way.
            let kept = Kept {
                origin: "https://news.example/story".into(),
                html: "<p>Words.</p>".into(),
                pictures: vec![("//cdn.example/cat.png".into(), png())],
            };
            up.extend(kept.encode());
            up
        };
        runner.store_result(StoreResult::ShelfRead {
            name: name.clone(),
            offset: 0,
            size: u32::try_from(file.len()).expect("small"),
            bytes: file,
        });
        let kept = runner.app().opened.as_ref().expect("the article opened");
        assert_eq!(kept.pictures.len(), 1);
        assert_eq!(kept.origin, "https://news.example/story");

        // Not wanted any more: the index first, then the file.
        let commands = runner.action(action_id("drop"));
        assert!(commands.iter().any(|c| matches!(c,
            Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == KEY)));
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::Store(kobo_sdk::StoreRequest::ShelfRemove { .. })
        )));
        assert_eq!(runner.app().keeper.count(), 0);
    }

    /// A feed with full-text extraction on has its article's full text asked
    /// for when the service has none yet, and the article is kept with it.
    #[test]
    fn an_article_of_an_extracting_feed_is_kept_with_its_full_text() {
        let mut runner = AppRunner::new(Probe::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: KEY.into(),
            value: None,
        });
        let commands = runner.action(action_id("keep-full"));
        let (task, work) = spawned(&commands);
        assert!(fetched(work).0.ends_with("/v1/rss/items/ArticleA01"));
        let bare = r#"{"item":{"id":"ArticleA01","title":"Story","link":"https://news.example/story",
            "extractedFileUrl":null,"extractedText":null,"rssContentHtml":"<p>Teaser.</p>"}}"#;
        let commands = runner.task_outcome(task, TaskOutcome::Completed(bare.into()));
        let (task, work) = spawned(&commands);
        let Task::Post {
            url, credential, ..
        } = work
        else {
            panic!("{work:?}");
        };
        assert!(url.ends_with("/v1/rss/items/ArticleA01/extract"), "{url}");
        assert_eq!(credential.as_ref(), Some(&Credential::bearer("webbites")));
        // Read again, it has the text, and is written with it.
        let commands = runner.task_outcome(task, TaskOutcome::Completed(b"{}".to_vec()));
        let (task, work) = spawned(&commands);
        assert!(fetched(work).0.ends_with("/v1/rss/items/ArticleA01"));
        let full = r#"{"item":{"id":"ArticleA01","title":"Story","link":"https://news.example/story",
            "extractedText":"The whole story.","rssContentHtml":"<p>Teaser.</p>"}}"#;
        let commands = runner.task_outcome(task, TaskOutcome::Completed(full.into()));
        assert!(written(&commands).is_some(), "{commands:?}");
    }

    #[test]
    fn a_files_name_is_a_digest_so_no_id_can_break_the_shelf() {
        let name = file("a/b c");
        assert!(name.starts_with(PREFIX) && !name.contains('/') && name.len() < 64);
        assert_ne!(file("a"), file("b"));
    }
}
