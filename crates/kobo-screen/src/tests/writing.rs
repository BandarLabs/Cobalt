use super::{at, boxed, heading, html, link, picture, words, written, SENTENCE};
use crate::adverts;
use crate::piece::{joined, Flow, Kind, Piece, Role};
use crate::styled::{self, Run};
use crate::writer::{self, escaped, Written};

#[test]
fn a_link_in_a_sentence_stays_in_the_sentence() {
    let fish = link("https://example.org/a", [words("a fish")]);
    let page = written(boxed([boxed([words("It eats "), fish, words(" a day.")])]));
    assert_eq!(
        page.html,
        "\n<p>It eats <a href=\"https://example.org/a\">a fish</a> a day.</p>"
    );
    assert_eq!(page.linked, 6);
}

#[test]
fn two_captions_on_two_lines_are_not_run_together() {
    let below = words("England").framed(0.0, 24.0, 100.0, 20.0);
    assert!(html([boxed([words("Male"), below])]).contains("Male England"));
}

/// An essay whose paragraphs are only lines with an empty one between them.
#[test]
fn an_empty_line_between_two_runs_of_words_parts_them() {
    let set = |text: &str, y: f64, height: f64| words(text).framed(20.0, y, 430.0, height);
    let page = |pieces: Vec<Piece>| html([boxed(pieces).framed(20.0, 0.0, 435.0, 900.0)]);
    let one = || set(&format!("{SENTENCE} {SENTENCE}"), 0.0, 47.0);
    let parted = page(vec![one(), set(SENTENCE, 62.0, 32.0)]);
    assert!(parted.contains("caught. <br><br>The kingfisher"));
    // Lines set well apart, and one paragraph going on in another colour.
    assert!(!page(vec![one(), set(SENTENCE, 56.0, 32.0)]).contains("<br><br>"));
    assert!(!page(vec![one(), set("near the sea.", 47.0, 16.0)]).contains("<br><br>"));
    // Further down nothing has a height, and the words themselves tell.
    let below = || set(SENTENCE, 900.0, 0.0);
    let after = page(vec![one(), set(SENTENCE, 62.0, 32.0), below(), below()]);
    assert_eq!(after.matches("<br><br>").count(), 3);
    let mate = words("and its mate").framed(20.0, 900.0, 80.0, 0.0);
    assert!(page(vec![one(), below(), mate]).contains("caught. and its mate"));
}

#[test]
fn the_marks_a_thread_is_worked_with_are_not_a_paragraph() {
    let page = |text: &str| html([boxed([words(text)])]);
    assert!(!page("|  [\u{2013}]").contains("<p>"));
    assert!(!page("\u{25b2}\u{25bc}").contains("<p>"));
    assert!(page("* * *").contains("<p>"));
    assert!(page("[1]").contains("<p>"));
}

#[test]
fn the_row_under_a_picture_in_a_box_of_facts_is_its_caption() {
    let row = |cells: Vec<Piece>| {
        boxed(cells.into_iter().map(|cell| boxed([cell]).role(Role::Cell))).role(Role::Row)
    };
    let bird = picture("https://example.org/bird.jpg", at(0.0, 0.0, 250.0, 250.0));
    let facts = boxed([
        row(vec![bird]),
        row(vec![words("Male, England")]),
        row(vec![words("Order"), words("Coraciiformes")]),
    ])
    .role(Role::Table);
    let page = html([facts]);
    assert!(page.contains("<figcaption>Male, England</figcaption></figure>"));
    assert_eq!(page.matches("Male, England").count(), 1);
    assert!(page.contains("Coraciiformes"));
}

#[test]
fn words_out_of_sight_on_two_lines_are_not_run_together() {
    let hidden = |text: &str, x: f64, width: f64| words(text).framed(x, 1920.0, width, 0.0);
    let page = |pieces: [Piece; 2]| html([boxed(pieces)]);
    let name = || hidden("Ronan Browne", 60.0, 115.0);
    assert!(page([name(), hidden("journalist", 60.0, 80.0)]).contains("Browne journalist"));
    assert!(page([name(), hidden("journalist", 40.0, 80.0)]).contains("Browne journalist"));
    assert!(page([name(), hidden("s", 175.0, 8.0)]).contains("Brownes"));
    // A paragraph over several lines, and a link that ends its last word.
    let long = hidden(&format!("{} sea", SENTENCE.repeat(4)), 60.0, 600.0);
    assert!(page([long, hidden("bird", 240.0, 30.0)]).contains("seabird"));
}

