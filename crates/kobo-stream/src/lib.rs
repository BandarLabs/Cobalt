//! The host half of Paperterm: a bounded terminal model and authenticated TLS
//! transport.  Terminal bytes never cross a disk boundary.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::missing_errors_doc,
    clippy::needless_pass_by_value,
    clippy::too_many_arguments,
    clippy::too_many_lines
)]
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// TCP port reserved for Paperterm's TLS listener.
pub const DEFAULT_PORT: u16 = 9332;
/// The maximum time one `/screen` request may wait for a changed row.
pub const LONGEST_POLL: Duration = Duration::from_secs(25);
/// The maximum number of decoded input bytes accepted in one request.
pub const MAX_KEY_BYTES: usize = 64;
/// Snapshot cadence: two settled views per second.
pub const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(500);
const MAX_REQUEST: usize = 64 * 1024;
const MAX_READERS: usize = 16;
const FINAL_SCREEN_FOR: Duration = Duration::from_secs(60);

/// The negotiated immutable terminal geometry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grid {
    pub columns: u16,
    pub rows: u16,
}

impl Grid {
    #[must_use]
    pub const fn fallback() -> Self {
        Self {
            columns: 100,
            rows: 35,
        }
    }

    /// Parses `COLSxROWS`, with sensible non-zero terminal bounds.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (columns, rows) = text.split_once('x').ok_or("grid must be COLSxROWS")?;
        let columns = columns
            .parse::<u16>()
            .map_err(|_| "grid columns must be a number")?;
        let rows = rows
            .parse::<u16>()
            .map_err(|_| "grid rows must be a number")?;
        if columns == 0 || rows == 0 || columns > 300 || rows > 120 {
            return Err("grid is outside 1x1 through 300x120".to_owned());
        }
        Ok(Self { columns, rows })
    }

    #[must_use]
    pub fn words(self) -> String {
        format!("{}x{}", self.columns, self.rows)
    }
}

/// Device input policy advertised during `/hello`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputMode {
    None,
    Controls,
    Full,
}

impl InputMode {
    #[must_use]
    pub const fn wire(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Controls => "controls",
            Self::Full => "full",
        }
    }
}

/// A terminal row and its one supported attribute: the cursor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub y: u16,
    pub cells: String,
    pub cursor: Option<u16>,
    /// The row's styled runs, sent only to a reader that said it draws them.
    pub runs: Vec<Run>,
}

/// Cells of one row in one style, counted in columns.
///
/// Colours go on the wire as one number each: -1 for the terminal's own, 0
/// to 255 for a numbered colour, and 256 plus the 24-bit value for one given
/// by its channels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Run {
    pub start: u16,
    pub length: u16,
    pub foreground: i64,
    pub background: i64,
    pub flags: u8,
}

/// The run flags, as the reader's renderer numbers them.
pub mod run_flag {
    pub const BOLD: u8 = 1;
    pub const DIM: u8 = 2;
    pub const ITALIC: u8 = 4;
    pub const UNDERLINE: u8 = 8;
    pub const INVERSE: u8 = 16;
}

/// One row as last sent, to tell what changed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct RowView {
    cells: String,
    runs: Vec<Run>,
}

/// A bounded screen reply. `rows` is full only for sequence zero.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Screen {
    pub seq: u64,
    pub rows: Vec<Row>,
    pub ended: bool,
    pub exit: Option<i32>,
}

/// Control-strip bytes. This is deliberately shared by request validation and
/// the device documentation; controls mode accepts no other terminal input.
pub const CONTROL_BYTES: [&[u8]; 9] = [
    b"\x1b[A", b"\x1b[B", b"\x1b[D", b"\x1b[C", b"\r", b"\x1b", b"y", b"n", b"\x03",
];

/// Whether this exact input is permitted by the advertised mode.
#[must_use]
pub fn permits_input(mode: InputMode, bytes: &[u8]) -> bool {
    bytes.len() <= MAX_KEY_BYTES
        && match mode {
            InputMode::None => false,
            InputMode::Controls => {
                let mut remaining = bytes;
                while !remaining.is_empty() {
                    let Some(control) = CONTROL_BYTES
                        .iter()
                        .find(|control| remaining.starts_with(control))
                    else {
                        return false;
                    };
                    remaining = &remaining[control.len()..];
                }
                true
            }
            InputMode::Full => true,
        }
}

struct Terminal {
    parser: vt100::Parser,
    grid: Grid,
    next_lease: u64,
    lease: u64,
    generation: u64,
    previous: Vec<RowView>,
    previous_cursor: Option<(u16, u16)>,
    /// Whether the reader draws every character and the styles, rather than
    /// being sent the plain rows a Paperterm before them could draw.
    rich: bool,
    seq: u64,
    ended: Option<i32>,
    last_snapshot: Instant,
    dirty: bool,
}

