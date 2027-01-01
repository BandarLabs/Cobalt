//! The shelves of Books that are drawn whole, each as one picture: the
//! covers of the library, and what was open lately.
//!
//! Each cover has a readable title and a quieter line of reading progress.
//! The whole cell opens the same book, including its caption.
//!
//! A drawn page is set by the panel and not by the text size, so an owner
//! who reads at a large size, or holds the reader sideways, gets the laid
//! out shelves instead. So does anybody Books has to tell that something
//! went wrong: those screens carry the words and the way to put it right.

use crate::{
    action_id, articles, articles_word, books_word, clock_now, drawable, ActionId, Books, Context,
    Document, Filter, Glyph, Screen, ScreenBuilder, Shelf, Thumb, View, CLEAR_SEARCH, FILTER, NEXT,
    PREVIOUS, SEARCH, SORT, SYNC,
};
use kobo_sdk::on_home::{self, OnHome};
use kobo_sdk::places::LibraryTabs;
use kobo_sdk::{
    Accent, Art, Drawing, Inks, Jacket, KoboApp, Letters, Part, PictureHandle, PictureLink, Place,
    Room, StoreResult, TilePicture,
};
use kobo_ui::cover_ground;

const HANDLE: PictureHandle = PictureHandle(91);
/// The margin of the page.
const EDGE: i32 = 48;
/// How deep the name of the page and the line of its shelves are together,
/// and what the line that arranges a shelf adds.
const HEADER: i32 = Drawing::UNDER_TITLE + 24;
const ARRANGED: i32 = 72;
/// The least a cover takes across a page, and down it with its caption.
const CELL: (i32, i32) = (300, 500);
const BETWEEN: i32 = 44;
/// Reserve two lines for every title so covers stay aligned across a row.
const TITLE_GAP: i32 = 12;
const TITLE_STEP: i32 = 34;
const UNDER: i32 = TITLE_GAP + 2 * TITLE_STEP + 36;
/// The least a book takes of Recent.
const ROW: i32 = 238;
/// And an article of the list.
const STORY: i32 = 156;

fn whole(count: i32) -> usize {
    usize::try_from(count).unwrap_or(1)
}

/// The room a shelf is drawn in: under the clock, over the bar.
fn shelf_room(context: &Context) -> Room {
    let strip = context.metrics().status_band_height();
    context
        .page_room(false, true)
        .less(u32::try_from(strip).unwrap_or(0))
}

/// How many books go across a shelf and down it, in `down` units of a page.
fn shelved(across: i32, down: i32) -> (i32, i32) {
    (
        Room::fit(across - 2 * EDGE + BETWEEN, CELL.0, 3),
        Room::fit(down - HEADER - ARRANGED, CELL.1, 2),
    )
}

/// How many of a list's rows go on a page, in `down` units of it.
fn listed(setting: Setting, down: i32) -> i32 {
    match setting {
        Setting::Articles => Room::fit(down - HEADER, STORY, 6),
        Setting::Books | Setting::Covers => Room::fit(down - HEADER, ROW, 5),
    }
}

const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];
const QUIET: [u8; 3] = [85; 3];

#[derive(Debug, Default)]
pub struct State {
    drawn: Option<Drawn>,
    pub(super) list: bool,
    pub(super) adding: bool,
    /// What was last left for Home, and whose covers.
    left: Option<Vec<OnHome>>,
    left_covers: [Option<String>; on_home::MOST],
    /// Which of those Home asked for, until the store says what it was.
    asked: Option<usize>,
    /// Whether a test asked for the pages as they are drawn. Those written
    /// for the laid out shelves, which large text still gets, read the words
    /// and tiles on a screen, and a picture has neither.
    #[cfg(test)]
    pub(crate) drawn_in_tests: bool,
}

/// The page drawn last, kept so that coming back to it draws nothing.
#[derive(Debug)]
struct Drawn {
    key: String,
    picture: Thumb,
    places: Vec<(Part, Target)>,
    /// What makes it turn on a dark screen, and its covers stay.
    turning: Vec<PictureLink>,
}

/// What a part of a page is for.
#[derive(Clone, Debug)]
enum Target {
    /// Opens a book or an article, by library id, and is held for more.
    Open(String),
    Action(&'static str),
}

#[derive(Clone, Debug)]
struct Entry {
    id: String,
    title: String,
    author: String,
    state: String,
    /// How far in, of a thousand, in a book that is not finished.
    read: Option<u16>,
    finished: bool,
}

/// One of the shelves a page can be turned to, and what goes there.
type Tab = (&'static str, &'static str);

/// How what is on a shelf is set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Setting {
    Covers,
    Books,
    Articles,
}

