//! Suspend ownership and races shared by device and simulated hosts.
//! This module issues decisions; it never writes a kernel power interface.
use std::collections::BTreeSet;

/// First wire version that can acknowledge the durable save barrier.
pub const MIN_APP_PROTOCOL: u8 = 14;

pub const PREPARE_TIMEOUT_MILLIS: u64 = 5_000;

/// How long an owner who pressed the power button waits for an application
/// that has not said it is ready, on a reader that sleeps where it is.
///
/// The sleep then goes ahead. The application is frozen with the kernel and
/// carries on where it was, so nothing it holds is lost, and a refusal here
/// looked like a power button that did nothing.
pub const OWNER_PATIENCE_MILLIS: u64 = 2_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum State {
    #[default]
    Awake,
    Preparing,
    Ready,
    Suspended,
    Handback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SleepReason {
    /// Save the apps, then let the stock reader take over USB storage.
    FullStorage,
    PowerButton,
    Cover,
    Idle,
    Owner,
}

pub use kobo_protocol::WakeReason;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Busy,
    Charging,
    Usb,
    KeepAwake,
    Terminal,
    Input,
    Panel,
    Save,
    Deadline,
    InvalidApps,
    UnsupportedApp,
    GenerationExhausted,
}

/// Observations must come from the host's real services or explicit fixtures.
#[derive(Clone, Copy, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent host observations, not alternate power states"
)]
pub struct Conditions {
    pub charging: bool,
    pub usb_attached: bool,
    pub keep_awake_until: u64,
    pub terminal_open: bool,
    pub input_quiet: bool,
    pub panel_idle: bool,
    pub tasks_idle: bool,
}

impl Conditions {
    fn refusal(self, now: u64) -> Option<Refusal> {
        if self.usb_attached {
            Some(Refusal::Usb)
        } else if self.charging {
            Some(Refusal::Charging)
        } else if self.keep_awake_until > now {
            Some(Refusal::KeepAwake)
        } else if self.terminal_open {
            Some(Refusal::Terminal)
        } else if !self.input_quiet {
            Some(Refusal::Input)
        } else {
            None
        }
    }
}

impl SleepReason {
    /// Whether the owner put the reader down with their own hand: the power
    /// button, or closing the cover.
    ///
    /// A finger on the glass argues with nothing then. It is the thumb that
    /// holds the reader while the other hand finds the button, and a press
    /// refused for it looked like a power button that did not work.
    #[must_use]
    pub const fn by_hand(self) -> bool {
        matches!(self, Self::PowerButton | Self::Cover)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    Prepare { generation: u64 },
    Enter { generation: u64 },
    Resume { generation: u64, reason: WakeReason },
    Handback { generation: u64 },
}

#[derive(Debug, Default)]
pub struct Power {
    state: State,
    generation: u64,
    waiting: BTreeSet<u64>,
    began: u64,
    deadline: u64,
    reason: Option<SleepReason>,
    last_refusal: Option<Refusal>,
    last_wake: Option<WakeReason>,
}

impl Power {
    #[must_use]
    pub const fn state(&self) -> State {
        self.state
    }
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }
    #[must_use]
    pub const fn last_refusal(&self) -> Option<Refusal> {
        self.last_refusal
    }
    #[must_use]
    pub const fn last_wake(&self) -> Option<WakeReason> {
        self.last_wake
    }
    #[must_use]
    pub const fn reason(&self) -> Option<SleepReason> {
        self.reason
    }

    /// Begin once for the exact hosted set. The host pauses task admission
    /// before delivering `PrepareSuspend` to every member of this set.
    ///
    /// # Errors
    /// Refuses conflicting ownership, unsafe observations, or an invalid set.
    pub fn begin(
        &mut self,
        apps: &[u64],
        now: u64,
        reason: SleepReason,
        conditions: Conditions,
    ) -> Result<Effect, Refusal> {
        let waiting: BTreeSet<_> = apps.iter().copied().collect();
        let refusal = if self.state != State::Awake {
            Some(Refusal::Busy)
        } else if apps.is_empty()
            || apps.len() > crate::navigation::MAX_HOSTED
            || waiting.len() != apps.len()
            || waiting.contains(&0)
        {
            Some(Refusal::InvalidApps)
        } else {
            conditions
                .refusal(now)
                .filter(|refusal| !(reason.by_hand() && *refusal == Refusal::Input))
        };
        if let Some(refusal) = refusal {
            self.last_refusal = Some(refusal);
            return Err(refusal);
        }
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or(Refusal::GenerationExhausted)?;
        self.waiting = waiting;
        self.began = now;
        self.deadline = now.saturating_add(PREPARE_TIMEOUT_MILLIS);
        self.state = State::Preparing;
        self.reason = Some(reason);
        self.last_refusal = None;
        Ok(Effect::Prepare {
            generation: self.generation,
        })
    }

