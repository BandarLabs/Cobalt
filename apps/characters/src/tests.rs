//! The lists used through their screens, as the runtime drives them, and the
//! promise the app is for: nothing is shown before its chapter.

use super::*;
use kobo_sdk::{
    AppRunner, Chrome, Command, DisplayMetrics, StoreError, StoreRequest, TextScale,
    CLARA_BW_METRICS,
};
use std::collections::BTreeMap;

const LIST: &[u8] = include_bytes!("../fixtures/emma.txt");

/// A reader's store and shelf, answering in the order it is asked.
#[derive(Default)]
struct Reader {
    state: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    full: bool,
    /// What the app last drew.
    screen: Option<kobo_sdk::Screen>,
    /// What the last page it printed says.
    printed: String,
    lost: usize,
    /// How often the app asked to go on with its work.
    turns: usize,
}

impl Reader {
    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.state.get(&key).cloned(),
                key,
            },
            StoreRequest::Save { key, value } => {
                if self.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                self.state.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Forget { key } => {
                self.state.remove(&key);
                StoreResult::Forgotten { key }
            }
            StoreRequest::List => StoreResult::Keys(self.state.keys().cloned().collect()),
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.shelf.get(&name) {
                None => StoreResult::Denied(StoreError::Missing),
                Some(whole) => {
                    let from = usize::try_from(offset).unwrap().min(whole.len());
                    let to = whole.len().min(from + usize::try_from(length).unwrap());
                    StoreResult::ShelfRead {
                        name,
                        offset,
                        bytes: whole[from..to].to_vec(),
                        size: u32::try_from(whole.len()).unwrap(),
                    }
                }
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("this test did not expect {other:?}"),
        }
    }

    /// Answers everything the app asks for until it asks for nothing more.
    fn settle(&mut self, runner: &mut AppRunner<App>, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(runner.store_result(result));
                }
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Spawn { task, .. } => {
                    assert!(self.turns < 5000, "a novel is read to its end");
                    self.turns += 1;
                    waiting.extend(runner.task_outcome(task, TaskOutcome::Completed(Vec::new())));
                }
                _ => {}
            }
        }
        self.printed.clone_from(&runner.app().press.words);
        self.lost = runner.app().press.lost;
    }

    fn send(&mut self, bytes: &[u8]) {
        self.send_as("txt", bytes);
    }

    fn send_as(&mut self, kind: &str, bytes: &[u8]) {
        let sha256 = "0123456789abcdef".repeat(4);
        let file = kobo_inbox::file_name(&sha256, kind);
        let sent = kobo_inbox::Sent {
            file: file.clone(),
            title: "emma".into(),
            kind: kind.into(),
            bytes: u64::try_from(bytes.len()).unwrap(),
            sha256,
        };
        self.shelf.insert(file, bytes.to_vec());
        self.shelf
            .insert(kobo_inbox::MANIFEST.into(), kobo_inbox::encode(&[sent]));
    }

    /// Everything on the screen, controls included, with what the page
    /// printed on it says.
    fn words(&self) -> String {
        let screen = format!("{:?}", self.screen.as_ref().expect("a screen"));
        if screen.contains("Picture") {
            screen + &self.printed
        } else {
            screen
        }
    }
}

fn opened(reader: &mut Reader, metrics: DisplayMetrics) -> AppRunner<App> {
    let mut runner = AppRunner::with_metrics(App::new(), metrics);
    let commands = runner.start();
    reader.settle(&mut runner, commands);
    assert_eq!(runner.app().load, Load::Ready);
    runner
}

fn tap(reader: &mut Reader, runner: &mut AppRunner<App>, name: &str) {
    let commands = runner.action(action_id(name));
    reader.settle(runner, commands);
}

fn back(reader: &mut Reader, runner: &mut AppRunner<App>) {
    let commands = runner.action(ActionId::BACK);
    reader.settle(runner, commands);
}

fn write_in(reader: &mut Reader, runner: &mut AppRunner<App>, name: &str, text: &str) {
    tap(reader, runner, name);
    let commands = runner.type_text(text);
    reader.settle(runner, commands);
}

