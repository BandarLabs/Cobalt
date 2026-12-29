//! The single verified entry point for changing the display.
//!
//! Nothing else in this project may submit a hardware update. Opening a
//! [`DisplaySession`] proves, at runtime, that:
//!
//! 1. the probed hardware geometry matches the profile exactly,
//! 2. the device code, serial model prefix, and kernel release match the
//!    profile exactly,
//! 3. the profile's owner-attended evidence is complete, and
//! 4. the caller supplied the exact owner-attended unlock phrase.
//!
//! [`DisplaySession::open_including_untested`] relaxes the third of those, and
//! the firmware version alongside it, for a reader whose owner has been told
//! what is unproven about their hardware and has agreed to it. It relaxes
//! nothing in the first two: geometry, touch and model identity stay exactly as
//! strict, because those are the checks that catch a profile describing a
//! different device rather than an untested one.
//!
//! The module is compiled only with the non-default `device-write` feature, so
//! a default build contains no callable display-write code at all.

mod beside;
mod observation;
pub use beside::Wake;
use beside::{Outbox, Pace, PanelQueue, Sending, Watch};
pub use observation::{
    RefreshObservation, RefreshObservations, RefreshPhase, RefreshRequest, RefreshSession,
    MAX_REFRESH_OBSERVATIONS,
};

use crate::probe::{probe_device, probe_for_session, ProbeError};
use crate::refresh::{Backend, Rect, RefreshPlan};
use crate::surface::{self, RegionSnapshot, SurfaceError, SurfaceGeometry};
use kobo_abi::{hwtcon, mxcfb};
use kobo_profile::{
    CompletionWait, DeviceProfile, DeviceSnapshot, TouchTransform, WRITE_EVIDENCE_PENDING,
};
use std::collections::VecDeque;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::{Arc, MutexGuard, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The exact phrase an owner must supply to open a write session.
pub const OWNER_UNLOCK_PHRASE: &str = "OWNER_ATTENDED_DISPLAY_WRITE";

const SMOKE_FIXED_REGION: Rect = Rect {
    x: 512,
    y: 704,
    width: 32,
    height: 32,
};
const SMOKE_PATCH_REGION: Rect = Rect {
    x: 408,
    y: 600,
    width: 256,
    height: 256,
};
const SMOKE_VISIBLE_HOLD: Duration = Duration::from_millis(1200);
/// What stands in for a completion wait on a board that bypasses it.
/// See [`CompletionWait::BypassUnreliableMxcfb`].
const BYPASSED_COMPLETION_PACING: Duration = Duration::from_micros(2500);
const ATTENDED_SMOKE_UNLOCK_PHRASE: &str = "OWNER_ATTENDED_CANDIDATE_DISPLAY_VALIDATION";

/// One bounded operation used to gather owner-attended display evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttendedSmokeStage {
    DisplayOnly,
    ReversiblePixels,
    ScreenSnapshot,
    FastFeedback,
    /// Measures the submit and wait ioctls across the three offered
    /// waveforms, reversibly, on the fixed patch region.
    WaitTiming,
}

impl AttendedSmokeStage {
    /// Every stage there is, so a test can walk them.
    ///
    /// A hand-written list is only as good as the memory of whoever adds a
    /// stage, so [`Self::position`] exists to make forgetting a compile
    /// error rather than a silently narrower test.
    #[cfg(test)]
    const ALL: [Self; 5] = [
        Self::DisplayOnly,
        Self::ReversiblePixels,
        Self::ScreenSnapshot,
        Self::FastFeedback,
        Self::WaitTiming,
    ];

    /// Where the stage sits in [`Self::ALL`].
    ///
    /// The match is exhaustive, so a new variant does not compile until it is
    /// given a position, and the test below proves each position holds the
    /// stage that claims it. Together those two facts are what make `ALL`
    /// complete rather than merely plausible.
    #[cfg(test)]
    const fn position(self) -> usize {
        match self {
            Self::DisplayOnly => 0,
            Self::ReversiblePixels => 1,
            Self::ScreenSnapshot => 2,
            Self::FastFeedback => 3,
            Self::WaitTiming => 4,
        }
    }

    const fn intent(self) -> crate::refresh::RefreshIntent {
        match self {
            Self::FastFeedback => crate::refresh::RefreshIntent::FastFeedback,
            _ => crate::refresh::RefreshIntent::QualityContent,
        }
    }

    /// Every intent the stage may submit, not just the one it opens with.
    ///
    /// [`Self::intent`] answers for a single update; `WaitTiming` submits
    /// three, one per offered waveform, and an invariant stated over
    /// [`Self::intent`] alone would miss two of them.
    ///
    /// Not `#[cfg(test)]`: [`smoke_wait_timing`] reads this list to decide
    /// what it submits, which is the point. A declaration the behaviour does
    /// not consult is a second copy of the truth, and the test walking it
    /// would then be checking the copy rather than the device path.
    const fn intents(self) -> &'static [crate::refresh::RefreshIntent] {
        use crate::refresh::RefreshIntent::{FastFeedback, QualityContent, TextContent};
        match self {
            Self::DisplayOnly | Self::ReversiblePixels | Self::ScreenSnapshot => &[QualityContent],
            Self::FastFeedback => &[FastFeedback],
            Self::WaitTiming => &[QualityContent, TextContent, FastFeedback],
        }
    }
}

#[derive(Debug)]
pub enum DisplayError {
    UnlockMissing,
    ProfileRejected(Vec<String>),
    WriteRejected(Vec<String>),
    Smoke(String),
    Probe(ProbeError),
    Surface(SurfaceError),
    Io(io::Error),
}

impl fmt::Display for DisplayError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnlockMissing => {
                formatter.write_str("owner-attended display unlock is missing or incorrect")
            }
            Self::ProfileRejected(reasons) => {
                write!(
                    formatter,
                    "hardware profile rejected: {}",
                    reasons.join("; ")
                )
            }
            Self::WriteRejected(reasons) => {
                write!(formatter, "device write rejected: {}", reasons.join("; "))
            }
            Self::Smoke(reason) => write!(formatter, "attended display smoke: {reason}"),
            Self::Probe(error) => write!(formatter, "read-only probe: {error}"),
            Self::Surface(error) => write!(formatter, "{error}"),
            Self::Io(error) => write!(formatter, "display io: {error}"),
        }
    }
}

impl std::error::Error for DisplayError {}

impl From<SurfaceError> for DisplayError {
    fn from(error: SurfaceError) -> Self {
        Self::Surface(error)
    }
}

impl From<io::Error> for DisplayError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// An open, fully verified display write session.
pub struct DisplaySession {
    framebuffer: File,
    geometry: SurfaceGeometry,
    backend: Backend,
    profile: &'static DeviceProfile,
    /// The provisional profile rebuilt around the owner's touch calibration.
    ///
    /// Set at most once, and only over a provisional profile, so every caller
    /// that asked for the profile before the calibration and every caller
    /// after it see the same panel with nothing but the transform changed.
    calibrated: OnceLock<&'static DeviceProfile>,
    snapshot: DeviceSnapshot,
    panel_work: Arc<PanelQueue>,
    outbox: Outbox,
}

/// Maximum number of panel updates Cobalt will leave unfinished at once.
///
/// The controller has its own finite queue, but that capacity is not part of
/// either stable userspace interface. Keeping a smaller bound here prevents a
/// burst of disjoint changes from depending on an undocumented driver limit.
const PANEL_WORK_LIMIT: usize = 8;

#[derive(Clone, Copy, Debug)]
struct PanelRefresh {
    marker: u32,
    region: Rect,
    sent_at: Instant,
    request: RefreshRequest,
    /// Whether a thread beside the caller is waiting for it. See [`beside`].
    watch: Watch,
}

#[derive(Debug, Default)]
struct PanelWork {
    unfinished: VecDeque<PanelRefresh>,
    /// Why the kernel refused an update sent beside the caller, until the
    /// drawing thread has been told.
    refused: Option<io::Error>,
    /// How long updates of each kind have taken here.
    pace: Pace,
    observations: observation::History,
}

impl PanelWork {
    fn finish_matching(
        &mut self,
        selected: impl FnMut(&PanelRefresh) -> bool,
        mut wait: impl FnMut(u32) -> Result<RefreshPhase, DisplayError>,
    ) -> Result<RefreshFenceTiming, DisplayError> {
        let mut timing = RefreshFenceTiming::default();
        for refresh in self.matching(selected) {
            let wait_started = Instant::now();
            let result = wait(refresh.marker);
            let elapsed = wait_started.elapsed();
            self.observe_wait(&refresh, &result, elapsed);
            result?;
            let removed = self.remove(refresh.marker);
            debug_assert!(removed);
            timing.oldest = timing
                .oldest
                .max(wait_started.saturating_duration_since(refresh.sent_at));
            timing.wait += elapsed;
            timing.completed += 1;
        }
        Ok(timing)
    }

