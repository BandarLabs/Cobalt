//! Characters: who is who in a long novel, as far as the owner has read.
//!
//! Everything on screen is what somebody who has finished one chapter knows.
//! `cast.rs` holds that line: a name or a description cannot be read out of a
//! list without saying how far the owner is.

mod books;
mod cast;
mod extract;
mod flow;
mod keep;
mod library;
mod novel;
mod paged;
mod pages;
mod print;
mod screens;
mod sent;
mod sheet;

use books::{Book, Who};
use cast::{clean, Cast, Person, MAX_ABOUT, MAX_CHAPTER, MAX_NAME, MAX_NOTE, MAX_PEOPLE};
use keep::{Keeper, Open, Place, PLACE_KEY};
use kobo_sdk::exports::{Export, Format};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, Context, KoboApp, Navigator, StoreResult, TaskId, TaskOutcome,
};
use library::Library;
use std::collections::VecDeque;
use std::process::ExitCode;

/// How the owner's own lists stand between being asked for and being whole.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Load {
    #[default]
    Place,
    /// Asking which records there are.
    Keys,
    /// The books still to be read, the first of them asked for.
    Books(VecDeque<String>),
    Ready,
    /// The reader refused to say. Nothing is written until it does, or an
    /// empty list on screen would replace a real one.
    Refused(String),
}

/// The screens over the books.
#[derive(Clone, Debug, Eq, PartialEq)]
enum View {
    Shelf,
    /// Every novel in the app by title, everybody who wrote one, or the
    /// novels of one of them.
    Titles,
    Authors,
    Author(String),
    Search(String),
    /// Every book the owner is in or made, when the front page has not the
    /// room for them.
    Mine,
    Cast(String),
    Person(String, Who),
    /// Saying how far has been read: the parts of the book, or the chapters
    /// of one of them.
    Where {
        book: String,
        part: Option<usize>,
    },
    Find {
        book: String,
        words: String,
    },
    NewPerson {
        book: String,
        name: String,
        about: String,
    },
    NewBook {
        title: String,
        author: String,
    },
    Sent,
}

/// What the keyboard is open for.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Ask {
    Novel,
    Find(String),
    Chapter(String),
    NewName,
    NewAbout,
    NewTitle,
    NewAuthor,
    Title(String),
    Name(String, Who),
    OtherName(String, Who),
    About(String, Who),
    Note(String, Who),
}

/// What removing is waiting for a yes about.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Removing {
    #[default]
    Nothing,
    Book,
    Person,
}

/// The page to open when the one the owner is at has to be looked for.
const WHERE_THEY_ARE: usize = usize::MAX;
/// Said when what was typed is not a chapter.
const CHAPTER_WORDS: &str = "A chapter is a number up to 999.";
const CLOSED: &str = "What you wrote about this book could not be read, so nothing new is \
                      saved with it. What is left of it is untouched.";
const TOO_MUCH: &str = "There is too much written about this book to save any more.";

fn too_many_books() -> String {
    format!(
        "There is room for {} books of your own. Remove one to add another.",
        books::MAX_OWN
    )
}

#[derive(Default)]
struct App {
    library: Library,
    /// The novels of the library that have been opened, and the owner's own.
    books: Vec<Book>,
    press: print::Desk,
    load: Load,
    keeper: Keeper,
    place: Place,
    /// The place was there and could not be read, so every book is back at
    /// its start.
    place_lost: bool,
    nav: Option<Navigator<View>>,
    entry: TextEntry,
    ask: Option<Ask>,
    menu_open: bool,
    removing: Removing,
    /// The page of whatever is on screen, other than a cast.
    page: usize,
    /// The pages of the screens under this one, to go back to.
    trail: Vec<usize>,
    /// The letter a list is to be opened at.
    jump: Option<char>,
    /// How many pages the screen came to, for the page turns to stop at.
    page_count: usize,
    sent: sent::Inbox,
    export: Option<Export>,
    /// What the last step did, said once.
    done: Option<String>,
}

impl App {
    fn new() -> Self {
        Self {
            // With the file damaged there are still the ten and the owner's.
            library: Library::bundled().unwrap_or_default(),
            books: books::shipped(),
            ..Self::default()
        }
    }

    fn view(&self) -> &View {
        self.nav.as_ref().map_or(&View::Shelf, |nav| nav.current())
    }

