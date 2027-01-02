//! What the session loop can go on doing while the panel is busy.

use super::*;
use std::cell::RefCell;

const WHOLE: Rect = Rect {
    x: 0,
    y: 0,
    width: 320,
    height: 240,
};
const FIELD: kobo_ui::Rect = at(16, 16, 280, 32);
const KEY_A: kobo_ui::Rect = at(16, 160, 32, 32);
const KEY_B: kobo_ui::Rect = at(80, 160, 32, 32);

const fn at(x: i32, y: i32, width: i32, height: i32) -> kobo_ui::Rect {
    kobo_ui::Rect {
        x,
        y,
        width,
        height,
    }
}

/// A panel that shows an update at once and is busy with it until the test
/// says otherwise.
#[derive(Default)]
struct Glass {
    busy: RefCell<Vec<Rect>>,
    pixels: RefCell<Vec<u8>>,
    shown: RefCell<Vec<FrameRegion>>,
    /// How often a paint had to stop and wait for the panel itself.
    stops: RefCell<usize>,
    wake: RefCell<Option<Wake>>,
    fails: RefCell<bool>,
}

impl Glass {
    fn in_the_way(&self, region: Rect, full: bool) -> bool {
        self.busy
            .borrow()
            .iter()
            .any(|busy| full || busy.intersects(region))
    }

    /// The panel finishes with `region`, and says so if anybody asked.
    fn done_with(&self, region: kobo_ui::Rect) {
        let region = panel_rect(region);
        self.busy
            .borrow_mut()
            .retain(|busy| !busy.intersects(region));
        if let Some(wake) = self.wake.borrow().as_ref() {
            wake();
        }
    }

    fn done(&self) {
        self.done_with(at(0, 0, 320, 240));
    }

    fn shown(&self) -> Vec<(kobo_ui::Rect, PanelWaveform)> {
        self.shown
            .borrow_mut()
            .drain(..)
            .map(|update| (update.region, update.waveform))
            .collect()
    }
}

impl Panel for Glass {
    fn free_for(&self, region: Rect, full: bool, wake: &Wake) -> Result<bool, String> {
        if *self.fails.borrow() {
            return Err("the panel is gone".to_owned());
        }
        let busy = self.in_the_way(region, full);
        if busy {
            *self.wake.borrow_mut() = Some(Arc::clone(wake));
        }
        Ok(!busy)
    }

    fn show(
        &self,
        _: Rect,
        surface: &Surface,
        update: FrameRegion,
        _: Option<&Wake>,
    ) -> Result<(), String> {
        let region = panel_rect(update.region);
        if self.in_the_way(region, cleans(update)) {
            // What the display session does with a write that would tear:
            // nothing else happens until the panel has finished.
            *self.stops.borrow_mut() += 1;
            self.busy.borrow_mut().clear();
        }
        let mut pixels = self.pixels.borrow_mut();
        pixels.resize(surface.pixels.len(), 0);
        for y in region.y..region.y + region.height {
            let row = y as usize * surface.width;
            let row = row + region.x as usize..row + (region.x + region.width) as usize;
            pixels[row.clone()].copy_from_slice(&surface.pixels[row]);
        }
        self.busy.borrow_mut().push(region);
        self.shown.borrow_mut().push(update);
        Ok(())
    }
}

/// A page with nothing on it, on a panel that has finished showing it, and
/// the queue a session would hear about the panel through.
fn page() -> (Glass, Painter, Surface, mpsc::Receiver<Event>) {
    let glass = Glass::default();
    let mut surface = Surface::new(320, 240);
    surface.clear(kobo_ui::tone::PAPER);
    let mut painter = Painter::new(320, 240);
    painter.paint(&glass, WHOLE, &surface).unwrap();
    glass.done();
    glass.shown();
    let (sender, events) = mpsc::channel();
    let sender = Mutex::new(sender);
    painter.hold_when_busy(Arc::new(move || {
        sender.lock().unwrap().send(Event::PanelFree).unwrap();
    }));
    (glass, painter, surface, events)
}

/// Presses or lets go of a key and paints it, as the loop does.
fn flip(painter: &mut Painter, glass: &Glass, surface: &mut Surface, key: kobo_ui::Rect) {
    surface.invert_rounded(key, 0);
    painter.paint_feedback(glass, WHOLE, surface, key).unwrap();
}

/// Writes a letter in the field, in grey as antialiased type is, and wide
/// enough to run into the next one's place as a field's cursor does.
fn letter(surface: &mut Surface, place: i32) {
    let width = surface.width;
    for y in 20..36 {
        let from = y * width + 20 + usize::try_from(place).unwrap() * 12;
        surface.pixels[from..from + 14].fill(0x60);
    }
}