/// Everything a page is drawn from but the covers.
#[derive(Debug)]
struct Sheet {
    setting: Setting,
    title: String,
    /// The shelves the line under the title goes between, and which it is.
    tabs: Vec<Tab>,
    at: usize,
    /// What can be done to the shelf, from the right of its title.
    marks: Vec<(&'static str, Glyph)>,
    /// What is said across from the shelves, where the page has no line for
    /// what arranges it.
    aside: String,
    /// What arranges the shelf, and how many are on it.
    arranged: Option<(Vec<Tab>, String)>,
    /// The bar's place this is a page of, or none when Back leads out of it.
    place: Place,
    books: Vec<Entry>,
    /// Which page of the shelf this is, and how many there are.
    turned: (usize, usize),
}

impl Sheet {
    /// How far down the page there is for books: all of it, or down to the
    /// way to the other pages.
    fn down(&self, page: &Drawing) -> i32 {
        if self.turned.1 > 1 {
            page.height() - Drawing::TURN
        } else {
            page.height()
        }
    }
}

impl Books {
    /// Whether the drawn pages are what this owner gets just now.
    pub(crate) fn may_draw(&self, context: &Context) -> bool {
        #[cfg(test)]
        if !self.pages.drawn_in_tests {
            return false;
        }
        context.draws_pages() && !self.progress.failed && self.held.failed.is_none()
    }

    /// Whether this shelf has a drawn page. One of articles does not while it
    /// has a step to take on the computer to show, which is words and a
    /// command to copy.
    pub(crate) fn draws_shelf(&self, context: &Context, pile: Shelf) -> bool {
        self.may_draw(context) && !(pile.lists_articles() && self.articles.said.is_some())
    }

    /// The shelf's books, a drawn page at a time.
    pub(crate) fn drawn_pages(
        &self,
        context: &Context,
        pile: Shelf,
        count: usize,
    ) -> Vec<Vec<usize>> {
        let room = shelf_room(context);
        let most = |down| {
            whole(match pile {
                Shelf::Recent => listed(Setting::Books, down),
                Shelf::Articles | Shelf::Archive => listed(Setting::Articles, down),
                Shelf::Library | Shelf::KoboReader if self.pages.list => {
                    listed(Setting::Books, down - ARRANGED)
                }
                Shelf::Library | Shelf::KoboReader => {
                    let (columns, rows) = shelved(room.across, down);
                    columns * rows
                }
            })
        };
        // The way to the other pages takes room only where there are some.
        let mut each = most(room.down());
        if count > each {
            each = most(room.down() - Drawing::TURN);
        }
        (0..count)
            .collect::<Vec<_>>()
            .chunks(each)
            .map(<[usize]>::to_vec)
            .collect()
    }

    fn entry(&self, index: usize) -> Entry {
        let document = &self.documents[index];
        let place = self
            .recent
            .iter()
            .find(|recent| recent.id == document.id && recent.opened());
        let mut read = None;
        let mut finished = false;
        let state = if !document.on_card {
            "Not downloaded".to_owned()
        } else if document.belongs_here() && !document.opens_here(self.largest()) {
            "Too large to open here".to_owned()
        } else {
            match place {
                None => "Unread".to_owned(),
                Some(place) if place.page == 0 => {
                    read = Some(0);
                    "In progress".to_owned()
                }
                Some(place) if place.page >= place.pages => {
                    finished = true;
                    "Finished".to_owned()
                }
                Some(place) => {
                    let share = u64::from(place.page) * 1000 / u64::from(place.pages.max(1));
                    read = Some(u16::try_from(share).unwrap_or(1000));
                    format!("Page {} of {}", place.page, place.pages)
                }
            }
        };
        let site = articles::is_article(&document.id)
            .then(|| self.kept(&document.id).site)
            .flatten();
        Entry {
            id: document.id.clone(),
            title: document.title.clone(),
            author: site
                .map(|site| drawable(&site))
                .or_else(|| document.author.clone())
                .unwrap_or_default(),
            state,
            read,
            finished,
        }
    }

