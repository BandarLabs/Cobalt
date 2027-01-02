use super::web::{Source, Status};
use super::*;

fn font(family: &str, size: f32) -> Font {
    Font {
        family: family.into(),
        size,
        ..Font::default()
    }
}

/// Widths and heights of lines as they were measured in a browser with the
/// same files on a screen of two pixels to one.
static WIDTHS: &str = include_str!("widths.txt");

#[test]
fn spacing_can_measure_four_byte_letters_on_both_sides() {
    let book = FontBook::new();
    let mut shelf = book.shelf.borrow_mut();
    let n = shelf.style(&font("serif", 16.0));
    Rc::get_mut(&mut shelf.styles[n]).unwrap().space_kerns = true;
    for (before, after, text) in [
        (Some('𐐀'), Some('𐐨'), "𐐀 𐐨"),
        (None, Some('é'), " é"),
        (Some('A'), None, "A "),
        (None, None, " "),
    ] {
        let mut expected = shelf.word(n, text).width;
        for c in before.into_iter().chain(after) {
            expected -= shelf.word(n, &c.to_string()).width;
        }
        assert_eq!(shelf.space(n, before, after), expected);
    }
}

#[test]
fn text_is_as_wide_and_lines_as_high_as_elsewhere_with_the_same_files() {
    let b = FontBook::new();
    let mut wrong = String::new();
    for line in WIDTHS.lines() {
        let part: Vec<&str> = line.split('|').collect();
        let f = Font {
            weight: part[2].parse().unwrap(),
            italic: part[3] == "italic",
            ..font(part[0], part[1].parse().unwrap())
        };
        let (width, height): (f32, f32) = (part[5].parse().unwrap(), part[6].parse().unwrap());
        let (w, h) = (b.width(&f, part[4]), line_with(&b, &f, part[4]));
        // Widths there are whole 64ths of a pixel.
        if (w - width).abs() > 0.02 || h != height {
            wrong += &format!("{line}: {w} {h}\n");
        }
    }
    assert_eq!(wrong, "");
}

#[test]
fn packed_text_comes_out_whole_however_it_is_cut() {
    let packed: &[u8] =
        b"\x1b\xd9\x00\x40\x1d\x09\x76\xac\xc9\x68\xe1\xce\xa3\xf0\x35\x48\x08\x0b\x95\xd6\x09\x23\
        \x13\x94\x65\x68\x6e\x6e\x70\xe0\x56\x12\xe6\x91\x16\xd9\x82\x3a\x38\xc7\x4a\x36\x8b\xcd\
        \x32\xf9\xef\x41\xf3\xf5\xd0\x5c\x27\x5c\xb9\x80\x0c\xc6\xab\x26\x74\x13\xa8\x1d\xa6\xfe\
        \x7d\x68\xde\x1f\xb1\x01";
    let text =
        "The information is available. INFORMATION about the language, and different languages: \
                Привет, мир! "
            .repeat(2);
    assert_eq!(brotli::unpack(packed, 1000).unwrap(), text.as_bytes());
    assert_eq!(brotli::unpack(packed, 100), None);
    assert_eq!(brotli::unpack(&packed[..packed.len() - 2], 1000), None);
    let mut decoder = brotli::Decoder::new(1000);
    let mut out = Vec::new();
    for b in packed {
        assert!(!decoder.is_done());
        out.extend(decoder.read(&[*b]).unwrap());
    }
    assert!(decoder.is_done());
    assert_eq!(out, text.as_bytes());
}

static SAMPLE: &[u8] = include_bytes!("sample.woff2");

#[test]
fn outlines_of_a_packed_font_fill_the_boxes_it_gives_for_them() {
    let file = woff::open(SAMPLE, 1 << 20).unwrap();
    let face = ttf_parser::Face::parse(&file, 0).unwrap();
    assert_eq!(face.number_of_glyphs(), 190);
    let mut inks = 0;
    for g in (0..190).map(GlyphId) {
        let mut pen = Pen(PathBuilder::new());
        if face.outline_glyph(g, &mut pen).is_some() {
            let path = pen.0.finish().unwrap().compute_tight_bounds().unwrap();
            let held = face.glyph_bounding_box(g).unwrap();
            assert!((path.left() - f32::from(held.x_min)).abs() < 2.0, "{g:?}");
            assert!((path.bottom() - f32::from(held.y_max)).abs() < 2.0, "{g:?}");
            assert_eq!(face.glyph_hor_side_bearing(g), Some(held.x_min), "{g:?}");
            inks += 1;
        }
    }
    assert_eq!(inks, 172);
}