/// A reader whose owner is this far into a book, with its cast open.
fn reading(book: &str, chapter: u16) -> Reader {
    let place = Place {
        read: BTreeMap::from([(book.to_owned(), chapter)]),
        recent: vec![book.to_owned()],
        open: Open::Book(book.to_owned()),
        ..Place::default()
    };
    let mut reader = Reader::default();
    reader
        .state
        .insert(PLACE_KEY.into(), place.encode().expect("a place"));
    reader
}

/// Every name and description in a list with the chapter it belongs to, read
/// here line by line and not by the code being tested.
fn facts(text: &str) -> Vec<(u16, String)> {
    text.lines()
        .filter_map(|line| {
            let (chapter, fact) = line.split_once(' ')?;
            let fact = fact.trim_start_matches(['=', ':', ' ']);
            Some((chapter.parse().ok()?, fact.to_owned()))
        })
        .collect()
}

/// Whether the words stand somewhere on their own, so that Jo is not found
/// in John.
fn says(text: &str, words: &str) -> bool {
    text.match_indices(words).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + words.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

#[test]
fn at_every_chapter_of_every_novel_nothing_from_a_later_chapter_is_known() {
    let shipped = books::shipped();
    for (book, (id, text)) in shipped.iter().zip(books::SHIPPED) {
        assert_eq!(book.id, id);
        let facts = facts(text);
        assert!(
            facts.len() > book.cast().people.len(),
            "every person of {id} is read here, and more than their names"
        );
        for read in 0..=book.cast().last_chapter() {
            for (_, known) in book.known(read) {
                let shown = std::iter::once(known.name)
                    .chain(known.others)
                    .chain(known.about);
                for shown in shown {
                    assert!(
                        facts
                            .iter()
                            .any(|(chapter, fact)| *chapter <= read && fact == shown),
                        "{id} at chapter {read} says {shown}"
                    );
                }
                assert!(known.met <= read);
            }
        }
    }
}

/// The later names and descriptions that nothing read so far, nor the title
/// or author of a book on the shelf, has in it already.
fn still_to_come<'a>(book: &Book, facts: &'a [(u16, String)], read: u16) -> Vec<&'a str> {
    let mut said = book.cast().edition.clone();
    for listed in books::shipped() {
        for words in [&listed.cast().title, &listed.cast().author] {
            said.push('\n');
            said.push_str(words);
        }
    }
    let library = Library::bundled().expect("a whole file");
    for novel in &library.novels {
        for words in [&novel.title, &novel.author] {
            said.push('\n');
            said.push_str(words);
        }
    }
    for (chapter, fact) in facts {
        if *chapter <= read {
            said.push('\n');
            said.push_str(fact);
        }
    }
    facts
        .iter()
        .filter(|(chapter, fact)| *chapter > read && !says(&said, fact))
        .map(|(_, fact)| fact.as_str())
        .collect()
}

#[test]
fn no_screen_shows_a_name_or_a_description_from_a_later_chapter() {
    // Drawing is slow, so the screens are looked at in a handful of chapters
    // of each novel. The test above goes through all of them.
    for (book, (id, text)) in books::shipped().iter().zip(books::SHIPPED) {
        let facts = facts(text);
        let last = book.cast().last_chapter();
        for read in [0, 1, last / 6, last / 3, last / 2, last - 1] {
            let later = still_to_come(book, &facts, read);
            let clean = |reader: &Reader, screen: &str| {
                let words = reader.words();
                for fact in &later {
                    assert!(
                        !says(&words, &kobo_sdk::drawable(fact)),
                        "{id}, {screen} at chapter {read} says {fact}"
                    );
                }
            };
            let mut reader = reading(id, read);
            let mut runner = opened(&mut reader, CLARA_BW_METRICS);
            clean(&reader, "the cast");
            for _ in 1..runner.app().page_count {
                tap(&mut reader, &mut runner, "next");
                clean(&reader, "the cast");
            }
            let met: Vec<Who> = book.known(read).iter().map(|(who, _)| *who).collect();
            for who in met.iter().step_by(7) {
                tap(&mut reader, &mut runner, &screens::person_action(*who));
                assert_eq!(*runner.app().view(), View::Person(id.to_owned(), *who));
                clean(&reader, "a person");
                back(&mut reader, &mut runner);
            }
            tap(&mut reader, &mut runner, "where");
            clean(&reader, "where they are");
            back(&mut reader, &mut runner);
            back(&mut reader, &mut runner);
            clean(&reader, "the books");
        }
    }
}