    /// The book to go back to: the one opened last, or the first there is. An
    /// article read since does not take the place of the book somebody is in
    /// the middle of.
    fn leading(&self) -> Option<usize> {
        self.recent
            .iter()
            .filter(|recent| {
                // A note opened here belongs to the application it was
                // written in, and is not a book to go back to.
                recent.opened()
                    && !articles::is_article(&recent.id)
                    && !recent.id.contains("/vault/")
            })
            .find_map(|recent| {
                self.documents.iter().position(|document| {
                    document.id == recent.id && document.opens_here(self.largest())
                })
            })
            .or_else(|| self.members(Shelf::Library).first().copied())
    }

    /// How many books, saying so when the listing stopped before the last.
    fn how_many(&self, count: usize) -> String {
        if self.truncated {
            format!("{}+ books", crate::grouped(count))
        } else {
            books_word(count)
        }
    }

    /// The shelves of books there are, as the line under the title has them.
    pub(crate) fn tabs(&self, context: &Context) -> LibraryTabs {
        LibraryTabs {
            recent: !self.members(Shelf::Recent).is_empty(),
            kobo_reader: !self.members(Shelf::KoboReader).is_empty(),
            printed: self.printed.count() > 0,
            audiobooks: context.plays_audio(),
        }
    }

    /// Keep the Library tabs and the bar when there are no covers to draw.
    pub(crate) fn drawn_empty(&mut self, context: &mut Context) -> Option<Screen> {
        use kobo_bundles::Art as Engraving;
        let size = shelf_room(context);
        let colour = context.panel_shows_colour();
        let tabs = self.tabs(context).all();
        let key = format!("empty{size:?}{colour}{tabs:?}{}", self.library_failed);
        if self.pages.drawn.as_ref().is_none_or(|page| page.key != key) {
            let mut page = Drawing::new(size, colour)?;
            let mut places: Vec<_> = page
                .headed("Library", &[], &tabs, 0)
                .into_iter()
                .map(|(part, name)| (part, Target::Action(name)))
                .collect();
            let w = page.across();
            let (print, width, title, hint, action, label) = if self.library_failed {
                (
                    Engraving::Rabbit,
                    504,
                    "Couldn’t load your library",
                    "Cobalt couldn’t read the list of books.",
                    crate::RELIST,
                    "Try again",
                )
            } else {
                (
                    Engraving::Armchair,
                    402,
                    "No books yet",
                    "You can copy EPUBs and PDFs over USB.",
                    crate::CLASSICS,
                    "Get free classics",
                )
            };
            let height = (page.height() - 785).clamp(200, 490);
            let top = (page.height() - height - 290) / 2;
            if top < HEADER {
                return None;
            }
            let area = Part::new((w - width) / 2, top, width, height);
            let (x, y) = page.pixels_of(area);
            let cut = print.cut(x, y, colour)?;
            page.art(
                area,
                Art {
                    width: x,
                    height: y,
                    grey: &cut.grey,
                    colour: cut.colour.as_deref(),
                },
            );
            let base = top + height + 44;
            let mut center = |text: &str, y, face, scale, ink| {
                let left = (w - page.width(text, face, scale)) / 2;
                if left < EDGE {
                    return None;
                }
                page.words((left, y), text, face, scale, ink);
                Some(())
            };
            center(title, base, Letters::Title, 54, BLACK)?;
            center(hint, base + 93, Letters::Plain, 35, QUIET)?;
            let button = Part::new((w - 504) / 2, base + 188, 504, 104);
            page.button(
                button,
                label,
                36,
                Some(if colour {
                    Accent::Cobalt.shades().strong
                } else {
                    BLACK
                }),
            );
            places.push((button, Target::Action(action)));
            if !self.library_failed {
                let send = Part::new(button.x, button.y + button.height + 12, button.width, 96);
                if send.y + send.height > page.height() {
                    return None;
                }
                page.button(send, "Send from computer", 35, None);
                places.push((send, Target::Action(kobo_sdk::places::SEND_GUIDE)));
            }
            self.pages.drawn = Some(Drawn {
                key: key.clone(),
                turning: page.turning(),
                picture: Thumb::from_picture(page.finish()?),
                places,
            });
        }
        let picture = self.set_down(context, &key)?;
        Some(
            ScreenBuilder::new("books-shelf")
                .places(Place::Library)
                .full_bleed_picture(picture, 500)
                .picture_links(self.links(size, (0, 1)))
                .build(),
        )
    }

