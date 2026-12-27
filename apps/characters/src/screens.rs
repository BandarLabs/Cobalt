//! What each screen says. Nothing here changes a list, and everything about a
//! person comes from [`Known`], which holds only what has been read.

use super::{App, Ask, Load, Removing, View, CLOSED, WHERE_THEY_ARE};
use crate::books::{Book, Who};
use crate::cast::{folded, Cast, Known};
use crate::library::filed_title;
use crate::paged::{first_that_fits, fits, flowed, listed, page_of, with_place, Line, Passage};
pub use crate::pages::{book_action, person_action};
use crate::pages::{people, Chapter, Front, Reading, Shelf, Wanted};
use crate::sent::Stage;
use crate::sheet::curled;
use kobo_sdk::{drawable, BannerLevel, Context, Glyph, Screen, ScreenBuilder};

const SEND: &str = "kobo send FILE --to characters";
/// Chapters to a line of the grid they are chosen from.
const COLUMNS: u8 = 6;
/// Lines of that grid to try for, on the tallest panel.
const MOST_LINES: usize = 12;
/// Books being read that the front page has room for, the first of them with
/// more said about it.
const ON_THE_FRONT: usize = 5;

/// A title as it is set on the printed pages, for the parts of a screen the
/// app does not print, so that one title does not have two kinds of apostrophe.
fn titled(title: &str) -> String {
    curled(&drawable(title)).collect()
}

