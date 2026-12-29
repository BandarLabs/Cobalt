//! Only Markdown fragments have their own raw HTML rules. A stray less-than
//! sign in an EPUB or a standalone web page still belongs to the HTML reader.
use std::borrow::Cow;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Dialect {
    CommonMark,
    Extended,
}

impl Dialect {
    pub(super) fn literal_inline(self, raw: &str) -> bool {
        if self == Self::CommonMark {
            return false;
        }
        // pulldown-cmark recognizes the newer CommonMark comment grammar.
        // GFM 0.29 treats malformed inline comments as visible punctuation.
        if let Some(body) = raw.strip_prefix("<!--") {
            return body.strip_suffix("-->").is_none_or(|body| {
                body.starts_with('>')
                    || body.starts_with("->")
                    || body.ends_with('-')
                    || body.contains("--")
            });
        }
        filtered(raw)
    }

    /// Markdown already identified an HTML block. An opening tag that never
    /// finishes has no visible text, even across lines. Stop at the fragment
    /// boundary so the next Markdown paragraph remains intact.
    pub(super) fn fragment(self, source: &str) -> Cow<'_, str> {
        // Standalone script and stylesheet blocks remain non-reading content.
        let first = source.trim_start();
        if named(first, "script") || named(first, "style") {
            return Cow::Borrowed(source);
        }
        let mut output = String::new();
        let mut copied = 0;
        let mut rest = source;
        while let Some(at) = rest.find('<') {
            let tag = &rest[at..];
            if let Some(after) = crate::html::skip_bracketed(tag) {
                rest = after;
                continue;
            }
            let start = source.len() - tag.len();
            if !tag[1..]
                .trim_start_matches('/')
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
            {
                rest = &tag[1..];
                continue;
            }
            let Some(end) = tag_end(tag) else {
                if copied == 0 {
                    return Cow::Borrowed(&source[..start]);
                }
                output.push_str(&source[copied..start]);
                return Cow::Owned(output);
            };
            let (element, after) = tag.split_at(end);
            if self == Self::Extended && filtered(element) {
                output.push_str(&source[copied..start]);
                output.push_str("&lt;");
                output.push_str(&element[1..].replace('<', "&lt;"));
                copied = start + end;
            } else if element[..end - 1].contains('>') {
                // The HTML reader splits at the first closing bracket.
                output.push_str(&source[copied..start]);
                output.push_str(&element[..end - 1].replace('>', "&gt;"));
                output.push('>');
                copied = start + end;
            }
            rest = after;
        }
        if copied == 0 {
            Cow::Borrowed(source)
        } else {
            output.push_str(&source[copied..]);
            Cow::Owned(output)
        }
    }
}

fn named(tag: &str, name: &str) -> bool {
    let Some(tag) = tag.strip_prefix('<') else {
        return false;
    };
    let tag = tag.strip_prefix('/').unwrap_or(tag);
    tag.get(..name.len())
        .is_some_and(|value| value.eq_ignore_ascii_case(name))
        && tag
            .as_bytes()
            .get(name.len())
            .is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'>'))
}

fn filtered(tag: &str) -> bool {
    [
        "title",
        "textarea",
        "style",
        "xmp",
        "iframe",
        "noembed",
        "noframes",
        "script",
        "plaintext",
    ]
    .iter()
    .any(|name| named(tag, name))
}

/// Return the end of a tag, ignoring brackets inside quoted attributes.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in tag.bytes().enumerate() {
        match quote {
            Some(q) if byte == q => quote = None,
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None if byte == b'>' => return Some(at + 1),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::{read, Block};

    fn words(name: &str, text: &str) -> String {
        read(name, text.as_bytes())
            .unwrap()
            .blocks
            .iter()
            .filter_map(Block::text)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn unfinished_tags_end_at_the_markdown_boundary() {
        for file in ["book.md", "book.commonmark"] {
            for opening in [
                "<div class='coast'",
                "<div open",
                "<div data-x=\"a>b",
                "<div ?-<-",
            ] {
                assert_eq!(
                    words(file, &format!("{opening}\n*hidden*\n\nAfter.")),
                    "After."
                );
            }
            assert_eq!(
                words(file, "<div>Before <span class='a'\n\nAfter."),
                "Before After."
            );
            assert_eq!(words(file, "a < b"), "a < b");
            assert_eq!(
                words(file, "<div\n class='a>b'>Read this.</div>"),
                "Read this."
            );
        }
    }

    #[test]
    fn comment_rules_follow_the_file_dialect() {
        let source = "East <!--> West <!---> south.";
        assert_eq!(
            words("read.COMMONMARK?download=1", source),
            "East West south."
        );
        assert_eq!(words("read.md", source), source);
        for comment in ["<!-- bad -- dash -->", "<!-- bad--->"] {
            let line = format!("Read {comment} on");
            assert_eq!(words("read.markdown", &line), line);
            assert_eq!(words("read.commonmark", &line), "Read on");
        }
        assert_eq!(words("read.md", "Read <!-- a - b --> on"), "Read on");
    }

    #[test]
    fn unfinished_inline_markup_stops_at_the_paragraph() {
        let doc = read("book.md", b"Read <strong>this <title>\n\nNext.").unwrap();
        assert!(doc.rich[&0]
            .spans
            .iter()
            .any(|span| span.style.strong && span.text.contains("this")));
        assert!(!doc.rich.contains_key(&1));
    }

    #[test]
    fn filtered_elements_keep_their_spelling_without_affecting_nearby_content() {
        let source = "Read <TiTle> and </TITLE> outside <title-case>headings</title-case>.";
        assert_eq!(
            words("read.md", source),
            "Read <TiTle> and </TITLE> outside headings."
        );
        let fragment =
            "<blockquote>Say <XmP class='noun'>hello</XmP>. <!-- <xmp> --> </blockquote>";
        assert_eq!(
            words("read.md", fragment),
            "Say <XmP class='noun'>hello</XmP>."
        );
        assert_eq!(words("read.commonmark", fragment), "Say hello.");
        assert_eq!(
            words("read.md", "<style>ignored</style>\n\nAfter."),
            "After."
        );
    }
}
