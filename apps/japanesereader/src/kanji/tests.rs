//! The kanji as a whole: a day's work, the tables and coming back.

use super::draw::part_action;
use super::*;
use crate::tests::{kanji, opened_on, pages, panels, shown, TODAY};
use crate::{Layer, Reader, Tab};
use kobo_gloss::show::all_drawn;
use kobo_sdk::{DisplayMetrics, CLARA_BW_METRICS};
use kobo_ui::TextScale;

/// The app on its Learn tab.
fn opened(metrics: DisplayMetrics, day: i64, learned: Option<Vec<u8>>) -> AppRunner<Reader> {
    let places = Some(b"tab\tlearn\n".to_vec());
    let runner = opened_on(metrics, day, places, learned);
    assert_eq!(runner.app().saved.tab, Tab::Learn);
    runner
}

fn place(runner: &AppRunner<Reader>, letter: char) -> usize {
    let place = runner.app().study.book.place(letter);
    place.expect("a kanji that is taught")
}

/// Goes through the day's work, knowing or forgetting everything once.
fn work(runner: &mut AppRunner<Reader>, knew: bool) -> usize {
    runner.action(action_id("study"));
    let mut questions = 0;
    let mut forgotten = Vec::new();
    while let Some((task, letter)) = runner.app().study.saved.queue.first().copied() {
        if task == Task::Meet {
            runner.action(action_id("met"));
            continue;
        }
        questions += 1;
        runner.action(action_id("show"));
        let forget = !knew && !forgotten.contains(&letter);
        if forget {
            forgotten.push(letter);
        }
        runner.action(action_id(if forget { "forgot" } else { "knew" }));
        assert!(questions < 200, "the work never ends");
    }
    questions
}

#[test]
fn the_first_day_shows_five_kanji_and_asks_each_once() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    assert_eq!(work(&mut runner, true), 5);
    let app = &runner.app().study;
    assert_eq!(app.saved.known.len(), 5);
    assert!(app
        .saved
        .known
        .values()
        .all(|memory| memory.due == TODAY + 1));
    assert!(!app.saved.studying);
    assert!(app.work().is_empty());
    assert_eq!(app.next_review(), Some(1));
}

#[test]
fn a_forgotten_kanji_is_asked_again_the_same_day_and_the_next() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    assert_eq!(work(&mut runner, false), 10);
    let saved = runner.app().study.saved.encode();
    let next = opened(CLARA_BW_METRICS, TODAY + 1, Some(saved));
    let reviews = next
        .app()
        .study
        .work()
        .iter()
        .filter(|(task, _)| *task == Task::Review)
        .count();
    assert_eq!(reviews, 5);
}

/// The same with everything known and nothing drawn, for many days at once.
fn work_unseen(study: &mut Study) -> usize {
    study.begin();
    let mut questions = 0;
    while let Some((task, _)) = study.saved.queue.first().copied() {
        if task == Task::Meet {
            study.act(action_id("met"));
            continue;
        }
        questions += 1;
        study.act(action_id("show"));
        study.act(action_id("knew"));
        assert!(questions < 200, "the work never ends");
    }
    questions
}

#[test]
fn two_months_of_knowing_everything_leave_a_day_that_can_be_done() {
    let mut study = Study::default();
    let mut most = 0;
    for day in 0..60 {
        study.fixed_day = Some(TODAY + day);
        study.turn_day();
        most = most.max(work_unseen(&mut study));
    }
    assert_eq!(study.saved.known.len(), 300);
    assert!(most <= 5 + MOST_REVIEWS, "{most}");
}

#[test]
fn work_that_is_broken_off_goes_on_where_it_was() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    runner.action(action_id("study"));
    for _ in 0..5 {
        runner.action(action_id("met"));
    }
    runner.action(action_id("show"));
    runner.action(action_id("knew"));
    let saved = runner.app().study.saved.encode();
    let again = opened(CLARA_BW_METRICS, TODAY, Some(saved.clone()));
    assert!(again.app().study.saved.studying);
    assert_eq!(again.app().study.saved.queue.len(), 4);
    // The next day it is planned afresh. The kanji answered is due, and the
    // four that were not are new again.
    let next = opened(CLARA_BW_METRICS, TODAY + 1, Some(saved));
    assert!(!next.app().study.saved.studying);
    assert_eq!(next.app().study.work().len(), 1 + 5 + 5);
}

