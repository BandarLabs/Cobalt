//! One day's paper: what is in it, how it is kept, and how it is set as one
//! book with a page for every story.

use crate::feed::escape;
use crate::sources::SECTIONS;
use crate::tidy::minutes_for;
use kobo_doc::{Block, Contents, Document};
use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::clock::Date;
use std::fmt::Write as _;

/// The section short items are printed in, after every whole story.
pub const IN_BRIEF: &str = "In brief";

/// Papers kept besides the newest one. A week is as far back as anybody
/// reaches for a newspaper before it is wrapping paper.
pub const KEPT: usize = 7;

/// A story printed whole.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Story {
    pub section: String,
    pub source: String,
    pub title: String,
    pub author: String,
    pub link: String,
    /// When it was published, in milliseconds since 1970.
    pub stamp: Option<u64>,
    pub words: u32,
    pub opening: String,
    pub html: String,
    /// The shelf file its photograph is in, if it was printed with one.
    pub photo: Option<String>,
    pub caption: String,
}

impl Story {
    #[must_use]
    pub const fn minutes(&self) -> u32 {
        minutes_for(self.words)
    }
}

/// An item whose feed sent only a few lines.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Short {
    pub source: String,
    pub title: String,
    pub text: String,
}

/// A whole paper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Paper {
    pub date: Date,
    /// In the order they are printed, a section at a time.
    pub stories: Vec<Story>,
    pub shorts: Vec<Short>,
    /// The feeds that did not answer, by name, so an owner who misses one
    /// knows it was asked.
    pub missing: Vec<String>,
    /// The language of every feed in the paper when they agree on it. Words
    /// are only broken at the end of a line in a language whose rules are
    /// known.
    pub language: Option<String>,
}

/// What the list of papers says about each without opening it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    pub date: Date,
    pub lead: String,
    pub stories: u32,
    pub minutes: u32,
    /// Shelf files that go when the paper does.
    pub photos: Vec<String>,
}

impl Listed {
    #[must_use]
    pub fn file(&self) -> String {
        file_name(self.date)
    }

    /// "Twelve stories" is for prose; a list says how big a paper is.
    #[must_use]
    pub fn size(&self) -> String {
        size(self.stories, self.minutes)
    }
}

/// How big a paper is, in the two measures a reader decides by.
#[must_use]
pub fn size(stories: u32, minutes: u32) -> String {
    format!(
        "{}, {}",
        counted(stories, "story", "stories"),
        spell(minutes)
    )
}

#[must_use]
pub fn counted(count: u32, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// A number of minutes, spelled.
#[must_use]
pub fn spell(minutes: u32) -> String {
    counted(minutes, "minute", "minutes")
}

/// The shelf file a day's paper is kept in.
#[must_use]
pub fn file_name(date: Date) -> String {
    format!("paper-{date}")
}

/// The shelf file of one photograph in a day's paper.
#[must_use]
pub fn photo_name(date: Date, number: usize) -> String {
    format!("photo-{date}-{number}")
}

const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The day of the week a date falls on.
#[must_use]
pub fn weekday(date: Date) -> &'static str {
    // Sakamoto's rule, with January and February counted as the end of the
    // year before.
    const SHIFT: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let month = usize::from(date.month.clamp(1, 12)) - 1;
    let year = u32::from(date.year) - u32::from(month < 2);
    let sunday_first =
        (year + year / 4 - year / 100 + year / 400 + SHIFT[month] + u32::from(date.day)) % 7;
    DAYS[(sunday_first as usize + 6) % 7]
}

/// "Friday 25 December 2026", as a paper prints it under its name.
#[must_use]
pub fn dateline(date: Date) -> String {
    format!("{} {}", day_and_month(date), date.year)
}

/// "Friday 25 December", for a bar or a list where the year says nothing.
#[must_use]
pub fn day_and_month(date: Date) -> String {
    let month = MONTHS[usize::from(date.month.clamp(1, 12)) - 1];
    format!("{} {} {month}", weekday(date), date.day)
}

pub fn read_date(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-');
    let date = Date {
        year: parts.next()?.parse().ok()?,
        month: parts.next()?.parse().ok()?,
        day: parts.next()?.parse().ok()?,
    };
    ((1970..=9999).contains(&date.year)
        && (1..=12).contains(&date.month)
        && (1..=31).contains(&date.day))
    .then_some(date)
}

