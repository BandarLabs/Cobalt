//! Home keeps app positions stable. Only an owner's explicit choice puts
//! a display above them. The full list and search share the same grid.
use kobo_sdk::{
    logo, Accent, Art, Drawing, Glyph, HomeDisplay, Jacket, Letters, Part, PictureLink, Room,
};
use std::collections::BTreeMap;

/// What stands for a thing without a picture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stands {
    Glyph(Glyph),
    /// The ground of the book's cover in greys, and in colour.
    Jacket([u8; 3], [u8; 3]),
}

/// Something to go back to, or to start with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thing {
    /// Which picture is its own, where there is one.
    pub cover: Option<String>,
    /// What stands for it until there is. A book has its name on a ground of
    /// its own, as it has in the library.
    pub stands: Stands,
    pub title: String,
    pub author: String,
    /// How far in it is, or where it is from.
    pub state: String,
    pub read: Option<u16>,
    /// What a tap on it does.
    pub action: String,
}

/// One app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tile {
    pub name: String,
    pub label: String,
    pub glyph: Glyph,
    pub badge: Option<String>,
}

/// Closes Cobalt, for the newer one to start next time.
pub const RESTART: &str = "home-restart";
/// Opens the Store’s Updates tab.
pub const APP_UPDATES: &str = "home-app-updates";
/// Goes where a newer Cobalt is installed from.
pub const UPDATE: &str = "home-get-update";
const MARGIN: i32 = 48;
const LINK_PAD: i32 = 26;
/// Between one card and the next.
const GAP: i32 = 24;
/// How deep the logo's row is, and how much of its own size the logo is.
const HEAD: i32 = 112;
const LOGO: (i32, i32) = (3, 4);
const PAPER: [u8; 3] = [255; 3];
const INK: [u8; 3] = [0; 3];
const QUIET: [u8; 3] = [85; 3];

fn units(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(1)
}

fn blue(colour: bool, grey: [u8; 3]) -> [u8; 3] {
    if colour {
        Accent::Cobalt.shades().strong
    } else {
        grey
    }
}

/// Something to tap, and the name of what it does.
type Place = (Part, String);

/// The pictures there are, by the name a [`Thing`] gives its own.
pub type Covers = BTreeMap<String, crate::Cover>;

/// Where the `nth` of `many` columns is, `wide` of them together.
fn column(across: i32, nth: usize, wide: usize, many: usize) -> Part {
    let room = across - 2 * MARGIN + GAP;
    let edge = |nth: usize| MARGIN + room * units(nth) / units(many);
    let x = edge(nth);
    Part::new(x, 0, edge(nth + wide) - GAP - x, 0)
}

/// [`draw`]'s places as links on a page of `size` pixels.
pub fn links(size: Room, places: &[Place]) -> Vec<PictureLink> {
    places
        .iter()
        .map(|(part, action)| Drawing::link(size, *part, kobo_sdk::action_id(action)))
        .collect()
}

fn head(on: &mut Drawing, bell: bool, new: Option<&str>, places: &mut Vec<Place>) {
    let ground = blue(on.shows_colour(), INK);
    let small = |units: i32| units * LOGO.0 / LOGO.1;
    let top = (HEAD - small(logo::SIZE.1)) / 2 - 8;
    for (nth, (x, y, width, height, light)) in logo::SQUARES.iter().enumerate() {
        // The first is what the element's two letters stand in.
        let (left, above) = (MARGIN + small(*x), top + small(*y));
        let square = Part::new(
            left,
            above,
            MARGIN + small(x + width) - left,
            top + small(y + height) - above,
        );
        on.fill(square, if nth == 0 || *light { ground } else { PAPER });
    }
    let right = on.across() - MARGIN;
    let y = HEAD / 2 - 35;
    let mut control = |on: &mut Drawing, slot: i32, glyph, size, action: &str| {
        let x = right - 54 - slot * HEAD;
        on.glyph((x, y), glyph, size, INK);
        places.push((Part::new(x - 29, 0, HEAD, HEAD), action.into()));
    };
    control(
        on,
        if bell { 2 } else { 1 },
        Glyph::Search,
        50,
        "search-apps",
    );
    if bell {
        control(on, 1, Glyph::Bell, 54, crate::notices::OPEN_LIST);
        if let Some(new) = new {
            on.badge((right - HEAD - 8, y + 6), 18, new, INK, PAPER);
        }
    }
    control(on, 0, Glyph::More, 54, crate::arrange::MENU);
}

