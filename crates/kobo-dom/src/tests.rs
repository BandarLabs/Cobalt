use super::parse::{parse_fragment, parse_fragment_unless, HtmlParser, Reading, Step};
use super::write::{inner_html, outer_html, Options};
use super::*;

const SCRIPTING: Reading = Reading {
    scripting: true,
    shadows: false,
    inert: false,
    registry: None,
};

pub(crate) fn page(html: &str) -> (Dom, NodeId) {
    let mut dom = Dom::new();
    let doc = dom.make_document(DocumentData {
        html: true,
        content_type: "text/html".into(),
        url: "about:blank".into(),
        base: None,
        charset: "UTF-8".into(),
        quirks: Quirks::No,
        template_owner: None,
        has_window: true,
        registry: PAGE_REGISTRY,
        declarative_shadows: true,
        realm: 0,
    });
    let mut p = HtmlParser::new(doc, SCRIPTING);
    p.push(html);
    while p.step(&mut dom) != Step::Hungry {}
    p.end(&mut dom);
    (dom, doc)
}
fn shown(dom: &Dom, n: NodeId) -> String {
    outer_html(dom, n, &Options::default()).to_str()
}

#[test]
fn a_page_reads_and_writes_back() {
    let (dom, doc) = page("<!DOCTYPE html><title>a&amp;b</title><p id=x>one<p>two<br>");
    assert_eq!(
        shown(&dom, doc),
        "<!DOCTYPE html><html><head><title>a&amp;b</title></head><body><p id=\"x\">one</p><p>two<br></p></body></html>"
    );
    let x = dom.by_id(doc, &"x".into()).unwrap();
    assert_eq!(dom.text_of(x).to_str(), "one");
}

#[test]
fn a_script_can_write_text_that_is_read_right_behind_it() {
    let mut dom = Dom::new();
    let (template, _) = page("");
    drop(template);
    let doc = dom.make_document(DocumentData {
        html: true,
        content_type: "text/html".into(),
        url: "about:blank".into(),
        base: None,
        charset: "UTF-8".into(),
        quirks: Quirks::No,
        template_owner: None,
        has_window: true,
        registry: PAGE_REGISTRY,
        declarative_shadows: true,
        realm: 0,
    });
    let mut p = HtmlParser::new(doc, SCRIPTING);
    p.push("<body>a<script>1</script>d");
    assert!(matches!(p.step(&mut dom), Step::Script(_)));
    p.begin_script();
    p.write("b<i>");
    assert_eq!(p.step(&mut dom), Step::Hungry);
    p.write("c</i>");
    p.end_script();
    assert_eq!(p.step(&mut dom), Step::Hungry);
    p.end(&mut dom);
    let body = dom.body(doc).unwrap();
    let html = inner_html(&dom, body, &Options::default()).to_str();
    assert_eq!(html, "a<script>1</script>b<i>c</i>d");
}

#[test]
fn a_fragment_is_read_as_if_inside_its_context() {
    let (mut dom, doc) = page("<table id=t></table>");
    let t = dom.by_id(doc, &"t".into()).unwrap();
    let before = dom.table_len();
    let f = parse_fragment(&mut dom, t, &"<tr><td>x".into(), SCRIPTING);
    assert_eq!(shown(&dom, f), "<tbody><tr><td>x</td></tr></tbody>");
    dom.replace_all(t, Some(f));
    assert_eq!(
        shown(&dom, t),
        "<table id=\"t\"><tbody><tr><td>x</td></tr></tbody></table>"
    );
    assert!(dom.table_len() > before && dom.node(dom.first(t).unwrap()).connected);
}

#[test]
fn ranges_follow_what_happens_to_the_text() {
    let (mut dom, doc) = page("<p id=p>hello world</p>");
    let p = dom.by_id(doc, &"p".into()).unwrap();
    let t = dom.first(p).unwrap();
    let r = dom.new_range((t, 2), (t, 8));
    dom.replace_data(t, 0, 5, &"hi".into()).unwrap();
    assert_eq!(r.get(), ((t, 0), (t, 5)));
    let tail = dom.split_text(t, 3).unwrap();
    assert_eq!(r.get(), ((t, 0), (tail, 2)));
    dom.normalize(p);
    assert_eq!(r.get(), ((t, 0), (t, 5)));
    dom.remove(p);
    assert_eq!(r.get().0, (dom.body(doc).unwrap(), 0));
}

