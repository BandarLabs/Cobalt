use super::welcome::{whole, Step, Welcome, AGAIN, DONE, INSTALL, MORE, NEXT, SKIP, STOP, WIFI};
use super::{launcher, Launcher, View, RECENT, WELCOMED};
use kobo_bundles::{Pick, BUNDLES};
use kobo_sdk::{
    ActionId, AppInfo, AppRunner, Chrome, Command, Context, DeviceError, DeviceRequest,
    DeviceResult, DisplayMetrics, Glyph, Screen, StoreRequest, StoreResult, TextScale,
};
use kobo_ui::{PictureCache, Rect, Status, Surface};
use std::collections::{BTreeSet, VecDeque};

/// Names the panel a test process sizes its type for.
const PANEL: &str = "KOBO_WELCOME_TEST_PANEL";

/// One reader of each size and density. Type is sized once in a process, so
/// each is walked in a process of its own.
const PANELS: [&str; 4] = ["nia-382", "clara-bw-391", "libra-2-388", "elipsa-2e-389"];

/// What a new reader has before anybody has chosen anything.
const SHIPPED: [&str; 11] = [
    "audiobook",
    "todo",
    "brief",
    "chat",
    "gutenbird",
    "gallery",
    "tictactoe",
    "magnet",
    "hn",
    "rss",
    "sidekick",
];

fn tap(name: &str) -> ActionId {
    kobo_sdk::action_id(name)
}

/// What each app a bundle names really declares.
fn declared(id: &str) -> Vec<String> {
    let names: &[&str] = match id {
        "gutenbird" | "rss" | "hn" => &["network", "frontlight-control"],
        "browser" => &[
            "network",
            "frontlight-control",
            "bluetooth-control",
            "bluetooth-audio",
            "audio",
        ],
        "audiobook" => &["network", "audio", "bluetooth-audio", "bluetooth-control"],
        "lichess" => &["network", "hold-wifi", "keep-awake"],
        "draft" => &["bluetooth-control"],
        "frame" => &["keep-awake", "scheduled-wake"],
        "tailscale" => &["keep-awake"],
        "verses" | "panels" | "pubquiz" | "deck" | "paperterm" | "sidekick" | "homepanel" => {
            &["network"]
        }
        _ => &[],
    };
    names.iter().map(|&name| name.to_owned()).collect()
}

pub(crate) fn info(id: &str, title: &str, installed: bool) -> AppInfo {
    AppInfo {
        id: id.to_owned(),
        title: title.to_owned(),
        label: title.to_owned(),
        summary: "An app.".to_owned(),
        version: "1.0.0".to_owned(),
        minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
        glyph: Glyph::App,
        capabilities: declared(id),
        installed_version: installed.then(|| "1.0.0".to_owned()),
    }
}

fn picks() -> impl Iterator<Item = &'static Pick> {
    BUNDLES.iter().flat_map(|bundle| bundle.picks)
}

fn catalog(installed: &dyn Fn(&str) -> bool) -> Vec<AppInfo> {
    picks()
        .map(|pick| info(pick.id, pick.name, installed(pick.id)))
        .collect()
}

