//! Scores, and scores and songs played together, driven as the runtime
//! drives them.

use super::*;
use crate::library::ScoreLeft;
use crate::tests::Reader;
use kobo_sdk::{DisplayMetrics, StoreError, TextScale, CLARA_BW_METRICS};
use kobo_ui::Orientation;
use std::collections::BTreeSet;

fn with_scores(scores: &[(&str, &str, u32)]) -> Reader {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.push(scores);
    reader.know_how_to_turn();
    reader.start();
    reader
}

fn half(reader: &Reader, id: &str) -> (u32, bool) {
    let left = reader.runner.app().place.score(id);
    (left.page, left.bottom_half)
}

/// Everything the released version 0.1.18 left on a reader: its record, as
/// that version writes it, beside the pages and the list it reads.
#[test]
fn a_reader_with_the_released_version_opens_with_its_library_setlists_and_marks() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.push(&[("score-5e1f", "Prelude", 6), ("score-9a00", "Gavotte", 2)]);
    reader.store.insert(
        STATE.to_owned(),
        b"v1\nlast\tscore-5e1f\nscore\tscore-5e1f\t2\t1\t1\t0\nscore\tscore-9a00\t0\t0\t0\t1\nsetlist\tSetlist 1\tscore-9a00,score-5e1f\nsetlist\tSetlist 2\t\n".to_vec(),
    );
    reader.start();
    let text = reader.text();
    assert!(
        text.contains("Prelude") && text.contains("6 pages"),
        "{text}"
    );
    assert!(text.contains("page 1 marked"), "{text}");
    assert!(!text.contains("A Home on the Range"), "{text}");
    assert!(!text.contains("Included"), "{text}");
    reader.tap("open-score-5e1f");
    assert!(reader.text().contains("Turning pages"), "it is new to them");
    reader.tap(screens::START);
    assert_eq!(half(&reader, "score-5e1f"), (2, true));
    reader.tap(screens::MENU);
    let text = reader.text();
    assert!(text.contains("3 of 6 \u{b7} bottom half"), "{text}");
    assert!(text.contains("Margins cropped, staves larger"), "{text}");
    reader.back();
    reader.back();
    reader.tap(screens::SETLISTS);
    let text = reader.text();
    assert!(
        text.contains("2 scores") && text.contains("Empty"),
        "{text}"
    );
    reader.tap("list-0");
    let text = reader.text();
    assert!(text.contains("1. Gavotte") && text.contains("2. Prelude"));
}

#[test]
fn a_setlist_of_scores_and_songs_is_turned_through_with_one_pedal() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.push(&[("score-a", "Prelude", 2), ("score-b", "Gavotte", 1)]);
    reader.know_how_to_turn();
    reader.send(&[
        ("a", "cho", b"{t: Alpha}\n[G]A\n"),
        ("Gig", "setlist", b"Prelude\nAlpha\nGavotte\n"),
    ]);
    reader.start();
    reader.tap(screens::SETLISTS);
    assert!(reader.text().contains("2 scores, 1 song"));
    reader.tap("list-0");
    reader.assert_fits("a setlist of both kinds");
    reader.tap("entry-0");
    for wanted in [(0, true), (1, false)] {
        reader.key(Key::PageDown);
        assert_eq!(half(&reader, "score-a"), wanted);
    }
    reader.key(Key::PageDown);
    assert!(reader.text().contains("Next: Gavotte"), "{}", reader.text());
    reader.key(Key::PageDown);
    assert_eq!(half(&reader, "score-b"), (0, false));
    reader.key(Key::PageDown);
    assert!(reader.text().contains("End of the setlist."));
    reader.assert_fits("the end of a setlist");
    // Back the same way, each piece at its last page.
    reader.key(Key::PageUp);
    assert_eq!(reader.sheet().page + 1, reader.sheet().pages.len());
    reader.key(Key::PageUp);
    assert_eq!(half(&reader, "score-a").0, 1);
    reader.key(Key::PageUp);
    assert_eq!(half(&reader, "score-a"), (0, true));
    reader.key(Key::PageDown);
    reader.tap(screens::MENU);
    reader.tap(screens::LEAVE);
    assert!(reader.text().contains("1. Prelude"), "back on the setlist");
    // Turning on into a piece starts it at the top, however it was left.
    reader.tap("entry-1");
    reader.key(Key::PageDown);
    assert_eq!(half(&reader, "score-b"), (0, false));
}

