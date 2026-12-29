//! Minimal Linux ABI declarations used by the Kobo runtime.
//!
//! Query operations are always available. Mutating panel requests are compiled
//! only with the explicitly opt-in `device-write` feature.

use std::ffi::c_int;
#[cfg(unix)]
use std::ffi::{c_ulong, CString};
use std::fs::File;
use std::io;
#[cfg(unix)]
use std::mem::MaybeUninit;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Opens an existing file for reading without following a final symlink.
///
/// This is kept in the ABI crate so policy code can use the platform's
/// `O_NOFOLLOW` value without adding another direct native dependency.
///
/// # Errors
///
/// Returns the operating system error when the path cannot be opened or its
/// final component is a symbolic link.
#[cfg(unix)]
pub fn open_read_nofollow(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Windows has no open-time equivalent of `O_NOFOLLOW`, so this checks the
/// final component first and then opens it. That is a check-then-open pair,
/// not the kernel's atomic refusal: a symlink swapped in between the two calls
/// is still followed. The protection matters on the device, where the stock
/// reader's files sit next to ours; a Windows host running the CLI against a
/// mounted device accepts the smaller window rather than faking the atomic
/// guarantee.
///
/// # Errors
///
/// Returns the operating system error when the path cannot be inspected or
/// opened, and `PermissionDenied` when its final component is a symbolic link.
#[cfg(windows)]
pub fn open_read_nofollow(path: &Path) -> io::Result<File> {
    if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "final path component is a symbolic link",
        ));
    }
    File::options().read(true).open(path)
}

/// Enables nonblocking I/O on a pipe or socket while preserving its flags.
///
/// # Errors
/// Returns the underlying descriptor error. This does not bound sysfs reads.
#[cfg(unix)]
pub fn set_nonblocking(fd: &impl AsRawFd) -> io::Result<()> {
    // SAFETY: fcntl only inspects/updates flags on the borrowed live descriptor.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: F_SETFL takes these integer flags and does not retain a pointer.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Opens a UDP socket on `port` of every IPv4 address, in a way that lets
/// another program hold the same port.
///
/// The standard library binds a port for one holder. The port local name
/// lookups use is shared by design: every program that answers or asks on it
/// binds it, and each gets its own copy of what arrives for the group. On a
/// reader nothing else holds it, but a computer running the same code for a
/// test already has a system service on it, and a reader may gain one.
///
/// The socket is closed in any program started afterwards, as the standard
/// library's own sockets are.
///
/// # Errors
///
/// Returns the operating system's error when the socket cannot be made,
/// marked as shared, or bound.
#[cfg(unix)]
pub fn shared_udp_port(port: u16) -> io::Result<std::net::UdpSocket> {
    use std::os::fd::FromRawFd;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    let kind = libc::SOCK_DGRAM | libc::SOCK_CLOEXEC;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let kind = libc::SOCK_DGRAM;
    // SAFETY: socket takes three integers and returns a new descriptor or -1.
    let descriptor = unsafe { libc::socket(libc::AF_INET, kind, 0) };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor is new and owned by nothing else, so the socket
    // made from it is its only owner and closes it when dropped.
    let socket = unsafe { std::net::UdpSocket::from_raw_fd(descriptor) };
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        // SAFETY: F_SETFD takes an integer flag on the live descriptor.
        if unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // Linux shares a datagram port among holders that all ask for address
    // reuse. The BSD family, macOS included, wants port reuse said as well;
    // on Linux that second option means something else, spreading unicast
    // datagrams among the holders, so it is left alone there.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let options = [libc::SO_REUSEADDR];
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let options = [libc::SO_REUSEADDR, libc::SO_REUSEPORT];
    let on: c_int = 1;
    for option in options {
        // SAFETY: the option value is a live c_int and its size is given, and
        // the call keeps neither after it returns.
        let set = unsafe {
            libc::setsockopt(
                descriptor,
                libc::SOL_SOCKET,
                option,
                std::ptr::from_ref(&on).cast(),
                libc::socklen_t::try_from(std::mem::size_of::<c_int>()).unwrap_or(4),
            )
        };
        if set < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: an all-zero sockaddr_in is a valid value: every field is an
    // integer, and zero is the wildcard address.
    let mut address: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    address.sin_family = libc::sa_family_t::try_from(libc::AF_INET).unwrap_or(2);
    address.sin_port = port.to_be();
    let length = libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in>())
        .map_err(|_| io::Error::other("the socket address does not fit its length"))?;
    // SAFETY: the address is a live sockaddr_in of the length given, and bind
    // reads it without keeping it.
    if unsafe { libc::bind(descriptor, std::ptr::from_ref(&address).cast(), length) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(socket)
}

/// Binds the port the ordinary way where there is no shared-port option to
/// ask for.
///
/// Only a reader answers on the local network, and a reader runs Linux.
/// This exists so the runtime still builds, tests and lints on a Windows
/// computer, where `kobo build --device` compiles it.
///
/// # Errors
///
/// Returns the operating system's error when the port cannot be bound.
#[cfg(not(unix))]
pub fn shared_udp_port(port: u16) -> io::Result<std::net::UdpSocket> {
    std::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, port))
}

/// Lets everything else on the processor go before the calling thread, as far
/// as `by` steps of niceness do that.
///
/// For work nobody touches or hears. A reader has one core, and a dozen
/// answers being unpacked at once would otherwise each count as much there as
/// the thread that answers a finger, or the one that feeds the speaker.
#[cfg(target_os = "linux")]
pub fn give_way(by: i32) {
    // SAFETY: Neither call takes a pointer. Linux keeps niceness for each
    // thread, and 0 names the calling one. A priority of -1 is
    // indistinguishable from an error here and is as good a start as any.
    unsafe {
        let now = libc::getpriority(libc::PRIO_PROCESS, 0);
        // Failing leaves the thread as it was, which only costs smoothness.
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, now.saturating_add(by));
    }
}

/// Only a reader has a single core to share, and elsewhere this would slow the
/// whole process down.
#[cfg(not(target_os = "linux"))]
pub fn give_way(_by: i32) {}

/// Waits until this open file holds the exclusive advisory lock on what it
/// names, and keeps it until the file is closed.
///
/// Two programs on the reader write its installed applications: the session
/// that is running, and the one a computer starts over SSH to install an app
/// from the Mac. A lock inside one process does nothing for the other, and
/// the kernel's lock is the one both can see. It is released when the file
/// is closed, including when its holder dies, so a lock can never be left
/// behind by a program that crashed.
///
/// # Errors
///
/// Returns the kernel's error, notably when the filesystem keeps no locks.
#[cfg(unix)]
pub fn lock_exclusive(file: &File) -> io::Result<()> {
    loop {
        // SAFETY: flock takes the borrowed live descriptor and an integer
        // operation, and keeps no pointer.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Windows has no `flock`, and nothing on Windows writes a reader's
/// applications from two processes at once, so the lock is said to be
/// unavailable and the caller goes on without it.
///
/// # Errors
///
/// Always, as unsupported.
#[cfg(windows)]
pub fn lock_exclusive(file: &File) -> io::Result<()> {
    let _ = file;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "advisory file locks are not used on Windows",
    ))
}

/// The account's home directory, where the host tools keep keys, readers and
/// configuration.
///
/// Every Unix shell exports `HOME`, and on Unix this is that variable and
/// nothing more. Windows does not set it: a Command Prompt, `PowerShell`, and
/// any program a desktop application starts carry `USERPROFILE` instead, and
/// `HOME` appears only under Git Bash or Cygwin. Reading `HOME` alone there
/// refused every command that needs a key or a saved reader, and where a
/// caller treated the missing variable as an empty path it wrote the owner's
/// files into whatever directory the command happened to start in. An
/// explicit `HOME` still wins on Windows, so a shell that sets one, and a
/// test that points it at a scratch directory, behave as they do on Unix.
#[must_use]
pub fn home_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        ["HOME", "USERPROFILE"]
            .into_iter()
            .filter_map(std::env::var_os)
            .find(|value| !value.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

#[cfg(all(test, unix))]
mod shared_port_tests {
    use super::shared_udp_port;
    use std::net::{Ipv4Addr, UdpSocket};
    use std::time::Duration;

    #[test]
    fn a_shared_port_is_held_by_two_at_once_and_an_ordinary_bind_of_it_is_refused() {
        // Any free port, chosen by the system, then asked for by number the
        // way the name lookup port is.
        let first = shared_udp_port(0).expect("a shared socket");
        let port = first.local_addr().expect("its address").port();
        assert_ne!(port, 0);
        assert!(first
            .local_addr()
            .expect("its address")
            .ip()
            .is_unspecified());

        let second = shared_udp_port(port).expect("a second holder of the same port");
        assert_eq!(second.local_addr().expect("its address").port(), port);
        // Without the sharing, the same bind is refused: the port is held.
        assert!(UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).is_err());

        // And it is a working socket: what is sent to the port arrives at a
        // holder of it. Which of the two is the system's choice for a
        // datagram sent to one address rather than to a group.
        for holder in [&first, &second] {
            holder
                .set_read_timeout(Some(Duration::from_millis(200)))
                .expect("a timeout");
        }
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a sender");
        sender
            .send_to(b"asked", (Ipv4Addr::LOCALHOST, port))
            .expect("sent");
        let mut heard = [0; 16];
        let arrived = [&first, &second]
            .into_iter()
            .any(|holder| matches!(holder.recv_from(&mut heard), Ok((5, _))));
        assert!(arrived, "neither holder heard the datagram");
        assert_eq!(&heard[..5], b"asked");
    }
}

#[cfg(test)]
mod home_tests {
    use std::path::PathBuf;

    /// The only test in this crate that touches `HOME`, so changing it here
    /// cannot race another test reading it.
    #[test]
    fn the_home_directory_is_home_when_set_and_the_profile_on_windows_when_not() {
        let saved = std::env::var_os("HOME");
        std::env::set_var("HOME", "/explicit/home");
        assert_eq!(
            super::home_directory(),
            Some(PathBuf::from("/explicit/home"))
        );
        std::env::remove_var("HOME");
        #[cfg(windows)]
        assert_eq!(
            super::home_directory(),
            std::env::var_os("USERPROFILE").map(PathBuf::from)
        );
        #[cfg(not(windows))]
        assert_eq!(super::home_directory(), None);
        if let Some(home) = saved {
            std::env::set_var("HOME", home);
        }
    }
}

/// How many bytes are still free on the filesystem `path` lives on.
///
/// # Why anything needs to ask
///
/// Cobalt's own data shares a partition with `KoboReader.sqlite`, which is the
/// stock reader's entire library, every book, every bookmark, every position.
/// A database that cannot write is a library that comes back empty, and the
/// reader has no way to know that the thing which filled the card was us. So
/// anything that writes something large asks first and leaves a margin.
///
/// `None` when the filesystem cannot be interrogated, which callers must treat
/// as "do not know" rather than as "no room": refusing every write on a device
/// whose `statvfs` is unusual would be worse than the problem being avoided.
#[must_use]
#[cfg(unix)]
pub fn free_space(path: &Path) -> Option<u64> {
    volume_space(path).map(|(_, free)| free)
}

/// Total and available bytes on the volume containing this path.
#[must_use]
#[cfg(unix)]
pub fn volume_space(path: &Path) -> Option<(u64, u64)> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats = MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `path` is a NUL-terminated C string that outlives the call, and
    // `statvfs` writes exactly one `statvfs` structure through the pointer.
    let result = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: `statvfs` returned success, so the structure is initialised.
    let stats = unsafe { stats.assume_init() };
    // `f_bavail`, not `f_bfree`: the difference is the reserve only root may
    // use, and nothing here runs as a process that should be spending it.
    //
    // The conversions look redundant and are not portable to leave out: these
    // fields are 64-bit on the device's musl and 32-bit on the host this is
    // also compiled for, so whichever form reads as unnecessary here is
    // required on the other target.
    #[allow(clippy::unnecessary_fallible_conversions, clippy::useless_conversion)]
    let blocks = u64::try_from(stats.f_bavail).ok()?;
    #[allow(clippy::unnecessary_fallible_conversions, clippy::useless_conversion)]
    let size = u64::try_from(stats.f_frsize).ok()?;
    #[allow(clippy::unnecessary_fallible_conversions, clippy::useless_conversion)]
    let total = u64::try_from(stats.f_blocks).ok()?;
    Some((total.checked_mul(size)?, blocks.checked_mul(size)?))
}

// `GetDiskFreeSpaceExW` answers the same question as `statvfs` and its
// caller-available byte count matches `f_bavail` exactly: the reserve only
// privileged accounts may use is already excluded.
#[cfg(windows)]
#[link(name = "kernel32")]
// SAFETY: this declaration matches the documented Windows signature; the
// call site below upholds what each pointer parameter requires.
unsafe extern "system" {
    fn GetDiskFreeSpaceExW(
        directory: *const u16,
        free_bytes_available_to_caller: *mut u64,
        total_number_of_bytes: *mut u64,
        total_number_of_free_bytes: *mut u64,
    ) -> i32;
}

/// The Windows half of [`free_space`]. `None` still means "do not know".
#[must_use]
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available: u64 = 0;
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
    // The output pointer names a live local of the ULARGE_INTEGER size, and a
    // union of two u32 halves is written compatibly through it. The total
    // counts are not asked for.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

const IOC_NRBITS: u32 = 8;
const IOC_TYPEBITS: u32 = 8;
const IOC_SIZEBITS: u32 = 14;
const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = IOC_NRSHIFT + IOC_NRBITS;
const IOC_SIZESHIFT: u32 = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: u32 = IOC_SIZESHIFT + IOC_SIZEBITS;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

const fn ioc(direction: u32, kind: u8, number: u8, size: u32) -> u64 {
    ((direction as u64) << IOC_DIRSHIFT)
        | ((kind as u64) << IOC_TYPESHIFT)
        | ((number as u64) << IOC_NRSHIFT)
        | ((size as u64) << IOC_SIZESHIFT)
}

#[must_use]
pub const fn ior(kind: u8, number: u8, size: u32) -> u64 {
    ioc(IOC_READ, kind, number, size)
}

#[must_use]
pub const fn iow(kind: u8, number: u8, size: u32) -> u64 {
    ioc(IOC_WRITE, kind, number, size)
}

#[must_use]
pub const fn iowr(kind: u8, number: u8, size: u32) -> u64 {
    ioc(IOC_READ | IOC_WRITE, kind, number, size)
}

#[cfg(unix)]
unsafe extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

#[cfg(unix)]
fn ioctl_request(request: u64) -> c_ulong {
    c_ulong::try_from(request).unwrap_or(c_ulong::MAX)
}

/// Every ioctl this crate issues names a Linux or Kobo kernel interface:
/// framebuffer geometry, input axes, panel refreshes. A Windows host has no
/// such interface, so the honest answer is an explicit unsupported error
/// rather than a pretend result.
#[cfg(windows)]
fn unsupported_ioctl(_request: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "ioctl requests name Linux/Kobo kernel interfaces and have no Windows equivalent",
    )
}

#[cfg(windows)]
fn query_ioctl<T>(file: &File, request: u64) -> io::Result<T> {
    let _ = file;
    Err(unsupported_ioctl(request))
}

#[cfg(windows)]
fn query_ioctl_bytes(file: &File, request: u64, bytes: &mut [u8]) -> io::Result<()> {
    let _ = (file, bytes);
    Err(unsupported_ioctl(request))
}

#[cfg(all(windows, feature = "device-write"))]
fn mutating_ioctl<T>(file: &File, request: u64, value: &mut T) -> io::Result<()> {
    let _ = (file, value);
    Err(unsupported_ioctl(request))
}

#[cfg(all(windows, feature = "device-write"))]
fn value_ioctl(file: &File, request: u64, value: c_int) -> io::Result<()> {
    let _ = (file, value);
    Err(unsupported_ioctl(request))
}

#[cfg(unix)]
fn query_ioctl<T>(file: &File, request: u64) -> io::Result<T> {
    let mut value = MaybeUninit::<T>::zeroed();
    // SAFETY: request is a query ioctl whose kernel ABI writes exactly one T.
    let result = unsafe {
        ioctl(
            file.as_raw_fd(),
            ioctl_request(request),
            value.as_mut_ptr().cast::<std::ffi::c_void>(),
        )
    };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: a successful query initialized the complete value.
        Ok(unsafe { value.assume_init() })
    }
}

#[cfg(unix)]
fn query_ioctl_bytes(file: &File, request: u64, bytes: &mut [u8]) -> io::Result<()> {
    // SAFETY: bytes is a writable allocation of the size encoded in request.
    let result = unsafe {
        ioctl(
            file.as_raw_fd(),
            ioctl_request(request),
            bytes.as_mut_ptr().cast::<std::ffi::c_void>(),
        )
    };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(all(unix, feature = "device-write"))]