#[test]
fn an_answer_cannot_be_given_before_it_is_shown() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    runner.action(action_id("study"));
    runner.action(action_id("knew"));
    assert_eq!(runner.app().study.saved.queue.len(), 10);
    for _ in 0..5 {
        runner.action(action_id("met"));
    }
    runner.action(action_id("knew"));
    runner.action(action_id("forgot"));
    runner.action(action_id("met"));
    assert_eq!(runner.app().study.saved.queue.len(), 5);
}

#[test]
fn a_part_leads_to_its_kanji_and_back_leads_out_again() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    let language = place(&runner, '語');
    runner.action(action_id("tab-kanji"));
    runner.action(action_id(&format!("kanji-{language}")));
    runner.action(part_action('言'));
    assert_eq!(kanji(&runner), Some('言'));
    runner.action(action_id(&format!("kanji-{language}")));
    assert_eq!(runner.app().trail.len(), 3);
    for left in [2, 1, 0] {
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().trail.len(), left);
    }
    assert_eq!(runner.app().saved.tab, Tab::Kanji);
}

#[test]
fn a_kanji_that_is_added_comes_first_among_the_new_ones_and_stays_after_a_break() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    let flower = place(&runner, '花');
    assert_eq!(runner.app().study.standing(flower), Standing::Untouched);
    runner.action(action_id(&format!("kanji-{flower}")));
    runner.action(action_id("learn"));
    let today = Standing::Chosen { today: true };
    assert_eq!(runner.app().study.standing(flower), today);
    pages(&mut runner, &CLARA_BW_METRICS, "a kanji that was added");
    let learned = runner.app().study.saved.encode();
    let mut again = opened(CLARA_BW_METRICS, TODAY, Some(learned));
    let new: Vec<usize> = again
        .app()
        .study
        .work()
        .iter()
        .filter(|(task, _)| *task == Task::Try)
        .map(|(_, at)| *at)
        .collect();
    assert_eq!(new.len(), 5, "it takes the place of one of the five");
    assert_eq!(new[0], flower);
    assert_eq!(work(&mut again, true), 5);
    assert_eq!(again.app().study.standing(flower), Standing::Begun(1));
    assert!(again.app().study.saved.chosen.is_empty());
}

#[test]
fn a_kanji_can_be_added_when_no_new_ones_are_asked_for_and_taken_back() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    runner.action(action_id("new-0"));
    assert!(runner.app().study.work().is_empty());
    let flower = place(&runner, '花');
    runner.app_mut().study.choose(flower);
    runner.app_mut().study.choose(flower);
    let both = [(Task::Meet, flower), (Task::Try, flower)];
    assert_eq!(runner.app().study.work(), both);
    runner.app_mut().study.leave(flower);
    assert!(runner.app().study.work().is_empty());
    assert_eq!(runner.app().study.standing(flower), Standing::Untouched);
}

#[test]
fn a_kanji_added_to_work_that_is_begun_is_asked_at_the_end_of_it() {
    let mut runner = opened(CLARA_BW_METRICS, TODAY, None);
    runner.action(action_id("study"));
    runner.action(action_id("met"));
    runner.action(ActionId::BACK);
    let flower = place(&runner, '花');
    runner.app_mut().study.choose(flower);
    let work = runner.app().study.work();
    assert_eq!(work.len(), 11);
    assert_eq!(work[9..], [(Task::Meet, flower), (Task::Try, flower)]);
    runner.app_mut().study.leave(flower);
    assert_eq!(runner.app().study.work().len(), 9);
}

#[test]
fn thirty_kanji_added_in_an_evening_come_ten_a_day() {
    let mut study = Study {
        fixed_day: Some(TODAY),
        ..Study::default()
    };
    study.turn_day();
    for at in 100..130 {
        study.choose(at);
    }
    assert_eq!(study.standing(100), Standing::Chosen { today: true });
    assert_eq!(study.standing(129), Standing::Chosen { today: false });
    for day in 0..3 {
        study.fixed_day = Some(TODAY + day);
        study.turn_day();
        work_unseen(&mut study);
        let known = usize::try_from(day + 1).expect("a small number") * 10;
        assert_eq!(study.saved.known.len(), known);
    }
    assert!(study.saved.chosen.is_empty());
}

