//! Writing the stand-in programs tests run, without "Text file busy".
//!
//! Tests run on many threads, and a thread that starts a program forks first.
//! A descriptor this process holds open for writing is copied into every
//! child forked while it is open, and stays open in that child until the
//! child execs. Running the file inside that gap makes the kernel refuse with
//! ETXTBSY, which is how a stand-in written a moment earlier failed to start
//! on a busy CI runner. Writing under another name and renaming does not help,
//! because the busy file is the same inode under either name. So the writing
//! is done by a short-lived `/bin/sh`: the write descriptor exists only in
//! that child, and no fork made by this process can inherit it.

use std::io::{self, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes `contents` to `path` and gives it `mode`, from a child process, so
/// the file can be run straight away by any thread.
pub fn write(path: &Path, contents: &[u8], mode: u32) -> io::Result<()> {
    let mut writer = Command::new("/bin/sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod \"$2\" \"$1\"")
        .arg("sh")
        .arg(path)
        .arg(format!("{mode:o}"))
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = writer
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("the writer has no input"))?
        .write_all(contents);
    let status = writer.wait()?;
    sent?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "writing {} ended with {status}",
            path.display()
        )))
    }
}
