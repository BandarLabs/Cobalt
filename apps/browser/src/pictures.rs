//! Pictures for the page being read.
//!
//! A page's layout already holds room for each picture whose size the page
//! declared, so fetching one never moves a word. What is left is deciding
//! which pictures to fetch and turning the bytes into panel greys.
//!
//! Only pictures on the screen being read are asked for, and only so many.
//! A picture is a separate request over a slow radio, and a long article can
//! carry dozens; fetching the ones nobody turns to would spend the battery on
//! nothing.

use std::collections::BTreeMap;

use kobo_paint::careful::or_none;
use kobo_sdk::{Context, Header, Task, TaskId, TaskOutcome};
use kobo_web_layout::picture_handle;

/// Pictures asked for per screen. A screen holds two or three at most at
/// [`kobo_web_layout::PICTURE_MAX_MM`]; the cap is for pages that declare
/// many tiny-but-not-too-tiny images in a row.
pub const MAX_PER_SCREEN: usize = 6;

/// Pictures asked for per page, however far the reader turns.
pub const MAX_PER_PAGE: usize = 48;

/// What the decoder reads quickly. Asking for these only keeps a server that
/// can convert (Wikipedia's can) from sending AVIF, which takes three times as
/// long as JPEG and is read for the sites that have nothing else.
const ACCEPT: &str =
    "image/jpeg,image/png;q=0.9,image/webp;q=0.9,image/svg+xml;q=0.8,image/gif;q=0.7";

/// The ending of a format the decoder does not read, so it is not fetched at
/// all.
const UNREADABLE: &str = ".ico";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Fetching(TaskId),
    /// Coming off the shelf, fitted and reduced when it was first shown.
    Reading,
    Shown(u32, u32),
    /// Refused, unreachable or undecodable. Hide the frame and keep any caption.
    Failed,
}

#[derive(Debug, Default)]
pub struct Pictures {
    /// Whether the panel shows colour. Until the reader says, pictures are
    /// grey, which every panel can show.
    colour: bool,
    waiting_for_slot: bool,
    states: BTreeMap<usize, State>,
    local: Vec<usize>,
    formulae: BTreeMap<kobo_ui::PictureHandle, std::sync::Arc<[u8]>>,
    /// Shelf keys being read, and the image each is for.
    reading: BTreeMap<String, usize>,
}

/// The shelf key a fitted picture is kept under. The room is part of it:
/// the same picture at another text size is fitted afresh.
#[must_use]
pub fn shelf_key(url: &str, width: u32, height: u32, colour: bool) -> String {
    let kind = if colour { "rgb" } else { "grey" };
    // Earlier fitted images baked white artwork onto white paper.
    format!("picture:{kind}:v2:{width}x{height}:{url}")
}

impl Pictures {
    /// Selects the format for future picture preparations. The caller must
    /// clear old picture state and re-request visible images on a change.
    pub fn set_colour(&mut self, colour: bool) {
        self.colour = colour;
    }

    #[must_use]
    pub const fn colour(&self) -> bool {
        self.colour
    }

    /// Forgets every picture: cancels what is on its way and releases what
    /// the runtime is holding. For a new page.
    /// Returns the shelf keys that were being read, to stop.
    pub fn clear(&mut self, context: &mut Context) -> Vec<String> {
        self.draw_formulae(context, &[]);
        self.waiting_for_slot = false;
        self.local.clear();
        for (image, state) in std::mem::take(&mut self.states) {
            match state {
                State::Fetching(task) => context.cancel(task),
                State::Shown(..) => context.drop_picture(picture_handle(image)),
                State::Reading | State::Failed => {}
            }
        }
        std::mem::take(&mut self.reading).into_keys().collect()
    }

    #[must_use]
    pub fn state(&self, image: usize) -> Option<State> {
        self.states.get(&image).copied()
    }

