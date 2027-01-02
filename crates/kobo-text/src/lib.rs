#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

//! Real type for the panel.
//!
//! # Why this is a separate crate
//!
//! `kobo-ui` decides what a heading is; this crate decides what a heading looks
//! like. Keeping the split means the layout engine, the SDK, the protocol and
//! every application stay free of external dependencies, and the rasteriser can
//! be replaced without any of them changing. This is the same containment used
//! for `kobo-net`, and for the same reason: one crate carries the risk.
//!
//! # Why the device's own font
//!
//! The panel is 300 pixels per inch. The built-in fallback in `kobo-ui` is a
//! 5x7 bitmap with no lowercase at all, which is legible on a terminal and
//! insulting on an e-reader. The device already ships 47 TrueType faces,
//! including Atkinson Hyperlegible, which the Braille Institute designed
//! specifically so that similar letterforms cannot be confused. Reading a file
//! that is already on the device is not redistribution, so there is no
//! licensing question to answer, and there is nothing extra to install.
//!
//! If no face is found, `kobo-ui` keeps its fallback rather than failing. Text
//! that is ugly is better than an application that will not start.
//!
//! # Why the monospace face is embedded instead
//!
//! The same argument does not survive contact with the device. Of the 40-odd
//! faces the firmware ships, **not one is monospaced**, checked, not assumed.
//! A character grid cannot be faked from a proportional face: forcing a common
//! advance leaves `i` swimming in space and `m` touching its neighbours, and a
//! terminal is precisely where column alignment carries meaning.
//!
//! So this one face travels with us. `DejaVu Sans Mono` is redistributable, and
//! its licence is shipped beside it in `fonts/`. It also covers the box-drawing
//! block, which is what stops a full-screen program drawing its frame as a
//! column of question marks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[cfg(feature = "diagnostic-font-session")]
pub mod bundled_face_pair;
// Internal font-session capability; compiled when explicitly selected by the app. Compilation does not enable
// preparation or rendering. Snapshot and limit APIs remain diagnostic and define no device or production policy.
#[cfg(feature = "native-font-session")]
pub mod diagnostic_font_session;

pub mod page_font_session;
mod vertical;
mod world;

use fontdue::{Font, FontSettings};
use kobo_ui::{BreakOpportunity, Cut, DisplayMetrics, Face, FontSize, Typesetter};
use unicode_linebreak::{linebreaks, BreakOpportunity as UnicodeBreakOpportunity};
use unicode_segmentation::UnicodeSegmentation;

/// The programs that draw text, and those that measure whole books, ask for
/// the faces of every script. Others need not carry the 4 MB of files. A face
/// is parsed, and unpacked where it is packed, when a letter first needs it.
static HAN_BYTES: OnceLock<&'static [u8]> = OnceLock::new();
static WORLD: OnceLock<World> = OnceLock::new();

static HAN_FACE: OnceLock<Option<Typeface>> = OnceLock::new();

pub const HAN_FONT: &[u8] = kobo_faces::COBALT_HAN_REGULAR;

/// What draws letters that the faces of the text lack, reached through
/// pointers so that a program that never asks for it does not carry it.
struct World {
    parts: for<'a> fn(&'a str, &dyn Fn(char) -> bool) -> Vec<world::Part<'a>>,
    advance: fn(&world::Part, usize, f32) -> f32,
    draw: world::Draw,
    find: fn(char) -> Option<usize>,
}

/// Lets this program draw and measure Korean, Thai, Chinese, the scripts of
/// India, Arabic, Hebrew, emoji and more, with 4 MB of files that become part
/// of it. A program that cuts books into pages needs them as much as the one
/// that draws the pages, or the two disagree on where a page ends.
pub fn enable_every_script() {
    let _ = HAN_BYTES.set(HAN_FONT);
    let _ = WORLD.set(World {
        parts: world::parts,
        advance: world::advance,
        draw: world::draw,
        find: world::find,
    });
}

#[must_use]
pub const fn is_han_or_kana(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}' | '\u{ff01}'..='\u{ffee}')
}

fn han_glyph(character: char, metrics: DisplayMetrics) -> Option<&'static Typeface> {
    if !is_han_or_kana(character) {
        return None;
    }
    let bytes = *HAN_BYTES.get()?;
    HAN_FACE
        .get_or_init(|| {
            Some(Typeface {
                font: Font::from_static_lazy(bytes, FontSettings::default()).ok()?,
                metrics,
                source: PathBuf::from("CobaltHan-Regular.ttf"),
                cache: Mutex::new(HashMap::new()),
                advances: Mutex::new(Advances::default()),
                is_of_a_book: false,
            })
        })
        .as_ref()
        .filter(|face| face.has(character))
}

/// The monospace face, compiled in because the device has none.
///
/// See `fonts/LICENSE-DejaVu.txt`, which travels with it.
pub const MONO_FONT: &[u8] = kobo_faces::DEJA_VU_SANS_MONO;
/// The true bold mono cut, shared by Page font admission and construction.
pub const MONO_BOLD_FONT: &[u8] = kobo_faces::DEJA_VU_SANS_MONO_BOLD;

/// Share only the exact embedded mono regular face. A weak slot never keeps the
/// geometry alive after its last owner is dropped. Other font bytes stay private.
fn shared_font(bytes: &[u8]) -> Result<Arc<Font>, &'static str> {
    static MONO: OnceLock<Mutex<Weak<Font>>> = OnceLock::new();
    #[cfg(debug_assertions)]
    if std::env::var("KOBO_SIM_UNSHARED_MONO").as_deref() == Ok("1") {
        return Font::from_bytes(bytes, FontSettings::default()).map(Arc::new);
    }
    if bytes == MONO_FONT {
        let mut slot = MONO
            .get_or_init(|| Mutex::new(Weak::new()))
            .lock()
            .map_err(|_| "mono shared face lock poisoned")?;
        if let Some(font) = slot.upgrade() {
            return Ok(font);
        }
        let font = Arc::new(Font::from_static_lazy(MONO_FONT, FontSettings::default())?);
        *slot = Arc::downgrade(&font);
        Ok(font)
    } else {
        Font::from_bytes_lazy(bytes, FontSettings::default()).map(Arc::new)
    }
}

/// Faces to look for on the device, best first.
///
/// Atkinson Hyperlegible leads because it was drawn for legibility rather than
/// for style. The rest are ordinary, well-hinted text faces, so a firmware that
/// drops one still produces a readable interface.
pub const DEVICE_FONT_CANDIDATES: &[&str] = &[
    // Both names verified present on firmware 4.45.23697 rather than guessed.
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/AtkinsonHyperlegible-Regular.ttf",
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/Ubuntu-Regular.ttf",
];

/// The proportional face, compiled in so that every machine agrees.
///
/// This is the same face the device carries, taken from upstream rather than
/// from the device, under the SIL Open Font License; see
/// `fonts/LICENSE-AtkinsonHyperlegible.txt`, which travels with it.
///
/// It exists because the simulator used to fall back to whatever the developer
/// happened to have installed (Verdana on a Mac, `DejaVu` on a Linux box) so two
/// people previewing the same screen saw different line breaks, and neither
/// saw the device's. A compiled-in face makes the preview identical everywhere
/// and close to the panel. The device's own copy still wins when it is
/// present, because that one is exact by definition.
pub const TEXT_FONT: &[u8] = kobo_faces::ATKINSON_HYPERLEGIBLE_REGULAR;

/// The bold cut of the same face, for the two sizes that head a screen.
///
/// Hierarchy was carried by size alone while there was only one weight, so a
/// heading could only be told from a label by being large, and a scale that
/// can only shout compensates by shouting: at 6.8 mm a settings header was
/// bigger than the book titles the reader's own software sets. Weight says the
/// same thing without taking the room, which is what let the top of the scale
/// come down.
///
/// Compiled in rather than looked for. The device carries the regular cut and
/// not this one, so a search would find nothing and quietly leave every screen
/// with the flat hierarchy this exists to fix.
///
/// Same family, same licence, same file as the regular travels under; see
/// `fonts/LICENSE-AtkinsonHyperlegible.txt`.
pub const DISPLAY_FONT: &[u8] = kobo_faces::ATKINSON_HYPERLEGIBLE_BOLD;

/// The serif for titles, headings and books where the reader carries none.
///
/// Stock Kobo sets its section headings and book titles in a serif and its
/// chrome in a sans, and that contrast is most of why its screens read as
/// composed. Ours had a serif only where the firmware carried Bitter or
/// Vollkorn; everywhere else, the simulator included, every heading and every
/// poem fell back to Atkinson, so what was previewed was a flatter page than
/// what shipped.
///
/// The reader's own serif still comes first. Applications measure text in
/// their own process with these same faces, so the face a runtime draws with
/// has to be the face an installed application measured with: a runtime that
/// preferred this over the panel's Bitter would draw every heading of every
/// application built before it in a face it was not measured in, and refuse
/// the screens that no longer fit.
///
/// Literata was drawn for Google Play Books to be read on screens for hours,
/// e-ink included. Subset to Latin to keep it small; the recipe is in
/// `licenses/SOURCE-Literata.md` and the licence in `fonts/LICENSE-Literata.txt`.
pub const SERIF_FONT: &[u8] = kobo_faces::LITERATA_REGULAR;

/// The semibold cut of the same serif, for the size that heads a screen.
pub const SERIF_HEADING_FONT: &[u8] = kobo_faces::LITERATA_SEMI_BOLD;

/// The italic cut of the same serif, for emphasis in prose.
///
/// Emphasis used to be the upright letters leant over as they were drawn,
/// which is how a typewriter would do it: the shapes stay upright and only
/// slide. A real italic is drawn differently, narrower and with its own
/// letterforms, and a poem's title or a book's stressed word reads as set
/// rather than as faked. Only paired with the bundled regular: set beside a
/// different serif it would be a third face on the page.
pub const SERIF_ITALIC_FONT: &[u8] = kobo_faces::LITERATA_ITALIC;

/// Bold is looked for on the device first, so a firmware that carries the cut
/// is used rather than the compiled-in copy, exactly as the regular is.
pub const DEVICE_DISPLAY_FONT_CANDIDATES: &[&str] =
    &["/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/AtkinsonHyperlegible-Bold.ttf"];

/// Device-owned serif cuts used only for Folio display typography. The regular
/// and bold searches are separate: a firmware missing either cut falls back
/// to the corresponding bundled Atkinson cut rather than synthesising weight
/// or silently measuring in one face and drawing in another.
pub const DISPLAY_SERIF_REGULAR_CANDIDATES: &[&str] = &[
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/Bitter-Regular.ttf",
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/Vollkorn-Regular.ttf",
];
pub const DISPLAY_SERIF_BOLD_CANDIDATES: &[&str] = &[
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/Bitter-Bold.ttf",
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/Vollkorn-Bold.ttf",
];

/// Faces to look for for prose, best first.
///
/// A different job from the interface, so a different list. The interface face
/// is chosen so a label glanced at once cannot be misread; a book is read in
/// sequence for an hour and wants type the eye stops noticing. Every one of
/// these is a serif drawn for continuous reading, and all of them are already
/// on the device.
///
/// `KoboNickel` leads because it is the face the reader's own software sets
/// books in, so a book here looks like a book there. Bitter follows: a slab
/// serif drawn specifically for screens, whose sturdy stems survive a panel
/// that resolves few tones. Vollkorn is a classic book face and the last serif
/// resort. Nothing is guessed, every path was listed off the device.
///
/// If none is present the interface face is used, which is legible and merely
/// not bookish.
pub const READING_FONT_CANDIDATES: &[&str] = &[
    // Bitter first because it was drawn for screens at reading sizes, and it is
    // on the device already.
    //
    // KoboNickel.ttf is deliberately absent. It is the obvious choice by name --
    // it is the face the stock reader sets books in -- but on firmware
    // 4.45.23697 the file begins `51 54 44 00`, "QTD\0", followed by a zlib
    // header. It is a Qt Embedded font blob, not a TrueType file, whatever the
    // extension says, and no outline parser can read it. Checking that a font
    // exists is not the same as checking that it is a font; this list is now
    // the record of which is which.
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/Bitter-Regular.ttf",
    "/usr/local/Trolltech/QtEmbedded-4.6.2-arm/lib/fonts/Vollkorn-Regular.ttf",
];

/// The environment variable that overrides the prose face alone.
pub const READING_FONT_OVERRIDE: &str = "KOBO_READING_FONT";

/// The environment variable that overrides every search.
pub const FONT_OVERRIDE: &str = "KOBO_FONT";