#[test]
fn marks_that_mean_something_in_a_page_are_written_as_themselves() {
    assert_eq!(
        escaped("plain \u{7fe0} \u{2019}s"),
        "plain \u{7fe0} \u{2019}s"
    );
    assert_eq!(
        escaped("a < b && \"c\" > d"),
        "a &lt; b &amp;&amp; &quot;c&quot; &gt; d"
    );
    assert_eq!(escaped("\u{feff}one\u{200b}two\u{fffc}"), "onetwo");
    assert_eq!(escaped(""), "");
}

#[test]
fn scripts_without_spaces_are_given_none() {
    let below = words("\u{6c34}\u{8fba}").framed(0.0, 24.0, 100.0, 20.0);
    let page = html([boxed([words("\u{7fe0}\u{9ce5}"), below])]);
    assert!(page.contains("\u{7fe0}\u{9ce5}\u{6c34}\u{8fba}"));
}

#[test]
fn a_line_ended_on_purpose_ends_there_and_a_wrapped_one_does_not() {
    let page = |first: &str, width: f64, second: &str| {
        let lines = [
            words(first).framed(0.0, 0.0, width, 20.0),
            words(second).framed(0.0, 24.0, 50.0, 20.0),
        ];
        html([boxed(lines).framed(0.0, 0.0, 250.0, 48.0)])
    };
    assert!(page("Male", 30.0, "England").contains("Male <br>England"));
    assert!(!page("The kingfisher sits by the ", 230.0, "water").contains("<br>"));
}

#[test]
fn a_line_the_page_itself_ended_is_ended_wherever_the_next_was_drawn() {
    let page = |pieces: &[&str]| html([boxed(pieces.iter().map(|text| words(text)))]);
    assert_eq!(page(&["Male", "\n", "England"]), "\n<p>Male<br>England</p>");
    assert_eq!(page(&["Male\nEngland\n"]), "\n<p>Male<br>England</p>");
    assert_eq!(
        page(&["\nMale", "\n \n", "England"]),
        "\n<p>Male<br><br>England</p>"
    );
}

#[test]
fn a_box_the_page_puts_in_the_line_is_in_it_and_one_it_does_not_is_not() {
    let page = |flow| {
        let inside = Piece {
            flow,
            ..boxed([words("Alcedo").framed(0.0, 0.0, 60.0, 20.0)])
        };
        html([boxed([
            inside,
            words("atthis").framed(300.0, 80.0, 60.0, 20.0),
        ])])
    };
    assert_eq!(page(Flow::InLine), "\n<p>Alcedo atthis</p>");
    assert_eq!(page(Flow::Alone), "\n<p>Alcedo</p>\n<p>atthis</p>");
}

#[test]
fn a_caption_the_page_says_is_one_may_be_wider_than_its_picture() {
    let page = |kind| {
        let caption = boxed([words("The last boat").framed(40.0, 130.0, 90.0, 20.0)])
            .kind(kind)
            .framed(40.0, 130.0, 620.0, 20.0);
        let boat = picture("https://example.org/boat.png", at(40.0, 0.0, 300.0, 126.0));
        html([boxed([boat, caption]).kind(Kind::Figure)])
    };
    assert!(page(Kind::Caption).contains("<figcaption>The last boat</figcaption>"));
    assert!(!page(Kind::Plain).contains("<figcaption>"));
}

/// Where each of these begins in a page, in their order.
fn places(page: &str, wanted: &[&str]) -> Vec<usize> {
    wanted
        .iter()
        .map(|words| {
            page.find(words)
                .unwrap_or_else(|| panic!("{words} in {page}"))
        })
        .collect()
}

