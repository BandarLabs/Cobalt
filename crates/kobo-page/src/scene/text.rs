//! Lines of text, with what is drawn under, over and through them, and the
//! marks of lists.

use super::lit::Shine;
use super::read::{self, is_clear};
use super::skin::{self, get, line_style, Area, Skin, P};
use super::Painter;
use crate::css::cascade;
use crate::css::value::{tokens, Cur};
use crate::flow::Source;
use kobo_flow::style::{Display, Font, Overflow, Turned};
use kobo_flow::{Fonts, Id, Kind, PAGE};
use kobo_js::shape::QuickMap;
use kobo_paint::fonts::FaceId;
use kobo_paint::scene::{Brush, Color, Item, Layer, LineStyle, Rect, Run};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Of so many elements around a text the lines along it are drawn.
pub(super) const MOST_ALONG: usize = 32;
/// A line that an element draws along all text in it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Along {
    under: bool,
    over: bool,
    through: bool,
    style: LineStyle,
    color: Color,
    thickness: f32,
    /// It is as thick as is usual for the letters it goes with.
    is_usual: bool,
    /// How far below the letters' line, when that is said.
    offset: Option<f32>,
    /// It goes below all letters, and not only below the line they stand on.
    below: bool,
    /// How far the letters it goes with reach above and below their line.
    reach: [f32; 2],
    /// How far the line of the text is below that of those letters: one that
    /// goes along a whole line does not follow what is raised in it.
    lowered: f32,
    /// Gaps are left where letters reach through it.
    skips: bool,
    /// How much shorter it is at the start and the end of each piece of text,
    /// which is told by its number and its first letter.
    trims: Option<Rc<Trims>>,
}
type Trims = HashMap<(Id, u32), [f32; 2]>;
/// A line of text that is about to be drawn.
pub(super) struct Written {
    pub runs: Vec<Run>,
    pub at: [f32; 2],
    pub width: f32,
    /// The place its letters take on the page.
    pub rect: Rect,
    /// How much shorter each of the lines along it is at the start and the
    /// end. Nothing where all of them are as long as it is.
    pub trims: Vec<[f32; 2]>,
}
/// Where a piece of text is that runs downwards.
struct Downward {
    /// The line on which the middles of the letters are, or on which those
    /// stand that all lie on one side.
    middle: f32,
    at: [f32; 2],
    size: [f32; 2],
    way: Option<bool>,
}
/// The marks that go with each letter of a text.
struct Marks {
    sign: Rc<str>,
    /// `None` for the color of the text.
    color: Option<Color>,
    below: bool,
}
use crate::boxes::emphasis::{takes_mark, SIZE as MARK};
/// Signs that are turned with a line that runs downwards, like brackets.
fn is_turned(c: char) -> bool {
    matches!(c, '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301f}' | '\u{30fc}'
        | '\u{ff08}' | '\u{ff09}' | '\u{ff1a}'..='\u{ff1e}' | '\u{ff3b}' | '\u{ff3d}' | '\u{ff3f}'
        | '\u{ff5b}'..='\u{ff60}' | '\u{ffe3}')
}
/// How far a sign goes to the upper right on a line that runs downwards, where
/// the face has none that is made for it: the end of a sentence and small
/// letters stand in that corner.
fn moved_to_corner(c: char) -> f32 {
    match c {
        '\u{3001}' | '\u{3002}' | '\u{ff0c}' | '\u{ff0e}' => 0.5,
        '\u{3041}' | '\u{3043}' | '\u{3045}' | '\u{3047}' | '\u{3049}' | '\u{3063}' => 0.1,
        '\u{3083}' | '\u{3085}' | '\u{3087}' | '\u{308e}' => 0.1,
        '\u{30a1}' | '\u{30a3}' | '\u{30a5}' | '\u{30a7}' | '\u{30a9}' | '\u{30c3}' => 0.1,
        '\u{30e3}' | '\u{30e5}' | '\u{30e7}' | '\u{30ee}' | '\u{30f5}' | '\u{30f6}' => 0.1,
        _ => 0.0,
    }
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
    along: QuickMap<Id, Rc<[Along]>>,
    inks: QuickMap<Id, Rc<Inks>>,
    /// What all others share.
    usual: Rc<Inks>,
    /// The elements that have none of them, nor any around them.
    bare: HashSet<cascade::Key>,
    /// The first line of each block, if it has a color of its own.
    firsts: QuickMap<Id, Option<First>>,
    cuts: QuickMap<Id, Option<Rc<Cut>>>,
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
/// Whether a text has letters or numbers and all of them go to the right by
/// themselves.
fn is_rightward(text: &str) -> bool {
    let latin = |c: char| c.is_alphabetic() && u32::from(c) < 0x590;
    text.chars().any(|c| latin(c) || c.is_ascii_digit())
        && text.chars().all(|c| !c.is_alphabetic() || latin(c))
}
fn halves(y: f32) -> i32 {
    (y * 2.0).round() as i32
}
/// How thick a line along letters is when nobody says it.
fn usual_thickness(em: f32) -> f32 {
    (em / 10.0).max(1.0)
}
/// Takes so much away at the start and at the end of a row of pieces. What is
/// below zero is put on at its ends.
fn shared_out(widths: &[f32], start: f32, end: f32) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0; 2]; widths.len()];
    for (side, mut rest) in [(0, start), (1, end)] {
        for n in 0..widths.len() {
            let i = if side == 0 { n } else { widths.len() - 1 - n };
            let is_last = n + 1 == widths.len();
            let by = match is_last || rest < 0.0 {
                true => rest,
                false => rest.min(widths[i]),
            };
            out[i][side] = by;
            rest -= by;
            if rest <= 0.0 {
                break;
            }
        }
    }
    out
}
/// How much shorter each of the lines along a piece of text is.
fn trims_of(along: &[Along], id: Id, from: u32) -> Vec<[f32; 2]> {
    if along.iter().all(|a| a.trims.is_none()) {
        return Vec::new();
    }
    let one = |a: &Along| a.trims.as_ref().and_then(|t| t.get(&(id, from)).copied());
    along.iter().map(|a| one(a).unwrap_or_default()).collect()
}
/// The same for a piece that was written in several parts.
fn share_trims(lines: &mut [Written], trims: &[[f32; 2]]) {
    if trims.is_empty() || lines.is_empty() {
        return;
    }
    let widths: Vec<f32> = lines.iter().map(|l| l.width).collect();
    for [start, end] in trims {
        let all = shared_out(&widths, *start, *end);
        for (l, trim) in lines.iter_mut().zip(all) {
            l.trims.push(trim);
        }
    }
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
        if let Some(Source::Own(n)) = self.d.source(id) {
            // It is there for the size of the field, which paints it.
            if crate::forms::is_text_area(&crate::page::page(self.vm).dom, n) {
                return;
            }
        }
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
        let color = match d.source(owner) {
            Some(Source::Initial(_)) => self.initial_color(owner, skin.color),
            _ => skin.color,
        };
        let inks = self.inks(owner);
        let seen_through = self.seen_through(owner, inks.fill.unwrap_or(skin.color));
        let along = self.along(owner);
        let line = color;
        let color = inks.fill.unwrap_or(color);
        let stroke = inks.stroke.map(|(w, c)| (w, c.unwrap_or(line)));
        let shadows = &inks.shadows;
        let lit = self.lit(id, owner);
        if is_clear(color)
            && lit.is_none()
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
        let marks = self.marks_of(owner);
        let mut lines = Vec::new();
        // Letters that stand below each other are not turned with the others.
        let mut standing = Vec::new();
        let mut bright: Vec<(Shine, Written)> = Vec::new();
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
            if let Some(Source::Marker(_)) = d.source(owner) {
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
            } else if !f.leftward && kobo_flow::text::has_leftward_letter(&text) {
                // Keep an already resolved LTR override when shaping a run
                // containing, for example, Hebrew followed by a number.
                text.insert(0, '\u{202d}');
            }
            let mut width = f.size[0];
            let mut font = font.clone();
            if f.stretch != 0.0 {
                let letter = if f.by_letter { f.stretch } else { 0.0 };
                font = Rc::new(Font {
                    word: font.word + f.stretch - letter,
                    letter: font.letter + letter,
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
            let shines = match &lit {
                Some(l) => self.shine(l, id, f, corner),
                None => Vec::new(),
            };
            let trims = trims_of(&along, id, f.from);
            if vertical {
                let middle = corner[0] + f.base;
                let line = Downward {
                    middle,
                    at,
                    size: f.size,
                    way,
                };
                let before = (lines.len(), standing.len());
                self.downward(&font, &text, line, color, &marks, &mut lines, &mut standing);
                share_trims(&mut lines[before.0..], &trims);
                let way = if font.turned() == Turned::Upward {
                    -1
                } else {
                    1
                };
                for s in shines {
                    for runs in &mut standing[before.1..] {
                        let runs = s.take_standing(runs, color);
                        self.shadowed(&runs, &s.shadows);
                        self.inked(runs, s.color.unwrap_or(color), stroke);
                    }
                    let own = lines[before.0..].iter_mut();
                    let all: Vec<_> = own.map(|l| s.take(&mut l.runs, color, l.at, way)).collect();
                    let mut all = all.into_iter();
                    let whole = all.next().map(|first| Written {
                        runs: first
                            .runs
                            .into_iter()
                            .chain(all.flat_map(|w| w.runs))
                            .collect(),
                        ..first
                    });
                    bright.extend(whole.map(|w| (s, w)));
                }
                continue;
            }
            let line = [at[0], corner[1] + f.base];
            let first = first.filter(|l| f.base <= l.base + 0.5 && seen_through.is_none());
            if let Some(c) = first.and_then(|l| l.behind) {
                self.push(Item::Fill {
                    shape: super::boxes::plain(rect),
                    brush: Brush::Solid(c),
                });
            }
            let color = match (&seen_through, first.and_then(|l| l.color)) {
                (Some(_), _) => Color([0, 0, 0, 255]),
                (None, Some(c)) if !keeps => c,
                _ => color,
            };
            let mut runs = self.fonts.runs_along(&font, &text, line, color, way);
            if let Some(m) = marks.as_ref().filter(|_| !f.leftward) {
                runs.extend(self.marks_along(&font, &text, line, color, m));
            }
            if seen_through.is_none() {
                let taken = shines.into_iter().map(|s| {
                    let w = s.take(&mut runs, color, line, 0);
                    (s, w)
                });
                bright.extend(taken);
            }
            lines.push(Written {
                runs,
                at: line,
                width,
                rect,
                trims,
            });
            // What is drawn with the letters goes behind and over so many lines
            // at once, so that things that look the same come together.
            let is_plain = along.is_empty() && shadows.is_empty() && stroke.is_none();
            if lines.len() < 64 && (seen_through.is_some() || !is_plain) {
                continue;
            }
            let lines = std::mem::take(&mut lines);
            self.write_lines(lines, &look, seen_through.as_ref(), decor);
        }
        self.write_lines(lines, &look, seen_through.as_ref(), decor);
        for runs in standing {
            self.shadowed(&runs, decor.2);
            self.inked(runs, color, stroke);
        }
        for (s, w) in bright {
            let color = s.color.unwrap_or(color);
            self.write_lines(vec![w], &look, None, (color, &s.along, &s.shadows, stroke));
        }
    }
    /// A piece of text on a line that runs downwards. What lies on its side is
    /// written along a line from 0 first, and is turned with that.
    fn downward(
        &mut self,
        font: &Rc<Font>,
        text: &str,
        to: Downward,
        color: Color,
        marks: &Option<Marks>,
        lines: &mut Vec<Written>,
        standing: &mut Vec<Vec<Run>>,
    ) {
        let turned = font.turned();
        let m = self.fonts.metrics(font);
        let mut lying = |text: &str, along: f32, base: f32, width: f32| {
            let at = [along, base];
            let mut runs = self.fonts.runs_along(font, text, at, color, to.way);
            if let Some(m) = marks {
                runs.extend(self.marks_along(font, text, at, color, m));
            }
            lines.push(Written {
                runs,
                at,
                width,
                rect: Rect::default(),
                trims: Vec::new(),
            });
        };
        let [x, y] = to.at;
        let base = to.middle - (m.ascent - m.descent) / 2.0;
        match turned {
            Turned::Sideways => return lying(text, y, -to.middle, to.size[1]),
            // It begins at its lower end.
            Turned::Upward => return lying(text, -(y + to.size[1]), to.middle, to.size[1]),
            Turned::Mixed if text.is_ascii() || to.way == Some(true) => {
                return lying(text, y, -base, to.size[1]);
            }
            _ => {}
        }
        if turned == Turned::Together {
            let text = text.trim();
            // They stand as near as they can.
            let font = Font {
                letter: 0.0,
                word: 0.0,
                ..(**font).clone()
            };
            let width = self.fonts.width(&font, text);
            // More than have room in one place are drawn narrower.
            let by = (font.size / width.max(1.0)).min(1.0);
            let base = y + (font.size + m.ascent - m.descent) / 2.0;
            let font = Rc::new(Font {
                size: font.size * by,
                ..font
            });
            let at = [x.max(to.middle - width * by / 2.0), base];
            standing.push(self.fonts.runs_along(&font, text, at, color, None));
            return;
        }
        // The signs of a face that are made for lines like this.
        let mut details = font.details.as_deref().cloned().unwrap_or_default();
        details.features.push((*b"vert", 1));
        let upright = Font {
            details: Some(Rc::new(details)),
            ..(**font).clone()
        };
        let width = |t: &str| kobo_flow::text::width(self.fonts, font, t);
        let stands = |t: &str| {
            let c = t.chars().next().unwrap_or(' ');
            kobo_flow::text::stands(c) || (turned == Turned::Upright && !c.is_whitespace())
        };
        let mut runs = Vec::new();
        let (mut at, mut y) = (0, y);
        while at < text.len() {
            let mut end = at + kobo_flow::clusters::end(&text[at..]).max(1);
            let sign = &text[at..end];
            if !stands(sign) {
                while end < text.len() && !stands(&text[end..]) {
                    end += kobo_flow::clusters::end(&text[end..]).max(1);
                }
                let wide = width(&text[at..end]);
                lying(&text[at..end], y, -base, wide);
                (at, y) = (end, y + wide);
                continue;
            }
            let c = sign.chars().next().unwrap_or(' ');
            // Letters as high as they are wide have so much of it above.
            let is_square = kobo_flow::text::stands(c);
            let above = if is_square {
                0.88 * font.size
            } else {
                m.ascent
            };
            let wide = self.fonts.width(font, sign);
            let place = [to.middle - wide / 2.0, y + above];
            let own = self.fonts.runs_along(&upright, sign, place, color, None);
            let usual = || self.fonts.runs_along(font, sign, place, color, None);
            let id = |r: &[Run]| r.first().and_then(|r| r.glyphs.first()).map(|g| g.id);
            let is_usual = || id(&own) == id(&usual());
            let by = moved_to_corner(c) * font.size;
            if is_turned(c) && is_usual() {
                // A bracket without a sign of its own for this lies on its side.
                let base = to.middle - 0.38 * font.size;
                lying(sign, y, -base, wide);
            } else if by > 0.0 && is_usual() {
                runs.extend(own.into_iter().map(|r| Run {
                    at: [r.at[0] + by, r.at[1] - by],
                    ..r
                }));
            } else {
                runs.extend(own);
            }
            if let Some(m) = marks.as_ref().filter(|_| takes_mark(c)) {
                let size = font.size * MARK;
                let mark = Font {
                    size,
                    ..(**font).clone()
                };
                let wide = self.fonts.width(&mark, &m.sign);
                let x = match m.below {
                    true => to.middle - font.size / 2.0 - size / 2.0,
                    false => to.middle + font.size / 2.0 + size / 2.0,
                };
                let of = self.fonts.metrics(&mark);
                let down = (of.ascent - of.descent) / 2.0;
                let place = [x - wide / 2.0, y + font.size / 2.0 + down];
                let color = m.color.unwrap_or(color);
                runs.extend(self.fonts.runs(&mark, &m.sign, place, color));
            }
            // Two marks may draw nearer to each other, as they do beside one
            // another.
            let next = &text[end..];
            let next = &next[..kobo_flow::clusters::end(next)];
            let both = &text[at..end + next.len()];
            y += width(both) - width(next);
            at = end;
        }
        standing.push(runs);
    }
    /// The marks over or under the letters of a line, for `text-emphasis`.
    fn marks_along(
        &self,
        font: &Font,
        text: &str,
        at: [f32; 2],
        color: Color,
        m: &Marks,
    ) -> Vec<Run> {
        let of = self.fonts.metrics(font);
        let small = Font {
            size: font.size * MARK,
            letter: 0.0,
            word: 0.0,
            ..font.clone()
        };
        let own = self.fonts.metrics(&small);
        let y = match m.below {
            true => at[1] + of.descent + own.ascent,
            false => at[1] - of.ascent - own.descent,
        };
        let wide = self.fonts.width(&small, &m.sign);
        let width = |t: &str| kobo_flow::text::width(self.fonts, font, t);
        let (mut out, mut from, mut x) = (Vec::new(), 0, at[0]);
        while from < text.len() {
            let end = from + kobo_flow::clusters::end(&text[from..]).max(1);
            let sign = &text[from..end];
            let one = width(sign);
            if sign.chars().next().is_some_and(takes_mark) {
                let place = [x + (one - font.letter - wide) / 2.0, y];
                out.extend(
                    self.fonts
                        .runs(&small, &m.sign, place, m.color.unwrap_or(color)),
                );
            }
            x += one;
            from = end;
        }
        out
    }
    /// What `text-emphasis` puts at each letter of an element.
    fn marks_of(&mut self, id: Id) -> Option<Marks> {
        if self.d.look(id).marks == [0.0; 2] {
            return None;
        }
        let k = self.d.key(self.vm, id)?;
        let style = get(self.vm, k, P::TextEmphasisStyle);
        let vertical = self.d.look(id).mode.vertical;
        let sign = crate::boxes::emphasis::sign(&style, vertical)?;
        Some(Marks {
            sign,
            color: self.own_ink(k, P::TextEmphasisColor),
            below: self.d.look(id).marks[1] > 0.0,
        })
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
                (s.background_clip.is_in_letters() && !is_clear(s.background))
                    || s.layers.iter().any(|l| l.clip.is_in_letters())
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
            let upward = look.font.turned() == Turned::Upward;
            let way = if upward { -1.0 } else { 1.0 };
            let [y, x] = [first.at[0] * way, -first.at[1] * way];
            self.push(Item::layer(Layer {
                matrix: Some([0.0, way, -way, 0.0, x, y]),
                ..Layer::default()
            }));
            let [u, v] = first.at;
            let lines = lines.into_iter().map(|l| {
                let from_there = |r: Run| Run {
                    at: [r.at[0] - u, r.at[1] - v],
                    ..r
                };
                let [x, y] = [l.at[0] - u, l.at[1] - v];
                Written {
                    runs: l.runs.into_iter().map(from_there).collect(),
                    at: [x, y],
                    width: l.width,
                    rect: Rect {
                        at: [x, y - self.fonts.metrics(&look.font).ascent],
                        size: [l.width, 0.0],
                    },
                    trims: l.trims,
                }
            });
            let lines = lines.collect();
            self.lines(lines, (color, along, shadows, stroke));
            self.push(Item::Pop);
            return;
        }
        let Some((back, frame)) = seen_through else {
            return self.lines(lines, (color, along, shadows, stroke));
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
        if !is_clear(back.background) && back.background_clip.is_in_letters() {
            self.push(Item::Fill {
                shape: near,
                brush: Brush::Solid(back.background),
            });
        }
        for l in back.layers.iter().rev().filter(|l| l.clip.is_in_letters()) {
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
    fn lines(&mut self, lines: Vec<Written>, (color, along, shadows, stroke): Decor) {
        for s in shadows.iter().rev() {
            for l in &lines {
                self.shadowed(&l.runs, std::slice::from_ref(s));
            }
        }
        // From where on a line goes along a text, on what the letters stand
        // there that it goes with, and how long it is.
        let reach = |at: [f32; 2], width: f32, trims: &[[f32; 2]], n: usize, a: &Along| {
            let [start, end] = trims.get(n).copied().unwrap_or_default();
            let length = width - start - end;
            (length > 0.0).then_some(([at[0] + start, at[1] - a.lowered], length))
        };
        for (n, a) in along.iter().enumerate() {
            let gap = match a.below {
                true => a.reach[1] + a.offset.unwrap_or(0.0),
                false => a
                    .offset
                    .unwrap_or_else(|| (a.thickness / 2.0).ceil().max(1.0)),
            };
            for l in lines.iter().filter(|_| a.under) {
                if let Some(([x, y], length)) = reach(l.at, l.width, &l.trims, n, a) {
                    self.under(&l.runs, a, [x, y + gap], length);
                }
            }
            for l in lines.iter().filter(|_| a.over) {
                if let Some(([x, y], length)) = reach(l.at, l.width, &l.trims, n, a) {
                    self.straight(a, [x, y - a.reach[0]], length);
                }
            }
        }
        let is_through = along.iter().any(|a| a.through);
        let mut ends = Vec::new();
        for l in lines {
            if is_through {
                ends.push((l.at, l.width, l.trims));
            }
            self.inked(l.runs, color, stroke);
        }
        for (n, a) in along.iter().enumerate().filter(|(_, a)| a.through) {
            for (at, width, trims) in &ends {
                if let Some(([x, y], length)) = reach(*at, *width, trims, n, a) {
                    let y = y - a.reach[0] / 3.0 - a.thickness / 2.0;
                    self.straight(a, [x, y], length);
                }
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
        let has_colors = |r: &Run| r.stroke == 0.0 && self.fonts.has_colors(r.face);
        let runs = match runs.iter().any(has_colors) {
            true => self.colored(runs),
            false => runs,
        };
        self.plain_items(runs);
    }
    fn plain_items(&mut self, runs: Vec<Run>) {
        let mut runs = runs.into_iter();
        if self.begins_anew() {
            self.out().items.extend(runs.next().map(Item::Text));
        }
        for r in runs {
            Item::add_text(&mut self.out().items, r);
        }
    }
    /// Puts in the letters that are pictures with colors of their own, and
    /// gives back the others.
    fn colored(&mut self, runs: Vec<Run>) -> Vec<Run> {
        let mut rest = Vec::with_capacity(runs.len());
        for mut run in runs {
            let mut plain = Vec::new();
            for g in run.glyphs.iter() {
                let Some((svg, to)) = self.fonts.colored(run.face, g.id, run.color) else {
                    plain.push(*g);
                    continue;
                };
                let at = |i: usize| run.at[i] + g.at[i] + to.at[i] * run.size;
                let to = Rect {
                    at: [at(0), at(1)],
                    size: to.size.map(|s| s * run.size),
                };
                let shown = super::boxes::plain(to);
                self.out().items.push(Item::Drawing { svg, to, shown });
            }
            if plain.len() < run.glyphs.len() {
                run.glyphs = plain.into();
            }
            if !run.glyphs.is_empty() {
                rest.push(run);
            }
        }
        rest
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
            self.plain_items(runs.iter().map(cast).collect());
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
        if !a.skips {
            return self.straight(a, from, length);
        }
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
            // They do not go into what stands in the line as one, but for words
            // that have small text above them, and not into that either.
            let own = look.floats() || look.is_out() || look.display == Display::RubyText;
            let is_made = *self.d.kind(i) == Kind::Anonymous;
            let is_pair = is_made && look.display == Display::InlineBlock;
            let whole = look.display.is_inline() && !self.d.is_in_lines(i);
            if own || whole && !is_pair {
                break Rc::new([]);
            }
            i = self.d.parent(i);
        };
        while let Some(i) = way.pop() {
            all = self.carried(i, all);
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
    /// The lines of what is around a box, as they are for the text in it.
    fn carried(&self, id: Id, all: Rc<[Along]>) -> Rc<[Along]> {
        if all.is_empty() || matches!(self.d.kind(id), Kind::Text(_) | Kind::Anonymous) {
            return all;
        }
        if self.d.is_in_lines(id) {
            let by = self.d.lowered(id);
            if by == 0.0 {
                return all;
            }
            let one = |a: &Along| Along {
                lowered: a.lowered + by,
                ..a.clone()
            };
            return all.iter().map(one).collect();
        }
        // What a box around others says goes along the lines of each of them,
        // as if it were said there.
        let font = &self.d.look(id).font;
        let m = self.fonts.metrics(font);
        let reach = [m.ascent, m.descent];
        if all.iter().all(|a| a.reach == reach && a.lowered == 0.0) {
            return all;
        }
        let one = |a: &Along| Along {
            thickness: match a.is_usual {
                true => usual_thickness(font.size),
                false => a.thickness,
            },
            reach,
            lowered: 0.0,
            ..a.clone()
        };
        all.iter().map(one).collect()
    }
    /// How much shorter than its text a line is that an element draws, for each
    /// piece of the text whose line is not as long as it is.
    ///
    /// What is taken away goes on from one piece to the next where one of them
    /// is not long enough for it.
    fn trims(&mut self, id: Id, k: cascade::Key, em: f32) -> Option<Rc<Trims>> {
        if !cascade::names(self.vm, k).has(skin::id(P::TextDecorationInset)) {
            return None;
        }
        let said = get(self.vm, k, P::TextDecorationInset);
        let toks = tokens(&said);
        let mut c = Cur::new(&toks);
        let first = read::read_size(&mut c)?;
        let last = read::read_size(&mut c).unwrap_or_else(|| first.clone());
        let look = self.d.look(id).clone();
        // The pieces that one line goes along: a block within the element has
        // lines of its own.
        let mut groups: Vec<Vec<((Id, u32), f32)>> = vec![Vec::new()];
        let mut line = None;
        let mut work: Vec<Option<Id>> = vec![Some(id)];
        while let Some(at) = work.pop() {
            let Some(i) = at else {
                groups.push(Vec::new());
                continue;
            };
            let own = self.d.look(i);
            if let Kind::Text(_) = self.d.kind(i) {
                let axis = own.mode.line();
                for f in self.d.place(i).fragments.iter() {
                    if f.size[axis] <= 0.0 {
                        continue;
                    }
                    let here = Some(halves(f.base));
                    if look.clones && std::mem::replace(&mut line, here) != here {
                        groups.push(Vec::new());
                    }
                    if let Some(g) = groups.last_mut() {
                        g.push(((i, f.from), f.size[axis]));
                    }
                }
                continue;
            }
            let is_apart = own.floats()
                || own.is_out()
                || own.display == Display::RubyText
                || own.display.is_inline() && !self.d.is_in_lines(i);
            if i != id && is_apart {
                continue;
            }
            let is_block = i != id && !self.d.is_in_lines(i);
            if is_block {
                groups.push(Vec::new());
                work.push(None);
            }
            work.extend(self.d.kids(i).iter().rev().map(|&k| Some(k)));
        }
        // Lines of elements side by side are to be seen as two.
        let amount = |s: &read::Size, whole: f32| match s.is_auto() {
            true => em / 12.0,
            false => s.of(whole),
        };
        // They are kept from left to right along the line as it is written.
        let is_back = look.mode.reversed != (look.font.turned() == Turned::Upward);
        let mut out = Trims::new();
        for g in groups.iter().filter(|g| !g.is_empty()) {
            let widths: Vec<f32> = g.iter().map(|p| p.1).collect();
            let whole: f32 = widths.iter().sum();
            let all = shared_out(&widths, amount(&first, whole), amount(&last, whole));
            for (p, mut trim) in g.iter().zip(all) {
                if trim != [0.0; 2] {
                    if is_back {
                        trim.reverse();
                    }
                    out.insert(p.0, trim);
                }
            }
        }
        (!out.is_empty()).then(|| Rc::new(out))
    }
    fn own_along(&mut self, id: Id) -> Option<Along> {
        self.d.source(id)?;
        let k = self.d.key(self.vm, id)?;
        if !cascade::names(self.vm, k).has(skin::id(P::TextDecorationLine)) {
            return None;
        }
        let mut along = self.along_by(id, k, None)?;
        let em = self.d.look(id).font.size;
        along.trims = self.trims(id, k, em);
        Some(along)
    }
    /// The line that some styles draw along the text of a box, in this color
    /// unless they say another.
    pub(super) fn along_by(
        &mut self,
        id: Id,
        k: cascade::Key,
        color: Option<Color>,
    ) -> Option<Along> {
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
        let own = self.own_ink(k, P::TextDecorationColor).or(color);
        let below = get(self.vm, k, P::TextUnderlinePosition).contains("under");
        let skips = &*get(self.vm, k, P::TextDecorationSkipInk) != "none";
        let m = self.fonts.metrics(&self.d.look(id).font);
        // One that a page gives a thickness has whole dots.
        let dots = crate::page::page(self.vm).options.scale as f32;
        let thickness = thickness.map(|t| match dots > 0.0 {
            true => (t * dots).round() / dots,
            false => t,
        });
        let skin = self.skin(id);
        Some(Along {
            under,
            over,
            through,
            style: line_style(&get(self.vm, k, P::TextDecorationStyle)),
            color: own.unwrap_or(skin.color),
            thickness: thickness.map_or(usual_thickness(em), |t| t.max(1.0)),
            is_usual: thickness.is_none(),
            offset,
            below,
            reach: [m.ascent, m.descent],
            lowered: 0.0,
            skips,
            trims: None,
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
            let given = cascade::given(self.vm, k, skin::id(P::TextShadow));
            let own = self.skin(id).color;
            s.shadows = read::shadows_of(&get(self.vm, k, P::TextShadow), &given, own);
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
        // Not by the style itself, which means nothing in most kinds of boxes.
        let most = look.clamp.map(usize::from);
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
        let own = self
            .element(id)
            .and_then(|n| cascade::styled_part(self.vm, n, "marker"));
        let (color, fill) = match own {
            Some(k) => {
                let color = self.color_of(k, P::Color).unwrap_or(skin.color);
                (color, self.own_ink(k, P::TextFillColor))
            }
            None => (skin.color, self.inks(id).fill),
        };
        let color = fill.unwrap_or(color);
        let back = m.look.mode.reversed;
        let vertical = m.look.mode.vertical;
        if !vertical && !m.kind.is_empty() && self.mark_picture(id, base, back) {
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
            // On a line that goes down it has its middle on that of the letters.
            let [left, top] = match (vertical, back) {
                (false, _) => [left, top],
                (true, false) => [base[0] - size / 2.0, base[1] - size - 9.0],
                (true, true) => [base[0] - size / 2.0, base[1] + 9.0],
            };
            self.bullet(&m.kind, [left, top], size, color);
            return;
        }
        if vertical {
            let long = match font.turned() {
                Turned::Together => font.size,
                _ => self.fonts.width(font, &m.text),
            };
            let start = if back { base[1] } else { base[1] - long };
            let to = Downward {
                middle: base[0],
                at: [base[0] - font.size, start],
                size: [font.size, long],
                way: Some(back),
            };
            let (mut lines, mut standing) = (Vec::new(), Vec::new());
            self.downward(font, &m.text, to, color, &None, &mut lines, &mut standing);
            self.write_lines(lines, &m.look, None, (color, &[], &[], None));
            for runs in standing {
                self.text_items(runs);
            }
            return;
        }
        let width = self.fonts.width(font, &m.text);
        let x = match back {
            true => base[0],
            false => base[0] - width,
        };
        self.runs(font, (&m.text, Some(back)), [x, base[1]], color, &[]);
    }
    /// A first letter without a color of its own has that of the box it is in,
    /// which may be another one than the block.
    fn initial_color(&mut self, letter: Id, usual: Color) -> Color {
        let own = self.d.key(self.vm, letter);
        if own.is_none_or(|k| self.color_of(k, P::Color).is_some()) {
            return usual;
        }
        let up = self.d.parent(letter);
        if up == PAGE {
            return usual;
        }
        let around = self.styled(up);
        self.skin(around).color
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
        let mut first: Option<First> = None;
        let mut i = holder;
        // The first line of a block is that of those around it too, where
        // nothing is before it. What the innermost says counts most.
        for _ in 0..100 {
            let n = self.element(i);
            // Parts of formulas are no blocks with lines.
            let block =
                n.filter(|n| !crate::boxes::formulas::is_in(&crate::page::page(self.vm).dom, *n));
            let k = block.and_then(|n| cascade::styled_part(self.vm, n, "first-line"));
            if let Some(own) = k.and_then(|k| self.first_line_of(i, k, holder)) {
                let f = first.get_or_insert(First {
                    color: None,
                    behind: None,
                    ..own
                });
                f.color = f.color.or(own.color);
                f.behind = f.behind.or(own.behind);
            }
            let up = self.d.parent(i);
            let goes_on = {
                use kobo_flow::style::Display::*;
                n.is_none() || matches!(self.d.look(i).display, Block | ListItem | FlowRoot)
            };
            if up == PAGE || !goes_on {
                break;
            }
            if n.is_some() {
                let is_flowing = |k: &&Id| {
                    let l = self.d.look(**k);
                    !l.is_out() && !l.floats()
                };
                if self.d.kids(up).iter().find(is_flowing) != Some(&i) {
                    break;
                }
            }
            i = up;
        }
        self.texts.firsts.insert(holder, first);
        first
    }
    /// The first line of a block by its rule `k`, if that is one in `holder`.
    fn first_line_of(&mut self, block: Id, k: cascade::Key, holder: Id) -> Option<First> {
        use kobo_flow::style::Display::*;
        let behind = self.color_of(k, P::BackgroundColor);
        let behind = behind.filter(|c| !is_clear(*c));
        // One that is meant for a picture behind it could not be seen.
        let is_sure =
            behind.is_some() || !cascade::names(self.vm, k).has(skin::id(P::BackgroundImage));
        let color = self.color_of(k, P::Color).filter(|_| is_sure);
        let mut work: Vec<Id> = self.d.kids(block).iter().rev().copied().collect();
        for _ in 0..1000 {
            let i = work.pop()?;
            let look = self.d.look(i);
            if look.is_out() || look.floats() {
                continue;
            }
            // A line with nothing on it is the first one all the same.
            let is_empty = match self.d.kind(i) {
                Kind::Text(t) => look.space.keep_breaks && t.starts_with('\n'),
                Kind::Break => true,
                _ => false,
            };
            if is_empty {
                return None;
            }
            let place = self.d.place(i);
            if let Some(f) = place.fragments.first() {
                // What stands on a line is on the first one, whatever it is.
                let base = f.base;
                return (place.holder == holder).then_some(First {
                    base,
                    color,
                    behind,
                });
            }
            match look.display {
                Block | ListItem | FlowRoot | Inline => {
                    work.extend(self.d.kids(i).iter().rev());
                }
                InlineBlock => {}
                _ => return None,
            }
        }
        None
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
            bends: Default::default(),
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
