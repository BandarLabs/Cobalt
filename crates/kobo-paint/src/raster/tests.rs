use super::*;
use crate::scene::{DropShadow, Glyph, Run, Stick};

const BLACK: Color = Color([0, 0, 0, 255]);
const WHITE: Color = Color([255; 4]);

fn at(x: f32, y: f32, w: f32, h: f32) -> Shape {
    Shape {
        rect: Rect {
            at: [x, y],
            size: [w, h],
        },
        ..Shape::default()
    }
}
fn round(x: f32, y: f32, w: f32, h: f32, r: f32) -> Shape {
    Shape {
        radii: [[r; 2]; 4],
        ..at(x, y, w, h)
    }
}
fn box_of(shape: Shape, c: Color) -> Item {
    Item::Fill {
        shape,
        brush: Brush::Solid(c),
    }
}
fn grey(v: u8) -> Color {
    Color([v, v, v, 255])
}
fn window(w: u32, h: u32) -> Window {
    Window {
        top: 0.0,
        width: w,
        height: h,
        scale: 1.0,
        fixed: true,
        stuck: true,
        color: false,
    }
}
fn scene(w: u32, h: u32, items: Vec<Item>) -> Scene {
    Scene {
        size: [w as f32, h as f32],
        ground: WHITE,
        items,
        ..Scene::default()
    }
}
/// Paints a scene as it is for electronic paper.
fn on_paper(scene: &Scene, fonts: &FontBook, window: Window) -> Pixels {
    let mut p = Painter::new();
    p.set_paper(true);
    p.paint(scene, &Bands::of(scene), fonts, window)
}
/// The rows of a small scene, one pixel to one of CSS.
fn rows(w: u32, h: u32, items: Vec<Item>) -> Vec<Vec<u8>> {
    let p = on_paper(&scene(w, h, items), &FontBook::new(), window(w, h));
    p.data.chunks(w as usize).map(<[u8]>::to_vec).collect()
}
fn layer(l: Layer, items: Vec<Item>) -> Vec<Item> {
    let mut all = vec![Item::layer(l)];
    all.extend(items);
    all.push(Item::Pop);
    all
}

