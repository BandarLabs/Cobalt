//! The library as one drawn page: the book in hand at the top with how much
//! of it is left, every other book as a line of a list under it, and then
//! what there is to download.
//!
//! It stands beside the pages of Books and Home on one bar, so it is drawn as
//! they are: on the bare page, with thin lines between things and nothing
//! behind a cover. An owner who reads at a large text size, or holds the
//! reader sideways, has the laid out library in `main` instead, and so does
//! every screen that has something to say about the listing.

use super::classics::{
    classic_action, file_of, get_action, length, ours, Getting, CLASSICS, FREE, GET, STOP,
};
use super::plan::{self, Stock, EDGE, HEAD};
use super::{
    action_id, play_action, size_on_disk, span, Audiobook, Book, Stage, LIBRARY_BACK, LIBRARY_NEXT,
    NEW, NOW_PLAYING, SAMPLE,
};
use kobo_sdk::audio::clock;
use kobo_sdk::{
    Accent, ActionId, Art, Context, Drawing, Glyph, Inks, Jacket, Letters, Listened, NowPlaying,
    Part, PictureHandle, PictureLink, Place, Room, Screen, ScreenBuilder, TilePicture, SEEK_STEPS,
};
use std::collections::BTreeMap;

const HANDLE: PictureHandle = PictureHandle(90);
/// Covers kept in memory: those of the books opened since the application
/// was, whose files are where the covers are.
const MOST_ART: usize = 6;
/// A cover is kept no larger than the widest panel shows it.
const ART_SIDE: u32 = 520;
/// The controls of the book across the top.
const TOGGLE: &str = "lead-toggle";
const BACK: &str = "lead-back";
const FORWARD: &str = "lead-forward";
const SKIP_MS: u32 = 30_000;
/// How far a book plays before the page says so again. The panel is not a
/// clock, and drawing it like one would keep it flickering for hours.
const TICK_MS: u32 = 30_000;
/// How large the cover of a row is.
const THUMB: i32 = 104;
/// As wide as the button of a row, which are all the same.
const GET_WIDE: i32 = 116;
const GET_TALL: i32 = 66;
/// As tall as the one button of a classic's page.
const BUTTON: i32 = 84;

pub const WHITE: [u8; 3] = [255; 3];
pub const BLACK: [u8; 3] = [0; 3];
/// What is quieter than a name.
pub const QUIET: [u8; 3] = [85; 3];

/// What plays, what has been heard and the one button of a page: ink, or the
/// one colour there is on a page that has any.
pub fn accent(colour: bool) -> [u8; 3] {
    if colour {
        Accent::Cobalt.shades().strong
    } else {
        [34; 3]
    }
}

/// The room of one of the places on the bar: under the clock, over the bar.
pub fn room(context: &Context) -> Room {
    let strip = context.metrics().status_band_height();
    context
        .page_room(false, true)
        .less(u32::try_from(strip).unwrap_or(0))
}

/// A page in the runtime's hands.
#[derive(Debug)]
struct Placed {
    /// Everything it was drawn from.
    key: String,
    picture: TilePicture,
    turning: Vec<PictureLink>,
}

#[derive(Debug, Default)]
pub struct Shelf {
    pub art: BTreeMap<String, Cover>,
    /// The book playing and where the page last said it was.
    said: Option<(String, u32)>,
    /// The covers that come with the application, of the books on the page
    /// that is up and no others.
    lent: BTreeMap<String, Cover>,
    /// What the page in the runtime was drawn from, and the page.
    placed: Option<Placed>,
    /// Whether a test asked for the page as it is drawn; the rest read the
    /// words on the laid out one, and a picture has none.
    #[cfg(test)]
    pub drawn_in_tests: bool,
}

/// A cover a file carried, at the size the player shows it.
#[derive(Debug)]
pub struct Cover {
    pub width: u32,
    pub height: u32,
    pub grey: Vec<u8>,
    pub colour: Option<Vec<u8>>,
}

/// What a row has at its end.
#[derive(Debug)]
enum Get {
    /// Its state, in words: it is here, or comes with the application.
    Here,
    /// A button that downloads it.
    Button(usize),
    /// The same for one that stopped on the way, or its progress while it
    /// comes.
    Resume(usize),
    Coming,
}

/// One book as the page says it.
#[derive(Debug)]
struct Entry {
    id: String,
    title: String,
    author: String,
    state: String,
    /// How far in, of a thousand, in one that is on the go.
    read: Option<u16>,
    /// What there is to do about one that is not here.
    get: Get,
    action: String,
    /// Where it is, of how long, in one that has been opened, and the
    /// chapter that is.
    place: Option<(u32, u32)>,
    chapter: String,
    playing: bool,
}

/// One of the books of our own that the reader does not have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Offer {
    Free,
    Classic(usize),
}

impl Audiobook {
    /// Whether the library is drawn just now.
    pub(super) fn draws_library(&self, context: &Context) -> bool {
        #[cfg(test)]
        if !self.shelf.drawn_in_tests {
            return false;
        }
        context.draws_pages() && !self.truncated && !self.shelf_unreadable
    }

