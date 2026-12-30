//! Small text above words.

use super::*;

fn letters(size: f32) -> Rc<Font> {
    Rc::new(Font {
        size,
        ..Font::default()
    })
}
/// Text, words with small text above them, and more text. Each letter of the
/// first is 10 wide and each of the small ones 5.
fn page(look: Style, [before, words, small, after]: [&str; 4]) -> (Page, [Id; 4]) {
    let mut p = Page::new(Style {
        size: [Len::Px(1000.0), Len::Auto],
        ..block()
    });
    let first = p.text(p.root, before);
    let pair = p.add(p.root, look.clone());
    let words = p.put(pair, Kind::Text(words.into()), look.clone());
    let above = Style {
        display: Display::RubyText,
        font: letters(5.0),
        ..look.clone()
    };
    let above = p.add(pair, above);
    let small = p.put(
        above,
        Kind::Text(small.into()),
        Style {
            font: letters(5.0),
            ..look
        },
    );
    let last = p.text(p.root, after);
    (p, [first, words, small, last])
}

#[test]
fn small_text_goes_over_the_blanks_beside_its_words() {
    let look = Style {
        ruby_overhang: RubyOverhang::Spaces,
        ruby_align: TextAlign::Center,
        ..along()
    };
    let texts = ["あ\u{3000}", "あ", "ああああああ", "\u{3000}あ"];
    let (mut p, [first, words, small, last]) = page(look, texts);
    assert_eq!(p.lines(first)[0][0], 0.0);
    // Ten on either side of the words are over the blanks there.
    assert_eq!(p.lines(small)[0][0], 10.0);
    assert_eq!(p.lines(words)[0][0], 20.0);
    assert_eq!(p.lines(last)[0][0], 30.0);
}
#[test]
fn small_text_that_begins_with_its_words_goes_on_only_after_them() {
    let look = Style {
        ruby_overhang: RubyOverhang::Spaces,
        ruby_align: TextAlign::Start,
        ..along()
    };
    let texts = ["あ\u{3000}", "あ", "ああああああ", "\u{3000}あ"];
    let (mut p, [_, words, small, last]) = page(look, texts);
    assert_eq!(p.lines(small)[0][0], 20.0);
    assert_eq!(p.lines(words)[0][0], 20.0);
    // Of the twenty there is a blank for ten.
    assert_eq!(p.lines(last)[0][0], 40.0);
}
#[test]
fn small_text_stands_below_its_words_where_the_page_says_so() {
    let look = Style {
        ruby_under: true,
        ..along()
    };
    let (mut p, [first, words, small, _]) = page(look, ["a", "bb", "cc", "d"]);
    let [first, words, small] = [first, words, small].map(|t| p.lines(t)[0][1]);
    assert_eq!(first, words);
    assert!(small > words);
}
