//! Host-process runtime simulation with real launcher/apps and shared policy.
//! Applications keep the reader's rules as far as this computer can hold them
//! to it (see `process`). Kernel suspend and physical hardware remain
//! uncalibrated.
pub(super) mod power;
use crate::{process::AppProcess, AppServer, AppSession, CaptureSource, Message};
use kobo_protocol::Lifecycle;
use kobod::navigation::{self, BackRoute, Visit};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Program {
    pub executable: PathBuf,
    pub source: CaptureSource,
}

struct Hosted {
    id: u64,
    name: String,
    child: AppProcess,
    session: AppSession,
    used: Instant,
    /// The way here through tapped links, which Back leads out along.
    visit: Visit,
}
impl Drop for Hosted {
    fn drop(&mut self) {
        self.session.writer.close();
    }
}

impl AppSession {
    pub(super) fn route_input(&self, message: &Message) -> io::Result<bool> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        if !state.runtime_navigation {
            return Ok(true);
        }
        if state.lifecycle == Lifecycle::Background {
            return Ok(false);
        }
        if state.power_state != kobod::power::State::Awake {
            state.power_request = Some(power::Input::Wake(kobod::power::WakeReason::Touch));
            return Ok(false);
        }
        let is_back =
            matches!(message, Message::Action { action } if *action == kobo_ui::ActionId::BACK);
        if state.held_diagnostics.is_some() {
            // Nothing of this application's is on the panel to be answered,
            // as on a reader. Only the way back is.
            if matches!(message, Message::Action { action } if kobod::opening::leaves(*action)) {
                state.leave();
            }
            return Ok(false);
        }
        if state.app_name != "launcher"
            && state.screen.is_a_place()
            && matches!(message,Message::Action{action} if *action==kobo_ui::PLACE_HOME)
        {
            state.navigation.clear();
            state.leaving = false;
            state.back_offer.clear();
            state.navigation.push_back("launcher".into());
            return Ok(false);
        }
        match navigation::route(
            is_back,
            state.screen.owns_back,
            state.screen.overlay.is_some(),
        ) {
            BackRoute::Deliver => {
                if matches!(message, Message::Action { .. }) && !is_back {
                    let millis = state.time.now()?.monotonic_millis;
                    state.tap.given(millis);
                }
                Ok(true)
            }
            BackRoute::Offer if state.back_offer.repeats(1, state.screen.overlay.is_some()) => {
                Ok(false)
            }
            BackRoute::Offer => {
                let millis = state.time.now()?.monotonic_millis;
                state.back_offer.offer(1, millis);
                Ok(true)
            }
            BackRoute::Leave => {
                state.leave();
                Ok(false)
            }
        }
    }

    fn next_launch(&self) -> io::Result<Option<String>> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        if state.lifecycle == Lifecycle::Background {
            state.navigation.clear();
            state.back_offer.clear();
            state.leaving = false;
            return Ok(None);
        }
        let millis = state.time.now()?.monotonic_millis;
        if state.back_offer.take_expired(1, millis) {
            state.navigation.clear();
            state.navigation.push_back("launcher".into());
            state.record("Back deadline reached; returning to launcher".into());
        }
        Ok(state.navigation.pop_front())
    }
}

impl AppSession {
    /// Whether what [`Self::next_launch`] just gave was the way back out, and
    /// whether a tap stands behind it. Both are spent by asking.
    fn why_launched(&self) -> io::Result<(bool, bool)> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        let millis = state.time.now()?.monotonic_millis;
        let leaving = std::mem::take(&mut state.leaving);
        Ok((leaving, state.tap.spend(millis)))
    }
}

