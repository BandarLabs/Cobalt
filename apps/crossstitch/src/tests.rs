//! The app end to end, against a store and a shelf held in memory.

use super::*;
use kobo_inbox::Sent;
use kobo_sdk::{
    Chrome, Command, DiagnosticSeverity, DisplayMetrics, Screen, StoreError, StoreRequest,
    TextScale, CLARA_BW_METRICS,
};
use std::collections::VecDeque;

const SMALL_PANEL: DisplayMetrics = DisplayMetrics {
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    ..CLARA_BW_METRICS
};

/// What the reader keeps between one run of the app and the next.
#[derive(Clone, Default)]
struct Kept {
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    /// Refuses every save while set, as a full reader does.
    full: bool,
}

struct Bench {
    runner: AppRunner<App>,
    kept: Kept,
    screen: Option<Screen>,
    metrics: DisplayMetrics,
}

impl Bench {
    fn open(kept: Kept, metrics: DisplayMetrics) -> Self {
        let mut bench = Self {
            runner: AppRunner::with_metrics(App::default(), metrics),
            kept,
            screen: None,
            metrics,
        };
        let commands = bench.runner.start();
        bench.serve(commands);
        bench
    }

    fn fresh() -> Self {
        Self::open(Kept::default(), CLARA_BW_METRICS)
    }

    /// Answers everything the app asks for until it asks for nothing.
    fn serve(&mut self, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(self.runner.store_result(result));
                }
                _ => {}
            }
        }
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { key, value } => {
                if self.kept.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                self.kept.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.kept.store.get(&key).cloned(),
                key,
            },
            StoreRequest::Forget { key } => {
                self.kept.store.remove(&key);
                StoreResult::Forgotten { key }
            }
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                if self.kept.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                let file = self.kept.shelf.entry(name.clone()).or_default();
                file.truncate(usize::try_from(offset).expect("offset"));
                file.extend(bytes);
                StoreResult::ShelfWritten {
                    name,
                    size: u32::try_from(file.len()).expect("size"),
                }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => {
                let Some(file) = self.kept.shelf.get(&name) else {
                    return StoreResult::Denied(StoreError::Missing);
                };
                let from = usize::try_from(offset).expect("offset").min(file.len());
                let to = (from + usize::try_from(length).expect("length")).min(file.len());
                StoreResult::ShelfRead {
                    name,
                    offset,
                    bytes: file[from..to].to_vec(),
                    size: u32::try_from(file.len()).expect("size"),
                }
            }
            StoreRequest::ShelfRemove { name } => {
                self.kept.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("the app has no use for {other:?}"),
        }
    }

    fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.serve(commands);
    }

    /// Taps a square of the block on screen, or a sign in the strip.
    fn touch(&mut self, x: u16, y: u16) {
        self.act(ActionId(0x6d00_0000 | (u32::from(x) << 12) | u32::from(y)));
    }

    fn grid(&mut self) -> draw::Grid {
        match &self.runner.app_mut().drawn {
            Some(screens::Drawn::Part { grid } | screens::Drawn::Block { grid, .. }) => *grid,
            _ => panic!("no chart is on screen"),
        }
    }

    fn touch_square(&mut self, across: u16, down: u16) {
        let grid = self.grid();
        let middle = |at: u16| grid.gutter + at * grid.cell + grid.cell / 2;
        self.touch(middle(across), middle(down));
    }

    /// Everything on the screen, as text to look for words in.
    fn drawn(&self) -> String {
        // A command is sent with hyphens that do not break.
        format!("{:?}", self.screen)
            .replace("\\u{2011}", "-")
            .replace('\u{2011}', "-")
    }

    fn says(&self, words: &str) -> bool {
        self.drawn().contains(words)
    }

    #[track_caller]
    fn assert_fits(&self) {
        let screen = self.screen.as_ref().expect("a screen");
        let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
        let errors: Vec<_> = screen
            .diagnostics(&self.metrics, &chrome)
            .issues
            .into_iter()
            .filter(|issue| issue.severity == DiagnosticSeverity::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
    }

    fn sewn(&mut self) -> usize {
        let open = self.runner.app_mut().open.as_ref().expect("a chart");
        open.progress.count()
    }
}

