//! Running an application on the panel.
//!
//! This is the mode in which the platform actually owns the device: the stock
//! reader is stopped, the framebuffer and touch panel belong to us, and an
//! application's screens are what the owner sees.
//!
//! The ordering here is the whole safety argument, so it is written out rather
//! than left implicit.
//!
//! Acquire, in this order:
//!
//! 1. Find the reader and save how to restart it.
//! 2. Record the front light and arm a watchdog that restarts the reader,
//!    light and all, even if we are killed outright.
//! 3. Open the display, which validates the hardware profile exactly, and
//!    record the light again if the profile says it is driven elsewhere.
//! 4. Snapshot the whole screen.
//! 5. Take the touch panel.
//! 6. Suspend Kobo's freeze watchdog.
//! 7. Only now stop the reader.
//!
//! Step 6 is not optional and its position is not arbitrary. `sickel` reboots
//! the device when the reader stops pinging it, and it cannot tell a reader we
//! stopped on purpose from one that hung. Suspending it after stopping the
//! reader would leave a window in which the device could reboot underneath us.
//!
//! Nothing that can fail is left until after the reader is down. If the profile
//! does not match, or the panel is busy, or the screen cannot be captured, we
//! find out while the device is still completely untouched.
//!
//! Release runs in the exact reverse order and, critically, runs on *every*
//! path: normal exit, application crash, protocol violation, and deadline.
//! Release builds abort on panic, so no `Drop` implementation would run; the
//! unwinding is therefore explicit and centralised in one function rather than
//! spread across returns.

mod desk;
pub(crate) mod live;
mod pairing;
use crate::blackbox::{self, say, trace};
use kobo_frame_plan::{FramePlanner, FrameRegion, FrameTransition, PanelWaveform};
use kobo_hal::display::{DisplaySession, Wake, OWNER_UNLOCK_PHRASE};
use kobo_hal::gpio::{self, GpioEvent, GpioSession};
use kobo_hal::input::TouchSession;
use kobo_hal::reader::{Reader, ReaderError, Watchdog, WATCHDOG_CHECK};
use kobo_hal::soc_watchdog::SocWatchdog;
use kobo_hal::supervisor::Suspended;
use kobo_hal::touch::TouchEvent;
use kobo_hal::{Rect, RefreshIntent, RefreshPlan, RegionSnapshot};
use kobo_policy::{Backends, Capability, Declared, DeviceServices, PowerPolicy, TaskRunner};
use kobo_protocol::{Frame, Lifecycle, Message, TaskOutcome};
use kobo_ui::{
    ActionId, Appearance, CellStyle, Chrome, Layout, LayoutKind, PictureCache, Screen, Surface,
};
use kobo_wifi_trace::{Lifecycle as WifiTraceEvent, TraceClient};
use kobod::outbox::Outbox;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const COBALT_ROOT: &str = "/mnt/onboard/.adds/cobalt";
/// Where notices arrive and are kept, under [`COBALT_ROOT`]. See
/// [`kobod::notices`].
const NOTICES: &str = "state/notices";
/// The folder a notice's path is relative to: the card the owner sees when
/// the reader is plugged in, which is the library's first root.
const LIBRARY: &str = "/mnt/onboard";
/// Where named credentials live.
///
/// On the book partition, because that is the one place the owner can reach
/// over USB without a shell, and because `/tmp` is a RAM disk that every
/// reboot empties. An application names a secret; only the runtime reads one.
const SECRETS: &str = "/mnt/onboard/.adds/cobalt/secrets";

/// Where owner-installed TLS trust roots live, beside the credentials and for
/// the same reasons. A certificate here lets the runtime verify a daemon on
/// the owner's own network exactly as it verifies a public host.
const TRUST: &str = "/mnt/onboard/.adds/cobalt/trust";
const DICTIONARIES: &str = "/mnt/onboard/.adds/cobalt/dictionaries";

/// Turns on the per-frame timing line on stderr.
const FRAME_TIMING: &str = "KOBO_FRAME_TIMING";

/// Whether the owner asked for per-frame timing, read once for the process.
///
/// Once rather than per frame because the point of the line is to measure the
/// paint path, and an environment lookup inside the thing being measured is
/// exactly the wrong place for it.
fn frame_timing_wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| std::env::var(FRAME_TIMING).ok().as_deref() == Some("1"))
}

/// Where large application data lives.
///
/// Beside the state, which has one directory for each name too, and for the
/// same reasons, but kept apart from it so the two can be reasoned about
/// separately: state is small, permanent and cheap to keep, while a shelf
/// holds books that can be fetched again and is the first thing to clear when
/// the card is tight. A single directory holding both would make "delete the
/// downloads" indistinguishable from "forget where I was".
///
/// This is the USER partition -- the one that appears when the reader is
/// plugged in -- not one of the internal partitions the firmware lives on.
/// Nothing here can stop the device booting.
const DATA_ROOT: &str = "/mnt/onboard/.adds/cobalt/data";

fn app_data_root(name: &str) -> PathBuf {
    Path::new(DATA_ROOT).join(name)
}

/// The prefix Frame's photos carry on Settings' shelf.
const SETTINGS_FRAME_WINDOW: &str = "frame.";

/// The prefix the pictures Cobalt ships carry on Settings' shelf.
const SETTINGS_SHIPPED_WINDOW: &str = "cobalt.";

/// Where the release puts the pictures it ships, under [`COBALT_ROOT`].
const SHIPPED_WALLPAPERS: &str = "wallpapers";

/// The blob on Settings' shelf that holds the owner's sleeping picture,
/// prepared for this panel when it was chosen.
const SLEEPING_PICTURE: &str = "sleep-picture";

/// The owner's own sleeping picture, if they chose one and it is readable.
/// Read at every sleep rather than kept, so a choice made a moment ago is
/// the one shown and a removed one is not.
fn chosen_sleeping_picture(settings_shelf: &Path) -> Option<kobo_ui::ChosenPicture> {
    let path = kobo_policy::shelf::Shelf::new(settings_shelf).published_path(SLEEPING_PICTURE)?;
    kobo_ui::ChosenPicture::decode(&fs::read(path).ok()?)
}

/// The picture a reader shows asleep until the owner chooses one, among
/// [`SHIPPED_WALLPAPERS`]. Settings and `kobo wallpaper` show it chosen then.
const DEFAULT_WALLPAPER: &str = "great-wave.jpg";

/// Where Settings keeps which picture the owner chose, under
/// [`COBALT_ROOT`]. Its being there at all is what says a choice was made,
/// Cobalt's own drawn picture included.
const SLEEPING_CHOICE_FILE: &str = "state/settings/sleep-picture-choice";

/// The blob on Settings' shelf the runtime keeps [`DEFAULT_WALLPAPER`] in,
/// prepared for this panel. Its own name rather than the chosen picture's,
/// so preparing it can never cross a choice the owner makes meanwhile.
/// Settings lists only its own prefixes, so it never offers this one.
const DEFAULT_PREPARED: &str = "sleep-picture-default";

/// How long after a session starts the default picture is prepared, when it
/// has to be. Late enough that the launcher and whatever the owner opened
/// first have the single core to themselves.
const DEFAULT_PREPARE_AFTER: Duration = Duration::from_secs(90);

/// Whether the owner has chosen a sleeping picture, Cobalt's drawn one
/// included.
fn sleeping_picture_chosen() -> bool {
    Path::new(COBALT_ROOT).join(SLEEPING_CHOICE_FILE).exists()
}

/// [`DEFAULT_WALLPAPER`] prepared for a `width` by `height` panel, when the
/// owner has chosen nothing.
///
/// Prepared ahead by [`prepare_default_sleeping_picture_soon`], so a sleep
/// only copies it, as it does a chosen one. Decoding a 1600 pixel picture
/// and dithering it takes seconds on a single core, which is a visible
/// pause between the press and the picture. Only when the kept copy is not
/// there yet is it prepared here, and kept then.
fn default_sleeping_picture(
    settings_shelf: &Path,
    width: usize,
    height: usize,
    colour: bool,
) -> Option<kobo_ui::ChosenPicture> {
    if sleeping_picture_chosen() {
        // A kept default is of no more use once something was chosen.
        let shelf = kobo_policy::shelf::Shelf::new(settings_shelf);
        if shelf.published_path(DEFAULT_PREPARED).is_some() {
            let _ = shelf.handle(&kobo_protocol::StoreRequest::ShelfRemove {
                name: DEFAULT_PREPARED.to_owned(),
            });
        }
        return None;
    }
    kept_default(settings_shelf, width, height, colour)
        .or_else(|| keep_default_sleeping_picture(settings_shelf, width, height, colour))
}

/// The kept default, when it was prepared for this panel.
fn kept_default(
    settings_shelf: &Path,
    width: usize,
    height: usize,
    colour: bool,
) -> Option<kobo_ui::ChosenPicture> {
    let path = kobo_policy::shelf::Shelf::new(settings_shelf).published_path(DEFAULT_PREPARED)?;
    kobo_ui::ChosenPicture::decode(&fs::read(path).ok()?).filter(|picture| {
        picture.width == width && picture.height == height && picture.colour.is_some() == colour
    })
}

/// Prepares [`DEFAULT_WALLPAPER`] for this panel, borderless, and keeps it
/// on Settings' shelf, through the shelf's own checks on size and free
/// space. Prepared here rather than by Settings, because a reader that has
/// never opened Settings sleeps too.
fn keep_default_sleeping_picture(
    settings_shelf: &Path,
    width: usize,
    height: usize,
    colour: bool,
) -> Option<kobo_ui::ChosenPicture> {
    let bytes = fs::read(
        Path::new(COBALT_ROOT)
            .join(SHIPPED_WALLPAPERS)
            .join(DEFAULT_WALLPAPER),
    )
    .ok()?;
    let panel = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    let prepared =
        kobo_image::sleep::prepare(&bytes, panel, colour, kobo_image::sleep::Border::None).ok()?;
    let picture = kobo_ui::ChosenPicture {
        width,
        height,
        grey: prepared.grey().to_vec(),
        colour: prepared.colour().map(<[u8]>::to_vec),
    };
    let encoded = picture.encode();
    let shelf = kobo_policy::shelf::Shelf::new(settings_shelf);
    let mut offset = 0;
    for piece in encoded.chunks(kobo_protocol::MAX_SHELF_CHUNK) {
        let next = offset + piece.len();
        let written = shelf.handle(&kobo_protocol::StoreRequest::ShelfWrite {
            name: DEFAULT_PREPARED.to_owned(),
            offset: u32::try_from(offset).ok()?,
            bytes: piece.to_vec(),
            last: next == encoded.len(),
        });
        if !matches!(
            written,
            Some(kobo_protocol::StoreResult::ShelfWritten { .. })
        ) {
            trace("the default sleeping picture could not be kept");
            break;
        }
        offset = next;
    }
    Some(picture)
}

/// Prepares the default sleeping picture in the background a little after
/// the session starts, when nothing is chosen and no copy for this panel is
/// kept yet, so that even the first sleep only copies it.
fn prepare_default_sleeping_picture_soon(width: usize, height: usize, colour: bool) {
    let settings_shelf = app_data_root("settings");
    let _ = std::thread::Builder::new()
        .name("sleep-picture".to_owned())
        .spawn(move || {
            std::thread::sleep(DEFAULT_PREPARE_AFTER);
            if !sleeping_picture_chosen()
                && kept_default(&settings_shelf, width, height, colour).is_none()
            {
                let _ = keep_default_sleeping_picture(&settings_shelf, width, height, colour);
            }
        });
}

/// Where Settings keeps the owner's choice of where the logo sits on their
/// picture, under [`COBALT_ROOT`].
const SLEEPING_LOGO_FILE: &str = "state/settings/sleep-picture-logo";

/// The earliest the clock can read and be believed, in seconds since 1970:
/// the start of 2024, before any reader ran this. A reader whose clock was
/// never set reads far earlier, and a calendar drawn from that would be a
/// confident page about the wrong month.
const CLOCK_BELIEVED_FROM: i64 = 1_704_067_200;

/// The scene the owner chose to sleep under and the moment it is drawn for,
/// when they chose one and the clock can be believed.
///
/// The choice is read at every sleep, as a chosen picture is. A scene is
/// drawn here and not prepared ahead, because what it shows is the day the
/// reader falls asleep on.
fn chosen_sleeping_scene() -> Option<(kobo_ui::SleepScene, kobo_ui::SleepMoment)> {
    let scene = kobo_ui::SleepScene::from_kept(
        fs::read(Path::new(COBALT_ROOT).join(SLEEPING_CHOICE_FILE))
            .ok()
            .as_deref(),
    )?;
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
        .filter(|unix| *unix >= CLOCK_BELIEVED_FROM)?;
    Some((
        scene,
        kobo_ui::SleepMoment {
            unix,
            offset_minutes: reader_offset_minutes(),
        },
    ))
}

/// The key `request` loads, when it is one the runtime answers for Settings
/// from the whole reader rather than from Settings' own store.
#[cfg(unix)]
fn asked_of_the_runtime(app: &str, request: &kobo_protocol::StoreRequest) -> Option<String> {
    let kobo_protocol::StoreRequest::Load { key: asked } = request else {
        return None;
    };
    if app == "launcher"
        && (asked == kobo_ui::on_home::UPDATE || kobo_ui::on_home::answered_by(asked).is_some())
    {
        return Some(asked.clone());
    }
    [
        kobo_policy::storage::KEY,
        kobo_ui::OfferedWallpaper::KEY,
        kobo_policy::services::READER_ADDRESS,
    ]
    .into_iter()
    .find(|key| app == "settings" && key == asked)
    .map(str::to_owned)
}

/// What Settings or Home is told under a key [`asked_of_the_runtime`] knows.
#[cfg(unix)]
fn answer_for_the_runtime(key: &str) -> Option<Vec<u8>> {
    let root = Path::new(COBALT_ROOT);
    if key == kobo_ui::on_home::UPDATE {
        return crate::update::newer().map(|newer| newer.encode().into_bytes());
    }
    if let Some((app, kept)) = kobo_ui::on_home::answered_by(key) {
        // Not of an application that was removed, whose store is still there.
        if app != "books" {
            kobod::app_store::installed_label_of(root, app)?;
        }
        return kobod::desk::left_for_home(&root.join("state"), app, &kept);
    }
    if key == kobo_policy::services::READER_ADDRESS {
        return wifi_address().map(|ip| ip.to_string().into_bytes());
    }
    if key == kobo_policy::storage::KEY {
        return kobod::storage::measure(root)
            .ok()
            .map(|report| report.encode());
    }
    let now = kobo_ui::SleepMoment {
        unix: desk::now(),
        offset_minutes: reader_offset_minutes(),
    };
    Some(kobo_ui::OfferedWallpaper::encode_all(
        &kobod::desk::all_offered(root, now),
    ))
}

/// The panel metrics a screen is drawn and hit-tested with.
///
/// A screen may ask for a text size other than the reader's own, a reader
/// adjusting the size of a book is the case this exists for. Every place that
/// lays this screen out has to agree, because layout is what decides where the
/// controls are: rendering at one size and hit-testing at another moves every
/// control away from where it can be seen.
///
/// What the screen asks for is the size of its *prose*. The interface keeps
/// the reader's own accessibility scale, so a book set larger does not also
/// grow the bar above it and take the room out of the page.
fn metrics_for(screen: &Screen) -> kobo_ui::DisplayMetrics {
    let metrics = crate::device_metrics();
    // The typeface is installed once and lives as long as the process, so the
    // size it sets at has to be told to it rather than carried in the metrics
    // it was built with. Set here, where the screen's own answer is known, so
    // that measuring and drawing this frame cannot disagree.
    kobo_ui::set_text_scale(metrics.text_scale);
    kobo_ui::set_reading_scale(screen.text_scale.unwrap_or(metrics.text_scale));
    metrics
}

/// Puts the front light back to where the session found it, on the way out.
///
/// Holds a clone rather than a borrow so that the loop can go on using the
/// light for as long as it runs; both refer to the same sysfs file and the same
/// remembered original.
struct FrontlightGuard(Option<kobo_hal::frontlight::Frontlight>);

impl Drop for FrontlightGuard {
    fn drop(&mut self) {
        if let Some(light) = &self.0 {
            if let Err(error) = light.restore() {
                trace(&format!("frontlight not restored: {error}"));
            }
        }
    }
}

/// Answers a front light request from the lamp itself: its brightness, and
/// its warmth on a reader whose profile maps one.
///
/// The answer to a set is what the lamp took, which is not always what was
/// asked for, because a percentage does not divide evenly into every
/// control's range. A set the lamp refused is answered as a failure. It used
/// to be traced and then answered with the level that was asked for, so an
/// application drew a brightness the panel was not at and had no way to know.
///
/// Warmth has two ways of not happening and they are answered apart. A reader
/// with no mapping, or whose light is not the control its mapping describes,
/// is refused as unsupported: that is settled, and an application draws no
/// control for it. A control that failed this time is a failure, and the next
/// request may work.
fn light_request(
    light: Option<&kobo_hal::frontlight::Frontlight>,
    warmth: kobo_profile::Warmth,
    request: &kobo_protocol::DeviceRequest,
    services: &mut DeviceServices,
) -> kobo_protocol::DeviceResult {
    use kobo_protocol::{DenyReason, DeviceError, DeviceRequest, DeviceResult};
    let Some(light) = light else {
        return DeviceResult::Denied(DenyReason::Unsupported);
    };
    let reading = match request {
        DeviceRequest::SetFrontlight { percent } => {
            return match light.set(*percent) {
                Ok(percent) => {
                    services.observe_frontlight(percent);
                    DeviceResult::Frontlight { percent }
                }
                Err(error) => {
                    trace(&format!("frontlight refused: {error}"));
                    DeviceResult::Failed(DeviceError::Backend)
                }
            };
        }
        DeviceRequest::ReadFrontlight => {
            // A level that cannot be read just now is answered with the last
            // one that was, as it always has been.
            if let Some(percent) = light.percent() {
                services.observe_frontlight(percent);
            }
            return services.handle(DeviceRequest::ReadFrontlight);
        }
        DeviceRequest::SetWarmth { percent } => light.set_warmth(warmth, *percent),
        DeviceRequest::ReadWarmth => light.warmth(warmth),
        _ => return DeviceResult::Failed(DeviceError::InvalidInput),
    };
    match reading {
        Ok(reading) => DeviceResult::Warmth {
            percent: reading.percent,
            steps: reading.steps,
        },
        Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {
            DeviceResult::Denied(DenyReason::Unsupported)
        }
        Err(error) => {
            trace(&format!("warmth refused: {error}"));
            DeviceResult::Failed(DeviceError::Backend)
        }
    }
}

/// How long the reader is given to stop, and to come back.
const STOP_GRACE: Duration = Duration::from_secs(15);
const START_GRACE: Duration = Duration::from_secs(45);
/// The longest a session may own the device. A session that outlives this is
/// assumed to be wedged, and the reader is more valuable than the application.
///
/// This used to be half an hour and used to be the *only* way a session ended,
/// which meant the panel was taken away from somebody in the middle of using
/// it. It is now a backstop rather than a policy: a session ends when the
/// reader asks to go back, or when nothing has happened for [`IDLE_LIMIT`].
///
/// It counts from the owner's last touch or key, not from the start. Counted
/// from the start it ended a session two hours in however busy the owner was,
/// so somebody writing for an evening was put back in the reader mid-sentence.
/// What it is for is a session that keeps itself awake with nobody there, an
/// application repainting forever, and that has no owner touching it.
const MAX_SESSION: Duration = Duration::from_secs(2 * 60 * 60);
/// How long the panel may sit with nothing happening before the reader gets it
/// back.
///
/// Every tap and every repaint restarts this, so it measures genuine
/// abandonment rather than the pace of use. A device left on a screen nobody
/// is looking at should be an e-reader again, because that is what somebody
/// picking it up will expect it to be.
///
/// An hour rather than the fifteen minutes this started as. Fifteen sounds
/// generous and is not: a panel session is something the owner starts and then
/// puts down, and a session that had never been touched ended itself while its
/// owner was still deciding what to open. The point of this limit is a device
/// left behind, not a device being thought about.
const IDLE_LIMIT: Duration = Duration::from_secs(60 * 60);
/// The longest the loop waits between passes even when nothing is happening,
/// which bounds how stale the recovery watchdog's heartbeat can get.
const BEAT_INTERVAL: Duration = Duration::from_secs(10);
/// How often the checker looks at whether a check is due, and for one its
/// owner asked for from a computer. When one is due is
/// [`crate::autoupdate::Schedule`]'s to say. See [`wait_for_a_check`].
const AUTO_UPDATE_ASK_POLL: Duration = Duration::from_secs(5);
/// How long the panel must have been left alone before found updates are
/// applied. Applying blocks the loop the way a store install does, so it only
/// happens when nobody is mid-anything on the screen.
const AUTO_UPDATE_QUIET: Duration = Duration::from_secs(60);
/// Below this charge, background updates wait for a charger. A failed write
/// to the book partition costs more than a late update is worth.
const AUTO_UPDATE_MIN_BATTERY: u8 = 20;
/// How often the stop watcher looks at the flag a signal handler sets.
///
/// Bounds how long the owner holds a device that has been asked to stop and
/// has not finished handing anything back. Ten times a second is far below
/// what a panel refresh costs and far above what anybody can perceive.
const POLL_FOR_STOP: Duration = Duration::from_millis(100);

/// How stale a battery reading may be before it is taken again.
///
/// Read on demand rather than on a timer, so a session where nobody asks does
/// no file work at all, and rate limited so an application polling in a loop
/// cannot turn a read into a busy one. A gauge does not move meaningfully
/// inside half a minute, so nothing is lost.
const BATTERY_INTERVAL: Duration = Duration::from_secs(30);

/// How often the band is re-read.
///
/// Separate from how often it is allowed to *change*, which is the mistake
/// this pair of constants exists to undo. The band used to be re-read only
/// when a frame was already being drawn, so unplugging the charger left the
/// old mark on the panel until something else happened to redraw. Nothing was
/// stale in the reading; the reading was simply never taken.
///
/// Looking is cheap: four small files the kernel publishes. Drawing is not, so
/// the loop looks often and repaints only when the value it drew has actually
/// changed.
const STATUS_POLL: Duration = Duration::from_secs(2);

/// How long teardown waits for a Sync window to stop before ending it.
///
/// The window looks for the request every two seconds and gives the engine
/// ten to shut down cleanly; this is both, with a little to spare.
const SYNC_STOP_PATIENCE: Duration = Duration::from_secs(15);

/// How often the runtime looks at whether a scheduled sync is due.
///
/// The shortest schedule the Sync app offers is an hour, so a minute late is
/// nothing, and looking is two small reads from the app's state.
const SYNC_CHECK: Duration = Duration::from_secs(60);

/// The Sync windows this session starts, so the owner's schedule and their
/// Sync now tap actually move files.
///
/// Nothing else runs them. The Sync app can only save its settings and ask;
/// starting the engine needs the runtime's own privileges, and the reader
/// cannot yet wake from sleep on a timer, so a schedule is kept while Cobalt
/// is open and caught up when it next opens.
#[derive(Default)]
struct SyncWindows {
    /// The window this session started, with why, so a window that has to be
    /// ended can be put back to run again.
    running: Option<(Child, crate::syncthing::Due)>,
    checked: Option<Instant>,
    /// Set when the Sync app saved something that may make a window due now,
    /// so a tap is answered at once rather than within the minute.
    asked: bool,
}

impl SyncWindows {
    fn tend(&mut self, online: bool) {
        if !self.asked && self.checked.is_some_and(|at| at.elapsed() < SYNC_CHECK) {
            return;
        }
        self.asked = false;
        self.checked = Some(Instant::now());
        if let Some((window, _)) = &mut self.running {
            if matches!(window.try_wait(), Ok(None)) {
                return;
            }
            self.running = None;
        }
        let Some(due) = crate::syncthing::due() else {
            return;
        };
        if !online {
            // A schedule simply waits. A tap is answered, so the owner is not
            // left looking at a request that seems to have gone nowhere.
            if due == crate::syncthing::Due::Owner {
                crate::syncthing::waiting_for_wifi();
            }
            return;
        }
        crate::syncthing::forget_stop_request();
        let started = std::env::current_exe().and_then(|runtime| {
            use std::os::unix::process::CommandExt;
            Command::new(runtime)
                .args(due.arguments())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                // Its own group, so a signal meant for the session cannot take
                // the window down halfway and leave the engine with nobody to
                // stop it.
                .process_group(0)
                .spawn()
        });
        match started {
            Ok(window) => {
                trace(&format!("sync window started ({due:?})"));
                self.running = Some((window, due));
            }
            Err(error) => trace(&format!("sync window could not start: {error}")),
        }
    }

    /// Ends the window this session started, before the reader is handed back.
    ///
    /// Asked first, so the engine shuts down cleanly and the window records
    /// that the sync carries on next time. A window that has not stopped by
    /// the deadline is ended with its whole group, the engine included,
    /// because nothing Cobalt started may still be running once the reader is.
    fn finish(&mut self) {
        let Some((mut window, due)) = self.running.take() else {
            return;
        };
        if !matches!(window.try_wait(), Ok(None)) {
            return;
        }
        if let Err(error) = crate::syncthing::ask_window_to_stop() {
            trace(&format!("could not ask the sync window to stop: {error}"));
        }
        let deadline = Instant::now() + SYNC_STOP_PATIENCE;
        while matches!(window.try_wait(), Ok(None)) {
            if Instant::now() >= deadline {
                let _ignored =
                    kobo_abi::process_group::signal(window.id(), kobo_abi::process_group::SIGKILL);
                let _ignored = window.wait();
                trace("sync window did not stop in time and was ended");
                // Ended before it could say so: most likely still fetching the
                // engine, after it had already recorded the attempt and taken
                // the owner's request. Put both back here instead, or a Sync
                // now tap is lost and a schedule waits out a sync that never ran.
                if let Err(error) = crate::syncthing::put_back(due) {
                    trace(&format!("could not put the stopped sync back: {error}"));
                }
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        trace("sync window stopped with the session");
    }
}

/// How often the runtime looks at whether Tailscale should be running.
///
/// A tap in the Tailscale app is answered at once; this is for everything
/// else, such as Wi-Fi coming back, and looking is two small reads.
const TAILSCALE_CHECK: Duration = Duration::from_secs(30);

/// How long Sync and Tailscale wait for the launcher's first screen before
/// they are looked at without it.
const SERVICES_WAIT: Duration = Duration::from_secs(15);

/// How long a start that failed is left alone before it is tried again.
///
/// The failures that retry are the ones that pass by themselves: a download
/// that did not finish, a tailnet that did not answer. Ten minutes is long
/// enough that a reader on a bad connection is not downloading 37 MB in a
/// loop, and short enough that an evening's session still gets there.
const TAILSCALE_RETRY: Duration = Duration::from_secs(10 * 60);

/// How long teardown waits for the Tailscale supervisor to stop before
/// ending it.
///
/// The supervisor looks for the request every two seconds and gives the
/// daemon ten to leave cleanly; this is both, with some to spare.
const TAILSCALE_STOP_PATIENCE: Duration = Duration::from_secs(20);

/// How soon the runtime looks again after asking a supervisor from another
/// build to leave. It takes a couple of seconds to notice and up to ten to
/// stop its daemon, and the reader is off the tailnet until one of this
/// build replaces it.
const TAILSCALE_RECHECK: Duration = Duration::from_secs(4);

/// The Tailscale supervisor this session starts, so the switch in the
/// Tailscale app actually brings the reader onto the tailnet.
///
/// Nothing else starts it. The app can only save what the owner chose;
/// running a daemon needs the runtime's own privileges, and nothing on the
/// reader runs it at boot. So the service is started when a session finds it
/// switched on, and ended with the session like a Sync window, for the same
/// reason: nothing Cobalt started may still be running once the stock reader
/// is.
///
/// The one exception is the owner's to make. A reader asked to stay connected
/// outside Cobalt gets a supervisor of its own on the root filesystem, which
/// this session starts if none is running, adopts if one already is, and
/// leaves alone when it ends.
#[derive(Default)]
struct TailscaleService {
    /// What this session started and is still waiting on, with why: a
    /// supervisor that ends with the session, or the short step that starts
    /// one that does not.
    running: Option<(Child, crate::tailscale::Want)>,
    checked: Option<Instant>,
    /// Set when the Tailscale app saved something that may change what should
    /// be running, so a tap is answered at once.
    asked: bool,
    /// When a start that failed may be tried again.
    retry_after: Option<Instant>,
    /// Whether this session has cleared what an earlier one may have left.
    swept: bool,
    /// What ended waiting on the owner, so it is not started again until
    /// they have done something.
    settled: crate::tailscale::Settled,
}

impl TailscaleService {
    fn tend(&mut self, online: bool) {
        use crate::tailscale::{Standing, Want};
        let asked = std::mem::take(&mut self.asked);
        if asked {
            // A tap is the owner trying again, so it does not wait out a
            // failure, and whatever could not be arranged last time is asked
            // for again.
            self.retry_after = None;
            self.settled.asked(self.running.is_some());
            crate::tailscale::try_staying_again();
        }
        if let Some((started, want)) = &mut self.running {
            match started.try_wait() {
                // It reads the app's choices itself while it runs.
                Ok(None) => return,
                Ok(Some(status)) if !status.success() => {
                    trace("tailscale did not come up; trying again later");
                    self.retry_after = Some(Instant::now() + TAILSCALE_RETRY);
                    self.settled.failed();
                }
                Ok(Some(_)) => self.settled.ended(*want),
                Err(_) => {}
            }
            // Looked at again now rather than at the next interval: the step
            // that starts a kept supervisor ends in a second or two, and what
            // it left decides what happens next.
            self.running = None;
        } else if !asked
            && self
                .checked
                .is_some_and(|at| at.elapsed() < TAILSCALE_CHECK)
        {
            return;
        }
        self.checked = Some(Instant::now());
        if !std::mem::replace(&mut self.swept, true) {
            // A session that ended badly can leave a daemon with nobody
            // watching it and its names in the hosts file. A supervisor kept
            // on purpose is not that, and the sweep leaves it alone.
            crate::tailscale::try_staying_again();
            crate::tailscale::sweep();
        }
        match crate::tailscale::standing() {
            Standing::Nothing => {}
            // Adopted as it stands. Starting a second beside it would give
            // the reader two daemons fighting over one tunnel.
            Standing::Kept => return,
            Standing::Stale => {
                // From another build of the runtime, so its pins and its
                // rules may not be this one's. Asked to leave, and looked for
                // again shortly, when one of this build can be started.
                if let Err(error) = crate::tailscale::ask_to_stop() {
                    trace(&format!("could not ask tailscale to stop: {error}"));
                }
                self.checked = Instant::now().checked_sub(TAILSCALE_CHECK - TAILSCALE_RECHECK);
                return;
            }
        }
        let Some(want) = crate::tailscale::wanted() else {
            return;
        };
        // Its status already says what it is waiting for, and nothing but
        // the owner changes that. A supervisor kept outside the session is
        // not this one's child, so for it the status is all there is to go
        // by, and one that stopped for any other reason is started again.
        let waiting = want == Want::Stay && crate::tailscale::waits_on_the_owner();
        if self.settled.holds(want, waiting) {
            return;
        }
        if self.retry_after.is_some_and(|at| Instant::now() < at) {
            return;
        }
        if want != Want::SignOut && !online {
            crate::tailscale::waiting_for_wifi();
            return;
        }
        crate::tailscale::forget_stop_request();
        let started = std::env::current_exe().and_then(|runtime| {
            use std::os::unix::process::CommandExt;
            Command::new(runtime)
                .args(want.arguments())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                // Its own group, so a signal meant for the session cannot
                // take the supervisor down and leave the daemon behind.
                .process_group(0)
                .spawn()
        });
        match started {
            Ok(supervisor) => {
                trace(&format!("tailscale started ({want:?})"));
                self.running = Some((supervisor, want));
            }
            Err(error) => trace(&format!("tailscale could not start: {error}")),
        }
    }

    /// Ends the service this session started, before the reader is handed
    /// back.
    ///
    /// Asked first, so the daemon leaves the tailnet cleanly and takes its
    /// interface, its routes and its names with it before the stock reader
    /// restarts the radio underneath. A supervisor that has not stopped by the
    /// deadline is ended, and whatever it left is swept up after it.
    ///
    /// A supervisor the owner asked to keep is not this session's to end. It
    /// was started detached, it is found by none of this, and the sweep
    /// leaves a daemon alone while its supervisor is alive.
    fn finish(&mut self) {
        if let Some((mut started, want)) = self.running.take() {
            // Only a supervisor that ends with the session is asked to stop.
            // The same request left for the step that starts a kept one
            // would be read by the supervisor it has just started.
            let ends_with_session = want == crate::tailscale::Want::Run;
            if ends_with_session && matches!(started.try_wait(), Ok(None)) {
                if let Err(error) = crate::tailscale::ask_to_stop() {
                    trace(&format!("could not ask tailscale to stop: {error}"));
                }
            }
            let deadline = Instant::now() + TAILSCALE_STOP_PATIENCE;
            while matches!(started.try_wait(), Ok(None)) {
                if Instant::now() >= deadline {
                    let _ignored = kobo_abi::process_group::signal(
                        started.id(),
                        kobo_abi::process_group::SIGKILL,
                    );
                    let _ignored = started.wait();
                    trace("tailscale did not stop in time and was ended");
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            if ends_with_session {
                crate::tailscale::forget_stop_request();
            }
        }
        // Also when nothing was started here: the daemon runs in a group of
        // its own, so this is what ends one whose supervisor was killed.
        crate::tailscale::sweep();
    }
}

/// Reads the clock, the radio and the gauge, no more often than it needs to.
///
/// Held by the session rather than read per frame. Every reading here is from
/// a file the kernel publishes, so none of it needs `device-write` and none of
/// it can disturb the stock reader.
struct StatusSource {
    last: kobo_ui::Status,
    taken: Option<Instant>,
    polled: Option<Instant>,
    /// Whether something is connected over Bluetooth.
    ///
    /// Not polled with the rest. The controller on this device is the vendor
    /// MTK stack behind D-Bus, where asking costs a round trip and, worse, has
    /// side effects: reading the adapter marks the stack as used and commits
    /// the session to the slow reboot on hand-back. So this is told rather
    /// than asked, from the replies the daemon is already carrying.
    ///
    /// Audio playback is the second witness. The player writes to the
    /// firmware's A2DP sockets, which accept audio only while headphones are
    /// connected, so opening them proves a connection and losing them proves
    /// its end, at no cost to the stack. Headphones that wander off while
    /// nothing is playing are still noticed only at the next read or the next
    /// play, which is when the answer to "where will the sound go" matters.
    bluetooth: bool,
    /// The last audio observation acted on, so each moves the mark once. A
    /// sink lost an hour ago must not override a Bluetooth reply that has
    /// since said headphones are connected, and a new loss must not be
    /// mistaken for that old one.
    audio_sink: Option<u64>,
    /// The band's readings before Bluetooth is added to them.
    reading: Reading,
    /// The last radio state seen, kept only to trace its changes.
    link: Option<kobo_hal::network::LinkState>,
    /// The notice card over the panel, if one is up. Kept beside the band
    /// because the two are the runtime's own words on every screen, and every
    /// place that draws or hit-tests a screen already asks this for chrome.
    notice: Option<kobo_ui::NoticeCard>,
    /// Whether the card up is the battery's warning, which stands where news
    /// would not. See [`kobod::notices::room_for`].
    battery_card: bool,
    /// The list of open applications, from the shortcut that opened it until
    /// it is put away. See [`kobod::switcher`]. Kept here for the notice
    /// card's reason: while it is drawn it is what is on the panel, and every
    /// place that paints already carries this.
    switcher: Option<kobod::switcher::Switcher>,
}

impl StatusSource {
    fn new() -> Self {
        Self {
            last: kobo_ui::Status::default(),
            taken: None,
            polled: None,
            bluetooth: false,
            audio_sink: None,
            reading: Reading::default(),
            link: None,
            notice: None,
            battery_card: false,
            switcher: None,
        }
    }

    /// Records what audio playback just proved about the Bluetooth sink.
    ///
    /// Acts on every observation it has not seen, whatever it says, and on
    /// none twice. Comparing values instead ignored a repeat: a second failure
    /// to open the sink, after a Bluetooth reply had put the mark back,
    /// matched the first and left headphones on the band that were gone.
    /// Returns whether the band changed.
    fn observe_audio_sink(&mut self, evidence: Option<kobo_hal::audio::SinkEvidence>) -> bool {
        let Some(evidence) = evidence else {
            return false;
        };
        if self.audio_sink == Some(evidence.observation) {
            return false;
        }
        self.audio_sink = Some(evidence.observation);
        self.observe_bluetooth(evidence.connected)
    }

    /// Records what the daemon just learned about Bluetooth.
    ///
    /// Returns whether this changed anything, so the caller can repaint on the
    /// same footing as [`StatusSource::poll`] without a second code path.
    fn observe_bluetooth(&mut self, connected: bool) -> bool {
        if self.bluetooth == connected {
            return false;
        }
        self.bluetooth = connected;
        self.last = self.reading.status(connected);
        true
    }

    /// Takes a fresh reading, and says whether anything a reader can see moved.
    ///
    /// One comparison covers the clock, the radio, the gauge, the charging
    /// mark and Bluetooth, because they are five fields of one value. Adding a
    /// sixth mark to the band needs no change here at all, which is the point:
    /// the alternative is five timers and five remembered previous values that
    /// drift apart the first time one of them is forgotten.
    fn poll(&mut self) -> bool {
        if self
            .polled
            .is_some_and(|polled| polled.elapsed() < STATUS_POLL)
        {
            return false;
        }
        self.polled = Some(Instant::now());
        let fresh = self.read();
        if fresh == self.last {
            return false;
        }
        self.last = fresh;
        self.taken = Some(Instant::now());
        true
    }

    /// Takes a reading now, whatever the poll interval says, and reports
    /// whether anything visible moved.
    ///
    /// For the moments the daemon has just changed something itself, such as
    /// switching Wi-Fi off. Waiting for the next poll there drew the reply's
    /// screen with the old band and then repainted a second later, which is
    /// the lag people noticed: two panel updates where one would do.
    fn refresh(&mut self) -> bool {
        self.polled = None;
        self.poll()
    }

    /// The current status, as fresh as the poll interval.
    ///
    /// A frame takes the same reading the poll would, rather than one up to a
    /// minute old. A minute was the old limit, so a screen drawn just after a
    /// cable was pulled could put the charging mark back for the poll to take
    /// away again.
    fn get(&mut self) -> &kobo_ui::Status {
        let stale = self
            .taken
            .is_none_or(|taken| taken.elapsed() >= STATUS_POLL);
        if stale {
            self.last = self.read();
            self.taken = Some(Instant::now());
        }
        &self.last
    }

    /// The battery as last read for the band, and whether it is charging,
    /// or `None` on a reader with no gauge.
    fn battery(&self) -> Option<(u8, bool)> {
        self.reading
            .battery
            .map(|percent| (percent.get(), self.reading.charging))
    }

    /// Whether the last reading found a routed connection.
    fn online(&self) -> bool {
        self.link == Some(kobo_hal::network::LinkState::Online)
    }

    fn read(&mut self) -> kobo_ui::Status {
        let (reading, link) = read_status();
        // Traced on change only, so a field report says when the radio went
        // from searching to associated to routed without a line every poll.
        if self.link != Some(link) {
            trace(&format!("wifi link: {link:?}"));
            self.link = Some(link);
        }
        self.reading = reading;
        self.reading.status(self.bluetooth)
    }
}

/// One reading of what the band shows, apart from Bluetooth, which the
/// daemon is told rather than reads.
#[derive(Clone, Debug, Default)]
struct Reading {
    clock: String,
    battery: Option<kobo_ui::Percent>,
    charging: bool,
    signal: kobo_ui::Signal,
    /// Whether the Tailscale tunnel is up.
    tailnet: bool,
    /// Whether the owner has developer mode on.
    developer: bool,
}

impl Reading {
    fn status(&self, bluetooth: bool) -> kobo_ui::Status {
        kobo_ui::Status::standard(
            self.clock.clone(),
            self.battery,
            self.charging,
            self.signal,
            bluetooth,
        )
        .with_tailnet(self.tailnet)
        .with_developer(self.developer)
    }
}

/// The chrome a screen from `app` is drawn with.
///
/// The band is withheld from a reading screen. A book is a book: the stock
/// reader hides its own status bar the moment a page is opened, and a clock
/// ticking above a novel is both a distraction and a panel update per minute
/// for something nobody opened the book to see.
/// The back control is drawn for an application that is not the launcher, and
/// also for any screen that asked for Back itself. The second case used to be
/// missing, and it stranded people: a rooted application, which is what
/// `kobo present` and a single-application install both produce, is "at home",
/// so its sub-screens were drawn with no way back at all. Settings could open
/// Bluetooth and then had nothing to return to Settings with. The screen had
/// said `owns_back`, which is an application declaring it has somewhere of its
/// own to go, so drawing the control is exactly what it asked for.
fn chrome_for(
    screen: &Screen,
    at_home: bool,
    status: &mut StatusSource,
    appearance: Appearance,
) -> Chrome {
    // A card is drawn only where it may stand, so a screen that turns into a
    // page or a question under a card that is up never shows it, even for the
    // moment before the loop takes it away.
    let opens = if status.battery_card {
        kobod::notices::Opens::Battery
    } else {
        kobod::notices::Opens::List
    };
    let notice = status.notice.clone().filter(|_| {
        kobod::notices::room_for(&opens, kobod::notices::room_on(Some(screen), false))
            == kobod::notices::Room::Show
    });
    Chrome::for_screen(screen, at_home, Some(status.get().clone()))
        .with_appearance(appearance)
        .with_scheme(scheme_now())
        .with_notice(notice)
}

/// Whether screens are being shown dark, as last worked out from the owner's
/// choice and the clock.
///
/// Kept here rather than handed down, because a screen is painted from a
/// dozen places that have nothing else in common, the restart notice and the
/// splash among them, and one that missed the hand-down would flash a white
/// page at somebody reading in the dark.
static DARK: AtomicBool = AtomicBool::new(false);

/// How every screen is shown right now.
fn scheme_now() -> kobo_ui::Scheme {
    if DARK.load(AtomicOrdering::Relaxed) {
        kobo_ui::Scheme::Dark
    } else {
        kobo_ui::Scheme::Light
    }
}

/// Works out afresh how screens are shown, from the owner's choice, the
/// city they picked and the hour, and says whether that changed.
///
/// Not asked on a timer. A panel of ink cannot fade from one to the other:
/// the change is every pixel at once, and a page that reversed itself under
/// somebody's eyes at sunset would be the reader interrupting its owner to
/// say that the sun had gone down. So an automatic screen turns the way a
/// computer's does, when nobody is in the middle of anything: with the next
/// screen the owner opens or the next page they turn, which redraws the panel
/// anyway, and while the reader is asleep. A choice made in Settings is the
/// owner asking, and is answered at once.
fn settle_scheme() -> bool {
    let root = Path::new(COBALT_ROOT);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0));
    let offset = reader_offset_minutes();
    let night = kobo_policy::sun::night(kobod::time_zone::chosen(root), now, offset);
    let dark = kobod::appearance::scheme(
        kobod::appearance::chosen(root),
        night,
        kobo_policy::sun::minute_of_day(now, offset),
    ) == kobo_ui::Scheme::Dark;
    DARK.swap(dark, AtomicOrdering::Relaxed) != dark
}

/// What the painter is told about the panel: colour where the session has a
/// colour filter to drive, grey everywhere else.
///
/// Decided from the display session rather than the profile directly, because
/// the session is what downgrades a colour write on a panel that cannot take
/// one, and the painter should never be told to spend colour the session will
/// then throw away.
fn appearance_of(display: &DisplaySession) -> Appearance {
    if display.colour().is_some() {
        Appearance::Colour
    } else {
        Appearance::Grey
    }
}

/// Assembles one reading of everything the band shows, and the radio state
/// it was drawn from.
fn read_status() -> (Reading, kobo_hal::network::LinkState) {
    use kobo_hal::network::LinkState;
    let battery = kobo_hal::battery::read();
    let link = kobo_hal::network::link_state();
    let reading = Reading {
        clock: clock(),
        // A radio with no default route is not a usable connection however
        // strong the association is, so reachability is checked before
        // strength. Showing three arcs on a device that cannot load a page is
        // the one thing this mark must never do. A radio that is on but not
        // routed is still told apart from one that is off, because the fix
        // for each is different.
        signal: match link {
            LinkState::Absent | LinkState::Down => kobo_ui::Signal::Off,
            LinkState::Searching | LinkState::NoRoute => kobo_ui::Signal::Disconnected,
            LinkState::Online => kobo_hal::network::wireless_link()
                .and_then(|link| kobo_hal::network::signal_dbm(&link))
                .map_or(kobo_ui::Signal::Weak, kobo_ui::Signal::from_dbm),
        },
        battery: battery.map(|battery| kobo_ui::Percent::new(battery.percent)),
        charging: battery.is_some_and(|battery| battery.charging),
        // Read with the rest and from the same kind of place: one file the
        // kernel publishes and one small file the supervisor writes.
        tailnet: crate::tailscale::connected(),
        // The same small file a command from a computer is checked against,
        // so the mark and what the reader will do cannot say different
        // things for longer than one reading.
        developer: kobod::developer::enabled(Path::new(COBALT_ROOT)),
    };
    (reading, link)
}

/// The wall clock as `HH:MM`, or empty when it cannot be read.
///
/// Computed from the system clock without pulling in a date library: the band
/// needs hours and minutes in local time and nothing else. The offset is
/// resolved once per call because a reader who crosses a timezone should not
/// have to restart anything.
fn clock() -> String {
    let Ok(since_epoch) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
        // A clock before 1970 is a device whose time was never set. Blank is
        // the honest answer; a wrong time is worse than no time, because a
        // reader will believe it.
        return String::new();
    };
    // Seconds since 1970 does not reach i64 for another 292 billion years,
    // so the only way this conversion fails is a clock that is already wrong.
    let Ok(seconds) = i64::try_from(since_epoch.as_secs()) else {
        return String::new();
    };
    let seconds = seconds + i64::from(reader_offset_minutes()) * 60;
    let day = seconds.rem_euclid(86_400);
    format!("{:02}:{:02}", day / 3600, (day % 3600) / 60)
}

/// The reader's offset from UTC in minutes east, resolved the way the C
/// library resolves it for the stock reader.
///
/// Cobalt is started from the stock reader's menu and inherits its
/// environment, so `TZ` comes first when the firmware set one. Without it the
/// C library falls back to `/etc/localtime`, and so does this. Agreeing with
/// the C library is the whole point: what it tells the stock reader is the
/// time the owner already sees on the home screen, and a second opinion here
/// could only be a wrong one. Finding neither means UTC, which is also the
/// right answer on a firmware that keeps the system clock at local time.
///
/// A zone the owner picked in Settings comes before all of that. A firmware
/// that sets no `TZ`, ships no zone file and keeps its clock in UTC, as a
/// Clara BW on 4.46 does, leaves nothing to agree with, and the owner saw
/// midnight at half past five in the morning.
fn reader_offset_minutes() -> i16 {
    picked_offset_minutes().unwrap_or_else(firmware_offset_minutes)
}

/// The offset of the zone picked in Settings, now, if one was picked.
fn picked_offset_minutes() -> Option<i16> {
    kobod::time_zone::chosen(Path::new(COBALT_ROOT)).and_then(kobo_policy::zones::offset_now)
}

fn firmware_offset_minutes() -> i16 {
    offset_minutes(std::env::var("TZ").ok().as_deref(), |path| {
        fs::read(path).ok()
    })
}

/// [`reader_offset_minutes`] with the environment and the filesystem passed
/// in, so every way a firmware can spell its zone is tested without touching
/// either.
fn offset_minutes(tz: Option<&str>, read: impl Fn(&Path) -> Option<Vec<u8>>) -> i16 {
    let zone = match tz.map(str::trim) {
        None => read(Path::new("/etc/localtime")),
        // An empty `TZ` is UTC to the C library, not "unset".
        Some("") => return 0,
        Some(tz) => {
            if let Some(minutes) = kobo_policy::clock::posix_offset_minutes(tz) {
                return minutes;
            }
            zone_file(tz).and_then(|path| read(&path))
        }
    };
    zone.as_deref()
        .and_then(zone_rule)
        .and_then(kobo_policy::clock::posix_offset_minutes)
        .unwrap_or(0)
}

/// The zone file a `TZ` such as `Europe/London` or `:Asia/Kolkata` names.
///
/// A relative name may not climb out of the zone directory: it is read from
/// the environment, and a `..` in it is a mistake rather than a zone.
fn zone_file(tz: &str) -> Option<PathBuf> {
    let name = tz.strip_prefix(':').unwrap_or(tz);
    if name.starts_with('/') {
        return Some(PathBuf::from(name));
    }
    if name.is_empty() || name.split('/').any(|part| part.is_empty() || part == "..") {
        return None;
    }
    Some(Path::new("/usr/share/zoneinfo").join(name))
}

/// The POSIX rule a zone file of version 2 or later carries on its last line.
///
/// The rule is what the C library itself uses for times past the end of the
/// file's table, which makes it the current offset, and it is plain text, so
/// the binary transition table never has to be decoded.
fn zone_rule(bytes: &[u8]) -> Option<&str> {
    if !bytes.starts_with(b"TZif") || !matches!(bytes.get(4), Some(b'2'..=b'9')) {
        return None;
    }
    let body = bytes.strip_suffix(b"\n")?;
    let start = body.iter().rposition(|byte| *byte == b'\n')? + 1;
    std::str::from_utf8(&body[start..])
        .ok()
        .filter(|rule| !rule.is_empty())
}
/// How long to wait for the restarted reader to feed the freeze watchdog
/// before handing it back regardless.
///
/// The reader takes tens of seconds to reach its first ping, and the watchdog
/// reboots the device ten seconds after being resumed if nothing feeds it, so
/// this has to be generous. Waiting longer only delays the summary; waiting
/// too little reboots the device.
const WATCHDOG_HANDBACK: Duration = Duration::from_secs(90);

/// How long the application is given to exit before it is killed.
const APP_STOP_GRACE: Duration = Duration::from_secs(3);

/// What the runtime is waiting for. Both sources feed one channel so the
/// runtime blocks rather than polling; a poll loop would keep the processor
/// awake between taps, which on a device that idles at zero power costs real
/// battery life.
enum Event {
    /// With when it came. The loop may be painting then, and a finger that
    /// was on the glass for a moment is not to pass for a slow one.
    Touch(TouchEvent, Instant),
    SimulatedTouch(TouchEvent, Instant),
    Live(live::Request),
    LiveKey(kobo_hal::keys::KeyEvent, Sender<bool>),
    /// A button or orientation report from the `gpio-keys` node.
    Gpio(GpioEvent),
    /// A key pressed on a keyboard connected to the reader, or word of which
    /// modifiers are held on it, which only the runtime hears.
    Key(kobo_hal::keys::KeyEvent),
    App(u64, Box<Frame>),
    /// An application's end of the socket closed.
    AppGone(u64),
    /// A background task finished and its outcome is waiting to be drained.
    ///
    /// The loop otherwise only notices a finished task when something else
    /// wakes it, so an answer that had already arrived sat unread until the
    /// owner touched the panel. That reads as a hung application, and it is
    /// what made both a chat reply and a book download look stuck.
    TaskReady,
    /// The panel finished an update that a held frame was waiting behind.
    /// See [`Painter::hold_when_busy`].
    PanelFree,
    #[cfg(unix)]
    /// An answer to one of Settings' own keys, worked out off the loop.
    Asked(u64, u32, String, Option<Vec<u8>>),
    /// The process was asked to stop, and the session has to end the ordinary
    /// way so the panel, the touch device, the reader and the freeze watchdog
    /// all go back.
    Stopping(i32),
    /// The background checker found software newer than what is running.
    ///
    /// Carried into the loop rather than applied on the checker's thread,
    /// because applying replaces binaries and stops applications, and only
    /// the loop knows whether the panel is quiet enough for that.
    AutoUpdate(crate::autoupdate::Plan),
    /// One part of a background update has been applied on its own thread.
    Updated(Applied),
    /// A request that waits on the network has its answer.
    Answered(Answer),
    /// A computer asked something only the loop can answer, with where the
    /// answer goes. See [`watch_for_developer`].
    Developer(DeveloperRequest, Sender<String>),
}

/// What a computer driving the reader asks of the loop itself. Its taps and
/// keys are not here: they arrive as the touches and keys they stand for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DeveloperRequest {
    /// What is on the panel, in words.
    Screen,
    /// Sleep held off for this many seconds.
    Awake(u32),
}

/// The answer to a request that was worked on beside the loop, see
/// [`answered_later`], with what the loop has to do about it.
struct Answer {
    /// Who asked, and under which request.
    app: u64,
    request_id: u32,
    result: kobo_protocol::DeviceResult,
    /// The channel a catalog was refreshed from, which is then the one the
    /// Store's installs come from.
    refreshed: Option<kobo_protocol::UpdateChannel>,
    /// An application that was replaced or removed, whose running copy the
    /// loop stops.
    stop: Option<String>,
    /// Which of the loop's two counts of work under way this was in.
    from: Beside,
}

/// Why a request is worked on beside the loop, see [`answered_later`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Beside {
    /// It waits on the network, and an owner waits on it.
    Network,
    /// It reads the card, which takes a second or several and no longer. It
    /// is ordinary use of a screen: it does not hold sleep off, it is not
    /// what the idle limit counts from, and it is never refused as busy.
    Card,
}

impl Beside {
    fn of(request: &kobo_protocol::DeviceRequest) -> Self {
        use kobo_protocol::DeviceRequest as Request;
        match request {
            Request::ListLibrary | Request::LookupWord { .. } | Request::ReadAppCatalog => {
                Self::Card
            }
            _ => Self::Network,
        }
    }
}

/// What the worker brings back: the answer and the two things in [`Answer`]
/// the loop does about it.
type Worked = (
    kobo_protocol::DeviceResult,
    Option<kobo_protocol::UpdateChannel>,
    Option<String>,
);

/// How many requests may be waiting on the network at once, and how many may
/// be reading the card. An application asking for more of the first is told
/// the reader is busy.
const ANSWERS_AT_ONCE: usize = 4;

/// How long a read of the card may put off the moment its application is
/// refused for not being ready to sleep. A full card is listed in seconds.
const CARD_PATIENCE: Duration = Duration::from_secs(60);

/// Held by a request that talks to the install relay, so two of them never
/// rewrite the link's saved state at once.
static LINK_CALLS: Mutex<()> = Mutex::new(());

/// Held while the library is listed, so two applications asking at once are
/// answered one after the other, as they were on the loop. The second then
/// finds the titles the first read out of the books, instead of reading the
/// same books beside it.
static LISTING: Mutex<()> = Mutex::new(());

/// The owner's dictionaries, read when the first word is looked up and kept
/// for the session.
///
/// Not read at the start: up to 64 MB of owner-installed TSV used to be
/// parsed before the launcher could start, on every launch, whether or not
/// anybody looked a word up in that session.
static WORDS: OnceLock<kobo_policy::services::Dictionaries> = OnceLock::new();

fn dictionaries() -> &'static kobo_policy::services::Dictionaries {
    WORDS.get_or_init(|| {
        let loaded = kobo_policy::services::Dictionaries::load(Path::new(DICTIONARIES));
        let said = format!("offline dictionaries loaded: {}", loaded.len());
        trace(&said);
        println!("{said}");
        loaded
    })
}

fn install_later(
    id: String,
    channel: kobo_protocol::UpdateChannel,
    install: &mut std::sync::Weak<crate::app_store::Download>,
) -> Box<dyn FnOnce() -> Worked + Send> {
    if install.upgrade().is_some() {
        return Box::new(|| {
            (
                kobo_protocol::DeviceResult::Denied(kobo_protocol::DenyReason::Busy),
                None,
                None,
            )
        });
    }
    let download = Arc::new(crate::app_store::Download::default());
    *install = Arc::downgrade(&download);
    Box::new(move || {
        let _alone = store_writes();
        let result = download.install(Path::new(COBALT_ROOT), &id, channel);
        let stop = result.is_ok().then_some(id);
        (app_store_done(result), None, stop)
    })
}

/// The work behind a request that would hold the loop up, for the requests
/// that would: reading and refreshing the catalog, installing, removing and
/// updating, everything asked of the install relay, listing the library, and
/// looking a word up. `None` for every other request.
///
/// These were answered on the session's loop, and the loop served nothing
/// else until the network had answered: no touch, no button, no screen. On
/// a good connection that is a second. On a poor one it is the whole of the
/// network's patience, three minutes and more, and the Store sat on
/// "Refreshing apps" with a reader that took no press, then acted on all of
/// them at once. A reader that has just woken is exactly where the network
/// is poor, since Wi-Fi is still coming back. And the relay's requests did
/// not keep the heartbeat up while they waited, so a stall of a minute
/// restarted the reader.
///
/// The work runs on a thread of its own and its answer comes back as an
/// event. Writes to the installed applications go one at a time, as do the
/// relay's, by the same lock the background updates hold, and that lock is
/// held for the writing and not for a wait on a catalog or on the relay.
///
/// Three wait on the card and not on the network. A listing walks every
/// folder and reads the stock reader's database, and the first of a session
/// opens books whose files have no name to find their titles. The first word
/// looked up reads every dictionary the owner installed. The kept catalog has
/// a signature to check on every application in it. None needs anything of
/// the session's.
fn answered_later(
    request: &kobo_protocol::DeviceRequest,
    store_channel: kobo_protocol::UpdateChannel,
    install: &mut std::sync::Weak<crate::app_store::Download>,
) -> Option<Box<dyn FnOnce() -> Worked + Send>> {
    use kobo_protocol::DeviceRequest as Request;
    let root = Path::new(COBALT_ROOT);
    let link = || {
        LINK_CALLS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    Some(match request {
        // Settings checked the signed manifest before asking, and the
        // runtime checks it again: what replaces the installation is not
        // decided by an application's word. It becomes the installation at
        // the next start, not here.
        Request::Update { url, sha256 } => {
            let (url, sha256) = (url.clone(), sha256.clone());
            Box::new(move || {
                let _alone = store_writes();
                let result = match crate::update::apply_requested(&url, &sha256) {
                    Ok(()) => kobo_protocol::DeviceResult::Done,
                    Err(error) => {
                        trace(&format!("update refused: {error}"));
                        kobo_protocol::DeviceResult::Failed(error)
                    }
                };
                (result, None, None)
            })
        }
        // Holds nothing while it waits on the network, so an install asked
        // for meanwhile, and a session that is leaving, do not wait behind
        // a catalog that is slow to arrive.
        Request::RefreshAppCatalog => Box::new(move || {
            let channel = crate::autoupdate::preferences(root).channel;
            let result = crate::app_store::refresh(root, channel);
            let refreshed = result.is_ok().then_some(channel);
            (app_store_result(result), refreshed, None)
        }),
        Request::ReadAppCatalog => Box::new(move || {
            let channel = crate::autoupdate::preferences(root).channel;
            let result = crate::app_store::catalog(root, channel);
            let read = result.is_ok().then_some(channel);
            (app_store_result(result), read, None)
        }),
        Request::InstallApp { id } => install_later(id.clone(), store_channel, install),
        Request::UninstallApp { id } => {
            let id = id.clone();
            Box::new(move || {
                let _alone = store_writes();
                let result = crate::app_store::uninstall(root, &id);
                let stop = result.is_ok().then_some(id);
                (app_store_done(result), None, stop)
            })
        }
        Request::ListLibrary => Box::new(|| {
            let _alone = LISTING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (kobo_policy::services::listed_library(None), None, None)
        }),
        Request::LookupWord { word, language } => {
            let (word, language) = (word.clone(), language.clone());
            Box::new(move || {
                let answer = dictionaries().answer(word, language.as_deref());
                (answer, None, None)
            })
        }
        Request::ReadAppLink => Box::new(move || {
            let _alone = link();
            (app_link_result(crate::app_link::read(root)), None, None)
        }),
        Request::BeginAppLink => Box::new(move || {
            let _alone = link();
            (app_link_result(crate::app_link::begin(root)), None, None)
        }),
        // A poll can carry a queued install, which writes a package, and
        // takes the writers' lock for that part alone.
        Request::PollAppLink => Box::new(move || {
            let _alone = link();
            let result = crate::app_link::poll(root, store_writes);
            let stop = match &result {
                Ok(kobo_protocol::DeviceResult::RemoteInstall(outcome)) => {
                    remote_installed_id(outcome).map(str::to_owned)
                }
                _ => None,
            };
            (app_link_result(result), None, stop)
        }),
        Request::DisconnectAppLink => Box::new(move || {
            let _alone = link();
            (
                app_link_result(crate::app_link::disconnect(root)),
                None,
                None,
            )
        }),
        _ => return None,
    })
}

/// What applying one part of a background update came to.
struct Applied {
    /// What is left of the plan, for a later quiet moment.
    rest: crate::autoupdate::Plan,
    /// The application that was replaced, if one was. Its running copy is
    /// the old one, and stopping it is the loop's to do.
    updated: Option<String>,
}

/// Held by whatever is writing to the installed applications or staging a
/// release, so two of them never write at once.
///
/// Background updates used to be applied on the session's own loop, which
/// made them one at a time with everything else by construction, and made
/// the reader deaf for as long as each took: a download, a digest and a
/// package written out on a single core, begun a minute after the last
/// touch. A reader picked up in that time showed nothing and answered
/// nothing, and then acted on every press and tap at once when the install
/// finished. They run on a thread of their own now, so what kept them apart
/// from an install asked for in the Store has to be said out loud.
///
/// A computer can install an app over Wi-Fi too, with `kobod --apps` in a
/// process of its own, so the store's lock across processes is taken as
/// well. The mutex comes first, so a thread of this session waits on its
/// neighbours before it waits on the computer.
static STORE_WRITES: Mutex<()> = Mutex::new(());

/// Set when something found in the background could not be installed, for the
/// checker to look again soon. See [`apply_next_update`].
static UPDATE_NOT_INSTALLED: AtomicBool = AtomicBool::new(false);

fn store_writes() -> StoreWrites {
    let mutex = STORE_WRITES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    StoreWrites {
        _across: crate::app_store::writing(Path::new(COBALT_ROOT)),
        _mutex: mutex,
    }
}

/// [`store_writes`] while it is held. The lock across processes is let go
/// before the mutex, which is the order the fields are dropped in.
struct StoreWrites {
    _across: crate::app_store::Held,
    _mutex: std::sync::MutexGuard<'static, ()>,
}

/// How long a background update being written holds the idle limit off. A
/// press of the power button is not held off at all.
const UPDATE_HOLDS_SLEEP: Duration = Duration::from_secs(10 * 60);

/// A pass across the Hall sensor can be over before the next panel poll.
/// Only a sustained close asks for sleep. Apps still see both edges.
const COVER_SETTLE: Duration = Duration::from_millis(500);

/// How long a closed cover goes on asking for a sleep that was refused.
const COVER_ASKS_FOR: Duration = Duration::from_secs(30);

/// How long a session that is ending waits for a background update that is
/// being written. Leaving is a restart, and a restart in the middle of a
/// package being written is recovered from at the next start, but it is
/// better not begun: the wait is the same one the owner had when the update
/// ran on the loop, and it has an end.
const UPDATE_LEAVE_WAIT: Duration = Duration::from_secs(120);

/// Waits for a background update that is being written, for at most
/// [`UPDATE_LEAVE_WAIT`], feeding the watchdog meanwhile.
fn let_updates_finish(watchdog: &Watchdog) {
    let waited = Instant::now();
    let mut said = false;
    loop {
        match STORE_WRITES.try_lock() {
            Ok(_) | Err(std::sync::TryLockError::Poisoned(_)) => return,
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        if !said {
            say("waiting for a background update to be written before leaving");
            said = true;
        }
        if waited.elapsed() >= UPDATE_LEAVE_WAIT {
            say("the background update was still being written; leaving anyway");
            return;
        }
        watchdog.beat();
        thread::sleep(Duration::from_millis(200));
    }
}

/// How long a session may run, and how long it may be ignored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// Ends the session when nothing has happened for this long.
    pub idle: Duration,
    /// Ends the session this long after the owner last touched it, however
    /// busy its applications keep it.
    pub ceiling: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            idle: IDLE_LIMIT,
            ceiling: MAX_SESSION,
        }
    }
}

/// Holds the session back until NickelMenu has put its library's name back.
///
/// Stopping Nickel inside NickelMenu's start window leaves the menu switched
/// off from the next boot, and with it the owner's way into Cobalt (see
/// `kobo_hal::nickel_menu`). Polled rather than slept in one go, so a session
/// started a few seconds into the window goes ahead the moment the rename
/// lands instead of waiting out the whole bound.
fn wait_for_nickel_menu(reader_pid: i32) {
    use kobo_hal::nickel_menu::{process_age, state_in, wait_before_stopping, PLUGIN_DIRECTORY};
    let plugins = Path::new(PLUGIN_DIRECTORY);
    let mut announced = false;
    loop {
        let state = state_in(plugins);
        let Some(age) = process_age(reader_pid) else {
            return;
        };
        let Some(remaining) = wait_before_stopping(state, age) else {
            return;
        };
        if !announced {
            trace(&format!(
                "launch: NickelMenu is still starting; waiting up to {} s before stopping the reader",
                remaining.as_secs()
            ));
            announced = true;
        }
        thread::sleep(remaining.min(Duration::from_millis(500)));
    }
}

/// Stays until NickelMenu in the restarted reader has closed its start window.
///
/// Nothing is changed here; the session only does not end while the menu is
/// still exposed, so nothing that follows it can catch the window open. It
/// gives up at the window's bound, and a menu that has not closed by then is
/// NickelMenu's own decision, which Cobalt leaves alone.
fn wait_for_menu_window(menu: Option<&kobo_hal::nickel_menu::Witness>, reader_pid: i32) {
    use kobo_hal::nickel_menu::{process_age, PLUGIN_DIRECTORY, WINDOW};
    let Some(menu) = menu else {
        return;
    };
    let plugins = Path::new(PLUGIN_DIRECTORY);
    loop {
        if menu.closed(plugins) {
            return;
        }
        match process_age(reader_pid) {
            Some(age) if age < WINDOW => thread::sleep(Duration::from_millis(500)),
            _ => {
                trace("NickelMenu did not close its start window in the restarted reader; left as it is");
                return;
            }
        }
    }
}

/// Runs `application` on the panel until it asks to leave, is left alone for
/// `limits.idle`, or reaches `limits.ceiling`.
///
/// Deliberately one function. Every step here takes something away from the
/// device and has to give it back in the exact reverse order, and that
/// argument is only checkable when the whole sequence is on one screen.
///
/// # Errors
///
/// Returns an error describing what failed and, always, what state the device
/// was left in.
#[allow(clippy::too_many_lines)]
pub fn present(
    application: &Path,
    limits: Limits,
    wifi_trace: &mut TraceClient,
) -> Result<String, String> {
    let limits = Limits {
        idle: limits.idle.min(MAX_SESSION),
        ceiling: limits.ceiling.min(MAX_SESSION),
    };

    // Checked here, before anything is taken over. Stopping the reader costs
    // the owner half a minute and the network connection, so discovering only
    // afterwards that there was nothing to run is the worst possible order.
    // This is the likeliest failure of all: `/tmp` is a tmpfs, so every staged
    // application disappears on a reboot.
    let launch_started = Instant::now();
    preflight(application)?;
    // The launcher's first question is which applications are installed, and
    // its first screen waits for the answer. Stopping the reader and putting
    // up the opening picture take longer than finding it out does, so it is
    // found out beside them, and the launcher is answered from what that left
    // in memory.
    thread::spawn(|| crate::app_store::installed(Path::new(COBALT_ROOT)));
    // Browse or Cobalt may have been removed by a computer since last time.
    crate::finish_removal(Path::new(COBALT_ROOT));
    // Before the launcher asks whether to welcome a new owner.
    crate::earlier_owner::settle(Path::new(COBALT_ROOT));

    // Owner-installed trust roots, before the first request could build the
    // TLS configuration without them. Zero on almost every reader.
    let trusted = kobo_net::trust_owner_roots_from_dir(Path::new(TRUST));
    if trusted > 0 {
        trace(&format!("trust: {trusted} owner root(s) installed"));
    }

    // A pulse every couple of seconds, so a trace that simply stops tells us
    // the device died at that instant rather than merely that nothing was
    // happening. The thread is deliberately never joined: the process exits at
    // the end of the session and takes it with it, and a heartbeat that stopped
    // early because of a tidy shutdown would be a heartbeat that lies.
    if blackbox::recording() {
        thread::spawn(|| loop {
            thread::sleep(Duration::from_secs(2));
            trace("alive");
        });
    }

    // Everything that can fail happens before the reader is stopped.
    let reader = Reader::find().map_err(|error| error.to_string())?;
    wait_for_nickel_menu(reader.pid());
    // Taken now, while the menu that started this session is known to work,
    // so the end of the session can undo its own interruption of NickelMenu
    // and nothing else. See `kobo_hal::nickel_menu::Witness`.
    let menu =
        kobo_hal::nickel_menu::Witness::take(Path::new(kobo_hal::nickel_menu::PLUGIN_DIRECTORY));
    let network = kobo_hal::network::Connection::capture();
    let state = PathBuf::from(format!("/tmp/kobo-session-{}", std::process::id()));
    #[allow(unused_mut)] // Windows has no mode bits to set.
    let mut state_builder = fs::DirBuilder::new();
    #[cfg(unix)]
    state_builder.mode(0o700);
    state_builder
        .create(&state)
        .map_err(|error| format!("create private reader session: {error}"))?;
    reader
        .save(&state)
        .map_err(|error| format!("save reader description: {error}"))?;

    // Recorded and guarded before the display is opened, because opening it
    // is the first step that can wedge the panel: from here on a crash or a
    // kill restarts the stock reader with its light as the owner left it.
    // The profile is not known yet, so the light is recorded by the plain
    // rule every measured reader uses; a profile that steers it elsewhere
    // records that control as well, below.
    let plain_light = kobo_hal::frontlight::Frontlight::open();
    if let Some(light) = &plain_light {
        light
            .save_recovery(&state)
            .map_err(|error| format!("save original front light before takeover: {error}"))?;
    }
    let watchdog = Arc::new(
        Watchdog::arm(&state, WATCHDOG_CHECK).map_err(|error| format!("arm watchdog: {error}"))?,
    );

    // A reader outside the profile table gets a profile derived from its own
    // probe rather than a refusal. The transform below is the one field that
    // cannot be derived, and `Direct` is only a starting point: such a reader
    // is asked to tap two dots before its first real screen, and from then on
    // its own calibration is used. A calibration from an earlier launch is
    // adopted here, before the touch panel is taken, so the session never
    // maps a tap through the starting point at all.
    let (display, standing) = DisplaySession::open_including_untested(
        Some(OWNER_UNLOCK_PHRASE),
        kobo_profile::TouchTransform::Direct,
    )
    .map_err(|error| format!("open display: {error}"))?;
    if standing == kobo_profile::Standing::Unmeasured {
        if let Some(mapping) =
            crate::touch_calibration::stored(Path::new(COBALT_ROOT), display.snapshot())
        {
            display
                .adopt_touch_calibration(mapping)
                .map_err(|error| format!("adopt the stored touch calibration: {error}"))?;
            trace(&format!("touch: using the stored calibration {mapping:?}"));
        }
    }
    let profile = display.profile();
    crate::remember_device_profile(profile)?;

    // Opened once the profile is known, because the profile says which
    // control is the brightness. Every measured reader keeps the control it
    // was tested with, and only a provisional i.MX reader is steered to
    // `mxc_msp430.0`; that control is recorded too before anything writes it.
    let frontlight = kobo_hal::frontlight::Frontlight::open_for(profile);
    if let Some(light) = &frontlight {
        if !plain_light
            .as_ref()
            .is_some_and(|plain| plain.same_control(light))
        {
            light
                .save_profile_recovery(&state)
                .map_err(|error| format!("save original front light before takeover: {error}"))?;
        }
    }
    drop(plain_light);

    let geometry = display.geometry();
    let whole_screen = Rect {
        x: 0,
        y: 0,
        width: geometry.width,
        height: geometry.height,
    };
    // The stock reader's screen, to put back at the end. A reader that ends
    // by restarting never shows it again, and every one supported today does,
    // so there it is read once, a row of it, to know the panel can be read at
    // all before it is taken over, and not kept: it is six to ten megabytes
    // for as long as Cobalt is open.
    let restarts = profile.hand_back == kobo_profile::HandBack::Reboot;
    let backup = display
        .capture(if restarts {
            Rect {
                height: 1,
                ..whole_screen
            }
        } else {
            whole_screen
        })
        .map_err(|error| format!("snapshot the screen: {error}"))?;

    let touch_path = display
        .snapshot()
        .touch
        .as_ref()
        .map(|t| t.path.clone())
        .ok_or_else(|| "touch probe was unavailable".to_owned())?;

    let framebuffer = display
        .snapshot()
        .framebuffer
        .as_ref()
        .ok_or_else(|| "framebuffer probe was unavailable".to_owned())?;
    // Resolved rather than assumed: the transform that places every tap is
    // only correct at the orientation it was measured at, so a reader held the
    // other way up has to refuse the session rather than mislocate touches.
    let pose = kobo_profile::PanelPose::resolve(profile, framebuffer)
        .map_err(|error| format!("take the touch panel: {error}"))?;
    let mut touch = TouchSession::acquire(Path::new(&touch_path), pose)
        .map_err(|error| format!("take the touch panel: {error}"))?;

    // Without this the device reboots itself partway through the session, so a
    // refusal here is fatal and the reader is left running.
    let suspended = Suspended::suspend(reader.environment("DBUS_SESSION_BUS_ADDRESS"))
        .map_err(|error| format!("suspend the freeze watchdog: {error}"))?;

    // The SoC's own counter gets the same treatment, and for the same span. It
    // is fed by a kernel thread every 28 seconds against a 31 second timeout,
    // and stopping and restarting the reader is the heaviest thing this device
    // ever does. Those three seconds are the entire margin, and a session
    // spends them: with the counter armed a session ended in a cold boot around
    // ten seconds after the panel went back, and with it slack the same session
    // ran through and kept going. `soc_watchdog` carries the measurements.
    //
    // A device that lacks the node is not a failure, so this only refuses when
    // the node is there and will not answer.
    let slack = SocWatchdog::default()
        .slacken()
        .map_err(|error| format!("slacken the hardware watchdog: {error}"))?;

    // The point of no return.
    trace("stopping the reader");
    wifi_trace.checkpoint(WifiTraceEvent::PreStop);
    reader
        .stop(STOP_GRACE)
        .map_err(|error| format!("stop the reader: {error}"))?;
    wifi_trace.checkpoint(WifiTraceEvent::NickelStopped);
    // The firmware goes on reporting hardware events to the reader that was
    // just stopped. Read and dropped from here until it is started again.
    let status_drain = kobo_hal::reader::StatusDrain::start();
    if status_drain.is_none() {
        trace("the firmware's hardware reports are not being read");
    }
    trace(&format!(
        "launch: panel takeover after {} ms",
        launch_started.elapsed().as_millis()
    ));
    let mut launch_painter = match show_launch_screen(&display, whole_screen) {
        Ok(painter) => {
            trace(&format!(
                "launch: opening screen painted after {} ms",
                launch_started.elapsed().as_millis()
            ));
            Some(painter)
        }
        Err(error) => {
            trace(&format!("launch screen unavailable: {error}"));
            None
        }
    };
    // The display's exact profile is now retained for every later layout and
    // hit test. Installing a face may fail, but that is not fatal: `kobo-ui`
    // keeps its built-in bitmap, so the worst case is ugly text rather than a
    // dead session.
    let typeface = match kobo_text::install(crate::device_metrics()) {
        Ok(path) => path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        ),
        Err(error) => format!("none ({error})"),
    };
    timeline(&format!(
        "launch: fonts installed after {} ms",
        launch_started.elapsed().as_millis()
    ));
    restore_settings_setup_changed();

    wifi_trace.checkpoint(WifiTraceEvent::RecoveryBegin);

    // Nickel owns Wi-Fi while it runs, but its supplicant and DHCP client are
    // detached processes. Capture them before the handoff and restore exactly
    // those processes if stopping Nickel drops the route. Cobalt never invents
    // a network or starts a daemon that was not already serving the owner.
    if network.was_online() {
        if let Some(wifi) = kobo_hal::wifi::Wifi::open() {
            let reconnected = wifi.set_enabled(true);
            trace(&format!(
                "asked the captured Wi-Fi owner to reconnect: {reconnected:?}"
            ));
        }
    }
    // Recovery runs beside the session rather than in front of it. On a reader
    // that was online and stayed online, deciding that nothing dropped means
    // watching the link for twelve seconds, and the launcher used to wait out
    // every one of them behind the splash. Nothing on the way to the first
    // screen needs the network. The radio controls refuse with Busy until the
    // outcome is known, so the radio still has one owner at a time, and the
    // thread is joined before teardown, which is where the radio goes back.
    let network = Arc::new(network);
    let network_settled = Arc::new(AtomicBool::new(false));
    let recovery = NetworkRecovery::start(&network, &network_settled, wifi_trace, launch_started);

    // One reader thread on the touch descriptor for the whole panel session,
    // started here rather than per application.
    let taps = TouchSink(Arc::default(), touch.quiescence());
    pump_touch(&mut touch, &taps);

    // The buttons and the orientation channel, on hardware that has them.
    // Absence is not a failure: not every supported device has page keys,
    // and a session without buttons is the state every session was in
    // before this existed.
    let mut buttons =
        gpio::discover_buttons_path().and_then(|path| match GpioSession::acquire(&path) {
            Ok(session) => Some(session),
            Err(error) => {
                trace(&format!("buttons unavailable: {error}"));
                None
            }
        });
    if let Some(session) = buttons.as_mut() {
        pump_gpio(session, &taps);
    }

    // Readers on the BD71828 PMIC (the T302, and per `cover.rs` the Clara BW)
    // report KEY_POWER on a separate `bd71828-pwrkey` node, while gpio-keys
    // carries the cover signal and no power key. Listening only there makes
    // the physical button appear dead during a Cobalt session. The node is
    // opened whenever it exists and gpio-keys does not already report the
    // power key, so no reader can receive one press twice.
    let mut power_key = None;
    if !gpio::buttons_report_power() {
        if let Some(path) = gpio::discover_power_path() {
            match GpioSession::acquire_power(&path) {
                Ok(session) => power_key = Some(session),
                Err(error) => trace(&format!("power key unavailable: {error}")),
            }
        }
    }
    if let Some(session) = power_key.as_mut() {
        pump_gpio(session, &taps);
    }

    // A keyboard is watched for from the start of the session rather than
    // when an application asks, because the runtime's own text fields take
    // its keys too, and because one can connect at any moment afterwards.
    pump_keys(&taps);

    // Which page key means "forward" depends on how the reader is held. At
    // the profile's reference pose (buttons on the right, on the Libra 2)
    // key 194 pages forward and 193 pages back, read off the hardware: with
    // the buttons on the right the upper key is 193 and goes back, the lower
    // key is 194 and goes forward.
    //
    // The behaviour was checked the same way: a session paged as expected in
    // both portrait poses, and a half turn mid-session inverted it correctly
    // with no restart. Pose resolution has already refused anything but the
    // two portrait poses.
    let forward_is_194 = pose.rotation() % 4 == profile.reference_rotation % 4;

    // A reader nobody has measured is asked to tap two dots before anything
    // else is drawn, so that the consent notice after it, and every screen
    // after that, can be answered with a tap that lands where it was aimed.
    // Without a calibration the session ends here and the reader goes back:
    // a session whose taps land in the wrong place is worse than none.
    let calibrated = if standing == kobo_profile::Standing::Unmeasured
        && !matches!(
            display.profile().touch_transform,
            kobo_profile::TouchTransform::Calibrated(_)
        ) {
        launch_painter = None;
        calibrate_touch(&display, &taps, &touch, whole_screen, framebuffer)
    } else {
        true
    };
    let profile = display.profile();

    // Asked here rather than earlier because asking needs the panel and the
    // touch reader, and both are only up once the stock reader has let go.
    // Declining therefore still costs a stop and a start of the reader, which
    // is the price of being able to ask at all on hardware whose only output
    // is the screen the question is about.
    let firmware = display
        .snapshot()
        .identity
        .firmware_version
        .clone()
        .unwrap_or_default();
    let consented = calibrated
        && match crate::consent::notice(standing, profile, &firmware) {
            Some(_)
                if crate::consent::already_accepted(Path::new(COBALT_ROOT), profile, &firmware) =>
            {
                true
            }
            Some(notice) => {
                // The question replaces the splash on the panel, so a painter that
                // remembers the splash would plan the launcher against a picture
                // that is no longer there.
                launch_painter = None;
                match ask_consent(&display, &taps, whole_screen, &notice) {
                    crate::consent::Decision::Accepted => {
                        if let Err(error) = crate::consent::record(
                            Path::new(COBALT_ROOT),
                            profile,
                            &firmware,
                            env!("CARGO_PKG_VERSION"),
                        ) {
                            // The session still runs. Failing to remember the
                            // answer costs one more question next time, which is a
                            // far smaller wrong than refusing an owner who just
                            // said yes.
                            trace(&format!("could not record the acceptance: {error}"));
                        }
                        true
                    }
                    crate::consent::Decision::Declined => false,
                }
            }
            None => true,
        };

    // Held out here rather than in the session, so that teardown can stop a
    // sync still running while the watchdog is fed and the radio is still up.
    let mut sync_windows = SyncWindows::default();
    let mut tailscale = TailscaleService::default();
    // Out here for the same reason: whatever ends the session, the printer
    // leaves the network on the way out rather than going quiet on it.
    let mut print_service = printer_service();
    let application_outcome = if consented {
        host_applications(
            application,
            &display,
            whole_screen,
            &taps,
            limits,
            forward_is_194,
            &watchdog,
            frontlight,
            &network_settled,
            launch_painter,
            launch_started,
            &mut sync_windows,
            &mut tailscale,
            &mut print_service,
        )
    } else {
        // Not an error. The owner was asked and answered, and everything below
        // this point puts the reader back exactly as it does after a session
        // that ran for an hour.
        Ok("the owner declined to run on untested hardware".to_owned())
    };
    // No panel work may outlive Cobalt's ownership of the display. This is an
    // explicit lifecycle fence rather than a timing assumption: the stock
    // reader can start drawing as soon as the session gives the descriptor
    // back.
    let panel_idle = display
        .finish_pending()
        .map_err(|error| format!("finish panel updates before handoff: {error}"));
    let outcome = match (application_outcome, panel_idle) {
        (Ok(summary), Ok(_)) => Ok(summary),
        (Err(error), _) | (_, Err(error)) => Err(error),
    };
    // Why it ended goes in the log that outlives it, before anything that
    // follows can go wrong: the reader restarts next, and a report of a
    // reader that restarted by itself starts with this line.
    match &outcome {
        Ok(summary) => say(&format!("the session ended: {summary}")),
        Err(error) => say(&format!("the session ended on an error: {error}")),
    }
    say("session finished, handing the panel back");

    // Teardown takes minutes in the worst case (the reader is given forty-five
    // seconds to come back, the network thirty, and the freeze watchdog ninety
    // more) and none of that runs the loop that normally reports progress.
    // Without this the recovery watchdog would conclude the runtime had died
    // and restart a reader that is already starting.
    let teardown = KeepBeating::start(&watchdog);
    // Before the radio is released and before the reader starts: a sync left
    // running would write to the card the reader is about to scan, on a core
    // it needs to start, through a radio that is about to go.
    sync_windows.finish();
    // And before the stock reader restarts the radio's supplicant: a tunnel
    // still up through that would be left holding routes for an interface
    // that is about to go, and a daemon nobody is watching.
    tailscale.finish();
    // A session closed within seconds of opening can still be inside the
    // recovery's settle window, so this may wait. It waits beating, and it has
    // to: the radio cannot be handed back while it is still being restored.
    let session_network = recovery.finish();
    let captured_supplicant_release_failed = if profile.reap_nickel_supplicant {
        trace("stopping the captured leftover supplicant before the reader returns");
        if let Err(error) =
            network.release_captured(kobo_hal::network::SUPPLICANT_EXECUTABLE, STOP_GRACE)
        {
            trace(&format!("the leftover supplicant would not stop: {error}"));
            true
        } else {
            false
        }
    } else {
        false
    };
    // A recovery that never reported is treated like one that failed to stop:
    // nobody can say which daemons it left running, so the reader is rebooted
    // rather than started on top of them.
    let network_start_uncertain = session_network.as_ref().is_none_or(|session_network| {
        !session_network.start_errors().is_empty()
            || !session_network.uncertain_executables().is_empty()
    });
    let network_release_failed = match session_network.map(|session| session.release(STOP_GRACE)) {
        Some(Ok(())) => false,
        Some(Err(errors)) => {
            trace(&format!(
                "session network would not stop cleanly: {errors:?}"
            ));
            true
        }
        None => {
            trace("network recovery ended without an outcome");
            true
        }
    };
    // Asked once, before the panel is given up, because the answer decides
    // whether the owner is owed an explanation and the display is gone by the
    // time the reboot itself is requested.
    let bluetooth_reboot = kobo_hal::bluetooth::requires_reboot_after_use();
    let reboot_reason = if bluetooth_reboot {
        Some("Bluetooth used the shared MediaTek radio")
    } else if network_start_uncertain
        || network_release_failed
        || captured_supplicant_release_failed
    {
        Some("Wi-Fi ownership could not be handed back safely")
    } else if profile.hand_back == kobo_profile::HandBack::Reboot {
        // Starting Nickel again can reset the device seconds later, inside
        // NickelMenu's start window, and the reader comes back with no menu.
        // See `DeviceProfile::hand_back`.
        Some("starting Nickel twice in one boot can reset this reader")
    } else {
        None
    };
    // A session ended by an empty battery does not go back to the stock
    // reader. It powers off on a screen that says why, which E Ink keeps with
    // the power gone. Starting the stock reader here would spend the last of
    // the battery on its start, and a restart, which is how the Clara BW
    // hands back, would come up into a battery that may not last the boot.
    // The empty battery screen is already up: the session drew it as it
    // ended, so the owner saw why the moment the applications closed rather
    // than after the radios were let go.
    if BATTERY_EMPTY.load(AtomicOrdering::Acquire) {
        let _ignored = touch.release();
        drop(touch);
        drop(display);
        watchdog.disarm();
        drop(teardown);
        let _ignored = fs::remove_dir_all(&state);
        let summary = outcome.unwrap_or_else(|error| format!("application ended: {error}"));
        return match power_off_for_battery(&SystemPower) {
            Ok(()) => Ok(format!(
                "{summary}; typeface {typeface}; the battery was empty, so the reader was powered off"
            )),
            // The stock reader has its own empty battery screen and its own
            // shutdown, so a reader that would not power off from here is
            // given to it the way the Clara BW's always is.
            Err(error) => {
                trace(&format!(
                    "the reader would not power off ({error}); requesting a clean reboot"
                ));
                request_clean_reboot(menu.as_ref()).map(|()| {
                    format!(
                        "{summary}; typeface {typeface}; the battery was empty and the reader would not power off ({error}), so a clean reboot was requested"
                    )
                })
            }
        };
    }
    let rebooting = reboot_reason.is_some();
    let mut announced = false;
    if rebooting {
        match announce_reboot(&display, whole_screen) {
            Ok(()) => announced = true,
            // Not fatal. Failing to explain the reboot is worse than not
            // rebooting, but it is not a reason to leave the radio broken.
            Err(error) => trace(&format!("could not show the restart notice: {error}")),
        }
    }
    // Reverse order, on every path but one. A reader about to restart keeps
    // the notice up until the restart takes the panel. The stock reader's
    // screen used to be put back first, and what the owner saw was the
    // notice, then the Kobo screen they had left, dead to the touch for the
    // seconds the restart took to begin, then the restart: two steps where
    // there is one, and the middle one looked like a reader that had come
    // back and hung. The saved screen still goes back where no restart
    // follows. Where the notice could not be drawn, the panel is refusing
    // writes and is left as it is until the restart clears it.
    let restored = if announced || restarts {
        Ok(())
    } else {
        restore_screen(&display, &backup, whole_screen)
    };
    let _ignored = touch.release();
    // The panel and the touch descriptor are given up *before* the reader is
    // started, not after it. Holding the display open while the reader brings
    // the EPD controller back up leaves two owners of one piece of hardware.
    //
    // This ordering was originally credited with fixing a reset that happened
    // about thirty seconds later. That credit was misplaced: the reset was the
    // SoC watchdog, it happens with no display session open at all, and it is
    // handled by `slack` above. The ordering stays because two owners of one
    // controller is wrong on its own terms, not because it fixes that.
    drop(touch);
    drop(display);
    // The Clara BW's MediaTek Bluetooth driver cannot be initialised twice in
    // one boot. If Cobalt changed or scanned that stack, starting Nickel here
    // can panic the kernel inside wlan_drv_gen4m. A normal, synced reboot is
    // the only proven hand-back: it returns directly to the stock reader with
    // a pristine shared Wi-Fi/Bluetooth driver state.
    if rebooting {
        let detail = reboot_reason.expect("reboot reason");
        trace(&format!(
            "{detail}; rebooting cleanly instead of restarting the reader"
        ));
        println!("shared hardware needs a clean handoff; rebooting back to the reader");
        watchdog.disarm();
        drop(teardown);
        let _ignored = fs::remove_dir_all(&state);
        let summary = outcome.unwrap_or_else(|error| format!("application ended: {error}"));
        return request_clean_reboot(menu.as_ref()).map(|()| {
            format!(
                "{summary}; typeface {typeface}; {detail}, so a clean reboot was requested before returning to the stock reader"
            )
        });
    }
    // Nickel launches its radio daemons detached, so stopping the reader never
    // took them down and they have been running for the whole session. A
    // restarted Nickel launches its own on top of them, the two fight over one
    // piece of hardware, and the radio stays down until a reboot. On the
    // profiles that name one, the leftovers are stopped here, after the panel
    // is given up and before the reader returns, so the new Nickel comes up
    // alone. This is a reap, not radio configuration: the interface, the
    // association and the choice to reconnect stay Nickel's.
    //
    // Every one of them goes, not the first: a reader that has handed the
    // panel back several times has one leftover per session, and stopping only
    // one leaves the collision in place. Timing is the whole of it on the
    // MediaTek parts, where the leftover is killable now and, once the new
    // Nickel has started its own and that one has wedged trying to open a
    // device node this one still holds, is not killable at all.
    //
    // Nothing here is fatal. A daemon that is absent or will not die leaves
    // the owner exactly where every session left them before this existed:
    // reconnecting by hand or rebooting.
    reap_leftover_radio_daemons(profile.leftover_radio_daemons);
    trace("panel and touch released, restarting the reader");
    println!("panel released, restarting the reader");
    wifi_trace.checkpoint(WifiTraceEvent::NickelStartRequested);
    // Started only if nothing else has started one. A reader that is already
    // running came up while this session still owned the panel, and starting
    // another beside it leaves two readers drawing on one screen. Neither can
    // then be singled out to stop, so the next launch refuses too and only a
    // reboot separates them. A reboot now is the same outcome, taken before
    // the second reader rather than after it.
    if let Some(running) = reader_already_back() {
        trace(&format!(
            "{running} before this session handed back; requesting a clean reboot instead of starting another"
        ));
        watchdog.disarm();
        drop(teardown);
        let _ignored = fs::remove_dir_all(&state);
        let summary = outcome.unwrap_or_else(|error| format!("application ended: {error}"));
        return request_clean_reboot(menu.as_ref()).map(|()| {
            format!(
                "{summary}; typeface {typeface}; {running}, so a clean reboot was requested rather than a second reader"
            )
        });
    }
    // The pipe is the reader's own again before it starts.
    drop(status_drain);
    let restarted = match reader.start(START_GRACE) {
        Ok(pid) => pid,
        Err(error) => {
            trace(&format!(
                "the reader did not restart ({error}); requesting a clean reboot"
            ));
            watchdog.disarm();
            drop(teardown);
            let _ignored = fs::remove_dir_all(&state);
            let summary = outcome.unwrap_or_else(|error| format!("application ended: {error}"));
            // No witness here: the reader may have loaded NickelMenu and then
            // failed, and nothing shows that this start was a healthy one, so
            // NickelMenu's own failsafe is left to decide.
            return request_clean_reboot(None).map(|()| {
                format!(
                    "{summary}; typeface {typeface}; the reader did not restart ({error}), so a clean reboot was requested"
                )
            });
        }
    };
    // Checked again now that it is up. The check above and the start are two
    // steps, and a reader that something else started between them is only
    // visible afterwards, as a second process beside the one just started.
    // Two readers cannot be stopped one at a time, so the reboot is taken
    // here rather than left for the owner to find.
    if let Err(ReaderError::Ambiguous(pids)) = Reader::find() {
        trace(&format!(
            "several readers are running after the restart ({pids:?}); requesting a clean reboot"
        ));
        watchdog.disarm();
        drop(teardown);
        let _ignored = fs::remove_dir_all(&state);
        let summary = outcome.unwrap_or_else(|error| format!("application ended: {error}"));
        return request_clean_reboot(menu.as_ref()).map(|()| {
            format!(
                "{summary}; typeface {typeface}; several readers were running after the restart ({pids:?}), so a clean reboot was requested"
            )
        });
    }
    wifi_trace.checkpoint(WifiTraceEvent::NickelPidObserved);
    // Any daemon Cobalt started for the session was stopped by exact captured
    // identity above. A stop or capture uncertainty takes the clean-reboot
    // path, so Nickel is never started on top of an unproven network owner.
    trace("reader restart returned, waiting for it to feed the freeze watchdog");
    println!("waiting for the reader to feed the freeze watchdog");
    wifi_trace.checkpoint(WifiTraceEvent::NickelRecoveryBegin);
    let reader_wifi =
        restore_reader_wifi(network.was_online(), Duration::from_secs(45), wifi_trace);
    if !reader_wifi {
        trace("the reader did not complete Wi-Fi association; requesting a clean reboot");
        watchdog.disarm();
        drop(teardown);
        let _ignored = fs::remove_dir_all(&state);
        let summary = outcome.unwrap_or_else(|error| format!("application ended: {error}"));
        return request_clean_reboot(menu.as_ref()).map(|()| {
            format!(
                "{summary}; typeface {typeface}; the reader did not reclaim Wi-Fi, so a clean reboot was requested"
            )
        });
    }
    // Resumed only once the reader is feeding it again. Resuming the moment
    // the process exists lights a ten second fuse that a still-starting reader
    // cannot feed, which is what rebooted the device at the end of a session.
    let resumed = suspended.resume_once_fed(WATCHDOG_HANDBACK);
    // Armed again only now. The reader has been given the panel back and has
    // proved it is feeding the freeze watchdog, which is the best evidence
    // available that it is far enough along to survive being timed. Dropping
    // this guard would arm it too, on any early return or panic above.
    let rearmed = slack.rearm();
    wait_for_menu_window(menu.as_ref(), restarted);
    watchdog.disarm();
    drop(teardown);
    let _ignored = fs::remove_dir_all(&state);

    let reader_state = match resumed {
        Ok(after) => {
            format!("the reader is running again as pid {restarted}, and the freeze watchdog was resumed {after}")
        }
        Err(error) => format!(
            "the reader is running again as pid {restarted}, but the freeze watchdog could not be resumed ({error}); it returns on the next reboot"
        ),
    };
    let reader_state =
        format!("{reader_state}; the Wi-Fi connection is the reader's own again, so reconnect from its network screen if it does not return by itself");
    // Worth saying out loud rather than swallowing. The device is running
    // without its hardware watchdog until it is rebooted, which is a real loss
    // even though the kernel arms it again on the next boot.
    let reader_state = match rearmed {
        Ok(()) => reader_state,
        Err(error) => format!(
            "{reader_state}; the hardware watchdog could not be armed again ({error}), so it stays slack until the next reboot"
        ),
    };
    match (outcome, restored) {
        (Ok(summary), Ok(())) => Ok(format!("{summary}; typeface {typeface}; {reader_state}")),
        (Ok(summary), Err(error)) => Ok(format!(
            "{summary}; typeface {typeface}; the screen could not be restored ({error}), but {reader_state} and repaints its own screen"
        )),
        (Err(error), _) => Err(format!("{error}; {reader_state}")),
    }
}

fn restore_reader_wifi(was_online: bool, within: Duration, wifi_trace: &mut TraceClient) -> bool {
    if !was_online {
        wifi_trace.checkpoint(WifiTraceEvent::Current94GateAccepted);
        return true;
    }
    let deadline = Instant::now() + within;
    let mut retry_at = Instant::now();
    let mut healthy_since = None;
    loop {
        if let Some(wifi) = kobo_hal::wifi::Wifi::open() {
            let associated = wifi.associated().unwrap_or(false);
            let healthy = associated && kobo_hal::network::online();
            if healthy {
                let first_success = healthy_since.is_none();
                let since = healthy_since.get_or_insert_with(Instant::now);
                if first_success {
                    wifi_trace.checkpoint(WifiTraceEvent::NickelRecoveryFirstSuccess);
                }
                if since.elapsed() >= Duration::from_secs(10) {
                    wifi_trace.checkpoint(WifiTraceEvent::Current94GateAccepted);
                    return true;
                }
            } else {
                healthy_since = None;
                if !associated && Instant::now() >= retry_at {
                    if let Err(error) = wifi.recover_association() {
                        trace(&format!(
                            "the reader Wi-Fi recovery sequence was not accepted: {error:?}"
                        ));
                    }
                    retry_at = Instant::now() + Duration::from_secs(5);
                }
            }
        } else {
            healthy_since = None;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// Syncs user storage and requests the firmware's ordinary reboot path.
///
/// A reboot seconds after this session started the reader again lands inside
/// NickelMenu's start window, and the reader would come back with its menu
/// switched off. The witnessed library's name is put back first, which is
/// only ever the rename NickelMenu itself was about to make.
pub fn request_clean_reboot(menu: Option<&kobo_hal::nickel_menu::Witness>) -> Result<(), String> {
    if let Some(menu) = menu {
        let plugins = Path::new(kobo_hal::nickel_menu::PLUGIN_DIRECTORY);
        if menu.restore(plugins) == kobo_hal::nickel_menu::Restored::PutBack {
            trace(
                "NickelMenu was still starting; its library's name was put back before the reboot",
            );
        }
    }
    let sync = Command::new("sync")
        .status()
        .map_err(|error| format!("start sync before Bluetooth reboot: {error}"))?;
    if !sync.success() {
        return Err("sync failed before Bluetooth reboot; power-cycle the reader".to_owned());
    }
    for tool in ["/sbin/reboot", "/bin/reboot", "/usr/sbin/reboot"] {
        if Path::new(tool).is_file() {
            return Command::new(tool)
                .status()
                .map_err(|error| format!("request reboot with {tool}: {error}"))
                .and_then(|status| {
                    status
                        .success()
                        .then_some(())
                        .ok_or_else(|| format!("{tool} refused the reboot; power-cycle the reader"))
                });
        }
    }
    Err("the firmware has no reboot command; power-cycle the reader".to_owned())
}

/// Renders a duration the way the summary should read it.
///
/// Dividing by sixty reported a forty-five second session as a "0 minute"
/// limit, which reads as a bug in the session rather than a short one.
fn describe(limit: Duration) -> String {
    let seconds = limit.as_secs();
    if seconds < 60 {
        return format!("{seconds} second");
    }
    let minutes = seconds / 60;
    match seconds % 60 {
        0 => format!("{minutes} minute"),
        rest => format!("{minutes} minute {rest} second"),
    }
}

/// A length of time as a sentence says it: "50 seconds", "1 minute",
/// "2 hours 5 minutes". [`describe`] is the other form, the one that goes in
/// front of a noun ("the 60 minute session limit"), and read as a length on
/// its own it said "slept in place for 50 second".
fn how_long(span: Duration) -> String {
    let counted = |count: u64, unit: &str| {
        if count == 1 {
            format!("1 {unit}")
        } else {
            format!("{count} {unit}s")
        }
    };
    let seconds = span.as_secs();
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => counted(rest, "second"),
        (0, _) if rest == 0 => counted(minutes, "minute"),
        (0, _) => format!("{} {}", counted(minutes, "minute"), counted(rest, "second")),
        (_, 0) => counted(hours, "hour"),
        _ => format!("{} {}", counted(hours, "hour"), counted(minutes, "minute")),
    }
}

/// The same open wordmark as Home. Each eight-unit stroke is one millimetre
/// across, so a wider panel gives it more paper rather than heavier type.
/// Return the space for the dots with the frame they will be drawn on.
fn launch_surface(
    whole_screen: Rect,
    pixels_per_inch: i32,
    colour_panel: bool,
) -> (Surface, kobo_ui::Rect) {
    use kobo_ui::{logo, tone, Accent, Paint};

    let mut surface = Surface::new(
        usize::try_from(whole_screen.width).unwrap_or(0),
        usize::try_from(whole_screen.height).unwrap_or(0),
    );
    let width = i32::try_from(whole_screen.width).unwrap_or(i32::MAX);
    let height = i32::try_from(whole_screen.height).unwrap_or(i32::MAX);
    let stroke = ((pixels_per_inch + 12) / 25).max(1);
    // Snap both edges of every fill to the same grid. On Kaleido, each
    // two-by-two group shares its colour, including around the small "27".
    let grid = if colour_panel { 2 } else { 1 };
    let scale = |units: i32| (units * stroke + 4 * grid) / (8 * grid) * grid;
    let align = |pixel: i32| pixel / grid * grid;
    // The SVG has 16 units of padding after the final t.
    let left = align((width - scale(logo::SIZE.0 - 16)) / 2);
    let mark_height = scale(logo::SIZE.1);
    let top = align((height - mark_height + 1) / 2 - mark_height / 4);
    let ink = if colour_panel {
        Paint::Colour(Accent::Cobalt.shades().strong)
    } else {
        Paint::Grey(tone::INK)
    };
    for &(x, y, w, h, solid) in logo::SQUARES {
        let rect = kobo_ui::Rect {
            x: left + scale(x),
            y: top + scale(y),
            width: scale(x + w) - scale(x),
            height: scale(y + h) - scale(y),
        };
        surface.fill_rect_paint(rect, if solid { ink } else { Paint::Grey(tone::PAPER) });
    }
    let dots = kobo_ui::Rect {
        x: 0,
        y: top + mark_height + 5 * stroke,
        width,
        height: stroke * 3 / 2,
    };
    (surface, dots)
}

/// How long the logo stays on its own before the dots appear. Long enough
/// that a start which is already done never shows them, short enough that a
/// slow one is never seen standing still.
const LOADING_DELAY: Duration = Duration::from_millis(400);

/// How long each dot stays black before the next one takes over.
const LOADING_STEP: Duration = Duration::from_millis(500);

/// How long after the dots the version is written at the foot, so it follows
/// them rather than arriving with them.
const LOADING_VERSION_DELAY: Duration = Duration::from_secs(1);
const LAUNCH_VERSION: &str = concat!("Version ", env!("CARGO_PKG_VERSION"));

/// The dots under the logo while the launcher prepares its first screen. See
/// [`kobo_ui::draw_loading`].
///
/// Driven from the session loop rather than a thread of its own: the loop
/// already wakes on time and owns the painter, and a second painter of the
/// panel would have to agree with the first about what is on it.
struct Loading {
    /// The opening screen as it was painted, which the dots are drawn into.
    frame: Surface,
    /// The narrow strip for the dots just below the logo.
    space: kobo_ui::Rect,
    /// When the next step is due.
    next: Instant,
    /// The dot the next step makes black.
    current: usize,
    /// When the version is due, until it has been written.
    version_due: Option<Instant>,
}

impl Loading {
    /// `shown` is when the logo went up, which the first step is timed from.
    fn new(frame: Surface, space: kobo_ui::Rect, shown: Instant) -> Self {
        let first = shown + LOADING_DELAY;
        Self {
            frame,
            space,
            next: first,
            current: 0,
            version_due: Some(first + LOADING_VERSION_DELAY),
        }
    }

    /// Draws the step that is due and sends the panel only what changed.
    fn step(
        &mut self,
        panel: &mut Painter,
        display: &impl Panel,
        whole_screen: Rect,
        now: Instant,
    ) -> Result<(), String> {
        let area = kobo_ui::draw_loading(&mut self.frame, self.space, self.current);
        // Waited for: the dots are drawn into a frame of their own, which the
        // session could not paint a held step from.
        panel.waiting(|panel| panel.paint_feedback(display, whole_screen, &self.frame, area))?;
        if self.version_due.is_some_and(|due| now >= due) {
            self.version_due = None;
            let area = kobo_ui::draw_loading_version(&mut self.frame, LAUNCH_VERSION);
            panel
                .waiting(|panel| panel.paint_feedback(display, whole_screen, &self.frame, area))?;
        }
        self.current = (self.current + 1) % kobo_ui::LOADING_DOTS;
        // From now rather than from the last deadline, so a panel slow to
        // take one step does not have the next ones queued up behind it.
        self.next = Instant::now() + LOADING_STEP;
        Ok(())
    }
}

/// Paints the first Cobalt-owned frame as soon as Nickel releases the panel.
/// Network recovery and application discovery continue behind this screen.
///
/// The painter comes back with the splash recorded in it. Handed on to the
/// session, it lets the launcher's first frame be planned as a change from the
/// splash instead of a second whole-panel flash over a picture the panel is
/// already showing.
fn show_launch_screen(
    display: &DisplaySession,
    whole_screen: Rect,
) -> Result<(Painter, Loading), String> {
    let (surface, space) = launch_surface(
        whole_screen,
        crate::device_metrics().pixels_per_inch,
        display.colour().is_some(),
    );
    let mut painter = Painter::new(surface.width, surface.height);
    painter.paint(display, whole_screen, &surface)?;
    Ok((painter, Loading::new(surface, space, Instant::now())))
}

/// Leave the handoff page on the panel while the reader restarts.
fn announce_reboot(display: &DisplaySession, whole_screen: Rect) -> Result<(), String> {
    let mut surface = Surface::new(
        usize::try_from(whole_screen.width).unwrap_or(0),
        usize::try_from(whole_screen.height).unwrap_or(0),
    );
    kobo_ui::draw_restart(
        &mut surface,
        &crate::device_metrics(),
        appearance_of(display),
    );
    // A fresh planner, so its idea of what is already on the panel is blank and
    // the whole notice is drawn rather than diffed against the session's last
    // frame.
    Painter::new(surface.width, surface.height).paint(display, whole_screen, &surface)?;
    // The panel is given up next, and the notice has to be on it whole by
    // then. Nothing waits beyond that: the notice is read while the reader
    // shuts down, which takes longer than the reading does.
    display
        .finish_pending()
        .map(|_| ())
        .map_err(|error| format!("finish drawing the restart notice: {error}"))
}

/// Draws the screen a reader powers off on when its battery is empty, the
/// same way the restart notice is drawn: a fresh planner, so the whole panel
/// is painted, and waited for, because nothing draws after it and it has to
/// be on the panel whole before the power goes. It stays after that.
fn show_battery_empty(display: &DisplaySession, whole_screen: Rect) -> Result<(), String> {
    // Metrics first, which sets the type to the owner's size, so the layout
    // that decides between one line and two measures what will be drawn.
    let metrics = metrics_for(&Screen::new(0, Vec::new()));
    let screen = kobod::battery::empty_screen(&metrics);
    let mut surface = Surface::new(
        usize::try_from(whole_screen.width).unwrap_or(0),
        usize::try_from(whole_screen.height).unwrap_or(0),
    );
    kobo_ui::render_oriented(
        &screen,
        &metrics,
        &Chrome::with_back(false)
            .with_appearance(appearance_of(display))
            .with_scheme(scheme_now()),
        &(),
        &mut surface,
        None,
        kobo_ui::Orientation::Portrait,
    );
    Painter::new(surface.width, surface.height).paint(display, whole_screen, &surface)?;
    display
        .finish_pending()
        .map(|_| ())
        .map_err(|error| format!("finish drawing the empty battery screen: {error}"))
}

/// The steps of a power off, apart so the order they are taken in can be
/// tried without powering anything off.
trait PowerSteps {
    /// Writes everything cached out to storage.
    fn sync(&self) -> Result<(), String>;
    /// Clears any wake alarm left in the clock, so a reader powered off for
    /// an empty battery is not started again by an alarm set earlier.
    fn clear_wake_alarm(&self);
    /// Asks for a power off, through the system's own shutdown when
    /// `forced` is false and straight to the hardware when it is true.
    fn power_off(&self, forced: bool) -> Result<(), String>;
    /// Waits, for a shutdown that has been asked for to take the process.
    fn wait(&self, span: Duration);
}

/// How long an asked-for shutdown is given to take this process before the
/// power off is forced. The system's own shutdown unmounts the storage and
/// stops every process first, which takes seconds; if this process is still
/// running after this long, nothing is going to stop it.
const POWER_OFF_GRACE: Duration = Duration::from_secs(20);

/// Powers the reader off for an empty battery, and returns only if it did
/// not happen.
///
/// Through the system's own shutdown first, which is how a `MediaTek` reader
/// is powered off by its own software, and which unmounts the storage on the
/// way. A shutdown
/// that does not take this process within [`POWER_OFF_GRACE`], or that cannot
/// be asked for at all, is forced, after a second sync, because an i.MX
/// reader is powered off that way by everything else that runs on one, and a
/// forced power off after a sync loses nothing.
fn power_off_for_battery(steps: &impl PowerSteps) -> Result<(), String> {
    steps.clear_wake_alarm();
    steps.sync()?;
    let asked = steps.power_off(false);
    if asked.is_ok() {
        steps.wait(POWER_OFF_GRACE);
    }
    steps.sync()?;
    steps.power_off(true)?;
    steps.wait(POWER_OFF_GRACE);
    Err(match asked {
        Ok(()) => "the reader was still running after a forced power off".to_owned(),
        Err(error) => format!("{error}, and a forced power off did not take"),
    })
}

/// The real steps, on the reader.
struct SystemPower;

impl PowerSteps for SystemPower {
    fn sync(&self) -> Result<(), String> {
        let sync = Command::new("sync")
            .status()
            .map_err(|error| format!("start sync before powering off: {error}"))?;
        sync.success()
            .then_some(())
            .ok_or_else(|| "sync failed before powering off".to_owned())
    }

    fn clear_wake_alarm(&self) {
        let _ignored = fs::write("/sys/class/rtc/rtc0/wakealarm", "0");
    }

    fn power_off(&self, forced: bool) -> Result<(), String> {
        let tool = ["/sbin/poweroff", "/bin/poweroff", "/usr/sbin/poweroff"]
            .into_iter()
            .find(|tool| Path::new(tool).is_file())
            .ok_or_else(|| "the firmware has no poweroff command".to_owned())?;
        let mut command = Command::new(tool);
        if forced {
            command.arg("-f");
        }
        let status = command
            .status()
            .map_err(|error| format!("request power off with {tool}: {error}"))?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("{tool} refused the power off"))
    }

    fn wait(&self, span: Duration) {
        thread::sleep(span);
    }
}

/// The two answers the consent notice offers.
const CONSENT_ACCEPT: ActionId = ActionId(9001);
const CONSENT_CLOSE: ActionId = ActionId(9002);

/// How long an unanswered notice waits before it gives the reader back.
///
/// An owner who tapped the menu entry and then put the device down should not
/// find a stopped reader an hour later. Declining is the safe answer, so that
/// is what silence becomes.
const CONSENT_PATIENCE: Duration = Duration::from_secs(120);

/// Builds the screen the consent notice is drawn on.
///
/// Separated from the drawing so a test can lay it out and check that both
/// answers are reachable, which is the property that matters and the one that
/// cannot be checked by looking at a device.
fn consent_screen(notice: &crate::consent::Notice) -> Screen {
    // Centred between two fills. There is no bar on this screen to hang it
    // from, and set from the top margin the notice filled the upper half of
    // the panel and left the lower half blank under the buttons.
    let mut nodes = vec![
        kobo_ui::Node::Flex {
            id: kobo_ui::NodeId(1),
        },
        kobo_ui::Node::Heading {
            id: kobo_ui::NodeId(2),
            text: notice.title.clone(),
            level: 1,
        },
    ];
    let mut next = 3;
    for line in &notice.body {
        nodes.push(kobo_ui::Node::Text {
            id: kobo_ui::NodeId(next),
            text: line.clone(),
            links: Vec::new(),
        });
        next += 1;
    }
    nodes.push(kobo_ui::Node::Button {
        id: kobo_ui::NodeId(next),
        action: CONSENT_ACCEPT,
        label: "Accept & Continue".to_owned(),
        state: kobo_ui::ControlState::Enabled,
        emphasis: kobo_ui::Emphasis::Primary,
    });
    next += 1;
    nodes.push(kobo_ui::Node::Button {
        id: kobo_ui::NodeId(next),
        action: CONSENT_CLOSE,
        label: "Close".to_owned(),
        state: kobo_ui::ControlState::Enabled,
        emphasis: kobo_ui::Emphasis::Normal,
    });
    next += 1;
    // Only where the touch mapping is itself a guess. On a reader whose
    // digitiser has been measured this line would be noise, and telling
    // somebody how to work around a problem they do not have reads as a
    // warning that they do.
    if notice.touch_may_be_wrong {
        nodes.push(kobo_ui::Node::Secondary {
            id: kobo_ui::NodeId(next),
            text: "If taps do not work, press the power button to close.".to_owned(),
        });
        next += 1;
    }
    nodes.push(kobo_ui::Node::Flex {
        id: kobo_ui::NodeId(next),
    });
    Screen::new(0, nodes)
}

/// Puts the notice in front of the owner and waits for an answer.
///
/// The panel has to be open to ask, which means the question is drawn on the
/// same hardware it is asking about. There is no way around that: a reader with
/// no measured profile cannot be told anything except by writing to its screen.
/// What it does mean is that the geometry and pixel-format checks have already
/// passed by the time anybody sees this, so the notice itself is evidence that
/// the panel takes a write correctly.
///
/// The power button answers Close. On unmeasured hardware the touch mapping is
/// a guess, and an owner who cannot reach either button with a tap would
/// otherwise have nothing to do but hold the power key until the device died.
fn ask_consent(
    display: &DisplaySession,
    taps: &TouchSink,
    whole_screen: Rect,
    notice: &crate::consent::Notice,
) -> crate::consent::Decision {
    let screen = consent_screen(notice);
    let chrome = Chrome::with_back(false)
        .with_appearance(appearance_of(display))
        .with_scheme(scheme_now());
    let metrics = metrics_for(&screen);
    let mut surface = Surface::new(
        usize::try_from(whole_screen.width).unwrap_or(0),
        usize::try_from(whole_screen.height).unwrap_or(0),
    );
    kobo_ui::render_oriented(
        &screen,
        &metrics,
        &chrome,
        &(),
        &mut surface,
        None,
        kobo_ui::Orientation::Portrait,
    );
    if let Err(error) =
        Painter::new(surface.width, surface.height).paint(display, whole_screen, &surface)
    {
        // Nothing was asked, so nothing may be assumed. A notice that could not
        // be drawn is a notice the owner never saw.
        trace(&format!("could not draw the consent notice: {error}"));
        return crate::consent::Decision::Declined;
    }

    let (sender, events) = mpsc::channel();
    taps.set(Some(sender));
    let layout = screen.layout_shown(&metrics, &chrome);
    let deadline = Instant::now() + CONSENT_PATIENCE;
    let decision = loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            trace("the consent notice went unanswered");
            break crate::consent::Decision::Declined;
        };
        match events.recv_timeout(remaining) {
            Ok(Event::Touch(TouchEvent::Up { x, y }, _)) => {
                let (x, y) = (
                    i32::try_from(x).unwrap_or(-1),
                    i32::try_from(y).unwrap_or(-1),
                );
                match layout.hit_test(x, y) {
                    Some(CONSENT_ACCEPT) => break crate::consent::Decision::Accepted,
                    Some(CONSENT_CLOSE) => break crate::consent::Decision::Declined,
                    _ => {}
                }
            }
            Ok(Event::Gpio(GpioEvent::Button {
                button: gpio::Button::Power,
                pressed: true,
            })) => {
                trace("the consent notice was closed with the power button");
                break crate::consent::Decision::Declined;
            }
            Ok(_) => {}
            Err(_) => {
                // The touch reader is gone, so there is nothing left to answer
                // with. Distinguished from a deliberate refusal because the
                // owner never got to make one.
                trace("the consent notice lost its input before it was answered");
                break crate::consent::Decision::Declined;
            }
        }
    };
    taps.set(None);
    trace(&format!("consent notice answered: {decision:?}"));
    decision
}

/// How many times the two dots are offered before the reader is handed back.
///
/// A tap that misses a dot is common enough to deserve a second chance and a
/// third. Past that, something other than aim is wrong, and an owner left
/// tapping dots forever would reasonably conclude the device had hung.
const CALIBRATION_ATTEMPTS: usize = 3;

/// The radius of a calibration dot, as a fraction of the panel's shorter side.
///
/// Large enough to see at arm's length and to aim at with a fingertip, small
/// enough that where it is leaves no doubt about where to tap.
const CALIBRATION_DOT_DIVISOR: u32 = 36;

/// The screen one calibration dot is drawn on.
///
/// Plain on purpose: one dot, one instruction, and a way out. The words sit
/// in the middle of the panel, well away from both dots, so a tap on either
/// dot cannot be mistaken for a tap on anything else.
fn calibration_surface(
    whole_screen: Rect,
    dot: (u32, u32),
    retrying: bool,
    display_appearance: Appearance,
) -> Surface {
    let mut nodes = vec![
        kobo_ui::Node::Flex {
            id: kobo_ui::NodeId(1),
        },
        kobo_ui::Node::Heading {
            id: kobo_ui::NodeId(2),
            text: "Touch the dot".to_owned(),
            level: 1,
        },
    ];
    if retrying {
        nodes.push(kobo_ui::Node::Text {
            id: kobo_ui::NodeId(3),
            text: "Those taps did not line up. Once more, please.".to_owned(),
            links: Vec::new(),
        });
    }
    nodes.push(kobo_ui::Node::Secondary {
        id: kobo_ui::NodeId(4),
        text: "Press the power button to stop.".to_owned(),
    });
    nodes.push(kobo_ui::Node::Flex {
        id: kobo_ui::NodeId(5),
    });
    let screen = Screen::new(0, nodes);
    let mut surface = Surface::new(
        usize::try_from(whole_screen.width).unwrap_or(0),
        usize::try_from(whole_screen.height).unwrap_or(0),
    );
    kobo_ui::render_oriented(
        &screen,
        &metrics_for(&screen),
        &Chrome::with_back(false)
            .with_appearance(display_appearance)
            .with_scheme(scheme_now()),
        &(),
        &mut surface,
        None,
        kobo_ui::Orientation::Portrait,
    );
    let radius =
        i64::from((whole_screen.width.min(whole_screen.height) / CALIBRATION_DOT_DIVISOR).max(4));
    let (centre_x, centre_y) = (i64::from(dot.0), i64::from(dot.1));
    for dy in -radius..=radius {
        // The widest run of pixels inside the circle on this row.
        let mut half = 0;
        while (half + 1) * (half + 1) + dy * dy <= radius * radius {
            half += 1;
        }
        let row = kobo_ui::Rect {
            x: i32::try_from(centre_x - half).unwrap_or(0),
            y: i32::try_from(centre_y + dy).unwrap_or(-1),
            width: i32::try_from(2 * half + 1).unwrap_or(0),
            height: 1,
        };
        surface.fill_rect(row, kobo_ui::tone::INK);
    }
    surface
}

/// Shows two dots in turn and works out how the digitiser is mounted.
///
/// The taps arrive already mapped through the session's starting transform.
/// That mapping is undone with the same pose to get back the controller's raw
/// positions, which are what [`kobo_profile::calibration::derive`] compares
/// with the dots. On success the calibration is adopted, every later tap is
/// mapped through it, and it is remembered for the next launch.
///
/// Returns false when the owner stops with the power button, lets the screen
/// sit unanswered, or misses the dots on every attempt. The session then ends
/// without asking anything else.
fn calibrate_touch(
    display: &DisplaySession,
    taps: &TouchSink,
    touch: &TouchSession,
    whole_screen: Rect,
    framebuffer: &kobo_profile::FramebufferSnapshot,
) -> bool {
    let Some(mapping) = collect_calibration(display, taps, touch, whole_screen) else {
        return false;
    };
    let profile = match display.adopt_touch_calibration(mapping) {
        Ok(profile) => profile,
        Err(error) => {
            trace(&format!("touch: the calibration was not adopted: {error}"));
            return false;
        }
    };
    match kobo_profile::PanelPose::resolve(profile, framebuffer) {
        Ok(pose) => touch.set_pose(pose),
        Err(error) => {
            trace(&format!(
                "touch: the calibrated pose did not resolve: {error}"
            ));
            return false;
        }
    }
    trace(&format!("touch: calibrated as {mapping:?}"));
    if let Err(error) =
        crate::touch_calibration::remember(Path::new(COBALT_ROOT), display.snapshot(), mapping)
    {
        // The session still runs with the calibration it has. Losing the
        // record costs two taps next launch.
        trace(&format!(
            "touch: could not remember the calibration: {error}"
        ));
    }
    true
}

/// Puts the dots up and reads the taps, giving back the mapping they imply.
fn collect_calibration(
    display: &DisplaySession,
    taps: &TouchSink,
    touch: &TouchSession,
    whole_screen: Rect,
) -> Option<kobo_profile::TouchMapping> {
    let starting_pose = touch.pose();
    let profile = display.profile();
    let dots = kobo_profile::calibration::targets(whole_screen.width, whole_screen.height);
    let (sender, events) = mpsc::channel();
    taps.set(Some(sender));
    let deadline = Instant::now() + CONSENT_PATIENCE;
    let mut answer = None;
    'attempts: for attempt in 0..CALIBRATION_ATTEMPTS {
        let mut raw = [(0, 0); 2];
        for (index, dot) in dots.into_iter().enumerate() {
            let surface =
                calibration_surface(whole_screen, dot, attempt > 0, appearance_of(display));
            if let Err(error) =
                Painter::new(surface.width, surface.height).paint(display, whole_screen, &surface)
            {
                trace(&format!("touch: could not draw a calibration dot: {error}"));
                break 'attempts;
            }
            // A tap made while the panel was still drawing was aimed at the
            // previous screen, not at this dot.
            while events.try_recv().is_ok() {}
            match next_calibration_tap(&events, deadline) {
                CalibrationTap::At(x, y) => {
                    let Some(point) = starting_pose.display_to_touch(x, y) else {
                        continue 'attempts;
                    };
                    raw[index] = point;
                }
                CalibrationTap::Stopped(reason) => {
                    trace(&format!("touch: calibration stopped: {reason}"));
                    break 'attempts;
                }
            }
        }
        match kobo_profile::calibration::derive(
            profile,
            whole_screen.width,
            whole_screen.height,
            raw,
        ) {
            Ok(mapping) => {
                answer = Some(mapping);
                break;
            }
            Err(error) => trace(&format!(
                "touch: calibration attempt {} failed: {error}",
                attempt + 1
            )),
        }
    }
    taps.set(None);
    answer
}

enum CalibrationTap {
    At(u32, u32),
    Stopped(&'static str),
}

fn next_calibration_tap(events: &mpsc::Receiver<Event>, deadline: Instant) -> CalibrationTap {
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return CalibrationTap::Stopped("the dots went untapped");
        };
        match events.recv_timeout(remaining) {
            Ok(Event::Touch(TouchEvent::Up { x, y }, _)) => return CalibrationTap::At(x, y),
            Ok(Event::Gpio(GpioEvent::Button {
                button: gpio::Button::Power,
                pressed: true,
            })) => return CalibrationTap::Stopped("the power button was pressed"),
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {
                return CalibrationTap::Stopped("the dots went untapped");
            }
            Err(RecvTimeoutError::Disconnected) => {
                return CalibrationTap::Stopped("the touch reader went away");
            }
        }
    }
}

/// Describes a stock reader that is already running, if there is one.
///
/// A failure to read the process table is not treated as a reader: starting
/// one reports its own failure and takes the reboot path from there.
fn reader_already_back() -> Option<String> {
    match Reader::find() {
        Ok(found) => Some(format!(
            "the reader was already running as pid {}",
            found.pid()
        )),
        Err(ReaderError::Ambiguous(pids)) => {
            Some(format!("several readers were already running: {pids:?}"))
        }
        Err(_) => None,
    }
}

fn restore_screen(
    display: &DisplaySession,
    backup: &RegionSnapshot,
    whole_screen: Rect,
) -> Result<(), String> {
    display
        .restore(backup)
        .map_err(|error| format!("restore the screen: {error}"))?;
    let plan = RefreshPlan::new(
        whole_screen,
        RefreshIntent::QualityContent,
        false,
        whole_screen.width,
        whole_screen.height,
    )
    .ok_or_else(|| "the screen is not inside itself".to_owned())?;
    display
        .refresh(plan)
        .map_err(|error| format!("show the restored screen: {error}"))
}

/// Compressed swap this session set up, taken down when the session ends.
///
/// A guard, like the one for the light, so every way out of the session
/// puts the reader back. A session that set nothing up, because the owner
/// said no, the reader is of an untried kind, or the kernel has nothing to
/// offer, takes nothing down.
struct SessionSwap(bool);

impl SessionSwap {
    fn start(wanted: bool) -> Self {
        if wanted {
            Self(Self::set_up())
        } else {
            say("compressed swap is off for this reader");
            Self(false)
        }
    }

    #[cfg(target_os = "linux")]
    fn set_up() -> bool {
        match kobo_abi::swap::start() {
            Ok(Ok(plan)) => {
                say(&format!(
                    "compressed swap is on: room for {} MB, in at most {} MB of memory",
                    plan.disk_bytes >> 20,
                    plan.limit_bytes >> 20
                ));
                true
            }
            Ok(Err(skipped)) => {
                say(&format!("no compressed swap: {skipped}"));
                false
            }
            Err(error) => {
                say(&format!("compressed swap could not be set up: {error}"));
                false
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn set_up() -> bool {
        false
    }
}

impl Drop for SessionSwap {
    fn drop(&mut self) {
        let set_up = self.0;
        #[cfg(not(target_os = "linux"))]
        let _ = set_up;
        #[cfg(target_os = "linux")]
        if set_up {
            match kobo_abi::swap::stop() {
                Ok(()) => say("compressed swap was taken down"),
                // Left on. It costs nothing while unused, and the next
                // session finds it and leaves it be.
                Err(error) => say(&format!("compressed swap was left on: {error}")),
            }
        }
    }
}

/// The most applications kept alive at once.
///
/// Not a memory budget: it is what a reader can plausibly be switching between.
/// Beyond it, the one left alone longest is stopped, because an application
/// nobody has looked at in a while is cheaper to start again than a device that
/// runs out of memory while its owner is reading.
const MAX_HOSTED: usize = kobod::navigation::MAX_HOSTED;

/// One application the runtime is hosting.
///
/// Every one of these owns a live process, its own socket, its own store and
/// its own background work. Only one of them owns the panel.
struct Hosted {
    /// The way the owner came here through tapped links, which is the way
    /// Back leads out. Made of hosted ids, which are never reused, so it
    /// cannot lead into another instance of the same app.
    visit: kobod::navigation::Visit,
    selection: kobod::displays::Selection,
    /// The tap this application was last given, which is what lets a link it
    /// asks for open in another application.
    tap: kobod::navigation::Tap,
    install: std::sync::Weak<crate::app_store::Download>,
    /// Identity that survives the list being reordered. An index would not:
    /// applications are removed from the middle when they end.
    id: u64,
    name: String,
    protocol: u8,
    path: PathBuf,
    /// Root-owned filesystem visible to this application on the device.
    jail: Option<PathBuf>,
    /// Which of the runtime's unprivileged identities this application runs
    /// as, on the device. Held so the next launch can take one nothing alive
    /// is using.
    identity_slot: Option<u32>,
    child: ApplicationChild,
    outbox: Outbox,
    store: kobo_policy::store::Store,
    shelf: kobo_policy::shelf::Shelf,
    tasks: TaskRunner,
    /// Capabilities declared by this installed application.
    declared: Declared,
    /// The terminal this application may run a program on, or a refusal.
    shells: kobo_shell::Shells,
    /// Answers this application is owed, in the order it asked, from the
    /// first one that is still being worked on beside the loop. See
    /// [`Hosted::answer`].
    held_answers: HeldAnswers,
    /// The last screen this application drew, foreground or not.
    ///
    /// Held for every application rather than only the front one, because that
    /// is what makes coming back instant: the panel is repainted from this
    /// rather than the application being asked to draw itself again.
    ///
    /// `None` until its first screen is on the panel, and `opening` holds
    /// that screen until then. Everything that asks what is in front asks
    /// this, so a tap is never resolved on a screen nobody has seen.
    screen: Option<Screen>,
    opening: kobod::opening::Opening<Screen>,
    /// What this application was opened from, which is still on the panel
    /// until it draws. Kept so that the way back on it works meanwhile.
    under: Option<Underneath>,
    /// Whether this application's auto-hiding top bar is currently showing.
    ///
    /// The shell's, never the application's, and paired with `screen` above:
    /// both are what let the bar be taken off and put back by repainting what
    /// is already held, without asking an application that may have stopped
    /// answering to draw anything.
    top_bar: kobo_ui::TopBarState,
    /// The pictures this application handed over, bounded and private to it.
    ///
    /// Per application rather than shared so that one application filling the
    /// cache cannot evict another's covers, and so that everything is released
    /// together when it exits.
    pictures: PictureCache,
    /// Application-local font handles mapped onto runtime-global handles.
    fonts: kobod::fonts::FontOwner,
    /// Logical direction is app-session scoped and therefore vanishes when
    /// this hosted process exits or the reader resumes.
    orientation: kobo_ui::Orientation,
    landscape_turn: kobo_ui::LandscapeTurn,
    painted: u32,
    /// When this application's launch began, for the open timeline printed
    /// with its first screen.
    started: Instant,
    /// When this was last on the panel, for deciding what to stop first.
    used: Instant,
    /// The text field the runtime is drawing for this application, if any.
    ///
    /// Held per application rather than once for the panel, because a field
    /// belongs to the application that asked for it: leaving and coming back
    /// finds it where the owner left it, half typed.
    typing: Option<TextField>,
    /// The question the runtime is asking the owner for this application:
    /// whether it may keep the reader awake. Drawn over the application's
    /// own screen until it is answered.
    asking_awake: Option<AwakeQuestion>,
    /// The question the runtime is asking the owner over this application:
    /// whether a device on the network may use something the runtime offers
    /// there. Nothing to do with the application, which is only what was in
    /// front when the device asked. See [`kobod::callers`].
    asking_sender: Option<kobod::callers::Question>,
    /// Whether this application asked for the keys of a connected keyboard.
    ///
    /// Not listening until it says so, because an application built before
    /// keyboards has no reading for a key and would end on the first one.
    listening: bool,
    /// Whether this application asked to be told how the reader is held.
    watching_hold: bool,
    /// The name the launcher sets under this application's tile, where the
    /// runtime could find one, for the list of open applications.
    label: Option<String>,
    /// What this application had on the panel when it last left the front,
    /// small, for the same list. Released with everything else when it ends.
    preview: Option<Arc<kobod::switcher::Preview>>,
    /// Whether this application has drawn a screen that never reached the
    /// panel since that picture was taken, so the picture is of something it
    /// no longer shows. The launcher is the usual case: it leaves the front
    /// on its "Starting" screen and draws its grid again once it is behind.
    redrawn: bool,
}

/// A text field the runtime holds for one application. See
/// [`kobod::text_entry`].
enum TextField {
    /// Open, answering the request with this id when the owner is done, and
    /// the screen it is drawn as.
    ///
    /// Drawn once per change rather than once per touch. Fitting the field
    /// to the panel is the costliest thing a keystroke does, and a finger
    /// sliding across the keys sends a stream of moves, each of which asks
    /// what is on the panel.
    ///
    /// The field is boxed because it carries what is typed, its keyboard and
    /// its prompt, and held inline it made every application's slot some two
    /// hundred bytes larger whether a field was open or not.
    Open(u32, Box<kobod::text_entry::Field>, Screen),
    /// Answered, and left on the panel until the application draws what
    /// comes next. Painting the application's last screen in between would
    /// spend a refresh on a screen it is about to replace.
    Answered(Screen),
}

/// A keep-awake request waiting for the owner's answer.
struct AwakeQuestion {
    /// Every request waiting on the answer, in the order they came.
    request_ids: Vec<u32>,
    seconds: u32,
    drawn: Screen,
}

/// The two answers to the keep-awake question. Outside the range of
/// [`kobo_sdk`]-style hashed names in practice, and only ever hit-tested
/// against the question itself, never against an application's screen.
const AWAKE_OK: ActionId = ActionId(9101);
const AWAKE_CANCEL: ActionId = ActionId(9102);

/// The keep-awake question over `behind`, the application's own screen, so
/// the owner sees what is asking.
fn awake_question_screen(app_title: &str, behind: Option<&Screen>) -> Screen {
    let mut screen = behind
        .cloned()
        .unwrap_or_else(|| Screen::new(0, Vec::new()));
    screen.overlay = Some(Box::new(kobo_ui::Overlay {
        id: kobo_ui::NodeId(u32::MAX - 8),
        kind: kobo_ui::OverlayKind::Dialog {
            dismiss: AWAKE_CANCEL,
        },
        title: kobod::awake::TITLE.to_owned(),
        nodes: vec![
            kobo_ui::Node::Text {
                id: kobo_ui::NodeId(u32::MAX - 7),
                text: kobod::awake::question(app_title),
                links: Vec::new(),
            },
            // Side by side at the same width, the way out first and the
            // filled answer trailing, as the platform's confirm sets them.
            kobo_ui::Node::Band {
                id: kobo_ui::NodeId(u32::MAX - 6),
                align: kobo_ui::BandAlign::Middle,
                slots: vec![
                    kobo_ui::BandSlot::new(
                        kobo_ui::SlotWidth::Fill,
                        vec![kobo_ui::Node::Button {
                            id: kobo_ui::NodeId(u32::MAX - 5),
                            action: AWAKE_CANCEL,
                            label: "Cancel".to_owned(),
                            state: kobo_ui::ControlState::Enabled,
                            emphasis: kobo_ui::Emphasis::Normal,
                        }],
                    ),
                    kobo_ui::BandSlot::new(
                        kobo_ui::SlotWidth::Fill,
                        vec![kobo_ui::Node::Button {
                            id: kobo_ui::NodeId(u32::MAX - 4),
                            action: AWAKE_OK,
                            label: "OK".to_owned(),
                            state: kobo_ui::ControlState::Enabled,
                            emphasis: kobo_ui::Emphasis::Primary,
                        }],
                    ),
                ],
            },
        ],
    }));
    screen
}

/// The name the owner knows `app` by, as the launcher shows it.
fn app_title(app: &Hosted) -> String {
    crate::app_store::installed(Path::new(COBALT_ROOT))
        .ok()
        .and_then(|installed| installed.into_iter().find(|entry| entry.id == app.name))
        .map_or_else(
            || {
                let mut letters = app.name.chars();
                letters.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(letters).collect()
                })
            },
            |entry| entry.title,
        )
}

/// Puts the keep-awake question up for `app`. An application that asks
/// again while the question is up, as one renewing on a timer does, joins
/// the question already there: it stays where the owner is about to tap,
/// and every request is answered with the owner's one answer.
fn ask_to_keep_awake(app: &mut Hosted, request_id: u32, seconds: u32) {
    if let Some(question) = app.asking_awake.as_mut() {
        question.request_ids.push(request_id);
        question.seconds = question.seconds.max(seconds);
        return;
    }
    let drawn = awake_question_screen(&app_title(app), app.screen.as_ref());
    trace(&format!("{} asked to keep the reader awake", app.name));
    app.asking_awake = Some(AwakeQuestion {
        request_ids: vec![request_id],
        seconds,
        drawn,
    });
}

/// What an application's keep-awake ask or let-go is answered now, or
/// `None` while the owner is asked.
///
/// Apart from the loop so the battery's part in the answer can be tried
/// without a panel. The battery is judged by `holds`, which the loop keeps
/// fed with the band's reading, as well as by `services`: the services are
/// told the battery only when an application reads it, and no application
/// that keeps the reader awake does, so on their own they saw a full battery
/// for the whole session.
fn answer_keep_awake(
    app: &mut Hosted,
    request_id: u32,
    request: &kobo_protocol::DeviceRequest,
    services: &DeviceServices,
    root: &Path,
    holds: &mut kobod::awake::Holds,
    now: Instant,
) -> Option<kobo_protocol::DeviceResult> {
    use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult};
    let granted = |held: Duration| DeviceResult::Granted {
        seconds: u32::try_from(held.as_secs()).unwrap_or(u32::MAX),
    };
    if !app.declared.holds(Capability::KeepAwake) {
        return Some(DeviceResult::Denied(DenyReason::NotDeclared));
    }
    // Letting go costs no battery, so the battery never refuses it. Refused
    // on a low battery, a yes the application had given up came back with
    // the charger and held the reader awake for something no longer asking.
    if matches!(request, DeviceRequest::AllowSleep) {
        holds.release(&app.name);
        return Some(DeviceResult::Done);
    }
    if let Some(reason) = services.refusal_for(request) {
        return Some(DeviceResult::Denied(reason));
    }
    let DeviceRequest::KeepAwake { seconds } = *request else {
        return None;
    };
    if seconds == 0 {
        return Some(DeviceResult::Denied(DenyReason::PolicyRejected));
    }
    match holds.ask(&app.name, seconds, now) {
        kobod::awake::Ask::Granted(held) => Some(granted(held)),
        kobod::awake::Ask::Refused => Some(DeviceResult::Denied(DenyReason::PolicyRejected)),
        // Told the way a request refused for the battery always was, so an
        // application already showing its low battery line needs nothing new.
        kobod::awake::Ask::LowBattery => Some(DeviceResult::Denied(DenyReason::WithheldForBattery)),
        // The file is read only here, where the owner would otherwise be
        // interrupted, and not at every renewal of a hold.
        kobod::awake::Ask::Confirm => {
            let agreed = kobod::awake::agreed(root);
            if !agreed.iter().any(|kept| kept.id == app.name) {
                ask_to_keep_awake(app, request_id, seconds);
                return None;
            }
            holds.written_down(&app.name);
            Some(holds.confirm(&app.name, seconds, now).map_or(
                DeviceResult::Denied(DenyReason::WithheldForBattery),
                granted,
            ))
        }
    }
}

/// Where the session limit stands after one turn of the loop.
///
/// An application the owner let keep the reader awake moves it on while it
/// holds. Once the hold ends, for the battery or because the application let
/// go, it is left where the last held turn put it, so the limit counts again
/// from the end of the hold rather than from the last touch hours before.
fn session_ceiling(ceiling: Instant, now: Instant, holding: bool, limit: Duration) -> Instant {
    if holding {
        now + limit
    } else {
        ceiling
    }
}

/// Routes one touch on the keep-awake question. A tap anywhere but its two
/// buttons does nothing: the question is answered or it stays.
///
/// `shown` is the question as it is on the panel, with the bar the shell
/// adds when the application has none of its own. The question is laid out
/// against that, as the press mark is. Laid out against the bare question,
/// which happens whenever the application asks before it has drawn, the
/// buttons sat a bar's half-height above where they were drawn, and only a
/// tap on their top edge answered.
fn answer_awake(
    app: &mut Hosted,
    event: TouchEvent,
    shown: Option<&Screen>,
    chrome: &Chrome,
    landscape_turn: kobo_ui::LandscapeTurn,
    root: &Path,
    holds: &mut kobod::awake::Holds,
) -> Result<Tap, String> {
    let TouchEvent::Up { x, y } = event else {
        return Ok(Tap::Handled);
    };
    let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
        return Ok(Tap::Handled);
    };
    let Some(question) = app.asking_awake.as_ref() else {
        return Ok(Tap::Handled);
    };
    let physical = crate::device_metrics();
    let (x, y) = kobo_ui::logical_point_with_turn(
        app.orientation,
        landscape_turn,
        physical.width,
        physical.height,
        x,
        y,
    );
    let shown = shown.unwrap_or(&question.drawn);
    let action = shown
        .layout_shown(&metrics_for(shown).oriented(app.orientation), chrome)
        .hit_test(x, y);
    let result = match action {
        Some(AWAKE_OK) => {
            trace(&format!("{} may keep the reader awake", app.name));
            match kobod::awake::agree(root, &app.name, &app_title(app)) {
                Ok(()) => holds.written_down(&app.name),
                Err(error) => eprintln!("awake: the answer could not be kept: {error}"),
            }
            // The battery can fall below the floor while the question is up.
            // The yes is kept for when it allows, and the application is told
            // what it would be told had it asked a moment later.
            match holds.confirm(&app.name, question.seconds, Instant::now()) {
                Some(held) => kobo_protocol::DeviceResult::Granted {
                    seconds: u32::try_from(held.as_secs()).unwrap_or(u32::MAX),
                },
                None => kobo_protocol::DeviceResult::Denied(
                    kobo_protocol::DenyReason::WithheldForBattery,
                ),
            }
        }
        Some(AWAKE_CANCEL | ActionId::BACK) => {
            holds.refuse(&app.name);
            trace(&format!("{} was not let keep the reader awake", app.name));
            kobo_protocol::DeviceResult::Denied(kobo_protocol::DenyReason::PolicyRejected)
        }
        _ => return Ok(Tap::Handled),
    };
    let request_ids = question.request_ids.clone();
    app.asking_awake = None;
    for request_id in request_ids {
        reply(app, request_id, Message::DeviceResult(result.clone()))?;
    }
    Ok(Tap::Redraw)
}

/// The two answers to the question about a device on the network. Beside
/// the keep-awake answers, and like them only ever hit-tested against the
/// question itself.
const SENDER_ALLOW: ActionId = ActionId(9103);
const SENDER_REFUSE: ActionId = ActionId(9104);

/// The question about a device on the network over `behind`, whatever was
/// in front when the device asked.
fn sender_question_screen(question: &kobod::callers::Question, behind: Option<&Screen>) -> Screen {
    let mut screen = behind
        .cloned()
        .unwrap_or_else(|| Screen::new(0, Vec::new()));
    screen.overlay = Some(Box::new(kobo_ui::Overlay {
        id: kobo_ui::NodeId(u32::MAX - 16),
        kind: kobo_ui::OverlayKind::Dialog {
            dismiss: SENDER_REFUSE,
        },
        title: question.title.clone(),
        nodes: vec![
            kobo_ui::Node::Text {
                id: kobo_ui::NodeId(u32::MAX - 15),
                text: question.body.clone(),
                links: Vec::new(),
            },
            // Set the way the keep-awake question is: the way out first and
            // the filled answer trailing.
            kobo_ui::Node::Band {
                id: kobo_ui::NodeId(u32::MAX - 14),
                align: kobo_ui::BandAlign::Middle,
                slots: vec![
                    kobo_ui::BandSlot::new(
                        kobo_ui::SlotWidth::Fill,
                        vec![kobo_ui::Node::Button {
                            id: kobo_ui::NodeId(u32::MAX - 13),
                            action: SENDER_REFUSE,
                            label: kobod::callers::REFUSE.to_owned(),
                            state: kobo_ui::ControlState::Enabled,
                            emphasis: kobo_ui::Emphasis::Normal,
                        }],
                    ),
                    kobo_ui::BandSlot::new(
                        kobo_ui::SlotWidth::Fill,
                        vec![kobo_ui::Node::Button {
                            id: kobo_ui::NodeId(u32::MAX - 12),
                            action: SENDER_ALLOW,
                            label: kobod::callers::ALLOW.to_owned(),
                            state: kobo_ui::ControlState::Enabled,
                            emphasis: kobo_ui::Emphasis::Primary,
                        }],
                    ),
                ],
            },
        ],
    }));
    screen
}

/// Puts the question about a device on the network over the application in
/// front, and takes it off every other. Returns whether what is on the
/// panel changed.
///
/// The question is the runtime's and belongs to no application, so it goes
/// wherever the owner is: asked while Books is in front and unanswered when
/// the owner goes home, it is over the launcher next. It waits behind a
/// keep-awake question or an open text field, which the owner is already in
/// the middle of answering.
fn place_sender_question(
    apps: &mut [Hosted],
    front: u64,
    wanted: Option<&kobod::callers::Question>,
) -> bool {
    let mut changed = false;
    for app in apps.iter_mut() {
        let here = app.id == front && app.asking_awake.is_none() && app.typing.is_none();
        let wanted = wanted.filter(|_| here);
        if app.asking_sender.as_ref() != wanted {
            // Only the application in front is on the panel.
            changed |= app.id == front;
            app.asking_sender = wanted.cloned();
        }
    }
    changed
}

/// Routes one touch on the question about a device on the network. A tap
/// anywhere but its two buttons does nothing: the question is answered or
/// it stays. `shown` is the question as it is on the panel, for the reason
/// [`answer_awake`] gives.
fn answer_sender(
    app: &mut Hosted,
    event: TouchEvent,
    shown: Option<&Screen>,
    chrome: &Chrome,
    landscape_turn: kobo_ui::LandscapeTurn,
    desk: &kobod::callers::Desk,
) -> Tap {
    let TouchEvent::Up { x, y } = event else {
        return Tap::Handled;
    };
    let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
        return Tap::Handled;
    };
    let Some(question) = app.asking_sender.as_ref() else {
        return Tap::Handled;
    };
    let physical = crate::device_metrics();
    let (x, y) = kobo_ui::logical_point_with_turn(
        app.orientation,
        landscape_turn,
        physical.width,
        physical.height,
        x,
        y,
    );
    let drawn;
    let shown = if let Some(shown) = shown {
        shown
    } else {
        drawn = sender_question_screen(question, app.screen.as_ref());
        &drawn
    };
    let answer = match shown
        .layout_shown(&metrics_for(shown).oriented(app.orientation), chrome)
        .hit_test(x, y)
    {
        Some(SENDER_ALLOW) => kobod::callers::Answer::Allowed,
        Some(SENDER_REFUSE | ActionId::BACK) => kobod::callers::Answer::Refused,
        _ => return Tap::Handled,
    };
    trace(match answer {
        kobod::callers::Answer::Allowed => "a device on the network was let in",
        kobod::callers::Answer::Refused => "a device on the network was turned away",
    });
    desk.answer(question.id, answer);
    app.asking_sender = None;
    Tap::Redraw
}

/// The printer service for this reader. See [`kobod::print`].
///
/// A reader that cannot say what it is still prints, under a plain name and
/// with the panel it was started on for paper.
fn printer_service() -> kobod::print::Service {
    let identity = read_identity();
    let panel = identity.as_ref().map_or_else(
        || {
            let metrics = crate::device_metrics();
            (
                u32::try_from(metrics.width).unwrap_or(0),
                u32::try_from(metrics.height).unwrap_or(0),
            )
        },
        |identity| (identity.panel_width, identity.panel_height),
    );
    kobod::print::Service::new(kobod::print::Reader {
        root: PathBuf::from(COBALT_ROOT),
        folder: printed_folder(),
        inbox: Path::new(COBALT_ROOT)
            .join(NOTICES)
            .join(kobod::notices::INBOX),
        name: identity.map_or_else(|| "Kobo".to_owned(), |identity| identity.model),
        panel,
    })
}

/// Where printed documents are kept: the runtime's own folder beside the
/// applications' shelves, which Books is given a window onto.
fn printed_folder() -> PathBuf {
    Path::new(LIBRARY).join(kobo_protocol::printed::FOLDER)
}

/// What is on the panel for `app`: its open text field, the field it has
/// just answered, or else the screen it drew.
///
/// Every place that draws an application or resolves a tap on it asks this,
/// so what is hit-tested is always what was drawn.
fn visible(app: &Hosted) -> Option<Screen> {
    if let Some(question) = &app.asking_awake {
        return Some(question.drawn.clone());
    }
    if let Some(question) = &app.asking_sender {
        return Some(sender_question_screen(question, app.screen.as_ref()));
    }
    match &app.typing {
        Some(TextField::Open(_, _, drawn) | TextField::Answered(drawn)) => Some(drawn.clone()),
        None => app.screen.clone(),
    }
}

/// Fits `app`'s open text field to the panel again, after something it is
/// drawn from changed: a key, the application's title, or the way the
/// reader is held.
fn redraw_field(app: &mut Hosted) {
    let metrics = crate::device_metrics().oriented(app.orientation);
    if let Some(TextField::Open(_, field, drawn)) = &mut app.typing {
        *drawn = field.screen(app.screen.as_ref(), &metrics);
    }
}

/// An application process plus the legacy-kernel supervisor, when one is
/// needed. Ordinary process APIs may reap a child only after ptrace has
/// released its exit stop, so that ordering lives behind this type.
struct ApplicationChild {
    process: Child,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    trace: Option<kobo_abi::sandbox::SyscallTrace>,
}

impl ApplicationChild {
    fn ordinary(process: Child) -> Self {
        Self {
            process,
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            trace: None,
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn traced(process: Child, trace: kobo_abi::sandbox::SyscallTrace) -> Self {
        Self {
            process,
            trace: Some(trace),
        }
    }

    fn id(&self) -> u32 {
        self.process.id()
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        if self
            .trace
            .as_ref()
            .is_some_and(|trace| !trace.is_detached())
        {
            return Ok(None);
        }
        self.process.try_wait()
    }

    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        if let Some(trace) = &self.trace {
            trace.wait_until_detached(APP_STOP_GRACE);
        }
        self.process.wait()
    }

    fn trace_failure(&self) -> Option<String> {
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        if let Some(trace) = &self.trace {
            return trace.failure();
        }
        #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
        let _ = self;
        None
    }
}

struct AppLaunch {
    listener: kobo_protocol::channel::Listener,
    socket_path: PathBuf,
    child_socket: PathBuf,
    program: PathBuf,
    jail: Option<PathBuf>,
    sandbox: Option<kobo_abi::sandbox::Sandbox>,
    identity_slot: Option<u32>,
}

/// Picks the identity slot a new application runs in: one nothing alive is
/// using.
///
/// Launch numbers only grow, so taking one modulo the pool spreads consecutive
/// launches across it and a slot is not handed straight back while the process
/// that last held it may still be on its way out. When the preferred slot is
/// taken anyway the first free one is used; the pool is larger than the number
/// of applications ever hosted at once, so there is one.
fn identity_slot_for(taken: impl Iterator<Item = u32>, id: u64) -> u32 {
    let taken: Vec<u32> = taken.collect();
    let slots = kobo_abi::sandbox::IDENTITY_SLOTS;
    let preferred = u32::try_from(id % u64::from(slots)).unwrap_or(0);
    if !taken.contains(&preferred) {
        return preferred;
    }
    (0..slots)
        .find(|slot| !taken.contains(slot))
        .unwrap_or(preferred)
}

impl AppLaunch {
    /// `verified` is the binary exactly as admission checked it, for a Store
    /// app. The jail is written from those bytes rather than from the file,
    /// which could otherwise change between the check and the copy.
    fn prepare(
        path: &Path,
        verified: Option<&[u8]>,
        id: u64,
        identity_slot: u32,
    ) -> Result<Self, String> {
        if kobo_abi::sandbox::is_root() {
            return Self::sandboxed(path, verified, id, identity_slot);
        }
        let socket_path =
            std::env::temp_dir().join(format!("kobo-session-{}-{id}.sock", std::process::id()));
        let _ignored = fs::remove_file(&socket_path);
        let listener = kobo_protocol::channel::Listener::bind(&socket_path)
            .map_err(|error| format!("bind application socket: {error}"))?;
        Ok(Self {
            listener,
            child_socket: socket_path.clone(),
            socket_path,
            program: path.to_path_buf(),
            jail: None,
            sandbox: None,
            identity_slot: None,
        })
    }

    fn sandboxed(
        path: &Path,
        verified: Option<&[u8]>,
        id: u64,
        identity_slot: u32,
    ) -> Result<Self, String> {
        if !kobo_abi::sandbox::network_boundary_available() {
            // Kobo's 4.1 i.MX6 kernels ship without CONFIG_SECCOMP and
            // CONFIG_NET_NS, so neither in-kernel network boundary exists
            // there. The chroot, the privilege ceiling and the identity drop
            // hold as everywhere, and on these kernels the runtime supervises
            // the application's syscalls over ptrace instead. Said once per
            // launch so a session transcript names which mechanism held.
            trace(
                "application network boundary enforced by ptrace supervision \
                 on this kernel; seccomp and network namespaces are absent",
            );
        }
        let root = std::env::temp_dir().join(format!("kobo-app-{}-{id}", std::process::id()));
        fs::create_dir(&root)
            .map_err(|error| format!("create application sandbox {}: {error}", root.display()))?;
        let prepared = (|| -> Result<Self, String> {
            // Unreachable on Windows (is_root() is false there); mode bits
            // are the Unix sandbox mechanism.
            #[cfg(unix)]
            fs::set_permissions(&root, fs::Permissions::from_mode(0o755))
                .map_err(|error| format!("protect application sandbox: {error}"))?;
            let program = root.join("app");
            match verified {
                Some(bytes) => fs::write(&program, bytes)
                    .map_err(|error| format!("write {} into sandbox: {error}", path.display()))?,
                None => {
                    fs::copy(path, &program).map_err(|error| {
                        format!("copy {} into sandbox: {error}", path.display())
                    })?;
                }
            }
            #[cfg(unix)]
            fs::set_permissions(&program, fs::Permissions::from_mode(0o555))
                .map_err(|error| format!("protect sandboxed application: {error}"))?;
            let socket_path = root.join("runtime.sock");
            let listener = kobo_protocol::channel::Listener::bind(&socket_path)
                .map_err(|error| format!("bind sandbox application socket: {error}"))?;
            #[cfg(unix)]
            fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o666))
                .map_err(|error| format!("make sandbox socket connectable: {error}"))?;
            let sandbox = kobo_abi::sandbox::Sandbox::new(&root, identity_slot)
                .map_err(|error| format!("prepare application sandbox: {error}"))?;
            Ok(Self {
                listener,
                socket_path,
                child_socket: PathBuf::from("/runtime.sock"),
                program: PathBuf::from("/app"),
                jail: Some(root.clone()),
                sandbox: Some(sandbox),
                identity_slot: Some(identity_slot),
            })
        })();
        if prepared.is_err() {
            let _ignored = fs::remove_dir_all(&root);
        }
        prepared
    }
}

/// The answers one application is owed, from the first that is still being
/// worked on, in the order it asked for them. Empty when nothing is.
#[derive(Default)]
struct HeldAnswers(std::collections::VecDeque<(u32, Option<kobo_protocol::DeviceResult>)>);

impl HeldAnswers {
    /// An answer that is ready now: given back to be sent if nothing older
    /// is outstanding, and held in its place if something is.
    fn now(
        &mut self,
        request_id: u32,
        result: kobo_protocol::DeviceResult,
    ) -> Option<kobo_protocol::DeviceResult> {
        if self.0.is_empty() {
            return Some(result);
        }
        self.0.push_back((request_id, Some(result)));
        None
    }

    /// A request whose answer comes later.
    fn later(&mut self, request_id: u32) {
        self.0.push_back((request_id, None));
    }

    /// The answer to a request noted by [`HeldAnswers::later`]. Gives back
    /// every answer that can now be sent, oldest first: this one if nothing
    /// older is outstanding, and the ready ones held behind it.
    fn ready(
        &mut self,
        request_id: u32,
        result: kobo_protocol::DeviceResult,
    ) -> Vec<(u32, kobo_protocol::DeviceResult)> {
        if let Some(slot) = self
            .0
            .iter_mut()
            .find(|(id, result)| *id == request_id && result.is_none())
        {
            slot.1 = Some(result);
        }
        let mut send = Vec::new();
        while matches!(self.0.front(), Some((_, Some(_)))) {
            if let Some((id, Some(result))) = self.0.pop_front() {
                send.push((id, result));
            }
        }
        send
    }
}

impl Hosted {
    /// Answers a device request, after every answer this application is
    /// still owed for an earlier one.
    ///
    /// An application pairs each answer with the oldest request it has not
    /// had one for, so answers have to arrive in the order the requests were
    /// made. That was free while every request was answered where it was
    /// read. A request that waits on the network is now answered later, see
    /// [`answered_later`], and a quick answer sent past it would be taken
    /// for the slow one's: the Store would read its list of installed
    /// applications as the reply to a relay call. So from the first answer
    /// still outstanding, the ones behind it are held and go out with it.
    fn answer(&mut self, request_id: u32, result: kobo_protocol::DeviceResult) {
        if let Some(result) = self.held_answers.now(request_id, result) {
            let _ = reply(self, request_id, Message::DeviceResult(result));
        }
    }

    /// Notes that the answer to this request comes later, so the ones asked
    /// for after it wait their turn.
    fn answer_later(&mut self, request_id: u32) {
        self.held_answers.later(request_id);
    }

    /// Gives the answer to a request noted by [`Hosted::answer_later`], and
    /// sends it and everything held behind it that is ready.
    fn answered(&mut self, request_id: u32, result: kobo_protocol::DeviceResult) {
        for (id, result) in self.held_answers.ready(request_id, result) {
            let _ = reply(self, id, Message::DeviceResult(result));
        }
    }

    /// Milliseconds since this application was opened, the clock its taps
    /// are timed by.
    fn age_millis(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    // Still a `Result`, though it no longer fails, so the many places that
    // send read as they did. See [`hand_to`] for what became of the failure.
    #[allow(
        clippy::unnecessary_wraps,
        reason = "every caller already propagates, and one day a send may fail for a reason that is the session's"
    )]
    fn send(&mut self, message: Message) -> Result<(), String> {
        hand_to(
            &self.outbox,
            Frame {
                version: self.protocol,
                request_id: 0,
                message,
            },
        );
        Ok(())
    }
}

/// How long one write to an application may take before the application is
/// taken to have stopped reading.
///
/// A write goes into the socket's buffer and returns at once, whatever the
/// application is doing, until the buffer is full. An application reads its
/// socket from its own loop, so one that is busy laying out a long chapter
/// reads nothing meanwhile, and the limit has to outlast the longest an
/// application is honestly busy on a single slow core with a full buffer
/// behind it. Without a limit, one that had stopped reading for good held
/// the loop that serves the panel inside the write for as long as it liked,
/// and the only thing that ended it was the watchdog restarting the reader
/// a minute or two later. Twenty seconds leaves two such writes in a row
/// inside the watchdog's minute.
const APP_WRITE_LIMIT: Duration = Duration::from_secs(20);

/// Gives one frame to an application, and never ends the session over it.
///
/// A write fails when the application has exited, or has stopped reading for
/// longer than [`APP_WRITE_LIMIT`]. That failure used to travel up through
/// the loop as an error, and an error from the loop ends the session, which
/// on every reader is now a restart. So one application that had gone took
/// everything else with it: an application stopped after a background update
/// was still in the list, the next press of the power button told it to
/// prepare for sleep, and the owner got the restart notice instead of a
/// sleeping reader. The loop learns that an application has gone from the
/// thread reading its socket, not from here, and that word can be queued
/// behind everything that arrived during a sleep.
///
/// So a failed write is said once in the log and the socket is closed both
/// ways. Closing it is what ends the application as far as the session goes:
/// the reading thread sees the end of the stream and reports the application
/// gone, and the loop clears it away in its turn, in front or behind, the way
/// it does for one that exited by itself.
///
/// All of that happens on a thread of the application's own, so the loop
/// never waits for it: see [`Outbox`].
fn hand_to(outbox: &Outbox, frame: Frame) {
    outbox.send(frame);
}

/// Hosts applications on a panel that is already owned.
///
/// The display and the touch panel are taken once and held throughout, because
/// handing them back between applications would show the reader for a moment
/// and cost two full refreshes every time somebody opened something.
///
/// # Why applications are not stopped when you leave them
///
/// Leaving an application used to end its process, and coming back started it
/// again from nothing: a fresh load, a fresh fetch, and whatever the reader was
/// in the middle of, gone. On a device where starting costs a full refresh and
/// a reload, that made switching something to avoid.
///
/// So an application that loses the panel keeps everything except the panel. It
/// is told, so it can save; its work in flight keeps running and its answers
/// keep arriving; and what it draws is kept rather than shown. Coming back is
/// one repaint of a screen the runtime already has.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn host_applications(
    application: &Path,
    display: &DisplaySession,
    whole_screen: Rect,
    touch: &TouchSink,
    limits: Limits,
    forward_is_194: bool,
    watchdog: &Arc<Watchdog>,
    frontlight: Option<kobo_hal::frontlight::Frontlight>,
    network_settled: &AtomicBool,
    launch_painter: Option<(Painter, Loading)>,
    launch_started: Instant,
    sync_windows: &mut SyncWindows,
    tailscale: &mut TailscaleService,
    print_service: &mut kobod::print::Service,
) -> Result<String, String> {
    // Keep the pre-takeover capture alive across every ordinary return. The
    // independent watchdog uses its saved record if this process cannot unwind.
    let light_owner = FrontlightGuard(frontlight);
    #[cfg(target_os = "linux")]
    if let Err(error) = kobo_abi::sandbox::disable_unprivileged_bpf() {
        say(&format!("could not disable unprivileged BPF: {error}"));
    }
    let frontlight = light_owner.0.as_ref();
    // Kept current by the orientation channel: a reader flipped mid-session
    // keeps "forward" pointing forward even though the image does not rotate
    // yet.
    let mut forward_is_194 = forward_is_194;
    // Upright or on its side, once the reader has said. Nothing is assumed
    // of a reader that has not: one with no sensor never says, and an
    // application that asks is told exactly that.
    let mut way_up: Option<kobo_ui::Orientation> = None;
    let catalogue = application
        .parent()
        .map_or_else(|| PathBuf::from("/tmp"), Path::to_path_buf);
    let home = application.to_path_buf();
    let (sender, events) = mpsc::channel();
    touch.set(Some(sender.clone()));

    let mut apps: Vec<Hosted> = Vec::new();
    let mut next_id = 1_u64;
    let mut surface = Surface::new(whole_screen.width as usize, whole_screen.height as usize);
    // The dots only go under a logo that is still on the panel. A reader
    // that was asked to calibrate or to accept the notice has drawn over it.
    let (mut panel, mut loading) = match launch_painter {
        Some((painter, dots)) if painter.fits(&surface) => (painter, Some(dots)),
        _ => (Painter::new(surface.width, surface.height), None),
    };
    // The loop below is the only reader of touches, so it is told when the
    // panel is free rather than waiting for it.
    let panel_free = Mutex::new(sender.clone());
    panel.hold_when_busy(Arc::new(move || {
        if let Ok(events) = panel_free.lock() {
            let _ = events.send(Event::PanelFree);
        }
    }));
    // Not `simulated()`. On the real panel that answered every battery read
    // with the same invented 72 percent, which is worse than refusing: an
    // application cannot tell an invented number from a measured one, so it
    // acts on it. This build performs exactly what it has a proven backend
    // for, which today is the read-only battery gauge and nothing else.
    // Opened once and held for the session, because what it holds is the
    // reading taken before anything was changed. Reopening per request would
    // capture whatever the last application set as though it were the owner's
    // own setting, and the light would never go back.
    let mut backends = Vec::new();
    if kobo_hal::battery::read().is_some() {
        backends.push(Capability::BatteryRead);
    }
    if frontlight.is_some() {
        backends.push(Capability::FrontlightControl);
    }
    let bluetooth = kobo_hal::bluetooth::Bluetooth::open();
    if let Some(radio) = &bluetooth {
        while_beating(watchdog, || radio.settle_inherited_scan());
        backends.push(Capability::BluetoothControl);
    }
    let wifi = kobo_hal::wifi::Wifi::open();
    if wifi.is_some() {
        backends.push(Capability::WifiControl);
        backends.push(Capability::Network);
    }
    // Opened once for the whole session rather than per request, because the
    // sensor's value is in the edges and a reader that is only open while
    // somebody asks sees none of them.
    let mut cover = match kobo_hal::cover::CoverSensor::open() {
        Ok(cover) => {
            backends.push(Capability::CoverSensor);
            Some(cover)
        }
        Err(error) => {
            println!("no cover sensor ({error}); cover reads will be refused");
            None
        }
    };
    backends.push(Capability::Library);
    // Answered by the runtime itself, after asking the owner: see
    // [`kobod::awake`]. Declared here so the battery rule in the services
    // still refuses it on a nearly flat reader before anyone is asked.
    backends.push(Capability::KeepAwake);
    let audio_opener: kobo_hal::audio::StreamOpener = Arc::new(|url, from, cancel| {
        let flow = kobo_net::flow::open(url, from, cancel).map_err(|error| match error {
            // A reader with no route and a service that will not answer are
            // different things everywhere else, but `DeviceError` is the radio
            // vocabulary and has one word for both. Unreachable is the honest
            // one: from the player's point of view the bytes cannot be got.
            kobo_protocol::TaskError::Offline
            | kobo_protocol::TaskError::Unreachable
            | kobo_protocol::TaskError::RateLimited(_) => kobo_protocol::DeviceError::Unreachable,
            kobo_protocol::TaskError::TimedOut => kobo_protocol::DeviceError::TimedOut,
            kobo_protocol::TaskError::NotFound => kobo_protocol::DeviceError::NotFound,
            kobo_protocol::TaskError::TooLarge => kobo_protocol::DeviceError::InvalidInput,
            kobo_protocol::TaskError::Denied => kobo_protocol::DeviceError::Backend,
            // Unreachable today: a plain fetch names no credential, so the
            // runtime never has one to be missing. Spelled out rather than
            // caught by a wildcard so that giving fetch a credential later
            // fails here instead of quietly reporting the wrong thing.
            //
            // A refusal to authenticate is not unreachable in the same way:
            // the host answered, and what it said was that this stream is not
            // for whoever asked.
            kobo_protocol::TaskError::NoCredential | kobo_protocol::TaskError::Unauthorized => {
                kobo_protocol::DeviceError::Authentication
            }
        })?;
        Ok(kobo_hal::audio::StreamPiece {
            start: flow.start,
            total: flow.total,
            ranges: flow.ranges,
            endless: flow.station,
            content_type: flow.content_type,
            address: flow.address,
            body: Box::new(flow.body),
        })
    });
    let audio = kobo_hal::audio::Audio::open(Some(audio_opener));
    if audio.is_some() {
        backends.push(Capability::Audio);
        backends.push(Capability::BluetoothAudio);
    }
    // Some firmware carries the sound half of a radio the reader never had.
    crate::remember_audio(audio.is_some() && bluetooth.is_some());
    let mut services = DeviceServices::new(
        Declared::all(),
        PowerPolicy::DEFAULT,
        Backends::with(backends),
    );
    let mut launch_reported = false;
    if let Some(light) = &frontlight {
        if let Some(percent) = light.percent() {
            services.observe_frontlight(percent);
        }
    }
    // Deliberately already stale, so the first read an application makes is a
    // real measurement rather than the default the services were built with.
    let mut status = StatusSource::new();
    // Before the first screen, so a reader left dark opens dark.
    settle_scheme();
    let mut battery_read_at = Instant::now()
        .checked_sub(BATTERY_INTERVAL)
        .unwrap_or_else(Instant::now);

    // Installed before anything is taken, so there is no window where the
    // process holds the panel and cannot be asked for it back. A failure here
    // is reported and not fatal: without a handler this behaves exactly as it
    // did before, and the recovery watchdog still covers it.
    match kobo_hal::stop::catch_requests() {
        Ok(()) => watch_for_stop_requests(&sender),
        Err(error) => {
            println!("stop requests will not be caught ({error}); kill needs the watchdog");
        }
    }
    watch_for_stale_software(&sender);
    keep_the_cable_link(display.profile().model);
    watch_for_developer(&sender);
    live::watch(&sender);
    let mut tools = live::Desk::default();

    let kernel = kobo_hal::sleep::KernelSleep::open();
    let proven = matches!(
        kernel.as_ref().map(kobo_hal::sleep::KernelSleep::family),
        Some(kobo_hal::sleep::Family::MediaTek)
    );
    // Set up before the first application starts, and held out here, past
    // the loop below, so it is taken down only after every application has
    // been stopped. Taking swap down makes the kernel bring back every page
    // that is in it. With the applications still running those are their
    // pages, read back in under the very pressure that put them there, only
    // to be freed a moment later; and if there is no room for them the
    // swap cannot be taken down at all. Once they have exited there is next
    // to nothing left in it. The readers sleeping in place was measured on
    // are the ones the swap was measured on, so the same word decides its
    // default.
    let swap = SessionSwap::start(kobod::memory::swap_chosen(Path::new(COBALT_ROOT), proven));

    let result = (|| -> Result<String, String> {
        let front = start_application(&mut apps, &mut next_id, &home, whole_screen, &sender)?;
        let mut front = front;
        // Store installation stays bound to the channel whose catalog this
        // session last displayed. Settings may change while Store is
        // backgrounded; resolving the channel again at install time could
        // otherwise install a different version than the one the user saw.
        let mut store_channel = crate::autoupdate::preferences(Path::new(COBALT_ROOT)).channel;
        let mut visited: Vec<String> = Vec::new();
        let mut ceiling = Instant::now() + limits.ceiling;
        let mut last_activity = Instant::now();
        let mut awake_for_others = crate::tailscale::AwakeForOthers::default();
        // Applications the owner let keep the reader awake.
        let mut awake_holds = kobod::awake::Holds::default();
        let mut was_held = false;
        // The battery's warnings and its end. See [`kobod::battery`]. A
        // warning waits here for a panel it may stand on.
        let mut battery_watch = kobod::battery::Watch::default();
        let mut battery_card: Option<kobo_ui::NoticeCard> = None;
        let mut link_failure = None;
        // Set when Back has been handed to an application that asked for it,
        // and cleared by the next screen that application draws. The reader's
        // way out is never left waiting on an application: if this is still
        // set when its grace expires, the launcher is shown regardless.
        let navigation_started = Instant::now();
        let mut back_offered = kobod::navigation::BackOffer::default();
        let mut home_restarts = kobod::navigation::HomeRestarts::default();
        let mut scroll_drag = None;
        let mut pressed: Option<Press> = None;
        // A released control is restored with the application's answer when
        // that answer arrives promptly. If it does not, this deadline makes
        // the release visible on its own instead of leaving a key held down
        // while an application works or fails.
        let mut release_due: Option<(Instant, kobo_ui::Rect)> = None;
        // What the finger now down would mark: the part of a drawn page a
        // tap answers from, once it is known to be a tap, and what a hold
        // answers from, once it has been held for long enough.
        let mut tap_mark: Option<(kobo_ui::Rect, kobo_ui::DisplayMetrics)> = None;
        let mut hold_mark: Option<(kobo_ui::Rect, kobo_ui::DisplayMetrics)> = None;
        // When and where the finger landed, for telling a tap from a hold.
        let gesture_started = Instant::now();
        let mut holds = kobo_hal::gesture::HoldTracker::default();
        // A held word being drawn out across more words: the finger it
        // follows, the run reached but not yet on the panel with when the
        // panel last took one, and, once the finger has lifted, when the wash
        // it left is taken off if the application has not drawn by then.
        let mut sweeper = kobod::sweep::Sweeper::default();
        let mut travels = kobod::swipe::Swiper::default();
        let mut pinch_steps = None;
        let mut wash_pending: Option<kobo_ui::TextSweep> = None;
        let mut washed_at = Instant::now();
        let mut wash_due: Option<Instant> = None;
        // The page as it was before the run was drawn on it, and the lines of
        // the run inverted on it now, in panel coordinates.
        let mut wash_base: Option<Surface> = None;
        let mut washed_lines: Vec<kobo_ui::Rect> = Vec::new();
        // Updates the background checker found, held until the panel has been
        // quiet long enough to apply them. A newer report replaces an older
        // one outright: the newer one was computed against newer facts.
        let mut pending_updates: Option<crate::autoupdate::Plan> = None;
        // Whether a part of one is being applied on its own thread now.
        let mut updating: Option<Instant> = None;
        // How many requests are waiting on the network beside the loop, and
        // since when there has been at least one.
        let mut answering: usize = 0;
        let mut answering_since: Option<Instant> = None;
        // And how many are reading the card there, and since when.
        let mut reading: usize = 0;
        let mut reading_since: Option<Instant> = None;
        let mut cover_sleep = CoverSleep::default();
        let mut power = kobod::power::Power::default();
        let mut power_button = kobod::power::Button::default();
        // Set to drop the rest of a gesture, through the finger lifting:
        // one that woke the panel and was spent doing so, or one that was
        // under way when a key put a different screen on the panel, whose
        // lift would otherwise land on a screen the finger never chose.
        let mut swallow_gesture = false;
        let mut finger_down = false;
        // Whether the last look at the queue found nothing in it, which the
        // list of open applications waits for before it is drawn. See
        // [`kobod::switcher::Switcher::tick`].
        let mut quiet = false;
        // Sleeping under the session instead of handing the reader back to
        // sleep. Only on a reader of a family it knows, and only when the
        // owner chose it or, with no choice made, when that family is one it
        // has been measured on; otherwise every sleep is a handback, as before.
        // The first line a session leaves in the journal, so what follows
        // is read against the version and the reader it came from.
        say(&format!(
            "Cobalt {} session started{}",
            env!("CARGO_PKG_VERSION"),
            read_identity().map_or_else(String::new, |identity| format!(
                " on {} (firmware {})",
                identity.model, identity.firmware
            ))
        ));
        if let Err(error) =
            kobod::power::note_sleep_in_place_default(Path::new(COBALT_ROOT), proven)
        {
            trace(&format!(
                "the sleep default was not noted for Settings: {error}"
            ));
        }
        let kernel_sleep = if kobod::power::sleep_in_place_chosen(Path::new(COBALT_ROOT), proven) {
            say(
                match kernel.as_ref().map(kobo_hal::sleep::KernelSleep::family) {
                    Some(kobo_hal::sleep::Family::MediaTek) => "sleeping in place is on",
                    // Said in the log so a report from one of these readers
                    // is read knowing it is the first.
                    Some(kobo_hal::sleep::Family::Imx { .. }) => {
                        "sleeping in place is on; it has not been tried on this kind of reader before"
                    }
                    None => {
                        "sleeping in place was chosen, but this reader cannot; it is handed back to sleep"
                    }
                }
            );
            kernel
        } else {
            None
        };
        let mut in_place_spent = false;
        if kernel_sleep.is_some() {
            prepare_default_sleeping_picture_soon(
                usize::try_from(whole_screen.width).unwrap_or(0),
                usize::try_from(whole_screen.height).unwrap_or(0),
                display.colour().is_some(),
            );
        }
        // How long an untouched reader waits before it sleeps in place, the
        // owner's choice in Settings. Read again every heartbeat, so a change
        // made in Settings counts in this session. A reader that hands back
        // keeps the hour of [`IDLE_LIMIT`]: leaving Cobalt costs the owner a
        // restart, and sleeping in place costs nothing to come back from.
        let mut sleep_after = kobod::power::sleep_after(Path::new(COBALT_ROOT));
        let mut sleep_after_read = Instant::now();
        let mut wake_watch = kobod::power::WakeWatch::default();
        let mut wallpaper = desk::Clock::default();
        // News for the owner, and the card announcing it. See
        // [`kobod::notices`]. The card is in `status.notice` while it is up.
        let mut notices = kobod::notices::Notices::open(&Path::new(COBALT_ROOT).join(NOTICES));
        let mut notice_up: Option<(Instant, kobod::notices::Opens)> = None;
        let mut notices_read_at: Option<Instant> = None;
        // Until an application has drawn a page, that page replaces the
        // splash, whatever else came up on top of it in the meantime.
        let mut over_splash = loading.is_some();
        // Whether the reader has slept since the last card, so news that came
        // in meanwhile can say so.
        let mut slept = false;
        // The launcher that has been sent the list, by identity: a launcher
        // that ended and started again has to be told again.
        let mut told_launcher: Option<u64> = None;

        loop {
            let now = Instant::now();
            let navigation_millis =
                u64::try_from(navigation_started.elapsed().as_millis()).unwrap_or(u64::MAX);
            // Reported from the loop rather than from a thread, so this says
            // the runtime is still serving the panel rather than merely that
            // the process has not been reaped.
            watchdog.beat();
            wallpaper.expire(now);
            if let Some(radio) = bluetooth.as_ref().filter(|radio| radio.scan_expired(now)) {
                while_beating(watchdog, || radio.stop_scan());
            }
            if let Some(dots) = &mut loading {
                // Anything else on the panel ends them: the launcher's first
                // screen, which is what they were waiting for, or any other
                // application's, a notice, or the reader going to sleep.
                if apps.iter().any(|hosted| hosted.painted > 0)
                    || notice_up.is_some()
                    || power.state() != kobod::power::State::Awake
                {
                    loading = None;
                } else if now >= dots.next {
                    if let Err(error) = dots.step(&mut panel, display, whole_screen, now) {
                        trace(&format!("the loading dots stopped: {error}"));
                        loading = None;
                    }
                }
            }
            panel.catch_up(display, whole_screen, &surface)?;
            // The moment a hold counts, what it is on changes, so the owner
            // knows to lift the finger. The menu comes on the lift, and with
            // nothing to say so people went on holding, or let go early.
            if holds
                .ripens_at()
                .is_some_and(|at| finger_down && since(gesture_started) >= at)
            {
                if let Some((rect, metrics)) = hold_mark.take() {
                    // Undo the exact press, even when the hold region is narrower.
                    let (rect, metrics) = hold_feedback(pressed.as_ref(), rect, metrics);
                    surface.invert_press(rect, &metrics);
                    panel.paint_feedback(display, whole_screen, &surface, rect)?;
                    // One already marked under the finger goes back to how it
                    // was, which is as plain a change as the other.
                    pressed = if pressed.is_some() {
                        None
                    } else {
                        Some(Press {
                            target: rect,
                            mark: rect,
                            metrics,
                            kind: FeedbackKind::Control,
                        })
                    };
                }
            }
            if release_due.is_some_and(|(deadline, _)| now >= deadline) {
                let (_, damage) = release_due.take().expect("release deadline existed");
                panel.paint_feedback(display, whole_screen, &surface, damage)?;
            }
            // A finger that has rested on one place long enough to be a hold.
            // On a word of a screen that takes sweeps, the word is washed now,
            // with the finger still down, so the reader sees the hold take
            // before deciding where to draw it. Anywhere else it is left to be
            // read on the lift, as holds always were.
            if let Some((x, y)) = sweeper.ripe(since(gesture_started)) {
                let shown = index_of(&apps, front).and_then(|index| {
                    shown_layout(&apps[index], &home, &mut status, display, x, y)
                });
                let begun = if let Some((layout, x, y)) = shown {
                    sweeper.begin(&layout, x, y)
                } else {
                    sweeper.dropped();
                    None
                };
                if begun.is_some() {
                    if let Some(press) = pressed.take() {
                        let rect = press.undo(&mut surface);
                        panel.paint_feedback(display, whole_screen, &surface, rect)?;
                    }
                    release_due = None;
                    wash_pending = None;
                    washed_at = now;
                    let base = wash_base.insert(surface.clone());
                    washed_lines.clear();
                    let lines = run_on_panel(&sweeper, &apps, front);
                    draw_run(
                        display,
                        whole_screen,
                        &mut surface,
                        &mut panel,
                        base,
                        &mut washed_lines,
                        lines,
                    )?;
                }
            }
            // Where the finger has got to, at most as often as the panel can
            // show it. Every movement is read as it arrives, which is cheap,
            // and only the latest run is drawn, so a finger that outruns the
            // panel is caught up with rather than followed step by step.
            if sweeper.is_drawing() && now >= washed_at + WASH_STEP && wash_pending.take().is_some()
            {
                washed_at = now;
                if let Some(base) = &wash_base {
                    let lines = run_on_panel(&sweeper, &apps, front);
                    draw_run(
                        display,
                        whole_screen,
                        &mut surface,
                        &mut panel,
                        base,
                        &mut washed_lines,
                        lines,
                    )?;
                }
            }
            if wash_due.is_some_and(|due| now >= due) {
                wash_due = None;
                repaint(
                    &mut apps,
                    front,
                    display,
                    whole_screen,
                    &mut surface,
                    &mut panel,
                    &home,
                    &mut status,
                )?;
            }
            // The band is the only thing on the panel that changes without
            // anybody touching it, so the loop has to notice it on its own.
            // Repainting is conditional on the reading having moved, and the
            // frame planner declines an identical frame anyway, so a session
            // sitting still costs nothing beyond reading four small files.
            // Audio playback proves the Bluetooth sink present or gone as it
            // opens and loses it; that is free to ask and moves the mark.
            let sink_moved = status.observe_audio_sink(
                audio
                    .as_ref()
                    .and_then(kobo_hal::audio::Audio::sink_evidence),
            );
            if status.poll() || sink_moved {
                repaint(
                    &mut apps,
                    front,
                    display,
                    whole_screen,
                    &mut surface,
                    &mut panel,
                    &home,
                    &mut status,
                )?;
            }
            // The keep-awake holds follow the battery the band shows, read
            // at the band's cadence and so at no cost of its own. A hold
            // checked only when it was asked for outlived the battery: a
            // frame granted at 23 percent was still awake at 13.
            if let Some((percent, charging)) = status.battery() {
                match battery_watch.observe(percent, charging, now) {
                    Some(kobod::battery::Call::Warn(percent)) => {
                        trace(&format!(
                            "battery {percent}% and not charging; warning the owner"
                        ));
                        battery_card = Some(kobod::battery::card(percent));
                    }
                    Some(kobod::battery::Call::Empty) => {
                        say(&format!(
                            "battery {percent}% and not charging; ending the session to power off"
                        ));
                        BATTERY_EMPTY.store(true, AtomicOrdering::Release);
                        // A sleep already being prepared is called off
                        // first. An application answers each question to
                        // save once, and may have answered that one before
                        // more was typed, so the save is asked afresh under
                        // a generation of its own.
                        if let Some(effect) = power.abort(kobod::power::Refusal::Busy) {
                            apply_power_effect(&mut apps, effect)?;
                        }
                        let ended = end_for_battery(
                            &mut apps,
                            &mut awake_holds,
                            &events,
                            power.generation().saturating_add(1),
                            &visited,
                            percent,
                        );
                        if let Err(error) = show_battery_empty(display, whole_screen) {
                            trace(&format!("could not show the empty battery screen: {error}"));
                        }
                        return Ok(ended);
                    }
                    None => {}
                }
                // A charger answers the warning, so one still waiting is not
                // shown and one that is up goes at the next pass.
                if charging {
                    battery_card = None;
                    if let Some((until, kobod::notices::Opens::Battery)) = notice_up.as_mut() {
                        *until = now;
                    }
                }
                if let Some(turn) = awake_holds.observe_battery(percent, charging) {
                    if awake_holds.any_agreed() {
                        trace(&match turn {
                            kobod::awake::Turn::Ended => {
                                format!("keep-awake holds end: battery {percent}% and not charging")
                            }
                            kobod::awake::Turn::Restored => format!(
                                "keep-awake holds back: battery {percent}%{}",
                                if charging { " and charging" } else { "" }
                            ),
                        });
                    }
                }
            }
            // Neither is started until the launcher is up. Each checks and
            // starts a program of tens of megabytes, on the one core the
            // launcher is drawing its first screen with, and Tailscale held
            // that screen back by a second. A session with no launcher to
            // wait for goes ahead without it.
            if launch_reported || launch_started.elapsed() > SERVICES_WAIT {
                sync_windows.tend(status.online());
                tailscale.tend(status.online());
            }
            // Only while the reader is awake. A reader going to sleep takes
            // its network down, and one waking brings up a link that has
            // forgotten what it was listening for, so the printer is stopped
            // on the way down and started afresh on the way up.
            let awake = power.state() == kobod::power::State::Awake;
            print_service.tend(status.online() && awake);
            // A device asking to print waits on the owner. The question
            // goes over whatever is in front, and follows the owner there.
            let sender_question = if awake && status.switcher.is_none() {
                print_service.desk().asking(now)
            } else {
                None
            };
            let question_was_up =
                index_of(&apps, front).is_some_and(|index| apps[index].asking_sender.is_some());
            if place_sender_question(&mut apps, front, sender_question.as_ref()) {
                pressed = None;
                release_due = None;
                // Cleaned only on the way down, as a notice card is, so the
                // dialog leaves no outline. Cleaning on the way up flashed
                // every tile of the launcher in turn, since a dialog over a
                // paged screen moves what is under it, and the owner took it
                // for something tapping the icons.
                if question_was_up {
                    panel.clean_next();
                }
                repaint(
                    &mut apps,
                    front,
                    display,
                    whole_screen,
                    &mut surface,
                    &mut panel,
                    &home,
                    &mut status,
                )?;
            }
            if !awake {
                slept = true;
            }
            // The inbox is read on the band's cadence: one listing of an empty
            // folder every two seconds, which is nothing beside the band.
            if notices_read_at.is_none_or(|at| now.saturating_duration_since(at) >= STATUS_POLL) {
                notices_read_at = Some(now);
                let (arrived, discarded) = notices.collect(kobod::notices::now_millis());
                if arrived + discarded > 0 {
                    trace(&format!(
                        "notices: {arrived} arrived, {discarded} discarded"
                    ));
                }
                if arrived > 0 {
                    tell_launcher(&mut apps, &home, &notices, false)?;
                }
            }
            // News waits while the owner is choosing an application: a card
            // over the list would be a second thing asking to be read.
            let notice_room =
                if power.state() == kobod::power::State::Awake && status.switcher.is_none() {
                    index_of(&apps, front).map_or(kobod::notices::Room::Hold, |index| {
                        let app = &apps[index];
                        kobod::notices::room_on(app.screen.as_ref(), app.typing.is_some())
                    })
                } else {
                    kobod::notices::Room::Hold
                };
            let battery_room =
                kobod::notices::room_for(&kobod::notices::Opens::Battery, notice_room);
            let battery_up = matches!(
                notice_up,
                Some((
                    _,
                    kobod::notices::Opens::Battery | kobod::notices::Opens::LinkUnavailable
                ))
            );
            if link_failure.is_some_and(|owner| owner != front) {
                link_failure = None;
            }
            if notice_up.as_ref().is_some_and(|(until, opens)| {
                kobod::notices::room_for(opens, notice_room) != kobod::notices::Room::Show
                    || now >= *until
            }) {
                notice_up = None;
                notices.card_gone();
                status.notice = None;
                status.battery_card = false;
                panel.clean_next();
                repaint(
                    &mut apps,
                    front,
                    display,
                    whole_screen,
                    &mut surface,
                    &mut panel,
                    &home,
                    &mut status,
                )?;
            } else if (battery_card.is_some() || (link_failure.is_some() && !battery_up))
                && battery_room == kobod::notices::Room::Show
            {
                // Over news, if a card of news is up: the battery is the more
                // pressing, and the news stays in the list.
                notices.card_gone();
                let (card, opens) = if let Some(card) = battery_card.take() {
                    (card, kobod::notices::Opens::Battery)
                } else {
                    link_failure = None;
                    (
                        kobo_ui::NoticeCard {
                            glyph: kobo_ui::Glyph::App,
                            heading: "Browse unavailable".into(),
                            line: "Install or update Browse in the Store.".into(),
                        },
                        kobod::notices::Opens::LinkUnavailable,
                    )
                };
                status.notice = Some(card);
                status.battery_card = true;
                notice_up = Some((
                    now + Duration::from_millis(kobod::notices::SHOWN_FOR_MS),
                    opens,
                ));
                pressed = None;
                release_due = None;
                repaint(
                    &mut apps,
                    front,
                    display,
                    whole_screen,
                    &mut surface,
                    &mut panel,
                    &home,
                    &mut status,
                )?;
            } else if notices.waiting() && !battery_up {
                match notice_room {
                    kobod::notices::Room::Quiet => notices.keep_quiet(),
                    kobod::notices::Room::Hold => {}
                    kobod::notices::Room::Show => {
                        if let Some(shown) = notices.announce(slept, notice_mark) {
                            slept = false;
                            status.notice = Some(shown.card);
                            status.battery_card = false;
                            notice_up = Some((
                                now + Duration::from_millis(kobod::notices::SHOWN_FOR_MS),
                                shown.opens,
                            ));
                            pressed = None;
                            release_due = None;
                            repaint(
                                &mut apps,
                                front,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                        }
                    }
                }
            }
            // The sensor can have queued a close and an open while the
            // panel was busy. Deliver both before deciding whether to sleep.
            if cover_sleep.read(cover.as_mut(), &mut apps, front)? {
                wake_watch.owner();
                if let Some(effect) = power.wake(kobod::power::WakeReason::Cover) {
                    apply_power_effect(&mut apps, effect)?;
                }
                last_activity = now;
                ceiling = now + limits.ceiling;
            }
            // Closing a cover can ask for sleep in place, never a restart.
            // Retry a refusal, because one that passes in a moment would
            // otherwise leave the reader awake inside it.
            if kernel_sleep.is_none()
                || in_place_spent
                || power.state() != kobod::power::State::Awake
            {
                cover_sleep.clear();
            } else if let Some(since) = cover_sleep.ready(Instant::now()) {
                match begin_power(
                    &mut power,
                    &apps,
                    navigation_millis,
                    kobod::power::SleepReason::Cover,
                    power_conditions(&apps, touch, kobo_hal::power_source::read(), Asker::Owner),
                ) {
                    Ok(effect) => {
                        cover_sleep.clear();
                        say("the cover was closed; going to sleep");
                        apply_power_effect(&mut apps, effect)?;
                        if finger_down {
                            let _ = sender.send(Event::Touch(TouchEvent::Cancel, Instant::now()));
                        }
                    }
                    Err(reason) if since.elapsed() >= COVER_ASKS_FOR => {
                        cover_sleep.clear();
                        say(&format!(
                            "the cover was closed, and the reader could not sleep: {reason:?}"
                        ));
                    }
                    Err(_) => {}
                }
            }
            // A book playing is somebody listening. It restarts the idle
            // clock as a tap would, and it moves the ceiling on: the ceiling
            // exists to end a wedged session, and a session that is
            // delivering sound every fifty milliseconds is not wedged.
            if audio
                .as_ref()
                .is_some_and(kobo_hal::audio::Audio::is_playing)
            {
                last_activity = now;
                ceiling = now + limits.ceiling;
            }
            // A reader other devices are sending their traffic through is in
            // use with nobody touching it, so neither limit ends the session
            // under them. The idle clock itself is left running: it is also
            // what lets a found update be applied to a quiet panel, and a
            // reader held for a week should still get those.
            let held = awake_for_others.holds(now);
            if now.saturating_duration_since(sleep_after_read) >= BEAT_INTERVAL {
                sleep_after = kobod::power::sleep_after(Path::new(COBALT_ROOT));
                sleep_after_read = now;
            }
            let idle_limit = if kernel_sleep.is_some() && !in_place_spent {
                sleep_after
            } else {
                limits.idle
            };
            if held != was_held {
                was_held = held;
                trace(if held {
                    "staying open: other devices send traffic through this reader"
                } else {
                    "no longer staying open for other devices"
                });
            }
            if held {
                ceiling = now + limits.ceiling;
            }
            // The application in front holding sleep off, with the owner's
            // yes. The power button and the cover still put the reader to
            // sleep, as the question says.
            let app_holds = index_of(&apps, front)
                .is_some_and(|index| awake_holds.holds(&apps[index].name, now));
            // A computer driving the reader asked for the same, and is held
            // to the same hour and the same battery floor. The switch is
            // read again while its hold stands, so turning developer mode
            // off lets the reader sleep without waiting the hold out.
            let developer_holds = awake_holds.holds(kobod::developer::HOLD_NAME, now) && {
                let on = kobod::developer::enabled(Path::new(COBALT_ROOT));
                if !on {
                    awake_holds.release(kobod::developer::HOLD_NAME);
                }
                on
            };
            let app_holds = app_holds || developer_holds;
            // It moves the ceiling on as well as the idle limit. Waiting for
            // the idle limit alone, a frame on a shelf that the owner had
            // agreed to keep awake still went back to the Kobo home screen
            // two hours after the last touch, which is the one thing a
            // picture frame must not do. The ceiling is for a session keeping
            // itself awake with nobody's consent; this one has it, renewed at
            // least hourly, and the hold lapses within the hour once the
            // application stops asking, after which both limits count again.
            ceiling = session_ceiling(ceiling, now, app_holds, limits.ceiling);
            if now >= ceiling {
                return Ok(finish(
                    &apps,
                    &visited,
                    &format!("the {} session limit was reached", describe(limits.ceiling)),
                ));
            }
            let idle_at = last_activity + idle_limit;
            // A package being written in the background holds the idle limit
            // off too, for a while: sleeping takes Wi-Fi from under its
            // download, and the package would then wait for the next check.
            // So does anything the owner asked for that is still waiting on
            // the network: an install they are watching is not idleness.
            let writing_update = updating.is_some_and(|since| since.elapsed() < UPDATE_HOLDS_SLEEP)
                || answering_since.is_some_and(|since| since.elapsed() < UPDATE_HOLDS_SLEEP);
            if now >= idle_at
                && !held
                && !app_holds
                && !writing_update
                && power.state() == kobod::power::State::Awake
            {
                // Nothing has come from the panel for the whole idle limit,
                // so whatever it is still said to be touched by is no finger.
                // Left alone it would keep the reader awake until its
                // battery ran out.
                if touch.1.forget() {
                    say("forgot a touch that never ended");
                }
                match begin_power(
                    &mut power,
                    &apps,
                    navigation_millis,
                    kobod::power::SleepReason::Idle,
                    power_conditions(
                        &apps,
                        touch,
                        kobo_hal::power_source::read(),
                        Asker::idle(kernel_sleep.is_some() && !in_place_spent),
                    ),
                ) {
                    Ok(effect) => {
                        apply_power_effect(&mut apps, effect)?;
                    }
                    Err(reason) => {
                        say(&format!("idle handback deferred: {reason:?}"));
                        last_activity = now;
                    }
                }
            }
            // A reader that woke from sleeping in place with nobody there goes
            // back to sleep soon, rather than after the idle limit.
            if let Some(again) = wake_watch.due(navigation_millis) {
                if again == kobod::power::Again::GiveUp {
                    say("the reader kept waking with nobody there; it is handed back to sleep from now on");
                    in_place_spent = true;
                }
                if power.state() == kobod::power::State::Awake {
                    say("woke with nobody there; sleeping again");
                    match begin_power(
                        &mut power,
                        &apps,
                        navigation_millis,
                        kobod::power::SleepReason::Idle,
                        power_conditions(
                            &apps,
                            touch,
                            kobo_hal::power_source::read(),
                            Asker::idle(kernel_sleep.is_some() && !in_place_spent),
                        ),
                    ) {
                        Ok(effect) => {
                            apply_power_effect(&mut apps, effect)?;
                        }
                        Err(reason) => say(&format!("sleeping again deferred: {reason:?}")),
                    }
                }
            }
            // Updates found in the background are begun only on a panel
            // nobody is using: enough quiet has passed since the last touch,
            // and the battery can afford the writes. One package goes at a
            // time, on a thread of its own, and the rest wait until that one
            // is done and the panel is quiet again. This loop goes on reading
            // the panel and the buttons meanwhile. It used to apply each
            // package itself, and a reader picked up in that time answered
            // nothing until the package was written.
            let showing = index_of(&apps, front).map(|index| apps[index].name.as_str());
            if updating.is_none()
                && pending_updates
                    .as_ref()
                    .is_some_and(|plan| plan.can_go_on(showing))
                && power.state() == kobod::power::State::Awake
                && now.saturating_duration_since(last_activity) >= AUTO_UPDATE_QUIET
                && auto_update_battery_permits()
            {
                if let Some(mut plan) = pending_updates.take() {
                    let showing = showing.map(str::to_owned);
                    let done = sender.clone();
                    updating = Some(now);
                    thread::spawn(move || {
                        let updated = apply_next_update(&mut plan, showing.as_deref());
                        let _ = done.send(Event::Updated(Applied {
                            rest: plan,
                            updated,
                        }));
                    });
                }
            }
            // An application that was offered Back and drew nothing has had
            // its turn. This is what keeps the guarantee: the way out belongs
            // to the reader whatever the application does or fails to do.
            if back_offered.take_expired(front, navigation_millis) {
                trace("the application did not answer back, leaving anyway");
                let Some(home_id) = id_of_path(&apps, &home) else {
                    return Ok(finish(&apps, &visited, "the launcher is gone"));
                };
                front = switch_to(
                    &mut apps,
                    front,
                    home_id,
                    display,
                    whole_screen,
                    &mut surface,
                    &mut panel,
                    &home,
                    &mut status,
                )?;
            }
            // The list of open applications is drawn once its shortcut has
            // been held past the grace, and that is when the application it
            // covers has its picture taken. It is put away unasked when what
            // it lists is no longer what is running, or the reader is going
            // to sleep: a list that offered an application that has ended
            // would be offering nothing.
            if let Some(mut open) = status.switcher.take() {
                use kobod::switcher::Outcome;
                let overtaken = open.front() != front
                    || open.ids().any(|id| index_of(&apps, id).is_none())
                    || power.state() != kobod::power::State::Awake;
                let outcome = if overtaken {
                    Outcome::PutAway
                } else {
                    open.tick(navigation_millis, quiet)
                };
                // The list going up or coming down under a finger that is
                // already on the panel.
                let replaces = outcome == Outcome::Draw || open.replaces_screen(outcome);
                if outcome == Outcome::Draw {
                    // The list is mostly bare paper laid over whatever was
                    // there, which is the page that shows an old screen
                    // through it most. It is drawn once, for looking at, so
                    // it is worth the one clean refresh. Moving along it
                    // afterwards is not.
                    panel.clean_next();
                    lift_press(&mut pressed, &mut surface);
                    if let Some(preview) = index_of(&apps, front)
                        .and_then(|index| picture_of(&mut apps[index], &surface))
                    {
                        open.picture(front, preview);
                    }
                    // The surface is about to be drawn over with the list,
                    // so it is free to draw a stale application on first.
                    for app in apps.iter_mut().filter(|app| app.id != front && app.redrawn) {
                        if let Some(preview) =
                            picture_redrawn(app, &home, display, &mut surface, &mut status)
                        {
                            open.picture(app.id, preview);
                        }
                    }
                }
                status.switcher = Some(open);
                if outcome != Outcome::Nothing {
                    lift_press(&mut pressed, &mut surface);
                    release_due = None;
                    swallow_gesture |= replaces && finger_down;
                    front = settle_switcher(
                        outcome,
                        &mut apps,
                        front,
                        display,
                        whole_screen,
                        &mut surface,
                        &mut panel,
                        &home,
                        &mut status,
                    )?;
                }
            }
            // Whichever comes first, and never longer than one heartbeat, so a
            // session nobody is touching still proves it is alive.
            let wait = ceiling
                .saturating_duration_since(now)
                .min(if power.state() == kobod::power::State::Preparing {
                    Duration::from_millis(50)
                } else if held || app_holds {
                    // The idle limit is not being waited for, and a limit
                    // already passed would otherwise make this no wait at all.
                    BEAT_INTERVAL
                } else {
                    (last_activity + idle_limit).saturating_duration_since(now)
                })
                .min(BEAT_INTERVAL)
                // So a charger pulled out while nobody is touching the panel
                // is noticed in seconds rather than at the next heartbeat.
                .min(STATUS_POLL)
                .min(cover_sleep.wait(Instant::now()))
                .min(
                    back_offered
                        .remaining(navigation_millis)
                        .unwrap_or(BEAT_INTERVAL),
                )
                .min(
                    holds
                        .ripens_at()
                        .filter(|_| finger_down && hold_mark.is_some())
                        .map_or(BEAT_INTERVAL, |at| {
                            Duration::from_millis(at.saturating_sub(since(gesture_started)))
                        }),
                )
                .min(release_due.map_or(BEAT_INTERVAL, |(deadline, _)| {
                    deadline.saturating_duration_since(now)
                }))
                // So a first screen kept aside is drawn when it is due.
                .min(
                    apps.iter()
                        .filter_map(|app| app.opening.wait(now))
                        .min()
                        .unwrap_or(BEAT_INTERVAL),
                )
                .min(sweeper.due().map_or(BEAT_INTERVAL, |due| {
                    Duration::from_millis(due.saturating_sub(since(gesture_started)))
                }))
                .min(if wash_pending.is_some() {
                    (washed_at + WASH_STEP).saturating_duration_since(now)
                } else {
                    BEAT_INTERVAL
                })
                .min(wash_due.map_or(BEAT_INTERVAL, |due| due.saturating_duration_since(now)))
                .min(notice_up.as_ref().map_or(BEAT_INTERVAL, |(until, _)| {
                    until.saturating_duration_since(now)
                }))
                .min(loading.as_ref().map_or(BEAT_INTERVAL, |dots| {
                    dots.next.saturating_duration_since(now)
                }))
                // So the list is drawn when its grace runs out rather than
                // at whatever wakes the loop next.
                .min(
                    status
                        .switcher
                        .as_ref()
                        .and_then(|open| open.due(navigation_millis))
                        .unwrap_or(BEAT_INTERVAL),
                );
            tools.connection(
                now,
                power.state() == kobod::power::State::Awake && !finger_down,
            );
            if tools.saving_for_storage() {
                if power.state() == kobod::power::State::Awake {
                    tools.storage_cancelled();
                }
            } else if (tools.busy() || tools.typing())
                && power.state() != kobod::power::State::Awake
            {
                tools.stop();
            }
            if tools.refresh(&mut panel, &surface, &touch.1)
                && (power.state() == kobod::power::State::Awake || tools.saving_for_storage())
            {
                panel.paint(display, whole_screen, &surface)?;
            }
            // A live tool takes both fingers for itself, so no page follows them.
            let follow = !tools.busy()
                && status.switcher.is_none()
                && index_of(&apps, front).is_some_and(|i| {
                    takes_swipes(&apps[i])
                        && apps[i].screen.as_ref().is_some_and(Screen::tracks_picture)
                });
            if pinch_steps != Some(follow) {
                touch.1.set_pinch_steps(follow);
                pinch_steps = Some(follow);
            }
            let wait = if tools.music() {
                wait.min(Duration::from_millis(6))
            } else {
                wait
            };
            // A first screen that is due comes before anything new, by the way
            // every other screen comes, so nothing its application drew since
            // can be put under it.
            let kept = apps
                .iter_mut()
                .find_map(|app| app.opening.due(now).map(|screen| (app.id, screen)));
            let arrived = match kept {
                Some((id, screen)) => Ok(Event::App(
                    id,
                    Box::new(Frame {
                        version: kobo_protocol::VERSION,
                        request_id: 0,
                        message: Message::SetScreen(screen),
                    }),
                )),
                None => events.recv_timeout(wait),
            };
            let next = match arrived {
                Ok(Event::SimulatedTouch(..)) if tools.sending_keys() => continue,
                Ok(Event::SimulatedTouch(event, at)) => Ok(Event::Touch(event, at)),
                other => other,
            };
            let received = match next {
                Ok(Event::Live(request)) => {
                    let answer = if power.state() == kobod::power::State::Awake {
                        tools.request(request.0, surface.width, surface.height)
                    } else {
                        "closed"
                    };
                    let _ = request.1.send(answer);
                    continue;
                }
                Ok(Event::LiveKey(key, done)) => {
                    let allowed = tools.typing()
                        && power.state() == kobod::power::State::Awake
                        && index_of(&apps, front).is_some_and(|i| {
                            !matches!(&apps[i].typing, Some(TextField::Open(_, field, _))
                                if field.kind() == kobo_ui::FieldKind::Secret)
                        });
                    if done.send(allowed).is_err() || !allowed {
                        continue;
                    }
                    Ok(Event::Key(key))
                }
                Ok(Event::Touch(event, _)) if tools.busy() => {
                    last_activity = Instant::now();
                    if tools.saving_for_storage() {
                        continue;
                    }
                    tools.touch(event, surface.width, surface.height);
                    if tools.saving_for_storage() {
                        // Cobalt runs off the very partition to be exported.
                        // Save through the app protocol, release USB and let
                        // the stock Connect dialog own the actual transfer.
                        match begin_power(
                            &mut power,
                            &apps,
                            navigation_millis,
                            kobod::power::SleepReason::FullStorage,
                            power_conditions(
                                &apps,
                                touch,
                                kobo_hal::power_source::read(),
                                Asker::Owner,
                            ),
                        ) {
                            Ok(effect) => {
                                apply_power_effect(&mut apps, effect)?;
                            }
                            Err(_) => tools.storage_cancelled(),
                        }
                    }
                    continue;
                }
                Ok(Event::Key(_)) if tools.busy() => continue,
                other => other,
            };
            quiet = matches!(received, Err(RecvTimeoutError::Timeout));
            match received {
                Ok(Event::Live(_) | Event::LiveKey(..) | Event::SimulatedTouch(..)) => continue,
                Ok(Event::Stopping(number)) => {
                    return Ok(finish(
                        &apps,
                        &visited,
                        &format!(
                            "{} arrived, so the panel and the reader go back the ordinary way",
                            kobo_hal::stop::name(number)
                        ),
                    ));
                }
                // Both fall through to the drain below rather than continuing.
                // A heartbeat is a second chance to deliver a result, and a
                // wake is the first: the drain is the only delivery path.
                Err(RecvTimeoutError::Timeout) | Ok(Event::TaskReady) => {}
                // What was held is painted at the top of the loop.
                Ok(Event::PanelFree) => continue,
                Ok(Event::AutoUpdate(plan)) => {
                    pending_updates = Some(plan);
                }
                // Answered from what the loop already holds, and nothing
                // about the session changes for a question about the
                // screen. The asker has stopped waiting if this is late,
                // and an answer nobody is waiting for is dropped.
                Ok(Event::Developer(request, reply)) => {
                    let answer = match request {
                        DeveloperRequest::Screen => {
                            let shown = match status.switcher.take() {
                                Some(open) => {
                                    let page = open.drawn().then(|| {
                                        let (screen, chrome, orientation, turn) =
                                            switcher_page(&open, &apps, display, &mut status);
                                        describe_shown(
                                            "the list of open applications",
                                            &screen,
                                            &chrome,
                                            orientation,
                                            turn,
                                        )
                                    });
                                    status.switcher = Some(open);
                                    page
                                }
                                None => None,
                            };
                            shown.unwrap_or_else(|| {
                                describe_front(
                                    &apps,
                                    front,
                                    &home,
                                    &mut status,
                                    appearance_of(display),
                                )
                            })
                        }
                        DeveloperRequest::Awake(seconds) => {
                            match awake_holds.confirm(
                                kobod::developer::HOLD_NAME,
                                seconds,
                                Instant::now(),
                            ) {
                                Some(held) => kobod::developer::answer_ok(&format!(
                                    "awake for {} seconds",
                                    held.as_secs()
                                )),
                                None => kobod::developer::answer_error(
                                    "The battery is too low to hold the reader awake.",
                                ),
                            }
                        }
                    };
                    let _ = reply.send(answer);
                }
                #[cfg(unix)]
                Ok(Event::Asked(app, request_id, key, value)) => {
                    if let Some(index) = index_of(&apps, app) {
                        let result = kobo_protocol::StoreResult::Loaded { key, value };
                        let _ = reply(&mut apps[index], request_id, Message::StoreResult(result));
                    }
                }
                Ok(Event::Answered(answer)) => {
                    match answer.from {
                        Beside::Card => {
                            reading = reading.saturating_sub(1);
                            if reading == 0 {
                                reading_since = None;
                            }
                        }
                        Beside::Network => {
                            answering = answering.saturating_sub(1);
                            if answering == 0 {
                                answering_since = None;
                            }
                            // The owner was waiting on this, so the idle
                            // limit counts from the answer and not from the
                            // tap before it.
                            last_activity = Instant::now();
                        }
                    }
                    if let Some(channel) = answer.refreshed {
                        store_channel = channel;
                    }
                    if let Some(id) = answer.stop.as_deref() {
                        stop_named_application(&mut apps, id);
                        // Once it has stopped, so that it cannot save again
                        // behind its own removal.
                        crate::finish_removal(Path::new(COBALT_ROOT));
                    }
                    // An application that has gone in the meantime has no
                    // use for the answer.
                    if let Some(index) = index_of(&apps, answer.app) {
                        apps[index].answered(answer.request_id, answer.result);
                    }
                }
                Ok(Event::Updated(applied)) => {
                    updating = None;
                    if let Some(id) = applied.updated {
                        // The owner may have opened it while it was being
                        // written. It is not closed under them: the copy
                        // running is the old one, whole, and the new one
                        // runs the next time it is opened.
                        if index_of(&apps, front).is_some_and(|index| apps[index].name == id) {
                            say(&format!(
                                "{id} was updated while it was open; the new version runs when it is next opened"
                            ));
                        } else {
                            stop_named_application(&mut apps, &id);
                        }
                    }
                    // A plan that arrived meanwhile is the newer one.
                    if pending_updates.is_none() && !applied.rest.is_empty() {
                        pending_updates = Some(applied.rest);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Ok(finish(&apps, &visited, "the runtime ran out of work"));
                }
                Ok(Event::AppGone(id)) => {
                    let Some(index) = index_of(&apps, id) else {
                        continue;
                    };
                    let gone = apps.remove(index);
                    awake_holds.forget(&gone.name);
                    // What the owner asked for when this application went,
                    // if they had asked for a sleep and it was not the one
                    // in front. The sleep being prepared counted on its
                    // answer, so it is dropped, and begun again below for
                    // the applications that are left: a press of the power
                    // button is not undone by an application behind the
                    // panel having exited.
                    let asked_again = (power.state() == kobod::power::State::Preparing
                        && id != front)
                        .then(|| power.reason())
                        .flatten()
                        .filter(|reason| {
                            matches!(
                                reason,
                                kobod::power::SleepReason::PowerButton
                                    | kobod::power::SleepReason::Cover
                            )
                        });
                    if let Some(effect) = power.abort(kobod::power::Refusal::Busy) {
                        apply_power_effect(&mut apps, effect)?;
                    }
                    if let Some(reason) = asked_again {
                        if let Ok(effect) = begin_power(
                            &mut power,
                            &apps,
                            navigation_millis,
                            reason,
                            power_conditions(
                                &apps,
                                touch,
                                kobo_hal::power_source::read(),
                                Asker::Owner,
                            ),
                        ) {
                            say(&format!(
                                "{} exited while the reader was going to sleep; going to sleep without it",
                                gone.name
                            ));
                            apply_power_effect(&mut apps, effect)?;
                        }
                    }
                    visited.push(format!(
                        "{} exited after {} screens",
                        gone.name, gone.painted
                    ));
                    // The home screen did not close itself, which it says
                    // beforehand and which ends the session elsewhere. It was
                    // killed or it crashed, and the other applications and
                    // the reader are as they were, so it is started again.
                    if gone.path == home && gone.name == "launcher" {
                        stop_hosted(gone);
                        if home_restarts.allow(navigation_millis) {
                            match start_application(
                                &mut apps,
                                &mut next_id,
                                &home,
                                whole_screen,
                                &sender,
                            ) {
                                Ok(again) => {
                                    say("the home screen ended by itself; it was started again");
                                    if id == front {
                                        back_offered.clear();
                                        front = again;
                                    }
                                    continue;
                                }
                                Err(error) => say(&format!(
                                    "the home screen ended and did not start again: {error}"
                                )),
                            }
                        }
                        if id == front {
                            return Ok(finish(&apps, &visited, "the launcher exited"));
                        }
                        // What is on the panel goes on without it. The way
                        // back to a home screen that is not there ends the
                        // session, as it always did.
                        continue;
                    }
                    if id == front {
                        // The first application ending ends the session: there
                        // is nothing behind it but the reader.
                        let Some(home_id) = id_of_path(&apps, &home) else {
                            stop_hosted(gone);
                            return Ok(finish(&apps, &visited, "the launcher exited"));
                        };
                        // The launcher is drawn before what is left of the
                        // application is cleared away. See the same order
                        // where an application closes itself.
                        let shown = switch_to(
                            &mut apps,
                            front,
                            home_id,
                            display,
                            whole_screen,
                            &mut surface,
                            &mut panel,
                            &home,
                            &mut status,
                        );
                        stop_hosted(gone);
                        front = shown?;
                    } else {
                        stop_hosted(gone);
                    }
                }
                // Typing is somebody using the reader, so it restarts the
                // idle clock as a tap does, and a key on a sleeping panel
                // wakes it and is spent doing so, as a page key is.
                //
                // Only the application in front hears a key, and only if it
                // asked to: what is typed for one application is not for
                // another to overhear. A text field the runtime is drawing
                // takes the key itself, so a keyboard works in every
                // application's fields whether or not that application has
                // ever heard of one.
                //
                // Before either of them, the runtime keeps a few keys for
                // itself: the ones that move between applications, which have
                // to work the same in every one of them or they are not worth
                // learning. See [`kobod::switcher`]. And after both, a screen
                // that asked for no keys is still paged and left from the
                // keyboard, as it is from the page buttons and the way back.
                Ok(Event::Key(event)) => {
                    use kobo_hal::keys::KeyEvent;
                    use kobod::switcher::{Outcome, Shortcut, Unclaimed};
                    let pressed_at =
                        u64::try_from(navigation_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let press = match event {
                        KeyEvent::Press(press) => press,
                        // Word of what is held, or of a keyboard that has
                        // gone, is for the switcher alone. Neither is the
                        // owner asking for anything, so neither wakes a
                        // sleeping panel or counts as using the reader. A
                        // keyboard that goes away with the modifier down
                        // takes the list with it and chooses nothing: nobody
                        // let go of anything. One that goes with nothing of
                        // the kind held is never reported here at all.
                        KeyEvent::Held(_) | KeyEvent::Gone => {
                            let outcome = match (status.switcher.as_mut(), event) {
                                (Some(open), KeyEvent::Held(modifiers)) => open.held(modifiers),
                                (Some(_), _) => Outcome::PutAway,
                                (None, _) => Outcome::Nothing,
                            };
                            if outcome != Outcome::Nothing {
                                lift_press(&mut pressed, &mut surface);
                                release_due = None;
                                swallow_gesture |= finger_down
                                    && status
                                        .switcher
                                        .as_ref()
                                        .is_some_and(|open| open.replaces_screen(outcome));
                                front = settle_switcher(
                                    outcome,
                                    &mut apps,
                                    front,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    &mut panel,
                                    &home,
                                    &mut status,
                                )?;
                            }
                            continue;
                        }
                    };
                    last_activity = Instant::now();
                    ceiling = last_activity + limits.ceiling;
                    wake_watch.owner();
                    if let Some(effect) = power.wake(kobod::power::WakeReason::Touch) {
                        apply_power_effect(&mut apps, effect)?;
                        continue;
                    }
                    let Some(index) = index_of(&apps, front) else {
                        continue;
                    };
                    if let Some(open) = status.switcher.as_mut() {
                        // Laid out as it is drawn: for the way the
                        // application under it is held.
                        let outcome = open.key(
                            press,
                            &crate::device_metrics().oriented(apps[index].orientation),
                        );
                        if outcome != Outcome::Nothing {
                            lift_press(&mut pressed, &mut surface);
                            release_due = None;
                            swallow_gesture |= finger_down && open.replaces_screen(outcome);
                            front = settle_switcher(
                                outcome,
                                &mut apps,
                                front,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                        }
                    } else if let Some(shortcut) = kobod::switcher::shortcut(press) {
                        match shortcut {
                            // Nothing is drawn yet. The loop draws the list
                            // if the modifier is still down when the grace
                            // runs out, and with only the launcher running
                            // there is no list and the key does nothing.
                            Shortcut::Switch { back } => {
                                status.switcher = kobod::switcher::Switcher::open(
                                    running(&apps, &home),
                                    front,
                                    back,
                                    pressed_at,
                                );
                            }
                            Shortcut::Home => {
                                if let Some(home_id) = id_of_path(&apps, &home) {
                                    back_offered.clear();
                                    lift_press(&mut pressed, &mut surface);
                                    release_due = None;
                                    swallow_gesture |= finger_down && home_id != front;
                                    front = switch_to(
                                        &mut apps,
                                        front,
                                        home_id,
                                        display,
                                        whole_screen,
                                        &mut surface,
                                        &mut panel,
                                        &home,
                                        &mut status,
                                    )?;
                                }
                            }
                        }
                    } else if apps[index].typing.is_some() {
                        if matches!(key_into(&mut apps[index], press)?, Tap::Redraw) {
                            pressed = None;
                            release_due = None;
                            repaint(
                                &mut apps,
                                front,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                        }
                    } else if apps[index].listening
                        && apps[index].protocol >= kobo_protocol::KEYBOARD_VERSION
                    {
                        apps[index].send(kobo_protocol::Message::Key(press))?;
                    } else {
                        match kobod::switcher::unclaimed(press) {
                            Some(Unclaimed::Page { forward }) => {
                                turn_page(&mut apps[index], &home, &mut status, display, forward)?;
                            }
                            Some(Unclaimed::Back) => {
                                match escape_route(&apps[index], &home, &mut status, display) {
                                    Some(kobod::navigation::BackRoute::Leave) => {
                                        back_offered.clear();
                                        if let Some((home_id, visit)) =
                                            return_target(&apps, &home, &apps[index].visit)
                                        {
                                            lift_press(&mut pressed, &mut surface);
                                            release_due = None;
                                            swallow_gesture |= finger_down && home_id != front;
                                            front = switch_to(
                                                &mut apps,
                                                front,
                                                home_id,
                                                display,
                                                whole_screen,
                                                &mut surface,
                                                &mut panel,
                                                &home,
                                                &mut status,
                                            )?;
                                            resume_visit(&mut apps, front, visit);
                                        }
                                    }
                                    Some(kobod::navigation::BackRoute::Offer)
                                        if back_offered.repeats(
                                            front,
                                            apps[index]
                                                .screen
                                                .as_ref()
                                                .is_some_and(|screen| screen.overlay.is_some()),
                                        ) => {}
                                    Some(route) => {
                                        apps[index].send(Message::Action {
                                            action: ActionId::BACK,
                                        })?;
                                        if route == kobod::navigation::BackRoute::Offer {
                                            back_offered.offer(front, pressed_at);
                                        }
                                    }
                                    None => {}
                                }
                            }
                            None => {}
                        }
                    }
                }
                Ok(Event::Gpio(event)) => {
                    // A page key is somebody reading. The power button is
                    // left to its own arm, which first asks whether the
                    // press is the one that woke the reader.
                    if matches!(
                        event,
                        GpioEvent::Button {
                            button: gpio::Button::Page193 | gpio::Button::Page194,
                            pressed: true,
                        }
                    ) {
                        wake_watch.owner();
                    }
                    last_activity = Instant::now();
                    // A button is the owner as much as a touch is. The
                    // session's limit used to be moved by touches alone, so
                    // somebody reading for two hours with the page keys was
                    // restarted into the stock software in mid-book.
                    if matches!(event, GpioEvent::Button { .. }) {
                        ceiling = last_activity + limits.ceiling;
                    }
                    // Every application that asked hears a new way up, in
                    // front or not: it is a fact about the reader rather
                    // than something done to one screen, and an application
                    // behind another should come back the right way round.
                    if let GpioEvent::Orientation(way) = event {
                        let said = kobod::navigation::held(way).or(way_up);
                        if said != way_up {
                            way_up = said;
                            for app in apps.iter_mut().filter(|app| app.watching_hold) {
                                app.send(kobo_protocol::Message::Held {
                                    orientation: way_up,
                                })?;
                            }
                        }
                    }
                    match event {
                        // On the press, not the release: a page turn should
                        // not wait for a finger to lift. Only the foreground
                        // application hears it, for the same reason as taps
                        // and the cover: the press happened in front of the
                        // reader, and a background application has no
                        // standing to react to it.
                        //
                        // What the press becomes is [`turn_page`]'s to say.
                        GpioEvent::Button {
                            button: button @ (gpio::Button::Page193 | gpio::Button::Page194),
                            pressed: true,
                        } => {
                            if let Some(effect) = power.wake(kobod::power::WakeReason::Touch) {
                                apply_power_effect(&mut apps, effect)?;
                                continue;
                            }
                            let forward = (button == gpio::Button::Page194) == forward_is_194;
                            // A page key means nothing to a text field or to
                            // the list of open applications, and under either
                            // the application's page is not on the panel to
                            // be turned.
                            if let Some(index) = index_of(&apps, front).filter(|index| {
                                apps[*index].typing.is_none() && status.switcher.is_none()
                            }) {
                                turn_page(&mut apps[index], &home, &mut status, display, forward)?;
                            }
                        }
                        GpioEvent::Button {
                            button: gpio::Button::Power,
                            pressed,
                        } => {
                            // The press that woke a reader asleep in place
                            // arrives once it is awake. Spent on waking, as
                            // a press during preparation is, so its release
                            // does not put the reader straight back to sleep.
                            let waking = pressed && wake_watch.waking_press(navigation_millis);
                            if pressed {
                                wake_watch.owner();
                            }
                            let action = power_button.event(
                                pressed,
                                waking || power.state() != kobod::power::State::Awake,
                            );
                            trace(&format!(
                                "power button {}: {action:?} ({:?})",
                                if pressed { "down" } else { "up" },
                                power.state()
                            ));
                            match action {
                                Some(kobod::power::ButtonAction::Wake) => {
                                    if let Some(effect) =
                                        power.wake(kobod::power::WakeReason::PowerButton)
                                    {
                                        apply_power_effect(&mut apps, effect)?;
                                    }
                                }
                                Some(kobod::power::ButtonAction::Sleep) => {
                                    match begin_power(
                                        &mut power,
                                        &apps,
                                        navigation_millis,
                                        kobod::power::SleepReason::PowerButton,
                                        power_conditions(
                                            &apps,
                                            touch,
                                            kobo_hal::power_source::read(),
                                            Asker::Owner,
                                        ),
                                    ) {
                                        Ok(effect) => {
                                            cover_sleep.clear();
                                            apply_power_effect(&mut apps, effect)?;
                                            // What the finger was doing ends
                                            // here, so nothing stays pressed
                                            // or held across the sleep.
                                            if finger_down {
                                                let _ = sender.send(Event::Touch(
                                                    TouchEvent::Cancel,
                                                    Instant::now(),
                                                ));
                                            }
                                        }
                                        Err(reason) => {
                                            say(&format!("power handback deferred: {reason:?}"));
                                        }
                                    }
                                }
                                None => {}
                            }
                        }
                        // The kernel's digested accelerometer verdict. Only
                        // the two portrait poses move the key mapping; the
                        // image itself does not rotate mid-session yet.
                        // The pose each MSC_RAW value names was measured here
                        // by a rotation-only capture, and then confirmed in
                        // use: a reader turned end for end mid-session, with
                        // no restart, goes on paging the way it is now held.
                        GpioEvent::Orientation(gpio::Orientation::PortraitUp) => {
                            forward_is_194 = true;
                        }
                        GpioEvent::Orientation(gpio::Orientation::PortraitDown) => {
                            forward_is_194 = false;
                        }
                        GpioEvent::Orientation(
                            orientation @ (gpio::Orientation::LandscapeLeft
                            | gpio::Orientation::LandscapeRight),
                        ) => {
                            let turn = match orientation {
                                gpio::Orientation::LandscapeLeft => {
                                    kobo_ui::LandscapeTurn::Clockwise
                                }
                                gpio::Orientation::LandscapeRight => {
                                    kobo_ui::LandscapeTurn::CounterClockwise
                                }
                                _ => unreachable!(),
                            };
                            let changed = apps.iter().any(|app| app.landscape_turn != turn);
                            for app in &mut apps {
                                app.landscape_turn = turn;
                            }
                            if changed {
                                repaint(
                                    &mut apps,
                                    front,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    &mut panel,
                                    &home,
                                    &mut status,
                                )?;
                            }
                        }
                        GpioEvent::Button { .. } | GpioEvent::Orientation(_) => {}
                    }
                }
                Ok(Event::Touch(mut event, came)) => {
                    if !matches!(event, TouchEvent::Move { .. } | TouchEvent::Up { .. }) {
                        scroll_drag = None;
                    }
                    // Followed from here, ahead of everything that may take
                    // the event for itself, so that a lift is never measured
                    // from where some earlier finger landed.
                    let mut swiped = travels.observe(
                        front,
                        event,
                        kobod::swipe::tap_drift(&crate::device_metrics()),
                        millis_between(gesture_started, came),
                    );
                    last_activity = Instant::now();
                    finger_down = match event {
                        TouchEvent::Up { .. } | TouchEvent::Cancel => false,
                        TouchEvent::Pinch { .. } => follow && !touch.1.is_quiet(),
                        _ => true,
                    };
                    ceiling = last_activity + limits.ceiling;
                    wake_watch.owner();
                    if power.put_down_by_hand() {
                        // The owner has put the reader down, and a finger on
                        // the glass does not call that off. The application
                        // in front hears that the gesture is over, once, and
                        // nothing of the rest of it.
                        if std::mem::replace(&mut swallow_gesture, finger_down) {
                            continue;
                        }
                        event = TouchEvent::Cancel;
                        // A swipe that ends as the reader is put down turns
                        // no page behind the sleep screen.
                        swiped = None;
                    } else if let Some(effect) = power.wake(kobod::power::WakeReason::Touch) {
                        apply_power_effect(&mut apps, effect)?;
                        swallow_gesture = true;
                    }
                    if swallow_gesture && !power.put_down_by_hand() {
                        swallow_gesture = finger_down;
                        continue;
                    }
                    // While the list of open applications is drawn, a finger
                    // is choosing from it or dismissing it, and the
                    // application underneath hears nothing. The choice is
                    // made where the finger lifts, as every tap is. A finger
                    // that arrives before the list was drawn was aimed at
                    // the application, so the list gives way and the touch
                    // goes where it was going.
                    if let Some(open) = status.switcher.take() {
                        if open.drawn() {
                            let outcome = if let TouchEvent::Up { x, y } = event {
                                let (screen, chrome, orientation, turn) =
                                    switcher_page(&open, &apps, display, &mut status);
                                let physical = metrics_for(&screen);
                                match (i32::try_from(x), i32::try_from(y)) {
                                    (Ok(x), Ok(y)) => {
                                        let (x, y) = kobo_ui::logical_point_with_turn(
                                            orientation,
                                            turn,
                                            physical.width,
                                            physical.height,
                                            x,
                                            y,
                                        );
                                        let layout = screen
                                            .layout_shown(&physical.oriented(orientation), &chrome);
                                        open.touch(&layout, x, y)
                                    }
                                    _ => kobod::switcher::Outcome::PutAway,
                                }
                            } else {
                                kobod::switcher::Outcome::Nothing
                            };
                            status.switcher = Some(open);
                            front = settle_switcher(
                                outcome,
                                &mut apps,
                                front,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                            continue;
                        }
                    }
                    let Some(index) = index_of(&apps, front) else {
                        return Ok(finish(&apps, &visited, "nothing is on the panel"));
                    };
                    let orientation = apps[index].orientation;
                    let landscape_turn = apps[index].landscape_turn;
                    // A held word being drawn out owns the finger from the
                    // moment it was washed until it lifts: nothing it passes
                    // over is pressed, and the lift is no tap.
                    match event {
                        TouchEvent::Down { x, y } => sweeper.landed(x, y, since(gesture_started)),
                        // The controller may send the last position and lift
                        // in one report, with no intervening Move.
                        TouchEvent::Move { x, y } | TouchEvent::Up { x, y }
                            if sweeper.is_drawing() =>
                        {
                            if let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) {
                                let physical = crate::device_metrics();
                                let (x, y) = kobo_ui::logical_point_with_turn(
                                    orientation,
                                    landscape_turn,
                                    physical.width,
                                    physical.height,
                                    x,
                                    y,
                                );
                                if let Some(sweep) = sweeper.reached(x, y) {
                                    wash_pending = Some(sweep);
                                }
                            }
                            if matches!(event, TouchEvent::Move { .. }) {
                                continue;
                            }
                            holds.observe(event, since(gesture_started));
                            scroll_drag = None;
                            wash_pending = None;
                            // The run stays inverted on the panel until the
                            // application draws what it makes of it.
                            wash_base = None;
                            washed_lines.clear();
                            if let Some(lifted) = sweeper.lifted() {
                                let message = match lifted {
                                    kobod::sweep::Lifted::Word { action, hit } => {
                                        Message::TextHold {
                                            action,
                                            context: hit.context,
                                            start: hit.start,
                                            end: hit.end,
                                        }
                                    }
                                    kobod::sweep::Lifted::Run { action, sweep } => {
                                        Message::TextSweep { action, sweep }
                                    }
                                };
                                let frame = Frame {
                                    version: apps[index].protocol,
                                    request_id: 0,
                                    message,
                                };
                                hand_to(&apps[index].outbox, frame);
                                wash_due = Some(Instant::now() + WASH_GRACE);
                            }
                            continue;
                        }
                        TouchEvent::Move { x, y } => sweeper.moved(x, y),
                        TouchEvent::Up { .. } => {
                            sweeper.lifted();
                        }
                        TouchEvent::Cancel | TouchEvent::Pinch { .. } => {
                            wash_pending = None;
                            wash_base = None;
                            washed_lines.clear();
                            if sweeper.dropped() {
                                repaint(
                                    &mut apps,
                                    front,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    &mut panel,
                                    &home,
                                    &mut status,
                                )?;
                            }
                        }
                    }
                    let at_home = apps[index].path == home;
                    let screen = visible(&apps[index]);
                    // The chrome the frame was drawn with, band and all: the
                    // band shifts everything below it down by its own height,
                    // so laying a tap out against chrome without one puts every
                    // hit rectangle five millimetres off.
                    let chrome = screen.as_ref().map_or_else(
                        || Chrome::with_back(!at_home),
                        |screen| {
                            chrome_for(
                                screen,
                                at_home || kobod::navigation::root_page(&apps[index].name, screen),
                                &mut status,
                                appearance_of(display),
                            )
                        },
                    );
                    // Laid out the way it was drawn. The retained screen is
                    // the one the application drew, so the bar the shell adds
                    // is not on it, and hit testing against that raw screen
                    // would leave every runtime-added Back untappable.
                    let screen = screen.map(|screen| shown_screen(&apps[index], screen, &chrome));
                    // A control shows that it has been touched, before
                    // anything it does can be seen. Without this the panel is
                    // simply still for as long as the application takes to
                    // answer (which for anything that reaches the network is
                    // seconds) and the reader, given no evidence their finger
                    // landed, reasonably concludes it did not and taps again.
                    // Drawn by inverting an inset, round-cornered patch of
                    // the finished surface, so the planner sees a change of
                    // pure black and white in one small rectangle and picks
                    // the fast waveform for it.
                    let mut released = None;
                    if let Some(current) = screen.as_ref() {
                        match event {
                            TouchEvent::Cancel | TouchEvent::Pinch { .. } => {
                                if let Some(press) = pressed.take() {
                                    let rect = press.undo(&mut surface);
                                    panel.paint_feedback(display, whole_screen, &surface, rect)?;
                                }
                            }
                            TouchEvent::Down { x, y } => {
                                if let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) {
                                    let physical = crate::device_metrics();
                                    let (logical_x, logical_y) = kobo_ui::logical_point_with_turn(
                                        orientation,
                                        landscape_turn,
                                        physical.width,
                                        physical.height,
                                        x,
                                        y,
                                    );
                                    let metrics = metrics_for(current);
                                    let logical_metrics = metrics.oriented(orientation);
                                    let layout = current.layout_shown(&logical_metrics, &chrome);
                                    if kobod::swipe::follows_the_finger(
                                        &layout, logical_x, logical_y,
                                    ) {
                                        travels.excuse();
                                    }
                                    if sweeper.grab(&layout, logical_x, logical_y).is_some() {
                                        let mut page = current.clone();
                                        page.lift_selection_menu(
                                            sweeper.handle_action().expect("grabbed a handle"),
                                        );
                                        kobo_ui::render_oriented_with_turn(
                                            &page,
                                            &metrics,
                                            &chrome,
                                            &apps[index].pictures,
                                            &mut surface,
                                            None,
                                            orientation,
                                            landscape_turn,
                                        );
                                        wash_base = Some(surface.clone());
                                        washed_lines = run_on_panel(&sweeper, &apps, front);
                                        for line in &washed_lines {
                                            surface.invert_rounded(*line, 0);
                                        }
                                        washed_at = Instant::now();
                                        wash_pending = None;
                                        wash_due = None;
                                        release_due = None;
                                        panel.paint(display, whole_screen, &surface)?;
                                        continue;
                                    }
                                    let marked = |rect| {
                                        (
                                            physical_feedback_rect(
                                                rect,
                                                orientation,
                                                landscape_turn,
                                                &metrics,
                                            ),
                                            metrics,
                                        )
                                    };
                                    hold_mark =
                                        layout.held_control(logical_x, logical_y).map(marked);
                                    tap_mark = layout
                                        .drawn_control(logical_x, logical_y)
                                        .filter(|rect| {
                                            (at_home
                                                || kobod::navigation::is_place(&apps[index].name))
                                                && rect.width * rect.height * TAP_MARK_SHARE
                                                    <= metrics.width * metrics.height
                                        })
                                        .map(|rect| {
                                            marked(tap_feedback(rect, &logical_metrics, at_home))
                                        });
                                    if let Some((rect, _)) = tap_mark {
                                        panel.prepare_tap(display, rect)?;
                                    }
                                    if let Some(rail) = layout.nodes.iter().find(|n| {
                                        matches!(n.kind, kobo_ui::LayoutKind::BrowserScroll { .. })
                                            && n.rect.contains(logical_x, logical_y)
                                    }) {
                                        scroll_drag = Some((
                                            front,
                                            physical_feedback_rect(
                                                rail.rect,
                                                orientation,
                                                landscape_turn,
                                                &metrics,
                                            ),
                                        ));
                                    }
                                    if let Some(target) =
                                        layout.pressed_control(logical_x, logical_y)
                                    {
                                        let mark = drawn_control(&layout, target, &logical_metrics);
                                        let rect = marked(mark).0;
                                        // An exact-damage feedback frame does
                                        // not carry pixels outside its own
                                        // rectangle, so an older deferred
                                        // release is painted with its damage
                                        // before its fallback is retired. A
                                        // press outside every control paints
                                        // nothing and leaves the deadline
                                        // armed.
                                        if let Some((_, damage)) = release_due.take() {
                                            panel.paint_feedback(
                                                display,
                                                whole_screen,
                                                &surface,
                                                damage,
                                            )?;
                                        }
                                        surface.invert_press(rect, &metrics);
                                        panel.paint_feedback(
                                            display,
                                            whole_screen,
                                            &surface,
                                            rect,
                                        )?;
                                        pressed = Some(Press {
                                            target: marked(target).0,
                                            mark: rect,
                                            metrics,
                                            kind: feedback_kind(&layout, target),
                                        });
                                    }
                                }
                            }
                            TouchEvent::Up { .. } => {
                                // Once grabbed, the scrollbar owns the release. A finger
                                // drifting onto a link or the Close button must not open it.
                                if let Some((owner, rect)) = scroll_drag.take() {
                                    if owner == front && current.overlay.is_none() {
                                        event = clamp_scroll_release(event, rect);
                                    }
                                }
                                // Restore the surface before the application
                                // draws, but do not submit the release yet.
                                // The action is delivered first and a prompt
                                // answer carries both the release and the new
                                // screen in one update.
                                if let Some(press) = pressed.take() {
                                    released = Some((press.kind, press.undo(&mut surface)));
                                }
                            }
                            TouchEvent::Move { x, y } => {
                                // Slid off the control, or along a wide one
                                // for too far to be tapping it. Cancel the
                                // press the way every other platform does, so
                                // the reader can see that letting go here will
                                // do nothing.
                                let swiping = travels.travelling() && takes_swipes(&apps[index]);
                                let off = match (i32::try_from(x), i32::try_from(y)) {
                                    (Ok(x), Ok(y)) => pressed.as_ref().is_some_and(|press| {
                                        swiping || !press.target.contains(x, y)
                                    }),
                                    _ => true,
                                };
                                if off {
                                    if let Some(press) = pressed.take() {
                                        let rect = press.undo(&mut surface);
                                        panel.paint_feedback(
                                            display,
                                            whole_screen,
                                            &surface,
                                            rect,
                                        )?;
                                    }
                                }
                            }
                        }
                    }
                    // Measured from contact to release, on the release, so a
                    // hold costs nothing until it has happened: no timer, no
                    // wake, and no gesture that fires while the finger is
                    // still down and cannot be taken back.
                    let held = holds.observe(
                        event,
                        u64::try_from(gesture_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    );
                    let orientation = apps[index].orientation;
                    let protocol = apps[index].protocol;
                    let top_bar = apps[index].top_bar;
                    let disposition = if apps[index].asking_awake.is_some() {
                        answer_awake(
                            &mut apps[index],
                            event,
                            screen.as_ref(),
                            &chrome,
                            landscape_turn,
                            Path::new(COBALT_ROOT),
                            &mut awake_holds,
                        )?
                    } else if apps[index].asking_sender.is_some() {
                        answer_sender(
                            &mut apps[index],
                            event,
                            screen.as_ref(),
                            &chrome,
                            landscape_turn,
                            print_service.desk(),
                        )
                    } else if apps[index].typing.is_some() {
                        type_into(
                            &mut apps[index],
                            event,
                            screen.as_ref(),
                            &chrome,
                            landscape_turn,
                        )?
                    } else if screen.is_none() {
                        // Nothing of this application's is on the panel, so
                        // nothing there is its to answer. The way back is
                        // the runtime's, whoever drew it.
                        if leaves_underneath(apps[index].under.as_ref(), event) {
                            Tap::Leave
                        } else {
                            Tap::Handled
                        }
                    } else if let Some(tap) = swiped.and_then(|travel| {
                        deliver_swipe(
                            &mut apps[index],
                            travel,
                            screen.as_ref(),
                            &chrome,
                            landscape_turn,
                        )
                    }) {
                        tap
                    } else {
                        deliver_touch(
                            &apps[index].outbox,
                            event,
                            screen.as_ref(),
                            &chrome,
                            held,
                            orientation,
                            landscape_turn,
                            protocol,
                            top_bar,
                            back_offered.repeats(
                                front,
                                screen
                                    .as_ref()
                                    .is_some_and(|screen| screen.overlay.is_some()),
                            ),
                        )?
                    };
                    if matches!(event, TouchEvent::Up { .. }) {
                        hold_mark = None;
                        // Marked on the lift and not under the finger: a
                        // finger that lands on a cover is as often about to
                        // turn the page.
                        if let Some((rect, metrics)) = tap_mark.take().filter(|_| {
                            matches!(disposition, Tap::Acted) && released.is_none() && !held
                        }) {
                            // A second tap may beat the previous mark's release.
                            if let Some((_, old)) =
                                release_due.take().filter(|(_, old)| *old != rect)
                            {
                                panel.paint_feedback(display, whole_screen, &surface, old)?;
                            }
                            surface.invert_press(rect, &metrics);
                            panel.paint_feedback(display, whole_screen, &surface, rect)?;
                            surface.invert_press(rect, &metrics);
                            let duration = if at_home { HOME_TAP_MARK } else { TAP_MARK };
                            release_due = Some((Instant::now() + duration, rect));
                        }
                    }
                    match disposition {
                        Tap::Handled => {}
                        Tap::Acted => {
                            let now = apps[index].age_millis();
                            apps[index].tap.given(now);
                        }
                        Tap::Notice => {
                            // Taken off first, cleanly, so the screen it opens
                            // onto is not left with the card's outline.
                            let opens = notice_up.take().map(|(_, opens)| opens);
                            notices.card_gone();
                            status.notice = None;
                            status.battery_card = false;
                            panel.clean_next();
                            repaint(
                                &mut apps,
                                front,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                            // The battery's warning opens nothing: a tap only
                            // takes it away, onto the screen it was over.
                            if !matches!(
                                opens,
                                Some(
                                    kobod::notices::Opens::Battery
                                        | kobod::notices::Opens::LinkUnavailable
                                )
                            ) {
                                let target = match opens {
                                    Some(kobod::notices::Opens::One(id)) => {
                                        notices.target(id, Path::new(LIBRARY))
                                    }
                                    _ => None,
                                };
                                let wanted = match &target {
                                    Some((app, _)) => open_application(
                                        &mut apps,
                                        &mut next_id,
                                        &catalogue,
                                        app,
                                        whole_screen,
                                        &sender,
                                        front,
                                    ),
                                    None => id_of_path(&apps, &home)
                                        .ok_or_else(|| "the launcher is gone".to_owned()),
                                };
                                match wanted {
                                    Ok(wanted) => {
                                        // Back from what the card opened
                                        // leads to what it was over.
                                        let visit = index_of(&apps, front)
                                            .map(|slot| apps[slot].visit.onward(front, wanted))
                                            .unwrap_or_default();
                                        front = switch_to(
                                            &mut apps,
                                            front,
                                            wanted,
                                            display,
                                            whole_screen,
                                            &mut surface,
                                            &mut panel,
                                            &home,
                                            &mut status,
                                        )?;
                                        if front == wanted && target.is_some() {
                                            resume_visit(&mut apps, front, visit);
                                        }
                                        if let Some((_, document)) = target {
                                            open_document(&mut apps, wanted, document)?;
                                        } else {
                                            tell_launcher(&mut apps, &home, &notices, true)?;
                                        }
                                    }
                                    Err(error) => {
                                        println!("notice open refused: {error}");
                                        visited.push(error);
                                    }
                                }
                            }
                        }
                        Tap::Redraw => {
                            // The key that was pressed is drawn released in
                            // the same update as what it typed.
                            release_due = None;
                            repaint(
                                &mut apps,
                                front,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                        }
                        Tap::TopBar(state) => {
                            // Answered here and nowhere else: the application
                            // is not told, and the panel is redrawn from the
                            // screen already held, so the bar comes back even
                            // from an application that has stopped drawing.
                            apps[index].top_bar = state;
                            repaint(
                                &mut apps,
                                front,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                        }
                        Tap::OfferedBack => back_offered.offer(
                            front,
                            u64::try_from(navigation_started.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                        ),
                        Tap::Home if at_home => apps[index].send(Message::Action {
                            action: kobo_ui::PLACE_HOME,
                        })?,
                        Tap::Home | Tap::Leave => {
                            // Leave the application running, and reveal the
                            // web link's source if it is still resident.
                            back_offered.clear();
                            let came = index_of(&apps, front)
                                .filter(|_| matches!(disposition, Tap::Leave))
                                .map(|slot| apps[slot].visit.clone())
                                .unwrap_or_default();
                            let Some((home_id, visit)) = return_target(&apps, &home, &came) else {
                                return Ok(finish(&apps, &visited, "the launcher is gone"));
                            };
                            front = switch_to(
                                &mut apps,
                                front,
                                home_id,
                                display,
                                whole_screen,
                                &mut surface,
                                &mut panel,
                                &home,
                                &mut status,
                            )?;
                            resume_visit(&mut apps, front, visit);
                        }
                    }
                    if let Some((class, damage)) = released {
                        release_due =
                            (!matches!(disposition, Tap::Home | Tap::Leave | Tap::Redraw))
                                .then(|| (Instant::now() + release_grace(class), damage));
                    }
                }
                Ok(Event::App(id, frame)) => {
                    let Some(index) = index_of(&apps, id) else {
                        // A frame from an application that has already gone.
                        // Dropped rather than treated as an error: the read
                        // thread and the exit race by nature.
                        continue;
                    };
                    apps[index].opening.heard(Instant::now());
                    match frame.message {
                        Message::SuspendReady { generation, ready } => {
                            if let Some(effect) = power.acknowledge(id, generation, ready) {
                                apply_power_effect(&mut apps, effect)?;
                                last_activity = Instant::now();
                            }
                        }
                        Message::SetScreen(screen) => {
                            let Some(mut screen) = apps[index].opening.drew(screen, Instant::now())
                            else {
                                continue;
                            };
                            apps[index].under = None;
                            apps[index].fonts.resolve_screen(&mut screen);
                            let is_front = id == front;
                            // App repainting is not owner activity and cannot
                            // renew an idle session indefinitely.
                            // The answer to a Back that was handed over, if
                            // one was outstanding. Cleared on any screen from
                            // that application rather than a designated one:
                            // the application has drawn, which is all the
                            // runtime asked of it.
                            back_offered.answer(id);
                            // A repeated paint of the current page must not
                            // dismiss Back between revealing it and tapping it.
                            if apps[index].top_bar == kobo_ui::TopBarState::Shown
                                && apps[index].screen.as_ref() != Some(&screen)
                            {
                                apps[index].top_bar = kobo_ui::TopBarState::Hidden;
                            }
                            // Somewhere new, or the next page of a book: the
                            // panel is about to be redrawn whole, which is
                            // the moment an automatic screen may turn.
                            if is_front
                                && (screen.reading
                                    || apps[index]
                                        .screen
                                        .as_ref()
                                        .is_none_or(|shown| shown.id != screen.id))
                            {
                                settle_scheme();
                            }
                            apps[index].screen = Some(screen.clone());
                            // The launcher hears about notices once it is
                            // drawing, and again only when they change.
                            if apps[index].path == home && told_launcher != Some(id) {
                                told_launcher = Some(id);
                                tell_launcher(&mut apps, &home, &notices, false)?;
                            }
                            // This is the screen an answered field was left up
                            // for. An open one stays, under the title just sent.
                            if matches!(apps[index].typing, Some(TextField::Answered(_))) {
                                apps[index].typing = None;
                            }
                            redraw_field(&mut apps[index]);
                            let screen = visible(&apps[index]).unwrap_or(screen);
                            let chrome = chrome_for(
                                &screen,
                                apps[index].path == home
                                    || kobod::navigation::root_page(&apps[index].name, &screen),
                                &mut status,
                                appearance_of(display),
                            );
                            let screen = shown_screen(&apps[index], screen, &chrome);
                            // Under the list of open applications a new
                            // screen is kept and not painted: the list is on
                            // the panel, and this is drawn from what is kept
                            // when the list is put away.
                            let covered = status
                                .switcher
                                .as_ref()
                                .is_some_and(kobod::switcher::Switcher::drawn);
                            apps[index].redrawn = !is_front || covered;
                            if is_front && !covered {
                                trace(&format!("screen {} received", screen.id));
                                println!("screen {}", screen.id);
                                // The surface is about to be drawn afresh, so
                                // whatever was inverted on it is gone. Forget
                                // it, or releasing the finger would invert a
                                // rectangle of the new screen instead.
                                pressed = None;
                                release_due = None;
                                wash_due = None;
                                tap_mark = None;
                                hold_mark = None;
                                // Drawn again under a finger drawing out a
                                // sweep: the wash goes on the new screen if
                                // its words are still there, and otherwise
                                // the sweep is over and so is the gesture.
                                let mut screen = if sweeper.is_drawing() {
                                    let layout = screen.layout_shown(
                                        &metrics_for(&screen).oriented(apps[index].orientation),
                                        &chrome,
                                    );
                                    wash_pending = None;
                                    if sweeper.redrawn(&layout).is_none() {
                                        swallow_gesture = finger_down;
                                    }
                                    screen
                                } else {
                                    screen
                                };
                                if let Some(action) = sweeper.handle_action() {
                                    screen.lift_selection_menu(action);
                                }
                                kobo_ui::render_oriented_with_turn(
                                    &screen,
                                    &metrics_for(&screen),
                                    &chrome,
                                    &apps[index].pictures,
                                    &mut surface,
                                    None,
                                    apps[index].orientation,
                                    apps[index].landscape_turn,
                                );
                                // The run goes back over the page it was
                                // drawn on, now drawn afresh.
                                if sweeper.is_drawing() {
                                    wash_base = Some(surface.clone());
                                    washed_lines = run_on_panel(&sweeper, &apps, front);
                                    for line in &washed_lines {
                                        surface.invert_rounded(*line, 0);
                                    }
                                } else {
                                    wash_base = None;
                                    washed_lines.clear();
                                }
                                if std::mem::take(&mut over_splash) {
                                    panel.leave_splash(display.colour().is_some());
                                }
                                panel.paint(display, whole_screen, &surface)?;
                                apps[index].painted += 1;
                                if apps[index].painted == 1 {
                                    timeline(&format!(
                                        "open: {} first screen painted after {} ms",
                                        apps[index].name,
                                        apps[index].started.elapsed().as_millis()
                                    ));
                                    if apps[index].path == home && !launch_reported {
                                        launch_reported = true;
                                        timeline(&format!(
                                            "launch: launcher's first screen painted after {} ms",
                                            launch_started.elapsed().as_millis()
                                        ));
                                    }
                                }
                            }
                            // Kept either way. A background application that
                            // finished its work has a finished screen waiting,
                            // rather than the reader watching it be rebuilt.
                        }
                        Message::ListenForKeys { listening } => {
                            apps[index].listening = listening;
                        }
                        Message::WatchOrientation { watching } => {
                            apps[index].watching_hold = watching;
                            if watching && apps[index].protocol >= kobo_protocol::HOLD_VERSION {
                                apps[index].send(kobo_protocol::Message::Held {
                                    orientation: way_up,
                                })?;
                            }
                        }
                        Message::TurnSideways { turn } => {
                            // The page is drawn the new way the next time it
                            // is sideways, which the application asks for
                            // straight after when it is turning now.
                            apps[index].landscape_turn = turn;
                        }
                        Message::SetOrientation(orientation) => {
                            apps[index].orientation = orientation;
                            redraw_field(&mut apps[index]);
                            apps[index].redrawn |= id != front;
                            if id == front
                                && status
                                    .switcher
                                    .as_ref()
                                    .is_some_and(kobod::switcher::Switcher::drawn)
                            {
                                // The list turns with the application it is
                                // over.
                                repaint(
                                    &mut apps,
                                    front,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    &mut panel,
                                    &home,
                                    &mut status,
                                )?;
                            } else if id == front {
                                if let Some(screen) = visible(&apps[index]) {
                                    let chrome = chrome_for(
                                        &screen,
                                        apps[index].path == home
                                            || kobod::navigation::root_page(
                                                &apps[index].name,
                                                &screen,
                                            ),
                                        &mut status,
                                        appearance_of(display),
                                    );
                                    let screen = shown_screen(&apps[index], screen, &chrome);
                                    kobo_ui::render_oriented_with_turn(
                                        &screen,
                                        &metrics_for(&screen),
                                        &chrome,
                                        &apps[index].pictures,
                                        &mut surface,
                                        None,
                                        orientation,
                                        apps[index].landscape_turn,
                                    );
                                    panel.paint(display, whole_screen, &surface)?;
                                }
                            }
                        }
                        Message::PutPicture {
                            handle,
                            width,
                            height,
                            format,
                            pixels,
                        } => match apps[index]
                            .pictures
                            .put_report_with(handle, width, height, format, pixels)
                        {
                            None => trace(&format!("picture {} refused", handle.0)),
                            Some(evicted) => trace_picture_evictions(handle, &evicted),
                        },
                        Message::BeginPicture {
                            handle,
                            width,
                            height,
                            format,
                        } => {
                            if !apps[index]
                                .pictures
                                .begin_upload_with(handle, width, height, format)
                            {
                                trace(&format!("picture {} upload refused", handle.0));
                            }
                        }
                        Message::PictureChunk {
                            handle,
                            offset,
                            pixels,
                        } => {
                            if !apps[index].pictures.upload_chunk(
                                handle,
                                usize::try_from(offset).unwrap_or(usize::MAX),
                                &pixels,
                            ) {
                                trace(&format!("picture {} chunk refused", handle.0));
                            }
                        }
                        Message::CommitPicture { handle } => {
                            match apps[index].pictures.commit_upload(handle) {
                                None => trace(&format!("picture {} commit refused", handle.0)),
                                Some(evicted) => trace_picture_evictions(handle, &evicted),
                            }
                        }
                        Message::DropPicture { handle } => apps[index].pictures.remove(handle),
                        Message::PutFont {
                            handle,
                            name,
                            bytes,
                        } => {
                            if let Err(error) = apps[index].fonts.load(
                                handle,
                                &name,
                                &bytes,
                                crate::device_metrics(),
                            ) {
                                trace(&format!("font {} refused: {error}", handle.0));
                            }
                        }
                        Message::DropFont { handle } => apps[index].fonts.remove(handle),
                        // An application logs to explain itself, and the times
                        // it most needs to be believed are the times it took
                        // the reader down with it. Dropping the line here left
                        // the diagnostics an application had gone to the
                        // trouble of emitting with nowhere to arrive, on the
                        // one path that actually runs on the device.
                        Message::Log { level, message } => {
                            trace(&format!(
                                "app {} {level:?}: {}",
                                apps[index].name,
                                message.replace(['\r', '\n'], " ")
                            ));
                        }
                        // Keeping the reader awake is the owner's to allow,
                        // so the first ask puts a question on the panel and
                        // is answered when the owner answers it.
                        Message::DeviceRequest(
                            request @ (kobo_protocol::DeviceRequest::KeepAwake { .. }
                            | kobo_protocol::DeviceRequest::AllowSleep),
                        ) => {
                            let answer = answer_keep_awake(
                                &mut apps[index],
                                frame.request_id,
                                &request,
                                &services,
                                Path::new(COBALT_ROOT),
                                &mut awake_holds,
                                Instant::now(),
                            );
                            match answer {
                                Some(result) => apps[index].answer(frame.request_id, result),
                                None if id == front => {
                                    pressed = None;
                                    release_due = None;
                                    repaint(
                                        &mut apps,
                                        front,
                                        display,
                                        whole_screen,
                                        &mut surface,
                                        &mut panel,
                                        &home,
                                        &mut status,
                                    )?;
                                }
                                None => {}
                            }
                        }
                        Message::DeviceRequest(request)
                            if matches!(request, kobo_protocol::DeviceRequest::TypeText { .. }) =>
                        {
                            open_text_field(&mut apps[index], frame.request_id, &request)?;
                            if id == front && notice_up.take().is_some() {
                                notices.card_gone();
                                status.notice = None;
                                panel.clean_next();
                            }
                            if id == front {
                                pressed = None;
                                release_due = None;
                                repaint(
                                    &mut apps,
                                    front,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    &mut panel,
                                    &home,
                                    &mut status,
                                )?;
                            }
                        }
                        // Settings asks for this from the button under a staged
                        // update, which takes over only at the next start. The
                        // session ends here as it does when the launcher is
                        // closed, so the owner is back in the Kobo reader and one
                        // menu tap from the new release, instead of on the Apps
                        // tab looking for the way out. Every application is
                        // stopped first, the launcher included, because nothing
                        // after this loop stops what is still running.
                        Message::DeviceRequest(kobo_protocol::DeviceRequest::ReturnToReader)
                            if system_request_allowed(
                                &apps[index].name,
                                &kobo_protocol::DeviceRequest::ReturnToReader,
                            ) =>
                        {
                            let asked = apps[index].name.clone();
                            for app in apps.drain(..) {
                                visited.push(format!(
                                    "{} closed after {} screens",
                                    app.name, app.painted
                                ));
                                stop_hosted(app);
                            }
                            return Ok(finish(
                                &apps,
                                &visited,
                                &format!("{asked} asked to return to the reader"),
                            ));
                        }
                        // Asked while the install it is about is still owed
                        // its answer, and of no use behind it.
                        Message::DeviceRequest(kobo_protocol::DeviceRequest::ReadAppInstall) => {
                            let (done, total) = if system_request_allowed(
                                &apps[index].name,
                                &kobo_protocol::DeviceRequest::ReadAppInstall,
                            ) {
                                apps[index]
                                    .install
                                    .upgrade()
                                    .map_or((0, 0), |d| d.arrived())
                            } else {
                                (0, 0)
                            };
                            let result = kobo_protocol::DeviceResult::AppInstall { done, total };
                            let _ = reply(
                                &mut apps[index],
                                frame.request_id,
                                Message::DeviceResult(result),
                            );
                        }
                        Message::DeviceRequest(request) => {
                            let not_declared = !system_request_allowed(&apps[index].name, &request)
                                || kobo_policy::request_capability(&request).is_some_and(
                                    |capability| !apps[index].declared.holds(capability),
                                );
                            if !not_declared
                                && matches!(request, kobo_protocol::DeviceRequest::ReadBattery)
                                && battery_read_at.elapsed() >= BATTERY_INTERVAL
                            {
                                if let Some(battery) = kobo_hal::battery::read() {
                                    services.observe_battery(battery.percent, battery.charging);
                                }
                                battery_read_at = Instant::now();
                            }
                            // A request that would hold the loop up is
                            // worked on beside it and answered when it is
                            // done, so the panel and the buttons are served
                            // meanwhile.
                            let later = (!not_declared && services.refusal_for(&request).is_none())
                                .then(|| {
                                    answered_later(
                                        &request,
                                        store_channel,
                                        &mut apps[index].install,
                                    )
                                })
                                .flatten();
                            if let Some(work) = later {
                                let from = Beside::of(&request);
                                match from {
                                    // No application was ever told the card
                                    // was busy, so past the limit it is read
                                    // here, as it always used to be.
                                    Beside::Card if reading >= ANSWERS_AT_ONCE => {
                                        let (result, refreshed, _) = while_beating(watchdog, work);
                                        store_channel = refreshed.unwrap_or(store_channel);
                                        apps[index].answer(frame.request_id, result);
                                        continue;
                                    }
                                    Beside::Card => {
                                        reading += 1;
                                        reading_since.get_or_insert_with(Instant::now);
                                    }
                                    Beside::Network if answering >= ANSWERS_AT_ONCE => {
                                        apps[index].answer(
                                            frame.request_id,
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Busy,
                                            ),
                                        );
                                        continue;
                                    }
                                    Beside::Network => {
                                        answering += 1;
                                        answering_since.get_or_insert_with(Instant::now);
                                    }
                                }
                                apps[index].answer_later(frame.request_id);
                                let (app, request_id) = (apps[index].id, frame.request_id);
                                let answered = sender.clone();
                                thread::spawn(move || {
                                    let (result, refreshed, stop) = work();
                                    let _ = answered.send(Event::Answered(Answer {
                                        app,
                                        request_id,
                                        result,
                                        refreshed,
                                        stop,
                                        from,
                                    }));
                                });
                                continue;
                            }
                            // What a notice request leaves to do once it has
                            // been answered: the launcher hears its answer
                            // before the list that follows from it.
                            let mut notices_changed = false;
                            let mut notice_open: Option<(String, String)> = None;
                            let result = if not_declared {
                                kobo_protocol::DeviceResult::Denied(
                                    kobo_protocol::DenyReason::NotDeclared,
                                )
                            } else if let Some(result) = kobo_policy::credentials::handle_install(
                                Path::new(SECRETS),
                                &apps[index].name,
                                &request,
                            ) {
                                result
                            } else if let Some(result) = kobo_policy::credentials::handle_check(
                                Path::new(SECRETS),
                                &apps[index].name,
                                &request,
                            ) {
                                result
                            } else if let Some(reason) = services.refusal_for(&request) {
                                kobo_protocol::DeviceResult::Denied(reason)
                            } else {
                                match &request {
                                    // Recovery may still be restarting the
                                    // daemons the reader left behind. A switch
                                    // thrown now would be a second owner of the
                                    // same radio, so it waits for the outcome.
                                    // Bluetooth's switch is one of them: turning
                                    // it on brings Wi-Fi up first, and on the
                                    // MediaTek boards both share one radio.
                                    kobo_protocol::DeviceRequest::SetBluetooth { .. }
                                    | kobo_protocol::DeviceRequest::SetWifi { .. }
                                    | kobo_protocol::DeviceRequest::ScanWifi
                                    | kobo_protocol::DeviceRequest::JoinWifi { .. }
                                    | kobo_protocol::DeviceRequest::DisconnectWifi
                                        if !network_settled.load(AtomicOrdering::Acquire)
                                            || RADIOS_RETURNING.load(AtomicOrdering::Acquire)
                                                > 0 =>
                                    {
                                        kobo_protocol::DeviceResult::Denied(
                                            kobo_protocol::DenyReason::Busy,
                                        )
                                    }
                                    // Reached only once the caller's
                                    // declaration, the battery and the
                                    // backend have all allowed it, so the
                                    // lamp is never moved for a request that
                                    // is then refused.
                                    kobo_protocol::DeviceRequest::SetFrontlight { .. }
                                    | kobo_protocol::DeviceRequest::ReadFrontlight
                                    | kobo_protocol::DeviceRequest::SetWarmth { .. }
                                    | kobo_protocol::DeviceRequest::ReadWarmth => light_request(
                                        frontlight,
                                        display.profile().warmth,
                                        &request,
                                        &mut services,
                                    ),
                                    kobo_protocol::DeviceRequest::ReadBluetooth => {
                                        bluetooth.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            kobo_hal::bluetooth::Bluetooth::state,
                                        )
                                    }

                                    kobo_protocol::DeviceRequest::SetBluetooth { enabled } => {
                                        // The owner's own switch stands over
                                        // anything a wake still owed Bluetooth.
                                        owed().bluetooth = false;
                                        // Kobo documents Bluetooth as sharing the wireless
                                        // radio with Wi-Fi. Bring Wi-Fi up first, exactly as
                                        // Nickel does, but do not fail Bluetooth merely because
                                        // association itself has not completed yet.
                                        if *enabled {
                                            if let Some(wifi) = &wifi {
                                                let _ignored = wifi.set_enabled(true);
                                            }
                                        }
                                        bluetooth.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            // Turning on can restart the vendor
                                            // service, which takes seconds.
                                            |bluetooth| {
                                                while_beating(watchdog, || {
                                                    bluetooth.set_enabled(*enabled)
                                                })
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::ScanBluetooth => {
                                        bluetooth.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |bluetooth| {
                                                while_beating(watchdog, || bluetooth.scan())
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::PairBluetooth { address } => {
                                        bluetooth.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            // A pairing is several exchanges with
                                            // the vendor service, each allowed
                                            // most of twenty seconds, and one
                                            // that was slow to answer outlasted
                                            // the watchdog, which then started
                                            // the reader over this session.
                                            |bluetooth| {
                                                if id != front {
                                                    return kobo_protocol::DeviceResult::Denied(
                                                        kobo_protocol::DenyReason::Busy,
                                                    );
                                                }
                                                while_beating(watchdog, || {
                                                    pairing::pair(
                                                        bluetooth,
                                                        address,
                                                        &apps[index],
                                                        display,
                                                        whole_screen,
                                                        &surface,
                                                        &mut panel,
                                                        &events,
                                                        &sender,
                                                    )
                                                })
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::ConnectBluetooth { address } => {
                                        bluetooth.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |bluetooth| {
                                                while_beating(watchdog, || {
                                                    bluetooth.connect(address)
                                                })
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::DisconnectBluetooth {
                                        address,
                                    } => bluetooth.as_ref().map_or(
                                        kobo_protocol::DeviceResult::Denied(
                                            kobo_protocol::DenyReason::Unsupported,
                                        ),
                                        |bluetooth| {
                                            while_beating(watchdog, || {
                                                bluetooth.disconnect(address)
                                            })
                                        },
                                    ),
                                    kobo_protocol::DeviceRequest::ForgetBluetooth { address } => {
                                        bluetooth.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |bluetooth| {
                                                while_beating(watchdog, || {
                                                    bluetooth.forget(address)
                                                })
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::ReadWifi => wifi.as_ref().map_or(
                                        kobo_protocol::DeviceResult::Denied(
                                            kobo_protocol::DenyReason::Unsupported,
                                        ),
                                        kobo_hal::wifi::Wifi::state,
                                    ),
                                    kobo_protocol::DeviceRequest::SetWifi { enabled } => {
                                        // The owner's own switch stands over
                                        // anything a wake still owed Wi-Fi.
                                        owed().wifi = false;
                                        if !*enabled {
                                            close_sockets(&apps);
                                        }
                                        wifi.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |wifi| wifi.set_enabled(*enabled),
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::ScanWifi => wifi.as_ref().map_or(
                                        kobo_protocol::DeviceResult::Denied(
                                            kobo_protocol::DenyReason::Unsupported,
                                        ),
                                        kobo_hal::wifi::Wifi::scan,
                                    ),
                                    kobo_protocol::DeviceRequest::JoinWifi { ssid, password } => {
                                        close_sockets(&apps);
                                        wifi.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |wifi| wifi.join(ssid, password),
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::DisconnectWifi => {
                                        close_sockets(&apps);
                                        wifi.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            kobo_hal::wifi::Wifi::disconnect,
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::ReadAudio => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            kobo_hal::audio::Audio::state,
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::LoadAudio { source } => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |audio| match source {
                                                kobo_protocol::AudioSource::Shelf(name) => {
                                                    apps[index].shelf.published_path(name).map_or(
                                                        kobo_protocol::DeviceResult::Failed(
                                                            kobo_protocol::DeviceError::NotFound,
                                                        ),
                                                        |path| {
                                                            audio.load(
                                                                kobo_hal::audio::Source::File(path),
                                                            )
                                                        },
                                                    )
                                                }
                                                kobo_protocol::AudioSource::Stream(url) => {
                                                    if apps[index]
                                                        .declared
                                                        .holds(Capability::Network)
                                                        && services.may(Capability::Network)
                                                    {
                                                        audio.load(kobo_hal::audio::Source::Stream(
                                                            url.clone(),
                                                        ))
                                                    } else {
                                                        kobo_protocol::DeviceResult::Denied(
                                                            kobo_protocol::DenyReason::NotDeclared,
                                                        )
                                                    }
                                                }
                                                kobo_protocol::AudioSource::Library(id) => {
                                                    audio_library_source(id).map_or(
                                                        kobo_protocol::DeviceResult::Failed(
                                                            kobo_protocol::DeviceError::NotFound,
                                                        ),
                                                        |source| audio.load(source),
                                                    )
                                                }
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::ReadAudioDetail => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |audio| {
                                                audio.detail().map_or(
                                                    kobo_protocol::DeviceResult::Failed(
                                                        kobo_protocol::DeviceError::NotFound,
                                                    ),
                                                    |description| {
                                                        kobo_protocol::DeviceResult::AudioDetail(
                                                            description.to_wire(),
                                                        )
                                                    },
                                                )
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::SetAudioSpeed { percent } => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |audio| audio.set_speed(*percent),
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::PlayAudio => {
                                        // A scan left running under a stream
                                        // starves it: the MediaTek stack has
                                        // been seen to drop audio eleven
                                        // seconds in while discovery ran.
                                        if let Some(bluetooth) = bluetooth.as_ref() {
                                            bluetooth.settle_scan();
                                        }
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            kobo_hal::audio::Audio::play,
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::PauseAudio => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            kobo_hal::audio::Audio::pause,
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::SeekAudio { position_ms } => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |audio| audio.seek(*position_ms),
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::StopAudio => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            kobo_hal::audio::Audio::stop,
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::SetAudioVolume { percent } => {
                                        audio.as_ref().map_or(
                                            kobo_protocol::DeviceResult::Denied(
                                                kobo_protocol::DenyReason::Unsupported,
                                            ),
                                            |audio| audio.set_volume(*percent),
                                        )
                                    }
                                    // The gauge is read straight through
                                    // rather than from the cached percent the
                                    // band uses, because this is asked once
                                    // when somebody opens a battery screen
                                    // and they want today's numbers. When
                                    // there is no gauge to read, the policy's
                                    // own answer stands, which is what the
                                    // simulator runs on.
                                    kobo_protocol::DeviceRequest::ReadBatteryDetail => {
                                        kobo_hal::battery::detail().map_or_else(
                                            || services.handle(request.clone()),
                                            kobo_protocol::DeviceResult::BatteryDetail,
                                        )
                                    }
                                    // Answered from the sensor opened for the
                                    // session rather than by opening one here,
                                    // so the answer and the changes that
                                    // follow it come from the same reader and
                                    // cannot disagree.
                                    kobo_protocol::DeviceRequest::ReadCover => {
                                        cover.as_ref().map_or_else(
                                            || services.handle(request.clone()),
                                            |sensor| kobo_protocol::DeviceResult::Cover {
                                                available: true,
                                                magnet_present: sensor.magnet()
                                                    == kobo_hal::cover::Magnet::Present,
                                            },
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::StopAppInstall => {
                                        if let Some(d) = apps[index].install.upgrade() {
                                            d.stop_install();
                                        }
                                        kobo_protocol::DeviceResult::Done
                                    }
                                    kobo_protocol::DeviceRequest::ListInstalledApps => {
                                        app_store_result(crate::app_store::installed(Path::new(
                                            COBALT_ROOT,
                                        )))
                                    }
                                    // Answered beside the loop, above,
                                    // and so never reached here.
                                    kobo_protocol::DeviceRequest::Update { .. }
                                    | kobo_protocol::DeviceRequest::ReadAppCatalog
                                    | kobo_protocol::DeviceRequest::RefreshAppCatalog
                                    | kobo_protocol::DeviceRequest::InstallApp { .. }
                                    | kobo_protocol::DeviceRequest::UninstallApp { .. }
                                    | kobo_protocol::DeviceRequest::ReadAppLink
                                    | kobo_protocol::DeviceRequest::BeginAppLink
                                    | kobo_protocol::DeviceRequest::PollAppLink
                                    | kobo_protocol::DeviceRequest::DisconnectAppLink
                                    | kobo_protocol::DeviceRequest::ListLibrary
                                    | kobo_protocol::DeviceRequest::LookupWord { .. } => {
                                        kobo_protocol::DeviceResult::Denied(
                                            kobo_protocol::DenyReason::Busy,
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::ReadAutoUpdate => {
                                        auto_update_result(crate::autoupdate::preferences(
                                            Path::new(COBALT_ROOT),
                                        ))
                                    }
                                    kobo_protocol::DeviceRequest::SetAutoUpdate {
                                        cobalt,
                                        apps,
                                    } => {
                                        let current =
                                            crate::autoupdate::preferences(Path::new(COBALT_ROOT));
                                        let chosen = crate::autoupdate::Preferences {
                                            cobalt: *cobalt,
                                            apps: *apps,
                                            ..current
                                        };
                                        match crate::autoupdate::set_preferences(
                                            Path::new(COBALT_ROOT),
                                            chosen,
                                        ) {
                                            Ok(()) => auto_update_result(chosen),
                                            Err(error) => {
                                                kobo_protocol::DeviceResult::Failed(error)
                                            }
                                        }
                                    }
                                    kobo_protocol::DeviceRequest::ReadTimeZone => {
                                        kobo_policy::zones::answer(
                                            kobod::time_zone::chosen(Path::new(COBALT_ROOT)),
                                            firmware_offset_minutes(),
                                        )
                                    }
                                    kobo_protocol::DeviceRequest::SetTimeZone { zone } => {
                                        // Empty forgets the choice; anything
                                        // else must be a city on the list.
                                        let picked = kobo_policy::zones::find(zone);
                                        if !zone.is_empty() && picked.is_none() {
                                            kobo_protocol::DeviceResult::Failed(
                                                kobo_protocol::DeviceError::InvalidInput,
                                            )
                                        } else {
                                            match kobod::time_zone::choose(
                                                Path::new(COBALT_ROOT),
                                                picked,
                                            ) {
                                                Ok(()) => kobo_policy::zones::answer(
                                                    picked,
                                                    firmware_offset_minutes(),
                                                ),
                                                Err(error) => {
                                                    kobo_protocol::DeviceResult::Failed(error)
                                                }
                                            }
                                        }
                                    }
                                    kobo_protocol::DeviceRequest::ReadUpdateChannel => {
                                        update_channel_result(crate::autoupdate::preferences(
                                            Path::new(COBALT_ROOT),
                                        ))
                                    }
                                    kobo_protocol::DeviceRequest::SetUpdateChannel { channel } => {
                                        let current =
                                            crate::autoupdate::preferences(Path::new(COBALT_ROOT));
                                        let chosen = crate::autoupdate::Preferences {
                                            channel: *channel,
                                            ..current
                                        };
                                        match crate::autoupdate::set_preferences(
                                            Path::new(COBALT_ROOT),
                                            chosen,
                                        ) {
                                            Ok(()) => update_channel_result(chosen),
                                            Err(error) => {
                                                kobo_protocol::DeviceResult::Failed(error)
                                            }
                                        }
                                    }
                                    // Answered by probing the hardware again
                                    // rather than from anything cached, so
                                    // the screen built from it describes the
                                    // reader it is drawn on. That screen
                                    // exists to be photographed as evidence a
                                    // build ran here, and evidence read fresh
                                    // is worth more than evidence remembered.
                                    kobo_protocol::DeviceRequest::ReadIdentity => read_identity()
                                        .map_or_else(
                                            || services.handle(request.clone()),
                                            kobo_protocol::DeviceResult::Identity,
                                        ),
                                    kobo_protocol::DeviceRequest::MarkNoticesRead => {
                                        notices_changed = notices.mark_read();
                                        kobo_protocol::DeviceResult::Done
                                    }
                                    kobo_protocol::DeviceRequest::ClearNotices => {
                                        notices.clear();
                                        notices_changed = true;
                                        kobo_protocol::DeviceResult::Done
                                    }
                                    kobo_protocol::DeviceRequest::OpenNotice { id } => {
                                        notice_open = notices.target(*id, Path::new(LIBRARY));
                                        if notice_open.is_some() {
                                            kobo_protocol::DeviceResult::Done
                                        } else {
                                            kobo_protocol::DeviceResult::Failed(
                                                kobo_protocol::DeviceError::NotFound,
                                            )
                                        }
                                    }
                                    _ => services.handle(request.clone()),
                                }
                            };
                            // Every Bluetooth reply passes through here, so
                            // this is the one place that has to know the band
                            // shows a Bluetooth mark. A reply that changes the
                            // answer repaints on the spot rather than waiting
                            // for the next screen.
                            if let kobo_protocol::DeviceResult::Bluetooth {
                                enabled, devices, ..
                            } = &result
                            {
                                let connected =
                                    *enabled && devices.iter().any(|device| device.connected);
                                if status.observe_bluetooth(connected) {
                                    repaint(
                                        &mut apps,
                                        front,
                                        display,
                                        whole_screen,
                                        &mut surface,
                                        &mut panel,
                                        &home,
                                        &mut status,
                                    )?;
                                }
                            }
                            // The same for a request that just changed the
                            // radio, so the band moves with the switch rather
                            // than on the next poll.
                            if matches!(
                                request,
                                kobo_protocol::DeviceRequest::SetWifi { .. }
                                    | kobo_protocol::DeviceRequest::JoinWifi { .. }
                                    | kobo_protocol::DeviceRequest::DisconnectWifi
                                    | kobo_protocol::DeviceRequest::SetTimeZone { .. }
                            ) && status.refresh()
                            {
                                repaint(
                                    &mut apps,
                                    front,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    &mut panel,
                                    &home,
                                    &mut status,
                                )?;
                            }
                            apps[index].answer(frame.request_id, result);
                            if notices_changed {
                                tell_launcher(&mut apps, &home, &notices, false)?;
                            }
                            if let Some((app, document)) = notice_open {
                                match open_application(
                                    &mut apps,
                                    &mut next_id,
                                    &catalogue,
                                    &app,
                                    whole_screen,
                                    &sender,
                                    front,
                                ) {
                                    Ok(opened) => {
                                        front = switch_to(
                                            &mut apps,
                                            front,
                                            opened,
                                            display,
                                            whole_screen,
                                            &mut surface,
                                            &mut panel,
                                            &home,
                                            &mut status,
                                        )?;
                                        open_document(&mut apps, opened, document)?;
                                    }
                                    Err(error) => {
                                        println!("notice open refused: {error}");
                                        visited.push(error);
                                    }
                                }
                            }
                        }
                        Message::StoreRequest(request) => {
                            if kobod::opening::reads_what_was_saved(&request) {
                                apps[index].opening.asked();
                            }
                            // These read-only keys exist only for Settings and Home. A large
                            // library, or a card slow to list its applications,
                            // must never hold up input or the watchdog.
                            #[cfg(unix)]
                            if let Some(key) = asked_of_the_runtime(&apps[index].name, &request) {
                                let (app, request_id) = (apps[index].id, frame.request_id);
                                let done = sender.clone();
                                let asked = key.clone();
                                let started =
                                    thread::Builder::new().name("asked".into()).spawn(move || {
                                        let value = answer_for_the_runtime(&asked);
                                        let _ =
                                            done.send(Event::Asked(app, request_id, asked, value));
                                    });
                                if started.is_err() {
                                    let _ = sender.send(Event::Asked(app, request_id, key, None));
                                }
                                continue;
                            }
                            // The shelf is asked first and declines anything
                            // that is not its own, so neither side needs a
                            // list of which requests belong where.
                            let result = apps[index]
                                .shelf
                                .handle(&request)
                                .or_else(|| {
                                    kobod::displays::already_saved(&apps[index].store, &request)
                                })
                                .unwrap_or_else(|| apps[index].store.handle(&request));
                            if apps[index].name == "launcher" {
                                apps[index].selection.observe(&request, &result);
                            } else if matches!(&result,kobo_protocol::StoreResult::Saved{key} if key==kobo_ui::on_home::DISPLAY)
                            {
                                let notice = kobod::displays::changed(&apps[index].name);
                                if let Some(home) = apps
                                    .iter_mut()
                                    .find(|app| app.id == front && app.name == "launcher")
                                {
                                    home.send(notice)?;
                                }
                            }
                            if apps[index].name == "settings" {
                                if let kobo_protocol::StoreResult::Saved { key } = &result {
                                    wallpaper.saved(key, wifi.as_ref());
                                    if key == kobo_policy::awake::KEY {
                                        let root = Path::new(COBALT_ROOT);
                                        awake_holds.settle(&kobod::awake::agreed(root));
                                    }
                                }
                            }
                            // Sync asks for a window by saving its settings or
                            // a request, and only by that: it has no way to
                            // start the engine itself.
                            if apps[index].name == "syncthing"
                                && matches!(
                                    &request,
                                    kobo_protocol::StoreRequest::Save { key, .. }
                                        if crate::syncthing::asks_for_a_window(key)
                                )
                            {
                                sync_windows.asked = true;
                            }
                            // The same for Tailscale: its switch and its
                            // requests are saved words the runtime acts on.
                            if apps[index].name == "tailscale"
                                && matches!(
                                    &request,
                                    kobo_protocol::StoreRequest::Save { key, .. }
                                        if crate::tailscale::asks_for_the_service(key)
                                )
                            {
                                tailscale.asked = true;
                            }
                            // Light or dark is acted on with the save
                            // rather than at the band's next look, so the
                            // screen Settings draws in answer to the tap is
                            // already the one that was asked for.
                            if apps[index].name == "settings"
                                && matches!(
                                    &request,
                                    kobo_protocol::StoreRequest::Save { key, .. }
                                        if key == kobod::appearance::APPEARANCE_KEY
                                )
                            {
                                settle_scheme();
                            }
                            // An export the owner made is copied where they
                            // will look for it: the reader's own disk.
                            if let kobo_protocol::StoreRequest::Save { key, value } = &request {
                                if key == kobo_policy::exports::OFFER_KEY
                                    && matches!(&result, kobo_protocol::StoreResult::Saved { .. })
                                {
                                    copy_export_to_disk(&apps[index], value, Path::new(LIBRARY));
                                }
                            }
                            reply(
                                &mut apps[index],
                                frame.request_id,
                                Message::StoreResult(result),
                            )?;
                        }
                        Message::ShellRequest(request) => {
                            if let Some(event) = apps[index].shells.handle(request) {
                                reply(
                                    &mut apps[index],
                                    frame.request_id,
                                    Message::ShellEvent(event),
                                )?;
                            }
                        }
                        Message::Spawn { task, work } => {
                            // One line for each message over an open
                            // connection would bury everything else.
                            if !kobo_policy::tasks::is_beside(&work) {
                                println!("task {} started for {}", task.0, apps[index].name);
                            }
                            if let Some(outcome) = apps[index]
                                .tasks
                                .submit(task, work)
                                .err()
                                .and_then(kobo_policy::tasks::RejectReason::outcome)
                            {
                                reply(
                                    &mut apps[index],
                                    frame.request_id,
                                    Message::TaskOutcome { task, outcome },
                                )?;
                            }
                        }
                        Message::Cancel { task } => apps[index].tasks.cancel(task),
                        Message::Exit => {
                            let gone = apps.remove(index);
                            awake_holds.forget(&gone.name);
                            let ending = gone.path == home;
                            visited.push(format!(
                                "{} closed after {} screens",
                                gone.name, gone.painted
                            ));
                            let was_front = gone.id == front;
                            if ending {
                                stop_hosted(gone);
                                return Ok(finish(&apps, &visited, "the launcher was closed"));
                            }
                            if was_front {
                                let Some((home_id, visit)) =
                                    return_target(&apps, &home, &gone.visit)
                                else {
                                    stop_hosted(gone);
                                    return Ok(finish(&apps, &visited, "the launcher is gone"));
                                };
                                // The launcher is drawn first and the
                                // application cleared away after. Stopping it
                                // joins its tasks, waits for the process to
                                // end and removes its jail, and an application
                                // that closes itself on Back held the panel on
                                // its own last screen for all of that.
                                let shown = switch_to(
                                    &mut apps,
                                    front,
                                    home_id,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    &mut panel,
                                    &home,
                                    &mut status,
                                );
                                stop_hosted(gone);
                                front = shown?;
                                resume_visit(&mut apps, front, visit);
                            } else {
                                stop_hosted(gone);
                            }
                        }
                        Message::Launch { name: target } => {
                            let web = kobo_protocol::is_web_url(&target);
                            // A page of another application, said to it once
                            // it is on the panel.
                            let (target, place) = kobo_protocol::place_in(target);
                            // Spent on this launch whatever becomes of it, so
                            // one tap never opens two applications.
                            let now = apps[index].age_millis();
                            let tapped = apps[index].tap.spend(now);
                            if web && !may_open_web_link(id == front, &apps[index].declared) {
                                continue;
                            }
                            if !web && !valid_application_name(&target) {
                                trace(&format!(
                                    "{} asked to open something that is no app",
                                    apps[index].name
                                ));
                                continue;
                            }
                            if let Some(effect) = power.abort(kobod::power::Refusal::Busy) {
                                apply_power_effect(&mut apps, effect)?;
                            }
                            // The application that declares this link, if the
                            // owner tapped it and has that application. What
                            // stops it opening is printed and no more: the
                            // page still opens in the browser below.
                            let handler = (web && tapped)
                                .then(|| {
                                    kobo_catalog::links::handler(
                                        &target,
                                        &apps[index].name,
                                        |app| {
                                            crate::app_store::installed_version_of(
                                                Path::new(COBALT_ROOT),
                                                app,
                                            )
                                        },
                                    )
                                })
                                .flatten()
                                .and_then(|app| {
                                    match open_application(
                                        &mut apps,
                                        &mut next_id,
                                        &catalogue,
                                        app,
                                        whole_screen,
                                        &sender,
                                        front,
                                    ) {
                                        Ok(opened) if takes_links(&apps, opened) => Some(opened),
                                        Ok(_) => {
                                            println!("{app} is too old to be handed a link");
                                            None
                                        }
                                        Err(error) => {
                                            println!("link kept in the browser: {error}");
                                            None
                                        }
                                    }
                                });
                            // Making room for it may have moved the list.
                            let Some(index) = index_of(&apps, id) else {
                                continue;
                            };
                            // The browser asks before it follows a tapped
                            // link, and the answer that nobody else opens it
                            // is the link itself, handed back.
                            if web
                                && handler.is_none()
                                && apps[index].name == kobo_protocol::WEB_BROWSER
                            {
                                apps[index].send(Message::Launch { name: target })?;
                                continue;
                            }
                            let visit = apps[index].visit.clone();
                            let wanted = if web {
                                kobo_protocol::WEB_BROWSER
                            } else {
                                &target
                            };
                            let opening = match handler {
                                Some(opened) => Ok(opened),
                                None => open_application(
                                    &mut apps,
                                    &mut next_id,
                                    &catalogue,
                                    wanted,
                                    whole_screen,
                                    &sender,
                                    front,
                                ),
                            };
                            if !web && opening.is_err() {
                                // Opening can evict a background app and move the sender.
                                if let Some(origin) = apps.iter_mut().find(|app| app.id == id) {
                                    if kobod::navigation::ask_here(
                                        &origin.name,
                                        &target,
                                        place.as_deref(),
                                    ) {
                                        origin.send(Message::OpenDocument {
                                            id: "place:ask-browser".to_owned(),
                                        })?;
                                        continue;
                                    }
                                }
                            }
                            let instead = (!web && opening.is_err())
                                .then(|| kobod::navigation::instead(&target, place.as_deref()))
                                .flatten();
                            let (opening, target, place) = match (instead, opening) {
                                (Some((app, page)), Err(error)) => {
                                    println!("{error}, so {app} is opened");
                                    let opening = open_application(
                                        &mut apps,
                                        &mut next_id,
                                        &catalogue,
                                        app,
                                        whole_screen,
                                        &sender,
                                        front,
                                    );
                                    (opening, app.to_owned(), Some(page.to_owned()))
                                }
                                (_, opening) => (opening, target, place),
                            };
                            match opening {
                                Ok(opened) => {
                                    if web && !takes_links(&apps, opened) {
                                        link_failure = Some(id);
                                        continue;
                                    }
                                    front = switch_to(
                                        &mut apps,
                                        front,
                                        opened,
                                        display,
                                        whole_screen,
                                        &mut surface,
                                        &mut panel,
                                        &home,
                                        &mut status,
                                    )?;
                                    if !web {
                                        say_where_to(
                                            &mut apps,
                                            front,
                                            kobod::navigation::place_action(
                                                &target,
                                                place.as_deref(),
                                            ),
                                            display,
                                            whole_screen,
                                            &mut surface,
                                            &mut panel,
                                        )?;
                                    }
                                    if web
                                        || kobod::navigation::comes_back(&target, place.as_deref())
                                    {
                                        resume_visit(&mut apps, front, visit.onward(id, front));
                                    }
                                    if web {
                                        if let Some(slot) = index_of(&apps, front) {
                                            apps[slot].send(Message::Launch { name: target })?;
                                        }
                                    } else if let Some(id) = place {
                                        if let Some(slot) = index_of(&apps, front) {
                                            apps[slot].send(Message::OpenDocument { id })?;
                                        }
                                    }
                                }
                                // A launch that cannot be satisfied leaves the
                                // panel where it is. Ending the session instead
                                // would show the reader again, cost the owner
                                // half a minute and the network, and take every
                                // other application down with it, all because
                                // one entry was missing.
                                Err(error) => {
                                    if web {
                                        link_failure = Some(id);
                                    }
                                    println!("launch refused: {error}");
                                    visited.push(error);
                                }
                            }
                        }
                        Message::Hello { .. }
                        | Message::Welcome { .. }
                        | Message::Action { .. }
                        | Message::TextHold { .. }
                        | Message::TextSweep { .. }
                        | Message::TaskOutcome { .. }
                        | Message::Lifecycle(_)
                        | Message::PrepareSuspend { .. }
                        | Message::Resume { .. }
                        | Message::ScheduledWake { .. }
                        | Message::DeviceResult(_)
                        | Message::StoreResult(_)
                        | Message::CoverChanged { .. }
                        | Message::PageTurn { .. }
                        | Message::Key(_)
                        | Message::Held { .. }
                        | Message::Notices(_)
                        | Message::OpenDocument { .. }
                        | Message::ShellEvent(_) => {
                            return Err(format!(
                                "{} sent a runtime-only message",
                                apps[index].name
                            ));
                        }
                    }
                }
            }
            // Every application's work, not just the one on the panel. That is
            // the point of a background application: the answer arrives whether
            // or not anybody is looking at it.
            for app in &mut apps {
                // A terminal keeps running in the background for the same
                // reason a download does: a build that finishes while the
                // reader is elsewhere should still have finished.
                for event in app.shells.drain() {
                    app.send(Message::ShellEvent(event))?;
                }
                let finished = app.tasks.drain();
                for done in finished {
                    if !done.is_beside {
                        println!(
                            "task {} finished for {}: {}",
                            done.task.0,
                            app.name,
                            describe_outcome(&done.outcome)
                        );
                    }
                    app.send(Message::TaskOutcome {
                        task: done.task,
                        outcome: done.outcome,
                    })?;
                }
            }
            if power.state() == kobod::power::State::Preparing {
                let source = kobo_hal::power_source::read();
                let storage = power.reason() == Some(kobod::power::SleepReason::FullStorage);
                if storage && (!tools.saving_for_storage() || !kobo_abi::cable::computer_present())
                {
                    if let Some(effect) = power.abort(kobod::power::Refusal::Usb) {
                        apply_power_effect(&mut apps, effect)?;
                    }
                    tools.stop();
                    continue;
                }
                let asker = if storage
                    || matches!(
                        power.reason(),
                        Some(
                            kobod::power::SleepReason::PowerButton
                                | kobod::power::SleepReason::Cover
                        )
                    ) {
                    Asker::Owner
                } else {
                    Asker::idle(kernel_sleep.is_some() && !in_place_spent)
                };
                let wake = woken_by(source, asker);
                if let Some(effect) = wake.and_then(|reason| power.wake(reason)) {
                    apply_power_effect(&mut apps, effect)?;
                    last_activity = Instant::now();
                }
                let mut conditions = power_conditions(&apps, touch, source, asker);
                if conditions.tasks_idle {
                    conditions.panel_idle = display.finish_pending().is_ok();
                }
                let in_place = kobod::power::may_sleep_in_place(
                    kernel_sleep.is_some(),
                    in_place_spent,
                    apps.iter().any(|app| app.shells.is_open()),
                    kobo_hal::battery::detail()
                        .and_then(|detail| detail.status)
                        .as_deref(),
                    source.external,
                    source.usb,
                )
                .and_then(|()| kept_reachable());
                // A cable, the owner keeping the reader reachable, or an
                // open terminal rules out the kernel's sleep but not
                // resting, so none of them sends the reader back to sleep
                // under the stock software, which is a restart.
                let stays = matches!(
                    in_place,
                    Ok(())
                        | Err(kobod::power::InPlace::NotOnBattery
                            | kobod::power::InPlace::WifiKeptOn
                            | kobod::power::InPlace::KeptAwake
                            | kobod::power::InPlace::Terminal)
                );
                // The last save acknowledgement or display fence can take
                // longer than reopening a cover. Cancel before any wallpaper
                // reaches the panel, even on a cable where we only rest.
                if power.reason() == Some(kobod::power::SleepReason::Cover)
                    && cover_sleep.read(cover.as_mut(), &mut apps, front)?
                {
                    wake_watch.owner();
                    if let Some(effect) = power.wake(kobod::power::WakeReason::Cover) {
                        apply_power_effect(&mut apps, effect)?;
                    }
                    last_activity = Instant::now();
                    ceiling = last_activity + limits.ceiling;
                    continue;
                }
                // A listing of the card used to hold the loop, and so this
                // clock with it. It still does not count against the
                // applications waiting for it, up to a limit: a card that
                // never answers must not keep the reader from sleeping.
                // A sleep in place the owner asked for does not wait for either:
                // the listing goes on where it was when the reader wakes.
                if !(stays && asker == Asker::Owner)
                    && reading_since.is_some_and(|since| since.elapsed() < CARD_PATIENCE)
                {
                    power.owing_an_answer(navigation_millis);
                }
                // Read before the answer, which forgets who it waited for.
                let unanswered: Vec<&str> = apps
                    .iter()
                    .filter(|app| power.unanswered(app.id))
                    .map(|app| app.name.as_str())
                    .collect();
                if let Some(effect) = power.poll(navigation_millis, conditions, stays) {
                    if storage && matches!(effect, kobod::power::Effect::Handback { .. }) {
                        return Ok(finish(
                            &apps,
                            &visited,
                            "returning to Kobo for full USB storage",
                        ));
                    }
                    if let (kobod::power::Effect::Enter { generation }, Some(kernel)) =
                        (effect, kernel_sleep.as_ref())
                    {
                        if !power.entered(generation) {
                            continue;
                        }
                        if !unanswered.is_empty() {
                            say(&format!(
                                "sleeping without waiting longer for {unanswered:?}"
                            ));
                        }
                        // On a cable the kernel is not asked at all: suspending
                        // a MediaTek reader there is reported to hang it, and
                        // with the battery being charged there is nothing a
                        // real sleep would save. Nor while the owner keeps the
                        // reader reachable, since sleeping takes it off the
                        // network, nor with a terminal open, whose programs a
                        // sleeping kernel would freeze. The reader rests
                        // instead, and once neither a cable nor a hold is in
                        // the way while it rests, it goes on to sleep properly.
                        //
                        // A sleep that fails is a rest as well, and is tried
                        // again after a while. It used to end the session
                        // there and then, which is a restart: an owner who
                        // pressed the power button a moment after waking the
                        // reader, while its radios were still coming back,
                        // watched it restart instead of sleep.
                        let mut light = Dimmed::new(frontlight);
                        let mut cover_watch = CoverWatch {
                            sensor: cover.as_mut(),
                            last: None,
                        };
                        let mut failures = 0;
                        let mut picture_up = false;
                        let mut clock = std::mem::take(&mut wallpaper);
                        let mut rest = if apps.iter().any(|app| app.shells.is_open()) {
                            Some(None)
                        } else if free_to_sleep() {
                            None
                        } else {
                            Some(Some(Duration::ZERO))
                        };
                        let slept_here = loop {
                            if let Some(free) = rest {
                                let rested = rest_here(
                                    display,
                                    whole_screen,
                                    picture_up,
                                    &mut light,
                                    watchdog,
                                    &events,
                                    &sender,
                                    &mut cover_watch,
                                    &mut clock,
                                    wifi.as_ref(),
                                    free,
                                );
                                match rested {
                                    Rested::Woke(rested) => break Slept::Rested(rested),
                                    Rested::Stopping => break Slept::Wanted(STOPPING),
                                    Rested::Free => {}
                                }
                                picture_up = true;
                            }
                            let slept = sleep_here(
                                kernel,
                                display,
                                whole_screen,
                                picture_up,
                                wifi.as_ref(),
                                bluetooth.as_ref(),
                                &mut light,
                                watchdog,
                                &events,
                                &sender,
                                &mut cover_watch,
                                &mut clock,
                            );
                            picture_up = true;
                            match slept {
                                Slept::Refresh => {
                                    rest = None;
                                    failures = 0;
                                }
                                Slept::Failed(why) if failures < SLEEP_RETRIES => {
                                    failures += 1;
                                    say(&format!(
                                        "could not sleep in place ({why}); resting, and trying again in {}",
                                        how_long(SLEEP_RETRY_AFTER)
                                    ));
                                    rest = Some(Some(SLEEP_RETRY_AFTER));
                                }
                                ended => break ended,
                            }
                        };
                        // A finger that lifted while the reader slept is never
                        // reported. Kept, it would refuse every sleep from here
                        // to the next touch. One that is still down is reported
                        // again while the screen comes back.
                        if touch.1.forget() {
                            say("forgot a touch from before the sleep");
                        }
                        // Remove the sleeping image before the light comes back.
                        // This is outside the paint loop and the clock's alarm loop.
                        if clear_on_wake(&slept_here, display.profile()) {
                            watchdog.beat();
                            panel.forget();
                            surface.clear(kobo_ui::tone::PAPER);
                            if let Err(why) = panel.paint_waiting(display, whole_screen, &surface) {
                                say(&format!("could not clear the sleeping picture: {why}"));
                            } else if let Err(why) = display.finish_pending() {
                                say(&format!("could not confirm the wake clear: {why}"));
                            }
                            // Always try to restore the app, even if the clear failed.
                            watchdog.beat();
                        }
                        light.back();
                        let cover_moved = cover_watch.last;
                        // Whether anything was pressed or touched while the
                        // screen was coming back.
                        let mut blind = false;
                        if !matches!(slept_here, Slept::Failed(_) | Slept::Cannot(_)) {
                            // Restore the whole app even if it matches the last
                            // frame or the clear. Refresh the clock and battery too.
                            // Asleep is when nobody is looking, so a reader that
                            // slept through sunset wakes already dark.
                            settle_scheme();
                            panel.forget();
                            status.refresh();
                            panel.waiting(|panel| {
                                repaint(
                                    &mut apps,
                                    front,
                                    display,
                                    whole_screen,
                                    &mut surface,
                                    panel,
                                    &home,
                                    &mut status,
                                )
                            })?;
                            // The screen takes a second to come back, and an
                            // owner who has pressed the button and sees the
                            // sleeping picture still there presses again, or
                            // taps. Those used to wait in the queue and then
                            // be acted on in order, against a screen they
                            // were never aimed at: the second press put the
                            // reader straight back to sleep, and a tap opened
                            // whatever lay under it. They are dropped once
                            // the screen has landed, and a finger still down
                            // is ignored until it lifts.
                            if let Err(why) = display.finish_pending() {
                                panel.forget();
                                say(&format!("could not confirm the wake redraw: {why}"));
                            }
                            blind = input_waiting(&events, &sender);
                            finger_down = !touch.1.is_quiet();
                            swallow_gesture = finger_down;
                        }
                        match slept_here {
                            Slept::Woke(asleep, owner) => {
                                // With the kernel's own word for what woke
                                // it, where it gives one: that is what tells
                                // a reader its owner woke from one a radio or
                                // a clock did.
                                say(&format!(
                                    "slept in place for {}{}",
                                    how_long(asleep),
                                    kobo_hal::sleep::last_wake_reason()
                                        .map_or_else(String::new, |reason| format!(" ({reason})"))
                                ));
                                slept = true;
                                wake_watch.woke(
                                    u64::try_from(navigation_started.elapsed().as_millis())
                                        .unwrap_or(u64::MAX),
                                );
                                if owner || blind {
                                    wake_watch.owner();
                                }
                                // Which of the kernel's wake sources woke it
                                // is not known yet when the applications are
                                // told, so they hear that the kernel did.
                                if let Some(effect) = power.wake(kobod::power::WakeReason::Backend)
                                {
                                    apply_power_effect(&mut apps, effect)?;
                                }
                            }
                            Slept::Rested(rested) => {
                                say(&format!("rested for {}", how_long(rested)));
                                slept = true;
                                wake_watch.woke(
                                    u64::try_from(navigation_started.elapsed().as_millis())
                                        .unwrap_or(u64::MAX),
                                );
                                wake_watch.owner();
                                if let Some(effect) = power.wake(kobod::power::WakeReason::Backend)
                                {
                                    apply_power_effect(&mut apps, effect)?;
                                }
                            }
                            Slept::Refresh => unreachable!("the sleep loop consumes desk alarms"),
                            Slept::Wanted(why) => {
                                say(&format!("{why} before the reader slept; staying awake"));
                                if let Some(effect) = power.wake(kobod::power::WakeReason::Touch) {
                                    apply_power_effect(&mut apps, effect)?;
                                }
                            }
                            Slept::Cannot(why) => {
                                say(&format!(
                                    "cannot sleep in place ({why}); handing back to sleep"
                                ));
                                return Ok(finish(
                                    &apps,
                                    &visited,
                                    "saved app work; returning power ownership to the reader",
                                ));
                            }
                            Slept::Failed(why) => {
                                say(&format!(
                                    "could not sleep in place ({why}), {SLEEP_RETRIES} tries after the first; handing back to sleep"
                                ));
                                // The radios have to be whole before they are
                                // handed back, and are coming back on a
                                // thread of their own.
                                if !radios_settled(watchdog, RADIOS_RETURN_WAIT) {
                                    say("the radios had not come back when the reader was handed back");
                                }
                                return Ok(finish(
                                    &apps,
                                    &visited,
                                    "saved app work; returning power ownership to the reader",
                                ));
                            }
                        }
                        // What the cover did while the reader rested, for
                        // the application in front, as at any other time.
                        if let (Some(magnet), Some(index)) = (cover_moved, index_of(&apps, front)) {
                            apps[index].send(kobo_protocol::Message::CoverChanged {
                                magnet_present: magnet == kobo_hal::cover::Magnet::Present,
                            })?;
                        }
                        // A rest on a cable keeps the clock running for as
                        // long as the reader lies there, a night of charging
                        // included, and the press that ends it is the owner
                        // back, so the session limit starts again from here.
                        last_activity = Instant::now();
                        ceiling = last_activity + limits.ceiling;
                        continue;
                    }
                    if let Err(why) = in_place {
                        if kernel_sleep.is_some() {
                            say(&format!("not sleeping in place: {why:?}"));
                        }
                    }
                    // A sleep given up used to leave no trace, and to an owner
                    // it looks like a power button that does nothing. Say why,
                    // whose work was still going, and who had not answered.
                    if let kobod::power::Effect::Resume {
                        reason: kobod::power::WakeReason::Cancelled,
                        ..
                    } = effect
                    {
                        let busy: Vec<&str> = apps
                            .iter()
                            .filter(|app| !app.tasks.is_quiescent())
                            .map(|app| app.name.as_str())
                            .collect();
                        say(&format!(
                            "sleep given up: {:?}; work still going in {busy:?}, no answer from {unanswered:?}",
                            power.last_refusal()
                        ));
                    }
                    if apply_power_effect(&mut apps, effect)? {
                        return Ok(finish(
                            &apps,
                            &visited,
                            "saved app work; returning power ownership to the reader",
                        ));
                    }
                    last_activity = Instant::now();
                }
            }
        }
    })();

    if let Some(radio) = &bluetooth {
        while_beating(watchdog, || radio.stop_scan());
    }
    let_updates_finish(watchdog);
    for app in apps {
        stop_hosted(app);
    }
    close_the_cable_link();
    // Whichever way the session ended, and only now: see where it was set
    // up.
    while_beating(watchdog, || drop(swap));
    result
}

/// Carries out a power decision. Entering kernel sleep is not one of them:
/// the loop does that itself through `sleep_here`, where the radios, the
/// light and the queued input are to hand, and only when the owner has
/// chosen it on a reader where it was measured. Reaching it here would mean
/// that choice was skipped.
fn apply_power_effect(apps: &mut [Hosted], effect: kobod::power::Effect) -> Result<bool, String> {
    use kobod::power::Effect;
    trace(&format!("power effect {effect:?}"));
    match effect {
        Effect::Prepare { generation } => {
            for app in apps.iter_mut() {
                app.tasks.pause();
            }
            for app in apps {
                app.send(Message::PrepareSuspend { generation })?;
            }
        }
        Effect::Resume { generation, reason } => {
            for app in apps.iter_mut() {
                app.tasks.resume();
            }
            for app in apps {
                app.send(Message::Resume { generation, reason })?;
            }
        }
        Effect::Handback { .. } => return Ok(true),
        Effect::Enter { .. } => {
            return Err("Kernel sleep was decided without a sleep backend.".into())
        }
    }
    Ok(false)
}

/// A dense wallpaper can remain visible through the first GC16 redraw
/// on the Clara BW. Leave interrupted sleep and background alarms alone.
fn clear_on_wake(outcome: &Slept, profile: &kobo_profile::DeviceProfile) -> bool {
    matches!(outcome, Slept::Woke(..) | Slept::Rested(_))
        && (profile.id == kobo_profile::CLARA_BW_391.id
            || profile.id == kobo_profile::CLARA_BW_395.id)
}

/// How a sleep in place ended.
enum Slept {
    /// A timed network refresh. Keep the foreground app asleep.
    Refresh,
    /// The kernel slept this long and woke, and whether the owner had
    /// already touched, typed or pressed a button by the time it was awake.
    Woke(Duration, bool),
    /// On a cable the kernel was never asked: the reader rested, showing the
    /// sleeping picture with the light off, for this long, until the power
    /// button woke it.
    Rested(Duration),
    /// Something on the way down called the sleep off, named for the log.
    Wanted(&'static str),
    /// This reader cannot sleep here as it stands, and waiting changes
    /// nothing: Bluetooth is on and could not be brought back afterwards.
    /// It is handed back to sleep at once, before the sleeping picture.
    Cannot(String),
    /// The radios would not go off, or the kernel kept refusing or kept
    /// waking at once. The reader rests and the sleep is tried again; only
    /// when that has failed [`SLEEP_RETRIES`] times is it handed back to
    /// sleep, as it was before sleeping in place.
    Failed(String),
}

/// How many sets of radios switched off for a sleep are still being brought
/// back.
///
/// The bringing back runs on a thread of its own so the panel answers the
/// moment the reader wakes. Until it is done, a switch thrown in Settings
/// would race it, and could be undone by it, so radio requests are answered
/// busy meanwhile, as they are while the session's network recovery runs;
/// and the next sleep waits for it rather than have it power a radio back
/// on under the kernel. A count rather than a yes or no, because a sleep
/// given up on its way down starts a bringing back of its own behind one
/// that is still running.
static RADIOS_RETURNING: AtomicUsize = AtomicUsize::new(0);

/// Held by the one thread that is bringing radios back, so a second waits
/// for the first rather than working the same chip beside it.
static RESTORING: Mutex<()> = Mutex::new(());

/// Whether a sleep is waiting for the radios of the last one.
///
/// Bringing Wi-Fi back ends with a wait for the network to answer, twenty
/// seconds of it when the reader has been carried away from every network
/// it knows, and a recovery after that. A sleep asked for meanwhile waited
/// out all of it with the session's screen still up and nothing read from
/// the panel or the buttons, and a wait that outlasted a minute ended the
/// session, which is a restart. None of that wait is worth holding a sleep
/// for, since the radios are about to go off again. So the thread bringing
/// them back looks at this between its steps and stops at the next one, and
/// what it left undone is owed to the next wake.
static SLEEP_WAITING: AtomicBool = AtomicBool::new(false);

/// Set when the session ended because the battery was empty, so the hand-back
/// after it powers the reader off instead of starting the stock reader. The
/// session's result is a summary for the log, and this is the one ending that
/// has to change what the hand-back does.
static BATTERY_EMPTY: AtomicBool = AtomicBool::new(false);

/// What a wake could not put back, or was stopped before putting back, and
/// the next bringing back still owes the owner.
///
/// Without it, a radio the last wake left off read as a radio the owner had
/// switched off: the next sleep found it off, so the next wake left it off,
/// and Wi-Fi or a keyboard stayed gone until somebody went looking for the
/// switch. The same goes for a chip whose power did not come back in time,
/// which nothing ever asked again. The owner's own switch clears what is
/// owed for that radio, since what they chose last is what stands.
struct Owed {
    /// The Wi-Fi radio as it was when it was put down, kept because on an
    /// i.MX reader it records the driver that has to be loaded again, and
    /// that cannot be read back from a reader whose driver is out.
    radio: Option<kobo_hal::sleep::WifiRadio>,
    wifi_power: bool,
    wifi: bool,
    bluetooth: bool,
}

static OWED: Mutex<Owed> = Mutex::new(Owed {
    radio: None,
    wifi_power: false,
    wifi: false,
    bluetooth: false,
});

fn owed() -> std::sync::MutexGuard<'static, Owed> {
    OWED.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How long the next sleep waits for the radios of the last one to settle.
/// The wait is cut short from the other side, see [`SLEEP_WAITING`], so this
/// is only reached by a step that will not end: a chip that does not answer
/// its power node, or a Bluetooth service that does not answer its bus.
const RADIOS_RETURN_WAIT: Duration = Duration::from_secs(60);

/// How long Bluetooth may take to let go of its radio once switched off.
const BLUETOOTH_RELEASE: Duration = Duration::from_secs(3);

/// What a sleep switched off and has to put back.
struct Switched {
    radio: Option<kobo_hal::sleep::WifiRadio>,
    /// The chip was powered. It is powered again on waking whatever the
    /// owner's switch says, because the switch needs the interface there to
    /// work at all.
    wifi_powered: bool,
    /// The owner's own Wi-Fi switch was on: only then is the interface
    /// raised and the supplicant asked to reconnect.
    wifi_enabled: bool,
    bluetooth_enabled: bool,
}

impl Switched {
    /// Nothing switched off, for a sleep given up before it reached the
    /// radios. Bringing this back puts back only what an earlier wake owes.
    const fn nothing() -> Self {
        Self {
            radio: None,
            wifi_powered: false,
            wifi_enabled: false,
            bluetooth_enabled: false,
        }
    }

    /// Brings back what this sleep switched off and what an earlier wake
    /// still owed, on a thread of its own, one such thread at a time.
    fn comes_back(
        self,
        wifi: Option<kobo_hal::wifi::Wifi>,
        bluetooth: Option<kobo_hal::bluetooth::Bluetooth>,
    ) {
        RADIOS_RETURNING.fetch_add(1, AtomicOrdering::AcqRel);
        thread::spawn(move || {
            {
                let _one_at_a_time = RESTORING
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                self.restore(wifi.as_ref(), bluetooth.as_ref());
            }
            RADIOS_RETURNING.fetch_sub(1, AtomicOrdering::AcqRel);
        });
    }

    /// Wi-Fi's power first, then the request to reconnect, then Bluetooth,
    /// and only then the wait for the network. The request is quick and the
    /// supplicant associates by itself once it has it, so Bluetooth is
    /// started beside that rather than after it: a keyboard used to wait out
    /// the whole of the network's twenty seconds on a reader that had been
    /// carried out of range. Bluetooth still follows Wi-Fi's power, because
    /// the two share one chip and the stock software raises them in that
    /// order.
    fn restore(
        self,
        wifi: Option<&kobo_hal::wifi::Wifi>,
        bluetooth: Option<&kobo_hal::bluetooth::Bluetooth>,
    ) {
        let earlier = std::mem::replace(
            &mut *owed(),
            Owed {
                radio: None,
                wifi_power: false,
                wifi: false,
                bluetooth: false,
            },
        );
        let wifi_wanted = self.wifi_enabled || earlier.wifi;
        let bluetooth_wanted = self.bluetooth_enabled || earlier.bluetooth;
        // This sleep's reading of the radio where it put one down, since it
        // is the newer; otherwise the one an earlier wake could not raise.
        let radio = if self.wifi_powered {
            self.radio
        } else if earlier.wifi_power {
            earlier.radio
        } else {
            None
        };
        let deadline = Instant::now() + WIFI_RETURN;
        // With no radio to raise, the chip is as it was: either Wi-Fi was
        // never started in this boot, or only the reconnect is owed.
        let powered = match radio {
            None => true,
            Some(radio) => match radio.power_up() {
                Ok(()) => true,
                Err(error) => {
                    say(&format!(
                        "Wi-Fi did not come back after sleep ({error}); it is tried again at the next wake"
                    ));
                    let mut later = owed();
                    later.radio = Some(radio);
                    later.wifi_power = true;
                    later.wifi = wifi_wanted;
                    false
                }
            },
        };
        let mut asked = false;
        if let (true, true, Some(wifi)) = (powered, wifi_wanted, wifi) {
            asked = ask_to_reconnect(wifi, deadline);
            if !asked {
                owed().wifi = true;
            }
        }
        if let (true, Some(bluetooth)) = (bluetooth_wanted, bluetooth) {
            if SLEEP_WAITING.load(AtomicOrdering::Acquire) {
                owed().bluetooth = true;
            } else {
                let started = Instant::now();
                match bluetooth.set_enabled(true) {
                    kobo_protocol::DeviceResult::Bluetooth { enabled: true, .. } => {
                        trace(&format!(
                            "Bluetooth came back {} ms after it was asked",
                            started.elapsed().as_millis()
                        ));
                    }
                    other => {
                        let why = match other {
                            kobo_protocol::DeviceResult::Failed(error) => format!("{error:?}"),
                            _ => "it still reads off".to_owned(),
                        };
                        say(&format!(
                            "Bluetooth did not come back after sleep ({why}, {} ms); it is tried again at the next wake",
                            started.elapsed().as_millis()
                        ));
                        owed().bluetooth = true;
                    }
                }
            }
        }
        if let (true, Some(wifi)) = (asked, wifi) {
            await_association(wifi, deadline);
        }
    }
}

/// How long a sleep that failed rests before the kernel is asked again.
///
/// Most failures pass by themselves: radios still coming back from the last
/// wake, a display that had not finished, a charger driver that had just
/// seen a cable move. Long enough for those, and short enough that a reader
/// put in a bag is asleep properly within a few minutes.
const SLEEP_RETRY_AFTER: Duration = Duration::from_secs(3 * 60);

/// How many times a failed sleep is tried again before the reader is handed
/// back to sleep under the stock software.
///
/// Handing back is a restart, and the reader comes up awake, so it is the
/// last thing tried and never the first: it used to follow the first
/// failure, in front of an owner who had only pressed the power button.
/// After this many it is done all the same, because a reader that cannot be
/// put to sleep from here would otherwise lie awake behind the sleeping
/// picture until its battery was gone.
const SLEEP_RETRIES: u32 = 3;

/// The front light across a sleep: off once the sleeping picture is up, and
/// back at the level it had when the reader wakes.
///
/// One of these spans a whole sleep, however many rests and attempts it is
/// made of. Each of them used to read the level, switch the light off and
/// put it back by itself, so a rest that went on to a sleep lit the reader
/// for the moment between the two, and a level that failed to go back was
/// read as the owner's own the next time and put back as nothing.
struct Dimmed<'a> {
    frontlight: Option<&'a kobo_hal::frontlight::Frontlight>,
    level: Option<u8>,
    off: bool,
}

impl<'a> Dimmed<'a> {
    fn new(frontlight: Option<&'a kobo_hal::frontlight::Frontlight>) -> Self {
        Self {
            frontlight,
            level: frontlight.and_then(kobo_hal::frontlight::Frontlight::percent),
            off: false,
        }
    }

    fn off(&mut self) {
        if let (false, Some(frontlight), Some(_)) = (self.off, self.frontlight, self.level) {
            let _ = frontlight.set(0);
            self.off = true;
        }
    }

    /// Puts the level back, asking a second time if the first is refused: a
    /// light driver that has only just resumed can refuse one write.
    fn back(&mut self) {
        if let (true, Some(frontlight), Some(level)) = (self.off, self.frontlight, self.level) {
            if frontlight.set(level).is_err() {
                thread::sleep(Duration::from_millis(100));
                if let Err(error) = frontlight.set(level) {
                    say(&format!("the front light did not come back on: {error}"));
                }
            }
            self.off = false;
        }
    }
}

/// Why this reader cannot sleep here as it stands, where no amount of
/// waiting changes it. Looked for before the sleeping picture goes up, so
/// such a reader is handed back as it was and not left lying awake behind
/// the picture for the retries first. On i.MX the Bluetooth chip is
/// attached by a program the runtime does not run, so once off it could not
/// be brought back; and a radio that is on with nothing here to switch it
/// off stays on.
fn cannot_sleep_here(
    kernel: &kobo_hal::sleep::KernelSleep,
    bluetooth: Option<&kobo_hal::bluetooth::Bluetooth>,
) -> Option<String> {
    let held = kobo_hal::sleep::bluetooth_held();
    if matches!(kernel.family(), kobo_hal::sleep::Family::Imx { .. }) && held != Some(false) {
        return Some(
            "Bluetooth is on, and this reader could not bring it back after sleeping".to_owned(),
        );
    }
    (held == Some(true) && bluetooth.is_none())
        .then(|| "Bluetooth is on and cannot be switched off here".to_owned())
}

/// Puts the kernel to sleep with the session still holding the panel, and
/// returns once it has woken.
///
/// The applications have already saved. The sleeping picture goes up first,
/// so the owner sees the reader going to sleep whatever has to be waited for
/// after it, and the caller repaints the session's screen once the reader is
/// awake. Then the radios of the last sleep are waited for, and told to
/// hurry; then both halves of the shared radio go off and are proved off,
/// because either one left on wakes the kernel within milliseconds. A radio
/// whose state cannot be read counts as on, and the sleep fails. The front
/// light goes off so a reader asleep in a bag is not lit.
///
/// Before every request to the kernel the cable is looked for again, because
/// suspending this chip on a cable is reported to hang it, and the seconds
/// spent switching radios off are long enough to plug one in. A developer
/// session that starts holding the reader awake in those seconds stops the
/// sleep the same way.
///
/// Everything comes back on a thread of its own once the kernel returns, so
/// the panel answers the owner at once while Wi-Fi takes its two seconds.
///
/// A press of the power button, an opened cover or a request to stop that
/// arrives on the way down abandons the sleep, and is looked for at every
/// step of the way rather than only once the radios are off: a second press
/// from an owner who saw nothing happen used to be read only then, after a
/// wait of up to a minute, and cost a whole round of switching both radios
/// off and on. A touch does not, see [`called_back`].
#[allow(
    clippy::too_many_arguments,
    reason = "each is a separate piece of hardware"
)]
fn sleep_here(
    kernel: &kobo_hal::sleep::KernelSleep,
    display: &DisplaySession,
    whole_screen: Rect,
    picture_up: bool,
    wifi: Option<&kobo_hal::wifi::Wifi>,
    bluetooth: Option<&kobo_hal::bluetooth::Bluetooth>,
    light: &mut Dimmed<'_>,
    watchdog: &Watchdog,
    events: &mpsc::Receiver<Event>,
    sender: &Sender<Event>,
    cover: &mut CoverWatch<'_>,
    clock: &mut desk::Clock,
) -> Slept {
    watchdog.beat();
    if !picture_up {
        if let Some(why) = cannot_sleep_here(kernel, bluetooth) {
            return Slept::Cannot(why);
        }
    }
    if !picture_up || clock.due() {
        if picture_up {
            if let Err(ended) = wait_for_radios(watchdog, RADIOS_RETURN_WAIT, || {
                called_back(events, sender, cover)
            }) {
                return ended;
            }
        }
        clock.draw(display, whole_screen, wifi);
    }
    // A slow feed can keep the sleeping picture up for several seconds.
    light.off();
    if let Err(why) = clock.wait(display, whole_screen, watchdog, || {
        called_back(events, sender, cover)
    }) {
        return Slept::Wanted(why);
    }
    watchdog.beat();
    let given_up = |ended: Slept| {
        // Whatever the last wake was told to leave for later is put back
        // now, since this sleep is not going to be the one that follows it.
        Switched::nothing().comes_back(wifi.cloned(), bluetooth.cloned());
        ended
    };
    SLEEP_WAITING.store(true, AtomicOrdering::Release);
    let waited = Instant::now();
    let held_up = loop {
        if let Some(why) = called_back(events, sender, cover) {
            break Some(Slept::Wanted(why));
        }
        if RADIOS_RETURNING.load(AtomicOrdering::Acquire) == 0 {
            break None;
        }
        if waited.elapsed() >= RADIOS_RETURN_WAIT {
            break Some(Slept::Failed(
                "the radios from the last sleep had not come back".to_owned(),
            ));
        }
        watchdog.beat();
        thread::sleep(Duration::from_millis(100));
    };
    SLEEP_WAITING.store(false, AtomicOrdering::Release);
    if let Some(ended) = held_up {
        return given_up(ended);
    }
    watchdog.beat();
    // The same on a retry, where the picture is already up: Bluetooth
    // switched on while the reader rested.
    if matches!(kernel.family(), kobo_hal::sleep::Family::Imx { .. })
        && kobo_hal::sleep::bluetooth_held() != Some(false)
    {
        return given_up(Slept::Failed(
            "Bluetooth is on, and this reader could not bring it back after sleeping".to_owned(),
        ));
    }
    let radio = kernel.wifi_radio();
    let Some(wifi_powered) = radio
        .as_ref()
        .map_or(Some(false), kobo_hal::sleep::WifiRadio::powered)
    else {
        return given_up(Slept::Failed(
            "the Wi-Fi radio's state could not be read".to_owned(),
        ));
    };
    let switched = Switched {
        wifi_enabled: wifi_powered
            && wifi.is_some_and(|wifi| {
                matches!(
                    wifi.state(),
                    kobo_protocol::DeviceResult::Wifi { enabled: true, .. }
                )
            }),
        bluetooth_enabled: bluetooth.is_some_and(|bluetooth| {
            matches!(
                bluetooth.state(),
                kobo_protocol::DeviceResult::Bluetooth { enabled: true, .. }
            )
        }),
        radio,
        wifi_powered,
    };
    watchdog.beat();
    if let Err(why) = radios_down(&switched, wifi, bluetooth, watchdog) {
        switched.comes_back(wifi.cloned(), bluetooth.cloned());
        return Slept::Failed(why);
    }
    trace("radios off; asking the kernel to sleep");
    let outcome = suspend_until_input(
        kernel,
        display,
        whole_screen,
        watchdog,
        clock,
        switched.wifi_enabled,
        || called_back(events, sender, cover),
    );
    switched.comes_back(wifi.cloned(), bluetooth.cloned());
    outcome
}

/// A local wallpaper alarm is an intermediate wake. Keep the session
/// suspended and the radios off until a person or a feed needs them.
fn suspend_until_input(
    kernel: &kobo_hal::sleep::KernelSleep,
    display: &DisplaySession,
    whole_screen: Rect,
    watchdog: &Watchdog,
    clock: &mut desk::Clock,
    wifi_enabled: bool,
    mut called_back: impl FnMut() -> Option<&'static str>,
) -> Slept {
    loop {
        // The reader may have crossed midnight while the radios went down.
        // Keep an alarm from being consumed during a kernel settle/retry.
        if clock.due() {
            if wifi_enabled && clock.network_due() {
                break Slept::Refresh;
            }
            clock.draw(display, whole_screen, None);
            watchdog.beat();
        }
        let alarm = clock.alarm();
        // A foreign alarm must never be replaced. If we cannot arrange the
        // next wake, avoid leaving a dated edition on screen indefinitely.
        if alarm.is_none() && clock.scheduled() && !clock.due() {
            paint_sleeping(display, whole_screen, false);
        }
        let mut interrupted = None;
        let slept = kernel.enter(
            |pause| {
                watchdog.beat();
                thread::sleep(pause);
                watchdog.beat();
            },
            || {
                interrupted = called_back().or_else(|| (!free_to_sleep()).then_some(HELD));
                interrupted.is_some() || clock.due()
            },
        );
        watchdog.beat();
        let scheduled = alarm.as_ref().is_some_and(|a| a.fired(desk::now()));
        drop(alarm);
        match slept {
            Ok(asleep) => {
                let owner = called_back().is_some();
                if owner || !scheduled || !free_to_sleep() {
                    break Slept::Woke(asleep, owner);
                }
                // An RTC tick can be slightly ahead of the system clock.
                if !clock.due() {
                    thread::sleep(Duration::from_secs(1));
                }
                trace("wallpaper alarm; refreshing with the frontlight off");
            }
            Err(kobo_hal::sleep::SleepError::Interrupted)
                if interrupted.is_none() && clock.due() => {}
            Err(kobo_hal::sleep::SleepError::Interrupted) => {
                break Slept::Wanted(interrupted.unwrap_or(HELD))
            }
            Err(error) => break Slept::Failed(error.to_string()),
        }
    }
}

/// How long the radios switched off for a sleep may take to come back before
/// the session is ended over it, beating the watchdog meanwhile. Only asked
/// on the way out: the radio has to be whole before it is handed back.
fn radios_settled(watchdog: &Watchdog, within: Duration) -> bool {
    wait_for_radios(watchdog, within, || None).is_ok()
}

fn wait_for_radios(
    watchdog: &Watchdog,
    within: Duration,
    mut called_back: impl FnMut() -> Option<&'static str>,
) -> Result<(), Slept> {
    let started = Instant::now();
    loop {
        if let Some(why) = called_back() {
            return Err(Slept::Wanted(why));
        }
        if RADIOS_RETURNING.load(AtomicOrdering::Acquire) == 0 {
            return Ok(());
        }
        if started.elapsed() >= within {
            return Err(Slept::Failed(
                "the Wi-Fi radio did not return for a desk refresh".into(),
            ));
        }
        watchdog.beat();
        thread::sleep(Duration::from_millis(100));
    }
}

/// How long Wi-Fi is given to take the reconnect and associate after a sleep.
/// It took about two seconds when measured; the rest is for a busy network.
const WIFI_RETURN: Duration = Duration::from_secs(20);

/// Asks the supplicant to reconnect once the radio is back, and keeps asking
/// until it has. Returns whether it took the request.
///
/// The supplicant refuses a reconnect while it still has the interface down
/// as disabled, and it only notices the interface is back a moment after the
/// interface reappears. A single request sent into that moment was refused,
/// the refusal went unread, and because the sleep had told it to disconnect
/// it then stayed disconnected: after a one-second sleep on a Clara BW, Wi-Fi
/// read "searching" for the next half hour. So the request is repeated until
/// it is taken. A sleep that is waiting ends the asking; the caller then
/// owes the reconnect to the next wake.
fn ask_to_reconnect(wifi: &kobo_hal::wifi::Wifi, deadline: Instant) -> bool {
    while matches!(
        wifi.set_enabled(true),
        kobo_protocol::DeviceResult::Failed(_)
    ) {
        if SLEEP_WAITING.load(AtomicOrdering::Acquire) {
            return false;
        }
        if Instant::now() >= deadline {
            say("Wi-Fi would not take the reconnect after sleep; it is asked again at the next wake");
            return false;
        }
        thread::sleep(Duration::from_millis(500));
    }
    true
}

/// Waits for the association a reconnect was asked for, and gives a
/// supplicant that took the request and still has not associated the same
/// recovery a session start does. A sleep that is waiting ends the wait:
/// the supplicant has the request, and the sleep is about to take the radio
/// from under it either way.
fn await_association(wifi: &kobo_hal::wifi::Wifi, deadline: Instant) {
    while !wifi.associated().unwrap_or(false) {
        if SLEEP_WAITING.load(AtomicOrdering::Acquire) {
            return;
        }
        if Instant::now() >= deadline {
            trace("Wi-Fi took the reconnect after sleep but did not associate; recovering");
            if let Err(error) = wifi.recover_association() {
                trace(&format!(
                    "the Wi-Fi recovery after sleep was not accepted: {error:?}"
                ));
            }
            return;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// A cover must stay closed before the runtime asks apps to save. Keep
/// this delay out of the input driver so a short pulse still reaches Magnet.
#[derive(Default)]
struct CoverSleep {
    closed_at: Option<Instant>,
}

impl CoverSleep {
    fn clear(&mut self) {
        self.closed_at = None;
    }

    fn ready(&self, now: Instant) -> Option<Instant> {
        self.closed_at
            .filter(|at| now.saturating_duration_since(*at) >= COVER_SETTLE)
    }

    /// Wake the event loop at the end of the settle interval. Once due, a
    /// refused request retries at the usual cadence without spinning.
    fn wait(&self, now: Instant) -> Duration {
        self.closed_at
            .and_then(|at| COVER_SETTLE.checked_sub(now.saturating_duration_since(at)))
            .filter(|left| !left.is_zero())
            .unwrap_or(STATUS_POLL)
    }

    fn read(
        &mut self,
        cover: Option<&mut kobo_hal::cover::CoverSensor>,
        apps: &mut [Hosted],
        front: u64,
    ) -> Result<bool, String> {
        let Some(sensor) = cover else {
            return Ok(false);
        };
        let changes = std::iter::from_fn(|| sensor.poll());
        self.observe(changes, Instant::now(), |message| {
            if let Some(index) = index_of(apps, front) {
                apps[index].send(message)?;
            }
            Ok(())
        })
    }

    /// Report any opening, even if a new close follows in the same batch.
    fn observe(
        &mut self,
        changes: impl Iterator<Item = kobo_hal::cover::Magnet>,
        now: Instant,
        mut deliver: impl FnMut(Message) -> Result<(), String>,
    ) -> Result<bool, String> {
        let mut opened = false;
        for magnet in changes {
            let magnet_present = magnet.is_present();
            self.closed_at = magnet_present.then_some(now);
            opened |= !magnet_present;
            deliver(Message::CoverChanged { magnet_present })?;
        }
        Ok(opened)
    }
}

/// The cover's sensor while the reader rests, and the last thing it said.
///
/// A sleeping kernel is woken by a cover being opened. A resting one is
/// awake, so the rest has to look for the cover itself, or a reader put
/// away in its cover on a charger would stay on the sleeping picture when
/// the cover was opened again. What the sensor said meanwhile is kept for
/// the application in front, which is told about the cover like any other
/// time once the reader is awake.
struct CoverWatch<'a> {
    sensor: Option<&'a mut kobo_hal::cover::CoverSensor>,
    last: Option<kobo_hal::cover::Magnet>,
}

impl CoverWatch<'_> {
    /// Whether the cover has just been opened.
    fn opened(&mut self) -> bool {
        let Some(magnet) = self.sensor.as_mut().and_then(|sensor| sensor.poll()) else {
            return false;
        };
        self.last = Some(magnet);
        magnet != kobo_hal::cover::Magnet::Present
    }
}

/// How a rest ended.
enum Rested {
    /// The power button was pressed, after this long.
    Woke(Duration),
    /// The reader can now sleep properly: the cable came out, or the hold
    /// keeping it reachable ended, or the wait after a failed sleep is over.
    Free,
    /// The runtime was asked to stop, and the request is waiting for the
    /// loop.
    Stopping,
}

/// How many events for the loop a rest holds before it gives up and wakes,
/// so an application that keeps talking cannot grow the queue without end.
/// A resting reader's applications have been told it is going to sleep and
/// are expected to be quiet.
const REST_HOLD_LIMIT: usize = 4096;

/// How often a rest looks at the cable and at what keeps the reader
/// reachable.
const REST_LOOK: Duration = Duration::from_secs(2);

/// Rests without the kernel: the sleeping picture, the light off, touch and
/// page buttons ignored, until the power button is pressed or the reader is
/// free to sleep properly.
///
/// For a reader on a cable, because suspending a `MediaTek` reader there is
/// reported to hang it, and the battery is being charged anyway. For one
/// the owner is keeping reachable, with always-on Wi-Fi or a developer hold,
/// because sleeping would take it off the network. For one with a terminal
/// open, whose programs a sleeping kernel would freeze. And for one whose
/// sleep has just failed, until it is tried again. Before this, a press of
/// the power button in any of these handed the reader back to the stock
/// software to sleep, which is a restart, and a restart also dropped the
/// hold it was meant to honour.
///
/// `free` says when the rest may end by itself: never, for a terminal; or
/// once this long has passed and nothing holds the kernel's sleep off.
///
/// The loop is paused, as it is while the kernel sleeps. What arrives for it
/// meanwhile other than input is held and given back in order when the rest
/// ends. The press that ends it is used up here, and so is its release, so
/// neither reaches the loop as a new request to sleep. The radios stay as
/// they are, so a reader set to keep Wi-Fi on keeps it.
#[allow(
    clippy::too_many_arguments,
    reason = "each is a separate piece of hardware"
)]
fn rest_here(
    display: &DisplaySession,
    whole_screen: Rect,
    picture_up: bool,
    light: &mut Dimmed<'_>,
    watchdog: &Watchdog,
    events: &mpsc::Receiver<Event>,
    sender: &Sender<Event>,
    cover: &mut CoverWatch<'_>,
    clock: &mut desk::Clock,
    wifi: Option<&kobo_hal::wifi::Wifi>,
    free: Option<Duration>,
) -> Rested {
    if !picture_up {
        clock.draw(display, whole_screen, wifi);
    }
    light.off();
    trace("resting instead of asking the kernel to sleep");
    let started = Instant::now();
    let mut kept = Vec::new();
    // A task's result being ready is only a nudge to look, and one nudge is
    // as good as a thousand. A terminal left printing sends one for every
    // chunk, and held one by one they filled the limit below and woke the
    // reader by themselves, light and all.
    let mut nudged = false;
    let mut looked = Instant::now();
    let ended = loop {
        watchdog.beat();
        match events.recv_timeout(Duration::from_millis(500)) {
            Ok(Event::Gpio(GpioEvent::Button {
                button: gpio::Button::Power,
                pressed: true,
            })) => {
                let rested = started.elapsed();
                let until = Instant::now() + Duration::from_secs(2);
                while let Some(left) = until.checked_duration_since(Instant::now()) {
                    match events.recv_timeout(left) {
                        Ok(Event::Gpio(GpioEvent::Button {
                            button: gpio::Button::Power,
                            pressed: false,
                        }))
                        | Err(_) => break,
                        Ok(
                            Event::Touch(..)
                            | Event::Key(_)
                            | Event::Gpio(_)
                            | Event::Developer(..)
                            | Event::PanelFree,
                        ) => {}
                        Ok(Event::TaskReady) => nudged = true,
                        Ok(other) => kept.push(other),
                    }
                }
                break Rested::Woke(rested);
            }
            // A question from a computer is dropped with the input it
            // travels beside. Its asker hears at once that the reader is
            // resting, where a question kept for later would be answered
            // to nobody and would count toward the limit below.
            // Nor is the panel being free of anything: the sleeping picture
            // is on it, and the session draws afresh when the rest ends.
            Ok(
                Event::Touch(..)
                | Event::Key(_)
                | Event::Gpio(_)
                | Event::Developer(..)
                | Event::PanelFree,
            )
            | Err(RecvTimeoutError::Timeout) => {}
            Ok(Event::TaskReady) => nudged = true,
            Ok(Event::Stopping(number)) => {
                kept.push(Event::Stopping(number));
                break Rested::Stopping;
            }
            Ok(other) => {
                kept.push(other);
                if kept.len() >= REST_HOLD_LIMIT {
                    say("an application kept talking while the reader rested; waking");
                    break Rested::Woke(started.elapsed());
                }
            }
            Err(RecvTimeoutError::Disconnected) => break Rested::Stopping,
        }
        if cover.opened() {
            break Rested::Woke(started.elapsed());
        }
        clock.poll(display, whole_screen);
        if looked.elapsed() >= REST_LOOK {
            clock.check_rest(display, whole_screen, wifi);
            looked = Instant::now();
            if free.is_some_and(|after| started.elapsed() >= after) && free_to_sleep() {
                break Rested::Free;
            }
            // A rest on the battery, kept up for a terminal or for the owner
            // keeping the reader reachable, would otherwise lie on its
            // picture until the battery gave out under it. Awake again, the
            // session sees the empty battery and powers the reader off.
            if kobo_hal::battery::read().is_some_and(|battery| {
                !battery.charging && battery.percent <= kobod::battery::EMPTY
            }) {
                say("the battery ran down while the reader rested; waking to power off");
                break Rested::Woke(started.elapsed());
            }
        }
    };
    for event in kept {
        let _ = sender.send(event);
    }
    if nudged {
        let _ = sender.send(Event::TaskReady);
    }
    ended
}

/// Puts the sleeping picture on the panel and waits for it to land.
///
/// E Ink holds its last image without power, so this is what the reader shows
/// for as long as it sleeps. It goes up before the radios go down rather than
/// after, so the display driver has had the whole of that, and the settle that
/// follows, to finish the update and power the panel off: the kernel on a
/// MediaTek-chip reader refuses to suspend while the panel is still powered.
///
/// A fresh planner, as for the restart notice, so the whole panel is drawn
/// rather than diffed against the session's last frame. A paint that fails
/// is only logged: the reader still sleeps, showing what it showed before.
fn show_sleeping(display: &DisplaySession, whole_screen: Rect) {
    paint_sleeping(display, whole_screen, true);
}

fn paint_sleeping(display: &DisplaySession, whole_screen: Rect, scheduled: bool) {
    let surface = sleeping_picture(
        whole_screen,
        display.colour().is_some(),
        kobo_hal::battery::read(),
        scheduled,
    );
    if let Err(why) =
        Painter::new(surface.width, surface.height).paint(display, whole_screen, &surface)
    {
        trace(&format!("the sleeping picture was not shown: {why}"));
        return;
    }
    if let Err(why) = display.finish_pending() {
        say(&format!("could not confirm the sleeping picture: {why}"));
    }
}

/// The sleeping picture for a panel of `whole_screen`, with the battery's
/// line under its word when `battery` is low and not charging.
///
/// A scene the owner chose comes first and is drawn for this moment. With
/// none, or with a clock that cannot be believed, it is their picture, and
/// failing that Cobalt's own.
///
/// The battery is read as the picture goes up, because it is the last word
/// the reader says before it sleeps, and a reader that runs out asleep says
/// it for good. Without the line, a reader that would not wake showed the
/// picture of one that was only asleep.
fn sleeping_picture(
    whole_screen: Rect,
    colour: bool,
    battery: Option<kobo_hal::battery::Battery>,
    scheduled: bool,
) -> Surface {
    let mut surface = Surface::new(
        usize::try_from(whole_screen.width).unwrap_or(0),
        usize::try_from(whole_screen.height).unwrap_or(0),
    );
    let note =
        battery.and_then(|battery| kobod::battery::sleep_note(battery.percent, battery.charging));
    let choice = scheduled.then(chosen_sleeping_scene).flatten();
    if let Some((scene, moment)) = choice.filter(|(scene, _)| scene.dynamic()) {
        let (scene, data) = desk::snapshot(scene, moment);
        scene.draw_with(&mut surface, colour, moment, note.as_deref(), &data);
        return surface;
    }
    let random = choice.is_some_and(|(s, _)| s == kobo_ui::SleepScene::StaticRandom);
    let shuffle = || {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .subsec_nanos();
        kobod::desk::random_picture(
            Path::new(COBALT_ROOT),
            u64::from(seed),
            (
                u32::try_from(surface.width).ok()?,
                u32::try_from(surface.height).ok()?,
            ),
            colour,
        )
    };
    let chosen = if random {
        shuffle()
    } else {
        chosen_sleeping_picture(&app_data_root("settings"))
    }
    .or_else(|| {
        default_sleeping_picture(
            &app_data_root("settings"),
            surface.width,
            surface.height,
            colour,
        )
    });
    if !chosen.as_ref().is_some_and(|picture| {
        let place = kobo_ui::LogoPlace::from_kept(
            fs::read(Path::new(COBALT_ROOT).join(SLEEPING_LOGO_FILE))
                .ok()
                .as_deref(),
        );
        kobo_ui::draw_chosen_noted(&mut surface, picture, colour, place, note.as_deref())
    }) {
        kobo_ui::draw_sleeping_noted(&mut surface, colour, note.as_deref());
    }
    surface
}

/// Switches off what `switched` found on, and proves it off.
fn radios_down(
    switched: &Switched,
    wifi: Option<&kobo_hal::wifi::Wifi>,
    bluetooth: Option<&kobo_hal::bluetooth::Bluetooth>,
    watchdog: &Watchdog,
) -> Result<(), String> {
    match kobo_hal::sleep::bluetooth_held() {
        Some(false) => {}
        None => return Err("Bluetooth's state could not be read".to_owned()),
        Some(true) => {
            let Some(bluetooth) = bluetooth else {
                return Err("Bluetooth is on and cannot be switched off here".to_owned());
            };
            if let kobo_protocol::DeviceResult::Failed(error) = bluetooth.set_enabled(false) {
                return Err(format!("Bluetooth would not switch off: {error:?}"));
            }
            let asked = Instant::now();
            while kobo_hal::sleep::bluetooth_held() != Some(false) {
                if asked.elapsed() >= BLUETOOTH_RELEASE {
                    return Err("Bluetooth kept its radio after switching off".to_owned());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    watchdog.beat();
    if let (true, Some(radio)) = (switched.wifi_powered, switched.radio.as_ref()) {
        if let (true, Some(wifi)) = (switched.wifi_enabled, wifi) {
            let _ = wifi.set_enabled(false);
        }
        radio
            .power_down()
            .map_err(|error| format!("Wi-Fi would not go off: {error}"))?;
    }
    Ok(())
}

/// Whether the owner has set anything that keeps the reader reachable, read
/// afresh. A file that cannot be read sets nothing.
fn kept_reachable() -> Result<(), kobod::power::InPlace> {
    kobod::power::kept_reachable(
        &fs::read_to_string(kobod::power::READER_SETTINGS).unwrap_or_default(),
        &fs::read_to_string(kobod::power::WAKE_LOCKS).unwrap_or_default(),
    )
}

/// Whether the reader may sleep properly now: on its battery alone, with
/// nothing the owner set keeping it reachable.
fn free_to_sleep() -> bool {
    on_battery() && kept_reachable().is_ok()
}

/// Whether the reader is still on its battery alone, read afresh.
fn on_battery() -> bool {
    let source = kobo_hal::power_source::read();
    kobod::power::may_sleep_in_place(
        true,
        false,
        false,
        kobo_hal::battery::detail()
            .and_then(|detail| detail.status)
            .as_deref(),
        source.external,
        source.usb,
    )
    .is_ok()
}

/// Whether the owner has touched, typed or pressed a button, or the process
/// has been asked to stop, since the loop last looked. Input is discarded;
/// everything else waiting for the loop is put back for it, in order, the
/// request to stop included: an application's frame or a stop must not be
/// lost to a sleep, and a stop must not wait under a sleeping kernel.
fn input_waiting(events: &mpsc::Receiver<Event>, sender: &Sender<Event>) -> bool {
    let mut kept = Vec::new();
    let mut input = false;
    while let Ok(event) = events.try_recv() {
        match event {
            Event::Touch(..) | Event::Key(_) | Event::Gpio(GpioEvent::Button { .. }) => {
                input = true;
            }
            Event::Stopping(number) => {
                input = true;
                kept.push(Event::Stopping(number));
            }
            other => kept.push(other),
        }
    }
    for event in kept {
        let _ = sender.send(event);
    }
    input
}

/// The process was asked to stop on the way down to sleep.
const STOPPING: &str = "Cobalt was asked to stop";

/// A cable, or a setting that keeps the reader reachable, turned up on the
/// way down to sleep.
const HELD: &str = "a cable or a setting held it awake";

/// What calls off a sleep that has begun, if anything has since this last
/// looked: the power button, the cover, or a request to stop.
///
/// Touches, page buttons and typed keys do not, as they do not while the
/// reader rests. The sleeping picture is up by then and may stay up for
/// seconds more while a newspaper is fetched and the radios go off, with a
/// thumb on the glass the whole time. The touch controller also speaks up by
/// itself when it is told the reader is going to sleep. Both used to wake the
/// reader again, which looked like a power button that did not work.
fn called_back(
    events: &mpsc::Receiver<Event>,
    sender: &Sender<Event>,
    cover: &mut CoverWatch<'_>,
) -> Option<&'static str> {
    let mut kept = Vec::new();
    let mut why = None;
    let mut ignored = 0_u32;
    while let Ok(event) = events.try_recv() {
        match event {
            Event::Gpio(GpioEvent::Button {
                button: gpio::Button::Power,
                pressed: true,
            }) => why = Some("the power button was pressed again"),
            Event::Touch(..) | Event::Key(_) | Event::Gpio(GpioEvent::Button { .. }) => {
                ignored += 1;
            }
            Event::Stopping(number) => {
                why = why.or(Some(STOPPING));
                kept.push(Event::Stopping(number));
            }
            other => kept.push(other),
        }
    }
    for event in kept {
        let _ = sender.send(event);
    }
    if ignored > 0 {
        trace(&format!(
            "ignored {ignored} touches or keys on the way to sleep"
        ));
    }
    why.or_else(|| cover.opened().then_some("the cover was opened"))
}

fn begin_power(
    power: &mut kobod::power::Power,
    apps: &[Hosted],
    now: u64,
    reason: kobod::power::SleepReason,
    conditions: kobod::power::Conditions,
) -> Result<kobod::power::Effect, kobod::power::Refusal> {
    if apps
        .iter()
        .any(|app| app.protocol < kobod::power::MIN_APP_PROTOCOL)
    {
        return Err(kobod::power::Refusal::UnsupportedApp);
    }
    power.begin(
        &apps.iter().map(|app| app.id).collect::<Vec<_>>(),
        now,
        reason,
        conditions,
    )
}

/// Where a listed audiobook's identifier leads, as a source the player
/// takes: one file, or a folder's files as one book.
fn audio_library_source(id: &str) -> Option<kobo_hal::audio::Source> {
    Some(match kobo_policy::audio_library::resolve(id)? {
        kobo_policy::audio_library::Location::File(path) => kobo_hal::audio::Source::File(path),
        kobo_policy::audio_library::Location::Parts { title, paths } => {
            kobo_hal::audio::Source::Parts { title, paths }
        }
    })
}

/// What stands in the way of the reader being handed back.
///
/// `pressed` is the owner pressing the power button. A cable, a charger and
/// an open shell are reasons not to put the kernel to sleep, and reasons to
/// leave a reader alone that nobody has touched for an hour. They are not
/// reasons to ignore the button: this host only ever hands the reader back,
/// which a cable does not get in the way of, and a press that did nothing on
/// a reader that was charging, or that had a shell left open behind another
/// application, gave no sign of why. The applications still save first. What
/// a finger on the glass does to it is [`kobod::power::Power::poll`]'s to say.
fn power_conditions(
    apps: &[Hosted],
    touch: &TouchSink,
    source: kobo_hal::power_source::Observation,
    asker: Asker,
) -> kobod::power::Conditions {
    let (charging, usb_attached, terminal_open) =
        held_off_by(source, apps.iter().any(|app| app.shells.is_open()), asker);
    kobod::power::Conditions {
        charging,
        usb_attached,
        keep_awake_until: 0, // KeepAwake is not a declared native backend.
        terminal_open,
        input_quiet: touch.1.is_quiet(),
        panel_idle: false, // Replaced only after the display completion fence.
        tasks_idle: apps.iter().all(|app| app.tasks.is_quiescent()),
    }
}

/// Who is putting the reader down, which decides what may hold it up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Asker {
    /// The power button. The owner has said the reader is done, so nothing
    /// holds it up.
    Owner,
    /// The idle timer, on a reader that sleeps where it is. On a cable that
    /// sleep is a rest: the sleeping picture and the light off, with the
    /// kernel left awake and the battery charging. Nothing about a charger
    /// argues against that, so only an open shell holds it up. Before, a
    /// cable held the timer off too, so a reader left on its charger kept its
    /// panel and light on until the session's ceiling handed it back, which
    /// on a Clara BW is a restart.
    IdleRests,
    /// The idle timer, on a reader that would be handed back to the stock
    /// software to sleep. A cable still holds that off: a handback on a Clara
    /// BW restarts the reader, which is no way to treat one left charging.
    IdleHandsBack,
}

impl Asker {
    /// Who the idle timer is, given whether this reader still sleeps where
    /// it is.
    fn idle(sleeps_in_place: bool) -> Self {
        if sleeps_in_place {
            Self::IdleRests
        } else {
            Self::IdleHandsBack
        }
    }
}

/// Whether a charger, a cable or an open shell holds a handback off, in that
/// order. None of them holds off a press of the power button, and a cable
/// does not hold off an idle reader that only rests on it.
fn held_off_by(
    source: kobo_hal::power_source::Observation,
    shell_open: bool,
    asker: Asker,
) -> (bool, bool, bool) {
    match asker {
        Asker::Owner => (false, false, false),
        Asker::IdleRests => (false, false, shell_open),
        Asker::IdleHandsBack => (
            source.external != Some(false),
            // This observation describes USB power, not mass-storage
            // ownership. Unknown USB cannot authorize kernel sleep; this host
            // only hands back.
            source.usb == Some(true),
            shell_open,
        ),
    }
}

/// What plugging the reader in does to a handback that is still waiting on
/// its applications. A reader that was going idle to be handed back has been
/// picked up again, so the attempt is dropped and the applications are told
/// why. A press of the power button is not undone by the cable it was pressed
/// beside, and a reader that will only rest on the cable goes on resting.
fn woken_by(
    source: kobo_hal::power_source::Observation,
    asker: Asker,
) -> Option<kobod::power::WakeReason> {
    if asker != Asker::IdleHandsBack {
        None
    } else if source.usb == Some(true) {
        Some(kobod::power::WakeReason::Usb)
    } else if source.external == Some(true) {
        Some(kobod::power::WakeReason::Charging)
    } else {
        None
    }
}

fn index_of(apps: &[Hosted], id: u64) -> Option<usize> {
    apps.iter().position(|app| app.id == id)
}

fn id_of_path(apps: &[Hosted], path: &Path) -> Option<u64> {
    apps.iter().find(|app| app.path == path).map(|app| app.id)
}

#[allow(
    clippy::unnecessary_wraps,
    reason = "every caller already propagates; see `Hosted::send`"
)]
fn reply(app: &mut Hosted, request_id: u32, message: Message) -> Result<(), String> {
    hand_to(
        &app.outbox,
        Frame {
            version: app.protocol,
            request_id,
            message,
        },
    );
    Ok(())
}

/// How long an empty battery gives the applications to save before the
/// session ends whether or not they have.
///
/// A save is a small write to the reader's own storage, and three seconds
/// leaves room for one on a single-core reader that is drawing at the same
/// time, so an application that is going to answer at all answers inside
/// it. It is
/// short because the battery is at three percent, where the reading falls
/// fastest, and every second spent here is paid for out of the charge the
/// power off still needs. An application that is stuck, or that is waiting
/// on the network before it says it is done, is not waited for past it.
const BATTERY_SAVE_GRACE: Duration = Duration::from_secs(3);

/// Ends the session because the battery is empty, and says so for the log.
///
/// Every application is first asked to save, the way a sleep asks, and
/// given [`BATTERY_SAVE_GRACE`] to do it. Closing an application does not
/// save anything by itself: it is stopped by a signal, and whatever it held
/// in memory goes with it. Draft lost the end of a sentence that way, since
/// it writes at the end of each word and when it is asked to save, and
/// before this it was never asked. Every hold on sleep is let go as well:
/// nothing an application asked for outlasts a battery that cannot pay for
/// it. The power off itself comes after, in the hand-back, once the radios
/// are let go, because the stock reader's network daemons are stopped there
/// and a power off should not cut them mid-write.
fn end_for_battery(
    apps: &mut Vec<Hosted>,
    holds: &mut kobod::awake::Holds,
    events: &mpsc::Receiver<Event>,
    generation: u64,
    visited: &[String],
    percent: u8,
) -> String {
    let mut visited = visited.to_vec();
    let deadline = Instant::now() + BATTERY_SAVE_GRACE;
    visited.extend(save_for_battery(apps, events, generation, deadline));
    for app in apps.drain(..) {
        holds.forget(&app.name);
        visited.push(format!("{} closed after {} screens", app.name, app.painted));
        stop_hosted(app);
    }
    finish(
        &[],
        &visited,
        &format!("the battery was at {percent}% and not charging"),
    )
}

/// Asks every application to save, and serves what they ask of their own
/// storage until each has said it is done or `deadline` has passed.
///
/// The question is the one a sleep asks, under a new `generation`, which an
/// application answers once its callbacks and its writes have settled; an
/// answer is therefore proof that what it wrote is on the disk. Nothing else
/// an application sends is acted on here, since the session is ending and
/// the panel is about to say so. Its tasks are paused first, as for a sleep,
/// so no new work starts that the power off would cut short.
///
/// An application built before that question existed cannot be asked it,
/// and is told instead that it has gone to the background, its own moment
/// to save. It has no way to say when it is done, so while one is running
/// the whole interval is given. Returns a note for the log for each
/// application that did not answer, or answered that it could not save.
fn save_for_battery(
    apps: &mut [Hosted],
    events: &mpsc::Receiver<Event>,
    generation: u64,
    deadline: Instant,
) -> Vec<String> {
    let mut waiting = Vec::new();
    let mut unaskable = false;
    for app in apps.iter_mut() {
        app.tasks.pause();
        if app.protocol >= kobod::power::MIN_APP_PROTOCOL {
            let _ = app.send(Message::PrepareSuspend { generation });
            waiting.push(app.id);
        } else {
            let _ = app.send(Message::Lifecycle(Lifecycle::Background));
            unaskable = true;
        }
    }
    let mut notes = Vec::new();
    while !waiting.is_empty() || unaskable {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let (id, frame) = match events.recv_timeout(left) {
            Ok(Event::App(id, frame)) => (id, frame),
            Ok(Event::AppGone(id)) => {
                waiting.retain(|waiting| *waiting != id);
                continue;
            }
            Ok(_) => continue,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        };
        let Some(index) = index_of(apps, id) else {
            continue;
        };
        match frame.message {
            Message::StoreRequest(request) => {
                let app = &mut apps[index];
                let result = app
                    .shelf
                    .handle(&request)
                    .unwrap_or_else(|| app.store.handle(&request));
                let _ = reply(app, frame.request_id, Message::StoreResult(result));
            }
            Message::SuspendReady {
                generation: answered,
                ready,
            } if answered == generation && waiting.contains(&id) => {
                waiting.retain(|waiting| *waiting != id);
                if !ready {
                    notes.push(format!("{} said it could not save", apps[index].name));
                }
            }
            _ => {}
        }
    }
    notes.extend(
        apps.iter()
            .filter(|app| waiting.contains(&app.id))
            .map(|app| format!("{} had not saved by the deadline", app.name)),
    );
    notes
}

/// One line describing how the session ended and what ran during it.
fn finish(apps: &[Hosted], visited: &[String], why: &str) -> String {
    let mut parts: Vec<String> = visited.to_vec();
    for app in apps {
        parts.push(format!("{} drew {} screens", app.name, app.painted));
    }
    if parts.is_empty() {
        why.to_owned()
    } else {
        format!("{why}; {}", parts.join(", "))
    }
}

/// Where Back leads from an application reached by `visit`, with the visit to
/// take up again there: back along the links that led here, or Home.
fn return_target(
    apps: &[Hosted],
    home: &Path,
    visit: &kobod::navigation::Visit,
) -> Option<(u64, kobod::navigation::Visit)> {
    visit
        .back(|id| index_of(apps, id).is_some())
        .or_else(|| id_of_path(apps, home).map(|id| (id, kobod::navigation::Visit::default())))
}

/// Gives the application now on the panel the rest of the way out. After
/// [`switch_to`], which ends the visit of whatever it takes off the panel.
fn resume_visit(apps: &mut [Hosted], front: u64, visit: kobod::navigation::Visit) {
    if let Some(slot) = index_of(apps, front) {
        apps[slot].visit = visit;
    }
}

/// Whether a hosted application speaks a protocol in which it can be handed a
/// web address. One that does not would end its session on reading it.
fn takes_links(apps: &[Hosted], id: u64) -> bool {
    index_of(apps, id).is_some_and(|slot| apps[slot].protocol >= kobo_protocol::BROWSER_BAR_VERSION)
}

/// Ends every connection that stays open. The network they went over is about
/// to go, and none of them would notice by itself.
fn close_sockets(apps: &[Hosted]) {
    for app in apps {
        app.tasks.close_sockets();
    }
}

/// The screen an application was opened from, as it is on the panel.
struct Underneath {
    screen: Screen,
    chrome: Chrome,
    orientation: kobo_ui::Orientation,
    landscape_turn: kobo_ui::LandscapeTurn,
}

/// What `app` has on the panel, for the application about to open over it.
fn underneath(
    app: &Hosted,
    home: &Path,
    status: &mut StatusSource,
    display: &DisplaySession,
) -> Option<Underneath> {
    let screen = visible(app)?;
    let chrome = chrome_for(
        &screen,
        app.path == home || kobod::navigation::root_page(&app.name, &screen),
        status,
        appearance_of(display),
    );
    Some(Underneath {
        screen: shown_screen(app, screen, &chrome),
        chrome,
        orientation: app.orientation,
        landscape_turn: app.landscape_turn,
    })
}

/// Moves the mark on the bar at the foot to the place just tapped, on the
/// screen left on the panel while the application behind it draws its first.
///
/// The key lights up under the finger and goes out with it. When the page
/// took seconds to come after that, nothing on the panel said the tap had
/// been taken, and it was tapped again.
fn say_where_to(
    apps: &mut [Hosted],
    front: u64,
    action: Option<&str>,
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &mut Surface,
    panel: &mut Painter,
) -> Result<(), String> {
    let Some(action) = action.map(ActionId::from_name) else {
        return Ok(());
    };
    let Some(app) = index_of(apps, front).map(|index| &mut apps[index]) else {
        return Ok(());
    };
    let Some(under) = app.under.as_mut().filter(|_| app.screen.is_none()) else {
        return Ok(());
    };
    let Some(bar) = under.screen.nav_bar.as_mut() else {
        return Ok(());
    };
    let there = bar.destinations.iter().position(|to| to.action == action);
    if there.is_none() || there == bar.selected {
        return Ok(());
    }
    bar.selected = there;
    let metrics = metrics_for(&under.screen);
    let foot = under
        .screen
        .layout_shown(&metrics.oriented(under.orientation), &under.chrome)
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::NavBar))
        .map(|node| node.rect);
    let Some(foot) = foot else {
        return Ok(());
    };
    let foot = physical_feedback_rect(foot, under.orientation, under.landscape_turn, &metrics);
    // The bar is opaque. In portrait repaint it in place, without copying
    // the previous page or rasterizing the app below it. Landscape rendering
    // rotates a whole logical surface, so isolate that scratch image.
    let pictures = kobo_ui::PictureCache::default();
    if under.orientation == kobo_ui::Orientation::Portrait {
        kobo_ui::render_all(
            &under.screen,
            &metrics,
            &under.chrome,
            &pictures,
            surface,
            Some(foot),
        );
    } else {
        let mut marked = surface.clone();
        kobo_ui::render_oriented_with_turn(
            &under.screen,
            &metrics,
            &under.chrome,
            &pictures,
            &mut marked,
            None,
            under.orientation,
            under.landscape_turn,
        );
        surface.take_part(&marked, foot);
    }
    panel.paint_feedback(display, whole_screen, surface, foot)
}

/// Whether `event` is a tap on the way back of the screen left on the panel
/// by whatever opened an application that has drawn nothing yet.
fn leaves_underneath(under: Option<&Underneath>, event: TouchEvent) -> bool {
    under.is_some_and(|under| {
        action_for_oriented(
            event,
            Some(&under.screen),
            &under.chrome,
            false,
            under.orientation,
            under.landscape_turn,
        )
        .is_some_and(kobod::opening::leaves)
    })
}

/// Brings `wanted` to the panel, telling both applications what happened.
#[allow(clippy::too_many_arguments)]
fn switch_to(
    apps: &mut [Hosted],
    front: u64,
    wanted: u64,
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &mut Surface,
    panel: &mut Painter,
    home: &Path,
    status: &mut StatusSource,
) -> Result<u64, String> {
    if front == wanted {
        return Ok(front);
    }
    let Some(index) = index_of(apps, wanted) else {
        return Ok(front);
    };
    // Whatever brought another application forward, the list of them has
    // done its work or been overtaken. If it was drawn, it is what the
    // surface holds, and the picture of the application under it was taken
    // when it was drawn over.
    let covered = status.switcher.take().is_some_and(|open| open.drawn());
    if let Some(previous) = index_of(apps, front) {
        if !covered {
            picture_of(&mut apps[previous], surface);
            if apps[index].screen.is_none() {
                // One opened over another that has drawn nothing either is
                // still over whatever that one was.
                apps[index].under = underneath(&apps[previous], home, status, display)
                    .or_else(|| apps[previous].under.take());
            }
        }
        // A lifecycle notification starts the callback asynchronously. It is
        // not an acknowledgement that the application's saves have finished.
        // A later launch from Home starts a separate visit.
        apps[previous].visit = kobod::navigation::Visit::default();
        if let Some(request) = apps
            .iter()
            .find(|app| app.name == "launcher")
            .and_then(|home| home.selection.request(&apps[previous].name))
        {
            apps[previous].send(request)?;
        }
        apps[previous].send(Message::Lifecycle(Lifecycle::Background))?;
        apps[previous].tasks.put_away(true);
        // A field still waiting for its application to draw is done waiting:
        // coming back shows whatever the application drew since. One that is
        // open stays open, half typed, for when the owner returns.
        if matches!(apps[previous].typing, Some(TextField::Answered(_))) {
            apps[previous].typing = None;
        }
    }
    apps[index].used = Instant::now();
    apps[index].tasks.put_away(false);
    apps[index].send(Message::Lifecycle(Lifecycle::Foreground))?;
    // Painted from what the runtime already holds rather than waiting for the
    // application to draw itself again. An application with nothing drawn yet
    // is the only case where the panel keeps the previous image for a moment,
    // and that is a genuinely new application rather than a returning one.
    repaint(
        apps,
        wanted,
        display,
        whole_screen,
        surface,
        panel,
        home,
        status,
    )?;
    Ok(wanted)
}

/// Draws whatever the application on the panel last drew, with fresh chrome.
///
/// The screen as the panel shows it: what the application drew, plus the way
/// back the shell adds.
///
/// One function because routing and rendering must never disagree. They did
/// once: the retained screen became the undecorated one, rendering was
/// updated to compose it and tap routing was not, which left the Back the
/// shell had drawn in a place no touch could reach. A tap is laid out against
/// the same screen it was drawn from or it is laid out against a fiction.
fn shown_screen(app: &Hosted, screen: Screen, chrome: &Chrome) -> Screen {
    kobo_ui::ensure_way_back_revealed(screen, chrome, &app.name, app.top_bar)
}

/// Shared by the application switch and the status poll, which want the same
/// thing for different reasons. Cheap when nothing moved: the frame planner
/// compares the rendered surface against what is on the panel and declines to
/// refresh an identical one, so a poll that finds a new battery reading
/// repaints the strip it changed and a poll that finds the same reading costs
/// one render and no panel update at all.
#[allow(clippy::too_many_arguments)]
fn repaint(
    apps: &mut [Hosted],
    id: u64,
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &mut Surface,
    panel: &mut Painter,
    home: &Path,
    status: &mut StatusSource,
) -> Result<(), String> {
    repaint_swept(
        apps,
        id,
        display,
        whole_screen,
        surface,
        panel,
        home,
        status,
        None,
    )
}

/// [`repaint`], with the words a held finger is drawing across washed the way
/// the application washes a highlight.
///
/// The application's own screen with its runs changed, rendered whole like
/// any other frame: the planner finds the few lines that differ and refreshes
/// only those, so the wash costs what a highlight on those lines would.
#[allow(clippy::too_many_arguments)]
fn repaint_swept(
    apps: &mut [Hosted],
    id: u64,
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &mut Surface,
    panel: &mut Painter,
    home: &Path,
    status: &mut StatusSource,
    sweep: Option<kobo_ui::TextSweep>,
) -> Result<(), String> {
    // While the list of open applications is drawn it is what is on the
    // panel, so everything that repaints for its own reason, the band's new
    // reading among them, repaints the list and not the application under it.
    if let Some(open) = status.switcher.take() {
        let drawn = if open.drawn() {
            Some(draw_switcher(
                &open,
                apps,
                display,
                whole_screen,
                surface,
                panel,
                status,
            ))
        } else {
            None
        };
        status.switcher = Some(open);
        if let Some(drawn) = drawn {
            return drawn;
        }
    }
    let Some(index) = index_of(apps, id) else {
        return Ok(());
    };
    let Some(screen) = visible(&apps[index]) else {
        return Ok(());
    };
    let chrome = chrome_for(
        &screen,
        apps[index].path == home || kobod::navigation::root_page(&apps[index].name, &screen),
        status,
        appearance_of(display),
    );
    let mut screen = shown_screen(&apps[index], screen, &chrome);
    if let Some(sweep) = sweep {
        screen = screen.swept(sweep);
    }
    kobo_ui::render_oriented_with_turn(
        &screen,
        &metrics_for(&screen),
        &chrome,
        &apps[index].pictures,
        surface,
        None,
        apps[index].orientation,
        apps[index].landscape_turn,
    );
    panel.paint(display, whole_screen, surface)?;
    apps[index].painted += 1;
    Ok(())
}

/// The list of open applications as it is drawn and as a finger on it is
/// resolved: the screen, the runtime's decoration for it, and the panel it is
/// laid out for. One function for the reason [`shown_screen`] is one.
///
/// Held the way the application it was opened over is held, so somebody
/// reading sideways is not asked to turn their head to change application.
/// It has the band and nothing else of the runtime's: no way back, because
/// it is not a place, and no notice card, which waits until it is gone.
fn switcher_page(
    open: &kobod::switcher::Switcher,
    apps: &[Hosted],
    display: &DisplaySession,
    status: &mut StatusSource,
) -> (Screen, Chrome, kobo_ui::Orientation, kobo_ui::LandscapeTurn) {
    let (orientation, turn) = index_of(apps, open.front()).map_or(
        (
            kobo_ui::Orientation::Portrait,
            kobo_ui::LandscapeTurn::Clockwise,
        ),
        |index| (apps[index].orientation, apps[index].landscape_turn),
    );
    let screen = open.screen(&crate::device_metrics().oriented(orientation));
    let chrome = Chrome::for_screen(&screen, true, Some(status.get().clone()))
        .with_appearance(appearance_of(display))
        .with_scheme(scheme_now());
    (screen, chrome, orientation, turn)
}

/// Paints the list of open applications over whatever is on the panel.
fn draw_switcher(
    open: &kobod::switcher::Switcher,
    apps: &[Hosted],
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &mut Surface,
    panel: &mut Painter,
    status: &mut StatusSource,
) -> Result<(), String> {
    let (screen, chrome, orientation, turn) = switcher_page(open, apps, display, status);
    kobo_ui::render_oriented_with_turn(
        &screen,
        &metrics_for(&screen),
        &chrome,
        open,
        surface,
        None,
        orientation,
        turn,
    );
    panel.paint(display, whole_screen, surface)
}

/// Carries out what the switcher decided, and says which application is in
/// front afterwards.
///
/// Putting the list away is a repaint of the application it covered, from
/// the screen the runtime already holds. When nothing was drawn, because the
/// shortcut was let go inside its grace, there is nothing to put away and
/// going to the other application is the one refresh the press costs.
#[allow(clippy::too_many_arguments)]
fn settle_switcher(
    outcome: kobod::switcher::Outcome,
    apps: &mut [Hosted],
    front: u64,
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &mut Surface,
    panel: &mut Painter,
    home: &Path,
    status: &mut StatusSource,
) -> Result<u64, String> {
    use kobod::switcher::Outcome;
    match outcome {
        Outcome::Nothing => Ok(front),
        Outcome::Draw => {
            repaint(
                apps,
                front,
                display,
                whole_screen,
                surface,
                panel,
                home,
                status,
            )?;
            Ok(front)
        }
        Outcome::Switch(wanted) if wanted != front && index_of(apps, wanted).is_some() => {
            switch_to(
                apps,
                front,
                wanted,
                display,
                whole_screen,
                surface,
                panel,
                home,
                status,
            )
        }
        Outcome::Switch(_) | Outcome::PutAway => {
            if status.switcher.take().is_some_and(|open| open.drawn()) {
                repaint(
                    apps,
                    front,
                    display,
                    whole_screen,
                    surface,
                    panel,
                    home,
                    status,
                )?;
            }
            Ok(front)
        }
    }
}

/// Takes a finger's mark off the surface before a key changes what is on the
/// panel, so a control held down when the shortcut was pressed is not in the
/// picture taken of its application, and the finger lifting later does not
/// invert a patch of whatever was drawn since.
fn lift_press(pressed: &mut Option<Press>, surface: &mut Surface) {
    if let Some(press) = pressed.take() {
        press.undo(surface);
    }
}

/// The applications that are running, as the switcher lists them.
fn running(apps: &[Hosted], home: &Path) -> Vec<kobod::switcher::Running<Instant>> {
    apps.iter()
        // One made ready and never looked at is not something the owner has
        // open, and there is no picture of it to show.
        .filter(|app| app.painted > 0)
        .map(|app| kobod::switcher::Running {
            id: app.id,
            title: kobod::switcher::title(&app.name, app.label.as_deref(), app.screen.as_ref()),
            used: app.used,
            home: app.path == home,
            preview: app.preview.clone(),
        })
        .collect()
}

/// Takes the small picture of the application in front from the surface,
/// which holds what that application has on the panel.
///
/// The one pass over the surface a change of application costs. Nothing is
/// taken from an application that has drawn nothing, whose place on the
/// surface still holds whatever was there before it.
fn picture_of(app: &mut Hosted, surface: &Surface) -> Option<Arc<kobod::switcher::Preview>> {
    if app.painted == 0 {
        return None;
    }
    let preview = Arc::new(kobod::switcher::Preview::of(
        surface,
        app.orientation,
        app.landscape_turn,
    ));
    app.preview = Some(Arc::clone(&preview));
    app.redrawn = false;
    Some(preview)
}

/// Takes the picture again of an application that has drawn since its last
/// one without being on the panel, by drawing what it now shows onto the
/// surface. Only ever called on the way to drawing the list of open
/// applications over that surface, so nothing of this reaches the panel.
///
/// The one render the list costs beyond its own, and only for an
/// application whose picture would otherwise be of a screen it has left:
/// the launcher's card showing "Starting" for the application its owner is
/// now trying to leave would be worse than no picture. A press let go inside
/// its grace never comes here.
fn picture_redrawn(
    app: &mut Hosted,
    home: &Path,
    display: &DisplaySession,
    surface: &mut Surface,
    status: &mut StatusSource,
) -> Option<Arc<kobod::switcher::Preview>> {
    let screen = visible(app)?;
    let chrome = chrome_for(
        &screen,
        app.path == home || kobod::navigation::root_page(&app.name, &screen),
        status,
        appearance_of(display),
    );
    let screen = shown_screen(app, screen, &chrome);
    kobo_ui::render_oriented_with_turn(
        &screen,
        &metrics_for(&screen),
        &chrome,
        &app.pictures,
        surface,
        None,
        app.orientation,
        app.landscape_turn,
    );
    let preview = Arc::new(kobod::switcher::Preview::of(
        surface,
        app.orientation,
        app.landscape_turn,
    ));
    app.preview = Some(Arc::clone(&preview));
    app.redrawn = false;
    Some(preview)
}

/// Turns the page of the application on the panel, for a page button or for
/// a key standing in for one.
///
/// A screen that declares its page turns gets the declared action, exactly as
/// if the side zone had been tapped, so a book, a shelf and a catalogue all
/// page without knowing buttons exist. The layout is consulted rather than
/// the screen because an overlay takes the page turns away, and a press while
/// a dialog is up must not turn the page underneath it: the reader is
/// answering the dialog. Only a screen that genuinely declares nothing
/// receives the raw intent, as `Message::PageTurn`.
fn turn_page(
    app: &mut Hosted,
    home: &Path,
    status: &mut StatusSource,
    display: &DisplaySession,
    forward: bool,
) -> Result<(), String> {
    let at_home = app.path == home;
    let message = match app.screen.as_ref() {
        Some(current) => {
            // The chrome the frame was drawn with, for the same reason
            // `action_for` uses it: laying out with a different one resolves
            // the press against a screen the reader cannot see.
            let chrome = chrome_for(
                current,
                at_home || kobod::navigation::root_page(&app.name, current),
                status,
                appearance_of(display),
            );
            let shown = shown_screen(app, current.clone(), &chrome);
            page_key_message(&shown, &chrome, forward)
        }
        // Nothing painted yet, so there is nothing to resolve against and
        // the application hears the raw intent.
        None => Some(kobo_protocol::Message::PageTurn { forward }),
    };
    if let Some(message) = message {
        app.send(message)?;
    }
    Ok(())
}

/// Where Escape takes the application on the panel, which is where a tap on
/// the way back would: see [`kobod::switcher::escape`]. `None` on a screen
/// that has no way back to tap.
fn escape_route(
    app: &Hosted,
    home: &Path,
    status: &mut StatusSource,
    display: &DisplaySession,
) -> Option<kobod::navigation::BackRoute> {
    let current = app.screen.as_ref()?;
    let chrome = chrome_for(
        current,
        app.path == home || kobod::navigation::root_page(&app.name, current),
        status,
        appearance_of(display),
    );
    let shown = shown_screen(app, current.clone(), &chrome);
    let layout = shown.layout_shown(&metrics_for(&shown).oriented(app.orientation), &chrome);
    kobod::switcher::escape(&shown, &layout, &chrome)
}

/// Sends the launcher the notices as they now stand. `open` asks it to show
/// the list, because the owner tapped a card that stood for several.
fn tell_launcher(
    apps: &mut [Hosted],
    home: &Path,
    notices: &kobod::notices::Notices,
    open: bool,
) -> Result<(), String> {
    let Some(index) = apps.iter().position(|app| app.path == home) else {
        return Ok(());
    };
    if apps[index].protocol < kobo_protocol::NOTICES_VERSION {
        return Ok(());
    }
    let list = notices.list(Path::new(LIBRARY), open, notice_mark);
    apps[index].send(Message::Notices(list))
}

/// Puts a readable copy of the export `app` just offered in the `Cobalt`
/// folder on the reader's disk, in a folder named for the app, so the owner
/// finds it when they connect the reader to a computer by USB.
///
/// The offer still goes to a paired computer as before; this copy is in
/// addition to it, and failing to make it changes nothing else.
fn copy_export_to_disk(app: &Hosted, offer: &[u8], disk: &Path) {
    let Some(shelf) = app.shelf.root() else {
        return;
    };
    let title = match app.name.as_str() {
        "books" => "Books".to_owned(),
        name => crate::app_store::installed(Path::new(COBALT_ROOT))
            .ok()
            .and_then(|installed| installed.into_iter().find(|entry| entry.id == name))
            .map_or_else(|| name.to_owned(), |entry| entry.title),
    };
    let folder = disk
        .join(kobo_policy::exports::DISK_FOLDER)
        .join(kobo_policy::exports::disk_name(&title));
    match kobo_policy::exports::copy_to_disk(offer, shelf, &folder) {
        Ok(copy) => println!("export from {} copied to {}", app.name, copy.display()),
        Err(error) => println!("export from {} not copied to the disk: {error}", app.name),
    }
}

/// The mark a notice from `app` wears: a built-in application's own, else a
/// Store application's from its verified manifest, else the bell.
fn notice_mark(app: &str) -> kobo_ui::Glyph {
    match kobod::notices::builtin_mark(app) {
        kobo_ui::Glyph::Bell => crate::app_store::installed(Path::new(COBALT_ROOT))
            .ok()
            .and_then(|installed| installed.into_iter().find(|entry| entry.id == app))
            .map_or(kobo_ui::Glyph::Bell, |entry| entry.glyph),
        glyph => glyph,
    }
}

/// Books and Audiobooks receive library IDs. Flashcards only receives the
/// fixed name of its collection so it can refresh its private shelf.
fn notice_document(app: &str, protocol: u8, document: String) -> Option<Message> {
    if protocol < kobo_protocol::NOTICES_VERSION {
        return None;
    }
    match app {
        "books" => {}
        "flashcards" if document == "collection.cobfc" => {}
        "audiobook"
            if document.starts_with("0/Audiobooks/")
                && kobo_policy::audio_library::Kind::from_name(&document).is_some() => {}
        _ => return None,
    }
    Some(Message::OpenDocument { id: document })
}

fn open_document(apps: &mut [Hosted], id: u64, document: String) -> Result<(), String> {
    let Some(index) = index_of(apps, id) else {
        return Ok(());
    };
    let app = &mut apps[index];
    if let Some(message) = notice_document(&app.name, app.protocol, document) {
        app.send(message)?;
    }
    Ok(())
}

/// Keeps platform replacement and app installation behind distinct built-in
/// identities even while both travel over the same bounded device channel.
fn system_request_allowed(app: &str, request: &kobo_protocol::DeviceRequest) -> bool {
    match request {
        kobo_protocol::DeviceRequest::Update { .. }
        | kobo_protocol::DeviceRequest::ReadAutoUpdate
        | kobo_protocol::DeviceRequest::SetAutoUpdate { .. }
        | kobo_protocol::DeviceRequest::ReadUpdateChannel
        | kobo_protocol::DeviceRequest::SetUpdateChannel { .. }
        | kobo_protocol::DeviceRequest::ReadTimeZone
        | kobo_protocol::DeviceRequest::SetTimeZone { .. }
        | kobo_protocol::DeviceRequest::ReturnToReader => app == "settings",
        // The launcher reads the cache for its Store badge and offers
        // installs during welcome. It may not remove anything or link.
        kobo_protocol::DeviceRequest::ListInstalledApps
        | kobo_protocol::DeviceRequest::ReadAppCatalog
        | kobo_protocol::DeviceRequest::RefreshAppCatalog
        | kobo_protocol::DeviceRequest::InstallApp { .. } => matches!(app, "launcher" | "store"),
        kobo_protocol::DeviceRequest::MarkNoticesRead
        | kobo_protocol::DeviceRequest::ClearNotices
        | kobo_protocol::DeviceRequest::OpenNotice { .. } => app == "launcher",
        kobo_protocol::DeviceRequest::RemoveDocument { .. } => app == "books",
        kobo_protocol::DeviceRequest::UninstallApp { .. }
        | kobo_protocol::DeviceRequest::ReadAppInstall
        | kobo_protocol::DeviceRequest::StopAppInstall
        | kobo_protocol::DeviceRequest::ReadAppLink
        | kobo_protocol::DeviceRequest::BeginAppLink
        | kobo_protocol::DeviceRequest::PollAppLink
        | kobo_protocol::DeviceRequest::DisconnectAppLink => app == "store",
        _ => true,
    }
}

fn app_link_result(
    result: Result<kobo_protocol::DeviceResult, kobo_protocol::DeviceError>,
) -> kobo_protocol::DeviceResult {
    result.unwrap_or_else(kobo_protocol::DeviceResult::Failed)
}

/// What this build is running on, as the hardware itself reports it.
///
/// `None` when the probe finds no matching profile, which is what happens on
/// a development host; the policy's simulator answer stands there, and its
/// profile name says plainly that it is not a reader. Firmware and kernel
/// come from the same files the startup identification read, so a value that
/// is missing here was missing there too and is shown as absent rather than
/// invented.
///
/// Probed once and kept. None of it can change while the runtime is up, and
/// the launcher asks every time it is handed the panel, so probing each time
/// walked sysfs, queried the framebuffer and opened the touch node on the one
/// thread that answers touches, right after every return to the launcher. A
/// probe that fails is not kept, so a reader that could not be read at first
/// is asked again.
fn read_identity() -> Option<kobo_protocol::DeviceIdentity> {
    static KEPT: std::sync::OnceLock<kobo_protocol::DeviceIdentity> = std::sync::OnceLock::new();
    if let Some(identity) = KEPT.get() {
        return Some(identity.clone());
    }
    let identity = probe_identity()?;
    Some(KEPT.get_or_init(|| identity).clone())
}

fn probe_identity() -> Option<kobo_protocol::DeviceIdentity> {
    let snapshot = kobo_hal::probe_device().ok()?;
    let profile = kobo_profile::identify_profile(&snapshot)?;
    Some(kobo_protocol::DeviceIdentity {
        profile_id: profile.id.to_owned(),
        model: profile.model.to_owned(),
        device_code: profile.device_code,
        firmware: bounded(snapshot.identity.firmware_version.unwrap_or_default()),
        kernel: bounded(snapshot.identity.kernel_release.unwrap_or_default()),
        runtime_version: env!("CARGO_PKG_VERSION").to_owned(),
        panel_width: profile.width,
        panel_height: profile.height,
    })
}

/// Keeps a probed string inside the identity field bound so one overgrown
/// version file cannot make the whole answer unsendable. Cut once at the
/// bound, stepping back only as far as the nearest character boundary.
fn bounded(mut text: String) -> String {
    if text.len() > kobo_protocol::MAX_IDENTITY_FIELD_LEN {
        let mut end = kobo_protocol::MAX_IDENTITY_FIELD_LEN;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

fn remote_installed_id(outcome: &kobo_protocol::RemoteInstallOutcome) -> Option<&str> {
    match outcome {
        kobo_protocol::RemoteInstallOutcome::Installed { id }
        | kobo_protocol::RemoteInstallOutcome::Updated { id } => Some(id),
        kobo_protocol::RemoteInstallOutcome::None
        | kobo_protocol::RemoteInstallOutcome::AlreadyInstalled { .. }
        | kobo_protocol::RemoteInstallOutcome::Included { .. }
        | kobo_protocol::RemoteInstallOutcome::Unavailable { .. }
        | kobo_protocol::RemoteInstallOutcome::RequiresCobalt { .. } => None,
    }
}

fn app_store_result(
    result: Result<Vec<kobo_protocol::AppInfo>, kobo_protocol::DeviceError>,
) -> kobo_protocol::DeviceResult {
    match result {
        Ok(entries) => kobo_protocol::DeviceResult::Apps { entries },
        Err(error) => kobo_protocol::DeviceResult::Failed(error),
    }
}

fn app_store_done(result: Result<(), kobo_protocol::DeviceError>) -> kobo_protocol::DeviceResult {
    match result {
        Ok(()) => kobo_protocol::DeviceResult::Done,
        Err(error) => kobo_protocol::DeviceResult::Failed(error),
    }
}

fn stop_named_application(apps: &mut [Hosted], name: &str) {
    if let Some(app) = apps.iter_mut().find(|app| app.name == name) {
        app.tasks.shutdown();
        stop_application(&mut app.child, app.jail.as_deref());
        if let Some(root) = &app.jail {
            let _ignored = fs::remove_dir_all(root);
        }
    }
}

fn auto_update_result(chosen: crate::autoupdate::Preferences) -> kobo_protocol::DeviceResult {
    kobo_protocol::DeviceResult::AutoUpdate {
        cobalt: chosen.cobalt,
        apps: chosen.apps,
    }
}

fn update_channel_result(chosen: crate::autoupdate::Preferences) -> kobo_protocol::DeviceResult {
    kobo_protocol::DeviceResult::UpdateChannel(chosen.channel)
}

/// Whether the battery can afford background writes right now. A reader whose
/// gauge cannot be read is allowed, because refusing forever is worse than
/// trusting hardware that boots.
fn auto_update_battery_permits() -> bool {
    kobo_hal::battery::read()
        .is_none_or(|battery| battery.charging || battery.percent >= AUTO_UPDATE_MIN_BATTERY)
}

/// Applies the next part of what the background checker found, now that the
/// panel is quiet: one application, or the platform once no application is
/// left. What remains stays in `plan` for a later turn. Returns the
/// application that was replaced, if one was, for the loop to stop.
///
/// Runs on a thread of its own, see [`STORE_WRITES`], so it touches nothing
/// of the session's but the plan it was given.
///
/// The owner's choices are read again rather than trusted from the plan,
/// because the plan may be hours old and the settings screen may have moved a
/// switch since. The application on the panel when this began is never
/// replaced under the reader; it stays in the plan until it has been left. A
/// staged platform release takes effect the next time Cobalt starts, exactly
/// as one installed from the settings screen does.
///
/// What could not be installed is taken out of the plan and noted in
/// [`UPDATE_NOT_INSTALLED`], and the checker finds it again. It is not tried
/// again from here: the network that failed it is most likely still down, and
/// what is newest may have changed by the time it is back.
fn apply_next_update(plan: &mut crate::autoupdate::Plan, showing: Option<&str>) -> Option<String> {
    let root = Path::new(COBALT_ROOT);
    let chosen = crate::autoupdate::preferences(root);
    if chosen.channel != plan.channel {
        trace("the update channel changed, so the old background plan was discarded");
        plan.apps.clear();
        plan.platform = None;
        return None;
    }
    if chosen.apps {
        if let Some(id) = plan.next_app(showing) {
            let started = Instant::now();
            let installed = {
                let _alone = store_writes();
                crate::app_store::install(root, &id, chosen.channel)
            };
            return match installed {
                Ok(()) => {
                    say(&format!(
                        "{id} was updated in the background, in {}",
                        how_long(started.elapsed())
                    ));
                    Some(id)
                }
                Err(error) => {
                    say(&format!("{id} background update failed: {error}"));
                    UPDATE_NOT_INSTALLED.store(true, AtomicOrdering::SeqCst);
                    None
                }
            };
        }
    } else {
        plan.apps.clear();
    }
    let update = plan.platform.take();
    // The switch is about what the reader does unasked. A release found by
    // a check its owner asked for is one they asked to have.
    if !chosen.cobalt && !plan.asked {
        return None;
    }
    if let Some(update) = update {
        let started = Instant::now();
        let staged = {
            let _alone = store_writes();
            crate::update::apply(&update.url, &update.sha256)
        };
        match staged {
            Ok(()) => say(&format!(
                "Cobalt {} is staged and runs from the next start, after {}",
                update.version,
                how_long(started.elapsed())
            )),
            Err(error) => {
                say(&format!(
                    "Cobalt {} background update failed: {error}",
                    update.version
                ));
                UPDATE_NOT_INSTALLED.store(true, AtomicOrdering::SeqCst);
            }
        }
    }
    None
}

/// Finds an application by name, starting it only if it is not already running.
#[allow(clippy::too_many_arguments)]
fn open_application(
    apps: &mut Vec<Hosted>,
    next_id: &mut u64,
    catalogue: &Path,
    name: &str,
    whole_screen: Rect,
    sender: &Sender<Event>,
    front: u64,
) -> Result<u64, String> {
    let path = resolve(catalogue, name)?;
    if let Some(id) = id_of_path(apps, &path) {
        return Ok(id);
    }
    let others = apps
        .iter()
        .filter(|app| app.name != "launcher" && !kobod::navigation::is_place(&app.name))
        .count();
    let another = !kobod::navigation::is_place(name);
    if (another && others >= kobod::navigation::MAX_OTHERS) || apps.len() >= MAX_HOSTED {
        evict(apps, front, true);
    }
    // The places are kept for how quickly they answer, which is worth less
    // than the application being opened having room to run.
    if another && kobod::memory::free().is_some_and(|kb| kb < kobod::navigation::SHORT_OF_MEMORY) {
        evict(apps, front, false);
    }
    start_application(apps, next_id, &path, whole_screen, sender)
}

/// Stops whichever background application has been left alone longest.
///
/// Never the one on the panel, and never the last one: the alternative to
/// stopping something is refusing to open anything, which is worse.
///
/// The places along the foot are spared with `places`, and are candidates
/// like any other without it.
fn evict(apps: &mut Vec<Hosted>, front: u64, places: bool) {
    let seen: Vec<(u64, Instant, bool)> = apps
        .iter()
        .map(|app| (app.id, app.used, app.tasks.in_flight() > 0))
        .collect();
    let kept: Vec<u64> = apps
        .iter()
        .filter(|app| app.name == "launcher" || (places && kobod::navigation::is_place(&app.name)))
        .map(|app| app.id)
        .collect();
    let Some(index) = kobod::navigation::eviction(&seen, front, &kept) else {
        return;
    };
    let gone = apps.remove(index);
    println!("stopped {} to make room", gone.name);
    stop_hosted(gone);
}

/// Which hosted application has been left alone longest, if any may go.
///
/// Separated from the eviction itself so the rule can be tested without
/// starting four processes: the one on the panel is never a candidate, and
/// neither is an empty list.
///
/// An application with work in flight is not cold, however long ago it was
/// last on the panel. Somebody who starts a three minute audiobook and reads
/// the news while it writes has not abandoned it, and stopping it would throw
/// away minutes of work that was proceeding correctly, silently, and with
/// nothing on the panel to say so. Such an application is stopped only when
/// every other candidate is busy too, because refusing to open anything is
/// worse still.
#[cfg(test)]
fn coldest(seen: &[(u64, Instant, bool)], front: u64) -> Option<usize> {
    kobod::navigation::eviction(seen, front, &[])
}

/// The process an application runs as, before any sandbox is applied.
///
/// The environment is emptied so nothing of the runtime's own leaks into an
/// application, which leaves it three things: the socket to talk on, what this
/// runtime does beyond what every one does, and the reader's offset from UTC.
/// The offset is passed as a number rather than as `TZ` because an application
/// cannot read the firmware's zone files from inside its jail, and one number
/// cannot be resolved two different ways.
fn application_command(name: &str, program: &Path, socket: &Path, offset_minutes: i16) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("KOBO_SOCKET", socket)
        .env(
            kobo_policy::offers::VARIABLE,
            kobo_policy::offers::Offers::for_app(name).to_words(),
        )
        .env(
            kobo_policy::clock::READER_OFFSET_VARIABLE,
            offset_minutes.to_string(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // An application that dies of something the protocol never hears about
        // -- a panic, a signal, a failed allocation -- says so on its standard
        // error and nowhere else. Sent to nothing, as this was, the only trace
        // left of a crash was the application no longer being there, and the
        // one question worth asking of a crash could not be answered at all.
        .stderr(Stdio::piped());
    command
}

/// The address this reader uses on its network, if it has one.
///
/// Connecting a UDP socket sends nothing; it only asks the kernel which local
/// address it would route from. That answers without parsing interface
/// tables, and fails cleanly when Wi-Fi is off and there is no route at all.
fn wifi_address() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_unspecified() && !address.is_loopback()).then_some(address)
}

/// Starts one application and completes its opening exchange.
#[allow(
    clippy::too_many_lines,
    reason = "process setup, sandboxing and per-app services form one launch transaction"
)]
fn start_application(
    apps: &mut Vec<Hosted>,
    next_id: &mut u64,
    path: &Path,
    whole_screen: Rect,
    sender: &Sender<Event>,
) -> Result<u64, String> {
    let opening = Instant::now();
    let expected_name = installed_name(path)?;
    // Capabilities are part of admission, not post-launch setup. Reading them
    // before any process exists means a corrupt or concurrently removed
    // manifest cannot leave an unowned child and jail behind. A Store app is
    // admitted from one read of its binary: the bytes its signature vouches
    // for are the bytes the jail receives.
    let (declared, verified, label) = if path.starts_with(Path::new(COBALT_ROOT).join("apps")) {
        let admitted = crate::app_store::admit(Path::new(COBALT_ROOT), &expected_name)?;
        (
            admitted.declared,
            Some(admitted.binary),
            Some(admitted.label),
        )
    } else if let Some(declared) = crate::app_store::builtin_declared(&expected_name) {
        (declared, None, None)
    } else {
        (Declared::all(), None, None)
    };
    let label =
        label.or_else(|| crate::app_store::builtin_label(&expected_name).map(str::to_owned));
    let admitted_after = opening.elapsed();
    let identity_slot =
        identity_slot_for(apps.iter().filter_map(|app| app.identity_slot), *next_id);
    let launch = AppLaunch::prepare(path, verified.as_deref(), *next_id, identity_slot)?;
    // The jail has its own copy now. Several megabytes for a large
    // application, and held until it had said hello they were held at the
    // very moment it was reading itself into memory.
    let signed_app = verified.is_some();
    drop(verified);
    let AppLaunch {
        listener,
        socket_path,
        child_socket,
        program,
        jail,
        sandbox,
        identity_slot,
    } = launch;
    let mut command = application_command(
        &expected_name,
        &program,
        &child_socket,
        reader_offset_minutes(),
    );
    if let Some(city) =
        kobod::desk::browser_city(Path::new(COBALT_ROOT), &expected_name, signed_app)
    {
        command.env("KOBO_BROWSER_CITY", city);
    }
    // Settings shows the reader's Wi-Fi address, which an owner needs for
    // `--device` and for their router's client list. Applications cannot open
    // sockets, so the runtime looks it up for Settings and for nothing else:
    // a Store app with network access has no use for the reader's place on
    // the owner's home network.
    if expected_name == "settings" {
        if let Some(address) = wifi_address() {
            command.env("KOBO_READER_ADDRESS", address.to_string());
        }
    }
    let trace_syscalls = if let Some(sandbox) = sandbox {
        sandbox.configure(&mut command)
    } else {
        kobo_abi::process_group::configure(&mut command);
        false
    };
    let spawned = if trace_syscalls {
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        {
            kobo_abi::sandbox::SyscallTrace::spawn(command)
                .map(|(child, trace)| ApplicationChild::traced(child, trace))
        }
        #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
        {
            unreachable!("syscall tracing is selected only on 32-bit ARM Linux")
        }
    } else {
        command.spawn().map(ApplicationChild::ordinary)
    };
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let _ignored = fs::remove_file(&socket_path);
            if let Some(root) = &jail {
                let _ignored = fs::remove_dir_all(root);
            }
            return Err(format!("start {}: {error}", path.display()));
        }
    };
    if let Some(stderr) = child.process.stderr.take() {
        report_what_an_application_says(expected_name.clone(), stderr);
    }
    let greeting = greet(&listener, &mut child, whole_screen, &expected_name);
    timeline(&format!(
        "open: {expected_name} admitted after {} ms, said hello after {} ms",
        admitted_after.as_millis(),
        opening.elapsed().as_millis()
    ));
    drop(listener);
    let _ignored = fs::remove_file(&socket_path);
    let (stream, name, version) = match greeting {
        Ok(greeting) => greeting,
        Err(error) => {
            stop_application(&mut child, jail.as_deref());
            let error = with_trace_failure(error, &child);
            if let Some(root) = &jail {
                let _ignored = fs::remove_dir_all(root);
            }
            return Err(error);
        }
    };
    let id = *next_id;
    *next_id += 1;
    let started = pump_application(&stream, sender, id, version).and_then(|()| {
        Outbox::new(stream, name.clone(), say)
            .map_err(|error| format!("start writing to {name}: {error}"))
    });
    let outbox = match started {
        Ok(outbox) => outbox,
        Err(error) => {
            stop_application(&mut child, jail.as_deref());
            let error = with_trace_failure(error, &child);
            if let Some(root) = &jail {
                let _ignored = fs::remove_dir_all(root);
            }
            return Err(error);
        }
    };
    let waker = sender.clone();
    let credential_app = name.clone();
    let app_data_root = app_data_root(&name);
    let tasks = TaskRunner::simulated(&app_data_root)
        .with_pdf_roots(
            kobo_policy::library::ROOTS
                .iter()
                .map(PathBuf::from)
                .collect(),
        )
        .with_fetch(Arc::new(kobo_net::fetch_from_controlled))
        .with_post(Arc::new(kobo_net::post_controlled))
        .with_updates(Arc::new(kobo_net::write_controlled))
        .with_exchanges(Arc::new(kobo_net::exchange_framed))
        .with_sockets(Arc::new(kobo_net::sockets::greet))
        .for_app(&name)
        .with_line_streams(Arc::new(kobo_net::LineStreams::default()))
        .with_app_secrets(SECRETS, &name)
        .with_credential_policy(Arc::new(
            move |credential, url, usage, body, content_type, server| {
                kobo_policy::credentials::allowed_request_with_server(
                    &credential_app,
                    credential,
                    url,
                    usage,
                    body,
                    content_type,
                    server,
                )
            },
        ))
        .with_wake(Arc::new(move || {
            let _ = waker.send(Event::TaskReady);
        }))
        .with_capabilities(declared.iter());
    let shelf_root = if name == "audiobook" {
        // `.mp3z` is the firmware's sideloaded-audiobook container. Keeping
        // this one privileged shelf in a visible directory means Nickel finds
        // the finished archive after the panel session ends. Every other app
        // remains confined to its private Cobalt data directory.
        PathBuf::from("/mnt/onboard/Audiobooks")
    } else {
        app_data_root
    };
    // The launcher waits for its own first page, and what is under it until
    // then is the logo, with no way back on it.
    let first_screen = if name == "launcher" {
        kobod::opening::Opening::at_once()
    } else {
        kobod::opening::Opening::default()
    };
    apps.push(Hosted {
        visit: kobod::navigation::Visit::default(),
        selection: kobod::displays::Selection::default(),
        tap: kobod::navigation::Tap::default(),
        install: std::sync::Weak::new(),
        top_bar: kobo_ui::TopBarState::Hidden,
        id,
        protocol: version,
        // Named explicitly, and only here. A shell on this device is root on a
        // writable root filesystem, so it is the one capability that is never
        // granted by the same blanket line as the rest; when manifests arrive
        // this becomes a declaration, not a wider default.
        held_answers: HeldAnswers::default(),
        shells: kobo_shell::Shells::new(if name == "terminal" {
            &[kobo_policy::Capability::Shell]
        } else {
            &[]
        })
        .waking({
            let waker = sender.clone();
            Arc::new(move || {
                let _ = waker.send(Event::TaskReady);
            })
        }),
        // Keyed state lives beside the applications, on the book partition,
        // because that is the one place a Kobo is guaranteed to have room and
        // the one place a reinstall does not wipe. An application that never
        // saves creates nothing here.
        // The one exception is set apart by the name and the program it was
        // started as, and by nothing the application says.
        store: crate::private_place::store(Path::new(COBALT_ROOT), &name, path),
        shelf: if name == "settings" {
            // Settings offers Frame's photos and the pictures Cobalt ships
            // as the sleeping picture, so it reads both, and only reads them.
            kobo_policy::shelf::Shelf::new(shelf_root)
                .with_window(SETTINGS_FRAME_WINDOW, Path::new(DATA_ROOT).join("frame"))
                .with_window(
                    SETTINGS_SHIPPED_WINDOW,
                    Path::new(COBALT_ROOT).join(SHIPPED_WALLPAPERS),
                )
        } else if name == "books" {
            // Books shows what was printed to the reader, which the runtime
            // keeps and Books only reads.
            kobo_policy::shelf::Shelf::new(shelf_root)
                .with_window(kobo_protocol::printed::WINDOW, printed_folder())
        } else if name == "audiobook" {
            // The owner copies books here as well, and those are not what
            // Audiobooks has kept.
            kobo_policy::shelf::Shelf::new(shelf_root).in_the_owners_folder()
        } else {
            kobo_policy::shelf::Shelf::new(shelf_root)
        },
        name,
        path: path.to_path_buf(),
        jail,
        identity_slot,
        child,
        outbox,
        tasks,
        declared,
        screen: None,
        opening: first_screen,
        under: None,
        pictures: PictureCache::default(),
        fonts: kobod::fonts::FontOwner::default(),
        orientation: kobo_ui::Orientation::Portrait,
        landscape_turn: kobo_ui::LandscapeTurn::Clockwise,
        painted: 0,
        started: opening,
        used: Instant::now(),
        typing: None,
        asking_awake: None,
        asking_sender: None,
        listening: false,
        watching_hold: false,
        label,
        preview: None,
        redrawn: false,
    });
    Ok(id)
}

/// Repeats an application's standard error into the trace, line by line.
///
/// On its own thread because the application writes when it has something to
/// say, which is rarely and then all at once, and the session cannot wait on
/// it either way.
fn report_what_an_application_says(name: String, stderr: std::process::ChildStderr) {
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            trace(&format!("{name} said: {line}"));
            println!("{name} said: {line}");
        }
    });
}

/// Ends one hosted application and everything it started.
fn stop_hosted(mut app: Hosted) {
    // Said out loud, because an application that stopped on its own stopped
    // for a reason, and the number is the whole of what the system knows: a
    // signal says it was killed and which way, a status says it gave up.
    if let Ok(Some(status)) = app.child.try_wait() {
        say(&format!("{} ended with {status}", app.name));
    }
    app.fonts.clear();
    app.tasks.shutdown();
    stop_application(&mut app.child, app.jail.as_deref());
    if let Some(failure) = app.child.trace_failure() {
        trace(&format!(
            "{} syscall supervisor failed: {failure}",
            app.name
        ));
        println!("{} syscall supervisor failed: {failure}", app.name);
    }
    if let Some(root) = app.jail {
        let _ignored = fs::remove_dir_all(root);
    }
}

/// Refuses a session that cannot possibly succeed, while it is still free.
///
/// The reader is still running when this returns an error, so the cost of a
/// mistake here is a message rather than a handoff.
fn preflight(application: &Path) -> Result<(), String> {
    let metadata = fs::metadata(application).map_err(|error| {
        format!(
            "there is nothing to run at {}: {error}. Nothing was changed on the device; note that /tmp is cleared by a reboot, so a staged application has to be uploaded again",
            application.display()
        )
    })?;
    if !metadata.is_file() {
        return Err(format!(
            "{} is not a file, so it cannot be run. Nothing was changed on the device",
            application.display()
        ));
    }
    // Windows marks executability by extension, not mode bits; the check has
    // no meaning there and the CLI's own packaging never reaches it.
    #[cfg(unix)]
    if metadata.permissions().mode() & 0o111 == 0 {
        return Err(format!(
            "{} is not executable. Nothing was changed on the device",
            application.display()
        ));
    }
    Ok(())
}

/// Stops every leftover radio daemon a profile names, so the reader that is
/// about to start comes up as the only owner of the hardware.
///
/// Called from both paths that restart the reader, because a session that
/// ended badly leaves the same leftovers as one that ended well, and a reader
/// recovered by the watchdog deserves its radio back just as much.
pub(crate) fn reap_leftover_radio_daemons(executables: &[&str]) {
    for executable in executables {
        let leftovers = Reader::find_all_running(executable);
        if leftovers.is_empty() {
            trace(&format!("no leftover {executable} to stop"));
            continue;
        }
        trace(&format!(
            "stopping {} leftover {executable} before the reader returns",
            leftovers.len()
        ));
        for leftover in leftovers {
            if let Err(error) = leftover.stop(STOP_GRACE) {
                trace(&format!("a leftover {executable} would not stop: {error}"));
            }
        }
    }
}

/// Turns an application's name into the binary to run.
///
/// Names are validated rather than trusted. An application that could name a
/// path could start anything on the device, so the catalogue is a directory the
/// runtime chooses and the name may only select an entry within it.
fn resolve(catalogue: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_application_name(name) {
        return Err(format!("{name:?} is not a valid application name"));
    }
    // Only the path is chosen here. Every path this returns goes to
    // `start_application`, which admits a Store binary from one verified read,
    // so checking its bytes here too would read and hash it twice.
    if crate::app_store::manages_builtin(name) {
        return crate::app_store::resolve_listed(Path::new(COBALT_ROOT), name);
    }
    prefer_installed(catalogue, name, || {
        crate::app_store::resolve_listed(Path::new(COBALT_ROOT), name)
    })
}

/// Chooses between the copy the store installed and the binary sitting beside
/// the runtime, for an application the runtime does not carry itself.
///
/// The store is asked first and the binary beside the runtime answers only
/// when the store has none. Both can name the same application: the store
/// writes its copy by installing or updating one, while the binary beside the
/// runtime is whatever the last platform package left there. Asking in the
/// other order pins the application to that leftover for good, because no
/// update can replace it -- the store installs a newer copy, reports success,
/// and the reader goes on starting the old binary with nothing to say it is
/// happening. An application carried by an older package and dropped from a
/// later one is where this bites, because the file outlives the release that
/// put it there.
///
/// The lookup is a parameter so this decision can be tested: the real one
/// verifies a signature against the compiled-in release key, which a test
/// cannot produce.
fn prefer_installed<F>(catalogue: &Path, name: &str, installed: F) -> Result<PathBuf, String>
where
    F: FnOnce() -> Result<PathBuf, String>,
{
    installed().or_else(|_| {
        let path = catalogue.join(format!("kobo-{name}"));
        if path.is_file() {
            Ok(path)
        } else {
            Err(format!("no application named {name} is installed"))
        }
    })
}

// Launch is application-controlled, even when no tap preceded it.
// A link must not let an offline Store app perform a GET through Browse, or
// through whichever application opens the link instead.
fn may_open_web_link(front: bool, declared: &Declared) -> bool {
    front && declared.holds(Capability::Network)
}

fn valid_application_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
}

/// The identity attached to an installed binary by its catalogue entry.
fn installed_name(path: &Path) -> Result<String, String> {
    let file = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| format!("{} has no UTF-8 file name", path.display()))?;
    let name = file
        .strip_prefix("kobo-")
        .filter(|name| valid_application_name(name))
        .ok_or_else(|| format!("{} is not an installed application name", path.display()))?;
    Ok(name.to_owned())
}

/// Briefly holds a release so an application's next screen can carry it.
///
/// These are far shorter than a panel transition and therefore add no visible
/// hold. A keyboard gets a little more room because one key commonly changes
/// both the key face and a text field at the opposite end of the screen.
const CONTROL_RELEASE_GRACE: Duration = Duration::from_millis(12);
const KEYBOARD_RELEASE_GRACE: Duration = Duration::from_millis(30);
/// How long a tapped part of a drawn page stays marked when nothing is drawn
/// in answer. A new frame clears it sooner.
const TAP_MARK: Duration = Duration::from_millis(350);
const HOME_TAP_MARK: Duration = Duration::from_millis(100);
/// The largest part of the panel a tap marks, as one in so many. An icon
/// changing is an answer; half a page of cover changing is a flash.
const TAP_MARK_SHARE: i32 = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FeedbackKind {
    Control,
    KeyboardKey,
}

fn clamp_scroll_release(event: TouchEvent, rect: kobo_ui::Rect) -> TouchEvent {
    let bound = |p: u32, start: i32, len: i32| {
        let min = u32::try_from(start).unwrap_or_default();
        min.max(p)
            .min(min.saturating_add(u32::try_from(len.saturating_sub(1)).unwrap_or_default()))
    };
    match event {
        TouchEvent::Up { x, y } => TouchEvent::Up {
            x: bound(x, rect.x, rect.width),
            y: bound(y, rect.y, rect.height),
        },
        _ => event,
    }
}

fn physical_feedback_rect(
    rect: kobo_ui::Rect,
    orientation: kobo_ui::Orientation,
    turn: kobo_ui::LandscapeTurn,
    physical: &kobo_ui::DisplayMetrics,
) -> kobo_ui::Rect {
    if orientation == kobo_ui::Orientation::Portrait {
        return rect;
    }
    match turn {
        kobo_ui::LandscapeTurn::Clockwise => kobo_ui::Rect {
            x: physical
                .width
                .saturating_sub(rect.y.saturating_add(rect.height)),
            y: rect.x,
            width: rect.height,
            height: rect.width,
        },
        kobo_ui::LandscapeTurn::CounterClockwise => kobo_ui::Rect {
            x: rect.y,
            y: physical
                .height
                .saturating_sub(rect.x.saturating_add(rect.width)),
            width: rect.height,
            height: rect.width,
        },
    }
}

/// The finger can move anywhere inside the original target even when the
/// feedback is just a line. Undo with the exact geometry used on contact.
struct Press {
    target: kobo_ui::Rect,
    mark: kobo_ui::Rect,
    metrics: kobo_ui::DisplayMetrics,
    kind: FeedbackKind,
}

fn hold_feedback(
    pressed: Option<&Press>,
    target: kobo_ui::Rect,
    metrics: kobo_ui::DisplayMetrics,
) -> (kobo_ui::Rect, kobo_ui::DisplayMetrics) {
    pressed.map_or((target, metrics), |press| (press.mark, press.metrics))
}

impl Press {
    fn undo(self, surface: &mut Surface) -> kobo_ui::Rect {
        surface.invert_press(self.mark, &self.metrics);
        self.mark
    }
}

/// Use the same scale as the selected tab. Keep the icon and its name on paper.
fn selection_line(rect: kobo_ui::Rect, metrics: &kobo_ui::DisplayMetrics) -> kobo_ui::Rect {
    let width = rect
        .width
        .min(metrics.tenth_mm(kobo_ui::NAV_SELECTION_MIN_TENTH_MM));
    let height = rect.height.min(metrics.rule_thickness() * 4);
    let offset = (rect.height - height - metrics.rule_thickness()).max(0);
    kobo_ui::Rect {
        x: rect.x + (rect.width - width) / 2,
        y: rect.y + offset,
        width,
        height,
    }
}

fn tap_feedback(
    rect: kobo_ui::Rect,
    metrics: &kobo_ui::DisplayMetrics,
    launcher: bool,
) -> kobo_ui::Rect {
    // App tiles have room under the label. Short header links such as
    // Add display and Edit keep their padded press.
    if launcher && rect.height >= metrics.tenth_mm(100) {
        selection_line(rect, metrics)
    } else {
        rect
    }
}

/// Tabs get a line under the label, separate from the selected tab's top
/// rule. On tall rows mark only the centred action, including its underline.
fn drawn_control(
    layout: &Layout,
    rect: kobo_ui::Rect,
    metrics: &kobo_ui::DisplayMetrics,
) -> kobo_ui::Rect {
    for node in layout.nodes.iter().filter(|node| node.rect == rect) {
        match node.kind {
            LayoutKind::NavDestination(..) | LayoutKind::NavDestinationSelected(..) => {
                return selection_line(rect, metrics);
            }
            LayoutKind::RowButton(_) => {
                return kobo_ui::with_text_scale(metrics.text_scale, || {
                    let height = rect.height.min(kobo_ui::FontSize::Body.line_height());
                    kobo_ui::Rect {
                        y: rect.y + (rect.height - height) / 2,
                        height,
                        ..rect
                    }
                });
            }
            _ => {}
        }
    }
    rect
}

fn feedback_kind(layout: &Layout, rect: kobo_ui::Rect) -> FeedbackKind {
    if layout.nodes.iter().any(|node| {
        node.rect == rect
            && matches!(
                node.kind,
                LayoutKind::Cell(_, CellStyle::Key | CellStyle::KeyTile(_), _)
            )
    }) {
        FeedbackKind::KeyboardKey
    } else {
        FeedbackKind::Control
    }
}

fn release_grace(class: FeedbackKind) -> Duration {
    match class {
        FeedbackKind::Control => CONTROL_RELEASE_GRACE,
        FeedbackKind::KeyboardKey => KEYBOARD_RELEASE_GRACE,
    }
}

/// Ends the application, politely if it has already finished and firmly if not.
fn stop_application(child: &mut ApplicationChild, jail: Option<&Path>) {
    let group = child.id();
    let _ignored = kobo_abi::process_group::signal(group, kobo_abi::process_group::SIGTERM);
    if let Some(root) = jail {
        let _ignored = kobo_abi::sandbox::signal(root, kobo_abi::process_group::SIGTERM);
    }
    let deadline = Instant::now() + APP_STOP_GRACE;
    while let Ok(None) = child.try_wait() {
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    // The process-group signal handles normal and development-host launches.
    // The chroot sweep is a second identity on device: it catches a descendant
    // even on a kernel too old to install the filter that prevents spawning it.
    let _ignored = kobo_abi::process_group::signal(group, kobo_abi::process_group::SIGKILL);
    if let Some(root) = jail {
        // Repeated because a legacy-kernel process could fork while the first
        // procfs scan was in progress. Current kernels deny clone in seccomp.
        for _ in 0..3 {
            if kobo_abi::sandbox::signal(root, kobo_abi::process_group::SIGKILL).ok() == Some(0) {
                break;
            }
            thread::yield_now();
        }
    }
    if child.try_wait().ok().flatten().is_none() {
        let _ignored = child.wait();
    }
}

fn with_trace_failure(error: String, child: &ApplicationChild) -> String {
    match child.trace_failure() {
        Some(failure) => format!("{error}; syscall supervisor failed: {failure}"),
        None => error,
    }
}

/// Resolves a touch to the action it activates, if any.
///
/// Activation happens on release rather than on contact, so a finger that lands
/// on the wrong control can be slid away from it without acting. That is what
/// every touch interface the owner already uses has taught them to expect.
#[cfg(test)]
fn action_for(
    event: TouchEvent,
    screen: Option<&Screen>,
    chrome: &Chrome,
    held: bool,
) -> Option<ActionId> {
    action_for_oriented(
        event,
        screen,
        chrome,
        held,
        kobo_ui::Orientation::Portrait,
        kobo_ui::LandscapeTurn::Clockwise,
    )
}

fn action_for_oriented(
    event: TouchEvent,
    screen: Option<&Screen>,
    chrome: &Chrome,
    held: bool,
    orientation: kobo_ui::Orientation,
    landscape_turn: kobo_ui::LandscapeTurn,
) -> Option<ActionId> {
    let (hit, note) = resolve_touch(event, screen, chrome, held, orientation, landscape_turn)?;
    // Reported so a tap that lands on nothing stays distinguishable from a tap
    // that never arrived at all. Diagnosing the difference without this cost a
    // whole debugging session.
    trace(&note);
    println!("{note}");
    hit
}

/// The action a touch lands on, and the line the session log keeps about it.
///
/// Split from [`action_for_oriented`] so a test can read exactly what would
/// have been written for each tap.
fn resolve_touch(
    event: TouchEvent,
    screen: Option<&Screen>,
    chrome: &Chrome,
    held: bool,
    orientation: kobo_ui::Orientation,
    landscape_turn: kobo_ui::LandscapeTurn,
) -> Option<(Option<ActionId>, String)> {
    let (TouchEvent::Up { x, y } | TouchEvent::Pinch { x, y, .. }) = event else {
        return None;
    };
    let screen = screen?;
    // A touch outside the signed range cannot be on any control, so it is
    // dropped rather than wrapped into a bogus coordinate.
    let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
        return None;
    };
    // The same chrome the frame was drawn with. Laying out with a different
    // one would move every control away from where the reader can see it.
    let physical = crate::device_metrics();
    let metrics = metrics_for(screen).oriented(orientation);
    let (x, y) = kobo_ui::logical_point_with_turn(
        orientation,
        landscape_turn,
        physical.width,
        physical.height,
        x,
        y,
    );
    let layout = screen.layout_shown(&metrics, chrome);
    if let TouchEvent::Pinch { zoom_in, .. } = event {
        let hit = layout.hit_pinch(x, y, zoom_in);
        return Some((hit, format!("pinch -> {hit:?}")));
    }
    // A hold that the screen asked for wins over the tap the same pixels would
    // otherwise have been. Falls back rather than swallowing the touch: a
    // finger resting a moment too long on a page of a book that does not want
    // holds must still turn the page.
    let hit = if held {
        layout.hit_hold(x, y).or_else(|| layout.hit_test(x, y))
    } else {
        layout.hit_test(x, y)
    };
    Some((hit, touch_note(x, y, hit)))
}

/// What the session log says about one tap.
///
/// Where the tap landed and what it hit are written so that a tap on nothing
/// can be told from one that never arrived. On a keyboard the application
/// draws itself, either of them names the key, and a run of them spells out
/// what was typed, the Settings Wi-Fi password included, into a log that the
/// black box keeps on the book partition where anyone with a USB cable can
/// read it. So a key is written down as a key and nothing more: the log still
/// shows that typing happened, and not what was typed.
fn touch_note(x: i32, y: i32, hit: Option<ActionId>) -> String {
    match hit {
        Some(action) if kobod::text_entry::is_keyboard_key(action) => {
            "touch up -> a keyboard key (which one is not recorded)".to_owned()
        }
        _ => format!("touch up ({x},{y}) -> {hit:?}"),
    }
}

/// Resolves a page-key press, or a swipe, to the message the application
/// should hear.
///
/// The sibling of [`action_for`], and deliberately the same shape: a press and
/// a tap on a side zone mean the same thing, so they must not disagree about
/// what a screen currently allows.
///
/// `None` means the press is dropped. That is not the same as an application
/// choosing to ignore it, which is why the three states are matched rather
/// than collapsed: see [`kobo_ui::PagingState`].
fn page_key_message(
    screen: &Screen,
    chrome: &Chrome,
    forward: bool,
) -> Option<kobo_protocol::Message> {
    match screen.layout_shown(&metrics_for(screen), chrome).page_turns {
        kobo_ui::PagingState::Declared(turns) => Some(kobo_protocol::Message::Action {
            action: if forward { turns.next } else { turns.previous },
        }),
        kobo_ui::PagingState::None => Some(kobo_protocol::Message::PageTurn { forward }),
        // Dropped, but not silently: a press that does nothing is
        // indistinguishable from a broken button, and this is the record that
        // says which it was. Both channels, as `action_for` does it, because
        // the black box is off unless somebody asked for it and this has to
        // be answerable in an ordinary session.
        kobo_ui::PagingState::SuppressedByOverlay => {
            trace("page turn dropped: an overlay is up");
            println!("page turn dropped: an overlay is up");
            None
        }
    }
}

/// How often the wash under a finger drawing out a sweep is brought up to
/// date: about as often as a greyscale refresh of a few lines completes, so
/// the panel is never asked for a frame it cannot yet show.
const WASH_STEP: Duration = Duration::from_millis(100);

/// How long a wash left by a lifted finger waits for the application to draw
/// before the runtime takes it off itself. Far longer than an answer takes;
/// it is there for an application that keeps nothing it was given.
const WASH_GRACE: Duration = Duration::from_secs(3);

/// Milliseconds since `start`, on the clock holds are measured by.
fn since(start: Instant) -> u64 {
    millis_between(start, Instant::now())
}
fn millis_between(start: Instant, end: Instant) -> u64 {
    u64::try_from(end.saturating_duration_since(start).as_millis()).unwrap_or(u64::MAX)
}

/// The run being drawn out, a rectangle a line, where those lines are on the
/// panel.
fn run_on_panel(
    sweeper: &kobod::sweep::Sweeper,
    apps: &[Hosted],
    front: u64,
) -> Vec<kobo_ui::Rect> {
    let Some(index) = index_of(apps, front) else {
        return Vec::new();
    };
    let physical = crate::device_metrics();
    sweeper
        .lines()
        .into_iter()
        .map(|line| {
            physical_feedback_rect(
                line,
                apps[index].orientation,
                apps[index].landscape_turn,
                &physical,
            )
        })
        .collect()
}

/// Draws the run a finger is drawing out over the page: the lines it no
/// longer covers put back as they were, the ones it covers now inverted, and
/// only that much of the panel refreshed, with the fast waveform.
///
/// Inverted rather than washed grey, because the fast waveform knows only
/// black and white: a grey wash had to go out with the slow one, which takes
/// half a second and blinks, so the run lurched after the finger. Black
/// under white words is what the fast one draws best, and it is the press a
/// button already shows.
fn draw_run(
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &mut Surface,
    panel: &mut Painter,
    base: &Surface,
    shown: &mut Vec<kobo_ui::Rect>,
    lines: Vec<kobo_ui::Rect>,
) -> Result<(), String> {
    let mut damage: Option<kobo_ui::Rect> = None;
    let mut grow = |rect: kobo_ui::Rect| {
        damage = Some(damage.map_or(rect, |all| {
            let x = all.x.min(rect.x);
            let y = all.y.min(rect.y);
            kobo_ui::Rect {
                x,
                y,
                width: (all.x + all.width).max(rect.x + rect.width) - x,
                height: (all.y + all.height).max(rect.y + rect.height) - y,
            }
        }));
    };
    // Whole lines that still belong to the run are already inverted.
    // Including them in damage makes a long selection slower at every step.
    for rect in shown.iter().copied().filter(|r| !lines.contains(r)) {
        put_back(surface, base, rect);
        grow(rect);
    }
    for rect in lines.iter().filter(|r| !shown.contains(r)) {
        surface.invert_rounded(*rect, 0);
        grow(*rect);
    }
    *shown = lines;
    match damage {
        Some(damage) => panel.paint_feedback(display, whole_screen, surface, damage),
        None => Ok(()),
    }
}

/// Copies `rect` of `base` back over `surface`, both planes.
fn put_back(surface: &mut Surface, base: &Surface, rect: kobo_ui::Rect) {
    if surface.width != base.width || surface.height != base.height {
        return;
    }
    let width = i32::try_from(surface.width).unwrap_or(i32::MAX);
    let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
    let bounds = kobo_ui::Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let Some(rect) = rect.intersection(bounds) else {
        return;
    };
    let (x, w) = (
        usize::try_from(rect.x).unwrap_or(0),
        usize::try_from(rect.width).unwrap_or(0),
    );
    for y in rect.y..rect.y + rect.height {
        let start = usize::try_from(y).unwrap_or(0) * surface.width + x;
        if let (Some(to), Some(from)) = (
            surface.pixels.get_mut(start..start + w),
            base.pixels.get(start..start + w),
        ) {
            to.copy_from_slice(from);
        }
        if let (Some(to), Some(from)) = (surface.chroma.as_mut(), base.chroma.as_ref()) {
            if let (Some(to), Some(from)) = (
                to.get_mut(start * 3..(start + w) * 3),
                from.get((start * 3)..(start + w) * 3),
            ) {
                to.copy_from_slice(from);
            }
        }
    }
}

/// The application's screen as the panel shows it, laid out, and a point on
/// the panel in that screen's own coordinates.
///
/// `None` while something of the runtime's is in front of it: a question, a
/// field being typed into, or the list of open applications. A finger on any
/// of those is not on the application's words.
fn shown_layout(
    app: &Hosted,
    home: &Path,
    status: &mut StatusSource,
    display: &DisplaySession,
    x: u32,
    y: u32,
) -> Option<(std::rc::Rc<kobo_ui::Layout>, i32, i32)> {
    if app.asking_awake.is_some()
        || app.asking_sender.is_some()
        || app.typing.is_some()
        || status.switcher.is_some()
    {
        return None;
    }
    let screen = app.screen.clone()?;
    let chrome = chrome_for(
        &screen,
        app.path == home || kobod::navigation::root_page(&app.name, &screen),
        status,
        appearance_of(display),
    );
    let screen = shown_screen(app, screen, &chrome);
    let physical = crate::device_metrics();
    let (x, y) = kobo_ui::logical_point_with_turn(
        app.orientation,
        app.landscape_turn,
        physical.width,
        physical.height,
        i32::try_from(x).ok()?,
        i32::try_from(y).ok()?,
    );
    let layout = screen.layout_shown(&metrics_for(&screen).oriented(app.orientation), &chrome);
    Some((layout, x, y))
}

fn text_hold_for_oriented(
    event: TouchEvent,
    screen: Option<&Screen>,
    chrome: &Chrome,
    held: bool,
    orientation: kobo_ui::Orientation,
) -> Option<(ActionId, kobo_ui::TextHit)> {
    let TouchEvent::Up { x, y } = event else {
        return None;
    };
    let screen = screen?;
    screen.hold?;
    // Skip the additional text hit test for ordinary page turns.
    if !held {
        let has_mark = |node: &kobo_ui::Node| match node {
            kobo_ui::Node::RichText { spans, .. } => {
                spans.iter().any(|span| span.presentation.tint.is_some())
            }
            _ => false,
        };
        if !screen.sweep || screen.overlay.is_some() || !screen.nodes.iter().any(has_mark) {
            return None;
        }
    }
    let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
        return None;
    };
    let layout = screen.layout_shown(&metrics_for(screen).oriented(orientation), chrome);
    layout.text_gesture(x, y, held)
}

fn trace_picture_evictions(handle: kobo_ui::PictureHandle, evicted: &[kobo_ui::PictureHandle]) {
    if evicted.is_empty() {
        return;
    }
    let evicted = evicted
        .iter()
        .map(|picture| picture.0.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    trace(&format!("picture {} stored; evicted {evicted}", handle.0));
}

/// How long a started application has to connect and say Hello.
///
/// Far longer than a start takes, and well inside the minute the recovery
/// watchdog allows the session loop to be silent for.
const GREETING_LIMIT: Duration = Duration::from_secs(20);

/// How often the wait for an application's connection looks again.
const GREETING_POLL: Duration = Duration::from_millis(5);

/// Waits for the application to connect, for as long as it is still running
/// and no longer than `deadline`.
///
/// The wait used to have no end. It is made on the session loop, so an
/// application that died before it connected, of a missing library or a
/// refused system call, left the loop waiting for a connection that was never
/// coming: no touch, no power button and no heartbeat, until the watchdog
/// restarted the reader a minute or two later. Every caller already knows
/// what to do with an application that failed to start.
fn accept_before(
    listener: &kobo_protocol::channel::Listener,
    child: &mut ApplicationChild,
    deadline: Instant,
) -> Result<kobo_protocol::channel::Stream, String> {
    // A listener that cannot be asked without waiting is waited on as before.
    let _ = listener.set_nonblocking(true);
    loop {
        match listener.accept() {
            Ok(stream) => {
                // Whether a connection takes after its listener in this
                // differs between systems, and everything after this expects
                // reads and writes that wait.
                stream
                    .set_nonblocking(false)
                    .map_err(|error| format!("application connection: {error}"))?;
                return Ok(stream);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(format!("application never connected: {error}")),
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "application never connected: it ended first ({status})"
            ));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "application never connected: nothing in {} seconds",
                GREETING_LIMIT.as_secs()
            ));
        }
        thread::sleep(GREETING_POLL);
    }
}

/// A stream that is read for no longer than a deadline in all.
///
/// A timeout set once on the socket bounds each read, not the message. A
/// frame is read in several, the header and then the payload, and each of
/// those in as many as the bytes arrive in. So an application that sent one
/// byte late, and the rest later still, was waited on for a whole limit per
/// read, on the session loop, where the wait is the reader not answering a
/// touch. Here the time left is worked out again before every read, and a
/// frame still unfinished at the deadline is refused there.
struct ReadBefore<'a> {
    stream: &'a mut kobo_protocol::channel::Stream,
    deadline: Instant,
}

impl std::io::Read for ReadBefore<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        // A limit that cannot be set leaves the read as it always was,
        // which is no reason to refuse the application.
        let _ = self.stream.set_read_timeout(Some(left));
        self.stream.read(buffer)
    }
}

/// Reads one whole message from an application, giving up at `deadline`
/// however much of it has arrived. The limit is left on the stream for the
/// caller to take off.
fn read_before(
    stream: &mut kobo_protocol::channel::Stream,
    deadline: Instant,
) -> Result<kobo_protocol::Frame, kobo_protocol::StreamError> {
    kobo_protocol::read_from(&mut ReadBefore { stream, deadline })
}

/// Accepts the application and completes the opening exchange.
///
/// The application is told the panel size rather than discovering it, so an
/// application binary is not tied to one model.
fn greet(
    listener: &kobo_protocol::channel::Listener,
    child: &mut ApplicationChild,
    whole_screen: Rect,
    expected_name: &str,
) -> Result<(kobo_protocol::channel::Stream, String, u8), String> {
    let deadline = Instant::now() + GREETING_LIMIT;
    let mut stream = accept_before(listener, child, deadline)?;
    // See [`APP_WRITE_LIMIT`]. A limit that cannot be set leaves the write as
    // it always was, which is no reason to refuse the application.
    let _ = stream.set_write_timeout(Some(APP_WRITE_LIMIT));
    // An application that connects and then says nothing is waited for no
    // longer than one that never connects. The limit comes off again below:
    // after the greeting, the stream is read by a thread that is meant to
    // wait for as long as the application has nothing to say.
    let hello = read_before(&mut stream, deadline);
    let _ = stream.set_read_timeout(None);
    let hello = hello.map_err(|error| format!("first message: {error}"))?;
    let Message::Hello { name } = hello.message else {
        return Err("the first application message must be Hello".to_owned());
    };
    if name != expected_name {
        return Err(format!(
            "application identity mismatch: launched {expected_name:?}, but it said {name:?}"
        ));
    }
    kobo_protocol::write_to(
        &mut stream,
        &Frame {
            version: hello.version,
            request_id: hello.request_id,
            message: Message::Welcome {
                width: u16::try_from(whole_screen.width).unwrap_or(u16::MAX),
                height: u16::try_from(whole_screen.height).unwrap_or(u16::MAX),
                // The panel this runtime renders for. An application that
                // measures text has to measure it for the same one, and pixel
                // counts alone do not say how large a pixel is.
                pixels_per_inch: u16::try_from(crate::device_metrics().pixels_per_inch)
                    .unwrap_or(u16::MAX),
                text_scale: crate::device_metrics().text_scale,
                // Known from the same verified profile as the metrics, so an
                // application is told about the panel it is actually on.
                colour_panel: crate::device_colour_panel(),
                plays_audio: crate::device_plays_audio(),
            },
        },
    )
    .map_err(|error| format!("welcome: {error}"))?;
    Ok((stream, name, hello.version))
}

/// The longest one blocking request may keep the heartbeat up for.
///
/// Sized for the largest of them, a platform archive. Twenty-odd megabytes at
/// forty kilobytes a second is already over nine minutes before its digest,
/// expansion and writes, so a ten minute bound failed every update on a slow
/// connection, and each retry failed the same way. Thirty minutes covers that
/// with room to spare while still ending a request that has wedged. The
/// network's own timeouts bound silence, not a slow transfer, and nothing
/// bounds a write to flash that has wedged. Past this the thread stops
/// vouching, the heartbeat goes quiet, and the watchdog takes the session down
/// and hands the panel back as it would for any other stall.
const BLOCKING_WORK_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Runs `work` with the heartbeat kept up by a thread, for a request that
/// legitimately blocks the session loop.
///
/// A platform update fetches twenty-odd megabytes, digests them on a single
/// core and writes the expanded tree to the book partition, and each
/// background app update does the same for a package. Either outlasts the
/// sixty seconds the watchdog allows. When the heartbeat stopped, the watchdog
/// concluded the runtime had died and started the reader while this session
/// still owned the panel, so both drew on it, and the session's own teardown
/// then started a second reader on top of the first. The thread vouches for
/// at most [`BLOCKING_WORK_LIMIT`], so a request that never finishes still
/// ends in recovery rather than in a heartbeat that lies forever.
fn while_beating<T>(watchdog: &Arc<Watchdog>, work: impl FnOnce() -> T) -> T {
    let _beating = KeepBeating::for_at_most(watchdog, BLOCKING_WORK_LIMIT);
    work()
}

/// Keeps the recovery watchdog fed from a thread, for the stretches where the
/// session loop is not running.
///
/// Used during teardown, and around the few requests that block the loop on
/// purpose for longer than the watchdog waits. Using it for the session as a
/// whole would defeat the point: a heartbeat coming from a thread says the
/// process exists, while a heartbeat coming from the loop says the runtime is
/// still doing its job.
struct KeepBeating {
    running: Arc<AtomicBool>,
}

impl KeepBeating {
    /// For teardown, which has its own bounds on every step it waits for.
    fn start(watchdog: &Arc<Watchdog>) -> Self {
        Self::for_at_most(watchdog, Duration::MAX)
    }

    fn for_at_most(watchdog: &Arc<Watchdog>, limit: Duration) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let stop = Arc::clone(&running);
        let watchdog = Arc::clone(watchdog);
        let started = Instant::now();
        thread::spawn(move || {
            while stop.load(AtomicOrdering::Relaxed) && started.elapsed() < limit {
                watchdog.beat();
                thread::sleep(BEAT_INTERVAL);
            }
        });
        Self { running }
    }
}

impl Drop for KeepBeating {
    fn drop(&mut self) {
        self.running.store(false, AtomicOrdering::Relaxed);
    }
}

/// One line of the launch and open timeline.
///
/// To standard output, which costs nothing, and to the black box when that is
/// recording. These lines exist to show where the seconds go before anything
/// is changed to save them, so they have to be cheap enough not to move the
/// numbers they report.
fn timeline(line: &str) {
    println!("{line}");
    trace(line);
}

/// Puts back the Wi-Fi and sleep settings an older `kobo setup` changed, once
/// per reader. See [`kobod::reader_settings`].
///
/// Most readers set up that way update over the air and never meet setup
/// again, so the runtime is the one place that reaches them. It runs with the
/// stock reader stopped, because the stock reader writes its settings file
/// itself and could write its own copy over an edit made under it. It reads
/// the file only when it next starts, so nothing changes for it until
/// this session ends, and the runtime's own check for a reader kept on Wi-Fi
/// reads the file afresh at each sleep and sees the change at once.
fn restore_settings_setup_changed() {
    match kobod::reader_settings::restore_after_setup(Path::new(LIBRARY)) {
        Ok(None) => {}
        Ok(Some(changed)) if changed.is_empty() => timeline(
            "settings: the setup record is gone; the owner had already changed what it set",
        ),
        Ok(Some(changed)) => timeline(&format!(
            "settings: put back what an earlier setup changed: {}",
            changed.join(", ")
        )),
        Err(error) => timeline(&format!(
            "settings: what an earlier setup changed was left as it is: {error}"
        )),
    }
}

/// Network recovery, running beside the session instead of in front of it.
///
/// It needs nothing the launcher does. On a reader that stayed online, ruling
/// out a dropped link takes the whole settle window, and the launcher no longer
/// waits for it. The outcome is collected at teardown, the one place it is
/// needed.
enum NetworkRecovery {
    Running(thread::JoinHandle<kobo_hal::network::SessionConnection>),
    Finished(kobo_hal::network::SessionConnection),
}

impl NetworkRecovery {
    fn start(
        network: &Arc<kobo_hal::network::Connection>,
        settled: &Arc<AtomicBool>,
        wifi_trace: &TraceClient,
        launch_started: Instant,
    ) -> Self {
        let thread_network = Arc::clone(network);
        let thread_settled = Arc::clone(settled);
        let mut thread_trace = wifi_trace.sidecar();
        let spawned = thread::Builder::new()
            .name("cobalt-network-recovery".to_owned())
            .spawn(move || {
                recover_session_network(
                    &thread_network,
                    &thread_settled,
                    &mut thread_trace,
                    launch_started,
                )
            });
        match spawned {
            Ok(handle) => Self::Running(handle),
            // A thread that cannot start is not a reason to lose the network.
            // Recovering first is how every session ran before this existed.
            Err(error) => {
                trace(&format!(
                    "network recovery could not run beside the session ({error}); recovering first"
                ));
                Self::Finished(recover_session_network(
                    network,
                    settled,
                    &mut wifi_trace.sidecar(),
                    launch_started,
                ))
            }
        }
    }

    /// The outcome, waiting for it if recovery is still running. `None` means
    /// the recovery thread panicked, so nobody knows which daemons it left.
    fn finish(self) -> Option<kobo_hal::network::SessionConnection> {
        match self {
            Self::Running(handle) => handle.join().ok(),
            Self::Finished(session) => Some(session),
        }
    }
}

fn recover_session_network(
    network: &kobo_hal::network::Connection,
    settled: &AtomicBool,
    wifi_trace: &mut kobo_wifi_trace::TraceSidecar,
    launch_started: Instant,
) -> kobo_hal::network::SessionConnection {
    let session_network = network.restore_for_session(Duration::from_secs(30));
    trace(&format!(
        "launch: network recovery finished after {} ms",
        launch_started.elapsed().as_millis()
    ));
    if network.was_online() && kobo_hal::network::online() {
        wifi_trace.checkpoint(WifiTraceEvent::RecoveryFirstSuccess);
    }
    trace(&format!(
        "session network: {:?}; uncertain captures: {:?}; start errors: {:?}",
        session_network.outcome(),
        session_network.uncertain_executables(),
        session_network.start_errors()
    ));
    settled.store(true, AtomicOrdering::Release);
    session_network
}

/// What a tap turned out to mean, once the runtime has had its say.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tap {
    /// Nothing the runtime has to act on: it hit nothing, or what it hit has
    /// been seen to already.
    Handled,
    /// An ordinary action, already on its way to the application. Noted,
    /// because a link the application asks for next was opened by a person.
    Acted,
    /// Go straight to the launcher, even if a link brought us here.
    Home,
    /// The reader asked to leave the application.
    Leave,
    /// The reader asked to go back and the application asked for first refusal
    /// on that, so the action was delivered instead. The runtime now waits for
    /// a screen, and leaves anyway if none arrives.
    OfferedBack,
    /// The reader asked for an auto-hiding top bar, or put it away again.
    /// Nothing is sent to the application: the shell repaints what it already
    /// holds, so this answers even while the application is busy or stuck.
    TopBar(kobo_ui::TopBarState),
    /// A key on a text field the runtime holds was pressed. Nothing is sent
    /// to the application; the field is drawn again as it now stands.
    Redraw,
    /// The runtime's notice card was tapped. Nothing is sent to the
    /// application under it: the card is the runtime's, and so is what it
    /// opens.
    Notice,
}

/// Opens the runtime's text field for `app`, or answers why it will not.
///
/// A field already open for the same application is answered as cancelled
/// first, so each request is still answered once and in order.
fn open_text_field(
    app: &mut Hosted,
    request_id: u32,
    request: &kobo_protocol::DeviceRequest,
) -> Result<(), String> {
    match kobod::text_entry::Field::open(&app.name, request) {
        Some(Ok(field)) => {
            trace(&format!("{} asked for text: {field:?}", app.name));
            if let Some(TextField::Open(previous, ..)) = app.typing.take() {
                reply(
                    app,
                    previous,
                    Message::DeviceResult(kobod::text_entry::superseded()),
                )?;
            }
            app.typing = Some(TextField::Open(
                request_id,
                Box::new(field),
                Screen::new(0, Vec::new()),
            ));
            redraw_field(app);
            Ok(())
        }
        Some(Err(refusal)) => {
            trace(&format!(
                "{} was refused a text field: {refusal:?}",
                app.name
            ));
            reply(app, request_id, Message::DeviceResult(refusal))
        }
        None => Ok(()),
    }
}

/// Routes one touch on a text field the runtime is holding for `app`.
///
/// Resolved here rather than by [`action_for_oriented`], which writes the
/// action every tap lands on to the session log. On a keyboard that is a log
/// of what was typed, password and all.
fn type_into(
    app: &mut Hosted,
    event: TouchEvent,
    screen: Option<&Screen>,
    chrome: &Chrome,
    landscape_turn: kobo_ui::LandscapeTurn,
) -> Result<Tap, String> {
    let (TouchEvent::Up { x, y }, Some(screen)) = (event, screen) else {
        return Ok(Tap::Handled);
    };
    let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
        return Ok(Tap::Handled);
    };
    let physical = crate::device_metrics();
    let (x, y) = kobo_ui::logical_point_with_turn(
        app.orientation,
        landscape_turn,
        physical.width,
        physical.height,
        x,
        y,
    );
    let action = screen
        .layout_shown(&metrics_for(screen).oriented(app.orientation), chrome)
        .hit_test(x, y);
    step_field(app, screen, action.is_some(), |field| {
        action.and_then(|action| field.press(action))
    })
}

/// Routes one key of a connected keyboard to the text field the runtime is
/// holding for `app`, exactly as a tap on the field's own keys is routed.
fn key_into(app: &mut Hosted, press: kobo_protocol::KeyPress) -> Result<Tap, String> {
    let Some(screen) = visible(app) else {
        return Ok(Tap::Handled);
    };
    step_field(app, &screen, true, |field| field.key(press))
}

/// Applies one step to `app`'s text field, however it was asked for: a tap
/// on a key drawn on the panel or a key pressed on a connected keyboard.
///
/// `meant` says whether the owner did something that asks for the panel, as
/// opposed to touching nothing in particular. `screen` is what is on the
/// panel now, kept there once the field is answered.
fn step_field(
    app: &mut Hosted,
    screen: &Screen,
    meant: bool,
    step: impl FnOnce(&mut kobod::text_entry::Field) -> Option<kobod::text_entry::Step>,
) -> Result<Tap, String> {
    match app.typing.take() {
        Some(TextField::Open(request_id, mut field, drawn)) => {
            match step(&mut field) {
                None => {
                    app.typing = Some(TextField::Open(request_id, field, drawn));
                    Ok(Tap::Handled)
                }
                Some(kobod::text_entry::Step::Redraw) => {
                    app.typing = Some(TextField::Open(request_id, field, drawn));
                    redraw_field(app);
                    Ok(Tap::Redraw)
                }
                Some(kobod::text_entry::Step::Finished(finished)) => {
                    let name = app.name.clone();
                    let result = kobod::text_entry::answer(finished, |install| {
                        kobo_policy::credentials::handle_install(Path::new(SECRETS), &name, install)
                            .unwrap_or(kobo_protocol::DeviceResult::Failed(
                                kobo_protocol::DeviceError::Backend,
                            ))
                    });
                    // How it ended and nothing of what was in it.
                    trace(&format!(
                        "{name} text field answered: {}",
                        match &result {
                            kobo_protocol::DeviceResult::Text(
                                kobo_protocol::TextOutcome::Typed(_),
                            ) => "typed".to_owned(),
                            other => format!("{other:?}"),
                        }
                    ));
                    app.typing = Some(TextField::Answered(screen.clone()));
                    reply(app, request_id, Message::DeviceResult(result))?;
                    Ok(Tap::Handled)
                }
            }
        }
        // The application has not drawn since its field was answered. A tap
        // is the owner asking for the panel back, so it gets what the
        // application last drew.
        Some(TextField::Answered(_)) if meant => Ok(Tap::Redraw),
        held => {
            app.typing = held;
            Ok(Tap::Handled)
        }
    }
}

/// Routes one tap. Reports what the runtime has to do about it.
///
/// Going back is the runtime's affordance, not the application's: an
/// application cannot draw it and cannot remove it, which is what makes it
/// reliable enough to be the way out of anything. A screen may ask for first
/// refusal on it (see [`Screen::owns_back`]) so that a screen reached from
/// inside an application goes back to where it was reached from rather than
/// out of the application. An open overlay also receives Back so the application
/// can dismiss it even over a root screen. That is a delivery, not a transfer
/// of ownership: the caller still leaves if no new screen follows.
#[allow(
    clippy::too_many_arguments,
    reason = "touch delivery needs the negotiated protocol, retained screen, and physical pose"
)]
fn deliver_touch(
    outbox: &Outbox,
    event: TouchEvent,
    current: Option<&Screen>,
    chrome: &Chrome,
    held: bool,
    orientation: kobo_ui::Orientation,
    landscape_turn: kobo_ui::LandscapeTurn,
    protocol: u8,
    top_bar: kobo_ui::TopBarState,
    back_repeats: bool,
) -> Result<Tap, String> {
    let logical_event = match event {
        TouchEvent::Up { x, y } => {
            let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
                return Ok(Tap::Handled);
            };
            let physical = crate::device_metrics();
            let (x, y) = kobo_ui::logical_point_with_turn(
                orientation,
                landscape_turn,
                physical.width,
                physical.height,
                x,
                y,
            );
            TouchEvent::Up {
                x: u32::try_from(x).map_err(|_| "logical touch x is negative")?,
                y: u32::try_from(y).map_err(|_| "logical touch y is negative")?,
            }
        }
        other => other,
    };
    // The card is over everything, the bar included, so it is asked first.
    if chrome.notice.is_some()
        && matches!(logical_event, TouchEvent::Up { .. })
        && action_for_oriented(event, current, chrome, held, orientation, landscape_turn)
            == Some(ActionId::NOTICE)
    {
        return Ok(Tap::Notice);
    }
    // The band the bar occupies is the shell's before it is anybody's. Read
    // here, ahead of holds and taps, so an application cannot bind over the
    // way out and cannot lose it by being busy: nothing below this point runs
    // for a touch that was asking for the bar.
    if let (Some(screen), TouchEvent::Up { x, y }) = (current, logical_event) {
        let at = i32::try_from(x).ok().zip(i32::try_from(y).ok());
        if let Some(state) = at.and_then(|at| {
            kobo_ui::top_bar_touch_at(
                screen,
                &metrics_for(screen).oriented(orientation),
                chrome,
                top_bar,
                at,
            )
        }) {
            return Ok(Tap::TopBar(state));
        }
    }
    if let Some((action, hit)) =
        text_hold_for_oriented(logical_event, current, chrome, held, orientation)
    {
        hand_to(
            outbox,
            Frame {
                version: protocol,
                request_id: 0,
                message: Message::TextHold {
                    action,
                    context: hit.context,
                    start: hit.start,
                    end: hit.end,
                },
            },
        );
        return Ok(Tap::Handled);
    }
    let Some(action) =
        action_for_oriented(event, current, chrome, held, orientation, landscape_turn)
    else {
        return Ok(Tap::Handled);
    };
    if action == kobo_ui::PLACE_HOME && current.is_some_and(kobo_ui::Screen::is_a_place) {
        return Ok(Tap::Home);
    }
    let route = kobod::navigation::route(
        action == ActionId::BACK,
        current.is_some_and(|screen| screen.owns_back),
        current.is_some_and(|screen| screen.overlay.is_some()),
    );
    if route == kobod::navigation::BackRoute::Leave {
        return Ok(Tap::Leave);
    }
    if route == kobod::navigation::BackRoute::Offer && back_repeats {
        return Ok(Tap::Handled);
    }
    hand_to(
        outbox,
        Frame {
            version: protocol,
            request_id: 0,
            message: Message::Action { action },
        },
    );
    Ok(if route == kobod::navigation::BackRoute::Offer {
        Tap::OfferedBack
    } else {
        Tap::Acted
    })
}

/// Whether a finger drawn across `app`'s screen can be a swipe at all.
///
/// Not over a question of the shell's own or a text field it is holding. Those
/// answer their own touches, by where the finger lifts.
const fn takes_swipes(app: &Hosted) -> bool {
    app.asking_awake.is_none() && app.asking_sender.is_none() && app.typing.is_none()
}

/// Routes a finger that travelled too far to be a tap.
///
/// `None` when the touch is to be delivered as it always was. Otherwise no
/// control hears of it: what it asked for is a page turn, the top bar, or
/// nothing.
fn deliver_swipe(
    app: &mut Hosted,
    travel: kobod::swipe::Travel,
    current: Option<&Screen>,
    chrome: &Chrome,
    landscape_turn: kobo_ui::LandscapeTurn,
) -> Option<Tap> {
    use kobod::swipe::Meaning;
    // Another application came to the panel while the finger was down. The
    // gesture was meant for neither what it covers now nor what is gone.
    if travel.owner != app.id {
        return Some(Tap::Handled);
    }
    let screen = current?;
    let physical = crate::device_metrics();
    let logical = |(x, y): (u32, u32)| {
        Some(kobo_ui::logical_point_with_turn(
            app.orientation,
            landscape_turn,
            physical.width,
            physical.height,
            i32::try_from(x).ok()?,
            i32::try_from(y).ok()?,
        ))
    };
    let way = kobod::swipe::Way {
        from: logical(travel.from)?,
        to: logical(travel.to)?,
        millis: travel.millis,
    };
    let metrics = metrics_for(screen).oriented(app.orientation);
    let layout = screen.layout_shown(&metrics, chrome);
    let read = if travel.flick {
        kobod::swipe::flicked
    } else {
        kobod::swipe::meaning
    };
    let meaning = read(screen, &layout, &metrics, chrome, app.top_bar, way);
    let tap = match meaning {
        Meaning::Touch => return None,
        Meaning::Bar(state) => Tap::TopBar(state),
        Meaning::Pan(action) => {
            hand_to(
                &app.outbox,
                Frame {
                    version: app.protocol,
                    request_id: 0,
                    message: Message::Action { action },
                },
            );
            Tap::Handled
        }
        Meaning::Turn { .. } | Meaning::Scroll(_) => {
            // A page under a dialog neither turns nor moves.
            let forward = matches!(meaning, Meaning::Turn { forward: true });
            let turn = page_key_message(screen, chrome, forward);
            let message = match meaning {
                Meaning::Scroll(action) => turn.map(|_| Message::Action { action }),
                _ => turn,
            };
            if let Some(message) = message {
                hand_to(
                    &app.outbox,
                    Frame {
                        version: app.protocol,
                        request_id: 0,
                        message,
                    },
                );
            }
            Tap::Handled
        }
        Meaning::Nothing => Tap::Handled,
    };
    // Said for the same reason a tap's landing is: a swipe that turned
    // nothing has to be told from one that never arrived.
    let kobod::swipe::Way { from, to, millis } = way;
    let note = format!("swipe {from:?} to {to:?} in {millis} ms -> {meaning:?}");
    trace(&note);
    println!("{note}");
    Some(tap)
}

/// One short word for a task outcome, for the session log.
///
/// Deliberately says how much came back rather than what came back: a task
/// body can be a credentialed reply and the log is not a place for it.
fn describe_outcome(outcome: &TaskOutcome) -> String {
    match outcome {
        TaskOutcome::Completed(bytes) => format!("{} bytes", bytes.len()),
        TaskOutcome::Failed(error) => format!("failed ({error:?})"),
        TaskOutcome::Cancelled => "cancelled".to_string(),
    }
}

/// Decides how each frame reaches the panel.
///
/// # Why this is not simply "write the pixels"
///
/// E Ink has no single correct update. A two-level waveform is fast but cannot
/// show grey at all; a full sixteen-level update shows everything but flashes
/// the screen and takes several times as long. Choosing wrongly is not a small
/// penalty: driving antialiased text with a two-level waveform crushes every
/// edge pixel to black or white and leaves the previous screen behind as
/// residue, which reads as a dirty, smeared panel.
///
/// So the waveform is chosen from the pixels themselves rather than from how
/// important the caller believes the frame to be.
struct Painter {
    overlay: Option<Arc<Surface>>,
    frames: FramePlanner,
    /// Whether the next paint cleans what it repaints. See
    /// [`FramePlanner::plan_clean`].
    clean_next: bool,
    /// What the surface holds and the panel could not take yet, being busy
    /// there. It is painted from the surface as it is by then, not as it was
    /// when it was held, so a panel that falls behind catches up in one step.
    held: Vec<FrameRegion>,
    /// Who is told when the panel may take what is held. Without one nothing
    /// is held and every paint waits for the panel itself.
    wake: Option<Wake>,
}

/// The panel as a [`Painter`] uses it, so the order it sends updates in can
/// be tested without one.
trait Panel {
    /// See [`DisplaySession::free_for`].
    fn free_for(&self, region: Rect, full: bool, wake: &Wake) -> Result<bool, String>;

    /// Writes one region of `surface` and submits it, beside the caller when
    /// there is somebody to wake once that is done.
    fn show(
        &self,
        whole_screen: Rect,
        surface: &Surface,
        update: FrameRegion,
        wake: Option<&Wake>,
    ) -> Result<(), String>;
}

impl Panel for DisplaySession {
    fn free_for(&self, region: Rect, full: bool, wake: &Wake) -> Result<bool, String> {
        Self::free_for(self, region, full, wake)
            .map_err(|error| format!("wait for the panel: {error}"))
    }

    fn show(
        &self,
        whole_screen: Rect,
        surface: &Surface,
        update: FrameRegion,
        wake: Option<&Wake>,
    ) -> Result<(), String> {
        show_region(self, whole_screen, surface, update, wake)
    }
}

/// A planned region as the display session names one.
fn panel_rect(region: kobo_ui::Rect) -> Rect {
    Rect {
        x: u32::try_from(region.x).unwrap_or(0),
        y: u32::try_from(region.y).unwrap_or(0),
        width: u32::try_from(region.width).unwrap_or(0),
        height: u32::try_from(region.height).unwrap_or(0),
    }
}

/// Whether a region goes out as a full update, which the panel takes only
/// once everything before it is finished.
const fn cleans(update: FrameRegion) -> bool {
    matches!(update.waveform, PanelWaveform::Gc16 | PanelWaveform::Colour)
}

impl Painter {
    fn new(width: usize, height: usize) -> Self {
        Self {
            overlay: None,
            frames: FramePlanner::new(width, height),
            clean_next: false,
            held: Vec::new(),
            wake: None,
        }
    }

    /// Stops waiting for the panel inside a paint, for the loop that also
    /// reads the touch screen.
    ///
    /// The panel takes a few hundred milliseconds over an update, and a
    /// region cannot be written again before then without tearing it. A key
    /// is drawn pressed and, a moment later, drawn released in the very same
    /// place, so every key typed used to hold the loop for the rest of that
    /// time, with the next finger already on the glass and nobody looking.
    ///
    /// From here on a region the panel is still busy with is held instead,
    /// `wake` is called when it is done, and [`Self::catch_up`] paints it.
    fn hold_when_busy(&mut self, wake: Wake) {
        self.wake = Some(wake);
    }

    /// Paints with the panel waited for, as before [`Self::hold_when_busy`].
    ///
    /// For what is drawn from a surface other than the session's, which
    /// nothing held could be painted from later, and for what has to be on
    /// the panel before something else happens.
    fn waiting<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let wake = self.wake.take();
        let painted = paint(self);
        self.wake = wake;
        painted
    }

    /// [`Self::paint`] with the panel waited for, see [`Self::waiting`].
    fn paint_waiting(
        &mut self,
        panel: &impl Panel,
        whole_screen: Rect,
        surface: &Surface,
    ) -> Result<(), String> {
        self.waiting(|painter| painter.paint(panel, whole_screen, surface))
    }

    /// Paints what was held, as far as the panel can take it now.
    ///
    /// Called on every turn of the loop, so it looks at the panel before it
    /// compares any frames.
    fn catch_up(
        &mut self,
        panel: &impl Panel,
        whole_screen: Rect,
        surface: &Surface,
    ) -> Result<(), String> {
        let Some(wake) = self.wake.clone() else {
            return Ok(());
        };
        for update in &self.held {
            match panel.free_for(panel_rect(update.region), cleans(*update), &wake) {
                Ok(true) => return self.paint(panel, whole_screen, surface),
                // Nothing goes ahead of an update that cleans.
                Ok(false) if cleans(*update) => break,
                Ok(false) => {}
                Err(error) => {
                    self.forget();
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Forgets what is on the panel, so the next paint draws all of it.
    ///
    /// For a panel something else has drawn over since this painter last
    /// painted, as the sleeping picture is: diffed against a frame that is no
    /// longer there, the next paint would only redraw what changed and leave
    /// the rest of the picture showing through.
    fn forget(&mut self) {
        self.frames.invalidate();
        self.held.clear();
    }

    /// Readies the first page to go up in place of the splash.
    ///
    /// On a grey panel nothing needs doing: the page is planned as a change
    /// from the splash, which spares the reader a flash. In colour each of
    /// those changes is a full update that waits for the one before, so the
    /// home screen came up an icon at a time with the logo still standing
    /// between them. Drawn whole it flashes once and is there.
    fn leave_splash(&mut self, colour: bool) {
        if colour {
            self.forget();
        }
    }

    /// Asks the next paint to clean every region it repaints, for the paint
    /// that takes a notice card off the page.
    fn clean_next(&mut self) {
        self.clean_next = true;
    }

    fn fits(&self, surface: &Surface) -> bool {
        self.frames.fits(surface)
    }

    fn paint(
        &mut self,
        panel: &impl Panel,
        whole_screen: Rect,
        surface: &Surface,
    ) -> Result<(), String> {
        let overlay = self.overlay.clone();
        let surface = overlay.as_deref().unwrap_or(surface);
        // The whole surface is compared with what the panel shows, so
        // whatever was held is found again here, or is no longer wanted.
        let held = std::mem::take(&mut self.held);
        let planned = if std::mem::take(&mut self.clean_next) {
            self.frames.plan_clean(surface)
        } else {
            self.frames.plan(surface)
        };
        let Some(mut transition) = planned else {
            // Nothing moved. Refreshing anyway costs a visible flicker and
            // some battery to show exactly the same picture.
            return Ok(());
        };
        // A place that was to be cleaned still is, whatever is drawn there
        // by the time the panel can take it.
        for update in &mut transition.regions {
            if !cleans(*update)
                && held.iter().any(|was| {
                    was.waveform == PanelWaveform::Gc16
                        && was.region.intersection(update.region).is_some()
                })
            {
                update.waveform = PanelWaveform::Gc16;
            }
        }
        // And it goes first, or whatever is above it on the page would be
        // sent ahead of it with every new frame.
        if held.iter().any(|was| cleans(*was)) {
            transition.regions.sort_by_key(|update| !cleans(*update));
        }
        self.apply(panel, whole_screen, surface, &transition)
    }

    /// Ask about the previous refresh while the finger is still down.
    /// The driver can still have a completed marker on record. Asking only
    /// on lift would defer the mark until after its pixels were restored.
    /// This starts the usual background wait without drawing on a swipe.
    fn prepare_tap(&self, panel: &impl Panel, mark: kobo_ui::Rect) -> Result<(), String> {
        if let Some(wake) = &self.wake {
            panel.free_for(panel_rect(mark), false, wake)?;
        }
        Ok(())
    }

    fn paint_feedback(
        &mut self,
        panel: &impl Panel,
        whole_screen: Rect,
        surface: &Surface,
        damage: kobo_ui::Rect,
    ) -> Result<(), String> {
        // Drawn already: by a frame that caught up in between, or because a
        // key was pressed again before the panel had shown it let go.
        if self.frames.shows(surface, damage) {
            return Ok(());
        }
        let Some(transition) = self.frames.plan_damage(surface, damage, PanelWaveform::Du) else {
            return Ok(());
        };
        self.apply(panel, whole_screen, surface, &transition)
    }

    fn apply(
        &mut self,
        panel: &impl Panel,
        whole_screen: Rect,
        surface: &Surface,
        transition: &FrameTransition,
    ) -> Result<(), String> {
        let mut shown = Vec::with_capacity(transition.regions.len());
        for update in &transition.regions {
            match self.show_or_hold(panel, whole_screen, surface, *update) {
                Ok(true) => shown.push(*update),
                Ok(false) => {}
                Err(error) => {
                    self.forget();
                    return Err(error);
                }
            }
        }
        if !shown.is_empty() && !self.frames.commit_part(surface, transition, &shown) {
            self.forget();
            return Err("the frame planner rejected a completed refresh".to_owned());
        }
        Ok(())
    }

    /// Shows one region, or keeps it for [`Self::catch_up`] when the panel is
    /// busy there. Answers whether it was shown.
    fn show_or_hold(
        &mut self,
        panel: &impl Panel,
        whole_screen: Rect,
        surface: &Surface,
        update: FrameRegion,
    ) -> Result<bool, String> {
        if let Some(wake) = &self.wake {
            // An update that cleans waits for all before it, so with others
            // let past it a fast typist could keep it waiting for ever.
            let behind_a_clean = self.held.iter().any(|held| cleans(*held));
            if behind_a_clean || !panel.free_for(panel_rect(update.region), cleans(update), wake)? {
                if !self.held.contains(&update) {
                    self.held.push(update);
                }
                return Ok(false);
            }
        }
        panel.show(whole_screen, surface, update, self.wake.as_ref())?;
        Ok(true)
    }
}

/// Writes one region of `surface` to the framebuffer and submits it.
fn show_region(
    display: &DisplaySession,
    whole_screen: Rect,
    surface: &Surface,
    update: FrameRegion,
    wake: Option<&Wake>,
) -> Result<(), String> {
    let region = panel_rect(update.region);
    // A region is written in colour only where the panel can show it.
    // Everywhere else it is the quality update it would have been before
    // colour existed, drawn from the grey plane, which is what the session
    // would downgrade it to anyway.
    let colour = update
        .waveform
        .writes_colour()
        .then(|| display.colour())
        .flatten();
    let intent = match update.waveform {
        PanelWaveform::Du => RefreshIntent::FastFeedback,
        PanelWaveform::Gl16 => RefreshIntent::TextContent,
        PanelWaveform::Colour if colour.is_some() => RefreshIntent::ColourContent,
        PanelWaveform::Gc16 | PanelWaveform::Colour => RefreshIntent::QualityContent,
    };

    let started = Instant::now();
    // Convert and write only the rows the transition touches, a few at a
    // time and straight out of the surface. The page used to be copied
    // twice on its way, the second time at four bytes a pixel, and on a
    // Clara BW touching those six new megabytes took longer than writing
    // them.
    let out_of_surface = || "the transition region is not inside the surface".to_owned();
    let (fence, converted) = if let Some(order) = colour {
        let rows = surface
            .colour_rows(update.region)
            .ok_or_else(out_of_surface)?;
        display.write_rgb_rows(region, rows, order)
    } else {
        let rows = surface
            .grey_rows(update.region)
            .ok_or_else(out_of_surface)?;
        display.write_grey_rows(region, rows)
    }
    .map_err(|error| format!("write the frame: {error}"))?;
    let written = started.elapsed();
    let plan = RefreshPlan::new(
        region,
        intent,
        cleans(update),
        whole_screen.width,
        whole_screen.height,
    )
    .ok_or_else(|| "the refresh region is not inside the screen".to_owned())?;
    // One line per frame: how long the grayscale conversion, the
    // framebuffer write and the two ioctls each took, and what was
    // refreshed with which waveform. This is what found the Libra 2 tap
    // delay, so it stays, but off by default and behind its own switch:
    // every frame on every device is the wrong place for unconditional
    // output. Stderr rather than the black box, which costs an fsync per
    // line; start.sh already captures stderr. The fence is only what this
    // frame waited here; a wait made beside the loop is in the completion
    // records the display session writes under the same switch.
    let report = move |timing: &kobo_hal::display::RefreshSubmissionTiming| {
        if frame_timing_wanted() {
            eprintln!(
                "frame {}x{} marker={} backend={:?} requested={:?} applied={:?} wf={} translated={} convert={}ms write={}ms submit={}us fence={}ms completed={} pending={}",
                region.width,
                region.height,
                timing.request.marker,
                timing.request.backend,
                timing.request.requested.intent,
                timing.request.applied.intent,
                timing.submitted_waveform,
                timing.translated_waveform,
                converted.as_millis(),
                written.saturating_sub(converted).as_millis(),
                timing.submit.as_micros(),
                fence.wait.saturating_add(timing.prior.wait).as_millis(),
                fence.completed.saturating_add(timing.prior.completed),
                timing.unfinished,
            );
        }
    };
    match wake {
        Some(wake) => display.refresh_beside(plan, wake, report),
        None => display.refresh_deferred(plan).map(|timing| report(&timing)),
    }
    .map_err(|error| format!("show the frame: {error}"))
}

/// Where panel touches are delivered right now.
///
/// There is exactly one reader thread on the touch descriptor for the whole
/// panel session, however many applications come and go. A thread per
/// application does not work: the receiver can only be taken once, so the
/// second application would receive nothing at all, and if it could be taken
/// twice the two threads would split every report between them. So the thread
/// is started once and the destination is swapped as applications change.
#[derive(Clone, Default)]
struct TouchSink(
    Arc<Mutex<Option<Sender<Event>>>>,
    kobo_hal::input::Quiescence,
);

impl TouchSink {
    fn set(&self, sender: Option<Sender<Event>>) {
        // A poisoned lock still holds a usable destination, and losing touch
        // is worse than continuing past a panic in a thread that is already
        // gone.
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = sender;
    }

    fn send(&self, event: TouchEvent) {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(sender) = guard.as_ref() {
            // Between applications there is no destination, and a tap then is
            // deliberately dropped rather than queued: a tap meant for the
            // application that just closed must not act on the next one.
            let _ignored = sender.send(Event::Touch(event, Instant::now()));
        }
    }

    /// Same policy as taps: between applications a press is dropped, not
    /// queued for whatever comes up next.
    fn send_gpio(&self, event: GpioEvent) {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(sender) = guard.as_ref() {
            let _ignored = sender.send(Event::Gpio(event));
        }
    }

    /// Same policy again: a key typed between applications is dropped, so
    /// the end of a word cannot land in whatever opens next.
    fn send_key(&self, event: kobo_hal::keys::KeyEvent) {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(sender) = guard.as_ref() {
            let _ignored = sender.send(Event::Key(event));
        }
    }
}

fn pump_touch(touch: &mut TouchSession, sink: &TouchSink) {
    let Some(events) = touch.take_events() else {
        return;
    };
    let sink = sink.clone();
    thread::spawn(move || {
        while let Ok(event) = events.recv() {
            sink.send(event);
        }
    });
}

/// One reader thread on the button device for the whole panel session,
/// mirroring [`pump_touch`] for the same reason: the destination changes as
/// applications come and go, the thread does not.
fn pump_gpio(buttons: &mut GpioSession, sink: &TouchSink) {
    let Some(events) = buttons.take_events() else {
        return;
    };
    let sink = sink.clone();
    thread::spawn(move || {
        while let Ok(event) = events.recv() {
            sink.send_gpio(event);
        }
    });
}

/// One thread carrying the keys of every connected keyboard into the loop,
/// for the whole panel session, mirroring [`pump_gpio`].
fn pump_keys(sink: &TouchSink) {
    let Some(events) = kobo_hal::keys::Keyboards::watch().take_events() else {
        return;
    };
    let sink = sink.clone();
    thread::spawn(move || {
        while let Ok(event) = events.recv() {
            sink.send_key(event);
        }
    });
}

/// Turns a caught signal into an ordinary loop event.
///
/// A signal handler may not lock, allocate or send on a channel, so it only
/// records a number; this thread is what carries it into the loop. Polling is
/// the right shape here despite the comment on [`Event`] about staying asleep:
/// a tenth of a second of an idle thread costs nothing measurable next to the
/// panel, and the alternative (a self pipe) buys latency that a session giving
/// four pieces of hardware back cannot use.
///
/// The thread ends when it has delivered, and otherwise when the process does,
/// which is immediately after the one session this process ever runs.
fn watch_for_stop_requests(sender: &Sender<Event>) {
    let sender = sender.clone();
    thread::spawn(move || loop {
        if let Some(number) = kobo_hal::stop::requested() {
            let _ignored = sender.send(Event::Stopping(number));
            return;
        }
        thread::sleep(POLL_FOR_STOP);
    });
}

/// Asks, from its own thread, whether newer software has been published.
///
/// Only the asking happens here: what it finds is sent into the loop as
/// [`Event::AutoUpdate`] and applied when the panel is quiet, because
/// applying replaces binaries and stops applications and only the loop knows
/// whether that is safe right now. The owner's choices are read before every
/// check, so a switch turned off in settings stops the next check without a
/// restart. The thread ends with the process, which is right after the one
/// session this process ever runs.
fn watch_for_stale_software(sender: &Sender<Event>) {
    let sender = sender.clone();
    thread::spawn(move || {
        let root = Path::new(COBALT_ROOT);
        // An ask from before this session is nobody's question now: whoever
        // asked gave up waiting, and a session should not open by installing
        // something on the word of a file it found.
        crate::autoupdate::withdraw_all(root);
        // The clock that goes on counting while the reader sleeps, or the
        // process's own if the kernel's cannot be read.
        let started = Instant::now();
        let clock = || kobo_hal::sleep::since_boot().unwrap_or_else(|| started.elapsed());
        let mut schedule = crate::autoupdate::Schedule::starting(clock());
        loop {
            let mut asks = Vec::new();
            let asked = wait_for_a_check(
                AUTO_UPDATE_ASK_POLL,
                || {
                    asks = crate::autoupdate::take_asks(root);
                    !asks.is_empty()
                },
                || {
                    if UPDATE_NOT_INSTALLED.swap(false, AtomicOrdering::SeqCst) {
                        schedule.could_not_install(clock());
                    }
                    schedule.is_due(clock(), kobo_hal::network::online)
                },
            );
            let chosen = crate::autoupdate::preferences(root);
            let plan = if asked {
                let (plan, answer) =
                    crate::autoupdate::asked_plan(root, chosen, env!("CARGO_PKG_VERSION"));
                say(&format!(
                    "a check for updates was asked for: {}",
                    answer.line()
                ));
                for name in &asks {
                    crate::autoupdate::answer(root, name, &answer);
                }
                // What the owner asked for has its answer. When the reader
                // next checks unasked is left as it was.
                plan
            } else if !chosen.cobalt && !chosen.apps {
                schedule.checked(clock(), true);
                continue;
            } else {
                let (plan, unread) =
                    crate::autoupdate::plan(root, chosen, env!("CARGO_PKG_VERSION"));
                schedule.checked(clock(), unread.is_empty());
                // Cobalt is not to update itself here. Home says there is
                // something newer, and the owner decides.
                if !chosen.cobalt {
                    if let Some(version) = crate::autoupdate::published_since(
                        env!("CARGO_PKG_VERSION"),
                        chosen.channel,
                    ) {
                        crate::update::note_newer(kobo_ui::on_home::Newer::Published(version));
                    }
                }
                for why in &unread {
                    say(&format!(
                        "a check for updates failed, to be made again: {why}"
                    ));
                }
                plan
            };
            if plan.is_empty() {
                continue;
            }
            if sender.send(Event::AutoUpdate(plan)).is_err() {
                return;
            }
        }
    });
}

/// Set when the session is ending, so the thread keeping the cable link does
/// not put back what the end of the session takes down.
static CABLE_LINK_CLOSING: AtomicBool = AtomicBool::new(false);

/// Where the reader's SSH server keeps the keys it lets in as root. Setup
/// writes both, because which one the server reads differs between models.
const OWNER_KEY_FILES: [&str; 2] = ["/root/.ssh/authorized_keys", "/.ssh/authorized_keys"];

/// Offers the reader's SSH server down the USB cable for as long as a cable
/// is in, from its own thread.
///
/// Everything a computer does to a reader goes over SSH, so with this a
/// reader plugged into its owner's computer can be sent to, updated and
/// looked at with Wi-Fi off. Nothing is asked of the owner and nothing is
/// drawn: the link is there when the cable is and gone when it is not. See
/// [`kobod::cable_link`] for when it is offered and `kobo_abi::cable` for
/// how it treats the USB port. The thread ends with the process.
fn keep_the_cable_link(model: &'static str) {
    let _ = thread::Builder::new()
        .name("cable-link".to_owned())
        .spawn(move || {
            let product = kobod::cable_link::product(model);
            let version = fs::read_to_string("/mnt/onboard/.kobo/version").unwrap_or_default();
            let serial = kobod::cable_link::serial(&version);
            let keys = OWNER_KEY_FILES.map(Path::new);
            kobo_abi::cable::serve_live(
                kobo_abi::cable::Identity {
                    product: &product,
                    serial: &serial,
                },
                std::net::SocketAddr::from(([127, 0, 0, 1], 22)),
                &|| {
                    !CABLE_LINK_CLOSING.load(AtomicOrdering::SeqCst)
                        && kobo_abi::cable::cable_present()
                        && (kobod::cable_link::key_is_kept(&keys) || live::enabled())
                },
                &|| kobod::cable_link::key_is_kept(&keys),
                &live::enabled,
                &say,
            );
        });
}

/// Takes the cable link off the USB port as the session ends.
///
/// On a reader that goes back to its own software without restarting, that
/// software's storage mode binds the same gadget, and it could not while
/// this session's function was still bound to it.
fn close_the_cable_link() {
    CABLE_LINK_CLOSING.store(true, AtomicOrdering::SeqCst);
    if let Err(error) = kobo_abi::cable::take_down() {
        say(&format!("cable link could not be taken down: {error}"));
    }
}

/// How long a computer is given to send its one line, and to take the
/// answer. A connection that says nothing must not hold the next one up.
const DEVELOPER_PATIENCE: Duration = Duration::from_secs(2);

/// The longest line a computer may send. Sixteen keys with every modifier
/// named fit several times over.
const DEVELOPER_LINE_BYTES: u64 = 512;

/// How much of a line that was too long is read before giving up on finding
/// its end.
const DEVELOPER_DISCARD_BYTES: u64 = 64 * 1024;

/// Hears the commands a computer sends to drive the reader, from its own
/// thread, for as long as the session runs.
///
/// Each connection carries one line and is given one answer. A tap, a swipe
/// and a key become the very events a finger or a keyboard would have sent,
/// on the channel those arrive on, so the loop cannot tell them apart and
/// has nothing new to get wrong. The two questions only the loop can answer
/// go to it as [`Event::Developer`].
///
/// The owner's switch is read for every command rather than once, so
/// turning it off in Settings stops the next command without a restart.
///
/// A socket that cannot be bound is said once and the session carries on
/// without it: nothing a reader is for depends on being driven.
fn watch_for_developer(sender: &Sender<Event>) {
    let listener = match bind_for_root(Path::new(kobod::developer::SOCKET)) {
        Ok(listener) => listener,
        Err(error) => {
            say(&format!(
                "commands from a computer will not be heard ({error})"
            ));
            return;
        }
    };
    let sender = sender.clone();
    thread::spawn(move || loop {
        let Ok((stream, _)) = listener.accept() else {
            // Out of descriptors, most likely. Waiting gives the session
            // room to close some rather than spinning on the same refusal.
            thread::sleep(Duration::from_secs(1));
            continue;
        };
        let metrics = crate::device_metrics();
        serve_developer(
            &stream,
            Path::new(COBALT_ROOT),
            (
                u32::try_from(metrics.width).unwrap_or_default(),
                u32::try_from(metrics.height).unwrap_or_default(),
            ),
            &sender,
        );
    });
}

/// Binds the socket commands arrive on so that nobody but root ever has a
/// moment in which to open it.
///
/// A socket is created with whatever permissions the process's mask leaves
/// and can only be tightened afterwards, and a connection made in between
/// would be served like any other. So it is bound inside a folder only root
/// can enter, tightened there, and moved to its name once it is safe to
/// find. The move replaces whatever a session that ended left behind.
fn bind_for_root(path: &Path) -> std::io::Result<std::os::unix::net::UnixListener> {
    let staging = path.with_extension("binding");
    let _ = fs::remove_dir_all(&staging);
    fs::DirBuilder::new().mode(0o700).create(&staging)?;
    let staged = staging.join("socket");
    let bound = std::os::unix::net::UnixListener::bind(&staged).and_then(|listener| {
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o600))?;
        fs::rename(&staged, path)?;
        Ok(listener)
    });
    let _ = fs::remove_dir_all(&staging);
    bound
}

/// Reads one command from a connection and writes its answer back.
///
/// A line longer than any command is refused, and the rest of it is read
/// and thrown away first: closing a connection with something unread in it
/// takes the answer away from the other end along with the connection.
fn serve_developer(
    stream: &std::os::unix::net::UnixStream,
    root: &Path,
    panel: (u32, u32),
    sender: &Sender<Event>,
) {
    use std::io::{BufRead, Read, Write};
    let _ = stream.set_read_timeout(Some(DEVELOPER_PATIENCE));
    let _ = stream.set_write_timeout(Some(DEVELOPER_PATIENCE));
    let mut reader = std::io::BufReader::new(stream);
    let mut line = Vec::new();
    let arrived = reader
        .by_ref()
        .take(DEVELOPER_LINE_BYTES)
        .read_until(b'\n', &mut line);
    let whole = line.ends_with(b"\n") || (line.len() as u64) < DEVELOPER_LINE_BYTES;
    let answer = match arrived {
        Ok(_) if whole => answer_developer(&String::from_utf8_lossy(&line), root, panel, sender),
        Ok(_) => {
            let mut rest = Vec::new();
            let _ = reader
                .by_ref()
                .take(DEVELOPER_DISCARD_BYTES)
                .read_until(b'\n', &mut rest);
            kobod::developer::answer_error("That is too long to be a command.")
        }
        Err(_) => kobod::developer::answer_error("No command arrived."),
    };
    let mut stream = stream;
    let _ = stream.write_all(answer.as_bytes());
}

/// Carries out one command line and returns the answer to it.
///
/// The switch comes first, before the line is so much as read for sense, so
/// a reader with developer mode off says the same thing to everything.
fn answer_developer(line: &str, root: &Path, panel: (u32, u32), sender: &Sender<Event>) -> String {
    use kobod::developer::{answer_error, answer_ok};
    const CLOSING: &str = "Cobalt is closing.";
    if !kobod::developer::enabled(root) {
        return answer_error(kobod::developer::REFUSAL);
    }
    let command = match kobod::developer::Command::parse(line, panel.0, panel.1) {
        Ok(command) => command,
        Err(sentence) => return answer_error(&sentence),
    };
    // Which command and not what it carried: the keys of a password typed
    // this way do not belong in a log.
    trace(&format!(
        "command from a computer: {}",
        line.split_whitespace().next().unwrap_or_default()
    ));
    match command {
        kobod::developer::Command::Tap { .. } | kobod::developer::Command::Swipe { .. } => {
            for (pause, contact) in command.contacts() {
                thread::sleep(pause);
                if sender
                    .send(Event::SimulatedTouch(contact, Instant::now()))
                    .is_err()
                {
                    return answer_error(CLOSING);
                }
            }
            answer_ok("")
        }
        kobod::developer::Command::Key(_) => {
            for event in command.key_events() {
                if sender.send(Event::Key(event)).is_err() {
                    return answer_error(CLOSING);
                }
            }
            answer_ok("")
        }
        kobod::developer::Command::Screen => {
            ask_the_loop(sender, DeveloperRequest::Screen).unwrap_or_else(|| answer_error(CLOSING))
        }
        kobod::developer::Command::Awake(seconds) => {
            ask_the_loop(sender, DeveloperRequest::Awake(seconds))
                .unwrap_or_else(|| answer_error(CLOSING))
        }
    }
}

/// Puts a question to the loop and waits a bounded time for its answer.
/// `None` when there is no loop left to ask.
fn ask_the_loop(sender: &Sender<Event>, request: DeveloperRequest) -> Option<String> {
    let (reply, answer) = mpsc::channel();
    sender.send(Event::Developer(request, reply)).ok()?;
    Some(match answer.recv_timeout(kobod::developer::REPLY_WAIT) {
        Ok(answer) => answer,
        Err(RecvTimeoutError::Timeout) => kobod::developer::answer_error(&format!(
            "The reader did not answer within {} seconds.",
            kobod::developer::REPLY_WAIT.as_secs()
        )),
        // The question was dropped unanswered, which is what a reader that
        // is resting or on its way to sleep does with everything sent to it.
        Err(RecvTimeoutError::Disconnected) => {
            kobod::developer::answer_error("The reader is asleep and did not answer.")
        }
    })
}

/// What is on the panel for the application in front, in words: the screen
/// a tap would be resolved against, laid out the way a tap lays it out.
fn describe_front(
    apps: &[Hosted],
    front: u64,
    home: &Path,
    status: &mut StatusSource,
    appearance: Appearance,
) -> String {
    let Some(app) = index_of(apps, front).map(|index| &apps[index]) else {
        return kobod::developer::answer_error("Nothing is on the panel.");
    };
    let Some(screen) = visible(app) else {
        return kobod::developer::answer_error(&format!(
            "{} has not drawn a screen yet.",
            app.name
        ));
    };
    let chrome = chrome_for(
        &screen,
        app.path == home || kobod::navigation::root_page(&app.name, &screen),
        status,
        appearance,
    );
    let screen = shown_screen(app, screen, &chrome);
    describe_shown(
        &app.name,
        &screen,
        &chrome,
        app.orientation,
        app.landscape_turn,
    )
}

/// The answer to a computer's question about a screen that is on the panel.
///
/// Every rectangle is given where the panel has it, which is where a tap is
/// aimed, rather than where the layout has it: the two differ whenever the
/// application is drawn sideways.
fn describe_shown(
    name: &str,
    screen: &Screen,
    chrome: &Chrome,
    orientation: kobo_ui::Orientation,
    turn: kobo_ui::LandscapeTurn,
) -> String {
    let physical = metrics_for(screen);
    let layout = screen.layout_shown(&physical.oriented(orientation), chrome);
    let lines = kobod::developer::describe(&layout, |rect| {
        physical_feedback_rect(rect, orientation, turn, &physical)
    });
    kobod::developer::answer_screen(
        &format!(
            "screen {} of {name}, panel {} by {}",
            screen.id, physical.width, physical.height
        ),
        &lines,
    )
}

/// Waits until a check is due or somebody asks for one, whichever is first,
/// and says whether it was asked for.
///
/// The ask is a file and the time is read from the kernel, both looked at
/// every `poll`. That is a few short system calls every few seconds, which on
/// this reader is nothing, against a check that was otherwise up to six hours
/// away from an owner who had just asked. The time cannot be slept towards
/// instead: a thread's sleep stops while the reader is asleep, and Wi-Fi
/// coming back is not a time.
fn wait_for_a_check(
    poll: Duration,
    mut asked: impl FnMut() -> bool,
    mut due: impl FnMut() -> bool,
) -> bool {
    loop {
        if asked() {
            return true;
        }
        if due() {
            return false;
        }
        thread::sleep(poll);
    }
}

fn pump_application(
    stream: &kobo_protocol::channel::Stream,
    sender: &Sender<Event>,
    id: u64,
    version: u8,
) -> Result<(), String> {
    let mut reader = stream
        .try_clone()
        .map_err(|error| format!("watch the application: {error}"))?;
    let sender = sender.clone();
    thread::spawn(move || loop {
        let Ok(frame) = kobo_protocol::read_from(&mut reader) else {
            let _ignored = sender.send(Event::AppGone(id));
            return;
        };
        if frame.version != version {
            let _ignored = sender.send(Event::AppGone(id));
            return;
        }
        if sender.send(Event::App(id, Box::new(frame))).is_err() {
            return;
        }
    });
    Ok(())
}

/// The way to a stand-in application.
#[cfg(test)]
fn outbox(stream: kobo_protocol::channel::Stream) -> Outbox {
    Outbox::new(stream, "a test".into(), say).expect("a thread")
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod hosting_tests;

#[cfg(test)]
mod opening_tests;

#[cfg(test)]
mod light_tests;

#[cfg(test)]
mod text_field_tests;

#[cfg(test)]
mod awake_question_tests;

#[cfg(test)]
mod sender_question_tests;

#[cfg(test)]
mod touch_trace_tests;

#[cfg(test)]
mod swipe_tests;

#[cfg(test)]
mod sleep_tests;

#[cfg(test)]
mod battery_tests;

#[cfg(test)]
mod developer_tests;

#[cfg(test)]
mod painter_tests;
