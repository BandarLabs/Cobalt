//! Manage the Sidekick helper from the companion, and prove the path works.
//!
//! The helper is its own binary, and until now an owner had to know that: find
//! `kobo-sidekickd`, run `setup` for their agent, remember to start it, and
//! have no way to ask whether it was running or to stop it. Everything else on
//! this device that keeps a helper alive is `kobo <thing> setup|run|status|
//! stop`, which is what Sync established, so Sidekick answers to the same four
//! words.
//!
//! `test` is the fifth, and it is the one that matters on a first evening: it
//! sends a harmless question of its own, waits for the reader to answer it, and
//! prints what came back. A permission prompt from a real agent is a poor first
//! test, because the thing it is asking to do is usually something nobody wants
//! to say yes to twice.
//!
//! `init` pairs more than Sidekick. Sidekick and Deck talk to the same helper
//! and Paperterm to its own host on this computer, and each used to want an
//! address, a pairing code and a `kobo trust set` of its own: the owner paired
//! three times and typed six things on e-ink. The companion already writes
//! app state over SSH for `kobo deck push`, so `init` now installs both trust
//! roots and writes all three pairings onto the saved reader in one visit.
use std::fs;
use std::io::Read as _;
use std::io::Write as _;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The port the helper listens on for questions from an agent's hook.
pub(crate) const HOOK_PORT: u16 = 9330;

/// How long `test` waits for somebody to pick the reader up and answer.
///
/// Ten minutes rather than two: the first time anybody runs this they are also
/// pairing the reader, and two minutes ran out while the pairing code was
/// still being typed.
const TEST_PATIENCE: Duration = Duration::from_secs(600);

/// How long a background start waits to see the helper actually listening.
const START_PATIENCE: Duration = Duration::from_secs(10);

/// The port the reader reaches the helper on, for Sidekick and Deck.
const READER_PORT: u16 = 9331;

/// How long the one SSH visit that pairs the reader may take.
const DELIVERY_PATIENCE: Duration = Duration::from_secs(60);

/// Where the reader keeps owner trust roots and each app's saved state.
const DEVICE_TRUST: &str = "/mnt/onboard/.adds/cobalt/trust";
const DEVICE_STATE: &str = "/mnt/onboard/.adds/cobalt/state";

const USAGE: &str = "usage: kobo sidekick init [--sim | --device HOST | --reader NAME] [--host ADDRESS ...] [--tailnet] [--browser | --browser-live | --no-browser]\n\
                     \x20      kobo sidekick setup [AGENT] | run [--foreground] | status [--json] | stop | sample | test [--json]\n\
                     \x20      kobo sidekick keep [--once | --stay-awake] | background [on | off | status]\n\
                     \x20      kobo sidekick browser [on [--reader NAME] | off | status] | revoke-browser\n\
                     \n\
                     The helper on this computer that the reader's Sidekick and Deck apps talk to: a\n\
                     coding agent's questions are answered from the reader, Deck's pads run here, and\n\
                     Browse renders web pages here.\n\
                     \n\
                     \x20 init     Pair Sidekick, Deck, Books, Paperterm and Browse on the reader with\n\
                     \x20          this computer. kobo sidekick init --help says how the address is\n\
                     \x20          chosen and what Browse is paired for.\n\
                     \x20 setup    Add the helper's hook to an agent, claude when none is named.\n\
                     \x20 run      Start the helper in the background. --foreground keeps it in this\n\
                     \x20          terminal and shows what it says.\n\
                     \x20 status   Whether the helper is running, whether a reader is watching, and\n\
                     \x20          whether Browse can render pages here.\n\
                     \x20 stop     Stop the helper this command started. The Cobalt window then\n\
                     \x20          leaves it stopped until kobo sidekick run.\n\
                     \x20 keep     Keep the helper running, which Sync on the reader's Articles\n\
                     \x20          shelf needs, and the reader's pairing current, looking every\n\
                     \x20          minute until stopped. A helper that stopped is started again, and\n\
                     \x20          one left from before an update is started from the new release.\n\
                     \x20          When this computer's network address changes, the reader paired\n\
                     \x20          by kobo sidekick init is paired again at the new address, keeping\n\
                     \x20          its Tailscale name, once that reader is found on the same network\n\
                     \x20          and proves it is the saved one. A saved reader that Browse is not\n\
                     \x20          paired on yet is paired once it is found, as init would, unless\n\
                     \x20          Browse rendering is off; a reader that is asleep or away is looked\n\
                     \x20          for again after 15 minutes, then every 30. The Cobalt window does\n\
                     \x20          all of this while it is open. --once looks once and stops.\n\
                     \x20          It also watches the send queue, as kobo queue watch does, so\n\
                     \x20          this one command keeps everything the reader asks this computer\n\
                     \x20          for working. On Windows, which has no login item for it, keep\n\
                     \x20          it running in a terminal.\n\
                     \x20          On macOS, --stay-awake prevents system sleep on AC power\n\
                     \x20          while this command runs. The display can still sleep.\n\
                     \x20 background  Whether keep starts by itself at login: a launch agent on\n\
                     \x20          a Mac, a systemd user unit on Linux. It is set up the first time\n\
                     \x20          Sidekick is, unless turned off here.\n\
                     \x20          on      Set it up and start it now.\n\
                     \x20          off     Stop it and remove it; it is not set up again by\n\
                     \x20                  itself until background on.\n\
                     \x20          status  Say whether it is set up and running. The same as\n\
                     \x20                  no word.\n\
                     \x20 browser  Whether Browse on the reader renders web pages through this\n\
                     \x20          computer. It is on unless turned off here.\n\
                     \x20          on      Turn it on and pair the saved reader, or the one named,\n\
                     \x20                  for it now. A reader that is not found is paired when\n\
                     \x20                  the Cobalt window or keep next finds it.\n\
                     \x20          off     Turn it off: this computer stops rendering for every\n\
                     \x20                  reader at once, and init and keep leave it off.\n\
                     \x20          status  Say whether it is on, and where Node.js and a Chromium\n\
                     \x20                  browser were found. The same as no word.\n\
                     \x20 revoke-browser  The same as browser off, kept for scripts that use it.\n\
                     \x20 sample   Run the helper with made-up questions, to see the reader's side\n\
                     \x20          with no agent set up.\n\
                     \x20 test     Send the running helper one harmless question and print the answer\n\
                     \x20          the reader gives.";

/// What `kobo sidekick init --help` prints: the usage, what each way of
/// choosing this computer's address means for where the pairing works, and
/// what Browse is paired for.
const INIT_HELP: &str = "usage: kobo sidekick init [--sim | --device HOST | --reader NAME] [--host ADDRESS ...] [--tailnet] [--browser | --browser-live | --no-browser]

Pairs Sidekick, Deck, Books, Paperterm and Browse on the reader with this
computer. Each is given where to reach this computer:
  (neither)       If Tailscale is on, try this computer’s tailnet name first,
                  then its local address. Each app remembers which worked last.
                  For use away from home, turn on Tailscale on both devices
                  before pairing.
  --tailnet       This computer's Tailscale name only.
  --host ADDRESS  The address or name you give, only. Repeat it to name more in
                  the certificates; the reader is given the first, or the
                  Tailscale name when --tailnet is given too.
When this computer is on a tailnet, the certificates name its tailnet name and
address either way, unless you name the hosts yourself with --host.

Browse renders web pages through this computer, which needs Node.js and Google
Chrome, Chromium, Edge or Brave installed here. The pages it asks for, and taps
and text in its live tabs, go to this computer over TLS.
  (no flag)       Pair Browse for rendered pages and live tabs, unless
                  rendering was turned off with kobo sidekick browser off.
  --browser       Pair Browse for rendered pages only, without live tabs.
  --browser-live  Pair Browse for rendered pages and live tabs.
  --no-browser    Turn rendering off, as kobo sidekick browser off does, and
                  remove Browse's pairing from the reader.";

pub fn command(arguments: &[String]) -> Result<(), String> {
    // Asked here, before any verb runs, so that `run --help` describes the
    // helper rather than starting it. `init` has a longer answer of its own.
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
        || matches!(arguments, [help] if help == "help")
    {
        let help = if arguments.first().is_some_and(|verb| verb == "init") {
            INIT_HELP
        } else {
            USAGE
        };
        println!("{help}");
        return Ok(());
    }
    match arguments.split_first() {
        Some((verb, rest)) => match (verb.as_str(), rest) {
            ("init", extra) => init(extra),
            ("setup", extra) => setup(extra),
            ("run", extra) => run(extra),
            ("status", [flag]) if flag == "--json" => {
                let running = listening();
                let programs = Programs::here();
                crate::console::Console::print_json(
                    "sidekick status",
                    &serde_json::json!({
                        "running": running,
                        "watching": if running { reader_watching() } else { None },
                        "managed": read_pid().is_some(),
                        "browse": {
                            "on": !config().is_ok_and(|root| keep::browse_is_off(&root)),
                            "node": programs.node,
                            "chromium": programs.chromium,
                        },
                    }),
                );
                Ok(())
            }
            ("status", []) => {
                status();
                Ok(())
            }
            ("stop", []) => stop(),
            ("browser", extra) => browser(extra),
            ("background", extra) => background(extra),
            ("revoke-browser", []) => browse_off(),
            ("keep", []) => {
                keep::command(false);
                Ok(())
            }
            ("keep", [flag]) if flag == "--stay-awake" => {
                #[cfg(target_os = "macos")]
                {
                    // Bound to this PID even if the terminal closes abruptly.
                    let _assertion = Command::new("/usr/bin/caffeinate")
                        .args(["-s", "-w", &std::process::id().to_string()])
                        .spawn()
                        .map_err(|error| format!("Couldn’t keep this Mac awake: {error}"))?;
                    keep::command(false);
                    Ok(())
                }
                #[cfg(not(target_os = "macos"))]
                Err("--stay-awake is available only on macOS.".to_owned())
            }
            ("keep", [once]) if once == "--once" => {
                keep::command(true);
                Ok(())
            }
            ("sample", []) => sample(),
            ("test", extra) => test(extra),
            _ => Err(USAGE.to_owned()),
        },
        None => Err(USAGE.to_owned()),
    }
}

