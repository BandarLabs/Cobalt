//! What lets a site work without the network: `caches`, and service workers.
//!
//! All of it is behind the feature `offline`. Without that nothing here is
//! built and a page finds none of these names.

pub mod cache;
pub mod shelf;
#[cfg(test)]
mod tests;

use crate::error::dom_error;
use crate::page::page;
use kobo_dom::Text;
use kobo_js::{Res, Vm};

/// The interfaces from here that workers have as well as windows.
pub static NAMES: &[&str] = &["Cache", "CacheStorage"];

/// Whether something is kept under a name that is for what is here, which no
/// page may use for a database.
pub fn is_kept_as(name: &Text) -> bool {
    shelf::PREFIX
        .bytes()
        .enumerate()
        .all(|(i, b)| i < name.len() && name.at(i) == u16::from(b))
}
/// Under which name the running window or worker keeps things. A frame of
/// another site has one of its own for each site it stands in.
pub fn origin(vm: &mut Vm) -> Res<String> {
    let origin = match crate::handler::page_origin(vm) {
        o if o == "null" => {
            let message = "This page cannot keep anything.";
            return Err(dom_error(vm, "SecurityError", message));
        }
        o => o,
    };
    let r = vm.realm();
    Ok(crate::asker::kept_for(page(vm), r, origin))
}
/// Fills a window or a worker with what belongs here.
pub fn install(vm: &mut Vm) {
    if crate::window::is_secure(vm) {
        cache::install(vm);
    }
}
