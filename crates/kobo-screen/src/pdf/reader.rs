//! A PDF, from its file to a page that can be read.

use super::layout::{self, Block, Run, SetLine, Sheet};
use super::poppler::{self, About};
use super::wrapping::{self, Ink, Word};
use crate::lighten::Greys;
use crate::piece::Rect;
use crate::writer::{escaped, Written, SENTENCE};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The panel is 1,072 dots across, and its margins take some of them.
const ACROSS: usize = 960;

/// How tall a letter's em stands in the reader's text, in dots.
const EM: f64 = 42.0;

#[derive(Clone, Debug)]
pub struct Made {
    pub written: Written,
    pub title: String,
    /// The first words of each page that are in what was written, for going
    /// to a page when all that is known is its number.
    pub openings: HashMap<usize, String>,
}

/// A document, and what has been read of it.
pub struct Reader {
    file: PathBuf,
    about: About,
    sheets: HashMap<usize, Sheet>,
    /// Pictures that have been drawn, by name, and the folder they are in.
    drawn: (PathBuf, HashMap<String, (usize, usize)>),
}

/// A part of a page to be drawn, and how.
#[derive(Clone)]
enum Task {
    Figure(Rect),
    Formula(Rect),
    Wrapped(Vec<SetLine>),
}

impl Reader {
    /// Nothing when it is not a PDF, or is locked, or there is nothing here to
    /// read one with.
    #[must_use]
    pub fn open(file: &Path) -> Option<Self> {
        Some(Self {
            file: file.to_owned(),
            about: poppler::about(file)?,
            sheets: HashMap::new(),
            drawn: (PathBuf::new(), HashMap::new()),
        })
    }

    #[must_use]
    pub const fn pages(&self) -> usize {
        self.about.pages
    }