fn mutating_ioctl<T>(file: &File, request: u64, value: &mut T) -> io::Result<()> {
    // SAFETY: callers supply the vendor request matching T; this is isolated
    // behind the non-default device-write feature.
    let result = unsafe {
        ioctl(
            file.as_raw_fd(),
            ioctl_request(request),
            std::ptr::from_mut(value).cast::<std::ffi::c_void>(),
        )
    };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Issues an ioctl whose argument is the integer itself rather than a pointer
/// to it. `EVIOCGRAB` is the only such request we use, and passing a pointer
/// instead would have the kernel interpret an address as a boolean.
#[cfg(all(unix, feature = "device-write"))]
fn value_ioctl(file: &File, request: u64, value: c_int) -> io::Result<()> {
    // SAFETY: this request takes its argument by value; no memory is read
    // through it.
    let result = unsafe { ioctl(file.as_raw_fd(), ioctl_request(request), value) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The board-control device on Kobo's i.MX and Allwinner readers.
///
/// Their Wi-Fi chip has no power node of its own the way the `MediaTek` chip
/// does. Its supply is switched either by loading and unloading a small
/// kernel module or, on boards that ship without that module, through this
/// device. Sleeping in place needs the supply off, because a chip left
/// powered either refuses the suspend or wakes the reader from it.
#[cfg(feature = "device-write")]
pub mod ntx_io {
    use super::{c_int, io, File};

    /// Where the device is.
    pub const PATH: &str = "/dev/ntx_io";

    /// The request that switches the Wi-Fi chip's supply. Not an encoded
    /// request number: the vendor driver switches on the bare number and
    /// takes the state by value.
    const WIFI_POWER: u64 = 208;

    /// Switches the Wi-Fi chip's supply on or off.
    ///
    /// # Errors
    ///
    /// Returns the kernel's error when the device refuses the request.
    pub fn set_wifi_power(device: &File, on: bool) -> io::Result<()> {
        super::value_ioctl(device, WIFI_POWER, c_int::from(on))
    }
}

/// Sending signals to a process this program did not create.
///
/// This exists for exactly one purpose: asking the stock reader to exit so the
/// runtime can own the display, and it is gated behind `device-write` because
/// it is the only place we act on a process we do not own. Callers must verify
/// the target's identity immediately before signalling, because process ids are
/// reused; nothing here does that for them.
#[cfg(all(unix, feature = "device-write"))]
pub mod process {
    use super::{c_int, io};

    pub const SIGTERM: c_int = 15;
    pub const SIGKILL: c_int = 9;
    pub const SIGCONT: c_int = 18;

    unsafe extern "C" {
        fn kill(pid: c_int, signal: c_int) -> c_int;
    }

    /// Sends `signal` to exactly one process id.
    ///
    /// # Errors
    ///
    /// Returns the kernel error, notably when the process no longer exists.
    pub fn signal(pid: c_int, signal_number: c_int) -> io::Result<()> {
        if pid <= 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to signal init or a process group",
            ));
        }
        // SAFETY: kill takes two integers and reads no memory. A negative or
        // zero pid would address a whole process group, which is rejected above.
        let result = unsafe { kill(pid, signal_number) };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

/// Signalling a process this program did not create is a `kill(2)` shaped
/// operation with no honest Windows equivalent (`TerminateProcess` cannot
/// deliver `SIGTERM`/`SIGCONT` semantics), so the device-write-only entry
/// point fails explicitly.
#[cfg(all(windows, feature = "device-write"))]
pub mod process {
    use super::{c_int, io};

    pub const SIGTERM: c_int = 15;
    pub const SIGKILL: c_int = 9;
    pub const SIGCONT: c_int = 18;

    /// Always fails on Windows: POSIX signal delivery to an arbitrary process
    /// has no equivalent.
    pub fn signal(pid: c_int, signal_number: c_int) -> io::Result<()> {
        let _ = (pid, signal_number);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "POSIX signals to another process have no Windows equivalent",
        ))
    }
}

/// Noticing that this process has been asked to stop.
///
/// A panel session owns the display, the touch panel, the stock reader and the
/// firmware's freeze watchdog, and it gives all four back on the way out. Until
/// this existed there was no way to *ask* it to: `kill` skipped the whole
/// teardown, and the only thing that put the device right was the recovery
/// watchdog, which polls, so the owner was left holding a device showing a
/// stale image with no reader behind it and an unresponsive power button for up
/// to two minutes. That is indistinguishable from a brick to the person holding
/// it, which is the one impression this project exists to avoid.
///
/// The handler does exactly one async-signal-safe thing (a relaxed atomic
/// store) and everything else happens on the session loop, which already wakes
/// on a timer.
pub mod stop {
    use super::{c_int, io};
    use std::sync::atomic::{AtomicI32, Ordering};

    pub const SIGHUP: c_int = 1;
    pub const SIGINT: c_int = 2;
    pub const SIGTERM: c_int = 15;

    /// Every signal that means "finish what you are doing and give things
    /// back": a `kill` with no arguments, a Ctrl-C, and a closed terminal.
    pub const CAUGHT: [c_int; 3] = [SIGTERM, SIGINT, SIGHUP];

    const NONE: i32 = 0;
    static REQUESTED: AtomicI32 = AtomicI32::new(NONE);

    #[cfg(unix)]
    unsafe extern "C" {
        fn signal(number: c_int, handler: usize) -> usize;
    }

    #[cfg(unix)]
    const SIG_ERR: usize = usize::MAX;

    #[cfg(unix)]
    extern "C" fn record(number: c_int) {
        REQUESTED.store(number, Ordering::Relaxed);
    }

    // Windows console processes receive termination requests as console
    // control events rather than signals. They are mapped onto the Unix
    // numbers this module reports so callers keep one code path:
    // Ctrl-C arrives as `SIGINT`, a closed console window as `SIGHUP`, and
    // break/logoff/shutdown as `SIGTERM`.
    #[cfg(windows)]
    #[link(name = "kernel32")]
    // SAFETY: this declaration matches the documented Windows signature; the
    // handler and flag passed below are the ones the contract describes.
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<extern "system" fn(event: u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    #[cfg(windows)]
    extern "system" fn console_record(event: u32) -> i32 {
        const CTRL_C: u32 = 0;
        const CTRL_BREAK: u32 = 1;
        const CTRL_CLOSE: u32 = 2;
        const CTRL_LOGOFF: u32 = 5;
        const CTRL_SHUTDOWN: u32 = 6;
        let number = match event {
            CTRL_C => SIGINT,
            CTRL_CLOSE => SIGHUP,
            CTRL_BREAK | CTRL_LOGOFF | CTRL_SHUTDOWN => SIGTERM,
            _ => return 0,
        };
        REQUESTED.store(number, Ordering::Relaxed);
        1
    }

    /// Asks the kernel to route termination signals here instead of killing
    /// this process outright.
    ///
    /// # Errors
    ///
    /// Returns the kernel error if a handler cannot be installed. The caller
    /// should carry on regardless: without a handler the process dies the way
    /// it did before, which the recovery watchdog still covers.
    pub fn catch_requests() -> io::Result<()> {
        #[cfg(unix)]
        for number in CAUGHT {
            // SAFETY: `record` is an `extern "C"` function of the right
            // signature that performs one relaxed atomic store, which is
            // async-signal-safe. The kernel keeps the handler installed.
            let previous = unsafe { signal(number, record as *const () as usize) };
            if previous == SIG_ERR {
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(windows)]
        {
            // SAFETY: `console_record` has the documented PHANDLER_ROUTINE
            // shape and performs one relaxed atomic store, which is safe in a
            // console control callback. The handler stays installed.
            if unsafe { SetConsoleCtrlHandler(Some(console_record), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// The signal that asked this process to stop, if one has arrived.
    #[must_use]
    pub fn requested() -> Option<c_int> {
        match REQUESTED.load(Ordering::Relaxed) {
            NONE => None,
            number => Some(number),
        }
    }

    /// A name for the signal, for the line the session prints on the way out.
    #[must_use]
    pub fn name(number: c_int) -> &'static str {
        match number {
            SIGHUP => "SIGHUP",
            SIGINT => "SIGINT",
            SIGTERM => "SIGTERM",
            _ => "a signal",
        }
    }

    #[doc(hidden)]
    pub fn forget_for_test() {
        REQUESTED.store(NONE, Ordering::Relaxed);
    }
}

pub mod fb {
    use super::{query_ioctl, File};
    use std::io;

    pub const FBIOGET_VSCREENINFO: u64 = 0x4600;
    pub const FBIOGET_FSCREENINFO: u64 = 0x4602;

    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct FbBitfield {
        pub offset: u32,
        pub length: u32,
        pub msb_right: u32,
    }

    #[derive(Clone, Copy, Debug, Default)]
    #[repr(C)]
    pub struct FbVarScreeninfo {
        pub xres: u32,
        pub yres: u32,
        pub xres_virtual: u32,
        pub yres_virtual: u32,
        pub xoffset: u32,
        pub yoffset: u32,
        pub bits_per_pixel: u32,
        pub grayscale: u32,
        pub red: FbBitfield,
        pub green: FbBitfield,
        pub blue: FbBitfield,
        pub transp: FbBitfield,
        pub nonstd: u32,
        pub activate: u32,
        pub height: u32,
        pub width: u32,
        pub accel_flags: u32,
        pub pixclock: u32,
        pub left_margin: u32,
        pub right_margin: u32,
        pub upper_margin: u32,
        pub lower_margin: u32,
        pub hsync_len: u32,
        pub vsync_len: u32,
        pub sync: u32,
        pub vmode: u32,
        pub rotate: u32,
        pub colorspace: u32,
        pub reserved: [u32; 4],
    }

    #[derive(Clone, Copy, Debug, Default)]
    #[repr(C)]
    pub struct FbFixScreeninfo32 {
        pub id: [u8; 16],
        pub smem_start: u32,
        pub smem_len: u32,
        pub kind: u32,
        pub type_aux: u32,
        pub visual: u32,
        pub xpanstep: u16,
        pub ypanstep: u16,
        pub ywrapstep: u16,
        pub line_length: u32,
        pub mmio_start: u32,
        pub mmio_len: u32,
        pub accel: u32,
        pub capabilities: u16,
        pub reserved: [u16; 2],
    }

    const _: [(); 12] = [(); std::mem::size_of::<FbBitfield>()];
    const _: [(); 160] = [(); std::mem::size_of::<FbVarScreeninfo>()];
    const _: [(); 68] = [(); std::mem::size_of::<FbFixScreeninfo32>()];

    /// Queries the variable framebuffer metadata without modifying the device.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `FBIOGET_VSCREENINFO`.
    pub fn variable_screen_info(file: &File) -> io::Result<FbVarScreeninfo> {
        query_ioctl(file, FBIOGET_VSCREENINFO)
    }

    /// Queries the fixed framebuffer metadata without modifying the device.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `FBIOGET_FSCREENINFO`.
    pub fn fixed_screen_info(file: &File) -> io::Result<FbFixScreeninfo32> {
        query_ioctl(file, FBIOGET_FSCREENINFO)
    }
}

pub mod input {
    use super::{ior, query_ioctl, query_ioctl_bytes, File};
    use std::io;
    use std::time::Duration;

    /// The single-touch axes. Older controllers report only these, with
    /// `BTN_TOUCH` saying whether a finger is down.
    pub const ABS_X: u16 = 0x00;
    pub const ABS_Y: u16 = 0x01;
    pub const ABS_MT_SLOT: u16 = 0x2f;
    pub const ABS_MT_TOUCH_MAJOR: u16 = 0x30;
    pub const ABS_MT_TRACKING_ID: u16 = 0x39;
    pub const ABS_MT_POSITION_X: u16 = 0x35;
    pub const ABS_MT_POSITION_Y: u16 = 0x36;
    pub const EV_SYN: u16 = 0x00;
    pub const EV_KEY: u16 = 0x01;
    pub const EV_ABS: u16 = 0x03;
    pub const EV_MSC: u16 = 0x04;
    /// The one `EV_MSC` code the NTX kernels use: digested accelerometer
    /// orientation, delivered on the `gpio-keys` node.
    pub const MSC_RAW: u16 = 0x03;
    /// The power button, as `gpio-keys` reports it.
    pub const KEY_POWER: u16 = 116;
    /// The page-turn keys on devices that have them. Linux names these
    /// `KEY_F23` and `KEY_F24`; which one means "forward" depends on how the
    /// reader is held, so the codes stay neutral here and the meaning is
    /// assigned where the pose is known. Captured on a Libra 2 on 2026-08-23.
    pub const KEY_PAGE_193: u16 = 193;
    pub const KEY_PAGE_194: u16 = 194;
    pub const SYN_REPORT: u16 = 0;
    /// Ends one contact inside a frame on a controller that reports contacts
    /// as an anonymous list rather than in numbered slots.
    pub const SYN_MT_REPORT: u16 = 2;
    pub const SYN_DROPPED: u16 = 3;
    pub const BTN_TOUCH: u16 = 330;

    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct InputAbsInfo {
        pub value: i32,
        pub minimum: i32,
        pub maximum: i32,
        pub fuzz: i32,
        pub flat: i32,
        pub resolution: i32,
    }

    const _: [(); 24] = [(); std::mem::size_of::<InputAbsInfo>()];

    /// Builds an `EVIOCGABS` query for a valid evdev absolute-axis code.
    ///
    /// # Panics
    ///
    /// Panics when `axis` cannot fit in the Linux ioctl request-number field.
    #[must_use]
    pub const fn eviocgabs(axis: u16) -> u64 {
        let number = 0x40_u16 + axis;
        assert!(number <= 255);
        ior(b'E', number.to_le_bytes()[0], 24)
    }

    pub const EVIOCGABS_MT_POSITION_X: u64 = eviocgabs(ABS_MT_POSITION_X);
    pub const EVIOCGABS_MT_POSITION_Y: u64 = eviocgabs(ABS_MT_POSITION_Y);
    pub const EVIOCGNAME_256: u64 = ior(b'E', 0x06, 256);

    /// The sleep-cover magnet on this hardware, as `gpio-keys` reports it.
    ///
    /// The kernel calls this `SW_LID`'s key-event cousin; the Kobo ships it as
    /// an `EV_KEY` on the `gpio-keys` node, and `KEY=8 0` in
    /// `/proc/bus/input/devices` confirms bit 35 is the only key that node has.
    /// A press means the magnet arrived, a release means it left.
    pub const KEY_COVER: u16 = 35;

    /// The code most i.MX Kobos use for the same hall sensor.
    ///
    /// Linux calls 59 `KEY_F1`, and the NTX boards before the `MediaTek` ones
    /// send the magnet on it instead of on 35. Nothing else on that node uses
    /// it, so reading either code as the cover is safe on every reader.
    pub const KEY_COVER_ALTERNATE: u16 = 59;

    /// Builds an `EVIOCGBIT` query for the codes one event type supports.
    ///
    /// # Panics
    ///
    /// Panics when the type or size cannot fit in the ioctl request.
    #[must_use]
    pub const fn eviocgbit(kind: u16, bytes: u32) -> u64 {
        assert!(kind < 0x20 && bytes <= 0x3fff);
        ior(b'E', 0x20 + kind.to_le_bytes()[0], bytes)
    }

    /// Whether the device declares that it can send `code` of event `kind`.
    ///
    /// Read from the kernel's own bitmap, one bit per code in little-endian
    /// bytes, so the answer does not depend on how wide the kernel's `long`
    /// is, which the text in `/proc/bus/input/devices` does.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `EVIOCGBIT`.
    pub fn supports(file: &File, kind: u16, code: u16) -> io::Result<bool> {
        let mut bitmap = [0_u8; 96];
        let size = u32::try_from(bitmap.len()).unwrap_or(0);
        query_ioctl_bytes(file, eviocgbit(kind, size), &mut bitmap)?;
        let (byte, bit) = (usize::from(code) / 8, usize::from(code) % 8);
        Ok(bitmap.get(byte).is_some_and(|byte| byte & (1 << bit) != 0))
    }

    /// Builds an `EVIOCGKEY` query for a key bitmap of `bytes` bytes.
    ///
    /// # Panics
    ///
    /// Panics when `bytes` cannot fit in the Linux ioctl size field.
    #[must_use]
    pub const fn eviocgkey(bytes: u32) -> u64 {
        assert!(bytes <= 0x3fff);
        ior(b'E', 0x18, bytes)
    }

    /// Reads whether one key is currently held down.
    ///
    /// This is how a listener starts from the truth instead of from whatever
    /// edge happens to arrive first. Waking from suspend, or opening the node
    /// after the magnet is already in place, both give no event at all: the
    /// state changed while nobody was reading. Asking the kernel costs one
    /// ioctl and removes the whole class of bug.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `EVIOCGKEY`.
    pub fn key_is_pressed(file: &File, code: u16) -> io::Result<bool> {
        // The bitmap is one bit per key code, little-endian bytes.
        let mut bitmap = [0_u8; 96];
        let size = u32::try_from(bitmap.len()).unwrap_or(0);
        query_ioctl_bytes(file, eviocgkey(size), &mut bitmap)?;
        let (byte, bit) = (usize::from(code) / 8, usize::from(code) % 8);
        Ok(bitmap.get(byte).is_some_and(|byte| byte & (1 << bit) != 0))
    }

    /// Whether the device has something to read, waiting for it at most
    /// `limit`, or for as long as it takes without one.
    ///
    /// A device that has gone away counts as readable, so that the read that
    /// follows says so.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `poll`.
    #[cfg(unix)]
    pub fn readable(file: &File, limit: Option<Duration>) -> io::Result<bool> {
        use std::os::fd::AsRawFd;

        let wait = limit.map_or(-1, |limit| {
            libc::c_int::try_from(limit.as_millis()).unwrap_or(libc::c_int::MAX)
        });
        loop {
            let mut asked = libc::pollfd {
                fd: file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid `pollfd` is passed with a count of one, and
            // the descriptor is open for as long as `file` is borrowed.
            let answered = unsafe { libc::poll(&mut asked, 1, wait) };
            if answered >= 0 {
                return Ok(answered > 0);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    /// # Errors
    ///
    /// Always, as there is no evdev here.
    #[cfg(not(unix))]
    pub fn readable(_file: &File, _limit: Option<Duration>) -> io::Result<bool> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    /// Current contact state used after an evdev queue overflow.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct TouchSnapshot {
        pub active: bool,
        pub slot: Option<u8>,
    }

    /// Read current contacts after the report boundary following `SYN_DROPPED`.
    /// Prefer `BTN_TOUCH` when declared by the device; otherwise inspect all
    /// tracking IDs on a bounded protocol-B slot device. Never infer release
    /// from a missing backend or an unsupported key.
    ///
    /// # Errors
    /// Returns ioctl errors or refuses devices with no bounded contact query.
    pub fn touch_snapshot(file: &File) -> io::Result<TouchSnapshot> {
        let slot_info = absolute_axis(file, ABS_MT_SLOT).ok();
        let slot = slot_info
            .and_then(|axis| u8::try_from(axis.value).ok())
            .filter(|&slot| slot < 32);
        let mut supported = [0_u8; 96];
        query_ioctl_bytes(file, ior(b'E', 0x21, 96), &mut supported)?;
        if supported[usize::from(BTN_TOUCH) / 8] & (1 << (BTN_TOUCH % 8)) != 0 {
            return Ok(TouchSnapshot {
                active: key_is_pressed(file, BTN_TOUCH)?,
                slot,
            });
        }
        let axis = slot_info.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "touch device has neither BTN_TOUCH nor a slot state query",
            )
        })?;
        if axis.minimum != 0 || !(0..32).contains(&axis.maximum) || slot.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "touch slot range cannot be queried safely",
            ));
        }
        let count = usize::try_from(axis.maximum + 1)
            .map_err(|_| io::Error::other("invalid slot range"))?;
        let mut bytes = vec![0_u8; (count + 1) * 4];
        bytes[..4].copy_from_slice(&i32::from(ABS_MT_TRACKING_ID).to_ne_bytes());
        // A short kernel reply must remain active/unknown, not appear released.
        for value in bytes[4..].chunks_exact_mut(4) {
            value.copy_from_slice(&i32::MAX.to_ne_bytes());
        }
        let length =
            u32::try_from(bytes.len()).map_err(|_| io::Error::other("invalid slot query size"))?;
        query_ioctl_bytes(file, ior(b'E', 0x0a, length), &mut bytes)?;
        let active = bytes[4..]
            .chunks_exact(4)
            .any(|value| i32::from_ne_bytes([value[0], value[1], value[2], value[3]]) >= 0);
        Ok(TouchSnapshot { active, slot })
    }

    /// Queries one evdev absolute-axis descriptor.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `EVIOCGABS`.
    pub fn absolute_axis(file: &File, axis: u16) -> io::Result<InputAbsInfo> {
        query_ioctl(file, eviocgabs(axis))
    }

    /// Queries an evdev device name.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `EVIOCGNAME`.
    pub fn device_name(file: &File) -> io::Result<String> {
        let mut bytes = [0_u8; 256];
        query_ioctl_bytes(file, EVIOCGNAME_256, &mut bytes)?;
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    /// `EVIOCGRAB` takes its argument by value rather than by pointer.
    #[cfg(feature = "device-write")]
    pub const EVIOCGRAB: u64 = super::iow(b'E', 0x90, 4);

    /// Takes or releases exclusive ownership of an input device.
    ///
    /// While grabbed, no other process receives events from this device, which
    /// is how the runtime stops the stock reader from acting on taps meant for
    /// an application. The grab is a property of the open file description, so
    /// the kernel drops it when the file is closed or the process dies for any
    /// reason. There is no state here that can outlive us and nothing a reboot
    /// would need to clean up.
    ///
    /// # Errors
    ///
    /// Returns the kernel error, notably when another process already holds a
    /// grab on the same device.
    #[cfg(feature = "device-write")]
    pub fn set_exclusive(file: &File, exclusive: bool) -> io::Result<()> {
        super::value_ioctl(file, EVIOCGRAB, super::c_int::from(exclusive))
    }
}

pub mod hwtcon {
    use super::{iow, iowr};
    #[cfg(feature = "device-write")]
    use super::{mutating_ioctl, File};
    #[cfg(feature = "device-write")]
    use std::io;

    pub const UPDATE_MODE_PARTIAL: u32 = 0;
    pub const UPDATE_MODE_FULL: u32 = 1;
    pub const WAVEFORM_INIT: u32 = 0;
    pub const WAVEFORM_DU: u32 = 1;
    pub const WAVEFORM_GC16: u32 = 2;
    pub const WAVEFORM_GL16: u32 = 3;
    pub const WAVEFORM_GLR16: u32 = 4;
    pub const WAVEFORM_A2: u32 = 6;
    /// The four waveforms the controller gained with the colour panels: dark
    /// mode GC16 and GL16, and the colour variants of GC16 and GLR16. Whether
    /// a given firmware's waveform file carries them is not knowable from
    /// userland, so the display layer stays on the shared greyscale set and
    /// records these for the day an owner-attended run says otherwise.
    pub const WAVEFORM_GCK16: u32 = 8;
    pub const WAVEFORM_GLKW16: u32 = 9;
    pub const WAVEFORM_GCC16: u32 = 10;
    pub const WAVEFORM_GLRC16: u32 = 11;
    pub const WAVEFORM_AUTO: u32 = 257;

    /// Bits for [`HwtconUpdateData::flags`].
    ///
    /// The controller quantises the framebuffer to the panel's grey levels
    /// when asked, and on a colour panel decides per update whether to drive
    /// the colour filter. Bits `0x7f00` select a colour processing mode; zero
    /// there leaves the choice to the driver's global setting. The
    /// monochrome bit forces a greyscale update whatever the global setting
    /// says, which is what every update from a greyscale surface wants.
    pub const FLAG_DITHER: u32 = 0x1;
    pub const FLAG_MONOCHROME_ONLY: u32 = 0x8000;
    pub const FLAG_COLOUR_FILTER_MASK: u32 = 0x7f00;
    pub const FLAG_COLOUR_FILTER_STANDARD: u32 = 0x100;

    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct HwtconRect {
        pub top: u32,
        pub left: u32,
        pub width: u32,
        pub height: u32,
    }

    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct HwtconUpdateMarkerData {
        pub update_marker: u32,
        pub collision_test: u32,
    }

    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct HwtconUpdateData {
        pub update_region: HwtconRect,
        pub waveform_mode: u32,
        pub update_mode: u32,
        pub update_marker: u32,
        pub flags: u32,
        pub dither_mode: i32,
    }

    const _: [(); 16] = [(); std::mem::size_of::<HwtconRect>()];
    const _: [(); 8] = [(); std::mem::size_of::<HwtconUpdateMarkerData>()];
    const _: [(); 36] = [(); std::mem::size_of::<HwtconUpdateData>()];

    pub const HWTCON_SEND_UPDATE: u64 = iow(b'F', 0x2e, 36);
    pub const HWTCON_WAIT_FOR_UPDATE_COMPLETE: u64 = iowr(b'F', 0x2f, 8);

    /// Submits an HWTCON update. Available only with `device-write`.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `HWTCON_SEND_UPDATE`.
    #[cfg(feature = "device-write")]
    pub fn send_update(file: &File, update: &mut HwtconUpdateData) -> io::Result<()> {
        mutating_ioctl(file, HWTCON_SEND_UPDATE, update)
    }

    /// Waits for the HWTCON marker and returns its collision-test result.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `HWTCON_WAIT_FOR_UPDATE_COMPLETE`.
    #[cfg(feature = "device-write")]
    pub fn wait_for_update_complete(
        file: &File,
        marker: &mut HwtconUpdateMarkerData,
    ) -> io::Result<()> {
        mutating_ioctl(file, HWTCON_WAIT_FOR_UPDATE_COMPLETE, marker)
    }
}

/// The i.MX6 EPDC framebuffer interface, as used by the Kobo Mark 7 devices.
///
/// This is the second display backend beside [`hwtcon`], and the two are more
/// alike than they look. `MediaTek` kept the i.MX ioctl numbering, so both
/// backends send updates on `'F', 0x2e` and wait on `'F', 0x2f`. Two things
/// differ, and both are load-bearing:
///
/// 1. The update struct is 72 bytes here against 36 on hwtcon, because Mark 7
///    takes the v2 layout with `temp`, `dither_mode`, `quant_bit` and an
///    alternate buffer descriptor. The size is encoded in the request number,
///    so the two `SEND_UPDATE` constants are genuinely different values.
/// 2. The waveform *numbers* differ. `GL16` is 5 here and 3 on hwtcon; `A2` is
///    4 here and 6 there. A waveform constant from the wrong backend is a
///    silently wrong picture, not an error.
///
/// The wait request, by contrast, is bit-identical to the hwtcon one: the same
/// number over the same eight-byte marker struct.
///
/// Every declaration here was read out of the Kobo Libra 2's own published
/// kernel source, `include/uapi/linux/mxcfb.h` and
/// `drivers/video/fbdev/mxc/mxc_epdc_v2_fb.c`, rather than reconstructed.
pub mod mxcfb {
    use super::{iow, iowr};
    #[cfg(feature = "device-write")]
    use super::{mutating_ioctl, File};
    #[cfg(feature = "device-write")]
    use std::io;

    pub const UPDATE_MODE_PARTIAL: u32 = 0;
    pub const UPDATE_MODE_FULL: u32 = 1;

    // Defined in the driver rather than the uapi header, at
    // `mxc_epdc_v2_fb.c:204`. Note the ordering difference against hwtcon.
    //
    // These are not the numbers the panel controller itself uses. The driver
    // maps the submitted constant through a table it builds from the waveform
    // file on the device, and sends the hardware's own index on in its place
    // (`mxc_epdc_v2_fb.c:5305`).
    //
    // hwtcon works the same way, through `struct hwtcon_waveform_modes`, so
    // that indirection is not what separates the two backends. What separates
    // them is duller: the two vendors chose different values for the same
    // waveforms, and the ranges overlap, so a constant from the wrong one is
    // accepted and drawn.
    //
    // One consequence of the table being built per device: which hardware
    // waveform a constant reaches depends on the waveform file. `DU`, `GC16`
    // and `GL16` are present in every known table; `GC4` is not dependable.
    pub const WAVEFORM_INIT: u32 = 0;
    pub const WAVEFORM_DU: u32 = 1;
    pub const WAVEFORM_GC16: u32 = 2;
    pub const WAVEFORM_GC4: u32 = 3;
    pub const WAVEFORM_A2: u32 = 4;
    pub const WAVEFORM_GL16: u32 = 5;
    pub const WAVEFORM_GLR16: u32 = 6;
    pub const WAVEFORM_GLD16: u32 = 7;
    pub const WAVEFORM_AUTO: u32 = 257;

    /// Ask the panel controller to use its own ambient temperature reading.
    ///
    /// hwtcon has no equivalent field. Every other known consumer of this
    /// interface sends this value, and nothing here has a better number to
    /// offer, so it is not exposed as a choice.
    pub const TEMP_USE_AMBIENT: i32 = 0x1000;

    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct MxcfbRect {
        pub top: u32,
        pub left: u32,
        pub width: u32,
        pub height: u32,
    }

    /// The marker half of the interface, identical in layout and in request
    /// number to [`hwtcon::HwtconUpdateMarkerData`](super::hwtcon::HwtconUpdateMarkerData).
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct MxcfbUpdateMarkerData {
        pub update_marker: u32,
        pub collision_test: u32,
    }

    /// An alternate source buffer for an update, addressed physically.
    ///
    /// Nothing here uses it: updates always come from the framebuffer itself,
    /// so every field stays zero. It exists because it occupies the last 28
    /// bytes of the update struct, and the struct's size is part of the ioctl
    /// request number.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct MxcfbAltBufferData {
        pub phys_addr: u32,
        pub width: u32,
        pub height: u32,
        pub alt_update_region: MxcfbRect,
    }

    /// The Mark 7 update descriptor, `mxcfb_update_data_v2` in the kernel.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct MxcfbUpdateData {
        pub update_region: MxcfbRect,
        pub waveform_mode: u32,
        pub update_mode: u32,
        pub update_marker: u32,
        pub temp: i32,
        pub flags: u32,
        pub dither_mode: i32,
        pub quant_bit: i32,
        pub alt_buffer_data: MxcfbAltBufferData,
    }

    const _: [(); 16] = [(); std::mem::size_of::<MxcfbRect>()];
    const _: [(); 8] = [(); std::mem::size_of::<MxcfbUpdateMarkerData>()];
    const _: [(); 28] = [(); std::mem::size_of::<MxcfbAltBufferData>()];
    const _: [(); 72] = [(); std::mem::size_of::<MxcfbUpdateData>()];

    pub const MXCFB_SEND_UPDATE: u64 = iow(b'F', 0x2e, 72);
    pub const MXCFB_WAIT_FOR_UPDATE_COMPLETE: u64 = iowr(b'F', 0x2f, 8);

    /// Submits an EPDC update. Available only with `device-write`.
    ///
    /// The request is declared write-only by the kernel header, but the driver
    /// copies the descriptor back to user space, so it is passed mutably.
    /// `update.waveform_mode` is overwritten in the process: what comes back
    /// is the panel's own waveform number, not the constant that went in
    /// (`mxc_epdc_v2_fb.c:5486`, "Pass selected waveform mode back to user").
    /// Nothing here reads it back, but a caller that compared the field
    /// against a `WAVEFORM_` constant after the call would find they differ.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `MXCFB_SEND_UPDATE`.
    #[cfg(feature = "device-write")]
    pub fn send_update(file: &File, update: &mut MxcfbUpdateData) -> io::Result<()> {
        mutating_ioctl(file, MXCFB_SEND_UPDATE, update)
    }

    /// Waits for the EPDC marker and returns its collision-test result.
    ///
    /// # Errors
    ///
    /// Returns the kernel error from `MXCFB_WAIT_FOR_UPDATE_COMPLETE`.
    #[cfg(feature = "device-write")]
    pub fn wait_for_update_complete(
        file: &File,
        marker: &mut MxcfbUpdateMarkerData,
    ) -> io::Result<()> {
        mutating_ioctl(file, MXCFB_WAIT_FOR_UPDATE_COMPLETE, marker)
    }
}

/// Kernel isolation applied to an application immediately before it starts.
///
/// Device applications are ordinary static binaries, but they are not trusted
/// with the daemon's root identity or view of the filesystem. The daemon
/// prepares a root-owned directory containing only that binary and its Unix
/// socket, then this enters it, drops all supplementary groups and changes to
/// an unprivileged identity of the application's own, so two applications
/// hosted at once are kept apart by the kernel's ordinary permission checks as
/// firmly as either is kept from the runtime. The application's address space
/// is capped and it is first in line for the out-of-memory killer, so one that
/// outgrows the reader fails alone instead of taking the panel with it. A
/// seccomp filter permits local Unix sockets, refuses network sockets and
/// `bpf`, and prevents descendants from escaping their process group. If
/// seccomp is unavailable, a private network namespace provides the network
/// boundary instead. Older ARM vendor kernels that expose neither use a
/// userspace syscall filter built from the same table. The tests hold the
/// two to the same verdicts.
pub mod sandbox {
    #[cfg(target_os = "linux")]
    use std::fs;
    use std::io;
    #[cfg(target_os = "linux")]
    use std::os::unix::fs::MetadataExt;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    use std::process::Child;
    use std::process::Command;

