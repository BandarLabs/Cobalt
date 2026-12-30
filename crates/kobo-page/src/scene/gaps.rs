//! The lines in the gaps of a grid or a flexible box.

use super::read::{self, Size};
use super::skin;
use super::Painter;
use crate::css::cascade;
use crate::css::decl::for_gaps;
use kobo_flow::gaps::{Gap, Part};
use kobo_flow::Id;
use kobo_paint::scene::{LineStyle, Rect};

/// How the lines between columns, or those between rows, are said to be.
struct Look {
    styles: String,
    widths: String,
    colors: String,
    breaks: String,
    seen: String,
    /// How much shorter they are at their beginning and their end: where the
    /// box ends, and where another gap crosses them.
    caps: [String; 2],
    junctions: [String; 2],
}

/// A stretch of a line, and how wide the gaps are that it begins and ends at,
/// if it does.
struct Stretch {
    at: [f32; 2],
    ends: [Option<f32>; 2],
}

impl Painter<'_, '_> {
    pub(super) fn between_items(&mut self, id: Id) {
        let gaps = self.d.gaps(id).to_vec();
        if gaps.is_empty() {
            return;
        }
        let Some(k) = self.d.key(self.vm, id) else {
            return;
        };
        let mut say = |name: &str| cascade::named(self.vm, k, name).to_string();
        let is_over = say("rule-overlap") == "column-over-row";
        let looks = ["column", "row"].map(|way| {
            let mut own = |name: &str| say(&format!("{way}-rule-{name}"));
            Look {
                styles: own("style"),
                widths: own("width"),
                colors: own("color"),
                breaks: own("break"),
                seen: own("visibility-items"),
                caps: ["start", "end"].map(|e| own(&format!("inset-cap-{e}"))),
                junctions: ["start", "end"].map(|e| own(&format!("inset-junction-{e}"))),
            }
        });
        let letters = self.skin(id).color;
        let from = self.at(id);
        for is_row in [is_over, !is_over] {
            let look = &looks[usize::from(is_row)];
            // Where a line is to meet the one that crosses it, it has to know
            // how wide that is.
            let other = &looks[usize::from(!is_row)];
            let is_drawn = for_gaps(&other.styles, 1)
                .first()
                .is_some_and(|s| skin::line_style(s) != LineStyle::None);
            let other = for_gaps(&other.widths, 1)
                .first()
                .filter(|_| is_drawn)
                .map_or(0.0, |w| read::px(w));
            // Most of these are as long as the one before.
            let mut lists: Option<(usize, [Vec<&str>; 3])> = None;
            for g in gaps.iter().filter(|g| g.is_row == is_row) {
                let lists = match &mut lists {
                    Some((of, all)) if *of == g.of => &*all,
                    slot => {
                        let all = [&look.styles, &look.widths, &look.colors];
                        &slot.insert((g.of, all.map(|t| for_gaps(t, g.of)))).1
                    }
                };
                let at = |i: usize| lists[i].get(g.nth).copied().unwrap_or_default();
                let (style, width) = (skin::line_style(at(0)), read::px(at(1)));
                if style == LineStyle::None || width <= 0.0 {
                    continue;
                }
                let color = read::color(at(2)).unwrap_or(letters);
                for s in stretches(g, look) {
                    let [a, b] = shortened(&s, look, other);
                    let mut r = Rect {
                        at: from,
                        size: [width; 2],
                    };
                    r.at[g.axis] += g.middle - width / 2.0;
                    r.at[1 - g.axis] += a.min(b);
                    r.size[1 - g.axis] = (b - a).abs();
                    if r.size[1 - g.axis] > 0.0 {
                        self.gap_line_in(id, r, g.axis, style, color);
                    }
                }
            }
        }
    }
}
/// What there is of the line in a gap: it stops behind what stands on the gap,
/// and may do so wherever another gap crosses it.
fn stretches(g: &Gap, look: &Look) -> Vec<Stretch> {
    let is_there = |p: &Part| {
        let is_seen = match &*look.seen {
            "around" => p.beside != [false; 2],
            "between" => p.beside == [true; 2],
            _ => true,
        };
        is_seen && (!p.is_covered || look.breaks == "none")
    };
    let mut all: Vec<Stretch> = Vec::new();
    // Whether the last one goes on.
    let mut goes_on = false;
    for (i, p) in g.parts.iter().enumerate() {
        if !is_there(p) {
            goes_on = false;
            continue;
        }
        let next = g.parts.get(i + 1);
        let end = next.map_or(g.ends[1], |n| Some((n.from - p.to).abs()));
        match all.last_mut().filter(|_| goes_on) {
            Some(s) => (s.at[1], s.ends[1]) = (p.to, end),
            None => {
                let before = i.checked_sub(1).and_then(|i| g.parts.get(i));
                let begin = before.map_or(g.ends[0], |b| Some((p.from - b.to).abs()));
                all.push(Stretch {
                    at: [p.from, p.to],
                    ends: [begin, end],
                });
            }
        }
        goes_on = look.breaks != "intersection";
    }
    all
}
/// Where a stretch begins and ends once as much is left out of it as is said.
fn shortened(s: &Stretch, look: &Look, other: f32) -> [f32; 2] {
    let way = if s.at[1] < s.at[0] { -1.0 } else { 1.0 };
    let by = |i: usize| -> f32 {
        let (said, wide) = match s.ends[i] {
            Some(wide) => (&look.junctions[i], wide),
            None => (&look.caps[i], 0.0),
        };
        match (&**said, s.ends[i]) {
            ("overlap-join", Some(_)) => -(wide + other) / 2.0,
            ("overlap-join", None) => 0.0,
            (t, _) => read::size(t).map_or(0.0, |s: Size| s.of(wide)),
        }
    };
    let [a, b] = [s.at[0] + by(0) * way, s.at[1] - by(1) * way];
    // One that nothing is left of does not turn around.
    match (b - a) * way > 0.0 {
        true => [a, b],
        false => [a, a],
    }
}
