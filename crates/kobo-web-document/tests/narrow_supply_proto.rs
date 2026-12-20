//! Prototype tests for the narrow candidate, which shipped: only `link[href^="data:text/css"]` is
//! exempt from the attribute cap. The exemption is unconditional now, so the per-href and
//! per-document DOM caps these cases were written around no longer exist; what is left to measure
//! is the sheet's own size limit, the supply budget and the decoder.
use kobo_web_document::{
    measure, parse_style_tree_with_supply, style_diagnostics::RefusalReason as R, Limits,
    SupplyBudget,
};
use std::sync::{atomic::Ordering, Mutex};
static SERIAL: Mutex<()> = Mutex::new(()); // the toggles are process-global statics

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}
fn css_of(len: usize) -> Vec<u8> {
    // valid, supported CSS padded with comments to ~len bytes
    let mut s = String::from("p{margin-top:8px}");
    while s.len() < len {
        s.push_str("/* pad pad pad pad pad pad pad pad */");
    }
    s.into_bytes()
}
fn page(links: &[(String, Option<&str>)], extra: &str) -> Vec<u8> {
    let mut h = String::from("<!doctype html><html><head>");
    for (href, media) in links {
        h.push_str(&format!(
            "<link rel=stylesheet href=\"{href}\"{}>",
            media.map(|m| format!(" media=\"{m}\"")).unwrap_or_default()
        ));
    }
    h.push_str(&format!("</head><body><p>text</p>{extra}</body></html>"));
    h.into_bytes()
}
/// The shared guard, recovering from poisoning: one test panicking must not turn every other test
/// in this file into a phantom failure, because the failure count is how we know where we are.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
fn run(html: &[u8], sheet_max: usize, sheets: usize, agg: usize) -> (bool, Vec<(R, usize)>) {
    measure::EXEMPT_CAP.store(0, Ordering::Relaxed);
    // `agg` is the aggregate supply budget, the one the parser actually reads
    // (`SupplyBudget::max_aggregate_bytes`). It used to be wired to a DOM-side global that capped
    // data: hrefs by dropping the attribute, which is why these cases used to refuse through
    // DroppedAttributes instead of the aggregate gate. That global is gone with the cap.
    let aggregate = if agg == 0 { sheets * sheet_max } else { agg };
    let b = SupplyBudget {
        max_linked_sheets: sheets,
        max_sheet_bytes: sheet_max,
        max_aggregate_bytes: aggregate,
    };
    let t = parse_style_tree_with_supply(html, &[], &Limits::DEFAULT, None, b);
    (
        t.unsupported,
        R::ALL
            .iter()
            .filter(|r| t.diagnostics.count(**r) > 0)
            .map(|r| (*r, t.diagnostics.count(*r)))
            .collect(),
    )
}
fn data(css: &[u8]) -> String {
    format!("data:text/css;base64,{}", b64(css))
}

#[test]
fn a_large_sheet_href_is_retained_and_the_sheets_own_limit_decides() {
    let _g = serial();
    // This was the "off by default" half of a measurement pair: the href was dropped by the
    // attribute cap unless a toggle exempted it. The exemption is unconditional now, so the only
    // thing that can refuse a data-URI sheet is the sheet's own size limit.
    let h = page(&[(data(&css_of(6000)), None)], "");
    let (unsupported, reasons) = run(&h, 262_144, 2, 0);
    assert!(
        !unsupported,
        "a 6000-byte sheet is inside the sheet limit: {reasons:?}"
    );
    assert!(reasons.is_empty(), "{reasons:?}");
    let over = page(&[(data(&css_of(70_000)), None)], "");
    let (unsupported, reasons) = run(&over, 262_144, 2, 0);
    assert!(unsupported);
    assert!(reasons.contains(&(R::DataSheetBytes, 1)), "{reasons:?}");
    assert!(
        !reasons.iter().any(|(r, _)| *r == R::DroppedAttributes),
        "an oversize sheet is not an attribute loss: {reasons:?}"
    );
}
#[test]
fn narrow_on_a_large_valid_sheet_is_retained_decoded_and_clean() {
    let _g = serial();
    let h = page(&[(data(&css_of(6000)), None)], "");
    let (unsupported, reasons) = run(&h, 262_144, 2, 0);
    assert!(!unsupported, "{reasons:?}");
    assert!(reasons.is_empty(), "{reasons:?}");
}
#[test]
fn narrow_does_not_exempt_other_data_urls() {
    let _g = serial();
    // Over the ordinary 64 KiB attribute cap: that cap is the only thing that drops a non-stylesheet
    // data: value now, and the stylesheet href beside it is exempt from it.
    let big = "x".repeat(70_000);
    // a non-CSS data: link href and an image data: src stay over-cap drops
    let h = page(
        &[(format!("data:text/html;base64,{big}"), None)],
        &format!("<img src=\"data:image/png;base64,{big}\">"),
    );
    let (_, reasons) = run(&h, 262_144, 2, 0);
    assert!(
        reasons.contains(&(R::DroppedAttributes, 1)),
        "both are dropped as one loss record: {reasons:?}"
    );
    let h2 = page(
        &[(data(&css_of(6000)), None)],
        &format!("<img src=\"data:image/png;base64,{big}\">"),
    );
    let (_, r2) = run(&h2, 262_144, 2, 0);
    assert!(
        r2.contains(&(R::DroppedAttributes, 1)),
        "image src still dropped even though the sheet is kept: {r2:?}"
    );
}
#[test]
fn aggregate_cap_refuses_the_excess_sheet_not_silently() {
    let _g = serial();
    // The aggregate is summed DECODED sheet bytes now, not retained href bytes: the href is never
    // dropped, so the second sheet is refused by the aggregate gate and nothing is lost from the DOM.
    let one = data(&css_of(6000));
    let h = page(&[(one.clone(), None), (one.clone(), None)], "");
    let (unsupported, reasons) = run(&h, 262_144, 8, 7000); // room for exactly one sheet's bytes
    assert!(unsupported);
    assert!(reasons.contains(&(R::SupplyAggregate, 1)), "{reasons:?}");
    assert!(
        !reasons.iter().any(|(r, _)| *r == R::DroppedAttributes),
        "the excess sheet is refused, not dropped as an attribute: {reasons:?}"
    );
}
#[test]
fn per_sheet_budget_refuses_and_the_href_is_never_dropped() {
    let _g = serial();
    let h = page(&[(data(&css_of(6000)), None)], "");
    // The per-href cap is gone with the toggle that carried it, and the decoder owns the encoded
    // bound, so an href of any size is retained and the per-sheet budget is what refuses.
    let (u, r) = run(&h, 4000, 2, 0);
    assert!(u && r.contains(&(R::DataSheetBytes, 1)), "{r:?}");
    assert!(!r.iter().any(|(k, _)| *k == R::DroppedAttributes), "{r:?}");
}
#[test]
fn sheet_count_ceiling_refuses_the_extra_sheet() {
    let _g = serial();
    let s = data(&css_of(3000));
    let h = page(
        &[(s.clone(), None), (s.clone(), None), (s.clone(), None)],
        "",
    );
    let (u, r) = run(&h, 262_144, 2, 1 << 22);
    assert!(u && r.contains(&(R::StylesheetCount, 1)), "{r:?}");
}
#[test]
fn bad_payloads_and_dark_media_refuse() {
    let _g = serial();
    // invalid UTF-8 payload (0xFF) padded over the cap
    let mut bad = css_of(3000);
    bad.push(0xFF);
    let h = page(&[(data(&bad), None)], "");
    let (u, r) = run(&h, 262_144, 2, 0);
    assert!(u && !r.is_empty(), "{r:?}");
    // invalid base64 length
    let h = page(
        &[(
            format!("data:text/css;base64,{}A", b64(&css_of(3000))),
            None,
        )],
        "",
    );
    let (u, r) = run(&h, 262_144, 2, 0);
    assert!(u && !r.is_empty(), "{r:?}");
    // a dark-scheme sheet is refused (not applied, not silently skipped)
    let h = page(
        &[(data(&css_of(3000)), Some("(prefers-color-scheme: dark)"))],
        "",
    );
    let (u, r) = run(&h, 262_144, 2, 0);
    assert!(u && r.contains(&(R::StylesheetMedia, 1)), "{r:?}");
}