    /// What the pages of the library are laid out from.
    pub(super) fn stock(&self) -> Stock {
        let books = self.library.as_deref().unwrap_or_default();
        Stock {
            books: books.len(),
            own: books.iter().any(|book| ours(&book.id).is_none()),
        }
    }

    /// Keeps a cover for the page, and for the next time the application is
    /// opened: a book says what its cover is only once it is loaded, and a
    /// page of names in boxes until then is not what was there before.
    pub(super) fn keep_art(&mut self, context: &mut Context, id: &str, bytes: &[u8]) {
        let colour = context.panel_shows_colour();
        if self.shelf.art.contains_key(id) {
            return;
        }
        let Some((cover, picture)) = cover(bytes, colour) else {
            return;
        };
        if let Some(saved) = to_keep(bytes, &picture) {
            context.store().save(art_key(id), saved);
        }
        self.shelf.art.insert(id.to_owned(), cover);
        self.spare_art(context);
    }

    /// Lets go of the covers of the books heard longest ago.
    fn spare_art(&mut self, context: &mut Context) {
        while self.shelf.art.len() > MOST_ART {
            let heard = |id: &String| self.place_of(id).map_or(0, |place| place.last_played);
            let playing = |id: &String| self.is_playing(id);
            let Some(id) = self
                .shelf
                .art
                .keys()
                .filter(|id| !playing(id))
                .min_by_key(|id| heard(id))
                .cloned()
            else {
                return;
            };
            self.shelf.art.remove(&id);
            context.store().forget(art_key(&id));
        }
    }

    /// Asks for the covers of the books heard last.
    pub(super) fn load_art(&self, context: &mut Context) {
        let mut heard: Vec<_> = self.places.iter().collect();
        heard.sort_by_key(|place| std::cmp::Reverse(place.last_played));
        for place in heard.iter().take(MOST_ART) {
            context.store().load(art_key(&place.id));
        }
    }

    /// Takes a cover back from the store. Says whether that is what it was.
    pub(super) fn art_loaded(
        &mut self,
        context: &Context,
        key: &str,
        value: Option<&[u8]>,
    ) -> bool {
        if !key.starts_with(ART) {
            return false;
        }
        let id = self
            .places
            .iter()
            .map(|place| &place.id)
            .find(|id| art_key(id) == key)
            .cloned();
        if let (Some(id), Some(bytes)) = (id, value) {
            if let Some((cover, _)) = cover(bytes, context.panel_shows_colour()) {
                self.shelf.art.entry(id).or_insert(cover);
            }
        }
        true
    }

    /// The books of our own that are not on the reader, in order.
    pub(super) fn offered(&self) -> Vec<Offer> {
        std::iter::once(Offer::Free)
            .filter(|_| !self.has_file(FREE.file))
            .chain(
                (0..CLASSICS.len())
                    .filter(|nth| !self.has_file(CLASSICS[*nth].file))
                    .map(Offer::Classic),
            )
            .collect()
    }

    fn offer_entry(&self, offer: Offer) -> Entry {
        let Offer::Classic(nth) = offer else {
            return Self::free_entry();
        };
        let classic = &CLASSICS[nth];
        let size = size_on_disk(u64::from(classic.bytes));
        let (state, read) = match self.getting_says(nth) {
            Some((said, done)) => (said, Some(done)),
            None => (format!("Download, {size}"), None),
        };
        let coming = self.getting.as_ref().is_some_and(Getting::is_running);
        Entry {
            id: classic.file.to_owned(),
            title: classic.title.to_owned(),
            author: format!("{}, {size}", classic.author),
            get: match read {
                None => Get::Button(nth),
                Some(_) if coming => Get::Coming,
                Some(_) => Get::Resume(nth),
            },
            state,
            read,
            action: classic_action(nth),
            place: None,
            chapter: String::new(),
            playing: false,
        }
    }

    fn entry(&self, index: usize, book: &Book) -> Entry {
        let kept = self.place_of(&book.id);
        let player = self
            .player
            .as_ref()
            .filter(|_| self.playing_shown() == Some(index));
        let place = self.where_in(&book.id);
        let status = self.player_status().filter(|_| player.is_some());
        Entry {
            id: book.id.clone(),
            title: self.title_of(book),
            author: self.author_of(&book.id),
            get: Get::Here,
            action: if status.is_some() {
                NOW_PLAYING.to_owned()
            } else {
                play_action(index)
            },
            state: status.unwrap_or_else(|| match kept {
                Some(kept) if kept.finished => "Finished".to_owned(),
                Some(kept) if kept.duration_ms > 0 && kept.position_ms == 0 => {
                    span(kept.duration_ms)
                }
                Some(kept) if kept.duration_ms > 0 => {
                    format!(
                        "{} left",
                        span(kept.duration_ms.saturating_sub(kept.position_ms))
                    )
                }
                // Nothing has opened it, so how long it is nobody knows yet.
                _ if book.parts > 1 => format!("{} parts", book.parts),
                _ => ours(&book.id).map_or_else(String::new, |_| known_length(&book.id)),
            }),
            read: None,
            place,
            // One that has only one is not in a part of itself.
            chapter: player
                .filter(|player| player.chapters().len() > 1)
                .and_then(|player| player.chapter())
                .map(|(_, chapter)| chapter.title.clone())
                .unwrap_or_default(),
            playing: player.is_some_and(kobo_sdk::audio::AudioPlayer::is_running),
        }
    }

