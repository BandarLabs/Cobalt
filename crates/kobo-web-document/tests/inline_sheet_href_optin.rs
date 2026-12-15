//! The opt-in candidate these cases were written to measure has shipped: an oversize
//! `link[href^=data:text/css]` is retained on every entry so the engine's own strict decoder is the
//! authority, and all other drops are unchanged. Where a case used to assert that the plain entry
//! dropped the href, it now asserts the two entries agree.
use kobo_web_document::{
    parse_style_tree_with_inline_sheets as optin, parse_style_tree_with_supply as plain,
    style_diagnostics::RefusalReason as R, style_tree::StyleTree, Limits, SupplyBudget,
};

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
/// Valid CSS padded with comments to about `len` decoded bytes.
fn css(len: usize, rule: &str) -> Vec<u8> {
    let mut s = String::from(rule);
    while s.len() < len {
        s.push(' ');
    }
    s.into_bytes()
}
fn href(len: usize, rule: &str) -> String {
    format!("data:text/css;base64,{}", b64(&css(len, rule)))
}
fn budget(max: usize, sheets: usize) -> SupplyBudget {
    SupplyBudget {
        max_linked_sheets: sheets,
        max_sheet_bytes: max,
        max_aggregate_bytes: sheets * max,
    }
}
fn count(t: &StyleTree, r: R) -> usize {
    t.diagnostics.count(r)
}
fn page(head: &str) -> Vec<u8> {
    format!("<!doctype html><html><head>{head}</head><body><p>text</p></body></html>").into_bytes()
}
fn margin_top(t: &StyleTree) -> u32 {
    let n = t.nodes.iter().find(|n| n.tag == "p").unwrap();
    format!("{:?}", n.style.margin_top)
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap_or(0)
}
fn reasons(t: &StyleTree) -> Vec<(R, usize)> {
    R::ALL
        .iter()
        .filter(|r| count(t, **r) > 0)
        .map(|r| (*r, count(t, *r)))
        .collect()
}

#[test]
fn an_oversize_sheet_href_is_retained_by_both_entries_and_the_decoder_applies_it() {
    let h = href(6000, "p{margin-top:7px}");
    assert!(
        h.len() > 2048,
        "over the 2048-byte attribute cap these cases were written against"
    );
    let html = page(&format!("<link rel=stylesheet href=\"{h}\">"));
    let b = budget(8192, 2);
    let off = plain(&html, &[], &Limits::DEFAULT, None, b);
    let on = optin(&html, &[], &Limits::DEFAULT, None, b);
    for (name, t) in [("plain", &off), ("optin", &on)] {
        assert_eq!(
            count(t, R::DroppedAttributes),
            0,
            "{name}: the href is retained, not dropped"
        );
        assert!(!t.unsupported, "{name}: {:?}", reasons(t));
        assert_eq!(
            margin_top(t),
            7,
            "{name}: engine decoded and applied the sheet"
        );
        assert_eq!(
            t.diagnostics.retained_inline_sheet_href_bytes,
            h.len(),
            "{name}"
        );
    }
}