#[test]
fn a_box_beside_the_opening_waits_until_the_opening_has_been_read() {
    let facts = boxed([
        words("Order").framed(420.0, 0.0, 100.0, 20.0),
        words("Coraciiformes").framed(420.0, 300.0, 100.0, 20.0),
    ])
    .framed(420.0, 0.0, 200.0, 400.0);
    let first = boxed([words(SENTENCE).framed(0.0, 0.0, 400.0, 20.0)]);
    let second = boxed([words(&format!("It nests. {SENTENCE}")).framed(0.0, 60.0, 400.0, 20.0)]);
    let next = heading(2, [words("Taxonomy").framed(0.0, 120.0, 100.0, 20.0)]);
    let page = html([boxed([facts, first, second, next]).framed(0.0, 0.0, 640.0, 900.0)]);
    let wanted = [
        "The kingfisher sits",
        "It nests",
        "Coraciiformes",
        "Taxonomy",
    ];
    assert!(places(&page, &wanted).is_sorted());
}

#[test]
fn a_box_above_the_opening_stays_above_it() {
    let note = boxed([words("For other uses, see below.")]).framed(0.0, 0.0, 300.0, 100.0);
    let page = html([
        note,
        boxed([words(SENTENCE).framed(0.0, 120.0, 400.0, 20.0)]),
    ]);
    assert!(places(&page, &["For other uses", "The kingfisher"]).is_sorted());
}

#[test]
fn a_word_split_by_a_style_is_not_given_a_space() {
    let bold = boxed([words("un").framed(0.0, 0.0, 10.0, 20.0)]).kind(Kind::Strong);
    let rest = words("happy").framed(10.0, 0.0, 100.0, 20.0);
    assert!(html([boxed([bold, rest])]).contains("<strong>un</strong>happy"));
}

#[test]
fn a_word_in_a_box_of_its_own_stays_in_its_line() {
    let italic = |x: f64, height: f64| {
        let word = words("Alcedo atthis").framed(x, 0.0, 80.0, height);
        let frame = word.frame;
        Piece {
            frame,
            ..boxed([word]).named("mw8w", "")
        }
    };
    let caption = |height: f64| {
        html([boxed([
            words("Eggs of ").framed(0.0, 0.0, 50.0, height),
            italic(50.0, height),
            words(", in a museum").framed(130.0, 0.0, 90.0, height),
        ])])
    };
    assert_eq!(caption(20.0), "\n<p>Eggs of Alcedo atthis, in a museum</p>");
    // Further down than anybody has scrolled, nothing has a height yet.
    assert_eq!(caption(0.0), "\n<p>Eggs of Alcedo atthis, in a museum</p>");
    let rest = words(" is a bird.").framed(80.0, 0.0, 100.0, 20.0);
    assert_eq!(
        html([boxed([italic(0.0, 20.0), rest])]),
        "\n<p>Alcedo atthis is a bird.</p>"
    );
}

#[test]
fn a_name_that_began_a_new_line_stays_in_its_paragraph() {
    let name = boxed([words("Eurasian kingfisher").framed(0.0, 24.0, 90.0, 20.0)])
        .framed(0.0, 24.0, 90.0, 20.0)
        .named("mwDQ", "");
    let line = boxed([
        words("It is also called the ").framed(0.0, 0.0, 380.0, 20.0),
        name,
    ]);
    assert_eq!(
        html([line]),
        "\n<p>It is also called the Eurasian kingfisher</p>"
    );
}

#[test]
fn a_line_cut_short_by_a_picture_beside_it_was_not_ended_on_purpose() {
    let mut beside = picture("https://example.org/a.jpg", at(250.0, 0.0, 150.0, 200.0));
    beside.label = "/500px-Alcedo.jpg?width=500".to_owned();
    let text = boxed([
        words("It is resident in most of it, but ").framed(0.0, 0.0, 235.0, 20.0),
        words("migrates").framed(0.0, 24.0, 50.0, 20.0),
    ])
    .framed(0.0, 0.0, 400.0, 48.0);
    let page = html([boxed([beside, text])]);
    assert!(!page.contains("<br>"));
    assert!(page.contains("alt=\"\""));
}

