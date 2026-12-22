//! Init for tools/legacy/arm-smoke.py. Never deployed to a reader.
#[cfg(not(all(target_os = "linux", target_arch = "arm")))]
fn main() {}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
#[path = "legacy-isolation/apps.rs"]
mod apps;

#[cfg(all(target_os = "linux", target_arch = "arm"))]
fn main() {
    guest::run();
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
mod guest {
    use kobo_abi::sandbox::{Sandbox, SyscallTrace, IDENTITY_BASE};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::process::Command;

    fn check_doctor() {
        // These are synthetic version files. No framebuffer or touch device
        // is emulated. The doctor must report the identity before failing.
        for (prefix, product) in [
            ("N514", 360),
            ("N250", 370),
            ("N437", 371),
            ("N587", 372),
            ("N709", 373),
            ("N867", 374),
            ("N236", 375),
            ("N709", 381),
        ] {
            std::fs::write("/mnt/onboard/.kobo/version",
                format!("{prefix}SYNTHETIC,kernel,4.38.23684,x,y,00000000-0000-0000-0000-000000000{product}\n")).unwrap();
            let result = Command::new("/doctor").output().unwrap();
            assert_eq!(result.status.code(), Some(1));
            let report = String::from_utf8(result.stdout).unwrap();
            assert!(report.contains(&format!("device-code={product}")));
            assert!(report.contains("legacy reader:"));
            assert!(report.contains("sandbox: PR_GET_NO_NEW_PRIVS"));
            assert!(!report.contains("SYNTHETIC"));
            assert!(String::from_utf8_lossy(&result.stderr).contains("open framebuffer read-only"));
            if product == 370 {
                print!("{report}");
            }
        }
        println!("legacy-test: eight synthetic identities checked");
    }

    fn check_child() {
        // SAFETY: these calls only read the current credentials.
        assert_eq!(
            unsafe { (libc::getuid(), libc::getgid()) },
            (IDENTITY_BASE, IDENTITY_BASE)
        );
        assert!(Path::new("/app").is_file() && !Path::new("/init").exists());
        UnixStream::pair().unwrap();
        let denied = std::net::UdpSocket::bind("0.0.0.0:0").unwrap_err();
        assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
        println!("legacy-test: isolated child");
    }

    fn check_launch() {
        let sandbox = Sandbox::new(Path::new("/jail"), 0).unwrap();
        let mut command = Command::new("/app");
        command.arg("child");
        let trace = sandbox.configure(&mut command);
        println!("legacy-test: tracing={trace}");
        let launch = if trace {
            SyscallTrace::spawn(command).map(|(child, tracer)| (child, Some(tracer)))
        } else {
            command.spawn().map(|child| (child, None))
        };
        match launch {
            Ok((mut child, tracer)) => {
                if let Some(t) = tracer {
                    t.wait_until_detached(std::time::Duration::from_secs(5));
                    assert!(t.is_detached() && t.failure().is_none());
                }
                assert!(child.wait().unwrap().success());
                println!("legacy-test: sandbox passed");
            }
            Err(error) => println!("legacy-test: launch refused {error}"),
        }
    }

    // Test the two kernel requirements independently. A failure before exec
    // would otherwise hide the trace option required after exec. Only our
    // own disposable init child is involved, never another process.
    fn check_kernel() {
        // SAFETY: PID 1 is single-threaded here. The child makes only
        // async-signal-safe calls and exits without running any destructors.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            unsafe {
                if libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) == 0 {
                    libc::raise(libc::SIGSTOP);
                }
                libc::_exit(1);
            }
        }
        let mut status = 0;
        // SAFETY: wait for our own child to stop, query one option and
        // terminate it before running the final privilege-ceiling test.
        unsafe {
            assert_eq!(libc::waitpid(pid, &raw mut status, 0), pid);
            assert!(libc::WIFSTOPPED(status));
            let result = libc::ptrace(libc::PTRACE_SETOPTIONS, pid, 0, libc::PTRACE_O_EXITKILL);
            println!("legacy-test: exitkill={}", result == 0);
            assert_eq!(libc::kill(pid, libc::SIGKILL), 0);
            assert_eq!(libc::waitpid(pid, &raw mut status, 0), pid);
            assert!(libc::WIFSIGNALED(status));
            let result = libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
            println!("legacy-test: set_no_new_privs={}", result == 0);
        }
    }

    pub fn run() {
        if std::env::args().nth(1).as_deref() == Some("child") {
            check_child();
            return;
        }
        assert_eq!(std::process::id(), 1, "init only in a disposable guest");
        // SAFETY: the initramfs has a dedicated empty /proc directory.
        assert_eq!(
            unsafe {
                libc::mount(
                    c"proc".as_ptr(),
                    c"/proc".as_ptr(),
                    c"proc".as_ptr(),
                    0,
                    std::ptr::null(),
                )
            },
            0
        );
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
        println!("legacy-test: kernel {}", release.trim());
        check_doctor();
        check_launch();
        super::apps::run();
        check_kernel();
        println!("legacy-test: complete");
        // The runner removes this VM after the serial transcript is complete.
        loop {
            std::thread::park();
        }
    }
}