#[test]
fn a_turn_of_a_score_costs_one_screen() {
    let mut reader = with_scores(&[("score-a", "Prelude", 3)]);
    reader.tap("open-score-a");
    for wanted in [(0, true), (1, false), (1, true), (2, false)] {
        let before = reader.drawn;
        reader.key(Key::Right);
        assert_eq!(half(&reader, "score-a"), wanted);
        assert_eq!(reader.drawn - before, 1);
    }
}

#[test]
fn the_end_of_a_score_is_said_once_and_the_page_stays() {
    let mut reader = with_scores(&[("score-a", "Prelude", 1)]);
    reader.tap("open-score-a");
    reader.key(Key::Right);
    assert!(reader.text().contains("Last page."));
    assert!(reader.runner.app().page.picture.is_some());
    reader.assert_fits("the last page");
    let drawn = reader.drawn;
    reader.key(Key::Right);
    assert_eq!(reader.drawn, drawn);
    reader.key(Key::Left);
    assert!(!reader.text().contains("Last page."));
    // At the first page there is nothing to turn back to, and no flash.
    let drawn = reader.drawn;
    reader.key(Key::Left);
    assert_eq!(reader.drawn, drawn);
}

#[test]
fn a_score_played_through_opens_at_its_first_page_and_one_left_halfway_does_not() {
    let mut reader = with_scores(&[("score-a", "Prelude", 2)]);
    reader.tap("open-score-a");
    reader.key(Key::Right);
    reader.back();
    reader.tap("open-score-a");
    assert_eq!(half(&reader, "score-a"), (0, true));
    reader.key(Key::Right);
    reader.back();
    reader.tap("open-score-a");
    assert_eq!(half(&reader, "score-a"), (0, false));
}

#[test]
fn a_missing_page_says_what_to_do_and_the_next_one_can_still_be_turned_to() {
    let mut reader = with_scores(&[("score-a", "Prelude", 3)]);
    reader.shelf.remove("score-a-001.png");
    reader
        .shelf
        .insert("score-a-002.png".to_owned(), b"nonsense".to_vec());
    reader.tap("open-score-a");
    // The first tap would show the missing page above this one. This one is
    // still being played, so it stays.
    reader.key(Key::Right);
    assert!(reader.text().contains("The next page is missing"));
    assert!(reader.runner.app().page.picture.is_some());
    reader.assert_fits("a page before a missing one");
    reader.key(Key::Right);
    assert!(reader.text().contains("This page is missing or damaged"));
    reader.assert_fits("a missing page");
    reader.key(Key::Right);
    reader.key(Key::Right);
    assert_eq!(half(&reader, "score-a"), (2, false));
    assert!(reader.text().contains("missing or damaged"));
    for _ in 0..4 {
        reader.key(Key::Left);
    }
    assert!(!reader.text().contains("missing or damaged"));
    assert!(reader.runner.app().page.picture.is_some());
}

#[test]
fn closing_on_the_stand_opens_there_again_and_a_score_taken_off_opens_the_library() {
    let mut reader = with_scores(&[("score-a", "Prelude", 3), ("score-b", "Gavotte", 1)]);
    reader.tap("open-score-a");
    reader.key(Key::Right);
    reader.restart();
    assert_eq!(half(&reader, "score-a"), (0, true));
    assert_eq!(reader.runner.app().view, View::Stand);
    reader.push(&[("score-b", "Gavotte", 1)]);
    reader.come_back();
    assert!(reader.text().contains("no longer on the reader"));
    reader.assert_fits("a score that went");
    reader.restart();
    assert_eq!(reader.runner.app().view, View::Library);
    assert_eq!(
        reader.runner.app().place.score("score-a"),
        ScoreLeft {
            bottom_half: true,
            ..ScoreLeft::default()
        },
        "its place is kept in case it is sent again"
    );
}