impl Terminal {
    fn new(grid: Grid) -> Self {
        Self {
            parser: vt100::Parser::new(grid.rows, grid.columns, 0),
            grid,
            next_lease: 0,
            lease: 0,
            generation: 0,
            previous: Vec::new(),
            previous_cursor: None,
            rich: false,
            seq: 0,
            ended: None,
            last_snapshot: Instant::now()
                .checked_sub(SNAPSHOT_INTERVAL)
                .unwrap_or_else(Instant::now),
            dirty: true,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        self.dirty = true;
    }

    fn finish(&mut self, status: i32) {
        self.ended = Some(status);
        self.last_snapshot = Instant::now()
            .checked_sub(SNAPSHOT_INTERVAL)
            .unwrap_or_else(Instant::now);
        self.dirty = true;
    }

    fn resize(&mut self, grid: Grid) {
        if self.grid == grid {
            return;
        }
        self.parser.screen_mut().set_size(grid.rows, grid.columns);
        self.grid = grid;
        self.previous.clear();
        self.previous_cursor = None;
        self.last_snapshot = Instant::now()
            .checked_sub(SNAPSHOT_INTERVAL)
            .unwrap_or_else(Instant::now);
        self.dirty = true;
    }

    /// A reader that draws styles is sent every row again, so the first
    /// screen it gets after saying so is complete.
    fn set_rich(&mut self, rich: bool) {
        if self.rich == rich {
            return;
        }
        self.rich = rich;
        self.previous.clear();
        self.previous_cursor = None;
        self.dirty = true;
    }

    fn issue_lease(&mut self) -> u64 {
        self.next_lease = self.next_lease.saturating_add(1).max(1);
        self.next_lease
    }

    fn resize_for(&mut self, grid: Grid, lease: u64, generation: u64) -> bool {
        let lease_is_current = lease == self.lease;
        let lease_is_new = lease > self.lease && lease <= self.next_lease;
        if (!lease_is_current && !lease_is_new)
            || (lease_is_current && generation < self.generation)
        {
            return false;
        }
        if lease_is_new {
            self.lease = lease;
            self.generation = 0;
        }
        self.generation = generation;
        self.resize(grid);
        true
    }

    fn screen_for(&mut self, since: u64, lease: u64, generation: u64) -> Option<Screen> {
        (lease == self.lease && generation == self.generation).then(|| self.screen(since))
    }

    fn screen(&mut self, since: u64) -> Screen {
        if since != 0 && (!self.dirty || self.last_snapshot.elapsed() < SNAPSHOT_INTERVAL) {
            return Screen {
                seq: self.seq,
                rows: Vec::new(),
                ended: self.ended.is_some(),
                exit: self.ended,
            };
        }
        let screen = self.parser.screen();
        let visible: Vec<RowView> = (0..self.grid.rows)
            .map(|row| {
                if self.rich {
                    rich_row(screen, row, self.grid.columns)
                } else {
                    RowView {
                        cells: visible_row(screen, row, self.grid.columns),
                        runs: Vec::new(),
                    }
                }
            })
            .collect();
        let (cursor_y, cursor_x) = screen.cursor_position();
        let cursor =
            (!screen.hide_cursor() && cursor_y < self.grid.rows && cursor_x < self.grid.columns)
                .then_some((cursor_y, cursor_x));
        let cursor_changed = cursor != self.previous_cursor;
        let changed = visible != self.previous || cursor_changed;
        if changed {
            self.seq = self.seq.saturating_add(1);
        }
        let full = since == 0;
        let rows = visible
            .iter()
            .enumerate()
            .filter(|(index, row)| {
                let index = *index as u16;
                full || self.previous.get(usize::from(index)) != Some(*row)
                    || (cursor_changed
                        && (self.previous_cursor.is_some_and(|(y, _)| y == index)
                            || cursor.is_some_and(|(y, _)| y == index)))
            })
            .map(|(index, view)| Row {
                y: index as u16,
                cells: view.cells.clone(),
                cursor: cursor
                    .filter(|(row, _)| usize::from(*row) == index)
                    .map(|(_, column)| column),
                runs: view.runs.clone(),
            })
            .collect();
        self.previous = visible;
        self.previous_cursor = cursor;
        self.dirty = false;
        self.last_snapshot = Instant::now();
        Screen {
            seq: self.seq,
            rows,
            ended: self.ended.is_some(),
            exit: self.ended,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConnectionState {
    Waiting,
    Connected,
    Reconnecting,
    Stopped,
}

fn connection_state(last: Option<Instant>, now: Instant, ended: bool) -> ConnectionState {
    if ended {
        return ConnectionState::Stopped;
    }
    match last {
        None => ConnectionState::Waiting,
        Some(last) if now.saturating_duration_since(last) <= Duration::from_secs(45) => {
            ConnectionState::Connected
        }
        Some(_) => ConnectionState::Reconnecting,
    }
}

impl ConnectionState {
    const fn message(self) -> &'static str {
        match self {
            Self::Waiting => "Paperterm: waiting for a reader to connect.",
            Self::Connected => "Paperterm: reader connected.",
            Self::Reconnecting => {
                "Paperterm: waiting for the reader to reconnect (no requests for 45 seconds)."
            }
            Self::Stopped => "Paperterm: command stopped. Final screen available for one minute.",
        }
    }
}

/// Host-owned live screen. It is synchronised so a long poll never races a
/// terminal reader or sees half an escape sequence.
pub struct Session {
    terminal: Mutex<Terminal>,
    changed: Condvar,
    last_reader_request: Mutex<Option<Instant>>,
}

impl Session {
    #[must_use]
    pub fn new(grid: Grid) -> Self {
        Self {
            terminal: Mutex::new(Terminal::new(grid)),
            changed: Condvar::new(),
            last_reader_request: Mutex::new(None),
        }
    }

    fn reader_seen(&self) {
        if let Ok(mut last) = self.last_reader_request.lock() {
            *last = Some(Instant::now());
        }
    }

    fn connection_state(&self, now: Instant, ended: bool) -> ConnectionState {
        let last = self
            .last_reader_request
            .lock()
            .ok()
            .and_then(|value| *value);
        connection_state(last, now, ended)
    }

    pub fn feed(&self, bytes: &[u8]) {
        if let Ok(mut terminal) = self.terminal.lock() {
            terminal.feed(bytes);
            self.changed.notify_all();
        }
    }

    pub fn finish(&self, status: i32) {
        if let Ok(mut terminal) = self.terminal.lock() {
            terminal.finish(status);
            self.changed.notify_all();
        }
    }

    pub fn resize(&self, grid: Grid) {
        if let Ok(mut terminal) = self.terminal.lock() {
            terminal.resize(grid);
            self.changed.notify_all();
        }
    }

    /// Whether rows go out with every character as written and their styled
    /// runs. A reader asks for this in its hello; one that does not ask gets
    /// the plain rows every Paperterm can draw.
    pub fn set_rich(&self, rich: bool) {
        if let Ok(mut terminal) = self.terminal.lock() {
            terminal.set_rich(rich);
        }
        self.changed.notify_all();
    }

    fn issue_lease(&self) -> Option<u64> {
        self.terminal
            .lock()
            .ok()
            .map(|mut terminal| terminal.issue_lease())
    }

    fn resize_for(
        &self,
        grid: Grid,
        lease: u64,
        generation: u64,
        resize_pty: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        let mut terminal = self
            .terminal
            .lock()
            .map_err(|_| "terminal screen lock failed")?;
        let lease_is_current = lease == terminal.lease;
        let lease_is_new = lease > terminal.lease && lease <= terminal.next_lease;
        if (!lease_is_current && !lease_is_new)
            || (lease_is_current && generation < terminal.generation)
        {
            return Ok(false);
        }
        resize_pty()?;
        let accepted = terminal.resize_for(grid, lease, generation);
        self.changed.notify_all();
        Ok(accepted)
    }

    fn screen_for(&self, since: u64, lease: u64, generation: u64) -> Option<Screen> {
        self.terminal
            .lock()
            .ok()
            .and_then(|mut terminal| terminal.screen_for(since, lease, generation))
    }

    fn write_for(
        &self,
        lease: u64,
        bytes: &[u8],
        write_pty: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<bool, String> {
        let terminal = self
            .terminal
            .lock()
            .map_err(|_| "terminal screen lock failed")?;
        if terminal.lease != lease {
            return Ok(false);
        }
        // Kept through the PTY write: resize takes this same terminal-then-PTY
        // order, while output draining releases the PTY before feeding state.
        write_pty(bytes)?;
        drop(terminal);
        Ok(true)
    }

    #[must_use]
    pub fn screen(&self, since: u64) -> Screen {
        self.terminal.lock().map_or_else(
            |_| Screen {
                seq: 0,
                rows: Vec::new(),
                ended: true,
                exit: Some(1),
            },
            |mut terminal| terminal.screen(since),
        )
    }
}

/// Arguments for one non-interactive `kobo stream` invocation.
#[derive(Clone, Debug)]
pub struct Options {
    pub grid: Grid,
    pub controls: bool,
    pub interactive: bool,
    pub port: u16,
    pub command: Vec<String>,
}

impl Options {
    #[must_use]
    pub const fn input_mode(&self) -> InputMode {
        if self.interactive {
            InputMode::Full
        } else if self.controls {
            InputMode::Controls
        } else {
            InputMode::None
        }
    }
}

/// Runs the command and serves the current terminal screen over TLS.
///
/// The host and reader both attach to the one PTY, so full-screen programs
/// receive a real controlling terminal, grid, job control, and input bytes.
pub fn run(options: Options) -> Result<i32, String> {
    let title = options.command.first().cloned().unwrap_or_default();
    run_with_title(options, &title)
}

/// Runs a known companion flow with a reader-facing title.
/// The title changes presentation only; the command still runs in the same PTY.
pub fn run_with_title(options: Options, title: &str) -> Result<i32, String> {
    let listener =
        listen(options.port).map_err(|error| format!("bind 0.0.0.0:{}: {error}", options.port))?;
    run_on(listener, options, title)
}

/// Takes the port a session serves on, before anything is said about it.
///
/// A session used to print the computer's addresses, the pairing code and
/// what to do with them, and only then find the port held by an older
/// session still running. The owner read a page of instructions that ended
/// in a bind error. A caller that binds first can say that one thing instead,
/// and hand the listener to [`run_on`].
///
/// # Errors
/// Returns the operating system's error unchanged, so the caller can tell a
/// port in use from anything else.
pub fn listen(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(("0.0.0.0", port))
}

/// Runs a session on a listener the caller has already bound with [`listen`].
///
/// # Errors
/// Fails when the identity is missing, the command cannot start, or the
/// session breaks.
pub fn run_on(listener: TcpListener, options: Options, title: &str) -> Result<i32, String> {
    if options.command.is_empty() {
        return Err("kobo stream needs a command after --".to_owned());
    }
    if let Some(notice) = check_pairing_is_still_served()? {
        // The terminal is about to go raw, where a bare line feed does not
        // return the carriage.
        eprintln!("{}\r", notice.replace('\n', "\r\n"));
    }
    let identity = Identity::load()?;
    let tls = kobo_net::serve::TlsServer::from_pem(&identity.certificate, &identity.key)?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("configure listener: {error}"))?;
    let arguments: Vec<&str> = options.command[1..].iter().map(String::as_str).collect();
    let environment = host_environment();
    let environment_refs = environment
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect::<Vec<_>>();
    let pty = kobo_abi::pty::Pty::spawn(
        &options.command[0],
        &arguments,
        &environment_refs,
        options.grid.columns,
        options.grid.rows,
    )
    .map_err(|error| format!("start {} in a terminal: {error}", options.command[0]))?;
    let input = Arc::new(Mutex::new(pty));
    let session = Arc::new(Session::new(options.grid));
    let mut raw_stdin = RawStdin::enable();
    let stop = Arc::new(AtomicBool::new(false));
    forward_stdin(Arc::clone(&input), Arc::clone(&stop));
    eprintln!("Paperterm is sharing this session. Keep the computer awake.\r\nPress Ctrl+] on this computer to stop sharing and end the command.\r");
    let session_id = random_session()?;
    let title = title.to_owned();
    let mode = options.input_mode();
    let mut exit_code = None;
    let mut ended_at = None;
    let readers = Arc::new(AtomicUsize::new(0));
    let mut reported_state = None;
    loop {
        if stop.load(Ordering::Acquire) {
            input
                .lock()
                .map_err(|_| "terminal lock failed")?
                .close()
                .map_err(|error| format!("stop shared command: {error}"))?;
            session.finish(0);
            drop(raw_stdin.take());
            eprintln!("\r\nPaperterm stopped. The shared command has ended.");
            return Ok(0);
        }
        if ended_at.is_none() {
            let output_eof = drain_pty(&input, &session);
            if exit_code.is_none() {
                exit_code = input
                    .lock()
                    .map_err(|_| "terminal lock failed")?
                    .finished()
                    .map_err(|error| format!("wait for command: {error}"))?;
                if exit_code.is_some() {
                    drop(raw_stdin.take());
                }
            }
            if let Some(code) = exit_code.filter(|_| output_eof) {
                session.finish(code);
                ended_at = Some(Instant::now());
            }
        }
        let state = session.connection_state(Instant::now(), ended_at.is_some());
        if reported_state != Some(state) {
            eprintln!("\r\n{}\r", state.message());
            reported_state = Some(state);
        }
        if ended_at.is_some_and(|when| when.elapsed() >= FINAL_SCREEN_FOR) {
            break;
        }
        match listener.accept() {
            Ok((socket, _)) => {
                if readers
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                        (count < MAX_READERS).then_some(count + 1)
                    })
                    .is_err()
                {
                    continue;
                }
                let slot = ReaderSlot(Arc::clone(&readers));
                let session = Arc::clone(&session);
                let code = identity.pairing.clone();
                let input = Arc::clone(&input);
                let title = title.clone();
                socket
                    .set_nonblocking(false)
                    .map_err(|error| format!("configure Paperterm reader: {error}"))?;
                let _ = socket.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = socket.set_write_timeout(Some(Duration::from_secs(30)));
                let tls = tls.accept(socket)?;
                std::thread::spawn(move || {
                    let _slot = slot;
                    let mut stream = tls;
                    if let Err(error) = route(
                        &mut stream,
                        &code,
                        session_id,
                        &title,
                        mode,
                        &input,
                        &session,
                    ) {
                        eprintln!("Paperterm connection ended: {error}");
                    }
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(format!("accept Paperterm reader: {error}")),
        }
    }
    Ok(session.screen(0).exit.unwrap_or(0))
}

/// The deliberately small part of the host environment a terminal program
/// needs to behave like it was launched from the owner's shell.
///
/// `Pty` clears its environment because its other caller runs untrusted Kobo
/// applications. A host command is different: without `PATH` a command such as
/// `claude` cannot be found, and without `HOME` its own configuration cannot be
/// found. Credentials and unrelated application variables are not copied.
fn host_environment() -> Vec<(String, String)> {
    host_environment_with(|name| std::env::var(name).ok())
}

fn host_environment_with(mut read: impl FnMut(&str) -> Option<String>) -> Vec<(String, String)> {
    const INHERITED: &[&str] = &[
        "HOME",
        "PATH",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TMPDIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
    ];
    let mut environment = vec![("TERM".to_owned(), "xterm-256color".to_owned())];
    environment.extend(
        INHERITED
            .iter()
            .chain(PLATFORM_INHERITED)
            .filter_map(|name| read(name).map(|value| ((*name).to_owned(), value))),
    );
    environment
}

/// What a Windows program needs on top of that list. A replaced environment
/// without `SystemRoot` leaves cmd unable to start and anything that loads
/// Winsock unable to run, `PATHEXT` is how a bare name such as `claude` finds
/// its `.exe` or `.cmd`, and the profile, application data and temp folders
/// are where every Windows program keeps its own files. None of them carries
/// a credential.
#[cfg(windows)]
const PLATFORM_INHERITED: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "USERNAME",
    "USERDOMAIN",
    "COMPUTERNAME",
    "OS",
    "PROCESSOR_ARCHITECTURE",
    "NUMBER_OF_PROCESSORS",
];

/// Unix programs find everything they need in the shared list above.
#[cfg(not(windows))]
const PLATFORM_INHERITED: &[&str] = &[];

struct ReaderSlot(Arc<AtomicUsize>);

impl Drop for ReaderSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Restores the caller's terminal even when the child exits unexpectedly.
struct RawStdin(String);

impl RawStdin {
    fn enable() -> Option<Self> {
        // output() otherwise supplies a null stdin, even when the owner has a TTY.
        let saved = Command::new("stty")
            .arg("-g")
            .stdin(Stdio::inherit())
            .output()
            .ok()?;
        if !saved.status.success() {
            return None;
        }
        let state = String::from_utf8(saved.stdout).ok()?.trim().to_owned();
        (!state.is_empty()
            && Command::new("stty")
                .args(["raw", "-echo"])
                .status()
                .is_ok_and(|status| status.success()))
        .then_some(Self(state))
    }
}

impl Drop for RawStdin {
    fn drop(&mut self) {
        let _ignored = Command::new("stty").arg(&self.0).status();
    }
}

fn forward_stdin(pty: Arc<Mutex<kobo_abi::pty::Pty>>, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut bytes = [0_u8; 1024];
        while let Ok(read) = stdin.read(&mut bytes) {
            if read == 0 {
                break;
            }
            if bytes[..read].contains(&0x1d) {
                stop.store(true, Ordering::Release);
                break;
            }
            if pty
                .lock()
                .is_ok_and(|mut terminal| terminal.write(&bytes[..read]).is_ok())
            {
                continue;
            }
            break;
        }
    });
}

/// Drains whatever the PTY reader has already delivered without holding the
/// input lock while waiting. Device key writes therefore never wait behind
/// output from a noisy full-screen application.
fn drain_pty(pty: &Mutex<kobo_abi::pty::Pty>, session: &Session) -> bool {
    const MAX_CHUNKS_PER_TURN: usize = 32;
    let mut drained = Vec::new();
    let mut disconnected = false;
    {
        let Ok(terminal) = pty.lock() else {
            return false;
        };
        // A continuously-writing child must yield to input and connection work.
        for _ in 0..MAX_CHUNKS_PER_TURN {
            match terminal.output().try_recv() {
                Ok(bytes) => drained.push(bytes),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
    }
    let mut stdout = std::io::stdout().lock();
    for bytes in drained {
        let _ = stdout.write_all(&bytes);
        session.feed(&bytes);
    }
    // Prompts and cursor updates often have no newline.
    let _ = stdout.flush();
    disconnected
}

/// A stream identity, intentionally separate from Sidekick's identity.
pub struct Identity {
    certificate: String,
    key: String,
    pairing: String,
}
impl Identity {
    pub fn load() -> Result<Self, String> {
        let directory = identity_dir()?;
        let read = |name| {
            std::fs::read_to_string(directory.join(name))
                .map_err(|_| format!("no {name} in {}; run kobo stream init", directory.display()))
        };
        Ok(Self {
            certificate: read("cert.pem")?,
            key: read("key.pem")?,
            pairing: read("pairing")?.trim().to_owned(),
        })
    }
}

/// Initialises a CA, leaf certificate, and pairing code for the stream host.
pub fn init(hosts: &[String]) -> Result<(), String> {
    let mut requested_hosts = Vec::new();
    let mut arguments = hosts.iter();
    while let Some(argument) = arguments.next() {
        if argument != "--host" {
            return Err(format!(
                "unknown argument '{argument}'; expected --host ADDRESS"
            ));
        }
        requested_hosts.push(
            arguments
                .next()
                .ok_or("--host needs an address")?
                .to_owned(),
        );
    }
    let directory = identity_dir()?;
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("create {}: {error}", directory.display()))?;
    let ca = directory.join("ca-cert.pem");
    let key = directory.join("ca-key.pem");
    if !ca.exists() || !key.exists() {
        let output = kobo_abi::programs::openssl_command()?
            .args([
                "req", "-x509", "-newkey", "rsa:2048", "-sha256", "-days", "3650", "-nodes",
                "-keyout",
            ])
            .arg(&key)
            .arg("-out")
            .arg(&ca)
            .args([
                "-subj",
                "/CN=kobo-stream authority",
                "-addext",
                "basicConstraints=critical,CA:TRUE",
                "-addext",
                "keyUsage=critical,keyCertSign",
                "-addext",
                "subjectKeyIdentifier=hash",
            ])
            .output()
            .map_err(|error| format!("run openssl: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "openssl refused the stream authority: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    let leaf = directory.join("cert.pem");
    let leaf_key = directory.join("key.pem");
    if !leaf.exists() || !leaf_key.exists() || !requested_hosts.is_empty() {
        mint_leaf(&directory, &requested_hosts)?;
    }
    let pairing_path = directory.join("pairing");
    let pairing = std::fs::read_to_string(&pairing_path)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or(pairing_code()?);
    std::fs::write(&pairing_path, &pairing).map_err(|error| format!("write pairing: {error}"))?;
    let trust = config_dir()?.join("trust");
    std::fs::create_dir_all(&trust)
        .map_err(|error| format!("create {}: {error}", trust.display()))?;
    std::fs::copy(&ca, trust.join("stream.pem"))
        .map_err(|error| format!("install stream trust root: {error}"))?;
    if !requested_hosts.is_empty() {
        std::fs::write(directory.join("hosts"), requested_hosts.join("\n"))
            .map_err(|error| format!("save computer addresses: {error}"))?;
    }
    // Minting is not pairing. This used to announce "Paperterm is ready to
    // pair" from here, which is a claim only the caller is in a position to
    // make: it is the caller that knows whether a reader was found and the
    // trust root installed. Announcing it here said pairing was ready in the
    // one case where it was furthest from it -- no reader found at all.
    Ok(())
}

/// Mints a leaf naming loopback and `hosts`, signed by the stream authority.
///
/// The authority is what the reader trusts, so a new leaf costs nothing on
/// the reader's side: it is how a change of address is absorbed without a
/// cable or a second `kobo trust set`.
fn mint_leaf(directory: &std::path::Path, hosts: &[String]) -> Result<(), String> {
    let ca = directory.join("ca-cert.pem");
    let key = directory.join("ca-key.pem");
    let leaf = directory.join("cert.pem");
    let leaf_key = directory.join("key.pem");
    let request = directory.join("leaf.csr");
    let extensions = directory.join("leaf.ext");
    let serial = directory.join("ca-cert.srl");
    let mut names = vec!["IP:127.0.0.1".to_owned()];
    names.extend(hosts.iter().map(|host| {
        if host.parse::<std::net::IpAddr>().is_ok() {
            format!("IP:{host}")
        } else {
            format!("DNS:{host}")
        }
    }));
    std::fs::write(
        &extensions,
        format!(
            "subjectAltName={}\nauthorityKeyIdentifier=keyid,issuer\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n",
            names.join(",")
        ),
    )
    .map_err(|error| format!("write leaf extensions: {error}"))?;
    let request_output = kobo_abi::programs::openssl_command()?
        .args(["req", "-newkey", "rsa:2048", "-nodes", "-keyout"])
        .arg(&leaf_key)
        .arg("-out")
        .arg(&request)
        .args(["-subj", "/CN=kobo-stream"])
        .output()
        .map_err(|error| format!("run openssl: {error}"))?;
    if !request_output.status.success() {
        return Err(format!(
            "openssl refused the stream leaf: {}",
            String::from_utf8_lossy(&request_output.stderr)
        ));
    }
    let signed = kobo_abi::programs::openssl_command()?
        .args([
            "x509",
            "-req",
            "-sha256",
            "-days",
            "3650",
            "-CAcreateserial",
        ])
        .arg("-in")
        .arg(&request)
        .arg("-CA")
        .arg(&ca)
        .arg("-CAkey")
        .arg(&key)
        .arg("-CAserial")
        .arg(&serial)
        .arg("-extfile")
        .arg(&extensions)
        .arg("-out")
        .arg(&leaf)
        .output()
        .map_err(|error| format!("run openssl: {error}"))?;
    let _ = std::fs::remove_file(request);
    let _ = std::fs::remove_file(extensions);
    if !signed.status.success() {
        return Err(format!(
            "openssl refused to sign the stream leaf: {}",
            String::from_utf8_lossy(&signed.stderr)
        ));
    }
    let authority =
        std::fs::read_to_string(&ca).map_err(|error| format!("read authority: {error}"))?;
    let certificate =
        std::fs::read_to_string(&leaf).map_err(|error| format!("read stream leaf: {error}"))?;
    std::fs::write(&leaf, format!("{certificate}{authority}"))
        .map_err(|error| format!("write stream chain: {error}"))?;
    Ok(())
}

/// Renews the leaf when this computer's address is not one it names.
///
/// The certificate used to be minted only by `init`, so the day the router
/// handed the computer a new address every session failed its handshake and
/// nothing said why. Each session now checks first. Only a session renews:
/// reading the pairing details leaves the identity exactly as it was. Returns
/// what changed when it renewed, `None` when nothing did.
fn refresh_for_current_address() -> Result<Option<Renewal>, String> {
    let directory = identity_dir()?;
    if !directory.join("ca-cert.pem").exists() || !directory.join("ca-key.pem").exists() {
        return Ok(None);
    }
    let Some(current) = lan_address() else {
        return Ok(None);
    };
    let saved = std::fs::read_to_string(directory.join("hosts")).unwrap_or_default();
    let Some(renewal) = hosts_after_move(&saved, &current) else {
        return Ok(None);
    };
    mint_leaf(&directory, &renewal.hosts)?;
    std::fs::write(directory.join("hosts"), renewal.hosts.join("\n"))
        .map_err(|error| format!("save computer addresses: {error}"))?;
    Ok(Some(renewal))
}

/// What a renewed leaf names, and what it stopped naming.
#[derive(Debug, Eq, PartialEq)]
struct Renewal {
    /// The address this computer has now.
    current: String,
    /// Every host the new leaf names, the current address first.
    hosts: Vec<String>,
    /// The addresses the old leaf named that this computer no longer has.
    dropped: Vec<String>,
}

/// The hosts a renewed leaf should name, or `None` when `current` is already
/// among the saved ones.
///
/// An address the home router handed out is worth nothing once the computer
/// has another, so those are dropped and the pairing details stop listing
/// dead ones. Everything else outlives the move. A name was given by the
/// owner and still points here. A tailnet address belongs to this computer
/// for as long as it is on the tailnet, whichever Wi-Fi it is on: dropping it
/// used to leave a reader paired by tailnet address failing its handshake
/// from the next session on, although nothing about that pairing had changed.
///
/// When `current` is itself a tailnet address, the computer's traffic is
/// leaving through its tailnet and the address the router gave it is unknown
/// rather than gone, so nothing is dropped.
fn hosts_after_move(saved: &str, current: &str) -> Option<Renewal> {
    let saved: Vec<&str> = saved
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if saved.contains(&current) {
        return None;
    }
    let keep_all = is_tailnet_address(current);
    // Loopback is in every leaf whether or not it is listed, so it is neither
    // carried forward nor counted as an address the computer lost. Pairing
    // the simulator saves it, and the next real session used to report that
    // the computer had moved from 127.0.0.1.
    let (kept, dropped): (Vec<&str>, Vec<&str>) = saved
        .into_iter()
        .filter(|host| !is_loopback(host))
        .partition(|host| keep_all || outlives_a_move(host));
    let mut hosts = vec![current.to_owned()];
    hosts.extend(kept.into_iter().map(str::to_owned));
    Some(Renewal {
        current: current.to_owned(),
        hosts,
        dropped: dropped.into_iter().map(str::to_owned).collect(),
    })
}

/// Whether a saved host still reaches this computer after its address on the
/// local network has changed: any name, and any tailnet address.
fn outlives_a_move(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_err() || is_tailnet_address(host)
}

fn is_loopback(host: &str) -> bool {
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback())
}

/// Whether `host` is a numeric address inside a Tailscale tailnet.
///
/// Tailscale gives every device one IPv4 address from `100.64.0.0/10` and one
/// IPv6 address from `fd7a:115c:a1e0::/48`, and a device keeps them on every
/// network it joins. A name is never one of these, whatever it resolves to.
#[must_use]
pub fn is_tailnet_address(host: &str) -> bool {
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(address)) => {
            let [first, second, ..] = address.octets();
            first == 100 && (second & 0xc0) == 64
        }
        Ok(std::net::IpAddr::V6(address)) => address.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        Err(_) => false,
    }
}

/// Remembers which of this computer's hosts the reader was given.
///
/// The certificate can name several hosts and the reader dials one or two of
/// them. Without knowing which, a session that renewed the certificate could
/// only guess whether the reader was affected, and it guessed aloud every
/// time: a reader paired by name was told to pair again after a move that
/// had not touched it. The caller records the hosts once the pairing is on
/// the reader.
///
/// # Errors
/// Fails when the record cannot be written.
pub fn record_paired_hosts(hosts: &[String]) -> Result<(), String> {
    let directory = identity_dir()?;
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("create {}: {error}", directory.display()))?;
    let hosts: Vec<&str> = hosts.iter().map(|host| host.trim()).collect();
    std::fs::write(directory.join(PAIRED_HOST), hosts.join("\n"))
        .map_err(|error| format!("save the paired address: {error}"))
}

/// The file holding the hosts the reader was last given, one per line,
/// without a port.
const PAIRED_HOST: &str = "paired";

/// Whether this computer has paired a reader's Paperterm, and whether that
/// pairing still reaches it from where the computer is now.
#[derive(Debug, Eq, PartialEq)]
pub struct PairingState {
    /// The hosts the reader was given, empty when no pairing reached one.
    pub paired: Vec<String>,
    /// This computer's address on the network it is on now, when it has one.
    pub address: Option<String>,
    /// Whether a session started now would answer at one of `paired`.
    pub reaches: bool,
}

/// What [`PairingState`] says, read without changing anything.
///
/// A window that opens a session for the owner has to know before it starts
/// whether the reader will find it, because the session itself only says so
/// once it is running, in a terminal the window cannot read. It answers the
/// question the session would: after renewing the certificate for this
/// computer's current address, does the certificate still name a host the
/// reader was given? A reader paired by name or by tailnet address still
/// does after a move; one paired by an address the router handed out does
/// not. Nothing is renewed here; the session does that when it starts.
///
/// # Errors
/// Fails only when the configuration folder cannot be named.
pub fn pairing_state() -> Result<PairingState, String> {
    let directory = identity_dir()?;
    let minted = directory.join("cert.pem").is_file() && directory.join("pairing").is_file();
    let paired: Vec<String> = std::fs::read_to_string(directory.join(PAIRED_HOST))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .map(str::to_owned)
        .collect();
    let served = std::fs::read_to_string(directory.join("hosts")).unwrap_or_default();
    let address = lan_address();
    let reaches = minted && still_reaches(&paired, &served, address.as_deref());
    Ok(PairingState {
        paired,
        address,
        reaches,
    })
}

/// Whether a host the reader was given is among those a session would serve
/// once it has renewed for `current`.
fn still_reaches(paired: &[String], served: &str, current: Option<&str>) -> bool {
    let after = match current.and_then(|current| hosts_after_move(served, current)) {
        Some(renewal) => renewal.hosts,
        None => served
            .lines()
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    paired
        .iter()
        .any(|paired| after.iter().any(|host| host.eq_ignore_ascii_case(paired)))
}

/// Renews the certificate if this computer moved, and returns what the owner
/// needs to hear about the reader's pairing, if anything.
fn check_pairing_is_still_served() -> Result<Option<String>, String> {
    let renewal = refresh_for_current_address()?;
    let directory = identity_dir()?;
    let paired = std::fs::read_to_string(directory.join(PAIRED_HOST)).unwrap_or_default();
    let served = std::fs::read_to_string(directory.join("hosts")).unwrap_or_default();
    Ok(pairing_notice(
        Some(paired.trim()).filter(|host| !host.is_empty()),
        &served,
        renewal.as_ref(),
    ))
}

/// What a session says when the reader's pairing no longer reaches it.
///
/// It speaks only about a pairing that has stopped working. A renewal that
/// leaves one of the reader's hosts named is said nothing about, because
/// there is nothing for the owner to do: a reader given the local address
/// and the tailnet name still reaches a computer that has left home by the
/// name. When the reader's hosts are on record and the certificate names
/// none of them, that is said at every session until the reader is paired
/// again, not only at the one that renewed. An identity older than the
/// record, or a pairing typed on the reader, leaves no record: then the only
/// evidence is an address the renewal dropped, and the notice says "if".
fn pairing_notice(paired: Option<&str>, served: &str, renewal: Option<&Renewal>) -> Option<String> {
    if let Some(paired) = paired {
        let paired: Vec<&str> = paired
            .lines()
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .collect();
        if paired.iter().any(|paired| {
            served
                .lines()
                .any(|host| host.trim().eq_ignore_ascii_case(paired))
        }) {
            return None;
        }
        let paired = paired.join(" and ");
        return Some(format!(
            "The reader was paired with this computer at {paired}, and this computer no longer answers there.\n\
             Run kobo stream init to pair the reader again."
        ));
    }
    let renewal = renewal?;
    let old = renewal.dropped.first()?;
    Some(format!(
        "This computer moved from {old} to {}.\n\
         If the reader was paired with {old}, run kobo stream init to pair it again.",
        renewal.current
    ))
}

/// The address the reader will dial: whichever interface routes outward.
/// Connecting a UDP socket sends nothing; it only asks the kernel which
/// source address it would use.
fn lan_address() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let std::net::IpAddr::V4(address) = socket.local_addr().ok()?.ip() else {
        return None;
    };
    Some(address.to_string())
}

/// The pairing code this computer's Paperterm host answers to.
pub fn saved_code() -> Result<String, String> {
    Ok(Identity::load()?.pairing)
}

/// Where the stream authority the reader must trust is kept.
pub fn authority_path() -> Result<PathBuf, String> {
    let path = identity_dir()?.join("ca-cert.pem");
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("no {}; run kobo stream init", path.display()))
    }
}

