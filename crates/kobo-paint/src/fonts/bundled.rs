//! The faces that come with Browse.

use super::matching::{Request, Slope, Span};
use super::woff;
use kobo_faces::packed;
use kobo_flow::clusters::is_emoji;
use std::sync::OnceLock;

/// One file and what it is good for.
pub struct Bundled {
    pub bytes: &'static [u8],
    pub weight: f32,
    pub italic: bool,
}
impl Bundled {
    /// It has to be unpacked before anything can be read from it.
    pub fn is_packed(&self) -> bool {
        self.bytes.starts_with(b"wOF2")
    }
}
const fn face(bytes: &'static [u8], weight: f32, italic: bool) -> Bundled {
    Bundled {
        bytes,
        weight,
        italic,
    }
}
macro_rules! sans {
    ($name:literal) => {
        include_bytes!(concat!("../../fonts/LiberationSans-", $name, ".ttf"))
    };
}

/// All files, by the number that [`Family`] and [`FALLBACK`] know them by.
pub static FILES: [Bundled; 21] = [
    face(sans!("Regular"), 400.0, false),
    face(sans!("Italic"), 400.0, true),
    face(sans!("Bold"), 700.0, false),
    face(sans!("BoldItalic"), 700.0, true),
    face(kobo_faces::LITERATA_REGULAR, 400.0, false),
    face(kobo_faces::LITERATA_ITALIC, 400.0, true),
    face(kobo_faces::LITERATA_SEMI_BOLD, 600.0, false),
    face(kobo_faces::DEJA_VU_SANS_MONO, 400.0, false),
    face(kobo_faces::DEJA_VU_SANS_MONO_BOLD, 700.0, false),
    face(kobo_faces::KOBO_PAGE_ARABIC, 400.0, false),
    face(kobo_faces::KOBO_PAGE_ARABIC_BOLD, 700.0, false),
    face(kobo_faces::KOBO_PAGE_HEBREW, 400.0, false),
    face(kobo_faces::KOBO_PAGE_HEBREW_BOLD, 700.0, false),
    face(kobo_faces::NOTO_SANS_DEVANAGARI, 400.0, false),
    face(kobo_faces::KOBO_PAGE_DEVANAGARI_BOLD, 700.0, false),
    face(kobo_faces::NOTO_SANS_BENGALI_REGULAR, 400.0, false),
    face(kobo_faces::NOTO_SANS_GURMUKHI_REGULAR, 400.0, false),
    face(kobo_faces::NOTO_SANS_GUJARATI_REGULAR, 400.0, false),
    face(kobo_faces::NOTO_SANS_TAMIL_REGULAR, 400.0, false),
    face(kobo_faces::NOTO_SANS_TELUGU_REGULAR, 400.0, false),
    face(kobo_faces::NOTO_SANS_KANNADA_REGULAR, 400.0, false),
];
/// Those that come last, as they are looked at only for their own letters.
pub static LATE: [Bundled; 16] = [
    face(kobo_faces::NOTO_SANS_MALAYALAM_REGULAR, 400.0, false),
    face(kobo_faces::COBALT_HAN_REGULAR, 400.0, false),
    face(packed::TEXT, 400.0, false),
    face(packed::HANGUL, 400.0, false),
    face(packed::HANZI, 400.0, false),
    face(packed::THAI, 400.0, false),
    face(packed::KHMER, 400.0, false),
    face(packed::MYANMAR, 400.0, false),
    face(packed::SINHALA, 400.0, false),
    face(packed::ODIA, 400.0, false),
    face(packed::ETHIOPIC, 400.0, false),
    face(packed::TIBETAN, 400.0, false),
    face(packed::SYRIAC, 400.0, false),
    face(packed::MATHS, 400.0, false),
    face(packed::SIGNS, 400.0, false),
    face(packed::EMOJI, 400.0, false),
];
/// The one with the pictures.
pub const EMOJI: usize = COUNT - 1;
/// How large its letters are drawn, so that each is as wide as it is high.
pub const PICTURES: f32 = 2048.0 / 2600.0;
pub fn file(n: usize) -> &'static Bundled {
    if n >= COUNT {
        return super::formula::file(n);
    }
    FILES.get(n).unwrap_or_else(|| &LATE[n - FILES.len()])
}
/// The bytes of a file as they are read. One that is packed is unpacked once
/// and stays: a page that has one picture mostly has many, and so has the next
/// page. All of them together take 7 MB, and hardly anybody needs more than two.
pub fn bytes(n: usize) -> &'static [u8] {
    static UNPACKED: [OnceLock<Vec<u8>>; COUNT] = [const { OnceLock::new() }; COUNT];
    let file = file(n);
    if !file.is_packed() {
        return file.bytes;
    }
    UNPACKED[n].get_or_init(|| woff::open(file.bytes, MOST).expect("it was packed by us"))
}
/// No file of ours is larger once it is unpacked.
const MOST: usize = 4 << 20;
pub const COUNT: usize = FILES.len() + LATE.len();

