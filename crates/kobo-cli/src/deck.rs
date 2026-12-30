//! Assign Deck pads on the computer and push the layout the reader paints.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const USAGE: &str = concat!(
    "usage: kobo deck init [--preset build|home|media|focus|apps] [--home DIR]\n\
                     \x20      kobo deck add-page --preset build|home|media|focus|apps [--home DIR]\n\
                     \x20      kobo deck set PAD [--page NAME] --label LABEL [--detail TEXT] [--icon NAME] \
                     (--run CMD | --url URL | --launch APP) [--confirm | --no-confirm] [--home DIR]\n\
                     \x20      kobo deck icons\n\
                     \x20      kobo deck ls [--home DIR]\n\
                     \x20      kobo deck show [--json | --editor] [--home DIR]\n\
                     \x20      kobo deck push ",
    "[", crate::targets::target_flags!(), " | --out PATH]",
    " [--home DIR]\n\
                     Only --editor includes local commands. Never send its output to a reader.\n\
                     Assign a pad (1-15) on the computer-owned deck.toml. --launch and --url\n\
                     become shell commands Sidekick runs from the owner's home directory.\n",
    crate::targets::saved_reader_note!(),
);
const DEFAULT_PAGE: &str = "Home";
const MAX_PAGES: usize = 32;
/// How many pads one page holds.
///
/// Fifteen, because that is how many the reader's deck draws: three rows of
/// five is the shape of the panel it is painted on. Twelve was allowed here
/// for a while, which meant the computer could describe a deck the reader
/// could not see all of, and the two numbers never appeared on the same
/// screen so nobody noticed.
const MAX_KEYS: usize = 15;
const MAX_LABEL: usize = 16;
const MAX_DETAIL: usize = 40;
const MAX_PAGE_NAME: usize = 24;
const DEVICE_ROOT: &str = "/mnt/onboard/.adds/cobalt/state/deck";
const PAIRED_KEY: &str = "paired";
const CACHE_KEY: &str = "cache.deck-cache";
const LOCAL_PAIRING: &str = "local|assigned";

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    label: String,
    icon: String,
    detail: String,
    run: String,
    confirm: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Page {
    name: String,
    keys: Vec<Key>,
}

#[derive(Clone, Debug, Eq, PartialEq, Default)]
struct Layout {
    pages: Vec<Page>,
}

enum Destination<'a> {
    Device(&'a str),
    Simulator,
    File(&'a str),
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    match arguments.first().map(String::as_str) {
        Some("init") => init(&arguments[1..], false),
        Some("add-page") => init(&arguments[1..], true),
        Some("icons") if arguments.len() == 1 => {
            for (name, _) in kobo_ui::Glyph::DECK_ICONS {
                println!("{name}");
            }
            Ok(())
        }
        Some("set") => set(&arguments[1..]),
        Some("ls") => list(&arguments[1..], false),
        Some("show") => show(&arguments[1..]),
        Some("push") => push(&arguments[1..]),
        _ => Err(USAGE.to_owned()),
    }
}

fn init(arguments: &[String], append: bool) -> Result<(), String> {
    let (preset, home) = parse_init(arguments)?;
    let directory = config_dir(home)?;
    fs::create_dir_all(&directory)
        .map_err(|error| format!("create {}: {error}", directory.display()))?;
    println!("Deck config directory ready: {}", directory.display());
    let Some(preset) = preset else {
        if append {
            return Err(USAGE.to_owned());
        }
        println!("Assign pads with kobo deck set. A paired Deck picks up each change by itself.");
        println!("Or start from one: kobo deck init --preset build, or --preset home.");
        return Ok(());
    };
    let path = config_path(home)?;
    if !append && path.exists() {
        return Err(format!(
            "{} already exists; a preset would write over what is on it",
            path.display()
        ));
    }
    let project =
        env::current_dir().map_err(|error| format!("find the folder this was run in: {error}"))?;
    let mut layout = preset.layout(&project, cfg!(target_os = "macos"));
    if path.exists() {
        let mut current = load(&path)?;
        let name = &layout.pages[0].name;
        if current
            .pages
            .iter()
            .any(|page| page.name.eq_ignore_ascii_case(name))
        {
            return Err(format!("A page named {name} already exists."));
        }
        if current.pages.len() >= MAX_PAGES {
            return Err("Deck already has 32 pages.".into());
        }
        current.pages.append(&mut layout.pages);
        layout = current;
    }
    write_layout(&path, &layout)?;
    println!(
        "Wrote the {} preset to {}: {} pad(s) across {} page(s).",
        preset.name(),
        path.display(),
        layout.pad_count(),
        layout.pages.len()
    );
    if preset == Preset::Build {
        println!("Its pads run in {}.", project.display());
        if env::var_os("HOME").is_some_and(|home| Path::new(&home) == project) {
            println!(
                "That is your home folder. Run this from your project folder instead, or edit \
                 the run lines in deck.toml."
            );
        }
    }
    println!(
        "Change any pad with kobo deck set. A paired Deck picks up each change by itself; \
         pair it with kobo sidekick init if you have not."
    );
    Ok(())
}

/// A deck worth having before anybody has written one.
///
/// Not a demonstration: every command here is one somebody actually runs, and
/// the point of a preset is that a new deck does something on the first press
/// rather than after twenty minutes of `kobo deck set`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Preset {
    /// What a developer reaches for between saves.
    Build,
    /// What the same person reaches for when they put the laptop down.
    Home,
    Media,
    Focus,
    Apps,
}

