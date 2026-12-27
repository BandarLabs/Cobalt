//! What stands for the helpers in a build without them. There can never be one,
//! so the compiler leaves out all that would ask it for something.

use kobo_paint::scene::Loose;
use std::sync::Arc;

pub enum Helpers {}
impl Helpers {
    pub fn begin(&mut self, _: u64, _: Arc<Vec<u8>>, _: ([u32; 2], bool), _: bool) -> bool {
        match *self {}
    }
    pub fn done(&self, _: bool) -> Option<(u64, Option<Loose>)> {
        match *self {}
    }
    pub fn call_off(&self, _: impl Fn(u64) -> bool) -> Vec<u64> {
        match *self {}
    }
}
