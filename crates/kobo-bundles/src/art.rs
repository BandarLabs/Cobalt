//! The pictures, and the one way they reach a panel.
//!
//! The original illustrations are John Tenniel's wood engravings for the two Alice books, cut in
//! 1865 and 1871 to be printed as black lines on paper, which is still what
//! an ink panel does best. Each is kept once as a small PNG holding ink, paper
//! and a few flat tints. A greyscale reader is shown the ink on the paper and
//! nothing else, as the books were printed. A colour reader is shown the
//! tints too: its filter has half the detail of the ink under it, so flat
//! colour behind sharp line is the one kind of picture it loses nothing of.
//!
//! A picture is cut to the shape a screen has room for and averaged down to
//! exactly the pixels it will cover, so the renderer never scales it again
//! and an edge is as sharp as the type beside it.

/// One picture, named for what it shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Art {
    /// The Mad Tea-Party.
    Tea,
    /// The country laid out like a chessboard.
    Country,
    /// Alice and the black kitten in the armchair.
    Armchair,
    /// The Mock Turtle telling his story.
    Turtle,
    /// Humpty Dumpty, who can explain any word.
    Humpty,
    /// The chessmen, two and two.
    Chessmen,
    /// The passenger in white paper, with his newspaper.
    Train,
    /// The White Rabbit and his watch.
    Rabbit,
    /// The footmen handing over a letter.
    Footmen,
    Bookplate,
    Nook,
    Starters,
    Wren,
}

/// A picture cut for one place on one panel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Grey pixels, row by row.
    pub grey: Vec<u8>,
    /// The same in three bytes a pixel, where colour was asked for.
    pub colour: Option<Vec<u8>>,
}

/// How a picture meets a shape that is not its own.
#[derive(Clone, Copy)]
enum Fit {
    /// All of it, on paper. For a vignette set straight on the page.
    Whole,
    /// Close in, and edge to edge. `near` is what to show when the shape
    /// allows it: left, top, right and bottom. `eye` is what stays in view
    /// when it does not, which is a face.
    Close {
        near: [usize; 4],
        eye: (usize, usize),
    },
}

impl Art {
    pub const ALL: [Self; 13] = [
        Self::Tea,
        Self::Country,
        Self::Armchair,
        Self::Turtle,
        Self::Humpty,
        Self::Chessmen,
        Self::Train,
        Self::Rabbit,
        Self::Footmen,
        Self::Bookplate,
        Self::Nook,
        Self::Starters,
        Self::Wren,
    ];