pub static SANS: &[usize] = &[0, 1, 2, 3];
pub static SERIF: &[usize] = &[4, 5, 6];
pub static MONO: &[usize] = &[7, 8];

/// Where to look for a letter that no face of the style has: the letters each
/// family is there for, and its files. The order counts where two have one.
pub static FALLBACK: &[(&[Span], &[usize])] = &[
    (&[(0x20, 0x4ff), (0x1e00, 0x2070), (0x20a0, 0x22ff)], SANS),
    (
        &[
            (0x600, 0x6ff),
            (0x750, 0x77f),
            (0x8a0, 0x8ff),
            (0xfb50, 0xfdff),
            (0xfe70, 0xfeff),
        ],
        &[9, 10],
    ),
    (&[(0x590, 0x5ff), (0xfb1d, 0xfb4f)], &[11, 12]),
    (&[(0x900, 0x97f), (0xa8e0, 0xa8ff)], &[13, 14]),
    (&[(0x980, 0x9ff)], &[15]),
    (&[(0xa00, 0xa7f)], &[16]),
    (&[(0xa80, 0xaff)], &[17]),
    (&[(0xb80, 0xbff)], &[18]),
    (&[(0xc00, 0xc7f)], &[19]),
    (&[(0xc80, 0xcff)], &[20]),
    (&[(0xd00, 0xd7f)], &[21]),
    (
        &[(0x3000, 0x30ff), (0x4e00, 0x9fff), (0xff01, 0xffee)],
        &[22],
    ),
    // Signs that are common only where the traditional ones are written, and
    // units in one square.
    (
        &[
            (0x3100, 0x312f),
            (0x31a0, 0x31bf),
            (0x3200, 0x33ff),
            (0x4e00, 0x9fff),
            (0xfe10, 0xfe4f),
        ],
        &[25],
    ),
    (
        &[
            (0x1100, 0x11ff),
            (0x3130, 0x318f),
            (0x3200, 0x327f),
            (0xac00, 0xd7a3),
        ],
        &[24],
    ),
    // Letters of Europe that few languages have, the marks that go on any
    // letter, and the letters they go on.
    (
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
        &[23],
    ),
    (&[(0xe00, 0xe7f)], &[26]),
    (&[(0x1780, 0x17ff), (0x19e0, 0x19ff)], &[27]),
    (
        &[(0x1000, 0x109f), (0xa9e0, 0xa9ff), (0xaa60, 0xaa7f)],
        &[28],
    ),
    (&[(0xd80, 0xdff), (0x111e0, 0x111ff)], &[29]),
    (&[(0xb00, 0xb7f)], &[30]),
    (
        &[(0x1200, 0x139f), (0x2d80, 0x2ddf), (0xab00, 0xab2f)],
        &[31],
    ),
    (&[(0xf00, 0xfff)], &[32]),
    (&[(0x700, 0x74f), (0x860, 0x86f)], &[33]),
    (&[(0x1d400, 0x1d7ff)], &[34]),
    // Arrows, boxes, signs and letters of other languages.
    (&[(0x20, 0xffff), (0x1d400, 0x1d7ff)], MONO),
    // From here on a sign that is drawn here goes first; see `signs`.
    (
        &[(0x2070, 0x23ff), (0x25a0, 0x25ff), (0x27c0, 0x2bff)],
        &[34],
    ),
    (
        &[(0x2190, 0x2bff), (0x4dc0, 0x4dff), (0x1f000, 0x1faff)],
        &[35],
    ),
    (&[(0x203c, 0x3299), (0x1f000, 0x1faff)], &[EMOJI]),
];
/// The first of those that come after what is drawn here.
pub const AFTER_SIGNS: usize = 25;

