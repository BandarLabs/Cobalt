//! The home page: what is opened most, large, and every other app after it.
//!
//! Drawn whole, with [`Drawing`], on a reader held upright at an ordinary
//! text size. Any other gets the grid of icons it always had, which is laid
//! out and so grows with the type.
//!
//! Tiles alternate between grey and white. A colour reader draws the logo,
//! the large tile and the banner in Cobalt blue and nothing else. A group none
//! of whose apps is installed has a tile twice as wide that opens the list of
//! them, so the page is not empty on a reader that has no apps yet.

use kobo_bundles::groups::{self, GROUPS, TOOLS};
use kobo_bundles::Pick;
use kobo_sdk::{logo, Accent, AppInfo, Drawing, Glyph, Letters, Part, PictureLink, Room};

/// The app the page leads with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lead {
    pub name: String,
    pub label: String,
    pub glyph: Glyph,
    /// Why this app has the large tile, or empty.
    pub fact: String,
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

/// One tile across a row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Item {
    App(Tile),
    Group(Group),
    /// The page after this one, where the last of the tiles would be.
    More,
    /// The page before it, where the first would be.
    Back,
}

/// One row of tiles. They share what the row has of the page's width.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Row {
    pub items: Vec<Item>,
    /// How many tiles there would be if the row were full.
    pub of: usize,
}

/// What the foot of a page is for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Foot {
    /// Now and then, an app from the Store that is not on this reader.
    App(AppInfo),
    /// The list of apps could not be fetched, and there is little without it.
    Unreachable,
    /// The reader starts with Books, and this puts it back.
    StartHere,
    Nothing,
}

/// All that one page says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    /// On the first page only, beside its first two rows.
    pub lead: Option<Lead>,
    /// Whether there are notices to see, which older runtimes never keep.
    pub bell: bool,
    /// How many of them are new, when any are.
    pub new: Option<String>,
    pub rows: Vec<Row>,
    /// How many apps go side by side.
    pub abreast: usize,
    /// How many rows the page is laid out for.
    pub deep: usize,
    pub foot: Foot,
}

pub const OFFER: &str = "landing-offer";
pub const AGAIN: &str = "landing-again";
pub const WIFI: &str = "landing-wifi";
pub const CLOSE: &str = "landing-close";

/// The action that offers a group's apps.
pub fn offering(group: &str) -> String {
    format!("landing-get-{group}")
}

const MARGIN: i32 = 36;
/// How deep the logo's row is, and how much of its own size the logo is.
const HEAD: i32 = 118;
const LOGO: (i32, i32) = (3, 4);
/// The least an app takes of a page, across and down.
const WIDE: i32 = 252;
const LEAST: i32 = 204;
/// The row height used while everything still fits on one page.
const EASY: i32 = 240;
/// Deeper than this a tile looks empty.
const MOST: i32 = 400;
const FOOT: i32 = 150;
/// What the picture at the foot has to itself.
const MARK: i32 = 236;
const BUTTON: i32 = 200;
const RULE: [u8; 3] = [187; 3];
const PAPER: [u8; 3] = [255; 3];
const SHADE: [u8; 3] = [221; 3];
const INK: [u8; 3] = [0; 3];
const QUIET: [u8; 3] = [68; 3];
/// The large tile covers this many tiles across and down.
const LARGE: usize = 2;
/// The fewest apps side by side: a large tile, and as much beside it.
const FEWEST: usize = 4;

/// How many apps fit side by side on a page `across` units wide.
pub fn abreast(across: i32) -> usize {
    usize::try_from(Room::fit(across, WIDE, 4)).unwrap_or(FEWEST)
}

/// How many rows of `each` go on a page `height` deep. The foot's place is
/// always counted, so that no tile moves on the visits that have one.
fn room(height: i32, each: i32) -> usize {
    usize::try_from((height - HEAD - FOOT) / each)
        .unwrap_or(LARGE)
        .max(LARGE)
}

/// Cobalt blue on a colour reader, and `grey` on any other.
fn blue(colour: bool, grey: [u8; 3]) -> [u8; 3] {
    if colour {
        Accent::Cobalt.shades().strong
    } else {
        grey
    }
}

fn whole(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(1).max(1)
}

/// Something to tap, and the name of what it does.
type Place = (Part, String);