#[test]
fn boxes_that_touch_on_the_page_touch_on_the_panel() {
    let r = rows(
        5,
        1,
        vec![
            box_of(at(0.0, 0.0, 1.4, 9.0), BLACK),
            box_of(at(1.4, 0.0, 2.2, 9.0), grey(90)),
        ],
    );
    assert_eq!(r, [[0, 90, 90, 90, 255]]);
}
/// Paints a small scene, and once more with all that is hidden, and says how
/// often it was painted over.
fn both_ways(w: u32, h: u32, items: Vec<Item>) -> [(Vec<u8>, f32); 2] {
    let s = scene(w, h, items);
    [false, true].map(|all| {
        let mut p = Painter::new();
        p.set_paper(true);
        p.set_thorough(all);
        let pixels = p.paint(&s, &Bands::of(&s), &FontBook::new(), window(w, h));
        (pixels.data, p.times_over()[0])
    })
}
#[test]
fn a_screen_is_painted_over_so_often_and_then_only_see_through_boxes_are_left_out() {
    let faint = Color([0, 0, 0, 1]);
    let line = |y: f32| Item::Line {
        from: [0.0, y],
        length: 100.0,
        thickness: 4.0,
        style: LineStyle::Solid,
        color: BLACK,
    };
    let mut items = vec![box_of(at(0.0, 0.0, 100.0, 100.0), faint); 5000];
    items.push(box_of(at(0.0, 0.0, 100.0, 20.0), BLACK));
    items.push(line(80.0));
    items.extend(layer(
        Layer {
            opacity: Some(0.5),
            ..Layer::default()
        },
        vec![box_of(at(0.0, 40.0, 100.0, 20.0), BLACK)],
    ));
    let s = scene(100, 100, items);
    let mut p = Painter::new();
    let mut paint = || {
        p.paint(&s, &Bands::of(&s), &FontBook::new(), window(100, 100))
            .data
    };
    let first = paint();
    let see = |y: usize| first[y * 100 + 50];
    // The box and the line are there, the layer that is seen through is not.
    assert_eq!([see(10), see(80)], [0, 0]);
    assert_eq!(see(50), see(70));
    // Nothing is left over from one screen for the next.
    assert_eq!(first, paint());
    let [over, _] = p.times_over();
    assert!(over < 2500.0, "{over}");
    // A computer that is faster than a reader paints that too.
    let mut p = Painter::new();
    p.set_patience(4);
    let all = p.paint(&s, &Bands::of(&s), &FontBook::new(), window(100, 100));
    let see = |y: usize| all.data[y * 100 + 50];
    assert!(see(50) < see(70), "{} {}", see(50), see(70));
}
#[test]
fn what_an_opaque_box_covers_is_not_painted_and_nobody_sees_that() {
    let whole = || at(0.0, 0.0, 50.0, 50.0);
    let faint = Layer {
        opacity: Some(0.5),
        ..Layer::default()
    };
    let glass = Item::Glass {
        shape: at(0.0, 0.0, 50.0, 12.0),
        blur: 4.0,
        filter: [0.0, 1.0, 1.0, 0.0],
        tint: None,
        through: false,
    };
    let behind = |last: Vec<Item>| {
        let mut items = Vec::new();
        for i in 0..40 {
            let one = at(i as f32, 10.0, 9.0, 28.0);
            items.push(box_of(one, grey(i * 6)));
            items.extend(layer(faint.clone(), vec![box_of(one, BLACK)]));
        }
        items.extend(last);
        let [(some, less), (all, more)] = both_ways(50, 50, items);
        assert_eq!(some, all);
        less / more
    };
    assert!(behind(vec![box_of(whole(), grey(9))]) < 0.1);
    // One with round corners hides what is between them.
    assert!(behind(vec![box_of(round(0.0, 0.0, 50.0, 50.0, 6.0), grey(9))]) < 0.1);
    // Two that hide it together do as well as one.
    let half = |x: f32| box_of(at(x, 0.0, 24.0, 50.0), grey(9));
    let rest = box_of(at(48.0, 0.0, 2.0, 50.0), grey(9));
    assert!(behind(vec![half(0.0), half(24.0), rest]) < 0.1);
    // What lets others through hides nothing, nor does a box in a layer that
    // does. In one that only cuts it does, and goes no further than that.
    assert!(behind(vec![box_of(whole(), Color([9, 9, 9, 200]))]) > 0.7);
    assert!(behind(layer(faint.clone(), vec![box_of(whole(), BLACK)])) > 0.7);
    let cut = |high: f32| Layer {
        clip: Some(at(0.0, 0.0, 50.0, high)),
        ..Layer::default()
    };
    assert!(behind(layer(cut(50.0), vec![box_of(whole(), grey(9))])) < 0.1);
    let some = behind(layer(cut(25.0), vec![box_of(whole(), grey(9))]));
    assert!(some > 0.3, "{some}");
    // A border hides what is behind its sides.
    let border = Item::Border {
        shape: whole(),
        widths: [40.0, 0.0, 0.0, 0.0],
        styles: [LineStyle::Solid; 4],
        colors: [grey(9); 4],
    };
    assert!(behind(vec![border]) < 0.1);
    // What looks at the ground it is on finds that there.
    let line = Item::Line {
        from: [0.0, 24.0],
        length: 50.0,
        thickness: 1.0,
        style: LineStyle::Solid,
        color: grey(100),
    };
    behind(vec![line, box_of(at(0.0, 0.0, 30.0, 50.0), grey(9))]);
    // Glass shows what is behind it before that is covered.
    let low = box_of(at(0.0, 10.0, 50.0, 40.0), grey(9));
    behind(vec![glass, low]);
}
#[test]
fn a_box_behind_hundreds_of_others_is_not_painted_though_they_leave_a_corner_free() {
    let border = |i: i32| Item::Border {
        shape: round(8.0, 0.0, 200.0, 200.0, 20.0),
        widths: [60.0; 4],
        styles: [LineStyle::Solid; 4],
        colors: [0, 60, 120, 180].map(|v| grey((v + i % 40) as u8)),
    };
    let many = |n: i32| {
        // They begin where a square does, and nothing is beside them.
        let mut items = vec![box_of(at(0.0, 0.0, 208.0, 200.0), Color([0, 0, 0, 9]))];
        items.extend((0..n).map(border));
        items.push(box_of(at(90.0, 90.0, 20.0, 20.0), BLACK));
        both_ways(208, 200, items)
    };
    let [(some, _), (all, _)] = many(100);
    assert_eq!(some, all);
    let [(some, less), (all, more)] = many(2000);
    // Hundreds of faint edges on one pixel of a corner are a little less than
    // thousands of them.
    let apart = some.iter().zip(&all).map(|(a, b)| a.abs_diff(*b));
    let apart: Vec<u8> = apart.filter(|d| *d > 0).collect();
    assert!(
        apart.len() < 40 && apart.iter().all(|d| *d < 30),
        "{apart:?}"
    );
    assert!(less < more / 5.0, "{less} of {more}");
}
#[test]
fn a_painting_stops_when_nobody_wants_it_any_more() {
    let faint = Color([0, 0, 0, 1]);
    let s = scene(
        900,
        900,
        vec![box_of(at(0.0, 0.0, 900.0, 900.0), faint); 300],
    );
    let mut p = Painter::new();
    let (bands, fonts, asked) = (Bands::of(&s), FontBook::new(), std::cell::Cell::new(0));
    let is_over = || {
        asked.set(asked.get() + 1);
        asked.get() > 3
    };
    let some = p.paint_unless(&s, &bands, &fonts, window(900, 900), &is_over);
    assert!(some.is_none());
    assert_eq!(asked.get(), 4);
    let all = p.paint_unless(&s, &bands, &fonts, window(900, 900), &|| false);
    assert!(all.is_some());
}
#[test]
fn the_screen_shows_the_page_from_where_it_is_turned_to() {
    let s = scene(2, 40, vec![box_of(at(0.0, 20.0, 1.0, 1.0), BLACK)]);
    let w = Window {
        top: 19.0,
        scale: 2.0,
        ..window(4, 5)
    };
    let p = raster(&s, &FontBook::new(), w);
    let rows: Vec<&[u8]> = p.data.chunks(4).collect();
    let (none, some) = ([255; 4], [0, 0, 255, 255]);
    assert_eq!(rows, [none, none, some, some, none]);
}
#[test]
fn a_bar_that_sticks_goes_along_until_its_box_ends_if_that_is_asked_for() {
    let stick = Stick {
        top: Some(2.0),
        bottom: None,
        least: 0.0,
        most: 1000.0,
    };
    let bar = vec![
        Item::layer(Layer {
            stick: Some(stick),
            ..Layer::default()
        }),
        box_of(at(0.0, 2.0, 1.0, 1.0), BLACK),
        Item::Pop,
    ];
    let s = scene(1, 2000, bar);
    let see = |top: f32, stuck: bool| {
        let w = Window {
            top,
            stuck,
            ..window(1, 3)
        };
        raster(&s, &FontBook::new(), w).data
    };
    assert_eq!(see(0.0, true), [255, 255, 0]);
    assert_eq!(see(900.0, true), [0, 255, 255]);
    assert_eq!(see(900.0, false), [255; 3]);
    // At the end of its box it goes away with that.
    assert_eq!(see(1002.0, true), [0, 255, 255]);
    assert_eq!(see(1003.0, true), [255; 3]);
}
#[test]
fn colors_become_the_greys_of_the_panel_or_stay() {
    let red = Color([255, 0, 0, 255]);
    let s = scene(1, 1, vec![box_of(at(0.0, 0.0, 9.0, 9.0), red)]);
    assert_eq!(raster(&s, &FontBook::new(), window(1, 1)).data, [77]);
    let w = Window {
        color: true,
        ..window(1, 1)
    };
    assert_eq!(raster(&s, &FontBook::new(), w).data, [255, 0, 0]);
}
/// A blue ground with a fine line of this color over its third row.
fn line_over_blue(ink: Color) -> (Scene, Window) {
    let items = vec![
        box_of(at(0., 0., 12., 6.), Color([0, 0, 255, 255])),
        box_of(at(0., 2., 12., 1.), ink),
    ];
    let w = Window {
        color: true,
        ..window(12, 6)
    };
    (scene(12, 6, items), w)
}
#[test]
fn a_fine_line_stands_out_on_paper_that_shows_colors() {
    let line = |ink| {
        let (s, w) = line_over_blue(ink);
        on_paper(&s, &FontBook::new(), w).data[72..75].to_vec()
    };
    // Black is hardly darker than blue, and this green is just as bright.
    assert_eq!(line(BLACK), [63, 63, 63]);
    assert_eq!(line(Color([0, 49, 0, 255])), [34, 83, 34]);
    // What has the very color of the ground is not meant to be seen.
    assert_eq!(line(Color([0, 0, 255, 255])), [0, 0, 255]);
}
#[test]
fn a_fine_line_has_its_own_color_unless_the_host_speaks_of_paper() {
    for ink in [BLACK, Color([0, 49, 0, 255]), Color([0, 0, 255, 255])] {
        let (s, w) = line_over_blue(ink);
        let all = raster(&s, &FontBook::new(), w).data;
        assert_eq!(all[72..75], ink.0[..3]);
    }
}
#[test]
fn a_pale_line_gets_darker_in_greys_only_if_the_host_speaks_of_paper() {
    let s = scene(12, 6, vec![box_of(at(0.0, 2.0, 12.0, 1.0), grey(245))]);
    let (fonts, w) = (FontBook::new(), window(12, 6));
    assert_eq!(on_paper(&s, &fonts, w).data[24..36], [221; 12]);
    assert_eq!(raster(&s, &fonts, w).data[24..36], [245; 12]);
}
#[test]
fn round_corners_leave_out_what_is_beyond_their_bow() {
    let r = rows(6, 6, vec![box_of(round(0.0, 0.0, 6.0, 6.0, 3.0), BLACK)]);
    // A circle of three pixels: its area, and the same from all sides.
    let ink: u32 = r.iter().flatten().map(|&v| 255 - u32::from(v)).sum();
    assert!((f64::from(ink) / 255.0 - 28.27).abs() < 0.3, "{ink}");
    assert_eq!(r[0], r[5]);
    assert_eq!(r[2], [16, 0, 0, 0, 0, 16]);
    let column: Vec<u8> = r.iter().map(|r| r[0]).collect();
    assert_eq!(column, r[0]);
}
#[test]
fn a_fine_border_is_a_whole_pixel_and_dark_enough_to_be_seen() {
    let border = |width: f32, c: Color| Item::Border {
        shape: at(0.0, 0.0, 4.0, 3.0),
        widths: [width; 4],
        styles: [LineStyle::Solid; 4],
        colors: [c; 4],
    };
    let r = rows(4, 3, vec![border(0.4, BLACK)]);
    assert_eq!(r, [[0; 4], [0, 255, 255, 0], [0; 4]]);
    let r = rows(4, 3, vec![border(1.0, grey(245))]);
    assert_eq!(r[0], [221; 4]);
}
#[test]
fn sides_of_two_colors_meet_on_a_slant_and_sides_of_one_leave_no_trace() {
    let border = |colors: [Color; 4], styles| Item::Border {
        shape: at(0.0, 0.0, 8.0, 8.0),
        widths: [3.0; 4],
        styles: [styles; 4],
        colors,
    };
    let two = [BLACK, grey(100), BLACK, grey(100)];
    let r = rows(8, 8, vec![border(two, LineStyle::Solid)]);
    assert_eq!(r[1][4], 0);
    assert_eq!(r[4][1], 100);
    assert_eq!(r[1][0], 100);
    assert_eq!(r[4][4], 255);
    // Nothing of the page is seen between them.
    assert!((0..3).all(|i| r[i][i] <= 60 && r[7 - i][i] <= 60), "{r:?}");
    let r = rows(8, 8, vec![border([BLACK; 4], LineStyle::Double)]);
    assert_eq!(r[0], [0; 8]);
    assert_eq!(r[1], [0, 255, 255, 255, 255, 255, 255, 0]);
    assert_eq!(r[2], [0, 255, 0, 0, 0, 0, 255, 0]);
}
#[test]
fn a_border_ends_where_what_is_in_it_begins_however_large_its_layer_is() {
    for i in 0..20 {
        let from = 1.0 + i as f32 * 0.07;
        let border = Item::Border {
            shape: at(from, from, 20.0, 20.0),
            widths: [4.0; 4],
            styles: [LineStyle::Solid; 4],
            colors: [BLACK; 4],
        };
        let ground = box_of(at(from + 4.0, from + 4.0, 12.0, 12.0), grey(100));
        let l = Layer {
            matrix: Some([1.13, 0.0, 0.0, 1.13, 0.0, 0.0]),
            ..Layer::default()
        };
        let r = rows(32, 32, layer(l, vec![ground, border]));
        let row: Vec<u8> = r[14].iter().copied().filter(|v| *v < 255).collect();
        assert!((22..=23).contains(&row.len()), "{from}: {row:?}");
        assert!(
            r[14]
                .windows(2)
                .filter(|p| (p[0] == 255) != (p[1] == 255))
                .count()
                == 2
        );
    }
}
#[test]
fn dashes_begin_and_end_with_a_dash() {
    let border = Item::Border {
        shape: at(0.0, 0.0, 24.0, 9.0),
        widths: [3.0, 0.0, 0.0, 0.0],
        styles: [LineStyle::Dashed; 4],
        colors: [BLACK; 4],
    };
    let r = rows(24, 9, vec![border]);
    let text: String = r[1]
        .iter()
        .map(|&v| if v == 0 { '#' } else { '.' })
        .collect();
    assert_eq!(text, "######...######...######");
}
#[test]
fn a_layer_is_seen_through_as_one() {
    let two = vec![
        box_of(at(0.0, 0.0, 2.0, 1.0), BLACK),
        box_of(at(1.0, 0.0, 2.0, 1.0), BLACK),
    ];
    let l = Layer {
        opacity: Some(0.5),
        ..Layer::default()
    };
    assert_eq!(rows(4, 1, layer(l, two)), [[127, 127, 127, 255]]);
}
#[test]
fn what_is_cut_off_is_not_seen_and_what_is_turned_goes_with_its_layer() {
    let l = Layer {
        clip: Some(at(1.0, 0.0, 2.0, 1.0)),
        ..Layer::default()
    };
    let all = vec![box_of(at(0.0, 0.0, 9.0, 9.0), BLACK)];
    assert_eq!(rows(4, 2, layer(l, all)), [[255, 0, 0, 255], [255; 4]]);
    // A quarter to the right about the corner, and then back into view.
    let l = Layer {
        matrix: Some([0.0, 1.0, -1.0, 0.0, 3.0, 0.0]),
        ..Layer::default()
    };
    let one = vec![box_of(at(0.0, 0.0, 2.0, 1.0), BLACK)];
    let r = rows(3, 3, layer(l, one));
    assert_eq!(r, [[255, 255, 0], [255, 255, 0], [255; 3]]);
}
#[test]
fn filters_masks_and_multiplying_change_only_what_is_there() {
    let half = || vec![box_of(at(0.0, 0.0, 1.0, 1.0), grey(40))];
    let l = Layer {
        filter: Some([0.0, 1.0, 1.0, 1.0]),
        ..Layer::default()
    };
    assert_eq!(rows(2, 1, layer(l, half())), [[215, 255]]);
    let l = Layer {
        mask: Some(vec![box_of(at(1.0, 0.0, 1.0, 1.0), WHITE)].into()),
        ..Layer::default()
    };
    let wide = vec![box_of(at(0.0, 0.0, 9.0, 9.0), BLACK)];
    assert_eq!(rows(3, 1, layer(l, wide)), [[255, 0, 255]]);
    let l = Layer {
        blend: Blend::Multiply,
        ..Layer::default()
    };
    let mut all = vec![box_of(at(0.0, 0.0, 1.0, 1.0), grey(128))];
    all.extend(layer(l, vec![box_of(at(0.0, 0.0, 2.0, 1.0), grey(128))]));
    assert_eq!(rows(3, 1, all), [[64, 128, 255]]);
}
#[test]
fn masks_are_taken_from_each_other_and_cut_by_each_other() {
    for (blend, want) in [
        (Blend::Erase, [0, 255, 0, 255]),
        (Blend::Keep, [255, 0, 255, 255]),
        (Blend::Beyond, [255; 4]),
        (Blend::Either, [0, 255, 0, 255]),
    ] {
        let l = Layer {
            blend,
            ..Layer::default()
        };
        let mut mask = vec![box_of(at(0.0, 0.0, 3.0, 1.0), WHITE)];
        mask.extend(layer(l, vec![box_of(at(1.0, 0.0, 1.0, 1.0), WHITE)]));
        let l = Layer {
            mask: Some(mask.into()),
            ..Layer::default()
        };
        let wide = vec![box_of(at(0.0, 0.0, 9.0, 9.0), BLACK)];
        assert_eq!(rows(4, 1, layer(l, wide)), [want], "{blend:?}");
    }
}
#[test]
fn a_mask_beyond_another_is_left_only_where_that_one_is_not() {
    let l = Layer {
        blend: Blend::Beyond,
        ..Layer::default()
    };
    let mut mask = vec![box_of(at(0.0, 0.0, 2.0, 1.0), WHITE)];
    mask.extend(layer(l, vec![box_of(at(1.0, 0.0, 2.0, 1.0), WHITE)]));
    let l = Layer {
        mask: Some(mask.into()),
        ..Layer::default()
    };
    let wide = vec![box_of(at(0.0, 0.0, 9.0, 9.0), BLACK)];
    assert_eq!(rows(4, 1, layer(l, wide)), [[255, 255, 0, 255]]);
}
#[test]
fn a_shadow_falls_far_from_what_is_beside_the_page() {
    let l = Layer {
        shadow: Some(DropShadow {
            offset: [1001.0, 0.0],
            sigma: 0.0,
            color: grey(100),
        }),
        ..Layer::default()
    };
    let one = vec![box_of(at(-1000.0, 0.0, 2.0, 1.0), grey(40))];
    assert_eq!(rows(4, 1, layer(l, one)), [[255, 100, 100, 255]]);
}
#[test]
fn a_quarter_turn_keeps_edges_sharp_however_flat_it_is() {
    let l = Layer {
        matrix: Some([0.0, 0.5, -1.0, 0.0, 3.0, 0.0]),
        ..Layer::default()
    };
    let one = vec![box_of(at(0.0, 0.0, 4.0, 1.0), BLACK)];
    let r = rows(4, 3, layer(l, one));
    assert_eq!(r, [[255, 255, 0, 255], [255, 255, 0, 255], [255; 4]]);
}
#[test]
fn what_is_in_a_layer_casts_its_shadow_where_nothing_covers_it() {
    let shadow = Some(DropShadow {
        offset: [2.0, 0.0],
        sigma: 0.0,
        color: grey(100),
    });
    let l = Layer {
        shadow,
        ..Layer::default()
    };
    let one = vec![box_of(at(1.0, 0.0, 3.0, 1.0), grey(40))];
    assert_eq!(
        rows(7, 1, layer(l, one)),
        [[255, 40, 40, 40, 100, 100, 255]]
    );
}
#[test]
fn what_is_behind_glass_is_soft_and_what_is_beside_it_is_not() {
    let page = vec![
        box_of(at(0.0, 0.0, 6.0, 3.0), grey(0)),
        Item::Glass {
            shape: at(2.0, 0.0, 8.0, 3.0),
            blur: 1.0,
            filter: [0.0, 1.0, 1.0, 0.0],
            tint: None,
            through: false,
        },
    ];
    let r = &rows(12, 3, page)[1];
    assert_eq!((r[1], r[2], r[10], r[11]), (0, 0, 255, 255));
    assert!(r[5] > 20 && r[5] < 128 && r[6] > 128 && r[6] < 235, "{r:?}");
}
#[test]
fn glass_under_a_mask_is_seen_only_where_the_mask_is() {
    let mask = vec![box_of(at(0.0, 0.0, 6.0, 3.0), BLACK)];
    let page = vec![
        box_of(at(0.0, 0.0, 4.0, 3.0), BLACK),
        box_of(at(8.0, 0.0, 4.0, 3.0), BLACK),
        Item::layer(Layer {
            mask: Some(mask.into()),
            ..Layer::default()
        }),
        Item::Glass {
            shape: at(0.0, 0.0, 12.0, 3.0),
            blur: 0.0,
            filter: [0.0, 1.0, 1.0, 1.0],
            tint: None,
            through: true,
        },
        Item::Pop,
    ];
    let r = &rows(12, 3, page)[1];
    assert_eq!(r[..], [255, 255, 255, 255, 0, 0, 255, 255, 0, 0, 0, 0]);
}
#[test]
fn a_gradient_goes_evenly_from_one_color_to_the_other() {
    let brush = Brush::Linear {
        from: [0.0, 0.0],
        to: [5.0, 0.0],
        stops: vec![(0.0, BLACK), (1.0, grey(250))],
        repeats: false,
    };
    let fill = Item::Fill {
        shape: at(0.0, 0.0, 6.0, 1.0),
        brush,
    };
    assert_eq!(rows(6, 1, vec![fill]), [[25, 75, 125, 175, 225, 250]]);
}
#[test]
fn a_shadow_is_soft_even_on_all_sides_and_not_under_its_box() {
    let shadow = Item::Shadow {
        shape: at(10.0, 10.0, 10.0, 10.0),
        offset: [0.0; 2],
        blur: 6.0,
        spread: 0.0,
        color: BLACK,
        inset: false,
    };
    let r = rows(30, 30, vec![shadow]);
    assert_eq!(r[15][10..20], [255; 10]);
    assert_eq!(
        r[15][..10],
        r[15].iter().rev().take(10).copied().collect::<Vec<_>>()
    );
    assert!(r[15][3..10].windows(2).all(|p| p[0] > p[1]), "{:?}", r[15]);
    // Right at the edge of something large and soft there is half of it.
    assert!((130..165).contains(&r[15][9]), "{}", r[15][9]);
}
#[test]
fn a_picture_kept_in_greys_is_painted_like_the_one_in_colors() {
    let points = |x: u32, y: u32| {
        let clear = if x > 30 && y > 20 { 90 } else { 255 };
        [(x * 4) as u8, (y * 5) as u8, (x * y) as u8, clear]
    };
    let colors = |clear: bool| Image {
        size: [60, 50],
        rgba: (0..60 * 50)
            .flat_map(|i| {
                let [r, g, b, a] = points(i % 60, i / 60);
                [r, g, b, if clear { a } else { 255 }]
            })
            .collect(),
    };
    for (clear, each) in [(false, 1), (true, 2)] {
        let many = colors(clear);
        let few = many.clone().lean(usize::MAX, true).expect("it is whole");
        assert_eq!((many.each(), few.each()), (Some(4), Some(each)));
        for size in [[60, 50], [23, 17], [90, 120]] {
            let to = Area::new(0, 0, size[0], size[1]);
            let painted = |i: &Image| {
                let p = picture::Patch::<1>::scaled(i, to, to, false).expect("a picture");
                (p.color, p.alpha)
            };
            assert!(painted(&many) == painted(&few), "{size:?} {clear}");
        }
        // One that has to do with fewer pixels keeps its shape and its light.
        let less = many.clone().lean(1000, true).expect("it is whole");
        assert_eq!((less.size, less.each()), ([30, 25], Some(each)));
    }
}
#[test]
fn a_picture_gets_smaller_by_all_its_pixels_and_repeats_from_where_it_is() {
    let image = |size: [u32; 2], greys: &[u8]| Image {
        size,
        rgba: greys.iter().flat_map(|&v| [v, v, v, 255]).collect(),
    };
    let show = |image, w: f32, h: f32, x: f32, repeats, pixelated| Item::Image {
        image,
        to: at(x, 0.0, w, h).rect,
        shown: at(0.0, 0.0, 6.0, 1.0),
        repeats: [repeats; 2],
        pixelated,
    };
    let four = image([4, 2], &[0, 0, 255, 255, 0, 0, 255, 255]);
    let r = rows(6, 1, vec![show(four.clone(), 2.0, 1.0, 1.0, true, false)]);
    assert_eq!(r, [[255, 0, 255, 0, 255, 0]]);
    let r = rows(6, 1, vec![show(four, 2.0, 1.0, 1.0, false, false)]);
    assert_eq!(r, [[255, 0, 255, 255, 255, 255]]);
    let two = image([2, 1], &[10, 200]);
    let r = rows(6, 1, vec![show(two, 6.0, 1.0, 0.0, false, true)]);
    assert_eq!(r, [[10, 10, 10, 200, 200, 200]]);
    // Half as large, each pixel is the middle of the two in it.
    let paper = image([4, 1], &[0, 255, 255, 255]);
    let r = rows(6, 1, vec![show(paper, 2.0, 1.0, 0.0, false, false)]);
    assert_eq!(r[0][..2], [128, 255]);
}
#[test]
fn tiles_stand_at_every_step_within_their_shape() {
    let tiles = Item::Tiles {
        items: vec![box_of(at(0.0, 0.0, 1.0, 1.0), BLACK)].into(),
        tile: at(0.0, 0.0, 2.0, 1.0).rect,
        step: [3.0, 2.0],
        shown: at(0.0, 0.0, 6.0, 9.0),
    };
    let r = rows(8, 3, vec![tiles]);
    let one = [0, 255, 255, 0, 255, 255, 255, 255];
    assert_eq!(r, [one, [255; 8], one]);
}
#[test]
fn text_stands_on_whole_pixels_and_pale_text_is_dark_enough_to_read() {
    let fonts = FontBook::new();
    let font = kobo_flow::style::Font {
        family: "Arial".into(),
        size: 20.0,
        ..Default::default()
    };
    let paint = |y: f32, c: Color| {
        let items = fonts.runs(&font, "HH", [2.0, y], c);
        let s = scene(40, 30, items.into_iter().map(Item::Text).collect());
        on_paper(&s, &fonts, window(40, 30)).data
    };
    let own = paint(20.0, BLACK);
    assert_eq!(own, paint(20.4, BLACK));
    // The feet of the letters end with the pixel above the line.
    assert!(own[19 * 40..20 * 40].contains(&0));
    assert!(own[20 * 40..].iter().all(|&v| v == 255));
    let darkest = |c: Color| paint(20.0, c).into_iter().min().unwrap();
    assert_eq!(darkest(grey(240)), 187);
    assert_eq!(darkest(grey(100)), 100);
    // What has the very color of the paper is not meant to be seen.
    assert_eq!(darkest(WHITE), 255);
}
#[test]
fn lines_of_text_in_one_item_are_painted_as_if_each_had_its_own() {
    let fonts = FontBook::new();
    let font = kobo_flow::style::Font {
        family: "serif".into(),
        size: 15.0,
        ..Default::default()
    };
    let (mut apart, mut together) = (Vec::new(), Vec::new());
    let dark = box_of(at(0.0, 700.0, 60.0, 90.0), grey(70));
    for i in 0..200 {
        let at = [3.3 + (i % 7) as f32, 10.4 + 9.7 * i as f32];
        // The ground is dark under some of them, and pale text is made darker
        // for each by what is behind it.
        if i == 90 {
            apart.push(dark.clone());
            together.push(dark.clone());
        }
        let shade = grey(if i % 50 < 40 { 0 } else { 200 });
        for r in fonts.runs(&font, "Ag\u{301}y", at, shade) {
            apart.push(Item::Text(r.clone()));
            Item::add_text(&mut together, r);
        }
    }
    for i in 0..200 {
        let (at, long) = ([5.0, 12.4 + 9.7 * i as f32], 20.0 + (i % 9) as f32);
        let look = (1.0, LineStyle::Solid, grey(if i < 100 { 0 } else { 90 }));
        apart.push(Item::Line {
            from: at,
            length: long,
            thickness: look.0,
            style: look.1,
            color: look.2,
        });
        Item::add_stroke(&mut together, look, at, long);
    }
    assert!(together.len() < 30, "{}", together.len());
    let [a, b] = [apart, together].map(|items| scene(60, 2000, items));
    for top in [0.0, 333.3, 690.0, 1500.0] {
        let w = Window {
            top,
            ..window(60, 200)
        };
        assert!(on_paper(&a, &fonts, w).data == on_paper(&b, &fonts, w).data);
    }
}
#[test]
fn things_that_make_no_sense_are_painted_without_harm() {
    let odd = [f32::NAN, f32::INFINITY, -1.0e30, 1.0e30, 0.0, -5.0];
    let mut items = Vec::new();
    for a in odd {
        for b in odd {
            let shape = round(a, b, b, a, a);
            items.push(box_of(shape, BLACK));
            items.push(Item::Border {
                shape,
                widths: [a, b, a, b],
                styles: [
                    LineStyle::Dotted,
                    LineStyle::Dashed,
                    LineStyle::Groove,
                    LineStyle::Solid,
                ],
                colors: [BLACK; 4],
            });
            items.push(Item::Shadow {
                shape,
                offset: [a, b],
                blur: b.clamp(-9.0, 40.0),
                spread: a.clamp(-9.0, 40.0),
                color: BLACK,
                inset: a > b,
            });
            items.push(Item::Line {
                from: [a, b],
                length: b,
                thickness: a,
                style: LineStyle::Wavy,
                color: BLACK,
            });
            items.push(Item::Text(Run {
                face: Default::default(),
                size: a,
                at: [b, a],
                glyphs: vec![Glyph { id: 5, at: [a, b] }].into(),
                color: BLACK,
                fake_bold: true,
                fake_italic: true,
                blur: b.clamp(-9.0, 40.0),
                stroke: a.clamp(-9.0, 40.0),
                edged: false,
            }));
            items.push(Item::layer(Layer {
                matrix: Some([a, b, b, a, a, b]),
                ..Layer::default()
            }));
            items.push(box_of(at(0.0, 0.0, 5.0, 5.0), BLACK));
            items.push(Item::Pop);
        }
    }
    items.push(Item::Pop);
    assert_eq!(rows(9, 9, items).len(), 9);
}

