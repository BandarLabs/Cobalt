//! A finger slid up or down the left edge of a reading page sets the front
//! light, as it does in the stock reader.
//!
//! Decided from where the finger landed and which way it went first: a
//! stroke that starts in the strip along the left edge and goes up or down
//! before it goes sideways is the light, and anything else is left to be the
//! tap or the swipe it would have been.

/// A stroke that landed on the left edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EdgeLight {
    landed: (i32, i32),
    from: u8,
    /// The level the light was last set to by this stroke.
    pub level: u8,
    state: State,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    /// Not yet far enough to say which way it is going.
    Undecided,
    /// Going up or down: the light.
    Light,
    /// Went sideways first: not the light.
    Other,
}

impl EdgeLight {
    /// A stroke landing at `x`, `y`, when it is within `edge` of the left of
    /// the page, with the light at `from`.
    #[must_use]
    pub fn landed(x: i32, y: i32, edge: i32, from: u8) -> Option<Self> {
        (x < edge).then_some(Self {
            landed: (x, y),
            from: from.min(100),
            level: from.min(100),
            state: State::Undecided,
        })
    }

    /// Whether this stroke has become the light, so nothing else may have it.
    #[must_use]
    pub fn is_light(&self) -> bool {
        self.state == State::Light
    }

    /// The finger is at `x`, `y`. `slip` is how far it must go before it
    /// counts as going anywhere; `span` is the travel from dark to full.
    /// Returns the level to set the light to, when that has changed.
    pub fn moved(&mut self, x: i32, y: i32, slip: i32, span: i32) -> Option<u8> {
        let (dx, dy) = (x - self.landed.0, y - self.landed.1);
        if self.state == State::Undecided {
            if dy.abs() >= slip && dy.abs() > dx.abs() {
                self.state = State::Light;
            } else if dx.abs() >= slip {
                self.state = State::Other;
            }
        }
        if self.state != State::Light {
            return None;
        }
        // Up is brighter: the finger travels against the page's y.
        let level = (i32::from(self.from) - dy * 100 / span.max(1)).clamp(0, 100);
        let level = u8::try_from(level).unwrap_or(100);
        (level != self.level).then(|| {
            self.level = level;
            level
        })
    }
}

#[cfg(test)]
mod tests {
    use super::EdgeLight;

    #[test]
    fn up_the_left_edge_is_brighter_and_down_is_dimmer() {
        assert_eq!(
            EdgeLight::landed(200, 500, 100, 40),
            None,
            "not on the edge"
        );
        let mut stroke = EdgeLight::landed(30, 500, 100, 40).expect("on the edge");
        assert_eq!(
            stroke.moved(32, 490, 40, 1000),
            None,
            "a slip is nothing yet"
        );
        assert!(!stroke.is_light());
        assert_eq!(stroke.moved(35, 400, 40, 1000), Some(50));
        assert!(stroke.is_light());
        assert_eq!(
            stroke.moved(35, 399, 40, 1000),
            None,
            "the same level again"
        );
        assert_eq!(stroke.moved(35, 0, 40, 1000), Some(90));
        assert_eq!(stroke.moved(35, -900, 40, 1000), Some(100), "stops at full");
        assert_eq!(stroke.moved(35, 2000, 40, 1000), Some(0), "and at dark");
    }

    #[test]
    fn a_stroke_that_goes_sideways_first_is_a_page_turn_not_the_light() {
        let mut stroke = EdgeLight::landed(30, 500, 100, 40).expect("on the edge");
        assert_eq!(stroke.moved(200, 510, 40, 1000), None);
        assert_eq!(stroke.moved(200, 100, 40, 1000), None, "decided already");
        assert!(!stroke.is_light());
    }
}
