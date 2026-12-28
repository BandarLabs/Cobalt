//! Which page is up, which one is waiting, and whether to change.
//!
//! Kept apart from drawing because it is where all the ways to annoy somebody
//! are: swapping a page out from under them, jumping to a place they left,
//! sending a page that is already here across the network again.

use kobo_mirror_format::{Header, Kind, Section};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A page as it came, kept so that going back to a tab waits for nothing to
/// cross the network.
struct Kept {
    header: Header,
    body: Rc<[u8]>,
}

/// The most pages kept, and the most bytes of them together. A page with its
/// pictures is a few hundred kilobytes, and the reader has little memory.
const MOST_KEPT: usize = 8;
const MOST_KEPT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub struct Follow {
    sequence: u64,
    shown: Option<Header>,
    /// A page that arrived and has not been put up, with its bytes.
    next: Option<(Header, Rc<[u8]>)>,
    /// Pages that came lately, the newest last.
    kept: VecDeque<Kept>,
    /// Somewhere in the page that is up to turn to.
    place: Option<String>,
    holding: bool,
}

impl Follow {
    pub fn reached(&mut self, sequence: u64) {
        self.sequence = sequence;
    }

    /// The count to ask with.
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// The pages held here, shown or not, by id. None of them is sent again.
    pub fn held(&self) -> String {
        let ids: Vec<&str> = self
            .kept
            .iter()
            .map(|kept| kept.header.id.as_str())
            .collect();
        ids.join(",")
    }

    /// The newest page that came, whether or not it is up.
    pub fn newest(&self) -> &str {
        let next = self.next.as_ref().map(|(header, _)| header);
        next.or(self.shown.as_ref())
            .map_or("", |header| header.id.as_str())
    }

    pub fn offer(&mut self, header: Header, body: &[u8]) {
        self.place = None;
        let body: Rc<[u8]> = body.into();
        // The same page with its pictures takes the place of it without.
        self.kept.retain(|kept| kept.header.key != header.key);
        self.kept.push_back(Kept {
            header: header.clone(),
            body: Rc::clone(&body),
        });
        let bytes = |kept: &VecDeque<Kept>| kept.iter().map(|kept| kept.body.len()).sum::<usize>();
        while self.kept.len() > 1
            && (self.kept.len() > MOST_KEPT || bytes(&self.kept) > MOST_KEPT_BYTES)
        {
            self.kept.pop_front();
        }
        self.next = Some((header, body));
    }

    /// The computer is showing a page that is held here: the one that is up,
    /// at another place in it perhaps, or one that was up before.
    pub fn moved(&mut self, header: Header) {
        if let Some((next, _)) = self.next.as_mut().filter(|(next, _)| next.id == header.id) {
            *next = header;
            return;
        }
        if self.id() != header.id {
            let held = self.kept.iter().find(|kept| kept.header.id == header.id);
            if let Some(body) = held.map(|kept| Rc::clone(&kept.body)) {
                self.place = None;
                self.next = Some((header, body));
            } else {
                // It is not here after all. Asked for from the start, the
                // page comes whole.
                self.sequence = 0;
            }
            return;
        }
        // Back at the page that is up, before the one after it was put up.
        self.next = None;
        let Some(shown) = &mut self.shown else {
            return;
        };
        if header.kind == Kind::Book && !header.place.is_empty() && shown.place != header.place {
            self.place = Some(header.place.clone());
        }
        *shown = header;
    }

    /// A page that was up before, if it is still held here.
    pub fn recall(&self, key: &str) -> Option<(Header, Rc<[u8]>)> {
        let kept = self.kept.iter().find(|kept| kept.header.key == key)?;
        Some((kept.header.clone(), Rc::clone(&kept.body)))
    }

    /// The page to put up now, unless one is being held.
    pub fn take(&mut self) -> Option<(Header, Rc<[u8]>)> {
        if self.holding {
            return None;
        }
        self.next.take()
    }

    /// Whether what is waiting is something else than the page that is up,
    /// and not that page with its pictures in it or a line added.
    pub fn is_elsewhere(&self) -> bool {
        let next = self.next.as_ref().map(|(header, _)| header.key.as_str());
        !self.holding && next.is_some_and(|key| key != self.key())
    }

    pub fn take_place(&mut self) -> Option<String> {
        if self.holding {
            return None;
        }
        self.place.take()
    }

    pub fn showing(&mut self, header: Header) {
        self.place = None;
        self.shown = Some(header);
    }

    /// The computer is showing nothing. Forgets what was waiting, so letting
    /// go of a held page does not bring up something closed since.
    pub fn emptied(&mut self) {
        self.next = None;
        self.place = None;
    }

    pub const fn holding(&self) -> bool {
        self.holding
    }

