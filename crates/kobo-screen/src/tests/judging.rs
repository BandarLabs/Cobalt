use super::{at, boxed, heading, link, words, written, SENTENCE};
use crate::glance::{is_text, Glance};
use crate::judge::{self, is_front, Reading};
use crate::piece::{Piece, Role};
use crate::stirring::Stirring;
use crate::viewer::Viewer;
use crate::writer::Written;

fn page(stretch: usize, lead: usize, letters: usize, controls: usize) -> Written {
    Written {
        letters,
        stretch,
        lead,
        controls,
        ..Written::default()
    }
}

fn read(page: &Written) -> Reading {
    judge::read(page, None, false)
}

#[test]
fn an_article_is_read_and_a_mailbox_is_not() {
    assert_eq!(read(&page(6000, 0, 9000, 0)), Reading::Yes);
    assert_eq!(read(&page(90, 0, 7000, 60)), Reading::No);
}

#[test]
fn a_shop_with_a_long_footnote_is_not_taken_for_a_story() {
    assert_eq!(read(&page(2000, 6000, 10_000, 0)), Reading::Unsure);
}

#[test]
fn a_page_behind_a_film_is_being_watched() {
    let mut watched = page(6000, 0, 9000, 0);
    watched.film = 0.6;
    assert_eq!(read(&watched), Reading::No);
}

#[test]
fn a_front_page_is_read_only_when_its_sentences_are_in_view() {
    let page = page(3000, 0, 5000, 0);
    let slogan = Glance {
        pictures: 0.3,
        ..Glance::default()
    };
    let journal = Glance {
        prose: 0.25,
        ..Glance::default()
    };
    assert_eq!(judge::read(&page, Some(&slogan), true), Reading::Unsure);
    assert_eq!(judge::read(&page, Some(&slogan), false), Reading::Yes);
    assert_eq!(judge::read(&page, Some(&journal), true), Reading::Yes);
    assert!(is_front("https://example.org/") && is_front("https://example.org?a=1"));
    assert!(!is_front("https://example.org/notes/1"));
    assert!(!is_front(""));
}

#[test]
fn a_short_article_that_fills_the_view_is_read() {
    let page = page(600, 500, 3000, 15);
    let shows = |prose: f64, controls: usize, paragraphs: usize| Glance {
        prose,
        controls,
        paragraphs,
        pictures: 0.0,
    };
    let look = |shows: Glance, front: bool| judge::read(&page, Some(&shows), front);
    assert_eq!(look(shows(0.22, 15, 0), false), Reading::Yes);
    assert_eq!(look(shows(0.08, 15, 0), false), Reading::Unsure);
    assert_eq!(look(shows(0.08, 4, 3), false), Reading::Yes);
    assert_eq!(look(shows(0.08, 4, 3), true), Reading::Unsure);
}

#[test]
fn a_browsers_pdf_viewer_is_known_whatever_the_address_says() {
    let field = |id: &str, value: &str| Piece {
        value: value.to_owned(),
        ..Piece::new(Role::Field).named(id, "")
    };
    let mut inside = boxed([boxed([field("pageSelector", "3")])]).role(Role::Page);
    inside.address = "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html".to_owned();
    let chrome = boxed([boxed([inside])]).role(Role::Page);
    assert_eq!(Viewer::in_page(&chrome), Some(Viewer { page: Some(2) }));
    let bar = boxed([field("pageSelector", "7")]).named("toolbar", "");
    let unnamed = boxed([boxed([bar]).named("viewer", "")]).role(Role::Page);
    assert_eq!(Viewer::in_page(&unnamed), Some(Viewer { page: Some(6) }));
    assert_eq!(Viewer::in_page(&boxed([words(SENTENCE)])), None);
    let container = Piece::new(Role::Group).named("viewerContainer", "");
    let firefox = boxed([boxed([field("pageNumber", "1"), container]).named("outerContainer", "")]);
    assert_eq!(Viewer::in_page(&firefox), Some(Viewer { page: Some(0) }));
}

