//! Browse with sites that know their readers: what goes out with cookies, what
//! stays from one start to the next, and that nothing is any different while
//! cookies are off.

use super::scripted_tests::Reader;
use super::*;
use kobo_sdk::AppRunner;

const BANK: &str = "https://bank.example/";
const PAGE: &str = "https://example.com/";

/// Does something with cookies on or off, whatever they are otherwise.
fn with_cookies<R>(on: bool, act: impl FnOnce() -> R) -> R {
    jar::tests::ARE_ON.with(|are_on| {
        let was = are_on.replace(on);
        let result = act();
        are_on.set(was);
        result
    })
}
/// A reader in front of the sites of a bank and others, on whose card this is.
pub(super) fn reader(store: tests::Store) -> Reader {
    let mut reader = Reader::new(&[]);
    reader.store = Some(store);
    reader.sites = Some(jar::tests::Log::default());
    reader.runner = AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS);
    reader.runner.app_mut().kept = scripted::Kept::default();
    let started = reader.runner.start();
    reader.serve(started);
    heard(&reader);
    reader
}
pub(super) fn heard(reader: &Reader) -> Vec<String> {
    reader.sites.as_ref().expect("sites").take()
}
/// Opens a page and ends all its waits, as its scripts lead elsewhere from one.
fn visit(reader: &mut Reader, url: &str) -> String {
    reader.open(url);
    reader.wait();
    reader.text()
}
const FILES: [(&str, &str); 3] = [
    (
        PAGE,
        "<p>Words</p><script src=/s.js></script><a href=/next>on</a>",
    ),
    (
        "https://example.com/s.js",
        "document.cookie = 'a=1; Max-Age=999';
        fetch('/post', { method: 'POST', body: 'x=1' }).then(r => r.text())
            .then(t => document.querySelector('p').append(t));
        fetch('/plain').then(() => 0);",
    ),
    ("https://example.com/post", " sent"),
];