/// Shows saved connection details without replacing the identity or pairing code.
pub fn pairing_instructions(port: u16) -> Result<String, String> {
    Ok(format!("{}\n\n{FIRST_TIME_HELP}", pairing_details(port)?))
}

/// What to do with a freshly minted identity, for a caller that has not
/// already done it. Named so a test can hold it to saying so without a
/// filesystem identity to load.
const FIRST_TIME_HELP: &str = "First time: run kobo stream init. It pairs Paperterm on your reader, so there is nothing to type there.\nKeep the computer awake and where the reader can reach it: on the same Wi-Fi, or on the same tailnet with the reader's Tailscale switch on.";

/// The address and code alone, with no advice about what to do with them.
///
/// Separate from [`pairing_instructions`] because what to do next is not a
/// property of the identity: after a successful pairing the trust root is
/// already installed, and telling the owner to install it is one instruction
/// too many, while after a failed one they need different advice entirely.
/// Only the caller knows which happened.
///
/// # Errors
/// Fails when the identity cannot be read.
pub fn pairing_details(port: u16) -> Result<String, String> {
    let identity = Identity::load()?;
    let hosts = std::fs::read_to_string(identity_dir()?.join("hosts")).unwrap_or_default();
    Ok(format_pairing(&hosts, &identity.pairing, port))
}

