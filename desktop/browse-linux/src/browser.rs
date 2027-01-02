//! What all windows have in common: the engine, what is kept, and the files
//! that are on their way.

use crate::page::{PageView, Photo};
use crate::window::Window;
use adw::prelude::*;
use gtk::{gio, glib};
use smalt_host::address::{address, Search};
use smalt_host::engine::{Engine, News, Start};
use smalt_host::fetch;
use smalt_host::library::{Library, Tabs};
use smalt_host::tab::{Deed, Out, Tab, Wish};
use smalt_host::wire::Msg;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// For so long news are dealt with before the window is drawn again.
const TURN: Duration = Duration::from_millis(6);
/// How many of the tabs that were closed can be opened again.
const CLOSED: usize = 25;
/// While the computer is short of memory, tabs that nobody has looked at for so
/// many seconds sleep.
const SOON: u32 = 60;
const SHORT: u32 = 300;

/// A file on its way, or one that has come.
pub struct Download {
    pub name: RefCell<String>,
    pub state: RefCell<State>,
    is_over: Arc<AtomicBool>,
}
#[derive(Clone, PartialEq)]
pub enum State {
    Runs(u64, Option<u64>),
    Done(PathBuf),
    Failed(String),
}
impl Download {
    pub fn ends(&self) {
        self.is_over.store(true, Ordering::Relaxed);
    }
}

