//! The application driven as the runtime drives it, with a shelf and a store
//! held in memory and the typeface the reader draws with.

use super::*;
use kobo_inbox::Sent;
use kobo_sdk::{Chrome, Command, DisplayMetrics, Task, TaskError, TextScale, CLARA_BW_METRICS};
use kobo_ui::{Face, FontSize, Layout, LayoutKind};
use library::SAMPLE;
use std::collections::{BTreeMap, VecDeque};

/// A reader small enough to hold in a test.
pub struct Reader {
    pub runner: AppRunner<MusicStand>,
    pub metrics: DisplayMetrics,
    pub store: BTreeMap<String, Vec<u8>>,
    pub shelf: BTreeMap<String, Vec<u8>>,
    pub screen: Option<Screen>,
    /// How many screens have been drawn.
    pub drawn: usize,
    /// Requests to stay awake and to be allowed to sleep, in order.
    pub awake: Vec<bool>,
    pub full: bool,
    /// The PDF pages asked for, in order.
    pub asked: Vec<u32>,
    /// PDF pages are asked for and do not come.
    pub slow: bool,
    /// The record the store will not hand over.
    pub refused: Option<String>,
}

/// The size of the score pages here, small so that reading them is quick.
const WIDE: u32 = 300;
const TALL: u32 = 420;

/// A white page with staves on it, a little lower on each page.
fn page_picture(page: u32) -> Vec<u8> {
    let mut grey = vec![255_u8; (WIDE * TALL) as usize];
    for y in (20 + page * 3..TALL - 20).step_by(12) {
        for x in 30..WIDE - 40 {
            grey[(y * WIDE + x) as usize] = 20;
        }
    }
    kobo_image::encode_png_grey(WIDE, TALL, &grey).expect("a page")
}

const NIA: (i32, i32, i32) = (758, 1024, 212);

pub fn small_panel(scale: TextScale) -> DisplayMetrics {
    DisplayMetrics::for_panel(NIA.0, NIA.1, NIA.2, scale)
}

fn digest(seed: u8) -> String {
    format!("{seed:02x}").repeat(32)
}

impl Reader {
    pub fn new(metrics: DisplayMetrics) -> Self {
        Self {
            runner: AppRunner::with_metrics(MusicStand::default(), metrics),
            metrics,
            store: BTreeMap::new(),
            shelf: BTreeMap::new(),
            screen: None,
            drawn: 0,
            awake: Vec::new(),
            full: false,
            asked: Vec::new(),
            slow: false,
            refused: None,
        }
    }

    pub fn started(metrics: DisplayMetrics) -> Self {
        let mut reader = Self::new(metrics);
        reader.start();
        reader
    }

    /// Puts files where the computer puts them, with the list that names
    /// them.
    pub fn send(&mut self, files: &[(&str, &str, &[u8])]) {
        let sent: Vec<Sent> = files
            .iter()
            .enumerate()
            .map(|(index, (title, kind, bytes))| {
                let sha256 = digest(u8::try_from(index).expect("few files") + 1);
                Sent {
                    file: kobo_inbox::file_name(&sha256, kind),
                    title: (*title).to_owned(),
                    kind: (*kind).to_owned(),
                    bytes: bytes.len() as u64,
                    sha256,
                }
            })
            .collect();
        for (sent, (_, _, bytes)) in sent.iter().zip(files) {
            self.shelf.insert(sent.file.clone(), bytes.to_vec());
        }
        self.shelf
            .insert(kobo_inbox::MANIFEST.to_owned(), kobo_inbox::encode(&sent));
    }

