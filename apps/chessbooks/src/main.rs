//! Chess Books: annotated games played through on a board as wide as the
//! page, from two old books and from files the owner sends.

mod arrivals;
mod books;
mod chess;
mod fetch;
mod guess;
mod index;
mod library;
mod lists;
mod pgn;
mod prose;
mod reading;
mod seat;
mod table;
#[cfg(test)]
mod tests;
mod tree;

use arrivals::{Arrivals, News};
use books::Book;
use fetch::{Fetch, Fetched, Opening, Wanted};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::BannerLevel;
use library::{games_name, list_name, Library, Source};
use lists::{Collection, Kind, Search};
use std::process::ExitCode;
use table::Table;

const LIBRARY: &str = "library";
/// Where a library that would not read is put, so that writing a new one
/// does not lose it.
const DAMAGED: &str = "library.damaged";

const LIST_UNREAD: &str = "The list of games in this file could not be read. Remove the file and send it from your computer again.";
const GAME_UNREAD: &str =
    "That game could not be read. Remove the file and send it from your computer again.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Home,
    Help,
    /// The contents of a book or a file.
    List,
    Found,
    Game,
}

/// Something wrong with keeping the library.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Trouble {
    /// The last save failed, so what is on screen is not what is kept.
    Unsaved,
    /// The store did not answer with the library. Nothing is written while
    /// this lasts, because an empty list would replace the owner's own.
    Unread,
}

#[derive(Default)]
struct App {
    view: View,
    library: Library,
    /// Whether the store has answered for the library.
    ready: bool,
    trouble: Option<Trouble>,
    /// How many saves of the library are on their way to the store.
    saving: usize,
    arrivals: Arrivals,
    open: Option<Collection>,
    search: Option<Search>,
    fetch: Option<Fetch>,
    table: Option<Table>,
    /// The page of the menu over the board, while it is showing.
    menu: Option<usize>,
    /// The question before a file goes is showing.
    removing: bool,
    home_page: usize,
    help_page: usize,
    field: TextEntry,
    typing: bool,
    notice: Option<(BannerLevel, String)>,
}

impl App {
    fn save(&mut self, context: &mut Context) {
        if self.trouble == Some(Trouble::Unread) {
            return;
        }
        self.saving += 1;
        context.store().save(LIBRARY, self.library.encode());
    }

    /// Goes back to where the owner was, once the library is here.
    fn begin(&mut self, context: &mut Context) {
        self.ready = true;
        if self.library.open {
            self.resume(context);
        }
        if self.trouble != Some(Trouble::Unread) {
            // Files that belong to nothing are looked for before any new one
            // is written.
            context.shelf().list();
            self.arrivals.look(context);
        }
        self.show(context);
    }

    /// Opens a book or a file at the page of its list with game `at` on it.
    fn open_source(&mut self, source: &Source, at: u32) -> bool {
        let open = match source {
            Source::Book(key) => Book::named(key).map(|book| Collection::book(book, at)),
            Source::File(id) => self
                .library
                .file(*id)
                .map(|file| Collection::file(file, at)),
        };
        self.search = None;
        self.table = None;
        self.open = open;
        self.open.is_some()
    }

    /// Opens the last game at the move it was left at.
    fn resume(&mut self, context: &mut Context) {
        let Some(place) = self.library.last().cloned() else {
            return;
        };
        if self.open_source(&place.source, place.game) {
            let whole = |number: u32| usize::try_from(number).unwrap_or(usize::MAX);
            self.open_game(
                context,
                Opening {
                    index: place.game,
                    node: whole(place.node),
                    page: whole(place.page),
                    guessing: place.guessing,
                    ..Opening::default()
                },
            );
        }
    }

    /// Opens a book or a file at its list, where the owner last was in it.
    fn browse(&mut self, context: &mut Context, source: &Source) {
        let at = self.library.place(source).map_or(0, |place| place.game);
        if self.open_source(source, at) {
            self.show_list(context);
        }
    }

    /// Shows the open list, and asks for its page if that is not in memory.
    fn show_list(&mut self, context: &mut Context) {
        self.view = View::List;
        self.fetch = None;
        let each = Self::rows_of_file(context);
        let Some(Collection {
            at,
            failed: None,
            kind:
                Kind::File {
                    id,
                    count,
                    first,
                    rows,
                },
            ..
        }) = &self.open
        else {
            return;
        };
        let page = usize::try_from(*at).unwrap_or(0) / each;
        let start = u32::try_from(page * each).unwrap_or(0);
        let wanted = u32::try_from(each).unwrap_or(1);
        let there = wanted.min(count.saturating_sub(start));
        if *first != start || u32::try_from(rows.len()) != Ok(there) {
            self.fetch = Some(Fetch::page(context, *id, start, wanted));
        }
    }

