//! Two Languages run whole, against a store and a shelf kept in memory.

use super::*;
use crate::page::Words;
use crate::saved::Own;
use kobo_inbox::Sent;
use kobo_sdk::{DisplayMetrics, CLARA_BW_METRICS};
use std::collections::{BTreeMap, VecDeque};

/// The two panels an app has to suit: a six inch one at 300 pixels to the
/// inch, and the small one at 212.
fn panels() -> [DisplayMetrics; 2] {
    [
        CLARA_BW_METRICS,
        DisplayMetrics {
            width: 758,
            height: 1024,
            pixels_per_inch: 212,
            text_scale: TextScale::Default,
        },
    ]
}

/// The sizes of type worth trying on a panel. One typeface is loaded for the
/// whole run, at the first panel's density, so on the small panel ordinary
/// type already comes out a good deal larger than life.
fn sizes(metrics: &DisplayMetrics) -> [TextScale; 3] {
    if metrics.pixels_per_inch < 250 {
        [TextScale::Smallest, TextScale::Smaller, TextScale::Default]
    } else {
        [TextScale::Smallest, TextScale::Default, TextScale::Largest]
    }
}

fn sized(metrics: DisplayMetrics, text_scale: TextScale) -> DisplayMetrics {
    DisplayMetrics {
        text_scale,
        ..metrics
    }
}

struct Reader {
    metrics: DisplayMetrics,
    runner: AppRunner<Parallel>,
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    screen: Option<Screen>,
    turned: Vec<Orientation>,
    refuse_loads: bool,
}

impl Reader {
    fn new() -> Self {
        Self::on(CLARA_BW_METRICS)
    }

    fn on(metrics: DisplayMetrics) -> Self {
        let mut reader = Self::off(metrics);
        reader.start();
        reader
    }

    fn off(metrics: DisplayMetrics) -> Self {
        Self {
            metrics,
            runner: AppRunner::with_metrics(Parallel::default(), metrics),
            store: BTreeMap::new(),
            shelf: BTreeMap::new(),
            screen: None,
            turned: Vec::new(),
            refuse_loads: false,
        }
    }

    fn start(&mut self) {
        let commands = self.runner.start();
        self.run(commands);
    }

    /// Stops the app without a word, as a flat battery does, and opens it
    /// again on what reached the store.
    fn restart(&mut self) {
        self.runner = AppRunner::with_metrics(Parallel::default(), self.metrics);
        self.start();
    }

    fn run(&mut self, commands: Vec<Command>) {
        let mut queue = VecDeque::from(commands);
        while let Some(command) = queue.pop_front() {
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::SetOrientation(orientation) => self.turned.push(orientation),
                Command::Store(request) => {
                    let result = self.answer(request);
                    queue.extend(self.runner.store_result(result));
                }
                _ => {}
            }
        }
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { key, value } => {
                self.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { .. } if self.refuse_loads => {
                StoreResult::Denied(StoreError::Unwritable)
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.store.get(&key).cloned(),
                key,
            },
            StoreRequest::Forget { key } => {
                self.store.remove(&key);
                StoreResult::Forgotten { key }
            }
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                let file = self.shelf.entry(name.clone()).or_default();
                file.truncate(offset as usize);
                file.extend_from_slice(&bytes);
                StoreResult::ShelfWritten {
                    size: u32::try_from(file.len()).expect("a size"),
                    name,
                }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.shelf.get(&name) {
                Some(file) => {
                    let from = (offset as usize).min(file.len());
                    let to = (from + length as usize).min(file.len());
                    StoreResult::ShelfRead {
                        bytes: file[from..to].to_vec(),
                        size: u32::try_from(file.len()).expect("a size"),
                        offset,
                        name,
                    }
                }
                None => StoreResult::Denied(StoreError::Missing),
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("the app asked for {other:?}"),
        }
    }

    fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.run(commands);
    }

    fn app(&self) -> &Parallel {
        self.runner.app()
    }

    /// Everything drawn, in order.
    fn says(&self) -> String {
        let metrics = self.drawn_on();
        kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::with_reading_scale(metrics.text_scale, || {
                self.screen()
                    .layout_with(&metrics, &crate::page::shell(self.screen()))
                    .nodes
                    .iter()
                    .flat_map(|node| node.text_lines.clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        })
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen")
    }

    fn drawn_on(&self) -> DisplayMetrics {
        let scale = self.screen().text_scale.unwrap_or(self.metrics.text_scale);
        sized(self.metrics, scale).oriented(self.app().asked)
    }

    /// Fails when something on the screen is cut off or too small to touch.
    fn fits(&self, what: &str) {
        let metrics = self.drawn_on();
        kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::with_reading_scale(metrics.text_scale, || {
                let issues = self
                    .screen()
                    .diagnostics(&metrics, &crate::page::shell(self.screen()))
                    .issues;
                assert!(issues.is_empty(), "{what}: {issues:?}");
            });
        });
    }

    fn place(&self) -> Place {
        self.app().place()
    }

    fn send(&mut self, title: &str, bytes: &[u8], digest: char) {
        let sha256 = digest.to_string().repeat(64);
        let file = kobo_inbox::file_name(&sha256, "tsv");
        self.shelf.insert(file.clone(), bytes.to_vec());
        let sent = Sent {
            file,
            title: title.to_owned(),
            kind: "tsv".to_owned(),
            bytes: bytes.len() as u64,
            sha256,
        };
        self.shelf
            .insert(kobo_inbox::MANIFEST.to_owned(), kobo_inbox::encode(&[sent]));
        self.restart();
    }
}

/// Where a bundled book stands in the list when nothing has been sent.
fn listed(id: &str) -> String {
    let index = BUNDLED
        .iter()
        .position(|bundled| bundled.id == id)
        .expect("a bundled book");
    format!("book-{index}")
}

fn bundled(id: &str) -> Book {
    let bundled = BUNDLED
        .iter()
        .find(|bundled| bundled.id == id)
        .expect("a bundled book");
    Book::parse(bundled.text).expect("a book that reads")
}

/// Letters and figures only, so that where lines break makes no difference.
fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[test]
fn every_bundled_book_has_all_its_chapters_and_words_on_both_sides() {
    for (id, chapters, pairs) in [
        ("immensee", 10, 573),
        ("pinocchio", 36, 2514),
        ("marianela", 22, 2828),
        ("verne", 37, 3378),
    ] {
        let book = bundled(id);
        assert_eq!(book.chapters.len(), chapters, "{id}");
        assert_eq!(book.count(), pairs, "{id}");
        assert!(!book.head.translator.is_empty(), "{id}");
        assert!(book.head.languages.iter().all(|name| !name.is_empty()));
        for chapter in &book.chapters {
            assert!(chapter.titles.iter().all(|title| !title.is_empty()));
        }
        for pair in 0..book.count() {
            for side in 0..2 {
                let words = book.words(pair, side);
                assert!(!words.is_empty(), "{id} {pair}");
                assert!(!words.contains("Gutenberg"), "{id} {pair}: {words}");
                assert_eq!(words.matches('_').count() % 2, 0, "{id} {pair}: {words}");
            }
        }
    }
}

#[test]
fn paging_forward_shows_every_word_of_both_languages_once() {
    let _reader = Reader::new();
    let book = bundled("immensee");
    for layout in Layout::ALL {
        for scale in [TextScale::Default, TextScale::Large] {
            let mut read = [String::new(), String::new()];
            let metrics = sized(CLARA_BW_METRICS, scale);
            Pager::with(&book, layout, false, metrics, |pager| {
                let mut from = Place::default();
                loop {
                    let page = pager.page(from, None);
                    assert!(!page.rows.is_empty());
                    for row in &page.rows {
                        for (all, words) in read.iter_mut().zip(&row.sides) {
                            all.push_str(&words.text);
                        }
                    }
                    let Some(next) = page.next else {
                        break;
                    };
                    assert!(next > from, "{layout:?} stands still at {from:?}");
                    from = next;
                }
            });
            for (side, read) in read.iter().enumerate() {
                let mut whole = String::new();
                for chapter in &book.chapters {
                    whole.push_str(&chapter.titles[side]);
                    for pair in chapter.pairs.clone() {
                        whole.push_str(book.words(pair, side));
                    }
                }
                assert_eq!(letters(read), letters(&whole), "{layout:?} {scale:?}");
            }
        }
    }
}

