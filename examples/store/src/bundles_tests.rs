use super::bundles::{whole, BUNDLE_NEXT, INSTALL_BUNDLE};
use super::*;
use kobo_bundles::{bundle, BUNDLES};
use kobo_sdk::{AppRunner, Command, DisplayMetrics, Lifecycle, TextScale};
use kobo_ui::{PictureCache, Rect, Status, Surface};
use std::collections::BTreeSet;

/// What each app a bundle names really declares.
fn declared(id: &str) -> Vec<String> {
    let names: &[&str] = match id {
        "gutenbird" => &["network", "frontlight-control"],
        "audiobook" => &["network", "audio", "bluetooth-audio", "bluetooth-control"],
        "lichess" => &["network", "hold-wifi", "keep-awake"],
        "draft" => &["bluetooth-control"],
        "frame" => &["keep-awake", "scheduled-wake"],
        "tailscale" => &["keep-awake"],
        "verses" | "panels" | "pubquiz" | "rss" | "browser" | "hn" | "deck" | "paperterm"
        | "sidekick" | "homepanel" => &["network"],
        _ => &[],
    };
    names.iter().map(|&name| name.to_owned()).collect()
}

fn info(id: &str, title: &str, installed: bool) -> AppInfo {
    AppInfo {
        id: id.to_owned(),
        title: title.to_owned(),
        label: title.to_owned(),
        summary: "A useful public Cobalt application.".to_owned(),
        version: "1.1.0".to_owned(),
        minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
        glyph: Glyph::App,
        capabilities: declared(id),
        installed_version: installed.then(|| "1.1.0".to_owned()),
    }
}

/// Every app the bundles name, and enough others to turn pages.
fn catalog(installed: &dyn Fn(&str) -> bool) -> Vec<AppInfo> {
    let mut entries: Vec<AppInfo> = BUNDLES
        .iter()
        .flat_map(|bundle| bundle.picks)
        .map(|pick| info(pick.id, pick.name, installed(pick.id)))
        .collect();
    entries.extend((0..20).map(|n| info(&format!("other{n}"), &format!("Other app {n}"), false)));
    entries
}

fn metrics_for(id: &str, scale: TextScale, sideways: bool) -> DisplayMetrics {
    let profile = kobo_profile::SUPPORTED_PROFILES
        .iter()
        .find(|p| p.id == id)
        .unwrap();
    let mut metrics = DisplayMetrics::for_panel(
        i32::try_from(profile.width).unwrap(),
        i32::try_from(profile.height).unwrap(),
        i32::from(profile.pixels_per_inch),
        scale,
    );
    if sideways {
        std::mem::swap(&mut metrics.width, &mut metrics.height);
    }
    metrics
}

/// Whether to draw as a colour reader does, for a person looking.
fn colour() -> bool {
    std::env::var("COLOUR").is_ok()
}

struct Reader {
    runner: AppRunner<Store>,
    metrics: DisplayMetrics,
    cache: PictureCache,
    screen: Option<Screen>,
    installing: Vec<String>,
}

impl Reader {
    /// App Store as it opens when it is the `turn`th bundle's time to lead.
    fn open(metrics: DisplayMetrics, entries: &[AppInfo], turn: u64) -> Self {
        let store = Store {
            turn,
            ..Store::default()
        };
        let mut reader = Self {
            runner: AppRunner::with_metrics(store, metrics).showing_colour(colour()),
            metrics,
            cache: PictureCache::default(),
            screen: None,
            installing: Vec::new(),
        };
        let apps = |entries: &[AppInfo]| DeviceResult::Apps {
            entries: entries.to_vec(),
        };
        let commands = reader.runner.start();
        reader.take(commands);
        for answer in [
            apps(entries),
            DeviceResult::AppLink(AppLinkState::Unpaired),
            apps(&[]),
            apps(entries),
        ] {
            let commands = reader.runner.device_result(answer);
            reader.take(commands);
        }
        reader
    }

