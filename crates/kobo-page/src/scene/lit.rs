//! Text that a script has marked with `CSS.highlights`, in the look that style
//! sheets give it with `::highlight()`.
//!
//! The letters are the ones that were laid out: each is painted in the color of
//! the stretch it begins in, over what is behind that. So nothing moves, and no
//! letter is painted twice.

use super::read::{self, is_clear};
use super::skin::{self, get, P};
use super::text::{Along, Written};
use super::Painter;
use crate::css::cascade::{self, Key};
use crate::flow::Source;
use crate::highlights::{marked, Marked, Stretch};
use kobo_dom::NodeId;
use kobo_flow::{Fragment, Id};
use kobo_js::shape::QuickMap;
use kobo_paint::scene::{Brush, Color, Glyph, Item, Rect, Run};
use std::rc::Rc;

/// What one highlight does to the text of one element.
#[derive(Default)]
struct Look {
    /// `None` for the color that is there without it.
    color: Option<Color>,
    behind: Option<Color>,
    along: Option<Along>,
    shadows: Vec<read::Shadow>,
}
/// The marked texts of a document, and the looks that were asked for so far.
/// Looking for the first of them is left until some text is painted.
#[derive(Default)]
pub struct Lights {
    all: Option<Option<Rc<Marked>>>,
    looks: QuickMap<(Id, u16), Rc<Look>>,
    /// What is marked in the field that is painted next.
    pub(super) typed: Option<Lit>,
}
/// The marked stretches of one text.
pub(super) struct Lit {
    all: Rc<Marked>,
    text: NodeId,
    owner: Id,
}
impl Lit {
    fn stretches(&self) -> &[Stretch] {
        self.all.texts.get(&self.text).map_or(&[], |s| s)
    }
}
/// A stretch on one line.
pub(super) struct Shine {
    /// Where it is on the page.
    rect: Rect,
    pub color: Option<Color>,
    pub along: Vec<Along>,
    pub shadows: Vec<read::Shadow>,
}

