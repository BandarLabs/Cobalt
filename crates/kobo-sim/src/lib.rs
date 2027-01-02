#![forbid(unsafe_code)]

//! Localhost-only browser simulator for Kobo monochrome and colour screens.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use kobo_protocol::channel;

mod activity;
mod app_store;
mod board_fixtures;
mod capture;
mod clock;
mod facts;
mod hardware;
mod input;
pub mod kaleido;
mod panel;
pub mod process;
mod radio;
pub mod runtime;
pub use capture::CaptureSource;
use panel::PanelPreview;

use kobo_policy::{shelf::Shelf, store::Store, DeviceServices, TaskRunner};
use kobo_profile::{DeviceProfile, PanelPose, CLARA_BW_391, SUPPORTED_PROFILES};
use kobo_protocol::{read_from, write_to, Frame, Lifecycle, Message};
use kobo_ui::{ActionId, DisplayMetrics, Node, NodeId, Screen, Surface};

const MAX_HTTP_HEADER: usize = 8 * 1024;

static OBSERVATION: LazyLock<Result<Option<kobo_profile::observation::Observation>, String>> =
    LazyLock::new(|| {
        let Some(path) = std::env::var_os("KOBO_SIM_OBSERVATION") else {
            return Ok(None);
        };
        let mut source = String::new();
        fs::File::open(path)
            .and_then(|file| {
                file.take(kobo_profile::observation::MAX_BYTES as u64 + 1)
                    .read_to_string(&mut source)
            })
            .map_err(|error| format!("read hardware observation: {error}"))?;
        kobo_profile::observation::Observation::parse(&source).map(Some)
    });

fn configured_profile() -> io::Result<&'static DeviceProfile> {
    let requested = match std::env::var("KOBO_SIM_PROFILE") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    };
    profile_from_observation(requested.as_deref(), observation()?)
}

fn observation() -> io::Result<Option<&'static kobo_profile::observation::Observation>> {
    OBSERVATION
        .as_ref()
        .map(Option::as_ref)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.clone()))
}

fn profile_from_observation(
    requested: Option<&str>,
    observation: Option<&kobo_profile::observation::Observation>,
) -> io::Result<&'static DeviceProfile> {
    let Some(observation) = observation else {
        return parse_profile(requested);
    };
    let profile = kobo_profile::identify_profile(&observation.snapshot).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "observation does not match a supported Cobalt profile",
        )
    })?;
    if requested.is_some_and(|id| id != profile.id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "requested profile does not match the hardware observation",
        ));
    }
    if profile.validate(&observation.snapshot).readiness == kobo_profile::Readiness::Rejected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "hardware observation geometry does not match its profile",
        ));
    }
    let framebuffer = observation.snapshot.framebuffer.as_ref().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "observation has no framebuffer",
        )
    })?;
    PanelPose::resolve(profile, framebuffer)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
    Ok(profile)
}
fn parse_profile(requested: Option<&str>) -> io::Result<&'static DeviceProfile> {
    match requested {
        None => Ok(&CLARA_BW_391),
        Some(id) => {
            SUPPORTED_PROFILES
                .iter()
                .copied()
                .find(|profile| profile.id == id)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput,
                format!("Unknown simulator profile {id:?}. Use a profile ID from kobo profiles."))
                })
        }
    }
}

/// How many settings the warmth of a simulated reader has, or `None` when
/// its profile maps no warmth.
///
/// Decided by the same profile fact the runtime reads on a device, so the
/// simulator refuses warmth on exactly the readers a device would, and a
/// page's words for a reader whose warmth cannot be set can be looked at
/// without one.
fn warmth_steps_for(profile: &DeviceProfile) -> Option<u8> {
    match profile.warmth {
        kobo_profile::Warmth::Unmapped => None,
        kobo_profile::Warmth::Balance { .. } => Some(kobo_policy::services::SIMULATED_WARMTH_STEPS),
    }
}

fn validate_configuration() -> io::Result<()> {
    configured_profile()?;
    match std::env::var("KOBO_TEXT_SCALE") {
        Ok(value) => validate_scale(&value)?,
        Err(std::env::VarError::NotPresent) => {}
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    }
    configured_backends()?;
    Ok(())
}

fn parse_backends(value: Option<&str>) -> io::Result<kobo_policy::Declared> {
    // These are the modeled services from Cobalt's existing runtime. Optional
    // audio, Bluetooth and power ownership need an explicit fixture. This is
    // a conservative development model, not a hardware observation.
    let value = value
        .unwrap_or("network,battery-read,frontlight-control,wifi-control,cover-sensor,library");
    kobo_policy::Declared::parse(value.split(',').filter(|name| !name.is_empty()))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
}

fn configured_backends() -> io::Result<kobo_policy::Declared> {
    match std::env::var("KOBO_SIM_BACKENDS") {
        Ok(value) => parse_backends(Some(&value)),
        Err(std::env::VarError::NotPresent) => match observation()? {
            Some(observation) => parse_backends(Some(&observation.available_backends.join(","))),
            None => parse_backends(None),
        },
        Err(error) => Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    }
}

fn validate_scale(value: &str) -> io::Result<()> {
    kobo_ui::TextScale::from_name(value).map(|_| ()).ok_or_else(||
        io::Error::new(io::ErrorKind::InvalidInput,
            format!("Unknown text size {value:?}. Use default, large, extra-large, or a supported percentage.")))
}

static PROFILE: LazyLock<&'static DeviceProfile> =
    LazyLock::new(|| configured_profile().expect("validate simulator profile before starting"));
/// The simulator asserts an orientation rather than observing one, because it
/// has no device. That is legitimate here and nowhere near a real framebuffer:
/// it means the browser exercises exactly the transform the selected profile
/// was measured at.
static POSE: LazyLock<PanelPose<'static>> = LazyLock::new(|| {
    observation().expect("validated observation").map_or_else(
        || PanelPose::reference(*PROFILE),
        |value| {
            PanelPose::resolve(
                *PROFILE,
                value
                    .snapshot
                    .framebuffer
                    .as_ref()
                    .expect("validated framebuffer"),
            )
            .expect("validated observation pose")
        },
    )
});

#[must_use]
pub fn selected_profile() -> &'static DeviceProfile {
    *PROFILE
}

/// The pixels one capture carries, and whether they are three bytes a pixel.
///
/// A colour panel's captures are in colour, because that is what the panel
/// shows: the ideal view is the renderer's own RGB, and the panel view is what
/// the filter makes of the last committed frame, residue and all, by the
/// model in [`kaleido`]. The greyscale panel view has sixteen levels, while
/// its ideal view retains the renderer's full range. The `/colour-capture`
/// endpoint returns renderer RGB on every profile, repeating luminance
/// across all three channels on greyscale readers.
fn panel_capture(panel: &PanelPreview, ideal: bool, renderer_rgb: bool) -> (Vec<u8>, bool) {
    if renderer_rgb || (ideal && PROFILE.colour_panel) {
        (panel.ideal_rgb(PROFILE.colour_panel), true)
    } else if PROFILE.colour_panel {
        (panel.panel_rgb(), true)
    } else {
        (panel.grey_frame(ideal), false)
    }
}

/// What the painter is told about the selected reader's panel.
fn profile_appearance() -> kobo_ui::Appearance {
    if PROFILE.colour_panel {
        kobo_ui::Appearance::Colour
    } else {
        kobo_ui::Appearance::Grey
    }
}

/// The variable that sets how the simulated reader shows its screens:
/// `dark` for light on dark, anything else for dark on light.
///
/// A reader takes this from its owner's choice in Settings and, on Auto,
/// from the sun. A simulation has neither a kept choice nor an evening, and
/// a frame that turned dark because the computer's clock passed sunset would
/// fail a check that passed at noon. So the simulation is told, once, and
/// holds that for the whole run.
pub const SCHEME_VARIABLE: &str = "KOBO_SIM_SCHEME";

/// Light or dark, as [`SCHEME_VARIABLE`] says.
fn profile_scheme() -> kobo_ui::Scheme {
    static SCHEME: std::sync::LazyLock<kobo_ui::Scheme> = std::sync::LazyLock::new(|| {
        if std::env::var(SCHEME_VARIABLE).is_ok_and(|word| word.trim() == "dark") {
            kobo_ui::Scheme::Dark
        } else {
            kobo_ui::Scheme::Light
        }
    });
    *SCHEME
}

fn profile_metrics() -> DisplayMetrics {
    DisplayMetrics::for_panel(
        i32::try_from(PROFILE.width).unwrap_or(i32::MAX),
        i32::try_from(PROFILE.height).unwrap_or(i32::MAX),
        i32::from(PROFILE.pixels_per_inch),
        kobo_ui::display_metrics_from_env().text_scale,
    )
}

/// The density an application is told to measure at: the one the simulator
/// lays out with, which on a larger reader is above the panel's own.
fn layout_density() -> u16 {
    u16::try_from(profile_metrics().pixels_per_inch).unwrap_or(u16::MAX)
}

/// The facts about the selected reader that its panel profile does not hold.
fn profile_facts() -> facts::Facts {
    facts::facts(PROFILE.id).expect("every supported profile states its hardware facts")
}

/// One radio for the whole simulated reader.
///
/// Process-wide rather than per application session, because a reader has
/// one radio: Settings joining a network must be what the next app sees, and
/// a fault imposed from the controls must reach whichever app is in front.
static RADIO: LazyLock<Mutex<radio::Radio>> =
    LazyLock::new(|| Mutex::new(radio::Radio::new(profile_facts().wifi_bands)));

fn physical_rect(orientation: kobo_ui::Orientation, rect: kobo_ui::Rect) -> kobo_ui::Rect {
    match orientation {
        kobo_ui::Orientation::Portrait => rect,
        kobo_ui::Orientation::Landscape => kobo_ui::Rect {
            x: profile_metrics()
                .width
                .saturating_sub(rect.y)
                .saturating_sub(rect.height),
            y: rect.x,
            width: rect.height,
            height: rect.width,
        },
    }
}

/// A deterministic failure mode selected from the simulator controls.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Scenario {
    #[default]
    Normal,
    /// The reader has no network at all.
    Offline,
    /// The reader has a network, but the host it wants does not answer.
    ///
    /// Separate from `Offline` because an app should say different things
    /// about the two, and a simulator that could only produce one of them
    /// would let an app ship having only been shown half the problem.
    HostDown,
    LowBattery,
    PermissionDenied,
    MissingSecret,
    NetworkTimeout,
    StorageFull,
    CachePressure,
}

impl Scenario {
    /// The scenario a session opens in.
    ///
    /// `KOBO_SIM_OFFLINE` used to remove the network backend, so a request
    /// came back refused and an app showed its "service refused" wording
    /// where an owner without Wi-Fi would see the offline one. Starting in
    /// the offline scenario fails each request the way a reader with no
    /// network does.
    fn starting() -> Self {
        if std::env::var_os(OFFLINE).is_some() {
            Self::Offline
        } else {
            Self::Normal
        }
    }

    const ALL: [Self; 9] = [
        Self::Normal,
        Self::Offline,
        Self::HostDown,
        Self::LowBattery,
        Self::PermissionDenied,
        Self::MissingSecret,
        Self::NetworkTimeout,
        Self::StorageFull,
        Self::CachePressure,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Offline => "offline",
            Self::HostDown => "host-down",
            Self::LowBattery => "low-battery",
            Self::PermissionDenied => "permission-denied",
            Self::MissingSecret => "missing-secret",
            Self::NetworkTimeout => "network-timeout",
            Self::StorageFull => "storage-full",
            Self::CachePressure => "cache-pressure",
        }
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let name = std::str::from_utf8(bytes).ok()?.trim();
        Self::ALL
            .into_iter()
            .find(|scenario| scenario.name() == name)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SimulatedTouch {
    display: (u32, u32),
    raw: (i32, i32),
}

/// A deterministic interactive counter used to exercise rendering and hit testing.
#[derive(Debug)]
pub struct Simulator {
    counter: u32,
    screen: Screen,
    panel: PanelPreview,
    scenario: Scenario,
    lifecycle: Lifecycle,
    last_touch: Option<SimulatedTouch>,
}

impl Default for Simulator {
    fn default() -> Self {
        Self::new()
    }
}

impl Simulator {
    #[must_use]
    pub fn new() -> Self {
        let mut simulator = Self {
            counter: 0,
            screen: Screen::new(1, Vec::new()),
            panel: PanelPreview::new(),
            scenario: Scenario::Normal,
            lifecycle: Lifecycle::Foreground,
            last_touch: None,
        };
        simulator.rebuild_screen();
        simulator
    }

    #[must_use]
    pub const fn counter(&self) -> u32 {
        self.counter
    }

    #[must_use]
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    #[must_use]
    pub fn frame(&mut self) -> Vec<u8> {
        self.render_frame(false)
    }

    #[must_use]
    pub fn ideal_frame(&mut self) -> Vec<u8> {
        self.render_frame(true)
    }

    fn render_frame(&mut self, ideal: bool) -> Vec<u8> {
        self.panel.grey_frame(ideal)
    }

    fn capture(&self, ideal: bool, renderer_rgb: bool) -> io::Result<Vec<u8>> {
        let (frame, rgb) = panel_capture(&self.panel, ideal, renderer_rgb);
        capture::View {
            app: "counter",
            mode: "counter-demo",
            screen: self.screen(),
            source: &CaptureSource::default(),
            paints: u64::from(self.counter),
            orientation: kobo_ui::Orientation::Portrait,
            simulation: self.simulation_json(),
            frame: &frame,
            ideal,
            rgb,
        }
        .pack()
    }

    fn commit_frame(&mut self) {
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        kobo_ui::render_with(
            &self.screen,
            &profile_metrics(),
            &kobo_ui::Chrome::default()
                .with_appearance(profile_appearance())
                .with_scheme(profile_scheme()),
            &mut surface,
            None,
        );
        self.panel.update(&surface);
    }

    pub fn touch(&mut self, x: i32, y: i32) -> Option<ActionId> {
        let (display_x, display_y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        let raw = POSE.display_to_touch(display_x, display_y)?;
        let display = POSE.touch_to_display(raw.0, raw.1)?;
        self.last_touch = Some(SimulatedTouch { display, raw });
        let action = self
            .screen
            .layout_with(&profile_metrics(), &kobo_ui::Chrome::default())
            .hit_test(
                i32::try_from(display.0).ok()?,
                i32::try_from(display.1).ok()?,
            )?;
        if action == ActionId(1) {
            self.counter = self.counter.saturating_add(1);
            self.rebuild_screen();
        }
        Some(action)
    }

    fn simulation_json(&self) -> String {
        simulation_json(&self.panel, self.scenario, self.lifecycle, self.last_touch)
    }

    fn rebuild_screen(&mut self) {
        self.screen = Screen::new(
            1,
            vec![
                Node::Heading {
                    id: NodeId(1),
                    text: "Counter".into(),
                    level: 1,
                },
                Node::Text {
                    id: NodeId(2),
                    text: format!("Value: {}", self.counter),
                    links: Vec::new(),
                },
                Node::Button {
                    id: NodeId(3),
                    action: ActionId(1),
                    label: "Increment".into(),
                    state: kobo_ui::ControlState::Enabled,
                    emphasis: kobo_ui::Emphasis::Primary,
                },
            ],
        );
        self.commit_frame();
    }
}

/// A localhost listener and its in-memory simulator state.
#[derive(Debug)]
pub struct Server {
    listener: TcpListener,
    simulator: Simulator,
}

impl Server {
    /// # Errors
    ///
    /// Returns an error if the loopback listener cannot be bound.
    pub fn bind_localhost(port: u16) -> io::Result<Self> {
        Self::bind_address(&format!("127.0.0.1:{port}"))
    }

    /// Binds only an IPv4 loopback address. Hostnames other than `localhost`
    /// and all non-loopback addresses are rejected before binding.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-loopback address, invalid port, or bind failure.
    pub fn bind_address(address: &str) -> io::Result<Self> {
        validate_configuration()?;
        install_typeface();
        let listener = TcpListener::bind(parse_local_address(address)?)?;
        Ok(Self {
            listener,
            simulator: Simulator::new(),
        })
    }

    /// # Errors
    ///
    /// Returns an error if the listener address cannot be queried.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serves one request, useful when an embedding event loop owns the listener.
    ///
    /// # Errors
    ///
    /// Returns an error if accepting, reading, or writing the request fails.
    pub fn serve_one(&mut self) -> io::Result<()> {
        let (stream, _) = self.listener.accept()?;
        self.handle(stream)
    }

    /// Serves requests indefinitely. The listener is bound only to IPv4 localhost.
    ///
    /// One connection that goes wrong is reported and stepped over rather than
    /// ending the session. A browser opening a speculative connection and
    /// closing it unused, a port knock, or a reload abandoned halfway all
    /// arrive here as a read error on one stream, and none of them is a reason
    /// to take the panel away from somebody who is working.
    ///
    /// # Errors
    ///
    /// Returns an error if the listener itself stops accepting, which is not
    /// something the next connection would recover from.
    pub fn serve(&mut self) -> io::Result<()> {
        loop {
            let (stream, _) = self.listener.accept()?;
            if let Err(error) = self.handle(stream) {
                report_dropped_request(&error);
            }
        }
    }

    fn handle(&mut self, mut stream: TcpStream) -> io::Result<()> {
        let request = read_request(&mut stream)?;
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/") => write_response(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                SHELL.as_bytes(),
            ),
            ("GET", "/frame") => {
                let frame = self.simulator.frame();
                write_response(&mut stream, 200, "application/octet-stream", &frame)
            }
            ("GET", "/ideal-frame") => {
                let frame = self.simulator.ideal_frame();
                write_response(&mut stream, 200, "application/octet-stream", &frame)
            }
            ("GET", "/capture" | "/ideal-capture" | "/colour-capture") => {
                let ideal = request.path != "/capture";
                let body = self
                    .simulator
                    .capture(ideal, request.path == "/colour-capture")?;
                write_response(&mut stream, 200, "application/octet-stream", &body)
            }
            ("GET", "/simulation") => {
                let body = self.simulator.simulation_json();
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
            ("GET", "/layout") => {
                let body = layout_json(self.simulator.screen(), 0, kobo_ui::Orientation::Portrait);
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
            ("GET", "/diagnostics") => {
                let body = diagnostics_json(
                    self.simulator.screen(),
                    &kobo_ui::PictureCache::default(),
                    kobo_ui::Orientation::Portrait,
                );
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
            ("POST", "/touch") => {
                if let Some((x, y)) = parse_touch(&request.body) {
                    self.simulator.touch(x, y);
                    write_response(&mut stream, 204, "text/plain; charset=utf-8", b"")
                } else {
                    write_response(
                        &mut stream,
                        400,
                        "text/plain; charset=utf-8",
                        b"invalid touch",
                    )
                }
            }
            ("POST", "/scenario") => match Scenario::parse(&request.body) {
                Some(scenario) => {
                    self.simulator.scenario = scenario;
                    write_response(&mut stream, 204, "text/plain; charset=utf-8", b"")
                }
                None => write_response(
                    &mut stream,
                    400,
                    "text/plain; charset=utf-8",
                    b"invalid scenario",
                ),
            },
            ("POST", "/lifecycle") => match parse_lifecycle(&request.body) {
                Some(lifecycle) => {
                    self.simulator.lifecycle = lifecycle;
                    write_response(&mut stream, 204, "text/plain; charset=utf-8", b"")
                }
                None => write_response(
                    &mut stream,
                    400,
                    "text/plain; charset=utf-8",
                    b"invalid lifecycle",
                ),
            },
            _ => write_response(&mut stream, 404, "text/plain; charset=utf-8", b"not found"),
        }
    }
}

/// Browser simulator host for a real Kobo SDK application.
///
/// The HTTP shell is always bound to IPv4 loopback. The SDK process connects
/// over the caller-selected Unix socket and owns the screen state.
#[derive(Debug)]
pub struct AppServer {
    http: TcpListener,
    app: channel::Listener,
    apps: Arc<Mutex<SimulatedApps>>,
    socket_path: PathBuf,
    socket_identity: channel::SocketIdentity,
    manifest: Option<kobo_catalog::App>,
    capture_source: CaptureSource,
    time: clock::Time,
    runtime_navigation: bool,
    /// The scenario the simulated reader is in, which outlasts any one app
    /// on it. See [`AppState::join_reader`].
    scenario: Arc<Mutex<Scenario>>,
    /// A request found waiting behind the one [`Self::try_serve_one`] just
    /// served, kept for the next turn. Looking is how a turn learns whether
    /// it has read everything it was sent, and a listener cannot be looked
    /// at without taking what is there.
    waiting: Mutex<Option<TcpStream>>,
}

impl AppServer {
    /// Creates a localhost HTTP listener and a new Unix socket listener.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-loopback HTTP address, an existing socket
    /// path, an unsafe socket parent, or a listener binding failure.
    pub fn bind(address: &str, socket_path: impl AsRef<Path>) -> io::Result<Self> {
        validate_configuration()?;
        let time = clock::Time::configured()?;
        let apps = SimulatedApps::configured()?;
        install_typeface();
        let socket_path = socket_path.as_ref().to_path_buf();
        validate_socket_parent(&socket_path)?;
        match fs::symlink_metadata(&socket_path) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "refusing to replace an existing SDK socket",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let http = TcpListener::bind(parse_local_address(address)?)?;
        // The Unix half tightens the socket to the owner; the Windows address
        // file inherits the user profile ACL, which is the same account
        // boundary by the platform's own mechanism.
        let app = channel::Listener::bind(&socket_path)?;
        #[cfg(unix)]
        let protected = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));
        #[cfg(not(unix))]
        let protected: io::Result<()> = Ok(());
        let identity = match protected.and_then(|()| app.identity()) {
            Ok(identity) => identity,
            Err(error) => {
                drop(app);
                let _ = fs::remove_file(&socket_path);
                return Err(error);
            }
        };
        Ok(Self {
            http,
            app,
            apps: Arc::new(Mutex::new(apps)),
            socket_path,
            socket_identity: identity,
            manifest: None,
            capture_source: CaptureSource::default(),
            time,
            runtime_navigation: false,
            scenario: Arc::new(Mutex::new(Scenario::starting())),
            waiting: Mutex::new(None),
        })
    }

    /// Enable process handoffs for the runtime host. Single-app previews keep
    /// reporting requested launches without claiming that they took place.
    #[must_use]
    pub fn with_runtime_navigation(mut self) -> Self {
        self.runtime_navigation = true;
        self
    }

    /// Uses the local publishing manifest, including its capability declaration.
    /// The SDK Hello must match its identity; an unrelated bundled app cannot
    /// supply permissions for this process.
    ///
    /// # Errors
    /// Returns invalid-data for malformed or oversized metadata.
    pub fn with_manifest(mut self, source: &str) -> io::Result<Self> {
        if source.len() > 64 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "app manifest exceeds 64 KiB",
            ));
        }
        self.manifest = Some(
            kobo_catalog::App::parse(source)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
        );
        Ok(self)
    }

    /// Attach build provenance to captures without changing the app's grants.
    ///
    /// # Errors
    /// Refuses malformed hashes and oversized or control-bearing labels.
    pub fn with_capture_source(mut self, source: CaptureSource) -> io::Result<Self> {
        if !source.valid() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid capture source",
            ));
        }
        self.capture_source = source;
        Ok(self)
    }

    /// Returns the validated loopback HTTP address.
    ///
    /// # Errors
    ///
    /// Returns an error if the listener address cannot be queried.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.http.local_addr()
    }

    /// Configures both listeners for polling by an embedding event loop.
    ///
    /// # Errors
    ///
    /// Returns an error if either listener cannot change its blocking mode.
    pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        self.http.set_nonblocking(nonblocking)?;
        self.app.set_nonblocking(nonblocking)
    }

    /// Waits for the one SDK connection, validates its Hello, and starts its
    /// protocol reader.
    ///
    /// # Errors
    ///
    /// Returns an error when accepting, handshaking, or creating the protocol
    /// reader fails.
    pub fn accept_app(&self) -> io::Result<AppSession> {
        let mut stream = self.app.accept()?;
        self.start_session(&mut stream)
    }

    /// Accepts a pending SDK connection without blocking.
    ///
    /// Call [`Self::set_nonblocking`] with `true` first. Returns `None` when no
    /// SDK connection is currently pending.
    ///
    /// # Errors
    ///
    /// Returns an error when accepting, handshaking, or creating the protocol
    /// reader fails.
    pub fn try_accept_app(&self) -> io::Result<Option<AppSession>> {
        match self.app.accept() {
            Ok(mut stream) => {
                stream.set_nonblocking(false)?;
                self.start_session(&mut stream).map(Some)
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn start_session(&self, stream: &mut channel::Stream) -> io::Result<AppSession> {
        stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
        let hello = read_protocol_frame(stream)?;
        stream.set_read_timeout(None)?;
        // Kept, not just checked. The name is the identity credential policy
        // is written against, so a simulator that threw it away could not
        // apply the same policy the device applies.
        let Message::Hello { name } = hello.message.clone() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "SDK must send Hello before other messages",
            ));
        };
        if !valid_app_name(&name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "SDK application name is not a safe data directory name",
            ));
        }
        let declared = session_declaration(&name, self.manifest.as_ref())?;
        write_protocol_frame(
            stream,
            &Frame {
                version: hello.version,
                request_id: hello.request_id,
                message: Message::Welcome {
                    width: u16::try_from(PROFILE.width).unwrap_or(u16::MAX),
                    height: u16::try_from(PROFILE.height).unwrap_or(u16::MAX),
                    pixels_per_inch: layout_density(),
                    text_scale: profile_metrics().text_scale,
                    colour_panel: PROFILE.colour_panel,
                },
            },
        )?;
        let reader = stream.try_clone()?;
        let mut initial = AppState::with_apps(Arc::clone(&self.apps));
        initial.runtime_navigation = self.runtime_navigation;
        initial.protocol = hello.version;
        initial.join_reader(&self.scenario)?;
        if self.runtime_navigation {
            initial.lifecycle = Lifecycle::Background;
        }
        initial.services = DeviceServices::new(
            declared.clone(),
            kobo_policy::PowerPolicy::DEFAULT,
            kobo_policy::Backends::with(configured_backends()?.iter()),
        )
        .with_library_roots(simulated_library_roots())
        .with_audio_opener(simulated_audio_opener(&name))
        .with_warmth_steps(warmth_steps_for(&PROFILE))
        // A keyboard to find, pair and connect, for an application that
        // has a screen for doing so. Typing never waits on it: the keys a
        // route or the inspector sends arrive whether or not it is paired.
        .with_keyboard_nearby(std::env::var_os("KOBO_SIM_KEYBOARD").is_some());
        initial.hardware.magnet_present =
            matches!(std::env::var("KOBO_MAGNET").as_deref(), Ok("1" | "present"));
        initial.observe_hardware();
        initial.app_name.clone_from(&name);
        initial.capture_source = self.capture_source.clone();
        initial.time = self.time.clone();
        initial.clock_snapshot = initial.time.now()?;
        let mut runner = simulated_tasks(&name, &declared);
        if let Some(clock) = initial.time.manual() {
            runner = runner.with_manual_clock(clock);
        }
        let tasks = Arc::new(Mutex::new(runner));
        initial.tasks = Some(Arc::clone(&tasks));
        let state = Arc::new(Mutex::new(initial));
        let reader_state = Arc::clone(&state);
        // One writer for the whole session, shared by every thread that has
        // something to say to the application: taps from the browser, replies
        // to requests, and terminal output arriving on its own. Frames are
        // length-prefixed, so two of them written at once do not make two
        // frames, they make one unreadable stream.
        let writer = AppWriter::spawn_for(stream.try_clone()?, hello.version);
        let reader_writer = Arc::clone(&writer);
        thread::spawn(move || {
            // A malformed frame ends the session rather than being skipped,
            // and the developer is told which one: a reader that dies quietly
            // leaves an application talking to nobody, with a panel that keeps
            // showing the last good screen and ignores every tap.
            if let Err(error) = read_app_messages(
                reader,
                &name,
                &declared,
                &reader_writer,
                &reader_state,
                &tasks,
            ) {
                eprintln!("the application's connection ended: {error}");
            }
            reader_writer.close();
            if let Ok(mut tasks) = tasks.lock() {
                tasks.shutdown();
            }
            drop(tasks);
            if let Ok(mut activity) = reader_writer.activity.lock() {
                activity.finish_disconnect();
            }
        });
        Ok(AppSession { state, writer })
    }

    /// Accepts the SDK app and serves browser requests until an I/O error.
    ///
    /// # Errors
    ///
    /// Returns an error when accepting the app or a browser request fails.
    pub fn serve(&self) -> io::Result<()> {
        let session = self.accept_app()?;
        loop {
            let (stream, _) = self.http.accept()?;
            if let Err(error) = session.handle_http(stream) {
                report_dropped_request(&error);
            }
        }
    }

    /// Serves one browser HTTP request after an SDK app has connected.
    ///
    /// # Errors
    ///
    /// Returns an error when accepting, reading, or writing the request fails.
    pub fn serve_one(&self, session: &AppSession) -> io::Result<()> {
        let (stream, _) = self.http.accept()?;
        session.handle_http(stream)
    }

    /// Serves one pending browser request without blocking.
    ///
    /// Call [`Self::set_nonblocking`] with `true` first. Returns `false` when
    /// no browser request is currently pending.
    ///
    /// A connection that fails to produce a request is reported and counted as
    /// served, for the reason given on [`Server::serve`]: the developer whose
    /// application is running behind this is not the one who opened it.
    ///
    /// # Errors
    ///
    /// Returns an error when the listener itself stops accepting.
    pub fn try_serve_one(&self, session: &AppSession) -> io::Result<bool> {
        let mut waiting = self
            .waiting
            .lock()
            .map_err(|_| io::Error::other("waiting request unavailable"))?;
        let stream = match waiting.take() {
            Some(stream) => Some(stream),
            None => self.accept_waiting()?,
        };
        let served = stream.is_some();
        if let Some(stream) = stream {
            stream.set_nonblocking(false)?;
            if let Err(error) = session.handle_http(stream) {
                report_dropped_request(&error);
            }
        }
        // The chores come after the request and are told whether another is
        // already behind it. The list of open applications is not drawn
        // while one is: it may be the modifier being let go, and the device
        // host likewise reads everything it was sent before it draws.
        *waiting = self.accept_waiting()?;
        if let Err(error) = session.tend(waiting.is_none()) {
            report_dropped_request(&error);
        }
        Ok(served)
    }

    /// The next request, if one is waiting to be read.
    fn accept_waiting(&self) -> io::Result<Option<TcpStream>> {
        match self.http.accept() {
            Ok((stream, _)) => Ok(Some(stream)),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl Drop for AppServer {
    fn drop(&mut self) {
        if channel::socket_identity(&self.socket_path)
            .is_ok_and(|identity| identity == self.socket_identity)
        {
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

fn validate_socket_parent(socket_path: &Path) -> io::Result<()> {
    let parent = socket_path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "SDK socket path must have a parent directory",
        )
    })?;
    let metadata = fs::symlink_metadata(parent)?;
    if !metadata.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "SDK socket parent must be a directory",
        ));
    }
    // Ownership and mode checks are Unix answers; std has no stable owner or
    // permission query on Windows. The parent there lives under the user
    // profile, whose ACL already scopes it to the owning account, and the
    // channel module documents the remaining loopback difference.
    #[cfg(unix)]
    {
        if metadata.uid() != current_user_id()? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SDK socket parent must be owned by the current user",
            ));
        }
        if metadata.mode() & 0o7777 != 0o700 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SDK socket parent must have mode 0700",
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = metadata;
    Ok(())
}

#[cfg(unix)]
fn current_user_id() -> io::Result<u32> {
    let output = Command::new("/usr/bin/id").arg("-u").output()?;
    if !output.status.success() {
        return Err(io::Error::other("could not determine current user ID"));
    }
    std::str::from_utf8(&output.stdout)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "current user ID is not UTF-8"))?
        .trim()
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "current user ID is invalid"))
}

