//! Following a held finger across the words of a page.
//!
//! Shared by the device host and the simulator, which must agree on what a
//! finger did for a route recorded on one to mean anything on the other.
//!
//! A sweep has two halves with different clocks. Until the hold is one, the
//! finger is only resting: it may still turn out to be a tap, or to slide
//! away, and nothing is drawn. From the moment it is one, the finger is on
//! the text until it lifts, wherever it goes, and every word it reaches is
//! washed. The first half is measured in panel coordinates, because that is
//! what a slip is; the second in the screen's own, because that is where the
//! words are.
//!
//! Nothing here draws or lays anything out. The caller asks [`Sweeper::ripe`]
//! whether the hold has come due, lays the screen out only then, and hands
//! the layout to [`Sweeper::begin`], so a tap costs this module two
//! comparisons and no layout at all.

use kobo_hal::gesture::{HOLD_MILLIS, HOLD_SLIP_PIXELS};
use kobo_ui::{ActionId, Layout, Rect, TextHit, TextSweep};

/// A finger that has landed and has neither stayed long enough to be a hold
/// nor strayed far enough not to be one.
#[derive(Clone, Copy, Debug)]
struct Resting {
    at: u64,
    x: u32,
    y: u32,
}

/// A sweep under way: the words of the page as they lay when it began, the
/// one the finger was held on and the one it has reached.
#[derive(Clone, Debug)]
struct Drawn {
    words: Vec<(Rect, TextHit)>,
    action: ActionId,
    anchor: usize,
    head: usize,
    /// Vertical finger offset when dragging an existing handle.
    handle: Option<i32>,
    /// Ignore contact noise until the finger actually starts to travel.
    origin: Option<(i32, i32)>,
}

impl Drawn {
    fn run(&self) -> Option<TextSweep> {
        let (_, first) = self.words.get(self.anchor.min(self.head))?;
        let (_, last) = self.words.get(self.anchor.max(self.head))?;
        Some(TextSweep {
            start: TextSweep::of(*first).start,
            end: TextSweep::of(*last).end,
        })
    }
}

/// What a lifted finger had swept.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifted {
    /// The finger never left the word it was held on, or came back to it:
    /// the held word the application has always been told about.
    Word { action: ActionId, hit: TextHit },
    /// A run or a handle adjustment, which can shrink to one word.
    Run { action: ActionId, sweep: TextSweep },
}

#[derive(Clone, Debug, Default)]
pub struct Sweeper {
    resting: Option<Resting>,
    drawn: Option<Drawn>,
}

impl Sweeper {
    /// A finger landed, at panel coordinates. Whatever was under way is over:
    /// a second landing without a lift is a gesture the decoder gave up on.
    pub fn landed(&mut self, x: u32, y: u32, millis: u64) {
        self.drawn = None;
        self.resting = Some(Resting { at: millis, x, y });
    }

    /// The finger moved before its hold came due. Past the slip a hold
    /// allows, it is not resting any more, and never will be in this gesture.
    pub fn moved(&mut self, x: u32, y: u32) {
        if self.resting.is_some_and(|rest| {
            x.abs_diff(rest.x) > HOLD_SLIP_PIXELS || y.abs_diff(rest.y) > HOLD_SLIP_PIXELS
        }) {
            self.resting = None;
        }
    }

    /// When the resting finger's hold comes due, on the caller's clock.
    #[must_use]
    pub fn due(&self) -> Option<u64> {
        self.resting.map(|rest| rest.at.saturating_add(HOLD_MILLIS))
    }

    /// Where the finger landed, in panel coordinates, once its hold has come
    /// due and nothing has been begun from it. A clock that ran backwards
    /// cannot make a hold of a tap.
    #[must_use]
    pub fn ripe(&self, millis: u64) -> Option<(u32, u32)> {
        let rest = self.resting?;
        (millis.checked_sub(rest.at)? >= HOLD_MILLIS).then_some((rest.x, rest.y))
    }

    /// Begins a sweep on the word under the landing point, given in the
    /// screen's own coordinates on its own layout.
    ///
    /// Asked once per gesture: whatever the answer, the finger is no longer
    /// resting. `None` leaves the hold to be read on the lift the way holds
    /// have always been, which is right for a screen that takes no sweeps,
    /// for a hold on a control, and for one on bare paper.
    pub fn begin(&mut self, layout: &Layout, x: i32, y: i32) -> Option<TextSweep> {
        self.resting = None;
        self.drawn = None;
        let action = layout.hold.filter(|_| layout.sweep)?;
        let word = layout.word_to_hold(x, y)?;
        let drawn = Drawn {
            words: layout.text_hits.clone(),
            action,
            anchor: word,
            head: word,
            handle: None,
            origin: Some((x, y)),
        };
        let run = drawn.run()?;
        self.drawn = Some(drawn);
        Some(run)
    }

