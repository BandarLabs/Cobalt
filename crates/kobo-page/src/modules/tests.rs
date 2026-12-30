//! What servers hear of who imports what.

use crate::net::{Arrival, Head, Net, Request};
use crate::{LivePage, Options};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

const HOME: &str = "https://a.test/dir/page";

/// Has a few files, and remembers what was asked for.
struct Host {
    files: Vec<(&'static str, &'static str, &'static str)>,
    asked: Rc<RefCell<Vec<Request>>>,
    ready: VecDeque<(u64, Arrival)>,
}
impl Net for Host {
    fn start(&mut self, id: u64, r: Request) {
        let file = self.files.iter().find(|f| r.url == f.0);
        let (status, text, policy) = file.map_or((404, "", ""), |f| (200, f.1, f.2));
        let kind = match r.url.rsplit('.').next() {
            Some("json") => "application/json",
            Some("css") => "text/css",
            Some("txt") => "text/plain",
            _ => "text/javascript",
        };
        let mut headers = vec![
            ("Content-Type".to_string(), kind.to_string()),
            (
                "Access-Control-Allow-Origin".into(),
                "https://a.test".into(),
            ),
            ("Access-Control-Allow-Credentials".into(), "true".into()),
        ];
        if !policy.is_empty() {
            headers.push(("Referrer-Policy".into(), policy.into()));
        }
        let head = Head {
            status,
            url: r.url.clone(),
            headers,
            ..Head::default()
        };
        self.ready.push_back((id, Arrival::Head(head)));
        self.ready.push_back((id, Arrival::Data(text.into())));
        self.ready.push_back((id, Arrival::Done));
        self.asked.borrow_mut().push(r);
    }
    fn cancel(&mut self, id: u64) {
        self.ready.retain(|x| x.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.ready.pop_front()
    }
    fn busy(&self) -> bool {
        !self.ready.is_empty()
    }
}
/// What a page has asked for, and what its variable `out` is in the end.
fn asked(
    html: &str,
    files: &[(&'static str, &'static str, &'static str)],
) -> (Vec<Request>, String) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let host = Host {
        files: files.to_vec(),
        asked: asked.clone(),
        ready: VecDeque::new(),
    };
    let mut p = LivePage::new(HOME, Options::default(), Box::new(host));
    p.read(&format!(
        "<!doctype html><script>var out = [];</script>{html}"
    ));
    p.end();
    p.run(Duration::from_millis(500));
    let out = p.eval("out.join(' ')").unwrap_or_else(|e| format!("{e:?}"));
    let all = asked.borrow().clone();
    (all, out)
}
#[track_caller]
fn one<'a>(all: &'a [Request], url: &str) -> &'a Request {
    let found = all.iter().find(|r| r.url == url);
    found.unwrap_or_else(|| panic!("nobody asked for {url}"))
}

#[test]
fn whom_a_script_element_lets_in_on_the_reader_goes_for_all_that_it_imports() {
    let files = [
        (
            "https://b.test/a.js",
            "import './b.js'; import('./c.js');",
            "",
        ),
        ("https://b.test/b.js", "", ""),
        ("https://b.test/c.js", "", ""),
    ];
    let names = ["a.js", "b.js", "c.js"].map(|n| format!("https://b.test/{n}"));
    let tag = "<script type=module src=https://b.test/a.js";
    let (all, _) = asked(
        &format!("{tag} crossorigin=use-credentials></script>"),
        &files,
    );
    assert!(names.iter().all(|n| one(&all, n).credentials));
    let (all, _) = asked(&format!("{tag}></script>"), &files);
    assert!(names.iter().all(|n| !one(&all, n).credentials));
}
#[test]
fn a_module_is_named_as_the_one_that_asks_for_what_it_imports() {
    let files = [
        ("https://a.test/a.js", "import './b.js';", ""),
        ("https://a.test/b.js", "import './c.js';", "no-referrer"),
        ("https://a.test/c.js", "", ""),
    ];
    let (all, _) = asked("<script type=module src=/a.js></script>", &files);
    let from = |name: &str| one(&all, &format!("https://a.test/{name}")).referrer();
    assert_eq!(from("a.js"), Some(HOME));
    assert_eq!(from("b.js"), Some("https://a.test/a.js"));
    assert_eq!(from("c.js"), None);
    let html = "<script type=module src=/a.js referrerpolicy=origin></script>";
    let (all, _) = asked(html, &files);
    assert_eq!(
        one(&all, "https://a.test/b.js").referrer(),
        Some("https://a.test/")
    );
}
#[test]
fn a_server_is_told_what_kind_of_module_is_welcome() {
    let files = [
        ("https://a.test/a.json", "[]", ""),
        ("https://a.test/a.css", "", ""),
        ("https://a.test/a.txt", "", ""),
    ];
    let html = "<script type=module>
        import '/a.json' with { type: 'json' };
        import '/a.css' with { type: 'css' };
        import '/a.txt' with { type: 'text' };
        </script>";
    let (all, _) = asked(html, &files);
    let accepts = |name: &str| {
        let r = one(&all, name);
        let of = r.headers.iter().find(|h| h.0 == "Accept");
        of.map(|h| h.1.clone()).unwrap_or_default()
    };
    assert_eq!(
        accepts("https://a.test/a.json"),
        "application/json,*/*;q=0.5"
    );
    assert_eq!(accepts("https://a.test/a.css"), "text/css,*/*;q=0.1");
    assert_eq!(accepts("https://a.test/a.txt"), "text/plain,*/*;q=0.5");
}
#[test]
fn a_file_of_another_site_cannot_import_by_a_name_that_would_give_it_away() {
    let files = [
        (
            "https://b.test/a.js",
            "import('./b.js').then(() => out.push('read'), () => out.push('not'));",
            "",
        ),
        ("https://b.test/b.js", "", ""),
    ];
    let (_, out) = asked("<script src=https://b.test/a.js></script>", &files);
    assert_eq!(out, "not");
    let html = "<script src=https://b.test/a.js crossorigin></script>";
    let (_, out) = asked(html, &files);
    assert_eq!(out, "read");
}
#[test]
fn a_script_starts_when_its_address_changes_after_it_could_not_run() {
    let files = [("https://a.test/b.js", "out.push('ran');", "")];
    let html = "<script>
        const s = document.createElement('script');
        s.type = 'none';
        s.src = '/a.js';
        document.head.append(s);
        s.type = '';
        s.src = '/b.js';
        </script>";
    let (all, out) = asked(html, &files);
    assert_eq!(out, "ran");
    assert!(all.iter().all(|r| r.url != "https://a.test/a.js"));
}