    fn look_for(&mut self, context: &mut Context, words: &str) {
        let words = words.trim();
        let Some(Collection {
            kind: Kind::File { id, .. },
            ..
        }) = &self.open
        else {
            return;
        };
        if !words.is_empty() {
            self.fetch = Some(Fetch::search(context, *id, words.to_owned()));
            self.search = None;
            self.view = View::Found;
        }
    }

    /// Removes the open file and everything remembered about it.
    fn remove_file(&mut self, context: &mut Context) {
        self.removing = false;
        let Some(Source::File(id)) = self.open.as_ref().map(Collection::source) else {
            return;
        };
        self.fetch = None;
        self.library.remove(id);
        // The library goes first. A file it no longer names is cleared at the
        // next start, but one it names and that is gone cannot be opened.
        self.save(context);
        context.shelf().remove(games_name(id));
        context.shelf().remove(list_name(id));
        self.go_home();
    }

    fn go_home(&mut self) {
        self.view = View::Home;
        self.open = None;
        self.search = None;
        self.fetch = None;
        self.home_page = 0;
    }

    /// Goes up one level. The shelf is the top, and Back there leaves.
    fn back(&mut self, context: &mut Context) {
        if self.removing {
            self.removing = false;
            return;
        }
        match self.view {
            View::Home => context.exit(),
            View::Help | View::List => self.go_home(),
            View::Found => {
                self.search = None;
                self.show_list(context);
            }
            View::Game => self.back_from_game(context),
        }
    }

    /// Page buttons and taps at the sides of a page both come here. Says
    /// whether anything changed.
    fn turn(&mut self, context: &mut Context, forward: bool) -> bool {
        if self.typing || self.removing || !self.ready {
            return false;
        }
        match self.view {
            View::Home => {
                let (_, pages) = self.home_screen(context);
                step_to(&mut self.home_page, pages, forward)
            }
            View::Help => {
                let (_, pages) = self.help_screen(context);
                step_to(&mut self.help_page, pages, forward)
            }
            View::List => {
                let Some(at) = self.turned_list(context, forward) else {
                    return false;
                };
                if let Some(open) = &mut self.open {
                    open.at = at;
                }
                self.show_list(context);
                // The page of a file is drawn when it has been read, so that
                // a turn is one change of the screen and not two.
                self.fetch.is_none()
            }
            View::Found => {
                let Some(search) = &mut self.search else {
                    return false;
                };
                let turned = Self::turned_found(context, search, forward);
                if let Some(at) = turned {
                    search.at = at;
                }
                turned.is_some()
            }
            View::Game => self.turn_game(context, forward),
        }
    }

    /// Runs a named control or opens the row that was tapped. Says whether
    /// anything changed.
    fn tapped(&mut self, context: &mut Context, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        if self.view == View::Game {
            return self.tapped_game(context, action);
        }
        if is(lists::KEEP) {
            self.removing = false;
        } else if is(lists::REMOVE_NOW) {
            self.remove_file(context);
        } else if self.removing {
            return false;
        } else if is(lists::REMOVE) {
            self.removing = true;
        } else if is(lists::HELP) {
            self.view = View::Help;
            self.help_page = 0;
        } else if is(lists::FIND) {
            self.typing = true;
            self.field.open();
        } else if is(lists::CLOSE_NOTICE) {
            self.notice = None;
        } else if is(lists::RETRY) {
            self.save(context);
            return false;
        } else if is(lists::CONTINUE) {
            self.resume(context);
            // A game in a file is drawn when it has been read.
            return self.table.is_some();
        } else {
            return self.row_tapped(context, action);
        }
        true
    }

    fn row_tapped(&mut self, context: &mut Context, action: ActionId) -> bool {
        let is = |name: String| action == action_id(&name);
        if self.view == View::Home {
            let chosen = books::BOOKS
                .iter()
                .find(|book| is(format!("open-{}", book.key)))
                .map(|book| Source::Book(book.key.to_owned()))
                .or_else(|| {
                    self.library
                        .files
                        .iter()
                        .find(|file| is(format!("file-{}", file.id)))
                        .map(|file| Source::File(file.id))
                });
            if let Some(source) = &chosen {
                self.browse(context, source);
            }
            return chosen.is_some() && self.fetch.is_none();
        }
        let game = |index: &u32| is(format!("game-{index}"));
        let index = match (&self.search, &self.open) {
            (Some(search), _) if self.view == View::Found => {
                search.hits.iter().map(|(index, _)| *index).find(game)
            }
            (_, Some(open)) if self.view == View::List => match &open.kind {
                Kind::Book { items, .. } => items
                    .iter()
                    .filter_map(|item| u32::try_from(item.first).ok())
                    .find(game),
                Kind::File { first, rows, .. } => {
                    (*first..).zip(rows).map(|(index, _)| index).find(game)
                }
            },
            _ => None,
        };
        let Some(index) = index else {
            return false;
        };
        self.open_at(context, index);
        self.table.is_some()
    }

