//! Letters that no face of the interface or of a book has: Korean, Thai, the
//! scripts of India, Arabic, Hebrew, emoji and more.
//!
//! The faces of the interface are drawn one character after the other, which
//! is right for Latin, Greek and Cyrillic. Here it is not. The letters of an
//! Arabic word join, a vowel of Devanagari goes to the other side of its
//! consonant, marks of Thai stand on top of each other, and a family is four
//! emoji that are drawn as one. So the text is cut into parts that one face
//! draws, and each part is shaped by the rules in that face.
//!
//! Text from right to left is put in the order it is seen in, within the piece
//! of a line that is measured or drawn in one go.
//!
//! A face is unpacked when a letter first needs it, and a program carries the
//! files only if it calls [`crate::enable_every_script`].

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use fontdue::{Font, FontSettings};
use kobo_faces::packed;
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

/// One file, and the letters it is asked for.
struct File {
    ranges: &'static [(u32, u32)],
    bytes: &'static [u8],
    /// Its letters depend on their neighbours, so that a word is shaped as a
    /// whole. The others are shaped sign by sign, and a page that is made of a
    /// few hundred signs finds nearly all of them shaped already.
    joins: bool,
    /// How large its letters are drawn next to those of the text.
    scale: f32,
}

const fn signs(ranges: &'static [(u32, u32)], bytes: &'static [u8]) -> File {
    File {
        ranges,
        bytes,
        joins: false,
        scale: 1.0,
    }
}

const fn words(ranges: &'static [(u32, u32)], bytes: &'static [u8]) -> File {
    File {
        ranges,
        bytes,
        joins: true,
        scale: 1.0,
    }
}

/// The emoji are 2600 units wide where an em has 2048. Drawn at this size,
/// each is as wide as the letters around it are high.
const EMOJI_SCALE: f32 = 2048.0 / 2600.0;

/// All files. Where two have a letter, the first draws it. The common signs of
/// Chinese and Japanese are not here: [`crate::han_glyph`] has them.
static FILES: [File; 24] = [
    signs(
        &[(0x590, 0x5ff), (0xfb1d, 0xfb4f)],
        kobo_faces::KOBO_PAGE_HEBREW,
    ),
    words(
        &[
            (0x600, 0x6ff),
            (0x750, 0x77f),
            (0x8a0, 0x8ff),
            (0xfb50, 0xfdff),
            (0xfe70, 0xfefe),
        ],
        kobo_faces::KOBO_PAGE_ARABIC,
    ),
    words(&[(0x700, 0x74f), (0x860, 0x86f)], packed::SYRIAC),
    words(
        &[(0x900, 0x97f), (0xa8e0, 0xa8ff)],
        kobo_faces::NOTO_SANS_DEVANAGARI,
    ),
    words(&[(0x980, 0x9ff)], kobo_faces::NOTO_SANS_BENGALI_REGULAR),
    words(&[(0xa00, 0xa7f)], kobo_faces::NOTO_SANS_GURMUKHI_REGULAR),
    words(&[(0xa80, 0xaff)], kobo_faces::NOTO_SANS_GUJARATI_REGULAR),
    words(&[(0xb00, 0xb7f)], packed::ODIA),
    words(&[(0xb80, 0xbff)], kobo_faces::NOTO_SANS_TAMIL_REGULAR),
    words(&[(0xc00, 0xc7f)], kobo_faces::NOTO_SANS_TELUGU_REGULAR),
    words(&[(0xc80, 0xcff)], kobo_faces::NOTO_SANS_KANNADA_REGULAR),
    words(&[(0xd00, 0xd7f)], kobo_faces::NOTO_SANS_MALAYALAM_REGULAR),
    words(&[(0xd80, 0xdff), (0x111e0, 0x111ff)], packed::SINHALA),
    signs(&[(0xe00, 0xe7f)], packed::THAI),
    signs(&[(0xf00, 0xfff)], packed::TIBETAN),
    words(
        &[(0x1000, 0x109f), (0xa9e0, 0xa9ff), (0xaa60, 0xaa7f)],
        packed::MYANMAR,
    ),
    signs(
        &[(0x1200, 0x139f), (0x2d80, 0x2ddf), (0xab00, 0xab2f)],
        packed::ETHIOPIC,
    ),
    words(&[(0x1780, 0x17ff), (0x19e0, 0x19ff)], packed::KHMER),
    signs(
        &[
            (0x1100, 0x11ff),
            (0x2460, 0x24ff),
            (0x3130, 0x318f),
            (0x3200, 0x327f),
            (0xac00, 0xd7a3),
        ],
        packed::HANGUL,
    ),
    signs(
        &[
            (0x3100, 0x312f),
            (0x31a0, 0x31bf),
            (0x3200, 0x33ff),
            (0x4e00, 0x9fff),
            (0xfe10, 0xfe4f),
        ],
        packed::HANZI,
    ),
    // Letters of Europe that few languages have, and marks that go on any.
    signs(
        &[
            (0x20, 0x7e),
            (0xa0, 0x52f),
            (0x1ab0, 0x1aff),
            (0x1c80, 0x1c8f),
            (0x1d00, 0x218f),
            (0x25cc, 0x25cc),
            (0x2c60, 0x2c7f),
            (0x2de0, 0x2e5f),
            (0xa640, 0xa69f),
            (0xa700, 0xa7ff),
            (0xab30, 0xab6f),
            (0xfb00, 0xfb06),
            (0xfe20, 0xfe2f),
        ],
        packed::TEXT,
    ),
    signs(
        &[
            (0x1d400, 0x1d7ff),
            (0x2070, 0x23ff),
            (0x25a0, 0x25ff),
            (0x27c0, 0x2bff),
        ],
        packed::MATHS,
    ),
    File {
        ranges: &[(0x23, 0x39), (0x203c, 0x3299), (0x1f000, 0x1faff)],
        bytes: packed::EMOJI,
        joins: false,
        scale: EMOJI_SCALE,
    },
    signs(
        &[(0x2190, 0x2bff), (0x4dc0, 0x4dff), (0x1f000, 0x1faff)],
        packed::SIGNS,
    ),
];
const EMOJI: usize = 22;

