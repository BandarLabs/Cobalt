//! The properties: what each takes, what it starts as, and which are only a
//! short way of saying several others.

use super::grammar::is_wide;
use kobo_js::shape::QuickMap;
use std::sync::{LazyLock, OnceLock};

/// A property that stands for itself.
pub struct Long {
    pub name: &'static str,
    /// `i` when children take it over, `c` when it may hold colors.
    flags: &'static str,
    pub initial: &'static str,
    pub grammar: &'static str,
}
impl Long {
    pub fn inherited(&self) -> bool {
        self.flags.contains('i')
    }
    pub fn colored(&self) -> bool {
        self.flags.contains('c')
    }
}

macro_rules! longs {
    ($($name:literal $flags:literal $initial:literal $grammar:literal;)*) => {
        &[$(Long { name: $name, flags: $flags, initial: $initial, grammar: $grammar },)*]
    };
}

const LONG: &[Long] = longs! {
    "accent-color" "ic" "auto" "auto | <color>";
    "align-content" "" "normal" "normal | <baseline> | [ [ safe | unsafe ]? <content-position> ] | space-between | space-around | space-evenly | stretch";
    "align-items" "" "normal" "stretch | <baseline> | [ [ safe | unsafe ]? [ normal | <self-place> ] ]";
    "align-self" "" "auto" "auto | stretch | <baseline> | [ [ safe | unsafe ]? [ normal | <self-position> ] ]";
    "alignment-baseline" "" "baseline" "baseline | text-bottom | alphabetic | ideographic | middle | central | mathematical | hanging | text-top | -webkit-baseline-middle";
    "anchor-name" "" "none" "none | <dashed>#";
    "anchor-scope" "" "none" "none | all | <dashed>#";
    "animation-composition" "" "replace" "[ replace | add | accumulate ]#";
    "animation-delay" "" "0s" "<time>#";
    "animation-direction" "" "normal" "[ normal | reverse | alternate | alternate-reverse ]#";
    "animation-duration" "" "auto" "[ auto | <time+> ]#";
    "animation-fill-mode" "" "none" "[ none | forwards | backwards | both ]#";
    "animation-iteration-count" "" "1" "[ infinite | <number+> ]#";
    "animation-name" "" "none" "[ none | <frames-name> ]#";
    "animation-play-state" "" "running" "[ running | paused ]#";
    "animation-range-end" "" "normal" "<range>#";
    "animation-range-start" "" "normal" "<range>#";
    "animation-timeline" "" "auto" "<timeline>#";
    "animation-timing-function" "" "ease" "<easing>#";
    "appearance" "" "none" "none | auto | base | base-select | searchfield | textarea | checkbox | radio | menulist | listbox | meter | progress-bar | button | textfield | menulist-button | push-button | square-button | slider-horizontal";
    "aspect-ratio" "" "auto" "auto || <ratio>";
    "backdrop-filter" "c" "none" "none | <filter>+";
    "backface-visibility" "" "visible" "visible | hidden";
    "background-attachment" "" "scroll" "[ scroll | fixed | local ]#";
    "background-blend-mode" "" "normal" "<blend>#";
    "background-clip" "" "border-box" "[ <box> | [ border-area || text ] ]#";
    "background-color" "c" "transparent" "<color>";
    "background-image" "c" "none" "[ none | <image> ]#";
    "background-origin" "" "padding-box" "<box>#";
    "background-position-x" "" "0%" "[ center | [ left | right | x-start | x-end ] <lp>? | <lp> ]#";
    "background-position-y" "" "0%" "[ center | [ top | bottom | y-start | y-end ] <lp>? | <lp> ]#";
    "background-repeat" "" "repeat" "[ repeat-x | repeat-y | [ repeat | space | round | no-repeat ]{1,2} ]#";
    "background-size" "" "auto" "[ cover | contain | [ <lp+> | auto ]{1,2} ]#";
    "baseline-shift" "" "0px" "<lp> | sub | super | top | center | bottom";
    "baseline-source" "" "auto" "auto | first | last";
    "block-ellipsis" "" "no-ellipsis" "no-ellipsis | ellipsis | <string>";
    "block-size" "" "auto" "<size>";
    "border-block-end-color" "c" "currentcolor" "<color>";
    "border-block-end-style" "" "none" "<line-style>";
    "border-block-end-width" "" "medium" "<line-width>";
    "border-block-start-color" "c" "currentcolor" "<color>";
    "border-block-start-style" "" "none" "<line-style>";
    "border-block-start-width" "" "medium" "<line-width>";
    "border-bottom-color" "c" "currentcolor" "<color>";
    "border-bottom-left-radius" "" "0px" "<lp+>{1,2}";
    "border-bottom-right-radius" "" "0px" "<lp+>{1,2}";
    "border-bottom-style" "" "none" "<line-style>";
    "border-bottom-width" "" "medium" "<line-width>";
    "border-collapse" "i" "separate" "separate | collapse";
    "border-end-end-radius" "" "0px" "<lp+>{1,2}";
    "border-end-start-radius" "" "0px" "<lp+>{1,2}";
    "border-image-outset" "" "0" "<ln+>{1,4}";
    "border-image-repeat" "" "stretch" "[ stretch | repeat | round | space ]{1,2}";
    "border-image-slice" "" "100%" "<np+>{1,4} && fill?";
    "border-image-source" "c" "none" "none | <image>";
    "border-image-width" "" "1" "[ <lnp+> | auto ]{1,4}";
    "border-inline-end-color" "c" "currentcolor" "<color>";
    "border-inline-end-style" "" "none" "<line-style>";
    "border-inline-end-width" "" "medium" "<line-width>";
    "border-inline-start-color" "c" "currentcolor" "<color>";
    "border-inline-start-style" "" "none" "<line-style>";
    "border-inline-start-width" "" "medium" "<line-width>";
    "border-left-color" "c" "currentcolor" "<color>";
    "border-left-style" "" "none" "<line-style>";
    "border-left-width" "" "medium" "<line-width>";
    "border-right-color" "c" "currentcolor" "<color>";
    "border-right-style" "" "none" "<line-style>";
    "border-right-width" "" "medium" "<line-width>";
    "border-spacing" "i" "0px" "<length+>{1,2}";
    "border-start-end-radius" "" "0px" "<lp+>{1,2}";
    "border-start-start-radius" "" "0px" "<lp+>{1,2}";
    "border-top-color" "c" "currentcolor" "<color>";
    "border-top-left-radius" "" "0px" "<lp+>{1,2}";
    "border-top-right-radius" "" "0px" "<lp+>{1,2}";
    "border-top-style" "" "none" "<line-style>";
    "border-top-width" "" "medium" "<line-width>";
    "bottom" "" "auto" "<inset>";
    "box-decoration-break" "" "slice" "slice | clone";
    "box-shadow" "c" "none" "none | <box-shadow>#";
    "box-sizing" "" "content-box" "content-box | border-box";
    "break-after" "" "auto" "auto | avoid | always | all | avoid-page | page | left | right | recto | verso | avoid-column | column | avoid-region | region";
    "break-before" "" "auto" "auto | avoid | always | all | avoid-page | page | left | right | recto | verso | avoid-column | column | avoid-region | region";
    "break-inside" "" "auto" "auto | avoid | avoid-page | avoid-column | avoid-region";
    "caption-side" "i" "top" "top | bottom";
    "caret-color" "ic" "auto" "auto | <color>";
    "clear" "" "none" "none | left | right | both | inline-start | inline-end";
    "clip" "" "auto" "auto | rect( [ <length> | auto ] , [ <length> | auto ] , [ <length> | auto ] , [ <length> | auto ] ) | rect( [ <length> | auto ] [ <length> | auto ] [ <length> | auto ] [ <length> | auto ] )";
    "clip-path" "" "none" "none | <url> | [ <shape> || [ <geometry-box> | half-border-box ] ]";
    "clip-rule" "i" "nonzero" "nonzero | evenodd";
    "color" "ic" "canvastext" "<color>";
    "color-interpolation" "i" "srgb" "auto | srgb | linearrgb";
    "color-interpolation-filters" "i" "linearrgb" "auto | srgb | linearrgb";
    "color-scheme" "i" "normal" "normal | [ <scheme>+ && only? ]";
    "column-count" "" "auto" "auto | <integer1>";
    "column-wrap" "" "auto" "auto | wrap | nowrap";
    "column-fill" "" "balance" "auto | balance | balance-all";
    "column-gap" "" "normal" "normal | <lp+>";
    "column-height" "" "auto" "auto | <length+>";
    "column-rule-break" "" "normal" "none | normal | intersection";
    "column-rule-color" "c" "currentcolor" "<rule-colors>";
    "column-rule-inset-cap-end" "" "0px" "<lp> | overlap-join";
    "column-rule-inset-cap-start" "" "0px" "<lp> | overlap-join";
    "column-rule-inset-junction-end" "" "0px" "<lp> | overlap-join";
    "column-rule-inset-junction-start" "" "0px" "<lp> | overlap-join";
    "column-rule-style" "" "none" "<rule-styles>";
    "column-rule-visibility-items" "" "normal" "all | around | between | normal";
    "column-rule-width" "" "medium" "<rule-widths>";
    "column-span" "" "none" "none | all";
    "column-width" "" "auto" "auto | <length+>";
    "contain" "" "none" "none | strict | content | [ [ size | inline-size ] || layout || style || paint ]";
    "contain-intrinsic-block-size" "" "none" "auto? [ none | <length+> ]";
    "contain-intrinsic-height" "" "none" "auto? [ none | <length+> ]";
    "contain-intrinsic-inline-size" "" "none" "auto? [ none | <length+> ]";
    "contain-intrinsic-width" "" "none" "auto? [ none | <length+> ]";
    "container-name" "" "none" "none | <container-name>+";
    "container-type" "" "normal" "normal | [ [ size | inline-size ] || scroll-state || anchored ]";
    "continue" "" "normal" "normal | discard | collapse | -webkit-legacy";
    "content" "c" "normal" "normal | none | [ <content-item>+ [ / [ <string> | <counter> | attr( <any> ) ]+ ]? ]";
    "content-visibility" "" "visible" "visible | auto | hidden";
    "corner-bottom-left-shape" "" "round" "<corner-shape>";
    "corner-bottom-right-shape" "" "round" "<corner-shape>";
    "corner-end-end-shape" "" "round" "<corner-shape>";
    "corner-end-start-shape" "" "round" "<corner-shape>";
    "corner-start-end-shape" "" "round" "<corner-shape>";
    "corner-start-start-shape" "" "round" "<corner-shape>";
    "corner-top-left-shape" "" "round" "<corner-shape>";
    "corner-top-right-shape" "" "round" "<corner-shape>";
    "counter-increment" "" "none" "none | [ <name> <integer>? ]+";
    "counter-reset" "" "none" "none | [ [ <name> | reversed( <name> ) ] <integer>? ]+";
    "counter-set" "" "none" "none | [ <name> <integer>? ]+";
    "cursor" "i" "auto" "[ [ <cursor-image> ] [ <number> <number> ]? , ]* [ auto | default | none | context-menu | help | pointer | progress | wait | cell | crosshair | text | vertical-text | alias | copy | move | no-drop | not-allowed | grab | grabbing | e-resize | n-resize | ne-resize | nw-resize | s-resize | se-resize | sw-resize | w-resize | ew-resize | ns-resize | nesw-resize | nwse-resize | col-resize | row-resize | all-scroll | zoom-in | zoom-out | -webkit-grab | -webkit-grabbing | -webkit-zoom-in | -webkit-zoom-out ]";
    "cx" "" "0px" "<lp>";
    "cy" "" "0px" "<lp>";
    "d" "" "none" "none | path( <path-data> )";
    "direction" "i" "ltr" "ltr | rtl";
    "display" "" "inline" "none | contents | block | inline | flow-root | inline-block | list-item | table | inline-table | flex | inline-flex | grid | inline-grid | grid-lanes | inline-grid-lanes | ruby | block ruby | math | block math | inline math | table-row-group | table-header-group | table-footer-group | table-row | table-cell | table-column-group | table-column | table-caption | ruby-base | ruby-text | ruby-base-container | ruby-text-container | run-in | -webkit-box | -webkit-inline-box | <display>";
    "dominant-baseline" "i" "auto" "auto | text-bottom | alphabetic | ideographic | middle | central | mathematical | hanging | text-top";
    "empty-cells" "i" "show" "show | hide";
    "field-sizing" "" "fixed" "fixed | content";
    "frame-sizing" "" "auto" "auto | content-width | content-height | content-block-size | content-inline-size";
    "fill" "ic" "rgb(0, 0, 0)" "<paint>";
    "fill-opacity" "i" "1" "<opacity>";
    "fill-rule" "i" "nonzero" "nonzero | evenodd";
    "filter" "c" "none" "none | <filter>+";
    "fit-tolerance" "" "normal" "normal | infinite | <lp+>";
    "flex-basis" "" "auto" "content | <size> | <calc-size-basis>";
    "flex-direction" "" "row" "row | row-reverse | column | column-reverse";
    "flex-grow" "" "0" "<number+>";
    "flex-line-count" "" "1" "<integer1>";
    "flex-shrink" "" "1" "<number+>";
    "flex-wrap" "" "nowrap" "nowrap | [ wrap | wrap-reverse ] || balance";
    "float" "" "none" "none | left | right | inline-start | inline-end";
    "flood-color" "c" "rgb(0, 0, 0)" "<color>";
    "flood-opacity" "" "1" "<opacity>";
    "font-family" "i" "serif" "<family>#";
    "font-feature-settings" "i" "normal" "normal | [ <feature-tag> [ <integer+> | on | off ]? ]#";
    "font-kerning" "i" "auto" "auto | normal | none";
    "font-language-override" "i" "normal" "normal | <language-tag>";
    "font-optical-sizing" "i" "auto" "auto | none";
    "font-palette" "i" "normal" "normal | light | dark | <dashed> | <palette-mix>";
    "font-size" "i" "medium" "<generic-size> | math | <lp+>";
    "font-size-adjust" "i" "none" "none | [ [ ex-height | cap-height | ch-width | ic-width | ic-height ]? [ from-font | <number+> ] ]";
    "font-stretch" "i" "normal" "normal | ultra-condensed | extra-condensed | condensed | semi-condensed | semi-expanded | expanded | extra-expanded | ultra-expanded | <percent+>";
    "font-style" "i" "normal" "normal | italic | oblique <slant>?";
    "font-synthesis-position" "i" "auto" "auto | none";
    "font-synthesis-small-caps" "i" "auto" "auto | none";
    "font-synthesis-style" "i" "auto" "auto | none | oblique-only";
    "font-synthesis-weight" "i" "auto" "auto | none";
    "font-variant-alternates" "i" "normal" "normal | [ stylistic( <ident> ) || historical-forms || styleset( <ident># ) || character-variant( <ident># ) || swash( <ident> ) || ornaments( <ident> ) || annotation( <ident> ) ]";
    "font-variant-caps" "i" "normal" "normal | small-caps | all-small-caps | petite-caps | all-petite-caps | unicase | titling-caps";
    "font-variant-east-asian" "i" "normal" "normal | [ [ jis78 | jis83 | jis90 | jis04 | simplified | traditional ] || [ full-width | proportional-width ] || ruby ]";
    "font-variant-emoji" "i" "normal" "normal | text | emoji | unicode";
    "font-variant-ligatures" "i" "normal" "normal | none | [ [ common-ligatures | no-common-ligatures ] || [ discretionary-ligatures | no-discretionary-ligatures ] || [ historical-ligatures | no-historical-ligatures ] || [ contextual | no-contextual ] ]";
    "font-variant-numeric" "i" "normal" "normal | [ [ lining-nums | oldstyle-nums ] || [ proportional-nums | tabular-nums ] || [ diagonal-fractions | stacked-fractions ] || ordinal || slashed-zero ]";
    "font-variant-position" "i" "normal" "normal | sub | super";
    "font-variation-settings" "i" "normal" "normal | [ <feature-tag> <number> ]#";
    "font-weight" "i" "normal" "normal | bold | bolder | lighter | <weight>";
    "forced-color-adjust" "i" "auto" "auto | none | preserve-parent-color";
    "grid-auto-columns" "" "auto" "<track-size>+";
    "grid-auto-flow" "" "row" "[ row | column ] || dense";
    "grid-auto-rows" "" "auto" "<track-size>+";
    "grid-column-end" "" "auto" "<grid-line>";
    "grid-column-start" "" "auto" "<grid-line>";
    "grid-lanes-direction" "" "normal" "normal | [ row | column ] [ fill-reverse track-reverse? | track-reverse fill-reverse? ]?";
    "grid-lanes-pack" "" "normal" "normal | dense";
    "grid-row-end" "" "auto" "<grid-line>";
    "grid-row-start" "" "auto" "<grid-line>";
    "grid-template-areas" "" "none" "none | <strings>";
    "grid-template-columns" "" "none" "<tracks>";
    "grid-template-rows" "" "none" "<tracks>";
    "hanging-punctuation" "i" "none" "none | [ first || [ force-end | allow-end ] || last ]";
    "height" "" "auto" "<size>";
    "hyphenate-character" "i" "auto" "auto | <string>";
    "hyphenate-limit-chars" "i" "auto" "[ auto | <integer> ]{1,3}";
    "hyphens" "i" "manual" "none | manual | auto";
    "image-animation" "i" "normal" "normal | paused | stopped | running";
    "image-orientation" "i" "from-image" "from-image | none";
    "image-rendering" "i" "auto" "auto | smooth | high-quality | pixelated | crisp-edges | -webkit-optimize-contrast | optimizespeed | optimizequality";
    "initial-letter" "" "normal" "normal | [ <number1> && [ drop | raise ] ] | [ <number1> <integer1>? ]";
    "inline-size" "" "auto" "<size>";
    "inset-block-end" "" "auto" "<inset>";
    "inset-block-start" "" "auto" "<inset>";
    "inset-inline-end" "" "auto" "<inset>";
    "inset-inline-start" "" "auto" "<inset>";
    "interpolate-size" "i" "numeric-only" "numeric-only | allow-keywords";
    "isolation" "" "auto" "auto | isolate";
    "justify-content" "" "normal" "normal | space-between | space-around | space-evenly | stretch | [ [ safe | unsafe ]? [ <content-position> | left | right ] ]";
    "justify-items" "" "legacy" "stretch | <baseline> | [ [ safe | unsafe ]? [ normal | <self-place> | left | right ] ] | legacy | [ legacy && [ left | right | center ] ]";
    "justify-self" "" "auto" "auto | stretch | <baseline> | [ [ safe | unsafe ]? [ normal | <self-position> | left | right ] ]";
    "left" "" "auto" "<inset>";
    "letter-spacing" "i" "normal" "normal | <lp>";
    "lighting-color" "c" "rgb(255, 255, 255)" "<color>";
    "line-break" "i" "auto" "auto | loose | normal | strict | anywhere";
    "line-height" "i" "normal" "normal | <lnp+>";
    "link-parameters" "" "none" "none | param( <link-param> )#";
    "list-style-image" "ic" "none" "none | <image>";
    "list-style-position" "i" "outside" "inside | outside";
    "list-style-type" "i" "disc" "none | <string> | <counter-style>";
    "margin-block-end" "" "0px" "<margin>";
    "margin-block-start" "" "0px" "<margin>";
    "margin-bottom" "" "0px" "<margin>";
    "margin-inline-end" "" "0px" "<margin>";
    "margin-inline-start" "" "0px" "<margin>";
    "margin-left" "" "0px" "<margin>";
    "margin-right" "" "0px" "<margin>";
    "margin-top" "" "0px" "<margin>";
    "margin-trim" "" "none" "none | <block-ends>";
    "marker-end" "i" "none" "none | <url>";
    "marker-mid" "i" "none" "none | <url>";
    "marker-start" "i" "none" "none | <url>";
    "mask-clip" "" "border-box" "[ <box> | fill-box | stroke-box | view-box | no-clip | text | border | padding | content ]#";
    "mask-composite" "" "add" "[ add | subtract | intersect | exclude | source-over | source-out | source-in | xor ]#";
    "mask-image" "c" "none" "[ none | <image> ]#";
    "mask-mode" "" "match-source" "[ alpha | luminance | match-source ]#";
    "mask-origin" "" "border-box" "[ <box> | fill-box | stroke-box | view-box | border | padding | content ]#";
    "mask-position" "" "0% 0%" "<position>#";
    "mask-repeat" "" "repeat" "[ repeat-x | repeat-y | [ repeat | space | round | no-repeat ]{1,2} ]#";
    "mask-size" "" "auto" "[ cover | contain | [ <lp+> | auto ]{1,2} ]#";
    "mask-type" "" "luminance" "luminance | alpha";
    "math-depth" "i" "0" "auto-add | add( <integer> ) | <integer>";
    "math-shift" "i" "normal" "normal | compact";
    "math-style" "i" "normal" "normal | compact";
    "max-block-size" "" "none" "<max-size>";
    "max-height" "" "none" "<max-size>";
    "max-inline-size" "" "none" "<max-size>";
    "max-lines" "" "auto" "<integer1> || auto";
    "max-width" "" "none" "<max-size>";
    "min-block-size" "" "0px" "<size>";
    "min-height" "" "auto" "<size>";
    "min-inline-size" "" "0px" "<size>";
    "min-width" "" "auto" "<size>";
    "mix-blend-mode" "" "normal" "<blend> | plus-darker | plus-lighter";
    "object-fit" "" "fill" "fill | contain | cover | none | scale-down";
    "object-position" "" "50% 50%" "<position>";
    "object-view-box" "" "none" "none | inset( <lp>{1,4} <corners>? ) | xywh( <lp>{2} <lp+>{2} <corners>? ) | rect( [ <lp> | auto ]{4} <corners>? )";
    "offset-anchor" "" "auto" "auto | <position>";
    "offset-distance" "" "0px" "<lp>";
    "offset-path" "" "none" "none | [ [ <ray> | <url> | path( <path-data> ) | <basic-shape> ] || <geometry-box> ]";
    "offset-position" "" "normal" "normal | auto | <position>";
    "offset-rotate" "" "auto" "[ auto | reverse ] || <angle>";
    "opacity" "" "1" "<opacity>";
    "order" "" "0" "<integer>";
    "orphans" "i" "2" "<integer1>";
    "outline-color" "c" "auto" "auto | <color>";
    "outline-offset" "" "0px" "<length>";
    "outline-style" "" "none" "auto | none | dotted | dashed | solid | double | groove | ridge | inset | outset";
    "outline-width" "" "medium" "<line-width>";
    "overflow-anchor" "" "auto" "auto | none";
    "overflow-block" "" "visible" "visible | hidden | clip | scroll | auto";
    "overflow-clip-margin" "" "0px" "<box> || <length>";
    "overflow-inline" "" "visible" "visible | hidden | clip | scroll | auto";
    "overflow-wrap" "i" "normal" "normal | break-word | anywhere";
    "overflow-x" "" "visible" "visible | hidden | clip | scroll | auto | overlay";
    "overflow-y" "" "visible" "visible | hidden | clip | scroll | auto | overlay";
    "overlay" "" "none" "none | auto";
    "overscroll-behavior-block" "" "auto" "contain | none | auto | chain";
    "overscroll-behavior-inline" "" "auto" "contain | none | auto | chain";
    "overscroll-behavior-x" "" "auto" "contain | none | auto | chain";
    "overscroll-behavior-y" "" "auto" "contain | none | auto | chain";
    "padding-block-end" "" "0px" "<lp+>";
    "padding-block-start" "" "0px" "<lp+>";
    "padding-bottom" "" "0px" "<lp+>";
    "padding-inline-end" "" "0px" "<lp+>";
    "padding-inline-start" "" "0px" "<lp+>";
    "padding-left" "" "0px" "<lp+>";
    "padding-right" "" "0px" "<lp+>";
    "padding-top" "" "0px" "<lp+>";
    "page" "" "auto" "auto | <ident>";
    "paint-order" "i" "normal" "normal | fill [ stroke markers? | markers stroke? ]? | stroke [ fill markers? | markers fill? ]? | markers [ fill stroke? | stroke fill? ]?";
    "perspective" "" "none" "none | <length+>";
    "perspective-origin" "" "50% 50%" "<position>";
    "pointer-events" "i" "auto" "auto | none | visiblepainted | visiblefill | visiblestroke | visible | painted | fill | stroke | bounding-box | all";
    "position" "" "static" "static | relative | absolute | sticky | fixed | -webkit-sticky";
    "position-anchor" "" "normal" "auto | normal | none | match-parent | <dashed>";
    "position-area" "" "none" "none | <area>";
    "position-try-fallbacks" "" "none" "none | [ [ <dashed> || <turns> ] | <area> ]#";
    "position-try-order" "" "normal" "normal | most-width | most-height | most-block-size | most-inline-size";
    "position-visibility" "" "anchor-visible" "always | [ [ anchor-valid | anchors-valid ] || [ anchor-visible | anchors-visible ] || no-overflow ]";
    "print-color-adjust" "i" "economy" "economy | exact";
    "quotes" "i" "auto" "auto | none | match-parent | [ <string> <string> ]+";
    "r" "" "0px" "<lp+>";
    "reading-flow" "" "normal" "normal | source-order | flex-visual | flex-flow | grid-rows | grid-columns | grid-order | grid-lanes-order | grid-lanes-track";
    "reading-order" "" "0" "<integer>";
    "resize" "" "none" "none | both | horizontal | vertical | block | inline";
    "right" "" "auto" "<inset>";
    "rotate" "" "none" "none | [ [ x | y | z | <number>{3} ]? && <angle0> ]";
    "row-gap" "" "normal" "normal | <lp+>";
    "row-rule-break" "" "normal" "none | normal | intersection";
    "row-rule-color" "c" "currentcolor" "<rule-colors>";
    "row-rule-inset-cap-end" "" "0px" "<lp> | overlap-join";
    "row-rule-inset-cap-start" "" "0px" "<lp> | overlap-join";
    "row-rule-inset-junction-end" "" "0px" "<lp> | overlap-join";
    "row-rule-inset-junction-start" "" "0px" "<lp> | overlap-join";
    "row-rule-style" "" "none" "<rule-styles>";
    "row-rule-visibility-items" "" "normal" "all | around | between | normal";
    "row-rule-width" "" "medium" "<rule-widths>";
    "rule-overlap" "" "row-over-column" "row-over-column | column-over-row";
    "ruby-align" "i" "space-around" "start | center | space-between | space-around";
    "ruby-overhang" "i" "auto" "auto | none | spaces";
    "ruby-position" "i" "alternate" "[ alternate || [ over | under ] ] | inter-character";
    "rx" "" "auto" "auto | <lp+>";
    "ry" "" "auto" "auto | <lp+>";
    "scale" "" "none" "none | <np>{1,3}";
    "scroll-behavior" "" "auto" "auto | smooth";
    "scroll-initial-target" "" "none" "none | nearest";
    "scroll-margin-block-end" "" "0px" "<length>";
    "scroll-margin-block-start" "" "0px" "<length>";
    "scroll-margin-bottom" "" "0px" "<length>";
    "scroll-margin-inline-end" "" "0px" "<length>";
    "scroll-margin-inline-start" "" "0px" "<length>";
    "scroll-margin-left" "" "0px" "<length>";
    "scroll-margin-right" "" "0px" "<length>";
    "scroll-margin-top" "" "0px" "<length>";
    "scroll-marker-group" "" "none" "none | [ [ before | after ] [ links | tabs ]? ]";
    "scroll-padding-block-end" "" "auto" "auto | <lp+>";
    "scroll-padding-block-start" "" "auto" "auto | <lp+>";
    "scroll-padding-bottom" "" "auto" "auto | <lp+>";
    "scroll-padding-inline-end" "" "auto" "auto | <lp+>";
    "scroll-padding-inline-start" "" "auto" "auto | <lp+>";
    "scroll-padding-left" "" "auto" "auto | <lp+>";
    "scroll-padding-right" "" "auto" "auto | <lp+>";
    "scroll-padding-top" "" "auto" "auto | <lp+>";
    "scroll-snap-align" "" "none" "[ none | start | end | center ]{1,2}";
    "scroll-snap-stop" "" "normal" "normal | always";
    "scroll-snap-type" "" "none" "none | [ [ x | y | block | inline | both ] [ mandatory | proximity ]? ]";
    "scroll-target-group" "" "none" "none | auto";
    "scroll-timeline-axis" "" "block" "[ block | inline | x | y ]#";
    "scroll-timeline-name" "" "none" "[ none | <dashed> ]#";
    "scrollbar-color" "ic" "auto" "auto | <color>{2}";
    "scrollbar-gutter" "" "auto" "auto | [ stable && both-edges? ]";
    "scrollbar-width" "" "auto" "auto | thin | none";
    "shape-image-threshold" "" "0" "<opacity>";
    "shape-margin" "" "0px" "<lp+>";
    "shape-outside" "c" "none" "none | <image> | [ <shape> || <shape-box> ]";
    "shape-rendering" "i" "auto" "auto | optimizespeed | crispedges | geometricprecision";
    "speak" "i" "auto" "auto | never | always";
    "stop-color" "c" "rgb(0, 0, 0)" "<color>";
    "stop-opacity" "" "1" "<opacity>";
    "stroke" "ic" "none" "<paint>";
    "stroke-dasharray" "i" "none" "none | <dashes>";
    "stroke-dashoffset" "i" "0px" "<lnp>";
    "stroke-linecap" "i" "butt" "butt | round | square";
    "stroke-linejoin" "i" "miter" "miter | miter-clip | round | bevel | arcs";
    "stroke-miterlimit" "i" "4" "<number+>";
    "stroke-opacity" "i" "1" "<opacity>";
    "stroke-width" "i" "1px" "<lnp+>";
    "tab-size" "i" "8" "<ln+>";
    "table-layout" "" "auto" "auto | fixed";
    "text-align" "i" "start" "start | end | left | right | center | justify | match-parent | justify-all | -webkit-center | -webkit-left | -webkit-right | -webkit-match-parent";
    "text-align-last" "i" "auto" "auto | start | end | left | right | center | justify | match-parent";
    "text-anchor" "i" "start" "start | middle | end";
    "text-autospace" "i" "normal" "normal | auto | no-autospace | [ ideograph-alpha || ideograph-numeric || punctuation ] || [ insert | replace ]";
    "text-box-edge" "i" "auto" "auto | alphabetic | [ text | ideographic | ideographic-ink | cap | ex ] [ text | ideographic | ideographic-ink | alphabetic ]?";
    "text-box-trim" "" "none" "none | trim-start | trim-end | trim-both";
    "text-combine-upright" "i" "none" "none | all";
    "text-decoration-color" "c" "currentcolor" "<color>";
    "text-decoration-inset" "" "0px" "auto | <lp>{1,2}";
    "text-decoration-line" "" "none" "none | [ underline || overline || line-through || blink ] | spelling-error | grammar-error";
    "text-decoration-skip-ink" "i" "auto" "auto | none | all";
    "text-decoration-style" "" "solid" "solid | double | dotted | dashed | wavy";
    "text-decoration-thickness" "" "auto" "auto | from-font | <lp>";
    "text-emphasis-color" "ic" "currentcolor" "<color>";
    "text-emphasis-position" "i" "auto" "auto | [ [ over | under ] && [ right | left ]? ]";
    "text-emphasis-style" "i" "none" "none | [ [ filled | open ] || [ dot | circle | double-circle | triangle | sesame ] ] | <string>";
    "text-indent" "i" "0px" "<lp> && hanging? && each-line?";
    "text-justify" "i" "auto" "auto | none | inter-word | inter-character | distribute";
    "text-orientation" "i" "mixed" "mixed | upright | sideways | sideways-right";
    "text-overflow" "" "clip" "[ clip | ellipsis | <string> ]{1,2}";
    "text-rendering" "i" "auto" "auto | optimizespeed | optimizelegibility | geometricprecision";
    "text-shadow" "ic" "none" "none | <text-shadow>#";
    "text-size-adjust" "i" "auto" "auto | none | <percent+>";
    "text-spacing-trim" "i" "normal" "normal | space-all | space-first | trim-start | trim-both | trim-all";
    "text-transform" "i" "none" "none | math-auto | [ [ capitalize | uppercase | lowercase ] || full-width || full-size-kana ]";
    "text-underline-offset" "i" "auto" "auto | <lp>";
    "text-underline-position" "i" "auto" "auto | [ [ under | from-font ] || [ left | right ] ]";
    "text-wrap-mode" "i" "wrap" "wrap | nowrap";
    "text-wrap-style" "i" "auto" "auto | balance | stable | pretty";
    "timeline-scope" "" "none" "none | all | <dashed>#";
    "top" "" "auto" "<inset>";
    "touch-action" "" "auto" "auto | none | manipulation | [ [ pan-x | pan-left | pan-right ] || [ pan-y | pan-up | pan-down ] || pinch-zoom ]";
    "transform" "" "none" "none | <transform>+";
    "transform-box" "" "view-box" "content-box | border-box | fill-box | stroke-box | view-box";
    "transform-origin" "" "50% 50%" "<origin>";
    "transform-style" "" "flat" "flat | preserve-3d";
    "transition-behavior" "" "normal" "[ normal | allow-discrete ]#";
    "transition-delay" "" "0s" "<time>#";
    "transition-duration" "" "0s" "<time+>#";
    "transition-property" "" "all" "none | [ all | <name> ]#";
    "transition-timing-function" "" "ease" "<easing>#";
    "translate" "" "none" "none | [ <lp> [ <lp> <length>? ]? ]";
    "unicode-bidi" "" "normal" "normal | embed | isolate | bidi-override | isolate-override | plaintext";
    "user-select" "" "auto" "auto | text | none | contain | all";
    "vector-effect" "" "none" "none | non-scaling-stroke | non-scaling-size | non-rotation | fixed-position";
    "view-timeline-axis" "" "block" "[ block | inline | x | y ]#";
    "view-timeline-inset" "" "auto" "[ [ auto | <lp> ]{1,2} ]#";
    "view-timeline-name" "" "none" "[ none | <dashed> ]#";
    "view-transition-class" "" "none" "none | <name>+";
    "view-transition-name" "" "none" "none | auto | match-element | <name>";
    "visibility" "i" "visible" "visible | hidden | collapse";
    "white-space-collapse" "i" "collapse" "collapse | discard | preserve | preserve-breaks | preserve-spaces | break-spaces";
    "white-space-trim" "" "none" "none | discard-before || discard-after || discard-inner";
    "widows" "i" "2" "<integer1>";
    "width" "" "auto" "<size>";
    "will-change" "" "auto" "auto | <will-change>#";
    "word-break" "i" "normal" "normal | break-all | keep-all | manual | auto-phrase | break-word";
    "word-spacing" "i" "0px" "normal | <lp>";
    "writing-mode" "i" "horizontal-tb" "horizontal-tb | vertical-rl | vertical-lr | sideways-rl | sideways-lr | lr | lr-tb | rl | rl-tb | tb | tb-rl | tb-lr";
    "x" "" "0px" "<lp>";
    "y" "" "0px" "<lp>";
    "z-index" "" "auto" "auto | <integer>";
    "zoom" "" "1" "normal | <np+>";
    "-webkit-box-align" "" "stretch" "stretch | start | end | center | baseline";
    "-webkit-box-direction" "" "normal" "normal | reverse";
    "-webkit-box-flex" "" "0" "<number>";
    "-webkit-box-ordinal-group" "" "1" "<integer+>";
    "-webkit-box-orient" "" "inline-axis" "horizontal | vertical | inline-axis | block-axis";
    "-webkit-box-pack" "" "start" "start | end | center | justify";
    "-webkit-font-smoothing" "i" "auto" "auto | none | antialiased | subpixel-antialiased";
    "-webkit-rtl-ordering" "i" "logical" "logical | visual";
    "-webkit-tap-highlight-color" "ic" "rgba(0, 0, 0, 0.18)" "<color>";
    "-webkit-text-fill-color" "ic" "currentcolor" "<color>";
    "-webkit-text-security" "i" "none" "none | circle | disc | square";
    "-webkit-text-stroke-color" "ic" "currentcolor" "<color>";
    "-webkit-text-stroke-width" "i" "0px" "<line-width>";
    "-webkit-user-drag" "" "auto" "auto | none | element";
};
/// Grammars that belong to no property but stand in for one in a shorthand.
const EXTRA: &[(&str, &str)] = &[
    ("background-position", "<bg-position>"),
    ("transition-layer-property", "none | all | <name>"),
];

