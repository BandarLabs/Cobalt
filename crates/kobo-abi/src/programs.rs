//! Finding Node.js and a Chromium browser on the owner's computer.
//!
//! Browse on the reader asks the Sidekick helper on the owner's computer to
//! render pages it cannot run itself, and the helper hands each page to Node,
//! which drives a Chromium browser. The helper is usually started from the
//! Mac app, and an app opened from the Dock is given the system's short PATH,
//! not the one a terminal builds from Homebrew, nvm or Volta. So asking for
//! `node` by name found nothing, and every render failed on a computer where
//! `node` worked in Terminal. The places those installers use are looked in
//! here instead, by the helper that runs Node and by the companion that tells
//! the owner whether it will work, so the two never disagree.
//!
//! The browser is looked for the same way. Any Chromium-based browser speaks
//! the pipe the renderer drives, so Edge and Brave serve as well as Chrome.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// Where to look: what the owner chose, PATH, the home folder, and the
/// system's own folders. Tests point every one of these at a temporary folder.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// A program named outright, by `KOBO_NODE` or `KOBO_CHROMIUM`.
    pub chosen: Option<PathBuf>,
    /// The PATH this process was given.
    pub path: Option<OsString>,
    /// The owner's home folder.
    pub home: Option<PathBuf>,
    /// Fixed places installers put the program on this system.
    pub system: Vec<PathBuf>,
    /// Version managers outside the home folder, as Windows keeps them: a
    /// folder of versions, and where the program is inside each.
    pub managers: Vec<(PathBuf, PathBuf)>,
}

impl Places {
    /// The places for Node on this computer.
    #[must_use]
    pub fn for_node() -> Self {
        Self {
            chosen: chosen("KOBO_NODE"),
            path: std::env::var_os("PATH"),
            home: crate::home_directory(),
            system: system_node(),
            managers: windows_node_managers(),
        }
    }

    /// The places for a Chromium browser on this computer.
    #[must_use]
    pub fn for_chromium() -> Self {
        Self {
            chosen: chosen("KOBO_CHROMIUM"),
            path: None,
            home: crate::home_directory(),
            system: system_chromium(),
            managers: Vec::new(),
        }
    }
}

fn chosen(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Node on this computer, or `None` when it is not installed anywhere looked.
#[must_use]
pub fn node() -> Option<PathBuf> {
    find_node(&Places::for_node())
}

/// A Chromium browser on this computer, or `None` when none is installed
/// anywhere looked.
#[must_use]
pub fn chromium() -> Option<PathBuf> {
    find_chromium(&Places::for_chromium())
}

/// The OpenSSL executable used by Paperterm and Sidekick to mint TLS certificates.
/// On Windows Git for Windows ships it in usr/bin, which is intentionally not
/// on the default PATH of many desktop installations. Do not change the
/// process-wide PATH (that could also change which ssh and other tools run).
///
/// # Errors
/// If OpenSSL is not installed in a searched location.
pub fn openssl_command() -> Result<std::process::Command, String> {
    let places = Places {
        chosen: chosen("KOBO_OPENSSL"),
        path: std::env::var_os("PATH"),
        system: system_openssl(),
        ..Places::default()
    };
    let executable = find_openssl(&places).ok_or_else(|| {
        "OpenSSL was not found. Install OpenSSL (on Windows, Git for Windows includes it), or set KOBO_OPENSSL to the absolute path of openssl.".to_owned()
    })?;
    let command = std::process::Command::new(executable);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt as _;
        let mut command = command;
        // Certificate creation captures stdout/stderr; no console is needed.
        command.creation_flags(0x0800_0000);
        command
    };
    Ok(command)
}

fn openssl_name() -> &'static str {
    if cfg!(windows) {
        "openssl.exe"
    } else {
        "openssl"
    }
}

/// A selected executable, an absolute PATH entry, or a known installation.
#[must_use]
pub fn find_openssl(places: &Places) -> Option<PathBuf> {
    let on_path = places
        .path
        .as_ref()
        .map(|path| std::env::split_paths(path).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(openssl_name()));
    places
        .chosen
        .iter()
        .cloned()
        .chain(on_path)
        .chain(places.system.iter().cloned())
        .find(|candidate| candidate.is_absolute() && runnable(candidate))
}

