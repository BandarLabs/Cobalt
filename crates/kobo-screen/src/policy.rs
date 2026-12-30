//! Chooses between the desktop and one thing on it.
//!
//! With several things on the screen nobody can say which one is being read,
//! so the reader shows all of them. Choosing one is a click in it, the same
//! click that would be made to scroll it. A window that has the screen to
//! itself needs no click.

use crate::judge::Reading;
use crate::piece::Rect;
use std::collections::HashMap;

/// The least of the screen a window shows before it counts as one of the
/// things on it. Below this are the edge of a window behind another, and
/// palettes.
pub const LEAST: f64 = 0.06;

/// How much of the screen makes a window the only thing on it, whatever shows
/// round its edges.
const WHOLE: f64 = 0.72;

/// A window as it stands on the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    pub id: u64,
    pub program: u32,
    /// The program's name as its owner knows it.
    pub app: String,
    pub title: String,
    pub frame: Rect,
    /// How much of the screen shows this window and nothing over it.
    pub share: f64,
}

/// What the reader should be showing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    /// Nothing worth changing the page for.
    Nothing,
    Desktop,
    Window(u64),
}

/// `windows` run from front to back. `chosen` is the window last clicked or
/// switched to here. `picked` is one picked on the reader, which is shown
/// wherever it stands: picking something there is no reason to move the
/// windows about here.
pub fn target(
    windows: &[Standing],
    chosen: Option<u64>,
    picked: Option<u64>,
    mut reading: impl FnMut(&Standing) -> Reading,
) -> Target {
    if let Some(picked) = picked.filter(|id| windows.iter().any(|window| window.id == *id)) {
        return Target::Window(picked);
    }
    let mut counted = windows.iter().filter(|window| window.share >= LEAST);
    let Some(front) = counted.next() else {
        return Target::Nothing;
    };
    let is_alone = counted.next().is_none() || front.share >= WHOLE;
    if (is_alone || chosen == Some(front.id)) && reading(front) == Reading::Yes {
        Target::Window(front.id)
    } else {
        Target::Desktop
    }
}

/// The window a link pressed on the reader opens in.
///
/// It is nearly always the one the link was in, and which one it is shows by
/// its name changing. A browser may be set to open a window of its own for a
/// link, or keep to another it has, and a link in a letter opens in a browser
/// the letter was not in.
#[derive(Debug)]
pub struct Awaited {
    /// The windows there were and their names, when the link was pressed.
    names: HashMap<u64, String>,
    /// The one the link was in.
    from: Option<u64>,
}

impl Awaited {
    #[must_use]
    pub fn new(windows: &[Standing], from: Option<u64>) -> Self {
        Self {
            names: windows
                .iter()
                .map(|window| (window.id, window.title.clone()))
                .collect(),
            from,
        }
    }

    #[must_use]
    pub fn opened(
        &self,
        windows: &[Standing],
        is_browser: impl Fn(&Standing) -> bool,
    ) -> Option<u64> {
        let changed: Vec<u64> = windows
            .iter()
            .filter(|window| self.names.get(&window.id) != Some(&window.title))
            .filter(|window| is_browser(window))
            .map(|window| window.id)
            .collect();
        self.from
            .filter(|from| changed.contains(from))
            .or(changed.first().copied())
    }
}

/// Shares of the screen, from windows listed front to back.
///
/// Counts points rather than cutting rectangles: a few hundred of them place a
/// window's share to within a hundredth or so, and windows overlapping in any
/// arrangement are no harder than one.
#[must_use]
pub fn shares(frames: &[Rect], screen: Rect) -> Vec<f64> {
    const ACROSS: u16 = 40;
    const DOWN: u16 = 25;
    let mut seen = vec![0_u32; frames.len()];
    for row in 0..DOWN {
        for column in 0..ACROSS {
            let x = screen.x + (f64::from(column) + 0.5) * screen.width / f64::from(ACROSS);
            let y = screen.y + (f64::from(row) + 0.5) * screen.height / f64::from(DOWN);
            if let Some(top) = frames.iter().position(|frame| frame.holds(x, y)) {
                seen[top] += 1;
            }
        }
    }
    seen.into_iter()
        .map(|points| f64::from(points) / f64::from(ACROSS * DOWN))
        .collect()
}

/// The part of a screen a picture of the desktop is of: the windows, with a
/// little room round them. The empty screen beside a window says nothing, and
/// leaving it out draws the window larger.
///
/// It is never much taller than it is wide: the list of what can be read goes
/// under it.
#[must_use]
pub fn framing(windows: &[Rect], screen: Rect) -> Rect {
    let shown: Vec<Rect> = windows
        .iter()
        .filter_map(|window| window.shared(&screen))
        .collect();
    let Some(all) = Rect::around(&shown) else {
        return screen;
    };
    let roomy = Rect::new(
        all.x - 8.0,
        all.y - 8.0,
        all.width + 16.0,
        all.height + 16.0,
    );
    let mut area = roomy.shared(&screen).unwrap_or(screen);
    let wanted = (area.height * 1.3).min(screen.width);
    if area.width < wanted {
        let left = area.centre() - wanted / 2.0;
        area.x = left.max(screen.x).min(screen.right() - wanted);
        area.width = wanted;
    }
    let (left, top) = (area.x.floor(), area.y.floor());
    Rect::new(
        left,
        top,
        area.right().ceil() - left,
        area.bottom().ceil() - top,
    )
    .shared(&screen)
    .unwrap_or(screen)
}

/// Whether there is something to read in a window on the desktop.
///
/// Asking means reading some of it, so an answer is kept. One that found
/// nothing is not kept for good: the window may only have been opened, with
/// its page still on the way. It is asked about again, less often each time.
#[derive(Clone, Debug, Default)]
pub struct Verdict {
    pub reading: Reading,
    /// What the page calls itself. A browser cuts the middle out of a long
    /// name before it puts it on a window.
    pub title: String,
    asked: Option<f64>,
    misses: u8,
}

impl Verdict {
    /// `now` is in seconds, on whatever clock the caller goes by.
    #[must_use]
    pub fn is_open(&self, now: f64) -> bool {
        self.asked.is_none_or(|asked| {
            self.reading == Reading::No && now - asked >= f64::from(1_u8 << self.misses.min(6))
        })
    }

    pub fn settle(&mut self, found: Reading, now: f64) {
        self.reading = found;
        self.asked = Some(now);
        self.misses = (self.misses + 1).min(6);
    }
}
