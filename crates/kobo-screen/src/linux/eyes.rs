//! Reads windows through the accessibility tree, which is how a program that
//! speaks a page to somebody who cannot see it gets at the words.

use super::dbus::{Body, Bus, Call, Error, Message, Place};
use super::roles::{self, number, Told};
use crate::address::resolved;
use crate::engine::Mark;
use crate::piece::{joined, Flow, Kind, Piece, Rect, Role};
use crate::styled;
use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const TEXT: &str = "org.a11y.atspi.Text";

/// How long a program may take over one answer. One that is busy starting, or
/// has stopped answering, is not waited for.
const PATIENCE: Duration = Duration::from_millis(1500);

/// The most pieces read from one page. This is only there for a page that
/// never ends.
pub const MOST_PIECES: usize = 120_000;

/// Pieces asked about at a time, in the order they come in the page, so that
/// the start of a long one is known long before its end.
const AT_ONCE: usize = 1200;

/// How long a page is read before its start is worth showing by itself, and
/// how much of it that takes.
const LONG: Duration = Duration::from_millis(250);
const ENOUGH: usize = 1500;

/// States a thing can be in, by the desktop's numbers for them.
mod state {
    pub const ACTIVE: u32 = 1;
    pub const BUSY: u32 = 3;
    pub const FOCUSED: u32 = 12;
    pub const SELECTED: u32 = 23;
    pub const SHOWING: u32 = 25;
    pub const ICONIFIED: u32 = 14;
}

/// The relation a window has to the page it was made to show.
const EMBEDS: u32 = 13;

/// How a program describes its words.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Manner {
    /// Each run of words is a thing of its own.
    Apart,
    /// The words of a box are said of the box, with a mark in them for each
    /// thing that is in it.
    Within,
}

/// A program on the desktop that can be read.
#[derive(Clone, Debug)]
pub struct Program {
    pub place: Place,
    pub name: String,
    pub process: u32,
    pub manner: Manner,
}

/// A window of one, as the program itself tells of it.
#[derive(Clone, Debug)]
pub struct Window {
    pub place: Place,
    pub title: String,
    pub frame: Rect,
    pub is_active: bool,
    pub is_showing: bool,
}

/// A part of a window that holds something of its own.
#[derive(Clone, Debug)]
pub struct Pane {
    pub place: Place,
    /// Whether it is a page in a browser, or the text of a document.
    pub is_web: bool,
    /// What of it shows.
    pub view: Rect,
    pub title: String,
    pub address: String,
    /// Whether more of it is still on its way.
    pub is_coming: bool,
}

/// A page copied out, and where to ask what of it shows.
#[derive(Clone, Debug, Default)]
pub struct Copy {
    pub tree: Piece,
    pub marks: Vec<Mark<Place>>,
}

pub struct Eyes {
    bus: Bus,
    /// What places are measured from: the corner of the screen, or of the
    /// window they are in where nobody is told where that is.
    from: u32,
}

/// Whether the desktop lets one program read another's windows, which most do
/// not until something asks for it.
pub struct Switch {
    session: Bus,
}

impl Switch {
    /// # Errors
    ///
    /// When nobody is logged in to a desktop here.
    pub fn find() -> Result<Self, Error> {
        Ok(Self {
            session: Bus::session()?.0,
        })
    }

    fn place() -> Place {
        Place::new("org.a11y.Bus", "/org/a11y/bus")
    }

    /// Whether programs that are started now can be read. One that was
    /// running before it was turned on may still not be.
    #[must_use]
    pub fn is_on(&self) -> bool {
        let ask = Self::place().property("org.a11y.Status", "IsEnabled");
        self.session
            .call(&ask, PATIENCE)
            .ok()
            .and_then(|answer| answer.read().any_bool())
            .unwrap_or(false)
    }

    /// # Errors
    ///
    /// When the desktop has no such switch.
    pub fn set(&self, is_on: bool) -> Result<(), Error> {
        let body = Body::new()
            .string("org.a11y.Status")
            .string("IsEnabled")
            .any_bool(is_on);
        let ask = Self::place().ask("org.freedesktop.DBus.Properties", "Set", body);
        self.session.call(&ask, PATIENCE).map(drop)
    }

    /// Opens the bus the readable programs are on.
    ///
    /// # Errors
    ///
    /// When it is not running and cannot be started.
    pub fn open(&self, is_measured: bool) -> Result<(Eyes, Receiver<Message>), Error> {
        let ask = Self::place().ask("org.a11y.Bus", "GetAddress", Body::new());
        let answer = self.session.call(&ask, Duration::from_secs(5))?;
        let address = answer.read().string().ok_or(Error::Silent)?.to_owned();
        let (bus, announced) = Bus::open(&address)?;
        let from = u32::from(!is_measured);
        Ok((Eyes { bus, from }, announced))
    }
}