    /// One page of the Library, Kobo reader or Recent.
    pub(crate) fn drawn_shelf(
        &mut self,
        context: &mut Context,
        pile: Shelf,
        page: &[usize],
        count: usize,
        turned: (usize, usize),
    ) -> Option<Screen> {
        let sought = !self.library.query.is_empty();
        let tabs = self.tabs(context).all();
        let sheet = Sheet {
            title: if sought {
                format!("\u{201c}{}\u{201d}", self.library.query)
            } else {
                Shelf::Library.title().to_owned()
            },
            at: tabs
                .iter()
                .position(|(name, _)| *name == pile.name())
                .unwrap_or(0),
            tabs,
            setting: if pile == Shelf::Recent || self.pages.list {
                Setting::Books
            } else {
                Setting::Covers
            },
            marks: if sought {
                vec![(CLEAR_SEARCH, Glyph::Close)]
            } else {
                vec![
                    (SEARCH, Glyph::Search),
                    ("stats", Glyph::Chart),
                    ("add-books", Glyph::Plus),
                ]
            },
            arranged: (pile != Shelf::Recent).then(|| {
                (
                    vec![
                        (FILTER, self.library.filter.chip()),
                        (SORT, self.order(pile).chip()),
                    ],
                    self.how_many(count),
                )
            }),
            aside: String::new(),
            place: Place::Library,
            books: page.iter().map(|&index| self.entry(index)).collect(),
            turned,
        };
        self.drawn(context, pile, &sheet)
    }

    /// One page of the articles as a list, or of those put away.
    pub(crate) fn drawn_articles(
        &mut self,
        context: &mut Context,
        pile: Shelf,
        page: &[usize],
        turned: (usize, usize),
    ) -> Option<Screen> {
        let now = clock_now();
        let books = page
            .iter()
            .map(|&index| {
                let document = &self.documents[index];
                let kept = self.kept(&document.id);
                Entry {
                    id: document.id.clone(),
                    title: drawable(&document.title),
                    author: kept.site.as_deref().map(drawable).unwrap_or_default(),
                    state: kept
                        .saved
                        .zip(now)
                        .and_then(|(saved, now)| kobo_sdk::when::spoken(saved, now))
                        .unwrap_or_default(),
                    read: None,
                    finished: !self.is_unread(index),
                }
            })
            .collect();
        let mut tabs = vec![(Shelf::Articles.name(), "Saved")];
        if self.members(Shelf::Archive).is_empty() {
            // Nowhere to go from here, so only how many there are to read.
            tabs.clear();
        } else {
            tabs.push((Shelf::Archive.name(), "Archived"));
        }
        let sheet = Sheet {
            setting: Setting::Articles,
            title: Shelf::Articles.title().to_owned(),
            at: usize::from(pile == Shelf::Archive),
            aside: articles_word(&self.members(pile), |index| self.is_unread(index)),
            tabs,
            marks: if pile == Shelf::Archive {
                vec![(SYNC, Glyph::Refresh)]
            } else {
                vec![
                    (crate::magazine::PAGES, Glyph::Grid),
                    (SYNC, Glyph::Refresh),
                ]
            },
            arranged: None,
            place: Place::Library,
            books,
            turned,
        };
        self.drawn(context, pile, &sheet)
    }

    /// Puts a sheet on the panel, drawing it only when something on it has
    /// changed since it was last drawn.
    fn drawn(&mut self, context: &mut Context, pile: Shelf, sheet: &Sheet) -> Option<Screen> {
        let wanted: Vec<Document> = sheet
            .books
            .iter()
            .filter_map(|entry| {
                self.documents
                    .iter()
                    .find(|document| document.id == entry.id)
                    .cloned()
            })
            .collect();
        for document in &wanted {
            self.on_panel.insert(document.id.clone());
            self.want(context, document);
        }
        // The shelf never asks for Back, not even with a filter or a search
        // on: it has no bar to put one in, and the runtime would draw its own
        // over the one in the picture. The filter's menu and the cross in the
        // search are the way out, and the bar at the foot leads elsewhere.
        let screen = ScreenBuilder::new("books-shelf").places(sheet.place);
        if self.waiting_for_covers() {
            // Not shown: see `Books::show`.
            return Some(screen.build());
        }
        let size = shelf_room(context);
        let own: Vec<bool> = wanted
            .iter()
            .map(|document| self.covers.contains_key(&document.id))
            .collect();
        let colour = context.panel_shows_colour();
        let key = format!("{size:?}{colour}{own:?}{sheet:?}");
        if self
            .pages
            .drawn
            .as_ref()
            .is_none_or(|drawn| drawn.key != key)
        {
            let mut drawing = Drawing::new(size, colour)?;
            let places = self.draw(&mut drawing, sheet, colour);
            self.pages.drawn = Some(Drawn {
                key: key.clone(),
                turning: drawing.turning(),
                picture: Thumb::from_picture(drawing.finish()?),
                places,
            });
        }
        let picture = self.set_down(context, &key)?;
        let screen = screen
            .full_bleed_picture(picture, 500)
            .picture_links(self.links(size, sheet.turned));
        let screen = self.shelf_menu(screen.page_turns(PREVIOUS, NEXT), pile);
        let screen = if self.pages.adding {
            screen.dialog("Add books", "close-add", |s| {
                s.button(crate::CLASSICS, "Get free classics")
                    .button(kobo_sdk::places::SEND_GUIDE, "Send from computer")
                    .secondary("You can also copy books over USB.")
            })
        } else {
            screen
        };
        Some(self.under_held(screen).build())
    }

