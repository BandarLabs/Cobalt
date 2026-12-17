//! A save barrier is distinct from a background notification.
use std::collections::BTreeSet;

use crate::{AppRunner, Command, KoboApp, TaskId};

#[derive(Debug)]
pub(super) struct Barrier {
    generation: u64,
    replied: bool,
    pub failed: bool,
    /// Work the application asked for after the runtime began preparing to
    /// sleep, and has not yet heard back about.
    ///
    /// The runtime stops taking work before it asks applications to get
    /// ready, so everything here is refused without running and reports back
    /// as cancelled. It cannot hold the reply up. Counting it did: Settings'
    /// Wi-Fi page starts its scan timer again whenever the last one ends, so
    /// each refusal brought a new timer, there was always one in flight, the
    /// reply never went, and the power button did nothing on that page.
    refused: BTreeSet<TaskId>,
}

impl<A: KoboApp> AppRunner<A> {
    /// Start one suspend attempt. Repeated/stale generations do not repeat saves.
    pub fn prepare_suspend(&mut self, generation: u64) -> Vec<Command> {
        if generation <= self.suspend_generation || self.suspend_barrier.is_some() {
            return Vec::new();
        }
        self.suspend_generation = generation;
        self.suspend_barrier = Some(Barrier {
            generation,
            replied: false,
            failed: false,
            refused: BTreeSet::new(),
        });
        self.retrying.clear();
        self.dispatch(KoboApp::on_suspend)
    }

    /// End only the matching attempt. A second wake cannot repeat app work.
    pub fn resume_from_suspend(
        &mut self,
        generation: u64,
        _reason: kobo_protocol::WakeReason,
    ) -> Vec<Command> {
        if self
            .suspend_barrier
            .as_ref()
            .is_none_or(|barrier| barrier.generation != generation)
        {
            return Vec::new();
        }
        self.suspend_barrier = None;
        self.displayed = None;
        self.dispatch(KoboApp::on_resume)
    }

    /// Deliver each due occurrence once, only after the host has resumed work.
    pub fn deliver_scheduled_wake(&mut self, occurrence: u64) -> Vec<Command> {
        if occurrence <= self.scheduled_occurrence || self.suspend_barrier.is_some() {
            return Vec::new();
        }
        self.scheduled_occurrence = occurrence;
        self.dispatch(KoboApp::on_scheduled_wake)
    }

    /// Forget work asked for during the barrier once it has reported back.
    pub(super) fn settle_refused(&mut self, task: TaskId) {
        if let Some(barrier) = &mut self.suspend_barrier {
            barrier.refused.remove(&task);
        }
    }