fn mt(html: &[u8]) -> (bool, String) {
    measure::EXEMPT_CAP.store(0, Ordering::Relaxed);
    let b = SupplyBudget {
        max_linked_sheets: 2,
        max_sheet_bytes: 262_144,
        max_aggregate_bytes: 2 * 262_144,
    };
    let t = parse_style_tree_with_supply(html, &[], &Limits::DEFAULT, None, b);
    let n = t.nodes.iter().find(|n| n.tag == "p");
    (
        t.unsupported,
        n.map_or_else(|| "NO_P".into(), |n| format!("{:?}", n.style.margin_top)),
    )
}
fn big(decl: &str) -> Vec<u8> {
    // >2048 B encoded so the cap exemption is exercised
    let mut s = format!("p{{{decl}}}");
    while s.len() < 4000 {
        s.push_str("/* pad pad pad pad pad pad pad pad */");
    }
    s.into_bytes()
}
fn page2(order: &str, link: &str, style: &str) -> Vec<u8> {
    let l = format!("<link rel=stylesheet href=\"{link}\">");
    let st = format!("<style>{style}</style>");
    let head = if order == "ls" {
        format!("{l}{st}")
    } else {
        format!("{st}{l}")
    };
    format!("<!doctype html><html><head>{head}</head><body><p>text</p></body></html>").into_bytes()
}
#[test]
fn cascade_link_then_style_later_wins() {
    let _g = serial();
    let r = mt(&page2(
        "ls",
        &data(&big("margin-top:8px")),
        "p{margin-top:16px}",
    ));
    assert_eq!(r, (false, "Px(16)".into()), "{r:?}");
}
#[test]
fn cascade_style_then_link_later_wins() {
    let _g = serial();
    let r = mt(&page2(
        "sl",
        &data(&big("margin-top:8px")),
        "p{margin-top:16px}",
    ));
    assert_eq!(r, (false, "Px(8)".into()), "{r:?}");
}
#[test]
fn cascade_specificity_beats_order_and_important_beats_both() {
    let _g = serial();
    let r = mt(&page2(
        "sl",
        &data(&big("margin-top:8px")),
        "html p{margin-top:16px}",
    ));
    assert_eq!(r, (false, "Px(16)".into()), "specificity {r:?}");
    let r = mt(&page2(
        "ls",
        &data(&big("margin-top:8px!important")),
        "html p{margin-top:16px}",
    ));
    assert_eq!(r, (false, "Px(8)".into()), "important {r:?}");
}
#[test]
fn link_then_style_document_order_both_retained_clean() {
    let _g = serial();
    let mut h = page(&[(data(&css_of(6000)), None)], "");
    let s = String::from_utf8(h.clone())
        .unwrap()
        .replace("</head>", "<style>p{margin-top:16px}</style></head>");
    h = s.into_bytes();
    let (unsupported, reasons) = run(&h, 262_144, 2, 0);
    assert!(!unsupported, "{reasons:?}");
}
