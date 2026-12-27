//! Puts a printed page on the screen: how much room there is for it, the
//! picture it becomes, and the places on it that answer a tap.

use super::App;
use crate::pages::{Leaf, Press};
use crate::sheet::Type;
use kobo_sdk::{
    action_id, Chrome, Context, DisplayMetrics, PictureHandle, PictureLink, Screen, ScreenBuilder,
    TilePicture,
};
use kobo_ui::LayoutKind;

/// A stand-in to be measured, never shown.
const STAND_IN: PictureHandle = PictureHandle(u32::MAX);
/// Taller than any panel: a page takes whatever height is left for it.
const TALLEST_MM: u16 = 600;

/// The type, and the picture that is on the screen now.
#[derive(Default)]
pub struct Desk {
    face: Option<Type>,
    /// Two pictures take turns, so that the one being shown is never the one
    /// being drawn.
    showing: u16,
    /// What the last page says, for the tests to read.
    #[cfg(test)]
    pub words: String,
    /// How much of it fell off the page.
    #[cfg(test)]
    pub lost: usize,
}

/// The width and height left for a page under `top`. The runtime places
/// everything, so the layout itself is asked, with a stand-in too tall for it.
fn room(metrics: &DisplayMetrics, top: &ScreenBuilder, whole: bool) -> Option<(i32, i32)> {
    let picture = TilePicture::new(STAND_IN, 1, 20_000);
    let screen = top.clone().unframed_picture(picture, TALLEST_MM).build();
    let screen = if whole { bare(screen) } else { screen };
    // Alone on the page it has the whole of the panel. The bar over it has no
    // nodes of its own.
    if whole && screen.nodes.len() == 1 {
        return Some((metrics.width, metrics.height));
    }
    let layout = screen.layout_with(metrics, &Chrome::measuring(true));
    let place = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Picture(_)))?
        .rect;
    let height = if whole {
        metrics.height - place.y
    } else {
        place.height
    };
    Some((metrics.width, height))
}

/// A page with nothing over it until its top is tapped.
fn bare(screen: Screen) -> Screen {
    screen.with_reading(true).with_auto_hidden_top_bar(true)
}

impl App {
    /// Prints a page under `top`. Returns nothing when it cannot be, which
    /// leaves the caller to show the same things in rows.
    pub(super) fn printed(
        &mut self,
        context: &mut Context,
        top: ScreenBuilder,
        whole: bool,
        set: impl FnOnce(&Self, Press<'_>) -> Leaf,
    ) -> Option<Screen> {
        let metrics = context.metrics();
        let size =
            room(&metrics, &top, whole).filter(|(_, height)| *height > metrics.height / 4)?;
        let mut face = match self.press.face.take() {
            Some(face) => face,
            None => Type::new().ok()?,
        };
        let leaf = set(self, Press::new(&mut face, &metrics, size));
        self.press.face = Some(face);
        let printed = leaf.printed;
        #[cfg(test)]
        {
            self.press.words.clone_from(&printed.words);
            self.press.lost = printed.lost;
        }
        let handle = 3 - self.press.showing.clamp(1, 2);
        let picture = context.put_picture(
            // Type and rules, so a dark screen may reverse it with its text.
            PictureHandle::typeset(handle),
            printed.width,
            printed.height,
            printed.grey,
        )?;
        self.press.showing = handle;
        let links = printed
            .places
            .into_iter()
            .map(|place| PictureLink {
                action: action_id(&place.action),
                x: place.x,
                y: place.y,
                width: place.width,
                height: place.height,
            })
            .collect();
        self.page_count = leaf.pages;
        let mut screen = top
            .full_bleed_picture(picture, TALLEST_MM)
            .picture_links(links);
        if leaf.pages > 1 {
            screen = screen.page_turns("previous", "next");
        }
        *self.page_here() = leaf.page;
        self.jump = None;
        let screen = screen.build();
        Some(if whole { bare(screen) } else { screen })
    }

    /// Whether the page's typeface has the letters for these words.
    pub(super) fn can_set(&mut self, words: &str) -> bool {
        if self.press.face.is_none() {
            self.press.face = Type::new().ok();
        }
        self.press
            .face
            .as_ref()
            .is_some_and(|face| face.can_set(words))
    }
}
