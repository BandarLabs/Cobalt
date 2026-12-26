//! Fixed-size, content-free evidence for a refused visual parse.
//! Counts are occurrences, not unique defects, tests or compatibility scores.

/// Elements whose UA defaults this engine neither models nor can check against an author
/// declaration. The ext-selectors audit refuses the page for each one, and the refusal is counted
/// against the element name so the number is attributable. Keep this list the single source: the
/// audit matches it, and the tally is keyed by these literals, so a tag cannot be refused without
/// being named.
pub const UNMODELLED_DEFAULT_TAGS: [&str; 35] = [
    "pre", "sub", "sup", "button", "textarea", "select", "details", "summary", "fieldset",
    "legend", "center", "table", "caption", "colgroup", "col", "thead", "tbody", "tfoot", "tr",
    "th", "td", "hr", "input", "iframe", "ruby", "rt", "q", "img", "svg", "video", "audio",
    "canvas", "object", "embed", "hgroup",
];

/// The `&'static str` from `UNMODELLED_DEFAULT_TAGS` that names `tag`, so the tally key is the
/// static literal rather than the node's own string.
#[must_use]
pub fn unmodelled_default_tag(tag: &str) -> Option<&'static str> {
    UNMODELLED_DEFAULT_TAGS
        .iter()
        .find(|name| **name == tag)
        .copied()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum RefusalReason {
    InputBytes,
    /// The page has more nodes than `Limits::max_nodes`, or, for the page view, nests them deeper
    /// than `dom::MAX_PAGE_DEPTH`. Either way it was not taken in whole.
    DomNodes,
    DroppedAttributes,
    DroppedText,
    Encoding,
    Quirks,
    MissingStylesheet,
    StylesheetCount,
    StylesheetMedia,
    StylesheetEncoding,
    CssScanBudget,
    CssMalformed,
    CssAtRule,
    CssCondition,
    CssSelector,
    CssSelectorGroup,
    CssDeclaration,
    ExpandedRules,
    MatchWork,
    MatchedDeclarations,
    InlineDeclarations,
    RetainedNodes,
    ComputedValue,
    /// NEW supply-budget gate: summed decoded supplied-sheet bytes over
    /// `SupplyBudget::max_aggregate_bytes`. Never recorded under CANONICAL.
    SupplyAggregate,
    /// A `data:text/css` stylesheet a page supplies inline is over
    /// `data_stylesheet::MAX_DATA_SHEET_BYTES`. Its own limit, not the attribute cap's.
    DataSheetBytes,
    /// An element whose UA default this engine does not model and cannot check against an author
    /// declaration (see `UNMODELLED_DEFAULT_TAGS`). The page is refused, and the per-element tally
    /// says which defaults are worth modelling next. This is not a declaration problem: no CSS
    /// declaration is wrong, and `CssDeclaration` used to claim otherwise for these elements.
    UnmodelledElementDefault,
}
impl RefusalReason {
    pub const ALL: [Self; 26] = [
        Self::InputBytes,
        Self::DomNodes,
        Self::DroppedAttributes,
        Self::DroppedText,
        Self::Encoding,
        Self::Quirks,
        Self::MissingStylesheet,
        Self::StylesheetCount,
        Self::StylesheetMedia,
        Self::StylesheetEncoding,
        Self::CssScanBudget,
        Self::CssMalformed,
        Self::CssAtRule,
        Self::CssCondition,
        Self::CssSelector,
        Self::CssSelectorGroup,
        Self::CssDeclaration,
        Self::ExpandedRules,
        Self::MatchWork,
        Self::MatchedDeclarations,
        Self::InlineDeclarations,
        Self::RetainedNodes,
        Self::ComputedValue,
        Self::SupplyAggregate,
        Self::DataSheetBytes,
        Self::UnmodelledElementDefault,
    ];
}

/// How trustworthy a render is. The single boolean this replaces could not express the difference
/// between "we never saw the whole document" and "we saw it and our modelling fell short", which is
/// why the same question kept being re-answered in opposite directions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub enum RenderStatus {
    /// Nothing was refused.
    #[default]
    Complete,
    /// The whole document was seen and our modelling fell short somewhere. The page renders and
    /// every category is counted, so the degree of approximation is visible and attributable.
    Approximate,
    /// We never saw the whole input. The painter refuses, because a cut-off page presented as a
    /// whole one is a false green.
    Incomplete,
}