#[test]
fn a_person_not_met_cannot_be_opened_by_any_action() {
    let shipped = books::shipped();
    let book = &shipped[0];
    let mut reader = reading(&book.id, 1);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    let met = book.known(1);
    assert!(!met.is_empty());
    for index in 0..book.cast().people.len() {
        let who = Who { own: false, index };
        if met.iter().any(|(known, _)| *known == who) {
            continue;
        }
        tap(&mut reader, &mut runner, &screens::person_action(who));
        assert_eq!(*runner.app().view(), View::Cast(book.id.clone()));
    }
}

#[test]
fn looking_for_a_later_name_says_what_looking_for_nobody_says() {
    let mut reader = reading("monte-cristo", 10);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    write_in(&mut reader, &mut runner, "find", "Haydee");
    let later = reader.words();
    write_in(&mut reader, &mut runner, "words", "Zebede");
    assert_eq!(later.replace("Haydee", "Zebede"), reader.words());
    write_in(&mut reader, &mut runner, "words", "dantes");
    assert!(says(&reader.words(), "Edmond Dantès"));
}

#[test]
fn reading_on_brings_people_in_and_going_back_takes_them_out() {
    let mut reader = reading("bleak-house", 10);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    let known = |runner: &AppRunner<App>| {
        let app = runner.app();
        app.book("bleak-house")
            .expect("a book")
            .called("Jo", app.place.chapter("bleak-house"))
            .iter()
            .any(|(_, known)| known.name == "Jo")
    };
    assert!(!known(&runner));
    tap(&mut reader, &mut runner, "on-one");
    assert_eq!(runner.app().place.chapter("bleak-house"), 11);
    assert!(known(&runner));
    tap(&mut reader, &mut runner, "back-one");
    assert!(!known(&runner));
    let again = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(again.app().place.chapter("bleak-house"), 10);
    assert_eq!(*again.app().view(), View::Cast("bleak-house".into()));
}

#[test]
fn a_chapter_is_chosen_by_its_part_and_its_number_there() {
    let mut reader = reading("war-and-peace", 0);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "where");
    tap(&mut reader, &mut runner, "part-1");
    // Book 2 begins after the 28 chapters of book 1.
    tap(&mut reader, &mut runner, "chapter-31");
    assert_eq!(runner.app().place.chapter("war-and-peace"), 31);
    assert!(says(&reader.words(), "Book 2, chapter 3"));
    tap(&mut reader, &mut runner, "where");
    tap(&mut reader, &mut runner, "not-started");
    assert_eq!(runner.app().place.chapter("war-and-peace"), 0);
}

#[test]
fn a_note_is_kept_with_its_person_and_can_be_cleared() {
    let mut reader = reading("bleak-house", 11);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    let (jo, _) = runner
        .app()
        .book("bleak-house")
        .expect("a book")
        .known(11)
        .into_iter()
        .find(|(_, known)| known.name == "Jo")
        .expect("met in chapter 11");
    tap(&mut reader, &mut runner, &screens::person_action(jo));
    write_in(&mut reader, &mut runner, "note", "Sweeps the crossing");
    assert!(reader.state.contains_key("book-bleak-house"));
    let mut again = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(*again.app().view(), View::Person("bleak-house".into(), jo));
    assert!(says(&reader.words(), "Sweeps the crossing"));
    tap(&mut reader, &mut again, "clear-note");
    assert!(
        !reader.state.contains_key("book-bleak-house"),
        "a book with nothing of the owner's needs no record"
    );
}

