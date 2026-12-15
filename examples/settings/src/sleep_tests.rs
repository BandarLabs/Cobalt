use super::*;
use kobo_sdk::{action_id, AppRunner, Command, DeviceError, StoreError, StoreResult};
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