    /// Keeps the record of one submission, whichever thread it was made on.
    fn observe_send(
        &mut self,
        request: &mut RefreshRequest,
        sent: &io::Result<u32>,
        submit: Duration,
    ) {
        request.translated_waveform = sent.as_ref().ok().copied();
        self.observations.record(
            *request,
            if sent.is_ok() {
                RefreshPhase::Submitted
            } else {
                RefreshPhase::SubmissionFailed
            },
            submit,
            None,
            sent.as_ref().err().and_then(io::Error::raw_os_error),
        );
    }

    /// Keeps the record of one wait, whichever thread it was made on.
    fn observe_wait(
        &mut self,
        refresh: &PanelRefresh,
        result: &Result<RefreshPhase, DisplayError>,
        elapsed: Duration,
    ) {
        let errno = match result {
            Err(DisplayError::Io(error)) => error.raw_os_error(),
            _ => None,
        };
        self.observations.record(
            refresh.request,
            match result {
                Ok(phase) => *phase,
                Err(_) => RefreshPhase::CompletionFailed,
            },
            elapsed,
            Some(refresh.sent_at.elapsed()),
            errno,
        );
    }

    fn matching(&self, mut selected: impl FnMut(&PanelRefresh) -> bool) -> Vec<PanelRefresh> {
        self.unfinished
            .iter()
            .filter(|refresh| selected(refresh))
            .copied()
            .collect()
    }

    fn remove(&mut self, marker: u32) -> bool {
        let Some(index) = self
            .unfinished
            .iter()
            .position(|refresh| refresh.marker == marker)
        else {
            return false;
        };
        self.unfinished.remove(index);
        true
    }
}

#[derive(Clone, Copy)]
enum WritePolicy {
    ReadyOnly,
    /// An owner-run tool such as the guardian, which may write on a firmware
    /// branch nobody measured. See [`kobo_profile::attended_write_profile`].
    Attended,
    AttendedCandidateValidation,
    /// Every blocker an informed owner is allowed to waive is waived.
    ///
    /// The waiving is decided by [`DeviceProfile::unwaivable_write_blockers`]
    /// rather than here, so that what an owner may agree to is written down
    /// beside the reasons rather than beside the framebuffer.
    OwnerAccepted,
}

pub use kobo_profile::Standing;

/// Picks the profile a device runs under, and says how well known it is.
///
/// [`kobo_profile::identify_profile`] falls back to matching on geometry
/// alone, which is what lets a reader whose firmware moved keep its own
/// profile. That same fallback would hand an unrecognised device somebody
/// else's touch mapping the moment it happened to share a resolution, and a
/// digitiser mounted the other way round is not a difference a geometry check
/// can see. So a measured profile is only treated as claiming this reader when
/// the device code and serial prefix agree as well, and everything else gets a
/// profile derived from its own probe.
fn resolve_profile(
    snapshot: &DeviceSnapshot,
    touch_transform: TouchTransform,
) -> Result<(&'static DeviceProfile, Standing), DisplayError> {
    if let Some(profile) = kobo_profile::identify_profile(snapshot) {
        let identity = &snapshot.identity;
        let claims_this_reader = identity.device_code == Some(profile.device_code)
            && identity.serial_prefix.as_deref() == Some(profile.serial_prefix);
        // Preserve the Forma 377's live calibration path while it awaits
        // review, and only when the kernel is the sole hard blocker.
        // Other candidates, including the Shine 5, still require an exact kernel.
        let probe_instead = profile.id == kobo_profile::FORMA_377.id
            && !profile.write_ready
            && identity
                .kernel_release
                .as_deref()
                .is_some_and(|release| !release.is_empty() && release != profile.kernel_release)
            && profile.unwaivable_write_blockers(snapshot).len() == 1;
        if claims_this_reader && !probe_instead {
            let standing = if !profile.write_identity_blockers(snapshot).is_empty() {
                Standing::UntestedFirmware
            } else if profile.write_ready {
                Standing::Measured
            } else {
                Standing::AwaitingReview
            };
            return Ok((profile, standing));
        }
    }
    let profile = kobo_profile::provisional::profile_from_probe(snapshot, touch_transform)
        .map_err(|error| DisplayError::ProfileRejected(vec![error]))?;
    Ok((profile, Standing::Unmeasured))
}

impl DisplaySession {
    /// Probes the device and opens the framebuffer read-write.
    ///
    /// # Errors
    ///
    /// Returns an error when the unlock phrase is wrong, the probe fails, the
    /// hardware profile does not match exactly, the device identity does not
    /// match exactly, or the framebuffer cannot be opened.
    pub fn open(unlock: Option<&str>) -> Result<Self, DisplayError> {
        if unlock != Some(OWNER_UNLOCK_PHRASE) {
            return Err(DisplayError::UnlockMissing);
        }
        let snapshot = probe_device().map_err(DisplayError::Probe)?;
        let profile = kobo_profile::identify_profile(&snapshot).ok_or_else(|| {
            DisplayError::ProfileRejected(vec![
                "no supported hardware profile matched this device".to_owned()
            ])
        })?;
        Self::open_verified(
            profile,
            snapshot,
            Path::new("/dev/fb0"),
            WritePolicy::Attended,
        )
    }

    /// Probes the device, resolves a profile even when nobody measured one,
    /// and reports how well known the result is.
    ///
    /// The caller is expected to ask the owner before doing anything with a
    /// session whose standing is not [`Standing::Measured`]. Opening it first
    /// is deliberate and unavoidable: the question has to be drawn on the same
    /// panel it is asking about.
    ///
    /// # Errors
    ///
    /// Returns an error when the unlock phrase is wrong, the probe fails, the
    /// geometry or touch checks disagree with the resolved profile, no profile
    /// could be derived from the probe, or the framebuffer cannot be opened.
    pub fn open_including_untested(
        unlock: Option<&str>,
        touch_transform: TouchTransform,
    ) -> Result<(Self, Standing), DisplayError> {
        if unlock != Some(OWNER_UNLOCK_PHRASE) {
            return Err(DisplayError::UnlockMissing);
        }
        let snapshot = probe_for_session().map_err(DisplayError::Probe)?;
        let (profile, standing) = resolve_profile(&snapshot, touch_transform)?;
        let policy = match standing {
            Standing::Measured => WritePolicy::ReadyOnly,
            Standing::AwaitingReview | Standing::UntestedFirmware | Standing::Unmeasured => {
                WritePolicy::OwnerAccepted
            }
        };
        let session = Self::open_verified(profile, snapshot, Path::new("/dev/fb0"), policy)?;
        Ok((session, standing))
    }

    fn open_for_attended_validation() -> Result<Self, DisplayError> {
        let snapshot = probe_device().map_err(DisplayError::Probe)?;
        let profile = kobo_profile::identify_profile(&snapshot).ok_or_else(|| {
            DisplayError::ProfileRejected(vec![
                "no supported hardware profile matched this device".to_owned()
            ])
        })?;
        Self::open_verified(
            profile,
            snapshot,
            Path::new("/dev/fb0"),
            WritePolicy::AttendedCandidateValidation,
        )
    }

    fn open_verified(
        profile: &'static DeviceProfile,
        snapshot: DeviceSnapshot,
        framebuffer_path: &Path,
        policy: WritePolicy,
    ) -> Result<Self, DisplayError> {
        let report = profile.validate(&snapshot);
        if !report.mismatches.is_empty() {
            return Err(DisplayError::ProfileRejected(report.mismatches));
        }
        let mut blockers = report.write_blockers;
        match policy {
            WritePolicy::ReadyOnly => {}
            WritePolicy::Attended => blockers = profile.attended_write_blockers(&snapshot),
            WritePolicy::AttendedCandidateValidation => {
                blockers = profile.attended_write_blockers(&snapshot);
                blockers.retain(|blocker| blocker != WRITE_EVIDENCE_PENDING);
            }
            WritePolicy::OwnerAccepted => blockers = profile.unwaivable_write_blockers(&snapshot),
        }
        if !blockers.is_empty() {
            return Err(DisplayError::WriteRejected(blockers));
        }
        let framebuffer = snapshot
            .framebuffer
            .as_ref()
            .ok_or_else(|| DisplayError::ProfileRejected(vec!["framebuffer missing".to_owned()]))?;
        let geometry = SurfaceGeometry {
            width: framebuffer.width,
            height: framebuffer.height,
            stride: framebuffer.stride,
            bits_per_pixel: framebuffer.bits_per_pixel,
            memory_length: u64::from(framebuffer.memory_length),
        };
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(framebuffer_path)?;
        Ok(Self {
            framebuffer: file,
            geometry,
            backend: Backend::from_controller(profile.framebuffer_controller),
            profile,
            calibrated: OnceLock::new(),
            snapshot,
            panel_work: Arc::default(),
            outbox: Outbox::default(),
        })
    }