fn frame_of(answer: Option<&Message>) -> Rect {
    let read = |answer: &Message| {
        let mut reader = answer.read();
        let mut side = || reader.int().map(f64::from);
        Some(Rect::new(side()?, side()?, side()?, side()?))
    };
    // A thing with no place says that it is less than nothing across.
    answer
        .and_then(read)
        .filter(|frame| frame.width >= 0.0 && frame.height >= 0.0)
        .unwrap_or_default()
}

fn words_of(answer: Option<&Message>) -> String {
    answer
        .and_then(|answer| answer.read().any_string().map(str::to_owned))
        .unwrap_or_default()
}

fn has(answer: Option<&Message>, state: u32) -> bool {
    answer
        .and_then(|answer| answer.read().list(4, super::dbus::Reader::uint))
        .and_then(|words| words.get((state / 32) as usize).copied())
        .is_some_and(|word| word & (1 << (state % 32)) != 0)
}

fn number_of(answer: Option<&Message>) -> u32 {
    answer
        .and_then(|answer| answer.read().uint())
        .unwrap_or_default()
}

fn told_of(answer: Option<&Message>) -> Told {
    answer
        .and_then(|answer| answer.read().pairs().map(|pairs| Told::new(&pairs)))
        .unwrap_or_default()
}

fn places_of(answer: Option<&Message>) -> Vec<Place> {
    answer
        .and_then(|answer| answer.read().places())
        .unwrap_or_default()
        .into_iter()
        .filter(|place| !place.is_none())
        .collect()
}

impl Eyes {
    fn ask(&self, calls: &[Call]) -> Vec<Option<Message>> {
        self.bus.ask(calls, PATIENCE)
    }

    fn one(&self, call: &Call) -> Option<Message> {
        self.bus.call(call, PATIENCE).ok()
    }

    fn extents(&self, place: &Place) -> Call {
        place.ask(COMPONENT, "GetExtents", Body::new().uint(self.from))
    }

    // MARK: Programs and windows

    /// Has the programs tell of things as they happen, such as a page that has
    /// loaded.
    pub fn listen(&self, events: &[(&str, &str, &str)]) {
        for event in events {
            let _ = self.bus.hear(&rule(event));
            // Newer desktops want to know which of a thing's names to send
            // along, and older ones have no such question.
            let long = Body::new().string(&spelt(event)).no_strings().string("");
            if self.register("RegisterEvent", long).is_none() {
                self.register("RegisterEvent", Body::new().string(&spelt(event)));
            }
        }
    }

    /// Has them stop telling.
    pub fn leave(&self, events: &[(&str, &str, &str)]) {
        for event in events {
            self.bus.leave(&rule(event));
            self.register("DeregisterEvent", Body::new().string(&spelt(event)));
        }
    }

    fn register(&self, member: &'static str, event: Body) -> Option<Message> {
        const REGISTRY: &str = "org.a11y.atspi.Registry";
        let registry = Place::new(REGISTRY, "/org/a11y/atspi/registry");
        self.one(&registry.ask(REGISTRY, member, event))
    }

    /// Every program that can be read.
    #[must_use]
    pub fn programs(&self) -> Vec<Program> {
        let root = Place::new("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root");
        let answer = self.one(&root.ask(ACCESSIBLE, "GetChildren", Body::new()));
        let places = places_of(answer.as_ref());
        let calls: Vec<Call> = places
            .iter()
            .flat_map(|place| {
                [
                    place.property(ACCESSIBLE, "Name"),
                    place.property("org.a11y.atspi.Application", "ToolkitName"),
                ]
            })
            .collect();
        let answers = self.ask(&calls);
        places
            .into_iter()
            .zip(answers.chunks(2))
            .filter_map(|(place, answers)| {
                let toolkit = words_of(answers[1].as_ref());
                Some(Program {
                    process: self.bus.process(&place.program)?,
                    name: words_of(answers[0].as_ref()),
                    manner: if toolkit == "Chromium" {
                        Manner::Apart
                    } else {
                        Manner::Within
                    },
                    place,
                })
            })
            .collect()
    }

    /// The windows a program has.
    #[must_use]
    pub fn windows(&self, program: &Program) -> Vec<Window> {
        let answer = self.one(&program.place.ask(ACCESSIBLE, "GetChildren", Body::new()));
        let places = places_of(answer.as_ref());
        let calls: Vec<Call> = places
            .iter()
            .flat_map(|place| {
                [
                    place.property(ACCESSIBLE, "Name"),
                    place.ask(ACCESSIBLE, "GetState", Body::new()),
                    self.extents(place),
                ]
            })
            .collect();
        let answers = self.ask(&calls);
        places
            .into_iter()
            .zip(answers.chunks(3))
            .map(|(place, answers)| Window {
                place,
                title: words_of(answers[0].as_ref()),
                is_active: has(answers[1].as_ref(), state::ACTIVE),
                is_showing: has(answers[1].as_ref(), state::SHOWING)
                    && !has(answers[1].as_ref(), state::ICONIFIED),
                frame: frame_of(answers[2].as_ref()),
            })
            .collect()
    }

