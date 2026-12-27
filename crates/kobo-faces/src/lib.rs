//! The font files that come with Cobalt, each of them once.
//!
//! The toolkit and the painter of web pages use the same files. Where each took
//! them in by itself, a program that has both carried every font twice.
//!
//! The bytes are a static of their own, not only the reference to them: where
//! a constant or another static has such a reference, the compiler looks
//! through it, and each crate got a copy of what it leads to.

pub mod brotli;
pub mod woff;

macro_rules! faces {
    ($($name:ident = $file:literal,)*) => {
        $(pub static $name: &[u8] = {
            static FILE: [u8; include_bytes!(concat!("../../kobo-text/fonts/", $file)).len()] =
                *include_bytes!(concat!("../../kobo-text/fonts/", $file));
            &FILE
        };)*
    };
}
faces! {
    ATKINSON_HYPERLEGIBLE_BOLD = "AtkinsonHyperlegible-Bold.ttf",
    ATKINSON_HYPERLEGIBLE_REGULAR = "AtkinsonHyperlegible-Regular.ttf",
    COBALT_HAN_REGULAR = "CobaltHan-Regular.ttf",
    COBALT_HEADPHONES = "CobaltHeadphones.ttf",
    DEJA_VU_SANS_MONO = "DejaVuSansMono.ttf",
    DEJA_VU_SANS_MONO_BOLD = "DejaVuSansMono-Bold.ttf",
    KOBO_PAGE_ARABIC = "KoboPage-arabic.ttf",
    KOBO_PAGE_ARABIC_BOLD = "KoboPage-arabic-bold.ttf",
    KOBO_PAGE_CYRILLIC_BOLD = "KoboPage-cyrillic-bold.ttf",
    KOBO_PAGE_CYRILLIC_BOLDITALIC = "KoboPage-cyrillic-bolditalic.ttf",
    KOBO_PAGE_CYRILLIC_ITALIC = "KoboPage-cyrillic-italic.ttf",
    KOBO_PAGE_DEVANAGARI_BOLD = "KoboPage-devanagari-bold.ttf",
    KOBO_PAGE_HEBREW = "KoboPage-hebrew.ttf",
    KOBO_PAGE_HEBREW_BOLD = "KoboPage-hebrew-bold.ttf",
    LITERATA_ITALIC = "Literata-Italic.ttf",
    LITERATA_REGULAR = "Literata-Regular.ttf",
    LITERATA_SEMI_BOLD = "Literata-SemiBold.ttf",
    NOTO_SANS_BENGALI_REGULAR = "indic/NotoSansBengali-Regular.ttf",
    NOTO_SANS_CYRILLIC = "NotoSans-Cyrillic.ttf",
    NOTO_SANS_DEVANAGARI = "NotoSansDevanagari.ttf",
    NOTO_SANS_GUJARATI_REGULAR = "indic/NotoSansGujarati-Regular.ttf",
    NOTO_SANS_GURMUKHI_REGULAR = "indic/NotoSansGurmukhi-Regular.ttf",
    NOTO_SANS_KANNADA_REGULAR = "indic/NotoSansKannada-Regular.ttf",
    NOTO_SANS_MALAYALAM_REGULAR = "indic/NotoSansMalayalam-Regular.ttf",
    NOTO_SANS_TAMIL_REGULAR = "indic/NotoSansTamil-Regular.ttf",
    NOTO_SANS_TELUGU_REGULAR = "indic/NotoSansTelugu-Regular.ttf",
}
/// Faces for emoji, signs and the scripts that few pages need, in the packed
/// form of the web (WOFF 2). They are unpacked when a page first has a letter
/// of theirs; `NOTO-SUBSETS.md` beside them says what is in each.
pub mod packed {
    faces! {
        EMOJI = "world/CobaltEmoji.woff2",
        ETHIOPIC = "world/CobaltEthiopic.woff2",
        HANGUL = "world/CobaltHangul.woff2",
        HANZI = "world/CobaltHanzi.woff2",
        KHMER = "world/CobaltKhmer.woff2",
        MATHS = "world/CobaltMaths.woff2",
        MYANMAR = "world/CobaltMyanmar.woff2",
        ODIA = "world/CobaltOdia.woff2",
        SIGNS = "world/CobaltSigns.woff2",
        SINHALA = "world/CobaltSinhala.woff2",
        SYRIAC = "world/CobaltSyriac.woff2",
        TEXT = "world/CobaltText.woff2",
        THAI = "world/CobaltThai.woff2",
        TIBETAN = "world/CobaltTibetan.woff2",
    }
    use std::sync::{Mutex, PoisonError};

    /// No file of ours is larger once it is unpacked.
    const MOST: usize = 4 << 20;

    /// The plain form of one of these files, or `None` if it is not one of
    /// ours. It is unpacked once in a program and stays, whoever asks: a page
    /// with one picture mostly has many, and so has the next page. All of them
    /// together take 7 MB, and hardly anybody needs more than two.
    pub fn open(file: &'static [u8]) -> Option<&'static [u8]> {
        // By where they are and not by what is in them, which would be read
        // to its end each time. A list of all files is what this cannot have:
        // a program carries every file that is in a list it looks at.
        static UNPACKED: Mutex<Vec<(usize, &'static [u8])>> = Mutex::new(Vec::new());
        let mut unpacked = UNPACKED.lock().unwrap_or_else(PoisonError::into_inner);
        let place = file.as_ptr() as usize;
        if let Some(&(_, plain)) = unpacked.iter().find(|(at, _)| *at == place) {
            return Some(plain);
        }
        let plain: &'static [u8] = Vec::leak(crate::woff::open(file, MOST)?);
        unpacked.push((place, plain));
        Some(plain)
    }
}
