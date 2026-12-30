use crate::live::{LivePage, Options, Status};
use crate::net::{Arrival, Head, Net, Offline, Request};
use kobo_paint::FontBook;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// A font with the letters of N'Ko.
static FONT: &[u8] = include_bytes!("../../../kobo-paint/src/fonts/sample.woff2");

/// Gives the font at every address that ends in `woff2`, and nothing at
/// others, once it is let go.
#[derive(Clone, Default)]
struct Site(Rc<RefCell<(Vec<(u64, String)>, VecDeque<(u64, Arrival)>)>>);
impl Net for Site {
    fn start(&mut self, id: u64, r: Request) {
        self.0.borrow_mut().0.push((id, r.url));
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
impl Site {
    /// Answers what was asked for, and says what that was.
    fn answer(&self) -> String {
        let mut s = self.0.borrow_mut();
        let asked = std::mem::take(&mut s.0);
        let mut out = Vec::new();
        for (id, url) in asked {
            let found = url.ends_with("woff2");
            out.push(url.rsplit('/').next().unwrap_or("").to_string());
            let head = Head {
                status: if found { 200 } else { 404 },
                reason: String::new(),
                url,
                headers: Vec::new(),
            };
            s.1.push_back((id, Arrival::Head(head)));
            if found {
                s.1.push_back((id, Arrival::Data(FONT.to_vec())));
            }
            s.1.push_back((id, Arrival::Done));
        }
        out.sort();
        out.join()
    }
}
trait Join {
    fn join(&self) -> String;
}
impl Join for Vec<String> {
    fn join(&self) -> String {
        self[..].join(" ")
    }
}

fn open(html: &str) -> (LivePage, Site) {
    open_with(html, options())
}
fn options() -> Options {
    Options {
        book: Some(Rc::new(FontBook::new())),
        ..Options::default()
    }
}
fn open_with(html: &str, options: Options) -> (LivePage, Site) {
    let site = Site::default();
    let mut p = LivePage::new("https://a.org/dir/x.html", options, Box::new(site.clone()));
    p.read(html);
    p.end();
    settle(&mut p);
    (p, site)
}
fn settle(p: &mut LivePage) {
    for _ in 0..2000 {
        match p.step(Duration::ZERO) {
            Status::Busy => {}
            Status::Until(_) => std::thread::sleep(Duration::from_millis(1)),
            _ => break,
        }
    }
}
fn value(p: &mut LivePage, source: &str) -> String {
    let source = format!("String({source})");
    p.eval(&source).expect("runs").trim_matches('"').to_string()
}

const PAGE: &str = "<style>
    @font-face { font-family: Mine; src: url(../f/none.ttf), url('../f/a.woff2') format('woff2');
                 unicode-range: U+7C0-7FF }
    @font-face { font-family: Mine; src: url(other.woff2); unicode-range: U+400-4FF }
    span { font: 20px Mine, Arial }
    </style><body><span id=s>ab &#x7d2;&#x7de;&#x7cf;</span>
    <script>var log = [], s = document.fonts;
    for (const k of ['loading', 'loadingdone', 'loadingerror'])
        s.addEventListener(k, e => log.push(k + e.fontfaces.length));
    s.ready.then(x => log.push('ready' + (x === s)));
    [...s][0].loaded.then(f => log.push(f.family + f.status));
    var width = () => document.getElementById('s').getBoundingClientRect().width;
    var before = width();</script>";

#[test]
fn a_font_is_fetched_when_text_needs_it_and_the_page_is_laid_out_again() {
    let (mut p, site) = open(PAGE);
    assert_eq!(
        value(&mut p, "log.join() + s.status + s.size"),
        "loading0loading2"
    );
    assert_eq!(value(&mut p, "s.check('20px Mine', '\\u07d2')"), "false");
    assert_eq!(value(&mut p, "s.check('20px Mine', 'a')"), "true");
    assert_eq!(site.answer(), "none.ttf");
    settle(&mut p);
    let before = p.page().dom.version;
    assert_eq!(site.answer(), "a.woff2");
    settle(&mut p);
    // Whoever shows the page finds that it looks otherwise now.
    assert_ne!(p.page().dom.version, before);
    assert_eq!(site.answer(), "");
    assert_eq!(
        value(&mut p, "log.join()"),
        "loading0,Mineloaded,loadingdone1,readytrue"
    );
    assert_eq!(
        value(&mut p, "s.status + (width() != before)"),
        "loadedtrue"
    );
    assert_eq!(
        value(&mut p, "[...s].map(f => f.status)"),
        "loaded,unloaded"
    );
    assert_eq!(value(&mut p, "s.check('20px Mine', '\\u07d2')"), "true");
}

#[test]
fn a_script_loads_fonts_of_its_own_and_hears_of_those_that_fail() {
    let (mut p, site) = open(
        "<span id=s style='font: 20px Own'>&#x7d2;&#x7de;</span><script>var log = [];
         var a = new FontFace('Own', 'url(a.woff2)', {weight: '700'}),
             b = new FontFace('b', 'url(b.ttf)'), c = new FontFace('c', 'nothing');
         var tell = n => [x => log.push(n + x.status), e => log.push(n + e.name)];
         a.load().then(...tell('a')); b.load().then(...tell('b')); c.loaded.then(...tell('c'));
         document.fonts.load('bold 1em Own').then(l => log.push('load' + l.length));
         var width = () => document.getElementById('s').getBoundingClientRect().width;
         var before = width();</script>",
    );
    assert_eq!(
        value(&mut p, "[a.status, b.status, c.status]"),
        "loading,loading,error"
    );
    assert_eq!(site.answer(), "a.woff2 b.ttf");
    settle(&mut p);
    assert_eq!(
        value(&mut p, "log.sort()"),
        "aloaded,bNetworkError,cSyntaxError,load0"
    );
    assert_eq!(value(&mut p, "width() == before"), "true");
    let now = "(document.fonts.add(a), document.fonts.has(a) && width() != before)";
    assert_eq!(value(&mut p, now), "true");
    assert_eq!(
        value(&mut p, "document.fonts.delete(a) && width() == before"),
        "true"
    );
}

#[test]
fn a_font_only_the_text_asks_for_tells_its_script_that_it_is_not_there() {
    let (mut p, _) = open(
        "<script>var said = '', f = new FontFace('Own', 'local(\"nobody has this\")');
         document.fonts.add(f); f.loaded.catch(e => said = e.name)</script>
         <p style='font-family: Own'>a</p>",
    );
    settle(&mut p);
    assert_eq!(value(&mut p, "said"), "NetworkError");
}
#[test]
fn a_page_that_waits_for_its_fonts_goes_on_without_any() {
    let net = Box::new(Offline::new());
    let mut p = LivePage::new("https://example.org/", Options::default(), net);
    p.read(
        "<script>var log = []; let f = new FontFace('A', 'url(a)', {weight: 'bold'});
         document.fonts.add(f); f.load().then(x => log.push(x.family + x.weight + x.status));
         document.fonts.ready.then(s => log.push(s.size + [...s][0].family));
         document.fonts.load('1em \"My font\"').then(l => log.push('none' + l.length));</script>",
    );
    p.end();
    p.run(Duration::from_secs(1));
    assert_eq!(
        p.eval("log.sort().join()").as_deref(),
        Ok("1A,Aboldloaded,none0")
    );
}

#[test]
fn a_canvas_measures_text_in_the_faces_of_the_page() {
    let (mut p, _) = open("<span id=s style='font: italic 20px Arial'>AVA office</span>");
    let script = "(() => { let c = document.createElement('canvas').getContext('2d');
        let of = f => { c.font = f; return c.measureText('AVA office'); };
        let w = document.getElementById('s').getBoundingClientRect().width;
        let m = of('italic 20px Arial'), n = of('20px monospace');
        return [Math.abs(m.width - w) < 0.01, n.width != m.width, m.fontBoundingBoxAscent,
            m.actualBoundingBoxAscent > 13 && m.actualBoundingBoxAscent < 16,
            Math.abs(m.actualBoundingBoxRight - w) < 2, m.actualBoundingBoxDescent < 1]; })()";
    assert_eq!(value(&mut p, script), "true,true,18,true,true,true");
}

