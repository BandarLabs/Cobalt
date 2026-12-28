//! Waiting for the panel beside the thread that draws on it.
//!
//! The kernel offers no way to ask whether an update has finished, only a
//! call that does not return until it has. Made on the thread that also reads
//! touches, that call is a few hundred milliseconds in which a finger is not
//! seen, once for every key somebody types. So the call is made on a thread of
//! its own, and the drawing thread is told when it returns.
//!
//! Handing an update over returns at once unless a wait is under way, and is
//! then held until that wait is over. So it is made beside the drawing thread
//! too, by one thread that keeps the order.
//!
//! Two things about the kernels decide how waits are made:
//!
//! 1. An i.MX driver frees its record of an update when the wait for it
//!    returns. Two waits for one update free it twice, inside the kernel. An
//!    update is therefore waited for by one thread at a time, and anybody else
//!    who needs it finished waits for that thread instead.
//! 2. The framebuffer's lock is held for as long as a wait lasts, and
//!    submitting an update needs the same lock. On i.MX nothing is therefore
//!    called free while a wait is under way. On `MediaTek`, where updates
//!    elsewhere on the panel run side by side, the wait is put off instead:
//!    its thread sleeps until shortly before the update should be over, and
//!    updates sent meanwhile go straight through. Measured on a Clara BW,
//!    where a submission took 2 ms beside an update nobody was waiting for
//!    and up to 190 ms beside one somebody was.

use super::{
    DisplayError, PanelRefresh, PanelWork, RefreshFenceTiming, RefreshPhase, RefreshRequest,
    RefreshSubmissionTiming, PANEL_WORK_LIMIT,
};
use crate::refresh::Rect;
use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How long before an update should be over the kernel's wait for it begins.
///
/// The most a submission can be held for, and more than updates of one kind
/// differ by: on a Clara BW they took 281 to 297 ms.
const WAIT_AHEAD: Duration = Duration::from_millis(40);

/// A wait that returned sooner than this found its update already over.
const AT_ONCE: Duration = Duration::from_millis(5);

/// How soon after an update was sent a wait has to begin to say, by itself,
/// how long that kind takes.
///
/// Waits stop for each other in the kernel. One begun long after its update
/// was over can be held behind another and then looks like an update that
/// took seconds.
const FROM_THE_START: Duration = Duration::from_millis(200);

/// Called when an update that was in the way has finished or failed.
///
/// On the thread that waited, so it should only pass the word on.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Who is waiting for an unfinished update.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Watch {
    Nobody,
    /// It is written, and is on its way to the kernel beside the caller. It
    /// cannot be waited for yet, since the kernel does not know it.
    Sending,
    /// A thread beside the caller is waiting for it, in the kernel or until
    /// it is time to.
    Running,
    /// Such a wait failed, with the kernel's number for why. Kept until the
    /// drawing thread has been told, which is where a failed wait has always
    /// been reported.
    Failed(Option<i32>),
}

/// The updates still on their way to the panel, and word of each as it ends.
#[derive(Default)]
pub(super) struct PanelQueue {
    work: Mutex<PanelWork>,
    ended: Condvar,
}

impl fmt::Debug for PanelQueue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("PanelQueue").finish_non_exhaustive()
    }
}

fn poisoned<T>(_: PoisonError<T>) -> DisplayError {
    DisplayError::Io(io::Error::other("display work lock was poisoned"))
}

/// The shortest time each kind of update has been seen to take, by waveform
/// and whether it was a full one.
///
/// Learnt here rather than written down, because it differs between panels
/// and with the temperature.
#[derive(Debug, Default)]
pub(super) struct Pace(BTreeMap<(u32, bool), Duration>);

impl Pace {
    fn kind(refresh: &PanelRefresh) -> (u32, bool) {
        let applied = refresh.request.applied;
        (applied.waveform(refresh.request.backend), applied.full)
    }

    /// How long after it was sent `refresh` can be left before waiting for
    /// it. No time at all until one of its kind has been timed.
    fn rest(&self, refresh: &PanelRefresh) -> Duration {
        self.0
            .get(&Self::kind(refresh))
            .map_or(Duration::ZERO, |took| took.saturating_sub(WAIT_AHEAD))
    }