#[test]
fn broken_fonts_are_refused_or_read_but_never_stop_the_program() {
    let mut seed = 1_u32;
    for _ in 0..400 {
        let mut bytes = SAMPLE.to_vec();
        for _ in 0..3 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (seed >> 8) as usize % if seed & 1 == 0 { 200 } else { bytes.len() };
            bytes[at] ^= 1 << ((seed >> 4) & 7);
        }
        if let Some(file) = woff::open(&bytes, 1 << 20) {
            let _ = File::read(Bytes::Web(file.into()));
        }
    }
    for end in 0..SAMPLE.len().min(300) {
        assert!(woff::open(&SAMPLE[..end], 1 << 20).is_none());
    }
}

fn rule(family: &str, source: Source) -> Rule {
    Rule {
        family: family.into(),
        sources: vec![source],
        ..Rule::default()
    }
}
fn url(s: &str) -> Source {
    Source::Url(s.into())
}

#[test]
fn a_font_of_the_page_is_asked_for_when_its_letters_are_and_then_swapped_in() {
    let b = FontBook::new();
    let letters: Rc<[Span]> = [(0x7c0, 0x7ff)].into();
    let nko = Rule {
        letters: letters.clone(),
        ..rule("mine", url("a"))
    };
    let mut other = rule("mine", url("b"));
    other.letters = [(0x400, 0x4ff)].into();
    b.set_rules(vec![nko.clone(), other]);
    let f = font("Mine, arial", 18.0);
    let text = "ab \u{7d2}\u{7de}\u{7cf} cd";
    b.metrics(&f);
    b.width(&f, "ab");
    assert!(b.take_wanted().is_empty());
    let before = b.width(&f, text);
    assert_eq!(b.status(&nko), Status::Loading);
    let wanted = b.take_wanted();
    assert_eq!(wanted.len(), 1);
    assert_eq!(&*wanted[0], "a");
    assert!(b.take_wanted().is_empty());
    assert!(b.arrived("a", Some(SAMPLE)));
    assert_eq!(b.status(&nko), Status::Loaded);
    assert_ne!(b.width(&f, text), before);
    let runs = b.runs(&f, text, [0.0, 0.0], Color::default());
    assert_eq!(runs.len(), 3);
    assert_ne!(runs[1].face, runs[0].face);
    assert_eq!(runs[2].face, runs[0].face);
    assert!(b.outline(runs[1].face, runs[1].glyphs[0].id).is_some());
    assert_eq!(b.rules_for(&f, text), [0]);
}

#[test]
fn a_font_that_does_not_come_gives_way_to_the_next_source() {
    let b = FontBook::new();
    let mut r = rule("mine", url("a"));
    r.sources.push(url("b"));
    r.sources.push(Source::Local("Arial-BoldMT".into()));
    b.set_rules(vec![r.clone()]);
    let f = font("mine", 16.0);
    for (name, bytes) in [("a", None), ("b", Some(&b"nothing"[..]))] {
        b.width(&f, "Hello");
        assert_eq!(&*b.take_wanted()[0], name);
        assert_eq!(b.status(&r), Status::Loading);
        assert!(b.arrived(name, bytes));
    }
    assert_eq!(b.status(&r), Status::Loaded);
    let bold = Font {
        weight: 700.0,
        ..font("arial", 16.0)
    };
    assert_eq!(b.width(&f, "Hello"), b.width(&bold, "Hello"));
}

#[test]
fn a_rule_may_scale_a_face_and_say_how_high_its_lines_are() {
    let b = FontBook::new();
    b.set_rules(vec![Rule {
        scale: 1.074,
        ascent: Some(0.902),
        descent: Some(0.2248),
        gap: Some(0.0),
        ..rule("fallback", Source::Local("Arial".into()))
    }]);
    let f = font("fallback", 16.0);
    let (w, m) = (b.width(&f, "Hello, World"), b.metrics(&f));
    assert!((w - 93.27).abs() < 0.02, "{w}");
    assert_eq!(m.line, 19.5);
}

#[test]
fn signs_written_as_words_are_not_shown_as_words() {
    let b = FontBook::new();
    let mut r = rule("signs", url("a"));
    r.hides = true;
    b.set_rules(vec![r]);
    let runs = |t: &str| b.runs(&font("signs", 16.0), t, [0.0; 2], Color::default());
    assert!(runs("menu").is_empty());
    b.arrived("a", None);
    assert_eq!(runs("menu").len(), 1);
    // A sign that no face has is nothing, and not a box.
    assert!(runs("\u{f013}").is_empty());
}