    /// Puts scores on the shelf the way `kobo musicstand push` leaves them:
    /// a picture for every page, and then the list that names them.
    pub fn push(&mut self, scores: &[(&str, &str, u32)]) {
        let mut listed = Vec::new();
        for (id, title, pages) in scores {
            for page in 0..*pages {
                self.shelf
                    .insert(shelf::page_name(id, page), page_picture(page));
            }
            listed.push(format!(
                r#"{{"id":"{id}","title":"{title}","digest":"d","pages":"{pages}","width":"{WIDE}","height":"{TALL}","added":"1"}}"#
            ));
        }
        let list = format!(
            r#"{{"format":"musicstand-shelf","version":"1","scores":[{}]}}"#,
            listed.join(",")
        );
        self.shelf.insert(MANIFEST.to_owned(), list.into_bytes());
    }

    /// Puts one PDF score on the shelf, whose computer counted `listed` pages
    /// in it. The file here is only the number of pages it has.
    pub fn push_pdf(&mut self, id: &str, title: &str, listed: u32, pages: u32) {
        let list = format!(
            r#"{{"format":"musicstand-shelf","version":"1","scores":[{{"id":"{id}","title":"{title}","digest":"d","pages":"{listed}","width":"0","height":"0","added":"1","kind":"pdf"}}]}}"#
        );
        self.shelf.insert(MANIFEST.to_owned(), list.into_bytes());
        self.shelf
            .insert(shelf::pdf_name(id), pages.to_string().into_bytes());
    }

    /// Draws a page the way the runtime does, small.
    fn drawn_page(&self, id: &str, page: u32) -> TaskOutcome {
        let pages = self.shelf.get(id).map(|file| {
            std::str::from_utf8(file)
                .ok()
                .and_then(|pages| pages.parse::<u32>().ok())
        });
        match pages {
            None => TaskOutcome::Failed(TaskError::NotFound),
            Some(None) => TaskOutcome::Failed(TaskError::Unauthorized),
            Some(Some(pages)) if page >= pages => TaskOutcome::Failed(TaskError::Unreachable),
            Some(Some(pages)) => {
                let picture = kobo_image::decode(&page_picture(page)).expect("a page");
                let mut bytes: Vec<u8> = [pages, WIDE, TALL, 1]
                    .into_iter()
                    .flat_map(u32::to_be_bytes)
                    .collect();
                bytes.extend(picture.into_grey());
                TaskOutcome::Completed(bytes)
            }
        }
    }

