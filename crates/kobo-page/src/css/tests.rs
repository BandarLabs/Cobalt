//! Tests of what styles come to, asked by scripts in small pages.

use crate::net::{Arrival, Net, Request};
use crate::{LivePage, Options};
use std::rc::Rc;
use std::time::Duration;

struct Nothing;
impl Net for Nothing {
    fn start(&mut self, _: u64, _: Request) {}
    fn cancel(&mut self, _: u64) {}
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        None
    }
    fn busy(&self) -> bool {
        false
    }
}
/// What a script says in a page with this in it. `t` is the element with that
/// name and `cs` its computed style.
fn says(body: &str, script: &str) -> String {
    let start = "var t = document.getElementById('t'), cs = t && getComputedStyle(t);
        var error = f => { try { f(); return 'none' } catch (e) { return e.name } };";
    let told = page_of(body).eval(&format!("{start}{script}"));
    told.unwrap_or_else(|e| format!("{e:?}"))
}
fn page_of(body: &str) -> LivePage {
    let options = Options {
        fonts: Some(Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(Nothing));
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    p.run(Duration::from_millis(50));
    p
}
fn all_say(body: &str, cases: &[(&str, &str)]) {
    for (script, want) in cases {
        assert_eq!(says(body, script), *want, "{script}");
    }
}

#[test]
fn math_depth_resolves_random_before_the_font_is_ready() {
    assert_eq!(
        says(
            "<div style='math-depth: 2'><i id=t style='math-depth: add(random(3, 3))'></i></div>",
            "cs.getPropertyValue('math-depth')",
        ),
        "5"
    );
    assert_eq!(
        says(
            "<i id=t style='math-depth: calc(-3 / 2)'></i>",
            "cs.getPropertyValue('math-depth')",
        ),
        "-1"
    );
}

#[test]
fn typed_css_checks_argument_counts_before_conversion() {
    all_say(
        "",
        &[
            ("error(() => CSSNumericValue.parse())", "TypeError"),
            (
                "error(() => CSSNumericValue.parse(undefined))",
                "SyntaxError",
            ),
            ("error(() => CSSStyleValue.parse('width'))", "TypeError"),
            ("error(() => CSSStyleValue.parseAll('width'))", "TypeError"),
            ("error(() => new CSSMatrixComponent())", "TypeError"),
            ("error(() => new CSSPerspective())", "TypeError"),
            ("error(() => new CSSRotate())", "TypeError"),
            ("error(() => new CSSScale(1))", "TypeError"),
            ("error(() => new CSSSkew(CSS.deg(0)))", "TypeError"),
            ("error(() => new CSSSkewX())", "TypeError"),
            ("error(() => new CSSSkewY())", "TypeError"),
            ("error(() => new CSSTranslate(CSS.px(0)))", "TypeError"),
            ("new CSSMatrixComponent(new DOMMatrix()).is2D", "true"),
            ("new CSSScale(2, 3).y.value", "3"),
        ],
    );
}

#[test]
fn fractional_widths_are_rounded_at_the_actual_containing_size() {
    all_say(
        "<div style='width:75px'><div id=t></div></div>",
        &[
            ("t.style.width='round(10%, 1px)'; cs.width", "8px"),
            ("t.style.width='mod(10%, 1px)'; cs.width", "0.5px"),
            ("t.style.width='rem(10%, 1px)'; cs.width", "0.5px"),
            ("t.style.width='calc(50% - 2px)'; cs.width", "35.5px"),
            ("t.style.width='calc(50% + 0px)'; cs.width", "37.5px"),
            (
                "t.style.width='round(10%, 1px)'; var first=cs.width;
                 t.parentNode.style.width='86px'; first + '/' + cs.width",
                "8px/9px",
            ),
        ],
    );
}

#[test]
fn numbers_with_units_are_added_and_turned_into_other_units() {
    all_say(
        "",
        &[
            ("String(CSS.px(1).add(CSS.px(2)))", "3px"),
            ("String(CSS.px(1).sub(CSS.em(2)))", "calc(1px + -2em)"),
            ("String(CSS.in(1).to('px'))", "96px"),
            ("String(CSS.px(6).div(2).mul(CSS.px(2)))", "calc(3px * 2px)"),
            ("error(() => CSS.px(1).to('em'))", "TypeError"),
            ("error(() => CSS.px(1).add(CSS.s(1)))", "TypeError"),
            ("error(() => new CSSMathSum())", "SyntaxError"),
            (
                "JSON.stringify(CSS.px(1).mul(CSS.percent(1)).type())",
                "{\"length\":1,\"percent\":1}",
            ),
            (
                "var a = CSS.px(1), s = new CSSMathSum(a, CSS.em(1)); s.values[0] === a",
                "true",
            ),
        ],
    );
}
#[test]
fn arithmetic_that_holds_itself_many_times_over_is_refused() {
    let script =
        "error(() => { var a = CSS.px(1); for (;;) a = new CSSMathMax(a, a, CSS.em(1)); })";
    assert_eq!(says("", script), "RangeError");
    let script = "var u = new CSSUnparsedValue([]);
        u[0] = new CSSVariableReferenceValue('--a', u); error(() => String(u))";
    assert_eq!(says("", script), "TypeError");
}
#[test]
fn a_style_map_reads_and_writes_the_style_of_an_element() {
    let body = "<p id=t style='width: 50%; color: red; margin: 1px 2px'>";
    all_say(
        body,
        &[
            ("String(t.attributeStyleMap.get('width'))", "50%"),
            ("t.attributeStyleMap.get('width').unit", "percent"),
            ("t.attributeStyleMap.size", "6"),
            ("t.attributeStyleMap.has('height')", "false"),
            ("String(t.attributeStyleMap.get('margin'))", "1px 2px"),
            (
                "t.attributeStyleMap.set('height', CSS.px(3)); t.style.height",
                "3px",
            ),
            (
                "t.attributeStyleMap.set('height', CSS.px(-3)); t.style.height",
                "calc(-3px)",
            ),
            (
                "error(() => t.attributeStyleMap.set('height', CSS.number(0)))",
                "TypeError",
            ),
            (
                "error(() => t.attributeStyleMap.set('nothing', 'a'))",
                "TypeError",
            ),
            ("t.attributeStyleMap.delete('width'); t.style.width", ""),
            ("t.attributeStyleMap.clear(); t.getAttribute('style')", ""),
            (
                "t.attributeStyleMap.append('transition-duration', CSS.s(1), CSS.s(2));
                t.style.transitionDuration",
                "1s, 2s",
            ),
            ("t.attributeStyleMap === t.attributeStyleMap", "true"),
        ],
    );
}
#[test]
fn a_computed_style_map_tells_what_the_styles_ask_for() {
    let body = "<style>#t { width: 50%; border-top: 5px none; line-height: 2; color: red;
        background-color: currentcolor; transform: translate(1em, 0) rotate(9deg); --a: 1 }</style>
        <p id=t style='font-size: 20px'>";
    all_say(
        body,
        &[
            ("String(t.computedStyleMap().get('width'))", "50%"),
            (
                "String(t.computedStyleMap().get('border-top-width'))",
                "5px",
            ),
            ("cs.borderTopWidth", "0px"),
            ("String(t.computedStyleMap().get('line-height'))", "2"),
            (
                "t.computedStyleMap().get('background-color').value",
                "currentcolor",
            ),
            (
                "String(t.computedStyleMap().get('transform'))",
                "translate(20px, 0px) rotate(9deg)",
            ),
            ("t.computedStyleMap().get('transform').toMatrix().e", "20"),
            ("String(t.computedStyleMap().get('--a'))", "1"),
            (
                "t.remove(); String(t.computedStyleMap().get('width'))",
                "undefined",
            ),
            (
                "String(document.styleSheets[0].cssRules[0].styleMap.get('line-height'))",
                "2",
            ),
        ],
    );
}
#[test]
fn arithmetic_out_of_range_is_brought_to_the_nearest_that_a_property_takes() {
    let at = |style: &str, name: &str| {
        let body = format!("<p id=t style='position: relative; {style}'>");
        says(&body, &format!("cs.getPropertyValue('{name}')"))
    };
    assert_eq!(at("padding-top: calc(-3%)", "padding-top"), "0px");
    assert_eq!(at("flex-grow: calc(1 - 3)", "flex-grow"), "0");
    assert_eq!(at("z-index: calc(-3.14)", "z-index"), "-3");
    assert_eq!(at("orphans: calc(0.2)", "orphans"), "1");
    assert_eq!(at("orphans: calc(3.6)", "orphans"), "4");
    let body = "<p id=t style='z-index: calc(2.5)'>";
    assert_eq!(says(body, "t.style.zIndex"), "calc(2.5)");
}
#[test]
fn steps_and_spacing_are_written_the_shortest_way() {
    let body = "<p id=t style='transition-timing-function: step-start, steps(2, end);
        letter-spacing: calc(0px + 0em)'>";
    let script = "[t.style.transitionTimingFunction, cs.letterSpacing].join()";
    assert_eq!(says(body, script), "steps(1, start), steps(2),normal");
}

