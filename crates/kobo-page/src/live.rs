//! Running a page from its first byte to its last timer.

use crate::net::{Arrival, Net};
use crate::page::{page, Page};
use crate::reader::{self, Stage};
use crate::rest;
use crate::windows::Origin;
use crate::workers;
use kobo_js::clock;
use kobo_js::date::Zone;
use kobo_js::{Ended, Limits, Res, Value, Vm};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Options {
    /// The size of the page area in CSS pixels, and device pixels to one.
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// How many bits of grey the panel shows, or 0 where it has colours.
    pub grey: u32,
    /// Bytes scripts may use.
    pub heap: usize,
    /// Bytes of everything else that scripts can make more of, such as nodes;
    /// see [`crate::budget`].
    pub beside: usize,
    /// How long one turn may keep a script running. One that takes longer is
    /// ended, and after a few of them no script of the page runs any more.
    /// One that is put aside in between, see `slice`, may take four times that
    /// in all.
    pub patience: Duration,
    /// Asked about every 50 milliseconds while a script runs. True ends that
    /// turn, because somebody wants something of the page now. It is not held
    /// against the page.
    pub pulse: Option<Rc<dyn Fn() -> bool>>,
    /// After so long a turn is put aside at the next place where that can be,
    /// and goes on with the next [`LivePage::step`]. The same happens when
    /// `pulse` says yes, which ends nothing then. A script that never gets to
    /// such a place is still ended when `patience` is over.
    pub slice: Option<Duration>,
    /// Time between frames. A screen of electronic ink shows only a few in a
    /// second, so there is no use in more.
    pub frame: Duration,
    /// What the server said when it sent the page. `Referrer-Policy` is heeded.
    pub headers: Vec<(String, String)>,
    /// The page comes from what the program has kept of an earlier visit, as
    /// when the reader goes back to it. The rules in `headers` hold as before,
    /// but what the server asked to be done once has been done then.
    pub shown_again: bool,
    /// What `navigator.userAgent` says.
    pub user_agent: String,
    /// The reader's languages, the one they like most first.
    pub languages: Vec<String>,
    /// The reader's time zone.
    pub zone: Rc<Zone>,
    /// Gives the file about another time zone, by its name, from a zone
    /// database. Without one, zones go by the rule they follow this year.
    pub zone_data: fn(&str) -> Option<Vec<u8>>,
    /// `navigator.onLine` at the start.
    pub online: bool,
    /// The page is on a computer with a mouse and a screen that changes at
    /// once, and not on a reader that is touched. Pages ask, and many bring
    /// what they have for phones where there is only a finger.
    pub desk: bool,
    /// What `navigator.platform` says. It has to fit `user_agent`.
    pub platform: String,
    /// Lays the page out for its scripts, with text as wide as these fonts
    /// say. `None` for no layout, unless the program puts one in with
    /// [`LivePage::set_layout`]. [`kobo_flow::Average`] will do for a start.
    pub fonts: Option<std::rc::Rc<dyn kobo_flow::Fonts>>,
    /// The faces the page is laid out and painted with. With them the page
    /// fetches the fonts it brings along. They measure its text too, unless
    /// `fonts` says otherwise.
    pub book: Option<std::rc::Rc<kobo_paint::FontBook>>,
    /// Tells after which bytes a word of a language can be parted at the end
    /// of a line, and nothing for a language that is not known. It is asked
    /// once for each word, for pages that want `hyphens: auto`.
    pub hyphens: Option<kobo_flow::Hyphens>,
    /// Whether scripts of the page run at all. Without them it is read as by a
    /// browser that knows none, with what stands in its `noscript`.
    pub scripting: bool,
    /// `<meta name=viewport>` has its say: a page made for a wide window gets
    /// one, and [`LivePage::zoom`] says how much smaller it is shown.
    pub small_screen: bool,
    /// What is loaded into frames.
    pub frames: Frames,
    /// `window.open` and links for other windows open some that nobody sees
    /// and that the page's scripts can use. Otherwise the program is asked to
    /// go there and scripts get nothing.
    pub popups: bool,
    /// More windows than this, frames among them, do not get scripts of their
    /// own, and scripts can open no further ones: each takes about a megabyte.
    pub most_windows: usize,
    /// The program shows such a window over the page, as large as that is. Only
    /// what the reader does opens one then, and one that has nothing to do with
    /// the page is still asked for as another page.
    pub shows_windows: bool,
    /// Nothing that shows advertisements is let through, so the boxes that
    /// pages keep for them are closed. See [`crate::mending`].
    pub closes_ads: bool,
    /// There is room enough to keep the text of scripts as it is. Otherwise it
    /// is packed while nothing else is to do, and what is called for the first
    /// time later on has to wait for its text.
    pub keeps_scripts: bool,
    /// The program asks [`LivePage::first_screen`] after each step, so nothing
    /// that can wait comes before the first screen: scripts that are `async`, or
    /// wait for the end of the document, run after it.
    pub early: bool,
    /// The program can draw at next to no cost, so whatever there is once the
    /// document has been read is the first screen, also if that is only shapes
    /// for what scripts have yet to bring. On a slow panel they would only be
    /// in the way of the page.
    pub draws_often: bool,
    /// Transitions and animations are seen as they go on, and not only their
    /// end. The feature `movement` has to be there for it.
    pub moves: bool,
    /// What a script scrolls "smoothly" gets to its place by and by, with many
    /// frames on the way. Without it, everything is there at once: on a slow
    /// panel the way would only be seen as a flicker.
    pub glides: bool,
    /// What a page names only to have it early is fetched as soon as it is
    /// named. Otherwise it is fetched when something of the page needs it, or
    /// when the page waits to hear that it is there: early files gain little on
    /// a slow panel, and some are never used.
    pub preloads: bool,
    /// How long after `DOMContentLoaded` the `load` event waits for pictures
    /// and for scripts that other scripts have added, or for ever as the
    /// standard has it. Many a page takes its curtain away at `load`. On a slow
    /// reader a script that only counts its visitors, or a picture far below,
    /// would keep it up for a minute.
    pub load_waits: Option<Duration>,
    /// How many screens below what is in sight count as seen once the page has
    /// loaded and waits for nothing, so that what it fetches or shows only
    /// when it is reached is there when the reader turns to it. They are added
    /// one at a time. Zero for only what is really in sight; more than
    /// [`crate::intersection::FARTHEST`] is not done, as some pages go on
    /// without end.
    pub ahead: u32,
    /// Formulas that are wider than their room go on in the next line, or are
    /// made smaller. Otherwise they go over the edge, as pages expect.
    pub fits_formulas: bool,
    /// So many pages of windows that the page has opened stay as they are when
    /// their window goes elsewhere, for whoever goes back to them. Each needs
    /// as much memory as if it were still shown.
    pub kept_pages: usize,
    /// Pages can name others that the reader will probably go to next, and
    /// those are fetched before anybody goes there. That is for a program with
    /// data and battery to spare: many of them are never read.
    pub speculation: bool,
}
impl Options {
    /// What the server said under this name, in small letters.
    pub fn header(&self, name: &str) -> Option<&str> {
        let is_it = |h: &&(String, String)| h.0.eq_ignore_ascii_case(name);
        self.headers.iter().find(is_it).map(|h| h.1.as_str())
    }
}
/// Which pages are loaded into the frames of a page. Every one with scripts
/// takes as long to set up as the page itself and about a megabyte, and most
/// that come from another site are advertisements.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Frames {
    All,
    /// All, but those from another site only once the page has loaded, and
    /// only a few of them, where there is something of them to be seen.
    Seen,
    /// Those of the page's own site, and what a script writes into one.
    #[default]
    SameOrigin,
    /// Every frame stays empty.
    None,
}
impl Default for Options {
    fn default() -> Self {
        Options {
            width: 600,
            height: 800,
            scale: 1.0,
            grey: 0,
            heap: 96 << 20,
            beside: crate::budget::BESIDE,
            patience: Duration::from_secs(10),
            pulse: None,
            slice: None,
            frame: Duration::from_millis(125),
            headers: Vec::new(),
            shown_again: false,
            user_agent: "Mozilla/5.0 (X11; Linux armv7l) Browse/1.0".into(),
            languages: vec!["en-US".into(), "en".into()],
            zone: Rc::new(Zone::utc()),
            zone_data: |_| None,
            online: true,
            desk: false,
            platform: "Linux armv7l".into(),
            fonts: None,
            book: None,
            hyphens: None,
            scripting: true,
            small_screen: false,
            frames: Frames::default(),
            popups: false,
            most_windows: 40,
            shows_windows: false,
            closes_ads: false,
            keeps_scripts: false,
            early: false,
            draws_often: false,
            moves: false,
            glides: false,
            preloads: false,
            load_waits: None,
            ahead: 0,
            fits_formulas: false,
            kept_pages: 0,
            speculation: false,
        }
    }
}

