//! A Linux desktop, as the engine asks about it.
//!
//! Two things say what is on the screen. The programs themselves, which know
//! their pages and their words, and the server that draws the windows, which
//! knows how they stand and what has been clicked. Newer desktops keep the
//! second to themselves: there one program may not know what another has on
//! the screen. On those, the window in use is the one that is followed, and
//! there is no picture of the desktop, only the list of what can be read.

use super::dbus::{Body, Bus, Error, Message, Place};
use super::eyes::{Eyes, Manner, Pane, Program, Switch, Window};
use super::programs::{self, Installed};
use super::roles::number;
use super::x11::{Happening, Screen};
use crate::engine::{Ask, Desk, Event, Found, Left, Mark, Teller, Way, What};
use crate::lighten::Greys;
use crate::pdf::{self, Fetch, Paper, Papers};
use crate::piece::Rect;
use crate::policy::Standing;
use crate::scene::{self, Scene};
use crate::styled;
use crate::viewer::Viewer;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Things programs announce that say something here has changed.
const ANNOUNCED: &[(&str, &str, &str)] = &[
    ("Window", "Activate", ""),
    ("Document", "LoadComplete", ""),
    ("Document", "PageChanged", ""),
    ("Object", "PropertyChange", "accessible-name"),
    ("Object", "ChildrenChanged", ""),
    ("Object", "TextChanged", ""),
];

/// Pages left by a link that can be gone back to.
const MOST_LEFT: usize = 12;

/// How often it is asked whether the screen is locked.
const LOCK_ASKED: Duration = Duration::from_millis(1500);

pub struct Desktop {
    eyes: Arc<Eyes>,
    screen: Option<Arc<Screen>>,
    session: Bus,
    system: Option<Bus>,
    installed: Vec<Installed>,
    /// Which of those have had windows here, by what their windows say and
    /// their processes.
    programs: HashMap<(String, u32), Option<usize>>,
    /// The window that was in use last, where only that is known.
    in_use: Option<u64>,
    /// The windows that could be read when they were last looked at, by the
    /// numbers the windows have here.
    known: HashMap<u64, (Program, Window)>,
    left: Vec<(Left, Option<Place>)>,
    /// The program that is listened to, by its name on the bus.
    heard: Arc<Mutex<String>>,
    locked: Option<(Instant, bool)>,
    /// What reads documents from their files.
    papers: Papers,
}

/// Has programs let themselves be read from now on, or no longer, and says
/// whether that changed anything.
///
/// # Errors
///
/// When nobody is logged in to a desktop here, or it has no such switch.
pub fn let_read(is_on: bool) -> Result<bool, Error> {
    let switch = Switch::find()?;
    if switch.is_on() == is_on {
        return Ok(false);
    }
    switch.set(is_on).map(|()| true)
}

/// Whether a process is one that follows the screen. Its number may have gone
/// to another since it was written down.
#[must_use]
pub fn is_watching(process: u32) -> bool {
    let started = programs::started(process);
    started.windows(2).any(|words| words == ["mirror", "watch"])
}

/// Waits until somebody has logged in to a desktop here, looking every so
/// often.
///
/// A service is started before there is a desktop, and is not told where it
/// is. The desktop leaves word of that with whatever starts services, and this
/// starts itself again with it, as nothing can be told it afterwards.
pub fn wait(between: Duration) {
    const TOLD: &[&str] = &[
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "XDG_CURRENT_DESKTOP",
        "DBUS_SESSION_BUS_ADDRESS",
    ];
    let has = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    while !has("DISPLAY") && !has("WAYLAND_DISPLAY") {
        let asked = Command::new("systemctl")
            .args(["--user", "show-environment"])
            .output();
        let told = asked.map(|asked| asked.stdout).unwrap_or_default();
        let told: Vec<(String, String)> = String::from_utf8_lossy(&told)
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(name, value)| TOLD.contains(name) && !value.is_empty())
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        let is_there = |name: &str| told.iter().any(|(told, _)| told == name);
        if is_there("DISPLAY") || is_there("WAYLAND_DISPLAY") {
            if let Ok(own) = std::env::current_exe() {
                let arguments = std::env::args_os().skip(1);
                // Comes back only when it could not.
                let _ = Command::new(own).args(arguments).envs(told).exec();
            }
        }
        std::thread::sleep(between);
    }
}

