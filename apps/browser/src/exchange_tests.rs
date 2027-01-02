//! What a page and its site exchange besides text: files, connections that
//! stay open, tokens, and a name and a password that no page asks for.

use super::scripted_tests::Reader;
use super::*;
use kobo_net::Asking;
use kobo_protocol::sockets::SOCKET_HEADER;
use kobo_sdk::{AppRunner, Offers, SocketNews};

const DESK: &str = "https://desk.example/";
const VAULT: &str = "https://vault.example/";
const TALK: &str = "https://talk.example/";
/// `ada` and `open sesame`, as they are written on the way.
const ADA: &str = "Basic YWRhOm9wZW4gc2VzYW1l";

/// How the sites here answer. `None` for one that is not of these.
pub(super) fn site(asking: &Asking<'_>, url: &str) -> Option<(u16, Vec<String>, String)> {
    let of = |name: &str| {
        let mut all = asking.headers.iter();
        let found = all.find(|h| h.0.eq_ignore_ascii_case(name));
        found.map_or("", |h| h.1)
    };
    let page = |text: &str| {
        let kind = "Content-Type: text/html".to_owned();
        Some((200, vec![kind], text.to_owned()))
    };
    match (asking.verb.as_str(), url) {
        ("GET", "https://desk.example/text-file") => Some((
            200,
            vec!["Content-Type: text/plain".into()],
            "%PDF-1.7 Literal words".into(),
        )),
        ("GET", "https://desk.example/fragment") => page("Hello <b>world</b>"),
        ("GET", "https://desk.example/plain") => Some((
            200,
            vec!["Content-Type: text/plain".into()],
            "<html><p id=sample>Literal words</p>".into(),
        )),
        ("GET", "https://desk.example/download") => Some((
            200,
            vec![
                "Content-Type: text/html".into(),
                "Content-Disposition: attachment".into(),
            ],
            "<p>Download words</p>".into(),
        )),
        ("GET", "https://desk.example/account") => Some((
            200,
            vec![
                "Content-Type: text/html".into(),
                "Set-Cookie: sid=7; HttpOnly; Secure".into(),
            ],
            "<title>Account</title><p>Here</p><a id=get href=/export download>Get</a>".into(),
        )),
        // Only for whoever is signed in. Anybody else is asked to do that.
        ("GET", "https://desk.example/export") if of("cookie").contains("sid=7") => Some((
            200,
            vec![
                "Content-Type: text/csv".into(),
                "Content-Disposition: attachment; filename=\"june;final.csv\"".into(),
            ],
            "day,spent\n1,40\n".into(),
        )),
        ("GET", "https://desk.example/export") => page("<p>Sign in first"),
        ("GET", "https://desk.example/sheet") => Some((
            200,
            vec![
                "Content-Type: text/csv".into(),
                "Content-Disposition: attachment; filename=sheet.csv".into(),
            ],
            "a,b\n1,2\n".into(),
        )),
        ("GET", "https://desk.example/leaves") => page(
            "<title>Leaves</title><p id=p>Here</p><button id=more>More</button>
            <button id=go>Get</button><script>let n = 0;
            more.onclick = () => { p.textContent = 'Pressed ' + ++n; };
            go.onclick = () => { location.href = '/sheet'; };</script>",
        ),
        ("GET", "https://desk.example/leaves-by-itself") => page(
            "<title>Leaves</title><p id=p>Here</p><button id=more>More</button><script>
            more.onclick = () => { p.textContent = 'Pressed'; };
            setTimeout(() => { location.href = '/sheet'; }, 3000);</script>",
        ),
        ("GET", "https://desk.example/made") => page(
            "<title>Made</title><p id=p>Here</p><a id=get>Get</a><script>
            get.href = URL.createObjectURL(new Blob(['{\"a\": 1}'], {type: 'application/json'}));
            </script>",
        ),
        ("GET", DESK) => page(
            "<title>Desk</title><form method=post action=/take enctype=multipart/form-data>
            <input type=file name=work id=work accept=.epub>
            <input type=file name=more id=more multiple>
            <input type=file name=face id=face accept='image/*'>
            <button id=go>Send</button></form>",
        ),
        ("POST", "https://desk.example/take") => {
            let whole = asking.body.contains("filename=\"tides.epub\"")
                && asking.body.contains("Content-Type: application/epub+zip")
                && asking.body.contains("PK\u{fffd}\u{fffd}tide");
            page(if whole { "<p>Taken" } else { "<p>Not whole" })
        }
        ("GET", "https://desk.example/raw") => page(
            "<title>Raw</title><p id=p>Words</p><script>
            fetch('/bytes', { method: 'PUT', body: new Uint8Array([0, 200, 65]) })
                .then(r => r.text()).then(t => p.textContent = t)</script>",
        ),
        // A script that is to be asked for each time, and is always the same.
        ("GET", "https://asks.example/asked.js") if of("if-none-match") == "\"a1\"" => {
            Some((304, vec!["ETag: \"a1\"".into()], String::new()))
        }
        ("GET", "https://asks.example/asked.js") => {
            let all = [
                "ETag: \"a1\"",
                "Cache-Control: no-cache",
                "Content-Type: text/javascript",
            ];
            let all = all.map(String::from).to_vec();
            let is_known = of("cookie").contains("been=1");
            let text = if is_known { "sent twice" } else { "asked" };
            Some((200, all, format!("a.append(' {text}')")))
        }
        ("GET", url) if url.starts_with("https://asks.example/") => {
            let text = "<title>Asks</title><p id=a>Page</p><script src=/asked.js></script>";
            let been = "Set-Cookie: been=1; Max-Age=9999; Secure".to_owned();
            let mut all = vec!["Content-Type: text/html".to_owned()];
            all.extend((!url.ends_with("/one")).then_some(been));
            Some((200, all, text.to_owned()))
        }
        ("PUT", "https://desk.example/bytes") => page(if asking.body == "\0\u{fffd}A" {
            "All three"
        } else {
            "Something else"
        }),
        ("GET", "https://desk.example/token") => page(
            "<title>Token</title><p id=p>Words</p><script>
            fetch('/mine', { headers: { Authorization: 'Bearer t.0-k' } })
                .then(r => r.text()).then(t => p.textContent = t)</script>",
        ),
        ("GET", "https://desk.example/mine") if of("x-signed-in") == "Bearer t.0-k" => {
            Some((302, vec!["Location: /yours".into()], String::new()))
        }
        ("GET", "https://desk.example/yours") if of("x-signed-in") == "Bearer t.0-k" => {
            let away = "Location: https://vault.example/open".into();
            Some((302, vec![away], String::new()))
        }
        ("GET", "https://vault.example/open") => {
            let any = "Access-Control-Allow-Origin: *".into();
            let known = of("x-signed-in").is_empty();
            let text = if known {
                "Not known here"
            } else {
                "Told a token"
            };
            Some((200, vec![any], text.into()))
        }
        ("GET", VAULT) if of("x-signed-in") == ADA => page(
            "<title>Vault</title><p id=p>Gold</p><script>
            fetch('/list').then(r => r.text()).then(t => p.append(t))</script>",
        ),
        ("GET", "https://vault.example/list") if of("x-signed-in") == ADA => page(" and silver"),
        ("GET", VAULT | "https://vault.example/list") => {
            let asks = "WWW-Authenticate: Negotiate, Basic realm=\"Gold, all of it\"".to_owned();
            let kind = "Content-Type: text/html".to_owned();
            Some((401, vec![asks, kind], "<p>Nobody gets in".into()))
        }
        ("GET", TALK) => page(
            "<title>Talk</title><p id=p>Words</p><script>
            const s = new WebSocket('wss://talk.example/room', ['one', 'two']);
            s.onopen = () => { p.textContent = 'open ' + s.protocol; s.send('hello'); };
            s.onmessage = e => { p.textContent += ', ' + e.data; };
            s.onclose = e => { p.textContent += ', over ' + e.code + e.wasClean; };
            </script>",
        ),
        ("GET", "https://talk.example/again") => page(
            "<title>Again</title><p id=p>0</p><script>
            const go = () => { const s = new WebSocket('wss://talk.example/room');
                s.onclose = () => { p.textContent = +p.textContent + 1;
                    if (p.textContent < 9) go(); }; };
            go()</script>",
        ),
        ("GET", "https://talk.example/home") => page(
            "<title>Home</title><p id=p>Words</p><script>
            const s = new WebSocket('wss://192.168.1.1/');
            s.onclose = e => { p.textContent = 'Closed ' + e.code; }</script>",
        ),
        _ => None,
    }
}

