//! What small pages look like, by the grey of single places.

use crate::live::{LivePage, Options};
use kobo_paint::raster::{Area, Bands, Drawings, Painter, Window};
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
        let mut painter = Painter::with_drawings(Box::new(Rects));
        painter.set_paper(true);
        Seen(
            BOOK.with(|b| painter.paint(s, &Bands::of(s), b, window))
                .data,
        )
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
/// Paints the rectangles of a drawing that are not only there to be used, which
/// is all that these pages draw.
struct Rects;
impl Drawings for Rects {
    fn draw(&self, svg: &Rc<str>, _: [u32; 2], part: Area) -> Option<Vec<u8>> {
        let mut out = vec![0; part.pixels() * 4];
        let shown = svg.split("<defs>").enumerate().map(|(i, t)| match i {
            0 => t,
            _ => t.split_once("</defs>").map_or("", |t| t.1),
        });
        for rect in shown.flat_map(|t| t.split("<rect").skip(1)) {
            let of = |name: &str| {
                let said = rect.split_once(&format!(" {name}=\""))?.1;
                Some(said.split('"').next().unwrap_or("").to_string())
            };
            let number = |name| of(name).and_then(|t| t.parse::<i32>().ok()).unwrap_or(0);
            let (left, top) = (number("x"), number("y"));
            let (right, bottom) = (left + number("width"), top + number("height"));
            let fill = of("fill").unwrap_or_default();
            let grey = fill.trim_start_matches("rgb(").split(',').next();
            let grey = grey.and_then(|t| t.parse().ok()).unwrap_or(0);
            for y in top.max(part.top)..bottom.min(part.bottom) {
                for x in left.max(part.left)..right.min(part.right) {
                    let i = (y - part.top) as usize * part.width() + (x - part.left) as usize;
                    out[i * 4..i * 4 + 4].copy_from_slice(&[grey, grey, grey, 255]);
                }
            }
        }
        Some(out)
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
fn details_content_paints_a_single_block_below_the_summary() {
    let expected = Seen::of(
        "<div>summary</div><div style='background:black;opacity:0.5'>contents<div>more</div></div>",
    );
    for state in ["open", ""] {
        let content = Seen::of(&format!(
            "<style>summary {{ display:block }}
             details::details-content {{ content-visibility:visible; background:black; opacity:0.5 }}
             </style><details {state}><summary>summary</summary>contents<div>more</div></details>"
        ));
        assert!(content.0 == expected.0, "details {state}");
    }
}

#[test]
fn a_gradient_uses_the_measured_container_on_the_first_paint() {
    fn gradient(position: &str) -> Seen {
        Seen::of(&format!(
            "<div style='container-type:size;width:100px;height:100px'>
             <div style='width:100%;height:100%;
             background-image:radial-gradient({position},black,white)'></div></div>"
        ))
    }
    let expected = gradient("50px 50px ellipse at 50px 50px");
    for position in [
        "50px 50px ellipse at 50cqw 50px",
        "50px 50px ellipse at 50px 50cqh",
        "50cqi 50px ellipse at 50px 50px",
        "50px 50cqb ellipse at 50px 50px",
    ] {
        // A previous page on the same thread must not prime the result.
        let (cold, warm) = std::thread::spawn(move || (gradient(position), gradient(position)))
            .join()
            .unwrap();
        assert!(cold.0 == expected.0, "first paint of {position}");
        assert!(warm.0 == expected.0, "repeat paint of {position}");
    }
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
fn a_first_letter_may_differ_in_its_color_alone() {
    let ink = |css: &str| {
        let s = Seen::of(&format!(
            "<style>div{{font:20px/24px serif}} {css}</style><div><b>MW</b></div>"
        ));
        s.ink([0, 0, 100, 24])
    };
    let whole = ink("");
    let rest = ink("div::first-letter{color:#fff}");
    assert!(rest > 0 && rest < whole, "{rest} of {whole}");
}
#[test]
fn the_first_line_of_a_block_is_that_of_the_first_one_in_it() {
    let s = Seen::of(
        "<style>#a{font:20px/24px serif}#a::first-line{color:#fff}</style>
         <div id=a><p style='position:absolute'><br></p><div><div>MW<br>MW</div></div></div>",
    );
    assert_eq!(s.ink([0, 0, 100, 24]), 0);
    assert!(s.ink([0, 24, 100, 24]) > 0);
}
#[test]
fn spaces_can_fill_and_then_break_a_line_inside_an_inline_box() {
    let lines = |rule: &str, text: &str| {
        Seen::of(&format!(
        "<div style='font:20px/24px monospace;width:4ch'><span style='white-space:{rule}'>{text}</span></div>"
    ))
    };
    let actual = lines("break-spaces", "123    8");
    let expected = lines("pre", "123\n   8");
    assert!(actual.ink([30, 24, 30, 24]) > 0);
    assert!(actual.0 == expected.0);
    assert!(actual.0 != lines("pre-wrap", "123    8").0);
}
#[test]
fn directional_controls_do_not_change_the_advance_of_an_isolated_run() {
    let rows = |text: &str| {
        Seen::of(&format!(
            "<div dir='rtl' style='font-size:24px'>{text}</div>"
        ))
    };
    let isolated = rows("<span dir='ltr'>א</span> 3");
    let forced = rows("&#x202d;3 א&#x202c;");
    assert!(isolated.ink([200, 0, 100, 40]) > 0);
    assert!(isolated.0 == forced.0);
    let rows = |text: &str| {
        Seen::of(&format!(
            "<div dir='ltr' style='font-size:24px'>{text}</div>"
        ))
    };
    assert!(rows("<span dir='rtl'>א</span> 3").0 == rows("&#x202d;א 3&#x202c;").0);
}
#[test]
fn ideographic_spaces_under_break_spaces_can_fill_a_line() {
    let painted = |text: &str| {
        Seen::of(&format!(
            "<div style='width:3em;white-space:break-spaces;line-height:1'>{text}</div>"
        ))
    };
    let wrapped = painted("ああ　　　　ああ");
    assert!(wrapped.0 == painted("ああ<br><br>ああ").0);
}
#[test]
fn ruby_overhang_can_use_only_the_adjacent_spaces() {
    let width = |rule: &str| {
        let mut p = page_of(&format!(
            "<div id=box style='width:max-content'>あ　<ruby style='ruby-overhang:{rule}'>あ<rt>ああああああああああ</rt></ruby>　あ</div>"
        ));
        p.eval("box.offsetWidth").unwrap().parse::<i32>().unwrap()
    };
    assert_eq!(width("none") - width("spaces"), 40);
}
#[test]
fn a_centered_canvas_label_agrees_with_its_measured_bounds() {
    let mut p = page_of("<canvas id=chart width=240 height=80 style='display:block'></canvas>");
    let measured = p.eval(
        "var ctx=chart.getContext('2d'), label='Value 42';
         ctx.font='20px serif'; ctx.textAlign='left'; ctx.textBaseline='alphabetic';
         var original=ctx.measureText(label);
         ctx.textAlign='center'; ctx.textBaseline='middle';
         var centered=ctx.measureText(label);
         ctx.fillText(label,120,40);
         Math.abs(centered.actualBoundingBoxLeft-original.actualBoundingBoxLeft-centered.width/2)<0.001 &&
         Math.abs(centered.actualBoundingBoxRight-original.actualBoundingBoxRight+centered.width/2)<0.001"
    ).unwrap();
    assert_eq!(measured, "true");
    let centered = Seen::drawn(&p.scene().unwrap(), 0.0);
    assert!(centered.ink([40, 20, 160, 40]) > 20);
    p.eval(
        "ctx.clearRect(0,0,240,80); ctx.textAlign='left'; ctx.textBaseline='alphabetic';
         ctx.fillText(label,120-centered.width/2,40-centered.alphabeticBaseline)",
    )
    .unwrap();
    let left = Seen::drawn(&p.scene().unwrap(), 0.0);
    assert!(centered.0 == left.0);
}
#[test]
fn an_inherited_color_mix_uses_the_receiving_elements_color() {
    let s = Seen::of(
        "<div style='color:black;background-color:color-mix(in srgb,currentColor 50%,white);width:40px;height:40px'>
            <div style='color:white;background-color:inherit;height:20px'></div></div>"
    );
    assert_eq!(s.grey(10, 10), 255);
    assert!(near(s.grey(10, 30), 128));
}
#[test]
fn a_list_item_can_clip_or_replace_its_marker() {
    let mark = |css: &str| {
        let s = Seen::of(&format!(
            "<style>ul{{margin:0;padding-left:100px}}li{{{css}}}</style><ul><li>word</ul>"
        ));
        assert!(s.ink([100, 0, 60, 20]) > 0, "{css}");
        s.ink([0, 0, 98, 20])
    };
    assert!(mark("contain:layout") > 0);
    for css in [
        "contain:paint",
        "contain:content",
        "contain:layout paint",
        "list-style-image:light-dark(none, none)",
    ] {
        assert_eq!(mark(css), 0, "{css}");
    }
}
#[test]
fn an_image_is_chosen_for_the_color_scheme() {
    for (scheme, grey) in [("light", 0), ("dark", 255)] {
        let s = Seen::of(&format!(
            "<div style='color-scheme:{scheme};width:40px;height:40px;background-color:#888;
                background-image:light-dark(linear-gradient(black,black),linear-gradient(white,white))'></div>"
        ));
        assert_eq!(s.grey(20, 20), grey, "{scheme}");
    }
}
#[test]
fn the_collapsed_borders_belong_to_the_table_before_the_next_block() {
    let s = Seen::of(
        "<table style='border-collapse:collapse'>
            <td style='border:50px solid #000;padding:0'></td>
         </table>
         <div style='border:25px solid #fff;width:0;margin-top:-100px'></div>",
    );
    assert_eq!(s.grey(10, 10), 255);
    assert_eq!(s.grey(70, 10), 0);
}
#[test]
fn a_column_has_an_edge_where_borders_are_shared() {
    let s = Seen::of(
        "<table style='border-collapse:collapse'><col><col style='border-left:10px solid #000'>
            <tr><td style='width:30px;height:30px;padding:0'><td style='width:30px;padding:0'>
         </table>",
    );
    assert_eq!((s.grey(30, 15), s.grey(10, 15)), (0, 255));
}
#[test]
fn a_zoomed_filter_is_the_same_when_inherited() {
    let painted = |effect: &str| {
        Seen::of(&format!(
            "<div style='filter:blur(1px);padding:20px'>
              <div style='filter:{effect};zoom:3;width:20px;height:20px;background:black'></div>
             </div>"
        ))
    };
    let direct = painted("blur(1px)");
    let inherited = painted("inherit");
    assert!(direct.grey(16, 50) < 255);
    assert!(direct.0 == inherited.0);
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
fn row_and_column_rules_fill_layout_gaps() {
    let cases = [
        (
            "display:grid;grid-template-columns:repeat(2,1fr)",
            "width:auto",
            119,
        ),
        ("display:flex;flex-wrap:wrap", "width:45px", 119),
        (
            "display:flex;flex-direction:column-reverse;flex-wrap:wrap-reverse",
            "height:45px",
            // A column flex line has separate horizontal rule segments.
            // The continuous vertical rule is visible between them.
            0,
        ),
        (
            "column-count:2;column-height:45px;column-wrap:wrap",
            "height:45px",
            119,
        ),
    ];
    for (layout, item, center) in cases {
        let s = Seen::of(&format!(
            "<style>div{{width:100px;height:100px;gap:10px;column-rule:10px solid black;
             row-rule:10px solid #777;{layout}}}i{{display:block;{item}}}</style>
             <div><i></i><i></i><i></i><i></i></div>"
        ));
        for y in [10, 90] {
            assert_eq!(s.grey(50, y), 0, "{layout} at y={y}");
        }
        assert!(near(s.grey(50, 50), center), "{layout} at the intersection");
        for x in [10, 90] {
            assert!(near(s.grey(x, 50), 119), "{layout} at x={x}");
        }
        assert_eq!(s.grey(10, 10), 255, "{layout}");
    }
}
#[test]
fn a_spanner_covers_only_the_declared_columns() {
    for (visibility, outside) in [("all", 0), ("between", 255)] {
        let seen = Seen::of(&format!(
            "<style>main{{width:100px;height:90px;columns:2;gap:10px;
                 column-rule:4px solid black;rule-visibility-items:{visibility}}}
             section{{height:40px;break-inside:avoid}}</style>
             <main><section></section><div style='column-span:all;height:10px'></div>
             <section></section><section></section><section></section></main>"
        ));
        assert_eq!(seen.grey(50, 45), 255);
        assert_eq!(seen.grey(105, 45), outside);
        assert_eq!(seen.grey(105, 65), 0);
    }
}

#[test]
fn a_joined_row_rule_paints_each_column_crossing_once() {
    let seen = Seen::of(
        "<style>main{width:100px;height:100px;columns:2;column-height:45px;
             gap:10px;column-wrap:wrap;rule:10px solid rgba(0,0,0,.5);
             rule-break:intersection;rule-inset:overlap-join}
         section{height:45px}</style>
         <main><section></section><section></section><section></section><section></section></main>",
    );
    assert!(near(seen.grey(20, 50), 127));
    // Two translucent column ends and one continuous row line.
    assert!(near(seen.grey(50, 50), 31));
}

#[test]
fn collapsed_auto_fit_tracks_do_not_create_rules() {
    for rows in [
        "repeat(auto-fit,30px) 30px 30px",
        "30px repeat(auto-fit,30px) 30px",
        "30px 30px repeat(auto-fit,30px)",
    ] {
        let s = Seen::of(&format!(
            "<div style='display:grid;width:110px;height:150px;grid-template-columns:110px;
             grid-template-rows:{rows};align-content:start;gap:10px;row-rule:6px solid black'></div>"
        ));
        assert_eq!(s.ink([0, 0, 110, 150]), 110 * 6, "{rows}");
        assert_eq!(s.grey(20, 35), 0, "{rows}");
    }
    // An explicitly sized zero track still has both gaps.
    let s = Seen::of(
        "<div style='display:grid;grid-template-rows:30px 0px 30px;
         gap:10px;row-rule:6px solid black'></div>",
    );
    assert_eq!((s.grey(20, 35), s.grey(20, 45)), (0, 0));
}
#[test]
fn spanning_items_interrupt_rules_at_cross_track_edges() {
    for (direction, left, right) in [("ltr", 15, 95), ("rtl", 95, 15)] {
        let s = Seen::of(&format!(
            "<div style='display:grid;direction:{direction};width:110px;height:190px;
             grid-template-columns:repeat(3,30px);align-content:start;
             grid-template-rows:repeat(auto-fit,30px) 30px 30px 30px;
             gap:10px;row-rule:6px solid black'>
             <i style='grid-column:1;grid-row:-4 / -2'></i>
             <i style='grid-column:3;grid-row:-3 / -1'></i></div>"
        ));
        assert_eq!(
            (s.grey(left, 35), s.grey(right, 35)),
            (255, 0),
            "{direction}"
        );
        assert_eq!(
            (s.grey(left, 75), s.grey(right, 75)),
            (0, 255),
            "{direction}"
        );
        assert_eq!(s.ink([0, 0, 110, 190]), 2 * 70 * 6, "{direction}");
    }
}
#[test]
fn rule_break_none_is_per_axis_and_applies_to_subgrids() {
    for (rules, x, y) in [
        ("", 255, 255),
        ("column-rule-break:none", 0, 255),
        ("row-rule-break:none", 255, 0),
        ("rule-break:none", 0, 0),
        ("rule-break:none;row-rule-break:normal", 0, 255),
    ] {
        let s = Seen::of(&format!(
            "<div style='display:grid;grid-template:30px 30px / 30px 30px;gap:10px;width:70px'>
             <div style='display:grid;grid-area:1 / 1 / -1 / -1;grid-template-columns:subgrid;
              grid-template-rows:subgrid;column-rule:6px solid black;row-rule:6px solid black;{rules}'>
             <i style='grid-area:1 / 1 / -1 / -1'></i></div></div>"
        ));
        assert_eq!((s.grey(35, 10), s.grey(10, 35)), (x, y), "{rules}");
    }
}
#[test]
fn gap_colors_reserve_fixed_slots_and_repeat_within_bounds() {
    for (colors, expected) in [
        ("repeat(auto, #777)", [119, 119]),
        ("repeat(auto, #777), black", [119, 0]),
        ("repeat(auto, white), black, #777", [0, 119]),
        ("repeat(1000000000, #777, black)", [119, 0]),
        ("repeat(auto, white), repeat(auto, white)", [0, 0]),
    ] {
        let s = Seen::of(&format!(
            "<style>div{{display:flex;width:110px;height:50px;gap:10px;
             column-rule:6px solid black;column-rule-color:{colors}}}i{{width:30px}}</style>
             <div><i></i><i></i><i></i></div>"
        ));
        for (x, grey) in [35, 75].into_iter().zip(expected) {
            assert!(
                near(s.grey(x, 10), grey),
                "{colors} at {x} got {}",
                s.grey(x, 10)
            );
        }
    }
}
#[test]
fn only_lines_in_the_same_formatting_context_count_toward_clamping() {
    let lines = |child: &str| {
        Seen::of(&format!(
        "<div style='display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2;
         overflow:hidden;white-space:pre;background:#000;color:#000'><div style='{child}'>a\nb\nc</div>d\ne\nf</div>"
    ))
    };
    for child in ["overflow:hidden", "display:flow-root"] {
        let s = lines(child);
        assert_eq!(s.grey(150, 95), 0, "{child}");
        assert_eq!(s.grey(150, 105), 255, "{child}");
    }
    let s = lines("");
    assert_eq!(s.grey(150, 35), 0);
    assert_eq!(s.grey(150, 45), 255);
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
fn overflow_clip_margin_is_measured_from_the_selected_box() {
    for (overflow, margin, edge) in [
        ("clip", "5px", 20),
        ("clip", "content-box 2px", 33),
        ("clip", "border-box 3px", 17),
        ("hidden", "5px", 25),
    ] {
        let s = Seen::of(&format!(
            "<div style='margin:20px;border:5px solid transparent;padding:10px;
                  width:40px;height:40px;overflow:{overflow};overflow-clip-margin:{margin}'>
             <div style='position:relative;top:-30px;left:-30px;width:100px;height:100px;background:black'></div>
             </div>"
        ));
        for (x, grey) in [
            (edge - 1, 255),
            (edge, 0),
            (109 - edge, 0),
            (110 - edge, 255),
        ] {
            assert_eq!(s.grey(x, 55), grey, "{overflow} {margin} at {x}");
            assert_eq!(s.grey(55, x), grey, "{overflow} {margin} at {x}");
        }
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
fn a_part_of_a_drawing_is_cut_by_a_shape_that_is_told_in_words() {
    let of = |rest: &str| {
        let svg = format!("<svg width=200 height=100>{rest}</svg>");
        drawings(&svg).join("")
    };
    let rect = "<rect x=30 y=20 width=100 height=50 stroke=red stroke-width=10";
    let has = |svg: &str, line: &str| {
        let all = of(svg);
        let Some(cut) = all.split("<clipPath id=\"").nth(1) else {
            panic!("nothing is cut: {all}");
        };
        let (id, path) = cut.split_once('"').unwrap();
        assert!(path.contains(line), "{line} in {all}");
        assert!(all.contains(&format!("clip-path=\"url(#{id})\"")), "{all}");
    };
    // By what it is around with its line, which is there without a word.
    let whole = "d=\"M25 15H135A0 0 0 0 1 135 15V75";
    has(&format!("{rect} style='clip-path:inset(0)'/>"), whole);
    has(&format!("{rect} clip-path='margin-box'/>"), whole);
    has(
        &format!("<g style='clip-path:inset(0)'>{rect} /></g>"),
        whole,
    );
    // Without the line, or by the view.
    let fill = "d=\"M30 20H130";
    has(
        &format!("{rect} style='clip-path:inset(0) fill-box'/>"),
        fill,
    );
    let view = "d=\"M10 10H190";
    has(
        &format!("{rect} style='clip-path:inset(10px) view-box'/>"),
        view,
    );
    let round = "A50 50 0 0 1";
    has(&format!("{rect} style='clip-path:circle(50px)'/>"), round);
    let odd = "clip-rule=\"evenodd\"";
    let corners = "polygon(evenodd, 0 0, 10px 0, 10px 10px) fill-box";
    has(&format!("{rect} style='clip-path:{corners}'/>"), odd);
    has(
        &format!("{rect} style='clip-path:{corners}'/>"),
        "M30 20L40 20L40 30",
    );

    // A line counts with its corners and ends, and what has none is only as
    // large as its points are after they were turned.
    let tip = "points='50,50 100,0 150,50' stroke=red stroke-width=20 fill=none";
    for (line, top) in [("", -14.1), ("stroke-linejoin=bevel", -7.1)] {
        let all = of(&format!(
            "<polyline {tip} {line} style='clip-path:inset(0)'/>"
        ));
        let (_, d) = all.split_once("<clipPath").expect("it is cut");
        let d = d.split_once("d=\"M").expect("a path").1;
        let y: f32 = d.split([' ', 'H', 'L']).nth(1).unwrap().parse().unwrap();
        assert!((y - top).abs() < 0.06, "{line}: {y} in {d}");
    }
    let turned = "<path d='M0 0H100L0 100z' transform='rotate(45)'/>";
    has(
        &format!("<g style='clip-path:polygon(0 0,100% 0,100% 100%)'>{turned}</g>"),
        "L70.7",
    );

    // A name that is not there, or is that of something else, cuts nothing.
    for name in ["x", "g"] {
        let all = of(&format!(
            "<linearGradient id=g /><rect width=9 height=9 clip-path='url(#{name})'/>"
        ));
        assert!(all.contains("<rect") && !all.contains("clip-path"), "{all}");
    }
}
#[test]
fn a_part_of_a_drawing_is_masked_and_html_in_one_can_be_read() {
    let all = drawings(
        "<svg><mask id=m><path d='M1 2h3'/></mask><rect width=4 height=4 mask='url(#m)'/></svg>
         <svg><symbol id=s><foreignObject x=5 y=6 width=200 height=40><div style='background:#abcdef'>Some <b>bold</b> words</div>
         </foreignObject></symbol><use href='#s'/></svg>",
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
fn shapes_lie_under_and_over_what_stands_in_a_drawing() {
    let page = |more: &str| {
        format!(
            "<svg width=200 height=100 style='display:block'><rect width=100 height=100 fill='#888'/>
             <g opacity='{more}'><foreignObject x=10 y=10 width=60 height=60>
             <div style='background:#000;height:30px;width:90px'></div></foreignObject></g>
             <rect x=20 width=10 height=100 fill='#fff'/></svg>"
        )
    };
    let s = Seen::of(&page("1"));
    // The first shape, the box on it, and the last one over both.
    assert!(near(s.grey(5, 20), 0x88), "{}", s.grey(5, 20));
    assert_eq!(s.grey(15, 20), 0);
    assert_eq!(s.grey(25, 20), 255);
    // Below what is in it, and where it is cut off.
    assert!(near(s.grey(15, 50), 0x88), "{}", s.grey(15, 50));
    assert!(near(s.grey(75, 20), 0x88), "{}", s.grey(75, 20));
    let faint = Seen::of(&page("0.5")).grey(15, 20);
    assert!(near(faint, 0x44), "{faint}");
    // Two pieces, each with the shapes of the other for others to use.
    let all = drawings(&page("1"));
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all.iter().all(|d| d.matches("<defs><rect").count() == 1));
}
#[test]
fn a_drawing_with_many_boxes_is_painted_at_once() {
    let one = "<rect width=9 height=9 /><foreignObject width=9 height=9>a</foreignObject>";
    let all = drawings(&format!("<svg>{}</svg>", one.repeat(20)));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].matches("<rect").count(), 20);
    assert!(!all[0].contains("<text"), "{}", all[0]);
}
#[test]
fn what_was_chosen_in_a_drawing_is_a_box_and_the_rest_is_left_out() {
    let all = drawings(
        "<svg><rect width=9 height=9 /><switch><foreignObject width=90 height=20>words
         </foreignObject><text>others</text></switch></svg>",
    );
    assert_eq!(all.len(), 1);
    assert!(!all[0].contains("others") && !all[0].contains("<switch"));
}
#[test]
fn a_drawing_is_enlarged_once_with_all_that_is_in_it() {
    let of = |frame: &str| {
        drawings(&format!(
            "<svg style='zoom:2' width=100 height=50 stroke=red stroke-width=2 {frame}>
             <path d='M0 5h9' style='stroke-width:3px'/>
             <path d='M0 9h9' vector-effect=non-scaling-stroke stroke-width=5 /></svg>"
        ))
        .remove(0)
    };
    let own = of("preserveAspectRatio=xMinYMin");
    let room = "width=\"200\" height=\"100\"";
    let frame = "viewBox=\"0 0 100 50\" preserveAspectRatio=\"none\"";
    assert!(own.contains(&format!("{room} {frame}")), "{own}");
    assert_eq!(own.matches("preserveAspectRatio").count(), 1, "{own}");
    let framed = of("viewBox='0 0 10 5'");
    assert!(framed.contains("viewBox=\"0 0 10 5\""), "{framed}");
    assert_eq!(framed.matches("viewBox").count(), 1, "{framed}");
    for (all, steady) in [(own, "5"), (framed, "0.5")] {
        for wide in ["2", "3", steady] {
            let wide = format!("stroke-width=\"{wide}\"");
            assert!(all.contains(&wide), "{wide} in {all}");
        }
    }
}
#[test]
fn what_cuts_a_box_is_enlarged_with_it() {
    let all = drawings(
        "<svg width=0 height=0><clipPath id=c><circle r=20 /></clipPath></svg>
         <div style='zoom:2;width:50px;height:40px;background:red;clip-path:url(#c)'></div>",
    );
    let wanted = "width=\"100\" height=\"80\" viewBox=\"0 0 50 40\"";
    assert!(all.iter().any(|a| a.contains(wanted)), "{all:?}");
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
fn sideways_emphasis_matches_separately_centered_marks() {
    for (side, ruby) in [("right", "over"), ("left", "under")] {
        let draw = |style: &str, body: &str| {
            Seen::of(&format!(
                "<div lang=ja style='font:16px/5 serif;writing-mode:vertical-rl;\
             text-orientation:sideways;{style}'>{body}</div>"
            ))
        };
        let marked = draw(
            &format!("text-emphasis:circle;text-emphasis-position:over {side}"),
            "試験",
        );
        let annotated = draw(
            &format!("ruby-position:{ruby}"),
            "<ruby>試<rt>●</rt>験<rt>●</rt></ruby>",
        );
        assert!(marked.ink([0, 0, 80, 32]) > 30);
        assert!(marked.0 == annotated.0, "{side}");
    }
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
fn a_line_under_words_may_be_shorter_or_longer_than_they_are() {
    let of = |css: &str| {
        let s = Seen::of(&format!(
            "<style>u{{color:transparent;text-decoration-color:#000;{css}}}</style>
             <div style='padding-left:20px'><u>mmm<b>mmm</b></u></div>"
        ));
        let dark: Vec<usize> = (0..200).filter(|&x| s.ink([x, 0, 1, 40]) > 0).collect();
        [dark.first().copied(), dark.last().copied()].map(|x| x.map_or(0, |x| x as i32))
    };
    let [from, to] = of("");
    assert_eq!(of("text-decoration-inset:5px 10px"), [from + 5, to - 10]);
    assert_eq!(of("text-decoration-inset:-5px"), [from - 5, to + 5]);
    assert_eq!(of("text-decoration-inset:500px"), [0, 0]);
}
#[test]
fn a_line_under_a_paragraph_does_not_follow_what_is_raised_in_it() {
    let rows = |html: &str| {
        let s = Seen::of(&format!(
            "<style>*{{text-decoration-color:#000}}</style>
             <div style='text-decoration:underline;color:transparent;margin:10px 0'>{html}</div>"
        ));
        (0..60).filter(|&y| s.ink([0, y, 300, 1]) > 0).count()
    };
    let one = rows("mmm mmm mmm");
    assert_eq!(rows("mmm <sup>mmm</sup> <sub>mmm</sub>"), one);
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
fn shares_in_how_a_part_of_a_drawing_moves_are_of_its_view_or_of_the_part() {
    let of = |style: &str| {
        let all = drawings(&format!(
            "<svg width=100 height=100 viewBox='0 0 200 100'>\
             <rect x=20 y=10 width=40 height=20 style='{style}'/></svg>"
        ));
        let at = all[0].split("matrix(").nth(1).unwrap_or("none)");
        at.split(')').next().unwrap_or("").to_string()
    };
    assert_eq!(of("transform:translate(50%,-50%)"), "1,0,0,1,100,-50");
    let fill = "transform-box:fill-box;transform:";
    assert_eq!(of(&format!("{fill}translate(50%,-50%)")), "1,0,0,1,20,-10");
    // About the corner, unless a style names another place.
    assert_eq!(of("transform:scale(2)"), "2,0,0,2,0,0");
    assert_eq!(of(&format!("{fill}scale(2)")), "2,0,0,2,-20,-10");
    let middle = "transform-origin:50% 50%;transform:scale(2)";
    assert_eq!(of(middle), "2,0,0,2,-100,-50");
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

#[test]
fn the_background_color_shares_the_bottom_layers_clip() {
    for (images, border) in [
        ("none", true),
        ("none, none", false),
        ("none, none, none", true),
        ("linear-gradient(transparent, transparent), none", false),
    ] {
        let page = Seen::of(&format!(
            "<div style='width:40px;height:40px;border:10px solid transparent;
             background-color:black;background-image:{images};
             background-clip:border-box,content-box'></div>"
        ));
        assert_eq!(page.grey(20, 20), 0, "{images}");
        assert_eq!(page.grey(5, 20) == 0, border, "{images}");
    }
}

#[test]
fn a_sliced_gradient_and_bottom_inset_use_the_unsplit_box() {
    let page = Seen::of(
        "<div style='width:200px;height:60px;columns:2;column-fill:auto;gap:0'>
            <div style='height:120px;position:relative;background:linear-gradient(black 50%,white 50%)'>
                <div style='position:absolute;bottom:0;width:20px;height:20px;background:black'></div>
            </div>
        </div>",
    );
    assert_eq!(page.grey(50, 55), 0);
    assert_eq!(page.grey(150, 5), 255);
    assert_eq!(page.grey(110, 55), 0);
    assert_eq!(page.grey(10, 115), 255);
}

#[test]
fn split_table_backgrounds_skip_spacing_and_keep_the_gradient_origin() {
    for part in ["tr", "tbody"] {
        let page = Seen::of(&format!(
            "<style>{part}{{background:linear-gradient(black 50%,white 50%)}}</style>
            <div style='width:200px;height:60px;columns:2;column-fill:auto;gap:0'>
                <table style='width:100%;border-spacing:10px'><tbody>
                    <tr style='height:100px'><td></td><td></td></tr>
                </tbody></table>
            </div>"
        ));
        assert_eq!(page.grey(20, 50), 0, "{part}");
        assert_eq!(page.grey(50, 50), 255, "{part}");
        assert_eq!(page.grey(120, 5), 255, "{part}");
        assert_eq!(page.grey(20, 70), 255, "{part}");
    }
}

#[test]
fn what_stands_for_the_rest_of_a_line_looks_like_the_text_of_the_block() {
    let line = |css: &str, dir: &str| {
        Seen::of(&format!(
            "<div dir={dir} style='width:100px;overflow:hidden;white-space:nowrap;
                text-overflow:{css}'><span style='color:#fff'>many words that go on</span></div>"
        ))
    };
    let at_end = line("ellipsis", "ltr");
    assert!(at_end.ink([60, 0, 40, 20]) > 0);
    assert_eq!(at_end.ink([0, 0, 50, 20]), 0);
    let at_start = line("\"###\"", "rtl");
    assert!(at_start.ink([0, 0, 50, 20]) > 0);
    assert_eq!(at_start.ink([60, 0, 40, 20]), 0);
    assert_eq!(line("clip", "ltr").ink([0, 0, 100, 20]), 0);
}
#[test]
fn a_line_beside_a_float_breaks_off_before_it() {
    let page = Seen::of(
        "<div style='width:200px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>
            <i style='float:right;width:100px;height:20px'></i><span style='color:#fff'>
            many words that go on and on and on</span></div>",
    );
    assert!(page.ink([60, 0, 40, 20]) > 0);
    assert_eq!(page.ink([101, 0, 99, 20]), 0);
}
#[test]
fn a_field_says_that_there_is_more_than_it_shows() {
    for field in [
        "<input value='wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww' style='color:#ccc;",
        "<textarea wrap=off style='color:#ccc;",
    ] {
        let end = match field.starts_with("<input") {
            true => "'>",
            false => "'>wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww</textarea>",
        };
        let of = |css: &str| Seen::of(&format!("{field}width:100px;{css}{end}")).0;
        assert_ne!(of("text-overflow:ellipsis"), of(""), "{field}");
    }
}
#[test]
fn a_block_shows_so_many_lines_and_nothing_of_what_comes_after_them() {
    let of = |how: &str| {
        Seen::of(&format!(
            "<div style='{how};font:20px/20px Arial;color:#fff'>a<br>b<br>c
             <p style='margin:0;height:40px;background:#000'>d</div>"
        ))
    };
    let all = of("");
    assert_eq!(all.grey(150, 80), 0);
    let two = of("line-clamp:2");
    assert_eq!(two.grey(150, 80), 255);
    // The old words for it only count in an old box.
    let none = of("-webkit-line-clamp:2");
    assert_eq!(none.grey(150, 80), 0);
}

#[test]
fn a_background_may_be_for_the_border_alone() {
    let page = Seen::of(
        "<div style='width:40px;height:40px;border:10px solid transparent;
         background:black border-area'></div>",
    );
    assert_eq!(page.grey(5, 30), 0);
    assert_eq!(page.grey(30, 5), 0);
    assert_eq!(page.grey(30, 30), 255);
}
#[test]
fn a_shadow_is_not_seen_where_a_box_goes_on_in_another_column() {
    let page = Seen::of(
        "<div style='width:220px;height:50px;columns:2;column-fill:auto;gap:20px'>
         <div style='width:80px;height:100px;box-shadow:5px 5px black'></div></div>",
    );
    assert_eq!(page.grey(82, 30), 0);
    assert_eq!(page.grey(40, 52), 255);
    assert_eq!(page.grey(202, 2), 0);
    assert_eq!(page.grey(160, 52), 0);
}
#[test]
fn a_contained_body_keeps_its_background_to_itself() {
    let of = |style: &str| Seen::of(&format!("<style>{style}</style><p style='height:20px'>"));
    let page = of("body { background: black }");
    assert_eq!(page.grey(250, 150), 0);
    let page = of("body { background: black; contain: paint }");
    assert_eq!(page.grey(250, 150), 255);
}
#[test]
fn an_outline_far_inside_of_its_box_meets_in_the_middle() {
    let page = Seen::of(
        "<div style='width:60px;height:60px;outline:20px solid black;outline-offset:-90px'></div>",
    );
    assert_eq!(page.grey(30, 30), 0);
    assert_eq!(page.grey(5, 30), 255);
    assert_eq!(page.ink([0, 0, 80, 80]), 1600);
}
#[test]
fn styled_controls_use_the_page_border_and_background() {
    let of = |html: &str, style: &str| {
        Seen::of(&format!("<style>body > * {{ {style} }}</style>{html}")).0
    };
    for html in [
        "<button>ok</button>",
        "<input type=button value=ok>",
        "<progress value=0.5></progress>",
        "<meter value=0.5></meter>",
    ] {
        let native = of(html, "");
        let plain = of(html, "appearance:none");
        assert!(native != plain, "{html}");
        for style in [
            "background-position:0% 0%",
            "border-image-source:none",
            "border-inline-start-style:solid",
            "border-top-width:2px",
            "border-end-start-radius:0",
        ] {
            assert!(
                of(html, style) == of(html, &format!("{style};appearance:none")),
                "{html} {style}"
            );
            assert!(
                of(html, &format!("{style};all:revert")) == native,
                "{html} {style} revert"
            );
        }
    }
    let button = "<button>ok</button>";
    for (mode, side) in [
        ("direction:ltr", "left"),
        ("direction:rtl", "right"),
        ("writing-mode:vertical-rl", "top"),
    ] {
        let native = of(button, mode);
        let physical = format!("border-{side}-color");
        for (early, late) in [
            ("border-inline-start-color", physical.as_str()),
            (physical.as_str(), "border-inline-start-color"),
        ] {
            let style = format!("{mode};{early}:red;{late}:revert");
            assert!(of(button, &style) == native, "{style}");
        }
    }
    let select = "<select><option>choice</option></select>";
    let dropdown = of(select, "appearance:menulist-button");
    assert!(dropdown == of(select, "background-position:0% 0%"));
    assert!(dropdown != of(select, "appearance:none"));
    for ty in ["checkbox", "radio", "range"] {
        let html = format!("<input type={ty}>");
        assert!(
            of(&html, "") == of(&html, "border-image-source:none"),
            "{ty}"
        );
    }
}
#[test]
fn a_control_whose_colors_are_taken_back_looks_as_it_does_by_itself() {
    let of = |style: &str| {
        Seen::of(&format!(
            "<style>input {{ {style} }}</style><input value=a size=5>"
        ))
        .0
    };
    let own = of("");
    let red = "background-color: red; border-color: red;";
    assert!(own != of(red));
    assert!(own == of(&format!("{red} all: revert")));
}
#[test]
fn a_picture_fixed_to_the_screen_moves_with_a_box_that_is_turned() {
    let of = |style: &str| {
        Seen::of(&format!(
            "<div style='height:40px'></div><div style='{style}'><div style='width:40px;
             height:40px;background:linear-gradient(black,black) 0 0/40px 10px no-repeat fixed'>
             </div></div>"
        ))
    };
    let page = of("");
    assert_eq!(page.ink([0, 40, 40, 40]), 0);
    let page = of("transform:translateX(50px)");
    assert_eq!(page.grey(70, 45), 0);
    assert_eq!(page.grey(70, 65), 255);
}
#[test]
fn a_box_that_is_about_to_change_keeps_what_is_behind_it_in_front_of_its_ground() {
    let page = |words: &str| {
        let html = format!(
            "<div style='width:40px;height:40px;background:#fff;will-change:{words}'>\
             <div style='position:relative;z-index:-1;height:40px;background:#000'></div></div>"
        );
        Seen::of(&html).ink([0, 0, 40, 40])
    };
    for words in [
        "opacity",
        "transform",
        "isolation",
        "top, mask-image",
        "position",
    ] {
        assert_eq!(page(words), 1600, "{words}");
    }
    assert_eq!(page("height"), 0);
    // No level counts for a box that stands where it is.
    assert_eq!(page("z-index"), 0);
}
#[test]
fn shared_borders_come_from_columns_too_and_a_hidden_one_wins() {
    let page = |styles: &str| {
        let html = format!(
            "<style>table{{border-collapse:collapse}}td{{padding:0;width:20px;height:20px}}\
             {styles}</style><table><col><col class=c><tr><td><td><tr><td><td></table>"
        );
        Seen::of(&html).ink([0, 0, 100, 100])
    };
    assert_eq!(page(""), 0);
    // All around the second column, though its cells ask for nothing.
    assert!(page(".c{border:4px solid #000}") > 300);
    // Of the lines around four cells only that between the columns is left.
    assert_eq!(
        page("td{border:4px solid #000}table,tr{border:hidden}"),
        4 * 40
    );
    // Beside cells that share nothing a column has no border.
    let apart = "table{border-collapse:separate}.c{border:4px solid #000;outline:3px solid #000}";
    assert_eq!(page(apart), 0);
}
#[test]
fn the_rules_of_a_table_stand_between_its_groups_or_its_rows() {
    let page = |rules: &str| {
        Seen::of(&format!(
            "<style>td{{padding:0;width:20px;height:20px}}</style><table rules={rules}>\
             <thead><tr><td><td><tbody><tr><td><td><tr><td><td></table>"
        ))
    };
    let lines = |rules| {
        let s = page(rules);
        [s.ink([10, 0, 1, 80]), s.ink([0, 10, 60, 1])]
    };
    assert_eq!(lines("none"), [0, 0]);
    assert_eq!(lines("groups"), [1, 0]);
    assert_eq!(lines("rows"), [2, 0]);
    assert_eq!(lines("cols"), [0, 1]);
    assert_eq!(lines("all"), [2, 1]);
}
#[test]
fn a_first_letter_that_only_has_a_color_of_its_own_shows_it() {
    let page = |style: &str| Seen::of(&format!("<style>p{{margin:0}}{style}</style><p>Ink"));
    let plain = page("");
    let pale = page("p::first-letter{color:#fff}");
    assert!(plain.ink([0, 0, 8, 20]) > 0);
    assert_eq!(pale.ink([0, 0, 6, 20]), 0);
    assert!(pale.ink([8, 0, 40, 20]) > 0);
}
#[test]
fn what_comes_after_a_block_in_a_line_is_painted_over_the_text_in_that_block() {
    let page = |color: &str| {
        Seen::of(&format!(
            "<span style='border-top:20px solid {color}'>a<div>nn</div>mmmm</span>"
        ))
    };
    // The edge above the last line covers the block that stands there, and the
    // first one has nothing under it.
    assert_eq!(page("#fff").ink([0, 24, 30, 12]), 0);
    assert!(page("transparent").ink([0, 24, 30, 12]) > 0);
}
#[test]
fn the_ground_of_a_row_shows_in_cells_that_were_made_for_what_is_in_it() {
    let seen = Seen::of(
        "<div style='display:table'><div style='display:table-row;background:#000'>
        <div style='width:20px;height:20px'></div></div></div>",
    );
    assert_eq!(seen.ink([2, 2, 16, 16]), 256);
}
#[test]
fn a_box_of_the_old_kind_has_one_line_whose_boxes_keep_their_size() {
    let item = "<div style='background:#000;width:30px;height:10px'></div>";
    let page = |more: &str| {
        Seen::of(&format!(
            "<style>body{{margin:0}}</style>
            <div style='display:-webkit-box;width:40px;{more}'>{item}{item}</div>"
        ))
    };
    let wrapped = page("flex-wrap:wrap");
    assert_eq!(wrapped.ink([0, 0, 60, 10]), 600);
    assert_eq!(wrapped.ink([0, 10, 60, 10]), 0);
    // Its end is where the boxes come to in their direction.
    let back = page("width:100px;-webkit-box-direction:reverse;-webkit-box-pack:end");
    assert_eq!(back.ink([0, 0, 60, 10]), 600);
}
#[test]
fn text_in_an_element_without_a_box_has_the_color_of_that_element() {
    let seen = Seen::of(
        "<div style='color:#000'><span style='display:contents;color:#fff'>word</span></div>",
    );
    assert_eq!(seen.ink([0, 0, 60, 40]), 0);
}
#[test]
fn items_go_on_from_the_number_that_the_styles_of_a_list_set() {
    let list = |ol: &str, says: &str| {
        let html = format!(
            "<style>ol{{list-style:none}}li::before{{content:{says}}}</style>
             <ol style='{ol}'><li>.</li></ol>"
        );
        Seen::of(&html).ink([0, 0, 100, 60])
    };
    let set = list("counter-reset:list-item 7", "counter(list-item)");
    assert_eq!(set, list("", "\"8\""));
    assert_ne!(set, list("", "counter(list-item)"));
}
#[test]
fn what_styles_put_before_an_element_can_be_an_item_with_a_mark() {
    let page = |kind: &str| {
        let html = format!(
            "<style>p{{margin-left:40px}}p::before{{content:'a';display:{kind}}}</style><p>b</p>"
        );
        Seen::of(&html).ink([10, 0, 28, 40])
    };
    assert_eq!(page("block"), 0);
    assert!(page("list-item") > 0);
}
#[test]
fn a_box_that_cuts_off_its_contents_leaves_its_title() {
    let seen = Seen::of(
        "<fieldset style='margin:0;padding:0;overflow:hidden;border:0;
         border-top:16px solid transparent'><legend style='padding:0'>word</legend></fieldset>",
    );
    assert!(seen.ink([0, 0, 100, 24]) > 0);
}
#[test]
fn the_head_of_a_column_goes_where_the_table_says_and_else_to_the_middle() {
    let head = |table: &str| {
        let html = format!(
            "<style>table{{width:200px;border-spacing:0}}th{{padding:0}}</style>
             <table style='{table}'><tr><th>a</table>"
        );
        Seen::of(&html).ink([0, 0, 60, 40])
    };
    assert_eq!(head(""), 0);
    assert!(head("text-align:left") > 0);
}
#[test]
fn an_absolute_wrapper_passes_column_breaks_to_an_inner_set() {
    let seen = Seen::of(
        "<style>section{columns:2;column-fill:auto;gap:0}
          div{position:relative}article{position:absolute}</style>
         <section style='width:100px;height:100px'><div><article>
          <section style='width:50px'><div style='height:400px'>
           <article style='height:400px;width:25px;background:black'></article>
          </div></section>
         </article></div></section>",
    );
    assert_eq!(seen.ink([0, 0, 100, 100]), 10000);
    assert_eq!(seen.ink([0, 100, 100, 40]), 0);
}

#[test]
fn a_static_position_between_rows_continues_from_its_own_column() {
    for display in ["table", "table-row-group"] {
        let seen = Seen::of(&format!(
            "<div style='columns:4;column-fill:auto;gap:0;width:100px;height:100px'>
             <div style='display:{display};position:relative'>
              <div style='display:table-row'><div style='width:25px;height:120px'></div></div>
              <div style='position:absolute;width:100%;height:70%;background:black'></div>
              <div style='display:table-row'><div style='height:280px'></div></div>
             </div></div>"
        ));
        assert_eq!(seen.ink([0, 0, 100, 100]), 25 * 280, "{display}");
        assert_eq!(seen.ink([25, 0, 25, 20]), 0, "{display}");
        assert_eq!(seen.ink([0, 100, 100, 40]), 0, "{display}");
    }
}

#[test]
fn an_earlier_column_has_no_overflow_clip_from_a_later_holder() {
    for contain in ["", "contain:size;"] {
        let seen = Seen::of(&format!(
            "<div style='overflow:clip;width:80px'>
             <div style='columns:2;column-fill:auto;gap:0;width:100px;height:100px'>
              <div style='height:120px'></div>
              <div style='position:relative;overflow-y:clip;height:50px'>
               <div style='position:absolute;top:-50px;width:100%;height:300px;{contain}'>
                <div style='margin-left:100%;width:100%;height:30px;background:black'></div>
               </div>
               <div style='position:absolute;top:-10px;width:100%;height:10px;background:black'></div>
              </div>
             </div></div>"
        ));
        // The first child comes from the previous column. Its ink still
        // stops at the outer clip. The sibling starts in the holder's column.
        assert_eq!(seen.ink([50, 70, 50, 30]), 30 * 30, "{contain}");
        assert_eq!(seen.ink([50, 10, 50, 10]), 0, "{contain}");
    }
}
#[test]
fn each_piece_of_a_box_in_columns_shows_as_much_around_it_as_the_margin_says() {
    let page = Seen::of(
        "<div style='width:100px;columns:2;column-gap:0'>
         <div style='height:100px;overflow:clip;overflow-clip-margin:10px'>
         <div style='width:100px;height:100px;background:#000'></div></div></div>",
    );
    assert_eq!(page.grey(105, 25), 0);
    assert_eq!(page.grey(115, 25), 255);
    assert_eq!(page.grey(105, 65), 255);
}
#[test]
fn the_ground_of_a_column_shows_in_all_of_each_cell_that_begins_there() {
    let seen = Seen::of(
        "<style>td{padding:0;width:20px;height:20px}</style>\
         <table cellspacing=10><col><col style='background:#000'><col>\
         <tr><td><td><td><tr><td colspan=2><td><tr><td><td colspan=2></table>",
    );
    assert_eq!(seen.ink([10, 10, 80, 20]), 400, "one cell of the first row");
    assert_eq!(seen.ink([0, 30, 100, 40]), 0, "one that began before");
    assert_eq!(seen.ink([40, 70, 50, 20]), 1000, "one that goes on");
}
#[test]
fn no_rule_of_a_table_goes_through_a_cell_that_spans_several() {
    let seen = Seen::of(
        "<style>td{padding:0;width:20px;height:20px}</style><table rules=all>\
         <tr><td><td><tr><td colspan=2></table>",
    );
    assert_eq!(seen.ink([0, 10, 60, 1]), 1);
    assert_eq!(seen.ink([0, 30, 60, 1]), 0);
}
#[test]
fn the_back_of_a_box_is_what_shows_when_it_is_turned_and_not_when_it_is_mirrored() {
    let ink = |by: &str| {
        Seen::of(&format!(
            "<div style='width:20px;height:20px;background:#000;backface-visibility:hidden;\
             transform:{by}'></div>"
        ))
        .ink([0, 0, 20, 20])
    };
    assert_eq!(ink("none"), 400);
    assert_eq!(ink("scaleX(-1)"), 400);
    assert_eq!(ink("rotateY(180deg)"), 0);
    assert_eq!(ink("rotateY(180deg) scaleX(-1)"), 0);
}
#[test]
fn a_field_that_is_as_large_as_its_text_shows_that_text() {
    let ink = |style: &str| {
        Seen::of(&format!(
            "<textarea style='border:0;padding:0;margin:0;resize:none;display:block;{style}'>\
             Many</textarea>"
        ))
        .ink([0, 0, 100, 20])
    };
    let told = ink("width:100px;height:40px");
    assert!(told > 0);
    assert_eq!(ink("field-sizing:content"), told);
}
#[test]
fn what_is_chosen_has_the_accent_that_the_page_asks_for() {
    let html = |style: &str| {
        format!(
            "<input type=checkbox checked style='margin:0;display:block;width:20px;height:20px;\
             {style}'>"
        )
    };
    let page = |style: &str| Seen::of(&html(style));
    assert!(page("accent-color:#000").grey(3, 3) < 20);
    assert!(page("accent-color:#eee").grey(3, 3) > 200);
    assert_ne!(page("").grey(3, 3), page("accent-color:#000").grey(3, 3));
    // A sign on something light is dark, and one on something dark is light.
    let sign = |style: &str| {
        let scene = page_of(&html(style)).scene().expect("a page");
        let found = scene.items.iter().find_map(|i| match i {
            Item::Drawing { svg, .. } => svg.split("stroke=\"").nth(1)?.get(..7).map(String::from),
            _ => None,
        });
        found.expect("a sign")
    };
    assert_eq!(sign("accent-color:#000"), "#ffffff");
    assert_eq!(sign("accent-color:#eee"), "#000000");
}
#[test]
fn what_is_moved_with_a_block_in_it_paints_its_ground_below_its_text() {
    let ink = |top: &str| {
        Seen::of(&format!(
            "<body style='margin:0'><div style='padding-top:40px;line-height:20px'>\
             <span style='position:relative;top:{top};background:#ddd'>Many\
             <b style='display:block'>One</b>Two</span></div>"
        ))
    };
    let still = ink("0").ink([0, 40, 100, 20]);
    assert!(still > 0);
    assert_eq!(ink("20px").ink([0, 60, 100, 20]), still);
    assert_eq!(ink("-20px").ink([0, 20, 100, 20]), still);
}

#[test]
fn tables_with_upright_lines_go_on_in_the_next_column() {
    let page = Seen::of(
        "<style>tr{background:black}</style>
        <div style='writing-mode:vertical-lr;width:60px;height:200px;columns:2;column-fill:auto;
            gap:0'><table style='height:100%;border-spacing:10px'>
            <tr style='width:80px'><td></td><td></td></tr></table></div>",
    );
    // The row is 80 wide, of which 50 are in the first column.
    assert_eq!(page.grey(5, 20), 255);
    assert_eq!(page.grey(55, 20), 0);
    assert_eq!(page.grey(65, 20), 255);
    assert_eq!(page.grey(5, 120), 0);
    assert_eq!(page.grey(25, 120), 0);
    assert_eq!(page.grey(35, 120), 255);
}

#[test]
fn the_background_of_a_table_column_shows_in_its_cells_alone_and_is_split_with_them() {
    let table = "<style>td{padding:0}</style><table style='width:100%;border-spacing:10px'>
        <col style='background:black'><tr style='height:40px'><td></td><td></td></tr>
        <tr style='height:40px'><td></td><td></td></tr></table>";
    let page = Seen::of(&format!("<div style='width:100px'>{table}</div>"));
    let shades = [(20, 20), (20, 55), (20, 70), (70, 20)].map(|(x, y)| page.grey(x, y));
    assert_eq!(shades, [0, 255, 0, 255]);
    let page = Seen::of(&format!(
        "<div style='width:200px;height:55px;columns:2;column-fill:auto;gap:0'>{table}</div>"
    ));
    let shades = [(20, 20), (20, 70), (120, 30), (170, 30)].map(|(x, y)| page.grey(x, y));
    assert_eq!(shades, [0, 255, 0, 255]);
}

#[test]
fn the_colors_of_rules_go_on_from_one_line_of_a_flexible_box_to_the_next() {
    let page = Seen::of(
        "<style>i{width:45px;height:20px}</style>
        <div style='display:flex;flex-wrap:wrap;width:100px;gap:10px;
            column-rule:10px solid;column-rule-color:black,#777'><i></i><i></i><i></i><i></i></div>",
    );
    assert_eq!((page.grey(50, 10), page.grey(50, 40)), (0, 119));
}
#[test]
fn a_box_along_lines_with_thousands_of_blocks_in_it_is_painted_once_between_each_two() {
    const MANY: usize = 3000;
    let html = "<span style='background:#ccc'>".to_string() + &"a<div>b</div>".repeat(MANY);
    let scene = page_of(&(html + "a</span>")).scene().expect("a page");
    let tops: Vec<f32> = (scene.items.iter())
        .filter_map(|i| match i {
            Item::Fill { shape, .. } => Some(shape.rect.at[1]),
            _ => None,
        })
        .collect();
    // Two lines lie between one piece and the next, each 20 high.
    assert_eq!(tops.len(), MANY + 1);
    assert!(tops.windows(2).all(|t| (t[1] - t[0] - 40.0).abs() < 1.0));
}
#[test]
fn a_page_that_is_full_of_boxes_gets_no_more_of_those_for_looks_only() {
    let page = |many: usize| {
        let html = "<style>i{float:left}i::before,i::after{content:'x'}</style>".to_string();
        let mut p = page_of(&(html + &"<i></i>".repeat(many)));
        assert!(p.scene().is_some());
        p.page().part::<crate::boxes::Boxes>().boxes()
    };
    // Each has a box, and two others with a text in each of them.
    let few = page(100);
    assert!((500..520).contains(&few), "{few}");
    // There would be 150,000. A slow machine may not come as far as it could.
    let full = page(30_000);
    let most = kobo_flow::held::FULL + 30_000;
    assert!((30_000..most).contains(&full), "{full}");
}
#[test]
fn very_many_boxes_that_float_all_find_what_comes_first_at_once() {
    let html = "<style>i{float:left}p::first-line{color:#ccc}</style><div>".to_string();
    let mut p = page_of(&(html + &"<i>a</i>".repeat(30_000) + "<p>b"));
    let start = std::time::Instant::now();
    assert!(p.scene().is_some());
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(8), "{took:?}");
}
