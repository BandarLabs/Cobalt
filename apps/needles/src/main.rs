//! Needles keeps patterns and row counters usable without Wi-Fi. Ravelry Basic
//! credentials are only passed to the runtime by name and never enter app memory.

mod included;

use included::{Included, INCLUDED};
use kobo_bookview::pdf::Pdf;
use kobo_bookview::positions::{Progress, KEY as POSITIONS};
use kobo_bookview::{BookView, Step};
use kobo_json::Value;
use kobo_read::Outcome;
use kobo_sdk::failure::{Cause, Problem, Service};
use kobo_sdk::{
    action_id, is_valid_key, ActionId, BandAlign, BannerLevel, Context, Credential, Glyph, KoboApp,
    PictureHandle, RowLead, Screen, ScreenBuilder, ShelfDownload, ShelfProgress, SlotWidth,
    StoreResult, Task, TaskId, TaskOutcome, TilePicture,
};
use std::{cell::Cell, collections::VecDeque, process::ExitCode, time::Duration};

const STATE: &str = "counter-state-v1";
/// Which way up the owner asked for, kept apart from the counts so turning
/// the reader never rewrites them: `landscape` or `portrait`.
const TURN: &str = "turn-v1";
/// Whether the counter shows its place in a repeat: `on` or `off`. Kept apart
/// from the counts, whose record an earlier Needles still has to read.
const REPEAT_SHOWN: &str = "repeat-shown-v1";
/// The large count, drawn as a picture.
const COUNT: PictureHandle = PictureHandle(1);
/// The project that is there before anything is followed.
const PLAIN: &str = "Row counter";
/// The repeat a new counter carries whether or not one was asked for.
const USUAL_REPEAT: u8 = 12;
/// The one pattern a push wrote before patterns had names of their own.
const PATTERN_BLOB: &str = "pattern.md";
/// Patterns pushed since, one shelf file each: `pattern-<name>.md`, or `.pdf`
/// for one sent as its own pages.
const PATTERN_PREFIX: &str = "pattern-";
/// The titles of the pushed patterns, one `file<TAB>title` line each, written
/// by `kobo needles push` so the list shows a pattern's real name before it
/// has ever been opened.
const PATTERN_INDEX: &str = "patterns.tsv";
const MAX_INDEX: usize = 64 * 1024;
const MAX_JSON: u32 = 256 * 1024;
const MAX_PATTERN: usize = 4 * 1024 * 1024;
const MAX_PATTERNS: usize = 60;
/// More named sections than a pattern reasonably has; past this the heading
/// list is being read as something it is not.
const MAX_SECTIONS: usize = 12;
const SECTIONS: [&str; 3] = ["Body", "Sleeve", "Finishing"];
/// The repeat lengths offered, in rows. They are a choice rather than a
/// cycle, so a knitter on row 10 of a 12-row repeat reaches 16 in one tap
/// instead of passing through 4 and losing the place on the way.
const REPEATS: [u8; 4] = [4, 8, 12, 16];
/// Ravelry, as every failed sync is told. The key is installed from a
/// computer, so the fix is the command that installs it there and the
/// banner offers no sign-in on the reader.
///
/// Ravelry also gives out read-only keys, and turns one away from everything
/// that belongs to somebody, so the kind is named.
const RAVELRY: Service<'static> = Service::new("Ravelry").fixed_by(
    "It needs a personal account access key. Run kobo secret set ravelry on your computer.",
);
/// Who the key belongs to. Ravelry files every collection under its owner's
/// name and has no word for "mine".
const WHO: &str = "https://api.ravelry.com/current_user.json";
/// What the counter says when a pattern it was asked to open has gone.
const PATTERN_GONE: &str =
    "That pattern is no longer on this Kobo. Send it again from your computer.";
/// What the counter says when a pattern arrived but cannot be read.
const PATTERN_UNREADABLE: &str =
    "This pattern could not be read. Send it again from your computer.";
/// The answer to a check that brought nothing.
const NOTHING_NEW: &str = "Nothing new has arrived from your computer.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Route {
    #[default]
    Project,
    /// Everything being counted, for switching.
    Projects,
    Library,
    Pattern,
    /// The patterns that came with Needles and the owner's own.
    Patterns,
    /// How to send a pattern from a computer.
    Add,
    Reading,
    /// The project's sections, to pick the one being knitted.
    Sections,
    /// How many rows the repeat of the section being knitted has.
    RepeatLength,
}

/// How the counter is laid out on this panel at this text size.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CounterShape {
    /// The count and its controls side by side, for a panel held sideways,
    /// where the one stacked above the other is taller than the panel.
    beside: bool,
    /// The most the drawn count may take of the panel's height, in
    /// millimetres, or nothing to say it in words.
    count_mm: Option<u16>,
}

/// The count as it was last drawn: the number, the panel it was drawn for and
/// the text size.
type Drawn = (u32, i32, kobo_sdk::TextScale);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Collection {
    #[default]
    Library,
    Queue,
    Favorites,
}

impl Collection {
    const ALL: [Self; 3] = [Self::Library, Self::Queue, Self::Favorites];

    const fn index(self) -> usize {
        match self {
            Self::Library => 0,
            Self::Queue => 1,
            Self::Favorites => 2,
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Library => "ravelry-library-v1",
            Self::Queue => "ravelry-queue-v1",
            Self::Favorites => "ravelry-favorites-v1",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Queue => "Queue",
            Self::Favorites => "Favorites",
        }
    }

    /// As many as are kept ([`MAX_PATTERNS`]), and of the favorites only the
    /// patterns: yarns, shops and projects can be favorites too.
    fn url(self, owner: &str) -> String {
        let list = match self {
            Self::Library => "library/search.json?page=1&page_size=60",
            Self::Queue => "queue/list.json?page=1&page_size=60",
            Self::Favorites => "favorites/list.json?types=pattern&page=1&page_size=60",
        };
        format!("https://api.ravelry.com/people/{owner}/{list}")
    }

    const fn result_key(self) -> &'static str {
        match self {
            Self::Library => "volumes",
            Self::Queue => "queued_projects",
            Self::Favorites => "favorites",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Counter {
    row: u32,
    repeat: u8,
    repeat_total: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Pattern {
    title: String,
    detail: String,
}

/// A pattern file on this Kobo, sent from the computer.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Shelved {
    file: String,
    title: String,
}

/// One thing on the needles: a name, the section being worked, and a counter
/// for each named section.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Project {
    name: String,
    /// The sections this project counts through: an imported pattern's own
    /// once one is read, the everyday three until then.
    sections: Vec<String>,
    section: usize,
    counters: Vec<Counter>,
}

impl Project {
    fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sections: SECTIONS
                .iter()
                .map(|section| (*section).to_owned())
                .collect(),
            section: 0,
            counters: SECTIONS
                .iter()
                .map(|_| Counter {
                    repeat_total: USUAL_REPEAT,
                    ..Counter::default()
                })
                .collect(),
        }
    }

    /// Whether this project still counts through the everyday three sections
    /// and has never left the first of them. Its section is then something
    /// Needles made up, and naming it would only raise a question.
    fn is_untouched(&self) -> bool {
        self.section == 0
            && self.sections.iter().map(String::as_str).eq(SECTIONS)
            && self.counters.iter().skip(1).all(|counter| counter.row == 0)
    }

    /// The imported pattern's sections become this project's. A section
    /// already being counted keeps its count; the rest start fresh.
    fn adopt_sections(&mut self, sections: Vec<String>) {
        if sections.is_empty() {
            return;
        }
        // The everyday three are placeholders until something is counted in
        // them. A new project from a pattern that also has a Body section
        // used to open on Body, partway down, rather than at its start.
        let placeholder = self.sections.iter().map(String::as_str).eq(SECTIONS)
            && self.counters.iter().all(|counter| counter.row == 0);
        let working = if placeholder {
            None
        } else {
            self.sections.get(self.section).cloned()
        };
        let counters = sections
            .iter()
            .map(|name| {
                self.sections
                    .iter()
                    .position(|known| known == name)
                    .map_or_else(
                        || Counter {
                            repeat_total: USUAL_REPEAT,
                            ..Counter::default()
                        },
                        |index| self.counters[index].clone(),
                    )
            })
            .collect();
        self.section = working
            .and_then(|name| sections.iter().position(|section| *section == name))
            .unwrap_or(0);
        self.sections = sections;
        self.counters = counters;
    }
}

struct Needles {
    route: Route,
    /// The projects on the go. Never empty: the first is the plain row
    /// counter, there before anything is followed.
    projects: Vec<Project>,
    /// Which project the counter screen is counting.
    current: usize,
    collection: Collection,
    project_page: usize,
    collection_pages: [usize; 3],
    libraries: [Vec<Pattern>; 3],
    loaded: [bool; 3],
    /// Which collections a sync has ever brought to this reader, so one that
    /// never arrived is not called empty.
    synced: [bool; 3],
    selected: Option<Pattern>,
    /// What the last thing done has to say, and how much it matters: news
    /// and nudges are Info, a failure the owner has to act on is an Error.
    notice: Option<(BannerLevel, String)>,
    /// The last Ravelry sync that failed: the collection, and why.
    sync_problem: Option<(Collection, Problem)>,
    /// The page of the section list on show.
    sections_page: u16,
    task: Option<(TaskId, Collection)>,
    /// Whose collections these are, once Ravelry has said. Until then a sync
    /// asks that first.
    owner: Option<String>,
    loading: Option<ShelfDownload>,
    /// The charts the open pattern refers to, waiting their turn to be read
    /// off the shelf.
    charts: VecDeque<String>,
    /// The chart being read off the shelf, and its transfer.
    chart: Option<(String, ShelfDownload)>,
    book: BookView,
    /// The open pattern when it is a PDF, which is shown as its own pages.
    pdf: Option<Pdf>,
    /// The patterns on this Kobo, in the order they were sent.
    shelved: Vec<Shelved>,
    /// Titles from the push index, by file.
    titles: Vec<(String, String)>,
    /// The pattern files on the shelf, as last listed.
    listed: Vec<String>,
    index_load: Option<ShelfDownload>,
    patterns_page: usize,
    /// The pattern file open in the reader, or loading into it.
    reading: Option<String>,
    /// Where each pattern was left, so it reopens on the same page.
    positions: Progress,
    /// The count a "Start section again" cleared, so Undo can bring it back:
    /// the project, the section and the counter as it was.
    restarted: Option<(usize, usize, Counter)>,
    /// Whether the counter's More menu is open.
    menu_open: bool,
    /// Whether the owner has asked to follow a repeat, or nothing until the
    /// record is read or when they never said.
    repeats: Option<bool>,
    /// The patterns that were here when the owner asked whether another has
    /// arrived, while that is being answered.
    checking: Option<Vec<String>>,
    count: Cell<Option<(Drawn, TilePicture)>>,
    /// Whether the owner asked for the counter held sideways. The runtime
    /// keeps an app upright until it asks, so the counter turns only on
    /// Use landscape, and stays turned across restarts.
    landscape: bool,
    /// The way up last asked of the runtime, so it is asked once a change.
    sent_orientation: Cell<Option<kobo_sdk::Orientation>>,
}

impl Needles {
    /// Which way up this screen is drawn.
    ///
    /// Only the counter and its two choices turn. The lists and the pattern
    /// reader are paged by the runtime's measure of the panel, which is
    /// always the upright one, so turned they would be paged for a taller
    /// panel than they are drawn on and lose their last rows.
    fn orientation(&self) -> kobo_sdk::Orientation {
        if self.landscape
            && matches!(
                self.route,
                Route::Project | Route::Sections | Route::RepeatLength
            )
        {
            kobo_sdk::Orientation::Landscape
        } else {
            kobo_sdk::Orientation::Portrait
        }
    }

    /// The panel this screen is drawn on: the runtime's upright one, turned
    /// when this screen asked to be.
    fn panel(&self, context: &Context) -> kobo_sdk::DisplayMetrics {
        let metrics = context.metrics();
        if self.orientation() == kobo_sdk::Orientation::Landscape && metrics.width < metrics.height
        {
            metrics.oriented(kobo_sdk::Orientation::Landscape)
        } else {
            metrics
        }
    }

    fn show(&self, context: &mut Context) {
        let orientation = self.orientation();
        if self.pdf.is_some() {
            // The PDF sets its own direction. Reapply the project setting on return.
            self.sent_orientation.set(None);
        } else if self.sent_orientation.get() != Some(orientation) {
            context.set_orientation(orientation);
            self.sent_orientation.set(Some(orientation));
        }
        if self.route == Route::Project {
            self.draw_count(context);
        }
        // An open menu claims Back, so the tap that puts it away does not
        // also close the app.
        context.set_screen(
            self.screen(context)
                .with_own_back(self.route != Route::Project || self.menu_open),
        );
    }

    fn screen(&self, context: &Context) -> Screen {
        match self.route {
            Route::Project => self.project(context),
            Route::Projects => self.projects_screen(context).0,
            Route::Library => self.library(context).0,
            Route::Pattern => self.pattern(context),
            Route::Patterns => self.patterns_screen(context).0,
            Route::Add => self.add_screen(context),
            Route::Sections => self.sections_screen(),
            Route::RepeatLength => self.repeat_screen(),
            Route::Reading => self
                .pdf
                .as_ref()
                .map(Pdf::screen)
                .or_else(|| self.book.screen(self.reading_title()))
                .unwrap_or_else(|| {
                    ScreenBuilder::new("needles-reader")
                        .top_bar("Pattern")
                        .secondary("Opening the pattern…")
                        .build()
                }),
        }
    }

    fn counter(&self) -> &Counter {
        let project = &self.projects[self.current];
        &project.counters[project.section]
    }

    fn counter_mut(&mut self) -> &mut Counter {
        let project = &mut self.projects[self.current];
        &mut project.counters[project.section]
    }

    /// The project a followed pattern counts against, made on first follow.
    fn project_for(&mut self, name: &str) -> usize {
        if let Some(index) = self
            .projects
            .iter()
            .position(|project| project.name == name)
        {
            return index;
        }
        self.projects.push(Project::new(name));
        self.projects.len() - 1
    }

