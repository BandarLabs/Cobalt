use super::{of_headers, What};
use crate::frame_tests::shown_with;
use crate::url::Url;
use crate::{LivePage, Options};

fn names(policy: &str, what: What, url: &str) -> bool {
    let own = Url::parse("https://news.example/", None);
    let all = of_headers(std::iter::once(policy), own.as_ref());
    let to = Url::parse(url, None).expect("an address");
    super::agree(&all, what, |p, list| p.names(list, &to, false))
}

#[test]
fn an_address_is_allowed_by_its_site_its_scheme_and_its_path() {
    let own = "script-src 'self' https://cdn.example/js/ *.static.example data:";
    for (url, ok) in [
        ("https://news.example/a.js", true),
        ("https://news.example:8443/a.js", false),
        ("https://cdn.example/js/a.js", true),
        ("https://cdn.example/other/a.js", false),
        ("http://cdn.example/js/a.js", false),
        ("https://a.b.static.example/x", true),
        ("https://static.example/x", false),
        ("https://evilstatic.example/x", false),
        ("data:text/javascript,1", true),
        ("blob:https://news.example/1", false),
    ] {
        assert_eq!(names(own, What::Script, url), ok, "{url}");
    }
}

#[test]
fn what_is_not_spoken_of_goes_by_the_general_rule_where_there_is_one() {
    let policy = "default-src 'none'; connect-src *";
    assert!(!names(policy, What::Script, "https://news.example/a.js"));
    assert!(names(policy, What::Connect, "https://other.example/"));
    assert!(names(policy, What::Form, "https://other.example/"));
    // Several policies have to agree.
    let two = "connect-src *, connect-src 'self'";
    assert!(!names(two, What::Connect, "https://other.example/"));
}

fn page_with(policy: &str, body: &str) -> LivePage {
    let options = Options {
        headers: vec![("Content-Security-Policy".into(), policy.into())],
        ..Options::default()
    };
    shown_with(options, body, "told.push('file')").0
}
fn told(p: &mut LivePage) -> String {
    p.eval("told.join(' ')")
        .unwrap_or_else(|e| format!("{e:?}"))
}
const START: &str = "<script nonce=n1>var told = []</script>";

#[test]
fn only_scripts_with_the_word_of_the_day_run_when_a_page_has_one() {
    let body = format!(
        "{START}<script nonce=n1>told.push('own')</script><script>told.push('theirs')</script>
         <script nonce=n2>told.push('guess')</script>
         <p id=p onclick=\"told.push('handler')\">x</p><a id=a href=\"javascript:told.push('link')\">x</a>
         <script nonce=n1>p.click(); a.click()</script>"
    );
    let mut p = page_with("script-src 'nonce-n1' 'unsafe-inline'", &body);
    assert_eq!(told(&mut p), "own");
}

#[test]
fn a_script_is_known_by_its_digest() {
    // The digest of `told.push('known')`.
    let sum = crate::fetch::sha::sha256(b"told.push('known')");
    let abc = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for c in sum.chunks(3) {
        let n = c.iter().fold(0u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            let digit = abc[(n >> (18 - 6 * i) & 63) as usize];
            text.push(if i > c.len() { '=' } else { char::from(digit) });
        }
    }
    let policy = format!("script-src 'nonce-n1' 'sha256-{text}'");
    let body =
        format!("{START}<script>told.push('known')</script><script>told.push('new')</script>");
    let mut p = page_with(&policy, &body);
    assert_eq!(told(&mut p), "known");
}

#[test]
fn a_trusted_script_may_bring_others_and_the_page_itself_may_not() {
    let body = format!(
        "{START}<script src=/a.js></script>
         <script nonce=n1>let s = document.createElement('script'); s.src = 'https://far.example/b.js';
         document.body.append(s)</script>"
    );
    let mut p = page_with("script-src 'nonce-n1' 'strict-dynamic'", &body);
    assert_eq!(told(&mut p), "file");
}

