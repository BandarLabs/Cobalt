//! The Cobalt Times in the type a reader draws it in. A headline is as long
//! as its editor made it, so the page is held to its margins with the
//! longest and the shortest ones a feed sends.

use kobo_ui::{DeskData, DeskPlace, DisplayMetrics, SleepMoment, SleepScene, Surface, TextScale};

const PANELS: [(usize, usize); 3] = [(758, 1024), (1072, 1448), (1448, 1072)];

const LONG: &str = "It is official, a consortium confirms it has won the project and \
     will form a new company with \u{20b9}2,400 crore, two partners and \
     intergovernmental telecommunications counterrevolutionaries";

fn paper(headlines: &[&str]) -> DeskData {
    DeskData {
        caption: "South Africa".into(),
        place: DeskPlace::parse("12.97,77.59,Thiruvananthapuram and the villages round it"),
        headlines: headlines.iter().map(|&line| line.to_owned()).collect(),
        sources: headlines
            .iter()
            .map(|_| {
                (
                    "entertainment".to_owned(),
                    "The Northern Districts Evening Advertiser".to_owned(),
                )
            })
            .collect(),
        ..DeskData::default()
    }
}

#[test]
fn every_page_keeps_its_margins_white_and_its_columns_apart_on_every_panel() {
    kobo_text::install(DisplayMetrics::for_panel(
        1072,
        1448,
        300,
        TextScale::Default,
    ))
    .expect("the compiled-in type");
    let at = SleepMoment {
        unix: 1_798_270_200,
        offset_minutes: 330,
        time_format: kobo_ui::TimeFormat::Hours24,
    };
    let short = "He is out";
    for (width, height) in PANELS {
        for headlines in [
            &[][..],
            &[LONG][..],
            &[short, LONG, short][..],
            &[LONG; 5][..],
        ] {
            let note = (headlines.len() == 5).then_some("Battery 6%. Charge your Kobo soon.");
            let mut panel = Surface::new(width, height);
            let data = paper(headlines);
            SleepScene::Newspaper.draw_with(&mut panel, false, at, note, &data);
            let ink = |x: usize, y: usize| panel.pixels[y * width + x] < 128;
            let page = width.min(height * 76 / 100);
            let margin = page * 42 / 1000;
            let place = format!("{width}x{height}, {} stories", headlines.len());
            for y in 0..height {
                for x in (0..margin).chain(width - margin..width) {
                    assert!(!ink(x, y), "{place}: ink in the margin at {x},{y}");
                }
            }
            for x in 0..width {
                for y in (0..page * 20 / 1000).chain(height - page * 22 / 1000..height) {
                    assert!(!ink(x, y), "{place}: ink at the edge at {x},{y}");
                }
            }
            // A full measure of black under the name and over the foot,
            // whatever is between them.
            let rules = (0..height)
                .filter(|&y| (margin * 2..width - margin * 2).all(|x| ink(x, y)))
                .count();
            assert!(rules >= 5, "{place}: {rules}");
            // The gutter holds one upright rule. The only other ink in it
            // is a rule that crosses all of it.
            if width < height {
                let gutter = |x: usize| width / 2 - page * 14 / 1000 + x;
                let across = page * 28 / 1000;
                for y in height * 58 / 100..height * 90 / 100 {
                    let marks = (0..across).filter(|&x| ink(gutter(x), y)).count();
                    assert!(
                        marks <= 3 || marks == across,
                        "{place}: words in the gutter at {y}"
                    );
                }
            }
        }
    }
}
