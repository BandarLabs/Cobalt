//! On whose behalf something leaves the page. The cookies that go with it
//! depend on that, so each request passes here: [`Wire`](crate::net::Wire)
//! takes no other.

use crate::cookies::{Owner, Step};
use crate::net::Request;
use crate::page::Page;
use crate::windows::{realm_around, Origin, MAIN};
use kobo_dom::NodeId;
use kobo_js::RealmId;

/// A request that says who asks.
pub struct Signed(Request);
impl Signed {
    /// It goes without cookies, whoever asks.
    pub fn give_nothing(&mut self) {
        self.0.front.clear();
    }
    pub fn into_request(self) -> Request {
        self.0
    }
}

/// The origin that a window or worker acts for. Empty when it has none that
/// others could know.
pub fn origin(p: &Page, r: RealmId) -> String {
    match p.origin_of(r) {
        Some(Origin::Known(_)) => p.origin_of(r).map_or("", Origin::text).into(),
        _ => String::new(),
    }
}
/// The origins of a window and of all around it, up to the page in front.
/// `None` for a window whose frame has gone.
fn around(p: &Page, r: RealmId) -> Option<Vec<String>> {
    let mut r = r;
    let mut all = Vec::new();
    // As deep as frames can be, and a worker in each of them.
    for _ in 0..64 {
        all.push(origin(p, r));
        if let Some(maker) = crate::workers::maker_of(p, r) {
            r = maker;
            continue;
        }
        r = match crate::frame::frame_at(p, r) {
            _ if r == MAIN => return Some(all),
            Some(n) if crate::frame::popup::of(p, n).is_some() => return Some(all),
            Some(n) => realm_around(p, n),
            None => return None,
        };
    }
    None
}
/// The origin of the page in front of a window. Empty when something from
/// another site is in between, or is the window itself: what is asked for there
/// counts as asked for from elsewhere, whoever it is asked of.
pub fn front(p: &Page, r: RealmId) -> String {
    let all = around(p, r).unwrap_or_default();
    let top = all.last().cloned().unwrap_or_default();
    let owner = Owner::at(&top);
    match owner.is_some() && all.iter().all(|o| Owner::at(o) == owner) {
        true => top,
        false => String::new(),
    }
}
/// Under which name something is kept for an origin in a window. One that is
/// in a frame of another site has a place of its own there, so that nobody is
/// known again from one site to the next: behind its origin stands `^` and the
/// site in front.
pub fn kept_for(p: &Page, r: RealmId, origin: String) -> String {
    let Some(all) = around(p, r) else {
        return origin + "^";
    };
    let top = all.last().cloned().unwrap_or_default();
    let owner = Owner::at(&top);
    if all
        .iter()
        .all(|o| *o == top || Owner::at(o) == owner && owner.is_some())
    {
        return origin;
    }
    format!("{origin}^{}", owner.map_or(String::new(), |o| o.site()))
}
/// Whether a window is from another site than the page in front of it.
pub fn is_stranger(p: &Page, r: RealmId) -> bool {
    front(p, r).is_empty()
}
/// Whether there is something from another site in the page.
pub fn has_strangers(p: &Page) -> bool {
    let mut all = crate::frame::documents(p);
    all.any(|d| is_stranger(p, p.realm_of_doc(d)))
}

impl Page {
    /// Signs something that the running window or worker wants.
    pub fn sign(&self, request: Request) -> Signed {
        self.sign_for(self.realm, request)
    }
    pub fn sign_for(&self, r: RealmId, mut request: Request) -> Signed {
        request.front = front(self, r);
        request.from = origin(self, r);
        self.tell_from(r, &mut request);
        Signed(request)
    }
    /// Says which page a picture, a script or a sheet is for. Servers that
    /// lend theirs to some pages only give nothing without it. What scripts
    /// fetch by themselves says it, or not, in its own way.
    fn tell_from(&self, r: RealmId, request: &mut Request) {
        let is_part = matches!(
            request.initiator,
            "img" | "css" | "script" | "link" | "track"
        );
        if !is_part || r != self.realm || crate::workers::maker_of(self, r).is_some() {
            return;
        }
        let Some(to) = crate::url::Url::parse(&request.url, None) else {
            return;
        };
        let policy = match request.policy {
            "" => self
                .document
                .map_or("", |doc| crate::fetch::policy::of_doc(self, doc)),
            own => own,
        };
        let own = crate::windows::address_in(self);
        if let Some(from) = crate::fetch::policy::referrer(policy, &own, &to) {
            request.headers.push(("Referer".into(), from));
        }
    }
    /// Signs a request for the page in a frame, or in a window of its own,
    /// where the window `from` sends it.
    pub fn sign_step(&self, n: NodeId, from: RealmId, mut request: Request) -> Signed {
        let own = crate::frame::popup::of(self, n).is_some();
        request.step = if own { Step::Page } else { Step::Frame };
        request.front = match own {
            true => String::new(),
            false => front(self, realm_around(self, n)),
        };
        request.from = origin(self, from);
        if request.method == "POST" {
            // Servers know by it a form that another site has made up.
            let from = match &*request.from {
                "" => "null",
                from => from,
            };
            request.headers.push(("Origin".into(), from.into()));
        }
        Signed(request)
    }
}