    // MARK: Panes

    /// The parts of a window worth reading, the largest first.
    ///
    /// Asking a browser's window what it is related to is what a program that
    /// speaks does first, and is what has the browser make a tree of its page.
    /// One that has not been asked shows a window with nothing in it.
    #[must_use]
    pub fn panes(&self, window: &Window) -> Vec<Pane> {
        let answer = self.one(&window.place.ask(ACCESSIBLE, "GetRelationSet", Body::new()));
        let related = answer
            .as_ref()
            .and_then(|answer| {
                answer.read().list(8, |reader| {
                    let kind = reader.uint()?;
                    Some((kind, reader.places()?))
                })
            })
            .unwrap_or_default();
        let mut found: Vec<Place> = related
            .into_iter()
            .filter(|(kind, _)| *kind == EMBEDS)
            .flat_map(|(_, places)| places)
            .collect();
        if found.is_empty() {
            found = self.search(&window.place, 1500, |role, _| {
                if roles::is_document(role) || role == number::TEXT {
                    Seek::Found
                } else if roles::is_furniture(role) || role == number::STATIC {
                    Seek::Past
                } else {
                    Seek::Inside
                }
            });
        }
        let mut panes: Vec<Pane> = self
            .described(&found)
            .into_iter()
            .filter_map(|mut pane| {
                if pane.view.is_empty() {
                    pane.view = window.frame;
                }
                pane.view = pane.view.shared(&window.frame).or_else(|| {
                    // Where windows are not measured from the screen, neither
                    // is what is in them.
                    (self.from == 1).then_some(pane.view)
                })?;
                Some(pane)
            })
            .collect();
        panes.sort_by(|one, other| other.view.area().total_cmp(&one.view.area()));
        panes
    }

    fn described(&self, places: &[Place]) -> Vec<Pane> {
        let calls: Vec<Call> = places
            .iter()
            .flat_map(|place| {
                [
                    place.ask(ACCESSIBLE, "GetRole", Body::new()),
                    place.property(ACCESSIBLE, "Name"),
                    place.ask("org.a11y.atspi.Document", "GetAttributes", Body::new()),
                    self.extents(place),
                    place.ask(ACCESSIBLE, "GetState", Body::new()),
                ]
            })
            .collect();
        let answers = self.ask(&calls);
        places
            .iter()
            .zip(answers.chunks(5))
            .filter(|(_, answers)| has(answers[4].as_ref(), state::SHOWING))
            .map(|(place, answers)| {
                let pairs = answers[2].as_ref().and_then(|answer| {
                    let pairs = answer.read().pairs()?;
                    let address = pairs
                        .iter()
                        .find(|(name, _)| matches!(*name, "URI" | "DocURL"));
                    address.map(|(_, address)| (*address).to_owned())
                });
                let role = number_of(answers[0].as_ref());
                Pane {
                    place: place.clone(),
                    is_web: matches!(role, number::DOCUMENT_WEB | number::DOCUMENT_FRAME),
                    title: words_of(answers[1].as_ref()),
                    address: pairs.unwrap_or_default(),
                    is_coming: has(answers[4].as_ref(), state::BUSY),
                    view: frame_of(answers[3].as_ref()),
                }
            })
            .collect()
    }

    /// The name and address of the page in front in a window, which is all
    /// there is to ask when it may be one that is known.
    #[must_use]
    pub fn page(&self, window: &Window) -> Option<Pane> {
        self.panes(window).into_iter().next()
    }

    /// Goes through what is in something, a layer at a time, for what `seek`
    /// is looking for.
    fn search(
        &self,
        within: &Place,
        most: usize,
        seek: impl Fn(u32, &dyn Fn(u32) -> bool) -> Seek,
    ) -> Vec<Place> {
        let mut found = Vec::new();
        let mut layer = vec![within.clone()];
        let mut looked = 0;
        while !layer.is_empty() && looked < most {
            looked += layer.len();
            let calls: Vec<Call> = layer
                .iter()
                .flat_map(|place| {
                    [
                        place.ask(ACCESSIBLE, "GetRole", Body::new()),
                        place.ask(ACCESSIBLE, "GetState", Body::new()),
                        place.ask(ACCESSIBLE, "GetChildren", Body::new()),
                    ]
                })
                .collect();
            let answers = self.ask(&calls);
            let mut next = Vec::new();
            for (place, answers) in layer.into_iter().zip(answers.chunks(3)) {
                let is = |state: u32| has(answers[1].as_ref(), state);
                match seek(number_of(answers[0].as_ref()), &is) {
                    Seek::Found => found.push(place),
                    Seek::Inside => next.extend(places_of(answers[2].as_ref())),
                    Seek::Past => {}
                }
            }
            layer = next;
        }
        found
    }

