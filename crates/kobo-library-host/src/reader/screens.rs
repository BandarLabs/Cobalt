//! What each screen shows.
//!
//! An article is a page of a book, drawn by the book reader. Everything else
//! is a plain list with the same bar at its foot, so the way from one list to
//! another is always in the same place.

use super::article::{is_inside, Target};
use super::files::Source;
use super::library::Library;
use super::step::{MAX_FOUND, WINDOW};
use super::{row, tapped, App, Going, How, Run, Tab, View, Way, Wide};
use crate::pack::{Kind, Title};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Chrome, Context, Glyph, Position, RowLead, Screen,
    ScreenBuilder,
};
use kobo_ui::{drawable_in, DiagnosticSeverity, Face};

/// The most rows a list is measured and drawn with.
const MAX_ROWS: usize = 32;
/// How much of a description is shown.
const DESCRIPTION: usize = 220;

/// The first screen of a pack, for when there is nothing else to go back to.
pub(super) const fn home() -> View {
    View::Home {
        tab: Tab::Start,
        branch: None,
        page: 0,
    }
}

/// A row before it is drawn: its name, its words, a line under them and its
/// mark.
type Line = (String, String, String, Glyph);

/// Words from a file, without the letters no typeface here has.
fn shown(text: &str) -> String {
    let drawn = drawable_in(text, Face::Text);
    let drawn = drawn.trim();
    if drawn.is_empty() {
        "Untitled".to_owned()
    } else {
        drawn.to_owned()
    }
}

/// "12,345".
fn count(number: u32) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// "14 MB", as the file's size was on the computer.
fn size(bytes: u32) -> String {
    match bytes {
        0..=999_999 => format!("{} KB", (bytes / 1000).max(1)),
        _ => format!("{} MB", (bytes / 1_000_000).max(1)),
    }
}

fn small(number: usize) -> u16 {
    u16::try_from(number).unwrap_or(u16::MAX)
}

/// The first `most` letters of `text`, ending at a word.
pub(super) fn opening(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let cut: String = text.chars().take(most).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(cut, _)| cut);
    format!("{}\u{2026}", cut.trim_end_matches([',', ';', ':', '.']))
}

/// Whether a screen has room for everything on it.
fn fits(context: &Context, screen: &Screen) -> bool {
    let metrics = context.metrics();
    let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
    kobo_ui::with_text_scale(metrics.text_scale, || {
        !screen
            .diagnostics(&metrics, &chrome)
            .issues
            .iter()
            .any(|issue| issue.severity == DiagnosticSeverity::Error)
    })
}

/// How a list is cut into pages under `top`.
fn cut(context: &Context, lines: &[Line], bar: bool, top: &Screen) -> Vec<Vec<usize>> {
    let rows: Vec<(&str, &str)> = lines
        .iter()
        .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
        .collect();
    let mut pages = context.paginate_rows_under(&rows, bar, Position::AtTheFoot, top);
    if pages.is_empty() {
        pages.push(Vec::new());
    }
    // A page holds no more rows than a screen may have.
    let mut out = Vec::with_capacity(pages.len());
    for page in pages {
        if page.len() <= MAX_ROWS {
            out.push(page);
        } else {
            out.extend(page.chunks(MAX_ROWS).map(<[usize]>::to_vec));
        }
    }
    out
}

/// Draws one page of a list, and which page it is.
fn listed(
    screen: ScreenBuilder,
    lines: &[Line],
    pages: &[Vec<usize>],
    page: usize,
) -> ScreenBuilder {
    let page = page.min(pages.len().saturating_sub(1));
    let rows = pages
        .get(page)
        .into_iter()
        .flatten()
        .filter_map(|at| lines.get(*at))
        .map(|(name, title, summary, glyph)| {
            (
                name.as_str(),
                title.clone(),
                summary.clone(),
                RowLead::Icon(*glyph),
            )
        });
    let screen = screen.rows(rows);
    if pages.len() < 2 {
        return screen;
    }
    screen
        .page_turns("earlier", "later")
        .page_position(small(page + 1), small(pages.len()))
}

/// One of several pages that are not all cut the same way.
fn numbered(screen: ScreenBuilder, page: usize, count: usize) -> ScreenBuilder {
    screen
        .page_turns("earlier", "later")
        .page_position(small(page + 1), small(count))
}

