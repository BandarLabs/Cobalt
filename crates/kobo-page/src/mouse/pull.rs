//! Making a box larger or smaller by its corner, where its style lets a reader
//! do so with `resize`.

use super::At;
use crate::css::decl::Name;
use crate::css::{cascade, props, style};
use crate::focus::flat_ancestors;
use crate::geometry::ask;
use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::{Res, Vm};

/// How far from its corner a box is taken hold of, and how small it can be
/// made, for the corner still to be there.
const CORNER: f64 = 16.0;
/// Boxes around what was pressed that are asked for their corners.
const AROUND: usize = 64;

pub(super) struct Pull {
    pub(super) of: NodeId,
    from: At,
    /// Its width and height before, as its style would say them. `None` for
    /// one that stays.
    size: [Option<f64>; 2],
    /// Its corner is at the left.
    leftward: bool,
    pub(super) has_moved: bool,
}

/// The box whose corner is at a place, when `n` was pressed there.
pub(super) fn grab(vm: &mut Vm, n: NodeId, at: At) -> Option<Pull> {
    let is_named = cascade::was_named(&[props::id("resize")]);
    let p = page(vm);
    let all: Vec<NodeId> = flat_ancestors(p, n)
        .take(AROUND)
        .filter(|a| p.dom.is_element(*a))
        .filter(|a| is_named || p.dom.is_html(*a, &"textarea".into()))
        .collect();
    all.into_iter().find_map(|n| hold(vm, n, at))
}
fn hold(vm: &mut Vm, n: NodeId, at: At) -> Option<Pull> {
    let is_text = page(vm).dom.is_html(n, &"textarea".into());
    let k = (n, 0);
    let is_said = cascade::names(vm, k).has(props::id("resize"));
    let said = match is_text && !is_said {
        true => "both".into(),
        false => cascade::named(vm, k, "resize"),
    };
    if &*said == "none" {
        return None;
    }
    // One that shows all that is in it has no corner of its own.
    let overflow = cascade::named(vm, k, "overflow-x");
    if !is_text && matches!(&*overflow, "visible" | "clip") {
        return None;
    }
    let is_level = &*cascade::named(vm, k, "writing-mode") == "horizontal-tb";
    let leftward = is_level && &*cascade::named(vm, k, "direction") == "rtl";
    let ways = match &*said {
        "both" => [true, true],
        "horizontal" => [true, false],
        "vertical" => [false, true],
        "inline" => [is_level, !is_level],
        _ => [!is_level, is_level],
    };
    let r = ask(vm, |b, p| b.border(p, n))??;
    let across = match leftward {
        true => at.0 - r.x,
        false => r.x + r.width - at.0,
    };
    let down = r.y + r.height - at.1;
    let is_near = |far: f64| (0.0..=CORNER).contains(&far);
    if !is_near(across) || !is_near(down) {
        return None;
    }
    let is_whole = &*cascade::named(vm, k, "box-sizing") == "border-box";
    let mut one = |way: usize, whole: f64, sides: [&str; 2]| {
        if !ways[way] {
            return None;
        }
        let edges: f64 = match is_whole {
            true => 0.0,
            false => sides.into_iter().map(|s| edge(vm, n, s)).sum(),
        };
        Some((whole - edges).max(0.0))
    };
    let size = [
        one(0, r.width, ["left", "right"]),
        one(1, r.height, ["top", "bottom"]),
    ];
    Some(Pull {
        of: n,
        from: at,
        size,
        leftward,
        has_moved: false,
    })
}
/// How wide the border and the padding are at a side.
fn edge(vm: &mut Vm, n: NodeId, side: &str) -> f64 {
    let border = cascade::named(vm, (n, 0), &format!("border-{side}-width"));
    let border = border.trim_end_matches("px").parse().unwrap_or(0.0);
    let name = format!("padding-{side}");
    let padding = ask(vm, |b, p| b.edge(p, n, &name)).flatten();
    border + padding.unwrap_or(0.0)
}
impl Pull {
    /// The box follows the mouse. What it comes to is written into its own
    /// style, where a page finds it.
    pub(super) fn to(&mut self, vm: &mut Vm, at: At) -> Res<()> {
        if !page(vm).dom.node(self.of).connected {
            return Ok(());
        }
        self.has_moved |= at != self.from;
        let across = match self.leftward {
            true => self.from.0 - at.0,
            false => at.0 - self.from.0,
        };
        let more = [across, at.1 - self.from.1];
        let mut all = Vec::new();
        for (i, name) in ["width", "height"].into_iter().enumerate() {
            if let Some(size) = self.size[i] {
                let size = (size + more[i]).max(CORNER.min(size)).round();
                let size = format!("{}px", crate::number::to_text(size));
                all.push((Name::Long(props::id(name)), size.into()));
            }
        }
        style::say(vm, self.of, &all)
    }
}