    // MARK: Trees

    /// Copies a page out, from its start to its end. `stop` is asked every so
    /// often: its owner has gone to another tab, and the rest of this one is
    /// worth nothing. `partway` is given the start of one that takes a while.
    #[must_use]
    pub fn copy(
        &self,
        pane: &Pane,
        manner: Manner,
        most: usize,
        stop: &dyn Fn() -> bool,
        mut partway: Option<&mut dyn FnMut(Copy)>,
    ) -> Option<Copy> {
        let mut copier = Copier {
            eyes: self,
            manner,
            nodes: Vec::new(),
            marks: Vec::new(),
            unmeasured: Vec::new(),
        };
        let began = Instant::now();
        // The next thing to be read is last.
        let mut ahead = vec![(pane.place.clone(), None)];
        while !ahead.is_empty() && copier.nodes.len() < most {
            if stop() {
                return None;
            }
            let from = ahead.len().saturating_sub(AT_ONCE);
            let mut now = ahead.split_off(from);
            now.reverse();
            let mut next = copier.read(now, &pane.address);
            next.reverse();
            ahead.append(&mut next);
            let is_long = began.elapsed() > LONG && copier.nodes.len() > ENOUGH;
            if is_long && !ahead.is_empty() {
                if let Some(partway) = partway.take() {
                    partway(copier.clone().made(pane)?);
                }
            }
        }
        copier.made(pane)
    }

    /// Where words are now that were copied out before, and nothing for any
    /// that have gone.
    #[must_use]
    pub fn whereabouts(&self, places: &[Place]) -> Vec<Option<Rect>> {
        let calls: Vec<Call> = places.iter().map(|place| self.extents(place)).collect();
        self.ask(&calls)
            .iter()
            .map(|answer| answer.is_some().then(|| frame_of(answer.as_ref())))
            .collect()
    }

    /// The words of a field of several lines, with how they are set.
    #[must_use]
    pub fn styled(&self, place: &Place) -> Vec<styled::Run> {
        let text = place.ask(TEXT, "GetText", Body::new().int(0).int(-1));
        let answer = self.one(&text);
        let words = answer
            .as_ref()
            .and_then(|answer| answer.read().string())
            .unwrap_or_default();
        if words.is_empty() {
            return Vec::new();
        }
        vec![styled::Run {
            text: joined(words.to_owned()),
            ..styled::Run::default()
        }]
    }

    // MARK: Doing

    /// The tab that is open in a browser's window.
    #[must_use]
    pub fn open_tab(&self, window: &Window) -> Option<Place> {
        self.search(&window.place, 900, |role, is| match role {
            number::PAGE_TAB if is(state::SELECTED) => Seek::Found,
            number::PAGE_TAB => Seek::Past,
            role if roles::is_document(role) => Seek::Past,
            _ => Seek::Inside,
        })
        .into_iter()
        .next()
    }

    /// Presses something, and says whether it could be.
    #[must_use]
    pub fn press(&self, place: &Place) -> bool {
        let ask = place.ask("org.a11y.atspi.Action", "DoAction", Body::new().int(0));
        self.one(&ask)
            .and_then(|answer| answer.read().uint())
            .is_some_and(|done| done != 0)
    }

    /// What something is, by the number the desktop has for it.
    #[must_use]
    pub fn role(&self, place: &Place) -> u32 {
        number_of(
            self.one(&place.ask(ACCESSIBLE, "GetRole", Body::new()))
                .as_ref(),
        )
    }

    /// The page a document is at, counted from nothing, when it has pages and
    /// says so.
    #[must_use]
    pub fn page_of(&self, document: &Place) -> Option<usize> {
        let ask = document.property("org.a11y.atspi.Document", "CurrentPageNumber");
        let page = self.one(&ask)?.read().any_int()?;
        usize::try_from(page).ok()?.checked_sub(1)
    }

    /// Whether something has the keyboard.
    #[must_use]
    pub fn is_focused(&self, place: &Place) -> bool {
        has(
            self.one(&place.ask(ACCESSIBLE, "GetState", Body::new()))
                .as_ref(),
            state::FOCUSED,
        )
    }
}

enum Seek {
    Found,
    /// Look at what is in it.
    Inside,
    /// Nothing in it is wanted.
    Past,
}

#[derive(Clone)]
struct Node {
    piece: Piece,
    parent: Option<usize>,
    /// Whether it is, or is part of, a table that is not one.
    is_layout: bool,
    tag: String,
    children: Vec<usize>,
    /// What goes in it in its order, when its words are said of it.
    runs: Vec<Run>,
}