pub(crate) fn panel(id: &str, text_scale: TextScale, sideways: bool) -> DisplayMetrics {
    let profile = kobo_profile::SUPPORTED_PROFILES
        .iter()
        .find(|profile| profile.id == id)
        .expect("the panel is a supported one");
    let mut metrics = DisplayMetrics::for_panel(
        i32::try_from(profile.width).expect("a panel's width"),
        i32::try_from(profile.height).expect("a panel's height"),
        i32::from(profile.pixels_per_inch),
        text_scale,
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

/// A launcher on a reader, with the last screen it sent.
pub(crate) struct Reader {
    runner: AppRunner<Launcher>,
    metrics: DisplayMetrics,
    cache: PictureCache,
    screen: Option<Screen>,
    pub(crate) commands: Vec<Command>,
    /// Keys the launcher has asked its store for and not been answered.
    asked: VecDeque<String>,
}

impl Reader {
    pub(crate) fn on(metrics: DisplayMetrics) -> Self {
        Self::with_launcher(metrics, launcher())
    }

    pub(crate) fn with_launcher(metrics: DisplayMetrics, app: Launcher) -> Self {
        Self {
            runner: AppRunner::with_metrics(app, metrics).showing_colour(colour()),
            metrics,
            cache: PictureCache::default(),
            screen: None,
            commands: Vec::new(),
            asked: VecDeque::new(),
        }
    }

    /// A reader nobody has used, with `installed` on it, at the welcome.
    pub(crate) fn new_owner(installed: &[&str]) -> Self {
        let mut reader = Self::on(panel("clara-bw-391", TextScale::Default, false));
        reader.start();
        reader.lists(installed);
        reader.identity();
        reader.remembers(&[]);
        reader
    }

    fn take(&mut self, mut commands: Vec<Command>) {
        let mut next = 0;
        while next < commands.len() {
            if let Command::Store(StoreRequest::Save { key, .. }) = &commands[next] {
                commands.extend(
                    self.runner
                        .store_result(StoreResult::Saved { key: key.clone() }),
                );
            }
            next += 1;
        }
        for command in &commands {
            match command {
                Command::PutPicture {
                    handle,
                    width,
                    height,
                    format,
                    pixels,
                } => {
                    self.cache
                        .put_report_with(*handle, *width, *height, *format, pixels.clone());
                }
                Command::SetScreen(screen) => self.screen = Some(screen.clone()),
                Command::Store(StoreRequest::Load { key }) => self.asked.push_back(key.clone()),
                _ => {}
            }
        }
        self.commands = commands;
    }

    pub(crate) fn start(&mut self) {
        let commands = self.runner.start();
        self.take(commands);
    }

    pub(crate) fn tap(&mut self, name: &str) {
        self.press(tap(name));
    }

    pub(crate) fn press(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.take(commands);
    }

    fn device(&mut self, result: DeviceResult) {
        let commands = self.runner.device_result(result);
        self.take(commands);
    }

    pub(crate) fn lists(&mut self, installed: &[&str]) {
        self.device(DeviceResult::Apps {
            entries: installed.iter().map(|id| info(id, id, true)).collect(),
        });
    }

    pub(crate) fn identity(&mut self) {
        self.device(DeviceResult::Failed(DeviceError::Backend));
    }

    /// Answers everything the launcher asks its store, which holds `kept`.
    pub(crate) fn remembers(&mut self, kept: &[(&str, &str)]) {
        while let Some(key) = self.asked.pop_front() {
            let value = kept.iter().find(|(name, _)| *name == key);
            let commands = self.runner.store_result(StoreResult::Loaded {
                key,
                value: value.map(|(_, value)| value.as_bytes().to_vec()),
            });
            self.take(commands);
        }
    }

    fn saves(&self) -> Vec<(String, String)> {
        self.commands
            .iter()
            .filter_map(|command| match command {
                Command::Store(StoreRequest::Save { key, value }) => {
                    Some((key.clone(), String::from_utf8_lossy(value).into_owned()))
                }
                _ => None,
            })
            .collect()
    }

    fn installing(&self) -> Vec<String> {
        self.commands
            .iter()
            .filter_map(|command| match command {
                Command::Device(DeviceRequest::InstallApp { id }) => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn words(&self) -> String {
        let screen = self.screen.as_ref().expect("a screen was sent");
        screen
            .layout_with(&self.metrics, &Chrome::measuring(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen was sent")
    }

    /// Whether a place on the drawn page has this action.
    pub(crate) fn links(&self, name: &str) -> bool {
        let links = self.screen().nodes.iter().filter_map(|node| match node {
            kobo_ui::Node::Picture { links, .. } => Some(links),
            _ => None,
        });
        links.flatten().any(|link| link.action == tap(name))
    }

    pub(crate) fn answers(&mut self, result: StoreResult) {
        if let StoreResult::Loaded { key, .. } = &result {
            self.asked.retain(|asked| asked != key);
        }
        let commands = self.runner.store_result(result);
        self.take(commands);
    }

    /// Told of a place, as another app or the runtime would.
    pub(crate) fn is_told(&mut self, place: &str) {
        let commands = self.runner.open_document(format!("place:{place}"));
        self.take(commands);
    }

    /// A press on a keyboard beside the reader.
    pub(crate) fn types(&mut self, key: kobo_sdk::Key) {
        let commands = self.runner.key(kobo_sdk::KeyPress::plain(key));
        self.take(commands);
    }

    pub(crate) fn comes_back(&mut self) {
        for state in [
            kobo_sdk::Lifecycle::Background,
            kobo_sdk::Lifecycle::Foreground,
        ] {
            let commands = self.runner.lifecycle(state);
            self.take(commands);
        }
    }

    pub(crate) fn launcher_mut(&mut self) -> &mut Launcher {
        self.runner.app_mut()
    }

    pub(crate) fn launcher(&self) -> &Launcher {
        self.runner.app()
    }

    fn at_home(&self) -> bool {
        matches!(self.runner.app().view, View::Home)
    }

    fn interests(&mut self) {
        self.tap(NEXT);
        self.tap(super::welcome::APPS);
    }

    fn choose(&mut self, bundles: &[&str]) {
        self.interests();
        for bundle in bundles {
            self.tap(&format!("welcome-bundle-{bundle}"));
        }
        self.tap(NEXT);
    }

    fn rendered(&self) -> Surface {
        let screen = self.screen.clone().expect("a screen was sent");
        let chrome = Chrome::for_screen(
            &screen,
            true,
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
        let screen = kobo_ui::ensure_way_back(screen, &chrome, "Cobalt");
        let width = u32::try_from(self.metrics.width).expect("a width");
        let height = u32::try_from(self.metrics.height).expect("a height");
        let mut surface = Surface::new(width as usize, height as usize);
        kobo_ui::render_all(
            &screen,
            &self.metrics,
            &chrome,
            &self.cache,
            &mut surface,
            None,
        );
        surface
    }

    /// Writes what is on the panel to `WELCOME_OUT`, for a person to look at.
    pub(crate) fn paint(&self, name: &str) {
        let Ok(out) = std::env::var("WELCOME_OUT") else {
            return;
        };
        let surface = self.rendered();
        let width = u32::try_from(surface.width).unwrap();
        let height = u32::try_from(surface.height).unwrap();
        let png = if surface.has_colour() {
            let rgb: Vec<u8> = surface
                .pixels
                .iter()
                .enumerate()
                .flat_map(|(at, &grey)| surface.rgb_at(at).unwrap_or([grey; 3]))
                .collect();
            kobo_image::encode_png_rgb(width, height, &rgb)
        } else {
            kobo_image::encode_png_grey(width, height, &surface.pixels)
        }
        .expect("a picture");
        std::fs::create_dir_all(&out).expect("a folder");
        std::fs::write(format!("{out}/{name}.png"), png).expect("written");
    }
}

/// The middle of every place on a page that is one picture.
fn drawn_places(screen: &Screen, layout: &kobo_ui::Layout) -> Vec<(i32, i32)> {
    let Some(kobo_ui::Node::Picture {
        source,
        links,
        bleed: true,
        ..
    }) = screen.nodes.first()
    else {
        return Vec::new();
    };
    let whole = |side: u32| i32::try_from(side).expect("a side of a panel");
    let at = layout
        .nodes
        .iter()
        .map(|node| node.rect)
        .find(|rect| (rect.width, rect.height) == (whole(source.0), whole(source.1)))
        .expect("a drawn page is shown at its own size");
    links
        .iter()
        .map(|link| {
            (
                at.x + whole(link.x + link.width / 2),
                at.y + whole(link.y + link.height / 2),
            )
        })
        .collect()
}

/// Everything an owner can tap on `screen`, asked the way the runtime asks:
/// a control that is drawn and whose middle leads somewhere else is no
/// control. The two edges are where a page is turned. A drawn page is one
/// picture, whose places are looked for in the same way.
fn reachable(screen: &Screen, metrics: &DisplayMetrics) -> BTreeSet<ActionId> {
    // A bar that hides is not there until somebody asks for it.
    let layout = if screen.auto_hide_top_bar {
        let mut screen = screen.clone();
        screen.top_bar = None;
        screen.layout_with(metrics, &Chrome::with_back(false))
    } else {
        screen.layout_with(metrics, &super::welcome::chrome(screen))
    };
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
        .chain(drawn_places(screen, &layout))
        .chain([(1, middle), (metrics.width - 2, middle)])
        .filter_map(|(x, y)| layout.hit_test(x, y))
        .collect()
}

#[test]
fn choosing_an_interest_changes_only_its_check_and_the_footer() {
    let metrics = panel("clara-bw-391", TextScale::Default, false);
    let mut reader = Reader::with_launcher(
        metrics,
        Launcher {
            drawn_in_tests: true,
            ..launcher()
        },
    );
    reader.start();
    reader.lists(&SHIPPED);
    reader.identity();
    reader.remembers(&[]);
    reader.interests();
    let before = reader.rendered();
    reader.tap("welcome-bundle-books");
    let after = reader.rendered();
    // Leave the text and engravings alone when a choice changes. The bottom
    // band switches from a disabled control to an enabled Review apps.
    let mut changes = 0;
    for (y, (left, right)) in before
        .pixels
        .chunks(before.width)
        .zip(after.pixels.chunks(after.width))
        .take(before.height - 180)
        .enumerate()
    {
        assert_eq!(&left[120..], &right[120..], "unexpected change on line {y}");
        changes += usize::from(left[..120] != right[..120]);
    }
    assert!(changes > 0, "the check must be visible");
}

#[test]
fn setup_preview_keeps_its_links_when_settings_has_a_native_back_bar() {
    let metrics = panel("clara-bw-391", TextScale::Default, false);
    let mut cx = AppRunner::with_metrics(launcher(), metrics).context();
    let mut preview = Welcome::preview();
    for next in [
        NEXT,
        super::welcome::APPS,
        "welcome-bundle-books",
        NEXT,
        DONE,
    ] {
        let screen = preview.screen(&mut cx);
        assert!(screen.owns_back);
        assert!(screen.top_bar.is_some());
        let shown = kobo_ui::ensure_way_back(screen, &Chrome::measuring(true), "settings");
        let found = reachable(&shown, &metrics);
        assert!(found.contains(&tap(next)), "{next}");
        assert!(!found.contains(&tap(super::welcome::BACK)));
        preview.act(&mut cx, tap(next));
        let _ = cx.take_commands();
    }
}

#[test]
fn every_answer_is_whole_and_reachable_on_every_panel_at_every_text_size() {
    let tests = std::env::current_exe().expect("the test binary has a path");
    let running: Vec<_> = PANELS
        .iter()
        .map(|id| {
            let child = std::process::Command::new(&tests)
                .args([
                    "welcome_tests::every_answer_is_whole_and_reachable_on_this_panel",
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

/// The three ways a reader can be when the question is asked: as it ships,
/// with nothing at all, and with every app a bundle names.
fn standings() -> [(&'static str, Vec<AppInfo>); 3] {
    [
        ("as it ships", catalog(&|id| SHIPPED.contains(&id))),
        ("with no apps", catalog(&|_| false)),
        ("with every app", catalog(&|_| true)),
    ]
}

#[test]
#[ignore = "run once for each panel, in a process of its own, by the test above"]
fn every_answer_is_whole_and_reachable_on_this_panel() {
    let id = std::env::var(PANEL).unwrap_or_else(|_| "clara-bw-391".to_owned());
    let (mut screens, mut drawn) = (0, 0);
    for sideways in [false, true] {
        for scale in TextScale::STEPS {
            let metrics = panel(&id, scale, sideways);
            let runner = AppRunner::with_metrics(launcher(), metrics);
            let mut context = runner.context();
            kobo_ui::with_text_scale(scale, || {
                let on = format!("{id} {scale:?} sideways {sideways}");
                let retry = super::unsaved_setup();
                assert!(whole(&retry, &metrics), "{on}, unsaved setup");
                let buttons = reachable(&retry, &metrics);
                for name in [super::ONCE, super::SAVE_SETTINGS, super::RETRY_SAVE] {
                    assert!(buttons.contains(&tap(name)), "{on}, {name}");
                }
                screens += walk(&mut context, &on, false);
                // A drawn page is the same at every size of text it is used for.
                if scale == TextScale::Default && context.draws_pages() {
                    walk(&mut context, &format!("{on}, drawn"), true);
                    drawn += 1;
                }
            });
        }
    }
    // A walk that stopped short would pass by checking nothing.
    assert!(screens > 18 * 64 * 3, "only {screens} screens were checked");
    assert!(drawn > 0, "no drawn page was checked");
}

/// Draws each screen and holds it to the same three things: all of it is
/// there, no line is cut short, and what should be tapped can be.
struct Check<'a> {
    context: &'a mut Context,
    metrics: DisplayMetrics,
    on: &'a str,
    drawn: bool,
    checked: usize,
}

impl Check<'_> {
    fn screen(
        &mut self,
        welcome: &mut Welcome,
        expected: &[&str],
        what: &str,
    ) -> BTreeSet<ActionId> {
        let on = self.on;
        let screen = welcome.screen(self.context);
        let _ = self.context.take_commands();
        assert!(
            whole(&screen, &self.metrics),
            "{on}, {what}: {:?}",
            screen
                .diagnostics(&self.metrics, &super::welcome::chrome(&screen))
                .issues
        );
        let found = reachable(&screen, &self.metrics);
        if matches!(welcome.step, Step::Start | Step::Poem(_)) {
            assert!(
                screen.owns_back || found.contains(&tap(super::welcome::BACK)),
                "{on}, {what}: missing back navigation"
            );
        }
        for name in expected {
            assert!(
                found.contains(&tap(name)),
                "{on}, {what}: {name} cannot be tapped"
            );
        }
        self.checked += 1;
        found
    }

    /// Every bundle is somewhere on the question, whatever is ticked.
    fn question(&mut self, welcome: &mut Welcome, any: bool) {
        let expected: &[&str] = if any { &[SKIP, NEXT] } else { &[SKIP] };
        let mut seen = BTreeSet::new();
        for page in 0..BUNDLES.len() {
            welcome.step = Step::Choose(page);
            let found = self.screen(welcome, expected, "the question");
            let more = found.contains(&tap(MORE));
            seen.extend(found);
            if !more {
                break;
            }
        }
        for bundle in BUNDLES {
            assert!(
                seen.contains(&tap(&format!("welcome-bundle-{}", bundle.id))),
                "{}: {} cannot be chosen",
                self.on,
                bundle.id
            );
        }
    }

    /// Every app the answer offers is on some page of the list, and every
    /// page of it has a way on.
    fn list(&mut self, welcome: &mut Welcome, answer: &[bool], entries: &[AppInfo], what: &str) {
        let on = self.on;
        let offered: BTreeSet<&str> = BUNDLES
            .iter()
            .zip(answer)
            .filter(|(_, chosen)| **chosen)
            .flat_map(|(bundle, _)| bundle.picks)
            .map(|pick| pick.id)
            .filter(|id| {
                entries
                    .iter()
                    .any(|app| app.id == *id && !app.is_installed())
            })
            .collect();
        let expected: &[&str] = if offered.is_empty() { &[DONE] } else { &[] };
        let mut seen = BTreeSet::new();
        for page in 0..=offered.len() {
            welcome.step = Step::Review(page);
            let found = self.screen(welcome, expected, what);
            assert!(
                found.contains(&tap(INSTALL)) || found.contains(&tap(DONE)),
                "{on}, {what}: there is no way on"
            );
            seen.extend(found);
            if page + 1 >= welcome.review_pages() {
                break;
            }
        }
        for id in &offered {
            assert!(
                seen.contains(&tap(&format!("welcome-app-{id}"))),
                "{on}, {what}: {id} is offered and not listed"
            );
        }
    }

    /// Each app by name while it installs, and every way it can end.
    fn endings(&mut self, welcome: &mut Welcome) {
        // Of the drawn ones, the one whose name takes the most room will do.
        let longest = picks().map(|pick| pick.name.len()).max();
        for pick in picks() {
            if self.drawn && Some(pick.name.len()) != longest {
                continue;
            }
            for stopping in [false, true] {
                welcome.show_installing(pick, stopping);
                // Pressed once, Stop has been taken and is no button any more.
                let expected: &[&str] = if stopping { &[] } else { &[STOP] };
                self.screen(welcome, expected, pick.name);
            }
        }
        let all: Vec<&'static Pick> = picks().collect();
        for failed in [1, 2, 7, all.len()] {
            for why in [
                None,
                Some(DeviceError::Unreachable),
                Some(DeviceError::Backend),
                Some(DeviceError::Integrity),
            ] {
                welcome.show_short(&all[..failed], all.len() - failed, why);
                self.screen(welcome, &[DONE, AGAIN], "some apps missing");
            }
        }
    }
}

/// Goes through the whole welcome, as pictures when `drawn` and as ordinary
/// controls when not. Drawing takes longer, so it is asked for one answer at
/// a time and for all of them, not for every mixture.
fn walk(context: &mut Context, on: &str, drawn: bool) -> usize {
    use super::welcome::{APPS, BOOKS, SAMPLE};
    let metrics = context.metrics();
    let mut check = Check {
        context,
        metrics,
        on,
        drawn,
        checked: 0,
    };
    let mut preview = Welcome::preview();
    let mut welcome = Welcome::default();
    if !drawn {
        preview.lay_out();
        welcome.lay_out();
    }
    check.screen(&mut preview, &[SKIP, NEXT], "preview");
    preview.step = Step::Start;
    check.screen(&mut preview, &[BOOKS, APPS, SKIP, SAMPLE], "preview start");
    check.screen(&mut welcome, &[SKIP, NEXT], "welcome");
    welcome.step = Step::Start;
    check.screen(&mut welcome, &[BOOKS, APPS, SKIP, SAMPLE], "start page");
    for page in 0..12 {
        welcome.step = Step::Poem(page);
        let actions = check.screen(&mut welcome, &[SKIP, NEXT], "poem");
        if !actions.contains(&tap(MORE)) {
            break;
        }
    }
    welcome.step = Step::Offline;
    check.screen(&mut welcome, &[SKIP, WIFI, AGAIN], "no connection");
    let standings = standings();
    let every = (1_usize << BUNDLES.len()) - 1;
    for answer in 0..=every {
        if drawn && answer != every && answer.count_ones() > 1 {
            continue;
        }
        let chosen: Vec<bool> = (0..BUNDLES.len())
            .map(|at| (answer >> at) & 1 == 1)
            .collect();
        welcome.choose_only(&chosen);
        check.question(&mut welcome, answer != 0);
        if answer == 0 {
            continue;
        }
        for (standing, entries) in &standings {
            // The two ends will do for drawn pages: every app, and none.
            if drawn && *standing == "as it ships" {
                continue;
            }
            welcome.with_catalog(check.context, entries);
            let what = format!("answer {chosen:?} {standing}");
            check.list(&mut welcome, &chosen, entries, &what);
        }
    }
    welcome.choose_only(&[true; BUNDLES.len()]);
    welcome.with_catalog(check.context, &catalog(&|_| false));
    check.endings(&mut welcome);
    check.checked
}

#[test]
fn a_new_owner_sees_the_welcome_before_the_grid() {
    let reader = Reader::new_owner(&SHIPPED);
    assert!(reader.words().contains("Welcome to Cobalt"));
    assert!(!reader.at_home());
}

#[test]
fn choosing_books_records_the_start_page_and_opens_the_library() {
    let mut reader = Reader::new_owner(&SHIPPED);
    reader.tap(NEXT);
    assert!(reader.words().contains("Arrange apps"));
    reader.tap(super::welcome::BOOKS);
    reader.tap(super::welcome::APPS);
    reader.tap(SKIP);
    assert!(reader
        .saves()
        .contains(&(super::START_PAGE.into(), "books".into())));
    assert!(reader.saves().contains(&(WELCOMED.into(), "done".into())));
    assert!(matches!(
        reader.runner.app().view,
        View::Starting(super::BOOKS)
    ));
    let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
    reader.start();
    reader.lists(&SHIPPED);
    reader.identity();
    reader.remembers(&[
        (super::START_PAGE, "books"),
        (WELCOMED, "done"),
        (super::whats_new::SEEN, env!("CARGO_PKG_VERSION")),
    ]);
    assert!(matches!(
        reader.runner.app().view,
        View::Starting(super::BOOKS)
    ));
    reader.runner.app_mut().view = View::Home;
    reader.tap("start-apps");
    assert!(reader
        .saves()
        .contains(&(super::START_PAGE.into(), "apps".into())));
}

#[test]
fn every_first_install_review_offers_browse_once() {
    let only_browse = || {
        let mut reader = Reader::new_owner(&[]);
        reader.device(DeviceResult::Apps {
            entries: vec![info("browser", "Browse", false)],
        });
        reader
    };
    let check = |mut reader: Reader| {
        assert!(reader.words().contains("Install 1 app"));
        reader.tap(INSTALL);
        assert_eq!(reader.installing(), ["browser"]);
        reader.device(DeviceResult::Done);
        assert!(reader.at_home());
    };
    for bundle in BUNDLES {
        let mut reader = only_browse();
        reader.choose(&[bundle.id]);
        check(reader);
    }
    let mut reader = only_browse();
    reader.choose(&["puzzles", "news"]);
    check(reader);
}

#[test]
fn going_back_from_interests_to_the_poem_only_offers_verses() {
    use super::welcome::{APPS, BACK, SAMPLE};
    let mut reader = Reader::new_owner(&SHIPPED);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|id| SHIPPED.contains(&id)),
    });
    for action in [NEXT, APPS, "welcome-bundle-puzzles", NEXT] {
        reader.tap(action);
    }
    assert!(reader.words().contains("Install 5 apps"));

    for action in [BACK, BACK, SAMPLE, NEXT] {
        reader.tap(action);
    }
    assert!(reader.words().contains("Install 1 app"));
    assert!(reader.installing().is_empty());
    reader.tap(INSTALL);
    assert_eq!(reader.installing(), ["verses"]);
}

#[test]
fn back_keeps_choices_and_individual_changes_until_review() {
    let mut reader = Reader::new_owner(&SHIPPED);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|id| SHIPPED.contains(&id)),
    });
    reader.interests();
    assert!(reader.words().contains("What interests you?"));
    reader.tap(NEXT);
    assert!(reader.words().contains("What interests you?"));
    reader.tap("welcome-bundle-puzzles");
    reader.tap(super::welcome::BACK);
    assert!(reader.words().contains("Where should Cobalt open?"));
    reader.tap(super::welcome::APPS);
    reader.tap(NEXT);
    assert!(reader.words().contains("Install 5 apps"));
    assert!(reader.installing().is_empty());
    reader.tap("welcome-app-sudoku");
    reader.tap(super::welcome::BACK);
    reader.tap(NEXT);
    assert!(reader.words().contains("Install 4 apps"));
    assert!(reader.installing().is_empty());
}

#[test]
fn an_owner_who_has_opened_an_app_never_sees_the_welcome_and_is_asked_nothing_more() {
    let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
    reader.start();
    reader.lists(&SHIPPED);
    reader.identity();
    let first: Vec<String> = reader.asked.iter().cloned().collect();
    assert!(
        !first.contains(&WELCOMED.to_owned()),
        "asked at once: {first:?}"
    );
    let answers = first.len();
    reader.remembers(&[(RECENT, "rss")]);
    assert!(
        reader.asked.is_empty() && answers <= 9,
        "a settled reader was asked more: {:?} after {first:?}",
        reader.asked
    );
    assert!(reader.at_home());
    assert!(!reader.words().contains("Welcome to Cobalt"));
}

#[test]
fn an_owner_who_skipped_the_welcome_or_read_earlier_notes_never_sees_it() {
    for settled_by in [WELCOMED, super::whats_new::SEEN] {
        let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
        reader.start();
        reader.lists(&SHIPPED);
        reader.identity();
        reader.remembers(&[(settled_by, "0.3.41")]);
        assert!(reader.at_home(), "{settled_by}");
        assert!(
            !reader.words().contains("Welcome to Cobalt"),
            "{settled_by}"
        );
    }
}

#[test]
fn a_store_that_cannot_be_read_shows_the_grid() {
    let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
    reader.start();
    reader.lists(&SHIPPED);
    reader.identity();
    while reader.asked.pop_front().is_some() {
        let commands = reader
            .runner
            .store_result(StoreResult::Denied(kobo_sdk::StoreError::BadKey));
        reader.take(commands);
    }
    assert!(reader.at_home());
    assert!(!reader.words().contains("Welcome to Cobalt"));
}

#[test]
fn a_failed_save_keeps_the_chosen_destination_and_retries_only_the_missing_write() {
    let mut reader = Reader::new_owner(&SHIPPED);
    reader.tap(NEXT);
    reader.tap(super::welcome::BOOKS);
    // Drive the replies by hand so a second tap can arrive before each one.
    let runner = &mut reader.runner;
    let saves = |commands: &[Command], wanted: &str| {
        assert!(commands.iter().any(|c| matches!(c,
            Command::Store(StoreRequest::Save { key, .. }) if key == wanted)));
        assert!(!commands.iter().any(|c| matches!(
            c,
            Command::Launch(_) | Command::Device(DeviceRequest::InstallApp { .. })
        )));
    };
    let full = || StoreResult::Denied(kobo_sdk::StoreError::NoRoom);
    saves(&runner.action(tap(SKIP)), super::START_PAGE);
    assert!(runner.action(tap(SKIP)).is_empty());
    runner.store_result(full());
    assert!(runner.app().finishing.as_ref().unwrap().failed);
    saves(&runner.action(tap(super::RETRY_SAVE)), super::START_PAGE);
    assert!(runner.action(tap(super::RETRY_SAVE)).is_empty());
    let commands = runner.store_result(StoreResult::Saved {
        key: super::START_PAGE.into(),
    });
    saves(&commands, WELCOMED);
    runner.store_result(full());
    assert!(runner
        .action(tap(super::SAVE_SETTINGS))
        .contains(&Command::Launch("settings".into())));
    saves(&runner.action(tap(super::RETRY_SAVE)), WELCOMED);
    let done = runner.store_result(StoreResult::Saved {
        key: WELCOMED.into(),
    });
    assert!(done.contains(&Command::Launch("books".into())));
    assert!(runner.app().finishing.is_none());
}

#[test]
fn skipping_at_any_point_leads_home_for_good_and_installs_nothing() {
    for taps in 0..=1 {
        let mut reader = Reader::new_owner(&SHIPPED);
        for _ in 0..taps {
            reader.tap(NEXT);
        }
        reader.tap(SKIP);
        assert!(reader.at_home(), "after {taps} pages");
        assert!(reader.installing().is_empty());
        assert!(reader.saves().iter().any(|(key, _)| key == WELCOMED));
        assert!(!reader.saves().iter().any(|(key, _)| key == RECENT));
    }
}

#[test]
fn the_chosen_apps_install_one_at_a_time_and_come_first_on_the_grid() {
    let mut reader = Reader::new_owner(&SHIPPED);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|id| SHIPPED.contains(&id)),
    });
    reader.choose(&["puzzles"]);
    assert!(reader.words().contains("Install 5 apps"));
    reader.tap(INSTALL);
    for id in ["sudoku", "crossword", "inkling", "nonograms", "browser"] {
        assert_eq!(reader.installing(), [id]);
        assert!(!reader.at_home());
        reader.device(DeviceResult::Done);
    }
    assert!(reader.at_home());
    assert!(reader.installing().is_empty());
    let recent = "sudoku\ncrossword\ninkling\nnonograms\nbrowser".to_owned();
    assert!(reader.saves().contains(&(RECENT.to_owned(), recent)));
    assert!(reader.saves().iter().any(|(key, _)| key == WELCOMED));
}

#[test]
fn an_app_left_out_is_not_installed_and_one_added_is() {
    let mut reader = Reader::new_owner(&[]);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|_| false),
    });
    reader.choose(&["puzzles"]);
    reader.tap("welcome-app-sudoku");
    reader.tap("welcome-app-logicpack");
    reader.tap("welcome-app-browser");
    reader.tap(INSTALL);
    let mut installed = Vec::new();
    while let [id] = reader.installing().as_slice() {
        installed.push(id.clone());
        reader.device(DeviceResult::Done);
    }
    assert_eq!(
        installed,
        ["crossword", "inkling", "nonograms", "logicpack"]
    );
}