#[test]
fn a_book_of_the_owners_is_made_filled_in_and_removed() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "add-book");
    write_in(&mut reader, &mut runner, "new-title", "Emma");
    tap(&mut reader, &mut runner, "new-add");
    assert_eq!(*runner.app().view(), View::Cast("own-000".into()));
    write_in(&mut reader, &mut runner, "where", "3");
    tap(&mut reader, &mut runner, "add-person");
    write_in(&mut reader, &mut runner, "new-name", "Harriet Smith");
    write_in(&mut reader, &mut runner, "new-about", "At the school");
    tap(&mut reader, &mut runner, "new-add");
    let harriet = Who {
        own: true,
        index: 0,
    };
    assert_eq!(
        *runner.app().view(),
        View::Person("own-000".into(), harriet)
    );
    write_in(&mut reader, &mut runner, "add-name", "Harriet");
    let mut again = opened(&mut reader, CLARA_BW_METRICS);
    let known = again.app().books[10].known(3);
    assert_eq!(known[0].1.name, "Harriet Smith");
    assert_eq!(known[0].1.others, ["Harriet"]);
    assert_eq!(known[0].1.about, Some("At the school"));
    assert!(
        again.app().books[10].known(2).is_empty(),
        "the owner's own people wait for their chapter too"
    );
    back(&mut reader, &mut again);
    tap(&mut reader, &mut again, "remove");
    tap(&mut reader, &mut again, "remove-no");
    assert_eq!(again.app().books.len(), 11);
    tap(&mut reader, &mut again, "remove");
    tap(&mut reader, &mut again, "remove-yes");
    assert_eq!(again.app().books.len(), 10);
    assert_eq!(reader.state.keys().collect::<Vec<_>>(), [PLACE_KEY]);
}

#[test]
fn a_sent_list_is_kept_when_asked_and_its_file_goes_only_once_it_is_saved() {
    let mut reader = Reader::default();
    reader.send(LIST);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(*runner.app().view(), View::Sent);
    assert_eq!(runner.app().books.len(), 10, "nothing is added unasked");
    for (_, fact) in facts(std::str::from_utf8(LIST).expect("text")) {
        if fact != "Emma" {
            assert!(!says(&reader.words(), &fact), "the file is shown shut");
        }
    }
    reader.full = true;
    tap(&mut reader, &mut runner, "sent-keep");
    assert_eq!(reader.shelf.len(), 2, "the file stays while a save fails");
    assert!(!runner.app().can_suspend());
    reader.full = false;
    tap(&mut reader, &mut runner, "save-again");
    assert_eq!(reader.shelf.len(), 1, "only the list of files is left");
    assert!(runner.app().can_suspend());
    let again = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(again.app().books[10].own.title, "Emma");
}

#[test]
fn a_newer_copy_of_a_list_keeps_the_owners_notes_and_place() {
    let mut reader = Reader::default();
    reader.send(LIST);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "sent-keep");
    runner.app_mut().set_read("own-000", 3);
    let mr_knightley = Who {
        own: true,
        index: 2,
    };
    runner
        .app_mut()
        .change("own-000", |book| book.set_note(mr_knightley, "Next door"));
    tap(&mut reader, &mut runner, "sort");
    reader.send(b"title: emma\npart: = 55\n1 Mr. Knightley\n2 Somebody else");
    let mut again = opened(&mut reader, CLARA_BW_METRICS);
    back(&mut reader, &mut again);
    tap(&mut reader, &mut again, "look-at-sent");
    tap(&mut reader, &mut again, "sent-keep");
    let app = again.app();
    assert_eq!(app.books.len(), 11);
    assert_eq!(app.place.chapter("own-000"), 3);
    assert_eq!(app.books[10].own.people[0].note(), "Next door");
    assert!(app.books[10].find(true, "Harriet Smith").is_some());
}

#[test]
fn a_file_that_is_not_a_list_says_which_line_is_wrong_and_changes_nothing() {
    for (file, words) in [
        (&b"title: Emma\npart: = 55\n1 Emma\n60 Nobody"[..], "Line 4"),
        (&b"\xff\xfe\x00"[..], "plain text"),
        (&b"title: Emma\npart: Volume 1"[..], "Line 2"),
        (&b"Chapter one"[..], "name the book"),
        (&b"1 Emma"[..], "name the book"),
    ] {
        let mut reader = Reader::default();
        reader.send(file);
        let mut runner = opened(&mut reader, CLARA_BW_METRICS);
        assert!(reader.words().contains(words), "{words}");
        tap(&mut reader, &mut runner, "sent-remove");
        assert_eq!(runner.app().books.len(), 10);
        assert_eq!(reader.shelf.len(), 1);
    }
}

