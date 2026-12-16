//! Driving the reader from a computer, when its owner has said so.
//!
//! Somebody building an application wants to tap it, type into it and read
//! what it drew without picking the reader up, and a test wants to do the
//! same a hundred times. Both arrive the way everything else from a computer
//! does, over SSH as root, and ask the running session through a socket only
//! root can open.
//!
//! None of it is answered until the owner has turned developer mode on in
//! Settings. Root on the reader can already do anything, so the switch is
//! not a wall against a determined computer. It is there so a reader that
//! was never meant to be driven is not, by a script pointed at the wrong
//! address or a tool left running, and so its owner can see on every screen
//! that it can be.
//!
//! The switch is read again for every command. Turning it off stops the
//! next command, with no restart and nothing to remember to undo.
//!
//! Everything here is the part that needs no reader: what the switch says,
//! what a command line means, what a finger or a keyboard would have sent
//! for it, and how a screen is put into words. The session's side of it,
//! the socket and the loop, lives with the session.

use kobo_hal::keys::{self, KeyEvent};
use kobo_hal::touch::{InputEvent32, TouchEvent};
use kobo_protocol::{Key, KeyModifiers};
use std::path::Path;
use std::time::Duration;

/// Where the owner's switch is kept, under Cobalt's folder: a key in the
/// Settings application's own saved state, so Settings turns it on and off
/// without a new runtime request, the way it does sleeping in place. The
/// folder's name is one no published app may take.
pub const DEVELOPER_FILE: &str = "state/settings/developer-mode";

/// The socket a command is sent to. It is under the reader's temporary
/// folder so a restart clears it, and only root may open it.
pub const SOCKET: &str = "/tmp/cobalt-developer.sock";

/// What every command is told while the switch is off.
pub const REFUSAL: &str = "Developer mode is off. Turn it on in Settings, About.";

/// The name a hold asked for from a computer is kept under, beside the
/// holds applications ask for. An application's name has no space in it, so
/// no application can be mistaken for this one.
pub const HOLD_NAME: &str = "developer mode";

/// How long a tap's finger stays on the panel. Long enough to be a contact
/// the panel would report and far short of what counts as a hold.
pub const TAP_CONTACT: Duration = Duration::from_millis(60);

/// How long the session is given to answer a question put to its loop.
pub const REPLY_WAIT: Duration = Duration::from_secs(5);

/// How long a swipe takes when the command does not say.
const SWIPE_DEFAULT_MILLIS: u64 = 300;
/// The shortest and longest swipe. Shorter than the first is a tap with a
/// different lift, and longer than the second holds every later command up
/// behind it for no gesture anybody makes.
const SWIPE_MILLIS: std::ops::RangeInclusive<u64> = 50..=5000;
/// How far apart the reports of a moving finger are.
const SWIPE_STEP_MILLIS: u64 = 20;
/// The shortest and longest hold one command asks for, in seconds. The
/// longest is the longest any hold lasts before it has to be asked again.
const AWAKE_SECONDS: std::ops::RangeInclusive<u32> = 1..=3600;
/// The most keys one command types.
const MAX_KEYS: usize = 16;

/// Whether the owner has developer mode on.
///
/// Only the word Settings writes for on counts, with space around it
/// allowed. A missing file, one that cannot be read and anything else in it
/// are all off: a switch that guards the panel fails closed.
#[must_use]
pub fn enabled(root: &Path) -> bool {
    std::fs::read_to_string(root.join(DEVELOPER_FILE)).is_ok_and(|text| text.trim() == "on")
}

/// One key of a `key` command: what it types or does, and what is held
/// while it goes down.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stroke {
    pub key: Key,
    pub held: KeyModifiers,
}

/// What a computer may ask of the running session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    /// A finger down and up again at one point of the panel.
    Tap { x: u32, y: u32 },
    /// A finger drawn from one point of the panel to another.
    Swipe {
        from: (u32, u32),
        to: (u32, u32),
        millis: u64,
    },
    /// Keys pressed one after another on a keyboard.
    Key(Vec<Stroke>),
    /// What is on the panel, in words.
    Screen,
    /// Sleep held off for this many seconds.
    Awake(u32),
}

