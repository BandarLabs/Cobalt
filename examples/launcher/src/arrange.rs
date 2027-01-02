//! Stable app positions, a searchable drawer and one optional Home display.
use crate::{
    landing::{self, Page, Stands, Thing, Tile},
    left, notices, opening, Launcher, View, BROWSER, SETTINGS, STORE,
};
use kobo_sdk::{
    action_id,
    keyboard::{Keyboard, Pressed},
    on_home::{self, Newer, SUGGESTIONS},
    ActionId, Context, Glyph, HomeDisplay, Key, KeyPress, NoticeTarget, PictureHandle, Place,
    Position, Room, Screen, ScreenBuilder, StoreResult,
};
use std::collections::BTreeMap;

pub const MENU: &str = "home-menu";
pub const PINS: &str = "pinned-apps";
pub use on_home::SELECTED;
/// The field of the search.
const SEARCHED: &str = "search-typed";
/// More than fit above the keys of any reader.
const MOST_FOUND: usize = 7;

#[derive(Default)]
pub(super) struct Layout {
    pub(super) menu: bool,
    pins: Option<Vec<String>>,
    moving: Option<String>,
    selected: String,
    pending_preview: Option<String>,
    retried_preview: bool,
    // One in-flight read per key. A save during that read queues a fresh one.
    waiting: BTreeMap<String, bool>,
    snapshots: BTreeMap<String, HomeDisplay>,
    editor: Option<Editor>,
    sheet: usize,
    pages: usize,
    tab: usize,
    /// The keys of the search, while it is up. The launcher draws them itself
    /// because the apps are found again with each letter, and a field that the
    /// runtime draws only tells of the whole word.
    search: Option<Keyboard>,
    query: String,
    /// Whether the keys of a real keyboard come here, which is only while the
    /// search is up: on Home they turn pages and go back.
    listening: bool,
    /// The app that was opened to set up its display and came back without one.
    unready: Option<String>,
}

/// One display that may be put on Home.
struct Choice {
    id: String,
    app: String,
    /// What it would show, for one that has nothing to show yet.
    shows: String,
    glyph: Glyph,
    standing: Standing,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Standing {
    Ready,
    OpenFirst,
    InStore,
}
type Row = (String, String, String, Glyph);

/// Use the launcher silhouette in the editor too. Only draw the visible
/// rows and reuse the picture slots on the next page.
fn app_lead(cx: &mut Context, slot: usize, id: &str, glyph: Glyph) -> kobo_ui::RowLead {
    let mut picture = || {
        let room = Room {
            width: 80,
            height: 80,
            across: 80,
        };
        let mut on = kobo_sdk::Drawing::new(room, false)?;
        on.app_mark((10, 10), id, glyph, 60, [0; 3]);
        cx.put_picture_shown(
            PictureHandle(60 + u32::try_from(slot).ok()?),
            80,
            80,
            on.finish()?.into_planes().0,
            None,
        )
    };
    picture().map_or_else(|| glyph.into(), |p| kobo_ui::RowLead::Picture(p, glyph))
}

/// The mark of an app that is not here to say its own.
fn suggested_glyph(id: &str) -> Glyph {
    match id {
        "lichess" => Glyph::ChessWhiteKnight,
        BROWSER => Glyph::Globe,
        "homepanel" => Glyph::House,
        "todo" => Glyph::Checklist,
        "habits" => Glyph::CalendarCheck,
        "rss" => Glyph::Rss,
        "sudoku" => Glyph::CellGrid,
        "nonograms" => Glyph::CluedGrid,
        "draft" => Glyph::Note,
        "deck" => Glyph::Remote,
        "frame" => Glyph::Photo,
        _ => Glyph::App,
    }
}

enum Editor {
    Apps,
    Pins,
    QuickMove,
    Displays,
    Recent,
}

impl Layout {
    pub fn reset(&mut self) {
        self.menu = false;
        self.editor = None;
        self.moving = None;
        self.sheet = 0;
        self.tab = 0;
        self.query.clear();
        self.search = None;
        self.unready = None;
    }
    pub fn display_changed(&mut self, cx: &mut Context, app: &str) {
        // A save can finish after our foreground reads, including the retry.
        if self.selected == app
            || self.pending_preview.as_deref() == Some(app)
            || matches!(self.editor, Some(Editor::Displays))
        {
            if let Some(key) = on_home::display_key(app) {
                if let Some(stale) = self.waiting.get_mut(&key) {
                    *stale = true;
                } else {
                    self.request(cx, key);
                }
            }
        }
    }

