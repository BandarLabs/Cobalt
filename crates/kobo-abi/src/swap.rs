//! Compressed swap kept in memory for one device session.
//!
//! A reader has no swap, so the only answer its kernel has to memory running
//! short is to end a process. The kernels of the readers this was measured
//! on carry a block device that keeps what is written to it compressed in
//! memory. Used as swap, it lets pages nobody has touched for a while be
//! kept at about two fifths of their size and brought back in a fraction of
//! a second when they are wanted.
//!
//! Everything here is sized to stay far from the edge. On the reader it was
//! measured on, holding twice this much in compressed swap left switching
//! between applications as quick as with none every time it was tried, and
//! holding three times this much once reset the reader. The kernel also
//! uses swap only when memory is short, so a session that never runs short
//! never touches it.
//!
//! A session only ever sets up a device nothing else has claimed, on a
//! reader with no swap of its own, and takes down only what it set up.

#[cfg(any(test, all(target_os = "linux", feature = "device-write")))]
use std::io;
#[cfg(any(test, all(target_os = "linux", feature = "device-write")))]
use std::path::Path;

const MIB: u64 = 1024 * 1024;

/// Below this much memory nothing is set up. No reader this small has been
/// measured, and the smaller the memory the less of it there is to spare
/// for the compressed copy.
pub const SMALLEST_MEMORY_KIB: u64 = 192 * 1024;

/// The most a session's swap ever holds, however much memory a reader has.
pub const LARGEST_DISK_BYTES: u64 = 512 * MIB;

/// What a session's swap is given.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    /// How much may be written to the swap before it is full.
    pub disk_bytes: u64,
    /// The most memory the compressed copy may take. Past it the device
    /// refuses writes, and the kernel falls back to ending a process as it
    /// would with no swap, where an unbounded copy could take the memory
    /// the kernel itself needs.
    pub limit_bytes: u64,
}

/// The swap for a reader with this much memory, or none for one too small.
///
/// Half the memory may be written, in whole megabytes, and the compressed
/// copy may take a quarter of it. Real pages compressed to between two
/// fifths and a quarter of their size when measured, so the copy normally
/// stays under a fifth of memory and the limit is only met by pages that do
/// not compress.
#[must_use]
pub fn plan(memory_kib: u64) -> Option<Plan> {
    if memory_kib < SMALLEST_MEMORY_KIB {
        return None;
    }
    let disk_bytes = (memory_kib * 1024 / 2 / MIB * MIB).min(LARGEST_DISK_BYTES);
    Some(Plan {
        disk_bytes,
        limit_bytes: disk_bytes / 2,
    })
}

/// The memory the kernel reports in `/proc/meminfo`, in kibibytes.
#[must_use]
pub fn memory_total_kib(meminfo: &str) -> Option<u64> {
    meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
}

/// Whether `/proc/swaps` lists any swap. Its first line is a heading.
#[must_use]
pub fn swap_listed(swaps: &str) -> bool {
    swaps.lines().skip(1).any(|line| !line.trim().is_empty())
}

/// The first page of a swap area of `pages` pages, each `page_size` bytes.
///
/// The kernel reads three things from it: the version, the number of the
/// last page, and the ten bytes that end the page. None when the page is
/// too small to hold them or the area too small to be worth having.
#[must_use]
pub fn header(page_size: usize, pages: u32) -> Option<Vec<u8>> {
    const VERSION_AT: usize = 1024;
    const SIGNATURE: &[u8; 10] = b"SWAPSPACE2";
    if page_size < 2048 || pages < 16 {
        return None;
    }
    let mut page = vec![0_u8; page_size];
    page[VERSION_AT..VERSION_AT + 4].copy_from_slice(&1_u32.to_ne_bytes());
    page[VERSION_AT + 4..VERSION_AT + 8].copy_from_slice(&(pages - 1).to_ne_bytes());
    page[page_size - SIGNATURE.len()..].copy_from_slice(SIGNATURE);
    Some(page)
}

/// Why a session set up no swap. None of these is a fault.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skipped {
    /// The kernel has no compressed memory device.
    NoDevice,
    /// The device already holds something, which is not this session's to
    /// replace.
    DeviceInUse,
    /// The reader already has swap, its own or an earlier session's.
    SwapAlreadyOn,
    /// The reader has too little memory for a plan.
    TooLittleMemory,
}

impl std::fmt::Display for Skipped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::NoDevice => "this kernel has no compressed memory device",
            Self::DeviceInUse => "the compressed memory device is already in use",
            Self::SwapAlreadyOn => "the reader already has swap",
            Self::TooLittleMemory => "the reader has too little memory",
        })
    }
}