    fn take(&mut self, commands: Vec<Command>) {
        for command in commands {
            match command {
                Command::PutPicture {
                    handle,
                    width,
                    height,
                    format,
                    pixels,
                } => {
                    self.cache
                        .put_report_with(handle, width, height, format, pixels);
                }
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Device(DeviceRequest::InstallApp { id }) => self.installing.push(id),
                _ => {}
            }
        }
    }

    fn tap(&mut self, name: &str) {
        let commands = self.runner.action(action_id(name));
        self.take(commands);
    }

    fn paint(&self, name: &str) {
        let Ok(out) = std::env::var("WELCOME_OUT") else {
            return;
        };
        let screen = self.screen.clone().unwrap();
        let chrome = kobo_ui::Chrome::for_screen(
            &screen,
            false,
            Some(Status::standard(
                "09:06",
                Some(kobo_ui::Percent::new(72)),
                false,
                kobo_ui::Signal::Strong,
                false,
            )),
        )
        .with_appearance(if colour() {
            kobo_ui::Appearance::Colour
        } else {
            kobo_ui::Appearance::Grey
        })
        .with_scheme(if std::env::var("DARK").is_ok() {
            kobo_ui::Scheme::Dark
        } else {
            kobo_ui::Scheme::Light
        });
        let screen = kobo_ui::ensure_way_back(screen, &chrome, "App Store");
        let w = u32::try_from(self.metrics.width).expect("a width");
        let h = u32::try_from(self.metrics.height).expect("a height");
        let mut surface = Surface::new(w as usize, h as usize);
        kobo_ui::render_all(
            &screen,
            &self.metrics,
            &chrome,
            &self.cache,
            &mut surface,
            None,
        );
        let png = if surface.has_colour() {
            let rgb: Vec<u8> = surface
                .pixels
                .iter()
                .enumerate()
                .flat_map(|(at, &grey)| surface.rgb_at(at).unwrap_or([grey; 3]))
                .collect();
            kobo_image::encode_png_rgb(w, h, &rgb)
        } else {
            kobo_image::encode_png_grey(w, h, &surface.pixels)
        }
        .unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(format!("{out}/{name}.png"), png).unwrap();
        for issue in screen.diagnostics(&self.metrics, &chrome).issues {
            println!("{name}: {issue:?}");
        }
    }
}

/// Names the panel a test process sizes its type for.
const PANEL: &str = "KOBO_BUNDLES_TEST_PANEL";
const PANELS: [&str; 4] = ["nia-382", "clara-bw-391", "libra-2-388", "elipsa-2e-389"];

fn reachable(screen: &Screen, metrics: &DisplayMetrics) -> BTreeSet<ActionId> {
    let layout = screen.layout_with(metrics, &kobo_ui::Chrome::measuring(true));
    let middle = metrics.height / 2;
    layout
        .nodes
        .iter()
        .filter(|node| node.rect.width > 0 && node.rect.height > 0)
        .map(|node| {
            let Rect {
                x,
                y,
                width,
                height,
            } = node.rect;
            (x + width / 2, y + height / 2)
        })
        .chain([(1, middle), (metrics.width - 2, middle)])
        .filter_map(|(x, y)| layout.hit_test(x, y))
        .collect()
}