    #[cfg(target_os = "linux")]
    use std::ffi::CString;
    #[cfg(target_os = "linux")]
    use std::os::unix::ffi::OsStrExt;
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    use std::sync::atomic::{AtomicBool, Ordering};
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    use std::sync::{Arc, Mutex};
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    use std::thread;
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    use std::time::{Duration, Instant};

    /// The first identity an application may run as.
    ///
    /// Every hosted application gets a user and group id of its own from a
    /// short range above this, chosen by the runtime from the slots nothing
    /// alive is using. Sharing one `nobody` identity, as applications used
    /// to, left the kernel no reason to refuse one application a `kill` or a
    /// `ptrace` aimed at another: same user, same rights, and the seccomp
    /// program below never named either call. The range sits far above any
    /// account a Kobo's own password file carries.
    pub const IDENTITY_BASE: u32 = 60_000;

    /// How many identities the runtime may hand out at once. More than it
    /// ever hosts, so a slot is not reused while the process that last held
    /// it may still be on its way out.
    pub const IDENTITY_SLOTS: u32 = 16;

    /// The most address space one application may map.
    ///
    /// The reader has half a gigabyte and one core, shared between the runtime
    /// that keeps the panel answering and every application it hosts. Without
    /// a ceiling an application that leaks, or decodes one enormous picture,
    /// takes the device down with it and the owner waits for the watchdog.
    /// With one, the application's own allocation fails first. A quarter of
    /// the machine is generous: the largest picture an application decodes is
    /// a few tens of megabytes, and applications are single-threaded, so no
    /// thread stacks count against it.
    #[cfg(any(target_os = "linux", test))]
    const APPLICATION_ADDRESS_SPACE: u64 = 256 * 1024 * 1024;

    /// The same on a reader that has swap. A web page with many scripts and
    /// pictures comes to more than the above, and what it has not touched for
    /// a while is then kept at two fifths of its size, see [`crate::swap`].
    /// Half as much again still leaves the runtime what it needs.
    #[cfg(any(target_os = "linux", test))]
    const WITH_SWAP: u64 = 384 * 1024 * 1024;

    /// What an application may map on a reader whose `/proc/swaps` says this.
    #[cfg(any(target_os = "linux", test))]
    fn address_space(swaps: &str) -> u64 {
        if crate::swap::swap_listed(swaps) {
            WITH_SWAP
        } else {
            APPLICATION_ADDRESS_SPACE
        }
    }

    /// What the out-of-memory killer is told about an application: the
    /// highest preference there is. When memory runs out anyway it is an
    /// application that goes, never the runtime hosting it. Written before the
    /// identity drop, after which the application may only raise it further.
    #[cfg(target_os = "linux")]
    const OOM_SCORE_ADJ: &[u8] = b"1000";
    #[cfg(target_os = "linux")]
    const OOM_SCORE_ADJ_PATH: &std::ffi::CStr = c"/proc/self/oom_score_adj";

    /// Prepared, allocation-free state for a post-fork sandbox transition.
    pub struct Sandbox {
        #[cfg(target_os = "linux")]
        root: CString,
        /// The user and group id the application runs as.
        #[cfg(target_os = "linux")]
        identity: libc::uid_t,
        /// The most address space it may map.
        #[cfg(target_os = "linux")]
        room: libc::rlim_t,
        /// The seccomp program, assembled before the fork so that entering the
        /// sandbox allocates nothing.
        #[cfg(target_os = "linux")]
        program: [libc::sock_filter; PROGRAM_LEN],
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        trace_syscalls: bool,
    }

