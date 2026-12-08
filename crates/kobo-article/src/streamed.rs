//! Pages that arrive in pieces, put together the way their own script would.
//!
//! A page served by React as it renders, which is every Next.js site and
//! many others, sends what is ready first and the rest as it comes. Where a
//! part is not ready yet the page holds a place for it: an empty
//! `<template id="B:0">` between `<!--$?-->` and `<!--/$-->`, often with a
//! stand-in beside it. The part follows later in the same download, inside
//! `<div hidden id="S:0">`, with a line of script, `$RC("B:0","S:0")`, that
//! moves it into its place and throws the stand-in away. A part that only
//! fills a hole is held by `<template id="P:2">` and moved by
//! `$RS("S:2","P:2")`.
//!
//! A browser has run those lines before anyone sees the page. A download
//! has not, so the article sits in the page hidden, and a reader-mode
//! extractor rightly leaves hidden things out: what it found on one such
//! page was the stand-in, an invisible `x`, and that went out as the book.
//! So the moves are made here, before anything else reads the page. They
//! are made by matching names alone, never by running the page's script,
//! and a hidden part whose place cannot be found is shown where it is,
//! which puts it after the page's header and loses nothing.

use dom_query::{Document, NodeRef};

/// The most parts a page may be put together from. A long article with
/// comments is a few dozen; past this the rest stay as they arrived.
const MAX_PARTS: usize = 4096;

/// Puts the hidden parts of a page that arrived in pieces into their
/// places, as the page's script would have, and answers how many it moved
/// or showed. A page that did not arrive in pieces is left as it was.
pub fn assemble(document: &Document) -> usize {
    let mut done = 0;
    // A part may hold the place of another that comes after it, so each
    // round takes the parts in the order they arrived, and rounds go on
    // while any part is left.
    while done < MAX_PARTS {
        let parts = hidden_parts(document);
        if parts.is_empty() {
            break;
        }
        for (part, id) in parts.into_iter().take(MAX_PARTS - done) {
            place(document, &part, &id);
            done += 1;
        }
    }
    done
}

/// The hidden parts still waiting for their places, with the number each
/// is known by.
fn hidden_parts(document: &Document) -> Vec<(NodeRef<'_>, String)> {
    document
        .select("div[hidden][id]")
        .nodes()
        .iter()
        .filter_map(|node| {
            let id = node.attr("id")?;
            let number = id.strip_prefix("S:")?.to_owned();
            Some((*node, number))
        })
        .collect()
}

/// Moves the part numbered `number` into its place, or shows it where it is
/// when the page has no place for it.
fn place(document: &Document, part: &NodeRef<'_>, number: &str) {
    if let Some(boundary) = template(document, &format!("B:{number}")) {
        drop_stand_in(&boundary);
        move_children_before(part, &boundary);
        boundary.remove_from_parent();
        part.remove_from_parent();
    } else if let Some(hole) = template(document, &format!("P:{number}")) {
        move_children_before(part, &hole);
        hole.remove_from_parent();
        part.remove_from_parent();
    } else {
        part.remove_attr("hidden");
    }
}

/// The empty template that holds the place named `id`.
fn template<'a>(document: &'a Document, id: &str) -> Option<NodeRef<'a>> {
    document
        .select("template")
        .nodes()
        .iter()
        .find(|node| node.attr("id").as_deref() == Some(id))
        .copied()
}

/// Removes what a boundary shows until its part arrives: everything after
/// its template up to the comment that closes it, stepping over boundaries
/// inside it. Nothing is removed when no closing comment is found, since
/// then what follows is not known to be a stand-in.
fn drop_stand_in(boundary: &NodeRef<'_>) {
    let mut stand_in = Vec::new();
    let mut depth = 0usize;
    let mut next = boundary.next_sibling();
    while let Some(node) = next {
        if node.is_comment() {
            match comment_of(&node).as_str() {
                "/$" if depth == 0 => {
                    for node in stand_in {
                        NodeRef::remove_from_parent(&node);
                    }
                    return;
                }
                "/$" => depth -= 1,
                "$" | "$?" | "$!" => depth += 1,
                _ => {}
            }
        }
        stand_in.push(node);
        next = node.next_sibling();
    }
}