#[test]
fn a_container_is_asked_for_its_styles_and_how_it_can_be_scrolled() {
    let page = "<style>
        #b { --a: 3; --n: 10; container: one / inline-size }
        @container style(--a: 3) { #t { color: red } }
        @container style(--a: 4) { #t { left: 1px } }
        @container style(5 < --n <= 10) { #t { top: 2px } }
        @container (width > 1px) or style(--a) { #t { right: 3px } }
        #s { container-type: scroll-state; overflow: auto; height: 10px }
        @container scroll-state(scrollable: bottom) { #u { left: 4px } }
        @container scroll-state(scrollable: top) { #u { top: 4px } }
        </style><div id=b><p id=t></p></div>
        <div id=s><p id=u style='height: 100px'></p></div>";
    all_say(
        page,
        &[
            (
                "[cs.color, cs.left, cs.top, cs.right].join()",
                "rgb(255, 0, 0),auto,2px,3px",
            ),
            ("b.style.setProperty('--a', 4); cs.left", "1px"),
            (
                "getComputedStyle(u).left + getComputedStyle(u).top",
                "4pxauto",
            ),
        ],
    );
}
#[test]
fn a_share_of_a_container_goes_by_the_way_its_lines_run() {
    let page = "<style>#b { container-type: size; width: 300px; height: 100px }</style>
        <div id=b><p id=t style='margin: 10cqw 10cqh 10cqi 10cqb'></p></div>";
    all_say(
        page,
        &[
            ("cs.margin", "30px 10px"),
            (
                "t.style.writingMode = 'vertical-rl'; cs.margin",
                "30px 10px 10px 30px",
            ),
            (
                "b.style.containerType = 'normal'; cs.marginTop != '30px'",
                "true",
            ),
            (
                "b.style.display = 'contents'; cs.marginTop != '30px'",
                "true",
            ),
        ],
    );
}
#[test]
fn an_attribute_gives_a_value_of_the_type_that_was_asked_for() {
    let page = "<style>#t { width: attr(data-w px, 7px); height: attr(data-h type(<length>), 8px);
            --a: attr(data-w); --b: attr(data-none, x); --c: attr(data-round type(*), y) }</style>
        <p id=t data-w=5 data-h='calc(1px + 2px)' data-round='attr(data-round type(*))'></p>";
    all_say(
        page,
        &[
            ("cs.width + cs.height", "5px3px"),
            (
                "['--a', '--b', '--c'].map(n => cs.getPropertyValue(n)).join()",
                "\"5\",x,y",
            ),
            ("t.dataset.w = 6; cs.width", "6px"),
            (
                "t.dataset.w = 'six'; delete t.dataset.h; cs.width + cs.height",
                "7px8px",
            ),
        ],
    );
}
#[test]
fn no_address_is_made_of_the_text_of_an_attribute() {
    let page = "<style>#t { --a: attr(data-a); background-image: image-set(var(--a)); }
        p { background-image: src(attr(data-a)) }</style><p id=t data-a='https://b.test/x'></p>";
    assert_eq!(says(page, "cs.backgroundImage"), "none");
}
#[test]
fn if_takes_the_first_branch_that_is_so() {
    let page = "<style>#t { --x: 3;
            width: if(style(--x: 4): 1px; style(--x: 3): 2px; else: 3px);
            height: if(media(width < 1px): 1px; supports(color: red): 4px);
            --none: if(style(--x: 4): 1px) }</style><p id=t></p>";
    all_say(
        page,
        &[
            ("cs.width + cs.height", "2px4px"),
            ("t.style.setProperty('--x', 5); cs.width", "3px"),
            ("cs.getPropertyValue('--none').length", "0"),
        ],
    );
}
#[test]
fn a_property_can_go_on_from_what_it_is_further_out() {
    let page = "<style>:root { --n: 1 } div { --n: calc(inherit(--n) + 1) }
        #t { z-index: var(--n); --far: inherit(--none, 9) }</style><div><div id=t></div></div>";
    all_say(
        page,
        &[("cs.zIndex", "3"), ("cs.getPropertyValue('--far')", "9")],
    );
}
#[test]
fn an_element_knows_its_place_among_its_siblings() {
    let page = "<style>p { width: calc(sibling-index() * 10px + sibling-count() * 1px) }</style>
        <div id=b><p></p><p id=t></p></div>";
    all_say(
        page,
        &[
            ("cs.width", "22px"),
            (
                "cs.width; b.prepend(document.createElement('p')); cs.width",
                "33px",
            ),
            ("cs.width; t.previousSibling.remove(); cs.width", "11px"),
        ],
    );
}
#[test]
fn a_property_with_a_type_is_worked_out_and_may_not_go_round() {
    let page = "<style>
        @property --l { syntax: '<length>'; inherits: false; initial-value: 1in }
        @property --i { syntax: '<integer>'; inherits: false; initial-value: 0 }
        @property --w { syntax: 'plum | <color>'; inherits: false; initial-value: red }
        #t { --i: calc(1.2 + 1.4); --w: plum; font-size: 20px }
        </style><p id=t></p>";
    all_say(
        page,
        &[
            (
                "['--l', '--i', '--w'].map(n => cs.getPropertyValue(n)).join()",
                "96px,3,plum",
            ),
            (
                "t.style.setProperty('--l', '2em'); cs.getPropertyValue('--l')",
                "40px",
            ),
            // How large the font is cannot be a share of itself.
            (
                "t.style = '--l: 2em; font-size: var(--l)';
                 [cs.fontSize, cs.getPropertyValue('--l')].join()",
                "16px,96px",
            ),
            (
                "t.computedStyleMap().get('--l').unit + t.computedStyleMap().get('--w').value",
                "pxplum",
            ),
        ],
    );
}
#[test]
fn units_that_cancel_out_in_a_sum_leave_a_length() {
    all_say(
        "<p id=t style='width: calc((1px * 1px + 2px * 3px) / 1px); margin-left: min(3%, 2%)'></p>",
        &[
            ("cs.width", "7px"),
            // What it is a share of may be below zero.
            ("t.style.marginLeft", "min(3%, 2%)"),
        ],
    );
}
#[test]
fn lines_in_gaps_are_told_one_after_the_other() {
    let page = "<p id=t style='column-rule: repeat(2, 1px solid red, dotted), 4px;
        rule-inset: 1px 2px / 3px; rule-break: none'></p>";
    all_say(
        page,
        &[
            ("t.style.columnRuleWidth", "repeat(2, 1px, medium), 4px"),
            (
                "t.style.columnRule",
                "repeat(2, 1px solid red, dotted), 4px",
            ),
            ("cs.columnRuleWidth", "repeat(2, 1px, 3px), 4px"),
            (
                "[t.style.ruleInset, cs.rowRuleInsetJunctionEnd, cs.columnRuleBreak].join()",
                "1px 2px / 3px 3px,3px,none",
            ),
            ("t.style.rowRuleBreak = 'normal'; t.style.ruleBreak", ""),
            (
                "t.style.rule = '1px, repeat(auto, red)'; t.style.rule",
                "1px, repeat(auto, red)",
            ),
            (
                "t.style.ruleColor = 'repeat(auto, red), repeat(auto, blue)'; t.style.ruleColor",
                "",
            ),
        ],
    );
    use super::decl::for_gaps;
    assert_eq!(for_gaps("a, b", 5), ["a", "b", "a", "b", "a"]);
    assert_eq!(
        for_gaps("a, repeat(auto, b, c), d", 6),
        ["a", "b", "c", "b", "c", "d"]
    );
    assert_eq!(for_gaps("repeat(900000000, a), b", 2), ["a", "a"]);
}
#[test]
fn a_page_can_make_functions_of_its_own() {
    let page = "<style>
        @function --double(--n <length>: 3px) returns <length> { result: calc(var(--n) * 2) }
        @function --near(--gap, --more: 1px) { --own: calc(var(--gap) + var(--more));
            result: var(--own); @media (width < 1px) { result: 9px } }
        @function --round() { result: --other() }
        @function --other() { result: --round() }
        @function --far() { --x: 1px; result: inherit(--x) var(--x) }
        @layer a { @function --in() { result: 1px } }
        #t { --x: 7px; width: --double(20px); height: --double(--near(2px));
            margin-top: --double(); margin-left: --near(1px, 2px); padding-top: --in();
            --a: --round(); --b: var(--a, none); --c: --far(); --d: --double(red);
            --e: --near(1px, 2px, 3px); --f: --in() }</style><p id=t></p>";
    let value = |name: &str| says(page, &format!("cs.getPropertyValue('{name}')"));
    for (name, want) in [
        ("width", "40px"),
        ("height", "6px"),
        ("margin-top", "6px"),
        ("margin-left", "3px"),
        ("padding-top", "1px"),
        ("--b", "none"),
        ("--c", "7px 1px"),
        ("--d", "6px"),
        ("--e", ""),
        ("--f", "1px"),
    ] {
        assert_eq!(value(name), want, "{name}");
    }
    let rule = "var r = document.styleSheets[0].cssRules; ";
    all_say(
        page,
        &[
            (
                &format!("{rule}r[0].cssText"),
                "@function --double(--n <length>: 3px) returns <length> { \
                 result: calc(var(--n) * 2); }",
            ),
            (
                &format!("{rule}JSON.stringify(r[1].getParameters()) + r[0].returnType"),
                "[{\"name\":\"--gap\",\"type\":\"*\"},\
                 {\"name\":\"--more\",\"type\":\"*\",\"defaultValue\":\"1px\"}]<length>",
            ),
            (
                &format!("{rule}r[0].cssRules[0].style.result = '5px'; cs.width"),
                "5px",
            ),
        ],
    );
}
/// Each calls the next one twice, which would be more calls than anybody can
/// wait for.
#[test]
fn functions_that_call_many_others_come_to_an_end() {
    let mut sheet = String::new();
    for i in 0..60 {
        let next = i + 1;
        sheet += &format!("@function --f{i}() {{ result: --f{next}() --f{next}() }}");
    }
    let page = format!("<style>{sheet} #t {{ --a: --f0() }}</style><p id=t></p>");
    assert_eq!(says(&page, "cs.getPropertyValue('--a')"), "");
}
#[test]
fn a_script_sees_how_far_a_transition_is() {
    let page = "<style>@property --l { syntax: '<length>'; inherits: false; initial-value: 0px }
        #t { width: 100px; opacity: 0; --l: 10px }
        .on { transition: all 100s -50s linear; opacity: 1 !important; --l: 30px !important;
            width: 200px !important; display: block }</style><p id=t></p>";
    all_say(
        page,
        &[(
            "cs.width; t.className = 'on';
             [cs.opacity, cs.width, cs.getPropertyValue('--l'), t.offsetWidth].join()",
            "0.5,150px,20px,200",
        )],
    );
}
#[test]
fn rules_in_a_scope_are_for_what_is_in_it() {
    let tree = "<div class=a id=a><div class='a b' id=ab><i class=c id=c></i></div>
        <i class=c id=d></i></div><i class=c id=t></i>";
    let who = "['a', 'ab', 'c', 'd', 't'].filter(i => getComputedStyle(document.getElementById(i)).zIndex == 1).join()";
    for (sheet, want) in [
        ("@scope (.a) { .a { z-index: 1 } }", "ab"),
        ("@scope (.a) { & { z-index: 1 } }", "a,ab"),
        ("@scope (.a) { > .c { z-index: 1 } }", "c,d"),
        ("@scope (#a) to (> .b) { .c { z-index: 1 } }", "d"),
        ("@scope (.a) to (.a) { .c { z-index: 1 } }", "c,d"),
        ("@scope (#a) { @scope (.b) { .c { z-index: 1 } } }", "c"),
        ("@scope (.b) { @scope (#a) { .c { z-index: 1 } } }", ""),
        (
            "@scope (.a) { @scope (:scope > .c) { :scope { z-index: 1 } } }",
            "c,d",
        ),
        (
            "#a { @scope (&.b) { .c { z-index: 1 } } @scope (.b) { &.a { z-index: 1 } } }",
            "ab",
        ),
        ("#a { @scope (& .b) { .c { z-index: 1 } } }", "c"),
        ("@scope (i::before) { :scope { z-index: 1 } }", ""),
    ] {
        assert_eq!(
            says(&format!("<style>{sheet}</style>{tree}"), who),
            want,
            "{sheet}"
        );
    }
    let sheet = "<style>@scope (.b) to (> .c) { > .c { z-index: 1 } }</style>";
    let text = "document.styleSheets[0].cssRules[0].cssText";
    assert_eq!(
        says(sheet, text),
        "@scope (.b) to (> .c) {\n  > .c { z-index: 1; }\n}"
    );
}
#[test]
fn what_has_a_name_goes_by_the_layer_it_is_in() {
    let page = "<style>@layer one, two;
        @layer two { @property --p { syntax: '<length>'; inherits: false; initial-value: 2px }
            @keyframes k { to { width: 2px } } @function --f() { result: 2px } }
        @layer one { @property --p { syntax: '<length>'; inherits: false; initial-value: 1px }
            @keyframes k { to { width: 1px } } @function --f() { result: 1px } }
        #t { height: var(--p); animation: k 1s both; padding-top: --f() }</style><p id=t></p>";
    all_say(
        page,
        &[(
            "[t.offsetHeight - 2, cs.height, t.offsetWidth, cs.paddingTop].join()",
            "2,2px,2,2px",
        )],
    );
}
#[test]
fn parts_are_passed_on_by_the_hosts_in_between() {
    let page = "<style>#t::part(far) { width: 5px } #t::part(near) { height: 6px }</style>
        <div id=t></div><script>
        const make = (n, html) => { n.attachShadow({mode: 'open'}).innerHTML = html;
            return n.shadowRoot };
        const inner = make(make(document.getElementById('t'),
            '<div exportparts=\"x: far, gone\"></div>').firstChild,
            '<style>:host::part(x) { z-index: 3 }</style><p id=p part=\"x near\"></p>');
        const p = inner.getElementById('p');</script>";
    let look = "[p.part.contains('x'), getComputedStyle(p).width, getComputedStyle(p).height,
        getComputedStyle(p).zIndex].join()";
    let later =
        "getComputedStyle(p).height; p.getRootNode().host.setAttribute('exportparts', 'near'); ";
    all_say(
        page,
        &[
            (&format!("p.style.height = '1px'; {look}"), "true,5px,1px,3"),
            (
                &format!("{later} p.style.width = '1px'; {look}"),
                "true,1px,6px,3",
            ),
        ],
    );
}
#[test]
fn a_style_picks_by_chance_and_keeps_what_it_picked() {
    let page = "<style>@function --n(--x) { result: 7 }
        p { width: random(10px, 20px); height: random(element-shared, 10px, 20px);
            padding-left: random(1px, 9px, 2px); --i: ident(\"a\" 1); order: random-item(auto, 4, 4) }
        </style><p id=t></p><p id=u></p>";
    let both = "const a = getComputedStyle(t), b = getComputedStyle(u), n = parseFloat;";
    all_say(
        page,
        &[
            (
                &format!(
                    "{both} [n(a.width) >= 10 && n(a.width) <= 20, a.width === a.width].join()"
                ),
                "true,true",
            ),
            (&format!("{both} n(a.paddingLeft) % 2"), "1"),
            (
                &format!("{both} a.getPropertyValue('--i') + a.order"),
                "a14",
            ),
        ],
    );
}
#[test]
fn a_line_that_is_not_drawn_has_no_width_but_passes_on_what_was_given() {
    let page = "<div style='border-top-width: 5px'>
        <p id=t style='border-top: solid; border-top-width: inherit'></p></div>";
    let look = "[getComputedStyle(t.parentNode).borderTopWidth, cs.borderTopWidth].join()";
    all_say(page, &[(look, "0px,5px")]);
}
#[test]
fn shadows_and_filters_are_worked_out_whole() {
    let page =
        "<p id=t style='color: red; box-shadow: 1px 2px; filter: blur() brightness(50%)'></p>";
    all_say(
        page,
        &[
            ("cs.boxShadow", "rgb(255, 0, 0) 1px 2px 0px 0px"),
            ("cs.filter", "blur(0px) brightness(0.5)"),
        ],
    );
}
#[test]
fn a_place_for_a_font_that_makes_no_sense_leaves_the_others() {
    let sheet =
        "<style>@font-face { src: local(), url(a.ttf) format(bad), url(b.ttf) format(woff) }
        @font-face { src: local(), junk; font-width: expanded }
        #t { font-feature-settings: 'tnum', 'dlig' 0, 'tnum' 2; font-language-override: 'EN  ';
            font-size-adjust: ex-height 0.5; font-style: oblique 100deg }</style><p id=t></p>";
    let rule = "document.styleSheets[0].cssRules";
    all_say(
        sheet,
        &[
            (
                &format!("{rule}[0].style.src"),
                "url(\"b.ttf\") format(woff)",
            ),
            (
                &format!("{rule}[1].style.src + {rule}[1].style.fontStretch"),
                "expanded",
            ),
            ("cs.fontFeatureSettings", "\"dlig\" 0, \"tnum\" 2"),
            ("cs.fontLanguageOverride", "\"EN\""),
            ("cs.fontSizeAdjust + cs.fontStyle", "0.5normal"),
        ],
    );
}
#[test]
fn a_held_animation_lives_as_long_as_what_it_moves() {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Nothing),
    );
    p.read("<!doctype html><p id=t style='opacity: 1'></p>");
    p.end();
    let start = "{ const a = t.animate({opacity: [0, 0.5]}, {duration: 100, fill: 'forwards'});
        a.pause(); a.currentTime = 50 } getComputedStyle(t).opacity";
    assert_eq!(p.eval(start).as_deref(), Ok("0.25"));
    p.vm.collect_garbage();
    let look = "t.style.zIndex = 1; getComputedStyle(t).opacity";
    assert_eq!(p.eval(look).as_deref(), Ok("0.25"));
}
#[test]
fn text_that_is_only_painted_otherwise_stays_as_large_as_it_is() {
    let page =
        "<style>p { font-size: 10px } p::selection { font-size: 40px; text-shadow: red 1em 0 }
        </style><p id=t></p>";
    let look = "const s = getComputedStyle(t, '::selection'); s.fontSize + s.textShadow";
    all_say(page, &[(look, "10pxrgb(255, 0, 0) 10px 0px 0px")]);
}
#[test]
fn values_are_written_the_way_that_scripts_expect() {
    let set = |name: &str, value: &str| format!("t.style['{name}'] = '{value}'; t.style['{name}']");
    for (name, value, want) in [
        ("background-size", "1px", "1px auto"),
        ("background-position", "center right 7%", "right 7% center"),
        (
            "background-position",
            "left 10px top 2px",
            "left 10px top 2px",
        ),
        ("border-image", "1 / / 1px", "1 / / 1px"),
        ("box-shadow", "1px 1px -1px", ""),
        ("rule-inset", "10px 20px / 5px", "10px 20px / 5px 5px"),
        ("font-size-adjust", "ex-height 0.5", "0.5"),
        ("font-synthesis", "position", "position"),
    ] {
        assert_eq!(says("<p id=t></p>", &set(name, value)), want, "{name}");
    }
}
#[test]
fn a_held_transition_of_a_variable_is_where_it_is_held() {
    let look = "CSS.registerProperty({name: '--n', syntax: '<integer>', inherits: false, initialValue: '100'});
        cs.getPropertyValue('--n'); t.style.transition = '--n 1s -500ms linear';
        t.style.setProperty('--n', '200'); const all = t.getAnimations(), a = all[0];
        const before = cs.getPropertyValue('--n'); a.pause();
        [all.length, before, a.currentTime, cs.getPropertyValue('--n')].join()";
    assert_eq!(says("<p id=t></p>", look), "1,150,0,150");
}
#[test]
fn the_first_change_of_a_height_takes_its_time_too() {
    let page = "<p id=t style='transition: height 100s -50s linear; height: 0px'></p>";
    let look = "const was = cs.height; t.style.height = '100px'; [was, cs.height].join()";
    all_say(page, &[(look, "0px,50px")]);
}
#[test]
fn a_change_that_is_held_at_once_is_told_all_the_same() {
    let mut p = page_of("<p id=t></p>");
    p.eval(
        "var all = []; getComputedStyle(t).opacity;
         for (const k of ['run', 'start', 'end']) t.addEventListener('transition' + k, () => all.push(k));
         t.style.transition = 'opacity 1s -500ms linear'; t.style.opacity = 0; t.getAnimations()[0].pause()",
    )
    .expect("nothing is wrong with it");
    p.run(Duration::from_millis(50));
    assert_eq!(p.eval("all.join()").as_deref(), Ok("run,start"));
}
#[test]
fn a_change_long_before_anybody_looks_takes_its_time() {
    let look = "cs.opacity; t.style.transition = 'opacity 100s -50s linear'; t.style.opacity = 0;
        const end = performance.now() + 150; while (performance.now() < end); cs.opacity";
    all_say("<p id=t></p>", &[(look, "0.5")]);
}
#[test]
fn a_frame_has_the_size_that_the_page_around_it_gives_it_before_its_styles_are_read() {
    let page = "<iframe id=t style='width: 100px'></iframe>";
    let look = "const d = t.contentDocument; d.open();
        d.write('<style>@media (min-width: 101px) { body { z-index: 7 } }</style><body>'); d.close();
        const at = () => getComputedStyle(d.body).zIndex, was = at();
        document.body.offsetTop;
        t.style.width = '200px'; [was, at(), t.contentWindow.innerWidth].join()";
    all_say(page, &[(look, "auto,7,200")]);
}
#[test]
fn letters_that_grow_in_something_enlarged_are_as_large_as_they_are_said_to_be() {
    let page = "<div style='zoom: 2'><p id=t style='font-size: 10px'>x</p></div>";
    let look = "const a = t.animate([{fontSize: '10px'}, {fontSize: '20px'}], 1000);
        a.pause(); a.currentTime = 300; cs.fontSize";
    all_say(page, &[(look, "13px")]);
}
#[test]
fn what_goes_by_something_that_moves_is_where_that_is() {
    let page = "<style>@property --l { syntax: '<length>'; inherits: true; initial-value: 0px }
        #b { margin-left: var(--l); padding-left: 1em; color: inherit }</style>
        <p id=t style='font-size: 10px; color: rgb(0, 0, 0)'><i id=b>x</i></p>";
    let look = "const b = document.getElementById('b'), c = getComputedStyle(b);
        const all = [{'--l': '100px'}, {fontSize: '20px'}, {color: 'rgb(200, 0, 0)'}].map(
            to => t.animate(to, 1000));
        for (const a of all) { a.pause(); a.currentTime = 500; }
        const at = () => [c.marginLeft, c.paddingLeft, c.color].join(), was = at();
        all.forEach(a => a.cancel()); was + ' ' + at()";
    let want = "50px,15px,rgb(100, 0, 0) 0px,10px,rgb(0, 0, 0)";
    all_say(page, &[(look, want)]);
}
#[test]
fn how_a_change_goes_along_is_no_name_of_a_property() {
    let look = "t.style.transition = 'linear 100s -50s'; t.style.opacity = 0;
        [cs.transitionProperty, cs.transitionTimingFunction, cs.opacity].join()";
    all_say(
        "<p id=t></p>",
        &[("cs.opacity", "1"), (look, "all,linear,0.5")],
    );
}
#[test]
fn a_scale_without_end_is_the_largest_number() {
    let look = "t.style.scale = 'calc(infinity * 100%)'; cs.scale > 1e6";
    all_say(
        "<p id=t></p>",
        &[(look, "true"), ("t.style.scale = '50%'; cs.scale", "0.5")],
    );
}
#[test]
fn one_size_of_a_background_is_one_number_for_scripts() {
    let look = "const m = t.attributeStyleMap; m.set('background-size', CSS.px(3));
        [t.style.backgroundSize, m.get('background-size').value].join()";
    all_say("<p id=t></p>", &[(look, "3px auto,3")]);
}
#[test]
fn a_sum_too_large_for_a_whole_number_is_the_largest_there_is() {
    let look = "t.style.zIndex = 'calc(999999999999)'; cs.zIndex";
    all_say(
        "<p id=t style='position: relative'></p>",
        &[(look, "2147483647")],
    );
}
#[test]
fn how_far_a_box_is_from_its_sides_is_told_in_pixels() {
    let page = "<div style='position: relative; width: 200px; height: 100px'>
        <p id=t style='margin: 0; width: 50px; height: 20px'></p></div>";
    for (style, want) in [
        (
            "position: absolute; left: 10%; top: 5px",
            "20px 130px 5px 75px",
        ),
        ("position: absolute; right: 25%", "100px 50px 0px 80px"),
        ("position: relative; left: 10%", "20px -20px 0px 0px"),
        ("position: static; left: 10%", "10% auto auto auto"),
    ] {
        let look = format!(
            "t.style.cssText += '{style}'; [cs.left, cs.right, cs.top, cs.bottom].join(' ')"
        );
        assert_eq!(says(page, &look), want, "{style}");
    }
}
#[test]
fn a_style_of_counters_refuses_what_does_not_go_together() {
    let page = "<style>@counter-style a { system: cyclic; symbols: x y; range: 5 1, 2 3 }
        @counter-style b { system: fixed; symbols: x; range: 1 5, infinite 0 }</style>";
    let rule = |i: usize| format!("document.styleSheets[0].cssRules[{i}].range");
    all_say(page, &[(&rule(0), ""), (&rule(1), "1 5, infinite 0")]);
}
#[test]
fn a_question_for_elements_knows_where_it_was_asked() {
    let page = "<div id=t><i><b></b></i><b></b></div><b></b>";
    all_say(
        page,
        &[
            ("t.querySelectorAll('& > b').length", "1"),
            ("t.matches('&') + ' ' + t.matches('& &')", "true false"),
            (
                "const r = t.attachShadow({mode: 'open'}); r.innerHTML = '<u><slot></slot></u>';
                 [r.querySelectorAll(':host u').length, r.querySelectorAll('::slotted(b)').length,
                  document.querySelectorAll(':host').length].join()",
                "1,0,0",
            ),
        ],
    );
}
#[test]
fn a_rule_that_looks_for_the_one_around_it_finds_it_further_in() {
    let page = "<style>.a .b { .t:has(&) { color: red } .t:has(> &) { width: 1px } }</style>
        <div class=a><div id=t class=t><i class=b></i></div></div>";
    all_say(page, &[("cs.color + cs.width", "rgb(255, 0, 0)1px")]);
}
#[test]
fn a_style_holds_only_rules_that_make_sense_in_it() {
    let page = "<style>p { @layer a, b; @page { margin: 0 } color: red }</style><p id=t></p>";
    let rule = "document.styleSheets[0].cssRules[0]";
    let insert = |text: &str| format!("error(() => {rule}.insertRule('{text}', 0))");
    all_say(
        page,
        &[
            (
                &format!("{rule}.cssRules.length + cs.color"),
                "0rgb(255, 0, 0)",
            ),
            (&insert("@page { }"), "HierarchyRequestError"),
            (&insert("@keyframes a { }"), "HierarchyRequestError"),
            (&insert("@media all { }"), "none"),
        ],
    );
}
#[test]
fn what_is_in_a_slot_moves_by_the_keyframes_around_the_slot() {
    let look = "const r = t.attachShadow({mode: 'open'});
        r.innerHTML = '<style>@keyframes in { from, to { opacity: 0.5 } }'
            + '::slotted(i) { animation: in 9s }</style><slot></slot>';
        getComputedStyle(t.firstChild).opacity";
    all_say("<p id=t><i></i></p>", &[(look, "0.5")]);
}
#[test]
fn a_keyframe_says_how_it_joins_what_is_there() {
    let page = "<style>@keyframes in { from, to { left: 10px; animation-composition: add } }
        #t { left: 5px; animation: in 9s }</style><p id=t></p>";
    all_say(page, &[("cs.left", "15px")]);
}
#[test]
fn colors_keep_what_is_missing_and_the_sums_they_are_told_in() {
    let set = |value: &str| format!("t.style.color = '{value}'; t.style.color");
    for (value, want) in [
        ("hsl(none 50% 50%)", "hsl(none 50% 50%)"),
        ("hsl(120 100% 50%)", "rgb(0, 255, 0)"),
        ("lab(calc(50 * 2) 0 0)", "lab(calc(100) 0 0)"),
        ("rgb(calc(1 + 1) 2 3)", "rgb(2, 2, 3)"),
        ("color(xyz 0 0 0)", "color(xyz-d65 0 0 0)"),
        ("rgb(1 2)", ""),
    ] {
        assert_eq!(says("<p id=t></p>", &set(value)), want, "{value}");
    }
    let computed = |value: &str| format!("t.style.color = '{value}'; cs.color");
    for (value, want) in [
        ("lab(calc(50 * 2) 0 0)", "lab(100 0 0)"),
        ("rgb(from red calc(r / 5) g b)", "color(srgb 0.2 0 0)"),
        (
            "color-mix(in srgb, red 0%, red 0%)",
            "color(srgb 1 0 0 / 0)",
        ),
        (
            "rgb(calc(50% + sign(1em - 10px) * 10%), 0%, 0%)",
            "rgb(153, 0, 0)",
        ),
    ] {
        assert_eq!(says("<p id=t></p>", &computed(value)), want, "{value}");
    }
}
/// The program of a reader has a few megabytes of stack, and lines of a debug
/// build on a machine with long addresses take several times what they take
/// there.
#[test]
fn rules_as_deep_in_each_other_as_they_may_be_need_less_than_a_megabyte() {
    let run = || {
        let many = 100;
        for (open, class) in [
            ("@scope (.a) {", "a"),
            (".a & {", "a"),
            (":is(&, .b) & {", "a"),
            ("@media all { @supports (color: red) {", "a"),
            ("@container (width > 1px) {", "a"),
        ] {
            let many = many / open.matches('{').count();
            let shut = "}".repeat(open.matches('{').count());
            // The last of them is the rule for the element itself.
            let sheet = open.repeat(many - 1) + "#t { color: red }" + &shut.repeat(many - 1);
            let page = format!(
                "<style>div {{ container-type: inline-size }} {sheet}</style>{}<i id=t></i>",
                format!("<div class={class}>").repeat(many)
            );
            let look = "const r = document.styleSheets[0].cssRules, l = r[r.length - 1];
                let n = 0; for (let x = l; x; x = x.cssRules && x.cssRules[0]) n++;
                n + ',' + (l.cssText.length > 500) + ',' + (cs.color !== '')";
            let want = format!("{},true,true", (many - 1) * shut.len() + 1);
            assert_eq!(says(&page, look), want, "{open}");
        }
    };
    let thread = std::thread::Builder::new().stack_size(1000 << 10);
    let done = thread.spawn(run).expect("it starts").join();
    done.expect("it ends");
}
#[test]
fn an_element_does_not_move_by_keyframes_that_only_the_tree_of_its_slot_knows() {
    let look = "const r = t.attachShadow({mode: 'open'});
        r.innerHTML = '<style>@keyframes in { from, to { opacity: 0.5 } }</style><slot></slot>';
        t.firstChild.getAnimations().length + getComputedStyle(t.firstChild).opacity";
    let page = "<style>i { animation: in 9s }</style><p id=t><i></i></p>";
    all_say(page, &[(look, "01")]);
}
#[test]
fn the_first_color_of_a_dark_page_is_light() {
    let page = "<style>#t { color-scheme: dark; color: initial }</style><p id=t></p>";
    all_say(page, &[("cs.color", "rgb(255, 255, 255)")]);
}
#[test]
fn what_is_cut_off_a_drawing_is_not_there_to_be_touched() {
    let page = "<style>body { margin: 0 }</style><svg width=100 height=100>
        <clipPath id=round><circle cx=50 cy=50 r=50 pointer-events=none /></clipPath>
        <clipPath id=left clipPathUnits=objectBoundingBox><rect width=.5 height=1 /></clipPath>
        <rect id=t width=100 height=50 clip-path='url(#round)' />
        <rect id=u y=50 width=100 height=50 clip-path='url(#left)' /></svg>";
    let look = "[[5, 5], [50, 30], [20, 80], [80, 80]]
        .map(at => document.elementFromPoint(...at).id || 'none').join()";
    all_say(page, &[(look, "none,t,u,none")]);
}
#[test]
fn a_corner_may_be_bent_in_another_way_than_round() {
    let page = "<style>#t { width: 100px; height: 100px; border-radius: 40px;
            corner-shape: bevel round squircle superellipse(-infinity) }
            body { margin: 0 }</style><div id=t></div>";
    let hit = |x: u32, y: u32| format!("document.elementFromPoint({x}, {y}) == t");
    all_say(
        page,
        &[
            (
                "cs.cornerShape",
                "superellipse(0) superellipse(1) superellipse(2) superellipse(-infinity)",
            ),
            ("t.style.cornerShape = 'scoop round scoop round'; t.style.cornerShape", "scoop round"),
            (
                "t.style.cornerShape = ''; t.style.cornerInlineStartShape = 'notch';
                 [cs.cornerTopLeftShape, cs.cornerLeftShape].join()",
                "superellipse(-infinity),superellipse(-infinity)",
            ),
            (
                "const a = t.animate([{cornerTopRightShape: 'round'}, {cornerTopRightShape: 'bevel'}], 10);
                 a.pause(); a.currentTime = 6; cs.cornerTopRightShape.slice(0, 17)",
                "superellipse(0.36",
            ),
            // The straight one, the round one, the fuller one and the hole.
            (&hit(18, 18), "false"),
            (&hit(22, 22), "true"),
            (&hit(87, 13), "true"),
            (&hit(90, 10), "false"),
            (&hit(92, 92), "true"),
            (&hit(35, 65), "false"),
            (&hit(45, 65), "true"),
        ],
    );
}
#[test]
fn only_what_is_open_over_the_page_says_that_it_is_there() {
    all_say(
        "<div id=t popover style='overlay: auto'><i id=i style='overlay: inherit'></i></div>",
        &[
            ("t.style.overlay + ' ' + cs.overlay", "auto none"),
            ("t.showPopover(); cs.overlay", "auto"),
            ("t.showPopover(); getComputedStyle(i).overlay", "none"),
            ("t.showPopover(); t.hidePopover(); cs.overlay", "none"),
        ],
    );
    let style = "display: block; transition: overlay 60s step-end allow-discrete";
    all_say(
        &format!("<div id=t popover style='{style}'></div>"),
        &[
            ("cs.overlay; t.showPopover(); cs.overlay", "none"),
            // It takes its time to go as well.
            (
                "t.style.transition = 'none'; t.showPopover(); const all = [cs.overlay];
                 t.style.transition = ''; t.style.transition = 'overlay 60s allow-discrete';
                 all.push(cs.overlay); t.hidePopover(); all.push(cs.overlay); all.join()",
                "auto,auto,auto",
            ),
        ],
    );
}
#[test]
fn sides_that_are_added_to_keep_their_shares() {
    let script = "const a = t.animate({ top: ['100px', '20%'], left: ['100px', '20%'] },
            { duration: 100, composite: 'add' });
        a.pause(); a.currentTime = 50; cs.top + ' ' + cs.left";
    all_say(
        "<div id=t style='top: 10%; left: 10%'></div>",
        &[(script, "calc(20% + 50px) calc(20% + 50px)")],
    );
}
#[test]
fn text_whose_lines_go_another_way_stands_in_a_box_of_its_own() {
    all_say(
        "<div><span id=t></span></div>",
        &[
            ("cs.display", "inline"),
            (
                "t.style.writingMode = 'vertical-rl'; cs.display",
                "inline-block",
            ),
            // What is around it goes the same way then.
            (
                "t.parentNode.style.writingMode = t.style.writingMode = 'vertical-rl'; cs.display",
                "inline",
            ),
            (
                "t.parentNode.style.writingMode = 'vertical-rl'; cs.writingMode + ' ' + cs.display",
                "vertical-rl inline",
            ),
        ],
    );
}
#[test]
fn the_ends_of_flexible_boxes_are_told_as_those_of_any_flow() {
    all_say(
        "<div style='justify-items: legacy center'><p id=t></p></div>",
        &[
            (
                "t.style.alignSelf = 'safe flex-end'; t.style.alignSelf + '|' + cs.alignSelf",
                "safe flex-end|safe flow-end",
            ),
            (
                "t.style.placeContent = 'flex-start'; cs.placeContent",
                "flow-start",
            ),
            (
                "t.style.justifyItems = 'flow-end'; cs.justifyItems",
                "flow-end",
            ),
            // What a parent says for all in it goes further in, all else stays.
            ("cs.justifyItems", "legacy center"),
            (
                "cs.justifyItems; t.parentNode.style.justifyItems = 'left'; cs.justifyItems",
                "normal",
            ),
        ],
    );
}
#[test]
fn a_computed_value_says_what_was_meant_in_its_shortest_way() {
    let page = "<p id=t style='color: rgb(0, 0, 255)'>x</p>";
    let of = |name: &str, given: &str| format!("t.style.{name} = '{given}'; cs.{name}");
    for (name, given, want) in [
        ("colorScheme", "only light dark", "light dark only"),
        ("textEmphasis", "currentcolor", "none rgb(0, 0, 255)"),
        ("textEmphasisStyle", "open", "open circle"),
        ("textDecoration", "currentcolor", "none"),
        (
            "textDecoration",
            "underline red",
            "underline rgb(255, 0, 0)",
        ),
        ("textDecorationThickness", "calc(200% - 0px)", "200%"),
        ("caretColor", "auto", "rgb(0, 0, 255)"),
        ("lineClamp", "ellipsis auto 3", "3 auto"),
        ("lineClamp", "no-ellipsis 4", "4 no-ellipsis"),
        ("lineClamp", "none", "none"),
        ("webkitLineClamp", "2", "2"),
        ("outlineWidth", "2.5px", "2px"),
        ("fontSizeAdjust", "cap-height calc(-0.5)", "cap-height 0"),
        (
            "textShadow",
            "1px 1px calc(-5em)",
            "rgb(0, 0, 255) 1px 1px 0px",
        ),
        (
            "animationTimingFunction",
            "linear(0, 0.5 25% 75%, 1), steps(calc(1), jump-none)",
            "linear(0 0%, 0.5 25%, 0.5 75%, 1 100%), steps(2, jump-none)",
        ),
        (
            "transitionTimingFunction",
            "cubic-bezier(calc(-2), 0.5, 1, 2)",
            "cubic-bezier(0, 0.5, 1, 2)",
        ),
    ] {
        all_say(page, &[(&of(name, given), want)]);
    }
}
#[test]
fn what_makes_no_sense_is_left_out_of_a_style() {
    for (name, given) in [
        ("colorScheme", "only normal"),
        ("colorScheme", "light only dark"),
        ("animationTimingFunction", "linear(0)"),
        ("animationTimingFunction", "steps(1, jump-none)"),
        ("backgroundImage", "radial-gradient(circle 10%, red, blue)"),
        (
            "backgroundImage",
            "radial-gradient(ellipse 10px, red, blue)",
        ),
        ("backgroundImage", "cross-fade(101% red, green)"),
        ("transitionDelay", "calc(sign(50%) * 1s)"),
        ("transform", "rotate(calc(sign(50%) * 1deg))"),
    ] {
        let look = format!("t.style.{name} = '{given}'; t.style.{name}");
        all_say("<p id=t></p>", &[(&look, "")]);
    }
    let good = "radial-gradient(closest-side circle at 0% 0%, red, blue)";
    let look = format!("t.style.backgroundImage = '{good}'; t.style.backgroundImage != ''");
    all_say("<p id=t></p>", &[(&look, "true")]);
}
#[test]
fn a_question_about_what_is_not_there_is_answered_with_no() {
    let page = "<style>#t { --a: if(style(--no: var(--no)): 1; else: 2) }</style><p id=t></p>";
    all_say(page, &[("cs.getPropertyValue('--a')", "2")]);
}
#[test]
fn a_part_of_a_text_only_takes_what_makes_sense_there() {
    let page = "<style>
        #t { list-style: inside } #u { margin: 1px }
        #t::marker { display: none; position: absolute; color: rgb(1, 2, 3) }
        #u::first-line { margin: 3px; opacity: .5 }
        #u::first-letter { margin: 3px; transform: scale(2) }
        </style><ul><li id=t>x<li id=o>y</ul><p id=u>z</p>";
    let of = |e: &str, part: &str, name: &str| format!("getComputedStyle({e}, '::{part}').{name}");
    all_say(
        page,
        &[
            (&of("t", "marker", "display"), "inline"),
            (&of("o", "marker", "display"), "block"),
            (&of("t", "marker", "position"), "static"),
            (&of("t", "marker", "color"), "rgb(1, 2, 3)"),
            (&of("t", "marker", "unicodeBidi"), "isolate"),
            (&of("u", "first-line", "marginTop"), "0px"),
            (&of("u", "first-line", "opacity"), "0.5"),
            (&of("u", "first-letter", "marginTop"), "3px"),
            (&of("u", "first-letter", "transform"), "none"),
        ],
    );
}
#[test]
fn a_question_is_about_what_a_script_says_now_and_not_about_a_fragment() {
    let page = "<video id=t muted></video><p id=p></p>";
    let muted = "t.muted = false; const a = t.matches(':muted'); t.muted = true;
        [a, t.matches(':muted')].join()";
    let scope =
        "const f = new DocumentFragment; f.append(p); f.querySelectorAll(':scope > p').length";
    all_say(page, &[(muted, "false,true"), (scope, "0")]);
    all_say(
        page,
        &[("CSS.supports('selector(::selection:hover)')", "false")],
    );
}
#[test]
fn what_is_held_between_two_keyframes_is_laid_out_there() {
    let page = "<style>
        @keyframes a { from { width: 0 } to { width: 90px } }
        @keyframes b { 50% { --w: initial } to { --w: 9px } }
        p { width: 10px; animation: a 3s linear paused; animation-delay: calc(var(--at) * -1s) }
        #u { animation-timing-function: steps(3, jump-start) }
        #o { --w: 5px; width: var(--w); animation: b 100s linear -75s paused }
        </style><p id=t style='--at: 1'></p><p id=u style='--at: 0'></p>
        <p id=v style='--at: 3'></p><p id=o></p>";
    all_say(
        page,
        &[("[t, u, v, o].map(e => e.offsetWidth).join()", "30,30,10,9")],
    );
}
#[test]
fn links_and_buttons_have_the_colors_that_the_system_says() {
    let page =
        "<style>:root { color-scheme: dark } i { color: linktext; border: 1px solid buttonborder }
        </style><a id=t href=x>x</a><i id=i>x</i><button id=b>x</button>";
    let same = "[getComputedStyle(i).color == cs.color, cs.color != 'rgb(0, 0, 238)',
        getComputedStyle(i).borderTopColor == getComputedStyle(b).borderTopColor].join()";
    all_say(page, &[(same, "true,true,true")]);
}
#[test]
fn what_the_end_of_a_sheet_cuts_off_is_closed() {
    let of = |css: &str| {
        format!(
            "const s = document.createElement('style'); s.textContent = '{css}';
             document.head.append(s); s.sheet.cssRules[0].style.getPropertyValue('--a')"
        )
    };
    for (css, want) in [
        ("p { --a: foo\\\\", "foo\u{fffd}"),
        ("p { --a: url(foo\\\\", "url(foo\u{fffd})"),
        ("p { --a: \"foo\\\\", "\"foo\""),
    ] {
        all_say("<p id=t></p>", &[(&of(css), want)]);
    }
}
#[test]
fn an_address_that_a_property_starts_with_is_whole() {
    let look = "CSS.registerProperty({ name: '--a', syntax: '<url>', inherits: false,
        initialValue: 'url(x.png)' }); cs.getPropertyValue('--a').endsWith('/x.png\")')
        && cs.getPropertyValue('--a').length > 14";
    all_say(
        "<base href='https://a.example/b/'><p id=t></p>",
        &[(look, "true")],
    );
}
#[test]
fn an_import_that_does_not_count_brings_no_layer() {
    let page = "<style>
        @import url(data:text/css,) layer(b) (min-width: 1px);
        @import url(data:text/css,) layer(a);
        @import url(data:text/css,) layer(b) (max-width: 1px);
        @layer a { #t { color: rgb(1, 1, 1) } } @layer b { #t { color: rgb(2, 2, 2) } }
        </style><p id=t>x</p>";
    all_say(page, &[("cs.color", "rgb(1, 1, 1)")]);
    let other = page.replace("(min-width: 1px)", "(max-width: 1px)");
    all_say(&other, &[("cs.color", "rgb(2, 2, 2)")]);
}
#[test]
fn a_shadow_root_leaves_its_sheets_behind_but_not_for_a_template() {
    let page = "<div id=t></div><template id=p></template>";
    let look = "const r = t.attachShadow({ mode: 'open' }), s = new CSSStyleSheet;
        r.adoptedStyleSheets = [s]; const all = r.adoptedStyleSheets, was = [];
        p.content.append(t); was.push(all.length);
        document.implementation.createHTMLDocument().body.append(t); was.push(all.length);
        was.join()";
    all_say(page, &[(look, "1,0")]);
}
#[test]
fn how_something_moves_is_not_itself_moved() {
    let look = "t.animate([{ transitionDuration: '1s', color: 'red' }, { transitionDuration: '2s',
        color: 'red' }], { duration: 9, fill: 'both' }); cs.transitionDuration + cs.color";
    all_say("<p id=t>x</p>", &[(look, "0srgb(255, 0, 0)")]);
}
#[test]
fn what_an_animation_takes_from_further_out_is_not_what_it_has_come_to() {
    let page = "<style>
        @keyframes a { from { line-height: inherit; border-left-width: inherit } to { line-height: 20px; border-left-width: 10px } }
        div { line-height: 100px; border: 30px solid }
        p { border: 2px solid; animation: a 4s linear -2s paused }
        </style><div><p id=t>x</p></div>";
    all_say(page, &[("cs.lineHeight + cs.borderLeftWidth", "60px20px")]);
}
#[test]
fn a_frame_whose_sheets_come_to_ask_for_its_size_is_told_it() {
    let page = "<iframe id=t width=500 srcdoc='<style>p { color: rgb(1, 1, 1) }</style>
        <style id=s media=print>p { color: rgb(2, 2, 2) }</style><p>x</p>'></iframe>";
    let look = "const w = t.contentWindow, d = w.document, p = d.querySelector('p');
        const was = [w.getComputedStyle(p).color, w.innerWidth > 450];
        t.width = 400; d.getElementById('s').media = '(max-width: 450px)';
        [...was, w.getComputedStyle(p).color].join()";
    all_say(page, &[(look, "rgb(1, 1, 1),true,rgb(2, 2, 2)")]);
}
#[test]
fn a_marker_goes_back_to_what_is_usual_for_it() {
    let page =
        "<style>li::marker { font-variant-numeric: revert; text-transform: unset; color: red }
        ul { text-transform: uppercase }</style><ul><li id=t>x</ul>";
    let of = |name: &str| format!("getComputedStyle(t, '::marker').{name}");
    let numbers = of("fontVariantNumeric");
    all_say(
        page,
        &[
            (&numbers, "tabular-nums"),
            (&of("textTransform"), "uppercase"),
        ],
    );
}
#[test]
fn an_animation_is_held_between_what_functions_of_the_page_say() {
    let page = "<style>@function --a() { result: 0px } @function --b() { result: 100px }
        @keyframes k { from { width: --a() } to { width: --b() } }
        p { animation: k 10s linear -4s paused }</style><p id=t>x</p>";
    all_say(page, &[("cs.width", "40px")]);
}
#[test]
fn what_is_counted_is_not_asked_for_with_a_fraction() {
    let of = |q: &str| format!("matchMedia('({q}), not all and ({q})').matches");
    all_say(
        "<p id=t>x",
        &[
            (&of("color: 1"), "true"),
            (&of("color: 1.0"), "false"),
            (&of("min-monochrome: 1.0"), "false"),
            (&of("width: 1.5px"), "true"),
            ("matchMedia('(scan)').matches", "false"),
        ],
    );
}
#[test]
fn features_of_a_font_are_told_in_the_shortest_way_in_a_rule_for_it() {
    let page = "<style>@font-face { font-family: a; src: url(a); font-feature-settings: 'smcp' off, 'liga' 1 }</style><p id=t>x";
    let said = "[...document.fonts][0].featureSettings";
    all_say(page, &[(said, "\"smcp\" 0, \"liga\"")]);
}

