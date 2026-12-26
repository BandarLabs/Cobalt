//! Bringing one day's article to the reader: the feed says which it is, then
//! come its text, the terms its pictures may be shown on, and the pictures.
//!
//! Nothing is handed over until all of it is here, so an article is either on
//! the reader and whole or not on it.

use crate::article::{Article, Figure, Parser};
use crate::wiki::{
    credit, details_address, feed_address, fetch, page_address, read_details, read_feed, read_page,
    Featured, MOST_DETAILS, MOST_FEED, MOST_PAGE, MOST_PICTURE,
};
use kobo_sdk::clock::Date;
use kobo_sdk::failure::{Problem, Service};
use kobo_sdk::{Context, Task, TaskId, TaskOutcome};
use std::collections::{BTreeMap, VecDeque};

/// Pictures fetched at once. The runtime allows four tasks an application and
/// the open article wants one or two of them.
const PICTURES_AT_ONCE: usize = 2;
/// Bytes of page read in one turn, which is a few hundredths of a second.
const SLICE: usize = 96 * 1024;
/// A picture past this is made smaller before it is kept.
const LARGE: usize = 600 * 1024;
/// Bytes of pictures one article may hold.
const ALL_PICTURES: usize = 6 * 1024 * 1024;

/// Why there is no article.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Trouble {
    Unreached(Problem),
    /// Something answered that was not Wikipedia. A network that wants
    /// signing in to does this.
    NotWikipedia,
    /// Wikipedia featured nothing that day.
    NoneThatDay,
}

/// What one answer meant.
#[derive(Debug)]
pub enum Heard {
    /// Not a task of this fetch.
    Elsewhere,
    /// Still working. Whether the words on screen are out of date.
    Working(bool),
    Here(Box<Arrived>),
    Stopped(Trouble),
}

/// A whole article, not yet on the shelf.
#[derive(Clone, Debug)]
pub struct Arrived {
    pub article: Article,
    pub pictures: Vec<(String, Vec<u8>)>,
}

#[derive(Debug)]
enum Stage {
    Feed,
    Page(Featured),
    Reading(Featured, u64, Box<Parser>),
    Details,
    Pictures,
    Done,
}

#[derive(Debug)]
pub struct Fetch {
    date: Date,
    stage: Stage,
    /// The one task every stage but the last waits for.
    waiting: Option<TaskId>,
    article: Option<Article>,
    /// Where each picture is, the lead first, and `None` for one that may not
    /// be shown.
    places: Vec<Option<String>>,
    next: VecDeque<usize>,
    coming: BTreeMap<TaskId, usize>,
    pictures: Vec<(String, Vec<u8>)>,
}

/// The shelf file one of a day's pictures is kept in.
fn picture_name(date: Date, number: usize) -> String {
    format!("picture-{date}-{number}")
}

impl Fetch {
    #[must_use]
    pub fn start(context: &mut Context, date: Date) -> Self {
        let mut fetching = Self {
            date,
            stage: Stage::Feed,
            waiting: None,
            article: None,
            places: Vec::new(),
            next: VecDeque::new(),
            coming: BTreeMap::new(),
            pictures: Vec::new(),
        };
        fetching.pump(context);
        fetching
    }

    #[must_use]
    pub const fn date(&self) -> Date {
        self.date
    }

    /// What is being done, for the screen to say.
    #[must_use]
    pub fn doing(&self) -> String {
        match &self.stage {
            Stage::Feed => "Asking which article it is".to_owned(),
            Stage::Page(featured) | Stage::Reading(featured, _, _) => featured.title.clone(),
            Stage::Details | Stage::Pictures | Stage::Done => "Fetching its pictures".to_owned(),
        }
    }

    /// Asks for whatever the stage needs and has not asked for yet.
    pub fn pump(&mut self, context: &mut Context) {
        if self.waiting.is_some() {
            return;
        }
        if matches!(self.stage, Stage::Pictures) {
            self.ask_for_pictures(context);
            return;
        }
        self.waiting = match &self.stage {
            // Tried twice before it is given up on: a reader that has just
            // been woken has not joined its Wi-Fi yet.
            Stage::Feed => context.spawn_retrying(fetch(feed_address(self.date), MOST_FEED)),
            Stage::Page(featured) => {
                context.spawn_retrying(fetch(page_address(&featured.page), MOST_PAGE))
            }
            Stage::Reading(..) => context.spawn(Task::Sleep { seconds: 0 }),
            Stage::Details => {
                let files: Vec<String> = self
                    .article
                    .iter()
                    .flat_map(|article| article.lead.iter().chain(&article.figures))
                    .map(|figure| figure.file.clone())
                    .collect();
                context.spawn(fetch(details_address(&files), MOST_DETAILS))
            }
            Stage::Pictures | Stage::Done => None,
        };
    }

