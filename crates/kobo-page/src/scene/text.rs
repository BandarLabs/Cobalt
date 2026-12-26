//! Lines of text, with what is drawn under, over and through them, and the
//! marks of lists.

use super::read::{self, is_clear};
use super::skin::{self, get, line_style, Area, Skin, P};
use super::Painter;
use crate::css::cascade;
use crate::css::value::{tokens, Cur};
use crate::flow::Source;
use kobo_dom::NodeId;
use kobo_flow::style::{Font, Overflow};
use kobo_flow::{Fonts, Id, Kind, PAGE};
use kobo_paint::fonts::FaceId;
use kobo_paint::scene::{Brush, Color, Item, Layer, LineStyle, Rect, Run};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Of so many elements around a text the lines along it are drawn.
pub(super) const MOST_ALONG: usize = 32;
/// A line that an element draws along all text in it.
#[derive(Clone, Debug, PartialEq)]
struct Along {
    under: bool,
    over: bool,
    through: bool,
    style: LineStyle,
    color: Color,
    thickness: f32,
    /// How far below the letters' line, when that is said.
    offset: Option<f32>,
}
/// A line of text that is about to be drawn.
struct Written {
    runs: Vec<Run>,
    at: [f32; 2],
    width: f32,
    /// The place its letters take on the page.
    rect: Rect,
}
/// How the letters of an element are drawn beside in its color.
#[derive(Default)]
struct Inks {
    shadows: Vec<read::Shadow>,
    /// `None` for the color of the text.
    fill: Option<Color>,
    /// How wide the line along their edges is, and its color.
    stroke: Option<(f32, Option<Color>)>,
}
/// How a first line looks that styles of its own are about.
#[derive(Clone, Copy)]
struct First {
    /// Where its letters stand.
    base: f32,
    color: Option<Color>,
    behind: Option<Color>,
}
/// The color of a text, the lines along it, its shadows, and the line along
/// the edges of its letters.
type Decor<'a> = (Color, &'a [Along], &'a [read::Shadow], Option<(f32, Color)>);
/// What is worked out once for all text in a box.
#[derive(Default)]
pub struct Texts {
    along: HashMap<Id, Rc<[Along]>>,
    inks: HashMap<Id, Rc<Inks>>,
    /// What all others share.
    usual: Rc<Inks>,
    /// The elements that have none of them, nor any around them.
    bare: HashSet<cascade::Key>,
    /// The first line of each block, if it has a color of its own.
    firsts: HashMap<Id, Option<First>>,
    cuts: HashMap<Id, Option<Rc<Cut>>>,
    /// Where the ink of a letter crosses a line below it.
    ink: HashMap<(FaceId, u16, u32, i32, i32), Option<[f32; 2]>>,
}
/// How lines of a box end that have no room for all of their text. A line is
/// known by where its letters stand on the page, in halves of a pixel.
struct Cut {
    right: f32,
    /// The last line there may be, for `line-clamp`.
    last: Option<i32>,
    /// Lines with too much on them.
    full: Vec<i32>,
    /// Those that have had their dots.
    done: RefCell<Vec<i32>>,
}
/// Whether a text has letters and all of them go to the right by themselves.
fn is_rightward(text: &str) -> bool {
    let latin = |c: char| c.is_alphabetic() && u32::from(c) < 0x590;
    text.chars().any(latin) && text.chars().all(|c| !c.is_alphabetic() || latin(c))
}
fn halves(y: f32) -> i32 {
    (y * 2.0).round() as i32
}

