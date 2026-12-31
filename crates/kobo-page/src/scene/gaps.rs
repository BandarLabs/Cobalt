//! The lines in the gaps of a grid, of a flexible box and between columns.
//!
//! How much shorter or longer a line is where another gap crosses it depends on
//! whether anything else is drawn that far, so it is first found out what there
//! is of each line, and then where each begins and ends.

use super::read::{self, Size};
use super::skin;
use super::Painter;
use crate::css::cascade;
use crate::css::decl::for_gaps;
use kobo_flow::gaps::{Gap, Part};
use kobo_flow::Id;
use kobo_paint::scene::{Color, LineStyle, Rect};

/// This much is not told from nothing.
const NEAR: f32 = 0.01;

/// How the lines between columns, or those between rows, are said to be.
struct Look {
    styles: String,
    widths: String,
    colors: String,
    breaks: String,
    seen: String,
    /// How much shorter they are at their beginning and their end: where the
    /// box ends, and where another gap crosses them.
    caps: [Inset; 2],
    junctions: [Inset; 2],
}
/// How much of a line is left out at an end.
#[derive(Clone, PartialEq)]
enum Inset {
    By(Size),
    /// None of it, and it goes on until it covers the line that crosses it.
    Joins,
}
impl Inset {
    fn read(t: &str) -> Self {
        match t {
            "overlap-join" => Inset::Joins,
            t => Inset::By(read::size(t).unwrap_or(read::NONE)),
        }
    }
}

/// A line in a gap that is seen.
struct Line {
    style: LineStyle,
    width: f32,
    color: Color,
}
/// A stretch of a line, and how wide the gaps are that it begins and ends at,
/// if it does.
#[derive(Clone, Copy)]
struct Stretch {
    at: [f32; 2],
    ends: [Option<f32>; 2],
}
impl Stretch {
    fn low(&self) -> f32 {
        self.at[0].min(self.at[1])
    }
    fn high(&self) -> f32 {
        self.at[0].max(self.at[1])
    }
}
/// A stretch as one that it may meet sees it.
#[derive(Clone, Copy)]
struct Other {
    middle: f32,
    low: f32,
    high: f32,
    width: f32,
}

impl Painter<'_, '_> {
    pub(super) fn between_items(&mut self, id: Id) {
        let pieces = self.d.gaps_in_pieces(id);
        if pieces.is_empty() {
            return;
        }
        let Some(k) = self.d.key(self.vm, id) else {
            return;
        };
        let look = self.d.look(id);
        let has_columns =
            look.columns.is_some() && !look.display.is_flex() && !look.display.is_grid();
        let rules = Rules::read(self.vm, k, has_columns);
        let letters = self.skin(id).color;
        let mut from = self.at(id);
        if let Some(n) = self.element(id) {
            let by = self.d.scrolled(n);
            from = [from[0] - by[0], from[1] - by[1]];
        }
        // They are within the box, and cut off where that is.
        let within = self.clip_in(id);
        let around = self.clip_of(id);
        if within != around {
            self.go_to(within);
        }
        for (gaps, by) in &pieces {
            let at = [from[0] + by[0], from[1] + by[1]];
            rules.each(gaps, letters, at, |r, axis, style, color| {
                self.gap_line(r, axis, style, color);
            });
        }
        if within != around {
            self.go_to(around);
        }
    }
}

