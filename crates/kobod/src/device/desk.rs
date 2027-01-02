//! One schedule spans the cable rest loop and every suspend in this sleep.
//! No foreground event, light or radio transition for a local alarm.
use super::{
    chosen_sleeping_scene, show_sleeping, trace, DisplaySession, Rect, Watchdog, COBALT_ROOT,
};
use kobo_ui::{DeskData, SleepMoment, SleepScene};
use kobod::desk::{self, feeds::Request, timer};
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn powered() -> bool {
    let source = kobo_hal::power_source::read();
    (source.external == Some(true) || source.usb == Some(true))
        && !fs::read_to_string(Path::new(COBALT_ROOT).join("state/settings/desk-mode"))
            .is_ok_and(|s| s.trim() == "battery")
}
fn low() -> bool {
    kobo_hal::battery::read().is_some_and(|b| !b.charging && b.percent <= kobod::battery::LOW)
}
pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|t| i64::try_from(t.as_secs()).ok())
        .unwrap_or_default()
}
fn scene(choice: SleepScene, at: SleepMoment) -> SleepScene {
    desk::resolve(Path::new(COBALT_ROOT), choice, at, powered())
}
fn request(choice: SleepScene, at: SleepMoment) -> Option<Request> {
    if choice == SleepScene::Random {
        return None;
    }
    let root = Path::new(COBALT_ROOT);
    let current = scene(choice, at);
    if current == SleepScene::Newspaper {
        let file = root.join("state/settings").join(kobo_ui::NewsEdition::KEY);
        let edition = fs::read_to_string(file).ok()?;
        return Request::newspaper(at, powered(), &edition);
    }
    Request::new(
        current,
        at,
        powered(),
        if current == SleepScene::Weather {
            desk::place(root)
        } else {
            None
        },
    )
}
pub(super) fn snapshot(choice: SleepScene, at: SleepMoment) -> (SleepScene, DeskData) {
    let current = scene(choice, at);
    let root = Path::new(COBALT_ROOT);
    let mut data = request(choice, at)
        .and_then(|r| r.cached())
        .unwrap_or_else(|| desk::local(root, current, at, powered()));
    if current == SleepScene::Agenda {
        if let Some(cached) = request(SleepScene::Weather, at).and_then(|r| r.cached()) {
            data.place = desk::place(root);
            data.weather = cached.weather;
        }
    }
    // The paper prints the sun's times beside the news. Only its headlines
    // come from the feed.
    if matches!(current, SleepScene::Weather | SleepScene::Newspaper) {
        data.place = desk::place(root);
    }
    (current, data)
}

#[derive(Default)]
pub(super) struct Clock {
    due: Option<i64>,
    fetch: Option<Fetch>,
    desk: bool,
    // Only back off radio wakes. The local clock and cached scenes still turn.
    retry_after: i64,
    misses: u8,
}

struct Fetch {
    result: mpsc::Receiver<bool>,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
    request: Request,
    staged: bool,
}
impl Drop for Fetch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Fetch {
    fn start(request: Request, started: Instant) -> Option<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, result) = mpsc::sync_channel(1);
        let req = request.clone();
        std::thread::Builder::new()
            .name("desk-sync".into())
            .spawn(move || {
                // Association can precede both the route and resolv.conf.
                while !kobo_hal::network::online()
                    || !fs::read_to_string("/etc/resolv.conf").is_ok_and(|text| has_resolver(&text))
                {
                    if flag.load(Ordering::Acquire) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = tx.send(req.fetch(&flag));
            })
            .ok()?;
        Some(Self {
            request,
            cancel,
            result,
            deadline: started + Duration::from_secs(14),
            staged: false,
        })
    }

    fn paint_ready(&self, now: Instant) -> Option<bool> {
        match self.result.try_recv() {
            Ok(true) => Some(true),
            Err(mpsc::TryRecvError::Empty) if now < self.deadline => None,
            _ => {
                trace("wallpaper feed unavailable; using the local edition");
                // A first sleep already painted the fallback. A scheduled
                // refresh still has the previous interval on the panel.
                Some(self.staged)
            }
        }
    }
}
impl Clock {
    /// Saving the edition and choosing the wallpaper are separate writes.
    /// Only fetch after both are saved, including edits to an active paper.
    pub fn saved(&mut self, key: &str, wifi: Option<&kobo_hal::wifi::Wifi>) {
        if !matches!(key, "sleep-picture-choice" | kobo_ui::NewsEdition::KEY) {
            return;
        }
        let paper = chosen_sleeping_scene()
            .filter(|(scene, _)| *scene == SleepScene::Newspaper)
            .and_then(|(scene, at)| request(scene, at));
        self.prepare(paper, wifi, Instant::now());
    }