/// Keeps or releases one picture on the application's behalf.
///
/// Split out only so the message loop stays readable; the cache is the same
/// one the device runtime uses.
fn hold(state: &Arc<Mutex<AppState>>, message: Message) -> io::Result<()> {
    match message {
        Message::PutFont {
            handle,
            name,
            bytes,
        } => {
            let outcome = state
                .lock()
                .map_err(|_| io::Error::other("app state unavailable"))?
                .fonts
                .load(handle, &name, &bytes, profile_metrics());
            match outcome {
                Ok(()) => Ok(()),
                Err(error) => note(state, &format!("font {} refused: {error}", handle.0)),
            }
        }
        Message::DropFont { handle } => {
            state
                .lock()
                .map_err(|_| io::Error::other("app state unavailable"))?
                .fonts
                .remove(handle);
            Ok(())
        }
        other => hold_picture(state, other),
    }
}

fn hold_picture(state: &Arc<Mutex<AppState>>, message: Message) -> io::Result<()> {
    let diagnostic = {
        let mut held = state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?;
        let pictures = held.active_pictures_mut();
        match message {
            Message::PutPicture {
                handle,
                width,
                height,
                format,
                pixels,
            } => picture_result(
                handle,
                pictures.put_report_with(handle, width, height, format, pixels),
            ),
            Message::BeginPicture {
                handle,
                width,
                height,
                format,
            } => (!pictures.begin_upload_with(handle, width, height, format))
                .then(|| format!("picture {} upload refused", handle.0)),
            Message::PictureChunk {
                handle,
                offset,
                pixels,
            } => (!pictures.upload_chunk(
                handle,
                usize::try_from(offset).unwrap_or(usize::MAX),
                &pixels,
            ))
            .then(|| format!("picture {} chunk refused", handle.0)),
            Message::CommitPicture { handle } => {
                let result = pictures.commit_upload(handle);
                picture_result(handle, result)
            }
            Message::DropPicture { handle } => {
                pictures.remove(handle);
                None
            }
            _ => None,
        }
    };
    match diagnostic {
        Some(message) => note(state, &message),
        None => Ok(()),
    }
}

fn picture_result(
    handle: kobo_ui::PictureHandle,
    result: Option<Vec<kobo_ui::PictureHandle>>,
) -> Option<String> {
    match result {
        None => Some(format!("picture {} refused", handle.0)),
        Some(evicted) if !evicted.is_empty() => Some(format!(
            "picture {} stored; evicted {}",
            handle.0,
            evicted
                .iter()
                .map(|picture| picture.0.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Some(_) => None,
    }
}

fn is_picture_message(message: &Message) -> bool {
    matches!(
        message,
        Message::PutPicture { .. }
            | Message::BeginPicture { .. }
            | Message::PictureChunk { .. }
            | Message::CommitPicture { .. }
            | Message::DropPicture { .. }
            | Message::PutFont { .. }
            | Message::DropFont { .. }
    )
}

/// Whether a sweep or a swipe took a finger's event, and what it sends if so.
enum Swept {
    Taken(Option<Message>),
    Passed,
}

#[derive(Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "separate facts about one simulated session, each read on its own"
)]
struct AppState {
    screen: Screen,
    /// A held word being drawn out across more words, as the runtime
    /// follows it.
    sweeper: kobod::sweep::Sweeper,
    /// The finger that may turn out to be drawn across the page rather than
    /// tapping it, by the runtime's own rules.
    swiper: kobod::swipe::Swiper,
    /// The run washed over the screen on the panel, until the application
    /// draws again.
    wash: Option<kobo_ui::TextSweep>,
    /// The screen as the application drew it, before the shell added its way
    /// back. Kept so the bar can be taken off and put back without asking the
    /// application to draw anything.
    drawn_screen: Screen,
    /// The application's first screen, kept until it is through the answers
    /// it asked for. The reader's own rules; see [`kobod::opening`].
    opening: kobod::opening::Opening<Screen>,
    /// Whether the panel still holds the screen this application was opened
    /// from, which is then what `screen` is too. True until it draws.
    over: bool,
    /// Whether an auto-hiding top bar is currently showing.
    top_bar: kobo_ui::TopBarState,
    app_name: String,
    capture_source: CaptureSource,
    time: clock::Time,
    hardware: kobo_policy::DeviceState,
    input: input::Replay,
    services: DeviceServices,
    clock_snapshot: kobo_policy::clock::Snapshot,
    tasks: Option<Arc<Mutex<TaskRunner>>>,
    secret_directory: PathBuf,
    chrome: kobo_ui::Chrome,
    orientation: kobo_ui::Orientation,
    /// How many screens the application has painted since it started.
    ///
    /// A driver posts a tap to this process and the application answers it in
    /// another, so a driver that read the layout straight back read the screen
    /// it had just tapped and concluded the tap did nothing. Counting paints
    /// gives it something to wait on. Not the screen's own id, which is the
    /// application's name and never changes.
    paints: u64,
    logs: Vec<String>,
    /// The same bounded cache the device runtime uses, so a preview that shows
    /// a cover and a panel that does not would be a real difference rather than
    /// a simulator shortcut.
    pictures: kobo_ui::PictureCache,
    fonts: kobod::fonts::FontOwner,
    /// A disposable low-budget cache used only while the pressure scenario is
    /// active. Keeping it separate makes leaving the scenario restore the
    /// normal preview instead of permanently deleting pictures the app sent.
    pressure_pictures: kobo_ui::PictureCache,
    panel: PanelPreview,
    scenario: Scenario,
    /// Where the scenario is kept for the app that is started after this one.
    reader_scenario: Arc<Mutex<Scenario>>,
    lifecycle: Lifecycle,
    last_touch: Option<SimulatedTouch>,
    apps: Arc<Mutex<SimulatedApps>>,
    runtime_navigation: bool,
    /// Restarts asked for by `POST /restart` and not yet carried out by
    /// whoever owns the app process.
    restarts_pending: u8,
    navigation: std::collections::VecDeque<String>,
    back_offer: kobod::navigation::BackOffer,
    /// Whether the way out just queued was Back, which leads along the links
    /// that led here, and not the Home shortcut, which always goes Home.
    leaving: bool,
    /// The tap the application was last given. See [`kobod::navigation::Tap`].
    tap: kobod::navigation::Tap,
    hosted: Vec<String>,
    process_id: Option<u32>,
    protocol: u8,
    power_request: Option<runtime::power::Input>,
    power_fault: Option<String>,
    shell_fault: Option<kobo_protocol::ShellError>,
    power_state: kobod::power::State,
    power_generation: u64,
    power_status: kobo_json::Value,
    suspend_reply: Option<(u64, bool)>,
    wake_until: u64,
    scheduled_wake: Option<u64>,
    terminal_open: bool,
    /// Whether this reader has page-turn buttons to press.
    ///
    /// Copied from the profile's facts at session start rather than read from
    /// them on each press, so a test can stand in for either kind of reader
    /// while the process runs the default profile.
    page_keys: bool,
    /// The text field the simulated runtime is holding open for the
    /// application, and the id of the request it will answer.
    ///
    /// The same field the device draws, from the same module, so a script
    /// that types here taps the keys a reader would.
    typing: Option<(u32, kobod::text_entry::Field)>,
    /// Whether the application asked for the keys of a connected keyboard.
    listening: bool,
    /// Whether the application asked to be told how the reader is held.
    watching_hold: bool,
    /// The list of open applications, while this application is the one it
    /// was opened over. The same module the device host calls, so a route
    /// that holds the list open is deciding with the reader's own rules.
    switcher: Option<kobod::switcher::Switcher>,
    /// Every application the simulated runtime is hosting, in the order of
    /// `hosted`, as the switcher would list them. Kept current by the
    /// runtime for the application in front, because the shortcut is
    /// answered here, where only this application's state is to hand.
    running: Vec<kobod::switcher::Running<Instant>>,
    /// What this application had on the panel when it last left the front,
    /// small, for the list.
    preview: Option<Arc<kobod::switcher::Preview>>,
    /// Whether it has drawn a screen that never reached the panel since
    /// that picture was taken, so the picture is of something it no longer
    /// shows, as the launcher's is once it is behind what it started.
    redrawn: bool,
    /// The runtime's notices, the same module and the same rules the device
    /// uses, over the simulator's own inbox. Opened on first use, so a
    /// session that never sees one never touches the folder.
    notices: Option<kobod::notices::Notices>,
    /// The card up now: when it goes, what a tap on it opens, and what it says.
    notice: Option<(Instant, kobod::notices::Opens, kobo_ui::NoticeCard)>,
    notice_chores: NoticeChores,
}

/// The bookkeeping behind the simulator's notices, kept together so the
/// session state reads as what it is rather than as a row of flags.
#[derive(Debug, Default)]
struct NoticeChores {
    /// When the inbox was last read.
    read_at: Option<Instant>,
    /// Whether the launcher has been sent the list since it connected.
    told: bool,
    /// Whether the reader has slept since the last card.
    slept: bool,
    /// The battery's warnings and its end, by the device's rules. See
    /// [`kobod::battery`].
    battery: kobod::battery::Watch,
    /// A battery warning waiting for a panel it may stand on.
    battery_card: Option<kobo_ui::NoticeCard>,
    /// Whether the battery ran out. The session has ended and the reader
    /// is off, so the panel keeps the empty battery screen and nothing is
    /// drawn over it.
    powered_off: bool,
    /// Lists to send once the answer that changed them has gone.
    to_tell: Vec<Message>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::with_apps(Arc::new(Mutex::new(SimulatedApps::default())))
    }
}

impl AppState {
    /// Starts this app on the reader an earlier one may have left in a
    /// scenario.
    ///
    /// A script that restarts an app stops one process and starts another,
    /// and the new one gets a session of its own. The reader it runs on is
    /// the same reader: one that had no network before the restart has none
    /// after it. Each session used to begin in the ordinary scenario instead,
    /// so a route that went offline and then restarted was quietly online
    /// from there on, asked the real network for whatever the app fetches
    /// at launch, and failed or passed with the site it happened to ask.
    ///
    /// Done before the app's first message is read, so nothing it asks for
    /// at launch is answered as if the reader were in some other state.
    fn join_reader(&mut self, reader: &Arc<Mutex<Scenario>>) -> io::Result<()> {
        self.scenario = *reader
            .lock()
            .map_err(|_| io::Error::other("simulator scenario lock poisoned"))?;
        self.reader_scenario = Arc::clone(reader);
        Ok(())
    }

    fn with_apps(apps: Arc<Mutex<SimulatedApps>>) -> Self {
        let time = clock::Time::default();
        let clock_snapshot = time.now().expect("host clock must be in 1970..9999");
        Self {
            screen: Screen::new(0, Vec::new()),
            sweeper: kobod::sweep::Sweeper::default(),
            swiper: kobod::swipe::Swiper::default(),
            wash: None,
            drawn_screen: Screen::new(0, Vec::new()),
            opening: kobod::opening::Opening::default(),
            over: false,
            top_bar: kobo_ui::TopBarState::Hidden,
            app_name: "app".into(),
            capture_source: CaptureSource::default(),
            time,
            hardware: kobo_policy::DeviceState::default(),
            input: input::Replay::new(&POSE),
            services: DeviceServices::new(
                kobo_policy::Declared::parse([]).expect("no grants"),
                kobo_policy::PowerPolicy::DEFAULT,
                kobo_policy::Backends::none(),
            ),
            clock_snapshot,
            tasks: None,
            secret_directory: simulated_secrets_root(),
            chrome: kobo_ui::Chrome::default(),
            orientation: kobo_ui::Orientation::Portrait,
            paints: 0,
            logs: Vec::new(),
            pictures: kobo_ui::PictureCache::default(),
            fonts: kobod::fonts::FontOwner::default(),
            pressure_pictures: kobo_ui::PictureCache::new(256 * 1024),
            panel: PanelPreview::new(),
            scenario: Scenario::starting(),
            reader_scenario: Arc::new(Mutex::new(Scenario::starting())),
            lifecycle: Lifecycle::Foreground,
            last_touch: None,
            apps,
            runtime_navigation: false,
            navigation: std::collections::VecDeque::new(),
            back_offer: kobod::navigation::BackOffer::default(),
            leaving: false,
            tap: kobod::navigation::Tap::default(),
            hosted: Vec::new(),
            process_id: None,
            protocol: kobo_protocol::VERSION,
            power_request: None,
            power_fault: None,
            shell_fault: None,
            power_state: kobod::power::State::Awake,
            power_generation: 0,
            power_status: kobo_json::Value::Null,
            suspend_reply: None,
            wake_until: 0,
            restarts_pending: 0,
            scheduled_wake: None,
            terminal_open: false,
            page_keys: profile_facts().page_keys,
            typing: None,
            listening: false,
            watching_hold: false,
            switcher: None,
            running: Vec::new(),
            preview: None,
            redrawn: false,
            notices: None,
            notice: None,
            notice_chores: NoticeChores::default(),
        }
    }
}

#[derive(Debug)]
struct SimulatedApps {
    catalog: Vec<kobo_protocol::AppInfo>,
    signed: Option<app_store::SignedStore>,
}

impl SimulatedApps {
    fn configured() -> io::Result<Self> {
        let signed = std::env::var_os("KOBO_SIM_APP_STORE")
            .map(|path| app_store::SignedStore::open(Path::new(&path)))
            .transpose()?;
        Ok(Self {
            signed,
            ..Self::default()
        })
    }

    fn metadata(&self) -> kobo_json::Value {
        self.signed.as_ref().map_or_else(
            || {
                kobo_json::ObjectBuilder::new()
                    .set("mode", "catalog-preview")
                    .set("signedTransactions", false)
                    .build()
            },
            app_store::SignedStore::metadata,
        )
    }
}

impl Default for SimulatedApps {
    fn default() -> Self {
        // `KOBO_SIM_NEW_READER=1` is a reader Cobalt was only just put on,
        // and `KOBO_SIM_APPS` names the few that somebody has chosen since.
        let nothing_yet = std::env::var_os("KOBO_SIM_NEW_READER").is_some();
        let chosen = std::env::var("KOBO_SIM_APPS").ok();
        let installed = |id: &str| match &chosen {
            Some(names) => names.split(',').any(|name| name.trim() == id),
            // One is left out for a journey that installs it.
            None => !nothing_yet && id != "sudoku",
        };
        let mut catalog = kobo_catalog::bundled()
            .expect("validated bundled app metadata")
            .into_iter()
            .map(|entry| {
                let wanted = entry.glyph.replace('-', "");
                let glyph = kobo_ui::Glyph::ALL
                    .into_iter()
                    .find(|glyph| format!("{glyph:?}").eq_ignore_ascii_case(&wanted))
                    .unwrap_or(kobo_ui::Glyph::App);
                let installed_version = installed(&entry.id).then(|| entry.version.clone());
                kobo_protocol::AppInfo {
                    id: entry.id,
                    title: entry.title,
                    label: entry.label,
                    summary: entry.summary,
                    version: entry.version.clone(),
                    minimum_cobalt_version: env!("CARGO_PKG_VERSION").into(),
                    glyph,
                    capabilities: entry.capabilities,
                    installed_version,
                }
            })
            .collect::<Vec<_>>();
        catalog.extend([
            simulated_app(
                "settings",
                "Settings",
                "Settings",
                "Reader settings",
                kobo_ui::Glyph::Settings,
                &[
                    "network",
                    "battery-read",
                    "bluetooth-control",
                    "wifi-control",
                    "frontlight-control",
                ],
                true,
            ),
            simulated_app(
                "terminal",
                "Terminal",
                "Terminal",
                "Reader terminal",
                kobo_ui::Glyph::Terminal,
                &["shell"],
                true,
            ),
        ]);
        Self {
            catalog,
            signed: None,
        }
    }
}

/// The applications that ship inside the runtime rather than the Store.
const RUNTIME_APPS: [&str; 5] = ["books", "launcher", "settings", "store", "terminal"];

fn app_declaration(name: &str) -> kobo_policy::Declared {
    let catalog = SimulatedApps::default();
    let Some(app) = catalog.catalog.iter().find(|app| app.id == name) else {
        // Books, Settings and the other built-ins ship with the runtime and
        // have no Store manifest. Without the runtime's own declaration for
        // them they held nothing here, so Books was refused the library it
        // reads on every reader and could only ever show an empty shelf. The
        // runtime admits these the way `start_application` does: a managed
        // built-in by its declaration, a system app with everything.
        if let Some(declared) = kobod::app_store::builtin_declared(name) {
            return declared;
        }
        if RUNTIME_APPS.contains(&name) {
            return kobo_policy::Declared::all();
        }
        return kobo_policy::Declared::parse([]).expect("no capabilities");
    };
    kobo_policy::Declared::parse(app.capabilities.iter().map(String::as_str))
        .expect("validated capabilities")
}

fn session_declaration(
    name: &str,
    manifest: Option<&kobo_catalog::App>,
) -> io::Result<kobo_policy::Declared> {
    let Some(manifest) = manifest else {
        return Ok(app_declaration(name));
    };
    if manifest.id != name {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "SDK identity {name:?} does not match manifest {:?}",
                manifest.id
            ),
        ));
    }
    kobo_policy::Declared::parse(manifest.capabilities.iter().map(String::as_str))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn simulated_app(
    id: &str,
    title: &str,
    label: &str,
    summary: &str,
    glyph: kobo_ui::Glyph,
    capabilities: &[&str],
    installed: bool,
) -> kobo_protocol::AppInfo {
    kobo_protocol::AppInfo {
        id: id.to_owned(),
        title: title.to_owned(),
        label: label.to_owned(),
        summary: summary.to_owned(),
        version: "1.0.0".to_owned(),
        minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
        glyph,
        capabilities: capabilities
            .iter()
            .map(|value| (*value).to_owned())
            .collect(),
        installed_version: installed.then(|| "1.0.0".to_owned()),
    }
}

impl AppState {
    fn simulation_json(&self) -> String {
        let base = simulation_json(&self.panel, self.scenario, self.lifecycle, self.last_touch);
        let mut value = kobo_json::parse(&base).expect("simulator JSON");
        if let kobo_json::Value::Object(fields) = &mut value {
            fields.push((
                "navigation".into(),
                kobo_json::ObjectBuilder::new()
                    .set(
                        "mode",
                        if self.runtime_navigation {
                            "multi-app"
                        } else {
                            "single-app"
                        },
                    )
                    .set("app", self.app_name.as_str())
                    .set(
                        "processId",
                        self.process_id
                            .map_or(kobo_json::Value::Null, kobo_json::Value::from),
                    )
                    .set(
                        "hosted",
                        kobo_json::Value::Array(
                            self.hosted
                                .iter()
                                .map(|name| kobo_json::Value::from(name.as_str()))
                                .collect(),
                        ),
                    )
                    // Whether the list of open applications is open, and
                    // whether it has been drawn or is still inside its grace.
                    .set(
                        "switcher",
                        match &self.switcher {
                            None => kobo_json::Value::Null,
                            Some(open) if open.drawn() => "drawn".into(),
                            Some(_) => "held".into(),
                        },
                    )
                    .build(),
            ));
            fields.push((
                "appStore".into(),
                self.apps
                    .lock()
                    .map_or(kobo_json::Value::Null, |apps| apps.metadata()),
            ));
            fields.push(("clock".into(), self.time.json(self.clock_snapshot)));
            fields.push(("boardFixture".into(), board_fixtures::metadata(*PROFILE)));
            fields.push((
                "nextShellFault".into(),
                self.shell_fault
                    .map_or(kobo_json::Value::Null, |fault| format!("{fault:?}").into()),
            ));
            let facts = profile_facts();
            fields.push((
                "hardwareFacts".into(),
                kobo_json::ObjectBuilder::new()
                    .set("pageKeys", facts.page_keys)
                    .set("wifiBands", facts.wifi_bands.name())
                    .build(),
            ));
            fields.push((
                "wifi".into(),
                RADIO
                    .lock()
                    .map_or(kobo_json::Value::Null, |radio| radio.json()),
            ));
            fields.push(("input".into(), self.input.json()));
            fields.push(("power".into(), self.power_status.clone()));
            fields.push((
                "hardware".into(),
                hardware::json(
                    self.effective_hardware(),
                    self.orientation,
                    self.services.warmth_steps(),
                ),
            ));
        }
        value.to_json()
    }

    /// Replays a button or orientation event. Returns the page turn it
    /// asked for, if it was a page key, and the report owed to an
    /// application that asked how the reader is held, if it was turned.
    fn pressed(&mut self, kind: &str, source: &str) -> io::Result<(Option<bool>, Option<Message>)> {
        let held = self.input.way_up();
        let turn = page_turn(&mut self.input, kind, source)?;
        let orientation = self.input.way_up();
        let turned =
            (self.watching_hold && orientation != held).then_some(Message::Held { orientation });
        Ok((turn, turned))
    }

    /// What a replayed gesture sends the application: one message for each
    /// of its events that means something.
    fn touched(&mut self, events: Vec<(kobo_hal::TouchEvent, bool)>, millis: u64) -> Vec<Message> {
        events
            .into_iter()
            .filter_map(|(event, held)| {
                self.ripen(millis);
                // One application, one screen: whose it was needs no telling
                // apart here.
                let swiped = self.swiper.observe(
                    0,
                    event,
                    kobod::swipe::tap_drift(&profile_metrics()),
                    millis,
                );
                if let kobo_hal::TouchEvent::Down { x, y } = event {
                    self.excuse_a_sliding_finger(x, y);
                }
                match self.sweep_event(event, millis) {
                    Swept::Taken(message) => message,
                    Swept::Passed => match swiped.map(|travel| self.swiped(travel)) {
                        Some(Swept::Taken(message)) => message,
                        Some(Swept::Passed) | None => self.input_event(event, held),
                    },
                }
            })
            .collect()
    }

