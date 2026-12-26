use super::*;

/// Names links and pictures so that a test can see which were kept.
struct Named;

impl Resolve for Named {
    fn link(&mut self, href: &str) -> Option<String> {
        if let Some(id) = href.strip_prefix('#') {
            return Some(format!("@7#{id}"));
        }
        (!href.starts_with("http")).then(|| format!("@{}", href.len()))
    }

    fn picture(&mut self, source: &str) -> Option<String> {
        (!source.contains("missing")).then(|| "@1".to_owned())
    }
}

fn cleaned(source: &str) -> Page {
    clean(source, Rules::default(), &mut Named)
}

fn html(source: &str) -> String {
    cleaned(source).html
}

#[test]
fn only_the_article_of_a_page_is_read() {
    let page = cleaned(
        "<html><head><title>Bowline &amp; more</title><style>p{}</style></head><body>\
         <nav>Menu</nav><main><p>Outside</p><div id=\"mw-content-text\"><p>A <b>loop</b>.</p>\
         <div class=\"navbox\"><div>Knots</div></div></div>after</main></body></html>",
    );
    assert_eq!(page.title, "Bowline & more");
    assert_eq!(page.html, "<p>A <b>loop</b>.</p>");
    assert_eq!(page.letters, 5);
}

#[test]
fn a_row_that_only_plays_a_sound_is_left_out_with_its_bullet() {
    assert_eq!(
        html(
            "<ul><li>/haʊs/</li><li><span> </span><table class=\"audiotable\"><tbody><tr>\
             <td>Audio (US)</td><td>(<a href=\"x.ogg\">file</a>)</td></tr></tbody></table></li></ul>"
        ),
        "<ul><li>/haʊs/</li></ul>"
    );
}

#[test]
fn loose_words_are_given_a_paragraph_and_divisions_end_one() {
    assert_eq!(
        html("<div>one<div>two</div> three </div>four"),
        "<p>one</p><p>two</p><p>three</p><p>four</p>"
    );
}

#[test]
fn elements_left_open_are_closed_where_a_browser_would() {
    assert_eq!(
        html("<p>a<p>b<ul><li>c<li>d<ul><li>e</ul></ul>f"),
        "<p>a</p><p>b</p><ul><li>c</li><li>d<ul><li>e</li></ul></li></ul><p>f</p>"
    );
    assert_eq!(html("<b>a<p>b"), "<p><b>a</b></p><p>b</p>");
}

#[test]
fn several_paragraphs_in_an_item_become_its_lines() {
    assert_eq!(
        html("<ul><li><p>a</p><p>b</p></li></ul>"),
        "<ul><li>a<br>b</li></ul>"
    );
}

#[test]
fn links_keep_their_words_whether_or_not_they_lead_anywhere() {
    assert_eq!(
        html("<p>See <a href=\"Knot\">the knot</a> or <a href=\"https://x.org\">a site</a>.</p>"),
        "<p>See <a href=\"@4\">the knot</a> or a site.</p>"
    );
}

#[test]
fn a_link_round_a_whole_card_leads_there_from_each_of_its_paragraphs() {
    assert_eq!(
        html("<a href=\"Knot\"><div>One</div><p>two</p></a><p>three</p>"),
        "<p><a href=\"@4\">One</a></p><p><a href=\"@4\">two</a></p><p>three</p>"
    );
}

#[test]
fn a_name_is_kept_when_the_page_links_to_it_and_put_on_the_words_it_names() {
    assert_eq!(
        html("<p id=\"x1\">a<sup><a href=\"#n1\">1</a></sup></p><ol><li id=\"n1\">note</li></ol>"),
        "<p>a<sup><a href=\"@7#n1\">1</a></sup></p>\
         <ol><li><span id=\"n1\"></span>note</li></ol>"
    );
    let all = clean(
        "<dl><dt id=\"open\">open()</dt><dd>Opens.</dd></dl>",
        Rules { keep_ids: true },
        &mut Named,
    );
    assert_eq!(
        all.html,
        "<dl><dt><b><span id=\"open\"></span>open()</b></dt><dd>Opens.</dd></dl>"
    );
}

#[test]
fn headings_are_listed_with_the_name_that_reaches_them() {
    let page = clean(
        "<h1>Top</h1><h2 id=\"a\"><a class=\"header\" href=\"#a\">First <code>x</code></a></h2>\
         <section id=\"b\"><h2>Second<a class=\"headerlink\" href=\"#b\">P</a></h2><p>t</p></section>\
         <h3><span class=\"mw-headline\" id=\"c\">Third</span></h3><h2></h2>",
        Rules { keep_ids: true },
        &mut Named,
    );
    let seen: Vec<_> = page
        .headings
        .iter()
        .map(|heading| (heading.level, heading.id.as_str(), heading.text.as_str()))
        .collect();
    assert_eq!(
        seen,
        vec![
            (1, "s-1", "Top"),
            (2, "a", "First x"),
            (2, "b", "Second"),
            (3, "c", "Third"),
        ]
    );
    for (_, id, _) in seen {
        assert!(
            page.html.contains(&format!("<span id=\"{id}\"></span>")),
            "{id}"
        );
    }
}

