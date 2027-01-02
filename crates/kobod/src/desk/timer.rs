//! Shared schedule for a resting reader and the hardware wake alarm.
//! We never replace another application’s alarm. Wakeups are one-shot.
use kobo_ui::{SleepMoment, SleepScene};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Resolve the offset at the boundary as well as at bedtime. A spring or
/// autumn change between them can move local midnight by an hour.
#[must_use]
pub fn deadline(
    scene: SleepScene,
    now: SleepMoment,
    desk: bool,
    zone: Option<&str>,
) -> Option<i64> {
    let target = scene.next_refresh(now, desk)?;
    let Some(rule) = zone else {
        return Some(target);
    };
    let offset = kobo_policy::zones::offset_at(rule, target)?;
    let adjusted = target + i64::from(now.offset_minutes - offset) * 60;
    if adjusted > now.unix && kobo_policy::zones::offset_at(rule, adjusted) == Some(offset) {
        Some(adjusted)
    } else {
        Some(target)
    }
}

pub struct Alarm {
    file: PathBuf,
    armed: i64,
    pub due: i64,
}
impl Alarm {
    /// Use the RTC's own epoch for the kernel and the system clock for
    /// calendar decisions. The two need not agree after an NTP correction.
    #[must_use]
    pub fn arm(rtc: &Path, now: i64, due: i64) -> Option<Self> {
        let file = rtc.join("wakealarm");
        let delay = due.checked_sub(now)?;
        if !(1..=93_600).contains(&delay) || !fs::read_to_string(&file).ok()?.trim().is_empty() {
            return None;
        }
        let epoch = fs::read_to_string(rtc.join("since_epoch"))
            .ok()?
            .trim()
            .parse::<i64>()
            .ok()?;
        let armed = epoch.checked_add(delay)?;
        fs::write(&file, armed.to_string()).ok()?;
        let alarm = Self { file, armed, due };
        (alarm.value() == Some(armed)).then_some(alarm)
    }
    fn value(&self) -> Option<i64> {
        fs::read_to_string(&self.file).ok()?.trim().parse().ok()
    }
    #[must_use]
    pub fn fired(&self, now: i64) -> bool {
        now >= self.due - 1
            && now <= self.due + 90
            && fs::read_to_string(&self.file).is_ok_and(|s| s.trim().is_empty())
    }
}
impl Drop for Alarm {
    fn drop(&mut self) {
        if self.value() == Some(self.armed) {
            let _ = fs::write(&self.file, "0");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_advances_at_local_midnight_even_when_the_year_changes() {
        let mut at = SleepMoment {
            unix: 1_798_741_799,
            offset_minutes: 330,
            time_format: kobo_ui::TimeFormat::Hours24,
        };
        assert_eq!(at.date(), "2026-12-31");
        let scene = SleepScene::MoonsPaper;
        let next = deadline(scene, at, false, None).unwrap();
        assert_eq!(next - at.unix, 1);
        at.unix = next;
        assert_eq!(at.date(), "2027-01-01");
        at.unix += 3 * 86400 + 3600;
        assert_eq!(at.date(), "2027-01-04");
        assert_eq!(deadline(scene, at, true, None), Some(next + 4 * 86400));
    }
    #[test]
    fn a_spring_day_is_twenty_three_hours() {
        let at = SleepMoment {
            unix: 1_772_946_000,
            offset_minutes: -300,
            time_format: kobo_ui::TimeFormat::Hours24,
        };
        assert_eq!(at.date(), "2026-03-08");
        let zone = kobo_policy::zones::find("America/New_York").unwrap();
        assert_eq!(
            deadline(SleepScene::MoonsNight, at, false, Some(zone.rule)),
            Some(at.unix + 23 * 3600)
        );
    }
    #[test]
    fn leave_foreign_alarms_alone_and_release_our_own() {
        let root = std::env::temp_dir().join(format!("desk-rtc-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("since_epoch"), "1000").unwrap();
        let file = root.join("wakealarm");
        fs::write(&file, "2000").unwrap();
        assert!(Alarm::arm(&root, 100, 200).is_none());
        assert_eq!(fs::read_to_string(&file).unwrap(), "2000");
        fs::write(&file, "").unwrap();
        let alarm = Alarm::arm(&root, 100, 200).unwrap();
        assert_eq!(alarm.value(), Some(1100));
        assert!(!alarm.fired(105));
        fs::write(&file, "").unwrap();
        assert!(alarm.fired(200));
        fs::write(&file, "3000").unwrap();
        drop(alarm);
        assert_eq!(fs::read_to_string(&file).unwrap(), "3000");
        fs::write(&file, "").unwrap();
        drop(Alarm::arm(&root, 100, 200).unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "0");
        fs::remove_dir_all(root).unwrap();
    }
}
