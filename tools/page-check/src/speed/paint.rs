//! Screens as large as that of the reader, painted from scenes made here.

use super::{megabytes, milliseconds};
use kobo_flow::style::Font;
use kobo_paint::scene::{Brush, Color, Image, Item, Layer, LineStyle, Rect, Scene, Shape};
use kobo_paint::{Bands, FontBook, Painter, Window};

const WORDS: &str = "The house stood on a slight rise just on the edge of the village. It stood on its own and looked out over a broad spread of farmland, and nobody would have called it a fine one. ";

fn rect(x: f32, y: f32, w: f32, h: f32) -> Shape {
    Shape {
        rect: Rect {
            at: [x, y],
            size: [w, h],
        },
        ..Shape::default()
    }
}
/// A page of text with a heading now and then, as long as many screens.
fn article(fonts: &FontBook, high: f32) -> Scene {
    let mut s = Scene {
        size: [536.0, high],
        ground: Color([255; 4]),
        ..Scene::default()
    };
    let words: Vec<&str> = WORDS.split(' ').collect();
    let (mut y, mut next) = (24.0, 0);
    for line in 0.. {
        if y > high {
            break;
        }
        let head = line % 14 == 0;
        let font = Font {
            family: if head { "Arial" } else { "serif" }.into(),
            size: if head { 24.0 } else { 16.0 },
            weight: if head { 700.0 } else { 400.0 },
            ..Font::default()
        };
        let count = if head { 5 } else { 12 };
        let text: Vec<&str> = (0..count)
            .map(|i| words[(next + i) % words.len()])
            .collect();
        next += count;
        let ink = Color([34, 34, 34, 255]);
        let runs = fonts.runs(&font, &text.join(" "), [16.0, y], ink);
        s.items.extend(runs.into_iter().map(Item::Text));
        y += if head { 40.0 } else { 24.0 };
    }
    s
}
/// Cards with round corners, shadows and photos, some of them see-through.
fn cards(fonts: &FontBook) -> Scene {
    let mut s = article(fonts, 635.0);
    let rgba: Vec<u8> = (0..1200 * 800u32)
        .flat_map(|i| [(i % 251) as u8, (i / 1200 % 241) as u8, (i % 97) as u8, 255])
        .collect();
    let image = Image {
        size: [1200, 800],
        rgba: rgba.into(),
    };
    for n in 0..6 {
        let (x, y) = ((n % 2) as f32 * 260.0 + 10.0, (n / 2) as f32 * 205.0 + 10.0);
        let mut card = rect(x, y, 250.0, 190.0);
        card.radii = [[12.0; 2]; 4];
        s.items.push(Item::Shadow {
            shape: card,
            offset: [0.0, 4.0],
            blur: 16.0,
            spread: 0.0,
            color: Color([0, 0, 0, 64]),
            inset: false,
        });
        s.items.push(Item::Fill {
            shape: card,
            brush: Brush::Linear {
                from: [x, y],
                to: [x, y + 190.0],
                stops: vec![(0.0, Color([255; 4])), (1.0, Color([220, 220, 220, 255]))],
                repeats: false,
            },
        });
        s.items.push(Item::layer(Layer {
            clip: Some(card),
            opacity: (n % 2 == 0).then_some(0.8),
            ..Layer::default()
        }));
        s.items.push(Item::Image {
            image: image.clone(),
            to: rect(x, y, 250.0, 140.0).rect,
            shown: rect(x, y, 250.0, 140.0),
            repeats: [false; 2],
            pixelated: false,
        });
        s.items.push(Item::Pop);
        s.items.push(Item::Border {
            shape: card,
            widths: [1.0; 4],
            styles: [LineStyle::Solid; 4],
            colors: [Color([200, 200, 200, 255]); 4],
        });
    }
    s
}

pub fn all() {
    let fonts = FontBook::new();
    let window = |top: f32, color| Window {
        top,
        width: 1072,
        height: 1270,
        scale: 2.0,
        fixed: true,
        stuck: true,
        color,
    };
    let row = |step: &str, times: usize, f: &mut dyn FnMut(usize)| {
        let (before, base) = (milliseconds(), megabytes());
        (0..times).for_each(&mut *f);
        let time = (milliseconds() - before) / times as f64;
        println!("{step}\t{time}\t{}", megabytes() - base);
    };
    let long = article(&fonts, 12700.0);
    let mut painter = Painter::new();
    // It is a reader whose speed is of interest.
    painter.set_paper(true);
    let mut bands = Bands::default();
    row("sorting 20 screens of text", 1, &mut |_| {
        bands = Bands::of(&long);
    });
    row("the first screen of text", 1, &mut |_| {
        painter.paint(&long, &bands, &fonts, window(0.0, false));
    });
    row("each screen after it", 19, &mut |i| {
        let top = (i + 1) as f32 * 635.0;
        painter.paint(&long, &bands, &fonts, window(top, false));
    });
    row("the same in color", 19, &mut |i| {
        let top = (i + 1) as f32 * 635.0;
        painter.paint(&long, &bands, &fonts, window(top, true));
    });
    let heavy = cards(&fonts);
    let bands = Bands::of(&heavy);
    row("six cards with photos over it", 5, &mut |_| {
        painter.paint(&heavy, &bands, &fonts, window(0.0, false));
    });
}