    #[must_use]
    pub fn profile(&self) -> &'static DeviceProfile {
        self.calibrated.get().copied().unwrap_or(self.profile)
    }

    /// Adopts a touch calibration for a reader with no measured profile.
    ///
    /// Returns the profile every later tap should be mapped through. The
    /// rebuilt profile is checked against the probe exactly as the original
    /// was, so a calibration cannot smuggle in anything but a transform.
    ///
    /// # Errors
    ///
    /// When the session's profile is a measured one, when a calibration was
    /// already adopted, or when the rebuilt profile no longer matches the
    /// probe.
    pub fn adopt_touch_calibration(
        &self,
        mapping: kobo_profile::TouchMapping,
    ) -> Result<&'static DeviceProfile, DisplayError> {
        let profile =
            kobo_profile::provisional::recalibrated(self.profile, &self.snapshot, mapping)
                .map_err(|reason| DisplayError::ProfileRejected(vec![reason]))?;
        let report = profile.validate(&self.snapshot);
        if !report.mismatches.is_empty() {
            return Err(DisplayError::ProfileRejected(report.mismatches));
        }
        self.calibrated.set(profile).map_err(|_| {
            DisplayError::ProfileRejected(vec![
                "a touch calibration was already adopted in this session".to_owned(),
            ])
        })?;
        Ok(profile)
    }

    #[must_use]
    pub fn snapshot(&self) -> &DeviceSnapshot {
        &self.snapshot
    }

    /// The panel-controller interface this device speaks.
    #[must_use]
    pub fn backend(&self) -> Backend {
        self.backend
    }

    #[must_use]
    pub fn geometry(&self) -> SurfaceGeometry {
        self.geometry
    }

    /// How to lay colour pixels out for this panel, when it can show them.
    ///
    /// `None` on a greyscale panel, and on a colour panel whose framebuffer
    /// bitfields do not resolve to one byte per channel. Callers that get
    /// `None` render in grey exactly as before; callers that get `Some` may
    /// build regions with [`surface::RegionSnapshot::from_rgb`] and submit
    /// them with [`crate::refresh::RefreshIntent::ColourContent`].
    #[must_use]
    pub fn colour(&self) -> Option<surface::ChannelOrder> {
        let profile = self.profile();
        profile
            .colour_panel
            .then(|| surface::ChannelOrder::from_profile(profile))
            .flatten()
    }

    /// The plan as this panel can run it: a colour intent on a panel without
    /// a colour filter becomes the quality update it would have been anyway,
    /// so the flags asking for colour processing never reach a driver that
    /// was not written to expect them.
    fn for_this_panel(&self, plan: RefreshPlan) -> RefreshPlan {
        if self.colour().is_some() {
            plan
        } else {
            RefreshPlan {
                intent: plan.intent.without_colour(),
                ..plan
            }
        }
    }

    /// Captures the exact current bytes of `region` so they can be restored.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is invalid or the read fails.
    pub fn capture(&self, region: Rect) -> Result<RegionSnapshot, DisplayError> {
        let _work = self.lock_panel_work()?;
        Ok(surface::read_region(
            &self.framebuffer,
            self.geometry,
            region,
        )?)
    }

    /// Writes a previously captured region back to the exact place it came
    /// from. The snapshot carries its own validated placement, so no other
    /// region can be addressed.
    ///
    /// # Errors
    ///
    /// Returns an error when an overlapping panel update cannot be completed
    /// or the write fails.
    pub fn restore(&self, snapshot: &RegionSnapshot) -> Result<(), DisplayError> {
        self.restore_timed(snapshot).map(|_| ())
    }

    /// [`Self::restore`], with the time spent making the destination safe to
    /// overwrite.
    ///
    /// Panel updates read from the shared framebuffer after submission. A
    /// later write may proceed immediately when it is elsewhere on the panel,
    /// but an overlapping write first completes the earlier update. The lock
    /// covers both that check and the write, so two callers cannot race a new
    /// overlapping submission into the gap.
    ///
    /// # Errors
    ///
    /// Returns an error when the work lock is unavailable, an overlapping
    /// update cannot be completed, or the framebuffer write fails.
    pub fn restore_timed(
        &self,
        snapshot: &RegionSnapshot,
    ) -> Result<RefreshFenceTiming, DisplayError> {
        let work = self.lock_panel_work()?;
        let region = snapshot.placement().region();
        let (_work, timing) =
            self.finish_matching(work, |unfinished| unfinished.region.intersects(region))?;
        surface::write_region(&self.framebuffer, self.geometry, snapshot)?;
        Ok(timing)
    }

    /// Writes rendered grey rows into `region`, once nothing still being
    /// shown overlaps it, as [`Self::restore_timed`] does for a snapshot.
    ///
    /// Also answers how long converting the pixels took, which is part of the
    /// write and not beside it.
    ///
    /// # Errors
    ///
    /// Returns an error when the work lock is unavailable, an overlapping
    /// update cannot be completed, the rows are not the region's, or the
    /// framebuffer write fails.
    pub fn write_grey_rows<'a>(
        &self,
        region: Rect,
        rows: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<(RefreshFenceTiming, Duration), DisplayError> {
        let work = self.lock_panel_work()?;
        let (_work, timing) =
            self.finish_matching(work, |unfinished| unfinished.region.intersects(region))?;
        let converting = surface::write_grey_rows(&self.framebuffer, self.geometry, region, rows)?;
        Ok((timing, converting))
    }

    /// [`Self::write_grey_rows`] for rows of RGB.
    ///
    /// # Errors
    ///
    /// As [`Self::write_grey_rows`].
    pub fn write_rgb_rows<'a>(
        &self,
        region: Rect,
        rows: impl IntoIterator<Item = &'a [u8]>,
        order: surface::ChannelOrder,
    ) -> Result<(RefreshFenceTiming, Duration), DisplayError> {
        let work = self.lock_panel_work()?;
        let (_work, timing) =
            self.finish_matching(work, |unfinished| unfinished.region.intersects(region))?;
        let converting =
            surface::write_rgb_rows(&self.framebuffer, self.geometry, region, rows, order)?;
        Ok((timing, converting))
    }

    /// Submits one hardware update for `plan` and waits for it to complete.
    ///
    /// A fresh high-entropy marker is generated for every update. Markers are a
    /// global namespace shared with the stock reader, so a low fixed marker
    /// could be matched against another process's update.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is invalid or either ioctl fails.
    pub fn refresh(&self, plan: RefreshPlan) -> Result<(), DisplayError> {
        self.refresh_timed(plan).map(|_| ())
    }

    /// Submits one update without waiting for the panel to finish it.
    ///
    /// The update remains owned by this session. Before a later framebuffer
    /// write touches the same region, [`Self::restore`] completes it. Full
    /// cleaning updates first complete all earlier work so the controller
    /// cannot combine a clean with stale partial updates. The outstanding set
    /// is bounded even when every update is disjoint.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is invalid, the work lock is
    /// unavailable, an earlier update cannot be completed, or submission
    /// fails.
    pub fn refresh_deferred(
        &self,
        plan: RefreshPlan,
    ) -> Result<RefreshSubmissionTiming, DisplayError> {
        surface::RegionPlacement::new(self.geometry, plan.region)?;
        // Behind whatever is still being sent beside this, so updates reach
        // the panel in the order they were made.
        let mut work = self.panel_work.all_sent(self.lock_panel_work()?)?;
        let mut prior = RefreshFenceTiming::default();
        if plan.full {
            (work, prior) = self.finish_matching(work, |_| true)?;
        } else if work.unfinished.len() >= PANEL_WORK_LIMIT {
            let oldest = work.unfinished.front().map(|refresh| refresh.marker);
            (work, prior) = self.finish_matching(work, |refresh| Some(refresh.marker) == oldest)?;
        }
        let issued = self.issue(plan, &mut work)?;
        work.unfinished.push_back(PanelRefresh {
            marker: issued.marker,
            region: plan.region,
            sent_at: Instant::now(),
            request: issued.request,
            watch: Watch::Nobody,
        });
        Ok(RefreshSubmissionTiming {
            request: issued.request,
            submitted_waveform: issued.submitted_waveform,
            translated_waveform: issued.translated_waveform,
            submit: issued.submit,
            prior,
            unfinished: work.unfinished.len(),
        })
    }

    /// [`Self::refresh_deferred`] with the submission made on a thread of its
    /// own, for a caller that found the region free with [`Self::free_for`].
    ///
    /// Handing an update over takes no time unless a wait for another one is
    /// under way, which holds the kernel's lock. [`Self::free_for`] keeps
    /// those waits short, and what is left of them is spent on that thread
    /// rather than on one that also reads touches.
    ///
    /// The region counts as unfinished from here on, so nothing is written
    /// over it before the kernel has read it. `sent` is called with what the
    /// submission measured, and `wake` once the next step can be taken. A
    /// submission the kernel refuses is reported by the next call that asks
    /// whether the panel is free.
    ///
    /// # Errors
    ///
    /// As [`Self::refresh_deferred`], which this falls back to when no thread
    /// can be had.
    pub fn refresh_beside(
        &self,
        plan: RefreshPlan,
        wake: &Wake,
        sent: impl FnOnce(&RefreshSubmissionTiming) + Send + 'static,
    ) -> Result<(), DisplayError> {
        surface::RegionPlacement::new(self.geometry, plan.region)?;
        // Not on the board that only pauses between updates. Everything is
        // called free there, and the pause is made on the way through
        // [`Self::refresh_deferred`].
        let beside = self.profile.completion_wait != CompletionWait::BypassUnreliableMxcfb
            && self.free_for(plan.region, plan.full, wake)?;
        if let (true, Ok(framebuffer)) = (beside, self.framebuffer.try_clone()) {
            let request = self.request(plan)?;
            let sending = Sending {
                refresh: PanelRefresh {
                    marker: request.marker,
                    region: plan.region,
                    sent_at: Instant::now(),
                    request,
                    watch: Watch::Sending,
                },
                send: Box::new(move |request| send_update(&framebuffer, request)),
                sent: Box::new(sent),
                wake: Arc::clone(wake),
            };
            return match self.outbox.post(&self.panel_work, sending)? {
                None => Ok(()),
                Some(sending) => {
                    let timing = self.refresh_deferred(plan)?;
                    (sending.sent)(&timing);
                    Ok(())
                }
            };
        }
        sent(&self.refresh_deferred(plan)?);
        Ok(())
    }

    /// Completes every update submitted through [`Self::refresh_deferred`].
    ///
    /// Called before the panel is handed back to the stock reader and before
    /// lifecycle operations that change display ownership.
    ///
    /// # Errors
    ///
    /// Returns an error when the work lock is unavailable or an unfinished
    /// update cannot be completed.
    pub fn finish_pending(&self) -> Result<RefreshFenceTiming, DisplayError> {
        let work = self.lock_panel_work()?;
        let (_work, timing) = self.finish_matching(work, |_| true)?;
        Ok(timing)
    }

    /// Whether `region` could be written and submitted now without waiting
    /// for the panel, `full` being what the plan for it will ask for.
    ///
    /// A panel takes a few hundred milliseconds over an update, and a write
    /// that overlaps one still being shown has to wait for it. A caller with
    /// nothing else to do can leave that to [`Self::write_grey_rows`] and
    /// [`Self::refresh_deferred`]. One that also reads the touch screen
    /// cannot: a finger that lands meanwhile is not seen until the wait is
    /// over. So it asks here first. On `false` the waiting has begun on a
    /// thread of its own, `wake` is called as each update it was waiting for
    /// ends, and the caller asks again then.
    ///
    /// The answer holds until something else is submitted, so it is only good
    /// for the one thread that draws.
    ///
    /// # Errors
    ///
    /// Returns an error when the work lock is unavailable or an update in the
    /// way was waited for and could not be completed.
    pub fn free_for(&self, region: Rect, full: bool, wake: &Wake) -> Result<bool, DisplayError> {
        if self.profile.completion_wait == CompletionWait::BypassUnreliableMxcfb {
            // Nothing is waited for on this board, only a pause shorter than
            // starting a thread for it.
            return Ok(true);
        }
        let alone = self.backend == Backend::Mxcfb;
        self.panel_work.free_for(region, full, alone, wake, || {
            let framebuffer = self.framebuffer.try_clone().ok()?;
            let backend = self.backend;
            Some(move |marker| wait_for_update(&framebuffer, backend, marker))
        })
    }

    /// [`Self::refresh`], instrumented.
    ///
    /// Measures the submit and wait ioctls separately and reads back the
    /// waveform the driver actually selected: both vendors' `SEND_UPDATE`
    /// requests are in-out, and the driver copies the translated waveform mode
    /// back into the struct. The regular [`Self::refresh`] path discards it.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is invalid or either ioctl fails.
    pub fn refresh_timed(&self, plan: RefreshPlan) -> Result<RefreshTiming, DisplayError> {
        // Validate the region against this exact surface before the kernel sees it.
        surface::RegionPlacement::new(self.geometry, plan.region)?;
        let mut work = self.lock_panel_work()?;
        (work, _) = self.finish_matching(work, |_| true)?;
        let issued = self.issue(plan, &mut work)?;
        // Retain the marker until a successful wait, including on this
        // synchronous path. A failed wait must not forget outstanding work.
        work.unfinished.push_back(PanelRefresh {
            marker: issued.marker,
            region: plan.region,
            sent_at: Instant::now(),
            request: issued.request,
            watch: Watch::Nobody,
        });
        let (_work, completed) =
            self.finish_matching(work, |refresh| refresh.marker == issued.marker)?;
        Ok(RefreshTiming {
            request: issued.request,
            submitted_waveform: issued.submitted_waveform,
            translated_waveform: issued.translated_waveform,
            submit: issued.submit,
            wait: completed.wait,
        })
    }

    /// What asking for `requested` comes to on this panel, under a marker of
    /// its own.
    fn request(&self, requested: RefreshPlan) -> Result<RefreshRequest, DisplayError> {
        Ok(RefreshRequest {
            marker: unique_marker()?,
            backend: self.backend,
            requested,
            applied: self.for_this_panel(requested),
            translated_waveform: None,
        })
    }

    fn issue(
        &self,
        requested: RefreshPlan,
        work: &mut PanelWork,
    ) -> Result<IssuedRefresh, DisplayError> {
        let mut request = self.request(requested)?;
        let started = Instant::now();
        let sent = send_update(&self.framebuffer, &request);
        let submit = started.elapsed();
        work.observe_send(&mut request, &sent, submit);
        let translated_waveform = sent?;
        Ok(IssuedRefresh {
            marker: request.marker,
            request,
            submitted_waveform: request.applied.waveform(self.backend),
            translated_waveform,
            submit,
        })
    }

    /// Read bounded kernel-operation observations without completing pending
    /// updates. Enable `KOBO_FRAME_TIMING=1` before launch to also capture JSON
    /// records on stderr. The ring reports omissions and is not a complete log.
    ///
    /// # Errors
    /// Returns an error if the panel-work lock is poisoned.
    pub fn refresh_observations(&self) -> Result<RefreshObservations, DisplayError> {
        Ok(self.lock_panel_work()?.observations.snapshot())
    }

    fn wait_for_marker(&self, marker: u32) -> Result<RefreshPhase, DisplayError> {
        if self.profile.completion_wait == CompletionWait::BypassUnreliableMxcfb {
            // Every fence comes through here, so this is the one place a
            // stalling completion ioctl has to be kept out of. The marker is
            // still retired, so overlapping writes and hand-back proceed.
            sleep(BYPASSED_COMPLETION_PACING);
            return Ok(RefreshPhase::Paced);
        }
        wait_for_update(&self.framebuffer, self.backend, marker)
    }

    fn finish_matching<'a>(
        &'a self,
        work: MutexGuard<'a, PanelWork>,
        selected: impl Fn(&PanelRefresh) -> bool,
    ) -> Result<(MutexGuard<'a, PanelWork>, RefreshFenceTiming), DisplayError> {
        self.panel_work
            .finish_matching(work, selected, |marker| self.wait_for_marker(marker))
    }

    fn lock_panel_work(&self) -> Result<MutexGuard<'_, PanelWork>, DisplayError> {
        self.panel_work.lock()
    }
}

