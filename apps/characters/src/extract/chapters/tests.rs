use super::*;

fn book(headings: &[&str]) -> Vec<Paragraph> {
    let body = "It was a long chapter and nothing in it matters here. ".repeat(12);
    let text = headings
        .iter()
        .map(|heading| {
            if heading.is_empty() {
                body.clone()
            } else {
                (*heading).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    paragraphs(&text)
}

fn cut(headings: &[&str]) -> (Vec<(String, u16)>, Vec<u16>) {
    let chapters = chapters(&book(headings));
    (
        chapters
            .parts
            .into_iter()
            .map(|part| (part.label, part.chapters))
            .collect(),
        chapters.spans.iter().map(|span| span.2).collect(),
    )
}

#[test]
fn a_book_with_no_headings_is_cut_into_tenths_by_where_paragraphs_end() {
    let book: Vec<Paragraph> = (0..40)
        .map(|_| Paragraph {
            text: "It rained, and nobody went out. ".repeat(20),
            heading: false,
        })
        .collect();
    let cut = chapters(&book);
    assert!(cut.tenths);
    assert_eq!(cut.spans.len(), 10);
    assert_eq!(cut.spans[0], (0, 4, 1));
    assert_eq!(cut.spans[9], (36, 40, 10));
    // One paragraph across a cut is in the later piece.
    let mut uneven = book;
    uneven[3].text = uneven[3].text.repeat(2);
    assert_eq!(chapters(&uneven).spans[0], (0, 3, 1));
}

#[test]
fn parts_numbered_again_in_every_chapter_are_not_what_holds_the_chapters() {
    let (parts, spans) = cut(&[
        "CHAPTER THE FIRST",
        "Part 1",
        "",
        "Part 2",
        "",
        "CHAPTER THE SECOND",
        "Part 1",
        "",
        "Part 2",
        "",
        "CHAPTER THE THIRD",
        "Part 1",
        "",
        "Part 2",
        "",
    ]);
    assert_eq!(parts, [(String::new(), 3)]);
    assert_eq!(spans, [1, 2, 3]);
}

#[test]
fn a_part_and_a_chapter_may_share_a_heading() {
    for headings in [
        ["Book 1 Chapter 1", "Book 1 Chapter 2", "Book 2 Chapter 1"],
        ["BOOK I.--CHAPTER I.", "CHAPTER II.", "BOOK II--CHAPTER I."],
    ] {
        let [one, two, three] = headings;
        let (parts, spans) = cut(&[one, "", two, "", three, ""]);
        assert_eq!(parts, [("Book 1".to_owned(), 2), ("Book 2".to_owned(), 1)]);
        assert_eq!(spans, [1, 2, 3]);
    }
    let (parts, _) = cut(&[
        "Chapter 1.I. Shadows",
        "",
        "Chapter 1.II. Plans",
        "",
        "Chapter 2.I. Times",
        "",
    ]);
    assert_eq!(parts, [("Part 1".to_owned(), 2), ("Part 2".to_owned(), 1)]);
}

#[test]
fn a_postscript_between_two_chapters_does_not_begin_a_part() {
    let (parts, _) = cut(&[
        "CHAPTER I",
        "",
        "CHAPTER II",
        "",
        "POSTSCRIPT",
        "",
        "CHAPTER III",
        "",
    ]);
    assert_eq!(parts, [(String::new(), 3)]);
}

#[test]
fn a_number_may_stand_under_its_word_or_in_brackets() {
    for (text, value) in [("CHAPTER\n1", 1), ("[ 4 ]", 4), ("[  12 ]", 12)] {
        let line = Paragraph {
            text: text.to_owned(),
            heading: false,
        };
        let found = mark(&line).map(|found| found.0).or_else(|| bare(&line));
        assert_eq!(found, Some(Mark::Chapter(value)));
    }
}

#[test]
fn a_contents_page_is_not_taken_for_the_chapters() {
    let (parts, spans) = cut(&[
        "CONTENTS",
        "CHAPTER I",
        "CHAPTER II",
        "CHAPTER III",
        "PREFACE",
        "",
        "CHAPTER I",
        "",
        "CHAPTER II\nIn which it rains",
        "",
        "Chapter 3. The end of it",
        "",
        "THE END",
        "",
    ]);
    assert_eq!(parts, [(String::new(), 3)]);
    assert_eq!(spans, [1, 2, 3]);
}

#[test]
fn chapters_that_start_again_make_parts_and_ones_that_run_on_do_not() {
    let (parts, _) = cut(&[
        "BOOK FIRST",
        "Chapter One",
        "",
        "Chapter Two",
        "",
        "BOOK SECOND",
        "Chapter One",
        "",
        "Chapter Two",
        "",
        "EPILOGUE",
        "",
    ]);
    assert_eq!(
        parts,
        [
            ("Book 1".to_owned(), 2),
            ("Book 2".to_owned(), 2),
            ("Epilogue".to_owned(), 1)
        ]
    );
    let (parts, _) = cut(&[
        "PART I",
        "CHAPTER I",
        "",
        "CHAPTER II",
        "",
        "PART II",
        "CHAPTER III",
        "",
        "CHAPTER IV",
        "",
    ]);
    assert_eq!(parts, [(String::new(), 4)]);
}

#[test]
fn a_missing_heading_counts_its_words_as_the_later_chapter() {
    let (parts, spans) = cut(&["I", "", "II", "", "", "IV", "", "V", ""]);
    assert_eq!(parts, [(String::new(), 5)]);
    assert_eq!(spans, [1, 3, 4, 5]);
}

#[test]
fn a_sentence_about_a_chapter_is_not_a_heading() {
    for text in [
        "Chapter two was finished before he slept.",
        "Part of the wall fell.",
        "I went home.",
    ] {
        let paragraph = Paragraph {
            text: text.to_owned(),
            heading: false,
        };
        assert_eq!(mark(&paragraph), None, "{text}");
        assert_eq!(bare(&paragraph), None, "{text}");
    }
    assert_eq!(leading_number(&["the", "Twenty-Third"]), Some((23, 2)));
    assert_eq!(leading_number(&["XLIV."]), Some((44, 1)));
    assert_eq!(leading_number(&["Thirty", "Two"]), Some((32, 2)));
}

#[test]
fn titles_with_no_numbers_are_found_by_the_contents_page() {
    let (parts, _) = cut(&[
        "CONTENTS",
        "The River Bank\nThe Open Road\nThe Wild Wood",
        "THE RIVER BANK",
        "",
        "",
        "THE OPEN ROAD",
        "",
        "THE WILD WOOD",
        "",
    ]);
    assert_eq!(parts, [(String::new(), 3)]);
    assert!(chapters(&book(&["", "", ""])).tenths);
}

#[test]
fn a_part_named_in_the_contents_holds_chapters_and_is_not_one() {
    let (parts, _) = cut(&[
        "Contents",
        "Part I",
        "01 My Early Home",
        "02 The Hunt",
        "Part II",
        "03 Earlshall",
        "04 A Strike for Liberty",
        "Part I",
        "01 My Early Home",
        "",
        "02 The Hunt",
        "",
        "Part II",
        "03 Earlshall",
        "",
        "04 A Strike for Liberty",
        "",
    ]);
    assert_eq!(parts.iter().map(|(_, chapters)| chapters).sum::<u16>(), 4);
}