    pub fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { key, value } => {
                self.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } if self.refused.as_ref() == Some(&key) => {
                StoreResult::Denied(StoreError::Unwritable)
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.store.get(&key).cloned(),
                key,
            },
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                if self.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                let file = self.shelf.entry(name.clone()).or_default();
                file.truncate(offset as usize);
                file.extend(bytes);
                StoreResult::ShelfWritten {
                    size: u32::try_from(file.len()).expect("a small file"),
                    name,
                }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => {
                let Some(file) = self.shelf.get(&name) else {
                    return StoreResult::Denied(StoreError::Missing);
                };
                let from = (offset as usize).min(file.len());
                let to = (from + length as usize).min(file.len());
                StoreResult::ShelfRead {
                    offset,
                    bytes: file[from..to].to_vec(),
                    size: u32::try_from(file.len()).expect("a small file"),
                    name,
                }
            }
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("nothing here asks for {other:?}"),
        }
    }

    pub fn run(&mut self, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(self.runner.store_result(result));
                }
                Command::SetScreen(screen) => {
                    self.screen = Some(screen);
                    self.drawn += 1;
                }
                Command::Spawn {
                    task,
                    work:
                        Task::PdfPage {
                            id,
                            shelf: true,
                            page,
                            ..
                        },
                } => {
                    self.asked.push(page);
                    if !self.slow {
                        let drawn = self.drawn_page(&id, page);
                        waiting.extend(self.runner.task_outcome(task, drawn));
                    }
                }
                Command::Device(DeviceRequest::KeepAwake { .. }) => self.awake.push(true),
                Command::Device(DeviceRequest::AllowSleep) => self.awake.push(false),
                _ => {}
            }
        }
    }

    /// Makes this a reader whose owner has been told how pages are turned.
    pub fn know_how_to_turn(&mut self) {
        self.store.insert(TURNING.to_owned(), b"told".to_vec());
    }

    pub fn start(&mut self) {
        let commands = self.runner.start();
        self.run(commands);
    }

    /// Closes the application and opens it again with what it kept.
    pub fn restart(&mut self) {
        self.runner = AppRunner::with_metrics(MusicStand::default(), self.metrics);
        self.start();
    }

    pub fn come_back(&mut self) {
        let commands = self.runner.lifecycle(Lifecycle::Foreground);
        self.run(commands);
    }

    pub fn tap(&mut self, name: &str) {
        let layout = self.layout();
        assert!(
            layout.rect_of_action(action_id(name)).is_some() || layout_turns(self.screen(), name),
            "{name} is not on the screen"
        );
        let commands = self.runner.action(action_id(name));
        self.run(commands);
    }

    pub fn back(&mut self) {
        let commands = self.runner.action(ActionId::BACK);
        self.run(commands);
    }

    pub fn key(&mut self, key: Key) {
        let commands = self.runner.key(KeyPress::plain(key));
        self.run(commands);
    }

    pub fn write(&mut self, text: &str) {
        let commands = self.runner.type_text(text);
        self.run(commands);
    }

    pub fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen")
    }

    pub fn layout(&self) -> Layout {
        self.screen().layout_with(&self.metrics, &Chrome::default())
    }

    /// Every word on the screen, with a space wherever a line was broken.
    pub fn text(&self) -> String {
        self.layout()
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.iter())
            .flat_map(|line| line.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Everything the layout has to say against the screen, apart from the
    /// spacer, which this layout is not shown.
    pub fn issues(&self) -> Vec<String> {
        let covered = self.covered();
        self.screen()
            .diagnostics(&self.metrics, &Chrome::default())
            .issues
            .iter()
            .filter(|issue| {
                !matches!(
                    issue.kind,
                    kobo_sdk::LayoutIssueKind::MissingPicture(sheet::SPACER | pages::PAGE_HANDLE)
                )
            })
            // A menu or a question lies over the page for one tap, and brings a
            // panel and an outline of its own to tones the page already uses.
            // Without one, the page has to keep to its tones like any other.
            .filter(|issue| {
                !(covered && matches!(issue.kind, kobo_sdk::LayoutIssueKind::ToneBudget { .. }))
            })
            .map(|issue| format!("{issue:?}"))
            .collect()
    }

    /// Whether a menu or a question lies over the page.
    pub fn covered(&self) -> bool {
        self.layout()
            .nodes
            .iter()
            .any(|node| matches!(node.kind, LayoutKind::Overlay))
    }

    pub fn assert_fits(&self, what: &str) {
        let issues = self.issues();
        assert!(issues.is_empty(), "{what}: {issues:#?}\n{}", self.text());
    }

    pub fn id_of(&self, title: &str) -> u32 {
        self.runner
            .app()
            .library
            .songs
            .iter()
            .find(|song| song.title == title)
            .unwrap_or_else(|| panic!("no song called {title}"))
            .id
    }

    pub fn open(&mut self, title: &str) {
        let id = self.id_of(title);
        self.tap(&format!("open-song-{id}"));
    }

    pub fn sheet(&self) -> &Sheet {
        self.runner.app().sheet.as_ref().expect("an open song")
    }
}

/// Whether the screen turns pages with the action of this name, which has no
/// rectangle of its own.
fn layout_turns(screen: &Screen, name: &str) -> bool {
    screen.page_turns.is_some_and(|turns| {
        let action = action_id(name);
        turns.previous == action || turns.next == action || turns.menu == Some(action)
    })
}

const SHEET: &str = "Title: Early Train\nArtist: Anon\n\nVerse 1:\nG          C\nI took the early train\nD7            G\nin the falling rain\n";