    /// Whether the counter shows its place in a repeat.
    ///
    /// Every counter has carried a repeat of twelve since the first version,
    /// asked for or not, and "ready for 1 of 12" was the second thing somebody
    /// new to Needles read. It is shown once a length has been chosen. A
    /// length other than twelve was chosen by somebody before there was a
    /// record of it.
    fn repeats(&self) -> bool {
        self.repeats.unwrap_or_else(|| {
            self.projects
                .iter()
                .flat_map(|project| &project.counters)
                .any(|counter| counter.repeat_total != USUAL_REPEAT)
        })
    }

    /// Draws the count for this panel and hands it to the runtime, unless it
    /// is already there.
    ///
    /// The number is what a knitter glances at between stitches, at arm's
    /// length and in whatever light there is, so it is drawn several times
    /// larger than any text the interface sets.
    fn draw_count(&self, context: &mut Context) {
        let metrics = self.panel(context);
        let row = self.counter().row;
        let wanted = (row, metrics.width, metrics.text_scale);
        if self.count.get().is_some_and(|(drawn, _)| drawn == wanted) {
            return;
        }
        let short = u32::try_from(metrics.width.min(metrics.height)).unwrap_or(0);
        let word = if row == 1 { "row" } else { "rows" };
        let caption = u32::try_from(metrics.scaled_type_tenth_mm(40)).unwrap_or(0);
        // Three digits in ten of the panel's short side stand well inside it.
        // More are drawn smaller, by the runtime, to the width there is.
        let picture = kobo_text::numeral(row, short * 3 / 10, word, caption)
            .and_then(|(width, height, grey)| context.put_picture(COUNT, width, height, grey));
        self.count.set(picture.map(|picture| (wanted, picture)));
    }

    /// The drawn count, when it is of the row being shown.
    fn drawn_count(&self) -> Option<TilePicture> {
        self.count
            .get()
            .filter(|((row, _, _), _)| *row == self.counter().row)
            .map(|(_, picture)| picture)
    }

    /// The counter: the pattern being knitted, the count, and the two
    /// controls that change it.
    ///
    /// A notice over the counter, such as the one saying Undo brings a
    /// restarted section back, leaves less room at the larger text sizes, so
    /// the drawn count is made smaller until everything is on the panel, and
    /// is said in words when not even a small one fits. The count and its
    /// controls never go.
    ///
    /// Held sideways the panel is wide and short, and the count stacked over
    /// its controls is taller than a Clara at every text size, so there the
    /// count stands beside its controls.
    fn project(&self, context: &Context) -> Screen {
        let metrics = self.panel(context);
        let beside = metrics.width > metrics.height;
        let fits = |screen: &Screen| {
            !screen
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .has_errors()
        };
        [60, 45, 34, 25]
            .into_iter()
            .filter(|_| self.drawn_count().is_some())
            .map(|count_mm| {
                self.project_with(CounterShape {
                    beside,
                    count_mm: Some(count_mm),
                })
            })
            .find(fits)
            .unwrap_or_else(|| {
                self.project_with(CounterShape {
                    beside,
                    count_mm: None,
                })
            })
    }

    fn project_with(&self, shape: CounterShape) -> Screen {
        // Projects is the place a knitter goes most, so it is a mark in the
        // bar. Everything else that is done once a project goes under More,
        // the bar's second and last control, and leaves the panel to the
        // count and the two buttons pressed between stitches.
        let mut screen = ScreenBuilder::new("needles-project")
            .top_bar("Needles")
            .top_bar_glyph("projects", "Projects", Glyph::Folder)
            .top_bar_overflow(
                "more",
                self.menu_open,
                [
                    ("patterns", "Patterns"),
                    ("section", "Sections"),
                    ("repeat-total", "Repeat length"),
                    ("restart-section", "Start section again"),
                    ("library", "Ravelry library"),
                    (
                        "turn",
                        if self.landscape {
                            "Use portrait"
                        } else {
                            "Use landscape"
                        },
                    ),
                ],
            );
        if let Some((level, note)) = &self.notice {
            screen = screen.banner(*level, note);
        }
        if shape.beside {
            let count = move |screen: ScreenBuilder| self.count_of(screen, shape);
            let rest = move |screen: ScreenBuilder| Self::controls(self.knitting(screen));
            return screen
                .band(
                    BandAlign::Middle,
                    [
                        (
                            SlotWidth::Fill,
                            Box::new(count) as Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder + '_>,
                        ),
                        (SlotWidth::Fill, Box::new(rest)),
                    ],
                )
                .build();
        }
        // The controls sit at the foot, where a thumb rests between stitches,
        // and the count in the middle of what is left.
        let screen = self.knitting(screen).fill();
        Self::controls(self.count_of(screen, shape).fill()).build()
    }

    fn count_of(&self, screen: ScreenBuilder, shape: CounterShape) -> ScreenBuilder {
        match shape.count_mm.zip(self.drawn_count()) {
            Some((tallest, picture)) => screen.unframed_picture(picture, tallest),
            None => screen.heading(format!("Row {}", self.counter().row)),
        }
    }

    /// What is being knitted and the way to its pattern, or the way to choose
    /// one before anything has been.
    fn knitting(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let project = &self.projects[self.current];
        if project.name == PLAIN && project.is_untouched() && !self.repeats() {
            return screen.rows([(
                "read",
                "Choose a pattern",
                match self.shelved.len() {
                    0 => "Three are included, or add your own".to_owned(),
                    1 => self.shelved[0].title.clone(),
                    count => format!("{count} patterns from your computer"),
                },
                Glyph::Yarn,
            )]);
        }
        let counter = self.counter();
        let mut detail = if project.is_untouched() {
            String::new()
        } else {
            project
                .sections
                .get(project.section)
                .cloned()
                .unwrap_or_default()
        };
        if self.repeats() {
            if !detail.is_empty() {
                detail.push_str(" \u{b7} ");
            }
            let total = counter.repeat_total;
            if counter.repeat == 0 {
                detail.push_str(&format!("repeat of {total} rows"));
            } else {
                detail.push_str(&format!("repeat row {} of {total}", counter.repeat));
            }
        }
        screen.rows([("read", project.name.clone(), detail, Glyph::Yarn)])
    }

    /// The counter's controls. +1 row is the one filled control: it is
    /// pressed a hundred times for every press of anything else.
    fn controls(screen: ScreenBuilder) -> ScreenBuilder {
        screen.action_pair(("undo", "Undo"), ("plus", "+1 row"))
    }

    /// The project's sections as one answer from a list, the one being
    /// knitted marked and each with its own row, so any section is one tap
    /// away. Changing section used to step through them one full-panel
    /// refresh at a time, and an overshoot went all the way round again.
    fn sections_screen(&self) -> Screen {
        let project = &self.projects[self.current];
        ScreenBuilder::new("needles-sections")
            .top_bar("Sections")
            .option_list(
                "Which section are you knitting?",
                self.sections_page,
                "sections-previous",
                "sections-next",
                project
                    .sections
                    .iter()
                    .zip(&project.counters)
                    .enumerate()
                    .map(|(index, (name, counter))| {
                        (
                            format!("section-{index}"),
                            name.clone(),
                            format!("Row {}", counter.row),
                        )
                    }),
            )
            .chosen(project.section)
            .build()
    }

    /// The repeat lengths and none at all, the current one marked. A tap sets
    /// it and goes back to the count.
    fn repeat_screen(&self) -> Screen {
        let total = self.counter().repeat_total;
        let chosen = if self.repeats() {
            REPEATS
                .iter()
                .position(|rows| *rows == total)
                .map(|at| at + 1)
        } else {
            Some(0)
        };
        let lengths = REPEATS
            .iter()
            .map(|rows| (format!("repeat-{rows}"), format!("{rows} rows")));
        let screen = ScreenBuilder::new("needles-repeat")
            .top_bar("Repeat length")
            .choose(
                "Rows in the repeat",
                std::iter::once(("repeat-none".to_owned(), "No repeat".to_owned())).chain(lengths),
            );
        match chosen {
            Some(index) => screen.chosen(index),
            None => screen,
        }
        .build()
    }

    /// The page of the section list holding the section being knitted,
    /// counted the way the runtime pages it.
    fn open_sections(&mut self, context: &Context) {
        self.route = Route::Sections;
        self.notice = None;
        let per_page = kobo_sdk::options_per_page(&self.panel(context), true).max(1);
        let section = self.projects[self.current].section;
        self.sections_page = u16::try_from(section / per_page).unwrap_or(0);
    }

    fn turn_sections(&mut self, context: &Context, forward: bool) {
        let last = kobo_sdk::options_pages(
            self.projects[self.current].sections.len(),
            &self.panel(context),
            true,
        )
        .saturating_sub(1);
        self.sections_page = if forward {
            self.sections_page
                .saturating_add(1)
                .min(u16::try_from(last).unwrap_or(0))
        } else {
            self.sections_page.saturating_sub(1)
        };
    }

    /// Everything being counted, each with where it stands, so switching
    /// projects is picking up the right needle rather than starting over.
    fn paged_rows(
        context: &Context,
        screen: ScreenBuilder,
        rows: &[(String, String, String, RowLead)],
        page: usize,
        pinned_action: bool,
    ) -> (ScreenBuilder, usize) {
        let labels = rows
            .iter()
            .map(|(_, title, detail, _)| (title.as_str(), detail.as_str()))
            .collect::<Vec<_>>();
        let pages = context.paginate_rows_under(
            &labels,
            pinned_action,
            kobo_sdk::Position::AtTheFoot,
            &screen.clone().build(),
        );
        let count = pages.len().max(1);
        let page = page.min(count - 1);
        let visible = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        let mut screen = screen.rows(visible.iter().map(|&index| rows[index].clone()));
        if count > 1 {
            screen = screen
                .page_turns("list-previous", "list-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(count).unwrap_or(u16::MAX),
                );
        }
        (screen, count)
    }

    fn projects_screen(&self, context: &Context) -> (Screen, usize) {
        let rows = self
            .projects
            .iter()
            .enumerate()
            .map(|(index, project)| {
                (
                    format!("project-{index}"),
                    context.clamped_row(&project.name, 2, false),
                    format!(
                        "{} · row {}",
                        project
                            .sections
                            .get(project.section)
                            .map_or("", String::as_str),
                        project.counters[project.section].row
                    ),
                    RowLead::Number(u16::try_from(index + 1).unwrap_or(u16::MAX)),
                )
            })
            .collect::<Vec<_>>();
        let (screen, pages) = Self::paged_rows(
            context,
            ScreenBuilder::new("needles-projects").top_bar("Projects"),
            &rows,
            self.project_page,
            false,
        );
        (screen.build(), pages)
    }

    /// The synced collections, a page at a time under the tabs.
    ///
    /// Held sideways at the larger text sizes, a refused key's banner and
    /// the tabs leave less room than one pattern of two lines and its
    /// designer, so the titles are cut to one line, and then the designers
    /// go, before a pattern is pushed off the panel. The banner keeps its
    /// whole sentence, since it is what says how to fix the sync.
    fn library(&self, context: &Context) -> (Screen, usize) {
        let metrics = context.metrics();
        let mut shaped = None;
        for (lines, designers) in [(2, true), (1, true), (1, false)] {
            let (screen, pages) = self.library_with(context, lines, designers);
            let fits = !screen
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .has_errors();
            shaped = Some((screen, pages));
            if fits {
                break;
            }
        }
        shaped.unwrap_or_else(|| self.library_with(context, 1, false))
    }

    fn library_with(&self, context: &Context, lines: usize, designers: bool) -> (Screen, usize) {
        let mut screen = ScreenBuilder::new("needles-library").top_bar("Library");
        let problem = self
            .sync_problem
            .as_ref()
            .filter(|(collection, _)| *collection == self.collection)
            .map(|(_, problem)| problem);
        if let Some(problem) = problem {
            // No sign-in on the banner: the key is installed from a computer,
            // and the problem's own words name the command.
            screen = screen.problem_banner_with(problem, "sync", None);
        } else if let Some((level, note)) = &self.notice {
            screen = screen.banner(*level, note);
        }
        // Where the banner carries Try again, Sync at the foot would be a
        // second control for the same job, so it gives way to the banner.
        let retry_on_banner = problem.is_some_and(offers_try_again);
        let selected = self.collection.index();
        let mut pages = 1;
        if self.loaded.iter().any(|loaded| *loaded) {
            screen = screen.tabs(
                selected,
                [
                    ("library-tab", "Library"),
                    ("queue-tab", "Queue"),
                    ("favorites-tab", "Favorites"),
                ],
            );
            if self.libraries[selected].is_empty() && !self.synced[selected] {
                // Under a failed sync, "nothing in your favorites" would be
                // a guess: they have simply not reached this reader yet.
                screen = screen.splash(
                    Some(Glyph::Bookmark),
                    "Not synced yet",
                    format!(
                        "Sync to bring your Ravelry {} to this reader.",
                        self.collection.title().to_lowercase()
                    ),
                );
            } else if self.libraries[selected].is_empty() {
                screen = screen.splash(
                    Some(Glyph::Bookmark),
                    // The banner above says what is wrong with the account,
                    // if anything, so this only says what belongs here.
                    format!(
                        "Nothing in your Ravelry {}",
                        self.collection.title().to_lowercase()
                    ),
                    "Patterns you add on Ravelry show here after you sync.",
                );
            } else {
                let rows = self.libraries[selected]
                    .iter()
                    .enumerate()
                    .map(|(index, pattern)| {
                        (
                            format!("pattern-{index}"),
                            context.clamped_row(&pattern.title, lines, true),
                            if designers {
                                pattern.detail.clone()
                            } else {
                                String::new()
                            },
                            RowLead::Icon(Glyph::Bookmark),
                        )
                    })
                    .collect::<Vec<_>>();
                (screen, pages) = Self::paged_rows(
                    context,
                    screen,
                    &rows,
                    self.collection_pages[selected],
                    !retry_on_banner,
                );
            }
        } else {
            screen = screen.skeleton(5);
        }
        let sync = self.task.as_ref().map_or_else(
            || format!("Sync {}", self.collection.title()),
            |(_, collection)| format!("Syncing {}…", collection.title()),
        );
        if retry_on_banner {
            return (screen.build(), pages);
        }
        (screen.bottom_action("sync", sync).build(), pages)
    }