    /// Does what came of a question to the shelf about an open file.
    fn fetched(&mut self, context: &mut Context, fetched: Fetched) {
        match fetched {
            Fetched::Waiting(fetch) => {
                self.fetch = Some(fetch);
                return;
            }
            Fetched::Page {
                first: start,
                rows: read,
            } => {
                if let Some(Collection {
                    kind: Kind::File { first, rows, .. },
                    ..
                }) = &mut self.open
                {
                    *first = start;
                    *rows = read;
                }
            }
            Fetched::Search(search) => self.search = Some(search),
            Fetched::Game(opening) => self.seat_from_file(context, &opening),
            Fetched::Failed(wanted) => {
                let game = matches!(wanted, Wanted::Entry(_) | Wanted::Game(_));
                if let Some(open) = &mut self.open {
                    open.failed = Some(if game { GAME_UNREAD } else { LIST_UNREAD });
                }
                self.search = None;
                self.table = None;
                self.view = View::List;
                self.library.open = false;
                self.save(context);
            }
        }
        self.show(context);
    }

    /// Does what the arrival of files asks for. Only the shelf is redrawn for
    /// it, never a page somebody is reading.
    fn heed(&mut self, context: &mut Context, news: News, was: Option<&str>) {
        let told = match news {
            News::Save => {
                self.save(context);
                false
            }
            News::Finished => self.report(),
            News::Nothing | News::Started => false,
        };
        let busy = self.arrivals.busy_with();
        if (told || busy.as_deref() != was) && self.view == View::Home && !self.typing {
            self.show(context);
        }
    }

    /// Says what came of the files that were waiting, if there were any.
    fn report(&mut self) -> bool {
        let added = std::mem::take(&mut self.arrivals.added);
        let problems = std::mem::take(&mut self.arrivals.problems);
        if let Some((first, others)) = problems.split_first() {
            let text = match others.len() {
                0 => first.clone(),
                1 => format!("{first} One more file has a problem too."),
                more => format!("{first} {more} more files have a problem too."),
            };
            self.notice = Some((BannerLevel::Error, text));
        } else if let Some((first, others)) = added.split_first() {
            let text = if others.is_empty() {
                format!("Added \u{201c}{first}\u{201d}.")
            } else {
                format!("Added \u{201c}{first}\u{201d} and {} more.", others.len())
            };
            self.notice = Some((BannerLevel::Success, text));
        } else {
            return false;
        }
        true
    }

    /// What is wrong, or what has just arrived, above the shelf.
    fn noticed(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match (self.trouble, &self.notice) {
            (Some(Trouble::Unsaved), _) => screen
                .banner(
                    BannerLevel::Error,
                    "Your place could not be saved. The reader may be full.",
                )
                .banner_action(lists::RETRY, "Try again"),
            (Some(Trouble::Unread), _) => screen.banner(
                BannerLevel::Error,
                "The list of your files could not be read, so nothing will be saved. Close Chess Books and open it again.",
            ),
            (None, Some((level, text))) => screen
                .banner(*level, kobo_sdk::drawable(text))
                .banner_action(lists::CLOSE_NOTICE, "Close"),
            (None, None) => screen,
        }
    }

    fn come_back(&mut self, context: &mut Context) {
        if !self.ready {
            return;
        }
        // The text size may have been changed in Settings meanwhile.
        if let Some(table) = &mut self.table {
            table.settle(context);
        }
        if self.view == View::List {
            self.show_list(context);
        }
        if self.trouble != Some(Trouble::Unread) {
            self.arrivals.look(context);
        }
        self.show(context);
    }

    fn show(&self, context: &mut Context) {
        let screen = self.screen(context);
        context.set_screen(screen);
    }