    /// Leaves a finger alone that landed on the scrollbar or a keyboard, as
    /// the runtime does.
    fn excuse_a_sliding_finger(&mut self, x: u32, y: u32) {
        let physical = profile_metrics();
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            return;
        };
        let (x, y) = kobo_ui::logical_point(self.orientation, physical.width, x, y);
        let layout = self
            .screen
            .layout_with(&physical.oriented(self.orientation), &self.chrome);
        if kobod::swipe::follows_the_finger(&layout, x, y) {
            self.swiper.excuse();
        }
    }

    /// What a finger drawn across the page sends the application, if anything.
    ///
    /// Passed on when the lift is to be read where it is, as the runtime reads
    /// it: over the list of open applications, over a text field, and
    /// wherever [`kobod::swipe::meaning`] calls it a touch after all.
    fn swiped(&mut self, travel: kobod::swipe::Travel) -> Swept {
        if self.switcher.is_some() || self.typing.is_some() {
            return Swept::Passed;
        }
        let physical = profile_metrics();
        let logical = |(x, y): (u32, u32)| {
            Some(kobo_ui::logical_point(
                self.orientation,
                physical.width,
                i32::try_from(x).ok()?,
                i32::try_from(y).ok()?,
            ))
        };
        let (Some(from), Some(to)) = (logical(travel.from), logical(travel.to)) else {
            return Swept::Passed;
        };
        let metrics = physical.oriented(self.orientation);
        let read = if travel.flick {
            kobod::swipe::flicked
        } else {
            kobod::swipe::meaning
        };
        let meaning = read(
            &self.drawn_screen,
            &self.screen.layout_with(&metrics, &self.chrome),
            &metrics,
            &self.chrome,
            self.top_bar,
            from,
            to,
        );
        self.record(format!("swipe: {meaning:?}"));
        match meaning {
            kobod::swipe::Meaning::Touch => Swept::Passed,
            kobod::swipe::Meaning::Bar(state) => {
                self.top_bar = state;
                self.compose_chrome();
                self.commit_frame();
                Swept::Taken(None)
            }
            kobod::swipe::Meaning::Pan(action) => Swept::Taken(Some(Message::Action { action })),
            kobod::swipe::Meaning::Turn { forward } => Swept::Taken(self.page_message(forward)),
            kobod::swipe::Meaning::Nothing => Swept::Taken(None),
        }
    }

    /// Begins a sweep if a resting finger's hold has come due, as the
    /// runtime does at the moment it comes due. A replayed step happens all
    /// at once, so the moment is the start of the next step that touches.
    fn ripen(&mut self, millis: u64) {
        let Some((x, y)) = self.sweeper.ripe(millis) else {
            return;
        };
        if self.switcher.is_some() || self.typing.is_some() {
            self.sweeper.dropped();
            return;
        }
        let physical = profile_metrics();
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            self.sweeper.dropped();
            return;
        };
        let (x, y) = kobo_ui::logical_point(self.orientation, physical.width, x, y);
        let layout = self
            .screen
            .layout_with(&physical.oriented(self.orientation), &self.chrome);
        if let Some(sweep) = self.sweeper.begin(&layout, x, y) {
            self.record(format!("sweep: {sweep:?}"));
            self.wash = Some(sweep);
            self.commit_frame();
        }
    }

    /// What a sweep under way makes of a finger's event: the runtime's rules,
    /// in [`kobod::sweep::Sweeper`], with the panel drawn as it would be.
    fn sweep_event(&mut self, event: kobo_hal::TouchEvent, millis: u64) -> Swept {
        use kobo_hal::TouchEvent;
        match event {
            TouchEvent::Down { x, y } => {
                self.sweeper.landed(x, y, millis);
                if self.screen.overlay.is_some()
                    && self.screen.sweep
                    && self.switcher.is_none()
                    && self.typing.is_none()
                {
                    let physical = profile_metrics();
                    if let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) {
                        let (x, y) = kobo_ui::logical_point(self.orientation, physical.width, x, y);
                        let layout = self
                            .screen
                            .layout_with(&physical.oriented(self.orientation), &self.chrome);
                        if let Some(run) = self.sweeper.grab(&layout, x, y) {
                            self.wash = Some(run);
                            self.commit_frame();
                            return Swept::Taken(None);
                        }
                    }
                }
            }
            TouchEvent::Move { x, y } | TouchEvent::Up { x, y } if self.sweeper.is_drawing() => {
                let physical = profile_metrics();
                if let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) {
                    let (x, y) = kobo_ui::logical_point(self.orientation, physical.width, x, y);
                    if let Some(sweep) = self.sweeper.reached(x, y) {
                        self.record(format!("sweep: {sweep:?}"));
                        self.wash = Some(sweep);
                        self.commit_frame();
                    }
                }
                if matches!(event, TouchEvent::Move { .. }) {
                    return Swept::Taken(None);
                }
                return Swept::Taken(self.sweeper.lifted().map(|lifted| match lifted {
                    kobod::sweep::Lifted::Word { action, hit } => Message::TextHold {
                        action,
                        context: hit.context,
                        start: hit.start,
                        end: hit.end,
                    },
                    kobod::sweep::Lifted::Run { action, sweep } => {
                        Message::TextSweep { action, sweep }
                    }
                }));
            }
            TouchEvent::Move { x, y } => self.sweeper.moved(x, y),
            TouchEvent::Up { .. } => {
                self.sweeper.lifted();
            }
            TouchEvent::Cancel | TouchEvent::Pinch { .. } => {
                if self.sweeper.dropped() {
                    self.wash = None;
                    self.commit_frame();
                }
            }
        }
        Swept::Passed
    }

    fn input_event(&mut self, event: kobo_hal::TouchEvent, held: bool) -> Option<Message> {
        // A finger that arrives before the list of open applications was
        // drawn was aimed at the application, so the list gives way to it.
        // Decided on the first thing the finger does and not when it lifts:
        // a list left waiting would be drawn under the finger and the lift
        // would choose from it.
        if self.switcher.as_ref().is_some_and(|open| !open.drawn()) {
            self.switcher = None;
        }
        let (kobo_hal::TouchEvent::Up { x, y } | kobo_hal::TouchEvent::Pinch { x, y, .. }) = event
        else {
            return None;
        };
        let raw = POSE.display_to_touch(x, y)?;
        self.last_touch = Some(SimulatedTouch {
            display: (x, y),
            raw,
        });
        let physical = profile_metrics();
        let (x, y) = kobo_ui::logical_point(
            self.orientation,
            physical.width,
            i32::try_from(x).ok()?,
            i32::try_from(y).ok()?,
        );
        if let kobo_hal::TouchEvent::Pinch { zoom_in, .. } = event {
            if self.switcher.is_some() {
                return None;
            }
            let layout = self
                .screen
                .layout_with(&physical.oriented(self.orientation), &self.chrome);
            return layout
                .hit_pinch(x, y, zoom_in)
                .map(|action| Message::Action { action });
        }
        // While the list of open applications is drawn, a finger chooses
        // from it or dismisses it and the application underneath hears
        // nothing.
        if let Some(open) = self.switcher.take() {
            let layout = self
                .screen
                .layout_with(&physical.oriented(self.orientation), &self.chrome);
            let outcome = open.touch(&layout, x, y);
            self.switcher = Some(open);
            self.settle_switcher(outcome);
            return None;
        }
        // Showing and hiding the bar is the shell's, and is answered before
        // anything is offered to the application: the band belongs to the way
        // out, and an application cannot take it.
        if let Some(state) = kobo_ui::top_bar_touch_at(
            &self.drawn_screen,
            &physical.oriented(self.orientation),
            &self.chrome,
            self.top_bar,
            (x, y),
        ) {
            self.top_bar = state;
            self.compose_chrome();
            self.commit_frame();
            return None;
        }
        let layout = self
            .screen
            .layout_with(&physical.oriented(self.orientation), &self.chrome);
        if let Some((action, hit)) = layout.text_gesture(x, y, held) {
            return Some(Message::TextHold {
                action,
                context: hit.context,
                start: hit.start,
                end: hit.end,
            });
        }
        let action = if held {
            layout.hit_hold(x, y).or_else(|| layout.hit_test(x, y))
        } else {
            layout.hit_test(x, y)
        }?;
        Some(Message::Action { action })
    }

    fn effective_hardware(&self) -> kobo_policy::DeviceState {
        kobo_policy::DeviceState {
            battery_percent: if self.scenario == Scenario::LowBattery {
                5
            } else {
                self.hardware.battery_percent
            },
            ..self.hardware
        }
    }

    fn observe_hardware(&mut self) {
        let observed = self.effective_hardware();
        self.services
            .observe_battery(observed.battery_percent, observed.charging);
        self.services
            .observe_frontlight(observed.frontlight_percent);
        self.services.observe_warmth(observed.warmth_percent);
        // The modelled lamp has few settings, so what was observed is taken
        // back as the setting it landed on. The inspector and a route then
        // read the number an application is told.
        self.hardware.warmth_percent = self.services.state().warmth_percent;
        self.services.set_magnet(observed.magnet_present);
    }

    /// Redraws the band when a Wi-Fi request changed what it shows.
    ///
    /// The band samples the radio only when the chrome is rebuilt, and a Wi-Fi
    /// reply rebuilds nothing on its own, so switching Wi-Fi off left the old
    /// mark on screen until something unrelated redrew it. A frame is
    /// committed only when the mark moved, so a scan does not repaint.
    fn follow_radio(&mut self) {
        let marks = |state: &Self| {
            state
                .chrome
                .status
                .as_ref()
                .map(|status| status.marks.clone())
        };
        let before = marks(self);
        self.update_chrome();
        if marks(self) != before {
            self.commit_frame();
        }
    }

    fn update_chrome(&mut self) {
        if let Ok(snapshot) = self.time.now() {
            self.clock_snapshot = snapshot;
        }
        let signal = if self.scenario == Scenario::Offline {
            kobo_ui::Signal::Off
        } else {
            // The same radio Settings switches, so the band follows it.
            // A poisoned lock draws what the band drew before this read
            // the radio at all, rather than failing a frame over it.
            RADIO
                .lock()
                .map_or(kobo_ui::Signal::Strong, |radio| radio.signal())
        };
        let status = kobo_ui::Status::standard(
            self.clock_snapshot.hour_minute().map_or_else(
                || "--:--".into(),
                |(hour, minute)| owner_time_format().time(hour, minute),
            ),
            Some(kobo_ui::Percent::new(
                self.effective_hardware().battery_percent,
            )),
            self.hardware.charging,
            signal,
            // A reader draws the headphones only while something is
            // connected over Bluetooth, and nothing ever connects to the
            // simulator, so every capture showing them was wrong.
            false,
        )
        .with_tailnet(simulated_tailnet_connected());
        let base = self.base_screen();
        // The list of open applications has the band and nothing else of
        // the runtime's: it is not a place, so it has no way back, and a
        // notice waits until it is gone.
        let listing = self.listing();
        let notice = self
            .notice
            .as_ref()
            .filter(|(_, opens, _)| {
                !listing
                    && kobod::notices::room_for(
                        opens,
                        kobod::notices::room_on(Some(&base), self.typing.is_some()),
                    ) == kobod::notices::Room::Show
            })
            .map(|(_, _, card)| card.clone());
        self.chrome = kobo_ui::Chrome::for_screen(
            &base,
            listing || self.app_name == "launcher",
            Some(status),
        )
        .with_appearance(profile_appearance())
        .with_scheme(profile_scheme())
        .with_notice(notice);
    }

    /// Whether the list of open applications is what is on the panel.
    fn listing(&self) -> bool {
        self.switcher
            .as_ref()
            .is_some_and(kobod::switcher::Switcher::drawn)
    }

    /// What the shell draws its chrome around: the list of open
    /// applications while that is drawn, the open text field, if the
    /// application asked for one, or else the screen it drew.
    fn base_screen(&self) -> Screen {
        if let Some(open) = self.switcher.as_ref().filter(|open| open.drawn()) {
            return open.screen(&profile_metrics().oriented(self.orientation));
        }
        match &self.typing {
            Some((_, field)) => field.screen(
                Some(&self.drawn_screen),
                &profile_metrics().oriented(self.orientation),
            ),
            None => self.drawn_screen.clone(),
        }
    }

    /// Rebuilds the displayed screen from the one the application drew, for
    /// the bar state the shell is currently in.
    fn compose_chrome(&mut self) {
        self.screen = kobo_ui::ensure_way_back_revealed(
            self.base_screen(),
            &self.chrome,
            &self.app_name,
            self.top_bar,
        );
    }

    /// Draws the text field again, or the application's screen once it
    /// has closed, as a paint a driver can wait for.
    fn repaint_field(&mut self) {
        self.update_chrome();
        self.compose_chrome();
        self.paints = self.paints.saturating_add(1);
        self.commit_frame();
    }

    /// Reads the inbox, puts up or takes down the card, and returns what the
    /// application has to be told: the list, to the launcher, when it changed.
    ///
    /// The device's rules exactly, on the simulator's clock: the inbox is read
    /// four times a second rather than every two, so a route that raises a
    /// notice sees it at once, and the card stays its full four seconds.
    fn tend_notices(&mut self, now: Instant) -> Vec<Message> {
        let mut told = std::mem::take(&mut self.notice_chores.to_tell);
        if self.power_state != kobod::power::State::Awake {
            self.notice_chores.slept = true;
        }
        let library = simulated_library_root();
        let launcher = self.app_name == "launcher";
        let notices = self
            .notices
            .get_or_insert_with(|| kobod::notices::Notices::open(&simulated_notices_folder()));
        if self
            .notice_chores
            .read_at
            .is_none_or(|at| now.saturating_duration_since(at) >= NOTICE_POLL)
        {
            self.notice_chores.read_at = Some(now);
            let (arrived, discarded) = notices.collect(kobod::notices::now_millis());
            if arrived + discarded > 0 {
                self.logs
                    .push(format!("notices: {arrived} arrived, {discarded} discarded"));
            }
            if arrived > 0 && launcher && self.notice_chores.told {
                told.push(Message::Notices(notices.list(
                    &library,
                    false,
                    kobod::notices::builtin_mark,
                )));
            }
        }
        if launcher && !self.notice_chores.told && self.paints > 0 {
            self.notice_chores.told = true;
            told.push(Message::Notices(notices.list(
                &library,
                false,
                kobod::notices::builtin_mark,
            )));
        }
        let room = if self.power_state == kobod::power::State::Awake
            && self.lifecycle == Lifecycle::Foreground
            && self.switcher.is_none()
        {
            kobod::notices::room_on(Some(&self.drawn_screen), self.typing.is_some())
        } else {
            kobod::notices::Room::Hold
        };
        if self.tend_battery(now) {
            return told;
        }
        let notices = self
            .notices
            .get_or_insert_with(|| kobod::notices::Notices::open(&simulated_notices_folder()));
        let battery_up = matches!(self.notice, Some((_, kobod::notices::Opens::Battery, _)));
        if self.notice.as_ref().is_some_and(|(until, opens, _)| {
            now >= *until || kobod::notices::room_for(opens, room) != kobod::notices::Room::Show
        }) {
            self.notice = None;
            notices.card_gone();
            self.record("notice: gone".into());
            self.panel.clean_next();
            self.repaint_field();
        } else if self.notice_chores.battery_card.is_some()
            && kobod::notices::room_for(&kobod::notices::Opens::Battery, room)
                == kobod::notices::Room::Show
        {
            notices.card_gone();
            let card = self.notice_chores.battery_card.take();
            self.notice = card.map(|card| {
                (
                    now + Duration::from_millis(kobod::notices::SHOWN_FOR_MS),
                    kobod::notices::Opens::Battery,
                    card,
                )
            });
            self.record("notice: battery warning shown".into());
            self.repaint_field();
        } else if notices.waiting() && !battery_up {
            match room {
                kobod::notices::Room::Quiet => notices.keep_quiet(),
                kobod::notices::Room::Hold => {}
                kobod::notices::Room::Show => {
                    if let Some(shown) =
                        notices.announce(self.notice_chores.slept, kobod::notices::builtin_mark)
                    {
                        self.notice_chores.slept = false;
                        self.notice = Some((
                            now + Duration::from_millis(kobod::notices::SHOWN_FOR_MS),
                            shown.opens,
                            shown.card,
                        ));
                        self.record("notice: shown".into());
                        self.repaint_field();
                    }
                }
            }
        }
        told
    }

    /// Reads the modelled battery as the device's loop reads its gauge, and
    /// returns whether it ran out, which ends the session as the device does:
    /// the empty battery screen goes up and stays, and the reader is off.
    fn tend_battery(&mut self, now: Instant) -> bool {
        if self.notice_chores.powered_off {
            return true;
        }
        let observed = self.effective_hardware();
        match self
            .notice_chores
            .battery
            .observe(observed.battery_percent, observed.charging, now)
        {
            Some(kobod::battery::Call::Warn(percent)) => {
                self.notice_chores.battery_card = Some(kobod::battery::card(percent));
            }
            Some(kobod::battery::Call::Empty) => {
                self.notice_chores.powered_off = true;
                self.notice = None;
                let screen = kobod::battery::empty_screen(&profile_metrics());
                let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
                kobo_ui::render_oriented(
                    &screen,
                    &profile_metrics(),
                    &kobo_ui::Chrome::with_back(false)
                        .with_appearance(profile_appearance())
                        .with_scheme(profile_scheme()),
                    &(),
                    &mut surface,
                    None,
                    kobo_ui::Orientation::Portrait,
                );
                // Drawn whole, as the device draws it with a fresh planner,
                // because it is the last screen and stays for good.
                self.panel.clean_next();
                self.panel.update(&surface);
                self.record(format!(
                    "battery: {}% and not charging; the session ended and the reader powered off",
                    observed.battery_percent
                ));
                return true;
            }
            None => {}
        }
        if observed.charging {
            self.notice_chores.battery_card = None;
            if let Some((until, kobod::notices::Opens::Battery, _)) = self.notice.as_mut() {
                *until = now;
            }
        }
        false
    }

    /// Answers one of the launcher's notice requests, as the device does.
    fn notice_request(
        &mut self,
        request: &kobo_protocol::DeviceRequest,
    ) -> kobo_protocol::DeviceResult {
        use kobo_protocol::{DeviceError, DeviceRequest, DeviceResult};
        let library = simulated_library_root();
        let notices = self
            .notices
            .get_or_insert_with(|| kobod::notices::Notices::open(&simulated_notices_folder()));
        let (result, changed) = match request {
            DeviceRequest::MarkNoticesRead => (DeviceResult::Done, notices.mark_read()),
            DeviceRequest::ClearNotices => {
                notices.clear();
                (DeviceResult::Done, true)
            }
            DeviceRequest::OpenNotice { id } => match notices.target(*id, &library) {
                Some((app, document)) => {
                    let note = format!("notice: open {document} in {app}");
                    self.record(note);
                    return DeviceResult::Done;
                }
                None => (DeviceResult::Failed(DeviceError::NotFound), false),
            },
            _ => (DeviceResult::Failed(DeviceError::InvalidInput), false),
        };
        if changed {
            let list = notices.list(&library, false, kobod::notices::builtin_mark);
            self.notice_chores.to_tell.push(Message::Notices(list));
        }
        result
    }

    /// Answers a tap on the card. The simulator hosts one application, so an
    /// article's opening is noted rather than performed; the list opens in
    /// the launcher as it does on the device.
    fn notice_tapped(&mut self) -> Vec<Message> {
        let Some((_, opens, _)) = self.notice.take() else {
            return Vec::new();
        };
        if let Some(notices) = self.notices.as_mut() {
            notices.card_gone();
        }
        self.panel.clean_next();
        self.repaint_field();
        if opens == kobod::notices::Opens::Battery {
            self.record("notice: battery warning put away".into());
            return Vec::new();
        }
        let library = simulated_library_root();
        let Some(notices) = self.notices.as_ref() else {
            return Vec::new();
        };
        if let kobod::notices::Opens::One(id) = opens {
            if let Some((app, document)) = notices.target(id, &library) {
                self.record(format!("notice: open {document} in {app}"));
                return Vec::new();
            }
        }
        let told = if self.app_name == "launcher" {
            vec![Message::Notices(notices.list(
                &library,
                true,
                kobod::notices::builtin_mark,
            ))]
        } else {
            Vec::new()
        };
        self.record("notice: open the list".into());
        told
    }

    /// Notes a page press on a reader that has no page-turn buttons.
    ///
    /// The press is still delivered, because the injection contract lets an
    /// app's button path be exercised at any panel size. The note makes a
    /// journey that only works by pressing them visible as one.
    fn note_page_press(&mut self) {
        if !self.page_keys {
            self.record(format!(
                "note: {} has no page-turn buttons; delivered for testing only",
                PROFILE.model
            ));
        }
    }

    fn record(&mut self, mut message: String) {
        if let Some((end, _)) = message.char_indices().nth(4096) {
            message.truncate(end);
        }
        self.logs.push(message);
        if self.logs.len() > 64 {
            self.logs.remove(0);
        }
    }

    /// Asks the runtime to leave this application for the one it came from.
    fn leave(&mut self) {
        self.back_offer.clear();
        self.navigation.clear();
        self.navigation.push_back("launcher".into());
        self.leaving = true;
    }

    /// Draws `screen`, or keeps it as the application's first; see
    /// [`kobod::opening`]. Returns whether it is the first one kept, which
    /// somebody then has to draw when it is due.
    ///
    /// Only where applications open over one another, as on a reader. One
    /// application on its own has nothing under it to leave on the panel.
    fn draw(&mut self, screen: Screen, now: Instant) -> bool {
        if !self.runtime_navigation || self.app_name == "launcher" {
            self.set_screen(screen);
            return false;
        }
        let waiting = self.opening.wait(now).is_some();
        match self.opening.drew(screen, now) {
            Some(screen) => {
                self.set_screen(screen);
                false
            }
            None => !waiting,
        }
    }

    fn set_screen(&mut self, mut screen: Screen) {
        self.input.set_pinch_steps(screen.tracks_picture());
        self.fonts.resolve_screen(&mut screen);
        self.back_offer.answer(1);
        // Background callbacks can repaint the same page while a reader
        // reaches for Back. Only a different screen dismisses its bar.
        if self.top_bar == kobo_ui::TopBarState::Shown && self.drawn_screen != screen {
            self.top_bar = kobo_ui::TopBarState::Hidden;
        }
        self.drawn_screen = screen.clone();
        self.screen = screen;
        self.over = false;
        // The wash stays only if a finger is still drawing it and its words
        // are on the new screen; see [`kobod::sweep::Sweeper::redrawn`].
        self.wash = if self.sweeper.is_drawing() {
            let layout = self
                .screen
                .layout_with(&profile_metrics().oriented(self.orientation), &self.chrome);
            self.sweeper.redrawn(&layout)
        } else {
            None
        };
        self.redrawn =
            self.listing() || (self.runtime_navigation && self.lifecycle == Lifecycle::Background);
        self.update_chrome();
        self.compose_chrome();
        self.paints = self.paints.saturating_add(1);
        self.record(format!("screen: {} paint: {}", self.screen.id, self.paints));
        self.commit_frame();
    }

    fn commit_frame(&mut self) {
        if self.power_state == kobod::power::State::Suspended
            || self.notice_chores.powered_off
            || (self.runtime_navigation && self.lifecycle == Lifecycle::Background)
            // An application that has drawn nothing leaves the panel as the
            // one before it left it.
            || self.over
        {
            return;
        }
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        let swept;
        let screen = match self.wash {
            Some(sweep) => {
                let mut page = self.screen.clone();
                if let Some(action) = self.sweeper.handle_action() {
                    page.lift_selection_menu(action);
                }
                swept = page.swept(sweep);
                &swept
            }
            None => &self.screen,
        };
        kobo_ui::render_oriented(
            screen,
            &profile_metrics(),
            &self.chrome,
            self.shown_pictures(),
            &mut surface,
            None,
            self.orientation,
        );
        let before = self.panel.planner.refreshes();
        self.panel.update(&surface);
        if let Some(transition) = self
            .panel
            .last
            .as_ref()
            .filter(|transition| transition.refresh != before)
        {
            self.record(format!(
                "refresh: {} waveform: {} full: {}",
                transition.refresh,
                transition.waveform.name(),
                transition.full
            ));
        }
    }

    fn active_pictures(&self) -> &kobo_ui::PictureCache {
        if self.scenario == Scenario::CachePressure {
            &self.pressure_pictures
        } else {
            &self.pictures
        }
    }

    /// The pictures of whatever is on the panel: the application's own, or
    /// the list of open applications' while that is drawn.
    fn shown_pictures(&self) -> &dyn kobo_ui::Pictures {
        match &self.switcher {
            Some(open) if open.drawn() => open,
            _ => self.active_pictures(),
        }
    }

    /// Applies what a connected keyboard sent, in order, and returns the
    /// keys that are for the application or its text field to hear.
    ///
    /// The runtime's own keys are taken here, before either: the ones that
    /// move between applications. What is held and what was let go reaches
    /// nothing but the switcher.
    fn keyed(&mut self, events: Vec<kobo_hal::keys::KeyEvent>, millis: u64) -> Vec<Message> {
        use kobo_hal::keys::KeyEvent;
        use kobod::switcher::{Outcome, Shortcut};
        let mut heard = Vec::new();
        for event in events {
            // An application already on its way forward takes the list with
            // it, and nothing more is decided on a list that is leaving.
            if self.switcher.is_some() && !self.navigation.is_empty() {
                continue;
            }
            match (event, self.switcher.as_mut()) {
                (KeyEvent::Press(press), Some(open)) => {
                    let outcome = open.key(press, &profile_metrics().oriented(self.orientation));
                    self.settle_switcher(outcome);
                }
                (KeyEvent::Held(modifiers), Some(open)) => {
                    let outcome = open.held(modifiers);
                    self.settle_switcher(outcome);
                }
                (KeyEvent::Gone, Some(_)) => self.settle_switcher(Outcome::PutAway),
                (KeyEvent::Press(press), None) => match kobod::switcher::shortcut(press) {
                    Some(Shortcut::Switch { back }) => {
                        let front = self
                            .hosted
                            .iter()
                            .position(|name| *name == self.app_name)
                            .and_then(|index| self.running.get(index))
                            .map(|app| app.id);
                        self.switcher = front.and_then(|front| {
                            kobod::switcher::Switcher::open(
                                self.running.clone(),
                                front,
                                back,
                                millis,
                            )
                        });
                    }
                    Some(Shortcut::Home) => {
                        if self.runtime_navigation {
                            self.back_offer.clear();
                            self.navigation.clear();
                            self.navigation.push_back("launcher".into());
                            self.leaving = false;
                            if self.app_name != "launcher" {
                                self.input.drop_gesture();
                            }
                        }
                    }
                    None => heard.push(Message::Key(press)),
                },
                (KeyEvent::Held(_) | KeyEvent::Gone, None) => {}
            }
        }
        heard
    }

    /// Carries out what the switcher decided.
    ///
    /// Going to another application is asked of the runtime the way a launch
    /// is, by name, and the runtime takes the list off as it brings that
    /// application forward. Until it has, the list stays where it is, so
    /// what is on the panel is never something nothing here is drawing.
    fn settle_switcher(&mut self, outcome: kobod::switcher::Outcome) {
        use kobod::switcher::Outcome;
        // A finger already down was aimed at the screen this takes away.
        if self
            .switcher
            .as_ref()
            .is_some_and(|open| open.replaces_screen(outcome))
        {
            self.input.drop_gesture();
        }
        let front = self.switcher.as_ref().map(kobod::switcher::Switcher::front);
        let wanted = match outcome {
            Outcome::Switch(id) if Some(id) != front => self
                .running
                .iter()
                .position(|app| app.id == id)
                .and_then(|index| self.hosted.get(index))
                .cloned(),
            _ => None,
        };
        match (outcome, wanted) {
            (Outcome::Nothing, _) => {}
            (Outcome::Draw, _) => self.repaint_field(),
            (Outcome::Switch(_), Some(name)) => {
                self.back_offer.clear();
                self.navigation.clear();
                self.leaving = false;
                self.record(format!("switcher: {name}"));
                self.navigation.push_back(name);
            }
            (Outcome::Switch(_) | Outcome::PutAway, _) => {
                if self.switcher.take().is_some_and(|open| open.drawn()) {
                    self.repaint_field();
                }
            }
        }
    }

    /// Draws the list once its shortcut has been held past the grace, and
    /// puts it away when what it lists is no longer what is running. Called
    /// on every turn of the runtime's loop.
    ///
    /// `quiet` is whether that turn found no request waiting, which the list
    /// waits for before it is drawn: see [`kobod::switcher::Switcher::tick`].
    /// A request already waiting may be the modifier being let go.
    fn tend_switcher(&mut self, quiet: bool) {
        use kobod::switcher::Outcome;
        let Some(mut open) = self.switcher.take() else {
            return;
        };
        if !self.navigation.is_empty() {
            self.switcher = Some(open);
            return;
        }
        let overtaken = self.power_state != kobod::power::State::Awake
            || self.lifecycle != Lifecycle::Foreground
            || open
                .ids()
                .any(|id| !self.running.iter().any(|app| app.id == id));
        let outcome = if overtaken {
            Outcome::PutAway
        } else {
            self.time.now().map_or(Outcome::Nothing, |now| {
                open.tick(now.monotonic_millis, quiet)
            })
        };
        if outcome == Outcome::Draw {
            // The list goes up under a finger that was aimed at what it
            // covers.
            self.input.drop_gesture();
            // As on a reader: the list goes up on a clean refresh.
            self.panel.clean_next();
            if let Some(preview) = self.take_picture() {
                open.picture(open.front(), preview);
            }
        }
        self.switcher = Some(open);
        self.settle_switcher(outcome);
    }

    /// Gives the application coming forward what belongs to the one reader
    /// and to neither application: the panel and its history, the hardware,
    /// and the state of the things that are pressed and touched.
    ///
    /// The last of those is what keeps a key honest across the change. Alt
    /// held when its shortcut brought `target` forward is still held, so its
    /// release has to reach the decoder that saw it go down, and when this
    /// application comes back it must not find Alt where it left it. The
    /// same goes for a finger that was down: the gesture ends on whichever
    /// application is in front when it lifts.
    fn hand_over(&mut self, target: &mut Self) {
        target.panel = std::mem::replace(&mut self.panel, panel::PanelPreview::new());
        target.hardware = self.hardware;
        target.scenario = self.scenario;
        target.input = self.input.clone();
        target.observe_hardware();
        if target.paints == 0 {
            target.over = true;
            target.drawn_screen = self.screen.clone();
            target.compose_chrome();
        }
        self.back_offer.clear();
        self.navigation.clear();
    }

    /// Takes the small picture of this application from the last frame it
    /// put on the panel. Nothing from an application that has drawn nothing.
    fn take_picture(&mut self) -> Option<Arc<kobod::switcher::Preview>> {
        if self.paints == 0 {
            return None;
        }
        let preview = Arc::new(kobod::switcher::Preview::of(
            self.panel.surface()?,
            self.orientation,
            kobo_ui::LandscapeTurn::Clockwise,
        ));
        self.preview = Some(Arc::clone(&preview));
        self.redrawn = false;
        Some(preview)
    }

    /// Takes the picture again of an application that has drawn since its
    /// last one without being on the panel, from what it now shows.
    ///
    /// The device draws such an application onto its one surface on the way
    /// to drawing the list. Here each application has a state of its own and
    /// nothing to draw over, so it is drawn on a surface made for the
    /// purpose: the same picture, by a route that costs a simulator nothing
    /// it needs to count.
    fn retake_picture(&mut self) {
        if !self.redrawn || self.listing() {
            return;
        }
        let mut surface = Surface::new(PROFILE.width as usize, PROFILE.height as usize);
        kobo_ui::render_oriented(
            &self.screen,
            &profile_metrics(),
            &self.chrome,
            self.active_pictures(),
            &mut surface,
            None,
            self.orientation,
        );
        self.preview = Some(Arc::new(kobod::switcher::Preview::of(
            &surface,
            self.orientation,
            kobo_ui::LandscapeTurn::Clockwise,
        )));
        self.redrawn = false;
    }

    /// What a press of a page-turn button sends the application, from the
    /// screen that is on the panel. Nothing while an overlay has taken the
    /// page turns away.
    fn page_message(&self, forward: bool) -> Option<Message> {
        let layout = self
            .screen
            .layout_with(&profile_metrics().oriented(self.orientation), &self.chrome);
        match layout.page_turns {
            kobo_ui::PagingState::Declared(turns) => Some(Message::Action {
                action: if forward { turns.next } else { turns.previous },
            }),
            kobo_ui::PagingState::None => Some(Message::PageTurn { forward }),
            kobo_ui::PagingState::SuppressedByOverlay => None,
        }
    }

    fn active_pictures_mut(&mut self) -> &mut kobo_ui::PictureCache {
        if self.scenario == Scenario::CachePressure {
            &mut self.pressure_pictures
        } else {
            &mut self.pictures
        }
    }
}

/// Connected SDK app state and the serialized action writer.
#[derive(Clone, Debug)]
pub struct AppSession {
    state: Arc<Mutex<AppState>>,
    writer: Arc<AppWriter>,
}

impl AppSession {
    /// Whether a drive script asked for the app to be stopped and started
    /// again, clearing the request.
    ///
    /// "Comes back after a restart" is half of what an owner judges an app
    /// by, and a script could only check it by killing `kobo dev` by hand.
    /// The simulator cannot restart a process it does not own, so it records
    /// the request for the owner of the process to act on.
    #[must_use]
    pub fn take_restart_request(&self) -> bool {
        self.state
            .lock()
            .map(|mut state| std::mem::take(&mut state.restarts_pending) > 0)
            .unwrap_or(false)
    }

    /// Returns the most recently received SDK screen.
    #[must_use]
    pub fn screen(&self) -> Screen {
        self.state.lock().map_or_else(
            |poisoned| poisoned.into_inner().screen.clone(),
            |state| state.screen.clone(),
        )
    }

    /// Sends an action to the SDK app. Writes are serialized with a mutex so
    /// complete protocol frames cannot interleave.
    ///
    /// # Errors
    ///
    /// Returns an error if the SDK connection is closed or its writer is poisoned.
    pub fn send_action(&self, action: ActionId) -> io::Result<()> {
        if self.type_into(&Message::Action { action })?
            || !self.route_input(&Message::Action { action })?
        {
            return Ok(());
        }
        self.state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .record(format!("action: {}", action.0));
        write_shared(
            &self.writer,
            &Frame {
                version: kobo_protocol::VERSION,
                request_id: 0,
                message: Message::Action { action },
            },
        )
    }

    fn cancel_tasks(&self) -> io::Result<()> {
        if !self.writer.connected() {
            return Err(io::Error::other("the application is disconnected"));
        }
        let tasks = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .tasks
            .clone()
            .ok_or_else(|| io::Error::other("no task runner in this session"))?;
        tasks
            .lock()
            .map_err(|_| io::Error::other("task lock poisoned"))?
            .cancel_all();
        deliver_task_outcomes(&tasks, &self.writer, &self.state)
    }