/// A turn that is put aside in between may take so many times the patience in
/// all. Nobody waits for it then, but it still uses up the battery.
const PIECES: u32 = 4;

/// How long reading goes on at most when more of the document is handed over.
const MOMENT: Duration = Duration::from_millis(50);
/// After so many turns that took too long a page has had its chance.
const CHANCES: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// There is more to do at once.
    Busy,
    /// Nothing to do before this time.
    Until(Instant),
    /// Waiting for the network and nothing else.
    Waiting,
    /// Nothing will happen any more unless somebody does something.
    Idle,
    /// Scripts used up their memory, or their time more than once; the page's
    /// scripts are off.
    Stopped,
}

/// What the reader of a page may want to know of its scripts, see
/// [`LivePage::news`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Cut {
    /// One was ended, as it ran for so long. The others go on.
    TooLong(Duration),
    /// All are off, as that happened too often.
    OffForTime,
    /// All are off, as they need more memory than there is for a page.
    OffForMemory,
    /// All are off because of this error, which is one of ours.
    OffForError(String),
}

pub struct LivePage {
    pub vm: Vm,
    news: Vec<Cut>,
    stopped: bool,
    /// Where the program has scrolled the page to while it could not be told.
    going: Option<(f64, f64)>,
    /// The turn that was just taken was ended before it was done.
    cut: bool,
    /// How many turns have taken too long.
    overlong: u32,
    /// How many steps went by without a look at the network and at frames.
    in_a_row: u32,
    /// When there was nothing from the network, or the last of an answer.
    heard: Option<Instant>,
    /// How long the last frame took, or nothing when somebody has done
    /// something since then and waits for the page to follow.
    frame_took: Duration,
    /// The turn that was put aside is a frame.
    in_frame: bool,
    bytes: crate::charset::Bytes,
    /// How long the turn that was put aside has run so far.
    used: Duration,
    /// What the program did to the page meanwhile, which comes after it.
    due: VecDeque<Due>,
}
type Due = Box<dyn FnOnce(&mut LivePage)>;

/// So many steps for tasks and timers in a row are enough, see
/// [`LivePage::step`].
const MANY: u32 = 32;
/// Once somebody sees the page, an answer lies here no longer than this while
/// there is more to read and to run: it may be the picture that is looked at.
/// Before that it may be the sheet that everything waits for. Turns can be so
/// long that [`MANY`] of them take many seconds.
const LIES: Duration = Duration::from_millis(100);
/// After a frame a page does other things for so many times as long, if there
/// are any. While it loads it changes all the time and nobody sees most of its
/// frames, but each has to be laid out if a script watches where things are.
const BETWEEN: u32 = 3;
/// Between two frames of a page that is out of sight.
const UNSEEN: Duration = Duration::from_secs(1);

/// Something arrived for the window or worker that is running.
pub fn take(vm: &mut Vm, id: u64, what: &Arrival) -> Res<bool> {
    Ok(crate::script::arrived(vm, id, what)?
        || crate::image::arrived(vm, id, what)
        || crate::preload::arrived(vm, id, what)
        || crate::scene::pictures::arrived(vm, id, what)
        || crate::frame::arrived(vm, id, what)
        || crate::speculation::arrived(vm, id, what)
        || crate::css::sheets::arrived(vm, id, what)?
        || crate::fetch::load::arrived(vm, id, what)?)
}

/// How far the page has come, see [`LivePage::loading`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Loading {
    /// The HTML has been read to its end.
    pub read: bool,
    /// The `load` event has been sent.
    pub loaded: bool,
    /// Scripts of the page that have not run yet.
    pub scripts: usize,
    /// Style sheets that scripts wait for.
    pub sheets: usize,
    /// Other things `load` waits for, such as pictures.
    pub others: usize,
}

/// Fills the realm that is running with all that scripts find in a window.
pub fn install(vm: &mut Vm) {
    crate::event::install(vm);
    crate::abort::install(vm);
    crate::observable::install(vm);
    crate::scheduler::install(vm);
    crate::idl::install(vm, &crate::error::QUOTA_EXCEEDED);
    crate::idl::install(vm, &crate::task::IDLE_DEADLINE);
    crate::lists::install(vm);
    crate::node::install(vm);
    crate::element::install(vm);
    crate::document::install(vm);
    crate::html::install(vm);
    crate::window::install(vm);
    crate::range::install(vm);
    crate::value_range::install(vm);
    crate::selection::install(vm);
    crate::traversal::install(vm);
    crate::xpath::install(vm);
    crate::ui::install(vm);
    crate::parsing::install(vm);
    crate::script::install(vm);
    crate::forms::install(vm);
    crate::reflect::install(vm);
    crate::css::install(vm);
    crate::select::install(vm);
    crate::url_class::install(vm);
    crate::url_pattern::install(vm);
    crate::encoding::install(vm);
    crate::blob::install(vm);
    crate::cloning::install(vm);
    crate::messaging::install(vm);
    crate::origin::install(vm);
    crate::names::install(vm);
    crate::location::install(vm);
    crate::storage::install(vm);
    crate::idb::install(vm);
    crate::sockets::install(vm);
    crate::stream::install(vm);
    crate::misc::install(vm);
    crate::console::install(vm);
    crate::performance::install(vm);
    crate::streams::install(vm);
    #[cfg(all(feature = "wasm-memory", not(feature = "wasm")))]
    crate::wasm_memory::install(vm);
    crate::fetch::install(vm);
    crate::xhr::install(vm);
    crate::custom::install(vm);
    crate::internals::install(vm);
    crate::workers::install(vm);
    crate::layout::install(vm);
    crate::geometry::install(vm);
    crate::shadow::install(vm);
    crate::observer::install(vm);
    crate::permissions::install(vm);
    crate::reporting::install(vm);
    crate::whole::install(vm);
    crate::pointer_lock::install(vm);
    crate::closing::install(vm);
    crate::navigation::install(vm);
    crate::passing::install(vm);
    crate::cookie_store::install(vm);
    crate::sanitizer::install(vm);
    crate::trusted::install(vm);
    crate::locks::install(vm);
    #[cfg(feature = "locked")]
    crate::locked::install(vm);
    #[cfg(feature = "wasm")]
    crate::wasm::install(vm);
    #[cfg(feature = "gl")]
    crate::webgl::install(vm);
    crate::notifications::install(vm);
    #[cfg(feature = "offline")]
    crate::offline::install(vm);
    #[cfg(feature = "sound")]
    crate::audio::install(vm);
    crate::window::note_open(vm);
    crate::isolation::window_begins(vm);
}

/// The program has scrolled the page to here.
fn goes_to(vm: &mut Vm, x: f64, y: f64) {
    let from = crate::ui::scrolled(page(vm));
    crate::ui::scrolled_by_program(vm, x, y);
    let pane = crate::boxes::scroll::Pane::Window(page(vm).main_doc());
    crate::boxes::scroll::went(page(vm), pane, (x - from.0, y - from.1));
}
impl LivePage {
    pub fn new(url: &str, options: Options, net: Box<dyn Net>) -> LivePage {
        let mut vm = Vm::new(Limits {
            heap: options.heap,
            deadline: None,
        });
        vm.beside_limit = options.beside;
        let fonts = options.fonts.clone().or_else(|| {
            let book = options.book.clone()?;
            book.set_density(options.scale as f32);
            Some(book)
        });
        vm.set_pulse(options.pulse.clone());
        vm.zone = options.zone.clone();
        vm.zone_data = options.zone_data;
        if let Some(language) = options.languages.first() {
            vm.locale = language.as_str().into();
        }
        let mut p = Page::new(&mut vm, options, net);
        p.origin = match crate::url::origin(url) {
            o if o == "null" => Origin::Opaque(0),
            o => Origin::known(o),
        };
        crate::frame::sandbox_page(&mut p);
        crate::boxes::set(&mut p, fonts);
        let doc = p.dom.make_document(kobo_dom::DocumentData {
            has_window: p.scripting,
            registry: kobo_dom::PAGE_REGISTRY,
            declarative_shadows: true,
            ..crate::document::blank_html(url)
        });
        p.document = Some(doc);
        vm.host = Some(Box::new(p));
        // The page and its workers share one thread: whoever waited in it for
        // another would wait for ever. A worker is put aside instead.
        vm.agent_can_suspend = false;
        vm.waits = Some(crate::isolation::WAITS);
        vm.on_realm = Some(crate::windows::entered);
        vm.on_rejection = Some(crate::script::on_rejection);
        vm.on_fill = Some(crate::idl::fill);
        crate::frame::main_begins(&mut vm);
        let mark = vm.mark();
        install(&mut vm);
        vm.on_import = Some(crate::modules::on_import);
        vm.on_text = Some(crate::trusted::may_make);
        vm.vouched = Some(crate::trusted::script_of);
        vm.on_meta = Some(crate::modules::on_meta);
        reader::begin(&mut vm, doc, false);
        let headers = page(&mut vm).options.headers.clone();
        // Whoever opened this page has asked for the passage as well.
        let short = crate::location::passage::take(page(&mut vm), doc, url);
        if short.len() < url.len() {
            if let Some(d) = page(&mut vm).dom.document_mut(doc) {
                d.url = short.into();
            }
        }
        let says = |h: &&(String, String)| h.0.eq_ignore_ascii_case("document-policy");
        let policy = headers.iter().find(says).map(|h| &*h.1);
        crate::location::passage::heed(page(&mut vm), doc, policy);
        crate::preload::of_headers(&mut vm, doc, url, &headers);
        crate::speculation::of_headers(&mut vm, url, &headers);
        vm.release(mark);
        LivePage {
            vm,
            news: Vec::new(),
            stopped: false,
            going: None,
            in_a_row: 0,
            heard: None,
            frame_took: Duration::ZERO,
            in_frame: false,
            cut: false,
            overlong: 0,
            bytes: Default::default(),
            used: Duration::ZERO,
            due: VecDeque::new(),
        }
    }
    pub fn page(&mut self) -> &mut Page {
        page(&mut self.vm)
    }