#[test]
fn a_range_goes_along_when_a_word_is_put_into_another_element() {
    let (mut dom, doc) = page("<p id=p>a<i>word</i>b</p><b id=b></b>");
    let [p, b] = ["p", "b"].map(|id| dom.by_id(doc, &id.into()).unwrap());
    let word = dom.next(dom.first(p).unwrap()).unwrap();
    let inside = dom.first(word).unwrap();
    let (around, within) = (
        dom.new_range((p, 1), (p, 2)),
        dom.new_range((inside, 1), (inside, 3)),
    );
    dom.insert_keeping_ranges(word, b, None);
    assert_eq!(around.get(), ((b, 0), (b, 1)));
    assert_eq!(within.get(), ((inside, 1), (inside, 3)));
}

#[test]
fn an_id_is_found_in_tree_order_and_forgotten_when_it_leaves() {
    let (mut dom, doc) = page("<p>1<p id=a>2<p>3");
    let id = Text::from("a");
    let second = dom.by_id(doc, &id).unwrap();
    let first = dom.prev(second).unwrap();
    dom.set_attr(first, local_name!("id"), id.clone());
    assert_eq!(dom.by_id(doc, &id), Some(first));
    dom.remove(first);
    assert_eq!(dom.by_id(doc, &id), Some(second));
    dom.remove_attr(second, &local_name!("id"));
    assert_eq!(dom.by_id(doc, &id), None);
}

#[test]
fn elements_outside_the_page_can_be_sorted_among_those_in_it() {
    let (mut dom, doc) = page("<p><p><p>");
    let first = dom.children(dom.body(doc).unwrap()).next().unwrap();
    let mut all: Vec<NodeId> = std::iter::successors(Some(first), |&n| dom.next(n)).collect();
    let inside = all.clone();
    all.extend((0..40).map(|_| dom.make_element(doc, tree::html_name("img"))));
    for a in &all {
        for b in &all {
            assert_eq!(dom.order(*a, *b), dom.order(*b, *a).reverse());
        }
    }
    all.reverse();
    let mut by_ranks = all.clone();
    all.sort_by(|&a, &b| dom.order(a, b));
    dom.sort(&mut by_ranks, |&n| n);
    assert_eq!(all, by_ranks);
    all.retain(|n| inside.contains(n));
    assert_eq!(all, inside);
}

#[test]
fn many_nodes_are_sorted_as_two_are_compared() {
    let html = "<div>a<p>b<i>c</i></div><!--d-->".repeat(30);
    let (dom, doc) = page(&html);
    let all: Vec<NodeId> = dom.descendants(doc).collect();
    let mut mixed: Vec<NodeId> = all.iter().copied().step_by(3).collect();
    let wanted = mixed.clone();
    mixed.reverse();
    let half = mixed.len() / 2;
    mixed.rotate_left(half);
    let mut few = mixed[..9].to_vec();
    dom.sort(&mut mixed, |&n| n);
    assert_eq!(mixed, wanted);
    dom.sort(&mut few, |&n| n);
    assert!(few.is_sorted_by_key(|n| all.iter().position(|a| a == n)));
}

#[test]
fn a_document_takes_one_root_and_no_text() {
    let (mut dom, doc) = page("<!DOCTYPE html>");
    let div = dom.make_element(doc, tree::html_name("div"));
    let text = dom.make_text(doc, "x".into());
    assert_eq!(
        dom.check_insert(div, doc, None).unwrap_err().0,
        "HierarchyRequestError"
    );
    assert_eq!(
        dom.check_insert(text, doc, None).unwrap_err().0,
        "HierarchyRequestError"
    );
    let root = dom.document_element(doc).unwrap();
    assert!(dom.check_replace(div, doc, root).is_ok());
    assert!(dom.check_insert(root, div, None).is_ok());
    dom.append(root, div);
    assert_eq!(
        dom.check_insert(div, root, None).unwrap_err().0,
        "HierarchyRequestError"
    );
}

