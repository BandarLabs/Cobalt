//! The framework launcher.
//!
//! This is deliberately an ordinary application written against `kobo-sdk`.
//! It gets no privileged drawing path, no private widgets and no hardware
//! access the counter example could not also ask for. The only thing that will
//! eventually distinguish it is a permission to enumerate and start other
//! applications. If the launcher cannot be expressed with the public SDK, the
//! SDK is not good enough yet, so keeping it honest here is the point.
//!
//! Returning to the stock reader is a first-class, always-visible destination
//! rather than something hidden in a menu. The reader is not an application and
//! cannot be one: it owns the framebuffer, input, power and Wi-Fi while it
//! runs, and its lifecycle belongs to vendor init. Showing it again means
//! ending this session and restarting it. Making that the most obvious control
//! on the screen also makes it the most exercised path in the system, which is
//! exactly where the reliability is wanted.

use kobo_sdk::on_home::{self, Newer};
use kobo_sdk::places::{BROWSER, GET_BROWSER};
use kobo_sdk::{
    action_id, ActionId, AppInfo, Capability, Context, DeviceIdentity, DeviceRequest, DeviceResult,
    Drawing, Glyph, KoboApp, PictureHandle, PictureLink, Place, Room, ScreenBuilder, StoreResult,
    Tile, TilePicture, TileShape,
};
use std::collections::BTreeMap;
use std::process::ExitCode;

mod browse;
mod held;
mod landing;
mod left;
mod notices;
use kobo_bundles::{groups, welcome};
#[cfg(test)]
mod landing_tests;
#[cfg(test)]
mod welcome_tests;
mod whats_new;

/// One entry in the launcher.
///
/// `name` is the action identity and is never shown; `title` is shown and is
/// never used for identity. Keeping those apart means renaming a label cannot
/// silently change what a tap does.
struct Entry {
    name: &'static str,
    /// What the splash calls it. May be as long as it needs to be.
    title: &'static str,
    /// What the tile calls it. A cell is about 25 millimetres wide, so a name
    /// longer than a couple of words is ellipsised into something nobody can
    /// read; a separate short form is more honest than trimming the real one.
    label: &'static str,
    summary: &'static str,
    /// What starting it costs the device, in one sentence. A launcher that
    /// starts something without saying what it will reach for is asking the
    /// owner to find out afterwards. Said on the splash, under the name,
    /// while it starts -- which is the last moment it is still useful.
    needs: &'static str,
    glyph: Glyph,
    /// Reached from the bar at the foot of every page rather than from a tile.
    ///
    /// Settings and Books each have a tab there. A tile as well was a second
    /// door to the same room, and it spent two of the first page's places on
    /// things the owner could already reach without turning a page.
    on_tab_bar: bool,
}

/// Where Settings sits in [`ENTRIES`].
///
/// Named because a navigation destination starts it by position, and a bare
/// index in that code says nothing about which application it will run.
const SETTINGS: usize = 0;
/// Where Books sits in [`ENTRIES`].
///
/// The Books tab is a launch, not a view this application draws. A missing
/// handler left the tab on the bar as a control that answered with nothing.
const BOOKS: usize = 1;
/// Where the Store sits in [`ENTRIES`].
const STORE: usize = 2;

/// Where the names of the applications last opened are kept, newest first,
/// one to a line.
const RECENT: &str = "recent";

/// How many of those names are kept.
///
/// Two pages of a Clara's grid. The order past that is the catalogue's own,
/// and a list that grew with every application ever opened would be read and
/// written whole on each launch for the sake of tiles nobody is looking for.
const RECENT_KEPT: usize = 18;

/// How often each application was opened, one to a line, the count first.
/// None for one that was chosen at the first start and not opened since.
const OPENED: &str = "opened";
/// The apps of the Store that Home has met, one to a line after how often it
/// was shown while new.
const MET: &str = "met-apps";
/// How many times a new app is shown as one.
const NEW_FOR: u8 = 3;

/// How many openings make an application the one opened most. Once is only
/// the one opened.
const OPENED_MOST: u32 = 2;

/// The home page's picture. The welcome's begin at a hundred.
const LANDING: PictureHandle = PictureHandle(50);

const ENTRIES: &[Entry] = &[
    Entry {
        name: "settings",
        title: "Settings",
        label: "Settings",
        summary: "Adjust display and sleep settings.",
        needs: "Manages Wi-Fi and Bluetooth.",
        glyph: Glyph::Settings,
        on_tab_bar: true,
    },
    Entry {
        name: "books",
        title: "Books",
        label: "Books",
        summary: "Open your library.",
        needs: "Reads books without changing the files.",
        glyph: Glyph::Book,
        on_tab_bar: true,
    },
    Entry {
        name: "store",
        title: "Store",
        label: "Store",
        summary: "Install, update or remove apps.",
        needs: "Uses Wi-Fi to refresh Cobalt's signed GitHub app catalog.",
        glyph: Glyph::Download,
        on_tab_bar: false,
    },
    Entry {
        name: "terminal",
        title: "Terminal",
        label: "Terminal",
        summary: "Open a shell.",
        needs: "Runs commands on this device. File changes can survive a reboot.",
        glyph: Glyph::Terminal,
        on_tab_bar: false,
    },
];

#[derive(Default)]
enum View {
    #[default]
    Home,
    /// A tile was tapped and the runtime has been asked to start it. The
    /// screen says so, because the panel is slow enough that a tap with no
    /// visible answer reads as a tap that was missed.
    Starting(usize),
    /// The welcome a new owner sees once, before the grid.
    Welcome,
    /// The Notifications list, on this page, perhaps asking whether to clear
    /// it.
    Notices { page: usize, asking: bool },
}

/// The action a tile carries.
///
/// Distinct from the entry name on purpose, so that the identity which starts
/// an application and the identity which merely describes it can never be
/// confused by a rename.
fn opening(name: &str) -> String {
    format!("open-{name}")
}

#[derive(Default)]
struct Startup {
    catalogue: bool,
    order: bool,
    start_page: bool,
}

/// The key that says the welcome has been seen or skipped.
const WELCOMED: &str = "welcome";
const START_PAGE: &str = "start-page";

/// Working out whether this is somebody's first look at Cobalt.
///
/// An owner who has opened an app has an order of recent apps, so every
/// start but the first few is settled by the one key the launcher reads
/// anyway. Only a reader without one is asked the rest, one key at a time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Newcomer {
    #[default]
    Unsettled,
    /// No recent apps. Asked whether the welcome was already seen.
    AskedWelcomed,
    /// Nor that. Asked whether an earlier release's notes were put away,
    /// which only somebody who has used Cobalt before can have done.
    AskedNotes,
    Settled,
}

/// Whether this launcher has gone to the network for the list of apps.
///
/// Only where none was ever kept: a page that offers nothing is no home for
/// somebody new, and any other reader has the list the Store left.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Fetched {
    #[default]
    No,
    Asked,
    Failed,
}

/// A picture of something Home shows.
#[derive(Clone, Debug)]
struct Cover {
    width: u32,
    height: u32,
    grey: Vec<u8>,
    colour: Option<Vec<u8>>,
}

impl From<kobo_image::Picture> for Cover {
    fn from(picture: kobo_image::Picture) -> Self {
        let (width, height) = (picture.width(), picture.height());
        let (grey, colour) = picture.into_planes();
        Self {
            width,
            height,
            grey,
            colour,
        }
    }
}

/// A page already in the runtime's hands.
struct Drawn {
    page: landing::Page,
    size: Room,
    picture: TilePicture,
    links: Vec<PictureLink>,
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
struct Launcher {
    startup: Option<Startup>,
    view: View,
    /// Which page of entries is showing.
    ///
    /// Held rather than derived, because the catalogue is longer than one
    /// panel and nothing here scrolls: the list is turned like a page.
    page: usize,
    /// The last entry handed the panel, if any.
    ///
    /// Leaving an application no longer stops it -- the brief keeps fetching
    /// and the terminal keeps its shell -- so the one the owner most recently
    /// opened is, as far as this launcher can honestly say, still running
    /// behind it. Marked on its tile rather than claimed in words, because the
    /// launcher has no telemetry to say more than "you left this open".
    working: Option<usize>,
    /// The applications opened from a tile, newest first, by name.
    ///
    /// What the owner was last in is what they most often want next, and the
    /// ones opened lately are the ones still running behind this screen. Kept
    /// by name because the catalogue changes under it: an application that
    /// was removed simply has no tile to bring forward.
    recent: Vec<String>,
    /// Store-installed applications discovered from verified manifests.
    installed: Vec<AppInfo>,
    /// Compatible updates in the last signed catalog for this channel.
    updates: usize,
    /// Wait for the first grid before reading the cache, including on a
    /// new reader, where the welcome can install apps before we get there.
    check_updates: bool,
    /// Runtime-owned model and version facts, absent until the daemon replies.
    identity: Option<DeviceIdentity>,
    /// The runtime's notices, absent until it sends them. Absent also means
    /// a runtime that keeps none, so no bell is drawn and nothing about
    /// notices is ever asked of it.
    notices: Option<kobo_sdk::NoticeList>,
    /// What was new when the owner opened the list, marked as new for the
    /// rest of that visit though the runtime has been told it was seen.
    fresh: Vec<u64>,
    /// Why the last row tapped could not be opened, said over the list.
    notice_trouble: Option<&'static str>,
    /// The notes this installation was built with and the version it is.
    release: whats_new::Release,
    /// The notes the owner has yet to put away, once the store has said
    /// they were not seen. Held rather than drawn at once because only the
    /// grid carries the sheet: an answer that arrives while something is
    /// starting waits for the grid to come back.
    unseen: Option<whats_new::Notes>,
    /// Whether the screen last sent carries the sheet. Notes can be owed
    /// and not showing: over another screen, or at a text size that leaves
    /// no room for them between the bars. Only a sheet that is up can be
    /// put away, and only putting it away says the notes were seen.
    sheet_up: bool,
    newcomer: Newcomer,
    books_first: bool,
    /// How often each application was opened, by name.
    counts: BTreeMap<String, u32>,
    /// The last signed catalog, for what could still be installed.
    catalog: Vec<AppInfo>,
    /// Whether the catalog was asked for over the network, and refused.
    fetched: Fetched,
    /// A new number each time home comes to the front, so the app it shows
    /// from the Store is seldom the same twice running.
    turn: u64,
    /// How many times home came back to the front since Cobalt was started.
    returns: u32,
    /// Whether the app it shows was put away, which lasts until Cobalt is
    /// next started.
    banner_closed: bool,
    /// A newer Cobalt, once the runtime has said there is one.
    newer: Option<Newer>,
    /// The Store's apps and how often each was shown while it was new. None
    /// until it is read, and an app shown [`NEW_FOR`] times is new no more.
    met: Option<BTreeMap<String, u8>>,
    /// The app the large place is showing.
    showing: Option<String>,
    /// The home page as it was last drawn, and what of it can be tapped.
    drawn: Option<Drawn>,
    /// What there is to go back to in Books and Audiobooks.
    left: left::Left,
    /// The app a finger was held on. See [`held`].
    held: held::Held,
    /// Whether Home is asking if Browse should be fetched. See [`browse`].
    asks_for_browse: bool,
    #[cfg(test)]
    drawn_in_tests: bool,
    /// The welcome, while it is showing.
    welcome: Option<Box<welcome::Welcome>>,
}

impl Launcher {
    fn show(&mut self, context: &mut Context) {
        // The first tappable grid must already have its final order. Wait
        // for the app list, recent order and choice of start page.
        if let Some(startup) = &self.startup {
            if !startup.catalogue || !startup.order || !startup.start_page {
                return;
            }
            // A page that said something else first would be drawn twice.
            if self.draws_home(context) && !self.left.is_here() {
                return;
            }
            self.startup = None;
            if self.books_first && matches!(self.view, View::Home) && self.unseen.is_none() {
                self.open_books(context);
                return;
            }
        }
        let screen = match self.view {
            View::Home => self.home(context),
            View::Starting(index) => self.starting(index),
            View::Welcome => match &mut self.welcome {
                Some(welcome) => {
                    #[cfg(test)]
                    if !self.drawn_in_tests {
                        welcome.lay_out();
                    }
                    welcome.screen(context)
                }
                None => self.home(context),
            },
            View::Notices { page, asking } => notices::screen(
                context,
                self.notices
                    .as_ref()
                    .unwrap_or(&kobo_sdk::NoticeList::default()),
                &self.fresh,
                page,
                asking,
                self.notice_trouble,
            ),
        };
        // An app's menu is over Home the same way and closes the same way. It
        // was once taken for the sheet, and its cross did nothing.
        self.sheet_up = matches!(self.view, View::Home)
            && screen.overlay.is_some()
            && !self.held.is_up()
            && !self.asks_for_browse;
        context.set_screen(screen);
        if self.check_updates && matches!(self.view, View::Home) {
            self.check_updates = false;
            context.applications().cached_catalog();
        }
    }

    /// The entries on each page, for the panel this is actually running on.
    ///
    /// App icons need less height than a square illustration. Use a generous
    /// 20 mm pitch, including the caption, with the pager and both bars reserved.
    /// Keep the regular grid at larger text sizes and in landscape.
    fn pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let tiles = self.tiles();
        let metrics = context.metrics();
        let pages = if metrics.height > metrics.width && metrics.text_scale.percent() <= 100 {
            let height = metrics.prose_area(true, true).height
                - metrics.status_band_height()
                - metrics.page_position_band();
            let rows = usize::try_from(height / metrics.tenth_mm(200).max(1))
                .unwrap_or(1)
                .max(1);
            let columns =
                metrics.grid_columns_for_width(TileShape::Square, metrics.content_width());
            let count = (columns * rows).clamp(1, kobo_sdk::MAX_ROWS);
            tiles
                .chunks(count)
                .map(<[usize]>::to_vec)
                .collect::<Vec<_>>()
        } else {
            context
                .paginate_tiles(tiles.len(), TileShape::Square, true)
                .into_iter()
                .map(|page| page.into_iter().map(|place| tiles[place]).collect())
                .collect()
        };
        if pages.is_empty() {
            vec![Vec::new()]
        } else {
            pages
        }
    }

    /// The entries that get a tile, in the order they are drawn.
    ///
    /// The ones opened lately come first, newest first, and the rest follow
    /// in the catalogue's order. A reader nobody has opened anything on shows
    /// the catalogue exactly as it always was. Only the order changes: the
    /// grid, its cells and its captions are the same for any order, so a
    /// tile coming forward moves nothing else on the screen.
    fn tiles(&self) -> Vec<usize> {
        let mut tiles: Vec<usize> = (0..self.entry_count())
            .filter(|&index| ENTRIES.get(index).is_none_or(|entry| !entry.on_tab_bar))
            // Browse is on the bar, and audiobooks are a part of Library.
            .filter(|&index| !matches!(self.entry_name(index), "audiobook" | BROWSER))
            .collect();
        let place = |index: usize| {
            let name = self.entry_name(index);
            self.recent
                .iter()
                .position(|recent| recent == name)
                .unwrap_or(usize::MAX)
        };
        // Stable, so everything never opened keeps the catalogue's order.
        tiles.sort_by_key(|&index| place(index));
        tiles
    }