    impl Sandbox {
        /// Prepares a sandbox rooted at `root` for the application that will
        /// run in identity slot `slot`.
        ///
        /// # Errors
        ///
        /// Refuses a path containing a NUL byte and a slot that is not below
        /// [`IDENTITY_SLOTS`].
        pub fn new(root: &Path, slot: u32) -> io::Result<Self> {
            if slot >= IDENTITY_SLOTS {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "sandbox identity slot is out of range",
                ));
            }
            #[cfg(target_os = "linux")]
            {
                let root = CString::new(root.as_os_str().as_bytes()).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "sandbox path has NUL")
                })?;
                let program =
                    boundary_program(&denied_syscalls(), LOCAL_SOCKET_FAMILY).map(|instruction| {
                        libc::sock_filter {
                            code: instruction.code,
                            jt: instruction.jt,
                            jf: instruction.jf,
                            k: instruction.k,
                        }
                    });
                Ok(Self {
                    root,
                    identity: IDENTITY_BASE + slot,
                    room: address_space(
                        &std::fs::read_to_string("/proc/swaps").unwrap_or_default(),
                    ) as libc::rlim_t,
                    program,
                    #[cfg(target_arch = "arm")]
                    // Kobo's 4.1 i.MX6SLL kernel exposes neither seccomp BPF
                    // nor network namespaces, and only there does the child
                    // need the ptrace fallback. The MediaTek 4.9 kernel has
                    // the filter without the namespaces. Tracing it as well
                    // refused nothing more and stopped the application twice
                    // for every call it made, which took 44 microseconds a
                    // call on a Clara BW where the filter takes one.
                    trace_syscalls: !filter_available()
                        && !Path::new("/proc/self/ns/net").exists(),
                })
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = root;
                Ok(Self {})
            }
        }

        /// The single PDF worker must never share an identity with a running app.
        ///
        /// # Errors
        /// Returns an error if the jail path contains a NUL byte.
        #[cfg(target_os = "linux")]
        pub fn pdf_worker(root: &Path) -> io::Result<Self> {
            let mut sandbox = Self::new(root, 0)?;
            sandbox.identity = IDENTITY_BASE + IDENTITY_SLOTS;
            Ok(sandbox)
        }

        /// Configures `command` to enter this sandbox after fork and before
        /// exec. Keeping the unsafe hook inside the ABI crate means callers
        /// cannot accidentally run the transition in their own process.
        pub fn configure(self, command: &mut Command) -> bool {
            #[cfg(target_os = "linux")]
            let trace_syscalls = {
                #[cfg(target_arch = "arm")]
                {
                    self.trace_syscalls
                }
                #[cfg(not(target_arch = "arm"))]
                {
                    false
                }
            };
            #[cfg(target_os = "linux")]
            // SAFETY: Command runs this only in the freshly forked child. The
            // prepared sandbox owns every byte the closure reads.
            unsafe {
                command.pre_exec(move || self.enter());
            }
            #[cfg(all(unix, not(target_os = "linux")))]
            {
                let _ = self;
                command.process_group(0);
            }
            #[cfg(windows)]
            {
                // There is no fork/exec boundary to hook on Windows, so the
                // sandbox transition cannot run. The caller treats the false
                // return as "no sandbox" and spawns unsandboxed instead, which
                // is the honest answer rather than a pretend boundary.
                let _ = &self;
                let _ = command;
            }
            #[cfg(target_os = "linux")]
            {
                trace_syscalls
            }
            #[cfg(not(target_os = "linux"))]
            {
                false
            }
        }

        /// Enters the prepared sandbox in the freshly forked child.
        ///
        /// # Errors
        ///
        /// Returns the operating system's error when any step of the descent
        /// is refused: the process group, the memory ceiling, the standing
        /// with the out-of-memory killer, the root change, the privilege
        /// ceiling, the syscall filter or the identity drop.
        ///
        /// # Safety
        ///
        /// This must only run from `Command::pre_exec`: it changes the process
        /// root, identity, process group, resource limits and syscall policy
        /// irreversibly, and it calls nothing that is unsafe between a fork
        /// and an exec.
        #[cfg(target_os = "linux")]
        pub unsafe fn enter(&self) -> io::Result<()> {
            if libc::setpgid(0, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            let ceiling = libc::rlimit {
                rlim_cur: self.room,
                rlim_max: self.room,
            };
            if libc::setrlimit(libc::RLIMIT_AS, &raw const ceiling) < 0 {
                return Err(io::Error::last_os_error());
            }
            // Before the root changes: procfs is not in the jail.
            prefer_for_oom_kill()?;
            if libc::chroot(self.root.as_ptr()) < 0 || libc::chdir(c"/".as_ptr()) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            let filter = install_filter(&self.program);
            #[cfg(target_arch = "arm")]
            if self.trace_syscalls {
                if libc::ptrace(
                    libc::PTRACE_TRACEME,
                    0,
                    std::ptr::null_mut::<libc::c_void>(),
                    std::ptr::null_mut::<libc::c_void>(),
                ) < 0
                {
                    return Err(io::Error::last_os_error());
                }
            } else if filter.is_err() && libc::unshare(libc::CLONE_NEWNET) < 0 {
                return Err(io::Error::last_os_error());
            }
            #[cfg(not(target_arch = "arm"))]
            if filter.is_err() && libc::unshare(libc::CLONE_NEWNET) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::setgroups(0, std::ptr::null()) < 0
                || libc::setgid(self.identity) < 0
                || libc::setuid(self.identity) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    /// Puts the application first in line for the out-of-memory killer.
    ///
    /// # Safety
    ///
    /// Runs in the forked child before `exec`, so it uses only calls that are
    /// safe there: open, write and close, with nothing allocated.
    #[cfg(target_os = "linux")]
    unsafe fn prefer_for_oom_kill() -> io::Result<()> {
        let file = libc::open(
            OOM_SCORE_ADJ_PATH.as_ptr(),
            libc::O_WRONLY | libc::O_CLOEXEC,
        );
        if file < 0 {
            return Err(io::Error::last_os_error());
        }
        let written = libc::write(file, OOM_SCORE_ADJ.as_ptr().cast(), OOM_SCORE_ADJ.len());
        let outcome = if usize::try_from(written).ok() == Some(OOM_SCORE_ADJ.len()) {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        };
        libc::close(file);
        outcome
    }

    /// A userspace syscall filter for ARM vendor kernels without seccomp BPF
    /// or network namespaces.
    ///
    /// `PTRACE_TRACEME` stops the child on successful `exec`, before its first
    /// application instruction. The tracer then refuses exactly the escape
    /// syscalls the seccomp program refuses. `PTRACE_O_EXITKILL` also means an
    /// application cannot outlive the runtime that enforces its policy.
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    pub struct SyscallTrace {
        state: Arc<TraceState>,
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    #[derive(Default)]
    struct TraceState {
        detached: AtomicBool,
        failure: Mutex<Option<String>>,
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    impl SyscallTrace {
        /// Starts `command` on its tracing thread and lets it run under the
        /// legacy syscall policy.
        ///
        /// `PTRACE_TRACEME` makes the thread that forks the application its
        /// tracer. Starting the command here, rather than moving an already
        /// started child onto a worker, preserves that kernel relationship.
        ///
        /// # Errors
        ///
        /// Returns an error when the tracing thread, application process or
        /// ptrace policy cannot be started.
        pub fn spawn(mut command: Command) -> io::Result<(Child, Self)> {
            let state = Arc::new(TraceState::default());
            let finished = Arc::clone(&state);
            let (sender, receiver) = std::sync::mpsc::sync_channel(1);
            thread::Builder::new()
                .name("cobalt-syscall-trace".to_owned())
                .spawn(move || {
                    let mut child = match command.spawn() {
                        Ok(child) => child,
                        Err(error) => {
                            let _ignored = sender.send(Err(error));
                            finished.detached.store(true, Ordering::Release);
                            return;
                        }
                    };
                    let pid = match begin_trace(child.id()) {
                        Ok(pid) => pid,
                        Err(error) => {
                            let error = abort_failure(child.id(), error);
                            let _ignored = child.wait();
                            let _ignored = sender.send(Err(error));
                            finished.detached.store(true, Ordering::Release);
                            return;
                        }
                    };
                    match sender.send(Ok(child)) {
                        Ok(()) => {
                            if let Err(error) = trace_child(pid) {
                                let error =
                                    abort_failure(u32::try_from(pid).unwrap_or_default(), error);
                                *finished
                                    .failure
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                    Some(error.to_string());
                            }
                        }
                        Err(error) => {
                            let _ignored = abort_trace(u32::try_from(pid).unwrap_or_default());
                            if let Ok(mut child) = error.0 {
                                let _ignored = child.wait();
                            }
                        }
                    }
                    finished.detached.store(true, Ordering::Release);
                })?;
            let child = receiver.recv().map_err(|_| {
                io::Error::other("sandbox syscall tracer stopped before application launch")
            })??;
            Ok((child, Self { state }))
        }

        /// Whether the tracer has released the process for ordinary reaping.
        #[must_use]
        pub fn is_detached(&self) -> bool {
            self.state.detached.load(Ordering::Acquire)
        }

        /// The reason syscall supervision failed, if it ended abnormally.
        #[must_use]
        pub fn failure(&self) -> Option<String> {
            self.state
                .failure
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }

        /// Waits briefly for a terminating child to leave the tracing stop.
        pub fn wait_until_detached(&self, timeout: Duration) {
            let deadline = Instant::now() + timeout;
            while !self.is_detached() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn begin_trace(pid: u32) -> io::Result<i32> {
        let pid = i32::try_from(pid).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "child pid does not fit pid_t")
        })?;
        let mut status = 0;
        if unsafe { libc::waitpid(pid, &raw mut status, 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        if !libc::WIFSTOPPED(status) || libc::WSTOPSIG(status) != libc::SIGTRAP {
            return Err(io::Error::other(
                "sandboxed child did not stop at its exec boundary",
            ));
        }
        let options = libc::PTRACE_O_TRACESYSGOOD
            | libc::PTRACE_O_TRACEFORK
            | libc::PTRACE_O_TRACEVFORK
            | libc::PTRACE_O_TRACECLONE
            | libc::PTRACE_O_TRACEEXIT
            | libc::PTRACE_O_EXITKILL;
        ptrace_value(libc::PTRACE_SETOPTIONS, pid, options)?;
        ptrace_syscall(pid, 0)?;
        Ok(pid)
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn abort_trace(pid: u32) -> io::Result<()> {
        let pid = i32::try_from(pid).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "child pid does not fit pid_t")
        })?;
        ptrace_value(libc::PTRACE_KILL, pid, 0)
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn abort_failure(pid: u32, failure: io::Error) -> io::Error {
        match abort_trace(pid) {
            Ok(()) => failure,
            Err(abort) => io::Error::other(format!(
                "{failure}; also failed to kill the stopped tracee: {abort}"
            )),
        }
    }

    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    #[derive(Clone, Copy, Default)]
    #[repr(C)]
    struct ArmRegisters {
        r0: u32,
        r1: u32,
        r2: u32,
        r3: u32,
        r4: u32,
        r5: u32,
        r6: u32,
        r7: u32,
        r8: u32,
        r9: u32,
        r10: u32,
        frame_pointer: u32,
        intra_procedure: u32,
        stack_pointer: u32,
        link_register: u32,
        program_counter: u32,
        status: u32,
        original_r0: u32,
    }

    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    struct SyscallStopState {
        entering: bool,
        denied: bool,
    }

    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    impl Default for SyscallStopState {
        fn default() -> Self {
            Self {
                entering: true,
                denied: false,
            }
        }
    }

    /// `getpid`, which runs in place of a refused call.
    ///
    /// Minus one would name no call at all, and a kernel that knows how to
    /// skip a call returns from that one without the stop its result is
    /// written at. The application then read whatever was left in the
    /// register instead of an error, and could wait for good on a thread that
    /// was never started. A call that runs is followed by its stop on every
    /// kernel.
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    const HARMLESS_SYSCALL: i32 = 20;

    /// Inspects, rewrites and resumes one syscall stop as a single operation.
    /// An inspection or rewrite failure must leave the tracee stopped:
    /// resuming after a failed entry rewrite could execute a denied syscall.
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    fn advance_syscall_stop<Get, Set, SetSyscall, Denied, Resume>(
        state: &mut SyscallStopState,
        mut get_registers: Get,
        mut set_registers: Set,
        set_syscall: SetSyscall,
        syscall_is_denied: Denied,
        resume: Resume,
    ) -> io::Result<()>
    where
        Get: FnMut() -> io::Result<ArmRegisters>,
        Set: FnMut(&ArmRegisters) -> io::Result<()>,
        SetSyscall: FnOnce(i32) -> io::Result<()>,
        Denied: FnOnce(u32, u32) -> bool,
        Resume: FnOnce() -> io::Result<()>,
    {
        if state.entering {
            let registers = get_registers()?;
            state.denied = syscall_is_denied(registers.r7, registers.r0);
            if state.denied {
                // ARM copies r7 into thread_info::syscall before this stop and
                // dispatches from that field afterward. PTRACE_SET_SYSCALL is
                // the architecture's only operation for changing the pending
                // call; writing r7 here changes merely the saved user register.
                set_syscall(HARMLESS_SYSCALL)?;
            }
        } else if state.denied {
            let mut registers = get_registers()?;
            registers.r0 = u32::from_ne_bytes((-libc::EPERM).to_ne_bytes());
            set_registers(&registers)?;
        }
        state.entering = !state.entering;
        resume()
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn trace_child(pid: i32) -> io::Result<()> {
        let mut syscall_state = SyscallStopState::default();
        loop {
            let mut status = 0;
            if unsafe { libc::waitpid(pid, &raw mut status, 0) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(io::Error::other(format!(
                    "wait for sandboxed syscall stop: {error}"
                )));
            }
            if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
                return Ok(());
            }
            if !libc::WIFSTOPPED(status) {
                continue;
            }
            let signal = libc::WSTOPSIG(status);
            let event = u32::try_from(status).unwrap_or_default() >> 16;
            if signal == libc::SIGTRAP && event == libc::PTRACE_EVENT_EXIT as u32 {
                return ptrace_value(libc::PTRACE_DETACH, pid, 0)
                    .map_err(|error| io::Error::other(format!("detach exiting tracee: {error}")));
            }
            if signal == libc::SIGTRAP
                && [
                    libc::PTRACE_EVENT_FORK,
                    libc::PTRACE_EVENT_VFORK,
                    libc::PTRACE_EVENT_CLONE,
                ]
                .into_iter()
                .any(|kind| u32::try_from(kind).ok() == Some(event))
            {
                let descendant = ptrace_event_message(pid).map_or_else(
                    |error| format!("unreadable descendant pid ({error})"),
                    |descendant| {
                        let _ignored = abort_trace(descendant);
                        descendant.to_string()
                    },
                );
                return Err(io::Error::other(format!(
                    "denied process creation executed and produced descendant {descendant}"
                )));
            }
            if signal == (libc::SIGTRAP | 0x80) {
                advance_syscall_stop(
                    &mut syscall_state,
                    || get_registers(pid),
                    |registers| set_registers(pid, registers),
                    |number| set_syscall(pid, number),
                    syscall_is_denied,
                    || ptrace_syscall(pid, 0),
                )
                .map_err(|error| {
                    io::Error::other(format!("advance sandboxed syscall stop: {error}"))
                })?;
                continue;
            }
            let delivered = if signal == libc::SIGSTOP || signal == libc::SIGTRAP {
                0
            } else {
                signal
            };
            ptrace_syscall(pid, delivered).map_err(|error| {
                io::Error::other(format!("resume sandboxed signal stop: {error}"))
            })?;
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn syscall_is_denied(number: u32, first_argument: u32) -> bool {
        refused(
            &denied_syscalls(),
            number,
            first_argument,
            LOCAL_SOCKET_FAMILY,
        )
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn get_registers(pid: i32) -> io::Result<ArmRegisters> {
        let mut registers = ArmRegisters::default();
        let result = unsafe {
            libc::ptrace(
                libc::PTRACE_GETREGS,
                pid,
                std::ptr::null_mut::<libc::c_void>(),
                std::ptr::from_mut(&mut registers).cast::<libc::c_void>(),
            )
        };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(registers)
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn set_registers(pid: i32, registers: &ArmRegisters) -> io::Result<()> {
        let result = unsafe {
            libc::ptrace(
                libc::PTRACE_SETREGS,
                pid,
                std::ptr::null_mut::<libc::c_void>(),
                std::ptr::from_ref(registers)
                    .cast_mut()
                    .cast::<libc::c_void>(),
            )
        };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn set_syscall(pid: i32, number: i32) -> io::Result<()> {
        // PTRACE_SET_SYSCALL is ARM-specific and libc does not expose it on
        // every build host. Its stable UAPI request number is 23.
        const PTRACE_SET_SYSCALL: libc::c_int = 23;
        ptrace_value(PTRACE_SET_SYSCALL, pid, number)
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn ptrace_event_message(pid: i32) -> io::Result<u32> {
        let mut message: libc::c_ulong = 0;
        let result = unsafe {
            libc::ptrace(
                libc::PTRACE_GETEVENTMSG,
                pid,
                std::ptr::null_mut::<libc::c_void>(),
                std::ptr::from_mut(&mut message).cast::<libc::c_void>(),
            )
        };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(message)
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn ptrace_value(request: libc::c_int, pid: i32, value: libc::c_int) -> io::Result<()> {
        let result =
            unsafe { libc::ptrace(request, pid, std::ptr::null_mut::<libc::c_void>(), value) };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn ptrace_syscall(pid: i32, signal: i32) -> io::Result<()> {
        ptrace_value(libc::PTRACE_SYSCALL, pid, signal)
    }

    /// Whether the current process has the privilege required to prepare and
    /// enter a device sandbox. Development-host runs are already non-root and
    /// keep their ordinary filesystem so local examples remain easy to run.
    #[must_use]
    pub fn is_root() -> bool {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: `geteuid` takes no pointers and has no failure mode.
            unsafe { libc::geteuid() == 0 }
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// One classic BPF instruction, laid out as `struct sock_filter` is on
    /// every Linux target. It is a type of this crate's own rather than the
    /// libc one so the program can be assembled, read back and run on a
    /// development host that has no seccomp to hand it to.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Instruction {
        pub code: u16,
        pub jt: u8,
        pub jf: u8,
        pub k: u32,
    }

    /// Disable unprivileged BPF for the rest of this boot. Only a device
    /// session calls this, before the first application starts. The per-app
    /// filter is independent of this optional kernel setting.
    ///
    /// # Errors
    /// Returns an error if a present setting cannot be read or changed.
    #[cfg(all(target_os = "linux", feature = "device-write"))]
    pub fn disable_unprivileged_bpf() -> io::Result<()> {
        disable_bpf_at(Path::new("/proc/sys/kernel/unprivileged_bpf_disabled"))
    }

    #[cfg(any(test, all(target_os = "linux", feature = "device-write")))]
    fn disable_bpf_at(path: &Path) -> io::Result<()> {
        use std::io::Write;

        match std::fs::read_to_string(path) {
            // Some vendor kernels do not expose this switch.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(value) => match value.trim() {
                "1" => Ok(()),
                "0" | "2" => std::fs::OpenOptions::new()
                    .write(true)
                    .open(path)?
                    .write_all(b"1\n"),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unknown unprivileged BPF setting",
                )),
            },
        }
    }

    /// The syscall numbers the network and process boundary refuses.
    ///
    /// Carried as a value because the numbers differ by architecture, and
    /// some architectures have no number at all for some of these calls. A
    /// call the target lacks is given [`NO_SUCH_SYSCALL`], which matches
    /// nothing, so the program keeps its shape everywhere.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct DeniedSyscalls {
        /// Refused unless its first argument is the local socket family.
        pub socket: u32,
        /// The multiplexer old ABIs reach `socket` through. Its arguments
        /// live behind a pointer the kernel program cannot follow, so it is
        /// refused outright.
        pub socketcall: u32,
        pub setsid: u32,
        pub setpgid: u32,
        pub unshare: u32,
        pub setns: u32,
        pub fork: u32,
        pub vfork: u32,
        pub clone: u32,
        pub clone3: u32,
        pub bpf: u32,
    }

    impl DeniedSyscalls {
        /// The calls refused whatever their arguments, in program order.
        const fn unconditional(&self) -> [u32; UNCONDITIONAL_DENIALS] {
            [
                self.setsid,
                self.setpgid,
                self.unshare,
                self.setns,
                self.fork,
                self.vfork,
                self.clone,
                self.clone3,
                self.bpf,
                self.socketcall,
            ]
        }
    }

    /// A syscall number no kernel will ever report: the slot for a call the
    /// target architecture does not have.
    pub const NO_SUCH_SYSCALL: u32 = u32::MAX;

    /// `AF_UNIX`, the one socket family an application may open: its socket
    /// to the runtime is one. Linux has given it this number on every
    /// architecture since the beginning, and a test checks it against libc.
    pub const LOCAL_SOCKET_FAMILY: u32 = 1;

    /// `SECCOMP_RET_ALLOW`.
    pub const ALLOW: u32 = 0x7fff_0000;
    /// `SECCOMP_RET_ERRNO` carrying `EPERM`: the call fails as if the
    /// application lacked the right, which is the truth of it.
    pub const REFUSE: u32 = 0x0005_0000 | 1;

    /// `BPF_LD | BPF_W | BPF_ABS`: load a word of the syscall record.
    const LD_W_ABS: u16 = 0x20;
    /// `BPF_JMP | BPF_JEQ | BPF_K`: compare with a constant and skip ahead.
    const JMP_JEQ_K: u16 = 0x15;
    /// `BPF_RET | BPF_K`: return a verdict.
    const RET_K: u16 = 0x06;
    /// Where `seccomp_data` keeps the syscall number and the first argument.
    /// The targets this workspace supports are all little-endian, so the low
    /// word of the 64-bit argument is the one at its offset.
    const NUMBER_OFFSET: u32 = 0;
    const FIRST_ARGUMENT_OFFSET: u32 = 16;

    // The program's layout, written out once so that every relative jump is
    // computed from it rather than counted by hand. Dropping or adding an
    // instruction used to silently retarget every jump above it.
    const UNCONDITIONAL_DENIALS: usize = 10;
    const LOAD_NUMBER: usize = 0;
    const SOCKET: usize = 1;
    const FIRST_UNCONDITIONAL: usize = 2;
    const ALLOW_ANY: usize = FIRST_UNCONDITIONAL + UNCONDITIONAL_DENIALS;
    const LOAD_FAMILY: usize = ALLOW_ANY + 1;
    const FAMILY: usize = LOAD_FAMILY + 1;
    const REFUSE_CALL: usize = FAMILY + 1;
    const ALLOW_LOCAL: usize = REFUSE_CALL + 1;
    /// The program's length, fixed so that it can be held inline and handed
    /// to the kernel without an allocation after the fork.
    pub const PROGRAM_LEN: usize = ALLOW_LOCAL + 1;

    /// Assembles the seccomp program that puts a network and process boundary
    /// around an application.
    ///
    /// The tests run it through an interpreter and hold it to the verdicts of
    /// [`refused`], the function the ptrace supervisor applies on kernels
    /// without seccomp: one table, two enforcers, and a check that they agree
    /// on every syscall number.
    #[must_use]
    pub fn boundary_program(
        denied: &DeniedSyscalls,
        local_family: u32,
    ) -> [Instruction; PROGRAM_LEN] {
        let load = |offset| Instruction {
            code: LD_W_ABS,
            jt: 0,
            jf: 0,
            k: offset,
        };
        let verdict = |value| Instruction {
            code: RET_K,
            jt: 0,
            jf: 0,
            k: value,
        };
        // A jump at `from` that lands on `to` when the loaded word equals `k`
        // and falls through otherwise. An offset a byte cannot hold becomes
        // one the kernel refuses, so a mistake in the layout fails the launch
        // rather than loosening the boundary.
        let jump_if = |from: usize, to: usize, k: u32| Instruction {
            code: JMP_JEQ_K,
            jt: u8::try_from(to - from - 1).unwrap_or(u8::MAX),
            jf: 0,
            k,
        };

        let mut program = [verdict(REFUSE); PROGRAM_LEN];
        program[LOAD_NUMBER] = load(NUMBER_OFFSET);
        program[SOCKET] = jump_if(SOCKET, LOAD_FAMILY, denied.socket);
        for (slot, number) in denied.unconditional().into_iter().enumerate() {
            let at = FIRST_UNCONDITIONAL + slot;
            program[at] = jump_if(at, REFUSE_CALL, number);
        }
        program[ALLOW_ANY] = verdict(ALLOW);
        program[LOAD_FAMILY] = load(FIRST_ARGUMENT_OFFSET);
        program[FAMILY] = jump_if(FAMILY, ALLOW_LOCAL, local_family);
        program[REFUSE_CALL] = verdict(REFUSE);
        program[ALLOW_LOCAL] = verdict(ALLOW);
        program
    }

    /// The decision the program makes, as a function.
    ///
    /// This is what the ptrace supervisor applies on kernels without seccomp,
    /// and what the tests hold the program to.
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    fn refused(
        denied: &DeniedSyscalls,
        number: u32,
        first_argument: u32,
        local_family: u32,
    ) -> bool {
        (number == denied.socket && first_argument != local_family)
            || denied.unconditional().contains(&number)
    }

    /// The table for the kernel this process runs on.
    #[cfg(target_os = "linux")]
    fn denied_syscalls() -> DeniedSyscalls {
        /// A syscall number as the 32-bit value a BPF instruction holds. Every
        /// number this table names is far below the ceiling; the fallback is
        /// the slot for a call the target lacks.
        fn syscall(number: libc::c_long) -> u32 {
            u32::try_from(number).unwrap_or(NO_SUCH_SYSCALL)
        }

        // Some architectures have no fork or vfork syscall at all, and libc
        // defines no number for them: the C library implements both by calling
        // clone, which this table refuses in its own right. The device is
        // armv7, where both numbers exist. This arm exists only so the
        // workspace builds on such a development machine, arm64 Linux being
        // the one people actually hit. The list names the architectures that
        // lack the calls, so that an unlisted future one fails to compile here
        // rather than quietly dropping two entries from the table.
        #[cfg(any(
            target_arch = "aarch64",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        ))]
        let (fork, vfork) = (NO_SUCH_SYSCALL, NO_SUCH_SYSCALL);
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        let (fork, vfork) = (syscall(libc::SYS_fork), syscall(libc::SYS_vfork));

        DeniedSyscalls {
            socket: syscall(libc::SYS_socket),
            socketcall: socketcall_number(),
            setsid: syscall(libc::SYS_setsid),
            setpgid: syscall(libc::SYS_setpgid),
            unshare: syscall(libc::SYS_unshare),
            setns: syscall(libc::SYS_setns),
            fork,
            vfork,
            clone: syscall(libc::SYS_clone),
            clone3: syscall(libc::SYS_clone3),
            bpf: syscall(libc::SYS_bpf),
        }
    }

    /// `socketcall` on 32-bit ARM, where the kernel might still answer it.
    ///
    /// The number is 102. The EABI syscall table lists the call as obsolete
    /// and answers it with `ENOSYS`, which is why neither the C library
    /// headers nor the `libc` crate define a constant for it there. A kernel
    /// built with `CONFIG_OABI_COMPAT` still dispatches an old-ABI trap
    /// carrying that number to the multiplexer, and the configuration of
    /// every firmware's kernel is not something this crate can inspect.
    /// Refusing the number costs one instruction; being sure would cost a
    /// kernel configuration per device.
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    const fn socketcall_number() -> u32 {
        102
    }

    /// 32-bit x86 keeps `socketcall` as an ordinary call, and libc names it.
    #[cfg(all(target_os = "linux", target_arch = "x86"))]
    fn socketcall_number() -> u32 {
        u32::try_from(libc::SYS_socketcall).unwrap_or(NO_SUCH_SYSCALL)
    }

    /// Everywhere else the multiplexer does not exist.
    #[cfg(all(
        target_os = "linux",
        not(any(target_arch = "arm", target_arch = "x86"))
    ))]
    const fn socketcall_number() -> u32 {
        NO_SUCH_SYSCALL
    }

    /// Installs the boundary program as this process's seccomp filter.
    ///
    /// # Safety
    ///
    /// Must only run from `Command::pre_exec`: the filter is irreversible.
    #[cfg(target_os = "linux")]
    unsafe fn install_filter(program: &[libc::sock_filter; PROGRAM_LEN]) -> io::Result<()> {
        let filter = libc::sock_fprog {
            len: u16::try_from(PROGRAM_LEN).unwrap_or(u16::MAX),
            filter: program.as_ptr().cast_mut(),
        };
        if libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            std::ptr::from_ref(&filter),
        ) < 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Puts the boundary's list of refused calls on `command` without root,
    /// for [`crate::rehearsal`]. Making one ends the process with `SIGSYS`,
    /// where on a reader the call fails: nothing would say so on a computer.
    ///
    /// A kernel without the filter starts the command as it is.
    #[cfg(target_os = "linux")]
    pub(crate) fn end_on_a_refused_call(command: &mut Command) {
        const END: u32 = 0x8000_0000;
        let program =
            boundary_program(&denied_syscalls(), LOCAL_SOCKET_FAMILY).map(|instruction| {
                libc::sock_filter {
                    code: instruction.code,
                    jt: instruction.jt,
                    jf: instruction.jf,
                    k: if instruction.code == RET_K && instruction.k == REFUSE {
                        END
                    } else {
                        instruction.k
                    },
                }
            });
        // SAFETY: Command runs this only in the freshly forked child, and it
        // makes two system calls on memory the closure owns.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 {
                    let _ = install_filter(&program);
                }
                Ok(())
            });
        }
    }

    /// Whether this kernel takes a seccomp filter.
    ///
    /// Asked by offering it none: a kernel with filters goes to read the
    /// program and finds a null pointer, and one without them says the mode
    /// is not one it has. Nothing is installed either way.
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn filter_available() -> bool {
        // SAFETY: the null program is refused before anything is changed.
        let answer = unsafe {
            libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                std::ptr::null::<libc::sock_fprog>(),
            )
        };
        answer < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT)
    }

    /// Whether this kernel can put a network boundary around an application.
    ///
    /// True when either mechanism [`Sandbox::enter`] uses is available: a
    /// seccomp filter, probed with `PR_GET_SECCOMP` (which a kernel built
    /// without `CONFIG_SECCOMP` answers with `EINVAL`), or a private network
    /// namespace, probed by the file the kernel publishes for it. Read-only:
    /// nothing is installed or unshared.
    ///
    /// Off Linux there is no sandbox to put a boundary around: [`is_root`]
    /// answers false there, so [`Sandbox::enter`] is never reached. Answering
    /// true keeps a development host from logging a degradation it is not in.
    #[must_use]
    pub fn network_boundary_available() -> bool {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: PR_GET_SECCOMP reads the current mode and changes nothing.
            let seccomp = unsafe { libc::prctl(libc::PR_GET_SECCOMP) } >= 0;
            seccomp || Path::new("/proc/self/ns/net").exists()
        }
        #[cfg(not(target_os = "linux"))]
        {
            true
        }
    }

    /// Signals every process whose filesystem root is the prepared sandbox.
    ///
    /// This is the fail-safe for kernels that lack seccomp filtering: even a
    /// descendant that changed its process group still carries the unique
    /// chroot inode and can be found before the directory is removed.
    ///
    /// # Errors
    ///
    /// Returns an error when the sandbox or Linux process table cannot be
    /// inspected.
    pub fn signal(root: &Path, signal_number: i32) -> io::Result<usize> {
        #[cfg(target_os = "linux")]
        {
            let wanted = fs::metadata(root)?;
            let mut signalled = 0;
            for entry in fs::read_dir("/proc")? {
                let Ok(entry) = entry else { continue };
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse::<u32>().ok())
                else {
                    continue;
                };
                if pid == std::process::id() {
                    continue;
                }
                let Ok(candidate) = fs::metadata(entry.path().join("root")) else {
                    continue;
                };
                if candidate.dev() != wanted.dev() || candidate.ino() != wanted.ino() {
                    continue;
                }
                let Ok(pid) = i32::try_from(pid) else {
                    continue;
                };
                // SAFETY: the PID came from procfs and is passed by value.
                if unsafe { libc::kill(pid, signal_number) } == 0 {
                    signalled += 1;
                }
            }
            Ok(signalled)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (root, signal_number);
            Ok(0)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{
            address_space, advance_syscall_stop, boundary_program, refused, ArmRegisters,
            DeniedSyscalls, Instruction, Sandbox, SyscallStopState, ALLOW, HARMLESS_SYSCALL,
            IDENTITY_SLOTS, LOCAL_SOCKET_FAMILY, NO_SUCH_SYSCALL, PROGRAM_LEN, REFUSE,
        };
        use std::cell::Cell;
        use std::io;
        use std::path::Path;

        #[test]
        fn a_reader_with_swap_lets_an_application_have_more_memory() {
            const HEADING: &str = "Filename\tType\tSize\tUsed\tPriority\n";
            let with = format!("{HEADING}/dev/zram0  partition  229372  0  -1\n");
            assert_eq!(address_space(&with), 384 << 20);
            assert_eq!(address_space(HEADING), 256 << 20);
            // A kernel that knows no swap has no such file.
            assert_eq!(address_space(""), 256 << 20);
        }

        /// The numbers 32-bit ARM EABI gives these calls, which is the machine
        /// the program is written for.
        const ARM: DeniedSyscalls = DeniedSyscalls {
            socket: 281,
            socketcall: 102,
            setsid: 66,
            setpgid: 57,
            unshare: 337,
            setns: 375,
            fork: 2,
            vfork: 190,
            clone: 120,
            clone3: 435,
            bpf: 386,
        };
        const AF_INET: u32 = 2;
        const AF_INET6: u32 = 10;
        /// `read`, as an ordinary call the boundary has no opinion about.
        const READ: u32 = 3;

        /// Enough of classic BPF to run the program: the three instruction
        /// kinds it is assembled from, over a syscall record holding the
        /// number and the first argument. Anything else is a malformed
        /// program, reported as no verdict at all.
        fn run(program: &[Instruction], number: u32, first_argument: u32) -> Option<u32> {
            let mut accumulator = 0;
            let mut counter = 0;
            loop {
                let instruction = *program.get(counter)?;
                match instruction.code {
                    super::LD_W_ABS => {
                        accumulator = match instruction.k {
                            super::NUMBER_OFFSET => number,
                            super::FIRST_ARGUMENT_OFFSET => first_argument,
                            _ => return None,
                        };
                        counter += 1;
                    }
                    super::JMP_JEQ_K => {
                        let skip = if accumulator == instruction.k {
                            instruction.jt
                        } else {
                            instruction.jf
                        };
                        counter += 1 + usize::from(skip);
                    }
                    super::RET_K => return Some(instruction.k),
                    _ => return None,
                }
            }
        }

        #[test]
        fn the_program_and_the_tracer_refuse_exactly_the_same_calls() {
            let program = boundary_program(&ARM, LOCAL_SOCKET_FAMILY);
            for number in 0..1024 {
                for family in [LOCAL_SOCKET_FAMILY, AF_INET, AF_INET6, 0, u32::MAX] {
                    let expected = if refused(&ARM, number, family, LOCAL_SOCKET_FAMILY) {
                        REFUSE
                    } else {
                        ALLOW
                    };
                    assert_eq!(
                        run(&program, number, family),
                        Some(expected),
                        "syscall {number} with first argument {family}"
                    );
                }
            }
        }

        #[test]
        fn a_local_socket_is_the_only_socket_and_the_multiplexer_is_no_way_round_it() {
            let program = boundary_program(&ARM, LOCAL_SOCKET_FAMILY);
            assert_eq!(run(&program, ARM.socket, LOCAL_SOCKET_FAMILY), Some(ALLOW));
            assert_eq!(run(&program, ARM.socket, AF_INET), Some(REFUSE));
            assert_eq!(run(&program, ARM.socket, AF_INET6), Some(REFUSE));
            assert_eq!(
                run(&program, ARM.socketcall, LOCAL_SOCKET_FAMILY),
                Some(REFUSE)
            );
            assert_eq!(run(&program, READ, AF_INET), Some(ALLOW));
            for number in ARM.unconditional() {
                assert_eq!(run(&program, number, LOCAL_SOCKET_FAMILY), Some(REFUSE));
            }
        }

        #[test]
        fn both_boundaries_refuse_bpf_regardless_of_the_command() {
            let program = boundary_program(&ARM, LOCAL_SOCKET_FAMILY);
            for command in [0, LOCAL_SOCKET_FAMILY, 5, u32::MAX] {
                assert_eq!(run(&program, ARM.bpf, command), Some(REFUSE));
                assert!(refused(&ARM, ARM.bpf, command, LOCAL_SOCKET_FAMILY));
            }
        }

        #[test]
        fn session_bpf_setting_is_optional_and_idempotent() {
            let dir = std::env::temp_dir().join(format!("kobo-bpf-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("unprivileged_bpf_disabled");
            super::disable_bpf_at(&path).unwrap();
            assert!(!path.exists());
            for value in ["0\n", "2\n"] {
                std::fs::write(&path, value).unwrap();
                super::disable_bpf_at(&path).unwrap();
                assert_eq!(std::fs::read_to_string(&path).unwrap(), "1\n");
            }
            std::fs::write(&path, "1").unwrap();
            super::disable_bpf_at(&path).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "1");
            std::fs::write(&path, "unknown").unwrap();
            assert_eq!(
                super::disable_bpf_at(&path).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "unknown");
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn a_call_the_target_lacks_matches_nothing() {
            let table = DeniedSyscalls {
                fork: NO_SUCH_SYSCALL,
                vfork: NO_SUCH_SYSCALL,
                ..ARM
            };
            let program = boundary_program(&table, LOCAL_SOCKET_FAMILY);
            assert_eq!(run(&program, ARM.fork, 0), Some(ALLOW));
            assert_eq!(run(&program, ARM.vfork, 0), Some(ALLOW));
            assert_eq!(run(&program, ARM.clone, 0), Some(REFUSE));
            assert!(!refused(&table, ARM.fork, 0, LOCAL_SOCKET_FAMILY));
        }

        #[test]
        fn every_jump_lands_inside_the_program_and_it_ends_in_a_verdict() {
            let program = boundary_program(&ARM, LOCAL_SOCKET_FAMILY);
            assert_eq!(program.len(), PROGRAM_LEN);
            for (at, instruction) in program.iter().enumerate() {
                if instruction.code == super::JMP_JEQ_K {
                    assert_ne!(
                        instruction.jt,
                        u8::MAX,
                        "the jump at {at} overflowed a byte"
                    );
                    assert!(
                        at + 1 + usize::from(instruction.jt) < program.len(),
                        "jump at {at}"
                    );
                    assert!(
                        at + 1 + usize::from(instruction.jf) < program.len(),
                        "jump at {at}"
                    );
                }
            }
            assert_eq!(program.last().map(|last| last.code), Some(super::RET_K));
            let verdicts: Vec<u32> = program
                .iter()
                .filter(|instruction| instruction.code == super::RET_K)
                .map(|instruction| instruction.k)
                .collect();
            assert!(verdicts.contains(&ALLOW) && verdicts.contains(&REFUSE));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn the_verdicts_and_the_family_are_the_kernel_s_own_numbers() {
            assert_eq!(ALLOW, libc::SECCOMP_RET_ALLOW);
            let eperm = u32::try_from(libc::EPERM).expect("EPERM is positive");
            assert_eq!(REFUSE, libc::SECCOMP_RET_ERRNO | eperm);
            let af_unix = u32::try_from(libc::AF_UNIX).expect("AF_UNIX is positive");
            assert_eq!(LOCAL_SOCKET_FAMILY, af_unix);
            let table = super::denied_syscalls();
            assert_ne!(table.socket, NO_SUCH_SYSCALL);
            assert_ne!(table.clone, NO_SUCH_SYSCALL);
            assert_ne!(table.socket, table.clone);
            assert_eq!(table.bpf, u32::try_from(libc::SYS_bpf).unwrap());
            assert_eq!(
                run(&boundary_program(&table, af_unix), table.bpf, 0),
                Some(REFUSE)
            );
        }

        #[test]
        fn an_identity_slot_outside_the_pool_is_refused_before_anything_is_prepared() {
            assert!(Sandbox::new(Path::new("/"), IDENTITY_SLOTS).is_err());
            assert!(Sandbox::new(Path::new("/"), IDENTITY_SLOTS - 1).is_ok());
            assert!(Sandbox::new(Path::new("/"), 0).is_ok());
        }

        #[test]
        fn a_register_read_failure_does_not_resume_the_tracee() {
            let resumed = Cell::new(false);
            let result = advance_syscall_stop(
                &mut SyscallStopState::default(),
                || Err(io::Error::other("PTRACE_GETREGS failed")),
                |_| Ok(()),
                |_| Ok(()),
                |_, _| true,
                || {
                    resumed.set(true);
                    Ok(())
                },
            );

            assert!(result.is_err());
            assert!(!resumed.get());
        }

        #[test]
        fn a_denied_syscall_selection_failure_does_not_resume_the_tracee() {
            let resumed = Cell::new(false);
            let result = advance_syscall_stop(
                &mut SyscallStopState::default(),
                || Ok(ArmRegisters::default()),
                |_| Ok(()),
                |number| {
                    assert_eq!(number, HARMLESS_SYSCALL);
                    Err(io::Error::other("PTRACE_SET_SYSCALL failed"))
                },
                |_, _| true,
                || {
                    resumed.set(true);
                    Ok(())
                },
            );

            assert!(result.is_err());
            assert!(!resumed.get());
        }

        #[test]
        fn a_denied_syscall_result_rewrite_failure_does_not_resume_the_tracee() {
            let resumed = Cell::new(false);
            let mut state = SyscallStopState {
                entering: false,
                denied: true,
            };
            let result = advance_syscall_stop(
                &mut state,
                || Ok(ArmRegisters::default()),
                |_| Err(io::Error::other("PTRACE_SETREGS failed")),
                |_| panic!("an exit stop must not replace the pending syscall"),
                |_, _| panic!("an exit stop must not classify the syscall"),
                || {
                    resumed.set(true);
                    Ok(())
                },
            );

            assert!(result.is_err());
            assert!(!resumed.get());
        }

        #[test]
        // libc::AF_INET has no Windows analogue; the seccomp machinery this
        // exercises is Unix-only anyway.
        #[cfg(unix)]
        fn a_denied_syscall_is_replaced_then_reported_as_permission_denied() {
            let selected = Cell::new(None);
            let result = Cell::new(None);
            let resumes = Cell::new(0);
            let mut state = SyscallStopState::default();
            let entry = ArmRegisters {
                r0: libc::AF_INET as u32,
                r7: 281,
                ..ArmRegisters::default()
            };

            advance_syscall_stop(
                &mut state,
                || Ok(entry),
                |_| panic!("entry denial must not rewrite general registers"),
                |number| {
                    selected.set(Some(number));
                    Ok(())
                },
                |number, family| number == 281 && family == libc::AF_INET as u32,
                || {
                    resumes.set(resumes.get() + 1);
                    Ok(())
                },
            )
            .expect("deny the syscall at entry");

            advance_syscall_stop(
                &mut state,
                || Ok(ArmRegisters::default()),
                |registers| {
                    result.set(Some(i32::from_ne_bytes(registers.r0.to_ne_bytes())));
                    Ok(())
                },
                |_| panic!("exit must not replace the pending syscall"),
                |_, _| panic!("exit must not classify the syscall"),
                || {
                    resumes.set(resumes.get() + 1);
                    Ok(())
                },
            )
            .expect("report the denial at exit");

            // A call that runs, so that the stop its result is written at
            // always comes.
            assert_eq!(selected.get(), Some(HARMLESS_SYSCALL));
            assert_eq!(result.get(), Some(-libc::EPERM));
            assert_eq!(resumes.get(), 2);
            assert!(state.entering);
        }
    }
}

/// Signals a child-owned process group rather than only its leader.
#[cfg(unix)]
pub mod cable;
pub mod entropy;
pub mod programs;
pub mod rehearsal;

pub mod swap;

pub mod process_group {
    #[cfg(target_os = "linux")]
    use std::fs;
    use std::io;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    pub const SIGTERM: i32 = 15;
    pub const SIGKILL: i32 = 9;

    /// Keep a detached service from holding the caller's pipes open. Redirecting
    /// the child's standard streams alone still lets Windows pass the original
    /// inheritable handles to the child. Call only in the short-lived launcher.
    ///
    /// # Errors
    ///
    /// Returns the system error if a pipe cannot be made private.
    #[cfg(windows)]
    pub fn keep_stdio_pipes_private() -> io::Result<()> {
        use std::os::windows::io::{AsRawHandle as _, RawHandle};

        const FILE_TYPE_PIPE: u32 = 3;
        const HANDLE_FLAG_INHERIT: u32 = 1;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileType(handle: RawHandle) -> u32;
            fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
        }

        for handle in [
            io::stdin().as_raw_handle(),
            io::stdout().as_raw_handle(),
            io::stderr().as_raw_handle(),
        ] {
            // SAFETY: These are process-owned standard handles. Neither call
            // closes them or retains a pointer. Absent streams are not pipes.
            unsafe {
                if GetFileType(handle) == FILE_TYPE_PIPE
                    && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }

    /// Makes `command` the leader of a new process group before exec.
    ///
    /// On Windows there is no POSIX process group; `CREATE_NEW_PROCESS_GROUP`
    /// is the closest kernel concept and only matters to console CTRL event
    /// routing, which this crate does not use. Group signalling stays
    /// unsupported there rather than pretending the mapping is equivalent.
    pub fn configure(command: &mut Command) {
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(0x0000_0200); // CREATE_NEW_PROCESS_GROUP
        }
    }

    /// Sends `signal` to every process in the group whose id is `leader`.
    ///
    /// # Errors
    ///
    /// Returns an error when the process identifier cannot be represented by
    /// the platform API or the signal cannot be delivered.
    pub fn signal(leader: u32, signal: i32) -> io::Result<()> {
        #[cfg(unix)]
        {
            let leader = i32::try_from(leader).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "process id is too large")
            })?;
            // SAFETY: a negative pid is the documented `kill(2)` process-group
            // form. The caller created this group and supplies its leader.
            if unsafe { libc::kill(-leader, signal) } < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
        #[cfg(windows)]
        {
            // GenerateConsoleCtrlEvent can reach a console process group, but
            // it delivers CTRL events, not termination guarantees; callers use
            // this for SIGKILL-grade cleanup, so mapping would fake parity.
            let _ = (leader, signal);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "POSIX process-group signalling has no Windows equivalent",
            ))
        }
    }

    /// Signals every process still attached to a child-created session.
    ///
    /// Terminal job control may place foreground jobs in process groups other
    /// than the shell's. Linux exposes the session id in `/proc`, so closing a
    /// hosted terminal can include those jobs rather than only its shell.
    ///
    /// # Errors
    ///
    /// Returns an error when the process table cannot be read and no
    /// process-group fallback can be signalled.
    pub fn signal_session(leader: u32, signal_number: i32) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let mut found = false;
            for entry in fs::read_dir("/proc")? {
                let Ok(entry) = entry else { continue };
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse::<u32>().ok())
                else {
                    continue;
                };
                let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
                    continue;
                };
                let Some(after_name) = stat.rsplit_once(") ").map(|(_, fields)| fields) else {
                    continue;
                };
                let session = after_name
                    .split_whitespace()
                    .nth(3)
                    .and_then(|field| field.parse::<u32>().ok());
                if session != Some(leader) {
                    continue;
                }
                found = true;
                let Ok(pid) = i32::try_from(pid) else {
                    continue;
                };
                // SAFETY: `pid` was read from procfs and kill takes it by value.
                let _ignored = unsafe { libc::kill(pid, signal_number) };
            }
            if found {
                Ok(())
            } else {
                signal(leader, signal_number)
            }
        }
        #[cfg(all(unix, not(target_os = "linux")))]
        {
            signal(leader, signal_number)
        }
        #[cfg(windows)]
        {
            // The group signal already answers unsupported on Windows; a
            // session-wide sweep has no wider meaning to fall back to.
            signal(leader, signal_number)
        }
    }
}