#[test]
fn a_very_deep_page_does_not_use_up_the_stack() {
    let (mut dom, doc) = page("");
    let mut at = dom.body(doc).unwrap();
    for _ in 0..200_000 {
        let n = dom.make_element(doc, tree::html_name("b"));
        dom.append(n, at);
        at = n;
    }
    let body = dom.body(doc).unwrap();
    let copy = dom.clone_node(body, None, true);
    assert_eq!(shown(&dom, copy).len(), 200_000 * 7 + 13);
}

fn xml_doc() -> (Dom, NodeId) {
    let mut dom = Dom::new();
    let doc = dom.make_document(DocumentData {
        html: false,
        content_type: "application/xml".into(),
        url: "about:blank".into(),
        base: None,
        charset: "UTF-8".into(),
        quirks: Quirks::No,
        registry: crate::NO_REGISTRY,
        declarative_shadows: false,
        template_owner: None,
        has_window: false,
        realm: 0,
    });
    (dom, doc)
}
fn xml_there_and_back(text: &str) -> Result<String, String> {
    let (mut dom, doc) = xml_doc();
    crate::xml::parse_document(&mut dom, doc, text)
        .map_err(|e| format!("{}:{} {}", e.line, e.column, e.what))?;
    let out = crate::write_xml::to_xml(&dom, doc, true)?;
    Ok(out.to_str())
}

#[test]
fn xml_is_the_same_after_reading_and_writing_it() {
    for t in [
        "<a/>",
        "<!DOCTYPE a><!-- x --><a b=\"1 &amp; 2\"><![CDATA[<&]]>t</a><?go on?>",
        "<a xmlns=\"u:1\" xmlns:p=\"u:2\"><p:b p:c=\"d\"/><e xmlns=\"\"/></a>",
    ] {
        assert_eq!(xml_there_and_back(t).unwrap(), t);
    }
}
#[test]
fn xml_that_is_not_well_formed_is_refused_with_its_place() {
    let err = |t: &str| xml_there_and_back(t).unwrap_err();
    assert!(err("<a>\n  <b></a>").starts_with("2:"));
    for t in [
        "",
        "x",
        "<a/><b/>",
        "<a b=1/>",
        "<a b='1' b='2'/>",
        "<p:a/>",
        "<a>&nbsp;</a>",
        "<a>]]></a>",
        "<a><!-- -- --></a>",
        " <?xml version='1.0'?><a/>",
        "<a xmlns:p='u' xmlns:q='u' p:x='1' q:x='2'/>",
    ] {
        assert!(xml_there_and_back(t).is_err(), "{t} was let through");
    }
}
#[test]
fn entities_of_an_xml_document_are_filled_in_but_cannot_fill_the_memory() {
    let t = "<!DOCTYPE a [<!ENTITY x '<b>&y;</b>'><!ENTITY y '1&#38;lt;2'>]><a c='&y;'>&x;</a>";
    let out = xml_there_and_back(t).unwrap();
    assert_eq!(out, "<!DOCTYPE a><a c=\"1&lt;2\"><b>1&lt;2</b></a>");
    assert!(xml_there_and_back("<!DOCTYPE a [<!ENTITY x '&x;'>]><a>&x;</a>").is_err());
    let mut bomb = String::from("<!DOCTYPE a [<!ENTITY e0 '0123456789'>");
    for i in 1..12 {
        let ten = format!("&e{};", i - 1).repeat(10);
        bomb.push_str(&format!("<!ENTITY e{i} '{ten}'>"));
    }
    bomb.push_str("]><a>&e11;</a>");
    assert!(xml_there_and_back(&bomb).is_err());
}
#[test]
fn very_deep_xml_does_not_use_up_the_stack() {
    let t = format!("{}{}", "<a>".repeat(50_000), "</a>".repeat(50_000));
    assert!(xml_there_and_back(&t).unwrap().ends_with("</a>"));
}

