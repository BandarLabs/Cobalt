//! Text of the whole world in the faces of the interface and of books, in a
//! program that asks for every script. It is a program of its own, since the
//! others are tested without.

use kobo_text::{BookFont, SystemFonts};
use kobo_ui::{
    BreakOpportunity, Face, FontSize, Node, NodeId, ParagraphAlignment, ParagraphPresentation,
    RichTextSpan, Screen, TextPresentation, Typesetter, Typography, Wrapping, CLARA_BW_METRICS,
};

/// The beginning of the declaration of human rights and the like, one language
/// in each line. The painter of web pages is tested with the same.
const LANGUAGES: &str = include_str!("../../kobo-paint/src/fonts/tests/languages.txt");

fn fonts() -> SystemFonts {
    kobo_text::enable_every_script();
    SystemFonts::discover(CLARA_BW_METRICS).unwrap()
}

/// What is drawn: the pixels with ink, and their left, right, top and bottom.
fn ink(fonts: &dyn Typesetter, text: &str) -> (Vec<(i32, i32, u8)>, [i32; 4]) {
    let mut all = Vec::new();
    fonts.draw(text, 0, 0, FontSize::Body, Face::Reading, &mut |x, y, c| {
        all.push((x, y, c));
    });
    let edge = |f: &dyn Fn(i32, i32) -> i32, of: fn(i32, i32) -> i32| {
        all.iter().map(|p| f(p.0, p.1)).reduce(of).unwrap_or(0)
    };
    let edges = [
        edge(&|x, _| x, i32::min),
        edge(&|x, _| x, i32::max),
        edge(&|_, y| y, i32::min),
        edge(&|_, y| y, i32::max),
    ];
    (all, edges)
}

fn width(fonts: &dyn Typesetter, text: &str) -> i32 {
    fonts.measure(text, FontSize::Body, Face::Reading).0
}

#[test]
fn no_letter_of_any_language_is_an_empty_box() {
    let fonts = fonts();
    let mut missing = String::new();
    assert!(LANGUAGES.lines().count() > 45);
    for line in LANGUAGES.lines() {
        let (language, text) = line.split_once('|').unwrap();
        for face in [Face::Text, Face::Reading] {
            for c in text.chars().filter(|&c| !fonts.has_glyph(c, face)) {
                missing += &format!("{language}: {c} {:x}\n", u32::from(c));
            }
        }
    }
    assert_eq!(missing, "");
}

#[test]
fn a_line_is_drawn_as_wide_as_it_is_measured_and_stays_near_its_line() {
    let fonts = fonts();
    let height = fonts.line_height(FontSize::Body, Face::Reading);
    for line in LANGUAGES.lines() {
        let (language, text) = line.split_once('|').unwrap();
        let text: String = text.chars().take(40).collect();
        let wide = width(&fonts, &text);
        let (_, [left, right, top, bottom]) = ink(&fonts, &text);
        // Letters may lean a little over their own room.
        assert!(left >= -height / 6, "{language}: from {left}");
        assert!(right <= wide + height / 6, "{language}: {right} of {wide}");
        assert!(right > wide * 3 / 4, "{language}: {right} of {wide}");
        assert!(top >= -height / 4, "{language}: {top}");
        assert!(
            bottom <= height + height / 4,
            "{language}: {bottom} of {height}"
        );
    }
}

#[test]
fn letters_of_arabic_join_and_vowels_of_devanagari_change_places() {
    let fonts = fonts();
    // Joined letters leave no gap from the first to the last.
    let (all, [left, right, ..]) = ink(&fonts, "\u{645}\u{62d}\u{645}\u{62f}");
    assert!((left..=right).all(|x| all.iter().any(|p| p.0 == x)));
    // The short i is written after its consonant and stands before it.
    let (_, [left, ..]) = ink(&fonts, "\u{915}\u{93f}");
    let whole = width(&fonts, "\u{915}\u{93f}");
    assert!(whole > width(&fonts, "\u{915}"));
    assert!(left < whole / 3);
    // A letter that is only half there with the next, as one shape.
    assert!(width(&fonts, "\u{915}\u{94d}\u{937}") < width(&fonts, "\u{915}\u{937}"));
}

