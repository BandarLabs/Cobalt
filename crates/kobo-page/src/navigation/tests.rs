use crate::ask::Ask;
use crate::net::Offline;
use crate::{LivePage, Options};
use std::time::Duration;

fn opened(body: &str) -> LivePage {
    let options = Options::default();
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(Offline::new()));
    p.read(&format!(
        "<!doctype html><body><p id=here></p><a id=on href='/b'>on</a><script>{body}</script>"
    ));
    p.end();
    p.run(Duration::from_secs(1));
    p
}
fn does(p: &mut LivePage, js: &str) -> String {
    let v = p.eval(js).unwrap_or_else(|e| panic!("{js}: {e:?}"));
    p.run(Duration::from_secs(1));
    v
}
fn leaves(p: &mut LivePage) -> Vec<String> {
    let all = p.asks().into_iter().filter_map(|a| match a {
        Ask::Go(to) => Some(to.url),
        _ => None,
    });
    all.collect()
}

#[test]
fn a_script_may_take_a_link_over_and_the_page_stays() {
    let mut p = opened(
        "navigation.onnavigate = e => e.intercept({ handler: async () => {
            here.textContent = 'now ' + new URL(e.destination.url).pathname; } })",
    );
    does(&mut p, "on.click()");
    assert_eq!(leaves(&mut p), Vec::<String>::new());
    let is = "location.pathname + ' ' + here.textContent + ' ' + navigation.canGoBack";
    assert_eq!(does(&mut p, is), "/b now /b true");
    p.act(|vm| crate::location::travel(vm, -1));
    p.run(Duration::from_secs(1));
    assert_eq!(does(&mut p, is), "/a/ now /a/ false");
}

#[test]
fn a_page_that_does_nothing_about_a_move_is_left_and_one_that_refuses_is_not() {
    let mut p = opened("var seen = []; navigation.onnavigate = e => seen.push(e.navigationType)");
    does(&mut p, "on.click()");
    assert_eq!(leaves(&mut p), ["https://example.com/b"]);
    assert_eq!(does(&mut p, "seen.join()"), "push");
    does(
        &mut p,
        "navigation.onnavigate = e => e.preventDefault(); on.click()",
    );
    assert_eq!(leaves(&mut p), Vec::<String>::new());
}

#[test]
fn a_reader_who_goes_back_twice_is_let_go_whatever_a_script_says() {
    let mut p =
        opened("history.pushState(1, '', '#x'); navigation.onnavigate = e => e.preventDefault()");
    let hash = "location.hash";
    p.act(|vm| crate::location::travel(vm, -1));
    p.act(|vm| crate::location::travel(vm, -1));
    p.run(Duration::from_secs(1));
    assert_eq!(does(&mut p, hash), "");
}