fn windows_openssl_candidates(
    program_roots: &[PathBuf],
    local_app_data: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for root in program_roots {
        for relative in [
            "Git/usr/bin/openssl.exe",
            "OpenSSL-Win64/bin/openssl.exe",
            "OpenSSL-Win32/bin/openssl.exe",
        ] {
            candidates.push(root.join(relative));
        }
    }
    if let Some(local) = local_app_data {
        candidates.push(local.join("Programs/Git/usr/bin/openssl.exe"));
    }
    candidates
}

fn system_openssl() -> Vec<PathBuf> {
    if cfg!(windows) {
        windows_openssl_candidates(&program_files(), windows_folder("LOCALAPPDATA").as_deref())
    } else {
        [
            "/opt/homebrew/opt/openssl@3/bin/openssl",
            "/usr/local/opt/openssl@3/bin/openssl",
            "/usr/local/bin/openssl",
            "/usr/bin/openssl",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    }
}

/// The file Node is installed as.
fn node_name() -> &'static str {
    if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }
}

/// Node in `places`: the one chosen, then PATH, then the system's folders,
/// then the version managers' folders in the home folder, the newest
/// version of each.
#[must_use]
pub fn find_node(places: &Places) -> Option<PathBuf> {
    let on_path = places
        .path
        .as_ref()
        .map(|path| std::env::split_paths(path).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|directory| directory.join(node_name()));
    let mut candidates: Vec<PathBuf> = places.chosen.iter().cloned().chain(on_path).collect();
    candidates.extend(places.system.iter().cloned());
    if let Some(home) = &places.home {
        candidates.push(home.join(".volta/bin").join(node_name()));
        // Each version manager keeps one folder per version, and the
        // newest is the one a terminal would most likely have chosen.
        for (versions, inside) in [
            (".nvm/versions/node", "bin"),
            (".local/share/fnm/node-versions", "installation/bin"),
            (
                "Library/Application Support/fnm/node-versions",
                "installation/bin",
            ),
            (".fnm/node-versions", "installation/bin"),
            (".local/share/mise/installs/node", "bin"),
            (".asdf/installs/nodejs", "bin"),
            (".nodenv/versions", "bin"),
        ] {
            if let Some(found) = newest(&home.join(versions), &Path::new(inside).join(node_name()))
            {
                candidates.push(found);
            }
        }
        candidates.push(home.join("n/bin").join(node_name()));
    }
    for (versions, inside) in &places.managers {
        candidates.extend(newest(versions, inside));
    }
    candidates.into_iter().find(|candidate| runnable(candidate))
}

/// A Chromium browser in `places`: the one chosen, then the system's
/// folders, then the owner's own Applications folder, then browsers
/// installed for the owner alone as Flatpaks.
#[must_use]
pub fn find_chromium(places: &Places) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = places.chosen.iter().cloned().collect();
    candidates.extend(places.system.iter().cloned());
    if let Some(home) = &places.home {
        candidates.extend(
            MAC_BROWSERS
                .iter()
                .map(|inside| home.join("Applications").join(inside)),
        );
        candidates.extend(
            FLATPAK_BROWSERS
                .iter()
                .map(|name| home.join(".local/share/flatpak/exports/bin").join(name)),
        );
    }
    candidates.into_iter().find(|candidate| runnable(candidate))
}

/// The browsers a Mac may have, inside an Applications folder.
pub const MAC_BROWSERS: [&str; 4] = [
    "Google Chrome.app/Contents/MacOS/Google Chrome",
    "Chromium.app/Contents/MacOS/Chromium",
    "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "Brave Browser.app/Contents/MacOS/Brave Browser",
];

/// The browsers Flathub carries, by the names Flatpak exports them as. Last
/// on Linux, after every browser installed the usual way: a Flatpak runs in
/// a sandbox the renderer has not been tried in.
pub const FLATPAK_BROWSERS: [&str; 4] = [
    "com.google.Chrome",
    "org.chromium.Chromium",
    "com.microsoft.Edge",
    "com.brave.Browser",
];