fn xpath(html: &str, expression: &str) -> String {
    let (dom, doc) = page(html);
    let x = match xpath::XPath::parse(expression) {
        Ok(x) => x,
        Err(e) => return format!("{e:?}"),
    };
    let svg = [ns!(svg)];
    match dom.xpath(&x, &svg[..x.prefixes.len()], doc) {
        Ok(xpath::Answer::Nodes(n)) => {
            let all: Vec<String> = n.iter().map(|&p| dom.xpath_text(p)).collect();
            all.join("|")
        }
        Ok(other) => other.text(&dom),
        Err(e) => format!("{e:?}"),
    }
}

#[test]
fn xpath_finds_nodes_by_name_place_and_condition() {
    let html =
        "<ul id=a><li>1<li class=x>2<li>3</ul><ul><li class=x>4<li>5</ul><svg><g>6</g></svg>";
    for (expression, found) in [
        ("//li", "1|2|3|4|5"),
        ("//LI[1]", "1|4"),
        ("(//li)[last()]", "5"),
        ("//li[position() > 1 and position() <= 3]", "2|3|5"),
        ("//li[@class = 'x']/following-sibling::li", "3|5"),
        ("//li[@class='x'][1]/preceding::*[1]", "1|3"),
        ("//ul[li = 4]/li[2]", "5"),
        ("//li[not(@class)][. < 5]/@id | //ul/@id", "a"),
        ("id('a')/li[last()]/ancestor::ul/@id", "a"),
        ("//*[contains(concat(' ', @class, ' '), ' x ')]", "2|4"),
        ("//g", ""),
        ("//s:g | //*[name() = 'g']", "6"),
        ("//li/../../ul[2]/li/text()", "4|5"),
        ("count(//li[2]/preceding-sibling::* | //li[1])", "2"),
        ("/html/body/ul[1]/li[2]/self::node()[@class]", "2"),
    ] {
        assert_eq!(xpath(html, expression), found, "{expression}");
    }
}

#[test]
fn xpath_reckons_as_its_standard_says() {
    for (expression, value) in [
        ("1 + 2 * 3 - 4 div 2", "5"),
        ("-5 mod 3", "-2"),
        ("- - 3", "3"),
        ("--'x' = 'x'", "false"),
        ("1 div 0", "Infinity"),
        ("0.1 + 0.2 > 0.3", "true"),
        ("number(' 12.50 ')", "12.5"),
        ("number('1e3')", "NaN"),
        ("round(-2.5)", "-2"),
        ("substring('12345', 1.5, 2.6)", "234"),
        ("substring('12345', 0, 3)", "12"),
        ("translate('bar', 'abc', 'AB')", "BAr"),
        ("normalize-space('  a  b ')", "a b"),
        ("substring-before('a:b:c', ':')", "a"),
        ("substring-after('a:b:c', ':')", "b:c"),
        ("//nothing = //nothing", "false"),
        ("not(//nothing) and true()", "true"),
        ("//p != 'a'", "true"),
        ("//p > 1", "false"),
        ("string(//p)", "a"),
        ("count('a')", "Type"),
        ("//p[", "Syntax"),
        ("p p", "Syntax"),
        ("frob()", "Syntax"),
        ("count()", "Syntax"),
        ("", "Syntax"),
    ] {
        let html = "<p>a</p><p>b</p>";
        assert_eq!(xpath(html, expression), value, "{expression}");
    }
}

#[test]
fn a_deeply_nested_xpath_is_refused_instead_of_running_out_of_stack() {
    let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
    assert_eq!(xpath("", &deep), "Syntax");
    assert_eq!(xpath("", &format!("{}1", "-".repeat(100_001))), "-1");
    assert_eq!(xpath("", &format!("1{}", " + 1".repeat(50_000))), "50001");
}