#[test]
fn a_shadow_as_soft_as_a_page_likes_takes_no_more_room_than_the_screen() {
    for (r, blur) in [
        (0.0, 1.0e5),
        (9.0, 1.0e5),
        (9.0, f32::INFINITY),
        (4.0e6, 30.0),
    ] {
        let shadow = Item::Shadow {
            shape: round(5.0, 5.0, 9.0e6, 9.0e6, r),
            offset: [0.0; 2],
            blur,
            spread: 1.0e5,
            color: grey(0),
            inset: false,
        };
        let l = Layer {
            matrix: Some([1.0e20, 0.0, 0.0, 1.0e20, 0.0, 0.0]),
            ..Layer::default()
        };
        let items = [vec![shadow.clone()], layer(l, vec![shadow])].concat();
        assert_eq!(rows(40, 30, items).len(), 30);
    }
}

#[test]
fn what_stays_in_place_is_painted_among_the_things_it_lies_between() {
    let one = |x: f32, v: u8| box_of(at(x, 0.0, 2.0, 1.0), grey(v));
    let s = Scene {
        fixed: vec![one(1.0, 2)],
        between: vec![(1, 1)],
        ..scene(4, 1, vec![one(0.0, 1), one(2.0, 3)])
    };
    let greys = |fixed| {
        let w = Window {
            fixed,
            ..window(4, 1)
        };
        raster(&s, &FontBook::new(), w).data
    };
    assert_eq!(greys(true), [1, 2, 3, 3]);
    assert_eq!(greys(false), [1, 1, 3, 3]);
}
#[test]
fn thousands_of_nearly_empty_layers_do_not_repaint_the_whole_screen() {
    let faint = Layer {
        opacity: Some(0.5),
        ..Layer::default()
    };
    let turn = Layer {
        matrix: Some([0.0, 1.0, -1.0, 0.0, 1000.0, 0.0]),
        ..Layer::default()
    };
    let nothing = box_of(at(0.0, 0.0, 1000.0, 1000.0), Color([0; 4]));
    let dot = box_of(at(3.0, 2.0, 1.0, 1.0), BLACK);
    // The dot is three to the right in its layer, so it stands three down, in
    // the third column from the right.
    for (l, items, dark) in [
        (faint, vec![nothing.clone()], None),
        (turn, vec![nothing, dot], Some([997, 3])),
    ] {
        let one = layer(l, items);
        let all = one.iter().cloned().cycle().take(one.len() * 4_000);
        let s = scene(1000, 1000, all.collect());
        let mut painter = Painter::new();
        let pixels = painter.paint(&s, &Bands::of(&s), &FontBook::new(), window(1000, 1000));
        assert_eq!(pixels.data.len(), 1_000_000);
        for (y, row) in pixels.data.chunks_exact(1000).enumerate() {
            for (x, v) in row.iter().enumerate() {
                assert_eq!(*v == 0, dark == Some([x, y]), "{x} {y}");
            }
        }
        // Once the screen's work budget is spent, only the dots and the
        // cost of visiting the remaining items should count. Allow another
        // budget for both. Clearing a surface per layer would take 4,000 passes.
        let [over, limit] = painter.times_over();
        let budget = limit + budget::LEAST as f32 / pixels.data.len() as f32;
        assert!(over < 2.0 * budget, "{over}");
    }
}