#[test]
fn before_anything_is_sent_there_is_a_song_to_play_and_no_command_to_type() {
    for text_scale in TextScale::STEPS {
        let mut reader = Reader::started(DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        });
        let text = reader.text();
        assert!(text.contains("Included A Home on the Range"), "{text}");
        assert!(text.contains("words and chords"), "{text}");
        reader.assert_fits("the first screen");
        reader.tap(screens::HELP);
        let text = reader.text();
        for said in ["Open Cobalt", "Click Music Stand", "Choose your sheet"] {
            assert!(text.contains(said), "{text}");
        }
        assert!(!text.contains("kobo send"), "{text}");
        reader.assert_fits("how to add music");
        reader.tap(screens::CHECK);
        assert!(reader.text().contains("Nothing new has arrived"));
    }
}

#[test]
fn every_chord_of_the_sample_is_drawn_over_its_own_syllable_at_every_size() {
    every_chord_is_over_its_syllable(CLARA_BW_METRICS);
}

fn every_chord_is_over_its_syllable(metrics: DisplayMetrics) {
    for size in TextScale::STEPS {
        let mut reader = Reader::started(metrics);
        reader.runner.app_mut().place.song_mut(SAMPLE).size = Some(size);
        reader.open("A Home on the Range");
        let mut checked = 0;
        loop {
            checked += check_chords(&reader, size);
            reader.assert_fits("a page of the sample");
            let page = reader.sheet().page;
            reader.tap(screens::NEXT);
            if reader.sheet().page == page {
                break;
            }
        }
        assert!(checked > 40, "only {checked} chords were found at {size:?}");
    }
}

/// Compares where each chord is drawn with where the first letter of its
/// syllable is drawn, both taken from the finished layout. Returns how many
/// were compared.
fn check_chords(reader: &Reader, size: TextScale) -> usize {
    let layout = reader.layout();
    let sheet = reader.sheet();
    let song = sheet.song.as_ref().expect("the words");
    let mut lines: Vec<(String, Vec<(String, usize)>)> = Vec::new();
    for line in song
        .sections
        .iter()
        .flat_map(|section| section.lines.iter())
    {
        if let song::Line::Sung { words, marks } = line {
            let marks = marks
                .iter()
                .map(|mark| (mark.text.clone(), mark.at))
                .collect();
            lines.push((words.clone(), marks));
        }
    }
    let runs: Vec<_> = layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::RichText(_)) && !node.text_lines.is_empty())
        .collect();
    let mut checked = 0;
    for (row, _) in &sheet.pages[sheet.page].rows {
        if row.kind != setting::Kind::Sung {
            continue;
        }
        let (words, marks) = &lines[row.line];
        for chord in &row.chords {
            // The syllables this chord is written over in the song.
            let written: Vec<&str> = marks
                .iter()
                .filter(|(name, _)| *name == chord.text)
                .map(|(_, at)| words[*at..].split(' ').next().unwrap_or_default())
                .collect();
            let drawn = runs
                .iter()
                .filter(|node| node.text_lines[0] == chord.text)
                .any(|node| {
                    runs.iter().any(|below| {
                        below.id == node.id
                            && below.rect.y > node.rect.y
                            && starts_at(below, node.rect.x, &written, size)
                    })
                });
            assert!(drawn, "{} is not over {written:?} at {size:?}", chord.text);
            checked += 1;
        }
    }
    checked
}

/// Whether one of `syllables` begins at the pixel `x` of a drawn run.
fn starts_at(run: &kobo_ui::LayoutNode, x: i32, syllables: &[&str], size: TextScale) -> bool {
    let text = &run.text_lines[0];
    kobo_ui::with_reading_scale(size, || {
        text.char_indices().any(|(at, _)| {
            let start =
                run.rect.x + kobo_ui::measure_text_in(&text[..at], FontSize::Body, Face::Reading).0;
            // One pixel of play, for a pair of letters the face draws closer
            // together than they are apart from one another.
            (start - x).abs() <= 1
                && syllables
                    .iter()
                    .any(|syllable| text[at..].starts_with(syllable.trim_end_matches('-')))
        })
    })
}

