//! What stands behind each thing on a drawn page, so that things side by side
//! are told apart.
//!
//! On a colour panel a book stands on a ground near its own cover's colour.
//! Chosen one at a time those are fine colours and a poor page: two blues
//! touch and are one block, or a red meets a green. So the grounds of a page
//! are taken from one [`Grounds`], which knows what is already beside each.
//!
//! It judges by what a colour panel shows and not by what was sent. The
//! filter over the ink lets through a good deal less colour than a phone or
//! the monitor these pages are drawn on, and no maker publishes how much, so
//! the figure here is a low one: colours that still differ with this little
//! left of them differ with more.
use super::{luma, Accent, Part};

/// How much of a colour's distance from grey is counted on, in percent.
const COLOUR_LEFT: i32 = 30;
/// How far apart two grounds that touch must stay, in CIE L*a*b* units, once
/// only that much colour is left. Two is a difference somebody looking for
/// one finds; this is one nobody has to look for.
const APART: f64 = 12.0;

/// How much the ground behind a book says: the one in hand, one that is part
/// done, one that is not, and nothing at all.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ground {
    Dark,
    Tint,
    Pale,
    Paper,
}

impl Ground {
    /// Its shade, of `accent` on a colour panel. In colour every book has a
    /// ground of its own hue, so paper is as pale a wash as pale is.
    #[must_use]
    pub const fn shade(self, accent: Option<Accent>) -> [u8; 3] {
        match (self, accent) {
            (Self::Dark, None) => [51; 3],
            (Self::Tint, None) => [221; 3],
            (Self::Pale, None) => [238; 3],
            (Self::Paper, None) => [255; 3],
            (Self::Dark, Some(accent)) => accent.shades().strong,
            (Self::Tint, Some(accent)) => accent.shades().tint,
            (Self::Pale | Self::Paper, Some(accent)) => accent.wash(),
        }
    }
}

impl Accent {
    /// The accent nearest a picture in RGB bytes, or `None` when it has next
    /// to no colour in it: an engraving, or a plain scan.
    ///
    /// Weighed by how much colour each pixel has, so a red title on white
    /// paper makes a red picture.
    #[must_use]
    pub fn nearest(rgb: &[u8]) -> Option<Self> {
        let (mut along, mut across, mut colour) = (0_i64, 0_i64, 0_i64);
        // One pixel in seven says as much as all of them do.
        let step = if rgb.len() > 3000 { 7 } else { 1 };
        let mut count = 0_i64;
        for pixel in rgb.chunks_exact(3).step_by(step) {
            let [r, g, b] = [0, 1, 2].map(|n| i64::from(pixel[n]));
            colour += r.max(g).max(b) - r.min(g).min(b);
            // Red, green and blue a third of a turn apart.
            along += 2 * r - g - b;
            across += (g - b) * 1732 / 1000;
            count += 1;
        }
        let colour = colour / count.max(1);
        if colour < 14 {
            return None;
        }
        #[allow(clippy::cast_precision_loss)]
        let hue = (across as f64).atan2(along as f64).to_degrees();
        Some(match hue {
            hue if !(-165.0..160.0).contains(&hue) => Self::Teal,
            hue if hue < -140.0 => Self::Blue,
            hue if hue < -115.0 => Self::Cobalt,
            hue if hue < -30.0 => Self::Purple,
            hue if hue < 14.0 => Self::Red,
            // Paper that has yellowed is brown, not a faint orange.
            hue if hue < 48.0 && colour < 48 => Self::Brown,
            hue if hue < 32.0 => Self::Orange,
            hue if hue < 62.0 => Self::Amber,
            _ => Self::Green,
        })
    }
}

/// Accents that shout when they touch, however dark or light each is.
const LOUD: [(Accent, Accent); 6] = [
    (Accent::Red, Accent::Green),
    (Accent::Red, Accent::Purple),
    (Accent::Orange, Accent::Green),
    (Accent::Orange, Accent::Purple),
    (Accent::Amber, Accent::Purple),
    (Accent::Green, Accent::Purple),
];

/// One thing on a page and what it asks for behind it.
#[derive(Clone, Copy, Debug)]
pub struct Stand {
    pub part: Part,
    pub ground: Ground,
    /// The accent nearest what stands there. It gets that unless a neighbour
    /// is too like it or shouts at it. With none it gets whichever goes best
    /// with the rest.
    pub own: Option<Accent>,
    /// Settles a choice between equals, the same way every time.
    pub seed: u32,
}

/// The shade behind each of `page`, in the same order.
///
/// What is dark is given its own first, for it leads the page, then whatever
/// has a colour of its own, and last what has none: a black and white cover
/// is at home anywhere, and must not turn a brown one yellow by having been
/// there before it.
#[must_use]
pub fn grounds(colour: bool, page: &[Stand]) -> Vec<[u8; 3]> {
    let mut order: Vec<usize> = (0..page.len()).collect();
    order.sort_by_key(|&nth| (page[nth].ground != Ground::Dark, page[nth].own.is_none()));
    let mut taken = Grounds::new(colour);
    let mut shades = vec![[255; 3]; page.len()];
    for nth in order {
        shades[nth] = taken.take(page[nth]);
    }
    shades
}