#[test]
fn while_cookies_are_off_browse_sends_what_it_has_always_sent() {
    let get = |url: &str, max_bytes, accept: Option<&str>| Task::Fetch {
        url: url.into(),
        offset: 0,
        max_bytes,
        credential: None,
        headers: accept
            .map(|accept| Header::new("Accept", accept))
            .into_iter()
            .chain([Header::new("X-Cobalt-Final-URL", "1")])
            .collect(),
    };
    with_cookies(false, || {
        let mut reader = Reader::with_shelf(&FILES);
        reader.open(PAGE);
        assert!(reader.text().contains("Words sent"), "{}", reader.text());
        let page = get(PAGE, fetch::MAX_PAGE_BYTES, Some(fetch::ACCEPT));
        assert_eq!(reader.sent.iter().filter(|t| **t == page).count(), 1);
        for work in &reader.sent {
            let (Task::Fetch { headers, .. } | Task::Post { headers, .. }) = work else {
                panic!("another task");
            };
            assert!(!headers.iter().any(jar::tests::is_exchange), "{work:?}");
            assert!(
                !headers
                    .iter()
                    .any(|h| h.name.eq_ignore_ascii_case("cookie")),
                "{work:?}"
            );
        }
        let asked: Vec<&str> = reader.asked.iter().map(String::as_str).collect();
        for url in [
            PAGE,
            "https://example.com/s.js",
            "https://example.com/post",
            "https://example.com/plain",
        ] {
            assert_eq!(asked.iter().filter(|a| **a == url).count(), 1, "{asked:?}");
        }
        let post = reader.sent.iter().find_map(|t| match t {
            Task::Post { url, body, .. } => Some((url.as_str(), body.as_str())),
            _ => None,
        });
        assert_eq!(post, Some(("https://example.com/post", "x=1")));

        // Nor is anything asked of the storage or left there.
        reader.act("browser-more");
        reader.act("settings");
        reader.act("clear-cookies");
        assert!(!reader.runner.app().asks_to_clear);
        let _ = reader.runner.suspend();
        let store = reader.store.take().expect("a store");
        assert!(!store.keys.contains_key(jar::KEY));
    });
}
#[test]
fn on_an_older_cobalt_browse_goes_on_as_it_was() {
    let sent = |on: bool| {
        with_cookies(on, || {
            let mut reader = Reader::new(&FILES);
            reader.refuses_exchanges = true;
            reader.open(PAGE);
            assert!(reader.text().contains("Words sent"), "{}", reader.text());
            assert!(!reader.runner.app().kept.cookies().are_sent());
            let exchanges = |work: &Task| match work {
                Task::Post { headers, .. } => headers.iter().any(jar::tests::is_exchange),
                _ => false,
            };
            let all = reader.sent.len();
            reader.sent.retain(|work| !exchanges(work));
            (reader.sent, all)
        })
    };
    let (before, _) = sent(false);
    let (after, all) = sent(true);
    assert_eq!(before, after);
    // The page itself, and the question that only an older one refuses.
    assert_eq!(all, after.len() + 2);
}
#[test]
fn an_older_cobalt_is_given_no_cookie_to_keep() {
    with_cookies(true, || {
        let mut reader = Reader::with_shelf(&FILES);
        reader.refuses_exchanges = true;
        reader.open(PAGE);
        let mut cookies = reader.runner.app().kept.cookies();
        assert!(!cookies.is_empty());
        assert_eq!(cookies.of_page(PAGE), "a=1");
        drop(cookies);
        reader.act("browser-more");
        let commands = reader.runner.suspend();
        reader.serve(commands);
        let store = reader.store.take().expect("a store");
        assert!(!store.keys.contains_key(jar::KEY));
    });
}
#[test]
fn an_address_too_long_for_an_older_cobalt_is_never_handed_to_it() {
    let long: &str = Box::leak(format!("{PAGE}?{}", "x".repeat(3000)).into_boxed_str());
    let files = [(long, "<p>Long"), (PAGE, "<p>Short")];
    for (on, refuses) in [(false, false), (true, true), (true, false)] {
        with_cookies(on, || {
            // One that sends exchanges takes long addresses too, and says so.
            let offers = if on && !refuses {
                kobo_sdk::Offers::HERE
            } else {
                kobo_sdk::Offers::default()
            };
            let mut reader = scripted_tests::reader_offered(offers, &files);
            reader.refuses_exchanges = refuses;
            // Before anything is known, and after.
            for _ in 0..2 {
                reader.open(long);
                let is_there = reader.runner.app().view == View::Page;
                assert_eq!(is_there, on && !refuses);
            }
            let sent = |url: &str| reader.asked.iter().filter(|a| *a == url).count();
            if on && !refuses {
                assert_eq!((sent(PAGE), sent(long)), (1, 2));
                assert!(reader.text().contains("Long"));
            } else {
                assert!(reader.sent.iter().all(|work| match work {
                    Task::Post { url, .. } | Task::Fetch { url, .. } => url.len() <= 2048,
                    _ => true,
                }));
                let view = &reader.runner.app().view;
                assert!(
                    matches!(view, View::Failed(_, Failure::Unreachable)),
                    "{view:?}"
                );
            }
        });
    }
}
#[test]
fn whoever_signs_in_by_way_of_another_site_stays_signed_in_after_a_restart() {
    with_cookies(true, || {
        let mut reader = reader(tests::Store::default());
        assert_eq!(visit(&mut reader, BANK).trim(), "Who are you?");
        heard(&reader);
        // A page whose form leads away, a site that sends us on to another
        // one, that one, and back. The page that began it is long gone.
        let text = visit(&mut reader, "https://bank.example/enter");
        assert_eq!(text.trim(), "Hello Ann");
        assert_eq!(
            heard(&reader),
            [
                "GET https://bank.example/enter []",
                "POST https://bank.example/start []",
                "GET https://login.example/ask?for=begun []",
                "GET https://bank.example/came?code=8 [began=1]",
                "GET https://bank.example/ [began=1; sid=42]",
            ]
        );
        assert_eq!(
            reader.runner.app().loaded.as_ref().unwrap().url.to_string(),
            BANK
        );
        let commands = reader.runner.suspend();
        reader.serve(commands);
        let store = reader.store.take().expect("a store");
        assert!(store.keys.contains_key(jar::KEY));

        let mut reader = self::reader(store);
        assert_eq!(visit(&mut reader, BANK).trim(), "Hello Ann");
        // Also the one that names no end. A reader closes Browse whenever it
        // is put down, and its owner has asked to stay signed in.
        assert_eq!(
            heard(&reader),
            ["GET https://bank.example/ [began=1; sid=42]"]
        );
    });
}
/// The card can drop out for a moment, and then nothing seems to be kept.
#[test]
fn a_sign_in_while_the_card_was_away_leaves_the_others_as_they_are() {
    with_cookies(true, || {
        let mut store = tests::Store::default();
        let mut jar = kobo_page::cookies::Jar::new();
        jar.set("https://shop.example/", "b=1; Max-Age=999", false);
        let kept = jar.write().into_bytes();
        let mut reader = reader(tests::Store::default());
        store.keys.insert(jar::KEY.into(), kept);
        reader.store = Some(store);
        let text = visit(&mut reader, "https://bank.example/enter");
        assert_eq!(text.trim(), "Hello Ann");
        let commands = reader.runner.suspend();
        reader.serve(commands);
        let mut reader = self::reader(reader.store.take().expect("a store"));
        assert_eq!(visit(&mut reader, BANK).trim(), "Hello Ann");
        let mut cookies = reader.runner.app().kept.cookies();
        assert_eq!(cookies.of_page("https://shop.example/"), "b=1");
    });
}
#[test]
fn a_form_of_somebody_without_a_name_says_so() {
    with_cookies(true, || {
        let reader = reader(tests::Store::default());
        let url = Url::parse("https://bank.example/pay").unwrap();
        for (site, origin) in [
            ("", "null"),
            ("null", "null"),
            ("https://evil.example", "https://evil.example"),
        ] {
            let app = reader.runner.app();
            let mut browser = Browser {
                kept: app.kept.clone(),
                led: Some(LedBy::Site(site.into())),
                ..Browser::default()
            };
            let errand = browser
                .with_cookies(&url, Some((FORM, &Arc::new(b"a=9".to_vec()))))
                .expect("an errand");
            let task = errand.task(&mut browser.kept.cookies(), 9);
            let Some(Task::Post { body, .. }) = task else {
                panic!("no task");
            };
            let asking = kobo_net::Asking::parse(&body).expect("a frame");
            let said = asking.headers.iter().find(|h| h.0 == "Origin");
            assert_eq!(said.map(|h| h.1), Some(origin));
            browser.led = None;
        }
    });
}
/// Servers turn down what another site has started by it.
#[test]
fn a_site_hears_whether_its_visitor_came_alone_or_was_led_there_by_another() {
    with_cookies(true, || {
        let reader = reader(tests::Store::default());
        let url = Url::parse(BANK).unwrap();
        for (led, told) in [
            (Some(LedBy::Owner), "none"),
            (
                Some(LedBy::Site("https://bank.example".into())),
                "same-origin",
            ),
            (
                Some(LedBy::Site("https://evil.example".into())),
                "cross-site",
            ),
            (None, "cross-site"),
        ] {
            let mut browser = Browser {
                kept: reader.runner.app().kept.clone(),
                led,
                ..Browser::default()
            };
            let errand = browser.with_cookies(&url, None).expect("an errand");
            let task = errand.task(&mut browser.kept.cookies(), 9);
            let Some(Task::Post { body, .. }) = task else {
                panic!("no task");
            };
            let asking = kobo_net::Asking::parse(&body).expect("a frame");
            let mut said = asking.headers.iter();
            let said = said.find(|h| h.0 == "Sec-Fetch-Site");
            assert_eq!(said.map(|h| h.1), Some(told));
            browser.led = None;
        }
    });
}
#[test]
fn clearing_signs_out_at_once_and_after_a_restart() {
    with_cookies(true, || {
        let mut reader = reader(tests::Store::default());
        visit(&mut reader, "https://bank.example/enter");
        reader.act("browser-more");
        reader.act("settings");
        reader.act("clear-cookies");
        assert!(reader.runner.app().asks_to_clear);
        reader.act("keep-cookies");
        assert_eq!(reader.runner.app().view, View::Settings);
        assert!(!reader.runner.app().kept.cookies().is_empty());

        reader.act("clear-cookies");
        heard(&reader);
        reader.act("confirm-clear-cookies");
        reader.wait();
        // The page that was open is asked for again, by somebody unknown.
        assert_eq!(heard(&reader), ["GET https://bank.example/ []"]);
        assert_eq!(reader.text().trim(), "Who are you?");
        assert_eq!(reader.runner.app().view, View::Page);

        let commands = reader.runner.suspend();
        reader.serve(commands);
        let mut reader = self::reader(reader.store.take().expect("a store"));
        assert_eq!(visit(&mut reader, BANK).trim(), "Who are you?");
    });
}
#[test]
fn a_request_that_is_sent_on_to_an_advertiser_ends_there() {
    with_cookies(true, || {
        let mut reader = reader(tests::Store::default());
        let text = visit(&mut reader, "https://bank.example/news");
        assert_eq!(text.trim(), "What is new today");
        let all = heard(&reader);
        assert!(
            all.contains(&"GET https://bank.example/count []".into()),
            "{all:?}"
        );
        assert!(!all.iter().any(|l| l.contains("googletag")), "{all:?}");
    });
}
#[test]
fn a_page_that_is_sent_to_an_address_at_home_does_not_arrive() {
    with_cookies(true, || {
        let mut reader = reader(tests::Store::default());
        for name in ["home", "home6", "round", "unsafe"] {
            reader.open(&format!("https://go.example/{name}"));
            let view = &reader.runner.app().view;
            assert!(
                matches!(view, View::Failed(_, Failure::Unreachable)),
                "{view:?}"
            );
        }
        let all = heard(&reader);
        assert!(all.iter().all(|l| l.contains(" https://go.example/")));
    });
}
#[test]
fn no_page_is_asked_for_before_the_cookies_have_come_off_the_shelf() {
    with_cookies(true, || {
        let mut reader = reader(tests::Store::default());
        visit(&mut reader, "https://bank.example/enter");
        let commands = reader.runner.suspend();
        reader.serve(commands);
        let store = reader.store.take();

        let mut reader = Reader::new(&[]);
        reader.sites = Some(jar::tests::Log::default());
        reader.runner = AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS);
        reader.runner.app_mut().kept = scripted::Kept::default();
        let started = reader.runner.start();
        reader.open(BANK);
        assert!(heard(&reader).is_empty());
        assert!(matches!(reader.runner.app().view, View::Loading(_)));
        // Now they come.
        reader.store = store;
        reader.serve(started);
        assert_eq!(
            heard(&reader),
            ["GET https://bank.example/ [began=1; sid=42]"]
        );
        assert_eq!(reader.text().trim(), "Hello Ann");
    });
}
#[test]
fn the_settings_about_cookies_fit_at_every_text_size() {
    with_cookies(true, || {
        let mut reader = Reader::new(&[]);
        reader.act("settings");
        let fits = |reader: &Reader, words: &str| {
            for text_scale in [
                kobo_ui::TextScale::Default,
                kobo_ui::TextScale::Large,
                kobo_ui::TextScale::ExtraLarge,
            ] {
                let metrics = DisplayMetrics {
                    text_scale,
                    ..kobo_ui::CLARA_BW_METRICS
                };
                let screen = reader.runner.app().screen(&metrics).build();
                assert!(kobo_web_layout::fits(&screen, &metrics), "{text_scale:?}");
                assert!(format!("{screen:?}").contains(words), "{words}");
            }
        };
        fits(&reader, "Signs you out of websites.");
        reader.act("clear-cookies");
        fits(&reader, "You will be signed out of the websites");
        reader.act("confirm-clear-cookies");
        assert_eq!(reader.runner.app().view, View::Settings);
        // On a Cobalt that sends none there is nothing to clear.
        *reader.runner.app().kept.cookies() = jar::Cookies::of_an_older_cobalt();
        let metrics = kobo_ui::CLARA_BW_METRICS;
        let screen = reader.runner.app().screen(&metrics).build();
        assert!(!format!("{screen:?}").contains("Clear cookies"));
    });
}

