//! A tap-driven, offline-after-download reader for public AO3 works.
#[cfg(test)]
mod collection_tests;
mod download;
mod library;
mod shelf;
use shelf::Status;

use kobo_bookview::{BookView, Step};
use kobo_read::{Memory, Outcome};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Glyph, Header, KoboApp, QuoteRole, Screen,
    ScreenBuilder, ShelfDownload, ShelfProgress, ShelfUpload, StoreResult, Task, TaskError, TaskId,
    TaskOutcome,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::process::ExitCode;

use download::{Draft, Sent};
use library::{
    decode_reading, decode_tags, decode_works, encode_reading, encode_tags, encode_works, feed_url,
    linked_work, parse_feed, parse_tag, parse_work_page, place_key, shelf_name, tag_feed_id,
    tag_page_url, work_id, work_url, DownloadState, FeedWork, FollowedTag, ParsedWork, Work,
    MAX_TAGS, MAX_WORKS,
};

const WORKS_KEY: &str = "works.v2";
const LAST_KEY: &str = "last.v1";
const READING_KEY: &str = "reading.v1";
/// Works whose new chapters arrived and have not been opened since.
const FRESH_KEY: &str = "fresh.v1";
const LEGACY_WORKS_KEY: &str = "works";
const TAGS_KEY: &str = "tags.v1";
/// AO3 makes a download when it is asked for and sends all of it, whatever part
/// was asked for, so one request has room for as much as the reader carries.
const CHUNK: u32 = 4 * 1024 * 1024;
const PAGE_BYTES: u32 = 512 * 1024;
const FEED_BYTES: u32 = 512 * 1024;
const MAX_EPUB: usize = 12 * 1024 * 1024;
const UA: &str = "kobo-fanshelf/0.2.0 (+https://github.com/BandarLabs/Cobalt)";
const LOCKED: &str =
    "Locked to AO3 members. Fanshelf has no account sign-in, so it cannot download this work.";
const TOO_LARGE: &str = "This EPUB is too large to keep on this reader.";
const NOT_SENT: &str = "AO3 did not send this work. Try again later.";
/// The mark on a row for a work AO3 no longer has.
const REMOVED: &str = "removed from AO3";
/// What the work's own page says about it, as a sentence. Only a work with a
/// copy on the reader is ever marked removed.
const GONE: &str = "AO3 no longer has this work. The copy on this reader still opens.";
/// A work AO3 does not have, looked up or checked without a copy here.
const NOT_FOUND: &str = "AO3 has no work at that number. It may have been taken down.";
/// A followed tag AO3 has no page for.
const NO_TAG: &str = "AO3 has no tag by that name.";
const OFFLINE: &str = "This reader is not on Wi-Fi. Join Wi-Fi, then try again.";
const SLOW_DOWN: &str = "AO3 asked Fanshelf to slow down. It waits, then carries on by itself.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Shelf,
    Add,
    Work,
    Adult,
    Follow,
    AddTag,
    Fandoms,
    Manage,
    Feed,
    Updates,
    Reading,
    /// A work's whole summary, for a panel and text size where the work's
    /// own page could only show the start of it.
    Summary,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Request {
    Lookup {
        id: String,
        adult: bool,
    },
    Update {
        work: usize,
        adult: bool,
    },
    /// A tag's page of works, read for the number its feed is served at.
    TagPage {
        tag: usize,
    },
    Feed {
        tag: usize,
    },
    Epub {
        work: usize,
        offset: u32,
    },
    /// A picture inside a work that came as HTML.
    Picture {
        work: usize,
        url: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Active {
    Spacing(Request),
    Fetching(Request),
    Backoff(Request),
}

/// A work opened by a link somebody tapped in another application.
struct Link {
    id: String,
    /// The address as it was tapped, which is what the browser is given when
    /// the page is wanted after all. The browser knows its own link by it.
    url: String,
    /// Still to be shown: the link can arrive before the shelf has been read,
    /// and only the shelf says whether the work is on it already.
    arriving: bool,
    /// Whether Back leads to where the link was tapped. It does until this
    /// application is left; opened from Home after that, Back leads to the
    /// shelf as it does for any other work.
    leads_back: bool,
}

/// One pass of Update all, counted so it can end on a single sentence.
///
/// Checking and downloading used to live on two screens: Updates found new
/// chapters and Manage fetched them, so an owner who checked and then took
/// the reader onto a train had a list of works marked new and none of the
/// chapters. A pass now downloads what it finds, and the message at the end
/// says what is on the reader rather than what could have been.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Sweep {
    /// Works still waiting for their check.
    pending: BTreeSet<usize>,
    checked: usize,
    failed: usize,
    /// Works with new chapters this pass is downloading.
    found: BTreeSet<usize>,
    saved: usize,
    /// Whether a request in this pass failed because the reader was off
    /// Wi-Fi. Without it the pass ended on "could not be checked" and
    /// never said why.
    offline: bool,
}

/// What a removal is waiting on the owner to confirm.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Confirming {
    /// Taking the open work off the shelf.
    Work,
    /// Unfollowing the open tag.
    Tag,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum AdultPurpose {
    Lookup(String),
    Update(usize),
}

#[allow(clippy::struct_excessive_bools)]
struct Fanshelf {
    view: View,
    /// A work's address or number, typed on the runtime's keyboard with the
    /// marks an address needs beside the letters.
    work_entry: TextEntry,
    /// A tag's name or address. Tag names have spaces in them, so this one
    /// keeps the space bar.
    tag_entry: TextEntry,
    works: Vec<Work>,
    tags: Vec<FollowedTag>,
    feed: Vec<FeedWork>,
    open: Option<usize>,
    open_tag: Option<usize>,
    shelf_page: usize,
    tag_page: usize,
    feed_page: usize,
    updates_page: usize,
    task: Option<(TaskId, Active)>,
    queued: VecDeque<Request>,
    sent_request: bool,
    rate_attempt: u8,
    adult: Option<AdultPurpose>,
    bytes: Vec<u8>,
    /// The work being downloaded, while its pictures are fetched.
    draft: Option<Draft>,
    /// Works waiting for their EPUB, in the order they were asked for.
    ///
    /// One at a time, because the chunks of one download are gathered in
    /// `bytes` and a second download started beside it would splice its
    /// chapters into the first.
    downloads: VecDeque<(usize, bool)>,
    /// The work whose EPUB is being fetched or written, until it is saved.
    downloading: Option<usize>,
    sweep: Option<Sweep>,
    /// What the shelf says each stored file weighs, once it has said.
    shelf_sizes: Option<BTreeMap<String, u32>>,
    upload: Option<ShelfUpload>,
    upload_work: Option<usize>,
    open_after_upload: bool,
    loading: Option<ShelfDownload>,
    loading_work: Option<String>,
    reading_id: Option<String>,
    book: BookView,
    place: Option<Memory>,
    message: Option<String>,
    reading: std::collections::BTreeSet<String>,
    /// Works downloaded with new chapters nobody has opened yet.
    ///
    /// Kept apart from the download state because the download now follows
    /// the check by itself: without this, the mark that told an owner which
    /// works had moved on would be gone before they ever saw it.
    fresh: BTreeSet<String>,
    filter: Option<String>,
    status: Option<Status>,
    last_read: Option<(String, usize)>,
    manage_page: usize,
    selected: BTreeSet<String>,
    preview: Option<Work>,
    from_updates: bool,
    fandom_page: usize,
    confirm_remove: bool,
    /// Whether the work page's menu is open.
    work_menu: bool,
    /// Whether the tag feed's menu is open.
    feed_menu: bool,
    confirming: Option<Confirming>,
    /// The work last looked up, so a lookup that failed can be tried again.
    lookup: Option<(String, bool)>,
    /// Why that lookup failed, when it failed on the way to AO3.
    lookup_failed: Option<TaskError>,
    /// The link that opened the work on screen, if one did.
    link: Option<Link>,
    /// Whether the open work was reached from a tag feed, which is then
    /// where Back goes.
    from_feed: bool,
    /// Which page of the whole summary is showing.
    summary_page: usize,
    works_loaded: bool,
    tags_loaded: bool,
    #[cfg(any(test, not(target_arch = "arm")))]
    demo: bool,
}

impl Default for Fanshelf {
    fn default() -> Self {
        Self {
            view: View::Shelf,
            work_entry: TextEntry::new().address(),
            tag_entry: TextEntry::new(),
            works: Vec::new(),
            tags: Vec::new(),
            feed: Vec::new(),
            open: None,
            open_tag: None,
            shelf_page: 0,
            tag_page: 0,
            feed_page: 0,
            updates_page: 0,
            task: None,
            queued: VecDeque::new(),
            sent_request: false,
            rate_attempt: 0,
            adult: None,
            bytes: Vec::new(),
            draft: None,
            downloads: VecDeque::new(),
            downloading: None,
            sweep: None,
            shelf_sizes: None,
            upload: None,
            upload_work: None,
            open_after_upload: false,
            loading: None,
            loading_work: None,
            reading_id: None,
            book: BookView::new(),
            place: None,
            message: None,
            reading: std::collections::BTreeSet::new(),
            fresh: BTreeSet::new(),
            filter: None,
            status: None,
            last_read: None,
            manage_page: 0,
            selected: BTreeSet::new(),
            preview: None,
            from_updates: false,
            fandom_page: 0,
            confirm_remove: false,
            work_menu: false,
            feed_menu: false,
            confirming: None,
            lookup: None,
            lookup_failed: None,
            link: None,
            from_feed: false,
            summary_page: 0,
            works_loaded: false,
            tags_loaded: false,
            #[cfg(any(test, not(target_arch = "arm")))]
            demo: std::env::var_os("FANSHELF_DEMO").is_some(),
        }
    }
}

fn headers(request: &Request) -> Vec<Header> {
    let accept = match request {
        // Many sites send a newer format, which no reader here draws, to
        // whoever does not say otherwise.
        Request::Picture { .. } => "image/jpeg,image/png",
        _ => "text/html,application/atom+xml;q=0.9,application/epub+zip;q=0.8",
    };
    vec![Header::new("User-Agent", UA), Header::new("Accept", accept)]
}

fn fetch(request: &Request, works: &[Work], tags: &[FollowedTag]) -> Option<Task> {
    let (url, offset, max_bytes) = match request {
        Request::Lookup { id, adult } => (work_url(id, *adult), 0, PAGE_BYTES),
        Request::Update { work, adult } => (work_url(&works.get(*work)?.id, *adult), 0, PAGE_BYTES),
        Request::TagPage { tag } => (tag_page_url(tags.get(*tag)?), 0, PAGE_BYTES),
        Request::Feed { tag } => (feed_url(tags.get(*tag)?)?, 0, FEED_BYTES),
        Request::Epub { work, offset } => (works.get(*work)?.epub.clone(), *offset, CHUNK),
        // One byte over, so a picture that was cut short can be told apart.
        Request::Picture { url, .. } => (url.clone(), 0, download::PICTURE_BYTES + 1),
    };
    Some(Task::Fetch {
        url,
        offset,
        max_bytes,
        credential: None,
        headers: headers(request),
    })
}

/// "1 work" or "3 works".
fn plural(count: usize) -> String {
    if count == 1 {
        "1 work".to_owned()
    } else {
        format!("{count} works")
    }
}

fn display(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }
    let mut end = bytes;
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    format!("{}…", text[..end].trim_end())
}

/// The reader's clock, on the reader's own day.
fn reader_clock() -> Box<dyn kobo_sdk::clock::Clock> {
    Box::new(kobo_sdk::clock::SystemClock::reader())
}

fn now_seconds() -> u64 {
    reader_clock()
        .now()
        .map_or(0, |snapshot| snapshot.unix_millis / 1000)
}

fn reader_now() -> Option<kobo_sdk::clock::Snapshot> {
    reader_clock().now().ok()
}

/// A moment in seconds since 1970, said the way a person would say it, to
/// sit inside a sentence: "today, 08:13", "yesterday", "17 Sep".
fn said_moment(seconds: u64, now: Option<kobo_sdk::clock::Snapshot>) -> Option<String> {
    let said = kobo_sdk::when::spoken(seconds.checked_mul(1000)?, now?)?;
    Some(inside_sentence(&said))
}

/// A date with no time, such as AO3's "2026-09-01", said the way a person
/// would say it: "Today", "Yesterday", "1 Sep". Text that is not a date is
/// handed back as it came rather than dropped.
///
/// The date is taken at noon on the reader's own calendar, so it stays the
/// same day whatever their offset from UTC, and "today" carries no time,
/// because AO3 never said one.
fn said_day(date: &str, now: Option<kobo_sdk::clock::Snapshot>) -> String {
    let spoken = now.and_then(|now| {
        let midnight = kobo_sdk::when::stamp_millis(date)?;
        let noon = i64::try_from(midnight).ok()? + 12 * 3_600_000
            - i64::from(now.utc_offset_minutes) * 60_000;
        kobo_sdk::when::spoken(u64::try_from(noon).ok()?, now)
    });
    match spoken {
        Some(said) if said.starts_with("Today") => "Today".to_owned(),
        Some(said) => said,
        None => date.to_owned(),
    }
}

/// "Today" and "Yesterday" start a sentence; inside one they are lower case.
fn inside_sentence(said: &str) -> String {
    for word in ["Today", "Yesterday"] {
        if let Some(rest) = said.strip_prefix(word) {
            return format!("{}{rest}", word.to_lowercase());
        }
    }
    said.to_owned()
}

/// One line naming the update state: never checked, current as of the last
/// check, new chapters waiting, or new chapters downloaded and not yet opened.
///
/// `fresh` is the last of those. Without it, a check that had just downloaded
/// new chapters read "No new chapters as of" under a banner announcing them,
/// because the copy on the reader was, by then, current. A work AO3 has
/// taken down says so: "no new chapters" was true, and beside the point.
fn update_label(work: &Work, fresh: bool, now: Option<kobo_sdk::clock::Snapshot>) -> String {
    let checked = said_moment(work.last_checked, now);
    let on = |verb: &str| match &checked {
        Some(when) if when.starts_with(|c: char| c.is_ascii_digit()) => {
            format!("{verb} on {when}")
        }
        Some(when) => format!("{verb} {when}"),
        None => verb.to_owned(),
    };
    if work.download == DownloadState::Removed {
        "Removed from AO3".to_owned()
    } else if work.download == DownloadState::UpdateAvailable {
        on("New chapters found")
    } else if work.last_checked == 0 {
        "Updates never checked".to_owned()
    } else if fresh {
        on("New chapters downloaded")
    } else {
        checked.map_or_else(
            || "No new chapters at the last check".to_owned(),
            |when| format!("No new chapters as of {when}"),
        )
    }
}

impl Fanshelf {
    fn show(&self, context: &mut Context) {
        context.set_screen(self.screen(context));
    }

    fn ready(&self) -> bool {
        self.works_loaded && self.tags_loaded
    }

    #[cfg(any(test, not(target_arch = "arm")))]
    fn demo_enabled(&self) -> bool {
        self.demo
    }

    #[cfg(all(not(test), target_arch = "arm"))]
    fn demo_enabled(&self) -> bool {
        false
    }

    fn current(&self) -> Option<&Work> {
        self.preview
            .as_ref()
            .or_else(|| self.open.and_then(|index| self.works.get(index)))
    }

    /// Measure the prefix and reserve just the native page-turn strip.
    fn paged(
        context: &Context,
        screen: ScreenBuilder,
        page: usize,
        rows: Vec<(String, String, String, Glyph)>,
    ) -> ScreenBuilder {
        Self::page_rows(context, screen, page, rows, None)
    }

