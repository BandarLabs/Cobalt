//! Daily public-domain poetry with an offline shelf and `PoetryDB` search.
use kobo_sdk::clock::{Clock, Snapshot, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::verse::VerseSetting;
use kobo_sdk::{
    action_id, ActionId, AppPage, AppWallpaper, BannerLevel, Context, Glyph, Header, KoboApp,
    Screen, ScreenBuilder, StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::process::ExitCode;

const SETTINGS: &str = "settings";
/// The search box, which raises the reader's keyboard when it is tapped.
const SEARCH_FIELD: &str = "search-field";
const SEARCH_LIMIT: u32 = 512 * 1024;
const USER_AGENT: &str = "Cobalt Verses/0.1";
/// The quote card as it is shown while it is saved, in pixels and in the
/// millimetres of panel it may take: half the panel, so its words still
/// read and the line saying where it goes fits under it.
const CARD_PREVIEW: kobo_sdk::PictureHandle = kobo_sdk::PictureHandle(1);
const CARD_PREVIEW_WIDTH: u32 = 536;
const CARD_PREVIEW_HEIGHT: u32 = 724;
const CARD_PREVIEW_MM: u16 = 70;

#[derive(Clone, Copy)]
struct Poem {
    /// What a favourite is recorded against.
    ///
    /// Favourites used to be the poem's position in this list, so adding a
    /// poem or changing the order silently moved every favourite onto a
    /// different poem. A name is what the reader chose; a position is an
    /// accident of how the shelf is written down.
    id: &'static str,
    title: &'static str,
    author: &'static str,
    year: u16,
    source: &'static str,
    /// The poem as it is set: a list of stanzas, each a list of lines.
    ///
    /// Poems used to be four lines each, which is a stanza of The Tiger and
    /// a third of Hope, offered with nothing to say it was not the poem. A
    /// reader who met them here met an excerpt believing it was the whole.
    /// These are complete, and the shape is stanzas rather than lines so the
    /// space between them is the poet's rather than the renderer's.
    stanzas: &'static [&'static [&'static str]],
    tags: &'static str,
}

impl Poem {
    fn runs(self) -> Vec<VerseRun> {
        self.stanzas
            .iter()
            .enumerate()
            .map(|(stanza, lines)| VerseRun {
                stanza,
                from: 0,
                to: lines.len(),
            })
            .collect()
    }

    #[cfg(test)]
    fn lines(self) -> impl Iterator<Item = &'static str> {
        self.stanzas
            .iter()
            .flat_map(|stanza| stanza.iter().copied())
    }

    #[cfg(test)]
    fn line_count(self) -> usize {
        self.stanzas.iter().map(|stanza| stanza.len()).sum()
    }
}

mod corpus;
use corpus::CORPUS;

#[derive(Clone, Debug, Deserialize, Serialize, Hash)]
struct OnlinePoem {
    title: String,
    author: String,
    #[serde(default)]
    lines: Vec<String>,
    #[serde(default, deserialize_with = "count_text")]
    linecount: String,
}

/// `PoetryDB` sends a poem's line count as a string for some poems and as a
/// number for others, Emily Dickinson's among them. Read as a string only, one
/// numeric count failed the whole list, so searching for the most read poet in
/// the collection reported that it held nothing by her.
fn count_text<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Count {
        Text(String),
        Number(u64),
    }
    Ok(match Count::deserialize(deserializer)? {
        Count::Text(text) => text,
        Count::Number(number) => number.to_string(),
    })
}

/// Orders titles the way a reader counts: "Sonnet 2" before "Sonnet 10",
/// where a plain comparison of the text put every sonnet in the teens between
/// the first and the second.
fn natural_order(a: &str, b: &str) -> std::cmp::Ordering {
    fn chunks(text: &str) -> Vec<(bool, &str)> {
        let mut chunks = Vec::new();
        let mut start = 0;
        let mut digits = None;
        for (index, character) in text.char_indices() {
            let digit = character.is_ascii_digit();
            if digits != Some(digit) {
                if let Some(was) = digits {
                    chunks.push((was, &text[start..index]));
                }
                start = index;
                digits = Some(digit);
            }
        }
        if let Some(was) = digits {
            chunks.push((was, &text[start..]));
        }
        chunks
    }
    // Quotation marks and apostrophes that open a title are not where it
    // files: "Whose are the little beds" belongs under W.
    fn file(text: &str) -> &str {
        text.trim_start_matches(|c: char| !c.is_alphanumeric())
    }
    let (left, right) = (chunks(file(a)), chunks(file(b)));
    for ((left_digits, left), (right_digits, right)) in left.iter().zip(&right) {
        let order = if *left_digits && *right_digits {
            let (l, r) = (left.trim_start_matches('0'), right.trim_start_matches('0'));
            l.len().cmp(&r.len()).then_with(|| l.cmp(r))
        } else {
            left.to_lowercase().cmp(&right.to_lowercase())
        };
        if order != std::cmp::Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// Where a search looks: everywhere, or in one field.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Scope {
    #[default]
    Anything,
    Title,
    Poet,
    Line,
}

impl Scope {
    const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Anything, "scope-any", "Anything"),
        (Self::Title, "scope-title", "Title"),
        (Self::Poet, "scope-poet", "Poet"),
        (Self::Line, "scope-line", "Line"),
    ];

    const fn fields(self) -> &'static str {
        match self {
            Self::Anything => "author,title,lines",
            Self::Title => "title",
            Self::Poet => "author",
            Self::Line => "lines",
        }
    }
}

/// Poets to start from, offered while the search box is empty. All of them
/// are well represented in `PoetryDB`, so a tap never lands on an empty page.
const SUGGESTED_POETS: [&str; 6] = [
    "Emily Dickinson",
    "William Blake",
    "John Keats",
    "Christina Rossetti",
    "Walt Whitman",
    "William Shakespeare",
];

/// "a minute", "three minutes": how long a poem takes, at a reading pace of
/// about twenty lines a minute aloud.
fn reading_time(lines: &str) -> String {
    let lines = lines.trim().parse::<u32>().unwrap_or(0);
    match lines.div_ceil(20).max(1) {
        1 => "a minute".to_owned(),
        2 => "two minutes".to_owned(),
        3 => "three minutes".to_owned(),
        4 => "four minutes".to_owned(),
        minutes => format!("{minutes} minutes"),
    }
}

#[derive(Clone, Debug)]
struct OnlineLine {
    text: String,
    stanza_start: bool,
}

type OnlinePages = Vec<Vec<OnlineLine>>;
/// A bundled poem's pages, with the poem and panel they were measured for and
/// the size its verse is set at.
type Measured = (kobo_ui::TextScale, Vec<Vec<VerseRun>>, VerseSetting);
type PoemLayout = (usize, kobo_ui::DisplayMetrics, Measured);
type OnlineLayout = (kobo_sdk::DisplayMetrics, u64, OnlinePages, VerseSetting);
/// The shelf's rows and pages, with the panel and the favourites they were
/// measured for.
type BrowseLayout = (kobo_sdk::DisplayMetrics, u64, Vec<PoemRow>, Vec<Vec<usize>>);

/// The two ways into the shelf: every poem, or every poet.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Shelf {
    #[default]
    Poems,
    Poets,
}

/// A list on the shelf whose rows and pages are kept once measured.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Listing {
    Poems,
    Poets,
    /// One poet's poems, by the poet's place in [`poets`].
    Poet(usize),
}

/// Every poet on the shelf once, by surname, with their poems by year.
///
/// Worked out once: the shelf is constant, and Browse asks for it on every
/// page turn.
fn poets() -> &'static [(&'static str, Vec<usize>)] {
    static POETS: std::sync::OnceLock<Vec<(&'static str, Vec<usize>)>> = std::sync::OnceLock::new();
    POETS.get_or_init(|| {
        let mut names: Vec<&'static str> = CORPUS.iter().map(|poem| poem.author).collect();
        names.sort_by_key(|name| (surname(name), *name));
        names.dedup();
        names
            .into_iter()
            .map(|name| {
                let mut poems: Vec<usize> = (0..CORPUS.len())
                    .filter(|&index| CORPUS[index].author == name)
                    .collect();
                poems.sort_by_key(|&index| CORPUS[index].year);
                (name, poems)
            })
            .collect()
    })
}

#[derive(Clone)]
struct PoemRow {
    section: Option<String>,
    action: String,
    title: String,
    detail: String,
    glyph: Glyph,
    /// A short value against the row's right edge, such as how many poems a
    /// poet has here. Empty for a poem.
    trailing: String,
}

#[derive(Default, Deserialize, Serialize)]
struct Saved {
    /// Poems from the shelf, by name.
    #[serde(default)]
    favorites: BTreeSet<String>,
    online_favorites: Vec<OnlinePoem>,
    /// Written by a sleep-screen setting that never reached the sleep screen.
    ///
    /// The runtime has no way for an application to draw while the reader
    /// sleeps, so the setting was a switch wired to nothing and is gone. The
    /// field stays so a reader who goes back to an earlier version still has
    /// their favourites read back.
    #[serde(default)]
    sleep: bool,
    /// Today's poem from `PoetryDB`, and the day it was chosen for.
    #[serde(default)]
    daily: Option<DailyPoem>,
}

/// A poem fetched for one day, kept so the day's poem is the same poem all
/// day and still there when the reader goes offline.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct DailyPoem {
    day: (u16, u8, u8),
    poem: OnlinePoem,
}

/// Lengths a daily poem is drawn from, so it is a poem for a page or two and
/// never one of `PoetryDB`'s thousand line epics.
const DAILY_LENGTHS: [u16; 5] = [12, 14, 16, 20, 24];

/// A ceiling on what is accepted as a daily poem, whatever the service sends.
const MAX_DAILY_LINES: usize = 60;

/// Asks `PoetryDB` for one poem of a readable length. A random one, so each
/// reader meets a different poem from the thousands it holds rather than the
/// same few bundled ones on rotation.
fn daily_task(day: (u16, u8, u8)) -> Task {
    let (year, month, date) = day;
    let length = DAILY_LENGTHS[daily_index(year, month, date) % DAILY_LENGTHS.len()];
    Task::Fetch {
        url: format!(
            "https://poetrydb.org/linecount,random/{length};1/author,title,lines,linecount"
        ),
        offset: 0,
        max_bytes: SEARCH_LIMIT,
        credential: None,
        headers: vec![Header::new("User-Agent", USER_AGENT)],
    }
}

/// What the shelf wrote before poems had names: favourites as positions.
///
/// Read only when the current form will not decode, which is exactly when the
/// stored favourites are numbers. Written back by name, so this is read once
/// per reader and then never again.
#[derive(Default, Deserialize)]
struct LegacySaved {
    #[serde(default)]
    favorites: BTreeSet<usize>,
    #[serde(default)]
    online_favorites: Vec<OnlinePoem>,
    #[serde(default)]
    sleep: bool,
}

/// The size verse is set at: one step above whatever the reader chose.
///
/// A poem is a page looked at rather than moved through, and these are short
/// lines with wide margins either side, so verse carries a step more than
/// prose would. It is a step above the reader's own setting rather than a
/// fixed size, because a fixed one is an override: a reader who asked for the
/// smallest type got three steps more than they asked for, and at that size
/// a sonnet no longer fits the panel it is measured against.
///
/// Pagination is measured at this size too. A page measured at one size and
/// set at another loses its last lines.
///
/// The step is given back when it is the only thing splitting a short poem:
/// see [`Verses::poem_pages`].
fn poem_scale(context: &Context) -> kobo_ui::TextScale {
    let chosen = context.metrics().text_scale;
    chosen.larger().unwrap_or(chosen)
}

/// The lines of one stanza that belong on one page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct VerseRun {
    stanza: usize,
    from: usize,
    to: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Today,
    /// The card being written out to a paired computer.
    Card,
    Browse,
    /// One poet's poems, opened from the Poets list.
    Poet,
    Reading,
    Search,
    Results,
    Online,
}

/// The middle of a poem's page.
const POEM_MENU: &str = "poem-menu";

fn poem_controls(
    screen: ScreenBuilder,
    page: usize,
    count: usize,
    previous: &str,
    next: &str,
) -> ScreenBuilder {
    // A one-page poem has nowhere to turn. Let the edges open the same
    // controls as the centre instead of silently discarding both taps.
    if count == 1 {
        return screen
            .page_turns(POEM_MENU, POEM_MENU)
            .reading_menu(POEM_MENU);
    }
    screen
        .page_turns(previous, next)
        .reading_menu(POEM_MENU)
        .page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(count).unwrap_or(u16::MAX),
        )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pending {
    Search,
    Open(usize),
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the shelf and the search, not one state"
)]
struct Verses {
    view: View,
    poem: usize,
    online: Option<usize>,
    online_page: usize,
    online_layout: std::cell::RefCell<Option<OnlineLayout>>,
    /// The pages of the bundled poem last measured, and what they were
    /// measured for. Paging lays each page out to see what fits, which is
    /// worth doing once per poem and panel rather than on every repaint of a
    /// single core reader.
    poem_layout: std::cell::RefCell<Option<PoemLayout>>,
    /// The shelf's rows and how they fall into pages, with the panel and the
    /// favourites they were measured for. The shelf is several hundred
    /// poems, and measuring every row to find one page's worth took longer
    /// on a single core reader than the page turn it was for.
    browse_layout: std::cell::RefCell<std::collections::BTreeMap<Listing, BrowseLayout>>,
    browse_page: usize,
    /// Which way into the shelf Browse shows.
    shelf: Shelf,
    poets_page: usize,
    /// The poet open, by place in [`poets`], and the page of their poems.
    poet: usize,
    poet_page: usize,
    /// Where Back from a bundled poem goes: Browse, or the poet it was
    /// opened from.
    reading_from: View,
    results_page: usize,
    online_from: View,
    card_from: View,
    saved: Saved,
    /// The words of a search, typed on the reader's own keyboard.
    entry: TextEntry,
    results: Vec<OnlinePoem>,
    /// The service held too many matches to send any of them.
    too_many: bool,
    /// Where the next search looks, and what the last one asked for.
    scope: Scope,
    query: String,
    task: Option<TaskId>,
    /// The fetch for today's poem, separate from searches so a search does
    /// not cancel it and it does not hold up a search.
    daily_task: Option<TaskId>,
    pending: Option<Pending>,
    notice: Option<String>,
    loaded: bool,
    /// Which page of the poem is open. A long poem is more than one panel.
    poem_page: usize,
    /// The reader's own day, as the poem on the Today screen was chosen for.
    ///
    /// Kept so that crossing midnight with the application open moves the
    /// Today screen on to the next day's poem rather than leaving yesterday's
    /// there until it is restarted.
    day: Option<(u16, u8, u8)>,
    /// A card on its way to a paired computer.
    export: Option<kobo_sdk::exports::Export>,
    /// The card being saved, drawn small, and the poem it was made from.
    card: Option<(Option<kobo_sdk::TilePicture>, String)>,
    /// Whether a favourite is still waiting for storage to confirm it.
    ///
    /// Marking a poem used to write and walk away. A write that failed took
    /// the favourite with it and said nothing, so a reader found their poem
    /// unmarked the next time they opened the shelf and had no idea why.
    saving: bool,
    /// The favourites as storage last held them, while a write of them is
    /// unanswered, and how many such writes there are. A refused write puts
    /// them back: the heart and the shelf used to keep the change until the
    /// next start, when it quietly vanished.
    before_write: Option<Vec<u8>>,
    writes: u8,
    /// Whether the panel a tap in the middle of a poem opens is up.
    poem_menu: bool,
    /// The day the wallpaper was last written from, and whether that day's
    /// poem had come by then.
    wallpaper: Option<((u16, u8, u8), bool)>,
}

