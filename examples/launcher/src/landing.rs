//! The home page: what to go back to, large, then the apps.
//!
//! Drawn whole, with [`Drawing`], on a reader held upright at an ordinary
//! text size. Any other gets the grid of icons it always had, which is laid
//! out and so grows with the type.
//!
//! It leads with the book somebody is in the middle of. The page then stays
//! white and the cover is what there is to look at. Only where an app leads,
//! which has no picture of its own, does it stand on a block of Cobalt blue.
//! With no book open, that place takes turns: what is already here, then an
//! app there is to get. A newer Cobalt goes before either.
//! On a reader with few apps or no books the same places hold something to
//! start with, so the page is never empty and never of another shape.

use kobo_bundles::groups::{self, GROUPS, TOOLS};
use kobo_bundles::Pick;
use kobo_sdk::on_home::Newer;
use kobo_sdk::{
    logo, Accent, AppInfo, Art, Drawing, Glyph, Inks, Jacket, Letters, Part, PictureLink, Room,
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
    /// Why it is here, for the one that leads.
    pub why: &'static str,
    /// What a tap on it does.
    pub action: String,
}

/// An app the page leads with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lead {
    pub name: String,
    pub label: String,
    pub glyph: Glyph,
    /// Why this app has the large place, or empty.
    pub fact: String,
}

/// What the page leads with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum First {
    Book(Thing),
    App(Lead),
    News(News),
}

/// Something there is to get: an app from the Store, or a newer Cobalt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct News {
    pub glyph: Glyph,
    /// What it is, over the name.
    pub kind: &'static str,
    pub title: String,
    pub words: String,
    pub button: &'static str,
    /// What the button does.
    pub action: String,
    /// Whether the card does the same all over. Not where it closes Cobalt,
    /// which nobody should do by brushing a card.
    pub all: bool,
}

impl News {
    pub fn app(app: &AppInfo, new: bool) -> Self {
        Self {
            glyph: app.glyph,
            kind: if new {
                "New in the Store"
            } else {
                "In the Store"
            },
            title: app.title.clone(),
            words: app.summary.clone(),
            button: "View",
            action: about(&app.id),
            all: true,
        }
    }

    pub fn cobalt(newer: &Newer) -> Self {
        let (kind, version, words, button, action) = match newer {
            Newer::Ready(version) => (
                "Update installed",
                version,
                "Close Cobalt and open it again to start using it.".to_owned(),
                "Close Cobalt",
                RESTART,
            ),
            Newer::Published(version) => (
                "Update available",
                version,
                format!("This Kobo has {}.", env!("CARGO_PKG_VERSION")),
                "Update",
                UPDATE,
            ),
        };
        Self {
            glyph: Glyph::Refresh,
            kind,
            title: format!("Cobalt {version}"),
            words,
            button,
            action: action.to_owned(),
            all: action == UPDATE,
        }
    }
}

/// What opens the page of an app in the Store.
pub fn about(name: &str) -> String {
    format!("news-{name}")
}

/// One app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tile {
    pub name: String,
    pub label: String,
    pub glyph: Glyph,
    pub badge: Option<String>,
}

/// A group of apps, none of which is installed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Group {
    pub id: &'static str,
    /// The icon of each app, or none until the catalog is known.
    pub glyphs: Vec<Glyph>,
    pub names: Vec<&'static str>,
}

/// One place of the grid of apps.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Item {
    App(Tile),
    /// As wide as two apps.
    Group(Group),
    /// The way to the pages that have every app.
    All,
}

impl Item {
    const fn wide(&self) -> usize {
        match self {
            Self::Group(_) => 2,
            Self::App(_) | Self::All => 1,
        }
    }
}

/// Apps of a kind, under its name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub tiles: Vec<Tile>,
}

/// What the foot of a page is for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Foot {
    /// Now and then, an app from the Store that is not on this reader.
    App(AppInfo),
    /// A newer Cobalt, while a book has the large place.
    Update(News),
    /// The list of apps could not be fetched, and there is little without it.
    Unreachable,
    /// The reader starts with Books, and this puts it back.
    StartHere,
    Nothing,
}

