//! Brings a control of the painted page and Browse's own ways to fill it in
//! together: see [`crate::filling`] for how those look and what they do.

use crate::downloads::{download_label, download_name};
use crate::filling::{type_of, Did, Filling, Then};
use crate::scripted::{Keep, News, Scripted, Wishes};
use crate::{saved, Browser, View};
use kobo_page::control::Kind;
use kobo_page::fill::{Entry, Picked};
use kobo_sdk::{
    action_id, ActionId, Context, ScreenBuilder, ShelfDownload, ShelfProgress, StoreResult, Task,
    TaskId,
};
use std::collections::VecDeque;
use std::sync::Arc;

/// Milliseconds since 1970 on the reader's own clock, as a page counts days.
fn today() -> Option<f64> {
    let zone = saved::reader_clock().now().ok()?.utc_offset_minutes;
    Some(now()? + f64::from(zone) * 60_000.0)
}
/// The same as the rest of the world counts them.
#[expect(
    clippy::cast_precision_loss,
    reason = "it is exact for longer than there will be readers"
)]
fn now() -> Option<f64> {
    let now = saved::reader_clock().now().ok()?.unix_millis;
    (now > 0).then_some(now as f64)
}

/// Files that were picked for a page and are being read from the shelf.
pub(crate) struct Picking {
    node: u32,
    left: VecDeque<String>,
    /// The one that is read now.
    comes: Option<ShelfDownload>,
    done: Vec<Picked>,
}