impl Preset {
    const fn name(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Home => "home",
            Self::Media => "media",
            Self::Focus => "focus",
            Self::Apps => "apps",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "build" => Some(Self::Build),
            "home" => Some(Self::Home),
            "media" => Some(Self::Media),
            "focus" => Some(Self::Focus),
            "apps" => Some(Self::Apps),
            _ => None,
        }
    }

    /// The preset's pads, for a project in `project` on this kind of computer.
    ///
    /// The helper runs every pad from the owner's home folder, so the build
    /// pads used to run `cargo test` in a folder with no project in it. They
    /// now change into the folder `init` was run from first. The home pads
    /// used to be Linux tools and two commands that do not exist anywhere;
    /// they are now the ones each kind of computer actually has.
    fn layout(self, project: &Path, macos: bool) -> Layout {
        if cfg!(windows) && !macos && self != Self::Build {
            return windows_page(self);
        }
        let keys = match self {
            Self::Build => build_keys(project),
            Self::Apps if macos => ["Safari", "Mail", "Calendar", "Notes", "Finder", "Music"]
                .into_iter()
                .map(|app| {
                    (
                        app,
                        "open app",
                        format!("open -a {}", shell_quote(app)),
                        false,
                    )
                })
                .collect(),
            Self::Apps => vec![
                (
                    "Web",
                    "open browser",
                    "xdg-open https://www.wikipedia.org".into(),
                    false,
                ),
                ("Mail", "compose mail", "xdg-email".into(), false),
                ("Files", "home folder", "xdg-open .".into(), false),
            ],
            Self::Home | Self::Media | Self::Focus => {
                let mut keys = if macos {
                    mac_home_keys()
                } else {
                    linux_home_keys()
                };
                keys.retain(|(label, ..)| match self {
                    Self::Media => matches!(
                        *label,
                        "Play" | "Pause" | "Next" | "Louder" | "Quieter" | "Mute"
                    ),
                    Self::Focus => {
                        matches!(*label, "Timer" | "Pause" | "Mute" | "Screen off" | "Lock")
                    }
                    _ => true,
                });
                keys
            }
        };
        Layout {
            pages: vec![Page {
                name: match self {
                    Self::Build => "Build".to_owned(),
                    Self::Home => "Home".to_owned(),
                    Self::Media => "Media".to_owned(),
                    Self::Focus => "Focus".to_owned(),
                    Self::Apps => "Apps".to_owned(),
                },
                keys: keys
                    .into_iter()
                    .map(|(label, detail, run, confirm)| Key {
                        label: label.to_owned(),
                        icon: match label {
                            "Test" => "test",
                            "Format" => "keyboard",
                            "Lint" => "check",
                            "Build" => "build",
                            "Status" => "status",
                            "Pull" => "download",
                            "Deploy" => "terminal",
                            "Play" => "play",
                            "Pause" => "pause",
                            "Next" => "next",
                            "Louder" => "volume-up",
                            "Quieter" => "volume-down",
                            "Mute" => "headphones",
                            "Timer" => "timer",
                            "Screen off" => "power",
                            "Lock" => "lock",
                            "Safari" | "Web" => "web",
                            "Music" => "music",
                            "Calendar" => "calendar",
                            "Notes" => "note",
                            "Finder" | "Files" => "folder",
                            "Mail" => "mail",
                            _ => "default",
                        }
                        .into(),
                        detail: detail.to_owned(),
                        run,
                        confirm,
                    })
                    .collect(),
            }],
        }
    }
}

/// One pad as a preset writes it: label, detail, command, asks first.
type PresetKey = (&'static str, &'static str, String, bool);