    /// The book that comes with the application, before it is on the reader.
    fn free_entry() -> Entry {
        Entry {
            id: FREE.file.to_owned(),
            title: FREE.title.to_owned(),
            author: FREE.author.to_owned(),
            state: FREE.length.to_owned(),
            get: Get::Here,
            read: None,
            action: SAMPLE.to_owned(),
            place: None,
            chapter: String::new(),
            playing: false,
        }
    }

    /// Where a book is and how long it is, by the player if it has it and
    /// else as it was last written down.
    pub(super) fn where_in(&self, id: &str) -> Option<(u32, u32)> {
        let whole = |time: std::time::Duration| u32::try_from(time.as_millis()).unwrap_or(u32::MAX);
        if let Some(player) = self.player.as_ref().filter(|_| self.is_playing(id)) {
            let of = whole(player.duration());
            if of > 0 {
                let at = whole(player.position()).min(of);
                let said = self.shelf.said.as_ref().filter(|(book, _)| book == id);
                // Up to a tick behind while it plays; to the second otherwise.
                let at = said
                    .filter(|_| player.is_running())
                    .map(|(_, said)| *said)
                    .filter(|said| (*said..said.saturating_add(TICK_MS)).contains(&at))
                    .unwrap_or(at);
                return Some((at, of));
            }
        }
        let kept = self.place_of(id).filter(|kept| kept.duration_ms > 0)?;
        Some((kept.position_ms.min(kept.duration_ms), kept.duration_ms))
    }

    /// Says where the book is from now on, though it is not a tick since the
    /// page last did: it was paused, or somebody moved it.
    pub(super) fn moved(&mut self) {
        self.shelf.said = None;
    }

    /// Where the page says the book playing is, to be told from where it is
    /// by the next reading.
    pub(super) fn say(&mut self, said: Option<(String, u32)>) {
        self.shelf.said = said;
    }

    /// The step of a line that a tap means, if it is one.
    pub(super) fn step_of(action: ActionId) -> Option<i32> {
        (0..SEEK_STEPS).find(|step| action == action_id(&seek_action(*step)))
    }

    /// Where in a book of this length `step` is: the middle of it.
    pub(super) fn stepped(of: std::time::Duration, step: i32) -> std::time::Duration {
        of * u32::try_from(step * 2 + 1).unwrap_or(1) / u32::try_from(SEEK_STEPS * 2).unwrap_or(1)
    }