#[test]
fn a_damaged_place_puts_every_book_back_at_its_start() {
    let mut reader = reading("middlemarch", 40);
    reader.state.insert(PLACE_KEY.into(), b"{\"sch".to_vec());
    let runner = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(runner.app().place.chapter("middlemarch"), 0);
    assert!(reader.words().contains("back at the start"));
}

#[test]
fn a_place_from_a_newer_version_is_left_alone() {
    let mut reader = Reader::default();
    let newer = br#"{"schema":"characters","version":9,"payload":{}}"#.to_vec();
    reader.state.insert(PLACE_KEY.into(), newer.clone());
    let mut runner = AppRunner::with_metrics(App::new(), CLARA_BW_METRICS);
    let commands = runner.start();
    reader.settle(&mut runner, commands);
    assert!(matches!(runner.app().load, Load::Refused(_)));
    tap(&mut reader, &mut runner, "book-middlemarch");
    assert_eq!(reader.state[PLACE_KEY], newer);
}

#[test]
fn a_damaged_book_is_never_written_over() {
    let mut reader = reading("middlemarch", 5);
    for key in ["book-middlemarch", "book-own-004"] {
        reader.state.insert(key.into(), b"half a rec".to_vec());
    }
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    let (who, _) = runner.app().book("middlemarch").expect("a book").known(5)[0];
    tap(&mut reader, &mut runner, &screens::person_action(who));
    write_in(&mut reader, &mut runner, "note", "Something");
    assert!(reader.words().contains("could not be read"));
    for key in ["book-middlemarch", "book-own-004"] {
        assert_eq!(reader.state[key], b"half a rec");
    }
    assert_eq!(
        books::new_id(&runner.app().books).as_deref(),
        Some("own-000")
    );
    assert!(!runner.app().listed("own-004"));
}

#[test]
fn a_long_note_is_all_there_on_as_many_pages_as_it_takes() {
    // Every word is different, so a lost one cannot hide behind another.
    let words: Vec<String> = (0..130).map(|word| format!("word{word}")).collect();
    for metrics in panels() {
        let mut reader = reading("bleak-house", 11);
        let mut runner = opened(&mut reader, metrics);
        let (who, _) = runner.app().book("bleak-house").expect("a book").known(11)[0];
        tap(&mut reader, &mut runner, &screens::person_action(who));
        write_in(&mut reader, &mut runner, "note", &words.join(" "));
        let mut seen = reader.words();
        for _ in 1..runner.app().page_count {
            tap(&mut reader, &mut runner, "next");
            seen.push_str(&reader.words());
        }
        for word in &words {
            assert!(says(&seen, word), "{word} is missing at {metrics:?}");
        }
    }
}

#[test]
fn a_novel_is_found_through_its_author_and_back_goes_the_same_way() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "authors");
    tap(&mut reader, &mut runner, "letter-e");
    let page = runner.app().page;
    assert!(page > 0);
    assert!(says(&reader.words(), "Eliot, George"));
    let authors = runner.app().library.authors();
    let at = authors.iter().position(|a| a.filed == "Eliot, George");
    tap(&mut reader, &mut runner, &format!("author-{}", at.unwrap()));
    assert!(says(&reader.words(), "Silas Marner"));
    assert!(!says(&reader.words(), "Emma"));
    tap(&mut reader, &mut runner, "book-pg550");
    assert!(reader.words().contains("Chapter 1 read"));
    back(&mut reader, &mut runner);
    assert!(says(&reader.words(), "Adam Bede"));
    back(&mut reader, &mut runner);
    assert_eq!(runner.app().page, page);
    assert!(says(&reader.words(), "Eliot, George"));
}

#[test]
fn a_search_finds_a_novel_and_says_so_when_there_is_none() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    write_in(&mut reader, &mut runner, "search", "wuthering");
    assert!(says(&reader.words(), "Wuthering Heights"));
    write_in(&mut reader, &mut runner, "search", "zzyzx");
    assert!(!says(&reader.words(), "Wuthering Heights"));
    assert!(reader.words().contains("zzyzx"));
}

