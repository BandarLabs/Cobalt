//! A live page on the glass, painted from its own styles.
//!
//! The page engine says what is to be painted. This cuts it into screens,
//! since a panel of electronic ink turns pages better than it scrolls, sends
//! one screen at a time to be painted, and finds the element under a tap.

use crate::decoder::Drawn;
use crate::page_mode::{frame, height_on, height_over, pad_link_targets, PageMode, HANDLE};
use crate::InlineField;
use kobo_paint::raster::{Bands, Last, Painter};
use kobo_paint::scene::Target;
use kobo_paint::{FontBook, Scene, Window};
use kobo_sdk::keyboard::Keyboard;
use kobo_sdk::{
    action_id, ActionId, Context, DisplayMetrics, PictureLink, ScreenBuilder, TilePicture,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// CSS pixels to an inch of what the interface is laid out at when nothing is
/// enlarged: two dots for each on a panel of 300 to the inch. A phone shows
/// about as much of a page on the same size of glass, and letters are as large
/// on a panel with fewer dots.
const TO_AN_INCH: f32 = 150.0;

/// The most of a screen left empty so that nothing is cut in two. Something
/// taller than that is cut after all.
const EMPTY: f32 = 0.25;

/// The part of a screen that a line of text is lower than. Lines are kept whole
/// also where a picture or a box beside them has to be cut.
const LINE: f32 = 0.1;

/// How long one screen may be painted. Heavy pages take two or three seconds
/// on a reader. One that takes longer than this was made to, or as good as,
/// and nothing else can be done while it is painted.
const PATIENCE: Duration = Duration::from_secs(10);

pub(crate) struct Glass {
    scene: Rc<Scene>,
    /// What of the scene is where, so that a screen need not go through all.
    bands: Bands,
    /// Keeps the letters it has drawn for the next screen.
    painter: RefCell<Painter>,
    /// What was painted last, without its dots, which have gone to the panel.
    /// It tells whether a page that has changed looks any different here.
    last: RefCell<Option<Last>>,
    /// The cropped page behind the keyboard, kept only while editing.
    preview: Option<(EntryRect, Vec<u8>)>,
    fonts: Rc<FontBook>,
    metrics: DisplayMetrics,
    zoom: u16,
    /// How many times wider than the screen its window is.
    wide: f32,
    /// The room for the page in dots.
    room: (u32, u32),
    /// Dots to a CSS pixel, with the zoom.
    scale: f32,
    /// Where each screen begins, in CSS pixels.
    tops: Vec<f32>,
    screen: usize,
    /// Where the glass begins instead while a field further down is typed in.
    lifted: Option<f32>,
    /// What is on the glass: where it begins and how high it is.
    sent: Cell<Option<(u32, u32)>>,
    /// The page has changed since then.
    is_old: Cell<bool>,
    pub(crate) patience: Duration,
    /// A screen was not finished in that time.
    gave_up: Cell<bool>,
}

/// The width in CSS pixels a page is laid out for, and the height of a screen.
pub(crate) fn size(metrics: &DisplayMetrics, zoom: u16) -> Option<(u32, u32)> {
    let (width, height) = PageMode::viewport(metrics, "", zoom)?;
    let scale = scale(metrics, zoom);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a panel has a few thousand dots"
    )]
    let css = |dots: u32| (dots as f32 / scale).round() as u32;
    Some((css(width), css(height)))
}

/// Dots of the panel to one CSS pixel at this zoom.
pub(crate) fn dots(metrics: &DisplayMetrics, zoom: u16) -> f64 {
    f64::from(scale(metrics, zoom))
}

fn scale(metrics: &DisplayMetrics, zoom: u16) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a few hundred dots")]
    let to_an_inch = metrics.pixels_per_inch.clamp(75, 600) as f32;
    to_an_inch / TO_AN_INCH * f32::from(zoom.max(25)) / 100.0
}

pub(crate) fn target_action(node: u32) -> ActionId {
    action_id(&format!("glass-{node}"))
}

/// What a screen looks like.
enum Dots {
    New(Vec<u8>),
    /// Those that are on the glass already.
    AsTheyWere,
}