/// All that one page says.
///
/// A launcher holds a handful of these at most, so the room the smaller kind
/// leaves unused is not worth a pointer to follow.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Page {
    Home {
        /// Whether there are notices to see, which older runtimes never keep.
        bell: bool,
        /// How many of them are new, when any are.
        new: Option<String>,
        first: First,
        /// The smaller things under it, as many as go side by side.
        beside: Vec<Thing>,
        items: Vec<Item>,
        foot: Foot,
    },
    Apps {
        sections: Vec<Section>,
        /// Whether another page follows this one.
        /// Which of the pages of every app this is, and how many there are.
        at: usize,
        of: usize,
    },
}

pub const OFFER: &str = "landing-offer";
/// Closes Cobalt, for the newer one to start next time.
pub const RESTART: &str = "home-restart";
/// Goes where a newer Cobalt is installed from.
pub const UPDATE: &str = "home-get-update";
pub const AGAIN: &str = "landing-again";
pub const WIFI: &str = "landing-wifi";
pub const CLOSE: &str = "landing-close";

/// The action that offers a group's apps.
pub fn offering(group: &str) -> String {
    format!("landing-get-{group}")
}

const MARGIN: i32 = 48;
/// Between one card and the next.
const GAP: i32 = 24;
/// How deep the logo's row is, and how much of its own size the logo is.
const HEAD: i32 = 112;
const LOGO: (i32, i32) = (3, 4);
/// The row of smaller things.
const SMALL: i32 = 192;
/// The least an app takes of a page, across and down, and the most it is
/// given down.
const WIDE: i32 = 232;
const LEAST: i32 = 190;
const MOST: i32 = 300;
const FOOT: i32 = 150;
/// What the picture at the foot has to itself.
const MARK: i32 = 150;
const BUTTON: i32 = 200;
/// The name of a group on the pages of every app, and a row under it.
const NAME: i32 = 74;
const ROW: i32 = 184;
const PAPER: [u8; 3] = [255; 3];
const INK: [u8; 3] = [0; 3];
const QUIET: [u8; 3] = [85; 3];
const DARK: [u8; 3] = [51; 3];

/// Leaves the pages of every app for Home, from whichever is up.
pub const LEAVE: &str = "apps-leave";

/// How many apps fit side by side on a page `across` units wide.
pub fn abreast(across: i32) -> usize {
    whole(Room::fit(across - 2 * MARGIN + GAP, WIDE + GAP, 4))
}

/// How many of the smaller things do.
pub fn beside(across: i32) -> usize {
    (abreast(across) / 2).max(2)
}

fn whole(count: i32) -> usize {
    usize::try_from(count).unwrap_or(1).max(1)
}

fn units(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(1)
}

/// How deep the first thing is on a page `height` units deep: enough for a
/// cover to be looked at, and no more on a large page than on two hands' worth.
fn large(height: i32) -> i32 {
    (height * 31 / 100).clamp(340, 460)
}

/// How many rows of apps go under the rest of Home.
fn deep(height: i32, foot: bool) -> usize {
    whole(Room::fit(under(height, foot), LEAST + GAP, 1))
}

/// What is left of Home for them.
fn under(height: i32, foot: bool) -> i32 {
    let foot = if foot { FOOT + GAP } else { 0 };
    height - HEAD - large(height) - SMALL - 2 * GAP - foot
}

/// Cobalt blue on a colour reader, and `grey` on any other.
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

