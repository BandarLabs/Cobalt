use super::*;
use crate::frame_tests::shown_with;
use crate::live::Frames;
use crate::{LivePage, Options};

fn says(text: &str) -> Vec<Said> {
    of_headers(
        &[("Permissions-Policy".into(), text.into())],
        "permissions-policy",
    )
}
fn known(text: &str) -> Origin {
    Origin::known(text.into())
}

#[test]
fn a_header_names_sites_by_their_origin_or_with_a_star_in_one_place() {
    let own = known("https://news.example");
    let has = |header: &str, origin: &str| {
        let all = says(header);
        let what = number_of("fullscreen").expect("a known name");
        agrees(&all, what, &own, &known(origin))
    };
    for (header, origin, ok) in [
        ("fullscreen=*", "https://a.example", true),
        ("fullscreen=self", "https://news.example", true),
        ("fullscreen=self", "https://a.example", false),
        ("fullscreen=()", "https://news.example", false),
        (
            "fullscreen=(self \"https://a.example/x\")",
            "https://a.example",
            true,
        ),
        (
            "fullscreen=(\"https://*.a.example\")",
            "https://b.a.example",
            true,
        ),
        (
            "fullscreen=(\"https://*.a.example\")",
            "https://a.example",
            false,
        ),
        (
            "fullscreen=(\"https://*.a.example\")",
            "https://ba.example",
            false,
        ),
        (
            "fullscreen=(\"https://a.example:*\")",
            "https://a.example:8443",
            true,
        ),
        (
            "fullscreen=(\"https://*:8443\")",
            "https://a.example:8443",
            true,
        ),
        ("fullscreen=(\"https://*:443\")", "https://a.example", true),
        ("fullscreen=(\"https:\")", "https://a.example", true),
        ("fullscreen=(\"https:\")", "http://a.example", false),
        ("fullscreen=(\"*://a.example\")", "https://a.example", false),
        (
            "fullscreen=(\"https://b.*.example\")",
            "https://b.a.example",
            false,
        ),
        // A header that cannot be read says nothing.
        ("fullscreen=(self", "https://a.example", true),
        ("camera=()", "https://a.example", true),
    ] {
        assert_eq!(has(header, origin), ok, "{header} for {origin}");
    }
}

#[test]
fn an_attribute_without_sites_means_where_its_element_leads() {
    let (own, far) = (known("https://news.example"), known("https://far.example"));
    let reach = |text: &str| of_attribute(text).remove(0).1;
    assert!(reach("fullscreen").holds(&own, &far, true));
    assert!(!reach("fullscreen").holds(&own, &far, false));
    assert!(!reach("fullscreen 'none'").holds(&own, &own, true));
    assert!(!reach("fullscreen 'self'").holds(&own, &far, true));
    assert!(reach("fullscreen *").holds(&own, &Origin::Opaque(3), false));
    assert!(reach("fullscreen https://far.example").holds(&own, &far, false));
    assert_eq!(
        of_attribute("nothing; fullscreen *; fullscreen 'none'").len(),
        1
    );
}

fn page_with(policy: &str, body: &str, inner: &'static str) -> LivePage {
    let options = Options {
        frames: Frames::All,
        headers: vec![("Permissions-Policy".into(), policy.into())],
        ..Options::default()
    };
    shown_with(options, body, inner).0
}
fn ask(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| format!("{e:?}"))
}

#[test]
fn a_frame_gets_no_more_than_the_page_around_it_has() {
    let inner = "<script>parent.postMessage(
        [name, document.permissionsPolicy.allowsFeature('fullscreen')].join(), '*')</script>";
    let body = "<script>said = []; onmessage = e => said.push(e.data)</script>
        <iframe name=near src=/a></iframe>
        <iframe name=far src=https://far.example/></iframe>
        <iframe name=lent allow=fullscreen src=https://far.example/></iframe>
        <iframe name=other allow=fullscreen src=https://other.example/></iframe>";
    let policy = "fullscreen=(self \"https://far.example\")";
    let mut p = page_with(policy, body, inner);
    let want = "far,false lent,true near,true other,false";
    assert_eq!(ask(&mut p, "said.sort().join(' ')"), want);
    let lists = "document.permissionsPolicy.getAllowlistForFeature('fullscreen').join()";
    assert_eq!(
        ask(&mut p, lists),
        "https://example.com,https://far.example"
    );
}

#[test]
fn a_page_that_keeps_itself_from_waiting_is_told_when_it_tries() {
    let body = "<script>told = [];
        new ReportingObserver(all => told.push(...all.map(r => r.body.featureId + r.body.disposition)))
            .observe();
        x = new XMLHttpRequest; x.open('GET', '/a', false);
        try { x.send() } catch (e) { told.push(e.name) }</script>";
    let mut p = page_with("sync-xhr=()", body, "");
    assert_eq!(ask(&mut p, "told.join()"), "NetworkError,sync-xhrenforce");
}

#[test]
fn the_policy_of_a_frame_follows_its_attributes_at_once() {
    let body = "<iframe id=f></iframe>";
    let mut p = page_with("fullscreen=*", body, "");
    let script = "const had = f.permissionsPolicy, has = () => had.allowsFeature('fullscreen');
        const all = [has()];
        f.src = 'data:text/html,1'; all.push(has());
        f.allow = 'fullscreen *'; all.push(has());
        f.allow = \"fullscreen 'none'\"; all.push(has(), had === f.permissionsPolicy);
        all.join()";
    assert_eq!(ask(&mut p, script), "true,false,true,false,true");
}

#[test]
fn a_frame_of_another_site_has_much_to_send_later_only_where_it_is_lent() {
    let inner = "<script>const fits = n => {
            try { fetchLater('/x', { method: 'POST', body: 'x'.repeat(n) }); return true }
            catch { return false }
        };
        parent.postMessage([name, fits(20000), fits(5000)].join(), '*')</script>";
    let body = "<script>said = []; onmessage = e => said.push(e.data)</script>
        <iframe name=near src=/a></iframe>
        <iframe name=far src=https://far.example/></iframe>
        <iframe name=lent allow=deferred-fetch src=https://far.example/></iframe>";
    let said = "said.sort().join(' ')";
    let mut p = page_with("deferred-fetch=*", body, inner);
    let want = "far,false,true lent,true,true near,true,true";
    assert_eq!(ask(&mut p, said), want);
    let mut p = page_with("deferred-fetch=(), deferred-fetch-minimal=()", body, inner);
    let want = "far,false,false lent,false,false near,false,false";
    assert_eq!(ask(&mut p, said), want);
}