#[test]
fn a_score_pushed_while_the_stand_was_away_is_there_when_its_owner_comes_back() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    assert!(reader.text().contains("Included"));
    reader.tap(screens::HELP);
    reader.tap(screens::CHECK);
    assert!(reader.text().contains("Nothing new has arrived"));
    reader.push(&[("score-a", "Prelude", 1)]);
    reader.come_back();
    assert!(reader.text().contains("Prelude"));
    assert!(!reader.text().contains("Nothing new"), "no longer true");
    assert!(!reader.text().contains("Included"));
    reader.push(&[("score-a", "Prelude", 1), ("score-b", "Gavotte", 1)]);
    reader.tap(screens::HELP);
    reader.tap(screens::CHECK);
    let text = reader.text();
    assert!(
        text.contains("Gavotte") && !text.contains("Nothing new"),
        "{text}"
    );
}

/// Switches that say how each stands. A tap applies the switch and puts the
/// panel away.
#[test]
fn staff_width_and_the_corner_mark_are_kept_and_the_mark_is_in_the_library() {
    let mut reader = with_scores(&[("score-a", "Prelude", 3)]);
    reader.tap("open-score-a");
    reader.tap(screens::MENU);
    assert!(reader.text().contains("The whole page"));
    reader.tap(screens::ZOOM);
    assert!(!reader.text().contains("Staff width"));
    reader.tap(screens::MENU);
    assert!(reader.text().contains("Margins cropped"));
    reader.tap(screens::MARK);
    reader.restart();
    reader.back();
    assert!(reader.text().contains("3 pages \u{b7} page 1 marked"));
}

#[test]
fn a_failed_import_is_an_error_beside_the_music_that_did_arrive() {
    let mut reader = with_scores(&[("score-a", "Prelude", 3)]);
    let list = r#"{"format":"musicstand-shelf","version":"1","scores":[{"id":"score-a","title":"Prelude","digest":"d","pages":"3","width":"300","height":"420","added":"1"}],"failures":[{"input":"/home/me/Etude.pdf","reason":"not a PDF"}]}"#;
    reader
        .shelf
        .insert(MANIFEST.to_owned(), list.as_bytes().to_vec());
    reader.come_back();
    let text = reader.text();
    assert!(
        text.contains("Etude.pdf did not import: not a PDF"),
        "{text}"
    );
    assert!(!text.contains("/home/me") && text.contains("Prelude"));
    reader.assert_fits("a failed import");
}

#[test]
fn a_damaged_list_of_scores_is_told_and_the_songs_still_open() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader
        .shelf
        .insert(MANIFEST.to_owned(), b"nonsense".to_vec());
    reader.start();
    assert!(reader.text().contains("could not be listed"));
    reader.assert_fits("a damaged list of scores");
    assert!(reader.text().contains("A Home on the Range"));
}

#[test]
fn an_entry_moves_past_one_that_is_off_the_reader() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.push(&[("score-a", "Prelude", 1), ("score-c", "Gavotte", 1)]);
    reader.store.insert(
        STATE.to_owned(),
        b"v1\nsetlist\tGig\tscore-a,score-gone,score-c\n".to_vec(),
    );
    reader.start();
    reader.tap(screens::SETLISTS);
    assert!(reader.text().contains("2 scores"));
    reader.tap("list-0");
    assert!(reader.text().contains("2. Gavotte"));
    reader.tap("entry-2-menu");
    reader.tap(screens::MOVE_UP);
    assert!(reader.text().contains("1. Gavotte"));
    assert_eq!(reader.runner.app().library.setlists[0].items.len(), 3);
}

/// Every row of every list can be reached and tapped, at every text size,
/// and the last page says there is no more by staying where it is.
#[test]
fn every_piece_setlist_and_entry_is_reachable_at_every_text_size() {
    let titles: Vec<(String, String)> = (0..24)
        .map(|index| {
            (
                format!("score-{index}"),
                format!(
                    "Rehearsal score {index} with a title long enough to need measured wrapping"
                ),
            )
        })
        .collect();
    let scores: Vec<(&str, &str, u32)> = titles
        .iter()
        .map(|(id, title)| (id.as_str(), title.as_str(), 1))
        .collect();
    let list = titles
        .iter()
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let lists = (1..=12)
        .map(|number| format!("setlist\tSetlist {number}\t{list}"))
        .collect::<Vec<_>>()
        .join("\n");
    for text_scale in TextScale::STEPS {
        let mut reader = Reader::new(DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        });
        reader.push(&scores);
        reader
            .store
            .insert(STATE.to_owned(), format!("v1\n{lists}").into_bytes());
        reader.start();
        turn_through(&mut reader, "open-score-", 24);
        reader.tap(screens::SETLISTS);
        turn_through(&mut reader, "list-", 12);
        reader.tap("list-11");
        turn_through(&mut reader, "entry-", 24);
        reader.tap(screens::ADD);
        turn_through(&mut reader, "pick-score-", 24);
    }
}

