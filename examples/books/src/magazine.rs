//! The Articles shelf as a magazine: one article filling the page, or two,
//! three or four sharing it, each set the way its own picture allows.
//!
//! The shelf opens as this until the owner chooses the list. The list is
//! quicker to search and this is better to browse, so the bar of each leads
//! to the other and Books keeps to the one last used. Here the bar stays out
//! of the way until the top of the panel is tapped, as it does over a
//! photograph.
//!
//! Which articles go together is decided in [`spread`] from the size of each
//! one's picture, a page at a time as the owner turns to it, and a page keeps
//! its articles for as long as the magazine is up. Opening one marks it read,
//! which moves it in the list; coming back to a page rearranged by having
//! read it would be coming back to a different page.
//!
//! A page is drawn from its articles' own files, which on this hardware is
//! most of a second of reading, decoding and scaling for each. The page after
//! the one shown is therefore made while the owner is looking at this one,
//! and a turn forward finds it ready.

use crate::spread::{self, Candidate, Spread};
use crate::{
    action_id, clock_now, covers, drawable, held, ActionId, Books, Context, ScreenBuilder, Shelf,
    Thumb, View, NEXT, PREVIOUS,
};
use kobo_doc::Block;
use kobo_image::Picture;
use kobo_sdk::{Glyph, PictureHandle, Screen, StoreResult, Story, StoryArea, StoryCell, StoryLook};
use kobo_ui::PictureLink;
use std::collections::BTreeSet;

/// Store key for which of the two the shelf was last shown as.
pub const KEY: &str = "articles-view";
/// The bar control of the list that turns it into pages, and the one back.
pub const PAGES: &str = "articles-magazine";
pub const LIST: &str = "articles-list";
/// One handle for every page: only one is on the panel, and the runtime
/// keeps no more than one of this size in colour.
const PAGE: PictureHandle = PictureHandle(90);
/// Pages held ready in Books: the one shown, and those either side of it. A
/// colour page is four times a grey one, so there it is this one and the next.
const HELD: usize = 3;
const HELD_IN_COLOUR: usize = 2;
/// How much of an article's beginning is kept: enough for the longest space
/// given to one with no picture.
const OPENING: usize = 1400;

#[derive(Debug)]
pub struct State {
    /// Whether the shelf is shown as pages.
    pub on: bool,
    /// Whether the owner chose since Books opened. Their tap may come before
    /// the kept choice does, and then the tap stands.
    chosen: bool,
    /// The pages decided so far, from the first.
    plan: Vec<Spread>,
    /// Those of them drawn and ready.
    pages: Vec<Page>,
    /// The page being put together.
    making: Option<Making>,
    /// The article being read for it, or for the size of its picture.
    reading: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            on: true,
            chosen: false,
            plan: Vec::new(),
            pages: Vec::new(),
            making: None,
            reading: None,
        }
    }
}

#[derive(Debug)]
struct Page {
    words: Words,
    drawn: Thumb,
    /// Where its photographs and deep colours are, which stay as they are on
    /// a dark screen.
    photographs: Vec<StoryArea>,
}

/// Everything a page is drawn from but the files, so that a change of any of
/// it draws the page again.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Words {
    spread: Spread,
    articles: Vec<Article>,
    /// Where in the shelf this page is.
    place: String,
    size: (u32, u32),
    colour: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Article {
    /// The file's size, which changes when a newer clip replaces it.
    bytes: u32,
    site: String,
    title: String,
    when: String,
}

/// A page with some of its articles read and the rest to come.
#[derive(Debug)]
struct Making {
    words: Words,
    read: Vec<(Option<Picture>, String)>,
}

/// The size a page is drawn at: the panel's, or as near as one picture may
/// be carried to the runtime in colour.
fn size(context: &Context) -> (u32, u32) {
    let metrics = context.metrics();
    let width = u32::try_from(metrics.width.max(1)).unwrap_or(1);
    let height = u32::try_from(metrics.height.max(1)).unwrap_or(1);
    let depth = if context.panel_shows_colour() { 3 } else { 1 };
    let most = (kobo_sdk::MAX_PICTURE_BYTES / depth) as u64;
    if u64::from(width) * u64::from(height) <= most {
        return (width, height);
    }
    let within = |this: u32, other: u32| {
        u32::try_from((most * u64::from(this) / u64::from(other)).isqrt())
            .unwrap_or(this)
            .max(1)
    };
    (within(width, height), within(height, width))
}