#[allow(clippy::too_many_arguments)]
impl Painter<'_, '_> {
    /// What is marked of a text. On most pages nothing is.
    pub(super) fn lit(&mut self, id: Id, owner: Id) -> Option<Lit> {
        if self.lights.all.is_none() {
            let all = marked(self.vm, self.doc);
            self.lights.all = Some(all.map(Rc::new));
        }
        let all = self.lights.all.clone()??;
        let Some(Source::Text(text)) = self.d.source(id) else {
            return None;
        };
        let has = all.texts.contains_key(&text);
        has.then_some(Lit { all, text, owner })
    }
    /// The same for what is typed in a field.
    pub(super) fn lit_field(&mut self, id: Id, n: NodeId) -> Option<Lit> {
        if self.lights.all.is_none() {
            let all = marked(self.vm, self.doc);
            self.lights.all = Some(all.map(Rc::new));
        }
        let all = self.lights.all.clone()??;
        let has = all.texts.contains_key(&n);
        has.then_some(Lit {
            all,
            text: n,
            owner: id,
        })
    }
    /// Gives the letters of a line in a field the look of what marks them.
    /// `from` is the byte of the value that the line begins with, and `line` its
    /// box, as wide as nothing. What is behind the letters is painted at once.
    pub(super) fn shine_typed(
        &mut self,
        lit: &Lit,
        font: &kobo_flow::style::Font,
        text: &str,
        from: usize,
        line: Rect,
        usual: Color,
        mut runs: Vec<Run>,
    ) -> Vec<Run> {
        let to = from + text.len();
        let mut out = Vec::new();
        for s in lit.stretches() {
            let (a, b) = (s.from as usize, s.to as usize);
            let (a, b) = (a.clamp(from, to) - from, b.clamp(from, to) - from);
            let (Some(before), Some(with)) = (text.get(..a), text.get(..b)) else {
                continue;
            };
            if a >= b {
                continue;
            }
            let x = kobo_flow::Fonts::width(self.fonts, font, before);
            let end = kobo_flow::Fonts::width(self.fonts, font, with);
            let mut one = Shine {
                rect: Rect {
                    at: [line.at[0] + x, line.at[1]],
                    size: [end - x, line.size[1]],
                },
                color: None,
                along: Vec::new(),
                shadows: Vec::new(),
            };
            for &which in s.on.iter() {
                let look = self.look_of(lit, which);
                if let Some(c) = look.behind {
                    self.push(Item::Fill {
                        shape: super::boxes::plain(one.rect),
                        brush: Brush::Solid(c),
                    });
                }
                one.color = look.color.or(one.color);
            }
            if one.color.is_some() {
                out.extend(one.take(&mut runs, usual, line.at, 0).runs);
            }
        }
        out.extend(runs);
        out
    }
    fn look_of(&mut self, lit: &Lit, which: u16) -> Rc<Look> {
        let key = (lit.owner, which);
        if let Some(l) = self.lights.looks.get(&key) {
            return l.clone();
        }
        let name = &lit.all.names[usize::from(which)];
        let n = page_element(self, lit);
        let k = n.and_then(|n| cascade::highlight(self.vm, n, name));
        let look = Rc::new(k.map_or_else(Look::default, |k| self.read_look(lit.owner, k)));
        self.lights.looks.insert(key, look.clone());
        look
    }
    fn read_look(&mut self, owner: Id, k: Key) -> Look {
        let mut color = |p: P| {
            let at = cascade::says_of_highlight(self.vm, k, skin::id(p))?;
            let given = cascade::plain(self.vm, at, skin::id(p))?;
            // That is the color of what is below this one.
            match given.eq_ignore_ascii_case("currentcolor") {
                true => None,
                false => read::color(&get(self.vm, at, p)),
            }
        };
        let own = color(P::Color);
        let own = color(P::TextFillColor).or(own);
        let behind = color(P::BackgroundColor).filter(|c| !is_clear(*c));
        let mut says = |p: P| cascade::says_of_highlight(self.vm, k, skin::id(p)).is_some();
        let (has_shadow, has_line) = (says(P::TextShadow), says(P::TextDecorationLine));
        Look {
            color: own,
            behind,
            shadows: match has_shadow {
                true => read::shadows(&get(self.vm, k, P::TextShadow)),
                false => Vec::new(),
            },
            along: match has_line {
                true => self.along_by(owner, k, own),
                false => None,
            },
        }
    }
    /// The marked stretches in a piece of text, whose holder is at `corner`.
    /// What is behind them is painted at once, as it goes below all letters.
    pub(super) fn shine(
        &mut self,
        lit: &Lit,
        id: Id,
        f: &Fragment,
        corner: [f32; 2],
    ) -> Vec<Shine> {
        let all = lit.stretches();
        let first = all.partition_point(|s| s.to <= f.from);
        let mut out = Vec::new();
        for s in all[first..].iter().take_while(|s| s.from < f.to) {
            let Some(part) = self.d.cut_to(id, f, s.from, s.to) else {
                continue;
            };
            let at = [corner[0] + part.at[0], corner[1] + part.at[1]];
            let mut one = Shine {
                rect: Rect {
                    at,
                    size: part.size,
                },
                color: None,
                along: Vec::new(),
                shadows: Vec::new(),
            };
            for &which in s.on.iter() {
                let look = self.look_of(lit, which);
                if let Some(c) = look.behind {
                    self.push(Item::Fill {
                        shape: super::boxes::plain(one.rect),
                        brush: Brush::Solid(c),
                    });
                }
                one.color = look.color.or(one.color);
                one.along.extend(look.along.clone());
                one.shadows.extend(look.shadows.iter().cloned());
            }
            if one.color.is_some() || !one.along.is_empty() || !one.shadows.is_empty() {
                out.push(one);
            }
        }
        out
    }
}
/// The element that a marked text is in.
fn page_element(p: &mut Painter, lit: &Lit) -> Option<NodeId> {
    if crate::page::page(p.vm).dom.is_element(lit.text) {
        return Some(lit.text);
    }
    cascade::above(p.vm, (lit.text, 0)).map(|k| k.0)
}
impl Shine {
    /// Takes the letters of this stretch out of some runs, and gives them its
    /// color where they had the `usual` one: a mark over a letter may have its
    /// own. `way` tells which way
    /// along the line these were written: 0 from left to right, 1 for a line
    /// that runs down the page and -1 for one that runs up.
    pub(super) fn take(
        &self,
        from: &mut Vec<Run>,
        usual: Color,
        base: [f32; 2],
        way: i8,
    ) -> Written {
        let Rect { at, size } = self.rect;
        let (start, length) = match way {
            0 => (at[0], size[0]),
            1 => (at[1], size[1]),
            _ => (-(at[1] + size[1]), size[1]),
        };
        // Letters that stand closer to each other than they are wide begin a
        // little before the place that the widths of the words tell.
        let is_in = |r: &Run, g: &Glyph| {
            let x = r.at[0] + g.at[0] + r.size * 0.12;
            x >= start && x < start + length
        };
        let runs = split(from, is_in);
        let runs = self.colored(runs, usual);
        Written {
            runs,
            at: [start, base[1]],
            width: length,
            rect: Rect {
                at: [start, at[1]],
                size,
            },
            trims: Vec::new(),
        }
    }
    /// The same for letters that stand below each other.
    pub(super) fn take_standing(&self, from: &mut Vec<Run>, usual: Color) -> Vec<Run> {
        let (start, length) = (self.rect.at[1], self.rect.size[1]);
        let runs = split(from, |r, g| {
            let middle = r.at[1] + g.at[1] - r.size / 2.0;
            middle >= start && middle < start + length
        });
        self.colored(runs, usual)
    }
    fn colored(&self, mut runs: Vec<Run>, usual: Color) -> Vec<Run> {
        if let Some(c) = self.color {
            for r in runs.iter_mut().filter(|r| r.color == usual) {
                r.color = c;
            }
        }
        runs
    }
}
/// Takes out the letters that `is_in` is true of.
fn split(from: &mut Vec<Run>, is_in: impl Fn(&Run, &Glyph) -> bool) -> Vec<Run> {
    let mut out = Vec::new();
    from.retain_mut(|r| {
        let (own, rest): (Vec<Glyph>, Vec<Glyph>) = r.glyphs.iter().partition(|g| is_in(r, g));
        if own.is_empty() {
            return true;
        }
        let glyphs = own.into();
        out.push(Run {
            glyphs,
            ..r.clone()
        });
        r.glyphs = rest.into();
        !r.glyphs.is_empty()
    });
    out
}
