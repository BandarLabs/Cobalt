//! Per-volume reading memory and a lazy, two-page decode cache with opt-in color.
//! Persistence is acknowledged by the caller's store; encoding is not saving.

use crate::{
    viewport::{Fit, Viewport},
    Comic, ComicError,
};
use kobo_image::Picture;
use kobo_json::{ObjectBuilder, Value};
use std::collections::VecDeque;

pub const MAX_MEMORY_BYTES: usize = 8 * 1024;
pub const MAX_CACHED_PAGES: usize = 2;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Memory {
    pub page: usize,
    pub right_to_left: bool,
    pub spreads: bool,
    /// Whether the page has the panel to itself, with the bar waiting at the
    /// top edge rather than sitting above the art.
    pub full_page: bool,
    pub viewport: Viewport,
}
impl Memory {
    #[must_use]
    pub fn new(comic: &Comic) -> Self {
        Self {
            page: 0,
            right_to_left: comic.metadata.right_to_left.unwrap_or(false),
            spreads: false,
            // The art has the panel unless the reader asks for the bar, as a
            // book's pages do.
            full_page: true,
            viewport: Viewport::default(),
        }
    }
    /// Versioned reading position using a filename anchor. Page indexes only
    /// serve as a fallback after an updated volume removes the old page.
    ///
    /// # Errors
    /// Refuses invalid page indexes or excessive anchors.
    pub fn encode(&self, comic: &Comic) -> Result<Vec<u8>, String> {
        let anchor = comic
            .pages
            .get(self.page)
            .ok_or("Reading position is outside this comic.")?;
        let (x, y) = self.viewport.position();
        let bytes = ObjectBuilder::new()
            .set("version", 1_u32)
            .set(
                "page",
                u32::try_from(self.page).map_err(|_| "Reading position is too large.")?,
            )
            .set("anchor", anchor.as_str())
            .set("rtl", self.right_to_left)
            .set("spreads", self.spreads)
            .set("full", self.full_page)
            .set(
                "fit",
                match self.viewport.fit {
                    Fit::Page => "page",
                    Fit::Width => "width",
                },
            )
            .set("zoom", u32::from(self.viewport.zoom()))
            .set("x", u32::from(x))
            .set("y", u32::from(y))
            .build()
            .to_json()
            .into_bytes();
        if bytes.len() > MAX_MEMORY_BYTES {
            return Err("Reading position exceeds the storage limit.".into());
        }
        Ok(bytes)
    }

    /// Restores the shared schema or migrates Panels' old decimal page index.
    ///
    /// # Errors
    /// Distinguishes unreadable or newer records from an expected missing one.
    pub fn restore(bytes: Option<&[u8]>, comic: &Comic) -> Result<Self, String> {
        let Some((mut memory, anchor)) = Self::decode_saved(bytes, &Self::new(comic))? else {
            return Ok(Self::new(comic));
        };
        memory.page = anchor
            .as_ref()
            .and_then(|anchor| comic.pages.iter().position(|name| name == anchor))
            .unwrap_or(memory.page)
            .min(comic.pages.len().saturating_sub(1));
        Ok(memory)
    }

    /// Read a zero-based saved page for a shelf summary without decoding the archive.
    /// Use only for an unchanged page order (for example a content-addressed CBZ).
    /// The reader still resolves the filename anchor when opening the actual comic.
    /// `None` means no saved position; invalid records are errors, never "not started".
    ///
    /// # Errors
    /// Refuses invalid page counts and the same malformed/newer records as `restore`.
    pub fn saved_page(bytes: Option<&[u8]>, pages: usize) -> Result<Option<usize>, String> {
        if !(1..=crate::MAX_ENTRIES).contains(&pages) {
            return Err("Comic page count is outside the supported range.".into());
        }
        let default = Self {
            page: 0,
            right_to_left: false,
            spreads: false,
            full_page: true,
            viewport: Viewport::default(),
        };
        Ok(Self::decode_saved(bytes, &default)?.map(|(memory, _)| memory.page.min(pages - 1)))
    }