/// Share the geometry of painted lines with visibility observers.
pub(crate) struct Rules {
    looks: [Look; 2],
    is_over: bool,
}
impl Rules {
    pub(crate) fn read(vm: &mut kobo_js::Vm, k: cascade::Key, has_columns: bool) -> Self {
        let mut say = |name: &str| cascade::named(vm, k, name).to_string();
        let is_over = say("rule-overlap") == "column-over-row";
        let looks = ["column", "row"].map(|way| {
            let mut own = |name: &str| say(&format!("{way}-rule-{name}"));
            let mut look = Look {
                styles: own("style"),
                widths: own("width"),
                colors: own("color"),
                breaks: own("break"),
                seen: own("visibility-items"),
                caps: ["start", "end"].map(|e| Inset::read(&own(&format!("inset-cap-{e}")))),
                junctions: ["start", "end"]
                    .map(|e| Inset::read(&own(&format!("inset-junction-{e}")))),
            };
            // Between columns lines stop at each gap between rows, and are only
            // where there is something on both sides.
            if has_columns {
                let (breaks, seen) = match way {
                    "column" => ("intersection", "between"),
                    _ => ("none", "all"),
                };
                if look.breaks == "normal" {
                    look.breaks = breaks.into();
                }
                if look.seen == "normal" {
                    look.seen = seen.into();
                }
            }
            look
        });
        Self { looks, is_over }
    }
    pub(crate) fn each(
        &self,
        gaps: &[Gap],
        letters: Color,
        from: [f32; 2],
        mut draw: impl FnMut(Rect, usize, LineStyle, Color),
    ) {
        let looks = &self.looks;
        let is_over = self.is_over;
        let lines = lines(gaps, looks, letters);
        let own: Vec<Vec<Stretch>> = (gaps.iter().zip(&lines))
            .map(|(g, line)| match line {
                Some(_) => stretches(g, &looks[usize::from(g.is_row)]),
                None => Vec::new(),
            })
            .collect();
        // Most have the same said for all ends, and need not know what is there.
        let asks = |l: &Look| l.junctions != l.caps || l.junctions.contains(&Inset::Joins);
        let others = looks
            .iter()
            .any(asks)
            .then(|| [false, true].map(|is_row| others(gaps, &lines, &own, is_row)));
        for is_row in [is_over, !is_over] {
            let look = &looks[usize::from(is_row)];
            for ((g, line), own) in gaps.iter().zip(&lines).zip(&own) {
                let Some(line) = line.as_ref().filter(|_| g.is_row == is_row) else {
                    continue;
                };
                for [a, b] in spans(g, own, look, others.as_ref()) {
                    let mut r = Rect {
                        at: from,
                        size: [line.width; 2],
                    };
                    r.at[g.axis] += g.middle - line.width / 2.0;
                    r.at[1 - g.axis] += a.min(b);
                    r.size[1 - g.axis] = (b - a).abs();
                    if r.size[1 - g.axis] > 0.0 {
                        draw(r, g.axis, line.style, line.color);
                    }
                }
            }
        }
    }
}
/// What is drawn in each gap, if anything is.
fn lines(gaps: &[Gap], looks: &[Look; 2], letters: Color) -> Vec<Option<Line>> {
    // Each lane of a grid has a list of its own, and most of these are as long.
    let mut lists: [Option<(usize, [Vec<&str>; 3])>; 2] = [None, None];
    let one = |g: &Gap| {
        let i = usize::from(g.is_row);
        let look = &looks[i];
        let lists = match &mut lists[i] {
            Some((of, all)) if *of == g.of => &*all,
            slot => {
                let all = [&look.styles, &look.widths, &look.colors];
                &slot.insert((g.of, all.map(|t| for_gaps(t, g.of)))).1
            }
        };
        let at = |i: usize| lists[i].get(g.nth).copied().unwrap_or_default();
        // A line has no inside for these two to be about.
        let style = match skin::line_style(at(0)) {
            LineStyle::Inset => LineStyle::Ridge,
            LineStyle::Outset => LineStyle::Groove,
            s => s,
        };
        let width = read::px(at(1));
        (style != LineStyle::None && width > 0.0).then(|| Line {
            style,
            width,
            color: read::color(at(2)).unwrap_or(letters),
        })
    };
    gaps.iter().map(one).collect()
}
/// What there is of the line in a gap: it stops behind what stands on the gap,
/// and may do so wherever another gap crosses it.
fn stretches(g: &Gap, look: &Look) -> Vec<Stretch> {
    let is_through = look.breaks == "none";
    let is_seen = |p: &Part| match &*look.seen {
        "around" => p.beside != [false; 2],
        "between" => p.is_between,
        _ => true,
    };
    let is_there = |p: &Part| is_seen(p) && (!p.is_covered || is_through);
    // What a line goes on behind and is not seen there does not end it at the
    // gap before that.
    let hidden = |i: Option<usize>| {
        let p = g.parts.get(i?)?;
        (is_through && p.is_covered && !is_seen(p)).then_some(p)
    };
    let mut all: Vec<Stretch> = Vec::new();
    // Whether the last one goes on.
    let mut goes_on = false;
    for (i, p) in g.parts.iter().enumerate() {
        if !is_there(p) {
            goes_on = false;
            continue;
        }
        let (mut at, mut ends) = ([p.from, p.to], p.ends);
        if let Some(h) = hidden(i.checked_sub(1)) {
            (at[0], ends[0]) = (h.to, None);
        }
        if let Some(h) = hidden(Some(i + 1)) {
            (at[1], ends[1]) = (h.from, None);
        }
        match all.last_mut().filter(|_| goes_on || p.goes_on) {
            Some(s) if goes_on || s.at[1] == at[0] => (s.at[1], s.ends[1]) = (at[1], ends[1]),
            _ => all.push(Stretch { at, ends }),
        }
        goes_on = look.breaks != "intersection" || p.is_flanked;
    }
    all
}
/// All stretches one way, by where they are across it and then along it.
fn others(gaps: &[Gap], lines: &[Option<Line>], own: &[Vec<Stretch>], is_row: bool) -> Vec<Other> {
    let mut all = Vec::new();
    for ((g, line), own) in gaps.iter().zip(lines).zip(own) {
        let Some(line) = line.as_ref().filter(|_| g.is_row == is_row) else {
            continue;
        };
        all.extend(own.iter().map(|s| Other {
            middle: g.middle,
            low: s.low(),
            high: s.high(),
            width: line.width,
        }));
    }
    all.sort_by(|a, b| (a.middle.total_cmp(&b.middle)).then(a.low.total_cmp(&b.low)));
    all
}
/// How wide the widest of those lines is that has its middle in some range and
/// gets as far as another one.
fn widest(all: &[Other], middles: [f32; 2], along: [f32; 2]) -> Option<f32> {
    let mut widest: Option<f32> = None;
    let mut i = all.partition_point(|o| o.middle < middles[0] - NEAR);
    while let Some(first) = all.get(i).filter(|o| o.middle <= middles[1] + NEAR) {
        let same = &all[i..];
        let same = &same[..same.partition_point(|o| o.middle <= first.middle)];
        i += same.len().max(1);
        // Of those in one gap the last that begins before the end gets furthest.
        let near = same.partition_point(|o| o.low <= along[1] + NEAR);
        if let Some(o) = near.checked_sub(1).and_then(|n| same.get(n)) {
            if o.high >= along[0] - NEAR {
                widest = Some(widest.map_or(o.width, |w| w.max(o.width)));
            }
        }
    }
    widest
}
/// Where the stretches of a line begin and end once as much is left out as is
/// said.
fn spans(g: &Gap, own: &[Stretch], look: &Look, others: Option<&[Vec<Other>; 2]>) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::with_capacity(own.len());
    // Whether the last one reaches for the one after it.
    let mut reaches = false;
    for s in own {
        let way = if s.at[1] < s.at[0] { -1.0 } else { 1.0 };
        let ends = [0, 1].map(|i| {
            let wide = s.ends[i].unwrap_or(0.0);
            let crossed = s.ends[i].and_then(|_| others?.get(usize::from(!g.is_row)));
            let far = s.at[i] + wide * way * [-1.0, 1.0][i];
            let across = [g.middle - g.wide / 2.0, g.middle + g.wide / 2.0];
            let other =
                crossed.and_then(|all| widest(all, [s.at[i].min(far), s.at[i].max(far)], across));
            // Lines that go the same way may meet there as well.
            let beyond = s.ends[i]
                .filter(|w| other.is_none() && *w > NEAR)
                .and_then(|_| others?.get(usize::from(g.is_row)))
                .is_some_and(|all| widest(all, across, [far; 2]).is_some());
            let said = match other.is_some() || beyond {
                true => &look.junctions[i],
                false => &look.caps[i],
            };
            match said {
                Inset::By(size) => (size.of(wide), false),
                Inset::Joins if other.is_some() || beyond => {
                    (-(wide + other.unwrap_or(0.0)) / 2.0, true)
                }
                Inset::Joins => (0.0, false),
            }
        });
        let [a, b] = [s.at[0] + ends[0].0 * way, s.at[1] - ends[1].0 * way];
        let joins = g.joins && reaches && ends[0].1;
        reaches = ends[1].1;
        // One that nothing is left of does not turn around.
        if (b - a) * way <= 0.0 {
            reaches = false;
            continue;
        }
        match out.last_mut().filter(|_| joins) {
            Some(last) => last[1] = b,
            None => out.push([a, b]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(breaks: &str, seen: &str, cap: &str, junction: &str) -> Look {
        Look {
            styles: "solid".into(),
            widths: "4px".into(),
            colors: "red".into(),
            breaks: breaks.into(),
            seen: seen.into(),
            caps: [Inset::read(cap), Inset::read(cap)],
            junctions: [Inset::read(junction), Inset::read(junction)],
        }
    }
    fn part(from: f32, to: f32, ends: [Option<f32>; 2]) -> Part {
        Part {
            from,
            to,
            ends,
            beside: [true; 2],
            is_between: true,
            ..Part::default()
        }
    }
    /// Two rows and two columns of 40 with gaps of 20.
    fn cross() -> Vec<Gap> {
        let parts = vec![
            part(0.0, 40.0, [None, Some(20.0)]),
            part(60.0, 100.0, [Some(20.0), None]),
        ];
        [false, true]
            .map(|is_row| Gap {
                is_row,
                axis: usize::from(is_row),
                nth: 0,
                of: 1,
                middle: 50.0,
                wide: 20.0,
                parts: parts.clone(),
                joins: false,
            })
            .to_vec()
    }
    fn drawn(gaps: &[Gap], looks: &[Look; 2]) -> Vec<Vec<[f32; 2]>> {
        let lines = lines(gaps, looks, Color([0, 0, 0, 255]));
        let own: Vec<_> = gaps
            .iter()
            .map(|g| stretches(g, &looks[usize::from(g.is_row)]))
            .collect();
        let others = [false, true].map(|r| others(gaps, &lines, &own, r));
        gaps.iter()
            .zip(&own)
            .map(|(g, own)| spans(g, own, &looks[usize::from(g.is_row)], Some(&others)))
            .collect()
    }

    #[test]
    fn a_line_goes_through_where_another_gap_crosses_it_unless_it_is_to_stop() {
        let looks = [
            look("normal", "all", "0px", "0px"),
            look("intersection", "all", "0px", "0px"),
        ];
        let all = drawn(&cross(), &looks);
        assert_eq!(all[0], [[0.0, 100.0]]);
        assert_eq!(all[1], [[0.0, 40.0], [60.0, 100.0]]);
    }
    #[test]
    fn a_line_that_joins_goes_to_the_far_side_of_the_one_that_crosses_it() {
        let looks = [
            look("normal", "all", "0px", "0px"),
            look("intersection", "all", "5px", "overlap-join"),
        ];
        let all = drawn(&cross(), &looks);
        assert_eq!(all[1], [[5.0, 52.0], [48.0, 95.0]]);
    }
    #[test]
    fn a_line_that_meets_no_other_ends_as_it_does_at_the_edge() {
        let mut gaps = cross();
        gaps.remove(0);
        gaps[0].parts[1].is_between = false;
        let looks = [
            look("normal", "all", "0px", "0px"),
            look("intersection", "between", "5px", "overlap-join"),
        ];
        assert_eq!(drawn(&gaps, &looks)[0], [[5.0, 35.0]]);
    }
    #[test]
    fn a_line_goes_on_behind_what_it_is_not_seen_behind() {
        let mut gaps = cross();
        gaps.truncate(1);
        gaps[0].parts[0].is_covered = true;
        gaps[0].parts[0].beside = [false; 2];
        let looks = [
            look("none", "around", "0px", "0px"),
            look("normal", "all", "0px", "0px"),
        ];
        assert_eq!(drawn(&gaps, &looks)[0], [[40.0, 100.0]]);
    }
}
