//! What the engine asks of a computer, answered by Windows.
//!
//! Nothing here is told when something happens. The engine looks at the
//! windows a few times a second, and what has changed since the last time is
//! worked out from that.

use super::eyes::{Eyes, Holds, Pane, Place, Window};
use super::images::{self, Source};
use super::programs::{self, Programs};
use crate::drawing::{drawn, grey};
use crate::engine::{Ask, Desk, Event, Found, Left, Teller, Way, What};
use crate::flowing::flowing;
use crate::lighten::Greys;
use crate::pdf::{Fetch, Paper, Papers};
use crate::piece::{Piece, Rect, Role};
use crate::policy::Standing;
use crate::scene::{self, Scene};
use crate::viewer::Viewer;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use uiautomation::inputs::Mouse;
use win_screenshot::capture::{capture_window, capture_window_ex, Area, Using};

pub type Error = uiautomation::Error;

/// Pages left by a link that can be gone back to.
const MOST_LEFT: usize = 12;

/// Pages whose pictures are remembered.
const MOST_PICTURED: usize = 12;

/// How often a page is taken to have changed, where nothing says so.
const LOOKED_AGAIN: Duration = Duration::from_secs(5);

/// The desktop's own windows, by what they are and not what they are called.
const FURNITURE: &[&str] = &[
    "Progman",
    "Shell_SecondaryTrayWnd",
    "Shell_TrayWnd",
    "WorkerW",
];

pub struct Desktop {
    eyes: Eyes,
    teller: Teller,
    programs: Programs,
    fetch: Fetch,
    /// What reads documents from their files.
    papers: Papers,
    /// Where the pictures of the pages read lately are from.
    pictured: Vec<(String, Vec<Source>)>,
    left: Vec<(Left, Option<Place>)>,
    is_attended: bool,
    /// The window in front, and what in it keys go to.
    front: Option<(u64, Vec<i32>)>,
    stirred: Instant,
}

/// Any program can be read here without anything being turned on for it.
///
/// # Errors
///
/// Never. It is an error elsewhere.
#[allow(clippy::unnecessary_wraps)]
pub fn let_read(_is_on: bool) -> Result<bool, Error> {
    Ok(false)
}

/// Whether a process is one that follows the screen. Its number may have gone
/// to another since it was written down.
#[must_use]
pub fn is_watching(process: u32) -> bool {
    Programs::default().file(process) == "kobo"
}

/// Waits until somebody has logged in to a desktop here. Nothing is started
/// before that.
pub const fn wait(_between: Duration) {}

/// The browsers that have to be started again before they can be read, of
/// which there are none.
#[must_use]
pub const fn unread() -> Vec<String> {
    Vec::new()
}

/// The name of a program, as its owner knows it.
#[must_use]
pub fn program(named: &str) -> Option<String> {
    let file = named.trim().to_lowercase();
    let file = file.strip_suffix(".exe").unwrap_or(&file);
    let name = programs::called(file, named.trim());
    let is_known = !file.is_empty() && name != file;
    Some(if is_known {
        name
    } else {
        named.trim().to_owned()
    })
    .filter(|name| !name.is_empty())
}

impl Desktop {
    /// Starts reading the desktop. The pictures of documents are kept in
    /// `scratch` for as long as they are wanted, and pages and documents on
    /// the web are got with `fetch`.
    ///
    /// # Errors
    ///
    /// When there is no desktop to read.
    pub fn open(teller: &Teller, scratch: PathBuf, fetch: Fetch) -> Result<Self, Error> {
        Ok(Self {
            eyes: Eyes::open()?,
            teller: teller.clone(),
            programs: Programs::default(),
            papers: Papers::new(scratch, fetch.clone(), teller.clone()),
            fetch,
            pictured: Vec::new(),
            left: Vec::new(),
            is_attended: false,
            front: None,
            stirred: Instant::now(),
        })
    }

    /// The windows as they stand, front to back.
    fn standing(&mut self) -> Vec<Standing> {
        let listed = win_screenshot::utils::window_list().unwrap_or_default();
        let mut known: HashMap<isize, Window> = self
            .eyes
            .windows()
            .into_iter()
            .map(|window| (window.handle, window))
            .collect();
        let mut out = Vec::new();
        // Both lists are needed. One has the order they stand in, and windows
        // in it that are not there to be seen. The other has only what is.
        for listed in listed {
            let Some(window) = known.remove(&listed.hwnd) else {
                continue;
            };
            let is_small = window.frame.width <= 80.0 || window.frame.height <= 80.0;
            if is_small || FURNITURE.contains(&window.class.as_str()) {
                continue;
            }
            let name = if window.title.trim().is_empty() {
                listed.window_name
            } else {
                window.title
            };
            let file = self.programs.file(window.process);
            let app = programs::called(&file, &name);
            let Ok(id) = u64::try_from(window.handle) else {
                continue;
            };
            out.push(Standing {
                id,
                program: window.process,
                title: titled(&name, &app),
                app,
                frame: window.frame,
                share: 0.0,
            });
        }
        out
    }