#[test]
fn a_sent_song_is_copied_checked_and_only_then_removed_from_the_inbox() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("early-train", "txt", SHEET.as_bytes())]);
    reader.start();
    assert!(reader.text().contains("Early Train"));
    assert!(reader.text().contains("Added \u{201c}Early Train\u{201d}."));
    reader.assert_fits("the list with a sent song");
    assert!(!reader.shelf.keys().any(|name| name.starts_with("sent-")));
    assert!(reader.shelf.keys().any(|name| name.starts_with("song-")));
    reader.open("Early Train");
    assert!(reader.text().contains("I took the early train"));
    // The list still names the file. Coming back does not complain about it.
    reader.back();
    assert!(!reader.text().contains("Added"), "said once");
    reader.come_back();
    assert!(!reader.text().contains("could not"), "{}", reader.text());
    reader.restart();
    assert!(reader.text().contains("Early Train"));
}

#[test]
fn files_that_are_not_songs_are_named_with_the_reason_and_do_not_come_back() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    let picture: Vec<u8> = (0..=255).collect();
    reader.send(&[
        ("photo", "txt", &picture),
        ("blank", "cho", b"{title: Blank}\n"),
        ("early", "txt", SHEET.as_bytes()),
    ]);
    reader.start();
    let text = reader.text();
    assert!(text.contains("photo"), "{text}");
    assert!(text.contains("is not a text file"), "{text}");
    assert!(text.contains("Early Train"), "the good one is still added");
    reader.assert_fits("the list with a problem over it");
    reader.restart();
    assert!(!reader.text().contains("is not a text file"));
}

#[test]
fn a_full_reader_keeps_the_sent_file_for_another_try() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("early", "txt", SHEET.as_bytes())]);
    reader.full = true;
    reader.start();
    assert!(reader.text().contains("There was no room"));
    assert!(reader.shelf.keys().any(|name| name.starts_with("sent-")));
    reader.full = false;
    reader.restart();
    assert!(reader.text().contains("Early Train"));
}

#[test]
fn a_file_of_two_songs_becomes_two_and_sending_it_again_adds_none() {
    let book = b"{t: One}\n[G]One\n{new_song}\n{t: Two}\n[C]Two\n";
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("book", "cho", book)]);
    reader.start();
    assert_eq!(reader.runner.app().library.songs.len(), 3);
    let files = reader.shelf.len();
    reader.send(&[("book", "cho", book)]);
    reader.come_back();
    assert_eq!(reader.runner.app().library.songs.len(), 3);
    assert_eq!(reader.shelf.len(), files, "the older copies are gone");
}

#[test]
fn key_capo_and_size_change_the_page_and_are_there_after_a_restart() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    reader.open("A Home on the Range");
    assert!(reader.text().contains("Key G"));
    reader.tap(screens::MENU);
    reader.assert_fits("the panel");
    reader.tap(sheet::KEY_UP);
    reader.tap(sheet::KEY_UP);
    reader.tap(sheet::CAPO_UP);
    reader.tap(sheet::CAPO_UP);
    let text = reader.text();
    assert!(text.contains("Key A") && text.contains("Capo at fret 2"));
    reader.back();
    let text = reader.text();
    assert!(text.contains("Key A") && text.contains("Capo 2"), "{text}");
    // Up two and down two again leaves the shapes as they were written.
    assert!(text.contains("D7"), "{text}");
    reader.restart();
    assert!(reader.text().contains("Capo 2"), "the song is open again");
}

