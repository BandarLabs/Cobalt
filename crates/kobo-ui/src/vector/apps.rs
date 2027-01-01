//! App marks use a lighter stroke at launcher sizes than small toolbar glyphs.
use super::{shapes, Glyph, Path, Shape};

fn stroke(path: Path) -> Shape {
    Shape::Stroke { path, width: 60 }
}
fn bar(x: i32, y: i32, w: i32, h: i32) -> Shape {
    Shape::Fill(Path::rounded(x, y, w, h, 18))
}

/// A few applications share a generic manifest glyph. Keep their launcher
/// marks distinct without changing the glyphs used by ordinary controls.
pub(crate) fn app_mark(id: &str, glyph: Glyph) -> Vec<Shape> {
    let mut paths = match id {
        "browser" => icon(Glyph::Globe),
        "tailscale" => {
            let mut dots = Vec::new();
            for i in 0..9 {
                let dot = Path::circle(190 + 310 * (i % 3), 190 + 310 * (i / 3), 95);
                dots.push(if (3..=5).contains(&i) || i == 7 {
                    Shape::Fill(dot)
                } else {
                    Shape::Stroke {
                        path: dot,
                        width: 36,
                    }
                });
            }
            dots
        }
        "draft" => vec![
            stroke(
                Path::new()
                    .move_to(104, 764)
                    .line_to(714, 154)
                    .quad_to(793, 75, 872, 154)
                    .quad_to(951, 233, 872, 312)
                    .line_to(262, 922)
                    .line_to(63, 962)
                    .close(),
            ),
            stroke(Path::line(616, 252, 774, 410)),
            Shape::Fill(
                Path::new()
                    .move_to(104, 764)
                    .line_to(262, 922)
                    .line_to(63, 962)
                    .close(),
            ),
            bar(462, 865, 450, 42),
        ],
        "hn" => vec![
            stroke(
                Path::new()
                    .move_to(119, 134)
                    .line_to(119, 858)
                    .line_to(882, 858),
            ),
            stroke(
                Path::new()
                    .move_to(247, 624)
                    .line_to(470, 393)
                    .line_to(625, 509)
                    .line_to(884, 192),
            ),
            stroke(
                Path::new()
                    .move_to(671, 192)
                    .line_to(884, 192)
                    .line_to(884, 405),
            ),
        ],
        _ => icon(glyph),
    };
    // A stroke designed for a small control gets heavy at twice the size.
    // Keep fine interior detail, and leave the original toolbar glyph alone.
    for shape in &mut paths {
        if let Shape::Stroke { width, .. } = shape {
            *width = (*width).min(42);
        }
    }
    paths
}

pub(crate) fn icon(glyph: Glyph) -> Vec<Shape> {
    match glyph {
        Glyph::Globe => vec![
            stroke(Path::circle(500, 500, 432)),
            stroke(
                Path::new()
                    .move_to(254, 746)
                    .line_to(397, 397)
                    .line_to(746, 254)
                    .line_to(603, 603)
                    .close(),
            ),
            Shape::Fill(
                Path::new()
                    .move_to(397, 397)
                    .line_to(746, 254)
                    .line_to(603, 603)
                    .close(),
            ),
        ],
        Glyph::House => vec![
            stroke(
                Path::new()
                    .move_to(58, 444)
                    .line_to(500, 82)
                    .line_to(942, 444),
            ),
            stroke(
                Path::new()
                    .move_to(154, 371)
                    .line_to(154, 888)
                    .line_to(846, 888)
                    .line_to(846, 371),
            ),
            bar(685, 147, 121, 174),
            bar(355, 446, 120, 120),
            bar(525, 446, 120, 120),
            bar(355, 616, 120, 120),
            bar(525, 616, 120, 120),
        ],
        Glyph::Remote => pads(),
        Glyph::Photo => vec![
            stroke(Path::rounded(66, 135, 868, 730, 90)),
            stroke(Path::circle(680, 345, 70)),
            stroke(
                Path::new()
                    .move_to(75, 751)
                    .line_to(380, 421)
                    .line_to(694, 865),
            ),
            stroke(
                Path::new()
                    .move_to(551, 656)
                    .line_to(725, 505)
                    .line_to(934, 738),
            ),
        ],
        Glyph::News => vec![
            stroke(
                Path::new()
                    .move_to(85, 245)
                    .line_to(85, 805)
                    .quad_to(85, 899, 183, 899)
                    .line_to(825, 899)
                    .quad_to(915, 899, 915, 804)
                    .line_to(915, 106)
                    .line_to(234, 106)
                    .line_to(234, 779)
                    .quad_to(234, 898, 158, 898),
            ),
            bar(330, 244, 478, 48),
            stroke(Path::rounded(350, 430, 158, 158, 12)),
            bar(584, 424, 225, 44),
            bar(584, 564, 225, 44),
            bar(330, 711, 478, 44),
        ],
        Glyph::Rss => vec![
            Shape::Fill(Path::circle(197, 803, 71)),
            wave(457),
            wave(743),
        ],
        Glyph::CellGrid => vec![
            stroke(Path::rounded(99, 99, 802, 802, 42)),
            stroke(Path::line(366, 99, 366, 901)),
            stroke(Path::line(634, 99, 634, 901)),
            stroke(Path::line(99, 366, 901, 366)),
            stroke(Path::line(99, 634, 901, 634)),
            bar(438, 174, 122, 122),
            bar(707, 440, 122, 122),
            bar(171, 706, 122, 122),
        ],
        Glyph::Checklist => vec![
            stroke(Path::rounded(151, 133, 698, 797, 90)),
            bar(341, 76, 318, 106),
            Shape::Stroke {
                path: Path::new()
                    .move_to(310, 553)
                    .line_to(450, 691)
                    .line_to(706, 395),
                width: 98,
            },
        ],
        _ => shapes(glyph),
    }
}
fn wave(radius: i32) -> Shape {
    let k = radius * 414 / 1000;
    let mid = radius * 707 / 1000;
    Shape::Stroke {
        path: Path::new()
            .move_to(130, 870 - radius)
            .quad_to(130 + k, 870 - radius, 130 + mid, 870 - mid)
            .quad_to(130 + radius, 870 - k, 130 + radius, 870),
        width: 119,
    }
}
fn pads() -> Vec<Shape> {
    let mut keys = vec![stroke(Path::rounded(61, 189, 878, 622, 100))];
    for i in 0..6 {
        let key = Path::rounded(173 + i % 3 * 243, 294 + i / 3 * 240, 168, 168, 34);
        keys.push(if i == 0 || i == 4 {
            Shape::Fill(key)
        } else {
            Shape::Stroke {
                path: key,
                width: 44,
            }
        });
    }
    keys
}