#[test]
fn a_second_key_is_drawn_while_the_panel_is_still_on_the_first() {
    let (glass, mut painter, mut surface, events) = page();
    flip(&mut painter, &glass, &mut surface, KEY_A);
    assert_eq!(glass.shown(), vec![(KEY_A, PanelWaveform::Du)]);

    // Let go, and the letter typed: the field is free and the key is not.
    surface.invert_rounded(KEY_A, 0);
    letter(&mut surface, 0);
    painter.paint(&glass, WHOLE, &surface).unwrap();
    let shown = glass.shown();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].0.intersection(FIELD).is_some());

    flip(&mut painter, &glass, &mut surface, KEY_B);
    assert_eq!(glass.shown(), vec![(KEY_B, PanelWaveform::Du)]);
    assert!(events.try_recv().is_err());

    // The first key is drawn released once, as soon as the panel is done.
    glass.done_with(KEY_A);
    assert!(matches!(events.try_recv(), Ok(Event::PanelFree)));
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert_eq!(glass.shown(), vec![(KEY_A, PanelWaveform::Du)]);
    glass.done();
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert!(glass.shown().is_empty());
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
    assert_eq!(*glass.stops.borrow(), 0);
}

/// The same taps with the panel waited for, which is what every key used to
/// cost. Without this the test above could pass on a panel never in the way.
#[test]
fn the_same_taps_stop_a_painter_that_waits_for_the_panel() {
    let (glass, mut painter, mut surface, _events) = page();
    painter.waiting(|painter| {
        flip(painter, &glass, &mut surface, KEY_A);
        surface.invert_rounded(KEY_A, 0);
        letter(&mut surface, 0);
        painter.paint(&glass, WHOLE, &surface).unwrap();
    });
    assert_eq!(*glass.stops.borrow(), 1);
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
    assert!(painter.wake.is_some(), "waiting is for that paint only");
}

#[test]
fn letters_typed_while_the_field_is_busy_arrive_together() {
    let (glass, mut painter, mut surface, _events) = page();
    for place in 0..5 {
        letter(&mut surface, place);
        painter.paint(&glass, WHOLE, &surface).unwrap();
    }
    assert_eq!(glass.shown().len(), 1, "only the first letter went out");
    glass.done();
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert_eq!(glass.shown().len(), 1, "and the other four in one update");
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
    assert_eq!(*glass.stops.borrow(), 0);
}

#[test]
fn the_same_key_twice_is_not_drawn_for_a_state_nobody_saw() {
    let (glass, mut painter, mut surface, _events) = page();
    flip(&mut painter, &glass, &mut surface, KEY_A);
    flip(&mut painter, &glass, &mut surface, KEY_A);
    flip(&mut painter, &glass, &mut surface, KEY_A);
    assert_eq!(glass.shown().len(), 1);
    // Pressed on the panel and pressed by the finger: nothing to draw.
    glass.done();
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert!(glass.shown().is_empty());
    flip(&mut painter, &glass, &mut surface, KEY_A);
    assert_eq!(glass.shown(), vec![(KEY_A, PanelWaveform::Du)]);
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
}

#[test]
fn a_release_the_panel_already_shows_is_not_drawn_again_at_its_deadline() {
    let (glass, mut painter, mut surface, _events) = page();
    flip(&mut painter, &glass, &mut surface, KEY_A);
    surface.invert_rounded(KEY_A, 0);
    painter.paint(&glass, WHOLE, &surface).unwrap();
    glass.done();
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    glass.shown();
    painter
        .paint_feedback(&glass, WHOLE, &surface, KEY_A)
        .unwrap();
    assert!(glass.shown().is_empty());
}

#[test]
fn nothing_goes_ahead_of_a_held_clean_and_it_still_cleans() {
    let (glass, mut painter, mut surface, _events) = page();
    let card = at(80, 80, 160, 64);
    surface.invert_rounded(card, 0);
    painter.paint(&glass, WHOLE, &surface).unwrap();
    glass.shown();
    // The card is taken away while the panel is still drawing it.
    surface.invert_rounded(card, 0);
    painter.clean_next();
    painter.paint(&glass, WHOLE, &surface).unwrap();
    // A typist must not be able to keep the clean waiting with new updates.
    flip(&mut painter, &glass, &mut surface, KEY_A);
    letter(&mut surface, 0);
    painter.paint(&glass, WHOLE, &surface).unwrap();
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert!(glass.shown().is_empty());

    glass.done();
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert_eq!(glass.shown()[0], (card, PanelWaveform::Gc16));
    glass.done();
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
    assert_eq!(*glass.stops.borrow(), 0);
}

#[test]
fn a_panel_that_fails_is_drawn_whole_the_next_time() {
    let (glass, mut painter, mut surface, _events) = page();
    flip(&mut painter, &glass, &mut surface, KEY_A);
    flip(&mut painter, &glass, &mut surface, KEY_A);
    *glass.fails.borrow_mut() = true;
    assert!(painter.catch_up(&glass, WHOLE, &surface).is_err());
    *glass.fails.borrow_mut() = false;
    glass.done();
    glass.shown();
    painter.paint(&glass, WHOLE, &surface).unwrap();
    assert_eq!(
        glass.shown(),
        vec![(at(0, 0, 320, 240), PanelWaveform::Gc16)]
    );
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
}

