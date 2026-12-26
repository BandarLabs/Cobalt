//! Making the morning's paper: asking the feeds, choosing what goes in,
//! fetching a photograph for each story, and handing over a finished issue.
//!
//! The paper is finished or it does not exist. Nothing here touches the paper
//! already on the reader, so one that cannot be made leaves yesterday's where
//! it was. The size is set in minutes before anything is read, and choosing
//! stops when the minutes are spent, however much more the feeds have.

use crate::feed::{self, Item};
use crate::paper::{photo_name, Paper, Short, Story};
use crate::sources::{host, Source, YOURS};
use crate::tidy::{cut, tidy, Tidied};
use kobo_sdk::clock::Date;
use kobo_sdk::failure::{Problem, Service};
use kobo_sdk::{Context, Task, TaskError, TaskId, TaskOutcome};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Feeds asked at once. The runtime allows four tasks an application, and one
/// is left for the reader itself.
const FEEDS_AT_ONCE: usize = 3;
const PHOTOS_AT_ONCE: usize = 2;
/// The most of one feed that is fetched. The largest starter feed is under a
/// megabyte and newest stories come first.
const MOST_FEED: u32 = 4 * 1024 * 1024;
const MOST_PHOTO: u32 = 3 * 1024 * 1024;
/// Stories looked at in one feed. A feed holds weeks of them.
const FROM_ONE_FEED: usize = 24;
/// Bytes of photographs one paper may hold.
const ALL_PHOTOS: usize = 8 * 1024 * 1024;
const MOST_PHOTOS: usize = 24;
/// A photograph past this is made smaller before it is kept.
const LARGE_PHOTO: usize = 600 * 1024;

const DAY: u64 = 86_400_000;
/// Older than this, a story waits until the newer ones have had their turn.
const FRESH: u64 = 4 * DAY;
/// Older than this, it is not news to anybody.
const OLD: u64 = 30 * DAY;

const MOST_SHORTS: usize = 8;
const SHORTS_A_SOURCE: usize = 2;
/// Fewer minutes than this left over are left over.
const NOT_WORTH: u32 = 3;

/// What one answer meant.
#[derive(Debug)]
pub enum Heard {
    /// Not a task of the press.
    Elsewhere,
    /// Still working. Whether the progress on screen is out of date.
    Working(bool),
    Made(Box<Made>),
    Stopped(Trouble),
}

/// A finished paper, not yet on the shelf.
#[derive(Clone, Debug)]
pub struct Made {
    pub paper: Paper,
    pub photos: Vec<(String, Vec<u8>)>,
    /// The marks of everything in it, so no later paper prints it again.
    pub used: Vec<String>,
}

/// Why there is no paper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Trouble {
    /// No feed could be reached, and why.
    Unreached(Problem),
    /// Something answered for every feed, and it was not a feed. A network
    /// that wants signing in to does this.
    NotFeeds,
    /// Every feed that answered has nothing that was not already printed.
    NothingNew,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stage {
    Asking,
    Choosing,
    Photographs,
    Done,
}

/// What is left to choose from in one feed.
#[derive(Debug, Default)]
struct Pile {
    fresh: VecDeque<Item>,
    older: VecDeque<Item>,
    language: Option<String>,
    shorts: usize,
}

/// A story chosen for the paper, with the address of its photograph.
#[derive(Debug)]
struct Chosen {
    story: Story,
    photo: Option<String>,
    bytes: Option<Vec<u8>>,
    source: usize,
}

#[derive(Debug)]
pub struct Press {
    date: Date,
    now: u64,
    sources: Vec<Source>,
    minutes: u32,
    pictures: bool,
    printed: BTreeSet<String>,
    stage: Stage,
    next: usize,
    asking: BTreeMap<TaskId, usize>,
    answered: usize,
    piles: Vec<Pile>,
    missing: Vec<usize>,
    trouble: Option<Problem>,
    turn: usize,
    into_older: bool,
    chosen: Vec<Chosen>,
    shorts: Vec<(usize, Short)>,
    /// The shortest story that was too long for the minutes left, printed by
    /// itself if nothing else was found.
    reserve: Option<Chosen>,
    used: Vec<String>,
    titles: BTreeSet<String>,
    tick: Option<TaskId>,
    photos: VecDeque<usize>,
    held: usize,
}