/// Draws `page`, and says what on it can be tapped. What is over another
/// comes after it.
pub fn draw(on: &mut Drawing, page: &Page, covers: &Covers) -> Vec<Place> {
    let mut places = Vec::new();
    let (first, beside, items, foot) = match page {
        Page::Home {
            bell,
            new,
            first,
            beside,
            items,
            foot,
        } => {
            head(on, *bell, new.as_deref(), &mut places);
            (first, beside, items, foot)
        }
        Page::Apps { sections, at, of } => {
            every(on, sections, (*at, *of), &mut places);
            return places;
        }
    };
    let across = on.across() - 2 * MARGIN;
    let mut y = HEAD;
    let part = Part::new(MARGIN, y, across, large(on.height()));
    match first {
        First::Book(book) => leading(on, book, part, covers, &mut places),
        First::App(app) => lead(on, app, part, &mut places),
        First::News(news) => self::news(on, news, part, &mut places),
    }
    y += part.height + GAP;
    let many = self::beside(on.across());
    for (nth, thing) in beside.iter().enumerate() {
        let part = Part {
            y,
            height: SMALL,
            ..column(on.across(), nth, 1, many)
        };
        small(on, thing, part, covers, &mut places);
    }
    y += SMALL + GAP;
    let rows = deep(on.height(), *foot != Foot::Nothing);
    let tall = under(on.height(), *foot != Foot::Nothing) / units(rows) - GAP;
    let tall = tall.min(MOST);
    let columns = abreast(on.across());
    let mut at = 0;
    for item in items {
        let (row, from) = (at / columns, at % columns);
        let part = Part {
            y: y + units(row) * (tall + GAP),
            height: tall,
            ..column(on.across(), from, item.wide(), columns)
        };
        at += item.wide();
        on.card(part);
        match item {
            Item::App(tile) => app(on, tile, part, &mut places),
            Item::All => {
                mark(on, Glyph::App, "All apps", None, part);
                places.push((part, "next".to_owned()));
            }
            Item::Group(group) => offer(on, group, part, &mut places),
        }
    }
    self::foot(on, foot, &mut places);
    places
}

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
    if bell {
        let x = on.across() - MARGIN - 54;
        let y = HEAD / 2 - 35;
        on.glyph((x, y), Glyph::Bell, 54, INK);
        if let Some(new) = new {
            on.badge((x + 46, y + 6), 18, new, INK, PAPER);
        }
        let part = Part::new(x - 40, 0, on.across() - x + 40, HEAD);
        places.push((part, crate::notices::OPEN_LIST.to_owned()));
    }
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
        on.glyph(
            (
                part.x + (square - size) / 2,
                part.y + (part.height - size) / 2,
            ),
            glyph,
            size,
            INK,
        );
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

/// The book to go back to: its cover, what it is, and how far in along the
/// foot of it.
fn leading(on: &mut Drawing, book: &Thing, part: Part, covers: &Covers, places: &mut Vec<Place>) {
    const PAD: i32 = 34;
    on.card(part);
    let tall = part.height - 2 * PAD;
    let room = Part::new(part.x + PAD, part.y + PAD, tall, tall);
    let x = room.x + cover(on, book, room, covers) + 40;
    let right = part.x + part.width - PAD - 6;
    let mut y = part.y + PAD - 6;
    on.words((x, y), book.why, Letters::Plain, 28, QUIET);
    y += 44;
    let size = on.unbroken(&book.title, Letters::Title, 46, right - x);
    let most = whole((part.height - 230) / (size * 12 / 10)).min(3);
    y = on.lines(
        (x, y),
        &book.title,
        Letters::Title,
        size,
        (right - x, size * 12 / 10),
        most,
        INK,
    );
    let author = on.shortened(&book.author, Letters::Plain, 30, right - x);
    on.words((x, y + 8), &author, Letters::Plain, 30, QUIET);
    let foot = part.y + part.height - PAD;
    if let Some(read) = book.read {
        on.bar(
            Part::new(x, foot - 8, right - x, 8),
            read,
            Inks {
                bar: blue(on.shows_colour(), [34; 3]),
                rest: [204; 3],
                ..Inks::on(PAPER)
            },
        );
        let percent = format!("{}%", read / 10);
        let left = on.words_to((right, foot - 56), &percent, Letters::Plain, 29, INK);
        let state = on.shortened(&book.state, Letters::Plain, 29, left - 20 - x);
        on.words((x, foot - 56), &state, Letters::Plain, 29, INK);
    } else {
        on.words((x, foot - 36), &book.state, Letters::Plain, 29, INK);
    }
    places.push((part, book.action.clone()));
}