    pub fn gathering_displays(&self) -> bool {
        matches!(self.editor, Some(Editor::Displays)) && !self.waiting.is_empty()
    }
    fn request(&mut self, cx: &mut Context, key: String) {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.waiting.entry(key) {
            cx.store().load(entry.key().clone());
            entry.insert(false);
        }
    }
    pub fn refresh(&mut self, context: &mut Context) {
        if let Some(key) = on_home::display_key(&self.selected) {
            self.request(context, key);
        }
        if let Some(key) = self
            .pending_preview
            .as_deref()
            .and_then(on_home::display_key)
        {
            self.request(context, key);
        }
    }
    fn choose(&mut self, context: &mut Context, id: &str) {
        id.clone_into(&mut self.selected);
        context.store().save(SELECTED, id);
        self.reset();
    }
    pub fn loaded(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> bool {
        let value = match result {
            StoreResult::Loaded { value, .. } => value.as_deref(),
            _ => None,
        };
        if key == PINS {
            self.pins = value.map(|data| {
                String::from_utf8_lossy(data)
                    .lines()
                    .take(8)
                    .map(str::to_owned)
                    .collect()
            });
        } else if key == SELECTED {
            self.selected = String::from_utf8_lossy(value.unwrap_or_default()).into_owned();
            self.refresh(context);
        } else if let Some(id) = key.strip_prefix(on_home::DISPLAY_PREFIX) {
            if self.waiting.remove(key) == Some(true) {
                self.request(context, key.to_owned());
                return true;
            }
            if let Some(snapshot) = value.and_then(HomeDisplay::decode) {
                self.snapshots.insert(id.into(), snapshot);
            } else {
                self.snapshots.remove(id);
            }
            if self.pending_preview.as_deref() == Some(id) {
                // The app leaving the foreground may still be saving its first
                // display. Queue one more read behind the other startup replies.
                if !self.retried_preview
                    && matches!(result, StoreResult::Loaded { value: None, .. })
                {
                    self.retried_preview = true;
                    self.request(context, key.to_owned());
                    return true;
                }
                self.retried_preview = false;
                self.pending_preview = None;
                // Opening the app was the last step of choosing it, so what it
                // shows goes on Home without being asked for once more.
                if self.snapshots.contains_key(id) {
                    self.choose(context, id);
                } else {
                    self.unready = Some(id.into());
                    self.editor = Some(Editor::Displays);
                }
            } else if self.unready.as_deref() == Some(id)
                && matches!(self.editor, Some(Editor::Displays))
                && self.snapshots.contains_key(id)
            {
                // Its first display was saved after both reads. It is still
                // the one that was chosen, for as long as the choices are up
                // and no other has been tapped.
                self.choose(context, id);
            }
        } else {
            return false;
        }
        true
    }
}

impl Launcher {
    fn available(&self) -> Vec<Tile> {
        let mut all = vec![
            Tile {
                name: "articles".into(),
                label: "Articles".into(),
                glyph: Glyph::News,
                badge: None,
            },
            Tile {
                name: BROWSER.into(),
                label: "Browse".into(),
                glyph: Glyph::Globe,
                badge: None,
            },
        ];
        // Building a launch screen's summary and permissions for each
        // icon used to allocate even for apps outside the visible page.
        let built_in = crate::ENTRIES
            .iter()
            .map(|a| (a.name, a.title, a.label, a.glyph));
        let installed = self
            .installed
            .iter()
            .map(|a| (a.id.as_str(), a.title.as_str(), a.label.as_str(), a.glyph));
        for (name, title, label, glyph) in built_in.chain(installed) {
            if matches!(name, "books" | "settings" | "store" | "articles" | BROWSER) {
                continue;
            }
            let label = if matches!(name, "homepanel" | "audiobook") {
                title
            } else {
                label
            };
            all.push(Tile {
                name: name.into(),
                label: label.into(),
                glyph,
                badge: None,
            });
        }
        all.sort_by_cached_key(|a| a.label.to_lowercase());
        all
    }

    fn pins(&self, all: &[Tile]) -> Vec<Tile> {
        if let Some(ids) = &self.layout.pins {
            return ids
                .iter()
                .filter_map(|id| all.iter().find(|a| a.name == *id).cloned())
                .collect();
        }
        let mut apps: Vec<_> = all.iter().collect();
        let preferred = [
            BROWSER,
            "articles",
            "rss",
            "frame",
            "homepanel",
            "deck",
            "sudoku",
            "todo",
        ];
        apps.sort_by_key(|a| {
            preferred
                .iter()
                .position(|n| *n == a.name)
                .unwrap_or(usize::MAX)
        });
        apps.into_iter().take(8).cloned().collect()
    }

    fn recent_tiles(&self, all: &[Tile]) -> Vec<Tile> {
        self.recent
            .iter()
            .filter(|id| self.counts.get(*id) != Some(&0))
            .filter_map(|id| all.iter().find(|a| a.name == *id).cloned())
            .collect()
    }