/// The grounds given out so far. See the module.
#[derive(Debug)]
struct Grounds {
    colour: bool,
    taken: Vec<(Part, Accent, [u8; 3])>,
}

impl Grounds {
    const fn new(colour: bool) -> Self {
        Self {
            colour,
            taken: Vec::new(),
        }
    }

    fn take(&mut self, stand: Stand) -> [u8; 3] {
        let Stand {
            part,
            ground,
            own,
            seed,
        } = stand;
        if !self.colour {
            return ground.shade(None);
        }
        let beside: Vec<(bool, Accent, [u8; 3])> = self
            .taken
            .iter()
            .filter_map(|(other, accent, shade)| {
                touch(part, *other).map(|edge| (edge, *accent, *shade))
            })
            .collect();
        let count = Accent::ALL.len();
        let cost = |(shade, accent): ([u8; 3], Accent)| {
            let own = own.map_or_else(
                || {
                    // As far round the wheel from what is beside it as it
                    // can be, so a page of old engravings is not all brown.
                    let nearest = beside
                        .iter()
                        .map(|(_, other, _)| turn_between(hue(*other), hue(accent)))
                        .min()
                        .unwrap_or(180);
                    let turn = usize::from(accent.wire_value()) + seed as usize % count;
                    (180 - nearest) / 4 + i32::try_from(turn % count).unwrap_or(0)
                },
                |own| turn_between(hue(own), hue(accent)) + i32::from(own != accent),
            );
            // A pale ground and a tint say little apart and may be swapped.
            own + i32::from(shade != ground.shade(Some(accent))) * 20
                + beside
                    .iter()
                    .map(|(edge, other, theirs)| {
                        let far = apart(shade, *theirs);
                        let loud =
                            LOUD.contains(&(accent, *other)) || LOUD.contains(&(*other, accent));
                        let near = i32::from(accent == *other) * 40;
                        near + match edge {
                            true => i32::from(far < APART) * 1000 + i32::from(loud) * 300,
                            // Only a corner of each meets.
                            false => i32::from(far < APART / 2.0) * 200,
                        }
                    })
                    .sum::<i32>()
        };
        let shades: &[Ground] = match ground {
            Ground::Dark => &[Ground::Dark],
            Ground::Tint => &[Ground::Tint, Ground::Pale],
            Ground::Pale | Ground::Paper => &[Ground::Pale, Ground::Tint],
        };
        let (shade, accent) = shades
            .iter()
            .flat_map(|ground| Accent::ALL.map(|accent| (ground.shade(Some(accent)), accent)))
            .min_by_key(|choice| cost(*choice))
            .unwrap_or((ground.shade(None), Accent::Cobalt));
        self.taken.push((part, accent, shade));
        shade
    }
}

/// Whether two parts of a page meet, and if so along an edge and not only at
/// a corner.
fn touch(a: Part, b: Part) -> Option<bool> {
    let across = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let down = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    (across >= 0 && down >= 0).then_some(across > 0 || down > 0)
}

/// Where an accent is on the colour wheel, in degrees.
const fn hue(accent: Accent) -> i32 {
    match accent {
        Accent::Red => 5,
        Accent::Orange => 25,
        Accent::Brown => 32,
        Accent::Amber => 45,
        Accent::Green => 120,
        Accent::Teal => 180,
        Accent::Blue => 213,
        Accent::Cobalt => 218,
        Accent::Purple => 264,
    }
}

fn turn_between(a: i32, b: i32) -> i32 {
    let gap = (a - b).abs();
    gap.min(360 - gap)
}

/// How different two colours look with [`COLOUR_LEFT`] of their colour left.
fn apart(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (a, b) = (lab(muted(a)), lab(muted(b)));
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f64>()
        .sqrt()
}

fn muted(rgb: [u8; 3]) -> [f64; 3] {
    let grey = i32::from(luma(rgb));
    rgb.map(|channel| {
        let left = grey + (i32::from(channel) - grey) * COLOUR_LEFT / 100;
        f64::from(left) / 255.0
    })
}

