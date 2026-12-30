//! How much memory a process has.

/// A Linux child may be supervised by bubblewrap and its PID namespace
/// reaper. Check the resident size of the worker inside them as well.
#[cfg(target_os = "linux")]
pub fn of(mut process: u32) -> Option<u64> {
    let mut largest = None;
    for _ in 0..3 {
        let base = format!("/proc/{process}");
        let Ok(info) = std::fs::read_to_string(format!("{base}/status")) else {
            break;
        };
        if let Some(kib) = info.lines().find_map(|l| {
            l.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        }) {
            largest = largest.max(Some(kib / 1024));
        }
        if !info.starts_with("Name:\tbwrap\n") {
            break;
        }
        let children = format!("{base}/task/{process}/children");
        let Ok(next) = std::fs::read_to_string(children) else {
            break;
        };
        let Some(id) = next.split_whitespace().next().and_then(|s| s.parse().ok()) else {
            break;
        };
        process = id;
    }
    largest
}

#[cfg(not(target_os = "linux"))]
/// In megabytes, as Activity Monitor shows it. `None` when it has ended.
///
/// `ps` has another number, which still counts what a page has given back for
/// as long as no other program needs it. A page that uses much and gives it
/// back would be ended for that.
#[allow(unsafe_code)]
pub fn of(process: u32) -> Option<u64> {
    let process = i32::try_from(process).ok()?;
    // SAFETY: A list of numbers, which the system fills in and which may all be
    // nought. It is of the kind that is asked for.
    let taken = unsafe {
        let mut all: libc::rusage_info_v2 = std::mem::zeroed();
        let to = std::ptr::from_mut(&mut all).cast();
        if libc::proc_pid_rusage(process, libc::RUSAGE_INFO_V2, to) != 0 {
            return None;
        }
        all.ri_phys_footprint
    };
    Some(taken >> 20)
}

#[cfg(test)]
mod tests {
    #[test]
    fn memory_counts_once_it_is_used_and_not_for_one_who_is_gone() {
        let me = std::process::id();
        // Other tests of this process may give much back at the same moment.
        let counts = (0..5).any(|_| {
            let before = super::of(me).expect("this process is there");
            let much = std::hint::black_box(vec![7u8; 300 << 20]);
            let now = super::of(me).expect("it still is");
            drop(much);
            now >= before + 250
        });
        assert!(counts, "300 MB were not seen");
        let mut other = std::process::Command::new("/usr/bin/true")
            .spawn()
            .expect("it starts");
        other.wait().expect("it ends");
        assert_eq!(super::of(other.id()), None);
    }
}
