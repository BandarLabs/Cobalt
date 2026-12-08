//! What the reader is doing, once a second.
//!
//! An activity monitor: the running programs with their processor use and
//! memory, sorted the way the owner chooses, the use of each core, and memory
//! and load. It is read-only. The runtime reports numbers; nothing here can
//! signal, stop or change a process.
//!
//! ## Why it asks the runtime
//!
//! An application cannot open a file outside its own directory, so it cannot
//! read `/proc`. The `system-monitor` capability has the runtime read the
//! kernel's own counters and answer with a snapshot. The runtime measures use
//! over the time since the previous snapshot, which is why the first screen of
//! a session shows no use for a second: it has nothing to subtract yet.
//!
//! ## Why a second, and what it costs
//!
//! `Task::Sleep` counts whole seconds, so a second is the shortest interval
//! the platform offers, and each answer starts the next wait rather than a
//! fixed clock, so slow answers cannot pile up. On an e-ink panel a redraw a
//! second is a lot. A row is only repainted when its words change, but a busy
//! reader's numbers change every time, so **Pause** is on the top bar: the
//! panel then holds still, and **Resume** asks again at once. Nothing is read
//! while the application is not on screen.

mod model;

use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DenyReason, DeviceError, DeviceRequest,
    DeviceResult, Glyph, KoboApp, Screen, ScreenBuilder, SystemSnapshot, Task, TaskId, TaskOutcome,
};
use model::{
    load, memory_used_kib, memory_used_percent, page_count, percent_of_core, size, sort_processes,
    state_word, uptime, whole_percent, Sort,
};
use std::process::ExitCode;

/// Rows on one page of the process list. Four leave room for the summary and
/// the sort control above and the pager below on the smallest panel.
const ROWS_PER_PAGE: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tab {
    Processes,
    Cpu,
    Memory,
}

impl Tab {
    const ALL: [(&'static str, &'static str); 3] = [
        ("tab-processes", "Processes"),
        ("tab-cpu", "CPU"),
        ("tab-memory", "Memory"),
    ];

    fn index(self) -> usize {
        match self {
            Self::Processes => 0,
            Self::Cpu => 1,
            Self::Memory => 2,
        }
    }
}

/// Why there is nothing to show, in words for the owner.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Problem {
    /// The runtime refused: the reader has no way to read itself.
    Unavailable,
    /// The runtime tried and could not read the kernel's files.
    Failed,
}

struct Monitor {
    snapshot: Option<SystemSnapshot>,
    tab: Tab,
    sort: Sort,
    descending: bool,
    page: usize,
    paused: bool,
    /// Whether this application is on screen. Nothing is asked while it is
    /// not.
    visible: bool,
    problem: Option<Problem>,
    /// The wait that ends with the next reading, if one is running.
    waiting: Option<TaskId>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            snapshot: None,
            tab: Tab::Processes,
            sort: Sort::Cpu,
            descending: true,
            page: 0,
            paused: false,
            visible: true,
            problem: None,
            waiting: None,
        }
    }
}

impl Monitor {
    fn ask(context: &mut Context) {
        context.device().read_system();
    }

    /// Starts the one second wait that ends in the next reading, unless one
    /// is already running or nothing should be read now.
    fn wait_for_next(&mut self, context: &mut Context) {
        if self.paused || !self.visible || self.waiting.is_some() || self.problem.is_some() {
            return;
        }
        self.waiting = context.spawn(Task::Sleep { seconds: 1 });
    }

    fn show(&self, context: &mut Context) {
        context.set_screen(self.screen());
    }

    fn pages(&self) -> usize {
        page_count(
            self.snapshot.as_ref().map_or(0, |s| s.processes.len()),
            ROWS_PER_PAGE,
        )
    }

