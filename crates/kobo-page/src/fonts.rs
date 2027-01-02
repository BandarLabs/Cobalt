//! `document.fonts` and `FontFace`, and the font files of the page: which are
//! needed, fetching them, and laying the page out again when they come.
//!
//! The files are asked for by the [`FontBook`] when text needs them. Where a
//! page has none, as in most tests, no file is ever fetched and every font a
//! page waits for is there at once.

pub mod read;

use crate::conv;
use crate::css::cascade;
use crate::css::decl::Block;
use crate::error::{dom_error, exception};
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, FONT_LOAD_EVENT, QUIET};
use crate::fetch::load::{self, Ask, Credentials, News, Referrer};
use crate::handler;
use crate::idl::{construct, illegal_this, need, new_object, op, ro, rw, Interface, INTERFACE};
use crate::net::Rank;
use crate::page::{page, Part};
use crate::streams::{buffer, illegal_promise, is_pending, mark_handled};
use crate::task;
use crate::url::Url;
use crate::windows::MAIN;
use crate::workers::is_worker;
use kobo_flow::style::Font;
use kobo_js::atom::sym;
use kobo_js::data::HostData;
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, RealmId, Res, Value, Vm};
use kobo_paint::fonts::web::{self, Source, Status};
use kobo_paint::fonts::Lines;
use kobo_paint::FontBook;
use std::any::Any;
use std::rc::Rc;

/// The attributes of a `FontFace`, what they are called in a rule, and what
/// they say when nothing is said.
static TOLD: [(&str, &str, &str); 13] = [
    ("family", "font-family", ""),
    ("style", "font-style", "normal"),
    ("weight", "font-weight", "normal"),
    ("stretch", "font-stretch", "normal"),
    ("width", "font-width", "normal"),
    ("unicodeRange", "unicode-range", "U+0-10FFFF"),
    ("featureSettings", "font-feature-settings", "normal"),
    ("variationSettings", "font-variation-settings", "normal"),
    ("display", "font-display", "auto"),
    ("ascentOverride", "ascent-override", "normal"),
    ("descentOverride", "descent-override", "normal"),
    ("lineGapOverride", "line-gap-override", "normal"),
    ("sizeAdjust", "size-adjust", "100%"),
];
struct Face {
    /// The descriptors, and where addresses in them start from.
    says: Block,
    base: Rc<str>,
    /// Only what a script gave as bytes.
    given: Option<Rc<[u8]>>,
    rule: Rc<web::Rule>,
    /// It was made by a rule of a style sheet.
    of_sheet: bool,
    /// Something it was made from makes no sense.
    bad: bool,
    asked: bool,
    loaded: Value,
}
impl HostData for Face {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.loaded);
    }
}
impl Face {
    fn new(vm: &mut Vm, says: Block, base: Rc<str>) -> Face {
        let loaded = vm.new_promise();
        vm.root(loaded.into());
        // A page need not listen to what becomes of each font.
        mark_handled(vm, loaded);
        Face {
            rule: Rc::new(read::rule(&says, &base)),
            says,
            base,
            given: None,
            of_sheet: false,
            bad: false,
            asked: false,
            loaded: loaded.into(),
        }
    }
    fn read(&mut self) {
        let mut rule = read::rule(&self.says, &self.base);
        if let Some(b) = &self.given {
            rule.sources = vec![Source::Bytes(b.clone())];
        }
        self.rule = Rc::new(rule);
    }
}
fn face(vm: &mut Vm, v: Value) -> Res<&mut Face> {
    if vm.host_data::<Face>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Face>(v).expect("just looked"))
}
fn status(vm: &mut Vm, v: Value) -> Res<Status> {
    let book = book(vm);
    let f = face(vm, v)?;
    Ok(match book {
        _ if f.bad => Status::Failed,
        None if f.asked || f.of_sheet => Status::Loaded,
        None => Status::Unloaded,
        Some(book) => match book.status(&f.rule) {
            // What is here already still has to be asked for by a script that
            // has made a face of its own.
            Status::Loaded if !f.asked && !f.of_sheet => Status::Unloaded,
            s => s,
        },
    })
}
fn load(vm: &mut Vm, v: Value) -> Res<Value> {
    let f = face(vm, v)?;
    let (loaded, rule) = (f.loaded, f.rule.clone());
    if !std::mem::replace(&mut f.asked, true) && !f.bad {
        // What a worker loads comes to its own book. In that of the page it
        // would be out of reach once it is added here, and be fetched again.
        if is_worker(vm) && page(vm).options.book.is_some() {
            known(vm).own.get_or_insert_with(Rc::default);
        }
        if let Some(book) = book(vm) {
            book.load(&rule);
        }
        let k = known(vm);
        if !k.waiting.contains(&v) {
            k.waiting.push(v);
        }
        fetch(vm);
        settle(vm)?;
    }
    Ok(loaded)
}

