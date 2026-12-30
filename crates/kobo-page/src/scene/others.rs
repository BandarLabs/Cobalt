//! What styles name in the drawing of another file: `url(file.svg#name)`.
//!
//! The file is one of the pictures of the page, so it is sent for once however
//! many name something in it, and only when one of them is painted.

use super::pictures::{Art, Gallery, Of};
use crate::page::{page, Page, Part};
use crate::url::Url;
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// Larger files are not looked into for a filter, and no more than so many.
const LARGEST: usize = 1 << 20;
const MANY: usize = 16;

/// The file an address leads to and the name in there. `None` for what is in
/// the page of the element itself.
pub(super) fn split(vm: &mut Vm, n: NodeId, address: &str) -> Option<(String, String)> {
    let (file, name) = address.split_once('#')?;
    if file.is_empty() || name.is_empty() || file.starts_with("data:") {
        return None;
    }
    let doc = page(vm).dom.node(n).doc;
    let base = crate::document::base_url(vm, doc);
    let file = Url::parse(file, Url::parse(&base, None).as_ref())?.without_fragment();
    let own = |u: &str| u.split('#').next() == Some(&*file);
    let dom = &page(vm).dom;
    if own(&base) || dom.document(doc).is_some_and(|d| own(&d.url)) {
        return None;
    }
    Some((file, name.to_string()))
}
/// The text of a file that is there already. One that is not is sent for.
fn text(vm: &mut Vm, file: &str) -> Option<Rc<str>> {
    match Of(vm).art(file)? {
        Art::Drawing { svg, .. } => Some(svg),
        Art::Pixels(_) => None,
    }
}
/// Whether there is an element of this kind and name in a file.
pub(super) fn has(vm: &mut Vm, file: &str, tag: &str, name: &str) -> bool {
    let Some(svg) = text(vm, file) else {
        return false;
    };
    let is_it = |quote: char| {
        let id = format!("id={quote}{name}{quote}");
        svg.match_indices(&id).any(|(at, _)| {
            let open = svg[..at].rfind('<').map(|i| &svg[i + 1..at]);
            let word = open.and_then(|t| t.split_whitespace().next());
            word.and_then(|w| w.rsplit(':').next()) == Some(tag)
        })
    };
    is_it('"') || is_it('\'')
}

/// The files that were read for a filter in them.
#[derive(Default)]
struct Read(HashMap<String, NodeId>);
impl Part for Read {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.0.values().copied().collect()
    }
}
fn known(p: &mut Page, file: &str) -> Option<NodeId> {
    p.part::<Read>().0.get(file).copied()
}
/// A file as a document that nobody sees.
pub(super) fn document(vm: &mut Vm, file: &str) -> Option<NodeId> {
    if let Some(doc) = known(page(vm), file) {
        return Some(doc);
    }
    let svg = text(vm, file)?;
    if svg.len() > LARGEST || page(vm).part::<Read>().0.len() >= MANY {
        return None;
    }
    let doc = crate::parsing::read_document(vm, &svg, "image/svg+xml", file, false)?;
    page(vm).part::<Read>().0.insert(file.to_string(), doc);
    Some(doc)
}

#[cfg(test)]
mod tests {
    use crate::net::{Arrival, Head, Net, Request};
    use kobo_paint::scene::Item;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::time::Duration;

    const FILE: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>
        <linearGradient id='g'/><clipPath id='c'><circle r='7'/></clipPath>
        <filter id='f'><feGaussianBlur stdDeviation='3'/></filter></svg>";

    /// Has the same drawing for every address, and notes who asked.
    struct Drawings(VecDeque<(u64, Arrival)>, Rc<RefCell<Vec<String>>>);
    impl Net for Drawings {
        fn start(&mut self, id: u64, request: Request) {
            self.1.borrow_mut().push(request.url.clone());
            let head = Head {
                status: 200,
                url: request.url,
                headers: vec![("content-type".into(), "image/svg+xml".into())],
                ..Head::default()
            };
            let all = [
                Arrival::Head(head),
                Arrival::Data(FILE.as_bytes().to_vec()),
                Arrival::Done,
            ];
            self.0.extend(all.map(|a| (id, a)));
        }
        fn cancel(&mut self, id: u64) {
            self.0.retain(|a| a.0 != id);
        }
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            self.0.pop_front()
        }
        fn busy(&self) -> bool {
            !self.0.is_empty()
        }
    }
    /// What is painted in the end, and what was sent for.
    fn painted(html: &str) -> (Vec<Item>, Vec<String>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let net = Drawings(VecDeque::new(), asked.clone());
        let options = crate::Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..crate::Options::default()
        };
        let mut p = crate::LivePage::new("https://a.test/dir/page", options, Box::new(net));
        p.read(&format!("<!DOCTYPE html>{html}"));
        p.end();
        let mut items = Vec::new();
        for _ in 0..4 {
            items = p.scene().expect("a page").items.iter().cloned().collect();
            p.run(Duration::from_millis(100));
        }
        let asked = asked.borrow().clone();
        (items, asked)
    }

    #[test]
    fn a_file_that_many_things_name_something_in_is_sent_for_once() {
        let (items, asked) = painted(
            "<svg><rect width=9 height=9 fill='url(d.svg#g)' stroke='url(d.svg#x)'/></svg>
             <div style='width:9px;height:9px;background:#000;clip-path:url(d.svg#c)'></div>",
        );
        assert_eq!(asked, ["https://a.test/dir/d.svg"]);
        let drawn = items.iter().any(|i| match i {
            Item::Drawing { svg, .. } => svg.contains("url(#g)") && svg.contains("id='g'"),
            _ => false,
        });
        assert!(drawn);
        let is_cut = items.iter().any(|i| match i {
            Item::Push(l) => l.mask.is_some(),
            _ => false,
        });
        assert!(is_cut);
    }
    #[test]
    fn a_box_goes_through_the_filter_of_another_file() {
        let (items, asked) =
            painted("<div style='width:9px;height:9px;background:#000;filter:url(d.svg#f)'></div>");
        assert_eq!(asked.len(), 1);
        let is_soft = items.iter().any(|i| match i {
            Item::Push(l) => l.blur > 0.0,
            _ => false,
        });
        assert!(is_soft);
    }
    #[test]
    fn what_a_page_names_in_itself_is_not_sent_for() {
        let (_, asked) = painted(
            "<svg><rect width=9 height=9 fill='url(#g)' stroke='url(page#g)'/></svg>
             <div style='filter:url(#f);clip-path:url(#c)'>Text</div>",
        );
        assert!(asked.is_empty(), "{asked:?}");
    }
}