/// Drops the picture that a page is on, and has the page know of it.
pub(crate) fn let_go(context: &mut Context, glass: Option<&Glass>) {
    context.drop_picture(HANDLE);
    if let Some(glass) = glass {
        glass.forget();
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "places on a panel of a few thousand dots, cut to it before"
)]
impl Glass {
    pub(crate) fn new(
        scene: Rc<Scene>,
        fonts: Rc<FontBook>,
        metrics: &DisplayMetrics,
        zoom: u16,
        wide: f32,
    ) -> Option<Self> {
        let room = PageMode::viewport(metrics, "", zoom)?;
        let scale = scale(metrics, zoom) / wide;
        let tops = cuts(&scene, room.1 as f32 / scale, 0.0);
        let mut painter = Painter::with_drawings(Box::new(Drawn::default()));
        // A reader has electronic paper, whether it shows colors or greys.
        painter.set_paper(true);
        Some(Self {
            bands: Bands::of(&scene),
            painter: RefCell::new(painter),
            last: RefCell::new(None),
            preview: None,
            scene,
            fonts,
            metrics: *metrics,
            zoom,
            wide,
            room,
            scale,
            tops,
            screen: 0,
            lifted: None,
            sent: Cell::new(None),
            is_old: Cell::new(false),
            patience: PATIENCE,
            gave_up: Cell::new(false),
        })
    }

    /// Takes over what the page looks like now and stays at the same place, or
    /// goes to this one.
    pub(crate) fn change(&mut self, scene: Rc<Scene>, to: Option<f32>) {
        self.scene = scene;
        self.bands = Bands::of(&self.scene);
        self.is_old.set(true);
        let top = self.tops[self.screen];
        self.begin_at(to.unwrap_or(top));
    }
    /// Has a screen begin at this height of the page, and turns to it. A
    /// heading that a link leads to is at the top then, and not wherever the
    /// screen that it falls on happens to have it.
    pub(crate) fn begin_at(&mut self, y: f32) {
        self.tops = cuts(&self.scene, self.room.1 as f32 / self.scale, y);
        // It may begin a little above that.
        self.go_to(y);
    }

    pub(crate) fn is_for(&self, metrics: &DisplayMetrics, zoom: u16, wide: f32) -> bool {
        self.metrics == *metrics && self.zoom == zoom && (self.wide - wide).abs() < 0.001
    }
    /// How far down the page the glass is, from 0 to 1.
    pub(crate) fn part(&self) -> f32 {
        self.top() / self.scene.size[1].max(1.0)
    }
    pub(crate) fn go_to_part(&mut self, part: f32) {
        self.go_to(part * self.scene.size[1]);
    }
    pub(crate) fn screens(&self) -> usize {
        self.tops.len()
    }
    /// Which of its screens is on the glass, from 0.
    pub(crate) fn at(&self) -> usize {
        self.screen
    }
    /// The upper edge of what is on the glass, in CSS pixels.
    pub(crate) fn top(&self) -> f32 {
        self.lifted.unwrap_or(self.tops[self.screen])
    }
    #[cfg(test)]
    pub(crate) fn scene(&self) -> &Scene {
        &self.scene
    }
    pub(crate) fn scene_mut(&mut self) -> &mut Rc<Scene> {
        // On another part of the page it is of no use, and as long as it has
        // the scene too that would be copied to be changed.
        let here = self.sent.get().map(|(top, _)| top);
        if here != Some(self.top().to_bits()) {
            *self.last.get_mut() = None;
        }
        &mut self.scene
    }
    /// The lower edge of it. A line or a picture that has no room on this
    /// screen is seen as far as it goes, as in any window, and the next screen
    /// begins with all of it.
    pub(crate) fn bottom(&self) -> f32 {
        let full = self.top() + self.room.1 as f32 / self.scale;
        if self.lifted.is_some() {
            return full.min(self.scene.size[1]);
        }
        full
    }

    /// Turns to the screen that shows this height of the page.
    pub(crate) fn go_to(&mut self, y: f32) {
        self.screen = self
            .tops
            .partition_point(|top| *top <= y + 0.5)
            .saturating_sub(1);
    }
    /// False at either end.
    pub(crate) fn turn(&mut self, forward: bool) -> bool {
        let to = if forward {
            self.screen + 1
        } else {
            match self.screen.checked_sub(1) {
                Some(to) => to,
                None => return false,
            }
        };
        if to >= self.tops.len() {
            return false;
        }
        self.screen = to;
        true
    }