    fn page_rows(
        context: &Context,
        mut screen: ScreenBuilder,
        page: usize,
        mut rows: Vec<(String, String, String, Glyph)>,
        checks: Option<&BTreeSet<String>>,
    ) -> ScreenBuilder {
        for (_, title, _, _) in &mut rows {
            *title = context.clamped_row(title, 2, false);
        }
        let borrowed = rows
            .iter()
            .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
            .collect::<Vec<_>>();
        let prefix = screen.clone().build();
        let single = context.paginate_rows_under(
            &borrowed,
            prefix.nav_bar.is_some(),
            kobo_sdk::Position::Elsewhere,
            &prefix,
        );
        if single.len() > 1 {
            let pages = context.paginate_rows_under(
                &borrowed,
                prefix.nav_bar.is_some(),
                kobo_sdk::Position::AtTheFoot,
                &prefix,
            );
            let page = page.min(pages.len() - 1);
            rows = pages[page]
                .iter()
                .map(|&index| rows[index].clone())
                .collect();
            screen = screen.page_turns("page-prev", "page-next").page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        if let Some(selected) = checks {
            screen.checked_rows(rows.into_iter().map(|(key, title, summary, glyph)| {
                let checked = if selected.contains(&key) {
                    kobo_sdk::RowState::Checked
                } else {
                    kobo_sdk::RowState::Unchecked
                };
                (format!("copy-{key}"), title, summary, glyph, checked)
            }))
        } else {
            screen.rows(rows)
        }
    }

    fn screen(&self, context: &Context) -> Screen {
        match self.view {
            View::Shelf => self.shelf_screen(context),
            View::Add => self.entry_screen(
                ScreenBuilder::new("fs-add").top_bar("Add work"),
                &self.work_entry,
                "Add an AO3 work",
                "Work address or number, such as 4242",
                "Open work",
            ),
            View::Work => self.work_screen(context),
            View::Summary => self.summary_screen(context),
            View::Adult => ScreenBuilder::new("fs-adult")
                .top_bar("Adult content")
                .top_bar_action("shelf", "Shelf")
                .heading("AO3 adult-content notice")
                .text("AO3 says this work may contain adult content. Fanshelf will only request the adult view if you explicitly continue.")
                .buttons([("adult-cancel", "Go back"), ("adult-confirm", "Continue")])
                .owns_back(!self.link_leads_back())
                .build(),
            View::Follow => self.follow_screen(context),
            View::Fandoms => self.fandoms_screen(context),
            View::Manage => self.manage_screen(context),
            View::AddTag => self.entry_screen(
                ScreenBuilder::new("fs-add-tag").top_bar("Follow tag"),
                &self.tag_entry,
                "Follow an AO3 tag",
                "Tag name or tag address",
                "Follow",
            ),
            View::Feed => self.feed_screen(context),
            View::Updates => self.updates_screen(context),
            View::Reading => self
                .book
                .screen(self.current().map_or("Fanshelf", |work| work.title.as_str()))
                .unwrap_or_else(|| {
                    ScreenBuilder::new("fs-reader")
                        .top_bar("Fanshelf")
                        .secondary("Opening EPUB…")
                        .build()
                }),
        }
    }

    /// A screen that takes typed text on the reader's own keyboard, and says
    /// why the last attempt was refused.
    ///
    /// The reason takes the place of the guidance under the prompt. The
    /// runtime's field covers this application's screen, so a banner drawn
    /// here would sit under the keys unseen, and a mistyped address would
    /// come back looking like a button that did nothing.
    fn entry_screen(
        &self,
        screen: ScreenBuilder,
        entry: &TextEntry,
        prompt: &str,
        hint: &str,
        submit: &str,
    ) -> Screen {
        let hint = self.message.as_deref().unwrap_or(hint);
        screen
            .owns_back(true)
            .text_entry_with_hint(entry, prompt, hint, submit)
            .build()
    }

    /// What was typed on the Add or Follow screen, taken at its word.
    ///
    /// Text that cannot be read is put back where it was typed, so a single
    /// wrong letter is one correction rather than the whole address again.
    fn submitted(&mut self, context: &mut Context, entered: String) {
        if self.view == View::Add {
            if let Some(id) = work_id(&entered) {
                self.begin_lookup(context, id, false);
            } else {
                self.message = Some(
                    "That is not an AO3 work address or number. Try the number in the work's address, such as 4242."
                        .into(),
                );
                self.work_entry.open_with(entered);
            }
            return;
        }
        let Some(tag) = parse_tag(&entered) else {
            self.message = Some("Type a tag name, or paste the tag's AO3 address.".into());
            self.tag_entry.open_with(entered);
            return;
        };
        // One tag has several spellings: its name, and its address on AO3.
        let page = tag_page_url(&tag);
        if self.tags.iter().any(|known| tag_page_url(known) == page) {
            self.view = View::Follow;
            self.message = Some("You already follow this tag.".into());
        } else if self.tags.len() >= MAX_TAGS {
            self.message = Some(format!("Fanshelf can follow {MAX_TAGS} tags at most."));
            self.tag_entry.open_with(entered);
        } else {
            self.tags.push(tag);
            self.save_tags(context);
            self.view = View::Follow;
            self.message = Some("Tag followed. Open it to see its newest works.".into());
        }
    }

    fn badge(
        work: &Work,
        reading: &std::collections::BTreeSet<String>,
        fresh: &BTreeSet<String>,
    ) -> &'static str {
        match work.download {
            DownloadState::UpdateAvailable => " · update waiting",
            DownloadState::Downloaded if fresh.contains(&work.id) => " · new chapters",
            DownloadState::Removed => " · removed from AO3",
            _ if !work.complete && work.last_checked == 0 => " · updates unchecked",
            DownloadState::Downloaded if reading.contains(&work.id) => " · reading",
            DownloadState::Downloaded => " · offline",
            DownloadState::NotDownloaded => " · not downloaded",
        }
    }

    fn updates_waiting(&self) -> usize {
        self.works
            .iter()
            .filter(|work| work.download == DownloadState::UpdateAvailable)
            .count()
    }

    /// Works with a copy on this reader, and what those copies weigh.
    ///
    /// A work AO3 has since removed still counts: its copy is the one place
    /// it can still be read, which is the best reason there is to keep it.
    fn offline(&self) -> (usize, u64) {
        let sizes = self.shelf_sizes.as_ref();
        self.works
            .iter()
            .filter(|work| work.downloaded())
            .fold((0, 0), |(count, bytes), work| {
                let size = sizes
                    .and_then(|sizes| sizes.get(&shelf_name(&work.id)))
                    .copied()
                    .unwrap_or(0);
                (count + 1, bytes + u64::from(size))
            })
    }

    /// The home screen's line about what opens with the radio off.
    ///
    /// Held back until the shelf has said what its files weigh, so the line
    /// never claims a size it has not measured.
    fn offline_line(&self) -> Option<String> {
        self.shelf_sizes.as_ref()?;
        let (count, bytes) = self.offline();
        Some(kobo_bookview::offline::ready_offline(
            count, bytes, "work", "works",
        ))
    }

    /// Whether a screen draws whole on this panel at its text size.
    fn fits(context: &Context, screen: &Screen) -> bool {
        screen
            .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
            .issues
            .iter()
            .all(|issue| {
                !matches!(
                    issue.kind,
                    kobo_sdk::LayoutIssueKind::ContentOverflow { .. }
                        | kobo_sdk::LayoutIssueKind::TextOverflow
                        | kobo_sdk::LayoutIssueKind::Clipped
                        | kobo_sdk::LayoutIssueKind::InteractiveOffscreen
                )
            })
    }

    /// The work's page: what it is, what AO3 says about it, and what to do.
    ///
    /// The summary is the author's own pitch and the thing most owners read
    /// before deciding to download, so it sits under the byline. It is the
    /// longest field here, so it is the one shortened when the page would
    /// otherwise run off the panel at a large text size, and it is dropped
    /// before the rating or the warnings ever are. Whenever it is cut, the
    /// menu offers the whole of it on a page of its own, so nothing the
    /// author wrote is out of reach at any size.
    fn work_screen(&self, context: &Context) -> Screen {
        let Some(work) = self.current() else {
            let screen = ScreenBuilder::new("fs-work").top_bar("Work");
            let owns_back = !self.link_leads_back();
            // A lookup that could not reach AO3 says why, with the control
            // that fixes it, rather than a line of text and only Back.
            if let (Some(error), None) = (self.lookup_failed, &self.task) {
                let problem = kobo_sdk::failure::Service::new("AO3").explain(error);
                return self
                    .page_button(screen.problem_state(&problem, "lookup-retry"))
                    .owns_back(owns_back)
                    .build();
            }
            let screen = screen.secondary(self.message.as_deref().unwrap_or("Looking up work…"));
            // Not while the answer is on its way, when the work is about to
            // take this screen's place. A wait AO3 asked for can be long, so
            // that one is offered the page.
            let screen = if matches!(
                self.task,
                Some((_, Active::Fetching(_) | Active::Spacing(_)))
            ) {
                screen
            } else {
                self.page_button(screen)
            };
            return screen.owns_back(owns_back).build();
        };
        let summary = work.summary.trim();
        let full_title = work.title.as_str();
        let mut budget = summary.len().min(600);
        let mut title_budget = full_title.len();
        loop {
            let shown = display(summary, budget);
            let title = display(full_title, title_budget);
            let cut = shown != summary || title != full_title || !work.details.is_empty();
            let screen = self.work_screen_with(work, &title, &shown, cut);
            if Self::fits(context, &screen) || (budget == 0 && title_budget <= 24) {
                return screen;
            }
            // Down to the first few words before giving the line up, so the
            // page says what the work is about wherever a line is left. Only
            // a title too long for the panel at this size is cut after that,
            // and the whole of it heads the summary pages.
            if budget > 80 {
                budget = budget * 3 / 4;
            } else if budget > 30 {
                budget -= 25;
            } else if budget > 0 {
                budget = 0;
            } else {
                title_budget = (title_budget * 3 / 4).max(24);
            }
        }
    }

    /// The link behind the work on screen. A link is forgotten nowhere in
    /// particular: opening any other work leaves it naming something else.
    fn linked(&self) -> Option<&Link> {
        let shown = self
            .current()
            .map(|work| &work.id)
            .or_else(|| self.lookup.as_ref().map(|(id, _)| id))?;
        self.link
            .as_ref()
            .filter(|link| !link.arriving && link.id == *shown)
    }

    fn link_leads_back(&self) -> bool {
        self.linked().is_some_and(|link| link.leads_back)
    }

    /// The way to the page itself, for a work Fanshelf cannot show. Whoever
    /// tapped the link wanted to read it, and AO3 may still let them.
    fn page_button(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if self.linked().is_some() {
            screen.button("open-page", "Open page in Browse")
        } else {
            screen
        }
    }

    /// Shows the work a link names, once the shelf has been read.
    fn open_link(&mut self, context: &mut Context) {
        let Some(link) = self.link.as_mut().filter(|link| link.arriving) else {
            return;
        };
        link.arriving = false;
        let id = link.id.clone();
        if self.view == View::Reading {
            self.close_book(context);
        }
        self.work_entry = TextEntry::new().address();
        self.tag_entry = TextEntry::new();
        self.work_menu = false;
        self.feed_menu = false;
        self.confirming = None;
        self.adult = None;
        // The link is where this work was reached from, not the feed or the
        // list that happened to be open before it.
        self.view = View::Shelf;
        self.from_feed = false;
        if self.preview.as_ref().is_some_and(|work| work.id == id) {
            self.view = View::Work;
            self.message = None;
            return;
        }
        self.begin_lookup(context, id, false);
    }

    /// The bar over a work, with what is wanted now and then in its menu.
    ///
    /// Checking is a step an owner takes now and then, and the Updates tab
    /// checks every work at once, so it waits in the menu. On the page it
    /// was a third full-width button, and at the largest text sizes that was
    /// the room the summary and the warnings needed.
    fn work_bar(&self, screen: ScreenBuilder, work: &Work, cut: bool) -> ScreenBuilder {
        let page = self
            .linked()
            .is_some()
            .then_some(("open-page", "Open page in Browse"));
        let summary = |whole| {
            if work.details.is_empty() {
                whole
            } else {
                "Summary & tags"
            }
        };
        let screen = if self.preview.is_some() {
            let screen = screen.top_bar("Work preview");
            match page {
                // The bar holds two of the three. The summary joins the page
                // in the menu, because Back leads away from here and Shelf is
                // the only way on into Fanshelf.
                Some(page) => {
                    let mut menu = vec![page];
                    if cut {
                        menu.push(("summary", summary("Whole summary")));
                    }
                    screen.top_bar_overflow("more", self.work_menu, menu)
                }
                None if cut => screen.top_bar_action("summary", summary("Full summary")),
                None => screen,
            }
        } else {
            let mut menu = vec![("check", "Check for new chapters")];
            menu.extend(page);
            if cut {
                menu.push(("summary", summary("Whole summary")));
            }
            if self.idle() {
                menu.push(("remove-work", "Remove from shelf"));
            }
            screen
                .top_bar("Work")
                .top_bar_overflow("more", self.work_menu, menu)
        };
        screen.top_bar_action("shelf", "Shelf")
    }

    fn work_screen_with(&self, work: &Work, title: &str, summary: &str, cut: bool) -> Screen {
        let preview = self.preview.is_some();
        let mut screen = self
            .work_bar(ScreenBuilder::new("fs-work"), work, cut)
            .heading(title)
            .secondary(format!(
                "{} · {}",
                display(&work.author, 60),
                display(&work.fandom.replace('\n', ", "), 70)
            ));
        let now = reader_now();
        let updated = if work.updated.is_empty() {
            String::new()
        } else {
            format!(
                " · Updated {}",
                inside_sentence(&said_day(&work.updated, now))
            )
        };
        screen = screen
            .text(format!("Rating: {}", display(&work.rating, 90)))
            .text(format!("Warnings: {}", display(&work.warnings, 180)))
            .secondary(if preview {
                format!("Chapters {}{updated}", work.chapters_label())
            } else {
                format!(
                    "Chapters {}{updated} · {}",
                    work.chapters_label(),
                    update_label(work, self.fresh.contains(&work.id), now)
                )
            });
        if !summary.is_empty() && summary != "…" {
            screen = screen.section("Summary").text(summary);
        }
        // What the last tap came to goes first, so opening or checking a
        // removed work is not hidden under the standing note that it was
        // removed.
        if self.task.is_some() || self.upload.is_some() || self.loading.is_some() {
            screen = screen.banner(
                BannerLevel::Info,
                self.message.as_deref().unwrap_or("Working…"),
            );
        } else if let Some(message) = &self.message {
            screen = screen.banner(BannerLevel::Info, message);
        } else if work.download == DownloadState::Removed {
            screen = screen.banner(BannerLevel::Attention, GONE);
        }
        // Pinned to the foot of the panel, where they stay whatever the page
        // above them holds: stacked under the facts they were the first thing
        // a long title or a large text size pushed off the panel.
        screen = if preview {
            screen.action_bar([("save", "Save for later"), ("download", "Download & read")])
        } else if work.download == DownloadState::UpdateAvailable {
            screen.action_bar([("read", "Read"), ("redownload", "Download new chapters")])
        } else if work.downloaded() {
            screen.bottom_action("read", "Read")
        } else {
            screen.bottom_action("download", "Download EPUB")
        };
        if self.confirming == Some(Confirming::Work) {
            let copy = if work.downloaded() {
                "Its downloaded copy and reading place are deleted too."
            } else {
                "You can add it again from its AO3 address."
            };
            screen = screen.confirm(
                "Remove from shelf?",
                format!("{} leaves the shelf. {copy}", display(&work.title, 80)),
                ("remove-work-confirm", "Remove"),
                ("confirm-cancel", "Keep"),
            );
        }
        screen.owns_back(!self.link_leads_back()).build()
    }