#[test]
fn every_bundle_is_whole_and_reachable_on_every_panel_at_every_text_size() {
    let tests = std::env::current_exe().expect("the test binary has a path");
    let running: Vec<_> = PANELS
        .iter()
        .map(|id| {
            let child = std::process::Command::new(&tests)
                .args([
                    "bundles_tests::every_bundle_is_whole_and_reachable_on_this_panel",
                    "--exact",
                    "--ignored",
                ])
                .env(PANEL, id)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("the test binary runs");
            (id, child)
        })
        .collect();
    for (id, child) in running {
        let output = child.wait_with_output().expect("the test binary ends");
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && said.contains("1 passed"),
            "{id}:\n{said}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
#[ignore = "run once for each panel, in a process of its own, by the test above"]
fn every_bundle_is_whole_and_reachable_on_this_panel() {
    let id = std::env::var(PANEL).unwrap_or_else(|_| "clara-bw-391".to_owned());
    for sideways in [false, true] {
        for scale in TextScale::STEPS {
            let metrics = metrics_for(&id, scale, sideways);
            for (standing, entries) in [
                ("with no apps", catalog(&|_| false)),
                (
                    "with some apps",
                    catalog(&|id| ["rss", "hn", "gutenbird", "todo"].contains(&id)),
                ),
                ("with every app", catalog(&|_| true)),
            ] {
                let on = format!("{id} {scale:?} sideways {sideways} {standing}");
                kobo_ui::with_text_scale(scale, || {
                    let led: BTreeSet<&str> = (0..BUNDLES.len())
                        .map(|turn| walk(metrics, &entries, turn as u64, &on))
                        .collect();
                    assert_eq!(led.len(), BUNDLES.len(), "{on}: a bundle never leads");
                });
            }
        }
    }
}

/// Looks at every page behind one bundle's turn at the top, and says which
/// bundle that was.
fn walk(metrics: DisplayMetrics, entries: &[AppInfo], turn: u64, on: &str) -> &'static str {
    let mut reader = Reader::open(metrics, entries, turn);
    let sent = |reader: &Reader| reader.screen.clone().expect("a screen was sent");
    let lead = reader.runner.app().lead.expect("a bundle leads");
    let bundle = BUNDLES
        .iter()
        .find(|bundle| bundle.id == lead)
        .expect("a bundle");
    let name = format!("bundle-{lead}");
    let front = sent(&reader);
    assert!(whole(&front, &metrics), "{on}: {name} over the list");
    assert!(
        reachable(&front, &metrics).contains(&action_id(&name)),
        "{on}: {name} cannot be opened"
    );
    // The list is under the bundle and after it, with no app left out where
    // the first page is shorter than the rest.
    // That is the same sum for each bundle, so all of it is walked for one.
    let mut listed = BTreeSet::new();
    let whole_list = turn == 0;
    for page in 0.. {
        let shown = sent(&reader);
        assert!(whole(&shown, &metrics), "{on}: {name}, page {page}");
        let here = reachable(&shown, &metrics);
        assert_eq!(
            here.contains(&action_id(&name)),
            page == 0,
            "{on}: {name} is on page {page}"
        );
        listed.extend(here);
        let position = shown.page_turns.and_then(|turns| turns.position);
        if position.is_none_or(|(page, of)| page == of) || (page == 1 && !whole_list) {
            break;
        }
        reader.tap(NEXT);
    }
    for entry in entries.iter().filter(|_| whole_list) {
        assert!(
            listed.contains(&action_id(&app_action(&entry.id)))
                || listed.contains(&action_id(&open_action(&entry.id))),
            "{on}: {} is not in the list under {name}",
            entry.id
        );
    }
    while reader.runner.app().page > 0 {
        reader.tap(PREVIOUS);
    }
    assert_eq!(reader.runner.app().lead, Some(lead), "{on}: it changed");
    reader.tap(&name);
    let missing = bundle
        .picks
        .iter()
        .filter(|pick| {
            entries
                .iter()
                .any(|app| app.id == pick.id && !app.is_installed())
        })
        .count();
    let mut seen = BTreeSet::new();
    for _ in 0..bundle.picks.len() {
        let page = sent(&reader);
        assert!(
            whole(&page, &metrics),
            "{on}, {name}: {:?}",
            page.diagnostics(&metrics, &kobo_ui::Chrome::measuring(true))
                .issues
        );
        let here = reachable(&page, &metrics);
        assert_eq!(
            here.contains(&action_id(INSTALL_BUNDLE)),
            missing > 1,
            "{on}, {name}: Install all"
        );
        let turns = page.page_turns.and_then(|turns| turns.position);
        seen.extend(here);
        if turns.is_none_or(|(page, of)| page == of) {
            break;
        }
        reader.tap(BUNDLE_NEXT);
    }
    for pick in bundle.picks {
        assert!(
            seen.contains(&action_id(&app_action(pick.id)))
                || seen.contains(&action_id(&open_action(pick.id))),
            "{on}, {name}: {} is not listed",
            pick.id
        );
    }
    lead
}

/// The place of a bundle in the turns when all of them have apps to install.
fn turn_of(id: &str) -> u64 {
    BUNDLES.iter().position(|bundle| bundle.id == id).unwrap() as u64
}

fn clara(installed: &dyn Fn(&str) -> bool, turn: u64) -> Reader {
    Reader::open(
        metrics_for("clara-bw-391", TextScale::Default, false),
        &catalog(installed),
        turn,
    )
}

#[test]
fn the_picture_and_its_row_are_about_a_third_of_the_first_page_and_no_other() {
    for sideways in [false, true] {
        let metrics = metrics_for("clara-bw-391", TextScale::Default, sideways);
        for turn in 0..BUNDLES.len() as u64 {
            let mut reader = Reader::open(metrics, &catalog(&|_| false), turn);
            let action = action_id(&format!("bundle-{}", reader.runner.app().lead.unwrap()));
            // From the first point down the panel that opens it to the last.
            let span = |reader: &Reader| {
                let layout = reader
                    .screen
                    .clone()
                    .unwrap()
                    .layout_with(&metrics, &kobo_ui::Chrome::measuring(true));
                let across = metrics.width / 4;
                let opens: Vec<i32> = (0..metrics.height)
                    .filter(|&y| layout.hit_test(across, y) == Some(action))
                    .collect();
                Some(opens.last()? - opens.first()?)
            };
            let tall = span(&reader).expect("a bundle leads") * 100 / metrics.height;
            // Held sideways the name is beside the picture and adds nothing.
            let least = if sideways { 19 } else { 28 };
            assert!(
                (least..=40).contains(&tall),
                "{tall} hundredths of the panel, sideways {sideways}"
            );
            reader.tap(NEXT);
            assert_eq!(span(&reader), None, "the second page is the list alone");
        }
    }
}

#[test]
fn coming_back_to_app_store_shows_the_next_bundle_and_keeps_an_open_page() {
    let mut reader = clara(&|_| false, 0);
    let mut led = vec![reader.runner.app().lead.unwrap()];
    for _ in 1..BUNDLES.len() {
        reader.runner.lifecycle(Lifecycle::Background);
        let commands = reader.runner.lifecycle(Lifecycle::Foreground);
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::SetScreen(_))),
            "the new picture was not drawn"
        );
        reader.take(commands);
        led.push(reader.runner.app().lead.unwrap());
    }
    assert_eq!(led.iter().collect::<BTreeSet<_>>().len(), BUNDLES.len());
    let open = format!("bundle-{}", led.last().unwrap());
    reader.tap(&open);
    let view = reader.runner.app().view.clone();
    reader.runner.lifecycle(Lifecycle::Background);
    let commands = reader.runner.lifecycle(Lifecycle::Foreground);
    reader.take(commands);
    assert_eq!(reader.runner.app().view, view);
}