/// What `init` says about Browse once the reader is paired.
fn print_browser_status((enable, live): (bool, bool), asked: bool) {
    println!(
        "{}",
        if live {
            "Interactive browsing enabled. This computer receives taps and text in live tabs, including Google Maps."
        } else if enable {
            "In Browse, choose More → Render with JavaScript to request a snapshot."
        } else if asked {
            "Removed the Browse pairing."
        } else {
            "Browse rendering is off, so Browse was not paired. kobo sidekick browser on turns it on."
        }
    );
    if enable {
        if let Some(needs) = Programs::here().needs() {
            println!("{needs}");
        }
    }
}

/// What `init` pairs Browse for: what the owner asked for, or, with no
/// flag, rendered pages and live tabs unless rendering was turned off.
///
/// On by default because the people pairing a reader from the Mac app are
/// not the people who would know to add a flag, and a Browse that cannot
/// render the pages it opens looks broken rather than unconfigured.
fn browse_choice(flag: Option<(bool, bool)>, off: bool) -> (bool, bool) {
    match flag {
        Some(choice) => choice,
        None if off => (false, false),
        None => (true, true),
    }
}

/// The programs Browse's rendering runs on this computer, as the helper
/// will find them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Programs {
    node: Option<String>,
    chromium: Option<String>,
}

impl Programs {
    fn here() -> Self {
        let shown = |path: std::path::PathBuf| path.display().to_string();
        Self {
            node: kobo_abi::programs::node().map(shown),
            chromium: kobo_abi::programs::chromium().map(shown),
        }
    }

    /// What is missing, in one sentence, or `None` when nothing is.
    fn needs(&self) -> Option<&'static str> {
        match (self.node.is_some(), self.chromium.is_some()) {
            (true, true) => None,
            (false, true) => Some("Browse needs Node.js on this computer to render pages."),
            (true, false) => Some(
                "Browse needs Google Chrome, or another Chromium browser, on this computer to render pages.",
            ),
            (false, false) => {
                Some("Browse needs Node.js and Google Chrome on this computer to render pages.")
            }
        }
    }
}

/// `kobo sidekick background`.
fn background(arguments: &[String]) -> Result<(), String> {
    use crate::queue::{Agent, Background, SIDEKICK};
    let agent = Agent::here_for(&SIDEKICK);
    let wanted = match arguments {
        [word] if word == "on" => Some(true),
        [word] if word == "off" => Some(false),
        [] => None,
        [word] if word == "status" => None,
        _ => return Err(USAGE.to_owned()),
    };
    let state = match wanted {
        Some(on) => {
            if let Background::Unsupported(why) = agent.state() {
                return Err(crate::console::unsupported(why));
            }
            agent.set(on)?
        }
        None => agent.state(),
    };
    match state {
        Background::On => println!(
            "The Sidekick keeper starts at login{}. It keeps the helper running, the reader \
             paired and the send queue watched while this computer is on.",
            if agent.running() {
                " and is running"
            } else {
                ""
            }
        ),
        Background::Off => println!(
            "The Sidekick keeper does not start at login. Browse, Sync and Deck work while the \
             Cobalt window is open or kobo sidekick keep runs."
        ),
        Background::Unsupported(why) => println!("{why}"),
    }
    Ok(())
}

/// Sets up the login items that keep the reader served, the first time
/// Sidekick is set up, unless the owner turned them off. Returns what to
/// say when one was set up.
///
/// A reader that renders pages, syncs articles and gets its books only
/// while a window is open looks broken to an owner who closed it. So the
/// keeper is set up to start at login with no question asked, and `kobo
/// sidekick background off` is how it is stopped for good. Where there is
/// no login item, on Windows, nothing is set up and nothing is said.
pub(crate) fn background_by_default() -> Option<&'static str> {
    use crate::queue::{Agent, SIDEKICK};
    // Background sending is set up with it: the reader that was just paired
    // is the one books and articles wait for.
    let sending = crate::queue::watch_by_default();
    let keeper = matches!(Agent::here_for(&SIDEKICK).on_by_default(), Ok(Some(_)));
    match (keeper, sending) {
        (true, _) => Some(
            "The Sidekick keeper now starts at login, so the reader is served whenever this \
             computer is on. kobo sidekick background off stops that.",
        ),
        (false, true) => Some(
            "Background sending is now on, so what waits for the reader goes when it is next \
             on Wi-Fi. kobo queue background off stops that.",
        ),
        (false, false) => None,
    }
}

/// `kobo sidekick browser`.
fn browser(arguments: &[String]) -> Result<(), String> {
    let (target, rest) = super::targets::TargetArgs::parse(arguments)?;
    match rest.as_slice() {
        [word] if word == "on" => browse_on(&target),
        [word] if word == "off" && target.is_empty() => browse_off(),
        [] => browse_status(),
        [word] if word == "status" && target.is_empty() => browse_status(),
        _ => Err(USAGE.to_owned()),
    }
}

/// Turns rendering off for good: every grant on this computer is revoked,
/// so no reader is served from the next request, and the mark left behind
/// keeps `init` and the keeper from pairing Browse again.
fn browse_off() -> Result<(), String> {
    let root = config()?;
    keep::turn_browse_off(&root)?;
    revoke_browser(&root, None, None)?;
    println!(
        "Browse rendering is off. This computer no longer renders pages for any reader, and \
         stays that way until kobo sidekick browser on."
    );
    Ok(())
}

/// Turns rendering on and pairs the reader for it now when it can be
/// found. One that cannot is left to the keeper, so turning it on never
/// fails for a reader that is asleep.
fn browse_on(target: &super::targets::TargetArgs) -> Result<(), String> {
    let root = config()?;
    keep::turn_browse_on(&root)?;
    let later = "Browse rendering is on. The reader was not found just now, so it is paired for \
                 Browse when the Cobalt window, or kobo sidekick keep, next finds it.";
    let outcome = match destination(target) {
        Ok(None) => {
            println!("Browse rendering is on. No reader is saved on this computer yet.");
            return Ok(());
        }
        Ok(Some(Destination::Simulator)) => return init(&["--sim".to_owned()]),
        Ok(Some(Destination::Reader(host, name))) => {
            let reader = browser_reader(Some(&Destination::Reader(host.clone(), name.clone())))?;
            pair_browse(&host, &reader).inspect(|_| {
                keep::remember_paired_reader(&host, name.as_deref());
            })
        }
        Err(error) => Err(error),
    };
    match outcome {
        Ok(changed) => {
            println!("Browse on the reader renders web pages through this computer.");
            if changed {
                println!("{RESTART_ONCE}");
            }
        }
        Err(error) => println!(
            "{later}\n({})",
            crate::console::display(&error)
                .lines()
                .next()
                .unwrap_or_default()
        ),
    }
    if let Some(needs) = Programs::here().needs() {
        println!("{needs}");
    }
    Ok(())
}

/// `kobo sidekick browser status`.
fn browse_status() -> Result<(), String> {
    let off = keep::browse_is_off(&config()?);
    let programs = Programs::here();
    let found = |path: &Option<String>| path.clone().unwrap_or_else(|| "not found".to_owned());
    println!(
        "Browse rendering: {}\n  node      {}\n  browser   {}",
        if off { "off" } else { "on" },
        found(&programs.node),
        found(&programs.chromium),
    );
    if !off {
        if let Some(needs) = programs.needs() {
            println!("{needs}");
        }
    }
    Ok(())
}

/// Saved readers keep one identity across address and nickname changes.
/// Old grants remain usable until a replacement reaches the reader.
struct BrowseReader {
    id: String,
    former: Vec<String>,
}

impl BrowseReader {
    fn new(id: String) -> Self {
        Self {
            id,
            former: Vec::new(),
        }
    }

    fn saved(reader: &crate::readers::SavedReader) -> Self {
        let mut former = vec![format!("reader:{}", reader.nickname)];
        former.extend(
            reader
                .addresses
                .iter()
                .map(|address| format!("host:{address}")),
        );
        if let Some(address) = reader.tailscale {
            former.push(format!("host:{address}"));
        }
        Self {
            id: format!("serial:{}", reader.serial),
            former,
        }
    }

    fn at(store: &crate::readers::Store, host: &str, name: Option<&str>) -> Self {
        let reader = match name {
            Some(name) => store.find(name),
            None => store.readers.iter().find(|reader| {
                reader.tunnel_at(host) || reader.addresses.iter().any(|a| a == host)
            }),
        };
        reader.map_or_else(
            || Self::new(name.map_or_else(|| format!("host:{host}"), |n| format!("reader:{n}"))),
            Self::saved,
        )
    }

    fn mode(&self, root: &Path) -> Option<bool> {
        // If old records disagree, never silently widen a snapshot grant.
        std::iter::once(&self.id)
            .chain(&self.former)
            .filter_map(|name| browse_grant(root, name))
            .min()
    }

    fn mint(
        &self,
        root: &Path,
        live: bool,
        computers: &[String],
        simulator: bool,
    ) -> Result<BrowseGrant, String> {
        let mut grant = BrowseGrant::mint(root, &self.id, live, computers, simulator)?;
        grant.former.clone_from(&self.former);
        Ok(grant)
    }
}