/// Browsers that are open and cannot be read. One that was started before
/// anything asked to read it stays shut until it is started again.
#[must_use]
pub fn unread() -> Vec<String> {
    let installed = programs::all();
    let browsers = installed.iter().filter(|program| program.is_browser);
    let Some((eyes, _)) = Switch::find()
        .ok()
        .and_then(|switch| switch.open(true).ok())
    else {
        return Vec::new();
    };
    let read = eyes.programs();
    let is_read = |name: &str, process: u32| {
        let mut read = read.iter();
        read.any(|program| program.process == process || scene::is_same(&program.name, name))
    };
    let open: Vec<(String, u32)> = if is_newer() {
        programs::running()
    } else {
        let windows = Screen::open().map(|screen| screen.windows());
        let windows = windows.unwrap_or_default().into_iter();
        windows.map(|window| (window.app, window.program)).collect()
    };
    browsers
        .filter(|browser| {
            let mut own = open.iter().filter(|(app, _)| browser.is(app)).peekable();
            // It is several processes, and one of them has the windows.
            own.peek().is_some() && !own.any(|(_, process)| is_read(&browser.name, *process))
        })
        .map(|browser| browser.name.clone())
        .collect()
}

/// What a program is called here, by any of the names it goes by.
#[must_use]
pub fn program(named: &str) -> Option<String> {
    let installed = programs::all();
    let found = installed.iter().find(|program| program.is(named));
    found.map(|program| program.name.clone())
}

/// Whether this is one of the newer desktops, where a program is not told of
/// another's windows. Those run a server of the older kind as well, for the
/// programs that need one, and it knows of those only.
fn is_newer() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
}

impl Desktop {
    /// # Errors
    ///
    /// When nobody is logged in to a desktop here, or its programs cannot be
    /// read.
    ///
    /// The pictures of documents are kept in `scratch` for as long as they are
    /// wanted, and documents on the web are got with `fetch`.
    pub fn open(teller: &Teller, scratch: PathBuf, fetch: Fetch) -> Result<Self, Error> {
        let switch = Switch::find()?;
        if !switch.is_on() {
            switch.set(true)?;
        }
        let screen = (!is_newer())
            .then(|| Screen::open().ok())
            .flatten()
            .map(Arc::new);
        let (eyes, announced) = switch.open(screen.is_some())?;
        let eyes = Arc::new(eyes);
        let heard = Arc::new(Mutex::new(String::new()));
        pass_on(
            announced,
            Arc::clone(&eyes),
            Arc::clone(&heard),
            teller.clone(),
        );
        if let Some(screen) = &screen {
            let screen = Arc::clone(screen);
            let teller = teller.clone();
            std::thread::spawn(move || {
                let _ = screen.listen(|happening| match happening {
                    Happening::Clicked(x, y) => teller.cut(Event::Clicked(x, y)),
                    Happening::Scrolled => teller.events.send(Event::Scrolled).is_ok(),
                    Happening::CameForward => teller.cut(Event::CameForward),
                });
                // Its owner has logged out, and there is nothing to follow.
                let _ = teller.events.send(Event::Stop);
            });
        }
        Ok(Self {
            eyes,
            screen,
            session: Bus::session()?.0,
            system: Bus::open("unix:path=/run/dbus/system_bus_socket")
                .ok()
                .map(|(bus, _)| bus),
            installed: programs::all(),
            programs: HashMap::new(),
            in_use: None,
            known: HashMap::new(),
            left: Vec::new(),
            heard,
            locked: None,
            papers: Papers::new(scratch, fetch, teller.clone()),
        })
    }

    /// The window in use and the ones behind it, where only the programs
    /// themselves say what there is.
    fn told(&mut self) -> Vec<Standing> {
        self.known.clear();
        let mut windows = Vec::new();
        for program in self.eyes.programs() {
            for window in self.eyes.windows(&program) {
                // The desktop is a program with a window as well, and has no
                // name for it.
                let is_small = window.frame.width <= 80.0 || window.frame.height <= 80.0;
                if !window.is_showing || is_small || window.title.trim().is_empty() {
                    continue;
                }
                let mut hasher = DefaultHasher::new();
                window.place.hash(&mut hasher);
                let id = hasher.finish();
                let standing = Standing {
                    id,
                    program: program.process,
                    app: program.name.clone(),
                    title: window.title.clone(),
                    frame: window.frame,
                    share: 0.0,
                };
                windows.push((!window.is_active, standing));
                self.known.insert(id, (program.clone(), window));
            }
        }
        // A menu, or the desktop's own list of windows, is over the window in
        // use for a moment, and nothing is in use then.
        let active = windows.iter().find(|(is_behind, _)| !is_behind);
        if let Some((_, active)) = active {
            self.in_use = Some(active.id);
        }
        windows.sort_by_key(|(_, window)| Some(window.id) != self.in_use);
        windows.into_iter().map(|(_, window)| window).collect()
    }