/// Properties that are read, so that a script gets back what it has set, while
/// nothing is laid out or painted by them. Whoever asks for one with
/// `@supports` is told no, and then does without it. Those about movement,
/// pointers and bars for scrolling are not among them: there is nothing here
/// that they would change, and what a page does in their place only costs time.
/// Nor is `margin-trim`: a common toolkit tells by it which browsers do not know
/// `@property`, and gives those dozens of variables for each element. Nor is
/// `resize`, though no box has a corner to pull at: the sign for one in a field
/// goes by it.
const IDLE: &[&str] = &[
    "font-palette",
    "hanging-punctuation",
    "image-orientation",
    "white-space-trim",
];
/// Values of others for which the same holds.
const IDLE_VALUES: &[(&str, &str)] = &[
    // These also change the spacing at the ends of lines.
    ("text-spacing-trim", "space-first"),
    ("text-spacing-trim", "trim-"),
    ("background-image", "element("),
    ("background-image", "paint("),
];
/// Whether a property with this value makes no difference to a page.
pub fn is_idle(p: Prop, value: &str) -> bool {
    let idle = |i: u16| IDLE.contains(&long(i).name);
    let value = value.trim().to_ascii_lowercase();
    let same = |i: u16| {
        let name = long(i).name;
        IDLE_VALUES
            .iter()
            .any(|v| v.0 == name && value.starts_with(v.1))
    };
    match p {
        Prop::Long(i) => idle(i) || same(i),
        Prop::Short(s) => longs_of(s).iter().all(|i| idle(*i)),
    }
}

