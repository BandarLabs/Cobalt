//! The application driven as the runtime drives it, with a library that
//! answers from memory.

use super::*;
use kobo_sdk::{
    AppRunner, Chrome, Command, DisplayMetrics, StoreError, StoreRequest, TextScale,
    CLARA_BW_METRICS,
};
use std::collections::BTreeMap;

fn the_day() -> Day {
    Day::new(2026, 12, 10).unwrap()
}

fn the_next_day() -> Day {
    Day::new(2026, 12, 11).unwrap()
}

/// A reader's store and shelf, and a library that has every page.
#[derive(Default)]
struct Reader {
    state: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    /// What the network answers with instead of a file, when it does.
    refusing: Option<TaskError>,
    /// Whether that is so for the parts of pages alone.
    parts_only: bool,
    asked: Vec<String>,
    screen: Option<Screen>,
    metrics: Option<DisplayMetrics>,
    pictures: usize,
}

const CONTENTS: &str = r#"<mets><file><FLocat xlink:href="0753.jp2"/></file>
<file><FLocat xlink:href="0753.xml"/></file><file><FLocat xlink:href="0754.jp2"/></file>
<file><FLocat xlink:href="0755.jp2"/></file></mets>"#;

/// A page of forty lines of words, in one column down the left of the scan.
fn page_of_words() -> String {
    use std::fmt::Write as _;
    let mut out = String::from("<alto><Page WIDTH=\"1000\" HEIGHT=\"1400\"><TextBlock>");
    for line in 0..80 {
        let top = 20 + line * 16;
        let _ = write!(
            out,
            "<TextLine><String CONTENT=\"line\" HPOS=\"20\" VPOS=\"{top}\" WIDTH=\"40\" HEIGHT=\"12\"/>\
             <String CONTENT=\"{line}\" HPOS=\"70\" VPOS=\"{top}\" WIDTH=\"40\" HEIGHT=\"12\"/></TextLine>"
        );
    }
    out + "</TextBlock></Page></alto>"
}

fn picture() -> Vec<u8> {
    let (width, height) = (500_u32, 700_u32);
    let grey: Vec<u8> = (0..width * height)
        .map(|at| if at % 9 < 3 { 60 } else { 200 })
        .collect();
    kobo_image::encode_png_grey(width, height, &grey).unwrap()
}

impl Reader {
    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.state.get(&key).cloned(),
                key,
            },
            StoreRequest::Save { key, value } => {
                self.state.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                let file = self.shelf.entry(name.clone()).or_default();
                file.truncate(usize::try_from(offset).unwrap());
                file.extend(bytes);
                StoreResult::ShelfWritten {
                    size: u32::try_from(file.len()).unwrap(),
                    name,
                }
            }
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
            other => panic!("this test did not expect {other:?}"),
        }
    }

    fn fetched(&mut self, address: String) -> TaskOutcome {
        let refused = self
            .refusing
            .filter(|_| !self.parts_only || address.contains("pct:"));
        let outcome = if let Some(error) = refused {
            TaskOutcome::Failed(error)
        } else if address.contains("/image-services/") {
            TaskOutcome::Completed(picture())
        } else if address.ends_with("01.xml") {
            TaskOutcome::Completed(CONTENTS.as_bytes().to_vec())
        } else {
            TaskOutcome::Completed(page_of_words().into_bytes())
        };
        self.asked.push(address);
        outcome
    }

    /// Answers everything the application asks for until it is quiet.
    fn settle(&mut self, runner: &mut AppRunner<OldNews>, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        for _ in 0..2_000 {
            let Some(command) = waiting.pop_front() else {
                return;
            };
            match command {
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(runner.store_result(result));
                }
                Command::Spawn { task, work } => {
                    let outcome = match work {
                        Task::Fetch { url, .. } => self.fetched(url),
                        _ => TaskOutcome::Completed(Vec::new()),
                    };
                    waiting.extend(runner.task_outcome(task, outcome));
                }
                Command::PutPicture { .. } => self.pictures += 1,
                Command::SetScreen(screen) => self.screen = Some(screen),
                _ => {}
            }
        }
        panic!("the application never settles");
    }
}

fn opened(reader: &mut Reader, metrics: DisplayMetrics, today: fn() -> Day) -> AppRunner<OldNews> {
    reader.metrics = Some(metrics);
    let mut runner = AppRunner::with_metrics(OldNews::new(today), metrics);
    let commands = runner.start();
    reader.settle(&mut runner, commands);
    runner
}

fn act(reader: &mut Reader, runner: &mut AppRunner<OldNews>, action: ActionId) {
    let commands = runner.action(action);
    reader.settle(runner, commands);
}

fn tap(reader: &mut Reader, runner: &mut AppRunner<OldNews>, name: &str) {
    act(reader, runner, action_id(name));
}