#[test]
fn words_written_leftward_stand_in_that_order_and_brackets_turn_around() {
    let b = FontBook::new();
    let f = font("arial", 16.0);
    let glyphs = |t: &str, leftward| {
        let mut out = Vec::new();
        for r in b.runs_along(&f, t, [0.0; 2], Color::default(), leftward) {
            out.extend(r.glyphs.iter().map(|g| (r.at[0] + g.at[0], r.face, g.id)));
        }
        out
    };
    let ids = |t: &str, l| glyphs(t, l).iter().map(|g| g.2).collect::<Vec<_>>();
    let (one, two) = ("\u{5d0}\u{5d1}", "\u{5d2}\u{5d3}");
    let both = ids(&format!("{one} {two}"), None);
    assert_eq!(both, [ids(two, None), ids(one, None)].concat());
    // An English word goes first in a line that goes to the right.
    let mixed = ids(&format!("ab {one} {two}"), None);
    assert_eq!(mixed, [ids("ab", None), both.clone()].concat());
    let mixed = ids(&format!("ab {one}"), Some(true));
    assert_eq!(mixed, [ids(one, None), ids("ab", None)].concat());
    assert_eq!(ids("(ab)", Some(true)), ids("(ab)", None));
    let all = glyphs(&format!("({one})"), None);
    assert!(all.windows(2).all(|w| w[0].0 <= w[1].0), "{all:?}");
    let (open, close) = (ids("(", None), ids(")", None));
    let turned: Vec<u16> = all.iter().map(|g| g.2).collect();
    assert_eq!((turned[0], turned[3]), (open[0], close[0]));
    // Also when it stands alone, as the word before it is in another face.
    let ended = ids(&format!(") {one}"), Some(true));
    assert_eq!(ended, [ids(one, None), open.clone()].concat());
    let forced = ids("\u{202e}abc", Some(true));
    let end = glyphs("\u{202e}abc", Some(true))[0].0;
    assert_eq!(end, 0.0, "what is not seen takes no room");
    assert_eq!(forced, ids("cba", None));
    // Letters that are told to go to the right stand as they are read.
    let straight = ids(&format!("\u{202d}[{one}] {two}"), Some(false));
    let each: Vec<u16> = "[\u{5d0}\u{5d1}]\u{5d2}\u{5d3}"
        .chars()
        .flat_map(|c| ids(c.encode_utf8(&mut [0; 4]), Some(false)))
        .collect();
    assert_eq!(straight, each);
    let positions = |t, way| {
        glyphs(t, way)
            .iter()
            .map(|g| (g.0 * 10.0).round() as i32)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        positions("\u{202e}IIIHHHGGG", Some(true)),
        positions("GGGHHHIII", Some(false))
    );
    // Dots and signs take the room they are measured with either way.
    let gap = |way| glyphs("\u{200f}...", way).last().map(|g| g.0);
    let (to_left, to_right) = (gap(Some(true)), gap(Some(false)));
    assert!((to_left.unwrap() - to_right.unwrap()).abs() < 0.1);
}

#[test]
fn text_for_reading_is_as_wide_and_high_as_in_the_faces_it_stands_for() {
    let b = FontBook::new();
    let text = "The quick brown fox jumps over the lazy dog, and nobody in the office was \
                surprised. 1234567890 Hacker News comments";
    let same = |family: &str, width: f32, line: f32| {
        let f = font(family, 16.0);
        let w = b.width(&f, text);
        // No text is quite as wide as all others together.
        assert!((w - width).abs() < width * 0.015, "{family}: {w}");
        assert_eq!(b.metrics(&f).line, line, "{family}");
        // Painted at the same size as it was measured.
        let runs = b.runs(&f, text, [0.0; 2], Color::default());
        let end = runs[0].at[0] + runs[0].glyphs.last().unwrap().at[0];
        assert!((end + 8.0 - w).abs() < 8.0, "{family}: {end}");
    };
    same("georgia", 865.7, 18.0);
    same("verdana", 998.3, 19.5);
    same("system-ui", 895.4, 19.0);
    same("times", 795.8, 18.5);
    same("serif", 795.8, 18.5);
    same("times new roman", 796.4, 18.5);
    // Without any family that is known.
    same("nobody's", 795.8, 18.5);
    // What the page names after a face that few have is nearer.
    same("cambria, georgia", 865.7, 18.0);
}

#[test]
fn bold_and_slanted_text_is_as_wide_as_in_the_faces_it_stands_for() {
    let b = FontBook::new();
    let text = "She had always meant to go back to the village by the sea, but the years went by \
                and the letters from her brother grew shorter, until one morning in the spring \
                there were none at all.";
    for (family, widths) in [
        ("times", [1153.2, 1230.7, 1157.4]),
        ("georgia", [1269.0, 1477.7, 1299.3]),
        ("palatino", [1275.9, 1315.9, 1156.1]),
        ("verdana", [1481.5, 1647.7, 1484.0]),
        ("system-ui", [1303.5, 1389.7, 1305.9]),
    ] {
        let plain = font(family, 16.0);
        let mut bold = plain.clone();
        bold.weight = 700.0;
        let mut slanted = plain.clone();
        slanted.italic = true;
        for (f, width) in [plain, bold, slanted].iter().zip(widths) {
            let w = b.width(f, text);
            assert!((w - width).abs() < width * 0.013, "{f:?}: {w}");
        }
    }
}