#[test]
fn a_place_and_a_note_in_one_of_the_thousand_are_kept_without_copying_its_list() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    write_in(&mut reader, &mut runner, "search", "wuthering");
    tap(&mut reader, &mut runner, "book-pg768");
    tap(&mut reader, &mut runner, "on-one");
    let known = runner.app().book("pg768").expect("a book").known(1);
    let (who, name) = (known[0].0, known[0].1.name.to_owned());
    tap(&mut reader, &mut runner, &screens::person_action(who));
    write_in(&mut reader, &mut runner, "note", "Tells the story");
    assert!(reader.state["book-pg768"].len() < 1000);
    let mut again = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(again.app().place.chapter("pg768"), 1);
    assert!(says(&reader.words(), "Tells the story"));
    assert!(says(&reader.words(), &name));
    back(&mut reader, &mut again);
    back(&mut reader, &mut again);
    assert!(says(&reader.words(), "You are reading"));
}

#[test]
fn a_novel_without_chapters_is_followed_by_how_much_is_read() {
    for metrics in panels() {
        let mut reader = Reader::default();
        let mut runner = opened(&mut reader, metrics);
        write_in(&mut reader, &mut runner, "search", "mrs. dalloway");
        tap(&mut reader, &mut runner, "book-pg71865");
        let words = reader.words().replace('\n', " ");
        assert!(
            words.contains("no chapters to count by"),
            "{metrics:?} {words}"
        );
        assert!(reader.words().contains("10% read"));
        look(&reader, &metrics, "a novel in tenths, not started");
        tap(&mut reader, &mut runner, "where");
        assert!(reader.words().contains("Tap how much of the book"));
        look(&reader, &metrics, "the tenths");
        tap(&mut reader, &mut runner, "chapter-3");
        assert!(says(&reader.words(), "New in this tenth"));
        assert!(!says(&reader.words(), "Bradshaw"));
        assert!(!reader.words().contains("hapter"));
        look(&reader, &metrics, "a cast by tenths");
        let known = runner.app().book("pg71865").expect("a book").known(3);
        let met = |name: &str| known.iter().any(|(_, known)| known.name.contains(name));
        assert!(met("Septimus") && !met("Bradshaw"));
        let who = known[0].0;
        tap(&mut reader, &mut runner, &screens::person_action(who));
        assert!(reader.words().contains("First named by 10%"));
        look(&reader, &metrics, "a person by tenths");
    }
}

#[test]
fn a_novel_sent_whole_is_read_in_turns_and_kept_with_its_people() {
    let mut reader = Reader::default();
    reader.send_as("epub", include_bytes!("../fixtures/alice.epub"));
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    assert!(reader.turns > 3, "{}", reader.turns);
    assert!(reader.words().contains("12 chapters"));
    assert!(!reader.words().contains("Hatter"));
    tap(&mut reader, &mut runner, "sent-keep");
    assert_eq!(reader.shelf.len(), 1, "the file is gone");
    for _ in 0..7 {
        tap(&mut reader, &mut runner, "on-one");
    }
    assert!(says(&reader.words(), "Hatter"));
    let again = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(again.app().place.chapter("own-000"), 7);
    assert!(says(&reader.words(), "Hatter"));
}

#[test]
fn a_novel_the_app_cannot_read_says_why_and_is_not_kept() {
    let mut reader = Reader::default();
    reader.send_as("epub", b"PK\x03\x04 and then nothing");
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    assert!(reader.words().contains("cannot be used"));
    tap(&mut reader, &mut runner, "sent-remove");
    assert_eq!(runner.app().books.len(), 10);
    assert_eq!(reader.shelf.len(), 1);
}

/// Every supported panel, at every text size a reader can be set to.
fn panels() -> Vec<DisplayMetrics> {
    let mut panels = Vec::new();
    for text_scale in TextScale::STEPS {
        for (width, height, ppi) in [(1072, 1448, 300), (1072, 1448, 391), (758, 1024, 212)] {
            panels.push(DisplayMetrics::for_panel(width, height, ppi, text_scale));
        }
    }
    panels
}

fn look(reader: &Reader, metrics: &DisplayMetrics, name: &str) {
    let screen = reader.screen.clone().expect("a screen");
    let chrome = Chrome::for_screen(&screen, false, Chrome::measuring(true).status);
    let found = screen.diagnostics(metrics, &chrome);
    assert!(!found.has_errors(), "{name} at {metrics:?}: {found:?}");
    if format!("{screen:?}").contains("Picture") {
        assert_eq!(reader.lost, 0, "{name} at {metrics:?} runs off its page");
    }
}

