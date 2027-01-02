use super::*;
use image::Rgba;

const RED: Rgba<u8> = Rgba([200, 20, 30, 255]);
const BLUE: Rgba<u8> = Rgba([20, 40, 200, 255]);

/// A folder of this test's own, gone when the test is over.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("stitch-host-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).expect("a folder to work in");
        Self(path)
    }

    fn picture(
        &self,
        name: &str,
        width: u32,
        height: u32,
        draw: fn(u32, u32) -> Rgba<u8>,
    ) -> PathBuf {
        let path = self.0.join(name);
        RgbaImage::from_fn(width, height, draw)
            .save(&path)
            .expect("a picture");
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn halves(x: u32, _: u32) -> Rgba<u8> {
    if x < 100 {
        RED
    } else {
        BLUE
    }
}

#[test]
fn a_picture_of_two_colours_becomes_a_chart_of_two_colours() {
    let folder = Folder::new("halves");
    let input = folder.picture("Flag & pole.png", 200, 100, halves);
    let made = chart(&input, &folder.0, 40, 2).expect("a chart");
    assert_eq!(made.title, "Flag & pole");
    assert_eq!((made.width, made.height), (40, 20));
    assert_eq!(made.colours, 2);
    assert_eq!(made.file, folder.0.join("Flag & pole.oxs"));
    let text = fs::read_to_string(&made.file).expect("the chart");
    assert!(text.contains("charttitle=\"Flag &amp; pole\""));
    assert!(text.contains("chartwidth=\"40\""));
    assert!(text.contains("name=\"Red\""), "{}", &text[..900]);
    assert!(text.contains("name=\"Blue\""));
    assert_eq!(text.matches("<stitch ").count(), 40 * 20);
}

#[test]
fn a_named_file_is_written_where_it_was_asked_for() {
    let folder = Folder::new("named");
    let input = folder.picture("flag.png", 200, 100, halves);
    let wanted = folder.0.join("elsewhere.oxs");
    let made = chart(&input, &wanted, 20, 4).expect("a chart");
    assert_eq!(made.file, wanted);
    assert!(wanted.is_file());
}

#[test]
fn clear_parts_of_a_picture_are_left_as_bare_cloth_without_a_dark_edge() {
    let folder = Folder::new("clear");
    let input = folder.picture("disc.png", 200, 200, |x, y| {
        let (x, y) = (f64::from(x) - 100.0, f64::from(y) - 100.0);
        if x.hypot(y) < 70.0 {
            RED
        } else {
            Rgba([0, 0, 0, 0])
        }
    });
    let made = chart(&input, &folder.0, 40, 6).expect("a chart");
    assert_eq!(made.colours, 1, "the clear edge was stitched as a shadow");
    let text = fs::read_to_string(&made.file).expect("the chart");
    let stitches = text.matches("<stitch ").count();
    assert!((500..800).contains(&stitches), "{stitches} stitches");
}

#[test]
fn a_picture_that_is_all_clear_is_refused() {
    let folder = Folder::new("nothing");
    let input = folder.picture("nothing.png", 50, 50, |_, _| Rgba([0, 0, 0, 0]));
    let said = chart(&input, &folder.0, 40, 6).expect_err("nothing to stitch");
    assert!(said.contains("nothing to stitch"), "{said}");
}

#[test]
fn sizes_and_colours_outside_a_chart_are_refused_with_the_limits() {
    let folder = Folder::new("limits");
    let input = folder.picture("flag.png", 200, 100, halves);
    for (wide, colours) in [(5, 10), (400, 10), (40, 1), (40, 90)] {
        assert!(chart(&input, &folder.0, wide, colours).is_err());
    }
    let tall = folder.picture(
        "tall.png",
        100,
        1000,
        |_, y| if y < 500 { RED } else { BLUE },
    );
    let said = chart(&tall, &folder.0, 100, 5).expect_err("too tall");
    assert!(said.contains("Use 30 stitches wide or fewer"), "{said}");
}

#[test]
fn a_file_that_is_not_a_picture_says_which_kinds_are() {
    let folder = Folder::new("not-a-picture");
    let input = folder.0.join("notes.txt");
    fs::write(&input, b"not a picture").expect("a file");
    let said = chart(&input, &folder.0, 40, 6).expect_err("not a picture");
    assert!(said.contains("PNG or JPEG"), "{said}");
    let missing = chart(&folder.0.join("missing.png"), &folder.0, 40, 6).expect_err("missing");
    assert!(missing.starts_with("Could not open"), "{missing}");
}

#[test]
fn a_stray_stitch_takes_the_colour_around_it_and_an_eye_does_not() {
    let skin = Lab::from_rgb([230, 200, 180]);
    let shadow = Lab::from_rgb([215, 185, 165]);
    let ink = Lab::from_rgb([10, 10, 10]);
    let mut squares = vec![Some(0); 49];
    squares[8] = Some(1);
    squares[24] = Some(2);
    let mut design = Design {
        width: 7,
        height: 7,
        squares,
        threads: vec![skin, shadow, ink],
    };
    design.absorb_strays();
    assert_eq!(design.squares[8], Some(0));
    assert_eq!(design.squares[24], Some(2));
    design.order_by_use();
    assert_eq!(
        design.threads.len(),
        2,
        "a thread with no stitches is dropped"
    );
}

#[test]
fn threads_that_would_share_a_name_are_numbered() {
    let design = Design {
        width: 2,
        height: 1,
        squares: vec![Some(0), Some(1)],
        threads: vec![
            Lab::from_rgb([200, 20, 30]),
            Lab::from_rgb([240, 40, 40]),
            Lab::from_rgb([255, 255, 255]),
        ],
    };
    assert_eq!(design.names(), ["Red 1", "Red 2", "White"]);
}

#[test]
fn the_same_picture_always_gives_the_same_chart() {
    let folder = Folder::new("again");
    let input = folder.picture("wash.png", 160, 120, |x, y| {
        Rgba([
            u8::try_from(x).unwrap_or(255),
            u8::try_from(y * 2).unwrap_or(255),
            90,
            255,
        ])
    });
    let first = chart(&input, &folder.0.join("one.oxs"), 60, 10).expect("a chart");
    let second = chart(&input, &folder.0.join("two.oxs"), 60, 10).expect("a chart");
    assert!(first.colours <= 10);
    assert_eq!(
        fs::read(first.file).expect("one"),
        fs::read(second.file).expect("two")
    );
}
