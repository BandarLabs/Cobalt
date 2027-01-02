//! Small, evictable covers and read-only summaries of acknowledged reading memory.
use super::{
    legacy_progress_key, progress_key, Context, Kept, PictureHandle, StoreResult, TilePicture,
};
use kobo_sdk::TileShape;
use std::collections::{BTreeMap, BTreeSet};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 480;
/// Three bytes a pixel would not fit in one stored value at the full size.
const COLOUR_WIDTH: u32 = 232;
const COLOUR_HEIGHT: u32 = 348;
const MAX_PICTURES: usize = 32;
const FIRST_HANDLE: u32 = 100;
const GREY: &[u8] = b"PCV1";
const RGB: &[u8] = b"PCV2";

#[derive(Clone, Copy)]
enum Position {
    NotStarted,
    Saved(usize),
    Unavailable,
}

#[derive(Default)]
pub(super) struct Previews {
    pictures: BTreeMap<String, (PictureHandle, TilePicture)>,
    /// Comics whose cover was made at today's size. The rest show the small
    /// one an older version kept, until the comic is next opened.
    current: BTreeSet<String>,
    visible: BTreeSet<String>,
    attempted: BTreeSet<String>,
    /// The comic, the record asked for, and whether it is the older one.
    cache_load: Option<(Kept, String, bool)>,
    positions: BTreeMap<String, Position>,
    position_load: Option<(Kept, String, bool)>,
    pub staged: Option<(String, Vec<u8>)>,
}

fn cache_name(key: &str, old: bool) -> String {
    let version = if old { 1 } else { 2 };
    // The prefix and 224-bit digest fit the SDK's 64-byte cache-key bound.
    let digest = kobo_net::sha256::hex_digest(format!("panels.cover.v{version}\0{key}").as_bytes());
    format!("t-{}", &digest[..56])
}

pub(super) fn encode(picture: &kobo_image::Picture) -> Option<Vec<u8>> {
    let picture = if picture.colour().is_some() {
        picture.fit(COLOUR_WIDTH, COLOUR_HEIGHT)
    } else {
        picture.fit(WIDTH, HEIGHT)
    }
    .ok()?;
    let mut bytes = if picture.colour().is_some() {
        RGB
    } else {
        GREY
    }
    .to_vec();
    bytes.extend_from_slice(&u16::try_from(picture.width()).ok()?.to_le_bytes());
    bytes.extend_from_slice(&u16::try_from(picture.height()).ok()?.to_le_bytes());
    bytes.extend_from_slice(picture.colour().unwrap_or_else(|| picture.grey()));
    Some(bytes)
}

fn decode(bytes: &[u8]) -> Option<kobo_image::Picture> {
    let depth = match bytes.get(..4)? {
        GREY => 1,
        RGB => 3,
        _ => return None,
    };
    let width = u32::from(u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?));
    let height = u32::from(u16::from_le_bytes(bytes.get(6..8)?.try_into().ok()?));
    if !(1..=WIDTH).contains(&width)
        || !(1..=HEIGHT).contains(&height)
        || bytes.len() != 8 + depth * usize::try_from(width * height).ok()?
    {
        return None;
    }
    if depth == 3 {
        kobo_image::Picture::from_rgb(width, height, bytes[8..].to_vec()).ok()
    } else {
        kobo_image::Picture::from_grey(width, height, bytes[8..].to_vec()).ok()
    }
}

pub(super) fn from_comic(bytes: &[u8], comic: &kobo_comic::Comic, colour: bool) -> Option<Vec<u8>> {
    encode(
        &kobo_comic::page_with_colour(bytes, comic, comic.metadata.cover.unwrap_or(0), colour)
            .ok()?,
    )
}

