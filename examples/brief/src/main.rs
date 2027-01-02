//! A brief that is ready before you open it.
//!
//! This exists to demonstrate the one lifecycle e-readers actually need, and
//! the one a mobile framework would call backgrounding. It is not a feed
//! reader with extra steps: the whole point is what happens when you *leave*.
//!
//! ## What it demonstrates
//!
//! Tap Refresh and it starts fetching. Go back to the launcher and open
//! something else. The fetch keeps running, because leaving an application no
//! longer stops it: the runtime keeps the process, the work in flight and the
//! memory, and tells the application it is no longer being looked at. Come back
//! and the brief is finished and drawn, with no reload and no second fetch.
//!
//! Under the previous design, leaving killed the process and returning started
//! it again from nothing, so this application could not have existed.
//!
//! ## Why it saves the moment it goes to the background
//!
//! [`KoboApp::on_background`] is the last certain moment. A reader closes an
//! e-reader by shutting a cover and may not open it for a week, and the device
//! may run its battery flat in between. So the brief is written then, and on
//! every arrival, rather than on the way out.
//!
//! ## Why the cached copy is shown before the fetch finishes
//!
//! The panel holds an image at zero power, so there is nothing to cover and no
//! reason to show a spinner. Yesterday's brief with an honest "as of" line is
//! more use than a blank screen, and it means the application is readable with
//! no network at all.
//!
//! ## Why it refreshes itself
//!
//! A brief that waits for a tap is a brief that is always yesterday's. Once an
//! owner has refreshed it once, it asks the runtime to wake it each morning and
//! refreshes then, and it refreshes again whenever it is opened more than six
//! hours after the last one. Each story behind a headline is kept on the
//! device as it arrives, with its pictures, so the morning's brief reads on a
//! train with the radio off.

mod feeds;
mod sources;

use kobo_bookview::offline::{Heard, Keeper};
use kobo_bookview::positions::{self, Progress};
use kobo_bookview::{BookView, PictureHosts};
use kobo_feed::discover;
use kobo_json::Value;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Failure, Glyph, KoboApp, LogLevel, Position,
    RowEdge, Screen, ScreenBuilder, Space, StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use sources::{origin, List, Source, Sources};
use std::collections::{HashSet, VecDeque};
use std::process::ExitCode;
use std::time::Duration;

/// The source list's page turns.
const SOURCES_BACK: &str = "sources-back";
const SOURCES_NEXT: &str = "sources-next";

/// How many stories a brief holds.
///
/// Six was one panel's worth, and it was too few: a morning's brief that
/// runs out before the coffee does sends an owner back to a browser. Twelve
/// is two panels at the size most people read at, which is still a brief and
/// not a feed to be managed.
const STORIES: usize = 12;

/// How old a brief may be before opening the application fetches a new one.
///
/// Long enough that flicking in and out of the application during a morning
/// costs no radio, short enough that the evening's brief is not the morning's.
const STALE_SECONDS: u64 = 6 * 60 * 60;

/// The local hour the morning wake is asked for.
///
/// Early enough that the brief is ready before anybody reads it, and late
/// enough that the night's stories have reached the front page.
const WAKE_HOUR: u64 = 6;

/// The largest reply worth reading for either request.
///
/// The index is a few thousand ids and an item is a few hundred bytes. Asking
/// for less than the runtime's ceiling is what keeps a background refresh from
/// costing radio time nobody asked for.
const CEILING: u32 = 64 * 1024;

const REFRESH: &str = "refresh";
const ADD_FEED: &str = "add-feed";
const DONE: &str = "close-sources";
/// Which sources are ticked, kept apart from the stories they gave.
const CHOICE: &str = "brief-sources";
/// The brief, its source and when it was fetched.
const STORED: &str = "brief-v2";
/// The brief written before any of that was kept. Carried forward once.
const OLD_STORED: &str = "brief";
/// The most of one article this reads. A news page is a few dozen kilobytes;
/// past this it is a page of advertising with an article in it somewhere.
const ARTICLE_CEILING: u32 = 512 * 1024;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Story {
    /// The item number on Hacker News, which is what the story is kept on the
    /// device under. Empty for a brief written before it was recorded.
    id: String,
    title: String,
    site: String,
    /// Where the story itself is, when it is somewhere other than the index.
    url: String,
    /// What the poster wrote, for the questions and the show-and-tell, which
    /// have no address of their own.
    text: String,
    /// The name of the source that gave it, which is how the brief knows
    /// where its own stories came from after the choice has moved on.
    from: String,
    /// The article itself, when a feed carried it whole. Not written into the
    /// brief: it is put away with the other saved stories instead.
    body: String,
}

impl Story {
    /// Where the story's pictures may come from.
    ///
    /// A feed's publisher often keeps them on an image host of its own, and
    /// the owner chose to follow it. A page a list points at is a stranger's,
    /// so it stays with its own site.
    fn picture_hosts(&self) -> PictureHosts {
        let listed = List::ALL.iter().any(|list| list.label() == self.from);
        if listed || self.from.is_empty() {
            PictureHosts::OwnSite
        } else {
            PictureHosts::Public
        }
    }
}

/// One thing a source offered for the brief.
#[derive(Clone, Debug)]
enum Offer {
    /// An item number on a list, whose story has still to be fetched.
    Item(u64, List),
    /// A story a feed gave along with its headline.
    Story(Box<Story>),
}

/// A feed being looked for at an address the owner typed.
struct Looking {
    task: TaskId,
    /// What was typed, which is how it is named on the panel.
    typed: String,
    /// The address being asked now.
    address: String,
    /// Where else to look, once the address turned out to be a page.
    places: Option<VecDeque<String>>,
}

/// What the application is waiting for, if anything.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fetching {
    Nothing,
    /// The next source: its list of ids, or its feed.
    Index(TaskId),
    /// One story. The position is where it goes in the brief, so replies that
    /// arrive out of order still land in the right place.
    Story(TaskId, usize),
    /// The page behind a story somebody is opening to read.
    Article(TaskId),
}

/// What the panel is showing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Brief,
    Sources,
    Adding,
    Reading,
}

struct Brief {
    stories: Vec<Story>,
    /// Which page of the source list is drawn.
    source_page: usize,
    /// Which page of the brief is drawn, for the larger text sizes where six
    /// headlines do not fit one panel.
    page: usize,
    /// The sources there are, and which are ticked.
    sources: Sources,
    /// Whether the choice was read back, rather than being the one a reader
    /// that has never chosen gets.
    chosen: bool,
    /// The choice as it stood when the list was opened, so that leaving it
    /// unchanged costs nothing.
    before: Option<Sources>,
    /// The address field, and the feed being looked for at what was typed.
    entry: TextEntry,
    looking: Option<Looking>,
    /// Why the last feed was not added.
    not_added: Option<String>,
    /// When the stories on the panel were fetched, as the device read the
    /// clock at the time. A brief with no time on it is a brief nobody can
    /// tell from this morning's.
    fetched: Option<String>,
    /// The same moment in seconds since 1970, which is what deciding whether
    /// the brief is stale needs. `None` for a brief written before it was
    /// recorded, which counts as stale.
    fetched_at: Option<u64>,
    /// Why the last refresh did not happen, if it did not. Kept apart from
    /// `note` so a failure survives until something replaces it.
    failure: Option<String>,
    view: View,
    /// The story being read, as a position in the brief.
    reading: Option<usize>,
    book: BookView,
    /// The stories behind the headlines, kept whole on the device.
    keeper: Keeper,
    /// Where each story was left, and the text size last chosen.
    progress: Progress,
    /// The sources this refresh draws on, and what each has offered so far.
    asked: Vec<Source>,
    offered: Vec<Vec<Offer>>,
    /// Sources that gave nothing, by name, and what the last of them said.
    missed: Vec<String>,
    missed_why: Option<String>,
    /// Ids still to be fetched, with where in the brief each one goes.
    queue: VecDeque<(usize, u64, List)>,
    /// The brief being assembled. Kept apart from `stories` so a failed refresh
    /// leaves the previous brief on the panel rather than half of a new one.
    building: Vec<Option<Story>>,
    fetching: Fetching,
    /// Set while the reader is not looking. Nothing is drawn then, because
    /// nothing drawn would be seen, and a repaint the reader cannot see is a
    /// refresh charged to the battery for nothing.
    background: bool,
    loaded: bool,
    note: Option<String>,
    /// The story tapped before the list of saved stories had been read. It
    /// is opened from the device once the list arrives, rather than fetched
    /// over a network the reader may not have.
    awaiting_index: Option<String>,
}

impl Default for Brief {
    fn default() -> Self {
        Self {
            stories: Vec::new(),
            page: 0,
            source_page: 0,
            sources: Sources::default(),
            chosen: false,
            before: None,
            entry: TextEntry::new().address(),
            looking: None,
            not_added: None,
            fetched: None,
            fetched_at: None,
            failure: None,
            view: View::default(),
            reading: None,
            book: BookView::new(),
            keeper: Keeper::default(),
            progress: Progress::default(),
            asked: Vec::new(),
            offered: Vec::new(),
            missed: Vec::new(),
            missed_why: None,
            queue: VecDeque::new(),
            building: Vec::new(),
            fetching: Fetching::Nothing,
            background: false,
            loaded: false,
            note: None,
            awaiting_index: None,
        }
    }
}

/// Encodes the brief for the store: one story a line, title and site tabbed.
///
/// A tab is used rather than a comma because a title can contain a comma and
/// cannot contain a tab; anything that arrives with one has it replaced when the
/// story is built, so this cannot be ambiguous.
///
/// The list in the first line is what earlier versions read there. One of
/// them opening this brief shows the nearest thing it has.
fn encode(list: List, fetched: Option<&str>, at: Option<u64>, stories: &[Story]) -> Vec<u8> {
    let mut out = format!(
        "brief-v2\t{}\t{}\t{}\n",
        list.saved(),
        fetched.unwrap_or(""),
        at.map(|at| at.to_string()).unwrap_or_default()
    );
    for story in stories {
        out.push_str(&story.title);
        out.push('\t');
        out.push_str(&story.site);
        out.push('\t');
        out.push_str(&story.url);
        out.push('\t');
        out.push_str(&story.text);
        // After those, so a version that reads four fields reads this too.
        out.push('\t');
        out.push_str(&story.id);
        out.push('\t');
        out.push_str(&story.from);
        out.push('\n');
    }
    out.into_bytes()
}

/// What was written down: the stories, where they came from and when.
#[derive(Debug, Default, Eq, PartialEq)]
struct Saved {
    list: List,
    fetched: Option<String>,
    fetched_at: Option<u64>,
    stories: Vec<Story>,
}

fn decode(bytes: &[u8]) -> Saved {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Saved::default();
    };
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Saved::default();
    };
    let mut saved = Saved::default();
    let rest: Box<dyn Iterator<Item = &str>> = match header.split('\t').collect::<Vec<_>>()[..] {
        ["brief-v2", source, fetched] => {
            saved.list = List::from_saved(source);
            saved.fetched = (!fetched.is_empty()).then(|| fetched.to_owned());
            Box::new(lines)
        }
        ["brief-v2", source, fetched, at] => {
            saved.list = List::from_saved(source);
            saved.fetched = (!fetched.is_empty()).then(|| fetched.to_owned());
            saved.fetched_at = at.parse().ok();
            Box::new(lines)
        }
        // The first version wrote titles and sites and nothing else. A brief
        // written by it still reads; it simply cannot say when it was fetched.
        _ => Box::new(std::iter::once(header).chain(lines)),
    };
    let list = saved.list.label();
    saved.stories = rest
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let title = fields.next()?;
            if title.is_empty() {
                return None;
            }
            Some(Story {
                title: title.to_owned(),
                site: fields.next().unwrap_or_default().to_owned(),
                url: over_tls(fields.next().unwrap_or_default()),
                text: fields.next().unwrap_or_default().to_owned(),
                id: fields
                    .next()
                    .filter(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
                    .unwrap_or_default()
                    .to_owned(),
                // Not written down before there was more than one source.
                from: fields.next().unwrap_or(list).to_owned(),
                body: String::new(),
            })
        })
        .take(STORIES)
        .collect();
    saved
}

/// The reader's clock, read once.
///
/// At the reader's own offset from UTC. This used to read the clock at UTC and
/// print "UTC" after it, which put a brief fetched over breakfast in New York
/// at "10:30 UTC" and one fetched in the evening in Sydney on yesterday's date.
fn now() -> Option<kobo_sdk::clock::Snapshot> {
    use kobo_sdk::clock::{Clock, SystemClock};
    SystemClock::reader().now().ok()
}

/// A moment as a line a reader can check against their own watch.
fn timestamp(at: kobo_sdk::clock::Snapshot) -> Option<String> {
    let (hour, minute) = at.hour_minute()?;
    Some(format!("{} {hour:02}:{minute:02}", at.date()?))
}

/// How long until the next morning wake, from `at`.
fn until_morning(at: kobo_sdk::clock::Snapshot) -> Duration {
    let local =
        (at.unix_millis / 1000).saturating_add_signed(i64::from(at.utc_offset_minutes) * 60);
    let into_day = local % 86_400;
    let target = WAKE_HOUR * 3600;
    let wait = if into_day < target {
        target - into_day
    } else {
        86_400 - into_day + target
    };
    Duration::from_secs(wait.max(60))
}

