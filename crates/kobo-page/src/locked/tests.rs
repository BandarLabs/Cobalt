use super::{told, Keys, Told};
use crate::ask::Ask;
use crate::live::{LivePage, Options};
use crate::net::Offline;
use crate::shell::set_shell;
use crate::stream::mp4::tests::{locked_front, locked_part};
use crate::stream::tests::{bytes, does, Screen};
use std::time::Duration;

fn opened(url: &str) -> LivePage {
    let options = Options {
        width: 536,
        height: 600,
        ..Options::default()
    };
    let mut p = LivePage::new(url, options, Box::new(Offline::new()));
    set_shell(&mut p.vm, Box::new(Screen));
    p.read(
        "<video id=v></video><script>var log = [], said = () => log.splice(0).join(' ')</script>",
    );
    p.end();
    p.run(Duration::from_secs(1));
    p
}
fn asked(p: &mut LivePage) -> Vec<Keys> {
    let all = p.asks().into_iter().filter_map(|a| match a {
        Ask::Keys(k) => Some(k),
        _ => None,
    });
    all.collect()
}
fn says(p: &mut LivePage, session: u32, what: Told) {
    p.act(|vm| {
        told(vm, session, what);
        Ok(())
    });
    p.run(Duration::from_secs(1));
}
const ASK: &str = "var ask = (name, one) => navigator.requestMediaKeySystemAccess(name, [one])
    .then(a => { log.push(JSON.stringify(a.getConfiguration())); return a.createMediaKeys(); })
    .then(k => { keys = k; return v.setMediaKeys(k); })
    .catch(e => log.push(e.name));
    var one = { initDataTypes: ['cenc', 'sinf'], videoCapabilities: [
        { contentType: 'video/webm; codecs=\"vp9\"' },
        { contentType: 'video/mp4; codecs=\"avc1.4d401f\"', robustness: '' }] }; var keys;";

#[test]
fn a_page_is_told_which_locked_films_can_be_opened_and_which_cannot() {
    let mut p = opened("https://example.com/");
    p.eval(ASK).unwrap();
    does(&mut p, "ask('com.widevine.alpha', one)");
    assert_eq!(does(&mut p, "said()"), "NotSupportedError");
    does(
        &mut p,
        "ask('com.apple.fps', { ...one, initDataTypes: ['keyids'] })",
    );
    assert_eq!(does(&mut p, "said()"), "NotSupportedError");
    does(
        &mut p,
        "ask('com.apple.fps', { ...one, sessionTypes: ['persistent-license'] })",
    );
    assert_eq!(does(&mut p, "said()"), "NotSupportedError");
    does(&mut p, "ask('com.apple.fps', { initDataTypes: ['sinf'] })");
    assert_eq!(does(&mut p, "said()"), "NotSupportedError");
    does(&mut p, "ask('com.apple.fps', one)");
    let said = does(&mut p, "said()");
    assert!(
        said.contains("\"initDataTypes\":[\"cenc\",\"sinf\"]"),
        "{said}"
    );
    assert!(
        !said.contains("vp9") && said.contains("avc1.4d401f"),
        "{said}"
    );
    let mut open = opened("http://example.com/");
    let there = does(&mut open, "'requestMediaKeySystemAccess' in navigator");
    assert_eq!(there, "false");
}

