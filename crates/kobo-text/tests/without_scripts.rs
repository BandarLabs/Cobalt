//! What a program without the faces of every script makes of their letters: it
//! has to cut its pages for what the runtime draws, which has them.

use kobo_text::SystemFonts;
use kobo_ui::{Face, FontSize, Typesetter, CLARA_BW_METRICS};

#[test]
fn letters_that_only_the_runtime_draws_are_measured_about_as_wide_as_it_draws_them() {
    // The same faces measure first without the other scripts and then with
    // them, so this is the only test here.
    let texts = [
        "\u{bb0f}\u{b290} \u{c778}\u{ac04}\u{c740} \u{d0dc}\u{c5b4}\u{b0a0} \u{b54c}\u{bd80}\u{d130}",
        "\u{e40}\u{e23}\u{e32}\u{e17}\u{e38}\u{e01}\u{e04}\u{e19}\u{e40}\u{e01}\u{e34}\u{e14}",
        "\u{938}\u{92d}\u{940} \u{92e}\u{928}\u{941}\u{937}\u{94d}\u{92f}\u{94b}\u{902}",
        "\u{5db}\u{5dc} \u{5d1}\u{5e0}\u{5d9} \u{5d4}\u{5d0}\u{5d3}\u{5dd}",
        "\u{4eba}\u{4eba}\u{751f}\u{800c}\u{81ea}\u{7531}",
        "\u{1f600}\u{1f44d}\u{1f3fd}",
    ];
    let fonts = SystemFonts::discover(CLARA_BW_METRICS).unwrap();
    let wide = |text: &str| f64::from(fonts.measure(text, FontSize::Body, Face::Reading).0);
    let before = texts.map(wide);
    kobo_text::enable_every_script();
    for (text, guess) in texts.iter().zip(before) {
        let real = wide(text);
        assert!(
            guess >= real * 0.97 && guess <= real * 1.25,
            "{text}: {guess} for {real}"
        );
    }
}
