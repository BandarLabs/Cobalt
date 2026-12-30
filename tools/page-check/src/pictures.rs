//! Decodes the pictures of a page.

use kobo_page::scene::pictures::Decoder;
use kobo_paint::raster::{Area, Drawings};
use kobo_paint::scene::Image;
use resvg::usvg::Tree;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub struct Files;
impl Decoder for Files {
    fn decode(
        &mut self,
        _: &str,
        file: Option<&[u8]>,
        need: [u32; 2],
        greys: bool,
    ) -> Option<Image> {
        kobo_paint::files::decode(file?, need, greys)
    }
}

/// Paints drawings. Pages show the same few icons again and again, so those
/// that have been read are kept.
#[derive(Default)]
pub struct Pens {
    read: RefCell<HashMap<Rc<str>, Option<Rc<Tree>>>>,
}
impl Pens {
    pub fn new() -> Pens {
        Pens::default()
    }
}
impl Drawings for Pens {
    fn draw(&self, svg: &Rc<str>, size: [u32; 2], part: Area) -> Option<Vec<u8>> {
        let mut read = self.read.borrow_mut();
        let make = || kobo_paint::pens::read(svg).map(Rc::new);
        let tree = read.entry(svg.clone()).or_insert_with(make).clone()?;
        kobo_paint::pens::paint(&tree, size, part)
    }
}