/// Something in a box: a run of its own words, or the next thing in it.
#[derive(Clone, Debug)]
enum Run {
    Words(Words),
    Next,
}

/// A run of a box's words, with the letters of it that it goes from and to.
#[derive(Clone, Debug, Default)]
struct Words {
    said: String,
    from: i32,
    to: i32,
    set: Style,
    frame: Rect,
}

/// How words are set, where that is not the way the ones round them are.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Style {
    strong: bool,
    leaning: bool,
    code: bool,
    /// Put there by the browser: the bullet of a list.
    is_marker: bool,
}

impl Style {
    fn new(pairs: &[(&str, &str)]) -> Self {
        let mut style = Self::default();
        for (name, value) in pairs {
            match *name {
                "weight" => {
                    style.strong =
                        *value == "bold" || value.parse::<u32>().is_ok_and(|weight| weight >= 600);
                }
                "style" | "font-style" => {
                    style.leaning = matches!(*value, "italic" | "oblique");
                }
                "family-name" => {
                    let name = value.to_lowercase();
                    style.code = ["mono", "courier", "consol", "menlo"]
                        .iter()
                        .any(|part| name.contains(part));
                }
                "auto-generated" => style.is_marker = true,
                _ => {}
            }
        }
        style
    }
}

impl Style {
    /// The same without what everything in the box it is in has: a heading is
    /// bold, and so is all of it.
    fn within(mut self, copier: &Copier, mut parent: Option<usize>) -> Self {
        while let Some(node) = parent.map(|parent| &copier.nodes[parent]) {
            match (node.piece.role, node.piece.kind) {
                (Role::Heading, _) | (_, Kind::Head) => {
                    self.strong = false;
                    self.leaning = false;
                }
                (_, Kind::Strong) => self.strong = false,
                (_, Kind::Emphasis) => self.leaning = false,
                (_, Kind::Code | Kind::Listing) => self.code = false,
                (_, Kind::Math) => return Self::default(),
                _ => {}
            }
            parent = node.parent;
        }
        self
    }
}

impl Words {
    fn piece(self) -> Piece {
        let is_blank = self.said.trim().is_empty();
        let mut piece = Piece {
            value: joined(self.said),
            frame: self.frame,
            ..Piece::new(if self.set.is_marker {
                Role::Marker
            } else {
                Role::Text
            })
        };
        if is_blank || self.set.is_marker {
            return piece;
        }
        for (is_set, kind) in [
            (self.set.code, Kind::Code),
            (self.set.leaning, Kind::Emphasis),
            (self.set.strong, Kind::Strong),
        ] {
            if is_set {
                piece = Piece {
                    kind,
                    frame: self.frame,
                    children: vec![piece],
                    ..Piece::new(Role::Group)
                };
            }
        }
        piece
    }
}

#[derive(Clone)]
struct Copier<'a> {
    eyes: &'a Eyes,
    manner: Manner,
    nodes: Vec<Node>,
    marks: Vec<(usize, Place, String)>,
    /// Boxes whose runs of words have still to be found on the screen.
    unmeasured: Vec<(usize, Place)>,
}

/// Something about to be read, and which it is in.
type Ahead = (Place, Option<usize>);