/// How an article begins: its first paragraph of prose, with what follows
/// while there is room. A byline or a date set as a paragraph says nothing
/// the page does not already say.
pub(crate) fn opening(document: &kobo_doc::Document) -> String {
    let mut words = String::new();
    for block in &document.blocks {
        let Block::Paragraph(text) = block else {
            if words.is_empty() {
                continue;
            }
            break;
        };
        let text = text.trim();
        let sentence = text.ends_with(['.', '!', '?', '…', '"', '\u{201d}', '\u{2019}']);
        if text.chars().count() < 60 && (words.is_empty() || !sentence) {
            continue;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(text);
        if words.chars().count() >= OPENING {
            break;
        }
    }
    words
        .chars()
        .take(OPENING)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// An article's picture cut to the space it has. A tall one loses more from
/// its foot than its head: what a portrait is of is in its upper part.
fn art(cover: &[u8], place: StoryArea, colour: bool) -> Option<Picture> {
    let (width, height) = (place.width, place.height);
    let picture = match kobo_bookview::shrunk_photo(cover, width, height) {
        Some(picture) if colour => picture,
        Some(picture) => picture.into_grey_picture(),
        None => kobo_image::decode_for_panel(cover, colour).ok()?,
    };
    let (across, down) = (picture.width(), picture.height());
    let wanted = u32::try_from(u64::from(across) * u64::from(height) / u64::from(width)).ok()?;
    let picture = if wanted > 0 && wanted < down {
        picture
            .crop(0, (down - wanted) * 3 / 10, across, wanted)
            .ok()?
    } else {
        picture
    };
    picture.cover(width, height).ok()
}

/// What an article with no picture is set on, so it belongs to its page: a
/// tint of the photograph it shares the page with, or a paper of its own.
/// Every other one is dark with white letters, or four to a page would be
/// four pale squares.
fn ground(id: &str, nth: usize, beside: Option<[u8; 3]>, colour: bool) -> [u8; 3] {
    let own = covers::paper(id);
    let dark = (usize::from(own[0]) / 17 + nth) % 3 == 1;
    if !colour {
        // Each one of the panel's own greys, which need no grain to show.
        let light = [221, 238, 204][nth % 3];
        return if dark { [51; 3] } else { [light; 3] };
    }
    let from = beside.unwrap_or(own);
    let most = f32::from(from.into_iter().max().unwrap_or(1).max(1));
    from.map(|channel| {
        let hue = f32::from(channel) / most;
        // A colour panel shows less colour than it is sent, so a tint that
        // would be a little strong on paper is about right here.
        let level = if dark {
            68.0 * hue * hue + 8.0
        } else {
            255.0 * (0.62 + 0.36 * hue)
        };
        // The nearest of the sixteen steps each channel has.
        (0..=15u8)
            .map(|step| step * 17)
            .min_by(|a, b| {
                let far = |step: u8| (f32::from(step) - level).abs();
                far(*a).total_cmp(&far(*b))
            })
            .unwrap_or(255)
    })
}

/// The colour a photograph gives to what is beside it, or nothing when it
/// has none to give: its coloured pixels, the stronger counting for more.
fn colour_of(picture: &Picture) -> Option<[u8; 3]> {
    let mut sum = [0_u64; 3];
    let mut weight = 0_u64;
    let mut seen = 0_u64;
    for pixel in picture.colour()?.chunks_exact(3).step_by(61) {
        let most = pixel.iter().copied().max().unwrap_or(0);
        let least = pixel.iter().copied().min().unwrap_or(0);
        let strong = u64::from(most - least);
        for (sum, channel) in sum.iter_mut().zip(pixel) {
            *sum += u64::from(*channel) * strong;
        }
        weight += strong;
        seen += 1;
    }
    if seen == 0 || weight / seen < 12 {
        return None;
    }
    Some(sum.map(|sum| u8::try_from(sum / weight).unwrap_or(u8::MAX)))
}

/// From where to where across a shared page a tap opens this article. Beyond
/// that, a tap turns the page.
///
/// The strip down each side is a fifth of the page held upright, about where
/// a thumb rests. With a tenth, a thumb a little further in opened an article
/// and marked it read when it meant to turn, which costs more than a turn
/// that meant to open. Held sideways a page can have a column no wider than
/// the strip, so an article always keeps the inner half of its width.
fn opens_across(page: (u32, u32), area: StoryArea) -> (u32, u32) {
    let edge = page.0.min(page.1) / 5;
    let (start, end) = (area.x, area.x + area.width);
    let half = area.width / 2;
    let left = start.max(edge.min(start + half));
    let right = end.min((page.0 - edge).max(end - half));
    (left, right)
}

/// Room at the foot of a page several articles share, for one line.
fn foot(size: (u32, u32)) -> u32 {
    size.0.min(size.1) * 66 / 1000
}

impl Books {
    /// Whether what is up, or would be, is a page of the magazine. An empty
    /// shelf has none, and says how to send a first article instead.
    pub(crate) fn shows_magazine(&self, pile: Shelf) -> bool {
        pile == Shelf::Articles && self.magazine.on && !self.members(pile).is_empty()
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.documents.iter().position(|document| document.id == id)
    }

    /// What is known of an article's picture, once its file has been read.
    fn candidate(&self, id: &str) -> Option<Candidate> {
        let size = self.articles.kept.get(id)?.picture?;
        Some(Candidate {
            id: id.to_owned(),
            art: (size.0 > 0 && size.1 > 0).then_some(size),
        })
    }

    /// Takes articles that have left the shelf off their pages, and sets what
    /// is left of each page again.
    fn tidy_plan(&mut self, context: &Context) {
        let members: BTreeSet<String> = self
            .members(Shelf::Articles)
            .into_iter()
            .map(|index| self.documents[index].id.clone())
            .collect();
        let whole = |spread: &Spread| spread.ids.iter().all(|id| members.contains(id));
        if self.magazine.plan.iter().all(whole) {
            return;
        }
        let page = size(context);
        let plan = std::mem::take(&mut self.magazine.plan);
        for spread in plan {
            if whole(&spread) {
                self.magazine.plan.push(spread);
                continue;
            }
            let left: Vec<Candidate> = spread
                .ids
                .iter()
                .filter(|id| members.contains(*id))
                .filter_map(|id| self.candidate(id))
                .collect();
            self.magazine
                .plan
                .extend(spread::again(&left, page, foot(page)));
        }
    }

    /// The articles no page has yet, in the shelf's order.
    fn waiting(&self) -> Vec<String> {
        let placed: BTreeSet<&str> = self
            .magazine
            .plan
            .iter()
            .flat_map(|spread| spread.ids.iter().map(String::as_str))
            .collect();
        self.members(Shelf::Articles)
            .into_iter()
            .map(|index| self.documents[index].id.clone())
            .filter(|id| !placed.contains(id.as_str()))
            .collect()
    }

    /// Decides pages until there is one at `page`. Gives back an article that
    /// has to be read first, when the size of its picture is not known.
    fn plan_to(&mut self, context: &Context, page: usize) -> Option<String> {
        while self.magazine.plan.len() <= page {
            let waiting = self.waiting();
            let mut near = Vec::new();
            for id in waiting.iter().take(spread::WINDOW) {
                match self.candidate(id) {
                    Some(known) => near.push(known),
                    None => return Some(id.clone()),
                }
            }
            let size = size(context);
            let spread = spread::next(&near, &self.magazine.plan, size, foot(size))?;
            self.magazine.plan.push(spread);
        }
        None
    }

    fn words(&self, context: &Context, page: usize) -> Option<Words> {
        let spread = self.magazine.plan.get(page)?.clone();
        let before: usize = self.magazine.plan[..page]
            .iter()
            .map(|spread| spread.ids.len())
            .sum();
        let all = self.members(Shelf::Articles).len();
        let last = before + spread.ids.len();
        let place = if last == before + 1 {
            format!("{last} of {all}")
        } else {
            format!("{}\u{2013}{last} of {all}", before + 1)
        };
        let articles = spread
            .ids
            .iter()
            .map(|id| {
                let document = &self.documents[self.index_of(id)?];
                let kept = self.kept(id);
                Some(Article {
                    bytes: document.bytes,
                    site: kept.site.as_deref().map(drawable).unwrap_or_default(),
                    title: document.title.clone(),
                    when: kept
                        .saved
                        .zip(clock_now())
                        .and_then(|(saved, now)| kobo_sdk::when::spoken(saved, now))
                        .unwrap_or_default(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Words {
            spread,
            articles,
            place,
            size: size(context),
            colour: context.panel_shows_colour(),
        })
    }

    pub(crate) fn magazine_page(&mut self, context: &mut Context) -> Screen {
        self.tidy_plan(context);
        let screen = ScreenBuilder::new("books-magazine")
            .top_bar(Shelf::Articles.title())
            .owns_back(true)
            .top_bar_action(LIST, "List view");
        // The page turned to may have been taken away with its last article.
        if self.plan_to(context, self.page).is_none() {
            self.page = self.page.min(self.magazine.plan.len().saturating_sub(1));
        }
        let ids = self
            .magazine
            .plan
            .get(self.page)
            .map(|spread| spread.ids.clone())
            .unwrap_or_default();
        self.on_panel.extend(ids.iter().cloned());
        // One whose words have changed stays up while it is drawn again:
        // another article arriving moves "2 of 9" along and is no reason to
        // take a photograph off the panel.
        let held = self
            .magazine
            .pages
            .iter()
            .find(|page| !ids.is_empty() && page.words.spread.ids == ids);
        let picture = held
            .map(|page| {
                let key = format!("page:{:?}", page.words);
                let sent = self.placed.get(&PAGE.0).is_some_and(|(at, _)| *at == key);
                let areas = page
                    .words
                    .spread
                    .areas(page.words.size, foot(page.words.size));
                let photographs = page.photographs.clone();
                (areas, photographs, key, (!sent).then(|| page.drawn.clone()))
            })
            .and_then(|(areas, photographs, key, drawn)| {
                let picture = match drawn {
                    Some(drawn) => self.place(context, PAGE.0, key, || drawn),
                    None => self.placed.get(&PAGE.0).map(|(_, picture)| *picture),
                };
                picture.map(|picture| (picture, areas, photographs))
            });
        let Some((picture, areas, photographs)) = picture else {
            return screen.loading_page("Loading articles…", None).build();
        };
        let screen = screen
            .full_bleed_picture(picture, 500)
            .picture_links(self.touches(picture.source, &ids, &areas, &photographs))
            .page_turns(PREVIOUS, NEXT);
        // With the page to itself an article opens from the middle third, and
        // the sides turn, as they do in a book.
        let screen = match (ids.as_slice(), self.row_of(ids.first().map(String::as_str))) {
            ([_], Some(row)) => screen.reading_menu(format!("article-{row}")),
            _ => screen,
        };
        let screen = if self.held.failed.is_some() {
            screen.modal("That article could not be deleted. Try again.", |notice| {
                notice.buttons([(held::KEEP, "Close")])
            })
        } else {
            screen
        };
        self.under_held(screen)
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
    }

    fn row_of(&self, id: Option<&str>) -> Option<usize> {
        let id = id?;
        self.members(Shelf::Articles)
            .into_iter()
            .position(|index| self.documents[index].id == id)
    }

    /// What a finger finds on a page: a hold anywhere on it, and on one
    /// several articles share, each article where it is. A strip down each side
    /// is left to turn the page, because the articles cover all the rest.
    ///
    /// The strip along the top is left alone too. It brings the bar back, and
    /// the runtime drops a link that reaches into it whole: the article at the
    /// head of a page could not be opened, and a tap on it turned the page.
    ///
    /// It also says that the page turns on a dark screen and its photographs
    /// do not.
    fn touches(
        &self,
        page: (u32, u32),
        ids: &[String],
        areas: &[StoryArea],
        photographs: &[StoryArea],
    ) -> Vec<PictureLink> {
        let whole = |action| PictureLink {
            action,
            x: 0,
            y: 0,
            width: page.0,
            height: page.1,
        };
        let mut links = vec![whole(ActionId::PICTURE_TURNS)];
        links.extend(photographs.iter().map(|area| PictureLink {
            action: ActionId::PICTURE_KEEPS,
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
        }));
        if ids.len() > 1 {
            let strip = page.1 / 16;
            for (id, area) in ids.iter().zip(areas) {
                let Some(row) = self.row_of(Some(id)) else {
                    continue;
                };
                let (left, right) = opens_across(page, *area);
                links.push(PictureLink {
                    action: action_id(&format!("article-{row}")),
                    x: left,
                    y: area.y.max(strip),
                    width: right.saturating_sub(left),
                    height: (area.y + area.height).saturating_sub(area.y.max(strip)),
                });
            }
        }
        links.push(whole(ActionId::PICTURE_HOLD));
        links
    }

    /// The article under a finger held on the page, by library id.
    pub(crate) fn held_on_page(&self, context: &Context, action: ActionId) -> Option<String> {
        let (x, y) = action.picture_hold()?;
        let View::Shelf(pile) = self.view else {
            return None;
        };
        if !self.shows_magazine(pile) {
            return None;
        }
        let spread = self.magazine.plan.get(self.page)?;
        let size = size(context);
        // The finger is measured on the panel, and the page may have been
        // drawn a little smaller than it.
        let metrics = context.metrics();
        let across = u32::try_from(metrics.width.max(1)).unwrap_or(1);
        let down = u32::try_from(metrics.height.max(1)).unwrap_or(1);
        let (x, y) = (x * size.0 / across, y * size.1 / down);
        spread
            .areas(size, foot(size))
            .into_iter()
            .zip(&spread.ids)
            .find(|(area, _)| {
                (area.x..area.x + area.width).contains(&x)
                    && (area.y..area.y + area.height).contains(&y)
            })
            .map(|(_, id)| id.clone())
    }

    /// Asks for the file needed next: for the page on the panel, then for the
    /// one after it, then for the one before.
    pub(crate) fn read_page(&mut self, context: &mut Context) {
        let View::Shelf(pile) = self.view else {
            return;
        };
        if !self.shows_magazine(pile) || self.going_to_sleep || self.magazine.reading.is_some() {
            return;
        }
        let here = self.page;
        let near = [Some(here), Some(here + 1), here.checked_sub(1)];
        for (nth, page) in near.into_iter().take(held_most(context)).enumerate() {
            let Some(page) = page else { continue };
            // A page ahead waits for the shelf's own reading; the one the
            // owner is looking at does not.
            if nth > 0 && self.describing.is_some() {
                return;
            }
            if let Some(unknown) = self.plan_to(context, page) {
                self.ask(context, &unknown);
                return;
            }
            let Some(words) = self.words(context, page) else {
                continue;
            };
            if self.magazine.pages.iter().any(|page| page.words == words) {
                continue;
            }
            let begun = self
                .magazine
                .making
                .take()
                .filter(|making| making.words == words)
                .unwrap_or(Making {
                    words,
                    read: Vec::new(),
                });
            let id = begun.words.spread.ids[begun.read.len()].clone();
            self.magazine.making = Some(begun);
            self.ask(context, &id);
            return;
        }
    }

    fn ask(&mut self, context: &mut Context, id: &str) {
        self.magazine.reading = Some(id.to_owned());
        let whole = self
            .index_of(id)
            .is_some_and(|index| !self.documents[index].in_ranges());
        if whole {
            context.device().read_library(id);
        } else {
            // Too large to come in one piece. Its headline is known.
            self.page_read(context, id, None);
            self.show(context);
        }
    }

    /// The article asked for has arrived, or `None` when it cannot be read.
    pub(crate) fn page_read(&mut self, context: &mut Context, id: &str, file: Option<&[u8]>) {
        if self.magazine.reading.as_deref() != Some(id) {
            return;
        }
        self.magazine.reading = None;
        if self.candidate(id).is_none() {
            self.wanted.retain(|wanted| wanted != id);
            if let Some(bytes) = file {
                self.describe(context, id, bytes);
            }
            // Never asked about again only to be refused again.
            let kept = self.articles.kept.entry(id.to_owned()).or_default();
            kept.picture.get_or_insert((0, 0));
            self.articles.changed = true;
        }
        let Some(mut making) = self.magazine.making.take() else {
            return;
        };
        let nth = making.read.len();
        if making.words.spread.ids.get(nth).map(String::as_str) != Some(id) {
            self.magazine.making = Some(making);
            return;
        }
        let area = making
            .words
            .spread
            .areas(making.words.size, foot(making.words.size))[nth];
        let look = making.words.spread.looks[nth];
        let page = making.words.size.0.min(making.words.size.1 * 76 / 100);
        let picture = file
            .filter(|_| look != StoryLook::Words)
            .and_then(|bytes| kobo_doc::epub::describe(bytes).ok()?.cover)
            .and_then(|cover| {
                let shape = kobo_image::size(&cover).ok()?;
                art(&cover, area.art(look, page, shape)?, making.words.colour)
            });
        let begins = file
            .and_then(|bytes| kobo_doc::epub::parse(bytes).ok())
            .map(|document| {
                self.count_words(id, &document);
                drawable(&opening(&document))
            })
            .unwrap_or_default();
        making.read.push((picture, begins));
        if making.read.len() < making.words.spread.ids.len() {
            self.magazine.making = Some(making);
        } else {
            self.finish_page(context, making);
        }
    }

    fn finish_page(&mut self, context: &Context, making: Making) {
        let Making { words, read } = making;
        let areas = words.spread.areas(words.size, foot(words.size));
        let beside = read
            .iter()
            .filter_map(|(picture, _)| picture.as_ref())
            .find_map(colour_of);
        let (pictures, openings): (Vec<_>, Vec<_>) = read.into_iter().unzip();
        let page = words.size.0.min(words.size.1 * 76 / 100);
        let mut stays: Vec<StoryArea> = pictures
            .iter()
            .enumerate()
            .filter_map(|(nth, art)| {
                let art: &Picture = art.as_ref()?;
                areas[nth].art(words.spread.looks[nth], page, (art.width(), art.height()))
            })
            .collect();
        let cells: Vec<StoryCell> = pictures
            .into_iter()
            .enumerate()
            .map(|(nth, art)| {
                let article = &words.articles[nth];
                StoryCell {
                    area: areas[nth],
                    look: words.spread.looks[nth],
                    ground: art
                        .is_none()
                        .then(|| ground(&words.spread.ids[nth], nth, beside, words.colour)),
                    art,
                    story: Story {
                        site: &article.site,
                        title: &article.title,
                        opening: &openings[nth],
                        when: &article.when,
                    },
                }
            })
            .collect();
        // A deep colour with white letters suits a dark screen as it is.
        let deep = |rgb: [u8; 3]| words.colour && kobo_ui::luma(rgb) < 128;
        stays.extend(
            cells
                .iter()
                .filter(|cell| cell.ground.is_some_and(deep))
                .map(|cell| cell.area),
        );
        let Some(drawn) = kobo_sdk::draw_stories(words.size, words.colour, cells, &words.place)
        else {
            // Asked for again it would fail again, so the list stands in.
            self.magazine.on = false;
            return;
        };
        // The furthest from the page on the panel is the last to be wanted.
        let here = self.page;
        let plan = &self.magazine.plan;
        let away = |page: &Page| {
            plan.iter()
                .position(|spread| *spread == page.words.spread)
                .map_or(usize::MAX, |at| {
                    at.abs_diff(here) * 2 + usize::from(at < here)
                })
        };
        self.magazine
            .pages
            .retain(|page| page.words.spread.ids != words.spread.ids);
        self.magazine.pages.sort_by_key(away);
        self.magazine.pages.truncate(held_most(context) - 1);
        self.magazine.pages.push(Page {
            words,
            drawn: Thumb::from_picture(drawn),
            photographs: stays,
        });
    }

    /// The kept choice of view, read as Books opens.
    pub(crate) fn magazine_loaded(&mut self, context: &mut Context, result: &StoreResult) {
        let StoreResult::Loaded {
            value: Some(kept), ..
        } = result
        else {
            return;
        };
        if self.magazine.chosen {
            return;
        }
        self.magazine.on = kept == b"magazine";
        if self.view == View::Shelf(Shelf::Articles) {
            self.show(context);
        }
    }

    /// Called with every screen shown. Once the magazine is not the one, its
    /// page is dropped from the runtime, which let go of the shelves' covers
    /// to make room for it, so those are sent again. The pages ready here are
    /// kept while an article is read, because closing it comes back to them.
    pub(crate) fn settle_magazine(&mut self, context: &mut Context) {
        let showing = match self.view {
            View::Shelf(pile) => Some(pile),
            View::Opening(_) => match self.came_from {
                View::Shelf(pile) => Some(pile),
                _ => None,
            },
            _ => None,
        };
        if showing.is_some_and(|pile| self.shows_magazine(pile)) {
            return;
        }
        if self.placed.contains_key(&PAGE.0) {
            self.placed.clear();
            context.drop_picture(PAGE);
        }
        if matches!(self.view, View::Home | View::Shelf(_)) {
            self.magazine.pages.clear();
            self.magazine.plan.clear();
            self.magazine.making = None;
        }
    }

    /// A turn, or a change between the two views. Returns whether it was one.
    pub(crate) fn magazine_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.view != View::Shelf(Shelf::Articles) {
            return false;
        }
        let pages = action == action_id(PAGES);
        if pages || action == action_id(LIST) {
            self.magazine.on = pages;
            self.magazine.chosen = true;
            self.page = 0;
            context
                .store()
                .save(KEY, if pages { "magazine" } else { "list" });
            self.show(context);
            return true;
        }
        if !self.shows_magazine(Shelf::Articles) {
            return false;
        }
        let page = if action == action_id(NEXT) {
            let more = self.page + 1 < self.magazine.plan.len() || !self.waiting().is_empty();
            self.page + usize::from(more)
        } else if action == action_id(PREVIOUS) {
            self.page.saturating_sub(1)
        } else {
            return false;
        };
        // Nothing before the first or after the last, and nothing redrawn to
        // say so.
        if page != self.page {
            self.page = page;
            self.show(context);
        }
        true
    }
}

fn held_most(context: &Context) -> usize {
    if context.panel_shows_colour() {
        HELD_IN_COLOUR
    } else {
        HELD
    }
}

/// The two controls in the bar of the list.
pub(crate) fn list_controls(screen: ScreenBuilder, articles: bool) -> ScreenBuilder {
    let screen = screen.top_bar_glyph(crate::SYNC, "Sync", Glyph::Refresh);
    if articles {
        screen.top_bar_glyph(PAGES, "Magazine view", Glyph::Grid)
    } else {
        screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tap_within_a_fifth_of_either_side_turns_a_shared_page_held_upright() {
        for page in [(1072, 1448), (1264, 1680), (1404, 1872)] {
            for areas in spread::every_way(page, foot(page)) {
                if areas.len() < 2 {
                    continue;
                }
                for area in areas {
                    let (left, right) = opens_across(page, area);
                    assert!(left >= page.0 / 5, "{page:?} {area:?}");
                    assert!(right <= page.0 - page.0 / 5, "{page:?} {area:?}");
                }
            }
        }
    }

    #[test]
    fn every_article_keeps_at_least_half_its_width_to_be_opened_from() {
        for page in [(1072, 1448), (1448, 1072), (1264, 1680), (1680, 1264)] {
            for areas in spread::every_way(page, foot(page)) {
                for area in areas {
                    let (left, right) = opens_across(page, area);
                    assert!(right - left >= area.width / 2, "{page:?} {area:?}");
                    assert!(left >= area.x && right <= area.x + area.width);
                }
            }
        }
    }
}
