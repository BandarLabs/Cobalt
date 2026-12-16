//! A PDF never enters an app frame. The worker inherits an already-open
//! document as stdin, sees no app credentials and exits after a single crop.
use kobo_protocol::{Task, TaskError, TaskOutcome, MAX_TASK_BYTES};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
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
    let Task::PdfPage {
        id,
        shelf,
        page,
        width,
        height,
        pane,
        colour,
    } = work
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
    let mut child = Command::new(bin)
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
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| TaskError::NotFound)?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or(TaskError::NotFound)?
        .take(MAX_TASK_BYTES as u64 + 1)
        .read_to_end(&mut bytes);
    let status = child.wait().map_err(|_| TaskError::NotFound)?;
    if status.code() == Some(3) {
        return Err(TaskError::Unauthorized);
    }
    if !status.success() || read.is_err() || bytes.len() < 16 {
        return Err(TaskError::Unreachable);
    }
    if bytes.len() > MAX_TASK_BYTES {
        return Err(TaskError::TooLarge);
    }
    Ok(bytes)
}