/// What a session prints before it starts: where the reader dials, then the
/// one thing to do next.
///
/// A computer that has paired a reader has nothing left to set up, so it is
/// told only to open Paperterm; the pairing code is already on the reader. A
/// computer that never has is given the code and sent to `kobo stream init`.
/// Paired means [`record_paired_hosts`] has run, which only a pairing that
/// reached the reader does.
///
/// # Errors
/// Fails when the identity cannot be read.
pub fn session_start(port: u16) -> Result<String, String> {
    let identity = Identity::load()?;
    let directory = identity_dir()?;
    let hosts = std::fs::read_to_string(directory.join("hosts")).unwrap_or_default();
    let paired = std::fs::read_to_string(directory.join(PAIRED_HOST))
        .is_ok_and(|hosts| !hosts.trim().is_empty());
    Ok(format_session_start(
        &hosts,
        &identity.pairing,
        port,
        paired,
    ))
}

fn format_session_start(hosts: &str, code: &str, port: u16, paired: bool) -> String {
    if paired {
        format!(
            "{}\nOpen Paperterm on your reader.",
            format_addresses(hosts, port)
        )
    } else {
        format!("{}\n{FIRST_TIME_HELP}", format_pairing(hosts, code, port))
    }
}

fn format_pairing(hosts: &str, code: &str, port: u16) -> String {
    format!("{}\nPairing code: {code}", format_addresses(hosts, port))
}

fn format_addresses(hosts: &str, port: u16) -> String {
    let addresses = hosts
        .lines()
        .filter(|host| !host.trim().is_empty())
        .map(|host| {
            if host.parse::<std::net::Ipv6Addr>().is_ok() {
                format!("  [{host}]:{port}")
            } else {
                format!("  {host}:{port}")
            }
        })
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        "No network address saved. Run kobo stream init --host COMPUTER_IP first.".to_owned()
    } else {
        format!("Computer address:\n{}", addresses.join("\n"))
    }
}

