//! Where the owner is, kept between openings.
//!
//! One short text of lines, each beginning with its own name. A line this
//! version does not know is passed over and one it cannot read is left out,
//! so an older or a damaged record costs a place in a page at worst.

use crate::calendar::Day;
use crate::contents::{is_page_name, Page};
use crate::issues::Issue;
use crate::region::{Region, Size};
use std::fmt::Write as _;

/// The files that can be kept on the reader, one of each.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kept {
    /// The whole page.
    Page,
    /// The part of it last read large.
    Part,
    /// Its words.
    Words,
}

impl Kept {
    pub const ALL: [Self; 3] = [Self::Page, Self::Part, Self::Words];

    /// The name of the file, and of the line that says what is in it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Part => "part",
            Self::Words => "words",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Page => 0,
            Self::Part => 1,
            Self::Words => 2,
        }
    }
}

/// How a page is being looked at.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum View {
    #[default]
    Whole,
    Part(Region, Size),
    /// The words of a part, and which page of them.
    Words(Region, Size, usize),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    pub issue: Issue,
    /// Empty until the issue's list of pages has arrived.
    pub pages: Vec<Page>,
    pub page: usize,
    pub view: View,
}

impl Place {
    pub const fn at_the_front(issue: Issue) -> Self {
        Self {
            issue,
            pages: Vec::new(),
            page: 0,
            view: View::Whole,
        }
    }

    /// The name everything belonging to this page is filed under.
    pub fn key(&self) -> Option<String> {
        self.pages
            .get(self.page)
            .map(|page| format!("{} {}", self.issue.words(), page.name))
    }

    fn words(&self) -> String {
        let mut out = self.issue.words();
        out.push('|');
        for (index, page) in self.pages.iter().enumerate() {
            if index > 0 {
                out.push(' ');
            }
            out.push_str(&page.name);
            out.push(if page.has_words { '+' } else { '=' });
        }
        let _ = write!(out, "|{}|", self.page);
        let part = |region: Region, size: Size| {
            format!(
                "{} {} {} {} {}",
                region.left,
                region.top,
                region.width,
                region.height,
                match size {
                    Size::Columns => "columns",
                    Size::Large => "large",
                }
            )
        };
        match self.view {
            View::Whole => out.push_str("whole"),
            View::Part(region, size) => {
                let _ = write!(out, "part {}", part(region, size));
            }
            View::Words(region, size, at) => {
                let _ = write!(out, "words {} {at}", part(region, size));
            }
        }
        out
    }

    fn read(text: &str) -> Option<Self> {
        let mut parts = text.split('|');
        let mut issue = parts.next()?.split(' ');
        let issue = Issue::from_words(issue.next()?, issue.next()?, issue.next()?, issue.next()?)?;
        let mut place = Self::at_the_front(issue);
        for page in parts.next().unwrap_or_default().split_whitespace() {
            let (name, has_words) = match page.strip_suffix('+') {
                Some(name) => (name, true),
                None => (page.trim_end_matches('='), false),
            };
            if !is_page_name(name) {
                // The pages are counted by their order, so a list with one
                // missing would open the wrong ones. It is fetched again.
                place.pages.clear();
                return Some(place);
            }
            place.pages.push(Page {
                name: name.to_owned(),
                has_words,
            });
        }
        place.page = parts
            .next()
            .and_then(|page| page.parse().ok())
            .filter(|page| *page < place.pages.len())
            .unwrap_or(0);
        place.view = parts.next().and_then(view).unwrap_or_default();
        Some(place)
    }
}

fn view(text: &str) -> Option<View> {
    let mut words = text.split(' ');
    let kind = words.next()?;
    if kind == "whole" {
        return Some(View::Whole);
    }
    let mut number = || words.next()?.parse::<u32>().ok();
    let region = Region {
        left: number()?,
        top: number()?,
        width: number()?,
        height: number()?,
    };
    let size = match words.next()? {
        "large" => Size::Large,
        _ => Size::Columns,
    };
    if !region.is_sound() {
        return None;
    }
    match kind {
        "part" => Some(View::Part(region, size)),
        "words" => {
            let at = words.next().and_then(|at| at.parse().ok()).unwrap_or(0);
            Some(View::Words(region, size, at))
        }
        _ => None,
    }
}