    /// A handle can be dragged immediately, without a second long press.
    /// Its opposite end stays fixed even when the finger crosses it.
    pub fn grab(&mut self, layout: &Layout, x: i32, y: i32) -> Option<TextSweep> {
        let (anchor, head, dy) = layout.selection_handle(x, y)?;
        let drawn = Drawn {
            words: layout.text_hits.clone(),
            action: layout.selection_handles?.action,
            anchor,
            head,
            handle: Some(dy),
            origin: Some((x, y)),
        };
        let run = drawn.run()?;
        self.resting = None;
        self.drawn = Some(drawn);
        Some(run)
    }

    #[must_use]
    pub fn handle_action(&self) -> Option<ActionId> {
        let drawn = self.drawn.as_ref()?;
        drawn.handle.map(|_| drawn.action)
    }

    /// Whether a sweep is under way, and so owns the finger until it lifts.
    #[must_use]
    pub const fn is_drawing(&self) -> bool {
        self.drawn.is_some()
    }

    /// The finger is at this point of the screen now. Answers with the run
    /// when the word it has reached is a different one, and with nothing for
    /// the many movements that stay on the same word.
    pub fn reached(&mut self, x: i32, y: i32) -> Option<TextSweep> {
        let drawn = self.drawn.as_mut()?;
        // Over the words kept from when the sweep began, not the page as it
        // is drawn now: that one has the wash on it, and a run cut in two by
        // a wash is not promised to wrap where the whole one did.
        if let Some((from_x, from_y)) = drawn.origin {
            // A handle's target extends past its word. Lifting without a
            // drag must not select the neighbour under the fingertip.
            let slop = drawn.words.get(drawn.head)?.0.height.unsigned_abs() / 6;
            if x.abs_diff(from_x).max(y.abs_diff(from_y)) <= slop {
                return None;
            }
            drawn.origin = None;
        }
        let y = y.saturating_add(drawn.handle.unwrap_or_default());
        let head = kobo_ui::nearest_word(&drawn.words, x, y)?;
        if head == drawn.head {
            return None;
        }
        drawn.head = head;
        drawn.run()
    }

    /// The screen under the finger was drawn again while the sweep was under
    /// way: a page count that settled, a clock in a corner.
    ///
    /// The sweep goes on if both of its words are still on the page, found by
    /// what they are rather than where they were, and answers with the run to
    /// wash on the new screen. Otherwise it is over, and the lift that follows
    /// means nothing.
    pub fn redrawn(&mut self, layout: &Layout) -> Option<TextSweep> {
        let drawn = self.drawn.take()?;
        let find = |index: usize| {
            let (_, word) = drawn.words.get(index)?;
            layout.text_hits.iter().position(|(_, hit)| hit == word)
        };
        let action = if drawn.handle.is_some() {
            layout.selection_handles?.action
        } else {
            layout.hold.filter(|_| layout.sweep)?
        };
        if action != drawn.action {
            return None;
        }
        let next = Drawn {
            handle: drawn.handle,
            origin: drawn.origin,
            anchor: find(drawn.anchor)?,
            head: find(drawn.head)?,
            words: layout.text_hits.clone(),
            action,
        };
        let run = next.run()?;
        self.drawn = Some(next);
        Some(run)
    }

    /// The run as it is drawn while the finger is down: one rectangle a
    /// line, in the screen's own coordinates, from the first word of the line
    /// to the last so the spaces between them are part of it.
    ///
    /// No two overlap. They are inverted on the panel, and a strip that two
    /// lines both claimed would be turned twice and come out as it was.
    #[must_use]
    pub fn lines(&self) -> Vec<Rect> {
        let Some(drawn) = &self.drawn else {
            return Vec::new();
        };
        let (from, to) = (drawn.anchor.min(drawn.head), drawn.anchor.max(drawn.head));
        let mut lines: Vec<Rect> = Vec::new();
        for (rect, _) in drawn.words.get(from..=to).unwrap_or_default() {
            match lines.last_mut() {
                Some(line) if line.y == rect.y && line.height == rect.height => {
                    let right = (line.x + line.width).max(rect.x + rect.width);
                    line.x = line.x.min(rect.x);
                    line.width = right - line.x;
                }
                _ => lines.push(*rect),
            }
        }
        for at in 1..lines.len() {
            let above = lines[at - 1].y + lines[at - 1].height;
            let line = &mut lines[at];
            if line.y < above {
                let bottom = line.y + line.height;
                line.y = above.min(bottom);
                line.height = bottom - line.y;
            }
        }
        lines.retain(|line| line.width > 0 && line.height > 0);
        lines
    }