#[test]
fn a_formula_is_written_in_its_own_markup() {
    let part = |kind, children: Vec<Piece>, x, y| boxed(children).kind(kind).framed(x, y, 9.0, 9.0);
    let letter = |kind, value: &str, x: f64, y: f64| {
        part(kind, vec![words(value).framed(x, y, 9.0, 20.0)], x, y)
    };
    let power = part(
        Kind::Scripts,
        vec![
            letter(Kind::Identifier, "e", 0.0, 10.0),
            letter(Kind::Number, "2", 9.0, 0.0),
        ],
        0.0,
        0.0,
    );
    let half = part(
        Kind::Fraction,
        vec![
            letter(Kind::Number, "1", 0.0, 0.0),
            letter(Kind::Number, "2", 0.0, 20.0),
        ],
        0.0,
        0.0,
    );
    let limit = part(
        Kind::UnderOver,
        vec![
            letter(Kind::Operator, "lim", 0.0, 0.0),
            letter(Kind::Identifier, "n", 0.0, 14.0),
        ],
        0.0,
        0.0,
    );
    let formula = boxed([power, half, limit]).kind(Kind::Math);
    let shown = "<msup><mi>e</mi><mn>2</mn></msup><mfrac><mn>1</mn><mn>2</mn></mfrac>\
                 <munder><mo>lim</mo><mi>n</mi></munder></math>";
    let line = boxed([
        words("so ").framed(0.0, 0.0, 100.0, 20.0),
        formula.clone().framed(100.0, 0.0, 60.0, 20.0),
        words(" holds.").framed(160.0, 0.0, 100.0, 20.0),
    ]);
    assert_eq!(html([line]), format!("\n<p>so <math>{shown} holds.</p>"));
    assert_eq!(
        html([formula.framed(0.0, 40.0, 400.0, 20.0)]),
        format!("\n<math display=\"block\">{shown}")
    );
}

#[test]
fn lines_beside_a_picture_with_a_table_under_it_are_not_cut_short() {
    let run = |value: &str, x: f64, y: f64, width: f64| words(value).framed(x, y, width, 20.0);
    let caption = boxed([run("The waveform of a chord.", 500.0, 180.0, 200.0)])
        .framed(500.0, 0.0, 260.0, 200.0);
    let table = boxed([run("Transforms", 460.0, 230.0, 90.0)]).framed(450.0, 220.0, 310.0, 200.0);
    let first = boxed([
        run(
            "In mathematics, the transform is an integral transform ",
            0.0,
            10.0,
            460.0,
        ),
        run(
            "that takes a function as input and outputs another function,",
            0.0,
            36.0,
            470.0,
        ),
        run(
            "and it says how much of every frequency there is in the first.",
            0.0,
            62.0,
            480.0,
        ),
    ])
    .framed(0.0, 0.0, 760.0, 210.0);
    let second = boxed([
        run(
            "The critical case for this is the normal distribution ",
            0.0,
            240.0,
            410.0,
        ),
        run(
            "(e.g., diffusion), and the transform of one is another one,",
            0.0,
            266.0,
            430.0,
        ),
        run(
            "which is the only function of its kind that this is true of.",
            0.0,
            292.0,
            430.0,
        ),
    ])
    .framed(0.0, 212.0, 760.0, 200.0);
    let section = boxed([caption, table, first, second]).framed(0.0, 0.0, 760.0, 412.0);
    assert!(!written(section).html.contains("<br>"));
}

#[test]
fn a_full_line_set_in_from_both_edges_is_not_taken_for_a_centred_one() {
    let paragraph = |second: f64| {
        html([boxed([
            words("specified by that section, for purposes").framed(70.0, 0.0, 560.0, 20.0),
            words("such as criticism, comment and news").framed(second, 24.0, 340.0, 20.0),
        ])
        .framed(0.0, 0.0, 700.0, 50.0)])
    };
    assert!(!paragraph(70.0).contains("<br>"));
    // The next line of a centred verse starts somewhere else.
    assert!(paragraph(180.0).contains("<br>"));
}