fn build_keys(project: &Path) -> Vec<PresetKey> {
    let path = project.display().to_string();
    let here = if cfg!(windows) {
        let folder = path.strip_prefix(r"\\?\").unwrap_or(&path);
        format!("cd /d \"{folder}\" && ")
    } else {
        format!("cd {} && ", shell_quote(&path))
    };
    [
        ("Test", "cargo test", "cargo test --workspace", false),
        ("Format", "cargo fmt", "cargo fmt --all", false),
        ("Lint", "cargo clippy", "cargo clippy --workspace", false),
        ("Build", "release build", "cargo build --release", false),
        ("Status", "git status", "git status --short", false),
        ("Pull", "git pull", "git pull --ff-only", false),
        // The one that asks first, because it is the one that is
        // hard to take back from the other side of the room.
        ("Deploy", "deploy the site", "make deploy", true),
    ]
    .into_iter()
    .map(|(label, detail, run, confirm)| (label, detail, format!("{here}{run}"), confirm))
    .collect()
}

fn mac_home_keys() -> Vec<PresetKey> {
    let music = |verb: &str| format!("osascript -e 'tell application \"Music\" to {verb}'");
    vec![
        ("Play", "start the music", music("play"), false),
        ("Pause", "pause the music", music("pause"), false),
        ("Next", "next track", music("next track"), false),
        (
            "Louder",
            "volume up",
            "osascript -e 'set volume output volume ((output volume of (get volume settings)) + 10)'".to_owned(),
            false,
        ),
        (
            "Quieter",
            "volume down",
            "osascript -e 'set volume output volume ((output volume of (get volume settings)) - 10)'".to_owned(),
            false,
        ),
        (
            "Mute",
            "mute or unmute",
            "osascript -e 'set volume output muted (not (output muted of (get volume settings)))'".to_owned(),
            false,
        ),
        (
            "Timer",
            "five minutes",
            "sleep 300 && osascript -e 'display notification \"Five minutes are up.\" with title \"Deck\"'".to_owned(),
            false,
        ),
        ("Screen off", "sleep the display", "pmset displaysleepnow".to_owned(), true),
    ]
}

// The Windows helper starts cmd.exe. Use Windows applications and the
// system media keys instead of the Linux desktop commands.
fn windows_page(preset: Preset) -> Layout {
    let mut keys = Vec::new();
    let mut add = |label: &str, icon: &str, run: String, confirm| {
        keys.push(Key {
            label: label.into(),
            detail: String::new(),
            icon: icon.into(),
            run,
            confirm,
        });
    };
    if matches!(preset, Preset::Apps | Preset::Home) {
        for (label, icon, program) in [
            ("Files", "folder", "explorer.exe"),
            ("Notes", "note", "notepad.exe"),
            ("Calculator", "app", "calc.exe"),
            ("Settings", "settings", "start ms-settings:"),
        ] {
            add(label, icon, program.into(), false);
        }
    }
    if matches!(preset, Preset::Home | Preset::Media | Preset::Focus) {
        // Send one Windows multimedia key press and release.
        for (label, icon, code) in [
            ("Play / pause", "play", 179),
            ("Next", "next", 176),
            ("Previous", "previous", 177),
            ("Louder", "volume-up", 175),
            ("Quieter", "volume-down", 174),
            ("Mute", "headphones", 173),
        ] {
            if preset == Preset::Focus && code != 173 {
                continue;
            }
            add(
                label,
                icon,
                format!(
                    r#"powershell.exe -NoProfile -Command "Add-Type -Namespace Deck -Name Media -MemberDefinition ('[DllImport(' + [char]34 + 'user32.dll' + [char]34 + ')] public static extern void keybd_event(byte key, byte scan, uint flags, System.UIntPtr extra);'); [Deck.Media]::keybd_event({code},0,0,[UIntPtr]::Zero); [Deck.Media]::keybd_event({code},0,2,[UIntPtr]::Zero)""#
                ),
                false,
            );
        }
    }
    if matches!(preset, Preset::Home | Preset::Focus) {
        add(
            "Timer",
            "timer",
            "powershell.exe -NoProfile -Command Start-Sleep 300 && msg %USERNAME% Five minutes are up.".into(),
            false,
        );
        add(
            "Lock",
            "lock",
            "rundll32.exe user32.dll,LockWorkStation".into(),
            true,
        );
    }
    Layout {
        pages: vec![Page {
            name: title_case(preset.name(), MAX_PAGE_NAME),
            keys,
        }],
    }
}

fn linux_home_keys() -> Vec<PresetKey> {
    vec![
        (
            "Play",
            "start the music",
            "playerctl play".to_owned(),
            false,
        ),
        (
            "Pause",
            "pause the music",
            "playerctl pause".to_owned(),
            false,
        ),
        ("Next", "next track", "playerctl next".to_owned(), false),
        (
            "Louder",
            "volume up",
            "pactl set-sink-volume @DEFAULT_SINK@ +10%".to_owned(),
            false,
        ),
        (
            "Quieter",
            "volume down",
            "pactl set-sink-volume @DEFAULT_SINK@ -10%".to_owned(),
            false,
        ),
        (
            "Mute",
            "mute or unmute",
            "pactl set-sink-mute @DEFAULT_SINK@ toggle".to_owned(),
            false,
        ),
        (
            "Timer",
            "five minutes",
            "sleep 300 && notify-send Deck 'Five minutes are up.'".to_owned(),
            false,
        ),
        (
            "Lock",
            "lock the screen",
            "loginctl lock-session".to_owned(),
            true,
        ),
    ]
}

fn parse_init(arguments: &[String]) -> Result<(Option<Preset>, Option<&str>), String> {
    let mut preset = None;
    let mut home = None;
    let mut at = 0;
    while at < arguments.len() {
        match arguments[at].as_str() {
            "--preset" => {
                let name = arguments.get(at + 1).ok_or_else(|| USAGE.to_owned())?;
                preset = Some(Preset::from_name(name).ok_or_else(|| {
                    format!("unknown preset {name}; choose build, home, media, focus or apps")
                })?);
                at += 2;
            }
            "--home" => {
                home = Some(
                    arguments
                        .get(at + 1)
                        .ok_or_else(|| USAGE.to_owned())?
                        .as_str(),
                );
                at += 2;
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    Ok((preset, home))
}

fn set(arguments: &[String]) -> Result<(), String> {
    let assignment = parse_set(arguments)?;
    let path = config_path(assignment.home)?;
    let pad = assignment.pad;
    let (page_name, assigned) = assign(&path, assignment)?;
    println!(
        "Assigned pad {pad} on '{page_name}': {} · {}",
        assigned.label, assigned.detail
    );
    Ok(())
}

fn assign(path: &Path, assignment: Assignment<'_>) -> Result<(String, Key), String> {
    let mut layout = if path.exists() {
        load(path)?
    } else {
        Layout::default()
    };
    let page_name = assignment.page.unwrap_or_else(|| {
        layout
            .pages
            .first()
            .map_or_else(|| DEFAULT_PAGE.to_owned(), |page| page.name.clone())
    });
    let pad = assignment.pad;
    {
        let page = page_mut(&mut layout, &page_name)?;
        if pad > page.keys.len() + 1 {
            return Err(format!(
                "pad {pad} is past the next free slot; assign pad {} first",
                page.keys.len() + 1
            ));
        }
        let key = Key {
            label: assignment.label,
            detail: assignment.detail,
            icon: assignment.icon.unwrap_or_else(|| {
                page.keys
                    .get(pad - 1)
                    .map_or_else(|| "default".into(), |key| key.icon.clone())
            }),
            run: assignment.run,
            confirm: assignment
                .confirm
                .unwrap_or_else(|| page.keys.get(pad - 1).is_some_and(|key| key.confirm)),
        };
        if pad == page.keys.len() + 1 {
            page.keys.push(key);
        } else {
            page.keys[pad - 1] = key;
        }
    }
    write_layout(path, &layout)?;
    let assigned = layout
        .page(&page_name)
        .and_then(|page| page.keys.get(pad - 1))
        .expect("just assigned");
    Ok((page_name, assigned.clone()))
}

pub(crate) fn is_preset(name: &str) -> bool {
    Preset::from_name(name).is_some()
}

// Use the same parser as deck set without exposing commands in a process
// listing. A second browser tab must reload before editing a newer layout.
pub(crate) fn edit(body: &serde_json::Value) -> Result<serde_json::Value, String> {
    static EDIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = EDIT.lock().map_err(|_| "Deck editor unavailable")?;
    edit_at(&config_path(None)?, body)
}

fn edit_at(path: &Path, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    let field = |key: &str| body[key].as_str().unwrap_or_default();
    let bytes = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    let version = crate::sha256::hex_digest(bytes.as_deref().unwrap_or_default());
    if field("action") == "show" {
        let layout = match bytes {
            Some(data) => parse_toml(std::str::from_utf8(&data).map_err(|_| "Invalid Deck file")?)?,
            None => Layout::default(),
        };
        let mut result = editor(&layout);
        result["version"] = version.into();
        result["max_pages"] = MAX_PAGES.into();
        result["icons"] = serde_json::json!(kobo_ui::Glyph::DECK_ICONS
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>());
        result["presets"] = serde_json::json!([
            Preset::Media,
            Preset::Focus,
            Preset::Apps,
            Preset::Home,
            Preset::Build
        ]
        .map(Preset::name));
        return Ok(result);
    }
    if field("version") != version {
        return Err("The layout changed. Reload Deck before saving.".into());
    }
    match field("action") {
        "set" => {
            let option = match field("kind") {
                "run" => "--run",
                "launch" => "--launch",
                "url" => "--url",
                _ => return Err("Choose a pad action.".into()),
            };
            if field("target").trim().is_empty()
                || ["page", "label", "detail", "target"]
                    .iter()
                    .any(|k| field(k).chars().any(char::is_control))
            {
                return Err("Enter a single line for each pad field.".into());
            }
            let confirm = match body["confirm"].as_bool() {
                Some(true) => "--confirm",
                Some(false) => "--no-confirm",
                None => return Err("Choose whether to confirm this action.".into()),
            };
            let mut args = vec![
                body["pad"].to_string(),
                "--page".into(),
                field("page").trim().into(),
                "--label".into(),
                field("label").trim().into(),
                "--detail".into(),
                field("detail").into(),
                option.into(),
                field("target").into(),
                confirm.into(),
            ];
            if let Some(icon) = body.get("icon") {
                args.extend([
                    "--icon".into(),
                    icon.as_str().ok_or("Choose an icon.")?.into(),
                ]);
            }
            let assignment = parse_set(&args)?;
            if body["newPage"] == true
                && bytes.is_some()
                && load(path)?
                    .pages
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(field("page").trim()))
            {
                return Err("Choose a different name for this page.".into());
            }
            assign(path, assignment)?;
        }
        _ => return Err("Choose a Deck action available for this layout.".into()),
    }
    Ok(serde_json::json!({"said": "Layout saved on this computer."}))
}

fn list(arguments: &[String], json: bool) -> Result<(), String> {
    let home = parse_home_only(arguments)?;
    let path = config_path(home)?;
    if !path.exists() {
        return Err(format!(
            "no deck.toml at {}; run kobo deck set to assign pads",
            path.display()
        ));
    }
    let layout = load(&path)?;
    if json {
        println!("{}", layout.to_json());
        return Ok(());
    }
    if layout.pages.is_empty() {
        println!("No pages assigned.");
        return Ok(());
    }
    for page in &layout.pages {
        println!("{}", page.name);
        for (index, key) in page.keys.iter().enumerate() {
            let confirm = if key.confirm { "  confirm" } else { "" };
            println!(
                "  {:<2}  {:<16}  {:<40}  {:<12}  {}{confirm}",
                index + 1,
                key.label,
                key.detail,
                key.icon,
                key.run
            );
        }
    }
    Ok(())
}

/// Reader snapshots contain opaque action IDs. Only the local editor may
/// read the actual commands. An unconfigured deck opens as an empty editor.
fn editor(layout: &Layout) -> serde_json::Value {
    serde_json::json!({"pages": layout.pages.iter().map(|page| {
        serde_json::json!({"name": page.name, "keys": page.keys.iter().map(|key| {
            serde_json::json!({"label":key.label, "detail":key.detail,"icon":key.icon, "run":key.run, "confirm":key.confirm})
        }).collect::<Vec<_>>()})
    }).collect::<Vec<_>>()})
}

fn show(arguments: &[String]) -> Result<(), String> {
    if let [flag, rest @ ..] = arguments {
        if flag == "--editor" {
            let path = config_path(parse_home_only(rest)?)?;
            let layout = if path.try_exists().map_err(|e| e.to_string())? {
                load(&path)?
            } else {
                Layout::default()
            };
            crate::console::Console::print_json("deck show", &editor(&layout));
            return Ok(());
        }
    }
    let mut json = false;
    let mut home = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--json" => {
                json = true;
                index += 1;
            }
            "--home" => {
                home = arguments.get(index + 1).map(String::as_str);
                index += 2;
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    list(&home_args(home), json)
}

fn push(arguments: &[String]) -> Result<(), String> {
    let (destination, home) = parse_push(arguments)?;
    let path = config_path(home)?;
    if !path.exists() {
        return Err(format!(
            "no deck.toml at {}; run kobo deck set first",
            path.display()
        ));
    }
    let layout = load(&path)?;
    if layout.pages.is_empty() || layout.pages.iter().any(|page| page.keys.is_empty()) {
        return Err("assign at least one pad before pushing a layout".to_owned());
    }
    let snapshot = layout.to_json();
    match destination {
        Destination::Simulator => {
            write_store(&sim_root(), LOCAL_PAIRING.as_bytes(), snapshot.as_bytes())?;
            println!(
                "Staged {} pad(s) in the simulator. Existing pairing is kept; an unpaired simulator opens a static preview.",
                layout.pad_count()
            );
            Ok(())
        }
        Destination::Device(host) => transfer(host, &snapshot, layout.pad_count()),
        Destination::File(output) => {
            write_atomic(Path::new(output), snapshot.as_bytes())?;
            println!(
                "Wrote {} pad(s) to {output} ({} bytes).",
                layout.pad_count(),
                snapshot.len()
            );
            Ok(())
        }
    }
}

struct Assignment<'a> {
    pad: usize,
    page: Option<String>,
    icon: Option<String>,
    label: String,
    detail: String,
    run: String,
    confirm: Option<bool>,
    home: Option<&'a str>,
}

fn confirmation_flag(previous: Option<bool>, flag: &str) -> Result<bool, String> {
    if previous.is_some() {
        Err("Choose --confirm or --no-confirm once.".to_owned())
    } else {
        Ok(flag == "--confirm")
    }
}

fn assignment_command(
    run: Option<String>,
    url: Option<String>,
    launch: Option<String>,
) -> Result<(String, String, String), String> {
    let kinds = [run.is_some(), url.is_some(), launch.is_some()]
        .into_iter()
        .filter(|set| *set)
        .count();
    if kinds != 1 {
        return Err(USAGE.to_owned());
    }
    Ok(if let Some(command) = run {
        ("Run".to_owned(), String::new(), command)
    } else if let Some(target) = url {
        if !target.starts_with("https://") && !target.starts_with("http://") {
            return Err("--url must start with http:// or https://".to_owned());
        }
        (
            url_label(&target),
            url_detail(&target),
            open_url_command(&target),
        )
    } else {
        let app = launch.expect("launch");
        (
            title_case(&app, MAX_LABEL),
            format!("launch {app}"),
            launch_command(&app),
        )
    })
}

fn parse_set(arguments: &[String]) -> Result<Assignment<'_>, String> {
    let Some(pad) = arguments.first() else {
        return Err(USAGE.to_owned());
    };
    let pad = pad
        .parse::<usize>()
        .ok()
        .filter(|pad| (1..=MAX_KEYS).contains(pad))
        .ok_or_else(|| format!("pad must be 1 through {MAX_KEYS}"))?;
    let mut page = None;
    let mut label = None;
    let mut icon = None;
    let mut detail = None;
    let mut run = None;
    let mut url = None;
    let mut launch = None;
    let mut confirm = None;
    let mut home = None;
    let mut index = 1;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--page" => {
                page = Some(owned_flag(arguments, index, "--page")?);
                index += 2;
            }
            "--label" => {
                label = Some(owned_flag(arguments, index, "--label")?);
                index += 2;
            }
            "--icon" => {
                let name = owned_flag(arguments, index, "--icon")?;
                validate_icon(&name)?;
                icon = Some(name);
                index += 2;
            }
            "--detail" => {
                detail = Some(owned_flag(arguments, index, "--detail")?);
                index += 2;
            }
            "--run" => {
                run = Some(owned_flag(arguments, index, "--run")?);
                index += 2;
            }
            "--url" => {
                url = Some(owned_flag(arguments, index, "--url")?);
                index += 2;
            }
            "--launch" => {
                launch = Some(owned_flag(arguments, index, "--launch")?);
                index += 2;
            }
            "--confirm" | "--no-confirm" => {
                confirm = Some(confirmation_flag(confirm, &arguments[index])?);
                index += 1;
            }
            "--home" => {
                home = arguments.get(index + 1).map(String::as_str);
                index += 2;
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    let (default_label, default_detail, command) = assignment_command(run, url, launch)?;
    let label = label.unwrap_or(default_label);
    let detail = detail.unwrap_or(default_detail);
    validate_label(&label)?;
    validate_detail(&detail)?;
    if command.trim().is_empty() {
        return Err("the assigned command is empty".to_owned());
    }
    if let Some(name) = &page {
        validate_page_name(name)?;
    }
    Ok(Assignment {
        pad,
        page,
        label,
        detail,
        icon,
        run: command,
        confirm,
        home,
    })
}

fn parse_push(arguments: &[String]) -> Result<(Destination<'_>, Option<&str>), String> {
    let mut host = None;
    let mut sim = false;
    let mut output = None;
    let mut home = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            flag if super::is_device_flag(flag) => {
                host = arguments.get(index + 1).map(String::as_str);
                index += 2;
            }
            "--sim" => {
                sim = true;
                index += 1;
            }
            "--out" => {
                output = arguments.get(index + 1).map(String::as_str);
                index += 2;
            }
            "--home" => {
                home = arguments.get(index + 1).map(String::as_str);
                index += 2;
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    let destination = match (host, sim, output) {
        (Some(host), false, None) => {
            if !super::valid_device_host(host) {
                return Err("device host contains unsupported characters".to_owned());
            }
            Destination::Device(host)
        }
        (None, true, None) => Destination::Simulator,
        (None, false, Some(path)) => Destination::File(path),
        _ => return Err(USAGE.to_owned()),
    };
    Ok((destination, home))
}

fn parse_home_only(arguments: &[String]) -> Result<Option<&str>, String> {
    match arguments {
        [] => Ok(None),
        [flag, home] if flag == "--home" => Ok(Some(home.as_str())),
        _ => Err(USAGE.to_owned()),
    }
}

fn home_args(home: Option<&str>) -> Vec<String> {
    match home {
        Some(home) => vec!["--home".into(), home.into()],
        None => Vec::new(),
    }
}

fn owned_flag(arguments: &[String], index: usize, flag: &str) -> Result<String, String> {
    // Sidekick uses cmd.exe on Windows. Keep the literal target supplied to start.
    if cfg!(windows)
        && matches!(flag, "--url" | "--launch")
        && arguments
            .get(index + 1)
            .is_some_and(|s| s.contains(['"', '%', '!']) || s.chars().any(char::is_control))
    {
        return Err("Choose an app or URL without quotes, % or ! on Windows.".into());
    }
    arguments
        .get(index + 1)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))
}