/// What went wrong while loading a face.
#[derive(Debug)]
pub enum Error {
    /// No candidate path existed. Only reachable if the compiled-in face is
    /// removed, which is why nothing constructs it any more.
    NoFontFound,
    /// The file could not be read.
    Unreadable(PathBuf, std::io::Error),
    /// The file was not a font this rasteriser understands.
    Malformed(PathBuf, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoFontFound => write!(formatter, "no usable font was found on this device"),
            Self::Unreadable(path, error) => {
                write!(formatter, "could not read {}: {error}", path.display())
            }
            Self::Malformed(path, reason) => {
                write!(
                    formatter,
                    "{} is not a usable font: {reason}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for Error {}

/// One rasterised glyph, kept so a repeated character is never rasterised twice.
struct Raster {
    width: usize,
    height: usize,
    left: i32,
    top: i32,
    advance: f32,
    coverage: Vec<u8>,
}

/// A loaded face, sized for one panel.
pub struct Typeface {
    font: Font,
    metrics: DisplayMetrics,
    source: PathBuf,
    cache: Mutex<HashMap<(char, u32), Raster>>,
    advances: Mutex<Advances>,
    /// It came with a book, so nothing is known of what it has.
    is_of_a_book: bool,
}

/// What measuring needs to know of a character, at a scale of one.
#[derive(Clone, Copy)]
struct Advance {
    /// The glyph's index in the face, zero when the face has none.
    glyph: u16,
    /// The advance in the face's own units.
    units: f32,
}

/// Advances already asked for, so a line is measured without looking a
/// character up in the face several times over.
struct Advances {
    ascii: [Option<Advance>; 128],
    others: HashMap<char, Advance>,
}

impl Default for Advances {
    fn default() -> Self {
        Self {
            ascii: [None; 128],
            others: HashMap::new(),
        }
    }
}

impl Typeface {
    /// Loads the device's own face if it has one, and the compiled-in copy of
    /// the same face otherwise.
    ///
    /// There is no host-specific fallback any more. A preview that used
    /// whatever font the developer happened to have installed produced
    /// different line breaks on different machines and matched neither the
    /// panel nor a colleague.
    ///
    /// # Errors
    ///
    /// Returns an error only if `KOBO_FONT` names something unusable, or a
    /// device path exists but cannot be read or parsed.
    pub fn discover(metrics: DisplayMetrics) -> Result<Self, Error> {
        if let Some(override_path) = std::env::var_os(FONT_OVERRIDE) {
            return Self::load(PathBuf::from(override_path), metrics);
        }
        for candidate in DEVICE_FONT_CANDIDATES {
            let path = Path::new(candidate);
            if path.exists() {
                // A candidate that exists but will not parse is skipped rather
                // than raised. Some of what the device keeps in its font
                // directory, under a .ttf name, is not an outline font at all,
                // and one of those must not cost the interface every glyph it
                // has.
                if let Ok(face) = Self::load(path, metrics) {
                    return Ok(face);
                }
            }
        }
        Self::from_static(TEXT_FONT, "AtkinsonHyperlegible-Regular.ttf", metrics)
    }

    /// Loads the bold cut of the interface face.
    ///
    /// Deliberately does not honour [`FONT_OVERRIDE`]. That variable names one
    /// file, and pointing both weights at it would set a heading in the same
    /// weight as the label beneath it, which is the thing this cut exists to
    /// stop.
    ///
    /// # Errors
    ///
    /// Returns an error only when the compiled-in cut cannot be parsed, which
    /// is only reachable if it is removed.
    pub fn discover_display(metrics: DisplayMetrics) -> Result<Self, Error> {
        for candidate in DEVICE_DISPLAY_FONT_CANDIDATES {
            let path = Path::new(candidate);
            if path.exists() {
                if let Ok(face) = Self::load(path, metrics) {
                    return Ok(face);
                }
            }
        }
        Self::from_static(DISPLAY_FONT, "AtkinsonHyperlegible-Bold.ttf", metrics)
    }

    /// Loads a device serif cut for interface display type, if that precise
    /// cut is present and usable. No device font is ever bundled or copied.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoFontFound`] when none of the requested device cuts
    /// exists or can be parsed.
    pub fn discover_display_serif(
        metrics: DisplayMetrics,
        candidates: &[&str],
    ) -> Result<Self, Error> {
        for candidate in candidates {
            let path = Path::new(candidate);
            if path.exists() {
                if let Ok(face) = Self::load(path, metrics) {
                    return Ok(face);
                }
            }
        }
        Err(Error::NoFontFound)
    }

    /// Loads the device's own face for prose, falling back to the interface
    /// face when it carries no serif.
    ///
    /// # Errors
    ///
    /// Returns an error only if `KOBO_READING_FONT` names something unusable,
    /// or a device path exists but cannot be read or parsed.
    pub fn discover_reading(metrics: DisplayMetrics) -> Result<Self, Error> {
        if let Some(override_path) = std::env::var_os(READING_FONT_OVERRIDE) {
            return Self::load(PathBuf::from(override_path), metrics);
        }
        for candidate in READING_FONT_CANDIDATES {
            let path = Path::new(candidate);
            if path.exists() {
                if let Ok(face) = Self::load(path, metrics) {
                    return Ok(face);
                }
            }
        }
        // Not an error. A machine with no serif of its own reads in the
        // bundled one, and if even that will not load, in the interface face.
        Self::bundled_serif(metrics, false).map_or_else(|| Self::discover(metrics), Ok)
    }

    /// The compiled-in interface bold.
    fn bundled_display(metrics: DisplayMetrics) -> Result<Self, Error> {
        Self::from_static(DISPLAY_FONT, "AtkinsonHyperlegible-Bold.ttf", metrics)
    }

    /// The compiled-in serif.
    fn bundled_serif(metrics: DisplayMetrics, heading: bool) -> Option<Self> {
        let (bytes, name) = if heading {
            (SERIF_HEADING_FONT, "Literata-SemiBold.ttf")
        } else {
            (SERIF_FONT, "Literata-Regular.ttf")
        };
        Self::from_static(bytes, name, metrics).ok()
    }

    /// Loads one specific face.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read or is not a usable font.
    pub fn load(path: impl AsRef<Path>, metrics: DisplayMetrics) -> Result<Self, Error> {
        let path = path.as_ref().to_path_buf();
        let bytes = std::fs::read(&path).map_err(|error| Error::Unreadable(path.clone(), error))?;
        let font = Font::from_bytes_lazy(bytes.as_slice(), FontSettings::default())
            .map_err(|reason| Error::Malformed(path.clone(), reason.to_string()))?;
        Ok(Self {
            font,
            metrics,
            source: path,
            cache: Mutex::new(HashMap::new()),
            advances: Mutex::new(Advances::default()),
            is_of_a_book: false,
        })
    }

    /// Loads a face already in memory, for the compiled-in monospace font.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Malformed`] if the bytes are not a usable font.
    pub fn from_bytes(bytes: &[u8], name: &str, metrics: DisplayMetrics) -> Result<Self, Error> {
        let path = PathBuf::from(name);
        let font = Font::from_bytes_lazy(bytes, FontSettings::default())
            .map_err(|reason| Error::Malformed(path.clone(), reason.to_string()))?;
        Ok(Self {
            font,
            metrics,
            source: path,
            cache: Mutex::new(HashMap::new()),
            advances: Mutex::new(Advances::default()),
            is_of_a_book: false,
        })
    }

    /// [`Self::from_bytes`] for a face built into the program, whose outlines
    /// are read from where they already are.
    fn from_static(
        bytes: &'static [u8],
        name: &str,
        metrics: DisplayMetrics,
    ) -> Result<Self, Error> {
        let path = PathBuf::from(name);
        let font = Font::from_static_lazy(bytes, FontSettings::default())
            .map_err(|reason| Error::Malformed(path.clone(), reason.to_string()))?;
        Ok(Self {
            font,
            metrics,
            source: path,
            cache: Mutex::new(HashMap::new()),
            advances: Mutex::new(Advances::default()),
            is_of_a_book: false,
        })
    }

    /// The file this face was read from.
    #[must_use]
    pub fn source(&self) -> &Path {
        &self.source
    }

    /// The em size in pixels for a semantic size on this panel.
    fn pixels(&self, size: FontSize, face: Face) -> f32 {
        // `tenth_mm` is the panel-independent definition; this is the only place
        // it becomes a pixel count, so a different panel needs no other change.
        //
        // The scale comes from the ambient setting rather than from the metrics
        // this face was built with. A face is installed once and lives for the
        // life of the process, so a reader who makes a book larger would
        // otherwise be changing a value nothing reads: the glyphs would come
        // back the same size while the layout around them moved.
        let tenths = (size.tenth_mm() * kobo_ui::scale_percent(face) + 50) / 100;
        let pixels = self.metrics.tenth_mm(tenths);
        pixels.max(1) as f32
    }

    fn with_raster(&self, character: char, pixels: f32, draw: impl FnOnce(&Raster)) -> bool {
        let key = (character, pixels.to_bits());
        let Ok(mut cache) = self.cache.lock() else {
            return false;
        };
        if cache.len() >= 256 && is_han_or_kana(character) && !cache.contains_key(&key) {
            cache.clear();
        }
        draw(cache.entry(key).or_insert_with(|| {
            let (metrics, coverage) = self.font.rasterize(character, pixels);
            Raster {
                width: metrics.width,
                height: metrics.height,
                left: metrics.xmin,
                top: -(metrics.ymin + i32::try_from(metrics.height).unwrap_or(0)),
                advance: metrics.advance_width,
                coverage,
            }
        }));
        true
    }

    /// Whether this face carries a glyph for `character`.
    ///
    /// Index zero is `.notdef`, the empty box, which is the thing worth
    /// catching before it reaches a panel.
    fn has(&self, character: char) -> bool {
        self.font.lookup_glyph_index(character) != 0
    }

    /// Whether this face has a glyph for every character of `text`, which is
    /// nearly always and is asked of nearly every string measured or drawn.
    fn covers(&self, text: &str) -> bool {
        let mut known = self
            .advances
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        text.chars()
            .all(|character| self.lookup(&mut known, character).glyph != 0)
    }

    /// Whether [`Self::pick`] would look in another face for `character`.
    fn lacks(&self, character: char) -> bool {
        !self.has(character)
            && !is_invisible(character)
            && substitute(character)
                .filter(|glyph| self.has(*glyph))
                .is_none()
    }

    /// Which face draws `character`, and what it draws.
    ///
    /// Returns the character in this face when it has a glyph for it, a near
    /// equivalent when it does not but one is available, the same character in
    /// `fallback` when another face carries it, `None` when the character is
    /// meant to be invisible, and the original otherwise so that the empty box
    /// still appears for anything genuinely unrepresentable.
    ///
    /// Text off the network is full of characters a text face has no reason to
    /// carry. Atkinson Hyperlegible, the face the reader ships and the one
    /// compiled in here, has no U+2011 non-breaking hyphen, so a Hacker News
    /// title reading "one-to-one" arrived on the panel as "one[]to[]one". A
    /// hyphen drawn for a hyphen is right in every way that matters: it is what
    /// the author wrote, and the only thing lost is that it may now be broken
    /// across lines.
    ///
    /// The other face is the step after that, and it is the one a name needs.
    /// Atkinson carries eighty-four of the hundred and twenty-eight letters in
    /// Latin Extended-A and none of the two hundred and fifty-six in Cyrillic,
    /// so a Project Gutenberg shelf drew the transliterated "Evgeniĭ" with a
    /// box for its last letter and a Russian title as a row of them. No
    /// substitution can help there, because there is no near equivalent of a
    /// letter: an unaccented `i` is a different name and a question mark is an
    /// apology. Another face that has the letter is the only answer that draws
    /// what the author wrote, and one is compiled in already.
    fn pick<'a>(&'a self, character: char, fallback: Option<&'a Self>) -> Option<(&'a Self, char)> {
        if self.has(character) {
            return Some((self, character));
        }
        if is_invisible(character) {
            return None;
        }
        if let Some(glyph) = substitute(character).filter(|glyph| self.has(*glyph)) {
            return Some((self, glyph));
        }
        if let Some(other) = fallback.filter(|other| other.has(character)) {
            return Some((other, character));
        }
        // An embedded subset may contain only punctuation. Book fonts
        // have no secondary Latin face, but still need the same Han and
        // kana fallback used for the reader's own prose.
        if fallback.is_some() || self.is_of_a_book {
            if let Some(face) = han_glyph(character, self.metrics) {
                return Some((face, character));
            }
        }
        Some((self, character))
    }

    /// Whether something other than the empty box is drawn for `character`
    /// without the faces of every script, if only nothing where nothing
    /// belongs.
    fn draws(&self, character: char, fallback: Option<&Self>) -> bool {
        self.pick(character, fallback)
            .is_none_or(|(face, glyph)| face.has(glyph))
    }

    /// The faces of every script, if `text` needs them. Nearly no text does,
    /// and this is asked of all of it.
    fn world(&self, text: &str, fallback: Option<&Self>) -> Option<&'static World> {
        // A fallback is offered only where a face of ours lacks a letter.
        let is_turned = text.starts_with(kobo_ui::FROM_RIGHT);
        if fallback.is_none() && !self.is_of_a_book && !is_turned {
            return None;
        }
        let world = WORLD.get()?;
        if is_turned {
            return Some(world);
        }
        if fallback.is_none() && !text.chars().any(world::shapes_first) && self.covers(text) {
            return None;
        }
        text.chars()
            .any(|c| world::shapes_first(c) || !self.draws(c, fallback))
            .then_some(world)
    }

    /// The distance from the top of a line to the baseline.
    /// The em at which this face's capitals stand `cap` pixels tall.
    fn pixels_for_cap(&self, cap: i32) -> f32 {
        (cap.max(1) as f32 / self.cap_share()).max(1.0)
    }

    fn ascent(&self, pixels: f32) -> i32 {
        self.font
            .horizontal_line_metrics(pixels)
            .map_or((pixels * 0.8) as i32, |line| line.ascent.round() as i32)
    }
}

impl Typeface {
    /// The width and height `text` occupies in this face.
    ///
    /// The pen is accumulated in floating point and rounded **once**, which is
    /// the difference between text that looks even and text that does not. A
    /// glyph advance is fractional at every real size; rounding each one before
    /// adding it pushes the error the same direction every time, so by the end
    /// of a line the drift is several pixels. That drift is visible twice over:
    /// as uneven word spacing, and as a disagreement between what wrapping
    /// measured and what the renderer then drew.
    fn measure_run(
        &self,
        text: &str,
        size: FontSize,
        face: Face,
        cell: Option<i32>,
        fallback: Option<&Self>,
    ) -> (i32, i32) {
        if let Some(cell) = cell {
            // A grid is measured by counting, not by adding. The exact sum of
            // 16 advances of 25.875 is 414, but the sixteenth column is drawn
            // at 16 x 26 = 416, and a terminal in which the measured width and
            // the drawn column disagree is a terminal that corrupts its own
            // display the first time it repaints part of a line.
            let cells = i32::try_from(text.chars().count()).unwrap_or(i32::MAX);
            return (cells.saturating_mul(cell), self.height(size, face));
        }
        let pixels = self.pixels(size, face);
        (
            self.advance(text, pixels, fallback).round() as i32,
            self.height(size, face),
        )
    }

    /// How far a proportional run at `pixels` to the em moves the pen.
    fn advance(&self, text: &str, pixels: f32, fallback: Option<&Self>) -> f32 {
        let Some(world) = self.world(text, fallback) else {
            return self.own_advance(text, pixels, fallback);
        };
        (world.parts)(text, &|c| self.draws(c, fallback))
            .iter()
            .map(|part| match part.face {
                Some(face) => (world.advance)(part, face, pixels),
                None => self.own_advance(&part.text, pixels, fallback),
            })
            .sum()
    }

    /// [`Self::advance`] of text that needs no face of another script.
    fn own_advance(&self, text: &str, pixels: f32, fallback: Option<&Self>) -> f32 {
        let mut width = 0f32;
        let mut previous: Option<(&Self, u16)> = None;
        let scale = self.font.scale_factor(pixels);
        let mut known = self
            .advances
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for character in text.chars() {
            let own = self.lookup(&mut known, character);
            if own.glyph != 0 {
                if let Some((before, previous)) = previous {
                    if std::ptr::eq(before, self) {
                        width += self
                            .font
                            .horizontal_kern_indexed(previous, own.glyph, pixels)
                            .unwrap_or(0.0);
                    }
                }
                width += scale * own.units;
                previous = Some((self, own.glyph));
                continue;
            }
            let Some((face, glyph)) = self.pick(character, fallback) else {
                continue;
            };
            let index = face.font.lookup_glyph_index(glyph);
            if index == 0 && WORLD.get().is_none() {
                if let Some(ems) = world::usual_width(character) {
                    width += ems * pixels;
                    previous = None;
                    continue;
                }
            }
            if let Some((before, previous)) = previous {
                if std::ptr::eq(before, face) {
                    width += face
                        .font
                        .horizontal_kern_indexed(previous, index, pixels)
                        .unwrap_or(0.0);
                }
            }
            width += face.font.metrics_indexed(index, pixels).advance_width;
            previous = Some((face, index));
        }
        width
    }

    #[inline]
    fn lookup(&self, known: &mut Advances, character: char) -> Advance {
        let slot = (character as usize) < 128;
        let found = if slot {
            known.ascii[character as usize]
        } else {
            known.others.get(&character).copied()
        };
        if let Some(found) = found {
            return found;
        }
        let glyph = self.font.lookup_glyph_index(character);
        let advance = Advance {
            glyph,
            // At one unit to the pixel the scale is exactly one.
            units: self
                .font
                .metrics_indexed(glyph, self.font.units_per_em())
                .advance_width,
        };
        if slot {
            known.ascii[character as usize] = Some(advance);
        } else {
            if known.others.len() >= 512 {
                known.others.clear();
            }
            known.others.insert(character, advance);
        }
        advance
    }

    /// A capital's height as a share of the em: what turns "capitals this
    /// tall" into a size to set the face at.
    fn cap_share(&self) -> f32 {
        let reference = 1000.0;
        let height = self.font.metrics('H', reference).height as f32 / reference;
        if height > 0.1 {
            height
        } else {
            0.7
        }
    }

    /// The baseline-to-baseline distance for this face.
    fn height(&self, size: FontSize, face: Face) -> i32 {
        let pixels = self.pixels(size, face);
        self.font.horizontal_line_metrics(pixels).map_or_else(
            || (pixels * 1.3) as i32,
            |line| (line.ascent - line.descent + line.line_gap).ceil() as i32,
        )
    }

    /// Draws one run, with its top-left corner at `x`, `y`.
    ///
    /// Accumulates the same way [`Self::measure_run`] does, so a run drawn here
    /// ends exactly where measuring said it would.
    ///
    /// Eight arguments, and every one of them is a fact about this one run:
    /// what to draw, where, at what size, on what grid, out of which faces, and
    /// what to call for each pixel. Gathering the middle three into a struct
    /// would name the pieces of a run rather than a run, and the only caller is
    /// twenty lines away.
    #[allow(clippy::too_many_arguments)]
    fn draw_run(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        face: Face,
        cell: Option<i32>,
        fallback: Option<&Self>,
        row: &mut dyn FnMut(i32, i32, &[u8]),
    ) {
        let pixels = self.pixels(size, face);
        // Taken from this face rather than from whichever one draws each
        // glyph, so a letter borrowed from another face sits on the same line
        // as the letters around it instead of a line of its own.
        let baseline = y.saturating_add(self.ascent(pixels));
        self.draw_on_baseline(text, x, baseline, pixels, cell, fallback, row);
    }

    /// Draws one run at `pixels` to the em, standing on `baseline`.
    #[allow(clippy::too_many_arguments)]
    fn draw_on_baseline(
        &self,
        text: &str,
        x: i32,
        baseline: i32,
        pixels: f32,
        cell: Option<i32>,
        fallback: Option<&Self>,
        row: &mut dyn FnMut(i32, i32, &[u8]),
    ) {
        let pen = x as f32;
        // In a grid each character has its column, whatever it is.
        let world = cell.map_or_else(|| self.world(text, fallback), |_| None);
        let Some(world) = world else {
            self.draw_own(text, pen, baseline, pixels, cell, fallback, row);
            return;
        };
        (world.parts)(text, &|c| self.draws(c, fallback))
            .iter()
            .fold(pen, |pen, part| match part.face {
                Some(face) => (world.draw)(part, face, pen, baseline, pixels, row),
                None => self.draw_own(&part.text, pen, baseline, pixels, None, fallback, row),
            });
    }

    /// [`Self::draw_on_baseline`] for text that needs no face of another
    /// script, from `pen` to where it returns.
    #[allow(clippy::too_many_arguments)]
    fn draw_own(
        &self,
        text: &str,
        mut pen: f32,
        baseline: i32,
        pixels: f32,
        cell: Option<i32>,
        fallback: Option<&Self>,
        row: &mut dyn FnMut(i32, i32, &[u8]),
    ) -> f32 {
        let mut previous: Option<(&Self, char)> = None;
        for character in text.chars() {
            let Some((face, character)) = self.pick(character, fallback) else {
                // An invisible character owns a column in a grid and nothing
                // at all in a proportional run. Advancing here in both cases
                // would open a hole in the middle of a word.
                if let Some(cell) = cell {
                    pen += cell as f32;
                }
                continue;
            };
            // Kerning is a proportional idea. Applying it in a grid would move
            // a character out of its own column depending on its neighbour.
            if let (Some((before, previous)), None) = (previous, cell) {
                if std::ptr::eq(before, face) {
                    pen += kern(&face.font, previous, character, pixels);
                }
            }
            let mut advance = 0.0;
            let drawn = face.with_raster(character, pixels, |raster| {
                let origin_x = (pen.round() as i32).saturating_add(raster.left);
                let origin_y = baseline.saturating_add(raster.top);
                for (down, coverage) in raster
                    .coverage
                    .chunks_exact(raster.width.max(1))
                    .take(raster.height)
                    .enumerate()
                {
                    row(
                        origin_x,
                        origin_y.saturating_add(i32::try_from(down).unwrap_or(0)),
                        coverage,
                    );
                }
                advance = raster.advance;
            });
            if drawn {
                pen += cell.map_or(advance, |cell| cell as f32);
            } else if let Some(cell) = cell {
                pen += cell as f32;
            }
            previous = Some((face, character));
        }
        pen
    }

    /// The advance every glyph in this face shares, if it is monospaced.
    ///
    /// Returns `None` for a proportional face rather than an average, because
    /// an average is exactly the wrong answer for a grid: it is right for no
    /// character at all.
    fn fixed_advance(&self, size: FontSize, face: Face) -> Option<i32> {
        let scale = self.font.scale_factor(self.pixels(size, face));
        let mut known = self
            .advances
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let reference = scale * self.lookup(&mut known, '0').units;
        for probe in ['i', 'm', 'W', '.'] {
            if (scale * self.lookup(&mut known, probe).units - reference).abs() > 0.01 {
                return None;
            }
        }
        Some(reference.round().max(1.0) as i32)
    }
}

/// A plot of single pixels, for a caller that moves or colours each one, as
/// the rows a glyph is drawn in.
fn by_pixel(plot: &mut dyn FnMut(i32, i32, u8)) -> impl FnMut(i32, i32, &[u8]) + '_ {
    move |x, y, coverage| {
        for (across, &ink) in (0..).zip(coverage) {
            if ink > 0 {
                plot(x.saturating_add(across), y, ink);
            }
        }
    }
}

/// The two faces the runtime installs, together.
///
/// One object rather than two globals, because the pair has to be chosen at the
/// same moment: a screen laid out with one face and drawn with another is a
/// screen that overlaps itself.
pub struct SystemFonts {
    metrics: DisplayMetrics,
    text: Typeface,
    /// Parsed the first time an application on the old typography asks for a
    /// title. Nothing else uses it.
    legacy_display: OnceLock<Typeface>,
    /// The same face as `reading` wherever both come from one file, which is
    /// every reader with a serif of its own and every jail without one.
    display_title: Arc<Typeface>,
    display_heading: Typeface,
    /// Parsed the first time a grid is laid out or a letter falls back to it.
    /// Its outlines are about two thirds of what the whole set costs to hold,
    /// and most processes never draw a grid or a letter outside Latin.
    mono: OnceLock<Typeface>,
    reading: Arc<Typeface>,
    /// The reading face's italic, parsed the first time emphasis is set.
    /// Absent when the reading face is not the bundled serif.
    italic: OnceLock<Option<Typeface>>,
}

/// A bounded publisher face used only for book prose.
///
/// EPUB fonts never replace interface chrome. The runtime constructs this
/// from bytes that already passed document and protocol limits, then installs
/// it under an application-local handle in `kobo-ui`.
pub struct BookFont {
    face: Typeface,
    vertical: std::collections::BTreeMap<u16, vertical::Alternate>,
}

impl BookFont {
    /// Parses a TrueType/OpenType publisher face from memory.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Malformed`] when the bytes are not an outline font
    /// supported by the rasterizer (including compressed WOFF assets).
    pub fn from_bytes(bytes: &[u8], name: &str, metrics: DisplayMetrics) -> Result<Self, Error> {
        let mut face = Typeface::from_bytes(bytes, name, metrics)?;
        face.is_of_a_book = true;
        Ok(Self {
            face,
            vertical: vertical::alternates(bytes),
        })
    }
}

impl Typesetter for BookFont {
    fn draw_vertical(
        &self,
        character: char,
        size: FontSize,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) -> bool {
        let font = &self.face.font;
        let Some(form) = self.vertical.get(&font.lookup_glyph_index(character)) else {
            return false;
        };
        let pixels = self.face.pixels(size, Face::Reading);
        let (metrics, ink) = font.rasterize_indexed(form.id, pixels);
        if ink.is_empty() {
            return false;
        }
        let origin = form.origin.map_or_else(
            || self.face.ascent(pixels),
            |y| (f32::from(y) * font.scale_factor(pixels)).round() as i32,
        );
        let left = metrics.xmin + ((pixels - metrics.advance_width) * 0.5).round() as i32;
        let top = origin - metrics.ymin - i32::try_from(metrics.height).unwrap_or(0);
        for (y, row) in ink.chunks(metrics.width.max(1)).enumerate() {
            for (x, &coverage) in row.iter().enumerate() {
                if coverage != 0 {
                    plot(
                        left + i32::try_from(x).unwrap_or(0),
                        top + i32::try_from(y).unwrap_or(0),
                        coverage,
                    );
                }
            }
        }
        true
    }

