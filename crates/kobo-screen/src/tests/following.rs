//! The engine on a computer that is only pretended.

use super::{at, boxed, words, SENTENCE};
use crate::engine::{Ask, Desk, Engine, Event, Found, Left, Mark, Say, Turns, Way, What};
use crate::lighten::Greys;
use crate::pdf::Paper;
use crate::piece::{Piece, Rect, Role};
use crate::policy::Standing;
use crate::scene::Scene;
use crate::writer::Written;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What is on the pretended screen.
#[derive(Default)]
struct Table {
    windows: Vec<(Standing, Tab)>,
    /// Pages the engine had read, by their addresses.
    reads: Vec<String>,
    opened: Vec<String>,
    left: Option<Left>,
    is_locked: bool,
    /// Whether nobody has touched the computer for a while.
    is_left: bool,
}

/// The page a window is at.
#[derive(Clone, Default)]
struct Tab {
    address: String,
    title: String,
    paragraphs: Vec<String>,
    /// How far down it has been scrolled.
    down: f64,
    /// The document that is open in it, when it is one with a file.
    paper: Option<Paper>,
}

struct Pretend(Rc<RefCell<Table>>);

const SCREEN: Rect = Rect::new(0.0, 0.0, 1000.0, 800.0);

fn tab(address: &str, title: &str, about: &str) -> Tab {
    Tab {
        address: address.to_owned(),
        title: title.to_owned(),
        paragraphs: (0..30)
            .map(|number| format!("{about} {number}. {SENTENCE} {SENTENCE}"))
            .collect(),
        down: 0.0,
        paper: None,
    }
}

impl Tab {
    fn frame(&self, number: usize, within: Rect) -> Rect {
        let y = 100.0 * f64::from(u16::try_from(number).unwrap());
        at(within.x, within.y + y - self.down, within.width, 90.0)
    }

    fn tree(&self, view: Rect) -> Piece {
        let lines = self.paragraphs.iter().enumerate().map(|(number, text)| {
            let mut said = words(text);
            said.frame = self.frame(number, view);
            let frame = said.frame;
            Piece {
                frame,
                ..boxed([said])
            }
        });
        Piece {
            address: self.address.clone(),
            frame: view,
            ..boxed(lines).role(Role::Page)
        }
    }
}

impl Desk for Pretend {
    type Mark = (u64, usize);

    fn scene(&mut self, never: &[String]) -> Scene {
        let windows = self.0.borrow().windows.clone();
        let windows = windows.into_iter().map(|(window, _)| window).collect();
        Scene::new(windows, &[SCREEN], |window| never.contains(&window.app))
    }

    fn is_locked(&mut self) -> bool {
        self.0.borrow().is_locked
    }

    fn idle(&mut self) -> Option<f64> {
        Some(if self.0.borrow().is_left { 600.0 } else { 1.0 })
    }

    fn called(&mut self, window: &Standing) -> String {
        window.app.clone()
    }

    fn is_browser(&mut self, window: &Standing) -> bool {
        window.app == "Browser"
    }

    fn is_private(&mut self, _: &Standing) -> Option<bool> {
        Some(false)
    }

    fn front(&mut self, window: &Standing) -> Option<(String, String, Rect)> {
        let table = self.0.borrow();
        let (_, tab) = table.windows.iter().find(|(one, _)| one.id == window.id)?;
        Some((tab.title.clone(), tab.address.clone(), window.frame))
    }

    fn read(&mut self, window: &Standing, _: Ask<Self::Mark>) -> Option<Found<Self::Mark>> {
        let mut table = self.0.borrow_mut();
        let at = table
            .windows
            .iter()
            .position(|(one, _)| one.id == window.id)?;
        let tab = table.windows[at].1.clone();
        table.reads.push(tab.address.clone());
        let marks = tab.paragraphs.iter().enumerate();
        Some(Found {
            what: tab.paper.clone().map_or_else(
                || What::Page(tab.tree(window.frame)),
                |paper| What::Paper(Box::new(paper)),
            ),
            title: tab.title.clone(),
            address: tab.address.clone(),
            view: window.frame,
            marks: marks
                .map(|(number, words)| Mark {
                    words: words.clone(),
                    frame: tab.frame(number, window.frame),
                    place: (window.id, number),
                })
                .collect(),
            is_coming: false,
        })
    }

