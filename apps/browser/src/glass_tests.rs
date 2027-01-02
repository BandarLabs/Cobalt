//! Pages painted from their own styles, from the address to the glass.

use super::scripted_tests::Reader;
use super::*;
use kobo_paint::scene::{Target, TargetKind};

const HOME: &str = "https://example.com/";

fn painted(files: &[(&'static str, &str)]) -> Reader {
    let mut reader = Reader::new(files);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    reader
}

fn glass(reader: &Reader) -> &glass::Glass {
    let app = reader.runner.app();
    assert!(
        app.on_glass(),
        "not painted: {:?}, {}, glass {}",
        app.view,
        app.loaded.is_some(),
        app.glass.is_some()
    );
    app.glass.as_ref().unwrap()
}

fn target(reader: &Reader, kind: TargetKind) -> Target {
    let scene = glass(reader).scene();
    let found = scene.targets.iter().find(|target| target.kind == kind);
    found.cloned().expect("something of that kind to tap")
}

fn tap(reader: &mut Reader, kind: TargetKind) {
    let node = target(reader, kind).node;
    reader.act(&format!("glass-{node}"));
}

#[test]
fn a_page_without_scripts_is_painted_too_with_its_own_sheet() {
    let reader = painted(&[
        (
            HOME,
            "<title>Plain</title><link rel=stylesheet href=/s.css><h1>Hello</h1>",
        ),
        (
            "https://example.com/s.css",
            "body { background: rgb(10, 20, 30) }",
        ),
    ]);
    assert_eq!(glass(&reader).scene().ground.0, [10, 20, 30, 255]);
    assert!(reader.text().contains("Hello"));
}

#[test]
fn a_page_can_be_shown_without_its_scripts_and_then_with_them_again() {
    let page = "<!doctype html><p id=p>As it came</p><noscript><p>Made for paper</p></noscript>
        <script>document.getElementById('p').textContent = 'As scripts left it'</script>";
    let next = "https://example.com/next";
    let mut reader = painted(&[(HOME, page), (next, page)]);
    let offers = |reader: &Reader, label: &str| reader.text().contains(label);
    let choose = |reader: &mut Reader| {
        reader.act("browser-more");
        reader.act("scripts");
    };
    assert!(offers(&reader, "As scripts left it") && !offers(&reader, "Made for paper"));
    choose(&mut reader);
    assert!(reader.runner.app().on_glass());
    assert!(offers(&reader, "As it came") && offers(&reader, "Made for paper"));
    assert!(!offers(&reader, "<p>"), "{}", reader.text());
    // It is about this page, and stays so until it is asked for again.
    reader.act("reload");
    assert!(offers(&reader, "Made for paper"));
    reader.open(next);
    assert!(offers(&reader, "As scripts left it"));
    reader.open(HOME);
    assert!(offers(&reader, "Made for paper"));
    choose(&mut reader);
    assert!(offers(&reader, "As scripts left it"));
}

#[test]
fn a_long_word_in_a_narrow_column_is_broken_only_where_its_page_asks_for_it() {
    let lines = |hyphens: &str, language: &str| {
        let page = format!(
            "<html lang={language}><p style='width: 60px; hyphens: {hyphens}'>hyphenation</p>"
        );
        glass(&painted(&[(HOME, &page)])).scene().whole.len()
    };
    assert_eq!(lines("manual", "en"), 1);
    assert!(lines("auto", "en") > 1);
    // There are no patterns for this one, so the word stays whole.
    assert_eq!(lines("auto", "fi"), 1);
}

#[test]
fn a_long_page_is_turned_screen_by_screen_and_stops_at_its_ends() {
    let words = "<p>Some words to read</p>".repeat(200);
    let mut reader = painted(&[(HOME, &words)]);
    let screens = glass(&reader).screens();
    assert!(screens > 3, "{screens}");
    reader.act("previous-page");
    assert!(glass(&reader).top() < 1.0);
    for _ in 0..screens + 2 {
        reader.act("next-page");
    }
    let end = glass(&reader).top();
    assert!(end > 1000.0);
    reader.act("previous-page");
    assert!(glass(&reader).top() < end);
}

#[test]
fn the_scroll_bar_beside_a_painted_page_goes_from_its_top_to_its_end() {
    // Text that is hidden is still in the plain version of the page, whose
    // own pages would put the bar somewhere else.
    let words = "<p>Some words to read</p>".repeat(200);
    let hidden = format!("<div style='display: none'>{words}</div>{words}");
    let mut reader = painted(&[(HOME, &hidden)]);
    let bar = |reader: &Reader| {
        let app = reader.runner.app();
        let screen = app.screen(&kobo_ui::CLARA_BW_METRICS).build();
        let turns = screen.page_turns.expect("a page to turn");
        kobo_ui::PageTurns::scroll_fraction(turns.previous).expect("a scroll bar")
    };
    assert_eq!(bar(&reader), 0);
    let mut last = 0;
    for _ in 1..glass(&reader).screens() {
        reader.act("next-page");
        assert!(bar(&reader) > last, "{} after {last}", bar(&reader));
        last = bar(&reader);
    }
    assert_eq!(last, u16::MAX);
}

#[test]
fn a_page_with_a_long_menu_before_its_headline_is_painted_all_the_same() {
    let menu = "<li><a href=/x>Section</a></li>".repeat(300);
    let story = "<p>A sentence of the story that goes on for some while.</p>".repeat(40);
    let page = format!(
        "<title>News</title><nav><ul>{menu}</ul></nav>\
         <main><article><h1>Headline</h1>{story}</article></main>"
    );
    let mut reader = painted(&[(HOME, &page)]);
    glass(&reader);
    // As text it still opens at the headline.
    reader.runner.app_mut().plain = true;
    reader.open(HOME);
    let app = reader.runner.app();
    assert!(app.loaded.as_ref().is_some_and(|page| page.full.is_some()));
}

#[test]
fn back_leads_through_every_page_also_through_one_that_was_reloaded() {
    let mut reader = painted(&[
        (HOME, "<h1>First</h1>"),
        ("https://example.com/2", "<h1>Second</h1>"),
        ("https://example.com/3", "<h1>Third</h1>"),
    ]);
    reader.open("https://example.com/2");
    reader.act("reload");
    assert!(reader.text().contains("Second"));
    reader.open("https://example.com/3");
    reader.act("back");
    assert!(reader.text().contains("Second"), "{}", reader.text());
    reader.act("back");
    assert!(reader.text().contains("First"), "{}", reader.text());
}

#[test]
fn a_link_on_a_painted_page_leads_to_its_page() {
    let mut reader = painted(&[
        (HOME, "<a href=/next>Next</a>"),
        ("https://example.com/next", "<h1>Arrived</h1>"),
    ]);
    tap(&mut reader, TargetKind::Link);
    assert!(reader.text().contains("Arrived"), "{}", reader.text());
    glass(&reader);
}

#[test]
fn a_button_on_a_painted_page_runs_its_script_and_the_page_is_painted_anew() {
    let mut reader = painted(&[(
        HOME,
        "<!doctype html><button onclick=\"document.body.style.background='rgb(1, 2, 3)'\">Go</button>",
    )]);
    assert_ne!(glass(&reader).scene().ground.0, [1, 2, 3, 255]);
    tap(&mut reader, TargetKind::Press);
    assert_eq!(glass(&reader).scene().ground.0, [1, 2, 3, 255]);
}

#[test]
fn a_field_on_a_painted_page_opens_the_keyboard_with_what_it_says() {
    let mut reader = painted(&[(HOME, "<form><input name=q value=moon></form>")]);
    tap(&mut reader, TargetKind::Entry);
    let app = reader.runner.app();
    let filling = app.filling.as_ref().expect("a keyboard");
    assert_eq!(filling.seen(), "moon");
    reader.act("fill-close");
    glass(&reader);
}

// Exercise the published tap rectangles and the same letter keys as the
// reader. Assigning the parsed form value would bypass the painted page.
fn finger(reader: &mut Reader, name: &str) {
    let screen = reader.screen.as_ref().expect("a displayed page");
    let metrics = reader.runner.context().metrics();
    let layout = screen.layout_with(&metrics, &page_mode::drawn_around(screen));
    let action = action_id(name);
    let rect = layout
        .rect_of_action(action)
        .unwrap_or_else(|| panic!("no target for {name}"));
    let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
    assert!(
        (0..metrics.width).contains(&x) && (0..metrics.height).contains(&y),
        "{name}"
    );
    let hit = layout.hit_test(x, y).expect("a finger hits a control");
    assert_eq!(hit, action, "{name}");
    let commands = reader.runner.action(hit);
    reader.serve(commands);
}

fn type_query(reader: &mut Reader) -> u32 {
    let page = reader.runner.app_mut().scripted.as_mut().unwrap();
    let node = page.by_id("query").expect("a query control");
    assert_eq!(glass(reader).finger_on(node), Some(node));
    finger(reader, &format!("glass-{node}"));
    reader.wait();
    for key in ["kb.r0c2", "kb.space", "kb.r0c7", "kb.r2c5", "kb.r1c7"] {
        finger(reader, key);
    }
    let app = reader.runner.app();
    let filling = app.filling.as_ref().expect("keyboard on the painted page");
    assert_eq!(filling.control.node, node);
    assert_eq!(filling.seen(), "e ink");
    assert!(!app.form_entry.is_open());
    node
}

/// The box of a search page often has no room around its text, so that a mark
/// of the page would stand beside the one that moves, and stay when it is gone.
#[test]
fn a_field_has_one_mark_where_the_next_letter_goes_and_none_when_the_keys_are_gone() {
    let page = "<!doctype html><style>* { margin: 0; outline: none }</style>
        <input id=query autofocus style='border: 0; padding: 0; width: 220px; height: 36px'>";
    let mut reader = painted(&[(HOME, page)]);
    let dark = |reader: &mut Reader| {
        let app = reader.runner.app_mut();
        app.glass.as_ref().unwrap().forget();
        let commands = reader.runner.action(action_id("kb.end"));
        let dots = commands.iter().find_map(|command| match command {
            kobo_sdk::Command::PutPicture {
                handle,
                width,
                pixels,
                ..
            } if *handle == page_mode::HANDLE => Some((*width as usize, pixels.clone())),
            _ => None,
        });
        reader.serve(commands);
        let (width, dots) = dots.expect("the page with its field");
        // Across the middle of the field, where it holds no letters.
        let row = &dots[36 * width..37 * width];
        let mut marks = 0;
        let mut was_dark = false;
        for dot in row {
            let is_dark = *dot < 128;
            marks += usize::from(is_dark && !was_dark);
            was_dark = is_dark;
        }
        marks
    };
    let scene = glass(&reader).scene();
    let black =
        |item: &kobo_paint::scene::Item| format!("{item:?}").contains("Color([0, 0, 0, 255])");
    assert!(!scene.items.iter().any(black), "{:?}", scene.items);
    let node = target(&reader, TargetKind::Entry).node;
    finger(&mut reader, &format!("glass-{node}"));
    reader.wait();
    assert_eq!(dark(&mut reader), 1);
}

#[test]
fn painted_search_mirrors_keystrokes_without_repainting_or_sending_a_draft() {
    let page = "<!doctype html><form action=/search><textarea id=query rows=1 name=q
        placeholder='Search the web' style='width:220px;height:36px'></textarea>
        <button>Search</button></form>
        <script>query.oninput = () => document.body.style.background='rgb(1, 2, 3)'</script>";
    let mut reader = painted(&[(HOME, page)]);
    let node = target(&reader, TargetKind::Entry).node;
    finger(&mut reader, &format!("glass-{node}"));
    reader.wait();
    let key = |reader: &mut Reader, name: &str| {
        let commands = reader.runner.action(action_id(name));
        let pixels = commands
            .iter()
            .find_map(|command| match command {
                kobo_sdk::Command::PutPicture { handle, pixels, .. }
                    if *handle == page_mode::HANDLE =>
                {
                    Some(pixels.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no page preview for {name}"));
        reader.serve(commands);
        pixels
    };
    // A full raster would time out. The same pixels must return after
    // reversing an edit, including the caret and erased text.
    let glass = reader.runner.app_mut().glass.as_mut().unwrap();
    let patience = std::mem::replace(&mut glass.patience, std::time::Duration::ZERO);
    let k = key(&mut reader, "kb.r1c7");
    let commands = reader.runner.action(action_id("kb.end"));
    assert!(!commands
        .iter()
        .any(|c| matches!(c, kobo_sdk::Command::PutPicture { .. })));
    reader.serve(commands);
    let ko = key(&mut reader, "kb.r0c8");
    assert!(k != ko);
    assert!(key(&mut reader, "kb.left") != ko);
    assert!(key(&mut reader, "kb.right") == ko);
    assert!(key(&mut reader, "kb.backspace") == k);
    assert!(key(&mut reader, "fill-clear") != k);
    assert!(key(&mut reader, "kb.r1c7") == k);
    assert!(key(&mut reader, "kb.r0c8") == ko);
    let app = reader.runner.app_mut();
    app.glass.as_mut().unwrap().patience = patience;
    assert_eq!(app.filling.as_ref().unwrap().seen(), "ko");
    assert_eq!(
        app.scripted.as_mut().unwrap().control(node).unwrap().value,
        ""
    );
    assert_eq!(reader.asked, [HOME]);
    // Inspect the first frame of Done, before a timer or fetch can finish.
    let commands = reader.runner.action(action_id("fill-close"));
    let app = reader.runner.app_mut();
    assert_eq!(
        app.scripted.as_mut().unwrap().control(node).unwrap().value,
        "ko"
    );
    assert_eq!(app.glass.as_ref().unwrap().scene().ground.0, [1, 2, 3, 255]);
    reader.serve(commands);
    assert_eq!(reader.asked, [HOME]);
}

#[test]
fn switching_painted_fields_commits_the_first_and_cancels_only_the_second() {
    let mut reader = painted(&[(
        HOME,
        "<form>
        <input id=first name=first style='display:block;height:38px'>
        <input id=second name=second style='display:block;height:38px' value=original>
        </form>",
    )]);
    let page = reader.runner.app_mut().scripted.as_mut().unwrap();
    let first = page.by_id("first").unwrap();
    let second = page.by_id("second").unwrap();
    finger(&mut reader, &format!("glass-{first}"));
    finger(&mut reader, "kb.r0c0");
    finger(&mut reader, &format!("glass-{second}"));
    let app = reader.runner.app_mut();
    assert_eq!(app.filling.as_ref().unwrap().seen(), "original");
    assert_eq!(
        app.scripted.as_mut().unwrap().control(first).unwrap().value,
        "q"
    );
    finger(&mut reader, "fill-clear");
    finger(&mut reader, "kb.r0c1");
    finger(&mut reader, "fill-cancel");
    reader.wait();
    finger(&mut reader, &format!("glass-{second}"));
    assert_eq!(
        reader.runner.app().filling.as_ref().unwrap().seen(),
        "original"
    );
    assert_eq!(reader.asked, [HOME]);
}

#[test]
fn painted_search_submits_the_query_hidden_fields_and_first_button_once() {
    const BING: &str = "https://www.bing.com/";
    const RESULT: &str = "https://www.bing.com/search?q=e+ink&form=QBLH&go=one";
    // Local responses for common search box markup, never a live request.
    for field in [
        "<input id=query type=search name=q>",
        "<textarea id=query name=q rows=1></textarea>",
    ] {
        let body = format!(
            "<!doctype html><form method=get action=/search>{field}
             <input type=hidden name=form value=QBLH>
             <button name=go value=one>Search</button>
             <button name=go value=two>Other</button></form>"
        );
        let mut reader = Reader::new(&[(BING, &body), (RESULT, "<p>Results for e ink</p>")]);
        reader.runner.app_mut().plain = false;
        reader.open(BING);
        type_query(&mut reader);
        assert_eq!(reader.asked, [BING]);
        finger(&mut reader, "kb.enter");
        reader.wait();
        assert_eq!(reader.asked, [BING, RESULT], "{field}");
        assert!(reader.text().contains("Results for e ink"));
    }
}

#[test]
fn tapping_the_search_button_above_the_keys_sends_the_current_edit() {
    const FOUND: &str = "https://example.com/search?q=e+ink";
    let mut reader = painted(&[
        (
            HOME,
            "<form role=search action=/search><textarea id=query name=q rows=1></textarea>
                <button id=go>Search</button></form>",
        ),
        (FOUND, "<p>Found it</p>"),
    ]);
    type_query(&mut reader);
    let page = reader.runner.app_mut().scripted.as_mut().unwrap();
    let button = page.by_id("go").expect("a submit button");
    finger(&mut reader, &format!("glass-{button}"));
    reader.wait();
    assert_eq!(reader.asked, [HOME, FOUND]);
    assert!(reader.text().contains("Found it"));
}

#[test]
fn a_painted_search_can_cancel_enter_or_submit_without_a_second_request() {
    for event in ["keydown", "submit"] {
        let body = format!(
            "<!doctype html><form action=/find>
             <textarea id=query role=searchbox name=term></textarea>
             <button>Search</button></form><p id=result>Waiting</p>
             <script>document.querySelector('form').addEventListener('{event}', e => {{
               if (e.type === 'keydown' && e.key !== 'Enter') return;
               e.preventDefault();
               document.getElementById('result').textContent =
                 e.type + ' cancelled for ' + document.getElementById('query').value;
             }});</script>"
        );
        let mut reader = painted(&[(HOME, &body)]);
        type_query(&mut reader);
        finger(&mut reader, "kb.enter");
        reader.wait();
        assert_eq!(reader.asked, [HOME], "{event}");
        let text = reader.text();
        assert!(
            text.contains(&format!("{event} cancelled for e ink")),
            "{text}"
        );
    }
}

#[test]
fn closing_or_cancelling_a_search_does_not_send_it() {
    for (key, kept) in [("fill-close", "e ink"), ("fill-cancel", "")] {
        let mut reader = painted(&[(
            HOME,
            "<form action=/search><textarea id=query inputmode=search name=q></textarea>
             <button>Search</button></form>",
        )]);
        let node = type_query(&mut reader);
        finger(&mut reader, key);
        reader.wait();
        assert_eq!(reader.asked, [HOME]);
        assert_eq!(glass(&reader).finger_on(node), Some(node));
        let page = reader.runner.app_mut().scripted.as_mut().unwrap();
        assert_eq!(page.control(node).unwrap().value, kept, "{key}");
    }
}

#[test]
fn done_in_an_ordinary_multiline_field_keeps_the_line_break_without_sending() {
    // A field name alone does not make a search form.
    let mut reader = painted(&[(
        HOME,
        "<form action=/notes><textarea id=query name=q></textarea>
         <button>Save notes</button></form>",
    )]);
    let node = type_query(&mut reader);
    finger(&mut reader, "fill-line");
    finger(&mut reader, "kb.r1c0");
    finger(&mut reader, "kb.enter");
    reader.wait();
    assert_eq!(reader.asked, [HOME]);
    assert!(reader.runner.app().filling.is_none());
    let page = reader.runner.app_mut().scripted.as_mut().unwrap();
    assert_eq!(page.control(node).unwrap().value, "e ink\na");
}

#[test]
fn the_reader_can_have_plain_text_instead_and_go_back() {
    let mut reader = painted(&[(HOME, "<h1>Hello</h1>")]);
    reader.act("native-reader");
    assert!(!reader.runner.app().on_glass());
    reader.act("page-view");
    glass(&reader);
}

#[test]
fn a_page_that_takes_too_long_to_paint_is_shown_as_text_and_not_tried_again() {
    let mut reader = painted(&[(
        HOME,
        "<style>body { height: 700px; background: linear-gradient(#ccc, #fff) }</style>\
         <h1>Hello</h1><button onclick='document.body.append(\"again \")'>More</button>",
    )]);
    let node = target(&reader, TargetKind::Press).node;
    let app = reader.runner.app_mut();
    app.glass.as_mut().unwrap().patience = std::time::Duration::ZERO;
    reader.act(&format!("glass-{node}"));
    let app = reader.runner.app();
    assert!(app.glass.is_none() && !app.on_glass());
    assert!(app.scripted.as_ref().unwrap().too_heavy);
    assert!(reader.text().contains("Hello"), "{}", reader.text());
    // Opened anew it has another chance, as it may have been changed since.
    reader.open(HOME);
    glass(&reader);
}

#[test]
fn a_sheet_whose_address_does_not_say_so_is_used_all_the_same() {
    let reader = painted(&[
        (
            HOME,
            "<!doctype html><link rel=stylesheet href='/load.php?only=styles'><h1>Hello</h1>",
        ),
        (
            "https://example.com/load.php?only=styles",
            "body { background: rgb(10, 20, 30) }",
        ),
    ]);
    assert_eq!(glass(&reader).scene().ground.0, [10, 20, 30, 255]);
}

#[test]
fn a_page_made_for_a_wide_window_is_shown_whole_and_not_cut_at_the_side() {
    let page = "<!doctype html><div style='width:900px;text-align:right'><a href=/a>Last</a></div>";
    let mut reader = painted(&[(HOME, page), ("https://example.com/a", "<h1>Arrived</h1>")]);
    let wide = glass(&reader).scene().size[0];
    assert!(wide > 900.0, "{wide}");
    // What is at its right edge is on the glass, where it can be tapped.
    tap(&mut reader, TargetKind::Link);
    assert!(reader.text().contains("Arrived"));
    let phone = "<!doctype html><meta name=viewport content='width=device-width'><p>Narrow</p>";
    let reader = painted(&[(HOME, phone)]);
    let narrow = glass(&reader).scene().size[0];
    assert!((narrow - 536.0).abs() < 1.0, "{narrow}");
}

#[test]
fn styles_and_scripts_are_asked_for_before_pictures() {
    let reader = painted(&[
        (
            HOME,
            "<!doctype html><img src=/1.png><img src=/2.png><img src=/3.png><img src=/4.png>\
             <link rel=stylesheet href=/s.css><script src=/a.js></script><h1>Hello</h1>",
        ),
        ("https://example.com/s.css", "h1 { color: red }"),
        ("https://example.com/a.js", "1"),
    ]);
    let at = |name: &str| {
        let found = reader.asked.iter().position(|url| url.ends_with(name));
        found.unwrap_or_else(|| panic!("{name} was never asked for"))
    };
    assert!(at("s.css") < at("4.png"), "{:?}", reader.asked);
    assert!(at("a.js") < at("4.png"), "{:?}", reader.asked);
}

#[test]
fn a_page_that_asks_for_a_wide_window_but_fits_without_one_keeps_its_text_large() {
    let page = "<!doctype html><meta name=viewport content='width=1120'><p>It wraps</p>";
    let reader = painted(&[(HOME, page)]);
    let width = glass(&reader).scene().size[0];
    assert!((width - 536.0).abs() < 1.0, "{width}");
}

#[test]
fn a_long_article_keeps_its_text_large_though_one_map_in_it_is_too_wide() {
    let page = format!(
        "<!doctype html><meta name=viewport content='width=1120'><title>P</title>{0}
        <figure><img src=/map.svg width=700 height=433></figure>{0}",
        "<p>Some words</p>".repeat(60)
    );
    let reader = painted(&[(HOME, &page)]);
    let width = glass(&reader).scene().size[0];
    assert!((width - 536.0).abs() < 11.0, "{width}");
}

#[test]
fn a_page_at_rest_still_has_the_picture_that_it_is_drawn_with() {
    // Its scripts change it, so that its text is made anew once it is quiet.
    let page = "<!doctype html><title>P</title><p id=p>Before</p>
        <script>document.getElementById('p').textContent = 'After'</script>";
    let mut reader = painted(&[(HOME, page)]);
    for _ in 0..3 {
        assert!(glass(&reader).scene().size[1] > 0.0);
        assert!(reader.text().contains("After"));
        assert!(reader.pictures.contains(&page_mode::HANDLE), "it is white");
        reader.wait();
    }
}

#[test]
fn a_page_that_gets_wide_and_long_while_it_is_read_stays_where_it_was() {
    let page = format!(
        "<!doctype html><meta name=viewport content='width=1120'><title>P</title>
        <style>body {{ margin: 0 }} p {{ height: 200px; margin: 0 }}</style>{}
        <script async src=/late.js></script>",
        "<p>Some words</p>".repeat(30)
    );
    let late = "https://example.com/late.js";
    let grows = "document.body.insertAdjacentHTML('beforeend',
        '<div style=\"width: 3000px\">' + '<p>More</p>'.repeat(300))";
    let mut reader = Reader::new(&[(HOME, &page), (late, grows)]);
    reader.runner.app_mut().plain = false;
    reader.late = Some(late);
    reader.open(HOME);
    reader.wait();
    reader.act("next-page");
    let (top, high) = (glass(&reader).top(), glass(&reader).scene().size[1]);
    assert!(top > 100.0, "{top}");
    reader.send_late();
    let glass = glass(&reader);
    assert!(glass.scene().size[1] > high * 5.0, "it has not grown");
    assert!(glass.scene().size[0] > 1000.0, "it is not wide");
    let now = glass.top();
    assert!((now - top).abs() < 200.0, "{now} after {top}");
}

#[test]
fn a_page_that_has_lost_its_scripts_still_gets_the_pictures_further_down() {
    // Its scripts are off by the time that somebody reads on, as they are for
    // an article that leaves them no memory.
    let page = "<!doctype html><title>P</title><p>Some words</p>
        <div style='height:9000px'></div><img loading=lazy src=/far.svg width=50 height=50>
        <script>setTimeout(() => { for (var all = [];;) all.push(new Array(9).fill({})) })</script>";
    let far = "https://example.com/far.svg";
    let drawing = "<svg xmlns='http://www.w3.org/2000/svg' width='50' height='50'>\
         <path d='M0 0h50v50z'/></svg>";
    let mut reader = painted(&[(HOME, page), (far, drawing)]);
    let asked = |reader: &Reader| reader.asked.iter().any(|url| url == far);
    assert!(!asked(&reader));
    let mut top = -1.0;
    while glass(&reader).top() > top {
        top = glass(&reader).top();
        reader.act("next-page");
    }
    reader.wait();
    assert!(asked(&reader), "{:?}", reader.asked);
    assert!(!glass(&reader).scene().items.iter().all(|item| {
        !matches!(
            item,
            kobo_paint::scene::Item::Drawing { .. } | kobo_paint::scene::Item::Image { .. }
        )
    }));
}

const KEPT: &str = "<!doctype html><title>Kept</title><link rel=stylesheet href=/s.css>\
                    <body style='display:flex'><h1>Hello</h1>";

/// Reads a page with a sheet, and opens it again without a network once
/// something may have happened to what was kept.
fn reopened_offline(meanwhile: impl FnOnce(&mut tests::Store)) -> Reader {
    let sheet = "body { background: rgb(10, 20, 30) }";
    let mut reader = Reader::with_shelf(&[(HOME, KEPT), ("https://example.com/s.css", sheet)]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    assert_eq!(glass(&reader).scene().ground.0, [10, 20, 30, 255]);
    assert!(!reader.text().contains("Saved copy"));
    meanwhile(reader.store.as_mut().unwrap());
    reader.offline = true;
    reader.open(HOME);
    reader
}

#[test]
fn a_kept_page_is_painted_with_its_own_sheet_when_there_is_no_network() {
    let reader = reopened_offline(|_| {});
    assert_eq!(glass(&reader).scene().ground.0, [10, 20, 30, 255]);
    let text = reader.text();
    assert_eq!(text.matches("Saved copy from today").count(), 1, "{text}");
    assert!(text.find("Saved copy") < text.find("Hello"), "{text}");
}

#[test]
fn a_kept_page_whose_sheet_is_gone_is_shown_as_text() {
    let reader = reopened_offline(|store| {
        let before = store.shelf.len();
        store
            .shelf
            .retain(|_, bytes| bytes.starts_with(b"<!doctype"));
        assert_eq!((before, store.shelf.len()), (2, 1));
    });
    let app = reader.runner.app();
    assert!(!app.on_glass());
    assert_eq!(app.view, View::Page);
    assert!(reader.text().contains("Hello"));
    assert!(app.loaded.as_ref().unwrap().note.is_some());
}

#[test]
fn a_bar_that_sticks_to_the_lower_edge_can_be_tapped_there_on_the_first_screen() {
    let page = "<!doctype html><body style='margin:0'><main><p style='height:3000px'>Words</p>\
                <a href=/next style='position:sticky;bottom:0;display:block;height:40px'>Next</a>\
                </main>";
    let mut reader = painted(&[(HOME, page)]);
    let link = target(&reader, TargetKind::Link);
    assert!(link.rect.at[1] > 2900.0, "its own place is at the end");
    let action = glass::target_action(link.node);
    assert!(glass(&reader).target(action).is_some());
    reader.act("next-page");
    assert!(glass(&reader).target(action).is_none());
}

#[test]
fn the_glass_follows_a_page_that_scrolls_itself_and_changes_nothing_else() {
    let words = "<p>Some words to read</p>".repeat(200);
    let page = format!(
        "<button onclick='window.scrollTo(0, 3000)'>Down</button>{words}\
         <script>let heard = 0; addEventListener('scroll', () => heard++)</script>"
    );
    let mut reader = painted(&[(HOME, &page)]);
    assert!(glass(&reader).top() < 1.0);
    tap(&mut reader, TargetKind::Press);
    let top = glass(&reader).top();
    assert!(top > 2000.0 && top <= 3000.5, "{top}");
    // The owner can turn on from there and back again.
    reader.act("next-page");
    assert!(glass(&reader).top() > top);
    reader.act("previous-page");
    assert!((glass(&reader).top() - top).abs() < 1.0);
}

#[test]
fn pictures_of_the_next_screen_are_fetched_before_it_is_turned_to() {
    let page = "<p>Read this first</p>\
        <div style='height: 1000px'></div><img src=/next.png loading=lazy width=50 height=50>\
        <div style='height: 9000px'></div><img src=/far.png loading=lazy width=50 height=50>";
    let reader = painted(&[(HOME, page)]);
    let asked = |name: &str| {
        let of_that_name = reader.asked.iter().filter(|url| url.ends_with(name));
        of_that_name.count()
    };
    // Once: the text of the page is not on the screen and needs none.
    assert_eq!(asked("/next.png"), 1, "{:?}", reader.asked);
    assert_eq!(asked("/far.png"), 0, "{:?}", reader.asked);
}

#[test]
fn the_text_of_a_painted_page_fetches_its_pictures_when_it_is_turned_to() {
    let page = "<p>Read this first</p><img src=/one.png width=50 height=50>";
    let mut reader = painted(&[(HOME, page)]);
    let before = reader.asked.len();
    reader.act("native-reader");
    assert_eq!(&reader.asked[before..], ["https://example.com/one.png"]);
}

/// A page as long as a book, with its last words after everything else.
fn long_page() -> String {
    let words = "<p>Some words to read on the way</p>".repeat(3000);
    format!("{words}<p>The very end</p>")
}

#[test]
fn a_long_page_can_be_read_before_all_of_it_has_been() {
    let mut reader = Reader::new(&[(HOME, &long_page())]);
    reader.runner.app_mut().plain = false;
    reader.runner.app_mut().retry = Some(Url::parse(HOME).unwrap());
    let commands = reader.runner.action(action_id("retry"));
    let rest = reader.serve_until(commands, |app| app.glass.is_some());
    assert!(reader.text().contains("Some words"));
    assert!(!reader.text().contains("The very end"));
    reader.act("browser-more");
    reader.act("export-reader");
    let transfer = reader.runner.app().downloads.transfer.as_ref().unwrap();
    assert!(
        matches!(&transfer.phase, downloads::Phase::Failed(why) if why.contains("still loading"))
    );
    reader.act("download-done");
    let screens = glass(&reader).screens();
    reader.serve(rest);
    assert!(reader.text().contains("The very end"));
    assert!(glass(&reader).screens() > screens);
}

#[test]
fn a_reader_at_the_end_of_what_is_there_is_taken_on_when_more_has_come() {
    let mut reader = Reader::new(&[(HOME, &long_page())]);
    reader.runner.app_mut().plain = false;
    reader.runner.app_mut().retry = Some(Url::parse(HOME).unwrap());
    let commands = reader.runner.action(action_id("retry"));
    let mut rest = reader.serve_until(commands, |app| app.glass.is_some());
    let mut last = -1.0;
    while glass(&reader).top() > last {
        last = glass(&reader).top();
        rest.extend(reader.runner.action(action_id("next-page")));
    }
    reader.serve(rest);
    assert!(glass(&reader).top() > last);
}

#[test]
fn a_reader_who_turns_back_while_the_rest_is_read_stays_where_they_went() {
    let mut reader = Reader::new(&[(HOME, &long_page())]);
    reader.runner.app_mut().plain = false;
    reader.runner.app_mut().retry = Some(Url::parse(HOME).unwrap());
    let commands = reader.runner.action(action_id("retry"));
    let mut rest = reader.serve_until(commands, |app| app.glass.is_some());
    assert!(
        glass(&reader).screens() > 1,
        "there is a screen to turn back from"
    );
    let mut last = -1.0;
    while glass(&reader).top() > last {
        last = glass(&reader).top();
        rest.extend(reader.runner.action(action_id("next-page")));
    }
    rest.extend(reader.runner.action(action_id("previous-page")));
    let there = glass(&reader).top();
    assert!(there < last);
    reader.serve(rest);
    assert!((glass(&reader).top() - there).abs() < 1.0);
}

#[test]
fn a_page_whose_layout_is_broken_off_by_its_owner_is_still_shown_whole() {
    for times in [1, 2, 5, 40] {
        scripted::tests::BREAKS_OFF.set(times);
        let reader = painted(&[(HOME, &long_page())]);
        assert_eq!(scripted::tests::BREAKS_OFF.get(), 0, "{times}");
        assert!(reader.text().contains("The very end"), "{times}");
        assert!(glass(&reader).screens() > 10, "{times}");
    }
}

#[test]
fn a_picture_that_comes_after_the_page_has_settled_is_shown_without_a_tap() {
    let page = "<!doctype html><p>Read this first</p><img src=/late.svg width=50 height=50>";
    let mut reader = Reader::new(&[
        (HOME, page),
        (
            "https://example.com/late.svg",
            "<svg xmlns='http://www.w3.org/2000/svg' width='50' height='50'>\
             <path d='M0 0h50v50z'/></svg>",
        ),
    ]);
    reader.late = Some("https://example.com/late.svg");
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    let drawn = |reader: &Reader| {
        use kobo_paint::scene::Item;
        let items = &glass(reader).scene().items;
        let is_one = |item: &&Item| matches!(item, Item::Drawing { .. } | Item::Image { .. });
        items.iter().filter(is_one).count()
    };
    assert_eq!(drawn(&reader), 0);
    reader.send_late();
    assert_eq!(drawn(&reader), 1);
}

#[test]
fn a_picture_is_shown_while_the_page_still_works_on_other_things() {
    let page = "<!doctype html><img src=/late.svg width=50 height=50>
        <p>One line</p><p>and another</p><p>and another</p><p>and another</p><p>and another</p>
        <script>fetch('/never').then(() => 0);</script>";
    let drawing = "<svg xmlns='http://www.w3.org/2000/svg' width='50' height='50'>\
         <path d='M0 0h50v50z'/></svg>";
    let mut reader = Reader::new(&[(HOME, page), ("https://example.com/late.svg", drawing)]);
    reader.runner.app_mut().plain = false;
    reader.late = Some("https://example.com/late.svg");
    reader.never = Some("https://example.com/never");
    reader.open(HOME);
    let drawn = |reader: &Reader| {
        use kobo_paint::scene::Item;
        let items = &glass(reader).scene().items;
        items
            .iter()
            .any(|item| matches!(item, Item::Drawing { .. } | Item::Image { .. }))
    };
    assert!(!drawn(&reader));
    reader.send_late();
    assert!(drawn(&reader), "the picture waits for the scripts");
    let page = reader.runner.app_mut().scripted.as_mut();
    assert!(!page.expect("a page with scripts").is_at_rest());
}

/// A page that is shown and then works on something for a long time.
const BUSY: &str = "<a href=/next>Go on</a>
    <p>One line</p><p>and another</p><p>and another</p><p>and another</p><p>and another</p>
    <script>
      let rounds = 0;
      setTimeout(() => {
        const until = performance.now() + 20000;
        while (performance.now() < until) rounds++;
      }, 1);
    </script>";

/// The page above in the middle of its work.
fn busy() -> Reader {
    let next = "https://example.com/next";
    let busy = "https://example.com/busy";
    let mut reader = painted(&[
        (HOME, "<p>Home</p>"),
        (next, "<h1>The next page</h1>"),
        (busy, BUSY),
    ]);
    reader.interrupts = true;
    reader.open(busy);
    // It is shown, and then its timer is due.
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let page = reader.runner.app_mut().scripted.as_mut();
        if page.expect("a page with scripts").is_at_it() {
            return reader;
        }
        reader.wait();
    }
    panic!("the script was never put aside: {}", reader.text());
}

#[test]
fn a_link_can_be_followed_while_a_script_is_half_done() {
    let mut reader = busy();
    reader.interrupts = false;
    let start = std::time::Instant::now();
    tap(&mut reader, TargetKind::Link);
    assert!(reader.text().contains("The next page"), "{}", reader.text());
    assert!(start.elapsed().as_secs() < 15, "the script went first");
}

#[test]
fn whoever_goes_back_or_reads_on_does_not_wait_for_a_script() {
    let mut reader = busy();
    let start = std::time::Instant::now();
    reader.act("next-page");
    reader.interrupts = false;
    reader.act("back");
    assert!(reader.text().contains("Home"), "{}", reader.text());
    assert!(start.elapsed().as_secs() < 15, "the script went first");
}

#[test]
fn a_link_still_leads_somewhere_when_the_scripts_of_its_page_are_off() {
    let next = "https://example.com/next";
    let mut reader = painted(&[
        (
            HOME,
            "<a href=/next>Go on</a>
             <script>const all = []; for (;;) all.push(new Array(1000).fill(all));</script>",
        ),
        (next, "<h1>The next page</h1>"),
    ]);
    tap(&mut reader, TargetKind::Link);
    assert!(reader.text().contains("The next page"), "{}", reader.text());
}

#[test]
fn a_page_hears_whether_the_panel_shows_colours() {
    let says = |colour: bool| {
        let mut reader = Reader::new(&[(
            HOME,
            "<p id=p></p><script>
               p.textContent = matchMedia('(monochrome)').matches ? 'Greys' : 'Colours';
             </script>",
        )]);
        let app = reader.runner.app_mut();
        app.plain = false;
        app.pictures.set_colour(colour);
        reader.open(HOME);
        reader.text()
    };
    assert!(says(false).contains("Greys"));
    assert!(says(true).contains("Colours"));
}

/// Three pages, each of which gets its name and words from its scripts.
fn three_written_by_scripts() -> Reader {
    let page = |name: &str, next: &str| {
        format!(
            "<!doctype html><title>Loading</title><div id=root></div><script>\
             document.title = '{name}';\
             root.innerHTML = '<h1>{name}</h1><a href=\"{next}\">On</a>';</script>"
        )
    };
    let first = page("First", "/2");
    let second = page("Second", "/3");
    let third = page("Third", "/book.epub");
    let mut reader = Reader::with_shelf(&[
        (HOME, &first),
        ("https://example.com/2", &second),
        ("https://example.com/3", &third),
    ]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    reader
}

#[test]
fn history_has_every_painted_page_once_under_the_name_its_scripts_gave_it() {
    let mut reader = three_written_by_scripts();
    tap(&mut reader, TargetKind::Link);
    tap(&mut reader, TargetKind::Link);
    let names: Vec<String> = {
        let recent = &reader.runner.app().library.recent;
        recent.iter().map(|place| place.title.clone()).collect()
    };
    assert_eq!(names[..3], ["Third", "Second", "First"], "{names:?}");
    // The oldest of the three is opened from the list, and Back leads to
    // where the list was opened from.
    reader.act("recent");
    reader.act("place-2");
    assert!(reader.text().contains("First"), "{}", reader.text());
    glass(&reader);
    reader.act("back");
    assert!(reader.text().contains("Third"), "{}", reader.text());
    glass(&reader);
}

#[test]
fn a_painted_page_can_be_bookmarked_and_opened_again_after_a_restart() {
    let mut reader = three_written_by_scripts();
    tap(&mut reader, TargetKind::Link);
    reader.act("add-favourite");
    let mut again = Reader::with_shelf(&[]);
    again.store = reader.store.take();
    again.runner = kobo_sdk::AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS);
    let started = again.runner.start();
    again.serve(started);
    let marked = &again.runner.app().library.bookmarks;
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].title, "Second");
    assert_eq!(marked[0].url.to_string(), "https://example.com/2");
}

#[test]
fn a_book_linked_from_a_painted_page_is_kept_and_the_page_is_still_there() {
    let mut reader = three_written_by_scripts();
    tap(&mut reader, TargetKind::Link);
    tap(&mut reader, TargetKind::Link);
    tap(&mut reader, TargetKind::Link);
    let app = reader.runner.app();
    // Nobody is asked whether they meant it: the page stays, and a line over
    // its bar says what is coming.
    assert!(!app.downloads.visible);
    assert!(reader.asked.iter().any(|url| url.contains("book.epub")));
    // There is no such book here, which the line says.
    assert!(matches!(
        app.downloads.note(),
        Some(downloads::Note::Refused(_))
    ));
    assert!(reader.text().contains("Third"), "{}", reader.text());
    reader.act("back");
    assert_eq!(reader.runner.app().downloads.note(), None);
    assert!(!reader.runner.app().downloads.visible);
    assert!(reader.text().contains("Third"), "{}", reader.text());
    glass(&reader);
}

#[test]
fn a_button_within_a_card_is_what_a_finger_on_it_presses() {
    let mut reader = painted(&[(
        HOME,
        "<style>a{display:block;padding:40px}</style>
         <a href=/story>A story <button id=save>Save</button></a>
         <script>save.onclick = e => e.preventDefault()</script>",
    )]);
    let app = reader.runner.app_mut();
    let save = app.scripted.as_mut().and_then(|p| p.by_id("save"));
    let save = save.expect("a button");
    let glass = app.glass.as_ref().expect("a painted page");
    assert_eq!(glass.finger_on(save), Some(save));
}

/// Two pages, of which the first has something that can be opened.
const TWO: [(&str, &str); 2] = [
    (
        "https://example.com/",
        "<body><button onclick=\"a.textContent = 'Opened'\">More</button>
        <p id=a>Closed</p><a href=/two>To the second</a>",
    ),
    (
        "https://example.com/two",
        "<body><p>The second</p><script></script>",
    ),
];
fn to_the_second(reader: &mut Reader) {
    tap(reader, TargetKind::Press);
    assert!(reader.text().contains("Opened"), "{}", reader.text());
    tap(reader, TargetKind::Link);
    assert!(reader.text().contains("The second"), "{}", reader.text());
    reader.asked.clear();
}

#[test]
fn back_and_forward_have_the_last_page_as_it_was_and_ask_for_nothing() {
    let mut reader = painted(&TWO);
    to_the_second(&mut reader);
    for _ in 0..2 {
        reader.act("back");
        assert!(reader.text().contains("Opened"), "{}", reader.text());
        assert!(reader.runner.app().on_glass());
        reader.act("forward");
        assert!(reader.text().contains("The second"), "{}", reader.text());
        assert!(reader.runner.app().on_glass());
    }
    assert!(reader.asked.is_empty(), "{:?}", reader.asked);
    // It is no picture of a page: it still does what it did.
    reader.act("back");
    tap(&mut reader, TargetKind::Link);
    assert_eq!(reader.asked, ["https://example.com/two"]);
}

/// News sites list stories under an address of their own, whose page sends the
/// reader on to the newspaper.
fn news(leads_on: &'static str) -> Reader {
    painted(&[
        (HOME, "<body><p>Headlines</p><a href=/read>A story</a>"),
        ("https://example.com/read", leads_on),
        ("https://example.org/story", "<body><p>The story</p>"),
    ])
}
const LEADS_ON: [&str; 3] = [
    "<body><script>location.replace('https://example.org/story')</script>",
    "<body><script>location.href = 'https://example.org/story'</script>",
    "<body><p>Opening</p><script>onload = () => setTimeout(() => {
       location.href = 'https://example.org/story' }, 50)</script>",
];

#[test]
fn back_from_a_story_goes_past_the_page_that_led_to_it() {
    for leads_on in LEADS_ON {
        let mut reader = news(leads_on);
        tap(&mut reader, TargetKind::Link);
        assert!(reader.text().contains("The story"), "{}", reader.text());
        reader.asked.clear();
        reader.act("back");
        assert!(reader.text().contains("Headlines"), "{}", reader.text());
        // The list is as it was left, and nothing was loaded for it.
        assert!(reader.asked.is_empty(), "{:?}", reader.asked);
        reader.act("forward");
        assert!(reader.text().contains("The story"), "{}", reader.text());
    }
}

#[test]
fn back_while_a_story_is_on_its_way_returns_to_the_list() {
    let mut reader = news(LEADS_ON[0]);
    reader.late = Some("https://example.org/story");
    tap(&mut reader, TargetKind::Link);
    assert!(matches!(reader.runner.app().view, View::Loading(_)));
    reader.act("back");
    assert!(reader.runner.app().on_glass());
    assert!(reader.text().contains("Headlines"), "{}", reader.text());
}

/// That Back from the story goes to the list, which was never loaded again.
fn goes_back_to_the_headlines(reader: &mut Reader) {
    assert!(reader.text().contains("The story"), "{}", reader.text());
    reader.asked.clear();
    reader.act("back");
    assert!(reader.text().contains("Headlines"), "{}", reader.text());
    assert!(reader.asked.is_empty(), "{:?}", reader.asked);
}

#[test]
fn a_story_that_did_not_come_the_first_time_still_takes_the_place_of_what_led_to_it() {
    let mut reader = news(LEADS_ON[0]);
    reader.late = Some("https://example.org/story");
    tap(&mut reader, TargetKind::Link);
    reader.lose_late();
    let app = reader.runner.app();
    assert!(matches!(app.view, View::Failed(..)), "{:?}", app.view);
    reader.act("retry");
    goes_back_to_the_headlines(&mut reader);
}

#[test]
fn a_story_that_was_no_page_the_first_time_still_takes_the_place_of_what_led_to_it() {
    let mut reader = news(LEADS_ON[0]);
    reader.now_has("https://example.org/story", b"\x89PNG cut short");
    tap(&mut reader, TargetKind::Link);
    let app = reader.runner.app();
    assert!(matches!(app.view, View::Unsupported(..)), "{:?}", app.view);
    reader.now_has("https://example.org/story", b"<body><p>The story</p>");
    reader.act("reload");
    goes_back_to_the_headlines(&mut reader);
}

/// A link that a script follows after a tap is a step of its own.
#[test]
fn back_returns_to_a_page_whose_button_led_on() {
    let mut reader = painted(&[
        (
            HOME,
            "<body><p>Choose</p><button onclick=\"location.href = '/two'\">Go</button>",
        ),
        TWO[1],
    ]);
    tap(&mut reader, TargetKind::Press);
    assert!(reader.text().contains("The second"), "{}", reader.text());
    reader.act("back");
    assert!(reader.text().contains("Choose"), "{}", reader.text());
}

#[test]
fn a_page_is_loaded_again_where_there_was_no_memory_to_keep_it() {
    room::LEFT.set(Some(100 << 20));
    let mut reader = painted(&TWO);
    to_the_second(&mut reader);
    reader.act("back");
    assert_eq!(reader.asked, ["https://example.com/"]);
    assert!(reader.text().contains("Closed"), "{}", reader.text());
}

#[test]
fn the_page_in_front_goes_on_when_the_next_one_is_stopped_on_its_way() {
    let mut reader = painted(&TWO);
    reader.late = Some("https://example.com/two");
    tap(&mut reader, TargetKind::Link);
    assert!(matches!(reader.runner.app().view, View::Loading(_)));
    reader.act("cancel-load");
    assert!(reader.runner.app().on_glass());
    tap(&mut reader, TargetKind::Press);
    assert!(reader.text().contains("Opened"), "{}", reader.text());
}

#[test]
fn the_text_of_a_painted_page_is_made_when_it_is_wanted_and_then_says_what_the_page_says() {
    let mut reader = painted(&[(
        HOME,
        "<title>Before</title><p id=p>First<button id=b>Tap</button><script>
         b.onclick = () => { p.firstChild.data = 'Second'; document.title = 'After' };
         </script>",
    )]);
    let made = |reader: &Reader| {
        let loaded = reader.runner.app().loaded.as_ref().unwrap();
        let text = loaded.document.visible_text();
        (text, loaded.title.clone(), loaded.newer_text.is_some())
    };
    tap(&mut reader, TargetKind::Press);
    // The page is shown and has its new name, and nobody waited for the rest.
    let (text, title, waits) = made(&reader);
    assert!(text.contains("First") && waits);
    assert_eq!(title, "After");
    reader.act("browser-more");
    let (text, title, waits) = made(&reader);
    assert!(text.contains("Second") && !waits);
    assert_eq!(title, "After");
    assert!(reader.runner.app().glass.is_some());
}

#[test]
fn a_page_that_changes_keeps_the_size_it_is_shown_at() {
    let mut reader = painted(&[(
        HOME,
        "<p id=p>First<button id=b>Tap</button><script>
         b.onclick = () => p.append('more');</script>",
    )]);
    reader.act("browser-zoom");
    reader.act("zoom-more");
    reader.act("zoom-done");
    let zoom = reader.runner.app().zoom;
    assert!(zoom > 100);
    tap(&mut reader, TargetKind::Press);
    assert_eq!(reader.runner.app().zoom, zoom);
    reader.act("browser-more");
    assert_eq!(reader.runner.app().zoom, zoom);
}

#[test]
fn back_leaves_a_page_that_has_come_but_still_loads_for_the_one_before() {
    let (first, second) = (TWO[0], "https://example.com/two");
    let mut reader = painted(&[
        first,
        (second, "<script src=/late.js></script><p>The second</p>"),
        ("https://example.com/late.js", ""),
    ]);
    tap(&mut reader, TargetKind::Press);
    reader.late = Some("https://example.com/late.js");
    tap(&mut reader, TargetKind::Link);
    assert!(matches!(reader.runner.app().view, View::Loading(_)));
    assert!(reader.runner.app().scripted.is_some());
    // The menu closes first, and the page goes on.
    reader.act("browser-more");
    assert!(reader.runner.app().menu_open);
    reader.act("back");
    assert!(!reader.runner.app().menu_open);
    assert!(matches!(reader.runner.app().view, View::Loading(_)));
    reader.act("back");
    assert!(reader.runner.app().on_glass());
    assert!(reader.text().contains("Opened"), "{}", reader.text());
}

/// A page has as many CSS pixels to an inch on every reader, so that its text
/// is as large on one with fewer dots, and a little larger on a large one.
#[test]
fn text_is_as_large_on_a_reader_with_fewer_dots() {
    for profile in kobo_profile::SUPPORTED_PROFILES {
        let side = |dots: u32| i32::try_from(dots).unwrap();
        let ppi = i32::from(profile.pixels_per_inch);
        let scale = kobo_ui::TextScale::Default;
        let metrics = kobo_ui::DisplayMetrics::for_panel(
            side(profile.width),
            side(profile.height),
            ppi,
            scale,
        );
        let (width, height) = crate::glass::size(&metrics, 100).unwrap();
        let expected = match (profile.width, ppi) {
            (1072, 300) | (758, 212) => 536,
            (1264, 300) => 596,
            (1404, 227) => 742,
            other => panic!("no page has been measured for {} {other:?}", profile.id),
        };
        assert_eq!(width, expected, "{}", profile.id);
        assert!(height > width, "{}", profile.id);
        let inches = f64::from(profile.width) / f64::from(ppi);
        let to_an_inch = f64::from(width) / inches;
        assert!((118.0..152.0).contains(&to_an_inch), "{}", profile.id);
        let dots = crate::glass::dots(&metrics, 100) * f64::from(width);
        assert!(
            (dots - f64::from(profile.width)).abs() < 2.0,
            "{}",
            profile.id
        );
        // Twice as large, half as much of it.
        let (half, _) = crate::glass::size(&metrics, 200).unwrap();
        assert!(half.abs_diff(width / 2) < 2, "{}", profile.id);
    }
}

/// Nothing is left empty at the foot of a screen, and nothing is left out
/// between two of them.
#[test]
fn a_screen_is_filled_down_to_the_bar_and_the_next_begins_with_what_was_cut() {
    let page = "<!doctype html><meta name=viewport content='width=device-width'>
        <style>* { margin: 0 } div { height: 440px }</style><h1>News</h1><div></div>
        <p style='font-size: 50px; line-height: 100px'>One<br>Two<br>Three<br>Four</p>
        <div></div><div></div>
        <p style='position: fixed; bottom: 0; height: 60px'><a href=/yes>Agree</a></p>";
    let mut reader = painted(&[(HOME, page), ("https://example.com/yes", "<h1>Agreed</h1>")]);
    let metrics = kobo_ui::CLARA_BW_METRICS;
    let screen = reader.runner.app().screen(&metrics).build();
    assert!(screen.reading, "the reader draws no clock above it");
    let around = kobo_ui::Chrome::for_screen(&screen, false, None);
    let layout = screen.layout_with(&metrics, &around);
    let picture = { layout.nodes.iter() }
        .find(|n| matches!(n.kind, kobo_ui::LayoutKind::Picture(_)))
        .unwrap();
    let foot = picture.rect.y + picture.rect.height;
    let bar = metrics.height - metrics.top_bar_height();
    assert!((0..2).contains(&(bar - foot)), "{foot} {bar}");

    let ends = glass(&reader).bottom();
    let (_, tall) = crate::glass::size(&metrics, 100).unwrap();
    assert!(
        (f64::from(ends) - f64::from(tall)).abs() < 1.0,
        "{ends} {tall}"
    );
    let again = reader.runner.app_mut().glass.as_mut().unwrap();
    assert!(again.turn(true));
    assert!(again.top() < ends - 10.0, "{} {ends}", again.top());
    assert!(again.turn(false));
    // The button of a notice down there is whole and can be tapped.
    tap(&mut reader, TargetKind::Link);
    assert!(reader.text().contains("Agreed"));
}

/// A page that is made smaller to fit in the margins costs the reader more
/// for every letter than all else on the screen, so it stays as wide as the
/// panel and is only cut off where the keyboard begins.
#[test]
fn a_page_keeps_its_size_above_a_keyboard_and_every_key_is_there() {
    let page = "<!doctype html><meta name=viewport content='width=device-width'>
        <form><input name=q value=moon></form><div style='height: 3000px'>Long</div>";
    for profile in kobo_profile::SUPPORTED_PROFILES {
        let side = |dots: u32| i32::try_from(dots).unwrap();
        let metrics = kobo_ui::DisplayMetrics::for_panel(
            side(profile.width),
            side(profile.height),
            i32::from(profile.pixels_per_inch),
            kobo_ui::TextScale::Default,
        );
        for field in [false, true] {
            let said = format!("{}, in a field of the page: {field}", profile.id);
            let mut reader = Reader::on(metrics, &[(HOME, page)]);
            reader.runner.app_mut().plain = false;
            reader.open(HOME);
            if field {
                tap(&mut reader, TargetKind::Entry);
            } else {
                reader.act("edit-address");
            }
            let screen = reader.screen.clone().expect("a screen");
            let around = crate::page_mode::drawn_around(&screen);
            let layout = screen.layout_with(&metrics, &around);
            let source = { screen.nodes.iter() }.find_map(|node| match node {
                kobo_ui::Node::Picture { source: (w, h), .. } => Some((side(*w), side(*h))),
                _ => None,
            });
            let shown = { layout.nodes.iter() }
                .find(|n| matches!(n.kind, kobo_ui::LayoutKind::Picture(_)))
                .map(|n| (n.rect.width, n.rect.height));
            assert_eq!(shown, source, "{said}");
            assert!(shown.unwrap().1 > 100, "{shown:?} {said}");
            for key in ["kb.enter", "kb.space", "kb.r0c0", "kb.r2c6"] {
                let place = layout.rect_of_action(action_id(key));
                let place = place.unwrap_or_else(|| panic!("{key} {said}"));
                assert!(place.y + place.height <= metrics.height, "{key} {said}");
            }
        }
    }
}

/// A page with a button that writes a file out itself, as a page of results
/// does: it makes the file, clicks a link to it that nobody sees, and takes
/// the link away again. It does so twice, and says when it has.
const WRITES: &str = "<!doctype html><title>Report</title>\
    <button id=b>Download JSON</button><p id=p>Ready</p><script>\
    function save(name, text, type) {\
      const a = document.createElement('a');\
      a.href = URL.createObjectURL(new Blob([text], {type}));\
      a.download = name; document.body.append(a); a.click(); a.remove();\
      URL.revokeObjectURL(a.href);\
    }\
    b.onclick = () => {\
      save('results.json', '{\"score\": 0.3}', 'application/json');\
      save('again.json', '{}', 'application/json');\
      p.textContent = 'Written';\
    };</script>";

/// The kept files of a reader by the names they are shown under, in the order
/// of those names: where a file lies on the shelf follows from its address,
/// and the address of a file that a page wrote is different every time.
fn kept(reader: &Reader) -> Vec<(String, Vec<u8>)> {
    let shelf = &reader.store.as_ref().expect("a shelf").shelf;
    let files = shelf.iter().filter(|(key, _)| key.starts_with("download-"));
    let mut files: Vec<_> = files
        .map(|(key, bytes)| (downloads::download_name(key), bytes.clone()))
        .collect();
    files.sort();
    files
}

/// What stands over the bar of the screen that was shown last, with the word
/// on its button.
fn line(reader: &Reader) -> Option<(String, Option<String>)> {
    let overlay = reader.screen.as_ref()?.overlay.as_ref()?;
    overlay.nodes.iter().find_map(|node| match node {
        kobo_ui::Node::Banner { text, action, .. } => Some((
            text.clone(),
            action.as_ref().map(|action| action.label.clone()),
        )),
        _ => None,
    })
}

fn writes() -> Reader {
    let mut reader = Reader::with_shelf(&[(HOME, WRITES)]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    reader
}

#[test]
fn a_file_that_a_button_of_the_page_writes_is_kept_at_once_and_the_page_stays() {
    let mut reader = writes();
    assert!(kept(&reader).is_empty() && line(&reader).is_none());
    tap(&mut reader, TargetKind::Press);
    // One touch is one file: the second that the page sends after it is not
    // kept, and nobody is asked about either.
    assert_eq!(
        kept(&reader),
        [("results.json".to_owned(), b"{\"score\": 0.3}".to_vec())]
    );
    assert!(reader.text().contains("Written"), "{}", reader.text());
    glass(&reader);
    assert!(!reader.runner.app().downloads.visible);
    assert_eq!(
        line(&reader),
        Some(("Saved results.json".into(), Some("Open".into())))
    );
    // A touch beside the line puts it away, and does nothing else.
    reader.act("back");
    assert_eq!(line(&reader), None);
    assert!(reader.text().contains("Written"));
    glass(&reader);
    // The same file again is another file, under a name of its own.
    tap(&mut reader, TargetKind::Press);
    let names: Vec<_> = kept(&reader).into_iter().map(|file| file.0).collect();
    assert_eq!(names, ["results-2.json", "results.json"]);
}

#[test]
fn turning_a_page_after_a_file_was_kept_is_no_touch_that_another_may_come_for() {
    let words = "<p>Words of a long report.</p>".repeat(200);
    let page = WRITES.replace(
        "</script>",
        "let heard = 0; addEventListener('scroll', () => {\
        heard++; save('unasked.json', '{}', 'application/json'); });</script>",
    ) + &words;
    let mut reader = Reader::with_shelf(&[(HOME, &page)]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    tap(&mut reader, TargetKind::Press);
    assert_eq!(kept(&reader).len(), 1);
    reader.act("back");
    reader.act("next-page");
    reader.wait();
    assert_eq!(kept(&reader).len(), 1);
    assert_eq!(line(&reader), None);
}

#[test]
fn a_kept_file_opens_from_its_line_and_closing_it_leads_back_to_the_page() {
    let mut reader = writes();
    tap(&mut reader, TargetKind::Press);
    reader.act(downloads::OPEN_KEPT);
    assert!(reader.runner.app().downloads.book.is_open());
    let commands = reader.runner.action(ActionId::BACK);
    reader.serve(commands);
    assert!(!reader.runner.app().downloads.visible);
    assert_eq!(line(&reader), None);
    assert!(reader.text().contains("Written"));
    glass(&reader);
    // It is still found where the kept files are listed, the first of them.
    reader.act("browser-more");
    reader.act("navigate");
    reader.act("downloads");
    let files = &reader.runner.app().downloads.files;
    assert_eq!(files.len(), 1);
    assert_eq!(downloads::download_name(&files[0].0), "results.json");
}

#[test]
fn a_page_that_writes_a_file_out_by_itself_keeps_nothing() {
    let unasked = WRITES.replace("b.onclick = () =>", "const go = () =>")
        + "<script>go(); setTimeout(go, 50)</script>";
    let mut reader = Reader::with_shelf(&[(HOME, &unasked)]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    reader.wait();
    assert!(reader.text().contains("Written"), "{}", reader.text());
    assert!(kept(&reader).is_empty());
    assert_eq!(line(&reader), None);
}

#[test]
fn a_link_that_a_page_marks_to_be_kept_is_kept_under_the_name_the_page_gives_it() {
    let page = "<!doctype html><title>Tables</title><p>Here</p>\
                <a href=/export?id=7 download=march.csv>Get the table</a>";
    let table = "day,steps\n1,4000\n";
    let mut reader =
        Reader::with_shelf(&[(HOME, page), ("https://example.com/export?id=7", table)]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    tap(&mut reader, TargetKind::Link);
    assert_eq!(
        kept(&reader),
        [("march.csv".to_owned(), table.as_bytes().to_vec())]
    );
    assert_eq!(
        line(&reader),
        Some(("Saved march.csv".into(), Some("Open".into())))
    );
    // The page is the one the link was on, and was not left for the file.
    assert!(reader.text().contains("Here"), "{}", reader.text());
    assert_eq!(reader.runner.app().history.entries().len(), 1);
}

#[test]
fn a_file_of_a_kind_that_cannot_be_kept_says_so_in_the_line_and_keeps_nothing() {
    let page = "<!doctype html><title>Tools</title><p>Here</p>\
                <a href=/tool.bin download>Get the tool</a>";
    let mut reader = Reader::with_shelf(&[
        (HOME, page),
        ("https://example.com/tool.bin", "MZ\u{0}\u{1}"),
    ]);
    reader.runner.app_mut().plain = false;
    reader.open(HOME);
    tap(&mut reader, TargetKind::Link);
    assert!(kept(&reader).is_empty());
    assert_eq!(
        line(&reader),
        Some(("Browse cannot keep this kind of file.".into(), None))
    );
    assert!(reader.text().contains("Here"));
}
