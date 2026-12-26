use crate::learn::{self, Step};
use crate::page::{Item, Pager, View};
use crate::saved::{Own, Place, Saved};
use crate::script::{tail, Kind, Script};
use crate::theatre::Tap;
use crate::{foreign, hall, library, saved, Plays, Route, BUNDLED};
use kobo_sdk::prelude::*;
use kobo_sdk::{Chrome, DisplayMetrics, CLARA_BW_METRICS};
use kobo_ui::TextScale;
use std::collections::BTreeSet;

/// What the reader draws around a screen. A page of a play has no strip with
/// the clock over it, and every other screen does.
fn shell(screen: &Screen) -> Chrome {
    Chrome::for_screen(screen, false, Chrome::measuring(true).status)
}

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

fn sized(metrics: DisplayMetrics, text_scale: TextScale) -> DisplayMetrics {
    DisplayMetrics {
        text_scale,
        ..metrics
    }
}

fn bundled(id: &str) -> Script {
    let play = BUNDLED
        .iter()
        .find(|play| play.id == id)
        .expect("a bundled play");
    Script::parse(play.text).expect("a play that reads")
}

/// An app whose store has answered with `value`, measuring with the real
/// typeface for the panel.
fn opened(metrics: DisplayMetrics, value: Option<Vec<u8>>) -> AppRunner<Plays> {
    let mut runner = AppRunner::with_metrics(Plays::default(), metrics);
    runner.start();
    runner.store_result(StoreResult::Loaded {
        key: saved::KEY.to_owned(),
        value,
    });
    runner
}

fn fits(screen: &Screen, metrics: &DisplayMetrics, what: &str) {
    let scale = screen.text_scale.unwrap_or(metrics.text_scale);
    let metrics = sized(*metrics, scale);
    kobo_ui::with_text_scale(scale, || {
        kobo_ui::with_reading_scale(scale, || {
            let issues = screen.diagnostics(&metrics, &shell(screen)).issues;
            assert!(issues.is_empty(), "{what}: {issues:?}");
        });
    });
}

fn shown(runner: &mut AppRunner<Plays>) -> Screen {
    let mut context = runner.context();
    runner.app_mut().screen(&mut context)
}

/// Opens a play that is on the reader from its title page, and takes a part
/// in it, or none.
fn take(runner: &mut AppRunner<Plays>, id: &str, part: &str) {
    runner.action(action_id(&format!("bill-{id}")));
    assert_eq!(runner.app().route, Route::Bill, "{id}");
    let action = if part.is_empty() {
        action_id("read")
    } else {
        let wanted = Tap::Part(part.to_owned());
        let taps = &runner.app().taps;
        *taps
            .iter()
            .find(|(_, tap)| **tap == wanted)
            .map(|(action, _)| action)
            .expect("the part is on the title page")
    };
    runner.action(action);
    assert_eq!(runner.app().route, Route::Script, "{id}");
}

/// Letters and figures only, so that where lines break makes no difference.
fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[test]
fn every_bundled_play_has_its_parts_its_scenes_and_no_marks_left_open() {
    let expected = [
        ("hamlet", 20, "Hamlet"),
        ("dream", 9, "Lysander"),
        ("earnest", 3, "Jack"),
        ("windermere", 4, "Lady Windermere"),
        ("ghosts", 3, "Mrs. Alving"),
        ("hedda", 4, "Hedda"),
    ];
    for (id, scenes, largest) in expected {
        let script = bundled(id);
        assert_eq!(script.scenes.len(), scenes, "{id}");
        let cast = script.cast();
        assert_eq!(script.parts[usize::from(cast[0])].name, largest, "{id}");
        for piece in &script.pieces {
            let words = script.words(piece);
            assert_eq!(words.matches('_').count() % 2, 0, "{id}: {words}");
            assert_eq!(
                words.matches('[').count(),
                words.matches(']').count(),
                "{id}: {words}"
            );
            assert!(piece.kind == Kind::End || !words.trim().is_empty());
        }
    }
}