impl Command {
    /// Reads one command line, for a panel `width` pixels by `height`.
    ///
    /// Strict on purpose. A command that is nearly right is not guessed at,
    /// because the guess would be a tap somewhere on a real screen.
    ///
    /// # Errors
    ///
    /// Returns a sentence saying what was wrong with the line.
    pub fn parse(line: &str, width: u32, height: u32) -> Result<Self, String> {
        let mut words = line.split_whitespace();
        let Some(verb) = words.next() else {
            return Err("Send one command: tap, swipe, key, screen or awake.".to_owned());
        };
        let rest: Vec<&str> = words.collect();
        match verb {
            "tap" => {
                let [point] = rest.as_slice() else {
                    return Err("tap takes one point written X,Y, such as tap 540,720.".to_owned());
                };
                let (x, y) = point_on(point, width, height)?;
                Ok(Self::Tap { x, y })
            }
            "swipe" => {
                let (from, to, millis) =
                    match rest.as_slice() {
                        [from, to] => (from, to, SWIPE_DEFAULT_MILLIS),
                        [from, to, millis] => (
                            from,
                            to,
                            millis
                                .parse::<u64>()
                                .ok()
                                .filter(|millis| SWIPE_MILLIS.contains(millis))
                                .ok_or_else(|| {
                                    format!(
                                    "A swipe takes {} to {} milliseconds, and {millis:?} is not \
                                     in that range.",
                                    SWIPE_MILLIS.start(),
                                    SWIPE_MILLIS.end()
                                )
                                })?,
                        ),
                        _ => return Err(
                            "swipe takes two points and an optional time in milliseconds, such \
                             as swipe 900,700 200,700 300."
                                .to_owned(),
                        ),
                    };
                Ok(Self::Swipe {
                    from: point_on(from, width, height)?,
                    to: point_on(to, width, height)?,
                    millis,
                })
            }
            "key" => {
                if rest.is_empty() || rest.len() > MAX_KEYS {
                    return Err(format!(
                        "key takes 1 to {MAX_KEYS} keys, such as key h i enter."
                    ));
                }
                rest.iter()
                    .map(|name| stroke(name))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Self::Key)
            }
            "screen" => {
                if rest.is_empty() {
                    Ok(Self::Screen)
                } else {
                    Err("screen takes nothing after it.".to_owned())
                }
            }
            "awake" => {
                let refused = || {
                    format!(
                        "awake takes a number of seconds from {} to {}, such as awake 600.",
                        AWAKE_SECONDS.start(),
                        AWAKE_SECONDS.end()
                    )
                };
                let [seconds] = rest.as_slice() else {
                    return Err(refused());
                };
                seconds
                    .parse::<u32>()
                    .ok()
                    .filter(|seconds| AWAKE_SECONDS.contains(seconds))
                    .map(Self::Awake)
                    .ok_or_else(refused)
            }
            other => Err(format!(
                "{other:?} is not a command. The commands are tap, swipe, key, screen and awake."
            )),
        }
    }

    /// What the panel would have reported for a tap or a swipe: each
    /// contact with how long to wait before sending it. Empty for every
    /// other command.
    ///
    /// A swipe is a finger that lands, moves in even steps and lifts where
    /// it ended, which is the shape a real one has and so the only shape
    /// the session has ever had to understand.
    #[must_use]
    pub fn contacts(&self) -> Vec<(Duration, TouchEvent)> {
        match *self {
            Self::Tap { x, y } => vec![
                (Duration::ZERO, TouchEvent::Down { x, y }),
                (TAP_CONTACT, TouchEvent::Up { x, y }),
            ],
            Self::Swipe { from, to, millis } => {
                let steps = (millis / SWIPE_STEP_MILLIS).max(2);
                let pause =
                    Duration::from_millis(millis) / u32::try_from(steps).unwrap_or(u32::MAX);
                let mut contacts = vec![(
                    Duration::ZERO,
                    TouchEvent::Down {
                        x: from.0,
                        y: from.1,
                    },
                )];
                for step in 1..=steps {
                    contacts.push((
                        pause,
                        TouchEvent::Move {
                            x: between(from.0, to.0, step, steps),
                            y: between(from.1, to.1, step, steps),
                        },
                    ));
                }
                contacts.push((Duration::ZERO, TouchEvent::Up { x: to.0, y: to.1 }));
                contacts
            }
            Self::Key(_) | Self::Screen | Self::Awake(_) => Vec::new(),
        }
    }

    /// What a keyboard would have told the session for a `key` command.
    /// Empty for every other command.
    ///
    /// The strokes are turned into the raw events an American keyboard
    /// sends and read back by the decoder a connected keyboard is read
    /// with, so a capital arrives with its shift, a shortcut arrives with
    /// word of what was held before and after it, and nothing reaches an
    /// application in a shape a real keyboard could not have produced.
    #[must_use]
    pub fn key_events(&self) -> Vec<KeyEvent> {
        let Self::Key(strokes) = self else {
            return Vec::new();
        };
        let mut keyboard = keys::Decoder::default();
        let mut told = Vec::new();
        for stroke in strokes {
            let held = modifier_codes(stroke.held);
            let typed = keys::events_for(stroke.key).unwrap_or_default();
            let raw = held
                .iter()
                .map(|code| (*code, 1))
                .chain(typed)
                .chain(held.iter().rev().map(|code| (*code, 0)));
            for (code, value) in raw {
                told.extend(keyboard.push(InputEvent32 {
                    kind: kobo_abi::input::EV_KEY,
                    code,
                    value,
                }));
            }
        }
        told
    }
}