#[test]
fn a_song_that_can_be_one_page_is_set_on_one_and_no_smaller_than_it_must_be() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    let long = "[G]A line with a few words in it\n".repeat(9);
    reader.send(&[(
        "long",
        "cho",
        format!("{{t: Long}}\n{long}\n{long}").as_bytes(),
    )]);
    reader.come_back();
    reader.open("Long");
    let before = reader.sheet().pages.len();
    reader.tap(screens::MENU);
    let Some(size) = reader.sheet().fits_at.filter(|_| before > 1) else {
        return;
    };
    reader.tap(sheet::ONE_PAGE);
    assert_eq!(reader.sheet().pages.len(), 1);
    let id = reader.sheet().id;
    assert_eq!(reader.runner.app().place.song(id).size, Some(size));
    reader.tap(sheet::LARGER);
    assert!(reader.sheet().pages.len() > 1, "a larger size also fitted");
}

#[test]
fn a_setlist_turns_from_one_song_to_the_next_and_back_to_the_last_page() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    let long = "[G]A line of words\n".repeat(60);
    reader.send(&[
        ("a", "cho", format!("{{t: Long}}\n{long}").as_bytes()),
        ("b", "cho", b"{t: Short}\n[C]Only this\n"),
        ("Friday", "setlist", b"1. Long\n2. Not sent\n3. Short\n"),
    ]);
    reader.start();
    reader.tap(screens::SETLISTS);
    assert!(reader.text().contains("2 songs, 1 not here yet"));
    reader.assert_fits("the setlists");
    reader.tap("list-0");
    assert!(reader.text().contains("Not here yet"));
    reader.assert_fits("a setlist");
    reader.tap("entry-1");
    assert!(reader.text().contains("Send it from your"));
    reader.assert_fits("a setlist with a notice");
    reader.tap("entry-0");
    let pages = reader.sheet().pages.len();
    assert!(pages > 1);
    for _ in 1..pages {
        reader.key(Key::PageDown);
    }
    reader.key(Key::PageDown);
    assert_eq!(reader.sheet().id, reader.id_of("Short"));
    reader.key(Key::PageDown);
    assert_eq!(reader.sheet().id, reader.id_of("Short"), "the end stays");
    assert!(reader.text().contains("End of the setlist."));
    let drawn = reader.drawn;
    reader.key(Key::PageDown);
    assert_eq!(reader.drawn, drawn, "nothing moved, so nothing is drawn");
    reader.key(Key::Left);
    assert_eq!(reader.sheet().id, reader.id_of("Long"));
    assert_eq!(reader.sheet().page, pages - 1);
    reader.back();
    assert!(reader.text().contains("Friday"), "back to the setlist");
}

#[test]
fn a_song_opens_where_it_was_left_and_at_the_top_once_it_was_played_through() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    let long = "[G]A line of words\n".repeat(60);
    reader.send(&[("a", "cho", format!("{{t: Long}}\n{long}").as_bytes())]);
    reader.start();
    reader.open("Long");
    let pages = reader.sheet().pages.len();
    assert!(pages > 2);
    reader.tap(screens::NEXT);
    reader.back();
    reader.open("Long");
    assert_eq!(reader.sheet().page, 1);
    for _ in 2..pages {
        reader.tap(screens::NEXT);
    }
    reader.restart();
    assert_eq!(reader.sheet().page, pages - 1, "closing is not leaving");
    reader.back();
    reader.open("Long");
    assert_eq!(reader.sheet().page, 0);
}