/// What a comment says, without its `<!--` and `-->`.
fn comment_of(node: &NodeRef<'_>) -> String {
    let html = node.html();
    html.trim()
        .strip_prefix("<!--")
        .and_then(|rest| rest.strip_suffix("-->"))
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Moves every child of `from` to just before `place`, in order.
fn move_children_before(from: &NodeRef<'_>, place: &NodeRef<'_>) {
    if let Some(first) = from.first_child() {
        place.insert_siblings_before(&first);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assembled(html: &str) -> (String, usize) {
        let document = Document::from(html);
        let moved = assemble(&document);
        let body = document.select("body").inner_html().to_string();
        (body, moved)
    }

    #[test]
    fn a_part_takes_its_place_and_the_stand_in_goes() {
        let (body, moved) = assembled(
            "<body><header>Site</header><!--$?--><template id=\"B:0\"></template>\
             <div class=\"loading\">x</div><!--/$--><footer>End</footer>\
             <script>$RC(\"B:0\",\"S:0\")</script>\
             <div hidden id=\"S:0\"><article><p>The story.</p></article></div></body>",
        );
        assert_eq!(moved, 1);
        assert!(!body.contains("loading"), "{body}");
        assert!(!body.contains("hidden"), "{body}");
        assert!(!body.contains("<template"), "{body}");
        let story = body.find("The story.").expect("the story is in the page");
        assert!(body.find("Site").unwrap() < story, "{body}");
        assert!(story < body.find("End").unwrap(), "{body}");
    }

    #[test]
    fn a_part_inside_a_part_is_put_in_its_place_too() {
        let (body, moved) = assembled(
            "<body><!--$?--><template id=\"B:0\"></template><!--/$-->\
             <div hidden id=\"S:0\"><main><h1>Title</h1><!--$?--><template id=\"B:1\">\
             </template><p>Loading…</p><!--/$--><p>After.</p></main></div>\
             <div hidden id=\"S:1\"><p>The body of the story.</p></div></body>",
        );
        assert_eq!(moved, 2);
        assert!(!body.contains("Loading"), "{body}");
        let title = body.find("Title").unwrap();
        let story = body.find("The body of the story.").unwrap();
        let after = body.find("After.").unwrap();
        assert!(title < story && story < after, "{body}");
        assert!(!body.contains("hidden"), "{body}");
    }

    #[test]
    fn a_hole_is_filled_by_its_part() {
        let (body, _) = assembled(
            "<body><div><template id=\"P:2\"></template></div>\
             <div hidden id=\"S:2\"><p>Filled.</p></div></body>",
        );
        assert_eq!(body, "<div><p>Filled.</p></div>");
    }

    #[test]
    fn a_stand_in_holding_its_own_boundary_goes_whole() {
        let (body, _) = assembled(
            "<body><!--$?--><template id=\"B:0\"></template>\
             <div>outer<!--$--><span>inner</span><!--/$--></div><!--$--><i>still</i><!--/$-->\
             <!--/$--><p>kept</p><div hidden id=\"S:0\"><p>Real.</p></div></body>",
        );
        assert!(!body.contains("outer") && !body.contains("still"), "{body}");
        assert!(body.contains("Real.") && body.contains("kept"), "{body}");
    }

    #[test]
    fn a_part_with_no_place_is_shown_where_it_is() {
        let (body, moved) =
            assembled("<body><p>Head</p><div hidden id=\"S:9\"><p>Orphan.</p></div></body>");
        assert_eq!(moved, 1);
        assert_eq!(body, "<p>Head</p><div id=\"S:9\"><p>Orphan.</p></div>");
    }

    #[test]
    fn a_boundary_without_its_closing_comment_keeps_what_follows() {
        let (body, _) = assembled(
            "<body><!--$?--><template id=\"B:0\"></template><p>Next.</p>\
             <div hidden id=\"S:0\"><p>Real.</p></div></body>",
        );
        assert!(body.contains("Next.") && body.contains("Real."), "{body}");
    }

    #[test]
    fn a_page_that_did_not_arrive_in_pieces_is_left_as_it_was() {
        let html = "<body><div hidden id=\"menu\"><a href=\"/\">Home</a></div>\
                    <template id=\"row\"><li></li></template><p>Story.</p></body>";
        let document = Document::from(html);
        let before = document.html().to_string();
        assert_eq!(assemble(&document), 0);
        assert_eq!(document.html().to_string(), before);
    }
}