#[test]
fn hebrew_and_arabic_run_from_right_to_left_with_their_numbers_from_left_to_right() {
    let fonts = fonts();
    // Seen from the left: the last letter first.
    let (both, _) = ink(&fonts, "\u{5d0}\u{5e9}");
    let (last, _) = ink(&fonts, "\u{5e9}");
    let edge = width(&fonts, "\u{5e9}") - 1;
    let within = |all: &[(i32, i32, u8)]| {
        let mut all: Vec<_> = all.iter().copied().filter(|p| p.0 < edge).collect();
        all.sort_unstable();
        all
    };
    assert_eq!(within(&both), within(&last));
    // A number in such text is read as anywhere.
    let (line, _) = ink(&fonts, "\u{5d0} 12");
    let (number, _) = ink(&fonts, "12");
    let edge = width(&fonts, "12") - 2;
    let within = |all: &[(i32, i32, u8)]| {
        let mut all: Vec<_> = all.iter().copied().filter(|p| p.0 < edge).collect();
        all.sort_unstable();
        all
    };
    assert_eq!(within(&line), within(&number));
}

#[test]
fn an_emoji_of_several_parts_is_one_and_as_wide_as_any_other() {
    let fonts = fonts();
    let one = width(&fonts, "\u{1f600}");
    for text in [
        "\u{1f44d}\u{1f3fd}",
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
        "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
        "\u{1f1e9}\u{1f1ea}",
    ] {
        assert!((width(&fonts, text) - one).abs() <= 1, "{text}");
        assert!(!ink(&fonts, text).0.is_empty(), "{text}");
    }
}

#[test]
fn a_book_with_a_face_of_its_own_has_the_same_letters() {
    let ours = fonts();
    let book = BookFont::from_bytes(kobo_text::TEXT_FONT, "own.ttf", CLARA_BW_METRICS).unwrap();
    for text in [
        "\u{d55c}\u{ad6d}\u{c5b4}",
        "\u{e44}\u{e17}\u{e22}",
        "\u{1f600}",
        "\u{5d0}\u{5d1}",
    ] {
        assert!(text.chars().all(|c| book.has_glyph(c, Face::Reading)));
        assert_eq!(width(&book, text), width(&ours, text), "{text}");
    }
}

#[test]
fn lines_of_thai_may_end_between_syllables_and_never_within_a_sign() {
    let fonts = fonts();
    let text = "\u{e20}\u{e32}\u{e29}\u{e32}\u{e44}\u{e17}\u{e22}\u{e19}\u{e49}\u{e33}";
    let places: Vec<_> = fonts
        .line_breaks(text)
        .into_iter()
        .filter(|&(at, _)| at < text.len())
        .collect();
    assert!(places.iter().all(|p| p.1 == BreakOpportunity::Allowed));
    let places: Vec<_> = places.iter().map(|p| p.0 / 3).collect();
    assert_eq!(places, [2, 4, 6, 7]);
    // Nothing changes for other text.
    let before = fonts.line_breaks("One line\nand another");
    assert_eq!(before.len(), 4);
}

#[test]
fn text_of_any_letters_at_any_size_does_not_stop_the_program() {
    let fonts = fonts();
    let mut seed = 7_u32;
    let mut next = |below: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % below
    };
    let places: [u32; 25] = [
        0x20,
        0x300,
        0x5d0,
        0x620,
        0x700,
        0x905,
        0xc05,
        0xe01,
        0xf40,
        0x1000,
        0x1780,
        0x200b,
        0x20e3,
        0x2190,
        0x3131,
        0x4e00,
        0xac00,
        0xfb1d,
        0xfe00,
        0x1d400,
        0x1f1e6,
        0x1f3fb,
        0x1f468,
        0xe0061,
        0x0010_ffa5,
    ];
    for _ in 0..4000 {
        let text: String = (0..next(12))
            .filter_map(|_| {
                let place = places[next(25) as usize];
                char::from_u32(place + next(90))
            })
            .collect();
        let wide = width(&fonts, &text);
        assert!(wide >= 0, "{text:?}");
        let _ = ink(&fonts, &text);
        let _ = fonts.line_breaks(&text);
    }
}