#[test]
fn a_setlist_is_made_changed_and_deleted_on_the_reader() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[
        ("a", "cho", b"{t: Alpha}\n[G]A\n"),
        ("b", "cho", b"{t: Beta}\n[G]B\n"),
    ]);
    reader.start();
    reader.tap(screens::SETLISTS);
    reader.assert_fits("no setlists yet");
    reader.tap(screens::NEW_LIST);
    reader.write("Sunday");
    // A new setlist goes straight to the library to be filled.
    assert!(reader.text().contains("Sunday"));
    reader.assert_fits("choosing music");
    let (alpha, beta) = (reader.id_of("Alpha"), reader.id_of("Beta"));
    for id in [alpha, beta, alpha] {
        reader.tap(&format!("pick-song-{id}"));
    }
    assert!(reader.text().contains("On this setlist as number 1 and 3"));
    reader.tap(screens::DONE_ADDING);
    reader.tap("entry-2-menu");
    reader.assert_fits("the menu of a piece on a setlist");
    assert!(!reader.text().contains("Move down"), "it is the last");
    reader.tap(screens::TAKE_OUT);
    reader.tap("entry-1-menu");
    reader.tap(screens::MOVE_UP);
    let song = |id| Item::Piece(Piece::Song(id));
    assert_eq!(
        reader.runner.app().library.setlists[0].items,
        [song(beta), song(alpha)]
    );
    reader.restart();
    assert!(
        reader.text().contains("Sunday"),
        "the setlist is open again"
    );
    reader.tap(screens::DELETE_LIST);
    reader.assert_fits("the question before deleting");
    reader.tap(screens::NO);
    assert_eq!(reader.runner.app().library.setlists.len(), 1);
    reader.tap(screens::DELETE_LIST);
    reader.tap(screens::YES);
    assert!(reader.runner.app().library.setlists.is_empty());
    assert_eq!(reader.runner.app().library.songs.len(), 3);
}

#[test]
fn a_search_finds_titles_and_artists_and_says_when_it_finds_none() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("early", "txt", SHEET.as_bytes())]);
    reader.start();
    reader.tap(screens::FIND);
    reader.write("anon train");
    assert!(reader.text().contains("Early Train"));
    assert!(!reader.text().contains("A Home on the Range"));
    reader.assert_fits("what a search found");
    reader.tap(screens::FIND);
    reader.write("zebra");
    assert!(reader.text().contains("No title or artist"));
    reader.assert_fits("a search that found nothing");
    reader.back();
    assert!(reader.text().contains("Early Train"));
}

#[test]
fn a_removed_song_leaves_the_shelf_and_the_list_after_a_question() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("early", "txt", SHEET.as_bytes())]);
    reader.start();
    let id = reader.id_of("Early Train");
    reader.tap(&format!("open-song-{id}-menu"));
    reader.assert_fits("the menu of a song");
    reader.tap(screens::REMOVE);
    reader.assert_fits("the question before removing");
    assert!(reader.runner.app().library.song(id).is_some());
    reader.tap(screens::YES);
    assert!(reader.runner.app().library.song(id).is_none());
    assert!(!reader.shelf.keys().any(|name| name.starts_with("song-")));
}

#[test]
fn the_reader_stays_awake_for_an_open_song_and_no_longer() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    assert!(reader.awake.is_empty());
    reader.open("A Home on the Range");
    assert_eq!(reader.awake, [true]);
    reader.key(Key::PageDown);
    assert_eq!(reader.awake, [true, true]);
    reader.back();
    assert_eq!(reader.awake, [true, true, false]);
}

#[test]
fn a_store_that_does_not_answer_never_has_its_records_written_over() {
    for refused in [STATE, SONGS] {
        let mut reader = Reader::new(CLARA_BW_METRICS);
        reader.refused = Some(refused.to_owned());
        reader.send(&[("early", "txt", SHEET.as_bytes())]);
        reader.start();
        let text = reader.text();
        assert!(text.contains("could not be read"), "{text}");
        reader.tap(screens::SETLISTS);
        reader.tap(screens::NEW_LIST);
        reader.write("Sunday");
        assert!(reader.store.is_empty(), "{refused}: {:?}", reader.store);
        assert!(reader.shelf.keys().any(|name| name.starts_with("sent-")));
    }
}