/// Sizes the device under `device`, its directory in sysfs.
///
/// The compression is chosen before the size because the kernel refuses to
/// change it afterwards. The faster of the two it offers is the one to
/// have: the slower took eight times as long to fill for a third more room.
/// A device that cannot be given its memory limit is put back as it was,
/// because the limit is what keeps the copy from taking the memory the
/// kernel needs.
#[cfg(any(test, all(target_os = "linux", feature = "device-write")))]
fn prepare_at(device: &Path, plan: Plan) -> io::Result<Result<(), Skipped>> {
    let size = match std::fs::read_to_string(device.join("disksize")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Err(Skipped::NoDevice)),
        Err(error) => return Err(error),
        Ok(size) => size,
    };
    if size.trim() != "0" {
        return Ok(Err(Skipped::DeviceInUse));
    }
    let offered = std::fs::read_to_string(device.join("comp_algorithm")).unwrap_or_default();
    if offered
        .split_whitespace()
        .any(|name| name.trim_matches(['[', ']']) == "lzo")
    {
        std::fs::write(device.join("comp_algorithm"), "lzo")?;
    }
    std::fs::write(device.join("disksize"), plan.disk_bytes.to_string())?;
    if let Err(error) = std::fs::write(device.join("mem_limit"), plan.limit_bytes.to_string()) {
        let _ = std::fs::write(device.join("reset"), "1");
        return Err(error);
    }
    Ok(Ok(()))
}

#[cfg(all(target_os = "linux", feature = "device-write"))]
const DEVICE: &str = "/dev/zram0";
#[cfg(all(target_os = "linux", feature = "device-write"))]
const DEVICE_SYSFS: &str = "/sys/block/zram0";