#[test]
fn a_line_ends_at_the_table_standing_in_its_paragraph() {
    let text = || {
        boxed([
            words("The house was the residence of the ").framed(0.0, 30.0, 340.0, 20.0),
            words("mamanatowick, the leader of them all.").framed(0.0, 56.0, 330.0, 20.0),
        ])
        .framed(0.0, 0.0, 760.0, 180.0)
    };
    let table = Piece::new(Role::Table).framed(460.0, 0.0, 300.0, 400.0);
    assert!(!written(boxed([table, text()])).html.contains("<br>"));
    assert!(written(boxed([text()])).html.contains("<br>"));
}

#[test]
fn a_line_of_several_runs_is_measured_from_its_first_to_its_last() {
    let integral = words("integral").framed(290.0, 0.0, 70.0, 20.0);
    let line = boxed([
        words("In mathematics, the transform is an ").framed(0.0, 0.0, 290.0, 20.0),
        link("https://example.org/i", [integral]),
        words("operation that takes a function.").framed(0.0, 24.0, 250.0, 20.0),
    ])
    .framed(0.0, 0.0, 400.0, 48.0);
    assert!(!html([line]).contains("<br>"));
}

#[test]
fn a_link_to_edit_the_part_under_a_heading_is_not_part_of_the_page() {
    let page = |beside: &str| {
        let words_ = words(beside).framed(130.0, 4.0, 30.0, 20.0);
        let tool = link("https://example.org/e", [words_]).framed(130.0, 4.0, 30.0, 16.0);
        let name = heading(2, [words("Definition").framed(0.0, 0.0, 120.0, 20.0)])
            .framed(0.0, 0.0, 120.0, 24.0);
        html([boxed([name, tool])])
    };
    assert_eq!(page("edit"), "\n<h2>Definition</h2>");
    assert!(page("by the harbour master").contains("by the harbour master"));
}

#[test]
fn several_lines_of_a_derivation_are_not_squeezed_into_the_sentence() {
    let page = |width: f64| {
        let row = || boxed([boxed([words("x")]).kind(Kind::MathCell)]).kind(Kind::MathRow);
        let table = boxed([row(), row()]).kind(Kind::MathTable);
        let formula = boxed([table])
            .kind(Kind::Math)
            .framed(100.0, 0.0, width, 20.0);
        html([boxed([words("so "), formula])])
    };
    assert!(page(40.0).contains("so <math>"));
    assert!(page(300.0).contains("</p>\n<math display=\"block\">"));
}

#[test]
fn a_box_under_some_words_is_a_paragraph_of_its_own() {
    let under =
        boxed([words("Second").framed(0.0, 24.0, 100.0, 20.0)]).framed(0.0, 24.0, 400.0, 20.0);
    assert_eq!(
        html([boxed([words("First"), under])]),
        "\n<p>First</p>\n<p>Second</p>"
    );
}

#[test]
fn a_mark_on_a_word_stays_on_it() {
    let raised = boxed([words("[8]").framed(103.0, -4.0, 12.0, 11.0)]).kind(Kind::Raised);
    assert_eq!(
        html([boxed([words("a chamber."), raised])]),
        "\n<p>a chamber.<sup>[8]</sup></p>"
    );
    let needed = boxed([
        words("[citation needed\u{200a}"),
        words("]").framed(104.0, 0.0, 4.0, 20.0),
    ]);
    assert_eq!(html([needed]), "\n<p>[citation needed]</p>");
}

#[test]
fn a_menu_keeps_the_name_that_says_it_is_one() {
    let menu = boxed([words("Home")])
        .kind(Kind::Navigation)
        .named("site-menu", "");
    assert!(html([menu]).contains("<nav id=\"site-menu\">"));
}

#[test]
fn a_numbered_list_is_written_as_one_without_its_numbers() {
    let marker = Piece {
        value: "1. ".to_owned(),
        ..Piece::new(Role::Marker)
    };
    let list = boxed([boxed([marker, words("Milk")])]).role(Role::List);
    assert!(html([list]).contains("<ol>\n<li>Milk</li></ol>"));
}

