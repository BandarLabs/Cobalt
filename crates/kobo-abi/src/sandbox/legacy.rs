//! Explicit ARM launch policy for reviewed apps on pre-3.5 readers.
//! Never selected by an error in the normal sandbox.
use super::{
    get_registers, no_new_privs, ptrace_syscall, set_registers, set_syscall, Sandbox,
    SyscallStopState, SyscallTrace, TracePolicy,
};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};

impl Sandbox {
    /// Starts one admitted /app in a freshly prepared root. The caller must
    /// supply a private root-owned jail and a verified static executable.
    /// This policy always requires syscall supervision.
    ///
    /// # Errors
    /// Refuses a different executable, unsafe jail, unexpected kernel, or a
    /// failed credential, resource, parent-death or trace operation.
    pub fn spawn_legacy_app(self, mut command: Command) -> io::Result<(Child, SyscallTrace)> {
        if command.get_program() != OsStr::new("/app")
            || !matches!(no_new_privs(), Err(e) if e.raw_os_error() == Some(libc::EINVAL))
        {
            return Err(io::Error::other("legacy app launch is unavailable"));
        }
        let root = Path::new(OsStr::from_bytes(self.root.as_bytes()));
        validate_root(root)?;
        prepare_random(root)?;
        let parent = std::process::id();
        // SAFETY: only allocation-free child transitions run before exec.
        unsafe {
            command.pre_exec(move || self.enter_legacy(parent));
        }
        SyscallTrace::start(command, TracePolicy::LegacyApp)
    }

    unsafe fn enter_legacy(&self, parent: u32) -> io::Result<()> {
        protect_descriptors()?;
        self.enter_root()?;
        // A second task must be refused independently of the tracer.
        let one = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        if libc::setrlimit(libc::RLIMIT_NPROC, &raw const one) < 0
            || libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) < 0
        {
            return Err(io::Error::last_os_error());
        }
        self.drop_identity()?;
        // Linux clears this setting on credential changes. Install it last,
        // verify the spawning parent is still present, and never permit
        // further credential, prctl mutation or exec calls under supervision.
        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0 {
            return Err(io::Error::last_os_error());
        }
        if u32::try_from(libc::getppid()) != Ok(parent) {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
        Ok(())
    }
}

// Only standard I/O survives exec. Do this after fork so another daemon
// thread cannot add an inheritable descriptor between inspection and exec.
// Preserve the spawn error pipe until exec, including on any failure here.
unsafe fn protect_descriptors() -> io::Result<()> {
    let mut limits = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limits) < 0 {
        return Err(io::Error::last_os_error());
    }
    let end =
        i32::try_from(limits.rlim_max).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    for fd in 3..end {
        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EBADF) {
                return Err(error);
            }
        }
    }
    Ok(())
}

fn validate_root(root: &Path) -> io::Result<()> {
    let dir = fs::symlink_metadata(root)?;
    let app = fs::symlink_metadata(root.join("app"))?;
    if !dir.is_dir()
        || dir.uid() != 0
        || dir.mode() & 0o022 != 0
        || !app.is_file()
        || app.uid() != 0
        || app.nlink() != 1
        || app.mode() & 0o7777 != 0o555
    {
        return Err(io::Error::other("unsafe legacy app root or executable"));
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_name() == "app" {
            continue;
        }
        if entry.file_name() != "runtime.sock"
            || fs::symlink_metadata(entry.path())?.mode() & libc::S_IFMT != libc::S_IFSOCK
        {
            return Err(io::Error::other("unexpected file in legacy app root"));
        }
    }
    let path = std::ffi::CString::new(root.join("app").as_os_str().as_bytes())?;
    // SAFETY: the path and attribute name are terminated. A size query
    // writes no data. A filesystem without security xattrs cannot grant them.
    if unsafe {
        libc::lgetxattr(
            path.as_ptr(),
            c"security.capability".as_ptr(),
            std::ptr::null_mut(),
            0,
        )
    } >= 0
    {
        return Err(io::Error::other(
            "legacy app must have no file capabilities",
        ));
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENODATA | libc::ENOTSUP) => Ok(()),
        _ => Err(error),
    }
}

fn prepare_random(root: &Path) -> io::Result<()> {
    let dev = root.join("dev");
    fs::create_dir(&dev)?;
    fs::set_permissions(&dev, fs::Permissions::from_mode(0o555))?;
    let node = dev.join("urandom");
    let path = std::ffi::CString::new(node.as_os_str().as_bytes())?;
    // SAFETY: create only the kernel urandom device in the fresh directory.
    if unsafe { libc::mknod(path.as_ptr(), libc::S_IFCHR | 0o444, libc::makedev(1, 9)) } < 0 {
        return Err(io::Error::last_os_error());
    }
    fs::set_permissions(&node, fs::Permissions::from_mode(0o444))?;
    // Refuse nodev mounts before the app reaches its first random read.
    fs::File::open(node)?;
    Ok(())
}

