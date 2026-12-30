//! Where lines end in the scripts of the world, compared with what is seen in
//! the usual browser.

use super::*;
use crate::text;

fn parts(text: &str, breaks: Breaks) -> String {
    let style = Style { breaks, ..along() };
    let all = text::split(&Square, &style, text, usize::MAX);
    let mut out = String::new();
    for p in all {
        if p.splits {
            out.push('|');
        }
        out += &text[p.from as usize..p.to as usize];
    }
    out
}

#[test]
fn lines_end_between_words_of_languages_without_spaces() {
    let usual = |t: &str| parts(&t.replace('|', ""), Breaks::Usual);
    for text in [
        "เรา|ทุก|คน|เกิด|มา|อย่าง|อิสระ",
        "ມະນຸດ|ທຸກຄົນ abc",
        "មនុស្ស|ទាំងអស់",
        "လူ|တိုင်း|သည်",
        "འགྲོ་|བ་|མིའི་|རིགས",
        "የሰው፡|ልጅ",
    ] {
        assert_eq!(usual(text), text);
    }
    // A letter with its signs is never parted, however narrow the line is.
    let all = parts("กำลังดี", Breaks::All);
    assert_eq!(all, "กำ|ลั|ง|ดี");
}

#[test]
fn words_that_may_be_parted_anywhere_keep_their_signs() {
    let all = |t: &str| parts(&t.replace('|', ""), Breaks::All);
    for text in ["a|a\u{2010}|a", "あ|い）|あ|（い", "በ፡|በ፡|በ"] {
        assert_eq!(all(text), text);
    }
    assert_eq!(parts("a)", Breaks::Anywhere), "a|)");
}
#[test]
fn phrases_of_japanese_end_after_the_endings_of_words() {
    let style = Style {
        breaks: Breaks::Phrases,
        parting: Some(Rc::new(Parting {
            language: "ja".into(),
            ..Parting::default()
        })),
        ..along()
    };
    let count = |t: &str| {
        let all = text::split(&Square, &style, t, usize::MAX);
        all.iter().filter(|p| p.splits).count()
    };
    assert_eq!(count("東京へ行きましょう。"), 1);
    assert_eq!(count("東京へ\u{a0}行きましょう。"), 0);
}
#[test]
fn javanese_ends_after_any_syllable() {
    let text = "\u{a9b1}|\u{a9a7}\u{a9bc}|\u{a9a4}\u{a9c0}\u{a9b2}";
    assert_eq!(parts(&text.replace('|', ""), Breaks::Usual), text);
}

#[test]
fn korean_ends_at_any_syllable_or_only_at_spaces() {
    let text = "모든인간은 자유 abc한글";
    assert_eq!(parts(text, Breaks::Usual), "모|든|인|간|은 자|유 abc|한|글");
    assert_eq!(parts(text, Breaks::Keep), text);
    // Written in parts it is the same.
    let apart = "\u{1106}\u{1169}\u{1103}\u{1173}\u{11ab}";
    assert_eq!(
        parts(apart, Breaks::Usual),
        "\u{1106}\u{1169}|\u{1103}\u{1173}\u{11ab}"
    );
}

#[test]
fn the_end_of_a_line_of_markup_is_a_space_in_korean() {
    assert_eq!(parts("모든\n인간", Breaks::Usual).matches('\n').count(), 1);
}

#[test]
fn pictures_stand_alone_and_are_not_taken_apart() {
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let flags = "\u{1f1e9}\u{1f1ea}|\u{1f1eb}\u{1f1f7}";
    let usual = |t: &str| parts(&t.replace('|', ""), Breaks::Usual);
    for text in [
        &format!("a|{family}|{family}|b"),
        flags,
        "a|\u{2764}\u{fe0f}|\u{2764}|b\u{2605}c|\u{1f44d}\u{1f3fd}.",
    ] {
        assert_eq!(usual(text), text);
        let all = parts(&text.replace('|', ""), Breaks::All);
        assert_eq!(all.matches(family).count(), text.matches(family).count());
    }
}

