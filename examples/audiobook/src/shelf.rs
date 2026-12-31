//! The library as one drawn page: the book in hand across the top with how
//! much of it is left, and the others under it.
//!
//! Drawn to stand beside the pages of Books, whose places are along its
//! foot, so listening is one more place to be and not somewhere else. An
//! owner who reads at a large text size, or holds the reader sideways, has
//! the laid out library in `main` instead, and so does every screen that has
//! something to say about the listing.

use super::classics::{classic_action, file_of, length, ours, Getting, CLASSICS, FREE, GET, STOP};
use super::{
    action_id, play_action, size_on_disk, span, Audiobook, Book, Stage, LIBRARY_BACK, LIBRARY_NEXT,
    NEW, NOW_PLAYING, SAMPLE,
};
use kobo_sdk::audio::clock;
use kobo_sdk::{
    grounds, Accent, ActionId, Art, BookCell, Context, Drawing, Glyph, Ground, Inks, Jacket,
    Letters, Listened, NowPlaying, Part, PictureHandle, PictureLink, Room, Screen, ScreenBuilder,
    Stand, TilePicture, SEEK_STEPS,
};
use std::collections::BTreeMap;

const HANDLE: PictureHandle = PictureHandle(90);
/// Books on the first page, the one across its top among them, and on every
/// page after it.
/// The least a cover and its name take across a page.
const CELL: i32 = 480;
/// The least they take down the first page, and down the later ones.
const FIRST_ROW: i32 = 330;
const LATER_ROW: i32 = 420;
/// The most of a page the book across its top has.
const LEAD: i32 = 700;

/// How many books go across a page, down the first one under the book across
/// its top, and down the later ones.
fn grid(room: Room) -> (i32, i32, i32) {
    let down = room.down();
    (
        Room::fit(room.across, CELL, 2),
        Room::fit(down - lead_of(down), FIRST_ROW, 2),
        Room::fit(down, LATER_ROW, 3),
    )
}

fn lead_of(down: i32) -> i32 {
    (down * 620 / 1306).min(LEAD)
}

fn whole(count: i32) -> usize {
    usize::try_from(count).unwrap_or(1)
}

/// Books on a page after the first that has the guide under them.
fn guided_most(room: Room) -> usize {
    let (columns, _, rows) = grid(room);
    whole(columns * (rows - 1))
}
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
/// The places of Books, in its own order.
const PLACES: [(&str, &str, Glyph); 5] = [
    ("reading-home", "Reading", Glyph::Book),
    ("shelf-library", "Library", Glyph::Books),
    ("shelf-articles", "Articles", Glyph::News),
    ("shelf-recent", "Recent", Glyph::Clock),
    ("shelf-audio", "Audio", Glyph::Headphones),
];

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

/// One book as the page says it.
#[derive(Debug)]
struct Entry {
    id: String,
    title: String,
    author: String,
    state: String,
    /// How far in, of a thousand, in one that is on the go.
    read: Option<u16>,
    action: String,
    /// Where it is, of how long, in one that has been opened, and the
    /// chapter that is.
    place: Option<(u32, u32)>,
    chapter: String,
    playing: bool,
}

/// Puts the places of Books along the foot of a screen.
pub fn with_places(screen: ScreenBuilder) -> ScreenBuilder {
    screen.nav_bar_marked(PLACES.len() - 1, PLACES)
}

/// The place in Books a tap names, if it is one of those and not this.
pub fn place_of_books(action: kobo_sdk::ActionId) -> Option<&'static str> {
    PLACES[..PLACES.len() - 1]
        .iter()
        .map(|(name, ..)| *name)
        .find(|name| action == action_id(name))
}

