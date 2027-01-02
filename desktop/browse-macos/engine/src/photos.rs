//! The pixels of the pictures on the page.
//!
//! A photo takes as long to decode as many scripts take to run, so threads of
//! their own do it. Tiles that are seen are painted without what has not come
//! yet and once more when it has; what nobody sees yet waits for its pictures.
//! They are asked for by the page as a whole and not for each sheet of it, as
//! those that nobody asks for any more are not begun with.

use super::plates::{Plate, Way};
use super::View;
use kobo_page::ui;
use kobo_paint::raster::pixels;
use kobo_paint::scene::{Image, Item, Scene};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// While others are being decoded, those that are done are shown so long after
/// the last ones, a few at a time.
const TOGETHER: Duration = Duration::from_millis(60);
/// A page that is there already stays as it is for so long if the next picture
/// of it needs others. Most have come by then, and nothing flickers.
const HOLDS: Duration = Duration::from_millis(50);

/// From where to where on the page.
type Range = [f32; 2];

#[derive(Default)]
pub struct Photos {
    /// What the page is, and the same with pixels in it.
    of: Option<Rc<Scene>>,
    whole: Option<Rc<Scene>>,
    scale: f32,
    /// Where they are there, and whether that is what is on the screen.
    range: Option<Range>,
    is_screen: bool,
    got: HashMap<Rc<str>, Vec<([u32; 2], Image)>>,
    /// Some have come that no tile has yet.
    came: bool,
    together: Option<Instant>,
    /// Since when a new picture of the page waits for some.
    since: Option<Instant>,
    holds: bool,
    /// Where the screen was when tiles that lack some were looked at.
    looked: Option<f32>,
    /// When one that moves shows its next picture.
    pub next: Option<Instant>,
}
impl Photos {
    /// A new picture of the page has to wait a moment.
    pub fn holds(&self) -> bool {
        self.holds
    }
    /// They have to be asked for again.
    pub fn forget(&mut self) {
        self.range = None;
        self.came = true;
    }
    fn of(&self, address: &str, size: [u32; 2]) -> Option<&Image> {
        let all = self.got.get(address)?;
        all.iter().find(|i| i.0 == size).map(|i| &i.1)
    }
    /// Those between two heights of a sheet: which item, and its pixels.
    fn between<'a>(
        &'a self,
        p: &'a Plate,
        [top, bottom]: Range,
    ) -> impl Iterator<Item = (usize, Option<&'a Image>)> + 'a {
        let all = match p.scene.pictures.is_empty() {
            true => Vec::new(),
            false => p.bands.between(top, bottom),
        };
        all.into_iter().filter_map(move |i| {
            let i = i as usize;
            let Item::Image { to, .. } = &p.scene.items[i] else {
                return None;
            };
            let address = named(&p.scene, i)?;
            Some((i, self.of(address, pixels(to, self.scale))))
        })
    }
    /// Which have not come yet between two heights of a sheet.
    pub fn lacks(&self, p: &Plate, range: Range) -> Vec<Rc<str>> {
        let all = self.between(p, range).filter(|i| i.1.is_none());
        all.filter_map(|(i, _)| Some(source(&p.scene, i)?.address.clone()))
            .collect()
    }
    /// Puts them in a sheet, and gives back what was there. That has to go in
    /// again after painting, or no two scenes would be the same.
    pub fn put_in(&self, p: &mut Plate, range: Range) -> Vec<(usize, Image)> {
        let all = self.between(p, range);
        let all: Vec<_> = all.filter_map(|(i, a)| Some((i, a?.clone()))).collect();
        swap(p, all)
    }
}
/// Puts other pixels in a sheet, and gives back those that were there.
pub fn swap(p: &mut Plate, mut all: Vec<(usize, Image)>) -> Vec<(usize, Image)> {
    if all.is_empty() {
        return all;
    }
    let scene = Rc::make_mut(&mut p.scene);
    for (i, new) in &mut all {
        if let Some(Item::Image { image, .. }) = scene.items.get_mut(*i) {
            std::mem::swap(image, new);
        }
    }
    all
}
/// The address of a picture whose pixels are elsewhere.
pub fn named(s: &Scene, item: usize) -> Option<&str> {
    Some(&source(s, item)?.address)
}
fn source(s: &Scene, item: usize) -> Option<&kobo_paint::scene::Source> {
    if !matches!(s.items[item], Item::Image { .. }) {
        return None;
    }
    // They are in the order of the items.
    let at = s.pictures.binary_search_by_key(&item, |p| p.item).ok()?;
    s.pictures.get(at)
}