    /// The program a window is of and what that calls it.
    ///
    /// A program in a box of its own goes by another number in it than the
    /// one it has here, so a window is known by its name as well.
    fn find(&mut self, window: &Standing) -> Option<(Program, Window)> {
        if let Some(known) = self.known.get(&window.id).cloned() {
            if self.screen.is_none() || self.is_named(&known.1, window) {
                return Some(known);
            }
        }
        let programs = self.eyes.programs();
        let (own, others): (Vec<Program>, Vec<Program>) = programs
            .into_iter()
            .partition(|program| program.process == window.program);
        let away = |found: &Window| {
            let (one, other) = (&found.frame, &window.frame);
            (one.x - other.x).abs() + (one.y - other.y).abs() + (one.width - other.width).abs()
        };
        for (programs, is_own) in [(own, true), (others, false)] {
            let mut windows: Vec<(Program, Window)> = programs
                .into_iter()
                .flat_map(|program| {
                    let windows = self.eyes.windows(&program);
                    windows
                        .into_iter()
                        .map(move |window| (program.clone(), window))
                })
                .collect();
            // One that has just changed its name may not have told everybody.
            if windows
                .iter()
                .any(|(_, found)| self.is_named(found, window))
            {
                windows.retain(|(_, found)| self.is_named(found, window));
            } else if !is_own {
                continue;
            }
            let found = windows
                .into_iter()
                .min_by(|(_, one), (_, other)| away(one).total_cmp(&away(other)));
            if let Some(found) = found {
                self.known.insert(window.id, found.clone());
                return Some(found);
            }
        }
        None
    }

    /// The program that has a window, by what the window says it is and then
    /// by the file its process is run from. It is asked for every window, a
    /// few times a second.
    fn installed(&mut self, app: &str, process: u32) -> Option<&Installed> {
        let installed = &self.installed;
        let of = |name: &str| installed.iter().position(|program| program.is(name));
        let found = *self
            .programs
            .entry((app.to_owned(), process))
            .or_insert_with(|| of(app).or_else(|| of(&programs::file(process)?)));
        found.map(|at| &self.installed[at])
    }

    /// A window's name without that of its program, which most of them put
    /// after what is open.
    fn titled(&mut self, title: &str, app: &str, process: u32) -> String {
        let program = self.installed(app, process);
        let is_browser = program.is_some_and(|program| program.is_browser);
        let bare = scene::without_program(title, |last| {
            is_browser || scene::is_same(last, app) || program.is_some_and(|one| one.is(last))
        });
        // The words that say a window is private are after that name.
        if scene::is_private(title) {
            title.to_owned()
        } else {
            scene::without_folder(bare).to_owned()
        }
    }

    fn is_named(&mut self, found: &Window, window: &Standing) -> bool {
        !found.title.is_empty()
            && self.titled(&found.title, &window.app, window.program) == window.title
    }

    /// The part of a window a click was in, or the largest.
    fn pane(&self, window: &Window, pressed: Option<(f64, f64)>) -> Option<Pane> {
        let mut panes = self.eyes.panes(window);
        let at = pressed
            .and_then(|(x, y)| panes.iter().position(|pane| pane.view.holds(x, y)))
            .unwrap_or(0);
        (at < panes.len()).then(|| panes.swap_remove(at))
    }

    /// Whether the session says that it is locked. Two things may say so, and
    /// not every desktop has both.
    fn ask_locked(&self) -> bool {
        let patience = Duration::from_millis(500);
        let session = Place::new(
            "org.freedesktop.login1",
            "/org/freedesktop/login1/session/auto",
        );
        let hint = session.property("org.freedesktop.login1.Session", "LockedHint");
        let is_hinted = self.system.as_ref().is_some_and(|system| {
            let answer = system.call(&hint, patience).ok();
            answer.and_then(|answer| answer.read().any_bool()) == Some(true)
        });
        is_hinted
            || [
                ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
                (
                    "org.freedesktop.ScreenSaver",
                    "/org/freedesktop/ScreenSaver",
                ),
            ]
            .into_iter()
            .any(|(name, path)| {
                let ask = Place::new(name, path).ask(name, "GetActive", Body::new());
                // None is started for being asked.
                let answer = self.session.call(&ask.of_running(), patience).ok();
                answer.and_then(|answer| answer.read().uint()) == Some(1)
            })
    }
}

