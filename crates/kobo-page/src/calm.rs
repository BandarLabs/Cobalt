//! Whether a page still does anything that somebody could notice.
//!
//! Many pages keep a reader busy for a minute after the last thing on the
//! screen has changed: they count who looks at what, and get ready what nobody
//! has asked for. [`Calm`] adds up the work a page has done since anything of
//! it was new. The program decides what to make of that. It hears of nothing a
//! script could find out, and it never ends one.

use crate::live::LivePage;
use kobo_paint::raster::places;
use kobo_paint::scene::{Color, Item};
use kobo_paint::Scene;
use std::rc::Rc;
use std::time::Duration;

/// What a page looks like between two heights.
#[derive(Debug, PartialEq)]
struct View {
    /// What all of it is painted on. A page can change nothing but this.
    ground: Color,
    items: Vec<Item>,
    fixed: Vec<Item>,
    /// Those whose pixels are not among the items.
    pictures: Vec<(u32, Rc<str>)>,
}
impl View {
    /// Compare borrowed items first. A page that has done nothing visible
    /// needs no new copies of text runs, pictures or fixed bars.
    fn update(last: &mut Option<View>, scene: &Scene, items: &[usize], fixed: &[usize]) -> bool {
        let moving = || items.iter().map(|&i| &scene.items[i]);
        let still = || fixed.iter().map(|&i| &scene.fixed[i]);
        let pictures = || {
            scene.pictures.iter().filter_map(|p| {
                let indices = if p.fixed { fixed } else { items };
                let at = indices.binary_search(&p.item).ok()?;
                Some((
                    if p.fixed { u32::MAX } else { at as u32 },
                    p.address.clone(),
                ))
            })
        };
        if let Some(old) = last {
            if old.ground == scene.ground
                && old.items.len() == items.len()
                && old.fixed.len() == fixed.len()
                && old.items.iter().eq(moving())
                && old.fixed.iter().eq(still())
                && old.pictures.iter().cloned().eq(pictures())
            {
                return false;
            }
        }
        *last = Some(View {
            ground: scene.ground,
            items: moving().cloned().collect(),
            fixed: still().cloned().collect(),
            pictures: pictures().collect(),
        });
        true
    }
}

/// A paint band can extend hundreds of pixels below the glass. Use the same
/// transformed bounds as the painter, then keep each item in only one list.
fn divide(items: &[Item], top: f32, height: f32) -> (Vec<usize>, Vec<usize>) {
    let bottom = top + height;
    let bounds = places(&items.iter().collect::<Vec<_>>(), Some([top, bottom]));
    let mut visible = Vec::new();
    let mut nearby = Vec::new();
    for (i, [left, y, right, end]) in bounds.into_iter().enumerate() {
        if left > right || end <= top - height || y >= bottom + height {
            continue;
        }
        if end > top && y < bottom {
            visible.push(i);
        } else {
            nearby.push(i);
        }
    }
    (visible, nearby)
}

/// After so much work a page is asked whether it was for something.
const OFTEN: Duration = Duration::from_millis(200);

