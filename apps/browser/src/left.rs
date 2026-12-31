//! The page that was in front before this one, kept as it was.
//!
//! Back is what readers press most after a link, and to load a page again
//! takes its server, the radio and all of its scripts once more. So the last
//! page that was left stays in memory, standing still, and Back or Forward has
//! it at once with everything that was typed or opened on it. Only one, only
//! where a lot of memory is free, and it is the first thing to go when memory
//! is short.

use super::{glass, room, scripted, Browser, Loaded, View};
use kobo_sdk::Context;
use kobo_ui::DisplayMetrics;
use kobo_web_document::Url;

/// The next page may need as much as this beside it.
const ROOM: usize = 128 << 20;

pub(crate) struct Left {
    /// Where it is in the history.
    position: usize,
    url: Url,
    metrics: DisplayMetrics,
    zoom: u16,
    opened_at: Option<usize>,
    blocks_ads: bool,
    page: scripted::Scripted,
    glass: glass::Glass,
    /// What Browse knows of it beside that. It stays where it is until the
    /// next page takes its place, as that may never come.
    loaded: Option<Loaded>,
}

impl Browser {
    /// Puts the page in front aside, as another one is about to be asked for.
    /// `stepped_from` is where it is in the history, if that has moved on.
    pub(crate) fn put_aside(&mut self, context: &mut Context, stepped_from: Option<usize>) {
        let now = self.history.position();
        // To load a page again is to want another one in its place.
        if stepped_from == Some(now) || self.plain || self.guards_page || self.window.is_some() {
            return;
        }
        let is_whole = |loaded: &&Loaded| loaded.full.is_none();
        let Some(url) = self.loaded.as_ref().filter(is_whole).map(|l| l.url.clone()) else {
            return;
        };
        if self.glass.is_none() || !self.scripted.as_ref().is_some_and(|page| page.url == url) {
            return;
        }
        // The one before that goes in any case.
        drop(self.kept.left().take());
        if !room::is_there(ROOM) {
            return;
        }
        let (Some(mut page), Some(glass)) = (self.scripted.take(), self.glass.take()) else {
            return;
        };
        if !page.stand_still(context) {
            return;
        }
        glass.drop_ahead();
        let left = Left {
            position: stepped_from.unwrap_or(now),
            url,
            metrics: context.metrics(),
            zoom: self.zoom,
            opened_at: self.opened_at,
            blocks_ads: self.page_blocks_ads,
            page,
            glass,
            loaded: None,
        };
        *self.kept.left() = Some(Box::new(left));
    }

    /// Another page is about to take the place of what Browse knows of the
    /// one that was put aside.
    pub(crate) fn hand_to_left(&mut self) {
        if let Some(left) = self.kept.left().as_mut() {
            if left.loaded.is_none() {
                left.loaded = self.loaded.take();
            }
        }
    }

    /// Shows the page that was put aside, if the history has moved from `from`
    /// to just that one. The one in front takes its place.
    pub(crate) fn bring_back(&mut self, context: &mut Context, url: &Url, from: usize) -> bool {
        let at = self.history.position();
        let fits = |left: &Left| {
            left.position == at
                && left.url == *url
                && left.metrics == context.metrics()
                && left.loaded.is_some()
                && left.blocks_ads == self.blocks_ads.get()
        };
        if from == at || self.plain || !self.kept.left().as_deref().is_some_and(fits) {
            return false;
        }
        let Some(left) = self.kept.left().take() else {
            return false;
        };
        self.put_aside(context, Some(from));
        self.begin_navigation(context);
        self.clock.stop(context);
        self.hand_to_left();
        self.clear_page(context);
        self.loaded = left.loaded;
        self.stand_up(context, left.page, left.glass);
        self.zoom = left.zoom;
        self.opened_at = left.opened_at;
        self.page_blocks_ads = left.blocks_ads;
        self.guards_page = false;
        true
    }

    /// The page that was to come has not, and the one in front goes on.
    pub(crate) fn stay(&mut self, context: &mut Context) {
        let is_in_front = |left: &mut Box<Left>| left.loaded.is_none();
        let left = self.kept.left().take_if(is_in_front);
        if let Some(left) = left.filter(|_| self.scripted.is_none()) {
            self.stand_up(context, left.page, left.glass);
        }
    }

    fn stand_up(
        &mut self,
        context: &mut Context,
        mut page: scripted::Scripted,
        glass: glass::Glass,
    ) {
        page.go_on_living(context);
        self.scripted = Some(page);
        // The page that was left for it has been on the glass since.
        glass.forget();
        self.glass = Some(glass);
        self.to_paint = true;
        self.view = View::Page;
    }
}