impl Copier<'_> {
    /// Reads some pieces, and says what is in them.
    ///
    /// Half the things in a page are runs of words. What there is to ask of
    /// one is less than of a box, so what each is comes first.
    fn read(&mut self, pieces: Vec<Ahead>, address: &str) -> Vec<Ahead> {
        let calls: Vec<Call> = pieces
            .iter()
            .flat_map(|(place, _)| {
                [
                    place.ask(ACCESSIBLE, "GetRole", Body::new()),
                    place.property(ACCESSIBLE, "Name"),
                ]
            })
            .collect();
        let known = self.eyes.ask(&calls);
        let mut calls = Vec::new();
        let mut asked = Vec::new();
        for ((place, parent), known) in pieces.into_iter().zip(known.chunks(2)) {
            // It has gone since what it is in was read.
            if known[0].is_none() {
                continue;
            }
            let role = number_of(known[0].as_ref());
            let name = words_of(known[1].as_ref());
            // One with no name has the words in it.
            let is_words =
                role == number::STATIC && self.manner == Manner::Apart && !name.is_empty();
            let from = calls.len();
            calls.push(self.eyes.extents(&place));
            if is_words {
                let body = Body::new().int(0).bool(false);
                calls.push(place.ask(TEXT, "GetAttributeRun", body));
            }
            let is_in_item = parent.is_some_and(|parent: usize| {
                let parent = &self.nodes[parent];
                parent.tag == "li" && parent.children.is_empty()
            });
            if !is_words || is_in_item {
                calls.push(place.ask(ACCESSIBLE, "GetAttributes", Body::new()));
            }
            if !is_words && !roles::is_furniture(role) {
                calls.push(place.ask(ACCESSIBLE, "GetChildren", Body::new()));
                if role == number::LINK {
                    let uri = Body::new().int(0);
                    calls.push(place.ask("org.a11y.atspi.Hyperlink", "GetURI", uri));
                } else if self.manner == Manner::Within || role == number::ENTRY {
                    calls.push(place.ask(TEXT, "GetText", Body::new().int(0).int(-1)));
                }
                if role == number::LINK && self.manner == Manner::Within {
                    calls.push(place.ask(TEXT, "GetText", Body::new().int(0).int(-1)));
                }
            }
            asked.push((place, parent, role, name, is_words, from..calls.len()));
        }
        let answers = self.eyes.ask(&calls);
        let mut next = Vec::new();
        for (place, parent, role, name, is_words, range) in asked {
            let answers = &answers[range];
            let index = self.nodes.len();
            if is_words {
                self.say(&place, parent, name, answers);
            } else {
                self.add(&place, parent, role, name, answers, address);
                let children = places_of(answers.get(2).and_then(Option::as_ref));
                next.extend(children.into_iter().map(|child| (child, Some(index))));
            }
            if let Some(parent) = parent {
                self.nodes[parent].children.push(index);
            }
        }
        let boxes = std::mem::take(&mut self.unmeasured);
        self.style(&boxes);
        self.measure(&boxes);
        next
    }

    /// Writes down a run of words. `answers` are to where it is, how it is
    /// set, and what is told of it if it could be the number of an item.
    fn say(
        &mut self,
        place: &Place,
        parent: Option<usize>,
        words: String,
        answers: &[Option<Message>],
    ) {
        let get = |at: usize| answers.get(at).and_then(Option::as_ref);
        let mut style = get(1)
            .and_then(|answer| answer.read().pairs().map(|pairs| Style::new(&pairs)))
            .unwrap_or_default();
        style.is_marker = told_of(get(2)).tag == "::marker";
        style = style.within(self, parent);
        self.mark(place, &words);
        let words = Words {
            said: words,
            set: style,
            frame: frame_of(get(0)),
            ..Words::default()
        };
        self.nodes.push(Node {
            piece: words.piece(),
            parent,
            is_layout: false,
            tag: String::new(),
            children: Vec::new(),
            runs: Vec::new(),
        });
    }

    /// Notes some words so that where they are can be asked again later. A
    /// few of them say nothing of where in a page somebody is.
    fn mark(&mut self, place: &Place, words: &str) {
        if words.split_whitespace().nth(3).is_some() {
            let words = joined(words.replace('\u{fffc}', " "));
            self.marks.push((self.nodes.len(), place.clone(), words));
        }
    }

    /// Writes down one thing. `answers` are to what was asked of it: where it
    /// is, what is told of it, what is in it, and where it leads or what it
    /// says.
    fn add(
        &mut self,
        place: &Place,
        parent: Option<usize>,
        role: u32,
        name: String,
        answers: &[Option<Message>],
        address: &str,
    ) {
        let get = |at: usize| answers.get(at).and_then(Option::as_ref);
        let told = told_of(get(1));
        let is_leaf = places_of(get(2)).is_empty();
        let (mut what, kind) = roles::meaning(role, &told, is_leaf);
        // The rows of a table that only sets things beside each other are no
        // more rows than it is a table.
        let is_layout = match what {
            Role::Table => told.is_layout,
            Role::Row | Role::Cell => parent.is_some_and(|parent| self.nodes[parent].is_layout),
            // Only what stands between a table and its rows says nothing of
            // which it is in.
            _ => {
                matches!(told.tag.as_str(), "tbody" | "thead" | "tfoot")
                    && parent.is_some_and(|parent| self.nodes[parent].is_layout)
            }
        };
        if is_layout {
            what = Role::Group;
        }
        let frame = frame_of(get(0));
        let mut piece = Piece {
            role: what,
            kind,
            flow: roles::flow(&told.display, &frame),
            level: told.level,
            frame,
            id: told.id,
            class: told.class,
            ..Piece::default()
        };
        let mut runs = Vec::new();
        match what {
            Role::Text | Role::Marker => piece.value = joined(name),
            Role::Image => {
                piece.label = name;
                piece.address = resolved(&told.source, address);
            }
            Role::Link => {
                piece.address = get(3)
                    .and_then(|answer| answer.read().string().map(str::to_owned))
                    .unwrap_or_default();
                piece.label = name;
            }
            Role::Heading | Role::Button => piece.title = name,
            Role::Group => {
                if kind != Kind::Plain {
                    roles::direction(&told.tag).clone_into(&mut piece.label);
                }
            }
            _ => piece.label = name,
        }
        let has_words = self.manner == Manner::Within || role == number::ENTRY;
        if has_words && !matches!(what, Role::Text | Role::Marker) {
            let at = if what == Role::Link { 4 } else { 3 };
            let words = get(at).and_then(|answer| answer.read().string());
            if let Some(words) = words.filter(|words| !words.is_empty()) {
                if matches!(what, Role::Field | Role::Combo) {
                    words.clone_into(&mut piece.value);
                } else {
                    runs = parted(words);
                    self.unmeasured.push((self.nodes.len(), place.clone()));
                    self.mark(place, words);
                }
            }
        }
        self.nodes.push(Node {
            piece,
            parent,
            is_layout,
            tag: told.tag,
            children: Vec::new(),
            runs,
        });
    }

    /// Finds which of a box's words are bold, leaning or code.
    ///
    /// A program tells of one run at a time, and of where the next begins, so
    /// every box is asked about its first at once, and then those that have
    /// more about their second.
    fn style(&mut self, boxes: &[(usize, Place)]) {
        let mut ahead = Vec::new();
        for (index, place) in boxes {
            for (run, words) in self.nodes[*index].runs.iter().enumerate() {
                if let Run::Words(words) = words {
                    ahead.push((*index, run, words.from, words.to, place));
                }
            }
        }
        let mut found: HashMap<(usize, usize), Vec<(i32, Style)>> = HashMap::new();
        while !ahead.is_empty() {
            let calls: Vec<Call> = ahead
                .iter()
                .map(|(_, _, from, _, place)| {
                    // With what the box itself has: a link in a leaning phrase
                    // says nothing of its own words otherwise.
                    let body = Body::new().int(*from).bool(true);
                    place.ask(TEXT, "GetAttributeRun", body)
                })
                .collect();
            let answers = self.eyes.ask(&calls);
            let mut next = Vec::new();
            for (asked, answer) in ahead.into_iter().zip(&answers) {
                let (index, run, from, to, place) = asked;
                let read = answer.as_ref().and_then(|answer| {
                    let mut reader = answer.read();
                    let style = Style::new(&reader.pairs()?);
                    let style = style.within(self, Some(index));
                    let (_, end) = (reader.int()?, reader.int()?);
                    Some((style, end))
                });
                let (mut style, mut end) = read.unwrap_or((Style::default(), to));
                if end <= from {
                    end = to;
                }
                // Anything a style sheet writes is said to have been put
                // there. Only the first word of an item is its number.
                if style.is_marker {
                    style.is_marker = from == 0 && self.nodes[index].tag == "li";
                    if style.is_marker {
                        end = end.min(self.first_word(index, run));
                    }
                }
                let end = end.min(to);
                found.entry((index, run)).or_default().push((end, style));
                if end < to {
                    next.push((index, run, end, to, place));
                }
            }
            ahead = next;
        }
        for (index, _) in boxes {
            let runs = std::mem::take(&mut self.nodes[*index].runs);
            for (run, words) in runs.into_iter().enumerate() {
                match (words, found.remove(&(*index, run))) {
                    (Run::Words(words), Some(ends)) => {
                        self.nodes[*index].runs.extend(styled(&words, &ends));
                    }
                    (words, _) => self.nodes[*index].runs.push(words),
                }
            }
        }
    }

    /// Where the first word of a box's run ends, with the space after it.
    fn first_word(&self, index: usize, run: usize) -> i32 {
        match &self.nodes[index].runs[run] {
            Run::Words(words) => {
                let space = words.said.find(char::is_whitespace);
                let word = &words.said[..space.unwrap_or(words.said.len())];
                length(word) + i32::from(space.is_some())
            }
            Run::Next => 0,
        }
    }

    /// Finds where each run of the words a box says is drawn, which is how a
    /// line that was ended on purpose is told from one that ran out of room.
    fn measure(&mut self, boxes: &[(usize, Place)]) {
        let mut calls = Vec::new();
        for (index, place) in boxes {
            for run in &self.nodes[*index].runs {
                if let Run::Words(words) = run {
                    let range = Body::new()
                        .int(words.from)
                        .int(words.to)
                        .uint(self.eyes.from);
                    calls.push(place.ask(TEXT, "GetRangeExtents", range));
                }
            }
        }
        let mut answers = self.eyes.ask(&calls).into_iter();
        for (index, _) in boxes {
            for run in &mut self.nodes[*index].runs {
                if let Run::Words(words) = run {
                    words.frame = frame_of(answers.next().flatten().as_ref());
                }
            }
        }
    }

    /// The page, put together from the last thing in it to the first, so that
    /// how deep it goes is no matter.
    fn made(mut self, pane: &Pane) -> Option<Copy> {
        let marks = self.marked();
        for index in (0..self.nodes.len()).rev() {
            let children = std::mem::take(&mut self.nodes[index].children);
            let mut inside = Vec::with_capacity(children.len());
            for child in children {
                let node = &mut self.nodes[child];
                let piece = std::mem::take(&mut node.piece);
                // The parts of a table that only group its rows.
                if matches!(node.tag.as_str(), "tbody" | "thead" | "tfoot") {
                    inside.extend(piece.children);
                } else {
                    inside.push(piece);
                }
            }
            let node = &mut self.nodes[index];
            if node.runs.is_empty() {
                node.piece.children.extend(inside);
                continue;
            }
            let mut inside = inside.into_iter();
            for run in std::mem::take(&mut node.runs) {
                match run {
                    Run::Words(words) => node.piece.children.push(words.piece()),
                    Run::Next => node.piece.children.extend(inside.next()),
                }
            }
            node.piece.children.extend(inside);
        }
        let mut tree = std::mem::take(&mut self.nodes.first_mut()?.piece);
        tree.address.clone_from(&pane.address);
        tree.title.clone_from(&pane.title);
        // Every program here says where a line was ended on purpose.
        tree.flow = Flow::Alone;
        Some(Copy { tree, marks })
    }

    /// The words that were noted, in the order they come in the page. They
    /// were read a part at a time and not in that order.
    fn marked(&mut self) -> Vec<Mark<Place>> {
        let mut order = vec![usize::MAX; self.nodes.len()];
        let mut ahead = vec![0];
        let mut count = 0;
        while let Some(node) = ahead.pop() {
            if let Some(place) = order.get_mut(node) {
                *place = count;
                count += 1;
                ahead.extend(self.nodes[node].children.iter().rev());
            }
        }
        let mut marks = std::mem::take(&mut self.marks);
        marks.sort_by_key(|(node, ..)| order[*node]);
        marks
            .into_iter()
            .map(|(node, place, words)| Mark {
                words,
                frame: self.nodes[node].piece.frame,
                place,
            })
            .collect()
    }
}