#[test]
fn nothing_moves_under_the_bundle_when_a_refresh_ends() {
    let metrics = metrics_for("clara-bw-391", TextScale::Default, false);
    let mut reader = clara(&|_| false, 0);
    let places = |reader: &Reader| -> Vec<Rect> {
        reader
            .screen
            .clone()
            .unwrap()
            .layout_with(&metrics, &kobo_ui::Chrome::measuring(true))
            .nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.kind,
                    kobo_ui::LayoutKind::Row(..) | kobo_ui::LayoutKind::FramedPicture(_)
                )
            })
            .map(|node| node.rect)
            .collect()
    };
    let settled = places(&reader);
    reader.tap(REFRESH);
    assert!(reader.runner.app().refreshing);
    assert_eq!(places(&reader), settled);
}

#[test]
fn a_bundle_with_everything_installed_waits_for_the_others() {
    let puzzles: Vec<&str> = bundle("puzzles")
        .unwrap()
        .picks
        .iter()
        .map(|pick| pick.id)
        .collect();
    for turn in 0..12 {
        let reader = clara(&|id| puzzles.contains(&id), turn);
        assert_ne!(reader.runner.app().lead, Some("puzzles"));
    }
}

#[test]
fn installing_a_bundle_installs_what_is_missing_and_comes_back_to_it() {
    let mut have = vec!["crossword"];
    let mut reader = clara(&|id| id == "crossword", turn_of("puzzles"));
    reader.tap("bundle-puzzles");
    reader.tap(INSTALL_BUNDLE);
    for expected in ["sudoku", "inkling", "nonograms", "logicpack"] {
        assert_eq!(std::mem::take(&mut reader.installing), [expected]);
        let commands = reader.runner.device_result(DeviceResult::Done);
        reader.take(commands);
        // The list is read again after each one, before the next is done.
        have.push(expected);
        let commands = reader.runner.device_result(DeviceResult::Apps {
            entries: catalog(&|id| have.contains(&id)),
        });
        reader.take(commands);
    }
    assert!(reader.installing.is_empty());
    assert_eq!(reader.runner.app().view, View::Bundle("puzzles"));
    let notice = reader.runner.app().notice.clone().expect("a banner");
    assert_eq!(notice.text, "4 apps are installed.");
    let commands = reader.runner.action(ActionId::BACK);
    reader.take(commands);
    let next = reader.runner.app().lead.expect("a bundle leads");
    assert_ne!(next, "puzzles", "it has had its turn");
}