/// `order` a page at a time. The last page leaves room for the guide under
/// it, unless the first has it because the reader has `nothing` yet.
pub fn pages(room: Room, order: &[usize], nothing: bool) -> Vec<Vec<usize>> {
    let (columns, first, later) = grid(room);
    // With the guide under them there are two rows, however tall the page.
    let first = if nothing { 2 } else { first };
    let most = 1 + whole(columns * first);
    let guided = guided_most(room);
    let (first, rest) = order.split_at(order.len().min(most));
    let mut pages: Vec<Vec<usize>> = std::iter::once(first)
        .chain(rest.chunks(whole(columns * later)))
        .filter(|page| !page.is_empty())
        .map(<[usize]>::to_vec)
        .collect();
    if pages.len() > 1 && !nothing {
        let last = pages.last_mut().expect("more than one page");
        if last.len() > guided {
            let over = last.split_off(guided);
            pages.push(over);
        }
    }
    pages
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
        let (state, read) = match self.getting_says(nth) {
            Some((said, done)) => (said, Some(done)),
            None => (
                format!("Download, {}", size_on_disk(u64::from(classic.bytes))),
                None,
            ),
        };
        Entry {
            id: classic.file.to_owned(),
            title: classic.title.to_owned(),
            author: classic.author.to_owned(),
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
        let mut author = kept.map(|kept| kept.author.clone()).unwrap_or_default();
        if let Some((ours, _)) = ours(&book.id).filter(|_| author.is_empty()) {
            ours.clone_into(&mut author);
        }
        Entry {
            id: book.id.clone(),
            title: self.title_of(book),
            author,
            action: if status.is_some() {
                NOW_PLAYING.to_owned()
            } else {
                play_action(index)
            },
            state: status.unwrap_or_else(|| Self::state_of(book, kept)),
            read: place
                .filter(|(at, _)| *at > 0)
                .filter(|_| !kept.is_some_and(|kept| kept.finished))
                .map(|(at, of)| thousandths(at, of)),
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

    /// The controls of the book across the top. Says whether `action` was
    /// one of them.
    pub(super) fn on_lead_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let step = (0..SEEK_STEPS).find(|step| action == action_id(&seek_action(*step)));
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
                    let of = player.duration();
                    let at = of * u32::try_from(step * 2 + 1).unwrap_or(1)
                        / u32::try_from(SEEK_STEPS * 2).unwrap_or(1);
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
        let nothing = books.is_empty();
        let size = context.page_room(false, true);
        let offered = self.offered();
        let entry = |&index: &usize| match books.get(index) {
            Some(book) => Some(self.entry(index, book)),
            None => Some(self.offer_entry(*offered.get(index - books.len())?)),
        };
        let page = self.pages.get(self.page)?;
        let entries: Vec<Entry> = page.iter().filter_map(entry).collect();
        // Under the first page of a reader with nothing on it, and under the
        // last of one with something.
        let guided = if nothing {
            self.page == 0
        } else {
            self.page > 0 && self.page + 1 == self.pages.len() && entries.len() <= guided_most(size)
        };
        if entries.is_empty() {
            return None;
        }
        // Where the page says the book playing is, to be told from where it
        // is by the next reading.
        self.shelf.said = entries
            .iter()
            .find(|entry| entry.playing)
            .and_then(|entry| Some((entry.id.clone(), entry.place?.0)));
        let colour = context.panel_shows_colour();
        let first = self.page == 0;
        self.lend(entries.iter().map(|entry| entry.id.as_str()), colour);
        let art: Vec<bool> = entries
            .iter()
            .map(|entry| self.shelf.art.contains_key(&entry.id))
            .collect();
        let key = format!("{size:?}{colour}{first}{guided}{art:?}{entries:?}");
        let mut parts = places(size, entries.len(), first, guided);
        if nothing && !first && entries.len() <= guided_most(size) {
            // Nothing goes under these, so they have the page.
            let rows = grid(size).2;
            for part in &mut parts {
                part.height = part.height * rows / (rows - 1);
                part.y = part.y * rows / (rows - 1);
            }
        }
        let placed = self
            .shelf
            .placed
            .as_ref()
            .filter(|placed| placed.key == key)
            .map(|placed| placed.picture);
        let picture = if let Some(picture) = placed {
            picture
        } else {
            let mut page = Drawing::new(size, colour)?;
            self.draw(&mut page, &entries, &parts, (first, guided), colour);
            self.put_down(context, key, page)?
        };
        let mut links = self.turning();
        links.extend(
            entries
                .iter()
                .zip(&parts)
                .map(|(entry, part)| Drawing::link(size, *part, action_id(&entry.action))),
        );
        self.held.links.clone_from(&links);
        self.held.links.retain(|link| {
            ![ActionId::PICTURE_TURNS, ActionId::PICTURE_KEEPS].contains(&link.action)
        });
        // What is over another has the tap, so the controls come after the
        // block they stand on.
        if let (Some(lead), true) = (entries.first(), first) {
            let controls = self
                .lead_block(lead, colour)
                .controls(size.across, parts[0].height);
            let mut on = |part, name: &str| links.push(Drawing::link(size, part, action_id(name)));
            let ours = lead.action == SAMPLE;
            on(controls.play, if ours { SAMPLE } else { TOGGLE });
            if lead.place.is_some() {
                on(controls.back, BACK);
                on(controls.forward, FORWARD);
                for step in 0..SEEK_STEPS {
                    on(controls.step(step), &seek_action(step));
                }
            }
        }
        links.push(PictureLink {
            action: ActionId::PICTURE_HOLD,
            x: 0,
            y: 0,
            width: size.width,
            height: size.height,
        });
        let screen = ScreenBuilder::new("audiobook-library")
            .top_bar("Audiobooks")
            .top_bar_glyph(NEW, "Create", Glyph::Plus);
        let screen = self.under_held(with_places(screen));
        Some(
            screen
                .full_bleed_picture(picture, 500)
                .picture_links(links)
                .page_turns(LIBRARY_BACK, LIBRARY_NEXT)
                .build()
                .with_reading(true)
                .with_auto_hidden_top_bar(true),
        )
    }

    fn put_down(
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
    fn turning(&self) -> Vec<PictureLink> {
        self.shelf
            .placed
            .as_ref()
            .map(|placed| placed.turning.clone())
            .unwrap_or_default()
    }

    /// Opens the covers of our own that a page shows, and closes the rest.
    fn lend<'a>(&mut self, ids: impl Iterator<Item = &'a str>, colour: bool) {
        let mut before = std::mem::take(&mut self.shelf.lent);
        for id in ids {
            if self.shelf.art.contains_key(id) {
                continue;
            }
            let file = file_of(id);
            let lent = before.remove(file).or_else(|| lent(ours(id)?.1, colour));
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

    fn draw_classic(
        &self,
        page: &mut Drawing,
        nth: usize,
        others: &[Entry],
        parts: &[Part],
        button: Part,
    ) {
        let classic = &CLASSICS[nth];
        let colour = page.shows_colour();
        let getting = self.getting.as_ref().filter(|getting| getting.nth == nth);
        let runs = getting.is_some_and(Getting::is_running);
        let trouble = getting.and_then(|getting| getting.trouble.as_ref());
        let y = button.y;
        let columns = whole(Room::fit(page.across(), CELL, 2));
        let mut shades = self.shades(
            std::iter::once((classic.file, Ground::Dark)).chain(others.iter().enumerate().map(
                |(place, entry)| {
                    // In grey, a chequer, as on the page they came from.
                    let ground = if colour || (place % columns + place / columns) % 2 == 1 {
                        Ground::Pale
                    } else {
                        Ground::Tint
                    };
                    (entry.id.as_str(), ground)
                },
            )),
            parts,
            colour,
        );
        let lead = shades.remove(0);
        let jacket = self.jacket_of(classic.file, true, colour);
        let (reader, time) = (format!("Read by {}", classic.reader), length(classic));
        page.now_playing(
            parts[0].height,
            lead,
            &NowPlaying {
                art: jacket,
                title: classic.title,
                author: classic.author,
                part: &reader,
                state: &time,
                playing: None,
                place: None,
            },
        );
        let ink = Inks::on([255; 3]);
        if let Some((said, done)) = self.getting_says(nth) {
            let room = button.x - PAD - 48;
            if let Some(trouble) = trouble {
                page.lines(
                    (PAD, y - 12),
                    trouble.advice,
                    Letters::Plain,
                    30,
                    (room, 40),
                    2,
                    ink.title,
                );
            } else {
                page.words((PAD, y + 8), &said, Letters::Plain, 34, ink.title);
            }
            page.bar(Part::new(PAD, y + button.height - 28, room, 12), done, ink);
        }
        let solid = if colour {
            Accent::Cobalt.shades().strong
        } else {
            [0; 3]
        };
        if runs {
            page.button(button, "Stop", 36, None);
        } else {
            page.button(button, &self.get_says(nth), 36, Some(solid));
        }
        for ((entry, part), shade) in others.iter().zip(&parts[1..]).zip(shades) {
            page.book(*part, shade, 32, 28, self.cell(entry, colour));
        }
    }

    /// The page of a classic: the block a book has once it plays, the one
    /// button there is until then, and others to choose from.
    pub(super) fn drawn_classic(&mut self, context: &mut Context) -> Option<Screen> {
        const BUTTON: i32 = 116;
        let Stage::Classic(nth) = self.stage else {
            return None;
        };
        if !self.draws_library(context) {
            return None;
        }
        let classic = &CLASSICS[nth];
        let size = context.page_room(true, true);
        let colour = context.panel_shows_colour();
        let columns = grid(size).0;
        let others = self.others(nth, whole(columns * 2));
        let files: Vec<String> = std::iter::once(classic.file.to_owned())
            .chain(others.iter().map(|entry| entry.id.clone()))
            .collect();
        self.lend(files.iter().map(String::as_str), colour);

        let height = size.down();
        let top = (height * 40 / 100).min(LEAD);
        let row = 250;
        let from = top + row;
        let half = size.across / columns;
        let each = (height - from) / 2;
        let mut parts = vec![Part::new(0, 0, size.across, top)];
        for nth in 0..i32::try_from(others.len()).unwrap_or(0) {
            parts.push(Part::new(
                nth % columns * half,
                from + nth / columns * each,
                half,
                each,
            ));
        }
        let getting = self.getting.as_ref().filter(|getting| getting.nth == nth);
        let runs = getting.is_some_and(Getting::is_running);
        let trouble = getting
            .and_then(|getting| getting.trouble.as_ref())
            .map(|trouble| trouble.advice);
        let says = self.get_says(nth);
        let progress = self.getting_says(nth);
        let y = top + (row - BUTTON) / 2;
        // With a download on the go the line that says so has the left, and
        // what can be done about it the right.
        let button = if getting.is_some() {
            Part::new(size.across - PAD - 300, y, 300, BUTTON)
        } else {
            Part::new(PAD, y, size.across - 2 * PAD, BUTTON)
        };
        let key = format!("{size:?}{colour}{nth}{runs}{trouble:?}{says}{progress:?}{others:?}");
        let placed = self
            .shelf
            .placed
            .as_ref()
            .filter(|placed| placed.key == key)
            .map(|placed| placed.picture);
        let picture = if let Some(picture) = placed {
            picture
        } else {
            let mut page = Drawing::new(size, colour)?;
            self.draw_classic(&mut page, nth, &others, &parts, button);
            self.put_down(context, key, page)?
        };
        let mut links = self.turning();
        links.extend(
            others
                .iter()
                .zip(&parts[1..])
                .map(|(entry, part)| Drawing::link(size, *part, action_id(&entry.action))),
        );
        let does = if runs { STOP } else { GET };
        links.push(Drawing::link(size, button, action_id(does)));
        Some(
            with_places(
                ScreenBuilder::new("audiobook-classic")
                    .top_bar("Free classics")
                    .owns_back(true),
            )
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

    /// The book across the top as its block shows it.
    fn lead_block<'a>(&'a self, entry: &'a Entry, colour: bool) -> NowPlaying<'a> {
        NowPlaying {
            art: self.jacket_of(&entry.id, true, colour),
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

    fn jacket_of(&self, id: &str, lead: bool, colour: bool) -> Jacket<'_> {
        const GREYS: [u8; 4] = [68, 204, 238, 34];
        match self.art_of(id) {
            Some(cover) => Jacket::Whole(Art {
                width: cover.width,
                height: cover.height,
                grey: &cover.grey,
                colour: cover.colour.as_deref(),
            }),
            // Paper and ink, on whatever colour is behind it.
            None if colour && lead => Jacket::Lettered([255; 3]),
            None if colour => Jacket::Lettered([34; 3]),
            None => Jacket::Lettered([GREYS[action_id(id).0 as usize % GREYS.len()]; 3]),
        }
    }

    fn cell<'a>(&'a self, entry: &'a Entry, colour: bool) -> BookCell<'a> {
        BookCell {
            jacket: self.jacket_of(&entry.id, false, colour),
            title: &entry.title,
            author: &entry.author,
            state: &entry.state,
            read: entry.read,
        }
    }

    /// What stands behind each of the books on a page.
    fn shades<'a>(
        &self,
        books: impl Iterator<Item = (&'a str, Ground)>,
        parts: &[Part],
        colour: bool,
    ) -> Vec<[u8; 3]> {
        let stands: Vec<Stand> = books
            .zip(parts)
            .map(|((id, ground), part)| Stand {
                part: *part,
                ground,
                own: self
                    .art_of(id)
                    .and_then(|cover| Accent::nearest(cover.colour.as_deref()?)),
                // One that comes with the application is the same book, and
                // the same colour, before it is on the reader and after.
                seed: action_id(file_of(id)).0,
            })
            .collect();
        grounds(colour, &stands)
    }

    fn draw(
        &self,
        page: &mut Drawing,
        entries: &[Entry],
        parts: &[Part],
        (first, guided): (bool, bool),
        colour: bool,
    ) {
        let columns = whole(Room::fit(page.across(), CELL, 2));
        let grounds = entries.iter().enumerate().map(|(nth, entry)| {
            let place = if first { nth.saturating_sub(1) } else { nth };
            // A chequer in grey, so four books that are all lettered are
            // four things. Colour tells them apart, and says which are on
            // the go.
            let ground = match (colour, (place % columns + place / columns) % 2 == 0) {
                _ if first && nth == 0 => Ground::Dark,
                (true, _) if entry.read.is_some() => Ground::Tint,
                (true, _) | (false, false) => Ground::Pale,
                (false, true) => Ground::Tint,
            };
            (entry.id.as_str(), ground)
        });
        let shades = self.shades(grounds, parts, colour);
        for (nth, ((entry, part), ground)) in entries.iter().zip(parts).zip(shades).enumerate() {
            if first && nth == 0 {
                let (at, left) = entry.place.map(times).unwrap_or_default();
                let mut what = self.lead_block(entry, colour);
                if let Some(place) = &mut what.place {
                    (place.at, place.left) = (&at, &left);
                }
                page.now_playing(part.height, ground, &what);
                continue;
            }
            page.book(*part, ground, 34, 32, self.cell(entry, colour));
        }
        if guided {
            let under = parts.iter().map(|part| part.y + part.height).max();
            guide(page, under.unwrap_or(0));
        }
    }
}

/// The store keys of covers start with this.
const ART: &str = "art-";

fn art_key(id: &str) -> String {
    format!("{ART}{:08x}", action_id(id).0)
}

/// A cover that comes with the application, as it is.
fn lent(bytes: &[u8], colour: bool) -> Option<Cover> {
    let picture = kobo_image::decode_for_panel(bytes, colour).ok()?;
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

fn seek_action(step: i32) -> String {
    format!("lead-seek-{step}")
}

fn thousandths(at: u32, of: u32) -> u16 {
    u16::try_from(u64::from(at) * 1000 / u64::from(of.max(1))).unwrap_or(1000)
}

/// How far in a book is and how much of it is left.
fn times((at, of): (u32, u32)) -> (String, String) {
    (clock(at), format!("{} left", span(of.saturating_sub(at))))
}

/// How to put books of one's own on the reader.
pub const GUIDE: &str = "Open the Cobalt app on your computer, choose Send to Kobo and drop in an \
                         MP3, M4B, OGG, Opus, FLAC or WAV file. It arrives over Wi-Fi.";

fn guide(page: &mut Drawing, top: i32) {
    let ink = Inks::on([255; 3]).title;
    let y = top + 40;
    let title = "Add your own audiobooks";
    page.words((PAD, y), title, Letters::Title, 46, ink);
    let room = (page.across() - 2 * PAD, 48);
    page.lines((PAD, y + 80), GUIDE, Letters::Plain, 34, room, 4, ink);
}

/// From the edge of the page to the guide's words, as the block above has it.
const PAD: i32 = 52;

/// Where each of `count` books goes on a page this tall, with room for the
/// guide under them when it is `guided`.
fn places(room: Room, count: usize, first: bool, guided: bool) -> Vec<Part> {
    let height = room.down();
    let (columns, rows, later) = grid(room);
    let half = room.across / columns;
    let top = match (first, guided) {
        (true, true) => (height * 460 / 1306).min(LEAD),
        (true, false) => lead_of(height),
        _ => 0,
    };
    let mut parts = Vec::new();
    if first {
        parts.push(Part::new(0, 0, room.across, top));
    }
    let each = match (first, guided) {
        (true, true) => height * 270 / 1306,
        (true, false) => (height - top) / rows,
        _ => height / later,
    };
    for nth in 0..i32::try_from(count - parts.len()).unwrap_or(0) {
        parts.push(Part::new(
            nth % columns * half,
            top + nth / columns * each,
            half,
            each,
        ));
    }
    parts
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