    /// Tells the engine what has been done since the windows were last looked
    /// at. Going to another window is choosing it, and so is a click in the
    /// one in front, which is known by where keys go after it.
    fn notice(&mut self, windows: &mut [Standing]) {
        let in_use = self.eyes.in_use();
        // A window may be kept over the others without being the one in use.
        if let Some((process, _)) = &in_use {
            let at = windows.iter().position(|window| window.program == *process);
            if let Some(at) = at {
                windows[..=at].rotate_right(1);
            }
        }
        let Some(front) = windows.first() else {
            return;
        };
        let now = (front.id, in_use.map(|(_, thing)| thing).unwrap_or_default());
        let before = self.front.replace(now.clone());
        if !self.is_attended {
            return;
        }
        match before {
            Some(before) if before.0 != now.0 => {
                let _ = self.teller.cut(Event::CameForward);
            }
            Some(before) if before.1 != now.1 => {
                if let Ok(at) = Mouse::get_cursor_pos() {
                    let (x, y) = (f64::from(at.get_x()), f64::from(at.get_y()));
                    if front.frame.holds(x, y) {
                        let _ = self.teller.cut(Event::Clicked(x, y));
                    }
                }
            }
            _ => {}
        }
        if self.stirred.elapsed() > LOOKED_AGAIN {
            self.stirred = Instant::now();
            let _ = self.teller.events.send(Event::Stirred);
        }
    }

    fn file(&mut self, window: &Standing) -> String {
        self.programs.file(window.program)
    }

    /// The part of a window a click was in, or the largest.
    fn pane(&self, window: &Standing, pressed: Option<(f64, f64)>) -> Option<Pane> {
        let mut panes = self.eyes.panes(handle(window)?);
        let at = pressed
            .and_then(|(x, y)| panes.iter().position(|pane| pane.view.holds(x, y)))
            .unwrap_or(0);
        (at < panes.len()).then(|| panes.swap_remove(at))
    }

    /// Says where the pictures in a page are from, by reading its code.
    fn picture_page(&mut self, page: &mut Piece, address: &str) {
        if !address.starts_with("https://") || !has_picture(page) {
            return;
        }
        let known = self.pictured.iter().position(|(own, _)| own == address);
        let at = known.unwrap_or_else(|| {
            let code = (self.fetch)(address).unwrap_or_default();
            let sources = images::sources(&String::from_utf8_lossy(&code), address);
            self.pictured.push((address.to_owned(), sources));
            if self.pictured.len() > MOST_PICTURED {
                self.pictured.remove(0);
            }
            self.pictured.len() - 1
        });
        images::place(page, &self.pictured[at].1);
    }

    /// The whole of a word processor's document, from its file.
    ///
    /// Somebody may have written a good deal since they saved it. Then what is
    /// on the screen is not in the file, and is what is shown.
    fn saved(&mut self, window: &Standing, pane: &Pane) -> Option<Paper> {
        let names = programs::names(&window.title);
        let file = names
            .iter()
            .find_map(|name| programs::lately_opened(name))?;
        let mut paper = self.papers.saved(&file)?;
        paper.opening = self.eyes.first_in_view(pane);
        let is_there = paper
            .opening
            .as_ref()
            .is_none_or(|opening| paper.says(opening));
        is_there.then_some(paper)
    }

    fn open_quietly(&mut self, address: &str, window: Option<&Standing>) -> bool {
        let file = window.map(|window| self.file(window));
        let browser = file.as_deref().filter(|file| programs::is_browser(file));
        programs::open(address, browser)
    }
}

impl Desk for Desktop {
    type Mark = Place;

    fn scene(&mut self, never: &[String]) -> Scene {
        let mut windows = self.standing();
        self.notice(&mut windows);
        let is_kept = |window: &Standing| {
            let is_called = |name: &String| scene::is_same(name, &window.app);
            scene::is_secret(&window.app) || never.iter().any(is_called)
        };
        let screen = self.eyes.screen().map(|(_, frame)| frame);
        let screens: Vec<Rect> = screen.into_iter().collect();
        Scene::new(windows, &screens, is_kept)
    }

    /// Behind a lock nobody can have a picture of the screen, not even of one
    /// dot of it.
    fn is_locked(&mut self) -> bool {
        let Some((screen, _)) = self.eyes.screen() else {
            return true;
        };
        let dot = Some([1, 1]);
        capture_window_ex(screen, Using::BitBlt, Area::ClientOnly, dot, dot).is_err()
    }

