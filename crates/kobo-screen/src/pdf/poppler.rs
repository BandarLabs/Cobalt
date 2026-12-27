//! What is on the pages of a PDF, by the tools nearly every Linux desktop
//! has for asking.
//!
//! One of them says where every run of words is, and in which font. None says
//! where the figures and the rules of a table are, so a page is painted, the
//! words are taken off it, and what is left is what was drawn.

use super::layout::{Line, Run, Sheet};
use crate::lighten::Greys;
use crate::piece::{joined, Rect};
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};

/// Dots to the point in what the words are measured in, which is the most the
/// tool will give. It has whole numbers for everything.
const MEASURE: f64 = 3.0;

/// Dots to the point of the page the drawings are looked for on.
const PAINTED: f64 = 2.0;

/// What a document says of itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub pages: usize,
    pub title: String,
}

/// What one of the tools says of a file.
fn ask(program: &str, arguments: &[&str], file: &Path) -> Vec<u8> {
    Command::new(program)
        .args(arguments)
        .arg(file)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|said| said.stdout)
        .unwrap_or_default()
}

/// Whether the tools are here at all.
#[must_use]
pub fn is_here() -> bool {
    let asked = Command::new("pdftohtml")
        .arg("-v")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    asked.is_ok()
}

#[must_use]
pub fn about(file: &Path) -> Option<About> {
    let said = ask("pdfinfo", &["-enc", "UTF-8"], file);
    let said = String::from_utf8_lossy(&said);
    let value = |name: &str| {
        let line = said.lines().find_map(|line| line.strip_prefix(name))?;
        Some(line.trim().to_owned())
    };
    let pages = value("Pages:")?.parse().ok().filter(|pages| *pages > 0)?;
    Some(About {
        pages,
        title: value("Title:").unwrap_or_default(),
    })
}

/// The words of some pages, counted from nothing, with nothing yet of what is
/// drawn there.
#[must_use]
pub fn words(file: &Path, pages: &Range<usize>) -> Vec<Sheet> {
    let (first, last) = ((pages.start + 1).to_string(), pages.end.to_string());
    let arguments = [
        "-xml",
        "-i",
        "-hidden",
        "-stdout",
        "-zoom",
        "3",
        "-fontfullname",
        "-f",
        &first,
        "-l",
        &last,
    ];
    sheets(&String::from_utf8_lossy(&ask(
        "pdftohtml",
        &arguments,
        file,
    )))
}

/// Paints a page, or a part of it that is measured in points, in greys.
#[must_use]
pub fn paint(file: &Path, page: usize, scale: f64, part: Option<&Rect>) -> Option<Greys> {
    let page = (page + 1).to_string();
    let dots = format!("{:.3}", scale * 72.0);
    let mut arguments = vec![
        "-gray",
        "-hide-annotations",
        "-r",
        &dots,
        "-f",
        &page,
        "-l",
        &page,
    ];
    let whole = |length: f64| format!("{:.0}", (length * scale).max(0.0));
    let crop = part.map(|part| [part.x, part.y, part.width, part.height].map(whole));
    if let Some([x, y, width, height]) = &crop {
        arguments.extend(["-x", x, "-y", y, "-W", width, "-H", height]);
    }
    picture(&ask("pdftoppm", &arguments, file))
}

/// A picture in the plainest form there is: a line that says how large it is
/// and a byte for each dot.
fn picture(bytes: &[u8]) -> Option<Greys> {
    // `P5`, the width and the height, and the most a dot can be, each ended by
    // one space or line.
    let mut rest = bytes;
    let mut part = || {
        let end = rest.iter().position(u8::is_ascii_whitespace)?;
        let (part, after) = rest.split_at(end);
        rest = &after[1..];
        std::str::from_utf8(part).ok()
    };
    if part()? != "P5" {
        return None;
    }
    let (width, height) = (part()?.parse().ok()?, part()?.parse().ok()?);
    let _ = part()?;
    let count = usize::checked_mul(width, height).filter(|count| *count > 0)?;
    Some(Greys {
        bytes: rest.get(..count)?.to_vec(),
        width,
        height,
    })
}

// MARK: Words

/// One run of words as the tool gives it.
struct Piece {
    frame: Rect,
    size: f64,
    /// Where its letters stand.
    base: f64,
    runs: Vec<Run>,
}

/// What a font's name says about it.
#[derive(Clone, Copy, Default)]
struct Face {
    size: f64,
    is_bold: bool,
    is_italic: bool,
    signs: Signs,
}

