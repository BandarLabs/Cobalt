//! The list of pages inside one issue.
//!
//! The Library keeps a METS file beside each issue. It says a great deal about
//! how the pages were scanned; all this application needs from it is the name
//! of each page's picture, in order, and whether its words were read.

/// One page of an issue.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    /// The name its files share, such as "0753".
    pub name: String,
    pub has_words: bool,
}

/// More pages than any issue has. It bounds what a damaged file can ask for.
const MOST_PAGES: usize = 200;

/// The pages named in a METS file, in the order they were printed.
///
/// An empty list means the file was not one of these, and the caller says so.
pub fn pages(file: &str) -> Vec<Page> {
    let mut pages: Vec<Page> = Vec::new();
    let mut words = std::collections::BTreeSet::new();
    for address in file.split("href=\"").skip(1) {
        let Some(name) = address.split('"').next() else {
            continue;
        };
        let name = name.rsplit('/').next().unwrap_or(name);
        let Some((stem, kind)) = name.rsplit_once('.') else {
            continue;
        };
        if !is_page_name(stem) {
            continue;
        }
        match kind {
            "jp2" if pages.len() < MOST_PAGES && pages.iter().all(|page| page.name != stem) => {
                pages.push(Page {
                    name: stem.to_owned(),
                    has_words: false,
                });
            }
            "xml" => {
                words.insert(stem.to_owned());
            }
            _ => {}
        }
    }
    for page in &mut pages {
        page.has_words = words.contains(&page.name);
    }
    pages
}

/// Whether a name is safe to put into an address.
pub fn is_page_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 24
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_are_listed_once_each_in_the_order_they_were_printed() {
        let file = r#"<fileGrp><file><FLocat xlink:href="0004.tif"/></file>
            <file><FLocat xlink:href="0004.jp2"/></file><file><FLocat xlink:href="0004.xml"/></file>
            <file><FLocat xlink:href="./0005.jp2"/></file><file><FLocat xlink:href="0004.jp2"/></file>"#;
        assert_eq!(
            pages(file),
            [
                Page {
                    name: "0004".to_owned(),
                    has_words: true
                },
                Page {
                    name: "0005".to_owned(),
                    has_words: false
                },
            ]
        );
    }

    #[test]
    fn a_file_of_another_kind_has_no_pages() {
        assert!(pages("<html>Page not found</html>").is_empty());
        assert!(pages("").is_empty());
        assert!(pages(r#"<a href="0004.jp2?x=1&y"/><a href="b c.jp2"/>"#).is_empty());
    }
}