    /// Starts the applications' time again from `now`, while they prepare.
    ///
    /// For a host that still owes one of them an answer. An application says
    /// it is ready only when nothing it asked for is outstanding, so the time
    /// the host itself spends on an answer is not the application's to be
    /// refused for.
    pub fn owing_an_answer(&mut self, now: u64) {
        if self.state == State::Preparing {
            self.deadline = now.saturating_add(PREPARE_TIMEOUT_MILLIS);
        }
    }

    /// Only a current member's first matching reply can satisfy the barrier.
    pub fn acknowledge(&mut self, app: u64, generation: u64, ready: bool) -> Option<Effect> {
        if self.state != State::Preparing
            || generation != self.generation
            || !self.waiting.remove(&app)
        {
            return None;
        }
        if !ready {
            return self.abort(Refusal::Save);
        }
        None
    }

    /// Whether this application was asked to get ready and has not answered.
    #[must_use]
    pub fn unanswered(&self, app: u64) -> bool {
        self.waiting.contains(&app)
    }

    /// Whether a sleep the owner asked for by hand is on its way, which a
    /// touch does not call off.
    #[must_use]
    pub fn put_down_by_hand(&self) -> bool {
        self.state == State::Preparing && self.reason.is_some_and(SleepReason::by_hand)
    }

    /// The host calls this after draining results and refreshing observations.
    /// Unverified kernel suspend support selects normal reader handback.
    ///
    /// A finger on the glass does not hold up a sleep in place that was asked
    /// for by hand. A handback waits for it to lift, because the stock reader
    /// takes the panel over and would be left with a contact it never sees
    /// end.
    pub fn poll(
        &mut self,
        now: u64,
        conditions: Conditions,
        suspend_supported: bool,
    ) -> Option<Effect> {
        if self.state != State::Preparing {
            return None;
        }
        // The stock reader must own the filesystem and the USB controller.
        // Never take the in-place sleep shortcut, even after owner patience.
        let suspend_supported = suspend_supported && self.reason != Some(SleepReason::FullStorage);
        let mut lifted = true;
        match conditions.refusal(now) {
            Some(Refusal::Input) if self.put_down_by_hand() => lifted = suspend_supported,
            Some(refusal) => return self.abort(refusal),
            None => {}
        }
        let settled = conditions.tasks_idle && conditions.panel_idle && lifted;
        let owner_waited = suspend_supported
            && self.put_down_by_hand()
            && now >= self.began.saturating_add(OWNER_PATIENCE_MILLIS);
        if !(settled && (self.waiting.is_empty() || owner_waited)) {
            if now >= self.deadline {
                return self.abort(if lifted {
                    Refusal::Deadline
                } else {
                    Refusal::Input
                });
            }
            return None;
        }
        if suspend_supported {
            self.state = State::Ready;
            Some(Effect::Enter {
                generation: self.generation,
            })
        } else {
            self.state = State::Handback;
            Some(Effect::Handback {
                generation: self.generation,
            })
        }
    }

    /// Check again immediately before entering the backend. A wake or abort
    /// during preparation invalidates its outstanding entry decision.
    pub fn entered(&mut self, generation: u64) -> bool {
        if self.state != State::Ready || generation != self.generation {
            return false;
        }
        self.state = State::Suspended;
        true
    }

    pub fn wake(&mut self, reason: WakeReason) -> Option<Effect> {
        if matches!(self.state, State::Awake | State::Handback) {
            return None;
        }
        self.state = State::Awake;
        self.waiting.clear();
        self.last_wake = Some(reason);
        Some(Effect::Resume {
            generation: self.generation,
            reason,
        })
    }

    pub fn abort(&mut self, refusal: Refusal) -> Option<Effect> {
        if matches!(self.state, State::Awake | State::Handback) {
            return None;
        }
        self.last_refusal = Some(refusal);
        self.wake(WakeReason::Cancelled)
    }
}

/// Where the owner's choice to sleep in place is kept, under Cobalt's folder:
/// a key in the Settings application's own saved state, so Settings can
/// switch it without a new runtime request, the way Tailscale's switches
/// reach the runtime. The folder's name is one no published app may take.
pub const SLEEP_IN_PLACE_FILE: &str = "state/settings/sleep-in-place";

/// Where the runtime tells Settings what sleeping in place does on this
/// reader when the owner has not chosen, beside the choice itself. Settings
/// cannot tell one family of reader from another, and without this its
/// switch would show off on a reader that in fact sleeps in place.
pub const SLEEP_IN_PLACE_DEFAULT_FILE: &str = "state/settings/sleep-in-place-default";

/// What the owner chose for sleeping in place, when they chose: `on` or
/// `off`, in any case and with space around it. Anything else, a missing
/// file included, is no choice, and the reader's default applies.
#[must_use]
pub fn sleep_in_place_choice(root: &std::path::Path) -> Option<bool> {
    let text = std::fs::read_to_string(root.join(SLEEP_IN_PLACE_FILE)).ok()?;
    let word = text.trim();
    if word.eq_ignore_ascii_case("on") {
        Some(true)
    } else if word.eq_ignore_ascii_case("off") {
        Some(false)
    } else {
        None
    }
}