/// Everything kept between openings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Saved {
    /// The day the application was last used on: a new day brings a new page.
    pub used: Option<Day>,
    pub place: Option<Place>,
    /// What was being read before today's page was opened.
    pub earlier: Option<Place>,
    kept: [Option<String>; 3],
}

impl Saved {
    /// What the file of this kind holds, by the name it was filed under.
    pub fn kept(&self, kind: Kept) -> Option<&str> {
        self.kept[kind.index()].as_deref()
    }

    pub fn set_kept(&mut self, kind: Kept, key: Option<String>) {
        self.kept[kind.index()] = key;
    }

    pub fn words(&self) -> String {
        let mut out = String::from("oldnews 1\n");
        if let Some(day) = self.used {
            let _ = writeln!(out, "used {}", day.digits());
        }
        if let Some(place) = &self.place {
            let _ = writeln!(out, "place {}", place.words());
        }
        if let Some(place) = &self.earlier {
            let _ = writeln!(out, "earlier {}", place.words());
        }
        for kind in Kept::ALL {
            if let Some(key) = self.kept(kind) {
                let _ = writeln!(out, "{} {key}", kind.name());
            }
        }
        out
    }

    pub fn read(text: &str) -> Self {
        let mut saved = Self::default();
        for line in text.lines() {
            let Some((name, rest)) = line.split_once(' ') else {
                continue;
            };
            match name {
                "used" => saved.used = Day::from_digits(rest),
                "place" => saved.place = Place::read(rest),
                "earlier" => saved.earlier = Place::read(rest),
                _ => {
                    if let Some(kind) = Kept::ALL.into_iter().find(|kind| kind.name() == name) {
                        saved.set_kept(kind, Some(rest.to_owned()));
                    }
                }
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(view: View) -> Place {
        Place {
            issue: Issue::from_words("khi_bender_ver01", "sn82016014", "00295870060", "19180703")
                .unwrap(),
            pages: vec![
                Page {
                    name: "0018".to_owned(),
                    has_words: true,
                },
                Page {
                    name: "0754".to_owned(),
                    has_words: false,
                },
            ],
            page: 1,
            view,
        }
    }

    const PART: Region = Region {
        left: 10,
        top: 20,
        width: 3000,
        height: 2500,
    };

    #[test]
    fn everything_kept_is_read_back_the_same() {
        for view in [
            View::Whole,
            View::Part(PART, Size::Large),
            View::Words(PART, Size::Columns, 3),
        ] {
            let mut saved = Saved {
                used: Day::from_digits("20261225"),
                place: Some(place(view)),
                earlier: Some(place(View::Whole)),
                ..Saved::default()
            };
            saved.set_kept(Kept::Page, place(view).key());
            assert_eq!(Saved::read(&saved.words()), saved);
        }
    }

    #[test]
    fn a_record_from_another_version_keeps_what_can_still_be_read() {
        let text = "oldnews 9\nmood good\nplace khi_bender_ver01 sn82016014 00295870060 19180703\n";
        let saved = Saved::read(text);
        let place = saved.place.unwrap();
        assert!(place.pages.is_empty());
        assert_eq!((place.page, place.view), (0, View::Whole));
        assert_eq!(saved.used, None);
    }

    #[test]
    fn a_damaged_record_opens_the_front_page_or_nothing() {
        for text in ["", "place", "place x", "\u{fffd}\u{fffd} \n\n", "used 1"] {
            assert_eq!(Saved::read(text), Saved::default(), "{text:?}");
        }
        let bad = "place khi_bender_ver01 sn82016014 00295870060 19180703|0018+ ../x+|9|part 9999 0 9000 1 columns";
        let place = Saved::read(bad).place.unwrap();
        assert!(place.pages.is_empty());
        let far = "place khi_bender_ver01 sn82016014 00295870060 19180703|0018+|9|part 9999 0 9000 1 columns";
        let place = Saved::read(far).place.unwrap();
        assert_eq!((place.page, place.view), (0, View::Whole));
    }
}