    /// Lets the program do something to the page, such as [`crate::ui::tap`].
    /// `None` when the page's scripts are off or were ended by it.
    pub fn act<T>(&mut self, run: impl FnOnce(&mut Vm) -> Res<T>) -> Option<T> {
        self.frame_took = Duration::ZERO;
        self.turn(run)
    }

    /// Whether a turn was put aside in the middle. The page is as its scripts
    /// have left it, which may be half built. It can be shown, but whatever is
    /// done to it waits until [`LivePage::step`] has got to the end of that turn.
    pub fn is_aside(&mut self) -> bool {
        self.page().aside.is_some()
    }
    /// Does something to the page, after the turn that was put aside and all
    /// that was to be done before. True if it is done already.
    pub fn later(&mut self, run: impl FnOnce(&mut LivePage) + 'static) -> bool {
        if self.is_aside() || !self.due.is_empty() {
            self.due.push_back(Box::new(run));
            return false;
        }
        run(self);
        true
    }
    /// Ends the turn that was put aside, for a program that has waited long
    /// enough for what comes after it. The page's scripts stay on, and this
    /// does not count as one that took too long. False when there is none.
    pub fn end_aside(&mut self) -> bool {
        let Some(aside) = self.page().aside.take() else {
            return false;
        };
        let mark = self.vm.mark();
        // What the turn leaves behind is put in order without any script.
        self.vm.set_deadline(Some(Instant::now()));
        rest::give_up(&mut self.vm, aside);
        crate::cut::tidy(&mut self.vm);
        self.vm.set_deadline(None);
        self.vm.release(mark);
        self.in_frame = false;
        self.was_cut(Ended::Asked, self.used);
        true
    }
    /// Does the next thing that had to wait for the turn that was put aside, or
    /// goes on with that turn. False when there is neither.
    fn go_on(&mut self) -> bool {
        if self.is_aside() {
            let slice = self.page().options.slice;
            if !self.goes_on_with_layout(slice) {
                self.go_on_for(slice);
            }
            return true;
        }
        let Some(next) = self.due.pop_front() else {
            return false;
        };
        // For the one whose turn it is there is nothing to wait for.
        let after = std::mem::take(&mut self.due);
        next(self);
        let new = std::mem::replace(&mut self.due, after);
        self.due.extend(new);
        true
    }
    /// Does more of what the script that was put aside waits for, if that is
    /// the layout of the page.
    fn goes_on_with_layout(&mut self, slice: Option<Duration>) -> bool {
        if !crate::layout::is_begun(&mut self.vm) {
            return false;
        }
        let from = clock::now();
        crate::layout::step(&mut self.vm, slice.map(|s| from + s));
        // The script would have to answer for that time as well if it had
        // waited for it.
        let took = clock::now() - from;
        self.used += took;
        if self.in_frame {
            self.frame_took += took;
        }
        true
    }
    fn go_on_for(&mut self, slice: Option<Duration>) {
        let from = clock::now();
        self.limited(self.used, slice, |vm| {
            // It stays with the page until the collector has had its turn.
            let aside = page(vm).aside.take();
            aside.map_or(Ok(Value::UNDEFINED), |a| rest::go_on(vm, a, None))
        });
        if self.in_frame {
            self.frame_took += clock::now() - from;
            self.in_frame = self.is_aside();
        }
    }

    /// Lets a script do something to the page, with a limit on its time, and
    /// tidies up after it.
    fn turn<T>(&mut self, run: impl FnOnce(&mut Vm) -> Res<T>) -> Option<T> {
        while !self.stopped && (self.is_aside() || !self.due.is_empty()) {
            // Whoever asks for this wants to know at once what comes of it.
            match self.is_aside() {
                true => self.go_on_for(None),
                false => _ = self.go_on(),
            }
        }
        if self.stopped {
            return None;
        }
        self.limited(Duration::ZERO, None, |vm| {
            let out = run(vm)?;
            crate::script::checkpoint(vm)?;
            Ok(out)
        })
    }
    /// The same for a turn that may be put aside in the middle. Then it gives
    /// nothing, as when it was ended.
    fn long_turn(&mut self, run: impl FnOnce(&mut Vm) -> Res<bool>) -> Option<bool> {
        if self.stopped || self.is_aside() {
            return None;
        }
        let slice = page(&mut self.vm).options.slice;
        let out = self.limited(Duration::ZERO, slice, |vm| {
            let run = |vm: &mut Vm| run(vm).map(Value::bool);
            rest::then(vm, slice.is_some(), &[], run, |vm, did, _| {
                let did = did?;
                crate::script::checkpoint(vm)?;
                Ok(did)
            })
        });
        out.map(|v| v == Value::TRUE)
    }
    fn limited<T>(
        &mut self,
        used: Duration,
        slice: Option<Duration>,
        run: impl FnOnce(&mut Vm) -> Res<T>,
    ) -> Option<T> {
        let mark = self.vm.mark();
        let start = clock::now();
        crate::layout::wait_no_more(&mut self.vm);
        let patience = page(&mut self.vm).options.patience;
        let left = (patience * PIECES).saturating_sub(used).min(patience);
        self.vm.set_deadline(Some(start + left));
        self.vm.set_rest(slice.map(|s| start + s));
        // The parser and the program make things too, and no script runs then
        // that would see to it.
        let ready = self.vm.tidy();
        let r = ready.and_then(|()| run(&mut self.vm));
        // The page may have grown too large without a script noticing.
        page(&mut self.vm);
        let shut = self.vm.heap.is_shut().then_some(Ended::Memory);
        let ended = self.vm.ended().or(shut);
        let aside = rest::set_aside(&mut self.vm, true);
        if ended.is_some() {
            crate::cut::tidy(&mut self.vm);
        }
        self.vm.set_deadline(None);
        crate::performance::ran(&mut self.vm, clock::now() - start);
        self.vm.release(mark);
        self.cut = ended.is_some();
        if aside.is_some() && ended.is_none() {
            self.used = used + (clock::now() - start);
            self.page().aside = aside;
            return None;
        }
        match (r, ended) {
            (Ok(x), None) => return Some(x),
            (Err(t), None) => {
                let why = self.vm.describe(t.value());
                self.give_up(Cut::OffForError(why));
            }
            (_, Some(why)) => self.was_cut(why, used + (clock::now() - start)),
        }
        None
    }
    fn was_cut(&mut self, why: Ended, used: Duration) {
        let what = match why {
            Ended::Memory => return self.give_up(Cut::OffForMemory),
            Ended::Asked => "A script was ended, as something else had to come first.".into(),
            Ended::Time => {
                self.overlong += 1;
                self.news.push(Cut::TooLong(used));
                let used = used.as_secs_f64();
                format!("A script was ended, as it ran for {used:.1} seconds.")
            }
        };
        page(&mut self.vm).console.push(what);
        if self.overlong >= CHANCES {
            self.give_up(Cut::OffForTime);
        }
    }
    /// Whether a script was ended, or all of them, since this was asked last.
    pub fn news(&mut self) -> Vec<Cut> {
        std::mem::take(&mut self.news)
    }
    /// The program that shows the page has little memory left. Lets go of what
    /// can be had again: pictures that are not on the screen, and what scripts
    /// have dropped.
    pub fn give_back(&mut self) {
        crate::scene::pictures::give_back(&mut self.vm);
        self.vm.collect_garbage();
    }
    /// That was not enough. Ends the scripts as if they had filled their heap.
    /// What is there stays and can be read.
    pub fn stop_for_memory(&mut self) {
        if self.stopped {
            return;
        }
        self.end_aside();
        if !self.stopped {
            self.give_up(Cut::OffForMemory);
        }
        self.vm.collect_garbage();
    }
    fn give_up(&mut self, cut: Cut) {
        let why = match &cut {
            Cut::OffForMemory => "they need too much memory",
            Cut::OffForError(why) => why,
            _ => "they took too long too often",
        };
        page(&mut self.vm)
            .console
            .push(format!("The page's scripts were stopped: {why}"));
        self.news.push(cut);
        self.stopped = true;
        self.page().aside = None;
        self.due.clear();
        // Whoever reads the page has gone there, whether it heard of it or not.
        if let Some((x, y)) = self.going.take() {
            goes_to(&mut self.vm, x, y);
        }
        workers::end_all(self.page(), "the page's scripts are off");
        #[cfg(feature = "offline")]
        self.page().wire.borrow_mut().pass_all();
        reader::go_silent(&mut self.vm);
        let sheets = crate::css::sheets::asked(&mut self.vm);
        self.page().wire.borrow_mut().keep_only(&sheets);
        // Laying the page out still takes memory.
        self.vm.collect_garbage();
    }