#[test]
fn fonts_that_come_close_together_are_taken_up_at_once() {
    let (mut p, site) = open(
        "<style>@font-face { font-family: One; src: url(1.woff2) }
        @font-face { font-family: Two; src: url(2.woff2) }
        a { font: 20px One } b { font: 20px Two }</style>
        <a id=a>&#x7d2;</a><b id=b>&#x7de;&#x7cf;</b><script>
        var wide = i => document.getElementById(i).getBoundingClientRect().width;
        var both = () => wide('a') + ' ' + wide('b'), before = both();
        var states = () => [...document.fonts].map(f => f.status).join();</script>",
    );
    let first = site.0.borrow_mut().0.split_off(1);
    assert_eq!(site.answer(), "2.woff2");
    while p.step(Duration::ZERO) == Status::Busy {}
    // The other one may be here in a moment.
    assert_eq!(
        value(&mut p, "states() + (both() == before)"),
        "loading,loadingtrue"
    );
    site.0.borrow_mut().0.extend(first);
    assert_eq!(site.answer(), "1.woff2");
    while p.step(Duration::ZERO) == Status::Busy {}
    assert_eq!(
        value(&mut p, "states() + (both() == before)"),
        "loaded,loadedfalse"
    );
}

#[test]
fn a_font_does_not_wait_long_for_one_that_is_slow() {
    let (mut p, site) = open(
        "<style>@font-face { font-family: One; src: url(1.woff2) }
        @font-face { font-family: Two; src: url(2.woff2) }
        a { font: 20px One } b { font: 20px Two }</style>
        <a>&#x7d2;</a><b>&#x7de;</b><script>document.body.offsetWidth;
        var states = () => [...document.fonts].map(f => f.status).join();</script>",
    );
    let _slow = site.0.borrow_mut().0.split_off(1);
    assert_eq!(site.answer(), "2.woff2");
    settle(&mut p);
    std::thread::sleep(Duration::from_millis(160));
    settle(&mut p);
    assert_eq!(value(&mut p, "states()"), "loading,loaded");
}