/// Whether the reader sleeps under Cobalt rather than being handed back to
/// sleep. The owner's choice wins either way. Without one, `proven` decides:
/// it is true for the `MediaTek` readers, where sleeping in place has been
/// measured and owners were waking into the stock reader for nothing, and
/// false for the i.MX readers, where it has not yet run on hardware.
#[must_use]
pub fn sleep_in_place_chosen(root: &std::path::Path, proven: bool) -> bool {
    sleep_in_place_choice(root).unwrap_or(proven)
}

/// Where the owner's choice of how long an untouched reader waits before it
/// sleeps in place is kept, beside the switch for sleeping in place, so
/// Settings sets it the same way.
pub const SLEEP_AFTER_FILE: &str = "state/settings/sleep-after";

/// How long an untouched reader waits before it sleeps in place when the
/// owner has not chosen. Sleeping in place costs nothing to come back from,
/// since the reader wakes on the same page, so there is no reason to keep
/// the panel and the radios up for the hour a handback waits.
pub const SLEEP_AFTER_DEFAULT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// How long an untouched reader waits before it sleeps in place: the whole
/// number of minutes in [`SLEEP_AFTER_FILE`], from one to two hours, with
/// space around it. Anything else, a missing file included, is no choice,
/// and [`SLEEP_AFTER_DEFAULT`] applies. Read again while a session runs, so
/// a change in Settings counts from the next quiet minute rather than from
/// the next start.
#[must_use]
pub fn sleep_after(root: &std::path::Path) -> std::time::Duration {
    std::fs::read_to_string(root.join(SLEEP_AFTER_FILE))
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|minutes| (1..=120).contains(minutes))
        .map_or(SLEEP_AFTER_DEFAULT, |minutes| {
            std::time::Duration::from_secs(minutes * 60)
        })
}

/// Tells Settings the default [`sleep_in_place_chosen`] uses on this reader,
/// so its switch shows what the reader will do. Written only when it differs
/// from what is there, because the book partition is flash and this runs at
/// every session start.
///
/// # Errors
///
/// When the file cannot be written. The switch then shows off until a later
/// session manages it, which is what it showed before there was a default.
pub fn note_sleep_in_place_default(root: &std::path::Path, proven: bool) -> std::io::Result<()> {
    use std::io::Write as _;
    let path = root.join(SLEEP_IN_PLACE_DEFAULT_FILE);
    let word = if proven { "on" } else { "off" };
    if std::fs::read_to_string(&path).is_ok_and(|text| text.trim() == word) {
        return Ok(());
    }
    let folder = path.parent().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(folder)?;
    // Named the way Settings' own store names a write in progress, so the
    // store never lists a half-written default as a key.
    let temporary = folder.join(".sleep-in-place-default.writing");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(word.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temporary, &path)?;
    kobo_protocol::durability::sync_directory(folder)
}

/// Why the kernel is not put to sleep in place this time. Each one sends the
/// reader back to the stock software to sleep, as before.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InPlace {
    /// It is off here, by the owner's choice or this reader's default, or
    /// this reader cannot do it.
    NotHere,
    /// Earlier sleeps kept ending with nobody there, so this session stopped
    /// trusting them.
    Spent,
    /// A terminal is open. Its programs would be frozen mid-command, so the
    /// kernel is not put to sleep under them. The runtime rests the reader
    /// instead when the owner presses the power button: handing it back was
    /// a restart, which ended those programs for good.
    Terminal,
    /// The battery does not say it is discharging. Suspending a `MediaTek`
    /// reader on a cable is reported to hang its kernel, and a full battery
    /// on a charger and a charger holding for temperature both say something
    /// other than discharging. The runtime rests the reader instead, without
    /// the kernel, so this one alone does not hand it back.
    NotOnBattery,
    /// The owner asked the stock reader to keep Wi-Fi on, with `kobo session
    /// --wifi-always-on`, so the reader stays reachable. Sleeping in place
    /// switches Wi-Fi off and would take it off the network for as long as it
    /// slept, which is the one thing that switch is for. The runtime rests
    /// the reader instead, without the kernel, radios left on.
    WifiKeptOn,
    /// A developer session holds the reader awake with a kernel wake lock,
    /// through `kobo session --keep-awake` or `--hold`. The kernel would
    /// refuse every request to sleep, so the radios would go down for nothing.
    /// The runtime rests the reader instead, which keeps the hold.
    KeptAwake,
}

/// Where the stock reader keeps its settings, among them the developer
/// switch `kobo session --wifi-always-on` sets.
pub const READER_SETTINGS: &str = "/mnt/onboard/.kobo/Kobo/Kobo eReader.conf";

/// The kernel's list of wake locks taken from userspace.
pub const WAKE_LOCKS: &str = "/sys/power/wake_lock";

