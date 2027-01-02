//! The articles kept on the reader, and moving them on and off its shelf.
//!
//! An article is a file of words and one for each picture. It counts as kept
//! only when every one of them has been written, and only then does the list
//! name it.

use crate::article::Article;
use crate::days::{order, read_date};
use crate::fetch::Arrived;
use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::clock::Date;
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreResult};
use std::collections::VecDeque;

/// Articles kept. At a few hundred kilobytes each this is a small part of the
/// room an app has, and more of them than anybody goes back to.
pub const KEPT: usize = 40;

const MOST_WORDS: usize = 4 * 1024 * 1024;
const MOST_PICTURE: usize = 4 * 1024 * 1024;

/// What the list says about an article without opening it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    pub date: Date,
    pub title: String,
    pub minutes: u32,
    pub pictures: Vec<String>,
}

impl Listed {
    #[must_use]
    pub fn of(article: &Article) -> Self {
        Self {
            date: article.date,
            title: article.title.clone(),
            minutes: article.minutes(),
            pictures: article.pictures(),
        }
    }

    #[must_use]
    pub fn file(&self) -> String {
        format!("article-{}", self.date)
    }
}

/// The list as it is saved, latest day first.
#[must_use]
pub fn encode(kept: &[Listed]) -> Vec<u8> {
    let articles: Vec<Value> = kept
        .iter()
        .map(|listed| {
            let pictures: Vec<Value> = listed
                .pictures
                .iter()
                .map(|name| Value::from(name.as_str()))
                .collect();
            ObjectBuilder::new()
                .set("date", listed.date.to_string())
                .set("title", listed.title.as_str())
                .set("minutes", listed.minutes)
                .set("pictures", pictures)
                .build()
        })
        .collect();
    ObjectBuilder::new()
        .set("version", 1_u32)
        .set("articles", articles)
        .build()
        .to_json()
        .into_bytes()
}

#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Vec<Listed>> {
    let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let mut kept = root
        .get("articles")?
        .as_array()?
        .iter()
        .filter_map(|entry| {
            Some(Listed {
                date: read_date(entry.get("date")?.as_str()?)?,
                title: entry.get("title")?.as_str()?.to_owned(),
                minutes: u32::try_from(entry.get("minutes")?.as_i64()?).ok()?,
                pictures: entry
                    .get("pictures")
                    .and_then(Value::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            })
        })
        .collect::<Vec<_>>();
    kept.sort_by_key(|listed| std::cmp::Reverse(order(listed.date)));
    Some(kept)
}

/// Puts an article on the list and returns the ones that no longer fit.
///
/// The earliest days go first, but never the article that has just come: an
/// owner who asked for a day in 2019 is about to read it.
pub fn keep(kept: &mut Vec<Listed>, new: Listed) -> Vec<Listed> {
    let date = new.date;
    kept.retain(|listed| listed.date != date);
    kept.push(new);
    kept.sort_by_key(|listed| std::cmp::Reverse(order(listed.date)));
    let mut gone = Vec::new();
    while kept.len() > KEPT {
        let Some(at) = kept.iter().rposition(|listed| listed.date != date) else {
            break;
        };
        gone.push(kept.remove(at));
    }
    gone
}

/// How a move is going.
#[derive(Debug)]
pub enum Moved {
    /// The answer was for something else.
    Elsewhere,
    Moving,
    Done,
    Failed,
}

/// An article on its way to the shelf.
pub struct Filing {
    pub arrived: Arrived,
    waiting: VecDeque<ShelfUpload>,
    now: Option<ShelfUpload>,
}

impl Filing {
    #[must_use]
    pub fn start(context: &mut Context, arrived: Arrived) -> Self {
        let mut waiting: VecDeque<ShelfUpload> = arrived
            .pictures
            .iter()
            .map(|(name, bytes)| ShelfUpload::new(name.clone(), bytes.clone()))
            .collect();
        waiting.push_back(ShelfUpload::new(
            Listed::of(&arrived.article).file(),
            arrived.article.encode(),
        ));
        let mut filing = Self {
            arrived,
            waiting,
            now: None,
        };
        filing.next(context);
        filing
    }

