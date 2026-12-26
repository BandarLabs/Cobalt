//! The engravings, etchings, woodcuts and lithographs of the daily print.
//!
//! All were chosen by eye for a page of ink: black line on a light sheet, and
//! taller than they are wide, so that they fill a sleeping reader. The labels
//! are from The Metropolitan Museum of Art's open access records, which it
//! gives away under Creative Commons Zero.

use kobo_image::Picture;

const PRINTS: &str = include_str!("prints.txt");
/// The width and height no reader's print is larger than.
const LARGEST: (u16, u16) = (1_404, 1_520);
/// The most pixels an original may have. The museum's are some eleven million.
const MAX_AREA: u32 = 40_000_000;
/// The paper is drawn a shade under white at most, so that the last of its
/// grain is not turned to specks.
const SHEET: u32 = 250;

#[derive(Clone, Copy, Debug)]
pub struct Print {
    /// The museum's own number for it.
    pub id: u32,
    pub title: &'static str,
    pub artist: &'static str,
    pub date: &'static str,
    pub technique: &'static str,
}

impl Print {
    fn read(line: &'static str) -> Option<Self> {
        let mut parts = line.split('|');
        let mut next = || parts.next();
        Some(Self {
            id: next()?.parse().ok()?,
            title: next()?,
            artist: next()?,
            date: next()?,
            technique: next()?,
        })
    }
}

/// The print for a day. The list goes by artist, so it is stepped through in
/// strides, which reach every print once before any comes back.
pub fn on(day: usize) -> Print {
    const STRIDE: usize = 41;
    let count = PRINTS.lines().count();
    PRINTS
        .lines()
        .nth(day % count * STRIDE % count)
        .and_then(Print::read)
        .expect("every line of the list is a print, which a test checks")
}

/// A photograph of a print as it is hung: at most the size of a panel, with
/// the sheet brought up to white and the darkest ink down to black. The museum
/// photographs old paper as it is, a middling grey, which would leave half of
/// a panel's sixteen greys unused.
pub fn hung(bytes: &[u8]) -> Option<Vec<u8>> {
    let photograph = match reduced(bytes) {
        Some(picture) => picture,
        None => kobo_image::decode(bytes).ok()?,
    };
    let sheet = photograph
        .fit(u32::from(LARGEST.0), u32::from(LARGEST.1))
        .ok()?;
    let table = tones(sheet.grey());
    let (width, height) = (sheet.width(), sheet.height());
    let mut grey = sheet.into_grey();
    for value in &mut grey {
        *value = table[usize::from(*value)];
    }
    kobo_image::encode_png_grey(width, height, &grey).ok()
}

/// The photograph read at a half or a quarter of its size. Whole, the larger
/// ones have more pixels than a reader can hold.
fn reduced(bytes: &[u8]) -> Option<Picture> {
    if !bytes.starts_with(&[255, 216]) || !kobo_image::stands_upright(bytes) {
        return None;
    }
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(16 * 1024 * 1024);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    if info.coding_process != jpeg_decoder::CodingProcess::DctSequential
        || u32::from(info.width) * u32::from(info.height) > MAX_AREA
    {
        return None;
    }
    let (width, height) = decoder.scale(LARGEST.0, LARGEST.1).ok()?;
    let pixels = decoder.decode().ok()?;
    let (width, height) = (u32::from(width), u32::from(height));
    match decoder.info()?.pixel_format {
        jpeg_decoder::PixelFormat::L8 => Picture::from_grey(width, height, pixels).ok(),
        jpeg_decoder::PixelFormat::RGB24 => Picture::from_rgb(width, height, pixels)
            .ok()
            .map(Picture::into_grey_picture),
        _ => None,
    }
}

/// What every grey of a photograph becomes on the panel.
fn tones(sheet: &[u8]) -> [u8; 256] {
    let mut counts = [0_usize; 256];
    // One pixel in seven is plenty, and seven does not fall into step with
    // the ruled shading of an engraving.
    let mut seen = 0;
    for grey in sheet.iter().step_by(7) {
        counts[usize::from(*grey)] += 1;
        seen += 1;
    }
    let below = |percent: usize| {
        let mut passed = 0;
        for (grey, count) in (0_u32..).zip(counts) {
            passed += count;
            if passed * 100 >= seen * percent {
                return grey;
            }
        }
        255
    };
    let (ink, light) = (below(1), below(90));
    // The museum lays a sheet on something whiter than itself, so the
    // lightest tone is often not the paper. The paper is the commonest tone
    // near the light end. Looking no further down than a quarter of the way
    // keeps a plate that is mostly shading from being bleached.
    let lowest = ink + (light - ink) * 3 / 4;
    let near = |grey: u32| -> usize {
        let from = grey.saturating_sub(4) as usize;
        let to = (grey as usize + 4).min(255);
        counts[from..=to].iter().sum()
    };
    let paper = (lowest..=light)
        .max_by_key(|grey| near(*grey))
        .unwrap_or(light);
    // A print with little contrast was meant to be pale, and stays so.
    let ink = ink.min(paper.saturating_sub(60));
    let range = (paper - ink).max(1);
    let mut table = [0_u8; 256];
    for (from, to) in (0_u32..).zip(table.iter_mut()) {
        let light = from.saturating_sub(ink) * SHEET / range;
        *to = u8::try_from(light.min(255)).unwrap_or(255);
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_print_has_its_day_before_any_comes_back() {
        let count = PRINTS.lines().count();
        assert!(count > 100);
        assert!(PRINTS.lines().all(|line| Print::read(line).is_some()));
        let round: HashSet<u32> = (0..count).map(|day| on(day).id).collect();
        assert_eq!(round.len(), count);
        assert_eq!(on(0).id, on(count).id);
    }

    #[test]
    fn neighbouring_days_are_seldom_by_one_artist() {
        let count = PRINTS.lines().count();
        let same = (0..count)
            .filter(|day| on(*day).artist == on(day + 1).artist)
            .count();
        assert!(same * 10 < count, "{same} of {count}");
    }

    #[test]
    fn grey_paper_is_hung_white_and_its_lines_black() {
        let grey: Vec<u8> = (0..400 * 500)
            .map(|at| if at % 9 == 0 { 70 } else { 188 })
            .collect();
        let source = kobo_image::encode_png_grey(400, 500, &grey).expect("a picture");
        let hung = kobo_image::decode(&hung(&source).expect("a print")).expect("a picture");
        assert_eq!((hung.width(), hung.height()), (400, 500));
        assert_eq!(hung.grey()[0], 0);
        assert_eq!(hung.grey()[1], 250);
        assert!(super::hung(b"not a picture").is_none());
    }
}
