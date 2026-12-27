//! Reading a pack on the reader: the whole of Reference but for its samples
//! and what it says about sending.
//!
//! Libraries and manuals stand on one shelf and are read with the same
//! screens. A library is entered by looking a title up, a manual by its
//! contents, and which of the two a pack is entered by follows from whether it
//! has contents. What else differs is the few words in `kind.rs`, and that a
//! page of a manual keeps the reader awake.
//!
//! A pack is up to two hundred megabytes and stays where the computer put
//! it. Opening one reads its header, its facts, its contents and the index
//! over its titles. Everything after that is read when it is asked for, one
//! part at a time, and dropped again when the next is.

mod article;
mod awake;
mod files;
mod kind;
mod library;
mod saved;
mod screens;
mod step;

#[cfg(any(test, feature = "bench"))]
pub mod bench;

use crate::pack::{Article as Record, Kind, Title};
use article::Target;
use awake::Awake;
use files::{Files, Source, Want};
use kobo_bookview::{BookView, Step as Woke};
use kobo_inbox::{MANIFEST, MAX_MANIFEST};
use kobo_read::{Chrome, Memory, Outcome};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, Context, DeviceRequest, DeviceResult, KoboApp, ShelfDownload,
    ShelfProgress, StoreResult, TaskId, TaskOutcome, TextHit, TextSweep,
};
use library::{Library, Shelved};
use saved::{Here, Place, Stop, HERE, PLACES};

/// What the application says about sending, and what it comes with.
///
/// It has to declare `keep-awake`, which an open page of a manual asks for.
#[derive(Clone, Copy, Debug)]
pub struct Words {
    /// The name it is installed and sent to under.
    pub id: &'static str,
    pub name: &'static str,
    /// What can be sent, at length, while nothing has been.
    pub ways: &'static [Way],
    /// The same in one, over the files once there are some.
    pub another: Way,
    /// Small packs to read before anything has been sent.
    pub samples: &'static [Sample],
}

/// One thing that can be sent, and the command that sends it.
#[derive(Clone, Copy, Debug)]
pub struct Way {
    pub words: &'static str,
    pub command: &'static str,
}

/// A pack that comes with the application.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub bytes: &'static [u8],
    /// What the pack calls itself.
    pub title: &'static str,
    pub kind: Kind,
    /// One line that says what it is.
    pub line: &'static str,
}

/// Which list a pack opens on.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Tab {
    /// The contents of a manual, or the way into a library.
    #[default]
    Start,
    Letters,
    Recent,
}

impl Tab {
    const ALL: [Self; 3] = [Self::Start, Self::Letters, Self::Recent];

    const fn name(self) -> &'static str {
        match self {
            Self::Start => "tab-start",
            Self::Letters => "tab-letters",
            Self::Recent => "tab-recent",
        }
    }

    fn number(self) -> u8 {
        Self::ALL
            .iter()
            .position(|tab| *tab == self)
            .and_then(|at| u8::try_from(at).ok())
            .unwrap_or(0)
    }
}

/// Titles in their order, from one letter or for one search.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Run {
    /// The letter, or what was looked for.
    pub heading: String,
    /// The folded beginning every title shown has, when it was a search.
    pub key: Option<String>,
    /// The place of the first title on each page so far. The last is the page
    /// showing.
    pub starts: Vec<u32>,
}

/// Titles with a word that begins as asked, from the whole of a pack.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Wide {
    pub asked: String,
    pub key: String,
    /// The next block of titles to look through.
    pub block: usize,
    pub found: Vec<Title>,
    pub page: usize,
    pub done: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum View {
    /// The files there are to open.
    Packs {
        page: usize,
    },
    Home {
        tab: Tab,
        /// The part of the contents that is open.
        branch: Option<usize>,
        page: usize,
    },
    Run(Run),
    Wide(Wide),
    About,
    Remove,
    Article,
}