#[test]
fn pages_fit_the_panel_in_every_layout_and_at_every_size() {
    for metrics in panels() {
        let mut reader = Reader::on(metrics);
        for id in ["verne", "pinocchio"] {
            reader.tap(&listed(id));
            let count = bundled(id).count();
            for layout in Layout::ALL {
                for scale in sizes(&metrics) {
                    reader.runner.app_mut().saved.scale = scale;
                    for step in 0..5 {
                        let reading = reader.runner.app_mut().saved.reading_mut(id);
                        reading.place = Place::at(count / 5 * step);
                        reader.tap(layout.name());
                        reader.fits(&format!("{id} {layout:?} {scale:?} {step}"));
                        reader.tap("next");
                        reader.fits(&format!("{id} {layout:?} {scale:?} after {step}"));
                    }
                }
            }
            reader.act(ActionId::BACK);
        }
    }
}

#[test]
fn a_chapter_with_a_long_name_leaves_room_for_the_words_under_it() {
    let book = bundled("verne");
    for metrics in panels() {
        let mut reader = Reader::on(metrics);
        reader.tap(&listed("verne"));
        reader.runner.app_mut().saved.scale = sizes(&metrics)[2];
        for layout in Layout::ALL {
            for chapter in &book.chapters {
                let reading = reader.runner.app_mut().saved.reading_mut("verne");
                reading.place = Place::at(chapter.pairs.start);
                reader.tap(layout.name());
                assert!(reader.app().page.rows.len() > 1);
                reader.fits(&format!("{layout:?} {}", chapter.titles[1]));
            }
        }
    }
}

#[test]
fn going_back_a_page_leads_forward_again_to_the_same_place() {
    for layout in Layout::ALL {
        let mut reader = Reader::new();
        reader.tap(&listed("pinocchio"));
        reader.tap(layout.name());
        for _ in 0..15 {
            reader.tap("next");
        }
        let here = reader.place();
        for _ in 0..4 {
            reader.tap("previous");
            let before = reader.place();
            assert!(before < here);
            assert!(reader.app().page.next.is_some_and(|next| next <= here));
        }
        for _ in 0..4 {
            reader.tap("next");
        }
        assert!(reader.place() >= here, "{layout:?}");
        for _ in 0..40 {
            reader.tap("previous");
        }
        assert_eq!(reader.place(), Place::default(), "{layout:?}");
    }
}

#[test]
fn a_page_turned_back_ends_where_the_one_after_it_began() {
    for layout in Layout::ALL {
        let mut reader = Reader::new();
        reader.tap(&listed("marianela"));
        reader.tap(layout.name());
        for _ in 0..12 {
            reader.tap("next");
            let here = reader.place();
            reader.tap("previous");
            assert_eq!(reader.app().page.next, Some(here), "{layout:?}");
            reader.tap("next");
            assert_eq!(reader.place(), here, "{layout:?}");
        }
    }
}

#[test]
fn a_sentence_is_carried_over_when_it_would_leave_much_of_the_page_empty() {
    let _reader = Reader::new();
    let book = bundled("verne");
    let carried = |layout| {
        Pager::with(&book, layout, false, CLARA_BW_METRICS, |pager| {
            let mut from = Place::default();
            let mut carried = 0;
            for _ in 0..60 {
                let page = pager.page(from, None);
                let next = page.next.expect("a long book");
                // One that is longer than a page has to go on in any layout,
                // and starts a page of its own under the chapter's name.
                carried +=
                    usize::from(next.line > 0 && next.pair != from.pair && page.rows.len() > 2);
                from = next;
            }
            carried
        })
    };
    assert!(carried(Layout::Beside) > 3);
    assert!(carried(Layout::Alone) > 3);
    // Stacked, the two languages of a sentence stay on one page.
    assert_eq!(carried(Layout::Under), 0);
}