impl Browser {
    /// Shows what can be sent, if a page has just asked for a file.
    pub(super) fn offer_files(&mut self, context: &mut Context) {
        let Some(filling) = self.filling.as_mut().filter(|f| f.wants_files()) else {
            return;
        };
        let files = self.downloads.files.iter();
        let files = files.map(|(key, size)| (key.clone(), download_label(key), *size));
        filling.offer(files, context.longest_body(), &context.metrics());
        self.show(context);
    }
    fn pick(&mut self, context: &mut Context, keys: Vec<String>) {
        let Some(filling) = &self.filling else {
            return;
        };
        self.picking = Some(Picking {
            node: filling.control.node,
            left: keys.into(),
            comes: None,
            done: Vec::new(),
        });
        self.pick_next(context);
    }
    /// Reads the next file, or hands all of them to the page.
    fn pick_next(&mut self, context: &mut Context) {
        let Some(picking) = &mut self.picking else {
            return;
        };
        if let Some(key) = picking.left.pop_front() {
            let longest = context.longest_body() as usize;
            let mut comes = ShelfDownload::new(key).at_most(longest);
            comes.start(context);
            picking.comes = Some(comes);
            self.show(context);
            return;
        }
        let (node, files) = (picking.node, std::mem::take(&mut picking.done));
        self.picking = None;
        self.filled_in(context, vec![(node, Entry::Files(files))], Then::Stay);
    }
    /// Takes a piece of a file. False when it is for somebody else.
    pub(super) fn picked_a_piece(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> bool {
        let Some(picking) = &mut self.picking else {
            return false;
        };
        let Some(comes) = &mut picking.comes else {
            return false;
        };
        if comes.name() != name {
            return false;
        }
        match comes.advance(context, result) {
            ShelfProgress::Elsewhere => return false,
            ShelfProgress::Moving { .. } => {}
            ShelfProgress::Done => {
                let data = picking.comes.take().map(ShelfDownload::take);
                let called = download_name(name);
                picking.done.push(Picked {
                    kind: type_of(&called).into(),
                    name: called,
                    modified: now().unwrap_or_default(),
                    data: Arc::new(data.unwrap_or_default()),
                });
                self.pick_next(context);
            }
            ShelfProgress::Failed(_) => {
                self.picking = None;
                self.filling = None;
                self.page_says = Some("The file could not be read.".into());
                self.show(context);
            }
        }
        true
    }

    /// Somebody tapped an element of the painted page. The page hears of it
    /// first, as it may have something of its own to show there.
    pub(super) fn tap_on_glass(&mut self, context: &mut Context, node: u32) {
        let Some(page) = &mut self.scripted else {
            return;
        };
        let control = page.control(node).filter(|c| !c.read_only);
        let typed = |k: Kind| {
            matches!(
                k,
                Kind::Line(_) | Kind::Secret(_) | Kind::Lines | Kind::Editor
            )
        };
        if control.as_ref().is_some_and(|c| !typed(c.kind)) {
            // A page that is told of this tap would open a list that is not
            // there to be seen.
            self.fill_in(context, node, String::new());
            return;
        }
        let own = control.as_ref().map(|c| c.node);
        let before = page.typed_in();
        let news = page.tap(context, node);
        // Pages put the focus in a field when the box around it is tapped.
        let to = own.or_else(|| page.typed_in().filter(|n| Some(*n) != before));
        let stays = matches!(
            news,
            None | Some(News::Nothing | News::Look | News::Page(_))
        );
        if let Some(to) = to.filter(|_| stays) {
            self.open_control(context, to, String::new());
        }
        if let Some(news) = news {
            self.page_news(context, news);
        }
        if self.filling.is_some() {
            self.show(context);
        }
    }

    /// Opens a control, with what the page has to say about it.
    fn fill_in(&mut self, context: &mut Context, node: u32, complaint: String) {
        self.open_control(context, node, complaint);
        self.show(context);
    }
    fn open_control(&mut self, context: &mut Context, node: u32, complaint: String) {
        let page = self.scripted.as_mut();
        let control = page.and_then(|p| p.control(node));
        self.filling = control.filter(|c| !c.read_only).map(|control| {
            Filling::new(control, today(), &context.metrics()).with_complaint(complaint)
        });
        if self.filling.as_ref().is_some_and(Filling::wants_files) {
            context.shelf().list();
        }
    }

    /// How to ask for a file the page in front wants kept, when its site knows
    /// who is asking. Without that an export of an account is a page to sign in
    /// on. `None` for a file that everybody gets, which comes in pieces.
    fn site_of_file(&mut self, url: &super::Url) -> Option<super::downloads::Site> {
        if !self.kept.cookies().is_open() {
            return None;
        }
        let (by, mut errand) = (self.who_leaves(), None);
        self.led(by, |browser| errand = browser.with_cookies(url, None));
        let errand = errand?;
        let is_known = errand.is_known(&mut self.kept.cookies());
        is_known.then(|| super::downloads::Site {
            errand: Box::new(errand),
            kept: self.kept.clone(),
        })
    }

    /// Does what the page wants of Browse besides showing another page.
    pub(super) fn see_to_wishes(&mut self, context: &mut Context) {
        let Some(page) = &mut self.scripted else {
            return;
        };
        let Wishes {
            wants,
            wrong,
            copied,
            keep,
        } = page.wishes();
        match keep {
            Some(Keep::Made(name, kind, bytes)) => {
                let bytes = Arc::try_unwrap(bytes).unwrap_or_else(|held| (*held).clone());
                self.downloads.keep(context, &name, kind.as_deref(), bytes);
            }
            Some(Keep::At(url, name)) => {
                let site = self.site_of_file(&url);
                self.downloads.keep_from_site(context, &url, &name, site);
            }
            None => {}
        }
        if let Some(text) = copied {
            self.copied = text;
        }
        // The page puts the focus in a field that will not do, so its keyboard
        // may be open by now.
        if let (Some(filling), Some(page)) = (&mut self.filling, &mut self.scripted) {
            if wrong == Some(filling.control.node) {
                filling.complain(page.complaint(filling.control.node));
                self.show(context);
                return;
            }
        }
        let busy = self.filling.is_some() || !self.on_glass() || self.address.is_open();
        if busy {
            return;
        }
        if let Some(node) = wrong {
            let why = self
                .scripted
                .as_mut()
                .map(|p| p.complaint(node))
                .unwrap_or_default();
            if let Some(glass) = &mut self.glass {
                glass.turn_to(node);
            }
            self.open_control(context, node, why.clone());
            if self.filling.is_none() && !why.is_empty() {
                self.page_says = Some(why);
            }
            self.show(context);
        } else if let Some(node) = wants {
            self.fill_in(context, node, String::new());
        }
    }

    /// Physical and on-screen keys share the same edit, including
    /// one-character fields which move focus when they receive a code.
    pub(super) fn filling_text(&mut self, context: &mut Context, text: &str) -> bool {
        if !self.filling.as_mut().is_some_and(|f| f.type_text(text)) {
            return false;
        }
        self.after_typing(context);
        true
    }

    fn after_typing(&mut self, context: &mut Context) {
        if self
            .filling
            .as_ref()
            .is_some_and(Filling::has_filled_its_box)
        {
            self.next_box(context);
            return;
        }
        if let Some(page) = &mut self.scripted {
            page.hears_a_key();
        }
        self.let_the_letter_go(context);
        self.show(context);
    }

    /// An action while a control is being filled in. True when that was all.
    pub(super) fn filling_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(filling) = &mut self.filling else {
            return false;
        };
        match filling.press(action, &self.copied) {
            Did::Changed => self.after_typing(context),
            Did::Over(entries, then) => self.filled_in(context, entries, then),
            Did::Files(keys) => self.pick(context, keys),
            Did::Nothing => {
                let own = filling.control.node;
                let typing = filling.keyboard().is_some();
                let glass = self.glass.as_ref().filter(|_| typing);
                let to = glass.and_then(|g| g.target(action)).map(|t| t.node);
                if let Some(to) = to.filter(|&to| to != own) {
                    self.leave_the_field(context);
                    self.tap_on_glass(context, to);
                    if self.filling.is_none() {
                        self.show(context);
                    }
                }
            }
        }
        true
    }
    /// Hands over the one letter of a box and follows the page to the next.
    fn next_box(&mut self, context: &mut Context) {
        let own = self.filling.as_ref().map(|f| f.control.node);
        self.leave_the_field(context);
        let to = self.scripted.as_mut().and_then(Scripted::typed_in);
        if let Some(to) = to.filter(|_| to != own) {
            self.open_control(context, to, String::new());
        }
        self.show(context);
    }
    /// What has been typed goes to the page, and the keyboard goes away.
    fn leave_the_field(&mut self, context: &mut Context) {
        let Some(filling) = self.filling.take() else {
            return;
        };
        let node = filling.control.node;
        let changed = filling
            .preview()
            .is_some_and(|field| field.text() != filling.control.value);
        let entries = filling.leave();
        if let Some(glass) = &mut self.glass {
            glass.turn_to(node);
        }
        if let Some(page) = &mut self.scripted {
            page.fill(context, &entries);
            if let Some(glass) = self.glass.as_mut().filter(|_| changed) {
                page.show_edit(glass);
            }
        }
        wiped(entries);
    }
    fn filled_in(&mut self, context: &mut Context, mut entries: Vec<(u32, Entry)>, then: Then) {
        self.picking = None;
        if self.who_said(context, &mut entries, then) {
            return;
        }
        let Some(filling) = self.filling.take() else {
            return;
        };
        let node = filling.control.node;
        let changed = filling.preview().is_some()
            && entries.iter().any(|(n, entry)| {
                *n == node && matches!(entry, Entry::Text(text) if *text != filling.control.value)
            });
        drop(filling);
        if let Some(glass) = &mut self.glass {
            glass.turn_to(node);
        }
        let mut news = None;
        if let Some(page) = &mut self.scripted {
            if !entries.is_empty() {
                page.fill(context, &entries);
            }
            if then == Then::Send {
                news = page.send_form(context, node);
            } else if changed {
                // Do not briefly put the old placeholder back while waiting
                // for the page's scripts and suggestions to settle.
                if let Some(glass) = &mut self.glass {
                    page.show_edit(glass);
                }
            }
        }
        wiped(entries);
        if let Then::Next(next) = then {
            self.open_control(context, next, String::new());
        }
        if let Some(news) = news {
            self.page_news(context, news);
        }
        if self.filling.is_none() {
            self.show_changed_page(context);
        }
        self.show(context);
    }