/// A point of the panel, written `X,Y`.
fn point_on(text: &str, width: u32, height: u32) -> Result<(u32, u32), String> {
    let point = text
        .split_once(',')
        .and_then(|(x, y)| Some((whole(x)?, whole(y)?)))
        .ok_or_else(|| format!("{text:?} is not a point. A point is written X,Y in pixels."))?;
    if point.0 >= width || point.1 >= height {
        return Err(format!(
            "{text} is off the panel, which is {width} by {height}."
        ));
    }
    Ok(point)
}

/// A whole number written in digits and nothing else. The standard parser
/// alone would take a sign in front.
fn whole(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The point `step` of `steps` along the way from `from` to `to`.
fn between(from: u32, to: u32, step: u64, steps: u64) -> u32 {
    let (from, to) = (i64::from(from), i64::from(to));
    let step = i64::try_from(step).unwrap_or(i64::MAX);
    let steps = i64::try_from(steps).unwrap_or(i64::MAX).max(1);
    u32::try_from(from + (to - from) * step / steps).unwrap_or_default()
}

/// One key by name, such as `a`, `enter` or `ctrl+backspace`.
fn stroke(name: &str) -> Result<Stroke, String> {
    let refused = || {
        format!(
            "{name:?} is not a key. A key is a character or one of enter, backspace, delete, \
             tab, escape, space, left, right, up, down, home, end, pageup and pagedown, after \
             any of shift+, ctrl+, alt+ and cmd+."
        )
    };
    let mut held = KeyModifiers::NONE;
    let mut rest = name;
    // A lone plus sign is the plus key, so a prefix is only taken when
    // something follows it.
    while let Some((prefix, after)) = rest.split_once('+').filter(|(_, after)| !after.is_empty()) {
        match prefix {
            "shift" => held.shift = true,
            "ctrl" => held.control = true,
            "alt" => held.alt = true,
            "cmd" => held.command = true,
            _ => return Err(refused()),
        }
        rest = after;
    }
    let mut characters = rest.chars();
    let key = match (characters.next(), characters.next()) {
        (Some(character), None) => Key::Character(character),
        _ => match rest {
            "space" => Key::Character(' '),
            "enter" => Key::Enter,
            "backspace" => Key::Backspace,
            "delete" => Key::Delete,
            "tab" => Key::Tab,
            "escape" => Key::Escape,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            _ => return Err(refused()),
        },
    };
    // Checked here rather than when it is typed, so a command with one key
    // no keyboard has types none of the keys before it either.
    if keys::events_for(key).is_none() {
        return Err(refused());
    }
    Ok(Stroke { key, held })
}

/// The key codes that hold `held` down, in the order they are pressed.
fn modifier_codes(held: KeyModifiers) -> Vec<u16> {
    [
        (held.control, "ctrl"),
        (held.alt, "alt"),
        (held.command, "cmd"),
        (held.shift, "shift"),
    ]
    .into_iter()
    .filter(|(down, _)| *down)
    .filter_map(|(_, name)| keys::modifier_code(name))
    .collect()
}

/// Puts a laid-out screen into words, a line for each thing on it that says
/// something or does something.
///
/// A line is the kind of thing, its rectangle as `x,y,width,height`, the
/// action a tap in its middle sends or a dash, and its words. The action is
/// the application's own number for it, or `back` or `notice` for the two
/// the runtime answers itself. `place` turns
/// a rectangle of the layout into one of the panel, so the numbers are the
/// ones a tap takes however the reader is held.
///
/// The action is asked of the layout at the middle of the rectangle rather
/// than read off the kind, because that is what a tap there will do: a
/// button under a question on top of it has a kind that acts and a middle
/// that does not.
#[must_use]
pub fn describe(
    layout: &kobo_ui::Layout,
    place: impl Fn(kobo_ui::Rect) -> kobo_ui::Rect,
) -> Vec<String> {
    layout
        .nodes
        .iter()
        .filter_map(|node| {
            let action = layout.hit_test(
                node.rect.x.saturating_add(node.rect.width / 2),
                node.rect.y.saturating_add(node.rect.height / 2),
            );
            let words = node
                .text_lines
                .iter()
                .map(|line| line.trim())
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
                .replace(char::is_control, " ");
            if action.is_none() && words.is_empty() {
                return None;
            }
            let kind = format!("{:?}", node.kind);
            let kind = kind
                .split(|character: char| !character.is_ascii_alphanumeric())
                .next()
                .unwrap_or_default();
            let rect = place(node.rect);
            // The runtime's own two actions are numbers no application
            // chose and nobody would recognise, so they go by name.
            let action = match action {
                None => "-".to_owned(),
                Some(kobo_ui::ActionId::BACK) => "back".to_owned(),
                Some(kobo_ui::ActionId::NOTICE) => "notice".to_owned(),
                Some(action) => action.0.to_string(),
            };
            let mut line = format!(
                "{kind} {},{},{},{} {action}",
                rect.x, rect.y, rect.width, rect.height
            );
            if !words.is_empty() {
                line.push(' ');
                line.push_str(&words);
            }
            Some(line)
        })
        .collect()
}

/// The line that ends an answer of more than one line.
const END: &str = ".";

/// The answer to a command that worked, as it is written to the socket:
/// `ok` with anything it has to say on the same line.
#[must_use]
pub fn answer_ok(said: &str) -> String {
    if said.is_empty() {
        "ok\n".to_owned()
    } else {
        format!("ok {said}\n")
    }
}

/// The answer to `screen`: `ok` and a heading, a line for each thing on the
/// screen, and a line with only a full stop so the reader of it knows the
/// screen was not cut short.
#[must_use]
pub fn answer_screen(heading: &str, lines: &[String]) -> String {
    let mut answer = answer_ok(heading);
    for line in lines {
        answer.push_str(line);
        answer.push('\n');
    }
    answer.push_str(END);
    answer.push('\n');
    answer
}

/// The answer to a command that was refused or failed.
#[must_use]
pub fn answer_error(sentence: &str) -> String {
    format!("error {}\n", sentence.replace(['\n', '\r'], " "))
}

/// Reads an answer back on the asking side: what to print when the command
/// worked, which may be nothing.
///
/// # Errors
///
/// Returns the session's own sentence when it refused, and a sentence of
/// this function's when the answer is not one the session writes, which is
/// what a connection cut off half way looks like.
pub fn read_answer(answer: &str) -> Result<String, String> {
    let cut_short = || "The reader's answer was cut short.".to_owned();
    let mut lines = answer.lines();
    let first = lines.next().ok_or_else(cut_short)?;
    if let Some(sentence) = first.strip_prefix("error ") {
        return Err(sentence.to_owned());
    }
    let said = if first == "ok" {
        ""
    } else {
        first.strip_prefix("ok ").ok_or_else(cut_short)?
    };
    let rest: Vec<&str> = lines.collect();
    let Some((last, body)) = rest.split_last() else {
        return Ok(said.to_owned());
    };
    if *last != END {
        return Err(cut_short());
    }
    let mut printed = said.to_owned();
    for line in body {
        printed.push('\n');
        printed.push_str(line);
    }
    Ok(printed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_protocol::KeyPress;

    const WIDTH: u32 = 1072;
    const HEIGHT: u32 = 1448;

    fn parsed(line: &str) -> Result<Command, String> {
        Command::parse(line, WIDTH, HEIGHT)
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("kobo-developer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("state/settings")).unwrap();
        root
    }

    #[test]
    fn the_mode_is_off_until_settings_has_written_on() {
        let root = scratch("switch");
        assert!(!enabled(&root));
        for (written, on) in [
            ("on", true),
            ("on\n", true),
            ("  on  ", true),
            ("off", false),
            ("", false),
            ("ON", false),
            ("on please", false),
            ("true", false),
            ("1", false),
        ] {
            std::fs::write(root.join(DEVELOPER_FILE), written).unwrap();
            assert_eq!(enabled(&root), on, "{written:?}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_switch_that_cannot_be_read_is_off() {
        let root = scratch("unreadable");
        std::fs::create_dir_all(root.join(DEVELOPER_FILE)).unwrap();
        assert!(!enabled(&root));
        assert!(!enabled(&root.join("nowhere")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_tap_is_one_point_inside_the_panel() {
        assert_eq!(parsed("tap 540,720"), Ok(Command::Tap { x: 540, y: 720 }));
        assert_eq!(parsed("  tap   0,0  "), Ok(Command::Tap { x: 0, y: 0 }));
        assert_eq!(
            parsed("tap 1071,1447"),
            Ok(Command::Tap { x: 1071, y: 1447 })
        );
        assert_eq!(
            parsed("tap 1072,10").unwrap_err(),
            "1072,10 is off the panel, which is 1072 by 1448."
        );
        assert!(parsed("tap 10,1448").unwrap_err().contains("off the panel"));
        for wrong in [
            "tap",
            "tap 5",
            "tap 5,",
            "tap ,5",
            "tap 5 6",
            "tap 5,6 7,8",
            "tap -5,6",
            "tap +5,6",
            "tap 5.0,6",
            "tap 5,6,7",
            "tap a,b",
            "tap 99999999999,5",
        ] {
            assert!(parsed(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_swipe_is_two_points_and_a_time_within_its_bounds() {
        assert_eq!(
            parsed("swipe 900,700 200,700"),
            Ok(Command::Swipe {
                from: (900, 700),
                to: (200, 700),
                millis: 300,
            })
        );
        assert_eq!(
            parsed("swipe 900,700 200,700 50"),
            Ok(Command::Swipe {
                from: (900, 700),
                to: (200, 700),
                millis: 50,
            })
        );
        assert!(parsed("swipe 900,700 200,700 5000").is_ok());
        assert_eq!(
            parsed("swipe 900,700 200,700 49").unwrap_err(),
            "A swipe takes 50 to 5000 milliseconds, and \"49\" is not in that range."
        );
        for wrong in [
            "swipe",
            "swipe 1,1",
            "swipe 1,1 2,2 5001",
            "swipe 1,1 2,2 fast",
            "swipe 1,1 2,2 300 4",
            "swipe 1,1 2000,2",
            "swipe 2000,1 2,2",
        ] {
            assert!(parsed(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn keys_are_named_one_to_sixteen_at_a_time() {
        assert_eq!(
            parsed("key h enter ctrl+backspace + shift+tab"),
            Ok(Command::Key(vec![
                Stroke {
                    key: Key::Character('h'),
                    held: KeyModifiers::NONE,
                },
                Stroke {
                    key: Key::Enter,
                    held: KeyModifiers::NONE,
                },
                Stroke {
                    key: Key::Backspace,
                    held: KeyModifiers {
                        control: true,
                        ..KeyModifiers::NONE
                    },
                },
                Stroke {
                    key: Key::Character('+'),
                    held: KeyModifiers::NONE,
                },
                Stroke {
                    key: Key::Tab,
                    held: KeyModifiers {
                        shift: true,
                        ..KeyModifiers::NONE
                    },
                },
            ]))
        );
        let sixteen = format!("key{}", " a".repeat(16));
        assert!(parsed(&sixteen).is_ok());
        let seventeen = format!("key{}", " a".repeat(17));
        assert_eq!(
            parsed(&seventeen).unwrap_err(),
            "key takes 1 to 16 keys, such as key h i enter."
        );
        for wrong in ["key", "key return", "key hyper+a", "key é", "key ctrl+"] {
            assert!(parsed(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn screen_takes_nothing_and_awake_takes_seconds_up_to_an_hour() {
        assert_eq!(parsed("screen"), Ok(Command::Screen));
        assert!(parsed("screen now").is_err());
        assert_eq!(parsed("awake 1"), Ok(Command::Awake(1)));
        assert_eq!(parsed("awake 3600"), Ok(Command::Awake(3600)));
        for wrong in [
            "awake",
            "awake 0",
            "awake 3601",
            "awake -5",
            "awake ten",
            "awake 5 5",
        ] {
            assert_eq!(
                parsed(wrong).unwrap_err(),
                "awake takes a number of seconds from 1 to 3600, such as awake 600.",
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_line_that_is_no_command_is_told_what_the_commands_are() {
        assert_eq!(
            parsed("").unwrap_err(),
            "Send one command: tap, swipe, key, screen or awake."
        );
        assert_eq!(
            parsed("press 5,5").unwrap_err(),
            "\"press\" is not a command. The commands are tap, swipe, key, screen and awake."
        );
        assert!(parsed("TAP 5,5").is_err());
    }

    #[test]
    fn a_tap_is_a_finger_down_and_up_at_the_same_point_sixty_milliseconds_apart() {
        assert_eq!(
            Command::Tap { x: 12, y: 34 }.contacts(),
            [
                (Duration::ZERO, TouchEvent::Down { x: 12, y: 34 }),
                (Duration::from_millis(60), TouchEvent::Up { x: 12, y: 34 }),
            ]
        );
    }

    #[test]
    fn a_swipe_moves_in_even_steps_and_lifts_where_it_ended() {
        let contacts = Command::Swipe {
            from: (900, 700),
            to: (100, 300),
            millis: 200,
        }
        .contacts();
        assert_eq!(contacts.len(), 12);
        assert_eq!(
            contacts[0],
            (Duration::ZERO, TouchEvent::Down { x: 900, y: 700 })
        );
        assert_eq!(
            contacts[1],
            (
                Duration::from_millis(20),
                TouchEvent::Move { x: 820, y: 660 }
            )
        );
        assert_eq!(
            contacts[10],
            (
                Duration::from_millis(20),
                TouchEvent::Move { x: 100, y: 300 }
            )
        );
        assert_eq!(
            contacts[11],
            (Duration::ZERO, TouchEvent::Up { x: 100, y: 300 })
        );
        let waited: Duration = contacts.iter().map(|(pause, _)| *pause).sum();
        assert_eq!(waited, Duration::from_millis(200));
        // The shortest swipe still moves before it lifts, or it would be a
        // tap that ended somewhere else.
        let shortest = Command::Swipe {
            from: (0, 0),
            to: (10, 0),
            millis: 50,
        }
        .contacts();
        assert_eq!(shortest.len(), 4);
        assert!(matches!(shortest[1].1, TouchEvent::Move { x: 5, y: 0 }));
    }

    #[test]
    fn a_plain_key_arrives_as_one_press_with_nothing_held() {
        assert_eq!(
            parsed("key a enter").unwrap().key_events(),
            [
                KeyEvent::Press(KeyPress::character('a')),
                KeyEvent::Press(KeyPress::plain(Key::Enter)),
            ]
        );
    }

    #[test]
    fn a_capital_and_a_shortcut_arrive_with_word_of_what_was_held_around_them() {
        let shift = KeyModifiers {
            shift: true,
            ..KeyModifiers::NONE
        };
        let alt = KeyModifiers {
            alt: true,
            ..KeyModifiers::NONE
        };
        assert_eq!(
            parsed("key A alt+tab").unwrap().key_events(),
            [
                KeyEvent::Held(shift),
                KeyEvent::Press(KeyPress {
                    key: Key::Character('A'),
                    modifiers: shift,
                    repeat: false,
                }),
                KeyEvent::Held(KeyModifiers::NONE),
                KeyEvent::Held(alt),
                KeyEvent::Press(KeyPress {
                    key: Key::Tab,
                    modifiers: alt,
                    repeat: false,
                }),
                KeyEvent::Held(KeyModifiers::NONE),
            ]
        );
    }

    #[test]
    fn commands_that_are_not_gestures_or_keys_send_no_input() {
        assert!(Command::Screen.contacts().is_empty());
        assert!(Command::Awake(60).contacts().is_empty());
        assert!(Command::Tap { x: 1, y: 1 }.key_events().is_empty());
        assert!(parsed("key a").unwrap().contacts().is_empty());
    }

    #[test]
    fn a_screen_is_described_one_line_for_each_thing_that_says_or_does_something() {
        use kobo_ui::{ActionId, Chrome, DisplayMetrics, Node, NodeId, Screen};
        let metrics = DisplayMetrics::default();
        let screen = Screen::new(
            7,
            vec![
                Node::Text {
                    id: NodeId(1),
                    text: "A line of words".to_owned(),
                    links: Vec::new(),
                },
                Node::Button {
                    id: NodeId(2),
                    action: ActionId(41),
                    label: "Open".to_owned(),
                    state: kobo_ui::ControlState::Enabled,
                    emphasis: kobo_ui::Emphasis::Normal,
                },
            ],
        );
        let layout = screen.layout_with(&metrics, &Chrome::default());
        let lines = describe(&layout, |rect| rect);
        let button = lines
            .iter()
            .find(|line| line.ends_with(" 41 Open"))
            .unwrap_or_else(|| panic!("no line for the button in {lines:?}"));
        assert!(button.starts_with("Button "), "{button}");
        let words = lines
            .iter()
            .find(|line| line.ends_with(" - A line of words"))
            .unwrap_or_else(|| panic!("no line for the words in {lines:?}"));
        // Kind, rectangle, action, then the words: four parts, the second
        // of them four numbers.
        let rect = words.split(' ').nth(1).unwrap();
        assert_eq!(rect.split(',').count(), 4, "{words}");
        assert!(rect.split(',').all(|number| number.parse::<i32>().is_ok()));
        // Moved to where the panel has it.
        let moved = describe(&layout, |rect| kobo_ui::Rect {
            x: rect.x + 1000,
            ..rect
        });
        let moved_button = moved
            .iter()
            .find(|line| line.ends_with(" 41 Open"))
            .unwrap();
        assert_ne!(moved_button, button);
        // Nothing on a line can pass for the end of the answer.
        assert!(lines.iter().all(|line| line != END && !line.contains('\n')));
    }

    #[test]
    fn an_answer_reads_back_as_what_was_said() {
        assert_eq!(read_answer(&answer_ok("")), Ok(String::new()));
        assert_eq!(
            read_answer(&answer_ok("awake for 600 seconds")),
            Ok("awake for 600 seconds".to_owned())
        );
        assert_eq!(read_answer(&answer_error(REFUSAL)), Err(REFUSAL.to_owned()));
        let lines = [
            "Button 1,2,3,4 5 Open".to_owned(),
            "Text 1,2,3,4 - Hi".to_owned(),
        ];
        assert_eq!(
            read_answer(&answer_screen("screen 7 of settings", &lines)),
            Ok("screen 7 of settings\nButton 1,2,3,4 5 Open\nText 1,2,3,4 - Hi".to_owned())
        );
    }

    #[test]
    fn an_answer_cut_off_half_way_is_not_taken_for_a_whole_one() {
        let whole = answer_screen("screen 7 of settings", &["Text 1,2,3,4 - Hi".to_owned()]);
        let cut = &whole[..whole.len() - 2];
        assert_eq!(
            read_answer(cut),
            Err("The reader's answer was cut short.".to_owned())
        );
        assert!(read_answer("").is_err());
        assert!(read_answer("okay").is_err());
    }
}