    /// The finger lifted. `None` when no sweep was under way, which leaves
    /// the lift to be read as the tap or hold it otherwise is.
    pub fn lifted(&mut self) -> Option<Lifted> {
        self.resting = None;
        let drawn = self.drawn.take()?;
        if drawn.handle.is_none() && drawn.anchor == drawn.head {
            let (_, hit) = *drawn.words.get(drawn.anchor)?;
            return Some(Lifted::Word {
                action: drawn.action,
                hit,
            });
        }
        Some(Lifted::Run {
            action: drawn.action,
            sweep: drawn.run()?,
        })
    }

    /// The gesture ended some other way: a second finger, a screen change, a
    /// reader going to sleep. Says whether a sweep was under way, and so
    /// whether there is a wash on the panel to take off.
    pub fn dropped(&mut self) -> bool {
        self.resting = None;
        self.drawn.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::{
        Chrome, Node, NodeId, ParagraphPresentation, Screen, TextSelection, CLARA_BW_METRICS,
    };

    fn page() -> Screen {
        let paragraph = |id: u32, context: u64, text: &str| Node::RichText {
            id: NodeId(id),
            text: text.to_owned(),
            spans: Vec::new(),
            links: Vec::new(),
            presentation: ParagraphPresentation::default(),
            selection: Some(TextSelection { context, offset: 0 }),
            formulae: Vec::new(),
        };
        let mut screen = Screen::new(
            1,
            vec![
                paragraph(1, 7, "The quick brown fox jumps over the lazy dog."),
                paragraph(2, 8, "Pack my box with five dozen liquor jugs."),
            ],
        )
        .with_sweep(None);
        screen.hold = Some(ActionId(9));
        screen
    }

    fn laid_out(screen: &Screen) -> Layout {
        screen.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(false))
    }

    fn centre_of(layout: &Layout, word: &str, text: &str, context: u64) -> (i32, i32) {
        let start = u32::try_from(text.find(word).expect("the word is in the text")).unwrap();
        let (rect, _) = layout
            .text_hits
            .iter()
            .find(|(_, hit)| hit.context == context && hit.start == start)
            .expect("the word was laid out");
        (rect.x + rect.width / 2, rect.y + rect.height / 2)
    }

    const FIRST: &str = "The quick brown fox jumps over the lazy dog.";
    const SECOND: &str = "Pack my box with five dozen liquor jugs.";

    #[test]
    fn a_finger_is_not_holding_until_half_a_second_has_passed_where_it_landed() {
        let mut sweeper = Sweeper::default();
        sweeper.landed(100, 100, 1_000);
        assert_eq!(sweeper.due(), Some(1_500));
        assert_eq!(sweeper.ripe(1_499), None);
        assert_eq!(sweeper.ripe(1_500), Some((100, 100)));
        // A clock that ran backwards makes no hold.
        assert_eq!(sweeper.ripe(900), None);
        // Nor does a finger that slid away first, even if it slides back.
        sweeper.moved(141, 100);
        sweeper.moved(100, 100);
        assert_eq!(sweeper.ripe(2_000), None);
        assert_eq!(sweeper.due(), None);
    }