    /// Home is page zero. The drawer always has at least its empty page.
    /// Only materialize the requested page, including after a list shrinks.
    pub(super) fn landing_page(&self, context: &Context, page: usize) -> (Room, Page) {
        let size = crate::landing_size(context);
        let mut all = self.available();
        if page > 0 {
            match self.layout.tab {
                1 => all = self.pins(&all),
                2 => all = self.recent_tiles(&all),
                _ => {}
            }
            let query = &self.layout.query;
            if !query.is_empty() {
                let needle = query.to_lowercase();
                all.retain(|a| a.label.to_lowercase().contains(&needle));
            }
            let count = all.len();
            let per = landing::app_columns(size.across) * landing::app_rows(size.down());
            let of = count.div_ceil(per).max(1);
            let at = page.min(of) - 1;
            return (
                size,
                Page::Apps {
                    tiles: all.into_iter().skip(at * per).take(per).collect(),
                    tab: self.layout.tab,
                    at,
                    of,
                    count,
                    query: query.clone(),
                },
            );
        }
        let recent = self.recent_tiles(&all);
        let mut things = self.left.recent(context.plays_audio());
        for tile in recent.iter().filter(|t| t.name != self.layout.selected) {
            things.push(Thing {
                cover: None,
                stands: Stands::Glyph(tile.glyph),
                title: tile.label.clone(),
                author: String::new(),
                state: String::new(),
                read: None,
                action: opening(&tile.name),
            });
        }
        let sent = self
            .notices
            .iter()
            .flat_map(|list| &list.entries)
            .filter(|n| n.unread && n.target == NoticeTarget::Ready)
            // A third entry means the two visible rows need a link to the list.
            .take(3)
            .map(|n| Thing {
                cover: None,
                stands: Stands::Glyph(n.glyph),
                title: n.title.clone(),
                author: String::new(),
                state: if n.detail.is_empty() {
                    &n.heading
                } else {
                    &n.detail
                }
                .clone(),
                read: None,
                action: notices::opening(n.id),
            })
            .collect();
        let display = self
            .installed
            .iter()
            .find(|a| a.id == self.layout.selected)
            .and_then(|a| Some((a.title.clone(), self.layout.snapshots.get(&a.id)?.clone())));
        let status = self.home_status();
        (
            size,
            Page::Home(Box::new(landing::Home {
                bell: self.notices.is_some(),
                new: self.unread(),
                display,
                pins: self.pins(&all),
                sent,
                recent: things,
                status,
            })),
        )
    }

    /// Every display there is to choose, the ones that can be seen first.
    fn choices(&self) -> Vec<Choice> {
        let listed = SUGGESTIONS.into_iter().chain(
            self.layout
                .snapshots
                .iter()
                .filter(|(id, _)| !SUGGESTIONS.iter().any(|(known, _)| known == id))
                .map(|(id, shown)| (id.as_str(), shown.title.as_str())),
        );
        let mut choices: Vec<_> = listed
            .filter_map(|(id, shows)| {
                let app = self.installed.iter().find(|app| app.id == id);
                let suggested = SUGGESTIONS.iter().any(|(known, _)| *known == id);
                if app.is_none() && !suggested {
                    return None;
                }
                Some(Choice {
                    id: id.to_owned(),
                    app: app.map_or_else(
                        || match id {
                            BROWSER => "Browse".into(),
                            "homepanel" => "Home Panel".into(),
                            "rss" => "Feeds".into(),
                            _ => id[..1].to_uppercase() + &id[1..],
                        },
                        |app| app.title.clone(),
                    ),
                    shows: shows.to_owned(),
                    glyph: app.map_or_else(|| suggested_glyph(id), |app| app.glyph),
                    standing: if app.is_none() {
                        Standing::InStore
                    } else if self.layout.snapshots.contains_key(id) {
                        Standing::Ready
                    } else {
                        Standing::OpenFirst
                    },
                })
            })
            .collect();
        choices.sort_by_key(|choice| choice.standing);
        choices
    }

    /// What is said beside the name of a display.
    fn said_of(&self, choice: &Choice) -> &'static str {
        match choice.standing {
            _ if self.layout.selected == choice.id => "On Home",
            Standing::Ready => "",
            Standing::InStore => "In Store",
            Standing::OpenFirst if self.layout.unready.as_ref() != Some(&choice.id) => {
                "Open to set up"
            }
            Standing::OpenFirst if self.is_behind(&choice.id) => "Update in Store",
            Standing::OpenFirst => "Nothing to show yet",
        }
    }

    /// Whether the Store has a newer one than is here. An app from before
    /// there were displays is opened in vain.
    fn is_behind(&self, id: &str) -> bool {
        let app = self.installed.iter().find(|app| app.id == id);
        app.is_some_and(kobo_sdk::AppInfo::has_update)
    }

    pub(super) fn go_to(&mut self, context: &Context, place: Place) {
        self.layout.reset();
        self.view = View::Home;
        self.page = 0;
        if place == Place::Apps {
            if self.draws_home(context) {
                self.page = 1;
            } else {
                self.layout.editor = Some(Editor::Apps);
            }
        }
    }

    fn home_status(&self) -> Option<(String, String)> {
        if self.books_first {
            Some(("Start with Home".into(), "start-apps".into()))
        } else {
            match &self.newer {
                Some(Newer::Published(v)) => {
                    Some((format!("Update to Cobalt {v}  ›"), landing::UPDATE.into()))
                }
                Some(Newer::Ready(v)) => Some((
                    format!("Close Cobalt to use {v}  ›"),
                    landing::RESTART.into(),
                )),
                None if self.updates > 0 => Some((
                    format!("App updates · {}  ›", self.updates),
                    landing::APP_UPDATES.into(),
                )),
                None => None,
            }
        }
    }

