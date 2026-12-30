//! A single, static handoff page. No status bar or progress animation survives
//! a reboot, so there is no changing information to leave behind on the panel.
use super::{
    draw_text_in, measure_text_in, tone, Accent, Appearance, Face, FontSize, Rect, Scheme, Surface,
};

/// Render with optional page edges so the two treatments can be compared
/// on identical panels. Coordinates scale with the shorter side.
pub fn draw_restart(surface: &mut Surface, scheme: Scheme, edges: bool) {
    draw_restart_with_appearance(surface, scheme, edges, Appearance::Grey);
}

/// Keep the message in ink. Only the page edges take the launch mark's blue.
pub fn draw_restart_with_appearance(
    surface: &mut Surface,
    scheme: Scheme,
    edges: bool,
    appearance: Appearance,
) {
    draw_restart_message(surface, scheme, edges, appearance, "Restarting your Kobo");
}

/// Measure the localized message before choosing the type size.
pub fn draw_restart_message(
    surface: &mut Surface,
    scheme: Scheme,
    edges: bool,
    appearance: Appearance,
    words: &str,
) {
    let panel_width = surface.width as i32;
    let panel_height = surface.height as i32;
    let clip = Rect {
        x: 0,
        y: 0,
        width: panel_width,
        height: panel_height,
    };
    surface.clear(tone::PAPER);
    if edges {
        // A few leaves seen edge-on. Each curve runs off the panel, with
        // clear paper between strokes even on a low resolution reader.
        let span = panel_width.min(panel_height);
        // The colour filter lies over the ink at half its resolution, and a
        // line it cannot get several samples across comes out grey. So in
        // colour there are fewer leaves, each thick enough to be blue, with
        // the paper between them kept as wide as they are.
        let colour = appearance == Appearance::Colour;
        let (stroke, step) = if colour {
            (f64::from(span) / 170.0, 2)
        } else {
            (f64::from(span) / 520.0, 1)
        };
        for n in (0..7).step_by(step) {
            let reach = span * (47 - n * 4) / 100;
            let rise = span * (17 + n * 3) / 100;
            for x in 0..reach {
                let fraction = f64::from(x) / f64::from(reach);
                let y = f64::from(panel_height)
                    - f64::from(rise) * (1.0 - fraction).powi(3)
                    - f64::from(span) * 0.06 * (1.0 - fraction);
                // A column cuts a steep line at a slant. Left alone, that
                // thinned every leaf to a hair where it leaves the panel,
                // which is where most of the blue is.
                let stroke = if colour {
                    let slope = (3.0 * f64::from(rise) * (1.0 - fraction).powi(2)
                        + f64::from(span) * 0.06)
                        / f64::from(reach);
                    stroke * slope.hypot(1.0)
                } else {
                    stroke
                };
                for dy in -1..=(stroke.ceil() as i32 + 1) {
                    let line = y.floor() as i32 + dy;
                    if line < 0 || line >= panel_height {
                        continue;
                    }
                    let coverage = (f64::from(line + 1).min(y + stroke) - f64::from(line).max(y))
                        .clamp(0.0, 1.0);
                    let ink = 255 - ((coverage * 12.0).round() as u8) * 17;
                    for (col, row) in [(x, line), (panel_width - 1 - x, panel_height - 1 - line)] {
                        if colour {
                            surface.blend_colour(
                                col,
                                row,
                                Accent::Cobalt.shades().strong,
                                (coverage * 255.0).round() as u8,
                            );
                        } else {
                            let index = row as usize * surface.width + col as usize;
                            surface.pixels[index] = surface.pixels[index].min(ink);
                        }
                    }
                }
            }
        }
    }
    let size = [FontSize::Heading, FontSize::Title, FontSize::Body]
        .into_iter()
        .find(|&s| measure_text_in(words, s, Face::Text).0 <= panel_width * 85 / 100)
        .unwrap_or(FontSize::Body);
    let (width, height) = measure_text_in(words, size, Face::Text);
    draw_text_in(
        surface,
        words,
        (panel_width - width) / 2,
        (panel_height - height) / 2,
        size,
        Face::Text,
        tone::INK,
        clip,
    );
    if scheme == Scheme::Dark {
        surface.reverse(clip, &[]);
    }
}