impl Default for Verses {
    fn default() -> Self {
        Self {
            view: View::Today,
            poem: poem_for_today(reader_clock().as_ref()),
            online: None,
            online_page: 0,
            online_layout: std::cell::RefCell::new(None),
            poem_layout: std::cell::RefCell::new(None),
            browse_layout: std::cell::RefCell::new(std::collections::BTreeMap::new()),
            browse_page: 0,
            shelf: Shelf::Poems,
            poets_page: 0,
            poet: 0,
            poet_page: 0,
            reading_from: View::Browse,
            results_page: 0,
            online_from: View::Results,
            card_from: View::Today,
            saved: Saved::default(),
            entry: TextEntry::new().opened_by(SEARCH_FIELD),
            results: Vec::new(),
            too_many: false,
            scope: Scope::Anything,
            query: String::new(),
            task: None,
            daily_task: None,
            pending: None,
            notice: None,
            loaded: false,
            poem_page: 0,
            export: None,
            card: None,
            day: reader_clock()
                .now()
                .ok()
                .and_then(Snapshot::date)
                .map(|date| (date.year, date.month, date.day)),
            saving: false,
            before_write: None,
            writes: 0,
            poem_menu: false,
            wallpaper: None,
        }
    }
}

/// The name a poet is filed under: the last word of how they are credited.
fn surname(author: &str) -> &str {
    author.rsplit(' ').next().unwrap_or(author)
}

/// How many days of poems the wallpaper is given at a time. After the last of
/// them the reader goes through the same ones again.
const WALLPAPER_DAYS: u64 = 120;
/// The longest poem, with the spaces between its stanzas, and the longest
/// line that read from across a table.
const WALLPAPER_LINES: usize = 24;
const WALLPAPER_LETTERS: usize = 48;

fn fits_wallpaper<'a>(mut lines: impl Iterator<Item = &'a str>) -> bool {
    let mut count = 0;
    lines.all(|line| {
        count += 1;
        count <= WALLPAPER_LINES && line.chars().count() <= WALLPAPER_LETTERS
    })
}

/// A poem's lines with an empty one between stanzas.
fn spaced_lines(poem: &Poem) -> impl Iterator<Item = &'static str> {
    poem.stanzas.iter().enumerate().flat_map(|(at, stanza)| {
        let space = (at > 0).then_some("");
        space.into_iter().chain(stanza.iter().copied())
    })
}

/// The poem of a day, among those short enough to be set whole on the
/// sleeping reader, so what it showed overnight is what opens in the morning.
fn daily_index(year: u16, month: u8, day: u8) -> usize {
    static SHORT: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
    let short = SHORT.get_or_init(|| {
        (0..CORPUS.len())
            .filter(|&at| fits_wallpaper(spaced_lines(&CORPUS[at])))
            .collect()
    });
    let day = (year as usize * 372) + (month as usize * 31) + day as usize;
    short[day % short.len()]
}

/// The wallpaper from `now` on: a page for each day, today's being `fetched`
/// when a poem has come for it that can be set whole.
fn wallpaper(now: Snapshot, fetched: Option<&OnlinePoem>) -> AppWallpaper {
    let pages = (0..WALLPAPER_DAYS)
        .filter_map(|ahead| {
            let date = Snapshot {
                unix_millis: now.unix_millis + ahead * 86_400_000,
                ..now
            }
            .date()?;
            let day = format!("{}-{:02}-{:02}", date.year, date.month, date.day);
            let fetched = fetched
                .filter(|_| ahead == 0)
                .filter(|poem| fits_wallpaper(poem.lines.iter().map(String::as_str)));
            Some(if let Some(poem) = fetched {
                AppPage {
                    date: Some(day),
                    heading: poem.title.clone(),
                    lines: poem.lines.clone(),
                    credit: poem.author.clone(),
                }
            } else {
                let poem = &CORPUS[daily_index(date.year, date.month, date.day)];
                AppPage {
                    date: Some(day),
                    heading: poem.title.to_owned(),
                    lines: spaced_lines(poem).map(str::to_owned).collect(),
                    credit: poem.author.to_owned(),
                }
            })
        })
        .collect();
    AppWallpaper {
        title: "Poem of the day".to_owned(),
        hint: "A new poem each day.".to_owned(),
        pages,
    }
}

/// The poem for the day the reader is actually holding the device on.
///
/// This was the first of September 2026, written into the default state, so an
/// application called "daily poetry" offered the same poem for ever. The
/// platform's clock is injectable and carries an explicit offset rather than a
/// guessed time zone, so the day here is the reader's own day and a test can
/// put the device on either side of midnight.
fn poem_for_today(clock: &dyn Clock) -> usize {
    clock
        .now()
        .ok()
        .and_then(Snapshot::date)
        .map_or(0, |date| daily_index(date.year, date.month, date.day))
}