#[test]
fn controls_have_ink_even_in_a_word_in_a_plain_face() {
    let b = FontBook::new();
    let f = font("arial", 24.0);
    for c in ('\0'..='\u{1f}').chain('\u{7f}'..='\u{9f}') {
        let t = c.to_string();
        let runs = b.runs(&f, &t, [0.0; 2], Color::default());
        if matches!(c, '\t' | '\n' | '\r') {
            assert!(runs.is_empty(), "{c:?}");
            continue;
        }
        assert_eq!(runs.len(), 1, "{c:?}");
        assert_eq!(runs[0].glyphs.len(), 1, "{c:?}");
        let path = b.outline(runs[0].face, runs[0].glyphs[0].id).unwrap();
        assert!(path.bounds().width() > 0.0, "{c:?}");
        assert!(b.width(&f, &format!("a{c}b")) > b.width(&f, "ab"), "{c:?}");
    }
}

#[test]
fn letters_no_face_has_leave_a_box_as_wide_as_elsewhere() {
    let b = FontBook::new();
    let f = font("arial", 100.0);
    let close = |t: &str, w: f32| {
        let is = b.width(&f, t);
        assert!((is - w).abs() < 0.1, "{t:?}: {is}");
    };
    close("\u{378}", 75.0);
    // A picture that is newer than the face with the pictures.
    close("\u{1faea}", 100.0);
    // One each, however many letters it is made of.
    close("\u{1faea}\u{1f3fd}", 100.0);
    close("\u{13a0}\u{13a1}", 146.0);
    let runs = b.runs(&f, "a\u{1faea}b", [0.0; 2], Color::default());
    assert_eq!(runs.len(), 3);
    let shape = b.outline(runs[1].face, runs[1].glyphs[0].id).unwrap();
    let bounds = shape.bounds();
    assert!(bounds.left() > 0.0 && bounds.right() < 1.0 && bounds.bottom() == 0.0);
    // A sign that only a missing face knows would say nothing.
    assert!(b
        .runs(&f, "\u{f013}", [0.0; 2], Color::default())
        .is_empty());
}

/// The height of a line, and how much of it is above and below the text's own
/// line, as measured elsewhere on a screen of two pixels to one.
static HEIGHTS: &str = include_str!("heights.txt");

#[test]
fn lines_of_families_that_pages_name_are_as_high_as_those_of_the_real_ones() {
    let b = FontBook::new();
    let mut wrong = String::new();
    for line in HEIGHTS.lines() {
        let (family, rest) = line.split_once('|').unwrap();
        let n: Vec<f32> = rest.split('|').map(|x| x.parse().unwrap()).collect();
        let m = b.metrics(&font(family, n[0]));
        if [m.line, m.ascent, m.descent] != n[1..] {
            wrong += &format!("{line}: {m:?}\n");
        }
    }
    assert_eq!(wrong, "");
}

/// How high a line of this text is that nothing is said about.
fn line_with(b: &FontBook, f: &Font, text: &str) -> f32 {
    let m = b.metrics(f);
    let more = m.line - m.ascent - m.descent;
    let above = more.floor() / 2.0;
    let (up, down) = b.borrowed(f, text).unwrap_or_default();
    up.max(m.ascent + above) + down.max(m.descent + more - above)
}

/// Lines with words that the family has no letters for, at nine sizes.
static BORROWED: &str = include_str!("borrowed.txt");

#[test]
fn letters_of_other_languages_make_lines_as_high_as_elsewhere() {
    let b = FontBook::new();
    let mut wrong = String::new();
    for line in BORROWED.lines() {
        let part: Vec<&str> = line.split('|').collect();
        let sizes = [12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 20.0, 24.0, 32.0];
        for (size, want) in sizes.into_iter().zip(&part[2..]) {
            let f = font(&part[0].to_lowercase(), size);
            let is = line_with(&b, &f, part[1]);
            if (is - want.parse::<f32>().unwrap()).abs() > 0.5 {
                wrong += &format!("{} {} {size}: {is} for {want}\n", part[0], part[1]);
            }
        }
    }
    assert_eq!(wrong, "");
}