#[test]
fn the_next_page_of_a_site_has_the_files_that_may_be_used_again_at_once() {
    with_cookies(true, || {
        let mut reader = reader(tests::Store::default());
        let times =
            |heard: &[String], name: &str| heard.iter().filter(|h| h.contains(name)).count();
        for page in ["https://bank.example/one", "https://bank.example/two"] {
            assert!(
                visit(&mut reader, page).contains("Page shared now"),
                "{}",
                reader.text()
            );
        }
        let all = heard(&reader);
        assert_eq!(times(&all, "/shared.js"), 1, "{all:?}");
        assert_eq!(times(&all, "/now.js"), 2, "{all:?}");
        // Whoever clears the cookies is a stranger to the site again.
        reader.act("browser-more");
        reader.act("settings");
        reader.act("clear-cookies");
        reader.act("confirm-clear-cookies");
        reader.wait();
        assert_eq!(times(&heard(&reader), "/shared.js"), 1);
    });
}

#[test]
fn a_site_is_asked_whether_a_file_has_changed_and_does_not_send_it_again() {
    with_cookies(true, || {
        let asked = |heard: &[String]| heard.iter().filter(|h| h.contains("asked.js")).count();
        let mut reader = reader(tests::Store::default());
        for page in ["https://asks.example/one", "https://asks.example/two"] {
            assert!(visit(&mut reader, page).contains("Page asked"));
        }
        // The second time it said only that it is the same.
        assert_eq!(asked(&heard(&reader)), 2);
        // So it does on the next visit, for which the file was written down.
        let commands = reader.runner.suspend();
        reader.serve(commands);
        let mut reader = self::reader(reader.store.take().unwrap());
        assert!(visit(&mut reader, "https://asks.example/again").contains("Page asked"));
        assert_eq!(asked(&heard(&reader)), 1);
    });
}