    fn measure(&self, text: &str, size: FontSize, _face: Face) -> (i32, i32) {
        self.face.measure_run(text, size, Face::Reading, None, None)
    }

    fn em(&self, size: FontSize, _face: Face) -> i32 {
        self.face.pixels(size, Face::Reading).max(1.0) as i32
    }

    fn line_height(&self, size: FontSize, _face: Face) -> i32 {
        let natural = self.face.height(size, Face::Reading);
        // A publisher font supplies its own metrics, and a structurally valid
        // face can report an ascent, descent and line gap of zero. Callers
        // divide a page height by this, so it is never allowed to be zero.
        (natural + natural / 5).max(1)
    }

    fn draw(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        _face: Face,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        self.face.draw_run(
            text,
            x,
            y,
            size,
            Face::Reading,
            None,
            None,
            &mut by_pixel(plot),
        );
    }

    fn draw_rows(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        _face: Face,
        row: &mut dyn FnMut(i32, i32, &[u8]),
    ) {
        self.face
            .draw_run(text, x, y, size, Face::Reading, None, None, row);
    }

    fn has_glyph(&self, character: char, _face: Face) -> bool {
        self.face.draws(character, None) || drawn_elsewhere(character)
    }

    fn line_breaks(&self, text: &str) -> Vec<(usize, BreakOpportunity)> {
        line_breaks(text)
    }

    fn grapheme_boundaries(&self, text: &str) -> Vec<usize> {
        UnicodeSegmentation::grapheme_indices(text, true)
            .map(|(offset, grapheme)| offset + grapheme.len())
            .collect()
    }
}

impl SystemFonts {
    /// The faces every process on the reader lays text out in.
    ///
    /// Only the compiled-in faces, never the reader's own. Applications run in
    /// a jail that holds their binary and nothing else, so the reader's font
    /// directory is not there for them to find and they measure in the copies
    /// compiled into them. The runtime used to look in that directory first
    /// and set books in Bitter, which is shorter in the line than the Literata
    /// every application had paginated in: each page was cut for one face and
    /// drawn in the other, and ended a quarter of the panel early. A face only
    /// one side of the socket can see cannot be the face either side uses.
    ///
    /// `KOBO_FONT` and `KOBO_READING_FONT` still choose a face, for a developer
    /// who sets them on both sides.
    ///
    /// # Errors
    ///
    /// Returns an error only when an override names a face that cannot be read
    /// or parsed. Without one, the compiled-in set always loads.
    pub fn discover(metrics: DisplayMetrics) -> Result<Self, Error> {
        let text = match std::env::var_os(FONT_OVERRIDE) {
            Some(path) => Typeface::load(PathBuf::from(path), metrics)?,
            None => Typeface::from_static(TEXT_FONT, "AtkinsonHyperlegible-Regular.ttf", metrics)?,
        };
        let reading = Arc::new(match std::env::var_os(READING_FONT_OVERRIDE) {
            Some(path) => Typeface::load(PathBuf::from(path), metrics)?,
            None => match Typeface::bundled_serif(metrics, false) {
                Some(face) => face,
                None => {
                    Typeface::from_static(TEXT_FONT, "AtkinsonHyperlegible-Regular.ttf", metrics)?
                }
            },
        });
        // The title face is the prose face wherever that is the bundled serif,
        // so the one face is parsed once rather than twice.
        let display_title = if reading.source() == Path::new("Literata-Regular.ttf") {
            Arc::clone(&reading)
        } else {
            Arc::new(
                Typeface::bundled_serif(metrics, false)
                    .map_or_else(|| Typeface::bundled_display(metrics), Ok)?,
            )
        };
        Ok(Self {
            metrics,
            text,
            legacy_display: OnceLock::new(),
            display_title,
            display_heading: Typeface::bundled_serif(metrics, true)
                .map_or_else(|| Typeface::bundled_display(metrics), Ok)?,
            mono: OnceLock::new(),
            reading,
            italic: OnceLock::new(),
        })
    }