    fn open(&mut self, view: View) {
        self.trail.push(std::mem::take(&mut self.page));
        self.jump = None;
        self.menu_open = false;
        self.nav
            .get_or_insert_with(|| Navigator::new(View::Shelf))
            .push(view);
    }

    fn change_view(&mut self, view: View) {
        if let Some(nav) = &mut self.nav {
            if nav.can_go_back() {
                nav.replace(view);
            }
        }
    }

    fn back(&mut self) {
        self.menu_open = false;
        self.jump = None;
        self.page = self.trail.pop().unwrap_or(0);
        if let Some(nav) = &mut self.nav {
            let _root = nav.back();
        }
    }

    fn home(&mut self) {
        self.page = 0;
        self.jump = None;
        self.trail.clear();
        self.menu_open = false;
        self.nav = None;
    }

    fn is_ready(&self) -> bool {
        self.load == Load::Ready
    }

    fn book(&self, id: &str) -> Option<&Book> {
        self.books.iter().find(|book| book.id == id)
    }

    /// Opens a book's cast from wherever the owner is.
    fn open_book(&mut self, id: &str) {
        self.home();
        self.open_from_here(id);
    }

    /// Opens a book over the list it was chosen from, to come back to.
    fn open_from_here(&mut self, id: &str) {
        self.fetch(id);
        self.place.opened(id);
        self.place.page = 0;
        self.open(View::Cast(id.to_owned()));
    }

    /// Goes back to the cast under this screen.
    fn return_to_book(&mut self, id: &str) {
        while *self.view() != View::Cast(id.to_owned()) {
            if *self.view() == View::Shelf {
                self.open_book(id);
                return;
            }
            self.back();
        }
        self.place.page = 0;
    }

    /// Unpacks a novel of the library the first time it is wanted.
    fn fetch(&mut self, id: &str) {
        let held = self.books.iter().position(|book| book.id == id);
        if held.is_some_and(|at| self.books[at].is_told() || self.books[at].is_own()) {
            return;
        }
        let Some(list) = self.library.list(id) else {
            return;
        };
        match held {
            Some(at) => self.books[at].add_told(list),
            None => self.books.push(Book::from_library(id.to_owned(), list)),
        }
    }

    /// Notes the last chapter finished. Going back takes away what later
    /// chapters had told, as it would for somebody reading the book again.
    fn set_read(&mut self, id: &str, chapter: u16) {
        let last = self.book(id).map_or(0, |book| book.cast().last_chapter());
        let chapter = chapter.min(last);
        if chapter == 0 {
            self.place.read.remove(id);
        } else {
            self.place.read.insert(id.to_owned(), chapter);
        }
        self.place.page = 0;
    }

    /// Changes the owner's part of a book and puts it down to be written.
    /// Returns whether it was: a change that cannot be kept is taken back and
    /// said to be.
    fn change(&mut self, id: &str, change: impl FnOnce(&mut Book)) -> bool {
        let Some(book) = self.books.iter_mut().find(|book| book.id == id) else {
            return false;
        };
        if book.closed {
            self.done = Some(CLOSED.to_owned());
            return false;
        }
        let before = book.clone();
        change(book);
        if *book == before {
            return true;
        }
        if let Ok(record) = book.record() {
            self.keeper.put(books::record_key(id), record);
            true
        } else {
            *book = before;
            self.done = Some(TOO_MUCH.to_owned());
            false
        }
    }

    fn change_person(&mut self, id: &str, who: Who, change: impl FnOnce(&mut Person)) {
        self.change(id, |book| {
            if let Some(person) = book.own.people.get_mut(who.index).filter(|_| who.own) {
                change(person);
            }
        });
    }

    /// Writes whatever is waiting, one record at a time.
    fn flush(&mut self, context: &mut Context) {
        if !self.is_ready() {
            return;
        }
        let person = |id: &str, who: Who| Open::Person {
            book: id.to_owned(),
            own: who.own,
            key: self.book(id).map_or("", |book| book.key(who)).to_owned(),
        };
        self.place.open = match self.view() {
            View::Cast(id) | View::Where { book: id, .. } | View::NewPerson { book: id, .. } => {
                Open::Book(id.clone())
            }
            View::Person(id, who) => person(id, *who),
            View::Find { book, words } => Open::Find {
                book: book.clone(),
                words: words.clone(),
            },
            _ => Open::Nothing,
        };
        if let Ok(bytes) = self.place.encode() {
            self.keeper.set_place(bytes);
        }
        if let Some((key, bytes)) = self.keeper.next() {
            match bytes {
                Some(bytes) => context.store().save(key, bytes),
                None => context.store().forget(key),
            }
        }
    }