    /// Only publish ink needed on the visible screen. A reflow or new
    /// document can reuse the same handle for a different expression.
    pub fn draw_formulae(&mut self, context: &mut Context, pieces: &[kobo_web_layout::Piece]) {
        let mut visible = BTreeMap::new();
        for piece in pieces {
            let kobo_web_layout::Piece::Prose(runs) = piece else {
                continue;
            };
            for (tile, pixels) in runs.iter().filter_map(|r| r.formula.as_ref()?.ink.as_ref()) {
                visible.insert(tile.handle, (tile.source, pixels));
            }
        }
        self.formulae.retain(|handle, old| {
            if visible
                .get(handle)
                .is_some_and(|(_, new)| std::sync::Arc::ptr_eq(old, new))
            {
                return true;
            }
            context.drop_picture(*handle);
            false
        });
        for (handle, ((w, h), pixels)) in visible {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.formulae.entry(handle) {
                if context.put_picture(handle, w, h, pixels.to_vec()).is_some() {
                    entry.insert(pixels.clone());
                }
            }
        }
    }

    pub const fn waiting_for_slot(&self) -> bool {
        self.waiting_for_slot
    }

    /// Keep decoded local pixels only while their page is visible.
    pub fn draw_local(
        &mut self,
        context: &mut Context,
        images: &[&kobo_web_document::ImageRef],
        wanted: &[usize],
        rooms: &BTreeMap<usize, (u32, u32)>,
    ) {
        self.local.retain(|image| {
            if wanted.contains(image) {
                return true;
            }
            if matches!(self.states.remove(image), Some(State::Shown(..))) {
                context.drop_picture(picture_handle(*image));
            }
            false
        });
        for &i in wanted.iter().take(MAX_PER_SCREEN) {
            let Some(image) = images.get(i).filter(|im| im.local.is_some()) else {
                continue;
            };
            if self.states.contains_key(&i) {
                continue;
            }
            let Some(&room) = rooms.get(&i) else { continue };
            if matches!(
                image.local,
                Some(kobo_web_document::LocalPicture::Svg(_, Some(_)))
            ) {
                continue;
            }
            self.publish_local(context, i, crate::local_art::draw(image, room));
        }
    }

    pub fn publish_local(&mut self, context: &mut Context, i: usize, art: Option<Prepared>) {
        let tile = art.and_then(|p| put(context, i, p.width, p.height, p.colour, p.pixels));
        self.states.insert(
            i,
            tile.map_or(State::Failed, |t| State::Shown(t.source.0, t.source.1)),
        );
        self.local.push(i);
    }

    /// Asks for the pictures `wanted` names that have not been asked for,
    /// within the caps. `source` gives an image's address. `kept` is tried
    /// first: it starts reading a kept copy and returns its key, or `None`
    /// when there is none.
    pub fn want(
        &mut self,
        context: &mut Context,
        wanted: &[usize],
        source: impl Fn(usize) -> Option<String>,
        mut kept: impl FnMut(&mut Context, usize, &str) -> Option<String>,
    ) {
        self.waiting_for_slot = false;
        for &image in wanted.iter().take(MAX_PER_SCREEN) {
            if self.states.len() >= MAX_PER_PAGE {
                return;
            }
            if self.states.contains_key(&image) {
                continue;
            }
            let Some(url) = source(image) else {
                continue;
            };
            let path = url
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if path.ends_with(UNREADABLE) {
                self.states.insert(image, State::Failed);
                continue;
            }
            if let Some(key) = kept(context, image, &url) {
                self.reading.insert(key, image);
                self.states.insert(image, State::Reading);
                continue;
            }
            // A full task pool is temporary. Recompute the visible images
            // when a slot opens, so a page turn also drops stale requests.
            if context.tasks_in_flight() >= context.tasks_at_once() {
                self.waiting_for_slot = true;
                return;
            }
            let task = context.spawn(Task::Fetch {
                url,
                offset: 0,
                max_bytes: u32::try_from(kobo_image::MAX_SOURCE_BYTES).unwrap_or(u32::MAX),
                credential: None,
                headers: vec![Header::new("Accept", ACCEPT)],
            });
            let state = task.map_or(State::Failed, State::Fetching);
            self.states.insert(image, state);
        }
    }