/// The mark a story is remembered by: the start of a digest of its address,
/// which stays the same when a publisher corrects the headline.
#[must_use]
pub fn mark(item: &Item) -> String {
    let named = if item.link.is_empty() {
        &item.title
    } else {
        &item.link
    };
    let mut digest = kobo_bookview::positions::identity(named);
    digest.truncate(16);
    digest
}

impl Press {
    /// Sets the press up. `day_of` is the day on the paper, `now` the moment
    /// in milliseconds since 1970, and `printed` the marks of everything
    /// earlier papers held.
    #[must_use]
    pub fn new(
        date: Date,
        now: u64,
        sources: Vec<Source>,
        minutes: u32,
        pictures: bool,
        printed: BTreeSet<String>,
    ) -> Self {
        // The feed that is asked first gets the first choice of the space, so
        // a different one is first each day.
        let turn = if sources.is_empty() {
            0
        } else {
            usize::from(date.day) % sources.len()
        };
        let piles = sources.iter().map(|_| Pile::default()).collect();
        Self {
            date,
            now,
            sources,
            minutes,
            pictures,
            printed,
            stage: Stage::Asking,
            next: 0,
            asking: BTreeMap::new(),
            answered: 0,
            piles,
            missing: Vec::new(),
            trouble: None,
            turn,
            into_older: false,
            chosen: Vec::new(),
            shorts: Vec::new(),
            reserve: None,
            used: Vec::new(),
            titles: BTreeSet::new(),
            tick: None,
            photos: VecDeque::new(),
            held: 0,
        }
    }

    #[must_use]
    pub const fn date(&self) -> Date {
        self.date
    }

    /// How many feeds have been heard from, and how many there are.
    #[must_use]
    pub fn progress(&self) -> (usize, usize) {
        (self.answered, self.sources.len())
    }

    /// Whether the reading is over and the paper is being put together.
    #[must_use]
    pub fn is_setting(&self) -> bool {
        self.stage != Stage::Asking
    }

    /// Asks for whatever there is room to ask for.
    pub fn pump(&mut self, context: &mut Context) {
        match self.stage {
            Stage::Asking => {
                while self.next < self.sources.len() && self.asking.len() < FEEDS_AT_ONCE {
                    let url = self.sources[self.next].url.clone();
                    // Tried twice before it is given up on. A reader that has
                    // just been woken has not joined its Wi-Fi yet, and the
                    // first feed asked is the one that would pay for it.
                    let Some(task) = context.spawn_retrying(fetch(url, MOST_FEED)) else {
                        break;
                    };
                    self.asking.insert(task, self.next);
                    self.next += 1;
                }
            }
            Stage::Choosing => {
                if self.tick.is_none() {
                    self.tick = context.spawn(Task::Sleep { seconds: 0 });
                }
            }
            Stage::Photographs => {
                while self.asking.len() < PHOTOS_AT_ONCE {
                    let Some(&at) = self.photos.front() else {
                        break;
                    };
                    let Some(url) = self.chosen[at].photo.clone() else {
                        self.photos.pop_front();
                        continue;
                    };
                    let work = fetch(url, MOST_PHOTO);
                    if !work.is_sendable() {
                        self.photos.pop_front();
                        continue;
                    }
                    let Some(task) = context.spawn(work) else {
                        break;
                    };
                    self.photos.pop_front();
                    self.asking.insert(task, at);
                }
            }
            Stage::Done => {}
        }
    }

