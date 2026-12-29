//! What a site keeps in its caches and what its service workers may do.

use crate::live::Frames;
use crate::net::{Arrival, Head, Net, Request};
use crate::shell::{set_shell, Change, Kept, Memory, Shell};
use crate::{LivePage, Options};
use kobo_dom::Text;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// An address, lines of a head with the status in front, and what is there.
pub type File = (&'static str, &'static str, &'static str);
pub type Asked = Rc<RefCell<Vec<Request>>>;

/// Answers with these files and writes down what it was asked for.
struct Files {
    all: Rc<RefCell<Vec<File>>>,
    asked: Asked,
    ready: VecDeque<(u64, Arrival)>,
}
impl Net for Files {
    fn start(&mut self, id: u64, request: Request) {
        let all = self.all.borrow();
        let bare = request.url.split('?').next().unwrap_or("");
        let named = |u: &str| all.iter().find(|f| f.0 == u).copied();
        let missing = ("", "404", "");
        let file = named(&request.url).or(named(bare)).unwrap_or(missing);
        let mut lines = file.1.split('\n');
        let status = lines.next().and_then(|s| s.parse().ok()).unwrap_or(200);
        let headers = lines.filter_map(|l| l.split_once(": "));
        let head = Head {
            status,
            url: request.url.clone(),
            headers: headers.map(|h| (h.0.into(), h.1.into())).collect(),
            ..Head::default()
        };
        drop(all);
        self.asked.borrow_mut().push(request);
        self.ready.push_back((id, Arrival::Head(head)));
        let body = Arrival::Data(file.2.as_bytes().to_vec());
        self.ready.push_back((id, body));
        self.ready.push_back((id, Arrival::Done));
    }
    fn cancel(&mut self, id: u64) {
        self.ready.retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.ready.pop_front()
    }
    fn busy(&self) -> bool {
        !self.ready.is_empty()
    }
}

/// Keeps what pages give it from one to the next.
#[derive(Clone, Default)]
pub struct Disk(pub Rc<RefCell<Memory>>);
impl Shell for Disk {
    fn databases(&mut self, origin: &str) -> Vec<(Text, Vec<u8>)> {
        self.0.borrow().databases(origin)
    }
    fn records(&mut self, origin: &str, database: &Text) -> Vec<(u32, Vec<u8>)> {
        self.0.borrow().records(origin, database)
    }
    fn record(&mut self, o: &str, database: &Text, store: u32, key: &[u8]) -> Option<Vec<u8>> {
        self.0.borrow_mut().record(o, database, store, key)
    }
    fn keep(&mut self, origin: &str, database: &Text, changes: &[Change]) -> Kept {
        self.0.borrow_mut().keep(origin, database, changes)
    }
}

/// A server and the program around the pages that are opened there.
#[derive(Default)]
pub struct World {
    pub files: Rc<RefCell<Vec<File>>>,
    pub asked: Asked,
    pub disk: Option<Disk>,
}
const START: &str = "<!DOCTYPE html><script>
    var log = [];
    const say = (...x) => log.push(x.join(' '));
    const name = async f => { try { await f(); return 'fine'; } catch (e) { return e.name; } };
</script>";
impl World {
    pub fn new(files: &[File]) -> World {
        World {
            files: Rc::new(RefCell::new(files.to_vec())),
            ..World::default()
        }
    }
    pub fn open(&self, url: &str) -> LivePage {
        self.open_with(url, "", Vec::new())
    }
    pub fn open_with(&self, url: &str, html: &str, headers: Vec<(String, String)>) -> LivePage {
        let net = Files {
            all: self.files.clone(),
            asked: self.asked.clone(),
            ready: VecDeque::new(),
        };
        let options = Options {
            headers,
            frames: Frames::All,
            ..Options::default()
        };
        let mut p = LivePage::new(url, options, Box::new(net));
        if let Some(d) = &self.disk {
            set_shell(&mut p.vm, Box::new(d.clone()));
        }
        p.read(START);
        p.read(html);
        p.end();
        p.run(Duration::from_secs(5));
        p
    }
    /// The addresses that were asked for since the last time.
    pub fn urls(&self) -> Vec<String> {
        self.asked.borrow_mut().drain(..).map(|r| r.url).collect()
    }
}
/// What the script says once everything it started is over.
#[track_caller]
pub fn heard(p: &mut LivePage, script: &str) -> String {
    let script = format!(
        "log = []; (async () => {{ {script} }})().catch(e => say('threw', e.name, e.message))"
    );
    p.eval(&script).unwrap();
    p.run(Duration::from_secs(10));
    p.eval("log.join('; ')").unwrap()
}

const SITE: &str = "https://example.com/";

#[test]
fn an_answer_is_found_again_by_its_request() {
    let w = World::new(&[(
        "https://example.com/a",
        "200\nvary: x-size\ncontent-type: text/plain",
        "text of a",
    )]);
    let mut p = w.open(SITE);
    let script = "const c = await caches.open('one');
        await c.add(new Request('/a?q', {headers: {'x-size': 'big'}}));
        const at = async (r, o) => { const m = await c.match(r, o); say(m && await m.text()); };
        await at('/a?q');
        await at('/a?q', {ignoreVary: true});
        await at(new Request('/a?q', {headers: {'x-size': 'big'}}));
        await at(new Request('/a?w', {headers: {'x-size': 'big'}}), {ignoreSearch: true});
        await at(new Request('/a?q', {method: 'HEAD'}), {ignoreMethod: true, ignoreVary: true});
        say((await c.keys()).map(r => r.url), await c.delete('/a', {ignoreSearch: true}));
        say(await c.delete('/a', {ignoreSearch: true, ignoreVary: true}), (await c.keys()).length);
        say(await caches.has('one'), await caches.delete('one'), await caches.keys());";
    let want = "; text of a; text of a; text of a; text of a; \
        https://example.com/a?q false; true 0; true true ";
    assert_eq!(heard(&mut p, script), want);
}
#[test]
fn nothing_shows_what_a_kept_answer_of_another_site_holds() {
    let w = World::new(&[(
        "https://example.org/x",
        "206\nsecret: yes\nvary: *",
        "their text",
    )]);
    let mut w = w;
    w.disk = Some(Disk::default());
    let look = "const m = await (await caches.open('one')).match('https://example.org/x');
        for (const r of [m, m.clone()])
            say(r.type, r.status, r.url, [...r.headers].length, r.body, (await r.text()).length);";
    let mut p = w.open(SITE);
    let put = "const r = await fetch('https://example.org/x', {mode: 'no-cors'});
        await (await caches.open('one')).put('https://example.org/x', r);";
    let want = "opaque 0  0  0; opaque 0  0  0";
    assert_eq!(heard(&mut p, &format!("{put}{look}")), want);
    // The next page has it from the program, and sees no more of it.
    let mut p = w.open(SITE);
    assert_eq!(heard(&mut p, look), want);
    let disk = w.disk.as_ref().unwrap().0.borrow();
    let kept = disk.records.values().next().expect("the entry");
    assert_eq!(kept.1, b"their text");
}
#[test]
fn what_an_answer_of_another_site_counts_for_does_not_tell_its_length() {
    let files = [
        ("https://example.org/x", "200", "a"),
        ("https://example.org/y", "200", "aaaaaaaaaaaaaaaaaaaaaaaa"),
    ];
    let sizes = |_| {
        let w = World::new(&files);
        let mut p = w.open(SITE);
        let script = "const c = await caches.open('c');
            for (const u of ['x', 'y'])
                await c.put('/' + u, await fetch('https://example.org/' + u, {mode: 'no-cors'}));";
        assert_eq!(heard(&mut p, script), "");
        super::shelf::used(&mut p.vm, "https://example.com")
    };
    let all: std::collections::HashSet<usize> = (0..4).map(sizes).collect();
    assert!(all.len() > 1, "the same each time: {all:?}");
}
#[test]
fn caches_and_databases_share_what_an_origin_may_keep() {
    let mut p = World::default().open(SITE);
    let script = "const c = await caches.open('one'), big = 'x'.repeat(4 << 20);
        await c.put('/a', new Response(big));
        say(await name(() => c.put('/b', new Response(big + big))));
        say((await c.keys()).length);
        const r = indexedDB.open('d', 1);
        r.onupgradeneeded = () => r.result.createObjectStore('s');
        await new Promise(y => r.onsuccess = y);
        const put = x => new Promise(y => {
            const t = r.result.transaction('s', 'readwrite');
            t.oncomplete = () => y('fine');
            t.onabort = () => y(t.error.name);
            t.objectStore('s').put(x, 1);
        });
        say(await put(big));
        say(await put(big + big));
        say(await name(() => c.put('/b', new Response(big))));
        say(await caches.delete('one'), await put(big + big));";
    let full = "QuotaExceededError";
    let want = format!("{full}; 1; fine; {full}; {full}; true fine");
    assert_eq!(heard(&mut p, script), want);
}
#[test]
fn caches_last_from_one_page_to_the_next_and_are_no_databases() {
    let w = World {
        disk: Some(Disk::default()),
        ..World::default()
    };
    let mut p = w.open(SITE);
    let script = "for (const n of ['b', 'a', 'c']) await caches.open(n);
        const c = await caches.open('a');
        await c.put('/1', new Response('one', {headers: {x: 'y'}, status: 201}));
        await c.put('/2', new Response('two'));
        await c.put('/2', new Response('three'));
        await caches.delete('c');
        say((await indexedDB.databases()).length);
        say(await name(() => indexedDB.open('\\0offline cache 0')));";
    assert_eq!(heard(&mut p, script), "0; TypeError");
    let mut p = w.open(SITE);
    let script = "say(await caches.keys(), (await indexedDB.databases()).length);
        const c = await caches.open('a'), r = await c.match('/1');
        say((await c.keys()).map(r => r.url), r.status, r.headers.get('x'), await r.text());
        say(await (await caches.match('/2')).text());
        await caches.delete('a'); say(await (await c.match('/2')).text());";
    let want = "b,a 0; https://example.com/1,https://example.com/2 201 y one; three; three";
    assert_eq!(heard(&mut p, script), want);
    assert_eq!(w.disk.as_ref().unwrap().0.borrow().records.len(), 0);
}
#[test]
fn only_safe_pages_with_an_origin_of_their_own_have_caches() {
    let mut p = World::default().open("http://example.com/");
    assert_eq!(
        heard(&mut p, "say(typeof caches, typeof Cache)"),
        "undefined undefined"
    );
    let w = World::default();
    let frame = "<iframe sandbox='allow-scripts' srcdoc=\"<script>
        caches.open('a').catch(e => parent.postMessage(e.name, '*'))</script>\"></iframe>
        <script>onmessage = e => window.got = e.data</script>";
    let mut p = w.open_with(SITE, frame, Vec::new());
    assert_eq!(p.eval("window.got").as_deref(), Ok("SecurityError"));
}
#[test]
fn a_frame_of_another_site_has_caches_of_its_own() {
    let w = World::new(&[(
        "https://example.org/f",
        "200\ncontent-type: text/html",
        "<script>caches.keys().then(async k => {
            await caches.open('theirs'); parent.postMessage(k.join(), '*'); })</script>",
    )]);
    let mut w = w;
    w.disk = Some(Disk::default());
    let mut p = w.open("https://example.org/");
    assert_eq!(heard(&mut p, "await caches.open('own')"), "");
    let frame = "<iframe src='https://example.org/f'></iframe>
        <script>onmessage = e => window.got = 'has ' + e.data</script>";
    let mut p = w.open_with(SITE, frame, Vec::new());
    assert_eq!(p.eval("got").as_deref(), Ok("has "));
    let mut p = w.open("https://example.org/");
    assert_eq!(heard(&mut p, "say(await caches.keys())"), "own");
}
