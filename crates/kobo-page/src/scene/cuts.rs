//! Lines that have no room for all that is on them, and what stands where
//! they break off: three dots, or the words that a page has for it.
//!
//! The layout knows nothing of this, as nothing moves for it: only less is
//! drawn. So it is worked out when the first text of a block is painted, for
//! all of its lines at once.

use super::read;
use super::skin::{self, get, Area, P};
use super::Painter;
use crate::css::cascade;
use kobo_dom::token::{all as tokens, Token};
use kobo_flow::style::{Float, Font, Overflow};
use kobo_flow::{clusters, text, Fonts, Fragment, Id, Kind, PAGE};
use kobo_js::shape::{QuickMap, QuickSet};
use kobo_paint::fonts::FontBook;
use kobo_paint::scene::Color;
use std::ops::Range;
use std::rc::Rc;

/// So many floats of a block make its lines shorter here. A page that has more
/// beside one text has its dots a little further out.
const MOST_FLOATS: usize = 64;

/// What is drawn of the lines of a block that has too much on some of them.
pub(super) struct Cut {
    /// What stands for the rest looks like the text of the block itself.
    pub font: Rc<Font>,
    pub color: Color,
    /// By the box of a text and the number of the piece of it. Those that stay
    /// as they are are not in here.
    pub parts: QuickMap<(Id, u32), Part>,
    /// The boxes on lines that have no room.
    gone: QuickSet<Id>,
}
/// What is left of a piece of text.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Part {
    pub shown: Range<usize>,
    /// Where it begins from the corner of the block, and how wide it is.
    pub at: f32,
    pub width: f32,
    /// What is drawn with it for the rest of the line, and where.
    pub ends: Vec<(Rc<str>, f32)>,
}
/// Something on a line.
struct Piece {
    id: Id,
    /// Which piece of a text it is. `None` for a box.
    number: Option<u32>,
    base: f32,
    sides: [f32; 2],
    shown: Range<usize>,
    gone: bool,
}
/// How much of a text a line has room for.
pub(super) struct Fit {
    pub shown: Range<usize>,
    pub width: f32,
}