/// Sets what stands for `thing` against the left of `part`, no larger than
/// it, and gives back how wide that came out.
fn cover(on: &mut Drawing, thing: &Thing, part: Part, covers: &Covers) -> i32 {
    let kept = thing.cover.as_ref().and_then(|name| covers.get(name));
    let Some(kept) = kept else {
        let glyph = match thing.stands {
            Stands::Jacket(grey, colour) => {
                let paper = if on.shows_colour() { colour } else { grey };
                let part = Part {
                    width: part.height * 2 / 3,
                    ..part
                };
                on.jacket(part, Jacket::Lettered(paper), &thing.title, &thing.author);
                return part.width;
            }
            Stands::Glyph(glyph) => glyph,
        };
        let size = part.width.min(part.height) * 56 / 100;
        let square = part.width.min(part.height);
        let at = (
            part.x + (square - size) / 2,
            part.y + (part.height - size) / 2,
        );
        if let Some(id) = thing.action.strip_prefix("open-") {
            on.app_mark(at, id, glyph, size, [32; 3]);
        } else {
            on.glyph(at, glyph, size, INK);
        }
        return square;
    };
    let shape = |length: i32, by: u32, of: u32| {
        i32::try_from(i64::from(length) * i64::from(by) / i64::from(of.max(1))).unwrap_or(length)
    };
    let (mut width, mut height) = (shape(part.height, kept.width, kept.height), part.height);
    if width > part.width {
        (width, height) = (part.width, shape(part.width, kept.height, kept.width));
    }
    let part = Part::new(part.x, part.y + (part.height - height) / 2, width, height);
    on.art(
        part,
        Art {
            width: kept.width,
            height: kept.height,
            grey: &kept.grey,
            colour: kept.colour.as_deref(),
        },
    );
    on.frame(part, 2, [170; 3]);
    width
}

fn app(on: &mut Drawing, tile: &Tile, part: Part, places: &mut Vec<Place>) {
    mark(on, tile, tile.badge.as_deref(), part);
    places.push((part, crate::opening(&tile.name)));
}

/// Each destination occupies the same column as it does on Home.
pub(super) fn destinations(on: &mut Drawing, pins: &[Tile], moving: &str) -> Vec<Place> {
    let mut places = Vec::new();
    let columns = pin_columns(on.across() + 2 * MARGIN);
    for (i, tile) in pins.iter().enumerate() {
        let x = on.across() * units(i % columns) / units(columns);
        let part = Part::new(
            x,
            units(i / columns) * 200,
            on.across() / units(columns),
            200,
        );
        if tile.name == moving {
            on.fill(
                Part::new(part.x + 4, part.y + 4, part.width - 8, part.height - 8),
                [225; 3],
            );
        }
        mark(on, tile, None, part);
        places.push((part, format!("position-{}", tile.name)));
    }
    places
}