impl Painter<'_, '_> {
    /// The element or pseudo-element whose styles a text has.
    fn styled(&self, id: Id) -> Id {
        let mut at = id;
        while matches!(self.d.kind(at), Kind::Text(_)) || self.d.source(at).is_none() {
            let up = self.d.parent(at);
            if up == PAGE {
                break;
            }
            at = up;
        }
        at
    }
    pub(super) fn text(&mut self, id: Id) {
        let owner = self.styled(id);
        let skin = self.skin(owner);
        if !skin.visible {
            return;
        }
        let look = self.d.look(id).clone();
        let font = look.font.clone();
        if font.size <= 0.0 {
            return;
        }
        let corner = self.line_corner(id);
        let d = self.d;
        let color = match d.source(id) {
            Some(Source::Marker(n)) => self.mark_color(n, skin.color),
            _ => skin.color,
        };
        let inks = self.inks(owner);
        let seen_through = self.seen_through(owner, inks.fill.unwrap_or(skin.color));
        let along = self.along(owner);
        let line = color;
        let color = inks.fill.unwrap_or(color);
        let stroke = inks.stroke.map(|(w, c)| (w, c.unwrap_or(line)));
        let shadows = &inks.shadows;
        if is_clear(color)
            && along.is_empty()
            && shadows.is_empty()
            && stroke.is_none()
            && seen_through.is_none()
        {
            return;
        }
        // Each shadow takes as much as the text does. A book has them all, but
        // one with a line for each letter only has the uppermost.
        let most = match d.place(id).fragments.len() {
            0..=100_000 => shadows.len(),
            _ => 1.min(shadows.len()),
        };
        let shadows = &shadows[..most];
        let vertical = look.mode.vertical;
        let cut = self.cut_of(d.place(id).holder);
        // Text within an element that has a color of its own keeps that one.
        let holder = d.place(id).holder;
        let first = self.first_line(holder);
        let keeps = first.is_some() && self.skin(holder).color != line;
        let mut lines = Vec::new();
        let decor = (color, &along[..], shadows, stroke);
        for f in &d.place(id).fragments {
            let text = d.text(id, f);
            if text.is_empty() {
                continue;
            }
            let at = [corner[0] + f.at[0], corner[1] + f.at[1]];
            let rect = Rect { at, size: f.size };
            if !vertical {
                self.keep_whole(rect);
            }
            self.text_target(id, rect);
            if let Some(Source::Marker(_)) = d.source(id) {
                if matches!(&*text, "\u{25b8} " | "\u{25be} ") {
                    let base = [at[0], corner[1] + f.base];
                    self.triangle(base, font.size, &*text == "\u{25be} ", color);
                    continue;
                }
            }
            // All letters of a piece go one way, and the layout knows which.
            let way = Some(f.leftward);
            let mut text = text.into_owned();
            // Letters may be told to go against their own direction.
            if f.leftward && is_rightward(&text) {
                text.insert(0, '\u{202e}');
            }
            let mut width = f.size[0];
            let mut font = font.clone();
            if f.stretch != 0.0 {
                font = Rc::new(Font {
                    word: font.word + f.stretch,
                    ..(*font).clone()
                });
            }
            if let Some(c) = &cut {
                match self.cut_text(c, &font, &text, rect, corner[1] + f.base) {
                    None => {}
                    Some((t, w)) => (text, width) = (t, w),
                }
                if text.is_empty() {
                    continue;
                }
            }
            // What is written downwards stands along a line from 0 first, and
            // is turned with that.
            let line = match vertical {
                true => [at[1], -(corner[0] + f.base)],
                false => [at[0], corner[1] + f.base],
            };
            let first = first.filter(|l| f.base <= l.base + 0.5 && seen_through.is_none());
            if let Some(c) = first.and_then(|l| l.behind) {
                self.push(Item::Fill {
                    shape: super::boxes::plain(rect),
                    brush: Brush::Solid(c),
                });
            }
            let color = match (&seen_through, first.and_then(|l| l.color)) {
                (Some(_), _) if !vertical => Color([0, 0, 0, 255]),
                (None, Some(c)) if !keeps => c,
                _ => color,
            };
            let runs = self.fonts.runs_along(&font, &text, line, color, way);
            lines.push(Written {
                runs,
                at: line,
                width,
                rect,
            });
            // What is drawn with the letters goes behind and over so many lines
            // at once, so that things that look the same come together.
            let is_plain = along.is_empty() && shadows.is_empty() && stroke.is_none();
            if lines.len() < 64 && (vertical || seen_through.is_some() || !is_plain) {
                continue;
            }
            let lines = std::mem::take(&mut lines);
            self.write_lines(lines, &look, seen_through.as_ref(), decor);
        }
        self.write_lines(lines, &look, seen_through.as_ref(), decor);
    }
    /// The box whose background shows through the letters, for text without a
    /// color of its own.
    fn seen_through(&mut self, owner: Id, fill: Color) -> Option<(Rc<Skin>, super::boxes::Frame)> {
        if fill.0[3] > 25 {
            return None;
        }
        let mut i = owner;
        for _ in 0..20 {
            if i == PAGE {
                return None;
            }
            let s = self.skin(i);
            let has = |s: &Skin| {
                (s.background_clip == Area::Text && !is_clear(s.background))
                    || s.layers.iter().any(|l| l.clip == Area::Text)
            };
            if has(&s) {
                let f = self.frames(i).first().copied()?;
                return Some((s, f));
            }
            i = self.d.parent(i);
        }
        None
    }
    /// Lines of text, however they are to be drawn.
    fn write_lines(
        &mut self,
        lines: Vec<Written>,
        look: &kobo_flow::Look,
        seen_through: Option<&(Rc<Skin>, super::boxes::Frame)>,
        (color, along, shadows, stroke): Decor,
    ) {
        let Some(first) = lines.first() else {
            return;
        };
        if look.mode.vertical {
            // Turned a quarter, about the point where the first one begins.
            // The others are as far from it as before.
            let [y, x] = [first.at[0], -first.at[1]];
            self.push(Item::layer(Layer {
                matrix: Some([0.0, 1.0, -1.0, 0.0, x, y]),
                ..Layer::default()
            }));
            for l in lines {
                let from_there = |r: Run| Run {
                    at: [r.at[0] - y, r.at[1] + x],
                    ..r
                };
                let runs: Vec<Run> = l.runs.into_iter().map(from_there).collect();
                self.shadowed(&runs, shadows);
                self.inked(runs, color, stroke);
            }
            self.push(Item::Pop);
            return;
        }
        let Some((back, frame)) = seen_through else {
            return self.lines(lines, &look.font, (color, along, shadows, stroke));
        };
        // Only these lines of it are painted.
        let mut near = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut mask = Vec::new();
        let mut edges = Vec::new();
        for l in lines {
            if stroke.is_some() {
                edges.push(l.runs.clone());
            }
            let Rect { at: [x, y], size } = l.rect;
            near = [
                near[0].min(x - 2.0),
                near[1].min(y - 2.0),
                near[2].max(x + l.width + 2.0),
                near[3].max(y + size[1] + 2.0),
            ];
            for r in l.runs {
                Item::add_text(&mut mask, r);
            }
        }
        self.push(Item::layer(Layer {
            mask: Some(mask.into()),
            ..Layer::default()
        }));
        let near = super::boxes::plain(Rect {
            at: [near[0], near[1]],
            size: [near[2] - near[0], near[3] - near[1]],
        });
        if !is_clear(back.background) {
            self.push(Item::Fill {
                shape: near,
                brush: Brush::Solid(back.background),
            });
        }
        for l in back.layers.iter().rev().filter(|l| l.clip == Area::Text) {
            let sink = &mut self.sinks[self.on];
            super::boxes::layer(
                sink,
                l,
                frame.area(l.origin),
                near,
                &mut super::pictures::Of(self.vm),
            );
        }
        self.push(Item::Pop);
        for runs in edges {
            self.inked(runs, read::CLEAR, stroke);
        }
    }
    /// Lines of text with everything that goes with them.
    fn lines(&mut self, lines: Vec<Written>, font: &Font, (color, along, shadows, stroke): Decor) {
        for s in shadows.iter().rev() {
            for l in &lines {
                self.shadowed(&l.runs, std::slice::from_ref(s));
            }
        }
        for a in along {
            let gap = a
                .offset
                .unwrap_or_else(|| (a.thickness / 2.0).ceil().max(1.0));
            for l in lines.iter().filter(|_| a.under) {
                self.under(&l.runs, a, [l.at[0], l.at[1] + gap], l.width);
            }
            for l in lines.iter().filter(|_| a.over) {
                self.straight(a, [l.at[0], l.rect.at[1]], l.width);
            }
        }
        let ends: Vec<_> = lines.iter().map(|l| (l.at, l.width)).collect();
        for l in lines {
            self.inked(l.runs, color, stroke);
        }
        for a in along.iter().filter(|a| a.through) {
            let ascent = self.fonts.metrics(font).ascent;
            for (at, width) in &ends {
                let y = at[1] - ascent / 3.0 - a.thickness / 2.0;
                self.straight(a, [at[0], y], *width);
            }
        }
    }
    fn runs(
        &mut self,
        font: &Font,
        (text, way): (&str, Option<bool>),
        at: [f32; 2],
        color: Color,
        shadows: &[read::Shadow],
    ) {
        let runs = self.fonts.runs_along(font, text, at, color, way);
        self.shadowed(&runs, shadows);
        if !is_clear(color) {
            self.text_items(runs);
        }
    }
    /// Text that looks like the one before it goes into one item with it.
    pub(super) fn text_items(&mut self, runs: Vec<Run>) {
        let mut runs = runs.into_iter();
        if self.begins_anew() {
            self.out().items.extend(runs.next().map(Item::Text));
        }
        for r in runs {
            Item::add_text(&mut self.out().items, r);
        }
    }
    /// Bars come between the things of the page by their numbers, so nothing
    /// may go into the last thing before one.
    fn begins_anew(&self) -> bool {
        let end = self.between.last().map_or(0, |b| [b.0, b.1][self.on]);
        self.sinks[self.on].items.len() == end as usize
    }
    fn shadowed(&mut self, runs: &[Run], shadows: &[read::Shadow]) {
        for s in shadows.iter().rev() {
            let cast = |r: &Run| Run {
                at: [r.at[0] + s.offset[0], r.at[1] + s.offset[1]],
                color: s.color,
                blur: s.blur,
                ..r.clone()
            };
            self.text_items(runs.iter().map(cast).collect());
        }
    }
    fn straight(&mut self, a: &Along, from: [f32; 2], length: f32) {
        if self.begins_anew() {
            return self.push(Item::Line {
                from,
                length,
                thickness: a.thickness,
                style: a.style,
                color: a.color,
            });
        }
        let to = &mut self.sinks[self.on].items;
        Item::add_stroke(to, (a.thickness, a.style, a.color), from, length);
    }
    /// A line under text leaves out where letters reach through it.
    fn under(&mut self, runs: &[Run], a: &Along, from: [f32; 2], length: f32) {
        let mut holes: Vec<[f32; 2]> = Vec::new();
        for r in runs {
            let band = [from[1] - r.at[1], from[1] + a.thickness - r.at[1]];
            for g in r.glyphs.iter() {
                if let Some([x0, x1]) = self.ink(r.face, g.id, r.size, band) {
                    let x = r.at[0] + g.at[0];
                    let near = a.thickness.max(1.0);
                    holes.push([x + x0 - near, x + x1 + near]);
                }
            }
        }
        holes.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let end = from[0] + length;
        let mut x = from[0];
        for [h0, h1] in holes {
            if h0 > x + 0.25 {
                self.straight(a, [x, from[1]], h0.min(end) - x);
            }
            x = x.max(h1);
        }
        if end > x + 0.25 {
            self.straight(a, [x, from[1]], end - x);
        }
    }
    /// From where to where the ink of a letter is between two lines, which are
    /// measured down from the one it stands on.
    fn ink(&mut self, face: FaceId, glyph: u16, size: f32, band: [f32; 2]) -> Option<[f32; 2]> {
        let fine = |x: f32| (x * 4.0).round() as i32;
        let key = (face, glyph, size.to_bits(), fine(band[0]), fine(band[1]));
        if let Some(x) = self.texts.ink.get(&key) {
            return *x;
        }
        let out = self.fonts.crossing(face, glyph, size, band);
        self.texts.ink.insert(key, out);
        out
    }

