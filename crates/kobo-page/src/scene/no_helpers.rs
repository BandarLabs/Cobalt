//! What stands for the helpers in a build without them. There can never be one,
//! so the compiler leaves out all that would ask it for something.

use kobo_paint::scene::{Frames, Loose, Place};
use std::sync::Arc;
use std::time::Duration;

/// Nothing makes any of these either, but what would be done with them is there.
#[allow(dead_code)]
pub enum Did {
    Made(Option<Loose>),
    Next(Option<(Loose, Duration, Box<dyn Frames>)>),
}
pub enum Helpers {}
impl Helpers {
    pub fn begin(&mut self, _: u64, _: Arc<Vec<u8>>, _: ([u32; 2], bool), _: bool) -> bool {
        match *self {}
    }
    pub fn opens(&mut self, _: u64, _: Arc<Vec<u8>>, _: ([u32; 2], bool), _: Place) {
        match *self {}
    }
    pub fn done(&self, _: bool) -> Option<(u64, Did)> {
        match *self {}
    }
    pub fn call_off(&self, _: impl Fn(u64) -> bool) -> Vec<u64> {
        match *self {}
    }
}