    /// Forgets one picture, so it is asked for again next time it is wanted.
    pub fn forget(&mut self, image: usize) {
        self.states.remove(&image);
        self.reading.retain(|_, reading| *reading != image);
    }

    /// Whether `key` is a shelf read of ours.
    #[must_use]
    pub fn reads(&self, key: &str) -> bool {
        self.reading.contains_key(key)
    }

    /// A kept picture came off the shelf, or `None` when it could not be
    /// read. Returns whether there is now something new to draw.
    pub fn off_shelf(&mut self, context: &mut Context, key: &str, blob: Option<&[u8]>) -> bool {
        let Some(image) = self.reading.remove(key) else {
            return false;
        };
        let shown = blob.and_then(unpack).and_then(|picture| {
            put(
                context,
                image,
                picture.width,
                picture.height,
                picture.colour,
                picture.pixels.to_vec(),
            )
        });
        if let Some(tile) = shown {
            self.states
                .insert(image, State::Shown(tile.source.0, tile.source.1));
            true
        } else {
            // Asked for from the site next time it is wanted.
            self.states.remove(&image);
            false
        }
    }

    /// The image a task was fetching, if it was one of these.
    #[must_use]
    pub fn fetching(&self, task: TaskId) -> Option<usize> {
        self.states
            .iter()
            .find(|(_, state)| **state == State::Fetching(task))
            .map(|(image, _)| *image)
    }

    /// Takes a fetched picture, fits it to the `room` the layout gave it and
    /// hands it to the runtime. Returns the fitted picture, packed for the
    /// shelf, when there is now something new to draw.
    pub fn arrived(
        &mut self,
        context: &mut Context,
        image: usize,
        outcome: TaskOutcome,
        room: Option<(u32, u32)>,
    ) -> Option<Vec<u8>> {
        let packed = match (outcome, room) {
            (TaskOutcome::Completed(bytes), Some((width, height))) => {
                prepare_for(&bytes, width, height, self.colour).and_then(|picture| {
                    let packed = pack(&picture);
                    put(
                        context,
                        image,
                        picture.width,
                        picture.height,
                        picture.colour,
                        picture.pixels,
                    )
                    .map(|tile| (packed, tile.source))
                })
            }
            _ => None,
        };
        if let Some((bytes, (width, height))) = packed {
            self.states.insert(image, State::Shown(width, height));
            Some(bytes)
        } else {
            self.states.insert(image, State::Failed);
            None
        }
    }
}

fn put(
    context: &mut Context,
    image: usize,
    width: u32,
    height: u32,
    colour: bool,
    pixels: Vec<u8>,
) -> Option<kobo_sdk::TilePicture> {
    if colour {
        context.put_colour_picture(picture_handle(image), width, height, pixels)
    } else {
        context.put_picture(picture_handle(image), width, height, pixels)
    }
}

/// A picture fitted to its room, ready for the panel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Prepared<P = Vec<u8>> {
    pub width: u32,
    pub height: u32,
    /// Three bytes a pixel, red, green and blue, rather than one grey.
    pub colour: bool,
    pub pixels: P,
}

/// Decodes, fits and reduces a picture to the panel's greys.
#[cfg(test)]
pub(crate) fn prepare(bytes: &[u8], width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
    prepare_for(bytes, width, height, false)
        .map(|picture| (picture.width, picture.height, picture.pixels))
}