/// What a style has at the left and the right end of lines that are too long.
/// One word is for the end that lines go to.
fn ends_in(text: &str, back: bool) -> [Option<Rc<str>>; 2] {
    let mut all: Vec<Option<Rc<str>>> = Vec::new();
    for t in tokens(text) {
        match &t.t {
            Token::Ident(w) if w.eq_ignore_ascii_case("ellipsis") => {
                all.push(Some("\u{2026}".into()));
            }
            Token::Ident(_) => all.push(None),
            // It is one line whatever is in it.
            Token::Str(s) => all.push(Some(s.replace(char::is_control, " ").into())),
            _ => {}
        }
    }
    match &all[..] {
        [one] if back => [one.clone(), None],
        [one] => [None, one.clone()],
        [left, right, ..] => [left.clone(), right.clone()],
        [] => [None, None],
    }
}
/// Which part of a text goes into so much room, by whole signs, from its start
/// or from its end.
pub(super) fn fitting(
    fonts: &dyn Fonts,
    font: &Font,
    text: &str,
    from_start: bool,
    room: f32,
    least: usize,
) -> Fit {
    let mut edges = vec![0];
    let mut at = 0;
    while let Some(rest) = text.get(at..).filter(|r| !r.is_empty()) {
        at += clusters::end(rest).max(1);
        edges.push(at.min(text.len()));
    }
    let count = edges.len() - 1;
    let part = |n: usize| match from_start {
        true => 0..edges[n],
        false => edges[count - n]..text.len(),
    };
    let width = |n: usize| {
        let t = text.get(part(n)).unwrap_or("");
        text::width(fonts, font, t)
    };
    let (mut low, mut high) = (0, count);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if width(mid) <= room + 0.01 {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let n = low.max(least).min(count);
    Fit {
        shown: part(n),
        width: if n == 0 { 0.0 } else { width(n) },
    }
}
/// The font that a piece of text is written in, whose spaces may be wider than
/// usual to fill the line.
pub(super) fn stretched(font: &Rc<Font>, f: &Fragment) -> Rc<Font> {
    if f.stretch == 0.0 {
        return font.clone();
    }
    let letter = if f.by_letter { f.stretch } else { 0.0 };
    Rc::new(Font {
        word: font.word + f.stretch - letter,
        letter: font.letter + letter,
        ..(**font).clone()
    })
}

impl Painter<'_, '_> {
    /// What stands at the left and right ends of the lines of a box that are
    /// too long. `None` if they are only cut off, as nearly all are.
    pub(super) fn line_ends(&mut self, id: Id) -> Option<[Option<Rc<str>>; 2]> {
        let k = self.d.key(self.vm, id)?;
        if !cascade::names(self.vm, k).has(skin::id(P::TextOverflow)) {
            return None;
        }
        let back = self.d.look(id).mode.reversed;
        let ends = ends_in(&get(self.vm, k, P::TextOverflow), back);
        ends.iter().any(Option::is_some).then_some(ends)
    }
    /// What is drawn of the lines of a block, if any has too much on it.
    pub(super) fn make_cut(&mut self, holder: Id) -> Option<Cut> {
        let look = self.d.look(holder).clone();
        if look.overflow[0] == Overflow::Visible || look.mode.vertical {
            return None;
        }
        let ends = self.line_ends(holder)?;
        let frame = self.frame(holder);
        let corner = frame.border.at;
        let room = frame.area(Area::Content);
        let left = room.at[0] - corner[0];
        let room = [left, left + room.size[0]];
        let (mut texts, mut boxes, floats) = self.on_lines(holder);
        if texts.is_empty() {
            return None;
        }
        texts.sort_by(|a, b| a.base.total_cmp(&b.base));
        // Letters that are higher or lower than others are on their line.
        let near = look.font.size * 0.4;
        let mut lines: Vec<Vec<Piece>> = Vec::new();
        let mut bases: Vec<f32> = Vec::new();
        for t in texts {
            match bases.last() {
                Some(b) if t.base - b <= near => {}
                _ => {
                    bases.push(t.base);
                    lines.push(Vec::new());
                }
            }
            if let Some(line) = lines.last_mut() {
                line.push(t);
            }
        }
        // A box stands on the first line whose letters are below its top.
        for b in boxes.drain(..) {
            let i = bases.partition_point(|x| *x < b.base).min(lines.len() - 1);
            lines[i].push(b);
        }
        let font = look.font.clone();
        let widths = ends.clone().map(|e| {
            let width = |t: Rc<str>| text::width(self.fonts, &font, &t);
            e.map_or(0.0, width)
        });
        let color = self.skin(holder).color;
        let mut out = Cut {
            font,
            color,
            parts: QuickMap::default(),
            gone: QuickSet::default(),
        };
        for (mut line, base) in lines.into_iter().zip(bases) {
            let mut room = room;
            for ([left, top, right, bottom], is_left) in &floats {
                if *top < base && *bottom > base - near {
                    match is_left {
                        true => room[0] = room[0].max(*right),
                        false => room[1] = room[1].min(*left),
                    }
                }
            }
            let is_out = |p: &Piece| [p.sides[0] < room[0] - 0.5, p.sides[1] > room[1] + 0.5];
            let sees = |i: usize| {
                let mut all = line.iter().filter(|p| is_out(p)[i]);
                ends[i].is_some() && all.any(|p| self.has_ink(p))
            };
            let over = [sees(0), sees(1)];
            // The layout has put a mark on it already, as the last line there is.
            let is_ended = self
                .d
                .end_mark(holder)
                .is_some_and(|m| m.at[1] - base < near);
            if over == [false; 2] || is_ended {
                continue;
            }
            line.sort_by(|a, b| a.sides[0].total_cmp(&b.sides[0]));
            let mut marks: Vec<(Rc<str>, f32)> = Vec::new();
            for i in (0..2).filter(|i| over[*i]) {
                let Some(text) = &ends[i] else { continue };
                let limit = match i {
                    0 => room[0] + widths[0],
                    _ => room[1] - widths[1],
                };
                // The first sign on a line stays, whether there is room or not.
                let begins = (i == 1) != look.mode.reversed;
                let end = self.shorten(&mut line, i == 1, limit, begins);
                marks.push((text.clone(), if i == 0 { end - widths[0] } else { end }));
            }
            self.note(&mut out, &line, marks);
        }
        Some(out)
    }
    /// The pieces of text on the lines of a block, the boxes on them, and the
    /// edges of the floats beside them with whether they are on the left.
    #[allow(clippy::type_complexity)]
    fn on_lines(&self, holder: Id) -> (Vec<Piece>, Vec<Piece>, Vec<([f32; 4], bool)>) {
        let (mut texts, mut boxes, mut floats) = (Vec::new(), Vec::new(), Vec::new());
        let mut work = vec![holder];
        while let Some(i) = work.pop() {
            for &k in self.d.kids(i) {
                let p = self.d.place(k);
                if p.holder != holder {
                    continue;
                }
                let look = self.d.look(k);
                if !self.d.is_in_lines(k) {
                    let m = p.margin;
                    let sides = [p.at[0] - m[3], p.at[0] + p.size[0] + m[1]];
                    let rows = [p.at[1] - m[0], p.at[1] + p.size[1] + m[2]];
                    if look.floats() {
                        if floats.len() < MOST_FLOATS {
                            let edges = [sides[0], rows[0], sides[1], rows[1]];
                            floats.push((edges, look.float == Float::Left));
                        }
                    } else if look.display.is_inline() && !look.is_out() {
                        boxes.push(Piece {
                            id: k,
                            number: None,
                            base: rows[0],
                            sides,
                            shown: 0..0,
                            gone: false,
                        });
                    }
                    continue;
                }
                work.push(k);
                if !matches!(self.d.kind(k), Kind::Text(_)) {
                    continue;
                }
                for (n, f) in p.fragments.iter().enumerate() {
                    if f.to <= f.from {
                        continue;
                    }
                    texts.push(Piece {
                        id: k,
                        number: u32::try_from(n).ok(),
                        base: f.base,
                        sides: [f.at[0], f.at[0] + f.size[0]],
                        shown: 0..self.d.text(k, f).len(),
                        gone: false,
                    });
                }
            }
        }
        (texts, boxes, floats)
    }
    fn fragment(&self, p: &Piece) -> Option<&Fragment> {
        let n = usize::try_from(p.number?).ok()?;
        self.d.place(p.id).fragments.get(n)
    }
    /// Spaces that go beyond the end of a line are missed by nobody.
    fn has_ink(&self, p: &Piece) -> bool {
        match self.fragment(p) {
            Some(f) => !self.d.text(p.id, f).trim().is_empty(),
            None => true,
        }
    }
    /// Takes away what is on a line beyond a place towards its left or its
    /// right end. Tells where the rest ends.
    fn shorten(&self, line: &mut [Piece], right: bool, limit: f32, begins: bool) -> f32 {
        let side = usize::from(right);
        let (count, mut end, mut is_past) = (line.len(), limit, false);
        for step in 0..count {
            let p = &mut line[if right { step } else { count - 1 - step }];
            if is_past {
                p.gone = true;
            }
            if p.gone {
                continue;
            }
            let over = match right {
                true => p.sides[1] > limit + 0.01,
                false => p.sides[0] < limit - 0.01,
            };
            if over {
                is_past = true;
                self.shorten_one(p, right, limit, begins && step == 0);
                if p.gone {
                    p.sides[side] = p.sides[1 - side];
                }
            }
            end = p.sides[side];
        }
        end
    }
    fn shorten_one(&self, p: &mut Piece, right: bool, limit: f32, is_first: bool) {
        let Some(f) = self.fragment(p) else {
            p.gone = !is_first;
            return;
        };
        let text = self.d.text(p.id, f);
        let font = stretched(&self.d.look(p.id).font, f);
        let room = match right {
            true => limit - p.sides[0],
            false => p.sides[1] - limit,
        };
        let shown = text.get(p.shown.clone()).unwrap_or("");
        // Letters that go to the left have their last ones at the left.
        let from_start = right != f.leftward;
        let least = usize::from(is_first);
        let fit = fitting(self.fonts, &font, shown, from_start, room, least);
        let from = p.shown.start;
        p.shown = from + fit.shown.start..from + fit.shown.end;
        match right {
            true => p.sides[1] = p.sides[0] + fit.width,
            false => p.sides[0] = p.sides[1] - fit.width,
        }
        p.gone = p.shown.is_empty();
    }
    /// Writes down what came out for a line. What stands at its ends goes with
    /// one of its texts, as these are what is painted.
    fn note(&self, out: &mut Cut, line: &[Piece], marks: Vec<(Rc<str>, f32)>) {
        let host = |p: &&Piece| p.number.is_some();
        let host = line.iter().filter(|p| !p.gone).find(host);
        let host = host.or_else(|| line.iter().find(|p| p.number.is_some()));
        let host = host.map(|p| (p.id, p.number));
        for p in line {
            let Some(n) = p.number else {
                if p.gone {
                    out.gone.insert(p.id);
                }
                continue;
            };
            let part = Part {
                shown: if p.gone { 0..0 } else { p.shown.clone() },
                at: p.sides[0],
                width: p.sides[1] - p.sides[0],
                ends: match host == Some((p.id, p.number)) {
                    true => marks.clone(),
                    false => Vec::new(),
                },
            };
            out.parts.insert((p.id, n), part);
        }
    }
    /// Whether a box on a line is not shown as the line ends before it.
    pub(super) fn is_cut_away(&mut self, id: Id) -> bool {
        let holder = self.d.place(id).holder;
        if holder == PAGE || self.d.look(holder).overflow[0] == Overflow::Visible {
            return false;
        }
        self.cut_of(holder).is_some_and(|c| c.gone.contains(&id))
    }
    /// The color of the words of a block, for what stands for more of them.
    pub(super) fn end_color(&self, c: &Cut, first: Option<Color>) -> Option<Color> {
        Some(first.unwrap_or(c.color)).filter(|c| !read::is_clear(*c))
    }
}
/// How a line of a field is drawn that has no room for all of it: which part
/// of the text, and where that and the mark for the rest begin in the room.
/// `None` if all of it fits.
pub(super) fn short_line(
    fonts: &FontBook,
    font: &Font,
    text: &str,
    room: f32,
    ends: &[Option<Rc<str>>; 2],
    back: bool,
) -> Option<(Range<usize>, f32, Rc<str>, f32)> {
    if text::width(fonts, font, text.trim_end()) <= room + 0.5 {
        return None;
    }
    let mark = ends[usize::from(!back)].clone()?;
    let own = text::width(fonts, font, &mark);
    let from_start = back == text::has_leftward_letter(text);
    let fit = fitting(fonts, font, text, from_start, room - own, 1);
    let (at, end) = match back {
        true => (room - fit.width, room - fit.width - own),
        false => (0.0, fit.width),
    };
    Some((fit.shown, at, mark, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_word_is_for_the_end_that_lines_go_to_and_two_are_for_left_and_right() {
        let dots: Option<Rc<str>> = Some("\u{2026}".into());
        assert_eq!(ends_in("ellipsis", false), [None, dots.clone()]);
        assert_eq!(ends_in("ellipsis", true), [dots.clone(), None]);
        assert_eq!(ends_in("clip ellipsis", true), [None, dots.clone()]);
        assert_eq!(ends_in("\"a\\c b\"", false), [None, Some("a b".into())]);
        assert_eq!(ends_in("clip", false), [None, None]);
    }
}
