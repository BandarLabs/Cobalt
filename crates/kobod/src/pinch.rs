//! Two fingers on a page that allows it set the page's text size.
//!
//! The size follows the fingers: spread them to half as far apart again and
//! the type is half as large again, rounded to the nearest step there is. The
//! runtime shows the page at that size while they move, which it can do on
//! its own because the page's words are laid out when they are drawn, and
//! asks the application for the size only when they lift: repaginating a
//! whole book for every step a pinch passes through would leave the panel
//! seconds behind the fingers.

use kobo_ui::{Glyph, NoticeCard, TextScale};

/// A pinch in progress.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pinch {
    start: u32,
    pub from: TextScale,
    pub to: TextScale,
}

impl Pinch {
    /// Begins at the page's own size, the fingers `span` pixels apart.
    #[must_use]
    pub fn begin(span: u32, from: TextScale) -> Self {
        Self {
            start: span.max(1),
            from,
            to: from,
        }
    }

    /// The fingers are now `span` apart. Returns whether the size changed.
    pub fn spread(&mut self, span: u32) -> bool {
        let percent = i64::from(self.from.percent()) * i64::from(span) / i64::from(self.start);
        let to = TextScale::nearest(i32::try_from(percent).unwrap_or(i32::MAX));
        let changed = to != self.to;
        self.to = to;
        changed
    }

    /// What the card over the page says while the fingers move.
    #[must_use]
    pub fn card(&self) -> NoticeCard {
        NoticeCard {
            glyph: Glyph::Reader,
            heading: "Text size".to_owned(),
            line: format!("{}%", self.to.percent()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Pinch, TextScale};

    #[test]
    fn the_size_follows_the_fingers_to_the_nearest_step_and_stops_at_the_ends() {
        let mut pinch = Pinch::begin(300, TextScale::Default);
        assert!(!pinch.spread(310), "a slip of the fingers is not a step");
        assert_eq!(pinch.to, TextScale::Default);
        assert!(pinch.spread(390));
        assert_eq!(pinch.to, TextScale::Larger, "130% of the way apart");
        assert!(pinch.spread(3000));
        assert_eq!(pinch.to, TextScale::Largest);
        assert!(pinch.spread(30));
        assert_eq!(pinch.to, TextScale::Smallest);
        assert!(pinch.spread(300));
        assert_eq!(pinch.to, pinch.from, "back where it began is no change");
        assert_eq!(pinch.card().line, "100%");
    }

    #[test]
    fn fingers_that_land_together_do_not_divide_by_nothing() {
        let mut pinch = Pinch::begin(0, TextScale::Large);
        pinch.spread(0);
        assert_eq!(pinch.to, TextScale::Smallest);
    }
}