/// Something to get, laid out as a book is, with its icon for a cover.
fn news(on: &mut Drawing, news: &News, part: Part, places: &mut Vec<Place>) {
    const PAD: i32 = 34;
    const TALL: i32 = 84;
    on.card(part);
    let tall = part.height - 2 * PAD;
    let icon = Part::new(part.x + PAD, part.y + PAD, tall * 3 / 4, tall);
    on.plate(icon, blue(on.shows_colour(), DARK));
    let glyph = icon.width * 60 / 100;
    on.glyph(
        (
            icon.x + (icon.width - glyph) / 2,
            icon.y + (icon.height - glyph) / 2,
        ),
        news.glyph,
        glyph,
        PAPER,
    );
    let x = icon.x + icon.width + 40;
    let room = part.x + part.width - PAD - 6 - x;
    let mut y = part.y + PAD - 6;
    on.words((x, y), news.kind, Letters::Plain, 28, QUIET);
    y += 44;
    let size = on.unbroken(&news.title, Letters::Title, 46, room);
    let title = on.shortened(&news.title, Letters::Title, size, room);
    on.words((x, y), &title, Letters::Title, size, INK);
    y += size * 12 / 10 + 10;
    let button = Part::new(
        x,
        part.y + part.height - PAD - TALL,
        on.width(news.button, Letters::Plain, 31) + 88,
        TALL,
    );
    let most = whole((button.y - 12 - y) / 38).clamp(1, 3);
    on.lines(
        (x, y),
        &news.words,
        Letters::Plain,
        30,
        (room, 38),
        most,
        INK,
    );
    let ground = blue(on.shows_colour(), [34; 3]);
    on.button(button, news.button, 31, Some(ground));
    let place = if news.all { part } else { button };
    places.push((place, news.action.clone()));
}

/// The app to go back to. It has no cover, so it has the colour.
fn lead(on: &mut Drawing, app: &Lead, part: Part, places: &mut Vec<Place>) {
    on.plate(part, blue(on.shows_colour(), DARK));
    let glyph = part.height * 56 / 100;
    let y = part.y + (part.height - glyph) / 2;
    on.glyph((part.x + 52, y), app.glyph, glyph, PAPER);
    let x = part.x + 52 + glyph + 56;
    let room = part.x + part.width - 36 - x;
    let size = on.unbroken(&app.label, Letters::Title, 62, room);
    let label = on.shortened(&app.label, Letters::Title, size, room);
    let block = size * 12 / 10 + if app.fact.is_empty() { 0 } else { 48 };
    let mut y = part.y + (part.height - block) / 2 - 6;
    if !app.fact.is_empty() {
        on.words((x, y), &app.fact, Letters::Plain, 29, PAPER);
        y += 42;
    }
    on.words((x, y), &label, Letters::Title, size, PAPER);
    places.push((part, crate::opening(&app.name)));
}

/// One of the smaller things.
fn small(on: &mut Drawing, thing: &Thing, part: Part, covers: &Covers, places: &mut Vec<Place>) {
    const PAD: i32 = 22;
    on.card(part);
    let tall = part.height - 2 * PAD;
    let room = Part::new(part.x + PAD, part.y + PAD, tall, tall);
    let x = room.x + cover(on, thing, room, covers) + 24;
    let right = part.x + part.width - PAD - 10;
    let size = on.unbroken(&thing.title, Letters::Title, 32, right - x);
    on.lines(
        (x, part.y + PAD - 6),
        &thing.title,
        Letters::Title,
        size,
        (right - x, 40),
        2,
        INK,
    );
    let state = on.shortened(&thing.state, Letters::Plain, 27, right - x);
    let y = part.y + part.height - PAD - 32;
    on.words((x, y), &state, Letters::Plain, 27, QUIET);
    places.push((part, thing.action.clone()));
}

fn app(on: &mut Drawing, tile: &Tile, part: Part, places: &mut Vec<Place>) {
    mark(on, tile.glyph, &tile.label, tile.badge.as_deref(), part);
    places.push((part, crate::opening(&tile.name)));
}

/// An app's icon with the name under it.
fn mark(on: &mut Drawing, glyph: Glyph, label: &str, badge: Option<&str>, part: Part) {
    const LABEL: i32 = 28;
    let size = (part.height * 38 / 100).clamp(68, 96);
    let left = part.x + (part.width - size) / 2;
    let top = part.y + (part.height - size - 16 - LABEL * 12 / 10) / 2;
    on.glyph((left, top), glyph, size, INK);
    if let Some(badge) = badge {
        on.badge((left + size + 6, top + 8), 20, badge, INK, PAPER);
    }
    let label = on.shortened(label, Letters::Plain, LABEL, part.width - 16);
    let width = on.width(&label, Letters::Plain, LABEL);
    let at = (part.x + (part.width - width) / 2, top + size + 16);
    on.words(at, &label, Letters::Plain, LABEL, INK);
}