    /// The summary and archive tags, a page at a time.
    fn summary_screen(&self, context: &Context) -> Screen {
        let pages = self.summary_pages(context);
        let page = self.summary_page.min(pages.len().saturating_sub(1));
        let mut screen = self.summary_head(page == 0);
        for (_, depth, role, paragraph) in pages.get(page).into_iter().flatten() {
            screen = screen.quote_as(*depth, *role, paragraph);
        }
        if pages.len() > 1 {
            screen = screen
                .page_turns("summary-previous", "summary-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        screen.build()
    }

    /// What sits above the summary: the top bar, and on the first page the
    /// work's title.
    fn summary_head(&self, first: bool) -> ScreenBuilder {
        let screen = ScreenBuilder::new("fs-summary")
            .top_bar(if self.current().is_some_and(|w| !w.details.is_empty()) {
                "Summary & tags"
            } else {
                "Summary"
            })
            .owns_back(true);
        match self.current() {
            Some(work) if first => screen.heading(&work.title),
            _ => screen,
        }
    }

    fn summary_pages(&self, context: &Context) -> Vec<Vec<(u32, u8, QuoteRole, String)>> {
        let Some(work) = self.current() else {
            return Vec::new();
        };
        let paragraphs = work
            .summary
            .lines()
            .chain(work.details.lines())
            .map(str::trim)
            .filter(|paragraph| !paragraph.is_empty())
            .map(|paragraph| (0, 0, QuoteRole::Body, paragraph))
            .collect::<Vec<_>>();
        context.paginate_tagged_under(&paragraphs, false, &self.summary_head(true).build())
    }

    fn follow_screen(&self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new("fs-follow")
            .top_bar("Followed AO3 tags")
            .top_bar_action("add-tag", "Add")
            .top_bar_action("shelf", "Shelf");
        if let Some(message) = &self.message {
            screen = screen.banner(BannerLevel::Info, message);
        }
        if self.tags.is_empty() {
            screen = screen.splash(
                Some(Glyph::Bookmark),
                "No followed tags",
                "Follow a tag to see its newest works.",
            );
        } else {
            let rows = self
                .tags
                .iter()
                .enumerate()
                .map(|(index, tag)| {
                    (
                        format!("tag-{index}"),
                        display(&tag.name, 90),
                        "Newest works in this tag".to_owned(),
                        Glyph::Bookmark,
                    )
                })
                .collect();
            screen = Self::paged(context, screen, self.tag_page, rows);
        }
        screen.owns_back(true).build()
    }

    fn feed_screen(&self, context: &Context) -> Screen {
        let title = self
            .open_tag
            .and_then(|index| self.tags.get(index))
            .map_or("Tag feed", |tag| tag.name.as_str());
        let mut screen = ScreenBuilder::new("fs-feed").top_bar(display(title, 54));
        if self.open_tag.is_some() && self.idle() {
            screen = screen.top_bar_overflow(
                "feed-more",
                self.feed_menu,
                [("unfollow", "Unfollow tag")],
            );
        }
        screen = screen
            .top_bar_action("shelf", "Shelf")
            .secondary("Newest works in this tag on AO3");
        let now = reader_now();
        if self.task.is_some() && self.feed.is_empty() {
            screen = screen.skeleton(6);
        } else if self.feed.is_empty() {
            screen = screen.splash(
                Some(Glyph::Book),
                "No feed entries",
                self.message
                    .as_deref()
                    .unwrap_or("AO3 listed no works for this tag."),
            );
        } else {
            let rows = self
                .feed
                .iter()
                .enumerate()
                .map(|(index, work)| {
                    (
                        format!("feed-{index}"),
                        display(&work.title, 84),
                        format!(
                            "{} · {} · {}",
                            if self.works.iter().any(|w| w.id == work.id) {
                                "On shelf"
                            } else {
                                "Preview"
                            },
                            display(&work.author, 44),
                            display(&said_day(&work.updated, now), 24)
                        ),
                        Glyph::Book,
                    )
                })
                .collect();
            screen = Self::paged(context, screen, self.feed_page, rows);
        }
        if self.confirming == Some(Confirming::Tag) {
            screen = screen.confirm(
                "Unfollow this tag?",
                format!(
                    "{} leaves your followed tags. Works on the shelf stay.",
                    display(title, 80)
                ),
                ("unfollow-confirm", "Unfollow"),
                ("confirm-cancel", "Keep"),
            );
        }
        screen.owns_back(true).build()
    }

    fn updates_screen(&self, context: &Context) -> Screen {
        let mut wips = self
            .works
            .iter()
            .enumerate()
            .filter(|(_, work)| {
                !work.complete
                    || self.fresh.contains(&work.id)
                    || work.download == DownloadState::UpdateAvailable
            })
            .collect::<Vec<_>>();
        wips.sort_by_key(|(_, work)| !self.fresh.contains(&work.id));
        let mut screen = ScreenBuilder::new("fs-updates")
            .top_bar("Updates")
            .top_bar_action("update-all", "Update all")
            .top_bar_action("shelf", "Shelf");
        if let Some(message) = &self.message {
            screen = screen.banner(BannerLevel::Info, message);
        }
        let waiting = self.updates_waiting();
        if waiting > 0 && self.sweep.is_none() {
            screen = screen.secondary(format!(
                "New chapters waiting for {}. Update all downloads them.",
                plural(waiting)
            ));
        }
        if wips.is_empty() {
            screen = screen.splash(
                Some(Glyph::Check),
                "No works in progress",
                "Works in progress appear here.",
            );
        } else {
            let rows = wips
                .iter()
                .map(|(index, work)| {
                    let state = if work.download == DownloadState::UpdateAvailable {
                        "Update waiting to download"
                    } else if self.fresh.contains(&work.id) {
                        "Ready to read · new chapters"
                    } else if work.download == DownloadState::Removed {
                        REMOVED
                    } else if work.last_checked == 0 {
                        "Never checked"
                    } else {
                        "No new chapters at the last check"
                    };
                    (
                        format!("update-{index}"),
                        display(&work.title, 76),
                        format!("{} · {state}", work.chapters_label()),
                        Glyph::Clock,
                    )
                })
                .collect();
            screen = Self::paged(context, screen, self.updates_page, rows);
        }
        screen.owns_back(true).build()
    }

    fn save_works(&self, context: &mut Context) {
        context.store().save(WORKS_KEY, encode_works(&self.works));
    }

    fn save_tags(&self, context: &mut Context) {
        context.store().save(TAGS_KEY, encode_tags(&self.tags));
    }

    fn enqueue(&mut self, context: &mut Context, request: Request) {
        self.queued.push_back(request);
        self.start_next(context);
    }

    fn start_next(&mut self, context: &mut Context) {
        if self.task.is_some() {
            return;
        }
        let Some(request) = self.queued.pop_front() else {
            return;
        };
        if self.sent_request {
            if let Some(task) = context.spawn(Task::Sleep { seconds: 1 }) {
                self.task = Some((task, Active::Spacing(request)));
            }
        } else {
            self.spawn_fetch(context, request);
        }
    }

    fn spawn_fetch(&mut self, context: &mut Context, request: Request) {
        let Some(work) = fetch(&request, &self.works, &self.tags) else {
            self.message = Some("That item is no longer available in this list.".into());
            self.request_failed(context, &request);
            self.start_next(context);
            return;
        };
        if let Some(task) = context.spawn(work) {
            self.sent_request = true;
            self.task = Some((task, Active::Fetching(request)));
        } else {
            self.message = Some("Try again in a moment.".into());
            self.request_failed(context, &request);
        }
    }

    fn backoff(&mut self, context: &mut Context, request: Request, retry_after: u32) {
        self.rate_attempt = self.rate_attempt.saturating_add(1);
        let exponential = 1_u32
            .checked_shl(u32::from(self.rate_attempt.min(6)))
            .unwrap_or(60)
            .min(60);
        let delay = retry_after.max(exponential).clamp(1, 60 * 60);
        self.message = Some(SLOW_DOWN.into());
        if let Some(task) = context.spawn(Task::Sleep { seconds: delay }) {
            self.task = Some((task, Active::Backoff(request)));
        }
    }

    fn open_saved(&mut self, context: &mut Context, index: usize) {
        self.preview = None;
        self.lookup = None;
        self.from_feed = self.view == View::Feed;
        self.from_updates = self.view == View::Updates;
        self.view = View::Work;
        self.open = Some(index);
        self.message = None;
        context.store().load(self.works[index].detail_key());
    }

    fn begin_lookup(&mut self, context: &mut Context, id: String, adult: bool) {
        if let Some(index) = self.works.iter().position(|w| w.id == id) {
            self.open_saved(context, index);
            return;
        }
        self.from_updates = false;
        self.view = View::Work;
        self.open = None;
        self.preview = None;
        self.lookup = Some((id.clone(), adult));
        self.lookup_failed = None;
        self.message = Some("Looking up metadata…".into());
        self.enqueue(context, Request::Lookup { id, adult });
    }

    // A single catalogue must fit the store even when all 96 works have
    // long summaries. Load each extended description only when opened.
    fn save_details(context: &mut Context, work: &Work) {
        if let Some(bytes) = work.detail_bytes() {
            context.store().save(work.detail_key(), bytes);
        } else {
            context.store().forget(work.detail_key());
        }
    }

    fn save_preview(&mut self, context: &mut Context) {
        if self.works.len() >= MAX_WORKS {
            self.message = Some(format!("The shelf is full at {MAX_WORKS} works."));
            return;
        }
        if let Some(work) = self.preview.take() {
            Self::save_details(context, &work);
            self.open = Some(self.works.len());
            self.works.push(work);
            self.save_works(context);
            self.lookup = None;
            self.message = None;
        }
    }

    /// Whether nothing is fetching, waiting, downloading, saving or opening.
    fn idle(&self) -> bool {
        self.task.is_none()
            && self.queued.is_empty()
            && self.downloads.is_empty()
            && self.downloading.is_none()
            && self.upload.is_none()
            && self.loading.is_none()
            && self.sweep.is_none()
    }

    /// Takes the open work off the shelf, with its copy and reading place.
    fn remove_work(&mut self, context: &mut Context) {
        let Some(index) = self
            .open
            .filter(|&index| index < self.works.len() && self.idle())
        else {
            return;
        };
        let work = self.works.remove(index);
        if work.downloaded() {
            context.shelf().remove(shelf_name(&work.id));
            context.shelf().list();
        }
        context.store().forget(place_key(&work.id));
        context.store().forget(work.detail_key());
        if self
            .last_read
            .as_ref()
            .is_some_and(|(id, _)| id == &work.id)
        {
            self.last_read = None;
            context.store().forget(LAST_KEY);
        }
        if self.reading.remove(&work.id) {
            context
                .store()
                .save(READING_KEY, encode_reading(&self.reading));
        }
        if self.fresh.remove(&work.id) {
            context.store().save(FRESH_KEY, encode_reading(&self.fresh));
        }
        self.save_works(context);
        if self.filter.as_ref().is_some_and(|fandom| {
            !self
                .works
                .iter()
                .any(|work| work.fandoms().any(|name| name == fandom))
        }) {
            self.filter = None;
        }
        if self.works.is_empty() {
            self.status = None;
        }
        self.open = None;
        self.shelf_page = 0;
        self.view = View::Shelf;
        self.message = Some(format!(
            "Removed {} from the shelf.",
            display(&work.title, 60)
        ));
    }

    /// Stops following the open tag.
    fn unfollow(&mut self, context: &mut Context) {
        let Some(index) = self
            .open_tag
            .filter(|&index| index < self.tags.len() && self.idle())
        else {
            return;
        };
        let tag = self.tags.remove(index);
        self.save_tags(context);
        self.open_tag = None;
        self.feed.clear();
        self.tag_page = 0;
        self.view = View::Follow;
        self.message = Some(format!("Unfollowed {}.", display(&tag.name, 60)));
    }

    /// Asks for a work's EPUB, after whatever download is already running.
    fn begin_download(&mut self, context: &mut Context, work: usize, open_after: bool) {
        if self.downloading == Some(work) || self.downloads.iter().any(|(w, _)| *w == work) {
            return;
        }
        self.downloads.push_back((work, open_after));
        self.next_download(context);
    }

    fn next_download(&mut self, context: &mut Context) {
        if self.downloading.is_some() || self.upload.is_some() {
            return;
        }
        let Some((work, open_after)) = self.downloads.pop_front() else {
            self.settle_sweep();
            return;
        };
        self.downloading = Some(work);
        self.bytes.clear();
        self.open_after_upload = open_after;
        self.message = Some("Downloading EPUB…".into());
        self.enqueue(context, Request::Epub { work, offset: 0 });
    }

    /// The running download is over, saved or not. The next one starts.
    fn download_ended(&mut self, context: &mut Context) {
        self.downloading = None;
        self.bytes.clear();
        self.draft = None;
        self.next_download(context);
    }

    /// Checks every work in progress and downloads what has new chapters.
    ///
    /// A work already marked as having new chapters is downloaded straight
    /// away rather than checked again: the EPUB AO3 hands over is the latest
    /// one either way.
    fn update_all(&mut self, context: &mut Context) {
        let mut sweep = Sweep::default();
        let mut requests = Vec::new();
        let mut waiting = Vec::new();
        for (index, work) in self.works.iter().enumerate() {
            if work.download == DownloadState::UpdateAvailable {
                sweep.found.insert(index);
                waiting.push(index);
            } else if !work.complete && work.download != DownloadState::Removed {
                sweep.pending.insert(index);
                requests.push(Request::Update {
                    work: index,
                    adult: work.adult,
                });
            }
        }
        if requests.is_empty() && waiting.is_empty() {
            self.message = Some("No works in progress to update.".into());
            return;
        }
        self.message = Some(if requests.is_empty() {
            format!("Downloading new chapters for {}…", plural(waiting.len()))
        } else {
            format!("Checking {} for new chapters…", plural(requests.len()))
        });
        self.sweep = Some(sweep);
        for request in requests {
            self.enqueue(context, request);
        }
        for index in waiting {
            self.begin_download(context, index, false);
        }
    }

    /// Ends a pass of Update all with one sentence, once nothing is left.
    fn settle_sweep(&mut self) {
        let Some(sweep) = &self.sweep else {
            return;
        };
        let downloading = self
            .downloading
            .is_some_and(|work| sweep.found.contains(&work))
            || self
                .downloads
                .iter()
                .any(|(work, _)| sweep.found.contains(work));
        if !sweep.pending.is_empty() || downloading {
            return;
        }
        if sweep.offline && sweep.checked == 0 && sweep.saved == 0 {
            self.message =
                Some("This reader is not on Wi-Fi. Join Wi-Fi, then tap Update all again.".into());
            self.sweep = None;
            return;
        }
        let mut said = if sweep.checked == 0 {
            String::new()
        } else {
            format!("Checked {}. ", plural(sweep.checked))
        };
        said.push_str(&match (sweep.found.len(), sweep.saved) {
            (0, _) if !self.fresh.is_empty() => {
                "No further chapters. Unopened updates are still ready to read.".to_owned()
            }
            (0, _) => "No new chapters.".to_owned(),
            (found, saved) if saved == found => {
                format!("New chapters downloaded for {}.", plural(found))
            }
            (found, saved) => format!(
                "New chapters downloaded for {saved} of {}. Update all tries the rest again.",
                plural(found)
            ),
        });
        if sweep.failed > 0 {
            let _ = write!(said, " {} could not be checked.", plural(sweep.failed));
        }
        if sweep.offline {
            said.push_str(" The reader went off Wi-Fi before the rest.");
        }
        self.message = Some(said);
        self.sweep = None;
    }

    /// An Update request for `work` finished, with or without an answer.
    fn checked(&mut self, work: usize, answered: bool) {
        if let Some(sweep) = &mut self.sweep {
            if sweep.pending.remove(&work) {
                if answered {
                    sweep.checked += 1;
                } else {
                    sweep.failed += 1;
                }
            }
        }
        self.settle_sweep();
    }

    fn finish_lookup(&mut self, id: String, adult: bool, body: &[u8]) {
        if self.view != View::Work
            || !self
                .lookup
                .as_ref()
                .is_some_and(|(pending, consent)| pending == &id && *consent == adult)
        {
            return;
        }
        let text = String::from_utf8_lossy(body);
        match parse_work_page(&id, &text) {
            ParsedWork::Work(mut incoming) => {
                incoming.adult = adult;
                incoming.last_checked = now_seconds();
                self.preview = Some(*incoming);
                self.message = None;
            }
            ParsedWork::AdultInterstitial => {
                self.adult = Some(AdultPurpose::Lookup(id));
                self.view = View::Adult;
                self.message = None;
            }
            ParsedWork::Locked => self.message = Some(LOCKED.into()),
            ParsedWork::Missing => self.message = Some(NOT_FOUND.into()),
            ParsedWork::Malformed => {
                self.message =
                    Some("Couldn't read AO3's answer. Nothing on the shelf changed.".into());
            }
        }
    }

    fn finish_update(&mut self, context: &mut Context, index: usize, adult: bool, body: &[u8]) {
        let Some(existing) = self.works.get(index).cloned() else {
            return;
        };
        let text = String::from_utf8_lossy(body);
        match parse_work_page(&existing.id, &text) {
            ParsedWork::Work(mut incoming) => {
                incoming.adult = adult || existing.adult;
                incoming.last_checked = now_seconds();
                let changed = incoming.chapters > existing.chapters
                    || (!incoming.updated.is_empty() && incoming.updated != existing.updated);
                incoming.download = if changed && existing.downloaded() {
                    DownloadState::UpdateAvailable
                } else {
                    existing.download
                };
                let downloaded = existing.downloaded();
                Self::save_details(context, &incoming);
                self.works[index] = *incoming;
                self.message = Some(if changed && downloaded {
                    "New chapters found. Downloading them now.".into()
                } else if changed {
                    "New chapters found. Download the work to read them offline.".into()
                } else {
                    "No new chapters found.".into()
                });
                self.save_works(context);
                if changed && downloaded {
                    if let Some(sweep) = &mut self.sweep {
                        sweep.found.insert(index);
                    }
                    self.begin_download(context, index, false);
                }
            }
            ParsedWork::AdultInterstitial => {
                self.adult = Some(AdultPurpose::Update(index));
                self.view = View::Adult;
                self.message = None;
            }
            ParsedWork::Locked => self.message = Some(LOCKED.into()),
            ParsedWork::Missing => {
                self.message = Some(self.taken_down(context, index).into());
            }
            ParsedWork::Malformed => {
                self.message =
                    Some("Couldn't read AO3's answer. Nothing on the shelf changed.".into());
            }
        }
    }

    /// AO3 no longer has the work at `index`. One with a copy on the reader
    /// is marked, because the copy is now the only place it can be read.
    fn taken_down(&mut self, context: &mut Context, index: usize) -> &'static str {
        if self.works.get(index).is_some_and(Work::downloaded) {
            self.works[index].download = DownloadState::Removed;
            self.save_works(context);
            GONE
        } else {
            "AO3 no longer has this work."
        }
    }

    /// A downloaded EPUB is on the shelf. The work is marked, and the next
    /// download in line starts.
    fn upload_saved(&mut self, context: &mut Context) {
        self.upload = None;
        if let Some(work) = self.upload_work.take() {
            if let Some(item) = self.works.get_mut(work) {
                item.download = DownloadState::Downloaded;
            }
            if let Some(sweep) = self
                .sweep
                .as_mut()
                .filter(|sweep| sweep.found.contains(&work))
            {
                sweep.saved += 1;
            }
            if !self.open_after_upload {
                if let Some(item) = self.works.get(work) {
                    if self.fresh.insert(item.id.clone()) {
                        context.store().save(FRESH_KEY, encode_reading(&self.fresh));
                    }
                }
            }
            self.save_works(context);
            if self.open_after_upload {
                self.start_read(context, work);
            } else {
                self.message = Some("New chapters downloaded. Your reading place is kept.".into());
            }
        }
        context.shelf().list();
        self.download_ended(context);
    }

    /// What the shelf says its files weigh, for the offline line.
    fn took_shelf_list(&mut self, files: &[(String, u32)]) {
        self.shelf_sizes = Some(files.iter().cloned().collect());
        #[cfg(any(test, not(target_arch = "arm")))]
        self.weigh_demo();
    }

    /// The demonstration shelf has no files behind it, so its copies are
    /// given the weight a short novel would have. Called from both sides,
    /// because the shelf's answer and the demonstration works arrive in
    /// either order.
    #[cfg(any(test, not(target_arch = "arm")))]
    fn weigh_demo(&mut self) {
        if !self.demo {
            return;
        }
        if let Some(sizes) = &mut self.shelf_sizes {
            for work in self.works.iter().filter(|work| work.downloaded()) {
                sizes.entry(shelf_name(&work.id)).or_insert(420 * 1024);
            }
        }
    }

    /// A request that ended without an answer, as far as what waits on it.
    fn request_failed(&mut self, context: &mut Context, request: &Request) {
        match request {
            Request::Update { work, .. } => self.checked(*work, false),
            Request::Epub { work, .. } | Request::Picture { work, .. }
                if self.downloading == Some(*work) =>
            {
                self.download_ended(context);
            }
            _ => {}
        }
    }

    /// A tag's page has said which number its feed is served at: kept with
    /// the tag, so the page is read once per tag, and the feed asked for next
    /// if the tag is still open.
    fn finish_tag_page(&mut self, context: &mut Context, tag: usize, body: &[u8]) {
        let open = self.view == View::Feed && self.open_tag == Some(tag);
        let Some(id) = tag_feed_id(&String::from_utf8_lossy(body)) else {
            if open {
                self.message = Some("AO3 listed no works for this tag.".into());
            }
            return;
        };
        let Some(followed) = self.tags.get_mut(tag) else {
            return;
        };
        followed.feed = Some(id);
        self.save_tags(context);
        if open {
            self.queued.push_front(Request::Feed { tag });
        }
    }

    fn finish_feed(&mut self, body: &[u8]) {
        let text = String::from_utf8_lossy(body);
        self.feed = parse_feed(&text);
        self.feed_page = 0;
        self.message = self
            .feed
            .is_empty()
            .then(|| "AO3 listed no works for this tag.".into());
    }

    fn finish_epub(&mut self, context: &mut Context, work: usize, chunk: &[u8]) {
        if self.bytes.len().saturating_add(chunk.len()) > MAX_EPUB {
            self.message = Some(TOO_LARGE.into());
            self.download_ended(context);
            return;
        }
        let done = chunk.len() < CHUNK as usize;
        self.bytes.extend_from_slice(chunk);
        if !done {
            self.enqueue(
                context,
                Request::Epub {
                    work,
                    offset: u32::try_from(self.bytes.len()).unwrap_or(u32::MAX),
                },
            );
            return;
        }
        let Some(item) = self.works.get(work) else {
            self.download_ended(context);
            return;
        };
        match download::read(item, std::mem::take(&mut self.bytes)) {
            Some(Sent::Epub(epub)) => self.save_epub(context, work, epub),
            Some(Sent::Html(draft)) => {
                self.draft = Some(*draft);
                self.next_picture(context, work);
            }
            None => {
                if !self.ask_for_html(context, work) {
                    self.message = Some(NOT_SENT.into());
                    self.download_ended(context);
                }
            }
        }
    }

    /// Asks for the next picture in a work, or saves the work once it has been
    /// through them all.
    fn next_picture(&mut self, context: &mut Context, work: usize) {
        if let Some(url) = self.draft.as_ref().and_then(Draft::next_picture) {
            let url = url.to_owned();
            self.queued.push_front(Request::Picture { work, url });
            self.start_next(context);
        } else if let Some(epub) = self.draft.take().and_then(Draft::finish) {
            self.save_epub(context, work, epub);
        } else {
            self.message = Some(NOT_SENT.into());
            self.download_ended(context);
        }
    }

    fn finish_picture(&mut self, context: &mut Context, work: usize, bytes: Vec<u8>) {
        if let Some(draft) = &mut self.draft {
            draft.answer(bytes);
            self.next_picture(context, work);
        }
    }

    fn save_epub(&mut self, context: &mut Context, work: usize, epub: Vec<u8>) {
        let Some(item) = self.works.get(work) else {
            self.download_ended(context);
            return;
        };
        let mut upload = ShelfUpload::new(shelf_name(&item.id), epub);
        upload.start(context);
        self.upload = Some(upload);
        self.upload_work = Some(work);
        self.message = Some("Saving EPUB…".into());
    }

    /// Asks for a work's HTML file when its EPUB did not come. Says whether
    /// there was one to ask for.
    ///
    /// Works saved while AO3 made EPUBs carry an EPUB's address. The new one is
    /// kept, so this happens once a work.
    fn ask_for_html(&mut self, context: &mut Context, work: usize) -> bool {
        let Some(item) = self.works.get_mut(work) else {
            return false;
        };
        let Some(html) = download::html_instead(&item.epub) else {
            return false;
        };
        item.epub = html;
        self.save_works(context);
        self.bytes.clear();
        self.enqueue(context, Request::Epub { work, offset: 0 });
        true
    }

    fn start_read(&mut self, context: &mut Context, work: usize) {
        let Some(item) = self.works.get(work) else {
            return;
        };
        if self.open != Some(work) {
            context.store().load(item.detail_key());
        }
        self.open = Some(work);
        self.preview = None;
        context.store().load(place_key(&item.id));
        self.place = None;
        let mut loading = ShelfDownload::new(shelf_name(&item.id)).at_most(MAX_EPUB);
        loading.start(context);
        self.loading = Some(loading);
        self.loading_work = Some(item.id.clone());
        self.message = Some("Opening EPUB…".into());
    }

    fn finish_loading(&mut self, context: &mut Context) {
        let bytes = self
            .loading
            .take()
            .map(ShelfDownload::take)
            .unwrap_or_default();
        if let Some(work) = self
            .loading_work
            .take()
            .and_then(|id| self.works.iter().position(|w| w.id == id))
        {
            self.open_bytes(context, work, &bytes);
        }
    }

    fn open_bytes(&mut self, context: &mut Context, work: usize, bytes: &[u8]) {
        let Some(item) = self.works.get(work) else {
            return;
        };
        match self.book.open_bytes(
            context,
            &shelf_name(&item.id),
            bytes,
            self.place.take().unwrap_or_default(),
        ) {
            Ok(()) => {
                self.reading_id = Some(item.id.clone());
                if self.fresh.remove(&item.id) {
                    context.store().save(FRESH_KEY, encode_reading(&self.fresh));
                }
                self.open = Some(work);
                self.view = View::Reading;
                self.message = None;
            }
            Err(_) => self.message = Some("The downloaded EPUB could not be opened.".into()),
        }
    }

    fn save_place(&mut self, context: &mut Context) {
        // A shelf selection can change while the previous view is still open.
        let Some(id) = self.reading_id.clone() else {
            return;
        };
        let Some(memory) = self.book.memory() else {
            return;
        };
        context.store().save(place_key(&id), memory.encode());
        if let Some(reader) = self.book.reader() {
            let page = reader.page_number();
            self.last_read = Some((id.clone(), page));
            context
                .store()
                .save(LAST_KEY, format!("{id} {page}").into_bytes());
        }
        if self.reading.insert(id) {
            context
                .store()
                .save(READING_KEY, encode_reading(&self.reading));
        }
    }

    fn close_book(&mut self, context: &mut Context) {
        self.save_place(context);
        self.book.close(context);
        self.reading_id = None;
        self.view = View::Work;
    }

    #[cfg(any(test, not(target_arch = "arm")))]
    fn seed_demo(&mut self) {
        if !self.demo || !self.ready() || !self.works.is_empty() || !self.tags.is_empty() {
            return;
        }
        self.works = vec![
            Work {
                id: "9001".into(),
                title: "The Clockwork Garden".into(),
                author: "North Star".into(),
                fandom: "Public Domain Fairy Tales".into(),
                rating: "Teen And Up Audiences".into(),
                warnings: "No Archive Warnings Apply".into(),
                details: String::new(),
                summary: "A synthetic demonstration work.".into(),
                chapters: 13,
                total_chapters: None,
                complete: false,
                updated: "2026-09-01".into(),
                epub: "https://archiveofourown.org/downloads/9001/demo.epub".into(),
                download: DownloadState::UpdateAvailable,
                adult: false,
                last_checked: 1_789_617_600,
            },
            Work {
                id: "9002".into(),
                title: "Лунная библиотека".into(),
                author: "Paper Crane".into(),
                fandom: "Synthetic Library Stories".into(),
                rating: "General Audiences".into(),
                warnings: "No Archive Warnings Apply".into(),
                details: String::new(),
                summary: String::new(),
                chapters: 1,
                total_chapters: Some(1),
                complete: true,
                updated: "2026-08-24".into(),
                epub: "https://archiveofourown.org/downloads/9002/demo.epub".into(),
                download: DownloadState::Downloaded,
                adult: false,
                last_checked: 1_789_617_600,
            },
            Work {
                id: "9003".into(),
                title: "A Field Guide to Small Hours".into(),
                author: "North Star".into(),
                fandom: "Synthetic Library Stories".into(),
                rating: "General Audiences".into(),
                warnings: "No Archive Warnings Apply".into(),
                details: String::new(),
                summary: "A synthetic work in progress.".into(),
                chapters: 4,
                total_chapters: None,
                complete: false,
                updated: "2026-09-10".into(),
                epub: "https://archiveofourown.org/downloads/9003/demo.epub".into(),
                download: DownloadState::NotDownloaded,
                adult: false,
                last_checked: 0,
            },
        ];
        self.tags = vec![
            parse_tag("Public Domain Fairy Tales").unwrap(),
            parse_tag("Synthetic Library Stories").unwrap(),
        ];
        self.reading = ["9002".to_owned()].into_iter().collect();
        self.last_read = Some(("9002".to_owned(), 3));
        self.seed_demo_feed();
        self.weigh_demo();
    }

    fn seed_demo_feed(&mut self) {
        #[cfg(any(test, not(target_arch = "arm")))]
        if self.demo {
            self.feed = vec![
                FeedWork {
                    id: "9005".into(),
                    title: "A Map Made of Starlight".into(),
                    author: "Juniper Vale".into(),
                    updated: "2026-09-02".into(),
                },
                FeedWork {
                    id: "9004".into(),
                    title: "The Borrowed Compass".into(),
                    author: "Rowan Ink".into(),
                    updated: "2026-09-01".into(),
                },
            ];
        }
    }
}

/// Reads a kept place back without the light level kept beside it.
///
/// Until this app could change the front light, its light button moved a
/// number and nothing else, and that number was saved. Obeying it now would
/// dim the lamp, or put it out, on opening a book. The page takes the level
/// the lamp is already at instead.
fn kept_place(bytes: &[u8]) -> Memory {
    let mut place = Memory::decode(bytes);
    place.light = None;
    place
}

impl KoboApp for Fanshelf {
    fn accent(&self) -> Option<kobo_sdk::Accent> {
        Some(kobo_sdk::Accent::Cobalt)
    }