#[test]
fn a_very_deep_page_can_be_cut_out_of_and_put_back() {
    let (mut dom, doc) = page("<body>");
    let body = dom.body(doc).unwrap();
    let mut at = body;
    for _ in 0..50_000 {
        let next = dom.make_text(doc, "x".into());
        let div = dom.make_element(doc, tree::html_name("div"));
        dom.insert(next, div, None);
        dom.insert(div, at, None);
        at = div;
    }
    let range = dom.new_range((body, 0), (at, 1));
    let (start, end) = range.get();
    assert!(dom.order_points(start, end).is_lt());
    let taken = dom.take_contents(start, end, range::Take::Out).unwrap();
    assert_eq!(dom.text_of(body).len(), 0);
    let fragment = taken.fragment;
    assert_eq!(dom.text_of(fragment).len(), 50_000);
    dom.insert(fragment, body, None);
    assert_eq!(dom.text_of(body).len(), 50_000);
}

#[test]
fn an_end_of_a_range_stays_with_a_node_that_moves() {
    let (mut dom, doc) = page("<body><p id=a><b id=x>one</b></p><p id=b></p>");
    let by = |dom: &Dom, id: &str| dom.by_id(doc, &id.into()).unwrap();
    let (a, b, x) = (by(&dom, "a"), by(&dom, "b"), by(&dom, "x"));
    let text = dom.first(x).unwrap();
    let range = dom.new_range((text, 1), (text, 2));
    dom.move_before(x, b, None);
    assert_eq!(dom.parent(x), Some(b));
    assert_eq!(dom.first(a), None);
    assert_eq!(range.get(), ((a, 0), (a, 0)));
}

fn body(html: &str) -> String {
    let (dom, doc) = page(html);
    let root = dom.document_element(doc).unwrap();
    let body = dom.children(root).last().unwrap();
    inner_html(&dom, body, &Options::default()).to_str()
}

#[test]
fn what_arrives_late_goes_where_a_place_is_kept_for_it() {
    assert_eq!(
        body("<p>a<?marker name=\"x\">c</p><template for=x>b</template>"),
        "<p>abc</p>"
    );
    assert_eq!(
        body("<p>a<?start name=\"x\">old<?end>c</p><template for=x><b>b</template>"),
        "<p>a<b>b</b>c</p>"
    );
}

#[test]
fn a_late_template_without_a_place_stays_a_template() {
    let html = "<p><?marker name=\"y\"?></p><template for=\"x\">b</template>";
    assert_eq!(body(html), html);
}

#[test]
fn an_instruction_that_changes_its_name_keeps_the_place_of_the_new_one() {
    let (mut dom, doc) = page("<p><?marker name=\"x\"?></p>");
    let mark = dom
        .descendants(doc)
        .find(|&n| matches!(dom.node(n).data, Data::Instruction(_)))
        .unwrap();
    dom.replace_data(mark, 6, 1, &"y".into()).unwrap();
    let context = dom.parent(mark).unwrap();
    assert!(dom
        .begin_patch(context, &"x".into(), (mark, mark))
        .is_none());
    assert!(dom
        .begin_patch(context, &"y".into(), (mark, mark))
        .is_some());
}

#[test]
fn a_comment_that_begins_with_a_question_mark_is_no_instruction() {
    assert_eq!(
        body("<p><!--?a b--><?a b><?xml c></p>"),
        "<p><!--?a b--><?a b?><!--?xml c--></p>"
    );
}

#[test]
fn a_document_that_goes_as_a_whole_leaves_nothing_on_the_lists() {
    let (mut dom, doc) = page("<p id=\"x\">");
    let all: Vec<NodeId> = dom.descendants(doc).collect();
    for n in all {
        dom.free(n);
    }
    assert!(dom.with_id(&"x".into()).is_empty());
}

#[test]
fn a_page_of_tags_without_end_goes_no_deeper_than_all_do() {
    let depth = |dom: &Dom, n| dom.ancestors(n).count();
    let deep = |tags: &str, ends: &str| {
        let text = format!("<body>{}x{}<main>y", tags.repeat(3_000), ends.repeat(3_000));
        page(&text)
    };
    for (tags, ends) in [
        ("<div>", "</div>"),
        ("<b><i>", "</i></b>"),
        ("<ul><li>", "</li></ul>"),
    ] {
        let (dom, doc) = deep(tags, ends);
        let body = dom.body(doc).unwrap();
        assert_eq!(dom.text_of(body).to_str(), "xy");
        let main = dom
            .descendants(body)
            .find(|&n| dom.is_html(n, &local_name!("main")));
        // All that was opened is closed again, also what went beside.
        assert_eq!(depth(&dom, main.unwrap()), 3, "{tags}");
        let most = dom.descendants(body).map(|n| depth(&dom, n)).max();
        assert!(most.unwrap() <= 520, "{tags} {most:?}");
    }
    // Tables may go on inside of one another, but that is no reason to be slow.
    let (dom, doc) = deep("<table><tr><td>", "");
    assert_eq!(dom.text_of(doc).to_str(), "xy");
}