fn offer(on: &mut Drawing, group: &Group, part: Part, places: &mut Vec<Place>) {
    const TITLE: i32 = 34;
    const GLYPH: i32 = 48;
    const WORDS: i32 = 27;
    let (x, room) = (part.x + 26, part.width - 26 - 20);
    let title = on.shortened(groups::title(group.id), Letters::Title, TITLE, room);
    on.words((x, part.y + 16), &title, Letters::Title, TITLE, INK);
    let foot = part.y + part.height - 22;
    let get = Part::new(part.x + part.width - 20 - 136, foot - 58, 136, 60);
    on.button(get, "Get all", 28, None);
    let count = match group.names.len() {
        1 => "1 app".to_owned(),
        apps => format!("{apps} apps"),
    };
    on.words((x, foot - 44), &count, Letters::Plain, WORDS, QUIET);
    let y = (part.y + 62 + foot - 58) / 2 - GLYPH / 2;
    if group.glyphs.is_empty() {
        let names = on.shortened(&group.names.join(", "), Letters::Plain, WORDS, room);
        on.words((x, y + 8), &names, Letters::Plain, WORDS, INK);
    }
    let each = (GLYPH + 30).min(room / units(group.glyphs.len().max(1)));
    for (at, glyph) in (0..).zip(&group.glyphs) {
        on.glyph((x + at * each, y), *glyph, GLYPH, INK);
    }
    places.push((part, offering(group.id)));
}

/// A page of every app, by kind.
fn every(
    on: &mut Drawing,
    sections: &[Section],
    (at, of): (usize, usize),
    places: &mut Vec<Place>,
) {
    let across = on.across();
    on.glyph((MARGIN - 14, 26), Glyph::Previous, 56, INK);
    on.words((MARGIN + 54, 12), "Apps", Letters::Title, 56, INK);
    places.push((Part::new(0, 0, 300, HEAD), LEAVE.to_owned()));
    let columns = abreast(across);
    let mut y = HEAD;
    for (nth, section) in sections.iter().enumerate() {
        if nth > 0 {
            on.rule((MARGIN, y), across - 2 * MARGIN);
        }
        on.words((MARGIN, y + 20), section.title, Letters::Title, 34, INK);
        y += NAME;
        for row in section.tiles.chunks(columns) {
            for (at, tile) in row.iter().enumerate() {
                let part = Part {
                    y,
                    height: ROW - 10,
                    ..column(across, at, 1, columns)
                };
                app(on, tile, part, places);
            }
            y += ROW;
        }
    }
    on.listed(HEAD, at, of);
    let (back, more) = Drawing::ways(Drawing::turned(on.room()), at, of);
    places.extend(back.map(|part| (part, "previous".to_owned())));
    places.extend(more.map(|part| (part, "next".to_owned())));
}

/// A summary cut to one line: at the end of a clause where one fits, and
/// with an ellipsis where none does.
fn in_short(on: &Drawing, summary: &str, size: i32, room: i32) -> String {
    let fits = |words: &str| on.width(words, Letters::Plain, size) <= room;
    let summary = summary.trim_end_matches('.');
    if fits(summary) {
        return summary.to_owned();
    }
    [". ", "; ", ", ", " with "]
        .iter()
        .filter_map(|stop| summary.split_once(stop))
        .map(|(start, _)| start)
        .filter(|start| fits(start))
        .max_by_key(|start| start.len())
        .map_or_else(
            || on.shortened(summary, Letters::Plain, size, room),
            str::to_owned,
        )
}

fn banner(on: &mut Drawing, app: &AppInfo, part: Part, places: &mut Vec<Place>) {
    let (x, middle) = (part.x + MARK, part.y + FOOT / 2);
    let close = part.x + part.width - 24 - 44;
    let button = Part::new(close - 28 - 150, middle - 38, 150, 76);
    let room = button.x - 20 - x;
    on.glyph((part.x + (MARK - 84) / 2, middle - 42), app.glyph, 84, INK);
    on.words((x, middle - 60), "In the Store", Letters::Plain, 26, QUIET);
    let title = on.shortened(&app.title, Letters::Title, 36, room);
    on.words((x, middle - 32), &title, Letters::Title, 36, INK);
    let summary = in_short(on, &app.summary, 27, room);
    on.words((x, middle + 22), &summary, Letters::Plain, 27, INK);
    on.button(button, "View", 30, Some(blue(on.shows_colour(), [34; 3])));
    on.glyph((close, middle - 22), Glyph::Close, 44, INK);
    places.push((part, OFFER.to_owned()));
    let edge = part.x + part.width;
    let whole = Part::new(close - 24, part.y, edge - close + 24, FOOT);
    places.push((whole, CLOSE.to_owned()));
}