/// The text of a family that a script names as it is, without quotes.
fn as_family(name: &str) -> String {
    let mut b = read::descriptors();
    if b.set("font-family", name, false) {
        return b.value("font-family");
    }
    let mut out = String::new();
    kobo_dom::token::write_string(&mut out, name);
    out
}
static FONT_FACE: Interface = Interface {
    name: "FontFace",
    make: Some((2, |vm, c| {
        need(vm, c, 2)?;
        let family = c.arg(vm, 0);
        let family = vm.to_text(family)?.to_string();
        let mut says = read::descriptors();
        let family = as_family(&family);
        says.set("font-family", &family, false);
        let source = c.arg(vm, 1);
        let given = buffer::source(vm, source)?;
        let mut bad = false;
        if given.is_none() {
            let text = vm.to_text(source)?.to_string();
            bad = !says.set("src", &text, false);
        }
        let more = c.arg(vm, 2);
        if more.is_object() {
            for (name, long, _) in &TOLD[1..] {
                if let Some(v) = conv::member(vm, more, name)? {
                    let t = vm.to_text(v)?.to_string();
                    bad |= !says.set(long, &t, false);
                }
            }
        }
        let doc = page(vm).doc();
        let base = crate::document::base_url(vm, doc).into();
        let mut f = Face::new(vm, says, base);
        f.bad = bad;
        f.given = given.map(Into::into);
        f.read();
        // None of the places to look in is one that anything here can read.
        let bad = bad || f.rule.sources.is_empty();
        f.bad = bad;
        let there = f.given.is_some();
        let loaded = f.loaded;
        let o = construct(vm, c, &FONT_FACE, f)?;
        if bad {
            let e = exception(vm, "SyntaxError", "The font face makes no sense.");
            vm.reject_promise(loaded.as_object().expect("a promise"), e);
        } else if there {
            load(vm, o)?;
        }
        Ok(o)
    })),
    attrs: &[
        ro("status", |vm, c| {
            let s = match status(vm, c.this)? {
                Status::Unloaded => "unloaded",
                Status::Loading => "loading",
                Status::Loaded => "loaded",
                Status::Failed => "error",
            };
            Ok(vm.new_str(s))
        }),
        ro("loaded", |vm, c| Ok(face(vm, c.this)?.loaded)),
    ],
    methods: &[op("load", 0, |vm, c| {
        if vm.host_data::<Face>(c.this).is_none() {
            return illegal_promise(vm);
        }
        load(vm, c.this)
    })],
    setup: Some(|vm, _, proto, _| {
        let all: Vec<_> = (0..TOLD.len())
            .map(|i| {
                rw(
                    TOLD[i].0,
                    |vm, c| {
                        let (_, long, usual) = TOLD[c.data as usize];
                        let t = face(vm, c.this)?.says.value(long);
                        Ok(vm.new_str(if t.is_empty() { usual } else { &t }))
                    },
                    |vm, c| {
                        let (_, long, _) = TOLD[c.data as usize];
                        let v = c.arg(vm, 0);
                        let mut t = vm.to_text(v)?.to_string();
                        if long == "font-family" {
                            t = as_family(&t);
                        }
                        let f = face(vm, c.this)?;
                        if !f.says.set(long, &t, false) {
                            return Err(dom_error(vm, "SyntaxError", "The value makes no sense."));
                        }
                        f.read();
                        if is_worker(vm) {
                            renew_worker(vm);
                        } else {
                            known(vm).seen = None;
                            crate::layout::changed(page(vm));
                        }
                        Ok(Value::UNDEFINED)
                    },
                )
                .with(i as u32)
            })
            .collect();
        crate::idl::members(vm, proto, &all, &[]);
    }),
    ..INTERFACE
};