#[test]
fn one_failure_is_named_and_the_rest_are_still_installed() {
    let mut reader = Reader::new_owner(&[]);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|_| false),
    });
    reader.choose(&["puzzles"]);
    reader.tap(INSTALL);
    reader.device(DeviceResult::Done);
    reader.device(DeviceResult::Failed(DeviceError::Integrity));
    reader.device(DeviceResult::Done);
    reader.device(DeviceResult::Done);
    reader.device(DeviceResult::Done);
    let said = reader.words();
    assert!(
        said.contains("4 apps are ready") && said.contains("Not installed: Crossword."),
        "{said}"
    );
    reader.tap(AGAIN);
    assert_eq!(reader.installing(), ["crossword"]);
    reader.device(DeviceResult::Done);
    assert!(reader.at_home());
}

#[test]
fn a_lost_connection_ends_the_installs_at_once_and_keeps_what_arrived() {
    let mut reader = Reader::new_owner(&[]);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|_| false),
    });
    reader.choose(&["puzzles"]);
    reader.tap(INSTALL);
    reader.device(DeviceResult::Done);
    reader.device(DeviceResult::Failed(DeviceError::Unreachable));
    assert!(reader.installing().is_empty(), "nothing more is tried");
    let said = reader.words();
    assert!(
        said.contains("1 app is ready") && said.contains("Wi-Fi"),
        "{said}"
    );
    reader.tap(DONE);
    assert!(reader.at_home());
    assert!(reader
        .saves()
        .contains(&(RECENT.to_owned(), "sudoku".to_owned())));
}

