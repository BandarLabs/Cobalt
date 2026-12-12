//! What the monitor shows, and how it is ordered and worded.
//!
//! Kept apart from the screens so that sorting, rounding and units can be
//! tested without a reader.

use kobo_sdk::{ProcessEntry, SystemSnapshot};

/// The column the process list is ordered by.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sort {
    Cpu,
    Memory,
    Pid,
    Name,
}

impl Sort {
    pub const ALL: [Self; 4] = [Self::Cpu, Self::Memory, Self::Pid, Self::Name];

    pub fn action(self) -> &'static str {
        match self {
            Self::Cpu => "sort-cpu",
            Self::Memory => "sort-memory",
            Self::Pid => "sort-pid",
            Self::Name => "sort-name",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Pid => "PID",
            Self::Name => "Name",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|sort| *sort == self).unwrap_or(0)
    }

    /// Whether the first tap on this column puts the biggest first. Numbers
    /// that matter are the large ones; names and ids start at the small end.
    pub fn starts_descending(self) -> bool {
        matches!(self, Self::Cpu | Self::Memory)
    }

    /// The words under the sort control, so the direction is never a guess.
    pub fn describe(self, descending: bool) -> &'static str {
        match (self, descending) {
            (Self::Cpu, true) => "Busiest first",
            (Self::Cpu, false) => "Idlest first",
            (Self::Memory, true) => "Largest first",
            (Self::Memory, false) => "Smallest first",
            (Self::Pid, true) => "Newest first",
            (Self::Pid, false) => "Oldest first",
            (Self::Name, true) => "Z to A",
            (Self::Name, false) => "A to Z",
        }
    }
}

/// Orders `processes` by `sort`. Ties fall through to the next most useful
/// column and finally the id, so a row never jumps between two readings that
/// measured the same.
pub fn sort_processes(processes: &mut [ProcessEntry], sort: Sort, descending: bool) {
    processes.sort_by(|a, b| {
        let primary = match sort {
            Sort::Cpu => a.cpu_permille.cmp(&b.cpu_permille),
            Sort::Memory => a.rss_kib.cmp(&b.rss_kib),
            Sort::Pid => a.pid.cmp(&b.pid),
            Sort::Name => a
                .name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name)),
        };
        let primary = if descending {
            primary.reverse()
        } else {
            primary
        };
        primary
            .then_with(|| b.cpu_permille.cmp(&a.cpu_permille))
            .then_with(|| b.rss_kib.cmp(&a.rss_kib))
            .then_with(|| a.pid.cmp(&b.pid))
    });
}

/// Thousandths of a core as a percentage with one decimal: `1234` is
/// `123.4%`. A process may exceed 100% when it uses more than one core, as
/// it does in every activity monitor.
pub fn percent_of_core(permille: u16) -> String {
    format!("{}.{}%", permille / 10, permille % 10)
}

/// Whole percent, for a bar that cannot show a decimal.
pub fn whole_percent(permille: u16) -> u8 {
    u8::try_from((u32::from(permille) + 5) / 10)
        .unwrap_or(100)
        .min(100)
}

/// A size in kibibytes in the largest unit that keeps it above one, with
/// one decimal from megabytes up.
pub fn size(kib: u32) -> String {
    const MIB: u32 = 1024;
    const GIB: u32 = 1024 * 1024;
    if kib < MIB {
        format!("{kib} KB")
    } else if kib < GIB {
        format!("{:.1} MB", f64::from(kib) / f64::from(MIB))
    } else {
        format!("{:.1} GB", f64::from(kib) / f64::from(GIB))
    }
}

/// How long the reader has been up: `4 min`, `1 h 23 min`, `2 d 3 h`.
pub fn uptime(seconds: u32) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    if days > 0 {
        format!("{days} d {} h", hours % 24)
    } else if hours > 0 {
        format!("{hours} h {} min", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes} min")
    } else {
        format!("{seconds} s")
    }
}

/// The load average as the kernel prints it: `0.48`.
pub fn load(centi: u16) -> String {
    format!("{}.{:02}", centi / 100, centi % 100)
}

/// A process state letter, in words an owner can read.
pub fn state_word(state: u8) -> &'static str {
    match state {
        b'R' => "running",
        b'S' => "sleeping",
        b'D' => "waiting",
        b'Z' => "finished",
        b'T' | b't' => "stopped",
        _ => "other",
    }
}

/// Memory in use as a whole percent of the total, `0` when the total is
/// unknown.
pub fn memory_used_percent(snapshot: &SystemSnapshot) -> u8 {
    if snapshot.mem_total_kib == 0 {
        return 0;
    }
    let used =
        u64::from(snapshot.mem_total_kib - snapshot.mem_available_kib.min(snapshot.mem_total_kib));
    u8::try_from(used * 100 / u64::from(snapshot.mem_total_kib)).unwrap_or(100)
}