#[test]
fn elements_are_found_by_their_name_as_long_as_they_are_in_a_document() {
    let (mut dom, _) = page("<form name=a></form><input name=a><p name=b>");
    let named = |dom: &Dom, name: &str| {
        let mut found: Vec<NodeId> = dom.with_name(&name.into()).collect();
        found.sort_by(|&a, &b| dom.order(a, b));
        found
    };
    let a = named(&dom, "a");
    assert_eq!(a.len(), 2);
    let input = a[1];
    dom.set_attr(input, local_name!("name"), "b".into());
    assert_eq!(named(&dom, "a"), a[..1]);
    assert_eq!(named(&dom, "b").len(), 2);
    dom.remove(input);
    assert_eq!(named(&dom, "b").len(), 1);
    assert!(!dom.is_known(&"b".into()));
}
#[test]
fn a_tag_with_very_many_attributes_is_read_in_seconds() {
    let count = 200_000;
    let mut many = String::new();
    for i in 0..count {
        many += &format!(" a{i}={i}");
    }
    let start = std::time::Instant::now();
    let (dom, doc) = page(&format!("<p id=p{many} a7=no A3=no>x<p id=q a0=other>"));
    assert!(start.elapsed().as_secs() < 10);
    let of = |id: &str| dom.by_id(doc, &id.into()).expect("it is in the page");
    let both = [of("p"), of("q")];
    let attrs = &dom.element(both[0]).expect("a paragraph").attrs;
    // The first of two with one name counts.
    assert_eq!(attrs.len(), count + 1);
    for i in [0, 3, 7, 31, 32, 33, count - 1] {
        let name = LocalName::from(format!("a{i}"));
        let value = dom.attr(both[0], &name).expect("it was in the tag");
        assert!(value.eq_str(&i.to_string()));
    }
    let other = dom.attr(both[1], &LocalName::from("a0"));
    assert!(other.is_some_and(|v| v.eq_str("other")));
}

#[test]
fn the_root_of_a_node_is_known_wherever_it_goes() {
    let host = "<div><template shadowrootmode=open><p><i>a</i></p>\
        <div><template shadowrootmode=open><q></q></template></div></template></div>";
    let (mut dom, doc) = page(&format!("{host}<section><b><u>c</u></b></section>"));
    let named = |dom: &Dom, name: &str| {
        let mut all = Vec::new();
        let mut trees = vec![doc];
        while let Some(t) = trees.pop() {
            for n in dom.descendants(t) {
                trees.extend(dom.element(n).and_then(|e| e.shadow));
                all.push(n);
            }
        }
        let mut all = all.into_iter();
        all.find(|&n| dom.is_html(n, &LocalName::from(name)))
            .unwrap()
    };
    let check = |dom: &Dom, all: &[NodeId]| {
        for &n in all {
            assert_eq!(dom.root(n), dom.ancestors(n).last().unwrap_or(n));
        }
    };
    let all: Vec<NodeId> = ["p", "i", "q", "section", "b", "u"]
        .iter()
        .map(|name| named(&dom, name))
        .collect();
    let [p, i, q, section, b, u] = all[..] else {
        unreachable!()
    };
    check(&dom, &all);
    assert_eq!(dom.root(u), doc);
    let (outer, inner) = (dom.root(p), dom.root(q));
    assert!(outer != doc && inner != doc && outer != inner);
    dom.move_before(b, p, None);
    check(&dom, &all);
    assert_eq!((dom.root(b), dom.root(u)), (outer, outer));
    dom.move_before(b, section, None);
    check(&dom, &all);
    assert_eq!(dom.root(u), doc);
    // A host that goes takes its shadow trees along, and brings them back.
    let host = dom.shadow(outer).unwrap().host;
    dom.remove(host);
    check(&dom, &all);
    dom.insert(host, b, None);
    check(&dom, &all);
    assert_eq!((dom.root(i), dom.root(q)), (outer, inner));
    dom.remove(section);
    check(&dom, &all);
    assert_eq!(dom.root(u), section);
}

