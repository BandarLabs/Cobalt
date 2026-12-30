//! Where a box that cuts off what is in it does so, when a page has it do that
//! further out or further in than at its padding.

use super::{Boxes, Doc};
use kobo_flow::style::Overflow;
use kobo_flow::Id;

/// The part of a box that such a distance is measured from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    Border,
    #[default]
    Padding,
    Content,
}
/// What `overflow-clip-margin` says. A box may cut off further in than it goes
/// itself.
pub fn margin(text: &str) -> (Edge, f32) {
    let (mut from, mut by) = (Edge::default(), 0.0);
    for part in text.split_ascii_whitespace() {
        match part {
            "content-box" => from = Edge::Content,
            "border-box" => from = Edge::Border,
            "padding-box" => from = Edge::Padding,
            _ => by = crate::css::compute::pixels(part).unwrap_or(0.0) as f32,
        }
    }
    (from, by)
}
/// How much larger the round corner of a shape gets with the shape. A small one
/// gets less than others, so that it does not look much rounder than it was.
/// `covers` says how much of the side the corner takes.
pub fn corner(radius: f32, by: f32, covers: f32) -> f32 {
    if radius <= 0.0 || by <= 0.0 || radius >= by {
        return (radius + by).max(0.0);
    }
    let left = 1.0 - radius / by;
    let covers = covers.clamp(0.0, 1.0);
    radius + by * (1.0 - left.powi(3) * (1.0 - covers.powi(3)))
}
impl Boxes {
    /// Left, top, width and height of what a box shows of what is in it, from
    /// the corner of its border box.
    pub(super) fn shows(&self, d: &Doc, id: Id) -> [f64; 4] {
        let (mut out, [w, h]) = Boxes::inner(d, id);
        let own = d.flow.look(id).overflow;
        if !own.contains(&Overflow::Clip) {
            return out;
        }
        let Some((from, by)) = d.owner(id).and_then(|n| self.dress(n)?.clip_margin) else {
            return out;
        };
        let [t, r, b, l] = d.flow.place(id).padding.map(f64::from);
        let all = match from {
            Edge::Border => [0.0, 0.0, w, h],
            Edge::Padding => out,
            Edge::Content => [out[0] + l, out[1] + t, out[2] - l - r, out[3] - t - b],
        };
        let by = f64::from(by);
        for i in (0..2).filter(|i| own[*i] == Overflow::Clip) {
            out[i] = all[i] - by;
            out[i + 2] = (all[i + 2] + 2.0 * by).max(0.0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_distance_may_be_measured_from_any_part_and_go_inwards() {
        assert_eq!(margin("0px"), (Edge::Padding, 0.0));
        assert_eq!(margin("content-box 4px"), (Edge::Content, 4.0));
        assert_eq!(margin("border-box -3px"), (Edge::Border, -3.0));
    }
    #[test]
    fn a_small_corner_grows_less_than_a_large_one() {
        assert_eq!(corner(0.0, 20.0, 0.0), 20.0);
        assert!((corner(10.0, 20.0, 0.2) - 27.52).abs() < 0.01);
        assert_eq!(corner(30.0, 20.0, 0.6), 50.0);
        assert_eq!(corner(5.0, -8.0, 0.1), 0.0);
    }
}
