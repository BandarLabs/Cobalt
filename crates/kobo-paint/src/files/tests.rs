use super::decode;
use crate::scene::Image;

const PHOTOS: [(&str, &[u8]); 6] = [
    ("plain", include_bytes!("samples/plain.jpg")),
    ("whole", include_bytes!("samples/whole.jpg")),
    ("gradual", include_bytes!("samples/gradual.jpg")),
    ("half", include_bytes!("samples/half.jpg")),
    ("grey", include_bytes!("samples/grey.jpg")),
    ("ink", include_bytes!("samples/ink.jpg")),
];
const OTHERS: [(&str, &[u8]); 8] = [
    ("photo", include_bytes!("samples/photo.webp")),
    ("clear", include_bytes!("samples/clear.webp")),
    ("exact", include_bytes!("samples/exact.webp")),
    ("exact3", include_bytes!("samples/exact3.webp")),
    ("moves", include_bytes!("samples/moves.webp")),
    ("few", include_bytes!("samples/few.gif")),
    ("clear", include_bytes!("samples/clear.png")),
    ("plain", include_bytes!("samples/plain.png")),
];
const TURNED: &[u8] = include_bytes!("samples/turned.jpg");
const SIZE: [u32; 2] = [60, 44];

/// How far the colors of two are from each other, as the middle and as the
/// most, where they can be seen.
fn apart(a: &Image, b: &Image) -> (f64, i32) {
    assert_eq!(a.size, b.size);
    let (mut sum, mut most) = (0, 0);
    for (a, b) in a.colors().zip(b.colors()) {
        for k in 0..4 {
            let far = (i32::from(a[k]) - i32::from(b[k])).abs();
            if k == 3 || a[3] > 40 {
                sum += far;
                most = most.max(far);
            }
        }
    }
    (
        f64::from(sum) / f64::from(a.size[0] * a.size[1]) / 4.0,
        most,
    )
}
/// As a library reads it that knows nothing of small sizes.
fn whole(file: &[u8]) -> Image {
    let i = image::load_from_memory(file).unwrap().into_rgba8();
    Image {
        size: [i.width(), i.height()],
        rgba: i.into_raw().into(),
    }
}
/// The middle of so many pixels in both directions.
fn small(i: &Image, by: usize) -> Image {
    let [w, h] = i.size.map(|n| n as usize);
    let all: Vec<[u8; 4]> = i.colors().collect();
    let mut out = Vec::new();
    for y in 0..h / by {
        for x in 0..w / by {
            let own = (0..by * by).map(|k| all[(y * by + k / by) * w + x * by + k % by]);
            let sum = own.fold([0u32; 4], |s, p| {
                std::array::from_fn(|k| s[k] + u32::from(p[k]))
            });
            out.extend(sum.map(|s| (s / (by * by) as u32) as u8));
        }
    }
    Image {
        size: [w / by, h / by].map(|n| n as u32),
        rgba: out.into(),
    }
}
fn greys(i: &Image) -> Image {
    i.clone().lean(usize::MAX, true).unwrap()
}