impl App {
    /// Draws the screen, unless what it shows is still on its way.
    pub(super) fn show(&mut self, context: &mut Context) {
        self.rest(context);
        if self.awaits_titles(context) {
            return;
        }
        let screen = self.screen(context);
        context.set_screen(screen);
    }

    fn screen(&self, context: &Context) -> Screen {
        if self.typing.is_open() {
            return ScreenBuilder::new(self.words.id)
                .top_bar(self.words.name)
                .owns_back(true)
                .text_entry(&self.typing, self.kind().prompt(), "Search")
                .build();
        }
        if !self.started || self.packs.is_none() || self.opening.is_some() {
            return ScreenBuilder::new(self.words.id)
                .top_bar(self.words.name)
                .secondary("Opening.")
                .build();
        }
        let Some(library) = &self.library else {
            let View::Packs { page } = &self.view else {
                return self.packs_screen(context, 0);
            };
            return self.packs_screen(context, *page);
        };
        match &self.view {
            View::Packs { page } => self.packs_screen(context, *page),
            View::Home { tab, branch, page } => {
                self.home_screen(context, library, *tab, *branch, *page)
            }
            View::Run(run) => self.run_screen(context, library, run),
            View::Wide(wide) => self.wide_screen(context, library, wide),
            View::About => self.about(context, library).build(),
            View::Remove => self
                .about(context, library)
                .confirm_loss(
                    format!("Remove this {}?", self.kind().one()),
                    "It is deleted from the reader, with the places and highlights kept in it. \
                     To have it back, send it again.",
                    ("really-remove", "Remove"),
                    ("keep", "Keep"),
                )
                .build(),
            View::Article => self.article_screen(),
        }
    }

    fn article_screen(&self) -> Screen {
        let drawn = self
            .reading
            .as_ref()
            .and_then(|reading| reading.view.screen(&reading.title));
        let Some(mut screen) = drawn else {
            return ScreenBuilder::new(self.words.id)
                .top_bar(self.words.name)
                .owns_back(true)
                .secondary("Opening.")
                .build();
        };
        // Links to other articles are written as links to a site, so that a
        // tap on one comes here. The runtime must not take them for one.
        screen.web_links.retain(|(_, url)| !is_inside(url));
        screen.owns_back = true;
        screen
    }

    /// What went wrong last, over a list.
    fn told(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some(notice) = &self.notice {
            screen.banner(BannerLevel::Attention, notice.as_str())
        } else if self.unsaved {
            screen
                .banner(
                    BannerLevel::Error,
                    "Your place could not be saved. The reader may be full.",
                )
                .banner_action("save-again", "Try again")
        } else {
            screen
        }
    }

    fn pack_lines(&self) -> Vec<Line> {
        self.packs
            .iter()
            .flatten()
            .enumerate()
            .map(|(at, pack)| {
                (
                    row("pack", at),
                    shown(&pack.title),
                    format!("{}, {}", pack.kind.name(), size(pack.source.size())),
                    pack.kind.glyph(),
                )
            })
            .chain(self.words.samples.iter().enumerate().map(|(at, sample)| {
                (
                    row("sample", at),
                    sample.title.to_owned(),
                    sample.line.to_owned(),
                    sample.kind.glyph(),
                )
            }))
            .collect()
    }

    /// The list of files before anything is on it.
    fn packs_bare(&self) -> ScreenBuilder {
        ScreenBuilder::new(self.words.id)
            .top_bar(self.words.name)
            .bottom_action("look", "Check for new files")
    }

    /// What can be sent and how, at length until something has been.
    fn how(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if self.has_none() {
            return self.words.ways.iter().fold(screen, |screen, way| {
                screen.text(way.words).command(way.command)
            });
        }
        let Way { words, command } = self.words.another;
        screen.secondary(words).command(command)
    }

    /// The same as pages of their own: one, or one for each thing to send
    /// where they do not fit together.
    fn how_apart(&self, context: &Context, count: usize) -> Vec<ScreenBuilder> {
        let whole = self.how(self.packs_bare());
        if !self.has_none() || fits(context, &numbered(whole.clone(), 0, count).build()) {
            return vec![whole];
        }
        self.words
            .ways
            .iter()
            .map(|way| self.packs_bare().text(way.words).command(way.command))
            .collect()
    }

