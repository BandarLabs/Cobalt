//! No-JavaScript Internet Archive adapter backed by its public JSON APIs.
use kobo_json::Value;
use kobo_web_document::Url;
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Page {
    Search(String),
    Item(String),
}
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}
fn escape(s: &str) -> String {
    s.chars().take(1024).fold(String::new(), |mut o, c| {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
        o
    })
}
impl Page {
    pub fn for_url(url: &Url) -> Option<Self> {
        if url.origin() != "https://archive.org" {
            return None;
        }
        let text = url.to_string();
        let path = url.path().split(['?', '#']).next()?;
        if matches!(path, "/search" | "/search.php") {
            let query = text.split_once('?')?.1.split('&').find_map(|pair| {
                pair.strip_prefix("query=")
                    .or_else(|| pair.strip_prefix("q="))
            })?;
            let q = decode(query)?;
            if q.len() > 512 {
                return None;
            }
            return Some(Self::Search(q));
        }
        let id = path.strip_prefix("/details/")?.trim_end_matches('/');
        if !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            Some(Self::Item(id.into()))
        } else {
            None
        }
    }
    pub fn endpoint(&self) -> String {
        match self{Self::Search(q)=>format!("https://archive.org/advancedsearch.php?q={}&output=json&rows=20&fl%5B%5D=identifier&fl%5B%5D=title&fl%5B%5D=creator",encode(&format!("({q}) AND mediatype:texts"))),Self::Item(id)=>format!("https://archive.org/metadata/{id}")}
    }
    pub fn render(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        if bytes.len() > 2 * 1024 * 1024 {
            return None;
        }
        let json = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        let mut out=String::from("<!doctype html><title>Internet Archive</title><h1>Internet Archive</h1><p>Cobalt native view from Internet Archive's public API. Not the JavaScript website.</p>");
        match self {
            Self::Search(q) => {
                out.push_str(&format!("<h2>Search: {}</h2>", escape(q)));
                let docs = json.get("response")?.get("docs")?.as_array()?;
                if docs.is_empty() {
                    out.push_str("<p>No results returned.</p>");
                }
                for d in docs.iter().take(20) {
                    let Some(id) = d.get("identifier").and_then(Value::as_str) else {
                        continue;
                    };
                    if id.len() > 128
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    {
                        continue;
                    }
                    let title = d.get("title").and_then(Value::as_str).unwrap_or(id);
                    out.push_str(&format!(
                        "<p><a href='https://archive.org/details/{}'>{}</a></p>",
                        encode(id),
                        escape(title)
                    ));
                }
                out.push_str("<p>First 20 results. Refine the query to narrow the search.</p>");
            }
            Self::Item(id) => {
                let meta = json.get("metadata")?;
                let title = meta.get("title").and_then(Value::as_str).unwrap_or(id);
                out.push_str(&format!("<h2>{}</h2>", escape(title)));
                let mut count = 0;
                for file in json.get("files")?.as_array()?.iter().take(4096) {
                    let Some(name) = file.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let size = file
                        .get("size")
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse::<u64>().ok());
                    let private = file
                        .get("private")
                        .is_some_and(|v| v.as_str() == Some("true") || *v == Value::Bool(true));
                    if private
                        || name.len() > 512
                        || name.to_ascii_lowercase().ends_with("_encrypted.epub")
                        || name.to_ascii_lowercase().ends_with("_lcp.epub")
                        || !name.to_ascii_lowercase().ends_with(".epub")
                    {
                        continue;
                    }
                    count += 1;
                    let label = size.map_or("size unknown".into(), |n| {
                        let tenths = (u128::from(n) * 10 + 524_288) / 1_048_576;
                        format!("{}.{} MiB", tenths / 10, tenths % 10)
                    });
                    if size.is_some_and(|n| n > super::downloads::BOOK_LIMIT as u64) {
                        out.push_str(&format!(
                            "<p>{}: {}. Above the 4 MiB download limit.</p>",
                            escape(name),
                            label
                        ));
                    } else {
                        out.push_str(&format!("<p><a href='https://archive.org/download/{}/{}'>Download EPUB: {}</a> ({})</p>",encode(id),encode(name),escape(name),label));
                    }
                    if count >= 40 {
                        break;
                    }
                }
                if count == 0 {
                    out.push_str("<p>No unrestricted EPUB was listed. Borrowing, account login, DRM and controlled lending are not supported here.</p>");
                }
                out.push_str("<p>Downloads save first. Choose Open in Cobalt reader after saving. Availability and rights are determined by Internet Archive.</p>");
            }
        }
        Some(out.into_bytes())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_archive_origin_and_valid_identifiers() {
        assert!(
            Page::for_url(&Url::parse("https://archive.org/details/book-1").unwrap()).is_some()
        );
        for u in [
            "https://archive.org.evil.test/details/book",
            "http://archive.org/details/book",
            "https://archive.org/details/a/b",
        ] {
            assert!(Page::for_url(&Url::parse(u).unwrap()).is_none());
        }
    }
    #[test]
    fn search_escapes_untrusted_titles_and_query() {
        let p = Page::Search("a&b".into());
        assert!(p.endpoint().contains("a%26b"));
        let html = String::from_utf8(
            p.render(
                br#"{"response":{"docs":[{"identifier":"book","title":"<script>bad</script>"}]}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
    }
    #[test]
    fn private_and_oversize_files_are_not_download_links() {
        let p = Page::Item("book".into());
        let html=String::from_utf8(p.render(br#"{"metadata":{"title":"Book"},"files":[{"name":"ok.epub","size":"4194304"},{"name":"over.epub","size":"4194305"},{"name":"private.epub","private":true},{"name":"big.epub","size":"999999999"}]}"#).unwrap()).unwrap();
        assert!(html.contains("Download EPUB: ok.epub"));
        assert!(!html.contains("private.epub"));
        assert!(!html.contains("Download EPUB: over.epub"));
        assert!(!html.contains("Download EPUB: big.epub"));
    }
}
