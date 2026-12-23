//! Manual NickelMenu pilot. Runs only its own child, never a Store package.
#[cfg(not(all(target_os = "linux", target_arch = "arm")))]
fn main() {}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
fn main() {
    pilot::run();
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
mod pilot {
    use kobo_abi::sandbox::{is_root, Sandbox, IDENTITY_BASE};
    use std::fs::{self, Permissions};
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    const RESULT: &str = "/mnt/onboard/.adds/cobalt-check-1/result.txt";

    fn child_checks() -> bool {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let mut signal = 0;
        // SAFETY: queries of our own credentials, limits and signal setting.
        let restricted = unsafe {
            (libc::getuid(), libc::getgid()) == (IDENTITY_BASE, IDENTITY_BASE)
                && libc::getgroups(0, std::ptr::null_mut()) == 0
                && libc::getrlimit(libc::RLIMIT_NPROC, &raw mut limit) == 0
                && (limit.rlim_cur, limit.rlim_max) == (1, 1)
                && libc::prctl(libc::PR_GET_PDEATHSIG, &raw mut signal, 0, 0, 0) == 0
                && signal == libc::SIGKILL
        };
        restricted
            && Path::new("/app").is_file()
            && !Path::new("/proc/self").exists()
            && !Path::new("/mnt/onboard").exists()
            && kobo_abi::entropy::random_bytes(&mut [0; 32]).is_ok()
            && std::net::UdpSocket::bind("0.0.0.0:0")
                .is_err_and(|e| e.kind() == ErrorKind::PermissionDenied)
            && UnixStream::connect("/other").is_err_and(|e| e.kind() == ErrorKind::PermissionDenied)
            && UnixStream::connect("/runtime.sock").is_ok()
    }

    fn launch(root: &Path) -> Result<(), &'static str> {
        let app = root.join("app");
        let socket = root.join("runtime.sock");
        fs::copy("/proc/self/exe", &app).map_err(|_| "COPY")?;
        fs::set_permissions(app, Permissions::from_mode(0o555)).map_err(|_| "COPY")?;
        let listener = UnixListener::bind(&socket).map_err(|_| "IPC")?;
        fs::set_permissions(socket, Permissions::from_mode(0o666)).map_err(|_| "IPC")?;
        listener.set_nonblocking(true).map_err(|_| "IPC")?;
        let mut command = Command::new("/app");
        command
            .arg("child")
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (mut child, trace) = Sandbox::new(root, 0)
            .map_err(|_| "ROOT")?
            .spawn_legacy_app(command)
            .map_err(|_| "LAUNCH")?;
        trace.wait_until_detached(Duration::from_secs(3));
        if !trace.is_detached() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("TIMEOUT");
        }
        let status = child.wait().map_err(|_| "WAIT")?;
        if trace.failure().is_some() {
            return Err("TRACE");
        }
        if !status.success() {
            return Err("CHILD");
        }
        listener.accept().map_err(|_| "IPC")?;
        Ok(())
    }

    fn check(reader: &kobo_profile::legacy::LegacyReader) -> Result<(), &'static str> {
        let release = fs::read_to_string("/proc/sys/kernel/osrelease").map_err(|_| "KERNEL")?;
        if !reader.matches_kernel(release.trim()) {
            return Err("KERNEL");
        }
        if !is_root() {
            return Err("USER");
        }
        let root = Path::new("/tmp").join(format!("cobalt-check-{}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o711)
            .create(&root)
            .map_err(|_| "ROOT")?;
        let result = launch(&root);
        fs::remove_dir_all(&root).map_err(|_| "CLEANUP")?;
        result
    }

    // Only the temporary stock installation opts into removal. Leave the
    // actual uninstall to NickelMenu on the owner's next full restart.
    fn request_removal(product: u16, firmware: &str) -> Option<()> {
        use sha2::{Digest, Sha256};
        let dir = Path::new("/mnt/onboard/.adds/cobalt-check-1");
        let nm = Path::new("/mnt/onboard/.adds/nm");
        let receipt = fs::read_to_string(dir.join("stock.txt")).ok()?;
        if !["new", "existing"]
            .iter()
            .any(|origin| receipt == format!("CC1 {product} {firmware} v0.6.0 {origin}\n"))
        {
            return None;
        }
        for entry in fs::read_dir(nm).ok()? {
            let entry = entry.ok()?;
            if !entry.file_type().ok()?.is_file()
                || !matches!(entry.file_name().to_str()?, "doc" | "cobalt-check-1")
            {
                return None;
            }
        }
        if fs::read_to_string(nm.join("cobalt-check-1")).ok()? !=
            "menu_item :main :Cobalt Check :cmd_output :9000:/mnt/onboard/.adds/cobalt-check-1/probe\n" {
            return None;
        }
        let doc = nm.join("doc");
        if fs::metadata(&doc).ok()?.len() != 22879
            || format!("{:x}", Sha256::digest(fs::read(doc).ok()?))
                != "01f0ea473840b3985b5923f38195ec816c38bab2c5e00caa914c6a81f8d02fd1"
        {
            return None;
        }
        for pending in ["KoboRoot.tgz", "upgrade", "manifest.md5sum"] {
            if Path::new("/mnt/onboard/.kobo")
                .join(pending)
                .try_exists()
                .ok()?
            {
                return None;
            }
        }
        let marker = dir.join("removing.txt");
        if marker.try_exists().ok()? {
            return None;
        }
        let flag = fs::File::create_new(nm.join("uninstall")).ok()?;
        flag.sync_all().ok()?;
        let mut record = fs::File::create_new(marker).ok()?;
        record
            .write_all(b"CC1 NickelMenu v0.6.0 removal requested\n")
            .ok()?;
        record.sync_all().ok()
    }

    fn report() -> Option<&'static str> {
        let version = fs::read_to_string("/mnt/onboard/.kobo/version").ok()?;
        let identity = kobo_profile::IdentitySnapshot::parse(Some(&version), None);
        let reader = kobo_profile::legacy::from_identity(&identity)?;
        if Path::new(RESULT).try_exists().ok()? {
            return Some("Already checked");
        }
        let code = check(reader).err().unwrap_or("PASS");
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(RESULT)
            .ok()?;
        writeln!(out, "CC1 {} {code}", reader.product_id).ok()?;
        out.sync_all().ok()?;
        if request_removal(reader.product_id, identity.firmware_version.as_deref()?).is_some() {
            return Some("Result saved. Turn off and on to remove NickelMenu");
        }
        Some(code)
    }

    pub fn run() {
        if std::env::args().nth(1).as_deref() == Some("child") {
            std::process::exit(i32::from(!child_checks()));
        }
        // SAFETY: bound this standalone process inside the menu's nine seconds.
        unsafe { libc::alarm(7) };
        println!(
            "Cobalt Check — {}. Reconnect by USB.",
            report().unwrap_or("No report")
        );
    }
}