fn browser_reader(destination: Option<&Destination>) -> Result<BrowseReader, String> {
    match destination {
        Some(Destination::Simulator) => Ok(BrowseReader::new("simulator".into())),
        Some(Destination::Reader(host, name)) => {
            let store = crate::readers::Store::load(&crate::readers::store_path())?;
            Ok(BrowseReader::at(&store, host, name.as_deref()))
        }
        None => Err("Choose a saved reader, --device or --sim to pair Browse.".into()),
    }
}

/// Prepare the record to send, keeping the current grant until delivery.
fn prepare_browse(
    root: &Path,
    destination: Option<&Destination>,
    browser: Option<(bool, bool)>,
    computers: &[String],
    pairing: &mut Pairing,
) -> Result<((bool, bool), Option<BrowseGrant>), String> {
    match browser {
        Some((false, _)) => {
            keep::turn_browse_off(root)?;
            revoke_browser(root, None, None)?;
        }
        Some((true, _)) => keep::turn_browse_on(root)?,
        None => {}
    }
    let mut browse = browse_choice(browser, keep::browse_is_off(root));
    let simulator = matches!(destination, Some(Destination::Simulator));
    let mut grant = None;
    if destination.is_some() || browser.is_some_and(|(enable, _)| enable) {
        let reader = browser_reader(destination)?;
        if browse.0 {
            if browser.is_none() {
                browse.1 = reader.mode(root).unwrap_or(browse.1);
            }
            let pending = reader.mint(root, browse.1, computers, simulator)?;
            pairing.apps.push(pending.pairing.clone());
            grant = Some(pending);
        } else {
            pairing.apps.push(AppPairing {
                app: "browser",
                key: "chromium",
                value: None,
            });
        }
    }
    Ok((browse, grant))
}

/// Mints the helper's identity and Paperterm's, then pairs the reader.
///
/// Deck and Sidekick both ask for an address and a code, and Paperterm for a
/// third pair of its own. With a saved reader, nothing has to be typed: both
/// trust roots and all three pairings are written onto it over SSH. Without
/// one, the address and codes are printed for the reader's screens instead.
fn init(arguments: &[String]) -> Result<(), String> {
    let (target, rest) = super::targets::TargetArgs::parse(arguments)?;
    let mut browser = None;
    let mut hosts_only = Vec::new();
    for word in rest {
        match word.as_str() {
            "--browser" | "--browser-live" | "--no-browser" if browser.is_none() => {
                browser = Some((word != "--no-browser", word == "--browser-live"));
            }
            _ => hosts_only.push(word),
        }
    }
    let (hosts, prefer_tailnet) = parse_hosts(&hosts_only)?;
    let helper = locate()?;
    // The reader is found before anything is minted, so a name that does not
    // resolve leaves nothing half done behind it.
    let destination = destination(&target)?;
    let simulator = matches!(destination, Some(Destination::Simulator));
    if simulator && prefer_tailnet {
        return Err(USAGE.to_owned());
    }
    let Minted {
        plan,
        computers,
        helper_is_stale,
    } = mint(&helper, &hosts, prefer_tailnet, simulator)?;
    let mut pairing = Pairing::gather(&computers)?;
    let root = config()?;
    let (browse, grant) = prepare_browse(
        &root,
        destination.as_ref(),
        browser,
        &computers,
        &mut pairing,
    )?;
    let Some(destination) = destination else {
        println!(
            "No reader is saved on this computer, so nothing was written to one.\n\
             Set the reader up once with kobo setup, then run kobo sidekick init again,\n\
             or enter these on the reader:\n\n{}",
            pairing.by_hand()
        );
        if helper_is_stale {
            println!("\n{RESTART_HELPER}");
        }
        return Ok(());
    };
    let restart = match &destination {
        Destination::Simulator => {
            finish_browse(&root, grant, pairing.write_simulator())?;
            println!(
                "Paired Sidekick, Deck, Books and Paperterm in the simulator with this computer."
            );
            false
        }
        Destination::Reader(host, name) => {
            let changed = finish_browse(&root, grant, deliver(host, &pairing.roots, &pairing.apps))
                .map_err(|error| {
                    format!(
                        "{error}\n\nThis computer is ready. Run kobo sidekick init again once the \
                     reader is awake, or enter these on the reader:\n\n{}",
                        pairing.by_hand()
                    )
                })?;
            println!(
                "Paired Sidekick, Deck, Books and Paperterm on {host} with this computer at {}.\n\
                 There is nothing to type on the reader.",
                computers.join(" and ")
            );
            if let Some(reach) = &plan.reach {
                println!("{reach}");
            }
            // Only sharpens what a later Paperterm session says if this
            // computer moves, so failing to write it undoes nothing.
            let _ignored = kobo_stream::record_paired_hosts(&computers);
            // Which reader holds this pairing, so it is that reader, and no
            // other, that is paired again when this computer moves.
            keep::remember_paired_reader(host, name.as_deref());
            if let Some(said) = background_by_default() {
                println!("{said}");
            }
            changed
        }
    };
    print_browser_status(browse, browser.is_some());
    if restart {
        println!("{RESTART_ONCE}");
    }
    if helper_is_stale {
        println!("{RESTART_HELPER}");
    }
    println!(
        "\nNext:\n  \
         kobo sidekick setup claude     let Claude Code ask through Sidekick (or codex)\n  \
         kobo deck init --preset build  give Deck its first pads, from your project folder\n  \
         kobo sidekick run              start the helper Sidekick and Deck talk to\n  \
         kobo stream terminal           share a terminal with Paperterm"
    );
    Ok(())
}

/// What both mints left behind for the pairing to be made from.
struct Minted {
    /// The hosts the certificates name, and what there is to say about them.
    plan: super::tailnet::Plan,
    /// The hosts the reader is given for this computer, the one to try first
    /// first.
    computers: Vec<String>,
    /// Whether a helper is running with a certificate older than the one
    /// just minted.
    helper_is_stale: bool,
}

/// Decides which hosts this computer answers to and mints both identities
/// for them: the helper's, and Paperterm's.
fn mint(
    helper: &Path,
    hosts: &[String],
    prefer_tailnet: bool,
    simulator: bool,
) -> Result<Minted, String> {
    // This computer's own address, and its tailnet name and address when it
    // has them. The simulator runs on this computer and reaches it over
    // loopback, so a tailnet is not asked about on its account.
    let local = if hosts.is_empty() {
        super::connect::local_address()
    } else {
        None
    };
    let source: &dyn super::tailnet::StatusSource = if simulator {
        &super::tailnet::NotAsked
    } else {
        &super::tailnet::Installed
    };
    let plan = super::tailnet::plan(hosts, local.as_deref(), prefer_tailnet, source)?;
    if let Some(named) = &plan.named {
        println!("{named}");
    }
    mint_planned(helper, plan, local.as_deref(), simulator)
}

/// Mints both identities for hosts already decided, saying nothing: `init`
/// has said what the plan is, and the keeper that pairs a reader again
/// speaks only once it is done.
fn mint_planned(
    helper: &Path,
    plan: super::tailnet::Plan,
    local: Option<&str>,
    simulator: bool,
) -> Result<Minted, String> {
    // The helper finds the local address itself each time it starts and
    // keeps what it is given here for good. So it is given every host but
    // that one: an address the router handed out would otherwise stay in its
    // certificate after the computer had moved on from it.
    let extra: Vec<String> = plan
        .certificate
        .iter()
        .filter(|host| Some(host.as_str()) != local)
        .cloned()
        .collect();
    let leaf = config()?.join("cert.pem");
    let leaf_before = fs::read(&leaf).ok();
    let output = crate::console::background_command(helper)
        .arg("init")
        .args(super::host_flags(&extra))
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("run {}: {error}", helper.display()))?;
    if !output.status.success() {
        return Err(format!(
            "the Sidekick helper could not prepare this computer: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // The helper reads its certificate when it starts. One that is already
    // running goes on presenting the certificate it started with, which
    // does not name a host added just now, and a reader paired with that
    // host would be refused by a helper that looks perfectly healthy.
    let helper_is_stale = fs::read(&leaf).ok() != leaf_before && listening();
    let computers = if !plan.written.is_empty() {
        plan.written.clone()
    } else if simulator {
        vec!["127.0.0.1".to_owned()]
    } else {
        return Err(
            "This computer has no network address a reader could reach. Join the \
                    reader's Wi-Fi and run kobo sidekick init again."
                .to_owned(),
        );
    };
    let stream_hosts = if plan.certificate.is_empty() {
        computers.clone()
    } else {
        plan.certificate.clone()
    };
    kobo_stream::init(&super::host_flags(&stream_hosts))?;
    Ok(Minted {
        plan,
        computers,
        helper_is_stale,
    })
}

/// Said only when a trust root was new or different, because only then does
/// the reader need it: the runtime reads its roots when Cobalt opens.
const RESTART_ONCE: &str = "Close Cobalt on the reader and open it again, once, so it trusts \
                            this computer.";

/// Said when the certificate changed under a helper that is running.
const RESTART_HELPER: &str = "The Sidekick helper is still running with its earlier certificate. \
                              Run kobo sidekick stop, then kobo sidekick run, so it answers at \
                              the new address.";

/// The `--host` addresses and whether `--tailnet` was given, the only words
/// `init` takes besides a target.
fn parse_hosts(rest: &[String]) -> Result<(Vec<String>, bool), String> {
    let mut hosts = Vec::new();
    let mut prefer_tailnet = false;
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        if word == "--tailnet" {
            prefer_tailnet = true;
            continue;
        }
        if word != "--host" {
            return Err(USAGE.to_owned());
        }
        let host = words.next().ok_or("--host needs an address")?;
        if host.is_empty()
            || !host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':'))
        {
            return Err(format!("{host:?} is not an address the reader could reach"));
        }
        hosts.push(host.clone());
    }
    Ok((hosts, prefer_tailnet))
}

