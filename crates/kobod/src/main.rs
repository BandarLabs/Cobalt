use kobo_policy::{DeviceServices, TaskRunner};

use kobo_protocol::{Frame, LogLevel, Message};
use kobo_ui::{display_metrics_from_env, Screen, Surface};
use std::env;
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use kobo_protocol::channel;

static VERIFIED_DEVICE_METRICS: OnceLock<kobo_ui::DisplayMetrics> = OnceLock::new();
/// Whether the verified device's panel has a colour filter, remembered beside
/// its metrics for the same reason: an application is told once, at the
/// handshake, and the answer must not change under it.
static VERIFIED_COLOUR_PANEL: OnceLock<bool> = OnceLock::new();

fn metrics_for_profile(
    profile: &kobo_profile::DeviceProfile,
    mut metrics: kobo_ui::DisplayMetrics,
) -> Result<kobo_ui::DisplayMetrics, String> {
    metrics.width = i32::try_from(profile.width).map_err(|_| {
        format!(
            "profile {} width does not fit the layout engine",
            profile.id
        )
    })?;
    metrics.height = i32::try_from(profile.height).map_err(|_| {
        format!(
            "profile {} height does not fit the layout engine",
            profile.id
        )
    })?;
    Ok(kobo_ui::DisplayMetrics::for_panel(
        metrics.width,
        metrics.height,
        i32::from(profile.pixels_per_inch),
        metrics.text_scale,
    ))
}

/// Returns immutable hardware metrics after a verified device session starts,
/// or the explicit host-simulation metrics before then.
pub fn device_metrics() -> kobo_ui::DisplayMetrics {
    VERIFIED_DEVICE_METRICS.get().copied().unwrap_or_else(|| {
        let metrics = display_metrics_from_env();
        let Ok(requested) = env::var("KOBO_SIM_PROFILE") else {
            return metrics;
        };
        kobo_profile::SUPPORTED_PROFILES
            .iter()
            .copied()
            .find(|profile| profile.id == requested)
            .and_then(|profile| metrics_for_profile(profile, metrics).ok())
            .unwrap_or(metrics)
    })
}

#[cfg(feature = "device-write")]
fn remember_device_profile(profile: &kobo_profile::DeviceProfile) -> Result<(), String> {
    let metrics = metrics_for_profile(profile, display_metrics_from_env())?;
    if let Some(remembered) = VERIFIED_DEVICE_METRICS.get() {
        if *remembered == metrics {
            return Ok(());
        }
        return Err("the verified device profile changed during this runtime".to_owned());
    }
    VERIFIED_DEVICE_METRICS
        .set(metrics)
        .map_err(|_| "the verified device metrics could not be retained".to_owned())?;
    VERIFIED_COLOUR_PANEL
        .set(profile.colour_panel)
        .map_err(|_| "the verified panel kind could not be retained".to_owned())
}

/// Whether the panel applications are told about at the handshake shows
/// colour: the verified device's answer once a session has started, and the
/// simulated profile's before then.
pub fn device_colour_panel() -> bool {
    VERIFIED_COLOUR_PANEL
        .get()
        .copied()
        .unwrap_or_else(|| simulated_appearance() == kobo_ui::Appearance::Colour)
}

use std::process::ExitCode;

// The daemon's subsystems serve the device-write entry points, which a
// Windows host build does not compile. Keep the dead-code lint live on unix
// and silence the noise in the Windows CI job's build.
#[cfg_attr(not(unix), allow(dead_code))]
mod app_link;
mod app_store;
use kobod::awake;
#[cfg_attr(not(unix), allow(dead_code))]
mod autoupdate;
#[cfg(feature = "device-write")]
mod blackbox;
#[cfg_attr(not(unix), allow(dead_code))]
mod consent;
#[cfg(feature = "device-write")]
mod device;
#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
mod earlier_owner;
mod private_place;
#[cfg_attr(not(unix), allow(dead_code))]
mod syncthing;
mod wifi_apps;
// The Tailscale supervisor is made of process groups, signals and device
// nodes, and runs nowhere but the reader, so a Windows host build leaves it
// out and says so if asked.
#[cfg(unix)]
mod tailscale;
// The stand-in programs tests start are shell scripts, so this is Unix-only
// like the tests that use it.
#[cfg(all(test, unix))]
mod test_programs;
#[cfg_attr(not(unix), allow(dead_code))]
mod touch_calibration;
#[cfg_attr(not(unix), allow(dead_code))]
mod update;

fn main() -> ExitCode {
    kobo_text::enable_every_script();
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobod: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    #[cfg(feature = "device-write")]
    if arguments == ["--live"] {
        device::live::bridge()?;
        return Ok(());
    }
    if arguments.is_empty() {
        print_safety_state();
        return Ok(());
    }
    #[cfg(feature = "device-write")]
    if matches!(
        arguments.first().map(String::as_str),
        Some("--present" | "--restart-from")
    ) {
        let adds = Path::new("/mnt/onboard/.adds");
        // Only a session start takes a staged release. The watchdog's restart
        // is on its way back to the stock reader and launches nothing, and a
        // process already started again for this has nothing left to take,
        // which is also what keeps a release that will not settle from
        // restarting Cobalt forever.
        if arguments[0] == "--present" && env::var_os(SETTLED_VARIABLE).is_none() {
            let replaced = update::settle_before_launch(adds)
                .map_err(|error| format!("finish the update before launch: {error}"))?;
            if replaced {
                return Err(start_from_the_installation_in_place(adds).into());
            }
        } else {
            update::recover_at_startup(adds)
                .map_err(|error| format!("recover interrupted update before launch: {error}"))?;
        }
    }
    if arguments.len() == 4 && arguments[0] == "--sim-socket" && arguments[2] == "--frame" {
        return serve_simulation(Path::new(&arguments[1]), Path::new(&arguments[3]));
    }
    #[cfg(feature = "device-write")]
    if arguments.len() == 2 && arguments[0] == "--present" {
        return present_on_panel(Path::new(&arguments[1]));
    }
    // The watchdog calls this after a session that never cleaned up. It only
    // ever starts the reader, so it is not gated behind the unlock phrase.
    #[cfg(feature = "device-write")]
    if arguments.len() == 2 && arguments[0] == "--restart-from" {
        return restart_reader(Path::new(&arguments[1]));
    }
    // Grabs the touch panel and reports what arrives, without stopping the
    // reader or touching the display. The kernel drops an EVIOCGRAB when the
    // holder dies, so the only lasting effect is that the reader sees no touch
    // for the duration.
    #[cfg(feature = "device-write")]
    if arguments.len() == 2 && arguments[0] == "--touch-test" {
        return touch_test(&arguments[1]);
    }
    // Reads the physical buttons and reports what arrives. This takes no
    // grab: the reader keeps seeing every press, so pages may turn in Nickel
    // underneath and the power button keeps its normal meaning. Purely a
    // capture, safe on a device in normal use.
    if arguments.len() == 2 && arguments[0] == "--key-test" {
        return key_test(&arguments[1]);
    }
    if arguments.len() == 1 && arguments[0] == "--update-now" {
        return update_now_on_this_reader();
    }
    // Performs one real request and reports what happened. This touches no
    // hardware and does not go near the reader, so it is safe to run on a
    // device in normal use, which is the point: the network path has to be
    // provable without a handoff.
    if arguments.len() == 3 && arguments[0] == "--fetch" {
        return fetch_once(&arguments[1], &arguments[2]);
    }
    if arguments.len() == 2 && arguments[0] == "--app-link" {
        println!(
            "{}",
            app_link::maintenance(Path::new("/mnt/onboard/.adds/cobalt"), &arguments[1])
                .map_err(|error| format!("app link: {error}"))?
        );
        return Ok(());
    }
    if arguments
        .first()
        .is_some_and(|argument| argument == "--syncthing")
    {
        return syncthing::command(&arguments[1..]).map_err(Into::into);
    }
    if arguments
        .first()
        .is_some_and(|argument| argument == "--tailscale")
    {
        #[cfg(unix)]
        return tailscale::command(&arguments[1..]).map_err(Into::into);
        #[cfg(not(unix))]
        return Err("Tailscale runs on the reader, not on this computer".into());
    }
    if arguments
        .first()
        .is_some_and(|argument| argument == "--beta-store")
    {
        return beta_store_maintenance(&arguments[1..]);
    }
    // A computer asking over SSH to list, install or remove an app. It is
    // the Store's own transaction and needs no unlock: whoever can run this
    // already has the reader's root login, and the packages it writes are
    // only ever ones the built-in key signed.
    if arguments
        .first()
        .is_some_and(|argument| argument == "--apps")
    {
        return answer_about_apps(&arguments[1..]);
    }
    // A computer asking the running session to tap, type, describe its
    // screen or stay awake. Whether it may is the session's to say, from
    // the owner's switch, so nothing is decided here: this only carries the
    // line across and the answer back.
    if arguments.first().map(String::as_str) == Some("--dev") {
        return run_developer_command(&arguments[1..]);
    }
    if arguments.len() == 2 && arguments[0] == "--resolve-app" {
        let path = app_store::resolve_launch(Path::new("/mnt/onboard/.adds/cobalt"), &arguments[1])
            .map_err(|error| format!("resolve application: {error}"))?;
        println!("path={}", path.display());
        return Ok(());
    }
    Err("usage: kobod [--sim-socket PATH --frame PATH] [--present APP] [--fetch URL BYTES] [--update-now] [--key-test SECONDS] [--app-link status|unpair] [--syncthing] [--tailscale] [--apps installed|available|install APP|remove APP] [--resolve-app APP] [--dev tap X,Y|swipe X1,Y1 X2,Y2 [MILLIS]|key KEY...|screen|awake SECONDS] [--beta-store identity|status APP|catalog-digest|refresh|install APP|uninstall APP]".into())
}