/// How a shorthand is taken apart and put together.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    /// Top, right, bottom, left, where what is left out is like the other side.
    Sides,
    /// Two, the second like the first unless it is said.
    Pair,
    /// By a grammar that names the longhands.
    By(&'static str),
    /// Lists of layers, each by a grammar.
    Layers(&'static str),
    Border,
    /// Width, style and color of one side.
    Line,
    /// The same of each line in a list of them, which may have parts that are
    /// said again and again.
    Rules,
    /// How far lines in gaps keep from their ends, and from where they meet.
    Insets,
    /// What another property says, once for the lines between columns and once
    /// for those between rows.
    Both(&'static str),
    /// `border-inline` and `border-block`: both sides the same.
    BorderPair,
    Radius,
    /// Radii of some corners and then their shapes.
    Corners,
    BorderImage,
    Position,
    Font,
    FontVariant,
    FontSynthesis,
    Flex,
    GridLines,
    GridTemplate,
    GridLanes,
    Grid,
    ListStyle,
    Place(&'static str),
    WhiteSpace,
    /// How many lines are shown, and what stands at the end of them. True for the
    /// old property that only knows the number.
    Clamp(bool),
    All,
}
pub struct Short {
    pub name: &'static str,
    pub longs: &'static [&'static str],
    pub how: How,
}
macro_rules! shorts {
    ($($name:literal $how:expr, $($long:literal)*;)*) => {
        &[$(Short { name: $name, how: $how, longs: &[$($long,)*] },)*]
    };
}
use How::*;
const SHORT: &[Short] = shorts! {
    "animation" Layers("<'animation-duration'> || <'animation-timing-function'> || <'animation-delay'> || <'animation-iteration-count'> || <'animation-direction'> || <'animation-fill-mode'> || <'animation-play-state'> || <'animation-name'>"),
        "animation-duration" "animation-timing-function" "animation-delay" "animation-iteration-count" "animation-direction" "animation-fill-mode" "animation-play-state" "animation-name" "animation-timeline" "animation-range-start" "animation-range-end";
    "animation-range" By("<'animation-range-start'> <'animation-range-end'>?"), "animation-range-start" "animation-range-end";
    "background" Layers("<'background-image'> || [ <'background-position'> [ / <'background-size'> ]? ] || <'background-repeat'> || <'background-attachment'> || <'background-origin'> || <'background-clip'> || <'background-color'>"),
        "background-image" "background-position-x" "background-position-y" "background-size" "background-repeat" "background-attachment" "background-origin" "background-clip" "background-color";
    "background-position" Position, "background-position-x" "background-position-y";
    "border" Border,
        "border-top-width" "border-right-width" "border-bottom-width" "border-left-width"
        "border-top-style" "border-right-style" "border-bottom-style" "border-left-style"
        "border-top-color" "border-right-color" "border-bottom-color" "border-left-color"
        "border-image-source" "border-image-slice" "border-image-width" "border-image-outset" "border-image-repeat";
    "border-block" BorderPair, "border-block-start-width" "border-block-end-width" "border-block-start-style" "border-block-end-style" "border-block-start-color" "border-block-end-color";
    "border-block-color" Pair, "border-block-start-color" "border-block-end-color";
    "border-block-end" Line, "border-block-end-width" "border-block-end-style" "border-block-end-color";
    "border-block-start" Line, "border-block-start-width" "border-block-start-style" "border-block-start-color";
    "border-block-style" Pair, "border-block-start-style" "border-block-end-style";
    "border-block-width" Pair, "border-block-start-width" "border-block-end-width";
    "border-bottom" Line, "border-bottom-width" "border-bottom-style" "border-bottom-color";
    "border-color" Sides, "border-top-color" "border-right-color" "border-bottom-color" "border-left-color";
    "border-image" BorderImage, "border-image-source" "border-image-slice" "border-image-width" "border-image-outset" "border-image-repeat";
    "border-inline" BorderPair, "border-inline-start-width" "border-inline-end-width" "border-inline-start-style" "border-inline-end-style" "border-inline-start-color" "border-inline-end-color";
    "border-inline-color" Pair, "border-inline-start-color" "border-inline-end-color";
    "border-inline-end" Line, "border-inline-end-width" "border-inline-end-style" "border-inline-end-color";
    "border-inline-start" Line, "border-inline-start-width" "border-inline-start-style" "border-inline-start-color";
    "border-inline-style" Pair, "border-inline-start-style" "border-inline-end-style";
    "border-inline-width" Pair, "border-inline-start-width" "border-inline-end-width";
    "border-left" Line, "border-left-width" "border-left-style" "border-left-color";
    "border-radius" Radius, "border-top-left-radius" "border-top-right-radius" "border-bottom-right-radius" "border-bottom-left-radius";
    "border-right" Line, "border-right-width" "border-right-style" "border-right-color";
    "border-top-radius" Radius, "border-top-left-radius" "border-top-right-radius";
    "border-right-radius" Radius, "border-top-right-radius" "border-bottom-right-radius";
    "border-bottom-radius" Radius, "border-bottom-left-radius" "border-bottom-right-radius";
    "border-left-radius" Radius, "border-top-left-radius" "border-bottom-left-radius";
    "border-block-start-radius" Radius, "border-start-start-radius" "border-start-end-radius";
    "border-block-end-radius" Radius, "border-end-start-radius" "border-end-end-radius";
    "border-inline-start-radius" Radius, "border-start-start-radius" "border-end-start-radius";
    "border-inline-end-radius" Radius, "border-start-end-radius" "border-end-end-radius";
    "border-style" Sides, "border-top-style" "border-right-style" "border-bottom-style" "border-left-style";
    "border-top" Line, "border-top-width" "border-top-style" "border-top-color";
    "border-width" Sides, "border-top-width" "border-right-width" "border-bottom-width" "border-left-width";
    "column-rule" Rules, "column-rule-width" "column-rule-style" "column-rule-color";
    "row-rule" Rules, "row-rule-width" "row-rule-style" "row-rule-color";
    "column-rule-inset" Insets, "column-rule-inset-cap-start" "column-rule-inset-cap-end" "column-rule-inset-junction-start" "column-rule-inset-junction-end";
    "column-rule-inset-cap" Pair, "column-rule-inset-cap-start" "column-rule-inset-cap-end";
    "column-rule-inset-junction" Pair, "column-rule-inset-junction-start" "column-rule-inset-junction-end";
    "column-rule-inset-start" Both("column-rule-inset-cap-start"), "column-rule-inset-cap-start" "column-rule-inset-junction-start";
    "column-rule-inset-end" Both("column-rule-inset-cap-end"), "column-rule-inset-cap-end" "column-rule-inset-junction-end";
    "row-rule-inset" Insets, "row-rule-inset-cap-start" "row-rule-inset-cap-end" "row-rule-inset-junction-start" "row-rule-inset-junction-end";
    "row-rule-inset-cap" Pair, "row-rule-inset-cap-start" "row-rule-inset-cap-end";
    "row-rule-inset-junction" Pair, "row-rule-inset-junction-start" "row-rule-inset-junction-end";
    "row-rule-inset-start" Both("column-rule-inset-cap-start"), "row-rule-inset-cap-start" "row-rule-inset-junction-start";
    "row-rule-inset-end" Both("column-rule-inset-cap-end"), "row-rule-inset-cap-end" "row-rule-inset-junction-end";
    "rule" Both("column-rule"), "column-rule-width" "column-rule-style" "column-rule-color" "row-rule-width" "row-rule-style" "row-rule-color";
    "rule-color" Both("column-rule-color"), "column-rule-color" "row-rule-color";
    "rule-style" Both("column-rule-style"), "column-rule-style" "row-rule-style";
    "rule-width" Both("column-rule-width"), "column-rule-width" "row-rule-width";
    "rule-break" Both("column-rule-break"), "column-rule-break" "row-rule-break";
    "rule-visibility-items" Both("column-rule-visibility-items"), "column-rule-visibility-items" "row-rule-visibility-items";
    "rule-inset" Both("column-rule-inset"), "column-rule-inset-cap-start" "column-rule-inset-cap-end" "column-rule-inset-junction-start" "column-rule-inset-junction-end" "row-rule-inset-cap-start" "row-rule-inset-cap-end" "row-rule-inset-junction-start" "row-rule-inset-junction-end";
    "rule-inset-cap" Both("column-rule-inset-cap"), "column-rule-inset-cap-start" "column-rule-inset-cap-end" "row-rule-inset-cap-start" "row-rule-inset-cap-end";
    "rule-inset-junction" Both("column-rule-inset-junction"), "column-rule-inset-junction-start" "column-rule-inset-junction-end" "row-rule-inset-junction-start" "row-rule-inset-junction-end";
    "rule-inset-start" Both("column-rule-inset-start"), "column-rule-inset-cap-start" "column-rule-inset-junction-start" "row-rule-inset-cap-start" "row-rule-inset-junction-start";
    "rule-inset-end" Both("column-rule-inset-end"), "column-rule-inset-cap-end" "column-rule-inset-junction-end" "row-rule-inset-cap-end" "row-rule-inset-junction-end";
    "columns" By("<'column-width'> || <'column-count'>"), "column-width" "column-count" "column-height" "column-wrap";
    "contain-intrinsic-size" Pair, "contain-intrinsic-width" "contain-intrinsic-height";
    "container" By("<'container-name'> [ / <'container-type'> ]?"), "container-name" "container-type";
    "corner" Corners, "border-top-left-radius" "border-top-right-radius" "border-bottom-right-radius" "border-bottom-left-radius" "corner-top-left-shape" "corner-top-right-shape" "corner-bottom-right-shape" "corner-bottom-left-shape";
    "corner-top" Corners, "border-top-left-radius" "border-top-right-radius" "corner-top-left-shape" "corner-top-right-shape";
    "corner-right" Corners, "border-top-right-radius" "border-bottom-right-radius" "corner-top-right-shape" "corner-bottom-right-shape";
    "corner-bottom" Corners, "border-bottom-left-radius" "border-bottom-right-radius" "corner-bottom-left-shape" "corner-bottom-right-shape";
    "corner-left" Corners, "border-top-left-radius" "border-bottom-left-radius" "corner-top-left-shape" "corner-bottom-left-shape";
    "corner-block-start" Corners, "border-start-start-radius" "border-start-end-radius" "corner-start-start-shape" "corner-start-end-shape";
    "corner-block-end" Corners, "border-end-start-radius" "border-end-end-radius" "corner-end-start-shape" "corner-end-end-shape";
    "corner-inline-start" Corners, "border-start-start-radius" "border-end-start-radius" "corner-start-start-shape" "corner-end-start-shape";
    "corner-inline-end" Corners, "border-start-end-radius" "border-end-end-radius" "corner-start-end-shape" "corner-end-end-shape";
    "corner-top-left" Corners, "border-top-left-radius" "corner-top-left-shape";
    "corner-top-right" Corners, "border-top-right-radius" "corner-top-right-shape";
    "corner-bottom-right" Corners, "border-bottom-right-radius" "corner-bottom-right-shape";
    "corner-bottom-left" Corners, "border-bottom-left-radius" "corner-bottom-left-shape";
    "corner-start-start" Corners, "border-start-start-radius" "corner-start-start-shape";
    "corner-start-end" Corners, "border-start-end-radius" "corner-start-end-shape";
    "corner-end-start" Corners, "border-end-start-radius" "corner-end-start-shape";
    "corner-end-end" Corners, "border-end-end-radius" "corner-end-end-shape";
    "corner-shape" Sides, "corner-top-left-shape" "corner-top-right-shape" "corner-bottom-right-shape" "corner-bottom-left-shape";
    "corner-top-shape" Pair, "corner-top-left-shape" "corner-top-right-shape";
    "corner-right-shape" Pair, "corner-top-right-shape" "corner-bottom-right-shape";
    "corner-bottom-shape" Pair, "corner-bottom-left-shape" "corner-bottom-right-shape";
    "corner-left-shape" Pair, "corner-top-left-shape" "corner-bottom-left-shape";
    "corner-block-start-shape" Pair, "corner-start-start-shape" "corner-start-end-shape";
    "corner-block-end-shape" Pair, "corner-end-start-shape" "corner-end-end-shape";
    "corner-inline-start-shape" Pair, "corner-start-start-shape" "corner-end-start-shape";
    "corner-inline-end-shape" Pair, "corner-start-end-shape" "corner-end-end-shape";
    "flex" Flex, "flex-grow" "flex-shrink" "flex-basis";
    "flex-flow" By("<'flex-direction'> || <'flex-wrap'>"), "flex-direction" "flex-wrap";
    "font" Font,
        "font-style" "font-variant-ligatures" "font-variant-caps" "font-variant-alternates" "font-variant-numeric" "font-variant-east-asian" "font-variant-position" "font-variant-emoji" "font-weight" "font-stretch" "font-size" "line-height" "font-family" "font-size-adjust" "font-kerning" "font-feature-settings" "font-language-override" "font-optical-sizing" "font-variation-settings";
    "font-synthesis" FontSynthesis, "font-synthesis-weight" "font-synthesis-style" "font-synthesis-small-caps" "font-synthesis-position";
    "font-variant" FontVariant, "font-variant-ligatures" "font-variant-caps" "font-variant-alternates" "font-variant-numeric" "font-variant-east-asian" "font-variant-position" "font-variant-emoji";
    "gap" Pair, "row-gap" "column-gap";
    "grid" Grid, "grid-template-rows" "grid-template-columns" "grid-template-areas" "grid-auto-rows" "grid-auto-columns" "grid-auto-flow";
    "grid-area" GridLines, "grid-row-start" "grid-column-start" "grid-row-end" "grid-column-end";
    "grid-column" GridLines, "grid-column-start" "grid-column-end";
    "grid-lanes" GridLanes, "grid-template-columns" "grid-template-rows" "grid-template-areas" "grid-lanes-direction";
    "grid-row" GridLines, "grid-row-start" "grid-row-end";
    "grid-template" GridTemplate, "grid-template-rows" "grid-template-columns" "grid-template-areas";
    "inset" Sides, "top" "right" "bottom" "left";
    "inset-block" Pair, "inset-block-start" "inset-block-end";
    "inset-inline" Pair, "inset-inline-start" "inset-inline-end";
    "line-clamp" Clamp(false), "max-lines" "block-ellipsis" "continue";
    "-webkit-line-clamp" Clamp(true), "max-lines" "block-ellipsis" "continue";
    "list-style" ListStyle, "list-style-position" "list-style-image" "list-style-type";
    "margin" Sides, "margin-top" "margin-right" "margin-bottom" "margin-left";
    "margin-block" Pair, "margin-block-start" "margin-block-end";
    "margin-inline" Pair, "margin-inline-start" "margin-inline-end";
    "marker" By("<'marker-start'>"), "marker-start" "marker-mid" "marker-end";
    "mask" Layers("<'mask-image'> || [ <'mask-position'> [ / <'mask-size'> ]? ] || <'mask-repeat'> || <'mask-origin'> || <'mask-clip'> || <'mask-composite'> || <'mask-mode'>"),
        "mask-image" "mask-position" "mask-size" "mask-repeat" "mask-origin" "mask-clip" "mask-composite" "mask-mode";
    "offset" By("[ <'offset-position'>? [ <'offset-path'> [ <'offset-distance'> || <'offset-rotate'> ]? ]? ] [ / <'offset-anchor'> ]?"), "offset-position" "offset-path" "offset-distance" "offset-rotate" "offset-anchor";
    "outline" By("<'outline-width'> || <'outline-style'> || <'outline-color'>"), "outline-width" "outline-style" "outline-color";
    "overflow" Pair, "overflow-x" "overflow-y";
    "overscroll-behavior" Pair, "overscroll-behavior-x" "overscroll-behavior-y";
    "padding" Sides, "padding-top" "padding-right" "padding-bottom" "padding-left";
    "padding-block" Pair, "padding-block-start" "padding-block-end";
    "padding-inline" Pair, "padding-inline-start" "padding-inline-end";
    "place-content" Place("<'align-content'> <'justify-content'>?"), "align-content" "justify-content";
    "place-items" Place("<'align-items'> <'justify-items'>?"), "align-items" "justify-items";
    "place-self" Place("<'align-self'> <'justify-self'>?"), "align-self" "justify-self";
    "scroll-margin" Sides, "scroll-margin-top" "scroll-margin-right" "scroll-margin-bottom" "scroll-margin-left";
    "scroll-margin-block" Pair, "scroll-margin-block-start" "scroll-margin-block-end";
    "scroll-margin-inline" Pair, "scroll-margin-inline-start" "scroll-margin-inline-end";
    "scroll-padding" Sides, "scroll-padding-top" "scroll-padding-right" "scroll-padding-bottom" "scroll-padding-left";
    "scroll-padding-block" Pair, "scroll-padding-block-start" "scroll-padding-block-end";
    "scroll-padding-inline" Pair, "scroll-padding-inline-start" "scroll-padding-inline-end";
    "scroll-timeline" Layers("<'scroll-timeline-name'> <'scroll-timeline-axis'>?"), "scroll-timeline-name" "scroll-timeline-axis";
    "position-try" By("<'position-try-order'>? <'position-try-fallbacks'>"), "position-try-order" "position-try-fallbacks";
    "text-box" By("normal | <'text-box-trim'> || <'text-box-edge'>"), "text-box-trim" "text-box-edge";
    "text-decoration" By("<'text-decoration-line'> || <'text-decoration-thickness'> || <'text-decoration-style'> || <'text-decoration-color'>"), "text-decoration-line" "text-decoration-thickness" "text-decoration-style" "text-decoration-color";
    "text-emphasis" By("<'text-emphasis-style'> || <'text-emphasis-color'>"), "text-emphasis-style" "text-emphasis-color";
    "text-wrap" By("<'text-wrap-mode'> || <'text-wrap-style'>"), "text-wrap-mode" "text-wrap-style";
    "transition" Layers("<'transition-duration'> || <'transition-timing-function'> || <'transition-delay'> || <'transition-behavior'> || <'transition-layer-property'>"),
        "transition-property" "transition-duration" "transition-timing-function" "transition-delay" "transition-behavior";
    "vertical-align" By("<'baseline-source'> || <'alignment-baseline'> || <'baseline-shift'>"), "baseline-source" "alignment-baseline" "baseline-shift";
    "view-timeline" Layers("<'view-timeline-name'> [ <'view-timeline-axis'> || <'view-timeline-inset'> ]?"), "view-timeline-name" "view-timeline-axis" "view-timeline-inset";
    "white-space" WhiteSpace, "white-space-collapse" "text-wrap-mode" "white-space-trim";
    "-webkit-text-stroke" By("<'-webkit-text-stroke-width'> || <'-webkit-text-stroke-color'>"), "-webkit-text-stroke-width" "-webkit-text-stroke-color";
    "all" All,;
};

/// Other names for the same thing.
const ALIASES: &[(&str, &str)] = &[
    ("word-wrap", "overflow-wrap"),
    ("grid-gap", "gap"),
    ("grid-row-gap", "row-gap"),
    ("grid-column-gap", "column-gap"),
    ("page-break-after", "break-after"),
    ("page-break-before", "break-before"),
    ("page-break-inside", "break-inside"),
    ("-webkit-column-break-after", "break-after"),
    ("-webkit-column-break-before", "break-before"),
    ("-webkit-column-break-inside", "break-inside"),
    ("font-width", "font-stretch"),
    ("-webkit-align-content", "align-content"),
    ("-webkit-align-items", "align-items"),
    ("-webkit-align-self", "align-self"),
    ("-webkit-animation", "animation"),
    ("-webkit-animation-delay", "animation-delay"),
    ("-webkit-animation-direction", "animation-direction"),
    ("-webkit-animation-duration", "animation-duration"),
    ("-webkit-animation-fill-mode", "animation-fill-mode"),
    (
        "-webkit-animation-iteration-count",
        "animation-iteration-count",
    ),
    ("-webkit-animation-name", "animation-name"),
    ("-webkit-animation-play-state", "animation-play-state"),
    (
        "-webkit-animation-timing-function",
        "animation-timing-function",
    ),
    ("-webkit-appearance", "appearance"),
    ("-webkit-backface-visibility", "backface-visibility"),
    ("-webkit-background-clip", "background-clip"),
    ("-webkit-background-origin", "background-origin"),
    ("-webkit-background-size", "background-size"),
    (
        "-webkit-border-bottom-left-radius",
        "border-bottom-left-radius",
    ),
    (
        "-webkit-border-bottom-right-radius",
        "border-bottom-right-radius",
    ),
    ("-webkit-border-radius", "border-radius"),
    ("-webkit-border-top-left-radius", "border-top-left-radius"),
    ("-webkit-border-top-right-radius", "border-top-right-radius"),
    ("-webkit-box-decoration-break", "box-decoration-break"),
    ("-webkit-box-shadow", "box-shadow"),
    ("-webkit-box-sizing", "box-sizing"),
    ("-webkit-clip-path", "clip-path"),
    ("-webkit-column-count", "column-count"),
    ("-webkit-column-gap", "column-gap"),
    ("-webkit-column-rule", "column-rule"),
    ("-webkit-column-width", "column-width"),
    ("-webkit-columns", "columns"),
    ("-webkit-filter", "filter"),
    ("-webkit-flex", "flex"),
    ("-webkit-flex-basis", "flex-basis"),
    ("-webkit-flex-direction", "flex-direction"),
    ("-webkit-flex-flow", "flex-flow"),
    ("-webkit-flex-grow", "flex-grow"),
    ("-webkit-flex-shrink", "flex-shrink"),
    ("-webkit-flex-wrap", "flex-wrap"),
    ("-webkit-font-feature-settings", "font-feature-settings"),
    ("-webkit-hyphens", "hyphens"),
    ("-webkit-justify-content", "justify-content"),
    ("-webkit-margin-end", "margin-inline-end"),
    ("-webkit-margin-start", "margin-inline-start"),
    ("-webkit-mask", "mask"),
    ("-webkit-mask-clip", "mask-clip"),
    ("-webkit-mask-composite", "mask-composite"),
    ("-webkit-mask-image", "mask-image"),
    ("-webkit-mask-origin", "mask-origin"),
    ("-webkit-mask-position", "mask-position"),
    ("-webkit-mask-repeat", "mask-repeat"),
    ("-webkit-mask-size", "mask-size"),
    ("-webkit-opacity", "opacity"),
    ("-webkit-order", "order"),
    ("-webkit-padding-end", "padding-inline-end"),
    ("-webkit-padding-start", "padding-inline-start"),
    ("-webkit-perspective", "perspective"),
    ("-webkit-perspective-origin", "perspective-origin"),
    ("-webkit-print-color-adjust", "print-color-adjust"),
    ("-webkit-shape-outside", "shape-outside"),
    ("-webkit-text-decoration", "text-decoration"),
    ("-webkit-text-emphasis", "text-emphasis"),
    ("-webkit-text-size-adjust", "text-size-adjust"),
    ("-webkit-transform", "transform"),
    ("-webkit-transform-origin", "transform-origin"),
    ("-webkit-transform-style", "transform-style"),
    ("-webkit-transition", "transition"),
    ("-webkit-transition-delay", "transition-delay"),
    ("-webkit-transition-duration", "transition-duration"),
    ("-webkit-transition-property", "transition-property"),
    (
        "-webkit-transition-timing-function",
        "transition-timing-function",
    ),
    ("-webkit-user-select", "user-select"),
];

/// A property by its number: one that stands for itself, or a shorthand.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Prop {
    Long(u16),
    Short(u16),
}

struct Tables {
    names: QuickMap<&'static str, Prop>,
    /// The longhands of each shorthand.
    longs: Vec<Vec<u16>>,
    /// The shorthands of each longhand, those that say most first.
    shorts: Vec<Vec<u16>>,
    /// Which side of which box each belongs to.
    groups: Vec<Option<Group>>,
}
static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let mut names = QuickMap::default();
    for (i, l) in LONG.iter().enumerate() {
        names.insert(l.name, Prop::Long(i as u16));
    }
    for (i, s) in SHORT.iter().enumerate() {
        names.insert(s.name, Prop::Short(i as u16));
    }
    for (a, n) in ALIASES {
        if let Some(p) = names.get(n).copied() {
            names.insert(a, p);
        }
    }
    let number = |n: &str| match names.get(n) {
        Some(Prop::Long(i)) => *i,
        _ => unreachable!("{n} is no longhand"),
    };
    let longs: Vec<Vec<u16>> = SHORT
        .iter()
        .map(|s| {
            if s.how == How::All {
                return (0..LONG.len() as u16)
                    .filter(|i| !matches!(LONG[*i as usize].name, "direction" | "unicode-bidi"))
                    .collect();
            }
            s.longs.iter().map(|n| number(n)).collect()
        })
        .collect();
    let mut shorts: Vec<Vec<u16>> = vec![vec![]; LONG.len()];
    for (i, s) in longs.iter().enumerate() {
        for l in s {
            shorts[*l as usize].push(i as u16);
        }
    }
    for s in &mut shorts {
        // By how many longhands they have; then plain names before others and
        // the alphabet.
        s.sort_by_key(|i| {
            let n = SHORT[*i as usize].name;
            (
                std::cmp::Reverse(longs[*i as usize].len()),
                n.starts_with('-'),
                n,
            )
        });
    }
    let groups = LONG.iter().map(|l| group_of(l.name)).collect();
    Tables {
        names,
        longs,
        shorts,
        groups,
    }
});

