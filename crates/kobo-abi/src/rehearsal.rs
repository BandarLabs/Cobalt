//! The reader's rules for an application, kept on the computer it is written
//! on.
//!
//! A simulator that lets an application do what a reader refuses is worse
//! than none: the application passes every check and then stops on the
//! owner's reader. Books once waited for good on a thread the reader had
//! refused, and the picture it was drawing came out perfectly in the
//! simulator.
//!
//! A computer cannot keep every rule the way [`crate::sandbox`] does. That
//! needs root, and a kernel that is not a Mac's. What it can do is notice, so
//! here a broken rule ends the application rather than failing one call. That
//! is stricter than a reader on purpose: a refused call is easy to miss.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, ExitStatus};

/// The most memory a reader lets one application have.
pub const MEMORY_CEILING: u64 = 256 * 1024 * 1024;

/// What an application is using, as the computer it runs on counts it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Usage {
    pub threads: u32,
    /// Bytes of memory resident.
    pub memory: u64,
}

impl Usage {
    /// The rule this breaks, in words for the person writing the
    /// application.
    #[must_use]
    pub const fn breach(&self) -> Option<&'static str> {
        if self.threads > 1 {
            Some(
                "it started a thread. A reader refuses that, so the work never happens there. \
                 Do long work a step at a time instead: spawn Task::Sleep { seconds: 0 } and \
                 carry on when it comes back",
            )
        } else if self.memory > MEMORY_CEILING {
            Some("it used more than the 256 MB of memory a reader lets one application have")
        } else {
            None
        }
    }
}

/// Starts `program` under as many of the reader's rules as this computer can
/// keep: nothing of the environment, no files, no connection but `socket`,
/// and no other program. `settings` says which variables of the environment
/// are kept, for the ones that choose a fixture.
///
/// Windows keeps none of them, having nothing to keep them with.
#[must_use]
pub fn command(program: &Path, socket: &Path, settings: impl Fn(&str) -> bool) -> Command {
    let mut command = ruled(program, socket);
    // Windows cannot start a program without some of its own variables.
    #[cfg(not(windows))]
    {
        command.env_clear().current_dir("/");
        for (name, value) in std::env::vars_os() {
            if name.to_str().is_some_and(&settings) {
                command.env(name, value);
            }
        }
    }
    #[cfg(windows)]
    let _ = settings;
    command.env("KOBO_SOCKET", AsRef::<OsStr>::as_ref(socket));
    command
}

#[cfg(target_os = "linux")]
fn ruled(program: &Path, _socket: &Path) -> Command {
    let mut command = Command::new(program);
    crate::sandbox::end_on_a_refused_call(&mut command);
    command
}

#[cfg(target_os = "macos")]
fn ruled(program: &Path, socket: &Path) -> Command {
    const TOOL: &str = "/usr/bin/sandbox-exec";
    // A process already inside a sandbox may not start another, and then the
    // application runs with the thread and memory rules alone.
    let available = Command::new(TOOL)
        .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    let resolved = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !available {
        eprintln!("The Mac's sandbox is not available here, so files and connections the reader would refuse are not refused.");
        return Command::new(program);
    }
    let mut command = Command::new(TOOL);
    command
        .arg("-p")
        .arg(MAC_RULES)
        .arg("-D")
        .arg(format!("PROGRAM={}", resolved(program).display()))
        .arg("-D")
        .arg(format!("SOCKET={}", resolved(socket).display()))
        .arg(program);
    command
}