    /// Turns to the screen that an element begins on.
    pub(crate) fn turn_to(&mut self, node: u32) {
        if self.preview.take().is_some() {
            self.forget();
        }
        self.lifted = None;
        let found = self.scene.targets.iter().find(|t| t.node == node);
        if let Some(y) = found.filter(|t| !t.fixed).map(|t| t.rect.at[1]) {
            self.go_to(y);
        }
    }
    /// Brings an element into the upper part of the page, which is all that a
    /// keyboard leaves of it. `None` goes back to where the screen begins.
    pub(crate) fn lift(&mut self, node: Option<u32>, height: u32) {
        let node = node.and_then(|n| self.scene.targets.iter().find(|t| t.node == n));
        let Some(target) = node.filter(|t| !t.fixed) else {
            self.lifted = None;
            return;
        };
        let from = self.tops[self.screen];
        let (y, tall) = (target.rect.at[1], target.rect.size[1]);
        let seen = height as f32 / self.scale;
        // Its name mostly stands above it.
        let over = (seen / 3.0).min(60.0);
        self.lifted = (y - over < from || y + tall > from + seen).then(|| (y - over).max(0.0));
    }

    /// The element a tap on this action was meant for.
    pub(crate) fn target(&self, action: ActionId) -> Option<&Target> {
        self.on_screen()
            .map(|(target, _)| target)
            .find(|target| target_action(target.node) == action)
    }

    /// What can be tapped on this screen, and where on it, in dots.
    fn on_screen(&self) -> impl Iterator<Item = (&Target, [f32; 4])> {
        let (top, bottom) = (self.top(), self.bottom());
        self.scene
            .targets
            .iter()
            .enumerate()
            .filter_map(move |(nth, target)| {
                let [x, mut y] = target.rect.at;
                let [w, h] = target.rect.size;
                if target.fixed {
                    if self.screen > 0 {
                        return None;
                    }
                    y += top;
                } else if let Some(stick) = target.stick.filter(|_| self.screen == 0) {
                    y += stick.moved(top, bottom);
                }
                let (from, to) = (y.max(top), (y + h).min(bottom));
                let (left, right) = (x.max(0.0), (x + w).min(self.room.0 as f32 / self.scale));
                if to - from < 1.0 || right - left < 1.0 {
                    return None;
                }
                if self.is_covered(nth, [left, from, right, to]) {
                    return None;
                }
                let dots = [left, from - top, right, to - top].map(|v| v * self.scale);
                Some((target, dots))
            })
    }

    /// Whether a window or a menu lies over all that is seen of a target, at
    /// this place of the page. A tap is not for what is beneath it.
    fn is_covered(&self, nth: usize, [left, from, right, to]: [f32; 4]) -> bool {
        self.scene.covers.iter().any(|cover| {
            let [x, mut y] = cover.rect.at;
            let [w, h] = cover.rect.size;
            if cover.fixed {
                y += self.top();
            }
            nth < cover.over as usize
                && !(cover.fixed && self.screen > 0)
                && x <= left + 0.5
                && y <= from + 0.5
                && x + w >= right - 0.5
                && y + h >= to - 0.5
        })
    }

    fn links(&self, height: u32) -> Vec<PictureLink> {
        use kobo_paint::scene::TargetKind;

        let mut visible = Vec::new();
        for (target, [left, top, right, bottom]) in self.on_screen() {
            let (x, y) = (left as u32, top as u32);
            let right = (right.ceil() as u32).min(self.room.0);
            let bottom = (bottom.ceil() as u32).min(height);
            if right <= x || bottom <= y {
                continue;
            }
            visible.push((
                target.kind,
                PictureLink {
                    action: target_action(target.node),
                    x,
                    y,
                    width: right - x,
                    height: bottom - y,
                },
            ));
        }
        // The smallest last, as a finger hits the last of those that lie on
        // each other: a button within a card that can be tapped as a whole is
        // what was meant then, and so is a field within its label.
        visible.sort_by_key(|(_, link)| std::cmp::Reverse(link.width * link.height));
        // A page full of small links should not make its wide search field
        // or submit button untappable. Drop the largest in each group first
        // without changing which of two overlapping targets wins.
        let mut excess = visible.len().saturating_sub(kobo_ui::MAX_PICTURE_LINKS);
        for kind in [
            TargetKind::Link,
            TargetKind::Press,
            TargetKind::Choice,
            TargetKind::Entry,
        ] {
            if excess == 0 {
                break;
            }
            visible.retain(|(k, _)| {
                if *k == kind && excess > 0 {
                    excess -= 1;
                    false
                } else {
                    true
                }
            });
        }
        let mut links: Vec<_> = visible.into_iter().map(|(_, link)| link).collect();
        pad_link_targets(
            &mut links,
            self.room.0,
            height,
            self.metrics.pixels_per_inch,
        );
        links
    }