/// Why an article is being opened, which decides what Back does after it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum How {
    /// From a list. Back returns to the list.
    Listed,
    /// By a link. Back returns to the article the link is in.
    Linked,
    /// By turning past its neighbour. Back goes where it went before.
    Turned,
    /// Back along the links.
    Returned,
    /// As it was when the application was left.
    Resumed,
}

/// An article on its way.
#[derive(Clone, Debug)]
pub(crate) struct Going {
    pub target: Target,
    pub memory: Option<Memory>,
    /// The title it must have. A library that was sent again has the same
    /// articles under other numbers.
    pub title: Option<String>,
    pub how: How,
    pub record: Option<Record>,
    /// The parts of one article gone through to get here, first one first.
    pub earlier: Vec<u32>,
}

/// A search on its way to a title.
#[derive(Clone, Debug)]
pub(crate) enum Finding {
    /// To show what begins with it.
    Show { asked: String },
    /// To open the article of exactly this title.
    Open { title: String, going: Going },
}

/// The article on the screen.
pub(crate) struct Reading {
    pub view: BookView,
    pub number: u32,
    pub title: String,
    pub links: Vec<(ActionId, Target)>,
    /// Where its text is, and the part of it that follows.
    pub record: Record,
    pub earlier: Vec<u32>,
    /// Pictures still to come off the shelf, and how many have since the page
    /// was last measured.
    pub pictures: usize,
    pub unmeasured: usize,
}

/// Looking at what is on the shelf.
#[derive(Debug, Default)]
struct Looking {
    list: Option<ShelfDownload>,
    sent: Option<Vec<kobo_inbox::Sent>>,
    files: Option<Vec<(String, u32)>>,
    /// How many there were, when it was the owner who asked.
    asked: Option<usize>,
}

pub struct App {
    words: &'static Words,
    files: Files,
    looking: Looking,
    /// What there is to open, once it is known.
    packs: Option<Vec<Shelved>>,
    /// What was saved last time, until it is acted on.
    saved: Option<Here>,
    places: Option<Vec<Place>>,
    here: Here,
    started: bool,
    opening: Option<step::Opening>,
    library: Option<Library>,
    going: Option<Going>,
    finding: Option<Finding>,
    reading: Option<Reading>,
    /// The articles that led here by links, oldest first.
    trail: Vec<Stop>,
    view: View,
    /// The screens under this one, for Back.
    under: Vec<View>,
    typing: TextEntry,
    notice: Option<String>,
    unsaved: bool,
    awake: Awake,
}

impl App {
    #[must_use]
    pub fn new(words: &'static Words) -> Self {
        Self {
            words,
            files: Files::default(),
            looking: Looking::default(),
            packs: None,
            saved: None,
            places: None,
            here: Here::decode(b""),
            started: false,
            opening: None,
            library: None,
            going: None,
            finding: None,
            reading: None,
            trail: Vec::new(),
            view: View::Packs { page: 0 },
            under: Vec::new(),
            typing: TextEntry::new(),
            notice: None,
            unsaved: false,
            awake: Awake::default(),
        }
    }

    /// Looks at the shelf again, unless that is already happening.
    fn look(&mut self, context: &mut Context) {
        if self.looking.list.is_some() {
            return;
        }
        let mut list = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
        list.start(context);
        context.shelf().list();
        self.looking = Looking {
            list: Some(list),
            sent: None,
            files: None,
            asked: None,
        };
    }

    /// Takes a piece of the list a computer wrote.
    fn listed(&mut self, context: &mut Context, result: &StoreResult) {
        let Some(list) = &mut self.looking.list else {
            return;
        };
        if self.looking.sent.is_some() {
            return;
        }
        self.looking.sent = match list.advance(context, result) {
            ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => return,
            ShelfProgress::Done => match kobo_inbox::decode(list.bytes()) {
                Ok(sent) => Some(sent),
                Err(message) => {
                    self.notice = Some(message);
                    Some(Vec::new())
                }
            },
            // There is no list until something has been sent.
            ShelfProgress::Failed(_) => Some(Vec::new()),
        };
        self.looked(context);
    }

