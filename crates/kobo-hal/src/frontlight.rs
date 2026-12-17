//! Front light brightness.
//!
//! Behind `device-write`, because unlike the battery this changes something the
//! owner can see. It is still among the mildest things the platform does: one
//! small integer into one sysfs file, held in a register on the light driver
//! and nowhere else. A reboot restores whatever the stock reader last set, and
//! so does `Frontlight::restore`, which is what the runtime calls when a
//! session ends.
//!
//! # Why the control is discovered rather than named
//!
//! The Clara BW publishes four backlight devices. Only one of them is the
//! control the owner thinks of as brightness:
//!
//! - `lm3630a_led` is the aggregate, `max_brightness` 100.
//! - `lm3630a_leda` and `lm3630a_ledb` are the two channels behind it, the cool
//!   and warm halves of ComfortLight, each `max_brightness` 255. Writing these
//!   individually sets a colour temperature as a side effect, which is not what
//!   an application asking for "brighter" means.
//! - `mxc_msp430.0` is a companion-chip control this device does not drive; it
//!   reads 0 and stays 0.
//!
//! Picking by name would be picking for one device. Instead the aggregate is
//! preferred where it exists and anything else is a fallback, and every path
//! is checked for the files it needs before it is used, a Kobo that names its
//! light something else still works, and one that publishes no light at all
//! reports [`None`] so the caller can refuse the capability rather than
//! pretending a write succeeded.
//!
//! # Why percentages
//!
//! Applications ask in percent and this scales to whatever the hardware counts
//! in. A device whose maximum is 255 and one whose maximum is 100 both take
//! `50` to mean half, so an application does not have to know which it is
//! talking to.
//!
//! # Why the top of the range is a special case
//!
//! The aggregate control is not one lamp but two, and alongside `brightness` it
//! publishes `color`, which is the balance between them. Measured on a Clara BW,
//! writing the aggregate with the balance at either end lights one bank and
//! leaves the other dark:
//!
//! | `color` | bank A | bank B |
//! | ------- | ------ | ------ |
//! | 0       | 0x00   | 0xfe   |
//! | 5       | 0xe2   | 0xe4   |
//! | 10      | 0xfb   | 0x00   |
//!
//! The stock reader sits at one end, so its own maximum is half the light the
//! panel can make -- and the half it uses is the bank wired for the lower
//! full-scale current. That is fine for reading, where the balance is a
//! preference about warmth and the brightness on offer is plenty. It is not
//! fine for an application asking for the top of the range, which is asking for
//! as much light as this device has: a beacon meant to be read across a room
//! has nothing else to spend.
//!
//! So `100` means every bank, and anything below it leaves the balance the
//! owner chose alone. The seam is at the top of the scale because that is the
//! only point where the two readings of "brighter" disagree, and it is the
//! point where the honest answer is light rather than warmth. The balance is
//! remembered and put back by [`Frontlight::restore`] exactly as the brightness
//! is, so a session that ends leaves nothing moved.
//!
//! # Why a warmth that was asked for ends the special case
//!
//! The balance between the banks is the warmth of the light, and on a reader
//! whose profile says which end is the warm one it can be set in its own
//! right, with [`Frontlight::set_warmth`]. Somebody who has done that has
//! said where they want the balance, and a brightness that then moved it,
//! at the top of the range or on the way back down, would be undoing a
//! choice to honour a guess. So from the first warmth that is set until the
//! session ends, brightness leaves the balance exactly where it was put.
//! Until then nothing changes: the top of the range still lights every bank.
//! [`Frontlight::restore`] puts back the balance the session found either
//! way, never the one that was chosen during it.
//!
//! # Why the i.MX readers are different
//!
//! Everything above was measured on the `MediaTek` readers. The i.MX6 readers
//! (the Clara HD, Libra H2O and Libra 2 among them) publish the same names
//! with different meanings. Their brightness is driven through
//! `mxc_msp430.0`, and on them `lm3630a_led/color` is the warmth itself, on a
//! scale that runs the other way. Preferring the aggregate there would set
//! the wrong control, and moving its balance would change the owner's warmth.
//! So on i.MX the brightness control is `mxc_msp430.0` whenever it exists,
//! and the warmth is never written: there is no profile yet that says how to
//! drive it, and leaving it alone is the one choice that cannot be wrong.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