    fn decode_saved(
        bytes: Option<&[u8]>,
        default: &Self,
    ) -> Result<Option<(Self, Option<String>)>, String> {
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        if bytes.len() > MAX_MEMORY_BYTES {
            return Err("Saved reading position is too large.".into());
        }
        let source =
            std::str::from_utf8(bytes).map_err(|_| "Saved reading position could not be read.")?;
        if let Ok(page) = source.parse::<usize>() {
            return Ok(Some((
                Self {
                    page,
                    ..default.clone()
                },
                None,
            )));
        }
        let value =
            kobo_json::parse(source).map_err(|_| "Saved reading position could not be read.")?;
        let num = |name| {
            value
                .get(name)
                .and_then(Value::as_i64)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("Saved reading position has an invalid number.")
        };
        if num("version")? != 1 {
            return Err("Update the app to restore this reading position.".into());
        }
        let text = |name| {
            value
                .get(name)
                .and_then(Value::as_str)
                .ok_or("Saved reading position is incomplete.")
        };
        let boolean = |name| {
            value
                .get(name)
                .and_then(Value::as_bool)
                .ok_or("Saved reading position is incomplete.")
        };
        let fit = match text("fit")? {
            "page" => Fit::Page,
            "width" => Fit::Width,
            _ => return Err("Saved page fit is not supported.".into()),
        };
        let (zoom, x, y) = (num("zoom")?, num("x")?, num("y")?);
        if !(100..=400).contains(&zoom) || x > 10_000 || y > 10_000 {
            return Err("Saved zoom or pan is outside the supported range.".into());
        }
        let page = num("page")? as usize;
        let anchor = text("anchor")?.to_owned();
        Ok(Some((
            Self {
                page,
                right_to_left: boolean("rtl")?,
                spreads: boolean("spreads")?,
                // Read without insisting on it. Every position saved before
                // this setting existed has no such key, and `boolean` treats a
                // missing key as a record it cannot understand, so requiring
                // it here would lose the reader's place in every comic they
                // had open.
                full_page: value.get("full").and_then(Value::as_bool).unwrap_or(true),
                viewport: Viewport::new(
                    fit,
                    u16::try_from(zoom).map_err(|_| "Invalid zoom.")?,
                    u16::try_from(x).map_err(|_| "Invalid pan.")?,
                    u16::try_from(y).map_err(|_| "Invalid pan.")?,
                ),
            },
            Some(anchor),
        )))
    }
}

/// Everything a page on the panel was drawn from. Two that are equal are the
/// same picture.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Drawn {
    pages: Vec<usize>,
    viewport: Viewport,
    target: (u32, u32),
    /// Which of two pages is on the right. False for one, whose picture the
    /// reading direction does not change.
    right_to_left: bool,
    colour: bool,
}

impl Drawn {
    #[must_use]
    pub const fn target(&self) -> (u32, u32) {
        self.target
    }
    /// Whether it shows one page rather than the two of a spread.
    #[must_use]
    pub fn is_one_page(&self) -> bool {
        self.pages.len() == 1
    }
}

#[derive(Debug)]
pub struct Reader {
    bytes: Vec<u8>,
    comic: Comic,
    memory: Memory,
    cache: VecDeque<(usize, Picture)>,
    colour: bool,
}
impl Reader {
    /// Opens one bounded archive without decoding any page.
    ///
    /// # Errors
    /// Returns the archive admission error from [`crate::inspect`].
    pub fn open(bytes: Vec<u8>) -> Result<Self, ComicError> {
        let comic = crate::inspect(&bytes)?;
        let memory = Memory::new(&comic);
        Ok(Self {
            bytes,
            comic,
            memory,
            cache: VecDeque::new(),
            colour: false,
        })
    }
    #[must_use]
    pub const fn comic(&self) -> &Comic {
        &self.comic
    }
    #[must_use]
    pub const fn memory(&self) -> &Memory {
        &self.memory
    }
    pub fn memory_mut(&mut self) -> &mut Memory {
        &mut self.memory
    }
    pub fn jump(&mut self, page: usize) -> bool {
        if page >= self.comic.pages.len() || page == self.memory.page {
            return false;
        }
        self.memory.page = page;
        let (x, _) = self.memory.viewport.position();
        self.memory.viewport =
            Viewport::new(self.memory.viewport.fit, self.memory.viewport.zoom(), x, 0);
        true
    }
    /// Restores this volume's memory without dropping the current position on
    /// a malformed saved record.
    ///
    /// # Errors
    /// Returns a migration or schema error, leaving memory unchanged.
    pub fn restore(&mut self, bytes: Option<&[u8]>) -> Result<(), String> {
        self.memory = Memory::restore(bytes, &self.comic)?;
        Ok(())
    }
    #[must_use]
    pub fn visible_pages(&self, target: (u32, u32)) -> Vec<usize> {
        let page = self
            .memory
            .page
            .min(self.comic.pages.len().saturating_sub(1));
        if self.memory.spreads
            && target.0 > target.1
            && page != self.comic.metadata.cover.unwrap_or(0)
            && page + 1 != self.comic.metadata.cover.unwrap_or(0)
            && page + 1 < self.comic.pages.len()
        {
            vec![page, page + 1]
        } else {
            vec![page]
        }
    }
    /// Moves in narrative order; UI side zones decide how RTL maps to this.
    pub fn turn(&mut self, forward: bool, target: (u32, u32)) -> bool {
        let page = self.memory.page;
        let next = if forward {
            page.saturating_add(self.visible_pages(target).len())
        } else if self.memory.spreads && target.0 > target.1 && page >= 2 {
            let cover = self.comic.metadata.cover.unwrap_or(0);
            if cover == page - 1 || cover == page - 2 {
                page - 1
            } else {
                page - 2
            }
        } else {
            page.saturating_sub(1)
        };
        self.jump(next)
    }

