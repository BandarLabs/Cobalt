use super::{size, Avif, Fault, Order};

const PLAIN: &[u8] = include_bytes!("../samples/plain.rgb");
const CLEAR: &[u8] = include_bytes!("../samples/clear.rgba");
const SIZE: [u32; 2] = [60, 44];
const ORDER: Order = Order {
    greys: false,
    pixels: 1 << 20,
    rough: false,
};
macro_rules! samples {
    ($($name:literal)*) => { [$(($name, include_bytes!(concat!("../samples/", $name, ".avif")))),*] };
}
const ALL: [(&str, &[u8]); 15] = samples!("420" "422" "444" "ten" "twelve" "narrow" "exact" "layers"
    "grey" "clear" "darker" "grid" "turned" "mirror" "tiles");

fn of(name: &str) -> &'static [u8] {
    ALL.iter().find(|s| s.0 == name).unwrap().1
}
/// How many bytes a pixel has, and all of them.
fn read(file: &[u8], order: Order) -> Result<(usize, Vec<u8>), Fault> {
    Avif::open(file)?.whole(order)
}
fn grey(p: &[u8]) -> u8 {
    let [r, g, b] = [p[0], p[1], p[2]].map(f64::from);
    (r * 0.299 + g * 0.587 + b * 0.114).round() as u8
}
/// The middle of how far two are from each other.
fn apart(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: u32 = a
        .iter()
        .zip(b)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum();
    f64::from(sum) / a.len() as f64
}

#[test]
fn every_way_of_storing_colors_gives_the_same_picture() {
    for name in [
        "420", "422", "444", "ten", "twelve", "narrow", "layers", "exact",
    ] {
        let (each, got) = read(of(name), ORDER).expect(name);
        assert_eq!(each, 3, "{name}");
        let far = apart(&got, PLAIN);
        let most = if name == "exact" { 0.0 } else { 4.0 };
        assert!(far <= most, "{name}: {far}");
    }
}

#[test]
fn greys_are_the_brightness_of_the_colors() {
    let want: Vec<u8> = PLAIN.chunks(3).map(grey).collect();
    for name in ["420", "422", "444", "ten", "twelve", "layers", "grey"] {
        let order = Order {
            greys: true,
            ..ORDER
        };
        let (each, got) = read(of(name), order).expect(name);
        assert_eq!(each, 1, "{name}");
        let far = apart(&got, &want);
        assert!(far < 2.0, "{name}: {far}");
    }
}

#[test]
fn leaving_out_the_colors_changes_nothing_of_the_brightness() {
    // What stands for a brightness alone in greys is the same number that a
    // picture without any strong color has, so a whole grey one shows both.
    let both = |greys| read(of("grey"), Order { greys, ..ORDER }).unwrap();
    assert_eq!(both(true), both(false));
}

#[test]
fn what_only_smooths_is_left_out_without_a_change_that_is_seen_in_a_small_one() {
    let small = |rough| {
        let (_, all) = read(
            of("tiles"),
            Order {
                rough,
                greys: true,
                ..ORDER
            },
        )
        .unwrap();
        let wide = Avif::open(of("tiles")).unwrap().size[0] as usize;
        let rows: Vec<_> = all.chunks(wide).collect();
        let mut out = Vec::new();
        for rows in rows.chunks_exact(4) {
            for x in (0..wide / 4 * 4).step_by(4) {
                let sum: u32 = rows
                    .iter()
                    .flat_map(|r| &r[x..x + 4])
                    .map(|v| u32::from(*v))
                    .sum();
                out.push((sum / 16) as u8);
            }
        }
        out
    };
    let far = apart(&small(true), &small(false));
    assert!(far < 1.0, "{far}");
}