/// A paragraph as a book has it: the lines, with where each piece of them is.
fn paragraph(text: &str, spans: Vec<RichTextSpan>) -> Vec<(i32, i32, i32, String)> {
    kobo_text::enable_every_script();
    kobo_text::install(CLARA_BW_METRICS).unwrap();
    let node = Node::RichText {
        id: NodeId(1),
        text: text.to_owned(),
        spans,
        links: Vec::new(),
        presentation: ParagraphPresentation {
            alignment: ParagraphAlignment::Justify,
            wrapping: Wrapping::WholeParagraph,
            ..ParagraphPresentation::default()
        },
        selection: None,
        formulae: Vec::new(),
    };
    let screen = Screen::new(1, vec![node])
        .with_reading(true)
        .with_typography(Typography::Fine);
    let layout = screen.layout_for(&CLARA_BW_METRICS);
    let pieces = layout.nodes.iter().filter_map(|node| {
        let text = node.text_lines.first()?;
        Some((node.rect.y, node.rect.x, node.rect.width, text.clone()))
    });
    pieces.collect()
}

#[test]
fn lines_without_spaces_are_filled_to_their_end() {
    let thai = "\u{e21}\u{e19}\u{e38}\u{e29}\u{e22}\u{e4c}\u{e17}\u{e31}\u{e49}\u{e07}\u{e2b}\u{e25}\u{e32}\u{e22}";
    let chinese = "\u{4eba}\u{4eba}\u{751f}\u{800c}\u{81ea}\u{7531}\u{ff0c}\u{5728}";
    let room = CLARA_BW_METRICS.width - 2 * CLARA_BW_METRICS.screen_margin();
    for text in [thai, chinese].map(|sentence| sentence.repeat(14)) {
        let lines = paragraph(&text, Vec::new());
        assert!(lines.len() > 2);
        for (_, _, wide, line) in &lines[..lines.len() - 1] {
            assert!(
                (room - 100..=room).contains(wide),
                "{wide} of {room}: {line}"
            );
        }
    }
}

#[test]
fn lines_of_hebrew_begin_at_the_right_and_a_word_in_italics_stays_in_its_place() {
    let text = "\u{5db}\u{5dc} \u{5d1}\u{5e0}\u{5d9} \u{5d4}\u{5d0}\u{5d3}\u{5dd}";
    let (start, end) = (5, 11);
    let span = RichTextSpan {
        start,
        end,
        presentation: TextPresentation {
            emphasis: true,
            ..TextPresentation::default()
        },
    };
    let pieces = paragraph(text, vec![span]);
    let edge = CLARA_BW_METRICS.width - CLARA_BW_METRICS.screen_margin();
    assert_eq!(pieces.len(), 3);
    assert_eq!(pieces[0].1 + pieces[0].2, edge);
    for pair in pieces.windows(2) {
        assert_eq!(pair[1].1 + pair[1].2, pair[0].1, "{pair:?}");
    }
    // A line that is mostly Latin belongs to its paragraph all the same.
    let long = "\u{5db}\u{5dc} \u{5d1}\u{5e0}\u{5d9} \u{5d4}\u{5d0}\u{5d3}\u{5dd} ".repeat(8);
    let last = paragraph(&format!("{long}\u{5d0}\u{5d1} De Saluberrima"), Vec::new());
    let last = last.last().unwrap();
    assert_eq!(last.1 + last.2, edge);
    // Latin beside it stays at the left.
    assert_eq!(
        paragraph("All of it", Vec::new())[0].1,
        CLARA_BW_METRICS.screen_margin()
    );
}

#[test]
fn signs_between_words_from_right_to_left_know_their_side_without_a_letter() {
    let fonts = fonts();
    let (turned, _) = ink(&fonts, "\u{200f}(12),");
    let (plain, _) = ink(&fonts, ",(12)");
    let sorted = |mut all: Vec<(i32, i32, u8)>| {
        all.sort_unstable();
        all
    };
    assert_eq!(sorted(turned), sorted(plain));
    assert_eq!(width(&fonts, "\u{200f}(12),"), width(&fonts, "(12),"));
}