    fn on_start(&mut self, context: &mut Context) {
        context.store().load(WORKS_KEY);
        context.store().load(TAGS_KEY);
        context.store().load(READING_KEY);
        context.store().load(LAST_KEY);
        context.store().load(FRESH_KEY);
        context.shelf().list();
        self.show(context);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Shelf(files) = &result {
            self.took_shelf_list(files);
        }
        if let StoreResult::Loaded { key, value } = &result {
            if key == WORKS_KEY {
                if let Some(value) = value {
                    self.works = decode_works(value);
                    self.works_loaded = true;
                } else {
                    context.store().load(LEGACY_WORKS_KEY);
                }
            } else if key == LEGACY_WORKS_KEY {
                self.works = value.as_deref().map(decode_works).unwrap_or_default();
                if !self.works.is_empty() {
                    self.save_works(context);
                }
                self.works_loaded = true;
            } else if let Some(id) = key.strip_prefix("details.") {
                if let (Some(work), Some(bytes)) =
                    (self.works.iter_mut().find(|w| w.id == id), value)
                {
                    work.restore_details(bytes);
                }
            } else if key == FRESH_KEY {
                self.fresh = value.as_deref().map_or_else(BTreeSet::new, decode_reading);
            } else if key == LAST_KEY {
                self.last_read = value.as_deref().and_then(|bytes| {
                    let (id, page) = std::str::from_utf8(bytes).ok()?.split_once(' ')?;
                    Some((id.to_owned(), page.parse().ok()?))
                });
            } else if key == READING_KEY {
                self.reading = value
                    .as_deref()
                    .map_or_else(std::collections::BTreeSet::new, decode_reading);
            } else if key == TAGS_KEY {
                self.tags = value.as_deref().map(decode_tags).unwrap_or_default();
                self.tags_loaded = true;
            } else if self
                .loading_work
                .as_ref()
                .or(self.reading_id.as_ref())
                .is_some_and(|id| place_key(id) == *key)
            {
                let mut memory = value.as_deref().map_or_else(Memory::default, kept_place);
                if self.loading_work.is_some() {
                    self.place = Some(memory);
                } else {
                    // The lamp was read when the book opened, and may have
                    // answered before the place did.
                    memory.light = self.book.memory().and_then(|open| open.light);
                    self.book.restore(context, memory);
                }
            }
        }
        #[cfg(any(test, not(target_arch = "arm")))]
        self.seed_demo();
        if self.ready() {
            self.open_link(context);
        }

        if let Some(progress) = self
            .upload
            .as_mut()
            .map(|upload| upload.advance(context, &result))
        {
            match progress {
                ShelfProgress::Done => self.upload_saved(context),
                ShelfProgress::Failed(_) => {
                    self.upload = None;
                    self.upload_work = None;
                    self.message = Some(
                        "The EPUB could not be saved. The previous shelf copy is unchanged.".into(),
                    );
                    self.download_ended(context);
                }
                ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => {}
            }
        }
        if let Some(progress) = self
            .loading
            .as_mut()
            .map(|loading| loading.advance(context, &result))
        {
            match progress {
                ShelfProgress::Done => {
                    self.finish_loading(context);
                }
                ShelfProgress::Failed(_) => {
                    self.loading = None;
                    self.loading_work = None;
                    self.message = Some("This downloaded EPUB is no longer on the reader.".into());
                }
                ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => {}
            }
        }
        self.show(context);
    }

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