/// So many shaped texts and so many drawn letters of one face are kept. A page
/// of Korean has about three hundred different syllables.
const KEPT: usize = 512;

/// One letter of a shaped text, measured in ems.
#[derive(Clone, Copy)]
struct Shape {
    glyph: u16,
    advance: f32,
    right: f32,
    up: f32,
}

/// One drawn letter.
struct Ink {
    left: i32,
    top: i32,
    width: usize,
    coverage: Vec<u8>,
}

/// A file that has been needed.
struct Face {
    font: Font,
    shaper: rustybuzz::Face<'static>,
    shaped: Mutex<HashMap<Box<str>, Arc<[Shape]>>>,
    drawn: Mutex<HashMap<(u16, u32), Arc<Ink>>>,
}

impl Face {
    fn open(bytes: &'static [u8]) -> Option<Self> {
        let bytes = if bytes.starts_with(b"wOF2") {
            packed::open(bytes)?
        } else {
            bytes
        };
        Some(Self {
            font: Font::from_static_lazy(bytes, FontSettings::default()).ok()?,
            shaper: rustybuzz::Face::from_slice(bytes, 0)?,
            shaped: Mutex::default(),
            drawn: Mutex::default(),
        })
    }

    fn has(&self, character: char) -> bool {
        self.font.lookup_glyph_index(character) != 0
    }

    fn shape(&self, text: &str, rtl: bool) -> Arc<[Shape]> {
        let mut shaped = self.shaped.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = shaped.get(text) {
            return Arc::clone(found);
        }
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(if rtl {
            rustybuzz::Direction::RightToLeft
        } else {
            rustybuzz::Direction::LeftToRight
        });
        let done = rustybuzz::shape(&self.shaper, &[], buffer);
        #[allow(clippy::cast_precision_loss)] // Units of a font are small numbers.
        let em = self.shaper.units_per_em() as f32;
        #[allow(clippy::cast_precision_loss)]
        let ems = |units: i32| units as f32 / em;
        let letters: Arc<[Shape]> = done
            .glyph_infos()
            .iter()
            .zip(done.glyph_positions())
            .map(|(info, at)| Shape {
                glyph: u16::try_from(info.glyph_id).unwrap_or(0),
                advance: ems(at.x_advance),
                right: ems(at.x_offset),
                up: ems(at.y_offset),
            })
            .collect();
        if shaped.len() >= KEPT {
            shaped.clear();
        }
        shaped.insert(text.into(), Arc::clone(&letters));
        letters
    }