#[test]
fn a_timetable_of_labels_is_not_taken_for_sentences_in_view() {
    let view = at(0.0, 0.0, 600.0, 400.0);
    let labels = (0..30).map(|hall| {
        words(&format!("Hall {hall}")).framed(0.0, f64::from(hall) * 13.0, 100.0, 20.0)
    });
    let table = boxed(labels).framed(0.0, 0.0, 600.0, 400.0);
    let prose = |piece: Piece| Glance::of(&boxed([piece]).role(Role::Page), view).prose;
    assert!(prose(table) < f64::EPSILON);
    let story = boxed([words(SENTENCE)]).framed(0.0, 0.0, 600.0, 100.0);
    assert!((prose(story) - 0.25).abs() < f64::EPSILON);
}

#[test]
fn a_click_on_the_pages_words_is_told_from_one_on_a_button() {
    let story = boxed([words(SENTENCE).framed(0.0, 100.0, 400.0, 20.0)]);
    let press = words("Something to press and nothing to read").framed(0.0, 200.0, 100.0, 20.0);
    let button = boxed([press])
        .role(Role::Button)
        .framed(0.0, 200.0, 100.0, 20.0);
    let away = link(
        "https://example.org/a",
        [words("A headline that leads somewhere else")],
    );
    let page = boxed([story, button, away]);
    assert!(is_text(50.0, 110.0, &page));
    assert!(!is_text(50.0, 210.0, &page));
    assert!(!is_text(50.0, 10.0, &page));
}

#[test]
fn a_sentence_under_each_of_thirty_headlines_is_no_stretch() {
    let front = |is_linked: bool| {
        written(boxed((0..30).flat_map(|_| {
            let name = words("Harbour");
            let name = if is_linked {
                link("https://example.org/a", [name])
            } else {
                name
            };
            [heading(2, [name]), boxed([words(SENTENCE)])]
        })))
    };
    assert!(front(true).prose > 2000);
    assert!(front(true).stretch < 100);
    assert!(front(false).stretch > 1500);
}

#[test]
fn verses_are_read_though_no_line_of_them_is_long() {
    let line = "Two roads diverged in a yellow wood,";
    let poem = written(boxed((0..20).map(|_| boxed([words(line)]))));
    assert_eq!(read(&poem), Reading::Yes);
    let entry = |_| boxed([link("https://example.org/a", [words(line)])]);
    assert_eq!(written(boxed((0..20).map(entry))).stretch, 0);
}

/// When a page is read over `seconds`, looked at every 0.4 of one as the
/// watcher does, with something in it changing at `changes`.
fn reads(steps: u32, changes: &[f64]) -> Vec<f64> {
    let mut stirring = Stirring::default();
    let mut read = 0.0;
    let mut ahead = changes.iter().peekable();
    let mut reads = Vec::new();
    for step in 1..=steps {
        let now = f64::from(step) * 0.4;
        while let Some(next) = ahead.next_if(|next| **next <= now) {
            stirring.heard(*next);
        }
        if stirring.is_time(now, read, 0.0) {
            reads.push(now);
            read = now;
        }
    }
    reads
}

#[test]
fn a_page_being_typed_in_is_read_once_the_typing_stops() {
    let typing: Vec<f64> = (0..25).map(|key| 0.1 + f64::from(key) * 0.12).collect();
    let reads = reads(50, &typing);
    assert_eq!(reads.len(), 1);
    assert!(reads[0] > 4.4 && reads[0] < 5.0);
}

#[test]
fn a_page_that_never_stops_changing_is_read_less_and_less_often() {
    let clock: Vec<f64> = (0..600).map(|second| f64::from(second) + 0.5).collect();
    let reads = reads(1500, &clock);
    assert!(reads.len() < 16);
    assert!(reads[0] < 7.0);
    assert!(reads[reads.len() - 1] - reads[reads.len() - 2] > 55.0);
}

#[test]
fn a_page_nothing_changes_in_is_not_read_again() {
    assert!(reads(150, &[]).is_empty());
}
