//! Looks at what is really drawn. It needs a display, so it is asked for:
//!
//! ```sh
//! SMALT_UI_TESTS=1 xvfb-run -a cargo test -p smalt
//! GDK_SCALE=2 SMALT_UI_TESTS=1 xvfb-run -a cargo test -p smalt
//! ```

use crate::page::{PageView, Photo};
use adw::prelude::*;
use gtk::{gdk, glib};
use smalt_host::library::Library;
use smalt_host::plan::Tile;
use smalt_host::tab::{Out, Tab};
use smalt_host::wire::Msg;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Ear(RefCell<Vec<Msg>>);
impl Out for Ear {
    fn send(&self, m: Msg) {
        self.0.borrow_mut().push(m);
    }
    fn starts(&self) -> u32 {
        1
    }
}
/// Of the page, in its pixels.
const WIDE: i32 = 400;
const HIGH: i32 = 700;

/// No two dots beside each other are alike, so none can be softened or moved
/// without being found.
fn dot(x: i32, y: i32) -> [u8; 3] {
    let n = (x * 7 + y * 13) % 251;
    let is_odd = (x + y) % 2 == 1;
    [if is_odd { 255 } else { 0 }, n as u8, (y % 256) as u8]
}
fn tile(row: i32, wide: i32, high: i32) -> Tile {
    let pixels = (0..high).flat_map(|y| (0..wide).flat_map(move |x| dot(x, row * 512 + y)));
    let n = [1, 1, row, 0, row * 512, wide, high];
    let m = n.iter().fold(Msg::new(b'i', 1), |m, n| m.num(n));
    let m = m.with("rgb").with(pixels.collect::<Vec<u8>>());
    Tile::of(m, None).expect("it adds up")
}
fn goes_on_for(time: Duration) {
    let (main, until) = (glib::MainContext::default(), Instant::now() + time);
    while Instant::now() < until {
        main.iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}
/// The dots of the widget as the renderer draws them.
fn seen(view: &PageView, dots: i32) -> (i32, Vec<u8>) {
    let all = gtk::WidgetPaintable::new(Some(view));
    let to = gtk::Snapshot::new();
    to.scale(dots as f32, dots as f32);
    all.snapshot(&to, f64::from(view.width()), f64::from(view.height()));
    let renderer = view
        .native()
        .and_then(|n| n.renderer())
        .expect("it is on a display");
    let node = to.to_node().expect("something is drawn");
    let texture = renderer.render_texture(node, None);
    let mut load = gdk::TextureDownloader::new(&texture);
    load.set_format(gdk::MemoryFormat::R8g8b8);
    let (bytes, row) = load.download_bytes();
    let wide = texture.width();
    let rows = bytes.chunks(row).flat_map(|r| &r[..wide as usize * 3]);
    (wide, rows.copied().collect())
}

#[test]
fn what_a_page_paints_is_seen_dot_for_dot() {
    if std::env::var_os("SMALT_UI_TESTS").is_none() {
        return eprintln!("left out, as it needs a display: SMALT_UI_TESTS=1");
    }
    adw::init().expect("there is a display");
    let ear = Rc::new(Ear::default());
    let mut tab: Tab<Photo> = Tab::new(1, ear.clone() as Rc<dyn Out>);
    tab.goes("https://a.example/", "");
    let view = PageView::new(tab, |_, _| ());
    let window = gtk::Window::builder().child(&view).resizable(false).build();
    view.set_size_request(WIDE, HIGH);
    window.present();
    goes_on_for(Duration::from_millis(300));
    let sizes: Vec<String> = ear
        .0
        .borrow()
        .iter()
        .filter(|m| m.kind == b'r')
        .map(|m| m.text(0))
        .collect();
    assert_eq!(sizes, [WIDE.to_string()], "it is told its size, and once");

    let dots = view.scale_factor();
    let (wide, high) = (WIDE * dots, HIGH * dots);
    let mut library = Library::default();
    let plan = [
        "1",
        "400",
        "700",
        "1400",
        &dots.to_string(),
        "9,9,9",
        "0",
        "",
        "0",
        "1 page",
        "",
        "",
        "",
        "",
    ]
    .iter()
    .fold(Msg::new(b'f', 1), |m, f| m.with(*f));
    view.tab().hears(plan, &mut library);
    for row in 0..=(high * 2 - 1) / 512 {
        view.tab()
            .takes_tile(tile(row, wide, (high * 2 - row * 512).min(512)));
    }
    for top in [0, 1, 333, 700] {
        view.tab().scrolls_to(f64::from(top), Instant::now());
        view.is_new();
        goes_on_for(Duration::from_millis(50));
        let (w, all) = seen(&view, dots);
        assert_eq!((w, all.len() as i32), (wide, wide * high * 3));
        // The bar at the side lies over the page.
        let places = (0..high).flat_map(|y| (0..wide - 20 * dots).map(move |x| (x, y)));
        let wrong = places.filter(|(x, y)| {
            let at = ((y * wide + x) * 3) as usize;
            all[at..at + 3] != dot(*x, *y + top * dots)
        });
        let wrong: Vec<(i32, i32)> = wrong.collect();
        assert!(
            wrong.is_empty(),
            "{} dots at {top}, the first {:?}",
            wrong.len(),
            wrong[0]
        );
    }
    // It was told once for each place, and that it rests.
    goes_on_for(Duration::from_millis(300));
    let last = ear
        .0
        .borrow()
        .iter()
        .rev()
        .find(|m| m.kind == b'y')
        .map(|m| (m.text(0), m.text(2)));
    assert_eq!(last, Some(("700".into(), "0".into())));
    window.close();
}
