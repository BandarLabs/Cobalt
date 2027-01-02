use super::*;
use kobo_sdk::{action_id, AppRunner, Command, DeviceError, StoreError, StoreRequest, StoreResult};
use std::collections::VecDeque;

/// Plays the runtime's part around one sleep: it holds timers until they are
/// cancelled, and once it is preparing to sleep it cancels the running ones
/// and refuses every new one, as the runner on the reader does. Wi-Fi
/// questions get the same answer every time and everything else fails.
#[derive(Default)]
struct Runtime {
    queue: VecDeque<Command>,
    running: Vec<TaskId>,
    preparing: bool,
    ready: Option<bool>,
}

impl Runtime {
    fn take(&mut self, commands: Vec<Command>) {
        self.queue.extend(commands);
    }

    fn prepare(&mut self, runner: &mut AppRunner<Settings>) {
        self.preparing = true;
        let commands = runner.prepare_suspend(1);
        self.take(commands);
        for task in std::mem::take(&mut self.running) {
            let commands = runner.task_outcome(task, TaskOutcome::Cancelled);
            self.take(commands);
        }
    }

    fn run(&mut self, runner: &mut AppRunner<Settings>, steps: usize) {
        for _ in 0..steps {
            let Some(command) = self.queue.pop_front() else {
                return;
            };
            let next = match command {
                Command::Spawn { task, .. } if self.preparing => {
                    runner.task_outcome(task, TaskOutcome::Cancelled)
                }
                Command::Spawn { task, .. } => {
                    self.running.push(task);
                    Vec::new()
                }
                Command::Cancel(task) if self.running.contains(&task) => {
                    self.running.retain(|running| *running != task);
                    runner.task_outcome(task, TaskOutcome::Cancelled)
                }
                Command::Device(request) => runner.device_result(match request {
                    DeviceRequest::ReadWifi | DeviceRequest::ScanWifi => DeviceResult::Wifi {
                        available: true,
                        enabled: true,
                        connected_ssid: Some("Home".into()),
                        networks: Vec::new(),
                    },
                    _ => DeviceResult::Failed(DeviceError::Backend),
                }),
                Command::Store(_) => runner.store_result(StoreResult::Denied(StoreError::BadKey)),
                Command::SuspendReady { ready, .. } => {
                    self.ready = Some(ready);
                    Vec::new()
                }
                _ => Vec::new(),
            };
            self.take(next);
        }
    }
}

#[test]
fn the_wifi_page_answers_ready_to_sleep_while_it_keeps_looking_for_networks() {
    let mut runner = AppRunner::new(Settings::default());
    let mut runtime = Runtime::default();
    runtime.take(runner.start());
    runtime.run(&mut runner, 500);
    runtime.take(runner.action(action_id(WIFI)));
    runtime.run(&mut runner, 500);
    assert!(runner.app().scan_clock.is_running(), "the page is looking");
    runtime.prepare(&mut runner);
    runtime.run(&mut runner, 500);
    assert_eq!(runtime.ready, Some(true));
    let mut context = runner.context();
    runner.app_mut().on_resume(&mut context);
    assert!(
        runner.app().scan_clock.is_running(),
        "the page looks again once the sleep is given up"
    );
}

#[test]
fn the_wallpaper_page_opens_when_what_applications_offer_is_answered_last() {
    let mut runner = AppRunner::new(Settings::default());
    runner.start();
    let mut queue = VecDeque::from(runner.action(action_id(BATTERY)));
    queue.extend(runner.action(action_id(SLEEP_PICTURE)));
    // The runtime looks these up on the side, so everything asked after them
    // is answered first.
    let mut late = Vec::new();
    while let Some(command) = queue.pop_front() {
        let result = match command {
            Command::Store(StoreRequest::Load { key }) => {
                let on_the_side = key == kobo_sdk::OfferedWallpaper::KEY;
                let result = StoreResult::Loaded { key, value: None };
                if on_the_side {
                    late.push(result);
                    continue;
                }
                result
            }
            Command::Store(StoreRequest::ShelfList) => StoreResult::Shelf(Vec::new()),
            _ => continue,
        };
        queue.extend(runner.store_result(result));
    }
    assert!(!late.is_empty());
    let finding = |runner: &AppRunner<Settings>| {
        format!("{:?}", runner.app().sleep_picture.screen()).contains("Finding wallpapers")
    };
    assert!(!finding(&runner), "the list is here before the offers");
    for result in late {
        runner.store_result(result);
    }
    assert!(!finding(&runner));
}