/// Tells the engine what programs announce.
fn pass_on(
    announced: Receiver<Message>,
    eyes: Arc<Eyes>,
    heard: Arc<Mutex<String>>,
    teller: Teller,
) {
    std::thread::spawn(move || {
        for message in announced {
            let kind = message.interface.rsplit('.').next().unwrap_or_default();
            let is_front = {
                let heard = heard.lock().unwrap_or_else(PoisonError::into_inner);
                *heard == message.sender
            };
            let goes_on = match (kind, message.member.as_str()) {
                ("Window", "Activate") => teller.cut(Event::CameForward),
                _ if !is_front => true,
                ("Document", "LoadComplete") => teller.cut(Event::Loaded),
                ("Document", _) => teller.events.send(Event::Loaded).is_ok(),
                ("Object", "PropertyChange") => {
                    // Every run of words that changes says that it has taken
                    // another name, one letter at a time while somebody types.
                    let place = Place::new(&message.sender, &message.path);
                    if matches!(eyes.role(&place), number::FRAME | number::DOCUMENT_WEB) {
                        teller.cut(Event::Renamed)
                    } else {
                        teller.events.send(Event::Stirred).is_ok()
                    }
                }
                ("Object", _) => teller.events.send(Event::Stirred).is_ok(),
                _ => true,
            };
            if !goes_on {
                return;
            }
        }
        let _ = teller.events.send(Event::Stop);
    });
}

impl Desk for Desktop {
    type Mark = Place;

    fn scene(&mut self, never: &[String]) -> Scene {
        let screen = self.screen.clone();
        let mut windows = match &screen {
            Some(screen) => screen.windows(),
            None => self.told(),
        };
        let mut kept = HashSet::new();
        for window in &mut windows {
            window.title = self.titled(&window.title, &window.app, window.program);
            let program = self.installed(&window.app, window.program);
            let is_called = |name: &String| {
                scene::is_same(name, &window.app) || program.is_some_and(|program| program.is(name))
            };
            if scene::is_secret(&window.app) || never.iter().any(is_called) {
                kept.insert(window.id);
            }
        }
        let is_kept = |window: &Standing| kept.contains(&window.id);
        match screen {
            Some(screen) => Scene::new(windows, &screen.screens(), is_kept),
            None => Scene::of_one(windows, is_kept),
        }
    }

    fn is_locked(&mut self) -> bool {
        if let Some((asked, is_locked)) = self.locked {
            if asked.elapsed() < LOCK_ASKED {
                return is_locked;
            }
        }
        let is_locked = self.ask_locked();
        self.locked = Some((Instant::now(), is_locked));
        is_locked
    }

    fn idle(&mut self) -> Option<f64> {
        self.screen.as_ref()?.idle()
    }

    fn is_browser(&mut self, window: &Standing) -> bool {
        self.installed(&window.app, window.program)
            .is_some_and(|program| program.is_browser)
    }

    fn called(&mut self, window: &Standing) -> String {
        self.installed(&window.app, window.program)
            .map_or_else(|| window.app.clone(), |program| program.name.clone())
    }

    fn is_private(&mut self, window: &Standing) -> Option<bool> {
        let (_, found) = self.find(window)?;
        (!found.title.is_empty()).then(|| scene::is_private(&found.title))
    }

    fn front(&mut self, window: &Standing) -> Option<(String, String, Rect)> {
        let (_, found) = self.find(window)?;
        let pane = self.pane(&found, None).filter(|pane| pane.is_web)?;
        Some((pane.title, pane.address, pane.view))
    }