/// A family that pages ask for by its name, and what stands for it here.
pub struct Family {
    pub files: &'static [usize],
    /// How large the letters are drawn, so that lines hold as much text as
    /// they do elsewhere.
    pub scale: f32,
    /// Room behind each letter in units of the em, for families that are wide
    /// without being high.
    pub apart: f32,
    /// Above the line, below it and between two of them, where that is not up
    /// to the files.
    pub height: Option<[f32; 3]>,
    /// Lines of the oldest families are higher than their files say.
    pub is_raised: bool,
    /// No computer has it by itself, or not every one. Another family that the
    /// page names is nearer to what its author saw.
    pub is_rare: bool,
}
/// A family for the text of a language, where the names that are no family of
/// their own stand for another one there. `None` where nothing is different.
/// An empty name is what text is in when nothing is said.
pub fn family_in(language: &str, name: &str) -> Option<Family> {
    let is = |files, scale, apart, height| Family {
        files,
        scale,
        apart,
        height: Some(height),
        is_raised: false,
        is_rare: false,
    };
    Some(match (language, name) {
        ("ja", "sans-serif" | "") => is(SANS, 1.04, 0.0421, KANA),
        ("ja", "serif") => is(SERIF, 0.95, 0.0377, KANA),
        ("zh", "sans-serif" | "cursive" | "") => is(SANS, 1.0, 0.0317, HAN),
        ("zh", "serif") => is(SERIF, NARROW, 0.0, HAN),
        ("ko", "sans-serif" | "") => is(SANS, 0.95, 0.0, HANGUL),
        ("ko", "serif") => is(SERIF, 0.95, 0.0259, [0.87, 0.32, 0.0]),
        ("hi", "sans-serif") => is(SANS, 1.0, 0.0082, [1.05, 0.35, 0.1]),
        ("hi", "serif" | "") => is(SERIF, 0.905, 0.0, [0.925, 0.685, 0.0]),
        ("ur", "sans-serif" | "serif" | "") => is(SERIF, 0.895, 0.0, [1.905, 0.595, 0.0]),
        _ => return None,
    })
}