fn foot(on: &mut Drawing, foot: &Foot, places: &mut Vec<Place>) {
    if *foot == Foot::Nothing {
        return;
    }
    let part = Part::new(
        MARGIN,
        on.height() - GAP - FOOT,
        on.across() - 2 * MARGIN,
        FOOT,
    );
    on.card(part);
    if let Foot::App(app) = foot {
        banner(on, app, part, places);
        return;
    }
    let middle = part.y + FOOT / 2;
    let x = part.x + MARK;
    let button = Part::new(part.x + part.width - 24 - BUTTON, middle - 44, BUTTON, 88);
    let room = button.x - 20 - x;
    let ground = blue(on.shows_colour(), [34; 3]);
    let mark = |on: &mut Drawing, glyph| {
        on.glyph((part.x + (MARK - 80) / 2, middle - 40), glyph, 80, INK);
    };
    match foot {
        Foot::Unreachable => {
            mark(on, Glyph::Wifi);
            on.words(
                (x, middle - 58),
                "Check your Wi-Fi",
                Letters::Title,
                36,
                INK,
            );
            let words = "The list of apps couldn\u{2019}t be fetched.";
            on.lines(
                (x, middle - 4),
                words,
                Letters::Plain,
                27,
                (room, 34),
                2,
                QUIET,
            );
            let again = Part::new(button.x, middle - 66, BUTTON, 62);
            let settings = Part::new(button.x, middle + 4, BUTTON, 62);
            on.button(again, "Try again", 29, Some(ground));
            on.button(settings, "Settings", 29, None);
            places.push((again, AGAIN.to_owned()));
            places.push((settings, WIFI.to_owned()));
        }
        Foot::Update(news) => {
            mark(on, news.glyph);
            let wide = BUTTON + 40;
            let button = Part::new(button.x + BUTTON - wide, button.y, wide, 88);
            let room = button.x - 20 - x;
            let title = on.shortened(&news.title, Letters::Title, 36, room);
            on.words((x, middle - 58), news.kind, Letters::Plain, 26, QUIET);
            on.words((x, middle - 28), &title, Letters::Title, 36, INK);
            on.button(button, news.button, 29, Some(ground));
            places.push((button, news.action.clone()));
        }
        Foot::StartHere => {
            mark(on, Glyph::Book);
            let button = Part::new(button.x - 60, button.y, BUTTON + 60, 88);
            let words = "Cobalt starts with Books";
            on.words((x, middle - 27), words, Letters::Title, 34, INK);
            on.button(button, "Start with Apps", 30, None);
            places.push((button, "start-apps".to_owned()));
        }
        Foot::App(_) | Foot::Nothing => {}
    }
}

/// The apps of a group that could be installed. Once the catalog is known,
/// an app it does not carry is left out.
pub fn missing(
    group: &str,
    here: impl Fn(&str) -> bool,
    catalog: &[AppInfo],
) -> Vec<&'static Pick> {
    groups::offered(group)
        .filter(|pick| !here(pick.id))
        .filter(|pick| {
            catalog.is_empty()
                || catalog.iter().any(|app| {
                    app.id == pick.id && app.is_compatible_with(env!("CARGO_PKG_VERSION"))
                })
        })
        .collect()
}

/// The app the banner shows: one that is not installed and works without a
/// computer, picked by `turn`.
pub fn to_show(catalog: &[AppInfo], here: impl Fn(&str) -> bool, turn: u64) -> Option<&AppInfo> {
    let could: Vec<&AppInfo> = catalog
        .iter()
        .filter(|app| could_show(app, &here))
        .collect();
    let nth = turn.checked_rem(u64::try_from(could.len()).ok()?)?;
    could.get(usize::try_from(nth).ok()?).copied()
}