#[test]
fn signs_of_buttons_that_no_face_has_are_drawn_within_their_width() {
    let b = FontBook::new();
    let f = font("arial", 10.0);
    for c in "\u{2630}\u{22ee}\u{24d8}\u{2460}\u{24b6}\u{23f8}\u{29c9}".chars() {
        let text = c.to_string();
        let width = b.width(&f, &text);
        let [left, top, right, bottom] = b.ink(&f, &text);
        assert!(left >= 0.0 && right <= width && right > left, "{c}");
        assert!(top > -9.0 && bottom < 1.5 && bottom > top, "{c}");
    }
    let run = &b.runs(&f, "\u{22ee}", [0.0; 2], Color::default())[0];
    let dots = b.outline(run.face, run.glyphs[0].id).unwrap();
    assert!(dots.bounds().width() < 0.15, "it is no box");
}

#[test]
fn a_language_that_has_faces_of_its_own_has_lines_of_their_height() {
    let b = FontBook::new();
    let of = |family: &str| {
        let m = b.metrics(&font(family, 16.0));
        [m.ascent, m.descent, m.line]
    };
    assert_eq!(of("sans-serif,:ja"), [14.0, 2.0, 24.0]);
    assert_eq!(of(",:ja"), [14.0, 2.0, 24.0]);
    assert_eq!(of("sans-serif,:zh"), [17.0, 5.5, 22.5]);
    assert_eq!(of("arial,:ja"), of("arial"));
    assert_eq!(of(""), of("serif"));
    // The same sign comes from a face of the language.
    let high = |family: &str| line_with(&b, &font(family, 16.0), "\u{6f22}");
    assert_eq!((high("arial,:ja"), high("arial,:zh")), (24.0, 22.5));
}

#[test]
fn small_capitals_are_made_of_large_ones_where_a_face_has_none() {
    let b = FontBook::new();
    let mut f = font("arial", 20.0);
    let plain = b.width(&f, "Ab");
    let capitals = b.width(&f, "B");
    f.details = Some(Rc::new(FontDetails {
        features: vec![(*b"smcp", 1)],
        ..FontDetails::default()
    }));
    let runs = b.runs(&f, "Ab", [0.0; 2], Color::default());
    assert_eq!(runs.len(), 2);
    assert!((runs[1].size / runs[0].size - 0.7).abs() < 0.001);
    let more = b.width(&f, "Ab") - plain;
    f.details = None;
    assert!((more - (capitals * 0.7 - b.width(&f, "b"))).abs() < 0.2);
}

fn small_capitals_of(size: f32) -> (FontBook, Font) {
    let mut f = font("arial", size);
    f.details = Some(Rc::new(FontDetails {
        features: vec![(*b"smcp", 1)],
        ..FontDetails::default()
    }));
    (FontBook::new(), f)
}
#[test]
fn small_capitals_have_a_size_in_whole_pixels_of_the_panel() {
    for (size, small) in [(16.0, 11.0), (14.0, 10.0), (13.0, 9.0), (19.0, 13.5)] {
        let (b, f) = small_capitals_of(size);
        let runs = b.runs(&f, "a", [0.0; 2], Color::default());
        assert!((runs[0].size - small).abs() < 0.001, "{size}");
    }
}
#[test]
fn room_between_letters_goes_in_once_for_all_signs_that_make_one_letter() {
    let b = FontBook::new();
    let mut f = font("arial", 16.0);
    f.letter = 10.0;
    let more = |text: &str| kobo_flow::text::width(&b, &f, text) - b.width(&f, text);
    assert_eq!(more("ab c"), 40.0);
    assert_eq!(more("e\u{301}"), 10.0);
    // A letter with a vowel sign, and three letters of which two are one.
    assert_eq!(more("\u{915}\u{93e}"), 10.0);
    assert_eq!(more("\u{915}\u{94d}\u{937}"), 10.0);
}
#[test]
fn letters_of_every_face_are_as_high_as_a_page_asks() {
    let b = FontBook::new();
    let mut f = font("arial", 100.0);
    let usual = b.letters(&f).unwrap()[0];
    let mut set = |letters, share| {
        f.details = Some(Rc::new(FontDetails {
            adjust: Some((letters, share)),
            ..FontDetails::default()
        }));
        let l = b.letters(&f).unwrap();
        (l[0], l[2], b.width(&f, "a"))
    };
    let half = set(Letters::Small, Some(usual / 2.0));
    assert!((half.0 - usual / 2.0).abs() < 0.001);
    assert!((half.2 - 27.8).abs() < 0.1);
    assert!((set(Letters::Small, None).0 - usual).abs() < 0.001);
    assert!((set(Letters::Capital, Some(0.5)).1 - 0.5).abs() < 0.001);
}

