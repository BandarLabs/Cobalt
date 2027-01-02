use super::{of_headers, Policy, What};
use crate::frame_tests::shown_with;
use crate::net::{Arrival, Head, Net, Request};
use crate::url::Url;
use crate::{LivePage, Options};
use std::time::Duration;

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
fn rules_for_fetching_ahead_can_be_let_in_where_no_script_is() {
    for (policy, rules) in [
        ("'self'", false),
        ("'unsafe-inline'", true),
        ("'self' 'inline-speculation-rules'", true),
    ] {
        let mut p = page_with(&format!("script-src {policy}"), "<p id=p>x</p>");
        let mut may = (false, false);
        p.act(|vm| {
            let doc = crate::page::page(vm).doc();
            let n = crate::page::page(vm).dom.by_id(doc, &"p".into());
            let n = n.expect("a paragraph");
            may.0 = super::may_add_rules(vm, n, "{}", Some(1));
            may.1 = super::may_run_at(vm, n, "{}", 1);
            Ok(())
        });
        assert_eq!(may, (rules, policy == "'unsafe-inline'"), "{policy}");
    }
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
fn a_page_from_a_blob_or_from_its_address_has_the_rules_of_whoever_made_it() {
    // A word of the day would be left to it as well, so its scripts are let run
    // and what they ask for is not.
    let body = "<script>var told = []; onmessage = e => told.push(e.data);
         const text = \"<script>fetch('https://other.example/x').then(() => 'got', () => 'not')\
.then(r => parent.postMessage(name + ' ' + r, '*'))<\\/script>\";
         const add = (name, src) => { const f = document.createElement('iframe');
             f.name = name; f.src = src; document.body.append(f) };
         add('blob', URL.createObjectURL(new Blob([text], {type: 'text/html'})));
         add('data', 'data:text/html,' + encodeURIComponent(text))</script>";
    let mut p = page_with("script-src 'unsafe-inline'; connect-src 'none'", body);
    p.run(Duration::from_secs(1));
    let said = p.eval("told.sort().join()").expect("a script of ours");
    assert_eq!(said, "blob not,data not");
}

#[test]
fn an_object_without_an_address_is_told_of_where_none_may_be_there() {
    let body = format!("{LISTENS}<object id=o type=application/x-thing></object>");
    let mut p = page_with("script-src 'nonce-n1'; object-src 'none'", &body);
    let said = told(&mut p);
    assert!(said.contains("object-src||enforce"), "{said}");
}

#[test]
fn a_page_says_who_may_show_it_in_a_frame() {
    let head = |lines: &[(&str, &str)]| crate::net::Head {
        headers: lines.iter().map(|l| (l.0.into(), l.1.into())).collect(),
        ..Default::default()
    };
    let may = |policy: &str, around: &[&str]| {
        let around: Vec<String> = around.iter().map(|a| a.to_string()).collect();
        let head = head(&[(super::HEADER, policy)]);
        super::framed("https://bank.example/in", &head, &around).0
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

/// Notes every refusal that the page is told of.
const LISTENS: &str = "<script nonce=n1>var told = [];
    document.addEventListener('securitypolicyviolation', e => told.push(
        [e.effectiveDirective, e.blockedURI, e.disposition, e.sample, e.target.id || e.target.nodeName]
        .join('|')))</script>";

#[test]
fn a_page_is_told_of_what_it_was_refused_and_by_which_rule() {
    let rules = "script-src 'nonce-n1' 'report-sample'; img-src 'none'; connect-src 'self'";
    let body = format!(
        "{LISTENS}<script id=no>told.push('ran')</script>\
        <img id=i src='https://pictures.example/a.png?b=1#c'>\
        <p id=p onclick='told.push(1)'>x</p>\
        <script nonce=n1>p.click(); try {{ eval('1') }} catch {{ told.push('threw') }}\
        fetch('https://other.example/x').catch(() => 0)</script>"
    );
    let mut p = page_with(rules, &body);
    p.run(Duration::from_millis(100));
    let said = told(&mut p);
    for part in [
        "script-src-elem|inline|enforce|told.push('ran')|no",
        "img-src|https://pictures.example/a.png?b=1|enforce||#document",
        "script-src-attr|inline|enforce|told.push(1)|p",
        "threw",
        "script-src|eval|enforce|1|#document",
        "connect-src|https://other.example/x|enforce||#document",
    ] {
        assert!(said.contains(part), "{part} is missing in {said}");
    }
    assert!(!said.split(' ').any(|t| t == "ran"), "{said}");
}

#[test]
fn a_rule_that_only_tells_holds_nothing_back() {
    let options = Options {
        headers: vec![(
            "Content-Security-Policy-Report-Only".into(),
            "script-src 'nonce-n1'".into(),
        )],
        ..Options::default()
    };
    let body = format!("{LISTENS}<script id=s>told.push('ran')</script>");
    let mut p = shown_with(options, &body, "").0;
    p.run(Duration::from_millis(100));
    assert_eq!(told(&mut p), "ran script-src-elem|inline|report||s");
}

#[test]
fn styles_in_the_page_are_held_back_and_what_a_trusted_script_sets_is_not() {
    let body = format!(
        "{LISTENS}<style>#a {{ width: 11px }}</style><style nonce=n1>#b {{ width: 22px }}</style>\
        <p id=a></p><p id=b></p><p id=c style='width: 33px'></p><p id=d></p>\
        <script nonce=n1>d.style.width = '44px';\
        told.push(...[a, b, c, d].map(e => getComputedStyle(e).width))</script>"
    );
    let rules = "style-src 'nonce-n1'; script-src 'nonce-n1'";
    let mut p = page_with(rules, &body);
    p.run(Duration::from_millis(100));
    let said = told(&mut p);
    let widths: Vec<_> = said.split(' ').take(4).collect();
    assert_eq!((widths[1], widths[3]), ("22px", "44px"), "{said}");
    assert!(widths[0] != "11px" && widths[2] != "33px", "{said}");
    assert!(
        said.contains("style-src-elem|inline|enforce||STYLE"),
        "{said}"
    );
    assert!(said.contains("style-src-attr|inline|enforce||c"), "{said}");
}

#[test]
fn a_worker_the_page_made_of_a_text_goes_by_the_rules_of_the_page() {
    let body = format!(
        "{LISTENS}<script nonce=n1>const text = `let r; try {{ r = eval('1') }} catch (e) {{ r = e.name }}\
        fetch('https://other.example/x').then(() => postMessage(r + ' got'), () => postMessage(r + ' not'))`;\
        const w = new Worker(URL.createObjectURL(new Blob([text])));\
        w.onmessage = e => told.push(e.data)</script>"
    );
    let rules = "script-src 'nonce-n1' blob:; connect-src 'none'";
    let mut p = page_with(rules, &body);
    p.run(Duration::from_secs(1));
    assert_eq!(told(&mut p), "EvalError not");
}

#[test]
fn a_rule_in_the_page_goes_only_for_styles_that_stand_after_it() {
    let body = "<p id=a style='width: 11px'></p><script>var told = [];
        const m = document.createElement('meta'); m.httpEquiv = 'Content-Security-Policy';
        m.content = \"style-src 'none'\"; document.head.append(m);
        document.body.insertAdjacentHTML('beforeend', '<p id=b style=\"width: 22px\"></p>');
        told.push(getComputedStyle(a).width, getComputedStyle(b).width === '22px')</script>";
    let mut p = shown_with(Options::default(), body, "").0;
    assert_eq!(told(&mut p), "11px false");
}

#[test]
fn a_word_of_the_day_taken_by_a_tag_left_open_does_not_count() {
    let body = "<script nonce=n1>var told = []</script>
        <script src='data:text/javascript,told.push(1)' x='<script' nonce=n1></script>
        <script nonce=n1>told.push('own')</script>";
    let mut p = page_with("script-src 'nonce-n1'", body);
    p.run(Duration::from_millis(100));
    assert_eq!(told(&mut p), "own");
}

#[test]
fn a_trusted_script_may_add_one_with_its_text_in_it() {
    let body = format!(
        "{START}<script nonce=n1>const add = t => {{ const s = document.createElement('script');
        s.textContent = t; document.body.append(s) }}; add(\"told.push('added')\")</script>
        <script>told.push('parsed')</script>"
    );
    for (rules, ran) in [
        ("script-src 'nonce-n1' 'strict-dynamic'", "added"),
        ("script-src 'nonce-n1'", ""),
    ] {
        assert_eq!(told(&mut page_with(rules, &body)), ran, "{rules}");
    }
}

#[test]
fn a_server_can_put_its_own_page_into_a_sandbox() {
    let body = "<p id=p>x</p><script>p.textContent = 'ran ' + origin</script>";
    let text = |rules: &str| {
        let mut p = page_with(rules, body);
        let n = p.page().doc();
        p.page().dom.text_of(n).to_str().trim().to_string()
    };
    assert!(text("sandbox allow-scripts").starts_with("ran null"));
    assert!(text("sandbox allow-scripts allow-same-origin").starts_with("ran https://example.com"));
    assert!(text("sandbox").starts_with("x"));
}

#[test]
fn a_page_that_is_all_in_its_address_has_nothing_of_its_own() {
    let own = Url::parse("data:text/html,x", None);
    let p = Policy::read("img-src 'self'", own.as_ref()).unwrap();
    let list = p.list(What::Picture.names()).unwrap();
    let to = Url::parse("data:image/gif,x", None).unwrap();
    assert!(!p.names(list, &to, false));
}

#[test]
fn what_makes_functions_of_texts_asks_the_policies_of_the_page() {
    let body = format!(
        "{START}<script nonce=n1>
        const tried = f => {{ try {{ return f() }} catch (e) {{ return e.name }} }};
        told.push(tried(() => eval('1 + 1')), tried(() => new Function('return 5')()));
        const p = trustedTypes.createPolicy('a', {{ createScript: s => s }});
        told.push(tried(() => eval(p.createScript('1 + 2'))));
        told.push(tried(() => trustedTypes.createPolicy('b', {{}}).name));
        trustedTypes.createPolicy('default', {{ createScript: s => s.includes('6') ? s : null }});
        told.push(tried(() => eval('6')), tried(() => eval('7')))</script>"
    );
    let rules = "script-src 'nonce-n1' 'unsafe-eval'; trusted-types a default; \
        require-trusted-types-for 'script'";
    let mut p = page_with(rules, &body);
    assert_eq!(told(&mut p), "EvalError EvalError 3 TypeError 6 EvalError");
}

#[test]
fn where_a_page_lets_servers_lead_is_the_same_after_it_was_written_and_read() {
    let own = Url::parse("https://news.example/a", None);
    let of = |list: &str| {
        let policy = Policy {
            own: own.clone(),
            ..Policy::default()
        };
        let list = list.split(' ').filter_map(super::source).collect();
        super::Ways(Some(std::sync::Arc::new(vec![(policy, list)])))
    };
    let to = [
        "https://news.example/b",
        "https://a.pictures.example/b",
        "https://pictures.example:8443/b",
        "http://other.example/b",
        "wss://other.example/b",
    ];
    for list in [
        "'self' https://*.pictures.example/a/",
        "pictures.example:8443 'nonce-n1'",
        "https://pictures.example:* http://*",
        "wss:",
        "*",
        "'none'",
    ] {
        let ways = of(list);
        let again = super::Ways::read(ways.written());
        let lead = |ways: &super::Ways| to.map(|u| ways.lead_to(&Url::parse(u, None).unwrap()));
        assert_eq!(lead(&again), lead(&ways), "{list}");
    }
    assert!(super::Ways::default().written().is_empty());
    assert!(super::Ways::read(Vec::new()).lead_to(&own.unwrap()));
    assert!(!super::Ways::read(vec![Default::default()]).lead_to(&Url::parse(to[0], None).unwrap()));
}

/// A server that leads whoever asks it to an open line of another.
#[derive(Default)]
struct Leads(Vec<(u64, Arrival)>);
impl Net for Leads {
    fn start(&mut self, id: u64, request: Request) {
        let next = Url::parse("http://open.example/a.png", None).unwrap();
        let head = Head {
            status: 200,
            url: request.led_to(next).href(),
            ..Head::default()
        };
        self.0
            .extend([(id, Arrival::Head(head)), (id, Arrival::Done)]);
    }
    fn cancel(&mut self, id: u64) {
        self.0.retain(|r| r.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        (!self.0.is_empty()).then(|| self.0.remove(0))
    }
    fn busy(&self) -> bool {
        !self.0.is_empty()
    }
}
#[test]
fn a_rule_that_only_tells_hears_of_an_open_line_that_gave_way_to_a_safe_one() {
    let told_by = |wish: &str| {
        let headers = [
            ("Content-Security-Policy-Report-Only", "img-src https:"),
            ("Content-Security-Policy", wish),
        ];
        let options = Options {
            headers: headers.map(|h| (h.0.into(), h.1.into())).to_vec(),
            ..Options::default()
        };
        let net = Box::new(Leads::default());
        let mut p = LivePage::new("https://example.com/", options, net);
        p.read(&format!(
            "{LISTENS}<img src='https://pictures.example/a.png'>"
        ));
        p.end();
        p.run(Duration::from_millis(100));
        told(&mut p)
    };
    let told = "img-src|https://pictures.example/a.png|report||#document";
    assert_eq!(told_by("upgrade-insecure-requests"), told);
    // Nothing is held back by what was only told, and a rule that holds is
    // asked of the safe line.
    assert_eq!(told_by("upgrade-insecure-requests; img-src https:"), told);
}