/// What kind of font for formulas it is, if it is one.
#[derive(Clone, Copy, Default, PartialEq)]
enum Signs {
    #[default]
    None,
    Usual,
    /// Roots hang below the line in these, and are put above it so that they
    /// reach over what is under them.
    Hanging,
    /// Has large signs in it where other fonts have letters. Its roots hang as
    /// well.
    Large,
}

impl Face {
    fn new(name: &str, size: f64) -> Self {
        const MATHS: &[&str] = &[
            "cmmi", "cmsy", "cmex", "msbm", "msam", "eufm", "math", "symbol", "mtmi", "mtsy",
            "txsy", "txmi", "rsfs", "lmmi", "lmsy", "lmex",
        ];
        const BOLD: &[&str] = &["bold", "black", "heavy", "cmbx", "-medi", "semibd", "sfbx"];
        const ITALIC: &[&str] = &["ital", "obli", "cmti", "slant", "cmsl", "sfti", "-it"];
        let name = name.to_lowercase();
        let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
        let signs = if has(&["cmex", "lmex"]) {
            Signs::Large
        } else if has(&["cmsy", "lmsy"]) {
            Signs::Hanging
        } else if has(MATHS) {
            Signs::Usual
        } else {
            Signs::None
        };
        let is_maths = signs != Signs::None;
        Self {
            size,
            is_bold: !is_maths && (has(BOLD) || name.ends_with("-bd")),
            is_italic: !is_maths && has(ITALIC),
            signs,
        }
    }
}

/// The value a tag has for a name.
fn value<'t>(tag: &'t str, name: &str) -> Option<&'t str> {
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[at..].split('"').next()
}

fn measure(tag: &str, name: &str) -> Option<f64> {
    let dots: f64 = value(tag, name)?.parse().ok()?;
    Some(dots / MEASURE)
}

fn sheets(said: &str) -> Vec<Sheet> {
    let mut faces: HashMap<String, Face> = HashMap::new();
    let mut sheets = Vec::new();
    for page in said.split("<page ").skip(1) {
        let page = page.split("</page>").next().unwrap_or(page);
        let head = format!(" {}", page.split('>').next().unwrap_or_default());
        let mut pieces = Vec::new();
        for part in page.split('<').skip(1) {
            if let Some(font) = part.strip_prefix("fontspec") {
                let size = measure(font, "size").unwrap_or_default();
                let face = Face::new(value(font, "family").unwrap_or_default(), size);
                let id = value(font, "id").unwrap_or_default();
                faces.insert(id.to_owned(), face);
            }
        }
        for text in page.split("<text").skip(1) {
            let text = text.split("</text>").next().unwrap_or(text);
            pieces.extend(piece(text, &faces));
        }
        sheets.push(Sheet {
            lines: lines(pieces),
            width: measure(&head, "width").unwrap_or_default(),
            height: measure(&head, "height").unwrap_or_default(),
            ..Sheet::default()
        });
    }
    sheets
}

fn piece(text: &str, faces: &HashMap<String, Face>) -> Option<Piece> {
    let (tag, inside) = text.split_once('>')?;
    let frame = Rect::new(
        measure(tag, "left")?,
        measure(tag, "top")?,
        measure(tag, "width")?,
        measure(tag, "height")?,
    );
    let face = faces.get(value(tag, "font")?).copied().unwrap_or_default();
    // Words set up the side of something are said to have no width. They are
    // a stamp on the page or a name in a figure, and are left in the drawing.
    if frame.width <= 0.0 {
        return None;
    }
    let runs = runs(inside, face);
    let hangs = matches!(face.signs, Signs::Hanging | Signs::Large);
    let is_root = hangs && runs.first()?.text.starts_with('√');
    let hung = if is_root { face.size * 0.84 } else { 0.0 };
    let frame = Rect {
        y: frame.y + hung,
        ..frame
    };
    (!runs.is_empty()).then_some(Piece {
        frame,
        size: face.size,
        // Fonts say how far above the line and below it their letters reach,
        // and nearly all of them say about the same.
        base: frame.y + frame.height * 0.77,
        runs,
    })
}

