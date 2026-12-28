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
    let options = Options {
        fonts: Some(Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(Nothing));
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    p.run(Duration::from_millis(50));
    let start = "var t = document.getElementById('t'), cs = t && getComputedStyle(t);
        var error = f => { try { f(); return 'none' } catch (e) { return e.name } };";
    p.eval(&format!("{start}{script}"))
        .unwrap_or_else(|e| format!("{e:?}"))
}
fn all_say(body: &str, cases: &[(&str, &str)]) {
    for (script, want) in cases {
        assert_eq!(says(body, script), *want, "{script}");
    }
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