    fn ask_for_pictures(&mut self, context: &mut Context) {
        while self.coming.len() < PICTURES_AT_ONCE {
            let Some(&at) = self.next.front() else {
                return;
            };
            if let Some(url) = self.places[at].clone() {
                let work = fetch(url, MOST_PICTURE);
                if work.is_sendable() {
                    let Some(task) = context.spawn(work) else {
                        return;
                    };
                    self.coming.insert(task, at);
                }
            }
            self.next.pop_front();
        }
    }

    /// Lets go of everything in flight.
    pub fn stop(mut self, context: &mut Context) {
        for task in std::mem::take(&mut self.coming).into_keys() {
            context.cancel(task);
        }
        if let Some(task) = self.waiting {
            context.cancel(task);
        }
    }

    pub fn task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> Heard {
        if let Some(at) = self.coming.remove(&task) {
            if let TaskOutcome::Completed(bytes) = outcome {
                self.take_picture(at, bytes);
            }
            return self.after_pictures(context);
        }
        if self.waiting != Some(task) {
            return Heard::Elsewhere;
        }
        self.waiting = None;
        match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::Feed => {
                let bytes = match answer(outcome) {
                    Ok(bytes) => bytes,
                    Err(trouble) => return Heard::Stopped(trouble),
                };
                match read_feed(bytes) {
                    None => return Heard::Stopped(Trouble::NotWikipedia),
                    Some(None) => return Heard::Stopped(Trouble::NoneThatDay),
                    Some(Some(featured)) => self.stage = Stage::Page(featured),
                }
            }
            Stage::Page(featured) => {
                let bytes = match answer(outcome) {
                    Ok(bytes) => bytes,
                    Err(trouble) => return Heard::Stopped(trouble),
                };
                let Some((text, revision)) = read_page(bytes) else {
                    return Heard::Stopped(Trouble::NotWikipedia);
                };
                let parser = Parser::new(text, featured.lead.as_deref().unwrap_or_default());
                self.stage = Stage::Reading(featured, revision, Box::new(parser));
            }
            Stage::Reading(featured, revision, mut parser) => {
                if !parser.read(SLICE) {
                    self.stage = Stage::Reading(featured, revision, parser);
                    self.pump(context);
                    return Heard::Working(false);
                }
                return self.take_article(context, featured, revision, *parser);
            }
            Stage::Details => {
                self.stage = Stage::Pictures;
                // Without this answer nobody knows whose the pictures are, so
                // the article goes without them.
                if let TaskOutcome::Completed(bytes) = outcome {
                    self.take_details(bytes);
                }
                return self.after_pictures(context);
            }
            Stage::Pictures | Stage::Done => return Heard::Elsewhere,
        }
        self.pump(context);
        Heard::Working(true)
    }

    fn take_article(
        &mut self,
        context: &mut Context,
        featured: Featured,
        revision: u64,
        parser: Parser,
    ) -> Heard {
        let parsed = parser.finish();
        if parsed.blocks.is_empty() {
            return Heard::Stopped(Trouble::NotWikipedia);
        }
        self.article = Some(Article {
            date: self.date,
            title: featured.title,
            description: featured.description,
            address: featured.address,
            revision,
            words: parsed.words,
            tables: parsed.tables,
            opening: featured.opening,
            lead: featured
                .lead
                .filter(|file| crate::article::is_drawable(file))
                .map(|file| Figure {
                    file,
                    ..Figure::default()
                }),
            blocks: parsed.blocks,
            figures: parsed.figures,
        });
        let pictured = self
            .article
            .as_ref()
            .is_some_and(|article| article.lead.is_some() || !article.figures.is_empty());
        if !pictured {
            self.stage = Stage::Pictures;
            return self.after_pictures(context);
        }
        self.stage = Stage::Details;
        self.pump(context);
        Heard::Working(true)
    }

    fn take_details(&mut self, bytes: &[u8]) {
        let details = read_details(bytes);
        let Some(article) = &mut self.article else {
            return;
        };
        // The lead is always number nought, whether there is one or not, so a
        // picture's number says which it is.
        self.places = match &mut article.lead {
            Some(lead) => credit(std::slice::from_mut(lead), &details),
            None => vec![None],
        };
        self.places.extend(credit(&mut article.figures, &details));
        self.next = (0..self.places.len())
            .filter(|at| self.places[*at].is_some())
            .collect();
    }

    fn take_picture(&mut self, at: usize, bytes: &[u8]) {
        let held: usize = self.pictures.iter().map(|(_, bytes)| bytes.len()).sum();
        let Some(bytes) = printable(bytes).filter(|bytes| held + bytes.len() <= ALL_PICTURES)
        else {
            return;
        };
        let Some(article) = &mut self.article else {
            return;
        };
        let figure = if at == 0 {
            article.lead.as_mut()
        } else {
            article.figures.get_mut(at - 1)
        };
        if let Some(figure) = figure {
            let name = picture_name(self.date, at);
            figure.kept = Some(name.clone());
            self.pictures.push((name, bytes));
        }
    }

    fn after_pictures(&mut self, context: &mut Context) -> Heard {
        self.pump(context);
        if !self.next.is_empty() || !self.coming.is_empty() {
            return Heard::Working(false);
        }
        self.stage = Stage::Done;
        match self.article.take() {
            Some(article) => Heard::Here(Box::new(Arrived {
                article,
                pictures: std::mem::take(&mut self.pictures),
            })),
            None => Heard::Elsewhere,
        }
    }
}