fn turn_through(reader: &mut Reader, kind: &str, count: usize) {
    let mut found = BTreeSet::new();
    for _ in 0..=count {
        reader.assert_fits(kind);
        let layout = reader.layout();
        for index in 0..count {
            let action = action_id(&format!("{kind}{index}"));
            if let Some(rect) = layout.rect_of_action(action) {
                let middle = (rect.x + rect.width / 2, rect.y + rect.height / 2);
                assert_eq!(layout.hit_test(middle.0, middle.1), Some(action));
                found.insert(index);
            }
        }
        let before = reader.drawn;
        reader.key(Key::PageDown);
        if reader.drawn == before {
            break;
        }
    }
    assert_eq!(
        found,
        (0..count).collect(),
        "some {kind} rows never appeared"
    );
}

#[test]
fn a_store_that_is_full_is_told_and_the_page_still_turns() {
    let mut reader = with_scores(&[("score-a", "Prelude", 3)]);
    reader.tap("open-score-a");
    let commands = reader.runner.page_turn(true);
    drop(commands);
    let commands = reader
        .runner
        .store_result(StoreResult::Denied(StoreError::NoRoom));
    reader.run(commands);
    reader.back();
    assert!(
        reader.runner.app().keeping.trouble().is_none(),
        "saved since"
    );
}

/// The controls stay on the panel at every size, with the reader held either
/// way, for a score with a message over it and for a song that has every
/// control there is.
#[test]
fn both_panels_keep_every_control_at_every_size_held_either_way() {
    for text_scale in TextScale::STEPS {
        for orientation in [Orientation::Portrait, Orientation::Landscape] {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            }
            .oriented(orientation);
            let mut reader = Reader::new(metrics);
            reader.push(&[("score-a", "Prelude", 2)]);
            let song = "{t: Song}\n[G]Oh my [Xyz]word\n".to_owned() + &"[G]On and on\n".repeat(20);
            reader.send(&[("song", "cho", song.as_bytes())]);
            reader.shelf.remove("score-a-001.png");
            reader.start();
            let at = format!("{text_scale:?} {orientation:?}");
            reader.tap("open-score-a");
            reader.key(Key::Right);
            reader.key(Key::Right);
            reader.tap(screens::MENU);
            reader.assert_fits(&at);
            for name in [screens::ZOOM, screens::MARK, screens::LEAVE] {
                let found = reader.layout().rect_of_action(action_id(name));
                assert!(found.is_some(), "{at}: {name}");
            }
            reader.tap(screens::LEAVE);
            reader.open("Song");
            reader.tap(screens::MENU);
            reader.assert_fits(&at);
            for name in [
                sheet::KEY_UP,
                sheet::CAPO_UP,
                // The largest size has no larger one to offer.
                if text_scale == TextScale::Largest {
                    sheet::SMALLER
                } else {
                    sheet::LARGER
                },
                screens::MARK,
                screens::LEAVE,
            ] {
                let found = reader.layout().rect_of_action(action_id(name));
                assert!(found.is_some(), "{at}: {name}");
            }
        }
    }
}

