//! The last layout worked out, kept for the finger that follows it.
//!
//! A tap is laid out for three times over: where the finger went down, where
//! it came up, and the screen it brought. The first two are of the screen
//! already on the panel, whose layout was worked out to paint it.
//!
//! One is kept, and only handed back for exactly the question it answered. A
//! layout is a function of the screen, the panel, the runtime's decoration,
//! the room given up around it and the faces installed, so those are what is
//! compared, whole. Nothing has to remember to clear it.

use crate::{Chrome, DisplayMetrics, Layout, Screen, BAR_ROOM_GIVEN_UP, ROOM_GIVEN_UP};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Counts the faces that have come and gone. A publisher's face can be
/// replaced under the same handle, which nothing on the screen would show.
static FACES: AtomicU64 = AtomicU64::new(0);

/// Everything a layout depends on that its caller does not pass.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Around {
    faces: u64,
    typesetter: bool,
    room_given_up: bool,
    bar_room_given_up: bool,
}

impl Around {
    fn now() -> Self {
        Self {
            faces: FACES.load(Ordering::Acquire),
            typesetter: crate::has_typesetter(),
            room_given_up: ROOM_GIVEN_UP.with(Cell::get),
            bar_room_given_up: BAR_ROOM_GIVEN_UP.with(Cell::get),
        }
    }
}

struct Kept {
    screen: Screen,
    metrics: DisplayMetrics,
    chrome: Chrome,
    around: Around,
    layout: Rc<Layout>,
}

thread_local! {
    static LAST: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// Says that a face has been put in, replaced or taken away. Called once the
/// change is made: a layout worked out while it was being made then belongs
/// to the count before it and is not handed back.
pub(crate) fn faces_changed() {
    FACES.fetch_add(1, Ordering::AcqRel);
}

impl Screen {
    /// [`Self::layout_with`] for the screen being shown: the layout already
    /// worked out for it, when nothing it depends on has changed since.
    ///
    /// For the runtime and the painter, which ask about one screen again and
    /// again. An application trying many screens against the panel, as paging
    /// a book does, would only pay for keeping each one.
    #[must_use]
    pub fn layout_shown(&self, metrics: &DisplayMetrics, chrome: &Chrome) -> Rc<Layout> {
        let around = Around::now();
        let kept = LAST.with(|last| {
            last.borrow()
                .as_ref()
                .filter(|kept| {
                    kept.around == around
                        && kept.metrics == *metrics
                        && kept.chrome == *chrome
                        && kept.screen == *self
                })
                .map(|kept| Rc::clone(&kept.layout))
        });
        if let Some(layout) = kept {
            return layout;
        }
        let layout = Rc::new(self.layout_with(metrics, chrome));
        LAST.with(|last| {
            *last.borrow_mut() = Some(Kept {
                screen: self.clone(),
                metrics: *metrics,
                chrome: chrome.clone(),
                around,
                layout: Rc::clone(&layout),
            });
        });
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        drop_book_typesetter, put_book_typesetter, with_room_given_up, Face, FontHandle, FontSize,
        Node, NodeId, Scheme, TextScale, Typesetter, CLARA_BW_METRICS,
    };

    fn page(text: &str) -> Screen {
        Screen::new(
            1,
            vec![Node::Text {
                id: NodeId(1),
                text: text.repeat(40),
                links: vec![],
            }],
        )
    }

    #[test]
    fn the_same_question_is_answered_from_what_was_kept() {
        let (screen, chrome) = (page("A line. "), Chrome::default());
        // Another test may be putting a face in at this moment, which is a
        // reason to work the layout out again and not a failure.
        let kept = (0..100).any(|_| {
            let first = screen.layout_shown(&CLARA_BW_METRICS, &chrome);
            let again = screen.layout_shown(&CLARA_BW_METRICS, &chrome);
            assert_eq!(*first, screen.layout_with(&CLARA_BW_METRICS, &chrome));
            Rc::ptr_eq(&first, &again)
        });
        assert!(kept);
    }

    /// Letters all of one width, to tell two faces apart by.
    struct Wide(i32);

    impl Typesetter for Wide {
        fn measure(&self, text: &str, size: FontSize, face: Face) -> (i32, i32) {
            let letters = i32::try_from(text.chars().count()).unwrap_or(i32::MAX);
            (letters.saturating_mul(self.0), self.line_height(size, face))
        }

        fn line_height(&self, _size: FontSize, _face: Face) -> i32 {
            40
        }

        fn draw(
            &self,
            _text: &str,
            _x: i32,
            _y: i32,
            _size: FontSize,
            _face: Face,
            _plot: &mut dyn FnMut(i32, i32, u8),
        ) {
        }
    }

    #[test]
    fn a_face_replaced_under_its_own_handle_is_laid_out_again() {
        let handle = FontHandle(9_900);
        let mut screen = page("A line. ");
        screen.reading = true;
        screen.reading_font = Some(handle);
        let chrome = Chrome::default();
        put_book_typesetter(handle, Box::new(Wide(12)));
        let narrow = screen.layout_shown(&CLARA_BW_METRICS, &chrome);
        put_book_typesetter(handle, Box::new(Wide(30)));
        let wide = screen.layout_shown(&CLARA_BW_METRICS, &chrome);
        assert_ne!(narrow.flow_height, wide.flow_height);
        assert_eq!(*wide, screen.layout_with(&CLARA_BW_METRICS, &chrome));
        drop_book_typesetter(handle);
        assert_eq!(
            *screen.layout_shown(&CLARA_BW_METRICS, &chrome),
            screen.layout_with(&CLARA_BW_METRICS, &chrome)
        );
    }

    #[test]
    fn anything_a_layout_depends_on_asks_for_a_new_one() {
        let (screen, chrome) = (page("A line. "), Chrome::default());
        let mut large = CLARA_BW_METRICS;
        large.text_scale = TextScale::Largest;
        let dark = Chrome::default().with_scheme(Scheme::Dark);
        let other = page("Another line. ");
        for (screen, metrics, chrome) in [
            (&screen, &CLARA_BW_METRICS, &chrome),
            (&screen, &large, &chrome),
            (&screen, &CLARA_BW_METRICS, &dark),
            (&other, &CLARA_BW_METRICS, &chrome),
            (&screen, &CLARA_BW_METRICS, &chrome),
        ] {
            assert_eq!(
                *screen.layout_shown(metrics, chrome),
                screen.layout_with(metrics, chrome)
            );
        }
        let before = screen.layout_shown(&CLARA_BW_METRICS, &chrome);
        let within = with_room_given_up(|| screen.layout_shown(&CLARA_BW_METRICS, &chrome));
        assert!(!Rc::ptr_eq(&before, &within));
        assert!(within.room_given_up);
        assert!(
            !screen
                .layout_shown(&CLARA_BW_METRICS, &chrome)
                .room_given_up
        );
    }
}