    /// The owner's own patterns, in the order they were sent, and the ones
    /// that came with Needles.
    ///
    /// A pattern somebody went to the trouble of sending is the one they came
    /// for, so theirs lead. Each says whether it has been opened, since that
    /// is where it reopens.
    fn patterns_screen(&self, context: &Context) -> (Screen, usize) {
        const OWN: &str = "Your patterns";
        const WITH_NEEDLES: &str = "Included";
        let mut screen = ScreenBuilder::new("needles-patterns")
            .top_bar("Patterns")
            .top_bar_action("add", "Add your own");
        if let Some((level, note)) = &self.notice {
            screen = screen.banner(*level, note);
        }
        let own = self.shelved.iter().enumerate().map(|(index, pattern)| {
            let opened = self
                .positions
                .has_read(&position_id(&pattern.file))
                .unwrap_or(false);
            (
                format!("shelved-{index}"),
                context.clamped_row(&pattern.title, 2, false),
                if opened {
                    "Opens where you left it".to_owned()
                } else {
                    "Not opened yet".to_owned()
                },
                Glyph::Yarn,
            )
        });
        let with_needles = INCLUDED.iter().enumerate().map(|(index, pattern)| {
            (
                format!("included-{index}"),
                pattern.title.to_owned(),
                pattern.detail.to_owned(),
                Glyph::Yarn,
            )
        });
        let rows: Vec<_> = own.chain(with_needles).collect();
        let labels: Vec<_> = rows
            .iter()
            .map(|(_, title, detail, _)| (title.as_str(), detail.as_str()))
            .collect();
        // Either heading, or both, may stand on a page, so every page is
        // measured with both.
        let measured = screen.clone().section(OWN).section(WITH_NEEDLES).build();
        let pages =
            context.paginate_rows_under(&labels, false, kobo_sdk::Position::AtTheFoot, &measured);
        let count = pages.len().max(1);
        let page = self.patterns_page.min(count - 1);
        let visible = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        let (own, with_needles): (Vec<usize>, Vec<usize>) =
            visible.iter().partition(|&&row| row < self.shelved.len());
        for (heading, group) in [(OWN, own), (WITH_NEEDLES, with_needles)] {
            if !group.is_empty() {
                screen = screen
                    .section(heading)
                    .rows(group.into_iter().map(|row| rows[row].clone()));
            }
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

    /// How a pattern gets here, as the three things to do on the computer.
    ///
    /// It used to be a command to type. Everybody who set Cobalt up has the
    /// window it can be done in, and the command is in its help for those who
    /// would rather. Where a notice and large text leave no room, the line on
    /// charts goes, and then the first sentence.
    fn add_screen(&self, context: &Context) -> Screen {
        let with = |sentence: bool, charts: bool| {
            let mut screen = ScreenBuilder::new("needles-add").top_bar("Add a pattern");
            if let Some((level, note)) = &self.notice {
                screen = screen.banner(*level, note);
            }
            if sentence {
                screen = screen.text("Send it from your computer over Wi-Fi.");
            }
            screen = screen.rows([
                (
                    "step-1",
                    "Open Cobalt on your computer",
                    "Get it at bandarlabs.github.io/Cobalt",
                    RowLead::Number(1),
                ),
                (
                    "step-2",
                    "Click Needles",
                    "In the list under Reader Tools",
                    RowLead::Number(2),
                ),
                (
                    "step-3",
                    "Choose your pattern and send it",
                    "A PDF or a text file",
                    RowLead::Number(3),
                ),
            ]);
            if charts {
                screen = screen.secondary("Charts and photos stay on the page.");
            }
            screen
                .fill()
                .primary_button("check-patterns", "Check for patterns")
                .build()
        };
        let metrics = context.metrics();
        [(true, true), (true, false), (false, false)]
            .into_iter()
            .map(|(sentence, charts)| with(sentence, charts))
            .find(|candidate| {
                !candidate
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
            })
            .unwrap_or_else(|| with(false, false))
    }

    fn reading_title(&self) -> &str {
        self.reading
            .as_ref()
            .and_then(|file| self.title_of(file))
            .unwrap_or("Pattern")
    }

    fn title_of(&self, file: &str) -> Option<&str> {
        let own = self.shelved.iter().find(|pattern| pattern.file == file);
        own.map(|pattern| pattern.title.as_str()).or_else(|| {
            INCLUDED
                .iter()
                .find(|pattern| pattern.file == file)
                .map(|pattern| pattern.title)
        })
    }

    /// The file of the pattern the current project is knitted from. A project
    /// is named after its pattern, and the owner's own of that name comes
    /// before one that came with Needles.
    fn pattern_being_knitted(&self) -> Option<String> {
        let name = &self.projects[self.current].name;
        let own = self.shelved.iter().find(|pattern| pattern.title == *name);
        own.map(|pattern| pattern.file.clone()).or_else(|| {
            INCLUDED
                .iter()
                .find(|pattern| pattern.title == name)
                .map(|pattern| pattern.file.to_owned())
        })
    }

    /// Reads the shelf again: what is on it, and what the push index calls
    /// it. Done on start and on every wake, so a push shows up without a
    /// restart.
    fn refresh_shelf(&mut self, context: &mut Context) {
        context.shelf().list();
        if self.index_load.is_none() {
            let mut load = ShelfDownload::new(PATTERN_INDEX).at_most(MAX_INDEX);
            load.start(context);
            self.index_load = Some(load);
        }
    }

    fn shelf_listed(&mut self, items: &[(String, u32)]) {
        self.listed = items
            .iter()
            .map(|(name, _)| name.clone())
            .filter(|name| is_pattern_file(name))
            .collect();
        self.arrange();
        // Somebody who asked whether their pattern has arrived is shown it,
        // or told that it has not.
        if let Some(before) = self.checking.take() {
            let arrived = |pattern: &Shelved| !before.contains(&pattern.file);
            if self.shelved.iter().any(arrived) {
                self.notice = None;
                self.patterns_page = 0;
                self.route = Route::Patterns;
            } else {
                self.notice = Some((BannerLevel::Info, NOTHING_NEW.to_owned()));
            }
        }
    }

    /// The listed patterns in the push index's order with its titles, then
    /// any it does not name. Either answer can arrive first.
    fn arrange(&mut self) {
        let mut files = self.listed.clone();
        // The order the push index gives, then anything it does not know.
        files.sort_by_key(|file| {
            (
                self.titles
                    .iter()
                    .position(|(known, _)| known == file)
                    .unwrap_or(usize::MAX),
                file.clone(),
            )
        });
        self.shelved = files
            .into_iter()
            .map(|file| Shelved {
                title: self
                    .titles
                    .iter()
                    .find(|(known, _)| *known == file)
                    .map_or_else(|| title_from_file(&file), |(_, title)| title.clone()),
                file,
            })
            .collect();
    }

    fn read_index(&mut self, bytes: &[u8]) {
        self.titles = std::str::from_utf8(bytes)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (file, title) = line.split_once('\t')?;
                let title = title.trim();
                (is_pattern_file(file) && !title.is_empty())
                    .then(|| (file.to_owned(), title.chars().take(80).collect()))
            })
            .collect();
        self.arrange();
    }

    fn choose_pattern(&mut self) {
        self.patterns_page = 0;
        self.route = Route::Patterns;
        self.notice = None;
    }

    /// Leaves the pattern being read, keeping its page for next time.
    fn close_pattern(&mut self, context: &mut Context) {
        self.keep_position(context);
        if let Some(pdf) = self.pdf.take() {
            pdf.close(context);
        }
        self.book.close(context);
        self.reading = None;
        self.charts.clear();
        self.chart = None;
        context.device().allow_sleep();
    }

    /// Keeps the open pattern's page, so it reopens there.
    fn keep_position(&mut self, context: &mut Context) {
        let Some(file) = &self.reading else {
            return;
        };
        // A PDF's place is a page and a part of it, kept as Books keeps one.
        let memory = match &self.pdf {
            Some(pdf) => pdf.displayed_place().map(|(page, part)| kobo_read::Memory {
                at: page,
                within: part,
                scale: self.positions.text_scale(),
                ..kobo_read::Memory::default()
            }),
            None => self.book.memory().cloned(),
        };
        if let Some(memory) = memory {
            self.positions.keep(context, position_id(file), memory);
        }
    }

    /// Clears the count of the section being worked, keeping it for Undo.
    fn restart_section(&mut self, context: &mut Context) {
        let current = self.current;
        let project = &mut self.projects[current];
        let section = project.section;
        let old = project.counters[section].clone();
        if old.row == 0 {
            self.notice = Some((
                BannerLevel::Info,
                "This section is already at row 0.".to_owned(),
            ));
            return;
        }
        project.counters[section] = Counter {
            repeat_total: old.repeat_total,
            ..Counter::default()
        };
        self.notice = Some((
            BannerLevel::Info,
            format!(
                "{} starts again at row 0. Undo brings back row {}.",
                project
                    .sections
                    .get(section)
                    .map_or("This section", String::as_str),
                old.row
            ),
        ));
        self.restarted = Some((current, section, old));
        self.save(context);
    }

    fn turn_list(&mut self, context: &Context, forward: bool) {
        let count = match self.route {
            Route::Projects => self.projects_screen(context).1,
            Route::Library => self.library(context).1,
            Route::Patterns => self.patterns_screen(context).1,
            _ => return,
        };
        let page = match self.route {
            Route::Projects => &mut self.project_page,
            Route::Library => &mut self.collection_pages[self.collection.index()],
            Route::Patterns => &mut self.patterns_page,
            _ => return,
        };
        let last = count.saturating_sub(1);
        *page = if forward {
            page.saturating_add(1).min(last)
        } else {
            (*page).min(last).saturating_sub(1)
        };
    }

    /// A Ravelry pattern, to follow or to read.
    ///
    /// Held sideways at the larger text sizes, a banner over the pattern
    /// leaves no room for everything, so the sentence on sending a PDF goes
    /// first (Read a pattern leads to how it is sent), and then the two
    /// buttons stand side by side. Both buttons stay at every size.
    fn pattern(&self, context: &Context) -> Screen {
        let metrics = context.metrics();
        [(true, false), (false, false)]
            .into_iter()
            .map(|(sentence, beside)| self.pattern_with(sentence, beside))
            .find(|screen| {
                !screen
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
            })
            .unwrap_or_else(|| self.pattern_with(false, true))
    }

    fn pattern_with(&self, sentence: bool, beside: bool) -> Screen {
        let title = self
            .selected
            .as_ref()
            .map_or("Pattern", |pattern| pattern.title.as_str());
        // The banner leads, as on every other screen: added after the
        // buttons, a failure landed under them.
        let mut screen = ScreenBuilder::new("needles-pattern").top_bar("Pattern");
        if let Some((level, note)) = &self.notice {
            screen = screen.banner(*level, note);
        }
        screen = screen.heading(title);
        if sentence {
            screen = screen.text("To read it here, send a PDF you own from your computer.");
        }
        if !beside {
            return screen
                .primary_button("follow", "Follow this pattern")
                .button("read", "Read a pattern")
                .build();
        }
        screen
            .band(
                BandAlign::Middle,
                [
                    (
                        SlotWidth::Fill,
                        Box::new(|slot: ScreenBuilder| {
                            slot.primary_button("follow", "Follow this pattern")
                        })
                            as Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>,
                    ),
                    (
                        SlotWidth::Fill,
                        Box::new(|slot: ScreenBuilder| slot.button("read", "Read a pattern")),
                    ),
                ],
            )
            .build()
    }

    fn save(&self, context: &mut Context) {
        let mut out = format!("3\n{}", self.current);
        for project in &self.projects {
            let sections = project
                .sections
                .iter()
                .map(|section| hex(section))
                .collect::<Vec<_>>()
                .join("|");
            let counters = project
                .counters
                .iter()
                .map(|counter| {
                    format!(
                        "{},{},{}",
                        counter.row, counter.repeat, counter.repeat_total
                    )
                })
                .collect::<Vec<_>>()
                .join("|");
            out.push_str(&format!(
                "\n{}\t{}\t{}\t{}",
                hex(&project.name),
                project.section,
                sections,
                counters
            ));
        }
        context.store().save(STATE, out);
    }

    fn increment(&mut self, context: &mut Context) {
        self.restarted = None;
        let counter = self.counter_mut();
        counter.row = counter.row.saturating_add(1);
        counter.repeat = if counter.repeat >= counter.repeat_total {
            1
        } else {
            counter.repeat.saturating_add(1)
        };
        self.notice = None;
        context.device().keep_awake(Duration::from_secs(14_400));
        self.save(context);
    }

    fn undo(&mut self, context: &mut Context) {
        if let Some((project, section, counter)) = self.restarted.take() {
            if project == self.current && section == self.projects[project].section {
                self.projects[project].counters[section] = counter;
                self.notice = None;
                self.save(context);
                return;
            }
        }
        let counter = self.counter_mut();
        if counter.row > 0 {
            counter.row -= 1;
            counter.repeat = if counter.row == 0 {
                0
            } else if counter.repeat <= 1 {
                counter.repeat_total
            } else {
                counter.repeat - 1
            };
            self.notice = None;
            self.save(context);
        } else {
            self.notice = Some((
                BannerLevel::Info,
                "Already at row 0; nothing was undone.".to_owned(),
            ));
        }
    }