#[test]
fn what_scripts_have_kept_is_there_the_next_time_browse_is_opened() {
    let start = |store: Option<tests::Store>, offers| {
        let mut reader = Reader::new(&[]);
        reader.store = store;
        reader.sites = Some(jar::tests::Log::default());
        reader.runner =
            AppRunner::with_metrics(Browser::default(), kobo_ui::CLARA_BW_METRICS).offered(offers);
        reader.runner.app_mut().kept = scripted::Kept::default();
        let started = reader.runner.start();
        reader.serve(started);
        reader
    };
    let count = |reader: &mut Reader| visit(reader, "https://notes.example/").replace('\n', " ");
    let close = |mut reader: Reader| {
        let commands = reader.runner.suspend();
        reader.serve(commands);
        reader.store.take()
    };
    with_cookies(true, || {
        let here = kobo_sdk::Offers::HERE;
        let mut reader = start(Some(tests::Store::default()), here);
        assert_eq!(count(&mut reader).trim(), "n1 d1");
        let mut reader = start(close(reader), here);
        assert_eq!(count(&mut reader).trim(), "n2 d2");
        // Clearing the cookies takes this along. The page that was open begins
        // anew after that, and this comes after it.
        reader.act("settings");
        reader.act("clear-cookies");
        reader.act("confirm-clear-cookies");
        let mut reader = start(close(reader), here);
        assert_eq!(count(&mut reader).trim(), "n2 d2");
        // An older Cobalt would put it on the card, so nothing is written.
        let older = kobo_sdk::Offers {
            sites: false,
            ..here
        };
        let mut reader = start(Some(tests::Store::default()), older);
        count(&mut reader);
        let store = close(reader).expect("a store");
        assert!(store.keys.keys().all(|key| !Sites::is_theirs(key)));
    });
}