#[cfg(all(test, unix))]
mod process_group_tests {
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn signalling_a_group_stops_a_child_that_started_another_process() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sleep 30 & wait"]);
        super::process_group::configure(&mut command);
        let mut child = command.spawn().expect("start a process group");
        super::process_group::signal(child.id(), super::process_group::SIGTERM)
            .expect("stop the process group");
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if child.try_wait().expect("poll child").is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ignored = super::process_group::signal(child.id(), super::process_group::SIGKILL);
        let _ignored = child.wait();
        panic!("the process-group leader survived SIGTERM");
    }
}

/// A pseudo-terminal: the only way this platform runs another program and both
/// sees what it printed and answers it.
///
/// It lives here, with the rest of the raw kernel interface, for the reason
/// every other `unsafe` block in this project does: there is exactly one crate
/// where a mistake can corrupt memory, and everything above it works in safe,
/// validated types. A pseudo-terminal is not hardware, but it is a kernel
/// object obtained through `ioctl` and a controlled `fork`, which is the same
/// class of thing.
///
/// `forkpty` is deliberately not used. It lives in `libutil` on glibc, which
/// would add a link-time system dependency to a project whose entire setup is
/// `rustup target add`, and it forks behind the caller's back. The parts it is
/// made of, `posix_openpt` through `TIOCSCTTY`, are all in plain libc on both
/// the device and a development host.
#[cfg(unix)]
pub mod pty {
    use std::ffi::{c_char, c_int, c_ulong, c_void, CStr};
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::Arc;
    use std::thread;