    /// The italic of the reading face, when there is one to pair with it.
    fn italic(&self) -> Option<&Typeface> {
        self.italic
            .get_or_init(|| {
                (self.reading.source() == Path::new("Literata-Regular.ttf"))
                    .then(|| {
                        Typeface::from_static(
                            SERIF_ITALIC_FONT,
                            "Literata-Italic.ttf",
                            self.metrics,
                        )
                        .ok()
                    })
                    .flatten()
            })
            .as_ref()
    }

    /// Where the grid face comes from, without building it to ask.
    fn mono_source(&self) -> &Path {
        self.mono
            .get()
            .map_or(Path::new("DejaVuSansMono.ttf"), Typeface::source)
    }

    /// Where the old interface bold comes from, without building it to ask.
    fn legacy_display_source(&self) -> &Path {
        if let Some(face) = self.legacy_display.get() {
            return face.source();
        }
        Path::new("AtkinsonHyperlegible-Bold.ttf")
    }

    /// The grid face, parsed on first use. The compiled-in bytes are checked by
    /// a test, so the interface face standing in is a backstop, not a path.
    fn mono(&self) -> &Typeface {
        if let Some(face) = self.mono.get() {
            return face;
        }
        match Typeface::from_static(MONO_FONT, "DejaVuSansMono.ttf", self.metrics) {
            Ok(face) => self.mono.get_or_init(|| face),
            Err(_) => &self.text,
        }
    }

    /// The old interface bold, parsed on first use.
    fn legacy_display(&self) -> &Typeface {
        if let Some(face) = self.legacy_display.get() {
            return face;
        }
        match Typeface::bundled_display(self.metrics) {
            Ok(face) => self.legacy_display.get_or_init(|| face),
            Err(_) => &self.text,
        }
    }

    /// The file the proportional face was read from.
    #[must_use]
    pub fn text_source(&self) -> &Path {
        self.text.source()
    }

    fn face(&self, face: Face) -> &Typeface {
        match face {
            Face::Text => &self.text,
            Face::Mono => self.mono(),
            Face::Reading => &self.reading,
        }
    }

    /// The face a size is really set in.
    ///
    /// The weight is decided here rather than by the caller, and that is the
    /// whole trick: `Face` says which job the words are doing and the size
    /// says how loudly, so nothing that measures or draws has to be told about
    /// weight, and no call site can measure in one cut and draw in the other.
    /// A bold heading is 4% wider than a regular one, which is a wrapped line
    /// where it matters, and threading a weight through the several dozen
    /// places that measure a word is exactly how one of them gets missed.
    ///
    /// Only the interface face has two cuts. A book is one weight throughout,
    /// and a terminal has no headings.
    fn cut(&self, size: FontSize, face: Face) -> &Typeface {
        if kobo_ui::legacy_typography()
            && face == Face::Text
            && matches!(size, FontSize::Title | FontSize::Heading)
        {
            return self.legacy_display();
        }
        match (face, size) {
            (Face::Text, FontSize::Title) => &self.display_title,
            (Face::Text, FontSize::Heading) => &self.display_heading,
            _ => self.face(face),
        }
    }

    /// The face a line set at a size of its own is cut in.
    ///
    /// The heavier serif is the one headings are already set in, so asking
    /// for it costs no program a face it did not carry.
    fn lettering(&self, face: Face, cut: Cut) -> &Typeface {
        match (face, cut) {
            (Face::Reading, Cut::Heavy) => &self.display_heading,
            (Face::Text, Cut::Heavy) => self.legacy_display(),
            (Face::Reading, Cut::Italic) => self.italic().unwrap_or(&self.reading),
            _ => self.face(face),
        }
    }

    /// The fixed cell a face lays out on, if it lays out on one.
    fn cell(&self, size: FontSize, face: Face) -> Option<i32> {
        match face {
            Face::Text | Face::Reading => None,
            Face::Mono => Some(self.cell_width(size)),
        }
    }

    /// The face asked for a letter the chosen one does not have.
    ///
    /// The compiled-in grid face, which is the widest-covering thing on the
    /// device: every letter of Latin Extended-A, most of Latin Extended-B, and
    /// the Greek and Cyrillic the interface face has none of. It is a
    /// monospace cut and one letter of it inside a proportional word is
    /// visibly a different design -- which is still the right trade, because
    /// the alternative on screen was an empty box.
    ///
    /// Nothing stands behind the grid face itself. It is the end of the chain,
    /// and there is nothing here that covers more than it does.
    ///
    /// It is offered only for text with a letter `chosen` cannot draw. Every
    /// run asks, and most runs are Latin the interface face carries, so asking
    /// must not build the grid face: that would cost its outlines in every
    /// process for text that never borrows a letter from it.
    fn fallback(&self, chosen: &Typeface, text: &str, face: Face) -> Option<&Typeface> {
        match face {
            Face::Text | Face::Reading
                if !chosen.covers(text) && text.chars().any(|letter| chosen.lacks(letter)) =>
            {
                Some(self.mono())
            }
            Face::Text | Face::Reading | Face::Mono => None,
        }
    }
}

impl Typesetter for SystemFonts {
    fn has_italic(&self, face: Face) -> bool {
        face == Face::Reading && self.italic().is_some()
    }

    fn cap_height(&self, size: FontSize, face: Face) -> Option<i32> {
        let chosen = self.cut(size, face);
        Some((chosen.cap_share() * chosen.pixels(size, face)).round() as i32)
    }

    fn ascent(&self, size: FontSize, face: Face) -> Option<i32> {
        let chosen = self.cut(size, face);
        Some(chosen.ascent(chosen.pixels(size, face)))
    }

    fn measure_initial(&self, text: &str, face: Face, cap: i32) -> Option<i32> {
        let chosen = self.face(face);
        let pixels = chosen.pixels_for_cap(cap);
        Some(
            chosen
                .advance(text, pixels, self.fallback(chosen, text, face))
                .round() as i32,
        )
    }

    fn draw_initial(
        &self,
        text: &str,
        x: i32,
        baseline: i32,
        face: Face,
        cap: i32,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let chosen = self.face(face);
        let pixels = chosen.pixels_for_cap(cap);
        chosen.draw_on_baseline(
            text,
            x,
            baseline,
            pixels,
            None,
            self.fallback(chosen, text, face),
            &mut by_pixel(plot),
        );
    }

    fn measure_lettering(&self, text: &str, face: Face, cut: Cut, cap: i32) -> Option<i32> {
        let chosen = self.lettering(face, cut);
        let pixels = chosen.pixels_for_cap(cap);
        Some(
            chosen
                .advance(text, pixels, self.fallback(chosen, text, face))
                .round() as i32,
        )
    }

    fn draw_lettering(
        &self,
        text: &str,
        (x, baseline): (i32, i32),
        face: Face,
        cut: Cut,
        cap: i32,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let chosen = self.lettering(face, cut);
        chosen.draw_on_baseline(
            text,
            x,
            baseline,
            chosen.pixels_for_cap(cap),
            None,
            self.fallback(chosen, text, face),
            &mut by_pixel(plot),
        );
    }

    fn measure_italic(&self, text: &str, size: FontSize, face: Face) -> (i32, i32) {
        match self.italic().filter(|_| face == Face::Reading) {
            Some(italic) => {
                italic.measure_run(text, size, face, None, self.fallback(italic, text, face))
            }
            None => self.measure(text, size, face),
        }
    }

    fn draw_italic(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        face: Face,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        match self.italic().filter(|_| face == Face::Reading) {
            Some(italic) => italic.draw_run(
                text,
                x,
                y,
                size,
                face,
                None,
                self.fallback(italic, text, face),
                &mut by_pixel(plot),
            ),
            None => self.draw(text, x, y, size, face, plot),
        }
    }

    fn measure(&self, text: &str, size: FontSize, face: Face) -> (i32, i32) {
        let chosen = self.cut(size, face);
        chosen.measure_run(
            text,
            size,
            face,
            self.cell(size, face),
            self.fallback(chosen, text, face),
        )
    }

    fn em(&self, size: FontSize, face: Face) -> i32 {
        self.cut(size, face).pixels(size, face).max(1.0) as i32
    }

    fn line_height(&self, size: FontSize, face: Face) -> i32 {
        let natural = self.cut(size, face).height(size, face);
        match face {
            // A font's own line height is set for a paragraph in a document,
            // not for a page of a novel. Typesetters have always opened books
            // up further than that, and on a reflective panel it matters more
            // than on paper: with only a few tones to work with, tight lines
            // let the eye drift onto the wrong one and re-read it. A fifth
            // again is the usual book measure and is what the reader's own
            // software is doing on the next screen over.
            Face::Reading => natural + natural / 5,
            Face::Text | Face::Mono => natural,
        }
    }

    fn draw(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        face: Face,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let chosen = self.cut(size, face);
        chosen.draw_run(
            text,
            x,
            y,
            size,
            face,
            self.cell(size, face),
            self.fallback(chosen, text, face),
            &mut by_pixel(plot),
        );
    }

    fn draw_rows(
        &self,
        text: &str,
        x: i32,
        y: i32,
        size: FontSize,
        face: Face,
        row: &mut dyn FnMut(i32, i32, &[u8]),
    ) {
        let chosen = self.cut(size, face);
        chosen.draw_run(
            text,
            x,
            y,
            size,
            face,
            self.cell(size, face),
            self.fallback(chosen, text, face),
            row,
        );
    }

    fn has_glyph(&self, character: char, face: Face) -> bool {
        // Answers for what would actually reach the panel, not for what the
        // face happens to contain. A character that is substituted, borrowed
        // from another face, or deliberately invisible draws no empty box, so
        // reporting it as missing would condemn text that comes out perfectly
        // readable.
        let typeface = self.face(face);
        let mut letter = [0; 4];
        typeface
            .pick(
                character,
                self.fallback(typeface, character.encode_utf8(&mut letter), face),
            )
            .is_none_or(|(drawn, glyph)| drawn.has(glyph))
            || (face != Face::Mono && drawn_elsewhere(character))
    }

    fn line_breaks(&self, text: &str) -> Vec<(usize, BreakOpportunity)> {
        line_breaks(text)
    }

    fn grapheme_boundaries(&self, text: &str) -> Vec<usize> {
        text.grapheme_indices(true)
            .map(|(offset, grapheme)| offset + grapheme.len())
            .collect()
    }