/// Hands one update to the kernel, which answers with the waveform it chose.
///
/// Apart from the session for the reason [`wait_for_update`] is.
fn send_update(framebuffer: &File, request: &RefreshRequest) -> io::Result<u32> {
    match request.backend {
        Backend::Hwtcon => {
            let mut update = request.applied.hwtcon_update_data(request.marker);
            hwtcon::send_update(framebuffer, &mut update)?;
            Ok(update.waveform_mode)
        }
        Backend::Mxcfb => {
            let mut update = request.applied.mxcfb_update_data(request.marker);
            mxcfb::send_update(framebuffer, &mut update)?;
            Ok(update.waveform_mode)
        }
    }
}

/// Waits in the kernel for one update to finish.
///
/// Apart from the session, so that a thread beside the caller can make the
/// same wait on a descriptor of its own.
fn wait_for_update(
    framebuffer: &File,
    backend: Backend,
    marker: u32,
) -> Result<RefreshPhase, DisplayError> {
    // The two backends currently use the same request shape. Keeping the
    // calls separate makes the hardware boundary explicit if either ABI
    // changes later.
    match backend {
        Backend::Hwtcon => {
            let mut wait = hwtcon::HwtconUpdateMarkerData {
                update_marker: marker,
                collision_test: 0,
            };
            hwtcon::wait_for_update_complete(framebuffer, &mut wait)?;
        }
        Backend::Mxcfb => {
            // Bounded, because some i.MX6SLL drivers hold this call for
            // about five seconds after the update has finished. Giving up
            // early treats the update as done, which at worst lets the
            // next write start on a region still settling. That is a
            // faint mark for one refresh, and far better than a frozen
            // screen.
            let framebuffer = framebuffer.try_clone()?;
            let started = Instant::now();
            match crate::refresh::wait_bounded(crate::refresh::MXCFB_WAIT_LIMIT, move || {
                let mut wait = mxcfb::MxcfbUpdateMarkerData {
                    update_marker: marker,
                    collision_test: 0,
                };
                mxcfb::wait_for_update_complete(&framebuffer, &mut wait)
            }) {
                crate::refresh::BoundedWait::Finished(result) => result?,
                crate::refresh::BoundedWait::TimedOut => eprintln!(
                    "refresh: the panel had not confirmed update {marker:#x} after {} ms; carrying on",
                    started.elapsed().as_millis()
                ),
            }
        }
    }
    Ok(RefreshPhase::Completed)
}