    /// The name an entry is started by, without building the rest of it.
    fn entry_name(&self, index: usize) -> &str {
        ENTRIES.get(index).map_or_else(
            || self.installed[index - ENTRIES.len()].id.as_str(),
            |entry| entry.name,
        )
    }

    /// Puts an application at the head of the ones opened lately.
    ///
    /// Returns whether the list changed, so opening the same application
    /// twice running writes nothing.
    fn opened(&mut self, name: &str) -> bool {
        if self.recent.first().is_some_and(|first| first == name) {
            return false;
        }
        self.recent.retain(|recent| recent != name);
        self.recent.insert(0, name.to_owned());
        self.recent.truncate(RECENT_KEPT);
        true
    }

    fn app_grid(&self, screen: ScreenBuilder, entries: Vec<(DisplayEntry, bool)>) -> ScreenBuilder {
        screen.tile_grid(
            TileShape::Square,
            entries.into_iter().map(|(entry, busy)| {
                let badge = entry.name == "store" && self.updates > 0;
                let holding = action_id(&held::holding(&entry.name));
                (
                    opening(&entry.name),
                    entry.label,
                    entry.glyph,
                    // Every tile carries a caption line, blank but for the
                    // one left running. A grid reserves the line for all its
                    // tiles once any has one, so a caption that came and went
                    // moved the whole grid each time an app was left open.
                    move |tile: Tile| {
                        let tile = tile
                            .with_caption(if busy { "Resume" } else { " " })
                            .with_menu(holding);
                        if badge {
                            tile.with_badge(self.updates.to_string())
                        } else {
                            tile
                        }
                    },
                )
            }),
        )
    }

    /// The home screen: a compact resume target followed by app icons.
    ///
    /// Tiles rather than rows, which is a reversal. Rows were chosen because a
    /// tile said only three words while a row also carried the summary; the
    /// answer to that is not a denser row but a second screen. A phone home
    /// screen shows an icon and a name and costs a tap to learn more, and it
    /// is the arrangement every reader already knows. What the grid buys is
    /// that the catalogue is recognisable at a glance instead of read.
    ///
    /// A tap starts the application. There used to be a screen in between,
    /// carrying the description and a pair of buttons, so that a brush against
    /// the grid could not cost half a minute of an application starting; in
    /// practice it cost a deliberate tap every single time and taught nobody
    /// anything they had not learnt on the first. What it was protecting
    /// against is now handled where it belongs: the splash names what is
    /// starting and carries the way back, so a mistaken tap is one tap to
    /// undo.
    fn home(&mut self, context: &mut Context) -> kobo_sdk::Screen {
        if let Some(screen) = self.drawn_home(context) {
            return screen;
        }
        // Home is every application on the device, paged the way the drawer
        // is. It used to be a short row of six with the wordmark set as
        // display type above it, which spent the top eighth of the panel on
        // our own name and then hid most of what the reader came here to
        // open. The name now sits in the running head at the same size every
        // other screen titles itself with, because a launcher's subject is
        // the applications, not the launcher.
        let pages = self.pages(context);
        self.page = self.page.min(pages.len() - 1);
        let page = self.page;
        let page_count = u16::try_from(pages.len()).unwrap_or(u16::MAX);
        let page_number = u16::try_from(page.saturating_add(1)).unwrap_or(u16::MAX);
        let entries = pages[page]
            .iter()
            .map(|&index| (self.entry(index), self.working == Some(index)))
            .collect();
        // "1 of 5" and its arrows say where the reader is and how to turn.
        // A rail down the side said the first again and narrowed the grid.
        let mut screen = ScreenBuilder::new("launcher").top_bar("Cobalt");
        // The bell first, so it holds the trailing edge, and the count of new
        // ones beside it, so the place the owner looks never moves.
        if let Some(list) = &self.notices {
            // Leave one of the two controls for changing the start page.
            let unread = notices::unread_label(list);
            if !self.books_first || unread.is_none() {
                screen = screen.top_bar_glyph(notices::OPEN_LIST, "Notifications", Glyph::Bell);
            }
            if let Some(label) = unread {
                screen = screen.top_bar_action(notices::OPEN_LIST, label);
            }
        }
        if self.books_first {
            screen = screen.top_bar_action("start-apps", "Start with Apps");
        }
        let screen = self
            .app_grid(screen, entries)
            .page_turns("previous", "next")
            .page_position(page_number, page_count)
            .places(Place::Home);
        self.with_notes(context, screen)
    }

    fn with_notes(&self, context: &Context, screen: ScreenBuilder) -> kobo_sdk::Screen {
        let screen = self.under_browse(self.under_held(screen));
        if self.asks_for_browse {
            // One question at a time. The notes are still owed after it.
            return screen.build();
        }
        // The sheet goes on last, after everything that takes an identifier,
        // so the screen under it is node for node the screen without it and
        // nothing that addresses the grid by position has to know about it.
        self.unseen
            .as_ref()
            .and_then(|notes| whats_new::over(&screen, notes, &context.metrics()))
            .unwrap_or_else(|| screen.build())
    }

    /// Whether home is the drawn page just now.
    #[cfg_attr(not(test), allow(clippy::unused_self))]
    fn draws_home(&self, context: &Context) -> bool {
        #[cfg(test)]
        if !self.drawn_in_tests {
            return false;
        }
        context.draws_pages()
    }

    /// The home page drawn whole. See [`landing`].
    fn drawn_home(&mut self, context: &mut Context) -> Option<kobo_sdk::Screen> {
        if !self.draws_home(context) {
            return None;
        }
        let (size, pages) = self.landing_pages(context);
        self.page = self.page.min(pages.len() - 1);
        let page_count = pages.len();
        let page = pages.into_iter().nth(self.page)?;
        let held = self
            .drawn
            .take()
            .filter(|held| held.page == page && held.size == size);
        let drawn = if let Some(held) = held {
            held
        } else {
            let mut on = Drawing::new(size, context.panel_shows_colour())?;
            let places = landing::draw(&mut on, &page, &self.left.covers);
            let turning = on.turning();
            let made = on.finish()?;
            let (width, height) = (made.width(), made.height());
            let (grey, rgb) = made.into_planes();
            let picture = context.put_picture_shown(LANDING, width, height, grey, rgb)?;
            Drawn {
                links: turning
                    .into_iter()
                    .chain(landing::links(size, &places))
                    .chain([PictureLink {
                        action: ActionId::PICTURE_HOLD,
                        x: 0,
                        y: 0,
                        width: size.width,
                        height: size.height,
                    }])
                    .collect(),
                page,
                size,
                picture,
            }
        };
        let mut screen = ScreenBuilder::new("launcher")
            .full_bleed_picture(drawn.picture, 500)
            .picture_links(drawn.links.clone());
        self.drawn = Some(drawn);
        if page_count > 1 {
            screen = screen.page_turns("previous", "next");
        }
        let screen = screen.places(Place::Home);
        Some(self.with_notes(context, screen))
    }

    /// Home, and the pages of every app after it, with how many pixels a page
    /// has.
    fn landing_pages(&mut self, context: &Context) -> (Room, Vec<landing::Page>) {
        let tiles = self.tiles();
        let app = self.lead(&tiles);
        let installed: Vec<String> = self.installed.iter().map(|app| app.id.clone()).collect();
        let mut others =
            self.left
                .others(context.panel_shows_colour(), context.plays_audio(), |id| {
                    installed.iter().any(|here| here == id)
                });
        // The book being read, or else the app last used. Only somebody who
        // has done neither is shown what there is to begin with.
        let first = if let Some(book) = self.left.going() {
            landing::First::Book(book)
        } else if let Some(news) = self.news() {
            landing::First::News(news)
        } else if app.fact.is_empty() || app.name == ENTRIES[STORE].name {
            landing::First::Book(others.remove(0))
        } else {
            landing::First::App(app)
        };
        let size = landing_size(context);
        others.truncate(landing::beside(size.across));

        let led = match &first {
            landing::First::App(app) => Some(app.name.as_str()),
            landing::First::Book(_) | landing::First::News(_) => None,
        };
        let mut all: Vec<landing::Tile> = tiles
            .into_iter()
            .map(|index| self.entry(index))
            .map(|entry| {
                let store = entry.name == ENTRIES[STORE].name && self.updates > 0;
                landing::Tile {
                    badge: store.then(|| self.updates.to_string()),
                    glyph: entry.glyph,
                    name: entry.name,
                    label: entry.label,
                }
            })
            .collect();
        // The Store keeps one place, whatever was opened last,
        // and what nobody but a tinkerer needs comes after the rest.
        let used = |name: &str| self.recent.iter().any(|recent| recent == name);
        let mut home: Vec<landing::Tile> = all
            .iter()
            .filter(|tile| Some(tile.name.as_str()) != led)
            .cloned()
            .collect();
        home.sort_by_key(|tile| match tile.name.as_str() {
            "store" => 0,
            "terminal" if !used("terminal") => 3,
            _ => 2,
        });
        all.sort_by_key(|tile| tile.label.to_lowercase());

        let here = |id: &str| self.is_here(id);
        // Somebody with no apps yet has the groups to choose from. After
        // that an app of the store's is shown now and then, not every time.
        // Nor where the large place has the Store's apps in it already.
        let shows = !self.installed.is_empty()
            && !self.banner_closed
            && self.returns % 3 == 2
            && self.left.going().is_some();
        let update = self
            .newer
            .as_ref()
            .filter(|_| matches!(first, landing::First::Book(_)));
        let foot = if self.books_first {
            landing::Foot::StartHere
        } else if let Some(newer) = update {
            landing::Foot::Update(landing::News::cobalt(newer))
        } else if self.fetched == Fetched::Failed && self.catalog.is_empty() {
            landing::Foot::Unreachable
        } else {
            shows
                .then(|| landing::to_show(&self.catalog, here, self.turn))
                .flatten()
                .map_or(landing::Foot::Nothing, |app| {
                    landing::Foot::App(app.clone())
                })
        };
        let groups = landing::groups_to_get(here, &self.catalog);
        // Two columns are left before a group either way, and the way to
        // every app is of more use there than a terminal nobody has opened.
        if !groups.is_empty() && home.len() % 2 == 0 && !used("terminal") {
            home.retain(|tile| tile.name != "terminal");
        }
        let units = (size.across, size.down());
        let mut pages = vec![landing::Page::Home {
            bell: self.notices.is_some(),
            new: self.unread(),
            first,
            beside: others,
            items: landing::grid(home, groups, units, foot != landing::Foot::Nothing),
            foot,
        }];
        let every = landing::every_app(all, units.0, units.1);
        let last = every.len();
        pages.extend(
            every
                .into_iter()
                .enumerate()
                .map(|(nth, sections)| landing::Page::Apps {
                    sections,
                    at: nth,
                    of: last,
                }),
        );
        (size, pages)
    }

    /// What there is to get, when it is its turn for the large place: a newer
    /// Cobalt until it is seen to, and an app from the Store two times out of
    /// three. New ones go first, and otherwise any may come up.
    fn news(&mut self) -> Option<landing::News> {
        self.showing = None;
        if let Some(newer) = &self.newer {
            return Some(landing::News::cobalt(newer));
        }
        if self.installed.is_empty() || self.returns % 3 == 0 {
            return None;
        }
        let here = |id: &str| self.is_here(id);
        let new = self.met.as_ref().and_then(|met| {
            self.catalog.iter().find(|app| {
                landing::could_show(app, here) && met.get(&app.id).is_none_or(|&n| n < NEW_FOR)
            })
        });
        let app = new.or_else(|| landing::to_show(&self.catalog, here, self.turn))?;
        let news = landing::News::app(app, new.is_some());
        self.showing = Some(app.id.clone());
        Some(news)
    }

    /// Counts the showing of a new app, and takes a first look at the whole
    /// Store as nothing new: to somebody who just arrived all of it is.
    fn meet(&mut self, context: &mut Context) {
        let Some(met) = &mut self.met else { return };
        let before = met.clone();
        if met.is_empty() {
            met.extend(self.catalog.iter().map(|app| (app.id.clone(), NEW_FOR)));
        }
        if let Some(shown) = self.showing.take() {
            let times = met.entry(shown).or_default();
            *times = times.saturating_add(1).min(NEW_FOR);
        }
        if *met != before {
            let kept = met.iter().fold(String::new(), |kept, (id, times)| {
                kept + &format!("{times} {id}\n")
            });
            context.store().save(MET, kept);
        }
    }

    /// What the bell says beside it, or nothing when all has been read.
    fn unread(&self) -> Option<String> {
        match self
            .notices
            .as_ref()
            .map_or(0, kobo_sdk::NoticeList::unread)
        {
            0 => None,
            count if count > 9 => Some("9+".to_owned()),
            count => Some(count.to_string()),
        }
    }

    /// What the large place on Home goes by: whether an update is waiting,
    /// and which apps it has already told the owner about.
    fn on_news(&mut self, context: &mut Context, key: &str, result: &StoreResult) {
        let kept = match result {
            StoreResult::Loaded { value, .. } => value.as_deref(),
            _ => None,
        };
        if key == MET {
            self.met = Some(met(kept.unwrap_or_default()));
            self.meet(context);
            return;
        }
        let newer = kept.and_then(Newer::decode);
        if newer != self.newer {
            self.newer = newer;
            if matches!(self.view, View::Home) && self.welcome.is_none() {
                self.show(context);
            }
        }
    }

    fn is_here(&self, id: &str) -> bool {
        ENTRIES.iter().any(|entry| entry.name == id)
            || self.installed.iter().any(|app| app.id == id)
    }

    /// What the large tile opens: the application opened most, or
    /// the last one until there is such a one, or the Store on a reader
    /// nothing was opened on yet.
    fn lead(&self, tiles: &[usize]) -> landing::Lead {
        // Only an app with a tile: one with a tab is always a tap away.
        let entry = |name: &str| {
            tiles
                .iter()
                .find(|&&index| self.entry_name(index) == name)
                .map(|&index| self.entry(index))
        };
        let recency = |name: &str| self.recent.iter().position(|recent| recent == name);
        let most = self
            .counts
            .iter()
            .filter(|(name, count)| **count >= OPENED_MOST && entry(name).is_some())
            .max_by_key(|(name, count)| {
                (
                    **count,
                    std::cmp::Reverse(recency(name).unwrap_or(usize::MAX)),
                )
            })
            .and_then(|(name, _)| Some((entry(name)?, "Most used".to_owned())));
        let last = || {
            self.recent.iter().find_map(|name| {
                let fact = match self.counts.get(name) {
                    Some(0) => "New",
                    _ => "Last opened",
                };
                Some((entry(name)?, fact.to_owned()))
            })
        };
        let (entry, fact) = most.or_else(last).unwrap_or_else(|| {
            let apps = match self.catalog.len() {
                0 => String::new(),
                1 => "1 app".to_owned(),
                apps => format!("{apps} apps"),
            };
            (self.entry(STORE), apps)
        });
        landing::Lead {
            name: entry.name,
            label: entry.label,
            glyph: entry.glyph,
            fact,
        }
    }