#[test]
fn the_roots_of_all_elements_of_a_deep_page_are_found_at_once() {
    let (mut dom, doc) = page("<div></div>");
    let mut at = dom.descendants(doc).last().unwrap();
    for _ in 0..100_000 {
        let next = dom.clone_node(at, None, false);
        dom.insert(next, at, None);
        at = next;
    }
    // Each on its own way up is five thousand million steps.
    let begun = std::time::Instant::now();
    assert!(dom.descendants(doc).all(|n| dom.root(n) == doc));
    assert!(begun.elapsed().as_secs() < 2);
}

#[test]
fn reading_stops_in_between_when_every_control_is_compared_with_all_around_it() {
    let (mut dom, first) = page("");
    let like = dom.document(first).unwrap().clone();
    let doc = dom.make_document(like);
    let mut p = HtmlParser::new(doc, SCRIPTING);
    let levels = 24_000;
    p.push(&"<x-own><input>".repeat(levels));
    let (mut steps, mut before, mut most) = (0, 0, 0);
    while p.has_text() {
        assert!(matches!(p.step(&mut dom), Step::More | Step::Hungry));
        most = most.max(p.looks());
        let now = dom.table_len();
        assert!(now > before, "it goes on");
        (steps, before) = (steps + 1, now);
    }
    // That is one control, or two, at the bottom: all together it is 300
    // million looks.
    assert!(most < 400_000, "{most}");
    assert!(steps > 500, "{steps}");
    let is_there = |n: &NodeId| dom.is_html(*n, &local_name!("input"));
    assert_eq!(dom.descendants(doc).filter(is_there).count(), levels);
}
#[test]
fn a_piece_of_a_page_that_nobody_waits_for_any_more_is_not_read_to_the_end() {
    let (mut dom, doc) = page("<div></div>");
    let div = dom.descendants(doc).last().unwrap();
    let html = "<x-own><input>".repeat(6000).into();
    let asked = std::cell::Cell::new(0);
    let over = || {
        asked.set(asked.get() + 1);
        asked.get() == 20
    };
    let f = parse_fragment_unless(&mut dom, div, &html, SCRIPTING, &over);
    assert_eq!(asked.get(), 20);
    let made = dom.descendants(f).count();
    assert!((1000..6000).contains(&made), "{made}");
}

#[test]
fn inserting_a_fragment_and_moving_one_child_updates_each_index() {
    let (mut dom, doc) = page("<main></main>");
    let body = dom.body(doc).unwrap();
    let host = dom.first(body).unwrap();
    let fragment = dom.make_fragment(doc);
    let a = dom.make_element(doc, crate::tree::html_name("form"));
    let b = dom.make_element(doc, crate::tree::html_name("div"));
    let key = Text::from("item");
    for child in [a, b] {
        dom.set_attr(child, local_name!("name"), key.clone());
        dom.set_attr(child, local_name!("id"), key.clone());
        dom.append(child, fragment);
    }
    assert!(dom.with_id(&key).is_empty());
    dom.append(fragment, host);
    assert_eq!(dom.by_id(doc, &key), Some(a));
    assert_eq!(dom.with_name(&key).count(), 2);
    assert!(dom.is_known(&key));
    dom.insert(b, host, Some(a));
    assert_eq!(dom.by_id(doc, &key), Some(b));
    dom.remove(a);
    assert_eq!(dom.with_name(&key).collect::<Vec<_>>(), [b]);
    dom.remove_attr(b, &local_name!("id"));
    assert!(dom.with_id(&key).is_empty());
}