    const fn packed(self) -> &'static [u8] {
        match self {
            Self::Bookplate => include_bytes!("../art/bookplate.png"),
            Self::Nook => include_bytes!("../art/nook.png"),
            Self::Starters => include_bytes!("../art/starters.png"),
            Self::Wren => include_bytes!("../art/wren.png"),
            Self::Tea => include_bytes!("../art/tea.png"),
            Self::Country => include_bytes!("../art/country.png"),
            Self::Armchair => include_bytes!("../art/armchair.png"),
            Self::Turtle => include_bytes!("../art/turtle.png"),
            Self::Humpty => include_bytes!("../art/humpty.png"),
            Self::Chessmen => include_bytes!("../art/chessmen.png"),
            Self::Train => include_bytes!("../art/train.png"),
            Self::Rabbit => include_bytes!("../art/rabbit.png"),
            Self::Footmen => include_bytes!("../art/footmen.png"),
        }
    }

    const fn fit(self) -> Fit {
        let (near, eye) = match self {
            Self::Tea
            | Self::Country
            | Self::Armchair
            | Self::Bookplate
            | Self::Nook
            | Self::Starters
            | Self::Wren => return Fit::Whole,
            Self::Turtle => ([0, 20, 1320, 680], (800, 215)),
            Self::Humpty => ([60, 0, 1290, 660], (560, 215)),
            Self::Chessmen => ([80, 60, 1010, 560], (540, 330)),
            Self::Train => ([20, 90, 1310, 720], (660, 320)),
            Self::Rabbit => ([180, 0, 1060, 900], (560, 430)),
            Self::Footmen => ([0, 150, 1320, 863], (640, 390)),
        };
        Fit::Close { near, eye }
    }

    /// Whether a cut reaches every edge of the shape it is given, and so wants
    /// a rule round it. The others are vignettes, with paper about them.
    #[must_use]
    pub const fn fills(self) -> bool {
        matches!(self.fit(), Fit::Close { .. })
    }

    /// The picture at exactly `width` by `height` pixels, with its tints when
    /// the panel can show them.
    #[must_use]
    pub fn cut(self, width: u32, height: u32, colour: bool) -> Option<Picture> {
        let out = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
        if out.0 == 0 || out.1 == 0 || out.0 > 4096 || out.1 > 4096 {
            return None;
        }
        let whole = kobo_image::decode_for_panel(self.packed(), colour).ok()?;
        let size = (
            usize::try_from(whole.width()).ok()?,
            usize::try_from(whole.height()).ok()?,
        );
        let (at, cut) = self.window(size, out);
        let (mut grey, tints) = whole.into_planes();
        let rgb = tints.map(|rgb| shrink::<3>(&rgb, size, at, cut, out));
        // A tint is somewhere between ink and paper, and on this panel it is
        // paper.
        for level in &mut grey {
            *level = if *level == 0 { 0 } else { 255 };
        }
        Some(Picture {
            width,
            height,
            grey: shrink::<1>(&grey, size, at, cut, out),
            colour: rgb,
        })
    }

    /// Where a cut of this shape starts in the picture, and how much of it it
    /// takes. Only a whole picture's may reach past the edge, onto paper.
    fn window(
        self,
        (whole_w, whole_h): (usize, usize),
        (w, h): (usize, usize),
    ) -> ((i64, i64), (usize, usize)) {
        // The smallest window of the asked shape that holds a box this size.
        let holding = |need_w: usize, need_h: usize| {
            if need_w * h >= need_h * w {
                (need_w, (need_w * h).div_ceil(w))
            } else {
                ((need_h * w).div_ceil(h), need_h)
            }
        };
        match self.fit() {
            Fit::Whole => {
                let cut = holding(whole_w, whole_h);
                let start = |whole: usize, cut: usize| (signed(whole) - signed(cut)) / 2;
                ((start(whole_w, cut.0), start(whole_h, cut.1)), cut)
            }
            Fit::Close { near, eye } => {
                let [left, top, right, bottom] = near;
                // Nothing is enlarged while there is more picture to show.
                let (hold_w, hold_h) = holding(
                    (right - left).max(w.min(whole_w)),
                    (bottom - top).max(h.min(whole_h)),
                );
                // The largest of this shape there is, where the box asks for
                // more than that.
                let (cut_w, cut_h) = if hold_w <= whole_w && hold_h <= whole_h {
                    (hold_w, hold_h)
                } else if whole_w * h <= whole_h * w {
                    (whole_w, (whole_w * h / w).max(1))
                } else {
                    ((whole_h * w / h).max(1), whole_h)
                };
                // On the box where all of it fits, on the eye where it does
                // not, and never past the edge.
                let start = |low: usize, high: usize, eye: usize, cut: usize, whole: usize| {
                    let middle = if cut >= high - low {
                        (low + high) / 2
                    } else {
                        eye
                    };
                    (signed(middle) - signed(cut / 2)).clamp(0, signed(whole - cut))
                };
                (
                    (
                        start(left, right, eye.0, cut_w, whole_w),
                        start(top, bottom, eye.1, cut_h, whole_h),
                    ),
                    (cut_w, cut_h),
                )
            }
        }
    }
}

fn signed(pixels: usize) -> i64 {
    i64::try_from(pixels).unwrap_or(i64::MAX)
}

/// Which source pixels one output pixel covers and by how much of each, in
/// 1/256ths of a source pixel, and how much of it lies on the paper outside.
struct Span {
    pixels: Vec<(usize, u32)>,
    paper: u32,
}

fn spans(start: i64, cut: usize, out: usize, whole: usize) -> Vec<Span> {
    (0..out)
        .map(|at| {
            let from = at * cut * 256 / out;
            let to = ((at + 1) * cut * 256 / out).max(from + 1);
            let mut span = Span {
                pixels: Vec::new(),
                paper: 0,
            };
            for pixel in from / 256..=(to - 1) / 256 {
                let covered = to.min((pixel + 1) * 256) - from.max(pixel * 256);
                let covered = u32::try_from(covered).unwrap_or(0);
                match usize::try_from(start + signed(pixel)) {
                    Ok(source) if source < whole => span.pixels.push((source, covered)),
                    _ => span.paper += covered,
                }
            }
            span
        })
        .collect()
}

