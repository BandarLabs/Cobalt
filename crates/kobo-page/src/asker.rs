//! On whose behalf something leaves the page. The cookies that go with it
//! depend on that, so each request passes here: [`Wire`](crate::net::Wire)
//! takes no other.

use crate::cookies::{Owner, Step};
use crate::csp::{what_for, Ways};
use crate::embedding::Embeds;
use crate::net::{Mode, Request};
use crate::page::Page;
use crate::url::Url;
use crate::windows::{realm_around, Origin, MAIN};
use kobo_dom::NodeId;
use kobo_js::RealmId;

/// A request that says who asks.
pub struct Signed {
    request: Request,
    /// The service worker that is asked before the network is.
    #[cfg(feature = "offline")]
    by: Option<crate::net::By>,
    #[cfg(feature = "offline")]
    way: Option<crate::net::Way>,
}
impl Signed {
    fn new(request: Request) -> Signed {
        Signed {
            request,
            #[cfg(feature = "offline")]
            by: None,
            #[cfg(feature = "offline")]
            way: None,
        }
    }
    /// Which of the pages here asks is not known. So it goes without cookies,
    /// and what others lend to some pages only is not held against the wrong one.
    pub fn is_for_somebody(&mut self) {
        self.request.front.clear();
        self.request.is_for_somebody = true;
        #[cfg(feature = "offline")]
        {
            self.by = None;
        }
    }
    /// The window that wants it has gone, and another one sees it through. It is
    /// still for the origin that began it.
    pub fn acts_for(&mut self, origin: &str) {
        let r = &mut self.request;
        if r.from != origin {
            r.sent_on |= Owner::at(origin).is_none() || Owner::at(origin) != Owner::at(&r.from);
            r.from = origin.into();
        }
    }
    pub fn into_request(self) -> Request {
        self.request
    }
    /// Goes to this service worker first or to none, whoever serves the page.
    #[cfg(feature = "offline")]
    pub fn asks(mut self, by: Option<crate::net::By>) -> Signed {
        self.by = by;
        self
    }
    #[cfg(feature = "offline")]
    pub fn into_parts(self) -> (Request, Option<crate::net::By>, Option<crate::net::Way>) {
        (self.request, self.by, self.way)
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
/// The next window out from one: the one its frame stands in, or whoever has
/// made it when it is a worker. `None` for a page in front, and an error for a
/// window whose frame has gone.
fn outside(p: &Page, r: RealmId) -> Result<Option<RealmId>, ()> {
    #[cfg(feature = "offline")]
    if own_key(p, r).is_some() {
        return Ok(None);
    }
    if let Some(maker) = crate::workers::maker_of(p, r) {
        return Ok(Some(maker));
    }
    #[cfg(feature = "sound")]
    if let Some(owner) = crate::audio::owner_of(p, r) {
        return Ok(Some(owner));
    }
    match crate::frame::frame_at(p, r) {
        _ if r == MAIN => Ok(None),
        Some(n) if crate::frame::popup::of(p, n).is_some() => Ok(None),
        Some(n) => Ok(Some(realm_around(p, n))),
        None => Err(()),
    }
}
/// A service worker belongs to no window. What it keeps, and whether it stands
/// inside of another site, is as it was for the page that has registered it.
#[cfg(feature = "offline")]
use crate::offline::registry::key_at as own_key;
/// As deep as frames can be, and a worker in each of them.
const DEEPEST: usize = 64;
/// A window and all around it, as far as they are still there.
pub fn realms_around(p: &Page, r: RealmId) -> Vec<RealmId> {
    let mut all = vec![r];
    while let (Ok(Some(next)), true) = (outside(p, all[all.len() - 1]), all.len() < DEEPEST) {
        all.push(next);
    }
    all
}
/// The origins of a window and of all around it, up to the page in front.
/// `None` for a window whose frame has gone.
fn around(p: &Page, r: RealmId) -> Option<Vec<String>> {
    let all = realms_around(p, r);
    let is_whole = outside(p, *all.last()?) == Ok(None);
    is_whole.then(|| all.into_iter().map(|r| origin(p, r)).collect())
}
/// The origin of the page in front of a window. Empty when something from
/// another site is in between, or is the window itself: what is asked for there
/// counts as asked for from elsewhere, whoever it is asked of.
pub fn front(p: &Page, r: RealmId) -> String {
    #[cfg(feature = "offline")]
    if own_key(p, r).is_some_and(|key| key.contains('^')) {
        return String::new();
    }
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
    #[cfg(feature = "offline")]
    if let Some((_, site)) = own_key(p, r).and_then(|key| key.split_once('^')) {
        return format!("{origin}^{site}");
    }
    kept_among(around(p, r), origin)
}
/// The same for a page of an origin that is to be shown in a frame of a window.
pub fn kept_inside(p: &Page, r: RealmId, origin: String) -> String {
    let all = around(p, r).map(|mut all| {
        all.insert(0, origin.clone());
        all
    });
    kept_among(all, origin)
}
fn kept_among(all: Option<Vec<String>>, origin: String) -> String {
    let Some(all) = all else {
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
/// Signs a request of a site for one of its service workers, which no window
/// asks for. `key` is what [`kept_for`] gave for the site.
#[cfg(feature = "offline")]
pub fn sign_as(key: &str, mut request: Request) -> Signed {
    let own = key.split('^').next().unwrap_or("");
    request.from = own.into();
    if !key.contains('^') {
        request.front = own.into();
    }
    request.is_safe = own.starts_with("https:");
    if let Some(to) = Url::parse(&request.url, None) {
        request.say_from(&to);
    }
    request.introduce();
    Signed::new(request)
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
        if request.url.starts_with("blob:") {
            request.place = Some(crate::blob::place_of(self, r));
        }
        self.make_safe(r, &mut request);
        if let Some(doc) = self.doc_of(r) {
            // What a site is told of its own page goes by no rule, and neither
            // do the rules for fetching ahead that its server has named.
            if !matches!(request.dest, "report" | "speculationrules") {
                let ways = Ways::of(self, doc, what_for(request.dest));
                request.ways = std::mem::take(&mut request.ways).and(ways);
            }
            request.embeds = crate::csp::embeds(self, doc);
            request.tells = crate::embedding::told(self, doc).tells;
            // Another site that is not told who asks gives nothing that is only
            // for the reader.
            let is_foreign = crate::url::origin(&request.url) != request.from;
            if request.embeds == Embeds::Nameless && request.mode == Mode::NoCors && is_foreign {
                (request.credentials, request.includes) = (false, false);
            }
        }
        self.tell_from(r, &mut request);
        request.introduce();
        Signed {
            #[cfg(feature = "offline")]
            by: crate::offline::registry::asked_first(self, r, &request),
            ..Signed::new(request)
        }
    }
    /// Sees to it that a safe page asks nobody over an open line; see
    /// [`crate::safe`].
    fn make_safe(&self, r: RealmId, request: &mut Request) {
        let Some(url) = Url::parse(&request.url, None) else {
            return;
        };
        let is_shown = matches!(request.dest, "image" | "audio" | "video") && !request.is_choice;
        // Whoever is asked over a safe line may still send it on to an open one.
        request.is_safe = crate::safe::is_around(self, r);
        request.is_made_safe = crate::safe::is_made(self, r, &url, is_shown);
        if request.is_made_safe {
            request.watch_the_way();
        }
        if let Some(safe) = crate::safe::instead(self, r, &url, is_shown) {
            request.url = safe.href();
        } else if crate::safe::refuses(self, r, &url) {
            request.is_refused = true;
        }
    }
    /// Says which page something is for. Servers that lend theirs to some pages
    /// only give nothing without it. What scripts fetch by themselves says it,
    /// or not, in its own way.
    pub fn tell_from(&self, r: RealmId, request: &mut Request) {
        if request.is_own_affair || !request.url.starts_with("http") {
            return;
        }
        let (Some(to), Some(doc)) = (Url::parse(&request.url, None), self.doc_of(r)) else {
            return;
        };
        if request.policy.is_empty() {
            request.policy = crate::fetch::policy::of_doc(self, doc);
        }
        if request.told.is_empty() {
            request.told = crate::windows::spoken_of(self, doc);
        }
        request.say_from(&to);
    }
    /// Signs a request for a page that the reader may go to from the window
    /// `from`. It is what [`Page::sign_step`] would make of it then.
    pub fn sign_ahead(&self, from: RealmId, mut request: Request) -> Signed {
        request.step = Step::Page;
        request.mode = Mode::Navigate;
        request.dest = "document";
        request.front = String::new();
        request.from = origin(self, from);
        request.introduce();
        Signed::new(request)
    }
    /// Signs a request for the page in a frame, or in a window of its own,
    /// where the window `from` sends it.
    pub fn sign_step(&self, n: NodeId, from: RealmId, mut request: Request) -> Signed {
        // Only the site's own worker hears of the place in the page.
        #[cfg(feature = "offline")]
        let hash = match request.url.find('#') {
            Some(at) => request.url.split_off(at),
            None => String::new(),
        };
        let own = crate::frame::popup::of(self, n).is_some();
        request.step = if own { Step::Page } else { Step::Frame };
        request.mode = Mode::Navigate;
        request.dest = match self.dom.element(n).map(|e| &*e.name.local) {
            _ if own => "document",
            Some("frame") => "frame",
            Some("object") => "object",
            Some("embed") => "embed",
            _ => "iframe",
        };
        request.front = match own {
            true => String::new(),
            false => front(self, realm_around(self, n)),
        };
        request.from = origin(self, from);
        if !own {
            let maker = crate::url::origin(&request.url);
            if request.url.starts_with("blob:") && maker != "null" {
                request.place = Some(kept_inside(self, realm_around(self, n), maker));
            }
            self.make_safe(realm_around(self, n), &mut request);
            let doc = self.dom.node(n).doc;
            request.ways = Ways::of(self, doc, what_for(request.dest));
        }
        request.introduce();
        #[cfg(feature = "offline")]
        {
            let mut way = crate::frame::way_of(self, n, from, &request);
            if let Some(way) = &mut way {
                way.hash = hash;
            }
            Signed {
                by: way
                    .as_ref()
                    .and_then(|w| crate::offline::registry::asked_for_page(self, w)),
                way,
                request,
            }
        }
        #[cfg(not(feature = "offline"))]
        Signed::new(request)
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
    fn a_server_is_told_whether_somebody_has_pressed_what_sends_a_form() {
        let web = Web::default();
        let asked = web.asked.clone();
        let options = Options {
            frames: Frames::All,
            ..Options::default()
        };
        let mut p = LivePage::new(HOME, options, Box::new(web));
        let form = |to: &str| format!("<form target=f action={to}><button></button></form>");
        p.read(&format!(
            "<iframe name=f></iframe>{}{}",
            form("by-script"),
            form("by-hand")
        ));
        p.end();
        p.eval("document.forms[0][0].click()").unwrap();
        p.run(Duration::from_secs(1));
        let doc = crate::page::page(&mut p.vm).doc();
        let dom = &crate::page::page(&mut p.vm).dom;
        let button = kobo_dom::local_name!("button");
        let button = dom.descendants(doc).filter(|&n| dom.is_html(n, &button));
        let button = button.last().unwrap();
        crate::ui::click(&mut p.vm, button, (0.0, 0.0)).unwrap();
        p.run(Duration::from_secs(1));
        let asked = asked.borrow();
        let is_by_reader = |name: &str| {
            let r = asked.iter().find(|r| r.url.contains(name));
            r.map(|r| r.by_reader)
        };
        assert_eq!(is_by_reader("by-script"), Some(false));
        assert_eq!(is_by_reader("by-hand"), Some(true));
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
        // Of several, the one that was changed last counts.
        let changed = "<meta name=referrer content=no-referrer id=first>
            <meta name=referrer content=origin>
            <script>first.content = 'unsafe-url'; fetch('http://b.test/a')</script>";
        assert_eq!(told(changed), whole);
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
    #[test]
    fn a_safe_page_asks_for_its_pictures_over_a_safe_line_and_for_nothing_else_over_an_open_one() {
        let web = Web::default();
        let asked = web.asked.clone();
        let mut p = LivePage::new("https://www.a.test/", Options::default(), Box::new(web));
        p.read("<img src=http://b.test/a.png><script src=http://b.test/b.js></script>");
        p.end();
        p.run(Duration::from_secs(5));
        let all: Vec<String> = asked.borrow().iter().map(|r| r.url.clone()).collect();
        assert_eq!(all, ["https://b.test/a.png"]);
    }
}