/// A reader in front of these sites, whose Cobalt can send all of it.
fn reader() -> Reader {
    jar::tests::ARE_ON.with(|are_on| are_on.set(true));
    let mut reader = Reader::new(&[]);
    let mut store = tests::Store::default();
    let mut keep = |name: &str, bytes: &[u8]| {
        store.shelf.insert(name.into(), bytes.to_vec());
    };
    keep("download-tides-0123456789abcdef.epub", b"PK\xff\xfetide");
    keep("download-notes-0123456789abcdef.txt", b"Notes");
    keep("page-1", b"<p>A kept page");
    reader.store = Some(store);
    reader.sites = Some(jar::tests::Log::default());
    let metrics = kobo_ui::CLARA_BW_METRICS;
    reader.runner =
        AppRunner::with_metrics(Browser::default(), metrics).offered(Offers::for_app("browser"));
    reader.runner.app_mut().kept = scripted::Kept::default();
    reader.runner.app_mut().plain = false;
    let started = reader.runner.start();
    reader.serve(started);
    reader
}
fn visit(reader: &mut Reader, url: &str) {
    reader.open(url);
    reader.wait();
}
fn node(reader: &mut Reader, id: &str) -> u32 {
    let page = reader.runner.app_mut().scripted.as_mut().expect("a page");
    page.by_id(id).expect("it is there")
}
fn tap(reader: &mut Reader, id: &str) {
    let node = node(reader, id);
    reader.act(&format!("glass-{node}"));
    reader.wait();
}
/// Everything that can be read on the screen.
fn seen(reader: &Reader) -> String {
    format!("{:?}", reader.screen.as_ref().expect("a screen"))
}