    fn read(&mut self, window: &Standing, ask: Ask<Place>) -> Option<Found<Place>> {
        let (program, found) = self.find(window)?;
        if scene::is_private(&found.title) {
            return None;
        }
        // A program may count in dots of another size than the screen has.
        let scale = found.frame.width / window.frame.width.max(1.0);
        let pressed = ask.pressed.map(|(x, y)| {
            (
                found.frame.x + (x - window.frame.x) * scale,
                found.frame.y + (y - window.frame.y) * scale,
            )
        });
        if let Some(paper) = self.paper(window, &found, &ask) {
            return Some(paper);
        }
        let Some(pane) = self.pane(&found, pressed) else {
            // A browser with no page in it yet is only its buttons.
            if self.is_browser(window) {
                return None;
            }
            let whole = Pane {
                place: found.place.clone(),
                is_web: false,
                view: found.frame,
                title: found.title.clone(),
                address: String::new(),
                is_coming: false,
            };
            let copy = self
                .eyes
                .copy(&whole, program.manner, ask.most, ask.stop, None)?;
            return Some(made(&whole, copy, What::Whole));
        };
        if !pane.is_web || !self.is_browser(window) {
            let role = self.eyes.role(&pane.place);
            // The usual viewer of documents can stop working when it is asked
            // for the words of its pages. Nothing here is worth that, and a
            // document whose file cannot be read is only looked at.
            let is_viewers = role == number::DOCUMENT_FRAME;
            if is_viewers && self.eyes.page_of(&pane.place).is_some() {
                return None;
            }
            if role == number::TEXT {
                let runs: Vec<styled::Run> = self.eyes.styled(&pane.place);
                return Some(Found {
                    what: What::Words(runs),
                    title: String::new(),
                    address: String::new(),
                    view: pane.view,
                    marks: Vec::new(),
                    is_coming: false,
                });
            }
            let copy = self
                .eyes
                .copy(&pane, program.manner, ask.most, ask.stop, None)?;
            return Some(match self.saved(window, &copy.marks) {
                Some(paper) => Found {
                    what: What::Paper(Box::new(paper)),
                    title: window.title.clone(),
                    address: String::new(),
                    view: pane.view,
                    marks: copy.marks,
                    is_coming: false,
                },
                None => made(&pane, copy, What::Document),
            });
        }
        if let Some(paper) = self.paper_on_web(&pane, program.manner, ask.stop) {
            return Some(paper);
        }
        let mut told = ask.partway.map(|partway| {
            let pane = pane.clone();
            move |copy| partway(&made(&pane, copy, What::Page))
        });
        let copy = self.eyes.copy(
            &pane,
            program.manner,
            ask.most,
            ask.stop,
            told.as_mut().map(|told| told as &mut dyn FnMut(_)),
        )?;
        if copy.tree.children.is_empty() {
            return None;
        }
        // An address does not always say that it is a document's.
        let viewer = Viewer::in_page(&copy.tree);
        let paper = viewer.and_then(|viewer| self.paper_at(&pane, viewer.page, ask.stop));
        paper.or_else(|| Some(made(&pane, copy, What::Page)))
    }

    fn whereabouts(&mut self, marks: &[Place]) -> Vec<Option<Rect>> {
        self.eyes.whereabouts(marks)
    }

    fn picture(&mut self, scene: &Scene, area: Rect, width: usize) -> Option<Greys> {
        self.screen.as_ref()?.picture(scene, area, width)
    }

    fn listen(&mut self, window: &Standing) {
        if let Some((program, _)) = self.known.get(&window.id) {
            let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
            if **heard != *program.place.program {
                program.place.program.as_ref().clone_into(&mut heard);
            }
        }
    }

    fn attend(&mut self, is_watched: bool) {
        // Programs go to some trouble to tell of things, and are asked to
        // only while there is somebody to tell.
        if is_watched {
            self.eyes.listen(ANNOUNCED);
        } else {
            self.eyes.leave(ANNOUNCED);
        }
    }

    fn visit(&mut self, address: &str, from: &Left) -> bool {
        let found = from.window.as_ref().and_then(|window| self.find(window));
        let tab = found
            .as_ref()
            .filter(|_| from.is_open)
            .and_then(|(_, window)| self.eyes.open_tab(window));
        self.left.retain(|(left, _)| left.key != from.key);
        self.left.push((from.clone(), tab));
        if self.left.len() > MOST_LEFT {
            self.left.remove(0);
        }
        self.open_quietly(address, from.window.as_ref())
    }

    fn go_back(&mut self, key: &str, windows: &[Standing]) -> Way {
        let Some(at) = self.left.iter().rposition(|(left, _)| left.key == key) else {
            return Way::Gone;
        };
        let (left, tab) = self.left.drain(at..).next().unwrap_or_default();
        let window = left.window.as_ref();
        let stands = window.filter(|window| windows.iter().any(|one| one.id == window.id));
        if let (Some(window), Some(tab)) = (stands, tab) {
            if self.eyes.press(&tab) {
                return Way::Tab(Some(window.id));
            }
        }
        // The tab has been closed since, and the page is opened again.
        if left.address.is_empty() || !self.open_quietly(&left.address, window) {
            return Way::Gone;
        }
        Way::Again
    }
}

