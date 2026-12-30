//! What a page needs an answer to from the program that shows it: questions to
//! the reader, and whatever must outlive the page. Requests that a script does
//! not wait for are in [`crate::ask`].

use crate::cookies::Jar;
use crate::page::{page, Part};
use kobo_dom::Text;
use kobo_js::Vm;
use std::any::Any;
use std::collections::BTreeMap;

pub trait Shell {
    fn alert(&mut self, _message: &str) {}
    fn confirm(&mut self, _message: &str) -> bool {
        false
    }
    fn prompt(&mut self, _message: &str, _preset: &str) -> Option<String> {
        None
    }

    /// Cookies for an address, as `document.cookie` shows them.
    fn cookies(&mut self, _url: &str) -> String {
        String::new()
    }
    /// A cookie from a script, written as in a `Set-Cookie` header.
    fn set_cookie(&mut self, _url: &str, _line: &str) {}

    // What follows is kept under a name, which is the origin. For a frame of
    // another site there is more behind it: `^` and the site of the page in
    // front. The program only has to keep apart what has other names.

    /// What an origin has put into `localStorage` or, for this tab only, into
    /// `sessionStorage`. Asked for once.
    fn stored(&mut self, _session: bool, _origin: &str) -> Vec<(Text, Text)> {
        Vec::new()
    }
    /// Whether an entry can be kept as long as the page may expect. If not, the
    /// script hears that its storage is full, and what was there stays: it can
    /// do something about that now, and nothing once the next visit finds the
    /// entry gone.
    fn has_room(&mut self, _session: bool, _origin: &str, _key: &Text, _value: &Text) -> bool {
        true
    }
    /// One entry of it is new, or gone when there is no value. Without a key
    /// all of them are gone.
    fn store(&mut self, _session: bool, _origin: &str, _key: Option<&Text>, _value: Option<&Text>) {
    }

    /// Whether this program makes the connections that [`crate::ask::Socket`]
    /// asks for.
    fn sockets(&mut self) -> bool {
        false
    }

    /// Whether this program plays what [`crate::ask::Ask::Sound`] asks for.
    fn sound(&mut self) -> bool {
        false
    }
    /// Whether this program shows films, where the scene has
    /// [`kobo_paint::scene::Brush::Film`]. It plays several things at a time
    /// then, sound as well, each as loud and as fast as the page wants.
    fn films(&mut self) -> bool {
        false
    }

    /// Whether somebody draws what the `WebGL` of a page asks for.
    #[cfg(feature = "gl")]
    fn draws_for_pages(&mut self) -> bool {
        false
    }
    /// Whether [`Shell::shows_drawing`] does anything.
    #[cfg(feature = "gl")]
    fn shows_drawings(&mut self) -> bool {
        false
    }
    /// Shows this piece of shared memory in the hole that the page leaves for
    /// this canvas. `is_whole` is for one that nothing is seen through.
    #[cfg(feature = "gl")]
    fn shows_drawing(&mut self, _node: u32, _surface: u32, _size: [u32; 2], _is_whole: bool) {}
    /// Has these commands done, which are written as [`crate::webgl::ops`]
    /// says. If something is asked in them, the answers come back, and nothing
    /// otherwise. `None` when nobody draws any more.
    #[cfg(feature = "gl")]
    fn draws(&mut self, _commands: &[u8], _asks: bool) -> Option<Vec<u8>> {
        None
    }

    /// Whether something of a page may fill the whole screen. That is refused
    /// unless a program says that there is a way back from it, as a reader
    /// without a keyboard has no key to leave it with.
    fn may_fill(&mut self) -> bool {
        false
    }
    /// Something does so from now on, or no longer. It fills the view that the
    /// page has, so nothing has to be done for it. Who can give the page more
    /// room does so here. [`crate::whole::leave_all`] is the way back.
    fn fill(&mut self, _on: bool) {}

