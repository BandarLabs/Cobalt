use super::{at, boxed, heading, link, words};
use crate::flowing::flowing;
use crate::piece::{Piece, Rect, Role};
use crate::viewer::{document, Viewer};

/// What is made of a document whose words a browser gave in these boxes.
fn made(boxes: impl IntoIterator<Item = Piece>) -> String {
    let page = flowing(&boxed(boxes).role(Role::Page));
    crate::writer::write(&page, Rect::default()).html
}

/// A box with every line in it ended as the paper ended it.
fn set(lines: &[&str]) -> Piece {
    boxed(lines.iter().map(|line| words(&format!("{line}\r\n"))))
}

const FIRST: &str = "The kingfisher waits on a branch over the slowest part of the";
const SECOND: &str = "river, and dives when the light is behind it and the fish are";

#[test]
fn the_lines_of_a_paper_are_closed_up_into_a_paragraph() {
    let html = made([set(&[FIRST, SECOND, "near."])]);
    assert_eq!(html, format!("\n<p>{FIRST} {SECOND} near.</p>"));
}

#[test]
fn a_list_of_short_lines_keeps_them() {
    let html = made([set(&["Ada Heron", "River Station", "ada@example.org"])]);
    assert_eq!(
        html,
        "\n<p>Ada Heron<br>River Station<br>ada@example.org</p>"
    );
}

#[test]
fn the_words_of_a_drawing_are_not_a_line_each() {
    let html = made([set(&FIRST.split(' ').collect::<Vec<_>>())]);
    assert_eq!(html, format!("\n<p>{FIRST}</p>"));
}

#[test]
fn a_line_that_ends_early_and_ends_a_sentence_ends_a_paragraph() {
    let html = made([set(&[FIRST, SECOND, "near.", "Herons stand."])]);
    assert!(html.ends_with("near.</p>\n<p>Herons stand.</p>"), "{html}");
}

#[test]
fn a_sentence_over_two_pages_is_one_without_the_pages_number() {
    let html = made([set(&[FIRST]), set(&["12"]), set(&[SECOND, "near."])]);
    assert_eq!(html, format!("\n<p>{FIRST} {SECOND} near.</p>"));
    // A number that is not between two halves is somebody's own.
    let page = boxed([set(&["Herons seen."]), set(&["12"]), set(&["Terns seen."])]);
    assert_eq!(flowing(&page).children.len(), 3);
}

#[test]
fn a_sentence_goes_on_past_a_drawing_and_what_is_said_of_it() {
    let html = made([
        set(&[SECOND, FIRST]),
        set(&["Branch"]),
        set(&["Figure 2: Where a kingfisher waits."]),
        set(&["river from the first warm day of the year."]),
    ]);
    assert!(html.contains("part of the river from"), "{html}");
}

#[test]
fn each_reference_in_a_list_is_its_own() {
    let one = "[13] A. Heron. On standing still in cold water for a long time. In Birds of Rivers";
    let two = "[14] B. Tern. On diving from a height into water of a depth not known. In Birds";
    let page = flowing(&boxed([set(&[one]), set(&[two])]));
    assert_eq!(page.children.len(), 2);
}

#[test]
fn a_word_broken_at_the_end_of_a_line_is_mended_as_the_paper_has_it() {
    let begun = "Each of these birds is known by its call and by its feed-";
    let html = made([set(&[begun, "ing, and the well-", "known ones by both."])]);
    assert!(html.contains("its feeding, and"), "{html}");
    let kept = made([
        set(&["The bird is well-known here."]),
        set(&[begun, "ing and is one of the most well-", "known of them."]),
    ]);
    assert!(kept.contains("most well-known of"), "{kept}");
}

#[test]
fn the_lines_of_a_heading_are_one_and_a_sentence_in_large_type_is_none() {
    let html = made([
        heading(2, [words("How a kingfisher finds its place on the\r\n")]),
        heading(2, [words("slowest part of a river\r\n")]),
        heading(2, [words(&format!("{FIRST}\r\n"))]),
        heading(2, [words(&format!("{SECOND} near.\r\n"))]),
        set(&["3.2 Where It Waits"]),
    ]);
    let whole = "<h2>How a kingfisher finds its place on the slowest part of a river</h2>";
    assert!(html.contains(whole), "{html}");
    assert!(html.contains(&format!("<p>{FIRST} {SECOND}")), "{html}");
    assert!(html.contains("<h3>3.2 Where It Waits</h3>"), "{html}");
}

#[test]
fn the_archives_stamp_up_the_side_is_left_out() {
    let mut stamp = words("arXiv:1706.03762v7");
    stamp.frame = at(20.0, 100.0, 30.0, 400.0);
    let html = made([boxed([stamp]), set(&[FIRST, "river."])]);
    assert!(!html.contains("arXiv"), "{html}");
}

#[test]
fn a_link_in_a_line_stays_one() {
    let html = made([boxed([
        words(&format!("{FIRST}\r\n")),
        words("river, as "),
        link("https://example.org/heron", [words("Heron\r\n")]),
        words("says.\r\n"),
    ])]);
    assert!(
        html.contains("the river, as <a href=\"https://example.org/heron\">Heron</a> says."),
        "{html}"
    );
}

#[test]
fn a_viewers_own_buttons_and_small_pages_are_no_part_of_the_document() {
    let paper = boxed([set(&[FIRST, SECOND, "near."])]).role(Role::Page);
    let bar = boxed([
        words("heron.pdf"),
        Piece::new(Role::Field).named("pageSelector", ""),
    ]);
    let viewer = boxed([bar, boxed([paper.clone()])]).named("viewer", "");
    let page = boxed([boxed([viewer]).role(Role::Page)]).role(Role::Page);
    assert!(Viewer::in_page(&page).is_some());
    assert_eq!(document(&page), &paper);
    let inner = boxed([boxed([paper]).named("plugin", "")]).named("document-container", "");
    assert!(Viewer::in_page(&boxed([inner]).role(Role::Page)).is_some());
}