/// Where a property that has a physical and a logical name belongs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Group {
    pub name: &'static str,
    pub side: Side,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
    BlockStart,
    BlockEnd,
    InlineStart,
    InlineEnd,
    Width,
    Height,
    Block,
    Inline,
    /// Corners, the physical by the way they go round from the top left.
    Corner(u8),
    /// Block and inline end or start.
    LogicalCorner(bool, bool),
}
impl Side {
    pub fn logical(self) -> bool {
        matches!(
            self,
            Side::BlockStart
                | Side::BlockEnd
                | Side::InlineStart
                | Side::InlineEnd
                | Side::Block
                | Side::Inline
                | Side::LogicalCorner(..)
        )
    }
}
fn group_of(name: &'static str) -> Option<Group> {
    let some = |name, side| Some(Group { name, side });
    let sides = [
        ("block-start", Side::BlockStart),
        ("block-end", Side::BlockEnd),
        ("inline-start", Side::InlineStart),
        ("inline-end", Side::InlineEnd),
        ("top", Side::Top),
        ("right", Side::Right),
        ("bottom", Side::Bottom),
        ("left", Side::Left),
    ];
    let corner = |begin: &str, end: &str| name.strip_prefix(begin)?.strip_suffix(end);
    let round = corner("border-", "-radius").map(|c| ("radius", c));
    let bent = || corner("corner-", "-shape").map(|c| ("corner-shape", c));
    if let Some((of, corner)) = round.or_else(bent) {
        let side = match corner {
            "top-left" => Side::Corner(0),
            "top-right" => Side::Corner(1),
            "bottom-right" => Side::Corner(2),
            "bottom-left" => Side::Corner(3),
            s => Side::LogicalCorner(s.starts_with("end"), s.ends_with("end")),
        };
        return some(of, side);
    }
    for (prefix, group) in [
        ("scroll-margin-", "scroll-margin"),
        ("scroll-padding-", "scroll-padding"),
        ("margin-", "margin"),
        ("padding-", "padding"),
        ("inset-", "inset"),
        ("", "inset"),
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            if let Some(s) = sides.iter().find(|s| s.0 == rest) {
                return some(group, s.1);
            }
        }
    }
    if let Some(rest) = name.strip_prefix("border-") {
        for (side, s) in sides {
            if let Some(what) = rest.strip_prefix(side) {
                return match what {
                    "-width" => some("border-width", s),
                    "-style" => some("border-style", s),
                    "-color" => some("border-color", s),
                    _ => None,
                };
            }
        }
    }
    let axes = [
        ("width", Side::Width),
        ("height", Side::Height),
        ("block-size", Side::Block),
        ("inline-size", Side::Inline),
    ];
    for (prefix, group) in [
        ("", "size"),
        ("min-", "min-size"),
        ("max-", "max-size"),
        ("contain-intrinsic-", "contain-intrinsic"),
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            if let Some(s) = axes.iter().find(|s| s.0 == rest) {
                return some(group, s.1);
            }
        }
    }
    let two = [
        ("overflow-x", "overflow", Side::Width),
        ("overflow-y", "overflow", Side::Height),
        ("overflow-inline", "overflow", Side::Inline),
        ("overflow-block", "overflow", Side::Block),
        ("overscroll-behavior-x", "overscroll", Side::Width),
        ("overscroll-behavior-y", "overscroll", Side::Height),
        ("overscroll-behavior-inline", "overscroll", Side::Inline),
        ("overscroll-behavior-block", "overscroll", Side::Block),
    ];
    let t = two.iter().find(|t| t.0 == name)?;
    some(t.1, t.2)
}

