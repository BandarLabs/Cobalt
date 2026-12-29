//! Reader mode: the article of the page in front, opened as a book.
//!
//! It takes the way Send to Kobo takes on a computer, with the same code: the
//! article is found in the page, its pictures are fitted to the panel, and the
//! two are bound into an EPUB that Cobalt's reader opens. So an article reads
//! the same whether the computer sent it or not, with the reader's type, its
//! sizes, its contents and its marks. Nothing is saved until its reader asks for
//! it, and then the very book that is open is.
//!
//! The page is taken as its scripts have left it, since many put the article
//! there. Finding the article and fitting a picture each keep the processor
//! busy for a moment, so they are done one at a time, with the panel free to
//! answer in between.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use kobo_article::{Draft, Options, Refusal};
use kobo_sdk::{Context, ScreenBuilder, Task, TaskId, TaskOutcome};
use kobo_ui::{FontSize, PictureHandle, Rect, TilePicture};
use kobo_web_document::{Block, Document, Inline, Url};

use crate::downloads::Book;
use crate::image_supply::ImageSupply;

/// The most pictures one article is given.
const PICTURES: usize = 12;
/// The largest picture file, and all of them together.
const PICTURE_BYTES: usize = 2 * 1024 * 1024;
const ALL_PICTURES: usize = 8 * 1024 * 1024;
/// How long the article waits for its pictures. Whoever asked for it wants to
/// read, and it is whole without those that are late.
const PATIENCE: Duration = Duration::from_secs(12);
/// How long one dot stays black while an article is made. Faster than this and
/// the panel is still drawing the last one.
const BEAT: Duration = Duration::from_millis(800);
/// For how many articles the place is remembered while Browse is open.
const PLACES: usize = 32;

/// A paragraph shorter than this says nothing about what kind of page it is
/// on: menus, teasers and captions are full of them.
const TELLING: usize = 140;
/// How much the longer paragraphs have to come to. One of 540 letters is
/// enough, and so are three of 185.
const ENOUGH: f64 = 20.0;

/// Whether the page looks like something to read from its start to its end.
///
/// This is the quick look that other browsers take before they offer their own
/// reader mode, with the same measure: each paragraph counts by the root of
/// what it has over [`TELLING`] letters. It is only for the menu. Whether there
/// is an article is found out when it is asked for. The front page of a site is
/// never offered: its teasers can be as long as paragraphs, and what is read
/// from start to end has an address of its own.
pub(crate) fn is_worth_offering(document: &Document, url: &Url) -> bool {
    fn weigh(blocks: &[Block], score: &mut f64) {
        for block in blocks {
            match block {
                Block::Paragraph { content, .. } => {
                    let (mut all, mut linked) = (0, 0);
                    count(content, false, &mut all, &mut linked);
                    // A paragraph that is all link is a teaser of another page.
                    if linked * 2 < all {
                        let over = all.saturating_sub(TELLING);
                        *score += f64::from(u32::try_from(over).unwrap_or(u32::MAX)).sqrt();
                    }
                }
                Block::Quote(blocks) => weigh(blocks, score),
                _ => {}
            }
        }
    }
    if url.path() == "/" && url.query().is_none() {
        return false;
    }
    let mut score = 0.0;
    weigh(&document.blocks, &mut score);
    score > ENOUGH
}

fn count(content: &[Inline], in_link: bool, all: &mut usize, linked: &mut usize) {
    for piece in content {
        match piece {
            Inline::Text(text)
            | Inline::ColouredText { text, .. }
            | Inline::Code(text)
            | Inline::Formula { text, .. } => {
                let letters = text.chars().count();
                *all += letters;
                *linked += if in_link { letters } else { 0 };
            }
            Inline::Emphasis(inner) | Inline::Strong(inner) | Inline::Inert(inner) => {
                count(inner, in_link, all, linked);
            }
            Inline::Link { label, .. } => count(label, true, all, linked),
            Inline::LineBreak => {}
        }
    }
}

/// What it says under the dots.
const SAID: &str = "Processing";

/// Three dots that turn black one after another, as those under the logo do
/// while Cobalt starts. A still page would look as if Browse had stopped.
struct Dots {
    picture: Option<TilePicture>,
    black: usize,
    since: Instant,
}

impl Dots {
    const HANDLE: PictureHandle = PictureHandle(0x7fff_0005);

    fn new(context: &mut Context) -> Self {
        let mut this = Self {
            picture: None,
            black: 0,
            since: Instant::now(),
        };
        this.draw(context);
        this
    }