#[test]
fn a_sentence_longer_than_the_page_goes_on_over_the_next_ones() {
    let long = "one two three four five six seven eight nine ten ".repeat(60);
    let short = "Kurz und gut.";
    let book =
        Book::parse(format!("Eins.\tOne.\n\n{long}\t{short}\nZwei.\tTwo.\n")).expect("a book");
    let _reader = Reader::new();
    for layout in Layout::ALL {
        Pager::with(&book, layout, false, CLARA_BW_METRICS, |pager| {
            let mut places = vec![Place::default()];
            let mut left = String::new();
            let mut right = String::new();
            while let Some(from) = places.last().copied() {
                let page = pager.page(from, None);
                for row in &page.rows {
                    left.push_str(&row.sides[0].text);
                    right.push_str(&row.sides[1].text);
                }
                let Some(next) = page.next else {
                    break;
                };
                assert!(next > from);
                places.push(next);
            }
            assert!(places.iter().any(|place| place.line > 1), "{layout:?}");
            assert_eq!(letters(&left), letters(&format!("Eins{long}Zwei")));
            assert_eq!(letters(&right), letters(&format!("One{short}Two")));
            for two in places.windows(2) {
                assert_eq!(pager.before(two[1]), two[0], "{layout:?}");
            }
        });
    }
}

#[test]
fn both_languages_of_a_row_say_the_same_sentences() {
    let book = bundled("immensee");
    let _reader = Reader::new();
    for swapped in [false, true] {
        Pager::with(&book, Layout::Beside, swapped, CLARA_BW_METRICS, |pager| {
            let page = pager.page(Place::default(), None);
            let german = usize::from(swapped);
            assert_eq!(page.rows[0].sides[german].text, "Der Alte");
            assert_eq!(page.rows[0].sides[1 - german].text, "The old man");
            assert!(page.rows[1].sides[german]
                .text
                .starts_with("An einem Spätherbstnachmittage"));
            assert!(page.rows[1].sides[1 - german]
                .text
                .starts_with("One afternoon in the late autumn"));
        });
    }
}

#[test]
fn a_mark_in_the_file_becomes_type_and_never_shows() {
    let words = Words::of("¶He said _no_ twice. ¶Then ¦ nothing.");
    assert_eq!(words.text, "He said no twice.\nThen\nnothing.");
    assert_eq!(words.spans.len(), 1);
    assert_eq!(&words.text[words.spans[0].start..words.spans[0].end], "no");
    assert_eq!(Words::of("a_b").text, "a_b");
    assert_eq!(Words::of("Åse gikk.").clipped(3).text, "Åse…");
}

#[test]
fn only_the_side_by_side_page_asks_for_the_reader_on_its_side() {
    let mut reader = Reader::new();
    reader.tap(&listed("immensee"));
    assert!(reader.turned.is_empty());
    reader.tap("beside");
    assert_eq!(reader.turned, [Orientation::Landscape]);
    reader.tap("menu");
    reader.tap("chapters");
    assert_eq!(reader.turned.last(), Some(&Orientation::Portrait));
    reader.act(ActionId::BACK);
    assert_eq!(reader.turned.last(), Some(&Orientation::Landscape));
    reader.act(ActionId::BACK);
    assert_eq!(reader.turned.last(), Some(&Orientation::Portrait));
    assert_eq!(reader.app().route, Route::Library);
}