#[cfg(test)]
mod tests {
    use crate::live::{Frames, LivePage, Options};
    use crate::net::{Arrival, Head, Net, Request};
    use kobo_dom::Text;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Answers with what a page wants, and keeps who asked.
    #[derive(Default)]
    struct Web {
        ready: Vec<(u64, Arrival)>,
        asked: Rc<RefCell<Vec<Request>>>,
    }
    impl Net for Web {
        fn start(&mut self, id: u64, request: Request) {
            let body = match request.url.rsplit('/').next() {
                Some("frame") => "<img src=in-frame><iframe src=http://www.a.test/deep></iframe>",
                Some("deep") => "<img src=in-deep>",
                Some("store") => "<script>localStorage.a = 1; indexedDB.open('d')</script>",
                Some("worker") => "fetch('from-worker')",
                Some("again") if !self.asked.borrow().iter().any(|r| r.url == request.url) => {
                    "<script>location.reload()</script>"
                }
                _ => "",
            };
            let kind = match body.starts_with('<') {
                true => "text/html",
                false => "text/javascript",
            };
            let head = Head {
                status: 200,
                url: request.url.clone(),
                headers: vec![("Content-Type".into(), kind.into())],
                ..Head::default()
            };
            let all = [
                Arrival::Done,
                Arrival::Data(body.into()),
                Arrival::Head(head),
            ];
            self.ready.splice(0..0, all.map(|a| (id, a)));
            self.asked.borrow_mut().push(request);
        }
        fn cancel(&mut self, id: u64) {
            self.ready.retain(|x| x.0 != id);
        }
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            self.ready.pop()
        }
        fn busy(&self) -> bool {
            !self.ready.is_empty()
        }
    }
    const HOME: &str = "http://www.a.test/";
    /// What a page asks for, and which of it goes with the cookies of its site.
    fn asked(html: &str) -> Vec<(String, bool)> {
        let web = Web::default();
        let asked = web.asked.clone();
        let options = Options {
            frames: Frames::All,
            ..Options::default()
        };
        let mut p = LivePage::new(HOME, options, Box::new(web));
        p.read(html);
        p.end();
        p.run(Duration::from_secs(5));
        let mut jar = crate::cookies::Jar::new();
        jar.set(HOME, "a=1; Domain=a.test; Path=/", false);
        let all = asked.borrow();
        let all = all.iter().map(|r| {
            let name = r.url.split("//").nth(1).unwrap_or(&r.url);
            (
                name.to_string(),
                !jar.for_request(&r.url, &r.why()).is_empty(),
            )
        });
        all.collect()
    }
    #[track_caller]
    fn goes(html: &str, name: &str, with: bool) {
        let all = asked(html);
        assert!(all.contains(&(name.to_string(), with)), "{name} in {all:?}");
    }

    #[test]
    fn whatever_a_page_wants_of_its_own_site_goes_with_cookies() {
        goes("<img src=x>", "www.a.test/x", true);
        goes("<script src=x></script>", "www.a.test/x", true);
        goes(
            "<link rel=stylesheet href=//b.a.test/x>",
            "b.a.test/x",
            true,
        );
        goes("<iframe src=x></iframe>", "www.a.test/x", true);
        goes("<script>fetch('x')</script>", "www.a.test/x", true);
        goes(
            "<script>fetch('x', {credentials: 'omit'})</script>",
            "www.a.test/x",
            false,
        );
        goes(
            "<script>new Worker('worker')</script>",
            "www.a.test/worker",
            true,
        );
        goes(
            "<script>new Worker('worker')</script>",
            "www.a.test/from-worker",
            true,
        );
        goes(
            "<iframe srcdoc='<img src=x>'></iframe>",
            "www.a.test/x",
            true,
        );
    }
    #[test]
    fn a_server_is_told_which_page_its_files_are_for() {
        let told = |html: &str| {
            let web = Web::default();
            let asked = web.asked.clone();
            let mut p = LivePage::new(
                "http://www.a.test/x?y=1#z",
                Options::default(),
                Box::new(web),
            );
            p.read(html);
            p.end();
            p.run(Duration::from_secs(5));
            let all = asked.borrow();
            let from = |r: &Request| {
                let all: Vec<&str> = { r.headers.iter() }
                    .filter(|h| h.0 == "Referer")
                    .map(|h| &*h.1)
                    .collect();
                all.join("+")
            };
            all.iter().map(from).collect::<Vec<_>>().join(" ")
        };
        let whole = "http://www.a.test/x?y=1";
        let site = "http://www.a.test/";
        assert_eq!(told("<img src=/a>"), whole);
        assert_eq!(told("<img src=http://b.test/a>"), site);
        assert_eq!(told("<script src=http://b.test/a></script>"), site);
        assert_eq!(told("<link rel=stylesheet href=http://b.test/a>"), site);
        assert_eq!(told("<img src=/a referrerpolicy=no-referrer>"), "");
        assert_eq!(
            told("<meta name=referrer content=no-referrer><img src=/a>"),
            ""
        );
        assert_eq!(
            told("<script>fetch('/a', {referrerPolicy: 'no-referrer'})</script>"),
            ""
        );
        assert_eq!(told("<script>fetch('/a')</script>"), whole);
    }
    #[test]
    fn a_frame_of_another_site_and_all_in_it_go_without() {
        let html = "<img src=own><iframe src=http://b.test/frame></iframe>";
        goes(html, "www.a.test/own", true);
        goes(html, "b.test/in-frame", false);
        // It belongs to the page's own site, but somebody else has put it there.
        goes(html, "www.a.test/deep", false);
        goes(html, "www.a.test/in-deep", false);
    }
    /// Writes down under which names something is kept.
    #[derive(Default)]
    struct Names(Rc<RefCell<Vec<String>>>);
    impl crate::shell::Shell for Names {
        fn stored(&mut self, _: bool, origin: &str) -> Vec<(Text, Text)> {
            self.0.borrow_mut().push(format!("store {origin}"));
            Vec::new()
        }
        fn databases(&mut self, origin: &str) -> Vec<(Text, Vec<u8>)> {
            self.0.borrow_mut().push(format!("databases {origin}"));
            Vec::new()
        }
    }
    #[test]
    fn what_a_frame_of_another_site_keeps_is_kept_apart_for_each_page_around_it() {
        let kept = |html: &str| {
            let options = Options {
                frames: Frames::All,
                ..Options::default()
            };
            let mut p = LivePage::new(HOME, options, Box::<Web>::default());
            let names = Names::default();
            let all = names.0.clone();
            crate::shell::set_shell(&mut p.vm, Box::new(names));
            p.read(html);
            p.end();
            p.run(Duration::from_secs(5));
            let all = all.borrow().clone();
            all
        };
        let own = ["store http://b.a.test", "databases http://b.a.test"];
        assert_eq!(kept("<iframe src=http://b.a.test/store></iframe>"), own);
        let others = [
            "store http://b.test^http://a.test",
            "databases http://b.test^http://a.test",
        ];
        assert_eq!(kept("<iframe src=http://b.test/store></iframe>"), others);
    }
    #[test]
    fn a_page_in_a_sandbox_is_nobodys() {
        goes(
            "<iframe sandbox srcdoc='<img src=x>'></iframe>",
            "www.a.test/x",
            false,
        );
        goes(
            "<iframe sandbox src=deep></iframe>",
            "www.a.test/in-deep",
            false,
        );
    }
    #[test]
    fn a_window_that_loads_itself_again_asks_for_itself() {
        let web = Web::default();
        let all = web.asked.clone();
        let options = Options {
            frames: Frames::All,
            popups: true,
            ..Options::default()
        };
        let mut p = LivePage::new(HOME, options, Box::new(web));
        p.read("<script>open('http://b.test/again')</script>");
        p.end();
        p.run(Duration::from_secs(5));
        let all = all.borrow();
        let all = all.iter().filter(|r| r.url.ends_with("/again"));
        let from: Vec<&str> = all.map(|r| &*r.from).collect();
        assert_eq!(from, ["http://www.a.test", "http://b.test"]);
    }
    #[test]
    fn a_step_says_who_wants_it() {
        let web = Box::<Web>::default();
        let mut p = LivePage::new(HOME, Options::default(), web);
        p.read("<a href=http://b.test/ id=a>there</a>");
        p.end();
        let _ = p.eval("a.click()");
        p.run(Duration::from_secs(5));
        let asks = p.asks();
        let to = asks.iter().find_map(|a| match a {
            crate::ask::Ask::Go(to) => Some(to),
            _ => None,
        });
        let to = to.expect("the link leads somewhere");
        assert_eq!(to.from, "http://www.a.test");
        let mut jar = crate::cookies::Jar::new();
        jar.set("http://b.test/", "a=1; SameSite=Strict", false);
        jar.set("http://b.test/", "b=1", false);
        assert_eq!(jar.for_request(&to.url, &to.why()), "b=1");
    }
}
