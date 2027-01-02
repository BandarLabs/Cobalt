#[cfg(not(feature = "streams"))]
use super::is_part;
use super::{embedded, Embedded};
#[cfg(not(feature = "streams"))]
use crate::ask::Ask;
use crate::live::{Frames, LivePage, Options};
use crate::net::{Arrival, Net, Request};
use crate::scene::pictures::Decoder;
use kobo_paint::scene::{Image, Item};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Answers nothing, and notes what it was asked for.
struct Deaf(Rc<RefCell<Vec<String>>>);
impl Net for Deaf {
    fn start(&mut self, _: u64, r: Request) {
        self.0.borrow_mut().push(r.url);
    }
    fn cancel(&mut self, _: u64) {}
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        None
    }
    fn busy(&self) -> bool {
        false
    }
}
/// No picture ever comes.
struct Blind;
impl Decoder for Blind {
    fn decode(&mut self, _: &str, _: Option<&[u8]>, _: [u32; 2], _: bool) -> Option<Image> {
        None
    }
}
/// A page from there, and what is asked of the network for its first screen.
fn page(address: &str, html: &str) -> (LivePage, Rc<RefCell<Vec<String>>>) {
    let options = Options {
        width: 536,
        height: 700,
        frames: Frames::SameOrigin,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let asked = Rc::default();
    let net = Box::new(Deaf(Rc::clone(&asked)));
    let mut p = LivePage::new(address, options, net);
    p.set_decoder(Box::new(Blind));
    p.read(&format!(
        "<!DOCTYPE html><style>* {{ margin: 0 }}</style>{html}"
    ));
    p.end();
    p.run(Duration::from_millis(50));
    (p, asked)
}
/// Where the buttons on films are.
fn buttons(p: &mut LivePage) -> Vec<[f32; 2]> {
    let s = p.scene().expect("a page");
    let one = |i: &Item| match i {
        Item::Drawing { to, .. } => Some(to.at),
        _ => None,
    };
    s.items.iter().filter_map(one).collect()
}

#[test]
fn a_film_that_waits_has_one_button_in_its_middle() {
    let count = |html: &str| buttons(&mut page("https://a.test/", html).0).len();
    let (mut p, _) = page(
        "https://a.test/",
        "<video controls style='display: block; width: 300px; height: 200px'></video>",
    );
    assert_eq!(buttons(&mut p), [[118.0, 68.0]]);
    assert_eq!(count("<video src=a></video>"), 1);
    // Ornaments run for ever without a sound, and nobody starts them.
    assert_eq!(count("<video autoplay muted loop></video>"), 0);
    assert_eq!(count("<video muted loop playsinline></video>"), 0);
    assert_eq!(count("<video autoplay muted loop controls></video>"), 1);
    // There is no room for one.
    assert_eq!(count("<video controls width=30 height=20></video>"), 0);
}
#[test]
fn a_film_with_a_button_of_the_page_over_it_gets_no_other() {
    let count = |over: &str| {
        let html = format!(
            "<style>div {{ position: relative; width: 300px; height: 150px }}
             div :not(video) {{ position: absolute }}
             b {{ left: 130px; top: 55px; width: 40px; height: 40px; background: red }}</style>
             <div><video></video>{over}</div>"
        );
        buttons(&mut page("https://a.test/", &html).0).len()
    };
    assert_eq!(count("<b></b>"), 0);
    assert_eq!(
        count("<i style='inset: 0; transform: translateX(100px)'><b style='left: 30px'></b></i>"),
        0
    );
    // Neither something beside the button nor what nobody sees is one.
    assert_eq!(count("<b style='left: 0'></b>"), 1);
    assert_eq!(count("<b style='opacity: 0'></b>"), 1);
    assert_eq!(count("<b style='background: none'></b>"), 1);
    assert_eq!(
        count("<i style='inset: 0; background: linear-gradient(red, blue)'></i>"),
        1
    );
}
#[test]
fn the_picture_that_a_page_names_for_its_film_is_shown_in_it() {
    let asks = |html: &str| {
        let (mut p, asked) = page("https://a.test/", html);
        p.scene();
        let asked = asked.borrow();
        asked.join(" ")
    };
    let film = "<video></video>";
    let head = |kind: &str| {
        format!(
            "<meta property=og:type content={kind}><meta property=og:image content=/a.jpg>{film}"
        )
    };
    assert_eq!(asks(&head("video.other")), "https://a.test/a.jpg");
    assert_eq!(asks(&head("article")), "");
    let data = |url: &str| {
        format!(
            "<script type=application/ld+json>{{\"@type\": \"VideoObject\", \"thumbnailUrl\":
             {url}}}</script>{film}"
        )
    };
    let want = "https://b.test/b.jpg?a&b";
    assert_eq!(
        asks(&data("\"https:\\/\\/b.test\\/b.jpg?a\\u0026b\"")),
        want
    );
    assert_eq!(asks(&data("[\"https://b.test/b.jpg?a&b\", \"c\"]")), want);
    assert_eq!(asks(&data("null")), "");
    // Its own picture is the better one, and only one film is meant.
    let own = head("video").replace("<video>", "<video poster=own.jpg>");
    assert_eq!(asks(&own), "https://a.test/own.jpg");
}
#[test]
fn the_addresses_of_players_tell_where_the_film_is_shown_by_itself() {
    let film = |page: &str, picture: Option<&str>| {
        Some(Embedded {
            page: page.into(),
            picture: picture.map(str::to_string),
        })
    };
    let first = film(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"),
    );
    assert_eq!(
        embedded("https://www.youtube.com/embed/dQw4w9WgXcQ?rel=0"),
        first
    );
    assert_eq!(
        embedded("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ"),
        first
    );
    assert_eq!(
        embedded("https://player.vimeo.com/video/1257632199?badge=0"),
        film("https://vimeo.com/1257632199", None)
    );
    assert_eq!(
        embedded("https://player.vimeo.com/video/12?h=0ab&x=1"),
        film("https://vimeo.com/12/0ab", None)
    );
    for other in [
        "https://www.youtube.com/embed/videoseries?list=PL1",
        "https://www.youtube.com/embed/live_stream?channel=a",
        "https://www.youtube.com/embed/\"><script>",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        "https://a.test/embed/dQw4w9WgXcQ",
        "https://player.vimeo.com/video/abc",
    ] {
        assert_eq!(embedded(other), None, "{other}");
    }
}
#[test]
#[cfg(not(feature = "streams"))]
fn a_player_in_a_frame_is_a_picture_that_leads_to_the_film() {
    let (mut p, asked) = page(
        "https://a.test/",
        "<iframe sandbox=allow-scripts width=400 height=200 style='border: 0'
         src=https://www.youtube.com/embed/dQw4w9WgXcQ></iframe>",
    );
    assert_eq!(buttons(&mut p).len(), 1);
    let picture = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg";
    assert_eq!(*asked.borrow(), [picture]);
    let s = p.scene().expect("a page");
    let link = s.targets.first().expect("a link");
    p.asks();
    p.tap(link.node);
    p.run(Duration::from_millis(50));
    let asks = p.asks();
    let goes = |a: &Ask| format!("{a:?}").contains("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
    assert!(asks.iter().any(goes), "{asks:?}");
}
#[test]
#[cfg(not(feature = "streams"))]
fn the_player_of_a_site_that_cannot_play_shows_the_film_and_not_its_error() {
    let html = "<style>.html5-video-player { position: relative; width: 500px; height: 280px }
        .html5-main-video { position: absolute; top: -280px; width: 60px; height: 34px }
        </style><div class=html5-video-player><div class=html5-video-container>
        <video id=v class=html5-main-video style='top: -280px'></video></div>
        <div id=e class=ytp-error style='width: 500px; height: 280px; background: red'>No</div>";
    let look = |address: &str| {
        let code = "[v.getBoundingClientRect().y, v.offsetHeight, e.offsetHeight].join()";
        page(address, html).0.eval(code).unwrap()
    };
    assert_eq!(look("https://www.youtube.com/watch?v=a"), "0,280,0");
    assert_eq!(look("https://a.test/"), "-280,34,280");
}
// A program that shows films lets a script fetch them.
#[cfg(not(feature = "streams"))]
#[test]
fn no_part_of_a_film_is_fetched() {
    let part = "https://rr1---sn-a.googlevideo.com/videoplayback?id=1";
    assert!(is_part(part));
    assert!(!is_part("https://rr1---sn-a.googlevideo.com/generate_204"));
    assert!(!is_part("https://a.test/videoplayback"));
    let (mut p, asked) = page("https://a.test/", "");
    let code = format!("fetch('{part}').catch(e => said = e.name); var said");
    p.eval(&code).unwrap();
    p.run(Duration::from_millis(50));
    assert_eq!(p.eval("said").unwrap(), "TypeError");
    assert!(asked.borrow().is_empty());
}
#[test]
fn many_films_are_each_looked_at_with_what_is_near_them() {
    // Each second one has a button of its own.
    let own = "<i style='position:absolute;left:280px;top:90px;width:20px;height:20px;\
        background:red'></i>";
    let film = |i: usize| {
        let over = if i % 2 == 0 { own } else { "" };
        format!(
            "<div style='position:relative;height:200px'><video controls \
            style='width:500px;height:200px'></video>{over}</div>"
        )
    };
    let all: String = (0..6000).map(film).collect();
    let (mut p, _) = page("https://a.test/", &all);
    // The first 50 ms may only parse part of the page on a busy runner.
    // Finish the input before timing the search for controls.
    assert_eq!(p.run(Duration::from_secs(5)), crate::Status::Idle);
    p.scene();
    let begun = std::time::Instant::now();
    assert_eq!(buttons(&mut p).len(), 3000);
    assert!(begun.elapsed().as_secs_f64() < 1.0, "{:?}", begun.elapsed());
}
