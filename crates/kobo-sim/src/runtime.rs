//! Host-process runtime simulation with real launcher/apps and shared policy.
//! Device sandboxing, kernel suspend and physical hardware remain uncalibrated.
pub(super) mod power;
use crate::{AppServer, AppSession, CaptureSource, Message};
use kobo_protocol::Lifecycle;
use kobod::navigation::{self, BackRoute};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Program {
    pub executable: PathBuf,
    pub source: CaptureSource,
}

struct Hosted {
    id: u64,
    name: String,
    child: Child,
    session: AppSession,
    used: Instant,
}
impl Drop for Hosted {
    fn drop(&mut self) {
        self.session.writer.close();
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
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
        let is_back = matches!(message, Message::Action { action } if action.is_back());
        match navigation::route(
            is_back,
            state.screen.owns_back,
            state.screen.overlay.is_some(),
        ) {
            BackRoute::Deliver => Ok(true),
            BackRoute::Offer => {
                let millis = state.time.now()?.monotonic_millis;
                state.back_offer.offer(1, millis);
                Ok(true)
            }
            BackRoute::Leave => {
                state.back_offer.clear();
                state.navigation.clear();
                state.navigation.push_back("launcher".into());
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

fn start(
    server: &AppServer,
    socket: &Path,
    name: &str,
    program: &Program,
    id: u64,
) -> io::Result<Hosted> {
    let mut command = Command::new(&program.executable);
    command
        .env("KOBO_SOCKET", socket)
        .env("KOBO_SIM_CALLBACKS", "1");
    if let Some(minutes) = crate::reader_offset_for_app() {
        command.env(
            kobo_policy::clock::READER_OFFSET_VARIABLE,
            minutes.to_string(),
        );
    }
    let mut child = command.spawn()?;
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
        if child.try_wait()?.is_some() || Instant::now() >= deadline {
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
        }),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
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
    if apps.len() < navigation::MAX_HOSTED {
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
    let index = navigation::eviction(&seen, front, Some(1))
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
        server.try_serve_one(&apps[index].session)?;
        admit_power_fault(&apps[index].session, &mut power)?;
        power.step(&mut apps, front)?;
        if power.awake() {
            if let Some(target) = apps[index].session.next_launch()? {
                let web = kobo_protocol::is_web_url(&target);
                if web && apps[index].name == kobo_protocol::WEB_BROWSER {
                    continue;
                }
                let name = if web {
                    kobo_protocol::WEB_BROWSER.to_owned()
                } else {
                    target.clone()
                };
                let launched = open_program(
                    &server,
                    socket,
                    programs,
                    &mut apps,
                    front,
                    &mut next_id,
                    &name,
                );
                match launched {
                    Ok(wanted) => {
                        front = switch(&mut apps, front, wanted)?;
                        if web {
                            if let Some(browser) = apps.iter().find(|app| app.id == front) {
                                crate::write_shared(
                                    &browser.session.writer,
                                    &kobo_protocol::Frame {
                                        version: kobo_protocol::VERSION,
                                        request_id: 0,
                                        message: Message::Launch { name: target },
                                    },
                                )?;
                            }
                        }
                    }
                    Err(error) => {
                        eprintln!("Could not open {name}: {error}");
                        if let Some(app) = apps.iter().find(|app| app.id == front) {
                            app.session
                                .state
                                .lock()
                                .map_err(|_| io::Error::other("app state unavailable"))?
                                .record(format!("Could not open {name}: {error}"));
                        }
                    }
                }
            }
        }
        let mut gone = Vec::new();
        for app in &mut apps {
            if app.child.try_wait()?.is_some() || !app.session.writer.connected() {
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
            front = switch(&mut apps, front, 1)?;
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

        let anchor = kobo_ui::ActionId(3);
        let reader = covered.with_overlay(kobo_ui::Overlay {
            kind: kobo_ui::OverlayKind::PopoverWithLeave { anchor },
            ..kobo_ui::Overlay::popover(kobo_ui::NodeId(2), anchor, vec![])
        });
        session.state.lock().unwrap().set_screen(reader);
        session.send_action(kobo_ui::ActionId::LEAVE).unwrap();
        assert!(matches!(
            kobo_protocol::read_from(&mut peer).unwrap().message,
            Message::Action {
                action: kobo_ui::ActionId::LEAVE
            }
        ));
        session
            .state
            .lock()
            .unwrap()
            .time
            .change("advance 1999")
            .unwrap();
        session.send_action(kobo_ui::ActionId::LEAVE).unwrap();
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