#[test]
fn a_damaged_record_is_kept_aside_and_the_owner_is_told() {
    for (record, aside) in [(SONGS, DAMAGED_SONGS), (STATE, DAMAGED_STATE)] {
        let mut reader = Reader::new(CLARA_BW_METRICS);
        reader
            .store
            .insert(record.to_owned(), b"\x00\x01damaged".to_vec());
        reader.start();
        assert_eq!(reader.store[aside], b"\x00\x01damaged");
        assert!(reader.text().contains("damaged"), "{record}");
        reader.assert_fits("the library with a damaged record");
    }
}

#[test]
fn a_song_whose_file_is_gone_says_what_to_do_and_can_be_turned_past() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.store.insert(
        SONGS.to_owned(),
        b"songs 1\nsong\t1\t2\tKept\tAnon\n".to_vec(),
    );
    reader
        .store
        .insert(STATE.to_owned(), b"v1\nopen\tsong-1\t\n".to_vec());
    reader
        .shelf
        .insert("song-2.cho".to_owned(), b"[G]Still here\n".to_vec());
    reader.start();
    assert!(reader.text().contains("Still here"));
    reader.shelf.remove("song-2.cho");
    reader.restart();
    let text = reader.text();
    assert!(text.contains("Send it from your computer again"), "{text}");
    reader.assert_fits("a song that is gone");
}

#[test]
fn every_screen_fits_at_the_ordinary_and_the_larger_sizes() {
    every_screen_fits(&[
        CLARA_BW_METRICS,
        DisplayMetrics::for_panel(1072, 1448, 300, TextScale::ExtraLarge),
        DisplayMetrics::for_panel(1072, 1448, 300, TextScale::Largest),
    ]);
}

/// The typeface is made for the first panel a process measures with, and stays
/// at that panel's pixels. The smaller panel is therefore tested in a process
/// of its own, where the type is as large on it as it is on the reader.
#[test]
fn the_small_panel_passes_in_a_process_of_its_own() {
    let this = std::env::current_exe().expect("the test program");
    let run = std::process::Command::new(this)
        .args(["--exact", "--ignored", "tests::on_the_small_panel"])
        .output()
        .expect("a second run of the test program");
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
#[ignore = "run by the test before it, in a process of its own"]
fn on_the_small_panel() {
    every_chord_is_over_its_syllable(small_panel(TextScale::Default));
    every_screen_fits(&[
        small_panel(TextScale::Default),
        small_panel(TextScale::ExtraLarge),
        small_panel(TextScale::Largest),
    ]);
}

fn every_screen_fits(panels: &[DisplayMetrics]) {
    let sheet = "{t: A Rather Long Title for a Song about the Weather}\n{artist: Somebody}\n[G]Oh my [Xyz]word\n";
    for metrics in panels {
        let mut reader = Reader::new(*metrics);
        reader.know_how_to_turn();
        reader.start();
        reader.assert_fits("nothing sent yet");
        reader.push(&[("score-a", "Suite No. 1 in G major, with a long title", 2)]);
        reader.send(&[
            ("weather", "cho", sheet.as_bytes()),
            ("Friday", "setlist", b"Weather\nA Home on the Range\n"),
        ]);
        reader.come_back();
        reader.assert_fits("the library");
        reader.tap(screens::HELP);
        reader.assert_fits("how to add music");
        reader.back();
        let id = reader.id_of("A Rather Long Title for a Song about the Weather");
        reader.tap(&format!("open-song-{id}"));
        reader.assert_fits("a song");
        reader.tap(screens::MENU);
        reader.assert_fits("the panel of a song with a chord that was not read");
        reader.back();
        reader.back();
        reader.tap("open-score-a");
        reader.assert_fits("a score");
        reader.tap(screens::MENU);
        reader.assert_fits("the panel of a score");
        reader.back();
        reader.back();
        reader.tap(screens::SETLISTS);
        reader.assert_fits("setlists");
        reader.tap("list-0");
        reader.assert_fits("a setlist");
        reader.tap(screens::ADD);
        reader.assert_fits("choosing music");
    }
}
