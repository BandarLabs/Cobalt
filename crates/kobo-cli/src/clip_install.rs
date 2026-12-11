//! `kobo clip install` and `uninstall`: Send to Kobo in a browser's toolbar
//! and right-click menu.
//!
//! A browser extension cannot run `kobo` by itself. It can only talk to a
//! program the browser was told about, through a small manifest in a place
//! each browser looks, which names the program and the one extension
//! allowed to start it. So install writes that manifest for each browser,
//! a launcher that runs `kobo clip native-host`, and a copy of the extension
//! the owner loads once. Safari takes extensions only inside a signed Mac
//! app, so it gets a Quick Action in the Services menu instead.
//!
//! Where each browser looks and what goes in the manifest are plain
//! functions of the browser and the platform, so they are tested on every
//! platform rather than only the one the tests run on.

use super::clip_delivery as delivery;
use std::fs;
use std::path::{Path, PathBuf};

/// The name browsers know the host by.
pub const HOST_NAME: &str = "io.github.bandarlabs.cobalt_clip";

/// The extension's Chromium ID, fixed by the public key in its manifest.
pub const CHROMIUM_ID: &str = "oddgeegniblkiahbnpjbgjoafeanokgi";

/// The extension's Firefox ID, from its manifest.
pub const FIREFOX_ID: &str = "send-to-kobo@cobalt.bandarlabs.github.io";

/// The keys the extension suggests for its toolbar button, from its
/// manifest. Named in what install prints, because a shortcut nobody was
/// told about is one nobody uses.
pub const SHORTCUT: &str = "Alt+Shift+K";