    /// The controls of the book across the top. Says whether `action` was
    /// one of them.
    pub(super) fn on_lead_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let step = Self::step_of(action);
        let toggle = action == action_id(TOGGLE);
        let forward = action == action_id(FORWARD);
        if !(toggle || forward || step.is_some() || action == action_id(BACK)) {
            return false;
        }
        let Some((index, id)) = self
            .pages
            .first()
            .and_then(|page| page.first().copied())
            .and_then(|index| Some((index, self.library.as_ref()?.get(index)?.id.clone())))
        else {
            return true;
        };
        let place = self.where_in(&id);
        self.shelf.said = None;
        let held = self.is_playing(&id)
            && self
                .player
                .as_ref()
                .is_some_and(|player| !player.duration().is_zero());
        if toggle {
            if let Some(player) = self.player.as_mut().filter(|_| held) {
                if player.toggle(context) {
                    self.stage = Stage::Player;
                }
            } else {
                self.play(context, index);
            }
        } else if let Some(player) = self.player.as_mut().filter(|_| held) {
            match step {
                Some(step) => {
                    let at = Self::stepped(player.duration(), step);
                    player.seek_to(context, at);
                }
                None => player.skip(context, forward),
            }
        } else if let Some((at, of)) = place {
            // Nothing is loaded, so the place it will carry on from moves.
            let to = match step {
                Some(step) => {
                    let across = u64::from(of) * u64::try_from(step * 2 + 1).unwrap_or(1)
                        / u64::try_from(SEEK_STEPS * 2).unwrap_or(1);
                    u32::try_from(across).unwrap_or(of)
                }
                None if forward => at.saturating_add(SKIP_MS).min(of.saturating_sub(1)),
                None => at.saturating_sub(SKIP_MS),
            };
            self.move_place(context, &id, to);
        }
        self.show(context);
        true
    }

    /// The library as a drawn page, or `None` to have it laid out.
    pub(super) fn drawn_library(&mut self, context: &mut Context) -> Option<Screen> {
        if self.stage != Stage::Library || !self.draws_library(context) {
            return None;
        }
        let books = self.library.as_ref()?;
        let size = room(context);
        let offered = self.offered();
        let entry = |&index: &usize| match books.get(index) {
            Some(book) => Some(self.entry(index, book)),
            None => Some(self.offer_entry(*offered.get(index - books.len())?)),
        };
        let page = self.pages.get(self.page)?;
        let entries: Vec<Entry> = page.iter().filter_map(entry).collect();
        // A download may have become a book since the pages were made.
        if entries.is_empty() || entries.len() != page.len() {
            return None;
        }
        let stock = self.stock();
        let first = self.page == 0;
        let guided = stock.guided(size, &self.pages, self.page);
        let plan = stock.plan(size, page, first, guided);
        let count =
            (self.pages.len() > 1).then(|| format!("{} of {}", self.page + 1, self.pages.len()));
        let said = entries
            .iter()
            .find(|entry| entry.playing)
            .and_then(|entry| Some((entry.id.clone(), entry.place?.0)));
        self.say(said);
        let colour = context.panel_shows_colour();
        self.lend(entries.iter().map(|entry| entry.id.as_str()), colour);
        let art: Vec<bool> = entries
            .iter()
            .map(|entry| self.shelf.art.contains_key(&entry.id))
            .collect();
        let key = format!("{size:?}{colour}{count:?}{plan:?}{art:?}{entries:?}");
        let picture = if let Some(picture) = self.placed(&key) {
            picture
        } else {
            let mut page = Drawing::new(size, colour)?;
            header(&mut page, count.as_deref());
            self.draw(&mut page, &entries, &plan, colour);
            self.put_down(context, key, page)?
        };
        let rows = &entries[usize::from(first)..];
        let mut links = self.turning();
        if let (Some(lead), Some(block)) = (entries.first(), plan.lead) {
            // Play is in the middle of the block, so the cover is a way to the
            // book of its own.
            let square = plan::art_side(size.down());
            let cover = Part::new(block.x, block.y, square, square);
            links.push(Drawing::link(size, cover, action_id(&lead.action)));
        }
        links.extend(
            entries
                .iter()
                .zip(plan.lead.iter().chain(&plan.rows))
                .map(|(entry, part)| Drawing::link(size, *part, action_id(&entry.action))),
        );
        self.held.links.clone_from(&links);
        self.held.links.retain(|link| {
            ![ActionId::PICTURE_TURNS, ActionId::PICTURE_KEEPS].contains(&link.action)
        });
        // What is over another has the tap, so the controls come after the
        // block they stand on.
        links.extend(get_links(size, rows.iter().zip(&plan.rows)));
        let mut on = |part, name: &str| links.push(Drawing::link(size, part, action_id(name)));
        on(Part::new(size.across - EDGE - 74, 0, 96, 100), NEW);
        if count.is_some() {
            // The next page, and from the last the one before.
            let next = if self.page + 1 < self.pages.len() {
                LIBRARY_NEXT
            } else {
                LIBRARY_BACK
            };
            on(Part::new(size.across - EDGE - 214, 0, 136, 100), next);
        }
        if let (Some(lead), Some(block)) = (entries.first(), plan.lead) {
            links.extend(self.lead_links(size, lead, block));
        }
        links.push(PictureLink {
            action: ActionId::PICTURE_HOLD,
            x: 0,
            y: 0,
            width: size.width,
            height: size.height,
        });
        let screen = ScreenBuilder::new("audiobook-library").places(Place::Audio);
        Some(
            self.under_held(screen)
                .full_bleed_picture(picture, 500)
                .picture_links(links)
                .page_turns(LIBRARY_BACK, LIBRARY_NEXT)
                .build(),
        )
    }

    /// The controls of the book across the top, where its block draws them.
    fn lead_links(&self, size: Room, lead: &Entry, block: Part) -> Vec<PictureLink> {
        let what = self.lead_block(lead);
        let controls = what.controls(lead_part(&what, block, size));
        let on = |part, name: &str| Drawing::link(size, part, action_id(name));
        let play = if lead.action == SAMPLE {
            SAMPLE
        } else {
            TOGGLE
        };
        let mut links = vec![on(controls.play, play)];
        if lead.place.is_some() {
            links.push(on(controls.back, BACK));
            links.push(on(controls.forward, FORWARD));
            links.extend((0..SEEK_STEPS).map(|step| on(controls.step(step), &seek_action(step))));
        }
        links
    }

    /// The page in the runtime's hands, if it was drawn from just this.
    pub(super) fn placed(&self, key: &str) -> Option<TilePicture> {
        self.shelf
            .placed
            .as_ref()
            .filter(|placed| placed.key == key)
            .map(|placed| placed.picture)
    }

    pub(super) fn put_down(
        &mut self,
        context: &mut Context,
        key: String,
        page: Drawing,
    ) -> Option<TilePicture> {
        let turning = page.turning();
        let picture = page.finish()?;
        let (width, height) = (picture.width(), picture.height());
        let (grey, rgb) = picture.into_planes();
        let picture = context.put_picture_shown(HANDLE, width, height, grey, rgb)?;
        self.shelf.placed = Some(Placed {
            key,
            picture,
            turning,
        });
        Some(picture)
    }

    /// What makes the page up now turn on a dark screen, and its covers stay.
    pub(super) fn turning(&self) -> Vec<PictureLink> {
        self.shelf
            .placed
            .as_ref()
            .map(|placed| placed.turning.clone())
            .unwrap_or_default()
    }

    /// Opens the covers of our own that a page shows, and closes the rest.
    pub(super) fn lend<'a>(&mut self, ids: impl Iterator<Item = &'a str>, colour: bool) {
        let mut before = std::mem::take(&mut self.shelf.lent);
        for id in ids {
            if self.shelf.art.contains_key(id) {
                continue;
            }
            let file = file_of(id);
            let lent = before.remove(file).or_else(|| cover_of_ours(id, colour));
            if let Some(cover) = lent {
                self.shelf.lent.insert(file.to_owned(), cover);
            }
        }
    }

    fn art_of(&self, id: &str) -> Option<&Cover> {
        self.shelf
            .art
            .get(id)
            .or_else(|| self.shelf.lent.get(file_of(id)))
    }

    /// The page of a classic, laid out in the interface's own type.
    pub(super) fn classic_screen(&self, nth: usize) -> Screen {
        let classic = &CLASSICS[nth];
        let mut screen = ScreenBuilder::new("audiobook-classic")
            .top_bar("Audiobooks")
            .owns_back(true)
            .heading(classic.title)
            .text(classic.author)
            .secondary(format!("Read by {}. {}.", classic.reader, length(classic)));
        let getting = self.getting.as_ref().filter(|getting| getting.nth == nth);
        if let Some(getting) = getting {
            if let Some(trouble) = &getting.trouble {
                screen = screen.text(trouble.advice);
            }
            screen = screen.transfer(
                "Downloaded",
                u64::from(getting.at),
                Some(u64::from(classic.bytes)),
            );
        }
        if getting.is_none_or(|getting| !getting.is_running()) {
            screen = screen.primary_button(GET, self.get_says(nth));
        }
        if getting.is_some() {
            screen = screen.button(STOP, "Stop and remove");
        }
        screen.build()
    }

    /// What the one button of a classic's page does.
    fn get_says(&self, nth: usize) -> String {
        let classic = &CLASSICS[nth];
        if self.has_file(classic.file) {
            "Play".to_owned()
        } else if self
            .getting
            .as_ref()
            .is_some_and(|getting| getting.nth == nth)
        {
            "Carry on".to_owned()
        } else {
            format!("Download, {}", size_on_disk(u64::from(classic.bytes)))
        }
    }

    /// The classics as rows, for the laid out library with nothing in it.
    pub(super) fn classic_rows(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let rows = CLASSICS.iter().enumerate().take(4).map(|(nth, classic)| {
            let entry = self.offer_entry(Offer::Classic(nth));
            (
                classic_action(nth),
                classic.title,
                entry.state,
                kobo_sdk::RowLead::from(Glyph::Headphones),
            )
        });
        screen.section("Free classics").rows(rows)
    }

    /// Up to four other classics, those after this one first.
    fn others(&self, nth: usize, most: usize) -> Vec<Entry> {
        self.offered()
            .into_iter()
            .filter(|offer| matches!(offer, Offer::Classic(other) if *other != nth))
            .cycle()
            .skip(nth)
            .take(CLASSICS.len())
            .fold(Vec::new(), |mut all: Vec<Offer>, offer| {
                if all.len() < most && !all.contains(&offer) {
                    all.push(offer);
                }
                all
            })
            .into_iter()
            .map(|offer| self.offer_entry(offer))
            .collect()
    }

    fn draw_classic(&self, page: &mut Drawing, nth: usize, others: &[Entry], at: &ClassicPlan) {
        let classic = &CLASSICS[nth];
        let colour = page.shows_colour();
        let getting = self.getting.as_ref().filter(|getting| getting.nth == nth);
        let read = format!("Read by {}, {}", classic.reader, length(classic));
        let what = NowPlaying {
            part: &read,
            ..self.classic_block(nth)
        };
        page.now_playing(at.lead, accent(colour), &what);
        if getting.is_some_and(Getting::is_running) {
            page.button(at.button, "Stop", 31, None);
        } else {
            page.button(at.button, &self.get_says(nth), 31, Some(accent(colour)));
        }
        if let (Some((said, done)), Some(line)) = (self.getting_says(nth), at.progress) {
            page.bar(Part { height: 8, ..line }, done, inks(colour));
            let trouble = getting.and_then(|getting| getting.trouble.as_ref());
            let said = trouble.map_or(said.as_str(), |trouble| trouble.advice);
            page.lines(
                (line.x, line.y + 24),
                said,
                Letters::Plain,
                29,
                (line.width, 38),
                2,
                if trouble.is_some() { BLACK } else { QUIET },
            );
        }
        head(page, at.head, "More free classics");
        for (entry, part) in others.iter().zip(&at.rows) {
            self.row(page, *part, entry, colour);
        }
    }

    /// A classic as its page leads with it. The words that are put together
    /// for the page are the page's to add.
    fn classic_block(&self, nth: usize) -> NowPlaying<'_> {
        let classic = &CLASSICS[nth];
        NowPlaying {
            art: self.jacket_of(classic.file),
            title: classic.title,
            author: classic.author,
            part: "",
            state: "",
            playing: None,
            place: None,
        }
    }

    /// The page of a classic: what it is, the one button there is until it is
    /// here, and others to choose from.
    pub(super) fn drawn_classic(&mut self, context: &mut Context) -> Option<Screen> {
        let Stage::Classic(nth) = self.stage else {
            return None;
        };
        if !self.draws_library(context) {
            return None;
        }
        let classic = &CLASSICS[nth];
        let size = context.page_room(true, true);
        let colour = context.panel_shows_colour();
        let getting = self.getting.as_ref().filter(|getting| getting.nth == nth);
        let runs = getting.is_some_and(Getting::is_running);
        let trouble = getting
            .and_then(|getting| getting.trouble.as_ref())
            .map(|trouble| trouble.advice);
        let progress = self.getting_says(nth);
        let says = self.get_says(nth);
        let square = plan::art_side(size.down());
        let top = CLASSIC_TOP + square + if progress.is_some() { COMING } else { 0 } + 24;
        let others = self.others(nth, plan::under(size, top));
        let files: Vec<String> = std::iter::once(classic.file.to_owned())
            .chain(others.iter().map(|entry| entry.id.clone()))
            .collect();
        self.lend(files.iter().map(String::as_str), colour);

        let mut page = Drawing::new(size, colour)?;
        let lead = Part::new(EDGE, CLASSIC_TOP, size.across - 2 * EDGE, square);
        let beside = self.classic_block(nth).controls(lead).play;
        let label = if runs { "Stop" } else { &says };
        let button = Part {
            width: (page.width(label, Letters::Plain, 31) + 88).clamp(200, beside.width),
            y: beside.y + beside.height - BUTTON,
            height: BUTTON,
            ..beside
        };
        let from = top + HEAD;
        let each = plan::shared(size.down() - from - 12, others.len());
        let at = ClassicPlan {
            lead,
            button,
            progress: progress.is_some().then(|| {
                Part::new(
                    EDGE,
                    CLASSIC_TOP + square + 36,
                    size.across - 2 * EDGE,
                    COMING - 36,
                )
            }),
            head: top,
            rows: plan::rows(size.across, from, others.len(), each).collect(),
        };
        let key = format!("{size:?}{colour}{nth}{runs}{trouble:?}{says}{progress:?}{others:?}");
        let picture = if let Some(picture) = self.placed(&key) {
            picture
        } else {
            self.draw_classic(&mut page, nth, &others, &at);
            self.put_down(context, key, page)?
        };
        let mut links = self.turning();
        links.extend(
            others
                .iter()
                .zip(&at.rows)
                .map(|(entry, part)| Drawing::link(size, *part, action_id(&entry.action))),
        );
        links.extend(get_links(size, others.iter().zip(&at.rows)));
        let does = if runs { STOP } else { GET };
        links.push(Drawing::link(size, button, action_id(does)));
        Some(
            ScreenBuilder::new("audiobook-classic")
                .top_bar("Free classics")
                .owns_back(true)
                .places(Place::Audio)
                .full_bleed_picture(picture, 500)
                .picture_links(links)
                .build(),
        )
    }

    /// Takes the page out of the runtime while something else is up.
    pub(super) fn put_away_library(&mut self, context: &mut Context) {
        if self.shelf.placed.take().is_some() {
            context.drop_picture(HANDLE);
        }
    }

    /// The book in hand as its block shows it, but for the two times, which
    /// are put together only to be drawn.
    fn lead_block<'a>(&'a self, entry: &'a Entry) -> NowPlaying<'a> {
        NowPlaying {
            art: self.jacket_of(&entry.id),
            title: &entry.title,
            author: &entry.author,
            part: &entry.chapter,
            state: &entry.state,
            playing: Some(entry.playing),
            place: entry.place.map(|(at, of)| Listened {
                read: thousandths(at, of),
                at: "",
                left: "",
            }),
        }
    }

    /// The cover of a book, or its name on paper where it has none.
    pub(super) fn jacket_of(&self, id: &str) -> Jacket<'_> {
        self.art_of(id).map_or(Jacket::Lettered(WHITE), |cover| {
            Jacket::Whole(Art {
                width: cover.width,
                height: cover.height,
                grey: &cover.grey,
                colour: cover.colour.as_deref(),
            })
        })
    }

    fn draw(&self, page: &mut Drawing, entries: &[Entry], plan: &plan::Plan, colour: bool) {
        let mut rows = entries;
        if let (Some(block), Some((lead, rest))) = (plan.lead, entries.split_first()) {
            let (at, left) = lead.place.map(times).unwrap_or_default();
            let mut what = self.lead_block(lead);
            if let Some(place) = &mut what.place {
                (place.at, place.left) = (&at, &left);
            }
            let size = page.room();
            page.now_playing(lead_part(&what, block, size), accent(colour), &what);
            rows = rest;
        }
        for (entry, part) in rows.iter().zip(&plan.rows) {
            self.row(page, *part, entry, colour);
        }
        if let Some(y) = plan.head {
            head(page, y, "Free from LibriVox");
        }
        if let Some(y) = plan.guide {
            guide(page, y);
        }
    }

    /// One book of a list: a small cover, what it is, and at the end what
    /// there is to know or to do about it.
    fn row(&self, page: &mut Drawing, part: Part, entry: &Entry, colour: bool) {
        page.rule((part.x, part.y), part.width);
        let middle = part.y + part.height / 2;
        let thumb = Part::new(part.x, middle - THUMB / 2, THUMB, THUMB);
        self.thumb(page, thumb, &entry.id);
        let right = part.x + part.width;
        let end = match entry.get {
            Get::Here => page.words_to(
                (right, middle - 16),
                &entry.state,
                Letters::Plain,
                27,
                QUIET,
            ),
            Get::Button(_) => {
                let button = get_part(part);
                page.button(button, "Get", 29, None);
                button.x
            }
            Get::Resume(_) => {
                let button = resume_part(part);
                page.button(button, &entry.state, 27, None);
                button.x
            }
            Get::Coming => {
                let line = Part::new(right - RESUME_WIDE, middle + 20, RESUME_WIDE, 6);
                page.bar(line, entry.read.unwrap_or(0), inks(colour));
                page.words(
                    (line.x, middle - 26),
                    &entry.state,
                    Letters::Plain,
                    27,
                    QUIET,
                );
                line.x
            }
        };
        let x = part.x + THUMB + 28;
        let room = end - 28 - x;
        let lines = page
            .count(&entry.title, Letters::Title, 34, room)
            .clamp(1, 2);
        // From the top of the first capitals to the last baseline, which is
        // what looks to be in the middle and not the lines they stand in.
        let last = if entry.author.is_empty() { -1 } else { 34 };
        let y = middle - (16 + lines * 41 + last) / 2;
        let y = page.lines(
            (x, y),
            &entry.title,
            Letters::Title,
            34,
            (room, 41),
            2,
            BLACK,
        );
        let author = page.shortened(&entry.author, Letters::Plain, 27, room);
        page.words((x, y + 8), &author, Letters::Plain, 27, QUIET);
    }

    /// A cover as small as a row has it. Letters would be too small to read
    /// there, and the name is beside it, so one without a cover has the mark
    /// its tile has.
    fn thumb(&self, page: &mut Drawing, part: Part, id: &str) {
        if self.art_of(id).is_none() {
            page.frame(part, 2, [170; 3]);
            let mark = part.width * 45 / 100;
            let aside = (part.width - mark) / 2;
            page.glyph(
                (part.x + aside, part.y + aside),
                Glyph::Headphones,
                mark,
                [119; 3],
            );
            return;
        }
        self.cover_in(page, part, id, ("", ""));
    }

    /// The whole of a cover, whatever its shape, in the middle of `part`.
    pub(super) fn cover_in(
        &self,
        page: &mut Drawing,
        part: Part,
        id: &str,
        (title, author): (&str, &str),
    ) {
        let jacket = self.jacket_of(id);
        let (wide, tall) = match &jacket {
            Jacket::Whole(art) => (art.width.max(1), art.height.max(1)),
            _ => (1, 1),
        };
        let of = |length: u32| {
            let length = i64::from(part.width) * i64::from(length) / i64::from(wide.max(tall));
            i32::try_from(length).unwrap_or(part.width)
        };
        let (wide, tall) = (of(wide), of(tall));
        let part = Part::new(
            part.x + (part.width - wide) / 2,
            part.y + (part.height - tall) / 2,
            wide,
            tall,
        );
        page.jacket(part, jacket, title, author);
    }

    /// The cover kept of a book on the reader, by whatever name it is known.
    pub(super) fn art_kept(&self, id: &str) -> Option<&Cover> {
        self.shelf
            .art
            .iter()
            .find(|(kept, _)| super::same_book(kept, id))
            .map(|(_, cover)| cover)
    }
}