    fn whereabouts(&mut self, marks: &[Self::Mark]) -> Vec<Option<Rect>> {
        let table = self.0.borrow();
        let find = |(id, number): &(u64, usize)| {
            let (window, tab) = table.windows.iter().find(|(one, _)| one.id == *id)?;
            Some(tab.frame(*number, window.frame))
        };
        marks.iter().map(find).collect()
    }

    fn picture(&mut self, _: &Scene, _: Rect, width: usize) -> Option<Greys> {
        Some(Greys {
            bytes: vec![255; width * 8],
            width,
            height: 8,
        })
    }

    fn listen(&mut self, _: &Standing) {}

    fn attend(&mut self, _: bool) {}

    fn visit(&mut self, address: &str, from: &Left) -> bool {
        let mut table = self.0.borrow_mut();
        table.opened.push(address.to_owned());
        table.left = Some(from.clone());
        table.windows[0].1 = tab(address, "The link", "Terns");
        table.windows[0].0.title = "The link".to_owned();
        true
    }

    fn go_back(&mut self, _: &str, _: &[Standing]) -> Way {
        let left = self.0.borrow_mut().left.take();
        let Some(window) = left.and_then(|left| left.window) else {
            return Way::Gone;
        };
        let mut table = self.0.borrow_mut();
        table.windows[0].1 = tab("https://example.org/a", "Kingfishers", "Birds");
        table.windows[0].0.title = "Kingfishers".to_owned();
        Way::Tab(Some(window.id))
    }
}

fn window(id: u64, app: &str, title: &str, frame: Rect) -> Standing {
    Standing {
        id,
        program: u32::try_from(id).unwrap(),
        app: app.to_owned(),
        title: title.to_owned(),
        frame,
        share: 0.0,
    }
}

/// Changes something on the screen, and says what is heard of it.
type Step<'a> = &'a dyn Fn(&mut Table) -> Option<Event>;

/// Runs the engine through some steps, each of them given a little while, and
/// gives what it said after each.
fn play(windows: Vec<(Standing, Tab)>, steps: &[Step]) -> Vec<Vec<Say>> {
    let table = Rc::new(RefCell::new(Table {
        windows,
        ..Table::default()
    }));
    let said: Rc<RefCell<Vec<Say>>> = Rc::default();
    let heard = Rc::clone(&said);
    let mut engine = Engine::new(
        Pretend(Rc::clone(&table)),
        Arc::new(Turns::default()),
        move |say| {
            heard.borrow_mut().push(say);
        },
    );
    let mut all = Vec::new();
    let first: Step = &|_| Some(Event::Watching(true));
    for step in [first].iter().chain(steps) {
        let (sender, events) = mpsc::channel();
        let event = step(&mut table.borrow_mut());
        if let Some(event) = event {
            sender.send(event).unwrap();
        }
        // The engine runs here and not beside this, so whatever stops it has
        // to come from somewhere else.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(900));
            let _ = sender.send(Event::Stop);
        });
        engine.run(&events);
        all.push(std::mem::take(&mut *said.borrow_mut()));
    }
    all
}

fn whole() -> Rect {
    at(0.0, 0.0, 1000.0, 800.0)
}

fn birds() -> (Standing, Tab) {
    (
        window(1, "Browser", "Kingfishers", whole()),
        tab("https://example.org/a", "Kingfishers", "Birds"),
    )
}

/// The page that was put up, by its address.
fn book(said: &[Say]) -> Option<&str> {
    said.iter().rev().find_map(|say| match say {
        Say::Book { address, .. } => Some(address.as_str()),
        _ => None,
    })
}

#[test]
fn another_tab_puts_up_its_page_and_scrolling_says_where() {
    let said = play(
        vec![birds()],
        &[
            &|table| {
                table.windows[0].1.down = 1000.0;
                Some(Event::Scrolled)
            },
            &|table| {
                table.windows[0].1 = tab("https://example.org/b", "Herons", "Herons");
                table.windows[0].0.title = "Herons".to_owned();
                Some(Event::Renamed)
            },
        ],
    );
    assert_eq!(book(&said[0]), Some("https://example.org/a"));
    assert_eq!(said[0].len(), 1, "a page that stays is put up once");
    let Say::Place { key, words } = &said[1][0] else {
        panic!("{:?}", said[1]);
    };
    assert_eq!(key, "https://example.org/a");
    assert!(words.starts_with("Birds 10."), "{words}");
    assert_eq!(book(&said[2]), Some("https://example.org/b"));
}

