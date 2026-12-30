//! Plan turns using a small grey proof. Coordinates refer to the original
//! page, so zooming never enlarges an already rendered picture.
const UNIT: u16 = 10_000;
const FULL: [u16; 4] = [0, 0, UNIT, UNIT];
pub(super) const PROOF: u16 = 384;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum View {
    Page = 0,
    Width = 1,
    Columns = 2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Place {
    pub page: u32,
    pub view: View,
    pub trim: bool,
    pub landscape: bool,
    pub step: u16,
}

impl Place {
    // Keep the offset in the same per-document record as the page. The low
    // three bits describe the view. Old offsets 1..4 are the four corners.
    const SAVED: u32 = 1 << 19;
    // A page has at most 224 parts. Leave their existing encoding intact.
    const LANDSCAPE: u32 = 1 << 18;
    const CORNER: u16 = u16::MAX - 4;

    pub fn restore((page, offset): (u32, u32)) -> Self {
        let mut place = Self {
            page,
            landscape: false,
            view: View::Page,
            trim: false,
            step: 0,
        };
        if (1..=4).contains(&offset) {
            place.view = View::Columns;
            place.step = Self::CORNER + u16::try_from(offset - 1).unwrap_or_default();
        } else if (Self::SAVED..2 * Self::SAVED).contains(&offset) {
            place.view = match offset & 3 {
                1 => View::Width,
                2 => View::Columns,
                _ => View::Page,
            };
            place.landscape = offset & Self::LANDSCAPE != 0;
            place.trim = offset & 4 != 0;
            if place.view != View::Page {
                place.step =
                    u16::try_from((offset & (Self::LANDSCAPE - 1)) >> 3).unwrap_or_default();
            }
        }
        place
    }

    pub fn saved(self) -> (u32, u32) {
        let offset = if self.plain() && !self.landscape {
            0
        } else {
            Self::SAVED
                | (u32::from(self.landscape) * Self::LANDSCAPE)
                | (u32::from(self.step) << 3)
                | (u32::from(self.trim) << 2)
                | self.view as u32
        };
        (self.page, offset)
    }

    pub fn plain(self) -> bool {
        self.view == View::Page && !self.trim
    }

    pub fn neighbour(self, forward: bool, steps: u16, pages: u32) -> Option<Self> {
        let (page, step) = match (forward, self.step) {
            (true, n) if n + 1 < steps => (self.page, n + 1),
            (false, n) if n > 0 => (self.page, n - 1),
            (true, _) if self.page + 1 < pages => (self.page + 1, 0),
            (false, _) if self.page > 0 => (self.page - 1, u16::MAX),
            _ => return None,
        };
        Some(Self { page, step, ..self })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Part {
    pub edges: [u16; 4],
    pub index: u16,
    pub count: u16,
}

impl Part {
    pub const PAGE: Self = Self {
        edges: FULL,
        index: 0,
        count: 1,
    };
}

#[derive(Clone, Copy)]
pub(super) struct Sheet {
    width: u16,
    height: u16,
    ink: [u16; 4],
    printed_rows: Option<[u16; 2]>,
    gutter: u16,
}

impl Sheet {
    pub fn measure(width: u16, height: u16, pixels: &[u8]) -> Option<Self> {
        if !(1..=PROOF).contains(&width)
            || !(1..=PROOF).contains(&height)
            || pixels.len() != usize::from(width) * usize::from(height)
        {
            return None;
        }
        let mut columns = [0_u16; PROOF as usize];
        let mut bounds = [width, height, 0, 0];
        for (y, row) in (0..height).zip(pixels.chunks_exact(usize::from(width))) {
            for (x, &grey) in (0..width).zip(row) {
                // Ignore faint noise when locating the gutter, but only pure
                // white is safe to discard. Fine print can fade in the proof.
                if grey < 246 {
                    columns[usize::from(x)] += 1;
                }
                if grey != 255 {
                    bounds[0] = bounds[0].min(x);
                    bounds[1] = bounds[1].min(y);
                    bounds[2] = bounds[2].max(x + 1);
                    bounds[3] = bounds[3].max(y + 1);
                }
            }
        }
        // Round margins down to whole percentages and leave breathing room.
        // Limit the trim on sparse pages and leave empty pages alone.
        let margin =
            |space: u16, extent: u16| ((space * 100 / extent).saturating_sub(2)).min(20) * 100;
        let [left, top, right, bottom] = bounds;
        let ink = if right == 0 {
            FULL
        } else {
            [
                margin(left, width),
                margin(top, height),
                UNIT - margin(width - right, width),
                UNIT - margin(height - bottom, height),
            ]
        };

        // A header or footnote may cross the gap. Prefer the quietest narrow
        // strip near the middle; if there is no gap, split evenly.
        let middle = width / 2;
        let radius = (width / 100).max(1);
        let mut gutter = UNIT / 2;
        if width >= 32 {
            let score = |x: u16| {
                let strip = &columns[usize::from(x - radius)..=usize::from(x + radius)];
                (strip.iter().copied().max().unwrap_or(0), x.abs_diff(middle))
            };
            let range = middle - width / 10..=middle + width / 10;
            let x = range.min_by_key(|&x| score(x))?;
            if score(x).0 <= height / 10 && x != middle {
                gutter = u16::try_from(u32::from(x) * u32::from(UNIT) / u32::from(width)).ok()?;
            }
        }
        // Width may spend the trim padding to avoid an extra turn, but
        // leave at least one proof pixel on each side of the print.
        let spare = |rows: u16| {
            u16::try_from(u32::from(rows.saturating_sub(1)) * u32::from(UNIT) / u32::from(height))
                .unwrap_or(0)
        };
        Some(Self {
            width,
            height,
            ink,
            printed_rows: (right != 0).then(|| [spare(top), UNIT - spare(height - bottom)]),
            gutter,
        })
    }

    // Keep the same column and relative position when the viewport changes.
    pub fn reorient(self, place: Place, old: (u16, u16), new: (u16, u16)) -> u16 {
        if place.step >= Place::CORNER {
            // Resolve a legacy corner or a backward turn on the new panel.
            return place.step;
        }
        let before = self.part(place, old);
        let after = self.part(place, new);
        let columns = if place.view == View::Columns { 2 } else { 1 };
        let rows = before.count / columns;
        let new_rows = after.count / columns;
        let column = before.index / rows;
        let row = before.index % rows;
        column * new_rows + row * (new_rows - 1) / (rows - 1).max(1)
    }

    pub fn part(self, place: Place, panel: (u16, u16)) -> Part {
        let edges = if place.trim { self.ink } else { FULL };
        if place.view == View::Page {
            return Part {
                edges,
                ..Part::PAGE
            };
        }
        let [left, top, right, bottom] = edges;
        let columns = place.view == View::Columns;
        // Use a common scale for both columns and overlap their inner edges.
        let span = if columns {
            (self.gutter - left).max(right - self.gutter) + 200
        } else {
            right - left
        };
        let (w, h) = panel;
        let height = u64::from(span) * u64::from(self.width) * u64::from(h)
            / (u64::from(self.height) * u64::from(w.max(1)));
        // Bound the number of turns even for exceptionally long strips.
        let window = u16::try_from(height)
            .unwrap_or(UNIT)
            .clamp(100, bottom - top);
        let stride = window - window / 10;
        let mut travel = bottom - top - window;
        let mut start = top;
        if place.view == View::Width && !place.trim {
            let Some([first, last]) = self.printed_rows else {
                return Part::PAGE;
            };
            // Keep the requested scale and the full horizontal span. Only
            // give up blank vertical space if doing so saves a whole turn.
            // Prefer keeping the top edge, shifting down for a low footer.
            let needed = (last - first).saturating_sub(window);
            let turns = needed.div_ceil(stride);
            if turns < travel.div_ceil(stride) {
                travel = turns * stride;
                start = self.ink[3].saturating_sub(window + travel).min(first);
            }
        }
        let rows = 1 + travel.div_ceil(stride);
        let count = if columns { 2 * rows } else { rows };
        let index = if columns && (Place::CORNER..u16::MAX).contains(&place.step) {
            [0, rows - 1, rows, count - 1][usize::from(place.step - Place::CORNER)]
        } else {
            place.step.min(count - 1)
        };
        let x = if index >= rows { right - span } else { left };
        let offset = u32::from(travel) * u32::from(index % rows) / u32::from((rows - 1).max(1));
        let y = start + u16::try_from(offset).unwrap_or(0);
        Part {
            edges: [x, y, x + span, y + window],
            index,
            count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_full_bleed_pages_keep_their_edges() {
        for grey in [0, 255] {
            let sheet = Sheet::measure(100, 100, &vec![grey; 10_000]).unwrap();
            assert_eq!(sheet.ink, FULL);
        }
        assert!(Sheet::measure(10, 20, &[0; 199]).is_none());
        assert!(Sheet::measure(PROOF + 1, 1, &[255; 385]).is_none());
    }

    #[test]
    fn width_skips_blank_overflow_but_keeps_a_footer() {
        let mut pixels = vec![255; 100 * 140];
        let width = Place {
            view: View::Width,
            ..Place::restore((0, 0))
        };
        let plan = |pixels: &[u8], step| {
            Sheet::measure(100, 140, pixels)
                .unwrap()
                .part(Place { step, ..width }, (100, 135))
        };
        assert_eq!(plan(&pixels, 0), Part::PAGE);
        pixels[10 * 100] = 0;
        pixels[129 * 100] = 0;
        let part = plan(&pixels, 1);
        assert_eq!((part.index, part.count), (0, 1));
        assert_eq!(part.edges, [0, 0, UNIT, 9642]);

        pixels[139 * 100] = 0;
        let shifted = plan(&pixels, 0);
        assert_eq!(shifted.count, 1);
        assert_eq!(shifted.edges, [0, 358, UNIT, UNIT]);

        pixels[0] = 0;
        assert_eq!(plan(&pixels, 0).count, 2);
        assert_eq!(plan(&pixels, 1).edges[3], UNIT);
    }

    #[test]
    fn width_keeps_faint_marks_at_either_edge_even_without_trimming() {
        let width = Place {
            view: View::Width,
            ..Place::restore((0, 0))
        };
        for (top, bottom) in [(0, 246), (254, 0), (250, 250)] {
            let mut pixels = vec![255; 100 * 140];
            pixels[100] = top;
            pixels[138 * 100] = bottom;
            let sheet = Sheet::measure(100, 140, &pixels).unwrap();
            let first = sheet.part(width, (100, 135));
            let last = sheet.part(Place { step: 1, ..width }, (100, 135));
            assert_eq!(first.count, 2);
            assert_eq!((first.edges[1], last.edges[3]), (0, UNIT));
        }
    }

    #[test]
    fn a_faint_footer_shifts_a_single_width_view_and_survives_trimming() {
        let mut pixels = vec![255; 100 * 140];
        pixels[10 * 100 + 50] = 0;
        pixels[138 * 100 + 50] = 247;
        let sheet = Sheet::measure(100, 140, &pixels).unwrap();
        let width = Place {
            view: View::Width,
            ..Place::restore((0, 0))
        };
        let part = sheet.part(width, (100, 135));
        assert_eq!(part.count, 1);
        assert_eq!(part.edges[3], UNIT);
        let trimmed = Place {
            trim: true,
            ..Place::restore((0, 0))
        };
        assert_eq!(sheet.part(trimmed, (100, 135)).edges[3], UNIT);
    }

    #[test]
    fn width_does_not_add_a_turn_for_padding_around_faint_print() {
        let mut pixels = vec![255; 272 * 384];
        pixels[10 * 272] = 253;
        pixels[357 * 272] = 0;
        let sheet = Sheet::measure(272, 384, &pixels).unwrap();
        let width = Place {
            view: View::Width,
            ..Place::restore((0, 0))
        };
        let part = sheet.part(width, (1072, 1448));
        assert_eq!(part.count, 1);
        assert!(part.edges[1] <= 260 && part.edges[3] >= 9323);
    }

    #[test]
    fn width_uses_the_fewest_turns_that_cover_the_padded_print() {
        let mut pixels = vec![255; 100 * 300];
        pixels[15 * 100] = 0;
        pixels[263 * 100] = 0;
        let sheet = Sheet::measure(100, 300, &pixels).unwrap();
        let width = Place {
            view: View::Width,
            ..Place::restore((0, 0))
        };
        let first = sheet.part(width, (100, 140));
        let last = sheet.part(Place { step: 1, ..width }, (100, 140));
        assert_eq!(first.count, 2);
        assert!(first.edges[1] <= sheet.ink[1] && last.edges[3] >= sheet.ink[3]);
        assert!(last.edges[1] < first.edges[3]);
    }

    #[test]
    fn white_border_is_trimmed_conservatively_and_columns_share_the_gap() {
        let mut pixels = vec![255; 20_000];
        for row in pixels.chunks_exact_mut(100).take(180).skip(20) {
            row[10..52].fill(0);
            row[58..90].fill(0);
        }
        let sheet = Sheet::measure(100, 200, &pixels).unwrap();
        assert_eq!(sheet.ink, [800, 800, 9200, 9200]);
        assert!((5300..=5600).contains(&sheet.gutter));
        let place = Place {
            page: 0,
            landscape: false,
            step: 0,
            view: View::Columns,
            trim: true,
        };
        let first = sheet.part(place, (100, 130));
        let right = sheet.part(
            Place {
                step: first.count / 2,
                ..place
            },
            (100, 130),
        );
        assert!(first.edges[2] > sheet.gutter && right.edges[0] < sheet.gutter);
        assert_eq!(
            first.edges[2] - first.edges[0],
            right.edges[2] - right.edges[0]
        );
    }

    #[test]
    fn turns_cover_each_strip_in_order_and_back_across_page_sizes() {
        for (w, h) in [(100, 180), (300, 100), (50, 384), (1, 384), (100, 135)] {
            let sheet = Sheet::measure(w, h, &vec![0; usize::from(w) * usize::from(h)]).unwrap();
            for view in [View::Width, View::Columns] {
                let mut place = Place {
                    page: 0,
                    landscape: false,
                    step: 0,
                    view,
                    trim: false,
                };
                let mut prev = sheet.part(place, (1072, 1448));
                assert_eq!(prev.edges[0..2], [0, 0]);
                assert!(place.neighbour(false, prev.count, 2).is_none());
                for _ in 1..prev.count {
                    let next = place.neighbour(true, prev.count, 2).unwrap();
                    assert_eq!(next.neighbour(false, prev.count, 2), Some(place));
                    let part = sheet.part(next, (1072, 1448));
                    if prev.edges[0] == part.edges[0] {
                        assert!(prev.edges[1] < part.edges[1] && part.edges[1] < prev.edges[3]);
                    } else {
                        assert_eq!(prev.edges[3], UNIT);
                        assert_eq!(part.edges[1], 0);
                        assert!(part.edges[0] < prev.edges[2]);
                    }
                    assert_eq!(Place::restore(next.saved()), next);
                    place = next;
                    prev = part;
                }
                assert_eq!(prev.edges[2..], [UNIT, UNIT]);
                let next = place.neighbour(true, prev.count, 2).unwrap();
                assert_eq!((next.page, next.step), (1, 0));
                let back = next.neighbour(false, 1, 2).unwrap();
                assert_eq!(sheet.part(back, (1072, 1448)), prev);
            }
        }
    }

    #[test]
    fn old_corners_map_to_the_same_column_and_end() {
        let sheet = Sheet::measure(100, 200, &vec![255; 20_000]).unwrap();
        let indices = [1, 2, 3, 4].map(|n| sheet.part(Place::restore((9, n)), (100, 140)).index);
        assert_eq!(indices, [0, 2, 3, 5]);
        assert!(Place::restore((9, u32::MAX)).plain());
    }
}