    /// What the page now open is drawn from on a `target` this size.
    #[must_use]
    pub fn drawn(&self, target: (u32, u32)) -> Drawn {
        let pages = self.visible_pages(target);
        Drawn {
            right_to_left: pages.len() > 1 && self.memory.right_to_left,
            pages,
            viewport: self.memory.viewport,
            target,
            colour: self.colour,
        }
    }

    /// What the next turn that way would show, without turning. `None` at
    /// either end.
    pub fn drawn_after(&mut self, forward: bool, target: (u32, u32)) -> Option<Drawn> {
        let here = self.memory.clone();
        let next = self.turn(forward, target).then(|| self.drawn(target));
        self.memory = here;
        next
    }

    /// Decodes the page behind `drawn` ahead of the turn to it, beside the
    /// page now open and no other. Drawing it is left to
    /// [`Self::draw_ahead`], so that neither half holds up a tap for the
    /// length of both.
    ///
    /// False for a spread, which holds two whole pages at once, and for a
    /// page that fails: the reader meets the failure itself when the page is
    /// turned to, and says so.
    pub fn decode_ahead(&mut self, drawn: &Drawn) -> bool {
        let &[next] = drawn.pages.as_slice() else {
            return false;
        };
        let here = self.memory.page;
        self.cache
            .retain(|(page, _)| *page == here || *page == next);
        self.decoded(next).is_ok()
    }

    /// Draws a page [`Self::decode_ahead`] has decoded, without turning to
    /// it. `None` where it has since been let go.
    #[must_use]
    pub fn draw_ahead(&self, drawn: &Drawn) -> Option<Picture> {
        let &[next] = drawn.pages.as_slice() else {
            return None;
        };
        let (_, decoded) = self.cache.iter().find(|(page, _)| *page == next)?;
        if drawn.colour != self.colour {
            return None;
        }
        drawn.viewport.render(decoded, drawn.target).ok()
    }

    /// Enable only after the host has reported color support. Cached grayscale
    /// pages must be decoded again, without changing the reading position.
    pub fn set_colour(&mut self, enabled: bool) {
        if self.colour != enabled {
            self.colour = enabled;
            self.cache.clear();
        }
    }

    fn decoded(&mut self, index: usize) -> Result<&Picture, ComicError> {
        if let Some(at) = self.cache.iter().position(|(page, _)| *page == index) {
            let entry = self.cache.remove(at).expect("known cache entry");
            self.cache.push_front(entry);
        } else {
            while self.cache.len() >= MAX_CACHED_PAGES {
                self.cache.pop_back();
            }
            let picture = crate::page_with_colour(&self.bytes, &self.comic, index, self.colour)?;
            let bytes = |p: &Picture| p.grey().len() + p.colour().map_or(0, <[u8]>::len);
            // At most two pages and one maximum-sized RGB+grey decode's bytes.
            let limit = usize::try_from(kobo_image::MAX_PIXELS).unwrap_or(usize::MAX / 4) * 4;
            while !self.cache.is_empty()
                && self.cache.iter().map(|(_, p)| bytes(p)).sum::<usize>() + bytes(&picture) > limit
            {
                self.cache.pop_back();
            }
            self.cache.push_front((index, picture));
        }
        Ok(&self.cache.front().expect("decoded page").1)
    }
    /// Renders the visible page(s), decoding at most one new image at a time.
    ///
    /// # Errors
    /// Returns actionable archive, decode or viewport errors.
    pub fn render(&mut self, target: (u32, u32)) -> Result<Picture, ComicError> {
        let pages = self.visible_pages(target);
        let viewport = self.memory.viewport;
        let rtl = self.memory.right_to_left;
        let first = self.decoded(pages[0])?;
        let result = if let Some(&second) = pages.get(1) {
            let first = first.clone();
            crate::viewport::spread(&first, self.decoded(second)?, target, rtl)
        } else {
            viewport.render(first, target)
        };
        result.map_err(|error| ComicError::Image(error.to_string()))
    }
    /// Makes one bounded preview while retaining the reading position.
    ///
    /// # Errors
    /// Returns the same page errors as normal reading.
    pub fn thumbnail(&mut self, index: usize) -> Result<Picture, ComicError> {
        self.thumbnail_within(index, 160, 240)
    }
    /// A page fitted inside `width` by `height`, for a page list that has
    /// room for more than a stamp.
    ///
    /// # Errors
    /// Returns the page's decode or resize error.
    pub fn thumbnail_within(
        &mut self,
        index: usize,
        width: u32,
        height: u32,
    ) -> Result<Picture, ComicError> {
        self.decoded(index)?
            .fit(width.max(1), height.max(1))
            .map_err(|error| ComicError::Image(error.to_string()))
    }
    #[must_use]
    pub fn cached_pages(&self) -> usize {
        self.cache.len()
    }
}