    /// The lines along the text of a box, those of the outermost element
    /// first.
    fn along(&mut self, id: Id) -> Rc<[Along]> {
        let mut way = Vec::new();
        let mut i = id;
        let mut all: Rc<[Along]> = loop {
            if i == PAGE {
                break Rc::new([]);
            }
            if let Some(a) = self.texts.along.get(&i) {
                break a.clone();
            }
            way.push(i);
            let look = self.d.look(i);
            // They do not go into what stands in the line as one.
            let own = look.floats() || look.is_out();
            let whole = look.display.is_inline() && !self.d.is_in_lines(i);
            if own || whole {
                break Rc::new([]);
            }
            i = self.d.parent(i);
        };
        while let Some(i) = way.pop() {
            // One that would lie on another just like it adds nothing, and of very
            // many in each other the inner ones are seen.
            if let Some(a) = self
                .own_along(i)
                .filter(|a| !all.contains(a) || a.color.0[3] < 255)
            {
                let from = (all.len() + 1).saturating_sub(MOST_ALONG);
                let mut list = all[from..].to_vec();
                list.push(a);
                all = list.into();
            }
            self.texts.along.insert(i, all.clone());
        }
        all
    }
    fn own_along(&mut self, id: Id) -> Option<Along> {
        self.d.source(id)?;
        let k = self.d.key(self.vm, id)?;
        if !cascade::names(self.vm, k).has(skin::id(P::TextDecorationLine)) {
            return None;
        }
        let line = get(self.vm, k, P::TextDecorationLine);
        let has = |w: &str| line.split(' ').any(|x| x == w);
        let (under, over, through) = (has("underline"), has("overline"), has("line-through"));
        if !(under || over || through) {
            return None;
        }
        let em = self.d.look(id).font.size;
        let length = |t: &str| match t {
            "auto" | "from-font" => None,
            t => read::size(t).map(|s| s.of(em)),
        };
        let thickness = length(&get(self.vm, k, P::TextDecorationThickness));
        let offset = length(&get(self.vm, k, P::TextUnderlineOffset));
        let own = read::color(&get(self.vm, k, P::TextDecorationColor));
        let skin = self.skin(id);
        Some(Along {
            under,
            over,
            through,
            style: line_style(&get(self.vm, k, P::TextDecorationStyle)),
            color: own.unwrap_or(skin.color),
            thickness: thickness.unwrap_or(em / 10.0).max(1.0),
            offset,
        })
    }
    /// A color of letters that is not the one of the text itself. That one is
    /// taken over as such, and not as what it was further out.
    fn own_ink(&mut self, k: cascade::Key, p: P) -> Option<Color> {
        let given = cascade::given(self.vm, k, skin::id(p));
        match given.eq_ignore_ascii_case("currentcolor") {
            true => None,
            false => read::color(&get(self.vm, k, p)),
        }
    }
    /// Whether any style of an element, or of one around it, is about what
    /// [`Inks`] holds. That is so on few pages, and there for few elements.
    fn has_inks(&mut self, k: cascade::Key) -> bool {
        let all = [
            P::TextShadow,
            P::TextFillColor,
            P::TextStrokeWidth,
            P::TextStrokeColor,
        ];
        let all = all.map(skin::id);
        if !cascade::was_named(&all) {
            return false;
        }
        let (mut at, mut seen) = (Some(k), Vec::new());
        while let Some(k) = at {
            if self.texts.bare.contains(&k) {
                break;
            }
            let names = cascade::names(self.vm, k);
            if all.iter().any(|p| names.has(*p)) {
                return true;
            }
            seen.push(k);
            at = cascade::above(self.vm, k);
        }
        self.texts.bare.extend(seen);
        false
    }
    /// The colors of the letters of an element beside its own one.
    fn inks(&mut self, id: Id) -> Rc<Inks> {
        if let Some(s) = self.texts.inks.get(&id) {
            return s.clone();
        }
        let mut s = Inks::default();
        if let Some(k) = self.d.key(self.vm, id) {
            if !self.has_inks(k) {
                return self.texts.usual.clone();
            }
            s.shadows = read::shadows(&get(self.vm, k, P::TextShadow));
            s.fill = self.own_ink(k, P::TextFillColor);
            let width = read::px(&get(self.vm, k, P::TextStrokeWidth));
            if width > 0.0 {
                let color = self.own_ink(k, P::TextStrokeColor);
                s.stroke = Some((width, color));
            }
        }
        let s = Rc::new(s);
        self.texts.inks.insert(id, s.clone());
        s
    }
    /// Letters, and the line along their edges over them.
    fn inked(&mut self, mut runs: Vec<Run>, color: Color, stroke: Option<(f32, Color)>) {
        let edges: Vec<Run> = match stroke {
            Some((stroke, color)) if !is_clear(color) => {
                let one = |r: &Run| Run {
                    stroke,
                    color,
                    ..r.clone()
                };
                let edges = runs.iter().map(one).collect();
                runs.iter_mut().for_each(|r| r.edged = true);
                edges
            }
            _ => Vec::new(),
        };
        if !is_clear(color) {
            self.text_items(runs);
        }
        if !edges.is_empty() {
            self.text_items(edges);
        }
    }

