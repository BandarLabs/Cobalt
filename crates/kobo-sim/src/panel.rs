use super::{kaleido, PROFILE};
use kobo_frame_plan::{FramePlanner, FrameTransition, PanelWaveform};
use kobo_ui::Surface;
use std::{io, time::Instant};

/// The panel's visible state, including a deliberately labelled approximation
/// of residue left by non-cleaning updates.
/// How the next frame is planned. See [`PanelPreview::clean_next`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NextFrame {
    Planned,
    Cleaning,
}

#[derive(Debug)]
pub(super) struct PanelPreview {
    pub planner: FramePlanner,
    ideal: Vec<u8>,
    visible: Vec<u8>,
    /// What the panel shows in colour, three bytes a pixel, with the same
    /// residue model as `visible` applied to each channel. Kept only for a
    /// profile with a colour filter, so a greyscale reader's preview costs
    /// exactly what it did before and can never show a colour.
    visible_rgb: Option<Vec<u8>>,
    pub last: Option<FrameTransition>,
    desired: Option<Surface>,
    pending: Option<Pending>,
    held: bool,
    /// How the next frame is planned: cleaning what it repaints, as the
    /// device's does when the runtime takes its notice card away, or not.
    next: NextFrame,
    /// Synthetic model: a pending frame finishes only when the fixture clock advances.
    delay_ms: u64,
    fixture_ms: u64,
    due_ms: Option<u64>,
    failed: bool,
    known: bool,
    submitted: u64,
    completed: u64,
    failures: u64,
    started: Instant,
    submitted_at: Option<u64>,
    finished_at: Option<u64>,
}

impl PanelPreview {
    pub fn new() -> Self {
        let width = PROFILE.width as usize;
        let height = PROFILE.height as usize;
        let pixels = width.saturating_mul(height);
        Self {
            planner: FramePlanner::new(width, height),
            ideal: vec![kobo_ui::tone::PAPER; pixels],
            visible: vec![kobo_ui::tone::INK; pixels],
            visible_rgb: PROFILE
                .colour_panel
                .then(|| vec![kobo_ui::tone::INK; pixels.saturating_mul(3)]),
            last: None,
            desired: None,
            pending: None,
            held: false,
            next: NextFrame::Planned,
            delay_ms: 0,
            fixture_ms: 0,
            due_ms: None,
            failed: false,
            known: false,
            submitted: 0,
            completed: 0,
            failures: 0,
            started: Instant::now(),
            submitted_at: None,
            finished_at: None,
        }
    }

    /// Asks the next frame to clean every region it repaints.
    pub fn clean_next(&mut self) {
        self.next = NextFrame::Cleaning;
    }

    pub fn update(&mut self, surface: &Surface) {
        self.ideal.clone_from(&surface.pixels);
        self.desired = Some(surface.clone());
        if self.pending.is_none() && !self.failed {
            self.submit_latest();
        }
    }

    fn millis(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn submit_latest(&mut self) {
        let clean = std::mem::replace(&mut self.next, NextFrame::Planned) == NextFrame::Cleaning;
        let Some(surface) = &self.desired else {
            return;
        };
        let planned = if clean {
            self.planner.plan_clean(surface)
        } else {
            self.planner.plan(surface)
        };
        let Some(transition) = planned else {
            self.last = None;
            return;
        };
        self.pending = Some(Pending {
            surface: surface.clone(),
            transition,
        });
        self.submitted = self.submitted.saturating_add(1);
        self.submitted_at = Some(self.millis());
        self.finished_at = None;
        self.due_ms = (self.delay_ms > 0).then(|| self.fixture_ms.saturating_add(self.delay_ms));
        if !self.held && self.delay_ms == 0 {
            self.complete_pending();
        }
    }

    fn complete_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        self.due_ms = None;
        if !self.planner.commit(&pending.surface, &pending.transition) {
            self.planner.invalidate();
            self.failed = true;
            self.known = false;
            self.failures = self.failures.saturating_add(1);
            return;
        }
        if pending.transition.full {
            self.visible.clone_from(&pending.surface.pixels);
            if let Some(rgb) = &mut self.visible_rgb {
                *rgb = surface_rgb(&pending.surface);
            }
        } else {
            self.apply_partial(&pending.surface, &pending.transition);
        }
        self.known = true;
        self.completed = self.completed.saturating_add(1);
        self.finished_at = Some(self.millis());
        self.last = Some(pending.transition);
        // Retain only the newest requested frame while busy. It is planned
        // against the confirmed completed frame, never against a pending one.
        if self
            .desired
            .as_ref()
            .is_some_and(|desired| desired != &pending.surface)
        {
            self.submit_latest();
        }
    }