#[test]
fn a_picture_not_yet_scrolled_to_is_written_without_a_size() {
    let page = html([picture(
        "https://example.org/map.png",
        at(0.0, 0.0, 0.0, 0.0),
    )]);
    assert!(page.contains("src=\"https://example.org/map.png\""));
    assert!(!page.contains("width"));
}

#[test]
fn only_running_paragraphs_count_as_prose() {
    let labels = (0..40).map(|number| {
        boxed([words(&format!("Label {number}")).framed(
            0.0,
            f64::from(number) * 30.0,
            100.0,
            20.0,
        )])
    });
    let page = written(boxed(labels.chain([boxed([words(SENTENCE)])])));
    assert_eq!(page.prose, SENTENCE.len());
    assert_eq!(page.paragraphs, [SENTENCE]);
}

#[test]
fn an_editable_box_with_parts_is_read_by_its_parts() {
    let note = Piece {
        value: "Title Body".to_owned(),
        ..boxed([heading(1, [words("Title")]), boxed([words("Body")])]).role(Role::TextArea)
    };
    let page = html([note]);
    assert!(page.contains("<h1>Title</h1>"));
    assert!(page.contains("<p>Body</p>"));
}

#[test]
fn a_page_whose_menu_lit_up_says_what_it_did() {
    let page = |html: &str| Written {
        html: html.to_owned(),
        ..Written::default()
    };
    let before = page("<ul class=\"menu\"><li id=\"a\">Top</li></ul><p>Words.</p>");
    let lit = page("<ul class=\"menu open\"><li id=\"a\" class=\"lit\">Top</li></ul><p>Words.</p>");
    assert!(lit.says_what_is_in(&before));
    let more = page("<ul class=\"menu\"><li id=\"a\">Top</li></ul><p>More words.</p>");
    assert!(!more.says_what_is_in(&before));
}

#[test]
fn a_few_words_set_close_under_a_picture_are_its_caption() {
    let under = |y: f64, credit: Option<Piece>| {
        let bird = picture("https://example.org/a.jpg", at(0.0, 0.0, 220.0, 160.0));
        let shown = link("", [bird]).framed(0.0, 0.0, 220.0, 160.0);
        let caption = boxed([words("Eggs of the bird").framed(4.0, y, 212.0, 18.0)])
            .framed(4.0, y, 212.0, 18.0);
        let parts = [Some(shown), credit, Some(caption)].into_iter().flatten();
        html([boxed(parts).framed(0.0, 0.0, 220.0, y + 18.0)])
    };
    assert!(under(164.0, None).contains("<figcaption>Eggs of the bird</figcaption></figure>"));
    assert!(!under(260.0, None).contains("<figcaption>"));
    let credit = boxed([words("A Photographer").framed(8.0, 140.0, 80.0, 14.0)])
        .framed(8.0, 140.0, 80.0, 14.0);
    assert!(under(164.0, Some(credit))
        .contains("<figcaption>Eggs of the bird. A Photographer</figcaption>"));
}

#[test]
fn the_sentences_in_the_window_are_noted_and_a_count_of_votes_is_left_out() {
    let page = boxed([
        boxed([words("+2200").framed(0.0, 10.0, 100.0, 20.0)]),
        boxed([words(SENTENCE).framed(0.0, 40.0, 500.0, 20.0)]),
        boxed([words(&format!("Further down. {SENTENCE}")).framed(0.0, 4000.0, 500.0, 20.0)]),
    ])
    .role(Role::Page);
    let page = writer::write(&page, at(0.0, 0.0, 800.0, 600.0));
    assert_eq!(page.seen, [&SENTENCE[..50]]);
    assert!(!page.html.contains("2200"));
    assert!(page.html.contains("Further down."));
}

#[test]
fn code_of_several_lines_keeps_its_lines_and_a_word_of_it_stays_in_its_sentence() {
    let code = |text: &str| boxed([words(text)]).kind(Kind::Code);
    let listing = html([boxed([code("int main()\n{\n    return 0;\n}")])]);
    assert!(listing.contains("<pre>int main()\n{\n    return 0;\n}</pre>"));
    let word = html([words("Call "), code("main()"), words(" first.")]);
    assert!(word.contains("<code>main()</code>"));
}