/// CIE L*a*b* of an sRGB colour, against the panel's own white.
#[allow(clippy::many_single_char_names, reason = "the names these have")]
fn lab(rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = rgb.map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let bend = |t: f64| {
        if t > 0.008_856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let x = bend((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.950_47);
    let y = bend(0.2126 * r + 0.7152 * g + 0.0722 * b);
    let z = bend((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.088_83);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of cells `across` wide, in reading order, with these grounds
    /// and colours of their own.
    fn page(across: i32, wanted: &[(Ground, Option<Accent>)]) -> Vec<(Part, [u8; 3], Accent)> {
        let page: Vec<Stand> = (0..)
            .zip(wanted)
            .map(|(nth, (ground, own))| Stand {
                part: Part::new(nth % across * 500, nth / across * 300, 500, 300),
                ground: *ground,
                own: *own,
                seed: 7,
            })
            .collect();
        let named = |shade: [u8; 3]| {
            let has = |accent: &Accent| {
                let shades = [Ground::Dark, Ground::Tint, Ground::Pale];
                shades
                    .iter()
                    .any(|ground| ground.shade(Some(*accent)) == shade)
            };
            Accent::ALL.into_iter().find(has).expect("an accent")
        };
        page.iter()
            .zip(grounds(true, &page))
            .map(|(stand, shade)| (stand.part, shade, named(shade)))
            .collect()
    }

    fn assert_apart(page: &[(Part, [u8; 3], Accent)]) {
        for (nth, (part, shade, accent)) in page.iter().enumerate() {
            for (other, theirs, their) in &page[..nth] {
                if touch(*part, *other) == Some(true) {
                    let far = apart(*shade, *theirs);
                    assert!(far >= APART, "{accent:?} by {their:?}: {far}");
                    let loud =
                        LOUD.contains(&(*accent, *their)) || LOUD.contains(&(*their, *accent));
                    assert!(!loud, "{accent:?} by {their:?} shouts");
                }
            }
        }
    }

    #[test]
    fn a_page_of_books_with_covers_of_one_colour_is_still_told_apart() {
        for own in Accent::ALL {
            let shelf = [
                (Ground::Dark, Some(own)),
                (Ground::Tint, Some(own)),
                (Ground::Pale, Some(own)),
                (Ground::Pale, Some(own)),
                (Ground::Pale, Some(own)),
                (Ground::Tint, Some(own)),
                (Ground::Pale, Some(own)),
                (Ground::Pale, Some(own)),
            ];
            assert_apart(&page(2, &shelf));
            assert_apart(&page(1, &shelf[..6]));
        }
    }

    #[test]
    fn every_pair_of_covers_makes_a_page_that_neither_blurs_nor_shouts() {
        for a in Accent::ALL {
            for b in Accent::ALL {
                for ground in [Ground::Tint, Ground::Pale] {
                    assert_apart(&page(2, &[(Ground::Dark, Some(a)), (ground, Some(b))]));
                    assert_apart(&page(2, &[(ground, Some(a)), (ground, Some(b))]));
                }
            }
        }
    }

    #[test]
    fn a_book_keeps_its_own_colour_when_nothing_beside_it_objects() {
        for own in Accent::ALL {
            assert_eq!(page(1, &[(Ground::Dark, Some(own))])[0].2, own);
        }
        let two = page(
            1,
            &[
                (Ground::Dark, Some(Accent::Green)),
                (Ground::Pale, Some(Accent::Amber)),
            ],
        );
        assert_eq!((two[0].2, two[1].2), (Accent::Green, Accent::Amber));
    }

    #[test]
    fn a_cover_with_no_colour_gives_way_to_the_ones_that_have_one() {
        let shelf = page(
            2,
            &[
                (Ground::Dark, Some(Accent::Green)),
                (Ground::Tint, None),
                (Ground::Pale, Some(Accent::Brown)),
                (Ground::Pale, Some(Accent::Amber)),
                (Ground::Pale, None),
            ],
        );
        assert_apart(&shelf);
        assert_eq!((shelf[2].2, shelf[3].2), (Accent::Brown, Accent::Amber));
        assert!(![Accent::Green, Accent::Amber].contains(&shelf[1].2));
    }

    #[test]
    fn parts_that_only_meet_at_a_corner_are_not_beside_each_other() {
        let at = |x, y| Part::new(x, y, 10, 10);
        assert_eq!(touch(at(0, 0), at(10, 0)), Some(true));
        assert_eq!(touch(at(0, 0), at(0, 10)), Some(true));
        assert_eq!(touch(at(0, 0), at(10, 10)), Some(false));
        assert_eq!(touch(at(0, 0), at(11, 0)), None);
    }

    #[test]
    fn a_grey_panel_gets_greys_and_nothing_is_weighed() {
        let stand = |ground, own| Stand {
            part: Part::new(0, 0, 10, 10),
            ground,
            own,
            seed: 1,
        };
        let page = [
            stand(Ground::Dark, None),
            stand(Ground::Pale, Some(Accent::Red)),
        ];
        assert_eq!(grounds(false, &page), [[51; 3], [238; 3]]);
    }

    #[test]
    fn a_picture_with_no_colour_in_it_has_no_accent() {
        assert_eq!(Accent::nearest(&[120, 122, 119].repeat(50)), None);
        assert_eq!(Accent::nearest(&[]), None);
        assert_eq!(
            Accent::nearest(&[200, 30, 30].repeat(50)),
            Some(Accent::Red)
        );
        assert_eq!(
            Accent::nearest(&[230, 210, 40].repeat(50)),
            Some(Accent::Amber)
        );
        assert_eq!(
            Accent::nearest(&[30, 60, 160].repeat(50)),
            Some(Accent::Cobalt)
        );
        assert_eq!(
            Accent::nearest(&[215, 200, 180].repeat(50)),
            Some(Accent::Brown)
        );
    }
}