    fn replay_input(&self, command: &str) -> io::Result<()> {
        if !self.writer.connected() {
            return Err(io::Error::other("the application is disconnected"));
        }
        let (kind, source) = command
            .split_once(char::is_whitespace)
            .unwrap_or((command, ""));
        let messages = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| io::Error::other("app state lock poisoned"))?;
            if !state.panel.accepts_input() {
                return Err(io::Error::other(
                    "panel must be ready before replaying input",
                ));
            }
            let millis = state.time.now()?.monotonic_millis;
            let mut messages = Vec::new();
            match kind {
                "touch" => {
                    let events = state.input.touch(source, &POSE, millis)?;
                    messages.extend(state.touched(events, millis));
                }
                "fixture-tap" => {
                    if !source.is_empty() {
                        return Err(io::Error::other("fixture-tap takes no arguments"));
                    }
                    let events = state.input.fixture_tap(&POSE, millis)?;
                    messages.extend(state.touched(events, millis));
                }
                "tap" => {
                    let (x, y) = parse_touch(source.as_bytes())
                        .ok_or_else(|| io::Error::other("invalid tap coordinates"))?;
                    let events = state.input.tap(
                        u32::try_from(x).map_err(io::Error::other)?,
                        u32::try_from(y).map_err(io::Error::other)?,
                        &POSE,
                        millis,
                    )?;
                    messages.extend(state.touched(events, millis));
                }
                "gpio" | "page" => {
                    let (turn, turned) = state.pressed(kind, source)?;
                    messages.extend(turned);
                    // A page button means nothing to the list of open
                    // applications, and the page under it is not on the
                    // panel to be turned.
                    if let Some(forward) = turn.filter(|_| state.switcher.is_none()) {
                        state.note_page_press();
                        messages.extend(state.page_message(forward));
                    }
                }
                "key" | "keys" | "press" | "release" => {
                    let events = key_events(&mut state.input, kind, source)?;
                    messages.extend(state.keyed(events, millis));
                }
                "resync" => state.input.resynchronize(source)?,
                _ => {
                    return Err(io::Error::other(
                        "input expects touch, gpio, page, key, keys, press, release or resync",
                    ))
                }
            }
            state.record(input_record(kind, command, messages.len()));
            if state.lifecycle == Lifecycle::Background {
                messages.clear();
            }
            messages
        };
        for message in messages {
            // How the reader is held is a fact about it and not something
            // done to the panel, so no field or card takes it.
            let report = matches!(message, Message::Held { .. });
            if !report && self.taken_by_the_runtime(&message)? {
                continue;
            }
            if let Message::Key(press) = message {
                if !self.listening()? {
                    self.unclaimed(press)?;
                    continue;
                }
            }
            write_shared(
                &self.writer,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 0,
                    message,
                },
            )?;
        }
        Ok(())
    }

    /// Answers a key that neither a text field nor the application took,
    /// on a screen that asked for no keys: the keys that page it and the one
    /// that leaves it, through the paths the page buttons and the way back
    /// use. See [`kobod::switcher::unclaimed`].
    fn unclaimed(&self, press: kobo_protocol::KeyPress) -> io::Result<()> {
        use kobod::switcher::Unclaimed;
        let message = {
            let state = self
                .state
                .lock()
                .map_err(|_| io::Error::other("app state lock poisoned"))?;
            match kobod::switcher::unclaimed(press) {
                Some(Unclaimed::Page { forward }) => state.page_message(forward),
                Some(Unclaimed::Back) => {
                    let layout = state.screen.layout_with(
                        &profile_metrics().oriented(state.orientation),
                        &state.chrome,
                    );
                    kobod::switcher::escape(&state.screen, &layout, &state.chrome).map(|_| {
                        Message::Action {
                            action: ActionId::BACK,
                        }
                    })
                }
                None => None,
            }
        };
        match message {
            Some(Message::Action { action }) if action == ActionId::BACK => {
                self.send_action(action)?;
                // Where the way back leaves for the launcher, a finger still
                // down was aimed at the screen being left.
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                if !state.navigation.is_empty() {
                    state.input.drop_gesture();
                }
                Ok(())
            }
            Some(message) => write_shared(
                &self.writer,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 0,
                    message,
                },
            ),
            None => Ok(()),
        }
    }

    /// Whether the application asked for the keys of a connected keyboard.
    ///
    /// A key goes only to an application that asked. One that never did has
    /// no reading for the frame.
    fn listening(&self) -> io::Result<bool> {
        Ok(self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .listening)
    }

    /// Gives `message` to the open text field, if there is one.
    ///
    /// True when the field took it. While a field is open it takes every
    /// input, because nothing the application drew is on the panel to be
    /// pressed, held or paged.
    fn type_into(&self, message: &Message) -> io::Result<bool> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?;
        // A field held for an application behind another is not on the
        // panel, so input is not its to take.
        if state.runtime_navigation && state.lifecycle == Lifecycle::Background {
            return Ok(false);
        }
        let Some((request_id, mut field)) = state.typing.take() else {
            return Ok(false);
        };
        let step = match message {
            Message::Action { action } => field.press(*action),
            Message::Key(press) => field.key(*press),
            _ => None,
        };
        let finished = match step {
            None => {
                state.typing = Some((request_id, field));
                return Ok(true);
            }
            Some(kobod::text_entry::Step::Redraw) => {
                state.typing = Some((request_id, field));
                state.repaint_field();
                return Ok(true);
            }
            Some(kobod::text_entry::Step::Finished(finished)) => finished,
        };
        let caller = state.app_name.clone();
        let scenario = state.scenario;
        drop(state);
        let result = kobod::text_entry::answer(finished, |install| {
            simulated_credential_request(&self.state, &caller, scenario, install)
                .ok()
                .flatten()
                .unwrap_or(kobo_protocol::DeviceResult::Failed(
                    kobo_protocol::DeviceError::Backend,
                ))
        });
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| io::Error::other("app state lock poisoned"))?;
            state.record(format!("device: text field -> {}", described(&result)));
            state.repaint_field();
        }
        write_shared(
            &self.writer,
            &Frame {
                version: kobo_protocol::VERSION,
                request_id,
                message: Message::DeviceResult(result),
            },
        )?;
        Ok(true)
    }

    fn change_hardware(&self, command: &str) -> io::Result<()> {
        let change = hardware::Change::parse(command).ok_or_else(|| io::Error::other(
            "device expects battery PERCENT charging|unplugged, frontlight PERCENT, warmth PERCENT, cover open|closed, or orientation portrait|landscape"))?;
        let event = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| io::Error::other("app state lock poisoned"))?;
            let before = state.hardware;
            match change {
                hardware::Change::Battery { percent, charging } => {
                    state.hardware.battery_percent = percent;
                    state.hardware.charging = charging;
                }
                hardware::Change::Frontlight(percent) => {
                    state.hardware.frontlight_percent = percent;
                }
                // Refused and not ignored, so a route written for a mapped
                // reader fails loudly on one that is not.
                hardware::Change::Warmth(_) if state.services.warmth_steps().is_none() => {
                    return Err(io::Error::other(
                        "the selected profile has no warmth mapping, so its warmth cannot be set",
                    ));
                }
                hardware::Change::Warmth(percent) => state.hardware.warmth_percent = percent,
                hardware::Change::Cover(present) => state.hardware.magnet_present = present,
                hardware::Change::Orientation(orientation) => state.orientation = orientation,
            }
            state.observe_hardware();
            state.update_chrome();
            state.commit_frame();
            state.record(format!("device observation: {command}"));
            (before.magnet_present != state.hardware.magnet_present
                && state.lifecycle == Lifecycle::Foreground
                && configured_backends()?.holds(kobo_policy::Capability::CoverSensor))
            .then_some(Message::CoverChanged {
                magnet_present: state.hardware.magnet_present,
            })
        };
        if let Some(message) = event {
            write_shared(
                &self.writer,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 0,
                    message,
                },
            )?;
        }
        Ok(())
    }

    fn take_power_fault(&self) -> io::Result<Option<String>> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        Ok(state.power_fault.take())
    }

    fn change_clock(&self, command: &str) -> io::Result<()> {
        let (tasks, due_wake) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| io::Error::other("app state lock poisoned"))?;
            state.time.change(command)?;
            state.record(format!("clock: {command}"));
            state.update_chrome();
            let now = state.time.now()?.monotonic_millis;
            state.ripen(now);
            state.commit_frame();
            let due_wake = match state.scheduled_wake {
                Some(due) if due <= now => {
                    state.scheduled_wake = None;
                    Some(due)
                }
                _ => None,
            };
            (state.tasks.clone(), due_wake)
        };
        if let Some(tasks) = tasks {
            deliver_task_outcomes(&tasks, &self.writer, &self.state)?;
        }
        // A clock crossing a scheduled wake wakes the app that asked for it,
        // the same crossing that completes sleeps that came due.
        if let Some(occurrence) = due_wake {
            write_shared(
                &self.writer,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 0,
                    message: Message::ScheduledWake { occurrence },
                },
            )?;
        }
        Ok(())
    }

    /// Reads the notices inbox and moves the card on, telling the
    /// application anything it has to hear. Cheap when nothing changed, so
    /// the server calls it between requests.
    ///
    /// # Errors
    ///
    /// Returns an error when the application cannot be written to.
    pub fn tend_notices(&self) -> io::Result<()> {
        self.tend(true)
    }

    /// One turn's chores: the notices, and the list of open applications,
    /// which is told whether the turn found the queue of requests empty.
    fn tend(&self, quiet: bool) -> io::Result<()> {
        let told = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| io::Error::other("app state lock poisoned"))?;
            state.tend_switcher(quiet);
            state.tend_notices(Instant::now())
        };
        self.tell(told)
    }

    /// Whether the runtime answers `message` itself rather than passing it
    /// on: a tap on its notice card, a key on its keyboard, or its way back.
    fn taken_by_the_runtime(&self, message: &Message) -> io::Result<bool> {
        Ok(self.notice_tapped(message)?
            || self.type_into(message)?
            || !self.route_input(message)?)
    }

    /// Answers a tap on the runtime's notice card, which never reaches the
    /// application. True when `message` was that tap.
    fn notice_tapped(&self, message: &Message) -> io::Result<bool> {
        if !matches!(message, Message::Action { action } if *action == ActionId::NOTICE) {
            return Ok(false);
        }
        let told = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .notice_tapped();
        self.tell(told)?;
        Ok(true)
    }

    fn tell(&self, messages: Vec<Message>) -> io::Result<()> {
        if !self.writer.connected() {
            return Ok(());
        }
        for message in messages {
            write_shared(
                &self.writer,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 0,
                    message,
                },
            )?;
        }
        Ok(())
    }

    /// Drops a notice into the inbox the way a companion does, and reads the
    /// inbox at once, so a route that raises one can expect it on the next
    /// step.
    fn raise_notice(&self, title: &str) -> io::Result<()> {
        let title = title.trim();
        if title.is_empty() || title.len() > kobo_protocol::MAX_NOTICE_TITLE_LEN {
            return Err(io::Error::other("a notice needs a title of 1 to 256 bytes"));
        }
        let inbox = simulated_notices_folder().join(kobod::notices::INBOX);
        fs::create_dir_all(&inbox)?;
        let record = kobo_json::ObjectBuilder::new()
            .set("kind", "article")
            .set("title", title)
            .set("source", "example.com")
            .set("app", "books")
            .build()
            .to_json();
        let name = format!("{}.json", kobod::notices::now_millis());
        let mut unique = inbox.join(&name);
        let mut count = 0;
        while unique.exists() {
            count += 1;
            unique = inbox.join(format!("{count}-{name}"));
        }
        let part = unique.with_extension("part");
        fs::write(&part, record)?;
        fs::rename(&part, &unique)?;
        self.state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .notice_chores
            .read_at = None;
        self.tend_notices()
    }

    fn send_lifecycle(&self, lifecycle: Lifecycle) -> io::Result<()> {
        write_shared(
            &self.writer,
            &Frame {
                version: kobo_protocol::VERSION,
                request_id: 0,
                message: Message::Lifecycle(lifecycle),
            },
        )?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?;
        state.lifecycle = lifecycle;
        state.record(format!("lifecycle: {lifecycle:?}"));
        let tasks = state.tasks.clone();
        // Whoever delivers outcomes takes the two locks the other way round.
        drop(state);
        if let Some(tasks) = tasks {
            tasks
                .lock()
                .map_err(|_| io::Error::other("task lock poisoned"))?
                .put_away(lifecycle == Lifecycle::Background);
        }
        Ok(())
    }

    fn render_frame(&self, ideal: bool) -> Vec<u8> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .panel
            .grey_frame(ideal)
    }

    fn set_scenario(&self, scenario: Scenario) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?;
        if state.scenario == scenario {
            return Ok(());
        }
        state.scenario = scenario;
        if let Ok(mut reader) = state.reader_scenario.lock() {
            *reader = scenario;
        }
        state.observe_hardware();
        if scenario == Scenario::CachePressure {
            state.pressure_pictures = kobo_ui::PictureCache::new(256 * 1024);
        }
        state.record(format!("scenario: {}", scenario.name()));
        state.update_chrome();
        state.commit_frame();
        let tasks = state.tasks.clone();
        drop(state);
        // Requests are refused as they come. What is open already has to be
        // ended here, as it is when a reader loses its network.
        let is_cut_off = matches!(
            scenario,
            Scenario::Offline | Scenario::HostDown | Scenario::PermissionDenied
        );
        if let Some(tasks) = tasks.filter(|_| is_cut_off) {
            tasks
                .lock()
                .map_err(|_| io::Error::other("task lock poisoned"))?
                .close_sockets();
        }
        Ok(())
    }

    #[cfg(test)]
    fn touch_action(&self, x: i32, y: i32) -> Option<ActionId> {
        let display = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
        let raw = POSE.display_to_touch(display.0, display.1)?;
        let mapped = POSE.touch_to_display(raw.0, raw.1)?;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.panel.accepts_input() {
            return None;
        }
        state.last_touch = Some(SimulatedTouch {
            display: mapped,
            raw,
        });
        let physical = profile_metrics();
        let (x, y) = kobo_ui::logical_point(
            state.orientation,
            physical.width,
            i32::try_from(mapped.0).ok()?,
            i32::try_from(mapped.1).ok()?,
        );
        state
            .screen
            .layout_with(&physical.oriented(state.orientation), &state.chrome)
            .hit_test(x, y)
    }

    #[allow(clippy::too_many_lines, reason = "one explicit route table")]
    fn handle_http(&self, mut stream: TcpStream) -> io::Result<()> {
        let request = read_request(&mut stream)?;
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/") => write_response(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                SHELL.as_bytes(),
            ),
            ("GET", "/frame") => {
                let frame = self.render_frame(false);
                write_response(&mut stream, 200, "application/octet-stream", &frame)
            }
            ("GET", "/ideal-frame") => {
                let frame = self.render_frame(true);
                write_response(&mut stream, 200, "application/octet-stream", &frame)
            }
            ("GET", "/capture" | "/ideal-capture" | "/colour-capture") => {
                let body = {
                    let state = self
                        .state
                        .lock()
                        .map_err(|_| io::Error::other("app state lock poisoned"))?;
                    let ideal = request.path != "/capture";
                    let (frame, rgb) =
                        panel_capture(&state.panel, ideal, request.path == "/colour-capture");
                    capture::View {
                        app: &state.app_name,
                        mode: if state.runtime_navigation {
                            "multi-app"
                        } else {
                            "single-app"
                        },
                        screen: &state.screen,
                        source: &state.capture_source,
                        paints: state.paints,
                        orientation: state.orientation,
                        simulation: state.simulation_json(),
                        frame: &frame,
                        ideal,
                        rgb,
                    }
                    .pack()?
                };
                write_response(&mut stream, 200, "application/octet-stream", &body)
            }
            ("GET", "/activity") => {
                let body = self
                    .writer
                    .activity
                    .lock()
                    .map_err(|_| io::Error::other("simulator activity lock poisoned"))?
                    .json();
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
            ("GET", "/simulation") => {
                let body = {
                    let state = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.simulation_json()
                };
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
            ("GET", "/layout") => {
                let body = {
                    let state = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    layout_json_with_chrome(
                        &state.screen,
                        state.paints,
                        state.orientation,
                        &state.chrome,
                    )
                };
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
            ("GET", "/diagnostics") => {
                let body = {
                    let state = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    diagnostics_json_with_chrome(
                        &state.screen,
                        state.shown_pictures(),
                        state.orientation,
                        &state.chrome,
                    )
                };
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
            ("POST", "/tasks") if request.body == b"cancel" => match self.cancel_tasks() {
                Ok(()) => write_response(&mut stream, 200, "text/plain", b"cancellation requested"),
                Err(error) => {
                    write_response(&mut stream, 400, "text/plain", error.to_string().as_bytes())
                }
            },
            ("POST", "/session") if request.body == b"disconnect" => {
                self.writer.close();
                write_response(
                    &mut stream,
                    200,
                    "text/plain",
                    b"application connection closed",
                )
            }
            ("GET", "/input") => {
                let state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                write_response(
                    &mut stream,
                    200,
                    "application/json",
                    state.input.json().to_json().as_bytes(),
                )
            }
            ("POST", "/input") => {
                match self.replay_input(std::str::from_utf8(&request.body).unwrap_or("")) {
                    Ok(()) => write_response(&mut stream, 200, "text/plain", b"ok"),
                    Err(error) => {
                        write_response(&mut stream, 400, "text/plain", error.to_string().as_bytes())
                    }
                }
            }
            ("POST", "/wifi-fixture") => match radio::Interface::parse(&request.body) {
                Some(interface) => {
                    RADIO
                        .lock()
                        .map_err(|_| io::Error::other("simulated radio lock poisoned"))?
                        .set_interface(interface);
                    write_response(
                        &mut stream,
                        200,
                        "text/plain",
                        b"synthetic wifi fixture set",
                    )
                }
                None => write_response(
                    &mut stream,
                    400,
                    "text/plain",
                    b"wifi fixture expects normal, interface-missing, or interface-down",
                ),
            },
            ("POST", "/shell-fault") => {
                let fault = match request.body.as_slice() {
                    b"helper-missing" => Some(kobo_protocol::ShellError::Unavailable),
                    b"helper-start-failed" => Some(kobo_protocol::ShellError::Failed),
                    _ => None,
                };
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?;
                if !state.runtime_navigation || state.shell_fault.is_some() || fault.is_none() {
                    write_response(
                        &mut stream,
                        400,
                        "text/plain",
                        b"fault needs runtime mode and an empty slot",
                    )
                } else {
                    state.shell_fault = fault;
                    write_response(
                        &mut stream,
                        200,
                        "text/plain",
                        b"synthetic shell fault queued",
                    )
                }
            }
            ("POST", "/power-fault") => {
                let command = std::str::from_utf8(&request.body).unwrap_or("");
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?;
                if !state.runtime_navigation
                    || state.power_fault.is_some()
                    || command.len() > 32
                    || !matches!(
                        command,
                        "permission-veto"
                            | "alarm-absent"
                            | "alarm-failed"
                            | "immediate-wake"
                            | "duplicate-wake"
                    )
                {
                    write_response(
                        &mut stream,
                        400,
                        "text/plain",
                        b"fault control needs runtime mode, known fault, and empty slot",
                    )
                } else {
                    state.power_fault = Some(command.to_owned());
                    write_response(&mut stream, 200, "text/plain", b"synthetic fault queued")
                }
            }
            ("GET", "/power") => {
                let state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?;
                let body = match &state.power_status {
                    kobo_json::Value::Null => {
                        let now = state.time.now()?.monotonic_millis;
                        kobo_json::ObjectBuilder::new()
                            .set("monotonicMillis", now.to_string())
                            .set("wakeUntil", state.wake_until.to_string())
                            .set("wakeHeld", state.wake_until > now)
                            .set(
                                "scheduledWake",
                                state
                                    .scheduled_wake
                                    .map_or(kobo_json::Value::Null, |due| due.to_string().into()),
                            )
                            .build()
                            .to_json()
                    }
                    status => status.to_json(),
                };
                write_response(&mut stream, 200, "application/json", body.as_bytes())
            }
            ("POST", "/power") => {
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?;
                match runtime::power::Input::parse(std::str::from_utf8(&request.body).unwrap_or("")) {
                    Some(input) if state.runtime_navigation && state.power_request.is_none() => {
                        state.power_request = Some(input);
                        write_response(&mut stream, 200, "text/plain", b"power request queued")
                    }
                    _ => write_response(&mut stream, 400, "text/plain", b"power controls need runtime mode, a valid command and an empty request slot"),
                }
            }
            ("GET", "/panel") => {
                let state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                write_response(
                    &mut stream,
                    200,
                    "application/json",
                    state.panel.state_json().to_json().as_bytes(),
                )
            }
            ("POST", "/panel") => {
                let command = std::str::from_utf8(&request.body).unwrap_or("");
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                match state.panel.control(command) {
                    Ok(()) => {
                        state.record(format!("panel: {command}"));
                        write_response(&mut stream, 200, "text/plain", b"ok")
                    }
                    Err(error) => {
                        write_response(&mut stream, 400, "text/plain", error.to_string().as_bytes())
                    }
                }
            }
            ("GET", "/device") => {
                let state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                let body = hardware::json(
                    state.effective_hardware(),
                    state.orientation,
                    state.services.warmth_steps(),
                )
                .to_json();
                write_response(&mut stream, 200, "application/json", body.as_bytes())
            }
            ("GET", "/wifi") => {
                let body = RADIO
                    .lock()
                    .map_err(|_| io::Error::other("simulated radio lock poisoned"))?
                    .json()
                    .to_json();
                write_response(&mut stream, 200, "application/json", body.as_bytes())
            }
            ("POST", "/wifi") => {
                match radio::Fault::parse(std::str::from_utf8(&request.body).unwrap_or("")) {
                    Some(fault) => {
                        RADIO
                            .lock()
                            .map_err(|_| io::Error::other("simulated radio lock poisoned"))?
                            .set_fault(fault);
                        self.state
                            .lock()
                            .map_err(|_| io::Error::other("app state lock poisoned"))?
                            .record(format!("wifi fault: {}", fault.name()));
                        write_response(&mut stream, 200, "text/plain", b"ok")
                    }
                    None => write_response(
                        &mut stream,
                        400,
                        "text/plain",
                        b"wifi expects none, absent, hung, unresponsive, or wrong-password",
                    ),
                }
            }
            ("POST", "/device") => {
                match self.change_hardware(std::str::from_utf8(&request.body).unwrap_or("")) {
                    Ok(()) => write_response(&mut stream, 200, "text/plain", b"ok"),
                    Err(error) => {
                        write_response(&mut stream, 400, "text/plain", error.to_string().as_bytes())
                    }
                }
            }
            ("GET", "/clock") => {
                let state = self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                let body = state.time.json(state.time.now()?).to_json();
                write_response(&mut stream, 200, "application/json", body.as_bytes())
            }
            ("POST", "/clock") => {
                let command = std::str::from_utf8(&request.body).unwrap_or("");
                match self.change_clock(command) {
                    Ok(()) => write_response(&mut stream, 200, "text/plain", b"ok"),
                    Err(error) => {
                        write_response(&mut stream, 400, "text/plain", error.to_string().as_bytes())
                    }
                }
            }
            ("POST", "/touch") => {
                if !self
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?
                    .panel
                    .accepts_input()
                {
                    return write_response(&mut stream, 409, "text/plain", b"Panel is busy or its contents are uncertain. Complete the update or retry the failed refresh before tapping.");
                }

                let response = std::str::from_utf8(&request.body)
                    .map_err(io::Error::other)
                    .and_then(|source| self.replay_input(&format!("tap {source}")));
                match response {
                    Ok(()) => write_response(&mut stream, 204, "text/plain; charset=utf-8", b""),
                    Err(error) => {
                        write_response(&mut stream, 400, "text/plain", error.to_string().as_bytes())
                    }
                }
            }
            ("POST", "/notice") => {
                let raised = std::str::from_utf8(&request.body)
                    .map_err(io::Error::other)
                    .and_then(|title| self.raise_notice(title));
                match raised {
                    Ok(()) => write_response(&mut stream, 204, "text/plain; charset=utf-8", b""),
                    Err(error) => {
                        write_response(&mut stream, 400, "text/plain", error.to_string().as_bytes())
                    }
                }
            }
            ("POST", "/scenario") => match Scenario::parse(&request.body) {
                Some(scenario) => match self.set_scenario(scenario) {
                    Ok(()) => write_response(&mut stream, 204, "text/plain; charset=utf-8", b""),
                    Err(_) => write_response(
                        &mut stream,
                        503,
                        "text/plain; charset=utf-8",
                        b"simulator state unavailable",
                    ),
                },
                None => write_response(
                    &mut stream,
                    400,
                    "text/plain; charset=utf-8",
                    b"invalid scenario",
                ),
            },
            ("POST", "/lifecycle") => match parse_lifecycle(&request.body) {
                Some(lifecycle) => match self.send_lifecycle(lifecycle) {
                    Ok(()) => write_response(&mut stream, 204, "text/plain; charset=utf-8", b""),
                    Err(_) => write_response(
                        &mut stream,
                        503,
                        "text/plain; charset=utf-8",
                        b"SDK unavailable",
                    ),
                },
                None => write_response(
                    &mut stream,
                    400,
                    "text/plain; charset=utf-8",
                    b"invalid lifecycle",
                ),
            },
            ("POST", "/restart") => {
                self.state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?
                    .restarts_pending = 1;
                write_response(&mut stream, 202, "text/plain; charset=utf-8", b"restarting")
            }
            _ => write_response(&mut stream, 404, "text/plain; charset=utf-8", b"not found"),
        }
    }
}

/// Which way a page key turned, if the input was a page key at all.
///
/// `page next` and `page back` press whichever key turns that way as the
/// reader is held, so a route does not have to know that the forward key
/// changes with the orientation. `gpio` takes the raw event, as before.
/// The line the simulator's log keeps for one input command.
///
/// What is typed on a keyboard may be going into a field that hides it, a
/// password or a token, and the log is read by whoever is debugging, kept in
/// captures and attached to reports. So a keyboard command is recorded as
/// how many keys it pressed and nothing of which, whether they were named,
/// spelt out or given as raw events the text could be worked back from.
fn input_record(kind: &str, command: &str, keys: usize) -> String {
    match kind {
        "key" | "keys" | "press" => format!("input: {kind}, {keys} keys"),
        _ => format!("input: {command}"),
    }
}

/// What a keyboard command types, as the messages a connected keyboard
/// would send.
///
/// `key` replays raw events through the decoder the reader uses, so a route
/// exercises the layout and the modifiers rather than assuming them. `keys`
/// types a run of text a key at a time on that same keyboard. `press` is one
/// key by name, for a browser whose own keyboard has already decided what
/// was typed. A key pressed by name with a modifier leaves that modifier
/// held as far as the runtime is concerned, as a hand resting on it would,
/// and `release` is the hand coming off the keyboard.
fn key_events(
    input: &mut input::Replay,
    kind: &str,
    source: &str,
) -> io::Result<Vec<kobo_hal::keys::KeyEvent>> {
    Ok(match kind {
        "key" => input.keys(source)?,
        "keys" => input.type_keys(source)?,
        "release" => {
            if !source.is_empty() {
                return Err(io::Error::other("release takes no arguments"));
            }
            vec![input.release_keys()]
        }
        _ => vec![kobo_hal::keys::KeyEvent::Press(input::parse_press(source)?)],
    })
}

fn page_turn(input: &mut input::Replay, kind: &str, source: &str) -> io::Result<Option<bool>> {
    if kind == "gpio" {
        return input.gpio(source);
    }
    match source.trim() {
        "next" => Ok(Some(true)),
        "back" => Ok(Some(false)),
        _ => Err(io::Error::other("page expects next or back")),
    }
}

fn diagnostics_json(
    screen: &Screen,
    pictures: &kobo_ui::PictureCache,
    orientation: kobo_ui::Orientation,
) -> String {
    diagnostics_json_with_chrome(screen, pictures, orientation, &kobo_ui::Chrome::default())
}

fn diagnostics_json_with_chrome(
    screen: &Screen,
    pictures: &dyn kobo_ui::Pictures,
    orientation: kobo_ui::Orientation,
    chrome: &kobo_ui::Chrome,
) -> String {
    let diagnostics = screen.diagnostics_with_pictures(
        &profile_metrics().oriented(orientation),
        chrome,
        pictures,
    );
    let mut json = String::from("{\"issues\":[");
    for (index, issue) in diagnostics.issues.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        let severity = match issue.severity {
            kobo_ui::DiagnosticSeverity::Warning => "warning",
            kobo_ui::DiagnosticSeverity::Error => "error",
        };
        let node = issue
            .node
            .map_or_else(|| "null".to_owned(), |node| node.0.to_string());
        let rect = issue
            .rect
            .map(|rect| physical_rect(orientation, rect))
            .map_or_else(
                || "null".to_owned(),
                |rect| {
                    format!(
                        "{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}",
                        rect.x, rect.y, rect.width, rect.height
                    )
                },
            );
        let _ = std::fmt::Write::write_fmt(
            &mut json,
            format_args!(
                "{{\"severity\":\"{severity}\",\"node\":{node},\"message\":{},\"rect\":{rect}}}",
                json_string(&issue.to_string())
            ),
        );
    }
    json.push_str("]}");
    json
}

fn simulation_json(
    panel: &PanelPreview,
    scenario: Scenario,
    lifecycle: Lifecycle,
    touch: Option<SimulatedTouch>,
) -> String {
    let transition = panel.last.as_ref().map_or_else(
        || "null".to_owned(),
        |transition| {
            let regions = transition
                .regions
                .iter()
                .map(|update| {
                    format!(
                        "{{\"waveform\":\"{}\",\"region\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}}}",
                        update.waveform.name(),
                        update.region.x,
                        update.region.y,
                        update.region.width,
                        update.region.height,
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                concat!(
                    "{{\"waveform\":\"{}\",\"full\":{},\"refresh\":{},",
                    "\"dirty\":{},\"regions\":[{}],\"region\":",
                    "{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}}}"
                ),
                transition.waveform.name(),
                transition.full,
                transition.refresh,
                transition.dirty,
                regions,
                transition.region.x,
                transition.region.y,
                transition.region.width,
                transition.region.height,
            )
        },
    );
    let touch = touch.map_or_else(
        || "null".to_owned(),
        |touch| {
            format!(
                concat!(
                    "{{\"display\":{{\"x\":{},\"y\":{}}},",
                    "\"raw\":{{\"x\":{},\"y\":{}}}}}"
                ),
                touch.display.0, touch.display.1, touch.raw.0, touch.raw.1,
            )
        },
    );
    let lifecycle = match lifecycle {
        Lifecycle::Foreground => "foreground",
        Lifecycle::Background => "background",
    };
    format!(
        concat!(
            "{{\"profile\":{{\"id\":{},\"model\":{},\"width\":{},",
            "\"height\":{},\"pixelsPerInch\":{},\"rotation\":{},\"colourPanel\":{},",
            "\"touch\":{{\"name\":{},\"xMin\":{},\"xMax\":{},",
            "\"yMin\":{},\"yMax\":{}}}}},\"scenario\":{},",
            "\"lifecycle\":{},\"transition\":{},\"refreshCount\":{},",
            "\"dirtyPixelsSinceClean\":{},\"touch\":{},",
            "\"panelApproximation\":true,\"panel\":{},\"observation\":{},\"backends\":{}}}"
        ),
        json_string(PROFILE.id),
        json_string(PROFILE.model),
        PROFILE.width,
        PROFILE.height,
        PROFILE.pixels_per_inch,
        POSE.rotation(),
        PROFILE.colour_panel,
        json_string(PROFILE.touch_name),
        PROFILE.touch_x_min,
        PROFILE.touch_x_max,
        PROFILE.touch_y_min,
        PROFILE.touch_y_max,
        json_string(scenario.name()),
        json_string(lifecycle),
        transition,
        panel.planner.refreshes(),
        panel.planner.dirty(),
        touch,
        panel.state_json().to_json(),
        observation().ok().flatten().map_or_else(
            || "null".into(),
            |value| value.to_json().unwrap_or_else(|_| "null".into())
        ),
        format!(
            "[{}]",
            configured_backends()
                .map(|value| value
                    .iter()
                    .map(|c| json_string(c.manifest_name()))
                    .collect::<Vec<_>>()
                    .join(","))
                .unwrap_or_default()
        ),
    )
}

fn parse_lifecycle(bytes: &[u8]) -> Option<Lifecycle> {
    match std::str::from_utf8(bytes).ok()?.trim() {
        "foreground" => Some(Lifecycle::Foreground),
        "background" => Some(Lifecycle::Background),
        _ => None,
    }
}

/// Everything on the panel, named, measured and addressable.
///
/// The endpoint that makes the simulator drivable by something that is not a
/// pair of eyes. A test, a script or an agent can ask what is on screen, find
/// the control called "Search" by its label, and tap the middle of it -- and
/// the tap then goes through `POST /touch` like any other, so it is put
/// through the panel's own coordinate transform and the renderer's own
/// hit-testing rather than shortcutting to an action.
///
/// That last point is the whole design. An automation surface that dispatched
/// actions directly would pass happily on a screen whose button had been laid
/// out three millimetres off the bottom of the panel, which is exactly the
/// class of fault worth catching.
fn layout_json(screen: &Screen, paints: u64, orientation: kobo_ui::Orientation) -> String {
    layout_json_with_chrome(screen, paints, orientation, &kobo_ui::Chrome::default())
}

fn layout_json_with_chrome(
    screen: &Screen,
    paints: u64,
    orientation: kobo_ui::Orientation,
    chrome: &kobo_ui::Chrome,
) -> String {
    let metrics = profile_metrics().oriented(orientation);
    let layout = screen.layout_with(&metrics, chrome);
    // The content area and declared page-turn zones ride along so a driver
    // can page a catalogue the way a reader's thumb would -- a tap on the
    // empty right edge -- instead of needing to know the application's own
    // action names, which differ from app to app.
    let content = physical_rect(orientation, layout.content);
    let page_turns = match layout.page_turns.declared() {
        // The middle of the page too, when it opens something: it is as
        // much a control as the sides are, and as invisible.
        Some(turns) => match turns.menu {
            Some(menu) => format!(
                "{{\"previous\":{},\"next\":{},\"menu\":{}}}",
                turns.previous.0, turns.next.0, menu.0
            ),
            None => format!(
                "{{\"previous\":{},\"next\":{}}}",
                turns.previous.0, turns.next.0
            ),
        },
        None => "null".to_owned(),
    };
    let mut json = format!(
        "{{\"paints\":{paints},\"content\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}},\"pageTurns\":{page_turns},\"nodes\":[",
        content.x, content.y, content.width, content.height
    );
    for (index, node) in layout.nodes.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        let lines = node
            .text_lines
            .iter()
            .map(|line| json_string(line))
            .collect::<Vec<_>>()
            .join(",");
        let logical_centre = (
            node.rect.x + node.rect.width / 2,
            node.rect.y + node.rect.height / 2,
        );
        let action = layout
            .hit_test(logical_centre.0, logical_centre.1)
            .map_or_else(|| "null".to_owned(), |action| action.0.to_string());
        let rect = physical_rect(orientation, node.rect);
        let centre = (rect.x + rect.width / 2, rect.y + rect.height / 2);
        let _ = std::fmt::Write::write_fmt(
            &mut json,
            format_args!(
                "{{\"kind\":{},\"x\":{},\"y\":{},\"width\":{},\"height\":{},\
                 \"centre\":{{\"x\":{},\"y\":{}}},\"action\":{action},\"lines\":[{lines}]}}",
                json_string(&format!("{:?}", node.kind)),
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                centre.0,
                centre.1,
            ),
        );
    }
    json.push_str("]}");
    json
}

fn json_string(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len() + 2);
    encoded.push('"');
    for character in value.chars() {
        match character {
            '"' => encoded.push_str("\\\""),
            '\\' => encoded.push_str("\\\\"),
            '\n' => encoded.push_str("\\n"),
            '\r' => encoded.push_str("\\r"),
            '\t' => encoded.push_str("\\t"),
            character if character.is_control() => {
                let _ = std::fmt::Write::write_fmt(
                    &mut encoded,
                    format_args!("\\u{:04x}", character as u32),
                );
            }
            character => encoded.push(character),
        }
    }
    encoded.push('"');
    encoded
}

/// Set this to any value to print the simulator's log as it happens.
///
/// Off by default because a shelf upload alone is hundreds of lines. On when a
/// developer is trying to find out why something failed, which is the only
/// time any of it is worth reading.
pub const VERBOSE: &str = "KOBO_SIM_LOG";

/// Records one line in the simulator's log, keeping only the recent tail.
///
/// The tail used to be the whole story: it was collected, capped at sixty four
/// lines, and then read by nothing at all. A developer watching an application
/// fail in the simulator could see the failed screen and had no way to find
/// out which request produced it. Now the interesting lines reach the terminal
/// the simulator is running in.
fn note(state: &Arc<Mutex<AppState>>, line: &str) -> io::Result<()> {
    if std::env::var_os(VERBOSE).is_some() {
        eprintln!("{line}");
    }
    let mut state = state
        .lock()
        .map_err(|_| io::Error::other("app state lock poisoned"))?;
    state.record(line.to_owned());
    Ok(())
}

/// The wallpapers applications have written in the simulator, answered to the
/// one key a reader answers from the whole of itself, so an application's
/// wallpaper can be seen in Settings here before it is seen on a reader.
///
/// Every application that has run here counts as installed. Only Settings
/// asks: the key means nothing to the store and no other application uses it.
fn offered_wallpapers(request: &kobo_protocol::StoreRequest) -> Option<kobo_protocol::StoreResult> {
    let kobo_protocol::StoreRequest::Load { key } = request else {
        return None;
    };
    if key != kobo_ui::OfferedWallpaper::KEY {
        return None;
    }
    let state = simulated_state_root("");
    let now = clock::Time::configured().and_then(|time| time.now()).ok()?;
    let now = kobo_ui::SleepMoment {
        unix: i64::try_from(now.unix_millis / 1_000).ok()?,
        offset_minutes: now.utc_offset_minutes,
        time_format: owner_time_format(),
    };
    let offers: Vec<_> = kobod::desk::offering(&state)
        .into_iter()
        .filter_map(|id| {
            let label = kobo_ui::OfferedWallpaper::label_from_id(&id);
            kobod::desk::offered(&state, &id, &label, now)
        })
        .collect();
    Some(kobo_protocol::StoreResult::Loaded {
        key: key.clone(),
        value: Some(kobo_ui::OfferedWallpaper::encode_all(&offers)),
    })
}