    fn show(&mut self, context: &mut Context) {
        let screen = self.screen(context);
        // After the screen, because drawing it settles which page is open.
        self.flush(context);
        context.set_screen(screen);
    }

    fn start_loading(&mut self, context: &mut Context) {
        self.load = Load::Place;
        context.store().load(PLACE_KEY);
    }

    fn read_next(&mut self, context: &mut Context) {
        let Load::Books(left) = &self.load else {
            return;
        };
        if let Some(id) = left.front() {
            context.store().load(books::record_key(id));
            return;
        }
        self.load = Load::Ready;
        let read: Vec<String> = self.place.read.keys().cloned().collect();
        for id in read {
            self.fetch(&id);
        }
        self.restore_place();
        self.look_for_sent(context);
    }

    /// Takes the owner's part of the book that was asked for.
    fn take_book(&mut self, id: &str, value: Result<Option<Vec<u8>>, String>) {
        let bytes = match value {
            Ok(None) => return,
            Ok(Some(bytes)) => Some(bytes),
            Err(_) => None,
        };
        if !books::is_own_id(id) {
            self.fetch(id);
        }
        let known = self.books.iter().position(|book| book.id == id);
        let index = known.unwrap_or_else(|| {
            self.books
                .push(Book::of_their_own(id.to_owned(), Cast::default()));
            self.books.len() - 1
        });
        let book = &mut self.books[index];
        let whole = bytes.is_some_and(|bytes| book.restore(&bytes).is_ok());
        book.closed = !whole;
    }

    /// Opens the screen the owner left, if what it showed is still there.
    fn restore_place(&mut self) {
        let (id, then) = match self.place.open.clone() {
            Open::Nothing => return,
            Open::Book(book) => (book, None),
            Open::Person { book, own, key } => {
                let read = self.place.chapter(&book);
                let who = self.book(&book).and_then(|found| {
                    found
                        .find(own, &key)
                        .filter(|who| found.known_person(*who, read).is_some())
                });
                let then = who.map(|who| View::Person(book.clone(), who));
                (book, then)
            }
            Open::Find { book, words } => {
                let then = View::Find {
                    book: book.clone(),
                    words,
                };
                (book, Some(then))
            }
        };
        self.fetch(&id);
        if self.listed(&id) {
            self.open(View::Cast(id));
            if let Some(view) = then {
                self.open(view);
            }
        }
    }

    /// Whether a book can be opened. One of the owner's own that could not be
    /// read has nothing in it to open.
    fn listed(&self, id: &str) -> bool {
        self.book(id)
            .is_some_and(|book| !(book.is_own() && book.closed))
    }

    fn type_into(&mut self, ask: Ask, initial: impl Into<String>) {
        self.entry = if matches!(ask, Ask::Chapter(_)) {
            TextEntry::new().numeric()
        } else {
            TextEntry::new()
        };
        self.entry.open_with(initial);
        self.ask = Some(ask);
        self.menu_open = false;
    }

    /// Says so when what was typed was longer than is kept. Losing the end of
    /// a note without a word would be found out much later.
    fn said_if_cut(&mut self, text: &str, most: usize) {
        if clean(text, usize::MAX).chars().count() > most {
            self.done = Some(format!("Only the first {most} characters are kept."));
        }
    }

