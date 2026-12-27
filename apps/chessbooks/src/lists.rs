//! The lists: the shelf, the contents of a book, the games in a file and the
//! games somebody looked for.

use crate::books::{contents, Book, Item, BOOKS};
use crate::index::Entry;
use crate::library::{File, Source};
use crate::prose::{self, Paragraph, SETTING};
use crate::table::room_under;
use crate::App;
use kobo_sdk::{Context, Glyph, Position, RowLead, Screen, ScreenBuilder};

pub const NAME: &str = "Chess Books";
pub const PREVIOUS: &str = "list-previous";
pub const NEXT: &str = "list-next";
pub const CONTINUE: &str = "continue";
pub const HELP: &str = "help";
pub const FIND: &str = "find";
pub const REMOVE: &str = "remove";
pub const KEEP: &str = "keep";
pub const REMOVE_NOW: &str = "remove-now";
pub const CLOSE_NOTICE: &str = "close-notice";
pub const RETRY: &str = "retry";

/// What has to be typed on the computer to send a file here.
pub const SEND: &str = "kobo send FILE --to chessbooks";

/// More than anybody reads through. A search that finds more says so.
pub const MAX_HITS: usize = 500;

/// More rows than any page holds.
const MOST_ROWS: usize = 32;

#[derive(Clone, Debug, Default)]
pub struct Search {
    pub words: String,
    /// How many of the games have been looked at.
    pub seen: u32,
    pub hits: Vec<(u32, Entry)>,
    /// The first game found that is on the page.
    pub at: usize,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Book {
        book: &'static Book,
        entries: Vec<Entry>,
        items: Vec<Item>,
    },
    /// Only the rows of the open page are in memory.
    File {
        id: u32,
        count: u32,
        first: u32,
        rows: Vec<Entry>,
    },
}

/// An open book or file.
#[derive(Clone, Debug)]
pub struct Collection {
    pub title: String,
    pub kind: Kind,
    /// A game that is on the open page. A game and not a page, so that the
    /// list opens at the same place when the size of the text changes.
    pub at: u32,
    /// Why the list cannot be shown, as a sentence for the owner.
    pub failed: Option<&'static str>,
}

impl Collection {
    pub fn book(book: &'static Book, at: u32) -> Self {
        let entries = book.entries();
        Self {
            title: book.title.to_owned(),
            kind: Kind::Book {
                book,
                items: contents(&entries),
                entries,
            },
            at,
            failed: None,
        }
    }

    pub fn file(file: &File, at: u32) -> Self {
        Self {
            title: file.title.clone(),
            kind: Kind::File {
                id: file.id,
                count: file.games,
                first: 0,
                rows: Vec::new(),
            },
            at: at.min(file.games.saturating_sub(1)),
            failed: None,
        }
    }

    pub fn source(&self) -> Source {
        match &self.kind {
            Kind::Book { book, .. } => Source::Book(book.key.to_owned()),
            Kind::File { id, .. } => Source::File(*id),
        }
    }

    /// How many games there are.
    pub fn count(&self) -> u32 {
        match &self.kind {
            Kind::Book { entries, .. } => u32::try_from(entries.len()).unwrap_or(u32::MAX),
            Kind::File { count, .. } => *count,
        }
    }
}

/// One row of a list, before it is known which page it lands on.
struct Line {
    heading: Option<String>,
    name: String,
    title: String,
    facts: String,
    lead: RowLead,
}

fn short(number: usize) -> u16 {
    u16::try_from(number).unwrap_or(u16::MAX)
}

/// "1 game", "230 games".
pub fn games(count: u32) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} game{plural}")
}

/// Puts one page of rows on a screen, each under the heading of its part, and
/// gives the pages the rows were divided into. `rest` is the screen with
/// everything on it that is not a row, for measuring.
fn listed(
    context: &Context,
    screen: ScreenBuilder,
    rest: &Screen,
    lines: &[Line],
    page: impl FnOnce(&[Vec<usize>]) -> usize,
) -> (ScreenBuilder, Vec<Vec<usize>>) {
    let clamped = |text: &str, most: usize| context.clamped_row(&prose::listed(text), most, false);
    let titles = lines
        .iter()
        .map(|line| clamped(&line.title, 2))
        .collect::<Vec<_>>();
    let facts = lines
        .iter()
        .map(|line| clamped(&line.facts, 1))
        .collect::<Vec<_>>();
    let labels = lines
        .iter()
        .zip(titles.iter().zip(&facts))
        .map(|(line, (title, facts))| (line.heading.as_deref(), title.as_str(), facts.as_str()))
        .collect::<Vec<_>>();
    let pages = context.paginate_rows_in_sections_under(&labels, false, Position::AtTheFoot, rest);
    let page = page(&pages).min(pages.len().saturating_sub(1));
    let shown = pages.get(page).map_or(&[][..], Vec::as_slice);
    let mut screen = screen;
    let mut start = 0;
    while start < shown.len() {
        let after = shown[start + 1..]
            .iter()
            .position(|at| lines[*at].heading.is_some())
            .map_or(shown.len(), |next| start + 1 + next);
        if let Some(heading) = &lines[shown[start]].heading {
            screen = screen.section(prose::listed(heading));
        }
        screen = screen.rows(shown[start..after].iter().map(|&at| {
            (
                lines[at].name.clone(),
                titles[at].clone(),
                facts[at].clone(),
                lines[at].lead,
            )
        }));
        start = after;
    }
    (turned(screen, page, pages.len()), pages)
}

