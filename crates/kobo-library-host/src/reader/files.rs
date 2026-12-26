//! Asking the shelf for parts of a pack.
//!
//! One part is on its way at a time. The shelf answers in the order it is
//! asked, and an owner who turns to something else meanwhile wants the new
//! thing next, so whatever was waiting is dropped and an answer that no
//! longer matches what is wanted is let go of.

use crate::pack::Slice;
use kobo_sdk::{Context, StoreError, StoreResult, MAX_SHELF_CHUNK};
use std::collections::VecDeque;

/// Where the bytes of a pack are.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Source {
    /// A file on the shelf, and its size there.
    Shelf(String, u32),
    /// The sample that comes with the application.
    Built(&'static [u8]),
}

impl Source {
    pub(crate) fn size(&self) -> u32 {
        match self {
            Self::Shelf(_, size) => *size,
            Self::Built(bytes) => u32::try_from(bytes.len()).unwrap_or(u32::MAX),
        }
    }

    /// The name the place in a pack is remembered with.
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Shelf(name, _) => name,
            Self::Built(_) => "",
        }
    }
}

/// What a part was asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Want {
    Header,
    Facts,
    Index,
    Contents,
    /// The record of an article.
    Record(u32),
    /// Where a chunk lies.
    ChunkPlace(u32),
    Chunk(u32),
    /// A block of titles.
    Titles(usize),
    PictureRecord(u32),
    Picture(u32),
}

#[derive(Debug)]
struct Active {
    want: Want,
    slice: Slice,
    held: Vec<u8>,
}

/// What an answer from the shelf came to.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Took {
    /// Nothing that is still wanted.
    Nothing,
    Done(Want, Vec<u8>),
    Failed(Want, StoreError),
}

#[derive(Debug, Default)]
pub(crate) struct Files {
    source: Option<Source>,
    active: Option<Active>,
    waiting: VecDeque<(Want, Slice)>,
}

impl Files {
    /// Turns to another pack, or to none.
    pub(crate) fn turn_to(&mut self, source: Option<Source>) {
        self.source = source;
        self.forget();
    }

    /// Lets go of everything asked for.
    pub(crate) fn forget(&mut self) {
        self.active = None;
        self.waiting.clear();
    }

    pub(crate) fn ask(&mut self, context: &mut Context, want: Want, slice: Slice) {
        self.waiting.push_back((want, slice));
        self.next(context);
    }

    /// A part of the sample, which is already in memory.
    ///
    /// The caller takes these until there are none, so that the sample is
    /// read by the same steps as a file and needs none of its own.
    pub(crate) fn at_hand(&mut self) -> Option<(Want, Vec<u8>)> {
        let Some(Source::Built(bytes)) = self.source else {
            return None;
        };
        let (want, slice) = self.waiting.pop_front()?;
        let end = slice.end().unwrap_or(u32::MAX) as usize;
        let part = bytes.get(slice.offset as usize..end).unwrap_or_default();
        Some((want, part.to_vec()))
    }

    fn next(&mut self, context: &mut Context) {
        if self.active.is_some() || !matches!(self.source, Some(Source::Shelf(..))) {
            return;
        }
        if let Some((want, slice)) = self.waiting.pop_front() {
            self.active = Some(Active {
                want,
                slice,
                held: Vec::new(),
            });
            self.read_on(context);
        }
    }

    fn read_on(&self, context: &mut Context) {
        if let (Some(active), Some(Source::Shelf(name, _))) = (&self.active, &self.source) {
            let held = u32::try_from(active.held.len()).unwrap_or(u32::MAX);
            let left = active.slice.length.saturating_sub(held);
            let most = u32::try_from(MAX_SHELF_CHUNK).unwrap_or(u32::MAX);
            context.shelf().read(
                name.as_str(),
                active.slice.offset.saturating_add(held),
                left.min(most),
            );
        }
    }

    pub(crate) fn answer(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> Took {
        if !matches!(&self.source, Some(Source::Shelf(known, _)) if known == name) {
            return Took::Nothing;
        }
        let Some(mut active) = self.active.take() else {
            return Took::Nothing;
        };
        match result {
            StoreResult::ShelfRead { offset, bytes, .. } => {
                let held = u32::try_from(active.held.len()).unwrap_or(u32::MAX);
                if *offset != active.slice.offset.saturating_add(held) {
                    self.active = Some(active);
                    return Took::Nothing;
                }
                active.held.extend_from_slice(bytes);
                let whole = active.held.len() >= active.slice.length as usize;
                if !whole && !bytes.is_empty() {
                    self.active = Some(active);
                    self.read_on(context);
                    return Took::Nothing;
                }
                // A file that ends early is handed over as far as it goes,
                // and is found to be damaged by whoever reads the part.
                active.held.truncate(active.slice.length as usize);
                self.next(context);
                Took::Done(active.want, active.held)
            }
            StoreResult::Denied(error) => {
                self.next(context);
                Took::Failed(active.want, *error)
            }
            _ => {
                self.active = Some(active);
                Took::Nothing
            }
        }
    }
}