#[test]
fn the_list_of_plays_agrees_with_the_titles_inside_them() {
    for play in &BUNDLED {
        let script = Script::parse(play.text).expect("a play that reads");
        assert_eq!(script.title, play.title);
        let listed = library::find(play.id).expect("it is in the library");
        assert_eq!(listed.title, script.title);
        assert_eq!(listed.author, script.author);
        assert_eq!(listed.translator, script.translator);
        assert_eq!(listed.size, script.size(), "{}", play.id);
        for person in &listed.persons {
            let part = script.part_named(person.name).expect("a part of the play");
            let speeches = script.parts[usize::from(part)].speeches;
            assert_eq!(speeches, person.speeches as usize, "{}", person.name);
        }
    }
}

#[test]
fn a_line_said_by_two_people_belongs_to_both_of_them() {
    let script = bundled("hamlet");
    let one = script.part_named("Rosencrantz").expect("a part");
    let other = script.part_named("Guildenstern").expect("a part");
    let together = script
        .pieces
        .iter()
        .find(|piece| {
            script
                .voice_of(piece)
                .is_some_and(|voice| voice.name == "Rosencrantz and Guildenstern")
        })
        .expect("a line they share");
    assert!(script.is_said_by(together, Some(one)));
    assert!(script.is_said_by(together, Some(other)));
    assert!(!script.is_said_by(together, script.part_named("Hamlet")));
}

#[test]
fn an_act_and_its_first_scene_are_one_entry_in_the_list_of_scenes() {
    let script = bundled("hamlet");
    assert_eq!(script.scenes[0].label, "Act I, Scene I");
    // Some editions end the place with a full stop and some do not, and a list
    // of both looks careless.
    assert_eq!(
        script.scenes[0].place,
        "Elsinore. A platform before the Castle"
    );
    assert_eq!(script.scenes[1].label, "Act I, Scene II");
    let ghosts = bundled("ghosts");
    assert_eq!(ghosts.scenes[2].label, "Act III");
}

#[test]
fn turning_forward_through_a_play_shows_every_word_of_it_once() {
    let metrics = CLARA_BW_METRICS;
    let _runner = opened(metrics, None);
    for (id, scale) in [
        ("dream", TextScale::Default),
        ("windermere", TextScale::Largest),
    ] {
        let script = bundled(id);
        let mut whole = String::new();
        for piece in &script.pieces {
            if let Some(voice) = script.voice_of(piece).filter(|_| piece.opens) {
                whole.push_str(&voice.name.to_uppercase());
            }
            whole.push_str(script.words(piece));
        }
        whole.push_str("End of the play");
        let mut read = String::new();
        Pager::with(&script, None, View::Whole, sized(metrics, scale), |pager| {
            let mut from = 0;
            loop {
                let page = pager.page(from, None);
                for item in &page.items {
                    match item {
                        Item::Heading { text, .. } => read.push_str(text),
                        Item::Words(words) => read.push_str(&words.text),
                    }
                }
                let Some(next) = page.next else {
                    break;
                };
                assert!(next > from, "{id} stands still at {from}");
                from = next;
            }
        });
        assert_eq!(letters(&read), letters(&whole), "{id}");
    }
}

#[test]
fn a_page_of_a_play_fits_the_panel_at_every_size_and_with_a_part_marked() {
    for metrics in panels() {
        let mut runner = opened(metrics, None);
        take(&mut runner, "hamlet", "Hamlet");
        let size = runner.app().open.as_ref().expect("open").script.size();
        for scale in TextScale::STEPS {
            for view in [View::Whole, View::Mine] {
                for step in 0..8 {
                    let mut context = runner.context();
                    let app = runner.app_mut();
                    app.saved.scale = scale;
                    app.saved.place_mut("hamlet").view = view;
                    app.turn_to(&context, Some(size / 8 * step));
                    let screen = app.screen(&mut context);
                    fits(&screen, &metrics, &format!("{scale:?} {view:?} {step}"));
                }
            }
        }
    }
}

#[test]
fn going_back_a_page_leads_forward_again_to_the_same_place() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    take(&mut runner, "hamlet", "");
    let first = runner.app().at();
    for _ in 0..6 {
        runner.action(action_id("next"));
    }
    let here = runner.app().at();
    assert!(here > 0);
    runner.action(action_id("previous"));
    let before = runner.app().at();
    assert!(before < here);
    runner.action(action_id("next"));
    assert_eq!(runner.app().at(), here);
    for _ in 0..12 {
        runner.action(action_id("previous"));
    }
    assert_eq!(runner.app().at(), first);
}