    /// Lets go of everything in flight.
    pub fn stop(&mut self, context: &mut Context) {
        for task in std::mem::take(&mut self.asking).into_keys() {
            context.cancel(task);
        }
        if let Some(task) = self.tick.take() {
            context.cancel(task);
        }
        self.stage = Stage::Done;
    }

    /// Takes one task's answer.
    pub fn task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> Heard {
        if self.tick == Some(task) {
            self.tick = None;
            return self.choose(context);
        }
        let Some(at) = self.asking.remove(&task) else {
            return Heard::Elsewhere;
        };
        if self.stage == Stage::Photographs {
            if let TaskOutcome::Completed(bytes) = outcome {
                self.take_photo(at, bytes);
            }
            return self.after_photos(context);
        }
        self.take_feed(at, outcome);
        // A reader that has lost its Wi-Fi will not hear from the rest
        // either, and a paper made of the half that did answer is not whole.
        if matches!(outcome, TaskOutcome::Failed(TaskError::Offline)) {
            self.stop(context);
            return Heard::Stopped(self.give_up());
        }
        if self.answered < self.sources.len() {
            self.pump(context);
            return Heard::Working(true);
        }
        if self.missing.len() == self.sources.len() {
            self.stage = Stage::Done;
            return Heard::Stopped(self.give_up());
        }
        self.stage = Stage::Choosing;
        self.pump(context);
        Heard::Working(true)
    }

    fn give_up(&mut self) -> Trouble {
        self.trouble
            .take()
            .map_or(Trouble::NotFeeds, Trouble::Unreached)
    }

    fn take_feed(&mut self, at: usize, outcome: &TaskOutcome) {
        self.answered += 1;
        let read = match outcome {
            TaskOutcome::Completed(bytes) => feed::read(bytes, FROM_ONE_FEED),
            TaskOutcome::Failed(error) => {
                let worse = matches!(error, TaskError::Offline) || self.trouble.is_none();
                if worse {
                    self.trouble = Some(Service::new(&self.sources[at].name).explain(*error));
                }
                None
            }
            TaskOutcome::Cancelled => None,
        };
        let Some(read) = read else {
            self.missing.push(at);
            return;
        };
        // A feed whose list gave it no name goes by its address until it has
        // said its own.
        let source = &mut self.sources[at];
        if source.section == YOURS && source.name == host(&source.url) && !read.title.is_empty() {
            cut(&read.title, 80).clone_into(&mut source.name);
        }
        let pile = &mut self.piles[at];
        pile.language = read
            .language
            .or_else(|| (self.sources[at].section != YOURS).then(|| "en".to_owned()));
        let mut items = read.items;
        items.sort_by_key(|item| std::cmp::Reverse(item.stamp.unwrap_or(self.now)));
        for item in items {
            if self.printed.contains(&mark(&item)) {
                continue;
            }
            let age = self.now.saturating_sub(item.stamp.unwrap_or(self.now));
            if age <= FRESH {
                pile.fresh.push_back(item);
            } else if age <= OLD {
                pile.older.push_back(item);
            }
        }
    }

    /// Reads one candidate a turn, so choosing a paper never holds the panel.
    fn choose(&mut self, context: &mut Context) -> Heard {
        let candidate = if self.left() < NOT_WORTH {
            None
        } else {
            self.next_candidate()
        };
        if let Some((source, item)) = candidate {
            self.consider(source, &item);
            self.pump(context);
            return Heard::Working(false);
        }
        if self.chosen.is_empty() {
            self.chosen.extend(self.reserve.take());
        }
        if self.chosen.is_empty() && self.shorts.is_empty() {
            self.stage = Stage::Done;
            return Heard::Stopped(Trouble::NothingNew);
        }
        self.stage = Stage::Photographs;
        if self.pictures {
            self.photos = (0..self.chosen.len())
                .filter(|at| self.chosen[*at].photo.is_some())
                .take(MOST_PHOTOS)
                .collect();
        }
        self.after_photos(context)
    }

