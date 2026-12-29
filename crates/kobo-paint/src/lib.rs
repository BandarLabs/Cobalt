//! What a page looks like, from its boxes and styles to the pixels of the
//! panel.
//!
//! Three parts that know nothing of each other's insides. [`fonts`] finds
//! faces, measures text for the layout and shapes it. A [`scene::Scene`] says
//! what is to be painted, back to front, in CSS pixels of the whole page.
//! [`raster`] paints the part of a scene that is on the screen, at the
//! density of the panel. A page that is turned is only rastered again.

pub mod canvas;
pub mod careful;
mod dabs;
pub mod drawing;
#[cfg(feature = "files")]
pub mod files;
pub mod fonts;
mod lines;
#[cfg(feature = "drawings")]
pub mod pens;
pub mod raster;
pub mod scene;
#[cfg(test)]
mod trials;
pub mod turn;

pub use fonts::FontBook;
pub use raster::{raster, Bands, Drawings, Painter, Pixels, Window};
pub use scene::Scene;