fn start(
    server: &AppServer,
    socket: &Path,
    name: &str,
    program: &Program,
    id: u64,
) -> io::Result<Hosted> {
    let mut child = AppProcess::start(&program.executable, socket)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let accepted = (|| loop {
        if let Some(session) = server.try_accept_app()? {
            {
                let mut state = session
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?;
                if state.app_name != name {
                    session.writer.close();
                    return Err(io::Error::other(
                        "launched app reported a different identity",
                    ));
                }
                state.capture_source = program.source.clone();
                state.process_id = Some(child.id());
            }
            return Ok(session);
        }
        if let Some(ended) = child.ended()? {
            return Err(io::Error::other(format!("{name}: {ended}")));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "{name} did not connect within 10 seconds"
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    })();
    match accepted {
        Ok(session) => Ok(Hosted {
            id,
            name: name.into(),
            child,
            session,
            used: Instant::now(),
            visit: Visit::default(),
        }),
        Err(error) => Err(error),
    }
}

fn switch(apps: &mut [Hosted], front: u64, wanted: u64) -> io::Result<u64> {
    let Some(next) = apps.iter().position(|app| app.id == wanted) else {
        return Ok(front);
    };
    if front == wanted {
        return Ok(front);
    }
    if let Some(previous) = apps.iter().position(|app| app.id == front) {
        if apps[previous].session.writer.connected() {
            let request = apps
                .iter()
                .find(|app| app.name == "launcher")
                .and_then(|home| {
                    home.session
                        .state
                        .lock()
                        .ok()?
                        .selection
                        .request(&apps[previous].name)
                });
            if let Some(request) = request {
                send(apps, front, request)?;
            }
            apps[previous]
                .session
                .send_lifecycle(Lifecycle::Background)?;
        }
        // Move the one panel's history into the foreground app. Background
        // screens are retained without performing physical/panel submissions.
        let mut old = apps[previous]
            .session
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        // The list of open applications goes with the application it was
        // over, whatever brought the next one forward. If it was drawn, the
        // panel holds the list and the picture of what is under it was taken
        // then, and what this application shows is put back to its own
        // screen for when it returns.
        if old.switcher.take().is_some_and(|open| open.drawn()) {
            old.update_chrome();
            old.compose_chrome();
        } else {
            old.take_picture();
        }
        let mut target = apps[next]
            .session
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        old.hand_over(&mut target);
    }
    if let Some(previous) = apps.iter_mut().find(|app| app.id == front) {
        previous.visit = Visit::default();
    }
    apps[next].used = Instant::now();
    apps[next].session.send_lifecycle(Lifecycle::Foreground)?;
    {
        let mut state = apps[next]
            .session
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        state.update_chrome();
        state.commit_frame();
        state.record(format!("foreground: {}", apps[next].name));
    }
    Ok(wanted)
}

/// Leaves the application on the panel for the one its link was tapped in, or
/// for Home.
fn go_back(apps: &mut [Hosted], front: u64) -> io::Result<u64> {
    let (to, visit) = apps
        .iter()
        .find(|app| app.id == front)
        .and_then(|app| app.visit.back(|id| apps.iter().any(|app| app.id == id)))
        .unwrap_or((1, Visit::default()));
    let front = switch(apps, front, to)?;
    resume_visit(apps, front, visit);
    Ok(front)
}

/// After [`switch`], which ends the visit of whatever it takes off the panel.
fn resume_visit(apps: &mut [Hosted], front: u64, visit: Visit) {
    if let Some(app) = apps.iter_mut().find(|app| app.id == front) {
        app.visit = visit;
    }
}

fn hand_link(apps: &[Hosted], id: u64, target: String) -> io::Result<()> {
    send(apps, id, Message::Launch { name: target })
}

fn send(apps: &[Hosted], id: u64, message: Message) -> io::Result<()> {
    let Some(app) = apps.iter().find(|app| app.id == id) else {
        return Ok(());
    };
    crate::write_shared(
        &app.session.writer,
        &kobo_protocol::Frame {
            version: kobo_protocol::VERSION,
            request_id: 0,
            message,
        },
    )
}

/// The application a tapped link opens in, of those in this simulation.
fn link_handler(
    server: &AppServer,
    programs: &BTreeMap<String, Program>,
    sender: &str,
    target: &str,
) -> io::Result<Option<&'static str>> {
    let catalog = server
        .apps
        .lock()
        .map_err(|_| io::Error::other("catalog unavailable"))?;
    Ok(kobo_catalog::links::handler(target, sender, |id| {
        if !programs.contains_key(id) {
            return None;
        }
        catalog
            .catalog
            .iter()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.installed_version.clone())
    }))
}