#[test]
fn text_is_in_the_faces_of_its_language_which_goes_down_to_what_is_in_an_element() {
    let (mut p, _) = open(
        "<!doctype html><html lang=ja><style>span, i { font: 16px sans-serif }</style>
        <p><span>a</span><p lang=en><span>b</span><p lang=x><span lang=zh-TW>c</span>
        <p><i lang=''>d</i><script>
        var high = () => [...document.querySelectorAll('span, i')]
            .map(e => e.getBoundingClientRect().height).join();</script>",
    );
    assert_eq!(value(&mut p, "high()"), "16,18,22,18");
    // Another language that is told later counts at once.
    let later = "(document.documentElement.lang = 'en',
        document.querySelector('i').lang = 'zh-TW', high())";
    assert_eq!(value(&mut p, later), "18,18,22,22");
    let xml = "(document.querySelector('span')
        .setAttributeNS('http://www.w3.org/XML/1998/namespace', 'lang', 'zh-TW'), high())";
    assert_eq!(value(&mut p, xml), "22,18,22,22");
    assert_eq!(
        value(
            &mut p,
            "getComputedStyle(document.querySelector('span')).fontFamily"
        ),
        "sans-serif"
    );
}

/// The answer of a script about a page whose text is 16 pixels large on lines
/// of 20.
fn on_lines(html: &str, source: &str) -> String {
    let (mut p, _) = open(&format!(
        "<!doctype html><style>body {{ font: 16px/20px Arial; margin: 0 }}</style>
        <script>var box = s => document.querySelector(s).getBoundingClientRect(),
        lefts = s => [...document.querySelectorAll(s)]
            .map(e => Math.round(e.getBoundingClientRect().left)).join();</script>{html}"
    ));
    value(&mut p, source)
}

