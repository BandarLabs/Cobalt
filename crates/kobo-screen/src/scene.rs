//! The windows on a screen, front to back, without the ones that are never to
//! be shown.

use crate::piece::Rect;
use crate::policy::{self, Standing};
use std::collections::HashSet;

/// Programs that hold secrets, by the names they go by. Never read and never
/// in a picture of the desktop, whatever is chosen.
const SECRET: &[&str] = &[
    "1password",
    "authenticator",
    "bitwarden",
    "dashlane",
    "enpass",
    "gnomecontrolcenter",
    "gnomepasswordsafe",
    "keepass",
    "keepassxc",
    "keeweb",
    "keyring",
    "kwalletmanager",
    "lastpass",
    "passwords",
    "passwordsafe",
    "protonpass",
    "secrets",
    "seahorse",
    "settings",
    "signal",
    "systemsettings",
    "kleopatra",
];

/// Programs whose text is worked in and not read.
const WORKING: &[&str] = &[
    "alacritty",
    "blackbox",
    "cmd",
    "console",
    "fileexplorer",
    "filezilla",
    "foot",
    "ghostty",
    "gnomesystemmonitor",
    "gnometerminal",
    "gnometerminalserver",
    "guake",
    "kgx",
    "kitty",
    "konsole",
    "nautilus",
    "nemo",
    "orgfreedesktopibus",
    "pcmanfm",
    "powershell",
    "ptyxis",
    "sublimetext",
    "taskmgr",
    "terminal",
    "terminator",
    "thunar",
    "tilix",
    "urxvt",
    "wezterm",
    "windowsterminal",
    "xterm",
];