    /// The counter's choices: which section is being knitted, how long its
    /// repeat is, and which way up the counter is held. Says whether the
    /// action was one of them.
    fn counter_choice(&mut self, context: &mut Context, action: ActionId) -> bool {
        let picked_section = (0..self.projects[self.current].sections.len())
            .find(|index| action == action_id(&format!("section-{index}")))
            .filter(|_| self.route == Route::Sections);
        let picked_total = REPEATS
            .into_iter()
            .find(|rows| action == action_id(&format!("repeat-{rows}")))
            .filter(|_| self.route == Route::RepeatLength);
        let no_repeat = action == action_id("repeat-none") && self.route == Route::RepeatLength;
        if action == action_id("turn") {
            self.landscape = !self.landscape;
            context.store().save(
                TURN,
                if self.landscape {
                    "landscape"
                } else {
                    "portrait"
                },
            );
        } else if action == action_id("section") {
            self.open_sections(context);
        } else if action == action_id("sections-next") {
            self.turn_sections(context, true);
        } else if action == action_id("sections-previous") {
            self.turn_sections(context, false);
        } else if let Some(index) = picked_section {
            self.projects[self.current].section = index;
            self.restarted = None;
            self.notice = None;
            self.route = Route::Project;
            self.save(context);
        } else if action == action_id("repeat-total") {
            self.route = Route::RepeatLength;
            self.notice = None;
        } else if let Some(total) = picked_total {
            self.set_repeat_total(context, total);
            self.show_repeat(context, true);
            self.route = Route::Project;
        } else if no_repeat {
            self.show_repeat(context, false);
            self.route = Route::Project;
        } else {
            return false;
        }
        true
    }

    fn show_repeat(&mut self, context: &mut Context, shown: bool) {
        self.repeats = Some(shown);
        context
            .store()
            .save(REPEAT_SHOWN, if shown { "on" } else { "off" });
    }

    /// Sets the repeat of the section being knitted. The place in the
    /// repeat stays where it is, unless the new repeat is shorter than the
    /// row reached, when it is the new repeat's last row.
    fn set_repeat_total(&mut self, context: &mut Context, total: u8) {
        let counter = self.counter_mut();
        counter.repeat_total = total;
        counter.repeat = counter.repeat.min(total);
        self.save(context);
    }

    /// The ways to a pattern: the row over the count, the list, how to add
    /// one, and the patterns themselves. Says whether the action was one.
    fn pattern_choice(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("read") {
            let knitted = self
                .pattern_being_knitted()
                .filter(|_| self.route == Route::Project);
            match knitted {
                Some(file) => self.open_pattern(context, file),
                None => self.choose_pattern(),
            }
        } else if action == action_id("patterns") {
            self.choose_pattern();
        } else if action == action_id("add") {
            self.route = Route::Add;
            self.notice = None;
        } else if let Some((_, included)) = INCLUDED
            .iter()
            .enumerate()
            .find(|(index, _)| action == action_id(&format!("included-{index}")))
        {
            self.open_included(context, included);
        } else if let Some(index) =
            (0..self.shelved.len()).find(|index| action == action_id(&format!("shelved-{index}")))
        {
            let file = self.shelved[index].file.clone();
            self.open_pattern(context, file);
        } else {
            return false;
        }
        true
    }

    /// Gives an action to the open PDF. Says whether there was one to take it.
    fn act_on_pdf(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(pdf) = &mut self.pdf else {
            return false;
        };
        let before = pdf.displayed_place();
        let leaving = pdf.act(context, action);
        let turned = pdf.displayed_place() != before;
        if leaving {
            self.close_pattern(context);
            self.route = Route::Project;
        } else if turned {
            self.keep_position(context);
        }
        true
    }

    fn sync(&mut self, context: &mut Context) {
        if self.task.is_some() {
            return;
        }
        self.fetch_collection(context, self.collection);
    }

    /// Asks for a collection, or for whose it is while that is not known.
    fn fetch_collection(&mut self, context: &mut Context, collection: Collection) {
        let url = self
            .owner
            .as_deref()
            .map_or_else(|| WHO.to_owned(), |owner| collection.url(owner));
        if let Some(task) = context.spawn_retrying(Task::Fetch {
            url,
            offset: 0,
            max_bytes: MAX_JSON,
            credential: Some(Credential::basic("ravelry")),
            headers: Vec::new(),
        }) {
            self.task = Some((task, collection));
            self.sync_problem = None;
            self.notice = Some((
                BannerLevel::Info,
                format!(
                    "Reading your Ravelry {}.",
                    collection.title().to_lowercase()
                ),
            ));
        }
    }

    fn read_library(&mut self, bytes: &[u8], collection: Collection) -> bool {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return false;
        };
        let Ok(value) = kobo_json::parse(text) else {
            return false;
        };
        let Some(patterns) = value.get(collection.result_key()).and_then(Value::as_array) else {
            return false;
        };
        self.libraries[collection.index()] = patterns
            .iter()
            .filter_map(pattern_from)
            .take(MAX_PATTERNS)
            .collect();
        self.loaded[collection.index()] = true;
        self.synced[collection.index()] = true;
        self.collection_pages[collection.index()] = 0;
        true
    }

    fn open_pattern(&mut self, context: &mut Context, file: String) {
        if self.loading.is_some() {
            return;
        }
        self.charts.clear();
        self.chart = None;
        if let Some(included) = INCLUDED.iter().find(|pattern| pattern.file == file) {
            self.open_included(context, included);
            return;
        }
        if is_pdf(&file) {
            self.open_pdf(context, file);
            return;
        }
        let mut loading = ShelfDownload::new(file.clone()).at_most(MAX_PATTERN);
        loading.start(context);
        self.loading = Some(loading);
        self.reading = Some(file);
        self.notice = Some((
            BannerLevel::Info,
            "Opening the pattern sent from your computer.".to_owned(),
        ));
    }

    fn open_included(&mut self, context: &mut Context, included: &Included) {
        self.reading = Some(included.file.to_owned());
        self.show_text(context, included.file, included.text.as_bytes());
    }

    /// Opens a PDF as its own pages, drawn by the runtime from the file on
    /// the shelf. Its words are never read, so it brings no sections, and the
    /// project it is counted under has the everyday ones.
    fn open_pdf(&mut self, context: &mut Context, file: String) {
        let title = self.title_of(&file).unwrap_or("Pattern").to_owned();
        let memory = self.positions.memory(&position_id(&file));
        self.current = self.project_for(&title);
        self.save(context);
        self.pdf = Some(Pdf::resume(
            context,
            file.clone(),
            title,
            true,
            (memory.at, memory.within),
        ));
        self.reading = Some(file);
        self.route = Route::Reading;
        self.notice = None;
    }

    /// Opens the words of a pattern in the reader.
    ///
    /// The pattern being read is the work being counted: its own sections
    /// take over the project it belongs to, named after its title heading.
    fn show_text(&mut self, context: &mut Context, file: &str, bytes: &[u8]) {
        let memory = self.positions.memory(&position_id(file));
        if self.book.open_bytes(context, file, bytes, memory).is_err() {
            self.reading = None;
            self.notice = Some((BannerLevel::Error, PATTERN_UNREADABLE.to_owned()));
            return;
        }
        let (title, sections) = parse_pattern(bytes);
        let counting = title.map_or(self.current, |title| self.project_for(&title));
        self.current = counting;
        if !sections.is_empty() {
            self.projects[counting].adopt_sections(sections);
        }
        self.save(context);
        self.charts = self.book.missing_pictures().into_iter().collect();
        self.load_next_chart(context);
        self.route = Route::Reading;
        self.notice = None;
    }

    /// Reads the pattern's charts off the shelf one at a time. A chart only
    /// has bytes to read when the transfer brought them across under the same
    /// name, so anything that is not a shelf name -- a link out to the web --
    /// keeps its caption and no frame.
    fn load_next_chart(&mut self, context: &mut Context) {
        while let Some(name) = self.charts.pop_front() {
            if !is_valid_key(&name) {
                continue;
            }
            let mut download =
                ShelfDownload::new(&name).at_most(kobo_bookview::MAX_PICTURE_BYTES as usize);
            download.start(context);
            self.chart = Some((name, download));
            return;
        }
        self.chart = None;
        self.book.settle_pictures(context);
    }

    fn restore(&mut self, bytes: &[u8]) {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return;
        };
        let mut fields = text.lines();
        match fields.next() {
            Some("3") => self.restore_projects(fields),
            Some("2") => self.restore_projects_v2(fields),
            // The first version kept one set of counters and the followed
            // pattern's name; that is one project with a little history.
            Some("1") => self.restore_alone(fields),
            _ => {}
        }
    }

    fn restore_projects<'a>(&mut self, mut fields: impl Iterator<Item = &'a str>) {
        let Some(Ok(current)) = fields.next().map(str::parse::<usize>) else {
            return;
        };
        let mut projects = Vec::new();
        for line in fields {
            let mut parts = line.split('\t');
            let (Some(name), Some(section), Some(sections), Some(counters)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return;
            };
            let sections = sections
                .split('|')
                .map(unhex)
                .collect::<Option<Vec<_>>>()
                .filter(|sections| !sections.is_empty() && sections.len() <= MAX_SECTIONS);
            let (Some(name), Ok(section), Some(sections), Some(counters)) = (
                unhex(name),
                section.parse::<usize>(),
                sections,
                parse_counters(counters),
            ) else {
                return;
            };
            if name.is_empty() || section >= sections.len() || counters.len() != sections.len() {
                return;
            }
            projects.push(Project {
                name,
                sections,
                section,
                counters,
            });
        }
        if projects.is_empty() || current >= projects.len() {
            return;
        }
        self.projects = projects;
        self.current = current;
    }

    /// Version two kept the same three everyday sections on every project.
    fn restore_projects_v2<'a>(&mut self, mut fields: impl Iterator<Item = &'a str>) {
        let Some(Ok(current)) = fields.next().map(str::parse::<usize>) else {
            return;
        };
        let mut projects = Vec::new();
        for line in fields {
            let mut parts = line.split('\t');
            let (Some(name), Some(section), Some(counters)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return;
            };
            let (Some(name), Ok(section), Some(counters)) = (
                unhex(name),
                section.parse::<usize>(),
                parse_counters(counters),
            ) else {
                return;
            };
            if name.is_empty() || section >= SECTIONS.len() || counters.len() != SECTIONS.len() {
                return;
            }
            let mut project = Project::new(name);
            project.section = section;
            project.counters = counters;
            projects.push(project);
        }
        if projects.is_empty() || current >= projects.len() {
            return;
        }
        self.projects = projects;
        self.current = current;
    }

    fn restore_alone<'a>(&mut self, mut fields: impl Iterator<Item = &'a str>) {
        let (Some(section), Some(selected), Some(counters)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return;
        };
        let Ok(section) = section.parse::<usize>() else {
            return;
        };
        if section >= SECTIONS.len() {
            return;
        }
        let Some(counters) =
            parse_counters(counters).filter(|counters| counters.len() == SECTIONS.len())
        else {
            return;
        };
        let name = unhex(selected)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| PLAIN.to_owned());
        let mut project = Project::new(name);
        project.section = section;
        project.counters = counters;
        self.projects = vec![project];
        self.current = 0;
    }
}

impl Default for Needles {
    fn default() -> Self {
        Self {
            route: Route::Project,
            projects: vec![Project::new(PLAIN)],
            current: 0,
            collection: Collection::Library,
            project_page: 0,
            collection_pages: [0; 3],
            libraries: std::array::from_fn(|_| Vec::new()),
            loaded: [false; 3],
            synced: [false; 3],
            selected: None,
            notice: None,
            sync_problem: None,
            sections_page: 0,
            task: None,
            owner: None,
            loading: None,
            charts: VecDeque::new(),
            chart: None,
            book: BookView::new(),
            pdf: None,
            shelved: Vec::new(),
            titles: Vec::new(),
            listed: Vec::new(),
            index_load: None,
            patterns_page: 0,
            reading: None,
            positions: Progress::default(),
            restarted: None,
            menu_open: false,
            repeats: None,
            checking: None,
            count: Cell::new(None),
            landscape: false,
            sent_orientation: Cell::new(None),
        }
    }
}

/// Whether a Ravelry problem's banner carries Try again, as
/// `problem_banner_with` draws it with no sign-in: a reader off the Wi-Fi is
/// offered Join Wi-Fi instead, and a refused or missing key nothing, since
/// asking again would fail the same way until the key is fixed.
fn offers_try_again(problem: &Problem) -> bool {
    problem.retryable && problem.cause != Cause::Offline
}

/// The name Ravelry files this key's collections under.
///
/// The runtime lets the key go to these letters and no others, so a name with
/// anything else in it is one that could not be asked for.
fn owner_in(bytes: &[u8]) -> Option<String> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let name = value.get("user")?.get("username")?.as_str()?;
    let usual = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    ((1..=64).contains(&name.len()) && name.bytes().all(usual)).then(|| name.to_owned())
}

/// One thing in a collection, which each collection writes in its own way: a
/// volume in the library, a place in the queue, and a favorite around the
/// pattern it is for. A field that is there may still hold nothing.
fn pattern_from(value: &Value) -> Option<Pattern> {
    let inner = ["favorited", "pattern"]
        .into_iter()
        .filter_map(|name| value.get(name));
    let places: Vec<&Value> = std::iter::once(value).chain(inner).collect();
    let words = |names: &[&str]| {
        places.iter().find_map(|place| {
            names
                .iter()
                .filter_map(|name| place.get(name))
                // A designer comes as a name, or as somebody who has one.
                .filter_map(|found| found.as_str().or_else(|| found.get("name")?.as_str()))
                .map(str::trim)
                // A blank field is no answer, and a later one may have it.
                .find(|words| !words.is_empty())
        })
    };
    let title = words(&["title", "pattern_name", "name", "short_pattern_name"])?;
    let detail = words(&[
        "author_name",
        "pattern_author_name",
        "designer",
        "pattern_author",
    ])
    .map_or_else(|| "Ravelry pattern".to_owned(), str::to_owned);
    Some(Pattern {
        title: kobo_sdk::drawable(title).into_owned(),
        detail: kobo_sdk::drawable(&detail).into_owned(),
    })
}