    /// Does what a tap on the drawn page asked for. Returns whether `action`
    /// was one of its own.
    fn landing_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !matches!(self.view, View::Home) {
            return false;
        }
        let Some(drawn) = &self.drawn else {
            return false;
        };
        if action == action_id(landing::OFFER) {
            let landing::Page::Home {
                foot: landing::Foot::App(app),
                ..
            } = &drawn.page
            else {
                return false;
            };
            let name = app.id.clone();
            self.about(context, &name);
        } else if action == action_id(landing::RESTART) {
            context.exit();
        } else if action == action_id(landing::UPDATE) {
            self.view = View::Starting(SETTINGS);
            self.show(context);
            context.launch_at(ENTRIES[SETTINGS].name, "update");
        } else if let Some(name) = self
            .showing
            .clone()
            .filter(|name| action == action_id(&landing::about(name)))
        {
            self.about(context, &name);
        } else if let Some((app, thing)) = left::tapped(action) {
            context.launch_at(app, &thing);
        } else if action == action_id(left::CLASSICS) {
            self.about(context, "gutenbird");
        } else if action == action_id(left::AUDIOBOOKS) {
            context.launch_at("audiobook", "shelf");
        } else if action == action_id(left::SAVING) {
            self.about(context, "browser");
        } else if action == action_id(landing::CLOSE) {
            self.banner_closed = true;
            self.show(context);
        } else if action == action_id(landing::AGAIN) {
            self.fetched = Fetched::Asked;
            context.applications().refresh_catalog();
            self.show(context);
        } else if action == action_id(landing::WIFI) {
            self.view = View::Starting(SETTINGS);
            self.show(context);
            context.launch(ENTRIES[SETTINGS].name);
        } else if let Some(group) = groups::GROUPS
            .into_iter()
            .find(|group| action == action_id(&landing::offering(group)))
        {
            let mut welcome = Box::new(welcome::Welcome::of_group(group));
            welcome.has(&self.installed);
            welcome.begin(context);
            self.welcome = Some(welcome);
            self.view = View::Welcome;
            self.show(context);
        } else {
            return false;
        }
        true
    }

    /// Takes in a signed catalog, wherever it came from.
    fn know_catalog(&mut self, context: &mut Context, result: &DeviceResult) {
        if let DeviceResult::Apps { entries } = result {
            // An app this reader has no use for is not one to put forward.
            self.catalog = entries
                .iter()
                .filter(|app| context.plays_audio() || !kobo_bundles::plays_only_sound(app))
                .cloned()
                .collect();
            if self.met.as_ref().is_some_and(BTreeMap::is_empty) {
                self.meet(context);
            }
        }
    }

    /// Painted between tapping a tile and that application appearing.
    ///
    /// Centred, and the mark from the tile that was tapped, so the screen
    /// reads as the thing that was asked for rather than as a page of text
    /// about it. The name and the sentence are here because this is now the
    /// only place either is said; the grid has room for a label and nothing
    /// else.
    ///
    /// It carries a way back even though it is normally on the panel for under
    /// a second, because every way this screen can fail to be replaced ends
    /// with the reader looking at it. The runtime deliberately does not end
    /// the session when a launch cannot be satisfied (that would cost the
    /// owner the reader, half a minute and every other running application
    /// over one missing entry) and it has no way to tell the launcher either,
    /// so a missing binary, an application that exits before it draws, or one
    /// that is simply slow all leave this screen up. One button answers all of
    /// them.
    fn starting(&self, index: usize) -> kobo_sdk::Screen {
        let entry = self.entry(index);
        ScreenBuilder::new("launcher-starting")
            .top_bar("Starting")
            .splash(
                Some(entry.glyph),
                entry.title,
                format!("{} {}", entry.summary, entry.needs),
            )
            .button("back", "Back")
            .build()
    }

    fn entry_count(&self) -> usize {
        ENTRIES.len() + self.installed.len()
    }

    fn entry(&self, index: usize) -> DisplayEntry {
        if let Some(entry) = ENTRIES.get(index) {
            return DisplayEntry {
                name: entry.name.to_owned(),
                title: entry.title.to_owned(),
                label: entry.label.to_owned(),
                summary: entry.summary.to_owned(),
                needs: entry.needs.to_owned(),
                glyph: entry.glyph,
            };
        }
        let entry = &self.installed[index - ENTRIES.len()];
        DisplayEntry {
            name: entry.id.clone(),
            title: entry.title.clone(),
            label: entry.label.clone(),
            summary: entry.summary.clone(),
            needs: needs(&entry.capabilities),
            glyph: entry.glyph,
        }
    }
}

/// How many pixels the drawn page has: from under the status row down to the
/// bar at the foot.
fn landing_size(context: &Context) -> Room {
    let taken = context.metrics().status_band_height();
    let room = context.page_room(false, true);
    room.less(u32::try_from(taken).unwrap_or(0))
}

/// Seconds, for a number that is not the last one.
fn moment() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// How often each application was opened, from its record.
/// The record under [`MET`]. A line that does not read is left out, and its
/// app is met again.
fn met(record: &[u8]) -> BTreeMap<String, u8> {
    String::from_utf8_lossy(record)
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(times, id)| Some((id.to_owned(), times.parse().ok()?)))
        .collect()
}

fn counted(record: &str) -> BTreeMap<String, u32> {
    record
        .lines()
        .filter_map(|line| {
            let (count, name) = line.split_once('\t')?;
            Some((name.to_owned(), count.parse().ok()?))
        })
        .collect()
}