/// Where everything on the page of a classic is.
struct ClassicPlan {
    lead: Part,
    button: Part,
    /// How a download goes, once there is one.
    progress: Option<Part>,
    head: i32,
    rows: Vec<Part>,
}

/// The top of a classic's page, under the bar with the way back.
const CLASSIC_TOP: i32 = 28;
/// What a download takes under the cover.
const COMING: i32 = 140;
/// As wide as what a row says of a download on its way or stopped.
const RESUME_WIDE: i32 = 236;

/// The block of the book in hand, which is only as tall as it needs to be: one
/// never opened has nothing under its cover.
fn lead_part(what: &NowPlaying, block: Part, size: Room) -> Part {
    Part {
        height: what.height(plan::art_side(size.down())),
        ..block
    }
}

const fn get_part(row: Part) -> Part {
    let middle = row.y + row.height / 2;
    Part::new(
        row.x + row.width - GET_WIDE,
        middle - GET_TALL / 2,
        GET_WIDE,
        GET_TALL,
    )
}

const fn resume_part(row: Part) -> Part {
    let part = get_part(row);
    Part::new(
        part.x + GET_WIDE - RESUME_WIDE,
        part.y,
        RESUME_WIDE,
        GET_TALL,
    )
}

/// The buttons at the ends of rows, a little larger to a finger than they
/// look.
fn get_links<'a>(
    size: Room,
    rows: impl Iterator<Item = (&'a Entry, &'a Part)>,
) -> Vec<PictureLink> {
    rows.filter_map(|(entry, row)| {
        let (nth, part) = match entry.get {
            Get::Button(nth) => (nth, get_part(*row)),
            Get::Resume(nth) => (nth, resume_part(*row)),
            Get::Here | Get::Coming => return None,
        };
        let part = Part::new(part.x - 16, row.y, part.width + 32, row.height);
        Some(Drawing::link(size, part, action_id(&get_action(nth))))
    })
    .collect()
}