    /// Reads some pages, counted from nothing, and draws their figures into a
    /// folder.
    pub fn read(
        &mut self,
        pages: Range<usize>,
        folder: &Path,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Made> {
        let pages = pages.start.min(self.pages())..pages.end.min(self.pages());
        self.look_at(&pages, stop);
        if stop() {
            return None;
        }
        let known = pages.clone().filter_map(|page| self.sheets.get(&page));
        let sheets: Vec<Sheet> = known.cloned().collect();
        let blocks: Vec<Block> = layout::blocks(&sheets, &knows)
            .into_iter()
            .map(|block| match block {
                Block::Picture {
                    page,
                    area,
                    is_formula,
                } => Block::Picture {
                    page: page + pages.start,
                    area,
                    is_formula,
                },
                Block::Typeset { page, lines } => Block::Typeset {
                    page: page + pages.start,
                    lines,
                },
                other => other,
            })
            .collect();
        self.draw(&blocks, layout::body_size(&sheets), folder, stop);
        if stop() {
            return None;
        }
        let written = write(&blocks, &self.drawn.1);
        let openings = pages
            .zip(&sheets)
            .filter_map(|(page, sheet)| Some((page, opening(sheet, &written.paragraphs)?)))
            .collect();
        Some(Made {
            title: self.title(&blocks),
            written,
            openings,
        })
    }

    /// Reads the pages that have not been read yet.
    fn look_at(&mut self, pages: &Range<usize>, stop: &(dyn Fn() -> bool + Sync)) {
        let mut new = pages.clone().filter(|page| !self.sheets.contains_key(page));
        let Some(first) = new.next() else { return };
        let last = new.last().unwrap_or(first);
        #[allow(clippy::range_plus_one)]
        let new = first..last + 1;
        let sheets: Vec<(usize, Sheet)> =
            new.clone().zip(poppler::words(&self.file, &new)).collect();
        let file = &self.file;
        let looked = each(sheets, stop, |(page, mut sheet)| {
            poppler::look(file, page, &mut sheet);
            (page, sheet)
        });
        self.sheets.extend(looked);
    }

    fn title(&self, blocks: &[Block]) -> String {
        let said = self.about.title.trim();
        let is_program = said.to_lowercase().starts_with("microsoft word") || said.contains(".doc");
        if said.split_whitespace().count() >= 2 && !is_program {
            return said.to_owned();
        }
        let heading = blocks.iter().take(6).find_map(|block| match block {
            Block::Heading(1, runs) => Some(layout::text(runs).trim().to_owned()),
            _ => None,
        });
        heading.unwrap_or_else(|| {
            let name = self.file.file_stem().unwrap_or_default();
            name.to_string_lossy().into_owned()
        })
    }

    /// Draws what is to be shown as it was drawn, unless it is in that folder
    /// already.
    fn draw(
        &mut self,
        blocks: &[Block],
        body: f64,
        folder: &Path,
        stop: &(dyn Fn() -> bool + Sync),
    ) {
        if self.drawn.0 != folder {
            self.drawn = (folder.to_owned(), HashMap::new());
        }
        let mut tasks: BTreeMap<usize, Vec<(String, Task)>> = BTreeMap::new();
        for block in blocks {
            let (page, task) = match block {
                Block::Picture {
                    page,
                    area,
                    is_formula: true,
                } => (*page, Task::Formula(*area)),
                Block::Picture { page, area, .. } => (*page, Task::Figure(*area)),
                Block::Typeset { page, lines } => (*page, Task::Wrapped(lines.clone())),
                _ => continue,
            };
            let name = name(block).unwrap_or_default();
            if !self.drawn.1.contains_key(&name) {
                tasks.entry(page).or_default().push((name, task));
            }
        }
        let file = &self.file;
        let sheets = &self.sheets;
        let drawn = each(tasks.into_iter().collect(), stop, |(page, tasks)| {
            let sheet = sheets.get(&page);
            let whole = sheet.map_or_else(Rect::default, |sheet| {
                Rect::new(0.0, 0.0, sheet.width, sheet.height)
            });
            // Everything that goes among the text is drawn to one scale, and
            // cut from a page that is painted once.
            let is_among = tasks
                .iter()
                .any(|(_, task)| !matches!(task, Task::Figure(_)));
            let scale = EM / body;
            let painted = is_among
                .then(|| poppler::paint(file, page, scale, None))
                .flatten();
            tasks
                .into_iter()
                .filter_map(|(name, task)| {
                    let picture = match (&task, &painted) {
                        (Task::Figure(area), _) => figure(file, page, area, &whole),
                        (Task::Formula(area), Some(painted)) => formula(painted, area, scale),
                        (Task::Wrapped(lines), Some(painted)) => wrap(painted, lines, body),
                        _ => None,
                    }
                    .filter(has_ink)?;
                    let (width, height) = (picture.width, picture.height);
                    let size = |length: usize| u32::try_from(length).ok();
                    let bytes =
                        kobo_image::encode_png_grey(size(width)?, size(height)?, &picture.bytes);
                    fs::write(folder.join(&name), bytes.ok()?).ok()?;
                    Some((name, (width, height)))
                })
                .collect::<Vec<_>>()
        });
        self.drawn.1.extend(drawn.into_iter().flatten());
    }
}

/// Does the same to each of many things, several at once.
fn each<T: Send, U: Send>(
    things: Vec<T>,
    stop: &(dyn Fn() -> bool + Sync),
    act: impl Fn(T) -> U + Sync,
) -> Vec<U> {
    // Half of what there is, as the computer is somebody's and they are using
    // it.
    let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
    let hands = (cores / 2).clamp(1, 6).min(things.len());
    let things: Vec<Mutex<Option<T>>> = things
        .into_iter()
        .map(|one| Mutex::new(Some(one)))
        .collect();
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some(thing) = things.get(next.fetch_add(1, Ordering::Relaxed)) {
            if stop() {
                break;
            }
            let thing = thing.lock().unwrap_or_else(PoisonError::into_inner).take();
            done.extend(thing.map(&act));
        }
        done
    };
    std::thread::scope(|scope| {
        let hands: Vec<_> = (0..hands).map(|_| scope.spawn(work)).collect();
        hands
            .into_iter()
            .flat_map(|hand| hand.join().unwrap_or_default())
            .collect()
    })
}

/// The first line of a page that can be found again in what was written.
fn opening(sheet: &Sheet, paragraphs: &[String]) -> Option<String> {
    sheet.lines.iter().find_map(|line| {
        // Its last word may have been broken off at the edge.
        let text = line.text();
        let mut words: Vec<&str> = text.split_whitespace().collect();
        words.pop();
        let words = words.join(" ");
        let is_long = words.chars().count() > 24;
        let is_there = is_long
            && paragraphs
                .iter()
                .any(|paragraph| paragraph.contains(&words));
        is_there.then_some(words)
    })
}