    #[allow(clippy::too_many_lines)]
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.view == View::Reading {
            if let Some(outcome) = self.book.act(context, action) {
                match outcome {
                    Outcome::Close => self.close_book(context),
                    Outcome::Save => self.save_place(context),
                    Outcome::Light(level) => context.device().set_frontlight(level),
                    Outcome::Elsewhere | Outcome::Repaint => {}
                }
                self.show(context);
                return;
            }
        }
        // Back is the way out of a typing screen, so it is not offered to the
        // field first: the field has no use for it, and the screen it was
        // pressed on would stay put.
        if matches!(self.view, View::Add | View::AddTag) && action != ActionId::BACK {
            let entry = if self.view == View::Add {
                &mut self.work_entry
            } else {
                &mut self.tag_entry
            };
            match entry.handle(action) {
                Some(Typing::Submitted(entered)) => self.submitted(context, entered),
                // Backing out of the reader's keyboard is leaving the screen
                // it was opened from, as Back always was.
                Some(Typing::Cancelled | Typing::Saved | Typing::Refused(_)) => {
                    self.view = if self.view == View::Add {
                        View::Shelf
                    } else {
                        View::Follow
                    };
                    self.message = None;
                }
                Some(Typing::Changed) | None => {}
            }
            self.show(context);
            return;
        }

        if self.view == View::Work && action == action_id("more") {
            self.work_menu = true;
            self.show(context);
            return;
        }
        if self.view == View::Feed && action == action_id("feed-more") {
            self.feed_menu = true;
            self.show(context);
            return;
        }
        // A tap outside the open menu or question arrives as Back, and only
        // closes it.
        if (self.work_menu || self.feed_menu || self.confirming.is_some())
            && action == ActionId::BACK
        {
            self.work_menu = false;
            self.feed_menu = false;
            self.confirming = None;
            self.show(context);
            return;
        }
        self.work_menu = false;
        self.feed_menu = false;
        if self.shelf_action(context, action) {
            self.show(context);
            return;
        }
        if action == action_id("remove-work") {
            self.confirming = Some(Confirming::Work);
            self.message = None;
        } else if action == action_id("unfollow") {
            self.confirming = Some(Confirming::Tag);
            self.message = None;
        } else if action == action_id("confirm-cancel") {
            self.confirming = None;
        } else if action == action_id("remove-work-confirm") {
            self.confirming = None;
            self.remove_work(context);
        } else if action == action_id("unfollow-confirm") {
            self.confirming = None;
            self.unfollow(context);
        } else if action == action_id("lookup-retry") {
            if let Some((id, adult)) = self.lookup.clone() {
                self.begin_lookup(context, id, adult);
            }
        } else if action == action_id("summary") {
            self.summary_page = 0;
            self.view = View::Summary;
        } else if action == action_id("summary-previous") {
            self.summary_page = self.summary_page.saturating_sub(1);
        } else if action == action_id("summary-next") {
            let last = self.summary_pages(context).len().saturating_sub(1);
            self.summary_page = self.summary_page.saturating_add(1).min(last);
        } else if action == action_id("follow") {
            self.view = View::Follow;
            self.tag_page = 0;
            self.message = None;
        } else if action == action_id("updates") {
            self.view = View::Updates;
            self.updates_page = 0;
            self.message = None;
        } else if action == action_id("shelf") {
            self.view = View::Shelf;
            self.preview = None;
            self.confirm_remove = false;
            self.message = None;
        } else if action == action_id("add-tag") {
            self.tag_entry.open();
            self.view = View::AddTag;
            self.message = None;
        } else if action == action_id("adult-confirm") {
            if let Some(purpose) = self.adult.take() {
                match purpose {
                    AdultPurpose::Lookup(id) => self.begin_lookup(context, id, true),
                    AdultPurpose::Update(work) => {
                        self.view = View::Work;
                        self.enqueue(context, Request::Update { work, adult: true });
                    }
                }
            }
        } else if action == action_id("open-page") {
            if let Some(link) = self.linked() {
                let url = link.url.clone();
                context.open_url(&url);
            }
        } else if action == action_id("adult-cancel") && self.link_leads_back() && self.idle() {
            // Back where the link was tapped. Ending is how an application
            // goes there by itself, and nothing here is under way.
            context.exit();
            return;
        } else if action == action_id("adult-cancel") {
            self.adult = None;
            self.view = if self.from_feed && self.open_tag.is_some() {
                View::Feed
            } else {
                View::Shelf
            };
            self.message = Some("Adult view was not requested.".into());
        } else if let Some(index) =
            (0..self.works.len()).find(|index| action == action_id(&format!("work-{index}")))
        {
            self.open_saved(context, index);
        } else if let Some(index) =
            (0..self.tags.len()).find(|index| action == action_id(&format!("tag-{index}")))
        {
            self.open_tag = Some(index);
            self.feed.clear();
            self.feed_page = 0;
            self.view = View::Feed;
            self.message = None;
            if self.demo_enabled() {
                self.seed_demo_feed();
            } else {
                let known = self.tags.get(index).is_some_and(|tag| tag.feed.is_some());
                self.enqueue(
                    context,
                    if known {
                        Request::Feed { tag: index }
                    } else {
                        Request::TagPage { tag: index }
                    },
                );
            }
        } else if let Some(index) =
            (0..self.feed.len()).find(|index| action == action_id(&format!("feed-{index}")))
        {
            if let Some(item) = self.feed.get(index) {
                self.from_feed = true;
                self.begin_lookup(context, item.id.clone(), false);
            }
        } else if let Some(index) =
            (0..self.works.len()).find(|index| action == action_id(&format!("update-{index}")))
        {
            self.open_saved(context, index);
        } else if action == action_id("update-all") {
            self.update_all(context);
        } else if action == action_id("page-prev") || action == action_id("page-next") {
            // Clamp from the page actually shown, including after a collection
            // shrinks. Repeated turns at either boundary must remain harmless.
            let (page, total) = self
                .screen(context)
                .page_turns
                .and_then(|turns| turns.position)
                .unwrap_or((1, 1));
            let current = usize::from(page.saturating_sub(1));
            let next = if action == action_id("page-prev") {
                current.saturating_sub(1)
            } else {
                current
                    .saturating_add(1)
                    .min(usize::from(total.saturating_sub(1)))
            };
            match self.view {
                View::Shelf => self.shelf_page = next,
                View::Follow => self.tag_page = next,
                View::Fandoms => self.fandom_page = next,
                View::Feed => self.feed_page = next,
                View::Updates => self.updates_page = next,
                View::Manage => self.manage_page = next,
                _ => {}
            }
        } else if action == action_id("save") && self.preview.is_some() {
            self.save_preview(context);
            if self.open.is_some() {
                self.view = if self.from_feed {
                    View::Feed
                } else {
                    View::Shelf
                };
                self.message = Some("Saved for later.".into());
            }
        } else if action == action_id("download") {
            if self.preview.is_some() {
                self.save_preview(context);
            }
            if let Some(work) = self.open {
                self.begin_download(context, work, true);
            }
        } else if action == action_id("redownload") {
            if let Some(work) = self.open {
                self.begin_download(context, work, false);
            }
        } else if action == action_id("read") {
            if let Some(work) = self.open {
                self.start_read(context, work);
            }
        } else if action == action_id("check") {
            if let Some(work) = self.open {
                let adult = self.works[work].adult;
                self.message = Some("Checking AO3 now…".into());
                self.enqueue(context, Request::Update { work, adult });
            }
        } else if action == ActionId::BACK {
            if self.view == View::Work {
                self.preview = None;
                self.lookup = None;
            }
            match self.view {
                View::Manage if self.confirm_remove => self.confirm_remove = false,
                View::Work if self.from_updates => self.view = View::Updates,
                View::Work | View::Adult if self.from_feed && self.open_tag.is_some() => {
                    self.view = View::Feed;
                }
                View::Work
                | View::Follow
                | View::Updates
                | View::Add
                | View::Adult
                | View::Fandoms
                | View::Manage => {
                    self.view = View::Shelf;
                }
                View::Feed | View::AddTag => self.view = View::Follow,
                View::Summary => self.view = View::Work,
                View::Reading => self.close_book(context),
                View::Shelf => {}
            }
            self.message = None;
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, id: TaskId, outcome: TaskOutcome) {
        if self.book.woke(context, id, &outcome) != Step::Elsewhere {
            self.show(context);
            return;
        }
        let Some((_, active)) = self.task.take_if(|(known, _)| *known == id) else {
            return;
        };
        match active {
            Active::Spacing(request) | Active::Backoff(request) => {
                if matches!(outcome, TaskOutcome::Completed(_)) {
                    self.spawn_fetch(context, request);
                } else {
                    self.request_failed(context, &request);
                }
            }
            Active::Fetching(request) => match outcome {
                TaskOutcome::Completed(body) => {
                    self.rate_attempt = 0;
                    match request {
                        Request::Lookup { id, adult } => {
                            self.finish_lookup(id, adult, &body);
                        }
                        Request::Update { work, adult } => {
                            self.finish_update(context, work, adult, &body);
                            self.checked(work, true);
                        }
                        Request::TagPage { tag } => self.finish_tag_page(context, tag, &body),
                        Request::Feed { .. } => self.finish_feed(&body),
                        Request::Epub { work, .. } => self.finish_epub(context, work, &body),
                        Request::Picture { work, .. } => self.finish_picture(context, work, body),
                    }
                    self.start_next(context);
                }
                // The words are what was asked for. A picture its own site
                // will not send is left out, whatever the reason, unless the
                // reader is off Wi-Fi: then none would come, and the download
                // can be tried again whole.
                TaskOutcome::Failed(error)
                    if error != TaskError::Offline
                        && matches!(request, Request::Picture { .. }) =>
                {
                    if let Request::Picture { work, .. } = request {
                        self.finish_picture(context, work, Vec::new());
                    }
                    self.start_next(context);
                }
                TaskOutcome::Failed(TaskError::RateLimited(seconds)) => {
                    self.backoff(context, request, seconds);
                }
                TaskOutcome::Failed(TaskError::Unauthorized) => {
                    self.message = Some(LOCKED.into());
                    self.request_failed(context, &request);
                    self.start_next(context);
                }
                TaskOutcome::Failed(TaskError::NotFound) => {
                    if let Request::Epub { work, .. } = request {
                        if self.ask_for_html(context, work) {
                            self.show(context);
                            return;
                        }
                    }
                    self.message = Some(match request {
                        Request::Update { work, .. } => self.taken_down(context, work).into(),
                        Request::Epub { .. } | Request::Picture { .. } => NOT_SENT.into(),
                        Request::TagPage { .. } | Request::Feed { .. } => NO_TAG.into(),
                        Request::Lookup { .. } => NOT_FOUND.into(),
                    });
                    self.request_failed(context, &request);
                    self.start_next(context);
                }
                TaskOutcome::Failed(error) => {
                    if matches!(request, Request::Lookup { .. }) {
                        self.lookup_failed = Some(error);
                    }
                    if error == TaskError::Offline {
                        if let Some(sweep) = &mut self.sweep {
                            sweep.offline = true;
                        }
                    }
                    self.message = Some(match error {
                        TaskError::Offline => OFFLINE.into(),
                        TaskError::TooLarge if matches!(request, Request::Epub { .. }) => {
                            TOO_LARGE.into()
                        }
                        TaskError::TooLarge => {
                            "AO3 returned more data than Fanshelf's safety limit.".into()
                        }
                        _ => "AO3 did not answer this request.".into(),
                    });
                    self.request_failed(context, &request);
                    self.start_next(context);
                }
                TaskOutcome::Cancelled => {
                    self.request_failed(context, &request);
                    self.start_next(context);
                }
            },
        }
        self.show(context);
    }