fn config_dir(home: Option<&str>) -> Result<PathBuf, String> {
    if let Some(home) = home {
        return Ok(PathBuf::from(home));
    }
    // The helper reads deck.toml from its own folder, which this variable
    // moves; the companion follows it so both look at the same file.
    if let Some(root) = env::var_os("KOBO_SIDEKICK_CONFIG_DIR") {
        return Ok(PathBuf::from(root).join("sidekick"));
    }
    let Some(user) = kobo_abi::home_directory() else {
        return Err(format!("no HOME to look in; pass --home DIR\n{USAGE}"));
    };
    Ok(user.join(".config/kobo/sidekick"))
}

fn config_path(home: Option<&str>) -> Result<PathBuf, String> {
    Ok(config_dir(home)?.join("deck.toml"))
}

fn sim_root() -> PathBuf {
    kobo_sim::simulated_state_root("deck")
}

fn page_mut<'a>(layout: &'a mut Layout, name: &str) -> Result<&'a mut Page, String> {
    if let Some(index) = layout.pages.iter().position(|page| page.name == name) {
        return Ok(&mut layout.pages[index]);
    }
    if layout.pages.len() >= MAX_PAGES {
        return Err(format!("a deck may have at most {MAX_PAGES} pages"));
    }
    layout.pages.push(Page {
        name: name.to_owned(),
        keys: Vec::new(),
    });
    Ok(layout.pages.last_mut().expect("just pushed"))
}