#[test]
fn a_pdf_score_turns_in_two_steps_and_its_next_page_is_drawn_before_it_is_turned_to() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    // Its computer could not count the pages.
    reader.push_pdf("score-a", "Prelude", 0, 3);
    reader.know_how_to_turn();
    reader.start();
    assert!(reader.text().contains("PDF"), "{}", reader.text());
    reader.tap("open-score-a");
    assert_eq!(reader.asked, [0, 1], "the page, and the one after it");
    for wanted in [(0, true), (1, false)] {
        let before = reader.drawn;
        reader.key(Key::PageDown);
        assert_eq!(half(&reader, "score-a"), wanted);
        assert_eq!(reader.drawn - before, 1, "one screen for a turn");
    }
    assert_eq!(reader.asked, [0, 1, 2]);
    reader.tap(screens::MENU);
    assert!(reader.text().contains("2 of 3"));
    assert!(!reader.text().contains("half"), "the whole page is there");
    reader.tap(screens::ZOOM);
    reader.tap(screens::MENU);
    assert!(reader.text().contains("2 of 3 \u{b7} top half"));
    reader.back();
    for _ in 0..4 {
        reader.key(Key::PageDown);
    }
    assert!(reader.text().contains("Last page."), "{}", reader.text());
    assert_eq!(
        reader.asked,
        [0, 1, 2],
        "nothing is drawn twice, or past the end"
    );
    reader.assert_fits("the last page of a PDF");
    reader.key(Key::PageUp);
    reader.key(Key::PageUp);
    assert_eq!(half(&reader, "score-a"), (1, true));
    // Closed there, it opens there, and the library now knows its length.
    reader.back();
    assert!(reader.text().contains("3 pages"), "{}", reader.text());
    reader.tap("open-score-a");
    reader.restart();
    assert_eq!(half(&reader, "score-a"), (1, true));
    assert!(reader.runner.app().page.picture.is_some());
}

#[test]
fn a_press_before_the_first_page_of_a_pdf_is_there_does_not_turn_past_it() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.push_pdf("score-a", "Prelude", 0, 3);
    reader.know_how_to_turn();
    reader.slow = true;
    reader.start();
    reader.tap("open-score-a");
    assert!(reader.text().contains("Opening the page"));
    reader.assert_fits("a page on its way");
    reader.key(Key::PageDown);
    assert_eq!(half(&reader, "score-a"), (0, false));
    assert!(!reader.text().contains("Last page."));
}

#[test]
fn a_pdf_that_is_locked_or_gone_says_what_to_do() {
    for (file, said) in [
        (Some(b"locked".to_vec()), "needs a password"),
        (None, "missing or damaged"),
    ] {
        let mut reader = Reader::new(CLARA_BW_METRICS);
        reader.push_pdf("score-a", "Prelude", 3, 3);
        reader.shelf.remove("score-a.pdf");
        if let Some(file) = file {
            reader.shelf.insert("score-a.pdf".to_owned(), file);
        }
        reader.start();
        reader.tap("open-score-a");
        assert!(reader.text().contains(said), "{}", reader.text());
        assert!(!reader.text().contains("Turning pages"), "over no page");
        reader.assert_fits(said);
    }
}

#[test]
fn how_pages_are_turned_is_said_over_the_first_score_and_never_again() {
    for text_scale in TextScale::STEPS {
        let mut reader = Reader::new(DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        });
        reader.push(&[("score-a", "Prelude", 2), ("score-b", "Gavotte", 1)]);
        reader.start();
        reader.tap("open-score-a");
        assert!(reader.text().contains("Turning pages"));
        reader.assert_fits("how pages are turned");
        reader.tap(screens::START);
        assert!(!reader.text().contains("Turning pages"));
        assert_eq!(half(&reader, "score-a"), (0, false));
        reader.back();
        reader.tap("open-score-b");
        assert!(!reader.text().contains("Turning pages"));
        reader.back();
        reader.restart();
        reader.tap("open-score-a");
        assert!(!reader.text().contains("Turning pages"));
    }
}

#[test]
fn a_turn_or_back_puts_away_how_pages_are_turned_and_leaves_the_page() {
    for back in [false, true] {
        let mut reader = Reader::new(CLARA_BW_METRICS);
        reader.push(&[("score-a", "Prelude", 2)]);
        reader.start();
        reader.tap("open-score-a");
        if back {
            reader.back();
        } else {
            reader.key(Key::PageDown);
        }
        assert!(!reader.text().contains("Turning pages"));
        assert_eq!(reader.runner.app().view, View::Stand);
        assert_eq!(half(&reader, "score-a"), (0, false));
        reader.key(Key::PageDown);
        assert_eq!(half(&reader, "score-a"), (0, true));
    }
}