impl Previews {
    pub fn picture(&self, key: &str) -> Option<TilePicture> {
        self.pictures.get(key).map(|(_, picture)| *picture)
    }
    pub fn has(&self, key: &str) -> bool {
        self.current.contains(key)
    }
    /// Where the comic was left, and that it reads right to left if it does,
    /// in the one line there is under a cover.
    pub fn summary(&self, comic: &Kept) -> String {
        let pages = comic.pages;
        match (self.positions.get(&comic.key), comic.rtl) {
            (Some(Position::Unavailable), _) => "Position unavailable".to_owned(),
            (Some(Position::Saved(page)), true) => {
                format!("{} of {pages} · right to left", page + 1)
            }
            (Some(Position::Saved(page)), false) => format!("Saved page {} of {pages}", page + 1),
            (_, true) => format!("{pages} pages · right to left"),
            (None, false) => format!("{pages} pages"),
            (Some(Position::NotStarted), false) => format!("Not started · {pages} pages"),
        }
    }
    /// Draws the cover kept in `bytes` at the size of a tile, or one set from
    /// the title where there is none to draw.
    fn put(&mut self, context: &mut Context, key: &str, title: &str, bytes: Option<&[u8]>) {
        let (width, height) = context.metrics().tile_body(TileShape::Portrait);
        let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
            return;
        };
        let kept = bytes
            .and_then(decode)
            .and_then(|preview| preview.fit_enlarging(width, height).ok())
            .map(|mut preview| {
                preview.dither(kobo_image::PANEL_GREYS);
                preview
            });
        let lettered = || {
            let grey = kobo_sdk::typographic_cover(title, None, width, height);
            kobo_image::Picture::from_grey(width, height, grey).ok()
        };
        let Some(preview) = kept.or_else(lettered) else {
            return;
        };
        if let Some((handle, _)) = self.pictures.remove(key) {
            context.drop_picture(handle);
        }
        if self.pictures.len() >= MAX_PICTURES {
            if let Some(key) = self.pictures.keys().next().cloned() {
                if let Some((handle, _)) = self.pictures.remove(&key) {
                    context.drop_picture(handle);
                }
            }
        }
        let handle = (FIRST_HANDLE
            ..FIRST_HANDLE + u32::try_from(MAX_PICTURES).expect("small cache"))
            .map(PictureHandle)
            .find(|handle| self.pictures.values().all(|(used, _)| used != handle))
            .expect("free preview handle");
        let (width, height) = (preview.width(), preview.height());
        let (grey, colour) = preview.into_planes();
        if let Some(picture) = context.put_picture_shown(handle, width, height, grey, colour) {
            self.pictures.insert(key.into(), (handle, picture));
        }
    }
    pub fn publish(&mut self, context: &mut Context, key: &str) {
        if self.staged.as_ref().is_none_or(|(staged, _)| staged != key) {
            return;
        }
        let (_, bytes) = self.staged.take().expect("matching preview");
        self.put(context, key, "", Some(&bytes));
        self.current.insert(key.to_owned());
        context.store().cache(cache_name(key, false), bytes);
    }
    pub fn prepare(&mut self, context: &mut Context, visible: &[Kept]) {
        self.visible = visible
            .iter()
            .take(MAX_PICTURES)
            .map(|comic| comic.key.clone())
            .collect();
        self.pictures.retain(|key, (handle, _)| {
            if self.visible.contains(key) {
                true
            } else {
                context.drop_picture(*handle);
                false
            }
        });
        self.attempted.retain(|key| self.visible.contains(key));
        if self.cache_load.is_none() {
            if let Some(comic) = visible.iter().take(MAX_PICTURES).find(|comic| {
                !self.pictures.contains_key(&comic.key) && !self.attempted.contains(&comic.key)
            }) {
                let name = cache_name(&comic.key, false);
                self.attempted.insert(comic.key.clone());
                self.cache_load = Some((comic.clone(), kobo_sdk::cache_key(&name), false));
                context.store().load_cached(name);
            }
        }
        if self.position_load.is_none() {
            if let Some(comic) = visible
                .iter()
                .find(|comic| !self.positions.contains_key(&comic.key))
            {
                let key = progress_key(&comic.key);
                context.store().load(&key);
                self.position_load = Some((comic.clone(), key, false));
            }
        }
    }
    pub fn loaded(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> bool {
        if self
            .cache_load
            .as_ref()
            .is_some_and(|(_, pending, _)| pending == key)
        {
            let (comic, _, old) = self.cache_load.take().expect("matching cache read");
            if !self.visible.contains(&comic.key) {
                return true;
            }
            let bytes = match result {
                StoreResult::Loaded { value, .. } => value.as_deref(),
                _ => None,
            };
            if bytes.is_none() && !old {
                // It may have been there before and been given up since.
                self.current.remove(&comic.key);
                let name = cache_name(&comic.key, true);
                self.cache_load = Some((comic, kobo_sdk::cache_key(&name), true));
                context.store().load_cached(name);
                return true;
            }
            if bytes.is_some() && !old {
                self.current.insert(comic.key.clone());
            }
            self.put(context, &comic.key, &comic.title, bytes);
            return true;
        }
        if self
            .position_load
            .as_ref()
            .is_none_or(|(_, pending, _)| pending != key)
        {
            return false;
        }
        let (comic, _, legacy) = self.position_load.take().expect("matching position read");
        if !legacy && matches!(result, StoreResult::Loaded { value: None, .. }) {
            if let Some(key) = legacy_progress_key(&comic.key) {
                context.store().load(&key);
                self.position_load = Some((comic, key, true));
                return true;
            }
        }
        let position = match result {
            StoreResult::Loaded { value, .. } => position(value.as_deref(), comic.pages),
            _ => Position::Unavailable,
        };
        self.positions.insert(comic.key, position);
        true
    }
    pub fn saved_position(&mut self, key: &str, bytes: &[u8], comics: &[Kept]) {
        if let Some(comic) = comics.iter().find(|comic| progress_key(&comic.key) == key) {
            self.positions
                .insert(comic.key.clone(), position(Some(bytes), comic.pages));
        }
    }
    pub fn claim_position_read(&mut self, key: &str) -> bool {
        if self
            .position_load
            .as_ref()
            .is_some_and(|(comic, _, _)| comic.key == key)
        {
            self.position_load = None;
            true
        } else {
            false
        }
    }
}
fn position(bytes: Option<&[u8]>, pages: usize) -> Position {
    match kobo_comic::reader::Memory::saved_page(bytes, pages) {
        Ok(Some(page)) => Position::Saved(page),
        Ok(None) => Position::NotStarted,
        Err(_) => Position::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{Command, StoreRequest};
    fn comic(key: &str) -> Kept {
        Kept {
            key: key.into(),
            title: "Garden".into(),
            pages: 4,
            rtl: false,
        }
    }
    fn cover() -> Vec<u8> {
        let bytes = include_bytes!("../assets/a-small-garden.cbz");
        from_comic(bytes, &kobo_comic::inspect(bytes).unwrap(), false).unwrap()
    }
    #[test]
    fn cached_covers_keep_colour_and_still_read_old_grey_previews() {
        let rgb = [206, 45, 21, 20, 172, 243];
        let source = kobo_image::Picture::from_rgb(2, 1, rgb.to_vec()).unwrap();
        let bytes = encode(&source).unwrap();
        assert_eq!(decode(&bytes).unwrap().colour(), Some(rgb.as_slice()));
        assert!(decode(&bytes[..bytes.len() - 1]).is_none());
        assert!(decode(&cover()).unwrap().colour().is_none());
    }

    #[test]
    fn corrupt_and_oversized_cached_covers_never_allocate_a_picture() {
        let valid = cover();
        assert!(decode(&valid).is_some());
        let mut oversized = valid.clone();
        oversized[4..6].copy_from_slice(&u16::MAX.to_le_bytes());
        for bytes in [
            &b""[..],
            &b"PCV1"[..],
            &oversized,
            &valid[..valid.len() - 1],
        ] {
            assert!(decode(bytes).is_none());
        }
        assert!(kobo_sdk::is_valid_key(&kobo_sdk::cache_key(cache_name(
            &"x".repeat(64),
            false
        ))));
    }
    #[test]
    fn shelf_loads_only_visible_cache_and_state_records_without_reading_archives() {
        let mut previews = Previews::default();
        let mut context = Context::default();
        let comics = [comic("first"), comic("second")];
        previews.prepare(&mut context, &comics);
        let commands = context.take_commands();
        assert_eq!(commands.len(), 2);
        assert!(commands
            .iter()
            .all(|command| matches!(command, Command::Store(StoreRequest::Load { .. }))));
        previews.prepare(&mut context, &comics);
        assert!(context.take_commands().is_empty());
        // Owner opens the first comic while its position load is outstanding.
        assert!(previews.claim_position_read("first"));
        assert!(!previews.claim_position_read("first"));
    }
    #[test]
    fn late_cache_reply_cannot_reintroduce_an_offscreen_picture_and_eviction_drops_handles() {
        let mut previews = Previews::default();
        let mut context = Context::default();
        previews.prepare(&mut context, &[comic("first")]);
        let key = kobo_sdk::cache_key(cache_name("first", false));
        previews.prepare(&mut context, &[comic("second")]);
        assert!(previews.loaded(
            &mut context,
            &key,
            &StoreResult::Loaded {
                key: key.clone(),
                value: Some(cover())
            }
        ));
        assert!(previews.pictures.is_empty());
        previews.staged = Some(("first".into(), cover()));
        previews.publish(&mut context, "first");
        assert!(previews.picture("first").is_some());
        let _ = context.take_commands();
        previews.prepare(&mut context, &[comic("second")]);
        assert!(!previews.pictures.contains_key("first"));
        assert!(context
            .take_commands()
            .iter()
            .any(|command| matches!(command, Command::DropPicture(_))));
    }
    #[test]
    fn a_cover_that_has_been_given_up_is_no_longer_counted_as_kept() {
        let mut previews = Previews::default();
        let mut context = Context::default();
        previews.staged = Some(("first".into(), cover()));
        previews.publish(&mut context, "first");
        assert!(previews.has("first"));
        previews.prepare(&mut context, &[comic("second")]);
        // Nothing for the second, in either form, and then the first is back.
        for old in [false, true] {
            let key = kobo_sdk::cache_key(cache_name("second", old));
            let gone = StoreResult::Loaded {
                key: key.clone(),
                value: None,
            };
            assert!(previews.loaded(&mut context, &key, &gone));
        }
        previews.prepare(&mut context, &[comic("first")]);
        let key = kobo_sdk::cache_key(cache_name("first", false));
        let gone = StoreResult::Loaded {
            key: key.clone(),
            value: None,
        };
        assert!(previews.loaded(&mut context, &key, &gone));
        assert!(!previews.has("first"), "so that opening it makes one");
    }
    #[test]
    fn a_small_cover_from_an_older_version_is_shown_until_a_full_one_is_made() {
        let mut previews = Previews::default();
        let mut context = Context::default();
        let key = |old| kobo_sdk::cache_key(cache_name("first", old));
        let answer = |old, value| StoreResult::Loaded {
            key: key(old),
            value,
        };
        previews.prepare(&mut context, &[comic("first")]);
        assert!(previews.loaded(&mut context, &key(false), &answer(false, None)));
        assert!(
            previews.picture("first").is_none(),
            "the older one is asked"
        );
        assert!(previews.loaded(&mut context, &key(true), &answer(true, Some(cover()))));
        assert!(previews.picture("first").is_some());
        assert!(
            !previews.has("first"),
            "so that opening it makes a full one"
        );
        previews.staged = Some(("first".into(), cover()));
        previews.publish(&mut context, "first");
        assert!(previews.has("first"));

        // With neither, the title stands in for the cover.
        let mut previews = Previews::default();
        previews.prepare(&mut context, &[comic("first")]);
        previews.loaded(&mut context, &key(false), &answer(false, None));
        previews.loaded(&mut context, &key(true), &answer(true, None));
        assert!(previews.picture("first").is_some());
        assert!(!previews.has("first"));
    }
    #[test]
    fn a_full_cover_fits_in_one_stored_value_in_grey_and_in_colour() {
        let (width, height) = (1000_u32, 1500_u32);
        let size = (width * height) as usize;
        for picture in [
            kobo_image::Picture::from_grey(width, height, vec![90; size]),
            kobo_image::Picture::from_rgb(width, height, vec![90; size * 3]),
        ] {
            let bytes = encode(&picture.unwrap()).unwrap();
            assert!(bytes.len() <= kobo_sdk::MAX_STORE_VALUE);
            assert!(decode(&bytes).is_some());
        }
    }
    #[test]
    fn missing_and_invalid_positions_have_distinct_summaries_and_legacy_is_read_only() {
        let mut previews = Previews::default();
        let mut context = Context::default();
        let comic = comic("first");
        previews.prepare(&mut context, std::slice::from_ref(&comic));
        let _ = context.take_commands();
        let key = progress_key(&comic.key);
        previews.loaded(
            &mut context,
            &key,
            &StoreResult::Loaded {
                key: key.clone(),
                value: None,
            },
        );
        let legacy = legacy_progress_key(&comic.key).unwrap();
        assert!(context
            .take_commands()
            .iter()
            .any(|c| matches!(c, Command::Store(StoreRequest::Load { key }) if key == &legacy)));
        previews.loaded(
            &mut context,
            &legacy,
            &StoreResult::Loaded {
                key: legacy.clone(),
                value: None,
            },
        );
        assert!(previews.summary(&comic).starts_with("Not started"));
        previews.saved_position(&key, b"{}", std::slice::from_ref(&comic));
        assert!(previews.summary(&comic).starts_with("Position unavailable"));
        previews.saved_position(&key, b"2", std::slice::from_ref(&comic));
        assert_eq!(previews.summary(&comic), "Saved page 3 of 4");
        assert!(context.take_commands().is_empty());
    }
}
