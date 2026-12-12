//! Every panel of the stock reader, opened on every supported reader, upright
//! and on its side, at each interface size: nothing may be cut off, pushed
//! below the content area or refused by the renderer.
//!
//! Run in a process of its own because it installs the real faces.
//! `KOBO_DEVICE_SHOTS=<dir>` also writes each screen as a PNG to look at.

use kobo_doc::{Block, Contents, Document};
use kobo_stock_read::{action, display, turns, Memory, Reader};
use kobo_ui::{Chrome, DiagnosticSeverity, DisplayMetrics, PictureCache, Surface, TextScale};

fn novel() -> Document {
    let sentence = "The path follows the water past a low stone wall, and a wooden bench faces the bend where the reeds move. ";
    let mut blocks = vec![Block::Heading {
        level: 1,
        text: "The Weir".into(),
    }];
    blocks.extend((0..40).map(|n| Block::Paragraph(sentence.repeat(1 + (n * 7) % 9))));
    Document {
        contents: vec![Contents {
            title: "The Weir".into(),
            block: 0,
            depth: 0,
        }],
        blocks,
        ..Document::default()
    }
}

/// The panels a reader can open, each as the taps that open it.
const PANELS: &[(&str, &[&str])] = &[
    ("page", &[]),
    ("controls", &[action::CONTROLS]),
    ("light", &[action::CONTROLS, action::LIGHT]),
    ("type", &[action::CONTROLS, action::TYPE]),
    ("settings", &[action::CONTROLS, action::SETTINGS]),
    ("stats", &[action::CONTROLS, action::STATS]),
    ("more", &[action::CONTROLS, action::MORE]),
    ("display", &[action::CONTROLS, action::MORE, display::OPEN]),
    ("turns", &[action::CONTROLS, action::SETTINGS, turns::OPEN]),
    ("contents", &[action::CONTROLS, action::CONTENTS]),
    ("highlights", &[action::CONTROLS, action::HIGHLIGHTS]),
];

#[test]
fn every_panel_fits_every_supported_reader_upright_and_on_its_side() {
    let shots = std::env::var_os("KOBO_DEVICE_SHOTS").map(std::path::PathBuf::from);
    // `KOBO_DEVICE_ONLY=<part of a name>` checks only the screens it names,
    // and prints where everything on them was laid out.
    let only = std::env::var("KOBO_DEVICE_ONLY").ok();
    let mut failures = Vec::new();
    for profile in kobo_profile::SUPPORTED_PROFILES {
        let (w, h) = (
            i32::try_from(profile.width).unwrap(),
            i32::try_from(profile.height).unwrap(),
        );
        for (way, (width, height)) in [("portrait", (w, h)), ("landscape", (h, w))] {
            for scale in [TextScale::Default, TextScale::Large, TextScale::ExtraLarge] {
                let metrics = DisplayMetrics::for_panel(
                    width,
                    height,
                    i32::from(profile.pixels_per_inch),
                    scale,
                );
                kobo_text::install(metrics).unwrap();
                for (panel, taps) in PANELS {
                    let name = format!("{}-{way}-{}-{panel}", profile.id, scale.percent());
                    if only
                        .as_ref()
                        .is_some_and(|only| !name.contains(only.as_str()))
                    {
                        continue;
                    }
                    let screen = kobo_ui::with_text_scale(scale, || {
                        let mut reader = Reader::open(novel(), Memory::default(), &metrics);
                        // A colour panel's Display panel has a row more.
                        let colour = profile.id.contains("colour");
                        reader.set_display(display::Display::default(), colour);
                        reader.forward();
                        reader.forward();
                        for tap in *taps {
                            reader.act(tap, &metrics);
                        }
                        reader.screen("The Weir")
                    });
                    let errors: Vec<String> =
                        kobo_ui::with_text_scale(scale, || screen.validate(&metrics))
                            .into_iter()
                            .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                            .map(|issue| issue.to_string())
                            .collect();
                    if only.is_some() {
                        let laid = kobo_ui::with_text_scale(scale, || {
                            screen.diagnostics(&metrics, &Chrome::with_back(true))
                        });
                        println!("== {name} content {:?}", laid.layout.content);
                        for node in &laid.layout.nodes {
                            println!(
                                "  {:>3} {:?} {:?} {:?}",
                                node.id.0, node.rect, node.kind, node.text_lines
                            );
                        }
                        for issue in &laid.issues {
                            println!("  ! {issue}");
                        }
                    }
                    if !errors.is_empty() {
                        failures.push(format!("{name}: {}", errors.join("; ")));
                    }
                    if let Some(dir) = &shots {
                        let mut surface = Surface::new(
                            usize::try_from(width).unwrap(),
                            usize::try_from(height).unwrap(),
                        );
                        kobo_ui::with_text_scale(scale, || {
                            kobo_ui::render_all(
                                &screen,
                                &metrics,
                                &Chrome::with_back(true),
                                &PictureCache::new(1 << 20),
                                &mut surface,
                                None,
                            );
                        });
                        let png = kobo_image::encode_png_grey(
                            u32::try_from(surface.width).unwrap(),
                            u32::try_from(surface.height).unwrap(),
                            &surface.pixels,
                        )
                        .unwrap();
                        std::fs::create_dir_all(dir).unwrap();
                        std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