/// As [`turned`] says it, with nothing left out.
fn turned_one_by_one<const N: usize>(
    from: &Surface<N>,
    m: &[f32; 6],
    lean: Option<&Lean>,
    within: &Area,
) -> Surface<N> {
    let mut out = Surface::clear(*within);
    let Some(back) = opposite(m) else { return out };
    let alpha = from.alpha.as_deref().unwrap_or_default();
    let count = within.width();
    for y in within.top..within.bottom {
        for x in within.left..within.right {
            let p = through(&back, [x as f32 + 0.5, y as f32 + 0.5]);
            let p = match lean {
                Some(l) => match l.back(p) {
                    Some(p) => p,
                    None => continue,
                },
                None => p,
            };
            let (px, py) = (p[0] - 0.5, p[1] - 0.5);
            let (left, top) = (px.floor(), py.floor());
            // A quarter turn meets the pixels as they are.
            let near = |v: f32| {
                if v < 0.002 {
                    0.0
                } else if v > 0.998 {
                    1.0
                } else {
                    v
                }
            };
            let (fx, fy) = (near(px - left), near(py - top));
            let mut color = [0.0; N];
            let mut through = 0.0;
            for (dx, dy, part) in [
                (0, 0, (1.0 - fx) * (1.0 - fy)),
                (1, 0, fx * (1.0 - fy)),
                (0, 1, (1.0 - fx) * fy),
                (1, 1, fx * fy),
            ] {
                let (sx, sy) = (whole(left) + dx, whole(top) + dy);
                let a = &from.area;
                if part == 0.0 || sx < a.left || sx >= a.right || sy < a.top || sy >= a.bottom {
                    continue;
                }
                let at = from.at(sx, sy);
                through += part * alpha.get(at).map_or(255.0, |&a| f32::from(a));
                for (c, &v) in color.iter_mut().zip(&from.color[at]) {
                    *c += part * f32::from(v);
                }
            }
            let at = (y - within.top) as usize * count + (x - within.left) as usize;
            out.color[at] = color.map(|c| (c + 0.5) as u8);
            if let Some(a) = &mut out.alpha {
                a[at] = (through + 0.5) as u8;
            }
        }
    }
    out
}
#[test]
fn a_layer_is_turned_as_if_each_pixel_were_looked_for_by_itself() {
    let area = Area::new(3, 5, 43, 31);
    let mut seed = 5u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as u8
    };
    let mut ring = Surface::<3>::clear(area);
    let mut full = Surface::<3>::clear(area);
    let mut opaque = Surface::<3>::clear(area);
    opaque.alpha = None;
    for i in 0..ring.color.len() {
        let color = [next(), next(), next()];
        (full.color[i], opaque.color[i]) = (color, color);
        let (x, y) = ((i % 40) as i32 - 20, (i / 40) as i32 - 13);
        if (80..140).contains(&(x * x + y * y)) {
            ring.color[i] = color;
        }
        for s in [&mut ring, &mut full] {
            let is_there = s.color[i] != [0; 3];
            if let (Some(a), true) = (&mut s.alpha, is_there) {
                a[i] = 200;
            }
        }
    }
    let mut ways = vec![
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        [0.0, 1.0, -1.0, 0.0, 60.0, 0.0],
        [-1.0, 0.0, 0.0, -1.0, 50.0, 50.0],
        [0.01, 0.0, 0.0, 3.0, 20.0, 0.0],
        [2.5, 0.0, 1.5, 0.4, -9.0, 7.0],
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ];
    for i in 0..24 {
        let (sin, cos) = (i as f32 * 0.27).sin_cos();
        ways.push([cos, sin, -sin, cos, 25.0 - i as f32, 22.0]);
    }
    let all = [
        Area::new(-30, -30, 90, 90),
        Area::new(10, 12, 20, 13),
        Area::new(200, 200, 210, 210),
    ];
    for m in &ways {
        for within in &all {
            for from in [&ring, &full, &opaque] {
                let (a, b) = (
                    turned(from, m, None, within),
                    turned_one_by_one(from, m, None, within),
                );
                assert!(a.color == b.color && a.alpha == b.alpha, "{m:?}");
            }
        }
    }
}
/// What some items look like when they are painted with each of their pixels,
/// then as they are for a reader: at once, and row by row.
fn at_once_and_in_rows(items: Vec<Item>, scale: f32) -> [Vec<u8>; 3] {
    let (wide, high, each) = (900, 1200, 200);
    let s = scene(wide, high, items);
    let (bands, fonts) = (Bands::of(&s), FontBook::new());
    let dots = |v: u32| (v as f32 * scale) as u32;
    let part = |top: u32, high: u32, all: bool| {
        let window = Window {
            top: top as f32,
            scale,
            stuck: false,
            ..window(dots(wide), dots(high))
        };
        let mut painter = Painter::new();
        painter.set_paper(true);
        painter.set_thorough(all);
        painter.paint(&s, &bands, &fonts, window).data
    };
    let rows = (0..high / each).flat_map(|n| part(n * each, each, false));
    let whole = [true, false].map(|all| part(0, high, all));
    let [all, once] = whole;
    [all, once, rows.collect()]
}
#[test]
fn what_is_soft_looks_the_same_painted_at_once_and_row_by_row() {
    let turn = |degrees: f32| {
        let (s, c) = degrees.to_radians().sin_cos();
        Some([c, s, -s, c, 300.0, 40.0])
    };
    let shadow = |sigma: f32, y: f32| {
        Some(DropShadow {
            offset: [30.0, y],
            sigma,
            color: BLACK,
        })
    };
    let layers = [
        ("a blur", 56.0, None, None),
        ("a wide blur", 150.0, None, None),
        ("a blur that is turned", 56.0, None, turn(40.0)),
        ("a wide blur that is turned", 120.0, None, turn(75.0)),
        ("a shadow", 0.0, shadow(20.0, 150.0), None),
        (
            "a shadow that is turned",
            0.0,
            shadow(20.0, 150.0),
            turn(30.0),
        ),
    ];
    for (name, blur, shadow, matrix) in layers {
        let l = Layer {
            blur,
            shadow,
            matrix,
            ..Layer::default()
        };
        let items = layer(
            l,
            vec![box_of(round(150.0, 310.0, 400.0, 380.0, 90.0), BLACK)],
        );
        for scale in [1.0, 2.0] {
            let [all, once, rows] = at_once_and_in_rows(items.clone(), scale);
            assert!(all.iter().any(|v| *v < 130), "{name} is there");
            let far = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max();
            let off = far(&all, &once);
            // Wider ones are not painted as they are without being made small.
            let is_wide = blur * scale * 3.0 > 400.0;
            assert!(
                is_wide || off <= Some(5),
                "{name} at {scale}: {off:?} from all"
            );
            let off = far(&once, &rows);
            assert!(off <= Some(2), "{name} at {scale}: {off:?} from row to row");
        }
    }
}
/// A page may have any number of layers with a word in each that is so soft
/// that nothing is left of it. To lay each of them over the whole screen took
/// longer than all else.
#[test]
fn layers_too_soft_to_be_seen_are_no_work() {
    let soft = |sigma: f32, w: f32| {
        let l = Layer {
            blur: sigma,
            ..Layer::default()
        };
        let items = layer(l, vec![box_of(at(100.0, 100.0, w, 3.0), BLACK)]);
        let all = (0..200).flat_map(|_| items.clone()).collect();
        both_ways(300, 300, all)[0].clone()
    };
    let (screen, over) = soft(500.0, 2.0);
    assert!(screen.iter().all(|v| *v == 255));
    assert!(over < 500.0, "{over}");
    // This much of it is seen.
    let (screen, _) = soft(20.0, 60.0);
    assert!(screen[101 * 300 + 130] < 200);
}
