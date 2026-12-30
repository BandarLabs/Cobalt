use super::{First, Look};
use crate::live::{LivePage, Options, Status};
use crate::net::{Arrival, Head, Net, Rank, Request};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A network that says nothing until the test does.
#[derive(Clone, Default)]
struct Line(Rc<RefCell<(Vec<(u64, Request)>, VecDeque<(u64, Arrival)>)>>);
impl Net for Line {
    fn start(&mut self, id: u64, request: Request) {
        self.0.borrow_mut().0.push((id, request));
    }
    fn hurry(&mut self, id: u64, rank: Rank) {
        for a in self.0.borrow_mut().0.iter_mut().filter(|a| a.0 == id) {
            a.1.rank = rank;
        }
    }
    fn cancel(&mut self, id: u64) {
        self.0.borrow_mut().0.retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.0.borrow_mut().1.pop_front()
    }
    fn busy(&self) -> bool {
        let s = self.0.borrow();
        !s.0.is_empty() || !s.1.is_empty()
    }
}
impl Line {
    fn rank(&self, file: &str) -> Rank {
        let s = self.0.borrow();
        let at = s.0.iter().find(|a| a.1.url.ends_with(file));
        at.unwrap_or_else(|| panic!("nobody asked for {file}"))
            .1
            .rank
    }
    fn asked(&self, file: &str) -> usize {
        let s = self.0.borrow();
        s.0.iter().filter(|a| a.1.url.ends_with(file)).count()
    }
    fn answer(&self, file: &str, kind: &str, body: &[u8]) {
        let mut s = self.0.borrow_mut();
        let at = s.0.iter().position(|a| a.1.url.ends_with(file));
        let at = at.unwrap_or_else(|| panic!("nobody asked for {file}"));
        let (id, r) = s.0.remove(at);
        let head = Head {
            status: 200,
            url: r.url,
            headers: vec![("Content-Type".into(), kind.into())],
            ..Head::default()
        };
        s.1.extend([
            (id, Arrival::Head(head)),
            (id, Arrival::Data(body.to_vec())),
            (id, Arrival::Done),
        ]);
    }
}

fn open(html: &str) -> (LivePage, Line) {
    let options = Options {
        width: 536,
        height: 635,
        fonts: Some(Rc::new(kobo_flow::Average)),
        early: true,
        ..Options::default()
    };
    open_with(html, options)
}
fn open_with(html: &str, options: Options) -> (LivePage, Line) {
    let line = Line::default();
    let mut p = LivePage::new("https://example.com/a", options, Box::new(line.clone()));
    p.read(html);
    p.end();
    (p, line)
}
/// Does what can be done without another answer, and tells whether the first
/// screen was there meanwhile. The page stays as it is at that moment.
fn shows(p: &mut LivePage) -> bool {
    loop {
        if p.first_screen() {
            return true;
        }
        // What was looked at in vain is not looked at again at once.
        std::thread::sleep(Duration::from_micros(200));
        if p.step(Duration::ZERO) != Status::Busy {
            // The last look may have taken long, on a busy machine.
            return (0..8).any(|_| {
                std::thread::sleep(Duration::from_millis(5));
                p.first_screen()
            });
        }
    }
}
fn paragraphs(n: usize) -> String {
    (0..n).map(|i| format!("<p>Paragraph {i}\n")).collect()
}
fn text(p: &mut LivePage) -> String {
    p.eval("document.body.textContent.trim()").expect("runs")
}

#[test]
fn a_long_page_is_shown_before_it_is_read_to_its_end_and_only_once() {
    let (mut p, _) = open(&(paragraphs(20_000) + "<p>The end"));
    assert!(shows(&mut p));
    assert!(!p.loading().read);
    assert!(!text(&mut p).contains("The end"));
    assert!(!shows(&mut p));
    assert!(text(&mut p).contains("The end"));
}

#[test]
fn a_column_with_nothing_beside_it_yet_is_no_first_screen() {
    // The long list at the side comes first and makes the page high. The
    // parser stands at the top of the second column then.
    let list = "<li>One of many".repeat(300);
    let html = format!(
        "<style>.menu {{ position: absolute; left: 0 }} main {{ margin-left: 200px }}</style>
         <ul class=menu>{list}</ul><main><h1>Story</h1><script src=blocks.js></script>{}",
        paragraphs(300)
    );
    let (mut p, net) = open(&html);
    assert!(!shows(&mut p));
    net.answer("blocks.js", "text/javascript", b"");
    assert!(shows(&mut p));
}

