//! The app as a whole: reading, marking, looking up, adding a text and coming
//! back.

use super::*;
use kobo_gloss::show::all_drawn;
use kobo_inbox::Sent;
use kobo_sdk::permissions::{shelf::Shelf as Blobs, store::Store};
use kobo_sdk::{DictionaryEntry, DisplayMetrics, TextScale, CLARA_BW_METRICS};
use std::collections::VecDeque;
use std::path::PathBuf;

/// A reader with the app on it: a store and a shelf that answer as the
/// runtime's do, in a folder of their own.
struct Reader {
    root: PathBuf,
    runner: AppRunner<Known>,
    /// The words the dictionaries were asked for.
    asked: Vec<String>,
}

impl Reader {
    fn new(name: &str, metrics: DisplayMetrics) -> Self {
        let root =
            std::env::temp_dir().join(format!("cobalt-knownwords-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for folder in ["data", "state"] {
            std::fs::create_dir_all(root.join(folder)).expect("a folder");
        }
        let mut reader = Self {
            root,
            runner: AppRunner::with_metrics(Known::default(), metrics),
            asked: Vec::new(),
        };
        reader.open();
        reader
    }

    fn open(&mut self) {
        let commands = self.runner.start();
        self.answer(commands);
    }

    fn answer(&mut self, commands: Vec<Command>) {
        let blobs = Blobs::new(self.root.join("data"));
        let store = Store::new(self.root.join("state"));
        let mut waiting: VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::Store(request) => {
                    let result = blobs
                        .handle(&request)
                        .unwrap_or_else(|| store.handle(&request));
                    waiting.extend(self.runner.store_result(result));
                }
                Command::Device(DeviceRequest::LookupWord { word, .. }) => self.asked.push(word),
                _ => {}
            }
        }
    }

    fn act(&mut self, name: &str) {
        let commands = self.runner.action(action_id(name));
        self.answer(commands);
    }

    fn back(&mut self) {
        let commands = self.runner.action(ActionId::BACK);
        self.answer(commands);
    }

    /// Closes the app and opens it again on what it saved.
    fn restart(&mut self, metrics: DisplayMetrics) {
        self.runner = AppRunner::with_metrics(Known::default(), metrics);
        self.asked.clear();
        self.open();
    }

    fn app(&self) -> &Known {
        self.runner.app()
    }

    fn shown(&mut self) -> Screen {
        let mut context = self.runner.context();
        self.runner.app_mut().screen(&mut context)
    }

    fn page(&self) -> &Open {
        self.app().open.as_ref().expect("an open text")
    }

    fn counts(&self) -> Counts {
        self.app().counts()
    }

    /// Opens the first of the texts that come with the app.
    fn read_first(&mut self) {
        self.act("text-0");
        self.act("begin");
        assert_eq!(self.app().route, Route::Reading);
    }

    /// Taps the first word of the page that is in this list, or in neither.
    fn tap(&mut self, knowing: Option<Knowing>) -> String {
        let at = self
            .page()
            .first(&self.app().shelf.words, knowing)
            .expect("such a word");
        self.act(&format!("word-{}-{}", at.0, at.1));
        self.page().key(at).expect("a word").to_owned()
    }

    /// Puts a file on the shelf as the computer does.
    fn send(&mut self, name: &str, kind: &str, bytes: &[u8]) {
        let sha256 = "5a".repeat(32);
        let sent = Sent {
            file: kobo_inbox::file_name(&sha256, kind),
            title: name.to_owned(),
            kind: kind.to_owned(),
            bytes: bytes.len() as u64,
            sha256,
        };
        let blobs = Blobs::new(self.root.join("data"));
        let list = kobo_inbox::encode(std::slice::from_ref(&sent));
        for (name, bytes) in [
            (sent.file, bytes.to_vec()),
            (kobo_inbox::MANIFEST.to_owned(), list),
        ] {
            let _ = blobs.handle(&StoreRequest::ShelfRemove { name: name.clone() });
            let answer = blobs.handle(&StoreRequest::ShelfWrite {
                name,
                offset: 0,
                bytes,
                last: true,
            });
            assert!(matches!(answer, Some(StoreResult::ShelfWritten { .. })));
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_page_is_read_by_tapping_the_strange_words_and_marking_the_rest() {
    let mut reader = Reader::new("page", CLARA_BW_METRICS);
    reader.read_first();
    let before = reader.counts();
    let word = reader.tap(None);
    assert_eq!(reader.app().shelf.words.get(&word), Some(Knowing::Learning));
    reader.act("rest");
    let after = reader.counts();
    assert_eq!((after.new, after.learning), (0, 1));
    assert_eq!(after.known, before.new - 1);
    // Every one of them can be taken back, and the tapped word stays.
    reader.act("undo");
    assert_eq!(reader.counts().new, before.new - 1);
    assert_eq!(reader.counts().learning, 1);
}

#[test]
fn the_words_and_the_place_are_there_after_a_restart() {
    let mut reader = Reader::new("restart", CLARA_BW_METRICS);
    reader.read_first();
    reader.act("rest");
    reader.act("next");
    let word = reader.tap(None);
    let (page, counts) = (reader.page().page, reader.counts());
    assert_eq!(page, 1);
    reader.restart(CLARA_BW_METRICS);
    assert_eq!(reader.app().route, Route::Reading);
    assert_eq!(reader.page().page, page);
    assert_eq!(reader.counts(), counts);
    assert_eq!(reader.app().shelf.words.get(&word), Some(Knowing::Learning));
    assert!(reader.app().ask.is_none(), "the marks are explained once");
}

#[test]
fn the_words_of_one_language_are_not_known_in_another() {
    let mut reader = Reader::new("languages", CLARA_BW_METRICS);
    reader.read_first();
    reader.act("rest");
    reader.back();
    reader.act("text-2");
    assert_eq!(reader.page().language, "de");
    assert_eq!(reader.counts().known, 0);
    reader.tap(None);
    reader.back();
    reader.back();
    reader.act("words");
    assert_eq!(reader.app().route, Route::Languages);
    reader.act("words-fr");
    assert_eq!(reader.app().route, Route::List);
    let (knowing, words) = reader.app().listing.clone().expect("a list");
    assert_eq!(knowing, Knowing::Known);
    assert!(words.len() > 50);
    reader.back();
    reader.back();
    assert_eq!(reader.app().route, Route::Library);
}

#[test]
fn a_dictionary_is_asked_once_for_a_word_and_not_at_all_when_there_is_none() {
    let mut reader = Reader::new("dictionary", CLARA_BW_METRICS);
    reader.read_first();
    reader.tap(None);
    assert_eq!(reader.asked.len(), 1);
    let word = reader.asked[0].clone();
    let commands = reader.runner.device_result(DeviceResult::Dictionary {
        word: word.clone(),
        entries: vec![DictionaryEntry {
            dictionary: "French".to_owned(),
            language: "fr".to_owned(),
            headword: word,
            definition: "what it means".to_owned(),
        }],
    });
    assert!(commands
        .iter()
        .any(|command| matches!(command, Command::SetScreen(_))));
    let meaning = |reader: &Reader| {
        reader
            .page()
            .chosen
            .as_ref()
            .map(|chosen| chosen.meaning.clone())
    };
    assert!(matches!(meaning(&reader), Some(Meaning::Found(_))));
    // The note opens on all that the dictionaries say.
    reader.act("card-0");
    assert_eq!(reader.app().route, Route::Meaning);
    assert!(all_drawn(&reader.shown(), &CLARA_BW_METRICS));
    reader.back();
    assert_eq!(reader.app().route, Route::Reading);
    reader.tap(None);
    assert_eq!(reader.asked.len(), 2);
    reader
        .runner
        .device_result(DeviceResult::Denied(DenyReason::Unsupported));
    assert_eq!(meaning(&reader), Some(Meaning::Without));
    reader.tap(None);
    assert_eq!(reader.asked.len(), 2);
    assert_eq!(meaning(&reader), Some(Meaning::Without));
}

#[test]
fn the_button_in_a_note_moves_the_word_to_the_other_list() {
    let mut reader = Reader::new("note", CLARA_BW_METRICS);
    reader.read_first();
    let word = reader.tap(None);
    reader.act("card-1");
    assert_eq!(reader.app().shelf.words.get(&word), Some(Knowing::Known));
    assert!(reader.page().chosen.is_none());
    assert_eq!(reader.tap(Some(Knowing::Known)), word);
    assert_eq!(reader.app().shelf.words.get(&word), Some(Knowing::Known));
    reader.act("card-1");
    assert_eq!(reader.app().shelf.words.get(&word), Some(Knowing::Learning));
    assert!(reader.page().chosen.is_some());
}

#[test]
fn a_text_from_the_computer_is_added_and_read_and_removed() {
    let mut reader = Reader::new("sent", CLARA_BW_METRICS);
    let text = SAMPLES[1].text;
    reader.send("leyenda", "txt", text.as_bytes());
    let commands = reader.runner.lifecycle(Lifecycle::Foreground);
    reader.answer(commands);
    let own = reader.app().saved.shelf.first().expect("the text").clone();
    assert_eq!(
        (own.title.as_str(), own.language.as_str()),
        ("leyenda", "es")
    );
    let blobs = Blobs::new(reader.root.join("data"));
    let left = blobs.handle(&StoreRequest::ShelfRead {
        name: kobo_inbox::file_name(&own.source, "txt"),
        offset: 0,
        length: 10,
    });
    assert_eq!(left, Some(StoreResult::Denied(StoreError::Missing)));
    reader.act("text-0");
    reader.act("begin");
    assert_eq!(reader.page().title, "leyenda");
    assert!(reader.counts().new > 50);
    // It is Spanish, and can be said to be something else.
    reader.act("menu");
    reader.act("language");
    assert_eq!(reader.app().route, Route::Language);
    reader.act("in-ca");
    assert_eq!(reader.page().language, "ca");
    reader.act("menu");
    reader.act("remove");
    reader.act("remove-now");
    assert_eq!(reader.app().route, Route::Library);
    assert!(reader.app().saved.shelf.is_empty());
    reader.restart(CLARA_BW_METRICS);
    assert!(reader.app().saved.shelf.is_empty());
}

#[test]
fn a_file_that_cannot_be_read_leaves_the_reason_on_the_first_screen() {
    let mut reader = Reader::new("refused", CLARA_BW_METRICS);
    reader.send("mukashi", "txt", "むかしむかしあるところに".as_bytes());
    let commands = reader.runner.lifecycle(Lifecycle::Foreground);
    reader.answer(commands);
    assert!(reader.app().saved.shelf.is_empty());
    let (_, words) = reader.app().notice.clone().expect("a reason");
    assert!(words.starts_with("mukashi was not added."), "{words}");
}

#[test]
fn a_list_of_words_that_cannot_be_read_is_never_written_over() {
    let mut reader = Reader::new("damaged", CLARA_BW_METRICS);
    let store = Store::new(reader.root.join("state"));
    let damaged = b"known-words 9\nsomething else".to_vec();
    let _ = store.handle(&StoreRequest::Save {
        key: store_key("fr"),
        value: damaged.clone(),
    });
    reader.act("text-0");
    assert_eq!(reader.app().ask, Some(Ask::Lost));
    reader.act("close");
    reader.act("rest");
    let kept = store.handle(&StoreRequest::Load {
        key: store_key("fr"),
    });
    assert_eq!(
        kept,
        StoreResult::Loaded {
            key: store_key("fr"),
            value: Some(damaged)
        }
    );
}

#[test]
fn a_full_list_takes_no_more_words_and_says_so() {
    let mut reader = Reader::new("full", CLARA_BW_METRICS);
    reader.read_first();
    let words = &mut reader.runner.app_mut().shelf.words;
    let mut at = 0;
    while words.size() + 60 < kobo_sdk::MAX_STORE_VALUE {
        words.set(&format!("{}{at}", "mot".repeat(12)), Knowing::Known);
        at += 1;
    }
    reader.act("rest");
    assert_eq!(reader.app().ask, Some(Ask::Full));
    assert!(reader.app().shelf.words.size() <= kobo_sdk::MAX_STORE_VALUE);
    assert!(reader.counts().new > 0);
}

#[test]
fn a_word_of_a_list_can_be_moved_and_taken_off() {
    let mut reader = Reader::new("list", CLARA_BW_METRICS);
    reader.read_first();
    reader.act("rest");
    reader.act("menu");
    reader.act("words");
    assert_eq!(reader.app().route, Route::List);
    let (_, words) = reader.app().listing.clone().expect("a list");
    reader.act("listed-3");
    reader.act("move");
    assert_eq!(
        reader.app().shelf.words.get(&words[3]),
        Some(Knowing::Learning)
    );
    reader.act("listed-3");
    reader.act("drop");
    assert_eq!(reader.app().shelf.words.get(&words[4]), None);
    // The copy for the computer is verified and offered, and Back leads out
    // to the page.
    reader.act("copy");
    assert_eq!(reader.app().route, Route::Copy);
    reader.act("export-confirm");
    assert!(reader.app().copy.as_ref().is_some_and(Export::is_ready));
    reader.back();
    reader.back();
    assert_eq!(reader.app().route, Route::Reading);
}

/// Turns through every page of what is open and checks each.
fn every_page(reader: &mut Reader, metrics: &DisplayMetrics, what: &str) {
    let mut last = None;
    for count in 0..30 {
        let screen = reader.shown();
        assert!(all_drawn(&screen, metrics), "{what}, page {count}");
        if last.as_ref() == Some(&screen) {
            return;
        }
        last = Some(screen);
        reader.runner.page_turn(true);
    }
    panic!("{what} has no last page");
}

#[test]
fn every_screen_is_drawn_whole_on_both_panels() {
    let small = DisplayMetrics {
        width: 758,
        height: 1024,
        pixels_per_inch: 212,
        text_scale: TextScale::Default,
    };
    for (name, panel) in [("clara", CLARA_BW_METRICS), ("nia", small)] {
        for text_scale in [TextScale::Smallest, TextScale::Default, TextScale::Huge] {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let mut reader = Reader::new(name, metrics);
            every_page(&mut reader, &metrics, "the texts");
            reader.act("add");
            assert!(
                all_drawn(&reader.shown(), &metrics),
                "adding a text on {name} at {text_scale:?}"
            );
            reader.back();
            reader.read_first();
            for size in saved::SIZES {
                reader.runner.app_mut().saved.size = size;
                let context = reader.runner.context();
                reader.runner.app_mut().set_type(&context);
                assert!(
                    all_drawn(&reader.shown(), &metrics),
                    "a page at {size} and {text_scale:?}"
                );
            }
            reader.act("rest");
            assert!(all_drawn(&reader.shown(), &metrics), "a page with undo");
            reader.act("menu");
            reader.act("words");
            every_page(&mut reader, &metrics, "the words");
            reader.back();
            reader.runner.app_mut().route = Route::Language;
            every_page(&mut reader, &metrics, "the languages of a text");
        }
    }
}