impl View {
    /// The screen and a tile more on each side.
    fn screen(&self) -> Range {
        let more = super::tiles::HIGH as f32 / self.scale;
        [self.top - more, self.top + self.size[1] as f32 + more]
    }
    /// Has the pictures of a part of a sheet decoded, if they are not there.
    pub(super) fn develops(&mut self, sheet: usize, [top, bottom]: Range) {
        let screen = self.screen();
        let high = self.size[1] as f32;
        let way = &self.tiles.plates()[sheet].way;
        let down = way.moved(self.top, self.top + high);
        let (top, bottom) = (top + down, bottom + down);
        if *way != Way::Page || (top < screen[1] && bottom > screen[0]) {
            let all = [top.min(screen[0]), bottom.max(screen[1])];
            return self.develop(all, all, true);
        }
        // What comes next that way goes along.
        let more = match top >= screen[1] {
            true => [top, top + high],
            false => [bottom - high, bottom],
        };
        self.develop([top, bottom], more, false);
    }
    fn develop(&mut self, need: Range, more: Range, is_screen: bool) {
        let Some(scene) = &self.scene else { return };
        let ph = &mut self.photos;
        let is_it = { ph.of.as_ref() }.is_some_and(|o| Rc::ptr_eq(o, scene));
        if !is_it || ph.scale != self.scale {
            (ph.of, ph.whole) = (Some(scene.clone()), Some(scene.clone()));
            (ph.scale, ph.range) = (self.scale, None);
            ph.got.clear();
        }
        let has = |r: Range| r[0] <= need[0] && r[1] >= need[1];
        if scene.pictures.is_empty() || ph.range.is_some_and(has) {
            return;
        }
        let Some(whole) = &mut ph.whole else { return };
        // This forgets that some have come.
        ph.came |= self.p.developed().0;
        self.p.develop(whole, more[0], more[1]);
        (ph.range, ph.is_screen) = (Some(more), is_screen);
        ph.got.clear();
        for s in &whole.pictures {
            let list = if s.fixed { &whole.fixed } else { &whole.items };
            if let Some(Item::Image { image, to, .. }) = list.get(s.item) {
                if !image.rgba.is_empty() {
                    let all = ph.got.entry(s.address.clone()).or_default();
                    all.push((pixels(to, self.scale), image.clone()));
                }
            }
        }
    }
    /// Whether a new picture of the page is to wait for those that it needs.
    pub(super) fn waits_for_pictures(&mut self) -> bool {
        self.photos.holds = false;
        if !self.shown {
            return false;
        }
        let screen = self.screen();
        if self.news && self.photos.since.is_none() {
            self.photos.range = None;
        }
        self.develop(screen, screen, true);
        if !self.p.awaits_pictures() {
            self.photos.since = None;
            if self.p.developed().0 {
                self.photos.range = None;
                self.develop(screen, screen, true);
            }
            return false;
        }
        // One that takes longer is waited for once and not for each step of
        // what moves beside it.
        let end = *self.photos.since.get_or_insert_with(Instant::now) + HOLDS;
        self.photos.holds = end > Instant::now();
        if self.photos.holds {
            self.due = Some(end);
        }
        self.photos.holds
    }
    /// Whether some on the screen are still being decoded. What comes after it
    /// has to wait for that.
    pub(super) fn awaits_the_screen(&mut self) -> bool {
        self.photos.is_screen && (self.p.awaits_pictures() || self.p.developed().0)
    }
    pub(super) fn awaits_pictures(&mut self) -> bool {
        self.p.awaits_pictures()
    }
    /// Goes on with the pictures that move, and has the parts of the tiles
    /// painted again that show them. Without tiles it is the whole window.
    pub(super) fn plays_pictures(&mut self) {
        self.photos.next = None;
        let is_seen = self.shown && !ui::is_hidden(self.p.page());
        if !is_seen || !self.p.has_moving_pictures() {
            return;
        }
        if !self.tiles.on {
            let played = self.p.play_pictures(Instant::now());
            self.photos.next = played.next;
            self.moved |= !played.others.is_empty();
            return;
        }
        let screen = self.screen();
        if !self.photos.is_screen || self.photos.range.is_none() {
            // They stand still while it is something else that was asked for.
            self.photos.range = None;
            self.develop(screen, screen, true);
        }
        let played = self.p.play_pictures(Instant::now());
        self.photos.next = played.next;
        if played.others.is_empty() && played.over.is_empty() {
            return;
        }
        self.photos.range = None;
        self.develop(screen, screen, true);
        let is_on = |all: &[Rc<str>], name: &str| all.iter().any(|a| **a == *name);
        self.tiles
            .shows_others(&|n| is_on(&played.others, n), Some(self.top));
        // What nobody sees is as it was until the last one is there.
        self.tiles.shows_others(&|n| is_on(&played.over, n), None);
        self.tiles.is_asked();
        self.moved = true;
    }
    /// Has tiles painted again whose pictures have come.
    pub(super) fn hears_of_pictures(&mut self) {
        self.photos.came |= self.p.developed().0;
        let screen = self.screen();
        if self.photos.came {
            let at = self.photos.together.map(|t| t + TOGETHER);
            let is_early = |at: &Instant| *at > Instant::now();
            if let Some(at) = at.filter(is_early).filter(|_| self.p.awaits_pictures()) {
                self.due = Some(self.due.map_or(at, |d| d.min(at)));
                return;
            }
            let ph = &mut self.photos;
            (ph.came, ph.together, ph.range) = (false, Some(Instant::now()), None);
            if ph.is_screen {
                self.develop(screen, screen, true);
                self.tiles.finds_filled(&self.photos);
            }
            self.tiles.has_work();
        }
        // What was painted ahead when there was no room for all of them gets
        // them once it is seen.
        if self.photos.looked != Some(self.top) && self.tiles.lacks_some(self.top) {
            self.photos.looked = Some(self.top);
            self.develop(screen, screen, true);
            self.tiles.finds_filled(&self.photos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::plates::split;
    use super::*;
    use kobo_paint::scene::{Rect, Shape, Source};

    /// A page with a picture at each of these heights.
    fn sheet(heights: &[f32]) -> Plate {
        let mut scene = Scene {
            size: [400.0, 2000.0],
            ..Scene::default()
        };
        for (n, y) in heights.iter().enumerate() {
            let to = Rect {
                at: [0.0, *y],
                size: [100.0, 50.0],
            };
            scene.items.push(Item::Image {
                image: Image {
                    size: [0; 2],
                    rgba: Rc::new([]),
                },
                to,
                shown: Shape {
                    rect: to,
                    ..Shape::default()
                },
                repeats: [false; 2],
                pixelated: false,
            });
            scene.pictures.push(Source {
                item: n,
                fixed: false,
                address: format!("/{n}").into(),
            });
        }
        let all = split(&Rc::new(scene), [400.0, 600.0], &mut Default::default());
        all.into_iter().next().expect("it has one sheet")
    }
    fn with(all: &[(&str, [u32; 2])]) -> Photos {
        let got = all.iter().map(|(address, size)| {
            let image = Image {
                size: *size,
                rgba: Rc::new([7; 4]),
            };
            ((*address).into(), vec![(*size, image)])
        });
        Photos {
            scale: 2.0,
            got: got.collect(),
            ..Photos::default()
        }
    }

    #[test]
    fn a_sheet_lacks_those_that_are_not_there_in_the_size_it_shows_them() {
        let p = sheet(&[0.0, 100.0, 1000.0]);
        assert_eq!(with(&[]).lacks(&p, [0.0, 200.0]).len(), 2);
        assert_eq!(with(&[]).lacks(&p, [900.0, 1100.0]).len(), 1);
        let some = with(&[("/0", [200, 100]), ("/1", [100, 50])]);
        assert_eq!(some.lacks(&p, [0.0, 200.0]), ["/1".into()]);
    }
    #[test]
    fn a_sheet_is_as_it_was_once_its_pixels_are_out_of_it_again() {
        let mut p = sheet(&[0.0, 100.0]);
        let before = p.scene.clone();
        let was = with(&[("/1", [200, 100])]).put_in(&mut p, [0.0, 200.0]);
        assert_eq!(was.len(), 1);
        let has = |i: usize| matches!(&p.scene.items[i], Item::Image { image, .. } if !image.rgba.is_empty());
        assert_eq!([has(0), has(1)], [false, true]);
        assert!(*p.scene != *before);
        swap(&mut p, was);
        assert!(*p.scene == *before);
    }
}