fn open_program(
    server: &AppServer,
    socket: &Path,
    programs: &BTreeMap<String, Program>,
    apps: &mut Vec<Hosted>,
    front: u64,
    next_id: &mut u64,
    name: &str,
) -> io::Result<u64> {
    let available = {
        let catalog = server
            .apps
            .lock()
            .map_err(|_| io::Error::other("catalog unavailable"))?;
        catalog
            .catalog
            .iter()
            .find(|entry| entry.id == name)
            .is_none_or(kobo_protocol::AppInfo::is_installed)
    };
    if !available {
        Err(io::Error::other(format!(
            "{name} is not installed in this simulation"
        )))
    } else if let Some(id) = apps.iter().find(|app| app.name == name).map(|app| app.id) {
        Ok(id)
    } else if let Some(program) = programs.get(name) {
        let id = *next_id;
        *next_id = next_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("session identities exhausted"))?;
        make_room(apps, front)
            .and_then(|()| start(server, socket, name, program, id))
            .map(|app| {
                apps.push(app);
                id
            })
    } else {
        Err(io::Error::other(format!(
            "{name} is not included in this simulation"
        )))
    }
}

fn make_room(apps: &mut Vec<Hosted>, front: u64) -> io::Result<()> {
    let places: Vec<u64> = apps
        .iter()
        .filter(|app| app.id == 1 || navigation::is_place(&app.name))
        .map(|app| app.id)
        .collect();
    if apps.len() - places.len() < navigation::MAX_OTHERS {
        return Ok(());
    }
    let seen = apps
        .iter()
        .map(|app| {
            let tasks = app
                .session
                .state
                .lock()
                .ok()
                .and_then(|state| state.tasks.clone());
            let busy = tasks
                .and_then(|tasks| tasks.lock().ok().map(|tasks| tasks.in_flight() > 0))
                .unwrap_or(true);
            (app.id, app.used, busy)
        })
        .collect::<Vec<_>>();
    let index = navigation::eviction(&seen, front, &places)
        .ok_or_else(|| io::Error::other("all process slots are protected"))?;
    apps.remove(index);
    Ok(())
}

fn admit_power_fault(session: &AppSession, power: &mut power::Controller) -> io::Result<()> {
    if let Some(command) = session.take_power_fault()? {
        if !power.inject(&command) {
            session
                .state
                .lock()
                .map_err(|_| io::Error::other("app state unavailable"))?
                .record("synthetic power fault refused: host not awake or slot occupied".into());
        }
    }
    Ok(())
}

