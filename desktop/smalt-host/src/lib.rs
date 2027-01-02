//! What every window of Smalt has to know, whichever system it is on.
//!
//! A window draws and passes on what hands do. All else that a browser needs
//! beside its engine belongs here and is written once: what somebody means who
//! types something, the way through a tab, what is kept of it, how a page is
//! put together from its tiles, and how to talk to the engine.

pub mod address;
pub mod boards;
pub mod engine;
#[cfg(feature = "fetch")]
pub mod fetch;
pub mod frame;
pub mod glide;
pub mod library;
pub mod menu;
pub mod names;
pub mod plan;
pub mod tab;
pub mod trail;
/// The same file that the engine has, as both must read it alike.
#[path = "../../browse-macos/engine/src/wire.rs"]
pub mod wire;