    pub fn expire(&mut self, now: Instant) {
        if self.fetch.as_ref().is_some_and(|f| now >= f.deadline) {
            self.fetch = None;
        }
    }

    fn prepare(
        &mut self,
        req: Option<Request>,
        wifi: Option<&kobo_hal::wifi::Wifi>,
        started: Instant,
    ) {
        let pending = self.fetch.take();
        let Some(req) = req.filter(|r| r.cached().is_none()) else {
            return;
        };
        if low() || !wifi.is_some_and(|w| w.associated().unwrap_or(false)) {
            return;
        }
        self.fetch = pending
            .filter(|f| started < f.deadline && f.request.covers(&req))
            .or_else(|| Fetch::start(req, started));
    }
    pub fn scheduled(&self) -> bool {
        self.due.is_some()
    }
    pub fn due(&self) -> bool {
        self.due.is_some_and(|t| now() >= t)
    }
    fn no_network(&mut self, at: i64) {
        self.misses = self.misses.saturating_add(1).min(3);
        // Weather normally polls every three hours on battery. Skip one,
        // then three, then cap retries at once per day until the next wake.
        self.retry_after = at.saturating_add((3 * 3600_i64) << self.misses);
    }
    pub fn network_due(&self) -> bool {
        now() >= self.retry_after
            && !low()
            && chosen_sleeping_scene()
                .and_then(|(choice, at)| request(choice, at))
                .is_some_and(|req| req.cached().is_none())
    }
    pub fn draw(
        &mut self,
        display: &DisplaySession,
        screen: Rect,
        wifi: Option<&kobo_hal::wifi::Wifi>,
    ) {
        let started = Instant::now();
        let replacing = self.due.is_some();
        let chosen = chosen_sleeping_scene();
        self.desk = powered();
        let enabled = self.desk || !low();
        self.due = chosen.filter(|_| enabled).and_then(|(choice, at)| {
            timer::deadline(
                choice,
                at,
                self.desk,
                kobod::time_zone::chosen(Path::new(COBALT_ROOT)).map(|zone| zone.rule),
            )
        });
        let req = chosen
            .filter(|_| enabled)
            .and_then(|(choice, at)| request(choice, at));
        if replacing
            && !self.desk
            && wifi.is_some()
            && req.as_ref().is_some_and(|r| r.cached().is_none())
        {
            if wifi.is_some_and(|w| w.associated().unwrap_or(false)) {
                self.misses = 0;
                self.retry_after = 0;
            } else {
                self.no_network(now());
            }
        }
        self.prepare(req, wifi, started);
        if let Some(fetch) = &mut self.fetch {
            // A first sleep can show a complete local picture immediately.
            // When the full edition arrives, replace it during this sleep.
            // Scheduled updates keep the previous picture until sync ends.
            fetch.staged = replacing;
            if !replacing && initial_result(&fetch.result, started.elapsed()) {
                self.fetch = None;
            }
        }
        if !replacing || self.fetch.is_none() {
            show_sleeping(display, screen);
        }
    }
    pub fn poll(&mut self, display: &DisplaySession, screen: Rect) -> bool {
        let Some(fetch) = &self.fetch else {
            return false;
        };
        let Some(paint) = fetch.paint_ready(Instant::now()) else {
            return true;
        };
        if paint {
            show_sleeping(display, screen);
        }
        self.fetch = None;
        false
    }
    pub fn check_rest(
        &mut self,
        display: &DisplaySession,
        screen: Rect,
        wifi: Option<&kobo_hal::wifi::Wifi>,
    ) {
        if self.due() || (self.due.is_some() && self.desk != powered()) {
            self.draw(display, screen, wifi);
        }
    }
    pub fn alarm(&self) -> Option<timer::Alarm> {
        let due = self.due?;
        let alarm = timer::Alarm::arm(Path::new("/sys/class/rtc/rtc0"), now(), due);
        if alarm.is_none() {
            trace("wallpaper wake unavailable or already reserved");
        }
        alarm
    }
    pub fn wait(
        &mut self,
        display: &DisplaySession,
        screen: Rect,
        watchdog: &Watchdog,
        mut called_back: impl FnMut() -> Option<&'static str>,
    ) -> Result<(), &'static str> {
        while self.poll(display, screen) {
            if let Some(why) = called_back() {
                self.fetch = None;
                return Err(why);
            }
            watchdog.beat();
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}

fn has_resolver(text: &str) -> bool {
    text.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.next() == Some("nameserver")
            && fields
                .next()
                .is_some_and(|address| address.parse::<std::net::IpAddr>().is_ok())
    })
}