fn config_dir() -> Result<PathBuf, String> {
    if let Some(root) = std::env::var_os("KOBO_STREAM_CONFIG_DIR") {
        let root = PathBuf::from(root);
        if !root.is_absolute() {
            return Err("KOBO_STREAM_CONFIG_DIR must be an absolute path".into());
        }
        return Ok(root);
    }
    let home = kobo_abi::home_directory().ok_or("no HOME in the environment")?;
    Ok(home.join(".config").join("kobo"))
}
fn identity_dir() -> Result<PathBuf, String> {
    Ok(config_dir()?.join("stream"))
}
fn pairing_code() -> Result<String, String> {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut bytes = [0_u8; 6];
    kobo_abi::entropy::random_bytes(&mut bytes)
        .map_err(|error| format!("read randomness: {error}"))?;
    Ok(bytes
        .iter()
        .map(|byte| ALPHABET[usize::from(*byte) % ALPHABET.len()] as char)
        .collect())
}
fn route(
    stream: &mut kobo_net::serve::TlsStream,
    pairing: &str,
    session_id: u64,
    title: &str,
    mode: InputMode,
    input: &Mutex<kobo_abi::pty::Pty>,
    session: &Session,
) -> Result<(), String> {
    let request = read_request(stream)?;
    let token = query(&request.target, "token");
    if token.as_deref() != Some(pairing) {
        return respond(stream, 403, "{}");
    }
    match (request.method.as_str(), request.path()) {
        ("GET", "/lease") => {
            let lease = session.issue_lease().ok_or("terminal screen lock failed")?;
            respond(stream, 200, &format!(r#"{{"lease":{lease}}}"#))
        }
        ("GET", "/hello") => {
            let grid = query(&request.target, "grid")
                .ok_or_else(|| "hello omitted the terminal grid".to_owned())
                .and_then(|value| Grid::parse(&value))?;
            let generation = query(&request.target, "generation")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let lease = query(&request.target, "lease")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let accepted = session.resize_for(grid, lease, generation, || {
                input
                    .lock()
                    .map_err(|_| "terminal input lock failed")?
                    .resize(grid.columns, grid.rows)
                    .map_err(|error| format!("resize terminal: {error}"))
            })?;
            if !accepted {
                return respond(stream, 409, r#"{"stale":true}"#);
            }
            // A Paperterm that draws every character and the styles says so;
            // one from before is sent the plain rows it has always drawn.
            session.set_rich(query(&request.target, "rich").as_deref() == Some("1"));
            session.reader_seen();
            respond(
                stream,
                200,
                &format!(
                    r#"{{"session":{session_id},"grid":"{}","title":{},"input":"{}"}}"#,
                    grid.words(),
                    json(title),
                    mode.wire()
                ),
            )
        }
        ("GET", "/screen") => {
            let received = query(&request.target, "session").and_then(|value| value.parse().ok());
            if received != Some(session_id) {
                return respond(stream, 409, r#"{"restart":true}"#);
            }
            let since = query(&request.target, "seq")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let generation = query(&request.target, "generation")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let lease = query(&request.target, "lease")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let started = Instant::now();
            let Some(mut screen) = session.screen_for(since, lease, generation) else {
                return respond(stream, 409, r#"{"stale":true}"#);
            };
            session.reader_seen();
            while screen.rows.is_empty() && !screen.ended && started.elapsed() < LONGEST_POLL {
                std::thread::sleep(Duration::from_millis(100));
                let Some(current) = session.screen_for(since, lease, generation) else {
                    return respond(stream, 409, r#"{"stale":true}"#);
                };
                screen = current;
            }
            respond(stream, 200, &screen_json(&screen))
        }
        ("POST", "/keys") => {
            let lease = query(&request.target, "lease")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let body = String::from_utf8_lossy(&request.body);
            let parsed = kobo_json::parse(&body).map_err(|_| "invalid keys JSON")?;
            if parsed.get("session").and_then(kobo_json::Value::as_i64) != Some(session_id as i64) {
                return respond(stream, 409, "{}");
            }
            let bytes = parsed
                .get("bytes_b64")
                .and_then(kobo_json::Value::as_str)
                .and_then(decode_base64)
                .ok_or("invalid key bytes")?;
            if !permits_input(mode, &bytes) {
                return respond(stream, 403, r#"{"accepted":false}"#);
            }
            let accepted = session.write_for(lease, &bytes, |bytes| {
                input
                    .lock()
                    .map_err(|_| "terminal input lock failed")?
                    .write(bytes)
                    .map_err(|error| format!("write terminal input: {error}"))
            })?;
            if !accepted {
                return respond(stream, 409, r#"{"stale":true}"#);
            }
            session.reader_seen();
            respond(stream, 200, r#"{"accepted":true}"#)
        }
        _ => respond(stream, 404, "{}"),
    }
}

struct Request {
    method: String,
    target: String,
    body: Vec<u8>,
}
impl Request {
    fn path(&self) -> &str {
        self.target
            .split_once('?')
            .map_or(&self.target, |(path, _)| path)
    }
}
fn read_request(stream: &mut impl Read) -> Result<Request, String> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 1024];
    let end = loop {
        if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break index;
        }
        if bytes.len() > MAX_REQUEST {
            return Err("request too large".to_owned());
        }
        let count = stream.read(&mut chunk).map_err(|error| error.to_string())?;
        if count == 0 {
            return Err("closed request".to_owned());
        }
        bytes.extend_from_slice(&chunk[..count]);
    };
    let head = String::from_utf8_lossy(&bytes[..end]);
    let mut lines = head.lines();
    let mut words = lines.next().ok_or("empty request")?.split_whitespace();
    let method = words.next().ok_or("no method")?.to_owned();
    let target = words.next().ok_or("no target")?.to_owned();
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if length > MAX_REQUEST {
        return Err("request body too large".to_owned());
    }
    let mut body = bytes[end + 4..].to_vec();
    while body.len() < length {
        let count = stream.read(&mut chunk).map_err(|error| error.to_string())?;
        if count == 0 {
            return Err("closed request body".to_owned());
        }
        body.extend_from_slice(&chunk[..count]);
    }
    body.truncate(length);
    Ok(Request {
        method,
        target,
        body,
    })
}
fn query(target: &str, wanted: &str) -> Option<String> {
    target
        .split_once('?')?
        .1
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| *name == wanted)
        .map(|(_, value)| value.to_owned())
}
fn respond(stream: &mut impl Write, status: u16, body: &str) -> Result<(), String> {
    write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(|error| error.to_string())?;
    stream.flush().map_err(|error| error.to_string())
}
/// A JSON string. Characters past ASCII are sent as they are, since the
/// reader's parser reads UTF-8; only what JSON itself reserves is escaped.
fn json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if u32::from(character) < 0x20 || character == '\u{7f}' => {
                out.push_str(&format!("\\u{:04x}", u32::from(character)));
            }
            character => out.push(character),
        }
    }
    out.push('"');
    out
}
/// A screen as the reader is sent it.
#[must_use]
pub fn screen_json(screen: &Screen) -> String {
    let rows = screen
        .rows
        .iter()
        .map(|row| {
            let runs = if row.runs.is_empty() {
                String::new()
            } else {
                let list = row
                    .runs
                    .iter()
                    .map(|run| {
                        format!(
                            "[{},{},{},{},{}]",
                            run.start, run.length, run.foreground, run.background, run.flags
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!(r#","runs":[{list}]"#)
            };
            format!(
                r#"{{"y":{},"cells":{},"cursor":{}{runs}}}"#,
                row.y,
                json(&row.cells),
                row.cursor
                    .map_or_else(|| "null".to_owned(), |column| column.to_string())
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"seq":{},"rows":[{rows}],"ended":{},"exit":{}}}"#,
        screen.seq,
        screen.ended,
        screen
            .exit
            .map_or_else(|| "null".to_owned(), |exit| exit.to_string())
    )
}
fn visible_row(screen: &vt100::Screen, row: u16, columns: u16) -> String {
    let mut text = String::with_capacity(usize::from(columns));
    for column in 0..columns {
        let Some(cell) = screen.cell(row, column) else {
            break;
        };
        if cell.is_wide_continuation() {
            continue;
        }
        if !cell.has_contents() {
            text.push(' ');
            continue;
        }
        text.push(substitute_cell(cell.contents()));
        if cell.is_wide() {
            // Paperterm deliberately renders a one-cell replacement glyph.
            // Keep its terminal continuation cell so following ASCII stays in
            // the column the host TUI assigned it.
            text.push(' ');
        }
    }
    text.truncate(text.trim_end().len());
    text
}

/// A row for a reader that draws every character and the styles: the
/// characters as the program wrote them, and the runs of cells not in the
/// terminal's own colours.
fn rich_row(screen: &vt100::Screen, row: u16, columns: u16) -> RowView {
    let mut cells = String::with_capacity(usize::from(columns));
    let mut runs: Vec<Run> = Vec::new();
    for column in 0..columns {
        let Some(cell) = screen.cell(row, column) else {
            break;
        };
        // The second half of a wide character takes the style of the first,
        // and no character of its own: the reader counts the wide one as two.
        if cell.is_wide_continuation() {
            if let Some(last) = runs.last_mut() {
                if last.start + last.length == column {
                    last.length += 1;
                }
            }
            continue;
        }
        if cell.has_contents() {
            cells.push_str(cell.contents());
        } else {
            cells.push(' ');
        }
        let mut flags = 0;
        for (on, flag) in [
            (cell.bold(), run_flag::BOLD),
            (cell.dim(), run_flag::DIM),
            (cell.italic(), run_flag::ITALIC),
            (cell.underline(), run_flag::UNDERLINE),
            (cell.inverse(), run_flag::INVERSE),
        ] {
            if on {
                flags |= flag;
            }
        }
        let foreground = wire_colour(cell.fgcolor());
        let background = wire_colour(cell.bgcolor());
        if foreground == -1 && background == -1 && flags == 0 {
            continue;
        }
        match runs.last_mut() {
            Some(last)
                if last.start + last.length == column
                    && (last.foreground, last.background, last.flags)
                        == (foreground, background, flags) =>
            {
                last.length += 1;
            }
            _ => runs.push(Run {
                start: column,
                length: 1,
                foreground,
                background,
                flags,
            }),
        }
    }
    let trimmed = cells.trim_end().len();
    cells.truncate(trimmed);
    RowView { cells, runs }
}

const fn wire_colour(colour: vt100::Color) -> i64 {
    match colour {
        vt100::Color::Default => -1,
        vt100::Color::Idx(index) => index as i64,
        vt100::Color::Rgb(red, green, blue) => {
            256 + (((red as i64) << 16) | ((green as i64) << 8) | blue as i64)
        }
    }
}

fn substitute_cell(text: &str) -> char {
    let character = text.chars().next().unwrap_or(' ');
    match character {
        '\u{2580}'..='\u{259f}' => '#',
        '\u{2800}'..='\u{28ff}' => '·',
        character if character > '\u{7f}' && !('\u{2500}'..='\u{257f}').contains(&character) => '·',
        character => character,
    }
}
fn random_session() -> Result<u64, String> {
    // The device's intentionally small JSON parser stores numbers as f64.
    // Keep opaque identifiers inside the largest exactly representable integer
    // so the value sent back on /screen and /keys is byte-for-byte equivalent.
    const MAX_EXACT_JSON_INTEGER: u64 = (1_u64 << 53) - 1;
    let mut bytes = [0_u8; 8];
    kobo_abi::entropy::random_bytes(&mut bytes)
        .map_err(|error| format!("read randomness: {error}"))?;
    Ok((u64::from_le_bytes(bytes) & MAX_EXACT_JSON_INTEGER).max(1))
}
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    const A: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if text.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::new();
    for group in text.as_bytes().chunks(4) {
        let value = |byte| {
            A.bytes()
                .position(|candidate| candidate == byte)
                .map(|value| value as u32)
        };
        let a = value(group[0])?;
        let b = value(group[1])?;
        let c = if group[2] == b'=' {
            0
        } else {
            value(group[2])?
        };
        let d = if group[3] == b'=' {
            0
        } else {
            value(group[3])?
        };
        out.push(((a << 2) | (b >> 4)) as u8);
        if group[2] != b'=' {
            out.push(((b << 4) | (c >> 2)) as u8);
        }
        if group[3] != b'=' {
            out.push(((c << 6) | d) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {

    #[test]
    fn connection_states_follow_accepted_requests_and_command_exit() {
        let now = std::time::Instant::now();
        assert_eq!(
            super::connection_state(None, now, false),
            super::ConnectionState::Waiting
        );
        assert_eq!(
            super::connection_state(Some(now), now, false),
            super::ConnectionState::Connected
        );
        assert_eq!(
            super::connection_state(Some(now), now + std::time::Duration::from_secs(46), false),
            super::ConnectionState::Reconnecting
        );
        assert_eq!(
            super::connection_state(Some(now), now, true),
            super::ConnectionState::Stopped
        );
        let session = super::Session::new(super::Grid::fallback());
        assert_eq!(
            session.connection_state(now, false),
            super::ConnectionState::Waiting
        );
        session.reader_seen();
        assert_eq!(
            session.connection_state(std::time::Instant::now(), false),
            super::ConnectionState::Connected
        );
    }

    #[test]
    fn pairing_details_use_the_selected_port_and_saved_addresses() {
        let details = super::format_pairing("192.0.2.10\n2001:db8::1\n", "ABC123", 9123);
        assert!(details.contains("192.0.2.10:9123"));
        assert!(details.contains("[2001:db8::1]:9123"));
        assert!(details.contains("Pairing code: ABC123"));
        assert!(!details.contains("your-computer"));
    }

    #[test]
    fn a_computer_that_moved_gets_a_certificate_for_its_new_address_and_keeps_its_names() {
        let renewal = super::hosts_after_move("192.168.1.20\nstudio.local\n", "192.168.1.31")
            .expect("the new address is not named yet");
        assert_eq!(renewal.hosts, ["192.168.1.31", "studio.local"]);
        assert_eq!(renewal.dropped, ["192.168.1.20"]);
        assert_eq!(
            super::hosts_after_move("192.168.1.31\nstudio.local", "192.168.1.31"),
            None,
            "an unchanged address re-minted the certificate"
        );
        let first = super::hosts_after_move("", "10.0.0.4").expect("first address");
        assert_eq!(first.hosts, ["10.0.0.4"]);
        assert!(first.dropped.is_empty());
    }

    #[test]
    fn a_computer_that_moved_keeps_its_tailnet_addresses_and_names_in_the_certificate() {
        // The pairing an owner makes to use Paperterm away from home names
        // the computer by its tailnet address or name. Moving between Wi-Fi
        // networks used to drop the address and break that pairing.
        let saved =
            "192.168.1.20\nstudio.example.ts.net\nstudio\n100.101.102.103\nfd7a:115c:a1e0::1234\n";
        let renewal = super::hosts_after_move(saved, "10.0.0.4").expect("a new address");
        assert_eq!(
            renewal.hosts,
            [
                "10.0.0.4",
                "studio.example.ts.net",
                "studio",
                "100.101.102.103",
                "fd7a:115c:a1e0::1234",
            ]
        );
        assert_eq!(renewal.dropped, ["192.168.1.20"]);
    }

    #[test]
    fn traffic_leaving_through_the_tailnet_is_not_read_as_the_local_address_going_away() {
        let renewal = super::hosts_after_move("192.168.1.20\nstudio.local", "100.101.102.103")
            .expect("the tailnet address is not named yet");
        assert_eq!(
            renewal.hosts,
            ["100.101.102.103", "192.168.1.20", "studio.local"]
        );
        assert!(renewal.dropped.is_empty());
    }

    #[test]
    fn an_identity_last_paired_with_the_simulator_has_not_moved_from_loopback() {
        let renewal = super::hosts_after_move("127.0.0.1", "192.168.1.31").expect("a new address");
        assert_eq!(renewal.hosts, ["192.168.1.31"]);
        assert!(renewal.dropped.is_empty());
        assert_eq!(
            super::pairing_notice(None, "192.168.1.31", Some(&renewal)),
            None
        );
    }

    #[test]
    fn only_addresses_inside_the_two_tailnet_ranges_count_as_tailnet_addresses() {
        for inside in [
            "100.64.0.0",
            "100.101.102.103",
            "100.127.255.255",
            "fd7a:115c:a1e0::1",
            "fd7a:115c:a1e0:ab12:4843:cd96:6265:6667",
        ] {
            assert!(super::is_tailnet_address(inside), "{inside}");
        }
        for outside in [
            "100.63.255.255",
            "100.128.0.0",
            "192.168.1.20",
            "10.0.0.4",
            "fd7a:115c:a1e1::1",
            "fd12:3456::1",
            "studio.example.ts.net",
            "studio",
            "",
        ] {
            assert!(!super::is_tailnet_address(outside), "{outside}");
        }
    }

    #[test]
    fn a_renewal_says_nothing_while_the_reader_is_paired_with_a_host_still_named() {
        let renewal = super::hosts_after_move(
            "192.168.1.20\nstudio.example.ts.net\n100.101.102.103",
            "192.168.1.31",
        )
        .expect("a new address");
        let served = renewal.hosts.join("\n");
        for paired in [
            "studio.example.ts.net",
            "Studio.Example.ts.net",
            "100.101.102.103",
        ] {
            assert_eq!(
                super::pairing_notice(Some(paired), &served, Some(&renewal)),
                None,
                "{paired} is still named, and the owner was told to pair again"
            );
        }
    }

    #[test]
    fn a_reader_given_the_local_address_and_the_tailnet_name_is_not_told_to_pair_after_a_move() {
        let renewal = super::hosts_after_move("192.168.1.20\nstudio.example.ts.net", "10.0.0.7")
            .expect("a new address");
        let served = renewal.hosts.join("\n");
        assert_eq!(
            super::pairing_notice(
                Some("192.168.1.20\nstudio.example.ts.net"),
                &served,
                Some(&renewal)
            ),
            None,
            "the reader still reaches this computer by its tailnet name"
        );
        let gone = super::pairing_notice(
            Some("192.168.1.20\nstudio.example.ts.net"),
            "10.0.0.7",
            None,
        )
        .expect("neither host is served");
        assert!(
            gone.contains("at 192.168.1.20 and studio.example.ts.net,"),
            "{gone}"
        );
    }

    #[test]
    fn a_reader_paired_with_an_address_this_computer_lost_is_told_so_at_every_session() {
        let renewal =
            super::hosts_after_move("192.168.1.20\nstudio.example.ts.net", "192.168.1.31")
                .expect("a new address");
        let served = renewal.hosts.join("\n");
        let at_renewal = super::pairing_notice(Some("192.168.1.20"), &served, Some(&renewal))
            .expect("the paired address is gone");
        assert!(at_renewal.contains("192.168.1.20"), "{at_renewal}");
        assert!(at_renewal.contains("kobo stream init"), "{at_renewal}");
        assert!(!at_renewal.contains("If "), "{at_renewal}");
        // The next session renews nothing, and the reader is still stranded.
        assert_eq!(
            super::pairing_notice(Some("192.168.1.20"), &served, None),
            Some(at_renewal)
        );
    }

    #[test]
    fn without_a_record_of_the_pairing_only_a_dropped_address_is_worth_mentioning() {
        let moved = super::hosts_after_move("192.168.1.20\nstudio.local", "192.168.1.31")
            .expect("a new address");
        let notice = super::pairing_notice(None, &moved.hosts.join("\n"), Some(&moved))
            .expect("an address was dropped");
        assert!(
            notice.contains("moved from 192.168.1.20 to 192.168.1.31"),
            "{notice}"
        );
        assert!(
            notice.contains("If the reader was paired with 192.168.1.20"),
            "{notice}"
        );
        // Nothing the reader could have been paired with went away.
        let gained = super::hosts_after_move("studio.example.ts.net\n100.101.102.103", "10.0.0.4")
            .expect("a new address");
        assert_eq!(
            super::pairing_notice(None, &gained.hosts.join("\n"), Some(&gained)),
            None
        );
        assert_eq!(super::pairing_notice(None, "192.168.1.31", None), None);
    }

    #[test]
    fn a_paired_computer_starts_a_session_with_its_addresses_and_one_next_step() {
        let start = super::format_session_start(
            "192.0.2.10\nstudio.example.ts.net\n",
            "ABC123",
            9332,
            true,
        );
        assert_eq!(
            start,
            "Computer address:\n  192.0.2.10:9332\n  studio.example.ts.net:9332\nOpen Paperterm on your reader."
        );
    }

    #[test]
    fn a_pairing_by_local_address_stops_reaching_once_the_computer_has_another() {
        let paired = ["192.168.1.20".to_owned()];
        assert!(super::still_reaches(
            &paired,
            "192.168.1.20\n",
            Some("192.168.1.20")
        ));
        assert!(!super::still_reaches(
            &paired,
            "192.168.1.20\n",
            Some("192.168.1.31")
        ));
    }

    #[test]
    fn a_pairing_by_name_or_tailnet_address_still_reaches_after_a_move() {
        let served = "192.168.1.20\nstudio.example.ts.net\n100.101.102.103\n";
        for host in [
            "studio.example.ts.net",
            "STUDIO.example.ts.net",
            "100.101.102.103",
        ] {
            assert!(
                super::still_reaches(&[host.to_owned()], served, Some("192.168.1.31")),
                "{host}"
            );
        }
    }

    #[test]
    fn no_record_of_a_pairing_never_reaches() {
        assert!(!super::still_reaches(
            &[],
            "192.168.1.20\n",
            Some("192.168.1.20")
        ));
    }

    #[test]
    fn without_a_current_address_the_saved_hosts_are_what_a_session_serves() {
        assert!(super::still_reaches(
            &["192.168.1.20".to_owned()],
            "192.168.1.20\n",
            None
        ));
    }

    #[test]
    fn a_computer_that_never_paired_is_given_the_code_and_sent_to_init() {
        let start = super::format_session_start("192.0.2.10\n", "ABC123", 9332, false);
        assert!(start.starts_with("Computer address:\n  192.0.2.10:9332\nPairing code: ABC123\n"));
        assert!(start.contains("First time: run kobo stream init"));
    }

    #[test]
    fn a_port_already_held_is_refused_with_the_error_kind_the_caller_can_name() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("a free port");
        let port = held.local_addr().expect("its address").port();
        let error = super::listen(port).expect_err("the port is held");
        assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
    }

    #[test]
    fn first_time_help_sends_the_owner_to_the_one_pairing_command() {
        assert!(super::FIRST_TIME_HELP.contains("kobo stream init"));
        assert!(!super::FIRST_TIME_HELP.contains("trust set"));
        // A reader on the owner's tailnet reaches the computer from another
        // network, so the help may not ask for the same one.
        assert!(!super::FIRST_TIME_HELP.contains("same network"));
        assert!(super::FIRST_TIME_HELP.contains("tailnet"));
    }

    #[test]
    fn missing_saved_address_explains_how_to_finish_setup() {
        let details = super::format_pairing("", "ABC123", 9123);
        assert!(details.contains("kobo stream init --host COMPUTER_IP"));
        // What to do next is the caller's to say, because a caller that has
        // just paired the reader must not repeat the instruction back.
        assert!(!details.contains("kobo trust set stream --device READER_IP"));
    }
    use super::*;

    #[test]
    fn reader_slot_is_released_when_a_connection_thread_ends() {
        let readers = Arc::new(AtomicUsize::new(1));
        {
            let _slot = ReaderSlot(Arc::clone(&readers));
            assert_eq!(readers.load(Ordering::Acquire), 1);
        }
        assert_eq!(readers.load(Ordering::Acquire), 0);
    }

    #[test]
    fn controls_are_a_closed_whitelist() {
        assert!(permits_input(InputMode::Controls, b"\x1b[A"));
        assert!(permits_input(InputMode::Controls, b"\x03"));
        assert!(permits_input(InputMode::Controls, b"\x1b[A\r\x03yn"));
        assert!(!permits_input(InputMode::Controls, b"rm -rf /"));
        assert!(!permits_input(InputMode::None, b"y"));
    }

    #[test]
    fn host_terminal_gets_shell_paths_but_not_ambient_credentials() {
        let environment = host_environment_with(|name| match name {
            "HOME" => Some("/home/reader".to_owned()),
            "PATH" => Some("/opt/tools:/usr/bin".to_owned()),
            "ANTHROPIC_API_KEY" => Some("must-not-leak".to_owned()),
            _ => None,
        });
        assert!(environment.contains(&("TERM".to_owned(), "xterm-256color".to_owned())));
        assert!(environment.contains(&("HOME".to_owned(), "/home/reader".to_owned())));
        assert!(environment.contains(&("PATH".to_owned(), "/opt/tools:/usr/bin".to_owned())));
        assert!(environment
            .iter()
            .all(|(name, _)| name != "ANTHROPIC_API_KEY"));
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_host_terminal_keeps_what_cmd_needs_to_start() {
        let environment = host_environment_with(|name| match name {
            "SystemRoot" => Some(r"C:\Windows".to_owned()),
            "PATHEXT" => Some(".COM;.EXE;.BAT;.CMD".to_owned()),
            "GITHUB_TOKEN" => Some("must-not-leak".to_owned()),
            _ => None,
        });
        assert!(environment.contains(&("SystemRoot".to_owned(), r"C:\Windows".to_owned())));
        assert!(environment.contains(&("PATHEXT".to_owned(), ".COM;.EXE;.BAT;.CMD".to_owned())));
        assert!(environment.iter().all(|(name, _)| name != "GITHUB_TOKEN"));
    }

    #[test]
    fn rows_diff_after_terminal_bytes_and_substitute_braille() {
        let session = Session::new(Grid {
            columns: 12,
            rows: 2,
        });
        assert_eq!(session.screen(0).rows.len(), 2);
        session.feed(b"ok \xe2\xa0\x80");
        assert!(
            session.screen(1).rows.is_empty(),
            "a new frame cannot arrive before the 2 Hz snapshot"
        );
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let changed = session.screen(1);
        assert_eq!(changed.rows.len(), 1);
        assert_eq!(changed.rows[0].cells.trim(), "ok ·");
        assert!(session.screen(changed.seq).rows.is_empty());
    }

    #[test]
    fn substituted_wide_cells_keep_following_columns_aligned() {
        let session = Session::new(Grid {
            columns: 8,
            rows: 1,
        });
        session.feed("好X".as_bytes());
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let screen = session.screen(0);
        assert_eq!(screen.rows[0].cells, "· X");
        assert_eq!(screen.rows[0].cursor, Some(3));
    }

    #[test]
    fn a_reader_that_draws_styles_gets_the_real_characters_and_their_runs() {
        let session = Session::new(Grid {
            columns: 16,
            rows: 2,
        });
        session.set_rich(true);
        // A block logo in red, then a plain word, then an inverse selection
        // in a 256-colour field and bold true-colour text.
        session.feed(
            "\x1b[31m▐▛█▜▌\x1b[0m ok\r\n\x1b[7;48;5;24m> open\x1b[0m \x1b[1;38;2;1;2;3mX\x1b[0m"
                .as_bytes(),
        );
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let screen = session.screen(0);
        assert_eq!(screen.rows[0].cells, "▐▛█▜▌ ok");
        assert_eq!(
            screen.rows[0].runs,
            [Run {
                start: 0,
                length: 5,
                foreground: 1,
                background: -1,
                flags: 0,
            }]
        );
        assert_eq!(screen.rows[1].cells, "> open X");
        assert_eq!(
            screen.rows[1].runs,
            [
                Run {
                    start: 0,
                    length: 6,
                    foreground: -1,
                    background: 24,
                    flags: run_flag::INVERSE,
                },
                Run {
                    start: 7,
                    length: 1,
                    foreground: 256 + 0x01_0203,
                    background: -1,
                    flags: run_flag::BOLD,
                },
            ]
        );
        let json = screen_json(&screen);
        assert!(
            json.contains(r#""cells":"▐▛█▜▌ ok","cursor":null,"runs":[[0,5,1,-1,0]]"#),
            "{json}"
        );
    }

    #[test]
    fn a_reader_that_has_not_asked_for_styles_still_gets_plain_rows() {
        let session = Session::new(Grid {
            columns: 16,
            rows: 1,
        });
        session.feed("\x1b[31m▐▛█▜▌\x1b[0m ❯".as_bytes());
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let screen = session.screen(0);
        assert_eq!(screen.rows[0].cells, "##### ·");
        assert!(screen.rows[0].runs.is_empty());
        assert!(!screen_json(&screen).contains("runs"));
    }

    #[test]
    fn row_text_is_written_as_json_with_only_what_json_reserves_escaped() {
        assert_eq!(json("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(json("❯ ●\u{1}"), "\"❯ ●\\u0001\"");
    }

    #[test]
    fn combining_marks_do_not_create_phantom_terminal_cells() {
        let session = Session::new(Grid {
            columns: 8,
            rows: 1,
        });
        session.feed("e\u{301}X".as_bytes());
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let screen = session.screen(0);
        assert_eq!(screen.rows[0].cells, "eX");
        assert_eq!(screen.rows[0].cursor, Some(2));
    }

    #[test]
    fn cursor_only_moves_dirty_the_old_and_new_cursor_rows() {
        let session = Session::new(Grid {
            columns: 8,
            rows: 2,
        });
        session.feed(b"abc");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let before = session.screen(0);
        session.feed(b"\x1b[D");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let moved = session.screen(before.seq);
        assert!(moved.seq > before.seq);
        assert_eq!(moved.rows.len(), 1);
        assert_eq!(moved.rows[0].cells, "abc");
        assert_eq!(moved.rows[0].cursor, Some(2));

        session.feed(b"\r\n");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let next_row = session.screen(moved.seq);
        assert_eq!(
            next_row.rows.iter().map(|row| row.y).collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(next_row.rows[0].cursor, None);
        assert_eq!(next_row.rows[1].cursor, Some(0));
    }

    #[test]
    fn alternate_screen_returns_to_the_primary_screen_cleanly() {
        let session = Session::new(Grid {
            columns: 12,
            rows: 2,
        });
        session.feed(b"primary");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let primary = session.screen(0);
        session.feed(b"\x1b[?1049hsecondary");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let alternate = session.screen(primary.seq);
        assert_eq!(alternate.rows[0].cells, "secondary");
        session.feed(b"\x1b[?1049l");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let restored = session.screen(alternate.seq);
        assert_eq!(restored.rows[0].cells, "primary");
    }

    #[test]
    fn multiple_terminal_updates_share_one_snapshot() {
        let session = Session::new(Grid {
            columns: 12,
            rows: 2,
        });
        let first = session.screen(0).seq;
        session.feed(b"first");
        session.feed(b"\rsecond");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let frame = session.screen(first);
        assert_eq!(frame.rows.len(), 1);
        assert_eq!(frame.rows[0].cells.trim(), "second");
    }

    #[test]
    fn resizing_changes_the_terminal_viewport_and_forces_a_full_frame() {
        let session = Session::new(Grid {
            columns: 12,
            rows: 2,
        });
        session.feed(b"before");
        std::thread::sleep(SNAPSHOT_INTERVAL);
        let before = session.screen(0);
        session.resize(Grid {
            columns: 20,
            rows: 3,
        });
        let resized = session.screen(before.seq);
        assert_eq!(resized.rows.len(), 3);
        assert_eq!(resized.rows[0].cells.trim(), "before");
    }

    #[test]
    fn obsolete_poll_generation_cannot_consume_the_post_resize_snapshot() {
        let session = Session::new(Grid {
            columns: 12,
            rows: 2,
        });
        session.feed(b"before");
        let before = session.screen(0);
        let resized = session
            .resize_for(
                Grid {
                    columns: 20,
                    rows: 3,
                },
                0,
                1,
                || Ok(()),
            )
            .expect("resize");
        assert!(resized);
        assert!(session.screen_for(before.seq, 0, 0).is_none());

        let current = session
            .screen_for(before.seq, 0, 1)
            .expect("current generation snapshot");
        assert_eq!(current.rows.len(), 3);
        assert_eq!(current.rows[0].cells.trim(), "before");
        assert!(!session
            .resize_for(
                Grid {
                    columns: 12,
                    rows: 2,
                },
                0,
                0,
                || panic!("stale resize reached the PTY"),
            )
            .expect("stale resize verdict"));
    }

    #[test]
    fn fresh_lease_resets_generations_and_rejects_delayed_old_epoch_resize() {
        let session = Session::new(Grid {
            columns: 12,
            rows: 2,
        });
        let first = session.issue_lease().expect("first lease");
        assert!(session
            .resize_for(
                Grid {
                    columns: 20,
                    rows: 3,
                },
                first,
                9,
                || Ok(()),
            )
            .expect("first resize"));
        let relaunched = session.issue_lease().expect("relaunch lease");
        assert!(relaunched > first);
        assert!(session
            .resize_for(
                Grid {
                    columns: 30,
                    rows: 4,
                },
                relaunched,
                0,
                || Ok(()),
            )
            .expect("relaunch resize"));
        assert!(!session
            .resize_for(
                Grid {
                    columns: 10,
                    rows: 1,
                },
                first,
                u64::MAX,
                || panic!("old epoch reached the PTY"),
            )
            .expect("old epoch verdict"));
        assert!(session.screen_for(0, first, u64::MAX).is_none());
        let current = session
            .screen_for(0, relaunched, 0)
            .expect("relaunched screen");
        assert_eq!(current.rows.len(), 4);
    }

    #[test]
    fn delayed_old_lease_keys_cannot_cross_new_lease_activation() {
        let session = Arc::new(Session::new(Grid {
            columns: 12,
            rows: 2,
        }));
        let first = session.issue_lease().expect("first lease");
        assert!(session
            .resize_for(
                Grid {
                    columns: 12,
                    rows: 2,
                },
                first,
                0,
                || Ok(()),
            )
            .expect("activate first lease"));
        let current = session.issue_lease().expect("current lease");
        let writes = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (continue_tx, continue_rx) = std::sync::mpsc::channel();

        std::thread::scope(|scope| {
            let stale_session = Arc::clone(&session);
            let stale_writes = Arc::clone(&writes);
            let stale = scope.spawn(move || {
                ready_tx.send(()).expect("announce parsed stale request");
                continue_rx.recv().expect("continue stale request");
                stale_session
                    .write_for(first, b"old", |bytes| {
                        stale_writes
                            .lock()
                            .expect("stale writes lock")
                            .push(bytes.to_vec());
                        Ok(())
                    })
                    .expect("stale write verdict")
            });

            ready_rx.recv().expect("stale request ready");
            assert!(session
                .resize_for(
                    Grid {
                        columns: 20,
                        rows: 3,
                    },
                    current,
                    0,
                    || Ok(()),
                )
                .expect("activate current lease"));
            continue_tx.send(()).expect("release stale request");
            assert!(!stale.join().expect("stale request thread"));
        });

        assert!(session
            .write_for(current, b"new", |bytes| {
                writes
                    .lock()
                    .expect("current writes lock")
                    .push(bytes.to_vec());
                Ok(())
            })
            .expect("current write verdict"));
        assert_eq!(*writes.lock().expect("writes lock"), [b"new".to_vec()]);
    }

    #[test]
    fn hidden_open_closed_resize_emits_one_coherent_full_tui_frame_each_time() {
        let hidden = Grid {
            columns: 40,
            rows: 10,
        };
        let open = Grid {
            columns: 40,
            rows: 6,
        };
        let session = Session::new(hidden);
        session.feed(
            b"\x1b[2J\x1b[HQuick safety check\r\n\
              Security guide\r\n\
              1. Yes, I trust this folder\r\n\
              2. No, exit\r\n\
              Enter to confirm",
        );
        let first = session.screen(0);
        assert_eq!(
            first
                .rows
                .iter()
                .filter(|row| row.cells.contains("Quick safety check"))
                .count(),
            1
        );

        session.resize(open);
        let smaller = session.screen(first.seq);
        assert_eq!(smaller.rows.len(), usize::from(open.rows));
        assert_eq!(
            smaller
                .rows
                .iter()
                .filter(|row| row.cells.contains("Quick safety check"))
                .count(),
            1
        );

        session.resize(hidden);
        let expanded = session.screen(smaller.seq);
        assert_eq!(expanded.rows.len(), usize::from(hidden.rows));
        assert_eq!(
            expanded
                .rows
                .iter()
                .filter(|row| row.cells.contains("Quick safety check"))
                .count(),
            1
        );
        assert!(expanded
            .rows
            .iter()
            .skip(usize::from(open.rows))
            .all(|row| row.cells.trim().is_empty()));
    }

    #[test]
    fn pty_output_keeps_terminal_escape_sequences_for_the_screen_model() {
        #[cfg(unix)]
        let (program, arguments, environment): (&str, &[&str], &[(&str, &str)]) = (
            "/bin/sh",
            &["-c", "printf '\\033[2Jready'"],
            &[("TERM", "xterm-256color")],
        );
        // The same observable under ConPTY: a clear issued by the hosted
        // program, then text, which must land on the first row.
        #[cfg(windows)]
        let (program, arguments, environment): (&str, &[&str], &[(&str, &str)]) =
            ("cmd.exe", &["/c", "cls & echo ready"], &[]);
        let mut pty = kobo_abi::pty::Pty::spawn(program, arguments, environment, 12, 2)
            .expect("start a PTY command");
        // ConPTY delivers the clear and the text as separate writes, so
        // collect until the answer arrives rather than assuming one read is
        // everything; on Unix the whole output lands in the first read.
        let mut bytes = pty
            .output()
            .recv_timeout(Duration::from_secs(2))
            .expect("PTY output");
        while !String::from_utf8_lossy(&bytes).contains("ready") {
            bytes.extend_from_slice(
                &pty.output()
                    .recv_timeout(Duration::from_secs(2))
                    .expect("PTY output"),
            );
        }
        let session = Session::new(Grid {
            columns: 12,
            rows: 2,
        });
        session.feed(&bytes);
        std::thread::sleep(SNAPSHOT_INTERVAL);
        assert_eq!(session.screen(0).rows[0].cells.trim(), "ready");
        let _ = pty.finished().expect("reap PTY command");
    }

    #[test]
    fn child_exit_drains_pty_eof_and_exposes_uncapped_final_output() {
        #[cfg(unix)]
        let (program, arguments, environment): (&str, &[&str], &[(&str, &str)]) = (
            "/bin/sh",
            &["-c", "printf first; sleep 1; printf final"],
            &[("TERM", "xterm-256color")],
        );
        // PowerShell is stock on Windows and its Console.Write is exact:
        // both halves without a newline, so they share a row exactly as
        // sh's printf makes them. (cmd's newline-free echo|set /p idiom
        // proved unreliable under ConPTY.)
        #[cfg(windows)]
        let (program, arguments, environment): (&str, &[&str], &[(&str, &str)]) = (
            "powershell.exe",
            &[
                "-NoProfile",
                "-Command",
                "[Console]::Write('first'); Start-Sleep -Milliseconds 800; [Console]::Write('final')",
            ],
            &[],
        );
        let pty = kobo_abi::pty::Pty::spawn(program, arguments, environment, 20, 2)
            .expect("start final-output command");
        let input = Mutex::new(pty);
        let session = Session::new(Grid {
            columns: 20,
            rows: 2,
        });
        // ConPTY process startup and cmd's own pacing stretch the same
        // sequence; the assertion (both halves arrive before EOF) is
        // unchanged.
        let deadline = Instant::now()
            + if cfg!(windows) {
                Duration::from_secs(10)
            } else {
                Duration::from_secs(3)
            };
        let mut before = None;
        let mut exit = None;
        loop {
            let eof = drain_pty(&input, &session);
            if before.is_none() {
                let screen = session.screen(0);
                if screen.rows.iter().any(|row| row.cells.contains("first")) {
                    before = Some(screen.seq);
                }
            }
            if exit.is_none() {
                exit = input
                    .lock()
                    .expect("terminal lock")
                    .finished()
                    .expect("wait for command");
            }
            if let Some(code) = exit.filter(|_| eof) {
                session.finish(code);
                break;
            }
            assert!(Instant::now() < deadline, "PTY did not reach EOF");
            std::thread::sleep(Duration::from_millis(10));
        }

        let final_screen = session.screen(before.expect("initial output snapshot"));
        assert!(final_screen.ended);
        assert_eq!(final_screen.exit, Some(0));
        assert!(final_screen
            .rows
            .iter()
            .any(|row| row.cells.contains("firstfinal")));
    }

    #[test]
    fn pty_accepts_control_input_without_waiting_for_a_snapshot() {
        #[cfg(unix)]
        let (program, arguments, environment): (&str, &[&str], &[(&str, &str)]) = (
            "/bin/sh",
            &["-c", "read answer; printf 'answer:%s' \"$answer\""],
            &[("TERM", "xterm-256color")],
        );
        // `set /p` reads a line; ConPTY echoes what was typed, which is the
        // whole assertion below.
        #[cfg(windows)]
        let (program, arguments, environment): (&str, &[&str], &[(&str, &str)]) =
            ("cmd.exe", &["/c", "set /p answer="], &[]);
        let mut pty = kobo_abi::pty::Pty::spawn(program, arguments, environment, 24, 2)
            .expect("start PTY command");
        pty.write(b"yes\r").expect("write terminal input");
        // ConPTY can deliver the echo in a later write than the first
        // output burst, so collect until it arrives instead of trusting a
        // single read; on Unix the whole echo lands in the first chunk.
        let mut output = pty
            .output()
            .recv_timeout(Duration::from_secs(2))
            .expect("PTY echoed the answer");
        while !String::from_utf8_lossy(&output).contains("yes") {
            output.extend_from_slice(
                &pty.output()
                    .recv_timeout(Duration::from_secs(2))
                    .expect("PTY echoed the answer"),
            );
        }
        let _ = pty.finished().expect("reap PTY command");
    }
    #[test]
    fn grid_rejects_ambiguous_or_unusable_values() {
        assert_eq!(
            Grid::parse("100x35"),
            Ok(Grid {
                columns: 100,
                rows: 35
            })
        );
        assert!(Grid::parse("100").is_err());
        assert!(Grid::parse("0x35").is_err());
    }
    #[test]
    fn base64_is_bounded_before_input_is_accepted() {
        assert_eq!(decode_base64("Gw=="), Some(vec![27]));
        assert_eq!(decode_base64("bad"), None);
    }

    #[test]
    fn session_identifiers_survive_the_device_json_number_model() {
        const MAX_EXACT_JSON_INTEGER: u64 = (1_u64 << 53) - 1;
        let body = format!(r#"{{"session":{MAX_EXACT_JSON_INTEGER}}}"#);
        let parsed = kobo_json::parse(&body).expect("session JSON");
        assert_eq!(
            parsed.get("session").and_then(kobo_json::Value::as_i64),
            Some(MAX_EXACT_JSON_INTEGER as i64)
        );
    }
}