    /// Gives a worker its turn. What takes it long is put aside, and nothing
    /// that goes wrong in it ends the page's own scripts.
    fn work(&mut self, id: u32) {
        let slice = workers::slice(self.loading().loaded);
        let vm = &mut self.vm;
        let mark = vm.mark();
        let began = clock::now();
        let patience = page(vm).options.patience;
        vm.set_deadline(Some(began + patience));
        vm.set_rest(Some(began + slice));
        let ready = vm.tidy();
        let room = workers::room(vm);
        let lent = vm.lend(room);
        let done = ready.and_then(|()| workers::work(vm, id));
        let made = vm.take_back(lent);
        page(vm);
        let shut = vm.heap.is_shut().then_some(Ended::Memory);
        let ended = vm.ended().or(shut);
        let aside = rest::set_aside(vm, false);
        if ended.is_some() {
            crate::cut::tidy(vm);
        }
        vm.set_deadline(None);
        workers::after(vm, id, done, ended, aside, clock::now() - began);
        vm.release(mark);
        // The page has to get the room of a worker that has ended.
        vm.clear_registers();
        if ended == Some(Ended::Memory) {
            // Only now nothing leads to what that worker has made.
            vm.collect_garbage();
            vm.reopen();
        }
        workers::keep_within(vm, id, made);
    }

    /// Takes in more of the document. Reads it and runs the scripts in it as
    /// far as that goes in a moment; [`LivePage::step`] does the rest.
    pub fn read(&mut self, html: &str) {
        let doc = self.page().doc();
        crate::ahead::look(&mut self.vm, html);
        crate::performance::page_came(&mut self.vm, html.len(), false);
        reader::push(&mut self.vm, doc, html);
        self.read_on();
    }
    /// What the server says the document is, such as `text/html;
    /// charset=utf-8`. To be called before any of it is handed over, and only
    /// when it is HTML or XML.
    pub fn set_type(&mut self, content_type: &str) {
        let essence = crate::script::essence(content_type);
        self.bytes.label = crate::charset::of_type(content_type);
        self.bytes.xml = !matches!(&*essence, "" | "text/html");
        if !self.bytes.xml {
            return;
        }
        let p = self.page();
        let doc = p.doc();
        if let Some(d) = p.dom.document_mut(doc) {
            d.html = false;
            d.content_type = essence;
        }
        reader::begin(&mut self.vm, doc, false);
    }
    /// Takes in more of the document as it came from the network. The encoding
    /// is found out from its first bytes.
    pub fn read_bytes(&mut self, bytes: &[u8]) {
        self.take_bytes(bytes, false);
        self.read_on();
    }
    fn take_bytes(&mut self, bytes: &[u8], last: bool) {
        crate::performance::page_came(&mut self.vm, bytes.len(), last);
        let (text, found) = self.bytes.read(bytes, last);
        let p = self.page();
        let doc = p.doc();
        if let (Some(e), Some(d)) = (found, p.dom.document_mut(doc)) {
            d.charset = e.name().into();
        }
        crate::ahead::look(&mut self.vm, &text);
        reader::push(&mut self.vm, doc, &text);
    }
    /// The document has ended.
    pub fn end(&mut self) {
        self.take_bytes(&[], true);
        let doc = self.page().doc();
        reader::end(&mut self.vm, doc);
        self.read_on();
    }
    /// Goes on with the document where it had to wait. What is there of it is
    /// read before anything that its scripts have asked for is done, as when it
    /// comes in one piece: they count on finding the rest.
    fn reads_on(&mut self) -> bool {
        let end = clock::now() + MOMENT;
        let mut did = false;
        while self.advance() {
            did = true;
            // Each piece counts as a step, so that a long document lets other
            // things come between and is drawn as often as it always was.
            let is_turn = (self.in_a_row + 1) % (MANY / 2) == 0;
            let p = self.page();
            let shows = p.options.early && crate::first::is_due(p);
            if self.stopped || is_turn || shows || clock::now() >= end {
                break;
            }
            self.in_a_row += 1;
        }
        did
    }
    fn read_on(&mut self) {
        let end = clock::now() + MOMENT;
        while self.advance() && clock::now() < end {
            let p = self.page();
            if p.options.early && crate::first::is_due(p) {
                break;
            }
        }
    }
    /// Reads a little further in a page whose scripts are off. False at the end
    /// of what is there, or when the document is too large for the reader.
    fn read_silently(&mut self) -> bool {
        let most = self.vm.beside_limit + crate::budget::LEEWAY;
        if self.vm.heap.beside >= most || self.page().dom.is_cut {
            return false;
        }
        self.silently(|vm| {
            let doc = page(vm).doc();
            let more = reader::advance(vm, doc);
            crate::image::without_scripts(vm);
            more
        }) == Ok(true)
    }
    /// Does something for which no script gets any time.
    fn silently<T>(&mut self, run: impl FnOnce(&mut Vm) -> T) -> T {
        let mark = self.vm.mark();
        self.vm.set_deadline(Some(clock::now()));
        let out = run(&mut self.vm);
        self.vm.set_deadline(None);
        self.vm.release(mark);
        out
    }
    fn advance(&mut self) -> bool {
        if self.stopped {
            return self.read_silently();
        }
        if self.is_aside() || !self.due.is_empty() {
            return false;
        }
        let p = self.page();
        if crate::first::waits_for_fonts(p) || crate::first::has_enough(p) {
            return false;
        }
        self.in_a_window(|vm| {
            let doc = page(vm).doc();
            reader::advance(vm, doc)
        })
    }
    /// Whether a turn did something. Nothing else is begun when it was ended or
    /// put aside, so that the program has the page back.
    fn did(&mut self, run: impl FnOnce(&mut Vm) -> Res<bool>) -> bool {
        self.long_turn(run) == Some(true) || self.cut || self.is_aside()
    }
    /// Has each window do something until one of them did.
    fn in_a_window(&mut self, what: impl Fn(&mut Vm) -> Res<bool>) -> bool {
        let all = crate::frame::windows(self.page());
        all.into_iter().any(|r| {
            let live = crate::frame::is_live(self.page(), r);
            live && self.did(|vm| {
                page(vm).ran_in = r;
                vm.in_realm(r, &what)
            })
        })
    }
    /// Whether a script waits for its turn that could have it at once.
    pub fn has_due(&mut self) -> bool {
        let now = self.now();
        let tasks = &self.page().tasks;
        tasks.has_ready() || tasks.next_timer().is_some_and(|t| t <= now)
    }
    /// How far the page has come.
    pub fn loading(&mut self) -> Loading {
        let stage = reader::stage(&mut self.vm);
        let others = self.page().part::<reader::Readers>().holds as usize;
        let p = self.page();
        Loading {
            read: stage != Stage::Reading,
            loaded: stage == Stage::Loaded && p.ready_state == "complete",
            scripts: p.scripts.count(),
            sheets: p.scripts.sheets as usize,
            others,
        }
    }

    /// Puts in what lays the page out, for the scripts that ask where things
    /// are. Without it no element has a box.
    pub fn set_layout(&mut self, engine: Option<Box<dyn crate::layout::Layout>>) {
        crate::layout::set(self.page(), engine);
    }
    /// Lays the page out as far as anything has changed since the last time, and
    /// tells how large it is in CSS pixels. `None` when it was given no fonts.
    /// [`crate::flow::read`] shows where everything is.
    pub fn lay_out(&mut self) -> Option<[f32; 2]> {
        crate::flow::lay_out(&mut self.vm)
    }
    /// Tells that text measures something else now, since a font has come.
    pub fn fonts_changed(&mut self) {
        crate::boxes::fonts_changed(self.page());
    }
    /// Tells that boxes may have moved: the page was laid out anew, or
    /// scrolled.
    pub fn laid_out(&mut self) {
        crate::layout::changed(self.page());
    }