/// Draws `page`, and says what on it can be tapped. What is over another
/// comes after it.
pub fn draw(on: &mut Drawing, page: &Page) -> Vec<Place> {
    let mut places = Vec::new();
    head(on, page, &mut places);
    let foot_height = if page.foot == Foot::Nothing { 0 } else { FOOT };
    let filling = (on.height() - HEAD - foot_height) / whole(page.deep);
    // A little deeper is better than a strip left over under the last row.
    let deep = if filling > MOST * 6 / 5 {
        MOST
    } else {
        filling
    };
    let beside = on.across() * whole(LARGE) / whole(page.abreast);
    if let Some(first) = &page.lead {
        let part = Part::new(0, HEAD, beside, deep * whole(LARGE));
        lead(on, first, part, &mut places);
    }
    for (nth, row) in page.rows.iter().enumerate() {
        let from = if page.lead.is_some() && nth < LARGE {
            beside
        } else {
            0
        };
        let (of, y) = (whole(row.of), HEAD + whole(nth + 1) * deep - deep);
        let edge = |at: usize| {
            let at = i32::try_from(at).unwrap_or(0);
            from + (on.across() - from) * at / of
        };
        let parts: Vec<Part> = (0..row.items.len())
            .map(|at| Part::new(edge(at), y, edge(at + 1) - edge(at), deep))
            .collect();
        for (at, (item, part)) in row.items.iter().zip(parts).enumerate() {
            // By turns, down the page as well as across. The large tile is
            // two of the small ones across, and one of the wide ones.
            let wide = row.of < page.abreast - if from > 0 { LARGE } else { 0 };
            let turn = nth + at + usize::from(wide && from == 0);
            let ground = if turn % 2 == 0 { SHADE } else { PAPER };
            if ground == SHADE {
                on.fill(part, SHADE);
            }
            match item {
                Item::App(tile) => {
                    mark(
                        on,
                        tile.glyph,
                        &tile.label,
                        tile.badge.as_deref(),
                        part,
                        ground,
                    );
                    places.push((part, crate::opening(&tile.name)));
                }
                Item::More => {
                    mark(on, Glyph::Next, "More", None, part, PAPER);
                    places.push((part, "next".to_owned()));
                }
                Item::Back => {
                    mark(on, Glyph::Previous, "Back", None, part, PAPER);
                    places.push((part, "previous".to_owned()));
                }
                Item::Group(group) => offer(on, group, part, &mut places),
            }
        }
    }
    foot(on, page, &mut places);
    places
}

/// [`draw`]'s places as links on a page of `size` pixels.
pub fn links(size: Room, places: &[Place]) -> Vec<PictureLink> {
    places
        .iter()
        .map(|(part, action)| Drawing::link(size, *part, kobo_sdk::action_id(action)))
        .collect()
}

fn head(on: &mut Drawing, page: &Page, places: &mut Vec<Place>) {
    let ground = blue(on.shows_colour(), INK);
    let small = |units: i32| units * LOGO.0 / LOGO.1;
    let top = (HEAD - small(logo::SIZE.1)) / 2 - 4;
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
    if page.bell {
        let x = on.across() - MARGIN - 60;
        let y = HEAD / 2 - 34;
        on.glyph((x, y), Glyph::Bell, 60, INK);
        if let Some(new) = &page.new {
            on.badge((x + 50, y + 6), 18, new, INK, PAPER);
        }
        let part = Part::new(x - 40, 0, on.across() - x + 40, HEAD);
        places.push((part, crate::notices::OPEN_LIST.to_owned()));
    }
}

fn lead(on: &mut Drawing, app: &Lead, part: Part, places: &mut Vec<Place>) {
    let ground = blue(on.shows_colour(), [51; 3]);
    on.block(part, ground);
    let (x, room) = (part.x + 44, part.width - 44 - 24);
    let glyph = (part.height * 45 / 100).min(300);
    on.glyph((x - glyph / 12, part.y + 44), app.glyph, glyph, PAPER);
    let size = on.unbroken(&app.label, Letters::Title, 66, room);
    let label = on.shortened(&app.label, Letters::Title, size, room);
    let foot = part.y + part.height - 40;
    let above = if app.fact.is_empty() { 0 } else { 54 };
    on.words(
        (x, foot - above - size * 12 / 10),
        &label,
        Letters::Title,
        size,
        PAPER,
    );
    on.words((x, foot - 36), &app.fact, Letters::Plain, 31, PAPER);
    places.push((part, crate::opening(&app.name)));
}