mod recovery;
mod warmth;

pub use warmth::WarmthReading;

/// Where Linux publishes backlight controls.
const BACKLIGHTS: &str = "/sys/class/backlight";

/// The aggregate control, preferred when the device publishes one.
///
/// Named as a preference and never as a requirement: if it is absent, any other
/// usable control is taken instead.
const PREFERRED: &str = "lm3630a_led";

/// The brightness control on the i.MX6 readers.
const IMX_PREFERRED: &str = "mxc_msp430.0";

pub use kobo_profile::{LightLayout, Warmth};

/// The control a layout prefers for brightness.
const fn preferred(layout: LightLayout) -> &'static str {
    match layout {
        LightLayout::Aggregate => PREFERRED,
        LightLayout::Imx => IMX_PREFERRED,
    }
}

/// Whether a layout lets the balance between banks be moved to light both.
const fn drives_balance(layout: LightLayout) -> bool {
    matches!(layout, LightLayout::Aggregate)
}

/// A front light that can be read and set.
///
/// Holds the reading taken when it was opened so that whatever the session does
/// can be undone exactly, rather than by guessing at a sensible default. A
/// runtime that restored "20 percent" would be leaving the owner's reader
/// changed by having run us, which is the one thing this project does not do.
#[derive(Clone, Debug)]
pub struct Frontlight {
    control: PathBuf,
    maximum: u32,
    original: u8,
    original_raw: u32,
    /// The balance between the banks, on a control that publishes one.
    ///
    /// [`None`] on a light with a single bank, and on any device that does not
    /// publish the file, which is why nothing here requires it.
    balance: Option<Balance>,
    /// The balance last asked for as a warmth, if one has been this session.
    ///
    /// Shared between clones, because a clone is another handle on the same
    /// lamp: a warmth set through one must stop a brightness set through
    /// another from moving the balance. What the session found is kept apart
    /// in `balance` and is never touched by this.
    chosen_warmth: Arc<Mutex<Option<u32>>>,
}

/// The balance between the two banks of a light that has two.
#[derive(Clone, Copy, Debug)]
struct Balance {
    /// The end of the scale. The banks are lit together in the middle of it.
    maximum: u32,
    /// What the owner had it at, which is what gets put back.
    original: u32,
}

impl Balance {
    /// The setting that lights both banks at once.
    ///
    /// The middle rather than either end: the ends are where the light is
    /// entirely one bank, and the whole point of asking is to have both.
    const fn even(self) -> u32 {
        self.maximum / 2
    }
}

impl Frontlight {
    /// Opens the device's front light, or returns `None` when it has none.
    ///
    /// Uses the aggregate layout every measured reader was tested with. A
    /// caller that knows the reader's profile uses [`Self::open_for`].
    #[must_use]
    pub fn open() -> Option<Self> {
        Self::open_in(Path::new(BACKLIGHTS))
    }

    /// Opens the front light the way `profile` says it is wired.
    #[must_use]
    pub fn open_for(profile: &kobo_profile::DeviceProfile) -> Option<Self> {
        Self::open_in_layout(Path::new(BACKLIGHTS), profile.front_light)
    }

    /// The same, against an arbitrary root, so the discovery and the scaling are
    /// testable on a machine with no front light.
    #[must_use]
    pub fn open_in(backlights: &Path) -> Option<Self> {
        Self::open_in_layout(backlights, LightLayout::Aggregate)
    }