/// A transferred pattern's own outline: its title heading and the sections
/// its counting should follow. Second-level headings are the sections when
/// the pattern has that much structure; a flat pattern counts by its
/// top-level headings past the title. A title alone is not a section list.
fn parse_pattern(markdown: &[u8]) -> (Option<String>, Vec<String>) {
    let Ok(text) = std::str::from_utf8(markdown) else {
        return (None, Vec::new());
    };
    let headings = text
        .lines()
        .filter_map(|line| {
            let hashes = line.chars().take_while(|c| *c == '#').count();
            if hashes == 0 || hashes > 6 {
                return None;
            }
            let heading = line[hashes..].trim().trim_end_matches('#').trim();
            (!heading.is_empty()).then(|| (hashes, heading.chars().take(60).collect::<String>()))
        })
        .collect::<Vec<_>>();
    let title = headings
        .iter()
        .find(|(level, _)| *level == 1)
        .map(|(_, heading)| heading.clone());
    let at_level = |level: usize| {
        headings
            .iter()
            .filter(|(here, _)| *here == level)
            .map(|(_, heading)| heading.clone())
            .collect::<Vec<_>>()
    };
    let mut sections = if headings.iter().any(|(level, _)| *level == 2) {
        at_level(2)
    } else {
        let mut flat = at_level(1);
        if let Some(title) = &title {
            flat.retain(|heading| heading != title);
        }
        if flat.len() > 1 {
            flat
        } else {
            Vec::new()
        }
    };
    let mut seen = Vec::<String>::new();
    sections.retain(|heading| {
        let fresh = !seen.contains(heading);
        seen.push(heading.clone());
        fresh
    });
    sections.truncate(MAX_SECTIONS);
    (title, sections)
}

/// The counters as saved, or nothing when any one is off.
fn parse_counters(text: &str) -> Option<Vec<Counter>> {
    text.split('|')
        .map(|counter| {
            let mut parts = counter.split(',');
            let (Some(row), Some(repeat), Some(total)) = (parts.next(), parts.next(), parts.next())
            else {
                return None;
            };
            let (Ok(row), Ok(repeat), Ok(repeat_total)) =
                (row.parse(), repeat.parse(), total.parse())
            else {
                return None;
            };
            (repeat_total > 0 && repeat <= repeat_total).then_some(Counter {
                row,
                repeat,
                repeat_total,
            })
        })
        .collect::<Option<Vec<_>>>()
}

fn is_pattern_file(name: &str) -> bool {
    name == PATTERN_BLOB
        || name
            .strip_prefix(PATTERN_PREFIX)
            .and_then(|rest| {
                rest.strip_suffix(".md")
                    .or_else(|| rest.strip_suffix(".pdf"))
            })
            .is_some_and(|stem| !stem.is_empty())
}

fn is_pdf(file: &str) -> bool {
    file.strip_suffix(".pdf").is_some()
}

/// A readable name for a pattern the push index does not list, from its
/// file name: `pattern-winter-socks.md` reads "Winter socks".
fn title_from_file(file: &str) -> String {
    if file == PATTERN_BLOB {
        return "Pattern".to_owned();
    }
    let words = file
        .trim_start_matches(PATTERN_PREFIX)
        .trim_end_matches(".md")
        .trim_end_matches(".pdf")
        .replace(['-', '_'], " ");
    let mut letters = words.trim().chars();
    letters.next().map_or_else(
        || "Pattern".to_owned(),
        |first| first.to_uppercase().chain(letters).collect(),
    )
}

/// The key a pattern's reading position is kept under.
fn position_id(file: &str) -> String {
    kobo_bookview::positions::identity(&format!("needles:{file}"))
}