    /// Whether a page may put something on the clipboard. What it puts there
    /// comes with [`crate::ask::Ask::Copy`].
    fn may_write_clipboard(&mut self) -> Leave {
        Leave::AfterTouch
    }
    /// Whether a page may read what is on the clipboard, which is often not
    /// meant for it.
    fn may_read_clipboard(&mut self) -> Leave {
        Leave::Never
    }
    /// The text that is on the clipboard now, for a page that may read it. None
    /// when it is still what a page put there last.
    fn clipboard(&mut self) -> Option<String> {
        None
    }

    /// Whether something of a page may have the mouse to itself, so that nothing
    /// else can be pointed at. That is refused unless a program says that there
    /// is a way out of it. With `unadjusted` the page wants to hear how far the
    /// mouse went and not what the system makes of that for its arrow.
    fn may_lock(&mut self, _unadjusted: bool) -> bool {
        false
    }
    /// Something does so from now on, or no longer. The program hides the arrow
    /// and keeps it where it is, and tells of each move with a place that is as
    /// far from the last one as the mouse went. [`crate::pointer_lock::leave`]
    /// is the way out.
    fn lock(&mut self, _on: bool) {}

    /// The databases of an origin with their plans, which are bytes that mean
    /// something only to the page. Asked for once, and nothing else before it.
    fn databases(&mut self, _origin: &str) -> Vec<(Text, Vec<u8>)> {
        Vec::new()
    }
    /// The store and the head of every record of a database. Asked for when it
    /// is first opened.
    fn records(&mut self, _origin: &str, _database: &Text) -> Vec<(u32, Vec<u8>)> {
        Vec::new()
    }
    /// The value of one record, which is asked for each time it is needed.
    fn record(
        &mut self,
        _origin: &str,
        _database: &Text,
        _store: u32,
        _key: &[u8],
    ) -> Option<Vec<u8>> {
        None
    }
    /// What a transaction has changed: all of it is to be kept, or none.
    fn keep(&mut self, _origin: &str, _database: &Text, _changes: &[Change]) -> Kept {
        Kept::No
    }
}
/// What a program says to a page that wants to do something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leave {
    Never,
    /// While the person is doing something on the page.
    #[default]
    AfterTouch,
    /// The person has said yes to it for good.
    Always,
}
impl Leave {
    pub fn holds(self, touched: bool) -> bool {
        self == Leave::Always || self == Leave::AfterTouch && touched
    }
}
/// A step in what is kept of a database. The steps come in their order.
pub enum Change<'a> {
    /// The database has this plan now, and is made if it was not there.
    Plan(&'a [u8]),
    /// The database is gone with everything in it.
    Gone,
    /// A store is gone with its records.
    StoreGone(u32),
    /// A record is new or has changed. Without a value that is as it was.
    Record {
        store: u32,
        key: &'a [u8],
        head: &'a [u8],
        value: Option<&'a [u8]>,
    },
    RecordGone {
        store: u32,
        key: &'a [u8],
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Nowhere: the page has to remember it for as long as it lasts.
    No,
    Yes,
    /// There is no room for it, and nothing was changed.
    Full,
}

/// Databases that last as long as the program does, for one that has no better
/// place for them.
#[derive(Default)]
pub struct Memory {
    /// The plan of each, by its origin and its name.
    pub plans: BTreeMap<(String, Text), Vec<u8>>,
    /// Heads and values, by the database, the store and the key.
    pub records: BTreeMap<Place, (Vec<u8>, Vec<u8>)>,
    /// How often a value was read.
    pub read: usize,
    pub full: bool,
}
type Place = ((String, Text), u32, Vec<u8>);
impl Memory {
    pub fn databases(&self, origin: &str) -> Vec<(Text, Vec<u8>)> {
        let own = self.plans.iter().filter(|p| p.0 .0 == origin);
        own.map(|(at, p)| (at.1.clone(), p.clone())).collect()
    }
    pub fn records(&self, origin: &str, database: &Text) -> Vec<(u32, Vec<u8>)> {
        let of = |at: &Place| at.0 .0 == origin && at.0 .1 == *database;
        let own = self.records.iter().filter(|r| of(r.0));
        own.map(|(at, r)| (at.1, r.0.clone())).collect()
    }
    pub fn record(
        &mut self,
        origin: &str,
        database: &Text,
        store: u32,
        key: &[u8],
    ) -> Option<Vec<u8>> {
        self.read += 1;
        let at = ((origin.into(), database.clone()), store, key.to_vec());
        self.records.get(&at).map(|r| r.1.clone())
    }
    pub fn keep(&mut self, origin: &str, database: &Text, changes: &[Change]) -> Kept {
        if self.full {
            return Kept::Full;
        }
        let name = (origin.to_string(), database.clone());
        for c in changes {
            match *c {
                Change::Plan(p) => {
                    self.plans.insert(name.clone(), p.to_vec());
                }
                Change::Gone => {
                    self.plans.remove(&name);
                    self.records.retain(|at, _| at.0 != name);
                }
                Change::StoreGone(s) => self.records.retain(|at, _| at.0 != name || at.1 != s),
                Change::Record {
                    store,
                    key,
                    head,
                    value,
                } => {
                    let at = (name.clone(), store, key.to_vec());
                    let r = self.records.entry(at).or_default();
                    r.0 = head.to_vec();
                    if let Some(v) = value {
                        r.1 = v.to_vec();
                    }
                }
                Change::RecordGone { store, key } => {
                    self.records.remove(&(name.clone(), store, key.to_vec()));
                }
            }
        }
        Kept::Yes
    }
}

/// A page with nothing around it. Its cookies last as long as it does.
#[derive(Default)]
pub struct Alone {
    pub jar: Jar,
}
impl Shell for Alone {
    fn cookies(&mut self, url: &str) -> String {
        self.jar.get(url, true)
    }
    fn set_cookie(&mut self, url: &str, line: &str) {
        self.jar.set(url, line, true);
    }
}

struct Held(Box<dyn Shell>);
impl Default for Held {
    fn default() -> Self {
        Held(Box::new(Alone::default()))
    }
}
impl Part for Held {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// The program around the page.
pub fn shell(vm: &mut Vm) -> &mut dyn Shell {
    &mut *page(vm).part::<Held>().0
}
pub fn set_shell(vm: &mut Vm, shell: Box<dyn Shell>) {
    page(vm).part::<Held>().0 = shell;
    crate::clearing::page_came(vm);
    #[cfg(feature = "offline")]
    crate::offline::begin(vm);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::{Ask, Navigation};
    use crate::net::Offline;
    use crate::{LivePage, Options};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    const PAGE: &str = "https://example.com/a/page?q";
    fn open(script: &str) -> LivePage {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new(&format!("{PAGE}#top"), Options::default(), net);
        p.read(&format!("<script>{script}</script>"));
        p.end();
        p.run(Duration::from_secs(5));
        p.asks();
        p
    }
    #[track_caller]
    fn says(p: &mut LivePage, script: &str, want: &str) {
        assert_eq!(p.eval(script).as_deref(), Ok(want), "{script}");
        p.run(Duration::from_secs(1));
    }

    #[test]
    fn a_change_of_only_the_fragment_stays_in_the_page() {
        let mut p = open(
            "var log = [];
            onhashchange = e => log.push(e.newURL);
            onpopstate = e => log.push(e.state)",
        );
        let there = format!("{PAGE}#two");
        says(&mut p, "location.hash = 'two'; location.href", &there);
        says(&mut p, "log.join()", &format!(",{there}"));
        assert_eq!(p.asks(), [Ask::Address(there.clone())]);
        says(&mut p, "location.hash = 'top'", "top");
        let there = format!("{PAGE}#top");
        let asked = [Ask::Address(there.clone()), Ask::Scroll(0, 0)];
        assert_eq!(p.asks(), asked);
        says(&mut p, "location = 'other'; location.href", &there);
        let next = Navigation {
            from: "https://example.com".into(),
            ..Navigation::get("https://example.com/a/other")
        };
        assert_eq!(p.asks(), [Ask::Go(next)]);
    }
    #[test]
    fn going_back_within_the_page_gives_the_state_and_beyond_it_asks_the_program() {
        let mut p = open("var log = []; onpopstate = e => log.push(e.state.n)");
        says(
            &mut p,
            "history.pushState({n: 1}, '', '/one');
            history.pushState({n: 2}, '', '/two');
            location.pathname + history.length",
            "/two3",
        );
        says(&mut p, "history.back()", "undefined");
        says(
            &mut p,
            "log + location.pathname + history.state.n",
            "1/one1",
        );
        p.asks();
        says(&mut p, "history.go(-2)", "undefined");
        assert!(matches!(p.asks()[..], [Ask::Travel(_)]));
        // The program's own buttons go the same way.
        assert_eq!(p.act(|vm| crate::location::travel(vm, 1)), Some(0));
        p.run(Duration::from_secs(1));
        says(&mut p, "location.pathname", "/two");
    }
    #[test]
    fn a_page_cannot_take_the_address_of_another_site() {
        let mut p = open("");
        let script = "try { history.pushState(null, '', 'https://example.org/') }
            catch (e) { e.name }";
        says(&mut p, script, "SecurityError");
    }

    #[derive(Default)]
    struct Kept {
        stored: Vec<String>,
        asked: Vec<String>,
    }
    struct Outside(Rc<RefCell<Kept>>);
    impl Shell for Outside {
        fn has_room(&mut self, _: bool, _: &str, _: &Text, value: &Text) -> bool {
            value.len() < 100
        }
        fn confirm(&mut self, message: &str) -> bool {
            self.0.borrow_mut().asked.push(message.into());
            true
        }
        fn prompt(&mut self, _: &str, preset: &str) -> Option<String> {
            Some(preset.to_uppercase())
        }
        fn stored(&mut self, session: bool, origin: &str) -> Vec<(Text, Text)> {
            assert_eq!(origin, "https://example.com");
            if session {
                return Vec::new();
            }
            vec![("old".into(), "value".into())]
        }
        fn store(&mut self, session: bool, _: &str, key: Option<&Text>, value: Option<&Text>) {
            let line = format!("{session} {key:?} {value:?}");
            self.0.borrow_mut().stored.push(line);
        }
    }
    #[test]
    fn what_a_page_stores_and_asks_goes_through_the_program() {
        let kept = Rc::new(RefCell::new(Kept::default()));
        let mut p = open("");
        set_shell(&mut p.vm, Box::new(Outside(kept.clone())));
        let read = "localStorage.old + localStorage.length + sessionStorage.length";
        says(&mut p, read, "value10");
        says(
            &mut p,
            "localStorage.x = 1; localStorage.x = 1; delete localStorage.old;
            sessionStorage.setItem('y', ''); localStorage.clear()",
            "undefined",
        );
        // Writing the same again is nothing to keep.
        assert_eq!(kept.borrow().stored.len(), 4);
        // What the program has no room for is refused, and nothing changes.
        says(
            &mut p,
            "localStorage.y = 'old';
            var said = ''; try { localStorage.y = 'n'.repeat(100) } catch (e) { said = e.name }
            said + localStorage.y + localStorage.length",
            "QuotaExceededErrorold1",
        );
        assert_eq!(kept.borrow().stored.len(), 5);
        says(&mut p, "confirm('Sure?') + prompt('Name', 'me')", "trueME");
        assert_eq!(kept.borrow().asked, ["Sure?"]);
    }
    #[test]
    fn another_page_changing_the_storage_is_told_in_an_event() {
        let mut p = open(
            "var log;
            onstorage = e =>
                log = [e.key, e.oldValue, e.newValue, e.storageArea === localStorage];
            localStorage.a = 1",
        );
        p.act(|vm| {
            let (key, new): (Text, Text) = ("a".into(), "2".into());
            let origin = "https://example.com";
            crate::storage::changed_elsewhere(vm, origin, Some(&key), Some(&new), PAGE);
            Ok(())
        });
        p.run(Duration::from_secs(1));
        says(&mut p, "log + localStorage.a", "a,1,2,true2");
    }
    #[test]
    fn what_another_origin_changes_is_not_told_to_a_page() {
        let mut p = open("var log = 0; onstorage = () => log++; localStorage.a = 1");
        p.act(|vm| {
            let (key, new): (Text, Text) = ("a".into(), "2".into());
            let origin = "https://example.net";
            crate::storage::changed_elsewhere(vm, origin, Some(&key), Some(&new), PAGE);
            Ok(())
        });
        p.run(Duration::from_secs(1));
        says(&mut p, "log + localStorage.a", "01");
    }
    #[test]
    fn a_page_holds_nothing_any_more_once_the_reader_has_cleared_it() {
        let mut p = open(
            "var log = []; onstorage = e => log.push(e.key, e.storageArea === localStorage);
            localStorage.a = 1; sessionStorage.b = 2",
        );
        p.act(|vm| {
            crate::storage::forget(vm);
            Ok(())
        });
        p.run(Duration::from_secs(1));
        says(
            &mut p,
            "[localStorage.length, sessionStorage.length, localStorage.a, log].join()",
            "0,0,,,true,,false",
        );
    }
    #[test]
    fn what_libraries_look_for_before_they_start_is_there() {
        let mut p = open("");
        for (script, want) in [
            (
                "typeof console.log + typeof performance.now()",
                "functionnumber",
            ),
            ("navigator.userAgent.startsWith('Mozilla/5.0')", "true"),
            ("crypto.randomUUID().length", "36"),
            ("crypto.getRandomValues(new Uint8Array(4)).length", "4"),
            ("isSecureContext", "true"),
            (
                "var c = new MessageChannel, got;
                c.port1.onmessage = e => got = e.data;
                c.port2.postMessage({a: [1, new Map([[1, 2]])]})",
                "undefined",
            ),
            ("got.a[1].get(1)", "2"),
            (
                "document.cookie = 'a=1; path=/';
                document.cookie = 'b=2; max-age=0';
                document.cookie",
                "a=1",
            ),
            (
                "new TextDecoder().decode(new TextEncoder().encode('ü😀'))",
                "ü😀",
            ),
            ("navigator.sendBeacon('/count', 'x')", "true"),
        ] {
            says(&mut p, script, want);
        }
    }
    #[test]
    fn a_page_puts_text_on_the_clipboard_only_when_somebody_taps() {
        let mut p = open(
            "var log = [];
            const copy = () => navigator.clipboard.writeText('it').then(
                () => log.push('done'), e => log.push(e.name));
            document.documentElement.onclick = copy;
            copy()",
        );
        let root = page(&mut p.vm).doc();
        let html = page(&mut p.vm).dom.first(root).expect("the element");
        assert!(p.tap(html.raw()));
        p.run(Duration::from_secs(1));
        assert_eq!(p.asks(), [Ask::Copy("it".into())]);
        says(&mut p, "log.join()", "NotAllowedError,done");
    }
    #[test]
    fn a_long_chain_of_objects_is_copied_without_running_out_of_stack() {
        let mut p = open("");
        let script = "let o = {}, n = 0;
            for (let i = 0; i < 100000; i++) o = {o};
            for (let c = structuredClone(o); c.o; c = c.o) n++;
            n";
        says(&mut p, script, "100000");
    }
}