    /// Minutes still to fill.
    fn left(&self) -> u32 {
        let taken: u32 = self
            .chosen
            .iter()
            .map(|chosen| chosen.story.minutes())
            .sum();
        self.minutes.saturating_sub(taken)
    }

    /// The next story in turn: one from each feed before a second from any,
    /// and everything recent before anything older.
    fn next_candidate(&mut self) -> Option<(usize, Item)> {
        loop {
            for step in 0..self.piles.len() {
                let at = (self.turn + step) % self.piles.len();
                let pile = &mut self.piles[at];
                let item = if self.into_older {
                    pile.older.pop_front()
                } else {
                    pile.fresh.pop_front()
                };
                if let Some(item) = item {
                    self.turn = at + 1;
                    return Some((at, item));
                }
            }
            if self.into_older {
                return None;
            }
            self.into_older = true;
        }
    }

    fn consider(&mut self, source: usize, item: &Item) {
        let tidied = tidy(&item.body, &item.title);
        let title = if item.title.is_empty() {
            cut(&tidied.opening, 80).replace('\n', " ")
        } else {
            item.title.clone()
        };
        // Publishers run one story in two of their feeds.
        if title.trim().is_empty() || !self.titles.insert(title.to_lowercase()) {
            return;
        }
        let mark = mark(item);
        if !tidied.is_whole() {
            self.consider_short(source, title, &tidied, mark);
            return;
        }
        let from = &self.sources[source];
        let chosen = Chosen {
            story: Story {
                section: from.section.to_owned(),
                source: from.name.clone(),
                title,
                author: cut(&item.author, 120).to_owned(),
                link: item.link.clone(),
                stamp: item.stamp,
                words: tidied.words,
                opening: tidied.opening,
                html: tidied.html,
                photo: None,
                caption: tidied
                    .photo
                    .as_ref()
                    .map(|photo| cut(&photo.caption, 400).to_owned())
                    .unwrap_or_default(),
            },
            photo: tidied.photo.map(|photo| photo.url),
            bytes: None,
            source,
        };
        if chosen.story.minutes() <= self.left() {
            self.used.push(mark);
            self.chosen.push(chosen);
        } else if self
            .reserve
            .as_ref()
            .is_none_or(|reserve| reserve.story.words > chosen.story.words)
        {
            self.reserve = Some(chosen);
        }
    }

    fn consider_short(&mut self, source: usize, title: String, tidied: &Tidied, mark: String) {
        let pile = &mut self.piles[source];
        if self.into_older || pile.shorts >= SHORTS_A_SOURCE || self.shorts.len() >= MOST_SHORTS {
            return;
        }
        let words = tidied.opening.replace('\n', " ");
        let text = cut(&words, 420);
        if text.split_whitespace().count() < 5 {
            return;
        }
        let whole = text.len() == words.len() && text.ends_with(['.', '!', '?', '\u{201d}']);
        pile.shorts += 1;
        self.used.push(mark);
        self.shorts.push((
            source,
            Short {
                source: self.sources[source].name.clone(),
                title,
                text: if whole {
                    text.to_owned()
                } else {
                    format!(
                        "{}\u{2026}",
                        text.trim_end_matches(['.', ',', ' ', '\u{2026}', '[', ']'])
                    )
                },
            },
        ));
    }

    fn take_photo(&mut self, at: usize, bytes: &[u8]) {
        if let Some(bytes) = printable(bytes) {
            if self.held + bytes.len() <= ALL_PHOTOS {
                self.held += bytes.len();
                self.chosen[at].bytes = Some(bytes);
            }
        }
    }

    fn after_photos(&mut self, context: &mut Context) -> Heard {
        self.pump(context);
        if !self.photos.is_empty() || !self.asking.is_empty() {
            return Heard::Working(false);
        }
        self.stage = Stage::Done;
        Heard::Made(Box::new(self.bind()))
    }

