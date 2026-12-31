//! The pages Books opens on: the book being read with what is waiting beside
//! it, the library, and what was open lately, each drawn as one picture.
//!
//! They are drawn for the same reason the Articles magazine is: covers on
//! grounds of their own, names set by the space they have, and a number
//! large enough to read across a room are not things a laid out screen has.
//! Reading is also there as a list, which holds more of everything.
//!
//! A drawn page is set by the panel and not by the text size, so an owner
//! who reads at a large size, or holds the reader sideways, gets the laid
//! out shelves instead. So does anybody Books has to tell that something
//! went wrong: those screens carry the words and the way to put it right.

use crate::{
    action_id, articles, books_word, covers, drawable, held, printed, ActionId, Books, Context,
    Document, Filter, Glyph, Screen, ScreenBuilder, Shelf, Thumb, View, CLEAR_SEARCH, FILTER, NEXT,
    PREVIOUS, SEARCH, SORT,
};
use kobo_sdk::{
    grounds, Art, BookCell, Drawing, Ground, Inks, Jacket, Letters, Part, PictureHandle,
    PictureLink, Room, Stand, StoreResult, TilePicture,
};

/// Store key for how Reading was last shown.
pub const KEY: &str = "reading-view";
/// Store key for how the article Reading leads with begins, so the page is
/// whole when Books opens rather than after a file has been read.
pub const OPENING: &str = "reading-opening-v1";
/// The bar control that turns Reading into a list, and the one back.
pub const LIST: &str = "reading-list";
pub const PAGE: &str = "reading-page";
/// Reading's own place in the bar.
const HOME: &str = "reading-home";
const HANDLE: PictureHandle = PictureHandle(91);
/// How much of an article's beginning is kept, which is more than is shown.
const MOST_OPENING: usize = 400;
/// Books on one page of a shelf.
/// Books on the first page of Recent, and on those after it.
const FIRST_RECENT: usize = 5;

/// The least a cover and its name take across a page and down it.
const CELL: (i32, i32) = (480, 275);
/// The least a book takes of Recent, on its first page after the first few
/// and on those after that.
const RECENT_ROW: i32 = 176;
const LATER_ROW: i32 = 215;
/// How deep the title over a shelf is.
const HEADER: i32 = 150;
/// The most of a page the book it leads with has.
const LEAD: i32 = 680;
/// Where a line ends on the right.
const RIGHT: i32 = 48;

fn whole(count: i32) -> usize {
    usize::try_from(count).unwrap_or(1)
}

/// How many books go across a shelf and down it.
fn shelved(room: Room) -> (i32, i32) {
    (
        Room::fit(room.across, CELL.0, 2),
        Room::fit(room.down() - HEADER, CELL.1, 4),
    )
}

/// How deep the book a page leads with is, and how many rows and columns of
/// others go under it, beside the articles where there are `stories`.
fn under_lead(across: i32, down: i32, stories: bool) -> (i32, i32, i32) {
    let top = (down * 600 / 1306).min(LEAD);
    let rows = Room::fit(down - top, 330, 2);
    let columns = if stories {
        Room::fit(across - CELL.0, CELL.0, 1)
    } else {
        Room::fit(across, CELL.0, 2)
    };
    (top, rows, columns)
}

const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];
const QUIET: [u8; 3] = [85; 3];

#[derive(Debug, Default)]
pub struct State {
    /// Whether Reading is shown as a list.
    list: bool,
    /// Whether the owner chose since Books opened, before the kept choice
    /// was read.
    chosen: bool,
    drawn: Option<Drawn>,
    opening: Option<Opening>,
    /// The article being read for how it begins.
    reading: Option<String>,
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

/// How an article begins, and which edition of it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Opening {
    id: String,
    bytes: u32,
    words: String,
}

#[derive(Clone, Debug)]
struct Entry {
    id: String,
    title: String,
    author: String,
    state: String,
    /// The same for the right edge of a list, where "Page" goes unsaid.
    short: String,
    /// How far in, of a thousand, in a book that is not finished.
    read: Option<u16>,
    finished: bool,
}

#[derive(Clone, Debug)]
struct Headline {
    id: String,
    site: String,
    title: String,
}