/// The reader's clock, on the reader's own day.
///
/// The SDK's, which takes the offset the runtime hands every application and
/// never fails, so the day a poem is chosen for is the day on the status bar.
fn reader_clock() -> Box<dyn Clock> {
    Box::new(SystemClock::reader())
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// The most poems the service hands back at once. It answers a search that
/// matches more with an error instead of the first of them.
const MAX_MATCHES: u32 = 500;

fn search_task(query: &str, scope: Scope) -> Task {
    let fields = scope.fields();
    let words = escape(query);
    // `poemcount` has to be paired with one term per field, which turns
    // "any of these fields" into "all of them", so only a search of a single
    // field can be capped.
    let search = if scope == Scope::Anything {
        format!("{fields}/{words}")
    } else {
        format!("{fields},poemcount/{words};{MAX_MATCHES}")
    };
    Task::Fetch {
        url: format!("https://poetrydb.org/{search}/author,title,linecount"),
        offset: 0,
        max_bytes: SEARCH_LIMIT,
        credential: None,
        headers: vec![Header::new("User-Agent", USER_AGENT)],
    }
}

fn poem_task(title: &str) -> Task {
    Task::Fetch {
        url: format!(
            "https://poetrydb.org/title/{}:abs/author,title,lines,linecount",
            escape(title)
        ),
        offset: 0,
        max_bytes: SEARCH_LIMIT,
        credential: None,
        headers: vec![Header::new("User-Agent", USER_AGENT)],
    }
}

impl Verses {
    /// Shows what a search came back with.
    fn searched(&mut self, bytes: &[u8]) {
        self.view = View::Results;
        self.notice = None;
        if too_many_matches(bytes) {
            self.results.clear();
            self.too_many = true;
        } else if let Some(results) = search_results(bytes) {
            self.results = results;
            self.online = None;
        } else {
            self.notice = Some("Poetry search couldn't open these results.".into());
        }
    }

    /// One page of a poem, set the way a poem is set.
    ///
    /// The title and the poet head the first page in the display serif, and
    /// the poem follows flush left in the book face, a stanza to a paragraph
    /// with the poet's space between stanzas and none between their lines.
    /// Where it came from closes the last page. A poem that fits on one page
    /// sits in the middle of it: hung from the top it left half the panel
    /// empty beneath twelve lines, which read as a page that had failed to
    /// load the rest.
    fn local_poem(&self, context: &Context) -> Screen {
        let (scale, pages, setting) = self.poem_pages(context);
        let page = self.poem_page.min(pages.len().saturating_sub(1));
        self.poem_page_screen(&pages[page], page, pages.len(), scale, setting)
    }

    fn poem_page_screen(
        &self,
        runs: &[VerseRun],
        page: usize,
        count: usize,
        scale: kobo_ui::TextScale,
        setting: VerseSetting,
    ) -> Screen {
        let poem = CORPUS[self.poem];
        let mut screen = ScreenBuilder::new("verses-poem").top_bar(if self.view == View::Today {
            "Today's poem"
        } else {
            poem.author
        });
        if self.view == View::Today {
            screen = screen.top_bar_glyph("browse", "Browse", Glyph::Grid);
        }
        let centred = count == 1;
        if centred {
            screen = screen.fill();
        }
        screen = screen.reading(true).text_scale(scale);
        if page == 0 {
            screen = screen.verse_head(
                poem.title,
                &format!("{} · {}", poem.author, poem.year),
                setting,
            );
        }
        screen = set_verse(screen, poem, runs, setting);
        if page + 1 == count {
            screen = screen.verse_note(&format!("From {}", poem.source), setting);
        }
        if centred {
            screen = screen.fill();
        }
        screen = poem_controls(screen, page, count, "poem-previous", "poem-next");
        self.with_poem_menu(screen, poem.title)
            .build()
            .with_auto_hidden_top_bar(true)
    }

    /// The panel opened from a poem.
    ///
    /// Making a card used to be a button under every page of every poem,
    /// which cost a line of verse on each one to offer something done once
    /// in a while.
    fn with_poem_menu(&self, screen: ScreenBuilder, title: &str) -> ScreenBuilder {
        if !self.poem_menu {
            return screen;
        }
        let favorite = self.is_favorite();
        // A refused favourite is said here, beside the heart it undid. A
        // fetched poem already carries it on its page.
        let refused = self
            .notice
            .as_deref()
            .filter(|notice| notice.contains("favourite") && self.current_online().is_none());
        screen.modal(title.to_owned(), |panel| {
            // The heart sits where its state can be drawn: in a row of
            // controls it is filled for a favourite. In the bar it looked the
            // same either way, and only a label nobody sees changed.
            let panel = panel
                .controls(
                    1,
                    [(
                        "favorite",
                        if favorite {
                            "Remove favorite"
                        } else {
                            "Favorite"
                        },
                        Glyph::Heart,
                    )],
                )
                .control_on("favorite", favorite);
            let panel = match refused {
                Some(notice) => panel.banner(BannerLevel::Attention, notice),
                None => panel,
            };
            panel.outlined_button("card", "Make a quote card")
        })
    }

    /// Which lines go on which page, measured against the panel, and the size
    /// they are set at.
    ///
    /// Each page is filled by laying it out and keeping whatever still fits,
    /// a whole stanza at a time, so the measure is the page the reader will
    /// see rather than an estimate of it. The estimate this replaced held a
    /// line back for the attribution, charged every gap between stanzas a
    /// whole line, and moved a stanza that did not fit the remainder to the
    /// next page: Hope, twelve lines in three stanzas, came out as two pages
    /// with four lines on the second and the bottom half of the first empty.
    ///
    /// A poem that fits one page is measured as the one page it is, without
    /// the page-position strip a longer poem carries. Measured as the first
    /// page of two, a sonnet lost its closing couplet to a strip it would
    /// never have had, and read eleven lines and then three. If the poem fits
    /// only at the reader's own size rather than a step above it, it is set
    /// at their size: a sonnet whole is worth more than a sonnet large.
    ///
    /// A stanza is only split when it is taller than a page on its own, which
    /// a long one is at the largest text sizes, and then line by line so
    /// nothing is lost.
    fn poem_pages(&self, context: &Context) -> Measured {
        let metrics = context.metrics();
        if let Some((poem, measured, layout)) = self.poem_layout.borrow().as_ref() {
            if *poem == self.poem && *measured == metrics {
                return layout.clone();
            }
        }
        let layout = self.measure_poem_pages(context);
        *self.poem_layout.borrow_mut() = Some((self.poem, metrics, layout.clone()));
        layout
    }

    fn page_fits(context: &Context, screen: &Screen) -> bool {
        let metrics = context.metrics();
        // Keep short poems together at the normal size. At larger sizes
        // a turn can strand the last lines under the page number.
        Self::fits_panel(
            metrics,
            screen,
            screen.auto_hide_top_bar && metrics.text_scale.percent() > 100,
        )
    }

    fn fits_panel(metrics: kobo_ui::DisplayMetrics, screen: &Screen, check_turn: bool) -> bool {
        let chrome =
            kobo_sdk::Chrome::for_screen(screen, false, kobo_sdk::Chrome::measuring(true).status);
        let fits = |panel| screen.diagnostics(&panel, &chrome).issues.is_empty();
        fits(metrics) && (!check_turn || fits(metrics.oriented(kobo_ui::Orientation::Landscape)))
    }

    fn measure_poem_pages(&self, context: &Context) -> Measured {
        let poem = CORPUS[self.poem];
        let whole = poem.runs();
        let scale = poem_scale(context);
        let setting = VerseSetting::measure(context, scale, poem.stanzas);
        let fits_whole = |size, style| {
            Self::page_fits(context, &self.poem_page_screen(&whole, 0, 1, size, style))
        };
        let fits_larger = fits_whole(scale, setting);
        let own = context.metrics().text_scale;
        // Give back the extra size step if it costs a page or wraps a line
        // that would otherwise fit beside the initial.
        if scale != own && (!fits_larger || setting.indent_em == 0) {
            let smaller = VerseSetting::measure(context, own, poem.stanzas);
            if (!fits_larger || smaller.indent_em > 0) && fits_whole(own, smaller) {
                return (own, vec![whole], smaller);
            }
        }
        if fits_larger {
            return (scale, vec![whole], setting);
        }
        // Measured as a page of a longer poem, with the page position and the
        // attribution both present, so a page that fits here fits wherever it
        // lands.
        let fits = |runs: &[VerseRun], first: bool| {
            Self::page_fits(
                context,
                &self.poem_page_screen(runs, usize::from(!first), 2, scale, setting),
            )
        };
        let mut pages: Vec<Vec<VerseRun>> = Vec::new();
        let mut current: Vec<VerseRun> = Vec::new();
        for (stanza, lines) in poem.stanzas.iter().enumerate() {
            let mut from = 0;
            while from < lines.len() {
                let first = pages.is_empty();
                let mut whole = current.clone();
                whole.push(VerseRun {
                    stanza,
                    from,
                    to: lines.len(),
                });
                if fits(&whole, first) {
                    current = whole;
                    break;
                }
                if !current.is_empty() {
                    pages.push(std::mem::take(&mut current));
                    continue;
                }
                // Alone on a page and still too tall: take as many lines as
                // fit, and never fewer than one, so the poem always moves on.
                let mut to = from + 1;
                while to < lines.len()
                    && fits(
                        &[VerseRun {
                            stanza,
                            from,
                            to: to + 1,
                        }],
                        first,
                    )
                {
                    to += 1;
                }
                // Shared out evenly over the pages it needs, rather than
                // filling the first and leaving the last with a couplet. Every
                // share is no longer than what was just measured to fit.
                let left = lines.len() - from;
                let share = left.div_ceil(left.div_ceil(to - from));
                let to = from + share;
                pages.push(vec![VerseRun { stanza, from, to }]);
                from = to;
            }
        }
        if !current.is_empty() {
            pages.push(current);
        }
        // Packed as the first of several, a page carries no attribution. It
        // only comes out as one page when the whole poem did not fit as one,
        // with its attribution, so the last stanza (or, alone, the last line)
        // goes over, rather than be drawn under the attribution it left no
        // room for.
        if pages.len() == 1 {
            let page = &mut pages[0];
            let moved = if page.len() > 1 {
                page.pop()
            } else {
                page.first_mut()
                    .filter(|run| run.to - run.from > 1)
                    .map(|run| {
                        run.to -= 1;
                        VerseRun {
                            stanza: run.stanza,
                            from: run.to,
                            to: run.to + 1,
                        }
                    })
            };
            pages.extend(moved.map(|run| vec![run]));
        }
        if pages.is_empty() {
            pages.push(vec![VerseRun {
                stanza: 0,
                from: 0,
                to: poem.stanzas.first().map_or(0, |lines| lines.len()),
            }]);
        }
        (scale, pages, setting)
    }

    fn online_prefix(
        &self,
        context: &Context,
        poem: &OnlinePoem,
        page: usize,
        count: usize,
        setting: VerseSetting,
    ) -> ScreenBuilder {
        let today = self.view == View::Today;
        let mut screen = ScreenBuilder::new("verses-online").top_bar(if today {
            "Today's poem".to_owned()
        } else {
            context.clamped_row(&poem.author, 1, false)
        });
        screen = if today {
            screen.top_bar_glyph("browse", "Browse", Glyph::Grid)
        } else {
            screen.top_bar_glyph("more-by-author", "More by this poet", Glyph::Person)
        };
        if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, notice);
        }
        screen = screen.reading(true);
        if count == 1 {
            screen = screen.fill();
        }
        if page == 0 {
            screen = screen.verse_head(
                &context.clamped_row(&poem.title, 2, true),
                &context.clamped_row(&poem.author, 2, false),
                setting,
            );
        }
        screen
    }

    fn online_setting(context: &Context, poem: &OnlinePoem) -> VerseSetting {
        let stanzas: Vec<Vec<&str>> = poem
            .lines
            .split(|line| line.trim().is_empty())
            .filter(|stanza| !stanza.is_empty())
            .map(|stanza| stanza.iter().map(String::as_str).collect())
            .collect();
        let stanzas: Vec<&[&str]> = stanzas.iter().map(Vec::as_slice).collect();
        VerseSetting::measure(context, context.metrics().text_scale, &stanzas)
    }

    fn online_page_screen(
        &self,
        context: &Context,
        poem: &OnlinePoem,
        lines: &[OnlineLine],
        page: usize,
        count: usize,
        setting: VerseSetting,
    ) -> Screen {
        let mut screen = self.online_prefix(context, poem, page, count, setting);
        screen = set_online_verse(screen, lines, setting, page == 0);
        if page + 1 == count {
            screen = screen.verse_note("From PoetryDB", setting);
        }
        if count == 1 {
            screen = screen.fill();
        }
        screen = poem_controls(screen, page, count, "online-previous", "online-next");
        // A fetched poem makes a card as a bundled one does: today's poem
        // used to lose the card the day it began to come from PoetryDB.
        self.with_poem_menu(screen, &poem.title)
            .build()
            .with_auto_hidden_top_bar(true)
    }

    /// Keep verse lines and stanza gaps, measuring the same rich-text nodes
    /// the reader sees. Cache the result so each page turn stays cheap.
    ///
    /// A poem that fits one page is one page, measured as that page rather
    /// than as the first of several. Otherwise a stanza moves to the next
    /// page whole when it does not fit the rest of this one, and is cut line
    /// by line only when it is taller than a page by itself. Filling every
    /// page to the last line it could hold set the closing couplet of a
    /// sonnet on a page of its own.
    fn online_pages(&self, context: &Context, poem: &OnlinePoem) -> OnlinePages {
        self.online_layout(context, poem).0
    }

    fn online_layout(&self, context: &Context, poem: &OnlinePoem) -> (OnlinePages, VerseSetting) {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        poem.hash(&mut hash);
        self.notice.hash(&mut hash);
        let key = hash.finish();
        if let Some((metrics, saved_key, pages, setting)) = self.online_layout.borrow().as_ref() {
            if *metrics == context.metrics() && *saved_key == key {
                return (pages.clone(), *setting);
            }
        }
        let metrics = context.metrics();
        let setting = Self::online_setting(context, poem);
        let mut pending = online_lines(poem);
        let all: Vec<OnlineLine> = pending.iter().cloned().collect();
        if !all.is_empty()
            && Self::page_fits(
                context,
                &self.online_page_screen(context, poem, &all, 0, 1, setting),
            )
        {
            let pages = vec![all];
            *self.online_layout.borrow_mut() = Some((metrics, key, pages.clone(), setting));
            return (pages, setting);
        }
        // Each page is the page the reader will see, laid out and kept while
        // it fits, a stanza at a time. The estimate this replaced measured
        // every line as a screen of its own, top margin and all, at the
        // default leading rather than the verse's, and charged a gap per line
        // where the page has one per stanza. Every line came out taller than
        // it is drawn, and a poem of five short stanzas was set two to a
        // page over three pages, each half empty.
        let candidate = |lines: &[OnlineLine], first: bool| {
            self.online_page_screen(context, poem, lines, usize::from(!first), 2, setting)
        };
        let mut pages: Vec<Vec<OnlineLine>> = Vec::new();
        let mut page: Vec<OnlineLine> = Vec::new();
        let mut stanza: Vec<OnlineLine> = Vec::new();
        while let Some(line) = pending.pop_front() {
            stanza.push(line);
            if pending.front().is_some_and(|next| !next.stanza_start) {
                continue;
            }
            // A whole stanza, onto this page if it fits, or the next.
            let mut rest: std::collections::VecDeque<OnlineLine> =
                std::mem::take(&mut stanza).into();
            let placed = loop {
                if let Some(first) = rest.front_mut() {
                    first.stanza_start = !page.is_empty();
                }
                let mut whole = page.clone();
                whole.extend(rest.iter().cloned());
                if Self::page_fits(context, &candidate(&whole, pages.is_empty())) {
                    page = whole;
                    break true;
                }
                if page.is_empty() {
                    break false;
                }
                pages.push(std::mem::take(&mut page));
            };
            // Taller than a page by itself: line by line, splitting a line
            // only when it is too long to stand on an empty page.
            if !placed {
                while let Some(mut line) = rest.pop_front() {
                    line.stanza_start = line.stanza_start && !page.is_empty();
                    let mut more = page.clone();
                    more.push(line.clone());
                    // A stanza that already spans pages can break at any
                    // line. Reserve room in both directions, even at 100%.
                    if Self::fits_panel(metrics, &candidate(&more, pages.is_empty()), true) {
                        page = more;
                    } else if !page.is_empty() {
                        pages.push(std::mem::take(&mut page));
                        line.stanza_start = false;
                        rest.push_front(line);
                    } else if let Some((left, right)) = split_online_line(&line.text, context) {
                        rest.push_front(OnlineLine {
                            text: right,
                            stanza_start: false,
                        });
                        rest.push_front(OnlineLine {
                            text: left,
                            stanza_start: false,
                        });
                    } else {
                        // One glyph that cannot be split further, on a panel
                        // too small for a single line under the heading.
                        pages.push(vec![line]);
                    }
                }
            }
        }
        if !page.is_empty() {
            pages.push(page);
        }
        spill_last_stanza(&mut pages);
        if pages.is_empty() {
            pages.push(Vec::new());
        }
        *self.online_layout.borrow_mut() = Some((metrics, key, pages.clone(), setting));
        (pages, setting)
    }

    fn online_poem(&self, context: &Context) -> Screen {
        let Some(poem) = self.current_online() else {
            return ScreenBuilder::new("verses-online")
                .top_bar("Verses")
                .splash(
                    Some(Glyph::Search),
                    "Choose a poem",
                    "Open one from Search.",
                )
                .build();
        };
        let (pages, setting) = self.online_layout(context, poem);
        let page = self.online_page.min(pages.len().saturating_sub(1));
        self.online_page_screen(context, poem, &pages[page], page, pages.len(), setting)
    }

    fn paged_poems(
        context: &Context,
        screen: ScreenBuilder,
        rows: &[PoemRow],
        page: usize,
    ) -> (Screen, usize) {
        let pages = Self::row_pages(context, &screen, rows);
        Self::page_of_poems(screen, rows, &pages, page)
    }

    /// Which rows land on which page, measured under the screen they are
    /// drawn on.
    fn row_pages(context: &Context, screen: &ScreenBuilder, rows: &[PoemRow]) -> Vec<Vec<usize>> {
        let labels = rows
            .iter()
            .map(|row| {
                (
                    row.section.as_deref(),
                    row.title.as_str(),
                    row.detail.as_str(),
                    row.trailing.as_str(),
                )
            })
            .collect::<Vec<_>>();
        context.paginate_rows_in_sections_with_trailing_under(
            &labels,
            false,
            kobo_sdk::Position::AtTheFoot,
            &screen.clone().build(),
        )
    }

    fn page_of_poems(
        screen: ScreenBuilder,
        rows: &[PoemRow],
        pages: &[Vec<usize>],
        page: usize,
    ) -> (Screen, usize) {
        let count = pages.len().max(1);
        let page = page.min(count - 1);
        let visible = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        let mut screen = screen;
        // Keep rows from each group in one node, so their separators match the
        // SDK's section-aware measurement exactly.
        let mut start = 0;
        while start < visible.len() {
            let first = &rows[visible[start]];
            if let Some(section) = &first.section {
                screen = screen.section(section);
            }
            let end = ((start + 1)..visible.len())
                .find(|&i| rows[visible[i]].section.is_some())
                .unwrap_or(visible.len());
            screen = screen.rows_with_trailing(visible[start..end].iter().map(|&index| {
                let row = &rows[index];
                (
                    row.action.clone(),
                    row.title.clone(),
                    row.detail.clone(),
                    row.glyph,
                    row.trailing.clone(),
                )
            }));
            start = end;
        }
        if count > 1 {
            screen = screen
                .page_turns("list-previous", "list-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(count).unwrap_or(u16::MAX),
                );
        }
        (screen.build(), count)
    }

    fn browse(&self, context: &Context) -> (Screen, usize) {
        let mut screen = ScreenBuilder::new("verses-browse")
            .top_bar("Browse")
            .top_bar_glyph("search", "Search", Glyph::Search)
            .tabs(
                match self.shelf {
                    Shelf::Poems => 0,
                    Shelf::Poets => 1,
                },
                [("shelf-poems", "Poems"), ("shelf-poets", "Poets")],
            );
        if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, notice);
        }
        match self.shelf {
            Shelf::Poems => self.listed(context, screen, Listing::Poems, self.browse_page, || {
                self.browse_rows(context)
            }),
            Shelf::Poets => self.listed(context, screen, Listing::Poets, self.poets_page, || {
                Self::poet_rows(context)
            }),
        }
    }

    /// One poet's poems, by year, under the poet's name.
    fn poet_poems(&self, context: &Context) -> (Screen, usize) {
        let place = self.poet.min(poets().len().saturating_sub(1));
        let name = poets().get(place).map_or("", |(name, _)| name);
        let mut screen =
            ScreenBuilder::new("verses-poet").top_bar(context.clamped_row(name, 1, false));
        if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, notice);
        }
        self.listed(
            context,
            screen,
            Listing::Poet(place),
            self.poet_page,
            || {
                poets()
                    .get(place)
                    .map(|(_, poems)| poems.as_slice())
                    .unwrap_or_default()
                    .iter()
                    .map(|&index| {
                        let poem = CORPUS[index];
                        PoemRow {
                            section: None,
                            action: format!("poem-{index}"),
                            title: context.clamped_row(poem.title, 2, false),
                            detail: format!("{} · {}", poem.year, poem.tags),
                            glyph: Glyph::Note,
                            trailing: String::new(),
                        }
                    })
                    .collect()
            },
        )
    }

    /// Every poet once, with how many of their poems are here.
    fn poet_rows(context: &Context) -> Vec<PoemRow> {
        poets()
            .iter()
            .enumerate()
            .map(|(place, (name, poems))| {
                let count = match poems.len() {
                    1 => "1 poem".to_owned(),
                    count => format!("{count} poems"),
                };
                PoemRow {
                    section: None,
                    action: format!("poet-{place}"),
                    title: context.clamped_row_beside(name, &count, 2, false),
                    detail: String::new(),
                    glyph: Glyph::Person,
                    trailing: count,
                }
            })
            .collect()
    }

    /// A page of one of the shelf's lists, measured once for the panel, the
    /// favourites and the notice rather than on every page turn.
    fn listed(
        &self,
        context: &Context,
        screen: ScreenBuilder,
        listing: Listing,
        page: usize,
        rows: impl FnOnce() -> Vec<PoemRow>,
    ) -> (Screen, usize) {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.saved.favorites.hash(&mut hash);
        self.saved.online_favorites.hash(&mut hash);
        self.notice.hash(&mut hash);
        let key = hash.finish();
        let metrics = context.metrics();
        let measured = matches!(
            self.browse_layout.borrow().get(&listing),
            Some((was, saved_key, _, _)) if *was == metrics && *saved_key == key
        );
        if !measured {
            let rows = rows();
            let pages = Self::row_pages(context, &screen, &rows);
            let mut layouts = self.browse_layout.borrow_mut();
            // One poet's list at a time: the one before is not coming back
            // often enough to be worth keeping.
            layouts.retain(|kept, _| !matches!(kept, Listing::Poet(_)));
            layouts.insert(listing, (metrics, key, rows, pages));
        }
        let layouts = self.browse_layout.borrow();
        let (rows, pages) = layouts
            .get(&listing)
            .map_or((&[][..], &[][..]), |(_, _, rows, pages)| {
                (rows.as_slice(), pages.as_slice())
            });
        Self::page_of_poems(screen, rows, pages, page)
    }

    /// Favourites first, then every poem on the shelf.
    fn browse_rows(&self, context: &Context) -> Vec<PoemRow> {
        let mut rows = self
            .saved
            .favorites
            .iter()
            .filter_map(|id| {
                CORPUS
                    .iter()
                    .position(|poem| poem.id == id.as_str())
                    .map(|index| {
                        let poem = CORPUS[index];
                        PoemRow {
                            section: None,
                            action: format!("poem-{index}"),
                            title: context.clamped_row(poem.title, 2, false),
                            detail: poem.author.into(),
                            glyph: Glyph::Heart,
                            trailing: String::new(),
                        }
                    })
            })
            .collect::<Vec<_>>();
        rows.extend(
            self.saved
                .online_favorites
                .iter()
                .enumerate()
                .map(|(index, poem)| PoemRow {
                    section: None,
                    action: format!("saved-online-{index}"),
                    title: context.clamped_row(&poem.title, 2, false),
                    detail: poem.author.clone(),
                    glyph: Glyph::Heart,
                    trailing: String::new(),
                }),
        );
        if let Some(first) = rows.first_mut() {
            first.section = Some("Favorites".to_owned());
        }
        // By poet, so the shelf reads like the contents of an anthology and
        // a reader after Keats finds his two together. In the order the
        // poems were written down it was seven pages to search by eye.
        let mut by_poet: Vec<usize> = (0..CORPUS.len()).collect();
        by_poet.sort_by_key(|index| (surname(CORPUS[*index].author), CORPUS[*index].year));
        rows.extend(by_poet.iter().enumerate().map(|(place, &index)| {
            let poem = CORPUS[index];
            PoemRow {
                section: (place == 0).then(|| "Poems".to_owned()),
                action: format!("poem-{index}"),
                title: context.clamped_row(poem.title, 2, false),
                detail: format!("{} · {}", poem.author, poem.tags),
                glyph: Glyph::Note,
                trailing: String::new(),
            }
        }));
        rows
    }

    /// What the search box asks for, which follows where the search looks.
    const fn search_prompt(&self) -> &'static str {
        match self.scope {
            Scope::Anything => "A title, a poet, or a line you remember",
            Scope::Title => "A poem's title",
            Scope::Poet => "A poet's name",
            Scope::Line => "Words from a line",
        }
    }

    /// Where a search looks, which poets to start from, and the box that
    /// raises the reader's keyboard.
    ///
    /// The box is a field rather than keys on this screen: the scope and the
    /// suggested poets are taps, and a search that needs neither typing nor
    /// a third of the panel given to keys should not pay for them.
    fn search(&self) -> Screen {
        let mut screen = ScreenBuilder::new("verses-search").top_bar("Search poetry");
        if self.entry.is_open() {
            return screen
                .text_entry(&self.entry, self.search_prompt(), "Search")
                .build();
        }
        if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, notice.clone());
        }
        let selected = Scope::ALL
            .iter()
            .position(|&(scope, _, _)| scope == self.scope)
            .unwrap_or(0);
        screen = screen
            .segmented(
                selected,
                Scope::ALL.iter().map(|&(_, name, label)| (name, label)),
            )
            .field(SEARCH_FIELD, "", self.search_prompt());
        // Somewhere to start: the whole of PoetryDB is behind this box and an
        // empty one says nothing about it.
        screen
            .section("Poets to start with")
            .chips(
                SUGGESTED_POETS
                    .iter()
                    .map(|poet| (format!("suggest-{poet}"), *poet, false)),
            )
            .build()
    }

    fn results(&self, context: &Context) -> (Screen, usize) {
        let mut screen = ScreenBuilder::new("verses-results")
            .top_bar("Search")
            .top_bar_glyph("search", "New search", Glyph::Search);
        if self.task.is_some() {
            return (
                screen
                    .activity(
                        if matches!(self.pending, Some(Pending::Open(_))) {
                            "Opening poem…"
                        } else {
                            "Searching poetry…"
                        },
                        None,
                    )
                    .build(),
                1,
            );
        }
        if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, notice);
        }
        if self.results.is_empty() {
            let (title, advice) = if self.too_many {
                (
                    "More than 500 poems match",
                    "Add another word, or choose Title, Poet or Line.",
                )
            } else {
                ("No poems found", "Try a poet, title, or memorable line.")
            };
            return (screen.splash(Some(Glyph::Search), title, advice).build(), 1);
        }
        // Grouped by poet, the way an anthology's contents are, so a search
        // for a word that several poets used reads as who used it rather than
        // as a list where the poet is the small print under every title.
        //
        // The poet whose poem is called what was searched for comes first,
        // and that poem first among theirs. In the order of poets' names, a
        // search for "the raven" opened on three poems by Christopher Smart
        // that mention a raven, and Poe's was fourth.
        let rank: Vec<u8> = self
            .results
            .iter()
            .map(|poem| title_rank(&poem.title, &self.query))
            .collect();
        let mut best: std::collections::HashMap<&str, u8> = std::collections::HashMap::new();
        for (poem, rank) in self.results.iter().zip(&rank) {
            let kept = best.entry(poem.author.as_str()).or_insert(*rank);
            *kept = (*kept).min(*rank);
        }
        let mut order: Vec<usize> = (0..self.results.len()).collect();
        order.sort_by(|&a, &b| {
            let (poem_a, poem_b) = (&self.results[a], &self.results[b]);
            best[poem_a.author.as_str()]
                .cmp(&best[poem_b.author.as_str()])
                .then_with(|| poem_a.author.cmp(&poem_b.author))
                .then_with(|| rank[a].cmp(&rank[b]))
                .then_with(|| natural_order(&poem_a.title, &poem_b.title))
        });
        let mut previous: Option<&str> = None;
        let rows = order
            .into_iter()
            .map(|index| {
                let poem = &self.results[index];
                let first = previous != Some(poem.author.as_str());
                previous = Some(poem.author.as_str());
                PoemRow {
                    section: first.then(|| poem.author.clone()),
                    action: format!("result-{index}"),
                    title: context.clamped_row(&poem.title, 2, false),
                    detail: if poem.linecount.trim().is_empty() {
                        String::new()
                    } else {
                        format!(
                            "{} lines · {}",
                            poem.linecount.trim(),
                            reading_time(&poem.linecount)
                        )
                    },
                    glyph: Glyph::Note,
                    trailing: String::new(),
                }
            })
            .collect::<Vec<_>>();
        screen = screen.secondary(format!(
            "{} for \u{201c}{}\u{201d}",
            match self.results.len() {
                1 => "1 poem".to_owned(),
                count => format!("{count} poems"),
            },
            self.query
        ));
        Self::paged_poems(context, screen, &rows, self.results_page)
    }

    fn turn_list(&mut self, context: &Context, forward: bool) {
        let count = match self.view {
            View::Browse => self.browse(context).1,
            View::Poet => self.poet_poems(context).1,
            View::Results => self.results(context).1,
            _ => return,
        };
        let page = match (self.view, self.shelf) {
            (View::Browse, Shelf::Poems) => &mut self.browse_page,
            (View::Browse, Shelf::Poets) => &mut self.poets_page,
            (View::Poet, _) => &mut self.poet_page,
            _ => &mut self.results_page,
        };
        let last = count.saturating_sub(1);
        *page = if forward {
            page.saturating_add(1).min(last)
        } else {
            (*page).min(last).saturating_sub(1)
        };
    }

    fn turn_online(&mut self, context: &Context, forward: bool) {
        let Some(poem) = self.current_online() else {
            return;
        };
        let last = self.online_pages(context, poem).len().saturating_sub(1);
        self.online_page = if forward {
            self.online_page.saturating_add(1).min(last)
        } else {
            self.online_page.min(last).saturating_sub(1)
        };
    }

    fn cancel_request(&mut self, context: &mut Context) {
        if let Some(task) = self.task.take() {
            context.cancel(task);
        }
        self.pending = None;
    }

    fn screen(&self, context: &Context) -> Screen {
        match self.view {
            View::Today if self.daily_poem().is_some() => self.online_poem(context),
            View::Today | View::Reading => self.local_poem(context),
            // The export's own screen: what is being written, where it goes,
            // and a way to try again if the computer is not listening.
            View::Card => self.export.as_ref().map_or_else(
                || self.local_poem(context),
                |export| self.card_screen(export),
            ),
            View::Browse => self.browse(context).0,
            View::Poet => self.poet_poems(context).0,
            View::Search => self.search(),
            View::Results => self.results(context).0,
            View::Online => self.online_poem(context),
        }
    }

    fn save(&mut self, context: &mut Context) {
        match serde_json::to_vec(&self.saved) {
            Ok(bytes) => {
                self.saving = true;
                context.store().save(SETTINGS, bytes);
            }
            Err(_) => {
                self.notice = Some("This favourite could not be written. Try again.".to_owned());
            }
        }
    }

    fn show(&self, context: &mut Context) {
        let screen = self
            .screen(context)
            .with_own_back(self.poem_menu || !matches!(self.view, View::Today));
        context.set_screen(screen);
    }

    fn begin_search(&mut self, context: &mut Context, query: &str, scope: Scope) {
        if query.trim().is_empty() {
            self.notice = Some("Type something to search for.".into());
            return;
        }
        self.cancel_request(context);
        self.notice = Some("Searching…".into());
        self.results.clear();
        self.online = None;
        self.online_page = 0;
        self.results_page = 0;
        self.view = View::Results;
        query.trim().clone_into(&mut self.query);
        self.too_many = false;
        self.task = context.spawn(search_task(query.trim(), scope));
        self.pending = self.task.map(|_| Pending::Search);
        if self.task.is_none() {
            self.notice = Some("Search is busy. Try again in a moment.".into());
        }
    }

    /// The card a reader takes away: the poem, its poet, and where the text
    /// came from, drawn as the panel would draw it.
    ///
    /// A quote with no attribution is the thing the internet is already full
    /// of. Everything here is public domain and says which edition it was
    /// taken from, so a card can be passed on without stripping the poem of
    /// its provenance on the way.
    ///
    /// The title sits above the verse rather than over it. A reading page
    /// draws its bar over the page because the shell puts the bar away, but a
    /// card is drawn whole into a picture, bar and all: set that way, a card
    /// hid its first line under its own title and opened on the wrapped end
    /// of it. What no longer fits under the title comes off the foot of the
    /// card, a whole line of verse at a time.
    fn quote_card(&self, context: &Context) -> Screen {
        if let Some(poem) = self.current_online().filter(|_| self.card_from_online()) {
            let (pages, setting) = self.online_layout(context, poem);
            let page = self.online_page.min(pages.len().saturating_sub(1));
            let lines = &pages[page];
            let opens = page == 0;
            let card = |shown: usize| {
                let screen = ScreenBuilder::new("verses-card")
                    .fill()
                    .reading(true)
                    .verse_head(
                        &context.clamped_row(&poem.title, 1, false),
                        &context.clamped_row(&poem.author, 1, false),
                        setting,
                    );
                set_online_verse(screen, &lines[..shown], setting, opens)
                    .verse_note("From PoetryDB", setting)
                    .fill()
                    .build()
            };
            return Self::fitted_card(context, lines.len(), card);
        }
        let poem = CORPUS[self.poem];
        let (scale, pages, setting) = self.poem_pages(context);
        let page = self.poem_page.min(pages.len().saturating_sub(1));
        // The card is a picture of the poem, so it is set at the size the poem
        // is set at. It also shares the poem's pagination, and pagination is
        // measured at that size: a card measured at one size and drawn at
        // another breaks its lines where the poem does not.
        let runs = &pages[page];
        let total: usize = runs.iter().map(|run| run.to - run.from).sum();
        let card = |shown: usize| {
            let mut screen = ScreenBuilder::new("verses-card")
                .fill()
                .reading(true)
                .text_scale(scale)
                .verse_head(
                    poem.title,
                    &format!("{} · {}", poem.author, poem.year),
                    setting,
                );
            screen = set_verse(screen, poem, &first_lines(runs, shown), setting);
            screen.verse_note(poem.source, setting).fill().build()
        };
        Self::fitted_card(context, total, card)
    }

    /// The card with as many of the page's lines as leave room for whose
    /// poem it is and where it came from.
    ///
    /// A page of verse fills the panel, and the card sets the same page with
    /// two lines of attribution under it, so a full page loses its last
    /// lines rather than its provenance.
    fn fitted_card(context: &Context, lines: usize, card: impl Fn(usize) -> Screen) -> Screen {
        let whole = card(lines);
        if Self::page_fits(context, &whole) {
            return whole;
        }
        // Fewer lines never fit worse, so the most that fit is found by
        // halving rather than by measuring the card once per line.
        let (mut fits, mut over) = (0, lines);
        while over - fits > 1 {
            let middle = (fits + over) / 2;
            if Self::page_fits(context, &card(middle)) {
                fits = middle;
            } else {
                over = middle;
            }
        }
        card(fits.max(1))
    }

    /// The card being saved: the card itself, the poem it came from, and
    /// where the copy is going.
    ///
    /// Until the copy is ready, and if it fails, the export's own screen
    /// says what is happening and offers to try again.
    fn card_screen(&self, export: &kobo_sdk::exports::Export) -> Screen {
        let Some((picture, poem)) = self.card.as_ref().filter(|_| export.is_ready()) else {
            return export.screen();
        };
        let mut screen = ScreenBuilder::new("verses-card")
            .top_bar("Quote card")
            .owns_back(true);
        if let Some(picture) = picture {
            screen = screen.picture(*picture, CARD_PREVIEW_MM);
        }
        screen
            .text(poem.clone())
            .secondary(
                "Saved for your computer. Open Cobalt there to receive it. The card stays on \
                 this reader too.",
            )
            .build()
    }

    /// Draws the card and offers it to a paired computer.
    fn export_card(&mut self, context: &mut Context) {
        let metrics = context.metrics();
        let Ok(width) = usize::try_from(metrics.width) else {
            return;
        };
        let Ok(height) = usize::try_from(metrics.height) else {
            return;
        };
        let card = self.quote_card(context);
        let mut surface = kobo_ui::Surface::new(width, height);
        kobo_ui::render_with(
            &card,
            &metrics,
            &kobo_ui::Chrome::default(),
            &mut surface,
            None,
        );
        let picture = kobo_image::encode_png_grey(
            u32::try_from(metrics.width).unwrap_or(0),
            u32::try_from(metrics.height).unwrap_or(0),
            &surface.pixels,
        );
        let (title, author) = match self.current_online().filter(|_| self.card_from_online()) {
            Some(poem) => (poem.title.clone(), poem.author.clone()),
            None => (
                CORPUS[self.poem].title.to_owned(),
                CORPUS[self.poem].author.to_owned(),
            ),
        };
        let name = format!("{title} by {author}");
        // The card itself, at a size that leaves room for what is said
        // about it. Saving one used to show its file name and size and
        // nothing of what had been made.
        let shown = kobo_image::Picture::from_grey(
            u32::try_from(metrics.width).unwrap_or(0),
            u32::try_from(metrics.height).unwrap_or(0),
            surface.pixels.clone(),
        )
        .and_then(|picture| picture.fit(CARD_PREVIEW_WIDTH, CARD_PREVIEW_HEIGHT))
        .ok()
        .and_then(|picture| {
            let (width, height) = (picture.width(), picture.height());
            context.put_picture(CARD_PREVIEW, width, height, picture.into_grey())
        });
        self.card = Some((shown, format!("{title}, {author}")));
        match picture
            .map_err(|error| format!("{error:?}"))
            .and_then(|bytes| {
                kobo_sdk::exports::Export::new(&name, kobo_sdk::exports::Format::Png, bytes)
            }) {
            Ok(mut export) => {
                export.begin(context);
                self.export = Some(export);
                self.card_from = self.view;
                self.view = View::Card;
            }
            Err(reason) => {
                context.log(
                    kobo_sdk::LogLevel::Warn,
                    format!("the quote card was refused: {reason}"),
                );
                self.notice = Some("This card could not be prepared.".to_owned());
            }
        }
    }

    /// Moves the Today screen on if the reader's day has changed.
    fn advance_day(&mut self, clock: &dyn Clock) {
        let Some(date) = clock.now().ok().and_then(Snapshot::date) else {
            return;
        };
        let today = (date.year, date.month, date.day);
        if self.day == Some(today) {
            return;
        }
        self.day = Some(today);
        if self.view == View::Today {
            self.poem = daily_index(date.year, date.month, date.day);
            self.poem_page = 0;
        }
    }

    /// Whether the card being made is of a fetched poem rather than a bundled
    /// one: the screen it was asked for from shows one.
    fn card_from_online(&self) -> bool {
        let from = if self.view == View::Card {
            self.card_from
        } else {
            self.view
        };
        from == View::Online || (from == View::Today && self.daily_poem().is_some())
    }

    /// Today's poem from `PoetryDB`, if one has arrived for today.
    fn daily_poem(&self) -> Option<&OnlinePoem> {
        self.saved
            .daily
            .as_ref()
            .filter(|daily| Some(daily.day) == self.day)
            .map(|daily| &daily.poem)
    }

    /// Writes the wallpaper once a day, and again when the day's own poem
    /// arrives. Nothing is said when it cannot be kept: the reader goes on
    /// showing the pages it has.
    fn offer_wallpaper(&mut self, context: &mut Context) {
        let Some(day) = self.day.filter(|_| self.loaded) else {
            return;
        };
        let from = (day, self.daily_poem().is_some());
        let Ok(now) = reader_clock().now() else {
            return;
        };
        if self.wallpaper != Some(from) {
            context.offer_wallpaper(&wallpaper(now, self.daily_poem()));
            self.wallpaper = Some(from);
        }
    }

    /// Whether today's poem is on screen, itself or as the card made of it.
    fn showing_today(&self) -> bool {
        self.view == View::Today || (self.view == View::Card && self.card_from == View::Today)
    }

    /// Moves to `view`, starting today's poem at its first page when the
    /// reader comes to it from somewhere else.
    ///
    /// Today's poem and a poem opened from a search turn on the same page
    /// cursor, so arriving at Today from a searched poem's fifth page used to
    /// open today's poem at its fifth page too. Coming back from today's own
    /// card is not arriving from somewhere else, and keeps its page.
    fn arrive_at(&mut self, view: View) {
        if view == View::Today && !self.showing_today() {
            self.online_page = 0;
        }
        self.view = view;
    }

    /// The fetched poem on screen: today's, or one opened from a search.
    fn current_online(&self) -> Option<&OnlinePoem> {
        if self.showing_today() {
            self.daily_poem()
        } else {
            self.online.and_then(|index| self.results.get(index))
        }
    }

    /// Asks for today's poem once the shelf has loaded and the day has none.
    /// Offline it simply fails, and the day keeps its bundled poem.
    fn fetch_daily(&mut self, context: &mut Context) {
        let Some(day) = self.day else { return };
        if !self.loaded || self.daily_task.is_some() || self.daily_poem().is_some() {
            return;
        }
        self.daily_task = context.spawn(daily_task(day));
    }

    /// Whether the poem on screen is a favourite.
    fn is_favorite(&self) -> bool {
        match self.current_online() {
            Some(poem) => self
                .saved
                .online_favorites
                .iter()
                .any(|saved| saved.title == poem.title && saved.author == poem.author),
            None => self.saved.favorites.contains(CORPUS[self.poem].id),
        }
    }

    fn toggle_favorite(&mut self) {
        if self.view == View::Online || (self.view == View::Today && self.daily_poem().is_some()) {
            let Some(poem) = self.current_online().cloned() else {
                return;
            };
            if let Some(saved) = self
                .saved
                .online_favorites
                .iter()
                .position(|saved| saved.title == poem.title && saved.author == poem.author)
            {
                self.saved.online_favorites.remove(saved);
            } else {
                self.saved.online_favorites.push(poem);
            }
        } else {
            let id = CORPUS[self.poem].id;
            if !self.saved.favorites.remove(id) {
                self.saved.favorites.insert(id.to_owned());
            }
        }
    }
}