/// Puts a file on the shelf the way `kobo send` does.
fn send(kept: &mut Kept, title: &str, digit: char, text: &str) -> String {
    let sha256 = digit.to_string().repeat(64);
    let file = kobo_inbox::file_name(&sha256, "oxs");
    let mut list = kept
        .shelf
        .get(kobo_inbox::MANIFEST)
        .and_then(|bytes| kobo_inbox::decode(bytes).ok())
        .unwrap_or_default();
    list.push(Sent {
        file: file.clone(),
        title: title.to_owned(),
        kind: "oxs".to_owned(),
        bytes: u64::try_from(text.len()).expect("size"),
        sha256,
    });
    kept.shelf
        .insert(kobo_inbox::MANIFEST.to_owned(), kobo_inbox::encode(&list));
    kept.shelf.insert(file.clone(), text.as_bytes().to_vec());
    file
}

const ROBIN: &str = r#"<chart><properties chartwidth="24" chartheight="12" charttitle="Robin"/>
<palette><palette_item index="1" number="DMC 321" name="Red" color="BE1428"/>
<palette_item index="2" name="Brown" color="3C2814"/></palette>
<fullstitches><stitch x="0" y="0" palindex="1" marked="true"/><stitch x="1" y="0" palindex="1"/>
<stitch x="2" y="0" palindex="2"/><stitch x="22" y="11" palindex="1"/></fullstitches></chart>"#;

#[test]
fn a_first_run_has_a_chart_to_sew_before_anything_is_sent() {
    let mut bench = Bench::fresh();
    assert!(bench.says("Border from an oriental carpet"));
    assert!(bench.says("72 by 40 · Not started"));
    bench.assert_fits();
    bench.tap("chart-dillmont-288");
    assert!(bench.says("Whole chart"));
    assert!(bench.says("2,880 stitches"));
    bench.assert_fits();
    bench.tap("sew");
    assert!(bench.says("Column 1, row 1"));
    bench.assert_fits();
}

#[test]
fn every_screen_fits_every_supported_panel_at_every_text_size() {
    for panel in [CLARA_BW_METRICS, SMALL_PANEL] {
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let mut bench = Bench::open(Kept::default(), metrics);
            bench.assert_fits();
            bench.tap("add-chart");
            assert!(bench.says("kobo send FILE --to crossstitch"));
            bench.assert_fits();
            bench.tap("page-next");
            assert!(bench.says("stay marked"));
            bench.assert_fits();
            bench.act(ActionId::BACK);
            bench.tap("chart-dillmont-288");
            bench.assert_fits();
            bench.tap("view-key");
            bench.assert_fits();
            bench.tap("view-part");
            bench.assert_fits();
            assert!(bench.grid().cell >= 24, "{metrics:?}: {:?}", bench.grid());
            bench.touch_square(12, 3);
            assert!(bench.says("Column 11, row 1"), "{metrics:?}");
            bench.assert_fits();
            // A square is the thing tapped most, so it may not shrink to
            // make room for words.
            let cell = i32::from(bench.grid().cell);
            assert!(cell >= metrics.tenth_mm(50), "{metrics:?}: {cell} pixels");
            bench.tap("thread");
            bench.tap("thread-1");
            bench.assert_fits();
            bench.tap("mark");
            bench.assert_fits();
            bench.act(ActionId::BACK);
            bench.tap("more");
            bench.tap("about");
            bench.assert_fits();
            let mut read = bench.drawn();
            for _ in 0..4 {
                bench.tap("page-next");
                bench.assert_fits();
                read.push_str(&bench.drawn());
            }
            for words in ["Public domain", "Encyclopedia", "On 14 count cloth"] {
                assert!(read.contains(words), "{words} at {metrics:?}");
            }
        }
    }
}