/// The extension as it is copied out, file by file. Built into this binary,
/// so an installed `kobo` needs no source tree beside it.
const EXTENSION: &[(&str, &[u8])] = &[
    (
        "manifest.json",
        include_bytes!("../../../extensions/clip/manifest.json"),
    ),
    (
        "background.js",
        include_bytes!("../../../extensions/clip/background.js"),
    ),
    (
        "icons/icon-16.png",
        include_bytes!("../../../extensions/clip/icons/icon-16.png"),
    ),
    (
        "icons/icon-32.png",
        include_bytes!("../../../extensions/clip/icons/icon-32.png"),
    ),
    (
        "icons/icon-48.png",
        include_bytes!("../../../extensions/clip/icons/icon-48.png"),
    ),
    (
        "icons/icon-128.png",
        include_bytes!("../../../extensions/clip/icons/icon-128.png"),
    ),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Browser {
    Chrome,
    Edge,
    Brave,
    Chromium,
    Firefox,
    Safari,
}

impl Browser {
    pub const ALL: [Self; 6] = [
        Self::Chrome,
        Self::Edge,
        Self::Brave,
        Self::Chromium,
        Self::Firefox,
        Self::Safari,
    ];

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|browser| browser.id() == name.to_ascii_lowercase())
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
            Self::Brave => "brave",
            Self::Chromium => "chromium",
            Self::Firefox => "firefox",
            Self::Safari => "safari",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
            Self::Brave => "Brave",
            Self::Chromium => "Chromium",
            Self::Firefox => "Firefox",
            Self::Safari => "Safari",
        }
    }

    const fn is_firefox(self) -> bool {
        matches!(self, Self::Firefox)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Os {
    Mac,
    Linux,
    Windows,
}

impl Os {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Where a browser learns of the host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Registration {
    /// A manifest file in a folder the browser reads, on macOS and Linux.
    File(PathBuf),
    /// On Windows, a key under `HKEY_CURRENT_USER` whose default value names
    /// a manifest file kept with the companion's own files.
    Registry { key: String, manifest: PathBuf },
}

/// Where `browser` reads the host manifest on `os`, for the person whose
/// home is `home`. `config` is the companion's own folder. Per-user places
/// only, so nothing needs an administrator. `None` for Safari, which has no
/// native messaging for an extension outside a Mac app.
pub fn registration(browser: Browser, os: Os, home: &Path, config: &Path) -> Option<Registration> {
    let file = format!("{HOST_NAME}.json");
    let folder = match (os, browser) {
        (_, Browser::Safari) => return None,
        (Os::Windows, _) => {
            let vendor = match browser {
                Browser::Chrome => r"Google\Chrome",
                Browser::Edge => r"Microsoft\Edge",
                Browser::Brave => r"BraveSoftware\Brave-Browser",
                Browser::Chromium => "Chromium",
                Browser::Firefox => "Mozilla",
                Browser::Safari => return None,
            };
            let family = if browser.is_firefox() {
                "firefox"
            } else {
                "chromium"
            };
            return Some(Registration::Registry {
                key: format!(r"HKCU\Software\{vendor}\NativeMessagingHosts\{HOST_NAME}"),
                manifest: config.join("clip").join(family).join(file),
            });
        }
        (Os::Mac, Browser::Firefox) => home.join("Library/Application Support/Mozilla"),
        (Os::Mac, _) => home
            .join("Library/Application Support")
            .join(match browser {
                Browser::Chrome => "Google/Chrome",
                Browser::Edge => "Microsoft Edge",
                Browser::Brave => "BraveSoftware/Brave-Browser",
                _ => "Chromium",
            }),
        (Os::Linux, Browser::Firefox) => home.join(".mozilla"),
        (Os::Linux, _) => home.join(".config").join(match browser {
            Browser::Chrome => "google-chrome",
            Browser::Edge => "microsoft-edge",
            Browser::Brave => "BraveSoftware/Brave-Browser",
            _ => "chromium",
        }),
    };
    let hosts = match (os, browser) {
        (Os::Linux, Browser::Firefox) => "native-messaging-hosts",
        _ => "NativeMessagingHosts",
    };
    Some(Registration::File(folder.join(hosts).join(file)))
}

/// The folder a browser keeps its profiles in, whose presence says it is
/// installed and has been opened. `local` and `roaming` are Windows'
/// `LOCALAPPDATA` and `APPDATA`.
pub fn profile_folder(
    browser: Browser,
    os: Os,
    home: &Path,
    local: &Path,
    roaming: &Path,
) -> PathBuf {
    match os {
        Os::Mac => match browser {
            Browser::Safari => PathBuf::from("/Applications/Safari.app"),
            Browser::Firefox => home.join("Library/Application Support/Firefox"),
            _ => home
                .join("Library/Application Support")
                .join(match browser {
                    Browser::Chrome => "Google/Chrome",
                    Browser::Edge => "Microsoft Edge",
                    Browser::Brave => "BraveSoftware/Brave-Browser",
                    _ => "Chromium",
                }),
        },
        Os::Linux => match browser {
            Browser::Firefox => home.join(".mozilla/firefox"),
            Browser::Safari => PathBuf::new(),
            _ => home.join(".config").join(match browser {
                Browser::Chrome => "google-chrome",
                Browser::Edge => "microsoft-edge",
                Browser::Brave => "BraveSoftware/Brave-Browser",
                _ => "chromium",
            }),
        },
        Os::Windows => match browser {
            Browser::Firefox => roaming.join(r"Mozilla\Firefox"),
            Browser::Safari => PathBuf::new(),
            _ => local.join(match browser {
                Browser::Chrome => r"Google\Chrome\User Data",
                Browser::Edge => r"Microsoft\Edge\User Data",
                Browser::Brave => r"BraveSoftware\Brave-Browser\User Data",
                _ => r"Chromium\User Data",
            }),
        },
    }
}

/// Every place `browser` may read the host from, its own first.
///
/// Brave on a Mac was seen reading only Chrome's folder, though Brave's own
/// is where its documentation points, so Brave is registered in both. Its
/// uninstall takes away only its own, because Chrome's belongs to Chrome.
pub fn registrations(browser: Browser, os: Os, home: &Path, config: &Path) -> Vec<Registration> {
    let mut places: Vec<Registration> = registration(browser, os, home, config)
        .into_iter()
        .collect();
    if browser == Browser::Brave {
        places.extend(registration(Browser::Chrome, os, home, config));
    }
    places
}

/// The host manifest for `browser`, starting `launcher`, and only for this
/// extension: Chromium browsers name it by origin, Firefox by its ID.
pub fn host_manifest(browser: Browser, launcher: &Path) -> String {
    let allowed = if browser.is_firefox() {
        (
            "allowed_extensions",
            kobo_json::Value::Array(vec![kobo_json::Value::String(FIREFOX_ID.to_owned())]),
        )
    } else {
        (
            "allowed_origins",
            kobo_json::Value::Array(vec![kobo_json::Value::String(format!(
                "chrome-extension://{CHROMIUM_ID}/"
            ))]),
        )
    };
    kobo_json::ObjectBuilder::new()
        .set("name", HOST_NAME)
        .set("description", "Send to Kobo, through Cobalt's kobo command")
        .set("path", launcher.to_string_lossy().as_ref())
        .set("type", "stdio")
        .set(allowed.0, allowed.1)
        .build()
        .to_json_pretty()
}

/// The launcher's file name and contents. A manifest names a program and
/// no arguments, so this is the program, and it runs `kobo clip
/// native-host` with whatever the browser passes.
pub fn launcher(os: Os, kobo: &Path) -> (&'static str, String) {
    let kobo = kobo.to_string_lossy();
    match os {
        Os::Windows => (
            "kobo-clip-host.bat",
            format!("@echo off\r\n\"{kobo}\" clip native-host %*\r\n"),
        ),
        Os::Mac | Os::Linux => (
            "kobo-clip-host",
            format!(
                "#!/bin/sh\n# Started by the browser for the Send to Kobo extension.\nexec {} clip native-host \"$@\"\n",
                shell_quote(&kobo)
            ),
        ),
    }
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `reg` arguments that point `key` at `manifest`.
pub fn registry_add(key: &str, manifest: &Path) -> Vec<String> {
    vec![
        "add".to_owned(),
        key.to_owned(),
        "/ve".to_owned(),
        "/t".to_owned(),
        "REG_SZ".to_owned(),
        "/d".to_owned(),
        manifest.to_string_lossy().into_owned(),
        "/f".to_owned(),
    ]
}

/// `reg` arguments that take `key` away.
pub fn registry_delete(key: &str) -> Vec<String> {
    vec!["delete".to_owned(), key.to_owned(), "/f".to_owned()]
}

/// What the owner does in the browser, in a line or two.
///
/// The folder is under `~/.config`, which the file picker hides on a Mac and
/// on Linux, so an owner told to pick it could not find it. Where it is
/// hidden, the step says how to type the path into the picker instead.
pub fn steps(browser: Browser, os: Os, extension: &Path) -> String {
    let folder = extension.display();
    let hidden = hidden_folder_note(os, extension);
    match browser {
        Browser::Chrome | Browser::Edge | Browser::Brave | Browser::Chromium => {
            let page = match browser {
                Browser::Edge => "edge://extensions",
                Browser::Brave => "brave://extensions",
                _ => "chrome://extensions",
            };
            format!(
                "{}: open {page}, turn on Developer mode, choose Load unpacked and pick\n  {folder}{hidden}",
                browser.title()
            )
        }
        Browser::Firefox => format!(
            "Firefox: open about:debugging#/runtime/this-firefox, choose Load Temporary Add-on and pick\n  {}{hidden}\n  Firefox forgets it when it restarts, so load it again after a restart.",
            extension.join("manifest.json").display()
        ),
        Browser::Safari => "Safari: right-click a link and choose Services, then Send to Kobo. For the page you are on, select its address and do the same.\n  A full Safari extension needs a signed Mac app, which this is not.".to_owned(),
    }
}

/// How to reach a folder the file picker hides, as a further line of the
/// step, or nothing when no part of its path is hidden. Windows hides no
/// folder for a leading dot.
fn hidden_folder_note(os: Os, extension: &Path) -> &'static str {
    let hidden = extension
        .components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'));
    match os {
        Os::Mac if hidden => {
            "\n  The folder is hidden. In the picker, press Cmd+Shift+G and paste its path."
        }
        Os::Linux if hidden => {
            "\n  The folder is hidden. In the picker, press Ctrl+L and paste its path."
        }
        _ => "",
    }
}

/// The Quick Action's folder in `~/Library/Services`.
pub fn safari_service(home: &Path) -> PathBuf {
    home.join("Library/Services/Send to Kobo.workflow")
}

/// The shell the Quick Action runs with whatever Safari hands it, from
/// `clip_safari.sh`, with `kobo` filled in.
///
/// The service takes text, and right-clicking a link in Safari selects the
/// link's words, so what arrives for a link is its words and not its
/// address: the address is only in the rich text of the selection, which a
/// text service is never given. The first versions found no address in the
/// words and sent the page Safari was showing instead, which was the wrong
/// page. Now every address in what arrives is sent; words without one are
/// looked up among the links of the page Safari is showing, and the single
/// link they name is sent; no such link, or more than one, is said in a
/// notification and nothing is sent. The page Safari is showing is sent only
/// when nothing at all was handed over.
pub fn safari_command(kobo: &Path) -> String {
    SAFARI_SCRIPT.replacen("@KOBO@", &shell_quote(&kobo.to_string_lossy()), 1)
}

const SAFARI_SCRIPT: &str = include_str!("clip_safari.sh");

/// The command a Quick Action should run: the installed launcher, which
/// always starts the current release, when there is one beside this
/// program's release folder. A release folder's own command stops being the
/// current one at the next update. The two names are joined one at a time
/// so that Windows gets its own separator: a written `launcher/kobo` would
/// name the launcher in a spelling the service file then carries as is.
pub(crate) fn lasting_command(kobo: &Path) -> PathBuf {
    kobo.parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|root| root.join("launcher").join("kobo"))
        .filter(|launcher| launcher.is_file())
        .unwrap_or_else(|| kobo.to_owned())
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The Quick Action's two files: its `Info.plist`, which puts it in the
/// Services menu for addresses and text, and its workflow, one Run Shell
/// Script step.
pub fn safari_files(kobo: &Path) -> [(&'static str, String); 2] {
    let info = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
\t<key>NSServices</key>\n\t<array>\n\t\t<dict>\n\
\t\t\t<key>NSMenuItem</key>\n\t\t\t<dict>\n\t\t\t\t<key>default</key>\n\t\t\t\t<string>Send to Kobo</string>\n\t\t\t</dict>\n\
\t\t\t<key>NSMessage</key>\n\t\t\t<string>runWorkflowAsService</string>\n\
\t\t\t<key>NSSendTypes</key>\n\t\t\t<array>\n\t\t\t\t<string>public.url</string>\n\t\t\t\t<string>public.utf8-plain-text</string>\n\t\t\t</array>\n\
\t\t</dict>\n\t</array>\n</dict>\n</plist>\n"
        .to_owned();
    let argument = |index: u8, name: &str, default: &str| {
        format!(
            "\t\t\t\t\t<key>{index}</key>\n\t\t\t\t\t<dict>\n\
             \t\t\t\t\t\t<key>default value</key>\n\t\t\t\t\t\t{default}\n\
             \t\t\t\t\t\t<key>name</key>\n\t\t\t\t\t\t<string>{name}</string>\n\
             \t\t\t\t\t\t<key>required</key>\n\t\t\t\t\t\t<string>0</string>\n\
             \t\t\t\t\t\t<key>type</key>\n\t\t\t\t\t\t<string>0</string>\n\
             \t\t\t\t\t\t<key>uuid</key>\n\t\t\t\t\t\t<string>{index}</string>\n\
             \t\t\t\t\t</dict>\n"
        )
    };
    let arguments = [
        argument(0, "inputMethod", "<integer>0</integer>"),
        argument(1, "source", "<string></string>"),
        argument(2, "COMMAND_STRING", "<string></string>"),
        argument(3, "CheckedForUserDefaultShell", "<false/>"),
        argument(4, "shell", "<string></string>"),
    ]
    .concat();
    let workflow = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
\t<key>AMApplicationBuild</key>\n\t<string>523</string>\n\
\t<key>AMApplicationVersion</key>\n\t<string>2.10</string>\n\
\t<key>AMDocumentVersion</key>\n\t<string>2</string>\n\
\t<key>actions</key>\n\t<array>\n\t\t<dict>\n\t\t\t<key>action</key>\n\t\t\t<dict>\n\
\t\t\t\t<key>AMAccepts</key>\n\t\t\t\t<dict>\n\t\t\t\t\t<key>Container</key>\n\t\t\t\t\t<string>List</string>\n\t\t\t\t\t<key>Optional</key>\n\t\t\t\t\t<true/>\n\t\t\t\t\t<key>Types</key>\n\t\t\t\t\t<array>\n\t\t\t\t\t\t<string>com.apple.cocoa.string</string>\n\t\t\t\t\t</array>\n\t\t\t\t</dict>\n\
\t\t\t\t<key>AMActionVersion</key>\n\t\t\t\t<string>2.0.3</string>\n\
\t\t\t\t<key>AMApplication</key>\n\t\t\t\t<array>\n\t\t\t\t\t<string>Automator</string>\n\t\t\t\t</array>\n\
\t\t\t\t<key>AMParameterProperties</key>\n\t\t\t\t<dict>\n\t\t\t\t\t<key>COMMAND_STRING</key>\n\t\t\t\t\t<dict/>\n\t\t\t\t\t<key>CheckedForUserDefaultShell</key>\n\t\t\t\t\t<dict/>\n\t\t\t\t\t<key>inputMethod</key>\n\t\t\t\t\t<dict/>\n\t\t\t\t\t<key>shell</key>\n\t\t\t\t\t<dict/>\n\t\t\t\t\t<key>source</key>\n\t\t\t\t\t<dict/>\n\t\t\t\t</dict>\n\
\t\t\t\t<key>AMProvides</key>\n\t\t\t\t<dict>\n\t\t\t\t\t<key>Container</key>\n\t\t\t\t\t<string>List</string>\n\t\t\t\t\t<key>Types</key>\n\t\t\t\t\t<array>\n\t\t\t\t\t\t<string>com.apple.cocoa.string</string>\n\t\t\t\t\t</array>\n\t\t\t\t</dict>\n\
\t\t\t\t<key>ActionBundlePath</key>\n\t\t\t\t<string>/System/Library/Automator/Run Shell Script.action</string>\n\
\t\t\t\t<key>ActionName</key>\n\t\t\t\t<string>Run Shell Script</string>\n\
\t\t\t\t<key>ActionParameters</key>\n\t\t\t\t<dict>\n\
\t\t\t\t\t<key>COMMAND_STRING</key>\n\t\t\t\t\t<string>{command}</string>\n\
\t\t\t\t\t<key>CheckedForUserDefaultShell</key>\n\t\t\t\t\t<true/>\n\
\t\t\t\t\t<key>inputMethod</key>\n\t\t\t\t\t<integer>1</integer>\n\
\t\t\t\t\t<key>shell</key>\n\t\t\t\t\t<string>/bin/sh</string>\n\
\t\t\t\t\t<key>source</key>\n\t\t\t\t\t<string></string>\n\
\t\t\t\t</dict>\n\
\t\t\t\t<key>BundleIdentifier</key>\n\t\t\t\t<string>com.apple.RunShellScript</string>\n\
\t\t\t\t<key>CFBundleVersion</key>\n\t\t\t\t<string>2.0.3</string>\n\
\t\t\t\t<key>CanShowSelectedItemsWhenRun</key>\n\t\t\t\t<false/>\n\
\t\t\t\t<key>CanShowWhenRun</key>\n\t\t\t\t<true/>\n\
\t\t\t\t<key>Category</key>\n\t\t\t\t<array>\n\t\t\t\t\t<string>AMCategoryUtilities</string>\n\t\t\t\t</array>\n\
\t\t\t\t<key>Class Name</key>\n\t\t\t\t<string>RunShellScriptAction</string>\n\
\t\t\t\t<key>InputUUID</key>\n\t\t\t\t<string>6B0C8A24-6F6B-4D1B-9C1A-1E2B3C4D5E61</string>\n\
\t\t\t\t<key>Keywords</key>\n\t\t\t\t<array>\n\t\t\t\t\t<string>Shell</string>\n\t\t\t\t\t<string>Script</string>\n\t\t\t\t</array>\n\
\t\t\t\t<key>OutputUUID</key>\n\t\t\t\t<string>6B0C8A24-6F6B-4D1B-9C1A-1E2B3C4D5E62</string>\n\
\t\t\t\t<key>UUID</key>\n\t\t\t\t<string>6B0C8A24-6F6B-4D1B-9C1A-1E2B3C4D5E63</string>\n\
\t\t\t\t<key>UnlocalizedApplications</key>\n\t\t\t\t<array>\n\t\t\t\t\t<string>Automator</string>\n\t\t\t\t</array>\n\
\t\t\t\t<key>arguments</key>\n\t\t\t\t<dict>\n{arguments}\t\t\t\t</dict>\n\
\t\t\t\t<key>isViewVisible</key>\n\t\t\t\t<integer>1</integer>\n\
\t\t\t\t<key>location</key>\n\t\t\t\t<string>309.000000:253.000000</string>\n\
\t\t\t\t<key>nibPath</key>\n\t\t\t\t<string>/System/Library/Automator/Run Shell Script.action/Contents/Resources/Base.lproj/main.nib</string>\n\
\t\t\t</dict>\n\t\t\t<key>isViewVisible</key>\n\t\t\t<integer>1</integer>\n\t\t</dict>\n\t</array>\n\
\t<key>connectors</key>\n\t<dict/>\n\
\t<key>workflowMetaData</key>\n\t<dict>\n\
\t\t<key>serviceInputTypeIdentifier</key>\n\t\t<string>com.apple.Automator.text</string>\n\
\t\t<key>serviceOutputTypeIdentifier</key>\n\t\t<string>com.apple.Automator.nothing</string>\n\
\t\t<key>serviceProcessesInput</key>\n\t\t<integer>0</integer>\n\
\t\t<key>workflowTypeIdentifier</key>\n\t\t<string>com.apple.Automator.servicesMenu</string>\n\
\t</dict>\n</dict>\n</plist>\n",
        command = xml(&safari_command(kobo)),
    );
    [
        ("Contents/Info.plist", info),
        ("Contents/document.wflow", workflow),
    ]
}

/// Writes the Quick Action into `service`, running `kobo`, and asks for the
/// Services menu to be built again. Answers whether anything changed: files
/// that already say the same are left alone.
fn write_safari_service(service: &Path, kobo: &Path) -> Result<bool, String> {
    let changed = write_safari_files(service, kobo)?;
    if changed {
        // Services are read when the menu is next built; this asks for
        // that now rather than at the next login.
        let _ = std::process::Command::new("/System/Library/CoreServices/pbs")
            .arg("-update")
            .status();
    }
    Ok(changed)
}

fn write_safari_files(service: &Path, kobo: &Path) -> Result<bool, String> {
    let mut changed = false;
    for (name, text) in safari_files(kobo) {
        let path = service.join(name);
        if fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
            write(&path, text.as_bytes())?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Brings an installed Safari Quick Action up to this release's, so a fix
/// to it reaches someone who installed it before. The service runs `kobo
/// clip --notify`, which calls this, and so does `kobo update` once the new
/// release is in place.
pub fn refresh_safari_service() -> Result<bool, String> {
    if Os::current() != Os::Mac {
        return Ok(false);
    }
    let kobo = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|error| format!("could not find this kobo command: {error}"))?;
    let service = safari_service(&home()?);
    if !runs_this_command(&service, &lasting_command(&kobo)) {
        return Ok(false);
    }
    write_safari_service(&service, &lasting_command(&kobo))
}

/// Whether the Quick Action in `service` is there and runs `kobo`. Nothing
/// is installed where there was none, and one that runs another kobo, such
/// as the installed one while a copy built from source runs, is left alone.
fn runs_this_command(service: &Path, kobo: &Path) -> bool {
    fs::read_to_string(service.join("Contents/document.wflow")).is_ok_and(|flow| {
        flow.contains(&format!(
            "{} clip ",
            xml(&shell_quote(&kobo.to_string_lossy()))
        )) || flow.contains(&format!(
            "kobo={}\n",
            xml(&shell_quote(&kobo.to_string_lossy()))
        ))
    })
}

/// Writes the extension's files into `folder`, leaving alone any that
/// already say the same. Answers whether anything changed.
fn write_extension(folder: &Path) -> Result<bool, String> {
    let mut changed = false;
    for (name, bytes) in EXTENSION {
        let path = folder.join(name);
        if fs::read(&path).ok().as_deref() != Some(*bytes) {
            write(&path, bytes)?;
            changed = true;
        }
    }
    Ok(changed)
}

/// What `kobo update` runs with the new release: the Safari Quick Action,
/// for Chrome and its kin the launcher and the extension's folder, and the
/// background sending service.
///
/// A launcher written by an earlier release named that release's own
/// program, which an update replaces, so the browser went on starting the
/// old one. The folder the owner loaded keeps the extension of the release
/// that copied it until it is written again; the browser reads it afresh at
/// its next start. Nothing is written where nothing was installed.
pub fn refresh_installed() -> Result<bool, String> {
    // Asked first and its answer taken last, so a failure in either the
    // service or a browser does not leave the other on the old release.
    let background = crate::queue::Agent::here().refresh();
    let safari = refresh_safari_service()?;
    let kobo = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|error| format!("could not find this kobo command: {error}"))?;
    let chromium = refresh_extension(&delivery::config_root().join("clip"), Os::current(), &kobo)?;
    Ok(background? || safari || chromium)
}

/// The Chromium half of [`refresh_installed`], under the companion's own
/// clip folder. A launcher that runs a program outside this installation,
/// such as a copy built from source, is left alone, and so is its folder.
fn refresh_extension(clip: &Path, os: Os, kobo: &Path) -> Result<bool, String> {
    let (name, _) = launcher(os, kobo);
    let launcher_path = clip.join(name);
    let Ok(current) = fs::read_to_string(&launcher_path) else {
        return Ok(false);
    };
    let lasting = lasting_command(kobo);
    let installation = |path: &Path| path.parent().and_then(Path::parent).map(Path::to_owned);
    let ours = launcher_command(&current).is_some_and(|runs| {
        runs == lasting
            || (installation(&runs).is_some() && installation(&runs) == installation(kobo))
    });
    if !ours {
        return Ok(false);
    }
    let (_, script) = launcher(os, &lasting);
    let mut changed = false;
    if current != script {
        write(&launcher_path, script.as_bytes())?;
        executable(&launcher_path)?;
        changed = true;
    }
    let extension = clip.join("extension");
    if extension.join("manifest.json").is_file() {
        changed |= write_extension(&extension)?;
    }
    Ok(changed)
}

/// The program a launcher written by [`launcher`] runs.
fn launcher_command(script: &str) -> Option<PathBuf> {
    if let Some(rest) = script.lines().find_map(|line| line.strip_prefix("exec '")) {
        let quoted = rest.split_once("' clip native-host")?.0;
        return Some(PathBuf::from(quoted.replace(r"'\''", "'")));
    }
    let line = script.lines().find(|line| line.starts_with('"'))?;
    Some(PathBuf::from(
        line[1..].split_once("\" clip native-host")?.0,
    ))
}

/// Where the native host notes that the extension reached it.
///
/// Registering the host is all `kobo clip install` can do; loading the
/// extension happens in the browser, where this cannot see. So a browser
/// set up here stayed "one step left" for good, however long ago the owner
/// loaded it. The extension now calls the host once when it is loaded and
/// at each browser start, and the host leaves a mark here, which is the only
/// evidence there is that the last step was taken.
pub fn contact_folder(config: &Path) -> PathBuf {
    config.join("clip").join("contact")
}

/// The mark for a Chromium browser that could not be told apart.
const UNTOLD: &str = "chromium-browser";

/// Leaves the mark that the extension reached the host.
///
/// Chrome, Edge, Brave and Chromium all start the host for the same
/// extension ID and pass the same origin, and Brave may even read Chrome's
/// registration, so neither the arguments nor the manifest say which
/// browser it was. The browser is the host's parent process, which `caller`
/// names when it can. When it cannot, the mark is left as an untold
/// Chromium browser, which [`contacted`] credits only when one Chromium
/// browser is set up here and it can only have been that one.
///
/// Firefox gets no mark: it forgets a temporary add-on at every restart, so
/// one contact says nothing about whether the add-on is there now.
pub fn record_contact(
    config: &Path,
    arguments: &[String],
    caller: Option<Browser>,
) -> Option<PathBuf> {
    let origin = format!("chrome-extension://{CHROMIUM_ID}/");
    if arguments.first() != Some(&origin) {
        return None;
    }
    let name = caller
        .filter(|browser| is_chromium(*browser))
        .map_or(UNTOLD, Browser::id);
    let mark = contact_folder(config).join(name);
    write(&mark, b"").ok()?;
    Some(mark)
}

/// Whether the extension in `browser` has reached the host. `set_up` is
/// every browser set up here, which decides whether an untold mark can only
/// have come from this one.
pub fn contacted(config: &Path, browser: Browser, set_up: &[Browser]) -> bool {
    if !is_chromium(browser) {
        return false;
    }
    let folder = contact_folder(config);
    if folder.join(browser.id()).is_file() {
        return true;
    }
    let mut chromium = set_up.iter().filter(|other| is_chromium(**other));
    folder.join(UNTOLD).is_file() && chromium.next() == Some(&browser) && chromium.next().is_none()
}

/// Takes a browser's mark away, with the untold one, which may have been
/// left by it.
fn forget_contact(config: &Path, browser: Browser) {
    let folder = contact_folder(config);
    let _ = fs::remove_file(folder.join(browser.id()));
    let _ = fs::remove_file(folder.join(UNTOLD));
}

const fn is_chromium(browser: Browser) -> bool {
    matches!(
        browser,
        Browser::Chrome | Browser::Edge | Browser::Brave | Browser::Chromium
    )
}

/// The browser whose program lives at `path`. Brave and Edge are looked for
/// first, and Chromium before Chrome, because their paths can contain the
/// words that follow: Chromium on Linux is often a program called chrome in
/// a chromium folder.
#[cfg(any(unix, test))]
pub fn browser_at(path: &str) -> Option<Browser> {
    let path = path.to_ascii_lowercase();
    if path.contains("brave") {
        Some(Browser::Brave)
    } else if path.contains("msedge") || path.contains("microsoft edge") {
        Some(Browser::Edge)
    } else if path.contains("chromium") {
        Some(Browser::Chromium)
    } else if path.contains("google chrome")
        || path.contains("google/chrome")
        || path.contains("google-chrome")
    {
        Some(Browser::Chrome)
    } else {
        None
    }
}

/// The browser that started this process, from its parent's program.
///
/// The launcher replaces itself with `kobo`, so the parent is the browser.
/// Linux names the program in `/proc`; a Mac answers through ps. Windows
/// starts the launcher through cmd.exe, which hides the browser one step
/// further up, so there it is not looked for and the mark is untold.
#[cfg(unix)]
pub fn caller() -> Option<Browser> {
    let parent = std::os::unix::process::parent_id();
    if let Ok(path) = fs::read_link(format!("/proc/{parent}/exe")) {
        return browser_at(&path.to_string_lossy());
    }
    let output = std::process::Command::new("ps")
        .args(["-o", "comm=", "-p", &parent.to_string()])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    browser_at(String::from_utf8_lossy(&output.stdout).trim())
}

#[cfg(not(unix))]
pub const fn caller() -> Option<Browser> {
    None
}

const USAGE: &str =
    "usage: kobo clip install --browser chrome|edge|brave|chromium|firefox|safari\n\
                     \x20      kobo clip install --all\n\
                     \x20      kobo clip uninstall [--browser NAME | --all]";

/// The browsers a command line names: one with `--browser`, or every one
/// found here with `--all`.
fn chosen(
    arguments: &[String],
    os: Os,
    home: &Path,
    default_all: bool,
) -> Result<Vec<Browser>, String> {
    let mut browsers = Vec::new();
    let mut all = false;
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--all" => all = true,
            "--browser" => {
                let name = words.next().ok_or("--browser takes a browser's name")?;
                let browser = Browser::named(name)
                    .ok_or_else(|| format!("{name} is not a browser this knows. {USAGE}"))?;
                if !browsers.contains(&browser) {
                    browsers.push(browser);
                }
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    if all {
        let local = std::env::var_os("LOCALAPPDATA").map_or_else(PathBuf::new, PathBuf::from);
        let roaming = std::env::var_os("APPDATA").map_or_else(PathBuf::new, PathBuf::from);
        browsers = Browser::ALL
            .into_iter()
            .filter(|browser| {
                let folder = profile_folder(*browser, os, home, &local, &roaming);
                !folder.as_os_str().is_empty() && folder.exists()
            })
            .collect();
        if browsers.is_empty() {
            return Err(
                "No browser this supports was found here. Name one with --browser.".to_owned(),
            );
        }
    } else if browsers.is_empty() {
        if default_all {
            return Ok(Browser::ALL.to_vec());
        }
        return Err(USAGE.to_owned());
    }
    if os != Os::Mac && browsers.contains(&Browser::Safari) {
        return Err("Safari is only on a Mac.".to_owned());
    }
    Ok(browsers)
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| "There is no home folder to install into.".to_owned())
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)
            .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
    }
    fs::write(path, bytes).map_err(|error| format!("could not write {}: {error}", path.display()))
}

