//! The Store as drawn pages: what is new, then the apps by kind, an app's own
//! page, what is on the reader, what has an update, and search.
//!
//! Every app is shown by a part of its own screen, so that a crossword looks
//! like a crossword before anybody has read a word. The pages are drawn as
//! the Library and Audio are, on a reader held upright at an ordinary text
//! size. Any other has the laid out catalog in `main`, which grows with the
//! type.
//!
//! An install runs under the page that is up. Its row says how far it is and
//! can stop it, and the rest of the Store goes on working meanwhile.

use super::facts;
use super::{
    action_id, app_action, app_failure, denied, has_compatible_update, install_action,
    is_system_app, open_action, remove_action, Filter, Notice, Store, View, APP_LINK,
    CANCEL_REMOVE, CONFIRM_REMOVE, NEXT, PREVIOUS, REFRESH, UPDATE_ALL, UPDATE_COBALT,
};
use kobo_bundles::groups::{self, group_of, GROUPS, TOOLS};
use kobo_bundles::may;
use kobo_sdk::keyboard::Typing;
use kobo_sdk::places::BROWSER;
use kobo_sdk::{
    Accent, ActionId, AppInfo, Art, Context, DeviceRequest, DeviceResult, Drawing, Glyph, Inks,
    Letters, Part, PictureHandle, PictureLink, Place, Room, Screen, ScreenBuilder, StoreResult,
    TaskId, TaskOutcome, TilePicture,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// What an app has in place of its button on a reader it is of no use on, in
/// a list and on its own page, and why.
pub const UNSUPPORTED: &str = "Not supported";
pub const NOT_HERE: &str = "Not supported on this Kobo";
pub const WITHOUT_SOUND: &str = "Cobalt can\u{2019}t play sound on this Kobo.";

/// The apps nobody has yet, newest first, as a page of their own.
pub const NEWEST: &str = "new";
const EXPLORE: &str = "store-explore";
const FIELD: &str = "store-search";
const CLEAR: &str = "store-clear";
const CHOOSE: &str = "store-choose";
const GET_CHOSEN: &str = "store-get-chosen";
const STOP_ALL: &str = "store-stop-all";
const LEAVE: &str = "store-leave";
/// What the Store has seen of the catalog, from one opening to the next.
pub const SEEN: &str = "seen";

const HANDLE: PictureHandle = PictureHandle(90);
const EDGE: i32 = 48;
const HEAD: i32 = 112;
const TABS: i32 = 68;
const SECTION: i32 = 80;
/// A square of the three across the top, what is under it, and the air
/// between two of them.
const CELL: i32 = 268;
const UNDER: i32 = 208;
const BETWEEN: i32 = 32;
/// The picture of a row of a list, and of one that has the page to itself.
const SMALL: i32 = 108;
const LARGE: i32 = 176;
/// The picture of an app on its own page, and one of its screens.
/// The top of an app's page: its mark, its name and what there is to do.
const MASTHEAD: i32 = 144;
const SCREEN: (i32, i32) = (310, 419);
/// Between two screens, and between the last one and what is beside it.
const GUTTER: i32 = 23;
/// What an app says of itself, and how far apart its lines are.
const SAID: (i32, i32) = (33, 46);
/// What there is to know of it, smaller, and how far apart those are.
const KNOWN: (i32, i32) = (28, 40);
const LINE: i32 = 64;
const FOOT: i32 = 84;
/// The buttons that turn the page, under a list that has more than one.
const PAGER: i32 = Drawing::TURN;
const CHOICE: i32 = 176;
const GET: (i32, i32) = (128, 72);

const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];
const QUIET: [u8; 3] = [85; 3];
const EDGES: [u8; 3] = [153; 3];

fn accent(colour: bool) -> [u8; 3] {
    if colour {
        Accent::Cobalt.shades().strong
    } else {
        [34; 3]
    }
}

pub fn group_action(group: &str) -> String {
    format!("group-{group}")
}

pub(super) fn stop_action(id: &str) -> String {
    format!("stop-{id}")
}

fn tick_action(id: &str) -> String {
    format!("tick-{id}")
}

/// The app being installed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Busy {
    pub id: String,
    /// It is here already, and this is a newer one of it.
    updating: bool,
    /// How much of it has arrived, in eighths.
    eighths: u16,
    /// The owner gave it up, and the runtime has yet to say it has.
    stopping: bool,
}

/// What the drawn Store keeps beside the catalog.
#[derive(Debug, Default)]
pub struct Shop {
    pub busy: Option<Busy>,
    /// The apps asked for while another was on its way, in turn.
    pub waiting: Vec<String>,
    /// The apps left out, while a group is being chosen from.
    pub leaving: Option<BTreeSet<String>>,
    review_more: bool,
    /// Where the pages opened one from another lead back to.
    trail: Vec<(View, usize)>,
    pub entry: kobo_sdk::keyboard::TextEntry,
    pub typed: String,
    /// The version of every app when the catalog was last read, once the
    /// store has said, and which of them changed, the latest first.
    seen: Option<BTreeMap<String, String>>,
    pub lately: Vec<String>,
    placed: Option<Placed>,
    cuts: BTreeMap<(String, usize, u32), Cut>,
    /// The last time the catalog was asked for, it did not come.
    pub unchecked: bool,
    #[cfg(test)]
    pub drawn_in_tests: bool,
}

#[derive(Debug)]
struct Placed {
    key: String,
    picture: TilePicture,
    turning: Vec<PictureLink>,
    links: Vec<(Part, String)>,
}

/// A picture at the size the page shows it.
#[derive(Debug)]
struct Cut {
    size: (u32, u32),
    grey: Vec<u8>,
    colour: Option<Vec<u8>>,
}

/// How many bytes of cut pictures are kept between pages: about four pages'
/// worth in greys.
const PICTURES_KEPT: usize = 3 * 1024 * 1024;

impl Cut {
    fn bytes(&self) -> usize {
        self.grey.len() + self.colour.as_ref().map_or(0, Vec::len)
    }
}

