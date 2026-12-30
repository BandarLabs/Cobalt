//! What of the styles the layout has to hear of: which properties move boxes.

use super::decl::{Block, Name};
use super::props;
use kobo_dom::select::PseudoElement;

/// Those that have a say in where boxes are. A logical name counts with the
/// physical ones it stands for.
const MOVING: &[&str] = &[
    "animation-direction",
    "animation-fill-mode",
    "animation-name",
    "animation-play-state",
    "alignment-baseline",
    "align-content",
    "align-items",
    "align-self",
    "anchor-name",
    "anchor-scope",
    "appearance",
    "aspect-ratio",
    "backdrop-filter",
    "backface-visibility",
    "baseline-shift",
    "baseline-source",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "box-decoration-break",
    "border-left-style",
    "border-left-width",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-top-style",
    "border-top-width",
    "bottom",
    "box-sizing",
    "break-after",
    "break-before",
    "break-inside",
    "caption-side",
    "clear",
    "column-count",
    "column-height",
    "column-wrap",
    "column-fill",
    "column-gap",
    "column-rule-style",
    "column-span",
    "column-width",
    "contain",
    "contain-intrinsic-height",
    "contain-intrinsic-width",
    "container-name",
    "container-type",
    "content",
    "content-visibility",
    "counter-increment",
    "counter-reset",
    "counter-set",
    "corner-bottom-left-shape",
    "corner-bottom-right-shape",
    "corner-top-left-shape",
    "corner-top-right-shape",
    "overflow-anchor",
    "overflow-clip-margin",
    "scroll-initial-target",
    "direction",
    "display",
    "field-sizing",
    "filter",
    "fit-tolerance",
    "frame-sizing",
    "flex-basis",
    "flex-direction",
    "flex-grow",
    "flex-line-count",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font-family",
    "font-feature-settings",
    "font-kerning",
    "font-optical-sizing",
    "font-size",
    "font-size-adjust",
    "font-stretch",
    "font-style",
    "font-synthesis-style",
    "font-synthesis-weight",
    "font-variant-alternates",
    "font-variant-caps",
    "font-variant-east-asian",
    "font-variant-emoji",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variant-position",
    "font-variation-settings",
    "font-weight",
    "grid-auto-columns",
    "grid-auto-flow",
    "grid-auto-rows",
    "grid-column-end",
    "grid-column-start",
    "grid-lanes-direction",
    "grid-lanes-pack",
    "grid-row-end",
    "grid-row-start",
    "grid-template-areas",
    "grid-template-columns",
    "grid-template-rows",
    "height",
    "initial-letter",
    "isolation",
    "justify-content",
    "justify-items",
    "justify-self",
    "left",
    "letter-spacing",
    "line-break",
    "line-height",
    "list-style-image",
    "list-style-position",
    "list-style-type",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "math-depth",
    "math-shift",
    "math-style",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "mix-blend-mode",
    "object-view-box",
    "offset-anchor",
    "offset-distance",
    "offset-path",
    "offset-position",
    "offset-rotate",
    "opacity",
    "order",
    "overflow-wrap",
    "overflow-x",
    "overflow-y",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "perspective",
    "perspective-origin",
    "pointer-events",
    "position",
    "position-anchor",
    "position-area",
    "position-try-fallbacks",
    "position-try-order",
    "position-visibility",
    "quotes",
    "reading-flow",
    "right",
    "rotate",
    "row-gap",
    "row-rule-style",
    "ruby-align",
    "ruby-overhang",
    "ruby-position",
    "scale",
    "margin-trim",
    "table-layout",
    "hyphenate-character",
    "hyphenate-limit-chars",
    "hyphens",
    "max-lines",
    "block-ellipsis",
    "continue",
    "orphans",
    "shape-image-threshold",
    "shape-margin",
    "scroll-marker-group",
    "scroll-target-group",
    "scroll-snap-align",
    "scroll-snap-stop",
    "scroll-snap-type",
    "shape-outside",
    "tab-size",
    "text-align",
    "text-align-last",
    "text-autospace",
    "text-box-edge",
    "text-box-trim",
    "text-combine-upright",
    "text-emphasis-position",
    "text-emphasis-style",
    "text-indent",
    "text-justify",
    "text-orientation",
    "text-spacing-trim",
    "text-transform",
    "text-wrap-mode",
    "text-wrap-style",
    "unicode-bidi",
    "-webkit-text-security",
    "top",
    "transform",
    "transform-box",
    "transform-origin",
    "transform-style",
    "translate",
    "view-transition-name",
    "visibility",
    "widows",
    "white-space-collapse",
    "width",
    "will-change",
    "word-break",
    "word-spacing",
    "writing-mode",
    "zoom",
    "z-index",
    "-webkit-box-direction",
    "-webkit-box-orient",
    "-webkit-box-pack",
    "-webkit-box-align",
    "-webkit-box-flex",
];