#[test]
fn code_between_paragraphs_does_not_end_the_stretch_they_make() {
    let text = || boxed([words(SENTENCE)]);
    let code = || boxed([boxed([words(&"let a = 1\n".repeat(60))]).kind(Kind::Code)]);
    let plain = written(boxed([text(), text(), text()]));
    let mixed = written(boxed([text(), code(), text(), code(), text()]));
    assert_eq!(mixed.stretch, plain.stretch);
}

#[test]
fn a_heading_that_links_to_itself_does_not_end_what_is_being_read() {
    let page = |address: &str| {
        let anchor = link(address, [words("The next part of it")]);
        let text = || boxed([words(SENTENCE)]);
        let mut page = boxed([text(), text(), heading(2, [anchor]), text()]).role(Role::Page);
        page.address = "https://example.org/a".to_owned();
        written(page)
    };
    let own = page("https://example.org/a#next");
    assert_eq!(own.linked, 0);
    assert!(own.stretch > page("https://example.org/b").stretch);
}

#[test]
fn a_notice_laid_over_the_page_is_not_what_was_being_read() {
    let notice = boxed([words(SENTENCE).framed(0.0, 40.0, 500.0, 20.0)]).kind(Kind::Dialog);
    let page = boxed([notice]).role(Role::Page);
    assert!(writer::write(&page, at(0.0, 0.0, 800.0, 600.0))
        .seen
        .is_empty());
}

#[test]
fn an_advert_is_left_out_and_a_page_about_one_is_not() {
    let mut sold = picture("https://s0.2mdn.net/1.jpg", at(0.0, 0.0, 728.0, 90.0));
    sold.label = "Advertisement".to_owned();
    let slot = boxed([sold]).named("google_ads_iframe_/2/lb_0", "");
    let story = boxed([words(SENTENCE)]).named("", "story");
    let page = html([boxed([slot, story])]);
    assert!(!page.contains("2mdn"));
    assert!(page.contains(&SENTENCE[..30]));
    let long = boxed([words(&SENTENCE.repeat(30))]).named("", "ads");
    assert!(!adverts::is_one(&long));
}

#[test]
fn the_names_of_boxes_to_type_in_are_not_part_of_the_page() {
    let field = || Piece::new(Role::Field);
    let form = boxed([
        boxed([words("Search by citation:")]),
        boxed([words("Title"), field()]),
        boxed([words("Section"), field()]),
    ]);
    let page = written(boxed([form, boxed([words(SENTENCE)])]));
    assert!(!page.html.contains("citation") && !page.html.contains("Section"));
    assert_eq!(page.controls, 2);
    assert!(html([boxed([words(SENTENCE)]), field()]).contains(&SENTENCE[..30]));
}

#[test]
fn an_accent_written_apart_is_joined_to_its_letter() {
    assert_eq!(joined("Sen\u{303}or".to_owned()), "Se\u{f1}or");
    assert_eq!(
        joined("Harbour \u{2014} 12".to_owned()),
        "Harbour \u{2014} 12"
    );
}

#[test]
fn the_letters_only_formulas_have_are_written_as_the_ones_they_are() {
    assert_eq!(
        joined("\u{1d438} = \u{1d45a}\u{1d450}\u{b2}".to_owned()),
        "E = mc\u{b2}"
    );
    assert_eq!(joined("\u{1f426} sings".to_owned()), "\u{1f426} sings");
}

#[test]
fn a_banner_that_asks_for_a_donation_is_not_what_was_being_read() {
    let ask = "Dear readers: if you can, please help. Donor support is very important to us.";
    let page = html([
        boxed([words("This site uses cookies.")]).named("", "cc-window cc-banner"),
        boxed([words(ask)]).named("site-fundraiser", "banner"),
        boxed([words(SENTENCE)]).named("donation-of-1910", ""),
        boxed([words("The flag was flown.")]).named("", "banner"),
    ]);
    assert!(!page.contains("Dear readers") && !page.contains("cookies"));
    assert!(page.contains("The flag was flown") && page.contains(&SENTENCE[..30]));
}

