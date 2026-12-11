//! The small pictures beside articles in a list.
//!
//! Fetched one at a time and only for the rows on the page, decoded in colour
//! on a colour reader, and held as handles in the runtime's cache. An
//! article's picture is not kept across a restart: it is a convenience, and a
//! reader with no signal gets the glyph the row had before. A feed's icon is
//! kept in the runtime's cache store, so it is there with no signal and is
//! drawn without waiting on the network.

use kobo_sdk::{
    cache_key, Context, Glyph, PictureHandle, RowLead, StoreResult, Task, TaskId, TilePicture,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The most thumbnails held at once; the least recently asked for go first.
const MOST: u32 = 24;
/// The first handle used. The article reader numbers its own from 1000.
const FIRST_HANDLE: u32 = 3000;
/// The side of the square a thumbnail is fitted into.
const SIDE: u32 = 128;
/// The same for a card in a grid, which is drawn much larger than a row's.
const CARD_SIDE: u32 = 288;
/// A lead picture bigger than this is not worth the wait on a list.
const MAX_BYTES: u32 = 768 * 1024;
/// What starts the id of a feed's icon, the one picture that is kept.
const ICON: &str = "icon-";
/// The most an icon may weigh and still be kept; the store's own limit is
/// 256 KiB a value.
const MAX_KEPT_ICON: usize = 192 * 1024;

#[derive(Default)]
pub struct Thumbs {
    pictures: BTreeMap<String, (PictureHandle, TilePicture)>,
    /// What is wanted, in the order the rows appear.
    wanted: VecDeque<(String, String)>,
    /// Ids already tried this session, whether or not they arrived.
    tried: BTreeSet<String>,
    task: Option<(TaskId, String)>,
    /// An icon being looked for in the cache store, with its address: a hit
    /// is drawn at once, a miss is fetched.
    looking: Option<(String, String)>,
    /// Whether the pictures are for cards in a grid rather than rows.
    cards: bool,
}

impl Thumbs {
    fn side(&self) -> u32 {
        if self.cards {
            CARD_SIDE
        } else {
            SIDE
        }
    }

    /// Says whether the pictures are for cards. A picture fitted for a row is
    /// too small for a card, so changing it starts the pictures again.
    pub fn for_cards(&mut self, context: &mut Context, cards: bool) {
        if self.cards != cards {
            self.clear(context);
            self.cards = cards;
        }
    }

    /// The picture held for this id, if it has arrived.
    #[must_use]
    pub fn picture(&self, id: &str) -> Option<TilePicture> {
        self.pictures.get(id).map(|(_, picture)| *picture)
    }

    /// What leads a row: its thumbnail, or the glyph while there is none.
    /// A handle nothing owns draws the glyph, so the text never shifts when
    /// a picture arrives.
    #[must_use]
    pub fn lead(&self, id: &str, fallback: Glyph) -> RowLead {
        let picture = self.pictures.get(id).map_or_else(
            || TilePicture::new(PictureHandle(u32::MAX), self.side(), self.side()),
            |(_, picture)| *picture,
        );
        RowLead::Picture(picture, fallback)
    }

    /// Says which rows are on screen, as `(id, picture address)` in order.
    /// Anything else queued is let go, and pictures for rows no longer shown
    /// are dropped once the cache is full.
    pub fn show(&mut self, context: &mut Context, rows: &[(String, String)]) {
        // A feed's icon can lead several rows; it is fetched once.
        let mut seen = BTreeSet::new();
        self.wanted = rows
            .iter()
            .filter(|(id, _)| {
                !self.pictures.contains_key(id) && !self.tried.contains(id) && seen.insert(id)
            })
            .cloned()
            .collect();
        self.next(context);
    }

    /// Whether a fetch is in flight for this task.
    #[must_use]
    pub fn owns(&self, task: TaskId) -> bool {
        self.task.as_ref().is_some_and(|(held, _)| *held == task)
    }

    /// Starts the next fetch if none is running and a lane is free.
    pub fn next(&mut self, context: &mut Context) {
        if self.task.is_some() || self.looking.is_some() {
            return;
        }
        while let Some((id, url)) = self.wanted.pop_front() {
            let Some(url) = crate::model::picture_address("", &url) else {
                self.tried.insert(id);
                continue;
            };
            self.tried.insert(id.clone());
            if id.starts_with(ICON) {
                context.store().load_cached(&id);
                self.looking = Some((id, url));
            } else {
                self.fetch(context, id, url);
            }
            return;
        }
    }

    fn fetch(&mut self, context: &mut Context, id: String, url: String) {
        let task = context.spawn(Task::Fetch {
            url,
            offset: 0,
            max_bytes: MAX_BYTES,
            credential: None,
            headers: Vec::new(),
        });
        if let Some(task) = task {
            self.task = Some((task, id));
        }
    }

    /// The cache store answered for an icon. A copy is drawn at once; none is
    /// asked of the network. Returns whether the answer was this one's and a
    /// picture is now ready to draw.
    pub fn looked(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> bool {
        let Some((id, url)) = self.looking.take_if(|(id, _)| cache_key(id) == key) else {
            return false;
        };
        let kept = match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => Some(bytes.as_slice()),
            _ => None,
        };
        if kept.is_some_and(|bytes| self.put(context, &id, bytes)) {
            self.next(context);
            return true;
        }
        self.fetch(context, id, url);
        self.next(context);
        false
    }

    /// A fetch finished. Returns whether a picture is now ready to draw.
    pub fn arrived(&mut self, context: &mut Context, bytes: Option<&[u8]>) -> bool {
        let Some((_, id)) = self.task.take() else {
            return false;
        };
        let shown = bytes.is_some_and(|bytes| self.put(context, &id, bytes));
        if let Some(bytes) =
            bytes.filter(|bytes| shown && id.starts_with(ICON) && bytes.len() <= MAX_KEPT_ICON)
        {
            context.store().cache(&id, bytes);
        }
        self.next(context);
        shown
    }

    fn put(&mut self, context: &mut Context, id: &str, bytes: &[u8]) -> bool {
        let colour = context.panel_shows_colour();
        let side = self.side();
        let decoded = if colour {
            kobo_image::decode_colour(bytes)
        } else {
            kobo_image::decode(bytes)
        };
        let Ok(picture) = decoded.and_then(|picture| picture.fit(side, side)) else {
            return false;
        };
        while self.pictures.len() >= MOST as usize {
            let Some(oldest) = self.pictures.keys().next().cloned() else {
                break;
            };
            if let Some((handle, _)) = self.pictures.remove(&oldest) {
                context.drop_picture(handle);
            }
        }
        let handle = (FIRST_HANDLE..FIRST_HANDLE + MOST)
            .map(PictureHandle)
            .find(|handle| self.pictures.values().all(|(held, _)| held != handle));
        let Some(handle) = handle else {
            return false;
        };
        let placed = context.put_picture_shown(
            handle,
            picture.width(),
            picture.height(),
            picture.grey().to_vec(),
            picture.colour().map(<[u8]>::to_vec),
        );
        placed.is_some_and(|placed| {
            self.pictures.insert(id.to_owned(), (handle, placed));
            true
        })
    }

    /// Lets go of everything, when the list is left or the setting turned off.
    pub fn clear(&mut self, context: &mut Context) {
        for (_, (handle, _)) in std::mem::take(&mut self.pictures) {
            context.drop_picture(handle);
        }
        if let Some((task, _)) = self.task.take() {
            context.cancel(task);
        }
        self.looking = None;
        self.wanted.clear();
        self.tried.clear();
    }
}