#[cfg(test)]
mod summary_tests {
    use super::*;
    #[test]
    fn a_position_saved_before_the_full_page_setting_still_opens() {
        // The decoder treats a missing key as a record it cannot understand,
        // so a setting read the same way as the others would have thrown away
        // the reader's place in every comic they already had open. This one is
        // read without insisting on it.
        let comic = Comic {
            pages: vec!["one.png".into(), "two.png".into()],
            metadata: crate::Metadata::default(),
        };
        let mut memory = Memory::new(&comic);
        memory.page = 1;
        let saved = String::from_utf8(memory.encode(&comic).unwrap()).unwrap();
        let older = saved.replace("\"full\":true,", "");
        assert!(
            !older.contains("\"full\""),
            "the fixture must be a record from before the setting existed"
        );
        let (restored, _) = Memory::decode_saved(Some(older.as_bytes()), &memory)
            .expect("an older record still opens")
            .expect("and carries its page");
        assert_eq!(restored.page, 1, "the reader keeps their place");
        assert!(restored.full_page, "and the page has the panel");

        // A record written now carries the choice, and carries it back.
        memory.full_page = false;
        let bytes = memory.encode(&comic).unwrap();
        let (restored, _) = Memory::decode_saved(Some(&bytes), &memory)
            .unwrap()
            .unwrap();
        assert!(!restored.full_page);
    }

    #[test]
    fn saved_page_uses_the_readers_validation_and_preserves_missing_state() {
        let comic = Comic {
            pages: vec!["one.png".into(), "two.png".into()],
            metadata: crate::Metadata::default(),
        };
        let mut memory = Memory::new(&comic);
        memory.page = 1;
        let bytes = memory.encode(&comic).unwrap();
        assert_eq!(Memory::saved_page(Some(&bytes), 2).unwrap(), Some(1));
        assert_eq!(Memory::saved_page(None, 2).unwrap(), None);
        assert_eq!(Memory::saved_page(Some(b"99"), 2).unwrap(), Some(1));
        assert!(Memory::saved_page(None, 0).is_err());
        let text = String::from_utf8(bytes).unwrap();
        for bad in [
            text.replace("\"version\":1", "\"version\":2"),
            text.replace("\"zoom\":100", "\"zoom\":999"),
            text.replace("\"rtl\":false", "\"rtl\":null"),
            text.replace("\"anchor\"", "\"missing\""),
            "{}".into(),
        ] {
            assert!(
                Memory::restore(Some(bad.as_bytes()), &comic).is_err(),
                "{bad}"
            );
            assert!(
                Memory::saved_page(Some(bad.as_bytes()), 2).is_err(),
                "{bad}"
            );
        }
        assert!(Memory::saved_page(Some(&vec![b'x'; MAX_MEMORY_BYTES + 1]), 2).is_err());
    }
    #[test]
    fn reader_resolves_anchors_while_summary_requires_unchanged_order() {
        let mut comic = Comic {
            pages: vec!["one.png".into(), "two.png".into()],
            metadata: crate::Metadata::default(),
        };
        let memory = Memory::new(&comic);
        let bytes = memory.encode(&comic).unwrap();
        comic.pages.reverse();
        assert_eq!(Memory::restore(Some(&bytes), &comic).unwrap().page, 1);
        assert_eq!(Memory::saved_page(Some(&bytes), 2).unwrap(), Some(0));
    }
}