#[test]
fn the_question_about_cookies_is_not_part_of_the_page() {
    let button = |title: &str| Piece {
        title: title.to_owned(),
        ..Piece::new(Role::Button)
    };
    let ask = format!("We use cookies to improve this site. {SENTENCE}");
    let notice = boxed([boxed([words(&ask)]), button("Accept all")]);
    let page = html([boxed([notice, boxed([words(SENTENCE)])])]);
    assert!(!page.contains("cookies"));
    assert!(page.contains("kingfisher"));
    // A recipe has cookies in it too, and a button to print it.
    let bake = format!("Bake the cookies. {SENTENCE}");
    let recipe = boxed([boxed([words(&bake)]), button("Print")]);
    assert!(html([recipe]).contains("Bake the cookies"));
}

/// A poem as some sites set it, with a box to every line and an empty one
/// between the verses. `apart` is the space between the boxes.
fn poem(verses: usize, is_seen: bool, apart: f64, has_gaps: bool) -> Piece {
    let mut y = 0.0;
    let mut lines = Vec::new();
    let height = if is_seen { 24.0 } else { 0.0 };
    for verse in 0..verses {
        if has_gaps && verse > 0 {
            let gap = Piece::new(Role::Group).kind(Kind::Other);
            lines.push(gap.framed(0.0, y, 600.0, if is_seen { 32.0 } else { 0.0 }));
            y += if is_seen { 32.0 } else { 0.0 };
        }
        for line in [
            "Two roads diverged in a yellow wood,",
            "And sorry I could not travel both",
            "And be one traveler, long I stood",
        ] {
            let said = words(line).framed(0.0, y, 300.0, height);
            lines.push(boxed([said]).framed(0.0, y, 600.0, height));
            y += if is_seen { 24.0 + apart } else { 0.0 };
        }
    }
    boxed(lines)
}

#[test]
fn a_poem_is_set_in_verses_and_not_a_paragraph_to_a_line() {
    let shown = written(poem(4, true, 0.0, true));
    assert_eq!(shown.html.matches("<p>").count(), 4);
    assert!(shown.html.starts_with(
        "\n<p>Two roads diverged in a yellow wood,<br>And sorry I could not travel both<br>"
    ));
    assert_eq!(shown.verses, 12);
    // It is written the same whether or not it has been scrolled to.
    assert_eq!(written(poem(4, false, 0.0, true)).html, shown.html);
}

#[test]
fn short_paragraphs_with_space_between_them_stay_paragraphs() {
    let spaced = written(poem(4, true, 16.0, false));
    assert!(!spaced.html.contains("<br>"));
    assert_eq!(written(poem(4, false, 0.0, false)).html, spaced.html);
    let mut linked = poem(4, true, 0.0, true);
    for line in &mut linked.children {
        let inside = std::mem::take(&mut line.children);
        line.children = inside
            .into_iter()
            .map(|words| link("https://example.org/a", [words]))
            .collect();
    }
    assert!(!written(linked).html.contains("<br>"));
}

#[test]
fn a_line_in_larger_type_is_a_heading() {
    let run = |text: &str, size: f64, bold: bool| Run {
        text: text.to_owned(),
        size,
        bold,
        ..Run::default()
    };
    let page = styled::page(&[
        run("Minutes\n", 24.0, true),
        run(
            "Present: everybody who was asked to come to the meeting.\n",
            12.0,
            false,
        ),
    ]);
    assert!(page.html.contains("<h1>Minutes</h1>"));
    assert!(page.html.contains("<p>Present: everybody"));
    let note = styled::page(&[
        run("Note: ", 12.0, true),
        run("bring a coat and something to eat.", 12.0, false),
    ]);
    assert!(note.html.contains("<p><strong>Note: </strong>bring a coat"));
    let list = styled::page(&[
        run("\t•\tMilk\n\t•\tEggs\n", 12.0, false),
        run("Then home.", 12.0, false),
    ]);
    assert!(list.html.contains("<ul><li>Milk</li><li>Eggs</li></ul>"));
    assert!(list.html.contains("<p>Then home.</p>"));
}