/// The owner's choice of 24-hour or 12-hour time, read afresh from where
/// Settings keeps it, as the runtime does on a reader. Every application, the
/// band and a later start of the simulator then agree. Until it is chosen
/// there, the variable the simulator was started with decides.
pub(crate) fn owner_time_format() -> kobo_policy::clock::TimeFormat {
    time_format_in(&simulated_state_root("settings"))
}

fn time_format_in(settings: &std::path::Path) -> kobo_policy::clock::TimeFormat {
    std::fs::read_to_string(settings.join(kobo_policy::clock::TIME_FORMAT_KEY))
        .ok()
        .and_then(|word| kobo_policy::clock::TimeFormat::from_word(&word))
        .unwrap_or_else(kobo_policy::clock::reader_time_format)
}

/// Home's question of how its owner has times written, which Settings keeps
/// and the runtime answers on a reader.
fn time_format_for_home(
    app: &str,
    request: &kobo_protocol::StoreRequest,
    chosen: impl FnOnce() -> kobo_policy::clock::TimeFormat,
) -> Option<kobo_protocol::StoreResult> {
    let kobo_protocol::StoreRequest::Load { key } = request else {
        return None;
    };
    (app == "launcher" && key == kobo_policy::clock::TIME_FORMAT_KEY).then(|| {
        kobo_protocol::StoreResult::Loaded {
            key: key.clone(),
            value: Some(chosen().word().into()),
        }
    })
}

fn answer_store(
    writer: &Arc<AppWriter>,
    request_id: u32,
    store: &Store,
    shelf: &Shelf,
    request: &kobo_protocol::StoreRequest,
    state: &Arc<Mutex<AppState>>,
) -> io::Result<()> {
    // The shelf answers first, and answers `None` to everything that is not
    // its own, which is what keeps the two from having to know about each
    // other's request tags.
    let fault = scenario_refuses_store(current_scenario(state), request)
        .then_some(kobo_policy::WriteFault::NoRoom);
    let app = state
        .lock()
        .map_or_else(|_| String::new(), |state| state.app_name.clone());
    let result = offered_wallpapers(request)
        .or_else(|| time_format_for_home(&app, request, owner_time_format))
        .unwrap_or_else(|| {
            shelf
                .handle_with_write_fault(request, fault)
                .unwrap_or_else(|| store.handle_with_write_fault(request, fault))
        });
    let outcome = match &result {
        kobo_protocol::StoreResult::Denied(error) => format!("denied {error:?}"),
        _ => "answered".to_owned(),
    };
    // Records and shelf chunks may contain private text or imported files.
    note(state, &format!("store: request {request_id} -> {outcome}"))?;
    write_shared(
        writer,
        &Frame {
            version: kobo_protocol::VERSION,
            request_id,
            message: Message::StoreResult(result),
        },
    )
}

/// The one thing allowed to write to the application's socket.
///
/// Four threads have something to say to the application: the message loop
/// answering requests, the browser thread delivering taps, the task drain, and
/// the terminal drain. A frame is length-prefixed, so two of them written at
/// once do not make two frames, they make one unreadable stream, and the
/// obvious answer is a mutex around the socket.
///
/// The obvious answer deadlocks. A socket write blocks once the kernel buffer
/// is full, and it is full exactly when the application is busy -- which, for
/// an application waiting on a synchronous store request, is until it gets its
/// answer, which is a frame nobody can write because the task drain is holding
/// the lock waiting for the buffer to drain. The whole simulator stopped
/// answering, including the screen, so it looked precisely like the
/// application had hung.
///
/// So the queue is the lock. Everyone hands a frame to this and returns
/// immediately; one thread does the blocking write, and when it blocks it
/// blocks alone.
#[cfg(test)]
mod writer_tests {
    use super::{write_shared, AppWriter};
    use kobo_protocol::{Frame, Message};

    /// The deadlock this file used to have, reproduced in the small.
    ///
    /// With a mutex around the socket, the fortieth or so of these blocked
    /// forever, because nothing is reading the other end and the kernel buffer
    /// is finite. Everything else that wanted to write to the application then
    /// queued behind it, including the answer the application was waiting for,
    /// and the simulator stopped answering its own HTTP port.
    #[test]
    fn writing_to_an_application_that_is_not_reading_does_not_block_the_writer() {
        let (ours, theirs) = kobo_protocol::channel::pair().expect("socket pair");
        // Deliberately never read from.
        let writer = AppWriter::spawn_for(ours, kobo_protocol::VERSION);
        let frame = Frame {
            version: kobo_protocol::VERSION,
            request_id: 0,
            message: Message::Log {
                level: kobo_protocol::LogLevel::Info,
                message: "x".repeat(4096),
            },
        };
        let (done, waiting) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for _ in 0..512 {
                if write_shared(&writer, &frame).is_err() {
                    break;
                }
            }
            let _ = done.send(());
        });
        waiting
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("512 frames queued without blocking on the socket");
        drop(theirs);
    }

    #[test]
    fn a_legacy_session_receives_legacy_runtime_events() {
        let (ours, mut theirs) = kobo_protocol::channel::pair().expect("socket pair");
        let writer = AppWriter::spawn_for(ours, kobo_protocol::LEGACY_VERSION);
        let frame = Frame {
            version: kobo_protocol::VERSION,
            request_id: 4,
            message: Message::Lifecycle(kobo_protocol::Lifecycle::Foreground),
        };
        write_shared(&writer, &frame).expect("queued");
        let delivered = super::read_protocol_frame(&mut theirs).expect("delivered");
        assert_eq!(delivered.version, kobo_protocol::LEGACY_VERSION);
        assert_eq!(delivered.message, frame.message);
    }
}

impl std::fmt::Debug for AppWriter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("AppWriter")
    }
}

struct AppWriter {
    /// `Sender` is `Send` but not `Sync`, and this is held by four threads.
    /// The lock is only ever held across a queue push, which cannot block on
    /// anything, which is the entire point.
    sender: Mutex<std::sync::mpsc::Sender<Option<Frame>>>,
    socket: Arc<channel::Stream>,
    /// Fixed by Hello for the lifetime of this one-app session.
    version: u8,
    activity: Arc<Mutex<activity::Activity>>,
}

impl AppWriter {
    fn spawn_for(stream: channel::Stream, version: u8) -> Arc<Self> {
        let (sender, receiver) = std::sync::mpsc::channel::<Option<Frame>>();
        let activity = Arc::new(Mutex::new(activity::Activity::default()));
        let thread_activity = Arc::clone(&activity);
        let socket = Arc::new(stream);
        let thread_socket = Arc::clone(&socket);
        std::thread::spawn(move || {
            let mut output = &*thread_socket;
            for frame in receiver {
                let Some(frame) = frame else {
                    break;
                };
                if write_to(&mut output, &frame).is_err() {
                    break;
                }
            }
            let _ = thread_socket.shutdown(std::net::Shutdown::Both);
            if let Ok(mut activity) = thread_activity.lock() {
                activity.disconnected();
            }
        });
        Arc::new(Self {
            sender: Mutex::new(sender),
            socket,
            version,
            activity,
        })
    }
    fn connected(&self) -> bool {
        self.activity
            .lock()
            .is_ok_and(|activity| activity.connected())
    }
    fn close(&self) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.disconnected();
        }
        // Shutdown unblocks both a writer stalled on a full socket and the
        // session reader. The sentinel also wakes a writer waiting for work.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        if let Ok(sender) = self.sender.lock() {
            let _ = sender.send(None);
        }
    }
}

/// Queues one frame for the application. Never blocks on the socket.
fn write_shared(writer: &Arc<AppWriter>, frame: &Frame) -> io::Result<()> {
    let mut frame = frame.clone();
    frame.version = writer.version;
    {
        let mut activity = writer
            .activity
            .lock()
            .map_err(|_| io::Error::other("simulator activity lock poisoned"))?;
        if !activity.connected() {
            return Err(io::Error::other("the application is disconnected"));
        }
        activity.sent(&frame.message);
    }
    writer
        .sender
        .lock()
        .map_err(|_| io::Error::other("simulator write lock poisoned"))?
        .send(Some(frame))
        .map_err(|_| io::Error::other("the application is no longer listening"))
}

/// Delivers terminal output as it arrives, rather than when the next message
/// happens to come in.
///
/// Without this the simulator would only show what a program printed after the
/// developer pressed another key, so anything that prints on its own would look
/// like it had hung.
fn drain_shell(shells: &Arc<Mutex<kobo_shell::Shells>>, writer: &Arc<AppWriter>) -> io::Result<()> {
    loop {
        if !writer.connected() {
            return Ok(());
        }
        let events = {
            let Ok(mut shells) = shells.lock() else {
                return Ok(());
            };
            shells.drain()
        };
        for event in events {
            write_shared(
                writer,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 0,
                    message: Message::ShellEvent(event),
                },
            )?;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Applies one terminal request and reports anything it has to say.
///
/// A refusal is always written back, because an application that asked for a
/// shell and heard nothing cannot tell a denial from a slow start.
fn answer_shell(
    writer: &Arc<AppWriter>,
    request_id: u32,
    shells: &Arc<Mutex<kobo_shell::Shells>>,
    request: kobo_protocol::ShellRequest,
) -> io::Result<()> {
    let answer = shells
        .lock()
        .map_err(|_| io::Error::other("simulator shell lock poisoned"))?
        .handle(request);
    if let Some(event) = answer {
        write_shared(
            writer,
            &Frame {
                version: kobo_protocol::VERSION,
                request_id,
                message: Message::ShellEvent(event),
            },
        )?;
    }
    Ok(())
}

/// A terminal on the developer's own machine, running their own shell.
///
/// The point of the simulator is that an application behaves the same here as
/// on the panel, and an application that could not open a terminal in
/// development would have to be tested on the device to be tested at all.
fn simulated_shells(
    writer: &Arc<AppWriter>,
    declared: &kobo_policy::Declared,
) -> (
    Arc<Mutex<kobo_shell::Shells>>,
    thread::JoinHandle<io::Result<()>>,
) {
    let shells = Arc::new(Mutex::new(kobo_shell::Shells::new(
        &declared.iter().collect::<Vec<_>>(),
    )));
    let draining = Arc::clone(&shells);
    let writer = Arc::clone(writer);
    let worker = std::thread::spawn(move || drain_shell(&draining, &writer));
    (shells, worker)
}

/// Join the output pumps before reporting that a disconnected session has
/// released its tasks and terminal. Closing the socket also wakes the reader.
struct SessionWorkers {
    writer: Arc<AppWriter>,
    workers: Vec<thread::JoinHandle<io::Result<()>>>,
}
impl Drop for SessionWorkers {
    fn drop(&mut self) {
        self.writer.close();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// Answers a Wi-Fi request from the simulated radio, once policy allows it.
///
/// Policy still decides first, exactly as on a device, so an undeclared app
/// or a low battery is refused before the radio is asked anything.
fn wifi_request(
    services: &DeviceServices,
    request: &kobo_protocol::DeviceRequest,
) -> io::Result<Option<kobo_protocol::DeviceResult>> {
    if !radio::is_wifi(request) {
        return Ok(None);
    }
    if let Some(reason) = services.refusal_for(request) {
        return Ok(Some(kobo_protocol::DeviceResult::Denied(reason)));
    }
    Ok(RADIO
        .lock()
        .map_err(|_| io::Error::other("simulated radio lock poisoned"))?
        .handle(request))
}

fn current_scenario(state: &Arc<Mutex<AppState>>) -> Scenario {
    state.lock().map_or_else(
        |poisoned| poisoned.into_inner().scenario,
        |state| state.scenario,
    )
}

fn scenario_task_error(
    scenario: Scenario,
    task: &kobo_protocol::Task,
) -> Option<kobo_protocol::TaskError> {
    let network = matches!(
        task,
        kobo_protocol::Task::Fetch { .. }
            | kobo_protocol::Task::Post { .. }
            | kobo_protocol::Task::Update { .. }
    );
    match scenario {
        Scenario::Offline if network => Some(kobo_protocol::TaskError::Offline),
        Scenario::HostDown if network => Some(kobo_protocol::TaskError::Unreachable),
        Scenario::PermissionDenied if network => Some(kobo_protocol::TaskError::Denied),
        Scenario::MissingSecret
            if matches!(
                task,
                kobo_protocol::Task::Post {
                    credential: Some(_),
                    ..
                } | kobo_protocol::Task::Update {
                    credential: Some(_),
                    ..
                } | kobo_protocol::Task::Fetch {
                    credential: Some(_),
                    ..
                }
            ) =>
        {
            Some(kobo_protocol::TaskError::NoCredential)
        }
        Scenario::NetworkTimeout if network => Some(kobo_protocol::TaskError::TimedOut),
        _ => None,
    }
}

fn simulated_task_error(
    scenario: Scenario,
    task: &kobo_protocol::Task,
    declared: &kobo_policy::Declared,
    backends: &kobo_policy::Declared,
) -> Option<kobo_protocol::TaskError> {
    if matches!(
        task,
        kobo_protocol::Task::Fetch { .. }
            | kobo_protocol::Task::Post { .. }
            | kobo_protocol::Task::Update { .. }
    ) {
        if !declared.holds(kobo_policy::Capability::Network) {
            return Some(kobo_protocol::TaskError::Denied);
        }
        if !backends.holds(kobo_policy::Capability::Network) {
            return Some(kobo_protocol::TaskError::Offline);
        }
    }
    scenario_task_error(scenario, task)
}

fn take_shell_fault(
    state: &mut AppState,
    request: &kobo_protocol::ShellRequest,
    declared: &kobo_policy::Declared,
    backends: &kobo_policy::Declared,
    paused: bool,
    shell_open: bool,
) -> Option<kobo_protocol::ShellError> {
    if matches!(request, kobo_protocol::ShellRequest::Open { .. })
        && !paused
        && !shell_open
        && declared.holds(kobo_policy::Capability::Shell)
        && backends.holds(kobo_policy::Capability::Shell)
    {
        state.shell_fault.take()
    } else {
        None
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one exhaustive protocol message dispatcher"
)]
fn read_app_messages(
    mut stream: channel::Stream,
    name: &str,
    declared: &kobo_policy::Declared,
    writer: &Arc<AppWriter>,
    state: &Arc<Mutex<AppState>>,
    tasks: &Arc<Mutex<TaskRunner>>,
) -> io::Result<()> {
    let backends = configured_backends()?;
    // Drained on its own thread for the same reason terminal output is. The
    // message loop below blocks on the application's socket, so an outcome
    // that arrived while nothing was being typed used to sit in the channel
    // until the developer happened to tap something. A refusal is instant and
    // was therefore delivered immediately, which is exactly why the gap
    // survived: the only tasks the simulator ever completed were the ones it
    // refused.
    let mut workers = SessionWorkers {
        writer: Arc::clone(writer),
        workers: Vec::with_capacity(2),
    };
    {
        let draining = Arc::clone(tasks);
        let writer = Arc::clone(writer);
        let state = Arc::clone(state);
        workers.workers.push(std::thread::spawn(move || {
            drain_tasks(&draining, &writer, &state)
        }));
    }
    // Kept outside the process so state survives a reload, which is the whole
    // point of a store: a developer restarting the application should see what
    // the owner would see after closing and reopening it.
    let store = Store::new(simulated_state_root(name));
    // The shelf is where an application keeps what will not fit in a message:
    // an audiobook, a downloaded book. Without one here every shelf request
    // came back `Unwritable`, so the one class of application that most needs
    // to be developed off the device -- the ones that take four minutes and a
    // dozen network calls to produce a file -- was the one class that could
    // not be run in the simulator at all.
    let shelf = Shelf::new(simulated_data_root(name));
    let (shells, shell_worker) = simulated_shells(writer, declared);
    workers.workers.push(shell_worker);
    loop {
        let frame = read_protocol_frame(&mut stream)?;
        let request_id = frame.request_id;
        state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .opening
            .heard(Instant::now());
        match frame.message {
            Message::SetScreen(screen) => {
                let kept = state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?
                    .draw(screen, Instant::now());
                if kept {
                    draw_when_due(state);
                }
            }
            Message::SetOrientation(orientation) => {
                let mut state = state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                state.orientation = orientation;
                state.commit_frame();
            }
            Message::TurnSideways { turn } => {
                // The simulator draws the logical page, which lies the same
                // either way, so the request is only recorded.
                let mut state = state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                state.record(format!(
                    "sideways: {}",
                    match turn {
                        kobo_ui::LandscapeTurn::Clockwise => "clockwise",
                        kobo_ui::LandscapeTurn::CounterClockwise => "counter-clockwise",
                    }
                ));
            }
            Message::ListenForKeys { listening } => {
                let mut state = state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                state.listening = listening;
                state.record(format!(
                    "keys: {}",
                    if listening {
                        "listening"
                    } else {
                        "not listening"
                    }
                ));
            }
            Message::WatchOrientation { watching } => {
                let orientation = {
                    let mut state = state
                        .lock()
                        .map_err(|_| io::Error::other("app state lock poisoned"))?;
                    state.watching_hold = watching;
                    state.input.way_up()
                };
                if watching {
                    let report = Frame {
                        version: kobo_protocol::VERSION,
                        request_id: 0,
                        message: Message::Held { orientation },
                    };
                    write_shared(writer, &report)?;
                }
            }
            // The simulator hosts exactly one application, so a launch is
            // reported rather than performed. Pretending it worked would hide
            // the handover from the developer, which is the interesting part.
            Message::Launch { name } => {
                let mut state = state
                    .lock()
                    .map_err(|_| io::Error::other("app state lock poisoned"))?;
                if state.runtime_navigation {
                    if state.lifecycle == Lifecycle::Foreground
                        && state.power_state == kobod::power::State::Awake
                        && (valid_app_name(&kobo_protocol::place_in(name.clone()).0)
                            || kobo_protocol::is_web_url(&name))
                        && state.navigation.len() < 8
                    {
                        state.navigation.push_back(name);
                    } else {
                        state.record(
                            "launch refused: background, invalid name or full navigation queue"
                                .into(),
                        );
                    }
                } else if name.contains("://") {
                    state.record("Info: requested a web link in the system browser".into());
                } else {
                    state.record(format!(
                        "Info: asked to launch {name}; the simulator hosts one application"
                    ));
                }
            }
            message if is_picture_message(&message) => hold(state, message)?,
            Message::Log {
                level: kobo_protocol::LogLevel::Debug,
                message,
            } if message == kobo_protocol::SIM_CALLBACK_COMPLETE => {
                writer
                    .activity
                    .lock()
                    .map_err(|_| io::Error::other("simulator activity lock poisoned"))?
                    .callback_complete();
            }
            Message::Log { level, message } => note(state, &format!("{level:?}: {message}"))?,
            Message::DeviceRequest(request @ kobo_protocol::DeviceRequest::TypeText { .. }) => {
                open_text_field(state, writer, name, request_id, &request)?;
            }
            // The simulator has no Kobo reader to hand back to, so Settings
            // asking to leave Cobalt ends Settings, as an exit would, and the
            // run carries on with whatever is behind it.
            Message::DeviceRequest(kobo_protocol::DeviceRequest::ReturnToReader)
                if name == "settings" =>
            {
                note(state, "settings asked to return to the reader")?;
                tasks
                    .lock()
                    .map_err(|_| io::Error::other("simulator task lock poisoned"))?
                    .shutdown();
                return Ok(());
            }
            Message::DeviceRequest(request) => {
                let scenario = current_scenario(state);
                let result = if let Some(result) =
                    simulated_app_request(state, name, scenario, &request)?
                {
                    result
                } else if !simulated_platform_request_allowed(name, &request)
                    || scenario == Scenario::PermissionDenied
                {
                    kobo_protocol::DeviceResult::Denied(kobo_protocol::DenyReason::NotDeclared)
                } else {
                    let mut state = state
                        .lock()
                        .map_err(|_| io::Error::other("app state lock poisoned"))?;
                    state.observe_hardware();
                    let mut result = match wifi_request(&state.services, &request)? {
                        Some(result) => result,
                        None => state.services.handle(request.clone()),
                    };
                    if radio::is_wifi(&request) {
                        state.follow_radio();
                    }
                    if matches!(
                        result,
                        kobo_protocol::DeviceResult::Done
                            | kobo_protocol::DeviceResult::Granted { .. }
                    ) {
                        let now = state.time.now()?.monotonic_millis;
                        match &request {
                            kobo_protocol::DeviceRequest::KeepAwake { .. } => {
                                state.wake_until = now.saturating_add(
                                    u64::try_from(
                                        state.services.wake_hold().unwrap_or_default().as_millis(),
                                    )
                                    .unwrap_or(u64::MAX),
                                );
                            }
                            kobo_protocol::DeviceRequest::AllowSleep => state.wake_until = 0,
                            kobo_protocol::DeviceRequest::ScheduleWake { .. } => {
                                state.scheduled_wake = Some(
                                    now.saturating_add(
                                        u64::try_from(
                                            state
                                                .services
                                                .scheduled_wake()
                                                .unwrap_or_default()
                                                .as_millis(),
                                        )
                                        .unwrap_or(u64::MAX),
                                    ),
                                );
                            }
                            kobo_protocol::DeviceRequest::CancelWake => state.scheduled_wake = None,
                            _ => {}
                        }
                    }
                    if let kobo_protocol::DeviceResult::Identity(identity) = &mut result {
                        identity.profile_id = format!("SIMULATOR:{}", PROFILE.id);
                        identity.model = format!("Simulated {}", PROFILE.model);
                        identity.panel_width = PROFILE.width;
                        identity.panel_height = PROFILE.height;
                    }
                    if let kobo_protocol::DeviceResult::Frontlight { percent } = &result {
                        state.hardware.frontlight_percent = *percent;
                    }
                    if let kobo_protocol::DeviceResult::Warmth { percent, .. } = &result {
                        state.hardware.warmth_percent = *percent;
                    }
                    result
                };
                {
                    let mut state = state
                        .lock()
                        .map_err(|_| io::Error::other("app state lock poisoned"))?;
                    state.record(format!("device: {request:?} -> {result:?}"));
                }
                write_shared(
                    writer,
                    &Frame {
                        version: kobo_protocol::VERSION,
                        request_id,
                        message: Message::DeviceResult(result),
                    },
                )?;
            }
            Message::Spawn { task, work } => {
                let fault =
                    simulated_task_error(current_scenario(state), &work, declared, &backends);
                submit_simulated_task(tasks, writer, state, task, work, fault)?;
            }
            Message::SuspendReady { generation, ready } => {
                let mut state = state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?;
                if state.power_state == kobod::power::State::Preparing
                    && generation == state.power_generation
                    && state.suspend_reply.is_none()
                {
                    state.suspend_reply = Some((generation, ready));
                }
            }
            Message::StoreRequest(request) => {
                if kobod::opening::reads_what_was_saved(&request) {
                    state
                        .lock()
                        .map_err(|_| io::Error::other("app state lock poisoned"))?
                        .opening
                        .asked();
                }
                answer_store(writer, request_id, &store, &shelf, &request, state)?;
            }
            Message::ShellRequest(request) => {
                let shell_open = shells
                    .lock()
                    .map_err(|_| io::Error::other("shell unavailable"))?
                    .is_open();
                let (paused, fault) = {
                    let mut state = state
                        .lock()
                        .map_err(|_| io::Error::other("app state unavailable"))?;
                    let paused = state.power_state != kobod::power::State::Awake;
                    let fault = take_shell_fault(
                        &mut state, &request, declared, &backends, paused, shell_open,
                    );
                    (paused, fault)
                };
                if paused {
                    write_shared(
                        writer,
                        &Frame {
                            version: kobo_protocol::VERSION,
                            request_id,
                            message: Message::ShellEvent(kobo_protocol::ShellEvent::Refused(
                                kobo_protocol::ShellError::Unavailable,
                            )),
                        },
                    )?;
                } else if let Some(fault) = fault {
                    write_shared(
                        writer,
                        &Frame {
                            version: kobo_protocol::VERSION,
                            request_id,
                            message: Message::ShellEvent(kobo_protocol::ShellEvent::Refused(fault)),
                        },
                    )?;
                } else {
                    answer_shell(writer, request_id, &shells, request)?;
                }
                let open = shells
                    .lock()
                    .map_err(|_| io::Error::other("shell unavailable"))?
                    .is_open();
                state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?
                    .terminal_open = open;
            }
            Message::Cancel { task } => tasks
                .lock()
                .map_err(|_| io::Error::other("simulator task lock poisoned"))?
                .cancel(task),
            Message::Exit => {
                tasks
                    .lock()
                    .map_err(|_| io::Error::other("simulator task lock poisoned"))?
                    .shutdown();
                return Ok(());
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected SDK protocol message",
                ));
            }
        }
        deliver_task_outcomes(tasks, writer, state)?;
    }
}

/// Hold runner admission through activity registration and immediate reply so
/// the drain worker cannot deliver a completion before its metadata exists.
fn submit_simulated_task(
    tasks: &Arc<Mutex<TaskRunner>>,
    writer: &Arc<AppWriter>,
    state: &Arc<Mutex<AppState>>,
    task: kobo_protocol::TaskId,
    work: kobo_protocol::Task,
    fault: Option<kobo_protocol::TaskError>,
) -> io::Result<()> {
    let mut tasks = tasks
        .lock()
        .map_err(|_| io::Error::other("simulator task lock poisoned"))?;
    let kind = activity::Kind::from(&work);
    let is_beside = kobo_policy::tasks::is_beside(&work);
    let admitted = tasks.submit_with_fault(task, work, fault);
    if !is_beside {
        let mut activity = writer
            .activity
            .lock()
            .map_err(|_| io::Error::other("simulator activity lock poisoned"))?;
        if admitted == Err(kobo_policy::RejectReason::DuplicateId) {
            activity.attempted(kind);
        } else {
            activity.started(task, kind);
        }
    }
    if let Err(reason) = admitted {
        note(state, &format!("task {} refused: {reason:?}", task.0))?;
        if let Some(outcome) = reason.outcome() {
            write_shared(
                writer,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 0,
                    message: Message::TaskOutcome { task, outcome },
                },
            )?;
        }
    }
    Ok(())
}

fn scenario_refuses_store(scenario: Scenario, request: &kobo_protocol::StoreRequest) -> bool {
    scenario == Scenario::StorageFull
        && matches!(
            request,
            kobo_protocol::StoreRequest::Save { .. }
                | kobo_protocol::StoreRequest::ShelfWrite { .. }
        )
}

/// Opens the simulated runtime's text field for `caller`, or answers why it
/// will not, exactly as the device host does.
fn open_text_field(
    state: &Arc<Mutex<AppState>>,
    writer: &Arc<AppWriter>,
    caller: &str,
    request_id: u32,
    request: &kobo_protocol::DeviceRequest,
) -> io::Result<()> {
    let mut answers = Vec::new();
    {
        let mut state = state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?;
        match kobod::text_entry::Field::open(caller, request) {
            Some(Ok(field)) => {
                state.record(format!("device: {request:?} -> keyboard"));
                if let Some((previous, _)) = state.typing.take() {
                    answers.push((previous, kobod::text_entry::superseded()));
                }
                state.typing = Some((request_id, field));
                state.repaint_field();
            }
            Some(Err(refusal)) => {
                state.record(format!("device: {request:?} -> {refusal:?}"));
                answers.push((request_id, refusal));
            }
            None => {}
        }
    }
    for (request_id, result) in answers {
        write_shared(
            writer,
            &Frame {
                version: kobo_protocol::VERSION,
                request_id,
                message: Message::DeviceResult(result),
            },
        )?;
    }
    Ok(())
}

/// How a field ended, for the session log, and never what was typed in it.
fn described(result: &kobo_protocol::DeviceResult) -> String {
    match result {
        kobo_protocol::DeviceResult::Text(kobo_protocol::TextOutcome::Typed(text)) => {
            format!("typed {} characters", text.chars().count())
        }
        other => format!("{other:?}"),
    }
}

fn simulated_platform_request_allowed(
    caller: &str,
    request: &kobo_protocol::DeviceRequest,
) -> bool {
    !matches!(request, kobo_protocol::DeviceRequest::Update { .. }) || caller == "settings"
}

/// Credential installs and presence checks, answered against the same policy
/// functions and durable layout the device host uses.
fn simulated_credential_request(
    state: &Arc<Mutex<AppState>>,
    caller: &str,
    scenario: Scenario,
    request: &kobo_protocol::DeviceRequest,
) -> io::Result<Option<kobo_protocol::DeviceResult>> {
    use kobo_protocol::{DenyReason, DeviceError, DeviceRequest, DeviceResult};

    if let DeviceRequest::CheckSecrets { .. } = request {
        let directory = state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .secret_directory
            .clone();
        return Ok(kobo_policy::credentials::handle_check(
            &directory, caller, request,
        ));
    }

    if matches!(
        request,
        DeviceRequest::SetSecret { .. } | DeviceRequest::SetServerSecret { .. }
    ) {
        if scenario == Scenario::PermissionDenied {
            return Ok(Some(DeviceResult::Denied(DenyReason::NotDeclared)));
        }
        if let Some(Err(error)) = kobo_policy::credentials::validate_install(caller, request) {
            return Ok(Some(error));
        }
        if scenario == Scenario::StorageFull {
            return Ok(Some(DeviceResult::Failed(DeviceError::Backend)));
        }
        let directory = state
            .lock()
            .map_err(|_| io::Error::other("app state lock poisoned"))?
            .secret_directory
            .clone();
        return Ok(kobo_policy::credentials::handle_install(
            &directory, caller, request,
        ));
    }
    Ok(None)
}

fn simulated_app_request(
    state: &Arc<Mutex<AppState>>,
    caller: &str,
    scenario: Scenario,
    request: &kobo_protocol::DeviceRequest,
) -> io::Result<Option<kobo_protocol::DeviceResult>> {
    use kobo_protocol::{DenyReason, DeviceError, DeviceRequest, DeviceResult};

    if let Some(result) = simulated_credential_request(state, caller, scenario, request)? {
        return Ok(Some(result));
    }
    if matches!(
        request,
        DeviceRequest::MarkNoticesRead
            | DeviceRequest::ClearNotices
            | DeviceRequest::OpenNotice { .. }
    ) {
        if caller != "launcher" {
            return Ok(Some(DeviceResult::Denied(DenyReason::NotDeclared)));
        }
        return Ok(Some(
            state
                .lock()
                .map_err(|_| io::Error::other("app state lock poisoned"))?
                .notice_request(request),
        ));
    }

    // Deleting a book or an article is the one library write, and Books the
    // one application the runtime lets make it.
    if matches!(request, DeviceRequest::RemoveDocument { .. }) && caller != "books" {
        return Ok(Some(DeviceResult::Denied(DenyReason::NotDeclared)));
    }
    let authorized = match request {
        DeviceRequest::ListInstalledApps
        | DeviceRequest::ReadAppCatalog
        | DeviceRequest::RefreshAppCatalog
        | DeviceRequest::InstallApp { .. } => matches!(caller, "launcher" | "store"),
        DeviceRequest::UninstallApp { .. } => caller == "store",
        _ => return Ok(None),
    };
    if !authorized || scenario == Scenario::PermissionDenied {
        return Ok(Some(DeviceResult::Denied(DenyReason::NotDeclared)));
    }
    let apps = state
        .lock()
        .map_err(|_| io::Error::other("app state lock poisoned"))?
        .apps
        .clone();
    let mut apps = apps
        .lock()
        .map_err(|_| io::Error::other("simulated apps lock poisoned"))?;
    if let Some(signed) = &apps.signed {
        return Ok(Some(signed.request(request, scenario)));
    }
    let result = match request {
        DeviceRequest::ListInstalledApps => DeviceResult::Apps {
            entries: apps
                .catalog
                .iter()
                .filter(|entry| {
                    entry.is_installed() && !matches!(entry.id.as_str(), "settings" | "terminal")
                })
                .cloned()
                .collect(),
        },
        DeviceRequest::ReadAppCatalog => DeviceResult::Apps {
            entries: apps.catalog.clone(),
        },
        DeviceRequest::RefreshAppCatalog => match scenario {
            Scenario::Offline | Scenario::HostDown => {
                DeviceResult::Failed(DeviceError::Unreachable)
            }
            Scenario::NetworkTimeout => DeviceResult::Failed(DeviceError::TimedOut),
            _ => DeviceResult::Apps {
                entries: apps.catalog.clone(),
            },
        },
        DeviceRequest::InstallApp { id } => match scenario {
            Scenario::Offline | Scenario::HostDown => {
                DeviceResult::Failed(DeviceError::Unreachable)
            }
            Scenario::NetworkTimeout => DeviceResult::Failed(DeviceError::TimedOut),
            Scenario::StorageFull => DeviceResult::Failed(DeviceError::Backend),
            _ => {
                if let Some(entry) = apps.catalog.iter_mut().find(|entry| entry.id == *id) {
                    entry.installed_version = Some(entry.version.clone());
                    DeviceResult::Done
                } else {
                    DeviceResult::Failed(DeviceError::NotFound)
                }
            }
        },
        DeviceRequest::UninstallApp { id } => {
            if matches!(id.as_str(), "settings" | "terminal") {
                return Ok(Some(DeviceResult::Failed(DeviceError::InvalidInput)));
            }
            if let Some(entry) = apps.catalog.iter_mut().find(|entry| entry.id == *id) {
                entry.installed_version = None;
                DeviceResult::Done
            } else {
                DeviceResult::Failed(DeviceError::NotFound)
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(result))
}

/// Delivers a finished task as soon as it finishes.
///
/// A fetch takes seconds, and nothing arrives from the application while it is
/// waiting for one, so without this thread the answer would only reach the
/// screen when the developer next tapped something.
fn drain_tasks(
    tasks: &Arc<Mutex<TaskRunner>>,
    writer: &Arc<AppWriter>,
    state: &Arc<Mutex<AppState>>,
) -> io::Result<()> {
    loop {
        if !writer.connected() {
            return Ok(());
        }
        deliver_task_outcomes(tasks, writer, state)?;
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Reports every task that finished, to the log and to the application.
fn deliver_task_outcomes(
    tasks: &Arc<Mutex<TaskRunner>>,
    writer: &Arc<AppWriter>,
    state: &Arc<Mutex<AppState>>,
) -> io::Result<()> {
    // Serialize draining through queue delivery. A clock advance must not
    // return while another drain has removed due timers but not queued their
    // callbacks yet.
    let mut tasks = tasks
        .lock()
        .map_err(|_| io::Error::other("simulator task lock poisoned"))?;
    let finished = tasks.drain();
    for finished in finished {
        // A failure is always printed, whatever the log setting. It is the one
        // line that explains a screen the developer is looking at, and the
        // alternative is guessing which of a dozen requests went wrong.
        if let kobo_protocol::TaskOutcome::Failed(error) = &finished.outcome {
            eprintln!("task {} failed: {error:?}", finished.task.0);
        }
        let summary = match &finished.outcome {
            kobo_protocol::TaskOutcome::Completed(bytes) => {
                format!("completed {} bytes", bytes.len())
            }
            kobo_protocol::TaskOutcome::Failed(error) => format!("failed: {error:?}"),
            kobo_protocol::TaskOutcome::Cancelled => "cancelled".into(),
        };
        if !finished.is_beside {
            note(state, &format!("task {} -> {summary}", finished.task.0))?;
        }
        write_shared(
            writer,
            &Frame {
                version: kobo_protocol::VERSION,
                request_id: 0,
                message: Message::TaskOutcome {
                    task: finished.task,
                    outcome: finished.outcome,
                },
            },
        )?;
    }
    Ok(())
}

/// Draws the first screen an application's session is keeping, once it is due.
fn draw_when_due(state: &Arc<Mutex<AppState>>) {
    let state = Arc::downgrade(state);
    std::thread::spawn(move || loop {
        let wait = {
            let Some(state) = state.upgrade() else { return };
            let Ok(mut state) = state.lock() else { return };
            let now = Instant::now();
            if let Some(screen) = state.opening.due(now) {
                state.set_screen(screen);
                return;
            }
            let Some(wait) = state.opening.wait(now) else {
                return;
            };
            wait
        };
        std::thread::sleep(wait.max(Duration::from_millis(1)));
    });
}

fn read_protocol_frame(stream: &mut channel::Stream) -> io::Result<Frame> {
    read_from(stream).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_protocol_frame(stream: &mut channel::Stream, frame: &Frame) -> io::Result<()> {
    write_to(stream, frame).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Starts the counter simulator at a requested loopback address or port.
///
/// # Errors
///
/// Returns an error if the localhost listener cannot be bound or served.
pub fn run_server(address: &str) -> io::Result<()> {
    run_server_at(address)
}

/// Starts the counter simulator at a requested IPv4 loopback address or port.
///
/// Accepted forms are a decimal port (`"3000"`), `"127.0.0.1:3000"`, and
/// `"localhost:3000"`. All other addresses are rejected.
///
/// # Errors
///
/// Returns an error for an invalid/non-loopback address or listener failure.
pub fn run_server_at(address: &str) -> io::Result<()> {
    Server::bind_address(address)?.serve()
}

/// Where the simulator looks for the named credentials an application asks
/// for, mirroring the device directory without ever handing one to the
/// application.
const SIM_SECRETS: &str = "cobalt-sim-secrets";

/// Set this to any value to make every network task fail.
///
/// Failure handling is code, and code nobody has run does not work. This is
/// how a developer runs it deliberately, instead of the simulator refusing
/// everything all the time and teaching nothing.
pub const OFFLINE: &str = "KOBO_SIM_OFFLINE";

/// Routes requests the way the simulator does: to the local fixture named by
/// `KOBO_SIM_HTTP_FIXTURE`, trusting the owner roots in `KOBO_SIM_TRUST_DIR`.
///
/// The app under `kobo dev` and a computer-side command run with `--sim` must
/// reach the same fixture, or `kobo connect APP --sim` checks a token against
/// the real server while the app talks to the fixture. Returns false when a
/// fixture was asked for and could not be installed; nothing may then reach
/// the network.
#[must_use]
pub fn prepare_simulated_network() -> bool {
    // A fixture uses real TLS and HTTP, but cannot reach public hosts. Refuse
    // invalid configurations and release builds instead of silently going live.
    static FIXTURE_READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static TRUST: std::sync::Once = std::sync::Once::new();
    let fixture_ready = *FIXTURE_READY.get_or_init(|| {
        let Some(specification) = std::env::var_os("KOBO_SIM_HTTP_FIXTURE") else {
            return true;
        };
        #[cfg(debug_assertions)]
        let ready = specification
            .to_str()
            .is_some_and(|specification| kobo_net::fixture::install(specification).is_ok());
        #[cfg(not(debug_assertions))]
        let ready = {
            let _ = specification;
            false
        };
        if !ready {
            eprintln!("Simulator HTTP fixture unavailable; network requests are disabled.");
        }
        ready
    });
    // The same owner trust roots the device loads, from the host's own
    // directory. Once per process: roots are process-wide and the TLS
    // configuration refuses additions after it is first used.
    TRUST.call_once(|| {
        let directory = std::env::var_os("KOBO_SIM_TRUST_DIR").map_or_else(
            || {
                kobo_abi::home_directory().map_or_else(
                    || std::path::PathBuf::from(".kobo-trust"),
                    |home| home.join(".config").join("kobo").join("trust"),
                )
            },
            std::path::PathBuf::from,
        );
        let _ = kobo_net::trust_owner_roots_from_dir(&directory);
    });
    fixture_ready
}

/// The task runner the browser simulator gives an application.
///
/// It performs real requests, for the same reason the simulator runs a real
/// shell: an application that could only reach the network on the device could
/// only be developed on the device, which is the one thing this project is
/// arranged to avoid. Capabilities come from the app's publishing manifest;
/// an unknown app has no implicit network or shell permission.
fn simulated_tasks(name: &str, declared: &kobo_policy::Declared) -> TaskRunner {
    let fixture_ready = prepare_simulated_network();
    let runner = TaskRunner::simulated(simulated_data_root(name))
        .with_pdf_roots(simulated_library_roots())
        .with_app_secrets(simulated_secrets_root(), name)
        .for_app(name);
    if std::env::var_os(OFFLINE).is_some() {
        // A reader with no network, not an application without permission.
        // Left without its grants, the runner refused every request as
        // Denied, and apps showed "This action isn't available" where an
        // owner without Wi-Fi sees the offline copy. Nothing here can reach
        // the network: every backend answers offline.
        use kobo_protocol::TaskError;
        return runner
            .with_fetch(Arc::new(|_, _, _, _, _, _, _| Err(TaskError::Offline)))
            .with_post(Arc::new(|_, _, _, _, _, _, _, _| Err(TaskError::Offline)))
            .with_updates(Arc::new(|_, _, _, _, _, _, _, _, _| {
                Err(TaskError::Offline)
            }))
            .with_exchanges(Arc::new(|_, _, _, _, _| Err(TaskError::Offline)))
            .with_sockets(Arc::new(|_, _, _| Err(TaskError::Offline)))
            .with_capabilities(declared.iter());
    }
    if !fixture_ready {
        return runner;
    }
    // The same policy the device applies, from the same function, because a
    // runner with no policy at all refuses every credentialed request. That
    // is what it did: an application that needs an API key reported
    // "Permission needed" in the simulator no matter which key was installed,
    // and could only ever be run on hardware.
    let app = name.to_owned();
    runner
        .with_fetch(Arc::new(kobo_net::fetch_from_controlled))
        .with_post(Arc::new(kobo_net::post_controlled))
        .with_updates(Arc::new(kobo_net::write_controlled))
        .with_exchanges(Arc::new(kobo_net::exchange_framed))
        .with_sockets(Arc::new(kobo_net::sockets::greet))
        .with_line_streams(Arc::new(kobo_net::LineStreams::default()))
        .with_credential_policy(Arc::new(
            move |credential, url, usage, body, content_type, server| {
                kobo_policy::credentials::allowed_request_with_server(
                    &app,
                    credential,
                    url,
                    usage,
                    body,
                    content_type,
                    server,
                )
            },
        ))
        .with_capabilities(declared.iter())
}

/// The variable that moves every simulated shelf into one chosen folder.
///
/// Two simulators running at once, whether two people or two test runs,
/// otherwise share `$TMPDIR/cobalt-sim-data` and quietly overwrite each
/// other's pushes. Set for both `kobo dev` and the companion command, it lets
/// them agree on where the shelf is without either knowing the other's
/// address.
pub const SIM_DATA_VARIABLE: &str = "KOBO_SIM_DATA";

/// Directory the host simulator uses for one application's shelf.
///
/// Companion commands such as `kobo frame push --sim` write here so a `kobo
/// dev` session sees the same files the reader would after an SSH push.
#[must_use]
pub fn simulated_data_root(name: &str) -> std::path::PathBuf {
    data_root_under(std::env::var_os(SIM_DATA_VARIABLE), name)
}

fn data_root_under(chosen: Option<std::ffi::OsString>, name: &str) -> std::path::PathBuf {
    chosen
        .filter(|folder| !folder.is_empty())
        .map_or_else(
            || std::env::temp_dir().join("cobalt-sim-data"),
            std::path::PathBuf::from,
        )
        .join(name)
}

/// The folder the simulator's credential store reads secrets from.
///
/// `kobo secret set NAME --sim` writes the owner-wide copy here, the same
/// place `kobo secret set` fills on a reader, so an app under `kobo dev` can
/// make the signed-in requests it would make for an owner.
#[must_use]
pub fn simulated_secrets_root() -> std::path::PathBuf {
    simulated_folder(SIM_SECRETS, ".secrets")
}

/// Whether the band should show the tailnet mark.
///
/// No daemon runs here, so this reads what a route seeded for the Tailscale
/// app: its switch on and a status that says connected. The reader also asks
/// the kernel for the tunnel's interface, which a simulator does not have, so
/// this is the picture of the mark and not a test of when it appears.
fn simulated_tailnet_connected() -> bool {
    let saved = |key: &str, word: &str| {
        std::fs::read_to_string(simulated_state_root("tailscale").join(key))
            .is_ok_and(|text| text.lines().next() == Some(word))
    };
    saved("tailscale-config", "true") && saved("tailscale-status", "running")
}

/// The folder one application's saved state lives in under the simulator.
///
/// It follows `KOBO_SIM_DATA` with the shelves. When only the shelves moved,
/// a "fresh" simulator still reopened yesterday's game, poem or progress from
/// the shared temporary folder, and five people checking a first run had to
/// invent a new `TMPDIR` each time to see one.
#[must_use]
pub fn simulated_state_root(name: &str) -> std::path::PathBuf {
    simulated_folder("cobalt-sim-state", ".state").join(name)
}

/// A simulator folder: inside `KOBO_SIM_DATA` when it is set, under a name no
/// application id can take, and otherwise in the temporary folder as before.
fn simulated_folder(temporary: &str, chosen: &str) -> std::path::PathBuf {
    match std::env::var_os(SIM_DATA_VARIABLE).filter(|folder| !folder.is_empty()) {
        Some(folder) => std::path::PathBuf::from(folder).join(chosen),
        None => std::env::temp_dir().join(temporary),
    }
}

/// Where the simulator's notices arrive and are kept: the device's
/// `state/notices`, in a folder no application id can name.
#[must_use]
pub fn simulated_notices_folder() -> std::path::PathBuf {
    simulated_folder("cobalt-sim-state", ".state").join(".notices")
}

/// How often the simulator reads its notices inbox.
const NOTICE_POLL: Duration = Duration::from_millis(250);

/// The folder the simulator's library reads documents from.
///
/// Books, Fanshelf and the other library readers list what is in here, so a
/// developer can drop an EPUB in and open it the way an owner would. It sits
/// beside the per-app shelves, so `KOBO_SIM_DATA` moves it with them.
#[must_use]
pub fn simulated_library_root() -> std::path::PathBuf {
    simulated_data_root("library")
}

/// How the simulator opens an audio source: the real file, read the way the
/// reader reads it, so a load under the simulator has the length, chapters
/// and cover the device would show. A shelf name is looked up in the
/// application's simulated shelf and a library identifier in the simulated
/// library; a stream is left to the half-hour stand-in.
fn simulated_audio_opener(app: &str) -> kobo_policy::services::AudioOpener {
    let shelf = simulated_data_root(app);
    let roots = simulated_library_roots();
    kobo_policy::services::AudioOpener(std::sync::Arc::new(move |source| {
        let book = match source {
            kobo_protocol::AudioSource::Shelf(name) => kobo_audio::Book::open(&shelf.join(name)),
            kobo_protocol::AudioSource::Library(id) => {
                match kobo_policy::audio_library::resolve_in(&roots, id)? {
                    kobo_policy::audio_library::Location::File(path) => {
                        kobo_audio::Book::open(&path)
                    }
                    kobo_policy::audio_library::Location::Parts { title, paths } => {
                        kobo_audio::Book::open_parts(&title, &paths)
                    }
                }
            }
            kobo_protocol::AudioSource::Stream(_) => return None,
        };
        Some(
            book.map(|book| kobo_policy::services::SimulatedBook {
                duration_ms: book.duration_ms(),
                detail: book.description().to_wire(),
            })
            .map_err(|fault| match fault {
                kobo_audio::Fault::Unreadable => kobo_protocol::DeviceError::NotFound,
                kobo_audio::Fault::Unsupported => kobo_protocol::DeviceError::InvalidInput,
                kobo_audio::Fault::Damaged => kobo_protocol::DeviceError::Backend,
            }),
        )
    }))
}

/// Every folder the simulator's library is listed from, in the reader's order.
///
/// The reader lists its card and then Cobalt's data folder, where each
/// application keeps its shelf. Listing only the library folder here meant a
/// book Gutenbird downloaded in the simulator never reached Books, so the one
/// path an owner takes most often could not be tried without a reader.
#[must_use]
pub fn simulated_library_roots() -> Vec<std::path::PathBuf> {
    vec![simulated_library_root(), simulated_data_root("")]
}

/// The offset from UTC an application under the simulator should be told.
///
/// The runtime hands every application the reader's offset in
/// `KOBO_UTC_OFFSET_MINUTES`, so the simulator does the same with the offset
/// its own clock runs at, so an app's "today" and the status bar agree. A value
/// already in the environment wins, which is how a test pins a zone far from
/// the developer's to catch a day counted in UTC. `None` means the variable is
/// already set and the child inherits it.
#[must_use]
pub fn reader_offset_for_app() -> Option<i16> {
    if std::env::var_os(kobo_policy::clock::READER_OFFSET_VARIABLE).is_some() {
        return None;
    }
    Some(session_offset_minutes())
}

/// The offset this session's clock runs at, and so the one its apps are told.
///
/// The band showed UTC while apps were handed the computer's zone, so a 21:04
/// band sat over "Last sync 02:34", and with the simulator's own override set
/// the band moved while the apps stayed on the computer's zone. With either
/// variable set on its own, the band and the apps now agree; only a test that
/// sets both on purpose can give them different zones.
#[must_use]
pub fn session_offset_minutes() -> i16 {
    if std::env::var_os(kobo_policy::clock::READER_OFFSET_VARIABLE).is_some() {
        return kobo_policy::clock::reader_offset_minutes();
    }
    std::env::var(SIM_OFFSET_VARIABLE)
        .ok()
        .and_then(|value| value.trim().parse::<i16>().ok())
        .filter(|minutes| (-840..=840).contains(minutes))
        .unwrap_or_else(host_offset_minutes)
}

/// The simulator's own override for the offset its clock runs at.
pub const SIM_OFFSET_VARIABLE: &str = "KOBO_SIM_UTC_OFFSET_MINUTES";

fn host_offset_minutes() -> i16 {
    std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|output| numeric_offset_minutes(std::str::from_utf8(&output.stdout).ok()?))
        .unwrap_or(0)
}

/// Minutes east of UTC from the `+hhmm` form `date +%z` prints.
fn numeric_offset_minutes(text: &str) -> Option<i16> {
    let text = text.trim();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => (-1, digits),
        None => (1, text.strip_prefix('+')?),
    };
    if digits.len() != 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hours = digits[..2].parse::<i16>().ok()?;
    let minutes = digits[2..].parse::<i16>().ok()?;
    let total = sign * (hours * 60 + minutes);
    (-840..=840).contains(&total).then_some(total)
}

fn valid_app_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Gives the simulator the same type the panel gets.
///
/// This was missing, and it was not cosmetic. Without it every preview was
/// drawn in the built-in bitmap fallback, which is uppercase-only and fixed
/// width, so line breaks, wrapping, page counts and the height of every block
/// of text in the browser were nothing like the device's. The whole claim that
/// a screen which fits in the simulator fits on the panel rested on this call.
///
/// A failure is not fatal: `kobo-ui` keeps its bitmap, so the worst case is a
/// preview that looks like the old one.
fn install_typeface() {
    kobo_text::enable_every_script();
    // The profile's own metrics, not the Clara default: glyph widths scale
    // with the panel's density, so a face built for 300 ppi measures every
    // line a third too wide on a 227 ppi Elipsa and validation rejects
    // screens the panel would draw untouched.
    let _ = kobo_text::install(profile_metrics());
}

fn parse_local_address(address: &str) -> io::Result<SocketAddr> {
    if let Ok(port) = address.parse::<u16>() {
        return Ok(SocketAddr::from(([127, 0, 0, 1], port)));
    }
    let (host, port) = address
        .rsplit_once(':')
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected localhost address"))?;
    if !matches!(host, "127.0.0.1" | "localhost") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "simulator may only bind 127.0.0.1 or localhost",
        ));
    }
    let port = port
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid localhost port"))?;
    Ok(SocketAddr::from(([127, 0, 0, 1], port)))
}

/// Says that one browser connection came to nothing, and carries on.
///
/// On stderr rather than stdout, so it cannot be mistaken for the address line
/// the simulator prints for somebody to paste into a browser.
fn report_dropped_request(error: &io::Error) {
    eprintln!("kobo: dropped one browser connection: {error}");
}

#[derive(Debug, Eq, PartialEq)]
struct HttpRequest {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> io::Result<HttpRequest> {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 1024];
    let header_end = loop {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "request ended early",
            ));
        }
        bytes.extend_from_slice(&buffer[..read]);
        if bytes.len() > MAX_HTTP_HEADER {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HTTP header too large",
            ));
        }
        if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break index + 4;
        }
    };
    let header = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 header"))?;
    let content_length = content_length(header)?;
    if content_length > MAX_HTTP_HEADER {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP body too large",
        ));
    }
    while bytes.len() < header_end + content_length {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "body ended early",
            ));
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    parse_request(&bytes[..header_end + content_length])
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))
}