    /// The terminal window size, exactly as the kernel defines it. Telling the
    /// program its grid is not optional: without it every full-screen program
    /// assumes 80x24 and draws off the side of a panel that has 53 columns.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    struct WinSize {
        rows: u16,
        columns: u16,
        x_pixels: u16,
        y_pixels: u16,
    }

    #[cfg(target_os = "linux")]
    const TIOCSWINSZ: c_ulong = 0x5414;
    #[cfg(target_os = "linux")]
    const TIOCSCTTY: c_ulong = 0x540e;
    #[cfg(target_os = "linux")]
    const O_NOCTTY: c_int = 0o400;

    #[cfg(target_os = "macos")]
    const TIOCSWINSZ: c_ulong = 0x8008_7467;
    #[cfg(target_os = "macos")]
    const TIOCSCTTY: c_ulong = 0x2000_7461;
    #[cfg(target_os = "macos")]
    const O_NOCTTY: c_int = 0x2_0000;

    const O_RDWR: c_int = 2;

    extern "C" {
        fn posix_openpt(flags: c_int) -> c_int;
        fn grantpt(fd: c_int) -> c_int;
        fn unlockpt(fd: c_int) -> c_int;
        fn ptsname_r(fd: c_int, buffer: *mut c_char, length: usize) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        fn setsid() -> c_int;
    }

    /// How much is taken from the program in one read.
    ///
    /// Bounded because the reader hands whole chunks to a channel, and a
    /// program printing without pause must not be able to grow that channel
    /// faster than the panel can consume it.
    const CHUNK: usize = 4096;

    /// How many chunks may wait to be consumed, a megabyte of output.
    ///
    /// Past that the reading thread waits, the terminal fills, and the
    /// program waits in its own write, as it does on any terminal nobody is
    /// reading. The channel had no limit, and a reader that rests with a
    /// terminal open consumes nothing for as long as it rests: a program
    /// left printing overnight would have had all of it kept in memory on a
    /// reader with half a gigabyte.
    const WAITING_CHUNKS: usize = 256;

    /// A running program with a terminal attached.
    ///
    /// Output arrives on a channel rather than being polled, so a caller
    /// blocks on its own event loop instead of spinning: on a device that
    /// idles at zero power a poll loop is a battery defect, not a style
    /// preference.
    /// Something to call when the program has printed.
    pub type Wake = Arc<dyn Fn() + Send + Sync>;

    pub struct Pty {
        master: File,
        /// Kept because the grid is set through the slave rather than the
        /// master: macOS rejects `TIOCSWINSZ` on the master with `ENOTTY`,
        /// where Linux accepts it, and the slave works on both. Holding the
        /// slave *open* is not an option, since a live descriptor to it stops
        /// a read of the master ever reporting that the program finished.
        slave_path: String,
        output: Receiver<Vec<u8>>,
        child: Child,
    }

    impl Pty {
        /// Starts `program` under a new pseudo-terminal of the given grid.
        ///
        /// The environment is replaced rather than inherited, because the
        /// caller's environment on this device belongs to the stock reader and
        /// carries its session bus address among other things.
        ///
        /// # Errors
        ///
        /// Returns the kernel error from any step of the allocation, or from
        /// starting the program.
        pub fn spawn(
            program: &str,
            arguments: &[&str],
            environment: &[(&str, &str)],
            columns: u16,
            rows: u16,
        ) -> io::Result<Self> {
            Self::spawn_with_wake(program, arguments, environment, columns, rows, None)
        }

        /// The same, with something to call whenever output has arrived.
        ///
        /// A runtime that only looks for output when it wakes for its own
        /// reasons shows a keystroke's echo whenever it next happens to look,
        /// which is a terminal that appears to have stopped responding. The
        /// hook runs on the reader thread, so it must do nothing but nudge.
        ///
        /// # Errors
        ///
        /// As [`Pty::spawn`].
        pub fn spawn_with_wake(
            program: &str,
            arguments: &[&str],
            environment: &[(&str, &str)],
            columns: u16,
            rows: u16,
            wake: Option<Wake>,
        ) -> io::Result<Self> {
            let master = open_master()?;
            let slave_path = slave_path(&master)?;
            // Without O_NOCTTY this open would hand the *parent* a controlling
            // terminal it never asked for.
            let slave = File::options()
                .read(true)
                .write(true)
                .custom_flags(O_NOCTTY)
                .open(&slave_path)?;
            set_window_size(&slave, columns, rows)?;

            let mut command = Command::new(program);
            command.args(arguments).env_clear();
            for (name, value) in environment {
                command.env(name, value);
            }
            command
                .stdin(Stdio::from(slave.try_clone()?))
                .stdout(Stdio::from(slave.try_clone()?))
                .stderr(Stdio::from(slave.try_clone()?));
            // SAFETY: both calls are async-signal-safe and touch only this
            // freshly forked child. `setsid` detaches it from the caller's
            // session so that a signal sent to the terminal cannot reach the
            // runtime, and TIOCSCTTY on the already-duplicated slave is what
            // makes job control and Ctrl-C work at all.
            unsafe {
                command.pre_exec(|| {
                    if setsid() < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if ioctl(0, TIOCSCTTY, std::ptr::null_mut::<c_void>()) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let child = command.spawn()?;
            // The parent must not keep the slave open. While any descriptor to
            // it survives, a read of the master blocks forever instead of
            // reporting that the program has finished.
            drop(slave);

            let (sender, output) = mpsc::sync_channel(WAITING_CHUNKS);
            let mut reader = master.try_clone()?;
            thread::spawn(move || {
                let mut buffer = [0u8; CHUNK];
                loop {
                    match reader.read(&mut buffer) {
                        // A closed terminal reports end of file on some
                        // systems and EIO on Linux. Both mean the same thing.
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            if sender.send(buffer[..read].to_vec()).is_err() {
                                break;
                            }
                            if let Some(wake) = wake.as_ref() {
                                wake();
                            }
                        }
                    }
                }
            });

            Ok(Self {
                master,
                slave_path,
                output,
                child,
            })
        }

        /// The channel every byte the program prints arrives on.
        #[must_use]
        pub const fn output(&self) -> &Receiver<Vec<u8>> {
            &self.output
        }

        /// Sends keystrokes to the program.
        ///
        /// # Errors
        ///
        /// Returns the write error, including the one that means the program
        /// has already gone.
        pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.master.write_all(bytes)
        }

        /// Tells the program its grid changed.
        ///
        /// # Errors
        ///
        /// Returns the kernel error from `TIOCSWINSZ`.
        pub fn resize(&self, columns: u16, rows: u16) -> io::Result<()> {
            let slave = File::options()
                .read(true)
                .write(true)
                .custom_flags(O_NOCTTY)
                .open(&self.slave_path)?;
            set_window_size(&slave, columns, rows)
        }

        /// Whether the program has finished, and with what status.
        ///
        /// # Errors
        ///
        /// Returns the error from waiting on the child.
        pub fn finished(&mut self) -> io::Result<Option<i32>> {
            Ok(self
                .child
                .try_wait()?
                .map(|status| status.code().unwrap_or(-1)))
        }

        /// Stops the program and reaps it.
        ///
        /// # Errors
        ///
        /// Returns the error from signalling or waiting, except for a program
        /// that had already exited, which is success.
        pub fn close(&mut self) -> io::Result<()> {
            let _status = self.child.try_wait()?;
            // Always sweep the session: the shell leader may already have
            // exited after leaving a foreground or background job behind.
            let _ignored = super::process_group::signal_session(
                self.child.id(),
                super::process_group::SIGKILL,
            );
            self.child.wait()?;
            Ok(())
        }
    }

    fn open_master() -> io::Result<File> {
        // The master must not survive exec. The runtime holds it for as long
        // as a root shell runs and starts applications meanwhile, and Command
        // closes nothing for them: every descriptor without the flag reaches
        // the jail, and this one types at root. Asking for it in the open
        // itself leaves no moment in which another thread could fork.
        // SAFETY: a plain libc call taking only flags. The descriptor it
        // returns is handed straight to `File`, which owns it from here on.
        let fd: RawFd = unsafe { posix_openpt(O_RDWR | O_NOCTTY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` was just returned by the kernel, is checked valid, and
        // is not owned by anything else.
        let master = unsafe { File::from_raw_fd(fd) };
        // SAFETY: both take the descriptor we own and nothing else.
        if unsafe { grantpt(fd) } < 0 || unsafe { unlockpt(fd) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(master)
    }

    fn slave_path(master: &File) -> io::Result<String> {
        // `ptsname` answers out of one buffer that the whole process shares,
        // so a second thread asking at the same moment could be given the
        // other's terminal, and this one runs a root shell. The reentrant
        // form writes into a buffer of ours. Linux returns the error where
        // macOS returns -1 and sets it, so both are read.
        let mut name = [0_u8; 128];
        // SAFETY: the buffer is a live local and the length passed is its
        // own, so libc writes nowhere else.
        let result = unsafe {
            ptsname_r(
                master.as_raw_fd(),
                name.as_mut_ptr().cast::<c_char>(),
                name.len(),
            )
        };
        if result > 0 {
            return Err(io::Error::from_raw_os_error(result));
        }
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        CStr::from_bytes_until_nul(&name)
            .ok()
            .and_then(|name| name.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "terminal name is not text"))
    }

    fn set_window_size(terminal: &File, columns: u16, rows: u16) -> io::Result<()> {
        let mut size = WinSize {
            rows,
            columns,
            x_pixels: 0,
            y_pixels: 0,
        };
        // SAFETY: the request is the one the kernel defines for this exact
        // structure, and the pointer is to a live local of that type.
        let result = unsafe {
            ioctl(
                terminal.as_raw_fd(),
                TIOCSWINSZ,
                std::ptr::addr_of_mut!(size).cast::<c_void>(),
            )
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::Pty;
        use std::os::fd::AsRawFd;

        #[test]
        fn the_master_of_an_open_terminal_is_not_inherited_by_later_programs() {
            // The runtime holds a root shell's master and goes on starting
            // applications while it is open. A descriptor that survives exec
            // reaches every one of them inside its jail, and writing to it is
            // typing at that shell.
            let mut pty = Pty::spawn("/bin/sh", &[], &[("PS1", "$ ")], 53, 20).expect("a terminal");
            // SAFETY: F_GETFD reads the flags of a descriptor this test owns.
            let flags = unsafe { libc::fcntl(pty.master.as_raw_fd(), libc::F_GETFD) };
            assert!(flags >= 0, "read the master's descriptor flags");
            assert_ne!(flags & libc::FD_CLOEXEC, 0, "the master survives exec");
            pty.close().expect("closing");
        }
    }
}

/// A pseudo-terminal on Windows is a `ConPTY` pair: two anonymous pipes joined
/// by `CreatePseudoConsole`, the child started through an extended startup
/// info whose attribute list names the console. Built on the documented
/// kernel32 surface with the same shape as the Unix arm; runtime-verified by
/// the windows-2022 CI job.
#[cfg(windows)]
pub mod pty {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::io::{FromRawHandle as _, RawHandle};
    use std::ptr;
    use std::sync::mpsc::{self, Receiver};
    use std::sync::{Arc, Mutex};
    use std::thread;

    /// How much is taken from the program in one read. Same bound as Unix.
    const CHUNK: usize = 4096;

    type Bool = i32;
    type Dword = u32;
    type Handle = *mut c_void;

    const EXTENDED_STARTUPINFO_PRESENT: Dword = 0x0008_0000;
    const CREATE_UNICODE_ENVIRONMENT: Dword = 0x0000_0400;
    const STARTF_USESTDHANDLES: Dword = 0x0000_0100;
    /// ProcThreadAttributeValue(22, Thread: false, Input: true, Additive: false).
    const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 22 | 0x0002_0000;
    const HEAP_ZERO_MEMORY: Dword = 0x8;
    const WAIT_OBJECT_0: Dword = 0;
    const INFINITE: Dword = 0xFFFF_FFFF;
    const DUPLICATE_SAME_ACCESS: Dword = 0x2;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    impl Coord {
        /// A console grid is counted in signed 16-bit cells. A terminal wider
        /// or taller than that does not exist, but a caller's `u16` could
        /// still name one, and a wrapped negative size would make the console
        /// call fail rather than draw at the largest size it can.
        fn grid(columns: u16, rows: u16) -> Self {
            Self {
                x: i16::try_from(columns).unwrap_or(i16::MAX),
                y: i16::try_from(rows).unwrap_or(i16::MAX),
            }
        }
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: Dword,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: Dword,
        y: Dword,
        x_size: Dword,
        y_size: Dword,
        x_count: Dword,
        y_count: Dword,
        fill: Dword,
        flags: Dword,
        show_window: u16,
        reserved2: u16,
        reserved2_pointer: *mut u8,
        std_input: Handle,
        std_output: Handle,
        std_error: Handle,
    }

    impl Default for StartupInfoW {
        fn default() -> Self {
            Self {
                cb: 0,
                reserved: ptr::null_mut(),
                desktop: ptr::null_mut(),
                title: ptr::null_mut(),
                x: 0,
                y: 0,
                x_size: 0,
                y_size: 0,
                x_count: 0,
                y_count: 0,
                fill: 0,
                flags: 0,
                show_window: 0,
                reserved2: 0,
                reserved2_pointer: ptr::null_mut(),
                std_input: ptr::null_mut(),
                std_output: ptr::null_mut(),
                std_error: ptr::null_mut(),
            }
        }
    }

    #[repr(C)]
    struct StartupInfoExW {
        base: StartupInfoW,
        attribute_list: *mut c_void,
    }

    /// `cb` for the extended startup info. The structure is about a hundred
    /// bytes, so the narrowing cannot lose anything, and the assertion makes
    /// that a compile-time fact rather than an assumption.
    #[allow(clippy::cast_possible_truncation)]
    const STARTUP_INFO_SIZE: Dword = {
        let size = size_of::<StartupInfoExW>();
        assert!(size <= Dword::MAX as usize);
        size as Dword
    };

    #[repr(C)]
    struct ProcessInformation {
        process: Handle,
        thread: Handle,
        process_id: Dword,
        thread_id: Dword,
    }

    extern "system" {
        fn CreatePipe(
            read: *mut Handle,
            write: *mut Handle,
            attrs: *mut c_void,
            size: Dword,
        ) -> Bool;
        fn CreatePseudoConsole(
            size: Coord,
            input: Handle,
            output: Handle,
            flags: Dword,
            console: *mut Handle,
        ) -> i32;
        fn ResizePseudoConsole(console: Handle, size: Coord) -> i32;
        fn ClosePseudoConsole(console: Handle);
        fn DuplicateHandle(
            source_process: Handle,
            source: Handle,
            target_process: Handle,
            target: *mut Handle,
            access: Dword,
            inherit: Bool,
            options: Dword,
        ) -> Bool;
        fn InitializeProcThreadAttributeList(
            list: *mut c_void,
            count: Dword,
            flags: Dword,
            size: *mut usize,
        ) -> Bool;
        fn UpdateProcThreadAttribute(
            list: *mut c_void,
            flags: Dword,
            attribute: usize,
            value: *mut c_void,
            size: usize,
            previous: *mut c_void,
            return_size: *mut usize,
        ) -> Bool;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn CreateProcessW(
            application: *const u16,
            command_line: *mut u16,
            process_attributes: *mut c_void,
            thread_attributes: *mut c_void,
            inherit_handles: Bool,
            flags: Dword,
            environment: *mut c_void,
            directory: *const u16,
            startup_info: *mut StartupInfoExW,
            information: *mut ProcessInformation,
        ) -> Bool;
        fn CloseHandle(handle: Handle) -> Bool;
        fn WaitForSingleObject(handle: Handle, milliseconds: Dword) -> Dword;
        fn GetExitCodeProcess(handle: Handle, code: *mut Dword) -> Bool;
        fn TerminateProcess(handle: Handle, code: u32) -> Bool;
        fn GetProcessHeap() -> Handle;
        fn HeapAlloc(heap: Handle, flags: Dword, bytes: usize) -> *mut c_void;
        fn HeapFree(heap: Handle, flags: Dword, memory: *mut c_void) -> Bool;
    }

    /// Something to call when the program has printed. Same shape as Unix.
    pub type Wake = Arc<dyn Fn() + Send + Sync>;

    /// A running program with a terminal attached. Same contract as Unix:
    /// output arrives on a channel so a caller blocks on its own event loop.
    pub struct Pty {
        /// The write end of the console's input pipe.
        input: File,
        /// The pseudo-console, shared with the waiter thread that closes it
        /// when the child exits on its own: that is the event that makes a
        /// Unix PTY report end of file, and the only one that makes a `ConPTY`
        /// output pipe report one.
        console: Arc<ConsoleCell>,
        /// The child's process handle, nulled once closed.
        process: Handle,
        output: Receiver<Vec<u8>>,
    }

    // SAFETY: the handles are owned by this value and only moved with it;
    // the console handle is only used under the cell's lock.
    unsafe impl Send for Pty {}

    /// A duplicate of the child's process handle, owned by the waiter
    /// thread so its wait never races the Pty's own handle.
    struct WaitHandle(Handle);

    // SAFETY: the handle is the thread's own duplicate and never leaves it.
    unsafe impl Send for WaitHandle {}

    /// A pseudo-console handle behind the lock that serializes the waiter
    /// thread, `close`, and `Drop`.
    struct ConsoleCell(Mutex<Handle>);

    // SAFETY: the handle is owned by the cell and touched only under its
    // lock, so sending or sharing the cell cannot race the console.
    unsafe impl Send for ConsoleCell {}
    unsafe impl Sync for ConsoleCell {}

    /// Closes the console in the cell exactly once, whoever runs first.
    fn close_console(cell: &ConsoleCell) {
        let mut console = cell.0.lock().expect("console lock");
        if !console.is_null() {
            // SAFETY: closed exactly once; the lock serializes every closer
            // and nulling marks it done.
            unsafe { ClosePseudoConsole(*console) };
            *console = ptr::null_mut();
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn close_handle(handle: Handle) {
        if !handle.is_null() {
            // SAFETY: the handle is one we created or were handed by
            // CreateProcessW, still open, and closed at most once by the
            // callers' nulling discipline.
            unsafe { CloseHandle(handle) };
        }
    }

    fn hresult(code: i32, context: &str) -> io::Error {
        io::Error::new(
            io::ErrorKind::Other,
            format!("{context}: HRESULT {code:#010x}"),
        )
    }

    struct ConsoleGuard(Handle);
    impl Drop for ConsoleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: created by CreatePseudoConsole, closed exactly once.
                unsafe { ClosePseudoConsole(self.0) };
            }
        }
    }

    impl Pty {
        /// Starts `program` under a new pseudo-terminal of the given grid.
        ///
        /// The environment is replaced rather than inherited, matching the
        /// Unix arm; on Windows a caller that wants DLL lookup to behave
        /// normally should pass `SystemRoot` through.
        ///
        /// # Errors
        ///
        /// Returns the OS error from any step of the allocation, or from
        /// starting the program.
        pub fn spawn(
            program: &str,
            arguments: &[&str],
            environment: &[(&str, &str)],
            columns: u16,
            rows: u16,
        ) -> io::Result<Self> {
            Self::spawn_with_wake(program, arguments, environment, columns, rows, None)
        }

        /// The same, with something to call whenever output has arrived.
        ///
        /// # Errors
        ///
        /// As [`Pty::spawn`].
        // One FFI sequence: every early return closes exactly what the steps
        // before it opened, which is easier to audit in one place than split.
        #[allow(clippy::too_many_lines)]
        pub fn spawn_with_wake(
            program: &str,
            arguments: &[&str],
            environment: &[(&str, &str)],
            columns: u16,
            rows: u16,
            wake: Option<Wake>,
        ) -> io::Result<Self> {
            let mut in_read: Handle = ptr::null_mut();
            let mut in_write: Handle = ptr::null_mut();
            let mut out_read: Handle = ptr::null_mut();
            let mut out_write: Handle = ptr::null_mut();
            // SAFETY: out-pointers to live locals, no attributes (the handles
            // are not inheritable, which the extended-startupinfo child does
            // not need: the console attaches its own std handles).
            if unsafe { CreatePipe(&mut in_read, &mut in_write, ptr::null_mut(), 0) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if unsafe { CreatePipe(&mut out_read, &mut out_write, ptr::null_mut(), 0) } == 0 {
                let error = io::Error::last_os_error();
                close_handle(in_read);
                close_handle(in_write);
                return Err(error);
            }
            let grid = Coord::grid(columns, rows);
            let mut console: Handle = ptr::null_mut();
            // SAFETY: both pipe ends are live handles we own; the console
            // out-pointer is a live local.
            let created = unsafe { CreatePseudoConsole(grid, in_read, out_write, 0, &mut console) };
            // The console holds its own references; our copies of the ends it
            // consumed are closed whatever happened.
            close_handle(in_read);
            close_handle(out_write);
            if created != 0 {
                close_handle(out_read);
                close_handle(in_write);
                return Err(hresult(created, "create the pseudo-console"));
            }
            let console = ConsoleGuard(console);

            let mut list_size = 0_usize;
            // SAFETY: a sizing call with a null list; failure with the size
            // written is the documented contract.
            unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut list_size) };
            // SAFETY: the heap is the process heap and the size came from the
            // sizing call above; zeroed so the attribute list starts clean.
            let list = unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, list_size) };
            if list.is_null() {
                close_handle(out_read);
                close_handle(in_write);
                return Err(io::Error::last_os_error());
            }
            let mut startup = StartupInfoExW {
                base: StartupInfoW {
                    cb: STARTUP_INFO_SIZE,
                    // With the parent's std handles redirected (a test harness
                    // or CI runner is exactly that), a child created without
                    // STARTF_USESTDHANDLES attaches to the inherited console
                    // instead of the pseudoconsole. Null std handles plus the
                    // flag force the pseudoconsole to supply them.
                    flags: STARTF_USESTDHANDLES,
                    ..StartupInfoW::default()
                },
                attribute_list: list,
            };
            let prepared = unsafe {
                // SAFETY: `list` is a live allocation of `list_size` bytes.
                InitializeProcThreadAttributeList(list, 1, 0, &mut list_size) != 0
                    // SAFETY: one attribute, the console handle by value.
                    && UpdateProcThreadAttribute(
                        list,
                        0,
                        PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                        console.0,
                        size_of::<Handle>(),
                        ptr::null_mut(),
                        ptr::null_mut(),
                    ) != 0
            };
            if !prepared {
                let error = io::Error::last_os_error();
                // SAFETY: list was allocated above and is ours to free.
                unsafe {
                    DeleteProcThreadAttributeList(list);
                    HeapFree(GetProcessHeap(), 0, list)
                };
                close_handle(out_read);
                close_handle(in_write);
                return Err(error);
            }

            let command_line = std::iter::once(program)
                .chain(arguments.iter().copied())
                .map(quote_argument)
                .collect::<Vec<_>>()
                .join(" ");
            let mut command_line = wide(&command_line);
            let mut environment_block = environment_block(environment);
            // An empty environment list means inherit: a null pointer hands
            // the child the parent's block (SystemRoot among it, which cmd
            // cannot start without). CREATE_UNICODE_ENVIRONMENT is ignored
            // in that case.
            let environment_pointer = if environment.is_empty() {
                ptr::null_mut()
            } else {
                environment_block.as_mut_ptr().cast::<c_void>()
            };
            let mut information = ProcessInformation {
                process: ptr::null_mut(),
                thread: ptr::null_mut(),
                process_id: 0,
                thread_id: 0,
            };
            // SAFETY: every pointer names a live local or a NUL-terminated
            // wide buffer that outlives the call; the environment pointer is
            // either null (inherit the parent's block) or a live double-NUL
            // terminated Unicode buffer.
            let spawned = unsafe {
                CreateProcessW(
                    ptr::null(),
                    command_line.as_mut_ptr(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                    environment_pointer,
                    ptr::null(),
                    &mut startup,
                    &mut information,
                )
            };
            // SAFETY: the attribute list is ours and no longer needed.
            unsafe {
                DeleteProcThreadAttributeList(list);
                HeapFree(GetProcessHeap(), 0, list)
            };
            if spawned == 0 {
                let error = io::Error::last_os_error();
                close_handle(out_read);
                close_handle(in_write);
                return Err(error);
            }
            close_handle(information.thread);
            // A second reference to the child for the waiter thread: waiting
            // must not race the Pty's own close of its handle.
            let mut wait_handle: Handle = ptr::null_mut();
            // SAFETY: -1 is the current-process pseudo-handle on both sides,
            // information.process is live and ours, and DUPLICATE_SAME_ACCESS
            // fills wait_handle with an equivalent reference.
            let duplicated = unsafe {
                DuplicateHandle(
                    (-1isize) as Handle,
                    information.process,
                    (-1isize) as Handle,
                    &mut wait_handle,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            if duplicated == 0 {
                let error = io::Error::last_os_error();
                close_handle(out_read);
                close_handle(in_write);
                close_handle(information.process);
                return Err(error);
            }
            // The pipes' surviving ends become owned Files here.
            // SAFETY: both handles are live, open, and uniquely owned.
            let (input, mut reader) = unsafe {
                (
                    File::from_raw_handle(in_write as RawHandle),
                    File::from_raw_handle(out_read as RawHandle),
                )
            };

            let (sender, output) = mpsc::channel();
            thread::spawn(move || {
                let mut buffer = [0u8; CHUNK];
                loop {
                    match reader.read(&mut buffer) {
                        // A closed console reports end of file or a broken
                        // pipe; both mean the program has gone.
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            if sender.send(buffer[..read].to_vec()).is_err() {
                                break;
                            }
                            if let Some(wake) = wake.as_ref() {
                                wake();
                            }
                        }
                    }
                }
            });

            // Hand the console to the Pty without the guard closing it: the
            // guard exists for the error paths above, and from here the cell
            // owns the handle (the waiter thread, close(), and Drop manage it
            // under the lock).
            let console_handle = console.0;
            std::mem::forget(console);
            let console = Arc::new(ConsoleCell(Mutex::new(console_handle)));
            let waiter_console = Arc::clone(&console);
            let wait_handle = WaitHandle(wait_handle);
            thread::spawn(move || {
                // Bound whole first so the closure takes the wrapper: any
                // field-shaped capture would move the bare raw handle, which
                // is not Send.
                let whole = wait_handle;
                let WaitHandle(wait_handle) = whole;
                // SAFETY: wait_handle is this thread's own reference; the
                // wait ends when the child exits, which is when the console
                // must go for readers to see the end of the stream.
                unsafe { WaitForSingleObject(wait_handle, INFINITE) };
                close_handle(wait_handle);
                close_console(&waiter_console);
            });
            Ok(Self {
                input,
                console,
                process: information.process,
                output,
            })
        }

        /// The channel every byte the program prints arrives on.
        #[must_use]
        pub const fn output(&self) -> &Receiver<Vec<u8>> {
            &self.output
        }

        /// Sends keystrokes to the program.
        ///
        /// # Errors
        ///
        /// Returns the write error, including the one that means the program
        /// has already gone.
        pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.input.write_all(bytes)
        }

        /// Tells the program its grid changed.
        ///
        /// # Errors
        ///
        /// Returns the HRESULT from `ResizePseudoConsole`.
        pub fn resize(&self, columns: u16, rows: u16) -> io::Result<()> {
            let grid = Coord::grid(columns, rows);
            // A poisoned lock still guards a live or nulled handle; the
            // nulling discipline, not the poison flag, says which.
            let console = self
                .console
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if console.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "the console went with the program",
                ));
            }
            // SAFETY: the console handle is live under the lock.
            let result = unsafe { ResizePseudoConsole(*console, grid) };
            if result != 0 {
                return Err(hresult(result, "resize the pseudo-console"));
            }
            Ok(())
        }

        /// Whether the program has finished, and with what status.
        ///
        /// # Errors
        ///
        /// Returns the error from waiting on the child.
        pub fn finished(&mut self) -> io::Result<Option<i32>> {
            // SAFETY: the process handle is live or the child already exited;
            // a zero timeout only polls.
            let state = unsafe { WaitForSingleObject(self.process, 0) };
            if state != WAIT_OBJECT_0 {
                return Ok(None);
            }
            let mut code: Dword = 0;
            // SAFETY: the process handle is live and signaled.
            if unsafe { GetExitCodeProcess(self.process, &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // The same reinterpretation std's ExitStatus::code makes on
            // Windows: an NTSTATUS crash code reads as a negative number.
            Ok(Some(i32::from_ne_bytes(code.to_ne_bytes())))
        }

        /// Stops the program and reaps it.
        ///
        /// # Errors
        ///
        /// Returns the error from waiting, except for a program that had
        /// already exited, which is success.
        pub fn close(&mut self) -> io::Result<()> {
            if self.finished()?.is_none() {
                // SAFETY: the process handle is live; terminating an already
                // exited child fails harmlessly and is ignored, matching the
                // Unix arm's sweep-after-exit.
                unsafe { TerminateProcess(self.process, 1) };
                // SAFETY: as above; waits for the termination to land.
                unsafe { WaitForSingleObject(self.process, INFINITE) };
            }
            close_console(&self.console);
            Ok(())
        }
    }

    impl Drop for Pty {
        fn drop(&mut self) {
            close_console(&self.console);
            close_handle(self.process);
        }
    }

    /// Quotes one command-line word the way the C runtime parses it.
    fn quote_argument(word: &str) -> String {
        if !word.is_empty()
            && !word
                .chars()
                .any(|character| character.is_whitespace() || character == '"')
        {
            return word.to_owned();
        }
        let mut quoted = String::from('"');
        let mut backslashes = 0_usize;
        for character in word.chars() {
            match character {
                '\\' => backslashes += 1,
                '"' => {
                    quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                    backslashes = 0;
                    quoted.push('"');
                }
                _ => {
                    quoted.push_str(&"\\".repeat(backslashes));
                    backslashes = 0;
                    quoted.push(character);
                }
            }
        }
        quoted.push_str(&"\\".repeat(backslashes * 2));
        quoted.push('"');
        quoted
    }

    /// The double-NUL-terminated Unicode environment block, sorted as
    /// `CreateProcessW` expects.
    fn environment_block(environment: &[(&str, &str)]) -> Vec<u16> {
        let mut pairs: Vec<String> = environment
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        pairs.sort_by_key(|pair| pair.to_uppercase());
        let mut block: Vec<u16> = pairs
            .join("\0")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        block.push(0);
        block
    }
}

#[cfg(all(test, windows))]
mod pty_windows_tests {
    use super::pty::Pty;
    use std::time::{Duration, Instant};

    // Runs on the windows-2022 CI job: cmd under a real ConPTY must carry
    // output over the channel, report its exit status, and close cleanly.
    #[test]
    fn conpty_carries_output_status_and_shutdown() {
        let system_root = std::env::var("SystemRoot").expect("SystemRoot");
        let mut pty = Pty::spawn(
            "cmd.exe",
            &["/c", "echo cobalt-pty-ok && exit 3"],
            &[("SystemRoot", system_root.as_str())],
            80,
            24,
        )
        .expect("spawn cmd under ConPTY");
        // Wait on the child first, then drain the channel until the reader
        // hangs up: the exit status and the captured bytes diagnose attach
        // and plumbing separately instead of conflating them in one timeout.
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(code) = pty.finished().expect("poll the child") {
                break code;
            }
            assert!(Instant::now() < deadline, "cmd did not exit");
            std::thread::sleep(Duration::from_millis(50));
        };
        let mut output = String::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            match pty.output().recv_timeout(Duration::from_millis(250)) {
                Ok(chunk) => output.push_str(&String::from_utf8_lossy(&chunk)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if output.contains("cobalt-pty-ok") {
                break;
            }
        }
        assert_eq!(status, 3, "cmd exit status (output so far: {output:?})");
        assert!(output.contains("cobalt-pty-ok"), "output was: {output:?}");
        pty.close().expect("close after exit");
    }
}

#[cfg(all(test, unix))]
mod pty_tests {
    use super::pty::Pty;
    use std::time::{Duration, Instant};

    /// devpts answers `EPERM` or a missing slave node (`ENOENT`) transiently
    /// when the host is loaded, most often under qemu-user, which has no real
    /// devpts at all. Give every environment a few attempts. Only qemu gets to
    /// skip by name with the reason when a terminal keeps refusing, because
    /// `KOBO_QEMU_EMULATED` is set only by the device-emulated CI job; on a
    /// real host a pty that stays unavailable is a genuine failure.
    fn spawn(
        program: &str,
        arguments: &[&str],
        environment: &[(&str, &str)],
        columns: u16,
        rows: u16,
    ) -> Option<Pty> {
        for _ in 0..3 {
            match Pty::spawn(program, arguments, environment, columns, rows) {
                Ok(pty) => return Some(pty),
                // qemu-user's devpts is unreliable beyond the open itself:
                // ptsname can also come back as a NUL-filled buffer, which
                // surfaces here as an invalid file name, and the slave node
                // open can race devpts and answer NotFound.
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::PermissionDenied
                            | std::io::ErrorKind::InvalidInput
                            | std::io::ErrorKind::NotFound
                    ) =>
                {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(error) => panic!("a terminal: {error}"),
            }
        }
        if std::env::var_os("KOBO_QEMU_EMULATED").is_some() {
            eprintln!(
                "skipped under qemu-user: the emulated devpts keeps refusing a terminal (EPERM/ENOENT)"
            );
            return None;
        }
        panic!("a terminal: still unavailable after three attempts (EPERM/ENOENT)")
    }

    /// Collects output until `needle` appears or the patience runs out.
    fn wait_for(pty: &Pty, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = String::new();
        while Instant::now() < deadline {
            match pty.output().recv_timeout(Duration::from_millis(200)) {
                Ok(chunk) => seen.push_str(&String::from_utf8_lossy(&chunk)),
                Err(_) => continue,
            }
            if seen.contains(needle) {
                break;
            }
        }
        seen
    }

    #[test]
    fn a_program_started_on_a_terminal_answers_what_is_typed_at_it() {
        // The whole point, exercised for real rather than described: bytes
        // written go in as keystrokes and what the program prints comes back.
        let Some(mut pty) = spawn("/bin/sh", &[], &[("PS1", "$ ")], 53, 20) else {
            return;
        };
        pty.write(b"echo COBALT_ONE\n").expect("typing");
        let seen = wait_for(&pty, "COBALT_ONE");
        assert!(seen.contains("COBALT_ONE"), "saw {seen:?}");
        pty.close().expect("closing");
    }

    #[test]
    fn the_program_is_told_the_grid_it_has() {
        // A program that is not told its size assumes eighty columns and draws
        // off the side of a panel that has fifty-three.
        let Some(mut pty) = spawn("/bin/sh", &[], &[("PS1", "$ ")], 53, 37) else {
            return;
        };
        pty.write(b"stty size\n").expect("typing");
        let seen = wait_for(&pty, "37 53");
        assert!(seen.contains("37 53"), "saw {seen:?}");
        pty.close().expect("closing");
    }

    #[test]
    fn a_program_that_ends_is_reported_rather_than_read_forever() {
        let Some(mut pty) = spawn("/bin/sh", &["-c", "exit 3"], &[], 53, 20) else {
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut status = None;
        while Instant::now() < deadline && status.is_none() {
            status = pty.finished().expect("waiting");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(status, Some(3));
    }

    #[test]
    fn closing_stops_a_program_that_would_otherwise_run_forever() {
        let Some(mut pty) = spawn(
            "/bin/sh",
            &["-c", "while true; do sleep 1; done"],
            &[],
            53,
            20,
        ) else {
            return;
        };
        assert_eq!(pty.finished().expect("waiting"), None);
        pty.close().expect("closing");
        assert!(pty.finished().expect("waiting").is_some());
    }

    #[test]
    fn the_grid_can_change_while_the_program_is_running() {
        let Some(mut pty) = spawn("/bin/sh", &[], &[("PS1", "$ ")], 53, 20) else {
            return;
        };
        pty.resize(40, 10).expect("resizing");
        pty.write(b"stty size\n").expect("typing");
        let seen = wait_for(&pty, "10 40");
        assert!(seen.contains("10 40"), "saw {seen:?}");
        pty.close().expect("closing");
    }
}

#[cfg(test)]
mod tests {
    use super::{hwtcon, input, ior, iow, iowr, mxcfb};
    #[cfg(feature = "device-write")]
    use std::fs::File;

    /// Killing a panel session used to skip the whole teardown, leaving the
    /// owner holding a device that showed a stale image, answered no touch and
    /// ignored the power button until the recovery watchdog noticed, up to two
    /// minutes later. The signal has to arrive as data the session loop can
    /// act on instead of ending the process where it stands.
    #[cfg(feature = "device-write")]
    #[test]
    fn a_termination_signal_arrives_as_something_to_act_on() {
        use super::stop;
        stop::forget_for_test();
        assert_eq!(stop::requested(), None);
        stop::catch_requests().expect("install the handlers");

        // Sending it to ourselves is the whole point: if the handler were not
        // installed this call would end the test process.
        let pid = i32::try_from(std::process::id()).expect("test process id fits in i32");
        super::process::signal(pid, stop::SIGTERM).expect("signal this process");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while stop::requested().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert_eq!(stop::requested(), Some(stop::SIGTERM));
        assert_eq!(stop::name(stop::SIGTERM), "SIGTERM");
        stop::forget_for_test();
    }

    #[test]
    fn ioctl_numbers_match_vendor_arm_uapi() {
        assert_eq!(input::EVIOCGABS_MT_POSITION_X, 0x8018_4575);
        assert_eq!(input::EVIOCGABS_MT_POSITION_Y, 0x8018_4576);
        assert_eq!(hwtcon::HWTCON_SEND_UPDATE, 0x4024_462e);
        assert_eq!(hwtcon::HWTCON_WAIT_FOR_UPDATE_COMPLETE, 0xc008_462f);
        assert_eq!(mxcfb::MXCFB_SEND_UPDATE, 0x4048_462e);
        assert_eq!(mxcfb::MXCFB_WAIT_FOR_UPDATE_COMPLETE, 0xc008_462f);
        assert_eq!(ior(b'E', 0x75, 24), 0x8018_4575);
        assert_eq!(iow(b'F', 0x2e, 36), 0x4024_462e);
        assert_eq!(iow(b'F', 0x2e, 72), 0x4048_462e);
        assert_eq!(iowr(b'F', 0x2f, 8), 0xc008_462f);
    }

    /// The capability query is the same request `touch_snapshot` already
    /// sends for keys, built from the event type rather than spelled out.
    #[test]
    fn the_capability_query_is_numbered_by_event_type() {
        assert_eq!(input::eviocgbit(input::EV_KEY, 96), ior(b'E', 0x21, 96));
        assert_eq!(input::eviocgbit(input::EV_KEY, 96), 0x8060_4521);
        assert_eq!(input::eviocgbit(input::EV_ABS, 96), 0x8060_4523);
    }

    /// The two backends share a number here, and that is not a coincidence to
    /// be tidied away: the marker struct is the same eight bytes on both, so
    /// the wait half of the interface needs no second implementation.
    #[test]
    fn both_backends_wait_on_the_same_request() {
        assert_eq!(
            hwtcon::HWTCON_WAIT_FOR_UPDATE_COMPLETE,
            mxcfb::MXCFB_WAIT_FOR_UPDATE_COMPLETE
        );
        assert_ne!(hwtcon::HWTCON_SEND_UPDATE, mxcfb::MXCFB_SEND_UPDATE);
    }

    /// A waveform constant taken from the wrong backend does not fail: it
    /// draws the wrong thing. Ask an i.MX6 panel for hwtcon's `GL16` and it
    /// runs `GC4`; ask it for hwtcon's `A2` and it runs `GLR16`.
    #[test]
    fn the_two_backends_number_their_waveforms_differently() {
        assert_eq!(hwtcon::WAVEFORM_GLR16, 4);
        assert_eq!(hwtcon::WAVEFORM_A2, 6);
        assert_eq!(mxcfb::WAVEFORM_GL16, 5);
        assert_eq!(mxcfb::WAVEFORM_A2, 4);
        assert_ne!(hwtcon::WAVEFORM_GL16, mxcfb::WAVEFORM_GL16);
        assert_ne!(hwtcon::WAVEFORM_A2, mxcfb::WAVEFORM_A2);

        // The three the two backends genuinely agree on.
        assert_eq!(hwtcon::WAVEFORM_INIT, mxcfb::WAVEFORM_INIT);
        assert_eq!(hwtcon::WAVEFORM_DU, mxcfb::WAVEFORM_DU);
        assert_eq!(hwtcon::WAVEFORM_GC16, mxcfb::WAVEFORM_GC16);
        assert_eq!(hwtcon::WAVEFORM_AUTO, mxcfb::WAVEFORM_AUTO);
    }

    #[test]
    fn mxcfb_offsets_match_vendor_c_layout() {
        use std::mem::offset_of;

        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, update_region), 0);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, waveform_mode), 16);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, update_mode), 20);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, update_marker), 24);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, temp), 28);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, flags), 32);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, dither_mode), 36);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, quant_bit), 40);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateData, alt_buffer_data), 44);

        assert_eq!(offset_of!(mxcfb::MxcfbAltBufferData, phys_addr), 0);
        assert_eq!(offset_of!(mxcfb::MxcfbAltBufferData, width), 4);
        assert_eq!(offset_of!(mxcfb::MxcfbAltBufferData, height), 8);
        assert_eq!(offset_of!(mxcfb::MxcfbAltBufferData, alt_update_region), 12);

        // Without these, swapping `top` and `left` would keep every size and
        // every offset above correct, and put every update in the wrong place.
        assert_eq!(offset_of!(mxcfb::MxcfbRect, top), 0);
        assert_eq!(offset_of!(mxcfb::MxcfbRect, left), 4);
        assert_eq!(offset_of!(mxcfb::MxcfbRect, width), 8);
        assert_eq!(offset_of!(mxcfb::MxcfbRect, height), 12);

        assert_eq!(offset_of!(mxcfb::MxcfbUpdateMarkerData, update_marker), 0);
        assert_eq!(offset_of!(mxcfb::MxcfbUpdateMarkerData, collision_test), 4);
    }

    #[test]
    fn hwtcon_offsets_match_vendor_c_layout() {
        use std::mem::offset_of;

        assert_eq!(offset_of!(hwtcon::HwtconUpdateData, update_region), 0);
        assert_eq!(offset_of!(hwtcon::HwtconUpdateData, waveform_mode), 16);
        assert_eq!(offset_of!(hwtcon::HwtconUpdateData, update_mode), 20);
        assert_eq!(offset_of!(hwtcon::HwtconUpdateData, update_marker), 24);
        assert_eq!(offset_of!(hwtcon::HwtconUpdateData, flags), 28);
        assert_eq!(offset_of!(hwtcon::HwtconUpdateData, dither_mode), 32);
    }

    #[cfg(feature = "device-write")]
    #[test]
    fn device_write_wrappers_have_vendor_requests() {
        let send: fn(&File, &mut hwtcon::HwtconUpdateData) -> std::io::Result<()> =
            hwtcon::send_update;
        let wait: fn(&File, &mut hwtcon::HwtconUpdateMarkerData) -> std::io::Result<()> =
            hwtcon::wait_for_update_complete;
        let mxcfb_send: fn(&File, &mut mxcfb::MxcfbUpdateData) -> std::io::Result<()> =
            mxcfb::send_update;
        let mxcfb_wait: fn(&File, &mut mxcfb::MxcfbUpdateMarkerData) -> std::io::Result<()> =
            mxcfb::wait_for_update_complete;
        let _ = (send, wait, mxcfb_send, mxcfb_wait);
    }
}

#[cfg(test)]
mod space_tests {
    #[test]
    fn a_real_filesystem_reports_something_plausible() {
        let free = super::free_space(std::path::Path::new(".")).expect("a readable filesystem");
        assert!(
            free > 0,
            "a filesystem with a checkout on it reported empty"
        );
    }

    #[test]
    fn a_path_that_is_not_there_is_not_an_answer() {
        // "Do not know" and "no room" are different, and a caller that
        // confused them would refuse every write on an unusual device.
        assert_eq!(
            super::free_space(std::path::Path::new("/no/such/place/at/all")),
            None
        );
    }

    #[test]
    fn a_path_with_a_nul_in_it_is_refused_rather_than_truncated() {
        assert_eq!(
            super::free_space(std::path::Path::new("a\u{0}b")),
            None,
            "a path was cut at the NUL and some other filesystem was measured"
        );
    }
}