/// Carries one developer command to the running session and prints what it
/// said.
fn run_developer_command(words: &[String]) -> Result<(), Box<dyn Error>> {
    #[cfg(unix)]
    {
        let said = developer_command(words, Path::new(kobod::developer::SOCKET))?;
        if !said.is_empty() {
            println!("{said}");
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = words;
        Err("a reader is driven on the reader, not on this computer".into())
    }
}

/// How long the asking side waits for an answer. A command may wait behind
/// one swipe already under way and then on the loop, each for five seconds,
/// so this is longer than both together.
#[cfg(unix)]
const DEVELOPER_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// Sends one developer command to the running session and returns what it
/// said, which for most commands is nothing.
///
/// The error is the session's own sentence when it refused, so developer
/// mode being off reads the same here as it does anywhere else, and a
/// sentence about the connection when there was no session to ask.
#[cfg(unix)]
fn developer_command(words: &[String], socket: &Path) -> Result<String, String> {
    use std::io::{ErrorKind, Read};
    if words.is_empty() {
        return Err(
            "--dev takes a command: tap X,Y, swipe X1,Y1 X2,Y2 [MILLIS], key KEY..., screen or \
             awake SECONDS"
                .to_owned(),
        );
    }
    // The session reads one line, so anything that would end the line early
    // is refused here rather than sent as half a command.
    if words.iter().any(|word| word.chars().any(char::is_control)) {
        return Err("A command is plain words on one line.".to_owned());
    }
    let mut stream =
        std::os::unix::net::UnixStream::connect(socket).map_err(|error| match error.kind() {
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => {
                "Cobalt is not running on this reader, so there is nothing to drive. Open \
                 Cobalt and try again."
                    .to_owned()
            }
            ErrorKind::PermissionDenied => "Only root may drive the reader.".to_owned(),
            _ => format!("Cobalt could not be reached: {error}"),
        })?;
    let _ = stream.set_read_timeout(Some(DEVELOPER_ANSWER_WAIT));
    let _ = stream.set_write_timeout(Some(DEVELOPER_ANSWER_WAIT));
    stream
        .write_all(format!("{}\n", words.join(" ")).as_bytes())
        .map_err(|error| format!("The command could not be sent: {error}"))?;
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .map_err(|error| format!("Cobalt did not answer: {error}"))?;
    kobod::developer::read_answer(&answer)
}

/// Lists, installs or removes an app for a computer that asked over SSH.
fn answer_about_apps(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    let root = Path::new("/mnt/onboard/.adds/cobalt");
    let answer = wifi_apps::command(root, arguments);
    if arguments.first().is_some_and(|verb| verb == "remove") {
        finish_removal(root);
    }
    match answer {
        Ok(said) => {
            println!("{said}");
            Ok(())
        }
        Err(said) => {
            println!("{said}");
            Err("the apps request did not succeed".into())
        }
    }
}

/// Clears what a removed Browse, or a removed Cobalt, kept off the card.
///
/// The removal itself is done by now, so a failure here is said and not
/// returned. The next start tries again, and until it succeeds nothing reads
/// what is there.
fn finish_removal(root: &Path) {
    if let Err(error) = private_place::settle(root) {
        eprintln!("clear what a removed app kept off the card: {error}");
    }
}

/// A narrow device-side surface for the host acceptance harness.
///
/// Every mutating action is hard-wired to Beta and requires an exact attended
/// unlock. Stable is not an accepted argument and no network or owner setting
/// is changed.
fn beta_store_maintenance(arguments: &[String]) -> Result<(), Box<dyn Error>> {
    const ROOT: &str = "/mnt/onboard/.adds/cobalt";
    const UNLOCK: &str = "OWNER_ATTENDED_BETA_STORE_ACCEPTANCE";
    match arguments {
        [action] if action == "identity" => {
            let snapshot = kobo_hal::probe_device()?;
            let profile = kobo_profile::identify_profile(&snapshot)
                .ok_or("the device does not exactly match a supported profile")?;
            println!("profile={}", profile.id);
            println!(
                "firmware={}",
                snapshot.identity.firmware_version.unwrap_or_default()
            );
            println!("cobalt={}", env!("CARGO_PKG_VERSION"));
            println!("protocol={}", kobo_protocol::VERSION);
            println!("panel_width={}", profile.width);
            println!("panel_height={}", profile.height);
            let channel = match autoupdate::preferences(Path::new(ROOT)).channel {
                kobo_protocol::UpdateChannel::Stable => "stable",
                kobo_protocol::UpdateChannel::Beta => "beta",
            };
            println!("channel={channel}");
            Ok(())
        }
        [action, id] if action == "status" => {
            if !kobo_protocol::valid_app_id(id) {
                return Err("invalid application identity".into());
            }
            let installed = app_store::installed(Path::new(ROOT))
                .map_err(|error| format!("read installed applications: {error}"))?;
            let Some(app) = installed.iter().find(|app| app.id == *id) else {
                println!("installed=false");
                return Ok(());
            };
            let binary = app_store::resolve(Path::new(ROOT), id)
                .map_err(|error| format!("resolve installed application: {error}"))?;
            let bytes = fs::read(binary)?;
            println!("installed=true");
            println!(
                "version={}",
                app.installed_version.as_deref().unwrap_or_default()
            );
            println!("binary_sha256={}", kobo_net::sha256::hex_digest(&bytes));
            Ok(())
        }
        [action] if action == "catalog-digest" => {
            app_store::catalog(Path::new(ROOT), kobo_protocol::UpdateChannel::Beta)
                .map_err(|error| format!("verify cached Beta catalog: {error}"))?;
            let cache = Path::new(ROOT).join("store/catalog-beta");
            let catalog = fs::read(cache.join("catalog.json"))?;
            let signature = fs::read(cache.join("catalog.json.sig"))?;
            println!(
                "catalog_sha256={}",
                kobo_net::sha256::hex_digest(&catalog)
            );
            println!(
                "signature_sha256={}",
                kobo_net::sha256::hex_digest(&signature)
            );
            Ok(())
        }
        [action] if action == "refresh" => {
            require_beta_store_unlock(UNLOCK)?;
            let entries = app_store::refresh(Path::new(ROOT), kobo_protocol::UpdateChannel::Beta)
                .map_err(|error| format!("refresh Beta catalog: {error}"))?;
            println!("entries={}", entries.len());
            Ok(())
        }
        [action, id] if action == "install" => {
            require_beta_store_unlock(UNLOCK)?;
            app_store::install(Path::new(ROOT), id, kobo_protocol::UpdateChannel::Beta)
                .map_err(|error| format!("install Beta application: {error}"))?;
            println!("installed={id}");
            Ok(())
        }
        [action, id] if action == "uninstall" => {
            require_beta_store_unlock(UNLOCK)?;
            app_store::uninstall(Path::new(ROOT), id)
                .map_err(|error| format!("uninstall Beta application: {error}"))?;
            finish_removal(Path::new(ROOT));
            println!("uninstalled={id}");
            Ok(())
        }
        _ => Err(
            "usage: kobod --beta-store identity|status APP|catalog-digest|refresh|install APP|uninstall APP"
                .into(),
        ),
    }
}

fn require_beta_store_unlock(expected: &str) -> Result<(), Box<dyn Error>> {
    if env::var("KOBO_BETA_STORE_UNLOCK").ok().as_deref() == Some(expected) {
        Ok(())
    } else {
        Err("owner-attended beta Store acceptance unlock is missing or incorrect".into())
    }
}

#[cfg(feature = "device-write")]
fn touch_test(seconds: &str) -> Result<(), Box<dyn Error>> {
    use kobo_hal::input::TouchSession;
    use std::time::{Duration, Instant};

    let seconds: u64 = seconds.parse().unwrap_or(20).min(120);

    let snapshot = kobo_hal::probe_device()?;
    // An attended probe, so a firmware branch nobody measured is not a reason
    // to refuse: the touch node sits beneath the stock reader.
    let profile = kobo_profile::attended_write_profile(&snapshot)
        .map_err(|blockers| format!("device write refused: {}", blockers.join("; ")))?;
    let touch_path = snapshot
        .touch
        .as_ref()
        .map(|t| t.path.clone())
        .ok_or_else(|| "touch probe was unavailable".to_owned())?;

    println!("touch device: {touch_path}");
    let framebuffer = snapshot
        .framebuffer
        .as_ref()
        .ok_or_else(|| "framebuffer probe was unavailable".to_owned())?;
    let pose = kobo_profile::PanelPose::resolve(profile, framebuffer)
        .map_err(|error| format!("touch refused: {error}"))?;
    let mut session = TouchSession::acquire(Path::new(&touch_path), pose)?;
    println!("grabbed; touch the panel");
    let events = session
        .take_events()
        .ok_or("the touch session produced no event channel")?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut count = 0_u32;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match events.recv_timeout(remaining) {
            Ok(event) => {
                count += 1;
                println!("event {count}: {event:?}");
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                println!("the reader thread stopped after {count} events");
                break;
            }
        }
    }
    session.release()?;
    println!("released after {count} events");
    Ok(())
}