/// An app's icon with the name under it.
fn mark(on: &mut Drawing, tile: &Tile, badge: Option<&str>, part: Part) {
    const LABEL: i32 = 31;
    let size = (part.height * 46 / 100).clamp(54, 84);
    let left = part.x + (part.width - size) / 2;
    let top = part.y + (part.height - size - 16 - LABEL * 12 / 10) / 2;
    on.app_mark((left, top), &tile.name, tile.glyph, size, [32; 3]);
    if let Some(badge) = badge {
        on.badge((left + size + 6, top + 8), 20, badge, INK, PAPER);
    }
    let label = on.shortened(&tile.label, Letters::Plain, LABEL, part.width - 16);
    let width = on.width(&label, Letters::Plain, LABEL);
    let at = (part.x + (part.width - width) / 2, top + size + 16);
    on.words(at, &label, Letters::Plain, LABEL, INK);
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Home {
    pub bell: bool,
    pub new: Option<String>,
    pub display: Option<(String, HomeDisplay)>,
    pub pins: Vec<Tile>,
    pub sent: Vec<Thing>,
    pub recent: Vec<Thing>,
    pub status: Option<(String, String)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Page {
    Home(Box<Home>),
    Apps {
        tiles: Vec<Tile>,
        tab: usize,
        at: usize,
        of: usize,
        count: usize,
        query: String,
    },
}

fn right(on: &mut Drawing, y: i32, label: &str, action: &str, places: &mut Vec<Place>) {
    if label.is_empty() {
        return;
    }
    let width = on.width(label, Letters::Plain, 30);
    let x = on.across() - MARGIN - width;
    on.words((x, y + 22), label, Letters::Plain, 30, INK);
    places.push((
        Part::new(x - LINK_PAD, y, width + 2 * LINK_PAD, 74),
        action.to_owned(),
    ));
}

fn section(
    on: &mut Drawing,
    y: i32,
    title: &str,
    label: &str,
    action: &str,
    places: &mut Vec<Place>,
) {
    on.rule((MARGIN, y), on.across() - 2 * MARGIN);
    on.words((MARGIN, y + 20), title, Letters::Reading, 35, INK);
    right(on, y, label, action, places);
}

fn row(on: &mut Drawing, part: Part, item: &Thing, covers: &Covers, places: &mut Vec<Place>) {
    let h = (part.height - 16).min(108);
    let x = part.x + 114;
    cover(
        on,
        item,
        Part::new(part.x, part.y + (part.height - h) / 2, 94, h),
        covers,
    );
    let width = part.width - 148;
    let title = on.shortened(&item.title, Letters::Plain, 36, width);
    let detail = match (item.author.is_empty(), item.state.is_empty()) {
        (false, false) => format!("{} · {}", item.author, item.state),
        (false, true) => item.author.clone(),
        _ => item.state.clone(),
    };
    let top = part.y + (part.height - if detail.is_empty() { 46 } else { 84 }) / 2;
    on.words((x, top), &title, Letters::Plain, 36, INK);
    if !detail.is_empty() {
        let text = on.shortened(&detail, Letters::Plain, 28, width);
        on.words((x, top + 47), &text, Letters::Plain, 28, QUIET);
    }
    on.words(
        (part.x + part.width - 23, part.y + part.height / 2 - 31),
        "›",
        Letters::Plain,
        44,
        INK,
    );
    places.push((part, item.action.clone()));
}

fn display_height(item: &HomeDisplay) -> i32 {
    if item.grey.is_empty() {
        if item.detail.is_empty() {
            224
        } else {
            268
        }
    } else {
        418
    }
}

/// Use the same type hierarchy as a library row. The position, when
/// present, is the subject. Its caption stays at reading size.
fn display(on: &mut Drawing, part: Part, name: &str, item: &HomeDisplay) {
    let mut x = part.x;
    if !item.grey.is_empty() {
        let side = (part.height - 58).min(part.width * 2 / 5);
        let diagram = Part::new(x, part.y + (part.height - side) / 2, side, side);
        on.art(
            diagram,
            Art {
                width: HomeDisplay::SIDE,
                height: HomeDisplay::SIDE,
                grey: &item.grey,
                colour: None,
            },
        );
        on.frame(diagram, 2, INK);
        x += side + 54;
    }
    let right = part.x + part.width;
    let title_size = if right - x < 500 { 44 } else { 54 };
    let height = if item.detail.is_empty() { 228 } else { 244 };
    let top = part.y + ((part.height - height) / 2).max(18);
    for (offset, label, font, size, ink) in [
        (0, name, Letters::Plain, 31, QUIET),
        (54, item.title.as_str(), Letters::Reading, title_size, INK),
        (141, item.value.as_str(), Letters::Plain, 37, QUIET),
        (192, item.detail.as_str(), Letters::Plain, 30, QUIET),
    ] {
        if !label.is_empty() {
            let line = on.shortened(label, font, size, right - x - 46);
            on.words((x, top + offset), &line, font, size, ink);
        }
    }
    on.words(
        (right - 31, part.y + part.height / 2 - 36),
        "›",
        Letters::Plain,
        50,
        INK,
    );
}

/// One display to choose, as it is drawn for that.
pub(super) struct Card<'a> {
    pub id: &'a str,
    pub app: &'a str,
    pub shows: &'a str,
    pub glyph: Glyph,
    pub said: &'a str,
    pub chosen: bool,
    pub display: Option<&'a HomeDisplay>,
}

/// The least height of a card's window and the most, and the name below it.
const WINDOW: (i32, i32) = (250, 300);
const NAME: i32 = 64;
const CARDS_APART: (i32, i32) = (32, 30);

pub(super) fn card_columns(across: i32) -> usize {
    usize::try_from(Room::fit(across + CARDS_APART.0, 440, 2)).unwrap_or(2)
}

pub(super) fn card_rows(height: i32) -> usize {
    usize::try_from((height + CARDS_APART.1) / (WINDOW.0 + NAME + CARDS_APART.1))
        .unwrap_or(1)
        .max(1)
}

/// The displays side by side, each in a window of its own with the app it is
/// from under it.
pub(super) fn cards(on: &mut Drawing, cards: &[Card]) -> Vec<Place> {
    let columns = card_columns(on.across());
    let apart = CARDS_APART.0;
    let wide = (on.across() - apart * (units(columns) - 1)) / units(columns);
    let rows = units(card_rows(on.height()));
    let window = ((on.height() + CARDS_APART.1) / rows - CARDS_APART.1 - NAME).min(WINDOW.1);
    let high = window + NAME;
    let mut places = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        let x = units(i % columns) * (wide + apart);
        let y = units(i / columns) * (high + CARDS_APART.1);
        let window = Part::new(x, y, wide, window);
        if let Some(shown) = card.display {
            in_window(on, window, shown);
        } else {
            // Nothing of its own yet, so its mark on a ground that says so.
            on.plate(window, [240; 3]);
            let side = 96;
            let left = x + (wide - side) / 2;
            on.app_mark(
                (left, y + window.height / 2 - 80),
                card.id,
                card.glyph,
                side,
                [70; 3],
            );
            let words = on.shortened(card.shows, Letters::Plain, 30, wide - 40);
            let left = x + (wide - on.width(&words, Letters::Plain, 30)) / 2;
            on.words(
                (left, y + window.height / 2 + 44),
                &words,
                Letters::Plain,
                30,
                QUIET,
            );
        }
        if card.chosen {
            on.frame(window, 6, INK);
        } else if card.display.is_some() {
            on.frame(window, 2, INK);
        }
        let under = y + window.height + 14;
        let said = on.width(card.said, Letters::Plain, 28);
        let ink = if card.chosen { INK } else { QUIET };
        on.words(
            (x + wide - said, under + 3),
            card.said,
            Letters::Plain,
            28,
            ink,
        );
        let room = wide - said - if said > 0 { 20 } else { 0 };
        let name = on.shortened(card.app, Letters::Plain, 32, room);
        on.words((x, under), &name, Letters::Plain, 32, INK);
        let place = Part::new(x, y, wide, high);
        places.push((place, format!("display-{}", card.id)));
    }
    places
}