#[test]
fn a_box_of_facts_is_read_after_the_introduction() {
    let page = html(
        "<table class=\"infobox\"><tr><th colspan=\"2\">Bowline</th></tr>\
         <tr><td colspan=\"2\"><img src=\"a.jpg\" width=\"250\" height=\"188\"></td></tr>\
         <tr><th>Category</th><td>Loop</td></tr></table><p>A knot.</p><h2>History</h2><p>Old.</p>",
    );
    let lead = page.find("A knot.").expect("the introduction is kept");
    let label = page.find("Category").expect("the box is kept");
    let history = page.find("History").expect("the heading is kept");
    assert!(lead < label && label < history, "{page}");
    assert!(
        page.contains("<tr><td>Category</td><td>Loop</td></tr>"),
        "{page}"
    );
    assert!(page.contains("<p><b>Bowline</b></p>"), "{page}");
    assert!(page.contains("<img src=\"@1\" alt=\"\">"), "{page}");
}

#[test]
fn a_table_keeps_its_rows_and_flattens_what_a_cell_cannot_hold() {
    assert_eq!(
        html(
            "<table><caption>Uses</caption><tbody><tr><th>Name</th><th>Use</th></tr>\
             <tr><td>A<td><ul><li>x</li><li>y</li></ul></table>"
        ),
        "<p><b>Uses</b></p><table><tr><th>Name</th><th>Use</th></tr>\
         <tr><td>A</td><td>x \u{b7} y</td></tr></table>"
    );
    assert_eq!(
        html("<table><tr><td>a<table><tr><td>b</td></tr></table></td><td>c</td></tr></table>d"),
        "<table><tr><td>a b</td><td>c</td></tr></table><p>d</p>"
    );
}

#[test]
fn a_listing_keeps_its_lines_even_when_it_was_laid_out_in_a_table() {
    let listing = "<table class=\"highlighttable\"><tr><td class=\"linenos\">1\n2</td>\
         <td class=\"code\"><pre><span class=\"k\">if</span> a &lt; b:\n\tpass\n</pre></td></tr></table>";
    assert_eq!(html(listing), "<pre>if a &lt; b:\n    pass</pre>");
    assert_eq!(
        html("<table><tr><td><pre>x  y</pre></td></tr></table><p>z</p>"),
        "<pre>x  y</pre><p>z</p>"
    );
}

#[test]
fn a_formula_is_carried_over_without_its_picture_or_its_styles() {
    assert_eq!(
        html(
            "<p>So <span class=\"mwe-math-mathml-a11y\" style=\"display: none;\">\
             <math class=\"x\" alttext=\"a\"><mi>a<!-- a --></mi></math></span>\
             <img class=\"mwe-math-fallback-image-inline\" src=\"m.svg\"> holds.</p>"
        ),
        "<p>So <math alttext=\"a\"><mi>a</mi></math> holds.</p>"
    );
}

#[test]
fn small_pictures_and_ones_left_out_are_passed_over() {
    assert_eq!(html("<img src=\"i.png\" width=\"16\" height=\"16\">"), "");
    assert_eq!(
        html("<p>a<img src=\"missing.svg\" alt=\"b\">c</p>"),
        "<p>ac</p>"
    );
    assert_eq!(
        html("<p>a<img src=\"p.png\" alt=\"A &quot;b&quot;\">c</p>"),
        "<p>a</p><img src=\"@1\" alt=\"A &quot;b&quot;\"><p>c</p>"
    );
}

#[test]
fn every_tag_that_is_opened_is_closed_whatever_the_page_does() {
    for page in [
        "<table><tr><td><b>a",
        "</p></div></table>a</b>",
        "<ul><table><tr><li>a</table>b",
        "<h2>a<p>b</h2>c",
        "<pre>a<b>c",
        "<td>a</td><tr>b",
        "<dl><dt>a<dd>b<dt>c",
        "<blockquote>a<ul>b</blockquote>c",
        "<a href=\"x\">a<div>b</a>c",
    ] {
        let html = html(page);
        let mut open = Vec::new();
        for token in Tokens::new(&html) {
            match token {
                Token::Open(inside) if !is_void(&tag_name(inside)) => open.push(tag_name(inside)),
                Token::Close(inside) => assert_eq!(open.pop(), Some(tag_name(inside)), "{html}"),
                _ => {}
            }
        }
        assert!(open.is_empty(), "{page} left {open:?} open in {html}");
    }
}

#[test]
fn escapes_in_addresses_are_undone() {
    assert_eq!(percent_decoded("Knot%20%C3%A9"), "Knot é");
    assert_eq!(percent_decoded("100%"), "100%");
    assert_eq!(percent_decoded("%zz"), "%zz");
}