#[test]
fn a_picture_that_is_seen_through_has_its_alpha_and_its_own_colors() {
    for name in ["clear", "darker"] {
        let (each, got) = read(of(name), ORDER).expect(name);
        assert_eq!(each, 4, "{name}");
        let alpha = |all: &[u8]| all.chunks(4).map(|p| p[3]).collect::<Vec<_>>();
        assert!(apart(&alpha(&got), &alpha(CLEAR)) < 3.0, "{name}");
        // What cannot be seen may have any color.
        let seen = got.chunks(4).zip(CLEAR.chunks(4)).filter(|p| p.1[3] > 128);
        let (a, b): (Vec<_>, Vec<_>) = seen.map(|(a, b)| (&a[..3], &b[..3])).unzip();
        let far = apart(&a.concat(), &b.concat());
        assert!(far < 6.0, "{name}: {far}");
    }
    assert!(Avif::open(of("clear")).unwrap().is_clear);
}

#[test]
fn a_picture_made_of_tiles_has_no_seams() {
    let (_, got) = read(of("grid"), ORDER).unwrap();
    // It is the plain one three times as large.
    let mut want = Vec::new();
    for y in 0..132 {
        for x in 0..180 {
            let at = (y / 3 * 60 + x / 3) * 3;
            want.extend_from_slice(&PLAIN[at..at + 3]);
        }
    }
    assert_eq!(size(of("grid")), Ok([180, 132]));
    let far = apart(&got, &want);
    assert!(far < 4.0, "{far}");
}

#[test]
fn a_turned_picture_says_so_and_its_size_is_that_which_is_seen() {
    assert_eq!(size(of("420")), Ok(SIZE));
    for (name, way) in [("420", 1), ("turned", 8), ("mirror", 5)] {
        let own = Avif::open(of(name)).unwrap();
        assert_eq!((own.size, own.way), (SIZE, way), "{name}");
    }
    assert_eq!(size(of("turned")), Ok([44, 60]));
}

#[test]
fn the_size_is_known_before_the_pixels_have_come() {
    let file = of("420");
    let pixels = file.windows(4).position(|w| w == b"mdat").unwrap();
    assert_eq!(size(&file[..pixels]), Ok(SIZE));
    for cut in 0..pixels - 4 {
        assert_eq!(size(&file[..cut]), Err(Fault::Cut), "{cut}");
    }
}

#[test]
fn a_file_that_was_cut_off_is_no_picture_and_no_end_of_the_program() {
    for (name, file) in ALL {
        for cut in 0..file.len() - 1 {
            assert!(read(&file[..cut], ORDER).is_err(), "{name} {cut}");
        }
    }
}

#[test]
fn a_picture_with_more_pixels_than_are_wanted_is_refused_before_it_is_read() {
    let few = Order {
        pixels: 60 * 44 - 1,
        ..ORDER
    };
    assert_eq!(read(of("420"), few), Err(Fault::Large));
    // It may say that it is small and have a large one inside.
    let mut file = of("grid").to_vec();
    let at = file.windows(4).position(|w| w == b"ispe").unwrap() + 8;
    file[at..at + 8].copy_from_slice(&[0xFF; 8]);
    assert!(matches!(
        read(&file, ORDER),
        Err(Fault::Large | Fault::Broken)
    ));
    let mut file = of("420").to_vec();
    let at = file.windows(4).position(|w| w == b"ispe").unwrap() + 8;
    file[at..at + 8].copy_from_slice(&[0, 0, 0, 8, 0, 0, 0, 8]);
    assert_eq!(read(&file, ORDER), Err(Fault::Broken));
}

#[test]
fn a_broken_file_never_ends_the_program() {
    // The same broken ones every time.
    let mut now = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |n: usize| {
        now ^= now << 13;
        now ^= now >> 7;
        now ^= now << 17;
        (now >> 11) as usize % n
    };
    for (_, file) in ALL {
        for _ in 0..60 {
            let mut bad = file.to_vec();
            for _ in 0..1 + next(6) {
                let at = next(bad.len());
                bad[at] = match next(4) {
                    0 => 0,
                    1 => 0xFF,
                    2 => bad[at] ^ (1 << next(8)),
                    _ => next(256) as u8,
                };
            }
            let order = Order {
                greys: next(2) == 0,
                rough: next(2) == 0,
                pixels: 1 << 16,
            };
            // It may still be a picture.
            let _ = read(&bad, order);
        }
    }
}