    /// The drawn page's picture in the runtime, sent when it is not there.
    fn set_down(&mut self, context: &mut Context, key: &str) -> Option<TilePicture> {
        let there = self
            .placed
            .get(&HANDLE.0)
            .filter(|(held, _)| held == key)
            .map(|(_, picture)| *picture);
        if there.is_some() {
            return there;
        }
        let picture = self.pages.drawn.as_ref()?.picture.clone();
        self.place(context, HANDLE.0, key.to_owned(), || picture)
    }

    /// Takes the picture out of the runtime while something as large is on
    /// the panel: one is about all it keeps in colour. The drawn page itself
    /// stays here and is sent back when it is next shown.
    pub(crate) fn put_away_page(&mut self, context: &mut Context) {
        if self.placed.remove(&HANDLE.0).is_some() {
            context.drop_picture(HANDLE);
        }
    }

    fn links(&self, size: Room, turned: (usize, usize)) -> Vec<PictureLink> {
        let Some(drawn) = &self.pages.drawn else {
            return Vec::new();
        };
        let mut links = drawn.turning.clone();
        let places = drawn.places.iter().filter_map(|(part, target)| {
            let action = match target {
                Target::Action(name) => action_id(name),
                Target::Open(id) => {
                    let index = self
                        .documents
                        .iter()
                        .position(|document| document.id == *id)?;
                    action_id(&format!("book-{index}"))
                }
            };
            Some(Drawing::link(size, *part, action))
        });
        links.extend(places);
        let ways = (action_id(PREVIOUS), action_id(NEXT));
        links.extend(Drawing::listed_links(size, turned, ways));
        links.push(PictureLink {
            action: ActionId::PICTURE_HOLD,
            x: 0,
            y: 0,
            width: size.width,
            height: size.height,
        });
        links
    }

    /// The book or article under a finger held on a drawn page.
    pub(crate) fn held_on_drawn(&self, context: &Context, action: ActionId) -> Option<String> {
        let (x, y) = action.picture_hold()?;
        let shown = match self.view {
            View::Home => true,
            // A page of the magazine is looked up by its own places. What was
            // drawn here is then the shelf before it, and a finger held
            // between two articles would bring up a book off that.
            View::Shelf(pile) => !self.shows_magazine(pile) && self.draws_shelf(context, pile),
            _ => false,
        };
        if !shown {
            return None;
        }
        let (x, y) = shelf_room(context).at((x, y));
        self.pages
            .drawn
            .as_ref()?
            .places
            .iter()
            .find_map(|(part, target)| {
                let inside = (part.x..part.x + part.width).contains(&x)
                    && (part.y..part.y + part.height).contains(&y);
                match target {
                    Target::Open(id) if inside => Some(id.clone()),
                    _ => None,
                }
            })
    }

    fn draw(&self, page: &mut Drawing, sheet: &Sheet, colour: bool) -> Vec<(Part, Target)> {
        let mut places = draw_header(page, sheet);
        let down = sheet.down(page);
        page.listed(HEADER, sheet.turned.0, sheet.turned.1);
        match sheet.setting {
            Setting::Books => {
                self.draw_rows(page, down, sheet, colour, &mut places);
                return places;
            }
            Setting::Articles => {
                draw_stories(page, down, &sheet.books, &mut places);
                return places;
            }
            Setting::Covers => {}
        }
        let (columns, rows) = shelved(page.across(), down);
        let top = HEADER + ARRANGED;
        let each = (page.across() - 2 * EDGE + BETWEEN) / columns;
        let deep = (down - top) / rows;
        // The shape of a book, as large as its place allows.
        let tall = (deep - UNDER - 24).min((each - BETWEEN) * 3 / 2);
        let wide = tall * 2 / 3;
        for (nth, entry) in (0..).zip(&sheet.books) {
            // The outer ones stand on the margins, under the title.
            let left = EDGE + nth % columns * (page.across() - 2 * EDGE - wide) / (columns - 1);
            let foot = top + nth / columns * deep + tall;
            let cover = Part::new(left, foot - tall, wide, tall);
            self.cover_on(page, cover, entry, colour);
            under(page, (left, foot), wide, entry, colour);
            let part = Part::new(left - BETWEEN / 2, foot - tall, wide + BETWEEN, deep);
            places.push((part, Target::Open(entry.id.clone())));
        }
        places
    }

