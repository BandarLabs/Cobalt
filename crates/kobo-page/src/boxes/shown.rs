//! The one picture that `content` puts in the place of all that is in an
//! element, or that it puts before or after it.

use super::sizes;
use crate::css::value::{tokens, Cur};
use crate::page::page;
use crate::scene::pictures::{is_on, For, Gallery};
use crate::scene::read::{read_picture, Picture};
use kobo_dom::token::Token;
use kobo_dom::{ns, NodeId};
use kobo_flow::Kind;
use kobo_js::shape::QuickSet;
use kobo_js::Vm;

/// The picture that is all there is in `content`, but for what is said of it to
/// those who do not see it.
pub fn picture(content: &str) -> Option<Picture> {
    // A leading string is text even when a counter or a URL follows.
    // A single long rule may otherwise be tokenized for every matching box.
    if content.trim_start().starts_with(['"', '\'']) || !content.contains('(') {
        return None;
    }
    let toks = tokens(content);
    let mut c = Cur::new(&toks);
    // A string would be read as an address, and is a text here.
    if !matches!(c.peek()?, Token::Url(_) | Token::Function(_)) {
        return None;
    }
    let picture = read_picture(&mut c, 2.0).filter(|p| *p != Picture::None)?;
    let is_all = c.done() || matches!(c.peek(), Some(Token::Delim('/')));
    is_all.then_some(picture)
}
/// The same for an element, some of which show what is their own in any case.
pub fn of_element(vm: &mut Vm, n: NodeId, content: &str) -> Option<Picture> {
    let picture = picture(content)?;
    let e = page(vm).dom.element(n)?;
    let keeps = matches!(
        &*e.name.local,
        "br" | "wbr"
            | "input"
            | "select"
            | "textarea"
            | "progress"
            | "meter"
            | "iframe"
            | "embed"
            | "object"
    );
    (e.name.ns == ns!(html) && !keeps).then_some(picture)
}
/// How large an element is by itself that shows such a picture. It is told in
/// `wait` where the picture may come later.
pub fn kind_of(vm: &mut Vm, n: NodeId, content: &str, wait: &mut QuickSet<NodeId>) -> Option<Kind> {
    match of_element(vm, n, content)? {
        Picture::Address(address) => {
            if !is_on(vm) {
                return None;
            }
            wait.insert(n);
            let art = For(vm, n).art(&address);
            Some(sizes::of_art(art))
        }
        Picture::Gradient(_) => Some(sizes::any_size()),
        Picture::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::picture;
    use crate::net::{Arrival, Net, Request};
    use crate::scene::pictures::Decoder;
    use crate::scene::read::Picture;
    use crate::{LivePage, Options};
    use kobo_paint::scene::Image;
    use std::rc::Rc;
    use std::time::Duration;

    /// Every address is that of a picture.
    #[derive(Default)]
    struct Pictures(Vec<u64>);
    impl Net for Pictures {
        fn start(&mut self, id: u64, _: Request) {
            self.0.push(id);
        }
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            Some((self.0.pop()?, Arrival::Picture(40, 20)))
        }
        fn busy(&self) -> bool {
            !self.0.is_empty()
        }
    }
    struct Nobody;
    impl Decoder for Nobody {
        fn decode(&mut self, _: &str, _: Option<&[u8]>, _: [u32; 2], _: bool) -> Option<Image> {
            None
        }
    }

    #[test]
    fn only_a_picture_that_is_alone_takes_the_place_of_an_element() {
        let is = |t: &str| match picture(t) {
            Some(Picture::Address(a)) => a.to_string(),
            Some(_) => "a gradient".into(),
            None => String::new(),
        };
        assert_eq!(is("url(\"a.png\")"), "a.png");
        assert_eq!(is("url(\"a.png\") / \"a sign\""), "a.png");
        assert_eq!(is("linear-gradient(red, blue)"), "a gradient");
        assert_eq!(is("'item' counter(a)"), "");
        assert_eq!(is(r#"  "cover" attr(title)"#), "");
        assert_eq!(is(r#"  url(cover.png) / "cover""#), "cover.png");
        assert_eq!(is(r#""image" url(a.png)"#), "");
        for t in ["none", "normal", "\"url(a)\"", "url(a) \"b\"", "counter(a)"] {
            assert_eq!(is(t), "", "{t}");
        }
    }
    #[test]
    fn quoted_text_stays_text_before_a_function() {
        for text in [
            "'chapter ' counter(section)",
            r#" "url(cover.png)" attr(title)"#,
            "'text' linear-gradient(red, blue)",
        ] {
            assert!(picture(text).is_none(), "{text}");
        }
        assert!(matches!(
            picture("  url(cover.png) / 'cover'"),
            Some(Picture::Address(_))
        ));
    }

    #[test]
    fn a_picture_in_the_place_of_an_element_is_fetched_and_gives_it_its_size() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, Box::<Pictures>::default());
        p.set_decoder(Box::new(Nobody));
        p.read(
            "<!DOCTYPE html><style>#a { float: left; content: url(a.png) }
             #b { height: 30px; content: linear-gradient(red, blue) }</style>
             <div id=a>Some <b id=in>words</b></div><div id=b></div>",
        );
        p.end();
        p.eval("a.offsetWidth").expect("runs");
        p.run(Duration::from_millis(50));
        let size = |p: &mut LivePage, n: &str| {
            p.eval(&format!("[{n}.offsetWidth, {n}.offsetHeight].join()"))
                .expect("runs")
        };
        assert_eq!(size(&mut p, "a"), "40,20");
        assert_eq!(size(&mut p, "document.getElementById('in')"), "0,0");
        assert_eq!(size(&mut p, "b"), "300,30");
        p.eval("a.style.content = 'normal'").expect("runs");
        assert_ne!(size(&mut p, "a"), "40,20");
    }
}
