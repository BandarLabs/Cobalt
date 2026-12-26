//! Every screen but the page of a paper, which the shared reader draws.

use crate::library::{subjects, Place, LATELY};
use crate::search::{Order, Paper, Query};
use crate::{
    name_of, reference, App, Want, ASKED, CONTINUE, EARLIER, FORGET, KEEP, LATER, LIBRARY, OPEN,
    ORDER, READ, REMOVE, RETRY, SEARCH, SUBJECT,
};
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, Chrome, DiagnosticSeverity, Glyph, Position, RowLead};

/// One row of a list: its action, its title, what is under it, its mark.
type Row = (String, String, String, Glyph);

/// How much of an abstract is tried on a paper's own page, the most first.
const SHOWN: [usize; 9] = [2_400, 1_800, 1_400, 1_100, 850, 650, 450, 250, 0];

/// What there is to say under a paper's title in a list.
fn facts_line(paper: &Paper) -> String {
    [&paper.standing, &paper.journal, &paper.date]
        .into_iter()
        .filter(|fact| !fact.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
}

/// The start of an abstract, ending where a sentence does when there is one
/// in the last half of what fits.
fn start_of(summary: &str, most: usize) -> String {
    if summary.len() <= most {
        return summary.to_owned();
    }
    let end = (0..=most)
        .rev()
        .find(|at| summary.is_char_boundary(*at))
        .unwrap_or(0);
    let start = &summary[..end];
    let sentence = start
        .rmatch_indices(". ")
        .map(|(at, _)| at + 1)
        .find(|at| *at > most / 2);
    if let Some(at) = sentence {
        return start[..at].to_owned();
    }
    let word = start.rfind(' ').unwrap_or(0);
    if word == 0 {
        String::new()
    } else {
        format!(
            "{}\u{2026}",
            start[..word].trim_end_matches([',', ';', ':'])
        )
    }
}

/// A number with its thousands apart, as it is written in a sentence.
fn grouped(number: u64) -> String {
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

fn fits(context: &Context, screen: &Screen) -> bool {
    screen
        .diagnostics(&context.metrics(), &Chrome::measuring(true))
        .issues
        .iter()
        .all(|issue| issue.severity != DiagnosticSeverity::Error)
}

/// Marks a title set at the size of prose and not as a heading. It is for one
/// so long that no heading of it fits a page in the largest text.
const PROSE: u8 = 0;

/// Which part of what is known about a paper is on a page.
///
/// It is all on one page wherever it fits. A long title in the largest text
/// takes most of a small panel, and then the facts are on a second page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Whole,
    Title,
    Facts,
}

impl App {
    /// Whether the page on the panel is the last of the two about a paper.
    pub(crate) fn at_the_end(&self, context: &Context) -> bool {
        let turns = self.screen(context).page_turns;
        turns
            .and_then(|turns| turns.position)
            .is_none_or(|(page, of)| page >= of)
    }

    pub(crate) fn screen(&self, context: &Context) -> Screen {
        match self.trail.here() {
            Place::Home => self.home(context),
            Place::Search => self.asking(),
            Place::Found => self.results(context),
            Place::Library => self.on_this_reader(context),
            Place::Paper(number) => self.about(context, number),
            Place::Reading(number) => self.waiting(number),
        }
    }

    /// The paper to go on with.
    pub(crate) fn last_read(&self) -> Option<u32> {
        self.library.iter().next().map(|held| held.paper.number)
    }

    /// The rows of a list a page at a time, for a screen that has something
    /// on it already.
    fn pages(
        context: &Context,
        screen: &ScreenBuilder,
        rows: &[Row],
        bar: bool,
    ) -> (Vec<String>, Vec<Vec<usize>>) {
        let titles: Vec<String> = rows
            .iter()
            .map(|(_, title, _, _)| context.clamped_row(title, 2, bar))
            .collect();
        let measured: Vec<(&str, &str)> = titles
            .iter()
            .zip(rows)
            .map(|(title, (_, _, under, _))| (title.as_str(), under.as_str()))
            .collect();
        let pages = context.paginate_rows_under(
            &measured,
            bar,
            Position::AtTheFoot,
            &screen.clone().build(),
        );
        (titles, pages)
    }

    /// A list, a page at a time, under whatever `screen` has already. `more`
    /// says that there is another page which has not been fetched yet.
    fn list(
        &self,
        context: &Context,
        screen: ScreenBuilder,
        rows: &[Row],
        bar: bool,
        more: bool,
    ) -> Screen {
        let (titles, pages) = Self::pages(context, &screen, rows, bar);
        let page = self.trail.page().min(pages.len().saturating_sub(1));
        let shown = pages.get(page).map(Vec::as_slice).unwrap_or_default();
        let screen = screen.rows(shown.iter().filter_map(|at| {
            let (action, _, under, mark) = rows.get(*at)?;
            Some((
                action.as_str(),
                titles.get(*at)?.clone(),
                under.clone(),
                RowLead::Icon(*mark),
            ))
        }));
        let count = pages.len() + usize::from(more);
        if count < 2 {
            return screen.build();
        }
        let short = |count: usize| u16::try_from(count).unwrap_or(u16::MAX);
        screen
            .page_turns(EARLIER, LATER)
            .page_position(short(page + 1), short(count))
            .build()
    }

    /// A paper in a list. The mark says whether it is on this reader.
    fn paper_row(&self, context: &Context, paper: &Paper, bar: bool) -> Row {
        let mark = match self.library.get(paper.number) {
            Some(held) if held.kept => Glyph::Bookmark,
            Some(_) => Glyph::Book,
            None => Glyph::Note,
        };
        let title = if paper.title.is_empty() {
            name_of(paper.number)
        } else {
            paper.title.clone()
        };
        (
            format!("{OPEN}{}", paper.number),
            title,
            context.one_line_row(&facts_line(paper), bar),
            mark,
        )
    }

    /// Follows a row of whichever list is on the panel.
    pub(crate) fn row(&mut self, context: &mut Context, action: ActionId) {
        let here = self.trail.here();
        if here == Place::Home {
            let subject = subjects()
                .map(|(at, _)| at)
                .find(|at| action_id(&format!("{SUBJECT}{at}")) == action)
                .map(Query::Subject);
            let asked = self
                .searches
                .iter()
                .enumerate()
                .find(|(at, _)| action_id(&format!("{ASKED}{at}")) == action)
                .map(|(_, words)| Query::Words(words.to_owned()));
            if let Some(query) = subject.or(asked) {
                self.look_for(context, query);
                self.go(context, Place::Found);
                return;
            }
        }
        let offered: Vec<u32> = match here {
            Place::Found => self
                .found
                .iter()
                .flatten()
                .map(|paper| paper.number)
                .collect(),
            Place::Library => self.library.iter().map(|held| held.paper.number).collect(),
            _ => Vec::new(),
        };
        let chosen = offered
            .into_iter()
            .find(|number| action_id(&format!("{OPEN}{number}")) == action);
        if let Some(number) = chosen {
            self.go(context, Place::Paper(number));
        }
    }

    /// Adds what went wrong, when something did.
    fn warned(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some((problem, _)) = &self.trouble {
            screen.problem_banner_with(problem, RETRY, None)
        } else if let Some(notice) = &self.notice {
            screen.banner(BannerLevel::Attention, notice.clone())
        } else if self.keeper.failed {
            screen.banner(
                BannerLevel::Attention,
                "The list of papers kept with their pictures could not be read or saved.",
            )
        } else if self.progress.failed {
            let words = if self.progress.out_of_room() {
                "There is no room left for your places in more papers."
            } else {
                "Your places in papers could not be read or saved on this reader."
            };
            screen.banner(BannerLevel::Attention, words)
        } else {
            screen
        }
    }

    fn home(&self, context: &Context) -> Screen {
        let screen = self
            .warned(ScreenBuilder::new("openpapers").top_bar("Open Papers"))
            .top_bar_glyph(LIBRARY, "On this reader", Glyph::Bookmark)
            .bottom_action_marked(SEARCH, "Search", Glyph::Search)
            .secondary("The newest papers in Europe PMC. They are not medical advice.");
        let mut rows = Vec::new();
        if let Some(held) = self.library.iter().next() {
            let (_, title, _, _) = self.paper_row(context, &held.paper, true);
            rows.push((
                CONTINUE.to_owned(),
                title,
                "Opened last".to_owned(),
                Glyph::Book,
            ));
        }
        for (at, words) in self.searches.iter().enumerate() {
            rows.push((
                format!("{ASKED}{at}"),
                words.to_owned(),
                "Your search".to_owned(),
                Glyph::Search,
            ));
        }
        for (at, name) in subjects() {
            rows.push((
                format!("{SUBJECT}{at}"),
                name.to_owned(),
                String::new(),
                Glyph::Folder,
            ));
        }
        self.list(context, screen, &rows, true, false)
    }

    fn asking(&self) -> Screen {
        ScreenBuilder::new("openpapers-search")
            .top_bar("Open Papers")
            .text_entry_with_hint(
                &self.entry,
                "Search open papers",
                "Words from a title or an abstract, an author, a DOI",
                "Search",
            )
            .build()
    }

    /// The results as far as they go without their rows.
    fn results_head(&self) -> ScreenBuilder {
        let screen =
            self.warned(ScreenBuilder::new("openpapers-results").top_bar(self.query.title()));
        let (order, other) = match self.order {
            Order::Match => ("closest match first", "Newest first"),
            Order::Newest => ("newest first", "Closest match"),
        };
        let papers = if self.count == 1 { "paper" } else { "papers" };
        let mut screen = screen
            .secondary(format!("{} {papers}, {order}", grouped(self.count)))
            .bottom_action_marked(ORDER, other, Glyph::Filter);
        if self.is_remembered() {
            screen = screen.top_bar_glyph(FORGET, "Forget this search", Glyph::Trash);
        }
        screen
    }

    fn is_remembered(&self) -> bool {
        match &self.query {
            Query::Words(words) => self.searches.iter().any(|known| known == words),
            Query::Subject(_) => false,
        }
    }

    fn results_rows(&self, context: &Context) -> Vec<Row> {
        self.found
            .iter()
            .flatten()
            .map(|paper| self.paper_row(context, paper, true))
            .collect()
    }

    /// Whether the page asked for comes after the papers that are here.
    pub(crate) fn past_the_end(&self, context: &Context) -> bool {
        if self.trail.here() != Place::Found || self.trail.page() == 0 {
            return false;
        }
        let rows = self.results_rows(context);
        let (_, pages) = Self::pages(context, &self.results_head(), &rows, true);
        self.trail.page() >= pages.len()
    }

    fn results(&self, context: &Context) -> Screen {
        let bare = ScreenBuilder::new("openpapers-results").top_bar(self.query.title());
        let Some(found) = &self.found else {
            if let Some((problem, _)) = &self.trouble {
                return bare.problem_state(problem, RETRY).build();
            }
            if self.notice.is_some() {
                return self.warned(bare).primary_button(RETRY, "Try again").build();
            }
            return bare.activity("Asking Europe PMC", None).build();
        };
        if found.is_empty() {
            let bare = if self.is_remembered() {
                bare.top_bar_glyph(FORGET, "Forget this search", Glyph::Trash)
            } else {
                bare
            };
            return bare
                .splash(
                    None,
                    "No paper found",
                    "No open paper has all of these words in its title or abstract. Try fewer.",
                )
                .build();
        }
        if self.is_fetching(|want| want == Want::More) && self.past_the_end(context) {
            return bare.activity("Fetching more papers", None).build();
        }
        let rows = self.results_rows(context);
        self.list(
            context,
            self.results_head(),
            &rows,
            true,
            self.cursor.is_some(),
        )
    }

    fn on_this_reader(&self, context: &Context) -> Screen {
        let screen =
            self.warned(ScreenBuilder::new("openpapers-library").top_bar("On this reader"));
        if self.library.is_empty() {
            return screen
                .empty_state(format!(
                    "Papers you read stay here for reading without a network, the last {LATELY} \
                     by themselves and others when you tap the download mark."
                ))
                .build();
        }
        let mut rows = Vec::new();
        // The ones asked for first, because those are the ones looked for.
        for kept in [true, false] {
            for held in self.library.iter().filter(|held| held.kept == kept) {
                rows.push(self.paper_row(context, &held.paper, false));
            }
        }
        self.list(context, screen, &rows, false, false)
    }

    fn about(&self, context: &Context, number: u32) -> Screen {
        let Some(paper) = self.entry(number) else {
            return self.looking_up(number);
        };
        // The most that fits is shown: less of the abstract first, then the
        // whole title set smaller, and then a page for the title and another
        // for the rest. A title is cut only if it is longer than a page of
        // its own.
        let with = |part: Part, title: (u8, usize), most: usize| {
            let summary = start_of(&paper.summary, most);
            self.about_with(context, paper, (part, title, &summary))
        };
        let longest = |part: Part, title: (u8, usize)| {
            let too_long = SHOWN.partition_point(|most| !fits(context, &with(part, title, *most)));
            SHOWN.get(too_long).map(|most| with(part, title, *most))
        };
        for title in [(1, 12), (2, 12)] {
            if let Some(screen) = longest(Part::Whole, title) {
                return screen;
            }
        }
        if self.trail.page() > 0 {
            return longest(Part::Facts, (1, 1)).unwrap_or_else(|| with(Part::Facts, (1, 1), 0));
        }
        for title in [
            (1, 12),
            (2, 12),
            (PROSE, 12),
            (PROSE, 8),
            (PROSE, 6),
            (PROSE, 4),
        ] {
            let screen = with(Part::Title, title, 0);
            if fits(context, &screen) {
                return screen;
            }
        }
        with(Part::Title, (PROSE, 2), 0)
    }

    fn looking_up(&self, number: u32) -> Screen {
        let screen = ScreenBuilder::new("openpapers-paper").top_bar(name_of(number));
        if let Some((problem, _)) = &self.trouble {
            return screen.problem_state(problem, RETRY).build();
        }
        if self.notice.is_some() {
            return self
                .warned(screen)
                .primary_button(RETRY, "Try again")
                .build();
        }
        screen.activity("Asking Europe PMC", None).build()
    }

    fn about_with(
        &self,
        context: &Context,
        paper: &Paper,
        (part, (level, lines), summary): (Part, (u8, usize), &str),
    ) -> Screen {
        let number = paper.number;
        let held = self.library.get(number);
        let keeping = self.keeping == Some(number);
        let mut screen =
            self.warned(ScreenBuilder::new("openpapers-paper").top_bar(name_of(number)));
        if held.is_some_and(|held| held.kept) {
            screen = screen.top_bar_glyph(REMOVE, "Remove from this reader", Glyph::Trash);
        } else if !keeping && paper.licence.allows() {
            screen = screen.top_bar_glyph(KEEP, "Keep on this reader", Glyph::Download);
        }
        if part != Part::Whole {
            let page = if part == Part::Title { 1 } else { 2 };
            screen = screen.page_turns(EARLIER, LATER).page_position(page, 2);
        }
        if paper.licence.allows() {
            screen = screen.bottom_action_marked(READ, "Read", Glyph::Book);
        }
        if part != Part::Facts {
            let title = context.clamped_row(&paper.title, lines, true);
            screen = match level {
                PROSE => screen.text(title),
                _ => screen.heading_at_level(level, title),
            };
            if !paper.authors.is_empty() {
                screen = screen.text(context.clamped_row(&paper.authors, lines.min(3), true));
            }
        }
        let mut facts = Vec::new();
        if !paper.standing.is_empty() {
            facts.push(("Since then", paper.standing.clone()));
        }
        if part == Part::Title {
            // That a paper was retracted is never left for a second page.
            return if facts.is_empty() {
                screen.build()
            } else {
                screen.facts(facts).build()
            };
        }
        if !paper.journal.is_empty() {
            facts.push(("Journal", paper.journal.clone()));
        }
        if !paper.date.is_empty() {
            facts.push(("Published", paper.date.clone()));
        }
        // The paper states its licence more exactly than the search does.
        let licence = held.map_or(&paper.licence, |held| &held.paper.licence);
        facts.push((
            "Licence",
            if licence.name.is_empty() {
                "None that allows this app to show it".to_owned()
            } else {
                licence.name.clone()
            },
        ));
        facts.push(("Kept", self.whereabouts(number, keeping)));
        screen = screen.facts(facts);
        if !summary.is_empty() {
            screen = screen.text(summary);
        }
        if paper.licence.allows() {
            screen.build()
        } else {
            screen
                .text(format!(
                    "Its licence does not allow it to be set as pages here. It can be read in a \
                     browser at {}",
                    reference::address(number)
                ))
                .build()
        }
    }

    /// Whether a paper is on the reader, and how much of it.
    fn whereabouts(&self, number: u32, keeping: bool) -> String {
        let name = name_of(number);
        match self.library.get(number) {
            _ if keeping || self.keeper.is_keeping(&name) => "Being kept".to_owned(),
            Some(held) if held.kept && self.keeper.is_kept(&name) => "Yes".to_owned(),
            Some(held) if held.kept => "Yes, without its pictures".to_owned(),
            Some(_) => format!("Until {LATELY} others are read"),
            None => "No".to_owned(),
        }
    }

    /// A paper that is not ready to be read yet, or could not be fetched.
    fn waiting(&self, number: u32) -> Screen {
        let screen = ScreenBuilder::new("openpapers-waiting").top_bar(name_of(number));
        if let Some((problem, _)) = &self.trouble {
            return screen.problem_state(problem, RETRY).build();
        }
        if self.notice.is_some() {
            return self.warned(screen).build();
        }
        let words = if !self.labour.is_empty() {
            "Setting the pages"
        } else if self.is_fetching(|want| want.paper() == Some(number)) {
            "Fetching the paper"
        } else {
            "Opening the paper"
        };
        screen.activity(words, None).build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_abstract_is_cut_at_a_sentence_or_else_at_a_word() {
        let summary = "One two three. Four five six. Seven eight nine ten.";
        assert_eq!(start_of(summary, 100), summary);
        assert_eq!(start_of(summary, 35), "One two three. Four five six.");
        assert_eq!(start_of("One two, three", 9), "One two\u{2026}");
        assert_eq!(start_of("\u{e9}\u{e9}\u{e9}\u{e9}", 3), "");
        assert_eq!(start_of(summary, 0), "");
    }

    #[test]
    fn the_line_under_a_title_leaves_out_what_is_not_known() {
        let mut paper = Paper {
            journal: "A Journal".to_owned(),
            ..Paper::default()
        };
        assert_eq!(facts_line(&paper), "A Journal");
        paper.standing = "Retracted".to_owned();
        paper.date = "2004".to_owned();
        assert_eq!(facts_line(&paper), "Retracted, A Journal, 2004");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }
}