#[test]
fn a_reader_without_a_connection_keeps_the_choices_until_there_is_one() {
    let mut reader = Reader::new_owner(&[]);
    reader.device(DeviceResult::Failed(DeviceError::Unreachable));
    reader.choose(&["news", "puzzles"]);
    assert!(reader.words().contains("Check availability"));
    reader.tap(INSTALL);
    assert!(reader.installing().is_empty());
    reader.device(DeviceResult::Failed(DeviceError::Unreachable));
    assert!(reader.words().contains("Check your Wi-Fi"));
    reader.tap(AGAIN);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|_| false),
    });
    // The list is new, so it is shown before anything on it is installed.
    assert!(reader.installing().is_empty());
    assert!(reader.words().contains("Install 6 apps"));
    reader.tap(INSTALL);
    assert_eq!(reader.installing(), ["sudoku"]);
}

#[test]
fn stop_finishes_the_app_under_way_and_starts_no_more() {
    let mut reader = Reader::new_owner(&[]);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|_| false),
    });
    reader.choose(&["puzzles"]);
    reader.tap(INSTALL);
    reader.tap(STOP);
    assert!(!reader.at_home(), "the install under way is still said");
    reader.device(DeviceResult::Done);
    assert!(reader.at_home());
    assert!(reader.installing().is_empty());
}