/// Memory in use, in kibibytes.
pub fn memory_used_kib(snapshot: &SystemSnapshot) -> u32 {
    snapshot.mem_total_kib - snapshot.mem_available_kib.min(snapshot.mem_total_kib)
}

/// How many pages `total` rows make at `per_page`, at least one.
pub fn page_count(total: usize, per_page: usize) -> usize {
    total.div_ceil(per_page).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: u32, name: &str, cpu: u16, rss: u32) -> ProcessEntry {
        ProcessEntry {
            pid,
            name: name.to_owned(),
            state: b'S',
            threads: 1,
            cpu_permille: cpu,
            rss_kib: rss,
        }
    }

    fn pids(list: &[ProcessEntry]) -> Vec<u32> {
        list.iter().map(|p| p.pid).collect()
    }

    #[test]
    fn sorts_by_each_column_in_both_directions() {
        let mut list = vec![
            entry(3, "beta", 100, 900),
            entry(1, "Alpha", 900, 100),
            entry(2, "gamma", 500, 500),
        ];
        sort_processes(&mut list, Sort::Cpu, true);
        assert_eq!(pids(&list), [1, 2, 3]);
        sort_processes(&mut list, Sort::Cpu, false);
        assert_eq!(pids(&list), [3, 2, 1]);
        sort_processes(&mut list, Sort::Memory, true);
        assert_eq!(pids(&list), [3, 2, 1]);
        sort_processes(&mut list, Sort::Pid, false);
        assert_eq!(pids(&list), [1, 2, 3]);
        sort_processes(&mut list, Sort::Pid, true);
        assert_eq!(pids(&list), [3, 2, 1]);
        // Names compare without regard to case: Alpha, beta, gamma.
        sort_processes(&mut list, Sort::Name, false);
        assert_eq!(pids(&list), [1, 3, 2]);
        sort_processes(&mut list, Sort::Name, true);
        assert_eq!(pids(&list), [2, 3, 1]);
    }

    #[test]
    fn ties_do_not_reorder_between_readings() {
        let mut one = vec![
            entry(5, "a", 0, 10),
            entry(4, "b", 0, 10),
            entry(6, "c", 0, 90),
        ];
        let mut two = vec![
            entry(4, "b", 0, 10),
            entry(6, "c", 0, 90),
            entry(5, "a", 0, 10),
        ];
        sort_processes(&mut one, Sort::Cpu, true);
        sort_processes(&mut two, Sort::Cpu, true);
        assert_eq!(pids(&one), pids(&two));
        assert_eq!(pids(&one), [6, 4, 5]);
    }

    #[test]
    fn percentages_keep_a_decimal_and_may_pass_a_hundred() {
        assert_eq!(percent_of_core(0), "0.0%");
        assert_eq!(percent_of_core(37), "3.7%");
        assert_eq!(percent_of_core(1234), "123.4%");
        assert_eq!(whole_percent(0), 0);
        assert_eq!(whole_percent(444), 44);
        assert_eq!(whole_percent(445), 45);
        assert_eq!(whole_percent(1000), 100);
        assert_eq!(whole_percent(2000), 100);
    }

    #[test]
    fn sizes_move_up_a_unit_at_a_thousand_and_twenty_four() {
        assert_eq!(size(0), "0 KB");
        assert_eq!(size(1023), "1023 KB");
        assert_eq!(size(1024), "1.0 MB");
        assert_eq!(size(12_700), "12.4 MB");
        assert_eq!(size(1_048_576), "1.0 GB");
    }

    #[test]
    fn uptime_reads_naturally() {
        assert_eq!(uptime(9), "9 s");
        assert_eq!(uptime(240), "4 min");
        assert_eq!(uptime(4_980), "1 h 23 min");
        assert_eq!(uptime(2 * 86_400 + 3 * 3_600 + 59), "2 d 3 h");
    }

    #[test]
    fn load_and_memory_are_worded_exactly() {
        assert_eq!(load(48), "0.48");
        assert_eq!(load(305), "3.05");
        let snapshot = SystemSnapshot {
            mem_total_kib: 200,
            mem_available_kib: 50,
            ..SystemSnapshot::default()
        };
        assert_eq!(memory_used_kib(&snapshot), 150);
        assert_eq!(memory_used_percent(&snapshot), 75);
        assert_eq!(memory_used_percent(&SystemSnapshot::default()), 0);
    }

    #[test]
    fn pages_are_never_zero() {
        assert_eq!(page_count(0, 6), 1);
        assert_eq!(page_count(6, 6), 1);
        assert_eq!(page_count(7, 6), 2);
    }
}