    /// Letting go drops a place noted while the page was held: the owner has
    /// been reading here, and that is where they are.
    pub fn toggle_hold(&mut self) {
        self.holding = !self.holding;
        self.place = None;
    }

    pub fn id(&self) -> &str {
        self.shown.as_ref().map_or("", |header| header.id.as_str())
    }

    pub fn key(&self) -> &str {
        self.shown.as_ref().map_or("", |header| header.key.as_str())
    }

    pub fn kind(&self) -> Option<Kind> {
        self.shown.as_ref().map(|header| header.kind)
    }

    pub fn title(&self) -> String {
        self.shown
            .as_ref()
            .map(|header| header.title.trim())
            .filter(|title| !title.is_empty())
            .unwrap_or("Mirror")
            .to_owned()
    }

    pub fn sections(&self) -> &[Section] {
        self.shown
            .as_ref()
            .map_or(&[], |header| header.sections.as_slice())
    }
}

/// The way back from pages that links led to.
///
/// Only links pressed here leave a way back. A page the owner went to on the
/// computer is not somewhere this app took them, and Back from it leaves the
/// app, as it always does.
#[derive(Default)]
pub struct Trail {
    /// The page that is up, by key. It is still up after the computer has
    /// been away and come back, and sends it again.
    here: String,
    /// The pages links were pressed in, the last of them last, by key.
    from: Vec<String>,
    /// When a link was pressed whose page has not come yet.
    pressed: Option<Instant>,
    /// The page Back was pressed in, and when.
    left: Option<(String, Instant)>,
}

/// How long the computer is given to open a link before a page that comes is
/// taken to be somewhere the owner went by themselves.
const OPENING: Duration = Duration::from_secs(45);

/// How long the page Back was pressed in is not shown again. The computer
/// takes a moment to leave it, and may have more of it on the way.
const LEAVING: Duration = Duration::from_secs(10);

impl Trail {
    pub fn is_empty(&self) -> bool {
        self.from.is_empty()
    }

    /// A link was pressed in the page that is up.
    pub fn follow(&mut self) {
        self.from.push(self.here.clone());
        self.pressed = Some(Instant::now());
        self.left = None;
    }

    /// The link that was pressed last was not opened after all.
    pub fn stay(&mut self) {
        if self.pressed.take().is_some() {
            self.from.pop();
        }
    }

    /// The page to go back to from the one that is up.
    pub fn back(&mut self) -> Option<String> {
        self.pressed = None;
        let key = loop {
            let key = self.from.pop()?;
            if key != self.here {
                break key;
            }
        };
        let left = std::mem::replace(&mut self.here, key.clone());
        self.left = Some((left, Instant::now()));
        Some(key)
    }

    /// Whether what came is the page that was just left, sent before the
    /// computer had gone back from it.
    pub fn is_left(&mut self, key: &str) -> bool {
        let left = self
            .left
            .take_if(|(left, at)| left != key || at.elapsed() > LEAVING);
        left.is_none() && self.left.is_some()
    }

    /// A page is being put up, which may be the one that is up already.
    pub fn arrived(&mut self, header: &Header) {
        if self.here == header.key {
            return;
        }
        self.here.clone_from(&header.key);
        if self.pressed.is_some_and(|at| at.elapsed() < OPENING) {
            // The desktop may be seen on the way, while the page loads.
            if header.kind == Kind::Book {
                self.pressed = None;
            }
        } else {
            let at = self.from.iter().rposition(|key| *key == header.key);
            self.from.truncate(at.unwrap_or_default());
            self.pressed = None;
        }
    }
}

/// A place in a page, said two ways.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    /// The id of the page the numbers are for.
    pub id: String,
    pub block: u32,
    pub within: u32,
    /// What is written there, for when the page has come again with other
    /// numbers: with its pictures in it, or with a paragraph added.
    pub words: String,
}

/// Where the reader was in the pages seen lately.
///
/// Going back to a tab goes back to the place in it. Only a few are kept: an
/// afternoon's tabs, not a library, and nothing is written down.
#[derive(Default)]
pub struct Places {
    places: VecDeque<(String, Place)>,
}

const MOST_PLACES: usize = 32;

impl Places {
    /// Keeps `place` as the place in `key`, or forgets it when the reader was
    /// at the start.
    pub fn keep(&mut self, key: &str, place: Option<Place>) {
        self.places.retain(|(held, _)| held != key);
        if let Some(place) = place {
            self.places.push_back((key.to_owned(), place));
            if self.places.len() > MOST_PLACES {
                self.places.pop_front();
            }
        }
    }

    pub fn of(&self, key: &str) -> Option<&Place> {
        self.places
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, place)| place)
    }
}
