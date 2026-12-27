use crate::ask::Ask;
use crate::live::{Frames, LivePage, Options};
use crate::net::Offline;
use crate::shell::{set_shell, Shell};
use std::time::Duration;

struct Screen(bool);
impl Shell for Screen {
    fn fills_screen(&mut self) -> bool {
        self.0
    }
}
fn open(can: bool, html: &str) -> LivePage {
    let options = Options {
        width: 800,
        height: 600,
        desk: true,
        book: Some(std::rc::Rc::new(kobo_paint::FontBook::new())),
        frames: Frames::Seen,
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(Offline::new()));
    set_shell(&mut p.vm, Box::new(Screen(can)));
    p.read(
        "<!DOCTYPE html><style>body{margin:0} #film{width:300px;height:200px;margin:50px}
        #film:fullscreen{color:red}</style><script>var log = [];
        for (const k of ['fullscreenchange', 'fullscreenerror'])
            addEventListener(k, e => log.push(k + ':' + e.target.id));</script>",
    );
    p.read(html);
    p.end();
    p.run(Duration::from_secs(1));
    p
}
#[track_caller]
fn says(p: &mut LivePage, js: &str, want: &str) {
    assert_eq!(p.eval(js).as_deref(), Ok(want), "{js}");
    p.run(Duration::from_millis(100));
}
fn fills(p: &mut LivePage) -> Vec<bool> {
    let of = |a| match a {
        Ask::Fill(yes) => Some(yes),
        _ => None,
    };
    p.asks().into_iter().filter_map(of).collect()
}
const FILM: &str = "<div><p>before</p><div id=film><button id=b>x</button></div></div>";

#[test]
fn an_element_fills_the_screen_once_somebody_has_pressed_for_it() {
    let mut p = open(true, FILM);
    says(&mut p, "document.fullscreenEnabled", "true");
    says(
        &mut p,
        "film.requestFullscreen().catch(() => log.push('no')), 0",
        "0",
    );
    says(&mut p, "log.splice(0).join()", "fullscreenerror:film,no");
    crate::ui::touch_now(&mut p.vm);
    says(
        &mut p,
        "film.requestFullscreen().then(() => log.push('yes')), 0",
        "0",
    );
    assert_eq!(fills(&mut p), [true]);
    says(&mut p, "log.splice(0).join()", "yes,fullscreenchange:film");
    says(&mut p, "document.fullscreenElement.id", "film");
    let place = "(r => [r.x, r.y, r.width, r.height].join())(film.getBoundingClientRect())";
    says(&mut p, place, "0,0,800,600");
    says(
        &mut p,
        "getComputedStyle(film).color + matchMedia('(display-mode: fullscreen)').matches",
        "rgb(255, 0, 0)true",
    );
    says(&mut p, "document.exitFullscreen(), 0", "0");
    assert_eq!(fills(&mut p), [false]);
    says(&mut p, place, "50,84,300,200");
    says(&mut p, "document.fullscreenElement", "null");
}

#[test]
fn leaving_by_hand_or_by_being_removed_is_heard_of() {
    let mut p = open(true, FILM);
    let fill = |p: &mut LivePage| {
        crate::ui::touch_now(&mut p.vm);
        says(p, "log = [], film.requestFullscreen(), 0", "0");
        assert_eq!(fills(p), [true]);
    };
    fill(&mut p);
    p.leaves_whole_screen();
    p.run(Duration::from_millis(100));
    says(
        &mut p,
        "log.join() + document.fullscreen",
        "fullscreenchange:film,fullscreenchange:filmfalse",
    );
    assert!(fills(&mut p).is_empty());
    fill(&mut p);
    says(
        &mut p,
        "film.parentNode.remove(), document.fullscreenElement",
        "null",
    );
    assert_eq!(fills(&mut p), [false]);
}

#[test]
fn a_program_that_cannot_is_not_asked_and_the_page_can_tell() {
    let mut p = open(false, FILM);
    crate::ui::touch_now(&mut p.vm);
    says(&mut p, "document.fullscreenEnabled", "false");
    says(
        &mut p,
        "film.requestFullscreen().catch(() => log.push('no')), 0",
        "0",
    );
    says(&mut p, "log.join()", "fullscreenerror:film,no");
    assert!(fills(&mut p).is_empty());
}

#[test]
fn a_frame_hears_each_time_that_it_is_larger_or_smaller() {
    let mut p = open(
        true,
        "<iframe id=f width=300 height=150 style='border:0' srcdoc=\"<script>
         onresize = () => parent.log.push(innerWidth + 'x' + innerHeight)</script>\"></iframe>",
    );
    // As a program does that shows the page.
    let mut then = |js: &str| {
        says(&mut p, js, "0");
        assert!(p.scene().is_some());
        p.run(Duration::from_secs(1));
    };
    then("log.length");
    then("f.width = 400, 0");
    then("f.height = 200, 0");
    then("document.body.append('x'), 0");
    says(&mut p, "log.join()", "400x150,400x200");
}