    fn cell_width(&self, size: FontSize) -> i32 {
        // Falls back to measuring rather than refusing, so a future face that
        // is very nearly fixed pitch still produces a usable grid.
        self.mono()
            .fixed_advance(size, Face::Mono)
            .unwrap_or_else(|| {
                self.mono()
                    .measure_run("0", size, Face::Mono, None, None)
                    .0
                    .max(1)
            })
    }
}

/// Whether a face of another script draws `character` in this program.
fn drawn_elsewhere(character: char) -> bool {
    WORLD
        .get()
        .is_some_and(|world| (world.find)(character).is_some())
}

/// Where a line of `text` may end and where it must.
fn line_breaks(text: &str) -> Vec<(usize, BreakOpportunity)> {
    let mut breaks: Vec<_> = linebreaks(text)
        .map(|(offset, opportunity)| {
            let opportunity = match opportunity {
                UnicodeBreakOpportunity::Allowed => BreakOpportunity::Allowed,
                UnicodeBreakOpportunity::Mandatory => BreakOpportunity::Mandatory,
            };
            (offset, opportunity)
        })
        .collect();
    let more = world::unspaced_breaks(text);
    if !more.is_empty() {
        breaks.extend(more.into_iter().map(|at| (at, BreakOpportunity::Allowed)));
        // Where both have a place, the one that must be stays.
        breaks.sort_by_key(|&(at, kind)| (at, kind == BreakOpportunity::Allowed));
        breaks.dedup_by_key(|entry| entry.0);
    }
    breaks
}

/// Whether a character is meant to leave no mark at all.
///
/// A face carries a glyph for a character it is expected to draw. It carries
/// nothing for a zero-width space or a variation selector, because there is
/// nothing to draw, and an empty box in place of one is a fault the author
/// never wrote. These are the invisible characters that turn up in ordinary
/// web text: word joiners, directional marks, and the byte order mark that
/// leads a great many files.
fn is_invisible(character: char) -> bool {
    matches!(character,
        '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{feff}'
            | '\u{fe00}'..='\u{fe0f}'
    )
}

/// A character close enough to stand in for one the face does not carry.
///
/// Only substitutions that keep the author's meaning are listed. A hyphen for
/// a non-breaking hyphen reads identically; a question mark for an ideograph
/// would be a lie. Anything absent from this table keeps the empty box, which
/// is at least honest about there being a character there.
fn substitute(character: char) -> Option<char> {
    Some(match character {
        // Dashes. Every one of these is drawn as a stroke on the same line.
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
        | '\u{2212}' | '\u{fe58}' | '\u{fe63}' | '\u{ff0d}' => '-',
        // Quotation. Typographic quotes are the single most common thing to
        // survive a copy and paste into a title.
        '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' | '\u{2032}' | '\u{ff07}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' | '\u{2033}' | '\u{ff02}' => '"',
        // Spaces of every width, including the ones a typesetter inserts.
        '\u{00a0}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200a}'
        | '\u{202f}'
        | '\u{205f}'
        | '\u{3000}' => ' ',
        '\u{2022}' | '\u{2023}' | '\u{2043}' | '\u{25cf}' | '\u{25aa}' => '*',
        // No arrows: "e7 →" set as "e7 >" reads as a comparison. The
        // compiled-in grid face draws real arrows, and is borrowed for them.
        '\u{2044}' | '\u{2215}' | '\u{ff0f}' => '/',
        '\u{02dc}' | '\u{ff5e}' => '~',
        _ => return None,
    })
}

fn kern(font: &Font, previous: char, current: char, pixels: f32) -> f32 {
    font.horizontal_kern(previous, current, pixels)
        .unwrap_or(0.0)
}

/// One character in the interface's bold face, set so its capitals stand
/// `cap_height` pixels tall, as grey bytes on paper: the width, the height and
/// the pixels.
///
/// For a letter meant to be read across a room, larger than any size the
/// interface sets text at. Drawn from the outlines at that size, so the
/// curves stay curves, where a small letter blown up came out as blocks. The
/// box is three quarters as wide as it is tall with the baseline a sixth up
/// from the foot, and the same for every character that fits it, so letters
/// drawn one after another sit in the same place. A character wider than that,
/// such as a W, has a box as wide as itself: it used to lose both its edges.
/// `None` for a character the face has no shape for, and for a size of zero.
#[must_use]
pub fn display_letter(character: char, cap_height: u32) -> Option<(u32, u32, Vec<u8>)> {
    static FACE: OnceLock<Option<Font>> = OnceLock::new();
    let font = FACE
        .get_or_init(|| Font::from_bytes(DISPLAY_FONT, FontSettings::default()).ok())
        .as_ref()?;
    if cap_height == 0 || (character != ' ' && !font.has_glyph(character)) {
        return None;
    }
    // The capital H stands on the baseline and reaches the cap height, so its
    // height at one size gives the size whose capitals are as tall as asked.
    let probe = 1000.0_f32;
    let capitals = u16::try_from(font.metrics('H', probe).height.max(1)).ok()?;
    let pixels = f32::from(u16::try_from(cap_height).ok()?) * probe / f32::from(capitals);
    let height = cap_height * 3 / 2;
    let drawn = u32::try_from(font.metrics(character, pixels).width).ok()?;
    let width = (height * 3 / 4).max(drawn);
    let (width_px, height_px) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    let baseline = i64::from(height - height / 6);
    let mut grey = vec![255_u8; width_px * height_px];
    if character != ' ' {
        let (metrics, coverage) = font.rasterize(character, pixels);
        let glyph_width = i64::try_from(metrics.width).ok()?;
        let glyph_height = i64::try_from(metrics.height).ok()?;
        let left = (i64::from(width) - glyph_width) / 2;
        let top = baseline - i64::from(metrics.ymin) - glyph_height;
        for (index, ink) in coverage.iter().enumerate() {
            let column = i64::try_from(index % metrics.width.max(1)).ok()?;
            let row = i64::try_from(index / metrics.width.max(1)).ok()?;
            let (Ok(x), Ok(y)) = (usize::try_from(left + column), usize::try_from(top + row))
            else {
                continue;
            };
            if x < width_px && y < height_px {
                grey[y * width_px + x] = 255 - ink;
            }
        }
    }
    Some((width, height, grey))
}

/// A number set in the interface's serif with a word centred under it, as grey
/// bytes on paper: the width, the height and the pixels.
///
/// For the one number a screen is about, read at arm's length with both hands
/// busy. `height` is how tall the digits stand and `caption` how large the word
/// is set, both in pixels. The digits stand on one line in a box of one height
/// whichever they are, so a count that goes up does not move on the panel.
/// `None` for a size of zero or one too large to draw.
#[must_use]
pub fn numeral(number: u32, height: u32, word: &str, caption: u32) -> Option<(u32, u32, Vec<u8>)> {
    static DIGITS: OnceLock<Option<Font>> = OnceLock::new();
    static WORDS: OnceLock<Option<Font>> = OnceLock::new();
    const LARGEST: u32 = 2048;
    let face = |cell: &'static OnceLock<Option<Font>>, bytes: &'static [u8]| {
        cell.get_or_init(|| Font::from_bytes(bytes, FontSettings::default()).ok())
            .as_ref()
    };
    let (digits, words) = (face(&DIGITS, SERIF_HEADING_FONT)?, face(&WORDS, TEXT_FONT)?);
    if height == 0 || caption == 0 || height > LARGEST || caption > LARGEST {
        return None;
    }
    let probe = 1000.0_f32;
    let tall = u16::try_from(digits.metrics('0', probe).height.max(1)).ok()?;
    let size = f32::from(u16::try_from(height).ok()?) * probe / f32::from(tall);
    let word_size = f32::from(u16::try_from(caption).ok()?);

    let number = number.to_string();
    // The digits that reach furthest above and below the line decide the box
    // for all of them.
    let reach = ('0'..='9').map(|digit| digits.metrics(digit, size));
    let (above, below) = reach.fold((0_i64, 0_i64), |(above, below), metrics| {
        let foot = i64::from(metrics.ymin);
        let top = foot + i64::try_from(metrics.height).unwrap_or(0);
        (above.max(top), below.max(-foot))
    });
    let across = |font: &Font, text: &str, size: f32| -> i64 {
        text.chars()
            .map(|character| rounded(font.metrics(character, size).advance_width))
            .sum()
    };
    let digits_wide = across(digits, &number, size);
    let word_wide = across(words, word, word_size);
    let gap = i64::from(caption);
    // The word's own line: its tallest letters stand under a size of it, and
    // the tails of a "p" or a "g" a third below the line.
    let word_line = above + below + gap + i64::from(caption);
    let width = digits_wide.max(word_wide).max(1);
    let full = word_line + i64::from(caption) / 3 + 1;
    let (columns, rows) = (usize::try_from(width).ok()?, usize::try_from(full).ok()?);
    let mut grey = vec![255_u8; columns.checked_mul(rows)?];
    let mut set = |font: &Font, text: &str, size: f32, line: i64, wide: i64, shade: u16| {
        let mut pen = (width - wide) / 2;
        for character in text.chars() {
            let (metrics, coverage) = font.rasterize(character, size);
            let top = line - i64::from(metrics.ymin) - i64::try_from(metrics.height).unwrap_or(0);
            let left = pen + i64::from(metrics.xmin);
            for (index, ink) in coverage.iter().enumerate() {
                let across = metrics.width.max(1);
                let x = left + i64::try_from(index % across).unwrap_or(0);
                let y = top + i64::try_from(index / across).unwrap_or(0);
                let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                    continue;
                };
                if x < columns && y < rows {
                    let dark = u16::from(*ink) * (255 - shade) / 255;
                    let pixel = &mut grey[y * columns + x];
                    *pixel = (*pixel).min(255 - u8::try_from(dark).unwrap_or(255));
                }
            }
            pen += rounded(metrics.advance_width);
        }
    };
    set(digits, &number, size, above, digits_wide, 0);
    set(words, word, word_size, word_line, word_wide, 0x55);
    Some((u32::try_from(width).ok()?, u32::try_from(full).ok()?, grey))
}

/// A measured distance as whole pixels. A glyph's advance is far inside this.
#[allow(clippy::cast_possible_truncation)]
fn rounded(distance: f32) -> i64 {
    distance.round() as i64
}

/// Installs the best available face into `kobo-ui`.
///
/// Returns the path that was loaded, or an error explaining why the built-in
/// fallback is still in use. A failure here is never fatal.
///
/// # Errors
///
/// Returns an error when no face can be found or loaded.
pub fn install(metrics: DisplayMetrics) -> Result<PathBuf, Error> {
    // Installed once per process, whoever asks. An application start reaches
    // here three times on its way to the first screen, and each of the later
    // calls used to discover and parse the whole set again only to lose the
    // race for the slot and throw it away: three times the allocations and the
    // peak memory of the one set that is kept.
    if let Some(source) = INSTALLED_PATH.get() {
        kobo_ui::use_installed_typesetter();
        return Ok(source.clone());
    }
    let fonts = SystemFonts::discover(metrics)?;
    let source = fonts.text_source().to_path_buf();
    let sources = [
        ("interface", fonts.text.source()),
        ("display-title", fonts.display_title.source()),
        ("display-heading", fonts.display_heading.source()),
        ("display-bold", fonts.legacy_display_source()),
        ("reading", fonts.reading.source()),
        ("mono", fonts.mono_source()),
    ]
    .into_iter()
    .map(|(role, path)| {
        (
            role.to_owned(),
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        )
    })
    .collect();
    // Only the successfully installed font set may describe captures.
    if kobo_ui::install_typesetter(Box::new(fonts)).is_ok() {
        let _ = INSTALLED_SOURCES.set(sources);
        let _ = INSTALLED_PATH.set(source.clone());
    }
    Ok(source)
}

static INSTALLED_PATH: OnceLock<PathBuf> = OnceLock::new();

static INSTALLED_SOURCES: OnceLock<Vec<(String, String)>> = OnceLock::new();