/// Pieces of a page read to find the bar of a browser's own viewer, which is
/// at the top of it.
const MOST_OF_BAR: usize = 260;

impl Desktop {
    /// The PDF that is open in a program for reading them, from its file.
    fn paper(
        &mut self,
        window: &Standing,
        found: &Window,
        ask: &Ask<Place>,
    ) -> Option<Found<Place>> {
        if !self.papers.reads_pdfs() {
            return None;
        }
        let program = self.installed(&window.app, window.program);
        if program.is_some_and(|program| program.is_browser) {
            return None;
        }
        let is_viewer = program.is_some_and(|program| program.is_viewer);
        let files = programs::documents(window.program);
        let is_named = |file: &&PathBuf| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let stem = file.file_stem().unwrap_or_default().to_string_lossy();
            window.title.contains(&*name) || window.title == stem
        };
        // Some put the document's own name in place of its file's.
        let is_titled = |file: &&PathBuf| {
            let about = pdf::about(file).unwrap_or_default();
            !about.title.is_empty() && window.title.contains(&about.title)
        };
        let mut own = files.iter();
        let file = match files.as_slice() {
            [only] if is_viewer => only,
            _ => own
                .find(is_named)
                .or_else(|| files.iter().find(is_titled))?,
        };
        let shows = self.pane(found, None);
        let page = shows
            .and_then(|shows| self.eyes.page_of(&shows.place))
            .or_else(|| pdf::page_in_view(&window.title));
        let paper = self.papers.read(file, page, ask.stop)?;
        Some(Found {
            what: What::Paper(Box::new(paper)),
            title: window.title.clone(),
            address: String::new(),
            view: found.frame,
            marks: Vec::new(),
            is_coming: false,
        })
    }

    /// The whole of a document in a word processor that tells only of what is
    /// on the screen, from its file.
    ///
    /// Somebody may have written a good deal since they saved it. Then what is
    /// on the screen is not in the file, and is what is shown.
    fn saved(&mut self, window: &Standing, marks: &[Mark<Place>]) -> Option<Paper> {
        let file = programs::written_in(window.program, &window.title)?;
        let paper = self.papers.saved(&file)?;
        let known = marks.iter().filter(|mark| paper.says(&mark.words)).count();
        (known * 2 >= marks.len()).then_some(paper)
    }

    /// The PDF that is open in a browser, when its address says that it is
    /// one. Its words are then not asked for, which for a long one takes the
    /// browser a while.
    fn paper_on_web(
        &mut self,
        pane: &Pane,
        manner: Manner,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Found<Place>> {
        let path = pane.address.split(['?', '#']).next()?;
        if !path.to_lowercase().ends_with(".pdf") || !self.papers.reads_pdfs() {
            return None;
        }
        let bar = self.eyes.copy(pane, manner, MOST_OF_BAR, stop, None)?;
        let viewer = Viewer::in_page(&bar.tree)?;
        self.paper_at(pane, viewer.page, stop)
    }

    fn paper_at(
        &mut self,
        pane: &Pane,
        number: Option<usize>,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Found<Place>> {
        let file = self.papers.at(&pane.address)?;
        let paper = self.papers.read(&file, number, stop)?;
        Some(Found {
            what: What::Paper(Box::new(paper)),
            title: pane.title.clone(),
            address: pane.address.clone(),
            view: pane.view,
            marks: Vec::new(),
            is_coming: false,
        })
    }

    /// Opens an address in the browser a window is of, or in the owner's own
    /// when it is of none, and keeps what is in front there.
    fn open_quietly(&mut self, address: &str, window: Option<&Standing>) -> bool {
        if let Some(screen) = &self.screen {
            let screen = Arc::clone(screen);
            std::thread::spawn(move || screen.keep_in_front(Duration::from_secs(2)));
        }
        window
            .and_then(|window| {
                let program = self.installed(&window.app, window.program)?;
                program
                    .is_browser
                    .then(|| program.open(address, window.program))
            })
            .unwrap_or_else(|| programs::open(address))
    }
}

fn made(pane: &Pane, copy: super::eyes::Copy, what: fn(crate::Piece) -> What) -> Found<Place> {
    Found {
        what: what(copy.tree),
        title: pane.title.clone(),
        address: pane.address.clone(),
        view: pane.view,
        marks: copy.marks,
        is_coming: pane.is_coming,
    }
}
