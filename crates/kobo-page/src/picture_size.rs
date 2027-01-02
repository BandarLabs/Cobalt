//! How large a picture is, from the first bytes of its file.
//!
//! A page wants to know this long before anybody draws the picture, and
//! decoding it here would cost the reader far more than looking.

/// What the bytes so far say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Size(u32, u32),
    /// A drawing whose file leaves some of it open. The flags say whether the
    /// width and the height come from the file, the rest being made up, and
    /// whether its shape does.
    Drawing(u32, u32, [bool; 2], bool),
    /// More bytes are needed.
    More,
    /// This is no picture.
    None,
}

fn be(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn le16(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(*b.get(i)?) | u32::from(*b.get(i + 1)?) << 8)
}
fn be16(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(*b.get(i)?) << 8 | u32::from(*b.get(i + 1)?))
}

pub fn look(b: &[u8]) -> Look {
    let size = |w: Option<u32>, h: Option<u32>| match (w, h) {
        (Some(0), _) | (_, Some(0)) => Look::None,
        (Some(w), Some(h)) => Look::Size(w, h),
        _ => Look::More,
    };
    if b.len() < 12 {
        return Look::More;
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return match (size(be(b, 16), be(b, 20)), kobo_paint::turn::of_png(b)) {
            (Look::Size(..), None) => Look::More,
            (Look::Size(w, h), Some(5..)) => Look::Size(h, w),
            (look, _) => look,
        };
    }
    if b.starts_with(b"GIF8") {
        return size(le16(b, 6), le16(b, 8));
    }
    if b.starts_with(b"\xff\xd8") {
        return jpeg(b);
    }
    if b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        let at = |i: usize| b.get(i).copied().map(u32::from);
        return match b.get(12..16) {
            Some(b"VP8 ") => size(
                le16(b, 26).map(|x| x & 0x3FFF),
                le16(b, 28).map(|x| x & 0x3FFF),
            ),
            Some(b"VP8L") => {
                let Some(x) = le16(b, 21).zip(le16(b, 23)).map(|(a, c)| a | c << 16) else {
                    return Look::More;
                };
                Look::Size((x & 0x3FFF) + 1, (x >> 14 & 0x3FFF) + 1)
            }
            Some(b"VP8X") => {
                let three = |i| Some(at(i)? | at(i + 1)? << 8 | at(i + 2)? << 16);
                size(three(24).map(|x| x + 1), three(27).map(|x| x + 1))
            }
            Some(_) => Look::None,
            None => Look::More,
        };
    }
    if kobo_avif::is_avif(b) {
        return match kobo_avif::size(b) {
            Ok([w, h]) => Look::Size(w, h),
            Err(kobo_avif::Fault::Cut) => Look::More,
            Err(_) => Look::None,
        };
    }
    if b.starts_with(b"BM") {
        let w = le16(b, 18).zip(le16(b, 20)).map(|(a, c)| a | c << 16);
        let h = le16(b, 22).zip(le16(b, 24)).map(|(a, c)| a | c << 16);
        return size(w, h.map(|h| (h as i32).unsigned_abs()));
    }
    if b.starts_with(b"\0\0\x01\0") {
        let side = |i: usize| b.get(i).map(|&x| if x == 0 { 256 } else { u32::from(x) });
        return size(side(6), side(7));
    }
    svg(b)
}
fn jpeg(b: &[u8]) -> Look {
    let mut i = 2;
    loop {
        let Some(&mark) = b.get(i) else {
            return Look::More;
        };
        if mark != 0xFF {
            return Look::None;
        }
        let Some(&kind) = b.get(i + 1) else {
            return Look::More;
        };
        match kind {
            0xFF => i += 1,
            0x01 | 0xD0..=0xD8 => i += 2,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return match (be16(b, i + 7), be16(b, i + 5)) {
                    (Some(0), _) | (_, Some(0)) => Look::None,
                    // One that was taken with the camera on its side.
                    (Some(w), Some(h)) if kobo_paint::turn::of(b) > 4 => Look::Size(h, w),
                    (Some(w), Some(h)) => Look::Size(w, h),
                    _ => Look::More,
                };
            }
            0xD9 | 0xDA => return Look::None,
            _ => match be16(b, i + 2) {
                Some(n) if n >= 2 => i += 2 + n as usize,
                Some(_) => return Look::None,
                None => return Look::More,
            },
        }
    }
}
/// What a drawing says about how large it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Told {
    /// Its width and its height, as far as they are said.
    pub size: [Option<f64>; 2],
    /// The width of its view by the height.
    pub ratio: Option<f64>,
    /// Its view has no room at all, so that nothing of it is drawn.
    pub is_empty: bool,
}
/// Reads that from a file, which has to be a drawing.
pub fn told(b: &[u8]) -> Option<Told> {
    read_svg(b).ok()
}
fn svg(b: &[u8]) -> Look {
    match read_svg(b) {
        Ok(t) => sized(&t),
        Err(look) => look,
    }
}
fn read_svg(b: &[u8]) -> Result<Told, Look> {
    let s = String::from_utf8_lossy(b);
    let text = s.trim_start_matches(['\u{FEFF}', ' ', '\t', '\r', '\n']);
    if !text.starts_with('<') {
        return Err(Look::None);
    }
    let Some(at) = text.find("<svg") else {
        return Err(Look::More);
    };
    let tag = &text[at..];
    let Some(end) = tag.find('>') else {
        return Err(Look::More);
    };
    let tag = &tag[..end];
    let attr = |name: &str| {
        let mut rest = tag;
        while let Some(i) = rest.find(name) {
            let before = rest[..i].ends_with([' ', '\t', '\n', '\r']);
            let after = rest[i + name.len()..].trim_start();
            rest = &rest[i + name.len()..];
            if let Some(v) = after.strip_prefix('=').filter(|_| before) {
                let v = v.trim_start();
                // Broken files have anything here, also letters of several
                // bytes.
                let quote = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
                return v.strip_prefix(quote)?.split(quote).next();
            }
        }
        None
    };
    let number = |s: &str| -> Option<f64> {
        let end = s
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(s.len());
        let good = matches!(&s[end..], "" | "px");
        s[..end].parse().ok().filter(|_| good)
    };
    let (w, h) = (
        attr("width").and_then(number),
        attr("height").and_then(number),
    );
    let view: Vec<f64> = attr("viewBox")
        .unwrap_or("")
        .split([' ', ','])
        .filter_map(|x| x.parse().ok())
        .collect();
    let ratio = match view[..] {
        [_, _, w, h] if w > 0.0 && h > 0.0 => Some(w / h),
        _ => None,
    };
    Ok(Told {
        size: [w, h],
        ratio,
        is_empty: matches!(view[..], [_, _, w, h] if w >= 0.0 && h >= 0.0 && w * h == 0.0),
    })
}
fn sized(t: &Told) -> Look {
    let ([w, h], ratio) = (t.size, t.ratio);
    let known = match (w, h, ratio) {
        (Some(_), Some(_), _) | (Some(_), None, Some(_)) | (None, Some(_), Some(_)) => [true; 2],
        _ => [w.is_some(), h.is_some()],
    };
    let (w, h) = match (w, h, ratio) {
        // No height at all is none that a drawing could be seen with.
        (Some(w), Some(0.0), Some(r)) if w > 0.0 => (w, w / r),
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(r)) => (w, w / r),
        (None, Some(h), Some(r)) => (h * r, h),
        (None, None, Some(r)) => {
            if r > 2.0 {
                (300.0, 300.0 / r)
            } else {
                (150.0 * r, 150.0)
            }
        }
        (w, h, None) => (w.unwrap_or(300.0), h.unwrap_or(150.0)),
    };
    let (w, h) = (w.round() as u32, h.round() as u32);
    if known == [true; 2] {
        Look::Size(w, h)
    } else {
        Look::Drawing(w, h, known, ratio.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_read_from_the_head_of_the_file() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        assert_eq!(look(&png), Look::More);
        png.extend([0, 0, 1, 0, 0, 0, 0, 9, 8, 0, 0, 0, 0, 1, 2, 3, 4]);
        // There may be a note yet that it lies on its side.
        assert_eq!(look(&png), Look::More);
        let without = [&png[..], b"\0\0\0\x09IDAT"].concat();
        assert_eq!(look(&without), Look::Size(256, 9));
        png.extend(b"\0\0\0\x1aeXIfMM\0*\0\0\0\x08\0\x01");
        assert_eq!(look(&png), Look::More);
        png.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        assert_eq!(look(&png), Look::Size(9, 256));
        assert_eq!(look(b"GIF89a\x05\0\x06\0\0\0"), Look::Size(5, 6));
        assert_eq!(look(b"no picture at all"), Look::None);
        let turned = include_bytes!("../../kobo-avif/samples/turned.avif");
        assert_eq!(look(&turned[..100]), Look::More);
        assert_eq!(look(turned), Look::Size(44, 60));
    }

    #[test]
    fn a_photo_that_was_taken_on_its_side_has_its_sides_the_other_way_round() {
        let mut photo = b"\xff\xd8\xff\xe1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01".to_vec();
        photo.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        photo.extend(b"\xff\xc0\0\x11\x08\0\x05\0\x09");
        assert_eq!(look(&photo), Look::Size(5, 9));
        photo[31] = 1;
        assert_eq!(look(&photo), Look::Size(9, 5));
    }

    #[test]
    fn a_drawing_without_a_size_goes_by_its_view() {
        assert_eq!(
            look(b"<svg xmlns='x' viewBox='0 0 100 100'></svg>"),
            Look::Drawing(150, 150, [false; 2], true)
        );
        assert_eq!(look(b"<svg width='10' height='20px'>"), Look::Size(10, 20));
        assert_eq!(
            look(b"<svg width='20' height='0' viewBox='0 0 50 100'>"),
            Look::Size(20, 40)
        );
    }

    #[test]
    fn a_drawing_says_its_shape_to_the_last_digit_and_whether_there_is_a_view() {
        let of = |t: &str| told(t.as_bytes()).unwrap();
        let tall = of("<svg viewBox='0 0 4 64'>");
        assert_eq!((tall.size, tall.ratio), ([None; 2], Some(0.0625)));
        assert!(!tall.is_empty);
        for flat in ["0 0 8 0", "0,0,0,8", "0 0 0 0"] {
            assert!(of(&format!("<svg width='8px' viewBox='{flat}'>")).is_empty);
        }
        // What is wrong there is as if it were not there.
        for none in ["0 0 -8 0", "0 0 8", ""] {
            assert!(!of(&format!("<svg viewBox='{none}'>")).is_empty);
        }
        assert!(told(b"GIF89a").is_none());
    }

    #[test]
    fn a_drawing_with_a_broken_first_tag_does_not_stop_the_page() {
        for broken in [
            "<svg width=\u{e9}\u{e9}>",
            "<svg width=\u{1f600}",
            "<svg width=10>",
            "<svg width=",
            "<svg width='",
        ] {
            look(broken.as_bytes());
        }
        assert_eq!(
            look("<svg width=\u{e9} viewBox='0 0 100 100'>".as_bytes()),
            Look::Drawing(150, 150, [false; 2], true)
        );
    }
}