/// Averages the part of the picture at `at`, `cut` pixels large, down to
/// `out` pixels: whole source rows first, then across, so each source pixel
/// is read once for the rows it is in and not once for every weight.
fn shrink<const CHANNELS: usize>(
    samples: &[u8],
    whole: (usize, usize),
    at: (i64, i64),
    cut: (usize, usize),
    out: (usize, usize),
) -> Vec<u8> {
    let across = spans(at.0, cut.0, out.0, whole.0);
    let down = spans(at.1, cut.1, out.1, whole.1);
    let stride = whole.0 * CHANNELS;
    let mut averaged = Vec::with_capacity(out.0 * out.1 * CHANNELS);
    let mut summed = vec![0_u32; stride];
    for rows in &down {
        summed.fill(rows.paper * 255);
        let mut tall = rows.paper;
        for &(row, part) in &rows.pixels {
            tall += part;
            for (sum, &sample) in summed.iter_mut().zip(&samples[row * stride..][..stride]) {
                *sum += part * u32::from(sample);
            }
        }
        for columns in &across {
            let wide = columns.pixels.iter().map(|&(_, part)| part).sum::<u32>() + columns.paper;
            let weight = (u64::from(tall) * u64::from(wide)).max(1);
            let paper = u64::from(columns.paper) * u64::from(tall) * 255;
            for channel in 0..CHANNELS {
                let ink: u64 = columns
                    .pixels
                    .iter()
                    .map(|&(column, part)| {
                        u64::from(part) * u64::from(summed[column * CHANNELS + channel])
                    })
                    .sum();
                let level = (ink + paper + weight / 2) / weight;
                averaged.push(u8::try_from(level).unwrap_or(255));
            }
        }
    }
    averaged
}

#[cfg(test)]
mod tests {
    use super::{shrink, signed, Art, Fit};

    /// The shapes screens ask for, from a wide band to a tall column.
    const SHAPES: [(usize, usize); 7] = [
        (978, 804),
        (477, 238),
        (978, 326),
        (978, 230),
        (600, 600),
        (400, 700),
        (1304, 434),
    ];

    fn size(art: Art) -> (usize, usize) {
        let whole = kobo_image::decode(art.packed()).expect("a picture");
        (whole.width() as usize, whole.height() as usize)
    }

    /// Every weight applied to every pixel it covers.
    fn plainly_shrunk(
        samples: &[u8],
        whole: (usize, usize),
        at: (i64, i64),
        cut: (usize, usize),
        out: (usize, usize),
    ) -> Vec<u8> {
        let part = |cell: usize, cut: usize, out: usize| {
            let from = cell * cut * 256 / out;
            (from, ((cell + 1) * cut * 256 / out).max(from + 1))
        };
        let mut grey = Vec::new();
        for y in 0..out.1 {
            let (top, bottom) = part(y, cut.1, out.1);
            for x in 0..out.0 {
                let (left, right) = part(x, cut.0, out.0);
                let (mut sum, mut weight) = (0_u64, 0_u64);
                for row in top / 256..=(bottom - 1) / 256 {
                    for column in left / 256..=(right - 1) / 256 {
                        let tall = bottom.min((row + 1) * 256) - top.max(row * 256);
                        let wide = right.min((column + 1) * 256) - left.max(column * 256);
                        let place = (
                            usize::try_from(at.0 + signed(column)),
                            usize::try_from(at.1 + signed(row)),
                        );
                        let level = match place {
                            (Ok(x), Ok(y)) if x < whole.0 && y < whole.1 => {
                                samples[y * whole.0 + x]
                            }
                            _ => 255,
                        };
                        sum += (tall * wide) as u64 * u64::from(level);
                        weight += (tall * wide) as u64;
                    }
                }
                grey.push(u8::try_from((sum + weight / 2) / weight).expect("a grey"));
            }
        }
        grey
    }

    #[test]
    fn the_quick_average_is_the_plain_one_to_the_last_grey() {
        let art = kobo_image::decode(Art::Rabbit.packed()).expect("a picture");
        let whole = (art.width() as usize, art.height() as usize);
        let (grey, _) = art.into_planes();
        for (at, cut, out) in [
            ((0, 0), whole, (357, 268)),
            ((-200, 90), (1840, 700), (331, 126)),
            ((410, 95), (333, 471), (190, 271)),
            ((900, 700), (600, 600), (150, 150)),
        ] {
            assert!(
                shrink::<1>(&grey, whole, at, cut, out)
                    == plainly_shrunk(&grey, whole, at, cut, out),
                "{at:?} {cut:?} {out:?}"
            );
        }
    }