#[test]
fn every_screen_is_drawn_whole_on_both_panels() {
    for panel in panels() {
        for text_scale in [TextScale::Smallest, TextScale::Default, TextScale::Huge] {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let mut runner = opened(metrics, TODAY, None);
            pages(&mut runner, &metrics, "the first screen");
            runner.action(action_id("tab-kanji"));
            assert!(pages(&mut runner, &metrics, "all kanji") > 5);
            runner.action(action_id("tab-parts"));
            assert!(pages(&mut runner, &metrics, "the parts") > 2);
            runner.action(action_id("tab-learn"));
            runner.action(action_id("sources"));
            pages(&mut runner, &metrics, "the sources");
            runner.action(ActionId::BACK);
            for letter in ['語', '一', '露', '口'] {
                let at = runner.app().study.book.place(letter);
                let Some(at) = at else { continue };
                runner.app_mut().put_over(Layer::Kanji(at));
                pages(&mut runner, &metrics, "a kanji");
                runner.action(ActionId::BACK);
            }
            runner.app_mut().put_over(Layer::Part('亠'));
            pages(&mut runner, &metrics, "a part");
            runner.action(ActionId::BACK);
            for meaning_first in [false, true] {
                runner.app_mut().study.saved.meaning_first = meaning_first;
                runner.action(action_id("study"));
                let screen = shown(&mut runner);
                assert!(all_drawn(&screen, &metrics), "a new kanji");
                for _ in 0..5 {
                    runner.action(action_id("met"));
                }
                let screen = shown(&mut runner);
                assert!(all_drawn(&screen, &metrics), "a question");
                runner.action(action_id("show"));
                pages(&mut runner, &metrics, "an answer");
                runner.action(ActionId::BACK);
                runner.app_mut().study.saved.queue.clear();
            }
        }
    }
}

#[test]
fn every_picture_of_a_table_is_short_enough_to_reverse_on_a_dark_page() {
    for metrics in panels() {
        let mut runner = opened(metrics, TODAY, None);
        for tab in ["tab-kanji", "tab-parts"] {
            runner.action(action_id(tab));
            for node in shown(&mut runner).nodes {
                if let Node::Picture { source, .. } = node {
                    let most = u32::try_from(metrics.height / 3).expect("a height");
                    assert!(source.1 <= most, "{tab}: {} over {most}", source.1);
                }
            }
        }
    }
}

#[test]
fn no_word_or_title_of_a_story_runs_over_its_neighbour() {
    let mut faces = crate::faces::Type::new().expect("the faces");
    let dictionary = crate::dictionary::Dictionary::default();
    let titles: Vec<&str> = crate::STORIES
        .iter()
        .map(|story| story.card().english)
        .collect();
    let book = Book::default();
    let mut words: Vec<(String, usize)> = book
        .kanji
        .iter()
        .flat_map(|kanji| crate::stories::met(kanji.letter, &dictionary))
        .map(|met| (met.written, met.story))
        // A shorter word has room to spare at every size.
        .filter(|(word, _)| word.chars().count() > 3)
        .collect();
    assert!(words.len() > 100);
    words.sort();
    words.dedup();
    for panel in panels() {
        let metrics = DisplayMetrics {
            text_scale: TextScale::Huge,
            ..panel
        };
        for (word, story) in &words {
            let alone = draw::met_line(word, "", "", &metrics, &mut faces);
            let title = draw::met_line("", titles[*story], "", &metrics, &mut faces);
            let (width, _) = alone.size();
            let width = usize::try_from(width).expect("a width");
            // The last row is the line under all of it.
            let inked = |sheet: &kobo_gloss::Sheet| -> Vec<usize> {
                let rows = sheet.grey.len() / width - 1;
                (0..width)
                    .filter(|x| (0..rows).any(|y| sheet.grey[y * width + x] < 128))
                    .collect()
            };
            let (word_ink, title_ink) = (inked(&alone), inked(&title));
            assert!(word_ink.last() < title_ink.first(), "{word}");
        }
    }
}
