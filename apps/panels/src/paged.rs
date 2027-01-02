//! A comic put together from pages the server sends one at a time.
//!
//! Komga answers a request for a volume with the whole volume and ignores the
//! range it was asked for, so one longer than a single answer may be could
//! never be downloaded. Its catalogue also says where each page is, and a page
//! does fit. They are written into an ordinary CBZ as they come, so what is on
//! the shelf afterwards is the same as any other comic.
use kobo_opds::PageStream;

/// The most one page may be, which is also the most the reader can open.
pub const PAGE_BYTES: usize = kobo_image::MAX_SOURCE_BYTES;
/// The largest panel this runs on. A page is only ever made smaller than it
/// came when the volume would not fit otherwise, and then down to this.
const PANEL: (u32, u32) = (1264, 1680);
const LOCAL: [u8; 4] = *b"PK\x03\x04";
const CENTRAL: [u8; 4] = *b"PK\x01\x02";
const END: [u8; 4] = *b"PK\x05\x06";
const LOCAL_LENGTH: usize = 30;
const CENTRAL_LENGTH: usize = 46;
const END_LENGTH: usize = 22;
/// What a page's name takes, such as `0001.jpg`.
const NAME_LENGTH: usize = 8;
const TOO_LARGE: &str =
    "This volume is too large to keep on this reader. Panels keeps volumes up to 32 MB.";
const TOO_MANY: &str = "This volume has more than 2048 pages, which is more than Panels can open.";

/// The pages that are in `archive` already, as the file is being built.
struct Entry {
    at: usize,
    name: String,
    checksum: u32,
    length: usize,
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for byte in bytes {
        value ^= u32::from(*byte);
        for _ in 0..8 {
            value = (value >> 1) ^ (0xedb8_8320 & (value & 1).wrapping_neg());
        }
    }
    !value
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn entries(archive: &[u8]) -> Option<Vec<Entry>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < archive.len() {
        if archive.get(at..at + 4)? != LOCAL {
            return None;
        }
        let checksum = number(archive, at + 14)?;
        let length = usize::try_from(number(archive, at + 18)?).ok()?;
        let named = usize::from(u16::from_le_bytes(
            archive.get(at + 26..at + 28)?.try_into().ok()?,
        ));
        let name = std::str::from_utf8(archive.get(at + LOCAL_LENGTH..at + LOCAL_LENGTH + named)?)
            .ok()?
            .to_owned();
        let end = (at + LOCAL_LENGTH + named).checked_add(length)?;
        if end > archive.len() {
            return None;
        }
        found.push(Entry {
            at,
            name,
            checksum,
            length,
        });
        at = end;
    }
    Some(found)
}

/// How many pages an unfinished archive holds, or nothing if it is not one.
pub fn pages_in(archive: &[u8]) -> Option<u32> {
    u32::try_from(entries(archive)?.len()).ok()
}

/// Adds one page, and the directory behind the last of them.
///
/// Gives whether the volume is whole now.
pub fn add(
    archive: &mut Vec<u8>,
    page: &[u8],
    stream: &PageStream,
    limit: usize,
) -> Result<bool, &'static str> {
    let held = pages_in(archive)
        .ok_or("This download could not be continued. Remove it and try again.")?;
    let count = usize::try_from(stream.count).unwrap_or(usize::MAX);
    if count > kobo_comic::MAX_ENTRIES {
        return Err(TOO_MANY);
    }
    let left = stream.count.saturating_sub(held).max(1);
    let left = usize::try_from(left).unwrap_or(usize::MAX);
    // The directory written behind the last page names every one of them, so
    // room for it is kept from the first.
    let directory = count * (CENTRAL_LENGTH + NAME_LENGTH) + END_LENGTH;
    let headers = LOCAL_LENGTH + NAME_LENGTH;
    let free = limit.saturating_sub(archive.len() + directory);
    let (page, kind) = fitted(page, (free / left).saturating_sub(headers))?;
    if page.len() + headers > free {
        return Err(TOO_LARGE);
    }
    let name = format!("{:04}.{kind}", held + 1);
    let length = u32::try_from(page.len()).map_err(|_| TOO_LARGE)?;
    archive.reserve(LOCAL_LENGTH + name.len() + page.len());
    archive.extend_from_slice(&LOCAL);
    described(archive, checksum(&page), length, &name);
    archive.extend_from_slice(name.as_bytes());
    archive.extend_from_slice(&page);
    let whole = held + 1 >= stream.count;
    if whole {
        close(archive).ok_or(TOO_LARGE)?;
    }
    Ok(whole)
}

/// The part that both headers of a page have in common.
fn described(archive: &mut Vec<u8>, checksum: u32, length: u32, name: &str) {
    // Version 2.0, no flags, stored as it is, and the first day there is.
    for field in [20_u16, 0, 0, 0, 0x21] {
        archive.extend_from_slice(&field.to_le_bytes());
    }
    for field in [checksum, length, length] {
        archive.extend_from_slice(&field.to_le_bytes());
    }
    let named = u16::try_from(name.len()).unwrap_or(u16::MAX);
    archive.extend_from_slice(&named.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());
}