/// The facts that are there, with a dot between them.
fn joined(facts: impl IntoIterator<Item = Option<String>>) -> String {
    facts
        .into_iter()
        .flatten()
        .filter(|fact| !fact.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What a name is filed under: "Mrs. Bulstrode" is looked for at B.
fn filed(name: &str) -> String {
    const TITLES: [&str; 34] = [
        "abbé",
        "baron",
        "baroness",
        "captain",
        "comte",
        "count",
        "countess",
        "doctor",
        "dr.",
        "father",
        "general",
        "inspector",
        "king",
        "lady",
        "lord",
        "m.",
        "madame",
        "mademoiselle",
        "major",
        "marquis",
        "marquise",
        "master",
        "miss",
        "monsieur",
        "mother",
        "mr.",
        "mrs.",
        "old",
        "prince",
        "princess",
        "professor",
        "signor",
        "sir",
        "viscount",
    ];
    let mut rest = name;
    while let Some((first, after)) = rest.split_once(' ') {
        // "of" and "de" follow a title that is the whole name, as in the
        // Count of Monte Cristo, and nobody would look for him under O.
        let title = TITLES.contains(&first.to_lowercase().as_str());
        if !title || after.starts_with("of ") {
            break;
        }
        rest = after;
    }
    folded(rest)
}

/// Everything known of a person, in the order it is read.
fn person_passages(book: &Book, known: &Known<'_>, note: &str) -> Vec<Passage> {
    let said = |label, text: &str| Passage {
        label,
        is_name: false,
        text: drawable(text).into_owned(),
    };
    let mut passages = vec![Passage {
        is_name: true,
        ..said(None, known.name)
    }];
    passages.extend(known.about.map(|about| said(None, about)));
    if !known.others.is_empty() {
        passages.push(said(Some("Also called"), &known.others.join(", ")));
    }
    let met = if known.met == 0 {
        "Before the first chapter".to_owned()
    } else {
        let met = book.cast().where_in(known.met);
        met[..1].to_uppercase() + &met[1..]
    };
    passages.push(said(Some("First named"), &met));
    if !note.is_empty() {
        passages.push(said(Some("Your note"), note));
    }
    passages
}

impl App {
    pub(super) fn screen(&mut self, context: &mut Context) -> Screen {
        self.page_count = 1;
        if let Some(export) = &self.export {
            return export.screen();
        }
        match &self.load {
            Load::Ready => {}
            Load::Refused(why) => return refused_screen(why),
            Load::Place | Load::Keys | Load::Books(_) => {
                return ScreenBuilder::new("cast-loading")
                    .top_bar("Characters")
                    .skeleton(6)
                    .build();
            }
        }
        if self.entry.is_open() {
            if let Some(ask) = &self.ask {
                return self.entry_screen(ask);
            }
        }
        match self.view().clone() {
            View::Shelf => self.front_screen(context),
            View::Mine => self.shelf_screen(context),
            View::Titles => self.titles_screen(context),
            View::Authors => self.authors_screen(context),
            View::Author(filed) => self.author_screen(context, &filed),
            View::Search(words) => self.search_screen(context, &words),
            View::Cast(id) => self.cast_screen(context, &id),
            View::Person(id, who) => self.person_screen(context, &id, who),
            View::Where { book, part } => self.where_screen(context, &book, part),
            View::Find { book, words } => self.find_screen(context, &book, &words),
            View::NewPerson { book, name, about } => {
                self.new_person_screen(context, &book, &name, &about)
            }
            View::NewBook { title, author } => self.new_book_screen(context, &title, &author),
            View::Sent => first_that_fits(context, &[true, false], |full| self.sent_screen(full)),
        }
    }

    fn entry_screen(&self, ask: &Ask) -> Screen {
        let (title, prompt, submit) = match ask {
            Ask::Novel => ("Find a novel", "A title or an author", "Find"),
            Ask::Find(_) => ("Find a name", "Any part of a name", "Find"),
            Ask::Chapter(_) => ("Chapter", "The last chapter you have finished", "Save"),
            Ask::NewName | Ask::Name(..) => ("Name", "What the book calls them", "Save"),
            Ask::OtherName(..) => ("Another name", "What else they are called", "Save"),
            Ask::NewAbout | Ask::About(..) => ("Who they are", "What you know of them", "Save"),
            Ask::NewTitle | Ask::Title(_) => ("Title", "The title of the book", "Save"),
            Ask::NewAuthor => ("Author", "Who wrote it", "Save"),
            Ask::Note(..) => ("Note", "Anything to remember", "Save"),
        };
        ScreenBuilder::new("cast-typing")
            .top_bar(title)
            .owns_back(true)
            .text_entry(&self.entry, prompt, submit)
            .build()
    }

    /// One notice at a time, the one that needs the owner most.
    fn notice(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if let Some(why) = self.keeper.failure() {
            return screen
                .banner(
                    BannerLevel::Attention,
                    format!(
                        "The last change is not saved: {why}. Keep the app open and try again."
                    ),
                )
                .banner_action("save-again", "Save again");
        }
        if let Some(done) = &self.done {
            return screen.banner(BannerLevel::Info, done.clone());
        }
        screen
    }

    /// What the owner has to be told before anything else on the first page.
    fn front_notice(&self, top: ScreenBuilder) -> ScreenBuilder {
        if self.keeper.failure().is_some() || self.done.is_some() {
            self.notice(top)
        } else if self.sent.wants_an_answer() {
            top.banner(BannerLevel::Info, "A file from your computer is here.")
                .banner_action("look-at-sent", "Look at it")
        } else if self.place_lost && self.place.read.is_empty() {
            top.banner(
                BannerLevel::Attention,
                "How far you were in each book could not be read, so every book is back at the \
                 start. Your lists and notes are here.",
            )
        } else if self.books.iter().any(|book| book.is_own() && book.closed) {
            top.banner(
                BannerLevel::Attention,
                "One of your lists could not be read and is not shown. What is left of it is \
                 untouched.",
            )
        } else {
            top
        }
    }

    fn front_screen(&mut self, context: &mut Context) -> Screen {
        let top = self.front_notice(ScreenBuilder::new("cast-front").top_bar("Characters"));
        let reading = self.reading();
        let all = reading.len();
        let mut given = Vec::new();
        for id in reading {
            let Some(book) = self.book(&id) else {
                continue;
            };
            let cast = book.cast();
            let read = self.place.chapter(&id);
            let lead = Reading {
                action: book_action(&id),
                title: cast.title.clone(),
                author: cast.author.clone(),
                place: if read == 0 {
                    "Not started".to_owned()
                } else {
                    joined([
                        Some(cast.place(read)),
                        Some(format!("{} so far", people(book.known(read).len()))),
                    ])
                },
            };
            // One in letters this page has not got is on the page of all.
            if given.len() < ON_THE_FRONT && self.can_set(&lead.title) {
                given.push(lead);
            }
        }
        let authors = self.library.authors().len();
        let page = self.page;
        self.printed(context, top, true, |app, press| {
            let front = Front {
                reading: given,
                all,
                novels: &app.library.novels,
                authors,
            };
            press.front(&front, page)
        })
        .unwrap_or_else(|| self.shelf_screen(context))
    }

    /// The bar over a list of novels.
    fn novels_top(&self, title: &str) -> ScreenBuilder {
        self.notice(
            ScreenBuilder::new("cast-novels")
                .top_bar(title.to_owned())
                .top_bar_glyph("search", "Find a novel", Glyph::Search)
                .owns_back(true),
        )
    }

    fn wanted(&self) -> Wanted {
        self.jump.map_or(Wanted::Page(self.page), Wanted::Letter)
    }

    fn titles_screen(&mut self, context: &mut Context) -> Screen {
        let (top, wanted) = (self.novels_top("Titles A to Z"), self.wanted());
        self.printed(context, top, false, |app, press| {
            let facts = format!("{} novels", app.library.novels.len());
            press.novels((&facts, ""), &app.library.by_title(), Shelf::Titles, wanted)
        })
        .unwrap_or_else(missing_screen)
    }

    fn authors_screen(&mut self, context: &mut Context) -> Screen {
        let (top, wanted) = (self.novels_top("Authors"), self.wanted());
        let authors = self.library.authors();
        self.printed(context, top, false, |_, press| {
            let facts = format!("{} authors", authors.len());
            press.authors((&facts, "Novels by each"), &authors, wanted)
        })
        .unwrap_or_else(missing_screen)
    }

    fn author_screen(&mut self, context: &mut Context, filed: &str) -> Screen {
        let name = self
            .library
            .by(filed)
            .first()
            .map_or_else(String::new, |novel| novel.author.clone());
        let (top, wanted) = (self.novels_top(&drawable(&name)), self.wanted());
        self.printed(context, top, false, |app, press| {
            let novels = app.library.by(filed);
            press.novels(
                (&novels_counted(novels.len()), ""),
                &novels,
                Shelf::OneAuthor,
                wanted,
            )
        })
        .unwrap_or_else(missing_screen)
    }

    fn search_screen(&mut self, context: &mut Context, words: &str) -> Screen {
        let wanted = self.wanted();
        let top = self
            .notice(
                ScreenBuilder::new("cast-search")
                    .top_bar("Find a novel")
                    .owns_back(true),
            )
            .field("search", drawable(words), "A title or an author");
        if self.library.search(words).is_empty() {
            return top
                .text(
                    "No novel in the app has that in its title or its author's name. You can \
                     send the novel itself, and its list is made on this reader. On your \
                     computer:",
                )
                .command(SEND)
                .button("add-book", "Or write a list yourself")
                .build();
        }
        self.printed(context, top, false, |app, press| {
            let novels = app.library.search(words);
            press.novels(
                (&novels_counted(novels.len()), ""),
                &novels,
                Shelf::Found,
                wanted,
            )
        })
        .unwrap_or_else(missing_screen)
    }

    /// Every book the owner is in or made, as rows. A title can be in letters
    /// the printed pages do not have.
    fn shelf_screen(&mut self, context: &Context) -> Screen {
        let top = self.notice(
            ScreenBuilder::new("cast-books")
                .top_bar("Your books")
                .top_bar_glyph("search", "Find a novel", Glyph::Search)
                .owns_back(*self.view() != View::Shelf),
        );
        let lines = self.shelf_lines(context);
        let (screen, page, count) = listed(context, top, &lines, self.page, false);
        self.page = page;
        self.page_count = count;
        screen.build()
    }

    /// The books being read and the owner's own, the last one opened first.
    fn reading(&self) -> Vec<String> {
        let mut reading: Vec<&Book> = self
            .books
            .iter()
            .filter(|book| self.listed(&book.id))
            .filter(|book| book.is_own() || self.place.chapter(&book.id) > 0)
            .collect();
        reading.sort_by_cached_key(|book| {
            let recent = &self.place.recent;
            let when = recent.iter().position(|id| *id == book.id);
            (when.unwrap_or(usize::MAX), filed_title(&book.cast().title))
        });
        reading.into_iter().map(|book| book.id.clone()).collect()
    }

    fn shelf_lines(&self, context: &Context) -> Vec<(Option<String>, Line)> {
        self.reading()
            .iter()
            .filter_map(|id| self.book(id))
            .map(|book| {
                let cast = book.cast();
                let read = self.place.chapter(&book.id);
                let summary = if read == 0 {
                    joined([
                        Some(drawable(&cast.author).into_owned()),
                        Some("Not started".to_owned()),
                    ])
                } else {
                    joined([
                        Some(drawable(&cast.place(read)).into_owned()),
                        Some(people(book.known(read).len())),
                    ])
                };
                let line = Line {
                    action: book_action(&book.id),
                    title: context.clamped_row(&titled(&cast.title), 2, true),
                    summary: context.one_line_row(&summary, true),
                    lead: Glyph::Book.into(),
                };
                (None, line)
            })
            .collect()
    }

    fn cast_screen(&mut self, context: &mut Context, id: &str) -> Screen {
        let Some(book) = self.book(id) else {
            return missing_screen();
        };
        if self.removing == Removing::Book {
            return ScreenBuilder::new("cast-remove")
                .top_bar("Characters")
                .owns_back(true)
                .confirm_loss(
                    "Remove this list?",
                    format!(
                        "{} goes, with everybody in it and what you wrote about them.",
                        context.clamped_row(&titled(&book.cast().title), 3, false)
                    ),
                    ("remove-yes", "Remove"),
                    ("remove-no", "Keep it"),
                )
                .build();
        }
        let read = self.place.chapter(id);
        let known = book.known(read);
        let source = source(book);
        let names: String = known.iter().map(|(_, known)| known.name).collect();
        let words = format!("{}{names}", book.cast().title);
        let is_page = if known.is_empty() {
            read == 0 && !book.cast().people.is_empty()
        } else {
            true
        };
        if is_page && self.can_set(&words) {
            let top = self.book(id).map(|book| self.cast_top(book, read));
            let page = self.place.page;
            let drawn = top.and_then(|top| {
                self.printed(context, top, false, |app, press| {
                    let empty = Book::default();
                    let book = app.book(id).unwrap_or(&empty);
                    let known = book.known(read);
                    if known.is_empty() {
                        press.title_page(book, &source)
                    } else {
                        press.cast(book, read, &app.chapter(&known, read), page)
                    }
                })
            });
            if let Some(screen) = drawn {
                return screen;
            }
        }
        let Some(book) = self.book(id) else {
            return missing_screen();
        };
        let known = book.known(read);
        let mut settled = (0, 1);
        let screen = first_that_fits(context, &[(2, 3), (1, 2), (1, 1)], |(name, about)| {
            let top = self
                .cast_top(book, read)
                .field("where", drawable(&book.cast().place(read)), "Not started")
                .field_label("Read to the end of");
            if known.is_empty() {
                return nobody_yet(top, book.cast(), read, name > 1);
            }
            let lines = self.cast_lines(context, book, read, &known, (name, about));
            let (screen, page, count) = listed(context, top, &lines, self.place.page, true);
            settled = (page, count);
            screen.build()
        });
        (self.place.page, self.page_count) = settled;
        screen
    }

    /// The bar, how far the owner has read, and the step on to the next
    /// chapter, which is the thing done most often here.
    fn cast_top(&self, book: &Book, read: u16) -> ScreenBuilder {
        let cast = book.cast();
        let mut menu = vec![
            ("add-person", "Add a person"),
            (
                "sort",
                if self.place.by_meeting {
                    "Sort by name"
                } else {
                    "Sort by latest met"
                },
            ),
        ];
        if book.is_own() {
            menu.push(("edit-title", "Change the title"));
            menu.push(("copy", "Save a copy"));
            menu.push(("remove", "Remove this list"));
        }
        let mut screen = ScreenBuilder::new("cast-people")
            .top_bar(titled(&cast.title))
            .top_bar_glyph("find", "Find a name", Glyph::Search)
            .top_bar_overflow("menu", self.menu_open, menu)
            .owns_back(true);
        screen = if book.closed && self.done.is_none() && self.keeper.failure().is_none() {
            screen.banner(BannerLevel::Attention, CLOSED)
        } else {
            self.notice(screen)
        };
        // The two ends of the book have one way to go, and a bar takes two.
        let on = (read < cast.last_chapter())
            .then(|| format!("{} read", drawable(&cast.short_place(read + 1))));
        match on {
            Some(on) if read == 0 => screen.bottom_action("on-one", on),
            Some(on) => screen.action_bar([("back-one", "One back".to_owned()), ("on-one", on)]),
            None => screen.bottom_action("back-one", "One back"),
        }
    }

    /// The people met, in the groups they are shown in.
    fn chapter<'k>(&self, known: &'k [(Who, Known<'k>)], read: u16) -> Chapter<'k> {
        let mut chapter = Chapter {
            new: Vec::new(),
            here: Vec::new(),
            before: Vec::new(),
        };
        let named = |known: &Known<'_>| {
            usize::from(read)
                .checked_sub(1)
                .and_then(|at| known.seen.get(at).copied())
                .unwrap_or(0)
        };
        for person in known {
            if person.1.met == read {
                chapter.new.push(person);
            } else if named(&person.1) > 0 {
                chapter.here.push(person);
            } else {
                chapter.before.push(person);
            }
        }
        for group in [&mut chapter.new, &mut chapter.here] {
            group.sort_by_key(|(_, known)| std::cmp::Reverse(named(known)));
        }
        chapter.before.sort_by_cached_key(|(_, known)| {
            let met = if self.place.by_meeting {
                u16::MAX - known.met
            } else {
                0
            };
            (met, filed(known.name))
        });
        chapter
    }

    /// The people met, with the ones from the chapter just finished first:
    /// they are the ones not yet sorted out.
    fn cast_lines(
        &self,
        context: &Context,
        book: &Book,
        read: u16,
        known: &[(Who, Known<'_>)],
        (name, about): (usize, usize),
    ) -> Vec<(Option<String>, Line)> {
        let mut order: Vec<&(Who, Known<'_>)> = known.iter().collect();
        if self.place.by_meeting {
            order
                .sort_by_cached_key(|(_, known)| (std::cmp::Reverse(known.met), filed(known.name)));
        } else {
            order.sort_by_cached_key(|(_, known)| filed(known.name));
        }
        let is_new = |known: &Known<'_>| read > 0 && known.met == read;
        let (new, before): (Vec<_>, Vec<_>) =
            order.into_iter().partition(|(_, known)| is_new(known));
        let everybody = if new.is_empty() {
            format!("{} so far", people(known.len()))
        } else {
            format!("{} met before", people(before.len()))
        };
        let mut lines = Vec::new();
        let newest = if book.cast().tenths {
            "New in this tenth"
        } else {
            "New in this chapter"
        };
        for (section, group) in [(newest.to_owned(), new), (everybody, before)] {
            for (index, (who, known)) in group.into_iter().enumerate() {
                lines.push((
                    (index == 0).then(|| section.clone()),
                    person_line(context, book, *who, known, (name, about)),
                ));
            }
        }
        lines
    }

    fn person_screen(&mut self, context: &mut Context, id: &str, who: Who) -> Screen {
        let read = self.place.chapter(id);
        let found = self
            .book(id)
            .and_then(|book| Some((book, book.known_person(who, read)?)));
        let Some((book, known)) = found else {
            return missing_screen();
        };
        if self.removing == Removing::Person {
            return ScreenBuilder::new("cast-remove")
                .top_bar("Characters")
                .owns_back(true)
                .confirm_loss(
                    "Remove this person?",
                    format!(
                        "{} goes, with what you wrote about them.",
                        context.clamped_row(&drawable(known.name), 3, false)
                    ),
                    ("remove-yes", "Remove"),
                    ("remove-no", "Keep them"),
                )
                .build();
        }
        let written = book.note(who);
        let mut menu = Vec::new();
        if who.own {
            menu.push(("edit-name", "Change the name"));
            menu.push(("add-name", "Add another name"));
            menu.push(("edit-about", "Change who they are"));
        }
        if !written.is_empty() {
            menu.push(("clear-note", "Clear the note"));
        }
        if who.own {
            menu.push(("remove", "Remove"));
        }
        let top = self
            .notice(
                ScreenBuilder::new("cast-person")
                    .top_bar(titled(&book.cast().title))
                    .owns_back(true)
                    .top_bar_overflow("menu", self.menu_open, menu),
            )
            .bottom_action(
                "note",
                if written.is_empty() {
                    "Write a note"
                } else {
                    "Change the note"
                },
            );
        let passages = person_passages(book, &known, written);
        let words: String = passages.iter().map(|said| said.text.as_str()).collect();
        if self.can_set(&words) {
            let page = self.page;
            let drawn = self.printed(context, top.clone(), false, |app, press| {
                let empty = Book::default();
                let book = app.book(id).unwrap_or(&empty);
                match book.known_person(who, read) {
                    Some(known) => press.person(book, read, who, &known, page),
                    None => press.title_page(book, ""),
                }
            });
            if let Some(screen) = drawn {
                return screen;
            }
        }
        let pages = flowed(context, &top, &passages);
        let count = pages.len();
        let page = self.page.min(count - 1);
        let screen = pages.into_iter().nth(page).unwrap_or(top);
        self.page = page;
        self.page_count = count;
        with_place(screen, page, count).build()
    }

    fn where_screen(&mut self, context: &Context, id: &str, part: Option<usize>) -> Screen {
        let Some(cast) = self.book(id).map(|book| book.cast().clone()) else {
            return missing_screen();
        };
        let read = self.place.chapter(id);
        match part {
            Some(part) => self.chapters_screen(context, &cast, part, read),
            None => self.parts_screen(context, &cast, read),
        }
    }

    fn parts_screen(&mut self, context: &Context, cast: &Cast, read: u16) -> Screen {
        let top = ScreenBuilder::new("cast-parts")
            .top_bar("Where are you?")
            .owns_back(true)
            .bottom_action("not-started", "Not started");
        let here = cast.within(read).map_or(0, |(part, _)| part);
        // One part with no name, beside a prologue or an epilogue, is the novel
        // itself. "Part 1" would be a name the book has nowhere.
        let one_unnamed = cast
            .parts
            .iter()
            .filter(|part| part.label.is_empty())
            .count()
            == 1;
        let lines: Vec<(Option<String>, Line)> = cast
            .parts
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let before = cast.before(index);
                let summary = if read >= before + part.chapters {
                    "Read".to_owned()
                } else if read > before {
                    format!("Read to chapter {}", read - before)
                } else if part.chapters == 1 {
                    "1 chapter".to_owned()
                } else {
                    format!("{} chapters", part.chapters)
                };
                let label = if part.label.is_empty() && one_unnamed {
                    format!("Chapters 1 to {}", part.chapters)
                } else if part.label.is_empty() {
                    format!("Part {}", index + 1)
                } else {
                    drawable(&part.label).into_owned()
                };
                (
                    None,
                    Line {
                        action: format!("part-{index}"),
                        title: context.one_line_row(&label, true),
                        summary: context.one_line_row(&summary, true),
                        lead: if index == here && read > 0 {
                            Glyph::Bookmark.into()
                        } else {
                            Glyph::Book.into()
                        },
                    },
                )
            })
            .collect();
        if self.page == WHERE_THEY_ARE {
            self.page = page_of(context, &top, &lines, here);
        }
        let (screen, page, count) = listed(context, top, &lines, self.page, true);
        self.page = page;
        self.page_count = count;
        screen.build()
    }

    /// The chapters of a part as numbers to tap. Their titles are left out:
    /// a contents page gives away as much as a cast list does.
    fn chapters_screen(
        &mut self,
        context: &Context,
        cast: &Cast,
        part: usize,
        read: u16,
    ) -> Screen {
        let chapters = cast.parts.get(part).map_or(0, |part| part.chapters);
        let before = cast.before(part);
        let title = cast
            .parts
            .get(part)
            .map(|part| part.label.as_str())
            .filter(|label| !label.is_empty())
            .unwrap_or("Where are you?");
        // Ten tenths are two even lines of five.
        let columns = if cast.tenths { 5 } else { COLUMNS };
        let numbers: Vec<u16> = (1..=chapters).collect();
        let draw = |lines: usize, page: usize| {
            let each = lines * usize::from(columns);
            let count = numbers.len().div_ceil(each).max(1);
            let page = page.min(count - 1);
            let cells = numbers.iter().skip(page * each).take(each).map(|number| {
                let chapter = before + number;
                (
                    format!("chapter-{chapter}"),
                    if cast.tenths {
                        cast.place(chapter)
                    } else {
                        number.to_string()
                    },
                    chapter == read,
                )
            });
            let screen = ScreenBuilder::new("cast-chapters")
                .top_bar(titled(title))
                .owns_back(true)
                .text(if cast.tenths {
                    "Tap how much of the book you have read."
                } else {
                    "Tap the last chapter you have finished."
                })
                .grid_with_selection(columns, false, cells)
                .bottom_action("not-started", "Not started");
            (with_place(screen, page, count).build(), page, count, each)
        };
        // Measured on a full first page, so every page has the same chapters
        // on it whichever one is open.
        let mut lines = MOST_LINES;
        while lines > 1 && !fits(&draw(lines, 0).0, context) {
            lines -= 1;
        }
        if self.page == WHERE_THEY_ARE {
            let at = usize::from(read.saturating_sub(before + 1));
            let here = if read > before { at } else { 0 };
            self.page = here / (lines * usize::from(columns));
        }
        let (screen, page, count, _) = draw(lines, self.page);
        self.page = page;
        self.page_count = count;
        screen
    }

    fn find_screen(&mut self, context: &mut Context, id: &str, words: &str) -> Screen {
        let Some(book) = self.book(id) else {
            return missing_screen();
        };
        let read = self.place.chapter(id);
        let top = ScreenBuilder::new("cast-find")
            .top_bar("Find a name")
            .owns_back(true)
            .field("words", drawable(words), "Any part of a name");
        let found = book.called(words, read);
        if found.is_empty() {
            // The same words for a name met later and a name that is not in
            // the book, or the answer itself would be a spoiler.
            return top
                .text(
                    "Nobody you have met so far is called that. A name you have not come to yet \
                     gets this same answer. If the name is new in the pages you are on, say that \
                     you have read them first.",
                )
                .build();
        }
        let names: String = found.iter().map(|(_, known)| known.name).collect();
        if self.can_set(&names) {
            let page = self.page;
            let drawn = self.printed(context, top.clone(), false, |app, press| {
                let found = app
                    .book(id)
                    .map(|book| book.called(words, read))
                    .unwrap_or_default();
                press.found(&found, page)
            });
            if let Some(screen) = drawn {
                return screen;
            }
        }
        let Some(book) = self.book(id) else {
            return missing_screen();
        };
        let found = book.called(words, read);
        let mut settled = (0, 1);
        let screen = first_that_fits(context, &[(2, 3), (1, 1)], |size| {
            let lines: Vec<(Option<String>, Line)> = found
                .iter()
                .map(|(who, known)| (None, person_line(context, book, *who, known, size)))
                .collect();
            let (screen, page, count) = listed(context, top.clone(), &lines, self.page, false);
            settled = (page, count);
            screen.build()
        });
        (self.page, self.page_count) = settled;
        screen
    }

    fn new_person_screen(&self, context: &Context, id: &str, name: &str, about: &str) -> Screen {
        let place = self.book(id).map_or_else(String::new, |book| {
            let read = self.place.chapter(id);
            if read == 0 {
                "Known from the start.".to_owned()
            } else {
                let place = book.cast().where_in(read);
                // "Met by 30%.", "Met by the end of chapter 3."
                drawable(&match place.strip_prefix("in ") {
                    Some(chapter) => format!("Met by the end of {chapter}."),
                    None => format!("Met {place}."),
                })
                .into_owned()
            }
        });
        first_that_fits(context, &[4, 2, 1], |lines| {
            let screen = ScreenBuilder::new("cast-new-person")
                .top_bar("Add a person")
                .owns_back(true);
            let screen = self
                .notice(screen)
                .field("new-name", drawable(name), "What the book calls them")
                .field_label("Name")
                .field(
                    "new-about",
                    context.clamped_row(&drawable(about), lines, false),
                    "What you know of them",
                )
                .field_label("Who they are")
                .secondary(place.clone());
            if name.is_empty() {
                screen.build()
            } else {
                screen.primary_button("new-add", "Add").build()
            }
        })
    }

    fn new_book_screen(&self, context: &Context, title: &str, author: &str) -> Screen {
        first_that_fits(context, &[true, false], |full| {
            let screen = ScreenBuilder::new("cast-new-book")
                .top_bar("Add a novel")
                .owns_back(true);
            let mut screen = self
                .notice(screen)
                .field("new-title", drawable(title), "The title of the book")
                .field_label("Title")
                .field("new-author", drawable(author), "Who wrote it")
                .field_label("Author");
            if !title.is_empty() {
                screen = screen.primary_button("new-add", "Add");
            } else if full {
                screen = screen
                    .text(
                        "Or send the novel itself, as an EPUB or plain text file, and its list \
                         is made here. On your computer:",
                    )
                    .command(SEND)
                    .button("bring", "Send a list you wrote");
            }
            screen.build()
        })
    }

    fn sent_screen(&self, full: bool) -> Screen {
        let screen = ScreenBuilder::new("cast-sent")
            .top_bar("From your computer")
            .owns_back(true);
        match &self.sent.stage {
            Stage::Nothing if !full => screen
                .text("Write a cast list as a text file. Then, on your computer:")
                .command(SEND)
                .build(),
            Stage::Nothing => screen
                .text("A cast list is a text file that you write, such as this one:")
                .command("title: Emma")
                .command("3 Harriet Smith")
                .command("4 = Harriet")
                .command("3 : A girl of seventeen")
                .text(
                    "The number is the chapter a name or a fact is learned in. When the list is \
                     written, on your computer:",
                )
                .command(SEND)
                .build(),
            Stage::List(_) => screen.activity("Looking for a file", None).build(),
            Stage::File { .. } => screen.activity("Reading the file", None).build(),
            Stage::Opening { .. } => screen.activity("Opening the novel", Some(0)).build(),
            Stage::Reading { work, .. } => screen
                .activity("Reading the novel for its people", Some(work.done()))
                .secondary("Nothing is shown from it until you have read that far.")
                .build(),
            Stage::Saving(_) => screen.activity("Saving the list", None).build(),
            Stage::Broken { sent, why } => screen
                .heading("This file cannot be used")
                .text(format!("{}: {why}", drawable(&sent.title)))
                .action_bar([("sent-later", "Not now"), ("sent-remove", "Remove file")])
                .build(),
            Stage::Ready { cast, .. } => {
                let mut screen = self.notice(screen).heading(drawable(&cast.title));
                if !cast.author.is_empty() {
                    screen = screen.text(drawable(&cast.author));
                }
                if full && !cast.parts.is_empty() {
                    screen = screen.secondary(cast.length());
                }
                if self.older_copy(cast).is_some() {
                    screen = screen.text(
                        "You have a list for this book. This one takes its place. Your notes, \
                         the people you added and where you are in the book stay.",
                    );
                } else if full {
                    screen = screen.text(if cast.tenths {
                        "This book has no chapters to count by, so you say how much of it you \
                             have read. People are shown once you have read that far."
                    } else {
                        "The list opens at the start of the book. People are shown once you \
                             have read to their chapter."
                    });
                }
                screen
                    .primary_button("sent-keep", "Keep this list")
                    .action_bar([("sent-later", "Not now"), ("sent-remove", "Remove file")])
                    .build()
            }
        }
    }
}

fn person_line(
    context: &Context,
    book: &Book,
    who: Who,
    known: &Known<'_>,
    (name, about): (usize, usize),
) -> Line {
    let summary = known.told().map_or_else(
        || {
            if known.met == 0 {
                "Nothing written".to_owned()
            } else {
                format!("First named {}", book.cast().where_in(known.met))
            }
        },
        str::to_owned,
    );
    Line {
        action: person_action(who),
        title: context.clamped_row(&drawable(known.name), name, true),
        summary: context.clamped_row(&drawable(&summary), about, true),
        // The owner's own words are told from the app's by the mark.
        lead: if who.own || !book.note(who).is_empty() {
            Glyph::Feather.into()
        } else {
            Glyph::Person.into()
        },
    }
}

/// A cast before anybody in it has been met.
fn nobody_yet(top: ScreenBuilder, cast: &Cast, read: u16, full: bool) -> Screen {
    let mut words = if read == 0 {
        "Say how far you have read, and the people you have met by then are listed here. Nobody \
         is shown before you have read that far."
            .to_owned()
    } else {
        "Nobody is listed as far as you have read. Add the people you meet from the menu."
            .to_owned()
    };
    if full && !cast.edition.is_empty() {
        words.push_str(" Names are spelled as in ");
        words.push_str(&drawable(&cast.edition));
        words.push('.');
    }
    let screen = top.text(words);
    if cast.people.is_empty() {
        return screen.button("add-person", "Add a person").build();
    }
    screen.build()
}

fn novels_counted(count: usize) -> String {
    if count == 1 {
        "1 novel".to_owned()
    } else {
        format!("{count} novels")
    }
}

/// Where a list is from, for the title page of a novel.
fn source(book: &Book) -> String {
    if book.is_own() {
        return String::new();
    }
    if !book.cast().edition.is_empty() {
        return format!("Names are spelled as in {}.", book.cast().edition);
    }
    let number = book.id.trim_start_matches("pg").replace('-', " and ");
    format!(
        "This list was made by reading the novel, so the names and sentences are its own and \
         somebody named only once or twice may not be in it. The text read was Project \
         Gutenberg's number {number}."
    )
}

fn missing_screen() -> Screen {
    ScreenBuilder::new("cast-missing")
        .top_bar("Characters")
        .owns_back(true)
        .empty_state("This is not in your lists.")
        .build()
}

fn refused_screen(why: &str) -> Screen {
    ScreenBuilder::new("cast-refused")
        .top_bar("Characters")
        .splash(
            Some(Glyph::Book),
            "Your lists could not be opened",
            format!("{why} Nothing has been changed."),
        )
        .button("load-again", "Try again")
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_are_filed_by_name_and_not_by_title() {
        assert_eq!(filed("Mrs. Bulstrode"), "bulstrode");
        assert_eq!(filed("Old Mr. Osborne"), "osborne");
        assert_eq!(filed("Count of Monte Cristo"), "count of monte cristo");
        assert_eq!(filed("Abbé Faria"), "faria");
        assert_eq!(filed("Jo"), "jo");
    }

    #[test]
    fn a_list_does_not_say_whether_anybody_is_still_to_come() {
        // Two casts, one with nobody left in it and one with somebody met
        // later, have to look the same to a reader at the start.
        let words = |text: &str| {
            let cast = crate::cast::read(text).expect("a list");
            let screen = nobody_yet(ScreenBuilder::new("a").top_bar("A"), &cast, 0, true);
            format!("{screen:?}")
        };
        assert_eq!(
            words("title: A\npart: = 9\n4 Anna"),
            words("title: A\npart: = 9\n8 Boris\n9 Carl")
        );
    }
}
