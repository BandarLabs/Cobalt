//! The covers: small ones beside the books of a list or on the tiles of a
//! grid, and a larger one on the book's own screen.
//!
//! Browsing has to feel quick on a slow panel and a slow link, so a cover goes
//! through three places before it costs a download:
//!
//! 1. the pictures held in the runtime, for what is on screen and the page
//!    after it, so turning a page shows covers at once;
//! 2. the runtime's own cache (`store().cache`), which keeps the downloaded
//!    JPEGs across restarts and drops the oldest when it is full;
//! 3. the server, one cover at a time, nearest rows first.
//!
//! Until a cover is there, a card with the book's title and author stands in
//! for it, so a row or a tile is never an empty box. A book whose cover the
//! server will not give keeps its card.

use crate::api;
use kobo_sdk::{
    cache_key, Context, Glyph, PictureHandle, RowLead, StoreResult, TaskId, TilePicture,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The first handle used for list covers. The reader numbers its own from 1000.
const FIRST_HANDLE: u32 = 3000;
/// The handle of the one large cover.
const COVER_HANDLE: u32 = 3100;
/// The box the large cover is fitted into.
const COVER_WIDE: u32 = 360;
const COVER_HIGH: u32 = 540;
/// The biggest thumbnail worth keeping in the runtime's cache.
const MOST_CACHED: usize = 200 * 1024;

/// How the books are laid out, which decides how big a cover is wanted.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Shape {
    #[default]
    List,
    Grid,
}

impl Shape {
    /// The box a cover is fitted into.
    const fn fit(self) -> (u32, u32) {
        match self {
            Self::List => (128, 128),
            Self::Grid => (300, 450),
        }
    }

    /// The size of the card that stands in for a cover.
    pub(crate) const fn card(self) -> (u32, u32) {
        match self {
            Self::List => (96, 128),
            Self::Grid => (300, 450),
        }
    }

    /// The most pictures held at once: two pages' worth and a little over.
    pub(crate) const fn most(self) -> u32 {
        match self {
            Self::List => 40,
            Self::Grid => 14,
        }
    }
}

#[derive(Clone, Copy)]
struct Held {
    handle: PictureHandle,
    picture: TilePicture,
    /// The cover itself, not the card standing in for it.
    real: bool,
}

#[derive(Default)]
pub struct Thumbs {
    shape: Shape,
    pictures: BTreeMap<u64, Held>,
    /// What is wanted, in the order the rows appear, the next page last.
    wanted: VecDeque<u64>,
    /// What is on screen or one page away: the pictures not to throw out.
    keep: BTreeSet<u64>,
    /// Ids the server would not give a cover for this session.
    failed: BTreeSet<u64>,
    /// A fetch from the server in flight.
    task: Option<(TaskId, Kind)>,
    /// A look in the runtime's cache in flight.
    probing: Option<Kind>,
    cover: Option<(u64, PictureHandle, TilePicture)>,
    /// The cover being waited for, and where it is wanted from next.
    cover_wanted: Option<u64>,
    /// Which server these pictures came from; another server's are dropped.
    server: String,
    /// The runtime had no free lane for a fetch, so nothing is asked again
    /// until a task finishes.
    parked: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Thumb(u64),
    Cover(u64),
}