#[cfg(unix)]
fn executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("could not make {} runnable: {error}", path.display()))
}

/// Nothing to mark: Windows runs the launcher by its extension. The result
/// is kept so both platforms share one signature.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn executable(_: &Path) -> Result<(), String> {
    Ok(())
}

fn reg(arguments: &[String]) -> Result<(), String> {
    let status = std::process::Command::new("reg")
        .args(arguments)
        .stdout(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("run reg: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("reg {} failed", arguments.join(" ")))
    }
}

/// `kobo clip install`.
pub fn install(arguments: &[String]) -> Result<(), String> {
    let os = Os::current();
    let home = home()?;
    let browsers = chosen(arguments, os, &home, false)?;
    let config = delivery::config_root();
    let clip = config.join("clip");
    let kobo = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|error| format!("could not find this kobo command: {error}"))?;
    // The launcher runs the installed launcher, as the Quick Action does,
    // so an update does not leave the browser starting a release that has
    // since been replaced.
    let (name, script) = launcher(os, &lasting_command(&kobo));
    let launcher_path = clip.join(name);
    write(&launcher_path, script.as_bytes())?;
    executable(&launcher_path)?;
    let extension = clip.join("extension");
    if browsers.iter().any(|browser| *browser != Browser::Safari) {
        write_extension(&extension)?;
    }
    let mut said = Vec::new();
    for browser in &browsers {
        let places = registrations(*browser, os, &home, &config);
        for place in &places {
            match place {
                Registration::File(path) => {
                    write(path, host_manifest(*browser, &launcher_path).as_bytes())?;
                }
                Registration::Registry { key, manifest } => {
                    write(manifest, host_manifest(*browser, &launcher_path).as_bytes())?;
                    reg(&registry_add(key, manifest))?;
                }
            }
        }
        if *browser == Browser::Safari {
            write_safari_service(&safari_service(&home), &lasting_command(&kobo))?;
        }
        said.push(steps(*browser, os, &extension));
    }
    let names: Vec<&str> = browsers.iter().map(|browser| browser.title()).collect();
    println!(
        "Send to Kobo is set up for {}. One step is left in each:\n",
        names.join(", ")
    );
    for step in said {
        println!("{step}\n");
    }
    if let Some(using) = using(&browsers) {
        println!("{using}\n");
    }
    println!(
        "Articles go to the reader kobo setup saved, or wait on this computer while it is asleep."
    );
    Ok(())
}