/// What a display shows, in less room than it has on Home.
fn in_window(on: &mut Drawing, window: Part, item: &HomeDisplay) {
    let pad = 16;
    let mut x = window.x + 24;
    if !item.grey.is_empty() {
        let side = window.height - 2 * pad;
        let square = Part::new(window.x + pad, window.y + pad, side, side);
        let art = Art {
            width: HomeDisplay::SIDE,
            height: HomeDisplay::SIDE,
            grey: &item.grey,
            colour: None,
        };
        on.art(square, art);
        x = square.x + side + 20;
    }
    let room = window.x + window.width - pad - x;
    let size = on.unbroken(
        &item.title,
        Letters::Reading,
        if item.grey.is_empty() { 46 } else { 34 },
        room,
    );
    let leading = size * 122 / 100;
    let title = on.count(&item.title, Letters::Reading, size, room).min(3);
    let value = on.count(&item.value, Letters::Plain, 29, room).min(2);
    let detail = i32::from(!item.detail.is_empty());
    let high = title * leading + 8 + value * 36 + detail * 36;
    let y = window.y + ((window.height - high) / 2).max(8);
    let y = on.lines(
        (x, y),
        &item.title,
        Letters::Reading,
        size,
        (room, leading),
        3,
        INK,
    ) + 8;
    let y = on.lines((x, y), &item.value, Letters::Plain, 29, (room, 36), 2, INK);
    let detail = on.shortened(&item.detail, Letters::Plain, 27, room);
    on.words((x, y), &detail, Letters::Plain, 27, QUIET);
}

fn empty_copy(tab: usize, query: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    if !query.is_empty() {
        (
            "No matching apps",
            "Try another name or clear your search.",
            "apps-all",
            "Clear search",
        )
    } else if tab == 1 {
        (
            "No pinned apps",
            "Choose which apps appear on Home.",
            "edit-home",
            "Choose apps",
        )
    } else if tab == 2 {
        (
            "Nothing opened yet",
            "Apps you use will appear here.",
            "apps-all",
            "All apps",
        )
    } else {
        (
            "No apps yet",
            "Choose your first app in Store.",
            "open-store",
            "Open Store",
        )
    }
}

