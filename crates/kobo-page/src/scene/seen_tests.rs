//! What small pages look like, by the grey of single places.

use crate::live::{LivePage, Options};
use kobo_paint::raster::{raster, Window};
use kobo_paint::scene::Item;
use kobo_paint::FontBook;
use std::rc::Rc;

const SIZE: [u32; 2] = [300, 200];

thread_local! {
    /// The letters of a scene are those of the book it was made with.
    static BOOK: Rc<FontBook> = Rc::new(FontBook::new());
}
fn page_of(html: &str) -> LivePage {
    let options = Options {
        width: SIZE[0],
        height: SIZE[1],
        book: Some(BOOK.with(Rc::clone)),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://a.test/", options, net);
    p.read(
        &("<!DOCTYPE html><style>body{margin:0;font:20px/20px serif}</style>".to_string() + html),
    );
    p.end();
    p
}
struct Seen(Vec<u8>);
impl Seen {
    fn of(html: &str) -> Seen {
        Seen::at(html, 0.0)
    }
    /// With the page moved up by so much.
    fn at(html: &str, top: f32) -> Seen {
        Seen::drawn(&page_of(html).scene().expect("a page"), top)
    }
    fn drawn(s: &kobo_paint::Scene, top: f32) -> Seen {
        let window = Window {
            top,
            width: SIZE[0],
            height: SIZE[1],
            scale: 1.0,
            fixed: true,
            stuck: true,
            color: false,
        };
        Seen(BOOK.with(|b| raster(s, b, window)).data)
    }
    fn grey(&self, x: usize, y: usize) -> u8 {
        self.0[y * SIZE[0] as usize + x]
    }
    /// How many places in a part of the picture are not white.
    fn ink(&self, [x, y, w, h]: [usize; 4]) -> usize {
        let row = |y| (x..x + w).filter(move |x| self.grey(*x, y) < 200).count();
        (y..y + h).map(row).sum()
    }
}
/// The drawings of a page, with those that boxes are cut by.
fn drawings(html: &str) -> Vec<String> {
    let s = page_of(html).scene().expect("a page");
    let mut out = Vec::new();
    let mut add = |i: &Item| {
        if let Item::Drawing { svg, .. } = i {
            out.push(svg.to_string());
        }
    };
    for i in s.items.iter() {
        add(i);
        if let Item::Push(l) = i {
            l.mask.iter().flat_map(|m| m.iter()).for_each(&mut add);
        }
    }
    out
}
fn near(a: u8, b: u8) -> bool {
    a.abs_diff(b) < 4
}

#[test]
fn a_gradient_may_begin_at_a_nought_without_a_unit() {
    let s = Seen::of(
        "<div style='width:40px;height:40px;background:conic-gradient(#000 0 50%,#fff 0)'>",
    );
    assert_eq!((s.grey(30, 20), s.grey(10, 20)), (0, 255));
}
#[test]
fn a_color_may_be_made_out_of_another_one() {
    let s = Seen::of(
        "<style>div{width:40px;height:20px;--c:#808080}</style>
         <div style='background:rgb(from #808080 r g b / 50%)'></div>
         <div style='background:hsl(from var(--c) h s 25%)'></div>
         <div style='background:oklch(from var(--c) 0 0 h)'></div>",
    );
    assert!(near(s.grey(20, 10), 192), "{}", s.grey(20, 10));
    assert!(near(s.grey(20, 30), 64), "{}", s.grey(20, 30));
    assert_eq!(s.grey(20, 50), 0);
}
#[test]
fn the_mark_of_an_item_has_its_own_color_size_and_words() {
    let list = |css: &str| {
        Seen::of(&format!(
            "<style>ul{{margin:0;padding-left:100px}} {css}</style><ul><li>word</ul>"
        ))
    };
    let mark = [0, 0, 98, 20];
    let usual = list("").ink(mark);
    assert!(usual > 0);
    assert!(list("li::marker{font-size:30px}").ink([0, 0, 98, 40]) > usual);
    assert!(list("li::marker{content:'abcd '}").ink(mark) > 2 * usual);
    assert_eq!(list("li::marker{content:none}").ink(mark), 0);
    assert_eq!(list("li::marker{color:#fff}").ink(mark), 0);
    assert!(list("li::marker{color:#fff}").ink([100, 0, 60, 20]) > 0);
}
#[test]
fn masks_can_be_taken_from_each_other() {
    let s = Seen::of(
        "<div style='width:40px;height:40px;background:#000;mask-composite:exclude;
         mask:linear-gradient(#000,#000) 10px 10px/20px 20px no-repeat exclude,
         linear-gradient(#000,#000)'>",
    );
    assert_eq!((s.grey(5, 20), s.grey(20, 20)), (0, 255));
}
#[test]
fn there_is_a_line_between_columns_and_a_paragraph_goes_on_in_the_next() {
    let s = Seen::of(
        "<div style='columns:2;width:200px;column-gap:20px;column-rule:4px solid #000'>
         one two three four five six seven eight nine ten eleven twelve</div>",
    );
    assert_eq!((s.grey(100, 5), s.grey(92, 5)), (0, 255));
    assert!(s.ink([110, 0, 90, 20]) > 50);
}
#[test]
fn there_are_lines_in_the_gaps_of_a_grid_but_not_behind_what_stands_on_them() {
    let grid = |css: &str| {
        Seen::of(&format!(
            "<style>#g{{display:grid;grid-template:40px 40px / 40px 40px 40px;gap:20px;
             width:160px;rule:4px solid #000;{css}}}</style>
             <div id=g><i style='grid-column:span 2'></i><i></i><i></i><i></i><i></i></div>"
        ))
    };
    let s = grid("");
    // Between the first two columns, above and below the line between the rows.
    assert_eq!((s.grey(50, 20), s.grey(50, 80)), (255, 0));
    assert_eq!((s.grey(110, 20), s.grey(110, 80)), (0, 0));
    assert_eq!((s.grey(20, 50), s.grey(130, 50)), (0, 0));
    assert_eq!((s.grey(105, 20), s.grey(20, 45)), (255, 255));
    // It goes on over the other one, or stops there.
    let s = grid("row-rule-style:none");
    assert_eq!((s.grey(110, 50), s.grey(50, 55)), (0, 255));
    let s = grid("row-rule-style:none;rule-break:intersection");
    assert_eq!((s.grey(110, 50), s.grey(110, 70)), (255, 0));
    let s = grid("rule-break:none");
    assert_eq!(s.grey(50, 20), 0);
    let s = grid("row-rule-style:none;rule-inset:10px");
    assert_eq!((s.grey(110, 5), s.grey(110, 15)), (255, 0));
    let s = grid("direction:rtl;row-rule-style:none;column-rule-color:#000, #fff");
    assert_eq!((s.grey(50, 80), s.grey(110, 80)), (255, 0));
}
#[test]
fn there_are_lines_between_the_items_of_a_flexible_box_and_between_its_lines() {
    let s = Seen::of(
        "<style>#f{display:flex;flex-wrap:wrap;gap:20px;width:160px;rule:4px solid #000}
         i{width:40px;height:40px} i:last-child{width:100px}</style>
         <div id=f><i></i><i></i><i></i><i></i><i></i></div>",
    );
    assert_eq!((s.grey(50, 20), s.grey(110, 20)), (0, 0));
    assert_eq!((s.grey(50, 80), s.grey(110, 80)), (0, 255));
    assert_eq!((s.grey(20, 50), s.grey(110, 50)), (0, 0));
    assert_eq!((s.grey(50, 43), s.grey(20, 20)), (255, 255));
}
#[test]
fn boxes_and_backgrounds_are_mixed_with_what_is_below_them() {
    let of = |mode: &str| {
        let s = Seen::of(&format!(
            "<div style='background:#808080;width:40px;height:40px'>
             <div style='mix-blend-mode:{mode};background:#404040;height:20px'></div></div>
             <div style='height:20px;background:linear-gradient(#404040,#404040),#808080;
             background-blend-mode:{mode}'></div>"
        ));
        (s.grey(20, 10), s.grey(20, 50))
    };
    for (mode, grey) in [
        ("multiply", 32),
        ("screen", 160),
        ("difference", 64),
        ("darken", 64),
    ] {
        let (a, b) = of(mode);
        assert!(
            near(a, grey) && near(b, grey),
            "{mode}: {a} and {b}, not {grey}"
        );
    }
}
/// The pieces of many maps are added to each other, in a box of their own. On
/// white paper there would be nothing left of them.
#[test]
fn nothing_mixes_with_what_is_behind_the_box_that_keeps_it() {
    let of = |around: &str| {
        let s = Seen::of(&format!(
            "<div style='background:#fff;width:40px;height:40px'><div style='{around}'>
             <img style='mix-blend-mode:plus-lighter;background:#404040;width:40px;height:40px;
             display:block'></div></div>"
        ));
        s.grey(20, 20)
    };
    assert_eq!(of(""), 255);
    for around in [
        "position:relative;z-index:1",
        "transform:translate(0,0)",
        "isolation:isolate",
        "opacity:0.999",
    ] {
        assert!(near(of(around), 64), "{around}: {}", of(around));
    }
}
#[test]
fn what_lies_beyond_a_contained_box_is_not_seen() {
    for (css, is_cut) in [("contain:paint", true), ("contain:layout", false)] {
        let s = Seen::of(&format!(
            "<div style='width:40px;height:20px;{css}'>
             <div style='width:40px;height:60px;background:#000'></div></div>"
        ));
        assert_eq!(s.grey(20, 10), 0, "{css}");
        assert_eq!(s.grey(20, 40) == 255, is_cut, "{css}");
    }
}
#[test]
fn a_box_is_on_top_with_a_number_of_any_length() {
    for z in ["999999999999", "calc(999999999999)", "2147483647", "5"] {
        let s = Seen::of(&format!(
            "<style>div{{position:absolute;width:40px;height:40px}}</style>
             <div style='background:#000;z-index:{z}'></div>
             <div style='background:#fff;z-index:4'></div>"
        ));
        assert_eq!(s.grey(20, 20), 0, "{z}");
    }
}
/// Questions about cookies are asked over the page that they are about.
#[test]
fn the_page_is_seen_through_a_frame_as_far_as_its_document_lets_it() {
    let of = |style: &str| {
        let mut p = page_of(&format!(
            "<div style='background:#646464;width:40px;height:40px'><iframe srcdoc='<style>{style}
             i{{display:block;width:9px;height:9px;background:#000}}</style><i></i>'
             style='border:0;width:40px;height:40px;display:block'></iframe></div>"
        ));
        p.run(std::time::Duration::from_millis(50));
        let s = Seen::drawn(&p.scene().expect("a page"), 0.0);
        assert_eq!(s.grey(12, 12), 0, "the frame is not there");
        s.grey(30, 30)
    };
    assert_eq!(of(""), 100);
    let dimmed = of("body{background:rgba(0,0,0,.5)}");
    assert!(near(dimmed, 50), "{dimmed}");
    assert_eq!(of("body{background:#fff}"), 255);
    assert_eq!(of("html{color-scheme:dark}"), 255);
}
#[test]
fn a_background_may_stay_in_place_while_the_page_goes_by() {
    let html =
        "<div style='height:900px;background:linear-gradient(#000 100px,#fff 0) fixed'></div>";
    for top in [0.0, 300.0] {
        let s = Seen::at(html, top);
        assert_eq!((s.grey(20, 50), s.grey(20, 150)), (0, 255), "at {top}");
    }
}
#[test]
fn letters_have_a_line_around_them_and_a_first_line_of_another_color() {
    let of = |css: &str| {
        let s = Seen::of(&format!(
            "<style>p{{margin:0;width:60px;{css}</style><p>one two three"
        ));
        (s.ink([0, 0, 60, 20]), s.ink([0, 20, 60, 20]))
    };
    let usual = of("}");
    assert!(of("-webkit-text-stroke:2px #000}").0 > usual.0);
    let first = of("} p::first-line{color:#fff}");
    assert_eq!(first, (0, usual.1));
    // White letters are only seen on the ground they were given.
    let ground = of("} p::first-line{color:#fff;background:#000}").0;
    assert!(ground > 600 - 3 * usual.0 && ground < 1200, "{ground}");
    // The color of a fill that is the one of the text is so further in too.
    let inner = of("-webkit-text-fill-color:currentcolor;color:#fff} p{color:#fff}");
    assert_eq!(inner, (0, 0));
}
#[test]
fn lengths_and_letters_grow_with_zoom_and_do_so_once() {
    let s = Seen::of(
        "<div style='zoom:2'><div style='width:20px;height:2em;background:#000'></div></div>",
    );
    assert_eq!(
        (s.grey(39, 70), s.grey(41, 70), s.grey(20, 81)),
        (0, 255, 255)
    );
}
#[test]
fn a_formula_is_laid_out_and_its_source_is_not_shown() {
    let s = Seen::of(
        "<math><semantics><mfrac><mi>a</mi><mi>b</mi></mfrac>
         <annotation>\\frac{a}{b} and more</annotation></semantics></math>",
    );
    // One over the other, with a line between, and nothing beside them.
    let rows: Vec<bool> = (0..60).map(|y| s.ink([0, y, 60, 1]) > 0).collect();
    let runs = rows.windows(2).filter(|w| !w[0] && w[1]).count() + usize::from(rows[0]);
    assert_eq!(runs, 3);
    assert_eq!(s.ink([60, 0, 240, 60]), 0);
}
#[test]
fn a_box_that_scrolls_stops_where_its_parts_want_it_to() {
    let s = |kind: &str| {
        Seen::of(&format!(
            "<style>#d{{width:100px;height:100px;overflow:auto;scroll-snap-type:{kind}}}
             i{{display:block;height:100px;background:#000;scroll-snap-align:start}}
             i:first-child{{background:#fff}}</style><div id=d><i></i><i></i><i></i></div>
             <script>d.scrollTop=70</script>"
        ))
    };
    assert_eq!(s("none").grey(50, 10), 255);
    assert_eq!(s("y mandatory").grey(50, 10), 0);
}
#[test]
fn a_box_is_cut_by_a_shape_or_a_mask_of_a_drawing_and_stays_whole_without_one() {
    let of = |style: &str| {
        let html = format!(
            "<svg style='display:none'><clipPath id=c><circle r=7 /></clipPath>
             <mask id=m><path d='M1 2h3'/></mask></svg>
             <div style='width:40px;height:40px;background:#000;{style}'></div>"
        );
        assert_eq!(Seen::of(&html).0.len(), 60_000);
        drawings(&html)
    };
    let cut = of("clip-path:url(#c)").join("");
    assert!(
        cut.contains("clip-path=\"url(#c)\"") && cut.contains("r=\"7\""),
        "{cut}"
    );
    let mask = of("mask:url(#m)").join("");
    assert!(
        mask.contains("mask=\"url(#m)\"") && mask.contains("M1 2h3"),
        "{mask}"
    );
    // What is not there takes nothing away.
    for style in ["clip-path:url(#x)", "mask:url(#x)", "mask:url(#c)"] {
        assert!(of(style).is_empty());
        let box_ = format!("<div style='width:40px;height:40px;background:#000;{style}'></div>");
        assert_eq!(Seen::of(&box_).grey(20, 20), 0, "{style}");
    }
}
#[test]
fn a_part_of_a_drawing_is_masked_and_html_in_one_can_be_read() {
    let all = drawings(
        "<svg><mask id=m><path d='M1 2h3'/></mask><rect width=4 height=4 mask='url(#m)'/></svg>
         <svg><foreignObject x=5 y=6 width=200 height=40><div style='background:#abcdef'>Some <b>bold</b> words</div>
         </foreignObject></svg>",
    );
    assert!(all[0].contains("mask=\"url(#m)\""), "{}", all[0]);
    assert!(
        all[1].contains("<text") && all[1].contains("bold"),
        "{}",
        all[1]
    );
    assert!(!all[1].contains("foreignObject"), "{}", all[1]);
    // What is behind the words hides the lines of the drawing there.
    let ground = "width=\"200\"";
    let at = all[1].find("rgb(171,205,239)");
    assert!(
        all[1].contains(ground) && at < all[1].find("<text"),
        "{}",
        all[1]
    );
    assert!(at.is_some(), "{}", all[1]);
}
#[test]
fn what_moves_in_a_drawing_is_shown_as_it_ends() {
    let of = |inner: &str| {
        drawings(&format!(
            "<svg><rect width=9 height=9 opacity=0>{inner}</rect></svg>"
        ))
        .join("")
    };
    let ends = of("<animate attributeName=opacity values='0;.5;1' dur=1s fill=freeze />");
    assert!(
        ends.contains("opacity=\"1\"") && !ends.contains("opacity=\"0\""),
        "{ends}"
    );
    assert!(!ends.contains("<animate"), "{ends}");
    let there = drawings(
        "<svg><rect id=a width=9 height=9 opacity=0 />
         <animate href='#a' attributeName=opacity to=1 dur=1s fill=freeze /></svg>",
    );
    assert!(there[0].contains("opacity=\"1\""), "{}", there[0]);
    let set = of("<set attributeName=opacity to=.7 begin=1s />");
    assert!(
        set.contains("opacity=\".7\"") || set.contains("opacity=\"0.7\""),
        "{set}"
    );
}
#[test]
fn letters_without_a_color_show_the_background_of_their_box() {
    for style in ["color:transparent", "-webkit-text-fill-color:transparent"] {
        let s = Seen::of(&format!(
            "<div style='background:linear-gradient(90deg,#000,#444);background-clip:text;{style}'>
             Some words</div>"
        ));
        assert!(s.ink([0, 0, 100, 20]) > 100, "{style}");
        assert_eq!(s.ink([200, 0, 100, 20]), 0, "{style}");
    }
}
#[test]
fn lines_that_run_downwards_stand_beside_each_other_with_letters_upright() {
    let of = |css: &str, words: &str| {
        Seen::of(&format!(
            "<div style='writing-mode:vertical-rl;height:60px;width:60px;{css}'>{words}</div>"
        ))
    };
    // Three lines, each as wide as a line is high, from the right.
    let s = of(
        "",
        "\u{65e5}\u{65e5}\u{65e5}<b>\u{65e5}\u{65e5}\u{65e5}</b>\u{65e5}",
    );
    for x in [40, 20, 0] {
        assert!(s.ink([x, 0, 20, 20]) > 40, "at {x}");
    }
    assert!(s.ink([20, 40, 20, 20]) > 40);
    assert_eq!(s.ink([0, 20, 20, 40]), 0);
    // Two numbers stand in the room of one sign.
    let two = "<span style='text-combine-upright:all'>12</span>\u{65e5}";
    assert!(of("", two).ink([40, 20, 20, 20]) > 40);
    assert_eq!(of("", two).ink([40, 42, 20, 18]), 0);
    // A thin letter that stands is higher than it is wide, and one that lies
    // is not.
    let wide = |s: &Seen| (40..60).filter(|&x| s.ink([x, 0, 1, 30]) > 0).count();
    assert!(wide(&of("", "l")) > 2 * wide(&of("text-orientation:upright", "l")));
}
#[test]
fn marks_stand_over_letters_and_make_room_for_themselves() {
    let of = |css: &str| {
        let s = Seen::of(&format!(
            "<style>p{{margin:0;line-height:24px;{css}}}</style><p>nnn.<p>x"
        ));
        let rows: Vec<usize> = (0..60).filter(|&y| s.ink([0, y, 60, 1]) > 0).collect();
        (rows[0], s.ink([0, 0, 60, 60]))
    };
    let (first, ink) = of("");
    let marked = of("text-emphasis:circle");
    assert!(marked.0 < first && marked.1 > ink, "{marked:?}");
    let below = of("text-emphasis:circle;text-emphasis-position:under right");
    assert!(below.0 == first && below.1 > ink, "{below:?}");
}
#[test]
fn room_on_a_line_goes_where_the_page_wants_it() {
    let of = |css: &str| {
        let s = Seen::of(&format!(
            "<div style='width:100px;text-align:justify;{css}'>nnn nnn nnnnnnnnn</div>"
        ));
        // The widest gap between letters.
        let dark: Vec<usize> = (0..100).filter(|&x| s.ink([x, 0, 1, 20]) > 0).collect();
        let gap = dark.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
        (gap, dark[dark.len() - 1])
    };
    let (usual, none) = (of(""), of("text-justify:none"));
    let letters = of("text-justify:inter-character");
    assert!(
        usual.1 > 95 && letters.1 > 95 && none.1 < 90,
        "{usual:?} {letters:?} {none:?}"
    );
    assert!(letters.0 < usual.0 && letters.0 > none.0);
}
#[test]
fn a_paragraph_that_goes_by_its_own_letters_begins_at_their_side() {
    let of = |words: &str| {
        let s = Seen::of(&format!(
            "<div style='unicode-bidi:plaintext'>{words}</div>"
        ));
        (s.ink([0, 0, 100, 20]) > 0, s.ink([200, 0, 100, 20]) > 0)
    };
    assert_eq!(of("abc"), (true, false));
    assert_eq!(of("\u{5e9}\u{5dc}\u{5d5}\u{5dd}"), (false, true));
}

#[test]
fn the_button_of_a_field_for_files_looks_as_the_page_says() {
    let s = Seen::of(
        "<style>::file-selector-button{background:#000;color:#000;border:0;\
         border-radius:0;padding:10px;margin:0 30px 0 5px}</style>\
         <input type=file style='display:block;font:16px/20px serif'>",
    );
    assert!(s.grey(2, 20) > 250, "before it is its margin");
    assert_eq!(s.grey(10, 5), 0);
    assert_eq!(s.grey(10, 35), 0, "its padding makes the field higher");
    let old = Seen::of(
        "<style>::-webkit-file-upload-button{background:#000;border:0}</style>\
         <input type=file style='display:block'>",
    );
    assert_eq!(old.grey(2, 12), 0, "the older name is for the same");
}

#[test]
fn words_in_an_empty_field_have_the_ground_the_page_gives_them() {
    let html = |v: &str| {
        format!(
            "<style>::placeholder{{background:#000;color:#000}}</style>\
             <input value='{v}' placeholder=a style='display:block;border:0;width:100px;padding:5px'>"
        )
    };
    assert_eq!(Seen::of(&html("")).grey(80, 12), 0);
    assert!(Seen::of(&html("x")).grey(80, 12) > 250);
}

#[test]
fn the_corner_of_a_large_field_is_marked_unless_it_keeps_its_size() {
    let of = |how: &str| drawings(&format!("<textarea style='{how}'></textarea>")).len();
    assert_eq!(of(""), 1);
    assert_eq!(of("resize:none"), 0);
}

#[test]
fn a_line_that_does_not_grow_with_its_drawing_is_as_wide_as_it_says() {
    let all = drawings(
        "<svg width=100 height=100 viewBox='0 0 10 10'><g stroke-width=4>\
         <path d='M0 5h10' stroke='#000' vector-effect='non-scaling-stroke'/></g></svg>",
    );
    assert!(all[0].contains("stroke-width=\"0.4\""), "{}", all[0]);
    // Pulled out of shape, as small charts are: the line is drawn as it is on
    // the screen, 20 times as wide and 5 times as high, and put back.
    let all = drawings(
        "<svg width=200 height=50 viewBox='0 0 10 10' preserveAspectRatio=none>\
         <g transform='translate(1 0)'><path d='M0 5H4V10' stroke-width=4 \
         vector-effect='non-scaling-stroke'/></g></svg>",
    );
    let svg = &all[0];
    assert!(
        svg.contains("d=\"M20.00 25.00L100.00 25.00L100.00 50.00\""),
        "{svg}"
    );
    assert!(svg.contains("matrix(0.05,0,0,0.2,-1,0)"), "{svg}");
    assert!(svg.contains("stroke-width=\"4\""), "{svg}");
}

#[test]
fn a_drawing_that_shows_what_reaches_past_its_box_is_painted_with_room_for_it() {
    let line = |style: &str| {
        let html = format!(
            "<svg style='position:absolute;left:50px;top:50px;{style}' width=40 height=40>\
             <path d='M0 0L40 40' stroke='#000' stroke-width=8 /></svg>"
        );
        let s = page_of(&html).scene().expect("a page");
        let found = s.items.iter().find_map(|i| match i {
            Item::Drawing { svg, to, .. } => Some((svg.to_string(), *to)),
            _ => None,
        });
        found.expect("a drawing")
    };
    let (svg, to) = line("");
    assert_eq!((to.at, to.size), ([50.0; 2], [40.0; 2]));
    assert_eq!(svg.matches("<svg").count(), 1, "{svg}");
    // The place on the screen is the same, and there is more around it.
    let (svg, to) = line("overflow:visible");
    let room = 50.0 - to.at[0];
    assert!((4.0..60.0).contains(&room), "{room}");
    assert_eq!((to.at, to.size), ([50.0 - room; 2], [40.0 + 2.0 * room; 2]));
    assert!(
        svg.contains(&format!("<svg x=\"{room}\" y=\"{room}\"")),
        "{svg}"
    );
}

#[test]
fn a_filter_of_the_page_changes_colors_and_edges() {
    let of = |filter: &str| {
        Seen::of(&format!(
            "<svg width=0 height=0 style='position:absolute'>\
             <filter id=f color-interpolation-filters=sRGB>{filter}</filter></svg>\
             <div style='width:50px;height:50px;background:#000;filter:url(#f)'></div>"
        ))
    };
    let turned = "<feColorMatrix values='-1 0 0 0 1 0 -1 0 0 1 0 0 -1 0 1 0 0 0 1 0'/>";
    assert_eq!(of(turned).grey(25, 25), 255);
    let soft = of("<feGaussianBlur stdDeviation=5 />");
    assert!((60..200).contains(&soft.grey(50, 25)));
    let table = "<feComponentTransfer><feFuncR type=table tableValues='.5 1'/>\
                 <feFuncG type=table tableValues='.5 1'/><feFuncB type=table tableValues='.5 1'/>\
                 </feComponentTransfer>";
    assert!(near(of(table).grey(25, 25), 128));
    // One that needs what is not done here changes nothing.
    assert_eq!(of("<feTurbulence/><feComposite/>").grey(25, 25), 0);
}

#[test]
fn a_page_turned_dark_and_its_pictures_turned_back_keep_their_greys() {
    let s = Seen::of(
        "<div style='width:50px;height:50px;background:#444;\
         filter:invert(1) hue-rotate(180deg)'></div>",
    );
    assert!(near(s.grey(25, 25), 0xbb));
}

const CARD: &str = "<style>.c{width:100px;height:60px;perspective:400px}\
     .i{width:100px;height:60px;transform-style:preserve-3d;position:relative}\
     .i>*{position:absolute;inset:0;backface-visibility:hidden}\
     .f{background:#aaa}.b{background:#000;transform:rotateY(180deg)}</style>";

#[test]
fn a_card_shows_its_front_until_it_is_turned_over() {
    let of = |how: &str| {
        let html = format!(
            "{CARD}<div class=c><div class=i style='{how}'><div class=f></div>\
             <div class=b></div></div></div>"
        );
        Seen::of(&html).grey(50, 30)
    };
    assert_eq!(of(""), 0xaa);
    assert_eq!(of("transform:rotateY(180deg)"), 0);
    // A box that is flat for another reason shows what is over the rest.
    assert_eq!(of("transform-style:flat"), 0xaa);
}

#[test]
fn a_box_that_leans_away_is_smaller_where_it_is_further() {
    let s = Seen::of(
        "<div style='perspective:200px;width:200px'><div style='width:200px;height:100px;\
         background:#000;transform:rotateX(45deg)'></div></div>",
    );
    let wide = |y: usize| (0..300).filter(|x| s.grey(*x, y) < 128).count();
    assert!(wide(22) < 190, "{}", wide(22));
    assert!(wide(80) > wide(22) + 20, "{} {}", wide(22), wide(80));
    // Its middle is where it was.
    assert_eq!(s.grey(100, 50), 0);
}

#[test]
fn what_is_nearer_in_space_is_over_what_comes_later() {
    let s = Seen::of(
        "<div style='transform-style:preserve-3d;position:relative'>\
         <div style='position:absolute;width:50px;height:50px;background:#000;\
         transform:translateZ(20px)'></div>\
         <div style='position:absolute;width:50px;height:50px;background:#aaa'></div></div>",
    );
    assert_eq!(s.grey(25, 25), 0);
}

#[test]
fn a_letter_goes_down_as_many_lines_as_it_is_asked_to() {
    let of = |how: &str| {
        let html = format!(
            "<style>p{{margin:0;width:200px;font:16px/20px serif}}\
             p::first-letter{{initial-letter:{how}}}</style>\
             <p id=p>One two three four five six seven eight nine ten eleven twelve</p>"
        );
        let mut p = page_of(&html);
        // How far to the left each of the lines begins.
        let script = "const r = document.createRange(), t = p.firstChild, m = []; \
             for (let i = 3; i < t.length; i++) { r.setStart(t, i); r.setEnd(t, i + 1); \
             const b = r.getBoundingClientRect(), l = b.top / 20 | 0; \
             m[l] = Math.min(m[l] ?? 999, b.left) } m.map(x => x > 12)";
        p.eval(script).unwrap_or_default()
    };
    // The first line stands beside it, and the last one below it.
    assert_eq!(of("2"), "true,true,false");
    assert_eq!(of("normal"), "true,false,false");
}

#[test]
fn what_a_page_hides_from_others_is_not_drawn_as_it_is() {
    let s = page_of("<p style='-webkit-text-security:disc'>word</p>").scene();
    let all = format!("{:?}", s.expect("a page"));
    let mut signs = all.split("Glyph { id: ").skip(1);
    let first = signs.next().and_then(|s| s.split(',').next()).unwrap_or("");
    assert_eq!(signs.filter(|s| s.starts_with(first)).count(), 3, "{all}");
}
#[test]
fn a_box_with_a_title_on_its_edge_has_a_shadow_too() {
    let s = Seen::of(
        "<fieldset style='margin:0;border:0;padding:0;width:50px;height:50px;
         box-shadow:10px 10px #000'><legend>a</legend></fieldset>",
    );
    assert_eq!((s.grey(55, 40), s.grey(65, 40)), (0, 255));
}
