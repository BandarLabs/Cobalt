//! `will-change`: a page says beforehand which properties of a box it is going
//! to change. What any value of such a property would do to the boxes around it
//! is done at once, so that nothing jumps when the change comes.

/// What a box already does for the sake of the properties that are named.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Will {
    /// What is in it is painted together, as with an `opacity`.
    pub apart: bool,
    /// Boxes placed by hand are measured from it, but not those that are
    /// `fixed`.
    pub holds: bool,
    /// Those that are `fixed` too.
    pub holds_fixed: bool,
    /// The same, but only for a box that can be turned or contained. A piece of
    /// text in a line is none.
    pub turns: bool,
    /// It has a place among others above and below it, where a `z-index` counts.
    pub level: bool,
}
impl Will {
    pub fn of(text: &str) -> Will {
        let mut w = Will::default();
        for name in text.split(',') {
            let name = name.trim();
            match name.strip_prefix("-webkit-").unwrap_or(name) {
                "opacity"
                | "mix-blend-mode"
                | "isolation"
                | "clip-path"
                | "view-transition-name" => {
                    w.apart = true;
                }
                "filter" | "backdrop-filter" => (w.apart, w.holds_fixed) = (true, true),
                "transform" | "translate" | "rotate" | "scale" | "perspective"
                | "transform-style" | "offset-path" | "offset" | "contain" => w.turns = true,
                // It may become one that is `fixed`, and that is painted apart.
                "position" => (w.apart, w.holds) = (true, true),
                "z-index" => w.level = true,
                x => w.apart |= x == "mask" || x == "mask-image" || x == "mask-border",
            }
        }
        w.holds |= w.holds_fixed;
        w
    }
}

#[cfg(test)]
mod tests {
    use super::Will;

    #[test]
    fn a_box_already_does_what_a_named_property_could_make_it_do() {
        assert_eq!(Will::of("auto"), Will::default());
        assert_eq!(Will::of("height, scroll-position"), Will::default());
        assert!(Will::of("left, opacity").apart);
        assert!(!Will::of("opacity").holds);
        let f = Will::of("backdrop-filter");
        assert!(f.apart && f.holds && f.holds_fixed);
        assert!(Will::of("-webkit-perspective").turns);
        let p = Will::of("position");
        assert!(p.holds && !p.holds_fixed);
        assert!(Will::of("z-index").level);
    }
}