    fn next(&mut self, context: &mut Context) {
        self.now = self.waiting.pop_front();
        if let Some(upload) = &mut self.now {
            upload.start(context);
        }
    }

    pub fn shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> Moved {
        let Some(upload) = self.now.as_mut().filter(|upload| upload.name() == name) else {
            return Moved::Elsewhere;
        };
        match upload.advance(context, result) {
            ShelfProgress::Elsewhere => Moved::Elsewhere,
            ShelfProgress::Moving { .. } => Moved::Moving,
            ShelfProgress::Failed(_) => Moved::Failed,
            ShelfProgress::Done => {
                self.next(context);
                if self.now.is_some() {
                    Moved::Moving
                } else {
                    Moved::Done
                }
            }
        }
    }
}

/// A kept article on its way back.
pub struct Opening {
    pub listed: Listed,
    name: String,
    now: ShelfDownload,
    article: Option<Article>,
    waiting: VecDeque<String>,
    pictures: Vec<(String, Vec<u8>)>,
}

/// What a kept article turned out to be.
#[derive(Debug)]
pub enum Opened {
    Elsewhere,
    Moving,
    Article(Box<Arrived>),
    /// The file is gone or cannot be read.
    Lost,
}

impl Opening {
    #[must_use]
    pub fn start(context: &mut Context, listed: Listed) -> Self {
        let name = listed.file();
        let mut now = ShelfDownload::new(name.clone()).at_most(MOST_WORDS);
        now.start(context);
        Self {
            waiting: listed.pictures.iter().cloned().collect(),
            listed,
            name,
            now,
            article: None,
            pictures: Vec::new(),
        }
    }

    pub fn shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> Opened {
        if self.name != name {
            return Opened::Elsewhere;
        }
        match self.now.advance(context, result) {
            ShelfProgress::Elsewhere => return Opened::Elsewhere,
            ShelfProgress::Moving { .. } => return Opened::Moving,
            ShelfProgress::Done => {
                let bytes =
                    std::mem::replace(&mut self.now, ShelfDownload::new(String::new())).take();
                if self.article.is_some() {
                    self.pictures.push((self.name.clone(), bytes));
                } else {
                    self.article = Article::decode(&bytes);
                    if self.article.is_none() {
                        return Opened::Lost;
                    }
                }
            }
            // A picture that has gone missing is a page without one. Words
            // that have gone missing are an article that is.
            ShelfProgress::Failed(_) => {
                if self.article.is_none() {
                    return Opened::Lost;
                }
            }
        }
        if let Some(next) = self.waiting.pop_front() {
            self.now = ShelfDownload::new(next.clone()).at_most(MOST_PICTURE);
            self.name = next;
            self.now.start(context);
            return Opened::Moving;
        }
        match self.article.take() {
            Some(article) => Opened::Article(Box::new(Arrived {
                article,
                pictures: std::mem::take(&mut self.pictures),
            })),
            None => Opened::Lost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(year: u16, day: u8) -> Listed {
        Listed {
            date: Date {
                year,
                month: 12,
                day,
            },
            title: format!("Article {year} {day}"),
            minutes: 12,
            pictures: vec![format!("picture-{year}-12-{day:02}-0")],
        }
    }

    #[test]
    fn the_list_comes_back_as_it_was_saved_and_a_damaged_one_does_not() {
        let kept = vec![listed(2026, 25), listed(2026, 24)];
        assert_eq!(decode(&encode(&kept)), Some(kept));
        assert_eq!(decode(b"{\"articles\":"), None);
        assert_eq!(
            decode(b"{\"articles\":[{\"date\":\"soon\"}]}"),
            Some(Vec::new())
        );
    }

    #[test]
    fn the_earliest_article_goes_first_but_never_the_one_just_asked_for() {
        let mut kept = Vec::new();
        for year in 0..4 {
            for day in 1..=10 {
                assert!(keep(&mut kept, listed(2023 + year, day)).is_empty());
            }
        }
        let gone = keep(&mut kept, listed(2016, 3));
        assert_eq!(gone, [listed(2023, 1)]);
        assert!(kept.iter().any(|listed| listed.date.year == 2016));
        assert_eq!(kept.len(), KEPT);
    }
}