/// Whether something is a word, by the list of them that a computer may have.
fn knows(word: &str) -> bool {
    static KNOWN: OnceLock<HashSet<String>> = OnceLock::new();
    let known = KNOWN.get_or_init(|| {
        let list = fs::read_to_string("/usr/share/dict/words").unwrap_or_default();
        list.lines().map(str::to_lowercase).collect()
    });
    word.len() > 1 && known.contains(word)
}

/// The page a window says it is showing, counted from nothing. Viewers put it
/// after the name of the file, as in `Report.pdf (3 of 12)`.
#[must_use]
pub fn page_in_view(title: &str) -> Option<usize> {
    let title = title.trim_end().trim_end_matches(')');
    let numbers = |text: &str| {
        let start = text
            .trim_end_matches(|letter: char| letter.is_ascii_digit())
            .len();
        (text[start..].parse::<usize>().ok(), start)
    };
    let (last, at) = numbers(title);
    let before = title[..at].trim_end_matches(|letter: char| !letter.is_ascii_digit());
    let between = title[before.len()..at].chars().count();
    let (page, _) = numbers(before);
    let (page, last) = (page?, last?);
    ((1..=8).contains(&between) && page >= 1 && page <= last).then(|| page - 1)
}

// MARK: Pictures

/// A picture's name says which page it is from and where on it.
fn name(block: &Block) -> Option<String> {
    let (page, area) = match block {
        Block::Picture { page, area, .. } => (page, *area),
        Block::Typeset { page, lines } => {
            let frames = lines.iter().map(|line| line.frame);
            (page, frames.reduce(|one, other| one.with(&other))?)
        }
        _ => return None,
    };
    Some(format!(
        "p{}-{:.0}-{:.0}-{:.0}-{:.0}.png",
        page + 1,
        area.x,
        area.y,
        area.width,
        area.height
    ))
}

fn wider(area: &Rect, by: f64) -> Rect {
    Rect::new(
        area.x - by,
        area.y - by,
        area.width + by * 2.0,
        area.height + by * 2.0,
    )
}

/// Draws a figure to fill the reader's width.
fn figure(file: &Path, page: usize, area: &Rect, whole: &Rect) -> Option<Greys> {
    let area = wider(area, 1.0).shared(whole)?;
    let scale = (960.0 / area.width).min(1240.0 / area.height);
    poppler::paint(file, page, scale, Some(&area))
}

/// Cuts a formula from the page, to match the text round it.
fn formula(painted: &Greys, area: &Rect, scale: f64) -> Option<Greys> {
    let area = wider(area, 3.0);
    let cut = cut(painted, &area, scale)?;
    // One as wide as a page of paper is wider than a page of the reader.
    Some(crate::lighten::smaller(&cut, ACROSS))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn cut(painted: &Greys, area: &Rect, scale: f64) -> Option<Greys> {
    let at = |place: f64, most: usize| ((place * scale).max(0.0) as usize).min(most);
    let (left, right) = (at(area.x, painted.width), at(area.right(), painted.width));
    let (top, bottom) = (
        at(area.y, painted.height),
        at(area.bottom(), painted.height),
    );
    if right <= left || bottom <= top {
        return None;
    }
    let rows =
        (top..bottom).map(|y| &painted.bytes[y * painted.width + left..y * painted.width + right]);
    Some(Greys {
        bytes: rows.flatten().copied().collect(),
        width: right - left,
        height: bottom - top,
    })
}

/// Whether anything was drawn there at all.
fn has_ink(picture: &Greys) -> bool {
    let dark = picture.bytes.iter().step_by(7).filter(|grey| **grey < 200);
    dark.take(13).count() > 12
}

/// Wraps lines again at the reader's size, a word at a time, in the type they
/// were set in.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn wrap(painted: &Greys, lines: &[SetLine], body: f64) -> Option<Greys> {
    let scale = EM / body;
    let rows = wrapping::rows(lines);
    let whole = rows
        .iter()
        .map(|row| row.frame)
        .reduce(|one, other| one.with(&other))?;
    let whole = Rect::new(
        (whole.x - 2.0).max(0.0),
        (whole.y - body * 0.6).max(0.0),
        whole.width + 4.0,
        whole.height + body * 1.2,
    );
    let painted = cut(painted, &whole, scale)?;
    let ink = Ink(&painted);
    let at = |place: f64| (((place - whole.y) * scale).max(0.0) as usize).min(painted.height);
    // Each line is cut where there is least between it and the next, as the
    // bottom of a fraction hangs below its line.
    let mut edges = vec![at(rows.first()?.frame.y - body * 0.35)];
    for pair in rows.windows(2) {
        let (from, to) = (
            at(pair[0].base - body * 0.1),
            at(pair[1].base - body * 0.45),
        );
        edges.push(ink.emptiest(from, to));
    }
    edges.push(at(rows.last()?.frame.bottom() + body * 0.35));
    let mut words: Vec<Word> = Vec::new();
    for (row, edge) in rows.iter().zip(edges.windows(2)) {
        let band = edge[0]..edge[1].max(edge[0] + 1).min(painted.height);
        for span in ink.words(&band, (EM * 0.2) as usize) {
            words.push(Word {
                down: ink.tall(&span, &band),
                across: span,
                line: at(row.base),
                joins: false,
            });
        }
        if let Some(last) = words.last_mut().filter(|_| row.is_broken) {
            last.across = ink.without_hyphen(&last.across, &band, (EM * 0.12) as usize);
            last.joins = true;
        }
    }
    let laid = wrapping::lay(&words, ACROSS, (EM * 0.27) as usize, (EM * 1.42) as usize);
    (laid.height > 0).then(|| ink.lay(&laid, ACROSS))
}