    /// The element that answers a finger on the middle of this one.
    #[cfg(test)]
    pub(crate) fn finger_on(&self, node: u32) -> Option<u32> {
        let links = self.links(self.room.1);
        let own = links.iter().find(|l| l.action == target_action(node))?;
        let (x, y) = (own.x + own.width / 2, own.y + own.height / 2);
        let holds = |l: &&PictureLink| {
            (l.x..l.x + l.width).contains(&x) && (l.y..l.y + l.height).contains(&y)
        };
        let hit = links.iter().rfind(holds)?.action;
        let targets = self.scene.targets.iter();
        { targets }
            .find(|t| target_action(t.node) == hit)
            .map(|t| t.node)
    }

    /// How much of the page is seen above a keyboard.
    fn seen(&self, keyboard: Option<&Keyboard>) -> u32 {
        let height = self.room.1;
        let Some(keyboard) = keyboard else {
            return height;
        };
        let room = height_over(keyboard, self.room, &self.metrics);
        room.map_or(1, |room| room.min(height).max(1))
    }

    pub(crate) fn screen(
        &self,
        title: &str,
        address: &str,
        keyboard: Option<&Keyboard>,
    ) -> ScreenBuilder {
        let height = self.seen(keyboard);
        frame(
            title,
            self.room.0,
            height,
            self.screen,
            self.screens(),
            address,
            keyboard.is_some(),
        )
        .picture_links(self.links(height))
    }

    /// How much of the page is seen between what stands above it and below.
    pub(crate) fn height_between(
        &self,
        above: ScreenBuilder,
        below: impl FnOnce(ScreenBuilder) -> ScreenBuilder,
    ) -> u32 {
        let (width, height) = self.room;
        let picture = TilePicture::new(HANDLE, width, height);
        let preview = below(above.unframed_picture(picture, 500)).build();
        height_on(&preview, &self.metrics).map_or(1, |room| room.min(height).max(1))
    }
    /// The page at that height, with all on it that can be tapped.
    pub(crate) fn between(&self, builder: ScreenBuilder, height: u32) -> ScreenBuilder {
        builder
            .full_bleed_picture(TilePicture::new(HANDLE, self.room.0, height), 500)
            .picture_links(self.links(height))
    }
    /// The active keyboard can keep its backdrop between keystrokes.
    pub(crate) fn has_backdrop(&self, height: u32) -> bool {
        self.is_there(height) && !self.is_old.get()
    }

    /// Reuse the page raster while typing. Overlay only the active field,
    /// leaving the page and its scripts untouched until the reader commits.
    pub(crate) fn publish_edit(
        &mut self,
        context: &mut Context,
        color: bool,
        height: u32,
        draft: Option<(u32, &InlineField)>,
    ) -> bool {
        let current = self.has_backdrop(height);
        let Some((rect, field)) =
            draft.and_then(|(node, field)| self.entry_rect(node, height).map(|rect| (rect, field)))
        else {
            if self.preview.take().is_some() {
                self.forget();
            } else if current {
                return true;
            }
            return self.publish_at(context, color, height);
        };
        let width = self.room.0 as usize;
        let channels = if color { 3 } else { 1 };
        let reuse = current
            && self.preview.as_ref().is_some_and(|(area, pixels)| {
                *area == rect && pixels.len() == width * height as usize * channels
            });
        if !reuse {
            self.forget();
            self.preview = None;
            let Some(Dots::New(pixels)) = self.pixels(height, color) else {
                self.gave_up.set(true);
                return false;
            };
            self.preview = Some((rect, pixels));
            self.is_old.set(false);
        }
        let Some((area, pixels)) = &mut self.preview else {
            return false;
        };
        // Shift and refused edits leave the picture unchanged. The native
        // keyboard still receives its own update.
        if !area.draw(pixels, width, channels, field) && reuse {
            return true;
        }
        let picture = pixels.clone();
        self.send(context, color, height, picture)
    }