/// Where Homebrew and the system put Node.
fn system_node() -> Vec<PathBuf> {
    if cfg!(windows) {
        // The Node installer, and Volta's shims for the owner alone.
        let mut found: Vec<PathBuf> = program_files()
            .into_iter()
            .map(|root| root.join("nodejs").join("node.exe"))
            .collect();
        found.extend(
            windows_folder("LOCALAPPDATA")
                .map(|root| root.join("Volta").join("bin").join("node.exe")),
        );
        found
    } else {
        [
            "/opt/homebrew/bin/node",
            "/usr/local/bin/node",
            "/usr/bin/node",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    }
}

/// Where browsers are installed for everyone on this computer.
fn system_chromium() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        MAC_BROWSERS
            .iter()
            .map(|inside| Path::new("/Applications").join(inside))
            .collect()
    } else if cfg!(windows) {
        let mut roots = program_files();
        roots.extend(std::env::var_os("LOCALAPPDATA").map(PathBuf::from));
        roots
            .iter()
            .flat_map(|root| {
                [
                    "Google/Chrome/Application/chrome.exe",
                    "Microsoft/Edge/Application/msedge.exe",
                    "BraveSoftware/Brave-Browser/Application/brave.exe",
                ]
                .map(|inside| root.join(inside))
            })
            .collect()
    } else {
        [
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/microsoft-edge",
            "/usr/bin/brave-browser",
            "/opt/google/chrome/chrome",
            "/snap/bin/chromium",
        ]
        .into_iter()
        .map(PathBuf::from)
        .chain(
            FLATPAK_BROWSERS
                .iter()
                .map(|name| Path::new("/var/lib/flatpak/exports/bin").join(name)),
        )
        .collect()
    }
}

/// The version managers Windows keeps outside the home folder: nvm for
/// Windows, one folder per version with node.exe in it, and fnm.
fn windows_node_managers() -> Vec<(PathBuf, PathBuf)> {
    if !cfg!(windows) {
        return Vec::new();
    }
    windows_folder("APPDATA")
        .map(|roaming| {
            vec![
                (roaming.join("nvm"), PathBuf::from("node.exe")),
                (
                    roaming.join("fnm").join("node-versions"),
                    Path::new("installation").join("node.exe"),
                ),
            ]
        })
        .unwrap_or_default()
}

/// A folder Windows names in the environment, when it is set.
fn windows_folder(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Both Program Files folders, which Windows names in the environment.
fn program_files() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// `inside` under the newest version folder in `versions` that has it.
///
/// Versions are compared by their numbers, so v20.11.1 is newer than v9.0.0
/// even though it sorts before it as text.
fn newest(versions: &Path, inside: &Path) -> Option<PathBuf> {
    fs::read_dir(versions)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let program = entry.path().join(inside);
            runnable(&program).then(|| (version(&entry.file_name().to_string_lossy()), program))
        })
        .max_by(|one, other| one.0.cmp(&other.0))
        .map(|(_, program)| program)
}

