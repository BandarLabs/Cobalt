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

    const PILOT: &str = "/mnt/onboard/.adds/cobalt-check-1/probe";

    fn check_pilot(product: u16, release: &str) {
        let result = Path::new("/mnt/onboard/.adds/cobalt-check-1/result.txt");
        let expected = match (product, release) {
            (360 | 370, k) if k.starts_with("2.6.35") => "PASS",
            (371..=375 | 381, k) if k.starts_with("3.0.35") => "PASS",
            _ => "KERNEL",
        };
        let run = || {
            let output = Command::new(PILOT).output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(output.stderr.is_empty());
            let message = String::from_utf8(output.stdout).unwrap();
            assert!(!message.contains("SYNTHETIC"));
            message
        };
        let message = run();
        println!("legacy-test: pilot {product} {message}");
        assert_eq!(
            std::fs::read_to_string(result).unwrap(),
            format!("CC1 {product} {expected}\n")
        );
        std::fs::write(result, "keep").unwrap();
        assert!(run().contains("Already checked"));
        assert_eq!(std::fs::read_to_string(result).unwrap(), "keep");
        std::fs::remove_file(result).unwrap();
        check_removal(product);
        assert!(std::fs::read_dir("/tmp").unwrap().next().is_none());
    }

    fn check_removal(product: u16) {
        use std::fs;
        let base = Path::new("/mnt/onboard/.adds");
        let dir = base.join("cobalt-check-1");
        let menu = base.join("nm");
        fs::create_dir(&menu).unwrap();
        fs::copy("/pilot-doc", menu.join("doc")).unwrap();
        fs::write(menu.join("cobalt-check-1"),
        "menu_item :main :Cobalt Check :cmd_output :9000:/mnt/onboard/.adds/cobalt-check-1/probe\n").unwrap();
        let run = |remove: bool| {
            let output = Command::new(PILOT).output().unwrap();
            assert!(output.status.success());
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).contains("Turn off and on"),
                remove
            );
            assert_eq!(menu.join("uninstall").exists(), remove);
            assert_eq!(dir.join("removing.txt").exists(), remove);
            fs::remove_file(dir.join("result.txt")).unwrap();
        };
        if product == 370 {
            run(false);
            fs::write(dir.join("stock.txt"), "CC1 370 4.37.21586 v0.6.0 new\n").unwrap();
            run(false);
        }
        // Exercise the firmware value in the receipt separately from the
        // earlier doctor fixture. Restore that fixture for the doctor.
        let version = "/mnt/onboard/.kobo/version";
        let original = fs::read_to_string(version).unwrap();
        let build = match product {
            360 => "4.6.1",
            370 => "4.20.14622",
            371 => "4.23.15505",
            372 => "4.31.19086",
            373 => "4.37.21586",
            374 => "4.38.23684",
            375 => "4.44.23552",
            _ => "4.45.23697",
        };
        fs::write(version, original.replace("4.38.23684", build)).unwrap();
        fs::write(
            dir.join("stock.txt"),
            format!("CC1 {product} {build} v0.6.0 new\n"),
        )
        .unwrap();
        if product == 370 {
            fs::write(menu.join("config"), "shared").unwrap();
            run(false);
            fs::remove_file(menu.join("config")).unwrap();
            fs::write(menu.join("doc"), "unexpected").unwrap();
            run(false);
            fs::copy("/pilot-doc", menu.join("doc")).unwrap();
        }
        if product == 370 {
            let pending = "/mnt/onboard/.kobo/KoboRoot.tgz";
            fs::write(pending, "keep").unwrap();
            run(false);
            assert_eq!(fs::read_to_string(pending).unwrap(), "keep");
            fs::remove_file(pending).unwrap();
        }
        run(true);
        fs::write(version, original).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("removing.txt")).unwrap(),
            "CC1 NickelMenu v0.6.0 removal requested\n"
        );
        assert_eq!(fs::metadata(menu.join("uninstall")).unwrap().len(), 0);
        fs::remove_dir_all(menu).unwrap();
        fs::remove_file(dir.join("removing.txt")).unwrap();
        fs::remove_file(dir.join("stock.txt")).unwrap();
        println!("legacy-test: removal requested {product} {build}");
    }

    fn check_doctor(release: &str) {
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
            if Path::new(PILOT).is_file() {
                check_pilot(product, release);
            }
            let result = Command::new("/doctor").output().unwrap();
            assert_eq!(result.status.code(), Some(1));
            let report = String::from_utf8(result.stdout).unwrap();
            assert!(report.contains(&format!("device-code={product}")));
            assert!(report.contains("legacy reader:"));
            let light = match product {
                372 => "none",
                373 | 374 | 381 => "adjustable warmth",
                _ => "white",
            };
            assert!(report.contains(&format!("Wi-Fi 2.4 GHz, no Bluetooth, front light={light}")));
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
        if std::env::args().nth(1).as_deref() == Some("child") {
            println!("legacy-test: isolated child");
        }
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
                let status = child.wait().unwrap();
                assert!(status.success(), "{status:?}");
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

    // PID 1 adopts orphans in this disposable VM. Kill our own test
    // supervisor after its app reaches the socket and verify the real
    // kernel wait status of the orphan, independently of IPC closure.
    fn supervisor_death() {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;
        let dir = Path::new("/supervised");
        std::fs::create_dir(dir).unwrap();
        let app = dir.join("app");
        std::fs::copy("/init", &app).unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o555)).unwrap();
        let socket = dir.join("runtime.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o666)).unwrap();
        let mut supervisor = Command::new("/init").arg("supervisor").spawn().unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        let mut bytes = [0; 4];
        stream.read_exact(&mut bytes).unwrap();
        let pid = i32::from_ne_bytes(bytes);
        assert!(pid > 1);
        supervisor.kill().unwrap();
        supervisor.wait().unwrap();
        let mut status = 0;
        // SAFETY: wait only for the disposable child identified on this socket.
        assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
        assert!(libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL);
        println!("legacy-test: supervisor death killed app");
    }

    fn check_guard() {
        use std::os::unix::fs::PermissionsExt;
        let root = Path::new("/jail");
        // Refuse an unexpected file before launching anything.
        let extra = root.join("unexpected");
        std::fs::write(&extra, b"").unwrap();
        assert!(Sandbox::new(root, 0)
            .unwrap()
            .spawn_legacy_app(Command::new("/app"))
            .is_err());
        std::fs::remove_file(extra).unwrap();
        let app = root.join("app");
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Sandbox::new(root, 0)
            .unwrap()
            .spawn_legacy_app(Command::new("/app"))
            .is_err());
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o555)).unwrap();
        let sandbox = Sandbox::new(root, 0).unwrap();
        let mut command = Command::new("/app");
        command.arg("guard");
        let (mut child, trace) = sandbox.spawn_legacy_app(command).unwrap();
        trace.wait_until_detached(std::time::Duration::from_secs(5));
        assert!(
            trace.is_detached() && trace.failure().is_none(),
            "{:?}",
            trace.failure()
        );
        let status = child.wait().unwrap();
        assert!(status.success(), "{status:?}");
        println!("legacy-test: guarded child passed");
    }

    pub fn run() {
        if std::env::args().nth(1).as_deref() == Some("supervisor") {
            let sandbox = Sandbox::new(Path::new("/supervised"), 1).unwrap();
            let mut command = Command::new("/app");
            command.arg("wait");
            let (_child, _trace) = sandbox.spawn_legacy_app(command).unwrap();
            loop {
                std::thread::park();
            }
        }
        if std::env::args().nth(1).as_deref() == Some("wait") {
            use std::io::Write;
            let mut stream = UnixStream::connect("/runtime.sock").unwrap();
            stream.write_all(&std::process::id().to_ne_bytes()).unwrap();
            loop {
                std::thread::park();
            }
        }
        if std::env::args().nth(1).as_deref() == Some("guard") {
            check_child();
            assert_eq!(
                UnixStream::connect("/other").unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied
            );
            // SAFETY: these read the current app's own limits and groups.
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            assert_eq!(unsafe { libc::getgroups(0, std::ptr::null_mut()) }, 0);
            assert_eq!(
                unsafe { libc::getrlimit(libc::RLIMIT_NPROC, &raw mut limit) },
                0
            );
            assert_eq!((limit.rlim_cur, limit.rlim_max), (1, 1));
            let mut signal = 0;
            // SAFETY: reads the current signal into initialized storage.
            assert_eq!(
                unsafe { libc::prctl(libc::PR_GET_PDEATHSIG, &raw mut signal, 0, 0, 0) },
                0
            );
            assert_eq!(signal, libc::SIGKILL);
            let mut bytes = [0; 32];
            kobo_abi::entropy::random_bytes(&mut bytes).unwrap();
            return;
        }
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
        check_doctor(&release);
        if Path::new(PILOT).is_file() {
            std::fs::write(
                "/mnt/onboard/.kobo/version",
                "N867SYNTHETIC,x,4.38.23684,x,y,378",
            )
            .unwrap();
            let refused = Command::new(PILOT).output().unwrap();
            assert!(String::from_utf8_lossy(&refused.stdout).contains("No report"));
            assert!(!Path::new("/mnt/onboard/.adds/cobalt-check-1/result.txt").exists());
            println!("legacy-test: pilot checked");
        }
        check_launch();
        if Path::new("/apps").is_dir() {
            check_guard();
            supervisor_death();
            super::apps::run();
        }
        check_kernel();
        println!("legacy-test: complete");
        // The runner removes this VM after the serial transcript is complete.
        loop {
            std::thread::park();
        }
    }
}