/// Opens what the application in front asked for, and returns the one in front
/// afterwards. A link goes by the same rule the reader follows: to whichever
/// installed app declares it if somebody `tapped` it, else to the browser.
#[allow(
    clippy::too_many_arguments,
    reason = "the loop's own state, borrowed for one step"
)]
fn launch(
    server: &AppServer,
    socket: &Path,
    programs: &BTreeMap<String, Program>,
    apps: &mut Vec<Hosted>,
    front: u64,
    next_id: &mut u64,
    target: &str,
    tapped: bool,
) -> io::Result<u64> {
    let web = kobo_protocol::is_web_url(target);
    let (target, place) = kobo_protocol::place_in(target.to_owned());
    let target = target.as_str();
    let mut open = |apps: &mut Vec<Hosted>, name: &str| {
        open_program(server, socket, programs, apps, front, next_id, name)
    };
    let Some(sender) = apps.iter().find(|app| app.id == front) else {
        return Ok(front);
    };
    let (name, visit) = (sender.name.clone(), sender.visit.clone());
    let handler = if web && tapped {
        link_handler(server, programs, &name, target)?
    } else {
        None
    }
    .and_then(|handler| {
        open(apps, handler)
            .map_err(|error| eprintln!("Link kept in the browser: {error}"))
            .ok()
    });
    if web && handler.is_none() && name == kobo_protocol::WEB_BROWSER {
        hand_link(apps, front, target.to_owned())?;
        return Ok(front);
    }
    let wanted = if web {
        kobo_protocol::WEB_BROWSER
    } else {
        target
    };
    let opened = match handler {
        Some(opened) => Ok(opened),
        None => open(apps, wanted),
    };
    if !web && opened.is_err() && navigation::ask_here(&name, target, place.as_deref()) {
        send(
            apps,
            front,
            Message::OpenDocument {
                id: "place:ask-browser".to_owned(),
            },
        )?;
        return Ok(front);
    }
    let instead = (!web && opened.is_err())
        .then(|| navigation::instead(target, place.as_deref()))
        .flatten();
    let (opened, target, place) = match instead {
        Some((app, page)) => (open(apps, app), app, Some(page.to_owned())),
        None => (opened, target, place),
    };
    match opened {
        Ok(opened) => {
            let now = switch(apps, front, opened)?;
            if web || navigation::comes_back(target, place.as_deref()) {
                resume_visit(apps, now, visit.onward(front, now));
            }
            if web {
                hand_link(apps, now, target.to_owned())?;
            } else if let Some(id) = place {
                send(apps, now, Message::OpenDocument { id })?;
            }
            Ok(now)
        }
        Err(error) => {
            eprintln!("Could not open {wanted}: {error}");
            if let Some(app) = apps.iter().find(|app| app.id == front) {
                app.session
                    .state
                    .lock()
                    .map_err(|_| io::Error::other("app state unavailable"))?
                    .record(format!("Could not open {wanted}: {error}"));
            }
            Ok(front)
        }
    }
}