#[test]
fn one_tap_puts_the_other_language_in_the_same_place() {
    let mut reader = Reader::new();
    reader.tap(&listed("immensee"));
    reader.tap("alone");
    reader.tap("next");
    let place = reader.place();
    let german = reader.says();
    assert!(german.contains("Read in English"));
    reader.tap("swap");
    let english = reader.says();
    assert!(english.contains("Read in German"));
    assert_ne!(german, english);
    assert_eq!(reader.place(), place);
    reader.tap("swap");
    assert_eq!(reader.says(), german);
}

#[test]
fn a_held_sentence_is_shown_in_the_other_language() {
    let mut reader = Reader::new();
    reader.tap(&listed("immensee"));
    reader.tap("alone");
    for (row, expected) in [(0, "The old man"), (1, "One afternoon in the late autumn")] {
        let commands = reader.runner.text_hold(
            action_id(page::HOLD),
            TextHit {
                context: row,
                start: 0,
                end: 3,
            },
        );
        reader.run(commands);
        assert!(reader.says().contains(expected), "{}", reader.says());
        reader.fits("a translation");
        reader.act(ActionId::BACK);
        assert!(!reader.says().contains(expected));
        assert_eq!(reader.app().route, Route::Book);
    }
}

#[test]
fn a_long_translation_is_cut_to_fit_at_the_largest_size() {
    for metrics in panels() {
        let mut reader = Reader::on(metrics);
        reader.tap(&listed("pinocchio"));
        reader.runner.app_mut().saved.scale = sizes(&metrics)[2];
        let book = bundled("pinocchio");
        let longest = (0..book.count())
            .max_by_key(|pair| book.words(*pair, 1).len())
            .expect("a pair");
        reader.runner.app_mut().saved.reading_mut("pinocchio").place = Place::at(longest);
        reader.tap("alone");
        reader.runner.app_mut().held = Some(longest);
        let context = reader.runner.context();
        let screen = reader.runner.app_mut().screen(&context);
        reader.screen = Some(screen);
        reader.fits("the longest translation");
    }
}

#[test]
fn the_lists_and_the_menu_fit_the_panel_at_every_size() {
    for panel in panels() {
        for scale in sizes(&panel) {
            let mut reader = Reader::on(sized(panel, scale));
            reader.fits(&format!("the books at {scale:?}"));
            reader.tap("add");
            reader.fits(&format!("how to add one at {scale:?}"));
            reader.act(ActionId::BACK);
            reader.tap(&listed("verne"));
            for layout in Layout::ALL {
                reader.tap(layout.name());
                reader.tap("menu");
                reader.fits(&format!("the menu over {layout:?} at {scale:?}"));
                reader.act(ActionId::BACK);
            }
            reader.tap("menu");
            reader.tap("chapters");
            reader.fits(&format!("the chapters at {scale:?}"));
        }
    }
}

#[test]
fn the_app_opens_again_on_the_page_and_in_the_layout_it_was_left_in() {
    let mut reader = Reader::new();
    reader.tap(&listed("marianela"));
    reader.tap("beside");
    reader.tap("swap");
    for _ in 0..5 {
        reader.tap("next");
    }
    let place = reader.place();
    let drawn = reader.says();
    reader.restart();
    assert_eq!(reader.app().route, Route::Book);
    assert_eq!(reader.place(), place);
    assert_eq!(reader.says(), drawn);
    assert_eq!(reader.turned.last(), Some(&Orientation::Landscape));
}

#[test]
fn choosing_a_chapter_opens_its_first_page() {
    let mut reader = Reader::new();
    reader.tap(&listed("pinocchio"));
    reader.tap("menu");
    reader.tap("chapters");
    assert!(reader.says().contains("You are here"));
    reader.tap("chapter-5");
    let book = bundled("pinocchio");
    assert_eq!(reader.place(), Place::at(book.chapters[5].pairs.start));
    assert!(reader.says().contains("Chapter 6 of 36"));
}