    /// Learns from a wait that lasted `waited` and ended `took` after the
    /// update was sent.
    ///
    /// One that returned at once says only that the update was over by then.
    /// Sooner than was known, and what is known is too long now: it is
    /// dropped, and the next one is timed from the start. Later says nothing,
    /// and is common: a key released seconds ago is waited for as well, when
    /// something is next drawn over it.
    fn learn(&mut self, refresh: &PanelRefresh, waited: Duration, took: Duration) {
        let kind = Self::kind(refresh);
        match self.0.get(&kind) {
            Some(&known) if took < known => {
                if waited < AT_ONCE {
                    self.0.remove(&kind);
                } else {
                    self.0.insert(kind, took);
                }
            }
            Some(_) => {}
            None => {
                if waited >= AT_ONCE && took.saturating_sub(waited) <= FROM_THE_START {
                    self.0.insert(kind, took);
                }
            }
        }
    }
}

impl PanelQueue {
    pub(super) fn lock(&self) -> Result<MutexGuard<'_, PanelWork>, DisplayError> {
        self.work.lock().map_err(poisoned)
    }

    /// Finishes every selected update before returning, each by whoever is
    /// already waiting for it, or here when nobody is.
    pub(super) fn finish_matching<'a>(
        &self,
        mut work: MutexGuard<'a, PanelWork>,
        selected: impl Fn(&PanelRefresh) -> bool,
        wait: impl FnMut(u32) -> Result<RefreshPhase, DisplayError>,
    ) -> Result<(MutexGuard<'a, PanelWork>, RefreshFenceTiming), DisplayError> {
        let started = Instant::now();
        let watched = |refresh: &PanelRefresh| {
            matches!(refresh.watch, Watch::Running | Watch::Sending) && selected(refresh)
        };
        let beside = work.matching(watched);
        while work.unfinished.iter().any(watched) {
            work = self.ended.wait(work).map_err(poisoned)?;
        }
        let waited = if beside.is_empty() {
            RefreshFenceTiming::default()
        } else {
            RefreshFenceTiming {
                completed: beside
                    .iter()
                    .filter(|was| work.unfinished.iter().all(|now| now.marker != was.marker))
                    .count(),
                wait: started.elapsed(),
                oldest: beside
                    .iter()
                    .map(|refresh| started.saturating_duration_since(refresh.sent_at))
                    .max()
                    .unwrap_or_default(),
            }
        };
        let here = work.finish_matching(selected, wait)?;
        Ok((
            work,
            RefreshFenceTiming {
                completed: waited.completed + here.completed,
                wait: waited.wait + here.wait,
                oldest: waited.oldest.max(here.oldest),
            },
        ))
    }

    /// Waits until the kernel has every update that was sent beside the
    /// caller, so one sent by the caller itself comes after them.
    pub(super) fn all_sent<'a>(
        &self,
        mut work: MutexGuard<'a, PanelWork>,
    ) -> Result<MutexGuard<'a, PanelWork>, DisplayError> {
        while work.sending() {
            work = self.ended.wait(work).map_err(poisoned)?;
        }
        work.report_refusal()?;
        Ok(work)
    }

    /// Hands one update to the kernel and keeps what came of it.
    fn send(&self, sending: Sending) {
        let mut request = sending.refresh.request;
        let started = Instant::now();
        let result = (sending.send)(&request);
        let submit = started.elapsed();
        let timing = {
            let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
            work.observe_send(&mut request, &result, submit);
            match result {
                Ok(translated_waveform) => {
                    for refresh in &mut work.unfinished {
                        if refresh.marker == request.marker {
                            refresh.request = request;
                            refresh.sent_at = Instant::now();
                            refresh.watch = Watch::Nobody;
                        }
                    }
                    Some(RefreshSubmissionTiming {
                        request,
                        submitted_waveform: request.applied.waveform(request.backend),
                        translated_waveform,
                        submit,
                        prior: RefreshFenceTiming::default(),
                        unfinished: work.unfinished.len(),
                    })
                }
                Err(error) => {
                    // Never on its way, so there is nothing to wait for.
                    work.remove(request.marker);
                    work.refused = Some(error);
                    None
                }
            }
        };
        self.ended.notify_all();
        if let Some(timing) = timing {
            (sending.sent)(&timing);
        }
        (sending.wake)();
    }

    /// See [`super::DisplaySession::free_for`].
    ///
    /// `alone` is a kernel that takes no submission during a wait. `waiter`
    /// makes what one thread needs in order to wait, and answers `None` when
    /// it cannot.
    pub(super) fn free_for<W>(
        self: &Arc<Self>,
        region: Rect,
        full: bool,
        alone: bool,
        wake: &Wake,
        mut waiter: impl FnMut() -> Option<W>,
    ) -> Result<bool, DisplayError>
    where
        W: FnOnce(u32) -> Result<RefreshPhase, DisplayError> + Send + 'static,
    {
        let mut work = self.lock()?;
        work.report_refusal()?;
        let crowded = work.unfinished.len() >= PANEL_WORK_LIMIT;
        let oldest = work.unfinished.front().map(|refresh| refresh.marker);
        let mut in_the_way = work.matching(|refresh| {
            full || refresh.region.intersects(region) || (crowded && Some(refresh.marker) == oldest)
        });
        for refresh in &in_the_way {
            if let Watch::Failed(errno) = refresh.watch {
                work.watch(refresh.marker, Watch::Nobody);
                return Err(DisplayError::Io(errno.map_or_else(
                    || io::Error::other("waiting for a panel update failed"),
                    io::Error::from_raw_os_error,
                )));
            }
        }
        if alone {
            if work
                .unfinished
                .iter()
                .any(|refresh| refresh.watch == Watch::Running)
            {
                return Ok(false);
            }
            // One at a time, so the lock is let go between them and what is
            // free by then can be submitted.
            in_the_way.truncate(1);
        }
        // No wait is begun ahead of an update still being sent: the kernel
        // might hold that one up behind the wait. Its sender wakes the caller.
        if work.sending() && !in_the_way.is_empty() {
            return Ok(false);
        }
        for refresh in &in_the_way {
            if refresh.watch == Watch::Running {
                continue;
            }
            // With nothing let through during a wait there is nothing to put
            // it off for.
            let rest = if alone {
                Duration::ZERO
            } else {
                work.pace.rest(refresh)
            };
            let started =
                waiter().is_some_and(|wait| self.wait_beside(*refresh, rest, wait, wake).is_ok());
            if !started {
                // With no thread to be had the wait happens where it always
                // did, inside the write. Slow, but the frame is shown.
                return Ok(true);
            }
            work.watch(refresh.marker, Watch::Running);
        }
        Ok(in_the_way.is_empty())
    }

    /// Waits for `refresh` on a thread of its own, from `rest` after it was
    /// sent.
    ///
    /// Called with the work locked, so the thread cannot report an update
    /// ended before it has been marked as waited for.
    fn wait_beside(
        self: &Arc<Self>,
        refresh: PanelRefresh,
        rest: Duration,
        wait: impl FnOnce(u32) -> Result<RefreshPhase, DisplayError> + Send + 'static,
        wake: &Wake,
    ) -> io::Result<()> {
        let queue = Arc::clone(self);
        let wake = Arc::clone(wake);
        std::thread::Builder::new()
            .name("panel-beside".to_owned())
            // As small as the bounded wait's, and for the same reason.
            .stack_size(64 * 1024)
            .spawn(move || {
                std::thread::sleep(rest.saturating_sub(refresh.sent_at.elapsed()));
                let started = Instant::now();
                let result = wait(refresh.marker);
                let elapsed = started.elapsed();
                let took = refresh.sent_at.elapsed();
                {
                    // Even past a panic elsewhere: an update left marked as
                    // waited for would be waited for by everybody else for
                    // ever, the hand-back of the panel included.
                    let mut work = queue.work.lock().unwrap_or_else(PoisonError::into_inner);
                    work.observe_wait(&refresh, &result, elapsed);
                    match result {
                        Ok(_) => {
                            work.pace.learn(&refresh, elapsed, took);
                            work.remove(refresh.marker);
                        }
                        Err(DisplayError::Io(error)) => {
                            work.watch(refresh.marker, Watch::Failed(error.raw_os_error()));
                        }
                        Err(_) => work.watch(refresh.marker, Watch::Failed(None)),
                    }
                }
                queue.ended.notify_all();
                wake();
            })
            .map(|_| ())
    }
}