/// What a finger there does, asked of the screen as it is laid out, so that a
/// picture that cannot be touched fails here too.
fn tap_picture(reader: &mut Reader, runner: &mut AppRunner<OldNews>, x: i32, y: i32) {
    let metrics = reader.metrics.expect("a panel");
    let screen = reader.screen.clone().expect("a screen");
    let chrome = Chrome::for_screen(&screen, false, Chrome::measuring(true).status);
    let action = screen
        .layout_with(&metrics, &chrome)
        .hit_test(x, y)
        .expect("a picture that can be touched");
    assert!(action.picture_point().is_some(), "{action:?}");
    act(reader, runner, action);
}

fn place(runner: &AppRunner<OldNews>) -> &Place {
    runner.app().saved.place.as_ref().expect("a page is open")
}

#[test]
fn the_first_opening_shows_a_whole_page_from_about_a_hundred_years_ago() {
    let mut reader = Reader::default();
    let runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    let (year, month, day) = place(&runner).issue.day.date();
    assert_eq!((month, day), (12, 10));
    assert!((1900..=1930).contains(&year), "{year}");
    assert!(runner.app().shown.as_ref().unwrap().sharp);
    assert_eq!(place(&runner).pages.len(), 3);
    assert!(reader
        .asked
        .iter()
        .all(|address| address.starts_with("https://tile.loc.gov/")));
}

#[test]
fn a_tap_reads_a_part_large_and_a_tap_at_its_edge_moves_along() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    tap_picture(&mut reader, &mut runner, 500, 600);
    let View::Part(first, Size::Columns) = place(&runner).view else {
        panic!("{:?}", place(&runner).view);
    };
    assert!(runner.app().shown.as_ref().unwrap().sharp);
    tap_picture(&mut reader, &mut runner, 536, 1290);
    let View::Part(below, _) = place(&runner).view else {
        panic!("the part went away");
    };
    assert!(below.top > first.top && below.left == first.left);
    // The part below had been fetched already, so moving to it asked for
    // nothing but the one after it.
    let parts = reader.asked.iter().filter(|a| a.contains("pct:")).count();
    assert_eq!(parts, 3);
    tap_picture(&mut reader, &mut runner, 536, 650);
    assert!(matches!(place(&runner).view, View::Part(_, Size::Large)));
    act(&mut reader, &mut runner, ActionId::BACK);
    assert_eq!(place(&runner).view, View::Whole);
}

#[test]
fn the_text_of_a_larger_part_still_has_whole_lines() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    tap_picture(&mut reader, &mut runner, 100, 200);
    let View::Part(usual, Size::Columns) = place(&runner).view else {
        panic!("no part");
    };
    tap(&mut reader, &mut runner, "size");
    let View::Part(larger, Size::Large) = place(&runner).view else {
        panic!("no larger part");
    };
    tap(&mut reader, &mut runner, "words");
    let View::Words(part, Size::Large, 0) = place(&runner).view else {
        panic!("no text");
    };
    assert_eq!(part.width, usual.width);
    assert!(larger.width < usual.width);
    let first = &runner.app().text.as_ref().unwrap().1[0][0];
    assert_eq!(first, screens::WARNING);
    act(&mut reader, &mut runner, ActionId::BACK);
    let View::Part(back, Size::Large) = place(&runner).view else {
        panic!("no larger part to go back to");
    };
    assert_eq!(back.width, larger.width);
}

#[test]
fn the_text_of_a_part_begins_with_its_warning_and_runs_on_into_the_next_part() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    // The one column of the page stands at its left edge.
    tap_picture(&mut reader, &mut runner, 100, 200);
    tap(&mut reader, &mut runner, "words");
    let first = &runner.app().text.as_ref().unwrap().1[0][0];
    assert_eq!(first, screens::WARNING);
    let View::Words(part, _, _) = place(&runner).view else {
        panic!("no text");
    };
    for _ in 0..12 {
        let commands = runner.page_turn(true);
        reader.settle(&mut runner, commands);
    }
    let View::Words(later, _, _) = place(&runner).view else {
        panic!("the text went away");
    };
    assert_ne!(part, later);
    act(&mut reader, &mut runner, ActionId::BACK);
    assert_eq!(place(&runner).view, View::Part(later, Size::Columns));
}

#[test]
fn opening_again_the_same_day_returns_to_the_part_without_the_network() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    tap(&mut reader, &mut runner, "next-page");
    tap_picture(&mut reader, &mut runner, 500, 600);
    let left = place(&runner).clone();
    assert_eq!(left.page, 1);
    reader.refusing = Some(TaskError::Offline);
    reader.asked.clear();
    let again = opened(&mut reader, CLARA_BW_METRICS, the_day);
    assert_eq!(*place(&again), left);
    assert!(again.app().shown.as_ref().unwrap().sharp);
    assert!(again.app().failure.is_none());
}

