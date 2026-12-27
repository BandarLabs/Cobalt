//! What the faces of every script take in time and memory, printed for the
//! notes. It checks nothing, so it only runs when asked for:
//! `cargo test --release -p kobo-text --test every_script_cost -- --ignored --nocapture`

use kobo_text::SystemFonts;
use kobo_ui::{Face, FontSize, Typesetter, CLARA_BW_METRICS};
use std::time::Instant;

const LANGUAGES: &str = include_str!("../../kobo-paint/src/fonts/tests/languages.txt");

#[test]
#[ignore = "prints measurements"]
fn what_each_script_takes_the_first_time_and_after() {
    kobo_text::enable_every_script();
    let fonts = SystemFonts::discover(CLARA_BW_METRICS).unwrap();
    let draw = |text: &str| {
        let from = Instant::now();
        let _ = fonts.measure(text, FontSize::Body, Face::Reading);
        fonts.draw(text, 0, 0, FontSize::Body, Face::Reading, &mut |_, _, _| {});
        from.elapsed().as_micros()
    };
    // One language alone tells how much memory it takes: with
    // `KOBO_LANGUAGE=ko` before it and the size of the process after it.
    let only = std::env::var("KOBO_LANGUAGE").ok();
    draw("Latin and \u{2713}");
    for line in LANGUAGES
        .lines()
        .chain(["emoji|\u{1f600} \u{1f44d}\u{1f3fd}"])
    {
        let (language, text) = line.split_once('|').unwrap();
        if only.as_deref().is_some_and(|only| only != language) {
            continue;
        }
        println!(
            "{language}: first {} us, then {} us",
            draw(text),
            draw(text)
        );
    }
}

#[test]
#[ignore = "prints measurements"]
fn how_wide_the_letters_of_each_script_are() {
    kobo_text::enable_every_script();
    let fonts = SystemFonts::discover(CLARA_BW_METRICS).unwrap();
    let em = f64::from(fonts.em(FontSize::Body, Face::Reading));
    for line in LANGUAGES.lines() {
        let (language, text) = line.split_once('|').unwrap();
        for word in text.split(' ').filter(|w| w.chars().any(|c| c > '\u{58f}')) {
            let wide = f64::from(fonts.measure(word, FontSize::Body, Face::Reading).0) / em;
            let nominal: f64 = word.chars().map(|c| f64::from(c.len_utf8() > 0)).sum();
            println!(
                "{language} {word} {:.2} for {nominal} letters: {:.2}",
                wide,
                wide / nominal
            );
        }
    }
}