/// What the windows of one kind share. Private ones have another engine, which
/// is told of no folder and so forgets everything when it ends.
pub struct Profile {
    pub is_private: bool,
    pub engine: Engine,
    pub library: RefCell<Library>,
    pub views: RefCell<HashMap<u32, glib::WeakRef<PageView>>>,
    pub closed: RefCell<Vec<(String, String)>>,
    /// The last one first.
    pub downloads: RefCell<Vec<Rc<Download>>>,
    last: Cell<u32>,
    will_keep: Cell<bool>,
    /// Whether any page has ever painted something.
    has_painted: Cell<bool>,
}
/// Why no page can be locked in on this computer, if that is so. None is opened
/// then.
fn refusal() -> Option<String> {
    let mut tries = Command::new("/usr/bin/bwrap");
    tries.args(["--unshare-all", "--ro-bind", "/", "/", "true"]);
    let why = match tries.output() {
        Ok(o) if o.status.success() => return None,
        Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
        Err(why) => why.to_string(),
    };
    let what = "Smalt keeps pages apart from your files with bubblewrap, and it does not work here";
    Some(format!("{what} ({why})."))
}
impl Profile {
    fn new(folder: Option<&Path>) -> Rc<Profile> {
        let beside = std::env::current_exe().map(|e| e.with_file_name("browse-engine"));
        let named = std::env::var_os("SMALT_ENGINE").map(PathBuf::from);
        let mut arguments = vec!["broker".into()];
        arguments.extend(folder.map(|f| f.join("Sites").into_os_string()));
        let is_still = gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations());
        let start = Start {
            program: named
                .or(beside.ok())
                .unwrap_or_else(|| "browse-engine".into()),
            arguments,
            greeting: vec![
                // Tabs can sleep, as they are woken here.
                Msg::new(b'&', 0),
                Msg::new(b'_', 0).with("can"),
                Msg::new(b'B', 0).num(u8::from(is_still)),
            ],
        };
        let (woken, wakes) = async_channel::bounded(1);
        let engine = Engine::new(start, move || _ = woken.try_send(()));
        let library = match folder {
            Some(f) => Library::at(f.into()),
            None => Library::default(),
        };
        let p = Rc::new(Profile {
            is_private: folder.is_none(),
            engine,
            library: library.into(),
            views: RefCell::default(),
            closed: RefCell::default(),
            downloads: RefCell::default(),
            last: Cell::new(0),
            will_keep: Cell::new(false),
            has_painted: Cell::new(false),
        });
        let weak = Rc::downgrade(&p);
        glib::spawn_future_local(async move {
            while wakes.recv().await.is_ok() {
                while let Some(p) = weak.upgrade() {
                    if p.hears() {
                        break;
                    }
                    // Whatever waits to be drawn comes first now.
                    glib::timeout_future_with_priority(
                        glib::Priority::DEFAULT_IDLE,
                        Duration::ZERO,
                    )
                    .await;
                }
            }
        });
        p
    }
    /// Deals with what has come from the engine. False if there is more.
    fn hears(self: &Rc<Self>) -> bool {
        let until = Instant::now() + TURN;
        while let Some((tab, news)) = self.engine.next() {
            if let News::Ended(why) = news {
                let why = match self.has_painted.get() {
                    false => refusal().unwrap_or(why),
                    true => why,
                };
                for view in self.all_views() {
                    let deeds = view.tab().is_lost(&why);
                    view.does(deeds);
                }
                continue;
            }
            let Some(view) = self.views.borrow().get(&tab).and_then(|v| v.upgrade()) else {
                continue;
            };
            let deeds = match news {
                News::Tile(t) => {
                    self.has_painted.set(true);
                    vec![view.tab().takes_tile(*t)]
                }
                News::Says(m) => view.tab().hears(m, &mut self.library.borrow_mut()),
                News::Ended(_) => vec![],
            };
            view.does(deeds);
            if Instant::now() > until {
                return false;
            }
        }
        self.keeps_soon();
        true
    }
    fn all_views(&self) -> Vec<PageView> {
        self.views
            .borrow()
            .values()
            .filter_map(glib::WeakRef::upgrade)
            .collect()
    }
    /// Writes down what has changed, a moment later so that many changes are
    /// one.
    pub fn keeps_soon(self: &Rc<Self>) {
        if !self.library.borrow().is_changed() || self.will_keep.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(1), move || {
            if let Some(p) = weak.upgrade() {
                p.will_keep.set(false);
                p.keeps();
            }
        });
    }
    fn keeps(&self) {
        if let Err(why) = self.library.borrow_mut().keep() {
            eprintln!("what was visited could not be written down: {why}");
        }
    }
    /// A tab for a window. With `before` it is one that is loaded only when
    /// somebody looks at it.
    pub fn new_view(
        self: &Rc<Self>,
        before: Option<(&str, &str)>,
        hears: impl Fn(&PageView, Vec<Deed>) + 'static,
    ) -> PageView {
        let id = self.last.get() + 1;
        self.last.set(id);
        let to: Rc<dyn Out> = Rc::new(self.engine.clone());
        let tab: Tab<Photo> = match before {
            Some((url, title)) => Tab::from_before(id, to, url, title),
            None => Tab::new(id, to),
        };
        let view = PageView::new(tab, hears);
        self.views.borrow_mut().insert(id, view.downgrade());
        view
    }
    pub fn closes(&self, view: &PageView) {
        let tab = view.tab();
        tab.closes();
        self.views.borrow_mut().remove(&tab.id);
        if let Some(here) = tab.trail.here() {
            let mut closed = self.closed.borrow_mut();
            closed.push((here.url.clone(), here.title.clone()));
            let over = closed.len().saturating_sub(CLOSED);
            closed.drain(..over);
        }
    }
    /// Fetches a file, and tells whenever there is more of it.
    pub fn fetches(self: &Rc<Self>, wish: Wish, tells: impl Fn(&Rc<Download>) + 'static) {
        let name = match wish.name.is_empty() {
            true => wish.url.rsplit('/').next().unwrap_or("").to_string(),
            false => wish.name.clone(),
        };
        let d = Rc::new(Download {
            name: smalt_host::names::safe(&name).into(),
            state: State::Runs(0, None).into(),
            is_over: Arc::default(),
        });
        self.downloads.borrow_mut().insert(0, d.clone());
        tells(&d);
        let (say, hear) = async_channel::bounded(16);
        let is_over = d.is_over.clone();
        let started = std::thread::Builder::new()
            .name("download".into())
            .spawn(move || {
                let mut told = Instant::now();
                let mut tell = |have, all| {
                    // The eye has enough of it ten times in a second.
                    if told.elapsed() > Duration::from_millis(100) {
                        told = Instant::now();
                        let _ = say.try_send(State::Runs(have, all));
                    }
                };
                let last = match fetch::fetch(&wish, &folder(), &is_over, &mut tell) {
                    Ok(file) => State::Done(file),
                    Err(_) if is_over.load(Ordering::Relaxed) => State::Failed("Stopped".into()),
                    Err(why) => State::Failed(why.to_string()),
                };
                let _ = say.send_blocking(last);
            });
        if let Err(why) = started {
            d.state.replace(State::Failed(why.to_string()));
            return tells(&d);
        }
        glib::spawn_future_local(async move {
            while let Ok(state) = hear.recv().await {
                if let State::Done(file) = &state {
                    d.name.replace(named(file));
                }
                d.state.replace(state);
                tells(&d);
            }
        });
    }
    /// Puts down a file that is already here.
    pub fn keeps_file(&self, name: &str, kind: &str, body: &[u8]) -> Rc<Download> {
        let mut name = name.to_string();
        if !name.contains('.') {
            // A hint of what it is, if it came without one.
            let end = gio::content_type_from_mime_type(kind);
            let end = end.and_then(|k| endings(&k));
            name = format!(
                "{}{}",
                if name.is_empty() { "download" } else { &name },
                end.unwrap_or_default()
            );
        }
        let state = match fetch::keep(&folder(), &name, body) {
            Ok(file) => State::Done(file),
            Err(why) => State::Failed(why.to_string()),
        };
        if let State::Done(file) = &state {
            name = named(file);
        }
        let d = Rc::new(Download {
            name: name.into(),
            state: state.into(),
            is_over: Arc::default(),
        });
        self.downloads.borrow_mut().insert(0, d.clone());
        d
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        self.downloads.borrow().iter().for_each(|d| d.ends());
        self.engine.ends();
    }
}
fn named(file: &Path) -> String {
    file.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn endings(kind: &str) -> Option<String> {
    Some(match kind {
        "application/pdf" => ".pdf".into(),
        "text/plain" => ".txt".into(),
        "application/zip" => ".zip".into(),
        "application/json" => ".json".into(),
        "text/csv" => ".csv".into(),
        k => format!(
            ".{}",
            k.strip_prefix("image/")
                .or(k.strip_prefix("audio/"))
                .or(k.strip_prefix("video/"))?
        ),
    })
}
/// Where files go.
pub fn folder() -> PathBuf {
    let named = glib::user_special_dir(glib::UserDirectory::Downloads);
    named.unwrap_or_else(|| glib::home_dir().join("Downloads"))
}

pub struct Browser {
    app: adw::Application,
    own: Rc<Profile>,
    hidden: RefCell<Weak<Profile>>,
    memory: OnceCell<gio::MemoryMonitor>,
}
thread_local! {
    static THE: OnceCell<Rc<Browser>> = const { OnceCell::new() };
}
impl Browser {
    pub fn begins(app: &adw::Application) {
        let data = std::env::var_os("SMALT_DATA").map(PathBuf::from);
        let data = data.unwrap_or_else(|| glib::user_data_dir().join("smalt"));
        let b = Rc::new(Browser {
            app: app.clone(),
            own: Profile::new(Some(&data)),
            hidden: RefCell::default(),
            memory: OnceCell::new(),
        });
        b.watches_memory();
        THE.with(|t| _ = t.set(b));
    }
    pub fn get() -> Rc<Browser> {
        THE.with(|t| t.get().expect("it has begun").clone())
    }
    /// Has tabs sleep sooner for a while after the system has said that memory
    /// is short.
    fn watches_memory(self: &Rc<Self>) {
        let monitor = gio::MemoryMonitor::dup_default();
        let (weak, last) = (Rc::downgrade(self), Rc::new(Cell::new(0_u32)));
        monitor.connect_low_memory_warning(move |_, _| {
            let Some(b) = weak.upgrade() else { return };
            b.says(&Msg::new(b'&', 0).num(SOON));
            last.set(last.get() + 1);
            let (weak, last, this) = (weak.clone(), last.clone(), last.get());
            glib::timeout_add_seconds_local_once(SHORT, move || {
                if let Some(b) = weak.upgrade().filter(|_| last.get() == this) {
                    b.says(&Msg::new(b'&', 0));
                }
            });
        });
        let _ = self.memory.set(monitor);
    }
    fn says(&self, m: &Msg) {
        self.own.engine.always(m.clone());
        if let Some(p) = self.hidden.borrow().upgrade() {
            p.engine.always(m.clone());
        }
    }
    /// What private windows share, or all others.
    pub fn profile(&self, is_private: bool) -> Rc<Profile> {
        if !is_private {
            return self.own.clone();
        }
        let hidden = self.hidden.borrow().upgrade();
        hidden.unwrap_or_else(|| {
            let new = Profile::new(None);
            self.hidden.replace(Rc::downgrade(&new));
            new
        })
    }
    fn windows(&self) -> Vec<Window> {
        let all = self.app.windows().into_iter();
        all.filter_map(|w| w.downcast().ok()).collect()
    }
    pub fn window(&self, is_private: bool) -> Window {
        Window::new(&self.app, self.profile(is_private))
    }
    /// What somebody has asked for when they started Smalt, which may be there
    /// already.
    pub fn opens(
        &self,
        app: &adw::Application,
        urls: &[String],
        is_private: bool,
        shot: Option<PathBuf>,
    ) {
        let urls: Vec<String> = urls
            .iter()
            .filter_map(|u| address(u, Search::default()))
            .collect();
        let last = app
            .active_window()
            .and_then(|w| w.downcast::<Window>().ok());
        let there = last.filter(|w| w.profile().is_private == is_private);
        if there.is_none() && urls.is_empty() && !is_private && self.is_restored() {
            return;
        }
        let window = match there {
            Some(w) if !urls.is_empty() => w,
            _ => self.window(is_private),
        };
        for url in &urls {
            window.opens(Some(url), "", false);
        }
        if urls.is_empty() {
            window.opens(None, "", false);
        }
        window.present();
        if let Some(file) = shot {
            window.saves_picture(file, !urls.is_empty());
        }
    }
    /// Opens what was open when Smalt was last left. False if that was nothing.
    fn is_restored(&self) -> bool {
        let all = self.own.library.borrow().windows.clone();
        for w in all.iter().filter(|w| !w.urls.is_empty()) {
            let window = self.window(false);
            window.restores(w);
            window.present();
        }
        all.iter().any(|w| !w.urls.is_empty())
    }
    /// Notes which tabs there are, for the next start.
    pub fn notes_tabs(&self, but: Option<&Window>) {
        let all = self.windows().into_iter();
        let all = all.filter(|w| !w.profile().is_private && Some(w) != but);
        let all: Vec<Tabs> = all
            .map(|w| w.open_tabs())
            .filter(|t| !t.urls.is_empty())
            .collect();
        // With the last window Smalt itself is left.
        if !all.is_empty() || but.is_none() {
            self.own.library.borrow_mut().has_open(all);
        }
        self.own.keeps_soon();
    }
    pub fn ends(&self) {
        self.own.keeps();
        self.own.downloads.borrow().iter().for_each(|d| d.ends());
        self.own.engine.ends();
        if let Some(p) = self.hidden.borrow().upgrade() {
            p.engine.ends();
        }
    }
}