/// Sources of the font set installed by this crate. Unknown for a custom
/// externally installed typesetter, rather than guessing the bundled fonts.
#[must_use]
pub fn installed_sources() -> Option<&'static [(String, String)]> {
    INSTALLED_SOURCES.get().map(Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::TextScale;

    #[test]
    fn a_shelf_of_tiles_never_reaches_the_page_position_under_it() {
        // The same failure as the row test below, in the other node that
        // draws more than one thing per line. A shelf of six portrait covers
        // was measured against the panel before a page position took a band
        // out from under it; the grid then drew its second row of captions
        // through the "1 of 6" beneath them, on the device, with every test
        // passing. Measured with the real face for the same reason.
        let _ = install(kobo_ui::CLARA_BW_METRICS);
        let books = [
            ("Moby Dick; Or, The Whale", "Melville, Herman"),
            ("Pride and Prejudice", "Austen, Jane"),
            ("Romeo and Juliet", "Shakespeare, William"),
            ("A Room with a View", "Forster, E. M."),
            ("Crime and Punishment", "Dostoyevsky, Fyodor"),
            ("Alice's Adventures in Wonderland", "Carroll, Lewis"),
        ];
        let tiles = books
            .iter()
            .enumerate()
            .map(|(index, (title, author))| {
                kobo_ui::Tile::new(
                    kobo_ui::ActionId(index as u32 + 1),
                    *title,
                    kobo_ui::Glyph::Book,
                )
                .with_subtitle(*author)
            })
            .collect::<Vec<_>>();
        let screen = kobo_ui::Screen::new(
            1,
            vec![kobo_ui::Node::TileGrid {
                id: kobo_ui::NodeId(1),
                tiles,
                shape: kobo_ui::TileShape::Portrait,
            }],
        )
        .with_top_bar(kobo_ui::TopBar::new(kobo_ui::NodeId(0), "Gutenbird"))
        .with_page_turns(kobo_ui::ActionId(90), kobo_ui::ActionId(91));
        let screen = kobo_ui::Screen {
            page_turns: screen.page_turns.map(|turns| turns.with_position(1, 6)),
            ..screen
        };
        // With the status bar the device actually draws. Without it the
        // content starts high enough that the shelf fits and the test agrees
        // with the bug, which is how this shipped.
        let chrome = kobo_ui::Chrome::default().with_status(kobo_ui::Status::standard(
            "20:36",
            Some(kobo_ui::Percent::new(74)),
            false,
            kobo_ui::Signal::Strong,
            false,
        ));
        let layout = screen.layout_with(&kobo_ui::CLARA_BW_METRICS, &chrome);
        let position = layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::PagePosition)
            .expect("a page position");
        let mut tiles_drawn = 0;
        for node in &layout.nodes {
            if matches!(node.kind, kobo_ui::LayoutKind::Tile(..)) {
                tiles_drawn += 1;
                assert!(
                    node.rect.y + node.rect.height <= position.rect.y,
                    "a tile ran to {}, under the page position at {}",
                    node.rect.y + node.rect.height,
                    position.rect.y
                );
            }
        }
        // Fitting by dropping the second row would also satisfy the assertion
        // above and would be a worse shelf than the one that collided. The
        // cell shrinks; the books stay.
        assert_eq!(tiles_drawn, books.len(), "the shelf lost a book to fit");
    }

    #[test]
    fn a_paginated_page_of_rows_never_reaches_the_page_position_under_it() {
        // Measured with the real face, because the built-in bitmap
        // fallback wraps nothing like it and the page fits either way
        // under the fallback -- which is why the arithmetic tests in
        // kobo-ui passed while the panel drew a row through its own
        // page position.
        let _ = install(kobo_ui::CLARA_BW_METRICS);
        // The arithmetic version of this test agreed with the bug: it counted
        // separators the same wrong way the paginator did. So the engine is
        // the oracle here -- paginate, lay the page out, and ask where the
        // rows actually landed.
        let stories: Vec<(&str, &str, &str)> = vec![
            (
                "You Could Have Come Up with Kimi Delta Attention",
                "blog.doubleword.ai \u{b7} 78 comments \u{b7} 2h ago",
                "218 points",
            ),
            (
                "Steel Bank Common Lisp version 2.6.7",
                "sbcl.org \u{b7} 12 comments \u{b7} 1h ago",
                "72 points",
            ),
            (
                "Delayed Gratification \u{2013} Proud to Be 'Last to Breaking News'",
                "slow-journalism.com \u{b7} 55 comments \u{b7} 3h ago",
                "121 points",
            ),
            (
                "Kimi K3 Architecture Overview and Notes",
                "sebastianraschka.com \u{b7} 12 comments \u{b7} 3h ago",
                "104 points",
            ),
            (
                "Zig's Incremental Compilation Internals",
                "mluqg.co.uk \u{b7} 54 comments \u{b7} 3h ago",
                "105 points",
            ),
        ];
        let mut area = kobo_ui::CLARA_BW_METRICS.prose_area(true, true);
        area.height = area
            .height
            .saturating_sub(kobo_ui::CLARA_BW_METRICS.page_position_band())
            .max(1);
        let pages =
            kobo_ui::paginate_rows_with_trailing(&stories, &kobo_ui::CLARA_BW_METRICS, area);
        let first = &pages[0];
        let rows = first
            .iter()
            .enumerate()
            .map(|(place, index)| {
                let (title, summary, trailing) = stories[*index];
                kobo_ui::Row::new(
                    kobo_ui::ActionId(*index as u32 + 1),
                    title,
                    summary,
                    kobo_ui::RowLead::Number(place as u16 + 1),
                )
                .with_trailing(trailing)
            })
            .collect::<Vec<_>>();
        let screen = kobo_ui::Screen::new(
            1,
            vec![kobo_ui::Node::Rows {
                id: kobo_ui::NodeId(1),
                rows,
            }],
        )
        .with_top_bar(kobo_ui::TopBar::new(kobo_ui::NodeId(0), "Top"))
        .with_page_turns(kobo_ui::ActionId(90), kobo_ui::ActionId(91))
        .with_nav_bar(kobo_ui::NavBar::actions(
            kobo_ui::NodeId(9),
            vec![
                kobo_ui::BarAction::new(kobo_ui::ActionId(80), "Top"),
                kobo_ui::BarAction::new(kobo_ui::ActionId(81), "New"),
            ],
        ));
        let screen = kobo_ui::Screen {
            page_turns: screen
                .page_turns
                // At least two: "1 of 1" draws no strip, and the strip is
                // what this checks the rows against.
                .map(|turns| turns.with_position(1, pages.len().max(2) as u16)),
            ..screen
        };
        let layout = screen.layout();
        let position = layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::PagePosition)
            .expect("a page position");
        for node in &layout.nodes {
            if matches!(node.kind, kobo_ui::LayoutKind::Row(_)) {
                assert!(
                    node.rect.y + node.rect.height <= position.rect.y,
                    "a row ran to {}, under the page position at {}",
                    node.rect.y + node.rect.height,
                    position.rect.y
                );
            }
        }
    }

    const CLARA: DisplayMetrics = DisplayMetrics {
        width: 1072,
        height: 1448,
        pixels_per_inch: 300,
        text_scale: TextScale::Default,
    };

    fn face() -> Option<Typeface> {
        // Any real face proves the arithmetic; the host may have none.
        for candidate in [
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ] {
            if Path::new(candidate).exists() {
                if let Ok(face) = Typeface::load(candidate, CLARA) {
                    return Some(face);
                }
            }
        }
        None
    }

    #[test]
    fn latin_text_never_builds_the_grid_face_and_a_cyrillic_name_does() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let _ = fonts.measure("Settings and Wi-Fi", FontSize::Body, Face::Text);
        let _ = fonts.has_glyph('e', Face::Text);
        assert!(fonts.mono.get().is_none(), "Latin needs nothing borrowed");
        let _ = fonts.measure("Евгений Онегин", FontSize::Body, Face::Text);
        assert!(
            fonts.mono.get().is_some(),
            "Cyrillic borrows from the grid face"
        );
    }

    /// The interface face's zero is a plain oval. The slash it was drawn
    /// with crossed its middle, and set in every clock, date and score it
    /// made the interface read as a code editor.
    #[test]
    fn the_interface_zero_is_open_in_the_middle() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        for size in [FontSize::Body, FontSize::Heading] {
            let mut inked = std::collections::BTreeSet::new();
            fonts.draw("0", 0, 0, size, Face::Text, &mut |x, y, coverage| {
                if coverage > 128 {
                    inked.insert((x, y));
                }
            });
            let left = inked.iter().map(|(x, _)| *x).min().expect("a zero");
            let right = inked.iter().map(|(x, _)| *x).max().expect("a zero");
            let top = inked.iter().map(|(_, y)| *y).min().expect("a zero");
            let bottom = inked.iter().map(|(_, y)| *y).max().expect("a zero");
            let middle = ((left + right) / 2, (top + bottom) / 2);
            assert!(!inked.contains(&middle), "{size:?} zero is struck through");
        }
    }

    #[test]
    fn the_bundled_serif_sets_emphasis_in_its_own_narrower_italic() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        assert!(fonts.has_italic(Face::Reading));
        assert!(!fonts.has_italic(Face::Text), "the interface face has none");
        let line = "That time of year thou mayst in me behold";
        let upright = fonts.measure(line, FontSize::Body, Face::Reading).0;
        let italic = fonts.measure_italic(line, FontSize::Body, Face::Reading).0;
        assert!(
            italic < upright,
            "an italic is drawn narrower: {italic} against {upright}"
        );
        let mut inked = 0;
        fonts.draw_italic(
            line,
            0,
            0,
            FontSize::Body,
            Face::Reading,
            &mut |_, _, coverage| {
                inked += usize::from(coverage > 0);
            },
        );
        assert!(inked > 0, "the italic draws");
    }

    #[test]
    fn the_prose_and_title_faces_are_one_parse_when_they_are_one_file() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        assert!(Arc::ptr_eq(&fonts.reading, &fonts.display_title));
    }

    #[test]
    fn body_text_is_a_readable_physical_size() {
        // Bracketed by the two references the scale is set between: no smaller
        // than a phone's body text (iOS 17pt, about 2.6 mm, 31 pixels here) and
        // no larger than a printed paperback (about 3.7 mm, 44 pixels). Below
        // the floor is the defect the built-in bitmap had; above the ceiling is
        // an interface set larger than the books it sits next to.
        let pixels = CLARA.tenth_mm(FontSize::Body.tenth_mm());
        assert!(
            (31..=44).contains(&pixels),
            "body text resolved to {pixels} pixels"
        );
    }

    #[test]
    fn sizes_increase_with_prominence() {
        assert!(FontSize::Caption.tenth_mm() < FontSize::Body.tenth_mm());
        assert!(FontSize::Body.tenth_mm() < FontSize::Title.tenth_mm());
        assert!(FontSize::Title.tenth_mm() < FontSize::Heading.tenth_mm());
    }

    #[test]
    fn accessibility_scale_changes_real_glyph_metrics() {
        // On the *installed* face, because that is the only face there is. A
        // typeface is loaded once and lives as long as the process, so a
        // reader who asks for larger type is asking this face to set larger --
        // not for a second face to be built, which nothing is in a position to
        // do by the time they press the button.
        let face = Typeface::from_bytes(TEXT_FONT, "text.ttf", CLARA).expect("font");
        let at = |scale| {
            kobo_ui::with_text_scale(scale, || {
                (
                    face.measure_run("Readable", FontSize::Body, Face::Text, None, None)
                        .0,
                    face.height(FontSize::Body, Face::Text),
                )
            })
        };
        let (default_width, default_height) = at(TextScale::Default);
        let (large_width, large_height) = at(TextScale::Large);
        let (largest_width, largest_height) = at(TextScale::ExtraLarge);

        assert!(large_width > default_width, "larger type did not set wider");
        assert!(
            large_height > default_height,
            "larger type did not set taller"
        );
        assert!(largest_width > large_width);
        assert!(largest_height > large_height);

        // And it goes back, so one screen asking for large does not leave
        // every screen after it large.
        assert_eq!(at(TextScale::Default), (default_width, default_height));
    }

    #[test]
    fn unicode_breaks_and_graphemes_are_not_ascii_approximations() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let cjk_breaks = fonts.line_breaks("漢字");
        assert_eq!(cjk_breaks[0], ("漢".len(), BreakOpportunity::Allowed));

        let combined = "e\u{301}x";
        assert_eq!(fonts.grapheme_boundaries(combined)[0], "e\u{301}".len());
    }

    #[test]
    fn production_wrapper_never_exceeds_the_measured_width() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let maximum = fonts.measure("WWW iii", FontSize::Body, Face::Text).0;
        let _ = kobo_ui::install_typesetter(Box::new(fonts));
        let lines = kobo_ui::wrap_text("WWW iii WWW iii", maximum, FontSize::Body);
        assert_eq!(lines.join(" "), "WWW iii WWW iii");
        assert!(lines
            .iter()
            .all(|line| kobo_ui::measure_text(line, FontSize::Body).0 <= maximum));
    }

    #[test]
    fn a_missing_font_is_an_error_rather_than_a_panic() {
        let outcome = Typeface::load("/nonexistent/font.ttf", CLARA);
        assert!(matches!(outcome, Err(Error::Unreadable(..))));
    }

    #[test]
    fn a_file_that_is_not_a_font_is_rejected() {
        let path = std::env::temp_dir().join("kobo-text-not-a-font.ttf");
        std::fs::write(&path, b"this is definitely not a font").expect("write the decoy");
        let outcome = Typeface::load(&path, CLARA);
        let _ = std::fs::remove_file(&path);
        assert!(matches!(outcome, Err(Error::Malformed(..))));
    }

    /// The regression that put a bitmap font on a shipped device.
    ///
    /// `KoboNickel.ttf` is a Qt font blob rather than an outline font, so the
    /// prose face failed to load; because that failure was raised rather than
    /// absorbed, `install` returned an error, no typesetter was installed at
    /// all, and every character in the interface came out of `kobo-ui`'s
    /// built-in bitmap. A bad prose face may cost prose its serif. It may not
    /// cost the interface its font.
    #[test]
    fn an_unreadable_prose_face_still_leaves_the_interface_with_a_real_one() {
        let decoy = std::env::temp_dir().join("kobo-text-decoy-prose.ttf");
        std::fs::write(&decoy, b"QTD\0 and then some compressed nonsense").expect("write");

        // Proves the file really is unusable, so the test below is not passing
        // for the boring reason that the decoy happened to parse.
        assert!(matches!(
            Typeface::load(&decoy, CLARA),
            Err(Error::Malformed(..))
        ));

        let reading = match Typeface::discover_reading(CLARA) {
            Ok(face) => face,
            Err(_) => Typeface::discover(CLARA).expect("the interface face"),
        };
        let _ = std::fs::remove_file(&decoy);
        assert!(
            reading.font.lookup_glyph_index('a') != 0,
            "whatever the prose face ends up being, it has to be able to draw"
        );

        let fonts = SystemFonts::discover(CLARA).expect("a full set despite a bad prose candidate");
        assert!(fonts.text.font.lookup_glyph_index('a') != 0);
        assert!(fonts.reading.font.lookup_glyph_index('a') != 0);
    }

    /// Existence is not usability. This is the check that was missing.
    #[test]
    fn every_named_font_candidate_is_actually_an_outline_font() {
        for candidate in DEVICE_FONT_CANDIDATES
            .iter()
            .chain(READING_FONT_CANDIDATES.iter())
        {
            let path = Path::new(candidate);
            if !path.exists() {
                continue;
            }
            assert!(
                Typeface::load(path, CLARA).is_ok(),
                "{candidate} is listed as a font but cannot be parsed as one"
            );
        }
    }

    /// The check an application's own tests lean on: a tick character looked
    /// fine in source and rendered as an empty box on the panel, because the
    /// bundled face has no glyph for it.
    #[test]
    fn the_face_reports_what_it_cannot_draw() {
        let bundled =
            Typeface::from_bytes(TEXT_FONT, "bundled", CLARA).expect("the compiled-in face");
        for present in "Aa1,.\u{2026}\u{e9}".chars() {
            assert!(
                bundled.font.lookup_glyph_index(present) != 0,
                "the face should draw {present:?}"
            );
        }
        assert_eq!(bundled.font.lookup_glyph_index('\u{2713}'), 0);
    }

    /// The Hacker News tofu, reproduced from the character that caused it.
    ///
    /// A title reading "one-to-one" with U+2011 non-breaking hyphens arrived on
    /// the panel as "one[]to[]one". This asserts the gap is real in the face and
    /// that nothing reaches the panel because of it.
    #[test]
    fn a_hyphen_the_face_lacks_is_drawn_as_the_hyphen_it_is() {
        let face = Typeface::from_bytes(TEXT_FONT, "bundled", CLARA).expect("the compiled-in face");
        assert_eq!(
            face.font.lookup_glyph_index('\u{2011}'),
            0,
            "this test is pointless unless the face really lacks the character"
        );

        let (plain, _) = face.measure_run("one-to-one", FontSize::Body, Face::Text, None, None);
        let (fancy, _) = face.measure_run(
            "one\u{2011}to\u{2011}one",
            FontSize::Body,
            Face::Text,
            None,
            None,
        );
        assert_eq!(plain, fancy, "the substitute must measure as what it draws");
        assert_eq!(
            ink(&face, "one\u{2011}to\u{2011}one"),
            ink(&face, "one-to-one")
        );
    }

    /// A letter the interface face lacks is borrowed rather than boxed.
    ///
    /// An author shelf drew "Evgeniĭ" with an empty box where the last letter
    /// belongs, because Atkinson Hyperlegible carries eighty-four of the
    /// hundred and twenty-eight letters of Latin Extended-A and this is one of
    /// the forty-four it does not. There is no near equivalent to substitute:
    /// an unaccented `i` is a different name. The compiled-in grid face has
    /// the letter, so the letter is what gets drawn.
    #[test]
    fn a_letter_missing_from_one_face_is_drawn_from_another() {
        let face = Typeface::from_bytes(TEXT_FONT, "bundled", CLARA).expect("the compiled-in face");
        let other = Typeface::from_bytes(MONO_FONT, "grid", CLARA).expect("the compiled-in grid");
        for missing in ['\u{12d}', '\u{439}', '\u{169}'] {
            assert_eq!(
                face.font.lookup_glyph_index(missing),
                0,
                "{missing:?} would not exercise the fallback"
            );
            let (drawn, glyph) = face
                .pick(missing, Some(&other))
                .expect("a letter is not invisible");
            assert!(
                std::ptr::eq(drawn, std::ptr::from_ref(&other)) && glyph == missing,
                "{missing:?} was not borrowed from the face that has it"
            );
            let boxed = ink(&face, &missing.to_string());
            let mut borrowed = Vec::new();
            face.draw_run(
                &missing.to_string(),
                0,
                0,
                FontSize::Body,
                Face::Text,
                None,
                Some(&other),
                &mut by_pixel(&mut |x, y, coverage| {
                    if coverage > 0 {
                        borrowed.push((x, y));
                    }
                }),
            );
            assert_ne!(
                boxed, borrowed,
                "{missing:?} drew the same marks with and without a face that has it"
            );
        }
    }

    /// Borrowing a letter must not make the line disagree with itself.
    ///
    /// Wrapping measures a line and the renderer then draws it. If the two
    /// consult different faces for the same character the line is measured at
    /// one width and drawn at another, which puts the end of a page past the
    /// margin -- the failure that is invisible until it is on hardware.
    #[test]
    fn a_borrowed_letter_is_measured_in_the_face_that_draws_it() {
        let Some(fonts) = fonts() else {
            return;
        };
        let name = "Evgeni\u{12d}";
        let (measured, _) = fonts.measure(name, FontSize::Body, Face::Text);
        let mut rightmost = 0;
        fonts.draw(name, 0, 0, FontSize::Body, Face::Text, &mut |x, _, _| {
            rightmost = rightmost.max(x);
        });
        assert!(
            rightmost <= measured,
            "the name was measured at {measured} and drawn to {rightmost}"
        );
        assert!(
            fonts.has_glyph('\u{12d}', Face::Text),
            "a letter that reaches the panel intact is not a missing one"
        );
    }

    /// A character with nothing to draw must draw nothing.
    ///
    /// The face carries no zero-width space, so before substitution one drew an
    /// empty box in the middle of a word: the opposite of invisible.
    #[test]
    fn an_invisible_character_takes_no_room_and_leaves_no_mark() {
        let face = Typeface::from_bytes(TEXT_FONT, "bundled", CLARA).expect("the compiled-in face");
        for invisible in ['\u{200b}', '\u{feff}', '\u{fe0f}', '\u{2060}'] {
            assert_eq!(
                face.font.lookup_glyph_index(invisible),
                0,
                "{invisible:?} would not exercise the substitution"
            );
            let text = format!("wo{invisible}rd");
            assert_eq!(
                face.measure_run(&text, FontSize::Body, Face::Text, None, None),
                face.measure_run("word", FontSize::Body, Face::Text, None, None),
                "{invisible:?} widened the line it should have left alone"
            );
            assert_eq!(ink(&face, &text), ink(&face, "word"));
        }
    }

    /// An invisible character still owns its column in a grid.
    ///
    /// A terminal measures by counting cells. Dropping a character in the
    /// drawing pass but not in the counting pass would slide the rest of the
    /// row left of where the emulator believes it is.
    #[test]
    fn a_grid_gives_every_character_a_column_even_an_invisible_one() {
        let mono = Typeface::from_bytes(MONO_FONT, "mono", CLARA).expect("mono");
        let cell = mono
            .fixed_advance(FontSize::Body, Face::Mono)
            .expect("a fixed advance");
        let text = "a\u{200b}b";
        assert_eq!(
            mono.measure_run(text, FontSize::Body, Face::Text, Some(cell), None)
                .0,
            cell * 3
        );
        let mut columns = Vec::new();
        mono.draw_run(
            text,
            0,
            0,
            FontSize::Body,
            Face::Text,
            Some(cell),
            None,
            &mut by_pixel(&mut |x, _, coverage| {
                if coverage > 0 {
                    columns.push(x);
                }
            }),
        );
        let last = columns.iter().copied().max().expect("ink");
        assert!(
            last >= cell * 2,
            "the third column starts at {}, but the last ink is at {last}",
            cell * 2
        );
    }

    /// Every substitute must be a character the face can actually draw.
    ///
    /// A table entry pointing at a second missing glyph would swap one empty
    /// box for another while looking like a fix. This walks the whole table
    /// against the compiled-in face, so an entry added for a character this
    /// face happens to lack cannot pass unnoticed.
    #[test]
    fn every_substitute_is_a_character_the_face_carries() {
        let face = Typeface::from_bytes(TEXT_FONT, "bundled", CLARA).expect("the compiled-in face");
        let mut checked = 0;
        for code in 0..=0x1_ffff_u32 {
            let Some(character) = char::from_u32(code) else {
                continue;
            };
            let Some(stand_in) = substitute(character) else {
                continue;
            };
            checked += 1;
            assert!(
                face.font.lookup_glyph_index(stand_in) != 0,
                "{character:?} is replaced by {stand_in:?}, which the face cannot draw either"
            );
        }
        assert!(checked > 20, "only {checked} substitutions were examined");
    }

    /// An arrow is drawn as an arrow, borrowed from the grid face, rather
    /// than stood in for by a greater-than sign.
    #[test]
    fn an_arrow_is_drawn_as_an_arrow_and_not_as_a_comparison() {
        let text = Typeface::from_bytes(TEXT_FONT, "text", CLARA).expect("text face");
        let mono = Typeface::from_bytes(MONO_FONT, "mono", CLARA).expect("grid face");
        for arrow in ['\u{2192}', '\u{2190}'] {
            let (face, drawn) = text.pick(arrow, Some(&mono)).expect("drawn");
            assert_eq!(drawn, arrow);
            assert!(face.has(arrow), "U+{:04X} has no shape", arrow as u32);
        }
    }

    /// Nothing in ordinary web text should reach the panel as an empty box.
    ///
    /// The punctuation a title, a feed or an article is made of, gathered in
    /// one place so that the day a face is swapped, this says which character
    /// stopped working rather than a reader noticing it.
    #[test]
    fn the_punctuation_of_ordinary_web_text_is_all_drawable() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let text = "\u{2018}\u{2019}\u{201c}\u{201d}\u{2013}\u{2014}\u{2010}\u{2011}\u{2012}\
                    \u{2026}\u{00a0}\u{2009}\u{202f}\u{200b}\u{feff}\u{2060}\u{fe0f}\u{2032}\
                    \u{2033}\u{2192}\u{2190}\u{2022}\u{00b7}\u{00d7}\u{2212}\u{2044}\u{00ad}";
        for face in [Face::Text, Face::Reading, Face::Mono] {
            for character in text.chars() {
                assert!(
                    fonts.has_glyph(character, face),
                    "U+{:04X} would draw an empty box in {face:?}",
                    character as u32
                );
            }
        }
    }

    /// Every pixel a run puts down, so two runs can be compared exactly.
    fn ink(face: &Typeface, text: &str) -> Vec<(i32, i32)> {
        let mut marks = Vec::new();
        face.draw_run(
            text,
            0,
            0,
            FontSize::Body,
            Face::Text,
            None,
            None,
            &mut by_pixel(&mut |x, y, coverage| {
                if coverage > 0 {
                    marks.push((x, y));
                }
            }),
        );
        marks
    }

    #[test]
    fn lowercase_is_distinct_from_uppercase() {
        let Some(face) = face() else {
            return;
        };
        let lower = face.measure_run("aaaa", FontSize::Body, Face::Text, None, None);
        let upper = face.measure_run("AAAA", FontSize::Body, Face::Text, None, None);
        // The built-in bitmap folded case away entirely, so these were equal.
        assert_ne!(lower, upper, "case is still being folded away");
    }

    #[test]
    fn proportional_widths_differ_between_characters() {
        let Some(face) = face() else {
            return;
        };
        let narrow = face.measure_run("iiii", FontSize::Body, Face::Text, None, None);
        let wide = face.measure_run("mmmm", FontSize::Body, Face::Text, None, None);
        assert!(narrow.0 < wide.0, "text is still monospaced");
    }

    #[test]
    fn measuring_is_additive_across_a_string() {
        let Some(face) = face() else {
            return;
        };
        let once = face
            .measure_run("kobo", FontSize::Body, Face::Text, None, None)
            .0;
        let twice = face
            .measure_run("kobokobo", FontSize::Body, Face::Text, None, None)
            .0;
        let drift = (twice - once * 2).abs();
        assert!(
            drift <= once / 10,
            "measurement drifts: {once} then {twice}"
        );
    }

    #[test]
    fn glyphs_land_inside_the_measured_box() {
        let Some(face) = face() else {
            return;
        };
        let text = "Reading";
        let (width, height) = face.measure_run(text, FontSize::Body, Face::Text, None, None);
        let mut out_of_bounds = 0;
        face.draw_run(
            text,
            0,
            0,
            FontSize::Body,
            Face::Text,
            None,
            None,
            &mut by_pixel(&mut |x, y, _| {
                if x < 0 || y < 0 || x > width || y > height {
                    out_of_bounds += 1;
                }
            }),
        );
        assert_eq!(out_of_bounds, 0, "glyphs escaped the box they measured");
    }

    #[test]
    fn drawing_produces_coverage() {
        let Some(face) = face() else {
            return;
        };
        let mut covered = 0;
        face.draw_run(
            "Hello",
            0,
            0,
            FontSize::Body,
            Face::Text,
            None,
            None,
            &mut by_pixel(&mut |_, _, coverage| {
                if coverage > 0 {
                    covered += 1;
                }
            }),
        );
        assert!(covered > 100, "only {covered} pixels were inked");
    }

    #[test]
    fn edges_are_antialiased_rather_than_binary() {
        let Some(face) = face() else {
            return;
        };
        let mut partial = 0;
        face.draw_run(
            "Ss",
            0,
            0,
            FontSize::Title,
            Face::Text,
            None,
            None,
            &mut by_pixel(&mut |_, _, coverage| {
                if coverage > 0 && coverage < 255 {
                    partial += 1;
                }
            }),
        );
        assert!(partial > 0, "no antialiased edge pixels were produced");
    }

    #[test]
    fn a_larger_size_draws_larger_text() {
        let Some(face) = face() else {
            return;
        };
        let caption = face.measure_run("Chapter", FontSize::Caption, Face::Text, None, None);
        let heading = face.measure_run("Chapter", FontSize::Heading, Face::Text, None, None);
        assert!(caption.0 < heading.0);
        assert!(caption.1 < heading.1);
    }

    #[test]
    fn a_book_is_set_on_more_open_lines_than_an_interface() {
        // The whole point of a separate reading face. A font's own line height
        // is set for a paragraph in a document, not for a page of a novel, and
        // on a panel resolving few tones tight lines let the eye drop onto the
        // wrong one and read it twice.
        let Some(fonts) = fonts() else {
            return;
        };
        let interface = fonts.line_height(FontSize::Body, Face::Text);
        let book = fonts.line_height(FontSize::Body, Face::Reading);
        assert!(
            book > interface,
            "prose is set at {book} and the interface at {interface}; a book should be the more open of the two"
        );
        // And not so open that the page holds nothing. A fifth again is the
        // usual book measure; double would be a poster.
        assert!(
            book < interface * 3 / 2,
            "prose at {book} against an interface at {interface} is too loose to be a book"
        );
    }

    #[test]
    fn the_prose_face_is_a_real_face_rather_than_a_missing_one() {
        // A machine with no serif falls back to the interface face rather than
        // failing, so this asserts only that something usable was loaded and
        // that it can draw the punctuation a book is full of.
        let Some(fonts) = fonts() else {
            return;
        };
        for character in ['\u{201C}', '\u{201D}', '\u{2019}', '\u{2014}', '\u{2026}'] {
            assert!(
                fonts.has_glyph(character, Face::Reading),
                "the reading face cannot draw {character:?}, which every book contains"
            );
        }
    }

    fn fonts() -> Option<SystemFonts> {
        SystemFonts::discover(CLARA).ok()
    }

    #[test]
    fn the_monospace_face_is_always_available() {
        // The device ships no monospaced face at all, so this one is compiled
        // in. If it ever stops loading, a terminal has no grid to stand on.
        let mono = Typeface::from_bytes(MONO_FONT, "mono", CLARA);
        assert!(mono.is_ok(), "the embedded monospace face did not parse");
    }

    #[test]
    fn every_monospace_glyph_has_the_same_advance() {
        let mono = Typeface::from_bytes(MONO_FONT, "mono", CLARA).expect("mono");
        let cell = mono
            .fixed_advance(FontSize::Body, Face::Mono)
            .expect("fixed pitch");
        for probe in ["i", "m", "W", ".", "0", "|"] {
            let (width, _) = mono.measure_run(probe, FontSize::Body, Face::Text, Some(cell), None);
            assert_eq!(width, cell, "{probe} is not one cell wide");
        }
    }

    #[test]
    fn a_monospace_run_is_exactly_its_length_in_cells() {
        let mono = Typeface::from_bytes(MONO_FONT, "mono", CLARA).expect("mono");
        let cell = mono
            .fixed_advance(FontSize::Body, Face::Mono)
            .expect("fixed pitch");
        // A grid is addressed by column, so this has to hold exactly rather
        // than approximately, or column 60 is not where column 60 was drawn.
        let (width, _) = mono.measure_run(
            "cat /proc/uptime",
            FontSize::Body,
            Face::Text,
            Some(cell),
            None,
        );
        assert_eq!(width, cell * 16);
    }

    #[test]
    fn the_proportional_face_is_not_reported_as_fixed_pitch() {
        let Some(face) = face() else {
            return;
        };
        assert!(
            face.fixed_advance(FontSize::Body, Face::Mono).is_none(),
            "a proportional face claimed a single cell width"
        );
    }

    #[test]
    fn the_two_faces_are_addressed_separately() {
        let Some(fonts) = fonts() else {
            return;
        };
        let text = fonts.measure("iiiiiiii", FontSize::Body, Face::Text).0;
        let mono = fonts.measure("iiiiiiii", FontSize::Body, Face::Mono).0;
        assert_ne!(text, mono, "both faces resolved to the same file");
        assert_eq!(mono, fonts.cell_width(FontSize::Body) * 8);
    }

    #[test]
    fn measuring_does_not_drift_across_a_long_line() {
        let Some(face) = face() else {
            return;
        };
        // Rounding each advance before summing pushed the error the same way
        // every time. The exact sum is the only honest reference: rounding once
        // lands within a pixel of it, rounding per glyph is tens of pixels out
        // over a line, which shows up as uneven spacing and as wrapping that
        // disagrees with what is drawn.
        let line = "n".repeat(60);
        let pixels = face.pixels(FontSize::Body, Face::Text);
        let exact: f32 = line
            .chars()
            .map(|character| face.font.metrics(character, pixels).advance_width)
            .sum();
        let measured = face
            .measure_run(&line, FontSize::Body, Face::Text, None, None)
            .0;
        assert!(
            (measured as f32 - exact).abs() <= 1.0,
            "measured {measured} against an exact {exact}"
        );
    }
    #[test]
    fn a_caption_grid_is_wide_enough_to_be_a_terminal() {
        let mono = Typeface::from_bytes(MONO_FONT, "mono", CLARA).expect("mono");
        // Measured on the Clara BW panel: Caption gives 53 columns by 37 rows,
        // Body only 41 columns. Anything much narrower than 50 and ordinary
        // command output wraps into unreadable rubble, so this is the floor a
        // future face change must not silently drop below.
        let cell = mono
            .fixed_advance(FontSize::Caption, Face::Mono)
            .expect("fixed pitch");
        let columns = 1072 / cell;
        let rows = 1448 / mono.height(FontSize::Caption, Face::Text);
        assert!(columns >= 50, "only {columns} columns fit");
        assert!(rows >= 30, "only {rows} rows fit");
    }

    /// The bar title is ellipsised to a width measured at one size, so it has
    /// to be drawn at that same size or the ellipsis is fitted to a sentence
    /// nobody sees. It was measured at body size and drawn at title size, and
    /// a Hacker News thread called "Our position on open-weights models" ran
    /// off the right edge of the panel, cut mid-word, with no mark to say it
    /// had been cut.
    ///
    /// Asserted in ink rather than in font sizes, because the measuring and
    /// the drawing are set in two different functions and an assertion about
    /// either one alone is exactly the assertion that missed this. It lives
    /// here rather than in `kobo-ui` because it needs the real typeface: the
    /// built-in bitmap fallback has an advance of its own that no measurement
    /// agrees with.
    #[test]
    fn a_long_bar_title_leaves_no_ink_outside_its_own_rect() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let _ = kobo_ui::install_typesetter(Box::new(fonts));

        let title = "Our position on open-weights models, and on much else besides";
        let screen = kobo_ui::Screen::new(1, Vec::new())
            .with_top_bar(kobo_ui::TopBar::new(kobo_ui::NodeId(2), title));
        let chrome = kobo_ui::Chrome::with_back(true);
        let metrics = CLARA;
        let layout = screen.layout_with(&metrics, &chrome);
        let node = layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::TopBarTitle)
            .expect("the bar carries a title")
            .clone();

        let width = usize::try_from(metrics.width).expect("a positive panel width");
        let height = usize::try_from(metrics.height).expect("a positive panel height");
        let mut surface = kobo_ui::Surface::new(width, height);
        kobo_ui::render_all(&screen, &metrics, &chrome, &(), &mut surface, None);

        let right = node.rect.x.saturating_add(node.rect.width);
        let top = usize::try_from(node.rect.y.max(0)).expect("a title inside the panel");
        let bottom = usize::try_from(node.rect.y.saturating_add(node.rect.height).max(0))
            .expect("a title inside the panel")
            .min(height);
        // Two pixels of slack, for the antialiasing on the last glyph the
        // renderer draws right up against its own boundary. The regression
        // this guards ran forty pixels past the panel itself.
        let from = usize::try_from(right.saturating_add(2).max(0))
            .expect("a right edge inside the panel")
            .min(width);
        for y in top..bottom {
            for x in from..width {
                assert_eq!(
                    surface.pixels[y * width + x],
                    kobo_ui::tone::PAPER,
                    "the title drew ink at {x},{y}, past its own right edge at {right}"
                );
            }
        }
    }

    /// The clock is the only string on the panel that changes while its
    /// neighbours stay, so the pixel it starts each digit at must not depend
    /// on what the time is.
    ///
    /// Asserted in ink, and here rather than in `kobo-ui`, because the whole
    /// point is the real face: its digits are proportional (a one is fifteen
    /// pixels at body size and a zero is twenty-four) and the built-in bitmap
    /// fallback is fixed pitch, so this test cannot fail there however wrong
    /// the drawing is.
    #[test]
    fn a_clock_starts_its_digits_in_the_same_place_at_every_minute() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let _ = kobo_ui::install_typesetter(Box::new(fonts));

        let metrics = CLARA;
        let width = usize::try_from(metrics.width).expect("a positive panel width");
        let height = usize::try_from(metrics.height).expect("a positive panel height");
        // The columns any ink at all fell in, across the band, on the half of
        // the panel the clock has to itself.
        let inked = |clock: &str| {
            let chrome = kobo_ui::Chrome {
                back: false,
                notice: None,
                appearance: kobo_ui::Appearance::Grey,
                scheme: kobo_ui::Scheme::Light,
                status: Some(kobo_ui::Status::standard(
                    clock,
                    Some(kobo_ui::Percent::new(50)),
                    false,
                    kobo_ui::Signal::Strong,
                    true,
                )),
            };
            let screen = kobo_ui::Screen::new(
                1,
                vec![kobo_ui::Node::Text {
                    id: kobo_ui::NodeId(1),
                    text: "a page".into(),
                    links: Vec::new(),
                }],
            );
            let mut surface = kobo_ui::Surface::new(width, height);
            kobo_ui::render_all(&screen, &metrics, &chrome, &(), &mut surface, None);
            let band = usize::try_from(metrics.status_band_height().max(0))
                .expect("a positive band height")
                .min(height);
            let half = width / 2;
            (0..half)
                .filter(|x| (0..band).any(|y| surface.pixels[y * width + x] < kobo_ui::tone::PAPER))
                .collect::<Vec<_>>()
        };

        // The columns are grouped into marks: four digits and a colon, in that
        // order with the colon in the middle. The ink inside a cell does move
        // by a pixel or two, because a one is narrower than a zero and is
        // centred in the cell it was given. The colon is the thing that must
        // not move: it sits after two digit cells, so it lands where it lands
        // only if both of those cells were the same width whatever they said.
        let marks = |columns: &[usize]| {
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for column in columns {
                match runs.last_mut() {
                    Some(run) if *column == run.1 + 1 => run.1 = *column,
                    _ => runs.push((*column, *column)),
                }
            }
            runs
        };

        let reference = marks(&inked("00:00"));
        assert_eq!(
            reference.len(),
            5,
            "expected four digits and a colon, found {reference:?}"
        );
        for clock in ["07:59", "08:00", "11:11", "23:59", "10:38"] {
            let runs = marks(&inked(clock));
            assert_eq!(
                runs.len(),
                reference.len(),
                "the clock drew a different number of marks at {clock}: {runs:?}"
            );
            assert_eq!(
                runs[2], reference[2],
                "the colon moved at {clock}: {runs:?} against {reference:?}"
            );
        }
    }

    /// A rank is measured on the same fixed advance it is drawn on.
    ///
    /// Measured on the face's own spacing instead, the column sized for a
    /// proportional eleven is nearly twenty pixels narrower than the tabular
    /// one that gets drawn, and the rank backs out of its column into the
    /// title beside it. Only the real face can show that; the fallback is
    /// fixed pitch and the two measures agree there.
    #[test]
    fn a_rank_leaves_no_ink_in_the_column_the_title_was_given() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let _ = kobo_ui::install_typesetter(Box::new(fonts));

        let metrics = CLARA;
        let width = usize::try_from(metrics.width).expect("a positive panel width");
        let height = usize::try_from(metrics.height).expect("a positive panel height");
        let rows = (1..=11_u16)
            .map(|rank| {
                kobo_ui::Row::new(
                    kobo_ui::ActionId(u32::from(rank)),
                    "A headline of an ordinary length",
                    "",
                    kobo_ui::RowLead::Number(rank),
                )
            })
            .collect::<Vec<_>>();
        let screen = kobo_ui::Screen::new(
            1,
            vec![kobo_ui::Node::Rows {
                id: kobo_ui::NodeId(1),
                rows,
            }],
        );
        let chrome = kobo_ui::Chrome::default();
        let layout = screen.layout_with(&metrics, &chrome);
        let mut surface = kobo_ui::Surface::new(width, height);
        kobo_ui::render_all(&screen, &metrics, &chrome, &(), &mut surface, None);

        for node in &layout.nodes {
            let kobo_ui::LayoutKind::RowLead(kobo_ui::RowLead::Number(rank)) = node.kind else {
                continue;
            };
            let right = node.rect.x.saturating_add(node.rect.width);
            let top = usize::try_from(node.rect.y.max(0)).expect("a rank inside the panel");
            let bottom = usize::try_from(node.rect.y.saturating_add(node.rect.height).max(0))
                .expect("a rank inside the panel")
                .min(height);
            let from = usize::try_from(right.max(0))
                .expect("a right edge inside the panel")
                .min(width);
            // Only as far as the title's own column starts, so this measures
            // the rank and not the headline beside it.
            let until = from.saturating_add(4).min(width);
            for y in top..bottom {
                for x in from..until {
                    assert_eq!(
                        surface.pixels[y * width + x],
                        kobo_ui::tone::PAPER,
                        "rank {rank} drew ink at {x},{y}, past its column ending at {right}"
                    );
                }
            }
        }
    }

    /// A heading is heavier than the words under it, not merely larger.
    ///
    /// Weight is chosen by the size rather than asked for, so this is the only
    /// thing standing between "the bold cut is installed" and "the bold cut is
    /// used". It also holds the two cuts apart: were the fallback ever to hand
    /// back the regular face, the heading would weigh exactly what a label
    /// weighs and every screen would quietly flatten again.
    #[test]
    fn the_two_sizes_that_head_a_screen_are_set_in_the_heavier_cut() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let regular = Typeface::from_bytes(TEXT_FONT, "regular", CLARA).expect("regular");
        for size in [FontSize::Title, FontSize::Heading] {
            let (bold_width, _) = fonts.measure("Connections", size, Face::Text);
            let (plain_width, _) = regular.measure_run("Connections", size, Face::Text, None, None);
            assert!(
                bold_width > plain_width,
                "{size:?} was set no wider than the regular cut: {bold_width} against {plain_width}"
            );
        }
        // And the sizes read at are left alone. A body label set bold would be
        // a screen shouting every word of itself.
        for size in [FontSize::Caption, FontSize::Body] {
            let (through, _) = fonts.measure("Connections", size, Face::Text);
            let (plain, _) = regular.measure_run("Connections", size, Face::Text, None, None);
            assert_eq!(through, plain, "{size:?} was not set in the regular cut");
        }
    }

    #[test]
    fn a_missing_display_serif_cut_falls_back_without_loading_or_vendoring_one() {
        assert!(matches!(
            Typeface::discover_display_serif(CLARA, &[]),
            Err(Error::NoFontFound)
        ));
        // The complete system remains available after that absence; this is
        // the simulator path and is deliberately Atkinson, not a copied serif.
        let fonts = SystemFonts::discover(CLARA).expect("display fallback");
        assert!(fonts.measure("Folio", FontSize::Title, Face::Text).0 > 0);
    }

    #[test]
    fn legacy_screens_select_atkinson_display_metrics_inside_their_scope() {
        let fonts = SystemFonts::discover(CLARA).expect("fonts");
        let atkinson = Typeface::from_bytes(DISPLAY_FONT, "legacy", CLARA).expect("Atkinson");
        // Both inside the scope: the edition chooses the size as well as the
        // cut, and outside it a heading is the current edition's size.
        let (expected, measured) = kobo_ui::with_legacy_typography(true, || {
            (
                atkinson.measure_run("Existing app", FontSize::Heading, Face::Text, None, None),
                fonts.measure("Existing app", FontSize::Heading, Face::Text),
            )
        });
        assert_eq!(measured, expected);
        assert!(!kobo_ui::legacy_typography(), "the v11 selection leaked");
    }
}