    /// Shows the control in front, if there is one.
    pub(super) fn show_filling(&mut self, context: &mut Context) -> bool {
        if self.filling.is_none() {
            return false;
        }
        if !matches!(self.view, View::Page) || self.address.is_open() {
            return false;
        }
        let metrics = context.metrics();
        let wide = self.scripted.as_mut().map_or(1.0, Scripted::wide);
        let is_for = |g: &crate::glass::Glass| g.is_for(&metrics, self.zoom, wide);
        if !self.glass.as_ref().is_some_and(is_for) {
            // The reader was turned, and the page has to be laid out again.
            self.leave_the_field(context);
            return false;
        }
        let color = self.pictures.colour();
        let (Some(filling), Some(glass), Some(page)) =
            (&self.filling, &mut self.glass, &mut self.scripted)
        else {
            return false;
        };
        if filling.keyboard().is_none() {
            let screen = filling.picker(&metrics).owns_back(true);
            context.set_screen(screen.build());
            return true;
        }
        let can_paste = !self.copied.is_empty();
        let above = || filling.above_page(ScreenBuilder::new("browser-painted-page").reading(true));
        let below = |builder| filling.below(builder, can_paste).owns_back(true);
        let height = glass.height_between(above(), below);
        glass.lift(Some(filling.control.node), height);
        if !glass.has_backdrop(height) {
            page.develop(glass);
        }
        let draft = filling.preview().map(|field| (filling.control.node, field));
        let builder = if glass.publish_edit(context, color, height, draft) {
            glass.between(above(), height)
        } else {
            above()
        };
        context.set_screen(below(builder).build());
        true
    }

    /// The last letter of a password is seen for a moment, so that whoever
    /// types on glass knows that they have hit the right key.
    fn let_the_letter_go(&mut self, context: &mut Context) {
        let Some(filling) = &mut self.filling else {
            return;
        };
        if filling.shows_a_letter() && self.peek.is_none() {
            self.peek = context.spawn(Task::Sleep { seconds: 1 });
            if self.peek.is_none() {
                filling.hide_the_letter();
            }
        }
    }
    /// True when the task that has ended was the one that hides that letter.
    pub(super) fn letter_goes(&mut self, context: &mut Context, task: TaskId) -> bool {
        if self.peek != Some(task) {
            return false;
        }
        self.peek = None;
        if let Some(filling) = self.filling.as_mut().filter(|f| f.shows_a_letter()) {
            filling.hide_the_letter();
            self.show(context);
        }
        true
    }

    /// The buttons at the side of a reader turn the pages of a long list.
    pub(super) fn filling_turns(&mut self, context: &mut Context, forward: bool) -> bool {
        let name = if forward {
            "fill-next"
        } else {
            "fill-previous"
        };
        self.filling_action(context, action_id(name))
    }
}
/// Lets go of what was entered, which may have been a password.
fn wiped(entries: Vec<(u32, Entry)>) {
    for (_, entry) in entries {
        if let Entry::Text(mut text) = entry {
            kobo_page::control::wipe(&mut text);
        }
    }
}