/// The name of the page, how far through it is when it has more than one, and
/// the way to add to it.
fn header(page: &mut Drawing, count: Option<&str>) {
    page.words((EDGE, 12), "Audio", Letters::Title, 56, BLACK);
    let right = page.across() - EDGE;
    page.glyph((right - 52, 24), Glyph::Plus, 52, BLACK);
    if let Some(count) = count {
        page.words_to((right - 92, 34), count, Letters::Plain, 27, QUIET);
    }
}

/// What the rows under it are.
fn head(page: &mut Drawing, y: i32, words: &str) {
    page.words((EDGE, y + 22), words, Letters::Plain, 29, BLACK);
}

/// The tones of a line that says how much of something there is.
fn inks(colour: bool) -> Inks {
    Inks {
        bar: accent(colour),
        rest: [204; 3],
        ..Inks::on(WHITE)
    }
}

/// How long one of ours is, which is known without opening it.
fn known_length(id: &str) -> String {
    let file = file_of(id);
    if file == FREE.file {
        return FREE.length.to_owned();
    }
    CLASSICS
        .iter()
        .find(|classic| classic.file == file)
        .map(length)
        .unwrap_or_default()
}

/// The store keys of covers start with this.
const ART: &str = "art-";

fn art_key(id: &str) -> String {
    format!("{ART}{:08x}", action_id(id).0)
}