    fn ink(&self, glyph: u16, pixels: f32) -> Arc<Ink> {
        let mut drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (glyph, pixels.to_bits());
        if let Some(found) = drawn.get(&key) {
            return Arc::clone(found);
        }
        let (metrics, coverage) = self.font.rasterize_indexed(glyph, pixels);
        let ink = Arc::new(Ink {
            left: metrics.xmin,
            top: -(metrics.ymin + i32::try_from(metrics.height).unwrap_or(0)),
            width: metrics.width,
            coverage,
        });
        if drawn.len() >= KEPT {
            drawn.clear();
        }
        drawn.insert(key, Arc::clone(&ink));
        ink
    }
}

/// The face with this number, unpacked if it was not yet.
fn face(n: usize) -> Option<&'static Face> {
    static FACES: [OnceLock<Option<Face>>; FILES.len()] = [const { OnceLock::new() }; FILES.len()];
    FACES[n].get_or_init(|| Face::open(FILES[n].bytes)).as_ref()
}

fn asked_for(n: usize, character: char) -> bool {
    let code = u32::from(character);
    FILES[n]
        .ranges
        .iter()
        .any(|&(first, last)| (first..=last).contains(&code))
}

/// The number of the first face that draws a letter.
pub fn find(character: char) -> Option<usize> {
    (0..FILES.len()).find(|&n| asked_for(n, character) && face(n).is_some_and(|f| f.has(character)))
}

/// Whether a letter belongs to a script that only comes out right when it is
/// shaped. These are drawn here even where another face has the letter: the
/// grid face has those of Arabic, each by itself and in a box of its own, and
/// a row of them is no word.
pub const fn shapes_first(character: char) -> bool {
    matches!(character, '\u{590}'..='\u{109f}' | '\u{1780}'..='\u{17ff}'
        | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}')
}

/// What leaves no mark of its own and only says how its neighbours are drawn.
fn is_silent(character: char) -> bool {
    crate::is_invisible(character)
        || matches!(character, '\u{e0020}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}')
}

/// Which face draws one sign, a letter with everything that belongs to it.
/// `None` leaves it to the face of the text.
fn face_of(sign: &str, own: &dyn Fn(char) -> bool) -> Option<usize> {
    let first = sign.chars().next()?;
    let is_own = |c: char| own(c) && !shapes_first(c);
    if sign.chars().all(|c| is_silent(c) || is_own(c)) {
        return None;
    }
    let draws_all =
        |n: usize| face(n).is_some_and(|f| sign.chars().all(|c| is_silent(c) || f.has(c)));
    if sign.contains('\u{fe0f}') && draws_all(EMOJI) {
        return Some(EMOJI);
    }
    (0..FILES.len())
        .find(|&n| asked_for(n, first) && draws_all(n))
        // The letter without a mark that its face lacks can still be read; a
        // box in place of both cannot.
        .or_else(|| find(first).filter(|_| !is_own(first)))
}

/// A part of a line that one face draws, in the order it is seen in.
pub struct Part<'a> {
    pub text: Cow<'a, str>,
    /// `None` is the face of the text itself.
    pub face: Option<usize>,
    rtl: bool,
}

/// Whether a letter is written from right to left.
fn is_rtl(character: char) -> bool {
    character >= '\u{590}' && matches!(bidi_class(character), BidiClass::R | BidiClass::AL)
}

/// Cuts a line into its parts from left to right. `own` says whether the face
/// of the text draws a letter, by itself or with what stands in for it.
pub fn parts<'a>(text: &'a str, own: &dyn Fn(char) -> bool) -> Vec<Part<'a>> {
    let mut cuts: Vec<(Range<usize>, Option<usize>)> = Vec::new();
    for (at, sign) in text.grapheme_indices(true) {
        let (face, end) = (face_of(sign, own), at + sign.len());
        match cuts.last_mut() {
            Some((range, last)) if *last == face => range.end = end,
            _ => cuts.push((at..end, face)),
        }
    }
    let mut out = Vec::with_capacity(cuts.len());
    if !text.starts_with(kobo_ui::FROM_RIGHT) && !text.chars().any(is_rtl) {
        out.extend(cuts.into_iter().map(|(range, face)| Part {
            text: Cow::Borrowed(&text[range]),
            face,
            rtl: false,
        }));
        return out;
    }
    let is_marked = text.starts_with(kobo_ui::FROM_RIGHT);
    let base = if is_marked || kobo_ui::reads_from_right(text) {
        Level::rtl()
    } else {
        Level::ltr()
    };
    let info = BidiInfo::new(text, Some(base));
    for paragraph in &info.paragraphs {
        let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            let within = cuts.iter().filter_map(|(range, face)| {
                let (start, end) = (range.start.max(run.start), range.end.min(run.end));
                (start < end).then_some((start..end, *face))
            });
            let part = |(range, face): (Range<usize>, Option<usize>)| Part {
                text: match face {
                    None if rtl => Cow::Owned(turned(&text[range])),
                    _ => Cow::Borrowed(&text[range]),
                },
                face,
                rtl,
            };
            if rtl {
                let mut all: Vec<_> = within.map(part).collect();
                all.reverse();
                out.append(&mut all);
            } else {
                out.extend(within.map(part));
            }
        }
    }
    out
}