#[test]
fn text_of_a_typewriter_is_smaller_unless_its_size_is_told_in_pixels() {
    let html = "<div style='font-size: medium'><code>a</code><pre>b<code>c</code></pre>
        <code style='font-size: .5em'>d</code><code style='font-family: Menlo, monospace'>e</code>
        <code style='font-size: 20px'>f</code><code style='font-size: small'>g</code></div>
        <div style='font-size: 20px'><code>h</code></div>";
    let sizes = "[...document.querySelectorAll('code')].map(e => getComputedStyle(e).fontSize)";
    assert_eq!(on_lines(html, sizes), "13px,13px,6.5px,16px,20px,12px,20px");
}
#[test]
fn lengths_in_letters_go_by_the_letters_of_the_font_at_hand() {
    let html = "<p style='width: 10ch'></p><p style='width: 10ch; font-family: monospace'></p>";
    let wide = "[...document.querySelectorAll('p')].map(e => Math.round(e.offsetWidth))";
    assert_eq!(on_lines(html, wide), "89,96");
}
#[test]
fn tabs_go_on_to_the_next_stop_which_a_page_may_put_elsewhere() {
    let html = "<pre style='font: 16px Arial; margin: 0'>\t<i>a</i>\t<i>a</i></pre>
        <pre style='font: 16px Arial; margin: 0; tab-size: 50px'>aa\t<b>a</b>\t<b>a</b></pre>";
    assert_eq!(
        on_lines(html, "lefts('i') + ' ' + lefts('b')"),
        "36,71 50,100"
    );
}
#[test]
fn a_block_that_shows_so_many_lines_ends_after_them_until_it_shows_more() {
    let html = "<div id=d style='display: -webkit-box; -webkit-box-orient: vertical;
        -webkit-line-clamp: 2; overflow: hidden; width: 70px'>aa bb cc <p>dd ee ff gg hh</p></div>";
    assert_eq!(on_lines(html, "box('#d').height"), "56");
    let opened = "(d.offsetHeight, d.style.webkitLineClamp = 'none', box('#d').height)
        + ' ' + box('p').height";
    assert_eq!(on_lines(html, opened), "92 40");
}
#[test]
fn a_last_word_that_is_drawn_near_stays_beside_the_one_before_it() {
    // A space beside this letter is narrower, also where it ends the text.
    let html = "<div style='display: flex'><p>\n <u>Serie A</u>\n </p></div>";
    assert_eq!(
        on_lines(html, "document.querySelector('u').getClientRects().length"),
        "1"
    );
}
#[test]
fn old_words_for_a_row_of_boxes_mean_nothing_in_a_new_one() {
    let html = "<div style='display: -webkit-box; display: flex; -webkit-box-pack: justify;
        -webkit-box-align: end; height: 50px'><b style='-webkit-box-flex: 1'>a</b><i>b</i></div>
        <div style='display: -webkit-box; -webkit-box-pack: end; width: 100px'><u>c</u></div>";
    let source =
        "[box('b').width < 20, box('i').left < 20, box('b').height, box('u').left > 80].join()";
    assert_eq!(on_lines(html, source), "true,true,50,true");
}
#[test]
fn an_old_column_of_boxes_puts_them_in_the_middle_and_from_the_end_if_asked() {
    let html = "<style>div { display: -webkit-box; -webkit-box-orient: vertical; width: 100px }
        b { display: block; width: 20px }</style>
        <div style='-webkit-box-align: center'><b>a</b><b>b</b></div>
        <div style='-webkit-box-direction: reverse'><b>c</b><b>d</b></div>";
    let source =
        "[...document.querySelectorAll('b')].map(b => b.offsetLeft + ' ' + b.offsetTop).join()";
    assert_eq!(on_lines(html, source), "40 0,40 20,0 60,0 40");
}
#[test]
fn only_an_old_box_is_painted_without_the_lines_that_are_too_many() {
    use kobo_paint::scene::Item;
    let painted = |display: &str| {
        let (mut p, _) = open(&format!(
            "<p style='display: -webkit-box; display: {display}; overflow: hidden; width: 70px;
            -webkit-box-orient: vertical; -webkit-line-clamp: 1; font: 16px Arial'>aa bb cc dd ee"
        ));
        let scene = p.scene().expect("a page");
        let mut count = 0;
        for i in &scene.items {
            match i {
                Item::Text(run) => count += run.glyphs.len(),
                Item::Lines(all) => all.each(|_| true, |l| count += l.glyphs.len()),
                _ => {}
            }
        }
        count
    };
    let (all, few) = (painted("block"), painted("-webkit-box"));
    assert!(all >= 10 && few < all, "{all} {few}");
}
#[test]
fn lines_of_a_title_are_about_as_long_and_a_last_word_does_not_stand_alone() {
    let text = "The quick brown fox jumps over the lazy dog and runs <i>away</i>";
    let html = format!(
        "<p style='width: 200px; text-wrap: balance'>{text}</p>
        <p style='width: 200px; text-wrap: pretty'>{text}</p>
        <p style='width: 200px'>{text}</p>"
    );
    assert_eq!(on_lines(&html, "lefts('i')"), "98,36,0");
}
#[test]
fn a_line_that_ends_within_a_word_has_room_for_its_hyphen() {
    let of = |style: &str| {
        let html = format!(
            "<div style='width: min-content; {style}'><b>extra&shy;ordi&shy;nary</b></div>"
        );
        on_lines(
            &html,
            "Math.round(box('div').width) + ' ' + box('div').height",
        )
    };
    assert_eq!(of("font-weight: 400"), "44 60");
    assert_eq!(of("hyphens: none"), "102 20");
}
#[test]
fn lines_go_to_the_edges_they_are_told_to() {
    let html =
        "<div style='width: 100px; text-align: justify'>aa&nbsp;<i>bb</i> cc dd ee ff gg</div>
        <div style='width: 100px; text-align-last: right'>aa bb cc dd ee ff <i>gg</i></div>";
    assert_eq!(on_lines(html, "lefts('i')"), "28,82");
}
#[test]
fn a_box_whose_lines_go_down_is_as_wide_as_they_are_many() {
    let html = "<div style='writing-mode: vertical-rl; height: 60px'>aa bb cc dd</div>";
    assert_eq!(on_lines(html, "box('div').width"), "40");
}