#[test]
fn my_lines_and_cues_leaves_out_what_the_part_does_not_need() {
    let script = Script::parse(
        "= Act I\n@Ann\nOne.\n@Bob\nTwo.\n@Ann\nThree is a cue.\n> Enter Cat.\n@Cat\nFour.\n\
         > Exit.\n@Bob\nFive.\n= Act II\n@Ann\nSix.\n",
    )
    .expect("a script");
    let _runner = opened(CLARA_BW_METRICS, None);
    let page = Pager::with(
        &script,
        script.part_named("Cat"),
        View::Mine,
        CLARA_BW_METRICS,
        |pager| pager.page(0, None),
    );
    let words: Vec<String> = page
        .items
        .iter()
        .map(|item| match item {
            Item::Heading { text, .. } => text.clone(),
            Item::Words(words) => words.text.clone(),
        })
        .collect();
    assert_eq!(
        words,
        [
            "Act I",
            "ANN  Three is a cue.",
            "Enter Cat.",
            "CAT  Four.",
            "Exit.",
            "End of the play"
        ]
    );
}

#[test]
fn a_cue_is_the_end_of_the_words_before_and_starts_at_a_sentence() {
    assert_eq!(tail("Short enough.", 40), "Short enough.");
    let long = "The first of them is long gone. The second one stays with us here.";
    assert_eq!(tail(long, 45), "The second one stays with us here.");
    let verse = "But look, the morn in russet mantle clad\nWalks o’er the dew of yon high hill.";
    assert_eq!(tail(verse, 50), "Walks o’er the dew of yon high hill.");
    assert!(!tail(&"word ".repeat(50), 30).starts_with("ord"));
}

#[test]
fn the_steps_of_a_part_hold_every_word_it_says() {
    for (id, name) in [("hamlet", "Hamlet"), ("ghosts", "Manders")] {
        let script = bundled(id);
        let part = script.part_named(name).expect("a part");
        let steps = learn::steps(&script, part, 0..script.pieces.len());
        let mut learned = String::new();
        for step in &steps {
            let piece = &script.pieces[step.piece];
            let from = (step.start - piece.start) as usize;
            let to = (step.end - piece.start) as usize;
            let words = &script.words(piece)[from..to];
            assert!(words.chars().count() < 700, "{words}");
            learned.push_str(words);
        }
        let mut said = String::new();
        for piece in &script.pieces {
            if script.is_said_by(piece, Some(part)) {
                said.push_str(script.words(piece));
            }
        }
        assert_eq!(letters(&learned), letters(&said), "{id}");
    }
}

#[test]
fn a_long_speech_is_cued_by_its_own_last_words() {
    let script = bundled("hamlet");
    let part = script.part_named("Hamlet").expect("Hamlet");
    let steps = learn::steps(&script, part, 0..script.pieces.len());
    let start = steps
        .iter()
        .position(|step| {
            let piece = &script.pieces[step.piece];
            script.words(piece).starts_with("To be, or not to be")
        })
        .expect("the speech everybody knows");
    let first = learn::cue(&script, &steps[start], 160);
    assert!(!first.name.is_empty() || !first.direction.is_empty());
    let second = learn::cue(&script, &steps[start + 1], 160);
    assert!(second.name.is_empty());
    assert!(!second.words.is_empty());
}

#[test]
fn a_line_marked_to_go_over_again_is_there_after_the_app_is_opened_again() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    take(&mut runner, "ghosts", "Manders");
    runner.action(action_id("learn"));
    assert_eq!(runner.app().route, Route::Learn);
    let first = runner.app().step().expect("a line");
    runner.action(action_id("show"));
    runner.action(action_id("again"));
    let second = runner.app().step().expect("another line");
    assert_ne!(first, second);
    runner.action(action_id("show"));
    runner.action(action_id("knew"));
    let third = runner.app().step().expect("a third line");
    let kept = runner.app().saved.encode();

    let runner = opened(CLARA_BW_METRICS, Some(kept));
    assert_eq!(runner.app().route, Route::Learn);
    assert_eq!(runner.app().step(), Some(third));
    let place = runner.app().saved.place("ghosts").expect("a place");
    assert_eq!(place.again, BTreeSet::from([first.start]));
}