fn counts_record(counts: &BTreeMap<String, u32>) -> String {
    counts
        .iter()
        .map(|(name, count)| format!("{count}\t{name}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a Store app will reach for, in the words the Store used for it.
///
/// This used to print the manifest's own identifiers, so the splash under a
/// newly installed app read "Uses keep-awake, scheduled-wake." The wording
/// now comes from the runtime's policy crate, the same sentences the Store
/// and `kobo apps` show.
fn needs(capabilities: &[String]) -> String {
    if capabilities.is_empty() {
        return "It needs no special permissions.".to_owned();
    }
    capabilities
        .iter()
        .map(|name| {
            Capability::parse(name).map_or_else(
                || format!("Another permission ({name})."),
                |capability| format!("{}.", capability.plain_wording()),
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone)]
struct DisplayEntry {
    name: String,
    title: String,
    label: String,
    summary: String,
    needs: String,
    glyph: Glyph,
}

impl KoboApp for Launcher {
    /// The platform's own blue: this screen is Cobalt itself rather than an
    /// application running on it, and it wears the colour of the logo.
    fn accent(&self) -> Option<kobo_sdk::Accent> {
        Some(kobo_sdk::Accent::Cobalt)
    }

    fn on_start(&mut self, context: &mut Context) {
        self.check_updates = true;
        context.applications().installed();
        context.device().read_identity();
        // Asked only when there are notes for this version to show. Every
        // other start, which is nearly all of them once a release has no
        // notes of its own, costs the store nothing.
        if self.release.notes().is_some() {
            context.store().load(whats_new::SEEN);
        }
        if self.startup.is_some() {
            context.store().load(START_PAGE);
        }
        self.turn = moment();
        // Before the recent ones, whose answer is what the first page waits
        // for, so that page is drawn once.
        context.store().load(OPENED);
        context.store().load(RECENT);
        context.store().load(MET);
        context.store().load(on_home::UPDATE);
        self.left.ask(context);
        self.show(context);
    }

    /// The store's answer to what was last put away.
    ///
    /// A key never written is the answer on a reader that has just been
    /// updated from a release without this sheet, and it is owed the notes
    /// like any other. A refusal is not: a store that cannot be read
    /// probably cannot be written either, and a sheet that could not record
    /// being put away would come back at every start.
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == on_home::UPDATE || key == MET {
            self.on_news(context, key, &result);
            return;
        }
        if self.left.answered(context, key, &result) {
            if self.left.is_here() && matches!(self.view, View::Home) && self.welcome.is_none() {
                self.show(context);
            }
            return;
        }
        if key == START_PAGE {
            if let Some(startup) = &mut self.startup {
                self.books_first = matches!(result, StoreResult::Loaded { value: Some(bytes), .. } if bytes == b"books");
                startup.start_page = true;
                self.show(context);
            }
            return;
        }
        if key == OPENED {
            if let StoreResult::Loaded {
                value: Some(value), ..
            } = result
            {
                self.counts = counted(&String::from_utf8_lossy(&value));
            }
            return;
        }
        if key == RECENT {
            // Nothing recent and a store that can say so: perhaps a new
            // owner. The first paint waits for one or two more small reads
            // rather than drawing the grid and taking it away again.
            if self.startup.is_some()
                && self.newcomer == Newcomer::Unsettled
                && matches!(result, StoreResult::Loaded { value: None, .. })
            {
                self.newcomer = Newcomer::AskedWelcomed;
                context.store().load(WELCOMED);
                return;
            }
            self.newcomer = Newcomer::Settled;
            if let Some(startup) = &mut self.startup {
                startup.order = true;
            }
            // A store that cannot be read leaves the catalogue's own order,
            // which is what every launcher before this one showed.
            if let StoreResult::Loaded {
                value: Some(value), ..
            } = result
            {
                self.recent = String::from_utf8_lossy(&value)
                    .lines()
                    .filter(|name| !name.is_empty())
                    .take(RECENT_KEPT)
                    .map(str::to_owned)
                    .collect();
            }
            if matches!(self.view, View::Home)
                && (self.startup.is_some() || !self.recent.is_empty())
            {
                self.show(context);
            }
            return;
        }
        if key == WELCOMED {
            if self.newcomer != Newcomer::AskedWelcomed {
                return;
            }
            if matches!(result, StoreResult::Loaded { value: None, .. }) {
                self.newcomer = Newcomer::AskedNotes;
                context.store().load(whats_new::SEEN);
            } else {
                self.settle(context, false);
            }
            return;
        }
        if key != whats_new::SEEN {
            return;
        }
        if self.newcomer == Newcomer::AskedNotes {
            let new = matches!(result, StoreResult::Loaded { value: None, .. });
            self.settle(context, new);
            if new {
                return;
            }
        }
        let StoreResult::Loaded { value, .. } = result else {
            return;
        };
        self.unseen = self.release.unseen(value.as_deref()).cloned();
        if self.unseen.is_some() {
            self.show(context);
        }
    }

    /// Puts the list back the moment the panel is handed over.
    ///
    /// Leaving an entry paints "Starting…" so the wait is explained, and the
    /// runtime repaints a returning application from the last screen it drew
    /// rather than waiting for a new one, which is what makes coming back
    /// instant. Together those two correct decisions meant that tapping back
    /// out of an application landed on a "Starting…" screen for an application
    /// that had already started and already finished.
    ///
    /// Clearing it on the way back in is a round trip too late: the runtime has
    /// already repainted what it held, and on this panel that is a full refresh
    /// of a splash for something that started a minute ago. So the launcher
    /// clears the transient on the way out instead, while it still owns what
    /// the runtime will hold.
    ///
    /// Only losing the panel means the launch succeeded. A missing binary or an
    /// application that exits before it draws never takes the panel, the
    /// launcher is never told to go behind, and the splash stays up with the
    /// way back on it, which is exactly what that screen is for.
    fn on_background(&mut self, context: &mut Context) {
        // Whoever comes back to Home finds Home, and not the page of every
        // app that they left it from.
        self.page = 0;
        self.asks_for_browse = false;
        let View::Starting(index) = self.view else {
            if matches!(self.view, View::Home) {
                self.show(context);
            }
            return;
        };
        // The entry took the panel, which on this platform means it is now
        // running behind the launcher rather than gone. Remember which, so its
        // tile can say so.
        self.working = Some(index);
        // Only now, for the same reason: an application that never took the
        // panel was not opened, and should not come forward as if it had been.
        // And only for something with a tile. Books and Settings are tabs:
        // they have no tile to bring forward, and kept here they would take
        // two of the places from applications that do.
        let on_tab_bar = ENTRIES.get(index).is_some_and(|entry| entry.on_tab_bar);
        let name = self.entry_name(index).to_owned();
        if !on_tab_bar {
            if self.opened(&name) {
                context.store().save(RECENT, self.recent.join("\n"));
            }
            let count = self.counts.entry(name).or_default();
            *count = count.saturating_add(1);
            context.store().save(OPENED, counts_record(&self.counts));
        }
        self.view = View::Home;
        self.show(context);
    }

    /// Refreshes the list whenever the panel comes back to the launcher.
    ///
    /// The catalogue can have changed while the panel was elsewhere: the Store
    /// is one of the applications the owner can leave for, and it installs.
    fn on_foreground(&mut self, context: &mut Context) {
        self.check_updates = true;
        self.meet(context);
        self.turn = moment();
        self.returns += 1;
        context.store().load(on_home::UPDATE);
        if !matches!(self.view, View::Home | View::Notices { .. } | View::Welcome) {
            self.view = View::Home;
        }
        if let Some(welcome) = &mut self.welcome {
            welcome.returned(context);
        }
        context.applications().installed();
        context.device().read_identity();
        self.left.ask(context);
        self.show(context);
    }

    fn on_open_place(&mut self, context: &mut Context, place: &str) {
        if place == GET_BROWSER {
            self.ask_for_browse(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(welcome) = &mut self.welcome {
            let outcome = welcome.act(context, action);
            self.welcomed(context, outcome);
            return;
        }
        if self.browse_action(context, action) || self.sheet_action(context, action) {
            return;
        }
        if self.notice_action(context, action)
            || self.held_action(context, action)
            || self.landing_action(context, action)
        {
            return;
        }
        if let Some(place) = Place::tapped(action) {
            if place == Place::Home {
                self.check_updates = true;
                // Home tapped while already there goes to its first page, as
                // the tab a reader is on does everywhere else.
                if matches!(self.view, View::Home) {
                    self.page = 0;
                }
                self.view = View::Home;
                self.show(context);
            } else if place == Place::Browse {
                self.go_browse(context);
            } else {
                place.open(context);
            }
            return;
        }
        if self.books_first && action == action_id("start-apps") && matches!(self.view, View::Home)
        {
            self.books_first = false;
            context.store().save(START_PAGE, "apps");
            self.show(context);
            return;
        }
        if action == action_id(landing::LEAVE) {
            self.page = 0;
            self.show(context);
            return;
        }
        if action == action_id("next") || action == action_id("previous") {
            let pages = if self.draws_home(context) {
                self.landing_pages(context).1.len()
            } else {
                self.pages(context).len()
            };
            self.page = if action == action_id("next") {
                // Clamped rather than wrapped, to match a bar that only offers
                // a direction there is a page in. Nothing dispatches this at
                // the end any more, and if something did, standing still is
                // the honest answer: the screen is unchanged, so the runner
                // drops the repaint and the panel does not flash.
                (self.page + 1).min(pages - 1)
            } else {
                self.page.saturating_sub(1)
            };
            self.show(context);
            return;
        }
        if action == action_id("back") {
            self.view = View::Home;
            self.show(context);
            return;
        }
        if let Some(index) = (0..self.entry_count())
            .position(|index| action == action_id(&opening(&self.entry(index).name)))
        {
            // Paint first, then ask. The runtime stops this application to
            // start the other one, so this is the last chance to leave
            // something on the panel explaining the wait.
            self.view = View::Starting(index);
            self.show(context);
            context.launch(self.entry(index).name);
        }
    }

    fn on_notices(&mut self, context: &mut Context, list: kobo_sdk::NoticeList) {
        let open = list.open;
        self.notices = Some(list);
        if self.welcome.is_some() {
            return;
        }
        if open {
            self.open_notices(context);
            return;
        }
        if let View::Notices { .. } = self.view {
            // Something arrived while the list was open: it has been seen.
            self.note_fresh(context);
        }
        self.show(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if request == DeviceRequest::ReadAppCatalog {
            self.know_catalog(context, &result);
            if self.catalog.is_empty() && self.fetched == Fetched::No && self.draws_home(context) {
                self.fetched = Fetched::Asked;
                context.applications().refresh_catalog();
            }
            // Count the same entries as the Store's Updates tab, even if
            // an added permission keeps one out of Update all.
            self.updates = match result {
                DeviceResult::Apps { entries } => entries
                    .iter()
                    .filter(|app| {
                        !matches!(app.id.as_str(), "settings" | "terminal")
                            && app.has_update()
                            && app.is_compatible_with(env!("CARGO_PKG_VERSION"))
                    })
                    .count(),
                _ => 0,
            };
            if matches!(self.view, View::Home) {
                self.show(context);
            }
            return;
        }
        if request == DeviceRequest::RefreshAppCatalog {
            self.know_catalog(context, &result);
            self.fetched = if self.catalog.is_empty() {
                Fetched::Failed
            } else {
                Fetched::Asked
            };
            if self.welcome.is_none() && matches!(self.view, View::Home) {
                self.show(context);
            }
        }
        if let (DeviceRequest::OpenNotice { .. }, DeviceResult::Failed(_)) = (&request, &result) {
            self.notice_trouble = Some("That article is no longer on this reader.");
            self.show(context);
            return;
        }
        if let Some(welcome) = &mut self.welcome {
            let outcome = welcome.answered(context, &request, &result);
            self.welcomed(context, outcome);
        }
        if matches!(request, DeviceRequest::UninstallApp { .. }) {
            context.applications().installed();
            context.applications().cached_catalog();
            return;
        }
        if request == DeviceRequest::ListInstalledApps {
            if let Some(startup) = &mut self.startup {
                startup.catalogue = true;
            }
            if !matches!(result, DeviceResult::Apps { .. }) {
                self.show(context);
                return;
            }
        }
        match (request, result) {
            (DeviceRequest::ListInstalledApps, DeviceResult::Apps { mut entries }) => {
                entries.sort_by(|left, right| {
                    left.title
                        .to_ascii_lowercase()
                        .cmp(&right.title.to_ascii_lowercase())
                        .then_with(|| left.id.cmp(&right.id))
                });
                self.installed = entries;
                if let Some(welcome) = &mut self.welcome {
                    welcome.has(&self.installed);
                }
                if !self.draws_home(context) {
                    self.page = self.page.min(self.pages(context).len() - 1);
                }
                self.show(context);
            }
            (DeviceRequest::ReadIdentity, DeviceResult::Identity(identity)) => {
                self.identity = Some(identity);
                self.show(context);
            }
            _ => {}
        }
    }
}

impl Launcher {
    /// Decides between the welcome and the grid, and draws whichever it is.
    fn settle(&mut self, context: &mut Context, new: bool) {
        self.newcomer = Newcomer::Settled;
        if let Some(startup) = &mut self.startup {
            startup.order = true;
        }
        if new {
            let mut welcome = Box::<welcome::Welcome>::default();
            welcome.has(&self.installed);
            welcome.begin(context);
            self.welcome = Some(welcome);
            self.view = View::Welcome;
        }
        self.show(context);
    }

    fn open_books(&mut self, context: &mut Context) {
        self.view = View::Starting(BOOKS);
        self.show(context);
        context.launch(ENTRIES[BOOKS].name);
    }

    /// Does what the welcome asked for after a tap or an answer.
    fn welcomed(&mut self, context: &mut Context, outcome: welcome::Outcome) {
        match outcome {
            welcome::Outcome::Stay => {}
            welcome::Outcome::Show => self.show(context),
            welcome::Outcome::Settings => context.launch(ENTRIES[SETTINGS].name),
            welcome::Outcome::Books => {
                self.books_first = true;
                context.store().save(START_PAGE, "books");
                self.finish_setup(context, Vec::new());
                self.open_books(context);
            }
            welcome::Outcome::Finished(_)
                if self.welcome.as_ref().is_some_and(|w| w.is_group()) =>
            {
                self.welcome = None;
                self.view = View::Home;
                self.check_updates = true;
                context.applications().installed();
                self.show(context);
            }
            welcome::Outcome::Finished(installed) => {
                self.finish_setup(context, installed);
                self.show(context);
            }
        }
    }

    fn finish_setup(&mut self, context: &mut Context, installed: Vec<String>) {
        self.welcome = None;
        context.store().save(WELCOMED, "done");
        // The notes tell somebody what changed since they last
        // looked. Everything here is new to a new owner.
        self.unseen = None;
        if let Some(notes) = self.release.notes() {
            context.store().save(whats_new::SEEN, notes.version.clone());
        }
        // What was just chosen is what they will look for first.
        if !installed.is_empty() {
            self.recent = installed;
            self.recent.truncate(RECENT_KEPT);
            context.store().save(RECENT, self.recent.join("\n"));
            // Here and not opened yet, which is not the same as no record.
            for name in &self.recent {
                self.counts.entry(name.clone()).or_default();
            }
            context.store().save(OPENED, counts_record(&self.counts));
        }
        self.view = View::Home;
        self.page = 0;
        context.applications().installed();
    }

    /// Puts the sheet away for good. Returns whether `action` was its own.
    ///
    /// Its button and the runtime's Back both close it, and either is the
    /// owner saying they have seen it, so the version is written down at
    /// once. The sheet goes whether or not the write lands: one that failed
    /// costs the owner the same sheet at the next start, which is better
    /// than a sheet that will not close.
    fn sheet_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !self.sheet_up || (action != action_id(whats_new::DONE) && action != ActionId::BACK) {
            return false;
        }
        if let Some(notes) = self.unseen.take() {
            context.store().save(whats_new::SEEN, notes.version);
        }
        self.show(context);
        true
    }

    /// Opens the list and tells the runtime it has been seen.
    fn open_notices(&mut self, context: &mut Context) {
        self.fresh.clear();
        self.notice_trouble = None;
        self.note_fresh(context);
        self.view = View::Notices {
            page: 0,
            asking: false,
        };
        self.show(context);
    }

    /// Keeps the mark on whatever is new for this visit and tells the
    /// runtime it has been seen.
    fn note_fresh(&mut self, context: &mut Context) {
        let Some(list) = &self.notices else {
            return;
        };
        let unread: Vec<u64> = list
            .entries
            .iter()
            .filter(|notice| notice.unread)
            .map(|notice| notice.id)
            .collect();
        if !unread.is_empty() {
            self.fresh.extend(unread);
            context.notices().mark_read();
        }
    }

    /// Everything the list does. Returns whether `action` was one of its own.
    fn notice_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.notices.is_none() {
            return false;
        }
        if action == action_id(notices::OPEN_LIST) {
            self.open_notices(context);
            return true;
        }
        let View::Notices { page, asking } = self.view else {
            return false;
        };
        let list = self.notices.clone().unwrap_or_default();
        if action == ActionId::BACK || (action == action_id(notices::KEEP) && !asking) {
            self.view = View::Home;
        } else if action == action_id(notices::KEEP) {
            self.view = View::Notices {
                page,
                asking: false,
            };
        } else if action == action_id(notices::CLEAR) {
            self.view = View::Notices { page, asking: true };
        } else if action == action_id(notices::CLEAR_CONFIRMED) {
            context.notices().clear();
            self.fresh.clear();
            if let Some(list) = &mut self.notices {
                list.entries.clear();
            }
            self.view = View::Notices {
                page: 0,
                asking: false,
            };
        } else if action == action_id(notices::NEXT) || action == action_id(notices::PREVIOUS) {
            let pages = notices::pages(context, &list, &self.fresh).len();
            let page = if action == action_id(notices::NEXT) {
                (page + 1).min(pages.saturating_sub(1))
            } else {
                page.saturating_sub(1)
            };
            self.view = View::Notices {
                page,
                asking: false,
            };
        } else if let Some(notice) = list
            .entries
            .iter()
            .find(|notice| action == action_id(&notices::opening(notice.id)))
        {
            // A row whose article is gone already says so, and one with
            // nothing to open is news and nothing more; neither goes anywhere.
            if notice.target != kobo_sdk::NoticeTarget::Ready {
                return true;
            }
            // Read now, so the row no longer says New when Back from the
            // article comes to this list again.
            let id = notice.id;
            self.fresh.retain(|fresh| *fresh != id);
            if let Some(held) = self
                .notices
                .as_mut()
                .and_then(|held| held.entries.iter_mut().find(|held| held.id == id))
            {
                held.unread = false;
            }
            self.notice_trouble = None;
            context.notices().open(id);
            return true;
        } else {
            return false;
        }
        self.show(context);
        true
    }
}

/// The launcher as a reader runs it.
///
/// A debug build, which is what the simulator runs, lets
/// `KOBO_LAUNCHER_NOTES_VERSION` stand in for the running version, so the
/// sheet can be drawn and driven between releases, when the notes are for
/// the version that comes next. A release build never reads it.
fn launcher() -> Launcher {
    let launcher = Launcher {
        startup: Some(Startup::default()),
        ..Launcher::default()
    };
    #[cfg(debug_assertions)]
    {
        Launcher {
            release: launcher
                .release
                .running_as(std::env::var("KOBO_LAUNCHER_NOTES_VERSION").ok()),
            ..launcher
        }
    }
    #[cfg(not(debug_assertions))]
    launcher
}

fn main() -> ExitCode {
    match kobo_sdk::run("launcher", launcher()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("launcher: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::whats_new::{parse, Change, Release, DONE, SEEN};
    use super::{
        opening, Entry, Launcher, View, BOOKS, ENTRIES, RECENT, RECENT_KEPT, SETTINGS, STORE,
    };
    use crate::Place;
    use kobo_sdk::{
        action_id, AppInfo, AppRunner, Command, DeviceRequest, DeviceResult, Glyph, Lifecycle,
        StoreRequest, StoreResult,
    };
    use kobo_ui::{
        render_with, tone, Chrome, DisplayMetrics, LayoutIssueKind, LayoutKind, Node, Surface,
        TextScale, TileShape, CLARA_BW_METRICS,
    };

    /// The entries the grid draws, which is every one without a tab.
    fn tiled() -> Vec<&'static Entry> {
        ENTRIES.iter().filter(|entry| !entry.on_tab_bar).collect()
    }

    fn panels() -> Vec<(String, DisplayMetrics)> {
        kobo_profile::SUPPORTED_PROFILES
            .iter()
            .flat_map(|profile| {
                let portrait = DisplayMetrics::for_panel(
                    i32::try_from(profile.width).expect("profile width fits layout"),
                    i32::try_from(profile.height).expect("profile height fits layout"),
                    i32::from(profile.pixels_per_inch),
                    TextScale::Default,
                );
                let landscape = DisplayMetrics {
                    width: portrait.height,
                    height: portrait.width,
                    ..portrait
                };
                [
                    (format!("{} portrait", profile.id), portrait),
                    (format!("{} landscape", profile.id), landscape),
                ]
            })
            .collect()
    }

    fn painted(commands: Vec<Command>) -> kobo_sdk::Screen {
        repainted(commands).expect("a screen was painted")
    }

    #[test]
    fn every_place_on_the_bar_is_wide_enough_to_tap_on_every_panel_and_scale() {
        for (name, panel) in panels() {
            for text_scale in TextScale::STEPS {
                let metrics = DisplayMetrics {
                    text_scale,
                    ..panel
                };
                let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
                let layout =
                    painted(runner.start()).layout_with(&metrics, &Chrome::with_back(false));
                let places: Vec<_> = layout
                    .nodes
                    .iter()
                    .filter(|node| {
                        matches!(
                            node.kind,
                            LayoutKind::NavDestination(..) | LayoutKind::NavDestinationSelected(..)
                        )
                    })
                    .collect();
                assert_eq!(places.len(), Place::ALL.len(), "{name} {text_scale:?}");
                for place in places {
                    assert!(
                        place.rect.width >= metrics.touch_target_minimum(),
                        "{name} {text_scale:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_store_installed_app_appears_and_launches_by_manifest_id() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.device_result(DeviceResult::Apps {
            entries: vec![AppInfo {
                id: "word-count".to_owned(),
                title: "Word Count".to_owned(),
                label: "Words".to_owned(),
                summary: "Counts words in a note.".to_owned(),
                version: "1.0.0".to_owned(),
                minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
                glyph: Glyph::Note,
                capabilities: Vec::new(),
                installed_version: Some("1.0.0".to_owned()),
            }],
        });
        assert_eq!(runner.app().installed[0].id, "word-count");
        let commands = runner.action(action_id(&opening("word-count")));
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Launch(id) if id == "word-count")));
    }

    /// The screen these commands would put on the panel, if any.
    ///
    /// `None` is a real answer: the runner drops a screen identical to the one
    /// already showing, so a "next" that wraps a single-page catalogue back
    /// onto itself sends nothing at all. A test that insists on a screen there
    /// is asserting a repaint nobody wanted.
    fn repainted(commands: Vec<Command>) -> Option<kobo_sdk::Screen> {
        commands.into_iter().find_map(|command| match command {
            Command::SetScreen(screen) => Some(screen),
            _ => None,
        })
    }

    #[test]
    fn settings_which_leads_back_to_the_reader_is_on_every_page_of_every_panel() {
        // The one control that must never be unreachable. Placed at the end of
        // the flow it is the first thing a long catalogue pushes off the
        // bottom, and the layout engine drops what does not fit in silence,
        // so the failure would look like a launcher that cannot be left.
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let mut seen = 0;
            let mut screen = painted(runner.start());
            loop {
                let layout = screen.layout_with(&metrics, &Chrome::with_back(false));
                let reader = action_id(Place::Settings.action());
                let found = layout.nodes.iter().any(|node| {
                    matches!(
                        node.kind,
                        LayoutKind::Button(action, ..) | LayoutKind::NavDestination(action, ..)
                        if action == reader
                    )
                });
                assert!(found, "{name}: no way back to the reader on page {seen}");
                seen += 1;
                if seen > ENTRIES.len() {
                    break;
                }
                let commands = runner.action(action_id("next"));
                if commands.is_empty() {
                    break;
                }
                screen = painted(commands);
            }
        }
    }

    #[test]
    fn a_page_turn_is_offered_only_where_there_is_a_page_to_turn_to() {
        // Two labels for one destination is what this catches. With the two
        // pages this catalogue actually has, a bar that showed both directions
        // on every page sent "Previous" and "More apps" to the same screen,
        // and on the last page "More apps" promised applications that were not
        // there and jumped back to the first page instead.
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let mut screen = painted(runner.start());
            let mut page = 0;
            loop {
                let offered = bar_actions(&screen, &metrics);
                assert_eq!(
                    offered.contains(&action_id("previous")),
                    page > 0,
                    "{name}: page {page} offers the wrong backward control"
                );
                assert!(
                    offered.contains(&action_id(Place::Settings.action())),
                    "{name}: page {page} has no way back to the reader"
                );
                if !offered.contains(&action_id("next")) {
                    break;
                }
                screen = repainted(runner.action(action_id("next"))).unwrap_or_else(|| {
                    panic!("{name}: page {page} offered More apps and painted nothing")
                });
                page += 1;
                assert!(page <= ENTRIES.len(), "{name}: the pages never ran out");
            }
            // And back down, which must arrive at the first page and stop
            // offering to go further.
            while page > 0 {
                screen = repainted(runner.action(action_id("previous"))).unwrap_or_else(|| {
                    panic!("{name}: page {page} offered Previous and painted nothing")
                });
                page -= 1;
            }
            assert!(
                !bar_actions(&screen, &metrics).contains(&action_id("previous")),
                "{name}: the first page still offers Previous"
            );
        }
    }

    /// Every action reachable from the pinned bottom band of a screen.
    fn bar_actions(screen: &kobo_sdk::Screen, metrics: &DisplayMetrics) -> Vec<kobo_ui::ActionId> {
        screen
            .layout_with(metrics, &Chrome::with_back(false))
            .nodes
            .iter()
            .filter_map(|node| match node.kind {
                LayoutKind::Button(action, ..) | LayoutKind::NavDestination(action, ..) => {
                    Some(action)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_entry_appears_on_exactly_one_page() {
        // An entry that lands on no page is an application that cannot be
        // started at all, and one on two pages is a list that never ends.
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let mut runs = 0;
            let mut found = Vec::new();
            let mut screen = painted(runner.start());
            loop {
                let layout = screen.layout_with(&metrics, &Chrome::with_back(false));
                for node in &layout.nodes {
                    if let LayoutKind::Tile(action, _) = node.kind {
                        found.push(action);
                    }
                }
                runs += 1;
                if runs > ENTRIES.len() {
                    break;
                }
                if let Some(next) = repainted(runner.action(action_id("next"))) {
                    screen = next;
                }
                let first = tiled()
                    .first()
                    .map(|entry| action_id(&opening(entry.name)))
                    .expect("the catalogue is not empty");
                if found.contains(&first) && found.len() >= tiled().len() {
                    break;
                }
            }
            found.sort_unstable();
            found.dedup();
            assert_eq!(
                found.len(),
                tiled().len(),
                "{name}: {} of {} entries were reachable",
                found.len(),
                tiled().len()
            );
        }
    }

    #[test]
    fn every_tile_on_a_page_is_drawn_rather_than_dropped() {
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let screen = painted(runner.start());
            let layout = screen.layout_with(&metrics, &Chrome::with_back(false));
            let rows = layout
                .nodes
                .iter()
                .filter(|node| matches!(node.kind, LayoutKind::Tile(..)))
                .collect::<Vec<_>>();
            assert!(!rows.is_empty(), "{name}: the first page drew no entries");
            let floor = metrics.height - metrics.nav_bar_height();
            for row in &rows {
                assert!(
                    row.rect.y + row.rect.height <= floor,
                    "{name}: an entry ran under the pinned bar"
                );
            }
            let first_y = rows[0].rect.y;
            let columns = rows
                .iter()
                .take_while(|tile| tile.rect.y == first_y)
                .count();
            assert!(
                (2..=4).contains(&columns),
                "{name}: the app drawer chose {columns} columns"
            );
        }
    }

    #[test]
    fn launcher_home_keeps_its_compact_grid_on_every_panel() {
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let screen = painted(runner.start());
            let layout = screen.layout_with(&metrics, &Chrome::with_back(false));
            let sections = layout
                .nodes
                .iter()
                .filter(|node| node.kind == LayoutKind::Section)
                .count();
            let tiles = layout
                .nodes
                .iter()
                .filter(|node| matches!(node.kind, LayoutKind::Tile(..)))
                .count();
            let destinations = layout
                .nodes
                .iter()
                .filter(|node| {
                    matches!(
                        node.kind,
                        LayoutKind::NavDestination(..) | LayoutKind::NavDestinationSelected(..)
                    )
                })
                .count();
            assert_eq!(sections, 0, "{name}: the compact home grid grew a section");
            assert_eq!(tiles, tiled().len(), "{name}: a home tile was dropped");
            assert_eq!(
                destinations,
                Place::ALL.len(),
                "{name}: launcher navigation changed"
            );
        }
    }

    #[test]
    fn launcher_home_uses_a_compact_resume_mark() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.action(action_id(&opening(ENTRIES[STORE].name)));
        // The list the runtime holds while the panel is elsewhere, which is
        // the one it repaints when the owner comes back.
        let screen = painted(runner.lifecycle(Lifecycle::Background));
        let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false));
        let text = layout
            .nodes
            .iter()
            .flat_map(|node| &node.text_lines)
            .map(String::as_str)
            .collect::<Vec<_>>();

        assert!(
            text.contains(&"Resume"),
            "the active app has no resume mark"
        );
        for retired in [
            "Your Folio desk",
            "Continue",
            "Details",
            "Featured",
            "View all ↗",
            "Left open · tap to return",
        ] {
            assert!(
                !text.contains(&retired),
                "{retired:?} remained visible on the home screen"
            );
        }
        assert!(runner
            .action(action_id(&opening(ENTRIES[STORE].name)))
            .iter()
            .any(
                |command| matches!(command, Command::Launch(name) if name == ENTRIES[STORE].name)
            ));
    }

    #[test]
    fn launcher_home_is_tappable_and_renders_on_every_panel() {
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let home = painted(runner.start());
            // Apps is no longer a screen this application draws; it starts the
            // store, which renders its own and is measured by its own tests.
            for (view, screen) in [("home", home)] {
                let chrome = Chrome::with_back(false);
                let layout = screen.layout_with(&metrics, &chrome);
                let controls = layout
                    .nodes
                    .iter()
                    .filter(|node| node.kind.acts_on().is_some())
                    .collect::<Vec<_>>();
                for (index, control) in controls.iter().enumerate() {
                    assert!(
                        control.rect.width >= metrics.touch_target_minimum()
                            && control.rect.height >= metrics.touch_target_minimum(),
                        "{name} {view}: {:?} is smaller than a touch target",
                        control.kind
                    );
                    for other in &controls[index + 1..] {
                        if control.id != other.id {
                            assert!(
                                control.rect.intersection(other.rect).is_none(),
                                "{name} {view}: {:?} overlaps {:?}",
                                control.kind,
                                other.kind
                            );
                        }
                    }
                }

                let mut surface = Surface::new(
                    usize::try_from(metrics.width).expect("positive profile width"),
                    usize::try_from(metrics.height).expect("positive profile height"),
                );
                render_with(&screen, &metrics, &chrome, &mut surface, None);
                assert!(
                    surface.pixels.iter().any(|pixel| *pixel != tone::PAPER),
                    "{name} {view}: rendering produced a blank frame"
                );
            }
        }
    }

    /// A tap on a tile starts the application, and the splash it lands on says
    /// which one and what it will reach for. There used to be a screen in
    /// between with the description and an Open button; it cost a deliberate
    /// tap every time and the description is just as readable while the thing
    /// is starting.
    #[test]
    fn tapping_a_tile_starts_the_entry_and_says_what_is_starting() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        let commands = runner.action(action_id(&opening(ENTRIES[STORE].name)));
        assert!(
            commands.iter().any(
                |command| matches!(command, Command::Launch(name) if name == ENTRIES[STORE].name)
            ),
            "a tile tap did not start the application"
        );
        assert!(matches!(runner.app().view, View::Starting(STORE)));
        let shown = painted(commands);
        let layout = shown.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false));
        let words = layout
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let head = |text: &str| {
            text.split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert!(
            words.contains(ENTRIES[STORE].title),
            "the splash did not name what is starting: {words}"
        );
        assert!(
            words.contains(&head(ENTRIES[STORE].summary)),
            "the description was not shown: {words}"
        );
        // What it will reach for is the one thing worth knowing before it is
        // running, so it does not get dropped along with the intermediate screen.
        assert!(
            words.contains(&head(ENTRIES[STORE].needs)),
            "what it needs was not shown: {words}"
        );
    }

    /// The splash is centred, which is the reason it exists rather than being
    /// a heading and a paragraph. Four words ranged left from the top of a
    /// panel read as a page that failed to load.
    #[test]
    fn the_splash_is_centred_on_every_panel() {
        for (name, metrics) in panels() {
            let mut runner = AppRunner::new(Launcher::default());
            runner.start();
            let shown = painted(runner.action(action_id(&opening(ENTRIES[0].name))));
            let layout = shown.layout_with(&metrics, &Chrome::with_back(false));
            let title = layout
                .nodes
                .iter()
                .find(|node| matches!(node.kind, LayoutKind::SplashTitle))
                .unwrap_or_else(|| panic!("{name}: the splash was not laid out"));
            let slack = (metrics.width - title.rect.width) / 2;
            assert!(
                (title.rect.x - slack).abs() <= 2,
                "{name}: the splash is not centred across the panel"
            );
            let mark = layout
                .nodes
                .iter()
                .find(|node| matches!(node.kind, LayoutKind::SplashGlyph(_)))
                .unwrap_or_else(|| panic!("{name}: the splash carried no mark"));
            assert!(
                mark.rect.y > metrics.height / 8,
                "{name}: the splash was drawn against the top of the panel"
            );
        }
    }

    /// A launch the runtime cannot satisfy leaves the panel on this screen and
    /// tells the launcher nothing, by design, ending the session over one
    /// missing entry would cost the owner the reader and every other running
    /// application. So the screen itself has to offer the way out.
    #[test]
    fn the_starting_screen_is_never_a_dead_end() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        let commands = runner.action(action_id(&opening(ENTRIES[0].name)));
        let painted = commands
            .iter()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen.clone()),
                _ => None,
            })
            .expect("leaving paints an explanation");
        let layout = painted.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false));
        assert!(
            layout
                .nodes
                .iter()
                .any(|node| matches!(node.kind, LayoutKind::Button(..) | LayoutKind::BarAction(_))),
            "nothing on this screen goes anywhere, and the runtime will not \
             repaint it if the application never arrives"
        );

        runner.action(action_id("back"));
        assert!(
            matches!(runner.app().view, View::Home),
            "the way back did not lead back"
        );
    }

    /// Tapping back out of an application used to land on "Starting Terminal",
    /// for a terminal that had already started and already been left, with no
    /// control on the screen that went anywhere.
    ///
    /// The list is now left behind on the way out, so coming back has nothing
    /// to redraw and asks no refresh of the panel. What it does do is ask the
    /// runtime what is installed, because the Store is one of the places the
    /// owner can have been.
    #[test]
    fn coming_back_from_an_application_shows_the_list_again() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.action(action_id(&opening(ENTRIES[0].name)));
        assert!(matches!(runner.app().view, View::Starting(0)));

        let left_behind = painted(runner.lifecycle(Lifecycle::Background));
        let commands = runner.lifecycle(Lifecycle::Foreground);

        assert!(
            matches!(runner.app().view, View::Home),
            "the launcher stayed on the screen it painted while leaving"
        );
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ListInstalledApps))));
        assert!(
            left_behind
                .nodes
                .iter()
                .any(|node| matches!(node, Node::TileGrid { .. })),
            "the list came back without any entries on it"
        );
    }

    /// Clearing the transient when the panel comes back is a round trip too
    /// late. The runtime repaints a returning application from the screen it
    /// holds, and what it held for the launcher was "Starting…", so backing
    /// out of an application spent a full E Ink refresh on a splash for
    /// something that had already started before the list replaced it. The
    /// screen the runtime holds has to be the list before the launcher is ever
    /// asked for it.
    #[test]
    fn leaving_for_an_application_leaves_the_list_behind_not_the_splash() {
        let mut runner = AppRunner::new(Launcher::default());
        let list = painted(runner.start()).id;
        runner.action(action_id(&opening(ENTRIES[0].name)));

        let commands = runner.lifecycle(Lifecycle::Background);

        let held = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("the launcher left the splash as the screen the runtime holds");
        assert_eq!(
            held.id, list,
            "coming back repaints this, and it is not the list"
        );
        assert!(
            matches!(runner.app().view, View::Home),
            "the launcher stayed on the screen it painted while leaving"
        );
    }

    /// An application the owner opened keeps running behind the launcher on
    /// this platform. Home marks it for resume while the complete Apps view
    /// retains the busy state.
    #[test]
    fn the_active_app_is_marked_for_resume_on_home() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.action(action_id(&opening(ENTRIES[STORE].name)));
        let home = painted(runner.lifecycle(Lifecycle::Background));
        let home_layout = home.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false));
        let home_text = home_layout
            .nodes
            .iter()
            .flat_map(|node| &node.text_lines)
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert!(
            home_text.contains(&"Resume"),
            "the active app lost its Home resume marker"
        );
    }

    #[test]
    fn nothing_is_drawn_past_the_edge_of_the_panel() {
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let mut screen = painted(runner.start());
            for page in 0..=ENTRIES.len() {
                let layout = screen.layout_with(&metrics, &Chrome::with_back(false));
                for node in &layout.nodes {
                    let bottom = node.rect.y + node.rect.height;
                    assert!(
                        bottom <= metrics.height,
                        "{name}: {:?} on page {page} ends at {bottom}, past the panel's {}",
                        node.kind,
                        metrics.height
                    );
                    let right = node.rect.x + node.rect.width;
                    assert!(
                        right <= metrics.width,
                        "{name}: {:?} on page {page} ends at {right}, past the panel's {}",
                        node.kind,
                        metrics.width
                    );
                }
                let commands = runner.action(action_id("next"));
                if commands.is_empty() {
                    break;
                }
                screen = painted(commands);
            }
        }
    }

    #[test]
    fn the_grid_is_the_selected_tab_and_the_reader_exit_stays_visible() {
        let mut runner = AppRunner::new(Launcher::default());
        let home = painted(runner.start());
        assert!(home.nodes.iter().any(|node| matches!(
            node,
            Node::TileGrid {
                shape: TileShape::Square,
                ..
            }
        )));
        let layout = home.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false));
        // The grid is on Home, so that is the marked one.
        assert!(layout.nodes.iter().any(|node| {
            matches!(node.kind, LayoutKind::NavDestinationSelected(action, _)
                if action == action_id(Place::Home.action()))
        }));
        for tab in Place::ALL.map(Place::action).into_iter().skip(1) {
            assert!(
                layout.nodes.iter().any(|node| {
                    matches!(node.kind, LayoutKind::NavDestination(action, _)
                        if action == action_id(tab))
                }),
                "the {tab} tab was not drawn"
            );
        }
    }

    #[test]
    fn each_place_on_the_bar_opens_the_application_it_is_in() {
        for (place, opens) in [
            (Place::Library, "books#shelf-library"),
            (Place::Articles, "books#shelf-articles"),
            (Place::Settings, "settings"),
        ] {
            let mut runner = AppRunner::new(Launcher::default());
            runner.start();
            let commands = runner.action(action_id(place.action()));
            assert!(
                commands
                    .iter()
                    .any(|command| matches!(command, Command::Launch(name) if name == opens)),
                "{place:?} did not open {opens}: {commands:?}"
            );
        }
    }

    #[test]
    fn terminal_launch_does_not_promise_reboot_will_undo_file_changes() {
        let app = Launcher::default();
        let terminal = app.entry(3);
        assert_eq!(terminal.name, "terminal");
        assert!(terminal.needs.contains("File changes can survive a reboot"));
        assert!(!terminal.needs.contains("Nothing it does survives"));
    }

    #[test]
    fn settings_and_books_are_reached_from_their_tabs_and_not_also_from_tiles() {
        for (name, metrics) in panels() {
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            let mut screen = painted(runner.start());
            for _ in 0..=ENTRIES.len() {
                let layout = screen.layout_with(&metrics, &Chrome::with_back(false));
                for duplicate in [SETTINGS, BOOKS] {
                    let tile = action_id(&opening(ENTRIES[duplicate].name));
                    assert!(
                        !layout
                            .nodes
                            .iter()
                            .any(|node| matches!(node.kind, LayoutKind::Tile(action, _) if action == tile)),
                        "{name}: {} has a tile as well as a tab",
                        ENTRIES[duplicate].title
                    );
                }
                match repainted(runner.action(action_id("next"))) {
                    Some(next) => screen = next,
                    None => break,
                }
            }
        }
    }

    /// Names of catalog apps long enough to test a tile at large sizes.
    const LONG_NAMES: [&str; 4] = ["Backgammon", "Flashcards", "Kitchen card", "Nonograms"];

    /// The runtime's answer listing `names` as installed apps.
    fn installed(names: &[&str]) -> DeviceResult {
        DeviceResult::Apps {
            entries: names
                .iter()
                .map(|name| AppInfo {
                    id: name.to_lowercase().replace(' ', "-"),
                    title: (*name).to_owned(),
                    label: (*name).to_owned(),
                    summary: "An app.".to_owned(),
                    version: "1.0.0".to_owned(),
                    minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
                    glyph: Glyph::App,
                    capabilities: Vec::new(),
                    installed_version: Some("1.0.0".to_owned()),
                })
                .collect(),
        }
    }

    fn store_badge(screen: &kobo_sdk::Screen) -> &str {
        let tiles = screen
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::TileGrid { tiles, .. } => Some(tiles),
                _ => None,
            })
            .expect("app grid");
        let store = action_id(&opening("store"));
        assert!(tiles
            .iter()
            .all(|tile| tile.action == store || tile.badge.is_empty()));
        &tiles
            .iter()
            .find(|tile| tile.action == store)
            .expect("Store")
            .badge
    }

    #[test]
    fn store_badge_counts_compatible_updates_and_clears_on_return() {
        let mut runner = AppRunner::new(Launcher::default());
        let start = runner.start();
        assert!(start
            .iter()
            .any(|cmd| matches!(cmd, Command::Device(DeviceRequest::ReadAppCatalog))));
        assert!(!start
            .iter()
            .any(|cmd| matches!(cmd, Command::Device(DeviceRequest::RefreshAppCatalog))));
        assert_eq!(store_badge(&painted(start)), "");
        let names = ["Browse", "Frame", "Current", "Too new", "Ahead"];
        runner.device_result(installed(&names));
        runner.device_result(DeviceResult::Failed(kobo_sdk::DeviceError::Backend));
        let DeviceResult::Apps { mut entries } = installed(&[
            "Browse",
            "Frame",
            "Current",
            "Too new",
            "Ahead",
            "Available",
            "Terminal",
        ]) else {
            unreachable!()
        };
        for entry in &mut entries {
            entry.version = "1.0.1".to_owned();
        }
        entries[0].capabilities.push("audio".to_owned());
        entries[2].version = "1.0.0".to_owned();
        entries[3].minimum_cobalt_version = "99.0.0".to_owned();
        entries[4].version = "0.9.0".to_owned();
        entries[5].installed_version = None;
        let grid = painted(runner.device_result(DeviceResult::Apps { entries }));
        assert_eq!(store_badge(&grid), "2");
        assert_eq!(runner.app().installed.len(), names.len());
        let open = runner.action(action_id(&opening("store")));
        assert!(open
            .iter()
            .any(|cmd| matches!(cmd, Command::Launch(id) if id == "store")));
        runner.lifecycle(Lifecycle::Background);
        let back = runner.lifecycle(Lifecycle::Foreground);
        assert!(back
            .iter()
            .any(|cmd| matches!(cmd, Command::Device(DeviceRequest::ReadAppCatalog))));
        runner.device_result(installed(&names));
        runner.device_result(DeviceResult::Failed(kobo_sdk::DeviceError::Backend));
        let cleared = painted(runner.device_result(installed(&names)));
        assert_eq!(store_badge(&cleared), "");
    }

    #[test]
    fn an_unreadable_catalog_removes_a_stale_badge_and_leaves_the_grid() {
        let mut runner = AppRunner::new(Launcher {
            updates: 5,
            ..Launcher::default()
        });
        assert_eq!(store_badge(&painted(runner.start())), "5");
        runner.device_result(installed(&["Chess"]));
        runner.device_result(DeviceResult::Failed(kobo_sdk::DeviceError::Backend));
        let grid =
            painted(runner.device_result(DeviceResult::Failed(kobo_sdk::DeviceError::Integrity)));
        assert_eq!(store_badge(&grid), "");
        assert!(first_page(&grid).iter().any(|label| label == "Chess"));
    }

    #[test]
    fn default_grid_uses_the_extra_height_of_a_larger_panel() {
        let names: Vec<_> = (1..=20).map(|i| format!("App {i}")).collect();
        let apps: Vec<_> = names.iter().map(String::as_str).collect();
        for (width, height, expected) in [(1072, 1448, 12), (1264, 1680, 15)] {
            let metrics = DisplayMetrics::for_panel(width, height, 300, TextScale::Default);
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            runner.start();
            let screen = painted(runner.device_result(installed(&apps)));
            let result = screen.diagnostics(&metrics, &Chrome::measuring(false));
            assert!(!result.has_errors(), "{:?}", result.issues);
            assert_eq!(
                result
                    .layout
                    .nodes
                    .iter()
                    .filter(|node| matches!(node.kind, LayoutKind::Tile(..)))
                    .count(),
                expected
            );
        }
    }

    /// Each tile name on every page, as the panel draws it at `metrics`,
    /// with [`LONG_NAMES`] installed.
    fn drawn_names(metrics: DisplayMetrics) -> Vec<Vec<String>> {
        let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
        runner.start();
        let mut screen = painted(runner.device_result(installed(&LONG_NAMES)));
        let mut names = Vec::new();
        loop {
            let layout = kobo_ui::with_text_scale(metrics.text_scale, || {
                screen.layout_with(&metrics, &Chrome::with_back(false))
            });
            names.extend(
                layout
                    .nodes
                    .iter()
                    .filter(|node| matches!(node.kind, LayoutKind::TileLabel))
                    .map(|node| node.text_lines.clone()),
            );
            match repainted(runner.action(action_id("next"))) {
                Some(next) if next != screen => screen = next,
                _ => break,
            }
        }
        names
    }

    #[test]
    fn no_tile_name_is_broken_part_way_through_a_word_at_any_text_size() {
        let labels: Vec<&str> = tiled()
            .iter()
            .map(|entry| entry.label)
            .chain(LONG_NAMES)
            .collect();
        for scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale: scale,
                ..CLARA_BW_METRICS
            };
            for lines in drawn_names(metrics) {
                let joined = lines.join(" ");
                assert!(
                    labels.contains(&joined.as_str()) || joined.ends_with('\u{2026}'),
                    "{scale:?}: {lines:?} splits a word"
                );
            }
        }
    }

    #[test]
    fn no_page_of_the_grid_raises_a_layout_warning() {
        // Every page past the first used to be warned of a fifth ink, counted
        // from tile cells that draw nothing of their own.
        let mut runner = AppRunner::with_metrics(Launcher::default(), CLARA_BW_METRICS);
        runner.start();
        let mut screen = painted(runner.device_result(installed(&LONG_NAMES)));
        loop {
            let issues = screen
                .diagnostics(&CLARA_BW_METRICS, &Chrome::with_back(false))
                .issues;
            assert!(issues.is_empty(), "{issues:?}");
            match repainted(runner.action(action_id("next"))) {
                Some(next) if next != screen => screen = next,
                _ => break,
            }
        }
    }

    /// The names on the first page, in the order they are drawn.
    fn first_page(screen: &kobo_sdk::Screen) -> Vec<String> {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false))
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::TileLabel))
            .map(|node| node.text_lines.concat())
            .collect()
    }

    fn recent(value: Option<&str>) -> StoreResult {
        StoreResult::Loaded {
            key: RECENT.to_owned(),
            value: value.map(|value| value.as_bytes().to_vec()),
        }
    }

    fn saved_recent(commands: &[Command]) -> Option<String> {
        commands.iter().find_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key == RECENT => {
                Some(String::from_utf8_lossy(value).into_owned())
            }
            _ => None,
        })
    }

    /// Starts the launcher and answers what it asks of the store before the
    /// order, so the next answer a test gives is the order's.
    fn started() -> AppRunner<Launcher> {
        let mut runner = AppRunner::new(Launcher::default());
        if asks_what_was_seen(&runner.start()) {
            runner.store_result(seen(Some(env!("CARGO_PKG_VERSION"))));
        }
        runner
    }

    #[test]
    fn a_reader_nothing_was_opened_on_shows_the_catalogue_in_its_own_order() {
        let mut runner = started();
        runner.store_result(recent(None));
        let screen = painted(runner.device_result(installed(&["Verses", "Almanac", "Chess"])));
        assert_eq!(
            first_page(&screen),
            ["Store", "Terminal", "Almanac", "Chess", "Verses"]
        );
    }

    #[test]
    fn an_application_opened_from_its_tile_comes_first_and_the_rest_keep_their_order() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.device_result(installed(&["Verses", "Almanac", "Chess"]));
        runner.action(action_id(&opening("chess")));
        let left = runner.lifecycle(Lifecycle::Background);
        assert_eq!(saved_recent(&left).as_deref(), Some("chess"));
        assert_eq!(
            first_page(&painted(left)),
            ["Chess", "Store", "Terminal", "Almanac", "Verses"]
        );
        runner.action(action_id(&opening("verses")));
        let left = runner.lifecycle(Lifecycle::Background);
        assert_eq!(saved_recent(&left).as_deref(), Some("verses\nchess"));
        assert_eq!(
            first_page(&painted(left)),
            ["Verses", "Chess", "Store", "Terminal", "Almanac"]
        );
    }

    #[test]
    fn first_grid_waits_for_both_the_order_and_the_catalogue() {
        for order_first in [true, false] {
            let mut runner = AppRunner::new(super::launcher());
            let commands = runner.start();
            let notes = asks_what_was_seen(&commands);
            assert!(repainted(commands).is_none());
            if notes {
                runner.store_result(seen(Some(env!("CARGO_PKG_VERSION"))));
            }
            for key in [super::START_PAGE, super::OPENED] {
                runner.store_result(StoreResult::Loaded {
                    key: key.to_owned(),
                    value: None,
                });
            }
            let apps = installed(&["Verses", "Chess"]);
            let order = recent(Some("chess"));
            let commands = if order_first {
                assert!(repainted(runner.store_result(order)).is_none());
                runner.device_result(apps)
            } else {
                assert!(repainted(runner.device_result(apps)).is_none());
                runner.store_result(order)
            };
            assert_eq!(first_page(&painted(commands))[0], "Chess");
        }
    }

    #[test]
    fn the_order_kept_from_the_last_session_is_the_order_this_one_opens_with() {
        let mut runner = started();
        runner.store_result(StoreResult::Loaded {
            key: super::OPENED.to_owned(),
            value: None,
        });
        runner.device_result(installed(&["Verses", "Almanac", "Chess"]));
        // A name with no tile, as after an application is removed, brings
        // nothing forward and leaves no gap.
        let screen = painted(runner.store_result(recent(Some("almanac\nremoved\nstore"))));
        assert_eq!(
            first_page(&screen),
            ["Almanac", "Store", "Terminal", "Chess", "Verses"]
        );
    }

    #[test]
    fn an_application_that_never_took_the_panel_does_not_come_forward() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.device_result(installed(&["Verses", "Almanac", "Chess"]));
        let asked = runner.action(action_id(&opening("chess")));
        assert!(saved_recent(&asked).is_none());
        // The owner gives up on the splash and comes back to the grid.
        let screen = painted(runner.action(action_id(Place::Home.action())));
        assert_eq!(
            first_page(&screen),
            ["Store", "Terminal", "Almanac", "Chess", "Verses"]
        );
    }

    #[test]
    fn opening_a_tab_takes_no_place_among_the_applications_opened_lately() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.device_result(installed(&["Verses", "Almanac", "Chess"]));
        runner.action(action_id(&opening("chess")));
        assert_eq!(
            saved_recent(&runner.lifecycle(Lifecycle::Background)).as_deref(),
            Some("chess")
        );
        for tab in [Place::Settings, Place::Library] {
            runner.lifecycle(Lifecycle::Foreground);
            runner.action(action_id(tab.action()));
            let left = runner.lifecycle(Lifecycle::Background);
            assert!(saved_recent(&left).is_none(), "{tab:?} was written down");
        }
        let launcher = runner.app();
        assert_eq!(launcher.recent, ["chess"]);
    }

    #[test]
    fn opening_the_same_application_again_writes_nothing() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.device_result(installed(&["Chess"]));
        runner.action(action_id(&opening("chess")));
        assert!(saved_recent(&runner.lifecycle(Lifecycle::Background)).is_some());
        runner.lifecycle(Lifecycle::Foreground);
        runner.action(action_id(&opening("chess")));
        assert!(saved_recent(&runner.lifecycle(Lifecycle::Background)).is_none());
    }

    #[test]
    fn no_more_names_are_kept_than_two_pages_of_tiles() {
        let mut launcher = Launcher::default();
        for index in 0..40 {
            launcher.opened(&format!("app-{index}"));
        }
        assert_eq!(launcher.recent.len(), RECENT_KEPT);
        assert_eq!(launcher.recent[0], "app-39");
    }

    #[test]
    fn leaving_an_app_running_moves_no_tile_on_home() {
        let tiles = |screen: &kobo_sdk::Screen| {
            screen
                .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false))
                .nodes
                .iter()
                .filter(|node| matches!(node.kind, LayoutKind::TileLabel))
                .map(|node| node.rect)
                .collect::<Vec<_>>()
        };
        let mut runner = AppRunner::new(Launcher::default());
        let before = tiles(&painted(runner.start()));
        runner.action(action_id(&opening(ENTRIES[STORE].name)));
        let after = tiles(&painted(runner.lifecycle(Lifecycle::Background)));
        assert_eq!(before, after);
    }

    #[test]
    fn tapping_apps_while_on_apps_goes_back_to_its_first_page() {
        let metrics = DisplayMetrics {
            text_scale: TextScale::Default,
            ..CLARA_BW_METRICS
        };
        let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
        runner.start();
        runner.device_result(DeviceResult::Apps {
            entries: (0..12)
                .map(|index| AppInfo {
                    id: format!("app-{index}"),
                    title: format!("App {index}"),
                    label: format!("App {index}"),
                    summary: "An app.".to_owned(),
                    version: "1.0.0".to_owned(),
                    minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
                    glyph: Glyph::App,
                    capabilities: Vec::new(),
                    installed_version: Some("1.0.0".to_owned()),
                })
                .collect(),
        });
        runner.action(action_id("next"));
        assert_eq!(
            runner.app().page,
            1,
            "the grid has a second page to turn to"
        );
        runner.action(action_id(Place::Home.action()));
        assert_eq!(runner.app().page, 0);
    }

    #[test]
    fn a_store_app_says_what_it_needs_in_words_rather_than_identifiers() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.device_result(DeviceResult::Apps {
            entries: vec![AppInfo {
                id: "frame".to_owned(),
                title: "Frame".to_owned(),
                label: "Frame".to_owned(),
                summary: "Show photos from your computer.".to_owned(),
                version: "1.0.0".to_owned(),
                minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
                glyph: Glyph::App,
                capabilities: vec!["keep-awake".to_owned(), "scheduled-wake".to_owned()],
                installed_version: Some("1.0.0".to_owned()),
            }],
        });
        let shown = painted(runner.action(action_id(&opening("frame"))));
        let words = shown
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(words.contains("Can keep the reader awake"), "{words}");
        assert!(!words.contains("keep-awake"), "{words}");
    }

    /// Notes for a release, as a file would hold them.
    const NOTES: &str = "\
0.3.41
Light: set the front light's brightness from Settings.
A calmer top bar: screen titles are larger, and an app's colour is a line under the bar.
Larger readers: everything is drawn a little bigger on 7 inch and 10 inch panels.
Tailscale: the app shows how much data the reader has received and sent.
";

    /// A launcher built with `notes`, running as `running`.
    fn released(notes: &str, running: &str) -> Launcher {
        Launcher {
            release: Release::new(parse(notes).ok(), running),
            ..Launcher::default()
        }
    }

    /// A launcher that has just been updated to the release [`NOTES`] are
    /// for, on `metrics`.
    fn updated(metrics: DisplayMetrics) -> AppRunner<Launcher> {
        AppRunner::with_metrics(released(NOTES, "0.3.41"), metrics)
    }

    /// The store's answer to what was last put away.
    fn seen(value: Option<&str>) -> StoreResult {
        StoreResult::Loaded {
            key: SEEN.to_owned(),
            value: value.map(|value| value.as_bytes().to_vec()),
        }
    }

    fn asks_what_was_seen(commands: &[Command]) -> bool {
        commands.iter().any(
            |command| matches!(command, Command::Store(StoreRequest::Load { key }) if key == SEEN),
        )
    }

    /// The version written down as seen by these commands, if one was.
    fn written_down(commands: &[Command]) -> Option<String> {
        commands.iter().find_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key == SEEN => {
                Some(String::from_utf8_lossy(value).into_owned())
            }
            _ => None,
        })
    }

    /// The screen as a reader draws it, status band and all.
    fn laid_out(screen: &kobo_sdk::Screen, metrics: &DisplayMetrics) -> kobo_ui::Layout {
        screen.layout_with(metrics, &Chrome::measuring(false))
    }

    /// The sheet's title as the panel draws it, if the sheet is up.
    fn sheet_title(screen: &kobo_sdk::Screen, metrics: &DisplayMetrics) -> Option<String> {
        laid_out(screen, metrics)
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::OverlayTitle)
            .map(|node| node.text_lines.join(" ").replace('\u{a0}', " "))
    }

    /// Every change on the sheet, each as the words the panel drew for it,
    /// in order.
    fn changes_drawn(screen: &kobo_sdk::Screen, metrics: &DisplayMetrics) -> Vec<String> {
        let layout = laid_out(screen, metrics);
        let overlay = screen.overlay.as_ref().expect("the sheet is up");
        overlay
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::RichText { id, .. } => Some(*id),
                _ => None,
            })
            .map(|id| {
                layout
                    .nodes
                    .iter()
                    .filter(|node| node.id == id && matches!(node.kind, LayoutKind::RichText(_)))
                    .flat_map(|node| node.text_lines.iter())
                    .flat_map(|run| run.split_whitespace())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|words| !words.is_empty())
            .collect()
    }

    fn offers_done(screen: &kobo_sdk::Screen, metrics: &DisplayMetrics) -> bool {
        laid_out(screen, metrics).nodes.iter().any(
            |node| matches!(node.kind, LayoutKind::Button(action, ..) if action == action_id(DONE)),
        )
    }

    #[test]
    fn an_updated_reader_is_shown_what_is_new_over_the_grid_once_the_store_has_answered() {
        let mut runner = updated(CLARA_BW_METRICS);
        let started = runner.start();
        assert!(asks_what_was_seen(&started));
        let home = painted(started);
        assert!(
            home.overlay.is_none(),
            "a sheet before the store said it was owed"
        );

        // Nothing under that key is a reader updated from a release that had
        // no sheet, which is every reader the first time.
        let shown = painted(runner.store_result(seen(None)));
        assert_eq!(
            sheet_title(&shown, &CLARA_BW_METRICS).as_deref(),
            Some("What's new in Cobalt 0.3.41")
        );
        let notes = parse(NOTES).expect("well formed");
        let written: Vec<String> = notes.changes.iter().map(Change::written).collect();
        assert_eq!(changes_drawn(&shown, &CLARA_BW_METRICS), written);
        for lead in [
            "Light:",
            "A calmer top bar:",
            "Larger readers:",
            "Tailscale:",
        ] {
            assert!(says(&shown, lead), "{lead} is not on the sheet");
        }
        assert!(offers_done(&shown, &CLARA_BW_METRICS));

        // A space under the title, the changes, one button, and nothing
        // else to press, read or look at.
        let overlay = shown.overlay.as_ref().expect("the sheet is up");
        assert_eq!(overlay.nodes.len(), notes.changes.len() + 2);
        assert!(matches!(overlay.nodes.first(), Some(Node::Spacer { .. })));
        assert!(matches!(
            overlay.nodes.last(),
            Some(Node::Button { label, .. }) if label == "Done"
        ));
    }

    #[test]
    fn the_screen_under_the_sheet_is_the_screen_without_it() {
        let mut runner = updated(CLARA_BW_METRICS);
        let home = painted(runner.start());
        let shown = painted(runner.store_result(seen(None)));
        assert_eq!(
            kobo_sdk::Screen {
                overlay: None,
                ..shown.clone()
            },
            home,
            "showing the sheet changed the screen under it"
        );
        // And a launcher that owes no sheet sends exactly what it sent
        // before there was one to owe.
        let mut quiet = AppRunner::new(released(NOTES, "0.3.40"));
        assert_eq!(painted(quiet.start()), home);
        let after = painted(runner.action(action_id(DONE)));
        assert_eq!(after, home, "putting the sheet away left something behind");
    }

    #[test]
    fn done_puts_the_sheet_away_and_writes_the_version_down() {
        let mut runner = updated(CLARA_BW_METRICS);
        runner.start();
        let shown = painted(runner.store_result(seen(None)));
        // The button is under the finger, not under something else.
        let layout = laid_out(&shown, &CLARA_BW_METRICS);
        let button = layout
            .nodes
            .iter()
            .find(|node| matches!(node.kind, LayoutKind::Button(action, ..) if action == action_id(DONE)))
            .expect("the sheet has its button")
            .rect;
        assert_eq!(
            layout.hit_test(button.x + button.width / 2, button.y + button.height / 2),
            Some(action_id(DONE))
        );

        let commands = runner.action(action_id(DONE));
        assert_eq!(written_down(&commands).as_deref(), Some("0.3.41"));
        assert!(painted(commands).overlay.is_none());
        // Nothing brings it back while the launcher runs: not the list of
        // apps arriving, not the panel coming back from an application.
        runner.device_result(installed(&LONG_NAMES));
        runner.action(action_id(&opening(ENTRIES[STORE].name)));
        let behind = painted(runner.lifecycle(Lifecycle::Background));
        assert!(behind.overlay.is_none());
        assert!(repainted(runner.lifecycle(Lifecycle::Foreground))
            .is_none_or(|screen| screen.overlay.is_none()));
    }

    #[test]
    fn the_runtimes_back_puts_the_sheet_away_as_done_does() {
        let mut runner = updated(CLARA_BW_METRICS);
        runner.start();
        runner.store_result(seen(None));
        let commands = runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(written_down(&commands).as_deref(), Some("0.3.41"));
        assert!(painted(commands).overlay.is_none());
        // With no sheet up, Back on the grid writes nothing.
        assert_eq!(written_down(&runner.action(kobo_sdk::ActionId::BACK)), None);
    }

    #[test]
    fn a_sheet_that_was_put_away_does_not_come_back_at_the_next_start() {
        let mut runner = updated(CLARA_BW_METRICS);
        assert!(asks_what_was_seen(&runner.start()));
        assert!(repainted(runner.store_result(seen(Some("0.3.41")))).is_none());
        assert!(runner.app().unseen.is_none());
        // What was seen for the release before does not count for this one.
        let mut runner = updated(CLARA_BW_METRICS);
        runner.start();
        assert!(painted(runner.store_result(seen(Some("0.3.40"))))
            .overlay
            .is_some());
    }

    #[test]
    fn notes_for_another_version_are_never_shown_and_the_store_is_never_asked() {
        // A release cut without new notes: the file still describes the
        // release before it, or the one after.
        for running in ["0.3.40", "0.3.42"] {
            let mut runner = AppRunner::new(released(NOTES, running));
            let started = runner.start();
            assert!(!asks_what_was_seen(&started), "{running}");
            assert!(painted(started).overlay.is_none(), "{running}");
        }
        // The same for a file that does not parse.
        let mut runner = AppRunner::new(released("0.3.41\nNo lead here.\n", "0.3.41"));
        assert!(!asks_what_was_seen(&runner.start()));
    }

    #[test]
    fn this_build_asks_the_store_only_if_its_own_notes_are_for_its_own_version() {
        let notes = parse(include_str!("../whats-new.txt")).expect("the committed notes parse");
        let mut runner = AppRunner::new(Launcher::default());
        assert_eq!(
            asks_what_was_seen(&runner.start()),
            notes.version == env!("CARGO_PKG_VERSION")
        );
    }

    #[test]
    fn a_store_that_cannot_be_read_shows_no_sheet() {
        let mut runner = updated(CLARA_BW_METRICS);
        runner.start();
        let commands = runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
        assert!(repainted(commands).is_none());
        assert!(runner.app().unseen.is_none());
    }

    #[test]
    fn the_sheet_is_drawn_over_the_grid_and_over_nothing_else() {
        // The answer arrives while an application is starting: the splash
        // stays as it is, and the sheet is on the grid when the grid is back.
        let mut runner = updated(CLARA_BW_METRICS);
        runner.start();
        let splash = painted(runner.action(action_id(&opening(ENTRIES[STORE].name))));
        assert!(splash.overlay.is_none());
        assert!(repainted(runner.store_result(seen(None))).is_none_or(|screen| screen == splash));
        assert!(matches!(runner.app().view, View::Starting(STORE)));
        let home = painted(runner.action(action_id("back")));
        assert!(sheet_title(&home, &CLARA_BW_METRICS).is_some());

        // The Notifications list and its question never carry it, and the
        // question is the only dialogue on that screen.
        let list = painted(runner.notices(kept(true)));
        assert!(list.overlay.is_none());
        let asking = painted(runner.action(action_id("clear-notifications")));
        assert_eq!(
            sheet_title(&asking, &CLARA_BW_METRICS).as_deref(),
            Some("Clear all notifications?")
        );
        // Back in the list is the list's own, and writes nothing down.
        runner.action(action_id("keep-notifications"));
        let home = runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(written_down(&home), None);
        assert!(sheet_title(&painted(home), &CLARA_BW_METRICS).is_some());
    }

    /// How many changes the sheet on `screen` was sent with.
    fn changes_sent(screen: &kobo_sdk::Screen) -> usize {
        screen.overlay.as_ref().map_or(0, |sheet| {
            sheet
                .nodes
                .iter()
                .filter(|node| matches!(node, Node::RichText { .. }))
                .count()
        })
    }

    /// Fails unless the sheet's frame lies between the two bars with a
    /// screen margin to spare at each end.
    fn assert_between_the_bars(screen: &kobo_sdk::Screen, metrics: &DisplayMetrics, what: &str) {
        let layout = laid_out(screen, metrics);
        let frame = layout
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::Overlay)
            .unwrap_or_else(|| panic!("{what}: the sheet has no frame"))
            .rect;
        let under_the_top_bar = layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::TopBar | LayoutKind::BarRule))
            .map(|node| node.rect.y + node.rect.height)
            .max()
            .unwrap_or_else(|| panic!("{what}: no top bar"));
        let over_the_bottom_bar = layout
            .nodes
            .iter()
            .filter(|node| node.kind == LayoutKind::NavBar)
            .map(|node| node.rect.y)
            .min()
            .unwrap_or_else(|| panic!("{what}: no bottom bar"));
        let clearance = metrics.screen_margin();
        assert!(
            frame.y >= under_the_top_bar + clearance,
            "{what}: the sheet starts at {}, and the top bar ends at {under_the_top_bar}",
            frame.y
        );
        assert!(
            frame.y + frame.height <= over_the_bottom_bar - clearance,
            "{what}: the sheet ends at {}, and the bottom bar starts at {over_the_bottom_bar}",
            frame.y + frame.height
        );
    }

    /// Fails unless nothing a finger can do writes the notes down as seen.
    fn assert_nothing_is_written_down(runner: &mut AppRunner<Launcher>, what: &str) {
        for action in [action_id(DONE), kobo_sdk::ActionId::BACK] {
            assert_eq!(
                written_down(&runner.action(action)),
                None,
                "{what}: notes that were never shown were marked as seen"
            );
        }
        assert!(
            runner.app().unseen.is_some(),
            "{what}: the notes were let go"
        );
    }

    /// Names the panel a test process was started to check.
    const PANEL: &str = "KOBO_LAUNCHER_TEST_PANEL";

    /// Runs the ignored test `test` once for every supported panel, each in
    /// a process of its own.
    ///
    /// Type is sized once for a whole process, for the first panel a runner
    /// is made for. A loop over the panels in one process therefore measures
    /// every one of them in a Clara's type, which on a Nia's coarser panel
    /// is two fifths too large: such a loop said this sheet had room for one
    /// change where a Nia draws three. What is asked here is whether words
    /// fit, so each panel is asked in its own type.
    fn on_every_panel_in_a_process_of_its_own(test: &str) {
        let tests = std::env::current_exe().expect("the test binary has a path");
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let output = std::process::Command::new(&tests)
                .args([&format!("tests::{test}"), "--exact", "--ignored"])
                .env(PANEL, profile.id)
                .output()
                .expect("the test binary runs");
            let said = String::from_utf8_lossy(&output.stdout);
            // A name that matches nothing runs nothing and succeeds.
            assert!(
                output.status.success() && said.contains("1 passed"),
                "{}:\n{said}",
                profile.id
            );
        }
    }

    /// The panel this process was started for, upright and then sideways:
    /// the Clara BW when it was started for none, which is the panel every
    /// other test here sizes its type for.
    fn this_panel() -> [(String, DisplayMetrics); 2] {
        let id = std::env::var(PANEL).unwrap_or_else(|_| "clara-bw-391".to_owned());
        let mut poses = panels().into_iter().filter(|(name, _)| {
            name.strip_suffix(" portrait") == Some(id.as_str())
                || name.strip_suffix(" landscape") == Some(id.as_str())
        });
        let upright = poses.next().expect("the panel is a supported one");
        let sideways = poses.next().expect("every panel has two poses");
        [upright, sideways]
    }

    /// In both poses, so on the six inch Nia's 758 by 1024 pixels as well,
    /// which upright or sideways is the least room any supported reader has.
    #[test]
    fn at_every_text_size_on_every_panel_the_sheet_is_whole_between_the_bars_or_is_not_there() {
        on_every_panel_in_a_process_of_its_own(
            "at_every_text_size_this_panel_shows_the_sheet_whole_between_the_bars_or_not_at_all",
        );
    }

    #[test]
    #[ignore = "run once for each panel, in a process of its own, by the test above"]
    fn at_every_text_size_this_panel_shows_the_sheet_whole_between_the_bars_or_not_at_all() {
        let notes = parse(NOTES).expect("well formed");
        let written: Vec<String> = notes.changes.iter().map(Change::written).collect();
        for (name, metrics) in this_panel() {
            for scale in TextScale::STEPS {
                let metrics = DisplayMetrics {
                    text_scale: scale,
                    ..metrics
                };
                let what = format!("{name} {scale:?}");
                let mut runner = updated(metrics);
                let home = painted(runner.start());
                // The grid is already showing, so no sheet is no new screen.
                let Some(shown) = repainted(runner.store_result(seen(None))) else {
                    assert_nothing_is_written_down(&mut runner, &what);
                    continue;
                };
                assert_eq!(
                    sheet_title(&shown, &metrics).as_deref(),
                    Some("What's new in Cobalt 0.3.41"),
                    "{what}: the title was cut"
                );
                assert!(
                    offers_done(&shown, &metrics),
                    "{what}: the sheet cannot be closed"
                );
                // What is drawn is the first changes, each to its last
                // word: one given up is given up whole, from the end.
                let drawn = changes_drawn(&shown, &metrics);
                assert_eq!(
                    drawn,
                    written[..drawn.len()],
                    "{what}: a change was cut short"
                );
                assert_eq!(
                    drawn.len(),
                    changes_sent(&shown),
                    "{what}: a change was sent and not drawn"
                );
                assert!(
                    !drawn.is_empty(),
                    "{what}: the sheet has a title and nothing under it"
                );
                assert_between_the_bars(&shown, &metrics, &what);
                // The sheet gives the renderer nothing new to say about the
                // screen but one thing: the grid's own inks and the sheet's
                // surface make five by its count, which is advice about
                // telling greys apart and not about anything being lost.
                let chrome = Chrome::measuring(false);
                let under = home.diagnostics(&metrics, &chrome).issues;
                let issues = shown.diagnostics(&metrics, &chrome).issues;
                assert!(
                    issues.iter().all(|issue| under.contains(issue)
                        || matches!(issue.kind, LayoutIssueKind::ToneBudget { .. })),
                    "{what}: {issues:?}"
                );
            }
        }
    }

    #[test]
    fn at_the_largest_text_size_changes_are_given_up_to_keep_the_sheet_off_the_bars() {
        let metrics = DisplayMetrics {
            text_scale: TextScale::Largest,
            ..CLARA_BW_METRICS
        };
        let mut runner = updated(metrics);
        runner.start();
        let shown = painted(runner.store_result(seen(None)));
        let drawn = changes_drawn(&shown, &metrics);
        // All four would be drawn whole on this panel, but only by a sheet
        // that lies across the launcher's name and its bell.
        assert!(
            (1..4).contains(&drawn.len()),
            "{} changes at the largest size",
            drawn.len()
        );
        assert_eq!(
            drawn[0],
            "Light: set the front light's brightness from Settings."
        );
        assert_between_the_bars(&shown, &metrics, "Clara BW at the largest size");
        assert!(offers_done(&shown, &metrics));
    }

    #[test]
    fn where_not_one_change_fits_between_the_bars_there_is_no_sheet_and_nothing_is_marked_seen() {
        // No reader is this short. It stands for any panel and text size
        // with less room between the bars than a title, a change and a
        // button take.
        let cramped = DisplayMetrics {
            height: 620,
            text_scale: TextScale::Largest,
            ..CLARA_BW_METRICS
        };
        let mut runner = updated(cramped);
        let home = painted(runner.start());
        assert!(home.overlay.is_none());
        assert!(
            repainted(runner.store_result(seen(None))).is_none(),
            "a sheet, or half of one, was drawn where none fits"
        );
        assert_nothing_is_written_down(&mut runner, "a cramped panel");
        // Coming back to the grid tries again, and still finds no room.
        runner.action(action_id(&opening(ENTRIES[STORE].name)));
        let back = painted(runner.action(action_id("back")));
        assert!(back.overlay.is_none());
        assert_nothing_is_written_down(&mut runner, "a cramped panel, back on the grid");

        // The same reader with room: the notes were never marked, so they
        // are still owed, and now they are shown.
        let mut runner = updated(CLARA_BW_METRICS);
        runner.start();
        assert!(painted(runner.store_result(seen(None))).overlay.is_some());
    }

    #[test]
    fn the_title_stands_at_least_as_far_from_the_first_change_as_changes_do_from_each_other() {
        let mut wrapped_titles = 0;
        for (name, metrics) in panels() {
            for scale in TextScale::STEPS {
                let metrics = DisplayMetrics {
                    text_scale: scale,
                    ..metrics
                };
                let mut runner = updated(metrics);
                runner.start();
                let Some(shown) = repainted(runner.store_result(seen(None))) else {
                    continue;
                };
                if changes_sent(&shown) < 2 {
                    continue;
                }
                let layout = laid_out(&shown, &metrics);
                let title = layout
                    .nodes
                    .iter()
                    .find(|node| node.kind == LayoutKind::OverlayTitle)
                    .expect("the sheet has a title");
                wrapped_titles += usize::from(title.text_lines.len() == 2);
                // Each change's words, as the top of its first line and the
                // foot of its last.
                let spans: Vec<(i32, i32)> = shown
                    .overlay
                    .iter()
                    .flat_map(|sheet| &sheet.nodes)
                    .filter_map(|node| match node {
                        Node::RichText { id, .. } => Some(*id),
                        _ => None,
                    })
                    .map(|id| {
                        let lines = layout.nodes.iter().filter(|node| {
                            node.id == id
                                && matches!(node.kind, LayoutKind::RichText(_))
                                && !node.text_lines.is_empty()
                        });
                        lines.fold((i32::MAX, i32::MIN), |(top, foot), node| {
                            (
                                top.min(node.rect.y),
                                foot.max(node.rect.y + node.rect.height),
                            )
                        })
                    })
                    .collect();
                let under_the_title = spans[0].0 - (title.rect.y + title.rect.height);
                for pair in spans.windows(2) {
                    let between = pair[1].0 - pair[0].1;
                    assert!(
                        under_the_title >= between,
                        "{name} {scale:?}: {under_the_title} under the title, \
                         {between} between two changes"
                    );
                }
            }
        }
        assert!(
            wrapped_titles > 0,
            "no size was checked with the title on two lines"
        );
    }

    #[test]
    fn the_committed_notes_are_shown_whole_at_the_default_size_on_every_panel() {
        on_every_panel_in_a_process_of_its_own(
            "the_committed_notes_are_shown_whole_at_the_default_size_on_this_panel",
        );
    }

    /// Upright, which is how the launcher is drawn: it asks for no pose of
    /// its own. Sideways there is a third less room between the bars, and
    /// the sheet gives up its last change there as it does at a large text
    /// size.
    #[test]
    #[ignore = "run once for each panel, in a process of its own, by the test above"]
    fn the_committed_notes_are_shown_whole_at_the_default_size_on_this_panel() {
        let committed = include_str!("../whats-new.txt");
        let notes = parse(committed).expect("the committed notes parse");
        let written: Vec<String> = notes.changes.iter().map(Change::written).collect();
        let [(name, metrics), _] = this_panel();
        let mut runner = AppRunner::with_metrics(released(committed, &notes.version), metrics);
        runner.start();
        let shown = repainted(runner.store_result(seen(None)));
        let drawn = shown
            .as_ref()
            .map_or_else(Vec::new, |shown| changes_drawn(shown, &metrics));
        assert_eq!(
            drawn,
            written,
            "{name}: examples/launcher/whats-new.txt does not fit between this panel's \
             bars at the default text size, so only its first {} changes would be \
             shown. Shorten a change or drop one.",
            drawn.len()
        );
    }

    fn notice(
        id: u64,
        title: &str,
        unread: bool,
        target: kobo_sdk::NoticeTarget,
    ) -> kobo_sdk::Notice {
        kobo_sdk::Notice {
            id,
            heading: "Article arrived".to_owned(),
            title: title.to_owned(),
            detail: "example.com".to_owned(),
            glyph: Glyph::Book,
            at: kobo_sdk::clock::Clock::now(&kobo_sdk::clock::SystemClock::reader())
                .map_or(0, |now| now.unix_millis),
            unread,
            target,
        }
    }

    fn kept(open: bool) -> kobo_sdk::NoticeList {
        kobo_sdk::NoticeList {
            entries: vec![
                notice(2, "Notes on bread", true, kobo_sdk::NoticeTarget::Ready),
                notice(
                    1,
                    "A walk in the hills",
                    false,
                    kobo_sdk::NoticeTarget::Gone,
                ),
            ],
            open,
        }
    }

    fn says(screen: &kobo_sdk::Screen, words: &str) -> bool {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::with_back(false))
            .nodes
            .iter()
            .any(|node| node.text_lines.iter().any(|line| line.contains(words)))
    }

    #[test]
    fn unread_notices_leave_room_for_the_start_page_choice() {
        let mut runner = AppRunner::new(Launcher {
            books_first: true,
            ..Launcher::default()
        });
        let _ = runner.start();
        let home = painted(runner.notices(kept(false)));
        assert!(says(&home, "1 new"));
        assert!(says(&home, "Start with Apps"));
    }

    #[test]
    fn a_full_list_that_is_all_new_says_at_least_that_many_and_still_fits_the_bar() {
        let full = |unread: usize| kobo_sdk::NoticeList {
            entries: (0..kobo_sdk::MAX_NOTICES)
                .map(|index| {
                    notice(
                        u64::try_from(index).unwrap(),
                        "Notes on bread",
                        index < unread,
                        kobo_sdk::NoticeTarget::Ready,
                    )
                })
                .collect(),
            open: false,
        };
        assert_eq!(
            super::notices::unread_label(&full(kobo_sdk::MAX_NOTICES)).as_deref(),
            Some("100+ new")
        );
        assert_eq!(
            super::notices::unread_label(&full(kobo_sdk::MAX_NOTICES - 1)).as_deref(),
            Some("99 new"),
            "one seen entry means the count is exact"
        );
        let mut runner = AppRunner::new(Launcher::default());
        let _ = runner.start();
        let home = painted(runner.notices(full(kobo_sdk::MAX_NOTICES)));
        assert!(says(&home, "100+ new"));
        assert!(!home
            .diagnostics(&CLARA_BW_METRICS, &Chrome::with_back(false))
            .has_errors());
    }

    #[test]
    fn the_bell_appears_only_once_the_runtime_has_said_it_keeps_notices() {
        let mut runner = AppRunner::new(Launcher::default());
        let home = painted(runner.start());
        assert!(
            !says(&home, "Notifications"),
            "a bell under a runtime that keeps none"
        );
        let home = painted(runner.notices(kept(false)));
        assert!(says(&home, "Notifications"));
        assert!(says(&home, "1 new"));
        // Nothing was asked of the runtime just for being told.
        assert!(!runner
            .notices(kept(false))
            .iter()
            .any(|command| matches!(command, Command::Device(_))));
    }

    #[test]
    fn opening_the_list_marks_it_read_but_keeps_what_was_new_marked_for_this_visit() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.notices(kept(false));
        let commands = runner.action(action_id("notifications"));
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::MarkNoticesRead))));
        let list = painted(commands);
        assert!(says(&list, "Today"));
        assert!(says(&list, "Notes on bread"));
        assert!(says(&list, "New"));
        assert!(says(&list, "No longer on this reader"));
        // The runtime answers with everything read, and the screen does not
        // move: the mark stays for the rest of this visit.
        let mut read = kept(false);
        for entry in &mut read.entries {
            entry.unread = false;
        }
        assert!(repainted(runner.notices(read)).is_none());
    }

    #[test]
    fn a_card_standing_for_several_opens_the_list_from_anywhere_in_the_launcher() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        let list = painted(runner.notices(kept(true)));
        assert!(says(&list, "Clear all"));
        assert!(matches!(runner.app().view, View::Notices { .. }));
    }

    #[test]
    fn a_row_opens_its_article_and_a_row_whose_article_is_gone_does_nothing() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.notices(kept(true));
        assert!(runner.app().fresh.contains(&2));
        let opened = runner.action(action_id(&super::notices::opening(2)));
        assert!(opened.iter().any(|command| matches!(
            command,
            Command::Device(DeviceRequest::OpenNotice { id: 2 })
        )));
        // Back from the article finds the row no longer marked New.
        assert!(!runner.app().fresh.contains(&2));
        assert!(runner
            .app()
            .notices
            .as_ref()
            .and_then(|list| list.entries.iter().find(|notice| notice.id == 2))
            .is_some_and(|notice| !notice.unread));
        let gone = runner.action(action_id(&super::notices::opening(1)));
        assert!(!gone
            .iter()
            .any(|command| matches!(command, Command::Device(_))));
    }

    #[test]
    fn clearing_the_list_asks_first_and_keeping_changes_nothing() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.notices(kept(true));
        let asking = painted(runner.action(action_id("clear-notifications")));
        assert!(says(&asking, "Clear all notifications?"));
        let kept_list = runner.action(action_id("keep-notifications"));
        assert!(!kept_list
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ClearNotices))));
        assert!(says(&painted(kept_list), "Notes on bread"));
        runner.action(action_id("clear-notifications"));
        let cleared = runner.action(action_id("clear-notifications-confirmed"));
        assert!(cleared
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::ClearNotices))));
        assert!(says(&painted(cleared), "Nothing new"));
    }

    #[test]
    fn the_list_and_the_bell_fit_every_panel_at_the_largest_text() {
        for (name, metrics) in panels() {
            let metrics = DisplayMetrics {
                text_scale: TextScale::Largest,
                ..metrics
            };
            let mut runner = AppRunner::with_metrics(Launcher::default(), metrics);
            runner.start();
            let home = painted(runner.notices(kept(false)));
            let layout = home.layout_with(&metrics, &Chrome::with_back(false));
            let bell = action_id("notifications");
            assert!(
                layout
                    .nodes
                    .iter()
                    .any(|node| node.kind.acts_on() == Some(bell)),
                "{name}: no bell"
            );
            assert!(
                layout
                    .nodes
                    .iter()
                    .any(|node| node.kind == LayoutKind::TopBarTitle
                        && node.text_lines.iter().any(|line| line == "Cobalt")),
                "{name}: the bell pushed the title out"
            );
            let list = painted(runner.action(bell));
            let layout = list.layout_with(&metrics, &Chrome::with_back(true));
            for action in [
                action_id("clear-notifications"),
                action_id(&super::notices::opening(2)),
            ] {
                assert!(
                    layout
                        .nodes
                        .iter()
                        .any(|node| node.kind.acts_on() == Some(action)),
                    "{name}: {action:?} is not reachable"
                );
            }
        }
    }
}