    /// Works out what there is to open, once both the list and the names of
    /// the files that are really there have come.
    fn looked(&mut self, context: &mut Context) {
        if let (Some(sent), Some(files)) = (&self.looking.sent, &self.looking.files) {
            let packs = library::shelved(sent, files);
            if self
                .looking
                .asked
                .is_some_and(|before| packs.len() <= before)
                && self.notice.is_none()
            {
                self.notice = Some("There are no new files on the reader.".to_owned());
            }
            self.packs = Some(packs);
            self.looking = Looking::default();
            self.settle(context);
        }
    }

    /// Goes back to where the owner was, once everything that says where that
    /// is has arrived, and keeps up with a library that was sent again.
    fn settle(&mut self, context: &mut Context) {
        let Some(packs) = &self.packs else { return };
        if self.started {
            let gone = match self.library.as_ref().map(|library| &library.source) {
                Some(Source::Shelf(name, _)) => {
                    !packs.iter().any(|pack| pack.source.name() == name)
                }
                _ => false,
            };
            if gone {
                self.leave_place(context);
                let here = self.where_now();
                self.reopen(context, here);
            } else if matches!(self.view, View::Packs { .. }) {
                self.show(context);
            }
            return;
        }
        if self.places.is_none() {
            return;
        }
        let Some(here) = self.saved.take() else {
            return;
        };
        self.started = true;
        self.here = Here {
            reading: None,
            trail: Vec::new(),
            ..here.clone()
        };
        self.reopen(context, here);
    }

    /// Opens the pack `here` names, or the one that took its place.
    fn reopen(&mut self, context: &mut Context, here: Here) {
        let source = here.file.as_ref().and_then(|file| {
            if file.is_empty() {
                let samples = self.words.samples;
                return samples
                    .iter()
                    .find(|sample| sample.kind.kept_as(sample.title) == here.library)
                    .or(samples.first())
                    .map(|sample| Source::Built(sample.bytes));
            }
            let packs = self.packs.as_deref().unwrap_or_default();
            packs
                .iter()
                .find(|pack| pack.source.name() == file)
                .or_else(|| packs.iter().find(|pack| pack.kept_as() == here.library))
                .map(|pack| pack.source.clone())
        });
        match source {
            Some(source) => self.open(context, source, Some(here)),
            None => self.close(context),
        }
    }

    /// Everything the small record says, as it is now.
    fn where_now(&self) -> Here {
        Here {
            file: self
                .library
                .as_ref()
                .map(|library| library.source.name().to_owned()),
            library: self
                .library
                .as_ref()
                .map_or_else(String::new, Library::kept_as),
            tab: self.tab().number(),
            reading: self.stop(),
            trail: self.trail.clone(),
            ..self.here.clone()
        }
    }

    /// What the open pack is, which decides the words on its screens.
    fn kind(&self) -> Kind {
        self.library.as_ref().map(Library::kind).unwrap_or_default()
    }