    /// A cover with the edge of the paper it is on, which a white one needs.
    fn cover_on(&self, page: &mut Drawing, part: Part, entry: &Entry, colour: bool) {
        page.jacket(
            part,
            self.jacket(entry, colour),
            &entry.title,
            &entry.author,
        );
        page.frame(part, 2, [170; 3]);
    }

    /// What was open lately, a line to each: this is looked through for a
    /// name and how far in, not for a cover.
    fn draw_rows(
        &self,
        page: &mut Drawing,
        down: i32,
        sheet: &Sheet,
        colour: bool,
        places: &mut Vec<(Part, Target)>,
    ) {
        let offset = if sheet.arranged.is_some() {
            ARRANGED
        } else {
            0
        };
        let deep = (down - HEADER - offset) / listed(Setting::Books, down - offset);
        let (across, right) = (page.across(), page.across() - EDGE);
        for (nth, entry) in (0..).zip(&sheet.books) {
            let top = HEADER + offset + nth * deep;
            if nth > 0 {
                page.rule((EDGE, top), across - 2 * EDGE);
            }
            let tall = (deep - 40).min(210);
            let cover = Part::new(EDGE, top + (deep - tall) / 2, tall * 2 / 3, tall);
            self.cover_on(page, cover, entry, colour);
            let x = cover.x + cover.width + 32;
            let said = said(entry);
            let title_size = if tall >= 184 { 36 } else { 31 };
            let y = page.lines(
                (x, cover.y - 5),
                &entry.title,
                Letters::Title,
                title_size,
                (right - x - 36, title_size + 6),
                2,
                BLACK,
            );
            let author = page.shortened(&entry.author, Letters::Plain, 28, right - x - 36);
            page.words((x, y + 3), &author, Letters::Plain, 28, QUIET);
            let base = cover.y + tall - 37;
            let left = page.words_to((right - 38, base), &said, Letters::Plain, 28, QUIET);
            if let Some(read) = entry.read.filter(|r| *r > 0) {
                page.bar(
                    Part::new(x, base + 16, left - x - 30, 6),
                    read,
                    inks(colour),
                );
            }
            page.words(
                (right - 20, top + deep / 2 - 34),
                "›",
                Letters::Plain,
                42,
                BLACK,
            );
            places.push((
                Part::new(0, top, across, deep),
                Target::Open(entry.id.clone()),
            ));
        }
    }

    fn jacket(&self, entry: &Entry, colour: bool) -> Jacket<'_> {
        if let Some(cover) = self.covers.get(&entry.id) {
            return Jacket::Own(Art {
                width: cover.width,
                height: cover.height,
                grey: &cover.grey,
                colour: cover.colour.as_deref(),
            });
        }
        Jacket::Lettered(cover_ground(&entry.id, colour))
    }

    /// Leaves Home the book to go back to and the article to read next, with
    /// their covers, when either is not what was left last.
    pub(crate) fn leave_for_home(&mut self, context: &mut Context) {
        // Not from half of what Books knows: a book would vanish from Home
        // for as long as the card takes to be listed.
        if self.starting || !self.arrivals.listed || !self.arrivals.recent_read {
            return;
        }
        let story = self
            .members(Shelf::Articles)
            .into_iter()
            .find(|&index| self.is_unread(index));
        let things: Vec<usize> = self.leading().into_iter().chain(story).collect();
        let left: Vec<OnHome> = things
            .iter()
            .map(|&index| {
                let entry = self.entry(index);
                OnHome {
                    state: if articles::is_article(&entry.id) {
                        "Unread".to_owned()
                    } else {
                        entry.state
                    },
                    id: entry.id,
                    title: entry.title,
                    author: entry.author,
                    read: entry.read,
                    opened: 0,
                }
            })
            .collect();
        if self.pages.left.as_ref() != Some(&left) {
            context
                .store()
                .save(on_home::WORDS, OnHome::encode_all(&left));
        }
        for (nth, thing) in left.iter().enumerate().take(on_home::MOST) {
            if self.pages.left_covers[nth].as_ref() == Some(&thing.id) {
                continue;
            }
            // It may be on no page that is up, so nothing else has asked for
            // it. Another call follows once it is here.
            let Some(cover) = self.covers.get(&thing.id) else {
                let document = self.documents[things[nth]].clone();
                self.want(context, &document);
                continue;
            };
            if let Some(kept) = on_home::encode_cover(
                &thing.id,
                (cover.width, cover.height),
                &cover.grey,
                cover.colour.as_deref(),
            ) {
                context.store().save(on_home::cover_key(nth), kept);
            }
            self.pages.left_covers[nth] = Some(thing.id.clone());
        }
        self.pages.left = Some(left);
    }