#[test]
fn a_first_letter_has_a_look_of_its_own_as_long_as_the_page_says_so() {
    let html = "<style>.on::first-letter { float: left; font-size: 40px; line-height: 36px }
        </style><div class=on><p style='margin: 0; width: 100px'><b>Once</b> upon <i>a</i> time
        there was a king</p></div>";
    let on = on_lines(html, "lefts('i') + ' ' + box('p').height");
    let change = "(box('p'), document.querySelector('div').className = '', lefts('i'))
        + ' ' + box('p').height";
    let off = on_lines(html, change);
    assert_eq!(
        off,
        on_lines(
            &html.replace("class=on", ""),
            "lefts('i') + ' ' + box('p').height"
        )
    );
    assert_ne!(on, off);
    let change = "(box('p'), document.querySelector('b').firstChild.data = 'Then', box('i').left)";
    let same = html.replace("Once", "Then");
    assert_eq!(on_lines(html, change), on_lines(&same, "box('i').left"));
}

#[test]
fn small_text_stands_above_what_it_is_for_and_makes_room_when_it_is_wider() {
    let html =
        "<p style='margin: 0; line-height: 40px'><ruby>\u{65e5}<rt>\u{3042}</rt>\u{672c}<rt>\
        \u{3042}\u{3042}\u{3042}</rt></ruby><i>a</i></p>";
    // Signs are 16 wide, those above them half of that. They go over the
    // letter after them by half of one of theirs.
    assert_eq!(
        on_lines(html, "lefts('i') + ' ' + box('p').height"),
        "36 40"
    );
    let marks = "[...document.querySelectorAll('rt')].map(e => e.getBoundingClientRect())
        .map(r => [r.left, r.width].join()).join(' ')";
    assert_eq!(on_lines(html, marks), "0,16 16,24");
    let is_above = "document.querySelector('rt').getBoundingClientRect().bottom < 20";
    assert_eq!(on_lines(html, is_above), "true");
}
#[test]
fn lines_without_spaces_come_to_both_edges_too() {
    let html = "<p style='margin: 0; width: 70px; text-align: justify'>\
        \u{65e5}\u{65e5}<i>\u{65e5}</i>\u{65e5}<b>\u{65e5}</b></p>";
    assert_eq!(on_lines(html, "lefts('i') + ' ' + lefts('b')"), "36 0");
}

