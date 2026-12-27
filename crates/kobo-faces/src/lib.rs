//! The font files that come with Cobalt, each of them once.
//!
//! The toolkit and the painter of web pages use the same files. Where each took
//! them in by itself, a program that has both carried every font twice. They
//! are statics and not constants, since every part of a program that uses a
//! constant may get a copy of its own.

macro_rules! faces {
    ($($name:ident = $file:literal,)*) => {
        $(pub static $name: &[u8] = include_bytes!(concat!("../../kobo-text/fonts/", $file));)*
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
}
