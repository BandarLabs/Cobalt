use kobo_web_document::{parse_basic_style_tree, Limits, SupplyBudget};

#[test]
fn absent_required_class_avoids_irrelevant_relational_fuel_refusal() {
    let body = "<span>x</span>".repeat(3000);
    let css = b".client-js .mw-collapsible:has(.toggle,.placeholder){color:red}".to_vec();
    let html = format!("<!doctype html><html class='client-nojs'><head><link rel=stylesheet href=/x.css></head><body><div class=mw-collapsible>{body}</div><p>complete tail</p></body></html>");
    let tree = parse_basic_style_tree(
        html.as_bytes(),
        &[css.clone()],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    assert!(
        !tree.truncated,
        "globally absent mandatory class proves the expensive selector false: {:?}",
        tree.diagnostics
    );
    assert!(tree
        .nodes
        .iter()
        .any(|n| n.text.as_deref() == Some("complete tail")));
    let positive = html.replace("client-nojs", "client-js");
    let tree = parse_basic_style_tree(
        positive.as_bytes(),
        &[css],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    assert_eq!(
        tree.status(),
        kobo_web_document::style_diagnostics::RenderStatus::Approximate,
        "a potentially matching relational scan still obeys its fuel bound"
    );
}

#[test]
fn wrapper_keys_are_not_mistaken_for_required_positive_compounds() {
    let html = b"<!doctype html><style>p:not(.absent){color:red} p:not(.absent,.other){background-color:blue}</style><p class=present>kept</p>";
    let tree = parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    assert!(!tree.truncated);
    let p = tree.nodes.iter().find(|node| node.tag == "p").unwrap();
    assert_eq!(p.style.color, 0x00ff_0000);
    assert_eq!(p.style.background_color, Some(0x0000_00ff));
}

#[test]
fn globally_present_key_is_not_an_ancestor_match_claim() {
    let html = b"<!doctype html><style>.present p{color:red}</style><aside class=present>elsewhere</aside><p>kept</p>";
    let tree = parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    assert!(!tree.truncated);
    let p = tree.nodes.iter().find(|node| node.tag == "p").unwrap();
    assert_ne!(p.style.color, 0x00ff_0000);
}
