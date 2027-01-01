//! The application run whole, against the store the runtime uses.

use super::library::NEW_CHAPTER;
use super::*;
use kobo_sdk::permissions::{shelf::Shelf as Files, store::Store, WriteFault};
use kobo_sdk::{AppRunner, Command, KeyModifiers, StoreRequest};
use kobo_ui::{Chrome, DisplayMetrics, Node, CLARA_BW_METRICS};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A reader with Draft on it: the application, the folder its store is in,
/// and the last screen it drew.
struct Reader {
    root: PathBuf,
    metrics: DisplayMetrics,
    runner: AppRunner<Draft>,
    queue: VecDeque<Command>,
    screen: Option<Screen>,
    orientation: Orientation,
    /// Which way a sideways page lies, as the application last said.
    turn: LandscapeTurn,
    listening: bool,
    watching: bool,
    /// What the reader's orientation sensor last said. `None` for a reader
    /// without one.
    sensor: Option<Orientation>,
    /// How many of the next writes the store refuses.
    refuse_writes: usize,
    /// Every key written, in order, for counting what typing costs.
    written: Vec<String>,
}

impl Reader {
    fn new() -> Self {
        Self::with_metrics(CLARA_BW_METRICS)
    }

    fn with_metrics(metrics: DisplayMetrics) -> Self {
        let root = std::env::temp_dir().join(format!(
            "cobalt-draft-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder for the store");
        let mut reader = Self {
            root,
            metrics,
            runner: AppRunner::with_metrics(Draft::default(), metrics),
            queue: VecDeque::new(),
            screen: None,
            orientation: Orientation::Portrait,
            turn: LandscapeTurn::Clockwise,
            listening: false,
            watching: false,
            sensor: None,
            refuse_writes: 0,
            written: Vec::new(),
        };
        reader.start();
        reader
    }

    /// Closes the application without a word, as a flat battery does, and
    /// starts it again on what reached the store.
    fn restart(&mut self) {
        self.runner = AppRunner::with_metrics(Draft::default(), self.metrics);
        self.queue.clear();
        self.screen = None;
        self.orientation = Orientation::Portrait;
        self.turn = LandscapeTurn::Clockwise;
        self.start();
    }

    fn start(&mut self) {
        let commands = self.runner.start();
        self.run(commands);
    }

    fn run(&mut self, commands: Vec<Command>) {
        self.queue.extend(commands);
        while let Some(command) = self.queue.pop_front() {
            let replies = match command {
                Command::SetScreen(screen) => {
                    self.screen = Some(screen);
                    Vec::new()
                }
                Command::SetOrientation(orientation) => {
                    self.orientation = orientation;
                    Vec::new()
                }
                Command::ListenForKeys(listening) => {
                    self.listening = listening;
                    Vec::new()
                }
                Command::TurnSideways(turn) => {
                    self.turn = turn;
                    Vec::new()
                }
                // Answered at once, as the runtime answers: with how the
                // reader is held, which is nothing until its sensor speaks.
                Command::WatchOrientation(watching) => {
                    self.watching = watching;
                    if watching {
                        self.runner.held(self.sensor)
                    } else {
                        Vec::new()
                    }
                }
                Command::Store(request) => {
                    let writes = matches!(
                        request,
                        StoreRequest::Save { .. } | StoreRequest::ShelfWrite { .. }
                    );
                    if let StoreRequest::Save { key, .. } = &request {
                        self.written.push(key.clone());
                    }
                    let fault = (writes && self.refuse_writes > 0).then(|| {
                        self.refuse_writes -= 1;
                        WriteFault::NoRoom
                    });
                    let result = Files::new(self.root.join("files"))
                        .handle_with_write_fault(&request, fault)
                        .unwrap_or_else(|| {
                            Store::new(self.root.join("state"))
                                .handle_with_write_fault(&request, fault)
                        });
                    self.runner.store_result(result)
                }
                Command::Device(_) => self.runner.device_result(DeviceResult::Bluetooth {
                    available: true,
                    enabled: false,
                    devices: Vec::new(),
                    restart_on_exit: false,
                }),
                _ => Vec::new(),
            };
            self.queue.extend(replies);
        }
    }

    fn tap(&mut self, name: &str) {
        let commands = self.runner.action(action_id(name));
        self.run(commands);
    }

    /// Types into the runtime's text field the application has open.
    fn type_into_field(&mut self, text: &str) {
        let commands = self.runner.type_text(text);
        self.run(commands);
    }

    fn back(&mut self) {
        let commands = self.runner.action(ActionId::BACK);
        self.run(commands);
    }

    /// Types on a connected keyboard.
    fn keys(&mut self, text: &str) {
        let commands = self.runner.type_keys(text);
        self.run(commands);
    }

    /// Writes `text` and presses only its last key.
    ///
    /// The page is set once for the run instead of once a character, which
    /// is what makes filling several pages quick enough to do seven ways. A
    /// line only ever breaks between words, so the pages a run passes
    /// through on the way are no fuller than the one it ends on.
    fn write(&mut self, text: &str) {
        let Some((last, rest)) = text
            .char_indices()
            .next_back()
            .map(|(at, last)| (last, &text[..at]))
        else {
            return;
        };
        let writing = self.runner.app_mut().writing.as_mut().expect("a page");
        for character in rest.chars() {
            writing.words.type_character(character);
        }
        self.keys(&last.to_string());
    }

    /// Turns the reader, on a reader that can tell.
    fn hold(&mut self, orientation: Orientation) {
        self.sensor = Some(orientation);
        assert!(self.watching, "the application asked how it is held");
        let commands = self.runner.held(self.sensor);
        self.run(commands);
    }

    fn key(&mut self, press: KeyPress) {
        let commands = self.runner.key(press);
        self.run(commands);
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen was drawn")
    }

    /// Every paragraph of prose on the screen, in order.
    fn prose(&self) -> Vec<String> {
        self.screen()
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::RichText { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn says(&self, words: &str) -> bool {
        format!("{:?}", self.screen()).contains(words)
    }

    fn stored(&self, key: &str) -> Option<String> {
        std::fs::read(self.root.join("state").join(key))
            .ok()
            .map(|bytes| String::from_utf8(bytes).expect("stored text"))
    }

    fn stored_keys(&self) -> Vec<String> {
        let mut keys = std::fs::read_dir(self.root.join("state"))
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        keys.sort();
        keys
    }

    /// Whether the keys are drawn on the panel.
    fn has_keys(&self) -> bool {
        self.screen()
            .nodes
            .iter()
            .any(|node| matches!(node, Node::Grid { .. }))
    }

    /// Fails unless everything on the screen is drawn whole, as the runtime
    /// would lay it out for the way the reader is held.
    fn assert_fits(&self, when: &str) {
        self.assert_drawn_whole(self.screen(), when);
    }

    fn assert_drawn_whole(&self, screen: &Screen, when: &str) {
        let metrics = self.metrics.oriented(self.orientation);
        let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
        let diagnostics = kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::with_reading_scale(screen.text_scale.unwrap_or(metrics.text_scale), || {
                screen.diagnostics(&metrics, &chrome)
            })
        });
        assert!(
            !diagnostics.has_errors(),
            "{when}: {:?}",
            diagnostics.issues
        );
    }

    fn pages(&self) -> usize {
        self.runner
            .app()
            .writing
            .as_ref()
            .map_or(0, |writing| writing.pages.count())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const SENTENCE: &str =
    "The light came up over the water, grey and then pearl and then, all at once, gold. ";

fn caret() -> String {
    CARET.to_string()
}

#[test]
fn the_first_thing_a_new_owner_sees_is_a_page_with_keys_and_a_way_to_the_menu() {
    let reader = Reader::new();
    assert!(
        reader.listening,
        "the application asks for a keyboard's keys"
    );
    assert_eq!(
        reader.prose(),
        [
            caret(),
            "Touch the top of the page for the menu.".to_owned()
        ]
    );
    assert!(reader.has_keys(), "the keys are on the panel");
    let screen = reader.screen();
    assert!(screen.reading && screen.auto_hide_top_bar && screen.owns_back);
    reader.assert_fits("a blank page");
    // Nothing was written, so nothing is stored but the choice of page.
    assert_eq!(reader.stored_keys(), ["settings"]);
}

#[test]
fn a_connected_keyboard_writes_on_the_page_and_puts_the_drawn_keys_away() {
    let mut reader = Reader::new();
    reader.keys("Nobody looked up");
    assert_eq!(reader.prose(), [format!("Nobody looked up{CARET}")]);
    assert!(!reader.has_keys(), "the keys gave their room to the page");
    assert!(reader.says("3 words"));
    reader.keys(".\n");
    assert!(reader.says("3 words"));
    reader.keys("She had meant to leave a note.");
    assert_eq!(
        reader.prose(),
        [
            "Nobody looked up.".to_owned(),
            format!("She had meant to leave a note.{CARET}")
        ]
    );
    // The paragraph being written is in full ink, the one before it is not.
    let dimmed = reader
        .screen()
        .nodes
        .iter()
        .filter_map(|node| match node {
            Node::RichText { spans, .. } => Some(spans.iter().any(|span| span.presentation.muted)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(dimmed, [true, false]);
    reader.assert_fits("two paragraphs");
}

#[test]
fn the_footer_counts_from_the_first_letter_until_the_word_is_erased() {
    let mut reader = Reader::new();
    reader.keys("One.\nT");
    assert!(reader.says("2 words"));
    reader.keys("wo  ");
    assert!(reader.says("2 words"));
    reader.key(KeyPress::plain(Key::Character('a')));
    assert!(reader.says("3 words"));
    reader.key(KeyPress::plain(Key::Backspace));
    assert!(reader.says("2 words"));
    reader.key(KeyPress::plain(Key::Backspace));
    assert!(reader.says("2 words"));
}

#[test]
fn the_keys_on_the_panel_write_the_same_page_and_stay_where_they_are() {
    let mut reader = Reader::new();
    // q, shift then w, space, the key that rubs out, and Enter.
    for key in ["kb.r0c0", "kb.shift", "kb.r0c1", "kb.space", "kb.r0c2"] {
        reader.tap(key);
    }
    assert_eq!(reader.prose(), [format!("qW e{CARET}")]);
    reader.tap("kb.backspace");
    assert_eq!(reader.prose(), [format!("qW {CARET}")]);
    reader.tap("kb.enter");
    assert_eq!(reader.prose(), ["qW".to_owned(), caret()]);
    assert!(reader.has_keys());
    reader.assert_fits("typed on the panel");
    reader.tap(KEYS);
    assert!(!reader.has_keys());
    assert!(reader.says("1 word"));
    assert!(reader.says("Show keys"));
    reader.tap(KEYS);
    assert!(reader.has_keys());
}

#[test]
fn words_reach_the_store_at_the_end_of_each_word_and_not_on_every_key() {
    let mut reader = Reader::new();
    reader.written.clear();
    // A key at a time, as they arrive, each answered before the next.
    for character in "grey and".chars() {
        reader.keys(&character.to_string());
    }
    // One word ended. The draft's piece and the list that names it.
    assert_eq!(reader.stored("d0.0").as_deref(), Some("grey \n"));
    assert!(reader.stored(LIST_KEY).is_some());
    for character in " then pearl ".chars() {
        reader.keys(&character.to_string());
    }
    assert_eq!(
        reader.stored("d0.0").as_deref(),
        Some("grey and then pearl \n")
    );
    let pieces = reader
        .written
        .iter()
        .filter(|key| key.as_str() == "d0.0")
        .count();
    assert_eq!(pieces, 4, "one write a word: {:?}", reader.written);
    let lists = reader
        .written
        .iter()
        .filter(|key| key.as_str() == LIST_KEY)
        .count();
    assert_eq!(lists, 1, "the list is written when the draft is first kept");
}

#[test]
fn a_completed_sentence_survives_restart_without_a_space_or_timer() {
    let mut r = Reader::new();
    r.tap(NEW_BOOK);
    for sentence in [
        "At last the sun came up.",
        "Already?",
        "Yes!",
        "Later…",
        "終。",
        "真的？",
        "好！",
    ] {
        r.keys(sentence);
        r.restart();
        let writing = r.runner.app().writing.as_ref().expect("chapter reopened");
        assert_eq!(writing.words.paragraphs().last().unwrap(), sentence);
        r.keys("\n");
    }
}

#[test]
fn a_reader_that_dies_mid_sentence_opens_on_the_same_page_with_every_finished_word() {
    let mut reader = Reader::new();
    reader.keys("The harbour was awake.\nNobody looked u");
    reader.restart();
    assert_eq!(
        reader.prose(),
        [
            "The harbour was awake.".to_owned(),
            format!("Nobody looked {CARET}")
        ]
    );
    // And it is the same draft, not a second one.
    reader.keys("up");
    reader.back();
    assert!(reader.says("Drafts"));
    assert!(reader.says("The harbour was awake."));
    assert!(reader.says("7 words"), "{:?}", reader.screen());
    assert_eq!(reader.runner.app().shelf.newest_first().len(), 1);
}

#[test]
fn a_page_that_fills_turns_to_the_next_and_every_page_is_drawn_whole() {
    for (sideways, keys, larger) in [
        (false, false, 0),
        (false, true, 0),
        (true, false, 0),
        (true, true, 2),
        (false, false, 4),
        (true, false, 8),
    ] {
        let mut reader = Reader::new();
        let shape = format!("sideways {sideways}, keys {keys}, {larger} sizes up");
        reader.keys("x");
        if sideways {
            reader.tap(TURN);
        }
        for _ in 0..larger {
            reader.tap(LARGER);
        }
        if keys {
            reader.tap(KEYS);
        }
        let mut turned = 0;
        let mut pages = reader.pages();
        let mut typed = 0;
        while turned < 2 && typed < 400 {
            // Mostly sentences, with a paragraph break now and then so the
            // gaps between paragraphs are in the measuring too.
            for word in SENTENCE.split_inclusive(' ') {
                let before = reader.screen().clone();
                reader.write(word);
                // The fullest a page gets is the moment before it turns,
                // so that page and the one it turned to are the two checked.
                if reader.pages() > pages {
                    turned += 1;
                    reader.assert_drawn_whole(&before, &format!("{shape}, page {pages} full"));
                    reader.assert_fits(&format!("{shape}, page {} begun", pages + 1));
                }
                pages = reader.pages();
            }
            typed += 1;
            if typed % 3 == 0 {
                reader.keys("\n");
            }
        }
        assert_eq!(turned, 2, "{shape}: the page never filled");
        // The caret is on the last page, at the end of what was typed.
        assert!(
            reader
                .prose()
                .last()
                .is_some_and(|last| last.ends_with(CARET)),
            "{shape}"
        );
        // Reading back, each earlier page is whole and says where it is.
        for back in 1..=2 {
            reader.key(KeyPress::plain(Key::PageUp));
            reader.assert_fits(&format!("{shape}, {back} pages back"));
            assert!(!reader.prose().iter().any(|text| text.contains(CARET)));
            if !keys {
                assert!(reader.says(&format!("Page {} of {}", pages - back, pages)));
            }
        }
        // A key pressed while reading back writes, on the page being written.
        reader.keys("and");
        assert!(reader
            .prose()
            .last()
            .is_some_and(|last| last.ends_with(&format!("and{CARET}"))));
    }
}

#[test]
fn every_word_typed_is_on_exactly_one_page() {
    let mut reader = Reader::new();
    let mut written = String::new();
    for sentence in 0..40 {
        for word in SENTENCE.split_inclusive(' ') {
            reader.write(word);
        }
        written.push_str(SENTENCE);
        if sentence % 4 == 3 {
            reader.keys("\n");
        }
    }
    let pages = reader.pages();
    assert!(pages > 2, "{pages} pages");
    let mut read = Vec::new();
    for _ in 1..pages {
        reader.key(KeyPress::plain(Key::PageUp));
    }
    for page in 0..pages {
        read.extend(reader.prose());
        if page + 1 < pages {
            reader.key(KeyPress::plain(Key::PageDown));
        }
    }
    let read = read.join(" ").replace(CARET, "");
    assert_eq!(
        read.split_whitespace().collect::<Vec<_>>(),
        written.split_whitespace().collect::<Vec<_>>()
    );
}

#[test]
fn an_arrow_turns_a_page_and_stops_at_either_end() {
    for (back, on) in [(Key::Left, Key::Right), (Key::Up, Key::Down)] {
        let mut reader = Reader::new();
        while reader.pages() < 3 {
            reader.write(SENTENCE);
        }
        let last = reader.prose();
        reader.key(KeyPress::plain(on));
        assert_eq!(reader.prose(), last, "{on:?} past the last page");

        let mut pages = vec![last];
        for _ in 1..3 {
            reader.key(KeyPress::plain(back));
            assert_ne!(Some(&reader.prose()), pages.last(), "{back:?}");
            pages.push(reader.prose());
        }
        reader.key(KeyPress::plain(back));
        assert_eq!(
            Some(&reader.prose()),
            pages.last(),
            "{back:?} before the first"
        );

        // With another key held it is a shortcut, and the page stays.
        let shortcut = KeyPress {
            modifiers: KeyModifiers {
                command: true,
                ..KeyModifiers::NONE
            },
            ..KeyPress::plain(on)
        };
        reader.key(shortcut);
        assert_eq!(
            Some(&reader.prose()),
            pages.last(),
            "a shortcut with {on:?}"
        );

        while let Some(page) = pages.pop() {
            assert_eq!(reader.prose(), page, "{on:?}");
            reader.key(KeyPress::plain(on));
        }
    }
}

#[test]
fn words_broken_after_a_hyphen_or_part_way_through_are_all_on_some_page() {
    let mut reader = Reader::new();
    let mut written = String::new();
    // Compounds a line may break after any hyphen of, and now and then a
    // run with no break in it at all that is longer than a line. Where such
    // a run is cut is the platform's to decide; what is checked here is
    // that every letter either side of the cut is on a page.
    for run in 0..60 {
        let words = if run % 7 == 6 {
            format!("{} ", "unbroken".repeat(12))
        } else {
            "mother-of-pearl-and-salt-and-wind-and-water grey-green ".to_owned()
        };
        reader.write(&words);
        written.push_str(&words);
    }
    let pages = reader.pages();
    assert!(pages > 2, "{pages} pages");
    for _ in 1..pages {
        reader.key(KeyPress::plain(Key::PageUp));
    }
    let mut read = String::new();
    for page in 0..pages {
        read.extend(reader.prose());
        if page + 1 < pages {
            reader.key(KeyPress::plain(Key::PageDown));
        }
    }
    let marks = |text: &str| {
        text.chars()
            .filter(|character| !character.is_whitespace() && *character != CARET)
            .collect::<String>()
    };
    assert_eq!(marks(&read), marks(&written));
}

#[test]
fn erasing_back_over_the_top_of_a_page_returns_to_the_page_before() {
    let mut reader = Reader::new();
    let mut sentences = 0;
    while reader.pages() < 2 {
        for word in SENTENCE.split_inclusive(' ') {
            reader.write(word);
        }
        sentences += 1;
    }
    let word_back = KeyPress {
        modifiers: KeyModifiers {
            control: true,
            ..KeyModifiers::NONE
        },
        ..KeyPress::plain(Key::Backspace)
    };
    let mut erased = 0;
    while reader.pages() > 1 {
        reader.key(word_back);
        reader.assert_fits("erasing back");
        erased += 1;
        assert!(erased < 200, "the second page never closed");
    }
    assert!(reader
        .prose()
        .last()
        .is_some_and(|last| last.ends_with(CARET)));
    let words = SENTENCE.split_whitespace().count() * sentences - erased;
    reader.keys("\n");
    assert!(reader.says(&word_count(words)), "{words} words");
}

#[test]
fn a_long_draft_is_kept_in_pieces_and_comes_back_whole() {
    let mut reader = Reader::new();
    let paragraph = SENTENCE.repeat(30);
    let paragraphs = manuscript::PIECE_BYTES / paragraph.len() + 2;
    // Put straight into the draft rather than typed, which would set the
    // page for every one of a hundred thousand keys.
    {
        let writing = reader.runner.app_mut().writing.as_mut().expect("a page");
        for _ in 0..paragraphs {
            for character in paragraph.chars() {
                writing.words.type_character(character);
            }
            writing.words.new_paragraph();
        }
    }
    reader.keys("The end. ");
    assert_eq!(
        reader.stored_keys(),
        ["d0.0", "d0.1", LIST_KEY, SETTINGS_KEY]
    );
    let expected = reader
        .runner
        .app()
        .writing
        .as_ref()
        .expect("a page")
        .words
        .clone();
    reader.restart();
    let restored = &reader.runner.app().writing.as_ref().expect("a page").words;
    assert_eq!(restored, &expected);
    assert_eq!(restored.words(), expected.words());
    assert!(reader
        .prose()
        .last()
        .is_some_and(|last| last.ends_with(&format!("The end. {CARET}"))));
    reader.assert_fits("a long draft reopened");
    // Typing on rewrites the last piece and leaves the closed one alone.
    reader.written.clear();
    reader.keys("More ");
    assert_eq!(reader.written, ["d0.1"]);
}

#[test]
fn a_paragraph_ended_as_a_piece_closes_is_still_ended_after_a_restart() {
    let mut reader = Reader::new();
    let paragraph = SENTENCE.repeat(30);
    {
        let writing = reader.runner.app_mut().writing.as_mut().expect("a page");
        while writing.words.pieces() == 1 {
            for character in paragraph.chars() {
                writing.words.type_character(character);
            }
            // Stopped one paragraph short of the Enter that closes a piece.
            if writing
                .words
                .piece(0)
                .is_some_and(|piece| piece.len() >= manuscript::PIECE_BYTES)
            {
                break;
            }
            writing.words.new_paragraph();
        }
    }
    // The Enter that closes the piece, pressed on the keyboard, and then
    // nothing more before the battery dies.
    reader.keys("\n");
    assert_eq!(reader.stored("d0.1").as_deref(), Some("\n"));
    let paragraphs = reader
        .runner
        .app()
        .writing
        .as_ref()
        .expect("a page")
        .words
        .paragraphs()
        .len();
    reader.restart();
    let restored = &reader.runner.app().writing.as_ref().expect("a page").words;
    assert_eq!(restored.paragraphs().len(), paragraphs);
    assert_eq!(restored.paragraphs().last().map(String::as_str), Some(""));
    assert_eq!(restored.pieces(), 2);
    // So the next words start a paragraph of their own.
    reader.keys("New. ");
    assert_eq!(reader.prose().last(), Some(&format!("New. {CARET}")));
}

#[test]
fn a_draft_with_a_piece_missing_from_its_middle_is_not_opened_as_its_first_piece() {
    let mut reader = Reader::new();
    reader.keys("First piece. ");
    reader.back();
    // A third piece survives where the second is gone.
    let state = reader.root.join("state");
    std::fs::write(state.join("d0.2"), "Third piece.\n").expect("a later piece");
    reader.restart();
    reader.tap("open-0");
    assert!(reader.says("could not be read"), "{:?}", reader.screen());
    reader.keys("written over the gap");
    reader.back();
    assert_eq!(reader.stored("d0.0").as_deref(), Some("First piece. \n"));
    assert_eq!(reader.stored("d0.2").as_deref(), Some("Third piece.\n"));
    assert_eq!(reader.stored("d0.1"), None);
}

#[test]
fn a_page_nothing_was_written_on_is_not_kept_as_a_draft() {
    let mut reader = Reader::new();
    reader.back();
    assert!(reader.says("No drafts."));
    assert_eq!(reader.stored_keys(), [SETTINGS_KEY]);
    assert!(!reader.has_keys() || reader.says("New draft"));
    reader.tap(NEW);
    reader.keys("x");
    reader.key(KeyPress::plain(Key::Backspace));
    reader.back();
    assert!(reader.says("No drafts."), "{:?}", reader.screen());
    assert!(!reader
        .stored_keys()
        .iter()
        .any(|key| key.starts_with('d') && key != LIST_KEY));
    reader.assert_fits("an empty list");
}

#[test]
fn the_list_shows_each_draft_by_its_first_words_newest_first_and_opens_it() {
    let mut reader = Reader::new();
    reader.keys("First thoughts on the harbour. ");
    reader.back();
    reader.tap(NEW);
    reader.keys("Second thoughts. ");
    reader.back();
    let listed = format!("{:?}", reader.screen());
    let second = listed.find("Second thoughts.").expect("the newer draft");
    let first = listed
        .find("First thoughts on the harbour.")
        .expect("the older draft");
    assert!(reader.says("5 words") && reader.says("2 words"));
    assert!(second > 0 && first > 0);
    reader.assert_fits("the list of drafts");
    reader.tap("open-0");
    assert_eq!(
        reader.prose(),
        [format!("First thoughts on the harbour. {CARET}")]
    );
    // Left open, so it is the one a restart comes back to.
    reader.restart();
    assert_eq!(
        reader.prose(),
        [format!("First thoughts on the harbour. {CARET}")]
    );
}

#[test]
fn deleting_a_draft_asks_first_and_then_removes_every_piece_of_it() {
    let mut reader = Reader::new();
    reader.keys("Keep me. ");
    reader.back();
    reader.tap(NEW);
    reader.keys("Lose me. ");
    reader.back();
    reader.tap("menu-1");
    assert!(reader.says("Copy to computer") && reader.says("Delete"));
    reader.tap("delete-1");
    assert!(reader.says("Delete this draft?") && reader.says("Lose me."));
    reader.assert_fits("the question");
    reader.tap(DELETE_NO);
    assert!(reader.stored("d1.0").is_some());
    reader.tap("menu-1");
    reader.tap("delete-1");
    reader.tap(DELETE_YES);
    assert!(!reader.says("Lose me."));
    assert!(reader.says("Keep me."));
    assert_eq!(reader.stored_keys(), ["d0.0", LIST_KEY, SETTINGS_KEY]);
    reader.restart();
    assert!(reader.says("Keep me.") && !reader.says("Lose me."));
}

#[test]
fn words_that_could_not_be_saved_are_said_and_kept_until_they_can_be() {
    let mut reader = Reader::new();
    reader.keys("Kept ");
    reader.refuse_writes = 1;
    reader.keys("somehow ");
    assert!(reader.says("could not be saved"), "{:?}", reader.screen());
    assert!(!reader.runner.app().can_suspend());
    reader.assert_fits("the failure");
    assert_eq!(reader.stored("d0.0").as_deref(), Some("Kept \n"));
    // Keys do nothing while the page is not on the panel.
    reader.keys("lost?");
    // Leaving the page lets go of nothing, and opening the draft again
    // brings back the words the store never took, not the older ones it
    // still holds.
    reader.back();
    assert!(reader.says("Drafts"), "{:?}", reader.screen());
    reader.tap("open-0");
    assert!(reader.says("could not be saved"), "{:?}", reader.screen());
    assert_eq!(reader.stored("d0.0").as_deref(), Some("Kept \n"));
    reader.tap(SAVE_AGAIN);
    assert_eq!(reader.stored("d0.0").as_deref(), Some("Kept somehow \n"));
    assert_eq!(reader.prose(), [format!("Kept somehow {CARET}")]);
    assert!(reader.runner.app().can_suspend());
}

#[test]
fn a_draft_with_a_piece_that_cannot_be_read_is_left_exactly_as_it_is() {
    let mut reader = Reader::new();
    reader.keys("Good words. ");
    reader.back();
    let piece = reader.root.join("state").join("d0.0");
    std::fs::write(&piece, [0xff, 0xfe, 0x00]).expect("a damaged piece");
    reader.tap("open-0");
    assert!(reader.says("could not be read"));
    reader.keys("typed over it");
    reader.back();
    assert!(reader.says("Drafts"));
    assert_eq!(
        std::fs::read(&piece).expect("still there"),
        [0xff, 0xfe, 0x00]
    );
    // And it is not the draft a restart comes back to.
    reader.restart();
    assert!(reader.says("Drafts"));
}

#[test]
fn a_draft_is_listed_again_when_the_list_of_drafts_is_lost() {
    let mut reader = Reader::new();
    reader.keys("Still here. ");
    reader.back();
    std::fs::write(reader.root.join("state").join(LIST_KEY), b"not a list").expect("damage");
    reader.restart();
    assert!(reader.says("Drafts"));
    reader.tap("open-0");
    assert_eq!(reader.prose(), [format!("Still here. {CARET}")]);
    reader.back();
    assert!(reader.says("Still here."), "named again once it was opened");
}

#[test]
fn a_list_written_by_a_later_release_is_not_opened_or_written_over() {
    let mut reader = Reader::new();
    reader.keys("Mine. ");
    reader.back();
    let list = reader.root.join("state").join(LIST_KEY);
    let newer = reader
        .stored(LIST_KEY)
        .expect("a list")
        .replace("\"version\":1", "\"version\":2");
    std::fs::write(&list, &newer).expect("a newer list");
    reader.restart();
    assert!(reader.says("Update Draft"));
    reader.keys("typed anyway");
    assert_eq!(std::fs::read_to_string(&list).expect("the list"), newer);
}

#[test]
fn turning_the_reader_sideways_is_remembered_and_sets_the_page_wider() {
    let mut reader = Reader::new();
    reader.keys(&SENTENCE.repeat(3));
    let upright = reader.prose();
    reader.tap(PAGE_MORE);
    assert!(reader.says("Turn sideways"));
    reader.tap(TURN);
    assert_eq!(reader.orientation, Orientation::Landscape);
    assert_eq!(reader.prose(), upright, "the same words, on a wider page");
    reader.assert_fits("sideways");
    reader.back();
    reader.assert_fits("the list, sideways");
    reader.restart();
    assert_eq!(reader.orientation, Orientation::Landscape);
    reader.tap(LIST_MORE);
    assert!(reader.says("Turn upright"));
    reader.tap(TURN);
    assert_eq!(reader.orientation, Orientation::Portrait);
}

#[test]
fn a_reader_that_can_tell_how_it_is_held_turns_the_page_by_being_turned() {
    let mut reader = Reader::new();
    reader.keys(&SENTENCE.repeat(3));
    let upright = reader.prose();
    reader.tap(PAGE_MORE);
    assert!(
        reader.says("Turn sideways"),
        "not yet known to have a sensor"
    );
    reader.back();

    reader.hold(Orientation::Landscape);
    assert_eq!(reader.orientation, Orientation::Landscape);
    assert_eq!(reader.prose(), upright, "the same words, on a wider page");
    reader.assert_fits("turned by the reader");
    // The switch is gone from both menus: the next tilt would undo it.
    reader.tap(PAGE_MORE);
    assert!(reader.says("Larger text"));
    assert!(!reader.says("Turn upright") && !reader.says("Turn sideways"));
    reader.back();
    reader.back();
    reader.tap(LIST_MORE);
    assert!(reader.says("Bluetooth keyboard"));
    assert!(!reader.says("Turn upright") && !reader.says("Turn sideways"));
    reader.back();

    reader.hold(Orientation::Portrait);
    assert_eq!(reader.orientation, Orientation::Portrait);
    reader.assert_fits("turned back");
    // Told the same thing twice, it does nothing twice.
    let before = reader.written.len();
    reader.hold(Orientation::Portrait);
    assert_eq!(reader.written.len(), before);
}

#[test]
fn a_reader_already_on_its_side_opens_that_way_whatever_was_chosen_before() {
    let mut reader = Reader::new();
    reader.keys("Upright last time. ");
    reader.sensor = Some(Orientation::Landscape);
    reader.restart();
    assert_eq!(reader.orientation, Orientation::Landscape);
    assert_eq!(reader.prose(), [format!("Upright last time. {CARET}")]);
    reader.assert_fits("opened on its side");
    reader.tap(PAGE_MORE);
    assert!(!reader.says("Turn upright"));
}

#[test]
fn a_reader_that_cannot_tell_keeps_the_switch_in_the_menu_and_out_of_the_page() {
    let mut reader = Reader::new();
    reader.keys("Words. ");
    // Nothing on the page says anything about turning.
    assert!(!reader.says("Turn sideways"));
    assert!(reader.screen().auto_hide_top_bar);
    reader.tap(PAGE_MORE);
    assert!(reader.says("Turn sideways"));
    reader.tap(TURN);
    assert_eq!(reader.orientation, Orientation::Landscape);
    assert!(!reader.says("Turn upright"), "the menu closed behind it");
    reader.tap(PAGE_MORE);
    assert!(reader.says("Turn upright"));
}

#[test]
fn the_size_of_the_page_is_the_writers_and_is_remembered() {
    let mut reader = Reader::new();
    reader.write(&SENTENCE.repeat(12));
    let original_pages = reader.pages();
    reader.tap(PAGE_MORE);
    for _ in 0..6 {
        reader.tap(LARGER);
        reader.assert_fits("a larger page");
    }
    assert!(
        reader.says("Larger text"),
        "the menu stays open while stepping"
    );
    assert!(
        reader.pages() > original_pages,
        "larger words take more pages"
    );
    let chosen = reader.screen().text_scale;
    assert_eq!(chosen, Some(TextScale::Largest));
    reader.restart();
    assert_eq!(reader.screen().text_scale, chosen);
    reader.tap(SMALLER);
    assert_eq!(reader.screen().text_scale, Some(TextScale::Huge));
}

#[test]
fn a_copy_for_the_computer_is_the_draft_as_paragraphs_of_plain_text() {
    let mut reader = Reader::new();
    reader.keys("The harbour was awake.\nNobody looked up. ");
    reader.tap(PAGE_MORE);
    reader.tap(COPY);
    assert!(reader.says("Save a copy") && reader.says("The harbour was awake."));
    reader.assert_fits("the copy screen");
    reader.tap(COPY_CONFIRM);
    assert!(
        reader.says("Ready for your computer"),
        "{:?}",
        reader.screen()
    );
    let offer = kobo_sdk::exports::Offer::restore(
        reader
            .stored(kobo_sdk::exports::OFFER_KEY)
            .expect("an offer")
            .as_bytes(),
    )
    .expect("a readable offer");
    let copied = std::fs::read(reader.root.join("files").join(&offer.digest)).expect("the copy");
    assert_eq!(
        String::from_utf8(copied).expect("text"),
        "The harbour was awake.\n\nNobody looked up.\n"
    );
    reader.back();
    assert_eq!(
        reader.prose().last().map(String::as_str),
        Some(format!("Nobody looked up. {CARET}").as_str())
    );
}

#[test]
fn a_draft_can_be_copied_from_the_list_without_being_left_open() {
    let mut reader = Reader::new();
    reader.keys("From the list. ");
    reader.back();
    reader.tap("menu-0");
    reader.tap("copy-0");
    assert!(reader.says("Save a copy") && reader.says("From the list."));
    reader.back();
    assert!(reader.says("Drafts"));
    reader.restart();
    assert!(reader.says("Drafts"), "it was opened only to be copied");
}

#[test]
fn the_keyboard_screen_is_reached_from_the_page_and_returns_to_it() {
    let mut reader = Reader::new();
    reader.keys("Words. ");
    reader.tap(PAGE_MORE);
    reader.tap(KEYBOARD);
    assert!(reader.says("Bluetooth") && reader.says("Turn on to find a keyboard"));
    reader.assert_fits("the keyboard screen");
    // A key pressed here is not written into the draft behind it.
    reader.keys("stray");
    reader.back();
    assert_eq!(reader.prose(), [format!("Words. {CARET}")]);
}

#[test]
fn closing_the_cover_saves_the_word_in_progress() {
    let mut reader = Reader::new();
    reader.keys("Half a wor");
    assert_eq!(reader.stored("d0.0").as_deref(), Some("Half a \n"));
    let commands = reader.runner.suspend();
    reader.run(commands);
    assert_eq!(reader.stored("d0.0").as_deref(), Some("Half a wor\n"));
    assert!(reader.runner.app().can_suspend());
}

#[test]
fn a_shortcut_and_a_key_that_does_nothing_here_leave_the_page_alone() {
    let mut reader = Reader::new();
    reader.keys("Steady");
    let before = reader.prose();
    for press in [
        KeyPress {
            modifiers: KeyModifiers {
                control: true,
                ..KeyModifiers::NONE
            },
            ..KeyPress::character('s')
        },
        KeyPress::plain(Key::Tab),
        KeyPress::plain(Key::Left),
        KeyPress::plain(Key::PageUp),
        KeyPress::plain(Key::PageDown),
    ] {
        reader.key(press);
        assert_eq!(reader.prose(), before, "{press:?}");
    }
    reader.key(KeyPress::plain(Key::Escape));
    assert!(reader.says("Drafts"));
}

#[test]
fn a_held_key_types_once_and_only_the_key_that_rubs_out_repeats() {
    let mut reader = Reader::new();
    reader.keys("mmm");
    let held = |key| KeyPress {
        repeat: true,
        ..KeyPress::plain(key)
    };
    for _ in 0..5 {
        reader.key(held(Key::Character('m')));
        reader.key(held(Key::Enter));
    }
    assert_eq!(reader.prose(), [format!("mmm{CARET}")]);
    reader.key(held(Key::Backspace));
    reader.key(held(Key::Backspace));
    assert_eq!(reader.prose(), [format!("m{CARET}")]);
}

#[test]
fn a_very_long_draft_is_set_whole_and_written_on_at_its_end() {
    let mut reader = Reader::new();
    {
        let writing = reader.runner.app_mut().writing.as_mut().expect("a page");
        for paragraph in 0..600 {
            for character in SENTENCE.repeat(5).chars() {
                writing.words.type_character(character);
            }
            if paragraph < 599 {
                writing.words.new_paragraph();
            }
        }
    }
    // Fifty thousand words, set whole when the page changes shape. How
    // little of that a key sets again is counted in the tests of the pages
    // themselves; a time measured here would only measure the machine.
    reader.tap(KEYS);
    let pages = reader.pages();
    assert!(pages > 100, "{pages} pages");
    reader.keys("and then gold");
    assert!((pages..=pages + 1).contains(&reader.pages()));
    assert!(reader
        .prose()
        .last()
        .is_some_and(|last| last.ends_with(&format!("and then gold{CARET}"))));
    reader.assert_fits("the end of a very long draft");
}

#[test]
fn a_draft_renamed_on_the_list_keeps_its_name_through_writing_and_a_restart() {
    let mut reader = Reader::new();
    reader.keys("The first line of a letter. ");
    reader.back();
    reader.tap("menu-0");
    assert!(reader.says("Rename"));
    reader.tap("rename-0");
    assert!(reader.says("Draft name"));
    reader.type_into_field("  Letter   to Ana ");
    assert!(reader.says("Letter to Ana") && !reader.says("The first line of a letter."));
    reader.assert_fits("the list with a renamed draft");
    // The name stays when the first line changes, and is on the page and on
    // the copy.
    reader.tap("open-0");
    reader.keys("More. ");
    assert!(reader.says("Letter to Ana"));
    reader.tap(PAGE_MORE);
    reader.tap(COPY);
    assert!(reader.says("Save a copy") && reader.says("Letter to Ana"));
    reader.back();
    reader.back();
    reader.restart();
    assert!(reader.says("Letter to Ana"));
}

#[test]
fn renaming_a_draft_to_its_first_line_lets_it_follow_that_line_again() {
    let mut reader = Reader::new();
    reader.keys("Harbour notes. ");
    reader.back();
    reader.tap("menu-0");
    reader.tap("rename-0");
    reader.type_into_field("Notes");
    assert!(reader.says("Notes") && !reader.says("Harbour notes."));
    reader.tap("menu-0");
    reader.tap("rename-0");
    reader.type_into_field("Harbour notes.");
    assert_eq!(
        reader
            .runner
            .app()
            .shelf
            .get(0)
            .and_then(|entry| entry.name.clone()),
        None
    );
    // Back leaves the name as it was.
    reader.tap("menu-0");
    reader.tap("rename-0");
    reader.back();
    assert!(reader.says("Drafts") && reader.says("Harbour notes."));
}

#[test]
fn a_sideways_page_can_lie_the_other_way_and_is_remembered_that_way() {
    let mut reader = Reader::new();
    reader.keys(&SENTENCE.repeat(2));
    reader.tap(PAGE_MORE);
    assert!(!reader.says("Turn the other way"), "only once sideways");
    reader.tap(TURN);
    reader.tap(PAGE_MORE);
    assert!(reader.says("Turn upright") && reader.says("Turn the other way"));
    assert_eq!(reader.turn, LandscapeTurn::Clockwise);
    reader.tap(OTHER_WAY);
    assert_eq!(reader.turn, LandscapeTurn::CounterClockwise);
    assert_eq!(reader.orientation, Orientation::Landscape);
    reader.assert_fits("sideways the other way");
    reader.restart();
    assert_eq!(reader.orientation, Orientation::Landscape);
    assert_eq!(reader.turn, LandscapeTurn::CounterClockwise);
    reader.tap(PAGE_MORE);
    reader.tap(OTHER_WAY);
    assert_eq!(reader.turn, LandscapeTurn::Clockwise);
}

#[test]
fn a_reader_that_can_tell_how_it_is_held_is_never_told_which_way_to_lie() {
    let mut reader = Reader::new();
    reader.keys(&SENTENCE.repeat(2));
    reader.tap(PAGE_MORE);
    reader.tap(TURN);
    reader.tap(PAGE_MORE);
    reader.tap(OTHER_WAY);
    reader.sensor = Some(Orientation::Landscape);
    reader.restart();
    assert_eq!(reader.turn, LandscapeTurn::Clockwise, "the sensor decides");
    reader.tap(PAGE_MORE);
    assert!(!reader.says("Turn the other way"));
}

#[test]
fn books_keep_order_names_and_the_open_chapter_across_restarts() {
    let mut r = Reader::new();
    assert!(r.says("New book"));
    r.tap(NEW_BOOK);
    assert!(r.says("Chapter 1"));
    r.keys("The harbour. ");
    r.back();
    assert!(r.says("Book 1") && r.says("New chapter"));
    r.tap(NEW_CHAPTER);
    r.keys("A second scene.");
    r.back();
    r.tap("menu-1");
    r.tap("rename-1");
    r.type_into_field("Night");
    r.tap("open-0");
    r.keys("Sunrise. ");
    r.restart();
    assert!(r.says("Sunrise."));
    r.back();
    assert!(r.says("Chapter 1") && r.says("2. Night"));
    r.back();
    assert!(r.says("2 chapters") && !r.says("Night"));
    r.tap("menu-0");
    r.tap("title-0");
    r.type_into_field("Seasons");
    r.tap(library::NEW_MENU);
    assert!(r.says("New draft") && r.says("New book"));
    r.tap(NEW_BOOK);
    r.keys("Different book. ");
    r.restart();
    assert!(r.says("Different book.") && !r.says("Sunrise"));
    r.back();
    r.back();
    assert!(r.says("Seasons") && r.says("Book 2"));
    r.tap("book-0");
    r.tap("open-1");
    assert!(r.says("A second scene."));
    assert_eq!(
        r.stored("d0.0").as_deref(),
        Some("The harbour. Sunrise. \n")
    );
}

#[test]
fn existing_drafts_can_join_and_leave_books_without_a_single_piece_write() {
    let mut r = Reader::new();
    r.keys("Mine. ");
    r.back();
    r.tap(NEW);
    r.keys("Yours. ");
    r.back();
    // Exact shape from the previous release, with no books or piece counts.
    let legacy = r.stored(LIST_KEY).unwrap().replace(",\"pieces\":\"1\"", "");
    std::fs::write(r.root.join("state/drafts"), &legacy).unwrap();
    r.written.clear();
    r.restart();
    assert_eq!(r.stored(LIST_KEY).as_deref(), Some(legacy.as_str()));
    for id in 0..=1 {
        r.tap(&format!("menu-{id}"));
        r.tap(&format!("move-{id}"));
        if id == 1 {
            r.tap("book-0");
        }
        r.back();
    }
    r.restart();
    assert!(r.says("2 chapters"));
    r.tap("book-0");
    r.tap("menu-0");
    r.tap("detach-0");
    assert!(r.says("Mine.") && r.says("1 chapter"));
    assert!(r.written.iter().all(|k| k == BOOKS_KEY));
    assert_eq!(r.stored("d1.0").as_deref(), Some("Yours. \n"));
    assert_eq!(r.stored("d0.0").as_deref(), Some("Mine. \n"));
}

#[test]
fn unreadable_books_leave_chapters_and_the_original_index_intact() {
    let mut r = Reader::new();
    r.tap(NEW_BOOK);
    r.keys("The river. ");
    r.back();
    std::fs::write(r.root.join("state/books"), b"broken").unwrap();
    r.restart();
    assert!(r.says("Book list unreadable") && r.says("The river."));
    r.tap("open-0");
    r.keys("Another line. ");
    r.back();
    assert_eq!(r.stored(BOOKS_KEY).as_deref(), Some("broken"));
    assert_eq!(
        r.stored("d0.0").as_deref(),
        Some("The river. Another line. \n")
    );
}

#[test]
fn failed_book_save_retries_and_blank_chapters_survive() {
    let mut r = Reader::new();
    r.refuse_writes = 1;
    r.tap(NEW_BOOK);
    assert!(r.says("Not saved"));
    r.tap(SAVE_AGAIN);
    r.back();
    r.tap(NEW_CHAPTER);
    r.back();
    r.back();
    r.restart();
    assert!(r.says("2 chapters"));
    r.tap("book-0");
    r.tap("open-0");
    r.keys("Saved. ");
    r.back();
    std::fs::remove_file(r.root.join("state/d0.0")).unwrap();
    r.restart();
    r.tap("book-0");
    r.tap("open-0");
    assert!(r.says("could not be read"));
    r.keys("Do not overwrite.");
    assert!(r.stored("d0.0").is_none());
}

#[test]
fn book_lists_and_chapter_controls_fit_all_text_sizes() {
    for text_scale in TextScale::STEPS {
        let mut r = Reader::with_metrics(DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        });
        r.assert_fits("first page");
        r.tap(NEW_BOOK);
        r.assert_fits("chapter one");
        r.keys("Short chapter.");
        r.back();
        r.assert_fits("chapters");
        r.tap("menu-0");
        r.assert_fits("chapter menu");
        r.back();
        r.back();
        r.assert_fits("library");
        r.tap(library::NEW_MENU);
        r.assert_fits("new choices");
    }
}

#[test]
fn a_pause_protects_a_partial_word_and_its_book() {
    let mut r = Reader::new();
    r.tap(NEW_BOOK);
    r.keys("Unfinished");
    let task = r.runner.app().checkpoint.unwrap();
    let commands = r
        .runner
        .task_outcome(task, TaskOutcome::Completed(Vec::new()));
    r.run(commands);
    assert_eq!(r.stored("d0.0").as_deref(), Some("Unfinished\n"));
    r.restart();
    assert!(r.says("Unfinished"));
    r.back();
    assert!(r.says("Chapter 1"));
}

#[test]
fn a_denied_key_list_never_assigns_an_existing_draft_number() {
    let mut app = Draft::default();
    let mut context = Context::default();
    for key in [LIST_KEY, BOOKS_KEY, SETTINGS_KEY] {
        app.on_load(
            &mut context,
            key,
            StoreResult::Loaded {
                key: key.into(),
                value: None,
            },
        );
    }
    app.on_store(
        &mut context,
        StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
    );
    app.on_action(&mut context, ActionId::BACK);
    app.on_key(&mut context, KeyPress::plain(Key::Character('x')));
    assert_eq!(app.view, View::Unreadable);
    assert!(!context
        .take_commands()
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
}

#[test]
fn a_writer_can_create_and_reopen_chapters_without_touching_the_reader() {
    let mut r = Reader::new();
    let new = |shift| KeyPress {
        key: Key::Character('n'),
        modifiers: KeyModifiers {
            control: true,
            shift,
            ..KeyModifiers::NONE
        },
        repeat: false,
    };
    r.key(new(true));
    assert!(r.says("Chapter 1"));
    assert!(!r.runner.app().settings.keys);
    r.keys("First.");
    r.key(KeyPress::plain(Key::Escape));
    r.key(new(false));
    assert!(r.says("Chapter 2"));
    r.keys("Second.");
    r.key(KeyPress::plain(Key::Escape));
    r.key(KeyPress::plain(Key::Escape));
    r.key(new(true));
    r.keys("Separate.");
    r.key(KeyPress::plain(Key::Escape));
    r.key(KeyPress::plain(Key::Escape));
    assert!(r.says("Book 2"));
    r.key(KeyPress::plain(Key::Down));
    r.key(KeyPress::plain(Key::Down));
    r.key(KeyPress::plain(Key::Enter));
    assert!(r.says("Chapter 2"));
    r.key(KeyPress::plain(Key::Up));
    r.key(KeyPress::plain(Key::Enter));
    assert!(r.says("Second.") && !r.says("Separate."));
    r.key(new(true));
    assert!(r.says("Second."));
}

/// Measure the caret in the actual text layout, including line wrapping
/// and paragraph gaps, independently of the writing window calculation.
fn caret_position(reader: &Reader) -> (i32, i32) {
    let metrics = reader.metrics.oriented(reader.orientation);
    let screen = reader.screen();
    let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
    let layout = screen.layout_with(&metrics, &chrome);
    let node = layout
        .nodes
        .iter()
        .find(|n| n.text_lines.last().is_some_and(|s| s.ends_with(CARET)))
        .expect("the caret is visible");
    let height = node.rect.height / i32::try_from(node.text_lines.len()).unwrap();
    (node.rect.y + node.rect.height - (height + 1) / 2, height)
}

#[test]
fn typewriter_starts_at_the_top_then_tracks_the_last_line_at_each_size() {
    for orientation in [Orientation::Portrait, Orientation::Landscape] {
        for scale in TextScale::STEPS {
            let mut reader = Reader::new();
            reader.hold(orientation);
            reader.runner.app_mut().settings.size = Some(scale);
            reader.keys("One");
            let metrics = reader.metrics.oriented(orientation);
            let (top, line) = caret_position(&reader);
            assert_eq!(top, metrics.screen_margin() + line / 2);
            reader.write(&SENTENCE.repeat(25));
            for part in ["", "\n", "Again.", "\n", "Once more."] {
                reader.keys(part);
                reader.assert_fits("typewriter");
                let (y, line) = caret_position(&reader);
                let target = metrics.height * 45 / 100;
                let tolerance = (line + metrics.space(kobo_ui::Space::Tight)) / 2 + 1;
                assert!(
                    (y - target).abs() <= tolerance,
                    "{orientation:?} {scale:?}: caret {y}, expected {target} ± {tolerance}"
                );
            }
            let before = caret_position(&reader);
            reader.keys("x");
            assert_eq!(caret_position(&reader), before);
            reader.key(KeyPress::plain(Key::Backspace));
            assert_eq!(caret_position(&reader), before);
            reader.key(KeyPress::plain(Key::Up));
            reader.assert_fits("typewriter reading back");
            reader.key(KeyPress::plain(Key::Down));
            assert_eq!(caret_position(&reader), before);
        }
    }
}

#[test]
fn following_the_caret_never_inserts_display_breaks_in_the_draft() {
    let mut reader = Reader::new();
    let words = "Blue-green hills.  The last train pulled away. ".repeat(45);
    reader.write(&words);
    let window = reader.prose();
    assert!(window.len() == 1 && words.ends_with(window[0].trim_end_matches(CARET)));
    reader.back();
    assert_eq!(reader.stored("d0.0").unwrap(), format!("{words}\n"));
    reader.restart();
    reader.tap("open-0");
    assert_eq!(reader.prose(), window);
    reader.tap(KEYS);
    assert!(reader.has_keys());
    reader.assert_fits("touch keyboard");
    reader.tap(KEYS);
    assert_eq!(reader.prose(), window);
}

#[test]
fn international_keys_compose_on_the_page_and_survive_restart() {
    let mut r = Reader::new();
    r.tap(NEW_BOOK);
    r.keys("Before. ");
    r.tap(PAGE_MORE);
    r.tap(KEYBOARD);
    r.tap("keyboard-layout");
    r.tap("layout-us-intl");
    assert!(r.says("US International"));
    r.back();
    r.keys("Caf'e, ni~no, fa'cade, na\"ive. ");
    r.keys("'");
    r.key(KeyPress::plain(Key::Backspace));
    r.keys("a ");
    r.keys("'  'x ");
    let text = "Before. Café, niño, façade, naïve. a ' 'x ";
    assert_eq!(
        r.stored("d0.0").as_deref(),
        Some(format!("{text}\n").as_str())
    );
    r.restart();
    assert_eq!(r.runner.app().settings.layout.id, "us-intl");
    r.keys("'E ");
    assert_eq!(r.stored("d0.0").unwrap(), format!("{text}É \n"));
    r.back();
    r.tap("menu-0");
    r.tap("rename-0");
    r.assert_fits("translated title");
    r.keys("'Et'e\n");
    assert!(r.says("Été"));
    r.restart();
    r.tap("book-0");
    assert!(r.says("Été"));
}

#[test]
fn all_keyboard_layouts_can_be_reached_and_fit() {
    for orientation in [Orientation::Portrait, Orientation::Landscape] {
        for scale in TextScale::STEPS {
            let mut r = Reader::with_metrics(DisplayMetrics {
                text_scale: scale,
                ..CLARA_BW_METRICS
            });
            r.hold(orientation);
            r.tap(PAGE_MORE);
            r.tap(KEYBOARD);
            r.assert_fits("Bluetooth");
            r.tap("keyboard-layout");
            let mut found = BTreeSet::new();
            for _ in 0..layout::LAYOUTS.len() {
                r.assert_fits("layout options");
                for l in layout::LAYOUTS {
                    if r.says(l.label) {
                        found.insert(l.id);
                    }
                }
                if found.len() == layout::LAYOUTS.len() {
                    break;
                }
                r.tap(keyboards::LATER);
            }
            assert_eq!(
                found.len(),
                layout::LAYOUTS.len(),
                "{scale:?} {orientation:?}"
            );
            r.tap("layout-ua");
            r.assert_fits("current layout");
            r.tap("keyboard-layout");
            assert!(r.says("Ukrainian"));
            r.back();
            assert!(r.says("Bluetooth"));
        }
    }
}

#[test]
fn settings_from_older_draft_keep_the_original_keyboard_behavior() {
    let bytes = Settings::default().encode();
    assert!(!String::from_utf8_lossy(&bytes).contains("layout"));
    assert_eq!(Settings::restore(Some(&bytes)).layout, layout::US);
    let mut r = Reader::new();
    r.keys("Don't ~ \"change\" ");
    r.tap(PAGE_MORE);
    r.tap(KEYBOARD);
    r.tap("keyboard-layout");
    r.tap("layout-fr");
    r.back();
    r.keys("q2[et ");
    assert_eq!(r.stored("d0.0").unwrap(), "Don't ~ \"change\" aéêt \n");
    r.tap(PAGE_MORE);
    r.tap(KEYBOARD);
    r.tap("keyboard-layout");
    r.tap("layout-us");
    r.back();
    r.keys("q2[ ");
    assert_eq!(r.stored("d0.0").unwrap(), "Don't ~ \"change\" aéêt q2[ \n");
}

fn reader_at_piece_boundary() -> Reader {
    let mut r = Reader::new();
    let line = format!(
        "{} last",
        "a ".repeat((manuscript::MAX_PARAGRAPH_BYTES - 5) / 2) + "a"
    );
    assert_eq!(line.len(), manuscript::MAX_PARAGRAPH_BYTES);
    r.runner.app_mut().writing.as_mut().unwrap().words =
        Manuscript::from_pieces(&[format!("{line}\n")]);
    let writes = r.runner.suspend();
    r.run(writes);
    r.restart();
    r
}

#[test]
fn interrupting_a_long_word_never_removes_its_saved_prefix() {
    let mut r = reader_at_piece_boundary();
    let previous = r.stored("d0.0").unwrap();
    assert!(previous.ends_with(" last\n"));
    r.keys("s");
    r.restart();
    assert_eq!(r.stored("d0.0").unwrap(), previous);
    r.keys("s");
    let commands = r.runner.suspend();
    r.run(commands);
    r.restart();
    let words = &r.runner.app().writing.as_ref().unwrap().words;
    assert_eq!(words.pieces(), 1);
    assert_eq!(
        words.piece(0).unwrap(),
        format!("{}s\n", previous.trim_end())
    );
}

#[test]
fn a_new_piece_written_before_the_index_is_recovered_on_open() {
    let mut r = reader_at_piece_boundary();
    let previous = r.stored("d0.0").unwrap();
    let index = r.stored(LIST_KEY);
    let commands = r.runner.key(KeyPress::plain(Key::Enter));
    // Stop after the store writes the text, before Draft hears back.
    for command in commands {
        if let Command::Store(request @ StoreRequest::Save { .. }) = command {
            let _ = Store::new(r.root.join("state")).handle_with_write_fault(&request, None);
        }
    }
    assert_eq!(r.stored("d0.1").as_deref(), Some("\n"));
    assert_eq!(r.stored(LIST_KEY), index);
    r.restart();
    let repaired = Shelf::restore(Some(r.stored(LIST_KEY).unwrap().as_bytes())).unwrap();
    assert_eq!(repaired.get(0).unwrap().pieces, 2);
    assert_eq!(r.stored("d0.0").unwrap(), previous);
    r.keys("Continued. ");
    assert_eq!(r.stored("d0.1").as_deref(), Some("Continued. \n"));
}

#[test]
fn failed_growth_or_shrink_never_leaves_the_index_missing_a_piece() {
    let mut r = reader_at_piece_boundary();
    let index = r.stored(LIST_KEY);
    r.refuse_writes = 1;
    r.keys("\n");
    assert!(r.says("Not saved"));
    assert_eq!(r.stored(LIST_KEY), index);
    assert_eq!(r.stored("d0.1"), None);
    r.tap(SAVE_AGAIN);
    r.restart();
    assert_eq!(r.stored("d0.1").as_deref(), Some("\n"));
    r.refuse_writes = 1;
    r.key(KeyPress::plain(Key::Backspace));
    assert!(r.says("Not saved"));
    assert_eq!(r.stored("d0.1").as_deref(), Some("\n"));
    r.restart();
    assert_eq!(r.runner.app().writing.as_ref().unwrap().words.pieces(), 2);
    r.key(KeyPress::plain(Key::Backspace));
    assert_eq!(r.stored("d0.1"), None);
    r.restart();
    assert_eq!(r.runner.app().writing.as_ref().unwrap().words.pieces(), 1);
}

#[test]
fn interrupted_temporary_files_never_replace_the_last_saved_text_or_list() {
    let mut r = Reader::new();
    r.keys("Café ");
    let index = r.stored(LIST_KEY).unwrap();
    // Stop mid-character and mid-JSON, before either atomic rename.
    let state = r.root.join("state");
    std::fs::write(state.join(".d0.0.writing"), b"Caf\xc3").unwrap();
    std::fs::write(state.join(".drafts.writing"), b"{").unwrap();
    r.restart();
    assert_eq!(r.stored(LIST_KEY).unwrap(), index);
    assert_eq!(r.stored("d0.0").as_deref(), Some("Café \n"));
    r.keys("noir. ");
    r.restart();
    assert_eq!(r.stored("d0.0").as_deref(), Some("Café noir. \n"));
}

#[test]
fn home_counts_words_and_links_to_the_draft_without_exposing_the_title() {
    let mut app = Draft {
        view: View::Drafts,
        ..Draft::default()
    };
    let id = app.shelf.add(1);
    app.shelf.describe(id, "Private opening line".into(), 51, 2);
    app.keys.insert(piece_key(id, 0));
    app.keys.insert(piece_key(id, 1));
    let display = app.home_display().unwrap();
    assert_eq!(display.value, "51 words");
    assert_eq!(display.place(), format!("draft-{id}"));
    assert!(!String::from_utf8_lossy(&display.encode()).contains("Private"));
    app.on_open_place(&mut Context::default(), display.place());
    assert!(matches!(app.view, View::Opening | View::Page));
}