fn turned(screen: ScreenBuilder, page: usize, of: usize) -> ScreenBuilder {
    if of < 2 {
        return screen;
    }
    screen
        .page_turns(PREVIOUS, NEXT)
        .page_position(short(page + 1), short(of))
}

/// How many games of a file fit on a page. Every row is a line for the name
/// and one for the facts, so that any page can be found in the list on the
/// shelf without reading the ones before it.
pub fn per_page(context: &Context, rest: &Screen) -> usize {
    let rows = [(None, "X", "X"); MOST_ROWS];
    context
        .paginate_rows_in_sections_under(&rows, false, Position::AtTheFoot, rest)
        .first()
        .map_or(1, Vec::len)
        .max(1)
}

impl App {
    /// The top of the list of games in a file.
    fn file_head(title: &str) -> ScreenBuilder {
        ScreenBuilder::new("chess-file")
            .top_bar(prose::listed(title))
            .top_bar_action(FIND, "Find")
            .top_bar_action(REMOVE, "Remove")
            .owns_back(true)
    }

    fn found_head(search: &Search) -> ScreenBuilder {
        let words = kobo_sdk::drawable(&search.words).into_owned();
        let count = u32::try_from(search.hits.len()).unwrap_or(u32::MAX);
        let said = if search.hits.is_empty() {
            format!("No player, event or year here has \u{201c}{words}\u{201d} in it.")
        } else if search.hits.len() >= MAX_HITS {
            format!("The first {} with \u{201c}{words}\u{201d}", games(count))
        } else {
            format!("{} with \u{201c}{words}\u{201d}", games(count))
        };
        ScreenBuilder::new("chess-found")
            .top_bar("Find")
            .top_bar_action(FIND, "Change")
            .owns_back(true)
            .secondary(said)
    }

    /// How many games there are to a page of the open file's list.
    pub fn rows_of_file(context: &Context) -> usize {
        per_page(context, &Self::file_head(NAME).build())
    }

    fn rows_of_found(context: &Context, search: &Search) -> usize {
        per_page(context, &Self::found_head(search).build())
    }