    fn typed(&mut self, text: &str) {
        let Some(ask) = self.ask.take() else {
            return;
        };
        match ask {
            Ask::Novel => {
                let words = clean(text, MAX_NAME);
                if matches!(self.view(), View::Search(_)) {
                    self.page = 0;
                    self.change_view(View::Search(words));
                } else {
                    self.open(View::Search(words));
                }
            }
            Ask::Find(book) => {
                let view = View::Find {
                    book,
                    words: clean(text, MAX_NAME),
                };
                if matches!(self.view(), View::Find { .. }) {
                    self.page = 0;
                    self.change_view(view);
                } else {
                    self.open(view);
                }
            }
            Ask::Chapter(book) => match text.parse::<u16>() {
                Ok(chapter) if chapter <= MAX_CHAPTER => self.set_read(&book, chapter),
                _ => self.done = Some(CHAPTER_WORDS.to_owned()),
            },
            Ask::NewName | Ask::NewAbout => {
                if let View::NewPerson { book, name, about } = self.view().clone() {
                    let view = if ask == Ask::NewName {
                        let name = clean(text, MAX_NAME);
                        View::NewPerson { book, name, about }
                    } else {
                        self.said_if_cut(text, MAX_ABOUT);
                        let about = clean(text, MAX_ABOUT);
                        View::NewPerson { book, name, about }
                    };
                    self.change_view(view);
                }
            }
            Ask::NewTitle | Ask::NewAuthor => {
                if let View::NewBook { title, author } = self.view().clone() {
                    let text = clean(text, MAX_NAME);
                    self.change_view(if ask == Ask::NewTitle {
                        View::NewBook {
                            title: text,
                            author,
                        }
                    } else {
                        View::NewBook {
                            title,
                            author: text,
                        }
                    });
                }
            }
            Ask::Title(id) => {
                let title = clean(text, MAX_NAME);
                if !title.is_empty() {
                    self.change(&id, |book| book.own.title = title);
                }
            }
            Ask::Name(id, who) => {
                let read = self.place.chapter(&id);
                self.change_person(&id, who, |person| person.rename(read, text));
            }
            Ask::OtherName(id, who) => {
                let read = self.place.chapter(&id);
                let mut room = true;
                self.change_person(&id, who, |person| room = person.also_called(read, text));
                if !room {
                    self.done = Some("There is no room for another name.".to_owned());
                }
            }
            Ask::About(id, who) => {
                let read = self.place.chapter(&id);
                self.said_if_cut(text, MAX_ABOUT);
                self.change_person(&id, who, |person| person.describe(read, text));
            }
            Ask::Note(id, who) => {
                self.said_if_cut(text, MAX_NOTE);
                self.change(&id, |book| book.set_note(who, text));
            }
        }
    }

    /// Adds the person written in, as met in the chapter the owner is at.
    fn add_person(&mut self, id: &str, name: &str, about: &str) {
        let person = Person::new(self.place.chapter(id), name, about);
        let mut added = None;
        if self.change(id, |book| added = book.add(person)) {
            if let Some(who) = added {
                self.back();
                self.open(View::Person(id.to_owned(), who));
            } else {
                self.done = Some(format!("A book has room for {MAX_PEOPLE} people of yours."));
            }
        }
    }

    fn add_book(&mut self, title: &str, author: &str) {
        let Some(id) = books::new_id(&self.books) else {
            self.done = Some(too_many_books());
            return;
        };
        self.books
            .push(Book::of_their_own(id.clone(), Cast::default()));
        if self.change(&id, |book| {
            title.clone_into(&mut book.own.title);
            author.clone_into(&mut book.own.author);
        }) {
            self.open_book(&id);
        } else {
            self.books.retain(|book| book.id != id);
        }
    }

    fn remove_book(&mut self, id: &str) {
        let title = self
            .book(id)
            .map(|book| kobo_sdk::drawable(&book.cast().title).into_owned())
            .unwrap_or_default();
        self.books.retain(|book| book.id != id);
        self.place.forget(id);
        self.keeper.put(books::record_key(id), None);
        self.home();
        self.done = Some(format!("The list for {title} is removed."));
    }

    /// The controls over a book's cast. Returns whether this was one.
    fn act_on_cast(&mut self, id: &str, action: ActionId) -> bool {
        let read = self.place.chapter(id);
        let Some(book) = self.book(id) else {
            return false;
        };
        let (own, parts, last) = (
            book.is_own(),
            book.cast().parts.len(),
            book.cast().last_chapter(),
        );
        if action == action_id("on-one") && read < last {
            self.set_read(id, read + 1);
        } else if action == action_id("back-one") {
            self.set_read(id, read.saturating_sub(1));
        } else if action == action_id("where") {
            if parts == 0 {
                let initial = if read == 0 {
                    String::new()
                } else {
                    read.to_string()
                };
                self.type_into(Ask::Chapter(id.to_owned()), initial);
            } else {
                self.open(View::Where {
                    book: id.to_owned(),
                    part: (parts == 1).then_some(0),
                });
                self.page = WHERE_THEY_ARE;
            }
        } else if action == action_id("find") {
            self.type_into(Ask::Find(id.to_owned()), "");
        } else if action == action_id("sort") {
            self.place.by_meeting = !self.place.by_meeting;
            self.place.page = 0;
        } else if action == action_id("add-person") {
            self.open(View::NewPerson {
                book: id.to_owned(),
                name: String::new(),
                about: String::new(),
            });
        } else if own && action == action_id("edit-title") {
            let title = book.own.title.clone();
            self.type_into(Ask::Title(id.to_owned()), title);
        } else if own && action == action_id("copy") {
            self.save_a_copy(id);
        } else if own && action == action_id("remove") {
            self.removing = Removing::Book;
        } else {
            return self.open_person(id, read, action);
        }
        self.menu_open = false;
        true
    }