/// What the bus is asked to pass on of an event.
fn rule((kind, name, detail): &(&str, &str, &str)) -> String {
    let detail = if detail.is_empty() {
        String::new()
    } else {
        format!(",arg0='{detail}'")
    };
    format!("type='signal',interface='org.a11y.atspi.Event.{kind}',member='{name}'{detail}")
}

/// An event as the registry spells it: `ChildrenChanged` is
/// `children-changed`.
fn spelt((kind, name, detail): &(&str, &str, &str)) -> String {
    let words = |text: &str| {
        let mut out = String::new();
        for (at, letter) in text.char_indices() {
            if at > 0 && letter.is_uppercase() {
                out.push('-');
            }
            out.extend(letter.to_lowercase());
        }
        out
    };
    format!("{}:{}:{detail}", words(kind), words(name))
}

/// The words of a box taken apart at the marks that stand for the things in
/// it.
fn parted(words: &str) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut from = 0;
    for (index, part) in words.split('\u{fffc}').enumerate() {
        if index > 0 {
            runs.push(Run::Next);
            from += 1;
        }
        let to = from + length(part);
        if !part.is_empty() {
            runs.push(Run::Words(Words {
                said: part.to_owned(),
                from,
                to,
                ..Words::default()
            }));
        }
        from = to;
    }
    runs
}