    /// Puts the chosen stories together as a paper.
    fn bind(&mut self) -> Made {
        let language = self.language();
        let mut photos = Vec::new();
        let mut stories = Vec::new();
        for (number, chosen) in std::mem::take(&mut self.chosen).into_iter().enumerate() {
            let mut story = chosen.story;
            match chosen.bytes {
                Some(bytes) => {
                    let name = photo_name(self.date, number);
                    story.photo = Some(name.clone());
                    photos.push((name, bytes));
                }
                // A caption with no picture over it describes nothing.
                None => story.caption.clear(),
            }
            stories.push(story);
        }
        let lead = lead(&stories);
        let mut paper = Paper {
            date: self.date,
            stories,
            shorts: std::mem::take(&mut self.shorts)
                .into_iter()
                .map(|(_, short)| short)
                .collect(),
            missing: self
                .missing
                .iter()
                .map(|at| self.sources[*at].name.clone())
                .collect(),
            language,
        };
        paper.arrange(lead);
        Made {
            paper,
            photos,
            used: std::mem::take(&mut self.used),
        }
    }

    /// The one language everything in the paper is in, if it is one.
    fn language(&self) -> Option<String> {
        let mut languages = self
            .chosen
            .iter()
            .map(|chosen| chosen.source)
            .chain(self.shorts.iter().map(|(source, _)| *source))
            .map(|source| self.piles[source].language.as_deref());
        let first = languages.next()??;
        let plain = |language: &str| {
            language
                .split(['-', '_'])
                .next()
                .unwrap_or(language)
                .to_ascii_lowercase()
        };
        let mut agreed = first.to_owned();
        for language in languages {
            let language = language?;
            if plain(language) != plain(first) {
                return None;
            }
            if language != agreed {
                agreed = plain(first);
            }
        }
        Some(agreed)
    }
}

/// Which story leads. The newest with a photograph and enough to it, since a
/// front page is built round a picture; failing that the newest with enough
/// to it; failing that the newest.
fn lead(stories: &[Story]) -> usize {
    stories
        .iter()
        .enumerate()
        .max_by_key(|(at, story)| {
            (
                story.words >= 400,
                story.photo.is_some(),
                story.stamp,
                std::cmp::Reverse(*at),
            )
        })
        .map_or(0, |(at, _)| at)
}

fn fetch(url: String, max_bytes: u32) -> Task {
    Task::Fetch {
        url,
        offset: 0,
        max_bytes,
        credential: None,
        headers: Vec::new(),
    }
}

