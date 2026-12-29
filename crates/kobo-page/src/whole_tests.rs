//! Tests of elements that fill the whole screen.

use crate::frame_tests::shown_with;
use crate::shell::{set_shell, Shell};
use crate::typing::{key_down, Key};
use crate::{LivePage, Options};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// A program that has a way back from the whole screen.
#[derive(Default)]
struct WithAWayBack {
    /// What it was told of the screen.
    told: Rc<RefCell<Vec<bool>>>,
}
impl Shell for WithAWayBack {
    fn may_fill(&mut self) -> bool {
        true
    }
    fn fill(&mut self, on: bool) {
        self.told.borrow_mut().push(on);
    }
}
/// A page where a touch of the paragraph runs `script`, and what it says.
fn touched(script: &str) -> LivePage {
    let html = "<div id=box><p id=p>text</p></div><div id=out></div>";
    let mut p = shown_with(Options::default(), html, "").0;
    set_shell(&mut p.vm, Box::<WithAWayBack>::default());
    let whole = format!(
        "const said = []; const say = (...a) => said.push(...a); \
         const drawn = () => new Promise(done => requestAnimationFrame(() => done())); \
         for (const kind of ['fullscreenchange', 'fullscreenerror']) \
           document.addEventListener(kind, e => say(kind + ':' + (e.target.id || 'page'))); \
         p.onclick = async () => {{ {script} }}"
    );
    p.eval(&whole).expect("the script runs");
    let doc = p.page().doc();
    let n = p.page().dom.by_id(doc, &"p".into()).expect("a paragraph");
    p.tap(n.raw());
    p.run(Duration::from_secs(2));
    p
}
fn said(p: &mut LivePage) -> String {
    p.eval("said.join(' ')").expect("what was said")
}

#[test]
fn an_element_fills_the_screen_after_a_touch_and_goes_back() {
    let mut p = touched(
        "await box.requestFullscreen(); say(document.fullscreenElement.id); await drawn(); \
         say(box.matches(':fullscreen'), getComputedStyle(box).position, box.matches(':modal')); \
         await document.exitFullscreen(); say(document.fullscreenElement); await drawn(); \
         say(getComputedStyle(box).position)",
    );
    assert_eq!(
        said(&mut p),
        "box fullscreenchange:box true fixed true  fullscreenchange:box static"
    );
}
#[test]
fn players_that_know_the_older_names_hear_of_it_once() {
    let mut p = touched(
        "p.addEventListener('webkitfullscreenchange', () => say('own')); \
         document.addEventListener('webkitfullscreenchange', () => say('twice')); \
         await p.webkitRequestFullscreen(); await drawn(); \
         say(document.webkitIsFullScreen, matchMedia('(display-mode: fullscreen)').matches)",
    );
    assert_eq!(said(&mut p), "own fullscreenchange:p true true");
}
#[test]
fn one_touch_fills_the_screen_only_once() {
    let mut p = touched(
        "await box.requestFullscreen(); \
         await p.requestFullscreen().catch(e => say(e.name)); say(document.fullscreenElement.id)",
    );
    assert_eq!(said(&mut p).split(' ').next(), Some("TypeError"));
    assert!(said(&mut p).contains("box"));
}
#[test]
fn nothing_fills_the_screen_once_it_is_taken_out() {
    let mut p = touched(
        "await box.requestFullscreen(); await drawn(); box.remove(); \
         say(document.fullscreenElement === null); await drawn()",
    );
    assert_eq!(
        said(&mut p),
        "fullscreenchange:box true fullscreenchange:page"
    );
}
#[test]
fn the_reader_leaves_with_a_key_that_the_page_never_hears_of() {
    let mut p = touched(
        "onkeydown = e => { say(e.key); e.preventDefault() }; await box.requestFullscreen()",
    );
    p.act(|vm| key_down(vm, &Key::named("Escape"), false))
        .expect("the key is pressed");
    p.run(Duration::from_millis(100));
    assert_eq!(p.eval("document.fullscreenElement").as_deref(), Ok("null"));
    assert!(!said(&mut p).contains("Escape"));
}

#[test]
fn a_frame_hears_each_time_that_it_is_larger_or_smaller() {
    let html = "<script>var log = []</script><iframe id=f width=300 height=150 \
         style='border:0' srcdoc=\"<script>onresize = () => \
         parent.log.push(innerWidth + 'x' + innerHeight)</script>\"></iframe>";
    let options = Options {
        frames: crate::live::Frames::Seen,
        book: Some(std::rc::Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let mut p = shown_with(options, html, "").0;
    // As a program does that shows the page.
    let mut then = |js: &str| {
        p.eval(js).expect("the script runs");
        assert!(p.scene().is_some());
        p.run(Duration::from_secs(1));
    };
    then("log.length");
    then("f.width = 400, 0");
    then("f.height = 200, 0");
    then("document.body.append('x'), 0");
    assert_eq!(p.eval("log.join()").as_deref(), Ok("400x150,400x200"));
}

#[test]
fn a_program_hears_of_the_screen_only_when_something_has_filled_it() {
    let mut p = touched("await box.requestFullscreen(); await drawn()");
    let shell = WithAWayBack::default();
    let told = shell.told.clone();
    set_shell(&mut p.vm, Box::new(shell));
    let mut run = |script: &str| {
        p.eval(script).expect("the script runs");
        told.take()
    };
    assert_eq!(
        run("document.body.append(document.createElement('i')); 1"),
        []
    );
    assert_eq!(run("document.querySelector('i').remove(); 1"), []);
    assert_eq!(run("box.remove(); 1"), [false]);
}