/// What an app has at the end of its row or under its square.
#[derive(Clone, Debug, Eq, PartialEq)]
enum End {
    Button(&'static str, String),
    Says(&'static str),
    /// On its way, in eighths, and the way to stop it.
    Coming(u16, bool, String),
    Waits(String),
    Tick(bool, String),
}

/// One app as a page says it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Cell {
    id: String,
    glyph: Glyph,
    name: String,
    fact: String,
    end: End,
}

/// An app's own page, over its screens.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Whole {
    cell: Cell,
    /// Which one it is, under its name.
    version: String,
    /// The buttons, the first of them the one thing to do here.
    buttons: Vec<(&'static str, String)>,
    /// What stands where the buttons would, when there are none.
    instead: &'static str,
}

/// One thing on a page, from the top of it down.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Piece {
    Category {
        group: &'static str,
        examples: String,
        count: usize,
    },
    Frame(Cell),
    Desk(Cell),
    Store {
        search: String,
        found: bool,
    },
    Tabs {
        chosen: Filter,
        updates: usize,
    },
    Title {
        words: String,
        count: Option<String>,
        action: Option<(&'static str, String)>,
        quiet: bool,
    },
    Section {
        words: String,
        more: Option<(String, String)>,
        offer: Option<(&'static str, String)>,
    },
    Cells(Vec<Cell>),
    Row {
        cell: Cell,
        side: i32,
        ruled: bool,
    },
    Empty {
        icon: Option<Glyph>,
        title: &'static str,
        action: Option<(&'static str, &'static str)>,
    },
    Line(String),
    App(Box<Whole>),
    /// What an app says of itself.
    Said(String),
    /// What there is to know of it, from this far across the page.
    Known(i32, Vec<String>),
    Screens(String, usize),
    Others(Vec<Cell>),
    Foot(Vec<(&'static str, String)>),
    /// The page that is up, from none, and how many there are.
    Pager(usize, usize),
    /// The same, as a bar down the right edge.
    Choice(String, String),
}

/// A page, before it is drawn: each piece and how far down it is.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Look {
    pieces: Vec<(i32, i32, Piece)>,
    y: i32,
}

impl Look {
    fn put(&mut self, height: i32, piece: Piece) {
        self.pieces.push((self.y, height, piece));
        self.y += height;
    }

    fn at(&mut self, y: i32, height: i32, piece: Piece) {
        self.pieces.push((y, height, piece));
    }

    /// Puts the way to the other pages above `bottom`, where there are any,
    /// and beside the list from here down to it, how far along this one is.
    fn turned(&mut self, bottom: i32, page: usize, pages: usize) {
        if pages > 1 {
            let foot = bottom - PAGER;
            self.at(foot, PAGER, Piece::Pager(page, pages));
        }
    }
}

const fn row_of(side: i32) -> i32 {
    if side == LARGE {
        216
    } else {
        128
    }
}

/// How many pieces `each` tall there is room for, and never fewer than one.
fn rows_in(room: i32, each: i32) -> usize {
    usize::try_from(Room::fit(room, each, 1)).unwrap_or(1)
}

/// How many rows a page of a list holds, and how many pages that makes: all of
/// them on one where they fit, and otherwise with room left to turn by.
fn paged(count: usize, room: i32, each: i32) -> (usize, usize) {
    let most = rows_in(room, each);
    if count <= most {
        return (most, 1);
    }
    let most = rows_in(room - PAGER, each);
    (most, count.div_ceil(most))
}

fn apps(count: usize) -> String {
    if count == 1 {
        "1 app".to_owned()
    } else {
        format!("{count} apps")
    }
}

/// How much of a download is here, in eighths.
fn eighths(done: u32, total: u32) -> u16 {
    if total == 0 {
        return 0;
    }
    u16::try_from(u64::from(done) * 8 / u64::from(total)).unwrap_or(8)
}

/// Apps that are of no use without a network, and leave asking for it to a
/// part of Cobalt rather than declare it.
const CONNECTS: [&str; 2] = ["syncthing", "tailscale"];

/// Whether an app does something as soon as it is installed, with no computer
/// to set up and no account to sign in to.
fn works_alone(entry: &AppInfo) -> bool {
    !CONNECTS.contains(&entry.id.as_str())
        && !entry.summary.contains("Needs your computer")
        && !entry.summary.contains("Needs an account")
}

/// Whether an app never needs a connection once it is here.
fn works_offline(entry: &AppInfo) -> bool {
    works_alone(entry) && !entry.capabilities.iter().any(|name| name == "network")
}

impl Store {
    /// Whether the Store is drawn just now.
    pub(super) fn draws(&self, context: &Context) -> bool {
        #[cfg(test)]
        if !self.shop.drawn_in_tests {
            return false;
        }
        context.draws_pages() && !self.entries.is_empty() && self.view != View::AppLink
    }

    fn room(context: &Context) -> Room {
        let strip = context.metrics().status_band_height();
        context
            .page_room(false, true)
            .less(u32::try_from(strip).unwrap_or(0))
    }

    fn entry_of(&self, id: &str) -> Option<&AppInfo> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Whether an app is one to offer: not here, and able to run here.
    fn offered(&self, entry: &AppInfo) -> bool {
        !entry.is_installed() && !facts::comes_with_cobalt(&entry.id) && self.runs(entry)
    }

    /// Gets the app that was asked for along with its page, once the catalog
    /// has it, and opens one that turns out to be here already.
    pub(super) fn get_asked_for(&mut self, context: &mut Context) {
        let Some(entry) = self.gets.as_deref().and_then(|id| self.entry_of(id)) else {
            return;
        };
        let (id, here, offered) = (entry.id.clone(), entry.is_installed(), self.offered(entry));
        // Once and no more: the catalog is read again after a download that
        // failed, and the owner decides whether to try that again.
        self.gets = None;
        if here {
            Self::open_asked_for(context, &id);
        } else if offered {
            self.opens = Some(id.clone());
            self.get(context, vec![id]);
        }
    }

    /// The browser is opened the way its place on the bar opens it.
    fn open_asked_for(context: &mut Context, id: &str) {
        if id == BROWSER {
            Place::Browse.open(context);
        } else {
            context.launch(id);
        }
    }

    /// The apps there are to get, the newest first.
    fn newest(&self) -> Vec<&AppInfo> {
        let mut newest: Vec<&AppInfo> = self
            .entries
            .iter()
            .filter(|entry| self.offered(entry))
            .collect();
        newest.sort_by_key(|entry| facts::age(&entry.id));
        newest
    }

    /// The apps of a group: those its bundle names in the order it does, then
    /// the rest by name.
    fn of_group(&self, group: &str) -> Vec<&AppInfo> {
        if group == NEWEST {
            return self.newest();
        }
        let picks = kobo_bundles::bundle(group).map_or(&[][..], |bundle| bundle.picks);
        let mut apps: Vec<&AppInfo> = self
            .entries
            .iter()
            .filter(|entry| group_of(&entry.id) == group && !facts::comes_with_cobalt(&entry.id))
            .collect();
        apps.sort_by_key(|entry| {
            picks
                .iter()
                .position(|pick| pick.id == entry.id)
                .unwrap_or(picks.len())
        });
        apps
    }

    /// The group under what is new. It stays while the Store is open, and is
    /// another the next time; one with something left to get goes first.
    fn led_by(&mut self) -> Option<&'static str> {
        let kept = self
            .lead
            .filter(|group| *group != TOOLS && !self.of_group(group).is_empty());
        if kept.is_some() {
            return kept;
        }
        let kinds: Vec<&'static str> = GROUPS
            .into_iter()
            .filter(|group| *group != TOOLS && !self.of_group(group).is_empty())
            .collect();
        let wanting: Vec<&'static str> = kinds
            .iter()
            .copied()
            .filter(|group| {
                self.of_group(group)
                    .into_iter()
                    .any(|entry| self.offered(entry))
            })
            .collect();
        let choice = if wanting.is_empty() { kinds } else { wanting };
        let turn = usize::try_from(self.turn % choice.len().max(1) as u64).unwrap_or(0);
        self.lead = choice.get(turn).copied();
        self.lead
    }

    /// What an app has at its end. `here` is what is said of one that is
    /// installed, or nothing to give it a way to open.
    fn end_of(&self, entry: &AppInfo, here: Option<&'static str>) -> End {
        let id = &entry.id;
        if let Some(busy) = self.shop.busy.as_ref().filter(|busy| busy.id == *id) {
            return End::Coming(busy.eighths, busy.updating, stop_action(id));
        }
        if self.shop.waiting.contains(id) {
            return End::Waits(stop_action(id));
        }
        if has_compatible_update(entry) {
            // One that asks for more than it was granted is read about first.
            let action = if self.updates_quietly(entry) {
                install_action(id)
            } else {
                app_action(id)
            };
            return End::Button("Update", action);
        }
        if entry.is_installed() || is_system_app(id) {
            return here.map_or_else(|| End::Button("Open", open_action(id)), End::Says);
        }
        if self.is_silent_here(entry) {
            return End::Says(UNSUPPORTED);
        }
        // What an app may do is on its page, and installing is agreeing to
        // it. One that asks for nothing has nothing to be read first.
        let action = if self.offered(entry) && may(&entry.capabilities).is_none() {
            install_action(id)
        } else {
            app_action(id)
        };
        End::Button("Get", action)
    }

    fn cell(&self, entry: &AppInfo, here: Option<&'static str>) -> Cell {
        let end = self.end_of(entry, here);
        let fact = match &end {
            End::Button("Update", _) => match &entry.installed_version {
                Some(installed) => {
                    format!("Version {}. You have {installed}.", entry.version)
                }
                None => format!("Version {}", entry.version),
            },
            _ => facts::about(&entry.id)
                .map_or_else(|| entry.summary.clone(), |(_, fact)| fact.to_owned()),
        };
        Cell {
            id: entry.id.clone(),
            glyph: entry.glyph,
            name: entry.title.clone(),
            fact,
            end,
        }
    }

    /// The same for one of the squares across the top, which has less room.
    fn square(&self, entry: &AppInfo, fact: Option<String>) -> Cell {
        let cell = self.cell(entry, None);
        Cell {
            fact: fact.unwrap_or_else(|| cell.fact.clone()),
            ..cell
        }
    }

    fn say_notice(&self, look: &mut Look) {
        if let Some(notice) = &self.notice {
            look.put(LINE, Piece::Line(notice.text.clone()));
        }
    }

    /// The top of the three lists.
    fn list_head(&self) -> Look {
        let mut look = Look::default();
        let every = self.entries.len();
        look.put(
            HEAD,
            Piece::Store {
                search: format!("Search {}", apps(every)),
                found: false,
            },
        );
        let updates = self
            .entries
            .iter()
            .filter(|entry| has_compatible_update(entry))
            .count();
        look.put(
            TABS,
            Piece::Tabs {
                chosen: self.filter,
                updates,
            },
        );
        self.say_notice(&mut look);
        look
    }

    /// What leads the Store: the newest apps that are not here, or for
    /// somebody who has every app, the ones that changed last.
    fn put_new(&self, look: &mut Look, across: i32) {
        let inner = across - 2 * EDGE;
        let abreast = rows_in(inner + BETWEEN, CELL + BETWEEN).max(3);
        let newest = self.newest();
        // One on its way is still where it was asked for.
        let coming = |entry: &&AppInfo| {
            self.shop
                .busy
                .as_ref()
                .is_some_and(|busy| busy.id == entry.id)
        };
        debug_assert!(newest.iter().filter(|entry| coming(entry)).count() <= 1);
        let more = |count: usize| {
            (newest.len() > count).then(|| ("See all".to_owned(), group_action(NEWEST)))
        };
        let section = |words: &str, more| Piece::Section {
            words: words.to_owned(),
            more,
            offer: None,
        };
        let wide = |cells: usize| {
            let cells = i32::try_from(cells).unwrap_or(3);
            (inner - BETWEEN * (cells - 1)) / cells
        };
        if newest.is_empty() {
            let lately: Vec<&AppInfo> = self
                .shop
                .lately
                .iter()
                .filter_map(|id| self.entry_of(id))
                .filter(|entry| entry.is_installed())
                .take(abreast)
                .collect();
            let (words, cells): (&str, Vec<Cell>) = if lately.len() < 3 {
                let mut here: Vec<&AppInfo> = self
                    .entries
                    .iter()
                    .filter(|entry| entry.is_installed() && !facts::comes_with_cobalt(&entry.id))
                    .collect();
                here.sort_by_key(|entry| facts::age(&entry.id));
                let cells = here.into_iter().take(abreast);
                (
                    "Newest apps",
                    cells.map(|entry| self.square(entry, None)).collect(),
                )
            } else {
                let cells = lately.into_iter().map(|entry| {
                    let version = entry.installed_version.as_ref().unwrap_or(&entry.version);
                    self.square(entry, Some(format!("Version {version}")))
                });
                ("Updated lately", cells.collect())
            };
            if !cells.is_empty() {
                look.put(SECTION, section(words, None));
                look.put(wide(abreast) + UNDER, Piece::Cells(cells));
            }
            return;
        }
        look.put(SECTION, section("New", more(abreast)));
        if newest.len() < 3 {
            // One or two are too few to fill the width, and are rows.
            for (nth, entry) in newest.iter().enumerate() {
                look.put(
                    row_of(LARGE),
                    Piece::Row {
                        cell: self.cell(entry, None),
                        side: LARGE,
                        ruled: nth > 0,
                    },
                );
            }
            return;
        }
        let cells = newest
            .iter()
            .take(abreast)
            .map(|entry| self.square(entry, None))
            .collect();
        look.put(wide(abreast) + UNDER, Piece::Cells(cells));
    }

    /// The heading of a group: its name, the way to all of it, and the one
    /// tap that gets the rest of it.
    fn heading(&self, group: &'static str) -> Piece {
        let every = self.of_group(group);
        let missing = every.iter().filter(|entry| self.offered(entry)).count();
        Piece::Section {
            words: groups::title(group).to_owned(),
            more: Some((format!("See all {}", every.len()), group_action(group))),
            offer: (missing > 1 && group != TOOLS)
                .then(|| ("Get all", format!("{CHOOSE}-{group}"))),
        }
    }

    /// The first page: what is new, and a few apps of one kind.
    fn front(&mut self, look: &mut Look, room: Room) {
        self.put_new(look, room.across);
        let Some(group) = self.led_by() else {
            return;
        };
        look.y += 14;
        let left = room.down() - look.y - SECTION - PAGER;
        if left < row_of(SMALL) {
            return;
        }
        look.put(SECTION, self.heading(group));
        let mut every = self.of_group(group);
        // None is on the page twice, unless there is little else to show.
        let above: Vec<&str> = look
            .pieces
            .iter()
            .flat_map(|(_, _, piece)| match piece {
                Piece::Cells(cells) => cells.as_slice(),
                Piece::Row { cell, .. } => std::slice::from_ref(cell),
                _ => &[],
            })
            .map(|cell| cell.id.as_str())
            .collect();
        if every.len() > above.len() + 1 {
            every.retain(|entry| !above.contains(&entry.id.as_str()));
        }
        // What is here already gives its place to what is not.
        every.sort_by_key(|entry| entry.is_installed());
        for (nth, entry) in every
            .into_iter()
            .take(rows_in(left, row_of(SMALL)))
            .enumerate()
        {
            look.put(
                row_of(SMALL),
                Piece::Row {
                    cell: self.cell(entry, Some("On this Kobo")),
                    side: SMALL,
                    ruled: nth > 0,
                },
            );
        }
    }

    /// Projects you can try with the apps available on this reader.
    /// All actions still go through the catalog's compatibility and consent checks.
    fn desk(&self, look: &mut Look, room: Room) -> bool {
        let Some(photo) = self.entry_of("frame") else {
            return false;
        };
        let items: Vec<_> = [
            (
                "homepanel",
                "Wall thermostat",
                "Set the temperature with Home Panel.",
            ),
            (
                "deck",
                "Shortcut pad",
                "Run a build on your computer with Deck.",
            ),
            (
                "paperterm",
                "Server monitor",
                "Watch a log file in Paperterm.",
            ),
        ]
        .into_iter()
        .filter_map(|(id, title, detail)| Some((self.entry_of(id)?, title, detail)))
        .collect();
        let available = room.down() - look.y - PAGER - SECTION;
        if items.is_empty() || available < 520 {
            return false;
        }
        let photo_height = (available * 44 / 100).clamp(346, 472);
        let mut featured = self.cell(photo, None);
        featured.name = "A photo a day".into();
        featured.fact =
            "Frame changes the photo daily while your Kobo sleeps between updates.".into();
        look.put(photo_height, Piece::Frame(featured));
        look.put(
            SECTION,
            Piece::Section {
                words: "Projects to try".into(),
                more: Some(("All apps  ›".into(), Filter::Every.action().into())),
                offer: None,
            },
        );
        let height = ((available - photo_height) / 3).clamp(124, 184);
        for (entry, title, detail) in items {
            if look.y + height > room.down() - PAGER {
                break;
            }
            let mut cell = self.cell(entry, None);
            cell.name = title.into();
            cell.fact = detail.into();
            look.put(height, Piece::Desk(cell));
        }
        true
    }

    /// A stable index, independent of the featured apps and the owner's installs.
    fn categories(&mut self, room: Room) -> Look {
        let mut look = self.list_head();
        let rows: Vec<_> = GROUPS
            .into_iter()
            .filter_map(|group| {
                let apps = self.of_group(group);
                if apps.is_empty() {
                    return None;
                }
                Some(Piece::Category {
                    group,
                    examples: apps
                        .iter()
                        .take(3)
                        .map(|app| app.title.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    count: apps.len(),
                })
            })
            .collect();
        if rows.is_empty() {
            look.put(
                room.down() - look.y,
                Piece::Empty {
                    icon: Some(Glyph::Download),
                    title: "No categories available",
                    action: (!self.refreshing).then_some(("Refresh catalog", REFRESH)),
                },
            );
            return look;
        }
        let space = room.down() - look.y;
        let (most, pages) = paged(rows.len(), space, 132);
        self.page = self.page.min(pages - 1);
        let available = if pages > 1 { space - PAGER } else { space };
        let height = (available / i32::try_from(most.min(rows.len())).unwrap_or(1)).min(184);
        for row in rows.into_iter().skip(self.page * most).take(most) {
            look.put(height, row);
        }
        look.turned(room.down(), self.page, pages);
        look
    }

    /// Every app by kind, a page at a time, for the pages after the first.
    fn by_kind(&self, room: i32) -> Vec<Vec<(&'static str, Vec<&AppInfo>)>> {
        let mut pages: Vec<Vec<(&'static str, Vec<&AppInfo>)>> = Vec::new();
        let mut left = 0;
        for group in GROUPS {
            let mut starts = true;
            for entry in self.of_group(group) {
                let needs = row_of(SMALL) + if starts { SECTION + 14 } else { 0 };
                if left < needs || pages.is_empty() {
                    pages.push(Vec::new());
                    left = room;
                    starts = true;
                }
                let Some(page) = pages.last_mut() else {
                    continue;
                };
                if starts {
                    page.push((group, Vec::new()));
                    left -= SECTION + 14;
                    starts = false;
                }
                if let Some((_, apps)) = page.last_mut() {
                    apps.push(entry);
                }
                left -= row_of(SMALL);
            }
        }
        pages
    }

    fn all_apps(&mut self, room: Room) -> Look {
        let mut look = self.list_head();
        let space = room.down() - look.y - PAGER;
        let mut intro = Look {
            y: look.y,
            ..Look::default()
        };
        let desk = usize::from(self.desk(&mut intro, room));
        let pages = self.by_kind(space).len() + 1 + desk;
        self.page = self.page.min(pages - 1);
        let page = self.page;
        look.turned(room.down(), page, pages);
        if page < desk {
            look.pieces.extend(intro.pieces);
            look.y = intro.y;
            return look;
        }
        let page = page - desk;
        if page == 0 {
            self.front(&mut look, room);
            return look;
        }
        for (group, every) in self
            .by_kind(space)
            .into_iter()
            .nth(page - 1)
            .unwrap_or_default()
        {
            look.y += 14;
            look.put(SECTION, self.heading(group));
            for (nth, entry) in every.into_iter().enumerate() {
                look.put(
                    row_of(SMALL),
                    Piece::Row {
                        cell: self.cell(entry, Some("On this Kobo")),
                        side: SMALL,
                        ruled: nth > 0,
                    },
                );
            }
        }
        look
    }

    fn empty_updates(&self) -> Piece {
        let (icon, title) = if self.refreshing {
            (Glyph::Refresh, "Checking for updates")
        } else if self.shop.unchecked {
            (Glyph::Wifi, "Updates not checked")
        } else {
            (Glyph::Check, "No updates available")
        };
        Piece::Empty {
            icon: Some(icon),
            title,
            action: None,
        }
    }

    /// Every app by name, the ones that are here, or the ones that have an
    /// update.
    fn mine(&mut self, room: Room) -> Look {
        let updates = self.filter == Filter::Updates;
        let every: Vec<AppInfo> = self
            .entries
            .iter()
            .filter(|entry| self.filter.admits(entry))
            .cloned()
            .collect();
        let side = if updates { LARGE } else { SMALL };
        let mut look = self.list_head();
        let first_install = self.filter == Filter::Installed
            && every.iter().all(|app| facts::comes_with_cobalt(&app.id));
        if first_install && !every.is_empty() {
            look.put(
                SECTION,
                Piece::Section {
                    words: "Included with Cobalt".into(),
                    more: None,
                    offer: None,
                },
            );
        }
        let top = look.y + if updates { SECTION + 20 } else { 14 };
        let foot = if updates { FOOT } else { 0 };
        let (most, pages) = paged(every.len(), room.down() - top - foot, row_of(side));
        self.page = self.page.min(pages - 1);
        look.turned(room.down() - foot, self.page, pages);
        if updates && every.is_empty() {
            look.put(room.down() - foot - look.y, self.empty_updates());
        } else if updates {
            look.y += 10;
            let words = match every.len() {
                1 => "1 update".to_owned(),
                count => format!("{count} updates"),
            };
            let running = self.shop.busy.is_some();
            look.put(
                SECTION,
                Piece::Section {
                    words,
                    more: None,
                    offer: if running && !self.shop.waiting.is_empty() {
                        Some(("Stop all", STOP_ALL.to_owned()))
                    } else {
                        (!running && self.quiet_updates().len() > 1)
                            .then(|| ("Update all", UPDATE_ALL.to_owned()))
                    },
                },
            );
            look.y += 10;
        } else {
            look.y += 14;
        }
        for (nth, entry) in every.iter().skip(self.page * most).take(most).enumerate() {
            look.put(
                row_of(side),
                Piece::Row {
                    cell: self.cell(entry, None),
                    side,
                    ruled: nth > 0,
                },
            );
        }
        if first_install && room.down() - look.y >= 220 {
            let available = self.entries.iter().any(|app| self.offered(app));
            look.put(
                room.down() - look.y,
                Piece::Empty {
                    icon: None,
                    title: "No downloaded apps yet",
                    action: if available {
                        Some(("Browse categories", EXPLORE))
                    } else {
                        (!self.refreshing).then_some(("Refresh catalog", REFRESH))
                    },
                },
            );
        }
        let check = if self.refreshing {
            "Checking for updates"
        } else {
            "Check for updates"
        };
        if updates && !(self.refreshing && every.is_empty()) {
            let foot = vec![
                (check, REFRESH.to_owned()),
                ("Link a browser", APP_LINK.to_owned()),
            ];
            look.at(room.down() - FOOT, FOOT, Piece::Foot(foot));
        }
        look
    }

    /// The apps of one kind, each with room for its picture, or the ones of
    /// them there are to get, to choose from.
    fn one_group(&mut self, room: Room, group: &'static str) -> Look {
        let every: Vec<AppInfo> = self.of_group(group).into_iter().cloned().collect();
        let missing: Vec<AppInfo> = every
            .iter()
            .filter(|entry| self.offered(entry))
            .cloned()
            .collect();
        if missing.is_empty() {
            self.shop.leaving = None;
        }
        let leaving = self.shop.leaving.clone();
        let choosing = leaving.is_some();
        let (listed, side) = if choosing {
            (missing.clone(), SMALL)
        } else {
            (every, LARGE)
        };
        let notice = if self.notice.is_some() { LINE } else { 0 };
        let foot = if choosing { CHOICE } else { 0 };
        let space = room.down() - HEAD - notice - foot;
        let (most, pages) = paged(listed.len(), space, row_of(side));
        self.bundle_page = self.bundle_page.min(pages - 1);
        let mut look = Look::default();
        let running = self.shop.busy.is_some() && !self.shop.waiting.is_empty();
        look.put(
            HEAD,
            Piece::Title {
                words: if group == NEWEST {
                    "New".to_owned()
                } else {
                    groups::title(group).to_owned()
                },
                count: None,
                action: if choosing {
                    Some(("Cancel", LEAVE.to_owned()))
                } else if running {
                    Some(("Stop all", STOP_ALL.to_owned()))
                } else {
                    (missing.len() > 1 && ![TOOLS, NEWEST].contains(&group))
                        .then(|| ("Get all", CHOOSE.to_owned()))
                },
                quiet: false,
            },
        );
        look.turned(room.down() - foot, self.bundle_page, pages);
        self.shop.review_more = choosing && self.bundle_page + 1 < pages;
        self.say_notice(&mut look);
        for (nth, entry) in listed
            .iter()
            .skip(self.bundle_page * most)
            .take(most)
            .enumerate()
        {
            let mut cell = self.cell(entry, Some("On this Kobo"));
            if let Some(leaving) = &leaving {
                cell.end = End::Tick(!leaving.contains(&entry.id), tick_action(&entry.id));
            }
            look.put(
                row_of(side),
                Piece::Row {
                    cell,
                    side,
                    ruled: nth > 0,
                },
            );
        }
        if let Some(leaving) = &leaving {
            let chosen: Vec<&AppInfo> = missing
                .iter()
                .filter(|entry| !leaving.contains(&entry.id))
                .collect();
            // What they may do is said once for all of them, because one tap
            // agrees to it.
            let says = match may(chosen.iter().flat_map(|entry| &entry.capabilities)) {
                _ if chosen.is_empty() => "Tick the apps to get.".to_owned(),
                Some(may) => format!("They can {may}."),
                None if chosen.iter().all(|entry| works_offline(entry)) => {
                    "They need no Wi-Fi and no account.".to_owned()
                }
                None => String::new(),
            };
            let button = if self.shop.review_more {
                "Review next page".to_owned()
            } else if chosen.is_empty() {
                String::new()
            } else {
                format!("Get {}", apps(chosen.len()))
            };
            look.at(room.down() - CHOICE, CHOICE, Piece::Choice(says, button));
        }
        look
    }

    /// What can be done with an app from its page, the first of them first.
    fn buttons_of(&self, entry: &AppInfo, runs: bool, silent: bool) -> Vec<(&'static str, String)> {
        let id = entry.id.as_str();
        let system = is_system_app(id);
        let failed = self
            .notice
            .as_ref()
            .is_some_and(|notice| notice.retry.as_deref() == Some(id));
        let get = if failed { "Try again" } else { "Get" };
        let mut buttons = Vec::new();
        if matches!(self.view, View::Working { .. }) {
            // Installs run beside the pages, so this one is being removed.
        } else if system || (entry.is_installed() && !has_compatible_update(entry)) {
            buttons.push(("Open", open_action(id)));
        } else if entry.is_installed() {
            let update = if failed { "Try again" } else { "Update" };
            buttons.push((update, install_action(id)));
            buttons.push(("Open", open_action(id)));
        } else if silent {
            // What stands there instead says why.
        } else if runs {
            buttons.push((get, install_action(id)));
        } else {
            buttons.push(("Update Cobalt", UPDATE_COBALT.to_owned()));
        }
        buttons
    }

    /// An app's own page.
    fn one_app(&self, room: Room, id: &str) -> Look {
        let mut look = Look::default();
        let Some(entry) = self.entry_of(id) else {
            look.put(
                HEAD,
                Piece::Title {
                    words: "Store".to_owned(),
                    count: None,
                    action: None,
                    quiet: true,
                },
            );
            look.put(
                LINE,
                Piece::Line("This app is no longer in the Store.".to_owned()),
            );
            return look;
        };
        let group = group_of(id);
        let system = is_system_app(id);
        let runs = entry.is_compatible_with(env!("CARGO_PKG_VERSION"));
        let silent = self.is_silent_here(entry);
        let idle = self
            .shop
            .busy
            .as_ref()
            .is_none_or(|busy| busy.id != entry.id);
        look.put(
            HEAD - 8,
            Piece::Title {
                words: groups::title(group).to_owned(),
                count: None,
                action: (entry.is_installed()
                    && !system
                    && idle
                    && !matches!(self.view, View::Working { .. }))
                .then(|| ("Uninstall", remove_action(id))),
                quiet: true,
            },
        );
        self.say_notice(&mut look);
        look.put(
            MASTHEAD,
            Piece::App(Box::new(Whole {
                cell: self.cell(entry, None),
                version: Self::known(entry, runs),
                buttons: self.buttons_of(entry, runs, silent),
                instead: if silent && !entry.is_installed() {
                    NOT_HERE
                } else {
                    "Uninstalling"
                },
            })),
        );
        look.y += 28;
        let inner = room.across - 2 * EDGE;
        let high = tall(room, &entry.summary, SAID, inner, 4);
        look.put(high, Piece::Said(entry.summary.clone()));
        let mut facts = Vec::new();
        if silent && !entry.is_installed() {
            facts.push(WITHOUT_SOUND.to_owned());
        }
        // That one needs a computer or an account is in its summary.
        if works_offline(entry) {
            facts.push("No Wi-Fi needed.".to_owned());
        }
        facts.extend(may(&entry.capabilities).map(|may| format!("This app can {may}.")));
        let shown = kobo_store_art::of(id).map_or(0, kobo_store_art::Shown::screens);
        let shown = shown.min(3);
        // Two screens leave a third of the page empty, and what the app may do
        // is as wide as that.
        let beside = (1..3).contains(&shown);
        if !beside {
            for fact in &facts {
                look.y += 8;
                let high = tall(room, fact, KNOWN, inner, 2);
                look.put(high, Piece::Known(EDGE, vec![fact.clone()]));
            }
        }
        look.y += 40;
        if shown > 0 && look.y + SCREEN.1 <= room.down() {
            if beside && !facts.is_empty() {
                let taken = i32::try_from(shown).unwrap_or(0) * (SCREEN.0 + GUTTER);
                let x = EDGE + taken + GUTTER / 2;
                look.at(look.y, SCREEN.1, Piece::Known(x, facts));
            }
            look.put(SCREEN.1, Piece::Screens(entry.id.clone(), shown));
        }
        self.say_others(&mut look, room, id, group);
        look
    }

    /// The others of its group, where the page has the room for them.
    fn say_others(&self, look: &mut Look, room: Room, id: &str, group: &str) {
        let mut others = self.of_group(group);
        others.retain(|other| other.id != id);
        others.sort_by_key(|other| other.is_installed());
        let free = room.down() - look.y - 40 - SECTION;
        if !others.is_empty() && free >= SMALL {
            look.y += 40;
            look.put(
                SECTION,
                Piece::Section {
                    words: "More like this".to_owned(),
                    more: Some((format!("See all {}", others.len() + 1), group_action(group))),
                    offer: None,
                },
            );
            let rows = usize::try_from(free / SMALL).unwrap_or(1).min(2);
            let others: Vec<_> = others.into_iter().take(3 * rows).collect();
            for row in others.chunks(3) {
                let cells = row.iter().map(|entry| self.cell(entry, None));
                look.put(SMALL, Piece::Others(cells.collect()));
            }
        }
    }

    /// Which one it is, under its name.
    fn known(entry: &AppInfo, runs: bool) -> String {
        match &entry.installed_version {
            _ if !runs => format!("Needs Cobalt {} or newer", entry.minimum_cobalt_version),
            Some(installed) if *installed != entry.version => {
                format!("Version {}. You have {installed}", entry.version)
            }
            _ => format!("Version {}", entry.version),
        }
    }

    /// The apps that have every word that was typed, in their name first.
    fn matching(&self) -> Vec<&AppInfo> {
        let typed = self.shop.typed.to_lowercase();
        let words: Vec<&str> = typed.split_whitespace().collect();
        let mut found: Vec<(bool, &AppInfo)> = self
            .entries
            .iter()
            .filter_map(|entry| {
                let name = entry.title.to_lowercase();
                let about = facts::about(&entry.id).map_or(("", ""), |about| about);
                let every = format!(
                    "{name} {} {} {} {}",
                    entry.summary,
                    about.0,
                    about.1,
                    groups::title(group_of(&entry.id))
                )
                .to_lowercase();
                let named = words.iter().all(|word| name.contains(word));
                words
                    .iter()
                    .all(|word| every.contains(word))
                    .then_some((!named, entry))
            })
            .collect();
        found.sort_by_key(|(elsewhere, _)| *elsewhere);
        found.into_iter().map(|(_, entry)| entry).collect()
    }

    fn results(&mut self, room: Room) -> Look {
        let found: Vec<AppInfo> = self.matching().into_iter().cloned().collect();
        let top = HEAD + SECTION;
        let (most, pages) = paged(found.len(), room.down() - top, row_of(SMALL));
        self.bundle_page = self.bundle_page.min(pages - 1);
        let mut look = Look::default();
        look.put(
            HEAD,
            Piece::Store {
                search: self.shop.typed.clone(),
                found: true,
            },
        );
        if found.is_empty() {
            look.put(
                room.down() - look.y,
                Piece::Empty {
                    icon: Some(Glyph::Search),
                    title: "No matching apps",
                    action: Some(("Edit search", FIELD)),
                },
            );
            return look;
        }
        look.put(
            SECTION,
            Piece::Section {
                words: apps(found.len()),
                more: None,
                offer: None,
            },
        );
        look.turned(room.down(), self.bundle_page, pages);
        for (nth, entry) in found
            .iter()
            .skip(self.bundle_page * most)
            .take(most)
            .enumerate()
        {
            look.put(
                row_of(SMALL),
                Piece::Row {
                    cell: self.cell(entry, None),
                    side: SMALL,
                    ruled: nth > 0,
                },
            );
        }
        look
    }

    /// The page that is up, drawn. Nothing where the panel or the text size
    /// asks for the laid out one.
    pub(super) fn drawn(&mut self, context: &mut Context) -> Option<Screen> {
        if !self.draws(context) {
            return None;
        }
        if self.shop.entry.is_open() {
            return Some(
                ScreenBuilder::new("store-search")
                    .top_bar("Search")
                    .owns_back(true)
                    .text_entry(&self.shop.entry, "An app, or what it is for", "Search")
                    .build(),
            );
        }
        let room = Self::room(context);
        let colour = context.panel_shows_colour();
        let view = self.view.clone();
        let look = match &view {
            View::Catalog if self.filter == Filter::Categories => self.categories(room),
            View::Catalog if self.filter != Filter::All => self.mine(room),
            View::Catalog => self.all_apps(room),
            View::Bundle(group) => self.one_group(room, group),
            View::Search => self.results(room),
            View::Detail(id) | View::ConfirmUninstall(id) | View::Working { id, .. } => {
                self.one_app(room, id)
            }
            View::AppLink => return None,
        };
        let key = format!("{room:?}{colour}{look:?}");
        if self
            .shop
            .placed
            .as_ref()
            .is_none_or(|placed| placed.key != key)
        {
            let mut page = Drawing::new(room, colour)?;
            let mut links = Vec::new();
            let mut art = Pictures {
                kept: std::mem::take(&mut self.shop.cuts),
                used: BTreeMap::new(),
            };
            for (y, height, piece) in &look.pieces {
                let across = room.across;
                let part = Part::new(0, *y, across, *height);
                draw(&mut page, part, piece, &mut art, &mut links);
            }
            // The last few pages keep their pictures, so that Back does not
            // wait for them to be cut again.
            let held: usize = art.used.values().map(Cut::bytes).sum();
            let older = std::mem::take(&mut art.kept);
            let mut left = PICTURES_KEPT.saturating_sub(held);
            for (key, cut) in older {
                if cut.bytes() <= left {
                    left -= cut.bytes();
                    art.used.insert(key, cut);
                }
            }
            self.shop.cuts = art.used;
            let turning = page.turning();
            let picture = page.finish()?;
            let (width, height) = (picture.width(), picture.height());
            let (grey, rgb) = picture.into_planes();
            let picture = context.put_picture_shown(HANDLE, width, height, grey, rgb)?;
            self.shop.placed = Some(Placed {
                key,
                picture,
                turning,
                links,
            });
        }
        let placed = self.shop.placed.as_ref()?;
        let mut links = placed.turning.clone();
        links.extend(
            placed
                .links
                .iter()
                .map(|(part, action)| Drawing::link(room, *part, action_id(action))),
        );
        let name = match self.view {
            View::Catalog => "store",
            View::Search => "store-results",
            View::Bundle(_) => "store-group",
            _ => "store-app",
        };
        // The way back is drawn on the page. One that said it takes Back would
        // be given a bar over it as well.
        let mut screen = ScreenBuilder::new(name)
            .places(Place::Store)
            .full_bleed_picture(placed.picture, 500)
            .picture_links(links)
            .page_turns(PREVIOUS, NEXT);
        if let View::ConfirmUninstall(id) = &self.view {
            screen = screen.confirm_loss(
                format!("Uninstall {}?", self.title_of(id)),
                "Its saved data stays on this reader, so installing it again picks up where you left off.",
                (CONFIRM_REMOVE, "Uninstall"),
                (CANCEL_REMOVE, "Cancel"),
            );
        }
        Some(screen.build())
    }

    /// Opens a page over the one that is up, which Back then leads to.
    fn go(&mut self, context: &mut Context, view: View) {
        let from = std::mem::replace(&mut self.view, view);
        self.shop.trail.push((from, self.bundle_page));
        self.notice = None;
        self.bundle_page = 0;
        self.show(context);
    }

    /// Takes a tap on a drawn page. Says whether it was one.
    pub(super) fn shop_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(Place::Store.action()) {
            self.view = View::Catalog;
            self.filter = Filter::All;
            self.shop.trail.clear();
            self.shop.entry.close();
            self.page = 0;
            self.show(context);
            return true;
        }
        if let Some(place) = Place::tapped(action) {
            place.open(context);
            return true;
        }
        if !self.draws(context) {
            if self
                .shop
                .busy
                .as_ref()
                .is_some_and(|busy| action == action_id(&stop_action(&busy.id)))
            {
                self.stop_download(context);
                return true;
            }
            return false;
        }
        if self.shop.entry.is_open() {
            return self.on_typing(context, action);
        }
        if action == ActionId::BACK {
            return self.back_on_page(context);
        }
        if action == action_id(LEAVE) {
            if !self.back_on_page(context) {
                // An app that another application asked for leads back to it,
                // and the Store itself to Home. It stays open then, with what
                // it is installing.
                if self.sent && self.shop.busy.is_none() && self.shop.waiting.is_empty() {
                    context.exit();
                } else {
                    Place::Home.open(context);
                }
            }
            return true;
        }
        if action == action_id(EXPLORE)
            && self.view == View::Catalog
            && self.filter == Filter::Installed
        {
            return self.take_filter(context, action_id(Filter::Categories.action()));
        }
        if action == action_id(FIELD) {
            let typed = if self.view == View::Search {
                self.shop.typed.clone()
            } else {
                String::new()
            };
            self.shop.entry.open_with(typed);
            self.show(context);
            return true;
        }
        if action == action_id(CLEAR) {
            return self.back_on_page(context);
        }
        if action == action_id(PREVIOUS) || action == action_id(NEXT) {
            self.turn(context, action == action_id(NEXT));
            return true;
        }
        self.group_tap(context, action) || self.app_tap(context, action)
    }

    fn on_typing(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == ActionId::BACK {
            self.shop.entry.close();
            self.show(context);
            return true;
        }
        let Some(typing) = self.shop.entry.handle(action) else {
            return false;
        };
        if let Typing::Submitted(typed) = typing {
            let typed = typed.trim().to_owned();
            if !typed.is_empty() {
                self.shop.typed = typed;
                if self.view == View::Search {
                    self.bundle_page = 0;
                } else {
                    self.go(context, View::Search);
                    return true;
                }
            }
        }
        self.show(context);
        true
    }

    fn back_on_page(&mut self, context: &mut Context) -> bool {
        if let View::ConfirmUninstall(id) = &self.view {
            self.view = View::Detail(id.clone());
        } else if self.shop.leaving.take().is_none() {
            let Some((behind, page)) = self.shop.trail.pop() else {
                if self.view == View::Catalog || self.sent {
                    return false;
                }
                self.view = View::Catalog;
                self.show(context);
                return true;
            };
            self.view = behind;
            self.bundle_page = page;
        }
        self.notice = None;
        self.show(context);
        true
    }

    fn turn(&mut self, context: &mut Context, forward: bool) {
        let page = if self.view == View::Catalog {
            &mut self.page
        } else {
            &mut self.bundle_page
        };
        *page = if forward {
            page.saturating_add(1)
        } else {
            page.saturating_sub(1)
        };
        self.notice = None;
        self.show(context);
    }

    /// A tap that opens a group, or that is about getting the whole of one.
    fn group_tap(&mut self, context: &mut Context, action: ActionId) -> bool {
        for group in GROUPS.into_iter().chain([NEWEST]) {
            if action == action_id(&group_action(group)) {
                self.shop.leaving = None;
                self.go(context, View::Bundle(group));
                return true;
            }
            if action == action_id(&format!("{CHOOSE}-{group}")) {
                self.shop.leaving = Some(self.left_out(group));
                self.go(context, View::Bundle(group));
                return true;
            }
        }
        if action == action_id(STOP_ALL) {
            self.shop.waiting.clear();
            self.opens = None;
            self.stop_download(context);
            return true;
        }
        let View::Bundle(group) = self.view else {
            return false;
        };
        if action == action_id(CHOOSE) {
            self.shop.leaving = Some(self.left_out(group));
            self.bundle_page = 0;
            self.show(context);
            return true;
        }
        let ids: Vec<String> = self
            .of_group(group)
            .into_iter()
            .filter(|entry| self.offered(entry))
            .map(|entry| entry.id.clone())
            .collect();
        let Some(leaving) = &mut self.shop.leaving else {
            return false;
        };
        if let Some(id) = ids.iter().find(|id| action == action_id(&tick_action(id))) {
            if !leaving.remove(id) {
                leaving.insert(id.clone());
            }
            self.show(context);
            return true;
        }
        if action == action_id(GET_CHOSEN) {
            if self.shop.review_more {
                self.turn(context, true);
                return true;
            }
            let chosen: Vec<String> = ids.into_iter().filter(|id| !leaving.contains(id)).collect();
            if !chosen.is_empty() {
                self.shop.leaving = None;
                self.bundle_page = 0;
                self.get(context, chosen);
            }
            return true;
        }
        false
    }

    /// The apps of a group that are not ticked to begin with, because they do
    /// nothing until a computer or an account is set up.
    fn left_out(&self, group: &str) -> BTreeSet<String> {
        self.of_group(group)
            .into_iter()
            .filter(|entry| self.offered(entry) && !works_alone(entry))
            .map(|entry| entry.id.clone())
            .collect()
    }

    /// A tap that is about one app.
    fn app_tap(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(UPDATE_ALL) {
            let ids = self.quiet_updates();
            self.get(context, ids);
            return true;
        }
        let Some(entry) = self.entries.iter().find(|entry| {
            [app_action, install_action, stop_action]
                .iter()
                .any(|named| action == action_id(&named(&entry.id)))
        }) else {
            return false;
        };
        let id = entry.id.clone();
        if action == action_id(&app_action(&id)) {
            self.go(context, View::Detail(id));
        } else if action == action_id(&stop_action(&id)) {
            let waited = self.shop.waiting.len();
            self.shop.waiting.retain(|waiting| *waiting != id);
            if waited == self.shop.waiting.len() {
                if self.downloading(&id) {
                    self.stop_download(context);
                }
            } else {
                self.opens.take_if(|opens| *opens == id);
                self.show(context);
            }
        } else if self.is_silent_here(entry) && !entry.is_installed() {
            self.go(context, View::Detail(id));
        } else if entry.is_compatible_with(env!("CARGO_PKG_VERSION")) {
            self.get(context, vec![id]);
        } else {
            context.launch("settings");
        }
        true
    }

    /// Installs or updates these, one after another, behind any that are on
    /// their way.
    fn get(&mut self, context: &mut Context, ids: Vec<String>) {
        self.notice = None;
        for id in ids {
            let coming = self.shop.busy.as_ref().is_some_and(|busy| busy.id == id);
            if !coming && !self.shop.waiting.contains(&id) {
                self.shop.waiting.push(id);
            }
        }
        self.next_download(context);
        self.show(context);
    }

    fn next_download(&mut self, context: &mut Context) {
        if self.shop.busy.is_some() {
            return;
        }
        if self.shop.waiting.is_empty() {
            self.download_beat.stop(context);
            return;
        }
        let id = self.shop.waiting.remove(0);
        let updating = self.entry_of(&id).is_some_and(AppInfo::is_installed);
        if !context.applications().install(id.clone()) {
            self.shop.waiting.clear();
            self.notice = Some(Notice::attention("That application identity is invalid."));
            return;
        }
        self.shop.busy = Some(Busy {
            id,
            updating,
            eighths: 0,
            stopping: false,
        });
        self.download_beat.start(context);
    }

    pub(super) fn downloading(&self, id: &str) -> bool {
        self.shop.busy.as_ref().is_some_and(|busy| busy.id == id)
    }

    fn stop_download(&mut self, context: &mut Context) {
        if let Some(busy) = self.shop.busy.as_mut().filter(|busy| !busy.stopping) {
            busy.stopping = true;
            // A completed write may still report success. Never open it after Stop.
            self.opens.take_if(|id| *id == busy.id);
            context.applications().stop_install();
        }
        self.show(context);
    }

    /// Asks how far the download is. Says whether the tick was its own.
    pub(super) fn download_tick(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> bool {
        if !self.download_beat.on_task(context, task, outcome) {
            return false;
        }
        if self.shop.busy.is_some() {
            context.applications().progress();
        } else {
            self.download_beat.stop(context);
        }
        true
    }

    /// What the runtime said of a download that runs under a page. Says
    /// whether that is what it was.
    pub(super) fn download_answered(
        &mut self,
        context: &mut Context,
        request: &DeviceRequest,
        result: &DeviceResult,
    ) -> bool {
        match (request, result) {
            (DeviceRequest::ReadAppInstall, DeviceResult::AppInstall { done, total }) => {
                let now = eighths(*done, *total);
                if let Some(busy) = self.shop.busy.as_mut().filter(|busy| busy.eighths < now) {
                    busy.eighths = now;
                    self.show(context);
                }
                return true;
            }
            (DeviceRequest::ReadAppInstall | DeviceRequest::StopAppInstall, _) => return true,
            _ => {}
        }
        if *request == DeviceRequest::RefreshAppCatalog {
            self.shop.unchecked = !matches!(result, DeviceResult::Apps { .. });
        }
        let DeviceRequest::InstallApp { id } = request else {
            return false;
        };
        if self.shop.busy.as_ref().is_none_or(|busy| busy.id != *id) {
            return false;
        }
        let stopped = self.shop.busy.take().is_some_and(|busy| busy.stopping);
        match result {
            DeviceResult::Done => {
                self.mark_installed(id);
                context.applications().cached_catalog();
                // Somebody who has gone on to another page is left there.
                let there = matches!(&self.view, View::Detail(shown) if shown == id);
                if self.opens.take_if(|opens| *opens == *id).is_some() && there {
                    self.show(context);
                    Self::open_asked_for(context, id);
                    return true;
                }
            }
            _ if stopped => self.opens = None,
            DeviceResult::Failed(error) => {
                // What refused one, a full card or a connection that went, is
                // likely to refuse the next, and the reason is to be read.
                self.shop.waiting.clear();
                let why = app_failure(*error);
                let there = matches!(&self.view, View::Detail(shown) if shown == id);
                self.notice = Some(if there {
                    Notice::retry(why, id.clone())
                } else {
                    Notice::error(format!("{}: {why}", self.title_of(id)))
                });
                // A write may have reached the card before its last flush
                // failed, so what is installed is read again.
                context.applications().cached_catalog();
                context.applications().installed();
            }
            DeviceResult::Denied(reason) => {
                self.shop.waiting.clear();
                self.notice = Some(Notice::attention(denied(*reason)));
            }
            _ => {}
        }
        self.next_download(context);
        self.show(context);
        true
    }

    /// Notes which apps have changed since the catalog was last read, for the
    /// owner who has them all.
    pub(super) fn note_versions(&mut self, context: &mut Context) {
        let Some(seen) = &mut self.shop.seen else {
            return;
        };
        let mut changed = false;
        for entry in &self.entries {
            let before = seen.insert(entry.id.clone(), entry.version.clone());
            if before.as_ref() == Some(&entry.version) {
                continue;
            }
            changed = true;
            if before.is_some() {
                self.shop.lately.retain(|id| *id != entry.id);
                self.shop.lately.insert(0, entry.id.clone());
            }
        }
        self.shop.lately.truncate(8);
        if changed {
            let mut kept = format!("{}\n", self.shop.lately.join(" "));
            for (id, version) in seen {
                let _ = writeln!(kept, "{id} {version}");
            }
            context.store().save(SEEN, kept.into_bytes());
        }
    }

    pub(super) fn versions_loaded(&mut self, context: &mut Context, result: StoreResult) {
        // A record that cannot be read is begun again: all it costs is which
        // apps changed before today.
        let value = match result {
            StoreResult::Loaded { value, .. } => value.unwrap_or_default(),
            _ => Vec::new(),
        };
        let kept = String::from_utf8(value).unwrap_or_default();
        let mut lines = kept.lines();
        self.shop.lately = lines
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.shop.seen = Some(
            lines
                .filter_map(|line| line.split_once(' '))
                .map(|(id, version)| (id.to_owned(), version.to_owned()))
                .collect(),
        );
        if !self.entries.is_empty() {
            self.note_versions(context);
            self.show(context);
        }
    }

    /// Another application asked for the page of an app: nothing the owner
    /// opened here before is behind it.
    pub(super) fn forget_trail(&mut self) {
        self.shop.trail.clear();
        self.shop.leaving = None;
        self.shop.entry.close();
    }
}

/// The pictures of the page being drawn, and those the last one had.
struct Pictures {
    kept: BTreeMap<(String, usize, u32), Cut>,
    used: BTreeMap<(String, usize, u32), Cut>,
}

impl Pictures {
    // Keep the crop while the feature is visible, including progress redraws.
    fn photo(&mut self, page: &mut Drawing, area: Part) -> bool {
        let (w, h) = page.pixels_of(area);
        let key = ("frame-photo".to_owned(), usize::MAX, w);
        let cut = self
            .kept
            .remove(&key)
            .filter(|old| old.size == (w, h))
            .or_else(|| {
                let photo = kobo_image::decode_for_panel(
                    include_bytes!("../../../apps/frame/sample-photo.jpg"),
                    false,
                )
                .ok()?
                .cover(w, h)
                .ok()?;
                Some(Cut {
                    size: (w, h),
                    grey: photo.into_planes().0,
                    colour: None,
                })
            });
        let Some(cut) = cut else {
            return false;
        };
        page.art(
            area,
            Art {
                width: w,
                height: h,
                grey: &cut.grey,
                colour: None,
            },
        );
        self.used.insert(key, cut);
        true
    }

    /// Draw a numbered screenshot on the app detail page.
    fn set(&mut self, page: &mut Drawing, part: Part, id: &str, nth: usize) -> bool {
        let Some(shown) = kobo_store_art::of(id) else {
            return false;
        };
        let size = page.pixels_of(part);
        let key = (id.to_owned(), nth, size.0);
        if !self.used.contains_key(&key) {
            let cut = self.kept.remove(&key).or_else(|| {
                let made = shown.screen(nth.checked_sub(1)?, size)?;
                let size = (made.width(), made.height());
                let (grey, colour) = made.into_planes();
                Some(Cut { size, grey, colour })
            });
            let Some(cut) = cut else {
                return false;
            };
            self.used.insert(key.clone(), cut);
        }
        let Some(cut) = self.used.get(&key) else {
            return false;
        };
        page.art(
            part,
            Art {
                width: cut.size.0,
                height: cut.size.1,
                grey: &cut.grey,
                colour: cut.colour.as_deref(),
            },
        );
        true
    }
}

/// The launcher mark identifies the app. Keep screenshots at reading size
/// on its detail page, where a miniature page of type is unnecessary.
fn square(page: &mut Drawing, part: Part, cell: &Cell, art: &mut Pictures) {
    if cell.id == "frame" && art.photo(page, part) {
        page.keep(part);
        return;
    }
    let size = (part.width.min(part.height) * 2 / 3).min(150);
    page.app_mark(
        (
            part.x + (part.width - size) / 2,
            part.y + (part.height - size) / 2,
        ),
        &cell.id,
        cell.glyph,
        size,
        BLACK,
    );
}

/// An app's mark against the left of `part`, where the words above and under
/// it begin as well.
fn mark(page: &mut Drawing, part: Part, cell: &Cell, art: &mut Pictures) {
    if cell.id == "frame" && art.photo(page, part) {
        page.keep(part);
        return;
    }
    page.app_mark((part.x, part.y), &cell.id, cell.glyph, part.height, BLACK);
}

type Links = Vec<(Part, String)>;

fn inks(page: &Drawing) -> Inks {
    Inks {
        bar: accent(page.shows_colour()),
        rest: [204; 3],
        ..Inks::on(WHITE)
    }
}

/// Words cut to a room at a word, with nothing hanging off the end.
fn line(page: &Drawing, words: &str, size: i32, room: i32) -> String {
    page.shortened(words, Letters::Plain, size, room)
}

/// What an app has at its end, in `part`, which is as large as its button.
fn end(page: &mut Drawing, part: Part, end: &End, links: &mut Links) {
    let (words, action) = match end {
        End::Button(words, action) => (*words, action),
        End::Coming(_, _, action) | End::Waits(action) => ("Stop", action),
        End::Says(words) => {
            let right = part.x + part.width;
            page.words_to((right, part.y + 20), words, Letters::Plain, 28, QUIET);
            return;
        }
        End::Tick(ticked, _) => {
            let side = 48;
            let x = part.x + part.width - side;
            let square = Part::new(x, part.y + (part.height - side) / 2, side, side);
            if *ticked {
                page.plate(square, accent(page.shows_colour()));
                page.tick(
                    Part::new(x + 7, square.y + 7, side - 14, side - 14),
                    5,
                    WHITE,
                );
            } else {
                page.frame(square, 3, BLACK);
            }
            return;
        }
    };
    page.button(part, words, 31, None);
    // A finger is larger than the button, and what is around it opens the
    // app, so near it counts as on it.
    let reach = Part::new(part.x - 20, part.y - 14, part.width + 40, part.height + 28);
    links.push((reach, action.clone()));
}

/// How far something is that is on its way, in place of what it is.
fn coming(page: &mut Drawing, (x, y): (i32, i32), room: i32, end: &End) -> bool {
    match end {
        End::Coming(eighths, updating, _) => {
            let words = if *updating { "Updating" } else { "Installing" };
            page.words((x, y), words, Letters::Plain, 28, QUIET);
            let inks = inks(page);
            let bar = Part::new(x, y + 42, room, 8);
            page.bar(bar, eighths * 125, inks);
            true
        }
        End::Waits(_) => {
            page.words((x, y), "Waiting", Letters::Plain, 28, QUIET);
            true
        }
        _ => false,
    }
}

fn category(page: &mut Drawing, part: Part, group: &str, examples: &str, count: usize) {
    let glyph = match group {
        "books" => Glyph::Books,
        "puzzles" => Glyph::Grid,
        "games" => Glyph::ChessWhiteKnight,
        "news" => Glyph::News,
        "habits" => Glyph::Checklist,
        _ => Glyph::Terminal,
    };
    let middle = part.y + part.height / 2;
    let x = EDGE + 118;
    let right = part.width - EDGE;
    page.glyph((EDGE + 10, middle - 36), glyph, 72, BLACK);
    let width = right - x - 124;
    let title = page.shortened(groups::title(group), Letters::Title, 36, width);
    page.words((x, middle - 50), &title, Letters::Title, 36, BLACK);
    let samples = page.shortened(examples, Letters::Plain, 29, width);
    page.words((x, middle + 5), &samples, Letters::Plain, 29, QUIET);
    let number = count.to_string();
    let size = page.width(&number, Letters::Plain, 31);
    page.words(
        (right - 62 - size, middle - 21),
        &number,
        Letters::Plain,
        31,
        QUIET,
    );
    page.glyph((right - 40, middle - 20), Glyph::Next, 40, QUIET);
    page.rule((x, part.y + part.height - 1), right - x);
}

fn empty(
    page: &mut Drawing,
    part: Part,
    icon: Option<Glyph>,
    title: &str,
    action: Option<(&str, &str)>,
    links: &mut Links,
) {
    let center = part.width / 2;
    let above = if icon.is_some() { 128 } else { 0 };
    let below = if action.is_some() { 140 } else { 0 };
    let top = part.y + (part.height - above - 60 - below).max(0) / 3;
    if let Some(icon) = icon {
        page.glyph((center - 44, top), icon, 88, QUIET);
    }
    let text = page.shortened(title, Letters::Title, 46, part.width - 2 * EDGE);
    let width = page.width(&text, Letters::Title, 46);
    page.words(
        (center - width / 2, top + above),
        &text,
        Letters::Title,
        46,
        BLACK,
    );
    if let Some((label, action)) = action {
        let button = Part::new(center - 216, top + above + 106, 432, 94);
        page.button(button, label, 34, None);
        links.push((button, action.to_owned()));
    }
}

/// An app across the page, with its button at the end.
fn desk(page: &mut Drawing, part: Part, cell: &Cell, links: &mut Links) {
    let y = part.y;
    let x = EDGE + 124;
    let right = part.width - EDGE;
    page.rule((EDGE, y), right - EDGE);
    page.app_mark(
        (EDGE + 16, y + (part.height - 72) / 2),
        &cell.id,
        cell.glyph,
        72,
        BLACK,
    );
    page.words(
        (x, y + part.height / 2 - 53),
        &cell.name,
        Letters::Title,
        36,
        BLACK,
    );
    if !coming(page, (x, y + part.height / 2), right - x - 200, &cell.end) {
        let text = line(page, &cell.fact, 28, right - x - 190);
        page.words(
            (x, y + part.height / 2 + 4),
            &text,
            Letters::Plain,
            28,
            BLACK,
        );
    }
    links.push((part, app_action(&cell.id)));
    let button = widened(
        page,
        Part::new(right - GET.0, y + (part.height - GET.1) / 2, GET.0, GET.1),
        &cell.end,
        true,
    );
    end(page, button, &cell.end, links);
}

fn draw(page: &mut Drawing, part: Part, piece: &Piece, art: &mut Pictures, links: &mut Links) {
    let inner = part.width - 2 * EDGE;
    let y = part.y;
    match piece {
        Piece::Category {
            group,
            examples,
            count,
        } => {
            category(page, part, group, examples, *count);
            links.push((part, group_action(group)));
        }
        Piece::Frame(cell) => feature(page, part, cell, art, links),
        Piece::Desk(cell) => desk(page, part, cell, links),
        Piece::Store { search, found } => store_head(page, part, search, *found, links),
        Piece::Tabs { chosen, updates } => tabs(page, y, *chosen, *updates, links),
        Piece::Title {
            words,
            count,
            action,
            quiet,
        } => title(
            page,
            part,
            words,
            count.as_deref(),
            action.as_ref(),
            *quiet,
            links,
        ),
        Piece::Section {
            words,
            more,
            offer: get,
        } => section(page, part, words, more.as_ref(), get.as_ref(), links),
        Piece::Cells(cells) => squares(page, part, cells, art, links),
        Piece::Row { cell, side, ruled } => row(page, part, cell, *side, *ruled, art, links),
        Piece::Empty {
            icon,
            title,
            action,
        } => empty(page, part, *icon, title, *action, links),
        Piece::Line(words) => {
            let words = line(page, words, 28, inner);
            page.words((EDGE, y + 16), &words, Letters::Plain, 28, BLACK);
        }
        Piece::App(whole) => app(page, part, whole, art, links),
        Piece::Screens(id, count) => {
            for nth in 0..*count {
                let at = i32::try_from(nth).unwrap_or(0);
                let screen = Part::new(EDGE + at * (SCREEN.0 + GUTTER), y, SCREEN.0, SCREEN.1);
                if art.set(page, screen, id, nth + 1) {
                    page.frame(screen, 2, EDGES);
                }
            }
        }
        Piece::Said(words) => {
            let (size, leading) = SAID;
            let room = (inner, leading);
            page.lines((EDGE, y), words, Letters::Plain, size, room, 4, BLACK);
        }
        Piece::Known(x, facts) => {
            let (size, leading) = KNOWN;
            let room = (part.width - EDGE - x, leading);
            let mut y = y - 6;
            for fact in facts {
                y = page.lines((*x, y), fact, Letters::Plain, size, room, 8, QUIET) + 16;
            }
        }
        Piece::Others(cells) => others(page, part, cells, art, links),
        Piece::Foot(words) => foot(page, part, words, links),
        Piece::Pager(at, of) => {
            let (back, more) = page.turn(part, *at, *of);
            links.extend(back.map(|part| (part, PREVIOUS.to_owned())));
            links.extend(more.map(|part| (part, NEXT.to_owned())));
        }
        Piece::Choice(says, button) => choice(page, part, says, button, links),
    }
}

/// The top of the Store, with what is looked for in it.
fn feature(page: &mut Drawing, part: Part, cell: &Cell, art: &mut Pictures, links: &mut Links) {
    let side = part.height - 66;
    let top = part.y + 32;
    let area = Part::new(EDGE, top, side * 6 / 5, side);
    if art.photo(page, area) {
        page.keep(area);
    }
    let x = EDGE + area.width + 40;
    let room = part.width - EDGE - x;
    page.words((x, top), &cell.name, Letters::Title, 48, BLACK);
    page.lines(
        (x, top + 77),
        &cell.fact,
        Letters::Plain,
        31,
        (room, 39),
        3,
        BLACK,
    );
    if !coming(page, (x, top + side - 130), room, &cell.end) && side >= 315 {
        page.words(
            (x, top + side - 138),
            "Needs a computer",
            Letters::Plain,
            27,
            QUIET,
        );
    }
    links.push((part, app_action(&cell.id)));
    let button = widened(
        page,
        Part::new(x, top + side - GET.1, GET.0, GET.1),
        &cell.end,
        false,
    );
    end(page, button, &cell.end, links);
    page.rule((EDGE, part.y + part.height - 2), part.width - EDGE * 2);
}

fn store_head(page: &mut Drawing, part: Part, search: &str, found: bool, links: &mut Links) {
    let right = part.width - EDGE;
    if found {
        back(page, "Store", Letters::Title, links);
    } else {
        page.words((EDGE, 20), "Store", Letters::Title, 56, BLACK);
    }
    let field = Part::new(right - 500, 18, 500, 80);
    page.button(field, "", 31, None);
    page.glass(Part::new(field.x + 26, field.y + 22, 36, 36), 4, BLACK);
    let ink = if found { BLACK } else { QUIET };
    let room = 500 - 86 - if found { 84 } else { 24 };
    let words = line(page, search, 31, room);
    page.words(
        (field.x + 86, field.y + 21),
        &words,
        Letters::Plain,
        31,
        ink,
    );
    links.push((
        Part::new(field.x - 10, 0, 510 + EDGE, HEAD),
        FIELD.to_owned(),
    ));
    if found {
        page.glyph((right - 60, field.y + 22), Glyph::Close, 36, BLACK);
        links.push((Part::new(right - 84, 0, 84 + EDGE, HEAD), CLEAR.to_owned()));
    }
}

/// The top of a page opened from the Store.
fn title(
    page: &mut Drawing,
    part: Part,
    words: &str,
    count: Option<&str>,
    action: Option<&(&'static str, String)>,
    quiet: bool,
    links: &mut Links,
) {
    let right = part.width - EDGE;
    let face = if quiet {
        Letters::Reading
    } else {
        Letters::Title
    };
    back(page, words, face, links);
    let mut x = right;
    if let Some((words, action)) = action {
        x -= offer(page, (right, 22), words, action, links) + 32;
    }
    if let Some(count) = count {
        page.words_to((x, 38), count, Letters::Plain, 28, QUIET);
    }
}

/// The heading of a part of the page.
fn section(
    page: &mut Drawing,
    part: Part,
    words: &str,
    more: Option<&(String, String)>,
    get: Option<&(&'static str, String)>,
    links: &mut Links,
) {
    let right = part.width - EDGE;
    let y = part.y;
    page.words((EDGE, y + 14), words, Letters::Title, 40, BLACK);
    let mut x = right;
    if let Some((words, action)) = get {
        x -= offer(page, (right, y + 6), words, action, links) + 32;
    }
    if let Some((words, action)) = more {
        let wide = page.width(words, Letters::Plain, 28);
        page.words_to((x, y + 33), words, Letters::Plain, 28, QUIET);
        let reach = Part::new(x - wide - 24, y - 4, wide + 48, part.height + 4);
        links.push((reach, action.clone()));
    }
}

/// Squares across the page, each with its name and its button under it.
fn squares(page: &mut Drawing, part: Part, cells: &[Cell], art: &mut Pictures, links: &mut Links) {
    let inner = part.width - 2 * EDGE;
    let y = part.y;
    let count = Room::fit(inner + BETWEEN, CELL + BETWEEN, 3);
    let side = (inner - BETWEEN * (count - 1)) / count;
    for (nth, cell) in (0..).zip(cells) {
        let x = EDGE + nth * (side + BETWEEN);
        square(page, Part::new(x, y, side, side), cell, art);
        links.push((Part::new(x, y, side, side + 130), app_action(&cell.id)));
        let name = page.shortened(&cell.name, Letters::Title, 36, side);
        let under = y + side;
        page.words((x, under + 6), &name, Letters::Title, 36, BLACK);
        let button = Part::new(x, under + 132, GET.0, GET.1);
        if !coming(page, (x, under + 54), side, &cell.end) {
            page.lines(
                (x, under + 54),
                &cell.fact,
                Letters::Plain,
                28,
                (side, 36),
                2,
                QUIET,
            );
        }
        let button = if matches!(cell.end, End::Coming(..)) {
            Part {
                y: button.y + 12,
                ..button
            }
        } else {
            button
        };
        let button = widened(page, button, &cell.end, false);
        end(page, button, &cell.end, links);
    }
}

/// Three apps side by side, by picture and name.
fn others(page: &mut Drawing, part: Part, cells: &[Cell], art: &mut Pictures, links: &mut Links) {
    let inner = part.width - 2 * EDGE;
    let y = part.y;
    let wide = inner / 3;
    for (nth, cell) in (0..).zip(cells) {
        let x = EDGE + nth * wide;
        mark(page, Part::new(x, y + 14, 68, 68), cell, art);
        let room = wide - 68 - 24 - 28;
        let size = page.unbroken(&cell.name, Letters::Title, 31, room);
        let rows = page.count(&cell.name, Letters::Title, size, room).min(2);
        let top = y + 48 - rows * size * 62 / 100 - size / 6;
        let leading = size * 124 / 100;
        page.lines(
            (x + 92, top),
            &cell.name,
            Letters::Title,
            size,
            (room, leading),
            2,
            BLACK,
        );
        links.push((Part::new(x, y - 6, wide, 108), app_action(&cell.id)));
    }
}

/// What there is to do about the whole list.
/// What can be asked for under a list: one thing on the left, and one on the
/// right where there are two.
fn foot(page: &mut Drawing, part: Part, words: &[(&'static str, String)], links: &mut Links) {
    let right = part.width - EDGE;
    let inner = part.width - 2 * EDGE;
    let y = part.y;
    page.rule((EDGE, y), inner);
    let half = part.width / 2;
    for (nth, (words, action)) in words.iter().enumerate() {
        if nth == 0 {
            page.words((EDGE, y + 26), words, Letters::Plain, 30, BLACK);
        } else {
            page.words_to((right, y + 26), words, Letters::Plain, 30, BLACK);
        }
        let x = if nth == 0 { 0 } else { half };
        links.push((Part::new(x, y, half, part.height), action.clone()));
    }
}

/// The one tap that gets what is ticked, under what it agrees to.
fn choice(page: &mut Drawing, part: Part, says: &str, button: &str, links: &mut Links) {
    let inner = part.width - 2 * EDGE;
    let y = part.y;
    page.rule((EDGE, y), inner);
    let words = line(page, says, 28, inner);
    page.words((EDGE, y + 18), &words, Letters::Plain, 28, BLACK);
    let place = Part::new(EDGE, y + 70, inner, 88);
    if button.is_empty() {
        page.button_off(place, "Get apps", 33);
    } else {
        let ground = accent(page.shows_colour());
        page.button(place, button, 33, Some(ground));
        links.push((place, GET_CHOSEN.to_owned()));
    }
}

/// The way back, on the name of the page.
fn back(page: &mut Drawing, words: &str, face: Letters, links: &mut Links) {
    page.glyph((EDGE - 14, 26), Glyph::Previous, 56, BLACK);
    let size = if face == Letters::Title { 56 } else { 40 };
    let top = if face == Letters::Title { 12 } else { 22 };
    page.words((EDGE + 54, top), words, face, size, BLACK);
    let wide = page.width(words, face, size) + EDGE + 54 + 20;
    links.push((Part::new(0, 0, wide, HEAD - 8), LEAVE.to_owned()));
}

/// A button for a whole list, up against the right edge. Says how wide it is.
fn offer(
    page: &mut Drawing,
    (right, y): (i32, i32),
    words: &str,
    action: &str,
    links: &mut Links,
) -> i32 {
    let wide = page.width(words, Letters::Plain, 29) + 52;
    let part = Part::new(right - wide, y, wide, 64);
    page.button(part, words, 29, None);
    let reach = Part::new(part.x - 14, y - 12, wide + 14 + EDGE, 88);
    links.push((reach, action.to_owned()));
    wide
}

fn tabs(page: &mut Drawing, y: i32, chosen: Filter, updates: usize, links: &mut Links) {
    let right = page.across() - EDGE;
    page.fill(Part::new(EDGE, y + TABS - 4, right - EDGE, 2), [153; 3]);
    let updates = if updates == 0 {
        "Updates".to_owned()
    } else {
        format!("Updates ({updates})")
    };
    let tabs = [
        (Filter::All, "Discover".to_owned()),
        (Filter::Categories, "Categories".to_owned()),
        (Filter::Every, "All apps".to_owned()),
        (Filter::Installed, "Installed".to_owned()),
        (Filter::Updates, updates),
    ];
    let mut x = EDGE;
    let total = tabs
        .iter()
        .map(|(_, words)| page.width(words, Letters::Plain, 30))
        .sum::<i32>();
    let gap = ((right - EDGE - total) / 4).clamp(16, 48);
    for (filter, words) in tabs {
        let wide = page.width(&words, Letters::Plain, 30);
        let here = filter == chosen;
        page.words(
            (x, y + 8),
            &words,
            Letters::Plain,
            30,
            if here { BLACK } else { QUIET },
        );
        if here {
            page.fill(
                Part::new(x, y + TABS - 10, wide, 8),
                accent(page.shows_colour()),
            );
        }
        let reach = Part::new(x - gap / 2, y - 6, wide + gap, TABS + 12);
        links.push((reach, filter.action().to_owned()));
        x += wide + gap;
    }
}

/// A button as wide as what it says. `ends` keeps its right edge in place.
fn widened(page: &Drawing, part: Part, end: &End, ends: bool) -> Part {
    let End::Button(words, _) = end else {
        return part;
    };
    let wide = (page.width(words, Letters::Plain, 31) + 48).max(part.width);
    let x = if ends {
        part.x + part.width - wide
    } else {
        part.x
    };
    Part {
        x,
        width: wide,
        ..part
    }
}

fn row(
    page: &mut Drawing,
    part: Part,
    cell: &Cell,
    side: i32,
    ruled: bool,
    art: &mut Pictures,
    links: &mut Links,
) {
    let right = part.width - EDGE;
    let picture = Part::new(EDGE, part.y + (part.height - side) / 2, side, side);
    square(page, picture, cell, art);
    let x = EDGE + side + 28;
    if ruled {
        page.rule((x, part.y), right - x);
    }
    let button = Part::new(
        right - GET.0,
        part.y + (part.height - GET.1) / 2,
        GET.0,
        GET.1,
    );
    let button = widened(page, button, &cell.end, true);
    let taken = match &cell.end {
        End::Says(words) => page.width(words, Letters::Plain, 28),
        End::Tick(..) => 48,
        _ => button.width,
    };
    let room = right - taken - 28 - x;
    let most = if side == LARGE { 2 } else { 1 };
    let rows = page
        .count(&cell.fact, Letters::Plain, 28, room)
        .clamp(1, most);
    let rows = if matches!(cell.end, End::Coming(..) | End::Waits(_)) {
        1
    } else {
        rows
    };
    // The bar goes under the words, so they make room for it.
    let bar = if matches!(cell.end, End::Coming(..)) {
        12
    } else {
        0
    };
    let top = part.y + (part.height - 44 - 36 * rows - bar) / 2 - 2;
    let name = page.shortened(&cell.name, Letters::Title, 36, room);
    page.words((x, top), &name, Letters::Title, 36, BLACK);
    if !coming(page, (x, top + 48), room, &cell.end) {
        if most == 1 {
            let fact = line(page, &cell.fact, 28, room);
            page.words((x, top + 48), &fact, Letters::Plain, 28, QUIET);
        } else {
            page.lines(
                (x, top + 48),
                &cell.fact,
                Letters::Plain,
                28,
                (room, 36),
                2,
                QUIET,
            );
        }
    }
    let whole = Part::new(0, part.y, part.width, part.height);
    if let End::Tick(_, action) = &cell.end {
        links.push((whole, action.clone()));
    } else {
        links.push((whole, app_action(&cell.id)));
    }
    end(page, button, &cell.end, links);
}

/// How many units `words` take set in `size`, in at most `most` lines.
fn tall(room: Room, words: &str, (size, leading): (i32, i32), wide: i32, most: i32) -> i32 {
    // Any page as wide measures the same, and this one is never shown.
    let strip = Room { height: 1, ..room };
    let lines = Drawing::new(strip, false)
        .map_or(most, |page| page.count(words, Letters::Plain, size, wide));
    lines.clamp(1, most) * leading
}

/// The top of an app's page: its mark and its name, with what there is to do
/// at the end of the row as in every list of the Store.
fn app(page: &mut Drawing, part: Part, whole: &Whole, art: &mut Pictures, links: &mut Links) {
    let right = part.width - EDGE;
    let middle = part.y + part.height / 2;
    mark(
        page,
        Part::new(EDGE, middle - 60, 120, 120),
        &whole.cell,
        art,
    );
    let x = EDGE + 120 + 36;
    let mut end_at = right;
    let on_its_way = matches!(whole.cell.end, End::Coming(..) | End::Waits(_));
    if on_its_way {
        end_at -= GET.0;
        let stop = Part::new(end_at, middle - GET.1 / 2, GET.0, GET.1);
        end(page, stop, &whole.cell.end, links);
    } else if whole.buttons.is_empty() {
        end_at = page.words_to(
            (right, middle - 20),
            whole.instead,
            Letters::Plain,
            31,
            QUIET,
        );
    }
    if !on_its_way {
        // From the right, so that the one thing to do is at the very end.
        for (nth, (words, action)) in whole.buttons.iter().enumerate() {
            let wide = (page.width(words, Letters::Plain, 33) + 64).max(150);
            end_at -= wide;
            let button = Part::new(end_at, middle - 40, wide, 80);
            let ground = (nth == 0).then(|| accent(page.shows_colour()));
            page.button(button, words, 33, ground);
            links.push((button, action.clone()));
            end_at -= 20;
        }
    }
    let room = end_at - 20 - x;
    let name = &whole.cell.name;
    let size = page.unbroken(name, Letters::Title, 50, room);
    // One that takes two lines has them closer and smaller, so that the row
    // stays as high.
    let size = if page.count(name, Letters::Title, size, room) > 1 {
        size.min(40)
    } else {
        size
    };
    let leading = size * 120 / 100;
    let deep = page.count(name, Letters::Title, size, room).min(2);
    let y = middle - (deep * leading + 42) / 2 - 4;
    let under = page.lines(
        (x, y),
        name,
        Letters::Title,
        size,
        (room, leading),
        2,
        BLACK,
    ) + 10;
    if !coming(page, (x, under), room, &whole.cell.end) {
        let words = line(page, &whole.version, 28, room);
        page.words((x, under), &words, Letters::Plain, 28, QUIET);
    }
}