    fn tab(&self) -> Tab {
        std::iter::once(&self.view)
            .chain(self.under.iter().rev())
            .find_map(|view| match view {
                View::Home { tab, .. } => Some(*tab),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The article on the screen and the place in it.
    fn stop(&self) -> Option<Stop> {
        let reading = self.reading.as_ref()?;
        let mut memory = reading.view.memory()?.clone();
        // One light for the whole room. A level kept with an article would
        // put the lamp back to what it was the last time it was read.
        memory.light = None;
        Some(Stop {
            article: reading.number,
            title: reading.title.clone(),
            memory,
        })
    }

    fn save_here(&mut self, context: &mut Context) {
        if self.started {
            let here = self.where_now();
            context.store().save(HERE, here.encode());
        }
    }

    /// Remembers the place in the article that is being left.
    fn leave_place(&mut self, context: &mut Context) {
        let (Some(stop), Some(library)) = (self.stop(), &self.library) else {
            return;
        };
        let places = self.places.get_or_insert_with(Vec::new);
        saved::remember(places, &library.kept_as(), stop);
        context.store().save(PLACES, saved::encode_places(places));
    }

    /// Puts a screen over this one, or this article in the place of the last.
    fn enter(&mut self, view: View) {
        let last = std::mem::replace(&mut self.view, view);
        if last != View::Article {
            self.under.push(last);
        }
    }

    fn close_article(&mut self, context: &mut Context) {
        if let Some(mut reading) = self.reading.take() {
            reading.view.close(context);
        }
    }

    /// Goes back one screen. The first screen is left to the runtime, which
    /// leaves the application.
    fn back(&mut self, context: &mut Context) {
        // Whatever was on its way was for the screen being left.
        self.files.forget();
        self.going = None;
        self.finding = None;
        match self.view.clone() {
            View::Article => {
                if let Some(stop) = self.trail.pop() {
                    self.go(
                        context,
                        Going {
                            target: Target {
                                article: stop.article,
                                fragment: String::new(),
                            },
                            memory: Some(stop.memory),
                            title: Some(stop.title),
                            how: How::Returned,
                            record: None,
                            earlier: Vec::new(),
                        },
                    );
                    return;
                }
                self.leave_place(context);
                self.close_article(context);
                self.view = self.under.pop().unwrap_or_else(screens::home);
            }
            View::Home {
                tab,
                branch: Some(at),
                ..
            } => {
                let branch = self.library.as_ref().and_then(|library| library.parent(at));
                // The entry just left is on the page the list goes back to.
                self.view = View::Home {
                    tab,
                    branch,
                    page: self.page_of(context, branch, at),
                };
            }
            View::Home { .. } => {
                self.close(context);
                return;
            }
            View::Packs { .. } => return,
            View::Remove => self.view = View::About,
            View::Run(_) | View::Wide(_) | View::About => {
                self.view = self.under.pop().unwrap_or_else(screens::home);
            }
        }
        self.save_here(context);
        self.show(context);
    }

    /// Lets go of the pack and shows the files there are.
    fn close(&mut self, context: &mut Context) {
        self.leave_place(context);
        self.close_article(context);
        self.files.turn_to(None);
        self.library = None;
        self.opening = None;
        self.going = None;
        self.finding = None;
        self.trail.clear();
        self.under.clear();
        self.view = View::Packs { page: 0 };
        self.save_here(context);
        self.show(context);
    }

    /// Removes the open pack from the reader, with the places kept in it.
    fn remove(&mut self, context: &mut Context) {
        let Some(library) = &self.library else { return };
        let kept_as = library.kept_as();
        if let Source::Shelf(name, _) = &library.source {
            context.shelf().remove(name.as_str());
            let name = name.clone();
            if let Some(packs) = &mut self.packs {
                packs.retain(|pack| pack.source.name() != name);
            }
        }
        self.close(context);
        if let Some(places) = &mut self.places {
            places.retain(|place| place.library != kept_as);
            context.store().save(PLACES, saved::encode_places(places));
        }
    }

    /// Turns a page of whatever is showing.
    fn turn(&mut self, context: &mut Context, forward: bool) {
        if self.typing.is_open() {
            return;
        }
        if self.view == View::Article {
            self.stay_awake(context);
            self.turn_article(context, forward);
            return;
        }
        let pages = self.pages(context);
        match &mut self.view {
            View::Packs { page } | View::Home { page, .. } | View::Wide(Wide { page, .. }) => {
                let to = if forward {
                    (*page + 1).min(pages.saturating_sub(1))
                } else {
                    page.saturating_sub(1)
                };
                if to == *page {
                    return;
                }
                *page = to;
            }
            View::Run(_) => {
                if !self.turn_run(context, forward) {
                    return;
                }
            }
            View::About | View::Remove | View::Article => return,
        }
        self.show(context);
    }

    fn turn_article(&mut self, context: &mut Context, forward: bool) {
        let Some(reading) = &self.reading else { return };
        let at_edge = reading.view.reader().is_some_and(|reader| {
            reader.chrome() == Chrome::Hidden
                && !reader.layout_pending()
                && !(if forward {
                    reader.can_go_forward()
                } else {
                    reader.can_go_back()
                })
        });
        if at_edge && self.going.is_none() {
            if let Some(going) = self.neighbour(forward) {
                self.go(context, going);
                return;
            }
        }
        let action = if forward {
            kobo_read::action::FORWARD
        } else {
            kobo_read::action::BACK
        };
        self.act(context, action_id(action));
    }

    /// The next part of a long article, or the next page of a manual.
    fn neighbour(&self, forward: bool) -> Option<Going> {
        let reading = self.reading.as_ref()?;
        let library = self.library.as_ref()?;
        let first = reading.earlier.first().copied().unwrap_or(reading.number);
        let mut earlier = reading.earlier.clone();
        let article = if forward && reading.record.next != 0 {
            earlier.push(reading.number);
            reading.record.next
        } else if let (false, Some(before)) = (forward, earlier.pop()) {
            before
        } else {
            earlier.clear();
            library.beside(first, forward)?
        };
        // Turning back arrives at the end of the page before, as in a book.
        let memory = (!forward).then(|| Memory {
            at: u32::MAX,
            ..Memory::default()
        });
        Some(Going {
            target: Target {
                article,
                fragment: String::new(),
            },
            memory,
            title: None,
            how: How::Turned,
            record: None,
            earlier,
        })
    }

    /// Hands a tap to the article.
    fn act(&mut self, context: &mut Context, action: ActionId) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        if let Some(outcome) = reading.view.act(context, action) {
            self.after(context, outcome);
            return;
        }
        if action == ActionId::BACK {
            self.back(context);
            return;
        }
        let target = reading
            .links
            .iter()
            .find(|(known, _)| *known == action)
            .map(|(_, target)| target.clone());
        if let Some(target) = target {
            self.go(context, Going::to(target, How::Linked));
        }
    }

    /// Does what the book reader asks for after a tap.
    fn after(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Close => {
                self.back(context);
                return;
            }
            Outcome::Light(level) => context.device().set_frontlight(level),
            Outcome::Save => self.save_here(context),
            Outcome::Elsewhere | Outcome::Repaint => {}
        }
        self.keep_look(context);
        self.show(context);
    }

    /// Gives every article the type size, the bar and the line ends chosen in
    /// this one.
    fn keep_look(&mut self, context: &mut Context) {
        let Some(reading) = &self.reading else { return };
        let Some(memory) = reading.view.memory() else {
            return;
        };
        let look = (memory.scale, memory.full_page, reading.view.line_ends());
        if look == (self.here.scale, self.here.full_page, self.here.ends) {
            return;
        }
        (self.here.scale, self.here.full_page, self.here.ends) = look;
        self.save_here(context);
    }

    fn look_up(&mut self, context: &mut Context, query: &str) {
        let asked = crate::pack::one_line(query);
        if asked.is_empty() {
            self.show(context);
            return;
        }
        self.find(context, Finding::Show { asked });
    }
}

impl Going {
    fn to(target: Target, how: How) -> Self {
        Self {
            target,
            memory: None,
            title: None,
            how,
            record: None,
            earlier: Vec::new(),
        }
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(HERE);
        context.store().load(PLACES);
        self.look(context);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.look(context);
        self.stay_awake(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.look(context);
        // The hold ran out while the reader slept.
        self.awake_again(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.leave_place(context);
        self.save_here(context);
        self.let_sleep(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let value = match result {
            StoreResult::Loaded { value, .. } => value.unwrap_or_default(),
            _ => Vec::new(),
        };
        if key == HERE && !self.started {
            self.saved = Some(Here::decode(&value));
        } else if key == PLACES && self.places.is_none() {
            self.places = Some(saved::decode_places(&value));
        } else {
            return;
        }
        self.settle(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(reading) = &mut self.reading {
            if reading.view.saved(context, key, &result) {
                self.show(context);
                return;
            }
        }
        if key != HERE && key != PLACES {
            return;
        }
        let unsaved = matches!(result, StoreResult::Denied(_));
        if unsaved != self.unsaved {
            self.unsaved = unsaved;
            // Said on the lists. An article is not covered up for it.
            if self.view != View::Article {
                self.show(context);
            }
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if name == MANIFEST {
            self.listed(context, &result);
            return;
        }
        if let Some(reading) = &mut self.reading {
            if reading.view.shelved(context, name, &result) {
                self.show(context);
                return;
            }
        }
        match self.files.answer(context, name, &result) {
            files::Took::Nothing => {}
            files::Took::Done(want, bytes) => self.got(context, want, &bytes),
            files::Took::Failed(want, _) => self.got(context, want, &[]),
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        // The names of the files on the shelf are the only thing asked for
        // whose answer comes here.
        if self.looking.list.is_some() {
            self.looking.files = Some(match result {
                StoreResult::Shelf(files) => files,
                _ => Vec::new(),
            });
            self.looked(context);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        self.turn(context, forward);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.held_on(context, task) {
            return;
        }
        if let Some(reading) = &mut self.reading {
            if reading.view.woke(context, task, &outcome) == Woke::Repaint {
                self.show(context);
            }
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if matches!(request, DeviceRequest::KeepAwake { .. }) {
            self.answered_awake(context, &result);
            return;
        }
        let Some(reading) = &mut self.reading else {
            return;
        };
        let changed = match &result {
            DeviceResult::Frontlight { percent } => reading.view.took_light(*percent),
            _ => reading.view.took_definition(&request, &result),
        };
        if changed {
            self.show(context);
        }
    }

    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) {
        let held = self
            .reading
            .as_mut()
            .filter(|_| self.view == View::Article)
            .and_then(|reading| reading.view.hold(context, action, hit));
        match held {
            Some(outcome) => self.after(context, outcome),
            None => self.on_action(context, action),
        }
    }

    fn on_text_sweep(&mut self, context: &mut Context, action: ActionId, sweep: TextSweep) {
        let swept = self
            .reading
            .as_mut()
            .and_then(|reading| reading.view.sweep(context, action, sweep));
        if let Some(outcome) = swept {
            self.after(context, outcome);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.typing.is_open() {
            match self.typing.handle(action) {
                Some(Typing::Submitted(query)) => self.look_up(context, &query),
                Some(_) => self.show(context),
                None if action == ActionId::BACK => {
                    self.typing.close();
                    self.show(context);
                }
                None => {}
            }
            return;
        }
        if self.view == View::Article {
            self.stay_awake(context);
            if action == action_id(kobo_read::action::FORWARD) {
                self.turn_article(context, true);
            } else if action == action_id(kobo_read::action::BACK) {
                self.turn_article(context, false);
            } else {
                self.act(context, action);
            }
            return;
        }
        // What was said stays up while the pages of the same list are turned.
        if action == action_id("later") {
            self.turn(context, true);
            return;
        }
        if action == action_id("earlier") {
            self.turn(context, false);
            return;
        }
        self.notice = None;
        if action == ActionId::BACK {
            self.back(context);
        } else {
            self.choose(context, action);
        }
    }
}

/// The key a pack's sample or file is told apart by in a row's name.
fn row(kind: &str, at: impl std::fmt::Display) -> String {
    format!("{kind}-{at}")
}

/// Which of `rows` was tapped.
fn tapped(kind: &str, rows: impl IntoIterator<Item = usize>, action: ActionId) -> Option<usize> {
    rows.into_iter()
        .find(|at| action == action_id(&row(kind, at)))
}

/// Whether a part that is wanted for a screen, rather than for a picture on
/// one, could not be read.
const fn is_needed(want: Want) -> bool {
    !matches!(want, Want::PictureRecord(_) | Want::Picture(_))
}
