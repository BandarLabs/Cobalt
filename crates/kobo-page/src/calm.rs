//! Whether a page still does anything that somebody could notice.
//!
//! Many pages keep a reader busy for a minute after the last thing on the
//! screen has changed: they count who looks at what, and get ready what nobody
//! has asked for. [`Calm`] adds up the work a page has done since anything of
//! it was new. The program decides what to make of that. It hears of nothing a
//! script could find out, and it never ends one.

use crate::live::LivePage;
use kobo_paint::scene::Item;
use kobo_paint::{Bands, Scene};
use std::rc::Rc;
use std::time::Duration;

/// What is on the glass, and a screen above and below it.
#[derive(Debug, PartialEq)]
struct View {
    items: Vec<Item>,
    fixed: Vec<Item>,
    /// Those whose pixels are not among the items.
    pictures: Vec<(u32, Rc<str>)>,
}
impl View {
    fn of(scene: &Scene, top: f32, height: f32) -> View {
        // Bands are coarse, and it does no harm to look a little further.
        let all = Bands::of(scene).between(top - height, top + height * 2.0);
        let mut pictures = Vec::new();
        for p in &scene.pictures {
            let at = u32::try_from(p.item).unwrap_or(u32::MAX);
            if p.fixed {
                pictures.push((u32::MAX, p.address.clone()));
            } else if let Ok(at) = all.binary_search(&at) {
                pictures.push((u32::try_from(at).unwrap_or(u32::MAX), p.address.clone()));
            }
        }
        let item = |&at: &u32| scene.items.get(at as usize).cloned();
        View {
            items: all.iter().filter_map(item).collect(),
            fixed: scene.fixed.clone(),
            pictures,
        }
    }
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
    view: Option<View>,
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
    /// `top`. Whether anything of it is new, for a program that lets a page
    /// go on for as long as it has something to show for it.
    pub fn saw(&mut self, scene: &Scene, top: f32, height: u32) -> bool {
        let view = Some(View::of(scene, top, height as f32));
        let is_new = view != self.view;
        if is_new {
            self.worked = Duration::ZERO;
            self.view = view;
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
    fn look(calm: &mut Calm, p: &mut LivePage) {
        let scene = p.scene().expect("it is laid out");
        calm.saw(&scene, 0.0, 700);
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