pub fn group(long: u16) -> Option<Group> {
    TABLES.groups[long as usize]
}
/// All longhands of the group of one, physical and logical.
pub fn members(long: u16) -> &'static [u16] {
    static ALL: LazyLock<Vec<Box<[u16]>>> = LazyLock::new(|| {
        let same = |p: u16| match group(p) {
            None => [p].into(),
            Some(g) => (0..count())
                .filter(|&i| group(i).is_some_and(|x| x.name == g.name))
                .collect(),
        };
        (0..count()).map(same).collect()
    });
    &ALL[long as usize]
}
/// The longhand that a logical one stands for, by where the block and the
/// inline start.
pub fn physical(long: u16, vertical: bool, block_from_far: bool, inline_from_far: bool) -> u16 {
    let Some(g) = group(long).filter(|g| g.side.logical()) else {
        return long;
    };
    // The sides on which the block and the inline direction begin and end.
    let (bs, be) = match (vertical, block_from_far) {
        (false, _) => (Side::Top, Side::Bottom),
        (true, true) => (Side::Right, Side::Left),
        (true, false) => (Side::Left, Side::Right),
    };
    let (is, ie) = match (vertical, inline_from_far) {
        (false, false) => (Side::Left, Side::Right),
        (false, true) => (Side::Right, Side::Left),
        (true, false) => (Side::Top, Side::Bottom),
        (true, true) => (Side::Bottom, Side::Top),
    };
    let side = match g.side {
        Side::BlockStart => bs,
        Side::BlockEnd => be,
        Side::InlineStart => is,
        Side::InlineEnd => ie,
        Side::Block if vertical => Side::Width,
        Side::Block => Side::Height,
        Side::Inline if vertical => Side::Height,
        Side::Inline => Side::Width,
        Side::LogicalCorner(block_end, inline_end) => {
            let b = if block_end { be } else { bs };
            let i = if inline_end { ie } else { is };
            let has = |s| b == s || i == s;
            Side::Corner(match (has(Side::Top), has(Side::Left)) {
                (true, true) => 0,
                (true, false) => 1,
                (false, false) => 2,
                (false, true) => 3,
            })
        }
        s => s,
    };
    let want = Some(Group { name: g.name, side });
    TABLES
        .groups
        .iter()
        .position(|g| *g == want)
        .map_or(long, |i| i as u16)
}
/// The longhands that lead to the same side of a box as this one does, itself
/// among them. Asked for every length of every element, and there are only
/// eight ways to write.
pub fn same_side(long: u16, vertical: bool, block_far: bool, inline_far: bool) -> &'static [u16] {
    static ALL: [OnceLock<Vec<Box<[u16]>>>; 8] = [const { OnceLock::new() }; 8];
    let way = usize::from(vertical) | usize::from(block_far) << 1 | usize::from(inline_far) << 2;
    let all = ALL[way].get_or_init(|| {
        let side = |i| physical(i, vertical, block_far, inline_far);
        let sides: Vec<u16> = (0..count()).map(side).collect();
        let same = |p: u16| match group(p) {
            None => [p].into(),
            Some(g) => (0..count())
                .filter(|&i| group(i).is_some_and(|x| x.name == g.name))
                .filter(|&i| sides[i as usize] == sides[p as usize])
                .collect(),
        };
        (0..count()).map(same).collect()
    });
    &all[long as usize]
}