    /// Does one thing that is due, or waits for the network up to `wait`.
    pub fn step(&mut self, wait: Duration) -> Status {
        // What is held while it is seen to is let go for good, also where no
        // script runs, as when a file is there. It would stay for as long as the
        // page does, and all that it hangs on.
        let mark = self.vm.mark();
        let status = self.do_step(wait);
        self.vm.release(mark);
        status
    }
    fn do_step(&mut self, wait: Duration) -> Status {
        #[cfg(feature = "offline")]
        crate::offline::look(&mut self.vm);
        if self.stopped {
            // Its pictures and styles still come: it is there to be read.
            return match () {
                () if self.read_silently() => Status::Busy,
                () if !page(&mut self.vm).wire.borrow().busy() => Status::Stopped,
                () if self.arrive(wait) => Status::Busy,
                () => Status::Waiting,
            };
        }
        if self.go_on() {
            return Status::Busy;
        }
        crate::first::see_to_scripts(&mut self.vm);
        // A page may give itself something to do without end. What it has asked
        // for comes all the same, and it is drawn.
        self.in_a_row += 1;
        if (self.in_a_row == MANY || self.is_late()) && self.arrive(Duration::ZERO) {
            return Status::Busy;
        }
        // Nor does what has not been read of it wait, or a timer. Each has a turn
        // of its own: a frame that loads again and again always has something
        // left to read, and no timer would run.
        if self.in_a_row == MANY / 2 && self.did(crate::task::run_timer_turn) {
            return Status::Busy;
        }
        if self.in_a_row == MANY + MANY / 2
            && (self.advance() || self.in_a_window(reader::finish_loading))
        {
            return Status::Busy;
        }
        if self.in_a_row >= MANY * 2 {
            self.in_a_row = 0;
            if self.draws(true) {
                return Status::Busy;
            }
        }
        if let Some(id) = workers::next_hungry(self.page()) {
            if self.loading().loaded {
                self.work(id);
                return Status::Busy;
            }
        }
        if self.did(crate::task::run_ready)
            || self.reads_on()
            || self.in_a_window(reader::finish_loading)
        {
            return Status::Busy;
        }
        if self.arrive(Duration::ZERO) || self.did(crate::task::run_timer) {
            return Status::Busy;
        }
        self.in_a_row = 0;
        // Each answer that is on its way may change the page once more.
        let busy = page(&mut self.vm).wire.borrow().busy();
        if self.draws(busy) {
            return Status::Busy;
        }
        // Nothing is due. While a page still loads, what comes next calls
        // functions of the same scripts that have not run yet, and each of
        // them would have its text unpacked again.
        let rests = !busy && self.loading().loaded;
        let packs = !self.page().options.keeps_scripts;
        if packs && (rests || self.vm.is_code_heavy()) && self.vm.pack_scripts() {
            return Status::Busy;
        }
        let busy = self.page().wire.borrow().busy();
        let now = self.now();
        let idle = self.page().tasks.next_idle(now).filter(|_| !busy);
        if idle.is_some_and(|t| t <= now) {
            self.long_turn(crate::task::run_idle);
            return Status::Busy;
        }
        if !busy && self.loading().loaded && crate::intersection::look_further(self.page()) {
            return Status::Busy;
        }
        // Workers have the time that the page leaves over.
        if let Some(id) = workers::next(self.page()) {
            self.work(id);
            return Status::Busy;
        }
        let now = self.now();
        let frame = self.next_frame(now, busy);
        let p = page(&mut self.vm);
        let first = crate::first::until(p);
        let load = reader::until(p);
        let next = [
            frame,
            idle,
            p.tasks.next_timer(),
            first,
            load,
            workers::next_timer(p),
        ];
        let next = next.into_iter().flatten().min();
        // Sound that was planned has to be asked for in time.
        #[cfg(feature = "sound")]
        let next = match crate::audio::wakes(&mut self.vm).map(|t| now + t) {
            Some(t) => Some(next.map_or(t, |n| n.min(t))),
            None => next,
        };
        let wait = next.map_or(wait, |t| wait.min(t.saturating_duration_since(now)));
        if busy {
            if self.arrive(wait) {
                return Status::Busy;
            }
            return next.map_or(Status::Waiting, Status::Until);
        }
        next.map_or(Status::Idle, Status::Until)
    }
    /// When the next frame is due, if the page wants one. It comes later when
    /// there is something else to do meanwhile.
    fn next_frame(&mut self, now: Instant, has_more: bool) -> Option<Instant> {
        let took = self.frame_took;
        let p = page(&mut self.vm);
        let wants = p.tasks.wants_frame()
            || crate::layout::is_stale(p)
            || crate::css::motion::is_waiting(p);
        let every = match has_more {
            true => p.options.frame.max(took * (BETWEEN + 1)),
            false => p.options.frame,
        };
        // Nobody sees them, but some pages wait for one to go on.
        let every = match crate::ui::is_hidden(p) {
            true => every.max(UNSEEN),
            false => every,
        };
        wants.then(|| p.tasks.last_frame.map_or(now, |t| t + every))
    }
    fn draws(&mut self, has_more: bool) -> bool {
        let now = self.now();
        let is_due = self.next_frame(now, has_more).is_some_and(|t| t <= now);
        if is_due {
            let from = clock::now();
            self.long_turn(|vm| crate::task::run_frame(vm).map(|()| true));
            self.frame_took = clock::now() - from;
            self.in_frame = self.is_aside();
        }
        is_due
    }
    /// Whether something in view is on its way, so that the next frame will look
    /// otherwise.
    pub fn is_moving(&mut self) -> bool {
        crate::css::motion::is_moving(page(&mut self.vm))
    }
    /// Whether it is time to see what has come from the network.
    fn is_late(&mut self) -> bool {
        let now = self.now();
        let p = self.page();
        let is_seen = crate::first::is_told(p);
        let holds = p.options.early && p.scripts.sheets > 0;
        (is_seen || holds) && self.heard.is_none_or(|t| now >= t + LIES)
    }
    /// Tells the windows of what they were not given.
    fn tell_withheld(&mut self) {
        let all = self.page().wire.borrow_mut().take_withheld();
        for it in all {
            crate::embedding::tell(&mut self.vm, it);
        }
    }
    fn arrive(&mut self, wait: Duration) -> bool {
        let wire = page(&mut self.vm).wire.clone();
        let got = wire.borrow_mut().poll(wait);
        if !matches!(&got, Some((_, Arrival::Head(_) | Arrival::Data(_)))) {
            self.heard = Some(self.now());
        }
        self.tell_withheld();
        let early = wire.borrow_mut().take_news();
        let has_news = !early.is_empty();
        if has_news {
            crate::preload::heard(&mut self.vm, early);
        }
        let Some((id, what)) = got else {
            return has_news;
        };
        #[cfg(feature = "offline")]
        if crate::offline::serving::sent_on(&mut self.vm, id, &what) {
            return true;
        }
        let whose = wire.borrow().whose(id);
        if let Arrival::Head(head) = &what {
            // What comes for a frame clears what the site keeps there, and is
            // seen to where the page is put into it.
            if !crate::frame::waits_for(self.page(), id) {
                let asked = wire.borrow().asked_of(id);
                if let Some((asked, knows)) = asked {
                    crate::clearing::came(&mut self.vm, whose, &asked, head, knows);
                }
            }
        }
        let trip = wire.borrow_mut().went(id, &what);
        if let Some(t) = trip {
            crate::performance::went(&mut self.vm, t);
        }
        if matches!(what, Arrival::Done | Arrival::Failed(_)) {
            wire.borrow_mut().over(id);
        }
        if workers::arrived(&mut self.vm, id, &what) {
            self.tell_withheld();
            return true;
        }
        #[cfg(feature = "offline")]
        if crate::offline::jobs::arrived(&mut self.vm, id, &what) {
            return true;
        }
        let Some(what) = workers::keep(self.page(), whose, id, what) else {
            return true;
        };
        let take = |vm: &mut Vm| {
            page(vm).ran_in = whose;
            vm.in_realm(whose, |vm| take(vm, id, &what))
        };
        if self.stopped {
            _ = self.silently(take);
        } else {
            self.long_turn(|vm| rest::closed(vm, take));
        }
        true
    }
    /// What the page wants of the program since the last time it asked.
    pub fn asks(&mut self) -> Vec<crate::ask::Ask> {
        crate::ask::take(&mut self.vm)
    }
    /// Where the page's clock stands; [`Status::Until`] is in its time.
    pub fn now(&mut self) -> Instant {
        page(&mut self.vm).tasks.now()
    }
    /// Runs until nothing is left to do, or until the time is up.
    pub fn run(&mut self, limit: Duration) -> Status {
        let end = self.now() + limit;
        loop {
            let now = self.now();
            if now >= end {
                return Status::Busy;
            }
            match self.step(end - now) {
                Status::Until(t) if t >= end => return Status::Until(t),
                Status::Until(t) => {
                    std::thread::sleep(t.saturating_duration_since(now));
                }
                Status::Busy | Status::Waiting => {}
                s => return s,
            }
        }
    }
    /// Lets so much time pass on the page's own clock, which is moved on over
    /// the pauses in between, so that no test has to sit them out. [`Self::run`]
    /// comes back at once when nothing is due within its time.
    #[cfg(test)]
    pub(crate) fn pass(&mut self, time: Duration) {
        let end = self.now() + time;
        while self.now() < end {
            match self.step(Duration::ZERO) {
                Status::Until(t) => self.page().tasks.skip_to(t.min(end)),
                Status::Idle | Status::Stopped => self.page().tasks.skip_to(end),
                Status::Busy | Status::Waiting => {}
            }
        }
    }
    /// Runs a script as if the page had done so, for tests and tools.
    pub fn eval(&mut self, source: &str) -> Result<String, String> {
        let mut out = Err("stopped".to_string());
        self.turn(|vm| {
            out = match vm.eval_script(source, "eval") {
                Ok(v) => Ok(vm.describe(v)),
                Err(t) if t.is_stopped() => return Err(t),
                Err(t) => Err(vm.describe(t.value())),
            };
            Ok(())
        });
        out
    }
    /// A person tapped the element with this number. False when there is no
    /// such element any more. When scripts are off, true means that the page
    /// has changed: a tick, or details that open. Links and forms are left to
    /// the program then.
    pub fn tap(&mut self, node: u32) -> bool {
        if self.stopped {
            return self.unheard(node, crate::ui::tap_alone);
        }
        self.on_node(node, true, |vm, n| crate::ui::tap(vm, n, (0.0, 0.0)))
    }
    /// Whoever is there has left the whole screen by themselves.
    pub fn leaves_whole_screen(&mut self) {
        self.later(|p| {
            _ = p.turn(|vm| {
                crate::whole::leave_all(vm);
                Ok(())
            });
        });
    }
    /// How large the film is that the page asked for in the same way.
    pub fn film_is(&mut self, node: u32, size: [u32; 2]) {
        let Some(n) = kobo_dom::NodeId::from_raw(node) else {
            return;
        };
        self.later(move |p| {
            if p.stopped || p.page().dom.is_free(node) {
                return;
            }
            _ = p.turn(|vm| {
                crate::windows::in_realm_of(vm, n, |vm| {
                    crate::media::film_is(vm, n, size);
                    Ok(())
                })
            });
        });
    }
    /// How the sound is doing that the page asked for in
    /// [`crate::ask::Ask::Sound`]. What the element is that plays it need not
    /// be in the document.
    pub fn heard(&mut self, node: u32, how: crate::sound::Heard) {
        let Some(n) = kobo_dom::NodeId::from_raw(node) else {
            return;
        };
        self.later(move |p| {
            if p.stopped || p.page().dom.is_free(node) {
                return;
            }
            _ = p.turn(|vm| {
                crate::windows::in_realm_of(vm, n, |vm| {
                    crate::media::heard(vm, n, how);
                    Ok(())
                })
            });
        });
    }
    /// Somebody entered this in the control with this number.
    pub fn fill(&mut self, node: u32, entry: &crate::fill::Entry) -> bool {
        let entry = entry.clone();
        if self.stopped {
            return self.unheard(node, |vm, n| {
                crate::fill::fill(vm, n, &entry).map(|()| true)
            });
        }
        self.on_node(node, false, move |vm, n| crate::fill::fill(vm, n, &entry))
    }
    /// What the control with this number is, and what it says. `None` when it
    /// takes nothing but taps.
    pub fn control(&mut self, node: u32) -> Option<crate::control::Control> {
        let n = kobo_dom::NodeId::from_raw(node)?;
        let p = page(&mut self.vm);
        if p.dom.is_free(node) || !p.dom.node(n).connected {
            return None;
        }
        crate::windows::in_realm_of(&mut self.vm, n, |vm| crate::control::describe(vm, n))
    }
    /// The field that has the focus, for a page that puts it there itself when
    /// something else is tapped.
    pub fn typed_in(&mut self) -> Option<u32> {
        crate::control::typed_in(&mut self.vm).map(kobo_dom::NodeId::raw)
    }
    /// What the page has to say about what a control holds, empty when that
    /// will do.
    pub fn complaint(&mut self, node: u32) -> String {
        let Some(n) = kobo_dom::NodeId::from_raw(node) else {
            return String::new();
        };
        if self.page().dom.is_free(node) {
            return String::new();
        }
        crate::windows::in_realm_of(&mut self.vm, n, |vm| {
            crate::validity::message(vm, n).to_str()
        })
    }
    /// Sends the form this button or field belongs to, or presses Return in a
    /// field that belongs to none.
    pub fn send(&mut self, node: u32) -> bool {
        if self.stopped {
            return self.unheard(node, |vm, n| crate::fill::send(vm, n).map(|()| true));
        }
        self.on_node(node, false, crate::fill::send)
    }
    /// Does something to a page whose scripts are off. It is told as ever, as
    /// that is what changes the page in the end, but there is nobody to listen.
    fn unheard(
        &mut self,
        node: u32,
        what: impl FnOnce(&mut Vm, kobo_dom::NodeId) -> Res<bool>,
    ) -> bool {
        let Some(n) = kobo_dom::NodeId::from_raw(node) else {
            return false;
        };
        let p = page(&mut self.vm);
        if p.dom.is_free(node) || !p.dom.node(n).connected {
            return false;
        }
        let mark = self.vm.mark();
        let done = crate::windows::in_realm_of(&mut self.vm, n, |vm| {
            let p = page(vm);
            p.listeners.clear();
            // Handlers written into the page would become listeners.
            p.scripting = false;
            what(vm, n)
        });
        self.vm.drop_script_jobs();
        self.vm.release(mark);
        matches!(done, Ok(true))
    }
    fn on_node(
        &mut self,
        node: u32,
        may_rest: bool,
        what: impl FnOnce(&mut Vm, kobo_dom::NodeId) -> Res<()> + 'static,
    ) -> bool {
        let Some(n) = kobo_dom::NodeId::from_raw(node) else {
            return false;
        };
        let p = page(&mut self.vm);
        if self.stopped || p.dom.is_free(node) || !p.dom.node(n).connected {
            return false;
        }
        self.frame_took = Duration::ZERO;
        if self.is_aside() || !self.due.is_empty() {
            // The turn may take the element away, and then nothing comes of it.
            self.later(move |p| _ = p.on_node(node, may_rest, what));
            return true;
        }
        let run = |vm: &mut Vm| crate::windows::in_realm_of(vm, n, |vm| what(vm, n));
        let run = |vm: &mut Vm| {
            let ours = rest::takes(vm);
            rest::opened(vm, ours && may_rest, run).map(|()| true)
        };
        self.long_turn(run).is_some() || self.is_aside()
    }
    /// The program has scrolled the page to here.
    pub fn scrolled_to(&mut self, x: f64, y: f64) {
        // Nobody is told of it once the scripts are off, but the page is read
        // on, and there are pictures that wait until it has come to them.
        if self.stopped {
            self.silently(|vm| {
                goes_to(vm, x, y);
                _ = crate::image::look_near(vm);
            });
            return;
        }
        self.going = Some((x, y));
        self.later(move |p| {
            p.going = p.going.filter(|&to| to != (x, y));
            _ = p.turn(|vm| {
                goes_to(vm, x, y);
                Ok(())
            });
        });
    }
    /// How far down the page is scrolled now, if that is somewhere else than
    /// before so that what was read stays in its place: something above it has
    /// grown or has gone. To be asked after each [`LivePage::scene`].
    pub fn moved_to(&mut self) -> Option<f64> {
        crate::keeping::moved(page(&mut self.vm))
    }
    /// Whether the page was laid out anew since this was last asked and nobody
    /// can say where in it that is which was read before. Otherwise it is
    /// where [`LivePage::moved_to`] says, or where it was.
    pub fn has_lost_place(&mut self) -> bool {
        crate::keeping::is_lost(page(&mut self.vm))
    }
    /// Where a tap on the element with this number leads if no script minds,
    /// so that the program can go there while a turn is put aside. The second
    /// is whether there is a script that would hear of the tap.
    pub fn link(&mut self, node: u32) -> Option<(String, bool)> {
        let n = kobo_dom::NodeId::from_raw(node)?;
        if self.page().dom.is_free(node) {
            return None;
        }
        let link = crate::ui::link_from(&mut self.vm, n);
        // Its listeners are still there when scripts are off.
        link.map(|(to, heard)| (to, heard && !self.stopped))
    }
    /// The address of the document now, which a script or a link to a place in
    /// the page may have changed.
    pub fn address(&mut self) -> String {
        let p = page(&mut self.vm);
        let doc = p.doc();
        p.dom
            .document(doc)
            .map_or_else(String::new, |d| d.url.clone())
    }
    /// True once: as soon as the page can be shown for the first time, though
    /// the rest of it has yet to be read and its later scripts have yet to run.
    /// All sheets are there by then, text is on the screen, and either the
    /// place that is being read is well below the screen or the document has
    /// been read to its end. A page that says nothing before its scripts have
    /// run is one that waits for them.
    ///
    /// To be asked after each step, also while the page is busy. It costs next
    /// to nothing when nothing has changed, and [`LivePage::scene`] has little
    /// left to do when it is true.
    pub fn first_screen(&mut self) -> bool {
        crate::first::ask(&mut self.vm)
    }
    /// The page as it is to be painted. `None` before there is anything to
    /// see, and where no layout has been set up. The numbers of its targets
    /// stay those of the same elements until the next one is made, whatever
    /// becomes of the page meanwhile.
    pub fn scene(&mut self) -> Option<std::rc::Rc<kobo_paint::Scene>> {
        let fonts = self.page().options.book.clone()?;
        let scene = crate::scene::scene(&mut self.vm, &fonts)?;
        let targets = scene.targets.iter().map(|t| t.node);
        crate::first::keep_targets(self.page(), targets);
        // No frame looks for those that wait once the scripts are off.
        if self.stopped {
            self.silently(|vm| _ = crate::image::look_near(vm));
        }
        crate::image::seen(&mut self.vm);
        // Scripts may have put other pictures there since the last one.
        crate::image::hurry(&mut self.vm);
        Some(std::rc::Rc::new(scene))
    }
    /// The page after `last`, which has to be what [`LivePage::scene`] or this
    /// gave last. `None` if more is different than how a few boxes are moved or
    /// faded as a whole: then the page has to be put together again.
    #[cfg(feature = "movement")]
    pub fn scene_after(
        &mut self,
        last: &kobo_paint::Scene,
    ) -> Option<std::rc::Rc<kobo_paint::Scene>> {
        let fonts = self.page().options.book.clone()?;
        let scene = crate::scene::again::again(&mut self.vm, &fonts, last)?;
        Some(std::rc::Rc::new(scene))
    }
    /// The same for a program that may have something better to do. Once `over`
    /// says yes there is no scene, and the rest is left for the next time.
    pub fn scene_unless(
        &mut self,
        over: std::rc::Rc<dyn Fn() -> bool>,
    ) -> Option<std::rc::Rc<kobo_paint::Scene>> {
        self.unless(over, Self::scene).flatten()
    }
    /// Does something with the page for which it may have to be laid out:
    /// `over` is asked again and again meanwhile. `None` if it said yes, as
    /// what has come out may then be that of a page half done.
    pub fn unless<R>(
        &mut self,
        over: std::rc::Rc<dyn Fn() -> bool>,
        what: impl FnOnce(&mut Self) -> R,
    ) -> Option<R> {
        let said = std::rc::Rc::new(std::cell::Cell::new(false));
        let says = said.clone();
        self.page().over = Some(std::rc::Rc::new(move || {
            says.set(says.get() || over());
            says.get()
        }));
        let out = what(self);
        self.page().over = None;
        (!said.get()).then_some(out)
    }
    /// Puts the pixels of the pictures that are seen from `top` to `bottom` in
    /// a scene and takes those of the others out. To be called before a screen
    /// is painted.
    pub fn develop(&mut self, scene: &mut std::rc::Rc<kobo_paint::Scene>, top: f32, bottom: f32) {
        let density = self.page().options.scale as f32;
        self.develop_at(scene, top, bottom, density, true);
    }
    pub(crate) fn develop_at(
        &mut self,
        scene: &mut std::rc::Rc<kobo_paint::Scene>,
        top: f32,
        bottom: f32,
        density: f32,
        stuck: bool,
    ) {
        let scene = std::rc::Rc::make_mut(scene);
        crate::scene::pictures::develop(&mut self.vm, scene, top, bottom, density, stuck);
    }
    /// Puts the pixels of the pictures of another screen in as well, so that it
    /// can be painted before it is turned to. Those of the one in front stay.
    /// `None` when there is no room for them, see
    /// [`develop_beside`](crate::scene::pictures::develop_beside).
    pub fn develop_beside(
        &mut self,
        scene: &mut std::rc::Rc<kobo_paint::Scene>,
        top: f32,
        bottom: f32,
    ) -> Option<Vec<usize>> {
        let density = self.page().options.scale as f32;
        let scene = std::rc::Rc::make_mut(scene);
        crate::scene::pictures::develop_beside(&mut self.vm, scene, top, bottom, density)
    }
    /// Whether the page has more text than can be laid out. What is shown of it
    /// goes by what was there before.
    pub fn leaves_text_out(&mut self) -> bool {
        crate::boxes::leaves_text_out(self.page())
    }
    /// Who makes pixels of the files of pictures. Without one they are not
    /// kept.
    pub fn set_decoder(&mut self, d: Box<dyn crate::scene::pictures::Decoder>) {
        crate::scene::pictures::set_decoder(&mut self.vm, d);
    }
    /// What there is to play sound with. Until this is said no page starts any.
    #[cfg(feature = "sound")]
    pub fn set_sound_means(&mut self, m: crate::audio::Means) {
        crate::audio::set_means(&mut self.vm, m);
    }
    /// Who reads files of sound that are not plain waves.
    #[cfg(feature = "sound")]
    pub fn set_sound_decoder(&mut self, d: Box<dyn crate::audio::Decoder>) {
        crate::audio::set_decoder(&mut self.vm, d);
    }
    /// Whether something is heard now or in a moment, so that
    /// [`LivePage::pull_sound`] has something to give. To be asked after a step.
    #[cfg(feature = "sound")]
    pub fn plays_sound(&mut self) -> bool {
        !self.stopped && crate::audio::plays(&mut self.vm)
    }
    /// Fills `out` with what is heard next at `rate` frames a second, one frame
    /// of `channels` values after the other. The time of the page's sound goes
    /// by what was asked for here. False once there is nothing more to be
    /// heard, and whoever plays it may stop asking.
    #[cfg(feature = "sound")]
    pub fn pull_sound(&mut self, rate: f64, channels: usize, out: &mut [f32]) -> bool {
        out.fill(0.0);
        if self.stopped {
            return false;
        }
        // A script in the middle of its turn is not to be disturbed, and to
        // wait for it here would take just as long as the silence does.
        if self.is_aside() || !self.due.is_empty() {
            return true;
        }
        if !crate::audio::plays(&mut self.vm) {
            return false;
        }
        self.act(|vm| crate::audio::pull(vm, rate, channels, out))
            .unwrap_or(false)
    }
    /// Lets pictures have threads of their own and more room than a reader has.
    /// Without this they are decoded when a screen is put together, by the
    /// thread that does it.
    #[cfg(any(test, feature = "helpers"))]
    pub fn set_picture_means(&mut self, m: crate::scene::pictures::Means) {
        crate::scene::pictures::set_means(&mut self.vm, m);
    }
    /// Whether there are any that may move.
    #[cfg(any(test, feature = "helpers"))]
    pub fn has_moving_pictures(&mut self) -> bool {
        crate::scene::pictures::reels::has_any(&mut self.vm)
    }
    /// Goes on with the pictures that move and are seen, where it is time for
    /// it. What shows them has to be developed and painted again.
    #[cfg(any(test, feature = "helpers"))]
    pub fn play_pictures(&mut self, now: Instant) -> crate::scene::pictures::reels::Played {
        crate::scene::pictures::reels::play(&mut self.vm, now)
    }
    /// As [`LivePage::develop`], but waits for all pictures that are seen.
    pub fn develop_all(
        &mut self,
        scene: &mut std::rc::Rc<kobo_paint::Scene>,
        top: f32,
        bottom: f32,
    ) {
        let density = self.page().options.scale as f32;
        let scene = std::rc::Rc::make_mut(scene);
        crate::scene::pictures::develop_all(&mut self.vm, scene, top, bottom, density);
    }
    /// Whether other threads have decoded pictures since the last screen was put
    /// together, and how many they still have to decode.
    pub fn developed(&mut self) -> (bool, usize) {
        crate::scene::pictures::made(&mut self.vm)
    }
    /// Whether one of those is seen on that screen. The others are made ahead.
    pub fn awaits_pictures(&mut self) -> bool {
        crate::scene::pictures::is_awaited(&mut self.vm)
    }
    /// Whether pictures have come that the last scene does not have, and how
    /// many it still waits for.
    pub fn pictures(&mut self) -> (bool, usize) {
        let news = crate::scene::pictures::has_news(&mut self.vm);
        (news, crate::scene::pictures::waiting(&mut self.vm))
    }
    /// Whether the last scene has a hole on the screen in front that a picture
    /// can fill by now: when `all` is asked for, only once no other picture is
    /// on its way there.
    pub fn can_fill_the_screen(&mut self, all: bool) -> bool {
        match all {
            true => crate::image::has_filled_the_screen(&mut self.vm),
            false => crate::image::has_filled(&mut self.vm),
        }
    }
    /// The bytes of the files and the pixels that are kept of pictures.
    pub fn picture_bytes(&mut self) -> usize {
        crate::scene::pictures::bytes(&mut self.vm)
    }
    /// The faces the scene was laid out with.
    pub fn fonts(&mut self) -> std::rc::Rc<kobo_paint::FontBook> {
        self.page().options.book.clone().unwrap_or_default()
    }
    /// What the page that is asked for next may hear of this one, which leads
    /// there.
    pub fn referrer(&mut self, to: &crate::ask::Navigation) -> Option<String> {
        let url = crate::url::Url::parse(&to.url, None)?;
        self.silently(|vm| {
            let own = crate::handler::page_url(vm);
            // A frame in it speaks for itself, and is not what the reader saw.
            if !to.referrer || to.from != crate::url::origin(&own) {
                return None;
            }
            let policy = match to.policy {
                "" => crate::fetch::policy::of_page(vm),
                own => own,
            };
            crate::fetch::policy::referrer(policy, &own, &url)
        })
    }
    /// The address and the title of the window that lies over the page, if
    /// there is one.
    pub fn window(&mut self) -> Option<(String, String)> {
        let p = self.page();
        crate::frame::popup::front(p)?;
        let doc = crate::frame::popup::front_doc(p);
        let address = p.dom.document(doc).map_or("", |d| &d.url).to_string();
        Some((address, crate::document::title_of(p, doc)))
    }
    /// Closes that window. False when there is none.
    pub fn close_window(&mut self) -> bool {
        self.turn(|vm| Ok(crate::frame::popup::close_front(vm))) == Some(true)
    }
    /// The page is shown in a window of another size, or enlarged.
    pub fn resize(&mut self, width: u32, height: u32, scale: f64) {
        self.page().options.scale = scale;
        crate::viewport::set(self.page(), width, height);
        self.later(|p| _ = p.turn(crate::css::resized));
    }
    /// How much smaller than usual the page is shown, 1 for not at all: its
    /// window is that much wider than the screen.
    pub fn zoom(&mut self) -> f64 {
        crate::viewport::zoom(self.page())
    }
    /// What the page calls itself. `None` if that is nothing.
    pub fn title(&mut self) -> Option<String> {
        let page = self.page();
        let title = crate::document::title_of(page, page.doc());
        Some(title).filter(|title| !title.is_empty())
    }
    /// The page as it looks now, without scripts, for whoever lays it out.
    pub fn snapshot(&mut self) -> String {
        crate::snapshot::html(&mut self.vm)
    }
    /// The document as HTML.
    pub fn html(&mut self) -> String {
        let p = page(&mut self.vm);
        let doc = p.doc();
        kobo_dom::write::outer_html(&p.dom, doc, &Default::default()).to_str()
    }
}