#[test]
fn numbers_of_the_oldest_family_are_all_half_as_wide_as_it_is_large() {
    let b = FontBook::new();
    for family in ["times new roman", "serif", "nobody's"] {
        for weight in [400.0, 700.0] {
            let mut f = font(family, 100.0);
            f.weight = weight;
            assert!((b.width(&f, "1984") - 200.0).abs() < 0.01, "{family}");
            assert!((b.width(&f, "1") - 50.0).abs() < 0.01, "{family}");
        }
    }
    // A narrow one stands in the middle.
    let ink = b.ink(&font("serif", 100.0), "1");
    assert!((ink[0] + ink[2] - 50.0).abs() < 8.0, "{ink:?}");
    let mut f = font("serif", 100.0);
    f.details = Some(Rc::new(FontDetails {
        features: vec![(*b"pnum", 1)],
        ..FontDetails::default()
    }));
    assert!(b.width(&f, "1") < 40.0);
    // The others have numbers of their own widths.
    assert!(b.width(&font("georgia", 100.0), "1") < 45.0);
}

#[test]
fn tabular_figures_match_the_same_number_of_ch_units() {
    let book = FontBook::new();
    let f = font("serif", 16.0);
    let ch = book.width(&f, "0");
    for a in '0'..='9' {
        for b in '0'..='9' {
            let pair = format!("{a}{b}");
            assert!((book.width(&f, &pair) - 2.0 * ch).abs() < 0.001, "{pair}");
        }
    }
    assert!((book.width(&f, "123456789012345") - 15.0 * ch).abs() < 0.001);
}

#[test]
fn spaces_that_no_face_has_are_as_wide_as_their_names_say_and_not_seen() {
    let b = FontBook::new();
    let f = font("sans-serif", 120.0);
    let bare = b.width(&f, "ab");
    for (c, wide) in [('\u{200a}', 10.0), ('\u{2009}', 24.0), ('\u{2003}', 120.0)] {
        let width = b.width(&f, &format!("a{c}b"));
        assert!((width - bare - wide).abs() < 1.0, "{c:?}: {width} {bare}");
    }
}

#[test]
fn a_word_without_an_end_is_shaped_in_parts_and_words_do_not_pile_up() {
    let b = FontBook::new();
    let f = font("serif", 20.0);
    let long = "nm".repeat(100_000);
    let one = b.width(&f, &"nm".repeat(500)) / 500.0;
    let all = b.width(&f, &long);
    assert!((all / 100_000.0 - one).abs() < 0.01, "{all} {one}");
    // A sign with all its marks stays in one part.
    let marked = "a\u{301}".repeat(3000);
    let n = b.shelf.borrow_mut().style(&f);
    let mut parts = 0;
    b.shelf.borrow_mut().each_word(n, &marked, |p| {
        let shape::Piece::Word(w) = p else {
            panic!("there is no space in it")
        };
        assert!(!w.parts.is_empty());
        parts += 1;
    });
    assert_eq!(parts, 5);

    let mut words = String::new();
    for i in 0..60_000 {
        words += &format!("w{i:x} ");
    }
    assert!(b.width(&f, &words) > 60_000.0);
    let shelf = b.shelf.borrow();
    let all = shelf.words.iter().chain(&shelf.old_words);
    let kept: usize = all.map(|w| w.len()).sum();
    assert!(kept < 4 * WORDS, "{kept}");
}

#[test]
fn a_word_that_is_in_use_stays_when_others_are_let_go() {
    let b = FontBook::new();
    let f = Font {
        size: 16.0,
        ..Font::default()
    };
    let n = b.shelf.borrow_mut().style(&f);
    let first = b.shelf.borrow_mut().word(n, "evergreen");
    for i in 0..5 * WORDS {
        b.width(&f, &format!("w{i:x}"));
        if i % (WORDS / 2) == 0 {
            let now = b.shelf.borrow_mut().word(n, "evergreen");
            assert!(Rc::ptr_eq(&first, &now), "it was shaped again after {i}");
        }
    }
    let shelf = b.shelf.borrow();
    let is_gone = |all: &[Words]| !all[n].contains_key("w0");
    assert!(is_gone(&shelf.words) && is_gone(&shelf.old_words));
}

mod world;