#[test]
fn every_screen_fits_every_panel_at_every_text_size() {
    for metrics in panels() {
        let mut reader = reading("war-and-peace", 28);
        let mut runner = opened(&mut reader, metrics);
        look(&reader, &metrics, "a cast");
        for (step, name) in [
            ("next", "a cast, second page"),
            ("menu", "the menu of a cast"),
            ("sort", "a cast by meeting"),
            ("where", "the parts"),
            ("part-9", "a long part"),
        ] {
            tap(&mut reader, &mut runner, step);
            look(&reader, &metrics, name);
        }
        back(&mut reader, &mut runner);
        back(&mut reader, &mut runner);
        write_in(&mut reader, &mut runner, "find", "prince");
        look(&reader, &metrics, "names found");
        write_in(&mut reader, &mut runner, "words", "nobody of the kind");
        look(&reader, &metrics, "nobody found");
        back(&mut reader, &mut runner);
        tap(&mut reader, &mut runner, "add-person");
        look(&reader, &metrics, "a new person");
        write_in(
            &mut reader,
            &mut runner,
            "new-name",
            &"Pavlovna ".repeat(13),
        );
        write_in(
            &mut reader,
            &mut runner,
            "new-about",
            &"a cousin ".repeat(44),
        );
        look(&reader, &metrics, "a new person with a long name");
        tap(&mut reader, &mut runner, "new-add");
        write_in(
            &mut reader,
            &mut runner,
            "add-name",
            &"Mikhaylovna ".repeat(9),
        );
        write_in(&mut reader, &mut runner, "note", &"a long note ".repeat(80));
        look(&reader, &metrics, "a person with everything");
        for _ in 1..runner.app().page_count {
            tap(&mut reader, &mut runner, "next");
            look(&reader, &metrics, "a person, a later page");
        }
        tap(&mut reader, &mut runner, "menu");
        look(&reader, &metrics, "the menu of a person");
        tap(&mut reader, &mut runner, "remove");
        look(&reader, &metrics, "removing a person");
    }
}

#[test]
fn the_screens_around_the_books_fit_every_panel_too() {
    for metrics in panels() {
        let mut reader = Reader::default();
        let mut runner = opened(&mut reader, metrics);
        look(&reader, &metrics, "the front page");
        for (step, name) in [
            ("next", "the second page of novels"),
            ("titles", "the titles"),
            ("letter-t", "the titles at a letter"),
            ("authors", "the authors"),
            ("letter-m", "the authors at a letter"),
            ("author-0", "an author"),
        ] {
            if step == "authors" {
                back(&mut reader, &mut runner);
            }
            tap(&mut reader, &mut runner, step);
            look(&reader, &metrics, name);
        }
        back(&mut reader, &mut runner);
        back(&mut reader, &mut runner);
        write_in(&mut reader, &mut runner, "search", "the");
        look(&reader, &metrics, "novels found");
        let mut reader = reading("les-miserables", 0);
        let mut runner = opened(&mut reader, metrics);
        look(&reader, &metrics, "a cast not started");
        back(&mut reader, &mut runner);
        look(&reader, &metrics, "the books");
        tap(&mut reader, &mut runner, "menu");
        look(&reader, &metrics, "the menu of the books");
        tap(&mut reader, &mut runner, "bring");
        look(&reader, &metrics, "how to send a list");
        back(&mut reader, &mut runner);
        tap(&mut reader, &mut runner, "add-book");
        look(&reader, &metrics, "a new book");
        write_in(
            &mut reader,
            &mut runner,
            "new-title",
            &"The Life ".repeat(13),
        );
        look(&reader, &metrics, "a new book with a long title");
        tap(&mut reader, &mut runner, "new-add");
        look(&reader, &metrics, "a cast with nobody in it");
        tap(&mut reader, &mut runner, "remove");
        look(&reader, &metrics, "removing a book");
        reader.send(LIST);
        let mut again = opened(&mut reader, metrics);
        back(&mut reader, &mut again);
        look(&reader, &metrics, "the books with a list waiting");
        tap(&mut reader, &mut again, "look-at-sent");
        look(&reader, &metrics, "a sent list");
    }
}