impl Drop for DisplaySession {
    fn drop(&mut self) {
        let _ = self.finish_pending();
    }
}

#[derive(Clone, Copy, Debug)]
struct IssuedRefresh {
    marker: u32,
    request: RefreshRequest,
    submitted_waveform: u32,
    translated_waveform: u32,
    submit: Duration,
}

/// Work completed before a framebuffer write or refresh submission could
/// safely proceed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RefreshFenceTiming {
    /// Number of earlier updates completed.
    pub completed: usize,
    /// Time spent inside completion ioctls.
    pub wait: Duration,
    /// Age of the oldest completed update when the fence began.
    pub oldest: Duration,
}

/// What one non-blocking refresh submission measured.
#[derive(Clone, Copy, Debug)]
pub struct RefreshSubmissionTiming {
    pub request: RefreshRequest,
    pub submitted_waveform: u32,
    pub translated_waveform: u32,
    pub submit: Duration,
    /// Earlier work completed before this update could be submitted.
    pub prior: RefreshFenceTiming,
    /// Number of unfinished updates retained after submission.
    pub unfinished: usize,
}

/// What one instrumented refresh measured.
#[derive(Clone, Copy, Debug)]
pub struct RefreshTiming {
    pub request: RefreshRequest,
    /// The waveform constant submitted with the update.
    pub submitted_waveform: u32,
    /// The waveform the driver copied back after translating the request
    /// through the device's waveform table.
    pub translated_waveform: u32,
    /// How long the submit ioctl took.
    pub submit: Duration,
    /// How long the wait-for-complete ioctl blocked.
    pub wait: Duration,
}

/// Runs one fixed, bounded, restoration-verified candidate display check.
///
/// This is the only operation allowed to ignore the evidence-pending blocker.
/// It never exposes the underlying candidate-capable [`DisplaySession`]; the
/// regions, waveform intent, restoration, and verification all remain owned by
/// this hardware boundary. Geometry, framebuffer safety, and exact identity
/// blockers are still enforced before the framebuffer is opened.
///
/// # Errors
///
/// Returns an error when probing or exact validation fails, a fixed region is
/// invalid, a framebuffer operation fails, or restored bytes differ.
pub fn run_attended_smoke(
    stage: AttendedSmokeStage,
    unlock: Option<&str>,
) -> Result<String, DisplayError> {
    if unlock != Some(ATTENDED_SMOKE_UNLOCK_PHRASE) {
        return Err(DisplayError::UnlockMissing);
    }
    let session = DisplaySession::open_for_attended_validation()?;
    let plan = RefreshPlan::new(
        SMOKE_FIXED_REGION,
        stage.intent(),
        false,
        session.geometry().width,
        session.geometry().height,
    )
    .ok_or_else(|| DisplayError::Smoke("fixed region is not inside this screen".to_owned()))?;

    match stage {
        AttendedSmokeStage::DisplayOnly => {
            session.refresh(plan)?;
            Ok("display-only GC16 refresh completed; no pixel byte was written".to_owned())
        }
        AttendedSmokeStage::ReversiblePixels => {
            let original = session.capture(SMOKE_FIXED_REGION)?;
            smoke_show_and_restore(&session, plan, &original)?;
            Ok(format!(
                "reversible GC16 pixel test completed; {} bytes restored and verified",
                original.pixels().len()
            ))
        }
        AttendedSmokeStage::ScreenSnapshot => smoke_screen_snapshot_restore(&session),
        AttendedSmokeStage::WaitTiming => smoke_wait_timing(&session),
        AttendedSmokeStage::FastFeedback => {
            let original = session.capture(SMOKE_FIXED_REGION)?;
            smoke_show_and_restore(&session, plan, &original)?;
            Ok(format!(
                "reversible DU pixel test completed; {} bytes restored and verified",
                original.pixels().len()
            ))
        }
    }
}

const WAIT_TIMING_ROUNDS: usize = 4;

/// Measures the submit and wait ioctls, reversibly, on the patch region.
///
/// Each of the three offered waveforms is driven [`WAIT_TIMING_ROUNDS`] times
/// through an invert-and-restore pair, and every update reports the waveform
/// the driver actually translated the request to alongside both ioctl
/// durations. The screen is left exactly as found, and the restoration is
/// verified byte for byte even when a refresh fails mid-run.
fn smoke_wait_timing(session: &DisplaySession) -> Result<String, DisplayError> {
    use std::fmt::Write as _;

    let original = session.capture(SMOKE_PATCH_REGION)?;
    let inverted = original.inverted_rgb();
    // Built before the run, not inside the recovery, so that the error path
    // always has a plan to restore with. A quality update, because this is the
    // last thing the panel is asked to show.
    let restore_plan = smoke_plan_with_intent(
        session,
        SMOKE_PATCH_REGION,
        crate::refresh::RefreshIntent::QualityContent,
    )?;

    let mut lines =
        String::from("update  intent   waveform  translated  submit_us  wait_us  marker\n");
    let mut run = || -> Result<(), DisplayError> {
        let mut update = 0_usize;
        // The stage's own declaration, so that what the invariant test walks
        // and what the panel is actually asked for cannot drift apart.
        for intent in AttendedSmokeStage::WaitTiming.intents().iter().copied() {
            let plan = smoke_plan_with_intent(session, SMOKE_PATCH_REGION, intent)?;
            for _ in 0..WAIT_TIMING_ROUNDS {
                for snapshot in [&inverted, &original] {
                    session.restore(snapshot)?;
                    let timing = session.refresh_timed(plan)?;
                    update += 1;
                    let _ = writeln!(
                        lines,
                        "{update:>6}  {:<8} {:>8}  {:>10}  {:>9}  {:>7}  {}",
                        match intent {
                            crate::refresh::RefreshIntent::QualityContent
                            | crate::refresh::RefreshIntent::ColourContent => "GC16",
                            crate::refresh::RefreshIntent::TextContent => "GL16",
                            crate::refresh::RefreshIntent::FastFeedback => "DU",
                        },
                        timing.submitted_waveform,
                        timing.translated_waveform,
                        timing.submit.as_micros(),
                        timing.wait.as_micros(),
                        timing.request.marker,
                    );
                }
            }
        }
        Ok(())
    };
    let outcome = run();

    // Always leave the screen as found, even when a refresh failed mid-run.
    // The bytes alone are not enough: without a refresh the panel goes on
    // showing the inverted patch, so the owner is left looking at the failure.
    let restored = session
        .restore(&original)
        .and_then(|()| session.refresh(restore_plan));
    outcome?;
    restored?;
    let verify = session.capture(SMOKE_PATCH_REGION)?;
    if !verify.matches(&original) {
        return Err(DisplayError::Smoke(
            "patch region does not match the original bytes".to_owned(),
        ));
    }
    Ok(format!(
        "{lines}wait timing completed; {} bytes restored and verified",
        original.pixels().len()
    ))
}

/// Whether a smoke update asks for a full, cleaning refresh.
///
/// It does not, and the invariant test asserts the consequence: every smoke
/// update is partial. Shared with the test rather than written twice, so that
/// flipping it here fails there instead of quietly widening what an
/// owner-attended stage is allowed to do to the panel.
const SMOKE_UPDATE_IS_FULL: bool = false;

fn smoke_plan_with_intent(
    session: &DisplaySession,
    region: Rect,
    intent: crate::refresh::RefreshIntent,
) -> Result<RefreshPlan, DisplayError> {
    RefreshPlan::new(
        region,
        intent,
        SMOKE_UPDATE_IS_FULL,
        session.geometry().width,
        session.geometry().height,
    )
    .ok_or_else(|| DisplayError::Smoke(format!("region {region:?} is not inside this screen")))
}

fn smoke_screen_snapshot_restore(session: &DisplaySession) -> Result<String, DisplayError> {
    let geometry = session.geometry();
    let whole_screen = Rect {
        x: 0,
        y: 0,
        width: geometry.width,
        height: geometry.height,
    };
    let screen = session.capture(whole_screen)?;
    let patch = session.capture(SMOKE_PATCH_REGION)?;
    let patch_plan = smoke_plan_for(session, SMOKE_PATCH_REGION)?;
    let screen_plan = smoke_plan_for(session, whole_screen)?;

    let shown = session
        .restore(&patch.inverted_rgb())
        .and_then(|()| session.refresh(patch_plan));
    if shown.is_ok() {
        sleep(SMOKE_VISIBLE_HOLD);
    }
    let restored = session
        .restore(&screen)
        .and_then(|()| session.refresh(screen_plan));
    shown?;
    restored?;

    let verify = session.capture(SMOKE_PATCH_REGION)?;
    if !verify.matches(&patch) {
        return Err(DisplayError::Smoke(
            "the changed region was not restored by the whole-screen write".to_owned(),
        ));
    }
    Ok(format!(
        "whole-screen snapshot and restore completed; {} screen bytes captured, \
         {} bytes changed and verified restored",
        screen.pixels().len(),
        patch.pixels().len()
    ))
}