/// A photograph fit to keep, or nothing when it cannot be drawn or is too
/// small to be one.
fn printable(bytes: &[u8]) -> Option<Vec<u8>> {
    let (width, height) = kobo_image::size(bytes).ok()?;
    if width < 300 || height < 160 {
        return None;
    }
    if bytes.len() <= LARGE_PHOTO {
        return Some(bytes.to_vec());
    }
    let mut smaller = match kobo_bookview::shrunk_photo(bytes, 700, 500) {
        Some(picture) => picture,
        None => kobo_image::decode(bytes).ok()?,
    }
    .fit(900, 900)
    .ok()?;
    // Sixteen greys are all the panel has, and a file of sixteen greys packs
    // into about half the room.
    smaller.dither(kobo_image::PANEL_GREYS);
    kobo_image::encode_png_grey(smaller.width(), smaller.height(), smaller.grey()).ok()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::paper::tests::CHRISTMAS;
    use kobo_sdk::prelude::{ActionId, AppRunner, Command, KoboApp};
    use std::fmt::Write as _;

    /// Nine in the morning in Greenwich on 25 December 2026.
    pub const NINE: u64 = 1_798_189_200_000;

    /// A feed written for these tests: `(title, words, hours old)`.
    #[must_use]
    pub fn rss(name: &str, items: &[(&str, usize, u64)]) -> Vec<u8> {
        let mut feed = format!("<rss><channel><title>{name}</title><language>en</language>");
        for (title, words, hours) in items {
            let hour = (33 - hours % 24) % 24;
            let day = 25 - hours / 24 - u64::from(hours % 24 > 9);
            let _ = write!(
                feed,
                "<item><title>{title}</title><link>https://{}.example/{}</link>\
                 <pubDate>{day} Dec 2026 {hour:02}:00:00 +0000</pubDate>\
                 <description><![CDATA[<p>{}.</p>]]></description></item>",
                name.to_lowercase().replace(' ', "-"),
                title.replace(' ', "-"),
                vec!["word"; *words].join(" ")
            );
        }
        feed.push_str("</channel></rss>");
        feed.into_bytes()
    }

    fn source(section: &'static str, name: &str) -> Source {
        Source {
            section,
            name: name.to_owned(),
            url: format!("https://{}.example/feed", name.to_lowercase()),
        }
    }

    fn press(minutes: u32) -> Press {
        Press::new(
            CHRISTMAS,
            NINE,
            vec![source("World", "Alpha"), source("Science", "Beta")],
            minutes,
            false,
            BTreeSet::new(),
        )
    }

    /// The press on its own, with nothing drawn and nothing kept.
    struct Bench {
        press: Press,
        said: Option<Heard>,
    }

    impl KoboApp for Bench {
        fn on_start(&mut self, context: &mut Context) {
            self.press.pump(context);
        }

        fn on_action(&mut self, _: &mut Context, _: ActionId) {}

        fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
            match self.press.task(context, task, &outcome) {
                Heard::Working(_) | Heard::Elsewhere => {}
                said => self.said = Some(said),
            }
        }
    }

    /// Runs a press until it has something to say, answering each feed with
    /// what `answer` gives for its address.
    fn run(press: Press, answer: impl Fn(&str) -> TaskOutcome) -> Heard {
        let mut runner = AppRunner::new(Bench { press, said: None });
        let mut waiting: VecDeque<Command> = runner.start().into();
        while let Some(command) = waiting.pop_front() {
            let Command::Spawn { task, work } = command else {
                continue;
            };
            let outcome = match work {
                Task::Fetch { url, .. } => answer(&url),
                _ => TaskOutcome::Completed(Vec::new()),
            };
            waiting.extend(runner.task_outcome(task, outcome));
            if let Some(said) = runner.app_mut().said.take() {
                return said;
            }
        }
        panic!("the press stopped without saying why");
    }

    fn made(heard: Heard) -> Made {
        match heard {
            Heard::Made(made) => *made,
            other => panic!("no paper was made: {other:?}"),
        }
    }

    fn two_feeds(url: &str) -> TaskOutcome {
        TaskOutcome::Completed(if url.contains("alpha") {
            rss(
                "Alpha",
                &[("One", 920, 2), ("Two", 920, 5), ("Three", 920, 9)],
            )
        } else {
            rss("Beta", &[("Four", 920, 1), ("Five", 40, 3)])
        })
    }

    #[test]
    fn a_paper_is_never_longer_than_the_minutes_asked_for() {
        let made = made(run(press(15), two_feeds));
        assert!(made.paper.minutes() <= 15);
        assert_eq!(made.paper.stories.len(), 3, "three of four minutes each");
        assert_eq!(made.paper.shorts.len(), 1);
        assert_eq!(made.used.len(), 4);
        assert!(made.paper.missing.is_empty());
        assert_eq!(made.paper.language.as_deref(), Some("en"));
    }

    #[test]
    fn each_feed_has_a_story_before_any_feed_has_two() {
        let made = made(run(press(8), two_feeds));
        let mut sources = made.paper.sources();
        sources.sort_unstable();
        assert_eq!(sources, ["Alpha", "Beta"]);
    }

    #[test]
    fn a_story_already_printed_is_not_printed_again() {
        let first = made(run(press(60), two_feeds));
        let second = Press::new(
            CHRISTMAS,
            NINE,
            vec![source("World", "Alpha"), source("Science", "Beta")],
            60,
            false,
            first.used.into_iter().collect(),
        );
        assert!(matches!(
            run(second, two_feeds),
            Heard::Stopped(Trouble::NothingNew)
        ));
    }

    #[test]
    fn a_feed_that_does_not_answer_is_named_and_the_rest_are_printed() {
        let made = made(run(press(30), |url| {
            if url.contains("alpha") {
                TaskOutcome::Failed(TaskError::TimedOut)
            } else {
                two_feeds(url)
            }
        }));
        assert_eq!(made.paper.missing, ["Alpha"]);
        assert_eq!(made.paper.stories.len(), 1);
    }

    #[test]
    fn losing_the_wifi_halfway_makes_no_paper_at_all() {
        let heard = run(press(30), |url| {
            if url.contains("beta") {
                TaskOutcome::Failed(TaskError::Offline)
            } else {
                two_feeds(url)
            }
        });
        assert!(matches!(heard, Heard::Stopped(Trouble::Unreached(_))));
    }

    #[test]
    fn a_sign_in_page_in_place_of_every_feed_makes_no_paper() {
        let heard = run(press(30), |_| {
            TaskOutcome::Completed(b"<html>Sign in to the hotel Wi-Fi</html>".to_vec())
        });
        assert!(matches!(heard, Heard::Stopped(Trouble::NotFeeds)));
    }

    #[test]
    fn one_story_too_long_for_the_paper_is_still_printed_when_it_is_all_there_is() {
        let made = made(run(press(15), |url| {
            if url.contains("alpha") {
                TaskOutcome::Completed(rss("Alpha", &[("Long read", 9_000, 2)]))
            } else {
                TaskOutcome::Completed(rss("Beta", &[]))
            }
        }));
        assert_eq!(made.paper.stories.len(), 1);
        assert_eq!(made.paper.stories[0].title, "Long read");
    }

    #[test]
    fn a_feed_sent_without_a_name_is_printed_under_its_own() {
        let mut nameless = source(YOURS, "alpha.example");
        nameless.url = "https://alpha.example/feed".to_owned();
        let press = Press::new(CHRISTMAS, NINE, vec![nameless], 15, false, BTreeSet::new());
        let made = made(run(press, two_feeds));
        assert_eq!(made.paper.stories[0].source, "Alpha");
    }

    #[test]
    fn older_stories_wait_until_the_recent_ones_have_been_used() {
        let answer = |url: &str| {
            TaskOutcome::Completed(if url.contains("alpha") {
                rss("Alpha", &[("Recent", 920, 3), ("Last week", 920, 200)])
            } else {
                rss("Beta", &[("Also recent", 920, 90)])
            })
        };
        let small = made(run(press(8), answer));
        assert!(small
            .paper
            .stories
            .iter()
            .all(|story| story.title != "Last week"));
        let large = made(run(press(30), answer));
        assert_eq!(large.paper.stories.len(), 3);
    }

    #[test]
    fn the_lead_is_a_recent_story_with_a_photograph() {
        let story = |stamp, words, photo: bool| Story {
            stamp: Some(stamp),
            words,
            photo: photo.then(|| "photo".to_owned()),
            ..Story::default()
        };
        assert_eq!(
            lead(&[
                story(30, 900, false),
                story(10, 900, true),
                story(20, 900, true),
                story(40, 200, true),
            ]),
            2
        );
        assert_eq!(lead(&[]), 0);
    }

    #[test]
    fn a_picture_too_small_or_too_damaged_to_print_is_left_out() {
        assert_eq!(printable(b"not a picture"), None);
        let badge = kobo_image::encode_png_grey(120, 60, &[0; 7_200]).expect("a picture");
        assert_eq!(printable(&badge), None);
        let photo = kobo_image::encode_png_grey(400, 300, &vec![80; 120_000]).expect("a picture");
        assert_eq!(printable(&photo), Some(photo));
    }
}