/// Whether the service refused the search for matching too much.
///
/// It writes this status as a string and the "not found" one as a number.
fn too_many_matches(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|answer| {
        answer
            .get("status")
            .is_some_and(|status| status == "413" || status == 413)
    })
}

/// The poems a search found, or `None` for an answer that is not a search
/// answer at all.
///
/// The poetry service says it found nothing with a success and a body of
/// `{"status":404,"reason":"Not found"}` rather than an empty list. Read as a
/// broken answer, a search for a word no poem has said "Poetry search
/// couldn't open these results." over "No poems found".
fn search_results(bytes: &[u8]) -> Option<Vec<OnlinePoem>> {
    if let Ok(poems) = serde_json::from_slice::<Vec<OnlinePoem>>(bytes) {
        return Some(poems);
    }
    let answer = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
    (answer.get("status").and_then(serde_json::Value::as_u64) == Some(404)).then(Vec::new)
}

/// A title folded for comparing: lower case, with punctuation and runs of
/// space taken out, so "The Raven." and "the  raven" are the same title.
fn title_words(title: &str) -> String {
    title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// How closely a title answers a search: 0 when it is what was searched for,
/// 1 when it begins with it, 2 otherwise.
fn title_rank(title: &str, query: &str) -> u8 {
    let (title, query) = (title_words(title), title_words(query));
    if query.is_empty() {
        2
    } else if title == query {
        0
    } else if title.starts_with(&query) {
        1
    } else {
        2
    }
}

impl KoboApp for Verses {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(SETTINGS);
        self.show(context);
    }

    /// The blob a card is written into answers here rather than in `on_store`,
    /// which is where this first looked for it: the card sat on "saving and
    /// checking" for ever because nothing was listening on this hook.
    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(export) = self.export.as_mut() {
            if export.on_shelf(context, name, &result) {
                self.show(context);
            }
        }
    }

    /// The wallpaper's own answer is kept from [`Self::on_store`], where a
    /// refusal means a favourite was not kept.
    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != AppWallpaper::KEY {
            self.on_store(context, result);
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        // A card on its way out answers on its own keys. The settings key is
        // never handed to it: Todo emptied a list once by letting an export
        // claim the key that held the list.
        if let Some(export) = self.export.as_mut() {
            let key = match &result {
                StoreResult::Loaded { key, .. } | StoreResult::Saved { key } => key.clone(),
                _ => String::new(),
            };
            if key != SETTINGS && export.on_save(context, &key, &result) {
                self.show(context);
                return;
            }
        }
        // Storage answers every write, and a refusal is the one answer that
        // has to reach the reader: the favourite is not kept.
        match &result {
            StoreResult::Saved { key } if key == SETTINGS => {
                self.saving = false;
                self.writes = self.writes.saturating_sub(1);
                if self.writes == 0 {
                    self.before_write = None;
                }
                if self
                    .notice
                    .as_deref()
                    .is_some_and(|notice| notice.contains("favourite"))
                {
                    self.notice = None;
                }
            }
            StoreResult::Denied(_) => {
                self.saving = false;
                self.writes = 0;
                if let Some(saved) = self
                    .before_write
                    .take()
                    .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
                {
                    self.saved = saved;
                }
                self.notice = Some(
                    "This reader would not keep that favourite. Try marking it again.".to_owned(),
                );
            }
            _ => {}
        }
        if let StoreResult::Loaded {
            value: Some(bytes), ..
        } = result
        {
            if let Ok(saved) = serde_json::from_slice::<Saved>(&bytes) {
                self.saved = saved;
            } else if let Ok(legacy) = serde_json::from_slice::<LegacySaved>(&bytes) {
                // Positions in the shelf as it was then: Hope, The Tiger,
                // Ozymandias, in that order.
                const WAS: [&str; 3] = ["dickinson-hope", "blake-tiger", "shelley-ozymandias"];
                self.saved = Saved {
                    favorites: legacy
                        .favorites
                        .iter()
                        .filter_map(|position| WAS.get(*position).map(|id| (*id).to_owned()))
                        .collect(),
                    online_favorites: legacy.online_favorites,
                    sleep: legacy.sleep,
                    daily: None,
                };
            }
        }
        self.loaded = true;
        self.fetch_daily(context);
        self.offer_wallpaper(context);
        self.show(context);
    }

    #[allow(clippy::too_many_lines)]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.advance_day(reader_clock().as_ref());
        self.fetch_daily(context);
        self.offer_wallpaper(context);
        // The search box first: while it is open the runtime holds the panel,
        // and its answer arrives as an action like any other. Backing out of
        // it leaves the search screen as it was.
        if self.view == View::Search {
            if let Some(typing) = self.entry.handle(action) {
                if let Typing::Submitted(query) = typing {
                    self.begin_search(context, &query, self.scope);
                }
                self.show(context);
                return;
            }
        }
        if self.view == View::Search && action != ActionId::BACK {
            if let Some(&(scope, _, _)) = Scope::ALL
                .iter()
                .find(|(_, name, _)| action == action_id(name))
            {
                self.scope = scope;
            } else if let Some(poet) = SUGGESTED_POETS
                .iter()
                .find(|poet| action == action_id(&format!("suggest-{poet}")))
            {
                self.begin_search(context, poet, Scope::Poet);
            }
            self.show(context);
            return;
        }

        // Whatever is tapped next puts the poem's panel away; Back does only
        // that. On a single page the sides open it too.
        if std::mem::take(&mut self.poem_menu) && action == ActionId::BACK {
            self.show(context);
            return;
        }
        if action == action_id(POEM_MENU) {
            self.poem_menu = true;
            self.show(context);
            return;
        }
        if action == ActionId::BACK {
            self.cancel_request(context);
            self.notice = None;
            let back = match self.view {
                View::Online => self.online_from,
                View::Reading => self.reading_from,
                View::Poet | View::Results | View::Search => View::Browse,
                View::Card => {
                    self.export = None;
                    if self
                        .card
                        .take()
                        .is_some_and(|(picture, _)| picture.is_some())
                    {
                        context.drop_picture(CARD_PREVIEW);
                    }
                    self.card_from
                }
                _ => View::Today,
            };
            self.arrive_at(back);
        } else if action == action_id("today") {
            self.cancel_request(context);
            self.arrive_at(View::Today);
        } else if action == action_id("browse") {
            self.cancel_request(context);
            self.view = View::Browse;
        } else if action == action_id("search") {
            self.cancel_request(context);
            self.entry.close();
            self.notice = None;
            self.view = View::Search;
        } else if action == action_id("favorite") {
            // What storage last held, to put back if it refuses this write.
            if self.before_write.is_none() {
                self.before_write = serde_json::to_vec(&self.saved).ok();
            }
            self.writes += 1;
            self.toggle_favorite();
            self.save(context);
            // The heart is in the poem's panel; it stays open so the heart
            // can be seen to fill or empty.
            self.poem_menu = true;
        } else if action == action_id("more-by-author") {
            if let Some(index) = self.online {
                let author = self.results[index].author.clone();
                self.begin_search(context, &author, Scope::Poet);
            }
        } else if action == action_id("card")
            && matches!(self.view, View::Today | View::Reading | View::Online)
        {
            self.export_card(context);
        } else if action == action_id("export-confirm") || action == action_id("export-retry") {
            if let Some(export) = self.export.as_mut() {
                export.begin(context);
            }
        } else if action == action_id("list-next") {
            self.turn_list(context, true);
        } else if action == action_id("list-previous") {
            self.turn_list(context, false);
        } else if action == action_id("online-next") {
            self.turn_online(context, true);
        } else if action == action_id("online-previous") {
            self.turn_online(context, false);
        } else if action == action_id("poem-next") {
            let last = self.poem_pages(context).1.len().saturating_sub(1);
            self.poem_page = (self.poem_page + 1).min(last);
        } else if action == action_id("poem-previous") {
            self.poem_page = self.poem_page.saturating_sub(1);
        } else if action == action_id("shelf-poems") {
            self.shelf = Shelf::Poems;
        } else if action == action_id("shelf-poets") {
            self.shelf = Shelf::Poets;
        } else if let Some(place) =
            (0..poets().len()).find(|place| action == action_id(&format!("poet-{place}")))
        {
            self.poet = place;
            self.poet_page = 0;
            self.view = View::Poet;
        } else if let Some(index) =
            (0..CORPUS.len()).find(|index| action == action_id(&format!("poem-{index}")))
        {
            self.poem = index;
            self.poem_page = 0;
            self.reading_from = if self.view == View::Poet {
                View::Poet
            } else {
                View::Browse
            };
            self.view = View::Reading;
        } else if let Some(index) =
            (0..self.results.len()).find(|index| action == action_id(&format!("result-{index}")))
        {
            if self.task.is_some() {
                return;
            }
            self.online_page = 0;
            self.online_from = View::Results;
            if self.results[index].lines.is_empty() {
                self.notice = Some("Opening poem…".into());
                self.task = context.spawn(poem_task(&self.results[index].title));
                self.pending = self.task.map(|_| Pending::Open(index));
                if self.task.is_none() {
                    self.notice = Some("This poem is busy. Try again in a moment.".into());
                }
            } else {
                self.online = Some(index);
                self.view = View::Online;
            }
        } else if let Some(index) = (0..self.saved.online_favorites.len())
            .find(|index| action == action_id(&format!("saved-online-{index}")))
        {
            self.cancel_request(context);
            self.results = vec![self.saved.online_favorites[index].clone()];
            self.online = Some(0);
            self.online_page = 0;
            self.online_from = View::Browse;
            self.view = View::Online;
        }
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        match self.view {
            View::Browse | View::Poet | View::Results => self.turn_list(context, forward),
            View::Online => self.turn_online(context, forward),
            View::Today if self.daily_poem().is_some() => self.turn_online(context, forward),
            View::Today | View::Reading => {
                let last = self.poem_pages(context).1.len().saturating_sub(1);
                self.poem_page = if forward {
                    self.poem_page.saturating_add(1).min(last)
                } else {
                    self.poem_page.saturating_sub(1)
                };
            }
            _ => return,
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, id: TaskId, outcome: TaskOutcome) {
        if self.daily_task == Some(id) {
            self.daily_task = None;
            let fetched = match outcome {
                TaskOutcome::Completed(bytes) => serde_json::from_slice::<Vec<OnlinePoem>>(&bytes)
                    .ok()
                    .and_then(|poems| {
                        poems.into_iter().find(|poem| {
                            !poem.lines.is_empty() && poem.lines.len() <= MAX_DAILY_LINES
                        })
                    }),
                _ => None,
            };
            if let (Some(poem), Some(day)) = (fetched, self.day) {
                self.saved.daily = Some(DailyPoem { day, poem });
                // The cursor is shared with a poem opened from a search, and
                // this answer arrives whenever the network gets round to it.
                // Starting today's poem at its first page is right only when
                // today's poem is what the reader is looking at; anywhere
                // else it would throw a searched poem back to page one under
                // the reader's thumb.
                if self.showing_today() {
                    self.online_page = 0;
                }
                self.save(context);
                self.offer_wallpaper(context);
                self.show(context);
            }
            return;
        }
        if self.task != Some(id) {
            return;
        }
        self.task = None;
        let pending = self.pending.take();
        match outcome {
            TaskOutcome::Completed(bytes) => match pending {
                Some(Pending::Search) => self.searched(&bytes),
                Some(Pending::Open(index)) => {
                    if let Ok(mut poems) = serde_json::from_slice::<Vec<OnlinePoem>>(&bytes) {
                        if let Some(poem) = poems
                            .drain(..)
                            .find(|poem| poem.author == self.results[index].author)
                        {
                            self.results[index] = poem;
                            self.online = Some(index);
                            self.notice = None;
                            self.view = View::Online;
                        } else {
                            self.notice = Some("That poem isn't available right now.".into());
                        }
                    } else {
                        self.notice = Some("That poem couldn't be opened.".into());
                    }
                }
                None => {}
            },
            // A 404 from this service is its way of saying nothing matched, so
            // it is the one failure that is really an empty result.
            TaskOutcome::Failed(TaskError::NotFound) => {
                if matches!(pending, Some(Pending::Open(_))) {
                    self.notice = Some("That poem isn't available right now.".into());
                    self.view = View::Results;
                } else {
                    self.notice = None;
                    self.results.clear();
                    self.view = View::Results;
                }
            }
            // Anything else is the service, not the search. This used to land
            // with the empty result above, so a poetry service that was down
            // told readers there were no poems matching what they asked for.
            TaskOutcome::Failed(error) => {
                if matches!(pending, Some(Pending::Open(_))) {
                    self.notice = Some("That poem couldn't be opened.".into());
                    self.view = View::Results;
                } else {
                    self.notice = Some(
                        match error {
                            TaskError::Offline => {
                                "This reader is offline. Your shelf is still here."
                            }
                            TaskError::Unauthorized | TaskError::NoCredential => {
                                "The poetry service would not answer this reader."
                            }
                            TaskError::RateLimited(_) => {
                                "The poetry service asked us to wait. Your shelf is still here."
                            }
                            _ => "The poetry service is not answering. Your shelf is still here.",
                        }
                        .to_owned(),
                    );
                    self.view = View::Browse;
                }
            }
            TaskOutcome::Cancelled => {
                self.notice = None;
            }
        }
        self.show(context);
    }
}