#[test]
fn going_over_the_marked_lines_ends_when_every_one_was_known() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    take(&mut runner, "earnest", "Lane");
    runner.action(action_id("learn"));
    while runner.app().step().is_some() {
        runner.action(action_id("show"));
        runner.action(action_id("again"));
    }
    let marked = runner.app().saved.place("earnest").expect("a place");
    let count = marked.again.len();
    assert!(count > 0);
    let screen = shown(&mut runner);
    fits(&screen, &CLARA_BW_METRICS, "the end of a scene");
    runner.action(action_id("marked"));
    for _ in 0..count {
        runner.action(action_id("show"));
        runner.action(action_id("knew"));
    }
    assert!(runner.app().step().is_none());
    let place = runner.app().saved.place("earnest").expect("a place");
    assert!(place.again.is_empty());
}

#[test]
fn every_line_being_learned_fits_the_panel_covered_and_shown() {
    for metrics in panels() {
        let mut runner = opened(metrics, None);
        take(&mut runner, "hamlet", "Hamlet");
        for scale in [TextScale::Default, TextScale::Largest] {
            runner.app_mut().saved.scale = scale;
            runner.action(action_id("learn"));
            for round in 0..25 {
                let covered = shown(&mut runner);
                fits(&covered, &metrics, &format!("{scale:?} covered {round}"));
                runner.action(action_id("letters"));
                let letters = shown(&mut runner);
                fits(&letters, &metrics, &format!("{scale:?} letters {round}"));
                runner.action(action_id("show"));
                let line = shown(&mut runner);
                fits(&line, &metrics, &format!("{scale:?} shown {round}"));
                runner.action(action_id("again"));
                if runner.app().step().is_none() {
                    runner.action(action_id("scene-next"));
                }
            }
            runner.action(ActionId::BACK);
        }
    }
}

/// Every drawn page, on each panel and at the ends of the text sizes, has its
/// words on the paper and none of them over another.
#[test]
fn nothing_on_a_drawn_page_runs_off_it_or_over_something_else() {
    let [large, small] = panels();
    let mut found = Vec::new();
    for (panel, scale) in [
        (large, TextScale::Smallest),
        (large, TextScale::Default),
        (large, TextScale::Largest),
        (small, TextScale::Default),
        (small, TextScale::Largest),
    ] {
        let metrics = sized(panel, scale);
        let mut look = |runner: &mut AppRunner<Plays>, name: &str| {
            let _ = shown(runner);
            let faults = std::mem::take(&mut runner.app_mut().press.faults);
            for fault in faults {
                let at = (metrics.width, scale);
                found.push(format!("{name} at {at:?}: {fault}"));
            }
        };
        let mut runner = opened(metrics, None);
        look(&mut runner, "the front");
        for list in [
            "company", "authors", "comedies", "mine", "duets", "speeches",
        ] {
            runner.action(action_id(list));
            for page in 0..3 {
                look(&mut runner, &format!("{list}, page {page}"));
                runner.action(action_id("list-next"));
            }
            for name in ["found-0", "found-9"] {
                if matches!(list, "duets" | "speeches") {
                    runner.action(action_id(name));
                    look(&mut runner, &format!("{list} {name}"));
                    runner.action(ActionId::BACK);
                }
            }
            runner.action(ActionId::BACK);
        }
        if scale != TextScale::Largest {
            continue;
        }
        // Every title there is, with the persons under it.
        for play in crate::library::all() {
            runner.app_mut().subject = play.id.to_owned();
            runner.app_mut().route = Route::Bill;
            look(&mut runner, play.id);
        }
    }
    assert!(found.is_empty(), "{}:\n{}", found.len(), found.join("\n"));
}