/// Whether an app of the Store is worth showing to somebody without it.
pub fn could_show(app: &AppInfo, here: impl Fn(&str) -> bool) -> bool {
    !here(&app.id)
        && !app.is_installed()
        && groups::group_of(&app.id) != TOOLS
        && app.is_compatible_with(env!("CARGO_PKG_VERSION"))
        // An app that says it needs an account or a computer would lead most
        // of those who meet it here to a page they can do nothing on.
        && !app.summary.contains("Needs ")
}

/// The groups none of whose apps are here, with what marks each app.
pub fn groups_to_get(here: impl Fn(&str) -> bool + Copy, catalog: &[AppInfo]) -> Vec<Group> {
    GROUPS
        .into_iter()
        .filter_map(|id| {
            let picks = missing(id, here, catalog);
            if picks.is_empty() || picks.len() < groups::offered(id).count() {
                return None;
            }
            let glyph = |pick: &&Pick| Some(catalog.iter().find(|app| app.id == pick.id)?.glyph);
            Some(Group {
                id,
                glyphs: picks.iter().filter_map(glyph).collect(),
                names: picks.iter().map(|pick| pick.name).collect(),
            })
        })
        .collect()
}

/// What goes in the grid of apps on Home: the apps in the order they came,
/// then groups to get as far as there is room for them. The last place leads
/// to every app where there are more than the grid holds.
pub fn grid(tiles: Vec<Tile>, groups: Vec<Group>, size: (i32, i32), foot: bool) -> Vec<Item> {
    let columns = abreast(size.0);
    let mut left = columns * deep(size.1, foot);
    if tiles.len() > left {
        let shown = tiles.into_iter().take(left - 1).map(Item::App);
        return shown.chain([Item::All]).collect();
    }
    left -= tiles.len();
    let mut items: Vec<Item> = tiles.into_iter().map(Item::App).collect();
    if groups.is_empty() || left == 0 {
        return items;
    }
    // A group is two apps wide. Where a row is even, an odd app before the
    // groups is given company. Where it is not, the place at the end of the
    // first row two groups do not fill is.
    let mut all = columns % 2 == 0 && items.len() % 2 == 1;
    let mut used = items.len();
    if all {
        items.push(Item::All);
        used += 1;
        left -= 1;
    }
    for group in groups {
        if columns - used % columns == 1 {
            if all || left == 0 {
                break;
            }
            items.push(Item::All);
            all = true;
            used += 1;
            left -= 1;
        }
        if left < 2 {
            break;
        }
        items.push(Item::Group(group));
        used += 2;
        left -= 2;
    }
    if columns % 2 == 1 && !all && left > 0 {
        items.push(Item::All);
    }
    items
}

/// Every app by kind, over as many pages as they need. A kind that does not
/// fit is carried on over the page under its name again.
pub fn every_app(tiles: Vec<Tile>, across: i32, height: i32) -> Vec<Vec<Section>> {
    let room = height - HEAD;
    let pages = by_kind(tiles.clone(), across, room);
    if pages.len() < 2 {
        return pages;
    }
    by_kind(tiles, across, room - Drawing::TURN)
}

fn by_kind(tiles: Vec<Tile>, across: i32, room: i32) -> Vec<Vec<Section>> {
    let columns = abreast(across);
    let mut pages: Vec<Vec<Section>> = vec![Vec::new()];
    let mut used = 0;
    let mut tiles = tiles;
    for group in GROUPS {
        let (here, rest) = tiles
            .into_iter()
            .partition::<Vec<_>, _>(|tile| groups::group_of(&tile.name) == group);
        tiles = rest;
        for (nth, row) in here.chunks(columns).enumerate() {
            let new = used + ROW + if nth == 0 { NAME } else { 0 } > room;
            if new && used > 0 {
                pages.push(Vec::new());
                used = 0;
            }
            let page = pages.last_mut().expect("there is always a page");
            if nth == 0 || used == 0 {
                page.push(Section {
                    title: groups::title(group),
                    tiles: Vec::new(),
                });
                used += NAME;
            }
            let section = page.last_mut().expect("one was just put there");
            section.tiles.extend(row.iter().cloned());
            used += ROW;
        }
    }
    pages
}