    fn has_none(&self) -> bool {
        self.packs.as_ref().is_none_or(Vec::is_empty)
    }

    /// The pages of the list of files, with what went wrong last and how to
    /// add one over the files where there is room for all of it.
    fn pack_pages(&self, context: &Context, lines: &[Line]) -> Vec<Screen> {
        let top = self.how(self.told(self.packs_bare()));
        let over = cut(context, lines, true, &top.clone().build());
        let together: Vec<Screen> = (0..over.len())
            .map(|page| listed(top.clone(), lines, &over, page).build())
            .collect();
        if together.iter().all(|screen| fits(context, screen)) {
            return together;
        }
        self.packs_apart(context, lines)
    }

    /// The same on a small panel at a large text size. What went wrong comes
    /// first, with as many files as fit under it, and how to add one has a
    /// page of its own: the first while nothing has been sent, else the last.
    fn packs_apart(&self, context: &Context, lines: &[Line]) -> Vec<Screen> {
        let mut pages = Vec::new();
        let mut rest = lines;
        let is_told = self.notice.is_some() || self.unsaved;
        if is_told {
            let top = self.told(self.packs_bare());
            let under = cut(context, lines, true, &top.clone().build());
            let rows = under.first().map_or(0, Vec::len);
            let first = listed(top.clone(), lines, &under[..1], 0);
            if fits(context, &numbered(first.clone(), 0, 9).build()) {
                pages.push(first);
                rest = &lines[rows..];
            } else {
                pages.push(top);
            }
        }
        if !rest.is_empty() {
            let files = cut(context, rest, true, &self.packs_bare().build());
            pages.extend(
                files
                    .iter()
                    .map(|rows| listed(self.packs_bare(), rest, std::slice::from_ref(rows), 0)),
            );
        }
        let at = if self.has_none() && !is_told {
            0
        } else {
            pages.len()
        };
        let how = self.how_apart(context, pages.len() + 1);
        pages.splice(at..at, how);
        let count = pages.len();
        pages
            .into_iter()
            .enumerate()
            .map(|(page, screen)| numbered(screen, page, count).build())
            .collect()
    }

    fn packs_screen(&self, context: &Context, page: usize) -> Screen {
        let mut pages = self.pack_pages(context, &self.pack_lines());
        let page = page.min(pages.len() - 1);
        pages.swap_remove(page)
    }

    /// The top of a list in a pack: what it is, and the ways out of it.
    fn top(&self, title: &str) -> ScreenBuilder {
        let screen = ScreenBuilder::new(self.words.id)
            .top_bar(shown(title))
            .owns_back(true)
            .top_bar_glyph("search", self.kind().prompt(), Glyph::Search);
        self.told(screen)
    }

    fn home_top(&self, library: &Library, tab: Tab, branch: Option<usize>) -> ScreenBuilder {
        let title = branch
            .and_then(|at| library.contents.get(at))
            .map_or(library.meta.title.as_str(), |entry| entry.title.as_str());
        let first = if library.contents.is_empty() {
            "Start"
        } else {
            "Contents"
        };
        let screen = self.top(title).nav_bar(
            Tab::ALL.iter().position(|known| *known == tab),
            Tab::ALL
                .map(Tab::name)
                .into_iter()
                .zip([first, "A to Z", "Recent"]),
        );
        if branch.is_none() {
            screen.top_bar_action("about", "About")
        } else {
            screen
        }
    }

    fn home_screen(
        &self,
        context: &Context,
        library: &Library,
        tab: Tab,
        branch: Option<usize>,
        page: usize,
    ) -> Screen {
        let top = || self.home_top(library, tab, branch);
        match tab {
            Tab::Start if library.contents.is_empty() => self.start(context, library),
            Tab::Letters if !library.meta.letters.is_empty() => {
                let letters = library.meta.letters.iter().map(|(letter, _)| {
                    let letter = drawable_in(letter, Face::Text).into_owned();
                    if letter.trim().is_empty() {
                        "?".to_owned()
                    } else {
                        letter
                    }
                });
                let columns = if library.meta.letters.len() > 36 {
                    8
                } else {
                    6
                };
                top()
                    .grid(
                        columns,
                        false,
                        letters
                            .enumerate()
                            .map(|(at, letter)| (row("letter", at), letter)),
                    )
                    .build()
            }
            Tab::Recent if self.recent(library).is_empty() => top()
                .empty_state(format!("{} you read are listed here.", self.kind().parts()))
                .build(),
            Tab::Start | Tab::Letters | Tab::Recent => {
                let lines = self.home_lines(context, library, tab, branch);
                let pages = cut(context, &lines, true, &top().build());
                listed(top(), &lines, &pages, page).build()
            }
        }
    }

