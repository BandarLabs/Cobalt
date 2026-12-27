//! Text of the whole world: each letter has a shape, marks stand on their
//! letter, and pictures of several parts are one.

use super::*;
use unicode_normalization::UnicodeNormalization;

/// The beginning of the declaration of human rights and the like, one language
/// in each line.
static LANGUAGES: &str = include_str!("languages.txt");

fn runs(b: &FontBook, family: &str, text: &str) -> Vec<Run> {
    b.runs(&font(family, 100.0), text, [0.0; 2], Color::default())
}
/// How many shapes are drawn, and whether any is a box for a missing letter.
fn shapes(b: &FontBook, text: &str) -> (usize, bool) {
    let all = runs(b, "arial", text);
    let is_box =
        |r: &Run| r.face == FaceId(u16::MAX) && r.glyphs.iter().any(|g| g.id < signs::FIRST);
    (
        all.iter().map(|r| r.glyphs.len()).sum(),
        all.iter().any(is_box),
    )
}

#[test]
fn every_letter_of_many_languages_has_a_shape_in_each_family() {
    let b = FontBook::new();
    let mut wrong = String::new();
    assert!(LANGUAGES.lines().count() > 45);
    for line in LANGUAGES.lines() {
        let (language, text) = line.split_once('|').unwrap();
        for family in ["sans-serif", "serif", "monospace"] {
            for word in text.split(' ') {
                let all = runs(&b, family, word);
                let boxes = all.iter().filter(|r| r.face == FaceId(u16::MAX));
                let boxes = boxes.flat_map(|r| &*r.glyphs);
                if all.is_empty() || boxes.into_iter().any(|g| g.id < signs::FIRST) {
                    wrong += &format!("{language} {family}: {word}\n");
                }
            }
        }
    }
    assert_eq!(wrong, "");
}

#[test]
fn a_file_that_nobody_needs_is_not_unpacked() {
    let b = FontBook::new();
    b.width(
        &font("arial", 16.0),
        "Plain text, \u{e9}t\u{e9}, \u{2713} \u{416}",
    );
    let asleep = |b: &FontBook| {
        b.shelf
            .borrow()
            .files
            .iter()
            .filter(|f| f.asleep.is_some())
            .count()
    };
    assert_eq!(asleep(&b), 14);
    b.width(&font("arial", 16.0), "\u{ac00}");
    assert_eq!(asleep(&b), 13);
}

#[test]
fn the_sizes_of_what_is_unpacked_are_as_the_notes_say() {
    let all: usize = (0..bundled::COUNT)
        .filter(|&n| bundled::file(n).is_packed())
        .map(|n| bundled::bytes(n).len())
        .sum();
    assert!((6_000_000..8_000_000).contains(&all), "{all}");
}

#[test]
fn a_letter_and_its_marks_come_from_one_face_and_leave_no_gap() {
    let b = FontBook::new();
    for family in ["arial", "serif"] {
        let f = font(family, 100.0);
        // Letters that are there in one piece stay in the face of the text.
        assert_eq!(b.width(&f, "e\u{301}"), b.width(&f, "\u{e9}"));
        for text in [
            "Z\u{338}\u{322}\u{31b}",
            "a\u{334}\u{35d}",
            "\u{1ebf}",
            "\u{435}\u{301}",
        ] {
            let all = runs(&b, family, text);
            assert_eq!(all.len(), 1, "{text}");
            let bare: String = text.nfd().take(1).collect();
            let wide = b.width(&f, text);
            assert!(
                (wide - b.width(&f, &bare)).abs() < 14.0,
                "{family} {text}: {wide}"
            );
        }
    }
    // Where a face lacks the marks of a script, those do not go over the next
    // letter.
    let (count, has_box) = shapes(&b, "\u{4e00}\u{1ab0}\u{4e8c}");
    assert!(count >= 2 && !has_box);
}