/// Finds a property by its name, in any case, or by another name it has.
pub fn find(name: &str) -> Option<Prop> {
    if let Some(p) = TABLES.names.get(name) {
        return Some(*p);
    }
    if name.bytes().any(|b| b.is_ascii_uppercase()) {
        return TABLES.names.get(&*name.to_ascii_lowercase()).copied();
    }
    None
}
/// The number of a longhand that is known to be there.
pub fn id(name: &str) -> u16 {
    match find(name) {
        Some(Prop::Long(i)) => i,
        _ => unreachable!("{name} is no longhand"),
    }
}
pub fn long(i: u16) -> &'static Long {
    &LONG[i as usize]
}
pub fn short(i: u16) -> &'static Short {
    &SHORT[i as usize]
}
pub fn longs_of(short: u16) -> &'static [u16] {
    &TABLES.longs[short as usize]
}
/// The shorthands a longhand is in, those with most longhands first.
pub fn shorts_of(long: u16) -> &'static [u16] {
    &TABLES.shorts[long as usize]
}
pub fn name(p: Prop) -> &'static str {
    match p {
        Prop::Long(i) => long(i).name,
        Prop::Short(i) => short(i).name,
    }
}
pub fn count() -> u16 {
    LONG.len() as u16
}
/// The names that breaks had when there was one for pages and one for columns.
pub const OLD_BREAKS: &[&str] = &[
    "page-break-after",
    "page-break-before",
    "page-break-inside",
    "-webkit-column-break-after",
    "-webkit-column-break-before",
    "-webkit-column-break-inside",
];
/// What `always` means under one of these. `None` for any other name.
fn always_of(name: &str) -> Option<&'static str> {
    let of = |start: &str| {
        name.get(..start.len())
            .is_some_and(|n| n.eq_ignore_ascii_case(start))
    };
    match () {
        () if of("page-break-") => Some("page"),
        () if of("-webkit-column-break-") => Some("column"),
        () => None,
    }
}
/// Words for breaks that the old names do not know.
fn is_new_break(word: &str) -> bool {
    matches!(
        &*word.to_ascii_lowercase(),
        "all" | "page" | "recto" | "verso" | "column" | "region"
    ) || word
        .get(..6)
        .is_some_and(|w| w.eq_ignore_ascii_case("avoid-"))
}
/// A value as it is said today. `None` where an old name does not know it.
pub fn from_old<'a>(name: &str, value: &'a str) -> Option<&'a str> {
    if name.eq_ignore_ascii_case("mask-composite") && !is_new_way(value) {
        return None;
    }
    let Some(always) = always_of(name) else {
        return Some(value);
    };
    match value.trim() {
        v if v.eq_ignore_ascii_case("always") => Some(always),
        v if is_new_break(v) => None,
        _ => Some(value),
    }
}
/// Whether the ways to put masks together have their names of today. The others
/// are only known under the old name of that property.
fn is_new_way(value: &str) -> bool {
    let is_old = |w: &str| {
        let w = w.trim().to_ascii_lowercase();
        w.starts_with("source-") || w == "xor"
    };
    !value.split(',').any(is_old)
}
/// The other way round, where an old name has another word for it or none.
pub fn to_old(name: &str, value: &str) -> Option<&'static str> {
    let always = always_of(name)?;
    match value {
        v if v == always => Some("always"),
        v if v == "always" || is_new_break(v) => Some(""),
        _ => None,
    }
}
/// Every name, other names included.
pub fn all_names() -> impl Iterator<Item = &'static str> {
    LONG.iter()
        .map(|l| l.name)
        .chain(SHORT.iter().map(|s| s.name))
        .chain(ALIASES.iter().map(|a| a.0))
}
/// Longhands in the order in which a computed style lists them.
pub fn sorted() -> &'static [u16] {
    static ALL: LazyLock<Vec<u16>> = LazyLock::new(|| {
        let mut all: Vec<u16> = (0..count()).collect();
        all.sort_by_key(|i| (long(*i).name.starts_with('-'), long(*i).name));
        all
    });
    &ALL
}
pub fn grammar_of(name: &str) -> Option<&'static str> {
    if let Some(e) = EXTRA.iter().find(|e| e.0 == name) {
        return Some(e.1);
    }
    match find(name)? {
        Prop::Long(i) => Some(long(i).grammar),
        Prop::Short(_) => None,
    }
}
#[cfg(test)]
pub fn all_grammars() -> impl Iterator<Item = &'static str> {
    LONG.iter()
        .map(|l| l.grammar)
        .chain(SHORT.iter().filter_map(|s| match s.how {
            How::By(g) | How::Layers(g) | How::Place(g) => Some(g),
            _ => None,
        }))
}