    /// Whether `id` is one of the things Home shows, whose cover is worth
    /// reading wherever it is.
    pub(crate) fn is_left_at_home(&self, id: &str) -> bool {
        self.pages.left.iter().flatten().any(|thing| thing.id == id)
    }

    /// Home was tapped on the `nth` thing Books left there. Books may have
    /// been started by the tap, and then only its store knows what that was.
    pub(crate) fn open_from_home(&mut self, context: &mut Context, nth: usize) {
        self.pages.asked = Some(nth);
        context.store().load(on_home::WORDS);
    }

    /// What Home was shown, read back, and the thing asked for in it.
    pub(crate) fn left_loaded(&mut self, result: &StoreResult) -> Option<String> {
        let nth = self.pages.asked.take()?;
        let StoreResult::Loaded {
            value: Some(kept), ..
        } = result
        else {
            return None;
        };
        OnHome::decode_all(kept)
            .get(nth)
            .map(|thing| thing.id.clone())
    }

    /// A tap on the bar of Cobalt's places. Two of them are here.
    pub(crate) fn place_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(place) = Place::tapped(action) else {
            return false;
        };
        match place {
            Place::Library => self.go_home(context),
            Place::Articles => {
                self.on_action(context, action_id(Shelf::Articles.name()));
            }
            Place::Apps | Place::Store | Place::Home | Place::Browse | Place::Settings => {
                place.open(context);
            }
        }
        true
    }

    pub(crate) fn go_home(&mut self, context: &mut Context) {
        self.page = 0;
        self.library.query.clear();
        self.library.menu = None;
        self.library.filter = Filter::All;
        self.held = crate::held::State::default();
        self.view = View::Home;
        self.show(context);
    }
}

/// The articles as a list: the site small over the headline, and when it was
/// saved across from it. One that was read is set lighter, which is all that
/// has to be told of it.
fn draw_stories(
    page: &mut Drawing,
    down: i32,
    stories: &[Entry],
    places: &mut Vec<(Part, Target)>,
) {
    let deep = (down - HEADER) / listed(Setting::Articles, down);
    let (across, right) = (page.across(), page.across() - EDGE);
    for (nth, story) in (0..).zip(stories) {
        let top = HEADER + nth * deep;
        if nth > 0 {
            page.rule((EDGE, top), across - 2 * EDGE);
        }
        let ink = if story.finished { QUIET } else { BLACK };
        let room = right - EDGE;
        let lines = page.count(&story.title, Letters::Title, 34, room).min(2);
        // One whose site and day are not known is its name alone.
        let over = if story.author.is_empty() && story.state.is_empty() {
            0
        } else {
            38
        };
        let y = top + (deep - over - 4 - 44 * lines) / 2 - 4;
        let left = page.words_to((right, y), &story.state, Letters::Plain, 27, QUIET);
        let site = page.shortened(&story.author, Letters::Plain, 27, left - 32 - EDGE);
        page.words((EDGE, y), &site, Letters::Plain, 27, QUIET);
        page.lines(
            (EDGE, y + over),
            &story.title,
            Letters::Title,
            34,
            (room, 44),
            2,
            ink,
        );
        places.push((
            Part::new(0, top, across, deep),
            Target::Open(story.id.clone()),
        ));
    }
}

/// The blue of a bar on a reader that has it, and nothing else on a page of
/// covers: they are the colour there.
fn inks(colour: bool) -> Inks {
    Inks {
        bar: if colour {
            Accent::Cobalt.shades().strong
        } else {
            [34; 3]
        },
        rest: [204; 3],
        ..Inks::on(WHITE)
    }
}