/// The host part of a URL, which is as much of a link as this panel can use.
///
/// Deliberately not the whole address: there is no browser to open it in, so
/// the only question a reader has is where the story is from.
fn site_of(url: &str) -> String {
    let host = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split('/')
        .next()
        .unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// A spoken moment set inside a sentence: "today, 07:31" rather than
/// "Today, 07:31". Dates such as "3 Nov" are left as they are.
fn mid_sentence(said: &str) -> String {
    for word in ["Today", "Yesterday"] {
        if let Some(rest) = said.strip_prefix(word) {
            return format!("{}{rest}", word.to_lowercase());
        }
    }
    said.to_owned()
}

/// Words a publisher chose, as a screen can draw them: a headline may hold an
/// emoji that no face here has, and it is kept as it came.
fn legible(text: &str) -> String {
    kobo_sdk::drawable(text).into_owned()
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

/// The address a story is fetched from: a plain `http` link asked for over
/// TLS instead.
///
/// The runtime refuses plain `http` outright, and plenty of stories are still
/// submitted with it. Left alone, such a story could never be kept or opened,
/// yet it sat in the brief looking like every other headline. A site that
/// serves no TLS at all still fails, and its headline says it is not saved.
fn over_tls(url: &str) -> String {
    match url.get(..7) {
        Some(scheme) if scheme.eq_ignore_ascii_case("http://") => {
            format!("https://{}", &url[7..])
        }
        _ => url.to_owned(),
    }
}

/// Whether the site refused a story for good, as opposed to a network that
/// may come back or a site that may answer later.
const fn refused_for_good(error: TaskError) -> bool {
    match error {
        TaskError::NotFound
        | TaskError::TooLarge
        | TaskError::Unauthorized
        | TaskError::Denied
        | TaskError::NoCredential => true,
        TaskError::Offline
        | TaskError::Unreachable
        | TaskError::TimedOut
        | TaskError::RateLimited(_) => false,
    }
}

/// The same question about a reason the keeper of stories gave, which comes
/// as the SDK's sentence for the error rather than the error itself.
fn refusal_for_good(advice: &str) -> bool {
    [
        TaskError::NotFound,
        TaskError::TooLarge,
        TaskError::Unauthorized,
        TaskError::Denied,
        TaskError::NoCredential,
    ]
    .into_iter()
    .any(|error| Failure::of(error).advice == advice)
}

/// Why a story did not open, as one sentence about the story.
///
/// The SDK's advice is written for any item in any list. Set after "This
/// story could not be opened." it read as two errors stacked, and told the
/// reader to refresh a list that was not the problem.
const fn could_not_open(error: TaskError) -> &'static str {
    match error {
        TaskError::Offline => {
            "This story was not saved before the reader went offline. It opens once the reader is on Wi-Fi."
        }
        TaskError::Unreachable | TaskError::TimedOut | TaskError::RateLimited(_) => {
            "The story's site did not answer. Try it again in a while."
        }
        TaskError::NotFound
        | TaskError::TooLarge
        | TaskError::Unauthorized
        | TaskError::Denied
        | TaskError::NoCredential => {
            "The story's site would not give it to this reader, so it has been taken off the brief."
        }
    }
}

impl Brief {
    fn show(&self, context: &mut Context) {
        if self.background {
            return;
        }
        let drawn = self.screen(context);
        context.set_screen(drawn);
    }

    /// Everything above the stories, which is what the list is measured under.
    fn brief_prefix(&self, context: &Context) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("brief")
            .top_bar("Daily brief")
            .top_bar_action("sources", "Sources");
        if self.refresh_in_bar() {
            screen = screen.top_bar_glyph(REFRESH, "Refresh", Glyph::Refresh);
        }
        let mut screen = screen.secondary(self.as_of());
        if !self.stories.is_empty() {
            screen = screen.secondary(self.offline_line());
        }
        if let Some(failure) = &self.failure {
            screen = screen.banner(kobo_sdk::BannerLevel::Attention, failure.clone());
        }
        if let Some(note) = &self.note {
            screen = screen.text(note.clone());
        }
        // A refresh over a saved brief reports its progress above the list,
        // where the pages are measured under it. Set after the last story it
        // was never measured, and on a full page it pushed the panel past
        // its foot.
        if !self.stories.is_empty() && self.fetching != Fetching::Nothing {
            screen = screen.activity(self.collecting(), Some(self.collected_percent()));
        }
        // No count of stories or sites and no heading over the list. The line
        // above already names the list and the numbers down the side count the
        // stories; a band of facts and a heading saying the same again cost a
        // whole headline on every page.
        let _ = context;
        screen
    }

    /// Whether Refresh is the mark in the top bar rather than the button at
    /// the foot. Over a list of stories it is something done once a day at
    /// most, and a full-width button under every page cost a headline. With
    /// nothing listed, or after a failure, it is the one thing to do, so it
    /// keeps the button.
    fn refresh_in_bar(&self) -> bool {
        !self.stories.is_empty() && self.failure.is_none() && self.fetching == Fetching::Nothing
    }

    /// Whether Refresh or Try again is the button pinned to the foot. While
    /// a refresh runs there is neither, so the list may use that room.
    fn refresh_at_foot(&self) -> bool {
        self.fetching == Fetching::Nothing && !self.refresh_in_bar()
    }

    /// How far the refresh has got, counted in stories.
    fn collecting(&self) -> String {
        let (done, total) = self.collected();
        format!("Collecting stories, {done} of {total}")
    }

    fn collected(&self) -> (u64, u64) {
        let done =
            u64::try_from(self.building.iter().filter(|slot| slot.is_some()).count()).unwrap_or(0);
        // A count, not a byte count: `transfer` captions itself in bytes
        // and would print "3 B of 6 B" for three stories out of six.
        (done, self.building.len().max(1) as u64)
    }

    fn collected_percent(&self) -> u8 {
        let (done, total) = self.collected();
        u8::try_from(done.saturating_mul(100) / total).unwrap_or(100)
    }

    /// How the brief's stories divide into pages.
    ///
    /// Six headlines are one panel at the sizes most readers use and two at
    /// the largest, which is their choice of type rather than this becoming a
    /// feed: every story stays reachable either way.
    fn pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let rows: Vec<(String, String)> = self
            .stories
            .iter()
            .map(|story| (legible(&story.title), self.row_detail(story)))
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, site)| (title.as_str(), site.as_str()))
            .collect();
        let highest = u16::try_from(self.stories.len()).unwrap_or(u16::MAX);
        let pages = context.paginate_ranked_rows_under(
            &borrowed,
            self.refresh_at_foot(),
            highest,
            kobo_sdk::Position::AtTheFoot,
            &self.brief_prefix(context).build(),
        );
        if pages.is_empty() {
            vec![Vec::new()]
        } else {
            pages
        }
    }

    fn screen(&self, context: &Context) -> Screen {
        if self.view == View::Reading {
            let title = self
                .reading
                .and_then(|index| self.stories.get(index))
                .map_or_else(String::new, |story| legible(&story.title));
            return self.book.screen(&title).unwrap_or_else(|| {
                ScreenBuilder::new("brief-reading")
                    .top_bar(title)
                    .empty_state("This story arrived empty.")
                    .bottom_action("close-story", "Brief")
                    .build()
            });
        }
        if self.reading.is_some()
            && (self.keeper.is_opening()
                || self.awaiting_index.is_some()
                || matches!(self.fetching, Fetching::Article(_)))
        {
            let title = self
                .reading
                .and_then(|index| self.stories.get(index))
                .map_or_else(String::new, |story| legible(&story.title));
            return ScreenBuilder::new("brief-opening")
                .top_bar(title)
                .owns_back(true)
                .activity(
                    if self.keeper.is_opening() || self.awaiting_index.is_some() {
                        "Opening the saved story"
                    } else {
                        "Fetching the story"
                    },
                    None,
                )
                .build();
        }
        if self.view == View::Sources {
            return self.sources_screen(context);
        }
        if self.view == View::Adding {
            return self.adding_screen();
        }
        if !self.loaded {
            return ScreenBuilder::new("brief")
                .top_bar("Daily brief")
                .skeleton(5)
                .build();
        }
        let mut screen = self.brief_prefix(context);
        if self.stories.is_empty() && self.fetching == Fetching::Nothing {
            // Centred in what is left rather than stacked at the top, so a
            // brief that has not been fetched yet reads as a page waiting for
            // a tap instead of a page that failed to load.
            // Says what opening does rather than what the morning wake would
            // do: readers refuse the wake, so a promise of a brief waiting
            // each morning was one the reader never kept.
            screen = screen.splash(
                Some(Glyph::News),
                "Nothing yet",
                "Tap Refresh once the reader is on Wi-Fi. After that the brief \
                 refreshes when you open it, at most every six hours.",
            );
        } else if !self.stories.is_empty() {
            // Numbered rather than illustrated: the same note icon beside
            // every headline is decoration, and a briefing is ordered, so the
            // position is the one thing the well can usefully say.
            let pages = self.pages(context);
            let page = self.page.min(pages.len().saturating_sub(1));
            let shown = pages.get(page).cloned().unwrap_or_default();
            screen = screen.rows(shown.iter().map(|&index| {
                (
                    format!("story-{index}"),
                    legible(&self.stories[index].title),
                    self.row_detail(&self.stories[index]),
                    u16::try_from(index + 1).unwrap_or(u16::MAX),
                )
            }));
            if pages.len() > 1 {
                screen = screen.page_turns("previous", "next").page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
            }
        }

        if self.fetching == Fetching::Nothing {
            // Pinned to the foot of the panel rather than set after the last
            // story. Placed inline it was drawn wherever the list happened to
            // end, and with a full brief that was past the bottom edge: the
            // one control on the screen, off the screen. Over a list of
            // stories Refresh is in the top bar instead, and the foot is left
            // to the headlines.
            if self.refresh_at_foot() {
                screen = screen.bottom_action_marked(
                    REFRESH,
                    if self.failure.is_some() {
                        "Try again"
                    } else {
                        "Refresh"
                    },
                    Glyph::Refresh,
                );
            }
        } else if self.stories.is_empty() {
            // A bar against a known total, not a spinner: the count of stories
            // is fixed, so an indeterminate animation would be claiming the end
            // is unknowable when it is six. Every frame of movement is a panel
            // refresh besides, so the bar is redrawn only as each story lands.
            // Over a saved brief the same bar sits above the list instead.
            screen = screen
                .spacer(Space::Medium)
                .activity(self.collecting(), Some(self.collected_percent()))
                .text("You can leave this open. It keeps going.");
        }
        screen.build()
    }

    /// When this brief was fetched and where from, in one line.
    fn as_of(&self) -> String {
        self.as_of_at(now())
    }

    /// The same line, said against the clock at `at`: "as of today, 07:31",
    /// "as of yesterday", "as of 3 Nov". A brief saved before the moment was
    /// kept in seconds falls back to the time it wrote down.
    fn as_of_at(&self, at: Option<kobo_sdk::clock::Snapshot>) -> String {
        let said = self
            .fetched_at
            .zip(at)
            .and_then(|(seconds, at)| kobo_sdk::when::spoken(seconds.saturating_mul(1000), at))
            .map(|said| mid_sentence(&said))
            .or_else(|| self.fetched.clone());
        let from = self.came_from();
        match (said, self.failure.is_some()) {
            (Some(said), true) => format!("{from} · fetched {said}"),
            (Some(said), false) => format!("{from} · as of {said}"),
            (None, _) => format!("{from} · not fetched yet"),
        }
    }

    /// Where the stories on the panel came from, or will once there are any:
    /// the source by name when there is one, and how many when there are more.
    fn came_from(&self) -> String {
        let mut names: Vec<String> = Vec::new();
        let ticked;
        let all: &mut dyn Iterator<Item = &str> = if self.stories.is_empty() {
            ticked = self.sources.ticked();
            &mut ticked.iter().map(Source::label)
        } else {
            &mut self.stories.iter().map(|story| story.from.as_str())
        };
        for name in all {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        match &names[..] {
            [] => "No sources chosen".to_owned(),
            [one] => one.clone(),
            more => format!("{} sources", more.len()),
        }
    }

    /// Everything above the list of sources, which is what its pages are
    /// measured under.
    fn sources_prefix(&self) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new("brief-sources")
            .top_bar("Sources")
            .owns_back(true);
        if self.looking.is_none() && !self.sources.is_full() {
            screen = screen.top_bar_action(ADD_FEED, "Add feed");
        }
        if let Some(problem) = &self.not_added {
            screen = screen.banner(BannerLevel::Attention, problem.clone());
        }
        if let Some(looking) = &self.looking {
            screen = screen.activity(format!("Looking for a feed at {}", looking.typed), None);
        }
        screen.secondary(format!(
            "The brief takes {STORIES} stories, shared between the sources ticked."
        ))
    }

    /// How the sources divide into pages under that.
    fn source_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let rows: Vec<(String, String, bool)> = self
            .sources
            .iter()
            .map(|(source, _)| (legible(source.label()), source.detail(), source.is_own()))
            .collect();
        let edged: Vec<(&str, &str, RowEdge<'_>)> = rows
            .iter()
            .map(|(name, detail, own)| {
                let edge = if *own {
                    RowEdge::new().with_button("Remove")
                } else {
                    RowEdge::new()
                };
                (name.as_str(), detail.as_str(), edge)
            })
            .collect();
        context.paginate_rows_with_edges_under(
            &edged,
            true,
            Position::AtTheFoot,
            &self.sources_prefix().build(),
        )
    }

    /// Every source with a box to tick, so a brief can be any mix of them.
    fn sources_screen(&self, context: &Context) -> Screen {
        let pages = self.source_pages(context);
        let page = self.source_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(page).cloned().unwrap_or_default();
        let all: Vec<(&Source, bool)> = self.sources.iter().collect();
        let mut screen = self.sources_prefix().checked_rows(shown.iter().map(|&at| {
            let (source, on) = all[at];
            (
                format!("source-{at}"),
                legible(source.label()),
                source.detail(),
                Glyph::News,
                Sources::state(on),
            )
        }));
        for &at in shown.iter().filter(|&&at| all[at].0.is_own()) {
            screen = screen.row_button(
                format!("source-{at}"),
                format!("remove-source-{at}"),
                "Remove",
            );
        }
        if pages.len() > 1 {
            screen = screen.page_turns(SOURCES_BACK, SOURCES_NEXT).page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        // While a feed is being looked for, the button at the foot stops that
        // and nothing else. As Done it left the page and dropped the feed the
        // owner had just typed without a word.
        screen
            .bottom_action(
                DONE,
                if self.looking.is_some() {
                    "Cancel"
                } else {
                    "Done"
                },
            )
            .build()
    }

    /// Where an address is typed.
    fn adding_screen(&self) -> Screen {
        ScreenBuilder::new("brief-add-feed")
            .top_bar("Add a feed")
            .owns_back(true)
            .text_entry_with_hint(
                &self.entry,
                "Website or HTTPS feed address",
                "For example, globalvoices.org",
                "Add",
            )
            .build()
    }

    /// Leaves the list of sources. A choice that changed is what the brief
    /// should be made of, so it is fetched without a second tap.
    fn close_sources(&mut self, context: &mut Context) {
        self.view = View::Brief;
        self.not_added = None;
        if let Some(looking) = self.looking.take() {
            context.cancel(looking.task);
        }
        let changed = self
            .before
            .take()
            .is_some_and(|before| before.ticked() != self.sources.ticked());
        if !changed {
            return;
        }
        // A refresh already on its way is for the old choice, and left to
        // finish it would put those stories under the new one.
        if let Fetching::Index(task) | Fetching::Story(task, _) = self.fetching {
            context.cancel(task);
            self.stop_building();
        }
        self.page = 0;
        self.start_refresh(context);
    }

    fn stop_building(&mut self) {
        self.fetching = Fetching::Nothing;
        self.building.clear();
        self.queue.clear();
        self.asked.clear();
        self.offered.clear();
    }

    /// Writes the choice down the moment it changes.
    fn keep_choice(&mut self, context: &mut Context) {
        self.chosen = true;
        context.store().save(CHOICE, self.sources.encode());
    }

    /// Looks for a feed at what the owner typed: a site, a page of one, or
    /// the feed itself.
    fn look_for(&mut self, context: &mut Context, typed: &str) {
        let typed = typed.trim();
        if typed.is_empty() {
            return;
        }
        let address = if typed.starts_with("https://") {
            Some(typed.to_owned())
        } else {
            discover::site_address(typed)
        };
        self.not_added = None;
        match address {
            Some(address) => self.ask_for_feed(context, typed.to_owned(), address, None),
            None => {
                self.not_added = Some(
                    "That is not an address this can open. Enter a website, or a feed address that starts with https."
                        .to_owned(),
                );
            }
        }
    }

    fn ask_for_feed(
        &mut self,
        context: &mut Context,
        typed: String,
        address: String,
        places: Option<VecDeque<String>>,
    ) {
        self.looking = context
            .spawn(Task::Fetch {
                url: address.clone(),
                offset: 0,
                max_bytes: feeds::FETCH_BYTES,
                credential: None,
                headers: Vec::new(),
            })
            .map(|task| Looking {
                task,
                typed,
                address,
                places,
            });
        if self.looking.is_none() {
            self.not_added = Some("Too much already in flight. Try again in a moment.".to_owned());
        }
    }

    /// An address answered, or did not. Adds the feed if that is what came,
    /// and otherwise looks in the next place the site might keep one.
    fn looked(&mut self, context: &mut Context, looking: Looking, outcome: TaskOutcome) {
        let Looking {
            typed,
            address,
            mut places,
            ..
        } = looking;
        match outcome {
            TaskOutcome::Cancelled => return,
            TaskOutcome::Failed(TaskError::Offline) => {
                self.not_added = Some(Failure::of(TaskError::Offline).advice.to_owned());
                return;
            }
            TaskOutcome::Failed(error) => {
                // The address typed did not answer at all, which is not the
                // same as a place the feed turned out not to be.
                if places.is_none() {
                    self.not_added = Some(format!("{typed}: {}", Failure::of(error).advice));
                    return;
                }
            }
            TaskOutcome::Completed(body) => {
                if places.is_none() {
                    places = Some(discover::candidates(&body, &address).into());
                }
                if let Some(parsed) = feeds::read(body) {
                    let at = self.sources.add(&parsed.title, &address);
                    self.keep_choice(context);
                    self.source_page = self
                        .source_pages(context)
                        .iter()
                        .position(|page| page.contains(&at))
                        .unwrap_or(0);
                    return;
                }
            }
        }
        let next = places.as_mut().and_then(VecDeque::pop_front);
        if let Some(next) = next {
            self.ask_for_feed(context, typed, next, places);
        } else {
            self.not_added = Some(format!(
                "No feed was found at {typed}. Try the address of the feed itself."
            ));
        }
    }

    /// What is on the device, in the words every application uses for it.
    fn offline_line(&self) -> String {
        let line = self.keeper.summary("story", "stories");
        if self.keeper.is_busy() {
            format!(
                "{}. Saving stories for offline reading.",
                line.trim_end_matches('.')
            )
        } else {
            line
        }
    }

    /// The line under a headline: where the story is from, and whether it
    /// will open without the network.
    ///
    /// Said only once the keeper has finished, and only for a linked story
    /// it could not keep. "Ready offline: 10 stories" over twelve headlines
    /// otherwise left the reader to find the two that would not open on the
    /// train by tapping them.
    fn row_detail(&self, story: &Story) -> String {
        let unsaved = self.keeper.is_loaded()
            && !self.keeper.is_busy()
            && !story.url.is_empty()
            && !story.id.is_empty()
            && !self.keeper.is_kept(&story.id);
        // A list points at other people's sites, so the site does not say
        // which list a story is from. Worth saying only where it could be
        // from another.
        let mixed = self.stories.iter().any(|other| other.from != story.from);
        let place = if mixed && !story.from.is_empty() && story.from != story.site {
            format!("{} · {}", story.from, story.site)
        } else {
            story.site.clone()
        };
        let place = legible(&place);
        if unsaved {
            format!("Not saved offline · {place}")
        } else {
            place
        }
    }

    /// Takes a story off the brief because its site refused it for good.
    ///
    /// A brief that is ready offline offers only what will open. A story
    /// whose page answers "not found" or "too large" to the keeper answers
    /// the same to a tap, so leaving its headline up promised a story the
    /// reader could never have.
    fn drop_story(&mut self, context: &mut Context, id: &str) {
        if id.is_empty() {
            return;
        }
        let Some(at) = self.stories.iter().position(|story| story.id == id) else {
            return;
        };
        if self.view == View::Reading && self.reading == Some(at) {
            // Open on the panel, so it plainly did arrive. Left alone.
            return;
        }
        self.stories.remove(at);
        self.reading = match self.reading {
            Some(reading) if reading == at => None,
            Some(reading) if reading > at => Some(reading - 1),
            other => other,
        };
        self.keep(context);
    }

    /// Whether the brief on hand is old enough that opening the application
    /// should fetch another.
    ///
    /// Only once there is a brief at all. The first fetch is the owner's to
    /// ask for, because until then nothing says which list they want or that
    /// this reader has Wi-Fi to spend on it.
    fn is_stale(&self, now: Option<u64>) -> bool {
        if self.stories.is_empty() && self.fetched.is_none() {
            return false;
        }
        match (self.fetched_at, now) {
            (Some(at), Some(now)) => now.saturating_sub(at) >= STALE_SECONDS || at > now,
            _ => true,
        }
    }

    /// Fetches a new brief if this one has gone stale.
    fn refresh_if_stale(&mut self, context: &mut Context) {
        let seconds = now().map(|at| at.unix_millis / 1000);
        if self.loaded && self.fetching == Fetching::Nothing && self.is_stale(seconds) {
            self.start_refresh(context);
        }
    }

    /// Asks the runtime to wake this application tomorrow morning.
    ///
    /// Asked again after every refresh rather than once, because a wake is
    /// one occurrence and the runtime may move it to fit others.
    fn schedule_morning(context: &mut Context) {
        if let Some(at) = now() {
            context.device().schedule_wake(until_morning(at));
        }
    }

    fn start_refresh(&mut self, context: &mut Context) {
        if self.fetching != Fetching::Nothing {
            return;
        }
        self.note = None;
        let asked = self.sources.ticked();
        if asked.is_empty() {
            self.note = Some("Tick at least one source first.".to_owned());
            return;
        }
        // A brief with no choice beside it reads as one from an earlier
        // version, so the mix a new reader starts with is written down the
        // first time it is used and not only once somebody changes it.
        if !self.chosen {
            self.keep_choice(context);
        }
        self.stop_building();
        self.missed.clear();
        self.missed_why = None;
        self.asked = asked;
        self.building = vec![None; STORIES];
        self.ask_next(context);
    }

    /// Asks the next source what it has, or makes the brief out of what they
    /// all offered.
    fn ask_next(&mut self, context: &mut Context) {
        let Some(source) = self.asked.get(self.offered.len()) else {
            self.mix(context);
            return;
        };
        let max_bytes = match source {
            Source::List(_) => CEILING,
            Source::Starter(_) | Source::Own { .. } => feeds::FETCH_BYTES,
        };
        if let Some(task) = context.spawn(Task::Fetch {
            url: source.url(),
            offset: 0,
            max_bytes,
            credential: None,
            headers: Vec::new(),
        }) {
            // The last failure is about the last attempt. Left up, it
            // says the reader is offline while this one is under way.
            self.failure = None;
            self.fetching = Fetching::Index(task);
        } else {
            self.stop_building();
            self.note = Some("Too much already in flight.".to_owned());
        }
    }

    /// Shares the brief between the sources: the first of each, then the
    /// second of each, until it is full.
    ///
    /// A source with little to say gives up its places to the others, so a
    /// feed that has gone quiet makes the brief no shorter. Two lists often
    /// carry the same story, and it is taken once.
    fn mix(&mut self, context: &mut Context) {
        let offered = std::mem::take(&mut self.offered);
        let longest = offered.iter().map(Vec::len).max().unwrap_or(0);
        let mut seen = HashSet::new();
        self.building.clear();
        self.queue.clear();
        for rank in 0..longest {
            for offer in offered.iter().filter_map(|source| source.get(rank)) {
                if self.building.len() == STORIES {
                    break;
                }
                match offer {
                    Offer::Item(id, list) => {
                        if seen.insert(id.to_string()) {
                            self.queue.push_back((self.building.len(), *id, *list));
                            self.building.push(None);
                        }
                    }
                    Offer::Story(story) => {
                        if seen.insert(story.id.clone()) {
                            self.building.push(Some((**story).clone()));
                        }
                    }
                }
            }
        }
        if self.building.is_empty() {
            let why = self
                .missed_why
                .take()
                .unwrap_or_else(|| "None of the sources had a story.".to_owned());
            self.fail(context, &why);
            return;
        }
        self.advance(context);
    }

    /// Starts the next story, or finishes the brief when there are none left.
    fn advance(&mut self, context: &mut Context) {
        let Some((position, id, _)) = self.queue.front().copied() else {
            self.complete(context);
            return;
        };
        let url = format!("{}/v0/item/{id}.json", origin());
        if let Some(task) = context.spawn(Task::Fetch {
            url,
            offset: 0,
            max_bytes: CEILING,
            credential: None,
            headers: Vec::new(),
        }) {
            self.fetching = Fetching::Story(task, position);
        } else {
            self.note = Some("Too much already in flight.".to_owned());
            self.complete(context);
        }
    }

    /// Publishes whatever was collected and writes it down.
    fn complete(&mut self, context: &mut Context) {
        self.fetching = Fetching::Nothing;
        let collected: Vec<Story> = self.building.iter().flatten().cloned().collect();
        if collected.is_empty() {
            // Not said under a failure that already says why, which put two
            // sentences about the same nothing one above the other.
            if self.note.is_none() && self.failure.is_none() {
                self.note = Some("The refresh brought back nothing.".to_owned());
            }
        } else {
            self.stories = collected;
            if self.note.is_none() {
                self.note = self.missing();
            }
            let at = now();
            self.fetched = at.and_then(timestamp);
            self.fetched_at = at.map(|at| at.unix_millis / 1000);
            self.failure = None;
            self.page = 0;
            self.keep(context);
            self.keep_stories(context);
            Self::schedule_morning(context);
        }
        self.stop_building();
    }

    /// Which sources the brief had to do without, in one sentence.
    fn missing(&self) -> Option<String> {
        match &self.missed[..] {
            [] => None,
            [one] => Some(format!("{one} did not answer, so it is not in this brief.")),
            [names @ .., last] => Some(format!(
                "{} and {last} did not answer, so they are not in this brief.",
                names.join(", ")
            )),
        }
    }

    /// Keeps every linked story of this brief on the device, and lets go of
    /// the ones from briefs before it.
    fn keep_stories(&mut self, context: &mut Context) {
        let current: Vec<String> = self.stories.iter().map(|story| story.id.clone()).collect();
        self.keeper
            .retain(context, |id| current.iter().any(|kept| kept == id));
        for story in &self.stories {
            if story.url.is_empty() || story.id.is_empty() {
                continue;
            }
            self.keeper.set_picture_hosts(story.picture_hosts());
            if story.body.is_empty() {
                self.keeper.keep_page(context, &story.id, &story.url);
            } else {
                self.keeper
                    .keep_markup(context, &story.id, &story.url, &story.body);
            }
        }
    }

    /// Writes the brief down, with where it came from and when.
    fn keep(&self, context: &mut Context) {
        context.store().save(
            STORED,
            encode(
                self.sources
                    .ticked()
                    .into_iter()
                    .find_map(|source| match source {
                        Source::List(list) => Some(list),
                        _ => None,
                    })
                    .unwrap_or_default(),
                self.fetched.as_deref(),
                self.fetched_at,
                &self.stories,
            ),
        );
    }

    /// Takes whatever the store had: the brief, or the one the previous
    /// version wrote.
    fn opened(&mut self, context: &mut Context, key: &str, value: Option<Vec<u8>>) {
        if key == STORED {
            if let Some(saved) = value.map(|bytes| decode(&bytes)) {
                if !saved.stories.is_empty() {
                    self.stories = saved.stories;
                    self.came_before_choice(saved.list);
                    self.fetched = saved.fetched;
                    self.fetched_at = saved.fetched_at;
                    self.loaded = true;
                    self.arrived(context);
                    return;
                }
            }
            // Nothing under the new name: the previous version may have left
            // a brief under the old one.
            context.store().load(OLD_STORED);
            return;
        }
        if key == OLD_STORED {
            if let Some(saved) = value.map(|bytes| decode(&bytes)) {
                self.stories = saved.stories;
                if !self.stories.is_empty() {
                    self.came_before_choice(saved.list);
                }
            }
        }
        self.loaded = true;
        self.arrived(context);
    }

    /// A brief is on hand and no choice of sources is: it was made by a
    /// version with one list at a time. That list is what its owner chose,
    /// so it stays the only one ticked until they say otherwise.
    fn came_before_choice(&mut self, list: List) {
        if !self.chosen {
            self.sources = Sources::only(list);
        }
    }

    /// The saved brief is on hand. A stale one is refreshed straight away and
    /// the morning wake is asked for again, since a wake the runtime dropped
    /// while the application was closed is otherwise never asked for.
    fn arrived(&mut self, context: &mut Context) {
        if !self.stories.is_empty() {
            Self::schedule_morning(context);
            // The list of saved stories may have been read first. Either
            // order puts away whatever this brief still lacks.
            if self.keeper.is_loaded() && self.fetching == Fetching::Nothing {
                self.keep_stories(context);
            }
        }
        self.refresh_if_stale(context);
        self.show(context);
    }

    /// What the keeper of stories said, acted on.
    fn heard(&mut self, context: &mut Context, heard: Heard) {
        match heard {
            Heard::Elsewhere | Heard::Quiet => return,
            Heard::Changed | Heard::Failed(..) => {
                if let Heard::Failed(id, advice) = &heard {
                    if refusal_for_good(advice) {
                        self.drop_story(context, id);
                    }
                }
                // One repaint when the last story is put away, not one per
                // story: twelve full refreshes of a panel somebody is reading
                // a headline on is twelve flashes for one changed line.
                if self.keeper.is_busy() && self.view == View::Brief {
                    return;
                }
            }
            Heard::Opened(id, kept) => {
                if self.reading_id() == Some(id.as_str()) && self.view != View::Reading {
                    let memory = self.memory();
                    self.book.set_picture_hosts(self.reading_hosts());
                    if self.book.open_kept(context, kept, memory) {
                        self.view = View::Reading;
                    } else {
                        self.fetch_article(context);
                    }
                }
            }
            Heard::Unreadable(id) => {
                // The copy on the device would not read. The keeper has
                // already stopped claiming it is there.
                if self.reading_id() == Some(id.as_str()) && self.view != View::Reading {
                    self.fetch_article(context);
                }
            }
        }
        self.show(context);
    }

    /// The item number of the story being opened or read.
    fn reading_id(&self) -> Option<&str> {
        self.reading
            .and_then(|index| self.stories.get(index))
            .map(|story| story.id.as_str())
            .filter(|id| !id.is_empty())
    }

    /// The identity the open story's place is kept under.
    fn place(&self) -> Option<String> {
        let story = self.reading.and_then(|index| self.stories.get(index))?;
        Some(if story.url.is_empty() {
            positions::identity(&format!("brief-story:{}:{}", story.id, story.title))
        } else {
            positions::identity(&format!("brief-article:{}", story.url))
        })
    }

    /// Where the open story was left, or its start at the size last chosen.
    fn memory(&self) -> kobo_read::Memory {
        self.place()
            .map(|id| self.kept_place(&id))
            .unwrap_or_default()
    }

    /// Reads a kept place back without the light level kept beside it.
    ///
    /// Until this app could change the front light, its light button moved a
    /// number and nothing else, and that number was saved. Obeying it now would
    /// dim the lamp, or put it out, on opening an article. The page takes the
    /// level the lamp is already at instead.
    fn kept_place(&self, id: &str) -> kobo_read::Memory {
        kobo_read::Memory {
            light: None,
            ..self.progress.memory(id)
        }
    }

    /// Writes down where the open story has got to.
    fn keep_position(&mut self, context: &mut Context) {
        if let (Some(id), Some(memory)) = (self.place(), self.book.memory()) {
            self.progress.keep(context, id, memory.clone());
        }
    }

    fn fetch_article(&mut self, context: &mut Context) {
        self.keeper.stop_opening();
        let Some(story) = self.reading.and_then(|index| self.stories.get(index)) else {
            return;
        };
        if story.url.is_empty() {
            return;
        }
        if let Some(task) = context.spawn(Task::Fetch {
            url: story.url.clone(),
            offset: 0,
            max_bytes: ARTICLE_CEILING,
            credential: None,
            headers: Vec::new(),
        }) {
            self.fetching = Fetching::Article(task);
        } else {
            self.note = Some("Too much already in flight.".to_owned());
            self.reading = None;
        }
    }

    /// A fetched story, cut to the article and put in front of the reader.
    ///
    /// Kept as it is opened when the keeper has not got to it yet, so the
    /// second opening needs no radio.
    fn read_article(&mut self, context: &mut Context, body: &[u8]) {
        let Some(story) = self
            .reading
            .and_then(|index| self.stories.get(index))
            .cloned()
        else {
            return;
        };
        let source = String::from_utf8_lossy(body).into_owned();
        self.keeper.set_picture_hosts(story.picture_hosts());
        self.book.set_picture_hosts(story.picture_hosts());
        if !story.id.is_empty()
            && !self.keeper.is_kept(&story.id)
            && !self.keeper.is_keeping(&story.id)
        {
            self.keeper.keep_markup(
                context,
                &story.id,
                &story.url,
                &kobo_doc::web::main_content(&source),
            );
        }
        let memory = self.memory();
        if self.book.open_article(context, &source, &story.url, memory) {
            self.view = View::Reading;
        } else {
            self.note = Some("This story arrived empty.".to_owned());
            self.reading = None;
        }
    }

    /// Opens one story: the copy on the device first, the site only if there
    /// is none.
    fn open_story(&mut self, context: &mut Context, index: usize) {
        let Some(story) = self.stories.get(index).cloned() else {
            return;
        };
        self.reading = Some(index);
        self.note = None;
        if story.url.is_empty() {
            // A question or a show-and-tell is its own text, and there is
            // nothing to fetch or to keep.
            let body = format!("<h2>{}</h2>{}", story.title, story.text);
            let memory = self.memory();
            if self
                .book
                .open_bytes(context, "story.html", body.as_bytes(), memory)
                .is_ok()
            {
                self.view = View::Reading;
            }
        } else if !story.id.is_empty() && !self.keeper.is_loaded() && !self.keeper.failed {
            self.awaiting_index = Some(story.id.clone());
        } else if !self.keeper.open(context, &story.id) {
            self.open_carried(context);
        }
        self.show(context);
    }

    /// [`Story::picture_hosts`] of the story being opened.
    fn reading_hosts(&self) -> PictureHosts {
        self.reading
            .and_then(|index| self.stories.get(index))
            .map_or_else(PictureHosts::default, Story::picture_hosts)
    }

    /// A story that is not on the device yet: read from what its feed
    /// carried, or fetched from its site.
    fn open_carried(&mut self, context: &mut Context) {
        let story = self
            .reading
            .and_then(|index| self.stories.get(index))
            .cloned()
            .unwrap_or_default();
        let memory = self.memory();
        self.book.set_picture_hosts(story.picture_hosts());
        if !story.body.is_empty()
            && self
                .book
                .open_html(context, &story.body, &story.url, memory)
        {
            self.book.set_web_source(&story.url);
            self.view = View::Reading;
        } else {
            self.fetch_article(context);
        }
    }

    /// The list of saved stories has been read. A story tapped while it was
    /// on its way opens now, from the device if it is there.
    fn index_arrived(&mut self, context: &mut Context) {
        let Some(id) = self.awaiting_index.take() else {
            return;
        };
        if self.view == View::Reading || self.reading_id() != Some(id.as_str()) {
            return;
        }
        if !self.keeper.open(context, &id) {
            self.open_carried(context);
        }
    }

    fn close_story(&mut self, context: &mut Context) {
        // The place goes down before the document it points into goes away.
        self.keep_position(context);
        self.book.close(context);
        self.keeper.stop_opening();
        self.awaiting_index = None;
        if let Fetching::Article(task) = self.fetching {
            context.cancel(task);
            self.fetching = Fetching::Nothing;
        }
        self.reading = None;
        self.view = View::Brief;
    }

    /// A source answered. What it offered is set down and the next is asked.
    fn on_index(&mut self, context: &mut Context, body: Vec<u8>) {
        let Some(source) = self.asked.get(self.offered.len()).cloned() else {
            return;
        };
        let found: Vec<Offer> = match &source {
            Source::List(list) => std::str::from_utf8(&body)
                .ok()
                .and_then(|text| kobo_json::parse(text).ok())
                .and_then(|value| {
                    Some(
                        value
                            .as_array()?
                            .iter()
                            .filter_map(Value::as_i64)
                            .filter_map(|id| u64::try_from(id).ok())
                            .take(STORIES)
                            .map(|id| Offer::Item(id, *list))
                            .collect(),
                    )
                })
                .unwrap_or_default(),
            Source::Starter(_) | Source::Own { .. } => feeds::read(body)
                .map(|parsed| {
                    feeds::stories(&parsed, &source.url(), source.label(), now())
                        .into_iter()
                        .map(|story| Offer::Story(Box::new(story)))
                        .collect()
                })
                .unwrap_or_default(),
        };
        if found.is_empty() {
            self.missed_why = Some(format!("{} sent nothing to read.", legible(source.label())));
            self.missed.push(legible(source.label()));
        }
        self.offered.push(found);
        self.ask_next(context);
    }

    /// A source did not answer. The others still can, so the brief is made
    /// without it, unless it is the reader that has no network.
    fn index_failed(&mut self, context: &mut Context, error: TaskError) {
        let why = Failure::of(error).advice;
        if error == TaskError::Offline {
            self.fail(context, why);
            return;
        }
        if let Some(source) = self.asked.get(self.offered.len()) {
            self.missed.push(legible(source.label()));
            self.missed_why = Some(why.to_owned());
        }
        self.offered.push(Vec::new());
        self.ask_next(context);
    }

    fn on_story(&mut self, context: &mut Context, position: usize, body: &[u8]) {
        let list = self.queue.pop_front().map(|(_, _, list)| list);
        if let Some(mut story) = parse_story(body) {
            list.unwrap_or_default().label().clone_into(&mut story.from);
            if let Some(slot) = self.building.get_mut(position) {
                *slot = Some(story);
            }
        }
        self.advance(context);
    }

    fn fail(&mut self, context: &mut Context, why: &str) {
        // The brief on the panel stays exactly as it was. What changes is that
        // the screen now says the refresh did not happen and offers another.
        self.failure = Some(if self.stories.is_empty() {
            format!("{why} There is nothing saved to fall back on.")
        } else {
            format!("{why} The brief below is the one already saved.")
        });
        self.complete(context);
    }
}