#[test]
fn bidi_controls_belong_to_the_logical_text_and_do_not_take_space() {
    let logical = "ab\u{202e}cd\u{202c}\u{2066}e\u{2069}";
    let font = Font {
        letter: 1.0,
        ..Font::default()
    };
    assert_eq!(text::shown(logical, true), "abcde");
    assert_eq!(
        text::width(&Square, &font, logical),
        text::width(&Square, &font, "abcde")
    );
    assert_eq!(logical.chars().count(), 9);
}

#[test]
fn a_reversed_pair_kerns_across_text_nodes_only_when_adjacent() {
    #[derive(Debug)]
    struct Kerning;
    impl Fonts for Kerning {
        fn metrics(&self, font: &Font) -> Metrics {
            Square.metrics(font)
        }
        fn width(&self, font: &Font, text: &str) -> f32 {
            Square.width(font, text) - 2.0 * text.matches("AV").count() as f32
        }
    }
    let mut p = Page::new(block());
    p.flow.fonts = Rc::new(Kerning);
    let span = p.add(p.root, along());
    p.text(span, "X\u{202e}BV");
    p.text(p.root, "A\u{202c}Y");
    let end = p.text(p.root, "Z");
    // The result is X A V B Y Z, with the V two pixels closer to A.
    assert_eq!(p.lines(end)[0][0], 48.0);

    let mut p = Page::new(block());
    p.flow.fonts = Rc::new(Kerning);
    p.text(p.root, "\u{202e}");
    let mut style = along();
    style.padding[3] = Len::Px(3.0);
    let span = p.add(p.root, style);
    let v = p.text(span, "V");
    p.text(p.root, "A\u{202c}");
    assert_eq!(p.lines(v)[0][0], 13.0);
}

#[test]
fn fullwidth_marks_share_space_on_the_correct_side_of_a_range() {
    #[derive(Debug)]
    struct Spaced;
    impl Fonts for Spaced {
        fn metrics(&self, font: &Font) -> Metrics {
            Square.metrics(font)
        }
        fn width(&self, font: &Font, s: &str) -> f32 {
            let width = Square.width(font, s);
            if font.keeps_halves() {
                return width;
            }
            let pairs = s.chars().zip(s.chars().skip(1));
            let n = pairs.filter(|&(a, b)| text::draw_near(a, b)).count();
            width - font.size * 0.5 * n as f32
        }
    }
    let advances = |s: &str, keep: bool, shaped: bool| {
        let mut p = Page::new(block());
        if shaped {
            p.flow.fonts = Rc::new(Spaced);
        }
        let mut style = along();
        if keep {
            Rc::make_mut(&mut style.font).details = Some(Rc::new(FontDetails {
                keeps_halves: true,
                ..FontDetails::default()
            }));
        }
        let id = p.put(p.root, Kind::Text(s.into()), style);
        p.flow.lay_out();
        s.char_indices()
            .map(|(i, c)| {
                let a = i as u32;
                let b = a + c.len_utf8() as u32;
                p.flow.text_boxes(id, a, b)[0].size[0]
            })
            .collect::<Vec<_>>()
    };
    for s in ["》」", "〟：", "〙・", "｠；", "、。"] {
        assert_eq!(advances(s, false, true), [5.0, 10.0], "{s}");
    }
    for s in ["」「", "《《", "・「", "：〘"] {
        assert_eq!(advances(s, false, true), [10.0, 5.0], "{s}");
    }
    assert_eq!(advances("「」", false, true), [10.0, 10.0]);
    assert_eq!(advances("A》》」", false, true), [10.0, 5.0, 5.0, 10.0]);
    assert_eq!(advances("》」", true, true), [10.0, 10.0]);
    let across = |a: &str, b: &str, keep_left: bool| {
        let mut p = Page::new(block());
        p.flow.fonts = Rc::new(Spaced);
        let mut keep = along();
        Rc::make_mut(&mut keep.font).details = Some(Rc::new(FontDetails {
            keeps_halves: true,
            ..FontDetails::default()
        }));
        let (left, right) = if keep_left {
            (keep, along())
        } else {
            (along(), keep)
        };
        p.put(p.root, Kind::Text(a.into()), left);
        let last = p.put(p.root, Kind::Text(b.into()), right);
        p.lines(last)[0][0]
    };
    assert_eq!(across("）", "）", false), 5.0);
    assert_eq!(across("）", "）", true), 10.0);
    assert_eq!(across("（", "（", true), 5.0);
    assert_eq!(across("（", "（", false), 10.0);
    assert_eq!(across("A", "V", true), 10.0);
    // A font without contextual adjustments must keep both widths.
    assert_eq!(advances("》」", false, false), [10.0, 10.0]);
}