    // ---- Lines that are too long ----

    /// How the lines of a box end, if they are cut.
    fn cut_of(&mut self, holder: Id) -> Option<Rc<Cut>> {
        if holder == PAGE {
            return None;
        }
        if let Some(c) = self.texts.cuts.get(&holder) {
            return c.clone();
        }
        let c = self.make_cut(holder).map(Rc::new);
        self.texts.cuts.insert(holder, c.clone());
        c
    }
    fn make_cut(&mut self, holder: Id) -> Option<Cut> {
        let look = self.d.look(holder);
        if look.overflow[0] == Overflow::Visible || look.mode.vertical {
            return None;
        }
        let k = self.d.key(self.vm, holder)?;
        let names = cascade::names(self.vm, k);
        let dots = names.has(skin::id(P::TextOverflow))
            && get(self.vm, k, P::TextOverflow).contains("ellipsis");
        let most = match names.has(skin::id(P::LineClamp)) {
            true => get(self.vm, k, P::LineClamp).parse::<usize>().ok(),
            false => None,
        };
        if !dots && most.is_none() {
            return None;
        }
        let room = self.frame(holder).area(Area::Content);
        let corner = self.at(holder);
        // All that stands on the lines of this box.
        let mut lines: Vec<i32> = Vec::new();
        let mut full = Vec::new();
        let right = room.at[0] + room.size[0];
        let mut work = vec![holder];
        while let Some(i) = work.pop() {
            for &k in self.d.kids(i) {
                let p = self.d.place(k);
                if p.holder != holder || !self.d.is_in_lines(k) {
                    continue;
                }
                work.push(k);
                if !matches!(self.d.kind(k), Kind::Text(_)) {
                    continue;
                }
                for f in &p.fragments {
                    let line = halves(corner[1] + f.base);
                    lines.push(line);
                    let end = corner[0] + f.at[0] + f.size[0];
                    if dots && end > right + 0.5 && !self.d.text(k, f).trim().is_empty() {
                        full.push(line);
                    }
                }
            }
        }
        lines.sort_unstable();
        lines.dedup();
        let last = most.filter(|m| *m > 0 && lines.len() > *m);
        let last = last.map(|m| lines[m - 1]);
        full.extend(last);
        Some(Cut {
            right,
            last,
            full,
            done: RefCell::default(),
        })
    }
    /// What is left of a text on a line that is cut, with the three dots, and
    /// how wide that is. `None` for one that stays as it is.
    fn cut_text(
        &self,
        c: &Cut,
        font: &Font,
        text: &str,
        r: Rect,
        base: f32,
    ) -> Option<(String, f32)> {
        let nothing = Some((String::new(), 0.0));
        let line = halves(base);
        if c.last.is_some_and(|l| line > l) {
            return nothing;
        }
        if !c.full.contains(&line) {
            return None;
        }
        if c.done.borrow().contains(&line) {
            return nothing;
        }
        let dots = self.fonts.width(font, "\u{2026}");
        let end = r.at[0] + r.size[0];
        // The text goes on below, so its last line has the dots even if there
        // is room.
        let goes_on = c.last == Some(line);
        if !goes_on && end <= c.right + 0.5 {
            return None;
        }
        c.done.borrow_mut().push(line);
        let mut keep = text.trim_end();
        let room = c.right - r.at[0] - dots;
        if end + dots > c.right {
            let ends = text.char_indices().map(|x| x.0).chain([text.len()]);
            let ends: Vec<usize> = ends.collect();
            // The first place that is too far.
            let far = ends.partition_point(|&e| self.fonts.width(font, &text[..e]) <= room);
            keep = &text[..ends[far.saturating_sub(1)]];
        }
        let t = format!("{keep}\u{2026}");
        let w = self.fonts.width(font, &t);
        Some((t, w))
    }