/// How words are parted for the tests: after every third letter.
fn parted(html: &str, source: &str) -> (String, usize) {
    let asked = Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    let options = Options {
        hyphens: Some(Rc::new(move |language, word| {
            count.set(count.get() + 1);
            match language.starts_with("en") {
                true => (3..word.len()).step_by(3).collect(),
                false => Vec::new(),
            }
        })),
        ..options()
    };
    let html = format!(
        "<!doctype html><html lang=en><style>body {{ font: 16px/20px Arial; margin: 0;
        hyphens: auto }} p {{ margin: 0; width: 60px }}</style>{html}"
    );
    let (mut p, _) = open_with(&html, options);
    (value(&mut p, source), asked.get())
}
#[test]
fn words_are_parted_where_their_language_allows_it_and_each_is_asked_for_once() {
    let high = "[...document.querySelectorAll('p')].map(e => e.offsetHeight / 20)";
    let words = "<p>understanding</p><p>understanding understanding</p>";
    assert_eq!(parted(words, high), ("2,4".into(), 1));
    // Names stay whole, and so do words of a language that nobody knows.
    // The last word of all goes to a line of its own rather.
    let last = "<p style='width: 90px'>of <b style='font-weight: 400'>understandin</b></p>
        <p style='width: 90px'>of <b style='font-weight: 400'>understandin</b> a</p>";
    let pieces = "[...document.querySelectorAll('b')].map(e => e.getClientRects().length)";
    assert_eq!(parted(last, pieces).0, "2,2");
    let last = "<p style='width: 90px'>of understandin</p>";
    let first = "(r => (r.setStart(document.querySelector('p').firstChild, 0),
        r.setEnd(document.querySelector('p').firstChild, 6),
        Math.round(r.getClientRects()[0].width)))(document.createRange())";
    assert_eq!(parted(last, first).0, "13");
    let whole = "<p>Understanding</p><p lang=xx>understanding</p>
        <p style='hyphens: manual'>understanding</p>
        <p style='hyphenate-limit-chars: 20'>understanding</p>
        <p style='white-space: nowrap'>understanding</p>";
    assert_eq!(parted(whole, high).0, "1,1,1,1,1");
    // Words with a tail in another box, and what is as narrow as can be.
    let parts = "<p style='width: 80px'>of <b>underst</b>anding</p>
        <p style='width: min-content'>understanding</p>";
    assert_eq!(parted(parts, high).0, "2,4");
}
#[test]
fn a_page_says_what_a_line_ends_with_within_a_word() {
    let source = "document.querySelector('p').offsetWidth";
    let html = |c| format!("<p style=\"width: min-content; hyphenate-character: {c}\">abcdef</p>");
    let widths = ["''", "auto", "'=='"].map(|c| parted(&html(c), source).0);
    assert_eq!(widths, ["26", "31", "44"]);
}
#[test]
fn small_text_above_goes_over_words_beside_it_by_half_a_letter() {
    let html = |css| {
        format!("<p style='margin: 0'>\u{65e5}<ruby>\u{65e5}<rt>\u{3042}\u{3042}\u{3042}\u{3042}</rt></ruby><i style='{css}'>\u{65e5}</i></p>")
    };
    // The small text is 32 wide and stands above 16.
    assert_eq!(
        on_lines(&html(""), "lefts('rt') + ' ' + lefts('i')"),
        "12 40"
    );
    let large = html("font-size: 20px");
    assert_eq!(on_lines(&large, "lefts('rt') + ' ' + lefts('i')"), "12 44");
}

#[test]
fn letters_draw_nearer_to_a_space_also_where_another_box_begins() {
    let line = |inner: &str| {
        let page = format!("<span style='font: 100px Arial'>{inner}</span>");
        parted(
            &page,
            "document.querySelector('span').getBoundingClientRect().width",
        )
        .0
    };
    let near = line("A A");
    for same in [
        "A <a>A</a>",
        "<a>A</a> A",
        "<a>A </a>A",
        "<a>A</a><i style='font-style: normal'> </i>A",
    ] {
        assert_eq!(line(same), near, "{same}");
    }
    // The widest a box can be is worked out by itself.
    let shrunk = line("<b style='font-weight: 400; display: inline-block'>A <a>A</a></b>");
    assert_eq!(shrunk, near);
    let kept = line("<b style='font-weight: 400; white-space: pre'>A A</b>");
    assert_eq!(kept, near);
    // Room at the side of a box keeps them apart.
    let far = line("A <a style='padding-left: 1px'>A</a>");
    assert!(far.parse::<f32>().unwrap() > near.parse::<f32>().unwrap() + 6.0);
}

