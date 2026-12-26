//! Which part of a scan is on the panel.
//!
//! Everything is kept in ten-thousandths of the scan rather than in pixels,
//! because the same part is cut from three things of different sizes: the
//! small picture already on the reader, the large one the Library cuts, and
//! the list of words.

/// The whole of a side.
pub const ALL: u32 = 10_000;

/// A rectangle of a scan, in ten-thousandths of its width and height.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Region {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl Region {
    pub const WHOLE: Self = Self {
        left: 0,
        top: 0,
        width: ALL,
        height: ALL,
    };

    pub const fn right(self) -> u32 {
        self.left + self.width
    }

    pub const fn bottom(self) -> u32 {
        self.top + self.height
    }

    /// Whether this is a rectangle inside a scan at all.
    pub const fn is_sound(self) -> bool {
        self.width > 0
            && self.height > 0
            && self.left <= ALL
            && self.top <= ALL
            && self.width <= ALL - self.left
            && self.height <= ALL - self.top
    }

    /// The way the Library's picture service writes a rectangle.
    pub fn percent(self) -> String {
        let written = |value: u32| format!("{}.{:02}", value / 100, value % 100);
        format!(
            "pct:{},{},{},{}",
            written(self.left),
            written(self.top),
            written(self.width),
            written(self.height)
        )
    }

    /// The same rectangle in the pixels of a picture of `size`.
    pub fn pixels(self, size: (u32, u32)) -> (u32, u32, u32, u32) {
        let at = |value: u32, side: u32| scaled(value, side, ALL).min(side);
        let left = at(self.left, size.0).min(size.0.saturating_sub(1));
        let top = at(self.top, size.1).min(size.1.saturating_sub(1));
        let right = at(self.right(), size.0).max(left + 1);
        let bottom = at(self.bottom(), size.1).max(top + 1);
        (left, top, right - left, bottom - top)
    }
}

/// `value * by / of`, without the middle step overflowing.
fn scaled(value: u32, by: u32, of: u32) -> u32 {
    u32::try_from(u64::from(value) * u64::from(by) / u64::from(of.max(1))).unwrap_or(u32::MAX)
}

/// How large the print is drawn when a part of a page fills the panel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Size {
    /// A third of the page across: two or three columns, at about the size a
    /// newspaper is printed.
    #[default]
    Columns,
    /// A fifth of the page across, for small or worn print.
    Large,
}

impl Size {
    const fn share(self) -> (u32, u32) {
        match self {
            Self::Columns => (1, 3),
            Self::Large => (1, 5),
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Self::Columns => Self::Large,
            Self::Large => Self::Columns,
        }
    }
}

/// A page as it lies in its scan, and the panel its parts are drawn on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sheet {
    /// The size of the scan in any pixels at all: only its shape is used.
    pub scan: (u32, u32),
    /// The page itself, without the black film around it.
    pub page: Region,
    pub panel: (u32, u32),
}

/// A way to go from one part to the next.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// How far a move goes, as a fraction of what is on the panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// A little of the last part stays in sight, so that a line cut by the
    /// edge of the panel is whole on the next one.
    Overlapping,
    /// Edge to edge, for words, which would otherwise be read twice.
    Whole,
}

impl Step {
    const fn of(self, length: u32) -> u32 {
        match self {
            Self::Overlapping => length * 6 / 7,
            Self::Whole => length,
        }
    }
}

impl Sheet {
    /// The part of `size` with this point at its middle, kept on the page.
    pub fn part_at(&self, (x, y): (u32, u32), size: Size) -> Region {
        let (share, of) = size.share();
        let width = (self.page.width * share / of).max(1);
        // The height that fills the panel at this width.
        let across = u64::from(width) * u64::from(self.scan.0) * u64::from(self.panel.1);
        let down = u64::from(self.scan.1) * u64::from(self.panel.0);
        let height = u32::try_from(across / down.max(1))
            .unwrap_or(ALL)
            .clamp(1, self.page.height);
        self.kept_on_page(Region {
            left: x.saturating_sub(width / 2),
            top: y.saturating_sub(height / 2),
            width,
            height,
        })
    }

    fn kept_on_page(&self, part: Region) -> Region {
        let page = self.page;
        Region {
            left: part.left.clamp(
                page.left,
                page.right().saturating_sub(part.width).max(page.left),
            ),
            top: part.top.clamp(
                page.top,
                page.bottom().saturating_sub(part.height).max(page.top),
            ),
            ..part
        }
    }

    /// The part to one side of this one, or nothing at the edge of the page.
    pub fn beside(&self, part: Region, way: Way, step: Step) -> Option<Region> {
        let mut next = part;
        match way {
            Way::Up => next.top = part.top.saturating_sub(step.of(part.height)),
            Way::Down => next.top = part.top + step.of(part.height),
            Way::Left => next.left = part.left.saturating_sub(step.of(part.width)),
            Way::Right => next.left = part.left + step.of(part.width),
        }
        let next = self.kept_on_page(next);
        // A sliver is not a move: it would redraw the panel to show the same
        // lines shifted by a hair.
        let moved = next
            .left
            .abs_diff(part.left)
            .max(next.top.abs_diff(part.top));
        (moved * 20 >= part.width.min(part.height)).then_some(next)
    }