    /// The first screen of a library without contents: the way to look
    /// something up, and what there is to look in.
    fn start(&self, context: &Context, library: &Library) -> Screen {
        let meta = &library.meta;
        let mut screen =
            self.home_top(library, Tab::Start, None)
                .field("search", "", self.kind().prompt());
        if meta.front.is_some() {
            screen = screen.rows([("front", "Main page", "", RowLead::Icon(Glyph::News))]);
        }
        let mut facts = vec![(self.kind().parts().to_owned(), count(meta.articles))];
        facts.extend(self.facts(library).into_iter().skip(1).take(2));
        let with_facts = screen.clone().facts(facts);
        if !fits(context, &with_facts.clone().build()) {
            return screen.build();
        }
        if meta.description.is_empty() {
            return with_facts.build();
        }
        let description = opening(&shown(&meta.description), DESCRIPTION);
        let whole = with_facts.clone().secondary(description).build();
        if fits(context, &whole) {
            whole
        } else {
            with_facts.build()
        }
    }

    /// The articles of this library read lately, latest first.
    fn recent(&self, library: &Library) -> Vec<&super::Place> {
        let library = library.kept_as();
        self.places
            .iter()
            .flatten()
            .filter(|place| place.library == library)
            .collect()
    }

    fn home_lines(
        &self,
        context: &Context,
        library: &Library,
        tab: Tab,
        branch: Option<usize>,
    ) -> Vec<Line> {
        let line = |name: String, title: &str, glyph: Glyph| {
            let title = context.clamped_row(&shown(title), 2, true);
            (name, title, String::new(), glyph)
        };
        match tab {
            Tab::Start => {
                // An entry that is a page of its own as well as a name over
                // others comes first in the list of them.
                let own = branch.filter(|at| {
                    library
                        .contents
                        .get(*at)
                        .is_some_and(|entry| entry.article.is_some())
                });
                let own = own.map(|at| {
                    let title = &library.contents[at].title;
                    line(row("page", at), title, Glyph::Note)
                });
                own.into_iter()
                    .chain(library.under(branch).into_iter().map(|at| {
                        let title = &library.contents[at].title;
                        if library.has_under(at) {
                            line(row("part", at), title, Glyph::Folder)
                        } else {
                            line(row("page", at), title, Glyph::Note)
                        }
                    }))
                    .collect()
            }
            Tab::Letters => vec![line(
                row("letter", 0),
                "Every title, from the first",
                Glyph::Book,
            )],
            Tab::Recent => self
                .recent(library)
                .into_iter()
                .enumerate()
                .map(|(at, place)| line(row("recent", at), &place.stop.title, Glyph::Clock))
                .collect(),
        }
    }

    /// How a title is listed. One that is a heading, or another name, says
    /// which article it is in.
    fn title_line(context: &Context, name: String, title: &Title) -> Line {
        let glyph = if title.fragment.is_empty() {
            Glyph::Note
        } else {
            Glyph::Tag
        };
        let summary = if title.context.is_empty() {
            String::new()
        } else {
            context.one_line_row(&shown(&title.context), false)
        };
        (
            name,
            context.clamped_row(&shown(&title.title), 2, false),
            summary,
            glyph,
        )
    }

    /// The titles of the page of a run that is showing, from those in memory.
    fn run_lines(context: &Context, library: &Library, run: &Run) -> Vec<Line> {
        let start = run.starts.last().copied().unwrap_or(0);
        (start..start.saturating_add(WINDOW))
            .map_while(|place| Some((place, library.title(place)?)))
            .take_while(|(_, title)| {
                run.key
                    .as_ref()
                    .is_none_or(|key| crate::pack::fold(&title.title).starts_with(key.as_str()))
            })
            .map(|(place, title)| Self::title_line(context, row("title", place), title))
            .collect()
    }

    fn run_top(&self, run: &Run) -> ScreenBuilder {
        let screen = self.top(&run.heading);
        if run.key.is_some() {
            screen.bottom_action("inside", "Search inside titles")
        } else {
            screen
        }
    }

