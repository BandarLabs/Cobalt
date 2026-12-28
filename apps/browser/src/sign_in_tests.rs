//! Signing in from the first field to the last cookie, on the painted pages of
//! made-up sites that do it in the ways that sites do.

use super::scripted_tests::Reader;
use super::*;
use kobo_net::Asking;
use kobo_page::control::Kind;

const SHOP: &str = "https://shop.example/";
/// What the owner of the reader is known by at these sites.
const SECRET: &str = "Sesame & open=1";
const SECRET_AS_SENT: &str = "Sesame+%26+open%3D1";

/// How the sites here answer. `None` for one that is not of these.
#[expect(clippy::too_many_lines, reason = "one arm for each page")]
pub(super) fn site(asking: &Asking<'_>, url: &str) -> Option<(u16, Vec<String>, String)> {
    let of = |name: &str| {
        let mut all = asking.headers.iter();
        let found = all.find(|h| h.0.eq_ignore_ascii_case(name));
        found.map_or("", |h| h.1)
    };
    let has = |cookie: &str| of("cookie").split("; ").any(|c| c == cookie);
    let page = |text: &str| (200, vec!["Content-Type: text/html".into()], text.to_owned());
    let to = |to: &str, cookies: &[&str]| {
        let mut all = vec![format!("Location: {to}")];
        all.extend(cookies.iter().map(|c| format!("Set-Cookie: {c}")));
        (303, all, String::new())
    };
    let signed_in = "sid=7; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=86400";
    let body = asking.body;
    let says = |what: &str| body.split('&').any(|p| p == what);
    let (at, _) = url.split_once('?').unwrap_or((url, ""));
    let verb = asking.verb.as_str();
    Some(match (verb, at) {
        ("GET", SHOP) if has("sid=7") => page(
            "<title>Shop</title><p>Hello Bea</p><form method=post action=/out>
            <input type=hidden name=token value=t1><button id=out>Sign out</button></form>",
        ),
        ("GET", SHOP) => page("<title>Shop</title><p>Who are you?</p>"),

        // One form, with a token that has to come back.
        ("GET", "https://shop.example/sign-in") => {
            let mut answer = page(
                "<title>Sign in</title><form method=post>
                <input type=hidden name=token value=t1>
                <label>Email <input type=email name=mail id=mail required></label>
                <label>Password <input type=password name=word id=word></label>
                <button id=go>Sign in</button></form>",
            );
            answer
                .1
                .push("Set-Cookie: token=t1; HttpOnly; Secure; SameSite=Strict".into());
            answer
        }
        ("POST", "https://shop.example/sign-in") => {
            let ours =
                has("token=t1") && says("token=t1") && of("origin") == "https://shop.example";
            if !ours || !of("referer").starts_with("https://shop.example/") {
                (403, Vec::new(), "Not from here".into())
            } else if says("mail=bea%40post.example") && says(&format!("word={SECRET_AS_SENT}")) {
                to("/", &[signed_in])
            } else {
                let mut answer = page("<p>That password is not right</p>");
                answer.0 = 422;
                answer
            }
        }
        ("POST", "https://shop.example/out") if has("sid=7") && says("token=t1") => {
            to("/", &["sid=; Path=/; Max-Age=0"])
        }
        ("POST", "https://shop.example/out") => (403, Vec::new(), "Nobody to sign out".into()),

        // The address first, then the password, both by scripts.
        ("GET", "https://shop.example/steps") => page(
            "<title>Sign in</title><form id=f><input id=mail type=email autocomplete=username>
            <button id=next>Next</button></form><script>
            var mail;
            f.onsubmit = async e => {
                e.preventDefault();
                if (!mail) {
                    mail = document.getElementById('mail').value;
                    const r = await fetch('/known?' + encodeURIComponent(mail));
                    if (r.status != 204 || r.headers.get('X-Step') != 'word') return;
                    f.innerHTML = '<input type=password id=word><button>Sign in</button>';
                    word.focus();
                    return;
                }
                const r = await fetch('/session', { method: 'PUT',
                    headers: { 'Content-Type': 'application/json' },
                    body: JSON.stringify({ mail, word: word.value }) });
                if (r.status == 201 && (await r.json()).ok) location = '/';
            }</script>",
        ),
        ("GET", "https://shop.example/known") => (204, vec!["X-Step: word".into()], String::new()),
        ("PUT", "https://shop.example/session") => {
            let right = format!("{{\"mail\":\"bea@post.example\",\"word\":\"{SECRET}\"}}");
            if body != right || of("content-type") != "application/json" {
                return Some((400, Vec::new(), "{}".into()));
            }
            let kind = "Content-Type: application/json".to_owned();
            (
                201,
                vec![kind, format!("Set-Cookie: {signed_in}")],
                "{\"ok\":true}".into(),
            )
        }

        // A code from a letter, one box for each figure.
        ("GET", "https://shop.example/code") => {
            let boxes = "<input type=text inputmode=numeric maxlength=1 class=c>".repeat(4);
            page(&format!(
                "<title>Code</title><form id=f method=post action=/code>{boxes}
                <input type=hidden name=code></form><script>
                const all = [...document.querySelectorAll('.c')];
                all.forEach((c, i) => c.oninput = () => {{
                    if (all[i + 1]) return all[i + 1].focus();
                    f.elements.code.value = all.map(c => c.value).join('');
                    f.submit();
                }})</script>"
            ))
        }
        ("POST", "https://shop.example/code") if says("code=4711") => to("/", &[signed_in]),

        // By way of another site, in a window of its own.
        ("GET", "https://shop.example/with") => {
            let mut answer = page(
                "<title>Shop</title><button id=with>Sign in with the other site</button><script>
            document.getElementById('with').onclick = () =>
                open('https://login.example/window', 'login', 'width=400,height=500');
            addEventListener('message', e => {
                if (e.origin != 'https://login.example') return;
                location = '/came?code=' + e.data.code;
            })</script>",
            );
            // No other site may stand in a frame here, which says nothing of
            // windows.
            let rule = "Content-Security-Policy: frame-src 'none'; form-action 'self'";
            answer.1.push(rule.into());
            answer
        }
        ("GET", "https://login.example/window") => {
            let mut answer = page(
                "<title>Other site</title><form method=post>
                <input type=password name=word id=word><button id=go>Sign in</button></form>",
            );
            // It is a page by itself there, and not in a frame.
            answer.1.push("X-Frame-Options: DENY".into());
            answer
        }
        ("POST", "https://login.example/window")
            if says(&format!("word={SECRET_AS_SENT}"))
                && of("origin") == "https://login.example" =>
        {
            page(
                "<script>opener.postMessage({ code: 9 }, 'https://shop.example'); close()</script>",
            )
        }
        ("GET", "https://shop.example/came") if url.ends_with("code=9") => to("/", &[signed_in]),

        // Somebody who wants to act for whoever is signed in there.
        ("GET", "https://evil.example/forged") => page(
            "<form method=post action=https://shop.example/out><input name=token value=t1>
            </form><script>document.forms[0].submit()</script>",
        ),
        ("GET", "https://evil.example/reads") => page(
            "<p id=p>Waiting</p><iframe id=f src=https://shop.example/></iframe><script>
            const say = t => p.textContent = t;
            const look = () => {
                try { return frames[0].document.documentElement.textContent } catch { return '' }
            };
            // An empty page of this site is there until the other one is.
            const before = look();
            f.onload = () => {
                let there = false;
                try { there = !!frames[0].document } catch {}
                f.title = there || before || look() ? 'saw it' : 'saw nothing';
            };
            fetch('https://shop.example/', { credentials: 'include' })
                .then(r => r.text()).then(t => say('Read ' + t), () => {
                    const tell = () => f.title ? say('Read nothing, ' + f.title) : setTimeout(tell, 5);
                    tell();
                })</script>",
        ),
        ("GET", "https://shop.example/private") => {
            let mut answer = page("<title>Private</title><p>Balance</p>");
            answer.1.push("Cache-Control: private, no-store".into());
            answer
        }
        ("GET", "https://shop.example/careful") => {
            let mut answer = page(
                "<title>Careful</title><p id=p>Safe</p>
                <script nonce=n1>p.append(' and sound')</script>
                <script>p.append(', robbed')</script>
                <img src=x onerror=\"p.append(', robbed')\">",
            );
            let rule = "Content-Security-Policy: script-src 'nonce-n1'; form-action 'self'";
            answer.1.push(rule.into());
            answer
        }
        ("GET", "https://shop.example/one") => {
            let ty = url.rsplit('?').next().unwrap_or_default();
            let field = match ty {
                "select" => "<select id=f><option>One<option>Two</select>".into(),
                "several" => "<select id=f multiple><option>One<option>Two</select>".into(),
                "textarea" => "<textarea id=f></textarea>".into(),
                ty => format!("<input id=f type={ty}>"),
            };
            page(&format!(
                "<style>label{{display:block;margin:18px 0 6px}}
                input,select,textarea{{width:100%;box-sizing:border-box;padding:10px;
                border:1px solid #555;border-radius:6px;min-height:46px}}</style><p>Fill in</p>
                <label>Field {field}</label><p>That is all</p>"
            ))
        }
        // Only the server says in which letters it is written.
        ("GET", "https://shop.example/letters") => (
            200,
            vec!["Content-Type: text/html; charset=windows-1251".into()],
            "<title>Письма</title><p>Добрый день</p><script>document.body.append('!')</script>"
                .into(),
        ),
        ("GET", "https://shop.example/short") => to("/", &["sid=7; Max-Age=1; Secure"]),
        _ => return None,
    })
}

/// A reader on which pages are painted, in front of these sites.
fn reader() -> Reader {
    let mut reader = cookie_tests::reader(tests::Store::default());
    reader.runner.app_mut().plain = false;
    reader
}
fn go(reader: &mut Reader, to: &str) {
    reader.open(&format!("{SHOP}{to}"));
    reader.wait();
}
fn tap(reader: &mut Reader, id: &str) {
    let page = reader.runner.app_mut().scripted.as_mut();
    let node = page.expect("a page").by_id(id).expect("an element");
    reader.act(&format!("glass-{node}"));
    reader.wait();
}
/// Puts a text into the field whose keyboard is open.
fn enter(reader: &mut Reader, text: &str) {
    assert!(reader.runner.app().filling.is_some(), "no keyboard is open");
    reader.runner.app_mut().copied = text.into();
    reader.act("fill-paste");
}
fn on_return(reader: &mut Reader) {
    reader.act("kb.enter");
    reader.wait();
}
fn is_known(reader: &mut Reader) -> bool {
    go(reader, "");
    reader.text().contains("Hello Bea")
}
fn sign_in(reader: &mut Reader) {
    go(reader, "sign-in");
    tap(reader, "mail");
    enter(reader, "bea@post.example");
    on_return(reader);
    enter(reader, SECRET);
    on_return(reader);
}

#[test]
fn a_form_with_a_password_signs_in_and_its_button_signs_out() {
    let mut reader = reader();
    go(&mut reader, "sign-in");
    tap(&mut reader, "mail");
    enter(&mut reader, "bea@post.example");
    on_return(&mut reader);
    // Return has led on to the password.
    let filling = reader.runner.app().filling.as_ref().expect("a field");
    assert!(matches!(filling.control.kind, Kind::Secret(_)));
    enter(&mut reader, SECRET);
    on_return(&mut reader);
    assert!(reader.text().contains("Hello Bea"), "{}", reader.text());
    assert!(is_known(&mut reader));
    tap(&mut reader, "out");
    assert!(reader.text().contains("Who are you?"), "{}", reader.text());
    assert!(!is_known(&mut reader));
}

#[test]
fn a_password_that_is_wrong_shows_what_the_site_says_of_it() {
    let mut reader = reader();
    go(&mut reader, "sign-in");
    tap(&mut reader, "mail");
    enter(&mut reader, "bea@post.example");
    on_return(&mut reader);
    enter(&mut reader, "something else");
    on_return(&mut reader);
    assert!(reader.text().contains("not right"), "{}", reader.text());
    assert!(!is_known(&mut reader));
}

#[test]
fn a_field_that_has_to_be_filled_in_opens_with_what_is_wrong() {
    let mut reader = reader();
    go(&mut reader, "sign-in");
    tap(&mut reader, "go");
    let filling = reader.runner.app().filling.as_ref().expect("a field");
    assert_eq!(
        filling.control.kind,
        Kind::Line(kobo_page::control::Keys::Email)
    );
    assert!(!filling.complaint().is_empty());
}

#[test]
fn a_page_may_ask_for_the_address_first_and_then_for_the_password() {
    let mut reader = reader();
    go(&mut reader, "steps");
    tap(&mut reader, "mail");
    enter(&mut reader, "bea@post.example");
    on_return(&mut reader);
    tap(&mut reader, "word");
    enter(&mut reader, SECRET);
    on_return(&mut reader);
    assert!(reader.text().contains("Hello Bea"), "{}", reader.text());
}

#[test]
fn a_code_is_typed_into_boxes_of_one_letter_each() {
    let mut reader = reader();
    go(&mut reader, "code");
    let page = reader.runner.app_mut().scripted.as_mut().expect("a page");
    let first = page.first_of("input").expect("a box");
    reader.act(&format!("glass-{first}"));
    for figure in ["4", "7", "1", "1"] {
        enter(&mut reader, figure);
        reader.wait();
    }
    assert!(reader.text().contains("Hello Bea"), "{}", reader.text());
}

#[test]
fn another_site_signs_somebody_in_from_a_window_of_its_own() {
    let mut reader = reader();
    go(&mut reader, "with");
    tap(&mut reader, "with");
    // Whoever types a password has to see whose page that is.
    let app = reader.runner.app();
    assert_eq!(app.displayed_address(), "https://login.example/window");
    tap(&mut reader, "word");
    enter(&mut reader, SECRET);
    on_return(&mut reader);
    assert!(reader.runner.app().window.is_none());
    assert!(reader.text().contains("Hello Bea"), "{}", reader.text());
}

#[test]
fn back_closes_such_a_window_and_leaves_the_page_below_it() {
    let mut reader = reader();
    go(&mut reader, "with");
    tap(&mut reader, "with");
    assert!(reader.runner.app().window.is_some());
    reader.act("back");
    reader.wait();
    let app = reader.runner.app();
    assert!(app.window.is_none());
    assert_eq!(app.displayed_address(), "https://shop.example/with");
}

#[test]
fn another_site_can_neither_act_for_somebody_nor_read_their_page() {
    let mut reader = reader();
    sign_in(&mut reader);
    reader.open("https://evil.example/forged");
    reader.wait();
    assert!(!reader.text().contains("Who are you?"), "{}", reader.text());
    assert!(is_known(&mut reader));
    cookie_tests::heard(&reader);
    reader.open("https://evil.example/reads");
    reader.wait();
    let text = reader.text();
    assert!(text.contains("Read nothing, saw nothing"), "{text}");
    // The frame was fetched for somebody who is not known there.
    let to_shop = |line: &String| line.contains("https://shop.example/");
    let sent: Vec<String> = cookie_tests::heard(&reader)
        .into_iter()
        .filter(to_shop)
        .collect();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent.iter().all(|line| !line.contains("sid=")), "{sent:?}");
}

#[test]
fn whoever_has_signed_in_is_known_after_browse_was_closed() {
    let mut reader = reader();
    sign_in(&mut reader);
    let commands = reader.runner.suspend();
    reader.serve(commands);
    let store = reader.store.take().expect("a store");
    let mut reader = cookie_tests::reader(store);
    assert!(is_known(&mut reader));
}

#[test]
fn a_sign_in_that_has_run_out_counts_no_more() {
    let mut reader = reader();
    go(&mut reader, "short");
    assert!(reader.text().contains("Hello Bea"), "{}", reader.text());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(!is_known(&mut reader));
}

#[test]
fn a_password_is_left_nowhere_that_browse_writes_to() {
    let mut reader = reader();
    go(&mut reader, "sign-in");
    tap(&mut reader, "word");
    enter(&mut reader, SECRET);
    let filling = reader.runner.app().filling.as_ref().expect("a field");
    let control = format!("{:?}", filling.control);
    assert!(!control.contains("Sesame"), "{control}");
    reader.act("fill-close");
    reader.wait();
    let app = reader.runner.app_mut();
    let page = app.scripted.as_mut().expect("a page").written();
    assert!(!page.contains("Sesame"), "{page}");
    let commands = reader.runner.suspend();
    reader.serve(commands);
    let store = reader.store.take().expect("a store");
    let all = store.keys.values().chain(store.shelf.values());
    let word = "Sesame".as_bytes();
    assert!(!all.flat_map(|v| v.windows(word.len())).any(|w| w == word));
}

#[test]
fn a_page_that_is_not_to_be_stored_leaves_no_copy() {
    let mut reader = reader();
    go(&mut reader, "careful");
    go(&mut reader, "private");
    assert!(reader.text().contains("Balance"));
    let is_kept = |reader: &Reader, to: &str| {
        let key = cache_key(&Url::parse(&format!("{SHOP}{to}")).unwrap());
        let index = reader.runner.app().saved.index();
        index.is_some_and(|i| i.find(&key).is_some())
    };
    assert!(is_kept(&reader, "careful"));
    assert!(!is_kept(&reader, "private"));
}

#[test]
fn only_the_scripts_run_that_the_site_vouches_for_also_in_a_kept_copy() {
    let mut reader = reader();
    for offline in [false, true] {
        reader.offline = offline;
        go(&mut reader, "careful");
        let text = reader.text();
        assert!(text.contains("Safe and sound"), "{offline}: {text}");
        assert!(!text.contains("robbed"), "{offline}: {text}");
    }
}

#[test]
fn a_page_is_read_in_the_letters_that_only_its_server_names_also_from_a_kept_copy() {
    let mut reader = reader();
    for offline in [false, true] {
        reader.offline = offline;
        go(&mut reader, "letters");
        let text = reader.text();
        assert!(text.contains("Добрый день"), "{offline}: {text}");
    }
}

#[test]
fn a_finger_on_any_kind_of_field_opens_what_it_is_filled_in_with() {
    let mut reader = reader();
    for ty in [
        "text",
        "password",
        "email",
        "tel",
        "number",
        "search",
        "url",
        "date",
        "month",
        "week",
        "time",
        "datetime-local",
        "range",
        "color",
        "file",
        "select",
        "several",
        "textarea",
    ] {
        go(&mut reader, &format!("one?{ty}"));
        let app = reader.runner.app_mut();
        let node = app.scripted.as_mut().and_then(|p| p.by_id("f"));
        let node = node.expect("a field");
        let glass = app.glass.as_ref().expect("a painted page");
        let link = glass
            .finger_on(node)
            .unwrap_or_else(|| panic!("{ty} has no place"));
        assert_eq!(link, node, "{ty}");
        reader.act(&format!("glass-{node}"));
        reader.wait();
        let filling = reader.runner.app().filling.as_ref();
        assert!(filling.is_some_and(|f| f.control.node == node), "{ty}");
    }
}

#[test]
fn a_form_on_its_way_does_not_show_what_is_in_it_to_whoever_writes_down_errors() {
    let url = Url::parse("https://shop.example/sign-in").unwrap();
    let news = scripted::News::Post(
        url,
        FORM.into(),
        format!("word={SECRET}").into_bytes().into(),
    );
    let shown = format!("{news:?}");
    assert!(shown.contains("shop.example") && !shown.contains("Sesame"));
}
