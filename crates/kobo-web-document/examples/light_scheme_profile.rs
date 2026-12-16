//! MEASUREMENT ONLY: 8-sheet supply with `MediaContext` 1072 wide: legacy (no scheme) vs host-asserted light scheme.
use kobo_web_document::{
    parse_style_tree_with_supply, style_diagnostics::RefusalReason, Limits, MediaContext,
    SupplyBudget,
};
fn main() {
    let max = SupplyBudget::CANONICAL.max_sheet_bytes;
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).unwrap();
        println!("== {}", path.rsplit('/').next().unwrap());
        for (name, ctx) in [
            ("ctx1072 legacy", MediaContext::new(1072)),
            (
                "ctx1072 light",
                MediaContext::new(1072).map(MediaContext::with_light_scheme),
            ),
        ] {
            let b = SupplyBudget {
                max_linked_sheets: 8,
                max_sheet_bytes: max,
                max_aggregate_bytes: 8 * max,
            };
            let t = parse_style_tree_with_supply(&bytes, &[], &Limits::DEFAULT, ctx, b);
            let counts: Vec<String> = RefusalReason::ALL
                .iter()
                .filter(|r| t.diagnostics.count(**r) > 0)
                .map(|r| format!("{r:?}={}", t.diagnostics.count(*r)))
                .collect();
            println!(
                "  {name}: unsupported={} truncated={} first={:?} [{}]",
                t.unsupported,
                t.truncated,
                t.diagnostics.first_reason(),
                counts.join(", ")
            );
        }
    }
}