impl Layout {
    fn page(&self, name: &str) -> Option<&Page> {
        self.pages.iter().find(|page| page.name == name)
    }

    fn pad_count(&self) -> usize {
        self.pages.iter().map(|page| page.keys.len()).sum()
    }

    fn to_json(&self) -> String {
        let pages = self
            .pages
            .iter()
            .map(|page| {
                let keys = page
                    .keys
                    .iter()
                    .map(|key| {
                        kobo_json::ObjectBuilder::new()
                            .set("id", stable_id(&page.name, &key.label, &key.run).as_str())
                            .set("label", key.label.as_str())
                            .set("detail", key.detail.as_str())
                            .set("icon", key.icon.as_str())
                            .set("confirm", key.confirm)
                            .set("state", "idle")
                            .build()
                    })
                    .collect();
                kobo_json::ObjectBuilder::new()
                    .set("name", page.name.as_str())
                    .set("keys", kobo_json::Value::Array(keys))
                    .build()
            })
            .collect();
        kobo_json::ObjectBuilder::new()
            .set("version", "1")
            .set("pages", kobo_json::Value::Array(pages))
            .build()
            .to_json()
    }
}

fn stable_id(page: &str, label: &str, run: &str) -> String {
    let mut bytes = Vec::with_capacity(page.len() + label.len() + run.len() + 2);
    bytes.extend_from_slice(page.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(label.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(run.as_bytes());
    crate::sha256::hex_digest(&bytes)
}

fn launch_command(app: &str) -> String {
    if cfg!(windows) {
        return format!(r#"start "" "{app}""#);
    }
    let app = shell_quote(app);
    if cfg!(target_os = "macos") {
        format!("open -a {app}")
    } else {
        format!("gtk-launch {app} || {app}")
    }
}

fn open_url_command(url: &str) -> String {
    if cfg!(windows) {
        return format!(r#"start "" "{url}""#);
    }
    let url = shell_quote(url);
    if cfg!(target_os = "macos") {
        format!("open {url}")
    } else {
        format!("xdg-open {url}")
    }
}

fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return value.to_owned();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn url_label(url: &str) -> String {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url);
    let host = host.trim_start_matches("www.");
    let name = host.split('.').next().unwrap_or(host);
    title_case(name, MAX_LABEL)
}

fn url_detail(url: &str) -> String {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url);
    truncate(host, MAX_DETAIL)
}

fn title_case(value: &str, max: usize) -> String {
    let mut title = String::new();
    let mut start = true;
    for character in value.chars() {
        if start {
            for upper in character.to_uppercase() {
                title.push(upper);
            }
            start = false;
        } else {
            title.push(character);
        }
        if title.chars().count() >= max {
            break;
        }
    }
    if title.is_empty() {
        "Pad".to_owned()
    } else {
        title
    }
}

fn truncate(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn validate_page_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_PAGE_NAME {
        return Err(format!(
            "each page name must be 1 to {MAX_PAGE_NAME} characters"
        ));
    }
    Ok(())
}

fn validate_label(label: &str) -> Result<(), String> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > MAX_LABEL {
        return Err(format!("a label must be 1 to {MAX_LABEL} characters"));
    }
    Ok(())
}

fn validate_icon(icon: &str) -> Result<(), String> {
    if kobo_ui::Glyph::deck_icon(icon).is_some() {
        Ok(())
    } else {
        Err(format!(
            "Unknown icon '{icon}'. Run kobo deck icons to list available names."
        ))
    }
}

fn validate_detail(detail: &str) -> Result<(), String> {
    if detail.chars().count() > MAX_DETAIL {
        return Err(format!("detail must be at most {MAX_DETAIL} characters"));
    }
    Ok(())
}

fn load(path: &Path) -> Result<Layout, String> {
    let source = fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    parse_toml(&source).map_err(|error| format!("{}: {error}", path.display()))
}

fn parse_toml(source: &str) -> Result<Layout, String> {
    let mut pages = Vec::new();
    let mut current: Option<Page> = None;
    let mut key: Option<Key> = None;
    let mut expecting_key = false;
    for (number, raw) in source.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[page]]" {
            finish_key(&mut current, key.take())?;
            if let Some(page) = current.take() {
                pages.push(page);
            }
            current = Some(Page::default());
            expecting_key = false;
            continue;
        }
        if line == "[[page.key]]" {
            finish_key(&mut current, key.take())?;
            if current.is_none() {
                return Err(format!("key on line {} has no page", number + 1));
            }
            key = Some(Key {
                label: String::new(),
                icon: "default".into(),
                detail: String::new(),
                run: String::new(),
                confirm: false,
            });
            expecting_key = true;
            continue;
        }
        let Some((field, value)) = line.split_once('=') else {
            return Err(format!("line {} is not a field", number + 1));
        };
        let field = field.trim();
        let value = parse_toml_value(value.trim(), number + 1)?;
        if expecting_key {
            let Some(key) = key.as_mut() else {
                return Err(format!("line {} is not inside a key", number + 1));
            };
            match field {
                "label" => key.label = value,
                "detail" => key.detail = value,
                "icon" => key.icon = value,
                "run" => key.run = value,
                "confirm" => key.confirm = parse_bool(&value, number + 1)?,
                other => {
                    return Err(format!(
                        "unknown key field '{other}' on line {}",
                        number + 1
                    ))
                }
            }
        } else {
            let Some(page) = current.as_mut() else {
                return Err(format!("line {} is not inside a page", number + 1));
            };
            if field == "name" {
                page.name = value;
            } else {
                return Err(format!(
                    "unknown page field '{field}' on line {}",
                    number + 1
                ));
            }
        }
    }
    finish_key(&mut current, key.take())?;
    if let Some(page) = current.take() {
        pages.push(page);
    }
    validate_pages(&pages)?;
    Ok(Layout { pages })
}