/// A program's name without what differs between the places it is written:
/// its capitals, its spaces and the site it is from.
fn plain(name: &str) -> String {
    name.chars()
        .filter(|letter| letter.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a program goes by one of these names. One known by its maker's
/// site as well, `org.gnome.seahorse.Application`, goes by each part of that.
fn goes_by(program: &str, names: &[&str]) -> bool {
    let whole = plain(program);
    names.contains(&whole.as_str())
        || program.contains('.') && {
            let parts: Vec<String> = program.split('.').map(plain).collect();
            parts.iter().any(|part| names.contains(&part.as_str()))
        }
}

#[must_use]
pub fn is_secret(program: &str) -> bool {
    goes_by(program, SECRET)
}

#[must_use]
pub fn is_worked_in(program: &str) -> bool {
    goes_by(program, WORKING)
}

/// Whether two names are one program's.
#[must_use]
pub fn is_same(one: &str, other: &str) -> bool {
    plain(one) == plain(other)
}

/// Whether a window was opened to leave no trace. Browsers say so in the
/// window's name, after the page's.
#[must_use]
pub fn is_private(title: &str) -> bool {
    // Its own words, in brackets or between dashes, and not a page that has
    // them in its title.
    const OWN: &[&str] = &[
        "incognito",
        "inprivate",
        "private",
        "private browsing",
        "private window",
    ];
    let title = title.to_lowercase();
    let parts: Vec<&str> = title
        .split(['-', '\u{2013}', '\u{2014}', '(', ')', '['])
        .map(|part| part.trim_matches(|letter: char| !letter.is_alphanumeric()))
        .filter(|part| !part.is_empty())
        .collect();
    // One browser puts it after its own name with nothing between, and has
    // only that for a window with no page in it.
    let is_own = |part: &&str| OWN.contains(part) || part.ends_with(" private browsing");
    match parts.as_slice() {
        [only] => only.ends_with(" private browsing"),
        [_, rest @ ..] => rest.iter().rev().take(3).any(is_own),
        [] => false,
    }
}

/// A title without its last part, when `is_own` says that it is the program's
/// name.
#[must_use]
pub fn without_program(title: &str, is_own: impl Fn(&str) -> bool) -> &str {
    [" - ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|between| title.rsplit_once(between))
        .max_by_key(|(name, _)| name.len())
        .filter(|(name, last)| !name.trim().is_empty() && is_own(last.trim()))
        .map_or(title, |(name, _)| name.trim())
}

/// The name of a file without the mark that says it has changed and without
/// the folder it is in, which editors put beside it.
#[must_use]
pub fn without_folder(title: &str) -> &str {
    let name = title
        .trim_start_matches(['*', '\u{2022}', '\u{25cf}'])
        .trim();
    name.strip_suffix(')')
        .and_then(|inside| inside.rsplit_once(" ("))
        .filter(|(name, folder)| !name.is_empty() && folder.starts_with(['/', '~']))
        .map_or(name, |(name, _)| name)
}

/// Everything on the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// What may be shown, front to back.
    pub windows: Vec<Standing>,
    pub screen: Rect,
    /// Every window there is, front to back, without the name of one that is
    /// not to be shown.
    pub order: Vec<Mark>,
    /// Whether only the window in use is known of for certain. The others may
    /// be behind it or beside it, and nobody says which.
    pub is_told_one: bool,
}

/// A window that covers what is behind it, whether or not it may be shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub frame: Rect,
    pub program: u32,
    pub id: Option<u64>,
}

impl Scene {
    /// Puts together the windows of a screen, given front to back. `is_kept`
    /// says which are never to be shown, and `screens` where the screens are.
    #[must_use]
    pub fn new(
        windows: Vec<Standing>,
        screens: &[Rect],
        is_kept: impl Fn(&Standing) -> bool,
    ) -> Self {
        let mut scene = Self::default();
        for window in windows {
            let id = (!is_kept(&window)).then_some(window.id);
            scene.order.push(Mark {
                frame: window.frame,
                program: window.program,
                id,
            });
            if id.is_some() {
                scene.windows.push(window);
            }
        }
        // The screen the front window is on. With two screens the owner is
        // looking at that one, and the other's windows are not in its way.
        let front = scene.windows.first().map(|window| window.frame);
        scene.screen = front
            .and_then(|front| {
                screens
                    .iter()
                    .find(|screen| screen.holds(front.centre(), front.middle()))
            })
            .or(screens.first())
            .copied()
            .unwrap_or_default();
        let screen = scene.screen;
        scene
            .windows
            .retain(|window| window.frame.shared(&screen).is_some());
        scene.join_palettes();
        scene.share();
        scene
    }

    /// A screen where all that is known is which window is in use, which is the
    /// first.
    #[must_use]
    pub fn of_one(mut windows: Vec<Standing>, is_kept: impl Fn(&Standing) -> bool) -> Self {
        let screen = windows.first().map(|window| window.frame);
        if let Some(front) = windows.first_mut() {
            front.share = 1.0;
        }
        windows.retain(|window| !is_kept(window));
        Self {
            windows,
            screen: screen.unwrap_or_default(),
            is_told_one: true,
            ..Self::default()
        }
    }

    /// Makes the small windows a program puts over its own into parts of the
    /// one they are over. An offer to translate the page, or the list under a
    /// field, is a window to the system and a part of the page to the owner:
    /// a click in it chooses the page.
    fn join_palettes(&mut self) {
        let small = policy::LEAST * self.screen.area();
        for index in 0..self.order.len() {
            let palette = self.order[index].clone();
            if palette.id.is_none() || palette.frame.area() >= small {
                continue;
            }
            let under = self.order[index + 1..]
                .iter()
                .find(|under| {
                    under.program == palette.program
                        && under.frame.shared(&palette.frame).is_some()
                        && under.frame.area() >= small
                })
                .map(|under| under.id);
            if let Some(under) = under {
                self.windows.retain(|window| Some(window.id) != palette.id);
                self.order[index].id = under;
            }
        }
    }

    /// Works out how much of each window shows. One that is not to be shown
    /// still covers what is behind it.
    fn share(&mut self) {
        let frames: Vec<Rect> = self.order.iter().map(|mark| mark.frame).collect();
        let shares = policy::shares(&frames, self.screen);
        for window in &mut self.windows {
            window.share = self
                .order
                .iter()
                .zip(&shares)
                .filter(|(mark, _)| mark.id == Some(window.id))
                .map(|(_, share)| share)
                .sum();
        }
    }

    /// The window in front at a point, or nothing when that is one that is
    /// not to be shown.
    #[must_use]
    pub fn window_at(&self, x: f64, y: f64) -> Option<u64> {
        self.order.iter().find(|mark| mark.frame.holds(x, y))?.id
    }

    #[must_use]
    pub fn window(&self, id: u64) -> Option<&Standing> {
        self.windows.iter().find(|window| window.id == id)
    }

    /// The scene without some of its windows, which go on covering what is
    /// behind them.
    #[must_use]
    pub fn without(&self, ids: &HashSet<u64>) -> Self {
        let mut scene = self.clone();
        scene.windows.retain(|window| !ids.contains(&window.id));
        for mark in &mut scene.order {
            mark.id = mark.id.filter(|id| !ids.contains(id));
        }
        scene
    }
}