    // ---- Lists ----

    pub(super) fn mark(&mut self, id: Id) {
        let skin = self.skin(id);
        if !skin.visible {
            return;
        }
        let Some(m) = self.d.mark(self.vm, id) else {
            return;
        };
        // It was measured from where the box is without any scrolling.
        let [x, y, ..] = self.d.rect(id);
        let at = self.at(id);
        let base = [m.at[0] - x + at[0], m.at[1] - y + at[1]];
        let font = &m.look.font;
        let color = match self.element(id) {
            Some(n) => self.mark_color(n, skin.color),
            None => skin.color,
        };
        let back = m.look.mode.reversed;
        if !m.kind.is_empty() && self.mark_picture(id, base, back) {
            return;
        }
        let ascent = self.fonts.metrics(font).ascent;
        // These are drawn, so that they are the same whatever the font has.
        if matches!(&*m.kind, "disc" | "circle" | "square") {
            let ascent = ascent.round();
            let across = (ascent * 2.0 / 3.0).floor();
            let size = ((across + 1.0) / 2.0).floor().max(1.0);
            let top = base[1] - ascent + (3.0 * (ascent - across) / 2.0).floor();
            let left = match back {
                true => base[0] + 9.0,
                false => base[0] - size - 9.0,
            };
            self.bullet(&m.kind, [left, top], size, color);
            return;
        }
        let width = self.fonts.width(font, &m.text);
        let x = match back {
            true => base[0],
            false => base[0] - width,
        };
        self.runs(font, (&m.text, Some(back)), [x, base[1]], color, &[]);
    }
    /// The color of the mark of an item, which may have one of its own.
    fn mark_color(&mut self, n: NodeId, usual: Color) -> Color {
        self.part_color(n, "marker").unwrap_or(usual)
    }
    /// The color that a rule about a part of an element gives it.
    fn part_color(&mut self, n: NodeId, part: &str) -> Option<Color> {
        let k = cascade::styled_part(self.vm, n, part)?;
        self.color_of(k, P::Color)
    }
    fn color_of(&mut self, k: cascade::Key, p: P) -> Option<Color> {
        if !cascade::names(self.vm, k).has(skin::id(p)) {
            return None;
        }
        read::color(&get(self.vm, k, p))
    }
    /// The first line of a block, if it has a look of its own.
    fn first_line(&mut self, holder: Id) -> Option<First> {
        if holder == PAGE {
            return None;
        }
        if let Some(f) = self.texts.firsts.get(&holder) {
            return *f;
        }
        let n = self.element(holder);
        let k = n.and_then(|n| cascade::styled_part(self.vm, n, "first-line"));
        let first = k.and_then(|k| {
            let behind = self.color_of(k, P::BackgroundColor);
            let behind = behind.filter(|c| !is_clear(*c));
            // One that is meant for a picture behind it could not be seen.
            let is_sure =
                behind.is_some() || !cascade::names(self.vm, k).has(skin::id(P::BackgroundImage));
            let color = self.color_of(k, P::Color).filter(|_| is_sure);
            let mut work = self.d.kids(holder).to_vec();
            let mut base: Option<f32> = None;
            while let Some(i) = work.pop() {
                if self.d.place(i).holder != holder {
                    continue;
                }
                if let Some(f) = self.d.place(i).fragments.first() {
                    base = Some(base.map_or(f.base, |b| b.min(f.base)));
                }
                work.extend(self.d.kids(i));
            }
            Some(First {
                base: base?,
                color,
                behind,
            })
        });
        self.texts.firsts.insert(holder, first);
        first
    }
    /// The picture that a list has in place of a mark. `false` without one, or
    /// while it is still to come.
    fn mark_picture(&mut self, id: Id, [x, y]: [f32; 2], back: bool) -> bool {
        let Some(k) = self.d.key(self.vm, id) else {
            return false;
        };
        let t = get(self.vm, k, P::ListStyleImage);
        if &*t == "none" {
            return false;
        }
        let picture = read::read_picture(&mut Cur::new(&tokens(&t)), 2.0);
        let picture = picture.unwrap_or(read::Picture::None);
        let one = self.d.look(id).font.size;
        let fit = match picture {
            read::Picture::None => return false,
            // It has no size, so it is as large as a letter.
            read::Picture::Gradient(_) => read::Size::Sum(one, 0.0),
            read::Picture::Address(_) => read::Size::Auto,
        };
        let far = read::Size::Sum(0.0, 1.0);
        let l = skin::Layer {
            picture,
            nth: 0,
            at: [if back { read::NONE } else { far.clone() }, far],
            fit: skin::Fit::Sizes([fit.clone(), fit]),
            repeat: [skin::Repeat::No; 2],
            origin: Area::Border,
            clip: Area::Border,
            still: false,
            blend: Default::default(),
            less: false,
        };
        // It ends beside the item, on the line of its text.
        const ROOM: f32 = 400.0;
        const GAP: f32 = 7.0;
        let room = Rect {
            at: [if back { x + GAP } else { x - GAP - ROOM }, y - ROOM],
            size: [ROOM; 2],
        };
        let before = self.out().items.len();
        let sink = &mut self.sinks[self.on];
        let of = &mut super::pictures::Of(self.vm);
        super::boxes::layer(sink, &l, room, super::boxes::plain(room), of);
        self.out().items.len() > before
    }
    /// The arrow of `details`.
    fn triangle(&mut self, [x, y]: [f32; 2], em: f32, open: bool, color: Color) {
        let (w, h) = match open {
            true => (0.62 * em, 0.59 * em),
            false => (0.56 * em, 0.66 * em),
        };
        let top = y - h;
        let corners: [[f32; 2]; 3] = match open {
            true => [[x, top], [x + w, top], [x + w / 2.0, y]],
            false => [[x, top], [x + w, top + h / 2.0], [x, y]],
        };
        self.push(Item::layer(Layer {
            corners: Some(Rc::new(corners)),
            ..Layer::default()
        }));
        let rect = Rect {
            at: [x, top],
            size: [w, h],
        };
        self.push(Item::Fill {
            shape: super::boxes::plain(rect),
            brush: Brush::Solid(color),
        });
        self.push(Item::Pop);
    }
    fn bullet(&mut self, kind: &str, at: [f32; 2], size: f32, color: Color) {
        let rect = Rect {
            at,
            size: [size; 2],
        };
        let r = if kind == "square" { 0.0 } else { size / 2.0 };
        let shape = kobo_paint::scene::Shape {
            rect,
            radii: [[r; 2]; 4],
        };
        if kind == "circle" {
            self.push(Item::Border {
                shape,
                widths: [1.0; 4],
                styles: [LineStyle::Solid; 4],
                colors: [color; 4],
            });
        } else {
            self.push(Item::Fill {
                shape,
                brush: Brush::Solid(color),
            });
        }
    }
}