    /// Goes on to the next dot when this one has been black long enough.
    fn beat(&mut self, context: &mut Context) {
        if self.since.elapsed() >= BEAT {
            self.black = (self.black + 1) % kobo_ui::LOADING_DOTS;
            self.since = Instant::now();
            self.draw(context);
        }
    }

    fn draw(&mut self, context: &mut Context) {
        // The dots go by the width of the panel, so they are drawn on one of
        // that width and cut out.
        let width = context.metrics().width.max(1);
        let (wide, line) = kobo_ui::measure_text(SAID, FontSize::Caption);
        let dots = width / 20;
        let height = dots + line;
        let (Ok(across), Ok(down)) = (usize::try_from(width), usize::try_from(height)) else {
            return;
        };
        let mut surface = kobo_ui::Surface::new(across, down);
        let area = |y, height| Rect {
            x: 0,
            y,
            width,
            height,
        };
        let row = kobo_ui::draw_loading(&mut surface, area(0, dots), self.black);
        kobo_ui::draw_text(
            &mut surface,
            SAID,
            (width - wide) / 2,
            dots,
            FontSize::Caption,
            kobo_ui::tone::MUTED,
            area(dots, line),
        );
        // Some paper around it, so that no edge of a dot or a letter is cut.
        let around = row.height;
        let left = (row.x.min((width - wide) / 2) - around)
            .max(0)
            .unsigned_abs() as usize;
        let right = across - left;
        let grey: Vec<u8> = surface
            .pixels
            .chunks(across)
            .flat_map(|line| &line[left..right])
            .copied()
            .collect();
        let cut = u32::try_from(right - left).unwrap_or(1);
        self.picture = context.put_picture(Self::HANDLE, cut, height.unsigned_abs(), grey);
    }
}

/// How far an article has come.
enum Stage {
    /// The page has yet to be searched for it.
    Page(String),
    /// Its pictures are on their way.
    Fetching(Box<Draft>),
    /// They are being fitted to the panel, one after another.
    Fitting(Box<Draft>, Vec<(String, Vec<u8>)>),
    /// The reader has it.
    Open,
    /// There is none to show, and why.
    Refused(String),
}

/// What has become of an article after a step.
pub(crate) enum Step {
    /// The task was for something else.
    Elsewhere,
    Waiting,
    /// This is it, for the reader to open.
    Ready(Book),
}

pub(crate) struct ReaderMode {
    url: Url,
    stage: Stage,
    options: Options,
    pictures: ImageSupply,
    /// A moment for the panel between two pieces of work, or the wait for
    /// pictures that are late.
    rest: Option<TaskId>,
    dots: Dots,
    until: Instant,
}

impl ReaderMode {
    pub(crate) fn new(
        context: &mut Context,
        url: &Url,
        html: Result<String, String>,
        colour: bool,
    ) -> Self {
        let metrics = context.metrics();
        let mut this = Self {
            url: url.without_fragment(),
            stage: html.map_or_else(Stage::Refused, Stage::Page),
            options: Options {
                colour,
                panel: (metrics.width.unsigned_abs(), metrics.height.unsigned_abs()),
                max_pictures: PICTURES,
                max_picture_bytes: PICTURE_BYTES,
                max_book_bytes: crate::downloads::BOOK_LIMIT,
                ..Options::default()
            },
            pictures: ImageSupply::with_limits(PICTURES, PICTURE_BYTES, ALL_PICTURES),
            rest: None,
            dots: Dots::new(context),
            until: Instant::now(),
        };
        this.rest_for(context, 0);
        this
    }

    fn rest_for(&mut self, context: &mut Context, seconds: u32) {
        if let Some(rest) = self.rest.take() {
            context.cancel(rest);
        }
        self.rest = context.spawn(Task::Sleep { seconds });
    }

    pub(crate) fn address(&self) -> &Url {
        &self.url
    }
    pub(crate) fn is_open(&self) -> bool {
        matches!(self.stage, Stage::Open)
    }

    pub(crate) fn end(&mut self, context: &mut Context) {
        if let Some(rest) = self.rest.take() {
            context.cancel(rest);
        }
        self.pictures.clear(context);
    }

    pub(crate) fn refuse(&mut self, reason: &str) {
        self.stage = Stage::Refused(reason.to_owned());
    }