fn validate_pages(pages: &[Page]) -> Result<(), String> {
    if !(1..=MAX_PAGES).contains(&pages.len()) {
        return Err("deck.toml needs between 1 and 32 pages".to_owned());
    }
    for page in pages {
        validate_page_name(&page.name)?;
        if !(1..=MAX_KEYS).contains(&page.keys.len()) {
            return Err(format!(
                "page '{}' needs between 1 and {MAX_KEYS} keys",
                page.name
            ));
        }
        for key in &page.keys {
            validate_label(&key.label)?;
            validate_detail(&key.detail)?;
            validate_icon(&key.icon)?;
            if key.run.trim().is_empty() {
                return Err(format!(
                    "key '{}' on page '{}' has no command",
                    key.label, page.name
                ));
            }
        }
    }
    Ok(())
}

fn finish_key(page: &mut Option<Page>, key: Option<Key>) -> Result<(), String> {
    if let Some(key) = key {
        let Some(page) = page.as_mut() else {
            return Err("a key has no page".to_owned());
        };
        page.keys.push(key);
    }
    Ok(())
}

fn parse_toml_value(value: &str, line: usize) -> Result<String, String> {
    if value == "true" || value == "false" {
        return Ok(value.to_owned());
    }
    let Some(body) = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    else {
        return Err(format!("line {line} needs a quoted string or true/false"));
    };
    let mut decoded = String::new();
    let mut characters = body.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            match characters.next() {
                Some('\\') => decoded.push('\\'),
                Some('"') => decoded.push('"'),
                Some('n') => decoded.push('\n'),
                Some(other) => {
                    decoded.push('\\');
                    decoded.push(other);
                }
                None => return Err(format!("line {line} has a dangling escape")),
            }
        } else {
            decoded.push(character);
        }
    }
    Ok(decoded)
}

fn parse_bool(value: &str, line: usize) -> Result<bool, String> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!("line {line} confirm must be true or false")),
    }
}

fn write_layout(path: &Path, layout: &Layout) -> Result<(), String> {
    let mut body = String::new();
    for page in &layout.pages {
        body.push_str("[[page]]\n");
        body.push_str("name = ");
        push_toml_string(&mut body, &page.name);
        body.push('\n');
        for key in &page.keys {
            body.push_str("\n[[page.key]]\n");
            body.push_str("label = ");
            push_toml_string(&mut body, &key.label);
            body.push_str("\ndetail = ");
            push_toml_string(&mut body, &key.detail);
            if key.icon != "default" {
                body.push_str("\nicon = ");
                push_toml_string(&mut body, &key.icon);
            }
            body.push_str("\nrun = ");
            push_toml_string(&mut body, &key.run);
            body.push_str("\nconfirm = ");
            body.push_str(if key.confirm { "true" } else { "false" });
            body.push('\n');
        }
        body.push('\n');
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    write_atomic(path, body.as_bytes())
}

fn push_toml_string(body: &mut String, value: &str) {
    body.push('"');
    for character in value.chars() {
        match character {
            '\\' => body.push_str("\\\\"),
            '"' => body.push_str("\\\""),
            '\n' => body.push_str("\\n"),
            other => body.push(other),
        }
    }
    body.push('"');
}

fn write_store(root: &Path, pairing: &[u8], snapshot: &[u8]) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|error| format!("create {}: {error}", root.display()))?;
    write_atomic(&root.join(CACHE_KEY), snapshot)?;
    #[allow(unused_mut)] // Windows has no mode bits to set.
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    match options.open(root.join(PAIRED_KEY)) {
        Ok(mut file) => file
            .write_all(pairing)
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("Initialize simulator preview: {error}"))?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("Initialize simulator preview: {error}")),
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} is not a usable path", path.display()))?;
    let temporary = path.with_file_name(format!(".{name}.writing"));
    {
        #[allow(unused_mut)] // Windows has no mode bits to set.
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("write {}: {error}", temporary.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("flush {}: {error}", temporary.display()))?;
    }
    fs::rename(&temporary, path).map_err(|error| {
        let _ignored = fs::remove_file(&temporary);
        format!("publish {}: {error}", path.display())
    })
}

fn transfer(host: &str, snapshot: &str, pads: usize) -> Result<(), String> {
    let output = remote(host, &transfer_script(snapshot, pads))?;
    print!("{}", String::from_utf8_lossy(&output.stdout));
    println!("Pairing was kept. If Deck is not paired yet, run kobo sidekick init.");
    Ok(())
}

fn transfer_script(snapshot: &str, pads: usize) -> String {
    let encoded = super::base64_encode(snapshot.as_bytes());
    format!(
        "set -eu\n\
         root='{DEVICE_ROOT}'\n\
         mkdir -p \"$root\"\n\
         chmod 700 \"$root\"\n\
         write() {{\n\
           key=\"$1\"\n\
           partial=\"$root/.$key.writing\"\n\
           base64 -d > \"$partial\"\n\
           chmod 600 \"$partial\"\n\
           mv -f \"$partial\" \"$root/$key\"\n\
         }}\n\
         write '{CACHE_KEY}' <<'KOBO_DECK_LAYOUT'\n\
         {encoded}\n\
         KOBO_DECK_LAYOUT\n\
         sync\n\
         printf 'Pushed {pads} Deck pad(s)\\n'\n"
    )
}