/// The families of a name in small letters.
pub fn family(name: &str) -> Option<Family> {
    let is = |files, scale, a, d, g| Family {
        files,
        scale,
        apart: 0.0,
        height: Some([a, d, g]),
        is_raised: false,
        is_rare: false,
    };
    let wide = |scale, apart, height| Family {
        files: SANS,
        scale,
        apart,
        height: Some(height),
        is_raised: false,
        is_rare: false,
    };
    let own = |files| Family {
        files,
        scale: 1.0,
        apart: 0.0,
        height: None,
        is_raised: false,
        is_rare: false,
    };
    let rare = |files, scale| Family {
        files,
        scale,
        apart: 0.0,
        height: None,
        is_raised: false,
        is_rare: true,
    };
    Some(match name {
        "arial" => own(SANS),
        "sans-serif" | "helvetica" => Family {
            is_raised: true,
            ..is(SANS, 1.0, 0.77, 0.23, 0.0)
        },
        "helvetica neue" => wide(1.0, 0.0044, [0.952, 0.213, 0.028]),
        "system-ui" | "blinkmacsystemfont" => wide(1.0, 0.0081, [0.9668, 0.2109375, 0.0]),
        "lucida grande" => wide(1.03, 0.0317, [0.9668, 0.2109375, 0.0]),
        "verdana" => wide(1.03, 0.053, [1.00537, 0.21, 0.0]),
        "geneva" => wide(1.03, 0.0308, [1.0, 0.25, 0.0835]),
        "tahoma" => is(SANS, 1.007, 1.00049, 0.20654, 0.0),
        "trebuchet ms" => is(SANS, 1.026, 0.939, 0.22217, 0.0),
        "avenir" | "avenir next" => is(SANS, 0.98, 1.0, 0.366, 0.0),
        "optima" => is(SANS, 0.95, 0.919, 0.268, 0.025),
        "futura" => is(SANS, 1.0, 1.039, 0.26, 0.0295),
        "gill sans" => is(SANS, 0.92, 0.918, 0.23, 0.0),
        "seravek" => is(SANS, 0.95, 0.925, 0.302, 0.0),
        "comic sans ms" => is(SANS, 1.05, 1.102, 0.292, 0.0),
        "pt sans" => is(SANS, 0.97, 0.9, 0.276, 0.119),
        "literata" => own(SERIF),
        "serif" | "ui-serif" | "times" => USUAL,
        "times new roman" => is(SERIF, NARROW, 0.89111, 0.21631, 0.04248),
        // The same letters under other names, which few computers have: where a
        // list goes on, it is the next name that its author saw.
        "tinos" | "liberation serif" => Family {
            is_rare: true,
            ..is(SERIF, NARROW, 0.89111, 0.21631, 0.04248)
        },
        "arimo" | "liberation sans" => rare(SANS, 1.0),
        "dejavu sans mono" => rare(MONO, 1.0),
        "cousine" | "liberation mono" => Family {
            is_rare: true,
            ..is(MONO, 1.0, 0.83252, 0.30029, 0.0)
        },
        "georgia" => is(SERIF, 0.935, 0.917, 0.21924, 0.0),
        "palatino" => is(SERIF, 0.941, 0.82275, 0.27734, 0.0),
        "charter" => is(SERIF, 0.929, 0.98, 0.24023, 0.0),
        "baskerville" => is(SERIF, NARROW, 0.89795, 0.24609, 0.0),
        "iowan old style" => is(SERIF, 0.949, 1.03613, 0.3291, 0.0),
        "hoefler text" => is(SERIF, 0.87, 0.721, 0.279, 0.0),
        "didot" => is(SERIF, 0.9, 0.941, 0.299, 0.024),
        "rockwell" => is(SERIF, 1.02, 0.679, 0.321, 0.2),
        "pt serif" => is(SERIF, 0.95, 1.018, 0.276, 0.0),
        "cursive" => is(SERIF, NARROW, 1.11768, 0.46484, 0.0),
        "fantasy" => is(SERIF, NARROW, 0.93994, 0.603, 0.0),
        "monospace" | "menlo" => own(MONO),
        "courier" => Family {
            is_raised: true,
            ..is(MONO, 1.0, 0.7539, 0.2461, 0.0)
        },
        "courier new" => is(MONO, 1.0, 0.83252, 0.30029, 0.0),
        "monaco" => is(MONO, 1.0, 1.0, 0.25, 0.0835),
        "andale mono" => is(MONO, 1.0, 0.90723, 0.21777, 0.0),
        "-apple-system" | "ui-sans-serif" | "ui-rounded" | "san francisco" | "sf pro text"
        | "sf pro display" | "segoe ui" | "roboto" | "noto sans" | "open sans" | "ubuntu"
        | "cantarell" | "oxygen" | "oxygen-sans" | "fira sans" | "droid sans" | "calibri"
        | "math" | "emoji" | "fangsong" => rare(SANS, 1.0),
        "cambria" | "palatino linotype" | "book antiqua" | "noto serif" => rare(SERIF, 0.95),
        "garamond" => rare(SERIF, NARROW),
        "ui-monospace" | "consolas" | "sfmono-regular" | "sf mono" | "lucida console"
        | "roboto mono" => rare(MONO, 1.0),
        "hiragino sans"
        | "hiragino kaku gothic pron"
        | "hiragino kaku gothic pro"
        | "hiragino sans gb"
        | "hiragino maru gothic pron" => is(SANS, 1.0, KANA[0], KANA[1], KANA[2]),
        "hiragino mincho pron" | "hiragino mincho pro" | "yumincho" => {
            is(SERIF, NARROW, KANA[0], KANA[1], KANA[2])
        }
        "pingfang sc" | "pingfang tc" | "pingfang hk" => is(SANS, 1.0, HAN[0], HAN[1], HAN[2]),
        "songti sc" | "songti tc" => is(SERIF, NARROW, HAN[0], HAN[1], HAN[2]),
        "apple sd gothic neo" => is(SANS, 1.0, 0.9, 0.3, 0.0),
        "noto sans arabic" => own(&[9, 10]),
        "noto sans hebrew" => own(&[11, 12]),
        "noto sans devanagari" => own(&[13, 14]),
        "noto sans bengali" => own(&[15]),
        "noto sans gurmukhi" => own(&[16]),
        "noto sans gujarati" => own(&[17]),
        "noto sans tamil" => own(&[18]),
        "noto sans telugu" => own(&[19]),
        "noto sans kannada" => own(&[20]),
        "noto sans malayalam" => own(&[21]),
        "noto sans sc" | "noto sans jp" | "noto sans cjk sc" | "noto sans cjk jp" => own(&[22]),
        _ => return None,
    })
}
/// Bold and slanted letters are wider or narrower beside the upright ones than
/// those that stand for them here: how much more room is behind each letter
/// when text is bold and when it is slanted, in units of the em.
const STYLES: &[(&str, f32, f32)] = &[
    ("serif", 0.0086, 0.0234),
    ("ui-serif", 0.0086, 0.0234),
    ("times", 0.0086, 0.0234),
    ("times new roman", 0.0086, 0.0234),
    ("tinos", 0.0086, 0.0234),
    ("liberation serif", 0.0086, 0.0234),
    ("georgia", 0.0542, 0.034),
    ("palatino", -0.0036, -0.0146),
    ("charter", 0.0112, 0.0088),
    ("baskerville", 0.0532, -0.0387),
    ("iowan old style", 0.0167, -0.0326),
    ("helvetica neue", -0.0052, -0.0028),
    ("system-ui", -0.0037, 0.0012),
    ("blinkmacsystemfont", -0.0037, 0.0012),
    ("lucida grande", -0.005, 0.0),
    ("verdana", 0.024, 0.0014),
    ("geneva", -0.0352, 0.0),
    ("tahoma", 0.0266, 0.0),
    ("trebuchet ms", -0.0143, 0.0046),
];
pub fn room_in_style(name: &str, is_bold: bool, is_slanted: bool) -> f32 {
    let found = STYLES.iter().find(|s| s.0 == name);
    found.map_or(0.0, |&(_, bold, slanted)| {
        f32::from(is_bold) * bold + f32::from(is_slanted) * slanted
    })
}
/// Above the line, below it and between two of them in styles where that is not
/// as in the upright one: when text is bold, slanted, and both.
type InStyles = (&'static str, [[f32; 3]; 3]);
const HEIGHTS: &[InStyles] = &[
    (
        "helvetica neue",
        [
            [0.975, 0.217, 0.029],
            [0.957, 0.213, 0.028],
            [0.975, 0.217, 0.029],
        ],
    ),
    (
        "baskerville",
        [[0.896, 0.255, 0.0], [0.881, 0.246, 0.0], [0.88, 0.25, 0.0]],
    ),
    (
        "gill sans",
        [[0.923, 0.235, 0.0], [0.909, 0.23, 0.0], [0.921, 0.235, 0.0]],
    ),
    (
        "didot",
        [
            [0.969, 0.294, 0.026],
            [0.942, 0.29, 0.025],
            [0.942, 0.29, 0.025],
        ],
    ),
];
pub fn height_in_style(name: &str, is_bold: bool, is_slanted: bool) -> Option<[f32; 3]> {
    let all = &HEIGHTS.iter().find(|h| h.0 == name)?.1;
    match (is_bold, is_slanted) {
        (false, false) => None,
        (true, false) => Some(all[0]),
        (false, true) => Some(all[1]),
        (true, true) => Some(all[2]),
    }
}
/// The scale at which the letters for reading fill as much of a line as those
/// that text is in elsewhere when nothing is said.
const NARROW: f32 = 0.853;
/// What a page is written in when it does not say.
pub const USUAL: Family = Family {
    files: SERIF,
    scale: NARROW,
    apart: 0.0,
    height: Some([0.75, 0.25, 0.0]),
    is_raised: true,
    is_rare: false,
};

/// The best of some files for a style.
pub fn best(files: &[usize], wanted: &Request) -> usize {
    let of = |&n: &usize| {
        let f = file(n);
        let slope = if f.italic {
            Slope::Italic
        } else {
            Slope::Normal
        };
        wanted.distance((100.0, 100.0), slope, (f.weight, f.weight))
    };
    let first = files[0];
    files
        .iter()
        .copied()
        .fold(first, |a, b| if of(&b) < of(&a) { b } else { a })
}

/// Above and below the line and between two of them, for the faces that letters
/// of other languages come from elsewhere when the page names none.
pub fn height_of(c: char, language: &str) -> Option<[f32; 3]> {
    let n = u32::from(c);
    // The same signs come from a face of the language.
    let is_han = matches!(n, 0x2e80..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef);
    if is_han && language == "ja" {
        return Some(KANA);
    }
    if is_han && language == "ko" {
        return Some(HANGUL);
    }
    Some(match n {
        0x590..=0x5ff | 0xfb1d..=0xfb4f => [0.967, 0.2105, 0.0],
        0x600..=0x6ff | 0x750..=0x77f | 0x8a0..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfefe => {
            [0.8951, 0.3309, 0.1356]
        }
        0x900..=0x9ff | 0xc00..=0xc7f => [1.05, 0.35, 0.1],
        0xa00..=0xa7f => [1.13, 0.532, 0.0],
        0xa80..=0xaff => [1.05, 0.45, 0.0],
        0xb80..=0xbff => [0.7568, 0.3501, -0.1025],
        0xc80..=0xcff => [0.809, 0.54, 0.0],
        0xd00..=0xd7f => [0.8125, 0.375, 0.1172],
        0xb00..=0xb7f => [0.9, 0.485, 0.0],
        0xd80..=0xdff => [1.085, 0.38, 0.0],
        0xe00..=0xe7f => [1.0816, 0.2281, 0.0668],
        0xe80..=0xeff | 0xfe0f..=0xfe0f => PICTURE,
        0xf00..=0xfff => [1.05, 0.625, 0.0],
        0x1000..=0x109f => [1.325, 0.86, 0.0],
        0x1200..=0x139f => [0.98, 0.23, 0.0],
        0x1780..=0x17ff => [1.21, 0.775, 0.0],
        0x700..=0x74f => [0.925, 0.485, 0.0],
        0x1100..=0x11ff | 0xac00..=0xd7a3 | 0x3130..=0x318f => HANGUL,
        0x3040..=0x30ff => KANA,
        0x2e80..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef | 0x2_0000..=0x3_ffff => HAN,
        _ if is_emoji(c) => PICTURE,
        _ => return None,
    })
}
/// The same for signs, which come from the faces of East Asia where no family
/// that the page names has them.
pub fn height_of_sign(c: char, in_interface: bool) -> Option<[f32; 3]> {
    const ALWAYS: &str = "⇐⇒⇔◯☞☜☎☀☁☂☃";
    const MOSTLY: &str = "↗↙★☆△▽◀⚠";
    match in_interface {
        true => ALWAYS.contains(c).then_some(HAN),
        false => {
            let is_there = ALWAYS.contains(c) || MOSTLY.contains(c);
            let is_number = matches!(c, '①'..='⑳');
            (is_there || is_number).then_some(KANA)
        }
    }
}
const PICTURE: [f32; 3] = [1.0, 0.315, 0.0];
const HANGUL: [f32; 3] = [0.9, 0.3, 0.0];
const KANA: [f32; 3] = [0.88, 0.12, 0.5];
const HAN: [f32; 3] = [1.06, 0.34, 0.0];

/// How wide the box is that stands for a letter which no face has, in units of
/// the em: as wide as such letters are elsewhere, so that lines end alike.
pub fn box_width(c: char) -> Option<f32> {
    Some(match u32::from(c) {
        0x531..=0x58f => 0.65,
        0x700..=0x74f => 0.7,
        0x780..=0x7bf => 0.53,
        0x7c0..=0x7ff => 0.5,
        0xb00..=0xb7f => 0.63,
        0xd80..=0xdff => 0.6,
        0xe00..=0xeff => 0.6,
        0xf00..=0xfff => 0.55,
        0x1000..=0x109f => 0.8,
        0x10a0..=0x10ff => 0.52,
        0x1100..=0x11ff | 0xac00..=0xd7a3 | 0x3130..=0x318f => 0.87,
        0x1200..=0x139f => 0.63,
        0x13a0..=0x13ff => 0.73,
        0x1400..=0x167f => 0.79,
        0x1780..=0x17ff => 0.6,
        0x1800..=0x18af => 0.6,
        // Spaces are as wide as their names say.
        0x2000 | 0x2002 => 0.5,
        0x2001 | 0x2003 => 1.0,
        0x2004 => 1.0 / 3.0,
        0x2005 => 0.25,
        0x2006 => 1.0 / 6.0,
        0x2007 => 0.556,
        0x2008 => 0.278,
        0x2009 | 0x202f => 0.2,
        0x200a => 1.0 / 12.0,
        0x205f => 4.0 / 18.0,
        0x2800..=0x28ff => 0.68,
        0x2600..=0x27bf | 0x2b00..=0x2bff | 0x1_f000..=0x1_faff => 1.0,
        0x2e80..=0x4dbf | 0x4e00..=0xa4cf | 0xf900..=0xfaff | 0xff00..=0xffef => 1.0,
        0x2_0000..=0x3_ffff => 1.0,
        _ => return None,
    })
}