#[test]
fn the_lists_and_the_menu_fit_the_panel_at_every_size() {
    let [large, small] = panels();
    // One typeface is loaded for the whole run, at the first panel's density,
    // so on the small panel ordinary type already comes out a good deal
    // larger than life.
    for (panel, scales) in [
        (
            large,
            [TextScale::Smallest, TextScale::Default, TextScale::Largest],
        ),
        (
            small,
            [TextScale::Smallest, TextScale::Smaller, TextScale::Default],
        ),
    ] {
        for scale in scales {
            let metrics = sized(panel, scale);
            let mut runner = opened(metrics, None);
            for (name, action) in [
                ("the plays", None),
                ("how to add one", Some("add")),
                ("the plays again", Some("back")),
                ("a title page", Some("bill-hamlet")),
                ("the script", Some("read")),
                ("the menu", Some("menu")),
                ("the scenes", Some("scenes")),
            ] {
                match action {
                    Some("back") => drop(runner.action(ActionId::BACK)),
                    Some(action) => drop(runner.action(action_id(action))),
                    None => {}
                }
                let screen = shown(&mut runner);
                fits(&screen, &metrics, &format!("{name} at {scale:?}"));
            }
        }
    }
}

#[test]
fn reopening_the_app_returns_to_the_page_that_was_open() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    take(&mut runner, "dream", "");
    runner.action(action_id("next"));
    runner.action(action_id("next"));
    let at = runner.app().at();
    let kept = runner.app().saved.encode();
    let runner = opened(CLARA_BW_METRICS, Some(kept));
    assert_eq!(runner.app().route, Route::Script);
    assert_eq!(runner.app().at(), at);
}

#[test]
fn what_is_saved_reads_back_the_same() {
    let saved = Saved {
        scale: TextScale::Large,
        open: Some("hamlet".to_owned()),
        places: vec![Place {
            id: "hamlet".to_owned(),
            size: 900,
            at: 120,
            view: View::Mine,
            part: "First Clown".to_owned(),
            learning: Some(120),
            again: BTreeSet::from([7, 120]),
            range: Some((100, 300)),
        }],
        last: Some("ghosts".to_owned()),
        kept: vec!["pygmalion".to_owned(), "seagull".to_owned()],
        company: hall::Company {
            men: 3,
            women: 1,
            span: hall::Span(2),
            kind: 1,
        },
        shelf: vec![Own {
            id: "a".repeat(64),
            source: "b".repeat(64),
            title: "A tab\tin the title".to_owned(),
            author: String::new(),
        }],
    };
    let read = Saved::decode(&saved.encode());
    assert_eq!(read.places, saved.places);
    assert_eq!(read.open, saved.open);
    assert_eq!(read.scale, saved.scale);
    assert_eq!(read.last, saved.last);
    assert_eq!(read.kept, saved.kept);
    assert_eq!(read.company, saved.company);
    assert_eq!(read.shelf[0].title, "A tab in the title");
}

#[test]
fn places_from_an_earlier_version_and_damaged_ones_read_as_far_as_they_go() {
    let short = Saved::decode(b"plays\t0\nopen\tghosts\nplace\tghosts\t100\t40\n");
    let place = short.place("ghosts").expect("a place");
    assert_eq!((place.at, place.view), (40, View::Whole));
    assert!(place.part.is_empty() && place.again.is_empty());
    let odd = Saved::decode(b"plays\t9\nfuture\tthing\nplace\n\xff\xfe\tplace\nsize\tbig\n");
    assert!(odd.places.is_empty());
    assert_eq!(odd.scale, TextScale::Default);
}

#[test]
fn a_new_edition_of_a_play_keeps_the_place_and_drops_the_marked_lines() {
    let mut place = Place {
        id: "ghosts".to_owned(),
        size: 1000,
        at: 500,
        again: BTreeSet::from([10]),
        learning: Some(500),
        ..Place::default()
    };
    place.fit(2000);
    assert_eq!((place.at, place.size), (1000, 2000));
    assert!(place.again.is_empty() && place.learning.is_none());
}

#[test]
fn a_store_that_cannot_be_read_is_never_written_over() {
    let mut runner = AppRunner::with_metrics(Plays::default(), CLARA_BW_METRICS);
    runner.start();
    runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    runner.action(action_id("bill-hamlet"));
    let commands = runner.action(action_id("read"));
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
    assert_eq!(runner.app().route, Route::Script);
}

fn voices(script: &Script) -> Vec<(&str, usize)> {
    script
        .parts
        .iter()
        .map(|part| (part.name.as_str(), part.speeches))
        .collect()
}