    /// Use the unpadded hit box, in the same viewport as the picture.
    fn entry_rect(&self, node: u32, height: u32) -> Option<EntryRect> {
        let (_, [left, top, right, bottom]) = self.on_screen().find(|(target, _)| {
            target.node == node && target.kind == kobo_paint::scene::TargetKind::Entry
        })?;
        let x = left.ceil() as usize + 2;
        let y = top.ceil() as usize + 2;
        let w = (right as usize)
            .min(self.room.0 as usize)
            .checked_sub(x + 2)?;
        let h = (bottom as usize).min(height as usize).checked_sub(y + 2)?;
        (w >= 32 && (18..=240).contains(&h)).then_some(EntryRect { x, y, w, h })
    }

    fn is_there(&self, height: u32) -> bool {
        self.sent.get() == Some((self.top().to_bits(), height))
    }
    /// Something else has been in front, or the picture was let go of, so it
    /// has to be sent again even if the page is as it was.
    pub(crate) fn forget(&self) {
        self.sent.set(None);
    }

    /// Whether the page takes longer to paint than anybody would wait.
    pub(crate) fn gave_up(&self) -> bool {
        self.gave_up.get()
    }

    /// Paints the screen and sends it. False when there was no room for it or
    /// when it took too long.
    pub(crate) fn publish(
        &self,
        context: &mut Context,
        color: bool,
        keyboard: Option<&Keyboard>,
    ) -> bool {
        self.publish_at(context, color, self.seen(keyboard))
    }
    fn publish_at(&self, context: &mut Context, color: bool, height: u32) -> bool {
        let Some(pixels) = self.pixels(height, color) else {
            self.sent.set(None);
            self.gave_up.set(true);
            return false;
        };
        self.is_old.set(false);
        // The panel would only blink.
        let Dots::New(pixels) = pixels else {
            return true;
        };
        self.send(context, color, height, pixels)
    }
    fn send(&self, context: &mut Context, color: bool, height: u32, pixels: Vec<u8>) -> bool {
        self.sent.set(None);
        let width = self.room.0;
        let sent = if color {
            context.put_colour_picture(HANDLE, width, height, pixels)
        } else {
            context.put_picture(HANDLE, width, height, pixels)
        };
        if sent.is_some() {
            self.sent.set(Some((self.top().to_bits(), height)));
        }
        sent.is_some()
    }

    /// The dots of the screen. `None` when they took too long.
    fn pixels(&self, height: u32, color: bool) -> Option<Dots> {
        let start = Instant::now();
        let used = (((self.bottom() - self.top()) * self.scale).round() as u32).min(height);
        let mut painter = self.painter.borrow_mut();
        let mut last = self.last.borrow_mut();
        if !self.is_there(height) {
            *last = None;
        }
        let is_new = painter.paint_again(
            &mut last,
            &self.scene,
            &self.bands,
            &self.fonts,
            Window {
                top: self.top(),
                width: self.room.0,
                height: used,
                scale: self.scale,
                fixed: self.screen == 0 && self.lifted.is_none(),
                // Bars that stick cost a part of every screen too.
                stuck: self.screen == 0,
                color,
            },
            &|| start.elapsed() >= self.patience,
        )?;
        if !is_new {
            return Some(Dots::AsTheyWere);
        }
        let mut data = std::mem::take(&mut last.as_mut()?.pixels.data);
        let [r, g, b, _] = self.scene.ground.0;
        let rest = (height - used) as usize * self.room.0 as usize;
        if color {
            data.extend([r, g, b].repeat(rest));
        } else {
            let grey = (u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29 + 128) >> 8;
            data.resize(data.len() + rest, grey as u8);
        }
        Some(Dots::New(data))
    }
}