/// The submission itself, answering with the waveform the kernel chose.
type Submission = Box<dyn FnOnce(&RefreshRequest) -> io::Result<u32> + Send>;

/// One update on its way to the kernel.
pub(super) struct Sending {
    pub(super) refresh: PanelRefresh,
    pub(super) send: Submission,
    pub(super) sent: Box<dyn FnOnce(&RefreshSubmissionTiming) + Send>,
    pub(super) wake: Wake,
}

/// The one thread that sends updates, started for the first of them.
///
/// One, so they reach the panel in the order they were drawn. It ends with
/// the session, whose end of the line this is.
#[derive(Default)]
pub(super) struct Outbox(OnceLock<Option<Sender<Sending>>>);

impl Outbox {
    /// Queues `sending` behind the others, and marks its region unfinished.
    ///
    /// Gives it back when there is no thread to send it.
    pub(super) fn post(
        &self,
        queue: &Arc<PanelQueue>,
        sending: Sending,
    ) -> Result<Option<Sending>, DisplayError> {
        let line = self.0.get_or_init(|| {
            let queue = Arc::clone(queue);
            let (line, updates) = channel::<Sending>();
            std::thread::Builder::new()
                .name("panel-send".to_owned())
                .stack_size(64 * 1024)
                .spawn(move || {
                    for sending in updates {
                        queue.send(sending);
                    }
                })
                .ok()
                .map(|_| line)
        });
        let Some(line) = line else {
            return Ok(Some(sending));
        };
        // Queued under the lock, so it cannot be reported sent before it is
        // known to be on its way.
        let mut work = queue.lock()?;
        let refresh = sending.refresh;
        if let Err(unsent) = line.send(sending) {
            return Ok(Some(unsent.0));
        }
        work.unfinished.push_back(refresh);
        Ok(None)
    }
}