    #[test]
    fn a_picture_is_the_size_it_was_asked_for_whatever_the_shape() {
        for (width, height) in [(1072, 804), (1404, 1053), (400, 60), (60, 400), (1, 1)] {
            for art in [Art::Tea, Art::Footmen] {
                let cut = art.cut(width, height, true).expect("a picture");
                let pixels = (width * height) as usize;
                assert_eq!(cut.grey.len(), pixels);
                assert_eq!(cut.colour.map(|rgb| rgb.len()), Some(pixels * 3));
            }
        }
        assert!(Art::Footmen.cut(0, 10, false).is_none());
        assert!(Art::Footmen.cut(10, 5000, false).is_none());
    }

    /// A white strip down one side of a picture in a frame looks like a
    /// picture that failed to load, so a close one always reaches every edge.
    #[test]
    fn a_close_picture_fills_its_frame_and_keeps_its_subject_at_every_shape() {
        for art in Art::ALL {
            let Fit::Close { near, eye } = art.fit() else {
                continue;
            };
            let whole = size(art);
            assert!(near[0] < near[2] && near[2] <= whole.0, "{art:?}");
            assert!(near[1] < near[3] && near[3] <= whole.1, "{art:?}");
            for shape in SHAPES {
                let ((x, y), (w, h)) = art.window(whole, shape);
                let said = format!("{art:?} {shape:?} {x},{y} {w}x{h}");
                assert!(x >= 0 && x + signed(w) <= signed(whole.0), "{said}");
                assert!(y >= 0 && y + signed(h) <= signed(whole.1), "{said}");
                let sees = |start: i64, size: usize, at: usize| {
                    start < signed(at) && signed(at) < start + signed(size)
                };
                assert!(sees(x, w, eye.0) && sees(y, h, eye.1), "{said}");
                // Within a pixel or two of the shape, or it would be squashed.
                let (asked, given) = (shape.0 * h, shape.1 * w);
                assert!(asked.abs_diff(given) <= shape.0.max(shape.1) * 2, "{said}");
            }
        }
    }

    #[test]
    fn a_whole_picture_is_never_cut_and_stands_in_the_middle_of_its_paper() {
        for art in Art::ALL.into_iter().filter(|art| !art.fills()) {
            let whole = size(art);
            for shape in SHAPES {
                let ((x, y), (w, h)) = art.window(whole, shape);
                assert!(x <= 0 && y <= 0, "{art:?} {shape:?}");
                assert!(w >= whole.0 && h >= whole.1, "{art:?} {shape:?}");
                let right = signed(w) + x - signed(whole.0);
                let below = signed(h) + y - signed(whole.1);
                assert!((right + x).abs() <= 1 && (below + y).abs() <= 1);
            }
        }
    }

    /// Tints on a greyscale reader would print as a patchy grey behind the
    /// lines, so there the picture is ink and paper and what lies between
    /// them at an edge.
    #[test]
    fn only_a_colour_reader_is_given_the_tints() {
        for art in Art::ALL {
            let whole = size(art);
            let side = |length: usize| u32::try_from(length).expect("a small picture");
            let (width, height) = (side(whole.0), side(whole.1));
            let plain = art.cut(width, height, false).expect("a picture");
            assert_eq!(plain.colour, None);
            let tinted = art.cut(width, height, true).expect("a picture");
            assert_eq!(plain.grey, tinted.grey, "{art:?}");
            let rgb = tinted.colour.expect("tints");
            let coloured = rgb
                .chunks_exact(3)
                .filter(|pixel| pixel[0] != pixel[1] || pixel[1] != pixel[2])
                .count();
            if matches!(art, Art::Bookplate | Art::Nook | Art::Starters | Art::Wren) {
                assert_eq!(coloured, 0);
                assert!(plain.grey.contains(&0) && plain.grey.contains(&255));
            } else {
                assert!(coloured * 40 > plain.grey.len(), "{art:?} is hardly tinted");
            }
            if matches!(art.fit(), Fit::Whole) {
                assert!(plain.grey.iter().all(|&level| level == 0 || level == 255));
            }
        }
    }
}