#[test]
fn pictures_of_several_parts_are_one_and_skins_leave_nothing_behind() {
    let b = FontBook::new();
    for text in [
        "\u{1f600}",
        "\u{1f44d}\u{1f3fd}",
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
        "\u{1f9d1}\u{1f3fd}\u{200d}\u{1f91d}\u{200d}\u{1f9d1}\u{1f3ff}",
        "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
        "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
        "1\u{fe0f}\u{20e3}",
        "\u{2764}\u{fe0f}",
        "\u{1f1e9}\u{1f1ea}",
    ] {
        assert_eq!(shapes(&b, text), (1, false), "{text}");
        let wide = b.width(&font("arial", 100.0), text);
        assert!((wide - 100.0).abs() < 0.1, "{text}: {wide}");
    }
}

#[test]
fn a_flag_that_is_not_drawn_shows_its_letters_and_leaves_the_next_one_whole() {
    let b = FontBook::new();
    let of = |text: &str| -> Vec<u16> {
        let all = runs(&b, "arial", text);
        all.iter()
            .flat_map(|r| r.glyphs.iter().map(|g| g.id))
            .collect()
    };
    let unknown = "\u{1f1fd}\u{1f1ee}";
    assert_eq!(of(unknown).len(), 2);
    // I and N are the flag of India, and here they belong to two others.
    let next = "\u{1f1f3}\u{1f1f1}";
    let both = of(&format!("{unknown}{next}"));
    assert_eq!(both, [of(unknown), of(next)].concat());
    assert_eq!(of(next).len(), 1);
}

#[test]
fn a_sign_is_a_letter_or_a_picture_as_the_text_says() {
    let b = FontBook::new();
    let face = |text: &str| runs(&b, "arial", text)[0].face;
    let pictures = face("\u{1f600}");
    for c in [
        "\u{2764}", "\u{263a}", "\u{2714}", "\u{260e}", "\u{25b6}", "\u{2605}",
    ] {
        assert_ne!(face(c), pictures, "{c}");
        assert_ne!(face(&format!("{c}\u{fe0e}")), pictures, "{c}");
        if c != "\u{2605}" {
            assert_eq!(face(&format!("{c}\u{fe0f}")), pictures, "{c}");
        }
    }
    assert_eq!(face("\u{2705}"), pictures);
    // Numbers are pictures only as keys.
    assert_ne!(face("1\u{fe0f}"), pictures);
    assert_ne!(face("1"), pictures);
    // Bold pictures would be blots.
    let mut f = font("arial", 16.0);
    (f.weight, f.italic) = (700.0, true);
    let run = &b.runs(&f, "\u{1f600}", [0.0; 2], Color::default())[0];
    assert!(!run.fake_bold && !run.fake_italic);
}

#[test]
fn lines_with_pictures_and_new_scripts_are_as_high_as_elsewhere() {
    let b = FontBook::new();
    // Measured in the usual browser, `sans-serif` at 100 pixels.
    for (text, high) in [
        ("\u{1f600}", 131.5),
        ("\u{2764}\u{fe0f}", 131.5),
        ("\u{1019}\u{1014}", 218.5),
        ("\u{1798}\u{1793}", 198.5),
        ("\u{dc3}\u{dd2}", 146.5),
        ("\u{b38}\u{b2e}", 140.5),
        ("\u{12e8}\u{1230}", 121.0),
        ("\u{712}\u{72b}", 141.0),
        ("Ti\u{1ebf}ng", 115.0),
        ("Z\u{338}\u{322}", 115.0),
    ] {
        let is = line_with(&b, &font("sans-serif", 100.0), text);
        assert!((is - high).abs() <= 1.0, "{text}: {is} for {high}");
    }
}