    /// The same, for a reader wired the given way.
    #[must_use]
    pub fn open_in_layout(backlights: &Path, layout: LightLayout) -> Option<Self> {
        let control = find_control(backlights, layout)?;
        let maximum = read_number(&control.join("max_brightness"))?;
        if maximum == 0 {
            return None;
        }
        let raw = read_number(&control.join("brightness"))?;
        if raw > maximum {
            return None;
        }
        let original = to_percent(raw, maximum);
        // Two or more, because a scale of 0 and 1 is two ends and no middle:
        // there is no setting on it that lights both banks, so moving it would
        // change the warmth and buy no light for it.
        //
        // Only where the layout says the balance is ours to move. On i.MX the
        // same file is the owner's warmth, so it is not even read.
        let balance = read_number(&control.join("max_color"))
            .filter(|maximum| drives_balance(layout) && *maximum >= 2)
            .and_then(|maximum| {
                Some(Balance {
                    maximum,
                    original: read_number(&control.join("color"))?,
                })
            });
        if balance.is_some_and(|balance| balance.original > balance.maximum) {
            return None;
        }
        Some(Self {
            control,
            maximum,
            original,
            original_raw: raw,
            balance,
            chosen_warmth: Arc::default(),
        })
    }

    /// What the light is set to now, 0 to 100.
    ///
    /// Read back from the hardware rather than remembered, because the stock
    /// reader is still running and may have changed it underneath us.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        let raw = read_number(&self.control.join("brightness"))?;
        Some(to_percent(raw, self.maximum))
    }

    /// What the light was set to before this process touched it.
    #[must_use]
    pub const fn original(&self) -> u8 {
        self.original
    }

    /// Sets the light, clamping to the range the hardware accepts.
    ///
    /// Returns what was actually set, which is not always what was asked for:
    /// a control counting to 100 cannot distinguish requests that scale to the
    /// same integer, and an application that redraws a slider from the returned
    /// value stays honest about it.
    ///
    /// At the top of the range every bank is lit; below it the owner's balance
    /// between them is left alone. The balance is written on every call rather
    /// than only on the way past 100, so that stepping back down from the top
    /// hands the warmth back straight away instead of at the end of the
    /// session.
    ///
    /// None of that applies once a warmth has been set with
    /// [`Self::set_warmth`]. From then on the balance is where somebody put
    /// it, and this writes the level and nothing else.
    ///
    /// # Errors
    ///
    /// When the control cannot be written, which on this device means the file
    /// vanished or the process is not root.
    pub fn set(&self, percent: u8) -> io::Result<u8> {
        let percent = percent.min(100);
        // Held across both writes, so a warmth set from another handle lands
        // wholly before this or wholly after it, never between the two.
        let chosen = self.chosen_warmth();
        if let (Some(balance), None) = (self.balance, *chosen) {
            self.balance(if percent == 100 {
                balance.even()
            } else {
                balance.original
            })?;
        }
        self.brightness(percent)
    }

    /// The warmth this session was asked for, behind the lock that keeps a
    /// brightness and a warmth from being written across each other.
    ///
    /// A handle that panicked while holding it left a plain number behind,
    /// which is as good as it was, so the lock is taken regardless.
    fn chosen_warmth(&self) -> MutexGuard<'_, Option<u32>> {
        self.chosen_warmth
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the balance between the banks.
    ///
    /// Before the brightness when both are being written, so the panel
    /// changes once, to the level on the split it was asked for, and not to
    /// the level on the old split first.
    fn balance(&self, colour: u32) -> io::Result<()> {
        fs::write(self.control.join("color"), format!("{colour}\n"))
    }

    /// Writes the level, and reports what the hardware could make of it.
    fn brightness(&self, percent: u8) -> io::Result<u8> {
        let raw = to_raw(percent, self.maximum);
        fs::write(self.control.join("brightness"), format!("{raw}\n"))?;
        Ok(to_percent(raw, self.maximum))
    }

    /// Puts the light back to where it was found, balance included.
    ///
    /// Not [`Self::set`] with the original level, because an owner who had the
    /// light at the top of its range would have that read as a request for
    /// every bank and get their warmth changed by the very call meant to undo
    /// us.
    ///
    /// A warmth that was set during the session is forgotten once everything
    /// is back, so a handle that outlives the restore behaves as one that was
    /// just opened.
    ///
    /// # Errors
    ///
    /// As [`Self::set`].
    pub fn restore(&self) -> io::Result<u8> {
        let mut chosen = self.chosen_warmth();
        if read_number(&self.control.join("max_brightness")) != Some(self.maximum) {
            return Err(io::Error::other("front light range changed since capture"));
        }
        let balance_result = if let Some(balance) = self.balance {
            if read_number(&self.control.join("max_color")) == Some(balance.maximum) {
                self.balance(balance.original).and_then(|()| {
                    if read_number(&self.control.join("color")) == Some(balance.original) {
                        Ok(())
                    } else {
                        Err(io::Error::other("front light warmth was not restored"))
                    }
                })
            } else {
                Err(io::Error::other(
                    "front light warmth range changed since capture",
                ))
            }
        } else {
            Ok(())
        };
        // Try brightness even when warmth failed. Do not make the owner keep
        // an app's bright setting merely because one control disappeared.
        let brightness_result = fs::write(
            self.control.join("brightness"),
            format!("{}\n", self.original_raw),
        )
        .and_then(|()| {
            if read_number(&self.control.join("brightness")) == Some(self.original_raw) {
                Ok(self.original)
            } else {
                Err(io::Error::other("front light brightness was not restored"))
            }
        });
        balance_result?;
        let restored = brightness_result?;
        *chosen = None;
        Ok(restored)
    }
}