#[test]
fn launch_feedback_cycles_three_dots_and_writes_the_version_once() {
    let whole = Rect {
        x: 0,
        y: 0,
        width: 1072,
        height: 1448,
    };
    for colour in [false, true] {
        let glass = Glass::default();
        let (frame, dots) = launch_surface(whole, 300, colour);
        let mut painter = Painter::new(frame.width, frame.height);
        painter.paint(&glass, whole, &frame).unwrap();
        glass.shown();
        let shown = Instant::now();
        let mut loading = Loading::new(frame, dots, shown);
        assert_eq!(loading.next, shown + Duration::from_millis(400));
        assert_eq!(
            loading.version_due,
            Some(shown + Duration::from_millis(1400))
        );
        for (step, elapsed) in [400, 900, 1400, 1900].into_iter().enumerate() {
            let now = shown + Duration::from_millis(elapsed);
            assert_eq!(loading.current, step % 3);
            loading.step(&mut painter, &glass, whole, now).unwrap();
            let updates = glass.shown();
            assert_eq!(updates.len(), if step == 2 { 2 } else { 1 });
            // The frame planner rounds the damaged strip out to eight-pixel edges.
            let (area, waveform) = updates[0];
            assert!(area.contains(dots.width / 2, dots.y + dots.height / 2));
            assert!(area.height < dots.height + 16 && area.width <= 96);
            assert_eq!(waveform, PanelWaveform::Gl16);
            if step == 2 {
                assert!(updates[1].0.y > 1300);
                assert!(loading.version_due.is_none());
            }
            assert_eq!(*glass.pixels.borrow(), loading.frame.pixels);
        }
    }
}

/// A panel showing the splash, and the home screen that comes after it: a
/// logo in the middle gives way to icons in four corners.
fn splash_then_home(colour: bool) -> (Glass, Painter, Surface) {
    let fill = |surface: &mut Surface, area: kobo_ui::Rect| {
        if colour {
            for y in area.y..area.y + area.height {
                for x in area.x..area.x + area.width {
                    surface.blend_colour(x, y, [0x11, 0x44, 0xAA], 255);
                }
            }
        } else {
            surface.invert_rounded(area, 0);
        }
    };
    let glass = Glass::default();
    let mut splash = Surface::new(320, 240);
    splash.clear(kobo_ui::tone::PAPER);
    fill(&mut splash, at(136, 96, 48, 48));
    let mut painter = Painter::new(320, 240);
    painter.paint(&glass, WHOLE, &splash).unwrap();
    glass.done();
    glass.shown();
    painter.hold_when_busy(Arc::new(|| {}));
    let mut home = Surface::new(320, 240);
    home.clear(kobo_ui::tone::PAPER);
    for (x, y) in [(16, 16), (256, 16), (16, 176), (256, 176)] {
        fill(&mut home, at(x, y, 48, 48));
    }
    (glass, painter, home)
}

#[test]
fn in_colour_the_home_screen_replaces_the_splash_in_one_update() {
    let (glass, mut painter, home) = splash_then_home(true);
    painter.leave_splash(true);
    painter.paint(&glass, WHOLE, &home).unwrap();
    let shown = glass.shown();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].0, at(0, 0, 320, 240));
    assert_eq!(*glass.pixels.borrow(), home.pixels);
}

#[test]
fn a_grey_panel_goes_from_the_splash_to_the_home_screen_without_a_flash() {
    let (glass, mut painter, home) = splash_then_home(false);
    painter.leave_splash(false);
    painter.paint(&glass, WHOLE, &home).unwrap();
    let shown = glass.shown();
    assert!(
        shown.iter().all(|(area, _)| *area != at(0, 0, 320, 240)),
        "{shown:?}"
    );
}

#[test]
fn a_home_tap_reaps_the_previous_page_before_lift_without_marking_a_flick() {
    let (glass, mut painter, mut surface, events) = page();
    let metrics = kobo_ui::CLARA_BW_METRICS;
    let mark = tap_feedback(at(48, 24, 226, 183), &metrics, true);
    glass.busy.borrow_mut().push(WHOLE);

    // Until lift this could be a swipe. Only the completion watch may start.
    painter.prepare_tap(&glass, mark).unwrap();
    assert!(glass.shown().is_empty());
    assert!(painter.held.is_empty());
    glass.done();
    assert!(matches!(events.try_recv(), Ok(Event::PanelFree)));
    painter.catch_up(&glass, WHOLE, &surface).unwrap();
    assert!(glass.shown().is_empty());

    // A tap submits the line immediately, before the app answers. The
    // session restores its own copy at once and clears the panel later.
    surface.invert_press(mark, &metrics);
    painter
        .paint_feedback(&glass, WHOLE, &surface, mark)
        .unwrap();
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
    surface.invert_press(mark, &metrics);
    assert_ne!(*glass.pixels.borrow(), surface.pixels);
    glass.done();
    painter
        .paint_feedback(&glass, WHOLE, &surface, mark)
        .unwrap();
    assert_eq!(*glass.pixels.borrow(), surface.pixels);
    assert_eq!(*glass.stops.borrow(), 0);
}
