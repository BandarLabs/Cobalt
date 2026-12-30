//! Reading the screen of a computer with Windows.
//!
//! What means the same on any computer is kept apart from what asks Windows,
//! so that it is held to its examples wherever the tests are run.

#[cfg(windows)]
pub mod desk;
#[cfg(windows)]
pub mod eyes;
pub mod images;
pub mod programs;
pub mod roles;