#[test]
fn a_file_from_the_shelf_goes_off_with_a_form() {
    let mut reader = reader();
    visit(&mut reader, DESK);
    tap(&mut reader, "work");
    // Only what the field takes, by its name and without what Browse keeps for
    // itself.
    let screen = seen(&reader);
    assert!(screen.contains("tides.epub"), "{screen}");
    assert!(!screen.contains("notes.txt") && !screen.contains("page-1"));
    reader.act("fill-option-0");
    assert!(reader.runner.app().filling.is_none());
    tap(&mut reader, "go");
    assert_eq!(reader.text().trim(), "Taken");
}

#[test]
fn several_files_are_ticked_and_a_field_for_pictures_says_what_it_asks_for() {
    let mut reader = reader();
    visit(&mut reader, DESK);
    tap(&mut reader, "more");
    reader.act("fill-option-0");
    reader.act("fill-option-1");
    reader.act("fill-set");
    let more = node(&mut reader, "more");
    let page = reader.runner.app_mut().scripted.as_mut().unwrap();
    assert_eq!(page.control(more).unwrap().value, "notes.txt, tides.epub");
    tap(&mut reader, "face");
    let screen = seen(&reader);
    assert!(screen.contains("No files to send") && screen.contains("image/*"));
    reader.act("fill-close");
    assert!(reader.runner.app().filling.is_none());
}

#[test]
fn a_script_sends_bytes_that_are_no_text() {
    let mut reader = reader();
    visit(&mut reader, "https://desk.example/raw");
    assert_eq!(reader.text().trim(), "All three");
}

#[test]
fn a_token_of_a_page_goes_to_its_own_site_and_not_where_that_sends_it_on() {
    let mut reader = reader();
    visit(&mut reader, "https://desk.example/token");
    assert_eq!(reader.text().trim(), "Not known here");
}

/// Types into the field in front, as from a keyboard, and presses Return.
fn say(reader: &mut Reader, words: &str) {
    reader.runner.app_mut().copied = words.to_owned();
    reader.act("fill-paste");
    reader.act("kb.enter");
}