    pub(super) fn append_suspend_reply(&mut self, commands: &mut Vec<Command>) {
        let Some(barrier) = &mut self.suspend_barrier else {
            return;
        };
        barrier
            .refused
            .extend(commands.iter().filter_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            }));
        let refused = barrier.refused.len();
        if self.outstanding_answers() != 0 || self.tasks_in_flight() > refused {
            return;
        }
        if let Some(barrier) = &mut self.suspend_barrier {
            if !barrier.replied {
                barrier.replied = true;
                commands.push(Command::SuspendReady {
                    generation: barrier.generation,
                    ready: !barrier.failed && self.app.can_suspend(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ActionId, Context, StoreRequest, StoreResult, Task, TaskId, TaskOutcome};

    #[derive(Default)]
    struct DraftApp {
        saves: usize,
        wakes: usize,
        scheduled: usize,
        dirty: bool,
    }
    impl KoboApp for DraftApp {
        fn on_start(&mut self, _: &mut Context) {}
        fn on_action(&mut self, context: &mut Context, _: ActionId) {
            context.spawn(Task::Sleep { seconds: 300 });
        }
        fn on_background(&mut self, context: &mut Context) {
            self.saves += 1;
            context.store().save("draft", b"Garden notes".to_vec());
        }
        fn on_resume(&mut self, _: &mut Context) {
            self.wakes += 1;
        }
        fn on_scheduled_wake(&mut self, _: &mut Context) {
            self.scheduled += 1;
        }
        fn can_suspend(&self) -> bool {
            !self.dirty
        }
    }

    #[test]
    fn readiness_waits_for_both_durable_answers_and_task_cancellation() {
        let mut runner = AppRunner::new(DraftApp::default());
        runner.start();
        runner.action(ActionId(1));
        let preparing = runner.prepare_suspend(1);
        assert!(matches!(
            &preparing[..],
            [Command::Store(StoreRequest::Save { .. })]
        ));
        assert!(runner.prepare_suspend(1).is_empty());
        assert!(runner.prepare_suspend(2).is_empty());
        assert_eq!(runner.app().saves, 1);
        assert!(runner
            .store_result(StoreResult::Saved {
                key: "draft".into()
            })
            .is_empty());
        assert_eq!(
            runner.task_outcome(TaskId(1), TaskOutcome::Cancelled),
            [Command::SuspendReady {
                generation: 1,
                ready: true
            }]
        );
        assert!(runner
            .resume_from_suspend(2, kobo_protocol::WakeReason::Cancelled)
            .is_empty());
        runner.resume_from_suspend(1, kobo_protocol::WakeReason::Cancelled);
        runner.resume_from_suspend(1, kobo_protocol::WakeReason::Cancelled);
        assert_eq!(runner.app().wakes, 1);
        assert!(runner.prepare_suspend(1).is_empty());
        assert_eq!(runner.prepare_suspend(2).len(), 1);
        assert_eq!(runner.app().saves, 2);
    }

    /// Starts a timer whenever the last one ends, however it ended, as
    /// Settings' Wi-Fi page does to keep its list of networks fresh.
    #[derive(Default)]
    struct Scanner;
    impl KoboApp for Scanner {
        fn on_start(&mut self, context: &mut Context) {
            context.spawn(Task::Sleep { seconds: 5 });
        }
        fn on_action(&mut self, _: &mut Context, _: ActionId) {}
        fn on_task(&mut self, context: &mut Context, _: TaskId, _: TaskOutcome) {
            context.spawn(Task::Sleep { seconds: 5 });
        }
    }

    fn spawned(commands: &[Command]) -> Vec<TaskId> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_application_that_restarts_its_timer_on_every_cancellation_still_answers_ready() {
        let mut runner = AppRunner::new(Scanner);
        let first = spawned(&runner.start());
        assert_eq!(first, [TaskId(1)]);
        assert!(runner.prepare_suspend(1).is_empty());
        // The runtime cancels the running timer and refuses the next one, but
        // the refusal and the timer started in its place cross on the wire.
        let after_cancel = runner.task_outcome(TaskId(1), TaskOutcome::Cancelled);
        assert_eq!(spawned(&after_cancel), [TaskId(2)]);
        assert!(after_cancel.contains(&Command::SuspendReady {
            generation: 1,
            ready: true
        }));
        let after_refusal = runner.task_outcome(TaskId(2), TaskOutcome::Cancelled);
        assert_eq!(spawned(&after_refusal), [TaskId(3)]);
        assert!(
            !after_refusal
                .iter()
                .any(|command| matches!(command, Command::SuspendReady { .. })),
            "the answer goes once"
        );
    }

    #[test]
    fn work_started_before_the_runtime_prepared_to_sleep_still_holds_the_answer() {
        let mut runner = AppRunner::new(Scanner);
        runner.start();
        assert!(runner.prepare_suspend(1).is_empty());
        assert_eq!(runner.tasks_in_flight(), 1);
        assert!(
            runner
                .store_result(StoreResult::Saved { key: "x".into() })
                .is_empty(),
            "the timer from before the barrier has not reported"
        );
    }

    #[test]
    fn scheduled_work_requires_a_targeted_occurrence_after_resume() {
        let mut runner = AppRunner::new(DraftApp::default());
        runner.prepare_suspend(1);
        runner.deliver_scheduled_wake(5);
        assert_eq!(runner.app().scheduled, 0);
        runner.resume_from_suspend(1, kobo_protocol::WakeReason::Scheduled);
        assert_eq!(
            runner.app().scheduled,
            0,
            "physical wake does not schedule every hosted app"
        );
        runner.deliver_scheduled_wake(5);
        runner.deliver_scheduled_wake(5);
        runner.deliver_scheduled_wake(4);
        assert_eq!(runner.app().scheduled, 1);
        runner.deliver_scheduled_wake(6);
        assert_eq!(runner.app().scheduled, 2);
    }

    #[test]
    fn failed_saves_and_app_owned_dirty_state_refuse_sleep() {
        let mut runner = AppRunner::new(DraftApp::default());
        runner.prepare_suspend(1);
        assert_eq!(
            runner.store_result(StoreResult::Denied(crate::StoreError::NoRoom)),
            [Command::SuspendReady {
                generation: 1,
                ready: false
            }]
        );
        runner.resume_from_suspend(1, kobo_protocol::WakeReason::Cancelled);
        runner.app_mut().dirty = true;
        runner.prepare_suspend(2);
        assert_eq!(
            runner.store_result(StoreResult::Saved {
                key: "draft".into()
            }),
            [Command::SuspendReady {
                generation: 2,
                ready: false
            }]
        );
    }
}