#[test]
fn every_kind_of_file_is_read_as_a_library_reads_it() {
    for (name, file) in PHOTOS.iter().chain(&OTHERS) {
        let want = whole(file);
        let got = decode(file, SIZE, false).expect(name);
        let (middle, most) = apart(&got, &want);
        assert!(middle < 2.5 && most < 60, "{name}: {middle} {most}");
        let got = decode(file, SIZE, true).expect(name);
        assert!(got.rgba.len() <= 60 * 44 * 2, "{name}");
        // Strong colors that a screen cannot show are cut before they become
        // greys there, and greys are taken from the file as they are here.
        let (middle, most) = apart(&got, &greys(&want));
        assert!(middle < 1.5 && most < 20, "{name}: {middle} {most}");
    }
}
#[test]
fn a_photo_that_is_read_smaller_is_the_middle_of_its_pixels() {
    for (name, file) in PHOTOS {
        let all = whole(file);
        for by in [2, 4] {
            let need = SIZE.map(|n| n / by as u32);
            let want = greys(&small(&all, by));
            let got = decode(file, need, true).expect(name);
            let (middle, _) = apart(&got, &want);
            assert!(middle < 6.0, "{name} by {by}: {middle}");
        }
    }
}
#[test]
fn a_photo_is_the_way_up_it_was_taken() {
    // It was stored lying on its side.
    let all = whole(TURNED);
    assert_eq!(all.size, [30, 22]);
    let got = decode(TURNED, [22, 30], false).unwrap();
    assert_eq!(got.size, [22, 30]);
    let stored: Vec<_> = all.colors().collect();
    let shown: Vec<_> = got.colors().collect();
    for (x, y) in [(0, 0), (21, 0), (3, 25), (21, 29)] {
        let (a, b) = (shown[y * 22 + x], stored[(21 - x) * 30 + y]);
        assert!(
            (0..3).all(|k| a[k].abs_diff(b[k]) < 40),
            "{x} {y}: {a:?} {b:?}"
        );
    }
    assert_eq!(decode(TURNED, [11, 15], true).unwrap().size, [11, 15]);
}
#[test]
fn a_png_with_the_note_of_a_camera_is_turned_too() {
    let plain = OTHERS[7].1;
    let stored = decode(plain, SIZE, false).unwrap();
    let mut note = b"eXIfMM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0".to_vec();
    note.extend([0; 4]);
    let sum = crate::canvas::checksum(&note).to_be_bytes();
    let long = (note.len() as u32 - 4).to_be_bytes();
    // Behind the head of the file, which is 33 bytes long.
    let file = [&plain[..33], &long, &note, &sum, &plain[33..]].concat();
    let got = decode(&file, [SIZE[1], SIZE[0]], false).unwrap();
    let each = stored.each().unwrap();
    let (_, want) = super::turned(stored.size, &stored.rgba, each, 6);
    assert_eq!(got.rgba[..], want[..]);
    assert_eq!(got.size, [SIZE[1], SIZE[0]]);
}
#[test]
fn a_file_that_was_cut_off_shows_what_has_come() {
    for (name, file) in [PHOTOS[0], PHOTOS[1], PHOTOS[2], OTHERS[7]] {
        let got = decode(&file[..file.len() * 3 / 4], SIZE, true).expect(name);
        let want = greys(&whole(file));
        let first = |i: &Image| {
            i.colors()
                .take(60 * 8)
                .map(|c| i32::from(c[0]))
                .collect::<Vec<_>>()
        };
        let far = first(&got)
            .iter()
            .zip(first(&want))
            .map(|(a, b)| (a - b).abs())
            .max();
        assert!(far < Some(40), "{name}: {far:?}");
    }
}
#[test]
fn a_file_that_lies_about_its_size_takes_no_room() {
    // The sizes stand here in these kinds of files.
    let mut files = Vec::new();
    for (_, file) in PHOTOS {
        let at = (0..file.len()).find(|i| file[*i] == 0xFF && matches!(file[i + 1], 0xC0 | 0xC2));
        let mut lie = file.to_vec();
        lie[at.unwrap() + 5..at.unwrap() + 9].fill(0xFF);
        files.push(lie.clone());
        // Within what may be read, and more than is there.
        lie[at.unwrap() + 5..at.unwrap() + 9].copy_from_slice(&[0x23, 0, 0x23, 0]);
        files.push(lie);
    }
    for (_, file) in OTHERS {
        let at = match file {
            [0x89, ..] => 16..24,
            [b'G', ..] => 6..10,
            _ => 24..30,
        };
        let mut lie = file.to_vec();
        lie[at].fill(0xFF);
        files.push(lie);
    }
    for file in files {
        if let Some(i) = decode(&file, [50, 50], true) {
            assert!(i.size[0] <= 50 && i.size[1] <= 50);
        }
    }
    for file in [
        &b""[..],
        b"\xff\xd8",
        b"\x89PNG\r\n\x1a\n",
        b"GIF89a",
        b"RIFF\0\0\0\0WEBP",
        b"BM",
    ] {
        assert_eq!(decode(file, [9, 9], true), None);
    }
}
/// The next of numbers that look like chance and are the same each time.
fn chance(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 20) as usize
}
fn broken(file: &[u8], seed: &mut u64) -> Vec<u8> {
    let mut bad = file.to_vec();
    for _ in 0..1 + chance(seed) % 6 {
        // Most of what goes wrong is told at the beginning.
        let most = if chance(seed) % 2 == 0 {
            700
        } else {
            usize::MAX
        };
        let at = chance(seed) % bad.len().min(most);
        bad[at] = chance(seed) as u8;
    }
    if chance(seed) % 4 == 0 {
        bad.truncate(1 + chance(seed) % bad.len());
    }
    bad
}
#[test]
fn broken_files_do_no_harm() {
    let many = std::env::var("MANY").ok().and_then(|n| n.parse().ok());
    if many.is_some() {
        crate::trials::watch_memory();
    }
    let mut seed = 0x9E37_79B9;
    for _ in 0..many.unwrap_or(3000) {
        let all = PHOTOS.len() + OTHERS.len();
        let n = chance(&mut seed) % all;
        let (_, file) = PHOTOS.iter().chain(&OTHERS).nth(n).unwrap();
        let need = [1 + chance(&mut seed) % 70, 1 + chance(&mut seed) % 50].map(|n| n as u32);
        let bad = broken(file, &mut seed);
        if let Some(i) = decode(&bad, need, chance(&mut seed) % 2 == 0) {
            assert!(i.each().is_some());
        }
    }
}
/// `PICTURES=folder` reads whatever is in there, and says where it differs
/// from what a library makes of it.
#[test]
#[ignore = "needs a folder of pictures"]
fn the_pictures_of_a_folder_are_read_as_a_library_reads_them() {
    let folder = std::env::var("PICTURES").expect("a folder");
    let (mut own, mut other) = (0.0, 0.0);
    let mut count = 0;
    for f in std::fs::read_dir(folder).unwrap() {
        let path = f.unwrap().path();
        let file = std::fs::read(&path).unwrap();
        let start = std::time::Instant::now();
        let Ok(i) = image::load_from_memory(&file) else {
            continue;
        };
        let i = i.into_rgba8();
        let want = Image {
            size: [i.width(), i.height()],
            rgba: i.into_raw().into(),
        };
        other += start.elapsed().as_secs_f64();
        let way = crate::turn::of(&file);
        let start = std::time::Instant::now();
        let got = decode(&file, want.size, true);
        own += start.elapsed().as_secs_f64();
        count += 1;
        let Some(got) = got else {
            println!("{path:?} {:?} is not read", want.size);
            continue;
        };
        if way > 1 {
            println!("{path:?} is turned");
            continue;
        }
        let (middle, most) = apart(&got, &greys(&want));
        if middle > 1.0 || most > 24 {
            println!("{path:?} {:?} {middle:.2} {most}", want.size);
        }
        let mut seed = count as u64 + 1;
        for _ in 0..8 {
            let _ = decode(&broken(&file, &mut seed), [300, 300], true);
        }
    }
    println!("{count} pictures, {own:.2} s, the library {other:.2} s");
}