#[test]
fn a_marked_stitch_and_the_place_in_the_chart_survive_a_restart() {
    let mut bench = Bench::fresh();
    bench.tap("chart-dillmont-288");
    bench.tap("sew");
    bench.tap("page-next");
    assert!(bench.says("Column 11, row 1"));
    bench.touch_square(4, 2);
    assert_eq!(bench.sewn(), 1);
    let mut again = Bench::open(bench.kept.clone(), CLARA_BW_METRICS);
    assert!(again.says("Column 11, row 1"), "it did not reopen there");
    assert_eq!(again.sewn(), 1);
    // Tapped again, the same stitch is unmarked.
    again.touch_square(4, 2);
    assert_eq!(again.sewn(), 0);
}

#[test]
fn a_row_number_marks_its_ten_and_undo_takes_it_back() {
    let mut bench = Bench::fresh();
    bench.tap("chart-dillmont-288");
    bench.tap("sew");
    let grid = bench.grid();
    bench.touch(10, grid.gutter + grid.cell / 2);
    assert_eq!(bench.sewn(), 10);
    bench.tap("mark");
    assert_eq!(bench.sewn(), 100);
    assert!(bench.says("All 100 here sewn"));
    bench.tap("undo");
    assert_eq!(bench.sewn(), 10);
    bench.tap("undo");
    assert_eq!(bench.sewn(), 0);
}

#[test]
fn a_chosen_sign_marks_only_its_own_stitches_and_leads_to_the_next() {
    let mut kept = Kept::default();
    send(&mut kept, "robin", 'a', ROBIN);
    let mut bench = Bench::open(kept, CLARA_BW_METRICS);
    bench.tap("chart-aaaaaaaaaaaaaaaa");
    bench.tap("view-key");
    assert!(bench.says("DMC 321 Red"));
    bench.tap("thread-1");
    assert!(bench.says("1 of 2 left here"));
    bench.tap("mark");
    assert_eq!(bench.sewn(), 2);
    bench.tap("next");
    assert!(bench.says("Column 21, row 11"));
    // The strip under the block clears the choice.
    let grid = bench.grid();
    bench.touch(grid.gutter + 5, grid.height() + grid.cell / 2);
    assert!(bench.says("Every thread"));
}

#[test]
fn a_sent_chart_is_added_with_its_marks_and_the_sent_file_goes() {
    let mut kept = Kept::default();
    let file = send(&mut kept, "robin", 'a', ROBIN);
    let mut bench = Bench::open(kept, CLARA_BW_METRICS);
    assert!(bench.says("Robin"));
    assert!(bench.says("24 by 12 · 25% sewn"));
    assert!(!bench.kept.shelf.contains_key(&file));
    assert!(bench.kept.shelf.contains_key("chart-aaaaaaaaaaaaaaaa"));
    bench.tap("chart-aaaaaaaaaaaaaaaa");
    assert_eq!(bench.sewn(), 1);
    // Sent again, it is the same chart, and nothing sewn is lost.
    let mut kept = bench.kept.clone();
    kept.store.remove(OPEN);
    send(&mut kept, "robin", 'a', ROBIN);
    let mut again = Bench::open(kept, CLARA_BW_METRICS);
    let library = again.runner.app_mut().library.clone().expect("a list");
    assert_eq!(library.charts.len(), 2);
    assert!(!again.kept.shelf.contains_key(&file));
}

#[test]
fn a_file_that_is_not_a_chart_is_refused_and_the_next_one_still_arrives() {
    let mut kept = Kept::default();
    let bad = send(&mut kept, "Shopping", 'b', "eggs, milk");
    send(&mut kept, "robin", 'a', ROBIN);
    let bench = Bench::open(kept, CLARA_BW_METRICS);
    assert!(bench.says("Shopping was not added. This is not an OXS chart."));
    assert!(bench.says("Robin"));
    assert!(!bench.kept.shelf.contains_key(&bad));
    bench.assert_fits();
}