/// The wake lock a developer session takes. The command line names it too,
/// and the two must agree.
pub const DEVELOPER_WAKE_LOCK: &str = "kobo-sdk-dev";

/// Whether something the owner set to keep the reader reachable rules out
/// sleeping in place, from the stock reader's settings and the kernel's wake
/// locks as read. The reader then rests without the kernel, radios left as
/// they are, so neither setting means anything different with sleep in place
/// switched on and the power button never restarts the reader over one.
///
/// # Errors
///
/// [`InPlace`] naming which.
pub fn kept_reachable(settings: &str, wake_locks: &str) -> Result<(), InPlace> {
    if wake_locks
        .split_whitespace()
        .any(|lock| lock == DEVELOPER_WAKE_LOCK)
    {
        return Err(InPlace::KeptAwake);
    }
    let mut developer = false;
    for line in settings.lines().map(str::trim) {
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            developer = section == "DeveloperSettings";
        } else if developer {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "ForceWifiOn" && value.trim().eq_ignore_ascii_case("true") {
                    return Err(InPlace::WifiKeptOn);
                }
            }
        }
    }
    Ok(())
}

/// Whether this sleep may happen in place. Only a battery that says, in so
/// many words, that it is discharging, with no cable seen, lets it: an
/// unknown is a cable as far as this is concerned.
///
/// # Errors
///
/// [`InPlace`] naming the first reason it may not.
pub fn may_sleep_in_place(
    available: bool,
    spent: bool,
    terminal_open: bool,
    battery_status: Option<&str>,
    external: Option<bool>,
    usb: Option<bool>,
) -> Result<(), InPlace> {
    if !available {
        Err(InPlace::NotHere)
    } else if spent {
        Err(InPlace::Spent)
    } else if terminal_open {
        Err(InPlace::Terminal)
    } else if battery_status != Some("Discharging") || external != Some(false) || usb == Some(true)
    {
        Err(InPlace::NotOnBattery)
    } else {
        Ok(())
    }
}

/// How soon after waking a press of the power button is taken to be part of
/// waking it. The kernel reports the press that woke it only once it is
/// awake, and read as an ordinary press its release would put the reader
/// straight back to sleep. A second press this soon is the same owner, who
/// pressed, saw the sleeping picture still there, and pressed again.
pub const WAKING_PRESS_MILLIS: u64 = 2_000;

/// How long a reader that woke with nobody there stays awake before it
/// sleeps again.
pub const UNEXPECTED_WAKE_MILLIS: u64 = 15_000;

/// Unexpected wakes in a row after which this session stops sleeping in
/// place and hands the reader back to sleep instead.
pub const UNEXPECTED_WAKE_LIMIT: u32 = 20;

/// What to do about a reader that woke with nobody there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Again {
    Sleep,
    /// Too many in a row: stop sleeping in place for this session.
    GiveUp,
}

/// Watches a reader that has just woken from sleep in place.
///
/// The kernel wakes for a clock, a charger, a cover or the power button, and
/// with the radios off it should not wake for anything else. A wake nobody
/// follows with a press, a touch, a key or the cover is taken to be one of
/// the others, and the reader sleeps again shortly after, so a stray wake
/// costs seconds of battery rather than the hour of the idle limit.
#[derive(Debug, Default)]
pub struct WakeWatch {
    woke_at: Option<u64>,
    /// When the reader last woke, kept after the owner has been seen, for
    /// telling which presses of the power button belong to that wake.
    last_woke: Option<u64>,
    owner_seen: bool,
    unexpected: u32,
}

impl WakeWatch {
    pub fn woke(&mut self, now: u64) {
        self.woke_at = Some(now);
        self.last_woke = Some(now);
        self.owner_seen = false;
    }

    /// Whether a press of the power button at `now` belongs to waking the
    /// reader, to be spent on that.
    ///
    /// Every press inside the window counts, not only the first, and whether
    /// or not the owner has been seen some other way. Counting only the
    /// first made the second press of an owner who thought the first had
    /// done nothing an ordinary one, so the reader went back to sleep as
    /// they looked at it. And a cover being opened was the owner seen, so
    /// the press that followed it was ordinary too: opening the cover and
    /// pressing the button put the reader to sleep.
    pub fn waking_press(&mut self, now: u64) -> bool {
        let waking = self
            .last_woke
            .is_some_and(|at| now.saturating_sub(at) < WAKING_PRESS_MILLIS);
        if waking {
            self.owner();
        }
        waking
    }

    /// Somebody used the reader, so the wake was theirs.
    pub fn owner(&mut self) {
        self.owner_seen = true;
        self.unexpected = 0;
    }