#[test]
fn an_avif_picture_is_read_as_large_as_it_is_wanted_and_the_way_up_it_was_taken() {
    let plain = whole(OTHERS[7].1);
    let file = include_bytes!("../../../kobo-avif/samples/444.avif");
    let (middle, _) = apart(&decode(file, SIZE, false).unwrap(), &plain);
    assert!(middle < 2.5, "{middle}");
    let got = decode(file, SIZE.map(|n| n / 2), true).unwrap();
    let (middle, _) = apart(&got, &greys(&small(&plain, 2)));
    assert!(middle < 6.0, "{middle}");
    let clear = include_bytes!("../../../kobo-avif/samples/clear.avif");
    let (middle, _) = apart(&decode(clear, SIZE, false).unwrap(), &whole(OTHERS[6].1));
    assert!(middle < 5.0, "{middle}");
    // Turned to the left: what was on the right is above.
    let turned = include_bytes!("../../../kobo-avif/samples/turned.avif");
    let got = decode(turned, [44, 60], false).unwrap();
    assert_eq!(got.size, [44, 60]);
    let (got, all): (Vec<_>, Vec<_>) = (got.colors().collect(), plain.colors().collect());
    for (x, y) in [(0, 0), (43, 0), (5, 50), (43, 59)] {
        let (a, b) = (got[y * 44 + x], all[x * 60 + 59 - y]);
        assert!(
            (0..3).all(|k| a[k].abs_diff(b[k]) < 40),
            "{x} {y}: {a:?} {b:?}"
        );
    }
    assert!(decode(&file[..file.len() / 2], SIZE, false).is_none());
}

fn paper(file: &[u8], need: [u32; 2], greys: bool) -> super::Sheet {
    let means = super::Means {
        room: super::ROOM,
        avif: 1 << 20,
    };
    super::on_paper(file, need, greys, means).unwrap()
}
#[test]
fn what_goes_on_paper_has_no_holes_and_is_not_turned() {
    let clear = OTHERS[6].1;
    let all = whole(clear);
    let got = paper(clear, SIZE, false);
    assert_eq!((got.size, got.each), (SIZE, 3));
    for (p, want) in got.pixels.chunks_exact(3).zip(all.colors()) {
        for k in 0..3 {
            let a = u32::from(want[3]);
            let on = (u32::from(want[k]) * a + 255 * (255 - a) + 127) / 255;
            assert_eq!(u32::from(p[k]), on);
        }
    }
    let greys = paper(clear, SIZE, true);
    assert_eq!((greys.each, greys.pixels.len()), (1, 60 * 44));
    assert_eq!(paper(TURNED, SIZE, true).size, [30, 22]);
    let turned = paper(TURNED, SIZE, false).turned(6);
    assert_eq!(turned.size, [22, 30]);
}
#[test]
fn a_photo_for_paper_that_is_read_smaller_is_the_plain_middle_of_its_pixels() {
    for (name, file) in PHOTOS {
        let want = small(&whole(file), 2);
        let got = paper(file, [30, 22], false);
        let far = got.pixels.chunks_exact(3).zip(want.colors());
        let far = far.flat_map(|(a, b)| [0, 1, 2].map(|k| u32::from(a[k].abs_diff(b[k]))));
        assert!(far.sum::<u32>() < 30 * 22 * 3 * 4, "{name}");
    }
}
#[test]
fn a_gradual_photo_of_a_camera_takes_no_more_than_the_room_there_is() {
    // Six thousand by four thousand, with its colors half as fine.
    let head = [8, 15, 160, 23, 112, 3, 1, 0x22, 0, 2, 0x11, 0, 3, 0x11, 0];
    for greys in [true, false] {
        for room in [12 << 20, 20 << 20] {
            let took = super::jpeg::took(&head, [2144, 1428], greys, room).unwrap();
            assert!(took <= room, "{took} of {room}");
        }
    }
}