fn remote(host: &str, script: &str) -> Result<super::RemoteShellOutput, String> {
    let output = super::run_remote_shell(
        &format!("root@{host}"),
        script,
        super::REMOTE_COMMAND_TIMEOUT,
    )
    .map_err(super::unreachable_device)?;
    if !output.status.success() {
        return Err(format!(
            "the reader refused the Deck transfer: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::{
        command, config_path, editor, launch_command, load, open_url_command, page_mut, parse_toml,
        push_toml_string, sim_root, validate_detail, validate_label, write_store, Key, Layout,
        Preset, CACHE_KEY, LOCAL_PAIRING, PAIRED_KEY,
    };
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn home() -> PathBuf {
        // A counter as well as the clock: these tests run in parallel, and two
        // of them asking the clock in the same nanosecond got the same
        // directory, where one deleted the other's deck halfway through.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let count = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "cobalt-deck-cli-{}-{unique}-{count}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("home");
        root
    }

    fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    #[test]
    fn web_editor_preserves_icons_and_checks_the_revision_and_pad_address() {
        use serde_json::json;
        let folder = home();
        let path = folder.join("deck.toml");
        let edit = |body| super::edit_at(&path, &body);
        let read = || edit(json!({"action":"show"})).unwrap();
        let empty = read();
        assert_eq!(empty["pages"], json!([]));
        let mut data = json!({"action":"set","page":"Home","newPage":true,"pad":1,
            "kind":"url","target":"https://example.org","label":"Read","detail":"Today",
            "confirm":true,"version":empty["version"]});
        edit(data.clone()).unwrap();
        assert!(edit(data.clone()).is_err());
        let mut layout = load(&path).unwrap();
        layout.pages[0].keys[0].icon = "book".into();
        super::write_layout(&path, &layout).unwrap();
        data["version"] = read()["version"].clone();
        assert!(edit(data.clone()).is_err());
        data["newPage"] = false.into();
        data["pad"] = 3.into();
        assert!(edit(data.clone()).is_err());
        data["pad"] = 1.into();
        data["kind"] = "run".into();
        data["target"] = "secret command".into();
        edit(data).unwrap();
        let layout = load(&path).unwrap();
        assert_eq!(layout.pages[0].keys[0].icon, "book");
        assert_eq!(read()["pages"][0]["keys"][0]["run"], "secret command");
        assert!(!layout.to_json().contains("secret command"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn local_commands_never_enter_the_reader_snapshot() {
        let mut layout = Layout::default();
        let page = page_mut(&mut layout, "Home").unwrap();
        page.keys.push(Key {
            label: "Pad".into(),
            icon: "default".into(),
            detail: String::new(),
            run: "private_command".into(),
            confirm: true,
        });
        assert_eq!(
            editor(&layout)["pages"][0]["keys"][0]["run"],
            "private_command"
        );
        assert!(!layout.to_json().contains("private_command"));
    }

    #[test]
    fn preset_pages_and_icon_edits_preserve_existing_keys() {
        let root = home();
        let owner = root.display().to_string();
        let path = config_path(Some(&owner)).unwrap();
        let run = |args_in: &[&str]| {
            let mut options = args(args_in);
            options.extend(args(&["--home", &owner]));
            command(&options)
        };
        run(&["set", "1", "--launch", "Notes", "--icon", "note"]).unwrap();
        run(&["set", "1", "--launch", "Notes"]).unwrap();
        for preset in ["media", "focus", "apps", "build"] {
            run(&["add-page", "--preset", preset]).unwrap();
        }
        let saved = load(&path).unwrap();
        assert_eq!(saved.pages.len(), 5);
        assert_eq!(saved.pages[0].keys[0].icon, "note");
        assert_eq!(saved.pages[1].keys[0].icon, "play");
        assert!(saved.to_json().contains(r#""icon":"play""#));
        assert!(run(&["add-page", "--preset", "media"]).is_err());
        assert!(run(&["set", "1", "--launch", "Notes", "--icon", "unknown"]).is_err());
        assert_eq!(saved, load(&path).unwrap());
        run(&["set", "1", "--launch", "Notes", "--icon", "default"]).unwrap();
        assert_eq!(load(&path).unwrap().pages[0].keys[0].icon, "default");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn help_succeeds() {
        command(&["--help".into()]).expect("deck help");
    }

    #[test]
    fn assignment_round_trips_into_the_json_layout_the_app_decodes() {
        let root = home();
        let home = root.display().to_string();
        command(&args(&["set", "1", "--launch", "todo", "--home", &home])).expect("pad 1");
        command(&args(&[
            "set",
            "2",
            "--url",
            "https://example.com",
            "--home",
            &home,
        ]))
        .expect("pad 2");
        let layout = load(&config_path(Some(&home)).expect("path")).expect("load");
        assert_eq!(layout.pages.len(), 1);
        assert_eq!(layout.pages[0].name, "Home");
        assert_eq!(layout.pages[0].keys[0].label, "Todo");
        assert_eq!(layout.pages[0].keys[0].detail, "launch todo");
        assert_eq!(layout.pages[0].keys[0].run, launch_command("todo"));
        assert_eq!(layout.pages[0].keys[1].label, "Example");
        assert_eq!(layout.pages[0].keys[1].detail, "example.com");
        assert_eq!(
            layout.pages[0].keys[1].run,
            open_url_command("https://example.com")
        );
        let json = layout.to_json();
        assert!(json.contains("\"label\":\"Todo\""), "{json}");
        assert!(json.contains("\"detail\":\"launch todo\""), "{json}");
        assert!(json.contains("\"label\":\"Example\""), "{json}");
        assert!(json.contains("\"detail\":\"example.com\""), "{json}");
        let decoded = kobo_json::parse(&json).expect("json");
        let pages = decoded.get("pages").and_then(|value| value.as_array());
        assert_eq!(pages.map(<[_]>::len), Some(1));
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn a_preset_writes_a_deck_that_does_something_on_the_first_press() {
        // The alternative to this is twenty minutes of `kobo deck set` before
        // a new deck does anything at all, which is how a deck ends up with
        // one key on it forever.
        let root = home();
        let owner = root.display().to_string();
        command(&args(&["init", "--preset", "build", "--home", &owner])).expect("preset");
        let layout = load(&config_path(Some(&owner)).expect("path")).expect("load");
        assert_eq!(layout.pages.len(), 1);
        assert_eq!(layout.pages[0].name, "Build");
        assert!(layout.pages[0].keys.len() >= 5);
        assert!(
            layout.pages[0].keys.iter().any(|key| key.confirm),
            "a preset with a deploy on it should ask before running it"
        );
        // And it refuses to write over a deck somebody has already made.
        let second = command(&args(&["init", "--preset", "home", "--home", &owner]));
        assert!(second.is_err(), "a preset wrote over an existing deck");
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn build_pads_run_in_the_project_folder_rather_than_the_home_folder() {
        let layout = Preset::Build.layout(Path::new("/work/my app"), false);
        for key in &layout.pages[0].keys {
            assert!(
                key.run.starts_with(if cfg!(windows) {
                    "cd /d \"/work/my app\" && "
                } else {
                    "cd '/work/my app' && "
                }),
                "{} runs from home: {}",
                key.label,
                key.run
            );
        }
    }

    #[test]
    fn home_pads_are_commands_each_kind_of_computer_actually_has() {
        let mac = Preset::Home.layout(Path::new("/"), true);
        let linux = Preset::Home.layout(Path::new("/"), false);
        let runs = |layout: &Layout| {
            layout.pages[0]
                .keys
                .iter()
                .map(|key| key.run.clone())
                .collect::<Vec<_>>()
        };
        for run in runs(&mac) {
            for linux_only in ["playerctl", "loginctl", "pactl", "notify-send"] {
                assert!(
                    !run.contains(linux_only),
                    "macOS pad uses {linux_only}: {run}"
                );
            }
        }
        for layout in [&mac, &linux] {
            for key in &layout.pages[0].keys {
                validate_label(&key.label).expect("label fits the pad");
                validate_detail(&key.detail).expect("detail fits the pad");
                assert!(!key.run.starts_with("lights") && !key.run.starts_with("timer "));
            }
            // The round trip through deck.toml keeps quoting intact.
            let mut body = String::new();
            for key in &layout.pages[0].keys {
                body.push_str("[[page]]\nname = \"Home\"\n[[page.key]]\nlabel = ");
                push_toml_string(&mut body, &key.label);
                body.push_str("\nrun = ");
                push_toml_string(&mut body, &key.run);
                body.push('\n');
                let parsed = parse_toml(&body).expect("parses");
                assert_eq!(parsed.pages.last().unwrap().keys[0].run, key.run);
                body.clear();
            }
        }
    }

    #[test]
    fn the_computer_can_assign_every_pad_the_reader_can_see() {
        // Fifteen places are drawn on the panel. The companion allowed twelve
        // for a while, so three of them could never be filled and nothing
        // said so.
        let root = home();
        let owner = root.display().to_string();
        for pad in 1..=15 {
            let pad = pad.to_string();
            command(&args(&[
                "set", &pad, "--run", "true", "--label", "Key", "--home", &owner,
            ]))
            .unwrap_or_else(|error| panic!("pad {pad}: {error}"));
        }
        let layout = load(&config_path(Some(&owner)).expect("path")).expect("load");
        assert_eq!(layout.pad_count(), 15);
        let past = command(&args(&[
            "set", "16", "--run", "true", "--label", "Key", "--home", &owner,
        ]));
        assert!(past.is_err(), "a sixteenth pad has nowhere to be drawn");
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn layout_updates_preserve_real_pairing_and_do_not_pair_new_readers() {
        let root = home();
        let pairing = b"192.0.2.10:9331|fixture-pairing";
        fs::write(root.join(PAIRED_KEY), pairing).unwrap();
        write_store(&root, LOCAL_PAIRING.as_bytes(), b"{\"pages\":[]}").unwrap();
        assert_eq!(fs::read(root.join(PAIRED_KEY)).unwrap(), pairing);
        let snapshot = "{\"pages\":[]}";
        let script =
            super::transfer_script(snapshot, 0).replace(super::DEVICE_ROOT, root.to_str().unwrap());
        let result = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        assert_eq!(fs::read(root.join(PAIRED_KEY)).unwrap(), pairing);
        assert_eq!(fs::read_to_string(root.join(CACHE_KEY)).unwrap(), snapshot);
        fs::remove_file(root.join(PAIRED_KEY)).unwrap();
        assert!(std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .output()
            .unwrap()
            .status
            .success());
        assert!(!root.join(PAIRED_KEY).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn push_sim_seeds_the_store_the_app_opens_from() {
        let root = home();
        let home = root.display().to_string();
        command(&args(&[
            "set", "1", "--run", "true", "--label", "Test", "--home", &home,
        ]))
        .expect("set");
        let store = root.join("sim-store");
        let layout = load(&config_path(Some(&home)).expect("path")).expect("load");
        write_store(
            &store,
            LOCAL_PAIRING.as_bytes(),
            layout.to_json().as_bytes(),
        )
        .expect("store");
        assert_eq!(
            fs::read_to_string(store.join(PAIRED_KEY)).expect("paired"),
            LOCAL_PAIRING
        );
        let cached = fs::read_to_string(store.join(CACHE_KEY)).expect("cache");
        assert!(cached.contains("\"label\":\"Test\""), "{cached}");
        assert_eq!(
            sim_root().file_name().and_then(|name| name.to_str()),
            Some("deck")
        );
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn imported_configuration_obeys_the_same_fifteen_pad_limit() {
        let mut config = "[[page]]\nname = \"Full page\"\n".to_owned();
        for pad in 1..=15 {
            let _ = writeln!(
                config,
                "[[page.key]]\nlabel = \"Pad {pad}\"\nrun = \"true\""
            );
        }
        assert_eq!(parse_toml(&config).unwrap().pad_count(), 15);
        config.push_str("[[page.key]]\nlabel = \"Pad 16\"\nrun = \"true\"\n");
        assert!(parse_toml(&config).unwrap_err().contains("1 and 15"));
    }

    #[test]
    fn editing_a_pad_preserves_confirmation_until_explicitly_changed() {
        let root = home();
        let owner = root.to_str().unwrap();
        let set = |flag: Option<&str>| {
            let mut arguments = args(&[
                "set", "1", "--run", "true", "--label", "Sample", "--home", owner,
            ]);
            if let Some(flag) = flag {
                arguments.push(flag.into());
            }
            command(&arguments)
        };
        set(Some("--confirm")).unwrap();
        set(None).unwrap();
        let path = config_path(Some(owner)).unwrap();
        assert!(load(&path).unwrap().pages[0].keys[0].confirm);
        let previous = fs::read(&path).unwrap();
        assert!(command(&args(&[
            "set",
            "1",
            "--run",
            "true",
            "--home",
            owner,
            "--confirm",
            "--no-confirm"
        ]))
        .is_err());
        assert_eq!(fs::read(&path).unwrap(), previous);
        set(Some("--no-confirm")).unwrap();
        assert!(!load(&path).unwrap().pages[0].keys[0].confirm);
        set(None).unwrap();
        assert!(!load(&path).unwrap().pages[0].keys[0].confirm);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parser_accepts_the_file_set_writes() {
        let source = "[[page]]\nname = \"Build\"\n\n[[page.key]]\nlabel = \"Test\"\ndetail = \"cargo test\"\nrun = \"cargo test\"\nconfirm = true\n";
        let layout = parse_toml(source).expect("parse");
        assert!(layout.pages[0].keys[0].confirm);
        assert_eq!(layout.pages[0].keys[0].run, "cargo test");
    }
}