/// Convert an already complete, bounded CSS paint list to the existing
/// panel-picture format. The caller must first prove whole-page layout and
/// paint: this does not make the background-only preview a browser page.
/// A confirmed colour-panel identity is required before `colour` may be true.
/// The runtime's per-picture byte ceiling applies to both panel formats.
// Not wired into the shipping reader until a full CSS page passes layout,
// text, paint and viewport checks; exercised by the browser's color tests.
#[allow(dead_code)]
pub(crate) fn prepare_css_tile(
    list: &kobo_web_document::display_list::DisplayList,
    width: u32,
    height: u32,
    colour: bool,
) -> Option<Prepared> {
    let pixels = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    let byte_count = pixels.checked_mul(if colour { 3 } else { 1 })?;
    if pixels == 0 || byte_count > kobo_sdk::MAX_PICTURE_BYTES {
        return None;
    }
    let rgba = list
        .rasterize(
            width,
            height,
            kobo_web_document::display_list::Rgb(255, 255, 255),
        )
        .ok()?;
    let mut rgb = Vec::new();
    rgb.try_reserve_exact(pixels.checked_mul(3)?).ok()?;
    for pixel in rgba.chunks_exact(4) {
        rgb.extend_from_slice(&pixel[..3]);
    }
    if colour {
        return Some(Prepared {
            width,
            height,
            colour: true,
            pixels: rgb,
        });
    }
    let mut picture = kobo_image::Picture::from_rgb(width, height, rgb).ok()?;
    picture.dither(kobo_image::PANEL_GREYS);
    Some(Prepared {
        width,
        height,
        colour: false,
        pixels: picture.into_grey(),
    })
}

/// Decodes and fits a picture for a panel with or without colour. A colour
/// panel still gets grey for a picture that has no colour in it, at a
/// third of the bytes.
pub(crate) fn prepare_for(bytes: &[u8], width: u32, height: u32, colour: bool) -> Option<Prepared> {
    or_none(|| made_for(bytes, width, height, colour))
}
fn made_for(bytes: &[u8], width: u32, height: u32, colour: bool) -> Option<Prepared> {
    let decoded = if crate::svg_image::sniff(bytes) {
        crate::page_images::svg_picture(bytes)?
    } else if !crate::image_supply::supported_raster(bytes) {
        return None;
    } else {
        kobo_image::decode_for_reader(bytes, colour).ok()?
    };
    let mut picture = decoded.fit_enlarging(width, height).ok()?;
    let (width, height) = (picture.width(), picture.height());
    if colour && picture.colour().is_some() {
        // The controller quantises colour against its own filter; dithering
        // the grey first would put the grain in twice.
        let rgb = picture.into_colour()?;
        return Some(Prepared {
            width,
            height,
            colour: true,
            pixels: rgb,
        });
    }
    picture.dither(kobo_image::PANEL_GREYS);
    Some(Prepared {
        width,
        height,
        colour: false,
        pixels: picture.into_grey(),
    })
}

const PACKED_GREY: &[u8; 4] = b"KGR1";
const PACKED_RGB: &[u8; 4] = b"KRG1";

/// A fitted picture as kept on the shelf: a tag naming grey or colour, the
/// size, the pixels.
#[must_use]
pub fn pack(picture: &Prepared) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + picture.pixels.len());
    out.extend_from_slice(if picture.colour {
        PACKED_RGB
    } else {
        PACKED_GREY
    });
    out.extend_from_slice(&picture.width.to_le_bytes());
    out.extend_from_slice(&picture.height.to_le_bytes());
    out.extend_from_slice(&picture.pixels);
    out
}

/// Reads a kept picture back, refusing one whose size does not match its
/// pixels: a torn write must not reach the panel as a skewed picture.
#[must_use]
pub fn unpack(blob: &[u8]) -> Option<Prepared<&[u8]>> {
    let (colour, rest) = if let Some(rest) = blob.strip_prefix(PACKED_GREY) {
        (false, rest)
    } else {
        (true, blob.strip_prefix(PACKED_RGB)?)
    };
    let (width, rest) = rest.split_first_chunk::<4>()?;
    let (height, pixels) = rest.split_first_chunk::<4>()?;
    let width = u32::from_le_bytes(*width);
    let height = u32::from_le_bytes(*height);
    let area = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(if colour { 3 } else { 1 })?;
    (width > 0 && height > 0 && pixels.len() == area).then_some(Prepared {
        width,
        height,
        colour,
        pixels,
    })
}