    pub fn accepts_input(&self) -> bool {
        self.known && self.pending.is_none() && !self.failed
    }

    pub fn control(&mut self, command: &str) -> io::Result<()> {
        let command = command.trim();
        if let Some(value) = command.strip_prefix("delay ") {
            let milliseconds = value
                .parse::<u64>()
                .map_err(|_| io::Error::other("delay expects 0..5000 milliseconds"))?;
            if milliseconds > 5_000 || self.pending.is_some() || self.failed {
                return Err(io::Error::other(
                    "delay expects 0..5000 milliseconds while idle",
                ));
            }
            self.delay_ms = milliseconds;
            return Ok(());
        }
        if let Some(value) = command.strip_prefix("advance ") {
            let milliseconds = value
                .parse::<u64>()
                .map_err(|_| io::Error::other("advance expects 0..60000 milliseconds"))?;
            if milliseconds > 60_000 || self.held {
                return Err(io::Error::other(
                    "advance expects 0..60000 milliseconds outside hold",
                ));
            }
            self.fixture_ms = self.fixture_ms.saturating_add(milliseconds);
            // An update queued while busy gets its own new deadline on submit.
            while self.due_ms.is_some_and(|due| due <= self.fixture_ms) {
                self.complete_pending();
            }
            return Ok(());
        }
        match command {
            "hold" => self.held = true,
            "auto" if self.pending.is_none() && !self.failed => self.held = false,
            "complete" if self.pending.is_some() => self.complete_pending(),
            "fail" if self.pending.take().is_some() => {
                self.due_ms = None;
                self.failed = true;
                self.known = false;
                self.failures = self.failures.saturating_add(1);
                self.finished_at = Some(self.millis());
                self.planner.invalidate();
            },
            "retry" if self.failed => { self.failed = false; self.submit_latest(); },
            _ => return Err(io::Error::other("panel expects hold, auto (when idle), delay 0..5000 (when idle), advance 0..60000, complete or fail (when busy), or retry (after failure)")),
        }
        Ok(())
    }

    pub fn state_json(&self) -> kobo_json::Value {
        let stamp = |value: Option<u64>| {
            value.map_or(kobo_json::Value::Null, |value| {
                kobo_json::Value::from(value.to_string())
            })
        };
        kobo_json::ObjectBuilder::new()
            .set(
                "mode",
                if self.held {
                    "held"
                } else if self.delay_ms > 0 {
                    "synthetic-delay"
                } else {
                    "automatic"
                },
            )
            .set("fixtureClockMillis", self.fixture_ms.to_string())
            .set("syntheticDelayMillis", self.delay_ms.to_string())
            .set("dueAtFixtureMillis", stamp(self.due_ms))
            .set(
                "status",
                if self.failed {
                    "failed"
                } else if self.pending.is_some() {
                    "busy"
                } else {
                    "idle"
                },
            )
            .set("contentsKnown", self.known && self.pending.is_none())
            .set(
                "visibleFrame",
                "last confirmed completion with approximate residue",
            )
            .set(
                "queued",
                self.pending.as_ref().is_some_and(|pending| {
                    self.desired
                        .as_ref()
                        .is_some_and(|desired| desired != &pending.surface)
                }),
            )
            .set("submitted", self.submitted.to_string())
            .set("completed", self.completed.to_string())
            .set("failures", self.failures.to_string())
            .set(
                "submissionMarker",
                self.pending.as_ref().map_or(kobo_json::Value::Null, |_| {
                    kobo_json::Value::from(self.submitted.to_string())
                }),
            )
            .set("submittedAtMillis", stamp(self.submitted_at))
            .set("finishedAtMillis", stamp(self.finished_at))
            .set(
                "timing",
                "host control observations; not hardware calibration",
            )
            .build()
    }