fn smoke_plan_for(session: &DisplaySession, region: Rect) -> Result<RefreshPlan, DisplayError> {
    RefreshPlan::new(
        region,
        crate::refresh::RefreshIntent::QualityContent,
        false,
        session.geometry().width,
        session.geometry().height,
    )
    .ok_or_else(|| DisplayError::Smoke(format!("region {region:?} is not inside this screen")))
}

fn smoke_show_and_restore(
    session: &DisplaySession,
    plan: RefreshPlan,
    original: &RegionSnapshot,
) -> Result<(), DisplayError> {
    let shown = session
        .restore(&original.inverted_rgb())
        .and_then(|()| session.refresh(plan));
    if shown.is_ok() {
        sleep(SMOKE_VISIBLE_HOLD);
    }
    let restored = session
        .restore(original)
        .and_then(|()| session.refresh(plan));
    shown?;
    restored?;

    let verify = session.capture(original.placement().region())?;
    if verify.matches(original) {
        Ok(())
    } else {
        Err(DisplayError::Smoke(
            "restored region does not match the original bytes".to_owned(),
        ))
    }
}

/// Returns a random nonzero update marker.
///
/// # Errors
///
/// Returns an error when the system random source is unreadable.
fn unique_marker() -> Result<u32, DisplayError> {
    let mut bytes = [0_u8; 4];
    kobo_abi::entropy::random_bytes(&mut bytes)?;
    // Keep the value large so it cannot coincide with the small sequential
    // markers the stock reader is observed to use.
    Ok((u32::from_le_bytes(bytes) | 0x4000_0000).max(1))
}

#[cfg(test)]
mod tests {
    use super::{
        unique_marker, AttendedSmokeStage, DisplayError, DisplaySession, PanelRefresh, PanelWork,
        Rect, RefreshPlan, WritePolicy, ATTENDED_SMOKE_UNLOCK_PHRASE, OWNER_UNLOCK_PHRASE,
        SMOKE_FIXED_REGION, SMOKE_PATCH_REGION, SMOKE_UPDATE_IS_FULL, SMOKE_VISIBLE_HOLD,
    };
    use crate::surface::{RegionPlacement, SurfaceGeometry};
    use kobo_abi::{hwtcon, mxcfb};
    use kobo_profile::{
        DeviceProfile, DeviceSnapshot, FramebufferSnapshot, IdentitySnapshot, TouchSnapshot,
        CLARA_BW_391, ELIPSA_2E_389, WRITE_EVIDENCE_PENDING,
    };
    use std::path::Path;
    use std::time::Instant;

    pub(super) fn pending(marker: u32, region: Rect) -> PanelRefresh {
        PanelRefresh {
            marker,
            region,
            sent_at: Instant::now(),
            request: super::RefreshRequest {
                marker,
                backend: crate::refresh::Backend::Hwtcon,
                requested: RefreshPlan {
                    region,
                    intent: crate::refresh::RefreshIntent::TextContent,
                    full: false,
                },
                applied: RefreshPlan {
                    region,
                    intent: crate::refresh::RefreshIntent::TextContent,
                    full: false,
                },
                translated_waveform: Some(0),
            },
            watch: super::Watch::Nobody,
        }
    }

    /// A bypassed wait still retires the marker, so later overlapping writes
    /// and the hand-back are not held up, but the record says it was paced
    /// rather than claiming the panel finished.
    #[test]
    fn a_paced_wait_retires_the_marker_without_claiming_completion() {
        let mut work = PanelWork::default();
        work.unfinished.push_back(pending(7, SMOKE_FIXED_REGION));
        let timing = work
            .finish_matching(|_| true, |_| Ok(super::RefreshPhase::Paced))
            .unwrap();
        assert_eq!(timing.completed, 1);
        assert!(work.unfinished.is_empty());
        let observed = work.observations.snapshot();
        assert_eq!(observed.records.len(), 1);
        assert_eq!(observed.records[0].phase, super::RefreshPhase::Paced);
    }

