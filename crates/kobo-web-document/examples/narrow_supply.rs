//! MEASUREMENT ONLY (isolated): a stylesheet `SupplyBudget` over a page whose data-URI sheets are
//! exempt from the attribute cap unconditionally, so only the sheet's own limits decide.
use kobo_web_document::{
    parse_style_tree_with_supply, style_diagnostics::RefusalReason, Limits, SupplyBudget,
};
fn main() {
    let max = SupplyBudget::CANONICAL.max_sheet_bytes;
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).unwrap();
        println!("== {}", path.rsplit('/').next().unwrap());
        for (name, sheets) in [
            ("canonical 2 sheets", 2usize),
            ("8 sheets", 8),
            ("32 sheets", 32),
        ] {
            let b = SupplyBudget {
                max_linked_sheets: sheets,
                max_sheet_bytes: max,
                max_aggregate_bytes: sheets * max,
            };
            let t = parse_style_tree_with_supply(&bytes, &[], &Limits::DEFAULT, None, b);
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