#[test]
fn letters_of_another_face_are_made_as_high_as_a_page_asks() {
    let html = "<p><span>a</span><span style='font-size-adjust: 0.25'>a</span>
        <span style='font-size-adjust: from-font'>a</span></p>";
    let wide = "[...document.querySelectorAll('span')]
        .map(e => Math.round(e.getBoundingClientRect().width * 10))";
    // Small letters of this face are 0.528 of its size high.
    assert_eq!(parted(html, wide).0, "89,42,89");
}

#[test]
fn balanced_lines_leave_the_least_room_when_all_of_it_is_squared() {
    let lines = "[...document.querySelectorAll('p')].map(p => {
        let out = [], y = -9, w = document.createTreeWalker(p, 4), n;
        while (n = w.nextNode()) for (let i = 0; i < n.data.length; i++) {
            let r = document.createRange();
            r.setStart(n, i); r.setEnd(n, i + 1);
            let c = r.getClientRects()[0];
            if (!c) continue;
            if (c.y > y + 5) { out.push(''); y = c.y; }
            out[out.length - 1] += n.data[i];
        }
        return out.map(l => l.trim()).join('|');
    }).join('/')";
    let page = |width: u32, text: &str| {
        format!("<p style='width: {width}px; text-wrap: balance; hyphens: none'>{text}</p>")
    };
    let text = "The understanding of <b style='font-weight: 400'>representation is</b> \
        necessary for information";
    let html = [
        page(200, text),
        page(260, text),
        page(
            200,
            "A short heading with extraordinarily representative words",
        ),
        page(
            150,
            "Many more people came to see the performance than had been expected by anyone",
        ),
    ]
    .concat();
    let expected = "The understanding|of representation is|necessary for information\
        /The understanding of representation|is necessary for information\
        /A short heading|with extraordinarily|representative words\
        /Many more people|came to see the|performance|than had been|expected by anyone";
    assert_eq!(parted(&html, lines).0, expected);
}
#[test]
fn the_rest_of_a_name_that_was_cut_is_parted_like_any_word() {
    let html = "<p style='overflow-wrap: anywhere'>Understandingandmore</p>";
    // Seven letters have room, then come "anding-", "and-" and "more".
    let high = "document.querySelector('p').offsetHeight / 20";
    assert_eq!(parted(html, high).0, "4");
}

#[test]
fn whoever_waits_for_fonts_waits_for_those_of_text_put_there_just_before() {
    let (mut p, site) = open(
        "<style>@font-face { font-family: Mine; src: url(a.woff2) }</style><p id=t></p>
         <script>var log = []; document.fonts.ready.then(s => log.push('none'))</script>",
    );
    assert_eq!(value(&mut p, "log.join()"), "none");
    let ask = "(t.style.font = '20px Mine', t.textContent = '\\u07d2',
        document.fonts.ready.then(s => log.push([...s][0].status)), 1)";
    value(&mut p, ask);
    settle(&mut p);
    assert_eq!(value(&mut p, "log.join()"), "none");
    assert_eq!(site.answer(), "a.woff2");
    settle(&mut p);
    assert_eq!(value(&mut p, "log.join()"), "none,loaded");
}
#[test]
fn a_font_that_a_worker_has_loaded_is_there_as_soon_as_it_is_added() {
    let (mut p, site) = open(
        "<script>var said = '';
         const s = `(async () => {
             const c = new OffscreenCanvas(9, 9).getContext('2d');
             c.font = '20px Own';
             const wide = () => c.measureText('\\u07d2\\u07de\\u07cf').width;
             const before = wide();
             const f = new FontFace('Own', 'url(https://a.org/f/a.woff2)');
             await f.load();
             const loaded = wide() === before;
             fonts.add(f);
             postMessage([loaded, wide() !== before].join());
         })()`;
         const w = new Worker(URL.createObjectURL(new Blob([s])));
         w.onmessage = e => said = e.data;
         w.onerror = e => said = e.message;</script>",
    );
    assert_eq!(site.answer(), "a.woff2");
    settle(&mut p);
    assert_eq!(value(&mut p, "said"), "true,true");
    assert_eq!(site.answer(), "", "it is not fetched again");
}