#[test]
fn a_new_day_brings_a_new_page_and_keeps_the_way_back_to_the_last_one() {
    let mut reader = Reader::default();
    let runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    let before = place(&runner).clone();
    reader.refusing = Some(TaskError::Offline);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_next_day);
    assert_eq!(place(&runner).issue.day.date().2, 11);
    assert!(runner.app().failure.is_some());
    // With no network today's page cannot come, and the last one still opens.
    tap(&mut reader, &mut runner, "earlier");
    assert_eq!(*place(&runner), before);
    assert!(runner.app().shown.is_some());
}

#[test]
fn a_part_that_cannot_be_fetched_leaves_the_soft_picture_and_says_why() {
    let mut reader = Reader {
        refusing: Some(TaskError::Unreachable),
        parts_only: true,
        ..Reader::default()
    };
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    tap_picture(&mut reader, &mut runner, 500, 600);
    let shown = runner.app().shown.as_ref().unwrap();
    assert!(!shown.sharp);
    assert!(reader.screen.as_ref().unwrap().overlay.is_some());
    let asked = reader.asked.len();
    tap(&mut reader, &mut runner, "close");
    assert!(reader.screen.as_ref().unwrap().overlay.is_none());
    assert_eq!(reader.asked.len(), asked);
    reader.refusing = None;
    tap_picture(&mut reader, &mut runner, 536, 1290);
    assert!(runner.app().shown.as_ref().unwrap().sharp);
}

#[test]
fn another_day_and_another_paper_can_be_chosen() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    for name in ["papers", "another-day", "month-2", "day-29", "issue-0"] {
        tap(&mut reader, &mut runner, name);
    }
    let (_, month, day) = place(&runner).issue.day.date();
    assert_eq!((month, day), (2, 29));
    assert!(runner.app().saved.earlier.is_some());
    tap(&mut reader, &mut runner, "pages");
    tap(&mut reader, &mut runner, "page-2");
    assert_eq!(place(&runner).page, 2);
}

#[test]
fn a_damaged_file_is_reported_and_never_stops_the_reader() {
    let mut reader = Reader::default();
    let runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    drop(runner);
    // What was kept has been cut short, so it is fetched again when asked.
    reader
        .shelf
        .insert("page".to_owned(), b"\xff\xd8\xff".to_vec());
    let mut runner = opened(&mut reader, CLARA_BW_METRICS, the_day);
    assert!(runner.app().failure.is_some());
    tap(&mut reader, &mut runner, "retry");
    assert!(runner.app().shown.is_some());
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

#[test]
fn every_screen_fits_every_panel_at_every_text_size() {
    let look = |reader: &Reader, metrics: &DisplayMetrics, name: &str| {
        let screen = reader.screen.clone().expect("a screen");
        let chrome = Chrome::for_screen(&screen, false, Chrome::measuring(true).status);
        let found = screen.diagnostics(metrics, &chrome);
        assert!(!found.has_errors(), "{name} at {metrics:?}: {found:?}");
    };
    let check = |metrics: DisplayMetrics| {
        let mut reader = Reader::default();
        let mut runner = opened(&mut reader, metrics, the_day);
        look(&reader, &metrics, "page");
        for name in [
            "papers",
            "next",
            "another-day",
            "month-1",
            "day-31",
            "issue-0",
            "pages",
            "page-0",
        ] {
            tap(&mut reader, &mut runner, name);
            look(&reader, &metrics, name);
        }
        tap_picture(&mut reader, &mut runner, 300, 300);
        look(&reader, &metrics, "part");
        tap(&mut reader, &mut runner, "words");
        look(&reader, &metrics, "text");
        let mut offline = Reader {
            state: reader.state.clone(),
            refusing: Some(TaskError::Offline),
            ..Reader::default()
        };
        let _ = opened(&mut offline, metrics, the_next_day);
        look(&offline, &metrics, "no network");
        let mut soft = Reader {
            refusing: Some(TaskError::Unreachable),
            parts_only: true,
            ..Reader::default()
        };
        let mut runner = opened(&mut soft, metrics, the_day);
        tap_picture(&mut soft, &mut runner, 300, 300);
        look(&soft, &metrics, "no sharp picture");
    };
    // Each panel shrinks whole newspaper pages of its own, so they are
    // checked side by side.
    let panels = panels();
    std::thread::scope(|scope| {
        for some in panels.chunks(panels.len().div_ceil(4)) {
            scope.spawn(|| some.iter().copied().for_each(check));
        }
    });
}

#[test]
fn the_wait_for_a_page_names_the_paper_that_is_coming() {
    let mut app = OldNews::new(the_day);
    let mut context = Context::default();
    app.open_today(&mut context);
    let drawn = context
        .take_commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::SetScreen(screen) => Some(format!("{screen:?}")),
            _ => None,
        })
        .next_back()
        .expect("a screen");
    let title = app.saved.place.as_ref().unwrap().issue.paper().title;
    assert!(drawn.contains(title), "{drawn}");
    assert!(drawn.contains("Getting the page"), "{drawn}");
}