#[cfg(test)]
mod tests {
    use super::{LivePage, Options, Status};
    use crate::net::{Arrival, Net};
    use std::time::Duration;

    /// A network that never answers.
    struct Silent;
    impl Net for Silent {
        fn start(&mut self, _: u64, _: crate::net::Request) {}
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            None
        }
        fn busy(&self) -> bool {
            true
        }
    }

    /// Has an answer for everything at once.
    #[derive(Default)]
    struct Ready(std::collections::VecDeque<(u64, Arrival)>);
    impl Net for Ready {
        fn start(&mut self, id: u64, r: crate::net::Request) {
            let head = crate::net::Head {
                status: 200,
                url: r.url,
                headers: vec![("Content-Type".into(), "text/css".into())],
                ..crate::net::Head::default()
            };
            let body = Arrival::Data(b"p { color: red }".to_vec());
            self.0
                .extend([(id, Arrival::Head(head)), (id, body), (id, Arrival::Done)]);
        }
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            self.0.pop_front()
        }
        fn busy(&self) -> bool {
            !self.0.is_empty()
        }
    }

    #[test]
    fn a_timer_turn_preserves_the_order_of_control_selection_events() {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<!doctype html><input id=a value=hello><textarea id=b>world</textarea>");
        p.end();
        p.run(Duration::from_millis(50));
        p.eval(
            "var log = [];
             for (const field of [a, b]) {
                 field.addEventListener('selectionchange', () => log.push(field.id));
             }",
        )
        .unwrap();
        // Put the forced turn at different points among the select and
        // selectionchange tasks. Changes to one field coalesce independently.
        for offset in 1..=6 {
            p.eval(
                "log.length = 0;
                 a.setSelectionRange(1, 2);
                 a.setSelectionRange(2, 3);
                 b.setSelectionRange(1, 2);
                 b.setSelectionRange(2, 3);
                 setTimeout(() => log.push('timer'), 0)",
            )
            .unwrap();
            assert_eq!(p.eval("log.length").as_deref(), Ok("0"));
            p.in_a_row = super::MANY / 2 - offset;
            p.run(Duration::from_millis(50));
            assert_eq!(p.eval("log.join()").as_deref(), Ok("a,b,timer"));
        }
        p.eval("log.length = 0; setTimeout(() => log.push('timer'), 0); a.setSelectionRange(0, 1)")
            .unwrap();
        p.in_a_row = super::MANY / 2 - 1;
        p.run(Duration::from_millis(50));
        assert_eq!(p.eval("log.join()").as_deref(), Ok("timer,a"));
    }

    #[test]
    fn the_text_of_scripts_is_packed_once_the_page_rests_and_not_while_it_loads() {
        let mut script = String::new();
        for i in 0..4000 {
            script += &format!("function f{i}(a) {{ return a + {i} }}\n");
        }
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read(&format!(
            "<!DOCTYPE html><script>{script}</script><p>text</p>"
        ));
        p.run(Duration::from_millis(20));
        p.vm.collect_garbage();
        p.run(Duration::from_millis(20));
        assert!(
            p.vm.pack_scripts(),
            "nobody has done it while more may come"
        );
        p.end();
        p.run(Duration::from_millis(50));
        assert!(!p.vm.pack_scripts(), "all of it is done");
        assert_eq!(p.eval("f7(1) + f3999(1)").as_deref(), Ok("4008"));
    }

    #[test]
    fn a_sheet_that_has_come_is_taken_in_while_a_long_page_is_still_being_read() {
        let options = Options {
            early: true,
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, Box::new(Ready::default()));
        let html = "<link rel=stylesheet href=a.css>".to_string() + &"<p>Text".repeat(25_000);
        // Nothing of it is read yet, as that would be over before a step on a
        // machine that is quick.
        p.take_bytes(html.as_bytes(), true);
        while p.page().dom.table_len() < 200 || p.loading().sheets > 0 {
            p.step(Duration::ZERO);
        }
        let nodes = p.page().dom.table_len();
        assert!(nodes < 40_000, "{nodes}");
    }

    #[test]
    fn frames_that_take_long_come_seldom_while_a_page_loads_and_nobody_does_anything() {
        let drawn = |net: Box<dyn Net>| {
            let options = Options {
                frame: Duration::from_millis(1),
                ..Options::default()
            };
            let mut p = LivePage::new("https://a.test/", options, net);
            p.read(
                "<script>requestAnimationFrame(function f() {
                     let t = performance.now();
                     while (performance.now() - t < 20);
                     console.log('frame');
                     requestAnimationFrame(f);
                 })</script>",
            );
            p.end();
            // Asking a script how many there were would be doing something.
            while p.page().console.is_empty() {
                p.step(Duration::ZERO);
            }
            p
        };
        let again = |p: &mut LivePage| {
            let seen = p.page().console.len();
            while p.step(Duration::ZERO) == Status::Busy && p.page().console.len() == seen {}
            p.page().console.len() > seen
        };
        let mut p = drawn(Box::new(Silent));
        assert!(!again(&mut p));
        let Status::Until(next) = p.step(Duration::ZERO) else {
            panic!("there are frames to come");
        };
        let last = p.page().tasks.last_frame.expect("a frame");
        // Its clock is a coarse one.
        assert!(next >= last + Duration::from_millis(60));
        p.act(|_| Ok(()));
        assert!(again(&mut p));
        // One that has nothing else to do need not wait.
        assert!(again(&mut drawn(Box::new(crate::net::Offline::new()))));
    }
}
