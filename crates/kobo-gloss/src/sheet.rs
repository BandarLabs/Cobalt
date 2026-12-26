//! A piece of paper to draw on.

/// Grey pixels, dark at nought and paper at 255, row by row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sheet {
    pub width: i32,
    pub height: i32,
    pub grey: Vec<u8>,
}

impl Sheet {
    #[must_use]
    pub fn new(width: i32, height: i32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let size = usize::try_from(width).unwrap_or(1) * usize::try_from(height).unwrap_or(1);
        Self {
            width,
            height,
            grey: vec![255; size],
        }
    }

    /// The size as the runtime asks for it.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width.unsigned_abs(), self.height.unsigned_abs())
    }

    fn place(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return None;
        }
        usize::try_from(y * self.width + x).ok()
    }

    /// Darkens one pixel by the share of it a letter covers. Two letters that
    /// touch leave the darker of the two, never a sum that fills in a gap.
    pub fn ink(&mut self, x: i32, y: i32, coverage: u8) {
        if let Some(at) = self.place(x, y) {
            self.grey[at] = self.grey[at].min(255 - coverage);
        }
    }

    /// A filled rectangle, cut at the edges of the sheet.
    pub fn fill(&mut self, x: i32, y: i32, width: i32, height: i32, tone: u8) {
        for row in y.max(0)..(y + height).min(self.height) {
            for column in x.max(0)..(x + width).min(self.width) {
                if let Some(at) = self.place(column, row) {
                    self.grey[at] = tone;
                }
            }
        }
    }

    /// Copies another sheet onto this one.
    pub fn paste(&mut self, other: &Self, x: i32, y: i32) {
        for row in 0..other.height {
            for column in 0..other.width {
                if let (Some(from), Some(to)) =
                    (other.place(column, row), self.place(x + column, y + row))
                {
                    self.grey[to] = other.grey[from];
                }
            }
        }
    }

    /// The share of the sheet that is bare paper, in hundredths, counted the
    /// way the runtime counts it when it decides whether to reverse a picture
    /// on a dark page.
    #[must_use]
    pub fn bare(&self) -> usize {
        let bare = self.grey.iter().filter(|grey| **grey >= 224).count();
        bare * 100 / self.grey.len().max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_past_the_edge_is_cut_rather_than_wrapped_to_the_next_row() {
        let mut sheet = Sheet::new(4, 3);
        sheet.ink(4, 0, 255);
        sheet.ink(-1, 2, 255);
        sheet.fill(3, 2, 9, 9, 0);
        assert_eq!(sheet.grey[..11], [255; 11]);
        assert_eq!(sheet.grey[11], 0);
        assert_eq!(sheet.bare(), 91);
    }

    #[test]
    fn a_pasted_sheet_replaces_what_was_under_it() {
        let mut page = Sheet::new(3, 3);
        page.fill(0, 0, 3, 3, 0);
        page.paste(&Sheet::new(2, 2), 1, 1);
        assert_eq!(page.grey, [0, 0, 0, 0, 255, 255, 0, 255, 255]);
    }
}