#[test]
fn a_site_does_not_send_its_files_again_the_next_time_browse_is_opened() {
    let close = |mut reader: Reader| {
        let commands = reader.runner.suspend();
        reader.serve(commands);
        reader.store.take().unwrap()
    };
    let files = |store: &tests::Store| {
        let all = store.shelf.keys();
        all.filter(|name| name.starts_with("shelved-")).count()
    };
    let one = [
        "GET https://bank.example/one []",
        "GET https://bank.example/now.js []",
    ];
    with_cookies(true, || {
        let mut first = reader(tests::Store::default());
        assert_eq!(
            visit(&mut first, "https://bank.example/one").trim(),
            "Page shared now"
        );
        assert!(heard(&first).iter().any(|h| h.contains("shared.js")));
        let store = close(first);
        assert_eq!(files(&store), 1);

        let mut second = reader(store);
        assert_eq!(
            visit(&mut second, "https://bank.example/one").trim(),
            "Page shared now"
        );
        assert_eq!(heard(&second), one);
        // It goes with the cookies: the page is read again, and asks for it.
        for step in [
            "browser-more",
            "settings",
            "clear-cookies",
            "confirm-clear-cookies",
        ] {
            second.act(step);
        }
        second.wait();
        let asked = heard(&second);
        assert!(asked.iter().any(|h| h.contains("shared.js")), "{asked:?}");
    });
}

#[test]
fn a_file_of_a_site_that_cannot_be_read_is_asked_of_the_site() {
    with_cookies(true, || {
        let mut first = reader(tests::Store::default());
        visit(&mut first, "https://bank.example/one");
        let commands = first.runner.suspend();
        first.serve(commands);
        let mut store = first.store.take().unwrap();
        for (name, bytes) in &mut store.shelf {
            if name.starts_with("shelved-") {
                bytes.truncate(30);
            }
        }
        let mut second = reader(store);
        assert_eq!(
            visit(&mut second, "https://bank.example/one").trim(),
            "Page shared now"
        );
        assert!(heard(&second).iter().any(|h| h.contains("shared.js")));
    });
}