/// An app's tile: its icon with the name under it.
fn mark(
    on: &mut Drawing,
    glyph: Glyph,
    label: &str,
    badge: Option<&str>,
    part: Part,
    ground: [u8; 3],
) {
    const LABEL: i32 = 29;
    let size = (part.height * 38 / 100).clamp(72, 132);
    let left = part.x + (part.width - size) / 2;
    let top = part.y + (part.height - size - 14 - LABEL * 12 / 10) / 2;
    on.glyph((left, top), glyph, size, INK);
    if let Some(badge) = badge {
        on.badge((left + size + 6, top + 8), 20, badge, INK, ground);
    }
    let label = on.shortened(label, Letters::Plain, LABEL, part.width - 12);
    let width = on.width(&label, Letters::Plain, LABEL);
    let at = (part.x + (part.width - width) / 2, top + size + 14);
    on.words(at, &label, Letters::Plain, LABEL, INK);
}

fn offer(on: &mut Drawing, group: &Group, part: Part, places: &mut Vec<Place>) {
    const TITLE: i32 = 38;
    const GLYPH: i32 = 64;
    const WORDS: i32 = 28;
    let (x, room) = (part.x + 32, part.width - 32 - 20);
    // A title, a row of marks and a line, with the slack shared between them.
    let slack = (part.height - TITLE * 12 / 10 - GLYPH - WORDS * 12 / 10).max(24);
    let mut y = part.y + slack / 4;
    let title = on.shortened(groups::title(group.id), Letters::Title, TITLE, room);
    on.words((x, y), &title, Letters::Title, TITLE, INK);
    y += TITLE * 12 / 10 + slack / 4;
    if group.glyphs.is_empty() {
        let names = on.shortened(&group.names.join(", "), Letters::Plain, WORDS, room);
        on.words((x, y + 8), &names, Letters::Plain, WORDS, INK);
    }
    let each = (GLYPH + 36).min(room / whole(group.glyphs.len()));
    for (at, glyph) in (0..).zip(&group.glyphs) {
        on.glyph((x + at * each, y), *glyph, GLYPH, INK);
    }
    y += GLYPH + slack / 4;
    let count = match group.names.len() {
        1 => "1 app".to_owned(),
        apps => format!("{apps} apps"),
    };
    on.words((x, y), &count, Letters::Plain, WORDS, QUIET);
    places.push((part, offering(group.id)));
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

fn banner(on: &mut Drawing, app: &AppInfo, y: i32, places: &mut Vec<Place>) {
    let part = Part::new(0, y, on.across(), FOOT);
    on.block(part, blue(on.shows_colour(), [51; 3]));
    let (x, middle) = (MARK + 24, y + FOOT / 2);
    let close = on.across() - MARGIN - 48;
    let button = Part::new(close - 32 - 176, middle - 44, 176, 88);
    let room = button.x - 20 - x;
    on.glyph(((MARK - 92) / 2, middle - 46), app.glyph, 92, PAPER);
    on.words((x, middle - 66), "In the Store", Letters::Plain, 27, PAPER);
    let title = on.shortened(&app.title, Letters::Title, 42, room);
    on.words((x, middle - 35), &title, Letters::Title, 42, PAPER);
    let summary = in_short(on, &app.summary, 28, room);
    on.words((x, middle + 27), &summary, Letters::Plain, 28, PAPER);
    on.button(button, "View", 32, Some(PAPER));
    on.glyph((close, middle - 24), Glyph::Close, 48, PAPER);
    places.push((part, OFFER.to_owned()));
    let whole = Part::new(close - 24, y, on.across() - close + 24, FOOT);
    places.push((whole, CLOSE.to_owned()));
}

fn foot(on: &mut Drawing, page: &Page, places: &mut Vec<Place>) {
    let y = on.height() - FOOT;
    if let Foot::App(app) = &page.foot {
        banner(on, app, y, places);
        return;
    }
    if page.foot == Foot::Nothing {
        return;
    }
    on.fill(Part::new(0, y, on.across(), 2), RULE);
    let middle = y + FOOT / 2;
    let x = MARK + 24;
    let button = Part::new(on.across() - MARGIN - BUTTON, middle - 48, BUTTON, 96);
    let room = button.x - 20 - x;
    let ground = blue(on.shows_colour(), INK);
    let mark = |on: &mut Drawing, glyph| {
        on.glyph(((MARK - 88) / 2, middle - 44), glyph, 88, INK);
    };
    match &page.foot {
        Foot::Unreachable => {
            mark(on, Glyph::Wifi);
            on.words(
                (x, middle - 50),
                "Check your Wi-Fi",
                Letters::Title,
                42,
                INK,
            );
            let words = "The list of apps couldn\u{2019}t be fetched.";
            on.lines(
                (x, middle + 8),
                words,
                Letters::Plain,
                28,
                (room, 36),
                2,
                QUIET,
            );
            let again = Part::new(button.x, middle - 70, BUTTON, 66);
            let settings = Part::new(button.x, middle + 4, BUTTON, 66);
            on.button(again, "Try again", 31, Some(ground));
            on.button(settings, "Settings", 31, None);
            places.push((again, AGAIN.to_owned()));
            places.push((settings, WIFI.to_owned()));
        }
        Foot::StartHere => {
            mark(on, Glyph::Book);
            let button = Part::new(button.x - 60, button.y, BUTTON + 60, 96);
            let words = "Cobalt starts with Books";
            on.words((x, middle - 29), words, Letters::Title, 38, INK);
            on.button(button, "Start with Apps", 31, None);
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
        .filter(|app| {
            !here(&app.id)
                && !app.is_installed()
                && groups::group_of(&app.id) != TOOLS
                && app.is_compatible_with(env!("CARGO_PKG_VERSION"))
        })
        .collect();
    let nth = turn.checked_rem(u64::try_from(could.len()).ok()?)?;
    could.get(usize::try_from(nth).ok()?).copied()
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

/// Every tile in rows of `abreast`, the first two of them beside the large
/// tile where a page has it. The apps come first, unless there is hardly one.
/// What is left of their last row goes to a group, and the others follow.
pub fn rows(tiles: Vec<Item>, groups: Vec<Group>, abreast: usize, lead: bool) -> Vec<Row> {
    let beside = abreast - LARGE;
    let mut left = tiles.len();
    let few = lead && left < beside;
    let mut tiles = tiles.into_iter();
    let mut groups = groups.into_iter().map(Item::Group);
    let mut rows = Vec::new();
    while left + groups.len() > 0 {
        let of = if lead && rows.len() < LARGE {
            beside
        } else {
            abreast
        };
        let wide = of / 2;
        let some = left.min(of);
        let row = if some == of || groups.len() == 0 {
            left -= some;
            Row {
                items: tiles.by_ref().take(some).collect(),
                of,
            }
        } else if some == 0 || (few && groups.len() >= wide) {
            Row {
                items: groups.by_ref().take(wide).collect(),
                of: wide,
            }
        } else if some < wide {
            // As wide as the groups they stand beside.
            left = 0;
            let mut items: Vec<Item> = groups.by_ref().take(wide - some).collect();
            items.extend(tiles.by_ref());
            Row { items, of: wide }
        } else {
            left = 0;
            Row {
                items: tiles.by_ref().collect(),
                of,
            }
        };
        rows.push(row);
    }
    rows
}

/// How the tiles are spread over pages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Spread {
    pub pages: Vec<Vec<Row>>,
    pub abreast: usize,
    pub deep: usize,
}

/// Every app, on as few pages as they need. A page with room to spare has
/// fewer and wider tiles, and groups to get as far as there is room for them.
/// Where one page will not do, its last tile is the way to the next.
pub fn spread(tiles: Vec<Tile>, mut groups: Vec<Group>, across: i32, height: i32) -> Spread {
    let most = abreast(across);
    let tiles: Vec<Item> = tiles.into_iter().map(Item::App).collect();
    loop {
        for abreast in FEWEST..=most {
            let rows = rows(tiles.clone(), groups.clone(), abreast, true);
            let deep = rows.len().max(LARGE);
            let easy = if abreast == most { LEAST } else { EASY };
            if deep <= room(height, easy) {
                // A lone row or two would be stretched to the foot.
                return Spread {
                    pages: vec![rows],
                    abreast,
                    deep: deep.max(3),
                };
            }
        }
        if groups.pop().is_none() {
            break;
        }
    }
    let deep = room(height, LEAST);
    let mut pages = Vec::new();
    let mut left = tiles;
    while !left.is_empty() {
        let lead = pages.is_empty();
        let holds = deep * most - if lead { LARGE * LARGE } else { 1 };
        let rest =
            left.split_off(
                left.len()
                    .min(if left.len() > holds { holds - 1 } else { holds }),
            );
        if !lead {
            left.insert(0, Item::Back);
        }
        if !rest.is_empty() {
            left.push(Item::More);
        }
        pages.push(rows(left, Vec::new(), most, lead));
        left = rest;
    }
    Spread {
        pages,
        abreast: most,
        deep,
    }
}