/// A version folder's name as numbers: "v20.11.1" or "node-v20.11.1" is
/// [20, 11, 1]. A name with no numbers sorts below every version.
fn version(name: &str) -> Vec<u64> {
    name.trim_start_matches(|character: char| !character.is_ascii_digit())
        .split('.')
        .map_while(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .collect()
}

/// Whether `path` is a program this computer could start.
fn runnable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "kobo-programs-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        fs::create_dir_all(&directory).expect("scratch folder");
        directory
    }

    /// Writes a program a computer could start at `path`.
    fn program(path: &Path) -> PathBuf {
        fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
        fs::write(path, b"#!/bin/sh\n").expect("program");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("mode");
        }
        path.to_path_buf()
    }

    #[test]
    fn openssl_is_found_in_git_even_when_desktop_path_does_not_name_it() {
        let root = scratch("git-openssl");
        let programs = root.join("Program Files");
        let local = root.join("Local");
        let installed = program(&programs.join("Git/usr/bin/openssl.exe"));
        let places = Places {
            path: Some(std::env::join_paths([root.join("empty")]).expect("a PATH")),
            system: windows_openssl_candidates(&[programs], Some(&local)),
            ..Places::default()
        };
        assert_eq!(find_openssl(&places), Some(installed));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn openssl_prefers_the_owner_choice_then_path_and_rejects_missing_programs() {
        let root = scratch("openssl-choice");
        let chosen = program(&root.join("chosen").join(openssl_name()));
        let on_path = program(&root.join("path").join(openssl_name()));
        let system = program(&root.join("system").join(openssl_name()));
        let mut places = Places {
            chosen: Some(chosen.clone()),
            path: Some(std::env::join_paths([root.join("path")]).expect("a PATH")),
            system: vec![system.clone()],
            ..Places::default()
        };
        assert_eq!(find_openssl(&places), Some(chosen));
        places.chosen = None;
        assert_eq!(find_openssl(&places), Some(on_path));
        places.path = None;
        assert_eq!(find_openssl(&places), Some(system));
        places.system.clear();
        assert_eq!(find_openssl(&places), None);
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn a_helper_started_from_the_dock_still_finds_node_installed_by_homebrew() {
        let root = scratch("homebrew");
        let homebrew = program(&root.join("opt/homebrew/bin").join(node_name()));
        // The short PATH an app is given, which has no node in it.
        let short = [root.join("usr/bin"), root.join("bin")];
        for directory in &short {
            fs::create_dir_all(directory).expect("folder");
        }
        let places = Places {
            path: Some(std::env::join_paths(&short).expect("a PATH")),
            home: Some(root.join("home")),
            system: vec![
                root.join("usr/local/bin").join(node_name()),
                homebrew.clone(),
            ],
            ..Places::default()
        };
        assert_eq!(find_node(&places), Some(homebrew));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn the_newest_node_a_version_manager_installed_is_chosen() {
        let root = scratch("nvm");
        let home = root.join("home");
        let versions = home.join(".nvm/versions/node");
        program(&versions.join("v9.11.2/bin").join(node_name()));
        let newest = program(&versions.join("v20.11.1/bin").join(node_name()));
        program(&versions.join("v18.19.0/bin").join(node_name()));
        fs::create_dir_all(versions.join("v22.0.0")).expect("a version with no node");
        let places = Places {
            home: Some(home),
            ..Places::default()
        };
        assert_eq!(find_node(&places), Some(newest));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn node_the_owner_named_or_put_on_path_comes_before_any_other() {
        let root = scratch("chosen");
        let chosen = program(&root.join("chosen").join(node_name()));
        let on_path = program(&root.join("path").join(node_name()));
        let system = program(&root.join("system").join(node_name()));
        let places = Places {
            chosen: Some(chosen.clone()),
            path: Some(std::env::join_paths([root.join("path")]).expect("a PATH")),
            home: None,
            system: vec![system],
            managers: Vec::new(),
        };
        assert_eq!(find_node(&places), Some(chosen));
        let unnamed = Places {
            chosen: Some(root.join("gone").join(node_name())),
            ..places
        };
        assert_eq!(find_node(&unnamed), Some(on_path));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn a_computer_with_no_node_anywhere_says_so() {
        let root = scratch("none");
        let places = Places {
            path: Some(std::env::join_paths([root.join("empty")]).expect("a PATH")),
            home: Some(root.join("home")),
            system: vec![root.join("missing").join(node_name())],
            ..Places::default()
        };
        assert_eq!(find_node(&places), None);
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn a_browser_in_the_owners_own_applications_folder_is_found() {
        let root = scratch("browser");
        let home = root.join("home");
        let brave = program(&home.join("Applications").join(MAC_BROWSERS[3]));
        let places = Places {
            home: Some(home),
            system: vec![root.join("Applications").join(MAC_BROWSERS[0])],
            ..Places::default()
        };
        assert_eq!(find_chromium(&places), Some(brave));
        let chrome = program(&root.join("Applications").join(MAC_BROWSERS[0]));
        assert_eq!(find_chromium(&places), Some(chrome));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn node_from_nvm_for_windows_is_found_in_its_own_folder_of_versions() {
        let root = scratch("nvm-windows");
        let roaming = root.join("AppData/Roaming/nvm");
        program(&roaming.join("v18.20.0").join(node_name()));
        let newest = program(&roaming.join("v20.11.1").join(node_name()));
        let places = Places {
            managers: vec![(roaming, PathBuf::from(node_name()))],
            ..Places::default()
        };
        assert_eq!(find_node(&places), Some(newest));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn a_browser_installed_as_a_flatpak_for_the_owner_alone_is_found_last() {
        let root = scratch("flatpak");
        let home = root.join("home");
        let flatpak = program(
            &home
                .join(".local/share/flatpak/exports/bin")
                .join(FLATPAK_BROWSERS[1]),
        );
        let places = Places {
            home: Some(home),
            system: vec![root.join("usr/bin/chromium")],
            ..Places::default()
        };
        assert_eq!(find_chromium(&places), Some(flatpak));
        let usual = program(&root.join("usr/bin/chromium"));
        assert_eq!(find_chromium(&places), Some(usual));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn version_folders_compare_by_their_numbers() {
        assert_eq!(version("v20.11.1"), vec![20, 11, 1]);
        assert_eq!(version("node-v18.0.0"), vec![18, 0, 0]);
        assert_eq!(version("22.3.0-nightly"), vec![22, 3, 0]);
        assert!(version("v20.11.1") > version("v9.0.0"));
        assert!(version("system").is_empty());
    }
}