fn parse_story(body: &[u8]) -> Option<Story> {
    let text = std::str::from_utf8(body).ok()?;
    let value = kobo_json::parse(text).ok()?;
    let title = value.get("title")?.as_str()?;
    if title.is_empty() {
        return None;
    }
    let url = value.get("url").and_then(Value::as_str).unwrap_or_default();
    let site = if url.is_empty() {
        "news.ycombinator.com".to_owned()
    } else {
        site_of(url)
    };
    Some(Story {
        id: value
            .get("id")
            .and_then(Value::as_i64)
            .filter(|id| *id > 0)
            .map(|id| id.to_string())
            .unwrap_or_default(),
        title: clean(title),
        site: clean(&site),
        url: over_tls(&clean(url)),
        // A question or a show-and-tell has no address of its own; what the
        // poster wrote is the whole of it.
        text: value
            .get("text")
            .and_then(Value::as_str)
            .map(clean)
            .unwrap_or_default(),
        from: List::default().label().to_owned(),
        body: String::new(),
    })
}

impl KoboApp for Brief {
    fn on_device_result(
        &mut self,
        context: &mut Context,
        _request: kobo_sdk::DeviceRequest,
        result: kobo_sdk::DeviceResult,
    ) {
        if let kobo_sdk::DeviceResult::Frontlight { percent } = result {
            if self.book.took_light(percent) {
                self.show(context);
            }
        }
    }