/// The words inside one, where a part of them is a link.
fn runs(inside: &str, face: Face) -> Vec<Run> {
    let mut link = String::new();
    let mut runs: Vec<Run> = Vec::new();
    for (index, part) in inside.split('<').enumerate() {
        let words = if index == 0 {
            part
        } else {
            let Some((tag, words)) = part.split_once('>') else {
                continue;
            };
            if tag == "/a" {
                link.clear();
            } else if let Some(address) = tag.strip_prefix('a').and_then(|tag| value(tag, "href")) {
                // The others go to a page of the same document.
                if address.starts_with("http") {
                    link = plain(address);
                }
            }
            words
        };
        if words.is_empty() {
            continue;
        }
        let mut text = joined(accented(&plain(words)));
        if face.signs == Signs::Large {
            text = text.chars().filter_map(large_sign).collect();
        }
        if face.signs != Signs::None {
            text = without_kerns(&text);
        }
        match runs.last_mut() {
            Some(last) if last.link == link => last.text.push_str(&text),
            _ => runs.push(Run {
                text,
                is_bold: face.is_bold,
                is_italic: face.is_italic,
                is_maths: face.signs != Signs::None,
                raised: 0,
                link: link.clone(),
            }),
        }
    }
    runs
}

/// The same words with every accent put on the letter after it. Some programs
/// set an "i" with two dots over it as the dots and then an "i" that has none
/// of its own.
fn accented(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    let mut letters = words.chars().peekable();
    while let Some(letter) = letters.next() {
        let accent = match letter {
            '\u{b4}' => '\u{301}',
            '`' => '\u{300}',
            '\u{a8}' => '\u{308}',
            '\u{2c6}' => '\u{302}',
            '\u{2dc}' => '\u{303}',
            '\u{2c7}' => '\u{30c}',
            '\u{2da}' => '\u{30a}',
            letter => {
                out.push(letter);
                continue;
            }
        };
        let base = match letters.peek() {
            Some('\u{131}') => Some('i'),
            Some('\u{237}') => Some('j'),
            next => next.copied(),
        };
        let both = base.and_then(|base| unicode_normalization::char::compose(base, accent));
        out.push(both.unwrap_or(letter));
        if both.is_some() {
            letters.next();
        }
    }
    out
}

/// What the font for large signs has in place of a letter.
fn large_sign(letter: char) -> Option<char> {
    match letter {
        'P' | 'X' => Some('∑'),
        'Q' | 'Y' => Some('∏'),
        'R' | 'Z' => Some('∫'),
        'p'..='s' => Some('√'),
        letter => (!letter.is_control()).then_some(letter),
    }
}

/// Takes out the spaces between letters of a formula. They are only the room
/// that slanted letters are given.
fn without_kerns(text: &str) -> String {
    let letters: Vec<char> = text.chars().collect();
    let is_letter = |at: Option<usize>| {
        at.and_then(|at| letters.get(at))
            .is_some_and(|letter| letter.is_alphabetic())
    };
    let kept = letters.iter().enumerate().filter(|(at, letter)| {
        **letter != ' ' || !is_letter(at.checked_sub(1)) || !is_letter(Some(at + 1))
    });
    kept.map(|(_, letter)| *letter).collect()
}

fn plain(words: &str) -> String {
    let mut out = String::new();
    let mut rest = words;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|end| *end < 10);
        let Some(end) = end else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let number = name.strip_prefix("#x").map_or_else(
            || {
                name.strip_prefix('#')
                    .and_then(|number| number.parse().ok())
            },
            |number| u32::from_str_radix(number, 16).ok(),
        );
        match name {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "nbsp" => out.push(' '),
            _ => out.extend(number.and_then(char::from_u32)),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

/// Puts pieces that stand beside each other together in lines.
fn lines(pieces: Vec<Piece>) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut own: Vec<Piece> = Vec::new();
    for piece in pieces {
        let is_beside = own.last().is_some_and(|last| {
            let size = last.size.max(piece.size);
            let shared =
                last.frame.bottom().min(piece.frame.bottom()) - last.frame.y.max(piece.frame.y);
            let gap = piece.frame.x - last.frame.right();
            shared > last.frame.height.min(piece.frame.height) * 0.35
                && gap > -size * 0.3
                && gap < size * 1.3
        });
        if !is_beside {
            lines.extend(line(std::mem::take(&mut own)));
        }
        own.push(piece);
    }
    lines.extend(line(own));
    lines
}