    /// The controls over the front page and the lists of novels.
    fn act_on_novels(&mut self, action: ActionId) {
        for (name, view) in [
            ("authors", View::Authors),
            ("titles", View::Titles),
            ("mine", View::Mine),
            (
                "add-book",
                View::NewBook {
                    title: String::new(),
                    author: String::new(),
                },
            ),
        ] {
            if action == action_id(name) {
                self.open(view);
                return;
            }
        }
        if action == action_id("search") {
            self.type_into(Ask::Novel, "");
            return;
        }
        if *self.view() == View::Authors {
            let chosen = self
                .library
                .authors()
                .into_iter()
                .enumerate()
                .find(|(number, _)| action == action_id(&format!("author-{number}")));
            if let Some((_, author)) = chosen {
                self.open(View::Author(author.filed));
                return;
            }
        }
        if let Some(letter) =
            ('A'..='Z').find(|letter| action == action_id(&pages::letter_action(*letter)))
        {
            self.jump = Some(letter);
            return;
        }
        let chosen = self
            .books
            .iter()
            .map(|book| &book.id)
            .filter(|id| self.listed(id))
            .chain(self.library.novels.iter().map(|novel| &novel.id))
            .find(|id| action == action_id(&screens::book_action(id)))
            .cloned();
        if let Some(id) = chosen {
            self.open_from_here(&id);
        }
    }

    /// Opens whoever was tapped. Only people already met are looked through,
    /// so no name can be reached before its chapter.
    fn open_person(&mut self, id: &str, read: u16, action: ActionId) -> bool {
        let who = self.book(id).and_then(|book| {
            book.known(read)
                .into_iter()
                .map(|(who, _)| who)
                .find(|who| action == action_id(&screens::person_action(*who)))
        });
        if let Some(who) = who {
            self.open(View::Person(id.to_owned(), who));
        }
        who.is_some()
    }

    fn act_on_person(&mut self, id: &str, who: Who, action: ActionId) -> bool {
        let read = self.place.chapter(id);
        let Some(book) = self.book(id) else {
            return false;
        };
        let Some(known) = book.known_person(who, read) else {
            return false;
        };
        if action == action_id("note") {
            let note = book.note(who).to_owned();
            self.type_into(Ask::Note(id.to_owned(), who), note);
        } else if action == action_id("clear-note") {
            self.change(id, |book| book.set_note(who, ""));
        } else if who.own && action == action_id("edit-name") {
            let name = known.name.to_owned();
            self.type_into(Ask::Name(id.to_owned(), who), name);
        } else if who.own && action == action_id("edit-about") {
            let about = known.about.unwrap_or_default().to_owned();
            self.type_into(Ask::About(id.to_owned(), who), about);
        } else if who.own && action == action_id("add-name") {
            self.type_into(Ask::OtherName(id.to_owned(), who), "");
        } else if who.own && action == action_id("remove") {
            self.removing = Removing::Person;
        } else {
            return false;
        }
        self.menu_open = false;
        true
    }

    fn act_on_where(&mut self, id: &str, part: Option<usize>, action: ActionId) -> bool {
        let Some(cast) = self.book(id).map(Book::cast) else {
            return false;
        };
        let chosen = if action == action_id("not-started") {
            Some(0)
        } else if let Some(part) = part {
            let before = cast.before(part);
            let chapters = cast.parts.get(part).map_or(0, |part| part.chapters);
            (before + 1..=before + chapters)
                .find(|chapter| action == action_id(&format!("chapter-{chapter}")))
        } else {
            let part =
                (0..cast.parts.len()).find(|part| action == action_id(&format!("part-{part}")));
            match part {
                Some(part) if cast.stands_alone(part) => Some(cast.before(part) + 1),
                Some(part) => {
                    self.open(View::Where {
                        book: id.to_owned(),
                        part: Some(part),
                    });
                    self.page = WHERE_THEY_ARE;
                    return true;
                }
                None => None,
            }
        };
        if let Some(chapter) = chosen {
            self.set_read(id, chapter);
            self.return_to_book(id);
        }
        chosen.is_some()
    }