    /// Whether the reader should sleep again at `now`, asked once per pass.
    pub fn due(&mut self, now: u64) -> Option<Again> {
        let woke_at = self.woke_at?;
        if self.owner_seen {
            self.woke_at = None;
            return None;
        }
        if now.saturating_sub(woke_at) < UNEXPECTED_WAKE_MILLIS {
            return None;
        }
        self.woke_at = None;
        self.unexpected += 1;
        Some(if self.unexpected > UNEXPECTED_WAKE_LIMIT {
            Again::GiveUp
        } else {
            Again::Sleep
        })
    }
}

/// One physical press can cancel preparation or request handback, never both.
#[derive(Debug, Default)]
pub struct Button {
    pressed: bool,
    consumed: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonAction {
    Wake,
    Sleep,
}
impl Button {
    pub fn event(&mut self, pressed: bool, preparing: bool) -> Option<ButtonAction> {
        if pressed {
            if self.pressed {
                return None;
            }
            self.pressed = true;
            self.consumed = preparing;
            preparing.then_some(ButtonAction::Wake)
        } else {
            let was_pressed = std::mem::take(&mut self.pressed);
            let consumed = std::mem::take(&mut self.consumed);
            (was_pressed && !consumed).then_some(ButtonAction::Sleep)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_the_reader_spends_on_an_answer_is_not_taken_from_an_application_getting_ready() {
        let idle = Conditions {
            charging: false,
            usb_attached: false,
            keep_awake_until: 0,
            terminal_open: false,
            input_quiet: true,
            panel_idle: true,
            tasks_idle: true,
        };
        let mut power = Power::default();
        // Nothing to extend while nobody is preparing.
        power.owing_an_answer(1);
        assert_eq!(power.state(), State::Awake);
        power.begin(&[7], 10, SleepReason::Idle, idle).unwrap();
        let mut now = 10;
        for _ in 0..4 {
            now += PREPARE_TIMEOUT_MILLIS - 1;
            power.owing_an_answer(now);
            assert_eq!(power.poll(now, idle, true), None);
        }
        assert_eq!(power.state(), State::Preparing);
        // Answered, and from there it has the usual time and no more.
        now += PREPARE_TIMEOUT_MILLIS;
        assert!(power.poll(now, idle, true).is_some());
        assert_eq!(power.last_refusal(), Some(Refusal::Deadline));
    }

    #[test]
    fn the_power_button_sleeps_a_reader_in_place_over_an_application_that_does_not_answer() {
        let quiet = Conditions {
            charging: false,
            usb_attached: false,
            keep_awake_until: 0,
            terminal_open: false,
            input_quiet: true,
            panel_idle: true,
            tasks_idle: true,
        };
        let after = 10 + OWNER_PATIENCE_MILLIS;
        for reason in [SleepReason::PowerButton, SleepReason::Cover] {
            let mut power = Power::default();
            power.begin(&[7, 8], 10, reason, quiet).unwrap();
            assert!(power.acknowledge(7, 1, true).is_none());
            assert_eq!(power.poll(after - 1, quiet, true), None);
            assert!(power.unanswered(8) && !power.unanswered(7));
            assert_eq!(
                power.poll(after, quiet, true),
                Some(Effect::Enter { generation: 1 })
            );
            assert!(power.entered(1));
            // Its answer comes once the reader is awake, and changes nothing.
            assert!(power.wake(WakeReason::Backend).is_some());
            assert!(power.acknowledge(8, 1, true).is_none());
            assert_eq!(power.state(), State::Awake);
        }

        // Work that is still running, and a panel still drawing, are waited
        // for, and so is every application where sleeping ends the session.
        for (busy, in_place) in [
            (
                Conditions {
                    tasks_idle: false,
                    ..quiet
                },
                true,
            ),
            (
                Conditions {
                    panel_idle: false,
                    ..quiet
                },
                true,
            ),
            (quiet, false),
        ] {
            let mut power = Power::default();
            power
                .begin(&[7], 10, SleepReason::PowerButton, quiet)
                .unwrap();
            assert_eq!(power.poll(after, busy, in_place), None);
            assert!(matches!(
                power.poll(10 + PREPARE_TIMEOUT_MILLIS, busy, in_place),
                Some(Effect::Resume { .. })
            ));
        }

        // Nobody is waiting for the idle timer, so it lets them finish.
        let mut power = Power::default();
        power.begin(&[7], 10, SleepReason::Idle, quiet).unwrap();
        assert_eq!(power.poll(after, quiet, true), None);
    }

    #[test]
    fn a_finger_on_the_glass_does_not_hold_up_a_sleep_the_owner_asked_for() {
        let touched = Conditions {
            input_quiet: false,
            ..quiet()
        };
        for reason in [SleepReason::PowerButton, SleepReason::Cover] {
            let mut power = Power::default();
            assert!(!power.put_down_by_hand());
            assert_eq!(
                power.begin(&[7], 10, reason, touched),
                Ok(Effect::Prepare { generation: 1 })
            );
            assert!(power.put_down_by_hand());
            assert_eq!(power.poll(11, touched, true), None);
            power.acknowledge(7, 1, true);
            assert_eq!(
                power.poll(12, touched, true),
                Some(Effect::Enter { generation: 1 })
            );
        }
    }

    #[test]
    fn a_handback_waits_for_the_finger_to_lift_and_gives_up_if_it_does_not() {
        let touched = Conditions {
            input_quiet: false,
            ..quiet()
        };
        let mut power = Power::default();
        power
            .begin(&[7], 10, SleepReason::PowerButton, touched)
            .unwrap();
        power.acknowledge(7, 1, true);
        assert_eq!(power.poll(11, touched, false), None);
        assert_eq!(
            power.poll(12, quiet(), false),
            Some(Effect::Handback { generation: 1 })
        );

        let mut power = Power::default();
        power
            .begin(&[7], 10, SleepReason::PowerButton, touched)
            .unwrap();
        power.acknowledge(7, 1, true);
        assert!(matches!(
            power.poll(10 + PREPARE_TIMEOUT_MILLIS, touched, false),
            Some(Effect::Resume { .. })
        ));
        assert_eq!(power.last_refusal(), Some(Refusal::Input));
    }

    #[test]
    fn a_finger_on_the_glass_still_keeps_an_idle_reader_awake() {
        let touched = Conditions {
            input_quiet: false,
            ..quiet()
        };
        let mut power = Power::default();
        assert_eq!(
            power.begin(&[7], 10, SleepReason::Idle, touched),
            Err(Refusal::Input)
        );
        power.begin(&[7], 10, SleepReason::Idle, quiet()).unwrap();
        assert!(!power.put_down_by_hand());
        assert!(matches!(
            power.poll(11, touched, true),
            Some(Effect::Resume { .. })
        ));
        assert_eq!(power.last_refusal(), Some(Refusal::Input));
    }

    #[test]
    fn duplicate_button_edges_and_cancel_release_cannot_start_another_attempt() {
        let mut button = Button::default();
        assert_eq!(button.event(false, false), None);
        assert_eq!(button.event(true, false), None);
        assert_eq!(button.event(true, false), None);
        assert_eq!(button.event(false, false), Some(ButtonAction::Sleep));
        assert_eq!(button.event(false, true), None);
        assert_eq!(button.event(true, true), Some(ButtonAction::Wake));
        assert_eq!(button.event(true, false), None);
        assert_eq!(button.event(false, false), None);
        assert_eq!(button.event(true, false), None);
        assert_eq!(button.event(false, false), Some(ButtonAction::Sleep));
    }

    #[test]
    fn full_storage_waits_for_every_save_and_hands_back_even_on_a_sleep_capable_reader() {
        let mut power = Power::default();
        power
            .begin(&[1, 2], 0, SleepReason::FullStorage, quiet())
            .unwrap();
        let generation = power.generation();
        assert_eq!(power.acknowledge(1, generation, true), None);
        assert_eq!(power.poll(1, quiet(), true), None);
        assert_eq!(power.acknowledge(2, generation, true), None);
        assert_eq!(
            power.poll(2, quiet(), true),
            Some(Effect::Handback { generation })
        );
    }

    #[test]
    fn a_failed_save_keeps_storage_with_cobalt() {
        let mut power = Power::default();
        power
            .begin(&[1], 0, SleepReason::FullStorage, quiet())
            .unwrap();
        assert!(matches!(
            power.acknowledge(1, power.generation(), false),
            Some(Effect::Resume { .. })
        ));
        assert_eq!(power.state(), State::Awake);
        assert_eq!(power.poll(2, quiet(), true), None);
    }

    fn quiet() -> Conditions {
        Conditions {
            charging: false,
            usb_attached: false,
            keep_awake_until: 0,
            terminal_open: false,
            input_quiet: true,
            panel_idle: true,
            tasks_idle: true,
        }
    }

    #[test]
    fn late_foreign_or_duplicate_answers_cannot_suspend_a_new_attempt() {
        let mut power = Power::default();
        power
            .begin(&[1, 2], 0, SleepReason::Cover, quiet())
            .unwrap();
        power.acknowledge(1, 1, true);
        power.acknowledge(1, 1, true);
        power.acknowledge(9, 1, true);
        assert_eq!(power.poll(1, quiet(), true), None);
        assert_eq!(
            power.wake(WakeReason::Cover),
            Some(Effect::Resume {
                generation: 1,
                reason: WakeReason::Cover
            })
        );
        power
            .begin(&[1, 2], 2, SleepReason::Cover, quiet())
            .unwrap();
        power.acknowledge(2, 1, true);
        assert_eq!(power.poll(3, quiet(), true), None);
        for app in [1, 2] {
            power.acknowledge(app, 2, true);
        }
        assert_eq!(
            power.poll(4, quiet(), true),
            Some(Effect::Enter { generation: 2 })
        );
        assert_eq!(power.poll(4, quiet(), true), None);
        power.wake(WakeReason::Usb);
        assert!(
            !power.entered(2),
            "wake must invalidate the pending entry decision"
        );
        assert_eq!(power.wake(WakeReason::Usb), None);
    }

    #[test]
    fn save_failure_timeout_and_connection_changes_resume_once() {
        for refused in [
            Refusal::Save,
            Refusal::Deadline,
            Refusal::Charging,
            Refusal::Usb,
        ] {
            let mut power = Power::default();
            power
                .begin(&[1], 10, SleepReason::PowerButton, quiet())
                .unwrap();
            let effect = match refused {
                Refusal::Save => power.acknowledge(1, 1, false),
                Refusal::Deadline => power.poll(10 + PREPARE_TIMEOUT_MILLIS, quiet(), false),
                Refusal::Charging => power.poll(
                    11,
                    Conditions {
                        charging: true,
                        ..quiet()
                    },
                    true,
                ),
                _ => power.poll(
                    11,
                    Conditions {
                        usb_attached: true,
                        ..quiet()
                    },
                    true,
                ),
            };
            assert_eq!(
                effect,
                Some(Effect::Resume {
                    generation: 1,
                    reason: WakeReason::Cancelled
                })
            );
            assert_eq!(power.last_refusal(), Some(refused));
            assert_eq!(power.wake(WakeReason::Scheduled), None);
            assert_eq!(power.state(), State::Awake);
        }
    }

    #[test]
    fn actual_worker_and_panel_completion_are_required_even_after_app_ack() {
        let mut power = Power::default();
        power.begin(&[1], 0, SleepReason::Idle, quiet()).unwrap();
        power.acknowledge(1, 1, true);
        assert_eq!(
            power.poll(
                1,
                Conditions {
                    tasks_idle: false,
                    ..quiet()
                },
                true
            ),
            None
        );
        assert_eq!(
            power.poll(
                2,
                Conditions {
                    panel_idle: false,
                    ..quiet()
                },
                true
            ),
            None
        );
        assert_eq!(
            power.poll(3, quiet(), false),
            Some(Effect::Handback { generation: 1 })
        );
        assert!(!power.entered(1));
        assert_eq!(power.wake(WakeReason::Scheduled), None);
    }

    #[test]
    fn without_a_choice_a_proven_reader_sleeps_in_place_and_an_untried_one_does_not() {
        let root = std::env::temp_dir().join(format!("kobo-sleep-default-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(sleep_in_place_chosen(&root, true));
        assert!(!sleep_in_place_chosen(&root, false));
        // Something that is neither word is no choice either.
        let file = root.join(SLEEP_IN_PLACE_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "onward\n").unwrap();
        assert_eq!(sleep_in_place_choice(&root), None);
        assert!(sleep_in_place_chosen(&root, true));
        assert!(!sleep_in_place_chosen(&root, false));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_explicit_choice_wins_over_the_readers_default_either_way() {
        let root = std::env::temp_dir().join(format!("kobo-sleep-choice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = root.join(SLEEP_IN_PLACE_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, " OFF\n").unwrap();
        assert!(!sleep_in_place_chosen(&root, true));
        std::fs::write(&file, "on\n").unwrap();
        assert!(sleep_in_place_chosen(&root, false));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_untouched_reader_sleeps_after_fifteen_minutes_unless_the_owner_chose_another_wait() {
        let root = std::env::temp_dir().join(format!("kobo-sleep-after-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(sleep_after(&root), std::time::Duration::from_secs(15 * 60));
        let file = root.join(SLEEP_AFTER_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, " 5\n").unwrap();
        assert_eq!(sleep_after(&root), std::time::Duration::from_secs(5 * 60));
        std::fs::write(&file, "60").unwrap();
        assert_eq!(sleep_after(&root), std::time::Duration::from_secs(60 * 60));
        // Nothing, a word, or a wait outside one minute to two hours is no
        // choice, so a bad file never keeps the reader awake for a day.
        for kept in ["", "soon", "0", "121", "-5", "1.5"] {
            std::fs::write(&file, kept).unwrap();
            assert_eq!(sleep_after(&root), SLEEP_AFTER_DEFAULT, "{kept:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_is_told_the_default_and_it_is_rewritten_only_when_it_changes() {
        let root = std::env::temp_dir().join(format!("kobo-sleep-told-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = root.join(SLEEP_IN_PLACE_DEFAULT_FILE);
        note_sleep_in_place_default(&root, true).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "on");
        let written = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        note_sleep_in_place_default(&root, true).unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            written
        );
        note_sleep_in_place_default(&root, false).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "off");
        // The default never stands in for the owner's own choice.
        assert!(!root.join(SLEEP_IN_PLACE_FILE).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_reader_that_says_it_is_discharging_with_no_cable_sleeps_in_place() {
        let on_battery =
            |status| may_sleep_in_place(true, false, false, status, Some(false), Some(false));
        assert_eq!(on_battery(Some("Discharging")), Ok(()));
        for status in [Some("Charging"), Some("Full"), Some("Not charging"), None] {
            assert_eq!(on_battery(status), Err(InPlace::NotOnBattery));
        }
        let discharging = Some("Discharging");
        assert_eq!(
            may_sleep_in_place(true, false, false, discharging, None, None),
            Err(InPlace::NotOnBattery)
        );
        assert_eq!(
            may_sleep_in_place(true, false, false, discharging, Some(false), Some(true)),
            Err(InPlace::NotOnBattery)
        );
        assert_eq!(
            may_sleep_in_place(false, false, false, discharging, Some(false), None),
            Err(InPlace::NotHere)
        );
        assert_eq!(
            may_sleep_in_place(true, true, false, discharging, Some(false), None),
            Err(InPlace::Spent)
        );
        assert_eq!(
            may_sleep_in_place(true, false, true, discharging, Some(false), None),
            Err(InPlace::Terminal)
        );
    }

    #[test]
    fn every_press_soon_after_a_wake_is_spent_on_waking_and_a_later_one_is_not() {
        let mut watch = WakeWatch::default();
        assert!(!watch.waking_press(10), "no wake, no waking press");
        watch.woke(1_000);
        assert!(watch.waking_press(1_300));
        assert_eq!(watch.due(1_400), None, "the owner is there");
        assert!(
            watch.waking_press(1_600),
            "a second press this soon is the same owner, still waking it"
        );
        assert!(
            !watch.waking_press(1_000 + WAKING_PRESS_MILLIS),
            "a press after that is the owner's own"
        );
        watch.woke(5_000);
        assert!(!watch.waking_press(5_000 + WAKING_PRESS_MILLIS));
    }

    #[test]
    fn a_press_after_the_cover_was_opened_still_belongs_to_the_wake() {
        let mut watch = WakeWatch::default();
        watch.woke(1_000);
        // The cover is seen before the press that came with it.
        watch.owner();
        assert_eq!(watch.due(1_100), None);
        assert!(watch.waking_press(1_200));
    }

    #[test]
    fn a_wake_nobody_follows_sleeps_again_and_too_many_give_up() {
        let mut watch = WakeWatch::default();
        let mut now = 0;
        for _ in 0..UNEXPECTED_WAKE_LIMIT {
            watch.woke(now);
            assert_eq!(watch.due(now + UNEXPECTED_WAKE_MILLIS - 1), None);
            assert_eq!(watch.due(now + UNEXPECTED_WAKE_MILLIS), Some(Again::Sleep));
            assert_eq!(
                watch.due(now + 2 * UNEXPECTED_WAKE_MILLIS),
                None,
                "asked once"
            );
            now += 100_000;
        }
        watch.woke(now);
        assert_eq!(watch.due(now + UNEXPECTED_WAKE_MILLIS), Some(Again::GiveUp));
    }

    #[test]
    fn an_owner_who_touches_the_reader_after_it_wakes_keeps_it_awake_and_resets_the_count() {
        let mut watch = WakeWatch::default();
        watch.woke(0);
        assert_eq!(watch.due(UNEXPECTED_WAKE_MILLIS), Some(Again::Sleep));
        watch.woke(100_000);
        watch.owner();
        assert_eq!(watch.due(100_000 + UNEXPECTED_WAKE_MILLIS), None);
        assert_eq!(watch.unexpected, 0);
    }

    #[test]
    fn waking_twice_never_resumes_the_same_attempt_twice() {
        let mut power = Power::default();
        power.begin(&[1], 0, SleepReason::Owner, quiet()).unwrap();
        power.acknowledge(1, 1, true);
        power.poll(1, quiet(), true);
        assert!(power.entered(1));
        assert_eq!(power.state(), State::Suspended);
        assert!(power.wake(WakeReason::Scheduled).is_some());
        assert_eq!(power.wake(WakeReason::PowerButton), None);
        assert_eq!(power.last_wake(), Some(WakeReason::Scheduled));
    }

    #[test]
    fn wifi_kept_on_for_the_owner_or_a_developer_wake_lock_rules_out_sleeping_in_place() {
        assert_eq!(kept_reachable("", ""), Ok(()));
        let kept = "[PowerOptions]\nAutoOffMinutes=0\n\n[DeveloperSettings]\nEnableDebugServices=true\nForceWifiOn=true\n";
        assert_eq!(kept_reachable(kept, ""), Err(InPlace::WifiKeptOn));
        assert_eq!(
            kept_reachable("[DeveloperSettings]\nForceWifiOn=false\n", ""),
            Ok(())
        );
        // The same key under another section is not the developer switch.
        assert_eq!(kept_reachable("[Other]\nForceWifiOn=true\n", ""), Ok(()));
        assert_eq!(
            kept_reachable("", "PowerManagerService kobo-sdk-dev\n"),
            Err(InPlace::KeptAwake)
        );
        assert_eq!(kept_reachable("", "kobo-sdk-devices\n"), Ok(()));
    }
}