/// Spaces and signs between words of a script from right to left, as the face
/// of the text draws them: the last first, and brackets the other way round.
fn turned(text: &str) -> String {
    let turn = |sign: &str| -> String {
        sign.chars()
            .map(|c| match c {
                '(' => ')',
                ')' => '(',
                '[' => ']',
                ']' => '[',
                '{' => '}',
                '}' => '{',
                '<' => '>',
                '>' => '<',
                '\u{ab}' => '\u{bb}',
                '\u{bb}' => '\u{ab}',
                c => c,
            })
            .collect()
    };
    text.graphemes(true).rev().map(turn).collect()
}

const fn is_skin(character: char) -> bool {
    matches!(character, '\u{1f3fb}'..='\u{1f3ff}')
}

/// Goes through a part in the texts that are shaped in one go.
fn each_shape(part: &Part, n: usize, mut each: impl FnMut(&Face, &Shape)) {
    let Some(face) = face(n) else { return };
    if FILES[n].joins {
        for shape in face.shape(&part.text, part.rtl).iter() {
            each(face, shape);
        }
        return;
    }
    let mut one = |sign: &str| {
        // The color of a skin cannot be told in black and white, and the face
        // has a square for it, which would stand beside the person.
        let bare: Cow<str> = if n == EMOJI && sign.chars().skip(1).any(is_skin) {
            Cow::Owned(sign.chars().filter(|&c| !is_skin(c)).collect())
        } else {
            Cow::Borrowed(sign)
        };
        for shape in face.shape(&bare, part.rtl).iter() {
            each(face, shape);
        }
    };
    if part.rtl {
        part.text.graphemes(true).rev().for_each(&mut one);
    } else {
        part.text.graphemes(true).for_each(&mut one);
    }
}

/// How far a part that belongs to a face of ours moves the pen.
pub fn advance(part: &Part, n: usize, pixels: f32) -> f32 {
    let mut width = 0.0;
    each_shape(part, n, |_, shape| width += shape.advance);
    width * pixels * FILES[n].scale
}

/// The kind of [`draw`].
pub type Draw = fn(&Part, usize, f32, i32, f32, &mut dyn FnMut(i32, i32, &[u8])) -> f32;

/// Draws such a part from `pen` on, a row of coverage at a time, and returns
/// where the pen stands after it.
pub fn draw(
    part: &Part,
    n: usize,
    mut pen: f32,
    baseline: i32,
    pixels: f32,
    row: &mut dyn FnMut(i32, i32, &[u8]),
) -> f32 {
    let pixels = pixels * FILES[n].scale;
    each_shape(part, n, |face, shape| {
        let ink = face.ink(shape.glyph, pixels);
        #[allow(clippy::cast_possible_truncation)] // Places on a panel.
        let (x, y) = (
            (pen + shape.right * pixels).round() as i32,
            baseline - (shape.up * pixels).round() as i32,
        );
        for (down, coverage) in ink.coverage.chunks_exact(ink.width.max(1)).enumerate() {
            row(
                x.saturating_add(ink.left),
                y.saturating_add(ink.top)
                    .saturating_add(i32::try_from(down).unwrap_or(0)),
                coverage,
            );
        }
        pen += shape.advance * pixels;
    });
    pen
}

/// Letters of Thai, Lao, Khmer and Burmese, which are written without spaces
/// between the words.
const fn is_unspaced(character: char) -> bool {
    matches!(character, '\u{e01}'..='\u{e3a}' | '\u{e40}'..='\u{e4e}'
        | '\u{e81}'..='\u{ecf}' | '\u{edc}'..='\u{edf}'
        | '\u{1000}'..='\u{103f}' | '\u{1050}'..='\u{108f}'
        | '\u{1780}'..='\u{17d3}' | '\u{17d7}')
}