#[test]
fn text_with_a_place_of_its_own_is_seen_in_a_page_that_has_no_height() {
    let page = |how: &str| {
        let (mut p, _) = open(&format!(
            "<!doctype html><style>html, body {{ overflow: hidden; margin: 0 }}</style>
             <div style='{how}'><p>This page is away for a while</div>"
        ));
        shows(&mut p)
    };
    assert!(page("position: fixed; inset: 0"));
    // What is cut by the box it is measured from is as hidden as ever.
    assert!(!page("position: relative; height: 0; overflow: hidden"));
}

#[test]
fn nothing_is_shown_before_the_sheets_are_there() {
    let html = "<link rel=stylesheet href=a.css>".to_string() + &paragraphs(300);
    let (mut p, net) = open(&html);
    assert!(!shows(&mut p));
    net.answer("a.css", "text/css", b"p { color: red }");
    assert!(shows(&mut p));
}

#[test]
fn no_more_of_a_long_page_is_read_than_its_first_screen_needs_while_its_sheets_are_coming() {
    let html = "<link rel=stylesheet href=a.css>".to_string() + &paragraphs(20_000);
    let (mut p, line) = open(&html);
    assert!(!shows(&mut p));
    let read = p.page().dom.table_len();
    assert!(read < super::ENOUGH * 2, "{read}");
    line.answer("a.css", "text/css", b"p { margin: 9px }");
    assert!(shows(&mut p));
    assert!(p.page().dom.table_len() < super::ENOUGH * 3);
    // The rest is read when somebody sees the top of it.
    while p.step(Duration::ZERO) == Status::Busy {}
    assert!(p.loading().read);
}
#[test]
fn a_page_whose_sheet_stays_away_is_read_on_after_a_moment() {
    let html = "<link rel=stylesheet href=a.css>".to_string() + &paragraphs(20_000);
    let (mut p, _) = open(&html);
    let start = Instant::now();
    while !p.loading().read {
        assert!(start.elapsed() < super::SHEETS * 5);
        if p.step(Duration::ZERO) != Status::Busy {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert!(start.elapsed() > super::SHEETS / 2);
}
#[test]
fn a_short_page_is_shown_when_it_has_been_read_to_its_end() {
    assert!(shows(&mut open("<p>Hello").0));
    assert!(!shows(&mut open("<img src=a.png>").0));
}

#[test]
fn a_page_that_is_hidden_or_says_nothing_waits_for_its_scripts() {
    let hidden = "position: absolute; width: 1px; height: 1px; overflow: hidden";
    for html in [
        "<p>Loading<script src=a.js defer></script>".to_string(),
        format!(
            "<body style='opacity: 0'>{}<script src=a.js defer></script>",
            paragraphs(300)
        ),
        format!(
            "<body style='visibility: hidden'>{}<script src=a.js defer></script>",
            paragraphs(300)
        ),
        format!(
            "<div style='{hidden}'>{}</div><script src=a.js defer></script>",
            paragraphs(9)
        ),
    ] {
        let (mut p, net) = open(&html);
        assert!(!shows(&mut p), "{html}");
        let code = "document.body.style = '';
            for (let i = 0; i < 300; i++) document.body.append(document.createElement('p'), 'Line ' + i);";
        net.answer("a.js", "text/javascript", code.as_bytes());
        assert!(shows(&mut p), "{html}");
    }
}

#[test]
fn the_first_screen_waits_a_moment_for_its_fonts_and_nothing_is_read_meanwhile() {
    const FONT: &[u8] = include_bytes!("../../../kobo-paint/src/fonts/sample.woff2");
    let html = format!(
        "<style>@font-face {{ font-family: Own; src: url(own.woff2) }}</style>
         <p style='font-family: Own'>\u{7CA}\u{7CB}\u{7CC}{}<p>The end",
        paragraphs(20_000)
    );
    let open = || {
        let options = Options {
            width: 536,
            height: 635,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            early: true,
            ..Options::default()
        };
        open_with(&html, options)
    };
    let (mut p, net) = open();
    assert!(!shows(&mut p));
    assert!(!text(&mut p).contains("The end"));
    net.answer("own.woff2", "font/woff2", FONT);
    assert!(shows(&mut p));
    assert!(!text(&mut p).contains("The end"));
    // One that does not come does not keep the page from being read for long.
    let (mut p, _) = open();
    assert!(!shows(&mut p));
    let Status::Until(t) = p.step(Duration::ZERO) else {
        panic!("somebody has to ask again");
    };
    p.page().tasks.skip_to(t + super::FONTS);
    assert!(shows(&mut p));
}

#[test]
fn a_target_of_the_page_as_it_is_shown_never_comes_to_be_another_element() {
    let options = Options {
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let (mut p, _) = open_with("<p id=p><a href=b>There</a>", options);
    let scene = p.scene().expect("a page");
    let link = scene.targets[0].node;
    p.eval("p.textContent = ''").expect("runs");
    let change = "for (let i = 0; i < 100; i++) p.append(document.createElement('button')); p.textContent = ''";
    for _ in 0..3 {
        p.vm.collect_garbage();
        p.eval(change).expect("runs");
    }
    assert!(!p.page().dom.is_free(link));
    assert!(!p.tap(link));
    p.scene();
    p.vm.collect_garbage();
    assert!(p.page().dom.is_free(link));
}

#[test]
fn scripts_that_can_wait_run_after_the_first_screen_and_those_that_cannot_before() {
    let html = format!(
        "<script>var s = ''; document.head.append(Object.assign(document.createElement('script'), {{ src: 'made.js' }}))</script>
         <script async src=a.js></script><script defer src=b.js></script><script type=module>s += 'm'</script>
         <script src=c.js></script>{}<script>s += 'i'</script>",
        paragraphs(300)
    );
    let (mut p, net) = open(&html);
    for f in ["made.js", "a.js", "b.js", "c.js"] {
        let code = format!("s += '{}'", &f[..1]);
        net.answer(f, "text/javascript", code.as_bytes());
    }
    assert!(shows(&mut p));
    let before = p.eval("s").expect("runs");
    assert!(before == "c" || before == "ci", "{before}");
    assert!(!shows(&mut p));
    let after = p.eval("[...s].sort().join('')").expect("runs");
    assert_eq!(after, "abcimm");
    assert!(p.loading().loaded);
}

#[test]
fn scripts_wait_no_longer_when_a_sheet_stays_away() {
    let html = "<script async src=a.js></script><link rel=stylesheet href=a.css><p>Text";
    let (mut p, net) = open(html);
    net.answer("a.js", "text/javascript", b"document.title = 'ran'");
    assert!(!shows(&mut p));
    assert_eq!(p.eval("document.title").expect("runs"), "");
    let Status::Until(t) = p.step(Duration::ZERO) else {
        panic!("somebody has to come back");
    };
    p.page().tasks.skip_to(t);
    assert!(!shows(&mut p));
    assert_eq!(p.eval("document.title").expect("runs"), "ran");
}

#[test]
fn a_page_whose_program_does_not_ask_runs_its_scripts_as_they_come() {
    let (mut p, net) = open_with(
        "<script async src=a.js></script><script src=b.js></script><p>Text",
        Options::default(),
    );
    net.answer("a.js", "text/javascript", b"document.title = 'ran'");
    while p.step(Duration::ZERO) == Status::Busy {}
    assert_eq!(p.eval("document.title").expect("runs"), "ran");
}

#[test]
fn a_link_on_the_first_screen_works_before_the_late_scripts_have_run() {
    let html =
        "<a href=/next>There</a><script async src=a.js></script><script defer src=b.js></script>"
            .to_string()
            + &paragraphs(20_000);
    let options = Options {
        width: 536,
        height: 635,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        early: true,
        ..Options::default()
    };
    let (mut p, _) = open_with(&html, options);
    assert!(shows(&mut p));
    let link = p.scene().expect("a page").targets[0].node;
    assert!(p.tap(link));
    let is_there = |a: &crate::ask::Ask| matches!(a, crate::ask::Ask::Go(n) if n.url == "https://example.com/next");
    assert!(p.asks().iter().any(is_there));
    assert!(!p.loading().read);
}

#[test]
fn a_frame_that_a_script_has_yet_to_fill_is_no_first_screen() {
    let html = "<p>Search<p>All time<div id=list></div><script defer src=a.js></script>";
    let (mut p, net) = open(html);
    assert!(!shows(&mut p));
    let code = "document.body.append(document.createElement('hr'));
        fetch('/list').then(r => r.text()).then(t => setTimeout(() => list.innerHTML = t, 100))";
    net.answer("a.js", "text/javascript", code.as_bytes());
    assert!(!shows(&mut p));
    net.answer("list", "text/html", paragraphs(9).as_bytes());
    assert!(!shows(&mut p));
    // A frame may be due just now, and only after that there is time to wait.
    let waits = (0..100).find_map(|_| match p.step(Duration::ZERO) {
        Status::Busy => None,
        other => Some(other),
    });
    let Some(Status::Until(t)) = waits else {
        panic!("a timer runs, and not {waits:?}");
    };
    p.page().tasks.skip_to(t);
    assert!(shows(&mut p));
    assert!(text(&mut p).contains("Paragraph 8"));
}

#[test]
fn a_page_whose_scripts_have_yet_to_import_others_has_something_left_to_do() {
    let html = "<p>Search<script type=module>import('/a.js')</script>";
    let (mut p, net) = open(html);
    assert!(!shows(&mut p));
    net.answer("a.js", "text/javascript", b"document.body.append('Found')");
    assert!(shows(&mut p));
    assert!(text(&mut p).contains("Found"));
}

#[test]
fn a_page_with_little_text_is_shown_when_it_has_nothing_left_to_do_or_after_a_while() {
    let html = "<p>One line<script>fetch('/never'); fetch('/soon')</script>";
    let (mut p, net) = open(html);
    assert!(!shows(&mut p));
    net.answer("soon", "text/html", b"");
    assert!(!shows(&mut p));
    let later = net.clone();
    let (mut other, net) = open(html);
    assert!(!shows(&mut other));
    net.answer("soon", "text/html", b"");
    net.answer("never", "text/html", b"");
    assert!(shows(&mut other));
    // The first one gets no answer.
    assert!(later.busy());
    let Status::Until(t) = p.step(Duration::ZERO) else {
        panic!("somebody has to ask again");
    };
    p.page().tasks.skip_to(t);
    assert!(shows(&mut p));
}

#[test]
fn the_pictures_on_the_first_screen_are_fetched_before_what_only_scripts_want() {
    let html = format!(
        "<img src=top.png width=9 height=9>{}<img src=far.png width=9 height=9>",
        paragraphs(90)
    );
    let (mut p, net) = open(&html);
    assert!(shows(&mut p));
    assert_eq!(net.rank("top.png"), Rank::Seen);
    p.run(Duration::from_millis(50));
    assert_eq!(net.rank("far.png"), Rank::Picture);
    // The page changes its mind about what is there.
    p.eval("document.images[0].src = 'other.png'; document.images[1].src = 'too.png'")
        .expect("runs");
    p.run(Duration::from_millis(50));
    assert_eq!(net.rank("other.png"), Rank::Seen);
    // One that is made anew waits for the same file.
    p.eval("document.images[0].outerHTML = '<img src=other.png width=9 height=9>'")
        .expect("runs");
    p.run(Duration::from_millis(50));
    assert_eq!(net.asked("other.png"), 1);
    assert_eq!(net.rank("too.png"), Rank::Picture);
    // Its reader turns to the end.
    let high = p.eval("document.documentElement.scrollHeight");
    let high: f64 = high.expect("runs").parse().expect("a number");
    p.act(|vm| {
        crate::ui::scrolled_to(vm, 0.0, high - 635.0);
        Ok(())
    });
    assert_eq!(net.rank("too.png"), Rank::Seen);
}

#[test]
fn a_picture_that_scripts_put_on_the_screen_is_hurried_when_the_page_is_shown_again() {
    let html = paragraphs(90) + "<img src=a.png width=9 height=9>";
    let line = Line::default();
    let options = Options {
        width: 536,
        height: 635,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        early: true,
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a", options, Box::new(line.clone()));
    p.read(&html);
    p.end();
    assert!(shows(&mut p));
    p.run(Duration::from_millis(50));
    assert_eq!(line.rank("a.png"), Rank::Picture);
    p.eval("document.body.prepend(document.images[0])")
        .expect("runs");
    p.run(Duration::from_millis(50));
    p.scene().expect("a page to paint");
    assert_eq!(line.rank("a.png"), Rank::Seen);
    assert_eq!(line.asked("a.png"), 1);
}

#[test]
fn scripts_that_can_wait_let_the_parser_go_first_with_the_text_that_has_come() {
    let html = "<script>var s = ''</script><script async src=a.js></script>".to_string()
        + &paragraphs(20_000);
    let end = "<script>s += 'end '</script>";
    let work = |p: &mut LivePage| while p.step(Duration::ZERO) == Status::Busy {};
    let (mut p, net) = open(&(html.clone() + end));
    net.answer("a.js", "text/javascript", b"s += 'late '");
    assert!(shows(&mut p));
    assert!(!p.loading().read);
    work(&mut p);
    assert_eq!(p.eval("s").expect("runs"), "end late ");
    // More text may take long to come, and nothing waits for that.
    let line = Line::default();
    let options = Options {
        width: 536,
        height: 635,
        fonts: Some(Rc::new(kobo_flow::Average)),
        early: true,
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a", options, Box::new(line.clone()));
    p.read(&html);
    line.answer("a.js", "text/javascript", b"s += 'late '");
    assert!(shows(&mut p));
    work(&mut p);
    assert_eq!(p.eval("s").expect("runs"), "late ");
    p.read(end);
    p.end();
    work(&mut p);
    assert_eq!(p.eval("s").expect("runs"), "late end ");
}

#[test]
fn what_looks_lay_out_twice_is_little_or_no_more_than_a_tenth_of_the_time() {
    let now = Instant::now();
    let ms = Duration::from_millis;
    let look = |nodes, took| Look {
        version: 0,
        nodes,
        at: now,
        took: ms(took),
        rests: false,
    };
    let mut f = First {
        begun: Some(now),
        ..First::default()
    };
    f.note(look(100, 100));
    // Nobody knows yet what the page is like.
    assert!(f.may_look(now));
    // As many nodes more in the same time: nothing was laid out again.
    f.note(look(200, 100));
    assert!(f.may_look(now));
    // Everything once more: a hundred so far, and another 150 with the next.
    // That is little enough however early it is.
    f.note(look(300, 150));
    assert!(f.may_look(now));
    // Now 250 so far, and another 200 with the next.
    f.note(look(400, 200));
    assert!(!f.may_look(now + ms(4490)));
    assert!(f.may_look(now + ms(4510)));
}

#[test]
fn a_picture_that_is_there_does_not_wait_until_all_scripts_have_run() {
    let script = "<p>more<script>{ const t = Date.now(); while (Date.now() < t + 8); }</script>";
    let html = "<img id=a src=photo.svg>".to_string() + &paragraphs(300) + &script.repeat(40);
    let (mut p, net) = open(&html);
    assert!(shows(&mut p));
    let photo = b"<svg xmlns='http://www.w3.org/2000/svg' width='2' height='2'/>";
    net.answer("photo.svg", "image/svg+xml", photo);
    while p.eval("a.naturalWidth").expect("runs") != "2" {
        assert!(p.step(Duration::ZERO) == Status::Busy && !p.loading().read);
    }
}

#[test]
fn what_a_film_or_a_background_shows_is_fetched_first_where_somebody_looks() {
    let html = "<!DOCTYPE html><style>video, div { display: block; width: 300px; height: 150px }
         .low { position: absolute; top: 9000px } #a { background: url(/ground) }
         #b { background: url(/deep-ground) }</style>
         <video poster=/film></video><div id=a></div><p>Some words.
         <div class=low><video poster=/deep-film></video><div id=b></div></div>";
    let options = Options {
        width: 536,
        height: 635,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        early: true,
        ..Options::default()
    };
    let (mut p, line) = open_with(html, options);
    for _ in 0..200 {
        if p.first_screen() {
            break;
        }
        p.step(Duration::ZERO);
    }
    let _ = p.scene();
    let rank = |file| line.rank(file);
    assert_eq!([rank("/film"), rank("/ground")], [Rank::Seen; 2]);
    let deep = [rank("/deep-film"), rank("/deep-ground")];
    assert_eq!(deep, [Rank::Picture; 2]);
}

#[test]
fn a_page_without_text_is_shown_once_nothing_more_comes_if_there_is_anything_to_see() {
    let shape = "<div style='width: 200px; height: 40px; background: #ccc'></div>";
    let endless = "<script>setInterval(() => document.body.title += 1, 100)</script>";
    let empty = "<body style='background: #ccc'><div style='height: 40px'></div>";
    // With nothing left to do.
    assert!(shows(&mut open(shape).0));
    assert!(shows(&mut open("<canvas width=90 height=90></canvas>").0));
    assert!(!shows(&mut open(empty).0));
    let hidden = format!("<div style='visibility: hidden'>{shape}</div>");
    assert!(!shows(&mut open(&hidden).0));
    // One that is never done has a while to come up with more.
    for (html, is_there) in [(shape, true), (empty, false)] {
        let (mut p, _) = open(&format!("{html}{endless}"));
        let begun = p.now();
        let mut was_there = false;
        while !was_there && p.now() < begun + Duration::from_secs(11) {
            if let Status::Until(t) = p.step(Duration::ZERO) {
                p.page().tasks.skip_to(t);
            }
            was_there = p.first_screen();
        }
        assert_eq!(was_there, is_there, "{html}");
        assert!(!was_there || p.now() >= begun + super::LOADED);
        assert!(!was_there || p.now() < begun + super::LOADED * 2);
    }
}

/// How long it takes until the page is shown, with nobody else to wait for.
fn takes(p: &mut LivePage) -> Duration {
    let begun = p.now();
    for _ in 0..1000 {
        if p.first_screen() {
            return p.now() - begun;
        }
        if let Status::Until(t) = p.step(Duration::ZERO) {
            p.page().tasks.skip_to(t);
        }
    }
    panic!("it is never shown");
}
#[test]
fn a_short_page_that_has_loaded_and_stands_still_does_not_wait_for_its_timers() {
    let html = "<p>One line<script>setInterval(() => 0, 50)</script>";
    let took = takes(&mut open(html).0);
    assert!(took >= super::STILL && took < super::ASKS, "{took:?}");
    // One that waits for an answer has a little longer to come up with more.
    let html = "<p>One line<script>setInterval(() => 0, 50); fetch('/never')</script>";
    let took = takes(&mut open(html).0);
    assert!(took >= super::ASKS && took < super::HELD / 2, "{took:?}");
}
#[test]
fn a_program_that_draws_at_little_cost_shows_shapes_as_soon_as_the_page_is_read() {
    let html = "<div style='width: 200px; height: 40px; background: #ccc'></div>
        <script>setInterval(() => 0, 50); fetch('/never')</script>";
    assert!(!shows(&mut open(html).0));
    let options = || Options {
        width: 536,
        height: 635,
        fonts: Some(Rc::new(kobo_flow::Average)),
        early: true,
        draws_often: true,
        ..Options::default()
    };
    assert!(shows(&mut open_with(html, options()).0));
    // There is nothing to see of this one yet.
    let html = "<body style='background: #ccc'><script>setInterval(() => 0, 50)</script>";
    assert!(!shows(&mut open_with(html, options()).0));
}
#[test]
fn a_program_that_draws_at_little_cost_shows_the_beginning_of_a_page_that_still_comes() {
    let begins = |draws_often| {
        let options = Options {
            width: 536,
            height: 635,
            fonts: Some(Rc::new(kobo_flow::Average)),
            early: true,
            draws_often,
            ..Options::default()
        };
        let line = Line::default();
        let mut p = LivePage::new("https://example.com/a", options, Box::new(line));
        p.read(&paragraphs(6));
        shows(&mut p)
    };
    assert!(begins(true));
    // Elsewhere it would only be drawn once more.
    assert!(!begins(false));
}