#[test]
fn broken_and_endless_text_is_shaped_without_harm() {
    let b = FontBook::new();
    let f = font("serif", 16.0);
    for text in [
        format!("a{}", "\u{301}".repeat(3000)),
        "\u{1f468}\u{200d}".repeat(2000),
        "\u{1f1e9}".repeat(2001),
        "\u{202e}\u{202d}\u{2067}".repeat(200) + "abc \u{5d0}",
        "\u{fe0f}\u{200d}\u{1f3fd}\u{e007f}\u{20e3}".into(),
        "\u{1112}".repeat(3000) + &"\u{1161}".repeat(3000),
    ] {
        assert!(b.width(&f, &text).is_finite());
        b.runs(&f, &text, [0.0; 2], Color::default());
        b.borrowed(&f, &text);
    }
}

/// Letters of any kind in any order. How many rounds are gone through can be
/// told from outside, for a long run.
#[test]
fn random_letters_are_shaped_measured_and_drawn_without_harm() {
    const PLACES: &[(u32, u32)] = &[
        (0x20, 0x7f),
        (0xa0, 0x590),
        (0x300, 0x370),
        (0x590, 0x900),
        (0x900, 0xe00),
        (0xe00, 0x1200),
        (0x1100, 0x1400),
        (0x1780, 0x1800),
        (0x1ab0, 0x2100),
        (0x2000, 0x2070),
        (0x2100, 0x2c00),
        (0x3000, 0x3400),
        (0x4e00, 0xa000),
        (0xac00, 0xd7a4),
        (0xfe00, 0xfe10),
        (0x1d400, 0x1d800),
        (0x1f000, 0x1fb00),
        (0x1f1e6, 0x1f200),
        (0x1f3fb, 0x1f400),
        (0xe0000, 0xe0080),
        (0, 0x11_0000),
    ];
    let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok());
    let mut seed = std::env::var("SEED")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(7_u64);
    let mut next = |below: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) as u32 % below
    };
    let mut b = FontBook::new();
    for round in 0..rounds.unwrap_or(300) {
        if round % 500 == 499 {
            b = FontBook::new();
        }
        let mut text = String::new();
        let mut place = PLACES[0];
        for _ in 0..1 + next(40) {
            if next(4) == 0 {
                place = PLACES[next(PLACES.len() as u32) as usize];
            }
            let c = match next(8) {
                0 => [0x200d, 0xfe0f, 0xfe0e, 0x301, 0x200b, 0xad, 0x20, 0x202e][next(8) as usize],
                _ => place.0 + next(place.1 - place.0),
            };
            text.extend(char::from_u32(c));
        }
        let family = ["arial", "serif", "monospace", "times", "sans-serif,:ko"];
        let f = Font {
            weight: [400.0, 700.0][next(2) as usize],
            italic: next(4) == 0,
            letter: [0.0, 1.5][next(2) as usize],
            ..font(family[next(5) as usize], 1.0 + next(60) as f32)
        };
        let wide = b.width(&f, &text);
        assert!(
            wide.is_finite() && wide >= -100.0 * f.size,
            "{text:?}: {wide}"
        );
        b.borrowed(&f, &text);
        b.ink(&f, &text);
        b.runs_along(&f, &text, [0.0; 2], Color::default(), Some(next(2) == 0));
    }
}

#[test]
fn signs_of_ours_come_after_the_faces_that_match_the_text() {
    let mono = bundled::FALLBACK
        .iter()
        .position(|f| std::ptr::eq(f.1, bundled::MONO));
    assert_eq!(mono.map(|i| i + 1), Some(bundled::AFTER_SIGNS));
}

#[test]
#[ignore = "prints how long each packed file takes"]
fn how_long_unpacking_takes() {
    for n in 0..bundled::COUNT {
        let file = bundled::file(n);
        if file.is_packed() {
            let from = std::time::Instant::now();
            let long = (0..5)
                .map(|_| woff::open(file.bytes, 4 << 20).unwrap().len())
                .max();
            println!("unpacked {n}: {:?} for {long:?}", from.elapsed() / 5);
        }
    }
}
