//! Shapes of markup taken from real papers, each of which once lost or
//! garbled something its author wrote.

use super::parse;
use crate::{Block, Document};

/// The words of every block that has any.
fn said(document: &Document) -> Vec<String> {
    document
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Row { cells, .. } => Some(cells.join(" | ")),
            other => other.text().map(str::to_owned),
        })
        .collect()
}

/// The typeset runs of a block, as the words they stand over.
fn formulae(document: &Document, block: usize) -> Vec<&str> {
    document.rich.get(&block).map_or_else(Vec::new, |rich| {
        rich.spans
            .iter()
            .filter(|span| span.formula.is_some())
            .map(|span| span.text.trim())
            .collect()
    })
}

const X: &str = r#"<math alttext="x"><mi>x</mi></math>"#;

const NOTE: &str = concat!(
    r#"<span class="ltx_note ltx_role_footnote"><sup class="ltx_note_mark">1</sup>"#,
    r#"<span class="ltx_note_outer"><span class="ltx_note_content">"#,
    r#"<sup class="ltx_note_mark">1</sup><span class="ltx_tag ltx_tag_note">1</span>"#,
    "\n            ",
    r"See the appendix.</span></span></span>",
);

#[test]
fn a_paragraph_with_a_footnote_in_it_keeps_its_formulae_and_its_styles() {
    let page = format!("<p>Let {X} be <em>free</em>.{NOTE} Then {X} is prime.</p>");
    let document = parse(&page);
    assert_eq!(formulae(&document, 0), ["x", "x"]);
    assert!(document.rich[&0]
        .spans
        .iter()
        .any(|span| span.style.emphasis && span.text.trim() == "free"));
}

#[test]
fn a_footnote_gives_its_number_once() {
    let document = parse(&format!("<p>Words.{NOTE}</p>"));
    assert_eq!(said(&document).last().unwrap(), "1 See the appendix.");
}

#[test]
fn a_footnote_mark_with_no_note_of_its_own_leaves_nothing_behind() {
    let empty = NOTE.replace("See the appendix.", "footnotemark: ");
    let document = parse(&format!("<p>Words.{empty}</p><p>More.</p>"));
    assert!(
        said(&document)
            .iter()
            .all(|words| !words.contains("footnotemark")),
        "{:?}",
        said(&document)
    );
}