#[test]
fn a_tab_come_back_to_is_put_up_where_it_was_left() {
    let said = play(
        vec![birds()],
        &[
            &|table| {
                table.windows[0].1.down = 1500.0;
                Some(Event::Scrolled)
            },
            &|table| {
                table.windows[0].1 = tab("https://example.org/b", "Herons", "Herons");
                Some(Event::Renamed)
            },
            &|table| {
                table.windows[0].1 = birds().1;
                table.windows[0].1.down = 1500.0;
                Some(Event::Renamed)
            },
        ],
    );
    let Say::Book { address, place, .. } = &said[3][0] else {
        panic!("{:?}", said[3]);
    };
    assert_eq!(address, "https://example.org/a");
    assert!(place.starts_with("Birds 15."), "{place}");
    assert_eq!(said[3].len(), 1);
}

fn two() -> Vec<(Standing, Tab)> {
    let mut one = birds();
    one.0.frame = at(0.0, 0.0, 500.0, 800.0);
    let mut other = (
        window(2, "Browser", "Herons", at(500.0, 0.0, 500.0, 800.0)),
        tab("https://example.org/b", "Herons", "Herons"),
    );
    other.0.program = 1;
    vec![one, other]
}

#[test]
fn two_windows_are_the_desktop_until_one_is_clicked_or_picked() {
    let said = play(
        two(),
        &[&|_| Some(Event::Clicked(100.0, 100.0)), &|_| {
            Some(Event::Chosen("window-2".to_owned()))
        }],
    );
    let Say::Desktop { picture, sections } = &said[0][0] else {
        panic!("{:?}", said[0]);
    };
    assert!(picture.is_some());
    let titles: Vec<&str> = sections
        .iter()
        .map(|section| section.title.as_str())
        .collect();
    assert_eq!(titles, ["Kingfishers", "Herons"]);
    assert_eq!(sections[1].area, [5000, 0, 5000, 10_000]);
    assert_eq!(book(&said[1]), Some("https://example.org/a"));
    assert_eq!(book(&said[2]), Some("https://example.org/b"));
}

#[test]
fn a_link_pressed_on_the_reader_opens_and_back_goes_back() {
    let visit = |_: &mut Table| {
        Some(Event::Visit {
            key: "https://example.org/a".to_owned(),
            address: "https://example.org/terns".to_owned(),
        })
    };
    let back = |_: &mut Table| {
        Some(Event::Return {
            key: "https://example.org/a".to_owned(),
        })
    };
    let said = play(vec![birds()], &[&visit, &back, &back]);
    assert_eq!(book(&said[1]), Some("https://example.org/terns"));
    assert_eq!(book(&said[2]), Some("https://example.org/a"));
    let gone = Say::Word("The page before is no longer open on your computer.");
    assert_eq!(said[3], [gone]);
}

#[test]
fn a_page_that_comes_after_its_name_is_waited_for() {
    let said = play(
        vec![birds()],
        &[
            &|table| {
                table.is_left = true;
                table.windows[0].0.title = "Herons".to_owned();
                Some(Event::Renamed)
            },
            // Nothing says that it has come.
            &|table| {
                table.windows[0].1 = tab("https://example.org/b", "Herons", "Herons");
                None
            },
        ],
    );
    assert_eq!(book(&said[1]), None);
    assert_eq!(book(&said[2]), Some("https://example.org/b"));
}

#[test]
fn the_rest_of_a_page_that_was_still_opening_is_read() {
    let herons = || tab("https://example.org/b", "Herons", "Herons");
    let said = play(
        vec![birds()],
        &[
            &|table| {
                table.is_left = true;
                table.windows[0].0.title = "Herons".to_owned();
                table.windows[0].1 = herons();
                table.windows[0].1.paragraphs.truncate(12);
                Some(Event::Renamed)
            },
            // Nothing says that the rest has come.
            &|table| {
                table.windows[0].1 = herons();
                None
            },
            &|_| None,
        ],
    );
    let html = |said: &[Say]| {
        said.iter().rev().find_map(|say| match say {
            Say::Book { html, .. } => Some(html.clone()),
            _ => None,
        })
    };
    assert!(!html(&said[1]).unwrap().contains("Herons 29."));
    let rest = html(&said[2..].concat()).unwrap();
    assert!(rest.contains("Herons 29."));
}