#[test]
fn an_app_the_catalog_lacks_or_this_cobalt_cannot_run_is_not_offered() {
    let mut reader = Reader::new_owner(&[]);
    let mut entries = catalog(&|_| false);
    entries.retain(|app| app.id != "crossword");
    for app in &mut entries {
        if app.id == "inkling" {
            app.minimum_cobalt_version = "99.0.0".to_owned();
        }
    }
    reader.device(DeviceResult::Apps { entries });
    reader.choose(&["puzzles"]);
    let said = reader.words();
    assert!(said.contains("Sudoku") && !said.contains("Crossword") && !said.contains("Inkling"));
    assert!(said.contains("Install 3 apps"), "{said}");
}

#[test]
fn what_an_app_may_do_is_said_before_it_is_installed() {
    let mut reader = Reader::new_owner(&[]);
    reader.device(DeviceResult::Apps {
        entries: catalog(&|_| false),
    });
    reader.choose(&["news"]);
    let words = reader.words();
    assert_eq!(words.matches("Can go online").count(), 3);
    assert!(words.contains("adjust the front light"));
    assert!(words.contains("use Bluetooth"));
}

#[test]
fn an_empty_catalog_does_not_claim_the_owner_has_every_app() {
    let mut reader = Reader::new_owner(&[]);
    reader.device(DeviceResult::Apps {
        entries: Vec::new(),
    });
    reader.choose(&["puzzles"]);
    assert!(reader.words().contains("No apps available"));
    reader.tap(super::welcome::BACK);
    assert!(reader.words().contains("What interests you?"));
    reader.tap(SKIP);
    assert!(reader.at_home());
    assert!(reader.installing().is_empty());
}

