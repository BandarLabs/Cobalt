//! Works out what somebody is reading on a computer, and writes it as a page.
//!
//! A window is read the way a program that speaks it aloud reads it: as a
//! tree of headings, paragraphs, links and pictures, each with a place on the
//! screen. The tree comes from whatever the system calls accessibility, and
//! everything after that is the same on any of them. It is told from work
//! ([`judge`]), cleared of what is sold in it ([`adverts`]) and laid over it
//! ([`notices`]), and written out ([`writer`]).
//!
//! The Mac app has these rules in Swift. Both are held to the same examples,
//! so that one page reads the same whichever computer it was open on.

#[cfg(any(target_os = "linux", windows, test))]
mod address;
pub mod adverts;
#[cfg(any(target_os = "linux", windows))]
mod drawing;
pub mod engine;
pub mod flowing;
pub mod glance;
pub mod judge;
pub mod lighten;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::desk as desktop;
pub mod notices;
pub mod office;
pub mod pdf;
pub mod piece;
pub mod policy;
pub mod scene;
pub mod stirring;
pub mod styled;
pub mod viewer;
#[cfg(any(windows, test))]
pub mod windows;
#[cfg(windows)]
pub use windows::desk as desktop;
pub mod writer;

#[cfg(test)]
mod tests;

pub use glance::Glance;
pub use judge::Reading;
pub use piece::{Kind, Piece, Rect, Role};
pub use policy::{Standing, Target};
pub use writer::Written;