/// The size most of a line is set in.
fn size(pieces: &[Piece]) -> f64 {
    let letters: Vec<char> = pieces
        .iter()
        .flat_map(|piece| &piece.runs)
        .flat_map(|run| run.text.chars())
        .filter(|letter| letter.is_alphabetic())
        .collect();
    let largest = pieces.iter().map(|piece| piece.size).fold(0.0, f64::max);
    // Small capitals are capitals in two sizes, and the larger is the size the
    // line is set in.
    if letters.len() > 2 && letters.iter().all(|letter| letter.is_uppercase()) {
        return largest;
    }
    let count = |piece: &Piece| {
        piece
            .runs
            .iter()
            .map(|run| run.text.chars().count())
            .sum::<usize>()
    };
    let sizes = pieces.iter().map(|piece| {
        let same = pieces
            .iter()
            .filter(|other| (other.size - piece.size).abs() < 0.1);
        (same.map(count).sum::<usize>(), piece.size)
    });
    sizes
        .max_by(|one, other| one.0.cmp(&other.0).then(one.1.total_cmp(&other.1)))
        .map_or(largest, |(_, size)| size)
}

fn line(pieces: Vec<Piece>) -> Option<Line> {
    let size = size(&pieces);
    let is_main = |piece: &&Piece| (piece.size - size).abs() < 0.6;
    let base = pieces.iter().find(is_main)?.base;
    let letters = pieces.iter().flat_map(|piece| &piece.runs);
    let mut letters = letters
        .flat_map(|run| run.text.chars())
        .filter(|letter| letter.is_alphabetic());
    let is_capitals = letters.all(char::is_uppercase);
    let mut whole: Option<Rect> = None;
    let mut runs: Vec<Run> = Vec::new();
    for piece in pieces {
        let up = base - piece.base;
        let is_small = piece.size < size * 0.9 && !is_capitals;
        let raised = if is_small {
            i8::from(up > size * 0.12) - i8::from(up < -size * 0.05)
        } else {
            0
        };
        let gap = whole.map_or(0.0, |whole| piece.frame.x - whole.right());
        if let Some(last) = runs.last_mut() {
            let is_blank = |letter: char| letter.is_whitespace();
            let next = &piece.runs[0].text;
            let is_apart = !last.text.ends_with(|end| is_blank(end) || end == '(')
                && !next.starts_with(|start| is_blank(start) || ".,;:)".contains(start));
            // Where the font changes there is no space, only the room for one.
            if gap > size * 0.1 && is_apart {
                last.text.push(' ');
            }
        }
        whole = Some(whole.map_or(piece.frame, |whole| whole.with(&piece.frame)));
        for run in piece.runs {
            let run = Run { raised, ..run };
            let is_same = |last: &Run| {
                Run {
                    text: String::new(),
                    ..last.clone()
                } == Run {
                    text: String::new(),
                    ..run.clone()
                }
            };
            match runs.last_mut().filter(|last| is_same(last)) {
                Some(last) => last.text.push_str(&run.text),
                None => runs.push(run),
            }
        }
    }
    let whole = whole?;
    let is_blank = runs.iter().all(|run| run.text.trim().is_empty());
    // One font of symbols can claim a line several lines tall. A line is as
    // tall as its letters.
    let frame = Rect::new(whole.x, base - size * 0.73, whole.width, size * 0.95);
    (!is_blank).then(|| Line {
        runs,
        size,
        frame,
        ..Line::default()
    })
}

// MARK: Drawings

/// Finds what is drawn on a page besides its words.
pub fn look(file: &Path, page: usize, sheet: &mut Sheet) {
    let Some(painted) = paint(file, page, PAINTED, None) else {
        return;
    };
    let words = sheet.lines.iter().map(|line| line.frame);
    for area in drawings(&painted, words) {
        // A rule is as good as flat, one way or the other.
        if area.width <= 1.5 || area.height <= 1.5 {
            sheet.strokes.push(area);
        } else {
            sheet.pictures.push(area);
        }
    }
    if is_blind(sheet) {
        sheet.lines.clear();
        sheet.pictures = printed(&painted).into_iter().collect();
        sheet.is_scanned = true;
    }
}

/// Too few words for a page, or words that are not words: a font with no table
/// of its letters gives marks from nowhere in place of them.
fn is_blind(sheet: &Sheet) -> bool {
    let (mut marks, mut odd) = (0, 0);
    let letters = sheet.lines.iter().flat_map(|line| &line.runs);
    for letter in letters.flat_map(|run| run.text.chars()) {
        if letter.is_whitespace() {
            continue;
        }
        marks += 1;
        let is_odd = matches!(letter, '\u{e000}'..='\u{f8ff}' | '\u{fffd}') || letter.is_control();
        odd += usize::from(is_odd);
    }
    if marks < 16 {
        return !sheet.pictures.is_empty() || !sheet.strokes.is_empty();
    }
    odd * 5 > marks
}