#[test]
fn a_site_that_asks_who_is_there_is_told_and_asks_no_more() {
    let mut reader = reader();
    visit(&mut reader, VAULT);
    assert!(seen(&reader).contains("Name for vault.example"));
    say(&mut reader, "ada");
    let screen = seen(&reader);
    assert!(screen.contains("Password for vault.example"), "{screen}");
    assert!(screen.contains("Signing in as ada"));
    say(&mut reader, "wrong");
    assert!(seen(&reader).contains("did not accept"));
    // The name is there already.
    reader.act("kb.enter");
    say(&mut reader, "open sesame");
    reader.wait();
    assert_eq!(reader.text().trim(), "Gold and silver");
    visit(&mut reader, VAULT);
    assert_eq!(reader.text().trim(), "Gold and silver");
    let all = format!("{:?}", reader.runner.app().kept);
    assert!(!all.contains("ada") && !all.contains("sesame"));
}

#[test]
fn whoever_does_not_say_who_they_are_sees_what_the_site_has_for_them() {
    let mut reader = reader();
    visit(&mut reader, VAULT);
    say(&mut reader, "ada");
    reader.act("fill-close");
    reader.wait();
    assert!(reader.runner.app().filling.is_none());
    assert_eq!(reader.text().trim(), "Nobody gets in");
}

fn news(reader: &mut Reader, news: SocketNews) {
    let socket = *reader.runner.sockets().last().expect("a connection");
    let commands = reader.runner.socket_news(socket, news);
    reader.serve(commands);
    reader.wait();
}

#[test]
fn a_page_talks_over_a_connection_until_it_is_left() {
    let mut reader = reader();
    visit(&mut reader, "https://desk.example/raw");
    visit(&mut reader, TALK);
    let greeting = reader.sent.iter().find_map(|work| match work {
        Task::Post {
            url, headers, body, ..
        } if headers.iter().any(|h| h.name == SOCKET_HEADER) => Some((url.clone(), body.clone())),
        _ => None,
    });
    let (url, body) = greeting.expect("a greeting");
    assert_eq!(url, "https://talk.example/room");
    assert!(body.contains("Origin: https://talk.example\n"), "{body}");
    assert!(body.contains("Sec-WebSocket-Protocol: one, two\n"));
    let answer = b"\0Cobalt-Exchange 101 https://talk.example/room\nset-cookie: seat=4; Secure\n\n";
    news(&mut reader, SocketNews::Answered(answer.to_vec()));
    let cookies = reader.runner.app().kept.cookies().of_page(TALK);
    assert_eq!(cookies, "seat=4");
    news(
        &mut reader,
        SocketNews::Opened {
            protocol: "two".into(),
            extensions: String::new(),
        },
    );
    news(&mut reader, SocketNews::Text("good day".into()));
    assert_eq!(reader.text().trim(), "open two, good day");
    assert_eq!(reader.runner.sockets().len(), 1);

    // Whoever comes back finds that it is over.
    visit(&mut reader, "https://desk.example/raw");
    news(
        &mut reader,
        SocketNews::Closed {
            clean: true,
            code: 1005,
            reason: String::new(),
        },
    );
    assert_eq!(reader.text().trim(), "All three");
    assert!(reader.runner.sockets().is_empty());
}

#[test]
fn a_page_whose_server_has_gone_does_not_try_for_ever() {
    let mut reader = reader();
    visit(&mut reader, "https://talk.example/again");
    let mut tries = 0;
    while !reader.runner.sockets().is_empty() {
        tries += 1;
        assert!(tries < 9);
        news(
            &mut reader,
            SocketNews::Closed {
                clean: false,
                code: 1006,
                reason: String::new(),
            },
        );
    }
    assert_eq!(tries, 5);
    for _ in 0..9 {
        reader.wait();
    }
    assert_eq!(reader.text().trim(), "9");
}

#[test]
fn a_page_reaches_nobody_at_home_over_a_connection() {
    let mut reader = reader();
    visit(&mut reader, "https://talk.example/home");
    assert!(reader.runner.sockets().is_empty());
    assert_eq!(reader.text().trim(), "Closed 1006");
}

