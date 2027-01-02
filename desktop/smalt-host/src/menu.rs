//! What the right button offers in a page.

use crate::address::{host, Search};
use crate::wire::Msg;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Tab,
    Window,
    Private,
}
/// What is to be done if it is chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(String, Where),
    Save(String),
    Copy(String),
    CopyImage(String),
    /// A key with the command key, for what somebody writes in.
    Edit(char),
    Back,
    Forward,
    Reload,
    Reader,
    Mark,
    Source,
    Location,
    Report,
}
pub struct Item {
    pub title: String,
    pub act: Act,
}
/// Some that belong together.
pub type Group = Vec<Item>;

/// What is under the mouse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Under {
    pub link: String,
    pub image: String,
    pub marked: String,
    pub is_entry: bool,
}
impl Under {
    /// As the page says it. Nothing if it has a menu itself.
    pub fn of(m: &Msg) -> Option<Under> {
        (m.bytes(0) == b"0").then(|| Under {
            link: m.text(1),
            image: m.text(3),
            marked: m.text(4),
            is_entry: m.bytes(5) == b"1",
        })
    }
}

/// What can be done with it. `url` is the address of the page.
pub fn of(under: Under, url: &str, is_article: bool, search: Search) -> Vec<Group> {
    let item = |title: &str, act: Act| Item {
        title: title.into(),
        act,
    };
    let Under {
        link,
        image,
        marked,
        is_entry,
    } = under;
    let is_web = |url: &str| url.starts_with("https://") || url.starts_with("http://");
    let mut all: Vec<Group> = Vec::new();
    if is_web(&link) {
        all.push(vec![
            item("Open Link in New Tab", Act::Open(link.clone(), Where::Tab)),
            item(
                "Open Link in New Window",
                Act::Open(link.clone(), Where::Window),
            ),
            item(
                "Open Link in Private Window",
                Act::Open(link.clone(), Where::Private),
            ),
        ]);
        all.push(vec![
            item("Save Linked File", Act::Save(link.clone())),
            item("Copy Link", Act::Copy(link.clone())),
        ]);
    } else if !link.is_empty() {
        all.push(vec![item("Copy Link", Act::Copy(link.clone()))]);
    }
    if is_web(&image) {
        all.push(vec![
            item(
                "Open Image in New Tab",
                Act::Open(image.clone(), Where::Tab),
            ),
            item("Save Image", Act::Save(image.clone())),
            item("Copy Image", Act::CopyImage(image.clone())),
            item("Copy Image Address", Act::Copy(image)),
        ]);
    }
    if !marked.is_empty() {
        let words = marked.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut short: String = words.chars().take(24).collect();
        if short.len() < words.len() {
            short.push('…');
        }
        let title = format!("Search {} for “{short}”", search.name());
        let found = Act::Open(search.url(&words), Where::Tab);
        let mut group = vec![item(&title, found)];
        if !is_entry {
            group.insert(0, item("Copy", Act::Copy(marked)));
        }
        all.push(group);
    }
    if is_entry {
        all.push(vec![
            item("Cut", Act::Edit('x')),
            item("Copy", Act::Edit('c')),
            item("Paste", Act::Edit('v')),
            item("Select All", Act::Edit('a')),
        ]);
    }
    if all.is_empty() {
        all.push(vec![
            item("Back", Act::Back),
            item("Forward", Act::Forward),
            item("Reload", Act::Reload),
        ]);
        all.push(vec![
            item("Reader Mode", Act::Reader),
            item("Bookmark This Page", Act::Mark),
            item("View Source", Act::Source),
        ]);
    }
    let mut last = Vec::new();
    if url.starts_with("https://") && !host(url).is_empty() && !is_article {
        last.push(item("Location for This Page…", Act::Location));
    }
    last.push(item("Report a Problem…", Act::Report));
    all.push(last);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(link: &str, image: &str, marked: &str, entry: u8) -> Under {
        let m = Msg::new(b'M', 1).num(0).with(link).with("words");
        Under::of(&m.with(image).with(marked).num(entry).num(0)).unwrap()
    }
    fn titles(under: Under, url: &str) -> Vec<String> {
        let all = of(under, url, false, Search::default());
        all.into_iter().flatten().map(|i| i.title).collect()
    }

    #[test]
    fn it_offers_what_can_be_done_with_what_is_there() {
        let page = titles(said("", "", "", 0), "https://a.example/");
        assert_eq!(page[0], "Back");
        assert!(page.iter().any(|t| t == "Location for This Page…"));
        assert!(
            !titles(said("", "", "", 0), "view-source:https://a.example/")
                .iter()
                .any(|t| t.starts_with("Location"))
        );
        let link = titles(said("https://b.example/", "", "", 0), "");
        assert!(link.iter().any(|t| t == "Save Linked File") && link[0].starts_with("Open"));
        let mail = titles(said("mailto:a@b.example", "", "", 0), "");
        assert_eq!(mail, ["Copy Link", "Report a Problem…"]);
        let words = of(
            said("", "", "a long  sentence that\ngoes on", 0),
            "",
            false,
            Search::Bing,
        );
        assert_eq!(
            words[0][1].title,
            "Search Bing for “a long sentence that goe…”"
        );
        let Act::Open(url, Where::Tab) = &words[0][1].act else {
            panic!("no search")
        };
        assert!(url.ends_with("q=a%20long%20sentence%20that%20goes%20on"));
        let entry = titles(said("", "", "word", 1), "");
        assert_eq!(entry.iter().filter(|t| *t == "Copy").count(), 1);
    }
    #[test]
    fn a_page_with_a_menu_of_its_own_gets_no_other() {
        assert_eq!(Under::of(&Msg::new(b'M', 1).num(1)), None);
        assert_eq!(Under::of(&Msg::new(b'M', 1)), None);
    }
}