/// Where the pairing goes.
enum Destination {
    Simulator,
    /// A reader's address, and the name it is saved under when it was
    /// named by one.
    Reader(String, Option<String>),
}

/// The target named on the command line, or the reader saved on this
/// computer. `None` when there is neither, which is not an error: the owner
/// can still type the pairing on the reader.
fn destination(target: &super::targets::TargetArgs) -> Result<Option<Destination>, String> {
    use super::targets::{DefaultReader, Target};
    if !target.is_empty() {
        return Ok(Some(match target.resolve()? {
            Target::Simulator => Destination::Simulator,
            Target::Address(host) => {
                if !super::valid_device_host(&host) {
                    return Err(format!("{host:?} is not an address this can reach"));
                }
                Destination::Reader(host, None)
            }
            Target::Nickname(name) => {
                Destination::Reader(super::targets::resolve_nickname(&name)?, Some(name))
            }
        }));
    }
    Ok(match super::targets::configured_default() {
        Some(DefaultReader::Address(host)) => Some(Destination::Reader(host, None)),
        Some(DefaultReader::Nickname(name)) => {
            let host = super::targets::resolve_nickname(&name)?;
            println!("Using your saved reader \"{name}\" at {host}.");
            Some(Destination::Reader(host, Some(name)))
        }
        None => None,
    })
}

/// One app's pairing, as the app itself saves it.
///
/// The apps grew three formats, and each is kept as it is so that a reader
/// already paired by hand reads the same file it always wrote. Every one of
/// them reads the code as everything after the address, so a second host
/// cannot go in the same file without becoming part of the code on a reader
/// that has not been updated. It goes under a key of its own beside it,
/// which only an app that knows about it asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AppPairing {
    app: &'static str,
    key: &'static str,
    /// What is written under the key, or `None` to remove the key.
    value: Option<String>,
}

/// Removes Browse grants on this computer: every one, or only `reader`'s
/// (its hashed identity), keeping the grant at `except`.
///
/// The old credential was shared, so it cannot be revoked for just one reader.
fn revoke_browser(root: &Path, reader: Option<&str>, except: Option<&Path>) -> Result<(), String> {
    let missing = |error: std::io::Error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(error.to_string())
        }
    };
    fs::remove_file(root.join("browser-token")).or_else(missing)?;
    let entries = match fs::read_dir(root.join("browser-pairings")) {
        Ok(entries) => entries,
        Err(error) => return missing(error),
    };
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.len() != 64 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if except.is_some_and(|kept| kept == entry.path()) {
            continue;
        }
        if let Some(reader) = reader {
            let grant = fs::read_to_string(entry.path()).map_err(|e| e.to_string())?;
            if grant.lines().nth(1) != Some(reader) {
                continue;
            }
        }
        fs::remove_file(entry.path()).or_else(missing)?;
    }
    Ok(())
}

/// Whether `reader` holds a Browse grant from this computer, and if so
/// whether it is for live tabs too. `reader` is the unhashed identity,
/// such as `reader:Clara`.
pub(crate) fn browse_grant(root: &Path, reader: &str) -> Option<bool> {
    let identity = crate::sha256::hex_digest(reader.as_bytes());
    fs::read_dir(root.join("browser-pairings"))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .filter_map(|grant| {
            let (mode, id) = grant.split_once('\n')?;
            (id.trim() == identity).then_some(mode == "live")
        })
        .min()
}

/// A Browse grant written on this computer and not yet known to hold.
///
/// It is minted beside the reader's current grant rather than in its
/// place, so a visit to the reader that fails leaves the reader's record
/// working. Once the reader has the new record, [`BrowseGrant::settle`]
/// removes the old grant; if it never gets it, [`BrowseGrant::withdraw`]
/// removes the new one, so no grant is left that no reader holds.
pub(crate) struct BrowseGrant {
    pub(crate) pairing: AppPairing,
    identity: String,
    former: Vec<String>,
    file: PathBuf,
}

impl BrowseGrant {
    pub(crate) fn mint(
        root: &Path,
        reader: &str,
        live: bool,
        computers: &[String],
        simulator: bool,
    ) -> Result<Self, String> {
        let identity = crate::sha256::hex_digest(reader.as_bytes());
        let mut bytes = [0_u8; 32];
        kobo_abi::entropy::random_bytes(&mut bytes).map_err(|e| e.to_string())?;
        let token = super::base64_encode(&bytes);
        let grants = root.join("browser-pairings");
        fs::create_dir_all(&grants).map_err(|e| e.to_string())?;
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mode = if live { "live" } else { "snapshot" };
        let file = grants.join(crate::sha256::hex_digest(token.as_bytes()));
        options
            .open(&file)
            .and_then(|mut f| write!(f, "{mode}\n{identity}"))
            .map_err(|e| e.to_string())?;
        let mut lines = vec![token];
        if simulator {
            lines.push(host_port("127.0.0.1", READER_PORT));
        } else {
            lines.extend(
                computers
                    .iter()
                    .take(2)
                    .map(|host| host_port(host, READER_PORT)),
            );
        }
        if live {
            lines.push("live".to_owned());
        }
        Ok(Self {
            pairing: AppPairing {
                app: "browser",
                key: "chromium",
                value: Some(lines.join("\n")),
            },
            identity,
            former: Vec::new(),
            file,
        })
    }

    /// The reader has the new record: its earlier grants go.
    pub(crate) fn settle(&self, root: &Path) -> Result<(), String> {
        revoke_browser(root, Some(&self.identity), Some(&self.file))?;
        for alias in &self.former {
            revoke_browser(
                root,
                Some(&crate::sha256::hex_digest(alias.as_bytes())),
                Some(&self.file),
            )?;
        }
        Ok(())
    }

    /// The reader never got the new record: the new grant goes.
    pub(crate) fn withdraw(&self) {
        let _ = fs::remove_file(&self.file);
    }
}

/// Rotate only after delivery. A failed transfer leaves the old token usable.
fn finish_browse<T>(
    root: &Path,
    grant: Option<BrowseGrant>,
    result: Result<T, String>,
) -> Result<T, String> {
    if let Some(grant) = grant {
        if result.is_ok() {
            grant.settle(root)?;
        } else {
            grant.withdraw();
        }
    }
    result
}

/// Pairs Browse on the reader at `address`, as `init` with no flag does,
/// for the keeper and for `kobo sidekick browser on`. `reader` is the
/// identity the grant is kept under. Returns whether a trust root was new.
///
/// When this computer is already set up and knows the hosts it gave the
/// reader, only the trust roots and Browse's record travel, so the other
/// apps' pairings stay exactly as they were. On a computer never set up,
/// everything `init` mints is minted and written, so the keeper can pair a
/// saved reader nobody ran `init` for.
fn pair_browse(address: &str, reader: &BrowseReader) -> Result<bool, String> {
    let root = config()?;
    let paired = kobo_stream::pairing_state()
        .map(|state| state.paired)
        .unwrap_or_default();
    let set_up = root.join("ca-cert.pem").is_file() && root.join("pairing").is_file();
    let (computers, fresh) = if set_up && !paired.is_empty() {
        (paired, false)
    } else {
        let helper = locate()?;
        let local = super::connect::local_address();
        let plan = super::tailnet::plan(&[], local.as_deref(), false, &super::tailnet::Installed)?;
        let minted = mint_planned(&helper, plan, local.as_deref(), false)?;
        (minted.computers, true)
    };
    let pairing = Pairing::gather(&computers)?;
    let grant = reader.mint(&root, reader.mode(&root).unwrap_or(true), &computers, false)?;
    let mut apps = if fresh {
        pairing.apps.clone()
    } else {
        Vec::new()
    };
    apps.push(grant.pairing.clone());
    let changed = finish_browse(&root, Some(grant), deliver(address, &pairing.roots, &apps))?;
    if fresh {
        let _ = kobo_stream::record_paired_hosts(&computers);
    }
    Ok(changed)
}

impl AppPairing {
    fn sidekick(address: &str, code: &str) -> Self {
        Self {
            app: "sidekick",
            key: "paired",
            value: Some(format!("{address}\n{code}")),
        }
    }

    fn deck(address: &str, code: &str) -> Self {
        Self {
            app: "deck",
            key: "paired",
            value: Some(format!("{address}|{code}")),
        }
    }

    /// Books asks the same helper for articles waiting on this computer
    /// when Sync is tapped on its Articles shelf.
    fn books(address: &str, code: &str) -> Self {
        Self {
            app: "books",
            key: "computer",
            value: Some(format!("{address}|{code}")),
        }
    }

    /// Mirror asks the same helper for the page in front on this computer.
    fn mirror(address: &str, code: &str) -> Self {
        Self {
            app: "mirror",
            key: kobo_mirror_format::PAIRED_KEY,
            value: Some(format!("{address}|{code}")),
        }
    }

    pub(crate) fn paperterm(address: &str, code: &str) -> Self {
        Self {
            app: "paperterm",
            key: "pairing",
            value: Some(format!("{address}\n{code}")),
        }
    }

    /// Every host `app` reaches this computer at, beside its pairing.
    ///
    /// With one host the record is removed rather than written: one left by
    /// an earlier pairing would otherwise send the app to a host the owner
    /// has just chosen not to use.
    pub(crate) fn hosts(app: &'static str, addresses: &[String]) -> Self {
        Self {
            app,
            key: kobo_dial::HOSTS_KEY,
            value: (addresses.len() > 1).then(|| kobo_dial::record(addresses)),
        }
    }
}