impl RefusalReason {
    /// The state each reason produces, in `ALL` order. A new reason cannot be added without
    /// choosing a state: `every_reason_has_a_state` pins the length against the variant count.
    ///
    /// INCOMPLETE is about the INPUT, never about us: only a document we did not fully see belongs
    /// there. Everything else is a modelling shortfall on a document we did see.
    pub const STATES: [RenderStatus; 26] = [
        RenderStatus::Incomplete,  // InputBytes: the document was cut off
        RenderStatus::Incomplete, // DomNodes: the node cap stopped the parse, or the depth cap the styling
        RenderStatus::Approximate, // DroppedAttributes
        RenderStatus::Approximate, // DroppedText
        RenderStatus::Incomplete, // Encoding: the bytes could not be verified
        RenderStatus::Approximate, // Quirks
        RenderStatus::Approximate, // MissingStylesheet
        RenderStatus::Approximate, // StylesheetCount
        RenderStatus::Approximate, // StylesheetMedia
        RenderStatus::Approximate, // StylesheetEncoding
        RenderStatus::Approximate, // CssScanBudget
        RenderStatus::Approximate, // CssMalformed
        RenderStatus::Approximate, // CssAtRule
        RenderStatus::Approximate, // CssCondition
        RenderStatus::Approximate, // CssSelector
        RenderStatus::Approximate, // CssSelectorGroup
        RenderStatus::Approximate, // CssDeclaration
        RenderStatus::Approximate, // ExpandedRules
        RenderStatus::Approximate, // MatchWork
        RenderStatus::Approximate, // MatchedDeclarations
        RenderStatus::Approximate, // InlineDeclarations
        RenderStatus::Approximate, // RetainedNodes
        RenderStatus::Approximate, // ComputedValue
        RenderStatus::Approximate, // SupplyAggregate
        RenderStatus::Approximate, // DataSheetBytes
        RenderStatus::Approximate, // UnmodelledElementDefault
    ];