/// The best usable control under a backlight directory.
///
/// "Usable" means it publishes both of the files this module needs; a directory
/// that publishes only one is skipped rather than opened and failed on later.
/// Candidates are sorted so that a device with several equally usable controls
/// yields the same one on every call.
fn find_control(backlights: &Path, layout: LightLayout) -> Option<PathBuf> {
    let mut candidates = fs::read_dir(backlights)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("brightness").is_file() && path.join("max_brightness").is_file())
        .collect::<Vec<_>>();
    candidates.sort();
    let preferred = candidates
        .iter()
        .position(|path| {
            path.file_name()
                .is_some_and(|name| name == preferred(layout))
        })
        .or_else(|| {
            candidates
                .iter()
                .position(|path| path.file_name().is_some_and(|name| name == PREFERRED))
        });
    match preferred {
        Some(at) => Some(candidates.swap_remove(at)),
        None => candidates.into_iter().next(),
    }
}

/// A non-negative integer from a sysfs file, or `None` when it is missing or is
/// not one.
fn read_number(path: &Path) -> Option<u32> {
    let mut value = String::new();
    fs::File::open(path)
        .ok()?
        .take(33)
        .read_to_string(&mut value)
        .ok()?;
    (value.len() <= 32)
        .then(|| value.trim().parse().ok())
        .flatten()
}

/// Scales a hardware reading to a percentage, rounding to nearest.
///
/// Rounding rather than truncating so that the maximum reads as 100 and not as
/// 99, and so that setting a value and reading it back agrees with itself.
fn to_percent(raw: u32, maximum: u32) -> u8 {
    if maximum == 0 {
        return 0;
    }
    let scaled = (u64::from(raw.min(maximum)) * 100 + u64::from(maximum) / 2) / u64::from(maximum);
    u8::try_from(scaled).unwrap_or(100)
}

/// Scales a percentage to a hardware value, rounding to nearest.
fn to_raw(percent: u8, maximum: u32) -> u32 {
    let percent = u64::from(percent.min(100));
    let scaled = (percent * u64::from(maximum) + 50) / 100;
    u32::try_from(scaled).unwrap_or(maximum).min(maximum)
}

#[cfg(test)]
mod tests {
    use super::{find_control, to_percent, to_raw, Frontlight};
    use std::fs;
    use std::path::Path;

    /// Builds a backlight directory the way the kernel publishes one.
    pub(super) fn control(root: &Path, name: &str, brightness: &str, maximum: &str) {
        let dir = root.join(name);
        fs::create_dir_all(&dir).expect("create");
        fs::write(dir.join("brightness"), brightness).expect("write");
        fs::write(dir.join("max_brightness"), maximum).expect("write");
    }

    /// Adds the balance between the banks, which only a two bank light has.
    pub(super) fn banks(root: &Path, name: &str, colour: &str, maximum: &str) {
        let dir = root.join(name);
        fs::write(dir.join("color"), colour).expect("write");
        fs::write(dir.join("max_color"), maximum).expect("write");
    }