/// Run real SDK programs against the simulated HAL/services. Programs are
/// explicitly selected host binaries; their existence does not grant device
/// trust or bypass SDK capability declarations. Exit ends only these children.
///
/// # Errors
/// Refuses missing launcher, invalid identities, failed starts or lost HTTP IPC.
pub fn run(
    server: AppServer,
    socket: &Path,
    programs: &BTreeMap<String, Program>,
) -> io::Result<()> {
    let server = server.with_runtime_navigation();
    let home_program = programs
        .get("launcher")
        .ok_or_else(|| io::Error::other("runtime simulation needs a launcher"))?;
    if programs.keys().any(|name| !crate::valid_app_name(name)) {
        return Err(io::Error::other("invalid simulator program identity"));
    }
    server.set_nonblocking(true)?;
    prepare_catalog(&server, programs)?;
    let mut apps = vec![start(&server, socket, "launcher", home_program, 1)?];
    let mut front = switch(&mut apps, 0, 1)?;
    let mut next_id = 2_u64;
    let mut power = power::Controller::default();
    println!("Kobo runtime simulator: http://{}", server.local_addr()?);
    loop {
        tell_roster(&server, &apps, front)?;
        let Some(index) = apps.iter().position(|app| app.id == front) else {
            return Err(io::Error::other("foreground app lost"));
        };
        // Back can close a detail app between ticks. Leave the next request
        // queued for its caller instead of serving a disconnected screen.
        if apps[index].session.writer.connected() {
            server.try_serve_one(&apps[index].session)?;
        }
        admit_power_fault(&apps[index].session, &mut power)?;
        power.step(&mut apps, front)?;
        if power.awake() {
            if let Some(target) = apps[index].session.next_launch()? {
                let (leaving, tapped) = apps[index].session.why_launched()?;
                if leaving {
                    front = go_back(&mut apps, front)?;
                    continue;
                }
                front = launch(
                    &server,
                    socket,
                    programs,
                    &mut apps,
                    front,
                    &mut next_id,
                    &target,
                    tapped,
                )?;
            }
        }
        let mut gone = Vec::new();
        for app in &mut apps {
            let ended = app.child.ended()?;
            if let Some(broken) = ended.as_ref().filter(|ended| ended.broken.is_some()) {
                eprintln!("{}: {broken}", app.name);
            }
            if ended.is_some() || !app.session.writer.connected() {
                gone.push(app.id);
            }
        }
        if gone.contains(&1) {
            return Ok(());
        }
        if !gone.is_empty() {
            power.cancel(&mut apps)?;
        }
        if gone.contains(&front) {
            // An application that ends itself on Back leads back along the
            // links that opened it, as one that leaves by the runtime does.
            let still = |id: u64| !gone.contains(&id) && apps.iter().any(|app| app.id == id);
            let (to, visit) = apps
                .iter()
                .find(|app| app.id == front)
                .and_then(|app| app.visit.back(still))
                .unwrap_or((1, Visit::default()));
            front = switch(&mut apps, front, to)?;
            resume_visit(&mut apps, front, visit);
        }
        apps.retain(|app| !gone.contains(&app.id));
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Tells every application's state which applications are hosted, for the
/// inspector, and the one in front who they are in full: only it answers the
/// shortcut that lists the others.
fn tell_roster(server: &AppServer, apps: &[Hosted], front: u64) -> io::Result<()> {
    let hosted = apps.iter().map(|app| app.name.clone()).collect::<Vec<_>>();
    let running = running(server, apps)?;
    for app in apps {
        let mut state = app
            .session
            .state
            .lock()
            .map_err(|_| io::Error::other("app state unavailable"))?;
        state.hosted.clone_from(&hosted);
        if app.id == front {
            state.running.clone_from(&running);
        }
        if std::mem::take(&mut state.display_saved)
            && apps.iter().any(|a| a.id == front && a.name == "launcher")
        {
            drop(state);
            send(apps, front, kobod::displays::changed(&app.name))?;
        }
    }
    Ok(())
}

/// The applications being hosted, as the switcher lists them: each under the
/// name the launcher gives it, which here is the catalog's, with what it last
/// had on the panel.
fn running(
    server: &AppServer,
    apps: &[Hosted],
) -> io::Result<Vec<kobod::switcher::Running<Instant>>> {
    let catalog = server
        .apps
        .lock()
        .map_err(|_| io::Error::other("catalog unavailable"))?;
    apps.iter()
        .map(|app| {
            let mut state = app
                .session
                .state
                .lock()
                .map_err(|_| io::Error::other("app state unavailable"))?;
            if state.lifecycle == Lifecycle::Background {
                state.retake_picture();
            }
            let label = catalog
                .catalog
                .iter()
                .find(|entry| entry.id == app.name)
                .map(|entry| entry.label.as_str());
            Ok(kobod::switcher::Running {
                id: app.id,
                title: kobod::switcher::title(&app.name, label, Some(&state.drawn_screen)),
                used: app.used,
                home: app.id == 1,
                preview: state.preview.clone(),
            })
        })
        .collect()
}

fn prepare_catalog(server: &AppServer, programs: &BTreeMap<String, Program>) -> io::Result<()> {
    {
        let mut apps = server
            .apps
            .lock()
            .map_err(|_| io::Error::other("catalog unavailable"))?;
        if apps.signed.is_some() {
            return Err(io::Error::other("signed Store fixtures run in single-app mode; runtime mode launches selected local builds"));
        }
        {
            for entry in &mut apps.catalog {
                entry.installed_version = programs
                    .contains_key(&entry.id)
                    .then(|| entry.version.clone());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::{Arc, Mutex};

    #[test]
    fn owned_back_is_delivered_and_only_its_deadline_or_answer_ends_the_offer() {
        let (mut peer, stream) = kobo_protocol::channel::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let clock = Arc::new(
            kobo_policy::clock::ManualClock::new(kobo_policy::clock::Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let state = crate::AppState {
            runtime_navigation: true,
            time: crate::clock::Time::Manual(clock),
            ..crate::AppState::default()
        };
        let session = AppSession {
            state: Arc::new(Mutex::new(state)),
            writer: crate::AppWriter::spawn_for(stream, kobo_protocol::VERSION),
        };
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        assert_eq!(session.next_launch().unwrap().as_deref(), Some("launcher"));
        assert!(kobo_protocol::read_from(&mut peer).is_err());
        session.state.lock().unwrap().screen.owns_back = true;
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        assert!(
            matches!(kobo_protocol::read_from(&mut peer).unwrap().message, Message::Action { action } if action == kobo_ui::ActionId::BACK)
        );
        session
            .state
            .lock()
            .unwrap()
            .time
            .change("advance 1999")
            .unwrap();
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        kobo_protocol::read_from(&mut peer).unwrap();
        assert_eq!(session.next_launch().unwrap(), None);
        session
            .state
            .lock()
            .unwrap()
            .time
            .change("advance 1")
            .unwrap();
        assert_eq!(session.next_launch().unwrap().as_deref(), Some("launcher"));
        assert_eq!(session.next_launch().unwrap(), None);
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        kobo_protocol::read_from(&mut peer).unwrap();
        {
            let mut state = session.state.lock().unwrap();
            state.set_screen(kobo_ui::Screen::new(2, vec![]));
            state.time.change("advance 2000").unwrap();
        }
        assert_eq!(session.next_launch().unwrap(), None);
        session.writer.close();
    }

    /// An application's session as it is just after the launcher's Starting
    /// page opened it, and the application's end of it.
    fn just_opened() -> (AppSession, kobo_protocol::channel::Stream) {
        let (peer, stream) = kobo_protocol::channel::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let mut launcher = crate::AppState {
            runtime_navigation: true,
            app_name: "launcher".into(),
            ..crate::AppState::default()
        };
        launcher.set_screen(kobo_ui::Screen::new(7, vec![]));
        let mut app = crate::AppState {
            runtime_navigation: true,
            ..crate::AppState::default()
        };
        launcher.hand_over(&mut app);
        let session = AppSession {
            state: Arc::new(Mutex::new(app)),
            writer: crate::AppWriter::spawn_for(stream, kobo_protocol::VERSION),
        };
        (session, peer)
    }

    #[test]
    fn a_held_page_uses_the_picture_cache_that_drew_it() {
        let mut launcher = crate::AppState::default();
        let mut books = crate::AppState::default();
        let handle = kobo_ui::PictureHandle(50);
        assert!(launcher.pictures.put(handle, 4, 4, vec![0; 16]));
        let page = kobo_sdk::ScreenBuilder::new("home")
            .picture(kobo_ui::TilePicture::new(handle, 4, 4), 48)
            .build();
        launcher.set_screen(page.clone());
        let before = launcher.panel_diagnostics();
        assert!(!before.contains("not in the runtime cache"));
        launcher.hand_over(&mut books);
        assert_eq!(books.panel_diagnostics(), before);
        books.set_screen(page);
        assert!(books
            .panel_diagnostics()
            .contains("not in the runtime cache"));
    }

    #[test]
    fn the_screen_an_application_was_opened_from_stays_until_it_draws() {
        let (session, _peer) = just_opened();
        let mut state = session.state.lock().unwrap();
        let before = state.panel.surface().expect("the launcher's page").clone();
        state.update_chrome();
        state.commit_frame();
        assert_eq!(state.panel.surface(), Some(&before));
        assert_eq!(state.screen.id, 7);
        let now = Instant::now();
        state.opening.asked();
        assert!(state.draw(kobo_ui::Screen::new(8, vec![]), now));
        assert_eq!(state.screen.id, 7, "kept, so not shown");
        assert!(!state.draw(kobo_ui::Screen::new(9, vec![]), now));
        let due = state.opening.due(now + kobod::opening::QUIET).unwrap();
        state.set_screen(due);
        assert_eq!((state.screen.id, state.paints), (9, 1));
        drop(state);
        session.writer.close();
    }

    #[test]
    fn only_back_is_answered_before_an_application_has_drawn() {
        let (session, mut peer) = just_opened();
        session
            .send_action(kobo_ui::ActionId::from_name("open-books"))
            .unwrap();
        assert_eq!(session.next_launch().unwrap(), None);
        session
            .send_action(kobo_ui::ActionId::from_name("back"))
            .unwrap();
        assert_eq!(session.next_launch().unwrap().as_deref(), Some("launcher"));
        assert!(kobo_protocol::read_from(&mut peer).is_err());
        session.writer.close();
    }

    #[test]
    fn overlay_back_closes_in_app_then_root_back_leaves_and_unanswered_close_times_out() {
        let (mut peer, stream) = kobo_protocol::channel::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let clock = Arc::new(
            kobo_policy::clock::ManualClock::new(kobo_policy::clock::Snapshot {
                unix_millis: 0,
                monotonic_millis: 0,
                utc_offset_minutes: 0,
            })
            .unwrap(),
        );
        let covered = kobo_ui::Screen::new(1, vec![]).with_overlay(kobo_ui::Overlay::modal(
            kobo_ui::NodeId(2),
            "Settings",
            vec![],
        ));
        let state = crate::AppState {
            runtime_navigation: true,
            time: crate::clock::Time::Manual(clock),
            screen: covered.clone(),
            ..crate::AppState::default()
        };
        let session = AppSession {
            state: Arc::new(Mutex::new(state)),
            writer: crate::AppWriter::spawn_for(stream, kobo_protocol::VERSION),
        };
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        assert!(matches!(
            kobo_protocol::read_from(&mut peer).unwrap().message,
            Message::Action {
                action: kobo_ui::ActionId::BACK
            }
        ));
        assert_eq!(session.next_launch().unwrap(), None);
        {
            let mut state = session.state.lock().unwrap();
            // The app answers by drawing its root without the overlay.
            state.set_screen(kobo_ui::Screen::new(2, vec![]));
            state.time.change("advance 2000").unwrap();
        }
        assert_eq!(session.next_launch().unwrap(), None);
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        assert_eq!(session.next_launch().unwrap().as_deref(), Some("launcher"));
        assert!(kobo_protocol::read_from(&mut peer).is_err());

        session.state.lock().unwrap().set_screen(covered);
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        kobo_protocol::read_from(&mut peer).unwrap();
        session
            .state
            .lock()
            .unwrap()
            .time
            .change("advance 1999")
            .unwrap();
        // The overlay is still up, so this is the same Back said twice. An
        // application that got both would leave the page the overlay is on.
        session.send_action(kobo_ui::ActionId::BACK).unwrap();
        assert!(kobo_protocol::read_from(&mut peer).is_err());
        assert_eq!(session.next_launch().unwrap(), None);
        session
            .state
            .lock()
            .unwrap()
            .time
            .change("advance 1")
            .unwrap();
        assert_eq!(session.next_launch().unwrap().as_deref(), Some("launcher"));
        assert_eq!(session.next_launch().unwrap(), None);
        session.writer.close();
    }

    #[test]
    fn background_screens_do_not_submit_panel_updates() {
        let mut state = crate::AppState {
            runtime_navigation: true,
            lifecycle: Lifecycle::Background,
            ..crate::AppState::default()
        };
        let before = state.panel.state_json();
        state.set_screen(kobo_ui::Screen::new(
            200,
            vec![kobo_ui::Node::Heading {
                id: kobo_ui::NodeId(1),
                text: "Background work".into(),
                level: 1,
            }],
        ));
        assert_eq!(state.panel.state_json(), before);
        assert_eq!(state.screen.id, 200);
        state.lifecycle = Lifecycle::Foreground;
        state.commit_frame();
        assert_ne!(state.panel.state_json(), before);
    }
}