#[test]
fn the_decoder_owns_the_encoded_bound_and_no_sheet_href_is_dropped() {
    let max = 3000usize;
    let cap = 4 * max.div_ceil(3) + 5 + 64 + 1;
    let b = budget(max, 2);
    // At the decoder's encoded bound the payload is not valid base64 and decodes over the per-sheet
    // budget: the DECODER refuses it on the sheet's own limit, and the href is not an attribute loss.
    let at = format!("data:text/css;base64,{}", "A".repeat(cap - 21));
    assert_eq!(at.len(), cap);
    let t = optin(
        &page(&format!("<link rel=stylesheet href=\"{at}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(count(&t, R::DroppedAttributes), 0);
    assert_eq!(count(&t, R::DataSheetBytes), 1, "{:?}", reasons(&t));
    assert!(t.unsupported);
    // One byte over the encoded bound: still retained whole, still the decoder's refusal.
    let over = format!("{at}A");
    let t = optin(
        &page(&format!("<link rel=stylesheet href=\"{over}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(count(&t, R::DroppedAttributes), 0);
    assert_eq!(count(&t, R::DataSheetBytes), 1, "{:?}", reasons(&t));
    // Decoded size above the sheet budget but within the encoded bound: same reason.
    let big = href(max + 30, "p{margin-top:3px}");
    assert!(big.len() <= cap);
    let t = optin(
        &page(&format!("<link rel=stylesheet href=\"{big}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(count(&t, R::DroppedAttributes), 0);
    assert_eq!(count(&t, R::DataSheetBytes), 1, "{:?}", reasons(&t));
}

#[test]
#[expect(clippy::too_many_lines)]
fn other_attributes_and_elements_still_drop_and_count() {
    let h = href(6000, "p{margin-top:7px}");
    let b = budget(8192, 2);
    // Attributes outside the Barrier-B classes still drop and taint, but only over the ordinary
    // 64 KiB attribute cap: at 6000 bytes they were oversize only under the old 2048 cap.
    let over_cap = "x".repeat(70_000);
    for head in [
        format!("<link rel=stylesheet src=\"{over_cap}\">"),
        format!("<link rel=stylesheet data-x=\"{over_cap}\">"),
        format!("<meta content=\"{over_cap}\">"),
    ] {
        let t = optin(&page(&head), &[], &Limits::DEFAULT, None, b);
        assert!(count(&t, R::DroppedAttributes) >= 1, "{}", &head[..40]);
    }
    // Barrier-B: non-data:text/css link[href] is now RETAINED in full.
    // rel=stylesheet + retained data:image href: the decoder refuses it as a
    // sheet (page unsupported) but nothing is dropped.
    let t = optin(
        &page(&format!(
            "<link rel=stylesheet href=\"data:image/png;base64,{}\">",
            "A".repeat(6000)
        )),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(
        t.diagnostics.dropped_attributes,
        0,
        "data:image href retained: {:?}",
        reasons(&t)
    );
    assert!(t.unsupported, "decoder still refuses a non-CSS data sheet");
    // rel=stylesheet + retained long http href: the link classifier claims it;
    // with no host sheet supplied the handshake refuses via StylesheetCount,
    // never DroppedAttributes (Barrier-B pin: refusal reason moves, taint stays).
    let t = optin(
        &page(&format!(
            "<link rel=stylesheet href=\"https://example.test/{}\">",
            "a".repeat(6000)
        )),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(
        t.diagnostics.dropped_attributes,
        0,
        "http href retained: {:?}",
        reasons(&t)
    );
    // The classifier claims the retained href; with no host sheet supplied the
    // census is incomplete (claimed=None, same as the existing count-refusal
    // path) and the refusal reason is MissingStylesheet, never DroppedAttributes.
    assert_eq!(t.host_sheets_claimed, None);
    assert_eq!(count(&t, R::MissingStylesheet), 1, "{:?}", reasons(&t));
    assert!(t.unsupported);
    // Claimed-counter pin: the same retained long http href with the sheet
    // SUPPLIED claims exactly one host sheet and stays supported.
    let t = optin(
        &page(&format!(
            "<link rel=stylesheet href=\"https://example.test/{}\"><p>x</p>",
            "a".repeat(6000)
        )),
        &["p{margin-top:7px}".as_bytes().to_vec()],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(t.host_sheets_claimed, Some(1), "{:?}", reasons(&t));
    assert_eq!(
        (
            t.diagnostics.dropped_attributes,
            t.unsupported,
            margin_top(&t)
        ),
        (0, false, 7),
        "{:?}",
        reasons(&t)
    );
    // Over the ordinary 64 KiB attribute cap, which is what the resource budget answers for.
    let over_cap = "A".repeat(70_000);
    let body = format!(
        "<!doctype html><p>x</p><a href=\"data:text/html;base64,{over_cap}\">l</a><img src=\"data:image/png;base64,{over_cap}\">"
    )
    .into_bytes();
    let tb = optin(&body, &[], &Limits::DEFAULT, None, b);
    // Barrier-B: img[src] is retained by the resource budget; only the deferred a[href] still drops.
    assert_eq!(
        count(&tb, R::DroppedAttributes),
        1,
        "a[href] dropped: {:?} attrs={}",
        reasons(&tb),
        tb.diagnostics.dropped_attributes
    );
    assert_eq!(tb.diagnostics.dropped_attributes, 1);
    assert_eq!(
        tb.diagnostics.retained_resource_attr_bytes,
        over_cap.len() + "data:image/png;base64,".len(),
        "img[src] retained in full"
    );
    // 33rd attribute on an otherwise exempt link is still dropped.
    let attrs: String = (0..32).fold(String::new(), |mut output, i| {
        use std::fmt::Write as _;
        write!(output, " data-{i}=1").unwrap();
        output
    });
    let t = optin(
        &page(&format!("<link{attrs} rel=stylesheet href=\"{h}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(
        t.diagnostics.dropped_attributes,
        2,
        "rel and href are attributes 33 and 34: {:?}",
        reasons(&t)
    );
}

#[test]
fn aggregate_is_per_parse_and_third_sheet_still_refuses() {
    let max = 3000;
    let b = budget(max, 2);
    let hs: Vec<String> = (0..3)
        .map(|i| href(2500, &format!("p{{margin-top:{}px}}", i + 1)))
        .collect();
    let head: String = hs.iter().fold(String::new(), |mut output, h| {
        use std::fmt::Write as _;
        write!(output, "<link rel=stylesheet href=\"{h}\">").unwrap();
        output
    });
    let t = optin(&page(&head), &[], &Limits::DEFAULT, None, b);
    assert!(t.unsupported);
    // The third sheet is past the COUNT ceiling, which is what refuses it; the aggregate is a
    // separate gate and cannot be reached from here while the ceiling is two.
    assert_eq!(count(&t, R::StylesheetCount), 1, "{:?}", reasons(&t));
    assert_eq!(count(&t, R::DroppedAttributes), 0, "{:?}", reasons(&t));
    // The aggregate gate, on its own: two sheets inside the ceiling whose decoded bytes together
    // exceed `max_aggregate_bytes`.
    let tight = SupplyBudget {
        max_sheet_bytes: max,
        max_aggregate_bytes: 4000,
        max_linked_sheets: 2,
    };
    let two: String = hs[..2].iter().fold(String::new(), |mut output, h| {
        use std::fmt::Write as _;
        write!(output, "<link rel=stylesheet href=\"{h}\">").unwrap();
        output
    });
    let t = optin(&page(&two), &[], &Limits::DEFAULT, None, tight);
    assert_eq!(count(&t, R::SupplyAggregate), 1, "{:?}", reasons(&t));
    assert_eq!(count(&t, R::DroppedAttributes), 0, "{:?}", reasons(&t));
    // A second parse starts from zero (no process-global state).
    let t2 = optin(
        &page(&format!("<link rel=stylesheet href=\"{}\">", hs[0])),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(count(&t2, R::DroppedAttributes), 0);
    assert!(!t2.unsupported, "{:?}", reasons(&t2));
}

#[test]
fn html_entities_in_the_href_are_decoded_before_length_and_decoding() {
    let h = href(6000, "p{margin-top:9px}");
    let (first, rest) = h.split_at(h.len() / 2);
    let c = rest.chars().next().unwrap();
    let ent = format!("{first}&#x{:x};{}", c as u32, &rest[c.len_utf8()..]);
    let t = optin(
        &page(&format!("<link rel=stylesheet href=\"{ent}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        budget(8192, 2),
    );
    assert_eq!(count(&t, R::DroppedAttributes), 0);
    assert_eq!(margin_top(&t), 9);
}

#[test]
fn inactive_link_keeps_default_semantics() {
    let h = href(6000, "p{margin-top:7px}");
    let t = optin(
        &page(&format!("<link rel=icon href=\"{h}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        budget(8192, 2),
    );
    assert_eq!(count(&t, R::DroppedAttributes), 0, "retained, not lost");
    assert_eq!(
        margin_top(&t),
        16,
        "not a stylesheet: the sheet is not applied"
    );
    let small = page("<link rel=icon href=\"data:text/css;base64,cHt9\">");
    let a = plain(&small, &[], &Limits::DEFAULT, None, budget(8192, 2));
    let b = optin(&small, &[], &Limits::DEFAULT, None, budget(8192, 2));
    assert_eq!(format!("{:?}", reasons(&a)), format!("{:?}", reasons(&b)));
}

#[test]
fn inputs_without_oversize_data_hrefs_are_identical_to_the_default_entry() {
    let big_other = "x".repeat(5000);
    let pages: Vec<Vec<u8>> = vec![
        page("<style>p{margin-top:5px}</style>"),
        page("<link rel=stylesheet href=\"data:text/css;base64,cHttYXJnaW4tdG9wOjVweH0=\">"),
        page(&format!("<meta content=\"{big_other}\">")),
        page("<link rel=stylesheet href=\"https://example.test/a.css\">"),
        b"<!doctype html><p style='margin:3px'>a</p><div class=a></div>".to_vec(),
        page(""),
    ];
    for (i, p) in pages.iter().enumerate() {
        let a = plain(p, &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL);
        let b = optin(p, &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL);
        assert_eq!(a.unsupported, b.unsupported, "page {i}");
        assert_eq!(reasons(&a), reasons(&b), "page {i}");
        assert_eq!(
            format!(
                "{:?}",
                a.nodes
                    .iter()
                    .map(|n| (&n.tag, n.style.margin_top))
                    .collect::<Vec<_>>()
            ),
            format!(
                "{:?}",
                b.nodes
                    .iter()
                    .map(|n| (&n.tag, n.style.margin_top))
                    .collect::<Vec<_>>()
            ),
            "page {i}"
        );
    }
}

const CANON_CAP: usize = 349_528 + 5 + 64 + 1; // 4*ceil(262144/3) + "data:" + header window + comma

#[test]
fn canonical_budget_retains_the_whole_href_and_the_decoder_refuses_past_the_cap() {
    let b = SupplyBudget::CANONICAL;
    assert_eq!(CANON_CAP, 349_598);
    let at = format!("data:text/css;base64,{}", "A".repeat(CANON_CAP - 21));
    let t = optin(
        &page(&format!("<link rel=stylesheet href=\"{at}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(t.diagnostics.dropped_attributes, 0);
    assert_eq!(t.diagnostics.retained_inline_sheet_href_bytes, CANON_CAP);
    assert_eq!(count(&t, R::DataSheetBytes), 1, "{:?}", reasons(&t));
    // One byte over the documented cap: retained whole, refused by the decoder, never dropped.
    let t = optin(
        &page(&format!("<link rel=stylesheet href=\"{at}A\">")),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(t.diagnostics.dropped_attributes, 0);
    assert_eq!(
        t.diagnostics.retained_inline_sheet_href_bytes,
        CANON_CAP + 1
    );
    assert_eq!(count(&t, R::DataSheetBytes), 1, "{:?}", reasons(&t));
    // The plain entry is the same path now: it retains the href too.
    let d = plain(
        &page(&format!("<link rel=stylesheet href=\"{at}\">")),
        &[],
        &Limits::DEFAULT,
        None,
        b,
    );
    assert_eq!(
        (
            d.diagnostics.dropped_attributes,
            d.diagnostics.retained_inline_sheet_href_bytes
        ),
        (0, CANON_CAP)
    );
}

#[test]
fn header_case_charset_media_and_decoder_refusals_are_the_decoders() {
    let b = budget(8192, 2);
    let body = b64(&css(6000, "p{margin-top:7px}"));
    let ok = |href: String, extra: &str| {
        optin(
            &page(&format!("<link rel=stylesheet{extra} href=\"{href}\">")),
            &[],
            &Limits::DEFAULT,
            None,
            b,
        )
    };
    let t = ok(format!("DATA:TEXT/CSS;BASE64,{body}"), "");
    assert_eq!(
        (
            t.diagnostics.dropped_attributes,
            t.unsupported,
            margin_top(&t)
        ),
        (0, false, 7),
        "{:?}",
        reasons(&t)
    );
    let t = ok(format!("data:text/css;charset=utf-8;base64,{body}"), "");
    assert_eq!(
        (
            t.diagnostics.dropped_attributes,
            t.unsupported,
            margin_top(&t)
        ),
        (0, false, 7),
        "{:?}",
        reasons(&t)
    );
    // Non-css media type with the css prefix absent: Barrier-B retains the
    // value (resource budget, link[href] not data:text/css); the decoder still
    // refuses it as a sheet.
    let t = ok(format!("data:text/plain;base64,{body}"), "");
    assert_eq!(
        t.diagnostics.dropped_attributes, 0,
        "retained by the resource budget"
    );
    assert!(t.unsupported, "decoder refuses a non-CSS data sheet");
    // Retained, then refused by the decoder for other charset / URL-escaped / non-base64 forms.
    for href in [
        format!("data:text/css;charset=latin1;base64,{body}"),
        format!("data:text/css,{}", "p%7Bmargin-top:1px%7D".repeat(300)),
    ] {
        let t = ok(href, "");
        assert_eq!(t.diagnostics.dropped_attributes, 0);
        assert!(t.unsupported, "decoder refuses");
    }
    // Invalid UTF-8 inside valid base64 and invalid base64 characters: decoder refusals.
    let bad_utf8 = b64(&[0xff; 6000]);
    let t = ok(format!("data:text/css;base64,{bad_utf8}"), "");
    assert_eq!(t.diagnostics.dropped_attributes, 0);
    assert!(t.unsupported);
    let t = ok(
        format!("data:text/css;base64,{}!{}", &body[..3000], &body[3000..]),
        "",
    );
    assert_eq!(t.diagnostics.dropped_attributes, 0);
    assert!(t.unsupported);
    // Media attribute unchanged semantics: non-matching media is not an applied sheet but is retained.
    let t = ok(format!("data:text/css;base64,{body}"), " media=\"print\"");
    assert_eq!(t.diagnostics.dropped_attributes, 0);
    assert_eq!(
        margin_top(&t),
        16,
        "print media sheet not applied; {:?}",
        reasons(&t)
    );
}