fn answer(outcome: &TaskOutcome) -> Result<&[u8], Trouble> {
    let wikipedia = Service::new("Wikipedia");
    match outcome {
        TaskOutcome::Completed(bytes) => Ok(bytes),
        TaskOutcome::Failed(error) => Err(Trouble::Unreached(wikipedia.explain(*error))),
        TaskOutcome::Cancelled => Err(Trouble::Unreached(
            wikipedia.explain(kobo_sdk::TaskError::TimedOut),
        )),
    }
}

/// A picture fit to keep, or nothing when it cannot be drawn or is too small
/// to show anything.
fn printable(bytes: &[u8]) -> Option<Vec<u8>> {
    let (width, height) = kobo_image::size(bytes).ok()?;
    if width < 160 || height < 120 {
        return None;
    }
    if bytes.len() <= LARGE {
        return Some(bytes.to_vec());
    }
    let mut smaller = match kobo_bookview::shrunk_photo(bytes, 700, 500) {
        Some(picture) => picture,
        None => kobo_image::decode(bytes).ok()?,
    }
    .fit(900, 1_100)
    .ok()?;
    // Sixteen greys are all the panel has, and a file of sixteen greys packs
    // into about half the room.
    smaller.dither(kobo_image::PANEL_GREYS);
    kobo_image::encode_png_grey(smaller.width(), smaller.height(), smaller.grey()).ok()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::article::tests::PAGE;
    use kobo_json::ObjectBuilder;
    use kobo_sdk::prelude::{ActionId, AppRunner, Command, KoboApp};
    use kobo_sdk::TaskError;

    pub const DAY: Date = Date {
        year: 2026,
        month: 12,
        day: 24,
    };

    /// Wikipedia as these tests need it, with an article made up for them.
    #[must_use]
    pub fn wikipedia(url: &str) -> TaskOutcome {
        TaskOutcome::Completed(if url.contains("/feed/featured/") {
            br#"{"tfa":{"titles":{"canonical":"Skerry_Point_Light","normalized":"Skerry Point Light"},"description":"Lighthouse on an invented coast","extract":"Skerry Point Light is a lighthouse at the mouth of an invented harbour.","originalimage":{"source":"https://upload.example/a/ab/Lead.jpg"},"content_urls":{"desktop":{"page":"https://en.wikipedia.org/wiki/Example"}}}}"#.to_vec()
        } else if url.contains("action=parse") {
            let page = ObjectBuilder::new()
                .set("revid", 12_u32)
                .set("text", PAGE)
                .build();
            ObjectBuilder::new()
                .set("parse", page)
                .build()
                .to_json()
                .into_bytes()
        } else if url.contains("action=query") {
            br#"{"query":{"pages":[
                {"title":"File:Lead.jpg","imageinfo":[{"thumburl":"https://upload.example/lead.png","extmetadata":{"LicenseShortName":{"value":"CC BY-SA 4.0"},"Artist":{"value":"A. Keeper"}}}]},
                {"title":"File:The lamp room, 1911 (north).jpg","imageinfo":[{"thumburl":"https://upload.example/lamp.png","extmetadata":{"LicenseShortName":{"value":"Fair use"},"Artist":{"value":"Somebody"}}}]}
            ]}}"#.to_vec()
        } else {
            kobo_image::encode_png_grey(400, 300, &vec![90; 120_000]).expect("a picture")
        })
    }

    struct Bench {
        fetch: Option<Fetch>,
        said: Option<Heard>,
    }

    impl KoboApp for Bench {
        fn on_start(&mut self, context: &mut Context) {
            self.fetch = Some(Fetch::start(context, DAY));
        }

        fn on_action(&mut self, _: &mut Context, _: ActionId) {}

        fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
            if let Some(fetch) = &mut self.fetch {
                match fetch.task(context, task, &outcome) {
                    Heard::Working(_) | Heard::Elsewhere => {}
                    said => self.said = Some(said),
                }
            }
        }
    }

    fn run(network: impl Fn(&str) -> TaskOutcome) -> (Heard, Vec<String>) {
        let mut runner = AppRunner::new(Bench {
            fetch: None,
            said: None,
        });
        let mut asked = Vec::new();
        let mut waiting: VecDeque<Command> = runner.start().into();
        while let Some(command) = waiting.pop_front() {
            let Command::Spawn { task, work } = command else {
                continue;
            };
            let outcome = if let Task::Fetch { url, .. } = work {
                asked.push(url.clone());
                network(&url)
            } else {
                TaskOutcome::Completed(Vec::new())
            };
            waiting.extend(runner.task_outcome(task, outcome));
            if let Some(said) = runner.app_mut().said.take() {
                return (said, asked);
            }
        }
        panic!("the fetch stopped without saying why");
    }

    #[test]
    fn an_article_arrives_whole_with_the_pictures_that_may_be_shown() {
        let (heard, asked) = run(wikipedia);
        let Heard::Here(arrived) = heard else {
            panic!("nothing arrived: {heard:?}");
        };
        let article = &arrived.article;
        assert_eq!(article.title, "Skerry Point Light");
        assert_eq!(article.revision, 12);
        let lead = article.lead.as_ref().expect("a lead picture");
        assert_eq!(lead.credit, "A. Keeper, CC BY-SA 4.0.");
        assert_eq!(lead.kept.as_deref(), Some("picture-2026-12-24-0"));
        assert_eq!(article.figures[0].kept, None, "not free to show");
        assert_eq!(arrived.pictures.len(), 1);
        assert!(!asked.iter().any(|url| url.contains("lamp.png")));
    }

    #[test]
    fn an_article_arrives_without_pictures_when_nobody_can_say_whose_they_are() {
        let (heard, _) = run(|url| {
            if url.contains("action=query") {
                TaskOutcome::Failed(TaskError::TimedOut)
            } else {
                wikipedia(url)
            }
        });
        let Heard::Here(arrived) = heard else {
            panic!("nothing arrived: {heard:?}");
        };
        assert!(arrived.pictures.is_empty());
    }

    #[test]
    fn each_way_of_failing_is_told_apart() {
        let (heard, _) = run(|_| TaskOutcome::Failed(TaskError::Offline));
        assert!(matches!(heard, Heard::Stopped(Trouble::Unreached(_))));
        let (heard, _) = run(|_| TaskOutcome::Completed(b"<html>Sign in</html>".to_vec()));
        assert!(matches!(heard, Heard::Stopped(Trouble::NotWikipedia)));
        let (heard, _) = run(|_| TaskOutcome::Completed(b"{\"mostread\":{}}".to_vec()));
        assert!(matches!(heard, Heard::Stopped(Trouble::NoneThatDay)));
        let (heard, _) = run(|url| {
            if url.contains("action=parse") {
                TaskOutcome::Completed(b"{\"error\":{}}".to_vec())
            } else {
                wikipedia(url)
            }
        });
        assert!(matches!(heard, Heard::Stopped(Trouble::NotWikipedia)));
    }
}