/// Draws the welcome for a person to look at, when `WELCOME_OUT` says where.
#[test]
fn capture_the_welcome_when_requested() {
    let id = std::env::var("PANEL").unwrap_or_else(|_| "clara-bw-391".into());
    let scale = std::env::var("SCALE")
        .ok()
        .and_then(|step| step.parse::<usize>().ok())
        .map_or(TextScale::Default, |step| TextScale::STEPS[step]);
    if std::env::var("WELCOME_OUT").is_err() {
        return;
    }
    let metrics = panel(&id, scale, std::env::var("SIDEWAYS").is_ok());
    kobo_ui::with_text_scale(scale, || {
        let capture = || {
            Reader::with_launcher(
                metrics,
                Launcher {
                    drawn_in_tests: std::env::var_os("WELCOME_LAYOUT").is_none(),
                    ..launcher()
                },
            )
        };
        let mut reader = capture();
        reader.start();
        reader.lists(&SHIPPED);
        reader.identity();
        reader.remembers(&[]);
        reader.paint("1-page");
        reader.tap(NEXT);
        reader.paint("2-home");
        reader.tap(super::welcome::SAMPLE);
        reader.paint("3-poem");
        reader.tap(super::welcome::BACK);
        reader.tap(super::welcome::APPS);
        reader.paint("4-choose");
        reader.device(DeviceResult::Apps {
            entries: catalog(&|id| SHIPPED.contains(&id)),
        });
        for bundle in ["puzzles", "news"] {
            reader.tap(&format!("welcome-bundle-{bundle}"));
        }
        reader.paint("5-chosen");
        reader.tap(NEXT);
        reader.paint("6-review");
        reader.tap(INSTALL);
        reader.device(DeviceResult::Done);
        reader.paint("7-installing");
        reader.device(DeviceResult::Failed(DeviceError::Unreachable));
        reader.paint("8-short");
        reader.tap(DONE);
        reader.lists(&["sudoku", "rss", "gutenbird", "audiobook", "todo", "hn"]);
        reader.paint("9-home");

        let fresh = || {
            let mut reader = capture();
            reader.start();
            reader.lists(&SHIPPED);
            reader.identity();
            reader.remembers(&[]);
            reader
        };
        let every: Vec<&str> = BUNDLES.iter().map(|bundle| bundle.id).collect();
        let mut reader = fresh();
        reader.device(DeviceResult::Failed(DeviceError::Unreachable));
        reader.choose(&["puzzles"]);
        reader.tap(INSTALL);
        reader.device(DeviceResult::Failed(DeviceError::Unreachable));
        reader.paint("a-offline");
        let mut reader = fresh();
        reader.device(DeviceResult::Apps {
            entries: catalog(&|_| true),
        });
        reader.choose(&["puzzles", "news"]);
        reader.paint("b-have");
        let mut reader = fresh();
        reader.device(DeviceResult::Apps {
            entries: catalog(&|id| SHIPPED.contains(&id)),
        });
        for action in [NEXT, super::welcome::APPS, "set-puzzles"] {
            reader.tap(action);
        }
        reader.paint("puzzles-review");
        for action in [super::welcome::BACK; 3] {
            reader.tap(action);
        }
        reader.choose(&every);
        for page in 1..=4 {
            reader.paint(&format!("c-all-{page}"));
            reader.tap(MORE);
        }
    });
}