/// What [`made_by`] says of the buttons and marks that scroll something.
pub const STEERS: u8 = 64;

/// Whether a longhand is one of them.
pub fn moves(long: u16) -> bool {
    thread_local! {
        static ALL: Vec<bool> = {
            let mut all = vec![false; props::count() as usize];
            for n in MOVING {
                if let Some(props::Prop::Long(i)) = props::find(n) {
                    all[i as usize] = true;
                }
            }
            for i in 0..props::count() {
                // In one of the ways lines may go, it is a side that counts.
                let side = props::physical(i, false, false, false);
                all[i as usize] |= all[side as usize];
            }
            all
        };
    }
    ALL.with(|a| a[long as usize])
}
thread_local! {
    static OUTSIDE: u16 = props::id("shape-outside");
    static ROUND: [u16; 4] = [
        "border-top-left-radius",
        "border-top-right-radius",
        "border-bottom-right-radius",
        "border-bottom-left-radius",
    ]
    .map(props::id);
}
/// The longhand by which lines go along the shape of a float.
pub fn outside() -> u16 {
    OUTSIDE.with(|p| *p)
}
/// Whether a longhand rounds a corner. That moves nothing but the lines beside
/// a float that has [`outside`], and elsewhere pages change it often.
pub fn rounds(long: u16) -> bool {
    let side = props::physical(long, false, false, false);
    ROUND.with(|all| all.contains(&side))
}
/// Whether something in a block may move a box. A custom property may be put
/// into any other.
pub fn is_moving(b: &Block) -> bool {
    b.list.iter().any(|d| match &d.name {
        Name::Long(p) => moves(*p),
        Name::Custom(_) => true,
    })
}

/// The bit of `::first-letter` in what [`made_by`] says.
pub const LETTER: u8 = 4;
/// The bit of the slot inside a details element.
pub const DETAILS: u8 = 128;
/// `::before` is 1 and `::after` 2; those made of parts of a box have the bits
/// after these, then come those that scroll something, and any other one has
/// none.
pub fn made_by(p: Option<&std::rc::Rc<PseudoElement>>) -> u8 {
    match p {
        Some(p) if p.steers() => STEERS,
        Some(p) if p.arg.is_none() => match &*p.name {
            "before" => 1,
            "after" => 2,
            "first-letter" => LETTER,
            "marker" => 8,
            "checkmark" => 16,
            "picker-icon" => 32,
            "details-content" => DETAILS,
            _ => 0,
        },
        _ => 0,
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_made_box_is_told_apart_from_the_others() {
        let names = [
            "before",
            "after",
            "first-letter",
            "marker",
            "checkmark",
            "picker-icon",
            "scroll-marker",
            "details-content",
        ];
        let mut seen = 0;
        for name in names {
            let one = made_by(Some(&std::rc::Rc::new(PseudoElement {
                name: name.into(),
                arg: None,
            })));
            assert!(one != 0 && seen & one == 0, "{name}");
            seen |= one;
        }
    }
    #[test]
    fn the_names_that_move_boxes_are_known() {
        for n in MOVING {
            assert!(matches!(props::find(n), Some(props::Prop::Long(_))), "{n}");
        }
        assert!(moves(props::id("margin-inline-start")));
        for name in ["break-before", "break-after", "break-inside"] {
            assert!(moves(props::id(name)), "{name}");
        }
        assert!(!moves(props::id("color")));
        for name in ["border-top-left-radius", "border-end-end-radius"] {
            let p = props::id(name);
            assert!(rounds(p) && !moves(p), "{name}");
        }
        assert!(!rounds(props::id("border-top-width")));
    }
}