/// The places on a Mac an application would never find on a reader: people's
/// folders, other disks, and everything temporary. What is left is the
/// system's own, which the program loader reads from.
///
/// Only a connection to somewhere else ends the application. The system's own
/// libraries write to the log over a local socket, which is refused quietly.
#[cfg(target_os = "macos")]
const MAC_RULES: &str = "(version 1)
(allow default)
(deny process-fork (with send-signal SIGKILL))
(deny network*)
(allow network-outbound (literal (param \"SOCKET\")))
(deny network-outbound (remote ip) (with send-signal SIGKILL))
(deny network-bind (local ip) (with send-signal SIGKILL))
(deny file-write*)
(deny file-read-data
  (subpath \"/Users\") (subpath \"/Volumes\") (subpath \"/private/tmp\")
  (subpath \"/private/var/folders\") (subpath \"/opt\") (subpath \"/usr/local\"))
(allow file-read-data (literal (param \"PROGRAM\")))";

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn ruled(program: &Path, _socket: &Path) -> Command {
    Command::new(program)
}

/// The rule an application was ended for breaking, if that is how it ended.
#[must_use]
pub fn ended_for(status: ExitStatus) -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::ExitStatusExt;
        (status.signal() == Some(libc::SIGSYS)).then_some(
            "it started a thread or another program, or opened a connection of its own. A reader \
             refuses all three. Do long work a step at a time, and fetch with Context::spawn",
        )
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::ExitStatusExt;
        (status.signal() == Some(libc::SIGKILL)).then_some(
            "it started another program or opened a connection of its own. A reader refuses \
             both. Fetch with Context::spawn",
        )
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = status;
        None
    }
}

/// What the process `pid` is using now. `None` once it has gone, and where
/// the computer has no cheap way to say.
#[must_use]
pub fn usage(pid: u32) -> Option<Usage> {
    #[cfg(target_os = "macos")]
    {
        let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::zeroed();
        let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_taskinfo>()).ok()?;
        // SAFETY: the buffer is as long as the call is told it is, and every
        // field of it is an integer, for which zero is a value.
        let info = unsafe {
            let written = libc::proc_pidinfo(
                libc::c_int::try_from(pid).ok()?,
                libc::PROC_PIDTASKINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            );
            if written != size {
                return None;
            }
            info.assume_init()
        };
        Some(Usage {
            threads: u32::try_from(info.pti_threadnum).ok()?,
            memory: info.pti_resident_size,
        })
    }
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let field = |name: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        };
        Some(Usage {
            threads: u32::try_from(field("Threads:")?).ok()?,
            memory: field("VmRSS:").unwrap_or(0) * 1024,
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    /// One of the system's own programs, as the application.
    fn application(program: &str) -> Command {
        command(Path::new(program), Path::new("/nowhere.sock"), |name| {
            name.starts_with("KOBO_")
        })
    }

    #[test]
    fn an_application_that_keeps_the_rules_runs_with_nothing_of_the_owners() {
        let told = application("/usr/bin/env")
            .env("KOBO_CHOSEN", "yes")
            .output()
            .expect("start");
        assert!(told.status.success(), "{}", told.status);
        let told = String::from_utf8(told.stdout).expect("names and values");
        let has = |name: &str| told.lines().any(|line| line.starts_with(name));
        assert!(has("KOBO_SOCKET=/nowhere.sock") && has("KOBO_CHOSEN=yes"));
        assert!(!has("PATH=") && !has("HOME=") && !has("USER="), "{told}");

        let place = application("/bin/pwd").output().expect("start");
        assert_eq!(place.stdout, b"/\n");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_connection_or_another_program_ends_the_application() {
        for (program, arguments) in [
            ("/usr/bin/nc", ["-z", "127.0.0.1", "9"].as_slice()),
            ("/bin/sh", ["-c", "/bin/ls; :"].as_slice()),
        ] {
            let ended = application(program)
                .args(arguments)
                .output()
                .expect("start");
            assert!(
                ended_for(ended.status).is_some(),
                "{program}: {}",
                ended.status
            );
        }
        let read = application("/bin/cat")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
            .output()
            .expect("start");
        assert!(!read.status.success() && read.stdout.is_empty());
    }

    /// Made in the child once the filter is on it, so that each is the first
    /// thing the application does.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_connection_or_another_program_ends_the_application() {
        use std::os::unix::process::CommandExt;

        type Deed = fn() -> libc::c_long;

        // Set only by the device-emulated CI job. The reader's own kernel and
        // the computers that run the simulator both have the filter.
        if std::env::var_os("KOBO_QEMU_EMULATED").is_some() {
            eprintln!("skipped under qemu-user: it has no seccomp filter to install");
            return;
        }

        let connect: Deed =
            || unsafe { libc::c_long::from(libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0)) };
        let clone: Deed = || unsafe { libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0) };
        let own_socket: Deed =
            || unsafe { libc::c_long::from(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0)) };
        for (deed, ends) in [(connect, true), (clone, true), (own_socket, false)] {
            let mut application = application("/bin/pwd");
            // SAFETY: one system call, in the freshly forked child.
            unsafe {
                application.pre_exec(move || {
                    let _ = deed();
                    Ok(())
                });
            }
            let ended = application.output().expect("start");
            assert_eq!(ended_for(ended.status).is_some(), ends, "{}", ended.status);
        }
    }

    #[test]
    fn a_second_thread_and_too_much_memory_are_seen_from_outside() {
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || wait.recv());
        let used = usage(std::process::id()).expect("this process");
        assert!(used.threads > 1 && used.memory > 0, "{used:?}");
        assert!(used.breach().is_some_and(|why| why.contains("thread")));
        drop(stop);
        let _ = other.join();
        let at_the_ceiling = Usage {
            threads: 1,
            memory: MEMORY_CEILING,
        };
        assert_eq!(at_the_ceiling.breach(), None);
        let above = Usage {
            memory: MEMORY_CEILING + 1,
            ..at_the_ceiling
        };
        assert!(above.breach().is_some_and(|why| why.contains("memory")));
        assert_eq!(usage(u32::MAX), None);
    }
}