/// Reads the button devices without grabbing them and prints every event.
///
/// The point is to learn the keycodes the page-turn and power buttons emit
/// on hardware nobody has captured yet, at both poses. Numeric codes are
/// printed verbatim so nothing is lost to an incomplete name table.
///
/// The Tolino Shine 5 reports its power key on a separate PMIC input node
/// rather than on `gpio-keys`, so that node is read alongside the button
/// device whenever it exists. Each line names the node the event came from.
fn key_test(seconds: &str) -> Result<(), Box<dyn Error>> {
    use kobo_hal::touch::InputEvent32;
    use std::io::Read;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let seconds: u64 = seconds.parse().unwrap_or(20).min(120);

    let content = std::fs::read_to_string("/proc/bus/input/devices")?;
    let path = discover_key_path(&content)
        .ok_or_else(|| "no gpio-keys device found in /proc/bus/input/devices".to_owned())?;
    let mut sources = vec![("button", path)];
    if let Some(power) = kobo_hal::gpio::discover_power_path() {
        sources.push(("power", power));
    }

    // One reader thread per node, because a blocking read on either would
    // starve the other. The threads are left blocked at exit; nothing is
    // grabbed, so the process ending leaves the devices exactly as found.
    let (sender, events) = mpsc::channel();
    for (label, path) in sources {
        // The button node is what the test is for, so failing to open it ends
        // the test. The power node is extra: a reader where it cannot be
        // opened still has buttons worth capturing.
        let opened = std::fs::File::open(&path)
            .map_err(|error| error.to_string())
            .and_then(|device| {
                kobo_abi::input::device_name(&device)
                    .map(|name| (device, name))
                    .map_err(|error| error.to_string())
            });
        let (mut device, name) = match opened {
            Ok(opened) => opened,
            Err(error) if label == "power" => {
                println!(
                    "power device: {} unavailable ({error}); reading buttons only",
                    path.display()
                );
                continue;
            }
            Err(error) => return Err(format!("{label} device {}: {error}", path.display()).into()),
        };
        println!("{label} device: {} ({name})", path.display());
        let sender = sender.clone();
        std::thread::spawn(move || {
            let mut buffer = [0_u8; 16 * 64];
            loop {
                let read = match device.read(&mut buffer) {
                    Ok(0) => {
                        let _ = sender.send(Err((label, "the device closed".to_owned())));
                        return;
                    }
                    Ok(read) => read,
                    Err(error) => {
                        let _ = sender.send(Err((label, error.to_string())));
                        return;
                    }
                };
                for chunk in buffer[..read].chunks_exact(16) {
                    let Some(event) = InputEvent32::decode(chunk) else {
                        continue;
                    };
                    if sender.send(Ok((label, event))).is_err() {
                        return;
                    }
                }
            }
        });
    }
    drop(sender);
    println!("reading for {seconds}s, no grab; press each button, at both poses");

    let deadline = Instant::now() + Duration::from_secs(seconds);
    let started = Instant::now();
    let mut count = 0_u32;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let Ok(message) = events.recv_timeout(remaining) else {
            break;
        };
        let (label, event) = match message {
            Ok(received) => received,
            Err(("power", error)) => {
                println!("power device stopped: {error}; still reading buttons");
                continue;
            }
            Err((label, error)) => {
                return Err(format!("{label} device failed after {count} events: {error}").into());
            }
        };
        count += 1;
        let at = started.elapsed().as_millis();
        let kind = match event.kind {
            0 => "SYN",
            1 => "KEY",
            _ => "???",
        };
        let action = match (event.kind, event.value) {
            (1, 0) => " up",
            (1, 1) => " down",
            (1, 2) => " repeat",
            _ => "",
        };
        println!(
            "{at:>7} ms  {label:<6} {kind} code={} value={}{action}",
            event.code, event.value
        );
    }
    println!("captured {count} events");
    Ok(())
}

/// Finds the event node for the `gpio-keys` device.
fn discover_key_path(content: &str) -> Option<std::path::PathBuf> {
    content.split("\n\n").find_map(|block| {
        let name_matches = block
            .lines()
            .find(|line| line.starts_with("N: Name="))
            .is_some_and(|line| line.contains("gpio-keys"));
        if !name_matches {
            return None;
        }
        let handlers = block
            .lines()
            .find(|line| line.starts_with("H: Handlers="))?;
        let event = handlers
            .strip_prefix("H: Handlers=")?
            .split_whitespace()
            .find(|handler| handler.starts_with("event"))?;
        Some(std::path::Path::new("/dev/input").join(event))
    })
}

/// Fetches one URL and prints a one line verdict.
fn fetch_once(url: &str, max_bytes: &str) -> Result<(), Box<dyn Error>> {
    let ceiling: u32 = max_bytes
        .parse()
        .map_err(|_| format!("byte ceiling must be a number, not {max_bytes:?}"))?;
    let started = std::time::Instant::now();
    match kobo_net::fetch(url, ceiling) {
        Ok(body) => {
            println!(
                "ok {url} -> {} bytes in {} ms",
                body.len(),
                started.elapsed().as_millis()
            );
            Ok(())
        }
        Err(error) => Err(format!("{url} -> {error}").into()),
    }
}

/// Set on the process started again after an update settles, so that one does
/// not try to settle it a second time.
#[cfg(feature = "device-write")]
const SETTLED_VARIABLE: &str = "KOBOD_UPDATE_SETTLED";

/// Replaces this process with the installation now in place.
///
/// This process is the old release: its code is in memory and its files are
/// now the previous copy. Carrying on would be the old runtime launching the
/// new release's applications, which is the mismatch staging exists to
/// prevent, so it starts again through the new release's own `start.sh`,
/// which may prepare the reader differently from the old one. Only returns if
/// that start could not happen, with the reason.
#[cfg(feature = "device-write")]
fn start_from_the_installation_in_place(adds: &Path) -> String {
    use std::os::unix::process::CommandExt;
    let start = adds.join("cobalt/start.sh");
    let error = std::process::Command::new("/bin/sh")
        .arg(&start)
        .env(SETTLED_VARIABLE, "1")
        .exec();
    format!("start {} after the update: {error}", start.display())
}