/// A run taken apart where the way it is set changes. `ends` says where each
/// part ends and how it is set.
fn styled(run: &Words, ends: &[(i32, Style)]) -> Vec<Run> {
    let mut rest = run.said.as_str();
    let mut from = run.from;
    let mut runs = Vec::new();
    for (end, style) in ends {
        let letters = usize::try_from(end - from).unwrap_or(0);
        let at = rest
            .char_indices()
            .nth(letters)
            .map_or(rest.len(), |(at, _)| at);
        let (words, after) = rest.split_at(at);
        if !words.is_empty() {
            runs.push(Run::Words(Words {
                said: words.to_owned(),
                from,
                to: *end,
                set: *style,
                ..Words::default()
            }));
        }
        rest = after;
        from = *end;
    }
    runs
}

/// Letters as a program counts them.
fn length(words: &str) -> i32 {
    i32::try_from(words.chars().count()).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_things_in_a_box_go_where_its_words_leave_room_for_them() {
        let runs = parted("It eats \u{fffc} a day.\u{fffc}");
        let said: Vec<(&str, i32, i32)> = runs
            .iter()
            .map(|run| match run {
                Run::Words(run) => (run.said.as_str(), run.from, run.to),
                Run::Next => ("|", 0, 0),
            })
            .collect();
        assert_eq!(
            said,
            [
                ("It eats ", 0, 8),
                ("|", 0, 0),
                (" a day.", 9, 16),
                ("|", 0, 0)
            ]
        );
    }
}
