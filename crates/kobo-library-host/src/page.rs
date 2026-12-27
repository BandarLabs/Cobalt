//! A page cut down to its article, and cut into parts when it is long.

use crate::markup::escape_into;

/// One heading of the page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Heading {
    pub level: u8,
    /// The name a link reaches it by.
    pub id: String,
    pub text: String,
}

/// A place the page can be cut in two.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Cut {
    pub(crate) at: usize,
    /// The lists, tables and quotations open there, outermost first, with how
    /// many items a numbered list has had.
    pub(crate) open: Vec<(&'static str, u32)>,
    pub(crate) heading: bool,
}

/// A page once it has been cut down.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    /// The title the page gives itself.
    pub title: String,
    pub html: String,
    pub headings: Vec<Heading>,
    /// How many letters and figures the page has.
    pub letters: usize,
    pub(crate) cuts: Vec<Cut>,
}

impl Page {
    /// Puts the page's title at its head, when the page has none of its own.
    pub fn head(&mut self, title: &str) {
        if self.headings.iter().any(|heading| heading.level == 1) {
            return;
        }
        let mut head = String::from("<h1>");
        for character in title.chars() {
            escape_into(&mut head, character);
        }
        head.push_str("</h1>");
        for cut in &mut self.cuts {
            cut.at += head.len();
        }
        self.html.insert_str(0, &head);
    }

    /// The page as parts of at most `most` bytes, cut between two blocks and
    /// before a heading where there is one.
    #[must_use]
    pub fn parts(&self, most: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut from = 0;
        let mut opening = String::new();
        // Room for the tags that reopen a list cut in the middle.
        let room = most.saturating_sub(256).max(1);
        while self.html.len() - from > room {
            let reach = from + room;
            let later = |cut: &&Cut| cut.at > from && cut.at <= reach;
            let cut = self
                .cuts
                .iter()
                .rev()
                .find(|cut| later(cut) && cut.heading && cut.at > from + room / 2)
                .or_else(|| self.cuts.iter().rev().find(later))
                .or_else(|| self.cuts.iter().find(|cut| cut.at > from));
            let Some(cut) = cut else { break };
            let mut part = std::mem::take(&mut opening);
            part.push_str(&self.html[from..cut.at]);
            for (tag, _) in cut.open.iter().rev() {
                part.push_str(&format!("</{tag}>"));
            }
            out.push(bounded(part, most));
            for (tag, count) in &cut.open {
                if *tag == "ol" {
                    opening.push_str(&format!("<ol start=\"{}\">", count + 1));
                } else {
                    opening.push_str(&format!("<{tag}>"));
                }
            }
            from = cut.at;
        }
        opening.push_str(&self.html[from..]);
        out.push(bounded(opening, most));
        out
    }
}

/// A part that could not be cut to size is stopped at one, and says so.
fn bounded(mut part: String, most: usize) -> String {
    const NOTE: &str = "<p>The rest of this table or listing is too long for the reader.</p>";
    if part.len() <= most {
        return part;
    }
    let reach = most.saturating_sub(NOTE.len() + 64);
    let mut end = (0..=reach)
        .rev()
        .find(|at| part.is_char_boundary(*at))
        .unwrap_or(0);
    // Never inside a tag or an escape.
    if let Some(open) = part[..end].rfind(['<', '&']) {
        if !part[open..end].contains(['>', ';']) {
            end = open;
        }
    }
    let kind = ["pre", "table"].into_iter().find(|tag| {
        part[..end].matches(&format!("<{tag}>")).count()
            > part[..end].matches(&format!("</{tag}>")).count()
    });
    part.truncate(end);
    if let Some(kind) = kind {
        part.push_str(&format!("</{kind}>"));
    }
    part.push_str(NOTE);
    part
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_without_a_heading_of_its_own_is_given_its_title() {
        let mut page = Page {
            html: "<p>a</p><p>b</p>".into(),
            cuts: vec![Cut {
                at: 8,
                open: Vec::new(),
                heading: false,
            }],
            ..Page::default()
        };
        page.head("Q & A");
        assert_eq!(page.html, "<h1>Q &amp; A</h1><p>a</p><p>b</p>");
        assert_eq!(&page.html[page.cuts[0].at..], "<p>b</p>");
    }

    #[test]
    fn a_long_page_is_cut_between_blocks_and_reopens_the_list_it_was_in() {
        let mut html = String::from("<ol>");
        let mut cuts = Vec::new();
        for count in 0..200 {
            cuts.push(Cut {
                at: html.len(),
                open: vec![("ol", count)],
                heading: false,
            });
            html.push_str("<li>an item of a list</li>");
        }
        html.push_str("</ol>");
        let page = Page {
            html,
            cuts,
            ..Page::default()
        };
        let parts = page.parts(1024);
        assert!(parts.len() > 3);
        assert!(parts.iter().all(|part| part.len() <= 1024));
        assert!(parts[0].ends_with("</li></ol>"));
        let first = parts[0].matches("<li>").count();
        assert!(parts[1].starts_with(&format!("<ol start=\"{}\">", first + 1)));
        let items: usize = parts.iter().map(|part| part.matches("<li>").count()).sum();
        assert_eq!(items, 200, "no item is lost or repeated");
    }

    #[test]
    fn a_listing_too_long_to_cut_says_that_it_stops() {
        let page = Page {
            html: format!("<pre>{}</pre>", "&amp;".repeat(2000)),
            ..Page::default()
        };
        let parts = page.parts(1000);
        assert_eq!(parts.len(), 1);
        assert!(parts[0].len() <= 1000);
        assert!(parts[0].contains("&amp;</pre><p>The rest"));
    }
}