    #[test]
    fn failed_wait_keeps_pending_marker_and_retries_never_repeat_a_completion() {
        let region = SMOKE_FIXED_REGION;
        let mut work = PanelWork::default();
        for marker in 1..=3 {
            work.unfinished.push_back(pending(marker, region));
        }
        assert!(work
            .finish_matching(
                |_| true,
                |marker| {
                    if marker == 2 {
                        Err(DisplayError::Io(std::io::Error::from_raw_os_error(5)))
                    } else {
                        Ok(super::RefreshPhase::Completed)
                    }
                }
            )
            .is_err());
        assert_eq!(
            work.unfinished
                .iter()
                .map(|item| item.marker)
                .collect::<Vec<_>>(),
            vec![2, 3]
        );
        let observed = work.observations.snapshot();
        assert_eq!(observed.records.len(), 2);
        assert_eq!(observed.records[0].phase, super::RefreshPhase::Completed);
        assert_eq!(
            observed.records[1].phase,
            super::RefreshPhase::CompletionFailed
        );
        assert_eq!(observed.records[1].request.marker, 2);
        assert_eq!(observed.records[1].errno, Some(5));
        assert_eq!(work.observations.snapshot().records, observed.records);
        let recovered = work
            .finish_matching(|_| true, |_| Ok(super::RefreshPhase::Completed))
            .unwrap();
        assert_eq!(recovered.completed, 2);
        assert!(work.unfinished.is_empty());
        let observed = work.observations.snapshot();
        assert_eq!(
            observed
                .records
                .iter()
                .filter(|item| item.phase == super::RefreshPhase::Completed)
                .map(|item| item.request.marker)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(
            work.finish_matching(|_| true, |_| panic!("no pending work"))
                .unwrap()
                .completed,
            0
        );
    }

    #[test]
    fn failed_submit_reports_no_translation_or_completion() {
        let display = DisplaySession::open_verified(
            &CLARA_BW_391,
            matched_snapshot(),
            Path::new("/dev/null"),
            WritePolicy::ReadyOnly,
        )
        .unwrap();
        let plan = RefreshPlan::new(
            SMOKE_FIXED_REGION,
            crate::refresh::RefreshIntent::ColourContent,
            false,
            CLARA_BW_391.width,
            CLARA_BW_391.height,
        )
        .unwrap();
        assert!(display.refresh_timed(plan).is_err());
        let observations = display.refresh_observations().unwrap();
        assert_eq!(observations.records.len(), 1);
        let failure = observations.records[0];
        assert_eq!(failure.phase, super::RefreshPhase::SubmissionFailed);
        assert_eq!(failure.request.translated_waveform, None);
        assert_eq!(
            failure.request.requested.intent,
            crate::refresh::RefreshIntent::ColourContent
        );
        assert_eq!(
            failure.request.applied.intent,
            crate::refresh::RefreshIntent::QualityContent
        );
        assert!(failure.request.marker >= 0x4000_0000);
        assert_eq!(
            display.refresh_observations().unwrap().records,
            observations.records
        );
    }

    #[test]
    fn selecting_overlapping_panel_work_keeps_disjoint_updates_in_order() {
        let mut work = PanelWork::default();
        work.unfinished.push_back(pending(
            1,
            Rect {
                x: 0,
                y: 0,
                width: 20,
                height: 20,
            },
        ));
        work.unfinished.push_back(pending(
            2,
            Rect {
                x: 100,
                y: 100,
                width: 20,
                height: 20,
            },
        ));
        work.unfinished.push_back(pending(
            3,
            Rect {
                x: 10,
                y: 10,
                width: 20,
                height: 20,
            },
        ));
        let write = Rect {
            x: 15,
            y: 15,
            width: 2,
            height: 2,
        };

        let selected = work.matching(|refresh| refresh.region.intersects(write));
        assert_eq!(
            selected
                .iter()
                .map(|refresh| refresh.marker)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(
            work.unfinished
                .iter()
                .map(|refresh| refresh.marker)
                .collect::<Vec<_>>(),
            vec![1, 2, 3],
        );
        assert!(work.remove(1));
        assert!(work.remove(3));
        assert_eq!(
            work.unfinished
                .iter()
                .map(|refresh| refresh.marker)
                .collect::<Vec<_>>(),
            vec![2]
        );
    }

    /// A reader with the Clara BW's panel and an identity no profile claims.
    fn unclaimed_snapshot() -> DeviceSnapshot {
        snapshot_for(
            &CLARA_BW_391,
            IdentitySnapshot {
                serial_prefix: Some("N999".into()),
                firmware_version: Some("4.45.23697".into()),
                kernel_release: Some("4.9.77".into()),
                device_code: Some(999),
            },
        )
    }

    const SWAPPED: kobo_profile::TouchMapping = kobo_profile::TouchMapping {
        swap_axes: true,
        mirror_x: true,
        mirror_y: true,
    };

    #[test]
    fn a_measured_reader_keeps_its_own_transform_whatever_the_caller_offers() {
        let (profile, standing) = super::resolve_profile(
            &matched_snapshot(),
            kobo_profile::TouchTransform::Calibrated(SWAPPED),
        )
        .unwrap();
        assert_eq!(profile.id, CLARA_BW_391.id);
        assert_eq!(profile.touch_transform, CLARA_BW_391.touch_transform);
        assert_eq!(standing, super::Standing::Measured);
    }

    #[test]
    fn a_write_ready_profile_still_rejects_a_different_kernel() {
        assert_kernel_mismatch_rejected(&CLARA_BW_391);
    }

    #[test]
    fn the_tolino_shine_5_rejects_a_different_kernel_even_while_awaiting_review() {
        assert_kernel_mismatch_rejected(&kobo_profile::TOLINO_SHINE_5_T302);
    }

    fn assert_kernel_mismatch_rejected(expected: &DeviceProfile) {
        // The converted Shine 5 shares the Clara BW's hardware and product ID.
        let mut snapshot = matched_snapshot();
        snapshot.identity.serial_prefix = Some(expected.serial_prefix.into());
        snapshot.identity.kernel_release = Some("unmeasured-kernel".into());
        let (profile, standing) =
            super::resolve_profile(&snapshot, kobo_profile::TouchTransform::Direct).unwrap();
        assert_eq!(profile.id, expected.id);
        assert_eq!(standing, super::Standing::UntestedFirmware);
        assert!(matches!(
            DisplaySession::open_verified(
                profile,
                snapshot,
                Path::new("/dev/null"),
                WritePolicy::OwnerAccepted,
            ),
            Err(super::DisplayError::WriteRejected(_))
        ));
    }

    #[test]
    fn the_forma_candidate_is_only_claimed_for_its_measured_identity_and_pose() {
        use kobo_profile::{Standing, TouchTransform, FORMA_377};
        let mut snapshot = snapshot_for(
            &FORMA_377,
            IdentitySnapshot {
                serial_prefix: Some("N782".into()),
                firmware_version: Some("4.38.23828".into()),
                kernel_release: Some("4.1.15-00287-gc98fdced63d6".into()),
                device_code: Some(377),
            },
        );
        let resolve =
            |s: &DeviceSnapshot| super::resolve_profile(s, TouchTransform::Direct).unwrap();
        let (profile, standing) = resolve(&snapshot);
        assert_eq!(profile.id, "forma-377");
        assert_eq!(standing, Standing::AwaitingReview);
        assert_eq!(profile.touch_transform, TouchTransform::TransposeMirrorX);
        assert!(kobo_profile::write_ready_profile(&snapshot).is_err());
        assert_eq!(
            profile.validate(&snapshot).write_blockers,
            [WRITE_EVIDENCE_PENDING]
        );
        assert!(profile.unwaivable_write_blockers(&snapshot).is_empty());

        snapshot.identity.kernel_release = Some("4.1.15-other".into());
        assert!(!profile.unwaivable_write_blockers(&snapshot).is_empty());
        let (probed, standing) = resolve(&snapshot);
        assert_eq!(standing, Standing::Unmeasured);
        assert_eq!(probed.id, kobo_profile::provisional::PROVISIONAL_ID);
        assert_eq!(probed.kernel_release, "4.1.15-other");
        assert_eq!(probed.touch_transform, TouchTransform::Direct);
        assert!(!probed.write_ready);
        assert!(kobo_profile::write_ready_profile(&snapshot).is_err());
        assert!(kobo_profile::attended_write_profile(&snapshot).is_err());
        DisplaySession::open_verified(
            probed,
            snapshot.clone(),
            Path::new("/dev/null"),
            WritePolicy::OwnerAccepted,
        )
        .expect("a fresh probe can open for calibration");

        // A second hard blocker cannot be hidden by deriving a new profile.
        snapshot.identity.firmware_version = Some("5.0.1".into());
        assert_eq!(resolve(&snapshot).0.id, profile.id);
        assert!(!profile.unwaivable_write_blockers(&snapshot).is_empty());
        snapshot.identity.firmware_version = Some("4.38.23828".into());
        snapshot.identity.kernel_release = None;
        assert_eq!(resolve(&snapshot).0.id, profile.id);
        snapshot.identity.kernel_release = Some(profile.kernel_release.into());
        snapshot.identity.device_code = Some(380);
        assert_eq!(resolve(&snapshot).1, Standing::Unmeasured);
        snapshot.identity.device_code = Some(377);
        snapshot.framebuffer.as_mut().unwrap().rotation = 1;
        assert_eq!(resolve(&snapshot).1, Standing::Unmeasured);
    }

    #[test]
    fn a_measured_session_refuses_a_touch_calibration() {
        let display = DisplaySession::open_verified(
            &CLARA_BW_391,
            matched_snapshot(),
            Path::new("/dev/null"),
            WritePolicy::ReadyOnly,
        )
        .unwrap();
        assert!(display.adopt_touch_calibration(SWAPPED).is_err());
        assert_eq!(
            display.profile().touch_transform,
            CLARA_BW_391.touch_transform
        );
    }

    #[test]
    fn a_provisional_session_adopts_one_calibration_and_only_one() {
        let snapshot = unclaimed_snapshot();
        let (profile, standing) =
            super::resolve_profile(&snapshot, kobo_profile::TouchTransform::Direct).unwrap();
        assert_eq!(standing, super::Standing::Unmeasured);
        let display = DisplaySession::open_verified(
            profile,
            snapshot,
            Path::new("/dev/null"),
            WritePolicy::OwnerAccepted,
        )
        .unwrap();
        let adopted = display.adopt_touch_calibration(SWAPPED).unwrap();
        assert_eq!(
            adopted.touch_transform,
            kobo_profile::TouchTransform::Calibrated(SWAPPED)
        );
        assert!(std::ptr::eq(display.profile(), adopted));
        assert!(display
            .adopt_touch_calibration(kobo_profile::calibration::ALL_MAPPINGS[0])
            .is_err());
        assert!(std::ptr::eq(display.profile(), adopted));
    }

    fn matched_snapshot() -> DeviceSnapshot {
        snapshot_for(
            &CLARA_BW_391,
            IdentitySnapshot {
                serial_prefix: Some("N365".into()),
                firmware_version: Some("4.45.23697".into()),
                kernel_release: Some("4.9.77".into()),
                device_code: Some(391),
            },
        )
    }

    fn snapshot_for(profile: &DeviceProfile, identity: IdentitySnapshot) -> DeviceSnapshot {
        DeviceSnapshot {
            compatible: profile
                .compatible_fragments
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            model: Some(profile.device_tree_model.to_owned()),
            framebuffer: Some(FramebufferSnapshot {
                id: profile.framebuffer_id.to_owned(),
                width: profile.width,
                height: profile.height,
                virtual_width: profile.virtual_width,
                virtual_height: profile.virtual_height,
                x_offset: profile.x_offset,
                y_offset: profile.y_offset,
                bits_per_pixel: profile.bits_per_pixel,
                grayscale: profile.grayscale,
                stride: profile.stride,
                memory_length: profile.memory_length,
                kind: profile.framebuffer_kind,
                visual: profile.framebuffer_visual,
                rotation: profile.rotation,
                red: profile.red,
                green: profile.green,
                blue: profile.blue,
                alpha: profile.alpha,
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: profile.touch_name.into(),
                x_min: profile.touch_x_min,
                x_max: profile.touch_x_max,
                y_min: profile.touch_y_min,
                y_max: profile.touch_y_max,
            }),
            identity,
        }
    }

    #[test]
    fn refuses_a_wrong_unlock_phrase_before_probing() {
        assert!(matches!(
            DisplaySession::open(None),
            Err(DisplayError::UnlockMissing)
        ));
        assert!(matches!(
            DisplaySession::open(Some("please")),
            Err(DisplayError::UnlockMissing)
        ));
        assert_eq!(OWNER_UNLOCK_PHRASE, "OWNER_ATTENDED_DISPLAY_WRITE");
        assert!(matches!(
            super::run_attended_smoke(AttendedSmokeStage::DisplayOnly, None),
            Err(DisplayError::UnlockMissing)
        ));
        assert!(matches!(
            super::run_attended_smoke(AttendedSmokeStage::DisplayOnly, Some("please")),
            Err(DisplayError::UnlockMissing)
        ));
        assert_ne!(ATTENDED_SMOKE_UNLOCK_PHRASE, OWNER_UNLOCK_PHRASE);
    }

    #[test]
    fn refuses_a_device_whose_identity_does_not_match() {
        for identity in [
            IdentitySnapshot::default(),
            IdentitySnapshot {
                device_code: Some(390),
                ..matched_snapshot().identity
            },
            IdentitySnapshot {
                firmware_version: Some("4.46.0".into()),
                ..matched_snapshot().identity
            },
            IdentitySnapshot {
                kernel_release: Some("5.10.0".into()),
                ..matched_snapshot().identity
            },
            IdentitySnapshot {
                serial_prefix: Some("N249".into()),
                ..matched_snapshot().identity
            },
        ] {
            let snapshot = DeviceSnapshot {
                identity,
                ..matched_snapshot()
            };
            assert!(matches!(
                DisplaySession::open_verified(
                    &CLARA_BW_391,
                    snapshot,
                    Path::new("/dev/null"),
                    WritePolicy::ReadyOnly,
                ),
                Err(DisplayError::WriteRejected(_))
            ));
        }
    }

    #[test]
    fn colour_is_offered_only_by_a_colour_panel_and_downgraded_elsewhere() {
        use crate::refresh::RefreshIntent;
        use kobo_profile::CLARA_COLOUR_393;

        let grey = DisplaySession::open_verified(
            &CLARA_BW_391,
            matched_snapshot(),
            Path::new("/dev/null"),
            WritePolicy::ReadyOnly,
        )
        .expect("matched device opens");
        assert!(grey.colour().is_none());

        let colour = DisplaySession::open_verified(
            &CLARA_COLOUR_393,
            snapshot_for(
                &CLARA_COLOUR_393,
                IdentitySnapshot {
                    serial_prefix: Some(CLARA_COLOUR_393.serial_prefix.into()),
                    firmware_version: Some(CLARA_COLOUR_393.firmware_versions[0].into()),
                    kernel_release: Some(CLARA_COLOUR_393.kernel_release.into()),
                    device_code: Some(393),
                },
            ),
            Path::new("/dev/null"),
            WritePolicy::ReadyOnly,
        )
        .expect("matched device opens");
        assert!(colour.colour().is_some());

        let plan = RefreshPlan::new(
            SMOKE_FIXED_REGION,
            RefreshIntent::ColourContent,
            false,
            CLARA_BW_391.width,
            CLARA_BW_391.height,
        )
        .expect("on screen");
        assert_eq!(
            grey.for_this_panel(plan).intent,
            RefreshIntent::QualityContent
        );
        assert_eq!(grey.for_this_panel(plan).hwtcon_update_data(1).flags, 0);
        assert_eq!(
            colour.for_this_panel(plan).intent,
            RefreshIntent::ColourContent
        );
        // Greyscale intents pass through both untouched.
        let text = RefreshPlan {
            intent: RefreshIntent::TextContent,
            ..plan
        };
        assert_eq!(grey.for_this_panel(text), text);
        assert_eq!(colour.for_this_panel(text), text);
    }

    #[test]
    fn ordinary_writes_refuse_a_candidate_but_attended_smoke_may_open_it() {
        const CANDIDATE: kobo_profile::DeviceProfile = kobo_profile::DeviceProfile {
            write_ready: false,
            ..ELIPSA_2E_389
        };
        let identity = IdentitySnapshot {
            serial_prefix: Some("N605".into()),
            firmware_version: Some("4.38.23697".into()),
            kernel_release: Some("4.9.77".into()),
            device_code: Some(389),
        };
        let snapshot = snapshot_for(&CANDIDATE, identity);
        let Err(error) = DisplaySession::open_verified(
            &CANDIDATE,
            snapshot.clone(),
            Path::new("/dev/null"),
            WritePolicy::ReadyOnly,
        ) else {
            panic!("ordinary display writes require completed evidence");
        };
        assert!(
            matches!(error, DisplayError::WriteRejected(ref blockers) if blockers.iter().any(|blocker| blocker == WRITE_EVIDENCE_PENDING))
        );

        DisplaySession::open_verified(
            &CANDIDATE,
            snapshot,
            Path::new("/dev/null"),
            WritePolicy::AttendedCandidateValidation,
        )
        .expect("the bounded attended smoke path may gather the missing evidence");
    }

    #[test]
    fn attended_smoke_never_bypasses_exact_identity() {
        let snapshot = snapshot_for(&ELIPSA_2E_389, IdentitySnapshot::default());
        assert!(matches!(
            DisplaySession::open_verified(
                &ELIPSA_2E_389,
                snapshot,
                Path::new("/dev/null"),
                WritePolicy::AttendedCandidateValidation,
            ),
            Err(DisplayError::WriteRejected(_))
        ));
    }

    #[test]
    fn hal_owned_smoke_regions_are_bounded_on_every_registered_panel() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let geometry = SurfaceGeometry {
                width: profile.width,
                height: profile.height,
                stride: profile.stride,
                bits_per_pixel: profile.bits_per_pixel,
                memory_length: u64::from(profile.memory_length),
            };
            let fixed = RegionPlacement::new(geometry, SMOKE_FIXED_REGION)
                .expect("fixed smoke region fits the supported panel");
            assert_eq!(fixed.total_bytes(), 32 * 32 * 4);
            let patch = RegionPlacement::new(geometry, SMOKE_PATCH_REGION)
                .expect("patch smoke region fits the supported panel");
            assert_eq!(patch.total_bytes(), 256 * 256 * 4);

            let whole = Rect {
                x: 0,
                y: 0,
                width: profile.width,
                height: profile.height,
            };
            RegionPlacement::new(geometry, whole).expect("whole panel is valid");
        }
    }