fn online_lines(poem: &OnlinePoem) -> std::collections::VecDeque<OnlineLine> {
    let mut lines = std::collections::VecDeque::new();
    let mut stanza_start = false;
    for text in &poem.lines {
        if text.trim().is_empty() {
            stanza_start = true;
        } else {
            lines.push_back(OnlineLine {
                text: text.clone(),
                stanza_start,
            });
            stanza_start = false;
        }
    }
    lines
}

fn set_online_verse(
    mut screen: ScreenBuilder,
    lines: &[OnlineLine],
    setting: VerseSetting,
    opens_poem: bool,
) -> ScreenBuilder {
    let mut stanza: Vec<&str> = Vec::new();
    let mut after_break = false;
    let mut opens = opens_poem;
    for line in lines {
        if line.stanza_start && !stanza.is_empty() {
            screen = screen.stanza(&stanza, setting, opens, after_break);
            stanza.clear();
            opens = false;
            after_break = true;
        }
        stanza.push(&line.text);
    }
    if !stanza.is_empty() {
        screen = screen.stanza(&stanza, setting, opens, after_break);
    }
    screen
}

/// The first `lines` lines of a page's runs.
fn first_lines(runs: &[VerseRun], lines: usize) -> Vec<VerseRun> {
    let mut left = lines;
    let mut kept = Vec::new();
    for run in runs {
        if left == 0 {
            break;
        }
        let take = (run.to - run.from).min(left);
        kept.push(VerseRun {
            to: run.from + take,
            ..*run
        });
        left -= take;
    }
    kept
}