fn close(archive: &mut Vec<u8>) -> Option<()> {
    let found = entries(archive)?;
    let start = u32::try_from(archive.len()).ok()?;
    for entry in &found {
        archive.extend_from_slice(&CENTRAL);
        archive.extend_from_slice(&20_u16.to_le_bytes());
        described(
            archive,
            entry.checksum,
            u32::try_from(entry.length).ok()?,
            &entry.name,
        );
        // No comment, the first disk, no attributes, and where the page is.
        archive.extend_from_slice(&[0; 10]);
        archive.extend_from_slice(&u32::try_from(entry.at).ok()?.to_le_bytes());
        archive.extend_from_slice(entry.name.as_bytes());
    }
    let size = u32::try_from(archive.len()).ok()? - start;
    let count = u16::try_from(found.len()).ok()?;
    archive.extend_from_slice(&END);
    archive.extend_from_slice(&[0; 4]);
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&size.to_le_bytes());
    archive.extend_from_slice(&start.to_le_bytes());
    archive.extend_from_slice(&[0; 2]);
    Some(())
}

/// A page as it is kept: as it came, unless the volume has no room for it or
/// it is of a kind that a comic is not read in.
fn fitted(
    page: &[u8],
    room: usize,
) -> Result<(std::borrow::Cow<'_, [u8]>, &'static str), &'static str> {
    let kind = if page.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if page.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else {
        None
    };
    if let Some(kind) = kind.filter(|_| page.len() <= room) {
        return Ok((page.into(), kind));
    }
    let smaller = kobo_image::decode(page)
        .and_then(|picture| picture.fit(PANEL.0, PANEL.1))
        .and_then(|mut picture| {
            // A panel shows sixteen greys, and a page of sixteen packs well.
            picture.dither(16);
            kobo_image::encode_png_grey(picture.width(), picture.height(), picture.grey())
        });
    match (smaller, kind) {
        (Ok(smaller), Some(kind)) if smaller.len() >= page.len() => Ok((page.into(), kind)),
        (Ok(smaller), _) => Ok((smaller.into(), "png")),
        (Err(_), Some(kind)) => Ok((page.into(), kind)),
        (Err(_), None) => Err("Your server sent a page this reader cannot open. Remove this download and try another volume."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(count: u32) -> PageStream {
        PageStream::restored("http://nas.local/books/1/pages/{pageNumber}", count).unwrap()
    }

    fn page(shade: u8, width: u32, height: u32) -> Vec<u8> {
        let grey = vec![shade; usize::try_from(width * height).unwrap()];
        kobo_image::encode_png_grey(width, height, &grey).unwrap()
    }

    #[test]
    fn pages_sent_one_at_a_time_become_a_comic_that_opens() {
        let mut archive = Vec::new();
        for index in 0..12_u8 {
            assert_eq!(pages_in(&archive), Some(u32::from(index)));
            let whole = add(
                &mut archive,
                &page(index * 20, 60, 90),
                &stream(12),
                1 << 20,
            )
            .unwrap();
            assert_eq!(whole, index == 11);
        }
        let comic = kobo_comic::inspect(&archive).unwrap();
        assert_eq!(comic.pages.len(), 12);
        assert_eq!(comic.pages[9], "0010.png");
        for (index, shade) in [(0, 0), (4, 80), (11, 220)] {
            let picture = kobo_comic::page(&archive, &comic, index).unwrap();
            assert_eq!(picture.grey()[0], shade, "page {index}");
        }
    }

    #[test]
    fn a_page_is_made_smaller_only_when_the_volume_has_no_room_for_it() {
        // Noise, which does not pack, twice as wide as any panel.
        let mut state = 7_u32;
        let noise: Vec<u8> = (0..2528 * 1000)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                state.to_be_bytes()[0]
            })
            .collect();
        let large = kobo_image::encode_png_grey(2528, 1000, &noise).unwrap();
        let mut roomy = Vec::new();
        add(&mut roomy, &large, &stream(2), 32 << 20).unwrap();
        assert!(roomy.len() > large.len());
        let mut tight = Vec::new();
        add(&mut tight, &large, &stream(2), 3 << 20).unwrap();
        assert!(tight.len() < large.len() / 2, "{}", tight.len());
        assert_eq!(
            add(&mut Vec::new(), &large, &stream(2), 10_000),
            Err(TOO_LARGE)
        );
    }

    /// Every page is named again behind the last one, which for a long volume
    /// is more than the limit has to spare by then.
    #[test]
    fn a_volume_that_fills_its_room_still_fits_with_the_directory_behind_it() {
        let limit = 20_000;
        let mut archive = Vec::new();
        let mut whole = false;
        let mut picture = page(90, 40, 40);
        // As large as it may be: what a picture ends with is not looked at.
        picture.resize((limit - 22) / 100 - 92, 0);
        for _ in 0..100 {
            whole = add(&mut archive, &picture, &stream(100), limit).unwrap();
        }
        assert!(whole);
        assert!(archive.len() <= limit, "{}", archive.len());
        assert!(archive.len() > limit - 200, "{}", archive.len());
        assert_eq!(kobo_comic::inspect(&archive).unwrap().pages.len(), 100);
    }

    #[test]
    fn a_volume_of_more_pages_than_a_comic_may_have_stops_at_the_first() {
        let longest = u32::try_from(kobo_comic::MAX_ENTRIES).unwrap();
        let first = |count| add(&mut Vec::new(), &page(9, 4, 4), &stream(count), 32 << 20);
        assert_eq!(first(longest), Ok(false));
        assert_eq!(first(longest + 1), Err(TOO_MANY));
    }

    #[test]
    fn what_is_not_a_picture_and_what_is_not_an_archive_are_refused() {
        assert!(add(
            &mut Vec::new(),
            b"<html>Sign in</html>",
            &stream(2),
            1 << 20
        )
        .is_err());
        assert!(add(&mut b"PK??".to_vec(), &page(1, 4, 4), &stream(2), 1 << 20).is_err());
    }
}