#[test]
fn a_script_with_names_on_lines_of_their_own_is_read() {
    let text = "ACT I\n\nSCENE I. A kitchen.\n\nANN.\nIs it done?\n\n\
                FIRST COOK.\nNot yet, and it will not be done\nbefore the hour.\n\n\
                [Exit Ann.]\n\nANN.\nTell me when.\n\nFIRST COOK.\nI shall.\n";
    let script = Script::parse(foreign::adopt("Kitchen", text).expect("a script")).expect("parts");
    assert_eq!(script.title, "Kitchen");
    assert_eq!(voices(&script), [("Ann", 2), ("First Cook", 2)]);
    assert_eq!(script.scenes[0].label, "Act I, Scene I");
    assert_eq!(script.scenes[0].place, "A kitchen");
    let spoken = script
        .pieces
        .iter()
        .filter(|piece| piece.kind == Kind::Speech)
        .nth(1)
        .expect("the cook");
    assert_eq!(
        script.words(spoken),
        "Not yet, and it will not be done before the hour."
    );
}

#[test]
fn a_script_with_names_in_front_of_the_words_is_read() {
    let capitals = "MRS. HALE. Come in.\n\nTOM. Thank you.\n\nMRS. HALE. Sit down.\n\nTOM. Here?\n";
    let script = Script::parse(foreign::adopt("Tea", capitals).expect("a script")).expect("parts");
    assert_eq!(voices(&script), [("Mrs. Hale", 2), ("Tom", 2)]);
    let colon = "Ann: One thing.\nBob: What?\nAnn: Never mind.\nBob: Very well.\nNote: once.\n";
    let script = Script::parse(foreign::adopt("Two", colon).expect("a script")).expect("parts");
    assert_eq!(voices(&script), [("Ann", 2), ("Bob", 2)]);
}

#[test]
fn a_fountain_script_is_read_with_its_title_page_and_its_action() {
    let text = "Title: The Long Way\nAuthor: A. Writer\n\nINT. HALL - NIGHT\n\n\
                A door opens.\n\nANN\nWho is it?\n\nBOB (CONT'D)\nOnly me.\n\n\
                He sits.\n\nANN\nOh.\n\nBOB\nYes.\n";
    let script = Script::parse(foreign::adopt("file", text).expect("a script")).expect("parts");
    assert_eq!(script.title, "The Long Way");
    assert_eq!(script.author, "A. Writer");
    assert_eq!(voices(&script), [("Ann", 2), ("Bob", 2)]);
    assert!(script
        .pieces
        .iter()
        .any(|piece| piece.kind == Kind::Direction && script.words(piece) == "He sits."));
    assert_eq!(script.scenes[0].label, "INT. HALL - NIGHT");
}

#[test]
fn a_file_with_nobody_speaking_in_it_is_refused_with_a_reason() {
    let prose = "It was a dark night.\nNothing moved.\n\nIn the morning it had snowed.\n";
    let refused = foreign::adopt("Novel", prose).expect_err("no parts");
    assert!(refused.contains("begin with its speaker"));
    assert!(foreign::adopt("Empty", "").is_err());
    assert!(Script::parse("= Act I\n> Nobody comes.\n").is_err());
}

#[test]
fn stretches_of_a_speech_are_cut_at_lines_and_at_sentences() {
    let verse = "One line\nTwo lines\nThree lines\nFour lines\nFive lines\nSix lines\nSeven";
    let cut: Vec<&str> = learn::stretches(verse)
        .into_iter()
        .map(|range| &verse[range])
        .collect();
    assert_eq!(cut.len(), 2);
    assert!(cut[0].ends_with("Four lines"));
    let sentence = "This is a sentence of about fifty characters, or so. ";
    let prose = sentence.repeat(12);
    for range in learn::stretches(&prose) {
        assert!(prose[range].ends_with('.'));
    }
    let unbroken = "é".repeat(900);
    let total: usize = learn::stretches(&unbroken)
        .iter()
        .map(ExactSizeIterator::len)
        .sum();
    assert_eq!(total, unbroken.len());
}

#[test]
fn a_step_is_the_same_step_whatever_the_size_of_the_type() {
    let script = bundled("hedda");
    let part = script.part_named("Hedda").expect("Hedda");
    let steps: Vec<Step> = learn::steps(&script, part, 0..script.pieces.len());
    let marked = BTreeSet::from([steps[3].start, steps[90].start]);
    assert_eq!(learn::marked(&script, part, &marked), [steps[3], steps[90]]);
}