/// A short, stable stand-in for the server's address, for cache keys.
pub fn digest(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

impl Thumbs {
    /// What leads a row: its cover, or its card, or the glyph. A handle
    /// nothing owns draws the glyph, so the text never shifts when a picture
    /// arrives.
    #[must_use]
    pub fn lead(&self, id: u64, fallback: Glyph) -> RowLead {
        let (wide, high) = self.shape.card();
        let picture = self
            .tile(id)
            .unwrap_or_else(|| TilePicture::new(PictureHandle(u32::MAX), wide, high));
        RowLead::Picture(picture, fallback)
    }

    /// The picture for a tile: the cover, or the card standing in for it.
    #[must_use]
    pub fn tile(&self, id: u64) -> Option<TilePicture> {
        self.pictures.get(&id).map(|held| held.picture)
    }

    /// The large cover for this book, if it has arrived.
    #[must_use]
    pub fn cover(&self, id: u64) -> Option<TilePicture> {
        self.cover
            .as_ref()
            .filter(|(held, _, _)| *held == id)
            .map(|(_, _, picture)| *picture)
    }

    /// Changes between list and grid. The pictures held are the wrong size
    /// for the other, so they go; the cache still has the downloads.
    pub fn set_shape(&mut self, context: &mut Context, shape: Shape) {
        if self.shape != shape {
            self.clear(context);
            self.shape = shape;
        }
    }

    /// Says which books are on screen, with their titles and authors, and
    /// which are on the page after. Cards are made for any without a picture
    /// at once; covers are then fetched when `fetch` is set, the visible ones
    /// first. Returns whether a card was made, so the screen can be drawn
    /// again with it.
    pub fn show(
        &mut self,
        context: &mut Context,
        server: &str,
        fetch: bool,
        now: &[(u64, String, String)],
        ahead: &[u64],
    ) -> bool {
        self.bind(context, server);
        self.keep = now
            .iter()
            .map(|(id, _, _)| *id)
            .chain(ahead.iter().copied())
            .collect();
        let mut made = false;
        for (id, title, author) in now {
            if !self.pictures.contains_key(id) {
                made |= self.card(context, *id, title, author);
            }
        }
        self.wanted = if fetch {
            now.iter()
                .map(|(id, _, _)| *id)
                .chain(ahead.iter().copied())
                .filter(|id| !self.real(*id) && !self.failed.contains(id))
                .collect()
        } else {
            VecDeque::new()
        };
        self.next(context);
        made
    }

    fn real(&self, id: u64) -> bool {
        self.pictures.get(&id).is_some_and(|held| held.real)
    }

    /// Asks for the large cover of one book.
    pub fn want_cover(&mut self, context: &mut Context, server: &str, id: u64) {
        self.bind(context, server);
        if self.cover(id).is_some() {
            return;
        }
        self.cover_wanted = Some(id);
        self.next(context);
    }

    /// Lets go of the large cover, when its screen is left.
    pub fn drop_cover(&mut self, context: &mut Context) {
        self.cover_wanted = None;
        if let Some((_, handle, _)) = self.cover.take() {
            context.drop_picture(handle);
        }
        if let Some((task, Kind::Cover(_))) = self.task {
            context.cancel(task);
            self.task = None;
        }
        if matches!(self.probing, Some(Kind::Cover(_))) {
            self.probing = None;
        }
    }

    fn bind(&mut self, context: &mut Context, server: &str) {
        if self.server != server {
            self.clear(context);
            server.clone_into(&mut self.server);
        }
    }

    /// The cache key a book's cover is kept under.
    fn key(&self, id: u64) -> String {
        format!("t{:x}-{id}", digest(&self.server))
    }

    /// Whether a fetch is in flight for this task.
    #[must_use]
    pub fn owns(&self, task: TaskId) -> bool {
        self.task.is_some_and(|(held, _)| held == task)
    }

    /// Whether the runtime's cache answer under this key is one asked for here.
    #[must_use]
    pub fn owns_key(&self, key: &str) -> bool {
        match self.probing {
            Some(Kind::Thumb(id) | Kind::Cover(id)) => key == cache_key(self.key(id)),
            None => false,
        }
    }

    /// Starts the next look-up if nothing is running: the cover of the book
    /// on screen comes before the rows behind it.
    pub fn next(&mut self, context: &mut Context) {
        if self.task.is_some() || self.probing.is_some() || self.parked {
            return;
        }
        let kind = if let Some(id) = self.cover_wanted.take() {
            Kind::Cover(id)
        } else {
            let mut next = None;
            while let Some(id) = self.wanted.pop_front() {
                if !self.real(id) && !self.failed.contains(&id) {
                    next = Some(Kind::Thumb(id));
                    break;
                }
            }
            let Some(kind) = next else { return };
            kind
        };
        let (Kind::Thumb(id) | Kind::Cover(id)) = kind;
        context.store().load_cached(self.key(id));
        self.probing = Some(kind);
    }

    /// The cache answered. A hit is drawn from; a miss goes to the server.
    pub fn loaded(&mut self, context: &mut Context, key: &str, result: &StoreResult) {
        if !self.owns_key(key) {
            return;
        }
        let Some(kind) = self.probing.take() else {
            return;
        };
        if let StoreResult::Loaded {
            value: Some(bytes), ..
        } = result
        {
            if self.place(context, kind, bytes) {
                self.next(context);
                return;
            }
        }
        let (Kind::Thumb(id) | Kind::Cover(id)) = kind;
        match context.spawn(api::thumbnail(&self.server, id)) {
            Some(task) => self.task = Some((task, kind)),
            // No lane free: asked again the next time something finishes.
            None => {
                self.parked = true;
                match kind {
                    Kind::Thumb(id) => self.wanted.push_front(id),
                    Kind::Cover(id) => self.cover_wanted = Some(id),
                }
            }
        }
    }

    /// A task of the app finished, so a lane is free for a fetch.
    pub fn lane_freed(&mut self) {
        self.parked = false;
    }

    /// A fetch finished. Returns whether a picture is now ready to draw.
    pub fn arrived(&mut self, context: &mut Context, bytes: Option<&[u8]>) -> bool {
        let Some((_, kind)) = self.task.take() else {
            return false;
        };
        let shown = bytes.is_some_and(|bytes| {
            let placed = self.place(context, kind, bytes);
            if placed && bytes.len() <= MOST_CACHED {
                let (Kind::Thumb(id) | Kind::Cover(id)) = kind;
                context.store().cache(self.key(id), bytes.to_vec());
            }
            placed
        });
        if !shown {
            if let Kind::Thumb(id) = kind {
                self.failed.insert(id);
            }
        }
        self.next(context);
        shown
    }

    fn place(&mut self, context: &mut Context, kind: Kind, bytes: &[u8]) -> bool {
        match kind {
            Kind::Thumb(id) => self.put(context, id, bytes),
            Kind::Cover(id) => self.put_cover(context, id, bytes),
        }
    }

    fn decode(
        context: &Context,
        bytes: &[u8],
        wide: u32,
        high: u32,
        fill: bool,
    ) -> Option<kobo_image::Picture> {
        let decoded = if context.panel_shows_colour() {
            kobo_image::decode_colour(bytes)
        } else {
            kobo_image::decode(bytes)
        };
        // A grid cover is scaled to fill as much of its box as its own shape
        // allows, then set in a box of exactly that size, so every tile is the
        // same size, the titles line up, and no cover is cropped or stretched.
        decoded
            .and_then(|picture| {
                if fill {
                    picture
                        .fit_enlarging(wide, high)
                        .and_then(|scaled| Self::framed(&scaled, wide, high))
                } else {
                    picture.fit(wide, high)
                }
            })
            .ok()
    }

    /// The picture centred on white in a box of `wide` by `high`.
    fn framed(
        picture: &kobo_image::Picture,
        wide: u32,
        high: u32,
    ) -> Result<kobo_image::Picture, kobo_image::ImageError> {
        let (w, h) = (picture.width() as usize, picture.height() as usize);
        let (wide_px, high_px) = (wide as usize, high as usize);
        let (x, y) = (wide_px.saturating_sub(w) / 2, high_px.saturating_sub(h) / 2);
        let paste = |canvas: &mut [u8], source: &[u8], depth: usize, across: usize| {
            for row in 0..h.min(high_px) {
                let to = ((y + row) * across + x) * depth;
                let from = row * w * depth;
                let length = w.min(wide_px) * depth;
                canvas[to..to + length].copy_from_slice(&source[from..from + length]);
            }
        };
        match picture.colour() {
            Some(rgb) => {
                let mut canvas = vec![255; wide_px * high_px * 3];
                paste(&mut canvas, rgb, 3, wide_px);
                kobo_image::Picture::from_rgb(wide, high, canvas)
            }
            None => {
                let mut canvas = vec![255; wide_px * high_px];
                paste(&mut canvas, picture.grey(), 1, wide_px);
                kobo_image::Picture::from_grey(wide, high, canvas)
            }
        }
    }

    fn put_cover(&mut self, context: &mut Context, id: u64, bytes: &[u8]) -> bool {
        let Some(picture) = Self::decode(context, bytes, COVER_WIDE, COVER_HIGH, false) else {
            return false;
        };
        let handle = PictureHandle(COVER_HANDLE);
        let placed = context.put_picture_shown(
            handle,
            picture.width(),
            picture.height(),
            picture.grey().to_vec(),
            picture.colour().map(<[u8]>::to_vec),
        );
        placed.is_some_and(|placed| {
            self.cover = Some((id, handle, placed));
            true
        })
    }

    /// A free handle, throwing out a picture that is not near the screen if
    /// there is none.
    fn room(&mut self, context: &mut Context) -> Option<PictureHandle> {
        let most = self.shape.most();
        loop {
            let free = (FIRST_HANDLE..FIRST_HANDLE + most)
                .map(PictureHandle)
                .find(|handle| self.pictures.values().all(|held| held.handle != *handle));
            if free.is_some() {
                return free;
            }
            let victim = self
                .pictures
                .keys()
                .find(|id| !self.keep.contains(id))
                .copied()?;
            if let Some(held) = self.pictures.remove(&victim) {
                context.drop_picture(held.handle);
            }
        }
    }

    fn insert(
        &mut self,
        context: &mut Context,
        id: u64,
        picture: &kobo_image::Picture,
        real: bool,
    ) -> bool {
        if let Some(old) = self.pictures.remove(&id) {
            context.drop_picture(old.handle);
        }
        let Some(handle) = self.room(context) else {
            return false;
        };
        let placed = context.put_picture_shown(
            handle,
            picture.width(),
            picture.height(),
            picture.grey().to_vec(),
            picture.colour().map(<[u8]>::to_vec),
        );
        placed.is_some_and(|picture| {
            self.pictures.insert(
                id,
                Held {
                    handle,
                    picture,
                    real,
                },
            );
            true
        })
    }

    fn put(&mut self, context: &mut Context, id: u64, bytes: &[u8]) -> bool {
        let (wide, high) = self.shape.fit();
        let fill = self.shape == Shape::Grid;
        let Some(picture) = Self::decode(context, bytes, wide, high, fill) else {
            return false;
        };
        self.insert(context, id, &picture, true)
    }

    /// Makes the card that stands in for a cover.
    fn card(&mut self, context: &mut Context, id: u64, title: &str, author: &str) -> bool {
        let (wide, high) = self.shape.card();
        let (wide_px, high_px) = (wide as usize, high as usize);
        let card = kobo_ui::title_card(wide_px, high_px, title, author);
        let Ok(picture) = kobo_image::Picture::from_grey(wide, high, card.pixels) else {
            return false;
        };
        self.insert(context, id, &picture, false)
    }

    /// Lets go of everything, when the account changes or the switch is turned off.
    pub fn clear(&mut self, context: &mut Context) {
        for (_, held) in std::mem::take(&mut self.pictures) {
            context.drop_picture(held.handle);
        }
        if let Some((_, handle, _)) = self.cover.take() {
            context.drop_picture(handle);
        }
        if let Some((task, _)) = self.task.take() {
            context.cancel(task);
        }
        self.probing = None;
        self.wanted.clear();
        self.keep.clear();
        self.failed.clear();
        self.cover_wanted = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_differ_by_server_and_book_and_fit_the_store() {
        let mut thumbs = Thumbs::default();
        "https://a.example".clone_into(&mut thumbs.server);
        let first = thumbs.key(7);
        "https://b.example".clone_into(&mut thumbs.server);
        assert_ne!(first, thumbs.key(7));
        assert_ne!(thumbs.key(7), thumbs.key(8));
        assert!(cache_key(thumbs.key(u64::MAX)).len() <= 64);
    }

    #[test]
    fn a_title_card_has_ink_on_it() {
        let card = kobo_ui::title_card(
            240,
            360,
            "The Long Way to a Small Angry Planet",
            "Becky Chambers",
        );
        let inked = card.pixels.iter().filter(|p| **p < 100).count();
        assert!(inked > 400, "only {inked} dark pixels");
        assert_eq!(card.pixels.len(), 240 * 360);
    }

    #[test]
    fn a_cover_is_framed_in_a_box_of_the_same_size_whatever_its_shape() {
        for (w, h) in [(100, 100), (80, 200), (300, 450)] {
            let cover = kobo_image::Picture::from_grey(w, h, vec![0; (w * h) as usize]).unwrap();
            let fitted = cover.fit_enlarging(300, 450).unwrap();
            let framed = Thumbs::framed(&fitted, 300, 450).unwrap();
            assert_eq!((framed.width(), framed.height()), (300, 450));
            // The cover keeps its shape: it is never stretched to the box.
            let ratio = |a: u32, b: u32| u64::from(a) * 1000 / u64::from(b);
            assert!(ratio(fitted.width(), fitted.height()).abs_diff(ratio(w, h)) < 30);
        }
    }
}