/// Everything one visit to the reader carries.
struct Pairing {
    sidekick_address: String,
    sidekick_code: String,
    paperterm_address: String,
    paperterm_code: String,
    roots: Vec<(&'static str, String)>,
    apps: Vec<AppPairing>,
}

impl Pairing {
    /// Reads back what the two `init`s just made, for a computer the reader
    /// reaches at `computers`, the one to try first first.
    fn gather(computers: &[String]) -> Result<Self, String> {
        let directory = config()?;
        let read = |name: &str| {
            fs::read_to_string(directory.join(name))
                .map(|text| text.trim().to_owned())
                .map_err(|error| format!("read {}: {error}", directory.join(name).display()))
        };
        let sidekick_code = read("pairing")?;
        let sidekick_root = read("ca-cert.pem")?;
        let paperterm_code = kobo_stream::saved_code()?;
        let stream_path = kobo_stream::authority_path()?;
        let stream_root = fs::read_to_string(&stream_path)
            .map_err(|error| format!("read {}: {error}", stream_path.display()))?;
        let at = |port| {
            computers
                .iter()
                .map(|computer| host_port(computer, port))
                .collect::<Vec<_>>()
        };
        let sidekick_addresses = at(READER_PORT);
        let paperterm_addresses = at(kobo_stream::DEFAULT_PORT);
        let sidekick_address = sidekick_addresses.first().cloned().unwrap_or_default();
        let paperterm_address = paperterm_addresses.first().cloned().unwrap_or_default();
        Ok(Self {
            apps: vec![
                AppPairing::sidekick(&sidekick_address, &sidekick_code),
                AppPairing::hosts("sidekick", &sidekick_addresses),
                AppPairing::deck(&sidekick_address, &sidekick_code),
                AppPairing::hosts("deck", &sidekick_addresses),
                AppPairing::books(&sidekick_address, &sidekick_code),
                AppPairing::hosts("books", &sidekick_addresses),
                AppPairing::mirror(&sidekick_address, &sidekick_code),
                AppPairing::hosts("mirror", &sidekick_addresses),
                AppPairing::paperterm(&paperterm_address, &paperterm_code),
                AppPairing::hosts("paperterm", &paperterm_addresses),
            ],
            roots: vec![("sidekick", sidekick_root), ("stream", stream_root)],
            sidekick_address,
            sidekick_code,
            paperterm_address,
            paperterm_code,
        })
    }

    /// The same pairing, for typing on the reader's own screens.
    fn by_hand(&self) -> String {
        format!(
            "  Sidekick and Deck  address {}  code {}\n  Paperterm          address {}  code {}",
            self.sidekick_address, self.sidekick_code, self.paperterm_address, self.paperterm_code
        )
    }

    /// The simulator reads its trust roots from this computer's own
    /// directory, which both `init`s already filled, and its app state from
    /// a temporary folder, where the pairings go under loopback.
    fn write_simulator(&self) -> Result<(), String> {
        let local = [
            AppPairing::sidekick(&host_port("127.0.0.1", READER_PORT), &self.sidekick_code),
            AppPairing::deck(&host_port("127.0.0.1", READER_PORT), &self.sidekick_code),
            AppPairing::books(&host_port("127.0.0.1", READER_PORT), &self.sidekick_code),
            AppPairing::mirror(&host_port("127.0.0.1", READER_PORT), &self.sidekick_code),
            AppPairing::paperterm(
                &host_port("127.0.0.1", kobo_stream::DEFAULT_PORT),
                &self.paperterm_code,
            ),
        ];
        for pairing in local
            .iter()
            .chain(self.apps.iter().filter(|app| app.app == "browser"))
        {
            let directory = kobo_sim::simulated_state_root(pairing.app);
            fs::create_dir_all(&directory)
                .map_err(|error| format!("create {}: {error}", directory.display()))?;
            let path = directory.join(pairing.key);
            if let Some(value) = &pairing.value {
                fs::write(&path, value.as_bytes())
                    .map_err(|error| format!("write {}: {error}", path.display()))?;
            } else {
                forget_simulated(pairing.app, pairing.key)?;
            }
            // The simulator reaches this computer at loopback alone, so a
            // hosts record from a reader's pairing has no place here.
            forget_simulated(pairing.app, kobo_dial::HOSTS_KEY)?;
        }
        Ok(())
    }
}

/// Removes one key from an app's simulated state, if it is there.
pub(crate) fn forget_simulated(app: &str, key: &str) -> Result<(), String> {
    let path = kobo_sim::simulated_state_root(app).join(key);
    match fs::remove_file(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("remove {}: {error}", path.display()))
        }
        _ => Ok(()),
    }
}

