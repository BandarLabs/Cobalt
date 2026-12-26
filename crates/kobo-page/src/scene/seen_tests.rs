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
        let s = page_of(html).scene().expect("a page");
        let window = Window {
            top,
            width: SIZE[0],
            height: SIZE[1],
            scale: 1.0,
            fixed: true,
            stuck: true,
            color: false,
        };
        Seen(BOOK.with(|b| raster(&s, b, window)).data)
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