    fn on_open_url(&mut self, context: &mut Context, url: &str) {
        let Some(id) = linked_work(url) else {
            // Not a work after all, so it is a page.
            context.open_url(url);
            return;
        };
        self.link = Some(Link {
            id,
            url: url.to_owned(),
            arriving: true,
            leads_back: true,
        });
        if self.ready() {
            self.open_link(context);
        }
        self.show(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        if let Some(link) = self.link.as_mut().filter(|link| link.leads_back) {
            link.leads_back = false;
            self.show(context);
        }
    }

    fn on_exit(&mut self, context: &mut Context) {
        self.save_place(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("fanshelf", Fanshelf::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fanshelf: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{AppRunner, Command, StoreRequest};
    use kobo_ui::{Chrome, Node, CLARA_BW_METRICS};

    #[test]
    fn a_mistyped_work_comes_back_in_the_field_with_the_reason_under_the_prompt() {
        let mut runner = AppRunner::new(Fanshelf::default());
        let opened = runner.action(action_id("add"));
        let Some(kobo_sdk::DeviceRequest::TypeText { kind, .. }) =
            kobo_sdk::keyboard::testing::asked(&opened)
        else {
            panic!("Add did not ask for the reader's keyboard");
        };
        assert_eq!(*kind, kobo_sdk::FieldKind::Address);
        let refused = runner.type_text("nonsense");
        let Some(kobo_sdk::DeviceRequest::TypeText { hint, initial, .. }) =
            kobo_sdk::keyboard::testing::asked(&refused)
        else {
            panic!("the field did not come back for a correction");
        };
        assert!(
            hint.starts_with("That is not an AO3 work address or number."),
            "{hint}"
        );
        assert_eq!(initial, "nonsense");
        runner.cancel_text();
        assert_eq!(runner.app().view, View::Shelf);
        assert_eq!(runner.app().message, None);
    }

    #[test]
    fn a_tag_is_typed_with_a_space_bar_and_backing_out_returns_to_the_followed_tags() {
        let mut runner = AppRunner::new(Fanshelf {
            view: View::Follow,
            ..Fanshelf::default()
        });
        let opened = runner.action(action_id("add-tag"));
        let Some(kobo_sdk::DeviceRequest::TypeText { kind, .. }) =
            kobo_sdk::keyboard::testing::asked(&opened)
        else {
            panic!("Add did not ask for the reader's keyboard");
        };
        assert_eq!(*kind, kobo_sdk::FieldKind::Text);
        runner.cancel_text();
        assert_eq!(runner.app().view, View::Follow);
    }

    fn work() -> Work {
        Work {
            id: "42".into(),
            title: "A safe synthetic work".into(),
            author: "Example Author".into(),
            fandom: "Public Domain Tales".into(),
            rating: "Mature".into(),
            warnings: "Graphic Depictions Of Violence".into(),
            details: String::new(),
            summary: String::new(),
            chapters: 40,
            total_chapters: None,
            complete: false,
            updated: "2026-09-01".into(),
            epub: "https://archiveofourown.org/downloads/42/work.epub".into(),
            download: DownloadState::NotDownloaded,
            adult: false,
            last_checked: 0,
        }
    }

    fn node_label(node: &Node) -> Option<&str> {
        match node {
            Node::Heading { text, .. }
            | Node::Text { text, .. }
            | Node::Secondary { text, .. }
            | Node::Button { label: text, .. } => Some(text),
            _ => None,
        }
    }

    #[test]
    fn rating_and_warnings_precede_download_action() {
        let app = Fanshelf {
            works: vec![work()],
            open: Some(0),
            view: View::Work,
            ..Fanshelf::default()
        };
        let screen = app.screen(&AppRunner::new(Fanshelf::default()).context());
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        let top_of = |prefix: &str| {
            layout
                .nodes
                .iter()
                .find(|node| {
                    node.text_lines
                        .first()
                        .is_some_and(|line| line.starts_with(prefix))
                })
                .map(|node| node.rect.y)
                .unwrap()
        };
        let download = layout.rect_of_action(action_id("download")).unwrap();
        assert!(top_of("Rating:") < download.y && top_of("Warnings:") < download.y);
    }

    #[test]
    fn every_network_request_has_the_distinct_user_agent() {
        let task = fetch(
            &Request::Lookup {
                id: "42".into(),
                adult: false,
            },
            &[],
            &[],
        )
        .unwrap();
        let Task::Fetch { headers, .. } = task else {
            panic!("not a fetch");
        };
        assert!(headers
            .iter()
            .any(|header| header.name == "User-Agent" && header.value == UA));
    }

    #[test]
    fn a_missing_v2_shelf_loads_and_republishes_the_original_shelf() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        let commands = runner.store_result(StoreResult::Loaded {
            key: WORKS_KEY.into(),
            value: None,
        });
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::Load { key }) if key == LEGACY_WORKS_KEY
        )));
        let commands = runner.store_result(StoreResult::Loaded {
            key: LEGACY_WORKS_KEY.into(),
            value: Some(b"123|Saved work|work-123.epub".to_vec()),
        });
        assert_eq!(runner.app().works[0].id, "123");
        assert!(runner.app().works_loaded);
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::Save { key, .. }) if key == WORKS_KEY
        )));
    }

    #[test]
    fn a_second_ao3_request_waits_one_second_and_never_overlaps() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().works = vec![work()];
        runner.app_mut().works_loaded = true;
        runner.app_mut().tags_loaded = true;
        runner.app_mut().open = Some(0);
        runner.app_mut().view = View::Work;
        let commands = runner.action(action_id("check"));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn {
                work: Task::Fetch { .. },
                ..
            }
        )));
        let first = runner.app().task.as_ref().unwrap().0;
        runner.app_mut().queued.push_back(Request::Feed { tag: 0 });
        let commands = runner.task_outcome(first, TaskOutcome::Completed(Vec::new()));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn {
                work: Task::Sleep { seconds: 1 },
                ..
            }
        )));
        assert_eq!(
            runner.app().task.as_ref().map(|(_, active)| active),
            Some(&Active::Spacing(Request::Feed { tag: 0 }))
        );
    }

    #[test]
    fn retry_after_drives_conservative_backoff() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().works = vec![work()];
        runner.app_mut().open = Some(0);
        runner.app_mut().view = View::Work;
        let commands = runner.action(action_id("check"));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn {
                work: Task::Fetch { .. },
                ..
            }
        )));
        let task = runner.app().task.as_ref().unwrap().0;
        let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::RateLimited(17)));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn {
                work: Task::Sleep { seconds: 17 },
                ..
            }
        )));
        assert_eq!(runner.app().message.as_deref(), Some(SLOW_DOWN));
    }

    #[test]
    fn manage_counts_track_download_states() {
        let mut app = Fanshelf {
            works: vec![work()],
            ..Fanshelf::default()
        };
        assert_eq!(app.updates_waiting(), 0);
        assert_eq!(app.removable().count(), 0);
        app.works[0].download = DownloadState::UpdateAvailable;
        assert_eq!(app.updates_waiting(), 1);
        assert_eq!(app.removable().count(), 1);
        app.works[0].download = DownloadState::Downloaded;
        assert_eq!(app.updates_waiting(), 0);
        assert_eq!(app.removable().count(), 1);
        app.works[0].download = DownloadState::Removed;
        assert_eq!(app.removable().count(), 0);
    }

    #[test]
    fn shelf_filter_groups_by_fandom_and_restores_the_whole_shelf() {
        let mut app = Fanshelf::default();
        let mut fairy = work();
        fairy.fandom = "Fairy Tales".into();
        let mut stars = work();
        stars.id = "42".into();
        stars.fandom = "Star Stories".into();
        app.works = vec![fairy, stars];
        assert_eq!(
            app.fandoms(),
            [
                ("Fairy Tales".to_owned(), 1),
                ("Star Stories".to_owned(), 1),
            ]
        );
        assert_eq!(app.visible(), [0, 1]);
        app.filter = Some("Star Stories".to_owned());
        assert_eq!(app.visible(), [1]);
        app.filter = Some("Unknown".to_owned());
        assert!(app.visible().is_empty());
        app.filter = None;
        assert_eq!(app.visible(), [0, 1]);
    }

    #[test]
    fn shelf_badge_prefers_update_then_never_checked_then_reading() {
        let mut work = work();
        let mut reading = std::collections::BTreeSet::new();
        let mut fresh = BTreeSet::new();
        work.download = DownloadState::UpdateAvailable;
        assert_eq!(
            Fanshelf::badge(&work, &reading, &fresh),
            " · update waiting"
        );
        work.download = DownloadState::NotDownloaded;
        work.last_checked = 0;
        assert_eq!(
            Fanshelf::badge(&work, &reading, &fresh),
            " · updates unchecked"
        );
        work.complete = true;
        work.download = DownloadState::Downloaded;
        assert_eq!(Fanshelf::badge(&work, &reading, &fresh), " · offline");
        reading.insert(work.id.clone());
        assert_eq!(Fanshelf::badge(&work, &reading, &fresh), " · reading");
        fresh.insert(work.id.clone());
        assert_eq!(Fanshelf::badge(&work, &reading, &fresh), " · new chapters");
    }

    /// The archive's page for work 42, with `chapters` chapters posted.
    fn page(chapters: u16) -> Vec<u8> {
        format!(
            r#"<html><body><h2 class="title heading">A safe synthetic work</h2>
            <a rel="author" href="/users/x">Example Author</a>
            <dd class="chapters">{chapters}/?</dd>
            <dd class="updated">2026-10-0{}</dd>
            <a href="/downloads/42/work.epub?updated_at={chapters}">EPUB</a>
            </body></html>"#,
            chapters % 9 + 1
        )
        .into_bytes()
    }

    fn spawned(commands: &[Command]) -> Option<TaskId> {
        commands.iter().find_map(|command| match command {
            Command::Spawn { task, .. } => Some(*task),
            _ => None,
        })
    }

    /// Answers whatever is running, spacing sleeps included, until a fetch
    /// for `wanted` is the one in flight.
    fn run_until(runner: &mut AppRunner<Fanshelf>, wanted: &Request) {
        for _ in 0..8 {
            match runner.app().task.clone() {
                Some((_, Active::Fetching(request))) if request == *wanted => return,
                Some((task, Active::Spacing(_) | Active::Backoff(_))) => {
                    runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
                }
                other => panic!("waiting for {wanted:?}, found {other:?}"),
            }
        }
        panic!("{wanted:?} was never asked for");
    }

    fn answer(runner: &mut AppRunner<Fanshelf>, body: Vec<u8>) -> Vec<Command> {
        let task = runner.app().task.as_ref().unwrap().0;
        runner.task_outcome(task, TaskOutcome::Completed(body))
    }

    #[test]
    fn preview_is_discardable_and_saving_does_not_fetch_again() {
        let mut runner = AppRunner::new(Fanshelf {
            view: View::Feed,
            open_tag: Some(0),
            feed: vec![FeedWork {
                id: "42".into(),
                ..FeedWork::default()
            }],
            ..Fanshelf::default()
        });
        for save in [false, true] {
            runner.action(action_id("feed-0"));
            run_until(
                &mut runner,
                &Request::Lookup {
                    id: "42".into(),
                    adult: false,
                },
            );
            let commands = answer(&mut runner, page(2));
            assert!(runner.app().works.is_empty());
            assert!(runner.app().preview.is_some());
            assert!(!commands
                .iter()
                .any(|c| matches!(c, Command::Store(StoreRequest::Save { .. }))));
            if save {
                let commands = runner.action(action_id("save"));
                assert!(commands.iter().any(
                    |c| matches!(c,Command::Store(StoreRequest::Save{key,..}) if key==WORKS_KEY)
                ));
            } else {
                runner.action(ActionId::BACK);
                assert!(runner.app().works.is_empty());
            }
            assert_eq!(runner.app().view, View::Feed);
            assert!(runner.app().preview.is_none());
        }
        let commands = runner.action(action_id("feed-0"));
        assert!(spawned(&commands).is_none());
        assert_eq!(runner.app().open, Some(0));
        assert_eq!(runner.app().works.len(), 1);
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Feed);
    }

    #[test]
    fn backing_out_before_the_archive_answers_leaves_the_shelf_unchanged() {
        let mut runner = AppRunner::new(Fanshelf {
            view: View::Feed,
            open_tag: Some(0),
            feed: vec![FeedWork {
                id: "42".into(),
                ..FeedWork::default()
            }],
            ..Fanshelf::default()
        });
        runner.action(action_id("feed-0"));
        runner.action(ActionId::BACK);
        answer(&mut runner, page(2));
        assert!(runner.app().preview.is_none());
        assert!(runner.app().works.is_empty());
        assert_eq!(runner.app().view, View::Feed);
    }

    #[test]
    fn a_saved_update_opens_locally_and_back_returns_to_updates() {
        let mut runner = AppRunner::new(Fanshelf {
            works: vec![work()],
            view: View::Updates,
            ..Fanshelf::default()
        });
        let commands = runner.action(action_id("update-0"));
        assert_eq!(runner.app().view, View::Work);
        assert!(spawned(&commands).is_none());
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Updates);
    }

    #[test]
    fn crossovers_filters_and_selected_copies_respect_the_visible_shelf() {
        let mut app = collection_tests::collection_app();
        app.works.truncate(4);
        app.works[0].fandom = "Two, Together\nStar Stories\nStar Stories".into();
        app.works[1].fandom = "Star Stories".into();
        app.works[2].fandom = "Star Stories".into();
        app.works[2].download = DownloadState::Removed;
        app.works[3].fandom = "Another series".into();
        app.works[3].complete = true;
        app.reading.insert("9000".into());
        app.fresh.insert("9000".into());
        assert_eq!(
            app.fandoms(),
            [
                ("Another series".into(), 1),
                ("Star Stories".into(), 3),
                ("Two, Together".into(), 1)
            ]
        );
        let mut runner = AppRunner::new(app);
        for (filter, visible) in [
            ("complete", vec![3]),
            ("ongoing", vec![0, 1, 2]),
            ("unread", vec![1, 2, 3]),
            ("offline", vec![0, 1, 2, 3]),
            ("fandom-1", vec![0, 1, 2]),
        ] {
            runner.action(action_id("filter"));
            runner.action(action_id(filter));
            assert_eq!(runner.app().visible(), visible);
        }
        runner.action(action_id("manage"));
        assert!(runner.app().selected.is_empty());
        runner.action(action_id("select-all"));
        assert_eq!(runner.app().selected.len(), 2);
        runner.action(action_id("copy-9001"));
        runner.action(action_id("manage-remove"));
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Manage);
        assert!(!runner.app().confirm_remove);
        runner.action(action_id("manage-remove"));
        let commands = runner.action(action_id("remove-copies"));
        let removed = commands
            .iter()
            .filter_map(|c| match c {
                Command::Store(StoreRequest::ShelfRemove { name }) => Some(name.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(removed, [shelf_name("9000")]);
        let app = runner.app();
        assert_eq!(app.works.len(), 4);
        assert!(!app.works[0].downloaded());
        assert!(app.works[1..].iter().all(Work::downloaded));
        assert!(app.reading.contains("9000"));
        assert!(!app.fresh.contains("9000"));
    }

    #[test]
    fn resume_loads_the_last_book_and_its_place_only_while_visible_and_downloaded() {
        let mut app = collection_tests::collection_app();
        app.works.truncate(2);
        let mut runner = AppRunner::new(app);
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: LAST_KEY.into(),
            value: Some(b"9001 3".to_vec()),
        });
        assert!(offers(&runner.app().screen(&runner.context()), "resume"));
        let commands = runner.action(action_id("resume"));
        assert!(commands.iter().any(
            |cmd| matches!(cmd,Command::Store(StoreRequest::Load{key}) if *key==place_key("9001"))
        ));
        assert_eq!(runner.app().open, Some(1));
        runner.app_mut().filter = Some(runner.app().works[0].fandom.clone());
        assert!(!offers(&runner.app().screen(&runner.context()), "resume"));
        runner.app_mut().filter = None;
        runner.app_mut().works[1].download = DownloadState::NotDownloaded;
        assert!(!offers(&runner.app().screen(&runner.context()), "resume"));
    }

    /// The light button moved a number and not the lamp before this app could
    /// change the light, so a place may carry a level nobody ever saw.
    #[test]
    fn a_light_level_kept_before_the_button_worked_leaves_the_lamp_alone() {
        let place = Memory {
            at: 7,
            light: Some(0),
            ..Memory::default()
        };
        let kept = kept_place(&place.encode());
        assert_eq!(kept.light, None, "the old level would be obeyed");
        assert_eq!(kept.at, 7, "the reading place was lost with it");
    }

    #[test]
    fn checking_a_downloaded_work_downloads_its_new_chapters_without_another_tap() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        let mut downloaded = work();
        downloaded.download = DownloadState::Downloaded;
        runner.app_mut().works = vec![downloaded];
        runner.app_mut().open = Some(0);
        runner.app_mut().view = View::Work;
        runner.action(action_id("check"));
        answer(&mut runner, page(41));
        assert_eq!(runner.app().downloading, Some(0));
        let epub = Request::Epub { work: 0, offset: 0 };
        run_until(&mut runner, &epub);
        answer(&mut runner, b"PK\x03\x04 a small epub".to_vec());
        assert!(runner.app().upload.is_some(), "the chapters were not saved");
        runner.store_result(StoreResult::ShelfWritten {
            name: shelf_name("42"),
            size: 17,
        });
        let app = runner.app();
        assert_eq!(app.works[0].download, DownloadState::Downloaded);
        assert_eq!(app.downloading, None);
        assert!(app.fresh.contains("42"), "new chapters lost their mark");
    }

    /// A one pixel PNG.
    const PIXEL: &[u8] =
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\0\0\0\0\x3a\x7e\x9b\x55\
        \0\0\0\nIDATx\x9cc\xf8\x0f\0\x01\x01\x01\0\x1b\xb6\xee\x56\0\0\0\0IEND\xaeB`\x82";

    /// Runs a download whose work names two pictures, answering the pictures
    /// with `answers`.
    fn download_with_pictures(answers: Vec<TaskOutcome>) -> AppRunner<Fanshelf> {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().works = vec![Work {
            epub: "https://archiveofourown.org/downloads/42/work.html".into(),
            ..work()
        }];
        runner.app_mut().open = Some(0);
        runner.app_mut().view = View::Work;
        runner.action(action_id("download"));
        run_until(&mut runner, &Request::Epub { work: 0, offset: 0 });
        answer(
            &mut runner,
            download::tests::downloaded(&[(
                "One",
                "<p>Words.<img src=\"https://art.example/1.png\" /></p>\
                 <p><img src=\"http://art.example/2.png?a=1&amp;b=2\" /></p>",
            )]),
        );
        let addresses = [
            "https://art.example/1.png",
            "https://art.example/2.png?a=1&b=2",
        ];
        for (url, outcome) in addresses.into_iter().zip(answers) {
            run_until(
                &mut runner,
                &Request::Picture {
                    work: 0,
                    url: url.into(),
                },
            );
            assert!(runner.app().upload.is_none(), "saved before its pictures");
            let task = runner.app().task.as_ref().unwrap().0;
            runner.task_outcome(task, outcome);
        }
        runner
    }

    #[test]
    fn a_work_is_saved_after_its_pictures_have_been_asked_for() {
        let runner = download_with_pictures(vec![
            TaskOutcome::Completed(PIXEL.to_vec()),
            TaskOutcome::Completed(PIXEL.to_vec()),
        ]);
        assert!(runner.app().upload.is_some(), "the work was not saved");
        assert_eq!(runner.app().draft, None);
    }

    #[test]
    fn a_picture_that_will_not_come_does_not_cost_the_work() {
        for error in [
            TaskError::NotFound,
            TaskError::Unauthorized,
            TaskError::RateLimited(3600),
            TaskError::TooLarge,
        ] {
            let runner = download_with_pictures(vec![
                TaskOutcome::Failed(error),
                TaskOutcome::Completed(b"<html>Sign in</html>".to_vec()),
            ]);
            assert!(runner.app().upload.is_some(), "{error:?} lost the work");
        }
    }

    #[test]
    fn losing_wifi_among_the_pictures_ends_the_download_and_says_why() {
        let runner = download_with_pictures(vec![TaskOutcome::Failed(TaskError::Offline)]);
        let app = runner.app();
        assert!(app.upload.is_none());
        assert_eq!(app.draft, None);
        assert_eq!(app.downloading, None);
        assert_eq!(app.message.as_deref(), Some(OFFLINE));
    }

    /// A work saved while AO3 made EPUBs still carries an EPUB's address, and
    /// AO3 answers it with "not found" or with the work's own page.
    #[test]
    fn a_work_kept_with_an_epub_address_downloads_as_html_and_remembers_it() {
        for refusal in [
            TaskOutcome::Failed(TaskError::NotFound),
            TaskOutcome::Completed(page(41)),
        ] {
            let mut runner = AppRunner::new(Fanshelf::default());
            runner.start();
            runner.app_mut().works = vec![work()];
            runner.app_mut().open = Some(0);
            runner.app_mut().view = View::Work;
            runner.action(action_id("download"));
            let epub = Request::Epub { work: 0, offset: 0 };
            run_until(&mut runner, &epub);
            let task = runner.app().task.as_ref().unwrap().0;
            runner.task_outcome(task, refusal);
            run_until(&mut runner, &epub);
            assert_eq!(
                runner.app().works[0].epub,
                "https://archiveofourown.org/downloads/42/work.html"
            );
            let commands = answer(
                &mut runner,
                download::tests::downloaded(&[("One", "<p>1</p>"), ("Two", "<p>2</p>")]),
            );
            assert!(runner.app().upload.is_some(), "the work was not saved");
            assert!(!commands.is_empty());
        }
    }

    #[test]
    fn a_page_sent_in_place_of_a_work_never_replaces_the_copy_on_the_reader() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        let mut kept = work();
        kept.download = DownloadState::Downloaded;
        kept.epub = "https://archiveofourown.org/downloads/42/work.html".into();
        runner.app_mut().works = vec![kept];
        let mut context = runner.context();
        runner.app_mut().begin_download(&mut context, 0, false);
        answer(&mut runner, page(41));
        let app = runner.app();
        assert!(app.upload.is_none(), "a web page was kept as the work");
        assert_eq!(app.message.as_deref(), Some(NOT_SENT));
        assert_eq!(app.downloading, None);
        assert_eq!(app.works[0].download, DownloadState::Downloaded);
    }

    #[test]
    fn checking_a_work_that_was_never_downloaded_downloads_nothing() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().works = vec![work()];
        runner.app_mut().open = Some(0);
        runner.app_mut().view = View::Work;
        runner.action(action_id("check"));
        let commands = answer(&mut runner, page(41));
        assert!(spawned(&commands).is_none());
        assert_eq!(runner.app().downloading, None);
        assert_eq!(
            runner.app().message.as_deref(),
            Some("New chapters found. Download the work to read them offline.")
        );
    }

    #[test]
    fn update_all_checks_every_work_in_progress_and_ends_on_what_it_downloaded() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        let mut moved = work();
        moved.download = DownloadState::Downloaded;
        let mut still = work();
        still.id = "43".into();
        still.chapters = 41;
        still.updated = "2026-10-06".into();
        still.download = DownloadState::Downloaded;
        runner.app_mut().works = vec![moved, still];
        runner.app_mut().view = View::Updates;
        runner.action(action_id("update-all"));
        assert_eq!(
            runner.app().message.as_deref(),
            Some("Checking 2 works for new chapters…")
        );
        answer(&mut runner, page(41));
        run_until(
            &mut runner,
            &Request::Update {
                work: 1,
                adult: false,
            },
        );
        answer(&mut runner, page(41));
        run_until(&mut runner, &Request::Epub { work: 0, offset: 0 });
        answer(&mut runner, b"PK\x03\x04 a small epub".to_vec());
        runner.store_result(StoreResult::ShelfWritten {
            name: shelf_name("42"),
            size: 17,
        });
        assert_eq!(runner.app().sweep, None);
        assert_eq!(
            runner.app().message.as_deref(),
            Some("Checked 2 works. New chapters downloaded for 1 work.")
        );
    }

    #[test]
    fn a_second_download_waits_for_the_first_rather_than_sharing_its_buffer() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        let mut second = work();
        second.id = "43".into();
        runner.app_mut().works = vec![work(), second];
        let mut context = runner.context();
        let app = runner.app_mut();
        app.begin_download(&mut context, 0, false);
        app.begin_download(&mut context, 1, false);
        app.begin_download(&mut context, 1, false);
        assert_eq!(app.downloading, Some(0));
        assert_eq!(app.downloads, VecDeque::from([(1, false)]));
        app.bytes = b"half of the first".to_vec();
        app.request_failed(&mut context, &Request::Epub { work: 0, offset: 0 });
        assert_eq!(app.downloading, Some(1));
        assert!(app.bytes.is_empty());
    }

    #[test]
    fn the_shelf_says_what_is_ready_offline_once_the_reader_has_measured_it() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().works_loaded = true;
        runner.app_mut().tags_loaded = true;
        let mut kept = work();
        kept.download = DownloadState::Downloaded;
        runner.app_mut().works = vec![kept, work()];
        assert_eq!(runner.app().offline_line(), None);
        runner.store_result(StoreResult::Shelf(vec![(
            shelf_name("42"),
            3 * 1024 * 1024,
        )]));
        assert_eq!(
            runner.app().offline_line().as_deref(),
            Some("Ready offline: 1 work, 3.0 MB")
        );
        let screen = runner.app().screen(&runner.context());
        assert!(screen
            .nodes
            .iter()
            .filter_map(node_label)
            .any(|text| text.starts_with("Ready offline")));
    }

    #[test]
    fn a_work_page_shows_the_summary_and_shortens_it_before_it_runs_off_the_panel() {
        let mut long = work();
        long.summary = "A lantern keeper finds a door in the library that opens onto every \
            night she has ever forgotten. "
            .repeat(6)
            .trim_end()
            .to_owned();
        for metrics in collection_tests::metrics() {
            let app = Fanshelf {
                works: vec![long.clone()],
                open: Some(0),
                view: View::Work,
                ..Fanshelf::default()
            };
            let runner = AppRunner::with_metrics(Fanshelf::default(), metrics);
            let screen = app.screen(&runner.context());
            assert!(
                Fanshelf::fits(&runner.context(), &screen),
                "{}% runs off the panel",
                metrics.text_scale.percent()
            );
            let labels = screen
                .nodes
                .iter()
                .filter_map(node_label)
                .collect::<Vec<_>>();
            assert!(screen
                .layout_with(&metrics, &Chrome::measuring(true))
                .rect_of_action(action_id("download"))
                .is_some());
            if metrics.text_scale.percent() == 100 {
                assert!(
                    labels
                        .iter()
                        .any(|text| text.starts_with("A lantern keeper")),
                    "the summary is missing at the default size"
                );
            }
        }
    }

    /// Every word of a work's summary is somewhere an owner can read it, at
    /// every text size held either way: on the work's page, or, where the page
    /// had to cut it, on the summary pages its menu opens. The demonstration
    /// shelf is used because its first work carries every line the page has,
    /// an update waiting included, and a long summary is added to it.
    #[test]
    fn a_work_summary_is_always_within_reach_and_every_page_fits_at_every_size_held_either_way() {
        let mut shelf = Fanshelf {
            demo: true,
            works_loaded: true,
            tags_loaded: true,
            ..Fanshelf::default()
        };
        shelf.seed_demo();
        let mut works = shelf.works.clone();
        let mut long = works[0].clone();
        long.summary = "A lantern keeper finds a door in the library that opens onto every \
            night she has ever forgotten. "
            .repeat(8)
            .trim_end()
            .to_owned();
        works.push(long);
        for metrics in collection_tests::metrics() {
            for orientation in [
                kobo_ui::Orientation::Portrait,
                kobo_ui::Orientation::Landscape,
            ] {
                let metrics = metrics.oriented(orientation);
                let mut runner = AppRunner::with_metrics(
                    Fanshelf {
                        works: works.clone(),
                        works_loaded: true,
                        tags_loaded: true,
                        ..Fanshelf::default()
                    },
                    metrics,
                );
                for (index, work) in works.iter().enumerate() {
                    let at = format!("{metrics:?}, {}", work.title);
                    runner.app_mut().view = View::Shelf;
                    runner.action(action_id(&format!("work-{index}")));
                    let context = runner.context();
                    let page = runner.app().screen(&context);
                    assert!(
                        Fanshelf::fits(&context, &page),
                        "{at}: the work page runs off"
                    );
                    let shown = format!("{page:?}");
                    assert!(
                        shown.contains("Read") || shown.contains("Download EPUB"),
                        "{at}"
                    );
                    runner.action(action_id("more"));
                    let menu = format!("{:?}", runner.app().screen(&runner.context()));
                    assert!(menu.contains("Check for new chapters"), "{at}");
                    let summary = work.summary.trim();
                    if shown.contains(summary) {
                        assert!(!menu.contains("Whole summary"), "{at}");
                        runner.action(ActionId::BACK);
                        continue;
                    }
                    assert!(
                        menu.contains("Whole summary"),
                        "{at}: the summary is cut and out of reach"
                    );
                    runner.action(action_id("summary"));
                    let mut read = String::new();
                    loop {
                        let screen = runner.app().screen(&runner.context());
                        assert!(
                            Fanshelf::fits(&runner.context(), &screen),
                            "{at}: a summary page runs off"
                        );
                        for node in &screen.nodes {
                            if let Node::Quote { text, .. } = node {
                                read.push_str(text);
                                read.push(' ');
                            }
                        }
                        let before = runner.app().summary_page;
                        runner.action(action_id("summary-next"));
                        if runner.app().summary_page == before {
                            break;
                        }
                    }
                    let split = |text: &str| {
                        text.split_whitespace()
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    };
                    assert_eq!(split(&read), split(summary), "{at}");
                    runner.action(ActionId::BACK);
                    assert_eq!(runner.app().view, View::Work, "{at}");
                }
            }
        }
    }

    /// Whether `screen` draws a control for `name` on the Clara.
    fn offers(screen: &Screen, name: &str) -> bool {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .rect_of_action(action_id(name))
            .is_some()
    }

    /// 7 November 2026, 09:30 at the reader's own offset.
    fn reader_at(utc_offset_minutes: i16) -> Option<kobo_sdk::clock::Snapshot> {
        Some(kobo_sdk::clock::Snapshot {
            unix_millis: kobo_sdk::when::stamp_millis("2026-11-07T09:30:00Z")?,
            monotonic_millis: 0,
            utc_offset_minutes,
        })
    }

    #[test]
    fn update_label_distinguishes_never_checked_current_waiting_and_removed() {
        let now = reader_at(0);
        let mut work = work();
        assert_eq!(update_label(&work, false, now), "Updates never checked");
        // 17 September 2026, 04:00 UTC.
        work.last_checked = 1_789_617_600;
        assert_eq!(
            update_label(&work, false, now),
            "No new chapters as of 17 Sep"
        );
        assert_eq!(
            update_label(&work, true, now),
            "New chapters downloaded on 17 Sep"
        );
        work.last_checked = 1_794_036_600;
        assert_eq!(
            update_label(&work, false, now),
            "No new chapters as of today, 07:30"
        );
        work.download = DownloadState::UpdateAvailable;
        assert_eq!(
            update_label(&work, false, now),
            "New chapters found today, 07:30"
        );
        work.download = DownloadState::Removed;
        assert_eq!(update_label(&work, false, now), "Removed from AO3");
    }

    #[test]
    fn ao3_dates_are_said_as_days_on_the_readers_own_calendar() {
        assert_eq!(said_day("2026-09-01", reader_at(0)), "1 Sep");
        assert_eq!(said_day("2026-11-07", reader_at(0)), "Today");
        assert_eq!(said_day("2026-11-06", reader_at(0)), "Yesterday");
        assert_eq!(said_day("2025-12-24", reader_at(0)), "24 Dec 2025");
        // Far from Greenwich the date is still the date AO3 printed, set
        // against the reader's own day: at 09:30 UTC it is still the 6th in
        // Hawaii and already the 7th in Tonga.
        assert_eq!(said_day("2026-11-06", reader_at(-600)), "Today");
        assert_eq!(said_day("2026-11-07", reader_at(-600)), "7 Nov");
        assert_eq!(said_day("2026-11-07", reader_at(780)), "Today");
        // Anything that is not a date is shown as AO3 sent it.
        assert_eq!(said_day("soon", reader_at(0)), "soon");
        assert_eq!(said_day("2026-09-01", None), "2026-09-01");
    }

    #[test]
    fn a_work_is_removed_from_the_shelf_with_its_copy_and_reading_place_after_a_confirmation() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        let mut kept = work();
        kept.download = DownloadState::Downloaded;
        let mut other = work();
        other.id = "43".into();
        runner.app_mut().works = vec![kept, other];
        runner.app_mut().reading.insert("42".into());
        runner.app_mut().open = Some(0);
        runner.app_mut().view = View::Work;
        runner.action(action_id("more"));
        let menu = runner.app().screen(&runner.context());
        assert!(offers(&menu, "remove-work"));
        runner.action(action_id("remove-work"));
        assert_eq!(runner.app().confirming, Some(Confirming::Work));
        assert_eq!(runner.app().works.len(), 2, "removed before the answer");
        runner.action(action_id("confirm-cancel"));
        assert_eq!(runner.app().works.len(), 2);
        runner.action(action_id("more"));
        runner.action(action_id("remove-work"));
        let commands = runner.action(action_id("remove-work-confirm"));
        let app = runner.app();
        assert_eq!(app.works.len(), 1);
        assert_eq!(app.works[0].id, "43");
        assert_eq!(app.view, View::Shelf);
        assert!(!app.reading.contains("42"));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::ShelfRemove { name }) if *name == shelf_name("42")
        )));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::Forget { key }) if *key == place_key("42")
        )));
    }

    #[test]
    fn removal_is_not_offered_while_a_request_refers_to_works_by_their_place() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().works = vec![work()];
        runner.app_mut().open = Some(0);
        runner.app_mut().view = View::Work;
        runner.action(action_id("check"));
        runner.action(action_id("more"));
        let menu = runner.app().screen(&runner.context());
        assert!(!offers(&menu, "remove-work"));
    }

    #[test]
    fn a_tag_followed_by_name_finds_its_feed_number_on_its_page_and_reads_that_feed() {
        let fetched = |commands: &[Command]| {
            commands.iter().find_map(|command| match command {
                Command::Spawn {
                    work: Task::Fetch { url, .. },
                    ..
                } => Some(url.clone()),
                _ => None,
            })
        };
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().tags_loaded = true;
        runner.app_mut().tags =
            vec![parse_tag("Pride and Prejudice - Jane Austen").expect("a tag")];
        let commands = runner.action(action_id("tag-0"));
        assert_eq!(
            fetched(&commands).as_deref(),
            Some(
                format!(
                    "{}/tags/Pride%20and%20Prejudice%20-%20Jane%20Austen/works",
                    library::ao3_base()
                )
                .as_str()
            )
        );
        let page = br#"<a class="rss" href="/tags/101375/feed.atom"><span>Subscribe to the feed</span></a>"#;
        let task = runner
            .app()
            .task
            .as_ref()
            .expect("the page was asked for")
            .0;
        let commands = runner.task_outcome(task, TaskOutcome::Completed(page.to_vec()));
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::Save { key, .. }) if key == TAGS_KEY
            )),
            "the feed's number was not kept with the tag"
        );
        assert_eq!(runner.app().tags[0].feed.as_deref(), Some("101375"));
        let spacing = runner.app().task.as_ref().expect("the feed is next").0;
        let commands = runner.task_outcome(spacing, TaskOutcome::Completed(Vec::new()));
        assert_eq!(
            fetched(&commands).as_deref(),
            Some(format!("{}/tags/101375/feed.atom", library::ao3_base()).as_str())
        );

        // The second time, the feed is asked for straight away.
        let task = runner.app().task.as_ref().expect("the feed").0;
        runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
        runner.action(ActionId::BACK);
        let commands = runner.action(action_id("tag-0"));
        let asked = fetched(&commands).or_else(|| {
            let spacing = runner.app().task.as_ref()?.0;
            fetched(&runner.task_outcome(spacing, TaskOutcome::Completed(Vec::new())))
        });
        assert_eq!(
            asked.as_deref(),
            Some(format!("{}/tags/101375/feed.atom", library::ao3_base()).as_str())
        );
    }

    #[test]
    fn a_tag_ao3_does_not_have_is_called_a_tag_and_not_a_work() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().tags_loaded = true;
        runner.app_mut().tags = vec![parse_tag("No Such Tag").expect("a tag")];
        runner.action(action_id("tag-0"));
        let task = runner
            .app()
            .task
            .as_ref()
            .expect("the page was asked for")
            .0;
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::NotFound));
        assert_eq!(
            runner.app().message.as_deref(),
            Some("AO3 has no tag by that name.")
        );
    }

    #[test]
    fn a_pairing_followed_by_name_is_not_followed_again_by_its_address() {
        let name = "Elizabeth Bennet/Fitzwilliam Darcy";
        let address = "https://archiveofourown.org/tags/Elizabeth%20Bennet*s*Fitzwilliam%20Darcy";
        for (first, second) in [(name, address), (address, name)] {
            let mut runner = AppRunner::new(Fanshelf {
                view: View::Follow,
                tags_loaded: true,
                ..Fanshelf::default()
            });
            for typed in [first, second] {
                runner.action(action_id("add-tag"));
                runner.type_text(typed);
            }
            assert_eq!(runner.app().tags.len(), 1);
            assert_eq!(runner.app().tags[0].name, name);
            assert_eq!(
                runner.app().message.as_deref(),
                Some("You already follow this tag.")
            );
        }
    }

    #[test]
    fn a_followed_tag_is_unfollowed_from_its_feed_after_a_confirmation() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().tags = vec![
            parse_tag("Public Domain Tales").expect("a tag"),
            parse_tag("opera").expect("a tag"),
        ];
        runner.app_mut().open_tag = Some(1);
        runner.app_mut().view = View::Feed;
        runner.action(action_id("feed-more"));
        runner.action(action_id("unfollow"));
        assert_eq!(runner.app().confirming, Some(Confirming::Tag));
        runner.action(action_id("unfollow-confirm"));
        let app = runner.app();
        assert_eq!(app.view, View::Follow);
        assert_eq!(app.tags.len(), 1);
        assert_eq!(app.tags[0].name, "Public Domain Tales");
        assert_eq!(app.message.as_deref(), Some("Unfollowed opera."));
    }

    #[test]
    fn a_lookup_from_a_tag_feed_that_cannot_reach_ao3_offers_wifi_and_another_try_and_back_returns_to_the_feed(
    ) {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        runner.app_mut().tags = vec![parse_tag("opera").expect("a tag")];
        runner.app_mut().open_tag = Some(0);
        runner.app_mut().feed = vec![FeedWork {
            id: "77".into(),
            title: "A feed work".into(),
            author: "Someone".into(),
            updated: "2026-09-02".into(),
        }];
        runner.app_mut().view = View::Feed;
        runner.action(action_id("feed-0"));
        let task = runner.app().task.as_ref().unwrap().0;
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Offline));
        let screen = runner.app().screen(&runner.context());
        assert!(offers(&screen, kobo_sdk::JOIN_WIFI));
        assert!(offers(&screen, "lookup-retry"));
        runner.action(action_id("lookup-retry"));
        assert!(matches!(
            runner.app().task,
            Some((
                _,
                Active::Spacing(Request::Lookup { .. }) | Active::Fetching(Request::Lookup { .. })
            ))
        ));
        runner.app_mut().task = None;
        runner.app_mut().queued.clear();
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Feed);
    }

    #[test]
    fn update_all_without_wifi_says_the_reader_is_off_wifi() {
        let mut runner = AppRunner::new(Fanshelf::default());
        runner.start();
        let mut waiting = work();
        waiting.download = DownloadState::UpdateAvailable;
        let mut unchecked = work();
        unchecked.id = "43".into();
        runner.app_mut().works = vec![waiting, unchecked];
        runner.app_mut().view = View::Updates;
        runner.action(action_id("update-all"));
        for _ in 0..8 {
            let Some((task, active)) = runner.app().task.clone() else {
                break;
            };
            let outcome = match active {
                Active::Fetching(_) => TaskOutcome::Failed(TaskError::Offline),
                _ => TaskOutcome::Completed(Vec::new()),
            };
            runner.task_outcome(task, outcome);
        }
        assert_eq!(runner.app().sweep, None);
        assert_eq!(
            runner.app().message.as_deref(),
            Some("This reader is not on Wi-Fi. Join Wi-Fi, then tap Update all again.")
        );
    }

    #[test]
    fn adult_view_is_only_added_after_confirmation() {
        assert!(!work_url("42", false).contains("view_adult"));
        assert!(work_url("42", true).ends_with("?view_adult=true"));
        let app = Fanshelf {
            view: View::Adult,
            adult: Some(AdultPurpose::Lookup("42".into())),
            ..Fanshelf::default()
        };
        assert!(app.task.is_none(), "the interstitial started a request");
        let mut runner = AppRunner::new(app);
        let commands = runner.action(action_id("adult-confirm"));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn {
                work: Task::Fetch { url, .. },
                ..
            } if url.ends_with("?view_adult=true")
        )));
    }

    const LINK: &str = "https://archiveofourown.org/works/42/chapters/7";

    fn on_the_shelf(works: Vec<Work>) -> Fanshelf {
        Fanshelf {
            works,
            works_loaded: true,
            tags_loaded: true,
            ..Fanshelf::default()
        }
    }

    fn drawn(runner: &AppRunner<Fanshelf>) -> Screen {
        runner.app().screen(&runner.context())
    }

    fn saves(commands: &[Command]) -> bool {
        commands.iter().any(|command| {
            matches!(command, Command::Store(StoreRequest::Save { key, .. }) if key == WORKS_KEY)
        })
    }

    #[test]
    fn a_tapped_link_shows_the_work_and_saves_nothing_until_asked() {
        let mut runner = AppRunner::new(on_the_shelf(Vec::new()));
        let commands = runner.open_url(LINK);
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.ends_with("/works/42")
        )));
        assert!(
            !format!("{:?}", drawn(&runner)).contains("Open page in Browse"),
            "the work is about to take this screen's place"
        );
        let commands = answer(&mut runner, page(12));
        assert!(!saves(&commands));
        assert!(runner.app().works.is_empty());
        let screen = drawn(&runner);
        let shown = format!("{screen:?}");
        for words in [
            "A safe synthetic work",
            "Rating:",
            "Warnings:",
            "Save for later",
        ] {
            assert!(shown.contains(words), "{words}");
        }
        // Back is the runtime's, which leads to where the link was tapped.
        assert!(!screen.owns_back);
        assert!(saves(&runner.action(action_id("save"))));
        assert!(!drawn(&runner).owns_back);
    }

    #[test]
    fn a_work_on_the_default_https_port_opens_and_keeps_the_address_tapped() {
        for url in [
            "HTTPS://WWW.ArchiveOfOurOwn.org/works/42",
            "https://archiveofourown.org:443/works/42/chapters/7?view_full_work=true",
        ] {
            let mut runner = AppRunner::new(on_the_shelf(Vec::new()));
            let commands = runner.open_url(url);
            assert!(commands.iter().any(|command| matches!(
                command,
                Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.ends_with("/works/42")
            )), "{url}");
            answer(&mut runner, page(12));
            runner.action(action_id("more"));
            let commands = runner.action(action_id("open-page"));
            assert!(commands.contains(&Command::Launch(url.into())));
        }
    }

    #[test]
    fn the_page_itself_is_one_choice_away_and_is_the_address_that_was_tapped() {
        let mut runner = AppRunner::new(on_the_shelf(Vec::new()));
        runner.open_url(LINK);
        answer(&mut runner, page(12));
        runner.action(action_id("more"));
        assert!(format!("{:?}", drawn(&runner)).contains("Open page in Browse"));
        let commands = runner.action(action_id("open-page"));
        assert!(commands.contains(&Command::Launch(LINK.into())));
    }

    #[test]
    fn a_work_fanshelf_cannot_show_offers_the_page_where_it_says_so() {
        for outcome in [
            TaskOutcome::Failed(TaskError::NotFound),
            TaskOutcome::Failed(TaskError::Unauthorized),
            TaskOutcome::Failed(TaskError::Offline),
            TaskOutcome::Failed(TaskError::TimedOut),
            TaskOutcome::Failed(TaskError::RateLimited(600)),
            TaskOutcome::Completed(b"<html>nothing like a work</html>".to_vec()),
        ] {
            let mut runner = AppRunner::new(on_the_shelf(Vec::new()));
            runner.open_url(LINK);
            let task = runner.app().task.as_ref().unwrap().0;
            runner.task_outcome(task, outcome.clone());
            let screen = drawn(&runner);
            assert!(
                format!("{screen:?}").contains("Open page in Browse"),
                "{outcome:?}"
            );
            assert!(!screen.owns_back, "{outcome:?}");
            let commands = runner.action(action_id("open-page"));
            assert!(
                commands.contains(&Command::Launch(LINK.into())),
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn a_link_that_arrives_before_the_shelf_waits_for_it() {
        let mut saved = work();
        saved.download = DownloadState::Downloaded;
        let mut runner = AppRunner::new(Fanshelf::default());
        let commands = runner.open_url(LINK);
        assert_eq!(spawned(&commands), None, "asked AO3 for a work it may have");
        runner.store_result(StoreResult::Loaded {
            key: TAGS_KEY.into(),
            value: None,
        });
        runner.store_result(StoreResult::Loaded {
            key: WORKS_KEY.into(),
            value: Some(encode_works(&[saved])),
        });
        assert_eq!(runner.app().open, Some(0));
        assert_eq!(runner.app().view, View::Work);
        assert!(runner.app().task.is_none());
        assert!(!drawn(&runner).owns_back);
    }

    #[test]
    fn the_adult_notice_still_stands_in_front_of_a_linked_work() {
        let mut runner = AppRunner::new(on_the_shelf(Vec::new()));
        runner.open_url(LINK);
        runner.app_mut().task = None;
        runner.app_mut().view = View::Adult;
        runner.app_mut().adult = Some(AdultPurpose::Lookup("42".into()));
        assert!(!drawn(&runner).owns_back);
        let commands = runner.action(action_id("adult-cancel"));
        assert!(commands.contains(&Command::Exit));
        assert_eq!(spawned(&commands), None);
    }

    #[test]
    fn once_left_a_linked_work_has_the_shelf_behind_it_like_any_other() {
        let mut runner = AppRunner::new(on_the_shelf(Vec::new()));
        runner.open_url(LINK);
        answer(&mut runner, page(12));
        let commands = runner.lifecycle(kobo_sdk::Lifecycle::Background);
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::SetScreen(screen) if screen.owns_back)));
        runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Shelf);
        // The same link again needs no second trip to AO3 while it is held.
        runner.open_url(LINK);
        answer_all(&mut runner);
        assert_eq!(runner.app().view, View::Work);
    }

    /// Lets every wait and fetch under way finish with the same page.
    fn answer_all(runner: &mut AppRunner<Fanshelf>) {
        while let Some((task, _)) = runner.app().task.clone() {
            runner.task_outcome(task, TaskOutcome::Completed(page(12)));
        }
    }

    #[test]
    fn an_address_that_is_not_a_work_goes_to_the_browser() {
        let mut runner = AppRunner::new(on_the_shelf(Vec::new()));
        for url in [
            "https://archiveofourown.org/works/search",
            "https://archiveofourown.org.evil.test/works/42",
        ] {
            let commands = runner.open_url(url);
            assert!(commands.contains(&Command::Launch(url.into())));
            assert_eq!(spawned(&commands), None);
            assert_eq!(runner.app().view, View::Shelf);
        }
    }

    #[test]
    fn a_linked_work_fits_at_every_size_held_either_way() {
        let mut long = work();
        long.title = "The Long Way Round the Clockwork Garden and Home Again".into();
        long.summary = "A lantern keeper finds a door in the library. ".repeat(20);
        long.details = "Tags: Slow Burn".into();
        for metrics in collection_tests::metrics() {
            for orientation in [
                kobo_ui::Orientation::Portrait,
                kobo_ui::Orientation::Landscape,
            ] {
                let metrics = metrics.oriented(orientation);
                let mut runner = AppRunner::with_metrics(on_the_shelf(Vec::new()), metrics);
                runner.open_url(LINK);
                runner.app_mut().task = None;
                runner.app_mut().message = Some(LOCKED.into());
                assert!(Fanshelf::fits(&runner.context(), &drawn(&runner)));
                runner.app_mut().message = None;
                runner.app_mut().lookup_failed = Some(TaskError::Offline);
                assert!(Fanshelf::fits(&runner.context(), &drawn(&runner)));
                runner.app_mut().preview = Some(long.clone());
                let screen = drawn(&runner);
                assert!(Fanshelf::fits(&runner.context(), &screen));
                let layout = screen.layout_with(&metrics, &kobo_ui::Chrome::default());
                for action in ["shelf", "more", "save", "download"] {
                    assert!(
                        layout
                            .nodes
                            .iter()
                            .any(|node| node.kind.acts_on() == Some(action_id(action))),
                        "{action} has no room at {metrics:?}"
                    );
                }
                runner.action(action_id("more"));
                assert!(Fanshelf::fits(&runner.context(), &drawn(&runner)));
            }
        }
    }

    #[test]
    fn exact_locked_and_removed_messages_are_stable() {
        assert_eq!(
            LOCKED,
            "Locked to AO3 members. Fanshelf has no account sign-in, so it cannot download this work."
        );
        assert_eq!(REMOVED, "removed from AO3");
        assert_eq!(
            GONE,
            "AO3 no longer has this work. The copy on this reader still opens."
        );
    }

    #[test]
    fn primary_screens_fit_the_clara_panel() {
        let mut app = Fanshelf {
            works_loaded: true,
            tags_loaded: true,
            works: vec![work()],
            tags: vec![parse_tag("Public Domain Fairy Tales").unwrap()],
            feed: vec![FeedWork {
                id: "99".into(),
                title: "Feed work".into(),
                author: "Author".into(),
                updated: "2026-09-02".into(),
            }],
            ..Fanshelf::default()
        };
        for view in [
            View::Shelf,
            View::Work,
            View::Adult,
            View::Follow,
            View::Feed,
            View::Updates,
            View::Fandoms,
            View::Manage,
        ] {
            app.view = view;
            app.open = Some(0);
            app.open_tag = Some(0);
            assert!(
                app.screen(&AppRunner::new(Fanshelf::default()).context())
                    .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
                    .issues
                    .is_empty(),
                "{view:?} does not fit"
            );
        }
    }
}