impl PanelWork {
    fn watch(&mut self, marker: u32, watch: Watch) {
        for refresh in &mut self.unfinished {
            if refresh.marker == marker {
                refresh.watch = watch;
            }
        }
    }

    fn sending(&self) -> bool {
        self.unfinished
            .iter()
            .any(|refresh| refresh.watch == Watch::Sending)
    }

    /// Passes on, once, that an update sent beside the caller was refused.
    fn report_refusal(&mut self) -> Result<(), DisplayError> {
        self.refused
            .take()
            .map_or(Ok(()), |error| Err(DisplayError::Io(error)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::pending;
    use super::{
        DisplayError, Outbox, Pace, PanelQueue, RefreshPhase, Sending, Wake, Watch,
        PANEL_WORK_LIMIT,
    };
    use crate::refresh::Rect;
    use std::io;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const PATIENCE: Duration = Duration::from_secs(5);

    /// A panel whose updates end when the test says so. Each marker waited
    /// for is reported, and its wait returns what the test then sends.
    struct Panel {
        queue: Arc<PanelQueue>,
        waits: Receiver<(u32, Sender<Result<RefreshPhase, DisplayError>>)>,
        asked: Sender<(u32, Sender<Result<RefreshPhase, DisplayError>>)>,
        woken: Receiver<()>,
        wake: Wake,
    }

    impl Panel {
        fn showing(regions: &[Rect]) -> Self {
            let (asked, waits) = channel();
            let (sender, woken) = channel();
            let sender = Mutex::new(sender);
            let queue = Arc::<PanelQueue>::default();
            for (marker, region) in (1..).zip(regions) {
                queue
                    .lock()
                    .unwrap()
                    .unfinished
                    .push_back(pending(marker, *region));
            }
            Self {
                queue,
                waits,
                asked,
                woken,
                wake: Arc::new(move || sender.lock().unwrap().send(()).unwrap()),
            }
        }

        fn free_for(&self, region: Rect, full: bool, alone: bool) -> Result<bool, DisplayError> {
            self.queue.free_for(region, full, alone, &self.wake, || {
                let asked = self.asked.clone();
                Some(move |marker| {
                    let (answer, answered) = channel();
                    asked.send((marker, answer)).unwrap();
                    answered.recv().unwrap()
                })
            })
        }

        fn wait_begun(&self) -> (u32, Sender<Result<RefreshPhase, DisplayError>>) {
            self.waits.recv_timeout(PATIENCE).expect("a wait began")
        }

        fn left(&self) -> Vec<u32> {
            let work = self.queue.lock().unwrap();
            work.unfinished.iter().map(|item| item.marker).collect()
        }
    }

    const fn at(x: u32) -> Rect {
        Rect {
            x,
            y: 0,
            width: 20,
            height: 20,
        }
    }

    #[test]
    fn a_write_elsewhere_is_free_while_an_update_is_waited_for() {
        let panel = Panel::showing(&[at(0)]);
        assert!(!panel.free_for(at(10), false, false).unwrap());
        let (marker, answer) = panel.wait_begun();
        assert_eq!(marker, 1);
        assert!(panel.free_for(at(100), false, false).unwrap());
        answer.send(Ok(RefreshPhase::Completed)).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert!(panel.free_for(at(10), false, false).unwrap());
        assert!(panel.left().is_empty());
    }

    /// A second wait for a marker frees the driver's record of it twice.
    #[test]
    fn an_update_is_never_waited_for_twice_at_once() {
        let panel = Panel::showing(&[at(0)]);
        for _ in 0..3 {
            assert!(!panel.free_for(at(0), false, false).unwrap());
        }
        let (_, answer) = panel.wait_begun();
        assert!(panel.waits.try_recv().is_err());
        let queue = Arc::clone(&panel.queue);
        let (done, finished) = channel();
        let waiting = std::thread::spawn(move || {
            let work = queue.lock().unwrap();
            let (work, timing) = queue
                .finish_matching(
                    work,
                    |_| true,
                    |marker| panic!("waited for {marker} a second time"),
                )
                .unwrap();
            assert!(work.unfinished.is_empty());
            done.send(timing.completed).unwrap();
        });
        assert!(finished.recv_timeout(Duration::from_millis(50)).is_err());
        answer.send(Ok(RefreshPhase::Completed)).unwrap();
        assert_eq!(finished.recv_timeout(PATIENCE).unwrap(), 1);
        waiting.join().unwrap();
    }

    #[test]
    fn a_kernel_that_locks_the_panel_for_a_wait_is_sent_nothing_during_one() {
        let panel = Panel::showing(&[at(0), at(100)]);
        // Nothing is being waited for yet, so what is clear of both may go.
        assert!(panel.free_for(at(200), false, true).unwrap());
        assert!(!panel.free_for(at(0), true, true).unwrap());
        let (marker, answer) = panel.wait_begun();
        assert_eq!(marker, 1);
        assert!(panel.waits.try_recv().is_err(), "one wait at a time");
        assert!(!panel.free_for(at(200), false, true).unwrap());
        answer.send(Ok(RefreshPhase::Completed)).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert!(panel.free_for(at(200), false, true).unwrap());
        assert_eq!(panel.left(), vec![2]);
    }

    #[test]
    fn a_cleaning_update_waits_for_everything_and_a_crowded_panel_for_its_oldest() {
        let panel = Panel::showing(&[at(0), at(100)]);
        assert!(!panel.free_for(at(200), true, false).unwrap());
        let mut waited: Vec<u32> = (0..2)
            .map(|_| {
                let (marker, answer) = panel.wait_begun();
                answer.send(Ok(RefreshPhase::Completed)).unwrap();
                panel.woken.recv_timeout(PATIENCE).unwrap();
                marker
            })
            .collect();
        waited.sort_unstable();
        assert_eq!(waited, vec![1, 2]);
        assert!(panel.free_for(at(200), true, false).unwrap());

        let spots: Vec<Rect> = (0..PANEL_WORK_LIMIT)
            .map(|spot| at(u32::try_from(spot * 30).unwrap()))
            .collect();
        let panel = Panel::showing(&spots);
        assert!(!panel.free_for(at(900), false, false).unwrap());
        let (marker, answer) = panel.wait_begun();
        assert_eq!(marker, 1);
        answer.send(Ok(RefreshPhase::Completed)).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert!(panel.free_for(at(900), false, false).unwrap());
    }

    #[test]
    fn a_failed_wait_is_reported_once_and_the_update_kept() {
        let panel = Panel::showing(&[at(0)]);
        assert!(!panel.free_for(at(0), false, false).unwrap());
        let (_, answer) = panel.wait_begun();
        answer
            .send(Err(DisplayError::Io(io::Error::from_raw_os_error(5))))
            .unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert_eq!(panel.left(), vec![1]);
        let Err(DisplayError::Io(error)) = panel.free_for(at(0), false, false) else {
            panic!("the failure was not reported");
        };
        assert_eq!(error.raw_os_error(), Some(5));
        assert!(!panel.free_for(at(0), false, false).unwrap());
        let (marker, answer) = panel.wait_begun();
        assert_eq!(marker, 1);
        answer.send(Ok(RefreshPhase::Completed)).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert!(panel.free_for(at(0), false, false).unwrap());
    }

    #[test]
    fn without_a_thread_the_wait_is_left_to_the_write() {
        let panel = Panel::showing(&[at(0)]);
        let free = panel
            .queue
            .free_for(at(0), false, false, &panel.wake, || {
                None::<fn(u32) -> Result<RefreshPhase, DisplayError>>
            })
            .unwrap();
        assert!(free);
        let work = panel.queue.lock().unwrap();
        let (_work, timing) = panel
            .queue
            .finish_matching(work, |_| true, |_| Ok(RefreshPhase::Completed))
            .unwrap();
        assert_eq!(timing.completed, 1);
    }

    /// Posts an update of `region` whose submission returns what the test
    /// sends it.
    fn post(
        panel: &Panel,
        outbox: &Outbox,
        marker: u32,
        region: Rect,
        order: &Arc<Mutex<Vec<u32>>>,
    ) -> Sender<io::Result<u32>> {
        let (answer, answered) = channel();
        let order = Arc::clone(order);
        let left = outbox
            .post(
                &panel.queue,
                Sending {
                    refresh: super::PanelRefresh {
                        watch: Watch::Sending,
                        ..pending(marker, region)
                    },
                    send: Box::new(move |request| {
                        order.lock().unwrap().push(request.marker);
                        answered.recv().unwrap()
                    }),
                    sent: Box::new(|_| {}),
                    wake: Arc::clone(&panel.wake),
                },
            )
            .unwrap();
        assert!(left.is_none());
        answer
    }

    #[test]
    fn a_submission_the_driver_holds_stops_nobody_and_keeps_its_place() {
        let panel = Panel::showing(&[]);
        let outbox = Outbox::default();
        let order = Arc::default();
        let first = post(&panel, &outbox, 1, at(0), &order);
        // The first is inside the driver, and all this still returns.
        assert!(panel.free_for(at(100), false, false).unwrap());
        let second = post(&panel, &outbox, 2, at(100), &order);
        assert!(!panel.free_for(at(0), false, false).unwrap());
        assert!(
            panel.waits.try_recv().is_err(),
            "nothing to wait for before the kernel knows of it"
        );
        first.send(Ok(3)).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        second.send(Ok(3)).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert_eq!(*order.lock().unwrap(), vec![1, 2]);

        // Sent is not shown: the region is still not to be written over.
        assert!(!panel.free_for(at(0), false, false).unwrap());
        let (marker, answer) = panel.wait_begun();
        assert_eq!(marker, 1);
        answer.send(Ok(RefreshPhase::Completed)).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert!(panel.free_for(at(0), false, false).unwrap());
        assert_eq!(panel.left(), vec![2]);
    }

    #[test]
    fn a_wait_leaves_the_kernel_alone_until_the_update_is_nearly_over() {
        let known = Duration::from_millis(240);
        let begun_after = |alone| {
            let panel = Panel::showing(&[]);
            let sent = Instant::now();
            {
                let mut work = panel.queue.lock().unwrap();
                work.unfinished.push_back(pending(1, at(0)));
                work.pace.learn(&pending(9, at(0)), known, known);
            }
            assert!(!panel.free_for(at(0), false, alone).unwrap());
            // Known to be waited for all the while, so nobody else begins.
            assert_eq!(
                panel.queue.lock().unwrap().unfinished[0].watch,
                Watch::Running
            );
            let (_, answer) = panel.wait_begun();
            let begun = sent.elapsed();
            answer.send(Ok(RefreshPhase::Completed)).unwrap();
            panel.woken.recv_timeout(PATIENCE).unwrap();
            assert!(panel.free_for(at(0), false, alone).unwrap());
            begun
        };
        assert!(begun_after(false) >= Duration::from_millis(200));
        // Nothing is let through during a wait there, so it begins directly.
        let at_once = (0..5).map(|_| begun_after(true)).min().unwrap();
        assert!(at_once < Duration::from_millis(200));
    }

    #[test]
    fn a_kind_of_update_is_timed_by_the_waits_that_saw_it_end() {
        let ms = Duration::from_millis;
        let text = pending(1, at(0));
        let mut full = text;
        full.request.applied.full = true;
        let mut pace = Pace::default();
        assert_eq!(pace.rest(&text), ms(0));
        // Asked about long after it ended: says nothing of how long it took.
        pace.learn(&text, ms(0), ms(3000));
        assert_eq!(pace.rest(&text), ms(0));
        // Nor does one that was held then, behind the wait for another.
        pace.learn(&text, ms(281), ms(2190));
        assert_eq!(pace.rest(&text), ms(0));

        pace.learn(&text, ms(150), ms(290));
        pace.learn(&text, ms(30), ms(281));
        pace.learn(&text, ms(30), ms(297));
        assert_eq!(pace.rest(&text), ms(241));
        assert_eq!(pace.rest(&full), ms(0), "a full one is another kind");

        // The same two once the time is known: it stays known.
        pace.learn(&text, ms(0), ms(3000));
        pace.learn(&text, ms(281), ms(2190));
        assert_eq!(pace.rest(&text), ms(241));

        // Over before the wait began, so what was known is too long now.
        pace.learn(&text, ms(0), ms(242));
        assert_eq!(pace.rest(&text), ms(0));
    }

    #[test]
    fn handing_the_panel_back_waits_for_what_is_still_being_sent() {
        let panel = Panel::showing(&[]);
        let outbox = Outbox::default();
        let answer = post(&panel, &outbox, 1, at(0), &Arc::default());
        let queue = Arc::clone(&panel.queue);
        let (done, finished) = channel();
        let waiting = std::thread::spawn(move || {
            let work = queue.lock().unwrap();
            let (work, _) = queue
                .finish_matching(work, |_| true, |_| Ok(RefreshPhase::Completed))
                .unwrap();
            assert!(work.unfinished.is_empty());
            done.send(()).unwrap();
        });
        assert!(finished.recv_timeout(Duration::from_millis(50)).is_err());
        answer.send(Ok(3)).unwrap();
        finished.recv_timeout(PATIENCE).unwrap();
        waiting.join().unwrap();
    }

    #[test]
    fn a_refused_submission_is_reported_once_and_leaves_nothing_to_wait_for() {
        let panel = Panel::showing(&[]);
        let outbox = Outbox::default();
        let answer = post(&panel, &outbox, 1, at(0), &Arc::default());
        answer.send(Err(io::Error::from_raw_os_error(22))).unwrap();
        panel.woken.recv_timeout(PATIENCE).unwrap();
        assert!(panel.left().is_empty());
        let Err(DisplayError::Io(error)) = panel.free_for(at(100), false, false) else {
            panic!("the refusal was not reported");
        };
        assert_eq!(error.raw_os_error(), Some(22));
        assert!(panel.free_for(at(0), false, false).unwrap());
    }
}