// MARK: Writing

/// Writes blocks out as a simple page.
fn write(blocks: &[Block], drawn: &HashMap<String, (usize, usize)>) -> Written {
    let mut out = Written::default();
    let mut is_list = false;
    for block in blocks {
        let is_item = matches!(block, Block::Item(_));
        if is_item != is_list {
            out.html += if is_item { "\n<ul>" } else { "</ul>" };
            is_list = is_item;
        }
        match block {
            Block::Heading(level, runs) => {
                let words = layout::text(runs);
                let words = words.trim();
                out.headings += 1;
                out.letters += words.chars().count();
                out.html += &format!("\n<h{level}>{}</h{level}>", escaped(words));
            }
            Block::Paragraph(runs) | Block::Note(runs) => {
                let words = layout::text(runs).trim().to_owned();
                let count = words.chars().count();
                if count == 0 {
                    continue;
                }
                out.letters += count;
                if count >= SENTENCE {
                    out.prose += count;
                    out.paragraphs.push(words);
                }
                out.html += &if matches!(block, Block::Note(_)) {
                    format!("\n<p><small>{}</small></p>", html(runs))
                } else {
                    format!("\n<p>{}</p>", html(runs))
                };
            }
            Block::Item(runs) | Block::Caption(runs) => {
                out.letters += layout::text(runs).chars().count();
                out.html += &if is_item {
                    format!("<li>{}</li>", html(runs))
                } else {
                    format!("\n<p><small>{}</small></p>", html(runs))
                };
            }
            Block::Picture { .. } | Block::Typeset { .. } => {
                let name = name(block).unwrap_or_default();
                let Some((width, height)) = drawn.get(&name) else {
                    continue;
                };
                let about = match block {
                    Block::Typeset { lines, .. } => {
                        out.prose += lines.len() * 60;
                        out.letters += lines.len() * 60;
                        "Paragraph with formulas"
                    }
                    Block::Picture {
                        is_formula: true, ..
                    } => "Formula",
                    _ => "Figure",
                };
                out.pictures += 1;
                out.html += &format!(
                    "\n<figure><img src=\"{name}\" alt=\"{about}\" width=\"{width}\" \
                     height=\"{height}\"></figure>"
                );
            }
        }
    }
    if is_list {
        out.html += "</ul>";
    }
    out
}

pub(crate) fn html(runs: &[Run]) -> String {
    let mut out = String::new();
    for run in runs {
        let mut html = escaped(&run.text);
        if run.text.trim().is_empty() {
            out += &html;
            continue;
        }
        html = match run.raised {
            0 => html,
            1.. => format!("<sup>{html}</sup>"),
            _ => format!("<sub>{html}</sub>"),
        };
        if run.is_italic || run.is_maths && run.text.chars().any(char::is_alphabetic) {
            html = format!("<em>{html}</em>");
        }
        if run.is_bold {
            html = format!("<strong>{html}</strong>");
        }
        if !run.link.is_empty() {
            html = format!("<a href=\"{}\">{html}</a>", escaped(&run.link));
        }
        out += &html;
    }
    out
}