#[test]
fn a_text_is_not_made_into_a_script_unless_the_page_says_so() {
    let body = format!(
        "{START}<script nonce=n1>
         for (let f of [() => eval('1'), () => new Function('return 1')(), () => (0, eval)('1')])
             try {{ told.push(f()) }} catch (e) {{ told.push(e.name) }}
         setTimeout('told.push(\"timer\")')</script>
         <p id=p onclick=\"told.push('handler')\">x</p>"
    );
    let mut p = page_with(
        "script-src 'nonce-n1'; script-src-attr 'unsafe-inline'",
        &body,
    );
    p.eval("p.click()").expect("a click");
    assert_eq!(told(&mut p), "EvalError EvalError EvalError handler");
    let mut p = page_with("script-src 'nonce-n1' 'unsafe-eval'", &body);
    assert_eq!(told(&mut p), "1 1 1 timer");
}

#[test]
fn a_page_talks_and_sends_only_to_whom_it_names() {
    let policy = "connect-src 'self'; form-action 'self'; base-uri 'none'; img-src 'self'";
    let body = "<base href=https://far.example/><script>var told = []
        for (let to of ['https://example.com/a', 'https://far.example/a'])
            fetch(to).then(() => told.push('got'), () => told.push('no'))
        </script><form id=f action=https://far.example/take><input name=x></form>
        <script>told.push(document.baseURI); f.submit()</script>
        <img src=https://far.example/i.png>";
    let options = Options {
        headers: vec![("content-security-policy".into(), policy.into())],
        ..Options::default()
    };
    let (mut p, asked) = shown_with(options, body, "x");
    let mut all: Vec<String> = told(&mut p).split(' ').map(str::to_string).collect();
    all.sort();
    assert_eq!(all, ["got", "https://example.com/", "no"]);
    assert_eq!(asked, ["https://example.com/a"]);
    assert!(p.asks().is_empty());
}

#[test]
fn a_rule_in_the_page_itself_counts_from_where_it_stands() {
    let options = Options::default();
    let body = "</body><script>var told = ['before']</script>";
    let (mut p, _) = shown_with(options, body, "x");
    p.eval(
        "let m = document.createElement('meta'); m.httpEquiv = 'Content-Security-Policy';
         m.content = \"script-src 'none'\"; document.head.append(m);
         let s = document.createElement('script'); s.textContent = \"told.push('after')\";
         document.body.append(s)",
    )
    .expect("a script of ours");
    assert_eq!(told(&mut p), "before");
}

#[test]
fn an_empty_frame_is_no_way_around_the_rules() {
    let body = format!(
        "{START}<iframe id=f></iframe><iframe srcdoc=\"<script>parent.told.push('in')</script>\"></iframe>
         <script nonce=n1>let s = f.contentDocument.createElement('script');
         s.textContent = \"parent.told.push('empty')\"; f.contentDocument.body.append(s)</script>"
    );
    let mut p = page_with("script-src 'nonce-n1'", &body);
    assert_eq!(told(&mut p), "");
}

#[test]
fn a_page_says_who_may_show_it_in_a_frame() {
    let head = |lines: &[(&str, &str)]| crate::net::Head {
        headers: lines.iter().map(|l| (l.0.into(), l.1.into())).collect(),
        ..Default::default()
    };
    let may = |policy: &str, around: &[&str]| {
        let around: Vec<String> = around.iter().map(|a| a.to_string()).collect();
        super::may_be_framed(
            "https://bank.example/in",
            &head(&[(super::HEADER, policy)]),
            &around,
        )
    };
    assert_eq!(may("default-src 'none'", &["https://far.example"]), None);
    assert_eq!(
        may("frame-ancestors 'none'", &["https://bank.example"]),
        Some(false)
    );
    assert_eq!(
        may("frame-ancestors 'self'", &["https://bank.example"]),
        Some(true)
    );
    let two = ["https://bank.example", "https://far.example"];
    assert_eq!(may("frame-ancestors 'self'", &two), Some(false));
    assert_eq!(
        may("frame-ancestors 'self' https://far.example", &two),
        Some(true)
    );
    assert_eq!(may("frame-ancestors 'self'", &["null"]), Some(false));
}
