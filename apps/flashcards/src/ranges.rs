//! A shelf range for the index or one illustration, never the full indexed file.
use super::{Context, ShelfProgress, StoreError, StoreResult, BUNDLE_NAME};
use kobo_flashcards_format::{index_length, Media, HEADER_BYTES};
use kobo_sdk::MAX_SHELF_CHUNK;

#[derive(Default)]
pub(super) struct Range {
    start: u32,
    pub size: Option<u32>,
    length: Option<usize>,
    pub bytes: Vec<u8>,
}

impl Range {
    pub fn media(base: u32, size: u32, item: &Media) -> Option<Self> {
        let start = base.checked_add(u32::try_from(item.offset).ok()?)?;
        let length = u32::try_from(item.length).ok()?;
        if length == 0 || start.checked_add(length)? > size {
            return None;
        }
        Some(Self {
            start,
            size: Some(size),
            length: Some(length as usize),
            bytes: Vec::new(),
        })
    }

    pub fn start(&self, context: &mut Context) {
        let offset = self.start + u32::try_from(self.bytes.len()).expect("checked shelf offset");
        let remaining = self.length.unwrap_or(HEADER_BYTES) - self.bytes.len();
        context.shelf().read(
            BUNDLE_NAME,
            offset,
            u32::try_from(remaining.min(MAX_SHELF_CHUNK)).expect("chunk"),
        );
    }

    pub fn advance(&mut self, context: &mut Context, result: &StoreResult) -> ShelfProgress {
        let StoreResult::ShelfRead {
            name,
            offset,
            size,
            bytes,
        } = result
        else {
            return match result {
                StoreResult::Denied(err) => ShelfProgress::Failed(*err),
                _ => ShelfProgress::Elsewhere,
            };
        };
        if name != BUNDLE_NAME {
            return ShelfProgress::Elsewhere;
        }
        let failed = ShelfProgress::Failed(StoreError::Unwritable);
        if self.size.is_some_and(|n| n != *size)
            || offset.checked_sub(self.start) != u32::try_from(self.bytes.len()).ok()
            || bytes.is_empty()
            || bytes.len() > MAX_SHELF_CHUNK
        {
            return failed;
        }
        self.size = Some(*size);
        if self.length.is_none() {
            let Ok(target) = index_length(bytes, u64::from(*size)) else {
                return failed;
            };
            self.length = Some(target);
        }
        let total = self.length.expect("range length");
        if bytes.len() > total - self.bytes.len() {
            return failed;
        }
        self.bytes.extend_from_slice(bytes);
        if self.bytes.len() == total {
            return ShelfProgress::Done;
        }
        self.start(context);
        ShelfProgress::Moving {
            done: u32::try_from(self.bytes.len()).expect("checked"),
            total: u32::try_from(total).expect("checked"),
        }
    }
}

pub(super) struct PictureRead {
    pub range: Range,
    pub expected: String,
    pub svg: Option<Media>,
    pub raster: Option<Vec<u8>>,
}
