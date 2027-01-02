//! The process of an application the simulator hosts, held to the reader's
//! rules as far as this computer can.

use std::io;
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use kobo_abi::rehearsal;

/// How often a hosted application is looked at. A thread that decodes a
/// picture lives for tens of these.
const LOOK: Duration = Duration::from_millis(2);

/// A running application. Dropping it stops the process.
#[derive(Debug)]
pub struct AppProcess {
    child: Child,
    watch: Arc<Watch>,
}

#[derive(Debug, Default)]
struct Watch {
    broken: OnceLock<&'static str>,
    over: AtomicBool,
}

/// How an application came to an end.
#[derive(Debug)]
pub struct Ended {
    pub status: ExitStatus,
    /// The rule of the reader's it broke, if it was stopped for one.
    pub broken: Option<&'static str>,
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.broken {
            Some(rule) => write!(f, "the simulator stopped the application: {rule}"),
            None => write!(f, "application exited with {}", self.status),
        }
    }
}

impl AppProcess {
    /// Starts `executable`, to report on `socket`.
    ///
    /// # Errors
    ///
    /// Returns an error when the program cannot be started.
    pub fn start(executable: &Path, socket: &Path) -> io::Result<Self> {
        // An application reads nothing of its environment on a reader. Kept
        // here are the variables that choose a fixture, which are Cobalt's or
        // carry the application's own name.
        let name = executable
            .file_stem()
            .and_then(|name| name.to_str())
            .map(|name| name.strip_prefix("kobo-").unwrap_or(name))
            .unwrap_or_default();
        let own = format!("{}_", name.replace('-', "_").to_ascii_uppercase());
        let mut command = rehearsal::command(executable, socket, |name| {
            name.starts_with("KOBO_")
                || name.starts_with("COBALT_")
                || name == "RUST_BACKTRACE"
                || (own.len() > 1 && name.starts_with(&own))
        });
        command.env("KOBO_SIM_CALLBACKS", "1");
        command.env(
            kobo_policy::offers::VARIABLE,
            kobo_policy::offers::Offers::for_app(name).to_words(),
        );
        if let Some(minutes) = crate::reader_offset_for_app() {
            command.env(
                kobo_policy::clock::READER_OFFSET_VARIABLE,
                minutes.to_string(),
            );
        }
        command.env(
            kobo_policy::clock::TIME_FORMAT_VARIABLE,
            kobo_policy::clock::reader_time_format().word(),
        );
        let child = command.spawn()?;
        let watch = Arc::new(Watch::default());
        let (seen, process) = (Arc::clone(&watch), child.id());
        std::thread::Builder::new()
            .name("reader rules".into())
            .spawn(move || {
                while !seen.over.load(Ordering::Acquire) {
                    let Some(used) = rehearsal::usage(process) else {
                        return;
                    };
                    if let Some(rule) = used.breach() {
                        let _ = seen.broken.set(rule);
                        return;
                    }
                    std::thread::sleep(LOOK);
                }
            })?;
        Ok(Self { child, watch })
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// How the application ended, if it has. One that broke a rule is stopped
    /// here first.
    ///
    /// # Errors
    ///
    /// Returns an error when the process cannot be asked.
    pub fn ended(&mut self) -> io::Result<Option<Ended>> {
        let broken = self.watch.broken.get().copied();
        if broken.is_some() {
            let _ = self.child.kill();
            let status = self.child.wait()?;
            return Ok(Some(Ended { status, broken }));
        }
        let Some(status) = self.child.try_wait()? else {
            return Ok(None);
        };
        self.watch.over.store(true, Ordering::Release);
        Ok(Some(Ended {
            status,
            broken: rehearsal::ended_for(status),
        }))
    }
}

impl Drop for AppProcess {
    fn drop(&mut self) {
        self.watch.over.store(true, Ordering::Release);
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