#[test]
fn declared_text_and_attachments_are_not_markup() {
    let mut r = reader();
    visit(&mut r, "https://desk.example/plain");
    assert!(matches!(r.runner.app_mut().view, View::Page));
    assert!(r.runner.app_mut().scripted.is_none());
    assert!(seen(&r).contains("Literal"));
    // What a server sends to be kept is kept as a file, and the page before
    // it stays.
    visit(&mut r, "https://desk.example/download");
    assert!(matches!(r.runner.app_mut().view, View::Page));
    assert!(r.runner.app_mut().scripted.is_none());
    assert!(seen(&r).contains("Literal"));
    assert!(!seen(&r).contains("Download words"));
    assert!(matches!(
        r.runner.app_mut().downloads.note(),
        Some(crate::downloads::Note::Saving(..) | crate::downloads::Note::Saved(_))
    ));
}

/// The names and the bytes of what was kept since the reader was opened.
fn kept(reader: &Reader) -> Vec<(String, Vec<u8>)> {
    let shelf = &reader.store.as_ref().expect("a shelf").shelf;
    let new = shelf
        .iter()
        .filter(|(key, _)| key.starts_with("download-") && !key.contains("0123456789abcdef"));
    new.map(|(key, bytes)| (crate::downloads::download_name(key), bytes.clone()))
        .collect()
}

#[test]
fn a_file_of_an_account_is_asked_for_by_whoever_is_signed_in_and_takes_its_servers_name() {
    let mut r = reader();
    visit(&mut r, "https://desk.example/account");
    tap(&mut r, "get");
    assert_eq!(
        kept(&r),
        [("june_final.csv".to_owned(), b"day,spent\n1,40\n".to_vec())]
    );
    assert!(r.text().contains("Here"), "{}", r.text());
}

#[test]
fn a_page_whose_button_leads_to_a_file_stays_and_its_buttons_still_work() {
    let mut r = reader();
    visit(&mut r, "https://desk.example/leaves");
    tap(&mut r, "go");
    let sheet = ("sheet.csv".to_owned(), b"a,b\n1,2\n".to_vec());
    assert_eq!(kept(&r), [sheet]);
    assert!(r.text().contains("Here"), "{}", r.text());
    assert_eq!(r.runner.app().history.entries().len(), 1);
    // The line is put away, and the page behind it is no picture of itself.
    r.act("back");
    tap(&mut r, "more");
    assert!(r.text().contains("Pressed 1"), "{}", r.text());
}

#[test]
fn a_page_that_leads_to_a_file_by_itself_keeps_nothing_and_goes_on() {
    let mut r = reader();
    visit(&mut r, "https://desk.example/leaves-by-itself");
    assert!(kept(&r).is_empty());
    assert_eq!(r.runner.app().downloads.note(), None);
    assert!(matches!(r.runner.app().view, View::Page));
    tap(&mut r, "more");
    assert!(r.text().contains("Pressed"), "{}", r.text());
    assert!(kept(&r).is_empty());
}

#[test]
fn a_link_to_what_the_page_has_made_is_kept_as_well_when_the_page_does_not_mark_it() {
    let mut r = reader();
    visit(&mut r, "https://desk.example/made");
    tap(&mut r, "get");
    assert_eq!(kept(&r), [("file.json".to_owned(), b"{\"a\": 1}".to_vec())]);
    assert!(r.text().contains("Here"), "{}", r.text());
}

#[test]
fn a_saved_text_response_still_has_its_original_kind() {
    let body = b"<html><p>Literal words</p>";
    let saved = [PLAIN_COPY, body].concat();
    assert_eq!(saved_body(&saved), (body.as_slice(), Kind::Plain));
    assert_eq!(saved_body(body), (body.as_slice(), Kind::Html));
}

#[test]
fn declared_text_takes_priority_over_a_file_signature() {
    let mut r = reader();
    visit(&mut r, "https://desk.example/text-file");
    assert!(!r.runner.app().downloads.visible);
    assert!(matches!(r.runner.app().view, View::Page));
    assert!(seen(&r).contains("Literal"));
}

#[test]
fn a_kept_html_fragment_still_has_its_declared_type() {
    let mut r = reader();
    let url = "https://desk.example/fragment";
    visit(&mut r, url);
    let index = r.runner.app().saved.index().unwrap();
    let entry = index.find(url).unwrap();
    let copy = &r.store.as_ref().unwrap().shelf[&entry.name];
    let (body, kind) = saved_body(copy);
    assert_eq!(body, b"Hello <b>world</b>");
    assert_eq!(fetch::sniff(body), Kind::Plain);
    assert_eq!(kind, Kind::Html);
}