    /// Goes on, if this is what it was waiting for.
    pub(crate) fn task(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> Step {
        let rested = self.rest == Some(task);
        if rested {
            self.rest = None;
        } else if !self.pictures.on_task(context, task, outcome) {
            // The page may have had every place for a task when this wanted
            // one. The end of any other makes room.
            let is_owed = matches!(self.stage, Stage::Page(_) | Stage::Fitting(..));
            if is_owed && self.rest.is_none() {
                self.rest_for(context, 0);
            }
            return Step::Elsewhere;
        }
        self.go_on(context, rested)
    }

    fn go_on(&mut self, context: &mut Context, rested: bool) -> Step {
        self.dots.beat(context);
        match std::mem::replace(&mut self.stage, Stage::Open) {
            Stage::Page(html) if rested => {
                match kobo_article::draft(&html, &self.url.to_string()) {
                    Ok(draft) => {
                        self.ask_for_pictures(context, &draft);
                        self.stage = Stage::Fetching(Box::new(draft));
                        return self.go_on(context, false);
                    }
                    Err(refusal) => self.refuse(&said(&refusal)),
                }
            }
            Stage::Fetching(draft) => {
                let is_late = Instant::now() >= self.until;
                if is_late || self.pictures.outcome().is_some() {
                    let files = self.pictures.take(context);
                    self.stage = Stage::Fitting(draft, files);
                    self.rest_for(context, 0);
                } else {
                    self.stage = Stage::Fetching(draft);
                    if self.rest.is_none() {
                        self.rest_for(context, 1);
                    }
                }
            }
            Stage::Fitting(mut draft, mut files) if rested => {
                if let Some((address, bytes)) = files.pop() {
                    if crate::decoder::size(&bytes).is_some() {
                        draft.give(&address, &bytes, &self.options);
                    }
                    self.stage = Stage::Fitting(draft, files);
                    self.rest_for(context, 0);
                } else {
                    match draft.finish(&self.options) {
                        Ok(book) => {
                            return Step::Ready(Book {
                                title: book.title,
                                epub: book.epub,
                            })
                        }
                        Err(refusal) => self.refuse(&said(&refusal)),
                    }
                }
            }
            same => self.stage = same,
        }
        Step::Waiting
    }

    fn ask_for_pictures(&mut self, context: &mut Context, draft: &Draft) {
        self.until = Instant::now() + PATIENCE;
        let sources: Vec<(String, Url)> = draft
            .wanted()
            .into_iter()
            .filter_map(|address| {
                let url = Url::parse(&address).ok()?.upgraded();
                Some((address, url))
            })
            .collect();
        self.pictures.begin(context, &sources);
    }

    /// What to show until the reader has it.
    pub(crate) fn screen(&self) -> ScreenBuilder {
        let screen = ScreenBuilder::new("browser-reader-mode")
            .top_bar("Reader mode")
            .owns_back(true);
        if let Stage::Refused(reason) = &self.stage {
            return screen
                .heading("Can't open in reader mode")
                .text(reason)
                .button("leave-reader-mode", "Back to page");
        }
        let screen = screen.fill();
        match self.dots.picture {
            Some(dots) => screen.unframed_picture(dots, 15),
            None => screen.secondary(SAID),
        }
        .fill()
    }
}

/// Said to somebody who has the page in front of them and asked for no link.
fn said(refusal: &Refusal) -> String {
    match refusal {
        Refusal::NotAnArticle | Refusal::MostlyLeftOut => {
            "There is no article on this page.".to_owned()
        }
        Refusal::Paywalled => "This page only has the start of the article.".to_owned(),
        other => other.to_string(),
    }
}

/// Where each article was left, and how its reader was set, while Browse is
/// open.
#[derive(Default)]
pub(crate) struct Places {
    by_address: BTreeMap<String, kobo_read::Memory>,
    last: Option<kobo_read::Memory>,
}

impl Places {
    pub(crate) fn keep(&mut self, url: &Url, memory: &kobo_read::Memory) {
        let address = url.to_string();
        if self.by_address.len() >= PLACES && !self.by_address.contains_key(&address) {
            self.by_address.pop_first();
        }
        self.by_address.insert(address, memory.clone());
        self.last = Some(memory.clone());
    }

    /// An article read before opens where it was left. Another opens at its
    /// start, in the type that was chosen last.
    pub(crate) fn of(&self, url: &Url) -> kobo_read::Memory {
        let mut memory = self
            .by_address
            .get(&url.to_string())
            .cloned()
            .unwrap_or_default();
        if let Some(last) = &self.last {
            memory.scale = last.scale;
            memory.full_page = last.full_page;
        } else {
            // Leave a way back in sight the first time.
            memory.full_page = false;
        }
        memory
    }
}