/// Pages and cards use the same setting, including across a stanza break.
fn set_verse(
    mut screen: ScreenBuilder,
    poem: Poem,
    runs: &[VerseRun],
    setting: VerseSetting,
) -> ScreenBuilder {
    for (index, run) in runs.iter().enumerate() {
        let lines = &poem.stanzas[run.stanza][run.from..run.to];
        let opens = run.stanza == 0 && run.from == 0;
        // A stanza carried over from the page before opens without the space.
        let after_break = index > 0 && run.from == 0;
        screen = screen.stanza(lines, setting, opens, after_break);
    }
    screen
}

/// One page of a fetched poem means it did not fit as one page with its
/// attribution, so its last stanza goes over rather than be drawn under the
/// attribution it left no room for.
fn spill_last_stanza(pages: &mut Vec<Vec<OnlineLine>>) {
    if pages.len() != 1 || pages[0].len() < 2 {
        return;
    }
    let page = &mut pages[0];
    let start = page
        .iter()
        .rposition(|line| line.stanza_start)
        .filter(|at| *at > 0)
        .unwrap_or(page.len() - 1);
    let mut rest = page.split_off(start);
    rest[0].stanza_start = false;
    pages.push(rest);
}

fn split_online_line(text: &str, context: &Context) -> Option<(String, String)> {
    let metrics = context.metrics();
    let lines = kobo_ui::with_text_scale(metrics.text_scale, || {
        kobo_ui::with_reading_scale(metrics.text_scale, || {
            kobo_ui::wrap_text_in(
                text,
                metrics.readable_width(),
                kobo_ui::FontSize::Body,
                kobo_ui::Face::Reading,
            )
        })
    });
    if lines.len() < 2 {
        return None;
    }
    let mut split = 0;
    for line in lines.iter().take(lines.len() / 2) {
        let start = text[split..].find(line)?;
        split += start + line.len();
    }
    (split > 0 && split < text.len()).then(|| {
        (
            text[..split].trim_end().to_owned(),
            text[split..].trim_start().to_owned(),
        )
    })
}