#[derive(PartialEq, Eq)]
struct EntryRect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl EntryRect {
    /// The native editor handles selection and clear. Mirror it in the page
    /// without measuring a potentially very long value on every key.
    fn draw(&self, pixels: &mut [u8], width: usize, channels: usize, field: &InlineField) -> bool {
        use kobo_ui::{draw_text, measure_text, FontSize, Rect, Surface};
        let (Ok(w), Ok(h)) = (i32::try_from(self.w), i32::try_from(self.h)) else {
            return false;
        };
        let clip = Rect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        };
        let mut patch = Surface::new(self.w, self.h);
        let selected = field.selection().is_some();
        let ink = if selected { 255 } else { 0 };
        patch.clear(255 - ink);
        let size = [FontSize::Body, FontSize::Note]
            .into_iter()
            .find(|s| s.line_height() <= h)
            .unwrap_or(FontSize::Caption);
        let line = size.line_height();
        let start = if selected {
            0
        } else {
            field.caret().saturating_sub(128)
        };
        let text: String = field.text().chars().skip(start).take(256).collect();
        let before: String = text.chars().take(field.caret() - start).collect();
        let advance = measure_text(&before, size).0;
        let x = if selected {
            3
        } else {
            3 - (advance - (w - 8)).max(0)
        };
        let y = (h - line) / 2;
        draw_text(&mut patch, &text, x, y, size, ink, clip);
        if !selected {
            patch.fill_rect(
                Rect {
                    x: x + advance,
                    y: 2,
                    width: 2,
                    height: h - 4,
                },
                ink,
            );
        }
        let mut changed = false;
        for (row, source) in patch.pixels.chunks_exact(self.w).enumerate() {
            let offset = ((self.y + row) * width + self.x) * channels;
            let dest = &mut pixels[offset..offset + self.w * channels];
            if channels == 1 {
                changed |= dest != source;
                dest.copy_from_slice(source);
            } else {
                for (rgb, gray) in dest.chunks_exact_mut(3).zip(source) {
                    changed |= rgb != [*gray; 3];
                    rgb.fill(*gray);
                }
            }
        }
        changed
    }
}

/// Where the screens of a page begin, so that no line of text and no picture
/// that fits on a screen is cut in two. One of them begins at `at`.
fn cuts(scene: &Scene, height: f32, at: f32) -> Vec<f32> {
    let mut whole = scene.whole.clone();
    whole.retain(|[from, to]| to - from < height * EMPTY);
    whole.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut lines = whole.clone();
    lines.retain(|[from, to]| to - from < height * LINE);
    // Not in the middle of a line either. And pages scroll a dot or two for
    // reasons that have to do with phones.
    let at = cut(&lines, height * LINE, at, 0.0).unwrap_or(at);
    let mut at = Some(at).filter(|at| *at > height * LINE && *at < scene.size[1] - 0.5);
    let mut tops = vec![0.0];
    let mut top = 0.0;
    // A page that never ends is not shown to its end either.
    while tops.len() < 10_000 {
        let end = top + height;
        if let Some(at) = at.take_if(|at| *at <= end + 0.5) {
            top = at;
            tops.push(top);
            continue;
        }
        if end >= scene.size[1] - 0.5 {
            break;
        }
        let least = end - height * EMPTY;
        top = cut(&whole, height * EMPTY, end, least)
            .or_else(|| cut(&lines, height * LINE, end, least))
            .unwrap_or(end);
        tops.push(top);
    }
    tops
}