    /// The part a reader comes to next: down these columns, and then to the
    /// top of the columns beside them.
    pub fn following(&self, part: Region, step: Step) -> Option<Region> {
        self.beside(part, Way::Down, step).or_else(|| {
            let beside = self.beside(part, Way::Right, step)?;
            Some(Region {
                top: self.page.top,
                ..beside
            })
        })
    }

    /// The part a reader came from: the reverse of [`Self::following`].
    pub fn preceding(&self, part: Region, step: Step) -> Option<Region> {
        self.beside(part, Way::Up, step).or_else(|| {
            let beside = self.beside(part, Way::Left, step)?;
            Some(Region {
                top: self.page.bottom().saturating_sub(part.height),
                ..beside
            })
        })
    }

    /// Where a point of the part on the panel lies on the scan.
    pub fn point_in(&self, part: Region, (x, y): (u32, u32)) -> (u32, u32) {
        (
            part.left + scaled(x.min(self.panel.0), part.width, self.panel.0),
            part.top + scaled(y.min(self.panel.1), part.height, self.panel.1),
        )
    }
}

/// What a tap on an enlarged part asks for: a move when it lands near an edge,
/// and nothing when it lands in the middle.
pub fn way_of_tap((x, y): (u32, u32), (width, height): (u32, u32)) -> Option<Way> {
    // Distances to the nearest side, each as a share of its own length, so the
    // corners fall to whichever edge is closer.
    let share = |distance: u32, side: u32| distance * 100 / side.max(1);
    let edges = [
        (share(x, width), Way::Left),
        (share(width.saturating_sub(x), width), Way::Right),
        (share(y, height), Way::Up),
        (share(height.saturating_sub(y), height), Way::Down),
    ];
    let (distance, way) = edges.into_iter().min_by_key(|(distance, _)| *distance)?;
    (distance < 30).then_some(way)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: Sheet = Sheet {
        scan: (1300, 1700),
        page: Region {
            left: 100,
            top: 200,
            width: 9800,
            height: 9700,
        },
        panel: (1072, 1306),
    };

    #[test]
    fn a_part_has_the_shape_of_the_panel_and_stays_on_the_page() {
        for point in [(0, 0), (5000, 5000), (10_000, 10_000)] {
            for size in [Size::Columns, Size::Large] {
                let part = SHEET.part_at(point, size);
                assert!(part.is_sound());
                assert!(part.left >= 100 && part.right() <= 9900);
                assert!(part.top >= 200 && part.bottom() <= 9900);
                let wide = part.width * 1300 / 1072;
                let tall = part.height * 1700 / 1306;
                assert!(wide.abs_diff(tall) < 30, "{wide} and {tall}");
            }
        }
    }

    #[test]
    fn reading_on_visits_the_whole_page_and_comes_back_the_same_way() {
        for step in [Step::Overlapping, Step::Whole] {
            let mut part = SHEET.part_at((0, 0), Size::Columns);
            let first = part;
            let mut visited = 1;
            while let Some(next) = SHEET.following(part, step) {
                assert_ne!(next, part);
                part = next;
                visited += 1;
                assert!(visited < 40, "the walk does not end");
            }
            // A last sliver too thin to be worth a move may be left over.
            assert!(part.right() > 9880 && part.bottom() > 9880, "{part:?}");
            for _ in 0..visited {
                part = SHEET.preceding(part, step).unwrap_or(part);
            }
            assert_eq!((part.left, part.top), (first.left, first.top));
        }
    }

    #[test]
    fn a_tap_near_an_edge_moves_that_way_and_a_tap_in_the_middle_does_not() {
        let panel = (1072, 1306);
        assert_eq!(way_of_tap((20, 650), panel), Some(Way::Left));
        assert_eq!(way_of_tap((1060, 650), panel), Some(Way::Right));
        assert_eq!(way_of_tap((536, 10), panel), Some(Way::Up));
        assert_eq!(way_of_tap((536, 1300), panel), Some(Way::Down));
        assert_eq!(way_of_tap((536, 650), panel), None);
    }

    #[test]
    fn a_page_shorter_than_the_panel_is_never_asked_for_more_than_it_has() {
        let short = Sheet {
            scan: (3000, 600),
            page: Region::WHOLE,
            panel: (1072, 1306),
        };
        let part = short.part_at((5000, 5000), Size::Columns);
        assert_eq!((part.top, part.height), (0, ALL));
        assert_eq!(short.beside(part, Way::Down, Step::Overlapping), None);
    }

    #[test]
    fn a_rectangle_in_pixels_is_never_empty_or_outside_the_picture() {
        let edge = Region {
            left: 9999,
            top: 9999,
            width: 1,
            height: 1,
        };
        assert_eq!(edge.pixels((100, 100)), (99, 99, 1, 1));
        assert_eq!(Region::WHOLE.pixels((1300, 1700)), (0, 0, 1300, 1700));
    }
}