    fn home_lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        if let Some(place) = self.library.last() {
            let within = match &place.source {
                Source::Book(key) => Book::named(key).map(|book| book.title.to_owned()),
                Source::File(id) => self.library.file(*id).map(|file| file.title.clone()),
            };
            lines.push(Line {
                heading: Some("Continue".to_owned()),
                name: CONTINUE.to_owned(),
                title: place.name.clone(),
                facts: within.unwrap_or_default(),
                lead: Glyph::Bookmark.into(),
            });
        }
        for (index, book) in BOOKS.iter().enumerate() {
            lines.push(Line {
                heading: (index == 0).then(|| "Books".to_owned()),
                name: format!("open-{}", book.key),
                title: book.title.to_owned(),
                facts: format!("{}, {}", book.author, book.year),
                lead: Glyph::Book.into(),
            });
        }
        for (index, file) in self.library.files.iter().enumerate() {
            lines.push(Line {
                heading: (index == 0).then(|| "Your files".to_owned()),
                name: format!("file-{}", file.id),
                title: file.title.clone(),
                facts: games(file.games),
                lead: Glyph::BoardPieces.into(),
            });
        }
        lines
    }

    fn home_head(&self) -> ScreenBuilder {
        let screen = ScreenBuilder::new("chess-home")
            .top_bar(NAME)
            .top_bar_action(HELP, "How to use");
        let screen = self.noticed(screen);
        match self.arrivals.busy_with() {
            Some(title) => {
                screen.secondary(prose::listed(&format!("Adding \u{201c}{title}\u{201d}")))
            }
            None => screen,
        }
    }

    /// Until there is a file, the page says how one gets here.
    fn home_foot(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if self.library.files.is_empty() {
            screen
                .section("Your files")
                .text("To read your own PGN files here, type this on your computer:")
                .command(SEND)
        } else {
            screen
        }
    }

    /// The first screen, and how many pages it has.
    pub fn home_screen(&self, context: &Context) -> (Screen, usize) {
        let rest = self.home_foot(self.home_head()).build();
        let (screen, pages) = listed(context, self.home_head(), &rest, &self.home_lines(), |_| {
            self.home_page
        });
        let last = self.home_page + 1 >= pages.len();
        let screen = if last { self.home_foot(screen) } else { screen };
        (screen.build(), pages.len().max(1))
    }

    /// The bookmark in a list is at the game the owner is in.
    fn marked(&self, source: &Source) -> Option<u32> {
        self.library.place(source).map(|place| place.game)
    }

    fn book_lines(&self, book: &Book, items: &[Item]) -> Vec<Line> {
        let place = self
            .marked(&Source::Book(book.key.to_owned()))
            .and_then(|game| usize::try_from(game).ok());
        items
            .iter()
            .map(|item| {
                let here =
                    place.is_some_and(|game| (item.first..item.first + item.count).contains(&game));
                let lead = if here {
                    Glyph::Bookmark
                } else if item.game {
                    Glyph::BoardPieces
                } else {
                    Glyph::Book
                };
                Line {
                    heading: item.heading.clone(),
                    name: format!("game-{}", item.first),
                    title: item.title.clone(),
                    facts: item.facts.clone(),
                    lead: lead.into(),
                }
            })
            .collect()
    }

    fn book_screen(
        &self,
        context: &Context,
        open: &Collection,
        book: &Book,
        items: &[Item],
    ) -> (Screen, Vec<Vec<usize>>) {
        let head = || {
            ScreenBuilder::new("chess-book")
                .top_bar(open.title.clone())
                .owns_back(true)
        };
        let at = usize::try_from(open.at).unwrap_or(0);
        let (screen, pages) = listed(
            context,
            head(),
            &head().build(),
            &self.book_lines(book, items),
            |pages| {
                pages
                    .iter()
                    .rposition(|page| page.first().is_some_and(|row| items[*row].first <= at))
                    .unwrap_or(0)
            },
        );
        (screen.build(), pages)
    }

    /// Rows of games in a file, each with its number in the file.
    fn game_rows<'a>(
        &self,
        context: &Context,
        source: &Source,
        screen: ScreenBuilder,
        rows: impl Iterator<Item = (u32, &'a Entry)>,
    ) -> ScreenBuilder {
        let place = self.marked(source);
        let clamped = |text: &str| context.clamped_row(&prose::listed(text), 1, false);
        screen.rows(rows.map(|(index, entry)| {
            let lead = if place == Some(index) {
                RowLead::Icon(Glyph::Bookmark)
            } else {
                RowLead::Number(u16::try_from(index + 1).unwrap_or(u16::MAX))
            };
            (
                format!("game-{index}"),
                clamped(&entry.name()),
                clamped(&entry.facts()),
                lead,
            )
        }))
    }

    pub fn list_screen(&self, context: &Context, open: &Collection) -> Screen {
        if let Some(failed) = open.failed {
            let head = match open.kind {
                Kind::File { .. } => ScreenBuilder::new("chess-file")
                    .top_bar(prose::listed(&open.title))
                    .top_bar_action(REMOVE, "Remove"),
                Kind::Book { .. } => ScreenBuilder::new("chess-book").top_bar(open.title.clone()),
            };
            return self.asked(head.owns_back(true).text(failed)).build();
        }
        match &open.kind {
            Kind::Book { book, items, .. } => self.book_screen(context, open, book, items).0,
            Kind::File {
                count, first, rows, ..
            } => {
                let head = Self::file_head(&open.title);
                let each = Self::rows_of_file(context);
                let page = usize::try_from(open.at).unwrap_or(0) / each;
                if rows.is_empty() || usize::try_from(*first) != Ok(page * each) {
                    return head.activity("Opening the list of games", None).build();
                }
                let pages = usize::try_from(*count).unwrap_or(0).div_ceil(each);
                let shown = rows
                    .iter()
                    .take(each)
                    .enumerate()
                    .map(|(row, entry)| (first + u32::from(short(row)), entry));
                let screen = self.game_rows(context, &open.source(), head, shown);
                self.asked(turned(screen, page, pages)).build()
            }
        }
    }

    /// Asks before a file goes, if that is what was tapped.
    fn asked(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if !self.removing {
            return screen;
        }
        screen.confirm_loss(
            "Remove this file?",
            "It goes from this reader, with your place in it. The file on your computer stays.",
            (REMOVE_NOW, "Remove"),
            (KEEP, "Keep"),
        )
    }

    pub fn found_screen(&self, context: &Context, source: &Source, search: &Search) -> Screen {
        let each = Self::rows_of_found(context, search);
        let page = search.at / each;
        let shown = search
            .hits
            .iter()
            .skip(page * each)
            .take(each)
            .map(|(index, entry)| (*index, entry));
        let screen = self.game_rows(context, source, Self::found_head(search), shown);
        turned(screen, page, search.hits.len().div_ceil(each)).build()
    }

    /// The game to open the list at after a turn of the page, if there is a
    /// page to turn to.
    pub fn turned_list(&self, context: &Context, forward: bool) -> Option<u32> {
        let open = self.open.as_ref()?;
        match &open.kind {
            Kind::Book { book, items, .. } => {
                let (_, pages) = self.book_screen(context, open, book, items);
                let at = usize::try_from(open.at).ok()?;
                let page = pages
                    .iter()
                    .rposition(|page| page.first().is_some_and(|row| items[*row].first <= at))
                    .unwrap_or(0);
                let page = step(page, pages.len(), forward)?;
                let row = *pages.get(page)?.first()?;
                u32::try_from(items[row].first).ok()
            }
            Kind::File { count, .. } => {
                let each = Self::rows_of_file(context);
                let pages = usize::try_from(*count).ok()?.div_ceil(each);
                let page = step(usize::try_from(open.at).ok()? / each, pages, forward)?;
                u32::try_from(page * each).ok()
            }
        }
    }

    pub fn turned_found(context: &Context, search: &Search, forward: bool) -> Option<usize> {
        let each = Self::rows_of_found(context, search);
        let pages = search.hits.len().div_ceil(each);
        step(search.at / each, pages, forward).map(|page| page * each)
    }

    /// How to use the application, set as pages of a book so that all of it
    /// can be read at any size of text.
    pub fn help_screen(&self, context: &Context) -> (Screen, usize) {
        let head = || {
            ScreenBuilder::new("chess-help")
                .reading(true)
                .top_bar("How to use")
                .owns_back(true)
        };
        let metrics = context.metrics();
        let placed = head().page_turns(PREVIOUS, NEXT).page_position(1, 2);
        let pages = prose::pages(&help(), room_under(placed, false, &metrics), &metrics);
        let page = self.help_page.min(pages.len().saturating_sub(1));
        let mut screen = head();
        for paragraph in &pages[page] {
            screen = screen.rich_text_linking(
                paragraph.text.clone(),
                paragraph.spans(),
                SETTING,
                std::iter::empty::<(String, usize, usize)>(),
            );
        }
        (turned(screen, page, pages.len()).build(), pages.len())
    }
}