impl Paper {
    /// Reading time for everything in it.
    #[must_use]
    pub fn minutes(&self) -> u32 {
        let stories: u32 = self.stories.iter().map(Story::minutes).sum();
        let words = self
            .shorts
            .iter()
            .map(|short| short.text.split_whitespace().count())
            .sum::<usize>();
        let shorts = u32::try_from(words).unwrap_or(u32::MAX) / crate::tidy::WORDS_A_MINUTE;
        stories.saturating_add(shorts)
    }

    #[must_use]
    pub fn count(&self) -> u32 {
        u32::try_from(self.stories.len()).unwrap_or(u32::MAX)
    }

    /// The sections that have something in them, in printed order, each with
    /// the number of its first story and how many it holds.
    #[must_use]
    pub fn sections(&self) -> Vec<(&str, usize, u32)> {
        let mut sections: Vec<(&str, usize, u32)> = Vec::new();
        for (at, story) in self.stories.iter().enumerate() {
            match sections.last_mut() {
                Some((name, _, count)) if *name == story.section => *count += 1,
                _ => sections.push((&story.section, at, 1)),
            }
        }
        sections
    }

    /// Every feed that has something in the paper, once each.
    #[must_use]
    pub fn sources(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for name in self
            .stories
            .iter()
            .map(|story| story.source.as_str())
            .chain(self.shorts.iter().map(|short| short.source.as_str()))
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    #[must_use]
    pub fn listed(&self) -> Listed {
        Listed {
            date: self.date,
            lead: self
                .stories
                .first()
                .map(|story| story.title.clone())
                .or_else(|| self.shorts.first().map(|short| short.title.clone()))
                .unwrap_or_default(),
            stories: self.count(),
            minutes: self.minutes(),
            photos: self
                .stories
                .iter()
                .filter_map(|story| story.photo.clone())
                .collect(),
        }
    }

    /// Puts the stories in the order they are printed.
    ///
    /// The lead opens the paper, so its section comes first. The other
    /// sections keep their usual order, and inside one the newest story is
    /// first.
    pub fn arrange(&mut self, lead: usize) {
        if lead >= self.stories.len() {
            return;
        }
        let lead_link = self.stories[lead].link.clone();
        let lead_title = self.stories[lead].title.clone();
        let first = self.stories[lead].section.clone();
        let place = |section: &str| {
            SECTIONS
                .iter()
                .position(|name| *name == section)
                .unwrap_or(SECTIONS.len())
        };
        self.stories.sort_by_key(|story| {
            (
                story.section != first,
                place(&story.section),
                story.link != lead_link || story.title != lead_title,
                std::cmp::Reverse(story.stamp),
            )
        });
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let stories: Vec<Value> = self
            .stories
            .iter()
            .map(|story| {
                let mut entry = ObjectBuilder::new()
                    .set("section", story.section.as_str())
                    .set("source", story.source.as_str())
                    .set("title", story.title.as_str())
                    .set("author", story.author.as_str())
                    .set("link", story.link.as_str())
                    .set("words", story.words)
                    .set("opening", story.opening.as_str())
                    .set("html", story.html.as_str())
                    .set("caption", story.caption.as_str());
                if let Some(stamp) = story.stamp {
                    entry = entry.set("stamp", stamp.to_string());
                }
                if let Some(photo) = &story.photo {
                    entry = entry.set("photo", photo.as_str());
                }
                entry.build()
            })
            .collect();
        let shorts: Vec<Value> = self
            .shorts
            .iter()
            .map(|short| {
                ObjectBuilder::new()
                    .set("source", short.source.as_str())
                    .set("title", short.title.as_str())
                    .set("text", short.text.as_str())
                    .build()
            })
            .collect();
        let missing: Vec<Value> = self
            .missing
            .iter()
            .map(|name| Value::from(name.as_str()))
            .collect();
        let mut root = ObjectBuilder::new()
            .set("version", 1_u32)
            .set("date", self.date.to_string())
            .set("stories", stories)
            .set("shorts", shorts)
            .set("missing", missing);
        if let Some(language) = &self.language {
            root = root.set("language", language.as_str());
        }
        root.build().to_json().into_bytes()
    }

    /// Reads a kept paper back, or nothing when it is damaged.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        let list = |key: &str| root.get(key).and_then(Value::as_array).unwrap_or_default();
        let stories = list("stories")
            .iter()
            .filter_map(|entry| {
                Some(Story {
                    section: text(entry, "section"),
                    source: text(entry, "source"),
                    title: text(entry, "title"),
                    author: text(entry, "author"),
                    link: text(entry, "link"),
                    stamp: text(entry, "stamp").parse().ok(),
                    words: number(entry, "words")?,
                    opening: text(entry, "opening"),
                    html: entry.get("html")?.as_str()?.to_owned(),
                    photo: entry
                        .get("photo")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    caption: text(entry, "caption"),
                })
            })
            .collect::<Vec<_>>();
        let shorts = list("shorts")
            .iter()
            .map(|entry| Short {
                source: text(entry, "source"),
                title: text(entry, "title"),
                text: text(entry, "text"),
            })
            .collect::<Vec<_>>();
        if stories.is_empty() && shorts.is_empty() {
            return None;
        }
        Some(Self {
            date: read_date(root.get("date")?.as_str()?)?,
            stories,
            shorts,
            missing: list("missing")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            language: root
                .get("language")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }

    /// The paper as one document, and the block each story starts at.
    ///
    /// One document rather than one a story, so turning the page at the end
    /// of a story turns to the next one, the way a paper does. The list of
    /// starts has one more entry when there are short items, for the page
    /// they begin on.
    #[must_use]
    pub fn document(&self, photos: &[(String, Vec<u8>)]) -> (Document, Vec<usize>) {
        let mut document = kobo_doc::html::parse(&self.html(photos));
        let starts: Vec<usize> = document
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| matches!(block, Block::Heading { level: 1, .. }))
            .map(|(at, _)| at)
            .collect();
        let mut contents = Vec::new();
        for (section, first, count) in self.sections() {
            let Some(&at) = starts.get(first) else {
                break;
            };
            contents.push(Contents {
                title: section.to_owned(),
                block: at,
                depth: 0,
            });
            for (number, story) in self
                .stories
                .iter()
                .enumerate()
                .skip(first)
                .take(count as usize)
            {
                if let Some(&at) = starts.get(number) {
                    contents.push(Contents {
                        title: story.title.clone(),
                        block: at,
                        depth: 1,
                    });
                }
            }
        }
        if !self.shorts.is_empty() {
            if let Some(&at) = starts.get(self.stories.len()) {
                contents.push(Contents {
                    title: IN_BRIEF.to_owned(),
                    block: at,
                    depth: 0,
                });
            }
        }
        document.contents = contents;
        document.is_epub = true;
        document.title = Some(dateline(self.date));
        document.language.clone_from(&self.language);
        for (name, bytes) in photos {
            document.images.insert(name.clone(), bytes.clone());
        }
        (document, starts)
    }

    fn html(&self, photos: &[(String, Vec<u8>)]) -> String {
        let mut html = String::new();
        for story in &self.stories {
            html.push_str("<h1>");
            escape(&story.title, &mut html);
            html.push_str("</h1><p><small>");
            escape(&story.credit(), &mut html);
            html.push_str("</small></p>");
            let held = story
                .photo
                .as_ref()
                .filter(|name| photos.iter().any(|(held, _)| held == *name));
            if let Some(photo) = held {
                let _ = write!(html, "<figure><img src=\"{photo}\" alt=\"");
                escape(&story.caption, &mut html);
                html.push_str("\">");
                if !story.caption.is_empty() {
                    html.push_str("<figcaption>");
                    escape(&story.caption, &mut html);
                    html.push_str("</figcaption>");
                }
                html.push_str("</figure>");
            }
            html.push_str(&story.html);
        }
        if !self.shorts.is_empty() {
            let _ = write!(html, "<h1>{IN_BRIEF}</h1>");
            for short in &self.shorts {
                html.push_str("<h3>");
                escape(&short.title, &mut html);
                html.push_str("</h3><p>");
                escape(&short.text, &mut html);
                html.push_str("</p><p><small>");
                escape(&short.source, &mut html);
                html.push_str("</small></p>");
            }
        }
        html
    }
}

impl Story {
    /// Who wrote it and for whom, and how long it takes.
    fn credit(&self) -> String {
        let mut credit = String::new();
        if !self.author.is_empty() {
            let _ = write!(credit, "By {}. ", self.author.trim_end_matches('.'));
        }
        let _ = write!(credit, "{}. {}.", self.source, spell(self.minutes()));
        credit
    }
}

fn text(entry: &Value, key: &str) -> String {
    entry
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn number(entry: &Value, key: &str) -> Option<u32> {
    u32::try_from(entry.get(key)?.as_i64()?).ok()
}

/// The list of papers, newest first.
#[must_use]
pub fn encode_list(papers: &[Listed]) -> Vec<u8> {
    let papers: Vec<Value> = papers
        .iter()
        .map(|paper| {
            let photos: Vec<Value> = paper
                .photos
                .iter()
                .map(|name| Value::from(name.as_str()))
                .collect();
            ObjectBuilder::new()
                .set("date", paper.date.to_string())
                .set("lead", paper.lead.as_str())
                .set("stories", paper.stories)
                .set("minutes", paper.minutes)
                .set("photos", photos)
                .build()
        })
        .collect();
    ObjectBuilder::new()
        .set("version", 1_u32)
        .set("papers", papers)
        .build()
        .to_json()
        .into_bytes()
}

#[must_use]
pub fn decode_list(bytes: &[u8]) -> Option<Vec<Listed>> {
    let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let mut papers = root
        .get("papers")?
        .as_array()?
        .iter()
        .filter_map(|entry| {
            Some(Listed {
                date: read_date(entry.get("date")?.as_str()?)?,
                lead: text(entry, "lead"),
                stories: number(entry, "stories")?,
                minutes: number(entry, "minutes")?,
                photos: entry
                    .get("photos")
                    .and_then(Value::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            })
        })
        .collect::<Vec<_>>();
    papers.sort_by_key(|paper| {
        std::cmp::Reverse((paper.date.year, paper.date.month, paper.date.day))
    });
    Some(papers)
}

/// Puts a finished paper at the head of the list and returns the papers that
/// no longer fit, whose files can go.
pub fn file(papers: &mut Vec<Listed>, new: Listed) -> Vec<Listed> {
    // A paper made twice on one day replaces itself, files and all.
    papers.retain(|paper| paper.date != new.date);
    papers.insert(0, new);
    if papers.len() > KEPT + 1 {
        papers.split_off(KEPT + 1)
    } else {
        Vec::new()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const CHRISTMAS: Date = Date {
        year: 2026,
        month: 12,
        day: 25,
    };

    /// A story whose words were written for these tests.
    #[must_use]
    pub fn story(section: &str, title: &str, words: u32, stamp: u64) -> Story {
        let sentence = "The keeper trimmed the lamp and wrote the hour in the book. ";
        let repeat = (words / 12).max(1) as usize;
        Story {
            section: section.to_owned(),
            source: format!("{section} Wire"),
            title: title.to_owned(),
            author: "A. Keeper".to_owned(),
            link: format!("https://example.org/{}", title.replace(' ', "-")),
            stamp: Some(stamp),
            words,
            opening: sentence.repeat(repeat.min(20)).trim().to_owned(),
            html: format!("<p>{}</p>", sentence.repeat(repeat).trim()),
            photo: None,
            caption: String::new(),
        }
    }

    #[must_use]
    pub fn paper() -> Paper {
        let mut paper = Paper {
            date: CHRISTMAS,
            stories: vec![
                story("World", "A river town learns to share its water", 900, 10),
                story("World", "The night ferry returns", 700, 20),
                story(
                    "Science",
                    "Why the northern lights came so far south",
                    1_100,
                    30,
                ),
                story("Technology", "A radio made of drawing pins", 500, 40),
            ],
            shorts: vec![Short {
                source: "Harbour Notes".to_owned(),
                title: "Swing bridge closed on Sunday".to_owned(),
                text: "The bridge will be painted between six and noon.".to_owned(),
            }],
            missing: vec!["Hill Farm".to_owned()],
            language: Some("en".to_owned()),
        };
        paper.arrange(2);
        paper
    }

    #[test]
    fn a_paper_comes_back_from_the_shelf_as_it_was_made() {
        let mut paper = paper();
        paper.stories[0].photo = Some(photo_name(CHRISTMAS, 0));
        paper.stories[0].caption = "Green light, \u{201c}far south\u{201d}".to_owned();
        assert_eq!(Paper::decode(&paper.encode()), Some(paper));
        assert_eq!(Paper::decode(b"{\"version\":1"), None);
        assert_eq!(
            Paper::decode(b"{\"date\":\"2026-12-25\",\"stories\":[]}"),
            None
        );
    }

    #[test]
    fn the_lead_opens_the_paper_and_its_section_comes_first() {
        let paper = paper();
        let order: Vec<&str> = paper
            .stories
            .iter()
            .map(|story| story.title.as_str())
            .collect();
        assert_eq!(
            order,
            [
                "Why the northern lights came so far south",
                "The night ferry returns",
                "A river town learns to share its water",
                "A radio made of drawing pins",
            ]
        );
        assert_eq!(
            paper.sections(),
            [("Science", 0, 1), ("World", 1, 2), ("Technology", 3, 1)]
        );
    }

    #[test]
    fn every_story_starts_a_page_and_is_in_the_contents() {
        let paper = paper();
        let (document, starts) = paper.document(&[]);
        assert_eq!(starts.len(), 5, "four stories and the short items");
        let titles: Vec<&str> = document
            .contents
            .iter()
            .map(|entry| entry.title.as_str())
            .collect();
        assert_eq!(titles.len(), 8);
        assert_eq!(titles[0], "Science");
        assert_eq!(titles[1], paper.stories[0].title);
        assert_eq!(titles.last(), Some(&IN_BRIEF));
        for (number, story) in paper.stories.iter().enumerate() {
            assert_eq!(
                document.blocks[starts[number]].text(),
                Some(story.title.as_str())
            );
        }
        assert_eq!(document.language.as_deref(), Some("en"));
    }

    #[test]
    fn a_photograph_that_was_never_fetched_leaves_no_gap() {
        let mut paper = paper();
        paper.stories[0].photo = Some("photo-x".to_owned());
        let pictures = |document: &Document| {
            document
                .blocks
                .iter()
                .filter(|block| matches!(block, Block::Picture { .. }))
                .count()
        };
        assert_eq!(pictures(&paper.document(&[]).0), 0);
        let held = [("photo-x".to_owned(), vec![1, 2, 3])];
        let (document, _) = paper.document(&held);
        assert_eq!(pictures(&document), 1);
        assert_eq!(document.images.get("photo-x"), Some(&vec![1, 2, 3]));
    }

    #[test]
    fn a_title_with_markup_in_it_is_printed_as_written() {
        let mut paper = paper();
        paper.stories[0].title = "Use <b> & \"q\"".to_owned();
        let (document, starts) = paper.document(&[]);
        assert_eq!(document.blocks[starts[0]].text(), Some("Use <b> & \"q\""));
    }

    #[test]
    fn days_of_the_week_are_right_on_both_sides_of_february() {
        let on = |year, month, day| weekday(Date { year, month, day });
        assert_eq!(on(2026, 12, 25), "Friday");
        assert_eq!(on(2027, 1, 1), "Friday");
        assert_eq!(on(2028, 2, 29), "Tuesday");
        assert_eq!(on(2028, 3, 1), "Wednesday");
        assert_eq!(dateline(CHRISTMAS), "Friday 25 December 2026");
    }

    #[test]
    fn the_list_keeps_a_week_and_hands_back_what_falls_off() {
        let mut papers = Vec::new();
        let mut dropped = Vec::new();
        for day in 1..=10 {
            let new = Listed {
                date: Date {
                    year: 2026,
                    month: 12,
                    day,
                },
                lead: format!("Lead {day}"),
                stories: 3,
                minutes: 20,
                photos: vec![format!("photo-{day}")],
            };
            dropped.extend(file(&mut papers, new));
        }
        assert_eq!(papers.len(), KEPT + 1);
        assert_eq!(papers[0].date.day, 10);
        assert_eq!(dropped.len(), 2);
        assert_eq!(decode_list(&encode_list(&papers)), Some(papers));
        assert_eq!(decode_list(b"[]"), None);
    }

    #[test]
    fn a_paper_says_how_big_it_is_in_plain_words() {
        assert_eq!(size(1, 1), "1 story, 1 minute");
        assert_eq!(size(12, 45), "12 stories, 45 minutes");
    }
}
