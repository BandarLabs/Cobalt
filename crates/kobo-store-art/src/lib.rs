//! What the Store shows an app by: a part of the app's own screen, close
//! enough to be read at the size of a row, and whole screens for its page.
//!
//! They come with Cobalt, so the Store has them without a connection and
//! before anything is installed. An app published after this Cobalt has none
//! here, and the Store shows its mark instead.
//!
//! The pictures are cut by `tools/store-art/make.py`.

mod table;

use kobo_image::{decode_for_panel, Picture, PANEL_GREYS};
pub use table::SHOWN;

/// The pictures of one app.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub id: &'static str,
    /// What a colour panel lays under a picture that is ink on paper. One
    /// that has colours of its own has none.
    pub tint: Option<[u8; 3]>,
    square: &'static [u8],
    screens: &'static [&'static [u8]],
}

/// The pictures of the app called `id`.
#[must_use]
pub fn of(id: &str) -> Option<&'static Shown> {
    SHOWN
        .binary_search_by(|shown| shown.id.cmp(id))
        .ok()
        .map(|at| &SHOWN[at])
}

impl Shown {
    /// Its square, `side` pixels each way.
    #[must_use]
    pub fn square(&self, side: u32, colour: bool) -> Option<Picture> {
        let cut = cut(self.square, (side, side), colour && self.tint.is_none())?;
        let Some(tint) = self.tint.filter(|_| colour) else {
            return Some(cut);
        };
        let laid = |grey: &u8| {
            tint.map(|paper| u8::try_from(u16::from(paper) * u16::from(*grey) / 255).unwrap_or(255))
        };
        let rgb = cut.grey().iter().flat_map(laid).collect();
        Picture::from_rgb(side, side, rgb).ok()
    }

    /// How many of its screens there are to show.
    #[must_use]
    pub const fn screens(&self) -> usize {
        self.screens.len()
    }

    /// One of its screens, in `size` pixels.
    #[must_use]
    pub fn screen(&self, nth: usize, size: (u32, u32)) -> Option<Picture> {
        cut(self.screens.get(nth)?, size, false)
    }
}

fn cut(packed: &[u8], (width, height): (u32, u32), colour: bool) -> Option<Picture> {
    let mut cut = decode_for_panel(packed, colour)
        .ok()?
        .cover(width, height)
        .ok()?;
    if !colour {
        cut.dither(PANEL_GREYS);
    }
    Some(cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_is_found_by_its_name_and_its_pictures_open() {
        for shown in SHOWN {
            assert_eq!(of(shown.id).map(|it| it.id), Some(shown.id));
            for colour in [false, true] {
                let square = shown.square(108, colour).expect(shown.id);
                assert_eq!((square.width(), square.height()), (108, 108));
                assert_eq!(square.colour().is_some(), colour, "{}", shown.id);
            }
            assert!(shown.screens() > 0, "{}", shown.id);
            for nth in 0..shown.screens() {
                assert!(shown.screen(nth, (310, 419)).is_some(), "{}", shown.id);
            }
        }
        assert!(of("an-app-from-next-year").is_none());
    }
}