#[cfg(test)]
mod numeral_tests {
    use super::numeral;

    /// The first and last rows with ink among the first `rows`.
    fn ink(width: u32, rows: usize, grey: &[u8]) -> (usize, usize) {
        let dark: Vec<usize> = grey
            .chunks_exact(width as usize)
            .take(rows)
            .enumerate()
            .filter(|(_, row)| row.iter().any(|pixel| *pixel < 128))
            .map(|(row, _)| row)
            .collect();
        (dark[0], dark[dark.len() - 1])
    }

    #[test]
    fn a_count_that_goes_up_stands_in_a_box_of_the_same_height() {
        let (width, height, grey) = numeral(0, 300, "rows", 40).expect("a zero");
        let (top, foot) = ink(width, 330, &grey);
        assert!((295..=305).contains(&(foot - top + 1)), "{top} to {foot}");
        for number in [1, 9, 10, 547, 9999] {
            let drawn = numeral(number, 300, "rows", 40).expect("a number");
            assert_eq!(drawn.1, height, "{number}");
            assert_eq!(drawn.2.len(), (drawn.0 * drawn.1) as usize);
        }
    }

    #[test]
    fn nothing_is_cut_at_the_edges_and_a_size_of_nothing_is_refused() {
        let (width, height, grey) = numeral(1234, 200, "page", 60).expect("a number");
        let width = width as usize;
        let paper = |pixel: &u8| *pixel > 200;
        assert!(grey.iter().step_by(width).all(paper));
        assert!(grey.iter().skip(width - 1).step_by(width).all(paper));
        assert!(grey.iter().skip((height as usize - 1) * width).all(paper));
        assert!(numeral(1, 0, "rows", 40).is_none());
        assert!(numeral(1, 40, "rows", 0).is_none());
    }
}