    fn apply_partial(&mut self, surface: &Surface, transition: &FrameTransition) {
        for update in &transition.regions {
            let (Ok(left), Ok(top), Ok(width), Ok(height)) = (
                usize::try_from(update.region.x),
                usize::try_from(update.region.y),
                usize::try_from(update.region.width),
                usize::try_from(update.region.height),
            ) else {
                continue;
            };
            for y in top..top.saturating_add(height) {
                let row = y.saturating_mul(surface.width);
                for x in left..left.saturating_add(width) {
                    let index = row.saturating_add(x);
                    let Some(target) = surface.pixels.get(index).copied() else {
                        continue;
                    };
                    let Some(visible) = self.visible.get_mut(index) else {
                        continue;
                    };
                    // A two-level update is the mono layer alone, so it lands
                    // as ink or paper in every channel; the others carry the
                    // colour the frame holds, or its grey when it holds none.
                    let (target, target_rgb) = match update.waveform {
                        PanelWaveform::Du => {
                            let level = if target < 128 {
                                kobo_ui::tone::INK
                            } else {
                                kobo_ui::tone::PAPER
                            };
                            (level, [level; 3])
                        }
                        PanelWaveform::Gl16 | PanelWaveform::Gc16 | PanelWaveform::Colour => {
                            (target, surface.rgb_at(index).unwrap_or([target; 3]))
                        }
                    };
                    // A cleaning waveform clears this region even when the
                    // update doesn't cover the whole panel.
                    *visible = settle(update.waveform, target, *visible);
                    if let Some(rgb) = &mut self.visible_rgb {
                        for (channel, target) in target_rgb.iter().enumerate() {
                            if let Some(shown) = rgb.get_mut(index * 3 + channel) {
                                *shown = settle(update.waveform, *target, *shown);
                            }
                        }
                    }
                }
            }
        }
    }

    /// What a colour panel shows, three bytes a pixel, with the residue of
    /// `visible` and the filter's own rendering on top: see [`kaleido`].
    /// Luminance in every channel for a profile without a colour filter.
    pub fn panel_rgb(&self) -> Vec<u8> {
        let width = PROFILE.width as usize;
        let height = PROFILE.height as usize;
        match &self.visible_rgb {
            Some(rgb) => kaleido::appearance(width, height, rgb, &self.visible),
            None => self.visible.iter().flat_map(|grey| [*grey; 3]).collect(),
        }
    }

    /// Renderer RGB for inspection. Grayscale profiles deliberately return
    /// luminance in every channel. This is not a physical color-filter model.
    pub fn ideal_rgb(&self, colour_panel: bool) -> Vec<u8> {
        if colour_panel {
            if let Some(chroma) = self
                .desired
                .as_ref()
                .and_then(|surface| surface.chroma.as_ref())
            {
                return chroma.clone();
            }
        }
        self.ideal.iter().flat_map(|grey| [*grey; 3]).collect()
    }

    /// The last frame handed to the panel, as it was rendered.
    pub fn surface(&self) -> Option<&Surface> {
        self.desired.as_ref()
    }

    /// Quantise the view, never the history. Otherwise a small residual
    /// tone can get stuck at the first step above ink on later updates.
    pub fn grey_frame(&self, ideal: bool) -> Vec<u8> {
        let source = self.frame(ideal);
        if ideal {
            source.to_vec()
        } else {
            source.iter().copied().map(kaleido::level).collect()
        }
    }

    pub fn frame(&self, ideal: bool) -> &[u8] {
        if ideal {
            &self.ideal
        } else {
            &self.visible
        }
    }
}

#[derive(Debug)]
struct Pending {
    surface: Surface,
    transition: FrameTransition,
}

/// Model one sixteenth residue on fast updates. The colour path uses
/// GC16 with colour flags, so it cleans the same way as greyscale GC16.
fn settle(waveform: PanelWaveform, target: u8, shown: u8) -> u8 {
    match waveform {
        PanelWaveform::Gc16 | PanelWaveform::Colour => target,
        PanelWaveform::Du | PanelWaveform::Gl16 => {
            u8::try_from((u16::from(target) * 15 + u16::from(shown)) / 16).unwrap_or(target)
        }
    }
}