    fn screen(&self, context: &Context) -> Screen {
        let waiting = |name: &str, title: String, doing: &str| {
            ScreenBuilder::new(name)
                .top_bar(title)
                .owns_back(true)
                .activity(doing, None)
                .build()
        };
        if !self.ready {
            return ScreenBuilder::new("chess-opening")
                .top_bar(lists::NAME)
                .activity("Opening your books", None)
                .build();
        }
        if self.typing {
            return ScreenBuilder::new("chess-find")
                .top_bar("Find")
                .owns_back(true)
                .text_entry(&self.field, "Player, event or year", "Find")
                .build();
        }
        let title = self
            .open
            .as_ref()
            .map_or_else(|| lists::NAME.to_owned(), |open| prose::listed(&open.title));
        match (self.view, &self.open) {
            (View::Help, _) => self.help_screen(context).0,
            (View::List, Some(open)) => self.list_screen(context, open),
            (View::Found, Some(open)) => {
                if let Some(search) = &self.search {
                    self.found_screen(context, &open.source(), search)
                } else {
                    let doing = format!("Looking through {}", lists::games(open.count()));
                    waiting("chess-finding", title, &doing)
                }
            }
            (View::Game, Some(_)) => match &self.table {
                Some(table) => {
                    let turned = table
                        .guess
                        .as_ref()
                        .map_or(self.library.turned, |guess| guess.tally.black);
                    table.screen(context, turned, self.menu)
                }
                None => waiting("chess-game-opening", title, "Opening the game"),
            },
            _ => self.home_screen(context).0,
        }
    }
}

/// Turns a page that is kept as a number. Says whether there was one to turn
/// to.
fn step_to(page: &mut usize, pages: usize, forward: bool) -> bool {
    let next = lists::step((*page).min(pages.saturating_sub(1)), pages, forward);
    if let Some(next) = next {
        *page = next;
    }
    next.is_some()
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(LIBRARY);
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != LIBRARY || self.ready {
            return;
        }
        match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => {
                if let Some(library) = Library::decode(&bytes) {
                    self.library = library;
                } else {
                    context.store().save(DAMAGED, bytes);
                    self.notice = Some((
                        BannerLevel::Error,
                        "The list of your files was damaged. Send them from your computer again."
                            .to_owned(),
                    ));
                }
            }
            StoreResult::Loaded { value: None, .. } => {}
            _ => self.trouble = Some(Trouble::Unread),
        }
        self.begin(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != LIBRARY {
            return;
        }
        self.saving = self.saving.saturating_sub(1);
        let kept = matches!(result, StoreResult::Saved { .. });
        let was = self.trouble;
        self.trouble = (!kept).then_some(Trouble::Unsaved);
        // Only the last of several saves says what is in the store now.
        if self.saving == 0 && self.arrivals.is_saving() {
            let busy = self.arrivals.busy_with();
            let news = self.arrivals.saved(context, &mut self.library, kept);
            self.heed(context, news, busy.as_deref());
        }
        if was != self.trouble && self.view == View::Home && !self.typing {
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(fetch) = self.fetch.take_if(|fetch| fetch.is_for(name)) {
            let fetched = fetch.answered(context, result);
            self.fetched(context, fetched);
        } else if self.arrivals.is_for(name) {
            let busy = self.arrivals.busy_with();
            let news = self.arrivals.on_shelf(context, &mut self.library, &result);
            self.heed(context, news, busy.as_deref());
        }
    }

    /// The list of what is on the shelf, asked for once at the start.
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        let StoreResult::Shelf(files) = result else {
            return;
        };
        for (name, _) in files {
            if self.library.is_stray(&name) && !self.arrivals.is_writing(&name) {
                context.shelf().remove(name);
            }
        }
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.come_back(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.come_back(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        // Nothing is drawn when nothing moved: a flash with the same page
        // under it looks like a turn that lost the place.
        if self.turn(context, forward) {
            self.show(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.typing {
            match self.field.handle(action) {
                Some(Typing::Submitted(text)) => {
                    self.typing = false;
                    self.look_for(context, &text);
                }
                Some(Typing::Changed) => {}
                _ => {
                    self.field.close();
                    self.typing = false;
                }
            }
            self.show(context);
            return;
        }
        if !self.ready {
            if action == ActionId::BACK {
                context.exit();
            }
            return;
        }
        let is = |names: [&str; 2]| names.iter().any(|name| action == action_id(name));
        let changed = if is([lists::NEXT, reading::NEXT]) {
            self.turn(context, true)
        } else if is([lists::PREVIOUS, reading::PREVIOUS]) {
            self.turn(context, false)
        } else if action == ActionId::BACK {
            let leaving = self.view == View::Home;
            self.back(context);
            !leaving
        } else {
            self.tapped(context, action)
        };
        if changed {
            self.show(context);
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("chessbooks", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-chessbooks: {error}");
            ExitCode::FAILURE
        }
    }
}