    #[test]
    fn a_hold_that_never_leaves_its_word_is_the_held_word_it_always_was() {
        let screen = page();
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "brown", FIRST, 7);
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        let run = sweeper.begin(&layout, x, y).expect("the hold is on a word");
        assert_eq!((run.start.offset, run.end.offset), (10, 15));
        // Wobbling inside the word changes nothing worth drawing.
        assert_eq!(sweeper.reached(x + 2, y + 1), None);
        assert_eq!(
            sweeper.lifted(),
            Some(Lifted::Word {
                action: ActionId(9),
                hit: TextHit {
                    context: 7,
                    start: 10,
                    end: 15
                }
            })
        );
        assert!(!sweeper.is_drawing());
    }

    #[test]
    fn a_finger_drawn_forwards_sweeps_from_the_held_word_to_the_one_it_reached() {
        let screen = page();
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "quick", FIRST, 7);
        let (to_x, to_y) = centre_of(&layout, "five", SECOND, 8);
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        sweeper.begin(&layout, x, y).expect("the hold is on a word");
        let run = sweeper.reached(to_x, to_y).expect("a new word was reached");
        assert_eq!(
            (run.start, run.end),
            (
                TextSelection {
                    context: 7,
                    offset: 4
                },
                TextSelection {
                    context: 8,
                    offset: 21
                }
            )
        );
        assert_eq!(
            sweeper.lifted(),
            Some(Lifted::Run {
                action: ActionId(9),
                sweep: run
            })
        );
    }

    #[test]
    fn a_finger_drawn_backwards_sweeps_the_same_words_as_one_drawn_forwards() {
        let screen = page();
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "lazy", FIRST, 7);
        let (to_x, to_y) = centre_of(&layout, "quick", FIRST, 7);
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        sweeper.begin(&layout, x, y).expect("the hold is on a word");
        let run = sweeper.reached(to_x, to_y).expect("a new word was reached");
        assert_eq!((run.start.offset, run.end.offset), (4, 39));
    }

    #[test]
    fn a_finger_past_the_end_of_a_line_means_that_lines_last_word() {
        let screen = page();
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "The", FIRST, 7);
        let (_, last_y) = centre_of(&layout, "dog", FIRST, 7);
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        sweeper.begin(&layout, x, y).expect("the hold is on a word");
        // Far out in the right margin, level with the paragraph's last line.
        let run = sweeper
            .reached(CLARA_BW_METRICS.width - 2, last_y)
            .expect("a new word was reached");
        assert_eq!((run.start.offset, run.end.offset), (0, 43));
    }

    #[test]
    fn a_screen_that_takes_no_sweeps_leaves_the_hold_to_the_lift() {
        let mut screen = page();
        screen.sweep = false;
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "brown", FIRST, 7);
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        assert_eq!(sweeper.begin(&layout, x, y), None);
        assert_eq!(sweeper.lifted(), None);
        // And the question is not asked again in the same gesture.
        assert_eq!(sweeper.ripe(10_000), None);
    }

    #[test]
    fn a_page_drawn_again_under_the_finger_keeps_the_sweep_if_its_words_are_still_there() {
        let screen = page();
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "quick", FIRST, 7);
        let (to_x, to_y) = centre_of(&layout, "fox", FIRST, 7);
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        sweeper.begin(&layout, x, y).expect("the hold is on a word");
        let run = sweeper.reached(to_x, to_y).expect("a new word was reached");
        assert_eq!(sweeper.redrawn(&layout), Some(run));
        // A different page under the finger ends it.
        let other = Screen::new(2, Vec::new());
        assert_eq!(sweeper.redrawn(&laid_out(&other)), None);
        assert_eq!(sweeper.lifted(), None);
    }

    #[test]
    fn the_swept_words_are_washed_exactly_as_the_same_highlight_would_be() {
        let screen = page();
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "quick", FIRST, 7);
        let (to_x, to_y) = centre_of(&layout, "five", SECOND, 8);
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        sweeper.begin(&layout, x, y).expect("the hold is on a word");
        let run = sweeper.reached(to_x, to_y).expect("a new word was reached");
        let swept = screen.clone().swept(run);
        let wash = |text: &str, start: usize, end: usize| {
            kobo_ui::washed_spans(
                &[],
                text,
                &[kobo_ui::Wash {
                    start,
                    end,
                    tint: None,
                }],
            )
        };
        let spans_of = |screen: &Screen, index: usize| match &screen.nodes[index] {
            Node::RichText { spans, .. } => spans.clone(),
            _ => unreachable!("the page is two paragraphs"),
        };
        assert_eq!(spans_of(&swept, 0), wash(FIRST, 4, FIRST.len()));
        assert_eq!(spans_of(&swept, 1), wash(SECOND, 0, 21));
    }

    #[test]
    fn a_hold_in_the_margin_beside_a_line_takes_that_lines_nearest_word() {
        let screen = page();
        let layout = laid_out(&screen);
        let (rect, hit) = layout.text_hits[0];
        let mut sweeper = Sweeper::default();
        sweeper.landed(0, 0, 0);
        let run = sweeper
            .begin(&layout, rect.x - rect.height / 2, rect.y + rect.height / 2)
            .expect("a hold just short of the first letter is on its word");
        assert_eq!(run.start.offset, hit.start);
        // Far out from any line there is nothing to take.
        let mut far = Sweeper::default();
        assert!(far
            .begin(&layout, rect.x, rect.y - 4 * rect.height)
            .is_none());
    }

    #[test]
    fn a_run_is_drawn_a_rectangle_a_line_and_no_two_of_them_overlap() {
        let screen = page();
        let layout = laid_out(&screen);
        let (x, y) = centre_of(&layout, "quick", FIRST, 7);
        let mut sweeper = Sweeper::default();
        sweeper.begin(&layout, x, y);
        let (x, y) = centre_of(&layout, "box", SECOND, 8);
        sweeper.reached(x, y);
        let lines = sweeper.lines();
        let rows: std::collections::BTreeSet<i32> = layout
            .text_hits
            .iter()
            .map(|(rect, _)| rect.y)
            .filter(|row| {
                lines
                    .iter()
                    .any(|line| line.y <= *row && *row < line.y + line.height)
            })
            .collect();
        assert_eq!(lines.len(), rows.len());
        for pair in lines.windows(2) {
            assert!(pair[0].y + pair[0].height <= pair[1].y, "{pair:?}");
        }
        // The spaces between the words of a line are part of it.
        let (first, _) = layout.text_hits[1];
        assert!(lines[0].x <= first.x && first.x + first.width <= lines[0].x + lines[0].width);
    }
}