    // At larger text sizes and in landscape the runtime measures the rows.
    pub(super) fn compact_pins(&mut self, context: &Context) -> Option<Screen> {
        let defaults = self.layout.pins.is_none() && self.layout.selected.is_empty();
        if context.draws_pages() && defaults {
            return None;
        }
        let mut screen = ScreenBuilder::new("launcher")
            .top_bar("Cobalt")
            .top_bar_glyph(MENU, "Home options", Glyph::More);
        let unread = self.notices.as_ref().and_then(notices::unread_label);
        if self.notices.is_some() && unread.is_none() {
            screen = screen.top_bar_glyph(notices::OPEN_LIST, "Notifications", Glyph::Bell);
        }
        let pins = self.pins(&self.available());
        let status = self.home_status();
        let mut rows: Vec<Row> = Vec::new();
        if let Some((title, action)) = status {
            rows.push((
                action,
                title.trim_end_matches("  ›").to_owned(),
                String::new(),
                Glyph::Download,
            ));
        }
        if let Some(count) = unread {
            rows.push((
                notices::OPEN_LIST.to_owned(),
                "Notifications".to_owned(),
                count,
                Glyph::Bell,
            ));
        }
        if defaults {
            // Status rows must not replace the grid or its hold actions.
            let shape = kobo_sdk::TileShape::Square;
            let pages = if rows.is_empty() {
                context.paginate_tiles(pins.len(), shape, true)
            } else {
                screen = screen.rows(rows);
                context.paginate_tiles_under(pins.len(), shape, true, &screen.clone().build())
            };
            self.layout.pages = pages.len();
            self.layout.sheet = self.layout.sheet.min(pages.len().saturating_sub(1));
            let tiles = pages.get(self.layout.sheet)?.iter().map(|&i| {
                let pin = &pins[i];
                let holding = action_id(&crate::held::holding(&pin.name));
                (
                    opening(&pin.name),
                    &pin.label,
                    pin.glyph,
                    move |tile: kobo_sdk::Tile| tile.with_menu(holding),
                )
            });
            let screen = self
                .turns(screen.tile_grid(shape, tiles))?
                .places(Place::Home);
            return Some(self.with_notes(context, screen));
        }
        if let Some(app) = self
            .installed
            .iter()
            .find(|app| app.id == self.layout.selected)
        {
            if let Some(item) = self.layout.snapshots.get(&app.id) {
                rows.push((
                    "open-display".into(),
                    item.title.clone(),
                    item.value.clone(),
                    app.glyph,
                ));
            }
        }
        rows.extend(
            pins.into_iter()
                .map(|app| (opening(&app.name), app.label, String::new(), app.glyph)),
        );
        if rows.is_empty() {
            rows.push((
                "edit-home".into(),
                "Choose apps".into(),
                String::new(),
                Glyph::Plus,
            ));
        }
        self.arranged(context, screen, &rows, Some(Place::Home))
    }

    pub(super) fn organizer(&mut self, context: &mut Context) -> Option<Screen> {
        if let Some(keys) = &self.layout.search {
            return Some(self.search_screen(context, keys));
        }
        let editor = self.layout.editor.as_ref()?;
        let mut screen = ScreenBuilder::new("arrange-home").owns_back(true);
        let rows = match editor {
            Editor::Apps => {
                screen =
                    screen
                        .top_bar("Apps")
                        .top_bar_glyph("search-apps", "Search", Glyph::Search);
                let query = self.layout.query.to_lowercase();
                self.available()
                    .into_iter()
                    .filter(|app| app.label.to_lowercase().contains(&query))
                    .map(|app| (opening(&app.name), app.label, String::new(), app.glyph))
                    .collect()
            }
            Editor::Recent => {
                screen = screen.top_bar("Recent").top_bar_action("done-edit", "Done");
                let mut rows: Vec<_> = self
                    .left
                    .recent(context.plays_audio())
                    .into_iter()
                    .map(|b| (b.action, b.title, b.state, Glyph::Book))
                    .collect();
                let all = self.available();
                for name in &self.recent {
                    if let Some(tile) = all
                        .iter()
                        .find(|t| t.name == *name && self.counts.get(name) != Some(&0))
                    {
                        rows.push((
                            opening(&tile.name),
                            tile.label.clone(),
                            String::new(),
                            tile.glyph,
                        ));
                    }
                }
                rows
            }
            Editor::Displays => {
                screen = screen
                    .top_bar("Home display")
                    .top_bar_action("done-edit", "Done");
                return self.display_choices(context, screen);
            }
            Editor::Pins | Editor::QuickMove => return self.edit_pins(context, screen),
        };
        let place = matches!(editor, Editor::Apps).then_some(Place::Apps);
        self.arranged(context, screen, &rows, place)
    }