#[test]
fn a_reader_with_no_room_keeps_the_sent_file_for_another_day() {
    let mut first = Bench::fresh();
    first.kept.full = true;
    let file = send(&mut first.kept, "robin", 'a', ROBIN);
    let mut bench = Bench::open(first.kept, CLARA_BW_METRICS);
    assert!(bench.says("There is no room left."));
    assert!(bench.kept.shelf.contains_key(&file));
    let mut kept = std::mem::take(&mut bench.kept);
    kept.full = false;
    let bench = Bench::open(kept, CLARA_BW_METRICS);
    assert!(bench.says("24 by 12"));
    assert!(!bench.kept.shelf.contains_key(&file));
}

#[test]
fn a_removed_chart_can_be_put_back_and_its_file_goes_only_after_that() {
    let mut kept = Kept::default();
    send(&mut kept, "robin", 'a', ROBIN);
    let mut bench = Bench::open(kept, CLARA_BW_METRICS);
    let remove = |bench: &mut Bench| {
        bench.tap("chart-aaaaaaaaaaaaaaaa");
        bench.tap("more");
        bench.tap("remove");
    };
    remove(&mut bench);
    assert!(bench.says("Removed Robin."));
    bench.assert_fits();
    bench.tap("put-back");
    assert!(bench.says("24 by 12"));
    remove(&mut bench);
    assert!(bench.kept.shelf.contains_key("chart-aaaaaaaaaaaaaaaa"));
    bench.tap("add-chart");
    assert!(!bench.kept.shelf.contains_key("chart-aaaaaaaaaaaaaaaa"));
    assert!(!bench.kept.store.contains_key("done-aaaaaaaaaaaaaaaa"));
}

#[test]
fn no_control_beside_a_chart_is_mistaken_for_a_point_in_it() {
    for name in [
        "view-whole",
        "view-part",
        "view-key",
        "sew",
        "next",
        "mark",
        "undo",
        "thread",
        "page-next",
        "page-previous",
        "more",
        "about",
        "clear",
        "remove",
    ] {
        assert_eq!(action_id(name).picture_point(), None, "{name}");
    }
}

#[test]
fn an_empty_list_says_how_to_send_a_chart_and_offers_the_sample() {
    let mut bench = Bench::fresh();
    bench.tap("chart-dillmont-288");
    bench.tap("more");
    bench.tap("remove");
    assert!(bench.says("No charts"));
    assert!(bench.says("kobo send FILE --to crossstitch"));
    bench.assert_fits();
    // The help offers it too, and is fuller for it.
    for panel in [CLARA_BW_METRICS, SMALL_PANEL] {
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let mut again = Bench::open(bench.kept.clone(), metrics);
            again.assert_fits();
            again.tap("add-chart");
            again.assert_fits();
            again.tap("page-next");
            assert!(again.says("Use the sample chart"));
            again.assert_fits();
        }
    }
    bench.tap("sample");
    assert!(bench.says("Border from an oriental carpet"));
}

#[test]
fn a_list_that_cannot_be_read_is_never_saved_over() {
    let mut runner = AppRunner::new(App::default());
    runner.start();
    runner.store_result(StoreResult::Loaded {
        key: OPEN.to_owned(),
        value: None,
    });
    let commands = runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
    assert!(format!("{commands:?}").contains("Your charts could not be read"));
    let commands = runner.action(action_id("retry"));
    assert!(commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Load { .. }))));
}

#[test]
fn progress_from_a_damaged_record_starts_the_chart_again_instead_of_failing() {
    let mut bench = Bench::fresh();
    bench.tap("chart-dillmont-288");
    bench.tap("sew");
    bench.touch_square(0, 0);
    let mut kept = bench.kept.clone();
    kept.store
        .insert("done-dillmont-288".to_owned(), b"nonsense".to_vec());
    let mut again = Bench::open(kept, CLARA_BW_METRICS);
    assert_eq!(again.sewn(), 0);
    again.assert_fits();
}
