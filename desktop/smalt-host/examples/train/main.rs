//! Has a page process work as it does for somebody who looks for a book, so
//! that what it counts meanwhile can be used to build it anew. The page is
//! library.html beside this file: nothing of anybody's own is in it, and
//! nothing is loaded from elsewhere.
//!
//! browse-linux/build.sh has it run: train PROGRAM FOLDER

use nix::fcntl::{fcntl, FcntlArg, FdFlag};
use smalt_host::wire::Msg;
use std::collections::HashMap;
use std::error::Error;
use std::io::Write;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const URL: &str = "https://example.test/";
const ROUNDS: u64 = 26;

/// Ends with whoever started it.
struct Ends(Child);
impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(program), Some(folder)) = (args.next(), args.next()) else {
        return Err("which program, and where does it put its counts?".into());
    };
    let (own, other) = UnixStream::pair()?;
    // The page finds this one under its number.
    fcntl(&own, FcntlArg::F_SETFD(FdFlag::empty()))?;
    let mut page = Command::new(&program);
    page.args(["page", &own.as_raw_fd().to_string()])
        .env_clear();
    page.env("LLVM_PROFILE_FILE", folder.join("page-%m.profraw"));
    page.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut page = Ends(page.spawn()?);
    drop(own);
    // This one is stopped while it still counts, so that it is not to be mixed
    // with what the page wrote.
    let mut gpu = Command::new(&program);
    gpu.arg("gpu")
        .env("LLVM_PROFILE_FILE", folder.join("other-%m.profraw"));
    gpu.stdin(OwnedFd::from(other.try_clone()?));
    let _gpu = Ends(gpu.stdout(OwnedFd::from(other)).spawn()?);

    let (mut to, mut from) = match (page.0.stdin.take(), page.0.stdout.take()) {
        (Some(to), Some(from)) => (to, from),
        _ => return Err("the page cannot be spoken to".into()),
    };
    let (tells, heard) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(m) = Msg::read(&mut from) {
            if tells.send(m).is_err() {
                return;
            }
        }
    });
    let html = include_bytes!("library.html").to_vec();
    let m = Msg::new(b'I', 0)
        .num(758)
        .num(1024)
        .num(1)
        .with(URL)
        .num(200);
    let m = m.with(html).with("");
    m.with("content-type")
        .with("text/html; charset=utf-8")
        .send(&mut to)?;
    Msg::new(b'h', 0).num(1).send(&mut to)?;
    let (until, mut asks) = (Instant::now() + Duration::from_secs(60), Instant::now());
    while Instant::now() < until {
        if Instant::now() >= asks {
            Msg::new(b'q', 0).num(1).send(&mut to)?;
            asks = Instant::now() + Duration::from_millis(100);
        }
        let m = match heard.recv_timeout(Duration::from_millis(100)) {
            Ok(m) => m,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return Err("the page has ended".into()),
        };
        match m.kind {
            b'Q' => Msg::new(b'l', 0).num(0).send(&mut to)?,
            b'R' if m.text(2).ends_with("/favicon.ico") => {
                let m = Msg::new(b'H', 0).with(m.bytes(0)).num(204).with(m.bytes(2));
                m.with("").send(&mut to)?;
            }
            b'R' => return Err(format!("the page wants {}", m.text(2)).into()),
            b'S' if is_over(&m)? => {
                to.flush()?;
                drop(to);
                // It writes its counts as it goes.
                let how = page.0.wait()?;
                return how
                    .success()
                    .then_some(())
                    .ok_or("it wrote no counts".into());
            }
            _ => {}
        }
    }
    Err("the page took too long".into())
}
/// Whether the page has done all that it had to. An error if it did not go as
/// it should.
fn is_over(m: &Msg) -> Result<bool, Box<dyn Error>> {
    let pairs = (1..m.fields.len()).step_by(2);
    let all: HashMap<String, String> = pairs.map(|n| (m.text(n), m.text(n + 1))).collect();
    let is_some = |name: &str| all.get(name).is_some_and(|v| !matches!(&**v, "" | "0"));
    if is_some("failed") || is_some("cuts") {
        return Err("a script of the page was stopped".into());
    }
    let title = all.get("title").map_or("", |t| t);
    let Some(result) = title.strip_prefix("RESULT ") else {
        return Ok(false);
    };
    let result: serde_json::Value = serde_json::from_str(result)?;
    if result["errors"] != 0 || result["round"] != ROUNDS {
        return Err(format!("the page did something else: {result}").into());
    }
    Ok(true)
}