/// Everything a page is drawn from but the covers.
#[derive(Debug)]
enum Sheet {
    Reading {
        lead: Entry,
        others: Vec<Entry>,
        stories: Vec<Headline>,
        opening: String,
    },
    List {
        going: Vec<Entry>,
        others: Vec<Entry>,
        books: String,
        stories: Vec<Headline>,
        unread: String,
    },
    Shelf {
        title: String,
        count: String,
        controls: Vec<(&'static str, &'static str)>,
        search: bool,
        current: Option<String>,
        books: Vec<Entry>,
    },
    Recent {
        first: bool,
        books: Vec<Entry>,
    },
}

impl Sheet {
    fn entries(&self) -> Vec<&Entry> {
        match self {
            Self::Reading { lead, others, .. } => {
                std::iter::once(lead).chain(others.iter()).collect()
            }
            Self::List { going, others, .. } => going.iter().chain(others).collect(),
            Self::Shelf { books, .. } | Self::Recent { books, .. } => books.iter().collect(),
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

    /// Whether this shelf has a drawn page. Articles has the magazine.
    pub(crate) fn draws_shelf(&self, context: &Context, pile: Shelf) -> bool {
        !pile.lists_articles() && self.may_draw(context)
    }

    /// The shelf's books, a drawn page at a time.
    pub(crate) fn drawn_pages(room: Room, pile: Shelf, count: usize) -> Vec<Vec<usize>> {
        let down = room.down();
        let (columns, rows) = shelved(room);
        let mut pages = Vec::new();
        let mut from = 0;
        while from < count {
            let most = match (pile, pages.len()) {
                (Shelf::Recent, 0) => FIRST_RECENT + whole((down - 1306).max(0) / RECENT_ROW),
                (Shelf::Recent, _) => whole(Room::fit(down, LATER_ROW, 6)),
                _ => whole(columns * rows),
            };
            let until = (from + most).min(count);
            pages.push((from..until).collect());
            from = until;
        }
        pages
    }

    fn entry(&self, index: usize) -> Entry {
        let document = &self.documents[index];
        let place = self
            .recent
            .iter()
            .find(|recent| recent.id == document.id && recent.opened());
        let mut read = None;
        let mut finished = false;
        let mut short = None;
        let state = if !document.on_card {
            "Not downloaded".to_owned()
        } else if document.belongs_here() && !document.opens_here(self.largest()) {
            "Too large to open here".to_owned()
        } else {
            match place {
                None => "Not opened".to_owned(),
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
                    short = Some(format!("{} of {}", place.page, place.pages));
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
            short: short.unwrap_or_else(|| state.clone()),
            state,
            read,
            finished,
        }
    }

    /// The unread articles, newest first.
    fn headlines(&self, most: usize) -> Vec<Headline> {
        self.members(Shelf::Articles)
            .into_iter()
            .filter(|&index| self.is_unread(index))
            .take(most)
            .map(|index| {
                let document = &self.documents[index];
                Headline {
                    id: document.id.clone(),
                    site: self
                        .kept(&document.id)
                        .site
                        .as_deref()
                        .map(drawable)
                        .unwrap_or_default(),
                    title: document.title.clone(),
                }
            })
            .collect()
    }

    /// The book Reading leads with: the one opened last, or the first there
    /// is. An article read since is under Recent, and does not take the
    /// place of the book somebody is in the middle of.
    fn leading(&self) -> Option<usize> {
        self.recent
            .iter()
            .filter(|recent| recent.opened() && !articles::is_article(&recent.id))
            .find_map(|recent| {
                self.documents.iter().position(|document| {
                    document.id == recent.id && document.opens_here(self.largest())
                })
            })
            .or_else(|| self.members(Shelf::Library).first().copied())
    }

    /// The places along the foot of every drawn page.
    fn places(&self) -> Vec<(&'static str, &'static str, Glyph)> {
        let mut places = vec![(HOME, "Reading", Glyph::Book)];
        for (shelf, glyph) in [
            (Shelf::Library, Glyph::Books),
            (Shelf::Articles, Glyph::News),
            (Shelf::Recent, Glyph::Clock),
            (Shelf::KoboReader, Glyph::Reader),
        ] {
            let kept = shelf == Shelf::Articles
                && (self.articles.computer.is_some() || !self.members(Shelf::Archive).is_empty());
            if kept || !self.members(shelf).is_empty() {
                places.push((shelf.name(), shelf.title(), glyph));
            }
        }
        if places.len() < 5 {
            places.push(("shelf-audio", "Audio", Glyph::Headphones));
        }
        places
    }

    /// What the bar of every one of these pages carries beside its own.
    fn elsewhere(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = if self.printed.count() > 0 {
            screen.top_bar_glyph(printed::PILE, printed::TITLE, Glyph::Note)
        } else {
            screen
        };
        if self
            .places()
            .iter()
            .any(|(name, ..)| *name == "shelf-audio")
        {
            screen
        } else {
            screen.top_bar_glyph("shelf-audio", "Audiobooks", Glyph::Headphones)
        }
    }

    /// Reading, as a page or as a list.
    pub(crate) fn drawn_home(&mut self, context: &mut Context) -> Option<Screen> {
        if !self.may_draw(context) {
            return None;
        }
        let lead = self.leading()?;
        let screen = self.elsewhere(ScreenBuilder::new("books").top_bar("Books"));
        let screen = screen.top_bar_glyph("stats", "Reading stats", Glyph::Chart);
        let screen = if self.pages.list {
            screen.top_bar_glyph(PAGE, "Magazine view", Glyph::Grid)
        } else {
            screen.top_bar_action(LIST, "List view")
        };
        let mut others: Vec<usize> = self
            .members(Shelf::Library)
            .into_iter()
            .filter(|&index| index != lead)
            .collect();
        // This page is for what to read next, so a finished book gives its
        // place to one that is not.
        others.sort_by_key(|&index| self.entry(index).finished);
        let sheet = if self.pages.list {
            self.list_sheet(context, lead, &others)
        } else {
            let room = context.page_room(true, true);
            let down = room.down();
            let stories = self.headlines(whole(Room::fit(down, 200, 6)));
            let (_, rows, columns) = under_lead(room.across, down, !stories.is_empty());
            let most = whole(rows * columns);
            Sheet::Reading {
                lead: self.entry(lead),
                others: others
                    .into_iter()
                    .take(most)
                    .map(|index| self.entry(index))
                    .collect(),
                opening: stories
                    .first()
                    .and_then(|story| self.known_opening(&story.id))
                    .unwrap_or_default(),
                stories,
            }
        };
        self.drawn(context, screen, HOME, &sheet, self.pages.list)
    }

    fn list_sheet(&self, context: &Context, lead: usize, others: &[usize]) -> Sheet {
        let height = context.page_room(true, true).down();
        let unread = self
            .members(Shelf::Articles)
            .into_iter()
            .filter(|&index| self.is_unread(index))
            .count();
        let stories = self.headlines(whole(((height - 700) / 250).max(3)));
        // The last row's own gap may go under the bar at the foot.
        let mut left = height + 6 - LINE_SECTION;
        if !stories.is_empty() {
            left -= LINE_SECTION + LINE_STORY * i32::try_from(stories.len()).unwrap_or(0);
        }
        let going: Vec<Entry> = std::iter::once(lead)
            .chain(others.iter().copied())
            .map(|index| self.entry(index))
            .filter(|entry| entry.read.is_some())
            .take(if left > LINE_SECTION + LINE_BOOK * 4 {
                3
            } else {
                2
            })
            .collect();
        if !going.is_empty() {
            left -= LINE_SECTION + LINE_BOOK * i32::try_from(going.len()).unwrap_or(0);
        }
        let rows = usize::try_from(left / LINE_BOOK).unwrap_or(0);
        let others = std::iter::once(lead)
            .chain(others.iter().copied())
            .filter(|&index| {
                !going
                    .iter()
                    .any(|entry| entry.id == self.documents[index].id)
            })
            .take(rows)
            .map(|index| self.entry(index))
            .collect();
        Sheet::List {
            going,
            others,
            books: self.how_many(self.members(Shelf::Library).len()),
            stories,
            unread: format!("{unread} unread"),
        }
    }

    /// How many books, saying so when the listing stopped before the last.
    fn how_many(&self, count: usize) -> String {
        if self.truncated {
            format!("{}+ books", crate::grouped(count))
        } else {
            books_word(count)
        }
    }

    /// One page of the Library, Kobo reader or Recent.
    pub(crate) fn drawn_shelf(
        &mut self,
        context: &mut Context,
        pile: Shelf,
        page: &[usize],
        count: usize,
    ) -> Option<Screen> {
        let books = page.iter().map(|&index| self.entry(index)).collect();
        let screen = ScreenBuilder::new("books-shelf").owns_back(true);
        if pile == Shelf::Recent {
            let screen = self.elsewhere(screen.top_bar(pile.title()));
            let sheet = Sheet::Recent {
                first: self.page == 0,
                books,
            };
            return self.drawn(context, screen, pile.name(), &sheet, false);
        }
        let sought = !self.library.query.is_empty();
        let title = if sought {
            format!("Search: {}", self.library.query)
        } else {
            pile.title().to_owned()
        };
        let screen = screen.top_bar(title.clone());
        let screen = if sought {
            screen.top_bar_action(CLEAR_SEARCH, "Clear")
        } else {
            self.elsewhere(screen.top_bar_glyph(SEARCH, "Search", Glyph::Search))
        };
        let sheet = Sheet::Shelf {
            title,
            count: self.how_many(count),
            controls: if sought {
                vec![(CLEAR_SEARCH, "Clear")]
            } else {
                vec![
                    (SORT, self.order(pile).chip()),
                    (FILTER, self.library.filter.chip()),
                ]
            },
            search: !sought,
            current: self
                .leading()
                .map(|index| self.documents[index].id.clone())
                .filter(|_| pile == Shelf::Library && self.library.filter == Filter::All),
            books,
        };
        self.drawn(context, screen, pile.name(), &sheet, false)
    }

    /// Puts a sheet on the panel, drawing it only when something on it has
    /// changed since it was last drawn.
    fn drawn(
        &mut self,
        context: &mut Context,
        screen: ScreenBuilder,
        place: &str,
        sheet: &Sheet,
        bar_stays: bool,
    ) -> Option<Screen> {
        let wanted: Vec<Document> = sheet
            .entries()
            .into_iter()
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
        let places = self.places();
        let at = places.iter().position(|(name, ..)| *name == place);
        let screen = screen.nav_bar_marked(at, places);
        if self.waiting_for_covers() {
            // Not shown: see `Books::show`.
            return Some(screen.build());
        }
        let size = context.page_room(bar_stays, true);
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
            .picture_links(self.links(size));
        let screen = match (sheet, self.view) {
            (Sheet::Shelf { .. } | Sheet::Recent { .. }, View::Shelf(pile)) => {
                self.shelf_menu(screen.page_turns(PREVIOUS, NEXT), pile)
            }
            _ => screen,
        };
        let screen = self.under_held(screen).build();
        Some(if bar_stays {
            screen
        } else {
            screen.with_reading(true).with_auto_hidden_top_bar(true)
        })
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

    fn links(&self, size: Room) -> Vec<PictureLink> {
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
            View::Shelf(pile) => self.draws_shelf(context, pile),
            _ => false,
        };
        if !shown {
            return None;
        }
        let (x, y) = context.page_room(false, true).at((x, y));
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
        match sheet {
            Sheet::Reading {
                lead,
                others,
                stories,
                opening,
            } => self.draw_reading(page, lead, others, stories, opening, colour),
            Sheet::List {
                going,
                others,
                books,
                stories,
                unread,
            } => {
                let mut list = List {
                    books: self,
                    page,
                    colour,
                    y: 2,
                    places: Vec::new(),
                };
                if !going.is_empty() {
                    list.section("Reading", "", None);
                    going.iter().for_each(|entry| list.book(entry));
                }
                if !others.is_empty() {
                    list.section("Library", books, Some(Shelf::Library.name()));
                    others.iter().for_each(|entry| list.book(entry));
                }
                if !stories.is_empty() {
                    list.section("Articles", unread, Some(Shelf::Articles.name()));
                    stories.iter().for_each(|story| list.story(story));
                }
                list.places
            }
            Sheet::Shelf {
                title,
                count,
                controls,
                search,
                current,
                books,
            } => {
                let mut places = draw_header(page, title, count, controls, *search);
                let top = HEADER;
                let columns = Room::fit(page.across(), CELL.0, 2);
                let rows = Room::fit(page.height() - top, CELL.1, 4);
                let (half, each) = (page.across() / columns, (page.height() - top) / rows);
                let cells: Vec<_> = (0..)
                    .zip(books)
                    .map(|(nth, entry)| {
                        let part =
                            Part::new(nth % columns * half, top + nth / columns * each, half, each);
                        let ground = if current.as_ref() == Some(&entry.id) {
                            Ground::Dark
                        } else if entry.read.is_some() {
                            Ground::Tint
                        } else {
                            Ground::Paper
                        };
                        (part, ground, entry)
                    })
                    .collect();
                for ((part, _, entry), ground) in cells.iter().zip(self.grounds(&cells, colour)) {
                    page.book(*part, ground, 32, 30, self.cell(entry, colour));
                    places.push((*part, Target::Open(entry.id.clone())));
                }
                places
            }
            Sheet::Recent { first, books } => self.draw_recent(page, *first, books, colour),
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
        Jacket::Lettered(if colour {
            covers::paper(&entry.id)
        } else {
            [[68; 3], [204; 3], [238; 3], [34; 3]][action_id(&entry.id).0 as usize % 4]
        })
    }

    /// What is behind each book of a page. In colour it is near the book's
    /// own cover's, so a book is known from across the room, unless what is
    /// beside it already has that.
    fn grounds(&self, cells: &[(Part, Ground, &Entry)], colour: bool) -> Vec<[u8; 3]> {
        let stands: Vec<Stand> = cells
            .iter()
            .map(|(part, ground, entry)| Stand {
                part: *part,
                ground: *ground,
                own: covers::accent(&entry.id, self.covers.get(&entry.id)),
                seed: action_id(&entry.id).0,
            })
            .collect();
        grounds(colour, &stands)
    }

    fn cell<'a>(&'a self, entry: &'a Entry, colour: bool) -> BookCell<'a> {
        BookCell {
            jacket: self.jacket(entry, colour),
            title: &entry.title,
            author: &entry.author,
            state: &entry.state,
            read: entry.read,
        }
    }

    fn draw_reading(
        &self,
        page: &mut Drawing,
        lead: &Entry,
        others: &[Entry],
        stories: &[Headline],
        opening: &str,
        colour: bool,
    ) -> Vec<(Part, Target)> {
        let height = page.height();
        let mut places = Vec::new();
        let alone = others.is_empty() && stories.is_empty();
        let (top, rows, columns) = under_lead(page.across(), height, !stories.is_empty());
        let top = if alone { height * 900 / 1306 } else { top };
        let column = if stories.is_empty() {
            page.across() / columns
        } else if columns == 1 {
            560
        } else {
            CELL.0
        };
        let each = (height - top) / rows;
        let mut cells = vec![(Part::new(0, 0, page.across(), top), Ground::Dark, lead)];
        cells.extend((0..).zip(others).map(|(nth, entry)| {
            let (across, down) = (nth % columns, nth / columns);
            let part = Part::new(across * column, top + down * each, column, each);
            let ground = if entry.read.is_some() {
                Ground::Tint
            } else if (stories.is_empty() || columns > 1) && (across + down) % 2 == 1 {
                Ground::Paper
            } else {
                Ground::Pale
            };
            (part, ground, entry)
        }));
        for (nth, ((part, _, entry), ground)) in
            cells.iter().zip(self.grounds(&cells, colour)).enumerate()
        {
            let cell = self.cell(entry, colour);
            if nth == 0 {
                page.lead(top, ground, 60, cell);
            } else {
                page.book(*part, ground, 36, 32, cell);
            }
            places.push((*part, Target::Open(entry.id.clone())));
        }
        if stories.is_empty() {
            return places;
        }
        let x = if others.is_empty() {
            48
        } else {
            column * columns.min(i32::try_from(others.len()).unwrap_or(1)) + 44
        };
        let width = page.across() - x - RIGHT;
        draw_stories(page, (x, top + 34), width, stories, opening, &mut places);
        places
    }

    /// The later a book was open, the more of the page it has.
    fn draw_recent(
        &self,
        page: &mut Drawing,
        first: bool,
        books: &[Entry],
        colour: bool,
    ) -> Vec<(Part, Target)> {
        // The ground, the height, and the sizes of the name and the number.
        const BANDS: [(Ground, i32, i32, i32); FIRST_RECENT] = [
            (Ground::Dark, 410, 45, 150),
            (Ground::Tint, 300, 42, 112),
            (Ground::Paper, 232, 36, 86),
            (Ground::Pale, 188, 30, 68),
            (Ground::Paper, 176, 30, 68),
        ];
        let height = page.height();
        let across = page.across();
        let right = across - RIGHT;
        // What the bands of a full first page come to, spread over the page.
        let full = 1306 + (height - 1306).max(0) / RECENT_ROW * RECENT_ROW;
        let mut places = Vec::new();
        let mut y = 0;
        let mut sizes = Vec::new();
        let mut cells = Vec::new();
        for (nth, entry) in books.iter().enumerate() {
            let (ground, tall, size, number) = if first {
                let (ground, tall, size, number) = BANDS[nth.min(FIRST_RECENT - 1)];
                let ground = if nth >= FIRST_RECENT && nth % 2 == 1 {
                    Ground::Pale
                } else {
                    ground
                };
                (ground, tall * height / full, size, number)
            } else {
                let ground = if nth % 2 == 0 {
                    Ground::Pale
                } else {
                    Ground::Paper
                };
                let each = height / Room::fit(height, LATER_ROW, 6);
                (ground, each, 34, 78)
            };
            let part = Part::new(0, y, across, tall);
            y += tall;
            sizes.push((size, number));
            cells.push((part, ground, entry));
        }
        let shades = self.grounds(&cells, colour);
        for (((part, _, entry), (size, number)), ground) in cells.iter().zip(sizes).zip(shades) {
            let tall = part.height;
            page.block(*part, ground);
            let inks = Inks::on(ground);
            let pad = (tall / 10).max(20);
            let cover = Part::new(48, part.y + pad, (tall - 2 * pad) * 2 / 3, tall - 2 * pad);
            page.jacket(
                cover,
                self.jacket(entry, colour),
                &entry.title,
                &entry.author,
            );
            let percent = match entry.read {
                Some(0) | None if !entry.finished => String::new(),
                read => format!("{}%", read.map_or(100, |read| read / 10)),
            };
            let taken = page.width(&percent, Letters::Title, number);
            // Centred on the band by the whole height of its line, which is
            // where a number with nothing below its baseline looks centred.
            page.words(
                (right - taken, part.y + tall / 2 - number * 1485 / 2000),
                &percent,
                Letters::Title,
                number,
                inks.title,
            );
            let x = cover.x + cover.width + 36;
            let room = right - taken - 40 - x;
            let most = if tall > 350 {
                4
            } else if tall > 250 {
                2
            } else {
                1
            };
            let size = page.unbroken(&entry.title, Letters::Title, size, room);
            let below = page.lines(
                (x, cover.y - 8),
                &entry.title,
                Letters::Title,
                size,
                (room, size * 122 / 100),
                most,
                inks.title,
            );
            let author = page.shortened(&entry.author, Letters::Plain, 27, room);
            page.words((x, below + 4), &author, Letters::Plain, 27, inks.quiet);
            page.words(
                (x, cover.y + cover.height - 34),
                &entry.state,
                Letters::Plain,
                27,
                inks.title,
            );
            places.push((*part, Target::Open(entry.id.clone())));
        }
        places
    }

    /// How the article Reading leads with begins, if that is known of this
    /// edition of it.
    fn known_opening(&self, id: &str) -> Option<String> {
        let opening = self.pages.opening.as_ref().filter(|known| known.id == id)?;
        self.documents
            .iter()
            .any(|document| document.id == id && document.bytes == opening.bytes)
            .then(|| opening.words.clone())
    }

    /// Asks for the first unread article when Reading does not know how it
    /// begins. After everything the shelves want, because the page is whole
    /// without it.
    pub(crate) fn read_opening(&mut self, context: &mut Context) -> bool {
        if self.view != View::Home
            || self.pages.list
            || self.pages.reading.is_some()
            || !self.may_draw(context)
        {
            return false;
        }
        let Some(first) = self.headlines(1).pop() else {
            return false;
        };
        if self.known_opening(&first.id).is_some() {
            return false;
        }
        let whole = self
            .documents
            .iter()
            .any(|document| document.id == first.id && !document.in_ranges());
        if !whole {
            return false;
        }
        self.pages.reading = Some(first.id.clone());
        context.device().read_library(first.id);
        true
    }

    /// The article asked for has arrived, or `None` when it cannot be read,
    /// which is remembered so it is not asked for again.
    pub(crate) fn opening_read(&mut self, context: &mut Context, id: &str, file: Option<&[u8]>) {
        if self.pages.reading.as_deref() != Some(id) {
            return;
        }
        self.pages.reading = None;
        let document = file.and_then(|bytes| kobo_doc::epub::parse(bytes).ok());
        if let Some(document) = &document {
            self.count_words(id, document);
        }
        let words = document
            .map(|document| crate::magazine::opening(&document))
            .unwrap_or_default();
        let words: String = drawable(&words).chars().take(MOST_OPENING).collect();
        let Some(bytes) = self
            .documents
            .iter()
            .find(|document| document.id == id)
            .map(|document| document.bytes)
        else {
            return;
        };
        context
            .store()
            .save(OPENING, format!("{id}\t{bytes}\t{words}").into_bytes());
        self.pages.opening = Some(Opening {
            id: id.to_owned(),
            bytes,
            words,
        });
    }

    pub(crate) fn pages_loaded(&mut self, key: &str, result: &StoreResult) {
        let StoreResult::Loaded {
            value: Some(kept), ..
        } = result
        else {
            return;
        };
        if key == KEY {
            if !self.pages.chosen {
                self.pages.list = kept == b"list";
            }
            return;
        }
        let text = String::from_utf8_lossy(kept);
        let mut fields = text.splitn(3, '\t');
        if let (Some(id), Some(Ok(bytes)), Some(words)) =
            (fields.next(), fields.next().map(str::parse), fields.next())
        {
            self.pages.opening.get_or_insert(Opening {
                id: id.to_owned(),
                bytes,
                words: words.to_owned(),
            });
        }
    }

    /// Moves between the places and between Reading's two views. Returns
    /// whether the action was one of those.
    pub(crate) fn pages_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(HOME) && matches!(self.view, View::Home | View::Shelf(_)) {
            if self.view != View::Home {
                self.go_home(context);
            }
            return true;
        }
        let list = action == action_id(LIST);
        if self.view != View::Home || !(list || action == action_id(PAGE)) {
            return false;
        }
        self.pages.list = list;
        self.pages.chosen = true;
        context
            .store()
            .save(KEY, if list { "list" } else { "page" });
        self.show(context);
        true
    }

    pub(crate) fn go_home(&mut self, context: &mut Context) {
        self.page = 0;
        self.library.query.clear();
        self.library.menu = None;
        self.library.filter = Filter::All;
        self.held = held::State::default();
        self.view = View::Home;
        self.show(context);
    }
}

/// The article to read next, set as the front page's own story, then as many
/// more as there is room for.
fn draw_stories(
    page: &mut Drawing,
    (x, mut y): (i32, i32),
    width: i32,
    stories: &[Headline],
    opening: &str,
    places: &mut Vec<(Part, Target)>,
) {
    let height = page.height();
    for (nth, story) in stories.iter().enumerate() {
        let first = nth == 0;
        let (size, leading) = if first { (44, 55) } else { (32, 41) };
        let size = page.unbroken(&story.title, Letters::Title, size, width);
        let from = y;
        if !first {
            // A rule, the site and two lines of a headline, or nothing.
            if y + 18 + 34 + 2 * leading > height - 12 {
                break;
            }
            page.fill(Part::new(x, y, width, 3), [170; 3]);
            y += 18;
        }
        let source = page.shortened(&story.site, Letters::Plain, 26, width);
        page.words((x, y), &source, Letters::Plain, 26, QUIET);
        y += if source.is_empty() {
            0
        } else if first {
            36
        } else {
            34
        };
        let most = usize::try_from((height - 12 - y) / leading)
            .unwrap_or(1)
            .clamp(1, 3);
        y = page.lines(
            (x, y),
            &story.title,
            Letters::Title,
            size,
            (width, leading),
            most,
            BLACK,
        );
        if first && !opening.is_empty() {
            y = page.lines(
                (x, y + 12),
                opening,
                Letters::Reading,
                29,
                (width, 42),
                4,
                [34; 3],
            ) + 6;
        }
        y += 18;
        places.push((
            Part::new(x - 22, from, width + 44, (y - from).min(height - from)),
            Target::Open(story.id.clone()),
        ));
    }
}

/// The name of a shelf, how many are on it, and the controls that arrange
/// it, set from the right edge inwards.
fn draw_header(
    page: &mut Drawing,
    title: &str,
    count: &str,
    controls: &[(&'static str, &'static str)],
    search: bool,
) -> Vec<(Part, Target)> {
    let mut places = Vec::new();
    let mut right = page.across() - RIGHT;
    if search {
        page.glass(Part::new(right - 46, 50, 46, 46), 5, BLACK);
        places.push((Part::new(right - 72, 14, 120, 126), Target::Action(SEARCH)));
        right -= 80;
    }
    for (action, label) in controls {
        let width = page.width(label, Letters::Plain, 28) + 52;
        let left = right - width;
        page.pill(Part::new(left, 42, width, 60), 2, [119; 3]);
        page.words((left + 26, 54), label, Letters::Plain, 28, BLACK);
        places.push((
            Part::new(left - 8, 14, width + 16, 126),
            Target::Action(action),
        ));
        right = left - 16;
    }
    let left = page.words_to((right - 8, 54), count, Letters::Plain, 28, QUIET);
    let title = page.shortened(title, Letters::Title, 62, left - 24 - 48);
    page.words((48, 28), &title, Letters::Title, 62, BLACK);
    places
}

const LINE_SECTION: i32 = 58;
const LINE_BOOK: i32 = 168;
const LINE_STORY: i32 = 97;

/// Reading as a list, from the top down.
struct List<'a> {
    books: &'a Books,
    page: &'a mut Drawing,
    colour: bool,
    y: i32,
    places: Vec<(Part, Target)>,
}

impl List<'_> {
    fn section(&mut self, title: &str, value: &str, opens: Option<&'static str>) {
        let y = self.y;
        let page = &mut *self.page;
        let (across, right) = (page.across(), page.across() - RIGHT);
        page.words((48, y + 6), title, Letters::Plain, 28, QUIET);
        let from = 48 + page.width(title, Letters::Plain, 28) + 14;
        let until = if value.is_empty() {
            right
        } else {
            page.words_to((right, y + 6), value, Letters::Plain, 28, QUIET) - 14
        };
        page.fill(Part::new(from, y + 23, until - from, 3), [153; 3]);
        if let Some(name) = opens {
            self.places
                .push((Part::new(0, y, across, LINE_SECTION), Target::Action(name)));
        }
        self.y += LINE_SECTION;
    }

    fn book(&mut self, entry: &Entry) {
        let y = self.y;
        let jacket = self.books.jacket(entry, self.colour);
        let page = &mut *self.page;
        let (across, right) = (page.across(), page.across() - RIGHT);
        let cover = Part::new(51, y + 3, 96, 144);
        page.fill(Part::new(48, y, 102, 150), [119; 3]);
        page.jacket(cover, jacket, &entry.title, &entry.author);
        let x = 182;
        let left = page.words_to((right, y + 14), &entry.short, Letters::Plain, 30, BLACK);
        let title = page.shortened(&entry.title, Letters::Title, 36, left - 40 - x);
        page.words((x, y + 4), &title, Letters::Title, 36, BLACK);
        let author = page.shortened(&entry.author, Letters::Plain, 29, right - x);
        page.words((x, y + 60), &author, Letters::Plain, 29, QUIET);
        if let Some(read) = entry.read {
            let inks = Inks {
                rest: [187; 3],
                ..Inks::on(WHITE)
            };
            page.bar(Part::new(x, y + 120, right - x, 8), read, inks);
        }
        self.places.push((
            Part::new(0, y, across, LINE_BOOK),
            Target::Open(entry.id.clone()),
        ));
        self.y += LINE_BOOK;
    }

    fn story(&mut self, story: &Headline) {
        let y = self.y;
        let page = &mut *self.page;
        let across = page.across();
        let room = across - 48 - RIGHT;
        let title = page.shortened(&story.title, Letters::Title, 33, room);
        page.words((48, y), &title, Letters::Title, 33, BLACK);
        let site = page.shortened(&story.site, Letters::Plain, 27, room);
        page.words((48, y + 48), &site, Letters::Plain, 27, QUIET);
        self.places.push((
            Part::new(0, y, across, LINE_STORY),
            Target::Open(story.id.clone()),
        ));
        self.y += LINE_STORY;
    }
}