#[test]
fn an_app_opened_from_a_bundle_goes_back_to_the_bundle_and_then_to_the_list() {
    let mut reader = clara(&|_| false, turn_of("news"));
    reader.tap("bundle-news");
    reader.tap(&app_action("rss"));
    assert_eq!(reader.runner.app().view, View::Detail("rss".to_owned()));
    for expected in [View::Bundle("news"), View::Catalog] {
        // The reader leaves App Store on Back unless the screen claims it,
        // whatever the application would have done with one.
        assert!(
            reader
                .screen
                .as_ref()
                .is_some_and(|screen| screen.owns_back),
            "Back leaves App Store instead of reaching {expected:?}"
        );
        let commands = reader.runner.action(ActionId::BACK);
        reader.take(commands);
        assert_eq!(reader.runner.app().view, expected);
    }
    // An app opened from the list has no bundle to go back to.
    reader.tap(NEXT);
    reader.tap(&app_action("deck"));
    let commands = reader.runner.action(ActionId::BACK);
    reader.take(commands);
    assert_eq!(reader.runner.app().view, View::Catalog);
}

#[test]
fn a_catalog_with_none_of_the_bundled_apps_is_the_plain_list() {
    let entries: Vec<AppInfo> = (0..20)
        .map(|n| info(&format!("other{n}"), &format!("Other app {n}"), false))
        .collect();
    let reader = Reader::open(
        metrics_for("clara-bw-391", TextScale::Default, false),
        &entries,
        0,
    );
    assert_eq!(reader.runner.app().lead, None);
    assert!(reader.runner.app().top.is_none());
    let turns = reader.screen.expect("a screen").page_turns.expect("pages");
    assert_eq!(turns.position.map(|(page, _)| page), Some(1));
}

/// Draws App Store for a person to look at, when `WELCOME_OUT` says where.
#[test]
fn capture_the_bundles_when_requested() {
    if std::env::var("WELCOME_OUT").is_err() {
        return;
    }
    let id = std::env::var("PANEL").unwrap_or_else(|_| "clara-bw-391".into());
    let scale = std::env::var("SCALE")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .map_or(TextScale::Default, |n| TextScale::STEPS[n]);
    let metrics = metrics_for(&id, scale, std::env::var("SIDEWAYS").is_ok());
    kobo_text::install(metrics).unwrap();
    kobo_ui::with_text_scale(scale, || {
        for (at, id) in ["puzzles", "books", "home", "news", "games", "habits"]
            .iter()
            .enumerate()
        {
            let mut reader = Reader::open(metrics, &catalog(&|id| id == "rss"), turn_of(id));
            reader.paint(&format!("{}-{id}-front", at + 1));
            if at == 0 {
                reader.tap(NEXT);
                reader.paint("0-second-page");
                reader.tap(PREVIOUS);
            }
            reader.tap(&format!("bundle-{id}"));
            reader.paint(&format!("{}-{id}", at + 1));
        }
    });
}