    fn act_on_new(&mut self, action: ActionId) -> bool {
        match self.view().clone() {
            View::NewPerson { book, name, about } => {
                if action == action_id("new-name") {
                    self.type_into(Ask::NewName, name);
                } else if action == action_id("new-about") {
                    self.type_into(Ask::NewAbout, about);
                } else if action == action_id("new-add") && !name.is_empty() {
                    self.add_person(&book, &name, &about);
                } else {
                    return false;
                }
            }
            View::NewBook { title, author } => {
                if action == action_id("new-title") {
                    self.type_into(Ask::NewTitle, title);
                } else if action == action_id("new-author") {
                    self.type_into(Ask::NewAuthor, author);
                } else if action == action_id("new-add") && !title.is_empty() {
                    self.add_book(&title, &author);
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }

    fn act_on_removing(&mut self, action: ActionId) {
        if action == action_id("remove-yes") {
            match (self.removing, self.view().clone()) {
                (Removing::Book, View::Cast(id)) => self.remove_book(&id),
                (Removing::Person, View::Person(id, who)) if who.own => {
                    if self.change(&id, |book| {
                        if who.index < book.own.people.len() {
                            book.own.people.remove(who.index);
                        }
                    }) {
                        self.back();
                    }
                }
                _ => {}
            }
        }
        self.removing = Removing::Nothing;
    }

    /// The page of whatever is on the screen. A cast's is kept with the
    /// owner's place in the book.
    fn page_here(&mut self) -> &mut usize {
        if matches!(self.view(), View::Cast(_)) {
            &mut self.place.page
        } else {
            &mut self.page
        }
    }

    fn turn(&mut self, forward: bool) {
        let last = self.page_count.saturating_sub(1);
        let page = self.page_here();
        *page = if forward {
            page.saturating_add(1).min(last)
        } else {
            (*page).min(last).saturating_sub(1)
        };
    }

    fn save_a_copy(&mut self, id: &str) {
        let Some(book) = self.book(id) else {
            return;
        };
        let text = cast::write(&book.own);
        match Export::new(&book.own.title, Format::Text, text.into_bytes()) {
            Ok(export) => self.export = Some(export),
            Err(why) => self.done = Some(why),
        }
    }

    fn go_back(&mut self) {
        if self.menu_open {
            self.menu_open = false;
        } else if self.removing != Removing::Nothing {
            self.removing = Removing::Nothing;
        } else if self.export.is_some() {
            self.export = None;
        } else {
            self.back();
        }
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.go_back();
            return;
        }
        if let Some(export) = &mut self.export {
            if action == action_id("export-confirm") || action == action_id("export-retry") {
                export.begin(context);
            }
            return;
        }
        if action == action_id("save-again") {
            self.keeper.retry();
            return;
        }
        if action == action_id("load-again") {
            self.start_loading(context);
            return;
        }
        if !self.is_ready() {
            return;
        }
        if self.removing != Removing::Nothing {
            self.act_on_removing(action);
            return;
        }
        if action == action_id("menu") {
            self.menu_open = !self.menu_open;
            return;
        }
        if action == action_id("previous") || action == action_id("next") {
            self.turn(action == action_id("next"));
            return;
        }
        if self.act_on_sent(context, action) || self.act_on_new(action) {
            return;
        }
        match self.view().clone() {
            View::Shelf
            | View::Titles
            | View::Authors
            | View::Author(_)
            | View::Search(_)
            | View::Mine => self.act_on_novels(action),
            View::Cast(id) => {
                self.act_on_cast(&id, action);
            }
            View::Person(id, who) => {
                if !self.act_on_person(&id, who, action) {
                    let read = self.place.chapter(&id);
                    self.open_person(&id, read, action);
                }
            }
            View::Where { book, part } => {
                self.act_on_where(&book, part, action);
            }
            View::Find { book, .. } => {
                if action == action_id("words") {
                    // Somebody else is being looked for, and rubbing out the
                    // last name a letter at a time is slow on this screen.
                    self.type_into(Ask::Find(book), "");
                } else {
                    let read = self.place.chapter(&book);
                    self.open_person(&book, read, action);
                }
            }
            View::NewPerson { .. } | View::NewBook { .. } | View::Sent => {}
        }
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.start_loading(context);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.look_for_sent(context);
        self.show(context);
    }

    fn can_suspend(&self) -> bool {
        self.keeper.is_settled()
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.export.is_none() && !self.entry.is_open() {
            self.turn(forward);
            self.show(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.done = None;
        if let Some(typing) = self.entry.handle(action) {
            if let Typing::Submitted(text) = typing {
                self.typed(&text);
            } else if matches!(typing, Typing::Cancelled) {
                self.ask = None;
            }
        } else {
            self.act(context, action);
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let value = match result {
            StoreResult::Loaded { value, .. } => Ok(value),
            StoreResult::Denied(why) => Err(why.to_string()),
            _ => return,
        };
        if key == PLACE_KEY && self.load == Load::Place {
            match value {
                Ok(None) => self.load = Load::Keys,
                Ok(Some(bytes)) => match Place::decode(&bytes) {
                    Ok(place) => {
                        self.place = place;
                        self.keeper.found_place(bytes);
                        self.load = Load::Keys;
                    }
                    Err(kobo_state::record::Error::NewerVersion) => {
                        self.load = Load::Refused(
                            "A newer version of this app wrote them. Update Characters in the \
                             Store."
                                .to_owned(),
                        );
                    }
                    Err(_) => {
                        self.place_lost = true;
                        self.load = Load::Keys;
                    }
                },
                Err(why) => self.load = Load::Refused(format!("The reader said: {why}.")),
            }
            if self.load == Load::Keys {
                context.store().list();
                return;
            }
        } else {
            let Load::Books(left) = &mut self.load else {
                return;
            };
            let Some(id) =
                books::id_from_key(key).filter(|id| left.front().is_some_and(|asked| asked == id))
            else {
                return;
            };
            left.pop_front();
            self.take_book(id, value);
            self.read_next(context);
        }
        if !matches!(self.load, Load::Books(_)) {
            self.show(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.read_on(context, task, &outcome) && !self.entry.is_open() {
            self.show(context);
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.load == Load::Keys {
            match result {
                StoreResult::Keys(keys) => {
                    self.load = Load::Books(
                        keys.iter()
                            .filter_map(|key| books::id_from_key(key))
                            // A list for a book this version does not come
                            // with is left where it is.
                            .filter(|id| {
                                books::is_own_id(id)
                                    || self.book(id).is_some()
                                    || self.library.novel(id).is_some()
                            })
                            .map(str::to_owned)
                            .collect(),
                    );
                    self.read_next(context);
                }
                StoreResult::Denied(why) => {
                    self.load = Load::Refused(format!("The reader said: {why}."));
                }
                _ => return,
            }
            if !matches!(self.load, Load::Books(_)) {
                self.show(context);
            }
            return;
        }
        // What is left is the answer to taking a list away.
        let Some(key) = self.keeper.removing().map(str::to_owned) else {
            return;
        };
        let answer = match result {
            StoreResult::Forgotten { .. } => Ok(()),
            StoreResult::Denied(why) => Err(why.to_string()),
            _ => return,
        };
        self.written(context, &key, answer);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let answer = match &result {
            StoreResult::Denied(why) => Err(why.to_string()),
            _ => Ok(()),
        };
        if self.written(context, key, answer) {
            return;
        }
        if let Some(export) = &mut self.export {
            if export.on_save(context, key, &result) {
                self.show(context);
            }
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(export) = &mut self.export {
            if export.on_shelf(context, name, &result) {
                self.show(context);
                return;
            }
        }
        if self.advance_sent(context, name, &result) && !self.entry.is_open() {
            self.show(context);
        }
    }
}

impl App {
    /// Takes the answer to a write. Returns whether it was one of the lists.
    fn written(&mut self, context: &mut Context, key: &str, answer: Result<(), String>) -> bool {
        if !self.keeper.answer(key, answer) {
            return false;
        }
        let failed = self.keeper.failure().is_some();
        self.flush(context);
        // An ordinary save is not news and repaints nothing.
        if self.tidy_sent(context) || failed {
            self.show(context);
        }
        true
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("characters", App::new()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-characters: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