fn empty_apps(
    on: &mut Drawing,
    top: i32,
    (title, body, action, label): (&str, &str, &str, &str),
    places: &mut Vec<Place>,
) {
    let y = top + ((on.height() - top - 302) / 3).max(28);
    for (offset, text, face, size, ink) in [
        (0, title, Letters::Title, 48, INK),
        (78, body, Letters::Plain, 34, QUIET),
    ] {
        let w = on.width(text, face, size);
        on.words(((on.across() - w) / 2, y + offset), text, face, size, ink);
    }
    let button = Part::new((on.across() - 432) / 2, y + 172, 432, 102);
    on.button(button, label, 36, Some(INK));
    places.push((button, action.into()));
}

/// A single tap target for a next step. It gives way to the reader's own
/// deliveries and activity as soon as there is something to show.
fn suggestion(
    on: &mut Drawing,
    y: i32,
    (title, summary, icon, action): (&str, &str, Glyph, &str),
    places: &mut Vec<Place>,
) {
    let width = on.across() - 2 * MARGIN;
    let x = MARGIN + 112;
    on.rule((MARGIN, y), width);
    on.glyph((MARGIN + 12, y + 55), icon, 64, INK);
    on.words((x, y + 32), title, Letters::Plain, 40, INK);
    let line = on.shortened(summary, Letters::Plain, 31, width - 162);
    on.words((x, y + 94), &line, Letters::Plain, 31, QUIET);
    on.words((MARGIN + width - 25, y + 50), "›", Letters::Plain, 48, INK);
    places.push((Part::new(MARGIN, y, width, 172), action.into()));
}

pub fn draw(on: &mut Drawing, page: &Page, covers: &Covers) -> Vec<Place> {
    let mut places = Vec::new();
    match page {
        Page::Home(home) => draw_home(on, home, covers, &mut places),
        Page::Apps {
            tiles,
            tab,
            at,
            of,
            count,
            query,
        } => {
            let tabs = [
                ("apps-all", "All apps"),
                ("apps-pinned", "Pinned"),
                ("apps-recent", "Recently used"),
            ];
            let title = if query.is_empty() {
                "Apps".into()
            } else {
                format!("Find “{query}”")
            };
            places.extend(
                on.headed(&title, &[("search-apps", Glyph::Search)], &tabs, *tab)
                    .into_iter()
                    .map(|(p, a)| (p, a.into())),
            );
            if query.is_empty() {
                let x = on.across() - MARGIN - 235;
                on.words((x, 30), "Manage", Letters::Plain, 31, INK);
                places.push((Part::new(x - 28, 0, 170, 100), "edit-home".into()));
            } else {
                places.push((Part::new(0, 0, on.across() - 160, 100), "apps-all".into()));
            }
            let top = Drawing::UNDER_TITLE + 14;
            let bottom = on.height() - if *of > 1 { Drawing::TURN } else { 96 };
            let columns = app_columns(on.across());
            let rows = app_rows(on.height());
            let height = (bottom - top) / units(rows);
            for (i, tile) in tiles.iter().enumerate() {
                let part = Part {
                    y: top + units(i / columns) * height,
                    height,
                    ..column(on.across(), i % columns, 1, columns)
                };
                app(on, tile, part, &mut places);
            }
            let small = tiles.len() <= columns && *tab == 0 && query.is_empty() && *of == 1;
            if tiles.is_empty() {
                empty_apps(on, top, empty_copy(*tab, query), &mut places);
            } else if small {
                suggestion(
                    on,
                    top + height + 28,
                    (
                        "Find apps in Store",
                        "Explore reading, games and projects for your Kobo.",
                        Glyph::Download,
                        "open-store",
                    ),
                    &mut places,
                );
            }
            if *of > 1 {
                on.listed(top, *at, *of);
            } else if !(tiles.is_empty() || small) {
                on.rule((MARGIN, bottom), on.across() - 2 * MARGIN);
                on.words(
                    (MARGIN, bottom + 22),
                    &format!("{count} {}", if *count == 1 { "app" } else { "apps" }),
                    Letters::Plain,
                    30,
                    QUIET,
                );
                right(
                    on,
                    bottom,
                    "Find apps in Store  ›",
                    "open-store",
                    &mut places,
                );
            }
        }
    }
    places
}

/// Keep columns wide enough for the label. A pin uses the short app
/// name, while the drawer has room for longer names.
pub fn pin_columns(across: i32) -> usize {
    usize::try_from(Room::fit(across - 2 * MARGIN + GAP, 220, 4))
        .unwrap_or(4)
        .min(8)
}