/// Stops the stock reader, gives the panel to one application, and puts
/// everything back afterwards.
#[cfg(feature = "device-write")]
fn present_on_panel(application: &Path) -> Result<(), Box<dyn Error>> {
    use kobo_wifi_trace::TraceClient;
    use std::time::Duration;
    const UNLOCK_ENV: &str = "KOBO_PRESENT_UNLOCK";
    const UNLOCK_PHRASE: &str = "OWNER_ATTENDED_PANEL_SESSION";
    if env::var(UNLOCK_ENV).ok().as_deref() != Some(UNLOCK_PHRASE) {
        return Err("owner-attended panel session unlock is missing or incorrect".into());
    }
    // The session used to end on a timer, which took the panel away from
    // somebody in the middle of using it. It now ends when the reader taps the
    // way out, or when the device has been left alone; the environment is only
    // an escape hatch for testing, and both values are clamped inside.
    let limits = device::Limits {
        idle: env::var("KOBO_IDLE_SECONDS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .map_or(device::Limits::default().idle, Duration::from_secs),
        ceiling: env::var("KOBO_SESSION_SECONDS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .map_or(device::Limits::default().ceiling, Duration::from_secs),
    };
    // This lookup is the diagnostic's entire normal-session cost. Without the
    // exact attended unlock TraceClient opens no file and starts no process.
    // With it, failure to establish the persistent baseline refuses the
    // session before Nickel or any hardware state is touched.
    let mut wifi_trace = TraceClient::start_if_enabled()?;
    if let Some(path) = wifi_trace.trace_path() {
        println!("passive Wi-Fi handoff trace: {}", path.display());
    }
    println!("{}", device::present(application, limits, &mut wifi_trace)?);
    Ok(())
}

// Record this in the private session directory before stopping Nickel.
// A failed recovery probe must not turn a planned reboot into a second
// launch of Nickel. The marker alone never authorizes a light write.
#[cfg(feature = "device-write")]
const PROVISIONAL_REBOOT: &str = "provisional-reboot";

#[cfg(feature = "device-write")]
fn record_provisional_reboot(
    state: &Path,
    profile: &kobo_profile::DeviceProfile,
) -> Result<(), String> {
    if profile.id == kobo_profile::provisional::PROVISIONAL_ID
        && profile.hand_back == kobo_profile::HandBack::Reboot
    {
        fs::write(state.join(PROVISIONAL_REBOOT), b"1")
            .map_err(|error| format!("record provisional reboot: {error}"))?;
    }
    Ok(())
}

/// Brings the stock reader back from a saved description.
#[cfg(feature = "device-write")]
fn restart_reader(state: &Path) -> Result<(), Box<dyn Error>> {
    use kobo_hal::reader::Reader;
    if Reader::find().is_ok() {
        println!("the reader is already running; nothing to do");
        return Ok(());
    }
    let reader = Reader::load(state)?;
    let mut light_recovery =
        if state.join("frontlight").exists() || state.join("frontlight-profile").exists() {
            Err("front light recovery was not permitted by the hardware profile".to_owned())
        } else {
            Ok(())
        };
    let provisional = state.join(PROVISIONAL_REBOOT).is_file();
    let mut reboot_instead = provisional;
    let recovery = kobo_hal::probe::probe_for_session()
        .map_err(|error| vec![error.to_string()])
        .and_then(|snapshot| {
            if provisional {
                kobo_profile::provisional::for_recovery(&snapshot)
            } else {
                kobo_profile::write_ready_profile(&snapshot)
                    .or_else(|blockers| kobo_profile::claimed_profile(&snapshot).ok_or(blockers))
            }
        });
    match recovery {
        Ok(profile) => {
            reboot_instead |= profile.hand_back == kobo_profile::HandBack::Reboot;
            light_recovery = kobo_hal::frontlight::Frontlight::recover(state)
                .map_err(|error| format!("front light recovery failed: {error}"))
                .map(|restored| {
                    if restored {
                        println!("original front light restored and verified");
                    }
                });
            if let Err(error) = &light_recovery {
                blackbox::trace(error);
                println!("{error}; restarting the reader anyway");
            }
            let mut executables = profile.leftover_radio_daemons.to_vec();
            if profile.reap_nickel_supplicant
                && !executables.contains(&kobo_hal::network::SUPPLICANT_EXECUTABLE)
            {
                executables.push(kobo_hal::network::SUPPLICANT_EXECUTABLE);
            }
            device::reap_leftover_radio_daemons(&executables);
        }
        Err(blockers) => println!(
            "Profile check failed during recovery ({}). Skipping light and radio cleanup.",
            blockers.join("; ")
        ),
    }
    // A model whose reader cannot be started twice in one boot is reset a few
    // seconds after the attempt, inside NickelMenu's start window, and comes
    // back with no menu. Recovery hands it back the way a session does there,
    // with a synced reboot, once its own record is cleared.
    if reboot_instead {
        println!("starting Nickel twice in one boot can reset this reader; rebooting cleanly");
        // A front light that could not be put back is reported and its
        // recovery state kept, but it must not stop the reboot: nothing runs
        // this recovery again, so returning early would leave the device with
        // no reader at all until somebody held the power button down.
        match &light_recovery {
            Ok(()) => println!("{}", clear_session_files(state)),
            Err(error) => println!(
                "{error}; recovery state retained at {}; rebooting anyway",
                state.display()
            ),
        }
        device::request_clean_reboot(None)?;
        return Ok(());
    }
    // The restart below is the operation that trips the SoC watchdog, and this
    // process is here precisely because the session that should have been
    // holding it off is dead. Slack first, then arm unconditionally once the
    // reader is back, which also repays the slack the dead session left.
    let watchdog = kobo_hal::soc_watchdog::SocWatchdog::default();
    let slack = watchdog.slacken();
    if let Err(error) = &slack {
        println!("the hardware watchdog could not be slackened ({error}); restarting anyway");
    }
    let pid = reader.start(std::time::Duration::from_secs(45))?;
    drop(slack);
    match watchdog.arm() {
        Ok(()) => {}
        Err(error) => println!(
            "the hardware watchdog could not be armed ({error}); it returns on the next reboot"
        ),
    }
    // A session that died without cleaning up also left the freeze watchdog
    // suspended. Putting it back is part of recovery, not an afterthought.
    match kobo_hal::supervisor::resume_with(reader.environment("DBUS_SESSION_BUS_ADDRESS")) {
        Ok(()) => println!("reader restarted as pid {pid}; freeze watchdog resumed"),
        Err(error) => println!(
            "reader restarted as pid {pid}, but the freeze watchdog could not be resumed ({error}); it returns on the next reboot"
        ),
    }
    println!("{}", complete_recovery(state, light_recovery)?);
    Ok(())
}

#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
fn complete_recovery(state: &Path, light: Result<(), String>) -> Result<String, String> {
    light.map_err(|error| {
        format!(
            "the reader is running, but {error}; recovery state retained at {}",
            state.display()
        )
    })?;
    Ok(clear_session_files(state))
}

/// Removes what a session that died without cleaning up left behind.
///
/// Recovery is not finished when the reader is running again; it is finished
/// when the device looks like nothing happened. A killed session leaves its
/// state directory, its heartbeat and its socket in `/tmp`, and while tmpfs
/// clears them at the next boot, "no leftovers in `/tmp`" is one of the four
/// things checked after every session on this device, and a leftover heartbeat
/// is indistinguishable from a session still in progress.
///
/// Only paths derived from the directory the caller named are touched, and
/// only after the reader is confirmed running, so a failed restart leaves
/// everything in place for the next attempt.
/// Only reachable through the reader restart today, which is a device build,
/// but its tests run everywhere, so a default build compiles it unused.
#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
fn clear_session_files(state: &Path) -> String {
    let mut removed = Vec::new();
    let mut failed = Vec::new();
    let mut discard = |path: PathBuf, directory: bool| {
        if !path.exists() {
            return;
        }
        let outcome = if directory {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        match outcome {
            Ok(()) => removed.push(path),
            Err(error) => failed.push(format!("{}: {error}", path.display())),
        }
    };
    for suffix in ["beat", "sock", "cancel"] {
        let mut sidecar = state.as_os_str().to_owned();
        sidecar.push(format!(".{suffix}"));
        discard(PathBuf::from(sidecar), false);
    }
    discard(state.to_path_buf(), true);
    if failed.is_empty() {
        format!("cleared {} leftover session files", removed.len())
    } else {
        format!(
            "cleared {} leftover session files, but {} could not be removed ({}); \
             they are in tmpfs and go at the next reboot",
            removed.len(),
            failed.len(),
            failed.join(", ")
        )
    }
}

fn print_safety_state() {
    let write_unlocked = env::var_os("KOBO_DEVICE_WRITE_UNLOCK").is_some();
    println!("kobod {}", env!("CARGO_PKG_VERSION"));

    let profile_id = kobo_hal::probe_device()
        .ok()
        .and_then(|snapshot| kobo_profile::identify_profile(&snapshot))
        .map_or("unknown", |profile| profile.id);

    println!("profile: {profile_id}");
    println!("device-write compiled: {}", cfg!(feature = "device-write"));
    println!("device-write unlocked: {write_unlocked}");
    println!(
        "hardware ownership: {}",
        if cfg!(feature = "device-write") {
            "available with --present and the session unlock"
        } else {
            "disabled"
        }
    );
    if write_unlocked {
        eprintln!(
            "hardware writes remain blocked until physical recovery and smoke-test gates pass"
        );
    }
}

fn serve_simulation(socket_path: &Path, frame_path: &Path) -> Result<(), Box<dyn Error>> {
    validate_simulation_paths(socket_path, frame_path)?;
    // Without this the preview renders in the built-in bitmap fallback, which
    // is uppercase-only and fixed width, so every line break, page count and
    // paragraph height in the picture belongs to a panel nobody has. The
    // preview exists to be looked at; a preview drawn in the wrong face is
    // worse than none, because it is believed.
    let metrics = crate::device_metrics();
    let _ = kobo_text::install(metrics);
    // The same owner trust roots the device loads, from the host's own
    // directory, so an application developed against a local daemon works
    // here before it is ever staged on a reader.
    let trusted = kobo_net::trust_owner_roots_from_dir(&host_trust_directory());
    if trusted > 0 {
        println!("owner trust roots installed: {trusted}");
    }
    if socket_path.exists() {
        return Err(format!("socket already exists: {}", socket_path.display()).into());
    }
    let listener = channel::Listener::bind(socket_path)?;
    // The Unix socket needs owner-only mode bits; the Windows address file
    // inherits the user profile ACL (see kobo_protocol::channel).
    #[cfg(unix)]
    fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))?;
    let _socket_guard = SocketGuard(socket_path.to_owned());
    println!("simulation socket ready: {}", socket_path.display());

    let mut stream = listener.accept()?;
    let hello = kobo_protocol::read_from(&mut stream)?;
    let Message::Hello { name } = hello.message else {
        return Err("first application message must be Hello".into());
    };
    println!("application connected: {name}");
    kobo_protocol::write_to(
        &mut stream,
        &Frame {
            version: hello.version,
            request_id: hello.request_id,
            message: Message::Welcome {
                colour_panel: simulated_appearance() == kobo_ui::Appearance::Colour,
                width: u16::try_from(metrics.width)?,
                height: u16::try_from(metrics.height)?,
                pixels_per_inch: u16::try_from(metrics.pixels_per_inch)?,
                text_scale: metrics.text_scale,
            },
        },
    )?;
    serve_application(&mut stream, frame_path, &name, metrics, hello.version)
}

/// Where a host runtime looks for owner-installed TLS trust roots.
///
/// One fixed place, `~/.config/kobo/trust`, mirroring where the CLI keeps
/// host-side credentials, so `kobo-sidekick init` can drop a certificate in
/// and every host runtime finds it without being told.
fn host_trust_directory() -> PathBuf {
    kobo_abi::home_directory().map_or_else(
        || PathBuf::from(".kobo-trust"),
        |home| home.join(".config").join("kobo").join("trust"),
    )
}

fn host_dictionary_directory() -> PathBuf {
    kobo_abi::home_directory().map_or_else(
        || PathBuf::from(".kobo-dictionaries"),
        |home| home.join(".config").join("kobo").join("dictionaries"),
    )
}

fn host_app_data_root(name: &str) -> PathBuf {
    std::env::temp_dir().join("cobalt-host-data").join(name)
}

fn valid_app_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn host_secret_directory() -> PathBuf {
    std::env::temp_dir().join("cobalt-host-secrets")
}

#[derive(Default)]
struct PreviewState {
    orientation: kobo_ui::Orientation,
    latest: Option<(Screen, kobo_ui::Chrome)>,
}

impl PreviewState {
    fn remember(&mut self, screen: Screen, chrome: kobo_ui::Chrome) {
        self.latest = Some((screen, chrome));
    }
}

fn apply_preview_orientation<E>(
    preview: &mut PreviewState,
    requested: kobo_ui::Orientation,
    rewrite: impl FnOnce(&Screen, &kobo_ui::Chrome, kobo_ui::Orientation) -> Result<(), E>,
) -> Result<(), E> {
    if preview.orientation == requested {
        return Ok(());
    }
    preview.orientation = requested;
    if let Some((screen, chrome)) = preview.latest.as_ref() {
        rewrite(screen, chrome, requested)?;
    }
    Ok(())
}

#[allow(
    clippy::too_many_lines,
    reason = "one arm per message type; splitting the dispatch hides it"
)]
fn serve_application(
    stream: &mut channel::Stream,
    frame_path: &Path,
    name: &str,
    metrics: kobo_ui::DisplayMetrics,
    peer_version: u8,
) -> Result<(), Box<dyn Error>> {
    if !valid_app_name(name) {
        return Err("SDK application name is not a safe data directory name".into());
    }
    // In simulation the daemon owns no hardware, so every hardware-touching
    // request is answered honestly rather than pretended.
    let mut services = DeviceServices::simulated();
    let dictionaries = services.load_dictionaries(&host_dictionary_directory());
    println!("offline dictionaries loaded: {dictionaries}");
    // There is no bezel here to hold a magnet against, so the state the hall
    // sensor reports is set on the way in. Without this the second half of
    // every cover-aware screen is unreachable off hardware.
    services.set_magnet(matches!(
        std::env::var("KOBO_MAGNET").as_deref(),
        Ok("1" | "present")
    ));
    // A real network backend, and the same placeholder grant the panel
    // runtime uses. Without the grant the backend could never run, so this
    // path claimed to be the real runtime while refusing every request an
    // application made.
    let app_data_root = host_app_data_root(name);
    let secrets = host_secret_directory();
    let credential_app = name.to_owned();
    let tasks = std::sync::Arc::new(std::sync::Mutex::new(
        TaskRunner::simulated(&app_data_root)
            .with_fetch(std::sync::Arc::new(kobo_net::fetch_from_controlled))
            .with_post(std::sync::Arc::new(kobo_net::post_controlled))
            .with_exchanges(std::sync::Arc::new(kobo_net::exchange_framed))
            .with_sockets(std::sync::Arc::new(kobo_net::sockets::greet))
            .for_app(name)
            .with_line_streams(std::sync::Arc::new(kobo_net::LineStreams::default()))
            .with_app_secrets(&secrets, name)
            .with_credential_policy(std::sync::Arc::new(
                move |credential, url, usage, body, content_type, server| {
                    kobo_policy::credentials::allowed_request_with_server(
                        &credential_app,
                        credential,
                        url,
                        usage,
                        body,
                        content_type,
                        server,
                    )
                },
            ))
            .with_capabilities([kobo_policy::Capability::Network]),
    ));
    // Outcomes are delivered from their own thread. This loop blocks on the
    // application's socket, so draining after a message meant a request that
    // took two seconds arrived only when the developer next tapped something,
    // and an application that taps nothing while it waits, which is every
    // application that opens with a request, waited forever. Refusals were
    // instant, which is exactly why nothing noticed.
    let writer = std::sync::Arc::new(std::sync::Mutex::new(stream.try_clone()?));
    {
        let draining = std::sync::Arc::clone(&tasks);
        let writer = std::sync::Arc::clone(&writer);
        std::thread::spawn(move || deliver_outcomes(&draining, &writer, peer_version));
    }
    let store = kobo_policy::store::Store::new(std::env::temp_dir().join("cobalt-host-state"));
    let shelf = kobo_policy::shelf::Shelf::new(app_data_root);
    let mut pictures = kobo_ui::PictureCache::default();
    let mut preview = PreviewState::default();
    loop {
        let frame = kobo_protocol::read_from(stream)?;
        match frame.message {
            Message::SetScreen(screen) => {
                // Per screen, as the device does it: a book is drawn
                // without a band and everything else with one.
                let chrome = simulated_chrome(name, &screen);
                write_screen(
                    frame_path,
                    &screen,
                    &chrome,
                    name,
                    &pictures,
                    preview.orientation,
                )?;
                preview.remember(screen, chrome);
            }
            // Accepted and never answered with a key: a host socket has no
            // keyboard of the reader's to listen to. A sideways turn is
            // accepted too: the preview draws the logical page, which lies
            // the same whichever way the reader would turn it.
            Message::ListenForKeys { .. } | Message::TurnSideways { .. } => {}
            // Answered as a reader with no sensor answers: nothing here
            // can say which way up a host socket is being held.
            Message::WatchOrientation { watching } => {
                if watching {
                    write_shared(
                        &writer,
                        &Frame {
                            version: peer_version,
                            request_id: 0,
                            message: Message::Held { orientation: None },
                        },
                    )?;
                }
            }
            Message::SetOrientation(requested) => {
                apply_preview_orientation(
                    &mut preview,
                    requested,
                    |screen, chrome, orientation| {
                        write_screen(frame_path, screen, chrome, name, &pictures, orientation)
                    },
                )?;
            }
            Message::PutPicture {
                handle,
                width,
                height,
                format,
                pixels,
            } => match pictures.put_report_with(handle, width, height, format, pixels) {
                None => println!("picture {} refused", handle.0),
                Some(evicted) if !evicted.is_empty() => {
                    println!("picture {} evicted {evicted:?}", handle.0);
                }
                Some(_) => {}
            },
            Message::BeginPicture {
                handle,
                width,
                height,
                format,
            } => {
                if !pictures.begin_upload_with(handle, width, height, format) {
                    println!("picture {} upload refused", handle.0);
                }
            }
            Message::PictureChunk {
                handle,
                offset,
                pixels,
            } => {
                if !pictures.upload_chunk(
                    handle,
                    usize::try_from(offset).unwrap_or(usize::MAX),
                    &pixels,
                ) {
                    println!("picture {} chunk refused", handle.0);
                }
            }
            Message::CommitPicture { handle } => match pictures.commit_upload(handle) {
                None => println!("picture {} commit refused", handle.0),
                Some(evicted) if !evicted.is_empty() => {
                    println!("picture {} evicted {evicted:?}", handle.0);
                }
                Some(_) => {}
            },
            Message::DropPicture { handle } => pictures.remove(handle),
            Message::PutFont {
                handle,
                name,
                bytes,
            } => match kobo_text::BookFont::from_bytes(&bytes, &name, metrics) {
                Ok(font) => kobo_ui::put_book_typesetter(handle, Box::new(font)),
                Err(error) => println!("font {} refused: {error}", handle.0),
            },
            Message::DropFont { handle } => kobo_ui::drop_book_typesetter(handle),
            // This path renders one application to a file and owns no panel to
            // hand over, so the request is reported rather than performed.
            Message::Launch { name } => println!("launch requested: {name}"),
            Message::Log { level, message } => log_app(level, &message),
            Message::DeviceRequest(request) => {
                let result = kobo_policy::credentials::handle_install(&secrets, name, &request)
                    .unwrap_or_else(|| services.handle(request.clone()));
                println!("device request {request:?} -> {result:?}");
                write_shared(
                    &writer,
                    &Frame {
                        version: frame.version,
                        request_id: frame.request_id,
                        message: Message::DeviceResult(result),
                    },
                )?;
            }
            Message::Spawn { task, work } => {
                let submitted = tasks
                    .lock()
                    .map_err(|_| "the task lock was poisoned")?
                    .submit(task, work);
                if let Err(reason) = submitted {
                    println!("task {} refused: {reason:?}", task.0);
                    if let Some(outcome) = reason.outcome() {
                        write_shared(
                            &writer,
                            &Frame {
                                version: frame.version,
                                request_id: frame.request_id,
                                message: Message::TaskOutcome { task, outcome },
                            },
                        )?;
                    }
                }
            }
            Message::StoreRequest(request) => {
                let result = shelf
                    .handle(&request)
                    .unwrap_or_else(|| store.handle(&request));
                write_shared(
                    &writer,
                    &Frame {
                        version: frame.version,
                        request_id: frame.request_id,
                        message: Message::StoreResult(result),
                    },
                )?;
            }
            // This path renders to a file and has no reader at a keyboard, so
            // there is nothing a terminal could usefully be attached to. It is
            // refused rather than opened, because a build performs only what
            // it has a backend for and a silently ignored request would leave
            // the application waiting for output forever.
            Message::ShellRequest(_) => write_shared(
                &writer,
                &Frame {
                    version: frame.version,
                    request_id: frame.request_id,
                    message: Message::ShellEvent(kobo_protocol::ShellEvent::Refused(
                        kobo_protocol::ShellError::Unavailable,
                    )),
                },
            )?,
            Message::Cancel { task } => tasks
                .lock()
                .map_err(|_| "the task lock was poisoned")?
                .cancel(task),
            Message::Exit => {
                // Nothing an application started may outlive it.
                tasks
                    .lock()
                    .map_err(|_| "the task lock was poisoned")?
                    .shutdown();
                return Ok(());
            }
            Message::Hello { .. }
            | Message::Welcome { .. }
            | Message::Action { .. }
            | Message::TextHold { .. }
            | Message::TextSweep { .. }
            | Message::TaskOutcome { .. }
            | Message::DeviceResult(_)
            | Message::StoreResult(_)
            | Message::Lifecycle(_)
            | Message::PrepareSuspend { .. }
            | Message::SuspendReady { .. }
            | Message::Resume { .. }
            | Message::ScheduledWake { .. }
            | Message::CoverChanged { .. }
            | Message::PageTurn { .. }
            | Message::Key(_)
            | Message::Held { .. }
            | Message::Notices(_)
            | Message::OpenDocument { .. }
            | Message::ShellEvent(_) => {
                return Err("application sent a daemon-only message".into());
            }
        }
    }
}

