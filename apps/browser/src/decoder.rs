//! Pixels for the pictures of a painted page.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use kobo_page::scene::pictures::Decoder;
use kobo_paint::careful::or_none;
use kobo_paint::raster::{Area, Drawings};
use kobo_paint::scene::Image;
use resvg::usvg::Tree;

/// How large a picture says that it is, by the first bytes of its file.
pub(crate) fn size(file: &[u8]) -> Option<(u32, u32)> {
    or_none(|| kobo_image::size(file).ok())
}

pub(crate) struct Files;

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

/// Drawings, with those last painted kept as they were read: a page has the
/// same few again and again, and its next screen too.
#[derive(Default)]
pub(crate) struct Drawn {
    read: RefCell<VecDeque<Reading>>,
}

/// A drawing's file, and what it was read as if it could be.
type Reading = (Rc<str>, Option<Rc<Tree>>);

/// How many of them are kept.
const KEPT: usize = 24;

impl Drawn {
    fn tree(&self, svg: &Rc<str>) -> Option<Rc<Tree>> {
        let mut read = self.read.borrow_mut();
        if let Some(at) = read.iter().position(|(own, _)| Rc::ptr_eq(own, svg)) {
            return read[at].1.clone();
        }
        let tree = kobo_paint::pens::read(svg).map(Rc::new);
        if read.len() == KEPT {
            read.pop_front();
        }
        read.push_back((Rc::clone(svg), tree.clone()));
        tree
    }
}

impl Drawings for Drawn {
    fn draw(&self, svg: &Rc<str>, size: [u32; 2], part: Area) -> Option<Vec<u8>> {
        kobo_paint::pens::paint(&*self.tree(svg)?, size, part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let grey = vec![120; (width * height) as usize];
        kobo_image::encode_png_grey(width, height, &grey).unwrap()
    }

    #[test]
    fn a_picture_is_no_larger_than_its_place_and_takes_a_byte_for_each_grey() {
        let image = Files.decode("", Some(&png(400, 200)), [100, 50], true);
        let image = image.unwrap();
        assert_eq!(image.size, [100, 50]);
        assert_eq!(image.rgba.len(), 100 * 50);
        assert_eq!(image.colors().next(), Some([120, 120, 120, 255]));
    }

    #[test]
    fn what_is_no_picture_is_none() {
        assert!(Files
            .decode("", Some(b"not a picture"), [9, 9], true)
            .is_none());
        assert!(Files.decode("", None, [9, 9], true).is_none());
    }

    #[test]
    fn a_drawing_fills_the_size_it_is_given_and_a_part_of_it_is_that_part() {
        let svg: Rc<str> = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2 1'>\
             <rect x='1' width='1' height='1' fill='red'/></svg>"
            .into();
        let drawn = Drawn::default();
        let whole = Area {
            left: 0,
            top: 0,
            right: 20,
            bottom: 10,
        };
        let pixels = drawn.draw(&svg, [20, 10], whole).unwrap();
        assert_eq!(pixels.len(), 20 * 10 * 4);
        assert_eq!(pixels[..4], [0; 4]);
        assert_eq!(pixels[19 * 4..20 * 4], [255, 0, 0, 255]);
        let right = Area { left: 10, ..whole };
        let pixels = drawn.draw(&svg, [20, 10], right).unwrap();
        assert!(pixels.chunks(4).all(|dot| dot == [255, 0, 0, 255]));
    }

    #[test]
    fn a_small_drawing_that_asks_for_all_the_memory_is_left_out() {
        let svg: Rc<str> = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>\
             <pattern id='p' width='90000' height='90000' patternUnits='userSpaceOnUse'>\
             <path d='M0 0h9v9'/></pattern><rect width='9' height='9' fill='url(#p)'/></svg>"
            .into();
        let part = Area {
            left: 0,
            top: 0,
            right: 90,
            bottom: 90,
        };
        assert!(Drawn::default().draw(&svg, [90, 90], part).is_none());
    }
}