/// The last place up to `end` that goes through none of `whole`, unless that is
/// above `least`.
///
/// They are in the order of their tops, and none is as tall as `tallest`.
fn cut(whole: &[[f32; 2]], tallest: f32, end: f32, least: f32) -> Option<f32> {
    let mut place = end;
    // From the last that begins above the cut backwards. What it goes through
    // moves it up, and then it may go through something else.
    for [from, to] in whole[..whole.partition_point(|span| span[0] < end)]
        .iter()
        .rev()
    {
        // No other reaches down to it.
        if *from + tallest < place {
            break;
        }
        if *to > place + 0.5 && *from < place {
            place = *from;
        }
        if place < least {
            return None;
        }
    }
    Some(place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_paint::scene::{Brush, Color, Cover, Item, Rect, Shape, TargetKind};

    fn page(height: f32, lines: f32) -> Scene {
        let mut whole = Vec::new();
        let mut top = 0.0;
        while top + lines <= height {
            whole.push([top, top + lines * 0.8]);
            top += lines;
        }
        Scene {
            size: [536.0, height],
            ground: Color([255; 4]),
            whole,
            ..Scene::default()
        }
    }
    fn glass(scene: Scene) -> Glass {
        Glass::new(
            Rc::new(scene),
            Rc::default(),
            &kobo_ui::CLARA_BW_METRICS,
            100,
            1.0,
        )
        .unwrap()
    }

    #[test]
    fn a_page_is_cut_between_its_lines_and_nothing_is_left_out() {
        let scene = page(5000.0, 23.0);
        let tops = cuts(&scene, 600.0, 0.0);
        assert!(tops[0].abs() < f32::EPSILON);
        for pair in tops.windows(2) {
            assert!(pair[1] > pair[0] && pair[1] - pair[0] <= 600.0);
            let cut = |span: &[f32; 2]| span[0] < pair[1] && span[1] > pair[1] + 0.5;
            assert!(!scene.whole.iter().any(cut), "{pair:?}");
        }
        assert!(5000.0 - tops.last().unwrap() <= 600.5);
    }

    #[test]
    fn something_taller_than_the_glass_does_not_stop_the_page() {
        let mut scene = page(3000.0, 3000.0);
        scene.whole = vec![[10.0, 2900.0]];
        assert_eq!(
            cuts(&scene, 600.0, 0.0),
            [0.0, 600.0, 1200.0, 1800.0, 2400.0]
        );
    }

    #[test]
    fn a_picture_that_would_leave_much_of_a_screen_empty_is_cut_but_no_line_is() {
        let mut scene = page(3000.0, 20.0);
        // Three in a row lead the cut far up, one after the other.
        scene
            .whole
            .extend([[330.0, 450.0], [440.0, 560.0], [550.0, 670.0]]);
        let tops = cuts(&scene, 600.0, 0.0);
        assert!(tops[1] > 450.0, "{tops:?}");
        for top in &tops {
            assert!((top % 20.0).abs() < 0.01, "{tops:?}");
        }
    }

    #[test]
    fn a_screen_begins_where_a_link_leads_and_the_ones_around_it_leave_nothing_out() {
        let scene = page(3000.0, 20.0);
        assert_eq!(
            cuts(&scene, 600.0, 1300.0),
            [0.0, 600.0, 1200.0, 1300.0, 1900.0, 2500.0]
        );
        // One that begins there anyway is no screen more.
        assert_eq!(cuts(&scene, 600.0, 600.0), cuts(&scene, 600.0, 0.0));
        // A line that would be cut is shown whole.
        assert_eq!(cuts(&scene, 600.0, 1310.0), cuts(&scene, 600.0, 1300.0));
        // Near the end, just below the top, and beyond all of it.
        assert_eq!(cuts(&scene, 600.0, 2900.0).last(), Some(&2900.0));
        assert_eq!(cuts(&scene, 600.0, 1.0), cuts(&scene, 600.0, 0.0));
        assert_eq!(cuts(&scene, 600.0, 9000.0), cuts(&scene, 600.0, 0.0));
    }

    #[test]
    fn a_short_page_is_one_screen() {
        assert_eq!(cuts(&page(100.0, 20.0), 600.0, 0.0), [0.0]);
    }

    #[test]
    fn a_tap_finds_the_element_that_is_on_the_glass_and_no_other() {
        let mut scene = page(5000.0, 20.0);
        let at = |node, y| Target {
            rect: Rect {
                at: [10.0, y],
                size: [100.0, 18.0],
            },
            node,
            kind: TargetKind::Link,
            fixed: false,
            stick: None,
        };
        scene.targets = vec![at(7, 40.0), at(8, 700.0)];
        let mut glass = glass(scene);
        assert!(glass.target(target_action(7)).is_some());
        assert!(glass.target(target_action(8)).is_none());
        assert!(glass.turn(true));
        assert!(glass.target(target_action(7)).is_none());
        assert_eq!(glass.target(target_action(8)).unwrap().node, 8);
    }

    #[test]
    fn a_page_that_changes_where_nobody_looks_is_not_sent_again() {
        // A bar on each line, and one that is as wide as this further down.
        let bars = |first: f32, last: f32| {
            let mut scene = page(9000.0, 20.0);
            let bar = |[top, _]: &[f32; 2]| Item::Fill {
                shape: Shape {
                    rect: Rect {
                        at: [0.0, *top],
                        size: [if *top > 5000.0 { last } else { first }, 10.0],
                    },
                    ..Shape::default()
                },
                brush: Brush::Solid(Color([0, 0, 0, 255])),
            };
            scene.items = scene.whole.iter().map(bar).collect();
            scene
        };
        let mut glass = glass(bars(100.0, 100.0));
        let height = glass.room.1;
        let is_sent = |glass: &Glass| {
            let dots = glass.pixels(height, false).expect("there is time");
            let is_new = matches!(dots, Dots::New(_));
            if is_new {
                glass.sent.set(Some((glass.top().to_bits(), height)));
            }
            is_new
        };
        assert!(is_sent(&glass));
        assert!(!is_sent(&glass));
        glass.change(Rc::new(bars(100.0, 100.0)), None);
        assert!(!is_sent(&glass), "it is all the same");
        glass.change(Rc::new(bars(100.0, 200.0)), None);
        assert!(!is_sent(&glass), "that is far down");
        glass.change(Rc::new(bars(150.0, 200.0)), None);
        assert!(is_sent(&glass));
        glass.forget();
        assert!(is_sent(&glass), "something else was on the panel");
        assert!(glass.turn(true));
        assert!(is_sent(&glass));
        assert!(glass.turn(false));
        assert!(is_sent(&glass));
    }

    #[test]
    fn a_page_that_grows_stays_at_the_place_that_was_being_read() {
        let mut glass = glass(page(5000.0, 20.0));
        glass.turn(true);
        glass.turn(true);
        let top = glass.top();
        glass.change(Rc::new(page(9000.0, 20.0)), None);
        assert!((glass.top() - top).abs() < f32::EPSILON);
        assert!(glass.screens() > 9);
        // One that shrinks shows its end.
        glass.change(Rc::new(page(700.0, 20.0)), None);
        assert_eq!(glass.screen, glass.screens() - 1);
    }

    #[test]
    fn a_crowded_screen_keeps_its_fields_and_buttons_tappable() {
        let mut scene = page(600.0, 20.0);
        let at = |node, kind, x, y, width| Target {
            rect: Rect {
                at: [x, y],
                size: [width, 20.0],
            },
            node,
            kind,
            fixed: false,
            stick: None,
        };
        scene.targets = vec![
            at(1, TargetKind::Entry, 10.0, 5.0, 300.0),
            at(2, TargetKind::Press, 330.0, 5.0, 80.0),
            at(3, TargetKind::Choice, 430.0, 5.0, 80.0),
        ];
        for i in 0..u16::try_from(kobo_ui::MAX_PICTURE_LINKS).unwrap() {
            let x = 10.0 + f32::from(i % 16) * 30.0;
            let y = 55.0 + f32::from(i / 16) * 30.0;
            scene
                .targets
                .push(at(100 + u32::from(i), TargetKind::Link, x, y, 18.0));
        }
        let glass = glass(scene);
        let links = glass.links(glass.room.1);
        assert_eq!(links.len(), kobo_ui::MAX_PICTURE_LINKS);
        assert!(links.iter().all(|link| link.fits(glass.room)));
        for node in [1, 2, 3, 105] {
            assert_eq!(glass.finger_on(node), Some(node));
        }
    }

    #[test]
    fn a_tap_on_a_window_over_the_page_is_not_for_what_is_beneath_it() {
        let mut scene = page(5000.0, 20.0);
        let rect = |y, height| Rect {
            at: [10.0, y],
            size: [100.0, height],
        };
        let at = |node, y, fixed| Target {
            rect: rect(y, 18.0),
            node,
            kind: TargetKind::Link,
            fixed,
            stick: None,
        };
        scene.targets = vec![at(1, 40.0, false), at(2, 300.0, false), at(3, 45.0, true)];
        scene.covers = vec![Cover {
            rect: rect(30.0, 200.0),
            fixed: true,
            over: 2,
        }];
        let mut glass = glass(scene);
        let is_there = |glass: &Glass, node| glass.target(target_action(node)).is_some();
        assert!(!is_there(&glass, 1));
        // Beside it, and on it.
        assert!(is_there(&glass, 2));
        assert!(is_there(&glass, 3));
        glass.turn(true);
        glass.turn(false);
        assert!(!is_there(&glass, 1));
    }

    #[test]
    fn a_screen_has_as_many_pixels_as_the_glass_even_where_the_page_was_cut_early() {
        let glass = glass(page(5000.0, 23.0));
        let (width, height) = glass.room;
        for (color, each) in [(false, 1), (true, 3)] {
            let Some(Dots::New(dots)) = glass.pixels(height, color) else {
                panic!("there is nothing on it yet");
            };
            assert_eq!(dots.len(), (width * height * each) as usize);
        }
    }
}