fn content_length(header: &str) -> io::Result<usize> {
    for line in header.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            if !name.eq_ignore_ascii_case("Content-Length") {
                continue;
            }
            return value
                .trim()
                .parse()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad Content-Length"));
        }
    }
    Ok(0)
}

fn parse_request(bytes: &[u8]) -> Result<HttpRequest, &'static str> {
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or("missing HTTP header terminator")?;
    let header = std::str::from_utf8(&bytes[..split]).map_err(|_| "non-UTF-8 HTTP header")?;
    let mut lines = header.lines();
    let request_line = lines.next().ok_or("missing request line")?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or("missing method")?;
    let path = parts.next().ok_or("missing path")?;
    let version = parts.next().ok_or("missing version")?;
    if parts.next().is_some() || !version.starts_with("HTTP/") {
        return Err("invalid request line");
    }
    if !matches!(method, "GET" | "POST") || !path.starts_with('/') || path.contains('?') {
        return Err("unsupported request");
    }
    Ok(HttpRequest {
        method: method.to_owned(),
        path: path.to_owned(),
        body: bytes[split + 4..].to_vec(),
    })
}

fn parse_touch(body: &[u8]) -> Option<(i32, i32)> {
    let body = std::str::from_utf8(body).ok()?;
    let mut x = None;
    let mut y = None;
    for part in body.split('&') {
        let (key, value) = part.split_once('=')?;
        match key {
            "x" => x = value.parse().ok(),
            "y" => y = value.parse().ok(),
            _ => return None,
        }
    }
    Some((x?, y?))
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let phrase = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        409 => "Conflict",
        _ => "Internal Server Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {phrase}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

const SHELL: &str = include_str!("shell.html");

#[cfg(test)]
mod tests {
    /// Held by every test that changes the process-wide simulated radio, so
    /// one cannot switch it while another is reading it back.
    static RADIO_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn an_identical_repaint_keeps_the_bar_until_the_page_changes() {
        let mut state = super::AppState::default();
        let page = kobo_ui::Screen::new(1, vec![]).with_auto_hidden_top_bar(true);
        state.set_screen(page.clone());
        state.top_bar = kobo_ui::TopBarState::Shown;
        state.set_screen(page.clone());
        assert_eq!(state.top_bar, kobo_ui::TopBarState::Shown);
        let mut next = page;
        next.id = 2;
        state.set_screen(next);
        assert_eq!(state.top_bar, kobo_ui::TopBarState::Hidden);
    }

    #[test]
    fn a_page_that_reaches_its_edge_takes_the_taps_there_and_a_drag_calls_the_bar() {
        use kobo_hal::TouchEvent::{Down, Move, Up};
        let mut state = super::AppState::default();
        let page = kobo_ui::Screen::new(1, vec![])
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
            .with_taps_to_the_edge(true);
        state.set_screen(page);
        let hidden = kobo_ui::TopBarState::Hidden;
        for finger in [
            vec![Down { x: 500, y: 20 }, Up { x: 500, y: 20 }],
            // A tap that slides a little, and a drag that began further down.
            vec![Down { x: 500, y: 20 }, Up { x: 520, y: 60 }],
            vec![Down { x: 500, y: 400 }, Up { x: 500, y: 700 }],
        ] {
            state.touched(finger.into_iter().map(|event| (event, false)).collect(), 0);
            assert_eq!(state.top_bar, hidden);
        }
        let drag = [
            Down { x: 500, y: 20 },
            Move { x: 500, y: 150 },
            Up { x: 500, y: 300 },
        ];
        state.touched(drag.into_iter().map(|event| (event, false)).collect(), 0);
        assert_eq!(state.top_bar, kobo_ui::TopBarState::Shown);
    }

    #[test]
    fn switching_wifi_off_redraws_the_band_without_waiting_for_another_frame() {
        let _radio = RADIO_TEST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state = super::AppState::default();
        state.set_screen(kobo_ui::Screen::new(1, vec![]));
        state.update_chrome();
        let signal = |state: &super::AppState| {
            state.chrome.status.as_ref().and_then(|status| {
                status.marks.iter().find_map(|mark| match mark {
                    kobo_ui::StatusMark::Signal(signal) => Some(*signal),
                    _ => None,
                })
            })
        };
        assert_eq!(signal(&state), Some(kobo_ui::Signal::Strong));
        let drawn = state.panel.planner.refreshes();
        let _ = super::RADIO
            .lock()
            .unwrap()
            .handle(&kobo_protocol::DeviceRequest::SetWifi { enabled: false });
        state.follow_radio();
        let after = signal(&state);
        let redrawn = state.panel.planner.refreshes() != drawn;
        // The radio is process-wide, so put it back before asserting.
        let _ = super::RADIO
            .lock()
            .unwrap()
            .handle(&kobo_protocol::DeviceRequest::SetWifi { enabled: true });
        assert_eq!(after, Some(kobo_ui::Signal::Off));
        assert!(redrawn, "the band changed but no frame was committed");
    }

    #[test]
    fn a_wifi_request_is_refused_by_policy_before_the_radio_is_asked() {
        use kobo_policy::{Backends, Declared, DeviceServices, PowerPolicy};
        use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult};
        let services = DeviceServices::new(
            Declared::parse([]).unwrap(),
            PowerPolicy::DEFAULT,
            Backends::with(Declared::parse(["wifi-control"]).unwrap().iter()),
        );
        assert_eq!(
            super::wifi_request(&services, &DeviceRequest::ScanWifi).unwrap(),
            Some(DeviceResult::Denied(DenyReason::NotDeclared))
        );
        assert_eq!(
            super::wifi_request(&services, &DeviceRequest::ReadBattery).unwrap(),
            None
        );
    }

    #[test]
    fn shell_fault_preserves_declaration_backend_and_paused_refusals() {
        let mut state = super::AppState {
            shell_fault: Some(kobo_protocol::ShellError::Failed),
            ..super::AppState::default()
        };
        let allowed = kobo_policy::Declared::parse(["shell"]).unwrap();
        let denied = kobo_policy::Declared::parse([]).unwrap();
        let open = kobo_protocol::ShellRequest::Open {
            columns: 80,
            rows: 24,
        };
        for (declared, backends, paused) in [
            (&denied, &allowed, false),
            (&allowed, &denied, false),
            (&allowed, &allowed, true),
        ] {
            assert_eq!(
                super::take_shell_fault(&mut state, &open, declared, backends, paused, false),
                None
            );
            assert!(state.shell_fault.is_some());
        }
        assert_eq!(
            super::take_shell_fault(
                &mut state,
                &kobo_protocol::ShellRequest::Close,
                &allowed,
                &allowed,
                false,
                false
            ),
            None
        );
        assert_eq!(
            super::take_shell_fault(&mut state, &open, &allowed, &allowed, false, true),
            None
        );
        assert!(state.shell_fault.is_some());
        assert_eq!(
            super::take_shell_fault(&mut state, &open, &allowed, &allowed, false, false),
            Some(kobo_protocol::ShellError::Failed)
        );
        assert_eq!(
            super::take_shell_fault(&mut state, &open, &allowed, &allowed, false, false),
            None
        );
    }
    #[test]
    fn fixture_endpoints_are_bounded() {
        let _radio = RADIO_TEST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (socket, _peer) = super::channel::pair().unwrap();
        let mut state = super::AppState {
            runtime_navigation: true,
            ..super::AppState::default()
        };
        state.set_screen(kobo_ui::Screen::new(
            1,
            vec![kobo_ui::Node::Text {
                id: kobo_ui::NodeId(1),
                text: "Independent simulator fixture".into(),
                links: vec![],
            }],
        ));
        let session = super::AppSession {
            state: Arc::new(Mutex::new(state)),
            writer: AppWriter::spawn_for(socket, kobo_protocol::VERSION),
        };
        for (path, body, status) in [
            ("/power-fault", "duplicate-wake", 200),
            ("/power-fault", "immediate-wake", 400),
            ("/wifi-fixture", "interface-missing", 200),
            ("/wifi-fixture", "observed-device", 400),
            // The radio is process-wide, so put it back for every other test.
            ("/wifi-fixture", "normal", 200),
            ("/shell-fault", "helper-missing", 200),
            ("/shell-fault", "helper-start-failed", 400),
            ("/panel", "delay 6000", 400),
            ("/panel", "delay 100", 200),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (server, _) = listener.accept().unwrap();
            write!(
                client,
                "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            session.handle_http(server).unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(
                response.starts_with(&format!("HTTP/1.1 {status}")),
                "{path}: {response}"
            );
        }
        if let Ok(out) = std::env::var("COBALT_FIXTURE_CAPTURE_OUT") {
            let state = session.state.lock().unwrap();
            let rgb = state.panel.ideal_rgb(super::PROFILE.colour_panel);
            let data = super::capture::View {
                app: "synthetic-fixture",
                mode: "test",
                screen: &state.screen,
                source: &super::CaptureSource::default(),
                paints: state.paints,
                orientation: state.orientation,
                simulation: state.simulation_json(),
                frame: &rgb,
                ideal: true,
                rgb: true,
            }
            .pack()
            .unwrap();
            std::fs::write(out, data).unwrap();
        }
    }
    #[test]
    fn shell_faults_are_explicit_one_shot_open_failures() {
        let mut state = super::AppState {
            runtime_navigation: true,
            ..super::AppState::default()
        };
        state.shell_fault = Some(kobo_protocol::ShellError::Failed);
        assert_eq!(
            state.shell_fault.take(),
            Some(kobo_protocol::ShellError::Failed)
        );
        assert_eq!(state.shell_fault.take(), None);
        assert!(state.simulation_json().contains("nextShellFault"));
    }

    #[test]
    fn observations_cannot_silently_select_an_unrelated_profile_or_pose() {
        let mut observation = kobo_profile::observation::Observation::parse(include_str!(
            "../../../docs/quality/fixtures/clara-bw-synthetic.json"
        ))
        .unwrap();
        assert_eq!(
            super::profile_from_observation(None, Some(&observation))
                .unwrap()
                .id,
            "clara-bw-391"
        );
        assert!(
            super::profile_from_observation(Some("libra-colour-390"), Some(&observation)).is_err()
        );
        observation.snapshot.framebuffer.as_mut().unwrap().rotation = 2;
        assert!(super::profile_from_observation(None, Some(&observation)).is_err());
        observation.snapshot.framebuffer.as_mut().unwrap().rotation = 3;
        observation.snapshot.framebuffer.as_mut().unwrap().stride += 1;
        assert!(super::profile_from_observation(None, Some(&observation)).is_err());
    }
    #[test]
    fn local_manifest_is_authoritative_and_cannot_borrow_a_catalog_identity() {
        let mut app = kobo_catalog::bundled().unwrap().remove(0);
        app.id = "local-reader".into();
        app.capabilities = vec!["network".into()];
        let declared = super::session_declaration("local-reader", Some(&app)).unwrap();
        assert_eq!(
            declared.iter().collect::<Vec<_>>(),
            vec![kobo_policy::Capability::Network]
        );
        assert!(super::session_declaration("terminal", Some(&app)).is_err());
        app.capabilities.clear();
        assert_eq!(
            super::session_declaration("local-reader", Some(&app))
                .unwrap()
                .iter()
                .count(),
            0
        );
        assert_eq!(
            super::session_declaration("unknown-app", None)
                .unwrap()
                .iter()
                .count(),
            0
        );
    }

    #[test]
    fn unavailable_backend_and_undeclared_service_match_runtime_refusals() {
        use kobo_policy::{Backends, Declared, DeviceServices, PowerPolicy};
        use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult};
        let available = super::parse_backends(Some("battery-read")).unwrap();
        let mut services = DeviceServices::new(
            Declared::all(),
            PowerPolicy::DEFAULT,
            Backends::with(available.iter()),
        );
        assert_eq!(
            services.handle(DeviceRequest::ReadCover),
            DeviceResult::Denied(DenyReason::Unsupported)
        );
        assert!(matches!(
            services.handle(DeviceRequest::ReadBattery),
            DeviceResult::Battery { .. }
        ));
        let mut undeclared = DeviceServices::new(
            Declared::parse([]).unwrap(),
            PowerPolicy::DEFAULT,
            Backends::with(available.iter()),
        );
        assert_eq!(
            undeclared.handle(DeviceRequest::ReadBattery),
            DeviceResult::Denied(DenyReason::NotDeclared)
        );
        assert!(super::parse_backends(Some("typo")).is_err());
        assert_eq!(super::parse_backends(Some("")).unwrap().iter().count(), 0);
    }

    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn simulated_app_data_is_private_to_each_app() {
        let nonograms = simulated_data_root("nonograms");
        let panels = simulated_data_root("panels");
        assert_ne!(nonograms, panels);
        assert!(nonograms.ends_with("cobalt-sim-data/nonograms"));
        assert!(panels.ends_with("cobalt-sim-data/panels"));
    }

    #[test]
    fn a_built_in_app_holds_what_the_runtime_declares_for_it() {
        assert!(app_declaration("books").holds(kobo_policy::Capability::Library));
        assert!(!app_declaration("no-such-app").holds(kobo_policy::Capability::Library));
    }

    #[test]
    fn a_chosen_data_folder_keeps_two_simulators_from_sharing_a_shelf() {
        let first = data_root_under(Some("/tmp/first".into()), "frame");
        let second = data_root_under(Some("/tmp/second".into()), "frame");
        assert_eq!(first, std::path::PathBuf::from("/tmp/first/frame"));
        assert_ne!(first, second);
        assert!(data_root_under(Some("".into()), "frame").ends_with("cobalt-sim-data/frame"));
    }

    #[test]
    fn the_hosts_offset_reads_the_way_date_prints_it() {
        assert_eq!(numeric_offset_minutes("+1100\n"), Some(660));
        assert_eq!(numeric_offset_minutes("-0530"), Some(-330));
        assert_eq!(numeric_offset_minutes("+0000"), Some(0));
        assert_eq!(numeric_offset_minutes("+1500"), None);
        assert_eq!(numeric_offset_minutes("AEDT"), None);
    }
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    static NEXT_PRIVATE_DIR: AtomicUsize = AtomicUsize::new(0);

    fn app_result(
        state: &Arc<Mutex<AppState>>,
        caller: &str,
        scenario: Scenario,
        request: &kobo_protocol::DeviceRequest,
    ) -> kobo_protocol::DeviceResult {
        simulated_app_request(state, caller, scenario, request)
            .expect("simulate request")
            .expect("app-store request")
    }

    #[test]
    fn simulated_app_names_cannot_escape_their_data_root() {
        for name in ["../outside", "/absolute", "two/parts", "", "UPPER"] {
            assert!(!valid_app_name(name), "{name:?} was accepted");
        }
        assert!(valid_app_name("nonograms"));
    }

    #[test]
    fn simulated_secret_install_is_authorized_and_visible_to_tasks() {
        use kobo_protocol::{DeviceRequest, DeviceResult, SecretValue};

        let directory = private_temp_dir();
        let path = directory.join("apps/zotero-reader/zotero");
        let state = Arc::new(Mutex::new(AppState::with_apps(Arc::new(Mutex::new(
            SimulatedApps::default(),
        )))));
        state
            .lock()
            .unwrap()
            .secret_directory
            .clone_from(&directory);
        let request = DeviceRequest::SetSecret {
            name: "zotero".to_owned(),
            value: SecretValue::new("private-token"),
        };
        assert_eq!(
            app_result(&state, "zotero-reader", Scenario::Normal, &request),
            DeviceResult::Done
        );
        assert_eq!(
            fs::read(&path).expect("stored simulator secret"),
            b"private-token"
        );
        assert!(matches!(
            app_result(&state, "todo", Scenario::Normal, &request),
            DeviceResult::Denied(_)
        ));
        fs::remove_dir_all(directory).expect("remove owned test directory");
    }

    #[test]
    fn simulated_presence_check_answers_names_only_for_the_calling_app() {
        use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult, SecretValue};

        let directory = private_temp_dir();
        let state = Arc::new(Mutex::new(AppState::with_apps(Arc::new(Mutex::new(
            SimulatedApps::default(),
        )))));
        state
            .lock()
            .unwrap()
            .secret_directory
            .clone_from(&directory);
        let install = DeviceRequest::SetSecret {
            name: "openai".to_owned(),
            value: SecretValue::new("private-token"),
        };
        assert_eq!(
            app_result(&state, "audiobook", Scenario::Normal, &install),
            DeviceResult::Done
        );
        let ask = DeviceRequest::CheckSecrets {
            names: vec!["exa".to_owned(), "openai".to_owned()],
        };
        assert_eq!(
            app_result(&state, "audiobook", Scenario::Normal, &ask),
            DeviceResult::Secrets {
                present: vec!["openai".to_owned()]
            }
        );
        let nosy = DeviceRequest::CheckSecrets {
            names: vec!["zotero".to_owned()],
        };
        assert_eq!(
            app_result(&state, "audiobook", Scenario::Normal, &nosy),
            DeviceResult::Denied(DenyReason::PolicyRejected)
        );
        fs::remove_dir_all(directory).expect("remove owned test directory");
    }

    #[test]
    fn account_faults_preserve_native_validation_order_without_writing() {
        use kobo_protocol::{DenyReason, DeviceError, DeviceRequest, DeviceResult, SecretValue};
        let directory = private_temp_dir();
        let state = Arc::new(Mutex::new(AppState::default()));
        state
            .lock()
            .unwrap()
            .secret_directory
            .clone_from(&directory);
        for (caller, request, expected) in [
            (
                "todo",
                DeviceRequest::SetSecret {
                    name: "openai".into(),
                    value: SecretValue::new("key"),
                },
                DeviceResult::Denied(DenyReason::NotDeclared),
            ),
            (
                "chat",
                DeviceRequest::SetSecret {
                    name: "openai".into(),
                    value: SecretValue::new(""),
                },
                DeviceResult::Failed(DeviceError::InvalidInput),
            ),
            (
                "panels",
                DeviceRequest::SetServerSecret {
                    name: "komga".into(),
                    server: "http://books.example".into(),
                    value: SecretValue::new("reader:password"),
                },
                DeviceResult::Failed(DeviceError::InvalidInput),
            ),
            (
                "panels",
                DeviceRequest::SetServerSecret {
                    name: "komga".into(),
                    server: "https://books.example".into(),
                    value: SecretValue::new("reader:password"),
                },
                DeviceResult::Failed(DeviceError::Backend),
            ),
        ] {
            assert_eq!(
                app_result(&state, caller, Scenario::StorageFull, &request),
                expected
            );
            // A regular host with an unavailable directory has the same result.
            assert_eq!(
                kobo_policy::credentials::handle_install(
                    &directory.join("missing/parent"),
                    caller,
                    &request
                ),
                Some(expected)
            );
        }
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn simulated_store_updates_and_reinstalls_in_one_session() {
        use kobo_protocol::{DeviceRequest, DeviceResult};

        let catalog_len = kobo_catalog::bundled().expect("catalog").len();
        let apps = Arc::new(Mutex::new(SimulatedApps::default()));
        {
            let mut state = apps.lock().expect("simulated apps");
            let todo = state
                .catalog
                .iter_mut()
                .find(|entry| entry.id == "todo")
                .expect("Todo entry");
            todo.version = "1.1.0".to_owned();
        }
        let store = Arc::new(Mutex::new(AppState::with_apps(Arc::clone(&apps))));
        assert_eq!(
            app_result(
                &store,
                "store",
                Scenario::Normal,
                &DeviceRequest::InstallApp {
                    id: "todo".to_owned(),
                },
            ),
            DeviceResult::Done
        );
        assert_eq!(
            app_result(
                &store,
                "store",
                Scenario::Normal,
                &DeviceRequest::InstallApp {
                    id: "sudoku".to_owned(),
                },
            ),
            DeviceResult::Done
        );
        let launcher = Arc::new(Mutex::new(AppState::with_apps(apps)));
        let DeviceResult::Apps { entries } = app_result(
            &launcher,
            "launcher",
            Scenario::Normal,
            &DeviceRequest::ListInstalledApps,
        ) else {
            panic!("installed list");
        };
        assert_eq!(entries.len(), catalog_len);
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry.id == "todo")
                .and_then(|entry| entry.installed_version.as_deref()),
            Some("1.1.0")
        );
        assert!(entries.iter().any(|entry| entry.id == "sudoku"));
        assert_eq!(
            app_result(
                &store,
                "store",
                Scenario::Normal,
                &DeviceRequest::UninstallApp {
                    id: "sudoku".to_owned(),
                },
            ),
            DeviceResult::Done
        );
        let DeviceResult::Apps { entries } = app_result(
            &launcher,
            "launcher",
            Scenario::Normal,
            &DeviceRequest::ListInstalledApps,
        ) else {
            panic!("installed list");
        };
        assert_eq!(entries.len(), catalog_len - 1);
        assert!(!entries.iter().any(|entry| entry.id == "sudoku"));
        assert_eq!(
            app_result(
                &store,
                "store",
                Scenario::Normal,
                &DeviceRequest::InstallApp {
                    id: "sudoku".to_owned(),
                },
            ),
            DeviceResult::Done
        );
        let DeviceResult::Apps { entries } = app_result(
            &launcher,
            "launcher",
            Scenario::Normal,
            &DeviceRequest::ListInstalledApps,
        ) else {
            panic!("installed list");
        };
        assert_eq!(entries.len(), catalog_len);
        assert!(entries.iter().any(|entry| entry.id == "sudoku"));
    }

    #[test]
    fn simulated_store_models_authorization_and_network_failures() {
        use kobo_protocol::{DenyReason, DeviceError, DeviceRequest, DeviceResult};

        let state = Arc::new(Mutex::new(AppState::default()));
        assert!(matches!(
            app_result(
                &state,
                "launcher",
                Scenario::Offline,
                &DeviceRequest::ReadAppCatalog,
            ),
            DeviceResult::Apps { .. }
        ));
        assert_eq!(
            app_result(
                &state,
                "hello",
                Scenario::Normal,
                &DeviceRequest::ReadAppCatalog,
            ),
            DeviceResult::Denied(DenyReason::NotDeclared)
        );
        assert_eq!(
            app_result(
                &state,
                "store",
                Scenario::Offline,
                &DeviceRequest::RefreshAppCatalog,
            ),
            DeviceResult::Failed(DeviceError::Unreachable)
        );
        assert_eq!(
            app_result(
                &state,
                "store",
                Scenario::NetworkTimeout,
                &DeviceRequest::RefreshAppCatalog,
            ),
            DeviceResult::Failed(DeviceError::TimedOut)
        );
        assert_eq!(
            app_result(
                &state,
                "store",
                Scenario::StorageFull,
                &DeviceRequest::InstallApp {
                    id: "sudoku".to_owned(),
                },
            ),
            DeviceResult::Failed(DeviceError::Backend)
        );
        assert_eq!(
            app_result(
                &state,
                "store",
                Scenario::Offline,
                &DeviceRequest::InstallApp {
                    id: "sudoku".to_owned(),
                },
            ),
            DeviceResult::Failed(DeviceError::Unreachable)
        );
        assert_eq!(
            app_result(
                &state,
                "store",
                Scenario::NetworkTimeout,
                &DeviceRequest::InstallApp {
                    id: "sudoku".to_owned(),
                },
            ),
            DeviceResult::Failed(DeviceError::TimedOut)
        );
    }

    #[test]
    fn injected_failures_and_capacity_use_runner_delivery_without_duplicate_callbacks() {
        use kobo_protocol::{Task, TaskError, TaskId, TaskOutcome};
        let (mut peer, socket) = channel::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        let writer = AppWriter::spawn_for(socket, kobo_protocol::VERSION);
        let state = Arc::new(Mutex::new(AppState::default()));
        let clock = Arc::new(
            kobo_policy::clock::ManualClock::new(kobo_policy::clock::Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let tasks = Arc::new(Mutex::new(
            TaskRunner::simulated(private_temp_dir()).with_manual_clock(clock),
        ));
        writer.activity.lock().unwrap().callback_complete();
        // Timers fill the places that fetching has and the four of their own.
        for id in 1..=16 {
            submit_simulated_task(
                &tasks,
                &writer,
                &state,
                TaskId(id),
                Task::Sleep { seconds: 300 },
                None,
            )
            .unwrap();
        }
        let fetch = Task::Fetch {
            url: "https://fixture.invalid".into(),
            offset: 0,
            max_bytes: 32,
            credential: None,
            headers: vec![],
        };
        submit_simulated_task(
            &tasks,
            &writer,
            &state,
            TaskId(1),
            fetch,
            Some(TaskError::Offline),
        )
        .unwrap();
        submit_simulated_task(
            &tasks,
            &writer,
            &state,
            TaskId(17),
            Task::Sleep { seconds: 300 },
            Some(TaskError::Offline),
        )
        .unwrap();
        assert!(matches!(
            read_protocol_frame(&mut peer).unwrap().message,
            Message::TaskOutcome {
                task: TaskId(17),
                outcome: TaskOutcome::Failed(TaskError::Denied),
            }
        ));
        let activity = writer.activity.lock().unwrap().json();
        assert!(activity.contains("\"sleepingTasks\":16"));
        assert!(activity.contains("\"connected\":true"));
        assert!(activity.contains("\"activeWork\":0"));
        writer.activity.lock().unwrap().callback_complete();
        tasks.lock().unwrap().cancel_all();
        deliver_task_outcomes(&tasks, &writer, &state).unwrap();
        let mut ids = std::collections::BTreeSet::new();
        for _ in 0..16 {
            match read_protocol_frame(&mut peer).unwrap().message {
                Message::TaskOutcome {
                    task,
                    outcome: TaskOutcome::Cancelled,
                } => {
                    assert!(ids.insert(task.0));
                }
                other => panic!("unexpected outcome: {other:?}"),
            }
            writer.activity.lock().unwrap().callback_complete();
        }
        assert_eq!(ids, (1..=16).collect());
        assert!(
            read_protocol_frame(&mut peer).is_err(),
            "no duplicate completion for task 1"
        );
        assert!(writer
            .activity
            .lock()
            .unwrap()
            .json()
            .contains("\"idle\":true"));
        writer.close();
    }

    #[test]
    fn disconnect_reaps_session_workers_and_preserves_last_screen() {
        let root = private_temp_dir();
        let server = AppServer::bind("127.0.0.1:0", root.join("app.sock")).unwrap();
        let mut peer = channel::connect(&root.join("app.sock")).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        write_protocol_frame(
            &mut peer,
            &Frame {
                version: kobo_protocol::VERSION,
                request_id: 1,
                message: Message::Hello {
                    name: "test-app".into(),
                },
            },
        )
        .unwrap();
        let session = server.accept_app().unwrap();
        assert!(matches!(
            read_protocol_frame(&mut peer).unwrap().message,
            Message::Welcome { .. }
        ));
        session.state.lock().unwrap().set_screen(Screen::new(
            1,
            vec![Node::Button {
                id: NodeId(1),
                action: ActionId(9),
                label: "Last screen".into(),
                state: kobo_ui::ControlState::Enabled,
                emphasis: kobo_ui::Emphasis::Normal,
            }],
        ));
        let tasks = session.state.lock().unwrap().tasks.clone().unwrap();
        tasks
            .lock()
            .unwrap()
            .submit(
                kobo_protocol::TaskId(99),
                kobo_protocol::Task::Sleep { seconds: 300 },
            )
            .unwrap();
        session.writer.activity.lock().unwrap().started(
            kobo_protocol::TaskId(99),
            &kobo_protocol::Task::Sleep { seconds: 300 },
        );
        let before = session.screen();
        drop(peer);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline
            && !session
                .writer
                .activity
                .lock()
                .unwrap()
                .json()
                .contains("\"cleanupComplete\":true")
        {
            thread::sleep(Duration::from_millis(5));
        }
        let activity = session.writer.activity.lock().unwrap().json();
        assert!(activity.contains("\"cleanupComplete\":true"), "{activity}");
        assert!(activity.contains("\"connected\":false"));
        assert!(activity.contains("\"abandoned\":1"));
        assert!(activity.contains("\"idle\":false"));
        assert_eq!(tasks.lock().unwrap().in_flight(), 0);
        // Only the retained AppState owns a task runner once the reader and
        // output pump have exited; this local reference is the second owner.
        assert_eq!(Arc::strong_count(&tasks), 2);
        assert_eq!(session.screen(), before);
        assert!(session.cancel_tasks().is_err());
        assert!(session.replay_input("gpio 1 193 1").is_err());
        drop(session);
        drop(server);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn transfer_cancellation_reaches_the_app_once_and_new_work_remains_possible() {
        use kobo_protocol::{Task, TaskId, TaskOutcome};
        use std::sync::atomic::Ordering;
        let (mut peer, socket) = channel::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let tasks = Arc::new(Mutex::new(
            TaskRunner::simulated(".")
                .with_capabilities([kobo_policy::Capability::Network])
                .with_fetch(Arc::new(move |_, _, _, _, _, _, cancelled| {
                    started_tx.send(()).unwrap();
                    let deadline = std::time::Instant::now() + Duration::from_secs(2);
                    while !cancelled.load(Ordering::SeqCst) && std::time::Instant::now() < deadline
                    {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Ok(Vec::new())
                })),
        ));
        let session = AppSession {
            state: Arc::new(Mutex::new(AppState {
                tasks: Some(Arc::clone(&tasks)),
                ..AppState::default()
            })),
            writer: AppWriter::spawn_for(socket, kobo_protocol::VERSION),
        };
        let work = Task::Fetch {
            url: "https://fixture.invalid/file".into(),
            offset: 0,
            max_bytes: 32,
            credential: None,
            headers: vec![],
        };
        session
            .writer
            .activity
            .lock()
            .unwrap()
            .started(TaskId(7), &work);
        tasks.lock().unwrap().submit(TaskId(7), work).unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        session.cancel_tasks().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while tasks.lock().unwrap().in_flight() > 0 && std::time::Instant::now() < deadline {
            deliver_task_outcomes(&tasks, &session.writer, &session.state).unwrap();
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            read_protocol_frame(&mut peer).unwrap().message,
            Message::TaskOutcome {
                task: TaskId(7),
                outcome: TaskOutcome::Cancelled
            }
        );
        session.cancel_tasks().unwrap();
        assert!(tasks.lock().unwrap().drain().is_empty());
        tasks
            .lock()
            .unwrap()
            .submit(TaskId(8), Task::Sleep { seconds: 0 })
            .unwrap();
        let outcome = tasks.lock().unwrap().wait(Duration::from_secs(2)).unwrap();
        assert_eq!(outcome.task, TaskId(8));
        assert_eq!(outcome.outcome, TaskOutcome::Completed(Vec::new()));
        session.writer.close();
    }

    #[test]
    fn simulated_catalog_contains_store_only_sudoku() {
        use kobo_protocol::{DeviceRequest, DeviceResult};

        let state = Arc::new(Mutex::new(AppState::default()));
        let DeviceResult::Apps { entries } = app_result(
            &state,
            "store",
            Scenario::Normal,
            &DeviceRequest::ReadAppCatalog,
        ) else {
            panic!("catalog");
        };
        let sudoku = entries
            .iter()
            .find(|entry| entry.id == "sudoku")
            .expect("Sudoku catalog entry");
        let manifest = kobo_catalog::bundled()
            .expect("catalog")
            .into_iter()
            .find(|entry| entry.id == "sudoku")
            .expect("Sudoku manifest");
        assert_eq!(sudoku.version, manifest.version);
        assert!(!sudoku.is_installed());
    }

    #[test]
    fn simulated_platform_updates_remain_settings_only() {
        let update = kobo_protocol::DeviceRequest::Update {
            url: "https://example.test/Cobalt.tgz".to_owned(),
            sha256: "a".repeat(64),
        };
        assert!(simulated_platform_request_allowed("settings", &update));
        assert!(!simulated_platform_request_allowed("store", &update));
        assert!(simulated_platform_request_allowed(
            "store",
            &kobo_protocol::DeviceRequest::RefreshAppCatalog
        ));
    }

    #[test]
    fn a_task_that_finishes_while_nothing_is_typed_still_reaches_the_application() {
        // The message loop blocks on the application's socket, so a fetch
        // taking seconds used to be delivered only when the developer next
        // tapped something. Refusals arrived instantly, which is why nothing
        // noticed: the only tasks the simulator completed were refused ones.
        let (client, server) = channel::pair().expect("a socket pair");
        let writer = AppWriter::spawn_for(server, kobo_protocol::VERSION);
        let state = Arc::new(Mutex::new(AppState::default()));
        let tasks = Arc::new(Mutex::new(
            TaskRunner::simulated(private_temp_dir())
                .with_capabilities([kobo_policy::Capability::Network]),
        ));
        {
            let draining = Arc::clone(&tasks);
            let writer = Arc::clone(&writer);
            let state = Arc::clone(&state);
            std::thread::spawn(move || drain_tasks(&draining, &writer, &state));
        }
        tasks
            .lock()
            .expect("the task lock")
            .submit(
                kobo_protocol::TaskId(1),
                kobo_protocol::Task::Sleep { seconds: 0 },
            )
            .expect("the task was accepted");

        let mut client = client;
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("a read timeout");
        let frame = read_from(&mut client).expect("an outcome arrived unprompted");
        assert!(
            matches!(
                frame.message,
                Message::TaskOutcome {
                    task: kobo_protocol::TaskId(1),
                    ..
                }
            ),
            "expected the outcome, got {:?}",
            frame.message
        );
    }

    #[test]
    fn the_simulator_reaches_the_network_unless_it_is_told_not_to() {
        // Refusing every request taught a developer nothing except that the
        // simulator refuses requests, and an application that can only reach
        // the network on the device can only be built on the device. Failure
        // handling is still reachable, deliberately, through one variable.
        let mut online = simulated_tasks("gallery", &app_declaration("gallery"));
        assert!(
            online
                .submit(
                    kobo_protocol::TaskId(1),
                    kobo_protocol::Task::Fetch {
                        url: "https://example.invalid/x".into(),
                        offset: 0,
                        max_bytes: 16,
                        credential: None,
                        headers: Vec::new(),
                    },
                )
                .is_ok(),
            "the simulator refused a fetch outright"
        );
        let denied = online.drain().into_iter().any(|finished| {
            matches!(
                finished.outcome,
                kobo_protocol::TaskOutcome::Failed(kobo_protocol::TaskError::Denied)
            )
        });
        assert!(!denied, "the simulator denied a fetch on capability alone");
        online.shutdown();
    }

    pub(super) fn private_temp_dir() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "ks-{}-{}",
            std::process::id(),
            NEXT_PRIVATE_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("create private directory");
        // Windows has no mode bits; the temp directory is already scoped to
        // the owning account by the profile ACL.
        #[cfg(unix)]
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
            .expect("protect private directory");
        root
    }

    #[test]
    fn parses_bounded_http_request() {
        let request = parse_request(b"POST /touch HTTP/1.1\r\nHost: localhost\r\n\r\nx=12&y=34")
            .expect("valid request");
        assert_eq!(request.method, "POST");
        assert_eq!(parse_touch(&request.body), Some((12, 34)));
    }

    #[test]
    fn frame_and_touch_use_ui_hit_testing() {
        let mut simulator = Simulator::new();
        assert_eq!(
            simulator.frame().len(),
            (PROFILE.width * PROFILE.height) as usize
        );
        let button = simulator.screen().layout().nodes[2].rect;
        assert_eq!(
            simulator.touch(button.x + button.width / 2, button.y + button.height / 2),
            Some(ActionId(1))
        );
        assert_eq!(simulator.counter(), 1);
    }

    #[test]
    fn simulation_reports_the_clara_profile_panel_update_and_raw_touch() {
        let mut simulator = Simulator::new();
        let _ = simulator.frame();
        assert!(simulator
            .simulation_json()
            .contains("\"waveform\":\"GC16\""));
        let button = simulator.screen().layout().nodes[2].rect;
        let x = button.x + button.width / 2;
        let y = button.y + button.height / 2;
        simulator.touch(x, y).expect("button is touchable");

        let payload = simulator.simulation_json();
        let raw = POSE
            .display_to_touch(
                u32::try_from(x).expect("positive display x"),
                u32::try_from(y).expect("positive display y"),
            )
            .expect("display point maps to the touch controller");
        assert!(payload.contains("\"id\":\"clara-bw-391\""));
        assert!(payload.contains("\"width\":1072"));
        assert!(payload.contains("\"height\":1448"));
        assert!(payload.contains("\"pixelsPerInch\":300"));
        assert!(payload.contains("\"refreshCount\":2"));
        assert!(payload.contains(&format!("\"raw\":{{\"x\":{},\"y\":{}}}", raw.0, raw.1)));
        assert!(payload.contains("\"panelApproximation\":true"));
    }

    #[test]
    fn observing_frames_does_not_change_panel_history() {
        let mut simulator = Simulator::new();
        let before = simulator.simulation_json();
        for _ in 0..10 {
            let _ = simulator.frame();
            let _ = simulator.ideal_frame();
        }
        let payload = simulator.simulation_json();
        assert_eq!(before, payload);
        assert!(payload.contains("\"refreshCount\":1"));
        assert!(payload.contains("\"dirtyPixelsSinceClean\":0"));
    }

    #[test]
    fn update_tasks_participate_in_all_network_fault_scenarios() {
        for method in [
            kobo_protocol::UpdateMethod::Put,
            kobo_protocol::UpdateMethod::Patch,
        ] {
            let task = kobo_protocol::Task::Update {
                method,
                url: "https://example.invalid/entry/7".into(),
                body: "{}".into(),
                content_type: "application/json".into(),
                credential: Some(kobo_protocol::Credential::bearer("account")),
                headers: Vec::new(),
                max_bytes: 32,
            };
            for (scenario, error) in [
                (Scenario::Offline, kobo_protocol::TaskError::Offline),
                (Scenario::HostDown, kobo_protocol::TaskError::Unreachable),
                (Scenario::PermissionDenied, kobo_protocol::TaskError::Denied),
                (
                    Scenario::MissingSecret,
                    kobo_protocol::TaskError::NoCredential,
                ),
                (Scenario::NetworkTimeout, kobo_protocol::TaskError::TimedOut),
            ] {
                assert_eq!(scenario_task_error(scenario, &task), Some(error));
            }
        }
    }
    #[test]
    fn scenarios_inject_only_the_failures_they_name() {
        let fetch = kobo_protocol::Task::Fetch {
            url: "https://example.invalid/data".into(),
            offset: 0,
            max_bytes: 32,
            credential: None,
            headers: Vec::new(),
        };
        let local = kobo_protocol::Task::ReadFile {
            path: "notes.txt".into(),
        };
        let credentialed_post = kobo_protocol::Task::Post {
            url: "https://example.invalid/data".into(),
            body: "{}".into(),
            content_type: "application/json".into(),
            credential: Some(kobo_protocol::Credential::bearer("api-key")),
            headers: Vec::new(),
            max_bytes: 32,
        };

        assert_eq!(
            scenario_task_error(Scenario::Offline, &fetch),
            Some(kobo_protocol::TaskError::Offline)
        );
        assert_eq!(scenario_task_error(Scenario::Offline, &local), None);
        // The other half of the same problem, which an app has to answer
        // differently: the reader is fine, the host is not.
        assert_eq!(
            scenario_task_error(Scenario::HostDown, &fetch),
            Some(kobo_protocol::TaskError::Unreachable)
        );
        assert_eq!(scenario_task_error(Scenario::HostDown, &local), None);
        assert_eq!(
            scenario_task_error(Scenario::PermissionDenied, &fetch),
            Some(kobo_protocol::TaskError::Denied)
        );
        assert_eq!(
            scenario_task_error(Scenario::NetworkTimeout, &fetch),
            Some(kobo_protocol::TaskError::TimedOut)
        );
        assert_eq!(
            scenario_task_error(Scenario::MissingSecret, &credentialed_post),
            Some(kobo_protocol::TaskError::NoCredential)
        );
        let mut credentialed_get = fetch.clone();
        if let kobo_protocol::Task::Fetch { credential, .. } = &mut credentialed_get {
            *credential = Some(kobo_protocol::Credential::bearer("api-key"));
        }
        assert_eq!(
            scenario_task_error(Scenario::MissingSecret, &credentialed_get),
            Some(kobo_protocol::TaskError::NoCredential)
        );
        assert_eq!(scenario_task_error(Scenario::MissingSecret, &fetch), None);
        assert_eq!(scenario_task_error(Scenario::Normal, &fetch), None);
        assert_eq!(scenario_task_error(Scenario::LowBattery, &fetch), None);
        let none = kobo_policy::Declared::parse([]).unwrap();
        let network = kobo_policy::Declared::parse(["network"]).unwrap();
        assert_eq!(
            simulated_task_error(Scenario::MissingSecret, &credentialed_get, &none, &network),
            Some(kobo_protocol::TaskError::Denied)
        );
        assert_eq!(
            simulated_task_error(Scenario::Normal, &fetch, &network, &none),
            Some(kobo_protocol::TaskError::Offline)
        );
    }

    #[test]
    fn configuration_errors_do_not_silently_choose_a_different_device_or_size() {
        assert_eq!(parse_profile(None).unwrap().id, CLARA_BW_391.id);
        for profile in SUPPORTED_PROFILES {
            assert_eq!(parse_profile(Some(profile.id)).unwrap().id, profile.id);
        }
        assert!(parse_profile(Some("misspelled-reader")).is_err());
        assert!(parse_profile(Some("")).is_err());
        assert!(validate_scale("extra-large").is_ok());
        assert!(validate_scale("140%").is_ok());
        assert!(validate_scale("extra-lagre").is_err());
        assert!(validate_scale("0").is_err());
    }

    #[test]
    fn stream_open_and_next_use_the_same_network_failure_injection() {
        for operation in ["open", "next", "close"] {
            let task = kobo_protocol::Task::Fetch {
                url: "https://example.invalid/events".into(),
                offset: 0,
                max_bytes: 128,
                credential: None,
                headers: vec![kobo_protocol::Header::new(
                    "X-Cobalt-Line-Stream",
                    operation,
                )],
            };
            assert_eq!(
                scenario_task_error(Scenario::Offline, &task),
                Some(kobo_protocol::TaskError::Offline)
            );
            assert_eq!(
                scenario_task_error(Scenario::NetworkTimeout, &task),
                Some(kobo_protocol::TaskError::TimedOut)
            );
        }
    }

    #[test]
    fn storage_full_uses_policy_validation_and_correlated_ipc_replies() {
        use kobo_protocol::{StoreError, StoreRequest, StoreResult};
        let (mut client, server) = channel::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let state = Arc::new(Mutex::new(AppState::default()));
        state.lock().unwrap().scenario = Scenario::StorageFull;
        let writer = AppWriter::spawn_for(server, kobo_protocol::VERSION);
        let root = std::env::temp_dir().join(format!(
            "cobalt-sim-store-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        assert!(!root.exists());
        let store = Store::new(root.join("store"));
        let shelf = Shelf::new(root.join("shelf"));
        for (index, (request, error)) in [
            (
                StoreRequest::Save {
                    key: "../note".into(),
                    value: vec![],
                },
                StoreError::BadKey,
            ),
            (
                StoreRequest::Save {
                    key: "note".into(),
                    value: vec![1],
                },
                StoreError::NoRoom,
            ),
            (
                StoreRequest::ShelfWrite {
                    name: "book".into(),
                    offset: 2,
                    bytes: vec![1],
                    last: true,
                },
                StoreError::Missing,
            ),
            (
                StoreRequest::ShelfWrite {
                    name: "book".into(),
                    offset: 0,
                    bytes: vec![1],
                    last: true,
                },
                StoreError::NoRoom,
            ),
        ]
        .iter()
        .enumerate()
        {
            let id = u32::try_from(index + 40).unwrap();
            answer_store(&writer, id, &store, &shelf, request, &state).unwrap();
            let frame = read_protocol_frame(&mut client).unwrap();
            assert_eq!(frame.request_id, id);
            assert_eq!(
                frame.message,
                Message::StoreResult(StoreResult::Denied(*error))
            );
        }
        assert!(
            !root.exists(),
            "rejected writes must not create directories"
        );
        writer.close();
    }

    #[test]
    fn a_time_format_settings_kept_is_every_apps_and_homes_after_a_restart_too() {
        use kobo_policy::clock::{TimeFormat, TIME_FORMAT_KEY};
        use kobo_protocol::{StoreRequest, StoreResult};
        let settings =
            std::env::temp_dir().join(format!("kobo-sim-time-format-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&settings);
        let before = super::time_format_in(&settings);
        assert_eq!(before, kobo_policy::clock::reader_time_format());
        for format in [TimeFormat::Hours12, TimeFormat::Hours24] {
            let saved = Store::new(&settings).handle(&StoreRequest::Save {
                key: TIME_FORMAT_KEY.into(),
                value: format.word().into(),
            });
            assert!(matches!(saved, StoreResult::Saved { .. }));
            assert_eq!(super::time_format_in(&settings), format);
            let asked = StoreRequest::Load {
                key: TIME_FORMAT_KEY.into(),
            };
            assert_eq!(
                super::time_format_for_home("launcher", &asked, || format),
                Some(StoreResult::Loaded {
                    key: TIME_FORMAT_KEY.into(),
                    value: Some(format.word().into()),
                })
            );
            assert!(super::time_format_for_home("settings", &asked, || format).is_none());
        }
        let _ = std::fs::remove_dir_all(&settings);
    }

    #[test]
    fn storage_full_refuses_shelf_chunks_but_allows_read_and_cleanup() {
        use kobo_protocol::StoreRequest;
        let write = StoreRequest::ShelfWrite {
            name: "comic".into(),
            offset: 0,
            bytes: vec![1],
            last: true,
        };
        assert!(scenario_refuses_store(Scenario::StorageFull, &write));
        assert!(!scenario_refuses_store(Scenario::Normal, &write));
        assert!(!scenario_refuses_store(
            Scenario::StorageFull,
            &StoreRequest::ShelfRemove {
                name: "comic".into()
            }
        ));
        assert!(!scenario_refuses_store(
            Scenario::StorageFull,
            &StoreRequest::Load {
                key: "comic".into()
            }
        ));
    }

    #[test]
    fn unknown_and_offline_apps_do_not_inherit_network_or_shell() {
        use kobo_policy::Capability;
        for name in ["sudoku", "unregistered-application"] {
            assert!(!app_declaration(name).holds(Capability::Network));
            assert!(!app_declaration(name).holds(Capability::Shell));
        }
        assert!(app_declaration("gallery").holds(Capability::Network));
        assert!(app_declaration("terminal").holds(Capability::Shell));
    }

    #[test]
    fn panel_history_tracks_every_screen_even_without_a_screenshot() {
        let mut state = AppState::default();
        for number in 1..=3 {
            state.set_screen(Screen::new(
                number,
                vec![Node::Text {
                    id: NodeId(1),
                    text: format!("Count {number}"),
                    links: vec![],
                }],
            ));
        }
        assert_eq!(state.paints, 3);
        assert_eq!(state.panel.planner.refreshes(), 3);
        let before = state.panel.planner.refreshes();
        for _ in 0..10 {
            let _ = state.panel.frame(false);
            let _ = state.panel.frame(true);
        }
        assert_eq!(state.panel.planner.refreshes(), before);
        for _ in 0..100 {
            state.record("x".repeat(5000));
        }
        assert_eq!(state.logs.len(), 64);
        assert!(state.logs.iter().all(|line| line.len() == 4096));
    }

    #[test]
    fn scenario_and_lifecycle_inputs_are_closed_sets() {
        for scenario in Scenario::ALL {
            assert_eq!(Scenario::parse(scenario.name().as_bytes()), Some(scenario));
        }
        assert_eq!(Scenario::parse(b"surprise"), None);
        assert_eq!(parse_lifecycle(b"foreground"), Some(Lifecycle::Foreground));
        assert_eq!(parse_lifecycle(b"background"), Some(Lifecycle::Background));
        assert_eq!(parse_lifecycle(b"suspended"), None);
    }

    #[test]
    fn leaving_cache_pressure_restores_the_normal_picture_cache() {
        let handle = kobo_ui::PictureHandle(7);
        let mut state = AppState::default();
        assert!(state.pictures.put(handle, 1, 1, vec![kobo_ui::tone::INK]));

        state.scenario = Scenario::CachePressure;
        assert!(!kobo_ui::Pictures::contains(
            state.active_pictures(),
            handle
        ));
        assert!(state
            .pressure_pictures
            .put(handle, 1, 1, vec![kobo_ui::tone::PAPER]));

        state.scenario = Scenario::Normal;
        let restored = kobo_ui::Pictures::get(state.active_pictures(), handle)
            .expect("normal cache survived the scenario");
        assert_eq!(restored.grey, &[kobo_ui::tone::INK]);
    }

    #[test]
    fn manual_clock_delivers_due_callbacks_before_return_and_capture_reads_do_not_tick() {
        // What it compares includes whether the radio is on.
        let _radio = RADIO_TEST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let clock = Arc::new(
            kobo_policy::clock::ManualClock::new(kobo_policy::clock::Snapshot {
                unix_millis: 1_704_067_200_000,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let tasks = Arc::new(Mutex::new(
            TaskRunner::simulated(".").with_manual_clock(Arc::clone(&clock)),
        ));
        tasks
            .lock()
            .unwrap()
            .submit(
                kobo_protocol::TaskId(7),
                kobo_protocol::Task::Sleep { seconds: 30 },
            )
            .unwrap();
        let (mut client, server) = channel::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let session = AppSession {
            state: Arc::new(Mutex::new(AppState {
                time: clock::Time::Manual(clock),
                tasks: Some(tasks),
                ..AppState::default()
            })),
            writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
        };
        session.change_clock("set 1704153600000 330").unwrap();
        assert_eq!(
            session
                .state
                .lock()
                .unwrap()
                .clock_snapshot
                .monotonic_millis,
            0
        );
        let before = session.state.lock().unwrap().simulation_json();
        for _ in 0..5 {
            session.render_frame(false);
            assert_eq!(session.state.lock().unwrap().simulation_json(), before);
        }
        session.change_clock("advance 30000").unwrap();
        let received = read_protocol_frame(&mut client).unwrap();
        assert_eq!(
            received.message,
            Message::TaskOutcome {
                task: kobo_protocol::TaskId(7),
                outcome: kobo_protocol::TaskOutcome::Completed(Vec::new())
            }
        );
        assert!(session
            .writer
            .activity
            .lock()
            .unwrap()
            .json()
            .contains("pendingCallbacks"));
        assert_eq!(
            session
                .state
                .lock()
                .unwrap()
                .clock_snapshot
                .monotonic_millis,
            30_000
        );
        let before = session.state.lock().unwrap().simulation_json();
        assert!(session.change_clock("advance -1").is_err());
        assert!(session.change_clock("advance 999999999999").is_err());
        assert_eq!(session.state.lock().unwrap().simulation_json(), before);
    }

    #[test]
    fn an_app_started_after_a_restart_is_on_the_reader_the_last_one_left() {
        let reader = Arc::new(Mutex::new(Scenario::Normal));
        let started = |reader: &Arc<Mutex<Scenario>>| {
            let (_client, server) = channel::pair().unwrap();
            let mut state = AppState::default();
            state.join_reader(reader).unwrap();
            AppSession {
                state: Arc::new(Mutex::new(state)),
                writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
            }
        };
        let first = started(&reader);
        assert_eq!(current_scenario(&first.state), Scenario::Normal);
        first.set_scenario(Scenario::Offline).unwrap();
        // The route restarts the app: a new process, and a session of its own.
        let second = started(&reader);
        assert_eq!(current_scenario(&second.state), Scenario::Offline);
        let fetch = kobo_protocol::Task::Fetch {
            url: "https://fixture.invalid/catalog".into(),
            offset: 0,
            max_bytes: 32,
            credential: None,
            headers: vec![],
        };
        assert_eq!(
            scenario_task_error(current_scenario(&second.state), &fetch),
            Some(kobo_protocol::TaskError::Offline)
        );
        // Going back online is the script's to say, and the next app hears it.
        second.set_scenario(Scenario::Normal).unwrap();
        assert_eq!(current_scenario(&started(&reader).state), Scenario::Normal);
        // An app on some other simulated reader is not touched by any of it.
        let elsewhere = started(&Arc::new(Mutex::new(Scenario::Normal)));
        second.set_scenario(Scenario::HostDown).unwrap();
        assert_eq!(current_scenario(&elsewhere.state), Scenario::Normal);
    }

    /// The simulator refuses warmth on the readers a device would, and
    /// models the eleven settings of a real control on the rest.
    #[test]
    fn warmth_is_modelled_only_for_a_profile_that_maps_one() {
        for profile in SUPPORTED_PROFILES {
            let expected = match profile.id {
                "clara-bw-391"
                | "clara-bw-395"
                | "clara-colour-393"
                | "libra-colour-390"
                | "libra-colour-390-4.46.23836" => Some(11),
                _ => None,
            };
            assert_eq!(warmth_steps_for(profile), expected, "{}", profile.id);
        }
    }

    #[test]
    fn the_warmth_control_moves_a_mapped_reader_and_is_refused_on_any_other() {
        use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult};
        let session_with = |warmth_steps| {
            let (_client, server) = channel::pair().unwrap();
            AppSession {
                state: Arc::new(Mutex::new(AppState {
                    services: DeviceServices::simulated().with_warmth_steps(warmth_steps),
                    ..AppState::default()
                })),
                writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
            }
        };
        let read = |session: &AppSession| {
            let mut state = session.state.lock().unwrap();
            let answer = state.services.handle(DeviceRequest::ReadWarmth);
            let shown = hardware::json(
                state.effective_hardware(),
                state.orientation,
                state.services.warmth_steps(),
            );
            (answer, shown.get("warmthPercent").cloned())
        };

        let mapped = session_with(Some(11));
        assert_eq!(
            read(&mapped),
            (
                DeviceResult::Warmth {
                    percent: 50,
                    steps: 11
                },
                Some(kobo_json::Value::from(50_u32))
            ),
            "the middle, before anything moves it"
        );
        // Between two settings lands on the nearer, and that is what both
        // the application and the inspector are then told.
        mapped.change_hardware("warmth 87").unwrap();
        assert_eq!(
            read(&mapped),
            (
                DeviceResult::Warmth {
                    percent: 90,
                    steps: 11
                },
                Some(kobo_json::Value::from(90_u32))
            )
        );
        // Brightness and warmth are set apart.
        mapped.change_hardware("frontlight 100").unwrap();
        assert_eq!(read(&mapped).1, Some(kobo_json::Value::from(90_u32)));

        let unmapped = session_with(None);
        assert!(unmapped.change_hardware("warmth 40").is_err());
        assert_eq!(
            read(&unmapped),
            (
                DeviceResult::Denied(DenyReason::Unsupported),
                Some(kobo_json::Value::Null)
            )
        );
        unmapped.change_hardware("frontlight 40").unwrap();
    }

    #[test]
    fn hardware_controls_update_service_reads_and_only_emit_foreground_cover_edges() {
        use kobo_protocol::{DeviceRequest, DeviceResult};
        let (mut client, server) = channel::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let session = AppSession {
            state: Arc::new(Mutex::new(AppState {
                services: DeviceServices::simulated(),
                ..AppState::default()
            })),
            writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
        };
        session.change_hardware("battery 18 charging").unwrap();
        session.change_hardware("frontlight 39").unwrap();
        {
            let mut state = session.state.lock().unwrap();
            assert_eq!(
                state.services.handle(DeviceRequest::ReadBattery),
                DeviceResult::Battery {
                    percent: 18,
                    charging: true
                }
            );
            assert_eq!(
                state.services.handle(DeviceRequest::ReadFrontlight),
                DeviceResult::Frontlight { percent: 39 }
            );
        }
        session.set_scenario(Scenario::LowBattery).unwrap();
        assert_eq!(
            session
                .state
                .lock()
                .unwrap()
                .services
                .handle(DeviceRequest::ReadBattery),
            DeviceResult::Battery {
                percent: 5,
                charging: true
            }
        );
        session.set_scenario(Scenario::Normal).unwrap();
        assert_eq!(
            session
                .state
                .lock()
                .unwrap()
                .services
                .handle(DeviceRequest::ReadBattery),
            DeviceResult::Battery {
                percent: 18,
                charging: true
            }
        );
        session.change_hardware("cover closed").unwrap();
        assert_eq!(
            read_protocol_frame(&mut client).unwrap().message,
            Message::CoverChanged {
                magnet_present: true
            }
        );
        session.change_hardware("cover closed").unwrap();
        assert!(read_protocol_frame(&mut client).is_err());
        session.state.lock().unwrap().lifecycle = Lifecycle::Background;
        session.change_hardware("cover open").unwrap();
        assert!(read_protocol_frame(&mut client).is_err());
        assert_eq!(
            session
                .state
                .lock()
                .unwrap()
                .services
                .handle(DeviceRequest::ReadCover),
            DeviceResult::Cover {
                available: true,
                magnet_present: false
            }
        );
        let before = session.state.lock().unwrap().hardware;
        assert!(session.change_hardware("battery 101 charging").is_err());
        assert_eq!(session.state.lock().unwrap().hardware, before);
    }

    #[test]
    fn two_finger_replay_only_sends_the_bound_zoom_action() {
        let (mut client, server) = channel::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        let mut state = AppState::default();
        let screen = Screen::new(4, Vec::new()).with_page_turns(ActionId(11), ActionId(12));
        state.set_screen(screen.clone().with_pinch_zoom(ActionId(21), ActionId(22)));
        let session = AppSession {
            state: Arc::new(Mutex::new(state)),
            writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
        };
        let gesture = |radii: [u32; 3]| {
            for r in radii {
                let (a, b) = POSE.display_to_touch(400 - r, 500).unwrap();
                let (c, d) = POSE.display_to_touch(400 + r, 500).unwrap();
                session
                    .replay_input(&format!(
                        "touch 3 57 0;3 53 {a};3 54 {b};0 2 0;3 57 1;3 53 {c};3 54 {d};0 2 0;0 0 0"
                    ))
                    .unwrap();
            }
            session.replay_input("touch 1 330 0;0 0 0").unwrap();
        };
        gesture([60, 100, 140]);
        assert_eq!(
            read_protocol_frame(&mut client).unwrap().message,
            Message::Action {
                action: ActionId(21)
            }
        );
        gesture([140, 100, 60]);
        assert_eq!(
            read_protocol_frame(&mut client).unwrap().message,
            Message::Action {
                action: ActionId(22)
            }
        );
        session.state.lock().unwrap().set_screen(screen);
        gesture([60, 100, 140]);
        assert!(read_protocol_frame(&mut client).is_err());
    }

    #[test]
    fn raw_hold_and_page_press_deliver_real_messages_and_background_input_is_quiet() {
        let clock = Arc::new(
            kobo_policy::clock::ManualClock::new(kobo_policy::clock::Snapshot {
                unix_millis: 1_704_067_200_000,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let (mut client, server) = channel::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let mut state = AppState {
            time: clock::Time::Manual(Arc::clone(&clock)),
            ..AppState::default()
        };
        state.set_screen(Screen::new(4, Vec::new()).with_hold(ActionId(13)));
        let session = AppSession {
            state: Arc::new(Mutex::new(state)),
            writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
        };
        let (x, y) = POSE.display_to_touch(500, 500).unwrap();
        session
            .replay_input(&format!("touch 3 47 0;3 57 9;3 53 {x};3 54 {y};0 0 0"))
            .unwrap();
        clock.advance(Duration::from_millis(500)).unwrap();
        session.replay_input("touch 3 57 -1;0 0 0").unwrap();
        assert_eq!(
            read_protocol_frame(&mut client).unwrap().message,
            Message::Action {
                action: ActionId(13)
            }
        );
        session.replay_input("gpio 4 3 24").unwrap();
        session.replay_input("gpio 1 194 1").unwrap();
        assert_eq!(
            read_protocol_frame(&mut client).unwrap().message,
            Message::PageTurn { forward: true }
        );
        session.replay_input("gpio 1 194 0").unwrap();
        assert!(read_protocol_frame(&mut client).is_err());
        session.state.lock().unwrap().lifecycle = Lifecycle::Background;
        session.replay_input("gpio 1 194 1").unwrap();
        assert!(read_protocol_frame(&mut client).is_err());
    }

    #[test]
    fn a_page_press_on_a_reader_without_buttons_is_delivered_and_noted() {
        for page_keys in [false, true] {
            let (mut client, server) = super::channel::pair().unwrap();
            client
                .set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            let mut state = AppState {
                page_keys,
                ..AppState::default()
            };
            state.set_screen(Screen::new(4, Vec::new()));
            let session = AppSession {
                state: Arc::new(Mutex::new(state)),
                writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
            };
            session.replay_input("gpio 1 194 1").unwrap();
            assert_eq!(
                read_protocol_frame(&mut client).unwrap().message,
                Message::PageTurn { forward: true }
            );
            let noted = session
                .state
                .lock()
                .unwrap()
                .logs
                .iter()
                .any(|line| line.contains("no page-turn buttons"));
            assert_eq!(noted, !page_keys);
        }
    }

    #[test]
    fn the_default_clara_bw_profile_has_no_page_buttons_and_hears_both_bands() {
        assert!(!AppState::default().page_keys);
        assert_eq!(profile_facts().wifi_bands, facts::Bands::Dual);
    }

    #[test]
    fn lifecycle_control_sends_the_real_sdk_event() {
        let (mut client, server) = channel::pair().expect("socket pair");
        let session = AppSession {
            state: Arc::new(Mutex::new(AppState::default())),
            writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
        };

        session
            .send_lifecycle(Lifecycle::Background)
            .expect("send lifecycle");
        let received = read_protocol_frame(&mut client).expect("read lifecycle");
        assert_eq!(received.message, Message::Lifecycle(Lifecycle::Background));
        assert_eq!(
            session.state.lock().expect("state lock").lifecycle,
            Lifecycle::Background
        );
    }

    #[test]
    fn an_application_that_is_put_away_opens_no_connection_and_listening_is_no_work() {
        use kobo_protocol::sockets::{SOCKET_ADDRESS, SOCKET_HEADER};
        use kobo_protocol::{Header, Task, TaskError, TaskId, TaskOutcome};
        let (mut client, server) = channel::pair().expect("socket pair");
        let session = AppSession {
            state: Arc::new(Mutex::new(AppState::default())),
            writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
        };
        let tasks = Arc::new(Mutex::new(
            TaskRunner::simulated(private_temp_dir())
                .with_capabilities([kobo_policy::Capability::Network])
                .with_sockets(Arc::new(|_, _, _| Err(TaskError::Unreachable))),
        ));
        session.state.lock().unwrap().tasks = Some(Arc::clone(&tasks));
        let about = |url: &str, says: &str, body: &str| Task::Post {
            url: url.into(),
            body: body.into(),
            content_type: kobo_net::exchanged::REQUEST_TYPE.into(),
            credential: None,
            headers: vec![Header::new(SOCKET_HEADER, says)],
            max_bytes: 0,
        };
        let mut ended = |work: Task| {
            submit_simulated_task(
                &tasks,
                &session.writer,
                &session.state,
                TaskId(1),
                work,
                None,
            )
            .unwrap();
            let activity = session.writer.activity.lock().unwrap().json();
            assert!(activity.contains("\"activeWork\":0"), "{activity}");
            std::thread::sleep(Duration::from_millis(100));
            deliver_task_outcomes(&tasks, &session.writer, &session.state).unwrap();
            loop {
                let message = read_protocol_frame(&mut client).unwrap().message;
                if let Message::TaskOutcome { outcome, .. } = message {
                    return outcome;
                }
            }
        };
        let greeting = "\0Cobalt-Request GET\n\n";
        let open = || about("https://a.example/", "open", greeting);
        let unreachable = TaskOutcome::Failed(TaskError::Unreachable);
        assert_eq!(ended(open()), unreachable);
        session.send_lifecycle(Lifecycle::Background).unwrap();
        assert_eq!(ended(open()), TaskOutcome::Cancelled);
        assert_eq!(
            ended(about(SOCKET_ADDRESS, "hear", "")),
            TaskOutcome::Completed(Vec::new())
        );
        session.send_lifecycle(Lifecycle::Foreground).unwrap();
        assert_eq!(ended(open()), unreachable);
    }

    #[test]
    fn rendered_landscape_control_accepts_a_tap_at_its_physical_centre() {
        let action = ActionId(77);
        let screen = Screen::new(
            1,
            vec![Node::Button {
                id: NodeId(1),
                action,
                label: "Open".to_owned(),
                state: kobo_ui::ControlState::Enabled,
                emphasis: kobo_ui::Emphasis::Primary,
            }],
        );
        let orientation = kobo_ui::Orientation::Landscape;
        let logical = screen
            .layout_with(
                &profile_metrics().oriented(orientation),
                &kobo_ui::Chrome::default(),
            )
            .rect_of_action(action)
            .expect("button");
        let physical = physical_rect(orientation, logical);
        let (client, server) = channel::pair().expect("socket pair");
        drop(client);
        let session = AppSession {
            state: Arc::new(Mutex::new(AppState {
                screen: screen.clone(),
                orientation,
                ..AppState::default()
            })),
            writer: AppWriter::spawn_for(server, kobo_protocol::VERSION),
        };

        session.state.lock().unwrap().commit_frame();
        let frame = session.render_frame(false);
        let width = usize::try_from(profile_metrics().width).expect("panel width");
        let inked = (physical.y..physical.y + physical.height)
            .flat_map(|y| (physical.x..physical.x + physical.width).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                frame[usize::try_from(y).expect("positive y") * width
                    + usize::try_from(x).expect("positive x")]
                    != kobo_ui::tone::PAPER
            })
            .count();
        assert!(inked > 0, "the transformed control was not rendered");
        assert_eq!(
            session.touch_action(
                physical.x + physical.width / 2,
                physical.y + physical.height / 2,
            ),
            Some(action)
        );

        let layout = layout_json(&screen, 1, orientation);
        assert!(layout.contains(&format!("\"x\":{}", physical.x)));
        assert!(layout.contains(&format!("\"y\":{}", physical.y)));
    }

    #[test]
    fn diagnostics_endpoint_payload_names_layout_failures() {
        let screen = Screen::new(
            1,
            (0..80)
                .map(|index| Node::Text {
                    id: NodeId(index + 1),
                    text: "One visible line".into(),
                    links: Vec::new(),
                })
                .collect(),
        );
        let payload = diagnostics_json(
            &screen,
            &kobo_ui::PictureCache::default(),
            kobo_ui::Orientation::Portrait,
        );
        assert!(payload.starts_with("{\"issues\":["));
        assert!(payload.contains("below the content area"));
        assert!(payload.contains("\"severity\":\"error\""));
    }

    #[test]
    fn diagnostics_fail_when_an_interactive_control_is_offscreen() {
        let screen = Screen::new(
            1,
            vec![Node::Grid {
                id: NodeId(100),
                columns: 1,
                square: false,
                cells: (0..81)
                    .map(|index| kobo_ui::Cell::new(ActionId(index + 1), index.to_string()))
                    .collect(),
            }],
        );
        let payload = diagnostics_json(
            &screen,
            &kobo_ui::PictureCache::default(),
            kobo_ui::Orientation::Portrait,
        );
        assert!(
            payload.contains("interactive control is outside the visible panel"),
            "{payload}"
        );
        assert!(payload.contains("\"severity\":\"error\""));
    }

    #[test]
    fn landscape_diagnostics_report_physical_framebuffer_rectangles() {
        let screen = Screen::new(
            1,
            vec![Node::Grid {
                id: NodeId(100),
                columns: 1,
                square: false,
                cells: (0..81)
                    .map(|index| kobo_ui::Cell::new(ActionId(index + 1), index.to_string()))
                    .collect(),
            }],
        );
        let orientation = kobo_ui::Orientation::Landscape;
        let diagnostics = screen.diagnostics_with_pictures(
            &profile_metrics().oriented(orientation),
            &kobo_ui::Chrome::default(),
            &kobo_ui::PictureCache::default(),
        );
        let logical = diagnostics
            .issues
            .iter()
            .find_map(|issue| issue.rect)
            .expect("diagnostic rectangle");
        let physical = physical_rect(orientation, logical);
        let payload = diagnostics_json(&screen, &kobo_ui::PictureCache::default(), orientation);
        assert!(payload.contains(&format!(
            "\"rect\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}",
            physical.x, physical.y, physical.width, physical.height
        )));
    }

    #[test]
    fn accepts_only_requested_loopback_addresses() {
        assert_eq!(
            parse_local_address("3000").expect("port"),
            "127.0.0.1:3000".parse().expect("address")
        );
        assert_eq!(
            parse_local_address("localhost:0").expect("localhost"),
            "127.0.0.1:0".parse().expect("address")
        );
        assert!(parse_local_address("0.0.0.0:3000").is_err());
        assert!(parse_local_address("192.0.2.1:3000").is_err());
        assert!(parse_local_address("[::1]:3000").is_err());
    }

    #[test]
    fn app_server_polling_reports_no_pending_connection() {
        let root = private_temp_dir();
        let socket_path = root.join("app.sock");
        let server = AppServer::bind("127.0.0.1:0", &socket_path).expect("bind app server");
        server.set_nonblocking(true).expect("enable polling");
        assert!(server.try_accept_app().expect("poll app").is_none());
        drop(server);
        assert!(!socket_path.exists());
        fs::remove_dir(root).expect("remove private directory");
    }

    /// A dropped connection is the commonest thing a listener on a developer's
    /// own machine sees, and it used to end the session: the browser preconnect
    /// that is never used, whatever is watching for open ports, a reload
    /// abandoned before the request went out. Each one arrived as an
    /// `UnexpectedEof` from the first read and took the simulator, and the
    /// application running behind it, down with it.
    #[test]
    fn a_connection_that_sends_no_request_does_not_end_the_session() {
        let mut server = Server::bind_address("127.0.0.1:0").expect("bind simulator");
        let address = server.local_addr().expect("simulator address");
        thread::spawn(move || server.serve());

        TcpStream::connect(address)
            .expect("open a connection")
            .shutdown(std::net::Shutdown::Both)
            .expect("close it again unused");

        let mut stream = TcpStream::connect(address).expect("ask for the page afterwards");
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .expect("send the request");
        let mut answer = [0_u8; 15];
        stream.read_exact(&mut answer).expect("read the answer");
        assert_eq!(&answer, b"HTTP/1.1 200 OK");
    }

    #[cfg(unix)] // ownership and mode validation exist only on Unix
    #[test]
    fn app_server_rejects_non_private_socket_parent() {
        let root = private_temp_dir();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).expect("make parent unsafe");
        assert!(AppServer::bind("127.0.0.1:0", root.join("app.sock")).is_err());
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
            .expect("restore private permissions");
        fs::remove_dir(root).expect("remove private directory");
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn app_server_handshakes_renders_and_returns_actions() {
        let root = private_temp_dir();
        let socket_path = root.join("app.sock");
        let server = AppServer::bind("127.0.0.1:0", &socket_path).expect("bind app server");
        #[cfg(unix)]
        assert_eq!(
            fs::symlink_metadata(&socket_path)
                .expect("socket metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let address = server.local_addr().expect("HTTP address");
        let (ready_sender, ready_receiver) = mpsc::channel();
        let app_socket_path = socket_path.clone();
        let app = thread::spawn(move || -> io::Result<ActionId> {
            let mut stream = channel::connect(&app_socket_path)?;
            write_protocol_frame(
                &mut stream,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 7,
                    message: Message::Hello {
                        name: "test-app".into(),
                    },
                },
            )?;
            let welcome = read_protocol_frame(&mut stream)?;
            assert_eq!(welcome.request_id, 7);
            assert_eq!(
                welcome.message,
                Message::Welcome {
                    width: u16::try_from(PROFILE.width).expect("profile width"),
                    height: u16::try_from(PROFILE.height).expect("profile height"),
                    pixels_per_inch: layout_density(),
                    text_scale: kobo_ui::TextScale::Default,
                    colour_panel: PROFILE.colour_panel,
                }
            );
            write_protocol_frame(
                &mut stream,
                &Frame {
                    version: kobo_protocol::VERSION,
                    request_id: 8,
                    message: Message::SetScreen(Screen::new(
                        1,
                        vec![Node::Button {
                            id: NodeId(1),
                            action: ActionId(9),
                            label: "Tap".into(),
                            state: kobo_ui::ControlState::Enabled,
                            emphasis: kobo_ui::Emphasis::Normal,
                        }],
                    )),
                },
            )?;
            ready_sender.send(()).expect("test receiver");
            match read_protocol_frame(&mut stream)?.message {
                Message::Action { action } => Ok(action),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "expected action",
                )),
            }
        });
        let session = server.accept_app().expect("accept app");
        ready_receiver.recv().expect("screen sent");
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while std::time::Instant::now() < deadline {
            if !session.screen().nodes.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let screen = session.screen();
        assert!(
            !screen.nodes.is_empty(),
            "screen was not rendered within one second"
        );
        let button = screen
            .layout()
            .nodes
            .iter()
            .find(|node| matches!(node.kind, kobo_ui::LayoutKind::Button(..)))
            .expect("rendered button")
            .rect;
        let (x, y) = (button.x + button.width / 2, button.y + button.height / 2);

        let browser = thread::spawn(move || -> io::Result<()> {
            let mut stream = TcpStream::connect(address)?;
            let body = format!("x={x}&y={y}");
            stream.write_all(
                format!(
                    "POST /touch HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )?;
            let mut response = String::new();
            stream.read_to_string(&mut response)?;
            assert!(response.starts_with("HTTP/1.1 204"));
            Ok(())
        });
        server.serve_one(&session).expect("serve touch");
        browser.join().expect("browser thread").expect("browser IO");
        assert_eq!(
            app.join().expect("app thread").expect("app IO"),
            ActionId(9)
        );
        drop(session);
        drop(server);
        assert!(!socket_path.exists());
        fs::remove_dir(root).expect("remove private directory");
    }

    #[test]
    fn app_server_does_not_remove_replacement_path() {
        let root = private_temp_dir();
        let socket_path = root.join("app.sock");
        let server = AppServer::bind("127.0.0.1:0", &socket_path).expect("bind app server");
        fs::remove_file(&socket_path).expect("unlink server socket");
        fs::write(&socket_path, b"replacement").expect("write replacement");

        drop(server);
        assert_eq!(
            fs::read(&socket_path).expect("replacement remains"),
            b"replacement"
        );
        fs::remove_file(socket_path).expect("remove replacement");
        fs::remove_dir(root).expect("remove private directory");
    }

    #[test]
    fn each_simulated_app_session_starts_in_portrait() {
        assert_eq!(
            AppState::default().orientation,
            kobo_ui::Orientation::Portrait
        );
    }
}

#[cfg(test)]
mod text_entry_tests;

#[cfg(test)]
mod key_tests;

#[cfg(test)]
mod sweep_tests;
#[cfg(test)]
mod swipe_tests;
#[cfg(test)]
mod switcher_tests;

#[cfg(test)]
mod battery_tests;