#[test]
fn the_letters_between_the_seller_of_a_film_and_the_system_are_handed_on() {
    let mut p = opened("https://example.com/");
    p.eval(ASK).unwrap();
    does(&mut p, "ask('com.apple.fps', one)");
    does(
        &mut p,
        "said(), keys.setServerCertificate(new Uint8Array([1, 2]))",
    );
    let all = asked(&mut p);
    let [Keys::For { set, .. }, Keys::Seller { certificate, .. }] = &all[..] else {
        panic!("{all:?}");
    };
    assert_eq!((*set > 0, &certificate[..]), (true, &[1, 2][..]));

    // The film says that it is locked, and the page asks for the key.
    let film = [locked_front(b"cbcs"), locked_part(0, 100)].concat();
    let js = format!(
        "var film = new MediaSource(), s; v.addEventListener('encrypted', e => {{
            log.push(e.type, e.initDataType);
            s = keys.createSession();
            s.onmessage = e => log.push(e.messageType, [...new Uint8Array(e.message)]);
            s.onkeystatuseschange = () => log.push('status', [...s.keyStatuses.values()], s.keyStatuses.size);
            s.generateRequest(e.initDataType, e.initData).then(() => log.push('asked'));
        }});
        film.onsourceopen = () => film.addSourceBuffer('video/mp4; codecs=\"avc1.4d401f\"').appendBuffer({});
        v.src = URL.createObjectURL(film)",
        bytes(&film)
    );
    does(&mut p, &js);
    assert_eq!(does(&mut p, "said()"), "encrypted sinf");
    assert_eq!(
        does(&mut p, "[v.readyState, v.buffered.end(0)].join()"),
        "4,4"
    );
    let all = asked(&mut p);
    let [Keys::Ask { session, name, .. }] = &all[..] else {
        panic!("{all:?}");
    };
    assert_eq!(name[..], [6; 16]);
    says(&mut p, *session, Told::Request(vec![7, 8]));
    assert_eq!(does(&mut p, "said()"), "asked license-request 7,8");
    does(
        &mut p,
        "s.update(new Uint8Array([9])).then(() => log.push('taken'))",
    );
    assert_eq!(does(&mut p, "said()"), "");
    let answer = Keys::Answer {
        session: *session,
        bytes: vec![9],
    };
    assert_eq!(asked(&mut p), [answer]);
    says(&mut p, *session, Told::Status("usable"));
    let said = does(&mut p, "said()");
    assert!(
        said.contains("status usable 1") && said.contains("taken"),
        "{said}"
    );
    let of = "[...s.keyStatuses].map(([k, x]) => k.byteLength + x) + s.keyStatuses.has(new Uint8Array(16).fill(6))";
    assert_eq!(does(&mut p, of), "16usabletrue");

    does(&mut p, "s.closed.then(w => log.push(w)), s.close()");
    let said = does(&mut p, "said()");
    assert!(said.contains("closed-by-application"), "{said}");
    assert_eq!(asked(&mut p), [Keys::Close { session: *session }]);
    does(
        &mut p,
        "s.update(new Uint8Array([9])).catch(e => log.push(e.name))",
    );
    assert_eq!(does(&mut p, "said()"), "InvalidStateError");
}

#[test]
fn a_page_hears_when_the_system_has_no_use_for_what_it_was_given() {
    let mut p = opened("https://example.com/");
    p.eval(ASK).unwrap();
    does(&mut p, "ask('com.apple.fps', one)");
    does(&mut p, "s = keys.createSession(), said()");
    does(
        &mut p,
        "s.generateRequest('keyids', new Uint8Array(3)).catch(e => log.push(e.name))",
    );
    does(
        &mut p,
        "s.generateRequest('sinf', new Uint8Array(3)).catch(e => log.push(e.name))",
    );
    assert_eq!(does(&mut p, "said()"), "NotSupportedError TypeError");
    does(
        &mut p,
        "s.generateRequest('skd', new Uint8Array([115])).catch(e => log.push(e.name))",
    );
    let all = asked(&mut p);
    let Some(Keys::Ask { session, .. }) = all.last() else {
        panic!("{all:?}");
    };
    says(&mut p, *session, Told::Failed("no".into()));
    assert_eq!(does(&mut p, "said()"), "NotSupportedError");
    // What is said about one that nobody knows is not heard.
    says(&mut p, 9999, Told::Status("usable"));
    assert_eq!(does(&mut p, "said()"), "");
}

#[test]
fn a_key_may_be_asked_for_by_the_box_in_front_of_the_film() {
    let own = |version: u8, keys: &[u8]| {
        let mut b = b"pssh".to_vec();
        b.extend([version, 0, 0, 0]);
        b.extend([9; 16]);
        if version > 0 {
            b.extend((keys.len() as u32).to_be_bytes());
            keys.iter().for_each(|&k| b.extend([k; 16]));
        }
        b.extend([0; 4]);
        [&(b.len() as u32 + 4).to_be_bytes()[..], &b].concat()
    };
    let both = [own(0, &[]), own(1, &[3, 4]), own(1, &[4])].concat();
    assert_eq!(super::names_in_front(&both), [vec![3; 16], vec![4; 16]]);
    for end in 0..both.len() {
        super::names_in_front(&both[..end]);
    }
    let mut p = opened("https://example.com/");
    p.eval(ASK).unwrap();
    does(&mut p, "ask('com.apple.fps', one)");
    asked(&mut p);
    does(
        &mut p,
        &format!(
            "keys.createSession().generateRequest('cenc', {})",
            bytes(&both)
        ),
    );
    assert!(matches!(&asked(&mut p)[..], [Keys::Ask { name, .. }] if name[..] == [3; 16]));
}

#[test]
fn a_film_that_the_system_fetches_says_where_its_key_is() {
    let mut p = opened("https://example.com/");
    does(
        &mut p,
        "v.onencrypted = e => log.push(e.initDataType, new TextDecoder().decode(e.initData))",
    );
    p.act(|vm| {
        let v = vm.intern("v");
        let v = vm.get(vm.global, v)?;
        let n = crate::conv::node(vm, v)?;
        super::found_at(vm, n, b"skd://key".to_vec());
        Ok(())
    });
    p.run(Duration::from_secs(1));
    assert_eq!(does(&mut p, "said()"), "skd skd://key");
}