fn main() -> ExitCode {
    kobo_sdk::run("verses", Verses::default()).map_or_else(
        |error| {
            eprintln!("verses: {error}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::clock::ManualClock;
    use kobo_sdk::AppRunner;
    use kobo_ui::{Chrome, CLARA_BW_METRICS};

    #[test]
    fn daily_choice_is_deterministic_and_leap_day_safe() {
        assert_eq!(daily_index(2028, 2, 29), daily_index(2028, 2, 29));
        assert_ne!(daily_index(2026, 9, 1), CORPUS.len());
    }

    #[test]
    fn the_wallpaper_has_a_whole_poem_for_every_day_and_is_the_one_verses_opens() {
        let now = clock_on(2026, 12, 30).now().expect("a time");
        let written = wallpaper(now, None);
        assert_eq!(written.pages.len(), 120);
        assert_eq!(written.pages[0].date.as_deref(), Some("2026-12-30"));
        assert_eq!(written.pages[2].date.as_deref(), Some("2027-01-01"));
        assert_eq!(
            written.pages[0].heading,
            CORPUS[poem_for_today(&clock_on(2026, 12, 30))].title
        );
        for page in &written.pages {
            assert!(
                page.lines.len() <= AppWallpaper::MOST_LINES,
                "{}",
                page.heading
            );
        }
        let kept = written.encode();
        assert!(kept.len() < kobo_sdk::MAX_STORE_VALUE, "{}", kept.len());
        assert_eq!(AppWallpaper::decode(&kept), Some(written));
    }

    #[test]
    fn a_poem_fetched_for_today_is_on_todays_page_only_when_it_can_be_set_whole() {
        let now = clock_on(2026, 12, 30).now().expect("a time");
        let mut poem = OnlinePoem {
            title: "A Fetched Poem".into(),
            author: "A Poet".into(),
            lines: vec!["One line,".into(), String::new(), "another.".into()],
            linecount: "2".into(),
        };
        let written = wallpaper(now, Some(&poem));
        assert_eq!(written.pages[0].heading, "A Fetched Poem");
        assert_ne!(written.pages[1].heading, "A Fetched Poem");
        poem.lines = vec!["A line.".into(); WALLPAPER_LINES + 1];
        assert_ne!(
            wallpaper(now, Some(&poem)).pages[0].heading,
            "A Fetched Poem"
        );
    }

    #[test]
    fn the_wallpaper_is_written_once_a_day_and_its_refusal_blames_no_favourite() {
        let mut runner = AppRunner::new(Verses::default());
        runner.start();
        let written = |commands: &[kobo_sdk::Command]| {
            commands.iter().any(|command| {
                matches!(command, kobo_sdk::Command::Store(
                    kobo_sdk::StoreRequest::Save { key, .. }) if key == AppWallpaper::KEY)
            })
        };
        let loaded = runner.store_result(StoreResult::Loaded {
            key: SETTINGS.into(),
            value: None,
        });
        assert!(written(&loaded));
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::TooFull));
        assert!(runner.app().notice.is_none());
        assert!(!written(&runner.action(action_id("poem-next"))));
    }

    /// A clock stopped at a given civil day, at UTC.
    fn clock_on(year: u16, month: u8, day: u8) -> ManualClock {
        // Days from 1970 to the date asked for, the long way round, because a
        // test that computes the answer with the code under test proves
        // nothing.
        let mut days: u64 = 0;
        for past in 1970..year {
            days += if past % 4 == 0 && (past % 100 != 0 || past % 400 == 0) {
                366
            } else {
                365
            };
        }
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let lengths = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        days += lengths.iter().take(usize::from(month - 1)).sum::<u64>();
        days += u64::from(day) - 1;
        ManualClock::new(Snapshot {
            unix_millis: days * 86_400_000 + 12 * 3_600_000,
            monotonic_millis: 0,
            utc_offset_minutes: 0,
        })
        .expect("a valid clock")
    }

    #[test]
    fn the_daily_poem_is_the_readers_day_and_moves_at_midnight() {
        // The day was written into the default state as the first of September
        // 2026, so an application called daily poetry offered one poem for
        // ever.
        let clock = clock_on(2026, 9, 1);
        assert_eq!(poem_for_today(&clock), daily_index(2026, 9, 1));
        let later = clock_on(2027, 3, 14);
        assert_eq!(poem_for_today(&later), daily_index(2027, 3, 14));

        // Crossing midnight with the application open moves the Today screen
        // on rather than leaving yesterday's poem there.
        let mut app = Verses {
            view: View::Today,
            poem: daily_index(2026, 9, 1),
            day: Some((2026, 9, 1)),
            ..Verses::default()
        };
        let midnight = clock_on(2026, 9, 2);
        app.advance_day(&midnight);
        assert_eq!(app.day, Some((2026, 9, 2)));
        assert_eq!(app.poem, daily_index(2026, 9, 2));

        // A poem the reader opened themselves is not replaced under them.
        let mut reading = Verses {
            view: View::Reading,
            poem: 1,
            day: Some((2026, 9, 1)),
            ..Verses::default()
        };
        reading.advance_day(&midnight);
        assert_eq!(reading.poem, 1, "the poem being read was replaced");
        assert_eq!(reading.day, Some((2026, 9, 2)));
    }

    #[test]
    fn every_poem_is_whole_and_says_where_it_came_from() {
        // Each of these used to be four lines: one stanza of The Tiger, a
        // third of Hope, offered with nothing to say it was an excerpt.
        for poem in CORPUS {
            assert!(!poem.author.is_empty() && !poem.source.is_empty() && poem.year < 1929);
            assert!(poem.lines().all(|line| !line.trim().is_empty()));
            assert!(
                poem.stanzas.iter().all(|stanza| !stanza.is_empty()),
                "{}: an empty stanza",
                poem.title
            );
            // Not a proof of completeness, which no test can give: a floor
            // that the four line excerpts this corpus used to carry could not
            // have cleared. The shortest whole poem here is The Eagle, at six.
            assert!(
                poem.line_count() >= 6,
                "{} is {} lines, which is an excerpt rather than a poem",
                poem.title,
                poem.line_count()
            );
        }
    }

    #[test]
    fn a_long_poem_pages_by_stanza_and_keeps_every_line() {
        // A stanza is never split across a page turn, and paging never loses
        // or repeats one.
        for (index, poem) in CORPUS.iter().enumerate() {
            for scale in [kobo_ui::TextScale::Default, kobo_ui::TextScale::Largest] {
                let pages = pages_at(index, scale);
                let seen: Vec<(usize, usize)> = pages
                    .iter()
                    .flatten()
                    .flat_map(|run| (run.from..run.to).map(move |line| (run.stanza, line)))
                    .collect();
                let every: Vec<(usize, usize)> = poem
                    .stanzas
                    .iter()
                    .enumerate()
                    .flat_map(|(stanza, lines)| (0..lines.len()).map(move |line| (stanza, line)))
                    .collect();
                assert_eq!(
                    seen,
                    every,
                    "{}: lines lost or repeated across {} pages",
                    poem.title,
                    pages.len()
                );
            }
        }
    }

    #[test]
    fn every_page_of_every_poem_fits_at_every_text_size() {
        for scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale: scale,
                ..CLARA_BW_METRICS
            };
            let context = AppRunner::with_metrics(Verses::default(), metrics).context();
            for (index, poem) in CORPUS.iter().enumerate() {
                let mut app = reading_at(index, scale);
                for page in 0..app.poem_pages(&context).1.len() {
                    app.poem_page = page;
                    let screen = app.local_poem(&context);
                    let chrome = Chrome::for_screen(&screen, false, Chrome::measuring(true).status);
                    let issues = screen.diagnostics(&metrics, &chrome).issues;
                    assert!(
                        issues.is_empty(),
                        "{:?} {} page {page}: {issues:?}",
                        scale,
                        poem.title
                    );
                }
            }
        }
    }

    /// The panel at a text size.
    fn metrics_at(scale: kobo_ui::TextScale) -> kobo_ui::DisplayMetrics {
        kobo_ui::DisplayMetrics {
            text_scale: scale,
            ..CLARA_BW_METRICS
        }
    }

    /// Every bundled poem's pages at every text size, measured once for the
    /// whole run and shared by every test that checks them.
    ///
    /// Paging lays a page out again and again to see what fits. Each test
    /// that checks every poem at every size used to measure the pages for
    /// itself, and with five hundred poems that repeated measuring was nearly
    /// all of the time the suite took. The work is spread over every core,
    /// because the first test to ask waits for all of it.
    fn shelf() -> &'static [Vec<Measured>] {
        static SHELF: std::sync::OnceLock<Vec<Vec<Measured>>> = std::sync::OnceLock::new();
        SHELF.get_or_init(|| {
            let steps = kobo_ui::TextScale::STEPS;
            let jobs: Vec<(usize, usize)> = (0..steps.len())
                .flat_map(|step| (0..CORPUS.len()).map(move |poem| (step, poem)))
                .collect();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
            let mut measured: Vec<((usize, usize), Measured)> = std::thread::scope(|scope| {
                let workers: Vec<_> = (0..threads)
                    .map(|_| {
                        scope.spawn(|| {
                            let mut done = Vec::new();
                            while let Some(&(step, poem)) =
                                jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                            {
                                let context = AppRunner::with_metrics(
                                    Verses::default(),
                                    metrics_at(steps[step]),
                                )
                                .context();
                                let app = Verses {
                                    poem,
                                    view: View::Reading,
                                    ..Verses::default()
                                };
                                done.push(((step, poem), app.poem_pages(&context)));
                            }
                            done
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .flat_map(|worker| worker.join().expect("a poem measured"))
                    .collect()
            });
            measured.sort_by_key(|(job, _)| *job);
            let mut shelf = vec![Vec::with_capacity(CORPUS.len()); steps.len()];
            for ((step, _), layout) in measured {
                shelf[step].push(layout);
            }
            shelf
        })
    }

    /// A poem's measured pages, and the size they are set at, at a text size.
    fn measured(index: usize, scale: kobo_ui::TextScale) -> &'static Measured {
        let step = kobo_ui::TextScale::STEPS
            .iter()
            .position(|step| *step == scale)
            .expect("a text size the reader offers");
        &shelf()[step][index]
    }

    fn pages_at(index: usize, scale: kobo_ui::TextScale) -> Vec<Vec<VerseRun>> {
        measured(index, scale).1.clone()
    }

    /// A poem open for reading at a text size, its pages already measured,
    /// so a test spends its time on what it checks rather than on paging.
    pub(super) fn reading_at(index: usize, scale: kobo_ui::TextScale) -> Verses {
        let layout = measured(index, scale).clone();
        Verses {
            poem: index,
            view: View::Reading,
            poem_layout: std::cell::RefCell::new(Some((index, metrics_at(scale), layout))),
            ..Verses::default()
        }
    }

    #[test]
    fn only_single_page_poems_open_the_menu_at_both_edges() {
        for (left, right) in [
            ("poem-previous", "poem-next"),
            ("online-previous", "online-next"),
        ] {
            for count in [1, 2] {
                let screen =
                    poem_controls(ScreenBuilder::new("poem"), 0, count, left, right).build();
                let turns = screen.page_turns.unwrap();
                assert_eq!(turns.menu, Some(action_id(POEM_MENU)));
                if count == 1 {
                    assert_eq!(turns.previous, action_id(POEM_MENU));
                    assert_eq!(turns.next, action_id(POEM_MENU));
                    assert_eq!(turns.position, None);
                } else {
                    assert_eq!(turns.previous, action_id(left));
                    assert_eq!(turns.next, action_id(right));
                    assert_eq!(turns.position, Some((1, 2)));
                }
            }
        }
    }

    #[test]
    fn a_sonnet_is_one_page_rather_than_eleven_lines_and_then_three() {
        for (index, poem) in CORPUS.iter().enumerate() {
            if poem.stanzas.len() == 1 && poem.line_count() == 14 {
                assert_eq!(
                    pages_at(index, kobo_ui::TextScale::default()).len(),
                    1,
                    "{} is split at the default size",
                    poem.title
                );
            }
        }
    }

    #[test]
    fn a_sonnet_too_tall_for_one_page_is_shared_out_rather_than_left_a_couplet() {
        let sonnet = CORPUS
            .iter()
            .position(|poem| poem.id == "shakespeare-sonnet-18")
            .expect("a sonnet");
        let pages = pages_at(sonnet, kobo_ui::TextScale::Largest);
        assert!(pages.len() > 1);
        let sizes: Vec<usize> = pages
            .iter()
            .map(|runs| runs.iter().map(|run| run.to - run.from).sum())
            .collect();
        let (least, most) = (
            sizes.iter().min().copied().unwrap_or(0),
            sizes.iter().max().copied().unwrap_or(0),
        );
        assert!(most - least <= 1, "uneven pages: {sizes:?}");
    }

    #[test]
    fn a_short_poem_is_one_page_and_only_a_stanza_taller_than_a_page_is_broken() {
        // Odes, elegies and blank verse carry stanzas of thirty lines and
        // more, which no page holds. Those are shared over the pages they
        // need; any stanza that fits a page on its own stays whole.
        let context = AppRunner::new(Verses::default()).context();
        for (index, poem) in CORPUS.iter().enumerate() {
            let app = reading_at(index, kobo_ui::TextScale::Default);
            let (scale, pages, setting) = app.poem_pages(&context);
            if poem.line_count() <= 14 {
                assert_eq!(pages.len(), 1, "{} is split", poem.title);
            }
            for (page, run) in pages
                .iter()
                .enumerate()
                .flat_map(|(page, runs)| runs.iter().map(move |run| (page, run)))
            {
                let len = poem.stanzas[run.stanza].len();
                if run.from > 0 || run.to == len {
                    continue;
                }
                // Broken where it starts, so measured alone on that page: the
                // first page carries the title, so a stanza that starts the
                // poem is measured as a first page and any other as a later
                // one.
                let alone = [VerseRun {
                    stanza: run.stanza,
                    from: 0,
                    to: len,
                }];
                let screen = app.poem_page_screen(&alone, usize::from(page > 0), 2, scale, setting);
                assert!(
                    !Verses::page_fits(&context, &screen),
                    "{} breaks a stanza that fits a page at the default size",
                    poem.title
                );
            }
        }
    }

    #[test]
    fn every_bundled_poem_has_a_title_a_poet_and_at_least_one_line() {
        for poem in CORPUS {
            assert!(!poem.id.is_empty(), "a poem with no name to keep it by");
            assert!(!poem.title.trim().is_empty(), "{}: no title", poem.id);
            assert!(!poem.author.trim().is_empty(), "{}: no poet", poem.id);
            assert!(poem.lines().next().is_some(), "{}: no lines", poem.id);
        }
    }

    #[test]
    fn the_offline_shelf_has_a_month_of_different_poems() {
        assert!(CORPUS.len() >= 30, "only {} poems offline", CORPUS.len());
        let ids: BTreeSet<&str> = CORPUS.iter().map(|poem| poem.id).collect();
        assert_eq!(ids.len(), CORPUS.len(), "two poems share a name");
        let month: BTreeSet<usize> = (1..=30).map(|day| daily_index(2026, 11, day)).collect();
        assert!(month.len() >= 25, "a month offline repeats itself");
        for poem in CORPUS {
            for line in poem.lines() {
                assert!(
                    !line.contains('\u{2014}') && !line.contains('\u{2013}'),
                    "{}: a dash the panel sets badly",
                    poem.title
                );
            }
        }
    }

    #[test]
    fn a_long_stanza_keeps_its_lines_and_page_numbers_after_rotation() {
        let poem = OnlinePoem {
            title: "Along the river".into(),
            author: "A Poet".into(),
            lines: (1..=24)
                .map(|n| format!("Line {n} of the long stanza follows the river to the sea"))
                .collect(),
            linecount: "24".into(),
        };
        for scale in [
            kobo_ui::TextScale::Default,
            kobo_ui::TextScale::Huge,
            kobo_ui::TextScale::Largest,
        ] {
            let metrics = metrics_at(scale);
            let context = AppRunner::with_metrics(Verses::default(), metrics).context();
            let app = Verses::default();
            let (pages, setting) = app.online_layout(&context, &poem);
            let lines: Vec<_> = pages.iter().flatten().map(|line| &line.text).collect();
            assert!(lines.iter().copied().eq(&poem.lines));
            for (n, lines) in pages.iter().enumerate() {
                let screen =
                    app.online_page_screen(&context, &poem, lines, n, pages.len(), setting);
                assert!(
                    Verses::fits_panel(metrics, &screen, true),
                    "{scale:?}, page {n}"
                );
            }
        }
    }

    #[test]
    fn a_page_of_a_poem_from_poetrydb_holds_every_stanza_that_fits() {
        // Burns' "A Prayer in the Prospect of Death" came out as three pages of
        // two stanzas each, every page half empty.
        let context = AppRunner::new(Verses::default()).context();
        let app = Verses::default();
        let mut lines = Vec::new();
        for stanza in 1..=5 {
            if stanza > 1 {
                lines.push(String::new());
            }
            for line in 1..=4 {
                lines.push(format!("Stanza {stanza}, line {line}, of a prayer"));
            }
        }
        let poem = OnlinePoem {
            title: "A Prayer".into(),
            author: "A Poet".into(),
            lines,
            linecount: "20".into(),
        };
        let pages = app.online_pages(&context, &poem);
        let set = pages.iter().map(Vec::len).sum::<usize>();
        assert_eq!(set, 20, "every line is set once");
        // Any page but the last could not have taken the stanza after it.
        for page in 0..pages.len().saturating_sub(1) {
            let mut more = pages[page].clone();
            more.extend(
                pages[page + 1]
                    .iter()
                    .take_while(|line| !line.stanza_start)
                    .cloned(),
            );
            // The next page starts flush, but putting its stanza back
            // below the previous one requires the stanza break.
            more[pages[page].len()].stanza_start = true;
            let screen = app.online_page_screen(
                &context,
                &poem,
                &more,
                page,
                pages.len(),
                Verses::online_setting(&context, &poem),
            );
            assert!(
                !Verses::page_fits(&context, &screen),
                "page {page} ended a stanza early: {} lines",
                pages[page].len()
            );
        }
        assert!(
            pages.len() <= 2,
            "{} pages for twenty short lines",
            pages.len()
        );
    }

    #[test]
    fn a_short_poem_from_poetrydb_is_one_page_and_a_long_one_breaks_between_stanzas() {
        let context = AppRunner::new(Verses::default()).context();
        let app = Verses::default();
        let sonnet = OnlinePoem {
            title: "Sonnet".into(),
            author: "A Poet".into(),
            lines: (1..=14)
                .map(|line| format!("The line numbered {line} of the poem"))
                .collect(),
            linecount: "14".into(),
        };
        assert_eq!(app.online_pages(&context, &sonnet).len(), 1);
        let mut lines = Vec::new();
        for stanza in 1..=8 {
            if stanza > 1 {
                lines.push(String::new());
            }
            for line in 1..=4 {
                lines.push(format!("Stanza {stanza}, line {line}, of a long poem"));
            }
        }
        let long = OnlinePoem {
            title: "Long".into(),
            author: "A Poet".into(),
            lines,
            linecount: "32".into(),
        };
        let pages = app.online_pages(&context, &long);
        assert!(pages.len() > 1);
        for page in &pages {
            let first = page.first().expect("a page with lines");
            assert!(
                first.text.ends_with("line 1, of a long poem"),
                "a stanza was broken: {}",
                first.text
            );
        }
    }

    #[test]
    fn the_heart_in_the_poems_panel_is_drawn_filled_only_for_a_favourite() {
        let context = AppRunner::new(Verses::default()).context();
        let mut app = Verses {
            poem_menu: true,
            ..Verses::default()
        };
        let heart = |app: &Verses| {
            let screen = app.screen(&context);
            let overlay = format!("{:?}", screen.overlay);
            assert!(overlay.contains("Heart"), "{overlay}");
            overlay.contains("selected: true")
        };
        assert!(!heart(&app), "an ordinary poem shows a filled heart");
        app.toggle_favorite();
        assert!(heart(&app), "a favourite shows an empty heart");
        let bar = format!("{:?}", app.screen(&context).top_bar);
        assert!(
            !bar.contains("Heart"),
            "the bar still carries a heart: {bar}"
        );
    }

    #[test]
    fn a_favourite_the_reader_would_not_keep_is_taken_back() {
        let mut runner = AppRunner::new(Verses::default());
        let before = runner.app().is_favorite();
        runner.action(action_id("favorite"));
        assert_ne!(runner.app().is_favorite(), before);
        runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Unwritable));
        assert_eq!(
            runner.app().is_favorite(),
            before,
            "the refused change stayed"
        );
        assert!(runner.app().poem_menu, "the panel with the heart closed");
        let overlay = format!("{:?}", runner.app().screen(&runner.context()).overlay);
        assert!(overlay.contains("would not keep"), "{overlay}");
    }

    #[test]
    fn a_search_poetrydb_found_nothing_for_is_no_results_rather_than_a_broken_answer() {
        assert_eq!(
            search_results(br#"{"status":404,"reason":"Not found"}"#).map(|found| found.len()),
            Some(0)
        );
        assert!(search_results(b"<html>").is_none());
    }

    #[test]
    fn a_search_that_matches_too_much_says_so_and_how_to_narrow_it() {
        let refused = br#"{"status":"413","reason":"Your search matched more than 500 poems."}"#;
        assert!(too_many_matches(refused));
        assert!(!too_many_matches(br#"{"status":404,"reason":"Not found"}"#));
        assert!(!too_many_matches(br#"[{"title":"A","author":"B"}]"#));
    }

    #[test]
    fn a_search_of_one_field_asks_for_no_more_than_poetrydb_will_send() {
        let Task::Fetch { url, .. } = search_task("sea", Scope::Line) else {
            panic!("search must use the network");
        };
        assert_eq!(
            url,
            "https://poetrydb.org/lines,poemcount/sea;500/author,title,linecount"
        );
    }

    #[test]
    fn poetrydb_searches_titles_authors_and_lines() {
        let Task::Fetch { url, .. } = search_task("hope & spring", Scope::Anything) else {
            panic!("search must use the network");
        };
        assert_eq!(
            url,
            "https://poetrydb.org/author,title,lines/hope%20%26%20spring/author,title,linecount"
        );
    }

    fn initials(screen: &Screen) -> Vec<u8> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::RichText { presentation, .. } if presentation.initial_lines > 0 => {
                    Some(presentation.initial_lines)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_poem_and_its_card_share_one_initial_and_a_stable_margin() {
        let context = AppRunner::new(Verses::default()).context();
        let mut app = Verses {
            poem: CORPUS
                .iter()
                .position(|poem| poem.title == "The Tiger")
                .unwrap(),
            view: View::Reading,
            ..Verses::default()
        };
        let (_, pages, setting) = app.poem_pages(&context);
        assert!(pages.len() > 1);
        assert!(setting.indent_em > 0);
        for page in 0..pages.len() {
            app.poem_page = page;
            for screen in [app.local_poem(&context), app.quote_card(&context)] {
                assert_eq!(initials(&screen), if page == 0 { vec![2] } else { vec![] });
                for node in &screen.nodes {
                    if let kobo_sdk::Node::RichText { presentation, .. } = node {
                        assert_eq!(presentation.start_indent_em, setting.indent_em);
                    }
                }
            }
        }
    }

    #[test]
    fn a_fetched_poem_only_opens_once_even_with_blank_lines() {
        let line = |text: &str| OnlineLine {
            text: text.into(),
            stanza_start: true,
        };
        let mut lines = vec![line("One line")];
        let build = |lines: &[OnlineLine], first| {
            set_online_verse(
                ScreenBuilder::new("test"),
                lines,
                VerseSetting::default(),
                first,
            )
            .build()
        };
        assert!(initials(&build(&lines, true)).is_empty());
        lines.push(OnlineLine {
            text: "Second line".into(),
            stanza_start: false,
        });
        lines.push(line("Another stanza"));
        assert_eq!(initials(&build(&lines, true)), [2]);
        assert!(initials(&build(&lines, false)).is_empty());
    }

    #[test]
    fn every_card_of_every_poem_fits_at_every_text_size() {
        // The card shares the poem's pagination, so it has to share the size
        // that pagination was measured at. It did not: the poem gained a size
        // override and the card kept drawing at the reader's own, so pages
        // measured for one were set in the other and the card broke its lines
        // where the poem did not. Only the poem had a test like this, which is
        // why nothing said so.
        for scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale: scale,
                ..CLARA_BW_METRICS
            };
            let context = AppRunner::with_metrics(Verses::default(), metrics).context();
            for (index, poem) in CORPUS.iter().enumerate() {
                let mut app = reading_at(index, scale);
                for page in 0..app.poem_pages(&context).1.len() {
                    app.poem_page = page;
                    let card = app.quote_card(&context);
                    let chrome = Chrome::for_screen(&card, false, Chrome::measuring(true).status);
                    let issues = card.diagnostics(&metrics, &chrome).issues;
                    assert!(
                        issues.is_empty(),
                        "{:?} {} card page {page}: {issues:?}",
                        scale,
                        poem.title
                    );
                    // The size it is set at, not merely that it fits. A card
                    // measured large and drawn small still fits: it under-fills
                    // and breaks its lines where the poem does not, which no
                    // overflow diagnostic reports.
                    assert_eq!(
                        card.text_scale,
                        app.local_poem(&context).text_scale,
                        "{:?} {} card page {page} is set at another size than the poem it copies",
                        scale,
                        poem.title
                    );
                }
            }
        }
    }

    #[test]
    fn a_quote_card_is_a_picture_of_the_poem_with_its_poet_on_it() {
        // A quote with no attribution is what the internet is already full of.
        let runner = AppRunner::new(Verses::default());
        let context = runner.context();
        let mut app = Verses {
            view: View::Reading,
            poem: CORPUS
                .iter()
                .position(|poem| poem.id == "shelley-ozymandias")
                .expect("a poem"),
            ..Verses::default()
        };
        let card = app.quote_card(&context);
        let drawn = format!("{card:?}");
        assert!(drawn.contains("Ozymandias"), "no title: {drawn}");
        assert!(drawn.contains("Percy Bysshe Shelley"), "no poet");
        assert!(drawn.contains("1818"), "no year");
        assert!(drawn.contains("The Examiner"), "no source");
        assert!(
            drawn.contains("I met a traveller from an antique land"),
            "no poem"
        );
        assert!(card
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .issues
            .is_empty());

        // The card leaves as a picture, which is the thing somebody can pass
        // on, and the export is what carries it to a paired computer.
        let second = AppRunner::new(Verses::default());
        app.export_card(&mut second.context());
        let export = app.export.as_ref().expect("a card on its way out");
        assert_eq!(export.offer().format, kobo_sdk::exports::Format::Png);
        assert!(export.offer().title.contains("Ozymandias"));
        assert_eq!(app.view, View::Card);
    }

    #[test]
    fn a_favourite_survives_the_shelf_being_rewritten() {
        // Favourites were positions in the corpus, so adding a poem or
        // changing the order moved every one of them onto a different poem.
        let mut app = Verses::default();
        let runner = AppRunner::new(Verses::default());
        app.poem = CORPUS
            .iter()
            .position(|poem| poem.id == "shelley-ozymandias")
            .expect("a poem to mark");
        app.toggle_favorite();
        assert!(app.saved.favorites.contains("shelley-ozymandias"));
        assert!(
            !app.saved
                .favorites
                .iter()
                .any(|id| id.parse::<usize>().is_ok()),
            "a favourite is a name rather than a position"
        );
        app.save(&mut runner.context());
        assert!(app.saving, "a write is outstanding until storage answers");
    }

    #[test]
    fn favourites_written_before_poems_had_names_are_still_the_same_poems() {
        let mut app = Verses::default();
        let runner = AppRunner::new(Verses::default());
        // What the old shelf wrote: positions of Hope, The Tiger, Ozymandias.
        let legacy = br#"{"favorites":[0,2],"online_favorites":[],"sleep":false}"#;
        app.on_store(
            &mut runner.context(),
            StoreResult::Loaded {
                key: SETTINGS.to_owned(),
                value: Some(legacy.to_vec()),
            },
        );
        assert!(app.saved.favorites.contains("dickinson-hope"));
        assert!(app.saved.favorites.contains("shelley-ozymandias"));
        assert!(!app.saved.favorites.contains("blake-tiger"));
    }

    #[test]
    fn a_favourite_the_reader_cannot_keep_says_so() {
        let mut app = Verses::default();
        let runner = AppRunner::new(Verses::default());
        app.toggle_favorite();
        app.save(&mut runner.context());
        app.on_store(
            &mut runner.context(),
            StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert!(!app.saving);
        let notice = app.notice.clone().unwrap_or_default();
        assert!(notice.to_lowercase().contains("favourite"), "{notice}");
    }

    // These start on the reader's real day rather than a fixed one. Every tap
    // moves the app on to the clock's day before handling it, so a test pinned
    // to the day it was written passed on that day only, and on every later
    // one asked for a second poem and lost the first.
    #[test]
    fn todays_poem_comes_from_poetrydb_and_stays_for_the_day() {
        let mut runner = AppRunner::new(Verses::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: SETTINGS.into(),
            value: None,
        });
        let task = runner.app().daily_task.expect("today's poem was asked for");
        let Task::Fetch { url, .. } = daily_task(runner.app().day.expect("the reader's day"))
        else {
            panic!("a fetch");
        };
        assert!(url.contains("linecount,random/"), "{url}");
        let body = br#"[{"title":"A Fetched Poem","author":"A Poet","lines":["One line,","another.","","A second stanza."],"linecount":"3"}]"#;
        runner.task_outcome(task, TaskOutcome::Completed(body.to_vec()));
        let shown = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(shown.contains("A Fetched Poem"), "{shown}");
        assert!(shown.contains("From PoetryDB"));
        assert!(shown.contains("Today's poem"));
        // Kept for the day: a later action asks for nothing more.
        runner.action(action_id("poem-next"));
        assert!(runner.app().daily_task.is_none());
    }

    #[test]
    fn todays_fetched_poem_still_makes_a_quote_card() {
        let mut runner = AppRunner::new(Verses::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: SETTINGS.into(),
            value: None,
        });
        let task = runner.app().daily_task.expect("asked");
        let body = br#"[{"title":"A Fetched Poem","author":"A Poet","lines":["One line,","another."],"linecount":"2"}]"#;
        runner.task_outcome(task, TaskOutcome::Completed(body.to_vec()));
        runner.action(action_id(POEM_MENU));
        assert!(
            format!("{:?}", runner.app().screen(&runner.context())).contains("Make a quote card")
        );
        let card = runner.app().quote_card(&runner.context());
        let drawn = format!("{card:?}");
        assert!(
            drawn.contains("A Fetched Poem") && drawn.contains("A Poet"),
            "{drawn}"
        );
        assert!(drawn.contains("One line,"));
        runner.action(action_id("card"));
        assert_eq!(runner.app().view, View::Card);
        assert!(runner.app().card_from_online());
        // The card itself is kept, drawn small, to be shown while it saves.
        let (picture, poem) = runner.app().card.clone().expect("the card is kept to show");
        assert_eq!(poem, "A Fetched Poem, A Poet");
        let picture = picture.expect("the card was handed over as a picture");
        assert!(picture.source.0 <= CARD_PREVIEW_WIDTH && picture.source.1 <= CARD_PREVIEW_HEIGHT);
        runner.action(ActionId::BACK);
        assert!(runner.app().card.is_none());
    }

    #[test]
    fn a_poem_titled_what_was_searched_for_comes_before_poems_that_only_mention_it() {
        let poem = |title: &str, author: &str| OnlinePoem {
            title: title.into(),
            author: author.into(),
            lines: Vec::new(),
            linecount: "1".into(),
        };
        let mut app = Verses {
            view: View::Results,
            task: Some(TaskId(1)),
            pending: Some(Pending::Search),
            query: "the raven".into(),
            ..Verses::default()
        };
        let answer = serde_json::to_vec(&[
            poem("Jubilate Agno", "Christopher Smart"),
            poem("Ravens Nest", "A Poet"),
            poem("The Raven's Nest", "John Clare"),
            poem("The Raven", "Edgar Allan Poe"),
        ])
        .expect("an answer");
        let runner = AppRunner::new(Verses::default());
        app.on_task(
            &mut runner.context(),
            TaskId(1),
            TaskOutcome::Completed(answer),
        );
        let drawn = format!("{:?}", app.results(&runner.context()).0);
        let at = |text: &str| {
            drawn
                .find(text)
                .unwrap_or_else(|| panic!("{text} is missing: {drawn}"))
        };
        assert!(at("Edgar Allan Poe") < at("John Clare"), "{drawn}");
        assert!(at("John Clare") < at("A Poet"), "{drawn}");
        assert!(at("A Poet") < at("Christopher Smart"), "{drawn}");
    }

    /// Where the first line of verse on a card is drawn, laid out the way the
    /// card is rendered into its picture: with no shell around it.
    fn first_verse_top(card: &Screen, metrics: &kobo_ui::DisplayMetrics, first: &str) -> i32 {
        card.layout_with(metrics, &Chrome::default())
            .nodes
            .iter()
            .find(|node| {
                node.text_lines
                    .first()
                    .is_some_and(|line| first.starts_with(line.trim()))
            })
            .map(|node| node.rect.y)
            .expect("the card draws the page's first line")
    }

    #[test]
    fn a_quote_card_starts_with_the_first_whole_line_of_its_page_below_the_title() {
        // The card's title bar was drawn over the page, which hides a bar the
        // shell would put away but is always there in the picture, so a card
        // of the Raven's third page opened on "curtain", the end of a line
        // whose beginning was under the title.
        let (runner, _) = a_searched_poem_on_its_second_page();
        let context = runner.context();
        let metrics = context.metrics();
        let card = runner.app().quote_card(&context);
        let pages = runner
            .app()
            .online_pages(&context, runner.app().current_online().expect("a poem"));
        let first = &pages[1][0].text;
        assert!(
            first_verse_top(&card, &metrics, first) >= metrics.top_bar_height(),
            "{first:?} is drawn under the card's title"
        );

        let mut app = Verses {
            view: View::Reading,
            poem: CORPUS
                .iter()
                .position(|poem| poem.id == "shelley-ozymandias")
                .expect("a poem"),
            ..Verses::default()
        };
        app.poem_page = 0;
        let context = AppRunner::new(Verses::default()).context();
        let card = app.quote_card(&context);
        assert!(
            first_verse_top(&card, &metrics, "I met a traveller from an antique land")
                >= metrics.top_bar_height(),
            "a bundled poem's card hides its first line too"
        );
    }

    /// A reader on the second page of a long poem opened from a search, with
    /// today's poem still on its way.
    fn a_searched_poem_on_its_second_page() -> (AppRunner<Verses>, TaskId) {
        let mut runner = AppRunner::new(Verses::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: SETTINGS.into(),
            value: None,
        });
        let daily = runner.app().daily_task.expect("today's poem was asked for");
        runner.app_mut().results = vec![OnlinePoem {
            title: "A Long Searched Poem".into(),
            author: "A Poet".into(),
            lines: (1..=200)
                .map(|line| format!("Line {line} of the poem"))
                .collect(),
            linecount: "200".into(),
        }];
        runner.action(action_id("result-0"));
        assert_eq!(runner.app().view, View::Online);
        runner.action(action_id("online-next"));
        assert_eq!(runner.app().online_page, 1, "the poem has a second page");
        (runner, daily)
    }

    const DAILY_BODY: &[u8] = br#"[{"title":"A Fetched Poem","author":"A Poet","lines":["One line,","another."],"linecount":"2"}]"#;

    #[test]
    fn todays_poem_arriving_late_does_not_move_a_searched_poem_back_to_its_first_page() {
        let (mut runner, daily) = a_searched_poem_on_its_second_page();
        runner.task_outcome(daily, TaskOutcome::Completed(DAILY_BODY.to_vec()));
        assert!(runner.app().daily_poem().is_some(), "today's poem was kept");
        assert_eq!(runner.app().view, View::Online);
        assert_eq!(runner.app().online_page, 1);

        // Arriving while the searched poem's card is up, it leaves the card's
        // poem where it was too, so going back lands on the same page.
        let (mut runner, daily) = a_searched_poem_on_its_second_page();
        runner.action(action_id("card"));
        assert_eq!(runner.app().view, View::Card);
        runner.task_outcome(daily, TaskOutcome::Completed(DAILY_BODY.to_vec()));
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Online);
        assert_eq!(runner.app().online_page, 1);

        // Today's poem, opened afterwards, starts at its own first page rather
        // than at the page the searched poem was left on.
        runner.action(action_id("today"));
        assert_eq!(runner.app().view, View::Today);
        assert_eq!(runner.app().online_page, 0);
    }

    #[test]
    fn todays_poem_arriving_on_the_today_screen_starts_at_its_first_page() {
        let mut runner = AppRunner::new(Verses::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: SETTINGS.into(),
            value: None,
        });
        let daily = runner.app().daily_task.expect("today's poem was asked for");
        assert_eq!(runner.app().view, View::Today);
        runner.app_mut().online_page = 3;
        runner.task_outcome(daily, TaskOutcome::Completed(DAILY_BODY.to_vec()));
        assert_eq!(runner.app().online_page, 0);
    }

    #[test]
    fn offline_the_day_keeps_its_bundled_poem() {
        let mut runner = AppRunner::new(Verses::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: SETTINGS.into(),
            value: None,
        });
        let task = runner.app().daily_task.expect("asked once");
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Offline));
        let shown = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(shown.contains(CORPUS[runner.app().poem].title));
        assert!(
            runner.app().notice.is_none(),
            "offline is not an error here"
        );
    }

    #[test]
    fn a_numeric_line_count_does_not_empty_the_results() {
        let body = br#"[{"title":"I'm nobody!  Who are you?","author":"Emily Dickinson","linecount":8},{"title":"Ozymandias","author":"Percy Bysshe Shelley","linecount":"14"}]"#;
        let poems: Vec<OnlinePoem> = serde_json::from_slice(body).expect("both forms read");
        assert_eq!(poems[0].linecount, "8");
        assert_eq!(poems[1].linecount, "14");
    }

    #[test]
    fn search_looks_where_the_reader_asked_and_groups_by_poet() {
        for (scope, fields) in [
            (Scope::Anything, "/author,title,lines/"),
            (Scope::Title, "/title,poemcount/sea;500/"),
            (Scope::Poet, "/author,poemcount/sea;500/"),
            (Scope::Line, "/lines,poemcount/sea;500/"),
        ] {
            let Task::Fetch { url, .. } = search_task("sea", scope) else {
                panic!("a fetch");
            };
            assert!(url.contains(fields), "{url}");
        }
        let mut runner = AppRunner::new(Verses::default());
        runner.start();
        runner.action(action_id("browse"));
        runner.action(action_id("search"));
        runner.action(action_id("scope-poet"));
        assert_eq!(runner.app().scope, Scope::Poet);
        assert!(format!("{:?}", runner.app().screen(&runner.context())).contains("Emily Dickinson"));
        runner.action(action_id("suggest-John Keats"));
        assert_eq!(runner.app().view, View::Results);
        let app = runner.app_mut();
        app.task = None;
        app.pending = None;
        app.notice = None;
        app.results = vec![
            OnlinePoem {
                title: "Ode to a Nightingale".into(),
                author: "John Keats".into(),
                lines: Vec::new(),
                linecount: "80".into(),
            },
            OnlinePoem {
                title: "Bright Star".into(),
                author: "John Keats".into(),
                lines: Vec::new(),
                linecount: "14".into(),
            },
        ];
        let shown = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(shown.contains("2 poems for"), "{shown}");
        assert!(shown.contains("14 lines · a minute"));
        assert!(shown.contains("80 lines · four minutes"));
        // Sorted within the poet: Bright Star before the Nightingale.
        assert!(shown.find("Bright Star") < shown.find("Ode to a Nightingale"));
    }

    #[test]
    fn a_service_that_is_down_is_not_reported_as_an_empty_search() {
        // The poetry service answered with its framework's error page for a
        // while, and the application told readers there were no poems matching
        // their search: a server fault dressed as an answer about their words.
        for (error, expected) in [
            (TaskError::Unreachable, "not answering"),
            (TaskError::TimedOut, "not answering"),
            (TaskError::Offline, "offline"),
            (TaskError::Unauthorized, "would not answer"),
        ] {
            let mut app = Verses {
                view: View::Search,
                task: Some(TaskId(1)),
                pending: Some(Pending::Search),
                ..Verses::default()
            };
            let runner = AppRunner::new(Verses::default());
            app.on_task(&mut runner.context(), TaskId(1), TaskOutcome::Failed(error));
            let notice = app.notice.clone().unwrap_or_default();
            assert!(
                notice.to_lowercase().contains(expected),
                "{error:?} became {notice:?}"
            );
            assert!(
                !notice.to_lowercase().contains("no poems"),
                "{error:?} blamed the search"
            );
        }

        // The one failure that really is an empty result: this service answers
        // a search that matched nothing with a 404.
        let mut app = Verses {
            view: View::Search,
            task: Some(TaskId(1)),
            pending: Some(Pending::Search),
            ..Verses::default()
        };
        let runner = AppRunner::new(Verses::default());
        app.on_task(
            &mut runner.context(),
            TaskId(1),
            TaskOutcome::Failed(TaskError::NotFound),
        );
        assert_eq!(app.notice, None);
        assert!(app.results.is_empty());
    }

    #[test]
    fn poetrydb_metadata_results_do_not_need_lines_until_opened() {
        let poems: Vec<OnlinePoem> = serde_json::from_str(
            r#"[{"title":"The Tyger","author":"William Blake","linecount":"24"}]"#,
        )
        .expect("metadata response");
        assert!(poems[0].lines.is_empty());
    }

    #[test]
    fn reading_and_browse_screens_fit() {
        let app = Verses::default();
        let context = AppRunner::new(Verses::default()).context();
        for screen in [
            app.local_poem(&context),
            app.browse(&context).0,
            app.search(),
        ] {
            let diagnostics = screen.diagnostics(&CLARA_BW_METRICS, &Chrome::default());
            assert!(diagnostics.issues.is_empty(), "{:?}", diagnostics.issues);
        }
    }
}

#[cfg(test)]
mod navigation_tests;