    fn screen(&self) -> Screen {
        let mut screen = ScreenBuilder::new(match self.tab {
            Tab::Processes => "mon-processes",
            Tab::Cpu => "mon-cpu",
            Tab::Memory => "mon-memory",
        })
        .top_bar("Monitor");
        if self.problem.is_none() {
            screen = screen.top_bar_action(
                if self.paused { "resume" } else { "pause" },
                if self.paused { "Resume" } else { "Pause" },
            );
        }
        screen = screen.tabs(self.tab.index(), Tab::ALL);
        if let Some(problem) = &self.problem {
            return match problem {
                Problem::Unavailable => {
                    screen.permission_denied_state("This reader cannot report its own load.")
                }
                Problem::Failed => screen
                    .banner(
                        BannerLevel::Attention,
                        "The reader would not say what it is doing.",
                    )
                    .button("retry", "Try again"),
            }
            .build();
        }
        let Some(snapshot) = &self.snapshot else {
            return screen.skeleton(5).build();
        };
        match self.tab {
            Tab::Processes => self.processes_screen(screen, snapshot),
            Tab::Cpu => Self::cpu_screen(screen, snapshot),
            Tab::Memory => Self::memory_screen(screen, snapshot),
        }
        .build()
    }

    fn summary(snapshot: &SystemSnapshot) -> Vec<(String, String)> {
        let cores = snapshot.core_permille.len();
        vec![
            (
                "CPU".to_owned(),
                format!(
                    "{} of {} {}",
                    percent_of_core(snapshot.total_permille()),
                    cores,
                    if cores == 1 { "core" } else { "cores" }
                ),
            ),
            (
                "Memory".to_owned(),
                format!(
                    "{} of {}",
                    size(memory_used_kib(snapshot)),
                    size(snapshot.mem_total_kib)
                ),
            ),
        ]
    }

    fn processes_screen(&self, screen: ScreenBuilder, snapshot: &SystemSnapshot) -> ScreenBuilder {
        let mut processes = snapshot.processes.clone();
        sort_processes(&mut processes, self.sort, self.descending);
        let pages = self.pages();
        let page = self.page.min(pages - 1);
        let start = page * ROWS_PER_PAGE;
        let end = (start + ROWS_PER_PAGE).min(processes.len());
        let sort = self.sort;
        let rows = processes[start..end].iter().map(|process| {
            let (trailing, rest) = if sort == Sort::Memory {
                (size(process.rss_kib), percent_of_core(process.cpu_permille))
            } else {
                (percent_of_core(process.cpu_permille), size(process.rss_kib))
            };
            (
                format!("proc-{}", process.pid),
                process.name.clone(),
                format!(
                    "PID {} · {} · {} · {}",
                    process.pid,
                    rest,
                    state_word(process.state),
                    thread_words(process.threads)
                ),
                Glyph::App,
                trailing,
            )
        });
        let mut screen = screen
            .facts(Self::summary(snapshot))
            .segmented(
                sort.index(),
                Sort::ALL.map(|sort| (sort.action(), sort.label())),
            )
            .secondary(format!(
                "{} · {} processes",
                sort.describe(self.descending),
                snapshot.process_total
            ))
            .rows_with_trailing(rows);
        if pages > 1 {
            let mut buttons = Vec::new();
            if page > 0 {
                buttons.push(("page-prev", "Previous"));
            }
            if page + 1 < pages {
                buttons.push(("page-next", "More"));
            }
            screen = screen
                .secondary(format!("Page {} of {pages}", page + 1))
                .buttons(buttons);
        }
        screen
    }

    fn cpu_screen(screen: ScreenBuilder, snapshot: &SystemSnapshot) -> ScreenBuilder {
        let mut screen = screen
            .section_with_value("All cores", percent_of_core(snapshot.total_permille()))
            .progress(whole_percent(snapshot.total_permille()));
        for (index, permille) in snapshot.core_permille.iter().enumerate() {
            screen = screen
                .section_with_value(format!("Core {}", index + 1), percent_of_core(*permille))
                .progress(whole_percent(*permille));
        }
        let running = snapshot
            .processes
            .iter()
            .filter(|p| p.state == b'R')
            .count();
        screen.facts([
            ("Cores", snapshot.core_permille.len().to_string()),
            (
                "Load",
                format!(
                    "{}  {}  {}",
                    load(snapshot.load_centi[0]),
                    load(snapshot.load_centi[1]),
                    load(snapshot.load_centi[2])
                ),
            ),
            (
                "Processes",
                format!("{} ({running} running)", snapshot.process_total),
            ),
            ("Up", uptime(snapshot.uptime_seconds)),
        ])
    }