/// How far in a book is, as short as it can be said.
fn said(entry: &Entry) -> String {
    match entry.read {
        Some(read) if read >= 10 => format!("{}% read", read / 10),
        _ => entry.state.clone(),
    }
}

/// Keep progress close to the last line, even for a short title.
fn under(page: &mut Drawing, (x, y): (i32, i32), width: i32, entry: &Entry, colour: bool) {
    let status = page.lines(
        (x, y + TITLE_GAP),
        &entry.title,
        Letters::Plain,
        29,
        (width, TITLE_STEP),
        2,
        BLACK,
    ) + 3;
    if let Some(read) = entry.read.filter(|r| *r >= 10) {
        let left = page.words_to(
            (x + width, status),
            &format!("{}%", read / 10),
            Letters::Plain,
            25,
            QUIET,
        );
        page.bar(
            Part::new(x, status + 14, left - x - 14, 5),
            read,
            inks(colour),
        );
    } else {
        let dx = if entry.finished {
            page.tick(Part::new(x, status + 5, 21, 21), 3, QUIET);
            28
        } else {
            0
        };
        let words = page.shortened(&said(entry), Letters::Plain, 25, width - dx);
        page.words((x + dx, status), &words, Letters::Plain, 25, QUIET);
    }
}

/// The name of the page, the shelves it goes between and what arranges the
/// one that is up.
fn draw_header(page: &mut Drawing, sheet: &Sheet) -> Vec<(Part, Target)> {
    let line = Drawing::UNDER_TITLE;
    let mut places: Vec<(Part, Target)> = page
        .headed(&sheet.title, &sheet.marks, &sheet.tabs, sheet.at)
        .into_iter()
        .map(|(part, action)| (part, Target::Action(action)))
        .collect();

    if sheet.tabs.is_empty() {
        page.words((EDGE, line - 54), &sheet.aside, Letters::Plain, 29, QUIET);
    } else {
        let right = page.across() - EDGE;
        page.words_to((right, line - 52), &sheet.aside, Letters::Plain, 28, QUIET);
    }

    if let Some((controls, count)) = &sheet.arranged {
        let y = HEADER - 4;
        let mut x = EDGE;
        for (action, label) in controls {
            let width = page.width(label, Letters::Plain, 28);
            page.words((x, y), label, Letters::Plain, 28, BLACK);
            page.fold((x + width + 14, y + 13), 16, BLACK);
            places.push((
                Part::new(x - 22, y - 16, width + 72, 68),
                Target::Action(action),
            ));
            x += width + 74;
        }
        let right = page.across() - EDGE;
        page.words_to((right - 84, y), count, Letters::Plain, 28, QUIET);
        if matches!(sheet.setting, Setting::Books) {
            page.glyph((right - 42, y - 5), Glyph::App, 42, BLACK);
        } else {
            for i in 0..3 {
                page.fill(Part::new(right - 42, y + 3 + i * 12, 6, 5), BLACK);
                page.fill(Part::new(right - 31, y + 3 + i * 12, 31, 4), BLACK);
            }
        }
        places.push((
            Part::new(right - 66, y - 15, 90, 67),
            Target::Action("toggle-layout"),
        ));
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_titles_wrap_above_progress_and_stop_at_the_cell_edge() {
        kobo_text::install(kobo_sdk::CLARA_BW_METRICS).expect("reader fonts");
        let caption = |title: &str| {
            let mut page = Drawing::new((1072, 160), false).expect("caption");
            let mut entry = Books::seeded().entry(0);
            entry.title = title.to_owned();
            entry.read = Some(400);
            under(&mut page, (0, 0), 200, &entry, false);
            Thumb::from_picture(page.finish().expect("drawn caption")).grey
        };
        let short = caption("Dracula");
        let long = caption("A Christmas Carol in Prose, Being a Ghost Story of Christmas");
        let ink = |pixels: &[u8], start: usize, end: usize| {
            pixels[start * 1072..end * 1072].iter().any(|&v| v < 128)
        };
        for pixels in [&short, &long] {
            assert!(ink(pixels, 12, 45), "title under the cover");
            assert!(!ink(pixels, UNDER as usize, 160), "clear of the next row");
            assert!(pixels
                .chunks_exact(1072)
                .all(|row| row[200..].iter().all(|&v| v == 255)));
        }
        assert!(ink(&long, 46, 79), "second title line");
        assert!(ink(&long, 83, 116), "reading progress after two lines");
        assert!(
            !ink(&short, 83, 116),
            "progress follows a short title immediately"
        );
    }
}