#[cfg(test)]
mod display_letter_tests {
    use super::{display_letter, Font, FontSettings, DISPLAY_FONT};

    #[test]
    fn a_display_letter_stands_as_tall_as_asked_in_a_box_every_letter_shares() {
        let (width, height, grey) = display_letter('H', 400).expect("a capital");
        assert_eq!((width, height), (450, 600));
        let rows_with_ink = (0..height as usize)
            .filter(|row| {
                grey[row * width as usize..(row + 1) * width as usize]
                    .iter()
                    .any(|pixel| *pixel < 128)
            })
            .count();
        assert!(
            (390..=410).contains(&rows_with_ink),
            "{rows_with_ink} rows of ink"
        );
        let (other_width, other_height, _) = display_letter('I', 400).expect("a capital");
        assert_eq!((other_width, other_height), (width, height));
        let (_, _, blank) = display_letter(' ', 400).expect("a space");
        assert!(blank.iter().all(|pixel| *pixel == 255));
        assert!(display_letter('A', 0).is_none());
    }

    /// The face's widest capitals are wider than the box the others share.
    #[test]
    fn a_wide_display_letter_keeps_both_its_edges() {
        let font = Font::from_bytes(DISPLAY_FONT, FontSettings::default()).expect("the face");
        let capitals = u16::try_from(font.metrics('H', 1000.0).height).expect("a height");
        let pixels = 400.0 * 1000.0 / f32::from(capitals);
        for letter in 'A'..='Z' {
            let (width, _, grey) = display_letter(letter, 400).expect("a capital");
            let (_, coverage) = font.rasterize(letter, pixels);
            let drawn: usize = grey.iter().map(|pixel| usize::from(255 - pixel)).sum();
            let whole: usize = coverage.iter().map(|ink| usize::from(*ink)).sum();
            assert!(width >= 450, "{letter} is in a narrower box than the rest");
            assert_eq!(drawn, whole, "part of {letter} has been cut off");
        }
        let (width, _, _) = display_letter('W', 400).expect("a capital");
        assert!(width > 500, "a W {width} pixels wide has been cut");
    }
}

#[test]
fn browser_han_face_covers_common_chinese_and_japanese_text() {
    enable_every_script();
    for ch in "中文更新日本語あア。".chars() {
        assert!(han_glyph(ch, kobo_ui::CLARA_BW_METRICS).is_some(), "{ch}");
    }
    assert!(han_glyph('A', kobo_ui::CLARA_BW_METRICS).is_none());
    // Literary kanji outside the primary JIS X 0208 first-level subset.
    for ch in "溷璆".chars() {
        assert!(world::find(ch).is_some(), "{ch}");
    }
}

#[test]
fn a_publishers_latin_subset_keeps_japanese_text_and_readings_visible() {
    enable_every_script();
    let font = BookFont::from_bytes(SERIF_FONT, "subset.ttf", kobo_ui::CLARA_BW_METRICS).unwrap();
    for (sample, size) in [("山路", FontSize::Body), ("やまみち", FontSize::Caption)] {
        for ch in sample.chars() {
            assert!(!font.face.has(ch));
            assert!(font.has_glyph(ch, Face::Reading));
            let mut ink = false;
            font.draw(
                ch.encode_utf8(&mut [0; 4]),
                0,
                0,
                size,
                Face::Reading,
                &mut |_, _, a| ink |= a > 0,
            );
            assert!(ink, "{ch}");
        }
    }
}