fn hex(text: &str) -> String {
    use std::fmt::Write as _;
    text.bytes().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn unhex(text: &str) -> Option<String> {
    if text.len() % 2 != 0 {
        return None;
    }
    let bytes = text
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let high = char::from(pair[0]).to_digit(16)?;
            let low = char::from(pair[1]).to_digit(16)?;
            u8::try_from(high * 16 + low).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

impl KoboApp for Needles {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(STATE);
        for collection in Collection::ALL {
            context.store().load(collection.key());
        }
        context.store().load(POSITIONS);
        context.store().load(TURN);
        context.store().load(REPEAT_SHOWN);
        self.refresh_shelf(context);
        self.show(context);
    }

    /// A pattern pushed while the reader slept is on the shelf when it
    /// wakes, so the list is read again.
    fn on_resume(&mut self, context: &mut Context) {
        self.refresh_shelf(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.refresh_shelf(context);
        self.show(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.keep_position(context);
    }

    /// Shelf answers carry the file they are for, so the index read is
    /// routed by name and a refusal for it cannot fail a pattern opening.
    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if name == PATTERN_INDEX {
            let Some(load) = &mut self.index_load else {
                return;
            };
            match load.advance(context, &result) {
                ShelfProgress::Done => {
                    let bytes = self.index_load.take().expect("index read").take();
                    self.read_index(&bytes);
                    self.show(context);
                }
                ShelfProgress::Failed(_) => self.index_load = None,
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
            }
            return;
        }
        self.on_store(context, result);
    }

    #[allow(clippy::too_many_lines)]
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if let StoreResult::Shelf(items) = &result {
            self.shelf_listed(items);
            self.show(context);
            return;
        }
        if matches!(&result, StoreResult::Loaded { key, .. } if key == POSITIONS) {
            self.positions.load(result);
            self.show(context);
            return;
        }
        if matches!(&result, StoreResult::Saved { key } if key == POSITIONS) {
            self.positions.saved(context, result);
            return;
        }
        if let StoreResult::Loaded { key, value } = &result {
            if key == STATE {
                if let Some(value) = value {
                    self.restore(value);
                }
            } else if key == TURN {
                self.landscape = value.as_deref() == Some(b"landscape".as_slice());
            } else if key == REPEAT_SHOWN {
                self.repeats = value.as_deref().map(|shown| shown == b"on");
            } else if let Some(collection) = Collection::ALL
                .into_iter()
                .find(|collection| key == collection.key())
            {
                if let Some(value) = value {
                    let _ignored = self.read_library(value, collection);
                }
                self.loaded[collection.index()] = true;
            }
        }

        let loading_progress = self
            .loading
            .as_mut()
            .map(|loading| loading.advance(context, &result));
        if let Some(progress) = loading_progress {
            match progress {
                ShelfProgress::Done => {
                    let Some(loading) = self.loading.take() else {
                        self.show(context);
                        return;
                    };
                    let file = loading.name().to_owned();
                    let bytes = loading.take();
                    self.show_text(context, &file, &bytes);
                }
                ShelfProgress::Failed(_) => {
                    self.loading = None;
                    self.reading = None;
                    self.notice = Some((BannerLevel::Error, PATTERN_GONE.to_owned()));
                    context.shelf().list();
                }
                ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => {}
            }
        }

        if let Some((_, download)) = &mut self.chart {
            match download.advance(context, &result) {
                ShelfProgress::Done => {
                    let Some((name, download)) = self.chart.take() else {
                        self.show(context);
                        return;
                    };
                    self.book.provide_picture(&name, download.take());
                    self.load_next_chart(context);
                }
                // A chart that never made it across keeps its caption rather
                // than holding the page up.
                ShelfProgress::Failed(_) => {
                    self.chart = None;
                    self.load_next_chart(context);
                }
                ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => {}
            }
        }
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.route == Route::Reading {
            if self.act_on_pdf(context, action) {
                self.show(context);
                return;
            }
            if let Some(outcome) = self.book.act(context, action) {
                if matches!(outcome, Outcome::Close) {
                    self.close_pattern(context);
                    self.route = Route::Project;
                }
                self.show(context);
                return;
            }
        }
        // Any tap with the menu open puts it away; Back, the tap beside it,
        // does nothing else.
        let menu_was_open = std::mem::take(&mut self.menu_open);
        if action == ActionId::BACK && menu_was_open {
            self.show(context);
            return;
        }
        if action == action_id("more") {
            self.menu_open = !menu_was_open;
        } else if self.counter_choice(context, action) {
            // The section or the repeat length, asked and answered.
        } else if self.pattern_choice(context, action) {
            // A pattern to read, or the way to one.
        } else if action == ActionId::BACK {
            if self.route == Route::Reading {
                self.close_pattern(context);
            }
            self.route = match self.route {
                Route::Pattern => Route::Library,
                Route::Add => Route::Patterns,
                _ => Route::Project,
            };
            self.notice = None;
        } else if action == action_id("list-next") {
            self.turn_list(context, true);
        } else if action == action_id("list-previous") {
            self.turn_list(context, false);
        } else if action == action_id("plus") {
            self.increment(context);
        } else if action == action_id("undo") {
            self.undo(context);
        } else if action == action_id("projects") {
            self.route = Route::Projects;
        } else if action == action_id("check-patterns") {
            let there = self.shelved.iter().map(|pattern| pattern.file.clone());
            self.checking = Some(there.collect());
            self.refresh_shelf(context);
        } else if action == action_id("library") {
            self.route = Route::Library;
        } else if action == action_id("sync") {
            self.sync(context);
        } else if action == action_id("library-tab") {
            self.collection = Collection::Library;
        } else if action == action_id("queue-tab") {
            self.collection = Collection::Queue;
        } else if action == action_id("favorites-tab") {
            self.collection = Collection::Favorites;
        } else if action == action_id("follow") {
            if let Some(pattern) = self.selected.clone() {
                self.current = self.project_for(&pattern.title);
            }
            self.route = Route::Project;
            context.device().keep_awake(Duration::from_secs(14_400));
            self.save(context);
        } else if action == action_id("restart-section") {
            self.restart_section(context);
        } else if let Some(index) =
            (0..self.projects.len()).find(|index| action == action_id(&format!("project-{index}")))
        {
            self.current = index;
            self.route = Route::Project;
            self.notice = None;
            self.save(context);
        } else if let Some(index) = (0..self.libraries[self.collection.index()].len())
            .find(|index| action == action_id(&format!("pattern-{index}")))
        {
            self.selected = Some(self.libraries[self.collection.index()][index].clone());
            self.route = Route::Pattern;
            self.notice = None;
            self.save(context);
        }
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.route == Route::Reading {
            let action = if forward {
                kobo_read::action::FORWARD
            } else {
                kobo_read::action::BACK
            };
            if !self.act_on_pdf(context, action_id(action)) {
                let _ = self.book.act(context, action_id(action));
            }
            self.show(context);
            return;
        }
        if matches!(
            self.route,
            Route::Projects | Route::Library | Route::Patterns
        ) {
            self.turn_list(context, forward);
            self.show(context);
        } else if self.route == Route::Sections {
            self.turn_sections(context, forward);
            self.show(context);
        }
    }

    fn on_held(&mut self, context: &mut Context, orientation: Option<kobo_sdk::Orientation>) {
        if self
            .pdf
            .as_mut()
            .is_some_and(|pdf| pdf.held(context, orientation))
        {
            self.keep_position(context);
            self.show(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let page = self
            .pdf
            .as_mut()
            .and_then(|pdf| pdf.woke(context, task, &outcome));
        if let Some(changed) = page {
            // A page read ahead of time changes nothing on the panel.
            if changed {
                self.keep_position(context);
                self.show(context);
            }
            return;
        }
        if self.book.woke(context, task, &outcome) != Step::Elsewhere {
            self.show(context);
            return;
        }
        let Some((_, collection)) = self.task.take_if(|(known, _)| *known == task) else {
            return;
        };
        if self.owner.is_none() {
            if let TaskOutcome::Completed(bytes) = &outcome {
                self.owner = owner_in(bytes);
                if self.owner.is_some() {
                    self.fetch_collection(context, collection);
                    self.show(context);
                    return;
                }
            }
        }
        if matches!(outcome, TaskOutcome::Failed(_)) {
            // The key may have been changed for somebody else's since.
            self.owner = None;
        }
        // An older Cobalt holds the key to addresses Ravelry never had.
        if outcome == TaskOutcome::Failed(kobo_sdk::TaskError::Denied) {
            self.sync_problem = None;
            self.notice = Some((
                BannerLevel::Error,
                "Ravelry needs a newer Cobalt. Update Cobalt, then sync again.".to_owned(),
            ));
            self.show(context);
            return;
        }
        // A failed sync is told in Ravelry's terms: a refused or missing key
        // is an error whose fix is the computer command, and a server that
        // did not answer offers Try again on the banner that says so.
        self.sync_problem = RAVELRY
            .problem(&outcome)
            .map(|problem| (collection, problem));
        self.notice = match outcome {
            _ if self.sync_problem.is_some() => None,
            TaskOutcome::Completed(bytes) if self.read_library(&bytes, collection) => {
                context.store().save(collection.key(), bytes);
                None
            }
            TaskOutcome::Completed(_) => Some((
                BannerLevel::Error,
                format!(
                    "Ravelry returned a {} this version cannot read.",
                    collection.title().to_lowercase()
                ),
            )),
            TaskOutcome::Cancelled => Some((
                BannerLevel::Info,
                "The library sync was cancelled.".to_owned(),
            )),
            TaskOutcome::Failed(_) => None,
        };
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("needles", Needles::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("needles: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        hex, parse_pattern, pattern_from, Collection, Counter, Needles, Route, PATTERN_GONE,
        PATTERN_UNREADABLE, SECTIONS,
    };
    use kobo_sdk::{
        action_id, ActionId, AppRunner, BannerLevel, Command, Context, KoboApp, StoreResult, Task,
        TaskError, TaskOutcome,
    };
    use kobo_ui::{Chrome, DisplayMetrics, Orientation, TextScale, CLARA_BW_METRICS};

    /// A 300 ppi Clara at `text_scale`, held `orientation`.
    fn clara(text_scale: TextScale, orientation: Orientation) -> DisplayMetrics {
        DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        }
        .oriented(orientation)
    }

    const HELD: [Orientation; 2] = [Orientation::Portrait, Orientation::Landscape];

    #[test]
    fn counter_repeats_undoes_and_keeps_section_totals() {
        let mut app = Needles {
            projects: vec![super::Project {
                name: "Row counter".to_owned(),
                sections: SECTIONS
                    .iter()
                    .map(|section| (*section).to_owned())
                    .collect(),
                section: 0,
                counters: vec![
                    Counter {
                        row: 11,
                        repeat: 11,
                        repeat_total: 12,
                    },
                    Counter {
                        repeat_total: 8,
                        ..Counter::default()
                    },
                    Counter {
                        repeat_total: 4,
                        ..Counter::default()
                    },
                ],
            }],
            ..Needles::default()
        };
        let mut context = Context::default();
        app.increment(&mut context);
        assert_eq!((app.counter().row, app.counter().repeat), (12, 12));
        app.increment(&mut context);
        assert_eq!(app.counter().repeat, 1);
        app.undo(&mut context);
        assert_eq!((app.counter().row, app.counter().repeat), (12, 12));
        app.projects[0].section = 1;
        app.increment(&mut context);
        assert_eq!((app.counter().row, app.counter().repeat), (1, 1));
        assert_eq!(app.projects[0].counters[0].row, 12);
    }

    #[test]
    fn state_round_trips_projects_and_all_sections() {
        let mut app = Needles::default();
        app.projects[0].counters[0].row = 42;
        app.projects[0].section = 1;
        app.projects.push(super::Project::new("Warm sweater"));
        app.projects[1].counters[2] = Counter {
            row: 7,
            repeat: 7,
            repeat_total: 8,
        };
        app.current = 1;
        let mut context = Context::default();
        app.save(&mut context);
        let saved = context
            .commands()
            .iter()
            .find_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                    if key == super::STATE =>
                {
                    Some(value.clone())
                }
                _ => None,
            })
            .expect("saved state");
        let mut restored = Needles::default();
        restored.on_store(
            &mut Context::default(),
            StoreResult::Loaded {
                key: super::STATE.to_owned(),
                value: Some(saved),
            },
        );
        assert_eq!(restored.current, 1);
        assert_eq!(restored.projects.len(), 2);
        assert_eq!(restored.projects[0].section, 1);
        assert_eq!(restored.projects[0].counters[0].row, 42);
        assert_eq!(restored.projects[1].name, "Warm sweater");
        assert_eq!(restored.projects[1].counters[2].repeat_total, 8);
    }

    #[test]
    fn state_round_trips_imported_sections() {
        let mut app = Needles::default();
        app.projects[0].adopt_sections(
            ["Cuff", "Leg", "Heel", "Foot"]
                .iter()
                .map(|section| (*section).to_owned())
                .collect(),
        );
        app.projects[0].counters[1].row = 30;
        app.projects[0].section = 1;
        let mut context = Context::default();
        app.save(&mut context);
        let saved = context
            .commands()
            .iter()
            .find_map(|command| match command {
                kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                    if key == super::STATE =>
                {
                    Some(value.clone())
                }
                _ => None,
            })
            .expect("saved state");
        let mut restored = Needles::default();
        restored.on_store(
            &mut Context::default(),
            StoreResult::Loaded {
                key: super::STATE.to_owned(),
                value: Some(saved),
            },
        );
        assert_eq!(
            restored.projects[0].sections,
            ["Cuff", "Leg", "Heel", "Foot"]
        );
        assert_eq!(restored.projects[0].section, 1);
        assert_eq!(restored.projects[0].counters[1].row, 30);
    }

    #[test]
    fn the_projects_version_of_the_state_keeps_the_everyday_sections() {
        // As saved before imported sections: hex of the name, the section,
        // then its three counters.
        let legacy = format!("2\n0\n{}\t1\t42,0,12|7,7,8|0,0,4", hex("Warm sweater"));
        let mut restored = Needles::default();
        restored.on_store(
            &mut Context::default(),
            StoreResult::Loaded {
                key: super::STATE.to_owned(),
                value: Some(legacy.into()),
            },
        );
        assert_eq!(restored.projects.len(), 1);
        assert_eq!(restored.projects[0].name, "Warm sweater");
        assert_eq!(restored.projects[0].section, 1);
        assert_eq!(restored.projects[0].sections, SECTIONS);
        assert_eq!(restored.projects[0].counters[0].row, 42);
    }

    #[test]
    fn an_imported_patterns_sections_become_the_projects() {
        let markdown = b"# Winter socks\n\nCast on.\n\n## Cuff\n\nWork 12 rows.\n\n## Leg\n\n## Heel\n\n## Foot\n";
        let (title, sections) = parse_pattern(markdown);
        assert_eq!(title.as_deref(), Some("Winter socks"));
        assert_eq!(sections, ["Cuff", "Leg", "Heel", "Foot"]);

        let mut project = super::Project::new("Winter socks");
        project.counters[0].row = 14;
        project.adopt_sections(sections.clone());
        // None of the everyday names survive, so every section starts fresh.
        assert_eq!(project.sections, ["Cuff", "Leg", "Heel", "Foot"]);
        assert_eq!(project.counters[0].row, 0);
        // Reading the same pattern again keeps the counts it already has.
        project.counters[1].row = 30;
        project.adopt_sections(sections);
        assert_eq!(project.counters[1].row, 30);
    }

    #[test]
    fn a_new_project_starts_on_its_patterns_first_section_even_when_it_shares_a_placeholder_name() {
        let sections: Vec<String> = ["Garter tab", "Body", "Sleeve", "Finishing"]
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        let mut fresh = super::Project::new("Lace shawl");
        fresh.adopt_sections(sections.clone());
        assert_eq!(fresh.section, 0);

        // Rows already counted in Body keep the knitter on Body.
        let mut counted = super::Project::new("Row counter");
        counted.counters[0].row = 14;
        counted.adopt_sections(sections);
        assert_eq!(counted.sections[counted.section], "Body");
        assert_eq!(counted.counters[counted.section].row, 14);
    }

    #[test]
    fn a_flat_pattern_counts_by_its_headings_past_the_title() {
        let (title, sections) = parse_pattern(b"# Dishcloth\n\n# Body\n\n# Edging\n");
        assert_eq!(title.as_deref(), Some("Dishcloth"));
        assert_eq!(sections, ["Body", "Edging"]);
        // A title alone is not a section list.
        assert_eq!(
            parse_pattern(b"# Just a title\n\nPlain rows.\n").1,
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_patterns_charts_come_off_the_shelf_by_name() {
        let mut app = Needles::default();
        let mut context = Context::default();
        let document = kobo_doc::markdown::parse(
            "# Winter socks\n\n![Main chart](chart-main.png)\n\n![Web chart](https://shared.example/chart.png)\n",
        );
        app.book
            .open(&mut context, document, kobo_read::Memory::default());
        app.charts = app.book.missing_pictures().into_iter().collect();
        app.load_next_chart(&mut context);
        // The shelf-named chart starts its transfer; the web address waits
        // its turn.
        let Some((name, _)) = &app.chart else {
            panic!("the named chart is being read");
        };
        assert_eq!(name, "chart-main.png");
        // When it lands, the web address has no bytes on the shelf: it is
        // passed over and keeps its caption, and the queue drains.
        let bytes = b"not really a png".to_vec();
        let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        app.on_store(
            &mut context,
            StoreResult::ShelfRead {
                name: "chart-main.png".to_owned(),
                offset: 0,
                bytes,
                size,
            },
        );
        assert!(app.chart.is_none());
        assert!(app.charts.is_empty());
    }

    #[test]
    fn every_pushed_pattern_is_listed_by_its_title_in_push_order() {
        let mut app = Needles::default();
        let mut context = Context::default();
        app.read_index(b"pattern-winter-socks.md\tWinter Socks\npattern-lace.md\tLace Shawl\n");
        app.on_store(
            &mut context,
            StoreResult::Shelf(vec![
                ("chart-main.png".to_owned(), 3),
                ("pattern-lace.md".to_owned(), 10),
                ("pattern-new-hat.md".to_owned(), 9),
                ("pattern-winter-socks.md".to_owned(), 10),
                ("pattern.md".to_owned(), 5),
            ]),
        );
        let titles = app
            .shelved
            .iter()
            .map(|pattern| pattern.title.as_str())
            .collect::<Vec<_>>();
        assert_eq!(titles, ["Winter Socks", "Lace Shawl", "New hat", "Pattern"]);
        app.on_action(&mut context, action_id("read"));
        assert_eq!(app.route, Route::Patterns);
    }

    fn deliver(app: &mut Needles, context: &mut Context, file: &str, bytes: &[u8]) {
        app.open_pattern(context, file.to_owned());
        let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        app.on_store(
            context,
            StoreResult::ShelfRead {
                name: file.to_owned(),
                offset: 0,
                bytes: bytes.to_vec(),
                size,
            },
        );
    }

    #[test]
    fn a_pattern_reopens_at_the_page_it_was_left_on() {
        let mut app = Needles::default();
        let mut context = Context::default();
        app.positions.load(StoreResult::Loaded {
            key: super::POSITIONS.to_owned(),
            value: None,
        });
        let mut long = String::from("# Long cardigan\n\n");
        for row in 1..=400 {
            long.push_str(&format!(
                "Row {row}: knit to the marker, slip it, purl two together.\n\n"
            ));
        }
        deliver(
            &mut app,
            &mut context,
            "pattern-long-cardigan.md",
            long.as_bytes(),
        );
        assert_eq!(app.route, Route::Reading);
        let start = app.book.memory().cloned();
        for _ in 0..3 {
            app.on_page_turn(&mut context, true);
        }
        let left = app.book.memory().cloned();
        assert_ne!(left, start);
        app.keep_position(&mut context);
        app.book.close(&mut context);
        app.route = Route::Project;
        deliver(
            &mut app,
            &mut context,
            "pattern-long-cardigan.md",
            long.as_bytes(),
        );
        assert_eq!(app.book.memory().cloned(), left);
    }

    #[test]
    fn starting_a_section_again_clears_its_count_and_undo_brings_it_back() {
        let mut app = Needles::default();
        let mut context = Context::default();
        for _ in 0..42 {
            app.increment(&mut context);
        }
        app.on_action(&mut context, action_id("restart-section"));
        assert_eq!(app.counter().row, 0);
        assert!(app
            .notice
            .as_ref()
            .is_some_and(|(level, notice)| *level == BannerLevel::Info
                && notice.contains("Undo brings back row 42")));
        app.on_action(&mut context, action_id("undo"));
        assert_eq!(app.counter().row, 42);
        app.on_action(&mut context, action_id("restart-section"));
        app.on_action(&mut context, action_id("plus"));
        app.on_action(&mut context, action_id("undo"));
        assert_eq!(app.counter().row, 0);
    }

    #[test]
    fn the_first_version_of_the_state_becomes_one_project() {
        // As saved before projects: section, hex of the followed pattern,
        // then the three counters.
        let legacy = format!("1\n1\n{}\n42,0,12|7,7,8|0,0,4", hex("Warm sweater"));
        let mut restored = Needles::default();
        restored.on_store(
            &mut Context::default(),
            StoreResult::Loaded {
                key: super::STATE.to_owned(),
                value: Some(legacy.into()),
            },
        );
        assert_eq!(restored.projects.len(), 1);
        assert_eq!(restored.projects[0].name, "Warm sweater");
        assert_eq!(restored.projects[0].section, 1);
        assert_eq!(restored.projects[0].counters[0].row, 42);
        assert_eq!(restored.projects[0].counters[1].repeat_total, 8);
    }

    #[test]
    fn following_a_pattern_twice_keeps_one_project_and_its_count() {
        let mut app = Needles::default();
        let mut context = Context::default();
        app.selected = Some(super::Pattern {
            title: "Warm sweater".to_owned(),
            detail: "Ravelry pattern".to_owned(),
        });
        app.on_action(&mut context, action_id("follow"));
        assert_eq!(app.current, 1);
        for _ in 0..5 {
            app.on_action(&mut context, action_id("plus"));
        }
        // Following it again from the library rejoins the same project.
        app.on_action(&mut context, action_id("follow"));
        assert_eq!(app.projects.len(), 2);
        assert_eq!(app.counter().row, 5);
        // And the plain counter is still where it was.
        app.on_action(&mut context, action_id("projects"));
        app.on_action(&mut context, action_id("project-0"));
        assert_eq!(app.current, 0);
        assert_eq!(app.counter().row, 0);
    }

    /// Each collection as Ravelry's documentation writes it, with a shape of
    /// its own: a volume, a place in the queue, and a favorite around the
    /// pattern it is for.
    #[test]
    fn each_collection_is_read_the_way_ravelry_writes_it() {
        let read = |collection: Collection, answer: &str| {
            let mut app = Needles::default();
            assert!(app.read_library(answer.as_bytes(), collection), "{answer}");
            app.libraries[collection.index()]
                .iter()
                .map(|pattern| (pattern.title.clone(), pattern.detail.clone()))
                .collect::<Vec<_>>()
        };
        let pair = |title: &str, detail: &str| (title.to_owned(), detail.to_owned());
        assert_eq!(
            read(
                Collection::Library,
                r#"{"paginator":{"results":2},"volumes":[
                {"id":1,"title":"Harbour Shawl","author_name":"Ada Reed","pattern_id":7},
                {"id":2,"title":"Winter Mitts","author_name":null}]}"#
            ),
            [
                pair("Harbour Shawl", "Ada Reed"),
                pair("Winter Mitts", "Ravelry pattern")
            ]
        );
        assert_eq!(
            read(
                Collection::Queue,
                r#"{"queued_projects":[{"name":null,"pattern_name":"Plain Socks",
                "pattern_author_name":"Ben Dale","short_pattern_name":"Socks"}]}"#
            ),
            [pair("Plain Socks", "Ben Dale")]
        );
        assert_eq!(
            read(
                Collection::Queue,
                r#"{"queued_projects":[{"pattern_name":" ","name":"My sweater",
                "author_name":"","designer":{"name":"Ada Reed"}}]}"#
            ),
            [pair("My sweater", "Ada Reed")]
        );
        assert_eq!(
            read(
                Collection::Favorites,
                r#"{"favorites":[{"type":"pattern","comment":"","favorited":
                {"name":"Cable Hat","designer":{"id":3,"name":"Cleo Marsh"}}}]}"#
            ),
            [pair("Cable Hat", "Cleo Marsh")]
        );
    }

    /// Ravelry files a collection under its owner's name, which only the
    /// first answer gives.
    #[test]
    fn a_sync_asks_whose_key_it_is_once_and_then_for_the_collection() {
        let asked = |commands: &[Command]| {
            commands.iter().find_map(|command| match command {
                Command::Spawn {
                    task,
                    work: Task::Fetch { url, .. },
                    ..
                } => Some((*task, url.clone())),
                _ => None,
            })
        };
        let mut runner = AppRunner::new(Needles::default());
        runner.action(action_id("library"));
        let (task, url) = asked(&runner.action(action_id("sync"))).expect("a question");
        assert_eq!(url, "https://api.ravelry.com/current_user.json");
        let answer = br#"{"user":{"id":4,"username":"quiet-knitter"}}"#.to_vec();
        let (task, url) =
            asked(&runner.task_outcome(task, TaskOutcome::Completed(answer))).expect("the list");
        assert_eq!(
            url,
            "https://api.ravelry.com/people/quiet-knitter/library/search.json?page=1&page_size=60"
        );
        runner.task_outcome(task, TaskOutcome::Completed(br#"{"volumes":[]}"#.to_vec()));
        assert!(runner.app().synced[0]);
        runner.action(action_id("favorites-tab"));
        let (task, url) = asked(&runner.action(action_id("sync"))).expect("the favorites");
        assert!(
            url.contains("/quiet-knitter/favorites/list.json?types=pattern"),
            "{url}"
        );
        // The key may since be somebody else's, so a refusal forgets the name.
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
        let (_, url) = asked(&runner.action(action_id("sync"))).expect("a question");
        assert_eq!(url, "https://api.ravelry.com/current_user.json");
    }

    #[test]
    fn a_name_that_could_not_be_part_of_an_address_is_not_used() {
        for name in ["", "a/b", "me?x=1", "..", "a b"] {
            let answer = format!(r#"{{"user":{{"username":"{name}"}}}}"#);
            assert_eq!(super::owner_in(answer.as_bytes()), None, "{name}");
        }
    }

    #[test]
    fn ravelry_collections_are_bounded_and_parse_nested_queue_patterns() {
        let response = kobo_json::parse(
            r#"{"queued_projects":[{"pattern":{"name":"Clouds"}},{"pattern":{"name":"Moss"}}]}"#,
        )
        .expect("json");
        let patterns = response
            .get(Collection::Queue.result_key())
            .and_then(kobo_json::Value::as_array)
            .expect("queue");
        assert_eq!(patterns.iter().filter_map(pattern_from).count(), 2);
        assert_eq!(hex("Warm sweater"), "5761726d2073776561746572");
        assert_eq!(SECTIONS, ["Body", "Sleeve", "Finishing"]);
    }

    /// A notice over the counter used to push Undo and +1 row off the panel
    /// at the larger text sizes: restarting a section, the one place Undo
    /// matters most, was refused by the reader at the largest size. Held
    /// sideways the stacked counter was taller than a Clara at every size,
    /// the default included, until the count stood beside its controls.
    #[test]
    fn the_counter_keeps_its_count_and_controls_under_any_notice_at_every_text_size_held_either_way(
    ) {
        let notices = [
            None,
            Some((
                BannerLevel::Info,
                "Leg starts again at row 0. Undo brings back row 24.",
            )),
            Some((BannerLevel::Error, PATTERN_GONE)),
            Some((BannerLevel::Error, PATTERN_UNREADABLE)),
        ];
        for text_scale in TextScale::STEPS {
            for orientation in HELD {
                // The runtime always reports the upright panel; the counter
                // turns because the owner asked it to.
                let metrics = clara(text_scale, orientation);
                let runner = AppRunner::with_metrics(
                    Needles::default(),
                    clara(text_scale, Orientation::Portrait),
                );
                for (notice, row) in notices.into_iter().flat_map(|n| [(n, 0), (n, 1348)]) {
                    let at = format!("{text_scale:?} {orientation:?} {row} {notice:?}");
                    let mut app = Needles {
                        notice: notice.map(|(level, words)| (level, words.to_owned())),
                        landscape: orientation == Orientation::Landscape,
                        ..Needles::default()
                    };
                    app.counter_mut().row = row;
                    app.show(&mut runner.context());
                    let screen = app.screen(&runner.context());
                    let chrome = Chrome::measuring(true);
                    let issues = screen.diagnostics(&metrics, &chrome).issues;
                    assert!(issues.is_empty(), "{at}: {issues:?}");
                    let layout = screen.layout_with(&metrics, &chrome);
                    for action in ["undo", "plus", "read", "more"] {
                        assert!(
                            layout.rect_of_action(action_id(action)).is_some(),
                            "{at}: {action}"
                        );
                    }
                    let drawn = format!("{screen:?}");
                    assert!(
                        drawn.contains("Picture {") || drawn.contains(&format!("Row {row}")),
                        "{at}: the count is gone"
                    );
                    match notice {
                        Some((_, words)) => assert!(drawn.contains(words), "{at}"),
                        None => assert!(drawn.contains("Picture {"), "{at}: not drawn large"),
                    }
                }
            }
        }
    }

    /// Changing section used to step to the next one, so reaching the
    /// eleventh of twelve was ten full-panel refreshes, and an overshoot
    /// went all the way round. It opens the sections instead, the one being
    /// knitted marked, and one tap picks any of them with its count kept.
    #[test]
    fn change_section_opens_the_sections_with_the_one_being_knitted_marked() {
        let mut app = Needles::default();
        app.projects[0].adopt_sections((1..=12).map(|n| format!("Part {n}")).collect());
        app.projects[0].counters[10].row = 30;
        let mut runner = AppRunner::new(app);
        runner.action(action_id("section"));
        assert_eq!(runner.app().route, Route::Sections);
        assert_eq!(runner.app().projects[0].section, 0, "opening changed it");
        let screen = runner.app().screen(&runner.context());
        let (count, selected) = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_sdk::Node::Options {
                    options, selected, ..
                } => Some((options.len(), *selected)),
                _ => None,
            })
            .expect("the sections as an option list");
        assert_eq!((count, selected), (12, Some(0)));
        assert!(format!("{screen:?}").contains("Row 30"));
        runner.action(action_id("section-10"));
        assert_eq!(runner.app().route, Route::Project);
        assert_eq!(runner.app().projects[0].section, 10);
        assert_eq!(runner.app().counter().row, 30);
        runner.action(action_id("section"));
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().route, Route::Project);
        assert_eq!(runner.app().projects[0].section, 10, "Back changed it");
    }

    /// Repeat length used to cycle 4, 8, 12, 16: from row 10 of a 12-row
    /// repeat two taps went to 16 and then 4, and the place was lost with
    /// no Undo for it. Now the lengths are a choice and one tap sets one.
    #[test]
    fn a_repeat_length_is_chosen_in_one_tap_and_the_place_in_the_repeat_is_kept() {
        let mut app = Needles::default();
        app.projects[0].counters[0] = Counter {
            row: 22,
            repeat: 10,
            repeat_total: 12,
        };
        let mut runner = AppRunner::new(app);
        runner.action(action_id("repeat-total"));
        assert_eq!(runner.app().route, Route::RepeatLength);
        assert_eq!(
            runner.app().counter().repeat_total,
            12,
            "opening changed it"
        );
        let screen = runner.app().screen(&runner.context());
        let (count, selected) = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_sdk::Node::Choice {
                    options, selected, ..
                } => Some((options.len(), *selected)),
                _ => None,
            })
            .expect("the lengths as a choice");
        // No repeat, and then the four lengths. A counter carries twelve
        // whether or not anybody asked for it.
        assert_eq!((count, selected), (5, Some(0)));
        runner.action(action_id("repeat-16"));
        assert_eq!(runner.app().route, Route::Project);
        assert_eq!(
            *runner.app().counter(),
            Counter {
                row: 22,
                repeat: 10,
                repeat_total: 16,
            }
        );
        // Shorter than the row reached: the new repeat's last row.
        runner.action(action_id("repeat-total"));
        runner.action(action_id("repeat-8"));
        assert_eq!(runner.app().counter().repeat, 8);
        assert_eq!(runner.app().counter().row, 22);
        let said =
            |runner: &AppRunner<Needles>| format!("{:?}", runner.app().screen(&runner.context()));
        assert!(said(&runner).contains("repeat row 8 of 8"));
        runner.action(action_id("repeat-total"));
        runner.action(action_id("repeat-none"));
        assert!(!said(&runner).contains("repeat row"));
        assert_eq!(runner.app().counter().row, 22, "the count is not touched");
    }

    /// Twelve sections, the most a pattern brings, are all reachable from
    /// the page that opens on the section being knitted, and the four
    /// lengths are on one screen, at every size held either way.
    #[test]
    fn every_section_and_repeat_length_is_reachable_at_every_text_size_held_either_way() {
        for text_scale in TextScale::STEPS {
            for orientation in HELD {
                let metrics = clara(text_scale, orientation);
                let at = format!("{text_scale:?} {orientation:?}");
                let mut app = Needles::default();
                app.projects[0].adopt_sections(
                    (1..=12)
                        .map(|n| format!("Section {n}: the yoke and its short rows"))
                        .collect(),
                );
                app.projects[0].section = 11;
                app.landscape = orientation == Orientation::Landscape;
                let mut runner =
                    AppRunner::with_metrics(app, clara(text_scale, Orientation::Portrait));
                runner.action(action_id("section"));
                let mut reached = std::collections::BTreeSet::new();
                for turn in 0..12 {
                    let screen = runner.app().screen(&runner.context());
                    let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        diagnostics.issues.is_empty(),
                        "{at}: {:?}",
                        diagnostics.issues
                    );
                    if turn == 0 {
                        assert!(
                            diagnostics
                                .layout
                                .rect_of_action(action_id("section-11"))
                                .is_some(),
                            "{at}: the page opened without the section being knitted"
                        );
                    }
                    for index in 0..12 {
                        if diagnostics
                            .layout
                            .rect_of_action(action_id(&format!("section-{index}")))
                            .is_some()
                        {
                            reached.insert(index);
                        }
                    }
                    if runner.app().sections_page == 0 {
                        break;
                    }
                    runner.action(action_id("sections-previous"));
                }
                assert_eq!(reached, (0..12).collect(), "{at}");
                runner.action(ActionId::BACK);
                runner.action(action_id("repeat-total"));
                let screen = runner.app().screen(&runner.context());
                let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{at}: {:?}",
                    diagnostics.issues
                );
                for rows in super::REPEATS {
                    assert!(
                        diagnostics
                            .layout
                            .rect_of_action(action_id(&format!("repeat-{rows}")))
                            .is_some(),
                        "{at}: {rows}"
                    );
                }
            }
        }
    }

    /// The pattern screen's banner was added after its buttons, so a
    /// failure landed under them. It leads, as on every other screen, and
    /// the screen keeps both buttons at every size held either way.
    #[test]
    fn the_pattern_screen_leads_with_its_banner_at_every_text_size_held_either_way() {
        for text_scale in TextScale::STEPS {
            for orientation in HELD {
                let metrics = clara(text_scale, orientation);
                let at = format!("{text_scale:?} {orientation:?}");
                let runner = AppRunner::with_metrics(Needles::default(), metrics);
                let app = Needles {
                    route: Route::Pattern,
                    selected: Some(super::Pattern {
                        title: "Warm sweater with a folded collar".to_owned(),
                        detail: "Ravelry pattern".to_owned(),
                    }),
                    notice: Some((BannerLevel::Error, PATTERN_GONE.to_owned())),
                    ..Needles::default()
                };
                let screen = app.screen(&runner.context());
                let first = |wanted: fn(&kobo_sdk::Node) -> bool| {
                    screen.nodes.iter().position(wanted).expect("drawn")
                };
                let banner = first(|node| matches!(node, kobo_sdk::Node::Banner { .. }));
                let heading = first(|node| matches!(node, kobo_sdk::Node::Heading { .. }));
                assert!(banner < heading, "{at}: the banner is under the pattern");
                let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{at}: {:?}",
                    diagnostics.issues
                );
                for action in ["follow", "read"] {
                    assert!(
                        diagnostics
                            .layout
                            .rect_of_action(action_id(action))
                            .is_some(),
                        "{at}: {action}"
                    );
                }
            }
        }
    }

    /// A pattern is sent from the window on the computer, so the reader says
    /// where to click and not what to type, with all three steps and the check
    /// on the panel at every text size and under a notice.
    #[test]
    fn adding_a_pattern_is_three_steps_with_the_check_at_the_foot_at_every_text_size() {
        for text_scale in TextScale::STEPS {
            let metrics = clara(text_scale, Orientation::Portrait);
            for notice in [
                None,
                Some((BannerLevel::Info, super::NOTHING_NEW.to_owned())),
            ] {
                let at = format!("{text_scale:?} {notice:?}");
                let mut runner = AppRunner::with_metrics(
                    Needles {
                        route: Route::Add,
                        notice,
                        ..Needles::default()
                    },
                    metrics,
                );
                let screen = runner.app().screen(&runner.context());
                let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{at}: {:?}",
                    diagnostics.issues
                );
                let drawn = format!("{screen:?}");
                for said in [
                    "Open Cobalt on your computer",
                    "Click Needles",
                    "Choose your pattern and send it",
                ] {
                    assert!(drawn.contains(said), "{at}: {said}");
                }
                assert!(!drawn.contains("kobo needles"), "{at}: a command to type");
                assert!(diagnostics
                    .layout
                    .rect_of_action(action_id("check-patterns"))
                    .is_some());
                let commands = runner.action(action_id("check-patterns"));
                assert!(
                    commands.iter().any(|command| matches!(
                        command,
                        kobo_sdk::Command::Store(kobo_sdk::StoreRequest::ShelfList)
                    )),
                    "{at}: the shelf was not read again"
                );
            }
        }
    }

    fn shelf(files: &[&str]) -> StoreResult {
        StoreResult::Shelf(files.iter().map(|file| ((*file).to_owned(), 10)).collect())
    }

    #[test]
    fn a_check_shows_the_pattern_that_arrived_or_says_that_none_has() {
        let mut runner = AppRunner::new(Needles::default());
        runner.start();
        runner.store_result(shelf(&[]));
        runner.action(action_id("read"));
        assert_eq!(runner.app().route, Route::Patterns);
        runner.action(action_id("add"));
        runner.action(action_id("check-patterns"));
        runner.store_result(shelf(&[]));
        assert_eq!(runner.app().route, Route::Add);
        assert_eq!(
            runner.app().notice,
            Some((BannerLevel::Info, super::NOTHING_NEW.to_owned()))
        );
        runner.action(action_id("check-patterns"));
        runner.store_result(shelf(&["pattern-cabled-mitts.pdf"]));
        assert_eq!(runner.app().route, Route::Patterns);
        assert_eq!(runner.app().notice, None);
        let drawn = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(drawn.contains("Cabled mitts") && drawn.contains("Your patterns"));
        // A pattern that arrives unasked for does not take the owner away
        // from the count.
        runner.action(ActionId::BACK);
        runner.store_result(shelf(&["pattern-cabled-mitts.pdf", "pattern-hat.md"]));
        assert_eq!(runner.app().route, Route::Project);
    }

    #[test]
    fn an_included_pattern_opens_in_one_tap_and_is_counted_by_its_own_sections() {
        let mut runner = AppRunner::new(Needles::default());
        runner.start();
        let first = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(first.contains("Choose a pattern"));
        assert!(first.contains("Three are included, or add your own"));
        assert!(!first.contains("Body"), "a section nobody chose: {first}");
        runner.action(action_id("read"));
        runner.action(action_id("included-2"));
        assert_eq!(runner.app().route, Route::Reading);
        assert_eq!(runner.app().reading_title(), "Plain socks");
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().route, Route::Project);
        let counting = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(counting.contains("Plain socks") && counting.contains("Cuff"));
        assert_eq!(runner.app().projects[1].sections.len(), 7);
        // The row over the count goes back to the pattern being knitted, not
        // to the list it was chosen from.
        runner.action(action_id("read"));
        assert_eq!(runner.app().route, Route::Reading);
    }

    /// The page of a PDF on the shelf that `commands` ask the runtime for.
    fn asked_for(
        commands: Vec<kobo_sdk::Command>,
    ) -> Option<(kobo_sdk::TaskId, String, bool, u32)> {
        commands.into_iter().find_map(|command| match command {
            kobo_sdk::Command::Spawn {
                task,
                work:
                    kobo_sdk::Task::PdfPage {
                        id, shelf, page, ..
                    },
            } => Some((task, id, shelf, page)),
            _ => None,
        })
    }

    /// One white dot, as page of three.
    fn drawn_page() -> kobo_sdk::TaskOutcome {
        let mut data: Vec<u8> = [3_u32, 1, 1, 1]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        data.push(255);
        kobo_sdk::TaskOutcome::Completed(data)
    }

    #[test]
    fn a_pdf_is_shown_as_its_own_pages_from_the_shelf_and_reopens_where_it_was_left() {
        let mut runner = AppRunner::new(Needles::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: super::POSITIONS.to_owned(),
            value: None,
        });
        runner.store_result(shelf(&["pattern-cabled-mitts.pdf"]));
        runner.action(action_id("patterns"));
        let (task, id, on_shelf, page) =
            asked_for(runner.action(action_id("shelved-0"))).expect("the first page");
        assert_eq!(
            (id.as_str(), on_shelf, page),
            ("pattern-cabled-mitts.pdf", true, 0)
        );
        let (ahead, .., next) = asked_for(runner.task_outcome(task, drawn_page())).expect("next");
        assert_eq!(next, 1);
        runner.task_outcome(ahead, drawn_page());
        runner.action(action_id(kobo_read::action::FORWARD));
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().route, Route::Project);
        assert!(runner.app().pdf.is_none());
        let counting = format!("{:?}", runner.app().screen(&runner.context()));
        assert!(counting.contains("Cabled mitts"), "{counting}");
        assert!(
            !counting.contains("Body"),
            "a PDF names no sections: {counting}"
        );
        // The second page is where it was left, so it is the first asked for.
        let (.., page) = asked_for(runner.action(action_id("read"))).expect("a page");
        assert_eq!(page, 1);
    }

    /// Sixty patterns of the owner's own and the three that came with Needles
    /// are all reachable, each page with room for the heading over its rows.
    #[test]
    fn every_pattern_is_reachable_at_every_text_size() {
        for text_scale in TextScale::STEPS {
            let metrics = clara(text_scale, Orientation::Portrait);
            let mut runner = AppRunner::with_metrics(Needles::default(), metrics);
            runner.start();
            let files: Vec<String> = (0..60)
                .map(|at| format!("pattern-a-cardigan-with-a-long-name-{at:02}.pdf"))
                .collect();
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            runner.store_result(shelf(&files));
            runner.action(action_id("patterns"));
            let mut reached = std::collections::BTreeSet::new();
            let pages = runner.app().patterns_screen(&runner.context()).1;
            for _ in 0..pages {
                let screen = runner.app().screen(&runner.context());
                let drawn = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    drawn.issues.is_empty(),
                    "{text_scale:?}: {:?}",
                    drawn.issues
                );
                let names = (0..60)
                    .map(|at| format!("shelved-{at}"))
                    .chain((0..3).map(|at| format!("included-{at}")));
                reached.extend(
                    names.filter(|name| drawn.layout.rect_of_action(action_id(name)).is_some()),
                );
                runner.action(action_id("list-next"));
            }
            assert_eq!(reached.len(), 63, "{text_scale:?}");
        }
    }

    /// The runtime keeps an app upright until it asks, so the counter's
    /// sideways shape is reached from More: Use landscape turns the counter,
    /// the choice is kept for the next start, and the lists the runtime
    /// pages upright are drawn upright. The menu fits over the counter
    /// either way up at every size.
    #[test]
    fn use_landscape_turns_the_counter_and_is_kept_for_the_next_start() {
        let turned = |commands: &[kobo_sdk::Command]| {
            commands.iter().rev().find_map(|command| match command {
                kobo_sdk::Command::SetOrientation(orientation) => Some(*orientation),
                _ => None,
            })
        };
        let menu = |runner: &AppRunner<Needles>| {
            runner
                .app()
                .screen(&runner.context())
                .overlay
                .map(|overlay| {
                    overlay
                        .nodes
                        .iter()
                        .filter_map(|node| match node {
                            kobo_sdk::Node::Button { label, .. } => Some(label.clone()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let mut runner = AppRunner::new(Needles::default());
        assert_eq!(turned(&runner.start()), Some(Orientation::Portrait));
        runner.action(action_id("more"));
        assert_eq!(
            menu(&runner),
            [
                "Patterns",
                "Sections",
                "Repeat length",
                "Start section again",
                "Ravelry library",
                "Use landscape"
            ]
        );
        let commands = runner.action(action_id("turn"));
        assert_eq!(turned(&commands), Some(Orientation::Landscape));
        assert!(commands.iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                if key == super::TURN && value.as_slice() == b"landscape"
        )));
        assert!(!runner.app().menu_open, "a choice from More closes it");
        runner.action(action_id("more"));
        assert_eq!(
            menu(&runner),
            [
                "Patterns",
                "Sections",
                "Repeat length",
                "Start section again",
                "Ravelry library",
                "Use portrait"
            ]
        );
        let commands = runner.action(ActionId::BACK);
        assert!(!runner.app().menu_open, "a tap beside More closes it");
        assert_eq!(runner.app().route, Route::Project, "and nothing else");
        assert_eq!(turned(&commands), None);
        // A list is paged upright, so it is drawn upright, and the counter
        // turns again on the way back.
        assert_eq!(
            turned(&runner.action(action_id("projects"))),
            Some(Orientation::Portrait)
        );
        assert_eq!(
            turned(&runner.action(ActionId::BACK)),
            Some(Orientation::Landscape)
        );
        // The next start asks for the way up the owner chose.
        let mut next = AppRunner::new(Needles::default());
        next.start();
        let commands = next.store_result(StoreResult::Loaded {
            key: super::TURN.to_owned(),
            value: Some(b"landscape".to_vec()),
        });
        assert_eq!(turned(&commands), Some(Orientation::Landscape));
        for text_scale in TextScale::STEPS {
            for orientation in HELD {
                let at = format!("{text_scale:?} {orientation:?}");
                let app = Needles {
                    menu_open: true,
                    landscape: orientation == Orientation::Landscape,
                    ..Needles::default()
                };
                let runner = AppRunner::with_metrics(
                    Needles::default(),
                    clara(text_scale, Orientation::Portrait),
                );
                let screen = app.screen(&runner.context());
                // The scrim under an open menu is a fifth tone, a warning
                // every app with a menu shares; nothing may be cut or lost.
                let errors = screen
                    .diagnostics(&clara(text_scale, orientation), &Chrome::measuring(true))
                    .issues
                    .into_iter()
                    .filter(|issue| issue.severity == kobo_sdk::DiagnosticSeverity::Error)
                    .collect::<Vec<_>>();
                assert!(errors.is_empty(), "{at}: {errors:?}");
            }
        }
    }

    /// Progress and nudges are news, and a pattern that cannot be opened is
    /// a failure the owner has to act on, so they no longer look alike.
    #[test]
    fn progress_and_nudges_are_info_and_a_pattern_that_cannot_open_is_an_error() {
        let mut app = Needles::default();
        let mut context = Context::default();
        app.undo(&mut context);
        assert_eq!(
            app.notice.as_ref().map(|(level, _)| *level),
            Some(BannerLevel::Info)
        );
        app.restart_section(&mut context);
        assert_eq!(
            app.notice.as_ref().map(|(level, _)| *level),
            Some(BannerLevel::Info)
        );
        app.open_pattern(&mut context, "pattern-gone.md".to_owned());
        assert_eq!(
            app.notice.as_ref().map(|(level, _)| *level),
            Some(BannerLevel::Info)
        );
        app.on_store(
            &mut context,
            StoreResult::Denied(kobo_sdk::StoreError::Missing),
        );
        assert_eq!(
            app.notice,
            Some((BannerLevel::Error, PATTERN_GONE.to_owned()))
        );
    }

    #[test]
    fn undo_sits_beside_the_increment_it_reverses() {
        let app = Needles::default();
        let layout = app
            .project(&Context::default())
            .layout_with(&CLARA_BW_METRICS, &Chrome::default());
        let plus = layout
            .rect_of_action(action_id("plus"))
            .expect("increment target");
        let undo = layout
            .rect_of_action(action_id("undo"))
            .expect("undo target");
        assert_eq!(
            plus.y, undo.y,
            "undo is not beside the increment: {plus:?} vs {undo:?}"
        );
    }

    #[test]
    fn a_collection_that_never_synced_is_not_called_empty_until_a_sync_says_so() {
        let mut app = Needles {
            loaded: [true; 3],
            ..Needles::default()
        };
        let drawn = format!("{:?}", app.library(&Context::default()).0);
        assert!(drawn.contains("Not synced yet"), "{drawn}");
        assert!(!drawn.contains("Nothing in your Ravelry"), "{drawn}");

        let empty = format!("{{\"{}\": []}}", Collection::Library.result_key());
        assert!(app.read_library(empty.as_bytes(), Collection::Library));
        let drawn = format!("{:?}", app.library(&Context::default()).0);
        assert!(drawn.contains("Nothing in your Ravelry library"), "{drawn}");
    }

    #[test]
    fn the_row_count_is_drawn_far_larger_than_any_text_and_changes_with_the_count() {
        let mut runner = AppRunner::with_metrics(Needles::default(), CLARA_BW_METRICS);
        let sent = |commands: &[kobo_sdk::Command]| {
            commands
                .iter()
                .any(|command| matches!(command, kobo_sdk::Command::PutPicture { .. }))
        };
        assert!(sent(&runner.start()));
        assert!(sent(&runner.action(action_id("plus"))));
        assert!(
            !sent(&runner.action(action_id("more"))),
            "the same count was drawn and sent again"
        );
        runner.action(ActionId::BACK);
        let picture = runner.app().drawn_count().expect("a drawn count");
        assert!(picture.source.1 >= 320, "{:?}", picture.source);
    }

    #[test]
    fn a_repeat_is_shown_only_once_its_length_has_been_chosen() {
        let mut runner = AppRunner::new(Needles::default());
        let drawn =
            |runner: &AppRunner<Needles>| format!("{:?}", runner.app().screen(&runner.context()));
        runner.action(action_id("plus"));
        assert!(!drawn(&runner).contains("repeat"), "{}", drawn(&runner));
        // One chosen before there was a record of it is still shown.
        runner.store_result(StoreResult::Loaded {
            key: super::STATE.to_owned(),
            value: Some(format!("3\n0\n{}\t0\t{}\t9,1,8", hex("Hat"), hex("Brim")).into()),
        });
        assert!(drawn(&runner).contains("Brim \u{b7} repeat row 1 of 8"));
        runner.store_result(StoreResult::Loaded {
            key: super::REPEAT_SHOWN.to_owned(),
            value: Some(b"off".to_vec()),
        });
        assert!(!drawn(&runner).contains("repeat row"));
    }

    #[test]
    fn counter_target_is_large_on_clara() {
        let app = Needles::default();
        let layout = app
            .project(&Context::default())
            .layout_with(&CLARA_BW_METRICS, &Chrome::default());
        let plus = layout
            .rect_of_action(action_id("plus"))
            .expect("counter target");
        assert!(plus.height >= CLARA_BW_METRICS.touch_target_minimum());
        let mut app = app;
        let mut context = Context::default();
        app.on_action(&mut context, action_id("library"));
        assert_eq!(app.route, Route::Library);
        assert!(app
            .project(&Context::default())
            .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
            .issues
            .is_empty());
    }
}

#[cfg(test)]
mod collection_tests;
