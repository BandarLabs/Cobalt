//! Renders a sleeping picture that is drawn afresh at each sleep to a file,
//! in the faces a reader draws it in, so it can be looked at without one.
//!
//! `sleep_scene <out.ppm> <width> <height> <grey|colour> <scene name> <unix> <offset minutes> [note]`
//!
//! `KOBO_TIME_FORMAT=12` in the environment writes its times in 12-hour form.

use kobo_ui::{DisplayMetrics, SleepMoment, SleepScene, Surface};
use std::io::Write as _;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [out, width, height, panel, scene, unix, offset, rest @ ..] = arguments.as_slice() else {
        return Err("see the top of this file for the arguments".into());
    };
    let (width, height): (usize, usize) = (width.parse()?, height.parse()?);
    kobo_text::install(DisplayMetrics::for_panel(
        i32::try_from(width)?,
        i32::try_from(height)?,
        300,
        kobo_ui::TextScale::default(),
    ))?;
    let mut surface = Surface::new(width, height);
    let scene = SleepScene::from_name(scene).ok_or("no scene has that name")?;
    let data = if rest.first().is_some_and(|name| name == "--preview") {
        kobo_ui::DeskData::preview(scene)
    } else {
        kobo_ui::DeskData::default()
    };
    scene.draw_with(
        &mut surface,
        panel == "colour",
        SleepMoment {
            unix: unix.parse()?,
            offset_minutes: offset.parse()?,
            time_format: std::env::var("KOBO_TIME_FORMAT")
                .ok()
                .and_then(|word| kobo_ui::TimeFormat::from_word(&word))
                .unwrap_or_default(),
        },
        rest.first()
            .filter(|arg| *arg != "--preview")
            .map(String::as_str),
        &data,
    );
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    if let Some(plane) = &surface.chroma {
        write!(file, "P6\n{width} {height}\n255\n")?;
        file.write_all(plane)?;
    } else {
        write!(file, "P5\n{width} {height}\n255\n")?;
        file.write_all(&surface.pixels)?;
    }
    Ok(())
}