pub fn app_columns(across: i32) -> usize {
    usize::try_from(Room::fit(across - 2 * MARGIN + GAP, 288, 3)).unwrap_or(3)
}

pub fn app_rows(height: i32) -> usize {
    usize::try_from(((height - Drawing::UNDER_TITLE - Drawing::TURN - 14) / 195).max(2))
        .unwrap_or(3)
}

fn draw_home(on: &mut Drawing, home: &Home, covers: &Covers, places: &mut Vec<Place>) {
    head(on, home.bell, home.new.as_deref(), places);
    let w = on.across() - 2 * MARGIN;
    let mut y = HEAD;
    let bottom = on.height() - if home.status.is_some() { 92 } else { 6 };
    if let Some((name, snapshot)) = &home.display {
        on.rule((MARGIN, y), w);
        let h = display_height(snapshot);
        let part = Part::new(MARGIN, y, w, h);
        display(on, part, name, snapshot);
        places.push((part, "open-display".into()));
        y += h;
    }
    on.rule((MARGIN, y), w);
    y += 16;
    let columns = pin_columns(on.across());
    let rows = if home.pins.len() > columns && bottom - y >= 2 * 142 + 12 {
        2
    } else {
        1
    };
    let tall = ((bottom - y - 196) / rows).clamp(142, 183);
    for (i, tile) in home
        .pins
        .iter()
        .take(columns * usize::try_from(rows).unwrap_or(1))
        .enumerate()
    {
        app(
            on,
            tile,
            Part {
                y: y + units(i / columns) * tall,
                height: tall,
                ..column(on.across(), i % columns, 1, columns)
            },
            places,
        );
    }
    if home.pins.is_empty() {
        on.words(
            (MARGIN, y + 18),
            "No pinned apps",
            Letters::Plain,
            34,
            QUIET,
        );
        right(on, y + 16, "Choose apps  ›", "edit-home", places);
        y += 105;
    } else {
        y += rows * tall + 18;
    }
    draw_activity(on, home, covers, places, y, bottom);
    if let Some((label, action)) = &home.status {
        on.rule((MARGIN, bottom), w);
        right(on, bottom, label, action, places);
    }
}

fn draw_activity(
    on: &mut Drawing,
    home: &Home,
    covers: &Covers,
    places: &mut Vec<Place>,
    mut y: i32,
    bottom: i32,
) {
    let w = on.across() - 2 * MARGIN;
    let groups = [
        ("Sent to Kobo", crate::notices::OPEN_LIST, &home.sent),
        ("Recent", "recent-items", &home.recent),
    ];
    for (i, (title, action, items)) in groups.into_iter().enumerate() {
        if items.is_empty() || bottom - y < 185 {
            continue;
        }
        let room = bottom - y - 74;
        let reserve = if i == 0 && !home.recent.is_empty() && room >= 300 {
            185
        } else {
            0
        };
        let count = items.len().min(if room - reserve >= 218 { 2 } else { 1 });
        let more = if items.len() > count {
            "View all  ›"
        } else {
            ""
        };
        section(on, y, title, more, action, places);
        y += 74;
        let h = ((room - reserve) / units(count)).min(142);
        for (n, item) in items.iter().take(count).enumerate() {
            if n > 0 {
                on.rule((MARGIN + 100, y), w - 100);
            }
            row(on, Part::new(MARGIN, y, w, h), item, covers, places);
            y += h;
        }
    }
    if !home.sent.is_empty() || bottom - y < 172 {
        return;
    }
    suggestion(
        on,
        y,
        (
            "Send to Kobo",
            "Send books and links, or print over Wi-Fi.",
            Glyph::Screens,
            kobo_sdk::places::SEND_GUIDE,
        ),
        places,
    );
    y += 172;
    if home.recent.is_empty() && home.display.is_none() {
        if bottom - y >= 172 {
            suggestion(
                on,
                y,
                (
                    "Find apps in Store",
                    "Try a puzzle or turn your Kobo into a photo frame.",
                    Glyph::Download,
                    "open-store",
                ),
                places,
            );
            y += 172;
        }
        if bottom - y >= 172 {
            suggestion(
                on,
                y,
                (
                    "Open Library",
                    "Read a free classic or add your own books.",
                    Glyph::Books,
                    "place-library",
                ),
                places,
            );
        }
    }
}