    /// What a page of a run is part of, for a page that is not all of it.
    ///
    /// Only the page showing has been measured, so there is no saying which
    /// page of how many it is. Without some sign a full page of titles looks
    /// like the end of them.
    fn run_place(library: &Library, run: &Run, shown: usize, more: bool) -> String {
        let start = run.starts.last().copied().unwrap_or(0);
        let shown = u32::try_from(shown).unwrap_or(1);
        if run.key.is_none() {
            return format!(
                "Titles {} to {} of {}.",
                count(start + 1),
                count(start + shown),
                count(library.meta.titles)
            );
        }
        let first = start - run.starts.first().copied().unwrap_or(0).min(start);
        let (from, to) = (count(first + 1), count(first + shown));
        if more {
            format!("Titles {from} to {to}. More on the next page.")
        } else {
            format!("Titles {from} to {to}.")
        }
    }

    /// The titles that fit on this page of a run, and whether more follow.
    fn run_page(&self, context: &Context, library: &Library, run: &Run) -> (Vec<Line>, bool) {
        let mut lines = Self::run_lines(context, library, run);
        let bar = run.key.is_some();
        let fitting = |top: ScreenBuilder| {
            cut(context, &lines, bar, &top.build())
                .first()
                .map_or(0, Vec::len)
                .max(1)
        };
        let mut fits = fitting(self.run_top(run));
        if Self::is_part(run, lines.len() > fits) {
            let place = Self::run_place(library, run, lines.len(), true);
            fits = fitting(self.run_top(run).secondary(place));
        }
        let more = lines.len() > fits;
        lines.truncate(fits);
        (lines, more)
    }

    /// Whether a page of a run has others before or after it.
    fn is_part(run: &Run, more: bool) -> bool {
        more || run.starts.len() > 1 || run.key.is_none()
    }

    fn run_screen(&self, context: &Context, library: &Library, run: &Run) -> Screen {
        let (lines, more) = self.run_page(context, library, run);
        let all: Vec<usize> = (0..lines.len()).collect();
        let mut top = self.run_top(run);
        if Self::is_part(run, more) {
            top = top
                .secondary(Self::run_place(library, run, lines.len(), more))
                .page_turns("earlier", "later");
        }
        listed(top, &lines, &[all], 0).build()
    }

    /// Turns a page of titles. Returns whether there was one to turn to.
    pub(super) fn turn_run(&mut self, context: &Context, forward: bool) -> bool {
        let (View::Run(run), Some(library)) = (&self.view, &self.library) else {
            return false;
        };
        let (lines, more) = self.run_page(context, library, run);
        let shown = u32::try_from(lines.len()).unwrap_or(1);
        let start = run.starts.last().copied().unwrap_or(0);
        let whole = run.key.is_none();
        let View::Run(run) = &mut self.view else {
            return false;
        };
        if forward {
            if more {
                run.starts.push(start + shown);
            }
            return more;
        }
        if run.starts.len() > 1 {
            run.starts.pop();
            return true;
        }
        // Before the letter it was opened at, a list of every title goes on
        // backwards by as many as are showing now.
        if whole && start > 0 {
            run.starts = vec![start.saturating_sub(shown)];
            return true;
        }
        false
    }

    fn wide_top(&self, wide: &Wide) -> ScreenBuilder {
        let asked = shown(&wide.asked);
        let screen = self.top(&asked);
        if !wide.done {
            return screen;
        }
        screen.secondary(match wide.found.len() {
            0 => format!("No title has a word that begins with \u{201c}{asked}\u{201d}."),
            1 => "Found inside one title.".to_owned(),
            found if found < MAX_FOUND => {
                format!("Found inside {found} titles.")
            }
            found => format!("The first {found} titles it was found inside."),
        })
    }

    fn wide_lines(context: &Context, wide: &Wide) -> Vec<Line> {
        wide.found
            .iter()
            .enumerate()
            .map(|(at, title)| Self::title_line(context, row("found", at), title))
            .collect()
    }