#[test]
fn an_address_that_opens_something_else_is_not_opened() {
    let said = play(
        vec![birds()],
        &[&|_| {
            Some(Event::Visit {
                key: "https://example.org/a".to_owned(),
                address: "file:///etc/passwd".to_owned(),
            })
        }],
    );
    assert_eq!(
        said[1],
        [Say::Word("Your computer could not open this link.")]
    );
}

#[test]
fn a_page_that_is_held_stays_until_it_is_let_go() {
    let other = |table: &mut Table| {
        table.windows[0].1 = tab("https://example.org/b", "Herons", "Herons");
        table.windows[0].0.title = "Herons".to_owned();
        Some(Event::Renamed)
    };
    let said = play(
        vec![birds()],
        &[&|_| Some(Event::Hold(true)), &other, &|_| {
            Some(Event::Hold(false))
        }],
    );
    assert!(said[2].is_empty());
    assert_eq!(book(&said[3]), Some("https://example.org/b"));
}

#[test]
fn private_windows_secrets_and_programs_left_out_are_never_read() {
    let mut private = birds();
    private.0.title = "Kingfishers - Browser (Incognito)".to_owned();
    assert!(play(vec![private], &[]).concat().is_empty());
    let said = play(
        vec![birds()],
        &[
            &|_| Some(Event::Never(vec!["Browser".to_owned()])),
            &|table| {
                table.windows[0].1 = tab("https://example.org/b", "Herons", "Herons");
                Some(Event::Renamed)
            },
        ],
    );
    assert!(said[1..].concat().is_empty());
}

#[test]
fn nothing_is_read_behind_a_lock_or_with_nobody_there() {
    let said = play(
        vec![birds()],
        &[
            &|table| {
                table.is_locked = true;
                table.windows[0].1 = tab("https://example.org/b", "Herons", "Herons");
                Some(Event::Renamed)
            },
            &|table| {
                table.is_locked = false;
                Some(Event::Watching(false))
            },
            &|_| Some(Event::Renamed),
            &|_| Some(Event::Watching(true)),
        ],
    );
    assert!(said[1].is_empty() && said[2].is_empty() && said[3].is_empty());
    assert_eq!(book(&said[4]), Some("https://example.org/b"));
}

#[test]
fn a_look_that_something_new_ended_is_begun_again() {
    let turns = Turns::default();
    for _ in 0..10 {
        turns.cut_short();
    }
    // Only so often: a name that keeps changing would let nothing be read.
    assert_eq!(format!("{turns:?}").matches('3').count(), 2);
    let began = Instant::now();
    assert_eq!(play(vec![birds()], &[]).len(), 1);
    assert!(began.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_document_is_followed_by_the_page_its_window_is_at() {
    let paper = |text: &str, opening: &str| Paper {
        written: Written {
            html: format!("<p>{text}</p>"),
            letters: text.len(),
            paragraphs: vec![text.to_owned()],
            ..Written::default()
        },
        title: "On Terns".to_owned(),
        file: "/home/somebody/terns.pdf".into(),
        folder: std::env::temp_dir(),
        opening: Some(opening.to_owned()),
    };
    let first = "The first page is about terns.";
    let whole = "The first page is about terns. The second is about gulls.";
    let viewer = Tab {
        paper: Some(paper(first, "The first page")),
        ..Tab::default()
    };
    let frame = at(0.0, 0.0, 1000.0, 800.0);
    let said = play(
        vec![(window(1, "Viewer", "terns.pdf", frame), viewer)],
        &[
            &|_| None,
            // The rest of it has been read.
            &|table| {
                table.windows[0].1.paper = Some(paper(whole, "The first page"));
                Some(Event::Loaded)
            },
            &|table| {
                table.windows[0].1.paper = Some(paper(whole, "The second"));
                Some(Event::Loaded)
            },
        ],
    );
    let all: Vec<&Say> = said.iter().flatten().collect();
    let [Say::Book {
        key, title, folder, ..
    }, Say::Book { html, place, .. }, Say::Place { words, .. }] = all.as_slice()
    else {
        panic!("{all:?}");
    };
    assert_eq!(key, "file:///home/somebody/terns.pdf");
    assert_eq!(title, "On Terns");
    assert!(folder.is_some());
    assert!(html.contains("gulls"));
    assert_eq!(place, "The first page");
    assert_eq!(words, "The second");
}