/// How the page in front of the owner is sent once the extension is loaded.
/// Nothing for Safari alone, which has the Services menu and no extension.
pub fn using(browsers: &[Browser]) -> Option<String> {
    browsers
        .iter()
        .any(|browser| *browser != Browser::Safari)
        .then(|| {
            format!(
                "Then the Send to Kobo button in the toolbar, {SHORTCUT}, or the right-click menu sends the page you are on.\n\
                 The button may sit in the browser's extensions menu until you pin it."
            )
        })
}

/// `kobo clip uninstall`: takes away what install added, for the browsers
/// named or for all of them. Articles still waiting are kept.
pub fn uninstall(arguments: &[String]) -> Result<(), String> {
    let os = Os::current();
    let home = home()?;
    let browsers = chosen(arguments, os, &home, true)?;
    let everything = browsers.len() == Browser::ALL.len();
    let config = delivery::config_root();
    for browser in &browsers {
        forget_contact(&config, *browser);
        match registration(*browser, os, &home, &config) {
            Some(Registration::File(path)) => {
                let _ = fs::remove_file(path);
            }
            Some(Registration::Registry { key, manifest }) => {
                let _ = reg(&registry_delete(&key));
                let _ = fs::remove_file(manifest);
            }
            None if os == Os::Mac => {
                let _ = fs::remove_dir_all(safari_service(&home));
            }
            None => {}
        }
    }
    if everything {
        let clip = config.join("clip");
        let _ = fs::remove_dir_all(clip.join("extension"));
        let _ = fs::remove_file(clip.join(launcher(os, Path::new("kobo")).0));
        let _ = fs::remove_dir_all(clip.join("chromium"));
        let _ = fs::remove_dir_all(clip.join("firefox"));
        let _ = fs::remove_dir_all(contact_folder(&config));
    }
    let names: Vec<&str> = browsers.iter().map(|browser| browser.title()).collect();
    println!(
        "Send to Kobo is gone from {}. Remove the extension in the browser's own extensions page too.",
        names.join(", ")
    );
    let waiting = delivery::waiting(&delivery::queue_folder());
    if !waiting.is_empty() {
        println!(
            "What is waiting for the reader ({}) stays in {}; kobo queue send sends it.",
            delivery::waiting_words(&waiting),
            delivery::queue_folder().display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/home/ada")
    }

    fn config() -> PathBuf {
        PathBuf::from("/home/ada/.config/kobo")
    }

    /// The manifest's path with `/` between its parts, so the Mac and Linux
    /// layouts read the same when the tests run on Windows.
    fn file(browser: Browser, os: Os) -> String {
        match registration(browser, os, &home(), &config()) {
            Some(Registration::File(path)) => path.to_string_lossy().replace('\\', "/"),
            other => panic!("expected a file for {browser:?} on {os:?}, got {other:?}"),
        }
    }

    #[test]
    fn each_browser_on_a_mac_reads_the_manifest_from_its_own_folder() {
        let name = format!("{HOST_NAME}.json");
        let at = |folder: &str| {
            format!("/home/ada/Library/Application Support/{folder}/NativeMessagingHosts/{name}")
        };
        assert_eq!(file(Browser::Chrome, Os::Mac), at("Google/Chrome"));
        assert_eq!(file(Browser::Edge, Os::Mac), at("Microsoft Edge"));
        assert_eq!(
            file(Browser::Brave, Os::Mac),
            at("BraveSoftware/Brave-Browser")
        );
        assert_eq!(file(Browser::Chromium, Os::Mac), at("Chromium"));
        assert_eq!(file(Browser::Firefox, Os::Mac), at("Mozilla"));
        assert_eq!(
            registration(Browser::Safari, Os::Mac, &home(), &config()),
            None
        );
    }

    #[test]
    fn each_browser_on_linux_reads_the_manifest_from_its_own_folder() {
        let name = format!("{HOST_NAME}.json");
        assert_eq!(
            file(Browser::Chrome, Os::Linux),
            format!("/home/ada/.config/google-chrome/NativeMessagingHosts/{name}")
        );
        assert_eq!(
            file(Browser::Edge, Os::Linux),
            format!("/home/ada/.config/microsoft-edge/NativeMessagingHosts/{name}")
        );
        assert_eq!(
            file(Browser::Brave, Os::Linux),
            format!("/home/ada/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts/{name}")
        );
        assert_eq!(
            file(Browser::Chromium, Os::Linux),
            format!("/home/ada/.config/chromium/NativeMessagingHosts/{name}")
        );
        assert_eq!(
            file(Browser::Firefox, Os::Linux),
            format!("/home/ada/.mozilla/native-messaging-hosts/{name}")
        );
    }

    #[test]
    fn on_windows_each_browser_gets_a_per_user_key_naming_a_kept_manifest() {
        let expect = |browser, vendor: &str, family: &str| {
            assert_eq!(
                registration(browser, Os::Windows, &home(), &config()),
                Some(Registration::Registry {
                    key: format!(r"HKCU\Software\{vendor}\NativeMessagingHosts\{HOST_NAME}"),
                    manifest: config()
                        .join("clip")
                        .join(family)
                        .join(format!("{HOST_NAME}.json")),
                })
            );
        };
        expect(Browser::Chrome, r"Google\Chrome", "chromium");
        expect(Browser::Edge, r"Microsoft\Edge", "chromium");
        expect(Browser::Brave, r"BraveSoftware\Brave-Browser", "chromium");
        expect(Browser::Chromium, "Chromium", "chromium");
        expect(Browser::Firefox, "Mozilla", "firefox");
        let key = r"HKCU\Software\Google\Chrome\NativeMessagingHosts\x";
        assert_eq!(
            registry_add(key, Path::new(r"C:\Users\ada\kobo\x.json")),
            [
                "add",
                key,
                "/ve",
                "/t",
                "REG_SZ",
                "/d",
                r"C:\Users\ada\kobo\x.json",
                "/f"
            ]
        );
        assert_eq!(registry_delete(key), ["delete", key, "/f"]);
    }

    fn parsed(json: &str) -> kobo_json::Value {
        kobo_json::parse(json).expect("a manifest is JSON")
    }

    #[test]
    fn brave_is_registered_where_it_was_seen_reading_as_well_as_its_own_folder() {
        let places = registrations(Browser::Brave, Os::Mac, &home(), &config());
        assert_eq!(
            places,
            vec![
                registration(Browser::Brave, Os::Mac, &home(), &config()).expect("brave's"),
                registration(Browser::Chrome, Os::Mac, &home(), &config()).expect("chrome's"),
            ]
        );
        assert_eq!(
            registrations(Browser::Edge, Os::Linux, &home(), &config()).len(),
            1
        );
        assert!(registrations(Browser::Safari, Os::Mac, &home(), &config()).is_empty());
    }

    #[test]
    fn a_chromium_manifest_lets_in_only_the_pinned_extension() {
        let manifest = parsed(&host_manifest(
            Browser::Chrome,
            Path::new("/opt/kobo-clip-host"),
        ));
        let text = |key: &str| {
            manifest
                .get(key)
                .and_then(kobo_json::Value::as_str)
                .map(str::to_owned)
        };
        assert_eq!(text("name").as_deref(), Some(HOST_NAME));
        assert_eq!(text("type").as_deref(), Some("stdio"));
        assert_eq!(text("path").as_deref(), Some("/opt/kobo-clip-host"));
        let origins = manifest
            .get("allowed_origins")
            .and_then(kobo_json::Value::as_array)
            .expect("origins");
        assert_eq!(origins.len(), 1);
        assert_eq!(
            origins[0].as_str(),
            Some("chrome-extension://oddgeegniblkiahbnpjbgjoafeanokgi/")
        );
        assert!(manifest.get("allowed_extensions").is_none());
    }

    #[test]
    fn a_firefox_manifest_names_the_extension_by_its_id() {
        let manifest = parsed(&host_manifest(
            Browser::Firefox,
            Path::new("/opt/kobo-clip-host"),
        ));
        let ids = manifest
            .get("allowed_extensions")
            .and_then(kobo_json::Value::as_array)
            .expect("extensions");
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].as_str(), Some(FIREFOX_ID));
        assert!(manifest.get("allowed_origins").is_none());
    }

    #[test]
    fn the_ids_here_are_the_ones_the_extension_manifest_pins() {
        let manifest = std::str::from_utf8(EXTENSION[0].1).expect("text");
        let manifest = parsed(manifest);
        let key = manifest
            .get("key")
            .and_then(kobo_json::Value::as_str)
            .expect("a pinned key");
        let der = super::super::frame::base64_decode(key).expect("base64");
        let digest = super::super::sha256::hex_digest(&der);
        let id: String = digest[..32]
            .chars()
            .map(|hex| {
                char::from(b'a' + u8::try_from(hex.to_digit(16).expect("hex")).expect("small"))
            })
            .collect();
        assert_eq!(id, CHROMIUM_ID);
        let gecko = manifest
            .get("browser_specific_settings")
            .and_then(|settings| settings.get("gecko"))
            .and_then(|gecko| gecko.get("id"))
            .and_then(kobo_json::Value::as_str);
        assert_eq!(gecko, Some(FIREFOX_ID));
    }

    #[test]
    fn install_names_the_shortcut_the_extension_manifest_suggests() {
        let manifest = parsed(std::str::from_utf8(EXTENSION[0].1).expect("text"));
        let suggested = manifest
            .get("commands")
            .and_then(|commands| commands.get("_execute_action"))
            .and_then(|command| command.get("suggested_key"))
            .and_then(|keys| keys.get("default"))
            .and_then(kobo_json::Value::as_str);
        assert_eq!(suggested, Some(SHORTCUT));
        let said = using(&[Browser::Safari, Browser::Firefox]).expect("an extension was set up");
        assert!(said.contains("button in the toolbar"), "{said}");
        assert!(said.contains(SHORTCUT), "{said}");
        assert_eq!(using(&[Browser::Safari]), None);
    }

    #[test]
    fn the_launcher_runs_the_native_host_with_whatever_the_browser_passes() {
        let (name, script) = launcher(Os::Mac, Path::new("/Users/ada/bin/it's kobo"));
        assert_eq!(name, "kobo-clip-host");
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains(r"exec '/Users/ada/bin/it'\''s kobo' clip native-host "));
        assert!(script.trim_end().ends_with("\"$@\""));
        let (name, script) = launcher(Os::Windows, Path::new(r"C:\Program Files\Cobalt\kobo.exe"));
        assert_eq!(name, "kobo-clip-host.bat");
        assert_eq!(
            script,
            "@echo off\r\n\"C:\\Program Files\\Cobalt\\kobo.exe\" clip native-host %*\r\n"
        );
    }

    #[test]
    fn a_hidden_folder_is_reached_by_typing_its_path_into_the_picker() {
        let folder = Path::new("/Users/ada/.config/kobo/clip/extension");
        let mac = steps(Browser::Chrome, Os::Mac, folder);
        assert!(
            mac.ends_with(
                "\n  The folder is hidden. In the picker, press Cmd+Shift+G and paste its path."
            ),
            "{mac}"
        );
        assert!(steps(Browser::Firefox, Os::Mac, folder).contains("Cmd+Shift+G"));
        assert!(steps(Browser::Edge, Os::Linux, folder).contains("Ctrl+L"));
        let windows = steps(
            Browser::Chrome,
            Os::Windows,
            Path::new(r"C:\Users\ada\.config\kobo\clip\extension"),
        );
        assert!(!windows.contains("hidden"), "{windows}");
        let plain = steps(
            Browser::Chrome,
            Os::Mac,
            Path::new("/Users/ada/kobo/clip/extension"),
        );
        assert!(!plain.contains("hidden"), "{plain}");
    }

    #[test]
    fn only_the_extensions_own_origin_leaves_a_mark_and_firefox_leaves_none() {
        let config = std::env::temp_dir().join(format!("kobo-clip-contact-{}", std::process::id()));
        let _ = fs::remove_dir_all(&config);
        let origin = format!("chrome-extension://{CHROMIUM_ID}/");
        assert_eq!(record_contact(&config, &[], Some(Browser::Chrome)), None);
        assert_eq!(
            record_contact(
                &config,
                &["chrome-extension://someoneelse/".to_owned()],
                Some(Browser::Chrome)
            ),
            None
        );
        assert_eq!(
            record_contact(
                &config,
                &["/path/manifest.json".to_owned(), FIREFOX_ID.to_owned()],
                Some(Browser::Firefox)
            ),
            None
        );
        let mark = record_contact(&config, &[origin], Some(Browser::Brave)).expect("a mark");
        assert_eq!(mark, contact_folder(&config).join("brave"));
        assert!(contacted(
            &config,
            Browser::Brave,
            &[Browser::Chrome, Browser::Brave]
        ));
        assert!(!contacted(
            &config,
            Browser::Chrome,
            &[Browser::Chrome, Browser::Brave]
        ));
        assert!(!contacted(&config, Browser::Firefox, &[Browser::Firefox]));
        forget_contact(&config, Browser::Brave);
        assert!(!contacted(&config, Browser::Brave, &[Browser::Brave]));
        let _ = fs::remove_dir_all(&config);
    }

    #[test]
    fn an_untold_chromium_browser_counts_only_when_it_can_have_been_just_one() {
        let config = std::env::temp_dir().join(format!("kobo-clip-untold-{}", std::process::id()));
        let _ = fs::remove_dir_all(&config);
        let origin = format!("chrome-extension://{CHROMIUM_ID}/");
        let mark = record_contact(&config, &[origin], None).expect("a mark");
        assert_eq!(mark, contact_folder(&config).join(UNTOLD));
        assert!(contacted(
            &config,
            Browser::Chrome,
            &[Browser::Chrome, Browser::Safari, Browser::Firefox]
        ));
        assert!(!contacted(
            &config,
            Browser::Chrome,
            &[Browser::Chrome, Browser::Edge]
        ));
        assert!(!contacted(
            &config,
            Browser::Edge,
            &[Browser::Chrome, Browser::Edge]
        ));
        assert!(!contacted(&config, Browser::Chrome, &[]));
        let _ = fs::remove_dir_all(&config);
    }

    #[test]
    fn the_browser_is_known_by_the_path_of_its_program() {
        for (path, browser) in [
            (
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                Some(Browser::Chrome),
            ),
            ("/opt/google/chrome/chrome", Some(Browser::Chrome)),
            (
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
                Some(Browser::Edge),
            ),
            ("/opt/microsoft/msedge/msedge", Some(Browser::Edge)),
            (
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
                Some(Browser::Brave),
            ),
            ("/opt/brave.com/brave/brave", Some(Browser::Brave)),
            (
                "/Applications/Chromium.app/Contents/MacOS/Chromium",
                Some(Browser::Chromium),
            ),
            (
                "/snap/chromium/3000/usr/lib/chromium-browser/chrome",
                Some(Browser::Chromium),
            ),
            ("/usr/bin/zsh", None),
        ] {
            assert_eq!(browser_at(path), browser, "{path}");
        }
    }

    #[test]
    fn the_launcher_is_brought_to_the_lasting_command_and_the_folder_to_this_release() {
        let root = std::env::temp_dir().join(format!("kobo-clip-refresh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let old = root.join("hosts/0.3.65/kobo");
        let new = root.join("hosts/0.3.66/kobo");
        write(&root.join("launcher/kobo"), b"#!/bin/sh\n").expect("launcher");
        let clip = root.join("config/clip");
        // Nothing installed: nothing written.
        assert_eq!(refresh_extension(&clip, Os::Mac, &new), Ok(false));
        assert!(!clip.exists());
        write(
            &clip.join("kobo-clip-host"),
            launcher(Os::Mac, &old).1.as_bytes(),
        )
        .expect("old launcher");
        write(&clip.join("extension/manifest.json"), b"{}").expect("old extension");
        assert_eq!(refresh_extension(&clip, Os::Mac, &new), Ok(true));
        let script = fs::read_to_string(clip.join("kobo-clip-host")).expect("launcher");
        assert_eq!(launcher_command(&script), Some(root.join("launcher/kobo")));
        assert_eq!(
            fs::read(clip.join("extension/manifest.json")).expect("manifest"),
            EXTENSION[0].1
        );
        assert_eq!(
            refresh_extension(&clip, Os::Mac, &new),
            Ok(false),
            "a second refresh changed something"
        );
        // A launcher that runs a build from elsewhere is someone else's.
        let elsewhere = launcher(Os::Mac, Path::new("/src/target/debug/kobo")).1;
        write(&clip.join("kobo-clip-host"), elsewhere.as_bytes()).expect("other launcher");
        assert_eq!(refresh_extension(&clip, Os::Mac, &new), Ok(false));
        assert_eq!(
            fs::read_to_string(clip.join("kobo-clip-host")).expect("launcher"),
            elsewhere
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_launcher_names_the_program_it_runs_on_every_platform() {
        let (_, unix) = launcher(Os::Linux, Path::new("/home/ada/it's/kobo"));
        assert_eq!(
            launcher_command(&unix),
            Some(PathBuf::from("/home/ada/it's/kobo"))
        );
        let (_, windows) = launcher(Os::Windows, Path::new(r"C:\Cobalt\kobo.exe"));
        assert_eq!(
            launcher_command(&windows),
            Some(PathBuf::from(r"C:\Cobalt\kobo.exe"))
        );
        assert_eq!(launcher_command("#!/bin/sh\n"), None);
    }

    #[test]
    fn each_browser_is_told_exactly_what_to_click() {
        let folder = Path::new("/home/ada/.config/kobo/clip/extension");
        let steps = |browser, folder| steps(browser, Os::Mac, folder);
        let chrome = steps(Browser::Chrome, folder);
        assert!(chrome.contains("chrome://extensions"));
        assert!(chrome.contains("Developer mode"));
        assert!(chrome.contains("Load unpacked"));
        assert!(chrome.contains("/home/ada/.config/kobo/clip/extension"));
        assert!(steps(Browser::Edge, folder).contains("edge://extensions"));
        assert!(steps(Browser::Brave, folder).contains("brave://extensions"));
        let firefox = steps(Browser::Firefox, folder);
        assert!(firefox.contains("about:debugging"));
        assert!(firefox.contains("Load Temporary Add-on"));
        assert!(firefox.contains("manifest.json"));
        assert!(firefox.contains("restarts"));
        let safari = steps(Browser::Safari, folder);
        assert!(safari.contains("Services"));
        assert!(safari.contains("signed Mac app"));
    }

    #[test]
    fn the_safari_service_is_a_text_service_running_the_script_with_kobo_filled_in() {
        let command = safari_command(Path::new("/opt/kobo"));
        assert!(command.contains("\nset -f\n"), "{command}");
        assert!(command.contains("\nkobo='/opt/kobo'\n"), "{command}");
        assert!(!command.contains("@KOBO@"), "{command}");
        assert!(
            command.contains("\"$kobo\" clip \"$page\" --notify"),
            "{command}"
        );
        assert!(command.contains("source of front document"), "{command}");
        assert!(command.contains("URL of front document"), "{command}");
        let [(info_name, info), (flow_name, flow)] = safari_files(Path::new("/opt/a&b/kobo"));
        assert_eq!(info_name, "Contents/Info.plist");
        assert!(info.contains("<string>Send to Kobo</string>"));
        assert!(info.contains("public.utf8-plain-text"));
        assert_eq!(flow_name, "Contents/document.wflow");
        assert!(
            flow.contains("kobo='/opt/a&amp;b/kobo'"),
            "the command is escaped for the plist"
        );
        assert!(flow.contains("com.apple.Automator.servicesMenu"));
        assert!(flow.contains("<string>com.apple.Automator.text</string>"));
    }

    #[test]
    fn writing_the_service_again_changes_only_what_differs() {
        let folder =
            std::env::temp_dir().join(format!("kobo-clip-install-refresh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let service = folder.join("Send to Kobo.workflow");
        let kobo = Path::new("/opt/kobo");
        assert_eq!(write_safari_files(&service, kobo), Ok(true));
        assert_eq!(write_safari_files(&service, kobo), Ok(false));
        let flow = service.join("Contents/document.wflow");
        fs::write(&flow, "an earlier release's workflow").expect("write");
        assert_eq!(write_safari_files(&service, kobo), Ok(true));
        let written = fs::read_to_string(&flow).expect("read");
        assert!(written.contains("source of front document"), "{written}");
        // Refreshed only where the installed service runs this same kobo,
        // as the earlier releases' script did, and this one does.
        assert!(runs_this_command(&service, kobo));
        assert!(!runs_this_command(&service, Path::new("/elsewhere/kobo")));
        fs::write(
            &flow,
            "<string>set -f\nfound=\n  '/opt/kobo' clip \"$page\" --notify\n</string>",
        )
        .expect("write");
        assert!(runs_this_command(&service, kobo));
        assert!(!runs_this_command(&folder.join("none"), kobo));
        let _ = fs::remove_dir_all(&folder);
    }

    /// Part of a Hacker News front page, as Safari's `source` gives it.
    #[cfg(unix)]
    const FRONT_PAGE: &str = r#"<html><body><table>
<tr><td><span class="titleline"><a href="https://essays.example.org/posts/notes-on-a-long-career">Notes on a Long Career</a><span class="sitebit comhead"> (<a href="from?site=essays.example.org"><span class="sitestr">essays.example.org</span></a>)</span></span></td></tr>
<tr><td class="subtext"><span class="age"><a href="item?id=50807594">3 hours ago</a></span> | <a href="item?id=50807594">21&nbsp;comments</a></td></tr>
<tr><td><span class="titleline"><a href="https://example.com/q?a=1&amp;b=2">Q&amp;A with
  <i>Someone</i></a></span></td></tr>
<tr><td class="subtext"><span class="age"><a href="item?id=50807349">3 hours ago</a></span></td></tr>
</table></body></html>
"#;

    /// What the service did when handed `given`: the addresses it gave
    /// `kobo clip`, and the notifications it showed. `front` is the
    /// application in front, `showing` the page Safari is on, whose source
    /// is `FRONT_PAGE`.
    #[cfg(unix)]
    fn service_given(given: &[&str], front: &str, showing: &str) -> (Vec<String>, Vec<String>) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static RUN: AtomicU32 = AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!(
            "kobo-clip-safari-{}-{}",
            std::process::id(),
            RUN.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&folder);
        let bin = folder.join("bin");
        fs::create_dir_all(&bin).expect("a scratch folder");
        let log = folder.join("log");
        let source = folder.join("source.html");
        fs::write(&source, FRONT_PAGE).expect("write");
        let stub = |name: &str, body: String| {
            let path = bin.join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write");
            executable(&path).expect("runnable");
            path
        };
        let log_quoted = shell_quote(&log.to_string_lossy());
        let kobo = stub(
            "it's kobo",
            format!("printf 'SENT %s|%s|%s\\n' \"$1\" \"$2\" \"$3\" >> {log_quoted}\n"),
        );
        stub(
            "osascript",
            format!(
                "case \"$*\" in\n\
                 *'source of front document'*) cat {} ;;\n\
                 *'URL of front document'*) printf '%s\\n' {} ;;\n\
                 *'display notification'*) for word; do last=$word; done; printf 'NOTE %s\\n' \"$last\" >> {log_quoted} ;;\n\
                 esac\n",
                shell_quote(&source.to_string_lossy()),
                shell_quote(showing),
            ),
        );
        stub(
            "lsappinfo",
            format!(
                "case \"$1\" in\n\
                 front) echo 'ASN:0x0-0x1:' ;;\n\
                 info) printf '[ NULL ]  ASN:0x0-0x1:\\n    bundleID=\"%s\"\\n' {} ;;\n\
                 esac\n",
                shell_quote(front)
            ),
        );
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let status = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(safari_command(&kobo))
            .arg("sh")
            .args(given)
            .env("PATH", path)
            .status()
            .expect("run the service's script");
        assert!(status.success(), "{status}");
        let said = fs::read_to_string(&log).unwrap_or_default();
        let _ = fs::remove_dir_all(&folder);
        let mut sent = Vec::new();
        let mut notes = Vec::new();
        for line in said.lines() {
            if let Some(call) = line.strip_prefix("SENT ") {
                let mut words = call.split('|');
                assert_eq!(words.next(), Some("clip"), "{line}");
                let address = words.next().unwrap_or_default().to_owned();
                assert_eq!(words.next(), Some("--notify"), "{line}");
                sent.push(address);
            } else if let Some(note) = line.strip_prefix("NOTE ") {
                notes.push(note.to_owned());
            }
        }
        (sent, notes)
    }

    #[cfg(unix)]
    const SAFARI: &str = "com.apple.Safari";

    #[cfg(unix)]
    const HN: &str = "https://news.ycombinator.com/";

    #[cfg(unix)]
    #[test]
    fn a_right_clicked_link_sends_the_link_its_words_name_and_not_the_page() {
        // Safari hands a text service a right-clicked link's words, as it did
        // for this link on the Hacker News front page, which was sent instead.
        let (sent, notes) = service_given(&["Notes on a Long Career"], SAFARI, HN);
        assert_eq!(
            sent,
            ["https://essays.example.org/posts/notes-on-a-long-career"]
        );
        assert!(notes.is_empty(), "{notes:?}");
        // Spaces and lines Safari puts around or inside the words do not
        // matter, nor tags and entities in the page.
        let (sent, _) = service_given(&["  Q&A with\nSomeone \n"], SAFARI, HN);
        assert_eq!(sent, ["https://example.com/q?a=1&b=2"]);
        // A link written relative to the page is made whole against it.
        let (sent, _) = service_given(&["21 comments"], SAFARI, HN);
        assert_eq!(sent, ["https://news.ycombinator.com/item?id=50807594"]);
        let (sent, _) = service_given(
            &["essays.example.org"],
            SAFARI,
            "https://news.ycombinator.com/news?p=2",
        );
        assert_eq!(
            sent,
            ["https://news.ycombinator.com/from?site=essays.example.org"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn words_with_no_address_never_send_the_page_and_say_why() {
        let (sent, notes) = service_given(&["Notes on a long career"], SAFARI, HN);
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("no web address"), "{notes:?}");
        // Two links with the same words: which was meant is not guessed.
        let (sent, notes) = service_given(&["3 hours ago"], SAFARI, HN);
        assert!(sent.is_empty(), "{sent:?}");
        assert!(notes[0].contains("more than one link"), "{notes:?}");
        // Words from another application are not looked up in Safari's page.
        let (sent, notes) = service_given(&["Notes on a Long Career"], "com.apple.mail", HN);
        assert!(sent.is_empty(), "{sent:?}");
        assert!(notes[0].contains("no web address"), "{notes:?}");
    }

    #[cfg(unix)]
    #[test]
    fn addresses_handed_over_are_sent_and_the_page_only_when_nothing_was() {
        let (sent, notes) = service_given(
            &["Read https://example.com/one and (https://en.wikipedia.org/wiki/Foo_(bar)) today."],
            SAFARI,
            HN,
        );
        assert_eq!(
            sent,
            [
                "https://example.com/one",
                "https://en.wikipedia.org/wiki/Foo_(bar)"
            ]
        );
        assert!(notes.is_empty(), "{notes:?}");
        // An address selected in the address bar.
        let (sent, _) = service_given(&["https://news.ycombinator.com/item?id=1&p=*"], SAFARI, HN);
        assert_eq!(sent, ["https://news.ycombinator.com/item?id=1&p=*"]);
        // Nothing handed over: the page Safari is showing.
        let (sent, _) = service_given(&[], SAFARI, HN);
        assert_eq!(sent, [HN]);
        let (sent, _) = service_given(&[" \n"], SAFARI, HN);
        assert_eq!(sent, [HN]);
        // Nothing handed over and no page to send.
        let (sent, notes) = service_given(&[], SAFARI, "");
        assert!(sent.is_empty(), "{sent:?}");
        assert!(notes[0].contains("Right-click a link"), "{notes:?}");
    }

    #[test]
    fn a_browser_is_named_or_found_and_safari_only_on_a_mac() {
        let words = |text: &str| {
            text.split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            chosen(
                &words("--browser Firefox --browser chrome"),
                Os::Linux,
                &home(),
                false
            ),
            Ok(vec![Browser::Firefox, Browser::Chrome])
        );
        assert!(chosen(&words("--browser safari"), Os::Linux, &home(), false).is_err());
        assert!(chosen(&words("--browser opera"), Os::Mac, &home(), false).is_err());
        assert!(
            chosen(&[], Os::Mac, &home(), false).is_err(),
            "install names one"
        );
        assert_eq!(
            chosen(&[], Os::Mac, &home(), true).map(|all| all.len()),
            Ok(Browser::ALL.len()),
            "uninstall with nothing named takes away every one"
        );
    }

    #[test]
    fn a_browser_counts_as_installed_where_it_keeps_its_profiles() {
        let none = Path::new("");
        assert_eq!(
            profile_folder(Browser::Chrome, Os::Linux, &home(), none, none),
            home().join(".config/google-chrome")
        );
        assert_eq!(
            profile_folder(
                Browser::Edge,
                Os::Windows,
                &home(),
                Path::new(r"C:\Users\ada\AppData\Local"),
                none
            ),
            Path::new(r"C:\Users\ada\AppData\Local").join(r"Microsoft\Edge\User Data")
        );
        assert_eq!(
            profile_folder(Browser::Safari, Os::Mac, &home(), none, none),
            PathBuf::from("/Applications/Safari.app")
        );
    }
}