#[test]
fn a_path_is_told_from_where_it_begins_to_count_and_has_to_be_one() {
    all_say(
        "<svg><path id=t style='d:path(\"m 10 5  h 40 z l 1 2\")'></path></svg>",
        &[
            ("cs.d", "path(\"M 10 5 H 50 Z L 11 7\")"),
            ("t.style.d", "path(\"m 10 5 h 40 Z l 1 2\")"),
            ("CSS.supports('d','path(\"5 5\")')", "false"),
            ("t.style.d='none';cs.d", "none"),
        ],
    );
}
#[test]
fn rounds_that_pile_up_go_on_from_where_the_last_one_ended() {
    let held = |syntax: &str, from: &str, to: &str| {
        format!(
            "CSS.registerProperty({{name: '--v', syntax: '{syntax}', inherits: false,
             initialValue: '{from}'}}); const a = t.animate({{'--v': ['{from}', '{to}']}},
             {{duration: 1000, iterations: 3, iterationComposite: 'accumulate'}});
             a.pause(); a.currentTime = 2500;
             a.effect.iterationComposite + ' ' + cs.getPropertyValue('--v')"
        )
    };
    for (syntax, from, to, want) in [
        ("<length>", "0px", "100px", "250px"),
        ("<number>#", "0, 50", "100, 100", "250, 275"),
        (
            "<transform-list>",
            "translateX(0px) scale(3)",
            "translateX(100px) scale(4)",
            "translateX(250px) scale(9.5)",
        ),
        (
            "<transform-function>",
            "translateX(0px)",
            "translateX(100px)",
            "translateX(250px)",
        ),
    ] {
        let told = says("<p id=t></p>", &held(syntax, from, to));
        assert_eq!(told, format!("accumulate {want}"), "{syntax}");
    }
}
#[test]
fn a_box_that_a_script_holds_between_two_sizes_is_as_large_as_that() {
    let page = "<style>@keyframes grow { from { width: 200px } to { width: 100px } }
        div { container-type: inline-size; animation: grow 1s linear paused }
        p { color: rgb(1, 1, 1) } @container (width < 160px) { p { color: rgb(2, 2, 2) } }
        </style><div id=box><p id=t></p></div>";
    let look = "const was = cs.color; box.getAnimations()[0].currentTime = 500;
        [was, cs.color, box.offsetWidth].join()";
    all_say(page, &[(look, "rgb(1, 1, 1),rgb(2, 2, 2),150")]);
}
#[test]
fn a_type_need_not_say_all_there_is_to_say() {
    let page = "<style>@property --a <length>: 3px; @property --b { syntax: '<length>' }
        #t { --b: red; color: rgb(3, 3, 3); height: var(--b, 7px) }</style><p id=t></p>";
    let look = "[cs.getPropertyValue('--a'), cs.getPropertyValue('--b'), cs.height,
        document.styleSheets[0].cssRules[1].cssText].join()";
    let want = "3px,,7px,@property --b { syntax: \"<length>\"; inherits: true; }";
    all_say(page, &[(look, want)]);
}
#[test]
fn sizes_that_hang_on_other_things_come_to_what_those_are() {
    let page = "<style>@property --c { syntax: '<color>'; inherits: true; initial-value: red }
        body { margin: 0; writing-mode: vertical-rl; text-orientation: upright; font-size: 20px }
        #t { width: 3ch; color-scheme: dark; --c: canvas; background-color: var(--c) }
        #f { writing-mode: horizontal-tb; float: left }
        #i { width: 1px; min-width: calc(50px - 0%) }</style>
        <p id=t></p><div id=f><div id=i></div></div>";
    let look = "[cs.width, cs.backgroundColor, cs.getPropertyValue('--c'), f.offsetWidth,
        matchMedia('(max-aspect-ratio: 0/0)').matches].join('|')";
    // A zero that stands goes down as far as this font goes above and below a
    // line, which is 22 pixels at this size.
    let want = "66px|rgb(18, 18, 18)|rgb(18, 18, 18)|50|true";
    all_say(page, &[(look, want)]);
}
#[test]
fn what_a_variable_has_instead_must_be_able_to_stand_in_a_declaration() {
    let good = |v: &str| says("", &format!("CSS.supports('color', '{v}')"));
    assert_eq!(good("var(--a, (;))"), "true");
    assert_eq!(good("var(--a,)"), "true");
    for v in ["var(--a, ;)", "var(--a, !)", "var(--a, !important)"] {
        assert_eq!(good(v), "false", "{v}");
    }
}
#[test]
fn an_important_layer_that_is_reverted_leaves_what_earlier_layers_say() {
    let body = "<style>@layer { #t { color: green } }
        @layer { #t { color: red !important; color: revert-layer !important } }
        @layer { #t { color: red; color: red !important } }</style><p id=t>";
    assert_eq!(says(body, "cs.color"), "rgb(0, 128, 0)");
}
#[test]
fn a_slot_that_was_given_an_empty_slot_has_nothing() {
    let asks = |given: &str| {
        let body = format!(
            "<div id=o><template shadowrootmode=open><div id=h
            ><template shadowrootmode=open><style>slot {{ color: red }}
            :has-slotted {{ color: green }}</style><slot></slot></template><slot></slot></div>
            </template>{given}</div>"
        );
        let script = "var h = document.getElementById('o').shadowRoot.getElementById('h');
            getComputedStyle(h.shadowRoot.querySelector('slot')).color";
        says(&body, script)
    };
    assert_eq!(asks("<b></b>"), "rgb(0, 128, 0)");
    assert_eq!(asks(""), "rgb(255, 0, 0)");
}
#[test]
fn the_accent_of_an_element_is_a_color_like_any_other() {
    let body = "<style>div { accent-color: #261200; color: rgb(1, 2, 3) }
        #t { background: AccentColor; fill: AccentColorText }</style>";
    let asks = |style: &str, name: &str| {
        let body = format!("{body}<div><p id=t style='{style}'>");
        says(&body, &format!("cs.{name}"))
    };
    assert_eq!(asks("", "backgroundColor"), "rgb(38, 18, 0)");
    assert_eq!(asks("", "fill"), "rgb(255, 255, 255)");
    let own = "color: red; accent-color: currentcolor";
    assert_eq!(asks(own, "backgroundColor"), "rgb(255, 0, 0)");
    // One that names itself is that of what is around it.
    let same = "accent-color: AccentColor";
    assert_eq!(asks(same, "backgroundColor"), "rgb(38, 18, 0)");
    let round = "color: AccentColor; accent-color: currentcolor";
    assert_eq!(asks(round, "color"), "rgb(1, 2, 3)");
}
#[test]
fn descendants_follow_changes_to_the_details_slot_alone() {
    let body = "<style>
        details { color: black }
        details::details-content { color: blue }
        .hot::details-content { color: red }
        </style><details id=t open><summary>label</summary><div><b>text</b></div></details>";
    let script = "const child = getComputedStyle(t.querySelector('b'));
        const label = getComputedStyle(t.querySelector('summary'));
        const before = child.color;
        t.className = 'hot';
        const changed = child.color, summary = label.color;
        t.className = '';
        [before, changed, summary, child.color].join('|')";
    assert_eq!(
        says(body, script),
        "rgb(0, 0, 255)|rgb(255, 0, 0)|rgb(0, 0, 0)|rgb(0, 0, 255)"
    );
}

#[test]
fn a_slot_has_more_to_say_than_the_tree_within_what_is_slotted() {
    let look = "const r = t.attachShadow({mode: 'open'});
        r.innerHTML = '<style>::slotted(span) { color: green }</style><slot></slot>';
        const b = t.firstChild, s = b.attachShadow({mode: 'open'});
        s.innerHTML = '<style>:host { color: red; top: 1px }</style>';
        [getComputedStyle(b).color, getComputedStyle(b).top].join()";
    assert_eq!(
        says("<div id=t><span>x</span></div>", look),
        "rgb(0, 128, 0),1px"
    );
}
#[test]
fn symbols_say_only_what_does_not_go_without_saying() {
    let look = "t.style.content = `counter(a, symbols(symbolic 'symbols(symbolic ')) 'b'`;
        const said = t.style.content;
        t.style.cursor = 'linear-gradient(red), pointer';
        [said, t.style.cursor].join('|')";
    assert_eq!(
        says("<div id=t></div>", look),
        "counter(a, symbols(\"symbols(symbolic \")) \"b\"|"
    );
}
#[test]
fn a_rule_for_passing_into_another_page_takes_no_words_that_mean_something_else() {
    let of = |types: &str| {
        format!(
            "(() => {{ const s = new CSSStyleSheet; s.replaceSync('@view-transition {{ types: {types} }}'); \
             return s.cssRules[0].types.join('|') }})()"
        )
    };
    all_say(
        "<p id=t>x",
        &[
            (&of("abc xyz"), "abc|xyz"),
            (&of("abc\\\\ xyz"), "abc xyz"),
            (&of("nOnE"), ""),
            (&of("abc none"), ""),
            (&of("abc -ua-x"), ""),
            (&of("abc -uA-x"), "abc|-uA-x"),
            (&of("abc, def"), ""),
        ],
    );
}

#[test]
fn old_color_attributes_follow_html_while_style_uses_css() {
    let body = "<hr id=t color=' TrAnSpArEnT '>";
    all_say(
        body,
        &[
            (
                "[cs.color, cs.borderTopStyle].join()",
                "rgb(128, 128, 128),solid",
            ),
            ("t.style.color='transparent'; cs.color", "rgba(0, 0, 0, 0)"),
            (
                "t.setAttribute('color', ' #abc '); cs.color",
                "rgb(170, 187, 204)",
            ),
            (
                "t.setAttribute('color', 'abc'); cs.color",
                "rgb(10, 11, 12)",
            ),
            (
                "t.setAttribute('color', 'chucknorris'); cs.color",
                "rgb(192, 0, 0)",
            ),
            (
                "t.setAttribute('color', 'Green'); cs.color",
                "rgb(0, 128, 0)",
            ),
            (
                "t.setAttribute('color', ''); cs.color",
                "rgb(128, 128, 128)",
            ),
        ],
    );
    assert_eq!(super::color::legacy("🟠f").as_deref(), Some("#00000f"));
    assert_eq!(
        super::color::legacy(&"f".repeat(200)),
        super::color::legacy(&"f".repeat(128))
    );
}
