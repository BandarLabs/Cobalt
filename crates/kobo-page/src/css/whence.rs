//! From which sheet the address of a picture or a font is, for the server that
//! is asked for it.
//!
//! What a sheet from elsewhere asks for says that sheet's address, as far as the
//! sheet's own server lets it, and never the page's. By the time that something
//! is asked for only its address is left, so it is noted here whose that is.

use super::compute::addresses;
use super::rules::Sheet;
use crate::page::{page, Part};
use kobo_js::{Marker, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// A page that makes up addresses without end is not followed for ever.
const MOST: usize = 4000;

#[derive(Default)]
struct Whence(HashMap<String, (Rc<str>, &'static str)>);
impl Part for Whence {
    fn weigh(&self) -> usize {
        self.0.keys().map(|k| k.len() + 80).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, _: &mut Marker) {}
}
fn bare(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}
/// Notes that a sheet names an address.
pub fn put(vm: &mut Vm, sheet: &Sheet, url: &str) {
    if sheet.href.is_none() || !url.starts_with("http") {
        return;
    }
    let all = &mut page(vm).part::<Whence>().0;
    if all.len() < MOST {
        all.insert(bare(url).into(), (sheet.base.clone(), sheet.policy()));
    }
}
/// The same for all those in what it says for a property.
pub fn note(vm: &mut Vm, sheet: &Sheet, says: &str) {
    if sheet.href.is_none() || !says.contains("url(") {
        return;
    }
    for url in named(&addresses(says, &sheet.base)) {
        put(vm, sheet, url);
    }
}
/// The addresses in a value that has them written out in full.
fn named(value: &str) -> impl Iterator<Item = &str> {
    let all = value.split("url(\"").skip(1);
    all.filter_map(|rest| rest.split_once('"').map(|x| x.0))
}
/// The sheet that names an address, and how much it lets be told of itself.
/// `None` when that is the page.
pub fn of(vm: &mut Vm, url: &str) -> Option<(Rc<str>, &'static str)> {
    page(vm).part_ref::<Whence>()?.0.get(bare(url)).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_addresses_in_a_value_are_found_one_after_the_other() {
        let full = addresses("url(a.png), url('b.png') 2px", "https://a.test/css/x.css");
        let all: Vec<&str> = named(&full).collect();
        assert_eq!(
            all,
            ["https://a.test/css/a.png", "https://a.test/css/b.png"]
        );
    }
}