    fn on_start(&mut self, context: &mut Context) {
        // The brief is read once the choice has been, because a brief with no
        // choice beside it is one an earlier version made.
        context.store().load(CHOICE);
        context.store().load(positions::KEY);
        self.keeper.start(context);
        // Earlier versions kept a copy of every story ever opened, and of
        // every picture in it, each under a store key of its own, and never
        // let any of them go. Those copies are found and removed once, here.
        context.store().list();
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == positions::KEY {
            self.progress.load(result);
            return;
        }
        if key == CHOICE {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = &result
            {
                if let Some(sources) = Sources::decode(bytes) {
                    self.sources = sources;
                    self.chosen = true;
                }
            }
            context.store().load(STORED);
            return;
        }
        let heard = self.keeper.loaded(context, key, &result);
        if !matches!(heard, Heard::Elsewhere) {
            // The index has arrived, so stories from briefs before this one
            // can be let go of now rather than at the next refresh.
            if !self.stories.is_empty() && self.fetching == Fetching::Nothing {
                self.keep_stories(context);
            }
            self.index_arrived(context);
            self.heard(context, heard);
            return;
        }
        self.on_store(context, result);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == positions::KEY {
            self.progress.saved(context, result);
            return;
        }
        let heard = self.keeper.saved(context, key, &result);
        self.heard(context, heard);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        let heard = self.keeper.shelf(context, name, &result);
        self.heard(context, heard);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        match result {
            StoreResult::Loaded { key, value } => self.opened(context, &key, value),
            StoreResult::Keys(keys) => {
                for key in keys.iter().filter(|key| is_old_copy(key)) {
                    context.store().forget(key.clone());
                    for slot in 0..2 {
                        context.shelf().remove(format!("{}.{slot}", &key[..60]));
                    }
                }
            }
            StoreResult::Denied(reason) => {
                self.loaded = true;
                context.log(
                    LogLevel::Warn,
                    format!("the brief could not be kept: {reason}"),
                );
                self.show(context);
            }
            // Listed rather than wildcarded, so adding a store answer to the
            // protocol makes every application decide what it means here.
            StoreResult::Saved { .. }
            | StoreResult::Forgotten { .. }
            | StoreResult::ShelfWritten { .. }
            | StoreResult::ShelfRead { .. }
            | StoreResult::ShelfRemoved { .. }
            | StoreResult::Shelf(_) => {}
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        // The open story answers its own page turns and controls first.
        if self.view == View::Reading && self.book.memory().is_some() {
            match self.book.act(context, action) {
                Some(kobo_read::Outcome::Close) => self.close_story(context),
                Some(kobo_read::Outcome::Light(level)) => {
                    context.device().set_frontlight(level);
                    self.keep_position(context);
                }
                Some(kobo_read::Outcome::Save) => self.keep_position(context),
                None if action == ActionId::BACK || action == action_id("close-story") => {
                    self.close_story(context);
                }
                _ => {}
            }
            self.show(context);
            return;
        }
        if self.view == View::Adding {
            if action == ActionId::BACK {
                self.entry.close();
                self.view = View::Sources;
            } else if let Some(Typing::Submitted(typed)) = self.entry.handle(action) {
                self.view = View::Sources;
                self.look_for(context, &typed);
            }
            self.show(context);
            return;
        }
        if self.view == View::Sources {
            self.on_sources_action(context, action);
            self.show(context);
            return;
        }
        if self.reading.is_some() && action == ActionId::BACK {
            // Back while a story is still on its way abandons it.
            self.close_story(context);
        } else if action == action_id(REFRESH) {
            self.start_refresh(context);
        } else if action == action_id("previous") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("next") {
            self.page = (self.page + 1).min(self.pages(context).len().saturating_sub(1));
        } else if action == action_id("sources") {
            self.source_page = 0;
            self.before = Some(self.sources.clone());
            self.view = View::Sources;
        } else if let Some(index) =
            (0..self.stories.len()).find(|index| action == action_id(&format!("story-{index}")))
        {
            self.open_story(context, index);
            return;
        }
        self.show(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.background = true;
        // Written now, because this is the last certain moment. Nothing here
        // stops: the fetch in flight keeps running and its answer will still
        // arrive.
        if !self.stories.is_empty() {
            self.keep(context);
        }
        self.keep_position(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.background = false;
        // A brief left open overnight is this morning's the moment it is
        // looked at again, not when somebody remembers to tap Refresh.
        if self.view == View::Brief {
            self.refresh_if_stale(context);
        }
        // Whatever arrived while nobody was looking is drawn now, in one
        // refresh rather than one per story.
        self.show(context);
    }

    fn on_scheduled_wake(&mut self, context: &mut Context) {
        // The morning wake. The brief is fetched whether or not it looks
        // stale: the point of waking is that it is fresh when the cover opens.
        if self.loaded && self.fetching == Fetching::Nothing && !self.stories.is_empty() {
            self.start_refresh(context);
        } else {
            Self::schedule_morning(context);
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        self.took_task(context, task, outcome);
        // A lane the keeper could not have a moment ago may be free now.
        self.keeper.pump(context);
    }
}

impl Brief {
    /// A tap on the list of sources.
    fn on_sources_action(&mut self, context: &mut Context, action: ActionId) {
        let last = self.source_pages(context).len().saturating_sub(1);
        let count = self.sources.iter().count();
        let named = |prefix: &str| {
            (0..count).find(|index| action == action_id(&format!("{prefix}{index}")))
        };
        if let Some(looking) = self.looking.take_if(|_| action == action_id(DONE)) {
            context.cancel(looking.task);
        } else if action == action_id(DONE) || action == ActionId::BACK {
            self.close_sources(context);
        } else if action == action_id(SOURCES_BACK) {
            self.source_page = self.source_page.min(last).saturating_sub(1);
        } else if action == action_id(SOURCES_NEXT) {
            self.source_page = (self.source_page + 1).min(last);
        } else if action == action_id(ADD_FEED) {
            self.not_added = None;
            self.entry.open();
            self.view = View::Adding;
        } else if let Some(at) = named("remove-source-") {
            self.sources.remove(at);
            self.keep_choice(context);
        } else if let Some(at) = named("source-") {
            self.sources.toggle(at);
            self.keep_choice(context);
        }
    }

    fn took_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let heard = self.keeper.task(context, task, &outcome);
        if !matches!(heard, Heard::Elsewhere) {
            self.heard(context, heard);
            return;
        }
        if self.book.woke(context, task, &outcome) != kobo_bookview::Step::Elsewhere {
            if self.view == View::Reading {
                self.show(context);
            }
            return;
        }
        if let Some(looking) = self.looking.take() {
            if looking.task == task {
                self.looked(context, looking, outcome);
                self.show(context);
                return;
            }
            self.looking = Some(looking);
        }
        // Only the one thing this application is actually waiting for. An
        // outcome for anything else is ignored rather than mistaken for the
        // answer to what is outstanding.
        let stage = self.fetching;
        let waiting = match stage {
            Fetching::Nothing => return,
            Fetching::Index(waiting) | Fetching::Story(waiting, _) | Fetching::Article(waiting) => {
                waiting
            }
        };
        if waiting != task {
            return;
        }
        match outcome {
            TaskOutcome::Completed(body) => match stage {
                Fetching::Index(_) => self.on_index(context, body),
                Fetching::Story(_, position) => self.on_story(context, position, &body),
                Fetching::Article(_) => {
                    self.fetching = Fetching::Nothing;
                    self.note = None;
                    self.read_article(context, &body);
                }
                Fetching::Nothing => {}
            },
            TaskOutcome::Failed(error) => {
                // The SDK owns the wording, so every application says the
                // same thing about the same failure and a new TaskError
                // variant does not need five edits.
                let why = Failure::of(error).advice;
                // A story that fails is skipped; an index that fails ends the
                // refresh, because there is nothing to skip to.
                if matches!(stage, Fetching::Article(_)) {
                    self.fetching = Fetching::Nothing;
                    self.note = Some(could_not_open(error).to_owned());
                    let refused = self
                        .reading_id()
                        .filter(|_| refused_for_good(error))
                        .map(str::to_owned);
                    self.reading = None;
                    if let Some(id) = refused {
                        self.drop_story(context, &id);
                    }
                } else if matches!(stage, Fetching::Story(_, _)) {
                    self.queue.pop_front();
                    self.note = Some(why.to_owned());
                    self.advance(context);
                } else {
                    self.index_failed(context, error);
                }
            }
            TaskOutcome::Cancelled => {
                if matches!(stage, Fetching::Article(_)) {
                    self.fetching = Fetching::Nothing;
                } else {
                    self.fail(context, "The refresh was stopped.");
                }
            }
        }
        self.show(context);
    }
}

/// Whether a store key is a copy an earlier version kept of a story or a
/// picture.
///
/// Those were named by a SHA-256 digest and nothing else this application
/// writes is, so the shape alone tells them apart.
fn is_old_copy(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn main() -> ExitCode {
    match kobo_sdk::run("brief", Brief::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("brief: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        decode, encode, parse_story, site_of, Brief, Fetching, List, Sources, Story, View, REFRESH,
        STORED, STORIES,
    };
    use kobo_sdk::{
        action_id, AppRunner, Command, Context, KoboApp, StoreError, StoreRequest, StoreResult,
        Task, TaskId, TaskOutcome,
    };
    use std::collections::BTreeMap;

    fn spawned(commands: &[Command]) -> TaskId {
        commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("nothing was started")
    }

    fn url_of(commands: &[Command]) -> String {
        commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } => Some(url.clone()),
                _ => None,
            })
            .expect("nothing was fetched")
    }

    fn ready() -> Brief {
        Brief {
            loaded: true,
            sources: Sources::only(List::Top),
            ..Brief::default()
        }
    }

    fn refreshing(context: &mut Context) -> (Brief, TaskId, Vec<Command>) {
        let mut brief = ready();
        brief.on_action(context, action_id(REFRESH));
        let commands = context.take_commands();
        let task = spawned(&commands);
        (brief, task, commands)
    }

    #[test]
    fn a_brief_survives_being_written_and_read_back() {
        let stories = vec![Story {
            id: "8863".into(),
            title: "A title, with a comma".into(),
            site: "example.org".into(),
            url: "https://example.org/a-title".into(),
            from: "Hacker News".into(),
            ..Story::default()
        }];
        let saved = decode(&encode(
            List::Ask,
            Some("2026-09-11 08:30"),
            Some(1_789_115_400),
            &stories,
        ));
        assert_eq!(saved.stories, stories);
        assert_eq!(saved.list, List::Ask);
        assert_eq!(saved.fetched.as_deref(), Some("2026-09-11 08:30"));
        assert_eq!(saved.fetched_at, Some(1_789_115_400));
    }

    /// A brief written by the previous version still opens. It simply cannot
    /// say when it was fetched, because nothing wrote that down.
    #[test]
    fn a_brief_written_by_the_previous_version_still_opens() {
        let saved = decode(b"A title\texample.org\nAnother\telsewhere.test\n");
        assert_eq!(saved.stories.len(), 2);
        assert_eq!(saved.stories[0].site, "example.org");
        assert!(saved.stories[0].url.is_empty());
        assert_eq!(saved.fetched, None);
        assert_eq!(saved.list, List::Top);
    }

    #[test]
    fn a_story_reports_where_it_is_from_rather_than_its_whole_address() {
        assert_eq!(site_of("https://www.bbc.co.uk/news/1234"), "bbc.co.uk");
        assert_eq!(site_of("https://example.org"), "example.org");
    }

    #[test]
    fn a_story_with_no_link_is_attributed_to_the_site_itself() {
        let story = parse_story(br#"{"title":"Ask HN: anything","by":"someone"}"#)
            .expect("the story was dropped");
        assert_eq!(story.site, "news.ycombinator.com");
    }

    #[test]
    fn a_tab_in_a_title_cannot_break_the_stored_format() {
        // Otherwise a title containing a tab would split into a title and a
        // site on the way back in, and the brief would be quietly wrong.
        let story =
            parse_story(b"{\"title\":\"one\\ttwo\",\"url\":\"https://e.org/\"}").expect("dropped");
        assert_eq!(
            decode(&encode(List::Top, None, None, &[story]))
                .stories
                .len(),
            1
        );
    }

    #[test]
    fn the_index_is_read_and_the_first_story_is_asked_for() {
        let mut context = Context::default();
        let (mut brief, task, started) = refreshing(&mut context);
        assert_eq!(url_of(&started), List::Top.index());
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Completed(
                b"[8863,8864,8865,8866,8867,8868,8869,8870,8871,8872,8873,8874,8875]".to_vec(),
            ),
        );
        let commands = context.take_commands();
        assert_eq!(
            url_of(&commands),
            format!("{}/v0/item/8863.json", super::origin())
        );
        assert_eq!(brief.building.len(), STORIES);
    }

    #[test]
    fn work_started_before_leaving_still_finishes_afterwards() {
        // This is the whole point of the example. Nothing about being in the
        // background stops the fetch, and the answer is taken exactly as it
        // would have been.
        let mut context = Context::default();
        let (mut brief, task, _started) = refreshing(&mut context);
        brief.on_background(&mut context);
        let _ignored = context.take_commands();
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Completed(b"[8863]".to_vec()),
        );
        assert!(
            matches!(brief.fetching, Fetching::Story(_, 0)),
            "leaving stopped the work"
        );
        assert!(
            context
                .take_commands()
                .iter()
                .all(|command| !matches!(command, Command::SetScreen(_))),
            "a background application drew to a panel nobody was looking at"
        );
    }

    #[test]
    fn coming_back_draws_what_arrived_while_nobody_was_looking() {
        let mut context = Context::default();
        let (mut brief, task, _started) = refreshing(&mut context);
        brief.on_background(&mut context);
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Completed(b"[8863]".to_vec()),
        );
        let story = spawned(&context.take_commands());
        brief.on_task(
            &mut context,
            story,
            TaskOutcome::Completed(
                br#"{"title":"Something happened","url":"https://e.org/x"}"#.to_vec(),
            ),
        );
        let _ignored = context.take_commands();
        brief.on_foreground(&mut context);
        let commands = context.take_commands();
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::SetScreen(_))),
            "coming back drew nothing"
        );
        assert_eq!(brief.stories.len(), 1);
        assert_eq!(brief.stories[0].title, "Something happened");
    }

    #[test]
    fn a_finished_brief_is_written_down_without_being_asked() {
        let mut context = Context::default();
        let (mut brief, task, _started) = refreshing(&mut context);
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Completed(b"[8863]".to_vec()),
        );
        let story = spawned(&context.take_commands());
        brief.on_task(
            &mut context,
            story,
            TaskOutcome::Completed(br#"{"title":"Kept","url":"https://e.org/x"}"#.to_vec()),
        );
        let saved = context.take_commands().iter().any(|command| {
            matches!(
                command,
                Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == super::STORED
            )
        });
        assert!(saved, "the brief was not kept");
    }

    #[test]
    fn a_failed_refresh_leaves_the_previous_brief_alone() {
        let mut context = Context::default();
        let (mut brief, task, _started) = refreshing(&mut context);
        brief.stories = vec![Story {
            title: "yesterday".into(),
            site: "e.org".into(),
            ..Story::default()
        }];
        brief.fetched = Some("2026-09-10 07:00 UTC".into());
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        assert_eq!(brief.stories.len(), 1, "a failure emptied the brief");
        let failure = brief.failure.clone().expect("a failure said nothing");
        assert!(failure.contains("already saved"), "{failure}");
        assert_eq!(brief.note, None, "the failure was said twice");
        // The line above the stories still says when they were fetched, and
        // the one control on the screen offers another attempt.
        assert!(
            brief.as_of().contains("2026-09-10 07:00 UTC"),
            "{}",
            brief.as_of()
        );
        let drawn = brief
            .screen(&Context::default())
            .layout_with(
                &kobo_ui::CLARA_BW_METRICS,
                &kobo_ui::Chrome::measuring(true),
            )
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(drawn.contains("Try again"), "{drawn}");
    }

    /// Over a list of stories Refresh is the mark in the top bar, so the foot
    /// of every page is headlines. Before the first fetch it is the button.
    #[test]
    fn refresh_moves_into_the_top_bar_once_there_are_stories() {
        let kinds = |brief: &Brief| {
            brief
                .screen(&Context::default())
                .layout_with(
                    &kobo_ui::CLARA_BW_METRICS,
                    &kobo_ui::Chrome::measuring(true),
                )
                .nodes
                .into_iter()
                .map(|node| node.kind)
                .collect::<Vec<_>>()
        };
        let refresh = action_id(REFRESH);
        let in_bar = |kinds: &[kobo_ui::LayoutKind]| {
            kinds.iter().any(|kind| {
                matches!(kind, kobo_ui::LayoutKind::BarGlyph(action, kobo_ui::Glyph::Refresh) if *action == refresh)
            })
        };
        let at_foot = |kinds: &[kobo_ui::LayoutKind]| {
            kinds
                .iter()
                .any(|kind| matches!(kind, kobo_ui::LayoutKind::Button(action, ..) if *action == refresh))
        };
        let mut brief = ready();
        let empty = kinds(&brief);
        assert!(at_foot(&empty) && !in_bar(&empty));
        brief.stories = vec![Story {
            title: "A headline".into(),
            site: "e.org".into(),
            ..Story::default()
        }];
        let listed = kinds(&brief);
        assert!(in_bar(&listed) && !at_foot(&listed));
        // Nothing is being fetched, so there is no progress to report either.
        assert!(
            !listed.iter().any(|kind| matches!(
                kind,
                kobo_ui::LayoutKind::ActivityLabel | kobo_ui::LayoutKind::ActivityProgress
            )),
            "an idle brief drew a progress bar over its stories"
        );
        assert!(
            !listed
                .iter()
                .any(|kind| matches!(kind, kobo_ui::LayoutKind::Button(..))),
            "an idle brief drew a button at its foot"
        );
    }

    /// Readers refuse the morning wake, so neither the empty brief nor the
    /// source list may promise one: the empty page used to say the brief
    /// "refreshes itself each morning", and on a reader it never did.
    #[test]
    fn no_screen_promises_a_morning_refresh_the_reader_refuses() {
        let words = |brief: &Brief| {
            brief
                .screen(&Context::default())
                .layout_with(
                    &kobo_ui::CLARA_BW_METRICS,
                    &kobo_ui::Chrome::measuring(true),
                )
                .nodes
                .into_iter()
                .flat_map(|node| node.text_lines)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut brief = ready();
        let empty = words(&brief);
        assert!(empty.contains("Nothing yet"), "{empty}");
        assert!(empty.contains("refreshes when you open it"), "{empty}");
        brief.view = View::Sources;
        let sources = words(&brief);
        assert!(
            sources.contains("shared between the sources ticked"),
            "{sources}"
        );
        for said in [empty, sources] {
            assert!(!said.contains("morning"), "{said}");
        }
    }

    /// A choice that changed is fetched on leaving the list, and the brief
    /// already on the panel stays, under the name of where it came from,
    /// until the new one is there to take its place.
    #[test]
    fn a_changed_choice_is_fetched_on_leaving_and_the_old_brief_stays_meanwhile() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.stories = vec![Story {
            title: "from the front page".into(),
            site: "e.org".into(),
            from: "Hacker News".into(),
            ..Story::default()
        }];
        brief.fetched = Some("2026-09-10 07:00 UTC".into());
        brief.on_action(&mut context, action_id("sources"));
        assert_eq!(brief.view, View::Sources);
        brief.on_action(&mut context, action_id("source-0"));
        let commands = context.take_commands();
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Store(StoreRequest::Save { key, .. }) if key == super::CHOICE)),
            "the choice was not written down"
        );
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
        brief.on_action(&mut context, action_id(super::DONE));
        assert_eq!(brief.view, View::Brief);
        assert_eq!(
            url_of(&context.take_commands()),
            "https://globalvoices.org/feed/"
        );
        assert_eq!(brief.stories.len(), 1);
        assert!(
            brief.as_of().starts_with("Hacker News · "),
            "{}",
            brief.as_of()
        );
    }

    #[test]
    fn looking_at_the_sources_and_leaving_them_alone_fetches_nothing() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.on_action(&mut context, action_id("sources"));
        brief.on_action(&mut context, action_id("source-1"));
        brief.on_action(&mut context, action_id("source-1"));
        brief.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(brief.view, View::Brief);
        assert!(!context
            .take_commands()
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
    }

    fn tide_feed(count: usize) -> Vec<u8> {
        let items: Vec<String> = (0..count)
            .map(|index| {
                format!(
                    "<item><title>Tide {index}</title>\
                     <link>https://tide.example/{index}</link>\
                     <description>&lt;p&gt;{}&lt;/p&gt;</description></item>",
                    "High water. ".repeat(150)
                )
            })
            .collect();
        format!(
            "<rss version=\"2.0\"><channel><title>The Tide Letter</title>\
             <link>https://tide.example/</link>{}</channel></rss>",
            items.concat()
        )
        .into_bytes()
    }

    /// A feed beside a list: the brief is shared between them, and a story
    /// the feed carried whole is kept and read without asking its site.
    #[test]
    fn a_brief_is_shared_between_a_feed_and_a_list() {
        let mut device = Device::default();
        let mut sources = Sources::only(List::Top);
        sources.add("The Tide Letter", "https://tide.example/feed");
        device.values.insert(super::CHOICE.into(), sources.encode());
        let mut runner = AppRunner::new(Brief::default());
        let commands = runner.start();
        device.settle(&mut runner, commands);
        let commands = runner.action(action_id(REFRESH));
        let feed = fetch_for(&commands, "https://tide.example/feed").expect("the feed comes first");
        let commands = runner.task_outcome(feed, TaskOutcome::Completed(tide_feed(20)));
        let index = fetch_for(&commands, &List::Top.index()).expect("then the list");
        let mut commands =
            runner.task_outcome(index, TaskOutcome::Completed(b"[8863,8864]".to_vec()));
        for id in [8863, 8864] {
            let item = fetch_for(&commands, &format!("{}/v0/item/{id}.json", super::origin()))
                .expect("a story of the list was asked for");
            commands = runner.task_outcome(
                item,
                TaskOutcome::Completed(
                    format!(r#"{{"id":{id},"title":"Item {id}","url":"https://e.org/{id}"}}"#)
                        .into_bytes(),
                ),
            );
        }
        let titles: Vec<String> = runner
            .app()
            .stories
            .iter()
            .map(|story| story.title.clone())
            .collect();
        assert_eq!(titles.len(), STORIES);
        assert_eq!(
            titles[..5],
            ["Tide 0", "Item 8863", "Tide 1", "Item 8864", "Tide 2"]
        );
        assert!(runner.app().as_of().starts_with("2 sources · as of "));
        let asked = device.settle(&mut runner, commands);
        assert!(
            fetch_for(&asked, "https://tide.example/0").is_none(),
            "a page was fetched for an article the feed had already sent"
        );
        let commands = runner.action(action_id("story-0"));
        let commands = device.settle(&mut runner, commands);
        assert!(fetch_for(&commands, "https://tide.example/0").is_none());
        assert_eq!(runner.app().view, View::Reading);
        let drawn = format!("{:?}", runner.app().book.screen("t").unwrap());
        assert!(drawn.contains("High water."), "{drawn}");
        // And where each came from survives a restart.
        let saved = decode(&device.values[STORED]);
        assert_eq!(saved.stories[0].from, "The Tide Letter");
        assert_eq!(saved.stories[1].from, "Hacker News");
    }

    /// One source being down is no reason to have no brief.
    #[test]
    fn a_source_that_does_not_answer_is_named_and_the_others_still_make_a_brief() {
        let mut context = Context::default();
        let mut brief = ready();
        brief
            .sources
            .add("The Tide Letter", "https://tide.example/feed");
        brief.on_action(&mut context, action_id(REFRESH));
        let feed = spawned(&context.take_commands());
        brief.on_task(
            &mut context,
            feed,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        let list = spawned(&context.take_commands());
        brief.on_task(
            &mut context,
            list,
            TaskOutcome::Completed(b"[8863]".to_vec()),
        );
        let item = spawned(&context.take_commands());
        brief.on_task(
            &mut context,
            item,
            TaskOutcome::Completed(br#"{"id":8863,"title":"Still here"}"#.to_vec()),
        );
        assert_eq!(brief.stories.len(), 1);
        assert_eq!(brief.failure, None);
        assert_eq!(
            brief.note.as_deref(),
            Some("The Tide Letter did not answer, so it is not in this brief.")
        );
    }

    #[test]
    fn every_source_that_did_not_answer_is_named() {
        let mut brief = ready();
        for name in ["Global Voices", "NASA Science", "The Tide Letter"] {
            brief.missed.push(name.to_owned());
        }
        assert_eq!(
            brief.missing().as_deref(),
            Some(
                "Global Voices, NASA Science and The Tide Letter did not answer, \
                 so they are not in this brief."
            )
        );
    }

    /// One such headline on the live front page stopped the application.
    #[test]
    fn a_headline_with_a_character_no_face_has_is_still_listed() {
        kobo_text::install(kobo_ui::CLARA_BW_METRICS).expect("the bundled faces load");
        let mut context = Context::default();
        let mut brief = ready();
        brief
            .sources
            .add("Tide \u{1f30a}", "https://tide.example/feed");
        brief.stories = vec![Story {
            title: "Prompting \u{1f7f0} thinking".to_owned(),
            site: "Tide \u{1f30a}".to_owned(),
            ..Story::default()
        }];
        // Setting a screen with an undrawable character on it panics here.
        brief.show(&mut context);
        brief.view = View::Sources;
        brief.show(&mut context);
        let drawn = format!("{:?}", context.take_commands());
        assert!(drawn.contains("Prompting \u{25a1} thinking"), "{drawn}");
        assert!(
            brief.stories[0].title.contains('\u{1f7f0}'),
            "kept as it came"
        );
    }

    /// The site alone does not say whether a story was on the front page or
    /// among the questions.
    #[test]
    fn a_mixed_brief_says_which_source_each_story_is_from() {
        let story = |from: &str, site: &str| Story {
            title: "A story".to_owned(),
            from: from.to_owned(),
            site: site.to_owned(),
            ..Story::default()
        };
        let mut brief = ready();
        brief.stories = vec![
            story("Best of Hacker News", "example.org"),
            story("The Tide Letter", "The Tide Letter"),
        ];
        let details = |brief: &Brief| -> Vec<String> {
            brief
                .stories
                .iter()
                .map(|one| brief.row_detail(one))
                .collect()
        };
        assert_eq!(
            details(&brief),
            ["Best of Hacker News · example.org", "The Tide Letter"]
        );
        brief.stories.pop();
        assert_eq!(details(&brief), ["example.org"]);
    }

    /// A feed's article opened before it has been put away asks for its
    /// pictures, from the image host its publisher uses. A page that a list
    /// points at gets no more than its own site.
    #[test]
    fn a_carried_article_opens_with_its_pictures_on_the_way() {
        for (from, asked) in [("The Tide Letter", true), ("Hacker News", false)] {
            let mut context = Context::default();
            let mut brief = ready();
            brief.stories = vec![Story {
                id: "7".to_owned(),
                title: "High water".to_owned(),
                url: "https://tide.example/1".to_owned(),
                from: from.to_owned(),
                body: "<h1>High water</h1><p>At six.</p>\
                       <img src=\"https://images.example/a.png\" alt=\"The quay\">"
                    .to_owned(),
                ..Story::default()
            }];
            brief.reading = Some(0);
            brief.open_carried(&mut context);
            assert_eq!(brief.view, View::Reading);
            let sent = context.take_commands().iter().any(|command| {
                matches!(command, kobo_sdk::Command::Spawn { work: Task::Fetch { url, .. }, .. }
                    if url == "https://images.example/a.png")
            });
            assert_eq!(sent, asked, "{from}");
        }
    }

    /// With no network the first source says so for all of them.
    #[test]
    fn an_offline_reader_is_told_once_and_not_asked_source_by_source() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.sources = Sources::default();
        brief.on_action(&mut context, action_id(REFRESH));
        let first = spawned(&context.take_commands());
        brief.on_task(
            &mut context,
            first,
            TaskOutcome::Failed(kobo_sdk::TaskError::Offline),
        );
        assert_eq!(brief.fetching, Fetching::Nothing);
        assert!(brief.failure.is_some());
        assert!(!context
            .take_commands()
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
    }

    /// The owner types a site. Its page names the feed, and the feed is
    /// added under its own name with a way to take it off again.
    #[test]
    fn a_feed_is_found_from_the_address_of_its_site_and_can_be_removed() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.on_action(&mut context, action_id("sources"));
        brief.on_action(&mut context, action_id(super::ADD_FEED));
        assert_eq!(brief.view, View::Adding);
        let _ = brief.screen(&context);
        kobo_sdk::keyboard::testing::type_text(&mut brief, &mut context, "tide.example");
        assert_eq!(brief.view, View::Sources);
        let commands = context.take_commands();
        let page = fetch_for(&commands, "https://tide.example").expect("the site was not asked");
        brief.on_task(
            &mut context,
            page,
            TaskOutcome::Completed(
                br#"<link rel="alternate" type="application/rss+xml" href="/letter.xml">"#.to_vec(),
            ),
        );
        let commands = context.take_commands();
        let feed = fetch_for(&commands, "https://tide.example/letter.xml")
            .expect("the feed the page named was not asked for");
        brief.on_task(&mut context, feed, TaskOutcome::Completed(tide_feed(1)));
        let ticked = brief.sources.ticked();
        assert!(ticked
            .iter()
            .any(|source| source.label() == "The Tide Letter"));
        let drawn = format!("{:?}", brief.screen(&context));
        assert!(drawn.contains("Remove"), "{drawn}");
        brief.on_action(&mut context, action_id("remove-source-4"));
        assert!(!brief
            .sources
            .iter()
            .any(|(source, _)| source.label() == "The Tide Letter"));
    }

    #[test]
    fn an_address_with_no_feed_behind_it_is_said_by_name() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.look_for(&mut context, "not an address");
        assert!(brief.not_added.is_some() && brief.looking.is_none());
        brief.view = View::Sources;
        brief.look_for(&mut context, "tide.example");
        // The button at the foot stops the search and keeps the page.
        brief.on_action(&mut context, action_id(super::DONE));
        assert!(brief.looking.is_none());
        assert_eq!(brief.view, View::Sources);
        brief.look_for(&mut context, "tide.example");
        for _ in 0..12 {
            let Some(looking) = &brief.looking else { break };
            let task = looking.task;
            context = Context::default();
            brief.on_task(
                &mut context,
                task,
                TaskOutcome::Completed(b"<html></html>".to_vec()),
            );
        }
        assert!(brief.looking.is_none());
        let said = brief.not_added.clone().expect("nothing was said");
        assert!(said.contains("tide.example"), "{said}");
    }

    /// The mix a new reader starts with is still the mix after a restart,
    /// though nobody ever opened the list of sources.
    #[test]
    fn the_first_mix_is_kept_across_a_restart_without_being_touched() {
        let mut device = Device::default();
        let mut runner = AppRunner::new(Brief::default());
        let commands = runner.start();
        device.settle(&mut runner, commands);
        let mut commands = runner.action(action_id(REFRESH));
        for _ in 0..3 {
            let first = spawned(&commands);
            device.settle(&mut runner, commands);
            commands = runner.task_outcome(first, TaskOutcome::Completed(tide_feed(2)));
        }
        let list = spawned(&commands);
        device.settle(&mut runner, commands);
        let commands = runner.task_outcome(list, TaskOutcome::Completed(b"[]".to_vec()));
        device.settle(&mut runner, commands);
        assert!(!runner.app().stories.is_empty());
        let mut again = AppRunner::new(Brief::default());
        let commands = again.start();
        device.settle(&mut again, commands);
        assert_eq!(again.app().stories.len(), runner.app().stories.len());
        assert_eq!(again.app().sources, Sources::default());
    }

    /// An owner who chose a list before there was a choice of more keeps it.
    #[test]
    fn a_brief_from_before_there_were_more_sources_keeps_its_one_list() {
        let mut device = Device::default();
        device.values.insert(
            STORED.into(),
            b"brief-v2\tshow\t09:28\t1577862000\nA title\te.org\thttps://e.org/a\t\t8863\n"
                .to_vec(),
        );
        let mut runner = AppRunner::new(Brief::default());
        let commands = runner.start();
        device.settle(&mut runner, commands);
        let app = runner.app();
        assert_eq!(app.sources, Sources::only(List::Show));
        assert_eq!(app.stories[0].from, "Show Hacker News");
    }

    /// Every screen this application draws, at every size the interface has.
    #[test]
    fn every_screen_fits_each_supported_text_size() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale,
                ..kobo_ui::CLARA_BW_METRICS
            };
            let mut brief = ready();
            brief.sources = Sources::default();
            for index in 0..3 {
                brief.sources.add(
                    &format!("A letter with a fairly long name, number {index}"),
                    &format!("https://letters-{index}.example.org/feed"),
                );
            }
            brief.not_added = Some("No feed was found at tide.example.".into());
            brief.fetched = Some("2026-09-11 08:30 UTC".into());
            brief.failure =
                Some("The reader is offline. The brief below is the one already saved.".into());
            brief.stories = (0..STORIES)
                .map(|index| Story {
                    id: (8863 + index).to_string(),
                    title: format!("A headline {index} long enough to wrap on a narrow panel"),
                    site: "example.org".into(),
                    url: format!("https://example.org/{index}"),
                    ..Story::default()
                })
                .collect();
            let context = kobo_sdk::AppRunner::with_metrics(Brief::default(), metrics).context();
            let source_pages = brief.source_pages(&context).len();
            let shown = std::iter::once((View::Brief, 0))
                .chain((0..source_pages).map(|page| (View::Sources, page)));
            for (view, page) in shown {
                brief.view = view;
                brief.source_page = page;
                let diagnostics = brief
                    .screen(&context)
                    .diagnostics(&metrics, &kobo_ui::Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{text_scale:?} {view:?} page {page}: {:?}",
                    diagnostics.issues
                );
            }
        }
    }

    /// Try again over a saved brief puts the refresh's progress above the
    /// list, which is what the pages are measured under, and takes down the
    /// last failure, which was about the attempt before this one.
    #[test]
    fn a_refresh_over_a_saved_brief_fits_the_panel_and_clears_the_last_failure() {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale,
                ..kobo_ui::CLARA_BW_METRICS
            };
            let runner = kobo_sdk::AppRunner::with_metrics(Brief::default(), metrics);
            let mut context = runner.context();
            let mut brief = ready();
            brief.fetched_at = Some(1_789_115_400);
            brief.failure =
                Some("The reader is offline. The brief below is the one already saved.".into());
            brief.stories = (0..STORIES)
                .map(|index| Story {
                    id: (8863 + index).to_string(),
                    title: format!("A headline {index} long enough to wrap on a narrow panel"),
                    site: "example.org".into(),
                    ..Story::default()
                })
                .collect();
            brief.on_action(&mut context, action_id(REFRESH));
            assert!(matches!(brief.fetching, Fetching::Index(_)));
            assert_eq!(brief.failure, None, "the old failure stayed up");
            let pages = brief.pages(&context).len();
            for page in 0..pages {
                brief.page = page;
                let diagnostics = brief
                    .screen(&context)
                    .diagnostics(&metrics, &kobo_ui::Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{text_scale:?} page {page}: {:?}",
                    diagnostics.issues
                );
            }
            let _ = runner.context();
        }
    }

    /// What a restart reads back is the list it came from, when it came,
    /// and its stories, for every source. The simulator route that once
    /// checked this by restarting had to wait for every story to be saved
    /// from its own site first, which a slow site could hold up for minutes.
    #[test]
    fn a_saved_brief_reads_back_with_its_source_and_its_time_after_a_restart() {
        for source in [List::Top, List::Best, List::Ask, List::Show] {
            let stories = vec![Story {
                id: "8863".into(),
                title: "A headline, with a comma".into(),
                site: "example.org".into(),
                url: "https://example.org/a".into(),
                from: source.label().into(),
                ..Story::default()
            }];
            let saved = decode(&encode(
                source,
                Some("09:28"),
                Some(1_789_115_400),
                &stories,
            ));
            assert_eq!(saved.list, source);
            assert_eq!(saved.fetched.as_deref(), Some("09:28"));
            assert_eq!(saved.fetched_at, Some(1_789_115_400));
            assert_eq!(saved.stories, stories);
        }
    }

    /// The line above the stories says the moment the way a person would,
    /// against the reader's clock, rather than as a log line.
    #[test]
    fn the_line_above_the_stories_says_when_the_brief_was_fetched_in_words() {
        // 6 November 2026, 09:30 UTC.
        let at = |offset: i16| kobo_sdk::clock::Snapshot {
            unix_millis: 1_793_957_400_000,
            monotonic_millis: 0,
            utc_offset_minutes: offset,
        };
        let mut brief = ready();
        brief.fetched = Some("2026-11-06 08:13".into());
        brief.fetched_at = Some(1_793_952_780);
        assert_eq!(
            brief.as_of_at(Some(at(0))),
            "Hacker News · as of today, 08:13"
        );
        brief.fetched_at = Some(1_793_952_780 - 86_400);
        assert_eq!(brief.as_of_at(Some(at(0))), "Hacker News · as of yesterday");
        brief.fetched_at = Some(1_793_952_780 - 3 * 86_400);
        brief.failure = Some("The reader is offline.".into());
        assert_eq!(brief.as_of_at(Some(at(0))), "Hacker News · fetched 3 Nov");
    }

    /// A linked story opened before the keeper got to it is fetched once,
    /// cut to the article, and kept as it opens.
    #[test]
    fn a_linked_story_opened_before_it_was_kept_is_kept_as_it_opens() {
        let mut context = Context::default();
        let mut brief = ready();
        // Read, and empty: nothing of this story is on the device yet.
        brief.on_load(
            &mut context,
            kobo_bookview::offline::INDEX_KEY,
            StoreResult::Loaded {
                key: kobo_bookview::offline::INDEX_KEY.into(),
                value: None,
            },
        );
        let _ignored = context.take_commands();
        brief.stories = vec![Story {
            id: "8863".into(),
            title: "A morning by the river".into(),
            site: "example.org".into(),
            url: "https://example.org/river".into(),
            from: "Hacker News".into(),
            ..Story::default()
        }];
        brief.on_action(&mut context, action_id("story-0"));
        let fetch = context.take_commands();
        assert!(fetch.iter().any(
            |command| matches!(command, Command::Spawn { work: Task::Fetch { url, .. }, .. }
                if url == "https://example.org/river")
        ));
        let Fetching::Article(task) = brief.fetching else {
            panic!("the story was not being fetched")
        };
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Completed(
                b"<nav>Menu</nav><article><h1>A morning</h1><p>The first light.</p></article>"
                    .to_vec(),
            ),
        );
        assert_eq!(brief.view, View::Reading);
        assert!(brief.keeper.is_keeping("8863"), "the story was not kept");
        let drawn = format!("{:?}", brief.book.screen("t").expect("the story is open"));
        assert!(drawn.contains("The first light."), "{drawn}");
        assert!(!drawn.contains("Menu"), "{drawn}");
    }

    /// A story with nothing but its own text is read without asking the
    /// network for anything.
    #[test]
    fn a_question_is_read_from_what_the_poster_wrote() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.stories = vec![Story {
            id: "8864".into(),
            title: "Ask HN: what do you read on a Kobo?".into(),
            site: "news.ycombinator.com".into(),
            url: String::new(),
            text: "<p>Something without a link of its own.</p>".into(),
            ..Story::default()
        }];
        brief.on_action(&mut context, action_id("story-0"));
        assert_eq!(brief.view, View::Reading);
        assert!(
            !context
                .take_commands()
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "reading a question asked the network for something"
        );
        let drawn = brief
            .screen(&Context::default())
            .layout_with(&kobo_ui::CLARA_BW_METRICS, &kobo_ui::Chrome::default())
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(drawn.contains("Something without a link"), "{drawn}");
    }

    /// A reader's storage, answering every request the way a healthy device
    /// does, so a test can follow a story from the morning's refresh to the
    /// train.
    #[derive(Default)]
    struct Device {
        values: BTreeMap<String, Vec<u8>>,
        shelf: BTreeMap<String, Vec<u8>>,
        writing: BTreeMap<String, Vec<u8>>,
    }

    impl Device {
        /// Answers every store request in `commands`, and every request those
        /// answers lead to, in the order the application made them.
        fn settle(
            &mut self,
            runner: &mut AppRunner<Brief>,
            commands: Vec<Command>,
        ) -> Vec<Command> {
            let mut seen = Vec::new();
            let mut queue = std::collections::VecDeque::new();
            for command in commands {
                if let Command::Store(request) = &command {
                    queue.push_back(request.clone());
                }
                seen.push(command);
            }
            while let Some(request) = queue.pop_front() {
                let answer = self.answer(request);
                for command in runner.store_result(answer) {
                    if let Command::Store(request) = &command {
                        queue.push_back(request.clone());
                    }
                    seen.push(command);
                }
            }
            seen
        }

        fn answer(&mut self, request: StoreRequest) -> StoreResult {
            match request {
                StoreRequest::Save { key, value } => {
                    self.values.insert(key.clone(), value);
                    StoreResult::Saved { key }
                }
                StoreRequest::Load { key } => StoreResult::Loaded {
                    value: self.values.get(&key).cloned(),
                    key,
                },
                StoreRequest::Forget { key } => {
                    self.values.remove(&key);
                    StoreResult::Forgotten { key }
                }
                StoreRequest::List => StoreResult::Keys(self.values.keys().cloned().collect()),
                StoreRequest::ShelfWrite {
                    name,
                    offset,
                    bytes,
                    last,
                } => {
                    let blob = self.writing.entry(name.clone()).or_default();
                    blob.truncate(offset as usize);
                    blob.extend_from_slice(&bytes);
                    let size = u32::try_from(blob.len()).unwrap();
                    if last {
                        let whole = self.writing.remove(&name).unwrap_or_default();
                        self.shelf.insert(name.clone(), whole);
                    }
                    StoreResult::ShelfWritten { name, size }
                }
                StoreRequest::ShelfRead {
                    name,
                    offset,
                    length,
                } => match self.shelf.get(&name) {
                    Some(blob) => {
                        let from = (offset as usize).min(blob.len());
                        let to = (from + length as usize).min(blob.len());
                        StoreResult::ShelfRead {
                            bytes: blob[from..to].to_vec(),
                            size: u32::try_from(blob.len()).unwrap(),
                            name,
                            offset,
                        }
                    }
                    None => StoreResult::Denied(StoreError::Missing),
                },
                StoreRequest::ShelfRemove { name } => {
                    self.shelf.remove(&name);
                    StoreResult::ShelfRemoved { name }
                }
                StoreRequest::ShelfList => StoreResult::Shelf(
                    self.shelf
                        .iter()
                        .map(|(name, blob)| (name.clone(), u32::try_from(blob.len()).unwrap()))
                        .collect(),
                ),
            }
        }
    }

    /// The fetch the application has in flight for `url`.
    fn fetch_for(commands: &[Command], url: &str) -> Option<TaskId> {
        commands.iter().find_map(|command| match command {
            Command::Spawn {
                task,
                work: Task::Fetch { url: asked, .. },
            } if asked == url => Some(*task),
            _ => None,
        })
    }

    /// A brief of one linked story, refreshed on `device` with every store
    /// request answered and the story's page fetched for keeping.
    fn refreshed_on(device: &mut Device) -> AppRunner<Brief> {
        device
            .values
            .insert(super::CHOICE.into(), Sources::only(List::Top).encode());
        let mut runner = AppRunner::new(Brief::default());
        let commands = runner.start();
        device.settle(&mut runner, commands);
        let commands = runner.action(action_id(REFRESH));
        let index = fetch_for(&commands, &List::Top.index()).expect("the index was asked for");
        let commands = runner.task_outcome(index, TaskOutcome::Completed(b"[8863]".to_vec()));
        let story = fetch_for(&commands, &format!("{}/v0/item/8863.json", super::origin()))
            .expect("the story was asked for");
        let commands = runner.task_outcome(
            story,
            TaskOutcome::Completed(
                br#"{"id":8863,"title":"A morning by the river","url":"https://example.org/river"}"#
                    .to_vec(),
            ),
        );
        let commands = device.settle(&mut runner, commands);
        let page = fetch_for(&commands, "https://example.org/river")
            .expect("the story behind the headline was fetched to keep");
        let commands = runner.task_outcome(
            page,
            TaskOutcome::Completed(
                b"<nav>Menu</nav><article><h1>A morning</h1><p>The first light.</p></article>"
                    .to_vec(),
            ),
        );
        device.settle(&mut runner, commands);
        runner
    }

    #[test]
    fn a_refresh_keeps_every_linked_story_on_the_device() {
        let mut device = Device::default();
        let runner = refreshed_on(&mut device);
        assert!(runner.app().keeper.is_kept("8863"));
        assert!(runner
            .app()
            .offline_line()
            .starts_with("Ready offline: 1 story, "));
        let drawn = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(drawn.contains("Ready offline: 1 story"), "{drawn}");
    }

    #[test]
    fn a_kept_story_opens_with_the_radio_off() {
        let mut device = Device::default();
        let mut runner = refreshed_on(&mut device);
        let commands = runner.action(action_id("story-0"));
        let commands = device.settle(&mut runner, commands);
        assert!(
            fetch_for(&commands, "https://example.org/river").is_none(),
            "a kept story went to the network"
        );
        assert_eq!(runner.app().view, View::Reading);
        let drawn = format!("{:?}", runner.app().book.screen("t").unwrap());
        assert!(drawn.contains("The first light."), "{drawn}");
    }

    #[test]
    fn a_story_that_leaves_the_brief_leaves_the_device() {
        let mut device = Device::default();
        let mut runner = refreshed_on(&mut device);
        assert_eq!(device.shelf.len(), 1);
        runner.app_mut().stories[0].id = "9999".into();
        let mut context = Context::default();
        runner.app_mut().keep_stories(&mut context);
        let removed = context.take_commands().iter().any(|command| {
            matches!(
                command,
                Command::Store(StoreRequest::ShelfRemove { name }) if device.shelf.contains_key(name)
            )
        });
        assert!(removed, "yesterday's story stayed on the device");
    }

    #[test]
    fn a_brief_older_than_six_hours_refreshes_itself_and_a_fresh_one_does_not() {
        let mut brief = ready();
        assert!(
            !brief.is_stale(Some(1_000_000)),
            "a brief nobody has fetched yet was fetched without being asked"
        );
        brief.stories = vec![Story {
            title: "yesterday".into(),
            ..Story::default()
        }];
        brief.fetched = Some("2026-09-10 07:00".into());
        brief.fetched_at = Some(1_000_000);
        assert!(!brief.is_stale(Some(1_000_000 + 60 * 60)));
        assert!(brief.is_stale(Some(1_000_000 + 7 * 60 * 60)));
        brief.fetched_at = None;
        assert!(brief.is_stale(Some(1_000_000)), "an undated brief is stale");
    }

    #[test]
    fn opening_the_application_on_a_stale_brief_fetches_a_new_one() {
        let mut device = Device::default();
        device.values.insert(
            STORED.into(),
            encode(
                List::Top,
                Some("2020-01-01 07:00"),
                Some(1_577_862_000),
                &[Story {
                    id: "1".into(),
                    title: "Old news".into(),
                    site: "example.org".into(),
                    ..Story::default()
                }],
            ),
        );
        let mut runner = AppRunner::new(Brief::default());
        let commands = runner.start();
        let commands = device.settle(&mut runner, commands);
        assert!(
            fetch_for(&commands, &List::Top.index()).is_some(),
            "a brief from years ago was left as it was"
        );
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Device(kobo_sdk::DeviceRequest::ScheduleWake { .. })
            )),
            "no morning wake was asked for"
        );
    }

    #[test]
    fn the_morning_wake_fetches_a_new_brief() {
        let mut device = Device::default();
        let mut runner = refreshed_on(&mut device);
        let commands = runner.scheduled_wake();
        assert!(fetch_for(&commands, &List::Top.index()).is_some());
    }

    #[test]
    fn the_morning_wake_is_asked_for_six_in_the_morning_on_the_readers_clock() {
        let snapshot = |hour: u64, offset: i16| kobo_sdk::clock::Snapshot {
            unix_millis: (20_000 * 86_400 + hour * 3600)
                .saturating_add_signed(-i64::from(offset) * 60)
                * 1000,
            monotonic_millis: 0,
            utc_offset_minutes: offset,
        };
        assert_eq!(
            super::until_morning(snapshot(5, 600)),
            std::time::Duration::from_secs(3600)
        );
        assert_eq!(
            super::until_morning(snapshot(22, -300)),
            std::time::Duration::from_secs(8 * 3600)
        );
    }

    #[test]
    fn the_time_a_brief_was_fetched_is_written_on_the_readers_clock() {
        let evening_in_sydney = kobo_sdk::clock::Snapshot {
            unix_millis: (20_000 * 86_400 + 10 * 3600) * 1000,
            monotonic_millis: 0,
            utc_offset_minutes: 600,
        };
        let stamped = super::timestamp(evening_in_sydney).unwrap();
        assert!(stamped.ends_with("20:00"), "{stamped}");
        assert!(!stamped.contains("UTC"), "{stamped}");
    }

    #[test]
    fn choosing_another_source_mid_refresh_does_not_put_the_old_list_under_the_new_name() {
        let mut context = Context::default();
        let (mut brief, task, _started) = refreshing(&mut context);
        brief.on_action(&mut context, action_id("sources"));
        brief.on_action(&mut context, action_id("source-0"));
        brief.on_action(&mut context, action_id(super::DONE));
        assert!(context
            .take_commands()
            .iter()
            .any(|command| matches!(command, Command::Cancel(cancelled) if *cancelled == task)));
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Completed(b"[8863]".to_vec()),
        );
        assert!(matches!(brief.fetching, Fetching::Index(_)));
        assert!(
            brief.offered.is_empty(),
            "an answer to the old choice counted"
        );
        assert!(brief.stories.is_empty());
    }

    /// A brief of two linked stories refreshed on `device`, with every store
    /// request answered, stopped where the first story's page has been asked
    /// for to keep.
    fn two_stories_refreshing(device: &mut Device) -> (AppRunner<Brief>, Vec<Command>) {
        device
            .values
            .insert(super::CHOICE.into(), Sources::only(List::Top).encode());
        let mut runner = AppRunner::new(Brief::default());
        let commands = runner.start();
        device.settle(&mut runner, commands);
        let commands = runner.action(action_id(REFRESH));
        let index = fetch_for(&commands, &List::Top.index()).expect("the index was asked for");
        let commands = runner.task_outcome(index, TaskOutcome::Completed(b"[8863,8864]".to_vec()));
        let first = fetch_for(&commands, &format!("{}/v0/item/8863.json", super::origin()))
            .expect("the first story was asked for");
        let commands = runner.task_outcome(
            first,
            TaskOutcome::Completed(
                br#"{"id":8863,"title":"Gone","url":"https://example.org/gone"}"#.to_vec(),
            ),
        );
        let second = fetch_for(&commands, &format!("{}/v0/item/8864.json", super::origin()))
            .expect("the second story was asked for");
        let commands = runner.task_outcome(
            second,
            TaskOutcome::Completed(
                br#"{"id":8864,"title":"A morning by the river","url":"https://example.org/river"}"#
                    .to_vec(),
            ),
        );
        let commands = device.settle(&mut runner, commands);
        (runner, commands)
    }

    #[test]
    fn a_story_submitted_with_a_plain_http_link_is_fetched_over_tls() {
        let story = parse_story(
            br#"{"id":8863,"title":"The $8 Linux Computer","url":"http://example.blogspot.com/2022/12/x.html"}"#,
        )
        .expect("the story was dropped");
        assert_eq!(story.url, "https://example.blogspot.com/2022/12/x.html");
        assert_eq!(story.site, "example.blogspot.com");
        // A brief saved before this was fixed reads back the same way.
        let saved = decode(b"brief-v2\ttop\t\t\nA title\te.org\thttp://e.org/a\t\t8863\n");
        assert_eq!(saved.stories[0].url, "https://e.org/a");
        assert_eq!(super::over_tls("HTTP://e.org/"), "https://e.org/");
        assert_eq!(super::over_tls("https://e.org/"), "https://e.org/");
    }

    /// The light button moved a number and not the lamp before this app could
    /// change the light, so an article may carry a level nobody ever saw.
    #[test]
    fn a_light_level_kept_before_the_button_worked_leaves_the_lamp_alone() {
        let mut device = Device::default();
        let (mut runner, mut commands) = two_stories_refreshing(&mut device);
        for url in ["https://example.org/gone", "https://example.org/river"] {
            let page = fetch_for(&commands, url).expect("fetched to keep");
            let answered = runner.task_outcome(
                page,
                TaskOutcome::Completed(b"<article><p>The first light.</p></article>".to_vec()),
            );
            commands = device.settle(&mut runner, answered);
        }
        let commands = runner.action(action_id("story-0"));
        device.settle(&mut runner, commands);
        for _ in 0..5 {
            let commands = runner.action(action_id(kobo_read::action::DIMMER));
            device.settle(&mut runner, commands);
        }
        assert_eq!(runner.app().book.memory().unwrap().light, Some(0));
        let commands = runner.action(kobo_sdk::ActionId::BACK);
        device.settle(&mut runner, commands);
        let commands = runner.action(action_id("story-0"));
        let commands = device.settle(&mut runner, commands);
        assert_eq!(runner.app().view, View::Reading);
        assert!(
            !commands.iter().any(|command| matches!(
                command,
                Command::Device(kobo_sdk::DeviceRequest::SetFrontlight { .. })
            )),
            "opening an article moved the lamp"
        );
        runner.device_result(kobo_sdk::DeviceResult::Frontlight { percent: 40 });
        assert_eq!(runner.app().book.memory().unwrap().light, Some(40));
    }

    #[test]
    fn a_story_whose_site_refuses_it_is_taken_off_the_brief_rather_than_offered() {
        let mut device = Device::default();
        let (mut runner, commands) = two_stories_refreshing(&mut device);
        let gone = fetch_for(&commands, "https://example.org/gone")
            .expect("the first story's page was fetched to keep");
        let commands =
            runner.task_outcome(gone, TaskOutcome::Failed(kobo_sdk::TaskError::NotFound));
        let commands = device.settle(&mut runner, commands);
        let river = fetch_for(&commands, "https://example.org/river")
            .expect("the second story's page was fetched to keep");
        let commands = runner.task_outcome(
            river,
            TaskOutcome::Completed(b"<article><p>The first light.</p></article>".to_vec()),
        );
        device.settle(&mut runner, commands);
        let titles: Vec<_> = runner
            .app()
            .stories
            .iter()
            .map(|story| story.title.as_str())
            .collect();
        assert_eq!(titles, vec!["A morning by the river"]);
        // Written down without it, so a restart does not bring it back.
        let saved = decode(&device.values[STORED]);
        assert_eq!(saved.stories.len(), 1);
        // The first headline now is one that opens with the radio off.
        let commands = runner.action(action_id("story-0"));
        let commands = device.settle(&mut runner, commands);
        assert!(fetch_for(&commands, "https://example.org/river").is_none());
        assert_eq!(runner.app().view, View::Reading);
    }

    #[test]
    fn a_story_that_could_not_be_saved_for_a_while_says_so_under_its_headline() {
        let mut device = Device::default();
        let (mut runner, commands) = two_stories_refreshing(&mut device);
        let gone = fetch_for(&commands, "https://example.org/gone").expect("fetched to keep");
        let commands =
            runner.task_outcome(gone, TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable));
        let commands = device.settle(&mut runner, commands);
        let river = fetch_for(&commands, "https://example.org/river").expect("fetched to keep");
        let commands = runner.task_outcome(
            river,
            TaskOutcome::Completed(b"<article><p>The first light.</p></article>".to_vec()),
        );
        device.settle(&mut runner, commands);
        let app = runner.app();
        assert_eq!(
            app.stories.len(),
            2,
            "a site that may answer later lost its story"
        );
        assert_eq!(
            app.row_detail(&app.stories[0]),
            "Not saved offline · example.org"
        );
        assert_eq!(app.row_detail(&app.stories[1]), "example.org");
    }

    #[test]
    fn a_story_that_will_not_open_says_why_in_one_sentence_about_the_story() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.stories = vec![Story {
            id: "8863".into(),
            title: "A morning by the river".into(),
            site: "example.org".into(),
            url: "https://example.org/river".into(),
            from: "Hacker News".into(),
            ..Story::default()
        }];
        brief.keeper.failed = true;
        brief.on_action(&mut context, action_id("story-0"));
        let task = spawned(&context.take_commands());
        brief.on_task(
            &mut context,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::Offline),
        );
        let note = brief.note.clone().expect("nothing was said");
        assert_eq!(note, super::could_not_open(kobo_sdk::TaskError::Offline));
        assert!(!note.contains("Refresh the list"), "{note}");
        assert_eq!(brief.stories.len(), 1, "an offline reader lost a story");
    }

    #[test]
    fn a_story_tapped_before_the_saved_list_is_read_opens_from_the_device_once_it_is() {
        let mut context = Context::default();
        let mut brief = ready();
        brief.stories = vec![Story {
            id: "8863".into(),
            title: "A morning by the river".into(),
            site: "example.org".into(),
            url: "https://example.org/river".into(),
            from: "Hacker News".into(),
            ..Story::default()
        }];
        brief.on_action(&mut context, action_id("story-0"));
        assert!(
            !context
                .take_commands()
                .iter()
                .any(|command| matches!(command, Command::Spawn { .. })),
            "a story that may be on the device went to the network"
        );
        let drawn = format!("{:?}", brief.screen(&Context::default()));
        assert!(drawn.contains("Opening the saved story"), "{drawn}");
        brief.on_load(
            &mut context,
            kobo_bookview::offline::INDEX_KEY,
            StoreResult::Loaded {
                key: kobo_bookview::offline::INDEX_KEY.into(),
                value: Some(b"kept-index-v1\n8863\t10\n".to_vec()),
            },
        );
        let commands = context.take_commands();
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Store(StoreRequest::ShelfRead { .. }))),
            "the saved copy was not read"
        );
        assert!(!commands
            .iter()
            .any(|command| matches!(command, Command::Spawn { .. })));
        assert!(brief.keeper.is_opening());
    }

    #[test]
    fn copies_kept_by_earlier_versions_are_removed_at_start() {
        let old = kobo_bookview::positions::identity("brief-article:https://example.org/");
        let mut device = Device::default();
        device.values.insert(old.clone(), b"0:abc".to_vec());
        device
            .shelf
            .insert(format!("{}.0", &old[..60]), b"<p>old</p>".to_vec());
        let mut runner = AppRunner::new(Brief::default());
        let commands = runner.start();
        device.settle(&mut runner, commands);
        assert!(!device.values.contains_key(&old));
        assert!(device.shelf.is_empty());
    }
}