    fn wide_screen(&self, context: &Context, library: &Library, wide: &Wide) -> Screen {
        let top = self.wide_top(wide);
        if !wide.done {
            let part = wide.block * 100 / library.index.len().max(1);
            return top
                .activity("Looking inside every title", u8::try_from(part).ok())
                .build();
        }
        if wide.found.is_empty() {
            return top.build();
        }
        let lines = Self::wide_lines(context, wide);
        let pages = cut(context, &lines, false, &top.clone().build());
        listed(top, &lines, &pages, wide.page).build()
    }

    /// What a pack says about itself, the size of it first.
    fn facts(&self, library: &Library) -> Vec<(String, String)> {
        let meta = &library.meta;
        let mut facts = vec![(self.kind().parts().to_owned(), count(meta.articles))];
        for (name, value) in [
            ("Dated", &meta.date),
            ("Licence", &meta.licence),
            ("Written by", &meta.creator),
            ("Made by", &meta.publisher),
            ("From", &meta.source),
        ] {
            if !value.is_empty() {
                facts.push((name.to_owned(), opening(&shown(value), 60)));
            }
        }
        if let Source::Shelf(_, bytes) = library.source {
            facts.push(("Size".to_owned(), size(bytes)));
        }
        facts
    }

    /// The facts of a pack, and the one setting. On a small panel at a large
    /// text size the facts that come last give way to it.
    fn about(&self, context: &Context, library: &Library) -> ScreenBuilder {
        let mut facts = self.facts(library);
        loop {
            let screen = self.about_with(library, facts.clone());
            if facts.len() <= 1 || fits(context, &screen.clone().build()) {
                return screen;
            }
            facts.pop();
        }
    }

    fn about_with(&self, library: &Library, facts: Vec<(String, String)>) -> ScreenBuilder {
        let screen = self.told(
            ScreenBuilder::new(self.words.id)
                .top_bar("About")
                .owns_back(true)
                .section(shown(&library.meta.title))
                .facts(facts),
        );
        let screen = if self.kind() == Kind::Manual {
            screen
                .toggle(
                    "awake",
                    "Keep the reader awake",
                    "While a page is open",
                    self.here.awake,
                )
                .secondary(self.awake_words())
        } else {
            screen
        };
        if matches!(library.source, Source::Shelf(..)) {
            screen.bottom_action("remove", format!("Remove this {}", self.kind().one()))
        } else {
            screen
        }
    }

    /// How many pages the list on the screen has.
    pub(super) fn pages(&self, context: &Context) -> usize {
        match (&self.view, &self.library) {
            (View::Packs { .. }, _) => self.pack_pages(context, &self.pack_lines()).len(),
            (View::Home { tab, branch, .. }, Some(library)) => {
                self.home_pages(context, library, *tab, *branch).len()
            }
            (View::Wide(wide), Some(_)) if wide.done => cut(
                context,
                &Self::wide_lines(context, wide),
                false,
                &self.wide_top(wide).build(),
            )
            .len(),
            _ => 1,
        }
    }

    fn home_pages(
        &self,
        context: &Context,
        library: &Library,
        tab: Tab,
        branch: Option<usize>,
    ) -> Vec<Vec<usize>> {
        let is_list = match tab {
            Tab::Start => !library.contents.is_empty(),
            Tab::Letters => false,
            Tab::Recent => true,
        };
        if !is_list {
            return vec![Vec::new()];
        }
        let lines = self.home_lines(context, library, tab, branch);
        let top = self.home_top(library, tab, branch).build();
        cut(context, &lines, true, &top)
    }

    /// The page of the contents under `branch` that `entry` is listed on.
    pub(super) fn page_of(&self, context: &Context, branch: Option<usize>, entry: usize) -> usize {
        let Some(library) = &self.library else {
            return 0;
        };
        let lines = self.home_lines(context, library, Tab::Start, branch);
        let name = row("part", entry);
        self.home_pages(context, library, Tab::Start, branch)
            .iter()
            .position(|page| {
                page.iter()
                    .any(|at| lines.get(*at).is_some_and(|line| line.0 == name))
            })
            .unwrap_or(0)
    }

