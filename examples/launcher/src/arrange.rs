//! Stable app positions, a searchable drawer and one optional Home display.
use crate::{
    landing::{self, Page, Stands, Thing, Tile},
    left, notices, opening, Launcher, View, BROWSER, SETTINGS,
};
use kobo_sdk::{
    action_id,
    keyboard::{TextEntry, Typing},
    on_home::{self, Newer, SUGGESTIONS},
    ActionId, Context, Glyph, HomeDisplay, NoticeTarget, PictureHandle, Place, Position, Room,
    Screen, ScreenBuilder, StoreResult,
};
use std::collections::BTreeMap;

pub const PINS: &str = "pinned-apps";
pub const SELECTED: &str = "selected-display";

#[derive(Default)]
pub(super) struct Layout {
    pins: Option<Vec<String>>,
    selected: String,
    pending_preview: Option<String>,
    snapshots: BTreeMap<String, HomeDisplay>,
    editor: Option<Editor>,
    sheet: usize,
    pages: usize,
    tab: usize,
    search: TextEntry,
    query: String,
}
type Row = (String, String, String, Glyph);

enum Editor {
    Apps,
    Pins,
    Displays,
    Recent,
    Preview(String),
}

impl Layout {
    pub fn reset(&mut self) {
        self.editor = None;
        self.sheet = 0;
        self.tab = 0;
        self.query.clear();
        self.search.close();
    }
    pub fn refresh(&self, context: &mut Context) {
        if let Some(key) = on_home::display_key(&self.selected) {
            context.store().load(key);
        }
        if let Some(key) = self
            .pending_preview
            .as_deref()
            .filter(|id| *id != self.selected)
            .and_then(on_home::display_key)
        {
            context.store().load(key);
        }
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
            if let Some(snapshot) = value.and_then(HomeDisplay::decode) {
                self.snapshots.insert(id.into(), snapshot);
            } else {
                self.snapshots.remove(id);
            }
            if self.pending_preview.as_deref() == Some(id) {
                self.pending_preview = None;
                self.editor = Some(if self.snapshots.contains_key(id) {
                    Editor::Preview(id.into())
                } else {
                    Editor::Displays
                });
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
        for i in 0..self.entry_count() {
            let entry = self.entry(i);
            if matches!(
                entry.name.as_str(),
                "books" | "settings" | "store" | "articles" | BROWSER
            ) {
                continue;
            }
            let label = if matches!(entry.name.as_str(), "homepanel" | "audiobook") {
                entry.title
            } else {
                entry.label
            };
            all.push(Tile {
                name: entry.name,
                label,
                glyph: entry.glyph,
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
        let mut apps = all.to_vec();
        let preferred = [
            "homepanel",
            "deck",
            BROWSER,
            "rss",
            "frame",
            "articles",
            "sudoku",
            "todo",
        ];
        apps.sort_by_key(|a| {
            preferred
                .iter()
                .position(|n| *n == a.name)
                .unwrap_or(usize::MAX)
        });
        apps.truncate(8);
        apps
    }

    pub(super) fn landing_pages(&self, context: &Context) -> (Room, Vec<Page>) {
        let size = crate::landing_size(context);
        let mut all = self.available();
        let pins = self.pins(&all);
        let recent: Vec<_> = self
            .recent
            .iter()
            .filter(|id| self.counts.get(*id) != Some(&0))
            .filter_map(|id| all.iter().find(|a| a.name == *id).cloned())
            .collect();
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
            .filter(|n| n.target == NoticeTarget::Ready)
            .take(2)
            .map(|n| Thing {
                cover: None,
                stands: Stands::Glyph(n.glyph),
                title: n.title.clone(),
                author: n.heading.clone(),
                state: n.detail.clone(),
                read: None,
                action: notices::opening(n.id),
            })
            .collect();
        let display = self
            .installed
            .iter()
            .find(|a| a.id == self.layout.selected)
            .and_then(|a| {
                Some((
                    format!("{}  ›", a.title),
                    self.layout.snapshots.get(&a.id)?.clone(),
                ))
            });
        let status = if self.books_first {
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
                    "open-store".into(),
                )),
                None => None,
            }
        };
        let mut pages = vec![Page::Home(Box::new(landing::Home {
            bell: self.notices.is_some(),
            new: self.unread(),
            display,
            pins: pins.clone(),
            sent,
            recent: things,
            status,
        }))];
        match self.layout.tab {
            1 => all = pins,
            2 => all = recent,
            _ => {}
        }
        let query = &self.layout.query;
        if !query.is_empty() {
            all.retain(|a| a.label.to_lowercase().contains(&query.to_lowercase()));
        }
        let per = 3 * landing::app_rows(size.down());
        let of = all.len().div_ceil(per).max(1);
        for at in 0..of {
            pages.push(Page::Apps {
                tiles: all.iter().skip(at * per).take(per).cloned().collect(),
                tab: self.layout.tab,
                at,
                of,
                count: all.len(),
                query: query.clone(),
            });
        }
        (size, pages)
    }

    fn choices(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        if !self.layout.selected.is_empty() {
            rows.push((
                "remove-display".into(),
                "Remove display".into(),
                "Show only the launcher".into(),
                Glyph::House,
            ));
        }
        for installed in [true, false] {
            for (id, description) in SUGGESTIONS.into_iter().chain(
                self.layout
                    .snapshots
                    .iter()
                    .filter(|(id, _)| !SUGGESTIONS.iter().any(|(known, _)| known == id))
                    .map(|(id, s)| (id.as_str(), s.title.as_str())),
            ) {
                let app = self.installed.iter().find(|a| a.id == id);
                if app.is_some() != installed
                    || (!installed && !SUGGESTIONS.iter().any(|(known, _)| *known == id))
                {
                    continue;
                }
                let label = app.map_or_else(
                    || match id {
                        "homepanel" => "Home Panel".into(),
                        "rss" => "Feeds".into(),
                        _ => id[..1].to_uppercase() + &id[1..],
                    },
                    |a| a.title.clone(),
                );
                let detail = if !installed {
                    format!("{label} · View in Store")
                } else if self.layout.selected == id {
                    format!("{label} · On Home")
                } else if self.layout.snapshots.contains_key(id) {
                    label
                } else {
                    format!("Open {label} to set up")
                };
                rows.push((
                    format!("display-{id}"),
                    description.into(),
                    detail,
                    app.map_or(Glyph::Download, |a| a.glyph),
                ));
            }
        }
        rows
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

    // At larger text sizes and in landscape the runtime measures the rows.
    pub(super) fn compact_pins(&mut self, context: &Context) -> Option<Screen> {
        if self.layout.pins.is_none() && self.layout.selected.is_empty() {
            return None;
        }
        let mut screen = ScreenBuilder::new("launcher")
            .top_bar("Cobalt")
            .top_bar_action("edit-home", "Edit");
        if self.notices.is_some() {
            screen = screen.top_bar_glyph(notices::OPEN_LIST, "Notifications", Glyph::Bell);
        }
        let mut rows = Vec::new();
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
            self.pins(&self.available())
                .into_iter()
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
        if self.layout.search.is_open() {
            return Some(
                ScreenBuilder::new("app-search")
                    .top_bar("Search apps")
                    .owns_back(true)
                    .text_entry(&self.layout.search, "App name", "Search")
                    .build(),
            );
        }
        let editor = self.layout.editor.as_ref()?;
        let mut screen = ScreenBuilder::new("arrange-home").owns_back(true);
        let rows = match editor {
            Editor::Preview(id) => {
                return self.preview(context, screen, id);
            }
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
                self.choices()
            }
            Editor::Pins => {
                let all = self.available();
                let pins = self.pins(&all);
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
                    .section("Pinned apps");
                Self::pin_rows(&all, &pins)
            }
        };
        let place = matches!(editor, Editor::Apps).then_some(Place::Apps);
        self.arranged(context, screen, &rows, place)
    }

    fn pin_rows(all: &[Tile], pins: &[Tile]) -> Vec<Row> {
        let mut rows = Vec::new();
        for app in all {
            let detail = pins.iter().position(|p| p.name == app.name).map_or_else(
                || {
                    if pins.len() == 8 {
                        "Unpin an app to make room".into()
                    } else {
                        "Pin first on Home".into()
                    }
                },
                |i| format!("Pinned · {} · Tap to unpin", i + 1),
            );
            rows.push((
                format!("pin-{}", app.name),
                app.label.clone(),
                detail,
                app.glyph,
            ));
        }
        rows
    }

    fn preview(
        &self,
        context: &mut Context,
        mut screen: ScreenBuilder,
        id: &str,
    ) -> Option<Screen> {
        let item = self.layout.snapshots.get(id)?;
        let app = self.installed.iter().find(|a| a.id == id)?;
        screen = screen.top_bar(&app.title).heading(&item.title);
        if !item.grey.is_empty() {
            if let Some(pic) =
                context.put_picture_shown(PictureHandle(51), 320, 320, item.grey.clone(), None)
            {
                screen = screen.picture(pic, 48);
            }
        }
        Some(
            screen
                .text(&item.value)
                .secondary(&item.detail)
                .secondary("Updated when you use the app. Tap the display to open it.")
                .bottom_action(
                    "pin-display",
                    if self.layout.selected.is_empty() {
                        "Add to Home"
                    } else {
                        "Replace display"
                    },
                )
                .build(),
        )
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
        if pages.len() > 1 {
            screen = screen.page_turns("previous", "next").page_position(
                u16::try_from(self.layout.sheet + 1).ok()?,
                u16::try_from(pages.len()).ok()?,
            );
        }
        if let Some(place) = place {
            screen = screen.places(place);
            return Some(self.with_notes(context, screen));
        }
        Some(screen.build())
    }

    pub(super) fn landing_action(&mut self, cx: &mut Context, a: ActionId) -> bool {
        if !matches!(self.view, View::Home) {
            return false;
        }
        let tap = |name: &str| a == action_id(name);
        let l = &mut self.layout;
        if l.search.is_open() {
            if a == ActionId::BACK {
                l.search.close();
            } else if let Some(Typing::Submitted(text)) = l.search.handle(a) {
                text.trim().clone_into(&mut l.query);
                l.sheet = 0;
                l.tab = 0;
                self.page = usize::from(!matches!(l.editor, Some(Editor::Apps)));
            }
        } else if tap("search-apps") {
            l.search.open_with(l.query.clone());
        } else if tap("edit-home") {
            l.editor = Some(Editor::Pins);
            l.sheet = 0;
        } else if tap("choose-display") {
            l.editor = Some(Editor::Displays);
            l.sheet = 0;
            for app in &self.installed {
                if let Some(key) = on_home::display_key(&app.id) {
                    cx.store().load(key);
                }
            }
        } else if tap("recent-items") {
            l.sheet = 0;
            l.editor = Some(Editor::Recent);
        } else if matches!(l.editor, Some(Editor::Recent | Editor::Apps))
            && !(a == ActionId::BACK || tap("done-edit") || tap("next") || tap("previous"))
        {
            if let Some((app, thing)) = left::tapped(a) {
                cx.launch_at(app, &thing);
                return true;
            }
            if tap("open-articles") {
                Place::Articles.open(cx);
                return true;
            }
            if tap(&opening(BROWSER)) {
                self.go_browse(cx);
                return true;
            }
            return false;
        } else if l.editor.is_some()
            || (!cx.draws_pages()
                && (l.pins.is_some() || !l.selected.is_empty())
                && (tap("next") || tap("previous")))
        {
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
            Place::Articles.open(cx);
            return true;
        } else if tap(&opening(BROWSER)) {
            self.go_browse(cx);
            return true;
        } else if tap(landing::RESTART) {
            cx.exit();
            return true;
        } else if tap(landing::UPDATE) {
            self.view = View::Starting(SETTINGS);
            self.show(cx);
            cx.launch_at("settings", "update");
            return true;
        } else if let Some((app, thing)) = left::tapped(a) {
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
            cx.launch_at(id, "home-display");
        }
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
        if a == ActionId::BACK && matches!(self.layout.editor, Some(Editor::Preview(_))) {
            self.layout.editor = Some(Editor::Displays);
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
        if matches!(self.layout.editor, Some(Editor::Pins)) {
            let all = self.available();
            let mut pins: Vec<_> = self.pins(&all).into_iter().map(|t| t.name).collect();
            if let Some(app) = all.iter().find(|app| tap(&format!("pin-{}", app.name))) {
                if let Some(i) = pins.iter().position(|id| *id == app.name) {
                    pins.remove(i);
                } else if pins.len() < 8 {
                    // Put a new pin in sight even when a display occupies the second row.
                    pins.insert(0, app.name.clone());
                } else {
                    return;
                }
                cx.store().save(PINS, pins.join("\n"));
                self.layout.pins = Some(pins);
            }
        } else if tap("remove-display") || tap("pin-display") {
            self.layout.selected = match &self.layout.editor {
                Some(Editor::Preview(id)) => id.clone(),
                _ => String::new(),
            };
            cx.store().save(SELECTED, self.layout.selected.as_str());
            self.layout.reset();
            self.page = 0;
        } else if let Some(id) = self
            .choices()
            .into_iter()
            .find(|r| tap(&r.0))
            .and_then(|r| r.0.strip_prefix("display-").map(str::to_owned))
        {
            if !self.is_here(&id) {
                self.layout.editor = None;
                self.about(cx, &id);
            } else if self.layout.snapshots.contains_key(&id) {
                self.layout.editor = Some(Editor::Preview(id));
            } else {
                self.layout.editor = None;
                self.layout.pending_preview = Some(id.clone());
                self.open_display(cx, &id);
            }
        }
    }
}