#[test]
fn a_word_that_is_cut_keeps_each_letter_with_its_marks() {
    let font = Font {
        size: 10.0,
        ..Font::default()
    };
    let text = "e\u{301}".repeat(10);
    // Here a mark is as wide as a letter.
    let (at, wide) = text::cut(&Square, &font, &text, 55.0);
    assert_eq!((at, wide), (6, 40.0));
    let (at, _) = text::cut(&Square, &font, &text, 5.0);
    assert_eq!(at, 3, "one letter is there at least");
}

#[test]
fn lines_end_around_each_sign_where_they_do_elsewhere() {
    // A line for each pair of letters that a sign was put between in the usual
    // browser. 1: a line may end after it, 2: before it, 3: both.
    let all = include_str!("breaks.txt");
    let mut wrong = Vec::new();
    for line in all.lines() {
        let (around, signs) = line.split_once(' ').unwrap();
        let (a, b) = around.split_at(around.chars().next().unwrap().len_utf8());
        for sign in signs.split(' ') {
            let (which, is) = sign.split_once(':').unwrap();
            let (from, to) = which.split_once('-').unwrap_or((which, which));
            let number = |s| u32::from_str_radix(s, 16).unwrap();
            for c in (number(from)..=number(to)).filter_map(char::from_u32) {
                // Marks, and signs that are not seen but tell something about
                // the text, are no part of this.
                let is_other = matches!(c, '\u{ad}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}')
                    || matches!(
                        c,
                        '\u{201a}' | '\u{201e}' | '\u{2061}'..='\u{206f}' | '\u{3035}'
                    )
                    || matches!(c, '\u{fe20}'..='\u{fe2f}' | '\u{ff9e}'..='\u{ff9f}')
                    // Newer than the table that is used, or only for columns.
                    || matches!(c, '\u{2ffc}'..='\u{2fff}' | '\u{31e4}'..='\u{31e5}' | '\u{31ef}')
                    || matches!(c, '\u{fe10}'..='\u{fe14}');
                if is_other {
                    continue;
                }
                let split = parts(&format!("{a}{c}{b}"), Breaks::Usual);
                let before = split.starts_with(&format!("{a}|"));
                let after = split.ends_with(&format!("|{b}"));
                let ours = u8::from(before) * 2 + u8::from(after);
                if ours.to_string() != is {
                    wrong.push(format!("{a}{:x}{b}:{ours} for {is}", u32::from(c)));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} {wrong:?}", wrong.len());
}

#[test]
fn phrases_with_brackets_quotations_and_small_kana_end_where_they_do_elsewhere() {
    let all = "word–|word
1–|2
他|说|“你|好”|然|后
他|说“iPhone”然|后
他|说|‘你’。
文|字|（か|っ|こ）|で|す
［注］|｛表｝|〖一〗|〝引|用〟|で|す
ﾊ|ﾝ|ｶ|ｸ|ｶ|ﾅ|ﾃﾞ|ｽ｡|ﾃ|ｽ|ﾄ
き|ゃ|っ|と|ー
100％|で|す
￥100|で|す
彼|は|「OK」|と|言|っ|た。
字……|字
日|本|語・|英|語
東|京|～|大|阪";
    for text in all.lines() {
        assert_eq!(parts(&text.replace('|', ""), Breaks::Usual), text);
    }
}