    fn idle(&mut self) -> Option<f64> {
        None
    }

    fn called(&mut self, window: &Standing) -> String {
        window.app.clone()
    }

    fn is_browser(&mut self, window: &Standing) -> bool {
        programs::is_browser(&self.file(window))
    }

    fn is_private(&mut self, window: &Standing) -> Option<bool> {
        let handle = handle(window)?;
        let name = self.eyes.name(handle)?;
        Some(scene::is_private(&name) || self.eyes.has_private_mark(handle))
    }

    fn front(&mut self, window: &Standing) -> Option<(String, String, Rect)> {
        let pane = self.pane(window, None)?;
        (pane.holds == Holds::Page).then_some((pane.title, pane.address, pane.view))
    }

    fn read(&mut self, window: &Standing, ask: Ask<Place>) -> Option<Found<Place>> {
        let Some(pane) = self.pane(window, ask.pressed) else {
            // A browser with no page in it yet is only its buttons.
            if self.is_browser(window) {
                return None;
            }
            let copy = self.eyes.whole(handle(window)?)?;
            return Some(Found {
                what: What::Whole(copy.tree),
                title: window.title.clone(),
                address: String::new(),
                view: window.frame,
                marks: copy.marks,
                is_coming: false,
            });
        };
        if pane.holds == Holds::Words {
            let mut marks = Vec::new();
            let what = if let Some(paper) = self.saved(window, &pane) {
                What::Paper(Box::new(paper))
            } else {
                let runs = self.eyes.styled(&pane);
                if runs.iter().any(|run| !run.text.trim().is_empty()) {
                    What::Words(runs)
                } else {
                    // Some programs give their documents only in pieces.
                    let copy = self.eyes.copy(&pane)?;
                    marks = copy.marks;
                    What::Document(copy.tree)
                }
            };
            return Some(Found {
                what,
                title: window.title.clone(),
                address: String::new(),
                view: pane.view,
                marks,
                is_coming: false,
            });
        }
        let mut copy = self.eyes.copy(&pane)?;
        if copy.tree.children.is_empty() || (ask.stop)() {
            return None;
        }
        self.picture_page(&mut copy.tree, &pane.address);
        let what = if self.is_browser(window) {
            // A PDF is read from what the browser says of it, there being
            // nothing here that reads the file.
            let is_paper = Viewer::in_page(&copy.tree).is_some();
            What::Page(if is_paper {
                flowing(&copy.tree)
            } else {
                copy.tree
            })
        } else {
            What::Document(copy.tree)
        };
        Some(Found {
            what,
            title: pane.title,
            address: pane.address,
            view: pane.view,
            marks: copy.marks,
            is_coming: pane.is_coming,
        })
    }

    fn whereabouts(&mut self, marks: &[Place]) -> Vec<Option<Rect>> {
        self.eyes.whereabouts(marks)
    }

    fn picture(&mut self, scene: &Scene, area: Rect, width: usize) -> Option<Greys> {
        drawn(scene, area, width, |window| {
            let picture = capture_window(handle(window)?).ok()?;
            Some(Greys {
                width: usize::try_from(picture.width).ok()?,
                height: usize::try_from(picture.height).ok()?,
                bytes: picture
                    .pixels
                    .chunks_exact(4)
                    .map(|dot| grey(dot[0], dot[1], dot[2]))
                    .collect(),
            })
        })
    }

    fn listen(&mut self, _window: &Standing) {}

    fn attend(&mut self, is_watched: bool) {
        self.is_attended = is_watched;
    }

    fn visit(&mut self, address: &str, from: &Left) -> bool {
        let window = from.window.as_ref().filter(|_| from.is_open);
        let tab = window
            .and_then(handle)
            .and_then(|window| self.eyes.open_tab(window));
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
        let Some((left, tab)) = self.left.drain(at..).next() else {
            return Way::Gone;
        };
        let window = left.window.as_ref();
        let stands = window.filter(|window| windows.iter().any(|one| one.id == window.id));
        if let (Some(window), Some(tab)) = (stands, tab) {
            if self.eyes.select(&tab) {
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

fn handle(window: &Standing) -> Option<isize> {
    isize::try_from(window.id).ok()
}

/// A window's name without that of its program.
fn titled(name: &str, app: &str) -> String {
    // The words that say a window is private are after that name.
    if scene::is_private(name) {
        return name.to_owned();
    }
    let bare = scene::without_program(name, |last| programs::is_own_name(last, app));
    scene::without_folder(programs::without_count(bare)).to_owned()
}

fn has_picture(piece: &Piece) -> bool {
    piece.role == Role::Image || piece.children.iter().any(has_picture)
}