/// `host:port`, bracketing an IPv6 host so the port is not read as part of it.
fn host_port(host: &str, port: u16) -> String {
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Installs trust roots and app pairings on a reader in one SSH visit.
///
/// Returns whether any trust root was new or different. The runtime reads its
/// roots only when Cobalt opens, so that is the one case where the owner has
/// to reopen it; a reader re-paired after a code change needs nothing.
pub(crate) fn deliver(
    host: &str,
    roots: &[(&str, String)],
    apps: &[AppPairing],
) -> Result<bool, String> {
    let output = super::run_remote_shell(
        &format!("root@{host}"),
        &delivery_script(roots, apps),
        DELIVERY_PATIENCE,
    )
    .map_err(super::unreachable_device)?;
    if !output.status.success() {
        return Err(super::unreachable_if_ssh_gave_up(
            super::remote_shell_error(
                format!("pairing the reader at {host} failed"),
                &output.stdout,
                &output.stderr,
            ),
            &output,
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).contains("trust-changed=1"))
}

/// The script `deliver` runs on the reader.
///
/// Everything travels base64 encoded inside quoted here-documents, so no
/// byte of a certificate or code is ever read by the reader's shell. Each
/// file is written beside its final name and moved into place, so an
/// interrupted visit leaves the previous pairing whole.
fn delivery_script(roots: &[(&str, String)], apps: &[AppPairing]) -> String {
    let mut script = format!(
        "set -eu\n\
         umask 077\n\
         trust='{DEVICE_TRUST}'\n\
         state='{DEVICE_STATE}'\n\
         changed=0\n\
         mkdir -p \"$trust\"\n\
         put_root() {{\n\
           partial=\"$trust/.$1.pem.writing\"\n\
           base64 -d > \"$partial\"\n\
           if [ -f \"$trust/$1.pem\" ] && cmp -s \"$partial\" \"$trust/$1.pem\"; then\n\
             rm -f \"$partial\"\n\
           else\n\
             mv -f \"$partial\" \"$trust/$1.pem\"\n\
             changed=1\n\
           fi\n\
         }}\n\
         put_state() {{\n\
           mkdir -p \"$state/$1\"\n\
           chmod 700 \"$state/$1\"\n\
           partial=\"$state/$1/.$2.writing\"\n\
           base64 -d > \"$partial\"\n\
           chmod 600 \"$partial\"\n\
           mv -f \"$partial\" \"$state/$1/$2\"\n\
         }}\n\
         drop_state() {{\n\
           rm -f \"$state/$1/$2\"\n\
         }}\n"
    );
    for (name, pem) in roots {
        script.push_str(&format!(
            "put_root '{name}' <<'KOBO_PAIRING'\n{}\nKOBO_PAIRING\n",
            super::base64_encode(pem.as_bytes())
        ));
    }
    for pairing in apps {
        match &pairing.value {
            Some(value) => script.push_str(&format!(
                "put_state '{}' '{}' <<'KOBO_PAIRING'\n{}\nKOBO_PAIRING\n",
                pairing.app,
                pairing.key,
                super::base64_encode(value.as_bytes())
            )),
            None => script.push_str(&format!("drop_state '{}' '{}'\n", pairing.app, pairing.key)),
        }
    }
    script.push_str("sync\nprintf 'trust-changed=%s\\n' \"$changed\"\n");
    script
}

/// Installs the hook for one agent, through the helper's own setup.
///
/// The helper owns the knowledge of where each agent keeps its hooks, so this
/// does not duplicate it: it finds the binary, runs its setup, and says what
/// happened in the companion's voice.
fn setup(arguments: &[String]) -> Result<(), String> {
    let helper = locate()?;
    let agent = match arguments {
        [] => "claude".to_owned(),
        [name] => name.clone(),
        _ => return Err(USAGE.to_owned()),
    };
    let output = crate::console::background_command(&helper)
        .arg("setup")
        .arg(&agent)
        .output()
        .map_err(|error| format!("run {}: {error}", helper.display()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let problem = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "the helper refused to set up {agent}: {}",
            problem.trim()
        ));
    }
    if !text.trim().is_empty() {
        println!("{}", text.trim_end());
    }
    println!("Sidekick is set up for {agent}. Start it with 'kobo sidekick run'.");
    Ok(())
}

fn run(arguments: &[String]) -> Result<(), String> {
    let foreground = match arguments {
        [] => false,
        [flag] if flag == "--foreground" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let helper = locate()?;
    if listening() {
        return Err("the Sidekick helper is already running".to_owned());
    }
    // Asked for by name, so the window is free to keep it running again.
    keep::release_hold();
    if foreground {
        let status = Command::new(&helper)
            .arg("run")
            .env(COMPANION_VARIABLE, companion())
            .status()
            .map_err(|error| format!("run {}: {error}", helper.display()))?;
        return if status.success() {
            Ok(())
        } else {
            Err(format!("the helper exited with {status}"))
        };
    }
    let mut command = Command::new(&helper);
    command
        .arg("run")
        .env(COMPANION_VARIABLE, companion())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // A Windows console program dies with the console it was started from,
    // so closing the window that ran `kobo sidekick run` would take the
    // helper with it. Detached, it outlives that window as it does on Unix.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    let child = command
        .spawn()
        .map_err(|error| format!("start {}: {error}", helper.display()))?;
    let pid = child.id();
    // Started is not the same as listening, and reporting the first as the
    // second is how a companion tells somebody everything is fine while the
    // reader sees nothing.
    let deadline = Instant::now() + START_PATIENCE;
    while Instant::now() < deadline {
        if listening() {
            write_pid(pid)?;
            keep::remember_helper(&helper);
            println!(
                "Sidekick helper started in the background (PID {pid}).\nRun 'kobo sidekick test' to send the reader a harmless question, or 'kobo sidekick stop' to stop it."
            );
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(format!(
        "the helper started (PID {pid}) but is not answering on port {HOOK_PORT}; run 'kobo sidekick run --foreground' to see why"
    ))
}

fn status() {
    let helper = locate().ok();
    let running = listening();
    println!(
        "Sidekick helper: {}\n  binary   {}\n  hook     127.0.0.1:{HOOK_PORT}\n  config   {}",
        if running { "running" } else { "stopped" },
        helper.map_or_else(
            || "not found on PATH".to_owned(),
            |path| path.display().to_string()
        ),
        config().map_or_else(|_| "unknown".to_owned(), |path| path.display().to_string()),
    );
    if let Some(pid) = read_pid() {
        println!("  started  PID {pid} by this companion");
    }
    // Said whether or not the helper runs: what Browse needs is on this
    // computer either way, and it is worth knowing before starting it.
    let programs = Programs::here();
    let browse_on = !config().is_ok_and(|root| keep::browse_is_off(&root));
    println!(
        "  browse   {}",
        match (browse_on, programs.needs()) {
            (false, _) => "rendering off",
            (true, None) => "renders pages with Node.js and a Chromium browser",
            (true, Some(needs)) => needs,
        }
    );
    if !running {
        if keep::held() {
            println!(
                "Stopped with 'kobo sidekick stop', so the Cobalt window leaves it stopped. Run \
                 'kobo sidekick run' to start it."
            );
        } else {
            println!("Run 'kobo sidekick run' to start it.");
        }
        return;
    }
    println!("{}", reader_line(reader_watching()));
}

/// Whether Sidekick on a reader is in touch with the running helper, as the
/// helper sees it. `None` when the helper is too old to say.
fn reader_watching() -> Option<bool> {
    let request =
        format!("GET /status HTTP/1.1\r\nHost: 127.0.0.1:{HOOK_PORT}\r\nConnection: close\r\n\r\n");
    let mut stream = TcpStream::connect(("127.0.0.1", HOOK_PORT)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).ok()?;
    let head = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")?;
    let body = String::from_utf8_lossy(&response[head + 4..]).into_owned();
    kobo_json::parse(&body)
        .ok()?
        .get("reader_watching")
        .and_then(kobo_json::Value::as_bool)
}

/// The reader's half of `status`, in words.
fn reader_line(watching: Option<bool>) -> &'static str {
    match watching {
        Some(true) => "  reader   Sidekick is open on a reader and watching",
        Some(false) => {
            "  reader   no reader in touch, so agents' questions go straight to their terminals"
        }
        None => "  reader   unknown; this helper is older than the companion",
    }
}

fn stop() -> Result<(), String> {
    let Some(pid) = read_pid() else {
        return if listening() {
            Err(
                "the helper is running but was not started by this companion; stop it where it was started"
                    .to_owned(),
            )
        } else {
            println!("The Sidekick helper is not running.");
            Ok(())
        };
    };
    // Stopped by name, so the window does not start it again behind the
    // owner's back; kobo sidekick run lifts this.
    keep::hold();
    // A helper that is not answering has gone, and the number it left behind
    // may by now belong to something else entirely. Signalling it would end
    // that instead, so a silent helper's record is only cleared.
    if !listening() {
        clear_pid();
        println!("The Sidekick helper is not running.");
        return Ok(());
    }
    halt(pid)?;
    println!("Sidekick helper stopped.");
    Ok(())
}

/// Ends the helper running as `pid` and waits until it no longer answers.
fn halt(pid: u32) -> Result<(), String> {
    let signalled = stop_command(pid)
        .status()
        .map_err(|error| format!("stop PID {pid}: {error}"))?;
    if !signalled.success() {
        clear_pid();
        return Err(format!("PID {pid} could not be stopped; it may be gone"));
    }
    let deadline = Instant::now() + START_PATIENCE;
    while Instant::now() < deadline {
        if !listening() {
            clear_pid();
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(format!(
        "PID {pid} was asked to stop and is still answering"
    ))
}

/// The command that asks process `pid` to end. Windows has no `kill`;
/// `taskkill` ships with every edition, and needs `/F` because a helper with
/// no window never receives the close message it sends without it.
fn stop_command(pid: u32) -> Command {
    #[cfg(windows)]
    {
        let mut command = crate::console::background_command("taskkill");
        command
            .args(["/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null());
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("kill");
        command.arg(pid.to_string());
        command
    }
}

/// Runs the helper's own sample, for a reader that has nothing set up yet.
///
/// Two ways to see this work, and they answer different questions. `sample`
/// starts a helper with no agent hooks and no deck, asks its own question and
/// waits: it is for somebody who has installed nothing and wants to see the
/// path light up. `test` sends a question through a helper that is already
/// running for real, which is the one that proves an actual installation.
///
/// Both live here so that neither needs the owner to know the helper binary
/// exists, which is the whole point of this module.
fn sample() -> Result<(), String> {
    let helper = locate()?;
    if listening() {
        return Err(
            "the Sidekick helper is already running; use 'kobo sidekick test' to send that one a question"
                .to_owned(),
        );
    }
    let status = Command::new(&helper)
        .arg("sample")
        .status()
        .map_err(|error| format!("run {}: {error}", helper.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the sample ended with {status}"))
    }
}

/// Sends the reader a question of the companion's own and prints the answer.
fn test(arguments: &[String]) -> Result<(), String> {
    test_with(arguments, listening)
}

fn test_with(arguments: &[String], is_listening: impl FnOnce() -> bool) -> Result<(), String> {
    let json = match arguments {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err(USAGE.to_owned()),
    };
    if !is_listening() {
        return Err(
            "the Sidekick helper is not running; start it with 'kobo sidekick run'".to_owned(),
        );
    }
    // Nothing here runs anything. The detail says so, because the whole point
    // of the test is that answering it is safe either way. An agent's own
    // question goes back to its terminal when no reader is watching; this
    // one waits, because opening the reader is what is being tested.
    let body = kobo_json::ObjectBuilder::new()
        .set("source", "kobo sidekick test")
        .set("session", "companion check")
        .set("tool", "Sample")
        .set(
            "detail",
            "This is a test. Choosing Allow or Deny won’t run a command.",
        )
        .set("choices", kobo_json::Value::Array(Vec::new()))
        .set("permission", true)
        .set("multi", false)
        .set("wait_for_reader", true)
        .build()
        .to_json();
    if !json {
        println!("Open Sidekick on your Kobo and answer the test question.");
    }
    let decision = post_ask(&body, TEST_PATIENCE)?;
    if json {
        crate::console::Console::print_json(
            "sidekick test",
            &serde_json::json!({"decision":decision}),
        );
    } else {
        match decision {
            "allow" => println!("Your Kobo answered Allow."),
            "deny" => println!("Your Kobo answered Deny."),
            _ => println!("The question was left for the terminal or timed out. Choose Allow or Deny to test the connection."),
        }
    }
    Ok(())
}

fn post_ask(body: &str, patience: Duration) -> Result<&'static str, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", HOOK_PORT))
        .map_err(|error| format!("reach the helper on port {HOOK_PORT}: {error}"))?;
    stream
        .set_read_timeout(Some(patience))
        .map_err(|error| format!("set a timeout: {error}"))?;
    let request = format!(
        "POST /ask HTTP/1.1\r\nHost: 127.0.0.1:{HOOK_PORT}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("send the question: {error}"))?;
    let mut response = Vec::new();
    // A timeout here is nobody picking the reader up, which is a sentence
    // rather than an error number: this reported "Resource temporarily
    // unavailable (os error 35)" the first time it happened.
    stream.read_to_end(&mut response).map_err(|error| {
        if matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ) {
            format!(
                "No answer arrived within {} minutes. Open Sidekick on your Kobo and try again.",
                patience.as_secs() / 60
            )
        } else {
            format!("wait for the answer: {error}")
        }
    })?;
    test_decision(&response)
}

// A pass can mean either an explicit deferral or a timeout. A missing
// decision or an HTTP error never establishes a successful round trip.
fn test_decision(response: &[u8]) -> Result<&'static str, String> {
    let invalid = "Sidekick returned an invalid reply. Restart the helper and try again.";
    let head = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or(invalid)?;
    if !response.starts_with(b"HTTP/1.1 200 ") {
        return Err(invalid.to_owned());
    }
    let data: serde_json::Value =
        serde_json::from_slice(&response[head + 4..]).map_err(|_| invalid)?;
    match data["decision"].as_str() {
        Some("allow") => Ok("allow"),
        Some("deny") => Ok("deny"),
        Some("pass") => Ok("pass"),
        _ => Err(invalid.to_owned()),
    }
}

/// Whether anything is answering where the helper listens.
fn listening() -> bool {
    TcpStream::connect_timeout(
        &(std::net::Ipv4Addr::LOCALHOST, HOOK_PORT).into(),
        Duration::from_millis(400),
    )
    .is_ok()
}

/// Where the helper finds this companion, to run `kobo clip sync` when Sync
/// is tapped on the reader. The helper looks beside itself and on PATH
/// without it.
const COMPANION_VARIABLE: &str = "KOBO_COMPANION";

fn companion() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("kobo"))
}

/// The helper's file name on this system.
fn helper_name() -> String {
    format!("kobo-sidekickd{}", std::env::consts::EXE_SUFFIX)
}

/// The helper beside this binary first, then whatever is on PATH.
///
/// Beside first because that is where a release puts them together, and an
/// owner who has just unpacked one should not need a PATH entry to use it.
/// PATH is searched here rather than through `command -v`, which is a shell
/// builtin and not a program: starting it directly found nothing on Linux or
/// Windows, and on Windows the helper is also named with `.exe`.
fn locate() -> Result<PathBuf, String> {
    let name = helper_name();
    let beside = std::env::current_exe()
        .ok()
        .and_then(|here| here.parent().map(|directory| directory.join(&name)));
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    beside
        .into_iter()
        .chain(on_path.into_iter().map(|directory| directory.join(&name)))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            format!(
                "{name} is not beside this binary or on PATH; install it from the release you are running"
            )
        })
}

/// The helper's own folder, found the way the helper finds it, so the two
/// never disagree about where the pairing code lives.
#[path = "sidekick_keep.rs"]
pub(crate) mod keep;

pub(crate) fn config() -> Result<PathBuf, String> {
    if let Some(root) = std::env::var_os("KOBO_SIDEKICK_CONFIG_DIR") {
        return Ok(PathBuf::from(root).join("sidekick"));
    }
    let home = kobo_abi::home_directory().ok_or_else(|| "HOME is not set".to_owned())?;
    Ok(Path::new(&home).join(".config/kobo/sidekick"))
}

fn pid_file() -> Result<PathBuf, String> {
    Ok(config()?.join("companion.pid"))
}

fn write_pid(pid: u32) -> Result<(), String> {
    let path = pid_file()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    fs::write(&path, format!("{pid}\n")).map_err(|error| format!("{}: {error}", path.display()))
}

fn read_pid() -> Option<u32> {
    fs::read_to_string(pid_file().ok()?)
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn clear_pid() {
    if let Ok(path) = pid_file() {
        let _ignored = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::{command, USAGE};

    #[test]
    fn browse_credentials_rotate_per_reader_and_can_be_revoked_offline() {
        let dir = std::env::temp_dir().join(format!("browse-grants-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("browser-token"), "legacy").unwrap();
        let grant = |reader, live| {
            let grant = super::BrowseGrant::mint(&dir, reader, live, &[], true).unwrap();
            grant.settle(&dir).unwrap();
            grant.file
        };
        let old = grant("one", true);
        assert!(!dir.join("browser-token").exists());
        let other = grant("two", true);
        let next = grant("one", false);
        assert!(!old.exists());
        assert!(std::fs::read_to_string(&next)
            .unwrap()
            .starts_with("snapshot\n"));
        super::revoke_browser(&dir, Some(&crate::sha256::hex_digest(b"one")), None).unwrap();
        assert!(!next.exists());
        assert!(other.exists());
        super::revoke_browser(&dir, None, None).unwrap();
        assert!(!other.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "kobo-browse-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn pairing_a_reader_pairs_browse_for_live_tabs_without_being_asked() {
        assert_eq!(super::browse_choice(None, false), (true, true));
        assert_eq!(
            super::browse_choice(Some((true, false)), false),
            (true, false)
        );
        assert_eq!(super::browse_choice(Some((true, true)), true), (true, true));
        assert_eq!(
            super::browse_choice(Some((false, false)), false),
            (false, false)
        );
    }

    /// A computer connected to a tailnet, standing in for the tool.
    struct OnATailnet;

    impl crate::tailnet::StatusSource for OnATailnet {
        fn status(&self) -> Option<String> {
            Some(
                r#"{"BackendState":"Running","Self":{"DNSName":"studio.example.ts.net.",
                "TailscaleIPs":["100.101.102.103"]}}"#
                    .to_owned(),
            )
        }
    }

    #[test]
    fn browse_is_given_the_tailnet_name_beside_the_home_address_so_it_works_away_from_home() {
        let root = scratch("tailnet");
        let record = |prefer_tailnet: bool| {
            let plan = crate::tailnet::plan(&[], Some("192.168.1.40"), prefer_tailnet, &OnATailnet)
                .expect("a plan");
            super::BrowseGrant::mint(&root, "reader:Clara", true, &plan.written, false)
                .expect("a grant")
                .pairing
                .value
                .expect("a record")
        };
        let both = record(false);
        let lines: Vec<&str> = both.lines().skip(1).collect();
        assert_eq!(
            lines,
            ["studio.example.ts.net:9331", "192.168.1.40:9331", "live"]
        );
        let tailnet_only = record(true);
        let lines: Vec<&str> = tailnet_only.lines().skip(1).collect();
        assert_eq!(lines, ["studio.example.ts.net:9331", "live"]);
        // Without a tailnet it is the home address alone, as before.
        let plan =
            crate::tailnet::plan(&[], Some("192.168.1.40"), false, &crate::tailnet::NotAsked)
                .expect("a plan");
        assert_eq!(plan.written, words(&["192.168.1.40"]));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pairing_again_leaves_browse_off_once_the_owner_turned_it_off() {
        assert_eq!(super::browse_choice(None, true), (false, false));
    }

    #[test]
    fn a_snapshot_grant_survives_a_failed_delivery_and_moves_with_the_saved_reader() {
        let root = scratch("snapshot-move");
        let host = "192.168.1.40";
        let mut store = crate::readers::Store::default();
        store.remember("serial1", host, Some("Clara"));
        let old =
            super::BrowseGrant::mint(&root, &format!("host:{host}"), false, &[], true).unwrap();
        let by_address = super::BrowseReader::at(&store, host, None);
        let by_name = super::BrowseReader::at(&store, host, Some("Clara"));
        assert_eq!(by_address.id, by_name.id);
        assert_eq!(by_name.mode(&root), Some(false));
        let pending = by_name.mint(&root, true, &[], true).unwrap();
        let path = pending.file.clone();
        assert!(super::finish_browse::<()>(&root, Some(pending), Err("offline".into())).is_err());
        assert!(!path.exists());
        assert!(old.file.exists());
        let next = by_address.mint(&root, false, &[], true).unwrap();
        super::finish_browse(&root, Some(next), Ok(())).unwrap();
        assert!(!old.file.exists());
        store.readers[0].addresses = vec!["192.168.2.60".into()];
        store.readers[0].nickname = "Library".into();
        let moved = super::BrowseReader::at(&store, "192.168.2.60", None);
        assert_eq!(moved.mode(&root), Some(false));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_browse_grant_replaces_the_old_one_only_once_the_reader_has_it() {
        let root = scratch("grant");
        let identity = "reader:Clara";
        let held = |grant: &super::BrowseGrant| {
            let token = grant
                .pairing
                .value
                .as_deref()
                .unwrap()
                .lines()
                .next()
                .unwrap();
            root.join("browser-pairings")
                .join(crate::sha256::hex_digest(token.as_bytes()))
        };
        let first =
            super::BrowseGrant::mint(&root, identity, false, &words(&["192.168.1.10"]), false)
                .unwrap();
        first.settle(&root).unwrap();
        assert_eq!(super::browse_grant(&root, identity), Some(false));
        // A visit that failed: the reader still holds the first grant.
        let lost = super::BrowseGrant::mint(&root, identity, true, &[], false).unwrap();
        lost.withdraw();
        assert!(held(&first).exists() && !held(&lost).exists());
        assert_eq!(super::browse_grant(&root, identity), Some(false));
        // A visit that worked: only the new grant is left.
        let second = super::BrowseGrant::mint(&root, identity, true, &[], false).unwrap();
        second.settle(&root).unwrap();
        assert!(!held(&first).exists() && held(&second).exists());
        assert_eq!(super::browse_grant(&root, identity), Some(true));
        assert_eq!(super::browse_grant(&root, "reader:Other"), None);
        let record = second.pairing.value.unwrap();
        assert!(record.ends_with("\nlive"), "{record}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn what_browse_still_needs_is_named_in_one_plain_sentence() {
        let programs = |node: bool, chromium: bool| super::Programs {
            node: node.then(|| "/opt/homebrew/bin/node".to_owned()),
            chromium: chromium.then(|| "/Applications/Google Chrome.app".to_owned()),
        };
        assert_eq!(programs(true, true).needs(), None);
        assert!(programs(false, true).needs().unwrap().contains("Node.js"));
        assert!(programs(true, false)
            .needs()
            .unwrap()
            .contains("Google Chrome"));
        let both = programs(false, false).needs().unwrap();
        assert!(both.contains("Node.js") && both.contains("Google Chrome"));
        for needs in [
            programs(false, true),
            programs(true, false),
            programs(false, false),
        ] {
            let line = needs.needs().unwrap();
            assert!(!line.contains('\n') && !line.contains('\u{2014}'), "{line}");
        }
    }

    fn words(input: &[&str]) -> Vec<String> {
        input.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn every_verb_is_one_the_other_helpers_already_use() {
        // Sync established setup, run, status and stop, and an owner who has
        // used one helper should not have to learn another vocabulary.
        for verb in [
            "setup",
            "run",
            "status",
            "stop",
            "sample",
            "test",
            "keep",
            "browser",
            "background",
        ] {
            assert!(USAGE.contains(verb), "{verb} is not in the usage line");
        }
    }

    #[test]
    fn an_unknown_verb_prints_the_usage_rather_than_guessing() {
        for arguments in [
            vec![],
            words(&["restart"]),
            words(&["status", "--unknown"]),
            words(&["browser", "sometimes"]),
            words(&["browser", "on", "off"]),
            words(&["background", "sometimes"]),
        ] {
            let error = command(&arguments).expect_err("refused");
            assert_eq!(error, USAGE, "{arguments:?}");
        }
    }

    #[test]
    fn asking_any_verb_for_help_answers_without_running_it() {
        // `run --help` used to reach the reference line printed for commands
        // that do not answer their own help, and once this command answered
        // its own, `run` would have taken the flag as a reason to start the
        // helper. Every form is answered here before a verb is looked at.
        for arguments in [
            words(&["--help"]),
            words(&["-h"]),
            words(&["help"]),
            words(&["run", "--help"]),
            words(&["stop", "-h"]),
            words(&["init", "--help"]),
            words(&["init", "--device", "192.0.2.1", "--help"]),
        ] {
            assert_eq!(command(&arguments), Ok(()), "{arguments:?}");
        }
        assert_eq!(
            super::super::unanswered_help(&words(&["sidekick", "init", "--help"])),
            None,
            "the reference line would be printed instead of the init help"
        );
    }

    #[test]
    fn init_accepts_a_target_and_host_addresses_and_nothing_else() {
        assert_eq!(
            super::parse_hosts(&words(&["--host", "studio.local", "--host", "10.0.0.4"])),
            Ok((words(&["studio.local", "10.0.0.4"]), false))
        );
        assert_eq!(
            super::parse_hosts(&words(&["--tailnet"])),
            Ok((Vec::new(), true))
        );
        assert_eq!(
            super::parse_hosts(&words(&["--host", "studio.local", "--tailnet"])),
            Ok((words(&["studio.local"]), true))
        );
        assert_eq!(
            super::parse_hosts(&words(&["--force"])),
            Err(USAGE.to_owned())
        );
        assert!(super::parse_hosts(&words(&["--host"])).is_err());
        assert!(super::parse_hosts(&words(&["--host", "a;b"])).is_err());
    }

    #[test]
    fn each_app_gets_its_pairing_in_the_format_it_already_reads() {
        let sidekick = super::AppPairing::sidekick("192.168.1.10:9331", "abc234");
        assert_eq!((sidekick.app, sidekick.key), ("sidekick", "paired"));
        assert_eq!(sidekick.value.as_deref(), Some("192.168.1.10:9331\nabc234"));
        let deck = super::AppPairing::deck("192.168.1.10:9331", "abc234");
        assert_eq!((deck.app, deck.key), ("deck", "paired"));
        assert_eq!(deck.value.as_deref(), Some("192.168.1.10:9331|abc234"));
        let paperterm = super::AppPairing::paperterm("192.168.1.10:9332", "xyz789");
        assert_eq!((paperterm.app, paperterm.key), ("paperterm", "pairing"));
        assert_eq!(
            paperterm.value.as_deref(),
            Some("192.168.1.10:9332\nxyz789")
        );
        let books = super::AppPairing::books("192.168.1.10:9331", "abc234");
        assert_eq!((books.app, books.key), ("books", "computer"));
        assert_eq!(books.value.as_deref(), Some("192.168.1.10:9331|abc234"));
        assert_eq!(super::host_port("fe80::1", 9331), "[fe80::1]:9331");
    }

    #[test]
    fn a_second_host_goes_beside_each_pairing_where_older_apps_never_look() {
        let both = words(&["192.168.1.10:9331", "studio.example.ts.net:9331"]);
        for app in ["sidekick", "deck", "books", "paperterm"] {
            let hosts = super::AppPairing::hosts(app, &both);
            assert_eq!((hosts.app, hosts.key), (app, "hosts"));
            assert_eq!(
                hosts.value.as_deref(),
                Some("192.168.1.10:9331\nstudio.example.ts.net:9331")
            );
            // One host removes a record an earlier pairing left.
            let one = super::AppPairing::hosts(app, &both[..1]);
            assert_eq!(one.value, None);
        }
        // Each older app's own reading of its pairing, which reads the code as
        // everything after the address. The pairing is the same with one host
        // or two, so each still reads the first host and the right code.
        let sidekick = super::AppPairing::sidekick(&both[0], "abc234")
            .value
            .expect("set");
        let (address, code) = sidekick.split_once('\n').expect("two lines");
        assert_eq!(
            (address.trim(), code.trim()),
            ("192.168.1.10:9331", "abc234")
        );
        let deck = super::AppPairing::deck(&both[0], "abc234")
            .value
            .expect("set");
        let (address, code) = deck.split_once('|').expect("one bar");
        assert_eq!(
            (address.trim(), code.trim()),
            ("192.168.1.10:9331", "abc234")
        );
        let books = super::AppPairing::books(&both[0], "abc234")
            .value
            .expect("set");
        let (address, code) = books.trim().split_once('|').expect("one bar");
        assert_eq!((address, code), ("192.168.1.10:9331", "abc234"));
        let paperterm = super::AppPairing::paperterm("192.168.1.10:9332", "xyz789")
            .value
            .expect("set");
        let (address, code) = paperterm.split_once('\n').expect("two lines");
        assert_eq!((address, code.trim()), ("192.168.1.10:9332", "xyz789"));
    }

    #[test]
    fn a_pairing_with_one_host_removes_the_hosts_record_on_the_reader() {
        let script = super::delivery_script(
            &[],
            &[
                super::AppPairing::deck("192.168.1.10:9331", "abc234"),
                super::AppPairing::hosts("deck", &words(&["192.168.1.10:9331"])),
            ],
        );
        assert!(script.contains("put_state 'deck' 'paired'"), "{script}");
        assert!(script.contains("\ndrop_state 'deck' 'hosts'\n"), "{script}");
        let both = super::delivery_script(
            &[],
            &[super::AppPairing::hosts(
                "deck",
                &words(&["192.168.1.10:9331", "studio.example.ts.net:9331"]),
            )],
        );
        assert!(
            both.contains("put_state 'deck' 'hosts' <<'KOBO_PAIRING'"),
            "{both}"
        );
        assert!(!both.contains("ts.net"), "the hosts travel encoded");
    }

    #[test]
    fn the_reader_visit_carries_every_root_and_pairing_without_the_shell_reading_them() {
        let script = super::delivery_script(
            &[(
                "sidekick",
                "-----BEGIN CERTIFICATE-----\n$(reboot)\n".to_owned(),
            )],
            &[super::AppPairing::deck("192.168.1.10:9331", "abc234")],
        );
        assert!(
            script.contains("put_root 'sidekick' <<'KOBO_PAIRING'"),
            "{script}"
        );
        assert!(
            script.contains("put_state 'deck' 'paired' <<'KOBO_PAIRING'"),
            "{script}"
        );
        assert!(
            !script.contains("$(reboot)"),
            "a certificate byte reached the shell"
        );
        assert!(!script.contains("abc234"), "the code travelled unencoded");
        assert!(script.contains("/mnt/onboard/.adds/cobalt/state"));
        assert!(script.trim_end().ends_with("\"$changed\""), "{script}");
    }

    #[cfg(unix)]
    #[test]
    fn the_reader_visit_writes_both_hosts_and_a_later_one_host_pairing_takes_them_away() {
        let root = std::env::temp_dir().join(format!(
            "kobo-pairing-hosts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        let run = |apps: &[super::AppPairing]| {
            let script = super::delivery_script(&[], apps)
                .replace(
                    super::DEVICE_STATE,
                    &root.join("state").display().to_string(),
                )
                .replace(
                    super::DEVICE_TRUST,
                    &root.join("trust").display().to_string(),
                );
            let output = std::process::Command::new("sh")
                .arg("-c")
                .arg(&script)
                .output()
                .expect("sh runs");
            assert!(output.status.success(), "{output:?}");
        };
        let both = words(&["192.168.1.10:9332", "studio.example.ts.net:9332"]);
        run(&[
            super::AppPairing::paperterm(&both[0], "xyz789"),
            super::AppPairing::hosts("paperterm", &both),
        ]);
        let state = root.join("state/paperterm");
        assert_eq!(
            std::fs::read_to_string(state.join("pairing")).expect("pairing"),
            "192.168.1.10:9332\nxyz789"
        );
        assert_eq!(
            std::fs::read_to_string(state.join("hosts")).expect("hosts"),
            "192.168.1.10:9332\nstudio.example.ts.net:9332"
        );
        run(&[
            super::AppPairing::paperterm(&both[1], "xyz789"),
            super::AppPairing::hosts("paperterm", &both[1..]),
        ]);
        assert!(
            !state.join("hosts").exists(),
            "an earlier record was left behind"
        );
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn status_says_plainly_whether_a_reader_is_watching() {
        assert!(super::reader_line(Some(true)).contains("watching"));
        assert!(super::reader_line(Some(false)).contains("straight to their terminals"));
    }

    #[test]
    fn a_test_requires_a_recognised_answer_and_a_successful_response() {
        for decision in ["allow", "deny", "pass"] {
            let body = serde_json::json!({"decision":decision});
            let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{body}");
            assert_eq!(super::test_decision(reply.as_bytes()).unwrap(), decision);
        }
        for reply in [
            "HTTP/1.1 403 Forbidden\r\n\r\n{\"decision\":\"allow\"}",
            "HTTP/1.1 200 OK\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\n\r\n{\"decision\":\"chose\"}",
            "not a response",
        ] {
            assert!(super::test_decision(reply.as_bytes()).is_err());
        }
        assert!(super::test_with(&words(&["--json"]), || false)
            .unwrap_err()
            .contains("kobo sidekick run"));
    }

    #[test]
    fn test_refuses_extra_arguments_and_says_how_to_start_the_helper() {
        // With nothing listening, `test` has one useful thing to say, and it
        // is not a connection error.
        // Never send a sample question to a real helper running on the test host.
        assert!(super::test_with(&words(&["extra"]), || panic!("unexpected probe")).is_err());
        let error = super::test_with(&[], || false).expect_err("nothing is listening");
        assert!(
            error.contains("kobo sidekick run"),
            "the way out is missing: {error}"
        );
    }
}