#[test]
fn a_sent_book_is_added_checked_and_then_the_sent_file_is_deleted() {
    let mut reader = Reader::new();
    reader.send("phrases", b"Oui.\tYes.\nNon.\tNo.\n", 'a');
    assert!(reader.says().contains("Added phrases."));
    assert!(!reader.shelf.keys().any(|name| name.starts_with("sent-")));
    let own = reader.app().saved.shelf[0].clone();
    assert!(reader.shelf.contains_key(&own.id));
    reader.tap("book-0");
    assert!(reader.says().contains("Oui."));
    reader.restart();
    assert!(reader.says().contains("Non."));
    reader.tap("menu");
    reader.fits("the menu of a sent book");
    reader.tap("remove");
    reader.fits("the question before a book is removed");
    reader.tap("remove-now");
    assert!(!reader.shelf.contains_key(&own.id));
    assert!(!reader.says().contains("phrases"));
}

#[test]
fn a_sent_file_in_one_language_is_refused_and_says_why() {
    let mut reader = Reader::new();
    reader.send("novel", b"One line.\nAnother line.\nA third.\n", 'b');
    let says = reader.says();
    assert!(says.contains("novel was not added."), "{says}");
    reader.fits("a refusal");
    assert!(reader.app().saved.shelf.is_empty());
}

#[test]
fn a_file_from_a_spreadsheet_reads_whichever_way_it_was_saved() {
    let text = "Où ?\tWhere?\n";
    let mut wide = vec![0xff, 0xfe];
    wide.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(sent::decoded(&wide), text);
    assert_eq!(sent::decoded(text.as_bytes()), text);
    assert_eq!(sent::decoded(b"O\xf9 ?\tWhere?\n"), text);
}

#[test]
fn a_store_that_cannot_be_read_is_never_written_over() {
    let mut reader = Reader::off(CLARA_BW_METRICS);
    reader
        .store
        .insert(saved::KEY.to_owned(), b"parallel\t1\n".to_vec());
    reader.refuse_loads = true;
    reader.start();
    reader.tap(&listed("immensee"));
    reader.tap("next");
    assert_eq!(reader.app().route, Route::Book);
    assert_eq!(reader.store[saved::KEY], b"parallel\t1\n");
}

#[test]
fn what_is_saved_reads_back_the_same() {
    let saved = Saved {
        scale: TextScale::Large,
        layout: Layout::Alone,
        open: Some("verne".to_owned()),
        readings: vec![Reading {
            id: "verne".to_owned(),
            size: 3378,
            place: Place { pair: 40, line: 1 },
            swapped: true,
            ended: false,
        }],
        shelf: vec![Own {
            id: "a".repeat(64),
            source: "b".repeat(64),
            title: "A tab\tin the title".to_owned(),
            about: String::new(),
        }],
    };
    let read = Saved::decode(&saved.encode());
    assert_eq!(read.readings, saved.readings);
    assert_eq!((read.open, read.layout), (saved.open, saved.layout));
    assert_eq!(read.scale, saved.scale);
    assert_eq!(read.shelf[0].title, "A tab in the title");
}

#[test]
fn places_from_an_earlier_version_and_damaged_ones_read_as_far_as_they_go() {
    let short = Saved::decode(b"parallel\t0\nopen\tverne\nplace\tverne\t100\t40\n");
    let reading = short.reading("verne").expect("a place");
    assert_eq!((reading.place, reading.swapped), (Place::at(40), false));
    let odd = Saved::decode(b"parallel\t9\nfuture\tx\nplace\n\xff\xfe\tplace\nlayout\tround\n");
    assert!(odd.readings.is_empty());
    assert_eq!(odd.layout, Layout::default());
}

#[test]
fn a_new_edition_of_a_book_keeps_the_place_in_proportion() {
    let mut reading = Reading {
        size: 1000,
        place: Place { pair: 500, line: 2 },
        ..Reading::default()
    };
    reading.fit(2000);
    assert_eq!((reading.place, reading.size), (Place::at(1000), 2000));
    assert_eq!(reading.percent(), 50);
}