/// The part of a scanned page with anything printed on it, with a little room.
/// The edge of the paper and the shadow beside it are paler than print.
#[allow(clippy::cast_precision_loss)]
fn printed(painted: &Greys) -> Option<Rect> {
    let paper = paper(painted);
    let is_print = |x: usize, y: usize| painted.bytes[y * painted.width + x].abs_diff(paper) > 90;
    let (width, height) = (painted.width, painted.height);
    let rows = (0..height).filter(|y| (0..width).filter(|x| is_print(*x, *y)).nth(3).is_some());
    let columns = (0..width).filter(|x| (0..height).filter(|y| is_print(*x, *y)).nth(3).is_some());
    let ends = |mut places: Box<dyn Iterator<Item = usize> + '_>| {
        let first = places.next()?;
        Some((first, places.last()?))
    };
    let (top, bottom) = ends(Box::new(rows))?;
    let (left, right) = ends(Box::new(columns))?;
    let place = |dots: usize| dots as f64 / PAINTED;
    let area = Rect::new(
        place(left) - 6.0,
        place(top) - 6.0,
        place(right - left) + 12.0,
        place(bottom - top) + 12.0,
    );
    area.shared(&Rect::new(0.0, 0.0, place(width), place(height)))
}

/// The boxes round everything on a painted page that touches, once its words
/// are off it.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn drawings(painted: &Greys, words: impl Iterator<Item = Rect>) -> Vec<Rect> {
    const CELL: usize = 2;
    let paper = paper(painted);
    let (across, down) = (painted.width.div_ceil(CELL), painted.height.div_ceil(CELL));
    let mut is_word = vec![false; painted.bytes.len()];
    for word in words {
        let at = |place: f64, most: usize| ((place * PAINTED).max(0.0) as usize).min(most);
        let (left, right) = (word.x - 1.0, word.right() + 1.0);
        let (top, bottom) = (word.y - 1.5, word.bottom() + 1.5);
        for y in at(top, painted.height)..at(bottom, painted.height) {
            let row = y * painted.width;
            is_word[row + at(left, painted.width)..row + at(right, painted.width)].fill(true);
        }
    }
    let is_inked = |x: usize, y: usize| {
        let at = y * painted.width + x;
        !is_word[at] && painted.bytes[at].abs_diff(paper) > 10
    };
    // Each cell has the box round the ink in it, in dots.
    let mut cells: Vec<Option<[usize; 4]>> = vec![None; across * down];
    for y in 0..painted.height {
        for x in (0..painted.width).filter(|x| is_inked(*x, y)) {
            let cell = &mut cells[y / CELL * across + x / CELL];
            let [left, top, right, bottom] = cell.unwrap_or([x, y, x, y]);
            *cell = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
        }
    }
    let mut boxes = Vec::new();
    let mut ahead = Vec::new();
    for start in 0..cells.len() {
        let Some(mut whole) = cells[start].take() else {
            continue;
        };
        ahead.push(start);
        while let Some(cell) = ahead.pop() {
            let (x, y) = (cell % across, cell / across);
            for near_y in y.saturating_sub(1)..(y + 2).min(down) {
                for near_x in x.saturating_sub(1)..(x + 2).min(across) {
                    let near = near_y * across + near_x;
                    if let Some([left, top, right, bottom]) = cells[near].take() {
                        whole = [
                            whole[0].min(left),
                            whole[1].min(top),
                            whole[2].max(right),
                            whole[3].max(bottom),
                        ];
                        ahead.push(near);
                    }
                }
            }
        }
        let [left, top, right, bottom] = whole.map(|side| side as f64 / PAINTED);
        let dot = 1.0 / PAINTED;
        boxes.push(Rect::new(left, top, right - left + dot, bottom - top + dot));
    }
    boxes
}

/// The grey there is most of, which is what a page is printed on.
fn paper(painted: &Greys) -> u8 {
    let mut counts = [0_usize; 256];
    for grey in painted.bytes.iter().step_by(13) {
        counts[usize::from(*grey)] += 1;
    }
    let most = (0..=255_u8).max_by_key(|grey| counts[usize::from(*grey)]);
    most.unwrap_or(255)
}