/// The cover of one of ours, which comes with the application, as it is.
pub fn cover_of_ours(id: &str, colour: bool) -> Option<Cover> {
    let picture = kobo_image::decode_for_panel(ours(id)?.1, colour).ok()?;
    let (width, height) = (picture.width(), picture.height());
    let (grey, colour) = picture.into_planes();
    Some(Cover {
        width,
        height,
        grey,
        colour,
    })
}

/// A cover as large as any panel shows it, and the picture it was cut from.
fn cover(bytes: &[u8], colour: bool) -> Option<(Cover, kobo_image::Picture)> {
    let picture = kobo_image::decode_for_panel(bytes, colour).ok()?;
    if picture.width().min(picture.height()) < 96 {
        return None;
    }
    let fitted = picture.fit(ART_SIDE, ART_SIDE).ok()?;
    let (width, height) = (fitted.width(), fitted.height());
    let (grey, colour) = fitted.into_planes();
    let cover = Cover {
        width,
        height,
        grey,
        colour,
    };
    Some((cover, picture))
}

/// What to keep of a cover: the file it came as, or a smaller one when that
/// is more than one entry in the store holds.
fn to_keep(bytes: &[u8], picture: &kobo_image::Picture) -> Option<Vec<u8>> {
    if bytes.len() <= kobo_sdk::MAX_STORE_VALUE {
        return Some(bytes.to_vec());
    }
    [420, 320, 240].into_iter().find_map(|side| {
        let small = picture.fit(side, side).ok()?;
        let (width, height) = (small.width(), small.height());
        let made = match small.colour() {
            Some(rgb) => kobo_image::encode_png_rgb(width, height, rgb),
            None => kobo_image::encode_png_grey(width, height, small.grey()),
        };
        made.ok()
            .filter(|made| made.len() <= kobo_sdk::MAX_STORE_VALUE)
    })
}

pub fn seek_action(step: i32) -> String {
    format!("lead-seek-{step}")
}

pub fn thousandths(at: u32, of: u32) -> u16 {
    u16::try_from(u64::from(at) * 1000 / u64::from(of.max(1))).unwrap_or(1000)
}

/// How far in a book is and how much of it is left.
fn times((at, of): (u32, u32)) -> (String, String) {
    (clock(at), format!("{} left", span(of.saturating_sub(at))))
}

/// How to put books of one's own on the reader.
pub const GUIDE: &str = "Open the Cobalt app on your computer, choose Send to Kobo and drop in an \
                         MP3, M4B, OGG, Opus, FLAC or WAV file. It arrives over Wi-Fi.";

fn guide(page: &mut Drawing, y: i32) {
    let room = page.across() - 2 * EDGE;
    page.rule((EDGE, y), room);
    let title = "Add your own audiobooks";
    page.words((EDGE, y + 20), title, Letters::Title, 34, BLACK);
    page.lines(
        (EDGE, y + 68),
        GUIDE,
        Letters::Plain,
        27,
        (room.min(1100), 36),
        2,
        QUIET,
    );
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