/// How much a page has worked since anything was new on it.
#[derive(Debug, Default)]
pub struct Calm {
    worked: Duration,
    /// What has come since, and has yet to be looked at.
    unsure: Duration,
    /// The most listeners it has had. While it adds more, it may be making
    /// something work that a tap would find dead.
    listeners: usize,
    /// A screen above and below the glass: where a reader
    /// is about to be, so that work for it was for something.
    nearby: Option<View>,
    /// What is on the glass alone, which is all a reader who only watches
    /// can see change.
    glass: Option<View>,
}
impl Calm {
    /// Something has happened that the page may have an answer to, so no more
    /// than this counts of the work so far.
    pub fn ease(&mut self, to: Duration) {
        self.worked = self.worked.min(to);
        self.unsure = Duration::ZERO;
    }
    /// The page has worked for so long. `waits` when it still waits for
    /// something other than pictures.
    pub fn add(&mut self, page: &mut LivePage, took: Duration, waits: bool) {
        // Work beside an open request says nothing yet. Pages that count who
        // looks at them have one open every other moment, so it is no news
        // either: what an answer leads to is.
        if waits {
            return;
        }
        // To count them takes a while, and a step may be over in no time.
        self.unsure += took;
        if self.unsure < OFTEN {
            return;
        }
        let took = std::mem::take(&mut self.unsure);
        let listeners = page.page().listeners.values().map(Vec::len).sum();
        let grows = listeners > self.listeners + self.listeners / 100 + 4;
        if grows {
            self.listeners = listeners;
        }
        let stage = page.loading();
        if grows || !stage.loaded || stage.scripts > 0 {
            self.worked = Duration::ZERO;
        } else {
            self.worked += took;
        }
    }
    /// This is what the page looks like now, on glass so high that begins at
    /// `top`. Whether anything on that glass is new, for a program that lets
    /// a page go on for as long as it has something to show for it. What
    /// changes a screen further up or down ends the count of idle work, as a
    /// reader may be about to turn to it, but it is not something shown: a
    /// page that counts below the glass would otherwise keep a reader awake
    /// for as long as it is open, with nothing to be seen of it.
    pub fn saw(&mut self, scene: &Scene, top: f32, height: u32) -> bool {
        let height = height as f32;
        let (visible, nearby) = divide(&scene.items, top, height);
        let (fixed, _) = divide(&scene.fixed, 0.0, height);
        let is_new = View::update(&mut self.glass, scene, &visible, &fixed);
        let changed_nearby = View::update(&mut self.nearby, scene, &nearby, &[]);
        if is_new || changed_nearby {
            self.worked = Duration::ZERO;
        }
        is_new
    }
    pub fn worked(&self) -> Duration {
        self.worked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{Options, Status};
    use crate::net::Offline;
    use kobo_paint::fonts::FontBook;

    const SECOND: Duration = Duration::from_secs(1);

    fn page(html: &str) -> LivePage {
        let options = Options {
            book: Some(Rc::new(FontBook::new())),
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
        p.read(html);
        p.end();
        rest(&mut p);
        p
    }
    fn rest(p: &mut LivePage) {
        while p.step(Duration::ZERO) == Status::Busy {}
    }
    fn look(calm: &mut Calm, p: &mut LivePage) -> bool {
        let scene = p.scene().expect("it is laid out");
        calm.saw(&scene, 0.0, 700)
    }

    #[test]
    fn only_what_changes_on_the_glass_is_something_new_to_whoever_watches() {
        // The second line is a screen and a half down: near enough that work
        // for it counts as work for something, and still where nobody sees.
        let mut p = page("<p id=a>one<div style='height:1100px'></div><p id=b>below");
        let mut calm = Calm::default();
        assert!(
            look(&mut calm, &mut p),
            "a page is new when it is first seen"
        );
        assert!(!look(&mut calm, &mut p));
        calm.add(&mut p, SECOND, false);
        _ = p.eval("b.textContent = 'counted where nobody looks'");
        assert!(!look(&mut calm, &mut p));
        assert_eq!(calm.worked(), Duration::ZERO);
        _ = p.eval("a.textContent = 'two'");
        assert!(look(&mut calm, &mut p));
    }

    #[test]
    fn the_rest_of_the_last_paint_band_does_not_keep_a_page_awake() {
        let mut p = page(
            "<p>one</p><div id=b style='position:absolute;top:820px;width:10px;height:10px;background:red'></div>",
        );
        let mut calm = Calm::default();
        assert!(look(&mut calm, &mut p));
        calm.add(&mut p, SECOND, false);
        _ = p.eval("b.style.background = 'blue'");
        assert!(!look(&mut calm, &mut p));
        assert_eq!(calm.worked(), Duration::ZERO);
        _ = p.eval("b.style.transform = 'translateY(-150px)'");
        assert!(look(&mut calm, &mut p));
    }

    #[test]
    fn a_page_that_changes_only_what_it_is_painted_on_shows_something_new() {
        let mut p = page("<body style='background:#fff'><p>one");
        let mut calm = Calm::default();
        look(&mut calm, &mut p);
        calm.add(&mut p, SECOND, false);
        _ = p.eval("document.body.style.background = '#000'");
        assert!(look(&mut calm, &mut p));
        assert_eq!(calm.worked(), Duration::ZERO);
    }

    #[test]
    fn work_that_changes_nothing_in_view_adds_up() {
        let mut p = page("<p id=a>one<div style='height:9000px'></div><p id=b>far away");
        let mut calm = Calm::default();
        look(&mut calm, &mut p);
        for _ in 0..3 {
            calm.add(&mut p, SECOND, false);
        }
        _ = p.eval("b.textContent = 'changed where nobody is'");
        look(&mut calm, &mut p);
        assert_eq!(calm.worked(), SECOND * 3);
        _ = p.eval("a.textContent = 'two'");
        look(&mut calm, &mut p);
        assert_eq!(calm.worked(), Duration::ZERO);
    }

    #[test]
    fn work_that_waits_or_gets_things_ready_to_be_tapped_does_not_count() {
        let mut p = page("<p>one");
        let mut calm = Calm::default();
        calm.add(&mut p, SECOND, false);
        assert_eq!(calm.worked(), SECOND);
        // It may be waiting for the very thing somebody came for.
        calm.add(&mut p, SECOND, true);
        assert_eq!(calm.worked(), SECOND);
        _ = p.eval("for (let i = 0; i < 9; i++) document.body.addEventListener('click', () => i)");
        calm.add(&mut p, SECOND, false);
        assert_eq!(calm.worked(), Duration::ZERO);
        calm.add(&mut p, SECOND, false);
        assert_eq!(calm.worked(), SECOND);
    }
}
