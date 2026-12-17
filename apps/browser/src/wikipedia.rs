//! On Vector pages the language list alone can exhaust Reader's link budget.
//! Keep the article and move the long lead infobox below the introduction.
use kobo_web_document::Url;

pub(super) fn article(url: &Url, bytes: &[u8]) -> Option<Vec<u8>> {
    if !url.host().ends_with(".wikipedia.org")
        || !url.path().starts_with("/wiki/")
        || url.query().is_some()
    {
        return None;
    }
    let html = std::str::from_utf8(bytes).ok()?;
    let title = element(html, "<title>", "</title>")?;
    let main = element(html, "<main ", "</main>")?;
    let heading = element(main, "<h1 ", "</h1>")?;
    let (_, body) = main.split_once("id=\"mw-content-text\"")?;
    let start = body.find("<section data-mw-section-id=\"0\"")?;
    let (lead, rest) = body[start..].split_once("</section>")?;
    let mut page = format!("<!doctype html><html><head>{title}</head><body><main>{heading}");
    if let Some((before, after)) = lead.split_once("<table class=\"infobox") {
        let (table, prose) = after.split_once("</table>")?;
        if table.contains("<table") || !prose.trim_start().starts_with("<p") {
            return None;
        }
        let (section, info) = before.split_at(before.find('>')? + 1);
        page.push_str(section);
        page.push_str(prose);
        page.push_str(info);
        page.push_str("<table class=\"infobox");
        page.push_str(table);
        page.push_str("</table>");
    } else {
        page.push_str(lead);
    }
    page.push_str("</section>");
    page.push_str(rest);
    page.push_str("</body></html>");
    Some(page.into_bytes())
}

fn element<'a>(html: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = &html[html.find(open)?..];
    start.get(..start.find(close)? + close.len())
}

#[test]
fn vector_keeps_the_lead_links_and_moves_the_infobox_after_them() {
    let html=br#"<title>Town</title><main id="content"><h1 id="heading">Town</h1><nav>Languages</nav><div id="mw-content-text"><section data-mw-section-id="0"><table class="infobox"><tr><td>Map</td></tr></table><p>In <a href="/wiki/France">France</a>.</p></section><section>History</section></div></main>"#;
    let wiki = Url::parse("https://en.wikipedia.org/wiki/Town").unwrap();
    let page = String::from_utf8(article(&wiki, html).unwrap()).unwrap();
    assert!(page.find("/wiki/France").unwrap() < page.find("infobox").unwrap());
    assert!(page.contains("History") && !page.contains("Languages"));
    assert!(article(&Url::parse("https://other.org/wiki/Town").unwrap(), html).is_none());
    assert!(article(&wiki, &html[..html.len() / 2]).is_none());
}