/// The page before or after `page`, if there is one.
pub fn step(page: usize, pages: usize, forward: bool) -> Option<usize> {
    if forward {
        (page + 1 < pages).then_some(page + 1)
    } else {
        page.checked_sub(1)
    }
}

fn help() -> Vec<Paragraph> {
    let mut words = Vec::new();
    let mut part = |heading: &str, paragraphs: &[&str]| {
        words.push(Paragraph::bold(heading));
        words.extend(paragraphs.iter().map(|text| Paragraph::plain(*text)));
    };
    part(
        "Reading a game",
        &[
            "Tap the right side of the page to make the next move and the left side to take it back. A long note takes several taps before the next move.",
            "Tap the middle of the board, or the top of the page, for the menu. From there you can read the whole game as text, turn the board round or guess the moves.",
            "An underlined move in the text begins another line of play. Tap it to see that line on the board. After its last move, the next tap leads back to the game.",
        ],
    );
    part(
        "Guessing the moves",
        &[
            "Choose a side in the menu. Tap a piece and then the square it goes to. The other side answers with the moves that were played.",
        ],
    );
    part(
        "Old names in the notes",
        &[
            "Moves are printed as Nf3 and O-O. Where a note only talks about a square or a piece, it may keep the words of the old books. There P is a pawn, Kt a knight and Q R P the pawn in front of the rook on the queen\u{2019}s side.",
            "In that way of writing, each player counts the rows from their own side. K 4 is e4 for White and e5 for Black.",
        ],
    );
    part(
        "Your own files",
        &["To read your own PGN files here, type this on your computer:"],
    );
    words.push(Paragraph::bold(SEND));
    words.push(Paragraph::plain(
        "A file can hold thousands of games. It can be up to 4\u{a0}MB.",
    ));
    for book in &BOOKS {
        words.push(Paragraph::bold(format!("{}, {}", book.title, book.year)));
        words.push(Paragraph::plain(format!(
            "{}. {}",
            book.author, book.source
        )));
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_only_turned_to_when_there_is_one() {
        assert_eq!(step(0, 3, false), None);
        assert_eq!(step(0, 3, true), Some(1));
        assert_eq!(step(2, 3, true), None);
        assert_eq!(step(2, 3, false), Some(1));
        assert_eq!(step(0, 0, true), None);
    }

    #[test]
    fn games_are_counted_in_words_that_agree() {
        assert_eq!(games(1), "1 game");
        assert_eq!(games(230), "230 games");
    }
}