    /// Does what was tapped on a list.
    pub(super) fn choose(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("search") {
            self.typing.open();
        } else if is("save-again") {
            self.unsaved = false;
            self.save_here(context);
        } else if is("look") {
            self.look(context);
            self.looking.asked = Some(self.packs.as_ref().map_or(0, Vec::len));
            return;
        } else if is("awake") {
            self.turn_awake_over(context);
        } else if is("about") {
            self.enter(View::About);
        } else if is("remove") {
            self.view = View::Remove;
        } else if is("keep") {
            self.view = View::About;
        } else if is("really-remove") {
            self.remove(context);
            return;
        } else if let Some(tab) = Tab::ALL.into_iter().find(|tab| is(tab.name())) {
            self.view = View::Home {
                tab,
                branch: None,
                page: 0,
            };
            self.save_here(context);
        } else if self.choose_row(context, action) {
            return;
        }
        self.show(context);
    }

    /// Follows a row of the list on the screen. Returns whether it was one
    /// that draws the next screen itself.
    fn choose_row(&mut self, context: &mut Context, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        match self.view.clone() {
            View::Packs { .. } => {
                let packs = self.packs.as_deref().unwrap_or_default();
                let samples = self.words.samples;
                let source = tapped("pack", 0..packs.len(), action)
                    .map(|at| packs[at].source.clone())
                    .or_else(|| {
                        let at = tapped("sample", 0..samples.len(), action)?;
                        Some(Source::Built(samples[at].bytes))
                    });
                let Some(source) = source else { return false };
                self.open(context, source, None);
                // A pack is read in a moment, and the first thing drawn is
                // the pack. Only a slow card leaves this list up a little.
                true
            }
            View::Home { tab, .. } => self.choose_home(context, action, tab),
            View::Run(run) => {
                if let (true, Some(_)) = (is("inside"), &run.key) {
                    self.view = self.under.pop().unwrap_or_else(home);
                    self.look_inside(context, run.heading);
                    return true;
                }
                let start = run.starts.last().copied().unwrap_or(0);
                let place = (start..start.saturating_add(WINDOW))
                    .find(|place| action == action_id(&row("title", place)));
                let title = place
                    .and_then(|place| self.library.as_ref()?.title(place))
                    .cloned();
                self.go_to_title(context, title)
            }
            View::Wide(wide) => {
                let title =
                    tapped("found", 0..wide.found.len(), action).map(|at| wide.found[at].clone());
                self.go_to_title(context, title)
            }
            View::About | View::Remove | View::Article => false,
        }
    }

    fn go_to_title(&mut self, context: &mut Context, title: Option<Title>) -> bool {
        let Some(title) = title else { return false };
        self.go(
            context,
            Going::to(
                Target {
                    article: title.article,
                    fragment: title.fragment,
                },
                How::Listed,
            ),
        );
        true
    }

    fn choose_home(&mut self, context: &mut Context, action: ActionId, tab: Tab) -> bool {
        let Some(library) = &self.library else {
            return false;
        };
        if action == action_id("front") {
            let Some(article) = library.meta.front else {
                return false;
            };
            let target = Target {
                article,
                fragment: String::new(),
            };
            self.go(context, Going::to(target, How::Listed));
            return true;
        }
        match tab {
            Tab::Start => {
                let entries = 0..library.contents.len();
                if let Some(at) = tapped("part", entries.clone(), action) {
                    self.view = View::Home {
                        tab,
                        branch: Some(at),
                        page: 0,
                    };
                    return false;
                }
                let target = tapped("page", entries, action)
                    .and_then(|at| library.contents.get(at))
                    .and_then(|entry| {
                        Some(Target {
                            article: entry.article?,
                            fragment: entry.fragment.clone(),
                        })
                    });
                let Some(target) = target else { return false };
                self.go(context, Going::to(target, How::Listed));
                true
            }
            Tab::Letters => {
                let letters = &library.meta.letters;
                let Some(at) = tapped("letter", 0..letters.len().max(1), action) else {
                    return false;
                };
                let (heading, place) = letters
                    .get(at)
                    .cloned()
                    .unwrap_or_else(|| ("A to Z".to_owned(), 0));
                self.enter(View::Run(Run {
                    heading,
                    key: None,
                    starts: vec![place],
                }));
                false
            }
            Tab::Recent => {
                let recent = self.recent(library);
                let stop =
                    tapped("recent", 0..recent.len(), action).map(|at| recent[at].stop.clone());
                let Some(stop) = stop else { return false };
                let target = Target {
                    article: stop.article,
                    fragment: String::new(),
                };
                self.go(
                    context,
                    Going {
                        title: Some(stop.title),
                        ..Going::to(target, How::Listed)
                    },
                );
                true
            }
        }
    }
}