// ARM EABI only. Restrict the single process to local IPC, memory, clocks,
// signals and ordinary file operations in the immutable jail. In particular
// there is no second exec, identity change, process creation or prctl setter.
fn allowed(pid: i32, regs: &super::ArmRegisters) -> bool {
    let (number, first) = (regs.r7, regs.r0);
    let Ok(n) = libc::c_long::try_from(number) else {
        return false;
    };
    match n {
        libc::SYS_socket | libc::SYS_socketpair => first == super::LOCAL_SOCKET_FAMILY
            && regs.r1 & 0xf == libc::SOCK_STREAM as u32 && regs.r2 == 0,
        libc::SYS_connect => runtime_address(pid, regs.r1, regs.r2),
        libc::SYS_sendto => regs.r4 == 0 && regs.r5 == 0,
        libc::SYS_prlimit64 => first == 0 && regs.r2 == 0,
        libc::SYS_prctl => first == libc::PR_GET_PDEATHSIG as u32,
        libc::SYS_read | libc::SYS_write | libc::SYS_readv | libc::SYS_writev
        | libc::SYS_open | libc::SYS_openat | libc::SYS_close | libc::SYS_lseek
        | libc::SYS__llseek | libc::SYS_fcntl64 | libc::SYS_fstat64 | libc::SYS_stat64
        | libc::SYS_fstatat64 | libc::SYS_statx | libc::SYS_access | libc::SYS_readlink
        | libc::SYS_pread64 | libc::SYS_mmap2 | libc::SYS_mprotect | libc::SYS_munmap
        | libc::SYS_mremap | libc::SYS_madvise | libc::SYS_brk | libc::SYS_futex
        | libc::SYS_getpid | libc::SYS_getppid | libc::SYS_gettid
        | libc::SYS_getuid32 | libc::SYS_getgid32 | libc::SYS_geteuid32 | libc::SYS_getegid32
        | libc::SYS_getgroups32 | libc::SYS_ugetrlimit | libc::SYS_getrandom
        | libc::SYS_set_tid_address | libc::SYS_set_robust_list
        | libc::SYS_rt_sigaction | libc::SYS_rt_sigprocmask | libc::SYS_sigaltstack
        | libc::SYS_sigreturn | libc::SYS_rt_sigreturn | libc::SYS_gettimeofday
        | libc::SYS_clock_gettime | libc::SYS_clock_getres | libc::SYS_clock_nanosleep
        | libc::SYS_nanosleep | libc::SYS_sched_yield | libc::SYS_poll | libc::SYS_ppoll
        | libc::SYS_pselect6 | libc::SYS_getsockname
        | libc::SYS_getpeername | libc::SYS_setsockopt | libc::SYS_getsockopt
        | libc::SYS_send | libc::SYS_recv | libc::SYS_recvfrom
        | libc::SYS_shutdown | libc::SYS_exit | libc::SYS_exit_group
        // ARM set_tls and the time64 counterparts of the permitted calls.
        | 0x000f_0005 | 403 | 406 | 407 | 413 | 414 | 422 => true,
        _ => false,
    }
}

// The SDK opens one pathname in its own jail. AF_UNIX alone would also
// allow abstract names outside that directory. Compare the entire 32-bit ARM
// sockaddr_un while the sole application thread is stopped. No writable file
// or shared memory object is supplied to the app.
fn runtime_address(pid: i32, pointer: u32, length: u32) -> bool {
    const ADDRESS: &[u8; 16] = b"\x01\x00/runtime.sock\0";
    if length != 16 || pointer.checked_add(15).is_none() {
        return false;
    }
    for offset in [0_u32, 4, 8, 12] {
        // SAFETY: the kernel copies a word from our own stopped tracee.
        // No expected word is -1, so unreadable memory is always refused.
        let word = unsafe { libc::ptrace(libc::PTRACE_PEEKDATA, pid, pointer + offset, 0) };
        let start = offset as usize;
        if word.to_ne_bytes() != ADDRESS[start..start + 4] {
            return false;
        }
    }
    true
}

pub(super) fn advance(pid: i32, state: &mut SyscallStopState) -> io::Result<()> {
    let mut regs = get_registers(pid)?;
    // ARM supplies 0 on entry and 1 on return in the saved IP register.
    if regs.intra_procedure != u32::from(!state.entering) {
        return Err(io::Error::other("unexpected ARM syscall stop"));
    }
    if state.entering {
        state.denied = !allowed(pid, &regs);
        // Select the actual dispatch number even on a kernel with OABI
        // compatibility. Never rely solely on the user-supplied r7 value.
        set_syscall(
            pid,
            if state.denied {
                libc::SYS_getpid
            } else {
                i32::try_from(regs.r7).map_err(|_| io::Error::other("invalid syscall"))?
            },
        )?;
    } else if state.denied {
        regs.r0 = u32::from_ne_bytes((-libc::EPERM).to_ne_bytes());
        set_registers(pid, &regs)?;
    }
    state.entering = !state.entering;
    ptrace_syscall(pid, 0)
}

// Detaching at TRACEEXIT precedes the actual exit. If the spawning thread
// leaves now, the kernel delivers the parent-death signal even on success.
// Observe completion without consuming the status owned by Child::wait.
pub(super) fn observe_exit(pid: i32) -> io::Result<()> {
    let id = u32::try_from(pid).map_err(|_| io::Error::other("invalid child pid"))?;
    let mut info = std::mem::MaybeUninit::uninit();
    loop {
        // SAFETY: waitid writes one siginfo and WNOWAIT leaves the child waitable.
        if unsafe {
            libc::waitid(
                libc::P_PID,
                id,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT,
            )
        } == 0
        {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}