/// Writes one frame to the application through the shared handle.
///
/// Every write goes through this, because the task thread and this loop both
/// write to the same socket and two frames interleaved on a stream protocol is
/// a stream that can never be read again.
fn write_shared(
    writer: &std::sync::Arc<std::sync::Mutex<channel::Stream>>,
    frame: &Frame,
) -> Result<(), Box<dyn Error>> {
    let mut stream = writer.lock().map_err(|_| "the writer lock was poisoned")?;
    kobo_protocol::write_to(&mut *stream, frame)?;
    Ok(())
}

/// Hands every finished task to the application, from its own thread.
fn deliver_outcomes(
    tasks: &std::sync::Arc<std::sync::Mutex<TaskRunner>>,
    writer: &std::sync::Arc<std::sync::Mutex<channel::Stream>>,
    peer_version: u8,
) {
    loop {
        let Ok(finished) = tasks.lock().map(|mut tasks| tasks.drain()) else {
            return;
        };
        for finished in finished {
            let Ok(mut stream) = writer.lock() else {
                return;
            };
            if kobo_protocol::write_to(
                &mut *stream,
                &Frame {
                    version: peer_version,
                    request_id: 0,
                    message: Message::TaskOutcome {
                        task: finished.task,
                        outcome: finished.outcome,
                    },
                },
            )
            .is_err()
            {
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The chrome an application would be given on a device, in simulation.
///
/// The launcher is home, so it has nowhere to go back to; everything else was
/// opened from it and does. The panel runtime decides this by comparing paths,
/// which a simulation running one application from a target directory has no
/// equivalent of, so it goes by the name the application introduced itself
/// with, the same name the launcher uses.
///
/// The band is here for the same reason the way back is: the device draws one
/// on every screen that is not a book, so a simulation without one is a
/// simulation of a screen that does not exist. It was missing, and it hid a
/// layout fault that put the first row of the launcher's grid underneath the
/// title on real hardware while every frame rendered here looked right.
fn simulated_chrome(name: &str, screen: &Screen) -> kobo_ui::Chrome {
    kobo_ui::Chrome::for_screen(screen, name == HOME_APPLICATION, Some(simulated_status()))
        .with_appearance(simulated_appearance())
        .with_scheme(simulated_scheme())
}

/// Light on dark when the simulation was asked for it, by the same variable
/// the simulator reads, so a frame rendered here and one captured there
/// agree. A reader decides this from its owner's choice and the sun; a
/// simulation is told, so its frames do not change with the hour.
fn simulated_scheme() -> kobo_ui::Scheme {
    if env::var("KOBO_SIM_SCHEME").is_ok_and(|word| word.trim() == "dark") {
        kobo_ui::Scheme::Dark
    } else {
        kobo_ui::Scheme::Light
    }
}

/// Colour when the simulated reader's panel has it, so a frame written for a
/// Clara Colour shows the bar and controls that reader would show, and one
/// written for a Clara BW shows what it always did.
fn simulated_appearance() -> kobo_ui::Appearance {
    let colour = env::var("KOBO_SIM_PROFILE").is_ok_and(|requested| {
        kobo_profile::SUPPORTED_PROFILES
            .iter()
            .any(|profile| profile.id == requested && profile.colour_panel)
    });
    if colour {
        kobo_ui::Appearance::Colour
    } else {
        kobo_ui::Appearance::Grey
    }
}

/// Everything the band shows, invented and fixed.
///
/// Fixed rather than read from the host, because a frame that changes with the
/// clock is a frame nobody can compare against the last one, and the point of
/// the band being here is that it occupies the room it occupies, not that it
/// says anything true. Deliberately not round numbers, so nobody mistakes a
/// simulated reading for a real one.
fn simulated_status() -> kobo_ui::Status {
    // Bluetooth on, so the simulator draws the mark and a layout fault beside
    // the radio shows up here rather than only on hardware with headphones
    // paired.
    kobo_ui::Status::standard(
        "09:41",
        Some(kobo_ui::Percent::new(72)),
        false,
        kobo_ui::Signal::Strong,
        true,
    )
}

/// The application that is home, and so has no way back to draw.
const HOME_APPLICATION: &str = "launcher";

fn write_screen(
    path: &Path,
    screen: &Screen,
    chrome: &kobo_ui::Chrome,
    name: &str,
    pictures: &dyn kobo_ui::Pictures,
    orientation: kobo_ui::Orientation,
) -> Result<(), Box<dyn Error>> {
    let mut surface = Surface::new(
        usize::try_from(crate::device_metrics().width)?,
        usize::try_from(crate::device_metrics().height)?,
    );
    // The same two steps the device takes, in the same order, because a
    // preview drawn with different chrome is a preview of a screen that will
    // never exist. Rendering with &Chrome::default() here meant the way back
    // was the one part of every screen that could not be looked at without a
    // reader, and it is the part that traps somebody when it is missing.
    let screen = kobo_ui::ensure_way_back(screen.clone(), chrome, name);
    let metrics = crate::device_metrics();
    // The same reason as on the device: the typeface sets at the ambient
    // scale, so a preview of a screen that asked for larger prose has to say
    // so or it is a preview of a screen nobody will see. The interface around
    // the prose keeps the reader's own size either way.
    kobo_ui::set_text_scale(metrics.text_scale);
    kobo_ui::set_reading_scale(screen.text_scale.unwrap_or(metrics.text_scale));
    kobo_ui::render_oriented(
        &screen,
        &metrics,
        chrome,
        pictures,
        &mut surface,
        None,
        orientation,
    );

    let temporary = path.with_extension(format!("raw.tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(&surface.pixels)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    println!("rendered screen {} to {}", screen.id, path.display());
    Ok(())
}

fn log_app(level: LogLevel, message: &str) {
    let message = message.replace(['\r', '\n'], " ");
    println!("app {level:?}: {message}");
    // An application logs to explain itself, and the times it most needs to be
    // believed are the times it took the reader down with it. Standard output
    // does not survive that, so anything an application says goes to the black
    // box as well; it is a no-op unless the trace is on.
    #[cfg(feature = "device-write")]
    crate::blackbox::trace(&format!("app {level:?}: {message}"));
}

fn validate_simulation_paths(socket: &Path, frame: &Path) -> Result<(), Box<dyn Error>> {
    let socket_parent = socket.parent().ok_or("simulation socket needs a parent")?;
    let frame_parent = frame.parent().ok_or("simulation frame needs a parent")?;
    if socket_parent != frame_parent {
        return Err("simulation socket and frame must share a private directory".into());
    }
    let parent = socket_parent.canonicalize()?;
    let temporary_root = env::temp_dir().canonicalize()?;
    if !parent.starts_with(&temporary_root)
        || !parent
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("kobo-sim-"))
    {
        return Err("simulation directory must be a kobo-sim-* directory under temp".into());
    }
    // Mode-bit privacy is a Unix check; on Windows the directory inherits
    // the user profile ACL, which is the same account boundary.
    #[cfg(unix)]
    {
        let mode = fs::metadata(&parent)?.permissions().mode();
        if mode & 0o077 != 0 {
            return Err("simulation directory must not be accessible by group or others".into());
        }
    }
    if frame.exists() {
        return Err(format!("frame already exists: {}", frame.display()).into());
    }
    Ok(())
}

struct SocketGuard(PathBuf);

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Where Cobalt lives on a reader.
const COBALT_FOLDER: &str = "/mnt/onboard/.adds/cobalt";

/// How long the running Cobalt is given to make the check: its next look
/// for an ask, then the release list over the reader's Wi-Fi.
const UPDATE_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
const UPDATE_ANSWER_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// [`update_now`] for the Cobalt installed on this reader.
fn update_now_on_this_reader() -> Result<(), Box<dyn Error>> {
    update_now(
        Path::new(COBALT_FOLDER),
        UPDATE_ANSWER_WAIT,
        UPDATE_ANSWER_POLL,
    )
    .map_err(Into::into)
}

/// `kobod --update-now`: asks the running session to check for a newer
/// Cobalt and prints its answer as one line, `current VERSION` or `found
/// VERSION`.
///
/// Everything an update does stays where it was. The session makes the
/// check, and what it finds is downloaded and staged by the path every
/// background update takes, when the panel has been quiet, to run from the
/// next start. So this is safe to ask at any time. Asked again before that
/// start, the same release is staged over itself, as the session's own
/// recheck does.
fn update_now(
    root: &Path,
    wait: std::time::Duration,
    poll: std::time::Duration,
) -> Result<(), String> {
    use crate::autoupdate::{self, Answer};
    let name = autoupdate::ask(root)
        .map_err(|_| "The reader's storage could not be written.".to_owned())?;
    let asked = std::time::Instant::now();
    loop {
        match autoupdate::answered(root, &name) {
            Some(Answer::Failed(why)) => {
                return Err(format!("Cobalt could not check for an update: {why}."))
            }
            Some(answer) => {
                println!("{}", answer.line());
                return Ok(());
            }
            None => {}
        }
        if asked.elapsed() >= wait {
            // Not left for a session started later to act on.
            autoupdate::withdraw(root, &name);
            return Err(
                "Cobalt did not answer. It checks for updates only while it is open on the reader."
                    .to_owned(),
            );
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests {

    /// A stand-in for the session's end of the developer socket, answering
    /// each connection in turn with the next of `answers` and returning the
    /// lines it was sent.
    #[cfg(unix)]
    fn developer_session(
        socket: &std::path::Path,
        answers: &'static [&'static str],
    ) -> std::thread::JoinHandle<Vec<String>> {
        use std::io::{BufRead, Write};
        let listener = std::os::unix::net::UnixListener::bind(socket).expect("a socket");
        std::thread::spawn(move || {
            answers
                .iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().expect("a connection");
                    let mut line = String::new();
                    std::io::BufReader::new(&stream)
                        .read_line(&mut line)
                        .expect("a command");
                    stream.write_all(answer.as_bytes()).expect("an answer");
                    line
                })
                .collect()
        })
    }

    #[cfg(unix)]
    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_developer_command_is_sent_as_one_line_and_its_answer_is_what_comes_back() {
        let folder = std::env::temp_dir().join(format!("cdev-ask-{}", std::process::id()));
        let _ignored = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a scratch folder");
        let socket = folder.join("d.sock");
        let session = developer_session(
            &socket,
            &[
                "ok\n",
                "ok screen 7 of todo, panel 1072 by 1448\nButton 1,2,3,4 41 Open\n.\n",
                "error Developer mode is off. Turn it on in Settings, About.\n",
                "ok screen 7 of todo, panel 1072 by 1448\nButton 1,2",
            ],
        );
        assert_eq!(
            super::developer_command(&words("tap 10,20"), &socket),
            Ok(String::new())
        );
        assert_eq!(
            super::developer_command(&words("screen"), &socket),
            Ok("screen 7 of todo, panel 1072 by 1448\nButton 1,2,3,4 41 Open".to_owned())
        );
        assert_eq!(
            super::developer_command(&words("key a b"), &socket),
            Err("Developer mode is off. Turn it on in Settings, About.".to_owned())
        );
        // A session that went away half way through an answer has not
        // answered, however much of one arrived.
        assert_eq!(
            super::developer_command(&words("screen"), &socket),
            Err("The reader's answer was cut short.".to_owned())
        );
        assert_eq!(
            session.join().expect("the session"),
            ["tap 10,20\n", "screen\n", "key a b\n", "screen\n"]
        );
        let _ignored = std::fs::remove_dir_all(folder);
    }

    #[cfg(unix)]
    #[test]
    fn a_developer_command_with_no_session_to_hear_it_says_cobalt_is_not_running() {
        let folder = std::env::temp_dir().join(format!("cdev-none-{}", std::process::id()));
        let _ignored = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a scratch folder");
        let socket = folder.join("d.sock");
        let not_running = "Cobalt is not running on this reader, so there is nothing to drive. \
                           Open Cobalt and try again.";
        assert_eq!(
            super::developer_command(&words("screen"), &socket),
            Err(not_running.to_owned())
        );
        // What a session that ended leaves behind: the name, with nobody
        // listening on it.
        drop(std::os::unix::net::UnixListener::bind(&socket).expect("a socket"));
        assert_eq!(
            super::developer_command(&words("screen"), &socket),
            Err(not_running.to_owned())
        );
        assert!(super::developer_command(&[], &socket)
            .unwrap_err()
            .starts_with("--dev takes a command"));
        assert_eq!(
            super::developer_command(&["key".to_owned(), "a\nscreen".to_owned()], &socket),
            Err("A command is plain words on one line.".to_owned())
        );
        let _ignored = std::fs::remove_dir_all(folder);
    }

    fn update_root(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("kobod-update-now-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a scratch folder");
        root
    }

    #[test]
    fn asking_for_an_update_waits_for_the_sessions_answer_and_passes_it_on() {
        use crate::autoupdate::{self, Answer};
        use std::time::Duration;
        let root = update_root("answered");
        let session = {
            let root = root.clone();
            std::thread::spawn(move || {
                // The session's checker: it finds the ask at its next look.
                let asks = loop {
                    let asks = autoupdate::take_asks(&root);
                    if !asks.is_empty() {
                        break asks;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                };
                autoupdate::answer(&root, &asks[0], &Answer::Found("0.3.74".to_owned()));
            })
        };
        let asked = super::update_now(&root, Duration::from_secs(20), Duration::from_millis(5));
        session.join().expect("the session");
        assert_eq!(asked, Ok(()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn asking_with_no_cobalt_open_gives_up_and_leaves_no_ask_behind() {
        use std::time::Duration;
        let root = update_root("silent");
        let refused = super::update_now(&root, Duration::from_millis(60), Duration::from_millis(5))
            .expect_err("nobody answered");
        assert!(refused.contains("only while it is open"), "{refused}");
        assert!(
            crate::autoupdate::take_asks(&root).is_empty(),
            "the ask was withdrawn"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_retry_waits_for_its_own_answer_and_not_the_late_one_to_the_ask_before() {
        use crate::autoupdate::{self, Answer};
        use std::time::Duration;
        let root = update_root("retry");
        // The first ask was taken, and its asker gave up before the check
        // it started had finished.
        let first = autoupdate::ask(&root).expect("asked");
        assert_eq!(autoupdate::take_asks(&root), vec![first.clone()]);
        autoupdate::withdraw(&root, &first);
        let late = {
            let root = root.clone();
            std::thread::spawn(move || {
                // That check finishes while the retry waits, and no session
                // takes the retry's ask.
                std::thread::sleep(Duration::from_millis(20));
                autoupdate::answer(&root, &first, &Answer::Found("0.3.74".to_owned()));
            })
        };
        let retry = super::update_now(&root, Duration::from_millis(300), Duration::from_millis(5));
        late.join().expect("the late answer");
        let refused = retry.expect_err("nobody answered the retry");
        assert!(refused.contains("only while it is open"), "{refused}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_check_that_failed_is_an_error_in_the_sessions_words() {
        use crate::autoupdate::{self, Answer};
        use std::time::Duration;
        let root = update_root("failed");
        let session = {
            let root = root.clone();
            std::thread::spawn(move || {
                let asks = loop {
                    let asks = autoupdate::take_asks(&root);
                    if !asks.is_empty() {
                        break asks;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                };
                autoupdate::answer(
                    &root,
                    &asks[0],
                    &Answer::Failed("the list of releases could not be read".to_owned()),
                );
            })
        };
        let refused = super::update_now(&root, Duration::from_secs(20), Duration::from_millis(5))
            .expect_err("the check failed");
        session.join().expect("the session");
        assert_eq!(
            refused,
            "Cobalt could not check for an update: the list of releases could not be read."
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn host_file_task_roots_are_private_per_app() {
        assert_ne!(
            super::host_app_data_root("nonograms"),
            super::host_app_data_root("panels")
        );
        assert!(super::valid_app_name("nonograms"));
        assert!(!super::valid_app_name("../panels"));
    }

    #[test]
    fn host_secret_installation_replaces_without_exposing_a_partial_file() {
        let directory =
            std::env::temp_dir().join(format!("cobalt-host-secret-test-{}", std::process::id()));
        let _ignored = std::fs::remove_dir_all(&directory);
        kobo_policy::credentials::install_app_secret(
            &directory,
            "zotero-reader",
            "zotero",
            "first",
        )
        .expect("install secret");
        kobo_policy::credentials::install_app_secret(
            &directory,
            "zotero-reader",
            "zotero",
            "second",
        )
        .expect("replace secret");
        assert_eq!(
            std::fs::read(directory.join("apps/zotero-reader/zotero")).expect("read secret"),
            b"second"
        );
        assert!(!directory.join("apps/zotero-reader/.zotero.new").exists());
        let _ignored = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn an_elipsa_session_keeps_its_verified_metrics_without_another_probe() {
        let ambient = kobo_ui::DisplayMetrics {
            text_scale: kobo_ui::TextScale::Large,
            ..kobo_ui::CLARA_BW_METRICS
        };
        let metrics = super::metrics_for_profile(&kobo_profile::ELIPSA_2E_389, ambient)
            .expect("the supported profile fits layout coordinates");
        assert_eq!(metrics.width, 1404);
        assert_eq!(metrics.height, 1872);
        // The panel is 227 pixels to the inch; a ten inch reader is laid out
        // a quarter larger than life.
        assert_eq!(metrics.pixels_per_inch, 284);
        assert_eq!(metrics.text_scale, kobo_ui::TextScale::Large);
    }

    fn plain() -> kobo_ui::Screen {
        kobo_ui::Screen::new(1, Vec::new())
    }

    fn book() -> kobo_ui::Screen {
        let mut screen = plain();
        screen.reading = true;
        screen
    }

    #[test]
    fn orientation_only_change_rewrites_the_latest_preview_immediately() {
        let screen = plain();
        let chrome = super::simulated_chrome("terminal", &screen);
        let mut preview = super::PreviewState::default();
        preview.remember(screen.clone(), chrome.clone());
        let mut rewrites = Vec::new();

        super::apply_preview_orientation(
            &mut preview,
            kobo_ui::Orientation::Landscape,
            |retained, retained_chrome, orientation| {
                rewrites.push((retained.id, retained_chrome.back, orientation));
                Ok::<(), ()>(())
            },
        )
        .expect("rewrite landscape preview");
        assert_eq!(
            rewrites,
            vec![(screen.id, chrome.back, kobo_ui::Orientation::Landscape)]
        );

        super::apply_preview_orientation(
            &mut preview,
            kobo_ui::Orientation::Landscape,
            |_, _, _| {
                rewrites.push((0, false, kobo_ui::Orientation::Portrait));
                Ok::<(), ()>(())
            },
        )
        .expect("unchanged orientation");
        assert_eq!(rewrites.len(), 1, "unchanged orientation rewrote preview");
    }

    #[test]
    fn everything_but_the_home_screen_is_given_a_way_back() {
        // Without this the simulation drew every screen with no way back,
        // which is the one defect that leaves somebody stuck on a reader and
        // was the only part of a screen that could not be checked without one.
        assert!(!super::simulated_chrome("launcher", &plain()).back);
        for name in ["rss", "hn", "gutenbird", "todo", "terminal"] {
            assert!(
                super::simulated_chrome(name, &plain()).back,
                "{name} had no way back"
            );
        }
    }

    #[test]
    fn simulation_draws_the_band_the_device_draws() {
        // The simulator drew no band at all, so every frame checked here was a
        // frame of a screen the device never shows -- and a band of zero
        // height made a layout fault that only exists with one invisible. The
        // launcher's first row of tiles was drawn underneath its own title on
        // real hardware while this looked perfect.
        assert!(super::simulated_chrome("rss", &plain()).status.is_some());
        // Except over a book, which is where the device withholds it too.
        assert!(super::simulated_chrome("gutenbird", &book())
            .status
            .is_none());
    }

    #[test]
    fn an_application_with_no_bar_of_its_own_is_given_one_to_go_back_from() {
        let bare = kobo_ui::Screen::new(1, Vec::new());
        assert!(bare.top_bar.is_none());
        let chrome = super::simulated_chrome("rss", &bare);
        let fixed = kobo_ui::ensure_way_back(bare, &chrome, "Feeds");
        assert_eq!(
            fixed.top_bar.expect("a bar to hold the way back").title,
            "Feeds"
        );
    }

    #[test]
    fn the_home_screen_is_not_given_a_bar_it_did_not_ask_for() {
        let bare = kobo_ui::Screen::new(1, Vec::new());
        let chrome = super::simulated_chrome("launcher", &bare);
        let left = kobo_ui::ensure_way_back(bare, &chrome, "Cobalt");
        assert!(left.top_bar.is_none());
    }
    #[cfg(unix)]
    use super::validate_simulation_paths;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[cfg(feature = "device-write")]
    #[test]
    fn provisional_sessions_record_a_reboot_before_takeover() {
        let root = std::env::temp_dir().join(format!("cobalt-provisional-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let marker = root.join(super::PROVISIONAL_REBOOT);
        super::record_provisional_reboot(&root, &kobo_profile::FORMA_377).unwrap();
        assert!(!marker.exists());
        let profile = kobo_profile::DeviceProfile {
            id: kobo_profile::provisional::PROVISIONAL_ID,
            device_code: 380,
            ..kobo_profile::FORMA_377
        };
        super::record_provisional_reboot(&root, &profile).unwrap();
        assert!(marker.is_file());
        super::clear_session_files(&root);
        assert!(!marker.exists());
    }

    /// Killing the daemon outright brought the reader back on hardware and
    /// left the session directory, its heartbeat and its socket in `/tmp`. A
    /// stale heartbeat is indistinguishable from a session in progress, so
    /// recovery has to sweep up after itself.
    #[cfg(feature = "device-write")]
    #[test]
    fn recovery_sweeps_up_what_a_killed_session_left_behind() {
        let state = std::env::temp_dir().join(format!("kobo-clear-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        fs::create_dir(&state).expect("create the session directory");
        fs::write(state.join("argv"), b"nickel").expect("write a session file");
        let sidecars = ["beat", "sock", "cancel"].map(|suffix| {
            let mut path = state.as_os_str().to_owned();
            path.push(format!(".{suffix}"));
            std::path::PathBuf::from(path)
        });
        for sidecar in &sidecars {
            fs::write(sidecar, b"1").expect("write a sidecar");
        }

        let report = super::clear_session_files(&state);

        assert!(!state.exists(), "the session directory survived: {report}");
        for sidecar in &sidecars {
            assert!(
                !sidecar.exists(),
                "{} survived: {report}",
                sidecar.display()
            );
        }
        assert!(report.contains("cleared 4"), "unexpected report: {report}");
        // Recovery runs on every abnormal exit, including ones that already
        // cleaned up, so a second sweep has to be silent rather than an error.
        assert!(super::clear_session_files(&state).contains("cleared 0"));
    }

    #[test]
    fn a_failed_light_restore_retains_the_original_recovery_record() {
        let root = std::env::temp_dir().join(format!(
            "cobalt-light-recovery-failed-{}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("frontlight"), b"original fixture record").unwrap();
        let error =
            super::complete_recovery(&root, Err("driver range changed".into())).unwrap_err();
        assert!(error.contains("the reader is running"));
        assert_eq!(
            fs::read(root.join("frontlight")).unwrap(),
            b"original fixture record"
        );
        assert!(super::complete_recovery(&root, Ok(()))
            .unwrap()
            .contains("cleared"));
        assert!(!root.exists());
    }

    // Mode-bit privacy checks are Unix-only; Windows validates paths
    // without them.
    #[cfg(unix)]
    #[test]
    fn simulation_paths_require_private_temp_directory() {
        let root = std::env::temp_dir().join(format!("kobo-sim-test-{}", std::process::id()));
        fs::create_dir(&root).expect("create private directory");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
            .expect("set private permissions");
        assert!(
            validate_simulation_paths(&root.join("kobod.sock"), &root.join("frame.raw")).is_ok()
        );
        assert!(validate_simulation_paths(
            &root.join("kobod.sock"),
            &std::env::temp_dir().join("other.raw")
        )
        .is_err());
        fs::remove_dir(root).expect("remove private directory");
    }
}