/// A font with the letter `a` alone, made of two squares: a red one, and one
/// beside it in the color of the text.
fn colored_font() -> Vec<u8> {
    let n =
        |all: &[i32]| -> Vec<u8> { all.iter().flat_map(|n| (*n as u16).to_be_bytes()).collect() };
    let square = |x: i32| {
        let mut g = n(&[1, x, 0, x + 500, 500, 3, 0]);
        g.extend([1u8; 4]);
        g.extend(n(&[x, 500, 0, -500, 0, 0, 500, 0]));
        g
    };
    let glyf = [square(0), square(500)].concat();
    let one = glyf.len() as i32 / 4;
    let mut head = n(&[1, 0, 1, 0, 0, 0, 0x5f0f, 0x3cf5, 0, 1000]);
    head.extend([0; 16]);
    head.extend(n(&[0, 0, 1000, 500, 0, 8, 2, 0, 0]));
    let mut hhea = n(&[1, 0, 800, -200, 0, 1000]);
    hhea.extend([0; 22]);
    hhea.extend(n(&[1]));
    let cmap = [
        n(&[0, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 97, -1, 0, 97, -1]),
        n(&[1 - 97, 1, 0, 0]),
    ];
    let tables: [(&[u8; 4], Vec<u8>); 9] = [
        // One letter of two layers: the second has the color of the text.
        (b"COLR", n(&[0, 1, 0, 14, 0, 20, 2, 1, 0, 2, 1, 0, 2, -1])),
        (
            b"CPAL",
            [n(&[0, 1, 1, 1, 0, 14, 0]), vec![0, 0, 255, 255]].concat(),
        ),
        (b"cmap", cmap.concat()),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", n(&[1000, 0, 0, 0])),
        (b"loca", n(&[0, 0, one, 2 * one])),
        (
            b"maxp",
            n(&[1, 0, 3, 4, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ];
    let mut out = n(&[1, 0, tables.len() as i32, 128, 3, 16]);
    let mut at = 12 + 16 * tables.len();
    for (tag, t) in &tables {
        out.extend(*tag);
        out.extend([0; 4]);
        out.extend((at as u32).to_be_bytes());
        out.extend((t.len() as u32).to_be_bytes());
        at += t.len().next_multiple_of(4);
    }
    for (_, mut t) in tables {
        t.resize(t.len().next_multiple_of(4), 0);
        out.extend(t);
    }
    out
}

#[test]
fn a_letter_with_colors_of_its_own_is_a_drawing_with_them() {
    let b = FontBook::new();
    b.set_rules(vec![rule("mine", url("a"))]);
    let f = font("mine", 20.0);
    b.width(&f, "a");
    assert_eq!(b.take_wanted().len(), 1);
    assert!(b.arrived("a", Some(&colored_font())));
    let ink = Color([1, 2, 3, 255]);
    let runs = b.runs(&f, "a", [0.0, 0.0], ink);
    assert!(b.has_colors(runs[0].face));
    let (svg, to) = b
        .colored(runs[0].face, runs[0].glyphs[0].id, ink)
        .expect("a drawing");
    assert_eq!((to.at, to.size), ([0.0, -0.5], [1.0, 0.5]));
    let (red, own) = (svg.find("rgb(255,0,0)"), svg.find("rgb(1,2,3)"));
    assert!(red.is_some() && red < own, "{svg}");
    // The letters of other faces have none.
    let plain = b.runs(&font("arial", 20.0), "a", [0.0, 0.0], ink);
    assert!(!b.has_colors(plain[0].face));
    assert!(b
        .colored(plain[0].face, plain[0].glyphs[0].id, ink)
        .is_none());
}

#[test]
fn a_broken_font_with_colors_never_stops_the_program() {
    let whole = colored_font();
    for i in 0..whole.len() {
        let mut bytes = whole.clone();
        bytes[i] ^= 0xff;
        let b = FontBook::new();
        b.set_rules(vec![rule("mine", url("a"))]);
        let f = font("mine", 20.0);
        b.width(&f, "a");
        b.arrived("a", Some(&bytes));
        for r in b.runs(&f, "a", [0.0, 0.0], Color::default()) {
            b.colored(r.face, r.glyphs[0].id, r.color);
        }
    }
}

/// Lines as they are measured elsewhere, at 16 pixels: each family, whether it is
/// bold and slanted, and how wide each of [`LINES`] is.
static FULL: &str = include_str!("full.txt");
const LINES: [&str; 3] = [
    "She had always meant to go back to the village by the sea, but the years went by and the \
     letters from her brother grew shorter, until one morning in the spring there were none at all.",
    "THE QUICK BROWN FOX JUMPS",
    "WAVE Today Tomorrow AV To Yes. LT \"Paper\" 11 1971, P. F. Vo Wa Ty r, y. f. it’s A V T o",
];

#[test]
fn each_line_of_a_family_that_is_not_here_is_as_full_as_with_the_real_one() {
    let b = FontBook::new();
    let mut wrong = String::new();
    for line in FULL.lines() {
        let part: Vec<&str> = line.split('|').collect();
        let mut f = font(part[0], 16.0);
        f.weight = part[1].parse().unwrap();
        f.italic = part[2] == "italic";
        // Letters that draw near to each other do so a little differently.
        let near = [0.015, 0.015, 0.04];
        for ((text, want), near) in LINES.iter().zip(&part[3..]).zip(near) {
            let (is, want) = (b.width(&f, text), want.parse::<f32>().unwrap());
            if (is - want).abs() > want * near {
                wrong += &format!("{line}: {is}\n");
            }
        }
    }
    assert_eq!(wrong, "");
}

#[test]
fn letters_stand_in_the_middle_of_the_room_they_have_elsewhere() {
    let b = FontBook::new();
    let f = font("verdana", 100.0);
    let ink = b.ink(&f, "n");
    assert!((b.width(&f, "n") - 63.3).abs() < 0.1);
    assert!((ink[0] + ink[2] - 63.3).abs() < 4.0, "{ink:?}");
    // One with a mark, and two that have grown together, have the same room.
    assert!((b.width(&f, "é") - b.width(&f, "e")).abs() < 0.01);
    let both = b.width(&f, "f") + b.width(&f, "i");
    assert!((b.width(&f, "fi") - both).abs() < 0.01);
}

#[test]
fn letters_of_the_interface_are_set_wider_apart_the_smaller_they_are() {
    let b = FontBook::new();
    for (size, weight, wide) in [
        (11.0, 400.0, 0.5894),
        (16.0, 400.0, 0.564),
        (16.0, 700.0, 0.6079),
        (20.0, 400.0, 0.5479),
        (48.0, 400.0, 0.5342),
        (48.0, 700.0, 0.5835),
    ] {
        let mut f = font("system-ui", size);
        f.weight = weight;
        let is = b.width(&f, "n") / size;
        assert!((is - wide).abs() < 0.0025, "{size} {weight}: {is}");
    }
}

#[test]
fn numbers_line_up_when_a_page_asks_for_it() {
    let b = FontBook::new();
    let mut f = font("system-ui", 100.0);
    assert!(b.width(&f, "1") < b.width(&f, "0") - 5.0);
    f.details = Some(Rc::new(FontDetails {
        features: vec![(*b"tnum", 1)],
        ..FontDetails::default()
    }));
    assert!((b.width(&f, "1") - b.width(&f, "0")).abs() < 0.01);
}

#[test]
fn a_name_that_few_computers_have_gives_way_to_the_next_one() {
    let b = FontBook::new();
    let line = |f: &str| b.metrics(&font(f, 100.0)).line;
    assert_eq!(line("liberation mono, menlo, monospace"), line("menlo"));
    assert_eq!(line("liberation serif, georgia"), line("georgia"));
    // Alone it still says what the letters are to look like.
    assert_eq!(line("liberation mono"), line("courier new"));
}

#[test]
fn bold_lines_are_as_high_as_in_the_real_family() {
    let b = FontBook::new();
    let mut f = font("helvetica neue", 100.0);
    let upright = b.metrics(&f);
    f.weight = 700.0;
    let bold = b.metrics(&f);
    assert_eq!([upright.ascent, upright.descent], [95.0, 21.5]);
    assert_eq!([bold.ascent, bold.descent], [97.5, 21.5]);
}

#[test]
fn signs_that_no_family_has_take_the_room_they_have_elsewhere() {
    let b = FontBook::new();
    let of = |family: &str, sign: &str| {
        let f = font(family, 100.0);
        (
            b.width(&f, sign),
            line_with(&b, &f, sign) - b.metrics(&f).line,
        )
    };
    assert_eq!(of("arial", "↩").0, 100.0);
    assert_eq!(of("georgia", "✓").0, 76.3);
    // The family of the interface has most of them itself.
    assert_eq!(of("system-ui", "→").0, 88.8);
    assert_eq!(of("system-ui", "↗"), (74.4, 0.0));
    // The faces they come from have high lines.
    assert_eq!(of("arial", "⇒"), (92.0, 35.0));
    assert_eq!(of("arial", "✓").1, 0.0);
    // Where all letters are equally wide, so are signs.
    assert_eq!(of("menlo", "↩").0, of("menlo", "a").0);
}
#[test]
fn a_font_of_the_page_stands_for_a_kind_of_fonts_only_in_quotes() {
    let b = FontBook::new();
    b.set_rules(vec![rule("serif", url("a"))]);
    assert_eq!(b.rules_for(&font("serif", 18.0), "a"), [0; 0]);
    assert_eq!(b.rules_for(&font("\"Serif\"", 18.0), "a"), [0]);
    b.set_rules(vec![rule("generic(kai)", url("a"))]);
    assert_eq!(b.rules_for(&font("generic(kai)", 18.0), "a"), [0; 0]);
}