/// True when there is no outstanding work after the first display budget.
fn initial_result(result: &mpsc::Receiver<bool>, elapsed: Duration) -> bool {
    let left = Duration::from_millis(850).saturating_sub(elapsed);
    !matches!(
        result.recv_timeout(left),
        Err(mpsc::RecvTimeoutError::Timeout)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_radio_retries_back_off_but_do_not_cancel_local_deadlines() {
        let mut clock = Clock {
            due: Some(100),
            ..Clock::default()
        };
        for hours in [6, 12, 24, 24] {
            clock.no_network(100);
            assert_eq!(clock.retry_after, 100 + hours * 3600);
            assert_eq!(clock.due, Some(100));
        }
    }

    #[test]
    fn a_route_without_a_dns_server_is_not_ready_for_a_feed() {
        assert!(!has_resolver(
            "# nameserver 192.0.2.1\nsearch home\nnameserver "
        ));
        assert!(has_resolver("search home\n nameserver 192.0.2.1 # router"));
        assert!(has_resolver("nameserver 2001:db8::1"));
    }

    fn pending_paper() -> (mpsc::SyncSender<bool>, Fetch) {
        let (tx, result) = mpsc::sync_channel(1);
        let request = Request::newspaper(
            SleepMoment {
                unix: 1_797_413_400,
                offset_minutes: 330,
                time_format: kobo_ui::TimeFormat::Hours24,
            },
            false,
            "IN:top,technology,world",
        )
        .unwrap();
        (
            tx,
            Fetch {
                request,
                result,
                cancel: Arc::new(AtomicBool::new(false)),
                deadline: Instant::now() + Duration::from_secs(14),
                staged: false,
            },
        )
    }

    #[test]
    fn a_complete_late_paper_replaces_the_fallback_during_the_same_sleep() {
        let (tx, fetch) = pending_paper();
        assert!(!initial_result(&fetch.result, Duration::from_millis(850)));
        assert_eq!(fetch.paint_ready(Instant::now()), None);
        tx.send(true).unwrap();
        assert_eq!(fetch.paint_ready(Instant::now()), Some(true));
    }

    #[test]
    fn failure_keeps_the_first_fallback_and_a_schedule_still_turns_the_page() {
        let (tx, fetch) = pending_paper();
        tx.send(false).unwrap();
        assert_eq!(fetch.paint_ready(Instant::now()), Some(false));
        let (_tx, mut fetch) = pending_paper();
        assert_eq!(fetch.paint_ready(fetch.deadline), Some(false));
        fetch.staged = true;
        assert_eq!(fetch.paint_ready(fetch.deadline), Some(true));
    }

    #[test]
    fn leaving_the_paper_or_expiring_its_budget_cancels_a_prefetch() {
        for changed in [false, true] {
            let (_tx, fetch) = pending_paper();
            let cancelled = fetch.cancel.clone();
            let until = fetch.deadline;
            let mut clock = Clock {
                fetch: Some(fetch),
                ..Clock::default()
            };
            clock.expire(Instant::now());
            assert!(!cancelled.load(Ordering::Acquire));
            if changed {
                clock.prepare(None, None, Instant::now());
            } else {
                clock.expire(until);
            }
            assert!(cancelled.load(Ordering::Acquire));
        }
    }
}