const LIST_STYLES: &[&str] = &[
    "disc",
    "circle",
    "square",
    "decimal",
    "decimal-leading-zero",
    "lower-roman",
    "upper-roman",
    "lower-greek",
    "lower-latin",
    "upper-latin",
    "lower-alpha",
    "upper-alpha",
    "armenian",
    "georgian",
    "disclosure-open",
    "disclosure-closed",
    "none",
    "hebrew",
    "hiragana",
    "katakana",
    "cjk-decimal",
    "cjk-ideographic",
    "trad-chinese-informal",
    "simp-chinese-informal",
    "japanese-informal",
    "japanese-formal",
];
pub fn is_list_style(low: &str) -> bool {
    !is_wide(low) && LIST_STYLES.contains(&low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_every_property_starts_as_is_something_it_takes() {
        for l in LONG {
            let out = super::super::grammar::parse(l.grammar, l.initial);
            assert_eq!(
                out.map(|o| o.text()).as_deref(),
                Some(l.initial),
                "{}",
                l.name
            );
        }
    }

    #[test]
    fn logical_names_lead_to_the_side_they_mean() {
        let to = |n, v, b, i| long(physical(id(n), v, b, i)).name;
        assert_eq!(
            to("margin-inline-start", false, false, false),
            "margin-left"
        );
        assert_eq!(
            to("margin-inline-start", false, false, true),
            "margin-right"
        );
        assert_eq!(
            to("border-block-start-width", true, true, false),
            "border-right-width"
        );
        assert_eq!(to("inline-size", true, true, false), "height");
        assert_eq!(
            to("border-end-start-radius", false, false, false),
            "border-bottom-left-radius"
        );
        assert_eq!(to("width", true, false, false), "width");
        assert_eq!(to("inset-block-end", false, false, false), "bottom");
    }

    #[test]
    fn a_shorthand_comes_before_the_shorter_ones_within_it() {
        let names: Vec<_> = shorts_of(id("border-top-width"))
            .iter()
            .map(|s| short(*s).name)
            .collect();
        assert_eq!(names, ["all", "border", "border-width", "border-top"]);
    }
}