    #[test]
    fn every_smoke_stage_is_in_the_walked_set() {
        // `position` matches exhaustively, so a new stage does not compile
        // until it declares where it sits; this proves the seat is really
        // its own. Without it, `ALL` could omit a stage and every invariant
        // below would quietly stop covering it.
        assert_eq!(AttendedSmokeStage::ALL.len(), 5);
        for (index, stage) in AttendedSmokeStage::ALL.iter().enumerate() {
            assert_eq!(stage.position(), index, "{stage:?} is not where it claims");
        }
    }

    #[test]
    fn hal_owned_smoke_stages_use_only_partial_reversible_updates() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let backend = crate::refresh::Backend::from_framebuffer_id(profile.framebuffer_id)
                .expect("every supported profile names a backend the HAL drives");
            // The waveforms a smoke stage may ask for, per controller. Both
            // are grayscale and both are reversible; what is excluded is the
            // panel-wide INIT and the two-tone A2, neither of which belongs in
            // a stage the owner is watching.
            let allowed = match backend {
                crate::refresh::Backend::Hwtcon => [
                    hwtcon::WAVEFORM_GC16,
                    hwtcon::WAVEFORM_GL16,
                    hwtcon::WAVEFORM_DU,
                ],
                crate::refresh::Backend::Mxcfb => [
                    mxcfb::WAVEFORM_GC16,
                    mxcfb::WAVEFORM_GL16,
                    mxcfb::WAVEFORM_DU,
                ],
            };
            for stage in AttendedSmokeStage::ALL {
                for intent in stage.intents() {
                    let plan = RefreshPlan::new(
                        SMOKE_FIXED_REGION,
                        *intent,
                        SMOKE_UPDATE_IS_FULL,
                        profile.width,
                        profile.height,
                    )
                    .expect("fixed plan");
                    let (waveform, update_mode, partial) = match backend {
                        crate::refresh::Backend::Hwtcon => {
                            let update = plan.hwtcon_update_data(0x4000_0001);
                            (
                                update.waveform_mode,
                                update.update_mode,
                                hwtcon::UPDATE_MODE_PARTIAL,
                            )
                        }
                        crate::refresh::Backend::Mxcfb => {
                            let update = plan.mxcfb_update_data(0x4000_0001);
                            (
                                update.waveform_mode,
                                update.update_mode,
                                mxcfb::UPDATE_MODE_PARTIAL,
                            )
                        }
                    };
                    assert!(
                        allowed.contains(&waveform),
                        "{} stage {stage:?} asked {} for waveform {waveform}",
                        profile.id,
                        profile.framebuffer_id,
                    );
                    assert_eq!(update_mode, partial, "{} stage {stage:?}", profile.id);
                }
            }
        }
        assert!(SMOKE_VISIBLE_HOLD.as_secs() < 5);
    }

    #[test]
    fn refuses_hardware_that_does_not_match_the_profile() {
        let mut snapshot = matched_snapshot();
        snapshot.framebuffer.as_mut().expect("framebuffer").stride = 4096;
        assert!(matches!(
            DisplaySession::open_verified(
                &CLARA_BW_391,
                snapshot,
                Path::new("/dev/null"),
                WritePolicy::ReadyOnly,
            ),
            Err(DisplayError::ProfileRejected(_))
        ));
    }

    #[test]
    fn markers_are_high_entropy_and_never_collide_with_low_reader_markers() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..64 {
            let marker = unique_marker().expect("random marker");
            assert!(marker >= 0x4000_0000);
            assert_ne!(marker, 0);
            seen.insert(marker);
        }
        assert!(seen.len() > 32, "markers should not repeat");
    }
}