    /// The apps that are meant by `typed`: those with a word that begins so,
    /// and then those that have it anywhere in their name.
    fn found(&self, typed: &str) -> Vec<Tile> {
        let typed = typed.trim().to_lowercase();
        let all = self.available();
        if typed.is_empty() {
            return self.recent_tiles(&all);
        }
        let rank = |tile: &Tile| {
            let name = tile.label.to_lowercase();
            if name.starts_with(&typed) {
                Some(0)
            } else if name.split(' ').any(|word| word.starts_with(&typed)) {
                Some(1)
            } else {
                name.contains(&typed).then_some(2)
            }
        };
        let mut found: Vec<_> = all
            .into_iter()
            .filter_map(|tile| Some((rank(&tile)?, tile)))
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, tile)| tile).collect()
    }

    /// The field, what it finds as it is typed in, and the keys.
    fn search_screen(&self, context: &mut Context, keys: &Keyboard) -> Screen {
        let typed = keys.text();
        let found = self.found(typed);
        let base = ScreenBuilder::new("app-search")
            .top_bar("Search apps")
            .owns_back(true)
            .field(SEARCHED, typed, "App name");
        let base = if found.is_empty() {
            base.secondary(if typed.trim().is_empty() {
                "Type the name of an app."
            } else {
                "No app on this reader has that name."
            })
        } else if typed.trim().is_empty() {
            base.section("Recently used")
        } else {
            base
        };
        let mut rows: Vec<_> = (0..)
            .zip(&found)
            .take(MOST_FOUND)
            .map(|(slot, tile)| {
                let lead = app_lead(context, slot, &tile.name, tile.glyph);
                (opening(&tile.name), tile.label.clone(), String::new(), lead)
            })
            .collect();
        // As many as there is room for above the keys, which is fewer where
        // the letters are large.
        let metrics = context.metrics();
        loop {
            let listed = if rows.is_empty() {
                base.clone()
            } else {
                base.clone().rows(rows.clone())
            };
            let screen = listed.keyboard(keys, "Search").build();
            let chrome = kobo_sdk::Chrome::measuring(true);
            if rows.is_empty() || !screen.diagnostics(&metrics, &chrome).has_errors() {
                return screen;
            }
            rows.pop();
        }
    }

    /// Asks for the keys of a real keyboard while the search is up, and gives
    /// them back when it goes.
    pub(super) fn listen(&mut self, cx: &mut Context) {
        let searching = self.layout.search.is_some();
        if self.layout.listening != searching {
            self.layout.listening = searching;
            cx.listen_for_keys(searching);
        }
    }

    /// A letter from a keyboard that is beside the reader.
    pub(super) fn search_key(&mut self, cx: &mut Context, press: KeyPress) {
        let Some(keys) = &mut self.layout.search else {
            return;
        };
        match press.key {
            Key::Backspace => {
                keys.press(action_id(kobo_ui::keyboard::BACKSPACE));
            }
            Key::Enter => return self.search_entered(cx),
            Key::Escape => self.layout.search = None,
            _ => match press.typed() {
                Some(letter) => {
                    keys.type_character(letter);
                }
                None => return,
            },
        }
        self.show(cx);
    }

    /// All that was found, as a page of the drawer.
    fn search_entered(&mut self, cx: &mut Context) {
        if let Some(keys) = self.layout.search.take() {
            keys.text().trim().clone_into(&mut self.layout.query);
            self.layout.sheet = 0;
            self.layout.tab = 0;
            self.page = usize::from(!matches!(self.layout.editor, Some(Editor::Apps)));
        }
        self.show(cx);
    }

    fn display_choices(&mut self, context: &mut Context, screen: ScreenBuilder) -> Option<Screen> {
        let choices = self.choices();
        let screen = if self.layout.selected.is_empty() {
            screen
        } else {
            screen.bottom_action("remove-display", "Remove display")
        };
        if context.draws_pages() {
            self.display_cards(context, screen, &choices)
        } else {
            self.display_rows(context, screen, &choices)
        }
    }

    /// The displays as they look, to choose by eye.
    fn display_cards(
        &mut self,
        context: &mut Context,
        screen: ScreenBuilder,
        choices: &[Choice],
    ) -> Option<Screen> {
        let mut room = context.page_room(true, false);
        room.across -= 96;
        room.width = u32::try_from(room.across).ok()?;
        // How high a picture gets between the bars is asked of one that is
        // taller than any page.
        let metrics = context.metrics();
        let free = |turns: bool| {
            let probe = kobo_sdk::TilePicture::new(PictureHandle(51), room.width, 4 * room.width);
            let mut screen = screen.clone().unframed_picture(probe, 300);
            if turns {
                screen = screen.page_turns("previous", "next").page_position(1, 2);
            }
            let layout = screen
                .build()
                .layout_with(&metrics, &kobo_sdk::Chrome::measuring(true));
            let high = layout
                .nodes
                .iter()
                .find(|node| matches!(node.kind, kobo_ui::LayoutKind::Picture(_)))
                .map_or(0, |node| node.rect.height);
            let high = u32::try_from(high).unwrap_or(0);
            Room {
                height: high,
                ..room
            }
        };
        let columns = landing::card_columns(room.across);
        let mut page = free(false);
        let mut each = columns * landing::card_rows(page.down());
        if choices.len() > each {
            page = free(true);
            each = columns * landing::card_rows(page.down());
        }
        self.layout.pages = choices.len().div_ceil(each).max(1);
        self.layout.sheet = self.layout.sheet.min(self.layout.pages - 1);
        let shown: Vec<_> = choices
            .iter()
            .skip(self.layout.sheet * each)
            .take(each)
            .collect();
        let cards: Vec<_> = shown
            .iter()
            .map(|choice| landing::Card {
                id: &choice.id,
                app: &choice.app,
                shows: &choice.shows,
                glyph: choice.glyph,
                said: self.said_of(choice),
                chosen: self.layout.selected == choice.id,
                display: self
                    .layout
                    .snapshots
                    .get(&choice.id)
                    .filter(|_| choice.standing == Standing::Ready),
            })
            .collect();
        let room = page;
        let mut drawing = kobo_sdk::Drawing::new(room, false)?;
        let places = landing::cards(&mut drawing, &cards);
        let picture = context.put_picture_shown(
            PictureHandle(51),
            room.width,
            room.height,
            drawing.finish()?.into_planes().0,
            None,
        )?;
        let screen = screen
            .unframed_picture(picture, 300)
            .picture_links(landing::links(room, &places));
        self.turns(screen).map(ScreenBuilder::build)
    }

    /// The same as a list, for larger letters and a reader held sideways.
    fn display_rows(
        &mut self,
        context: &mut Context,
        mut screen: ScreenBuilder,
        choices: &[Choice],
    ) -> Option<Screen> {
        let rows: Vec<_> = choices
            .iter()
            .map(|choice| {
                let title = self
                    .layout
                    .snapshots
                    .get(&choice.id)
                    .map_or(choice.shows.clone(), |shown| shown.title.clone());
                let said = self.said_of(choice);
                let detail = if said.is_empty() {
                    choice.app.clone()
                } else {
                    format!("{} · {said}", choice.app)
                };
                (title, detail)
            })
            .collect();
        let measured: Vec<_> = rows.iter().map(|r| (r.0.as_str(), r.1.as_str())).collect();
        let pages = context.paginate_rows_under(
            &measured,
            !self.layout.selected.is_empty(),
            Position::AtTheFoot,
            &screen.clone().build(),
        );
        self.layout.pages = pages.len();
        self.layout.sheet = self.layout.sheet.min(pages.len().saturating_sub(1));
        let indices = pages.get(self.layout.sheet)?;
        screen = screen.rows(indices.iter().enumerate().map(|(slot, &i)| {
            let lead = app_lead(context, slot, &choices[i].id, choices[i].glyph);
            let (title, detail) = &rows[i];
            (format!("display-{}", choices[i].id), title, detail, lead)
        }));
        self.turns(screen).map(ScreenBuilder::build)
    }

    fn destination_grid(
        context: &mut Context,
        screen: ScreenBuilder,
        pins: &[Tile],
        moving: &str,
    ) -> Option<Screen> {
        let mut room = context.page_room(true, false);
        let columns = landing::pin_columns(room.across);
        room.across -= 96;
        room.width = u32::try_from(room.across).ok()?;
        room.height = if pins.len() <= columns { 200 } else { 400 };
        let mut drawing = kobo_sdk::Drawing::new(room, false)?;
        let places = landing::destinations(&mut drawing, pins, moving);
        let picture = context.put_picture_shown(
            PictureHandle(52),
            room.width,
            room.height,
            drawing.finish()?.into_planes().0,
            None,
        )?;
        Some(
            screen
                .unframed_picture(picture, 58)
                .picture_links(landing::links(room, &places))
                .build(),
        )
    }

    fn edit_pins(&mut self, context: &mut Context, mut screen: ScreenBuilder) -> Option<Screen> {
        let all = self.available();
        let pins = self.pins(&all);
        let moving = self
            .layout
            .moving
            .as_ref()
            .and_then(|id| all.iter().find(|app| app.name == *id));
        if let Some(app) = moving {
            let replacing = !pins.iter().any(|pin| pin.name == app.name);
            screen = screen
                .top_bar(if replacing {
                    "Replace a pin"
                } else {
                    "Move a pin"
                })
                .top_bar_action("cancel-move", "Cancel")
                .heading(if replacing {
                    format!("Choose an app to replace with {}", app.label)
                } else {
                    format!("Choose a spot for {}", app.label)
                });
            if context.draws_pages() && !pins.is_empty() {
                self.layout.pages = 1;
                return Self::destination_grid(context, screen, &pins, &app.name);
            }
        } else {
            screen = screen
                .top_bar("Edit Home")
                .top_bar_action("done-edit", "Done")
                .section("Open Cobalt at")
                .segmented(
                    if self.books_first {
                        1
                    } else if self.last_first {
                        2
                    } else {
                        0
                    },
                    [
                        ("first-home", "Home"),
                        ("first-library", "Library"),
                        ("first-last", "Last app"),
                    ],
                )
                .button("choose-display", "Home display")
                .section(if pins.is_empty() {
                    "Add apps"
                } else {
                    "Tap a pinned app to move it"
                });
        }
        let mut rows = Vec::new();
        for (i, app) in pins.iter().enumerate() {
            rows.push((
                app,
                format!("{}.   {}", i + 1, app.label),
                if moving.is_some() { "" } else { "Unpin" },
            ));
        }
        if moving.is_none() {
            for app in all
                .iter()
                .filter(|app| !pins.iter().any(|pin| pin.name == app.name))
            {
                rows.push((
                    app,
                    app.label.clone(),
                    if pins.len() == 8 { "Replace…" } else { "Pin" },
                ));
            }
        }
        self.pin_rows(context, screen, &rows, pins.len(), moving.is_some())
    }

    fn pin_rows(
        &mut self,
        context: &mut Context,
        mut screen: ScreenBuilder,
        rows: &[(&Tile, String, &str)],
        pinned: usize,
        moving: bool,
    ) -> Option<Screen> {
        let measured: Vec<_> = rows
            .iter()
            .map(|(_, title, button)| {
                let edge = kobo_ui::RowEdge::new();
                (
                    title.as_str(),
                    "",
                    if button.is_empty() {
                        edge
                    } else {
                        edge.with_button(button)
                    },
                )
            })
            .collect();
        let pages = context.paginate_rows_with_edges_under(
            &measured,
            false,
            Position::AtTheFoot,
            &screen.clone().build(),
        );
        self.layout.pages = pages.len();
        self.layout.sheet = self.layout.sheet.min(pages.len().saturating_sub(1));
        let indices = pages.get(self.layout.sheet)?;
        let action = |i: usize| {
            let id = &rows[i].0.name;
            if moving {
                format!("position-{id}")
            } else if i < pinned {
                format!("move-{id}")
            } else {
                format!("pin-{id}")
            }
        };
        screen = screen.rows(indices.iter().enumerate().map(|(slot, &i)| {
            let (app, title, _) = &rows[i];
            (
                action(i),
                title,
                "",
                app_lead(context, slot, &app.name, app.glyph),
            )
        }));
        for &i in indices {
            if !rows[i].2.is_empty() {
                screen = screen.row_button(action(i), format!("pin-{}", rows[i].0.name), rows[i].2);
            }
        }
        self.turns(screen).map(ScreenBuilder::build)
    }

    fn turns(&self, mut screen: ScreenBuilder) -> Option<ScreenBuilder> {
        if self.layout.pages > 1 {
            screen = screen.page_turns("previous", "next").page_position(
                u16::try_from(self.layout.sheet + 1).ok()?,
                u16::try_from(self.layout.pages).ok()?,
            );
        }
        Some(screen)
    }

    fn arranged(
        &mut self,
        context: &Context,
        mut screen: ScreenBuilder,
        rows: &[Row],
        place: Option<Place>,
    ) -> Option<Screen> {
        let measured: Vec<_> = rows
            .iter()
            .map(|(_, label, detail, _)| (label.as_str(), detail.as_str()))
            .collect();
        let pages = context.paginate_rows_under(
            &measured,
            place.is_some(),
            Position::AtTheFoot,
            &screen.clone().build(),
        );
        self.layout.pages = pages.len();
        self.layout.sheet = self.layout.sheet.min(pages.len().saturating_sub(1));
        if rows.is_empty() {
            screen = screen.secondary(if place == Some(Place::Apps) {
                "No matching apps"
            } else {
                "Nothing here yet"
            });
        } else {
            screen = screen.rows(
                pages
                    .get(self.layout.sheet)?
                    .iter()
                    .map(|&i| rows[i].clone()),
            );
        }
        screen = self.turns(screen)?;
        if let Some(place) = place {
            screen = screen.places(place);
            return Some(self.with_notes(context, screen));
        }
        Some(screen.build())
    }

    pub(super) fn home_menu(&self, screen: ScreenBuilder) -> Screen {
        let display = if self.layout.selected.is_empty() {
            "Add display"
        } else {
            "Change display"
        };
        screen
            .popover(MENU, |menu| {
                menu.button("choose-display", display)
                    .button("edit-home", "Arrange apps")
            })
            .build()
    }

    pub(super) fn landing_action(&mut self, cx: &mut Context, a: ActionId) -> bool {
        if !matches!(self.view, View::Home) {
            return false;
        }
        let tap = |name: &str| a == action_id(name);
        let l = &mut self.layout;
        if let Some(keys) = &mut l.search {
            if a == ActionId::BACK {
                l.search = None;
            } else if let Some(pressed) = keys.press(a) {
                if matches!(pressed, Pressed::Submitted) {
                    self.search_entered(cx);
                    return true;
                }
            } else if tap(SEARCHED) {
                return true;
            } else {
                // One of the apps that were found. The word is not wanted
                // again when somebody comes back from it.
                l.search = None;
                return self.landing_action(cx, a);
            }
        } else if tap(MENU) && self.page == 0 && l.editor.is_none() {
            l.menu = true;
        } else if tap("search-apps") {
            l.search = Some(Keyboard::with_text(l.query.clone()));
        } else if tap("edit-home") {
            l.editor = Some(Editor::Pins);
            l.sheet = 0;
        } else if tap("choose-display") {
            l.editor = Some(Editor::Displays);
            l.unready = None;
            l.sheet = 0;
            for app in &self.installed {
                if let Some(key) = on_home::display_key(&app.id) {
                    l.request(cx, key);
                }
            }
        } else if tap("recent-items") {
            l.sheet = 0;
            l.editor = Some(Editor::Recent);
        } else if matches!(l.editor, Some(Editor::Recent | Editor::Apps))
            && !(a == ActionId::BACK || tap("done-edit") || tap("next") || tap("previous"))
        {
            if let Some((app, thing)) = left::tapped(a) {
                self.shortcut = Some(app);
                cx.launch_at(app, &thing);
                return true;
            }
            if tap("open-articles") {
                self.open_shortcut(cx, Place::Articles);
                return true;
            }
            if tap(&opening(BROWSER)) {
                self.go_browse(cx);
                return true;
            }
            return false;
        } else if l.editor.is_some() || (!cx.draws_pages() && (tap("next") || tap("previous"))) {
            self.edit_action(cx, a);
        } else if let Some(tab) = ["apps-all", "apps-pinned", "apps-recent"]
            .iter()
            .position(|name| tap(name))
        {
            l.query.clear();
            l.tab = tab;
            self.page = 1;
        } else if a == ActionId::BACK && self.page > 0 {
            l.reset();
            self.page = 0;
        } else if tap("open-display") && self.installed.iter().any(|app| app.id == l.selected) {
            let id = l.selected.clone();
            self.open_display(cx, &id);
            return true;
        } else if tap("open-articles") {
            self.open_shortcut(cx, Place::Articles);
            return true;
        } else if tap(&opening(BROWSER)) {
            self.go_browse(cx);
            return true;
        } else if tap(landing::RESTART) {
            cx.exit();
            return true;
        } else if tap(landing::APP_UPDATES) {
            self.view = View::Starting(STORE);
            self.show(cx);
            cx.launch_at("store", "updates");
            return true;
        } else if tap(landing::UPDATE) {
            self.view = View::Starting(SETTINGS);
            self.show(cx);
            cx.launch_at("settings", "update");
            return true;
        } else if let Some((app, thing)) = left::tapped(a) {
            self.shortcut = Some(app);
            cx.launch_at(app, &thing);
            return true;
        } else {
            return false;
        }
        self.show(cx);
        true
    }

    fn open_display(&mut self, cx: &mut Context, id: &str) {
        if let Some(index) = (0..self.entry_count()).find(|&i| self.entry_name(i) == id) {
            self.view = View::Starting(index);
            self.show(cx);
            let place = self
                .layout
                .snapshots
                .get(id)
                .map_or("home-display", HomeDisplay::place);
            if self.layout.pending_preview.is_some() && place != "home-display" {
                cx.launch_at(id, &format!("preview:{place}"));
            } else {
                cx.launch_at(id, place);
            }
        }
    }

    pub(super) fn can_move(&self, id: &str) -> bool {
        let pins = self.pins(&self.available());
        pins.len() > 1 && pins.iter().any(|pin| pin.name == id)
    }

    pub(super) fn move_held(&mut self, id: String) {
        self.layout.editor = Some(Editor::QuickMove);
        self.layout.moving = Some(id);
        self.layout.sheet = 0;
    }

    fn finish_move(&mut self) {
        self.layout.moving = None;
        if matches!(self.layout.editor, Some(Editor::QuickMove)) {
            self.layout.editor = None;
        }
    }

    fn change_pin(&mut self, cx: &mut Context, action: ActionId) {
        let all = self.available();
        let mut pins: Vec<_> = self.pins(&all).into_iter().map(|app| app.name).collect();
        let tapped = |kind: &str, name: &str| action == action_id(&format!("{kind}-{name}"));
        if let Some(id) = self.layout.moving.as_ref() {
            let Some(to) = pins.iter().position(|name| tapped("position", name)) else {
                return;
            };
            if let Some(from) = pins.iter().position(|name| name == id) {
                let app = pins.remove(from);
                pins.insert(to, app);
            } else if all.iter().any(|app| app.name == *id) {
                pins[to].clone_from(id);
            }
            self.finish_move();
        } else if let Some(app) = all
            .iter()
            .find(|app| tapped("pin", &app.name) || tapped("move", &app.name))
        {
            if tapped("move", &app.name) || (pins.len() == 8 && !pins.contains(&app.name)) {
                self.layout.moving = Some(app.name.clone());
                self.layout.sheet = 0;
                return;
            }
            if let Some(i) = pins.iter().position(|id| *id == app.name) {
                pins.remove(i);
            } else {
                pins.insert(0, app.name.clone());
            }
        } else {
            return;
        }
        self.layout.sheet = 0;
        cx.store().save(PINS, pins.join("\n"));
        self.layout.pins = Some(pins);
    }

    fn edit_action(&mut self, cx: &mut Context, a: ActionId) {
        let tap = |name: &str| a == action_id(name);
        if tap("next") {
            self.layout.sheet = (self.layout.sheet + 1).min(self.layout.pages.saturating_sub(1));
            return;
        }
        if tap("previous") {
            self.layout.sheet = self.layout.sheet.saturating_sub(1);
            return;
        }
        if self.layout.moving.is_some() && (tap("cancel-move") || a == ActionId::BACK) {
            self.finish_move();
            self.layout.sheet = 0;
            return;
        }
        if tap("done-edit") || a == ActionId::BACK {
            self.layout.editor = None;
            self.layout.sheet = 0;
            return;
        }
        if tap("first-home") || tap("first-library") || tap("first-last") {
            self.books_first = tap("first-library");
            self.last_first = tap("first-last");
            cx.store().save(
                crate::START_PAGE,
                if self.books_first {
                    "books"
                } else if self.last_first {
                    "last"
                } else {
                    "apps"
                },
            );
            return;
        }
        if matches!(self.layout.editor, Some(Editor::Pins | Editor::QuickMove)) {
            self.change_pin(cx, a);
        } else if tap("remove-display") {
            self.layout.choose(cx, "");
            self.page = 0;
        } else if let Some(choice) = self
            .choices()
            .into_iter()
            .find(|choice| tap(&format!("display-{}", choice.id)))
        {
            let id = choice.id.as_str();
            let in_vain = self.layout.unready.as_deref() == Some(id) && self.is_behind(id);
            match choice.standing {
                Standing::Ready => {
                    self.layout.choose(cx, id);
                    self.page = 0;
                }
                Standing::OpenFirst if !in_vain => {
                    self.layout.editor = None;
                    self.layout.unready = None;
                    self.layout.pending_preview = Some(id.to_owned());
                    self.open_display(cx, id);
                }
                Standing::OpenFirst | Standing::InStore => {
                    self.layout.editor = None;
                    self.about(cx, id);
                }
            }
        }
    }
}