/// Where lines may end within text without spaces: between two syllables as
/// far as the letters tell. The general rule has no place at all in such text,
/// so a line ended early and the next was cut wherever it was full, between a
/// vowel and its consonant if need be. Between two words would be better yet,
/// but no rule finds that, only a list of all words.
pub fn unspaced_breaks(text: &str) -> Vec<usize> {
    if !text.chars().any(is_unspaced) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut before = None;
    for (at, sign) in text.grapheme_indices(true) {
        let after = sign.chars().next();
        if let (Some(left), Some(right)) = (before, after) {
            // Vowels of Thai and Lao that stand before their consonant, and
            // the sign that puts the next consonant below this one.
            let leads = matches!(
                left,
                '\u{e40}'..='\u{e44}' | '\u{ec0}'..='\u{ec4}' | '\u{1039}' | '\u{17d2}'
            );
            // Vowels that stand after it, signs that repeat a word, and in
            // Burmese the consonant that ends a syllable, in Thai one that is
            // written and not said.
            let follows = matches!(
                right,
                '\u{e2f}' | '\u{e30}' | '\u{e32}' | '\u{e33}' | '\u{e45}' | '\u{e46}'
                    | '\u{eaf}' | '\u{eb0}' | '\u{eb2}' | '\u{eb3}' | '\u{ebd}' | '\u{ec6}'
                    | '\u{102b}'..='\u{103e}' | '\u{1056}'..='\u{1059}'
                    | '\u{1062}'..='\u{1064}' | '\u{1067}'..='\u{106d}'
                    | '\u{1082}'..='\u{108d}' | '\u{108f}' | '\u{17d7}'
            ) || sign.contains(['\u{103a}', '\u{e4c}']);
            let held = leads || follows;
            if is_unspaced(left) && is_unspaced(right) && !held {
                out.push(at);
            }
        }
        before = sign.chars().next_back();
    }
    out
}

/// About how wide a letter is that this program cannot draw, in ems, or `None`
/// for one that is an empty box everywhere.
///
/// The runtime draws the text of all programs and has every script. One that
/// carries no such faces measured the box in place of the letter, which is
/// half as wide as a syllable of Korean, and its pages were cut for text half
/// as long as what is drawn. These are the averages of real sentences and a
/// little more, so a page rather ends early than loses its last line.
pub fn usual_width(character: char) -> Option<f32> {
    let (_, width) = WIDTHS
        .iter()
        .find(|(ranges, _)| ranges.contains(&u32::from(character)))?;
    Some(*width)
}

static WIDTHS: [(std::ops::RangeInclusive<u32>, f32); 29] = [
    // Points of vowels, which books for children and prayers have.
    (0x590..=0x5cf, 0.0),
    (0x5d0..=0x5ff, 0.55),
    (0x600..=0x6ff, 0.45),
    (0x700..=0x74f, 0.8),
    (0x750..=0x8ff, 0.45),
    (0x900..=0x97f, 0.4),
    (0x980..=0x9ff, 0.55),
    (0xa00..=0xaff, 0.45),
    (0xb00..=0xb7f, 0.47),
    (0xb80..=0xbff, 0.66),
    (0xc00..=0xc7f, 0.43),
    (0xc80..=0xcff, 0.53),
    (0xd00..=0xdff, 0.62),
    (0xe00..=0xe7f, 0.47),
    (0xf00..=0xfff, 0.42),
    (0x1000..=0x109f, 0.53),
    (0x1100..=0x11ff, 0.92),
    (0x1200..=0x139f, 0.7),
    (0x1780..=0x17ff, 0.47),
    (0x2460..=0x24ff, 1.0),
    (0x3000..=0x9fff, 1.0),
    (0xac00..=0xd7a3, 0.92),
    (0xfb1d..=0xfdff, 0.45),
    (0xfe20..=0xfe2f, 0.0),
    (0xfe30..=0xfe4f, 1.0),
    (0xfe70..=0xfefc, 0.45),
    (0xff01..=0xffee, 1.0),
    (0x1f3fb..=0x1f3ff, 0.0),
    (0x1f000..=0x1faff, 1.0),
];