/// A frame's colour plane, or its grey plane in every channel when it has
/// never been drawn in colour.
fn surface_rgb(surface: &Surface) -> Vec<u8> {
    surface
        .chroma
        .clone()
        .unwrap_or_else(|| surface.pixels.iter().flat_map(|grey| [*grey; 3]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grey_preview_has_sixteen_steps_without_rounding_the_source() {
        let mut panel = PanelPreview::new();
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        for value in 0..=255u8 {
            surface.pixels[usize::from(value)] = value;
        }
        panel.update(&surface);
        let shown = panel.grey_frame(false);
        for value in 0..=255u8 {
            assert_eq!(
                shown[usize::from(value)],
                u8::try_from((u16::from(value) + 8) / 17).unwrap() * 17
            );
        }
        assert_eq!(panel.grey_frame(true), surface.pixels);
        assert_eq!(panel.frame(false), surface.pixels);
    }

    #[test]
    fn local_cleaning_removes_residue_only_inside_its_region() {
        let mut panel = PanelPreview::new();
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        panel.update(&surface);
        let far = surface.pixels.len() - 1;
        surface.pixels[0] = 0;
        surface.pixels[far] = 0;
        panel.update(&surface);
        let ghost = panel.visible[far];
        assert!(ghost > 0);
        surface.pixels[0] = 255;
        panel.clean_next();
        panel.update(&surface);
        assert!(!panel.last.as_ref().unwrap().full);
        assert_eq!(panel.visible[0], 255);
        assert_eq!(panel.visible[far], ghost);
        assert_eq!(settle(PanelWaveform::Colour, 68, 255), 68);
    }

    #[test]
    fn synthetic_delay_keeps_panel_busy_and_replays_failure_recovery() {
        let mut panel = PanelPreview::new();
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        panel.update(&surface);
        panel.control("delay 120").unwrap();
        surface.pixels[0] = 0;
        panel.update(&surface);
        assert!(!panel.accepts_input());
        let before = panel.frame(false).to_vec();
        panel.control("advance 119").unwrap();
        assert_eq!(panel.frame(false), before);
        assert!(!panel.accepts_input());
        panel.control("fail").unwrap();
        panel.control("advance 1").unwrap();
        assert!(!panel.accepts_input());
        panel.control("retry").unwrap();
        assert!(panel.pending.as_ref().unwrap().transition.full);
        panel.control("advance 119").unwrap();
        assert!(!panel.accepts_input());
        panel.control("advance 1").unwrap();
        assert!(panel.accepts_input());
        assert_eq!(panel.frame(false), surface.pixels);
        assert_eq!(panel.failures, 1);
        assert!(panel.control("delay 5001").is_err());
        assert!(panel.control("advance 60001").is_err());
    }
    #[test]
    fn ideal_colour_keeps_channels_while_monochrome_uses_luminance_and_reads_do_not_commit() {
        let mut panel = PanelPreview::new();
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        surface.blend_colour(0, 0, [220, 30, 80], 255);
        panel.update(&surface);
        panel.control("hold").unwrap();
        surface.blend_colour(0, 0, [10, 170, 240], 255);
        panel.update(&surface);
        let state = panel.state_json();
        let visible = panel.frame(false).to_vec();
        for _ in 0..3 {
            assert_eq!(&panel.ideal_rgb(true)[..3], &[10, 170, 240]);
            assert_eq!(
                &panel.ideal_rgb(false)[..3],
                &[kobo_ui::luma([10, 170, 240]); 3]
            );
            assert_eq!(panel.state_json(), state);
            assert_eq!(panel.frame(false), visible);
        }
        panel.control("fail").unwrap();
        assert_eq!(&panel.ideal_rgb(true)[..3], &[10, 170, 240]);
        assert_eq!(panel.frame(false), visible);
    }

    #[test]
    fn busy_frames_coalesce_without_committing_until_completion_and_failed_retry_cleans() {
        let mut panel = PanelPreview::new();
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        panel.update(&surface);
        assert_eq!(panel.planner.refreshes(), 1);
        assert!(panel.accepts_input());
        panel.control("hold").unwrap();
        surface.pixels[10] = 0;
        panel.update(&surface);
        let before = panel.state_json();
        let visible = panel.frame(false).to_vec();
        for _ in 0..8 {
            panel.frame(false);
            panel.frame(true);
            assert_eq!(panel.state_json(), before);
        }
        assert!(!panel.accepts_input());
        assert_eq!(panel.planner.refreshes(), 1);
        surface.pixels[20] = 100;
        panel.update(&surface);
        assert_eq!(panel.frame(false), visible);
        assert_eq!(panel.pending.as_ref().unwrap().surface.pixels[20], 255);
        assert_eq!(panel.desired.as_ref().unwrap().pixels[20], 100);
        panel.control("complete").unwrap();
        assert_eq!(panel.planner.refreshes(), 2);
        assert!(panel.pending.is_some());
        panel.control("complete").unwrap();
        assert_eq!(panel.planner.refreshes(), 3);
        assert!(panel.accepts_input());
        let complete = panel.state_json();
        assert!(panel.control("complete").is_err());
        assert_eq!(panel.state_json(), complete);
        surface.pixels[30] = 80;
        panel.update(&surface);
        let confirmed = panel.frame(false).to_vec();
        panel.control("fail").unwrap();
        assert_eq!(panel.planner.refreshes(), 3);
        assert_eq!(panel.frame(false), confirmed);
        assert!(!panel.accepts_input());
        panel.control("retry").unwrap();
        assert!(panel.pending.as_ref().unwrap().transition.full);
        assert!(!panel.known);
        panel.control("complete").unwrap();
        assert_eq!(panel.frame(false), surface.pixels);
        assert_eq!(panel.planner.refreshes(), 4);
        assert!(panel.accepts_input());
        assert_eq!(panel.failures, 1);
        panel.control("auto").unwrap();
    }
}