    fn memory_screen(screen: ScreenBuilder, snapshot: &SystemSnapshot) -> ScreenBuilder {
        let used = memory_used_kib(snapshot);
        let mut screen = screen
            .section_with_value(
                "Memory in use",
                format!("{} of {}", size(used), size(snapshot.mem_total_kib)),
            )
            .progress(memory_used_percent(snapshot));
        let mut facts = vec![
            ("In use", size(used)),
            ("Available", size(snapshot.mem_available_kib)),
            ("Total", size(snapshot.mem_total_kib)),
        ];
        if snapshot.swap_total_kib > 0 {
            facts.push((
                "Swap used",
                format!(
                    "{} of {}",
                    size(snapshot.swap_total_kib - snapshot.swap_free_kib),
                    size(snapshot.swap_total_kib)
                ),
            ));
        }
        screen = screen.facts(facts);
        let mut largest = snapshot.processes.clone();
        sort_processes(&mut largest, Sort::Memory, true);
        screen.section("Using the most").facts(
            largest
                .iter()
                .take(3)
                .map(|process| (process.name.clone(), size(process.rss_kib))),
        )
    }

    /// Whether `action` is one of the sort columns.
    fn choose_sort(&mut self, action: ActionId) -> bool {
        let Some(sort) = Sort::ALL
            .into_iter()
            .find(|sort| action == action_id(sort.action()))
        else {
            return false;
        };
        // A second tap on the column in use turns it round, as every list
        // that can be sorted does. A different column starts at its natural
        // end.
        self.descending = if sort == self.sort {
            !self.descending
        } else {
            sort.starts_descending()
        };
        self.sort = sort;
        self.page = 0;
        true
    }
}

fn thread_words(threads: u16) -> String {
    if threads == 1 {
        "1 thread".to_owned()
    } else {
        format!("{threads} threads")
    }
}

impl KoboApp for Monitor {
    fn on_start(&mut self, context: &mut Context) {
        self.show(context);
        Self::ask(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            // The runtime owns Back and leaves to the launcher.
            return;
        }
        if let Some((_, tab)) = Tab::ALL
            .iter()
            .zip([Tab::Processes, Tab::Cpu, Tab::Memory])
            .find(|((name, _), _)| action == action_id(name))
        {
            self.tab = tab;
        } else if self.choose_sort(action) {
        } else if action == action_id("page-prev") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("page-next") {
            self.page = (self.page + 1).min(self.pages() - 1);
        } else if action == action_id("pause") {
            self.paused = true;
        } else if action == action_id("resume") {
            self.paused = false;
            Self::ask(context);
        } else if action == action_id("retry") {
            self.problem = None;
            Self::ask(context);
        }
        self.show(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if request != DeviceRequest::ReadSystem {
            return;
        }
        match result {
            DeviceResult::System(snapshot) => {
                self.problem = None;
                self.snapshot = Some(snapshot);
                self.page = self.page.min(self.pages() - 1);
                self.show(context);
                self.wait_for_next(context);
            }
            DeviceResult::Denied(DenyReason::NotDeclared | DenyReason::Unsupported) => {
                self.problem = Some(Problem::Unavailable);
                self.show(context);
            }
            DeviceResult::Denied(_) | DeviceResult::Failed(_) => {
                self.problem = Some(Problem::Failed);
                self.show(context);
            }
            _ => {}
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, _outcome: TaskOutcome) {
        if self.waiting != Some(task) {
            return;
        }
        self.waiting = None;
        if !self.paused && self.visible {
            Self::ask(context);
        }
    }

    fn on_background(&mut self, _context: &mut Context) {
        self.visible = false;
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.visible = true;
        if !self.paused && self.problem.is_none() {
            Self::ask(context);
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("monitor", Monitor::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("monitor: {error}");
            ExitCode::FAILURE
        }
    }
}

#[allow(dead_code)]
fn unused(_: DeviceError) {}
