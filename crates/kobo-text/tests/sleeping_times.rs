//! The pictures a sleeping reader shows, drawn in the reader's own faces:
//! every one that writes a time writes it the way the owner chose.

use kobo_ui::{DeskData, DisplayMetrics, SleepMoment, SleepScene, Surface, TextScale, TimeFormat};

#[test]
fn every_scene_that_writes_a_time_follows_the_owners_choice() {
    use SleepScene as S;
    kobo_text::install(DisplayMetrics::for_panel(
        1072,
        1448,
        300,
        TextScale::default(),
    ))
    .expect("the reader's faces");
    for scene in [S::Weather, S::Daylight, S::Sky, S::Agenda, S::MoonsPaper] {
        let draw = |time_format| {
            let mut panel = Surface::new(536, 724);
            let at = SleepMoment {
                unix: 1_798_741_800,
                offset_minutes: 330,
                time_format,
            };
            scene.draw_with(&mut panel, false, at, None, &DeskData::preview(scene));
            panel.pixels
        };
        assert!(
            draw(TimeFormat::Hours24) != draw(TimeFormat::Hours12),
            "{scene:?} writes the same time either way"
        );
    }
}
