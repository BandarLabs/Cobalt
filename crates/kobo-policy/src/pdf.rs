//! A PDF never enters an app frame. The worker inherits an already-open
//! document as stdin, sees no app credentials and exits after a single crop.
use kobo_protocol::{Task, TaskError, TaskOutcome, MAX_TASK_BYTES};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

static WORKER: Mutex<()> = Mutex::new(());

pub(super) fn render(
    work: &Task,
    root: &Path,
    roots: &[PathBuf],
    cancel: &AtomicBool,
) -> TaskOutcome {
    match page(work, root, roots, cancel) {
        Ok(bytes) => TaskOutcome::Completed(bytes),
        Err(error) => TaskOutcome::Failed(error),
    }
}

fn page(
    work: &Task,
    root: &Path,
    roots: &[PathBuf],
    cancel: &AtomicBool,
) -> Result<Vec<u8>, TaskError> {
    let (Task::PdfPage {
        id,
        shelf,
        page,
        width,
        height,
        colour,
        ..
    }
    | Task::PdfRegion {
        id,
        shelf,
        page,
        width,
        height,
        colour,
        ..
    }) = work
    else {
        return Err(TaskError::Denied);
    };
    if !work.is_sendable() {
        return Err(TaskError::TooLarge);
    }
    let path = if *shelf {
        crate::shelf::Shelf::new(root).published_path(id)
    } else {
        crate::library::locate_with_stock_in(roots, id)
    }
    .ok_or(TaskError::NotFound)?;
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err(TaskError::Denied);
    }
    let _slot = WORKER.lock().map_err(|_| TaskError::Denied)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(TaskError::Denied);
    }
    let input = File::open(path).map_err(|_| TaskError::NotFound)?;
    let mut bin = std::env::current_exe().map_err(|_| TaskError::NotFound)?;
    bin.set_file_name("cobalt-pdf");
    // The device ships a static musl worker. A desktop preview uses a
    // native binary which needs the system dynamic loader.
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    let jail = Jail::prepare(&bin).map_err(|_| TaskError::Denied)?;
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    let bin = Path::new("/worker");
    let mut command = Command::new(bin);
    let (pane, edges) = match work {
        Task::PdfPage { pane, .. } => (*pane, None),
        Task::PdfRegion { edges, .. } => (0, Some(edges)),
        _ => return Err(TaskError::Denied),
    };
    command
        .env_clear()
        .current_dir("/")
        .args([
            page.to_string(),
            width.to_string(),
            height.to_string(),
            pane.to_string(),
            u8::from(*colour).to_string(),
        ])
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(edges) = edges {
        command.args(edges.iter().map(u16::to_string));
    }
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    let (mut child, trace) = if kobo_abi::sandbox::Sandbox::pdf_worker(&jail.0)
        .map_err(|_| TaskError::Denied)?
        .configure(&mut command)
    {
        let (child, trace) =
            kobo_abi::sandbox::SyscallTrace::spawn(command).map_err(|_| TaskError::Denied)?;
        (child, Some(trace))
    } else {
        (command.spawn().map_err(|_| TaskError::NotFound)?, None)
    };
    #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
    let mut child = command.spawn().map_err(|_| TaskError::NotFound)?;
    let (status, bytes) = collect(&mut child, cancel, || {
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        if let Some(trace) = &trace {
            trace.wait_until_detached(Duration::from_secs(1));
        }
    })?;
    if status.code() == Some(3) {
        return Err(TaskError::Unauthorized);
    }
    if !status.success() || bytes.len() < 16 {
        return Err(TaskError::Unreachable);
    }
    Ok(bytes)
}

/// Keep draining the bounded pipe while a cancellation can still stop a slow
/// render. The ARM tracer owns waitpid until the worker exits.
fn collect(
    child: &mut Child,
    cancel: &AtomicBool,
    detached: impl FnOnce(),
) -> Result<(ExitStatus, Vec<u8>), TaskError> {
    let stdout = child.stdout.take().ok_or(TaskError::NotFound)?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .name("pdf-output".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout
                .take(MAX_TASK_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = tx.send(result);
        });
    let deadline = Instant::now() + Duration::from_secs(13);
    let result = loop {
        if cancel.load(Ordering::SeqCst) {
            break Err(TaskError::Denied);
        }
        if reader.is_err() || Instant::now() >= deadline {
            break Err(TaskError::Unreachable);
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(bytes)) if bytes.len() <= MAX_TASK_BYTES => break Ok(bytes),
            Ok(Ok(_)) => break Err(TaskError::TooLarge),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => (),
            _ => break Err(TaskError::Unreachable),
        }
    };
    if result.is_err() {
        let _ = child.kill();
    }
    detached();
    let status = child.wait().map_err(|_| TaskError::Unreachable)?;
    Ok((status, result?))
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
struct Jail(PathBuf);

#[cfg(all(target_os = "linux", target_arch = "arm"))]
impl Jail {
    fn prepare(bin: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let mut nonce = [0; 8];
        kobo_abi::entropy::random_bytes(&mut nonce)?;
        let root =
            std::env::temp_dir().join(format!("cobalt-pdf-{:016x}", u64::from_le_bytes(nonce)));
        std::fs::create_dir(&root)?;
        let jail = Self(root);
        std::fs::set_permissions(&jail.0, std::fs::Permissions::from_mode(0o755))?;
        let program = jail.0.join("worker");
        std::fs::copy(bin, &program)?;
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o555))?;
        Ok(jail)
    }
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
impl Drop for Jail {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn cancelling_a_silent_worker_reaps_it_without_waiting_for_the_alarm() {
        let mut child = Command::new("sleep")
            .arg("12")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        assert!(matches!(
            collect(&mut child, &AtomicBool::new(true), || {}),
            Err(TaskError::Denied)
        ));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(child.try_wait().unwrap().is_some());
    }
}
