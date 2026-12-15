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
    if current == SleepScene::Weather {
        data.place = desk::place(root);
    }
    (current, data)
}

#[derive(Default)]
pub(super) struct Clock {
    due: Option<i64>,
    fetch: Option<Fetch>,
    desk: bool,
}

struct Fetch {
    result: mpsc::Receiver<bool>,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
    replacing: bool,
}
impl Drop for Fetch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Clock {
    pub fn due(&self) -> bool {
        self.due.is_some_and(|t| now() >= t)
    }
    pub fn network_due() -> bool {
        chosen_sleeping_scene()
            .and_then(|(choice, at)| request(choice, at))
            .is_some_and(|req| req.cached().is_none())
    }
    pub fn draw(
        &mut self,
        display: &DisplaySession,
        screen: Rect,
        wifi: Option<&kobo_hal::wifi::Wifi>,
    ) {
        self.fetch = None;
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
        if enabled {
            if let Some(req) = chosen
                .and_then(|(choice, at)| request(choice, at))
                .filter(|r| {
                    r.cached().is_none() && wifi.is_some_and(|w| w.associated().unwrap_or(false))
                })
            {
                let cancel = Arc::new(AtomicBool::new(false));
                let flag = cancel.clone();
                let (tx, result) = mpsc::sync_channel(1);
                if std::thread::Builder::new()
                    .name("desk-sync".into())
                    .spawn(move || {
                        let _ = tx.send(req.fetch(&flag));
                    })
                    .is_ok()
                {
                    self.fetch = Some(Fetch {
                        replacing,
                        cancel,
                        result,
                        deadline: Instant::now() + Duration::from_secs(14),
                    });
                }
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
        match fetch.result.try_recv() {
            Ok(true) => show_sleeping(display, screen),
            Err(mpsc::TryRecvError::Empty) if Instant::now() < fetch.deadline => return true,
            _ => {
                trace("wallpaper feed unavailable; using the local edition");
                if fetch.replacing {
                    show_sleeping(display, screen);
                }
            }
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
        mut wanted: impl FnMut() -> bool,
    ) -> bool {
        while self.poll(display, screen) {
            if wanted() {
                self.fetch = None;
                return false;
            }
            watchdog.beat();
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }
}