#[test]
fn the_included_scores_open_with_nothing_sent_and_step_aside_for_the_owners_own() {
    for text_scale in TextScale::STEPS {
        let mut reader = Reader::new(DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        });
        reader.know_how_to_turn();
        reader.start();
        for said in ["J. S. Bach \u{b7} cello", "Christian Petzold \u{b7} piano"] {
            assert!(reader.text().contains(said), "{}", reader.text());
        }
        reader.assert_fits("the included music");
    }
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.know_how_to_turn();
    reader.start();
    let prelude = "score-included-prelude";
    reader.tap(&format!("open-{prelude}"));
    for wanted in [(0, true), (1, false)] {
        assert!(reader.runner.app().page.picture.is_some());
        reader.key(Key::PageDown);
        assert_eq!(half(&reader, prelude), wanted);
    }
    reader.restart();
    assert_eq!(half(&reader, prelude), (1, false));
    assert!(reader.runner.app().page.picture.is_some());
    reader.back();
    reader.tap("open-score-included-minuet");
    assert!(reader.runner.app().page.picture.is_some());
    reader.back();
    reader.push(&[("score-a", "Gavotte", 1)]);
    reader.come_back();
    assert!(!reader.text().contains("Prelude"), "{}", reader.text());
}

#[test]
fn upright_the_page_fills_the_panel_and_sideways_or_with_staff_width_half_of_it_is_shown() {
    let shown = |reader: &Reader| {
        let picture = reader.runner.app().page.picture.expect("a page");
        picture.source
    };
    let mut reader = with_scores(&[("score-a", "Prelude", 2)]);
    reader.tap("open-score-a");
    let panel = (1072, 1448);
    assert_eq!(shown(&reader), panel);
    reader.key(Key::Right);
    assert_eq!(shown(&reader), panel);
    // Staff width goes to the half that was being played, and back again to
    // the page it is on.
    reader.tap(screens::MENU);
    reader.tap(screens::ZOOM);
    assert_eq!(half(&reader, "score-a"), (0, true));
    assert_ne!(shown(&reader), panel);
    reader.tap(screens::MENU);
    reader.tap(screens::ZOOM);
    assert_eq!(half(&reader, "score-a"), (0, false));
    assert_eq!(shown(&reader), panel);

    let mut reader = Reader::new(CLARA_BW_METRICS.oriented(Orientation::Landscape));
    reader.push(&[("score-a", "Prelude", 1)]);
    reader.start();
    reader.tap("open-score-a");
    assert!(reader.text().contains("the next half page"));
    reader.tap(screens::START);
    assert!(shown(&reader).0 > shown(&reader).1, "half a page");
    reader.key(Key::Right);
    assert_eq!(half(&reader, "score-a"), (0, true));
    assert!(!reader.text().contains("Last page."));
    // In landscape both widths show half a page. Neither switch turns it.
    for zoomed in [true, false] {
        reader.tap(screens::MENU);
        assert_eq!(reader.text().contains("Half a page with margins"), zoomed);
        reader.tap(screens::ZOOM);
        assert_eq!(reader.runner.app().place.score("score-a").zoomed, zoomed);
        assert_eq!(half(&reader, "score-a"), (0, true));
    }
}

#[test]
fn a_last_page_left_at_its_bottom_half_by_an_earlier_version_is_shown_whole_and_turned_back() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.push(&[("score-a", "Prelude", 2)]);
    reader.store.insert(
        STATE.to_owned(),
        b"v1\nlast\tscore-a\nscore\tscore-a\t1\t1\t0\t0\n".to_vec(),
    );
    reader.start();
    reader.tap("open-score-a");
    reader.tap(screens::START);
    // It was left at its end, so it opens at its start.
    assert_eq!(half(&reader, "score-a"), (0, false));
    reader.runner.app_mut().place.score_mut("score-a").page = 1;
    reader
        .runner
        .app_mut()
        .place
        .score_mut("score-a")
        .bottom_half = true;
    reader.key(Key::Left);
    assert_eq!(half(&reader, "score-a"), (0, true));
}