#[test]
fn a_command_the_converter_did_not_know_is_not_part_of_the_sentence() {
    let document =
        parse(r#"<p>Our code <span class="ltx_ERROR undefined">\faGithub</span>is public.</p>"#);
    assert_eq!(said(&document), ["Our code is public."]);
}

#[test]
fn a_formula_is_spaced_the_way_its_author_spaced_it() {
    let document = parse(&format!("<p>an {X}-axis, the {X}’s sign ({X})</p>"));
    assert_eq!(said(&document), ["an x-axis, the x’s sign (x)"]);
}

#[test]
fn an_item_goes_by_the_label_its_author_gave_it() {
    let item = |label: &str, words: &str| {
        format!(
            r#"<li class="ltx_item"><span class="ltx_tag ltx_tag_item">{label}</span><p>{words}</p></li>"#
        )
    };
    let page = format!(
        r#"<ol class="ltx_enumerate">{}{}</ol>"#,
        item("(i)", "It is closed."),
        item("(ii)", &format!("{X} is open."))
    );
    assert_eq!(
        said(&parse(&page)),
        ["(i) It is closed.", "(ii) x is open."]
    );
}

/// One row of an equation table, as `LaTeXML` writes it.
fn equation(cells: &str) -> String {
    format!(
        r#"<table class="ltx_equation ltx_eqn_table"><tbody><tr class="ltx_equation ltx_eqn_row">{cells}<td class="ltx_eqn_cell ltx_eqn_eqno"><span class="ltx_tag ltx_tag_equation">(3)</span></td></tr></tbody></table>"#
    )
}

#[test]
fn words_inside_an_equation_are_part_of_it_and_not_of_its_number() {
    let math = r#"<math alttext="x=1" display="inline"><mi>x</mi><mo>=</mo><mn>1</mn></math>"#;
    let document = parse(&equation(&format!(
        r#"<td class="ltx_eqn_cell">{math} if and only if {math}</td>"#
    )));
    let latex: Vec<&String> = document.formulae.values().collect();
    assert_eq!(latex.len(), 1, "{latex:?}");
    assert!(
        latex[0].contains(r"\text{ if and only if }") && latex[0].ends_with("(3)"),
        "{}",
        latex[0]
    );
}

#[test]
fn a_sentence_set_as_an_equation_reads_as_a_sentence() {
    let document = parse(&equation(&format!(
        r#"<td class="ltx_eqn_cell">every compact subset of the plane that contains {X} is contained in a ball around it</td>"#
    )));
    let words = said(&document).join(" ");
    assert!(
        words.contains("every compact subset of the plane that contains x is contained"),
        "{words}"
    );
}

fn table(rows: &str) -> Vec<(bool, Vec<String>)> {
    parse(&format!("<table>{rows}</table>"))
        .blocks
        .into_iter()
        .filter_map(|block| match block {
            Block::Row { header, cells } => Some((header, cells)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_row_that_starts_with_a_name_is_not_a_row_of_headings() {
    let rows = table(
        r#"<tr><th class="ltx_th ltx_th_column ltx_th_row">Method</th><th class="ltx_th ltx_th_column">Error</th></tr>
        <tr><th class="ltx_th ltx_th_row">Ours</th><td>0.1</td></tr>
        <tr><th scope="row">Theirs</th><td>0.4</td></tr>"#,
    );
    let headings: Vec<bool> = rows.iter().map(|(header, _)| *header).collect();
    assert_eq!(headings, [true, false, false]);
}

#[test]
fn a_heading_row_with_an_empty_corner_is_still_one() {
    let rows = table("<tr><td></td><th>Error</th></tr><tr><th>Ours</th><td>0.1</td></tr>");
    assert!(rows[0].0);
    assert!(!rows[1].0);
}

#[test]
fn columns_with_the_same_name_say_which_group_they_belong_to() {
    let rows = table(
        r#"<tr><th rowspan="2">Method</th><th colspan="2">Cars</th><th colspan="2">Bikes</th></tr>
        <tr><th>Easy</th><th>Hard</th><th>Easy</th><th>Hard</th></tr>
        <tr><th>Ours</th><td>95</td><td>82</td><td>71</td><td>60</td></tr>"#,
    );
    assert_eq!(
        rows[0].1,
        [
            "Method",
            "Cars Easy",
            "Cars Hard",
            "Bikes Easy",
            "Bikes Hard"
        ]
    );
}

#[test]
fn a_program_keeps_its_lines_and_its_indents() {
    let document = parse(
        r#"<figure><div class="ltx_lstlisting ltx_listing"><div class="ltx_listing_data"><a href="data:text/plain;base64,Zm9y">⬇</a></div>
<div class="ltx_listingline"><span class="ltx_text ltx_lst_keyword">for</span><span class="ltx_text ltx_lst_space"> </span>x &lt; 3:
</div>
<div class="ltx_listingline"><span class="ltx_text ltx_lst_space">    </span>say(x)
</div>
<div class="ltx_listingline"></div>
<div class="ltx_listingline">done()</div></div><figcaption>Listing 1: A loop</figcaption></figure><p>After.</p>"#,
    );
    let Block::Preformatted(code) = &document.blocks[0] else {
        panic!("a program read as prose: {:?}", document.blocks);
    };
    assert_eq!(code, "for x < 3:\n    say(x)\n\ndone()");
    assert!(document.rich[&0].style.fixed_pitch);
    assert_eq!(said(&document)[1..], ["Listing 1: A loop", "After."]);
}

#[test]
fn a_step_inside_a_loop_is_set_in_from_the_loop() {
    let line = |lead: &str, words: &str| {
        format!(
            r#"<div class="ltx_listingline">
    <span class="ltx_tag ltx_tag_listingline"><span style="font-size:80%;">1:</span></span>
      {lead}<span class="ltx_text">{words}</span></div>"#
        )
    };
    let page = format!(
        r#"<div class="ltx_listing">{}{}{}</div><p>After.</p>"#,
        line("", "for each item do"),
        line("\u{2003}\u{a0}", "weigh it"),
        line("", "end for"),
    );
    let document = parse(&page);
    let indents: Vec<i16> = (0..document.blocks.len())
        .map(|block| {
            document
                .rich
                .get(&block)
                .map_or(0, |rich| rich.style.first_line_indent_em)
        })
        .collect();
    assert_eq!(indents, [0, 125, 0, 0]);
    assert_eq!(said(&document)[1], "1: weigh it");
}

#[test]
fn a_formula_inside_a_formula_leaves_none_of_its_source_in_the_sentence() {
    let symbol = concat!(
        r#"<math alttext="\varphi\rotatebox{90}{$\leq$}\psi"><semantics><mrow><mi>φ</mi><mtext>"#,
        r#"<span class="ltx_inline-block"><math alttext="\leq"><mo>≤</mo></math></span>"#,
        r"</mtext><mi>ψ</mi></mrow>",
        r#"<annotation encoding="application/x-tex">\varphi\rotatebox{90}{$\leq$}\psi</annotation></semantics></math>"#,
    );
    let document = parse(&format!("<p>Write {symbol} for the split.</p>"));
    let words = said(&document).join(" ");
    assert!(!words.contains('\\'), "{words}");
    assert!(
        words.starts_with("Write φ") && words.ends_with("ψ for the split."),
        "{words}"
    );
}

#[test]
fn a_line_break_left_at_the_end_of_an_equation_does_not_send_its_number_away() {
    let document = parse(concat!(
        r#"<table class="ltx_equation ltx_eqn_table"><tr class="ltx_eqn_row"><td class="ltx_eqn_cell"><math display="block" alttext="a=b\,.\\">"#,
        r#"<mi>a</mi><mo>=</mo><mi>b</mi></math></td><td class="ltx_eqn_cell ltx_eqn_eqno"><span class="ltx_tag ltx_tag_equation">(12)</span></td></tr></table>"#,
    ));
    let sources: Vec<&String> = document.formulae.values().collect();
    assert_eq!(sources, [r"a=b\,.\qquad(12)"]);
}