    #[must_use]
    pub const fn state(self) -> RenderStatus {
        Self::STATES[self as usize]
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StyleDiagnostics {
    first: Option<RefusalReason>,
    counts: [usize; 26],
    /// Original byte length, including any unread tail.
    pub input_bytes: usize,
    /// DOM nodes created from the consumed prefix. Not necessarily complete.
    pub dom_nodes: usize,
    /// Style nodes retained before refusal. Not a faithful styled-DOM claim.
    pub retained_nodes: usize,
    pub dropped_attributes: usize,
    pub inert_data_attributes: usize,
    pub dropped_text: bool,
    /// Bytes of oversize `data:text/css` link hrefs retained under an opt-in or measurement cap.
    pub retained_inline_sheet_href_bytes: usize,
    /// Bytes of oversize resource-reference attribute values (img[src],
    /// non-data:text/css link[href]) kept under the Barrier-B per-parse budget.
    pub retained_resource_attr_bytes: usize,
    /// Selector/property pairs retained, not unique selectors or CSS rules.
    pub expanded_declarations: usize,
    pub match_attempts: usize,
    /// A RESOURCE bound was reached, not a correctness one. The page stays measurable: this is a
    /// signal for diagnostics and device budgeting, and it must never be read as "unsupported".
    pub resource_limited: bool,
    /// Declarations whose `var()` could not be resolved and were therefore made invalid at
    /// computed-value time (CSS Custom Properties Level 1). NOT a page refusal: the property
    /// behaves as `unset` and the page still renders. Counted explicitly so the path is visible in
    /// the evidence instead of arriving as a page that quietly became supported.
    pub unresolved_var_invalidated_declarations: usize,
    /// Attribute values dropped as provably inert (an unreferenced `data-*` value). Counted, not a
    /// status change: nothing that affects the render was lost, and the count still answers "what
    /// did you throw away".
    pub inert_attribute_drops: usize,
    /// Which unmodelled element defaults were refused and how often, keyed by element name from
    /// `UNMODELLED_DEFAULT_TAGS` (a fixed 35-element list, so the map is bounded and carries no
    /// element content). One undifferentiated total would say a page is approximate without saying
    /// what to model next; this says "324 sup, 70 tr, 59 td, 29 img".
    pub unmodelled_element_defaults: std::collections::BTreeMap<&'static str, usize>,
}
impl StyleDiagnostics {
    /// Derived, never stored: the worst state any recorded reason implies. Because it is derived,
    /// nothing can clear it by assigning to a flag.
    #[must_use]
    pub fn status(&self) -> RenderStatus {
        let mut worst = RenderStatus::Complete;
        for reason in RefusalReason::ALL {
            if self.count(reason) > 0 && reason.state() > worst {
                worst = reason.state();
            }
        }
        worst
    }

    /// The categories that make a page APPROXIMATE, with their counts, so a caller can see why
    /// rather than only that. Empty on a COMPLETE page.
    #[must_use]
    pub fn approximation_counts(&self) -> Vec<(RefusalReason, usize)> {
        RefusalReason::ALL
            .iter()
            .filter(|reason| reason.state() == RenderStatus::Approximate)
            .filter_map(|reason| {
                let count = self.count(*reason);
                (count > 0).then_some((*reason, count))
            })
            .collect()
    }

    #[must_use]
    pub const fn first_reason(&self) -> Option<RefusalReason> {
        self.first
    }
    #[must_use]
    pub const fn count(&self, reason: RefusalReason) -> usize {
        self.counts[reason as usize]
    }
    /// Record an unmodelled element default and count it against that element, so the refusal is
    /// attributable without reading a log.
    pub(crate) fn record_unmodelled_element_default(&mut self, tag: &'static str) {
        self.record(RefusalReason::UnmodelledElementDefault);
        let count = self.unmodelled_element_defaults.entry(tag).or_insert(0);
        *count = count.saturating_add(1);
    }
    /// The unmodelled element defaults, most frequent first: a sorted list of which UA defaults are
    /// worth modelling next.
    #[must_use]
    pub fn unmodelled_element_default_counts(&self) -> Vec<(&'static str, usize)> {
        let mut counts: Vec<(&'static str, usize)> = self
            .unmodelled_element_defaults
            .iter()
            .map(|(tag, count)| (*tag, *count))
            .collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        counts
    }
    pub(crate) fn record(&mut self, reason: RefusalReason) {
        self.first.get_or_insert(reason);
        self.counts[reason as usize] = self.counts[reason as usize].saturating_add(1);
    }
    // Input/DOM evidence precedes stylesheet/style evidence in the public
    // pipeline even though the parser finishes the retained arena first.
    pub(crate) fn prepend(&mut self, earlier: &Self) {
        self.first = earlier.first.or(self.first);
        for (count, extra) in self.counts.iter_mut().zip(earlier.counts) {
            *count = count.saturating_add(extra);
        }
        self.input_bytes = earlier.input_bytes;
        self.dom_nodes = earlier.dom_nodes;
        self.dropped_attributes = earlier.dropped_attributes;
        self.inert_data_attributes = earlier.inert_data_attributes;
        self.dropped_text = earlier.dropped_text;
        self.retained_inline_sheet_href_bytes = earlier.retained_inline_sheet_href_bytes;
        self.retained_resource_attr_bytes = earlier.retained_resource_attr_bytes;
        self.unresolved_var_invalidated_declarations = self
            .unresolved_var_invalidated_declarations
            .saturating_add(earlier.unresolved_var_invalidated_declarations);
        for (tag, count) in &earlier.unmodelled_element_defaults {
            let entry = self.unmodelled_element_defaults.entry(tag).or_insert(0);
            *entry = entry.saturating_add(*count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn occurrence_counters_saturate_and_first_follows_pipeline() {
        let mut css = StyleDiagnostics::default();
        css.record(RefusalReason::MissingStylesheet);
        css.counts[RefusalReason::MissingStylesheet as usize] = usize::MAX;
        css.record(RefusalReason::MissingStylesheet);
        assert_eq!(css.count(RefusalReason::MissingStylesheet), usize::MAX);
        let mut dom = StyleDiagnostics::default();
        dom.record(RefusalReason::DroppedAttributes);
        dom.dropped_attributes = 16;
        css.prepend(&dom);
        assert_eq!(css.first_reason(), Some(RefusalReason::DroppedAttributes));
        assert_eq!(css.count(RefusalReason::DroppedAttributes), 1);
        assert_eq!(css.dropped_attributes, 16);
        assert_eq!(css.count(RefusalReason::MissingStylesheet), usize::MAX);
    }
}

#[cfg(test)]
mod render_status_tests {
    use super::*;

    /// A reason added without a state would shift this length and fail here rather than silently
    /// defaulting to COMPLETE.
    #[test]
    fn every_reason_has_a_state() {
        assert_eq!(RefusalReason::STATES.len(), RefusalReason::ALL.len());
        for (index, reason) in RefusalReason::ALL.iter().enumerate() {
            assert_eq!(
                *reason as usize, index,
                "ALL order must match the state table"
            );
        }
    }

    /// The line is about the input: a document we did not fully see is INCOMPLETE, and everything
    /// we did see is at worst APPROXIMATE. If this ever grows, the new reason needs a decision.
    #[test]
    fn only_missing_input_is_incomplete() {
        let incomplete: Vec<_> = RefusalReason::ALL
            .iter()
            .filter(|reason| reason.state() == RenderStatus::Incomplete)
            .collect();
        assert_eq!(
            incomplete,
            vec![
                &RefusalReason::InputBytes,
                &RefusalReason::DomNodes,
                &RefusalReason::Encoding
            ]
        );
    }

    #[test]
    fn status_is_derived_from_the_counts() {
        let mut clean = StyleDiagnostics::default();
        assert_eq!(clean.status(), RenderStatus::Complete);
        assert!(clean.approximation_counts().is_empty());

        clean.record(RefusalReason::CssSelector);
        assert_eq!(clean.status(), RenderStatus::Approximate);
        assert_eq!(
            clean.approximation_counts(),
            vec![(RefusalReason::CssSelector, 1)]
        );

        clean.record(RefusalReason::InputBytes);
        assert_eq!(clean.status(), RenderStatus::Incomplete, "worst wins");
    }
}