/// A file on its way.
struct File {
    url: Rc<str>,
    data: Vec<u8>,
    good: bool,
    /// What the file has to add up to, if its address says so.
    integrity: String,
}
/// A promise of `document.fonts.load()`, and the faces it is for.
struct Wait {
    promise: Value,
    faces: Vec<Value>,
}
#[derive(Default)]
struct Known {
    set: Value,
    ready: Value,
    /// Those of the rules, with their rules, and those that scripts added.
    of_sheets: Vec<(Rc<crate::css::rules::Rule>, Value)>,
    added: Vec<Value>,
    /// Those whose promise is not settled though it should be some time.
    waiting: Vec<Value>,
    waits: Vec<Wait>,
    /// The fonts of a worker that has made some. The page is not drawn in
    /// them, and a worker that has none draws in those of the page.
    own: Option<Rc<FontBook>>,
    /// The number of the sheets the rules are from.
    seen: Option<(u64, u32, u32)>,
    files: Vec<Option<File>>,
    running: usize,
    /// Files that are here but not in use yet, since others are on their way.
    came: Vec<File>,
    /// They are taken into use soon even if the others do not come.
    hurried: bool,
    /// Scripts have been told that something is loading.
    told: bool,
    /// Those that have come, or have not, since then.
    done: Vec<Value>,
    failed: Vec<Value>,
}
impl Part for Known {
    fn weigh(&self) -> usize {
        let files = self.files.iter().flatten().chain(&self.came);
        files.map(|f| f.data.len()).sum()
    }
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        let waits = self
            .waits
            .iter()
            .flat_map(|w| w.faces.iter().chain([&w.promise]));
        let all = [&self.added, &self.waiting, &self.done, &self.failed];
        for &v in all.into_iter().flatten().chain(waits) {
            m.value(v);
        }
        for &v in self
            .of_sheets
            .iter()
            .map(|f| &f.1)
            .chain([&self.set, &self.ready])
        {
            m.value(v);
        }
    }
}
/// What the rules of each window are. All of them share the book.
#[derive(Default)]
struct Rules(Vec<(RealmId, Vec<web::Rule>)>);
impl Part for Rules {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
fn known(vm: &mut Vm) -> &mut Known {
    page(vm).part::<Known>()
}
/// The fonts that a window draws with.
pub fn book(vm: &mut Vm) -> Option<Rc<FontBook>> {
    let p = page(vm);
    let own = p.part_ref::<Known>().and_then(|k| k.own.clone());
    own.or_else(|| p.options.book.clone())
}

// ---- Which fonts there are ----

/// The same as [`renew`] for all windows that are shown.
pub fn renew_all(vm: &mut Vm) {
    for r in crate::frame::windows(page(vm)) {
        if vm.has_realm(r) {
            vm.in_realm(r, renew);
        }
    }
}
/// Tells the book of the fonts there are now, when the sheets or a script have
/// changed that.
pub fn renew(vm: &mut Vm) {
    if is_worker(vm) {
        return;
    }
    let now = cascade::sheets_now(vm);
    if known(vm).seen == Some(now) {
        return;
    }
    known(vm).seen = Some(now);
    let doc = page(vm).doc();
    let rules = cascade::faces(vm, doc);
    let mut old = std::mem::take(&mut known(vm).of_sheets);
    let mut all = Vec::with_capacity(rules.len());
    for r in rules {
        let at = old.iter().position(|o| Rc::ptr_eq(&o.0, &r));
        let v = match at {
            Some(at) => old.swap_remove(at).1,
            None => {
                let crate::css::rules::What::FontFace(body) = &r.what else {
                    continue;
                };
                let says = body.get().clone();
                let sheet = r.sheet.borrow().upgrade();
                let base = sheet.as_ref();
                let base = base.map_or("about:blank".into(), |s| s.base.clone());
                let mut f = Face::new(vm, says, base);
                for source in &f.rule.sources {
                    if let (Source::Url(url, ..), Some(sheet)) = (source, &sheet) {
                        let address = url.split(read::HOW).next().unwrap_or(url);
                        crate::css::whence::put(vm, sheet, address);
                    }
                }
                f.of_sheet = true;
                let v = new_object(vm, &FONT_FACE, f).into();
                known(vm).waiting.push(v);
                v
            }
        };
        // A script may have changed what the rule says.
        if at.is_some() {
            if let crate::css::rules::What::FontFace(body) = &r.what {
                let says = body.get().clone();
                if let Ok(f) = face(vm, v) {
                    if f.says.text() != says.text() {
                        f.says = says;
                        f.read();
                    }
                }
            }
        }
        all.push((r, v));
    }
    known(vm).of_sheets = all;
    let Some(book) = book(vm) else { return };
    let rules = usable_rules(vm);
    let own = vm.realm();
    let shown = crate::frame::windows(page(vm));
    let all = &mut page(vm).part::<Rules>().0;
    all.retain(|w| w.0 != own && shown.contains(&w.0));
    if !rules.is_empty() {
        all.push((own, rules));
    }
    // The last rule for a family counts, and that shall be one of the page.
    all.sort_by_key(|w| std::cmp::Reverse(w.0));
    let rules = all.iter().flat_map(|w| w.1.iter().cloned()).collect();
    if book.set_rules(rules) {
        crate::boxes::fonts_changed(page(vm));
    }
}
fn usable_rules(vm: &mut Vm) -> Vec<web::Rule> {
    let mut rules = Vec::new();
    for v in faces(vm) {
        if let Ok(f) = face(vm, v) {
            if !f.bad && !f.rule.family.is_empty() {
                rules.push((*f.rule).clone());
            }
        }
    }
    rules
}
/// The same for a worker, where nothing but scripts brings fonts along.
fn renew_worker(vm: &mut Vm) {
    let rules = usable_rules(vm);
    if page(vm).options.book.is_none() {
        return;
    }
    let known = known(vm);
    if !rules.is_empty() || known.own.is_some() {
        known.own.get_or_insert_with(Rc::default).set_rules(rules);
    }
}
/// All fonts of the document, those of its sheets first.
fn faces(vm: &mut Vm) -> Vec<Value> {
    let k = known(vm);
    let sheets = k.of_sheets.iter().map(|f| f.1);
    sheets.chain(k.added.iter().copied()).collect()
}

// ---- Fetching ----

/// Whether fonts that text of the page needs are on their way.
pub fn are_coming(vm: &mut Vm) -> bool {
    known(vm).running > 0
}

/// Fetches what the text of a page that was just laid out needs. Faces of
/// scripts hear of it if there is nothing to fetch.
pub fn laid_out(vm: &mut Vm) {
    fetch(vm);
    if !known(vm).waiting.is_empty() {
        // Only what no longer has a window fails here.
        _ = settle(vm);
    }
}
/// Fetches what the text of the page turned out to need.
pub fn fetch(vm: &mut Vm) {
    let Some(book) = book(vm) else { return };
    for url in book.take_wanted() {
        if is_worker(vm) {
            fetch_one(vm, &book, url);
            continue;
        }
        // The window whose rule it is asks for it.
        let named = |s: &Source| matches!(s, Source::Url(u, ..) if *u == url);
        let all = &page(vm).part::<Rules>().0;
        let whose = all
            .iter()
            .rev()
            .find(|w| w.1.iter().any(|r| r.sources.iter().any(named)))
            .map_or(MAIN, |w| w.0);
        vm.in_realm(whose, |vm| fetch_one(vm, &book, url));
    }
}
fn fetch_one(vm: &mut Vm, book: &FontBook, url: Rc<str>) {
    let mut hows = url.split(read::HOW);
    let Some(address) = hows.next().and_then(|u| Url::parse(u, None)) else {
        book.arrived(&url, None);
        return;
    };
    let mut ask = Ask::get(address);
    let mut integrity = String::new();
    for how in hows {
        match how.split_once('=') {
            Some(("cross-origin", "use-credentials")) => ask.credentials = Credentials::Include,
            Some(("referrer-policy", says)) => {
                ask.policy = crate::reflect::REFERRER
                    .say(Some(&says.into()))
                    .unwrap_or("");
            }
            Some(("integrity", says)) => integrity = says.into(),
            _ => {}
        }
    }
    let k = known(vm);
    k.files.push(Some(File {
        url,
        data: Vec::new(),
        good: false,
        integrity,
    }));
    k.running += 1;
    let at = Value::from_usize(k.files.len() - 1);
    if !std::mem::replace(&mut k.told, true) {
        // What was waited for is over, and a new wait begins.
        if let Some(p) = k.ready.as_object() {
            if !is_pending(vm, p) {
                known(vm).ready = Value::UNDEFINED;
            }
        }
        task::queue(vm, |vm, _| tell_all(vm, "loading", Vec::new()), Value::NULL);
    }
    if !is_worker(vm) {
        crate::reader::hold_load(vm, true);
    }
    if let Some((sheet, policy)) = crate::css::whence::of(vm, &ask.url.href()) {
        ask.referrer = Referrer::Url(sheet.to_string());
        if ask.policy.is_empty() {
            ask.policy = policy;
        }
    }
    ask.rank = Rank::Font;
    ask.initiator = "css";
    load::start(vm, ask, hear, at);
}
fn hear(vm: &mut Vm, at: Value, news: News) -> Res<()> {
    let at = at.as_num().unwrap_or(0.0) as usize;
    let Some(file) = known(vm).files.get_mut(at).and_then(Option::as_mut) else {
        return Ok(());
    };
    let whole = match news {
        News::Sent(_) => return Ok(()),
        News::Head(answer, _) => {
            file.good = (200..300).contains(&answer.status);
            return Ok(());
        }
        News::Data(d) => {
            // More than all fonts may take together is not worth holding.
            if file.good && file.data.len() + d.len() <= web::ROOM {
                file.data.extend_from_slice(d);
            } else {
                file.good = false;
            }
            return Ok(());
        }
        News::Done => {
            file.good
                && (file.integrity.is_empty()
                    || crate::fetch::sha::matches(&file.data, &file.integrity))
        }
        News::Failed(_) | News::Stopped => false,
    };
    let file = known(vm).files[at].take().expect("just seen");
    if !whole {
        return take_up(
            vm,
            vec![File {
                data: Vec::new(),
                ..file
            }],
        );
    }
    let k = known(vm);
    k.came.push(file);
    // Each new font moves all of the page, so those that come close to each
    // other are taken up together.
    if k.came.len() < k.running {
        if !std::mem::replace(&mut k.hurried, true) {
            let hurry = |vm: &mut Vm, _| {
                known(vm).hurried = false;
                let came = std::mem::take(&mut known(vm).came);
                take_up(vm, came)
            };
            task::after(vm, TOGETHER, hurry, Value::NULL);
        }
        return Ok(());
    }
    let came = std::mem::take(&mut k.came);
    take_up(vm, came)
}
/// How long the first of several fonts waits for others, in milliseconds.
const TOGETHER: f64 = 150.0;
/// Has text drawn in fonts that have come, or gives up those without data.
fn take_up(vm: &mut Vm, files: Vec<File>) -> Res<()> {
    if files.is_empty() {
        return Ok(());
    }
    known(vm).running -= files.len();
    let is_worker = is_worker(vm);
    for _ in files.iter().filter(|_| !is_worker) {
        crate::reader::hold_load(vm, false);
    }
    let Some(book) = book(vm) else { return Ok(()) };
    let mut moves = false;
    for f in &files {
        moves |= book.arrived(&f.url, f.good.then_some(&f.data));
    }
    drop(files);
    if is_worker {
        return settle(vm);
    }
    if moves {
        crate::boxes::fonts_changed(page(vm));
    }
    // The same file may be what fonts of other windows wait for.
    let own = vm.realm();
    settle(vm)?;
    for r in crate::frame::windows(page(vm)) {
        if r != own && vm.has_realm(r) {
            vm.in_realm(r, settle)?;
        }
    }
    Ok(())
}
/// Settles the promises of the fonts that have come, or will not.
fn settle(vm: &mut Vm) -> Res<()> {
    for v in std::mem::take(&mut known(vm).waiting) {
        vm.root(v);
        let now = status(vm, v)?;
        let f = face(vm, v)?;
        let (loaded, rule, asked) = (f.loaded, f.rule.clone(), f.asked);
        let is_given = f.given.is_some();
        let promise = loaded.as_object().expect("a promise");
        match now {
            Status::Loaded => {
                vm.resolve_promise(promise, v);
                known(vm).done.push(v);
            }
            Status::Failed => {
                let kind = if is_given {
                    "SyntaxError"
                } else {
                    "NetworkError"
                };
                let e = exception(vm, kind, "The font could not be loaded.");
                vm.root(e);
                vm.reject_promise(promise, e);
                known(vm).failed.push(v);
            }
            s => {
                // The next source is tried, if a script wants the font.
                if let (Status::Unloaded, true, Some(book)) = (s, asked, book(vm)) {
                    book.load(&rule);
                }
                known(vm).waiting.push(v);
            }
        }
    }
    fetch(vm);
    for w in std::mem::take(&mut known(vm).waits) {
        let (mut over, mut failed) = (true, None);
        for &v in &w.faces {
            let loaded = face(vm, v)?.loaded.as_object().expect("a promise");
            over &= !is_pending(vm, loaded);
            if status(vm, v)? == Status::Failed {
                failed = failed.or(Some(loaded));
            }
        }
        let promise = w.promise.as_object().expect("a promise");
        if failed.is_some() {
            let e = exception(vm, "NetworkError", "The font could not be loaded.");
            vm.root(e);
            vm.reject_promise(promise, e);
        } else if over {
            let all = vm.new_array(w.faces).into();
            vm.root(all);
            vm.resolve_promise(promise, all);
        } else {
            known(vm).waits.push(w);
        }
    }
    if known(vm).running == 0 {
        task::queue(vm, quiet, Value::NULL);
    }
    Ok(())
}
/// Nothing seems to be on its way any more. The page may need other fonts now
/// that it is laid out anew, though.
fn quiet(vm: &mut Vm, _: Value) -> Res<()> {
    if known(vm).running > 0 {
        return Ok(());
    }
    let is_worker = is_worker(vm);
    if !is_worker {
        let doc = page(vm).doc();
        if !page(vm).content_told || crate::css::sheets::is_waiting(vm, doc) {
            return Ok(());
        }
    }
    if !is_worker && is_watched(vm) {
        crate::layout::refresh_for_script(vm);
        if !known(vm).of_sheets.is_empty() {
            crate::svg::ask_fonts(vm);
        }
        if known(vm).running > 0 {
            return Ok(());
        }
    }
    if let Some(p) = known(vm).ready.as_object() {
        if is_pending(vm, p) {
            let set = known(vm).set;
            vm.resolve_promise(p, set);
        }
    }
    let k = known(vm);
    let (done, failed) = (std::mem::take(&mut k.done), std::mem::take(&mut k.failed));
    if std::mem::replace(&mut k.told, false) {
        for &v in done.iter().chain(&failed) {
            vm.root(v);
        }
        tell_all(vm, "loadingdone", done)?;
        if !failed.is_empty() {
            tell_all(vm, "loadingerror", failed)?;
        }
    }
    Ok(())
}
/// Whether a script may hear of what becomes of fonts, and so of those that only
/// the text of the page asks for.
fn is_watched(vm: &mut Vm) -> bool {
    let k = known(vm);
    k.set.is_object() || k.told
}
/// The document has been read, or has loaded.
pub fn look(vm: &mut Vm) {
    if is_watched(vm) {
        task::queue(vm, quiet, Value::NULL);
    } else if !is_worker(vm) && !known(vm).of_sheets.is_empty() {
        // Boxes ask for the fonts of their text, and drawings have none for
        // theirs. Whoever measures one once the page has loaded expects it to
        // be in its own font.
        crate::svg::ask_fonts(vm);
    }
}
fn tell_all(vm: &mut Vm, kind: &str, faces: Vec<Value>) -> Res<()> {
    let Some(set) = known(vm).set.as_object() else {
        return Ok(());
    };
    let list = vm.new_array(faces).into();
    vm.root(list);
    let e = trusted(vm, &FONT_LOAD_EVENT, kind, QUIET, &[("fontfaces", list)]);
    dispatch(vm, Target::Obj(set), e).map(|_| ())
}

// ---- `document.fonts` ----

/// Throws unless this is the set, and has it up to date.
fn this_set(vm: &mut Vm, c: &Call) -> Res<()> {
    let set = known(vm).set;
    if !set.is_object() || set != c.this {
        return illegal_this(vm);
    }
    renew(vm);
    Ok(())
}
fn list(vm: &mut Vm, c: &Call, pairs: bool) -> Res<Value> {
    this_set(vm, c)?;
    let faces = faces(vm);
    let items = if pairs {
        faces
            .into_iter()
            .map(|f| {
                let pair = vm.new_array(vec![f, f]).into();
                vm.root(pair);
                pair
            })
            .collect()
    } else {
        faces
    };
    let all = vm.new_array(items);
    let f = vm.get(all, sym::ITERATOR)?;
    vm.call(f, all.into(), &[])
}
/// The faces that a text in the font of the first argument would be in.
fn wanted(vm: &mut Vm, c: &Call) -> Res<Vec<Value>> {
    let v = c.arg(vm, 0);
    let font = vm.to_text(v)?.to_string();
    let v = c.arg(vm, 1);
    let text = if v.is_undefined() {
        " ".into()
    } else {
        vm.to_text(v)?.to_string()
    };
    let is_wide = crate::css::grammar::is_wide(font.trim());
    let Some(font) = read::shorthand(&font, 16.0).filter(|_| !is_wide) else {
        return Err(dom_error(vm, "SyntaxError", "That is no font."));
    };
    let mut usable = Vec::new();
    for v in faces(vm) {
        let f = face(vm, v)?;
        if !f.bad && !f.rule.family.is_empty() {
            usable.push((v, f.rule.clone()));
        }
    }
    // Without a book of the page's own, one that knows the rules will do.
    let book = match book(vm) {
        Some(b) => b,
        None => {
            let b = FontBook::new();
            b.set_rules(usable.iter().map(|u| (*u.1).clone()).collect());
            Rc::new(b)
        }
    };
    let found = book.rules_for(&font, &text);
    Ok(found
        .iter()
        .filter_map(|&n| Some(usable.get(n)?.0))
        .collect())
}
/// How wide a text is in a font that is told like in a style. `None` without a
/// book.
pub fn width(vm: &mut Vm, font: &str, text: &str) -> Option<f64> {
    renew(vm);
    let book = book(vm)?;
    let font = read::shorthand(font, 10.0)?;
    let width = kobo_flow::text::width(&*book, &font, text);
    fetch(vm);
    Some(f64::from(width))
}
/// The letters of a text for a canvas, from 0 on along a line at 0, how wide
/// they are together, and the lines around them.
pub struct Words {
    pub book: Rc<FontBook>,
    pub runs: Vec<kobo_paint::scene::Run>,
    pub width: f32,
    pub lines: Lines,
}
pub fn words(vm: &mut Vm, font: &Font, text: &str, leftward: Option<bool>) -> Option<Words> {
    renew(vm);
    let book = book(vm)?;
    let width = kobo_flow::text::width(&*book, font, text);
    let lines = book.lines(font);
    let black = kobo_paint::scene::Color([0, 0, 0, 255]);
    let runs = book.runs_along(font, text, [0.0; 2], black, leftward);
    fetch(vm);
    Some(Words {
        book,
        runs,
        width,
        lines,
    })
}
/// The set of fonts is not what the sheets make it any more.
fn changed(vm: &mut Vm) {
    if is_worker(vm) {
        return renew_worker(vm);
    }
    known(vm).seen = None;
    renew(vm);
}
static FACES: Interface = Interface {
    name: "FontFaceSet",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("status", |vm, c| {
            this_set(vm, c)?;
            let busy = known(vm).running > 0;
            Ok(vm.new_str(if busy { "loading" } else { "loaded" }))
        }),
        ro("ready", |vm, c| {
            this_set(vm, c)?;
            if known(vm).ready.is_object() && !faces(vm).is_empty() {
                // What was just put on the page may need others.
                crate::layout::refresh_for_script(vm);
            }
            let old = known(vm).ready;
            if old.is_object() {
                return Ok(old);
            }
            let p = vm.new_promise().into();
            known(vm).ready = p;
            look(vm);
            Ok(p)
        }),
        ro("size", |vm, c| {
            this_set(vm, c)?;
            Ok(Value::from_usize(faces(vm).len()))
        }),
        handler::on("onloading"),
        handler::on("onloadingdone"),
        handler::on("onloadingerror"),
    ],
    methods: &[
        op("add", 1, |vm, c| {
            let v = c.arg(vm, 0);
            let of_sheet = face(vm, v)?.of_sheet;
            this_set(vm, c)?;
            if of_sheet {
                return match faces(vm).contains(&v) {
                    true => Ok(c.this),
                    false => Err(dom_error(
                        vm,
                        "InvalidModificationError",
                        "The font face belongs to a style sheet.",
                    )),
                };
            }
            if !known(vm).added.contains(&v) {
                known(vm).added.push(v);
                // Text may ask for it before any script does.
                let f = face(vm, v)?;
                if !f.asked && !f.bad {
                    known(vm).waiting.push(v);
                }
                changed(vm);
            }
            Ok(c.this)
        }),
        op("delete", 1, |vm, c| {
            let v = c.arg(vm, 0);
            face(vm, v)?;
            this_set(vm, c)?;
            let all = &mut known(vm).added;
            let before = all.len();
            all.retain(|x| *x != v);
            let found = all.len() < before;
            if found {
                changed(vm);
            }
            Ok(Value::bool(found))
        }),
        op("clear", 0, |vm, c| {
            this_set(vm, c)?;
            known(vm).added.clear();
            changed(vm);
            Ok(Value::UNDEFINED)
        }),
        op("has", 1, |vm, c| {
            let v = c.arg(vm, 0);
            this_set(vm, c)?;
            Ok(Value::bool(faces(vm).contains(&v)))
        }),
        op("forEach", 1, |vm, c| {
            this_set(vm, c)?;
            let (f, this) = (c.arg(vm, 0), c.arg(vm, 1));
            for x in faces(vm) {
                vm.call(f, this, &[x, x, c.this])?;
            }
            Ok(Value::UNDEFINED)
        }),
        op("keys", 0, |vm, c| list(vm, c, false)),
        op("values", 0, |vm, c| list(vm, c, false)),
        op("entries", 0, |vm, c| list(vm, c, true)),
        op("check", 1, |vm, c| {
            this_set(vm, c)?;
            need(vm, c, 1)?;
            for v in wanted(vm, c)? {
                if status(vm, v)? != Status::Loaded {
                    return Ok(Value::FALSE);
                }
            }
            Ok(Value::TRUE)
        }),
        op("load", 1, |vm, c| {
            if this_set(vm, c).is_err() {
                return illegal_promise(vm);
            }
            let promise = vm.new_promise();
            vm.root(promise.into());
            match need(vm, c, 1).and_then(|()| wanted(vm, c)) {
                Ok(faces) => {
                    for &v in &faces {
                        load(vm, v)?;
                    }
                    let promise = promise.into();
                    known(vm).waits.push(Wait { promise, faces });
                    settle(vm)?;
                }
                Err(kobo_js::Throw(e)) => vm.reject_promise(promise, e),
            }
            Ok(promise.into())
        }),
    ],
    setup: Some(|vm, _, proto, _| {
        let key = vm.intern("values");
        if let Some(f) = vm.own_data(proto, key) {
            vm.put_new(proto, sym::ITERATOR, f, attr::HIDDEN);
        }
    }),
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &FONT_FACE);
    crate::idl::install(vm, &FACES);
    let proto = crate::idl::install(vm, &crate::document::DOCUMENT);
    let fonts = [ro("fonts", |vm, c| {
        conv::this_document(vm, c)?;
        Ok(set(vm))
    })];
    crate::idl::members(vm, proto, &fonts, &[]);
}
/// Gives them to the global object of a worker.
pub fn install_in_worker(vm: &mut Vm) {
    crate::idl::install(vm, &FONT_FACE);
    crate::idl::install(vm, &FACES);
    let g = vm.global;
    crate::idl::members(vm, g, &[ro("fonts", |vm, _| Ok(set(vm)))], &[]);
}
fn set(vm: &mut Vm) -> Value {
    if !known(vm).set.is_object() {
        let set = crate::idl::single(vm, &FACES).into();
        known(vm).set = set;
    }
    known(vm).set
}

#[cfg(test)]
mod tests;