    /// What the balance file says now.
    fn colour(root: &Path, name: &str) -> String {
        fs::read_to_string(root.join(name).join("color"))
            .expect("read")
            .trim()
            .to_owned()
    }

    pub(super) fn scratch(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("kobo-frontlight-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create");
        path
    }

    #[test]
    fn restoration_keeps_the_exact_driver_value_instead_of_a_rounded_percentage() {
        let root = scratch("raw-restore");
        for raw in [1, 2, 128, 254] {
            control(&root, "light", &raw.to_string(), "255");
            let light = Frontlight::open_in(&root).unwrap();
            light.set(90).unwrap();
            light.restore().unwrap();
            assert_eq!(
                super::read_number(&root.join("light/brightness")),
                Some(raw)
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn warmth_failure_still_attempts_brightness_and_changed_ranges_refuse() {
        let root = scratch("restore-failure");
        control(&root, "light", "1", "255");
        banks(&root, "light", "3", "10");
        let light = Frontlight::open_in(&root).unwrap();
        light.set(80).unwrap();
        fs::remove_file(root.join("light/color")).unwrap();
        fs::create_dir(root.join("light/color")).unwrap();
        assert!(light.restore().is_err());
        assert_eq!(super::read_number(&root.join("light/brightness")), Some(1));
        fs::write(root.join("light/max_brightness"), "100").unwrap();
        fs::write(root.join("light/brightness"), "30").unwrap();
        assert!(light.restore().is_err());
        assert_eq!(super::read_number(&root.join("light/brightness")), Some(30));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_aggregate_control_is_preferred_over_the_channels_behind_it() {
        // The Clara BW publishes all four of these. Writing a channel sets a
        // colour temperature as a side effect, which is not what an application
        // asking for "brighter" means.
        let root = scratch("aggregate");
        control(&root, "lm3630a_leda", "99", "255");
        control(&root, "lm3630a_ledb", "70", "255");
        control(&root, "lm3630a_led", "7", "100");
        control(&root, "mxc_msp430.0", "0", "100");
        let found = find_control(&root, super::LightLayout::Aggregate).expect("a control");
        assert_eq!(found.file_name().expect("name"), "lm3630a_led");
    }

    #[test]
    fn a_device_that_names_its_light_something_else_still_works() {
        // Never map unknown hardware onto a known name: a Kobo that calls its
        // light anything at all is better served by a control that works than
        // by a refusal.
        let root = scratch("unnamed");
        control(&root, "some_other_led", "50", "100");
        let found = find_control(&root, super::LightLayout::Aggregate).expect("a control");
        assert_eq!(found.file_name().expect("name"), "some_other_led");
    }

    #[test]
    fn a_control_missing_the_files_it_needs_is_not_offered() {
        let root = scratch("partial");
        fs::create_dir_all(root.join("broken")).expect("create");
        fs::write(root.join("broken").join("brightness"), "5").expect("write");
        assert!(find_control(&root, super::LightLayout::Aggregate).is_none());
    }

    #[test]
    fn a_device_with_no_light_at_all_reports_one_rather_than_inventing_it() {
        // The caller refuses the capability. An application told that it set
        // the brightness when nothing happened is worse off than one told no.
        let root = scratch("none");
        assert!(Frontlight::open_in(&root).is_none());
    }

    #[test]
    fn halfway_means_halfway_whatever_the_hardware_counts_in() {
        // The whole reason applications speak in percent: 50 is half on a
        // control that stops at 100 and on one that stops at 255.
        assert_eq!(to_raw(50, 100), 50);
        assert_eq!(to_raw(50, 255), 128);
        assert_eq!(to_percent(128, 255), 50);
        assert_eq!(to_percent(50, 100), 50);
    }

    #[test]
    fn the_top_of_the_range_reads_as_full_rather_than_as_ninety_nine() {
        // Truncating division gets this wrong, and a slider that cannot reach
        // its own end looks broken.
        assert_eq!(to_percent(255, 255), 100);
        assert_eq!(to_raw(100, 255), 255);
        assert_eq!(to_percent(0, 255), 0);
    }

    #[test]
    fn a_request_past_the_end_is_clamped_rather_than_wrapped() {
        assert_eq!(to_raw(u8::MAX, 100), 100);
        assert_eq!(to_percent(4000, 255), 100);
    }

    /// The stock reader sits at one end of the balance, where the light is one
    /// bank and the other is dark. That is half the light the panel can make,
    /// and an application asking for the top of the range is asking for all of
    /// it.
    #[test]
    fn asking_for_the_top_of_the_range_lights_every_bank_the_panel_has() {
        let root = scratch("banks");
        control(&root, "lm3630a_led", "17", "100");
        banks(&root, "lm3630a_led", "10", "10");
        let light = Frontlight::open_in(&root).expect("a light");
        light.set(100).expect("set");
        assert_eq!(colour(&root, "lm3630a_led"), "5");
    }

    /// Warmth is the owner's preference and brightness is not a request to
    /// change it. Only the very top of the scale, where the two readings of
    /// "brighter" disagree, is answered with light instead.
    #[test]
    fn a_level_short_of_the_top_leaves_the_balance_the_owner_chose_alone() {
        let root = scratch("balance-kept");
        control(&root, "lm3630a_led", "17", "100");
        banks(&root, "lm3630a_led", "10", "10");
        let light = Frontlight::open_in(&root).expect("a light");
        light.set(99).expect("set");
        assert_eq!(colour(&root, "lm3630a_led"), "10");
    }

    /// Stepping back down from the top hands the warmth back there and then,
    /// rather than leaving the light changed until the session happens to end.
    #[test]
    fn coming_down_from_the_top_gives_the_warmth_straight_back() {
        let root = scratch("balance-returned");
        control(&root, "lm3630a_led", "17", "100");
        banks(&root, "lm3630a_led", "10", "10");
        let light = Frontlight::open_in(&root).expect("a light");
        light.set(100).expect("set");
        light.set(40).expect("set");
        assert_eq!(colour(&root, "lm3630a_led"), "10");
    }

    /// An owner who already had the light at its maximum would otherwise have
    /// the call that undoes us read as a request for every bank, and get their
    /// warmth changed by the restore itself.
    #[test]
    fn a_light_found_at_the_top_is_still_restored_to_the_warmth_it_had() {
        let root = scratch("balance-restore");
        control(&root, "lm3630a_led", "100", "100");
        banks(&root, "lm3630a_led", "10", "10");
        let light = Frontlight::open_in(&root).expect("a light");
        light.set(100).expect("set");
        light.restore().expect("restore");
        assert_eq!(colour(&root, "lm3630a_led"), "10");
        assert_eq!(light.percent(), Some(100));
    }

    /// A scale of 0 and 1 is two ends and no middle, so there is no setting on
    /// it that lights both banks and nothing to be gained by moving it.
    #[test]
    fn a_balance_with_no_middle_to_sit_in_is_left_where_it_is() {
        let root = scratch("no-middle");
        control(&root, "lm3630a_led", "17", "100");
        banks(&root, "lm3630a_led", "1", "1");
        let light = Frontlight::open_in(&root).expect("a light");
        light.set(100).expect("set");
        assert_eq!(colour(&root, "lm3630a_led"), "1");
    }

    /// Nothing here may require the file: a light with one bank does not
    /// publish it, and a device that publishes neither still has to work.
    #[test]
    fn a_light_with_a_single_bank_is_set_the_way_it_always_was() {
        let root = scratch("one-bank");
        control(&root, "lm3630a_led", "17", "100");
        let light = Frontlight::open_in(&root).expect("a light");
        assert_eq!(light.set(100).expect("set"), 100);
        assert_eq!(light.percent(), Some(100));
        light.restore().expect("restore");
        assert_eq!(light.percent(), Some(17));
    }

    #[test]
    fn what_the_light_was_found_at_is_kept_so_it_can_be_put_back_exactly() {
        // Restoring a "sensible default" would leave the owner's reader changed
        // by having run us.
        let root = scratch("restore");
        control(&root, "lm3630a_led", "7", "100");
        let light = Frontlight::open_in(&root).expect("a light");
        assert_eq!(light.original(), 7);
        light.set(80).expect("set");
        assert_eq!(light.percent(), Some(80));
        light.restore().expect("restore");
        assert_eq!(light.percent(), Some(7));
    }
    /// The four controls an i.MX6SLL reader publishes, with the warmth near
    /// one end of its scale.
    fn imx_lights(root: &Path) {
        control(root, "lm3630a_leda", "99", "255");
        control(root, "lm3630a_ledb", "70", "255");
        control(root, "lm3630a_led", "30", "100");
        banks(root, "lm3630a_led", "8", "10");
        control(root, "mxc_msp430.0", "42", "100");
    }

    /// Preserve the established controls. The Forma candidate must leave the
    /// balance alone even when the owner turns brightness all the way up.
    #[test]
    fn profiles_pick_the_expected_brightness_and_balance_controls() {
        let root = scratch("measured-unchanged");
        imx_lights(&root);
        let before = find_control(&root, super::LightLayout::Aggregate).expect("a control");
        assert_eq!(before.file_name().expect("name"), "lm3630a_led");
        for profile in kobo_profile::SUPPORTED_PROFILES {
            if profile.id == kobo_profile::FORMA_377.id {
                let light = Frontlight::open_in_layout(&root, profile.front_light).expect("Forma");
                light.set(100).expect("set");
                assert_eq!(colour(&root, "lm3630a_led"), "8");
                light.restore().expect("restore");
                assert_eq!(light.original(), 42);
                continue;
            }
            assert_eq!(
                find_control(&root, profile.front_light).as_ref(),
                Some(&before),
                "{}",
                profile.id
            );
            let light = Frontlight::open_in_layout(&root, profile.front_light).expect("a light");
            light.set(100).expect("set");
            assert_eq!(colour(&root, "lm3630a_led"), "5", "{}", profile.id);
            light.restore().expect("restore");
            assert_eq!(colour(&root, "lm3630a_led"), "8", "{}", profile.id);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_imx_reader_takes_its_brightness_from_the_msp430_control() {
        let root = scratch("imx-control");
        imx_lights(&root);
        let found = find_control(&root, super::LightLayout::Imx).expect("a control");
        assert_eq!(found.file_name().expect("name"), "mxc_msp430.0");
        let light = Frontlight::open_in_layout(&root, super::LightLayout::Imx).expect("a light");
        assert_eq!(light.original(), 42);
        light.set(80).expect("set");
        assert_eq!(
            super::read_number(&root.join("mxc_msp430.0/brightness")),
            Some(80)
        );
        assert_eq!(
            super::read_number(&root.join("lm3630a_led/brightness")),
            Some(30)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_imx_reader_never_has_its_warmth_moved_even_at_the_top_or_on_restore() {
        let root = scratch("imx-warmth");
        imx_lights(&root);
        // Without the msp430 control the aggregate is the fallback, and its
        // balance is the warmth on these readers, so it must stay put.
        fs::remove_dir_all(root.join("mxc_msp430.0")).unwrap();
        let light = Frontlight::open_in_layout(&root, super::LightLayout::Imx).expect("a light");
        light.set(100).expect("set");
        assert_eq!(colour(&root, "lm3630a_led"), "8");
        light.restore().expect("restore");
        assert_eq!(colour(&root, "lm3630a_led"), "8");
        assert_eq!(
            super::read_number(&root.join("lm3630a_led/brightness")),
            Some(30)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_imx_reader_gets_back_the_brightness_it_had_when_the_session_ends() {
        let root = scratch("imx-restore");
        imx_lights(&root);
        let light = Frontlight::open_in_layout(&root, super::LightLayout::Imx).expect("a light");
        light.set(5).expect("set");
        light.restore().expect("restore");
        assert_eq!(
            super::read_number(&root.join("mxc_msp430.0/brightness")),
            Some(42)
        );
        assert_eq!(colour(&root, "lm3630a_led"), "8");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_mediatek_reader_still_prefers_the_aggregate_over_the_msp430_control() {
        let root = scratch("mediatek-unchanged");
        imx_lights(&root);
        let found = find_control(&root, super::LightLayout::Aggregate).expect("a control");
        assert_eq!(found.file_name().expect("name"), "lm3630a_led");
        fs::remove_dir_all(root).unwrap();
    }
}