/// Sets up compressed swap for this session.
///
/// Only a device session calls this, once, before the first application
/// starts, and it pairs with [`stop`]. A reader that already has swap, has
/// no device for it, has one something else is using, or has too little
/// memory is left exactly as it was.
///
/// # Errors
/// Returns an error when the device was there to use and could not be set
/// up. It is reset first, so a failure leaves no half-made swap behind.
#[cfg(all(target_os = "linux", feature = "device-write"))]
pub fn start() -> io::Result<Result<Plan, Skipped>> {
    use std::os::unix::fs::FileExt as _;

    if swap_listed(&std::fs::read_to_string("/proc/swaps").unwrap_or_default()) {
        return Ok(Err(Skipped::SwapAlreadyOn));
    }
    let memory = std::fs::read_to_string("/proc/meminfo")?;
    let Some(plan) = memory_total_kib(&memory).and_then(plan) else {
        return Ok(Err(Skipped::TooLittleMemory));
    };
    let sysfs = Path::new(DEVICE_SYSFS);
    if let Err(skipped) = prepare_at(sysfs, plan)? {
        return Ok(Err(skipped));
    }
    let made = (|| {
        // SAFETY: `sysconf` takes no pointers and only reads a constant.
        let page_size = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
            .map_err(|_| io::Error::other("the page size could not be read"))?;
        let pages = u32::try_from(plan.disk_bytes / page_size as u64)
            .map_err(|_| io::Error::other("the swap has too many pages"))?;
        let page = header(page_size, pages)
            .ok_or_else(|| io::Error::other("the swap is too small for its header"))?;
        let device = std::fs::OpenOptions::new().write(true).open(DEVICE)?;
        device.write_all_at(&page, 0)?;
        device.sync_all()?;
        drop(device);
        // SAFETY: the path is a NUL-terminated literal that outlives the
        // call, and the kernel copies it before returning.
        if unsafe { libc::syscall(libc::SYS_swapon, c"/dev/zram0".as_ptr(), 0) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    })();
    match made {
        Ok(()) => Ok(Ok(plan)),
        Err(error) => {
            let _ = std::fs::write(sysfs.join("reset"), "1");
            Err(error)
        }
    }
}

/// Takes down the swap [`start`] set up, at the end of the session.
///
/// Turning swap off brings back whatever is still held in it, which the
/// kernel refuses when there is no memory for that. The swap is then left
/// on: it costs nothing while unused, and resetting a device still in use
/// would lose pages a process is counting on.
///
/// # Errors
/// Returns the kernel's refusal to turn the swap off or reset the device.
#[cfg(all(target_os = "linux", feature = "device-write"))]
pub fn stop() -> io::Result<()> {
    // SAFETY: as for the call that turned it on.
    if unsafe { libc::syscall(libc::SYS_swapoff, c"/dev/zram0".as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    std::fs::write(Path::new(DEVICE_SYSFS).join("reset"), "1")
}

#[cfg(test)]
mod tests {
    use super::{header, memory_total_kib, plan, prepare_at, swap_listed, Plan, Skipped, MIB};

    #[test]
    fn the_measured_reader_gets_half_its_memory_as_swap_and_a_quarter_as_the_limit() {
        // What the reader this was measured on reports.
        assert_eq!(
            plan(448_932),
            Some(Plan {
                disk_bytes: 219 * MIB,
                limit_bytes: 219 * MIB / 2,
            })
        );
    }

    #[test]
    fn a_reader_too_small_gets_none_and_a_large_one_is_capped() {
        assert_eq!(plan(120 * 1024), None);
        assert_eq!(plan(0), None);
        let large = plan(4 * 1024 * 1024).unwrap();
        assert_eq!(large.disk_bytes, 512 * MIB);
        assert_eq!(large.limit_bytes, 256 * MIB);
    }

    #[test]
    fn the_limit_is_never_more_than_a_quarter_of_memory() {
        for memory_kib in [192 * 1024, 230_000, 448_932, 1_000_000, 2_000_000] {
            let plan = plan(memory_kib).unwrap();
            assert!(plan.limit_bytes <= memory_kib * 1024 / 4, "{memory_kib}");
            assert!(plan.disk_bytes <= memory_kib * 1024 / 2, "{memory_kib}");
        }
    }

    #[test]
    fn memory_is_read_from_the_kernels_own_line() {
        let meminfo = "MemTotal:         448932 kB\nMemFree:           61240 kB\n";
        assert_eq!(memory_total_kib(meminfo), Some(448_932));
        assert_eq!(memory_total_kib("MemFree: 1 kB\n"), None);
        assert_eq!(memory_total_kib("MemTotal: lots kB\n"), None);
    }

    #[test]
    fn only_a_line_after_the_heading_counts_as_swap() {
        let heading = "Filename\t\t\t\tType\t\tSize\tUsed\tPriority\n";
        assert!(!swap_listed(""));
        assert!(!swap_listed(heading));
        assert!(swap_listed(&format!(
            "{heading}/dev/zram0 partition 224252 0 -1\n"
        )));
    }

    #[test]
    fn the_header_carries_the_version_the_last_page_and_the_closing_signature() {
        let page = header(4096, 56_064).unwrap();
        assert_eq!(page.len(), 4096);
        assert_eq!(&page[1024..1028], &1_u32.to_ne_bytes());
        assert_eq!(&page[1028..1032], &56_063_u32.to_ne_bytes());
        assert_eq!(&page[4086..], b"SWAPSPACE2");
        // Nothing else is set: no bad pages, no label.
        assert!(page[..1024].iter().all(|byte| *byte == 0));
        assert!(page[1032..4086].iter().all(|byte| *byte == 0));
        assert_eq!(header(1024, 56_064), None);
        assert_eq!(header(4096, 4), None);
    }

    fn device(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("kobo-swap-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for (file, text) in files {
            std::fs::write(root.join(file), text).unwrap();
        }
        root
    }

    const PLAN: Plan = Plan {
        disk_bytes: 219 * MIB,
        limit_bytes: 219 * MIB / 2,
    };

    #[test]
    fn an_unused_device_is_given_the_fast_compression_its_size_and_its_limit() {
        let root = device(
            "unused",
            &[
                ("disksize", "0\n"),
                ("comp_algorithm", "[lzo] deflate\n"),
                ("mem_limit", "0\n"),
            ],
        );
        assert_eq!(prepare_at(&root, PLAN).unwrap(), Ok(()));
        let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
        assert_eq!(read("comp_algorithm"), "lzo");
        assert_eq!(read("disksize"), "229638144");
        assert_eq!(read("mem_limit"), "114819072");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_device_something_else_sized_is_left_alone() {
        let root = device(
            "claimed",
            &[("disksize", "134217728\n"), ("comp_algorithm", "[lzo]\n")],
        );
        assert_eq!(prepare_at(&root, PLAN).unwrap(), Err(Skipped::DeviceInUse));
        assert_eq!(
            std::fs::read_to_string(root.join("disksize")).unwrap(),
            "134217728\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_kernel_without_the_device_is_not_an_error() {
        let root = device("absent", &[]);
        assert_eq!(prepare_at(&root, PLAN).unwrap(), Err(Skipped::NoDevice));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_kernel_offering_only_another_compression_keeps_its_own() {
        let root = device(
            "other",
            &[
                ("disksize", "0\n"),
                ("comp_algorithm", "[lz4] deflate\n"),
                ("mem_limit", "0\n"),
            ],
        );
        assert_eq!(prepare_at(&root, PLAN).unwrap(), Ok(()));
        assert_eq!(
            std::fs::read_to_string(root.join("comp_algorithm")).unwrap(),
            "[lz4] deflate\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_device_that_cannot_be_limited_is_reset_and_reported() {
        let root = device(
            "unlimited",
            &[("disksize", "0\n"), ("comp_algorithm", "[lzo]\n")],
        );
        // The limit cannot be written where a directory stands in its place.
        std::fs::create_dir(root.join("mem_limit")).unwrap();
        assert!(prepare_at(&root, PLAN).is_err());
        assert_eq!(std::fs::read_to_string(root.join("reset")).unwrap(), "1");
        let _ = std::fs::remove_dir_all(&root);
    }
}
