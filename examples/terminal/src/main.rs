//! A shell on the panel.
//!
//! This replaced the hello example, which showed that a button could be
//! tapped and nothing else. A terminal is the opposite: it is the hardest
//! thing this platform can host, and every part of it is a claim that has to
//! be true.
//!
//! What it demonstrates:
//!
//! - **A capability the application does not hold.** There is no pseudo-
//!   terminal here, no fork, no file descriptor and no path to a program. The
//!   application says what was typed and the runtime decides whether there is
//!   a shell at all. An application without [`kobo_sdk::Capability::Shell`]
//!   running this same code is refused and shown saying so.
//! - **A grid measured rather than assumed.** [`kobo_sdk::terminal_grid_for`]
//!   lays this screen out with an empty terminal and measures what is left, so
//!   the shell wraps its lines exactly where the reader sees them wrap.
//! - **Keys that send rather than collect.** The text keyboard gathers a
//!   string and hands it over on submit, which is right for a search box and
//!   useless for a shell: `Ctrl-C` has to arrive while the program is still
//!   running.
//! - **Background life.** Leaving the terminal does not end it. A build
//!   started here keeps running while the reader is elsewhere, and coming back
//!   shows what it printed.
//!
//! ## Why nothing here is dangerous by accident
//!
//! On this device a shell is root on a writable root filesystem, which makes
//! it the first thing the platform hosts that a reboot cannot undo. That risk
//! is deliberately not this application's to manage: it is a capability the
//! runtime grants, so there is exactly one place to look and exactly one place
//! to change when manifests arrive.

use kobo_sdk::terminal::{TerminalKeys, Typed};
use kobo_sdk::{
    action_id, ActionId, Caret, Context, KoboApp, Screen, ScreenBuilder, ShellError, ShellEvent,
};
use kobo_term::Terminal;
use std::process::ExitCode;

/// Restarts the program after it has finished.
///
/// In the top bar rather than in the flow, because a control that appears
/// under the keys would move the keys, and the reader's finger is already
/// there.
const RESTART: &str = "restart";
/// Shows output that has scrolled off the top, and brings the newest back.
///
/// Also in the top bar, for the same reason, and in words: there is no
/// picture of "up" that would not be mistaken for a page turn.
const EARLIER: &str = "earlier";
/// The keyboard's own name for the key that switches to the symbols.
const SYMBOL_LAYER: &str = "kb.layer";
const LATEST: &str = "latest";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Status {
    Starting,
    Running,
    Ended(i32),
    Refused(ShellError),
}

impl Status {
    /// What the top bar says, which is the only place status is allowed to go.
    ///
    /// Status in the flow above the terminal would move the grid the moment it
    /// changed, and a grid that moves is a shell whose output no longer lines
    /// up with what it was told its width was.
    ///
    /// Said in words. "exited 1" read as an error code from the terminal
    /// itself, when what it meant was that the shell had closed and the last
    /// thing run in it had failed, which the output above already shows. Kept
    /// short enough to sit whole beside Restart and Earlier on a Clara.
    /// A word or two for the same status, for a top bar too narrow for the
    /// sentence: at the largest text sizes the title has room for about
    /// eight letters beside two actions, and "Shell closed after an error"
    /// cut to "Shell cl…" says less than "Error" does.
    const fn short_title(self) -> &'static str {
        match self {
            Self::Starting | Self::Running => "Terminal",
            Self::Ended(status) if status >= 0 => "Closed",
            Self::Ended(_) => "Stopped",
            Self::Refused(ShellError::NotPermitted) => "Refused",
            Self::Refused(ShellError::Unavailable) => "No shell",
            Self::Refused(_) => "Failed",
        }
    }

    fn title(self) -> String {
        match self {
            Self::Starting | Self::Running => "Terminal".to_string(),
            // Closed, whatever the last command's status was. A shell ends
            // with the status of the last thing run in it, so typing exit
            // after a command that failed read "Shell closed after an
            // error", which blamed the owner's own exit on an error the
            // output above already showed.
            Self::Ended(status) if status >= 0 => "Shell closed".to_string(),
            Self::Ended(_) => "Shell was stopped".to_string(),
            Self::Refused(ShellError::NotPermitted) => {
                "Terminal is not allowed on this reader".to_string()
            }
            Self::Refused(ShellError::Unavailable) => "No shell on this reader".to_string(),
            Self::Refused(_) => "The shell could not start".to_string(),
        }
    }

    const fn finished(self) -> bool {
        matches!(self, Self::Ended(_) | Self::Refused(_))
    }
}

struct App {
    keys: TerminalKeys,
    terminal: Terminal,
    grid: (u16, u16),
    status: Status,
    /// Whether anything drawn now would actually be seen.
    ///
    /// A shell left running in the background can print megabytes. Sending a
    /// screen per chunk to a runtime that is showing something else is traffic
    /// for no picture, so the screen is rebuilt once on the way back instead.
    visible: bool,
    /// The panel, as last measured, so the top bar can tell whether its
    /// title fits beside its actions.
    metrics: Option<kobo_sdk::DisplayMetrics>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            keys: TerminalKeys::new(),
            // Replaced in `on_start` once the panel has been measured. A
            // terminal always exists so that output arriving before or after a
            // program has any home to go to.
            terminal: Terminal::new(1, 1),
            grid: (0, 0),
            status: Status::Starting,
            visible: true,
            metrics: None,
        }
    }
}

impl App {
    /// The screen, given rows and a cursor.
    ///
    /// Everything above the terminal is fixed height and everything below it
    /// is the keys, so the grid is whatever is left. Nothing in the flow ever
    /// changes size, which is what keeps a key under the finger that is about
    /// to press it again.
    fn compose(&self, rows: Vec<String>, cursor: Option<Caret>) -> Screen {
        self.compose_with(&self.keys, rows, cursor)
    }

    /// The same, drawn with `keys` in whatever state they are in, so the grid
    /// can be measured against each layer of them.
    fn compose_with(
        &self,
        keys: &TerminalKeys,
        rows: Vec<String>,
        cursor: Option<Caret>,
    ) -> Screen {
        let looking_back = self.terminal.lines_back() > 0;
        let title = if looking_back {
            "Earlier output".to_string()
        } else {
            self.status.title()
        };
        // Where the sentence would be cut beside the actions, the short form
        // says the same thing whole.
        let title = if self.title_fits(&title) {
            title
        } else if looking_back {
            "History".to_string()
        } else {
            self.status.short_title().to_string()
        };
        let screen = self.bar(title).terminal(rows, cursor);
        // A closed shell takes no keys, so none are drawn: a keyboard where
        // every key is dead reads as a reader that has stopped answering.
        // Restart takes their place, where the finger already is.
        if self.status.finished() {
            return screen.fill().primary_button(RESTART, "Restart").build();
        }
        screen.terminal_keys(keys).build()
    }

    /// The top bar with its actions. At most two controls fit beside the
    /// title. Looking back takes both, because the way forward matters more
    /// than a restart that is one tap away again as soon as the newest output
    /// is showing.
    ///
    /// Earlier output is a view inside the terminal, so Back there returns to
    /// the newest output rather than leaving: it closed the app and dropped
    /// the reader at the launcher with the shell still running behind it.
    fn bar(&self, title: String) -> ScreenBuilder {
        let mut builder = ScreenBuilder::new("terminal")
            .top_bar(title)
            .top_bar_action(EARLIER, "Earlier");
        if self.terminal.lines_back() > 0 {
            builder = builder.top_bar_action(LATEST, "Latest").owns_back(true);
        }
        builder
    }

    /// Whether `title` is drawn whole beside the actions on the panel last
    /// measured. Before the first measurement there is nothing to measure
    /// against, and the full title is kept.
    fn title_fits(&self, title: &str) -> bool {
        let Some(metrics) = self.metrics else {
            return true;
        };
        // Nothing but the bar is on this screen, so the title is drawn whole
        // exactly when some line of it says the title in full.
        self.bar(title.to_owned())
            .build()
            .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
            .layout
            .nodes
            .iter()
            .any(|node| node.text_lines.first().map(String::as_str) == Some(title))
    }

    /// The screen as it stands. A shell that has closed gets no cursor: there
    /// is nothing left to type into until Restart.
    fn view(&self) -> Screen {
        let cursor = if self.status.finished() {
            None
        } else {
            self.terminal.cursor()
        };
        self.compose(self.terminal.rows(), cursor)
    }

    /// Asks the layout engine, not arithmetic, how big the grid is.
    ///
    /// Measured under the tallest the keys get. Typing a digit brings up the
    /// symbol keys, and where they take a row more than the letters, a grid
    /// measured under the letters had its newest lines, the prompt and the
    /// cursor drawn under the keys.
    fn measure(&mut self, context: &Context) -> (u16, u16) {
        let metrics = context.metrics();
        self.metrics = Some(metrics);
        let mut symbols = TerminalKeys::new();
        let _ = symbols.press(action_id(SYMBOL_LAYER));
        [TerminalKeys::new(), symbols]
            .iter()
            .map(|keys| {
                let empty = self.compose_with(keys, Vec::new(), None);
                kobo_sdk::terminal_grid_for(&empty, &metrics)
            })
            .fold((u16::MAX, u16::MAX), |(columns, rows), (wide, high)| {
                (columns.min(wide), rows.min(high))
            })
    }

    fn repaint(&mut self, context: &mut Context) {
        if self.visible {
            let screen = self.view();
            context.set_screen(screen);
        }
    }

    /// How far one tap on Earlier or Latest moves: half a screen, so the line
    /// that was at the top is still in view to read on from.
    fn step(&self) -> usize {
        usize::from(self.grid.1 / 2).max(1)
    }

    fn start(&mut self, context: &mut Context) {
        let (columns, rows) = self.grid;
        if columns == 0 || rows == 0 {
            return;
        }
        self.terminal = Terminal::new(columns, rows);
        self.status = Status::Starting;
        context.shell().open(columns, rows);
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        self.grid = self.measure(context);
        self.start(context);
        self.repaint(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id(RESTART) {
            if self.status.finished() {
                self.start(context);
                self.repaint(context);
            }
            return;
        }
        if action == action_id(EARLIER) || action == action_id(LATEST) {
            self.on_page_turn(context, action == action_id(LATEST));
            return;
        }
        if action == ActionId::BACK {
            if self.terminal.lines_back() > 0 {
                self.terminal.show_latest();
                self.repaint(context);
            }
            return;
        }
        let Some(typed) = self.keys.press(action) else {
            return;
        };
        match typed {
            // Sent, and nothing drawn. The answer to a keystroke is what the
            // program prints, and painting an echo of our own would either
            // duplicate it or race it. Typing while looking back goes back to
            // the newest output first, where what is typed will appear.
            Typed::Send(bytes) => {
                if self.terminal.lines_back() > 0 {
                    self.terminal.show_latest();
                    self.repaint(context);
                }
                context.shell().input(bytes);
            }
            // A modifier moved, so every label changed and nothing was sent.
            Typed::Changed => self.repaint(context),
        }
    }

    fn on_shell_event(&mut self, context: &mut Context, event: ShellEvent) {
        let ended = matches!(event, ShellEvent::Closed { .. } | ShellEvent::Refused(_));
        match event {
            ShellEvent::Opened => self.status = Status::Running,
            ShellEvent::Output(bytes) => self.terminal.feed(&bytes),
            ShellEvent::Closed { status } => self.status = Status::Ended(status),
            ShellEvent::Refused(error) => self.status = Status::Refused(error),
        }
        // The whole sentence goes under the output as well, where a large
        // text size cannot cut it short the way it cuts the title.
        if ended {
            self.terminal
                .feed(format!("\r\n{}.\r\n", self.status.title()).as_bytes());
        }
        self.repaint(context);
    }

    /// The page buttons look back through earlier output and forward again.
    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        let before = self.terminal.lines_back();
        if forward {
            self.terminal.scroll_forward(self.step());
        } else {
            self.terminal.scroll_back(self.step());
        }
        if self.terminal.lines_back() != before {
            self.repaint(context);
        }
    }

    fn on_background(&mut self, _context: &mut Context) {
        self.visible = false;
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.visible = true;
        self.repaint(context);
    }

    fn on_exit(&mut self, context: &mut Context) {
        // Not required for safety: the runtime stops the program when the
        // application goes away, precisely so that a crash cannot leave a root
        // shell running with nothing attached. Asked for anyway, because the
        // ordinary path should not depend on the backstop.
        context.shell().close();
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("terminal", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("terminal: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{App, Status, EARLIER, LATEST, RESTART, SYMBOL_LAYER};
    use kobo_sdk::terminal::Typed;
    use kobo_sdk::{action_id, AppRunner, Command, ShellError, ShellEvent};
    use kobo_ui::{Chrome, LayoutKind, Rect, Screen, CLARA_BW_METRICS};

    fn layout(screen: &Screen) -> kobo_ui::Layout {
        screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true))
    }

    fn screens(commands: &[Command]) -> Vec<Screen> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SetScreen(screen) => Some(screen.clone()),
                _ => None,
            })
            .collect()
    }

    fn sent(commands: &[Command]) -> Vec<Vec<u8>> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Shell(kobo_sdk::ShellRequest::Input(bytes)) => Some(bytes.clone()),
                _ => None,
            })
            .collect()
    }

    fn opened(commands: &[Command]) -> Option<(u16, u16)> {
        commands.iter().find_map(|command| match command {
            Command::Shell(kobo_sdk::ShellRequest::Open { columns, rows }) => {
                Some((*columns, *rows))
            }
            _ => None,
        })
    }

    fn started() -> (AppRunner<App>, Vec<Command>) {
        let mut runner = AppRunner::with_metrics(App::default(), CLARA_BW_METRICS);
        let commands = runner.start();
        (runner, commands)
    }

    /// The grid is the one the panel will actually draw.
    ///
    /// A shell told it has more columns than the panel shows wraps its lines
    /// somewhere the reader cannot see, so every full-screen program becomes
    /// unusable. This asserts the request matches the drawn grid rather than
    /// asserting a number somebody typed.
    #[test]
    fn the_shell_is_opened_with_the_grid_the_screen_really_has() {
        let (mut runner, commands) = started();
        let (columns, rows) = opened(&commands).expect("a terminal opens a shell when it starts");
        assert!(columns > 20, "{columns} columns is not a usable terminal");
        assert!(rows > 10, "{rows} rows is not a usable terminal");

        // Under the letters and under the symbols alike, every row the
        // shell was told about is drawn, and none more columns than it has.
        let letters = screens(&commands).pop().expect("the first screen is drawn");
        let symbols = screens(&runner.action(action_id(SYMBOL_LAYER)))
            .pop()
            .expect("the symbol keys redraw");
        for screen in [letters, symbols] {
            let grid = layout(&screen)
                .nodes
                .iter()
                .find(|node| node.kind == LayoutKind::TerminalGrid)
                .map(|node| node.rect)
                .expect("the screen has a terminal on it");
            let (drawn_columns, drawn_rows) = kobo_sdk::terminal_grid(grid.width, grid.height);
            assert_eq!(
                drawn_columns, columns,
                "the shell wraps where the panel does not"
            );
            assert!(
                drawn_rows >= rows,
                "{rows} rows were promised and {drawn_rows} are drawn above the keys"
            );
        }
    }

    /// A shell that has closed takes no keys, so it shows none: Restart
    /// stands where they were. A keyboard drawn with every key dead read as
    /// a reader that had stopped answering.
    #[test]
    fn a_closed_shell_offers_restart_where_the_keys_were() {
        let (mut runner, _commands) = started();
        let commands = runner.shell_event(ShellEvent::Closed { status: 0 });
        let screen = screens(&commands).pop().expect("closing redraws");
        let drawn = layout(&screen);
        assert!(
            drawn.rect_of_action(action_id("kb.r0c0")).is_none(),
            "the keys are still drawn under a closed shell"
        );
        assert!(drawn.rect_of_action(action_id(RESTART)).is_some());
    }

    /// Output moves nothing.
    ///
    /// This platform has already shipped a control that moved out from under
    /// the finger that tapped it. A terminal prints constantly, so if output
    /// could resize anything the keys would move on every line.
    #[test]
    fn printing_does_not_move_the_keys() {
        let (mut runner, commands) = started();
        let before = screens(&commands).pop().expect("a first screen");
        let key = action_id("kb.r0c0");
        let rect_of = |screen: &Screen| -> Rect {
            layout(screen)
                .rect_of_action(key)
                .expect("the letter keys are always drawn")
        };
        let first = rect_of(&before);

        let commands = runner.shell_event(ShellEvent::Opened);
        let commands = [
            commands,
            runner.shell_event(ShellEvent::Output(
                b"a really quite long line of output\r\nand another\r\n".to_vec(),
            )),
        ]
        .concat();
        let after = screens(&commands).pop().expect("output redraws the screen");
        assert_eq!(first, rect_of(&after));
    }

    /// A keystroke leaves immediately and draws nothing.
    #[test]
    fn a_key_is_sent_rather_than_collected() {
        let (mut runner, _commands) = started();
        let commands = runner.action(action_id("kb.r0c0"));
        assert_eq!(sent(&commands), vec![b"q".to_vec()]);
        assert!(
            screens(&commands).is_empty(),
            "the echo is what redraws, not the keypress"
        );
    }

    /// A refusal is visible, not silent.
    ///
    /// An application that asked for a shell and was told no must say so. The
    /// alternative is a black rectangle that never fills in, which reads as a
    /// device that has stopped working.
    #[test]
    fn a_refusal_is_shown_in_the_bar() {
        let (mut runner, _commands) = started();
        let commands = runner.shell_event(ShellEvent::Refused(ShellError::NotPermitted));
        let screen = screens(&commands).pop().expect("a refusal redraws");
        let title = screen.top_bar.as_ref().map(|bar| bar.title.clone());
        // The bar says it whole where it fits beside Earlier, and in a word
        // where it does not. The sentence is written under the output too.
        assert!(
            matches!(
                title.as_deref(),
                Some("Refused" | "Terminal is not allowed on this reader")
            ),
            "{title:?}"
        );
        assert!(
            format!("{screen:?}").contains("Terminal is not allowed on this reader."),
            "{screen:?}"
        );
        assert!(
            layout(&screen).rect_of_action(action_id(RESTART)).is_some(),
            "a refused terminal offers to try again"
        );
    }

    /// A program that finished can be started again without leaving.
    #[test]
    fn restarting_opens_a_second_shell() {
        let (mut runner, _commands) = started();
        let _ended = runner.shell_event(ShellEvent::Closed { status: 0 });
        let commands = runner.action(action_id(RESTART));
        assert!(
            opened(&commands).is_some(),
            "restart has to actually open a shell"
        );
    }

    /// Output arriving while the reader is elsewhere is kept, not drawn.
    #[test]
    fn a_backgrounded_terminal_keeps_reading_without_repainting() {
        let (mut runner, _commands) = started();
        let _running = runner.shell_event(ShellEvent::Opened);
        let _away = runner.lifecycle(kobo_sdk::Lifecycle::Background);
        let commands = runner.shell_event(ShellEvent::Output(b"built\r\n".to_vec()));
        assert!(
            screens(&commands).is_empty(),
            "nothing is drawn for a panel showing something else"
        );

        let commands = runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
        let screen = screens(&commands).pop().expect("coming back redraws");
        let text = layout(&screen)
            .nodes
            .iter()
            .filter(|node| node.kind == LayoutKind::TerminalGrid)
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("built"),
            "what arrived while away must be on the screen that comes back"
        );
    }

    #[test]
    fn control_is_shown_in_its_label_because_there_is_nowhere_else() {
        let (mut runner, _commands) = started();
        let commands = runner.action(action_id("term.ctrl"));
        let screen = screens(&commands).pop().expect("a modifier redraws");
        let labels = layout(&screen)
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>();
        assert!(labels.iter().any(|label| label == "CTRL"));
    }

    #[test]
    fn a_status_says_what_happened_in_words_rather_than_an_exit_code() {
        assert_eq!(Status::Ended(0).title(), "Shell closed");
        // An exit after a failed command is still the owner closing it.
        assert_eq!(Status::Ended(1).title(), "Shell closed");
        assert_eq!(Status::Ended(1).short_title(), "Closed");
        assert_eq!(Status::Ended(-1).title(), "Shell was stopped");
        for status in [Status::Ended(1), Status::Ended(127), Status::Ended(-9)] {
            assert!(
                !status
                    .title()
                    .chars()
                    .any(|character| character.is_ascii_digit()),
                "{} shows a number",
                status.title()
            );
        }
        assert_eq!(Status::Running.title(), "Terminal");
        assert!(!Status::Starting.finished());
        assert!(Status::Ended(0).finished());
    }

    /// Output that scrolled off the top can be brought back without moving
    /// the keys, and typing returns to the newest line before it is sent.
    #[test]
    fn earlier_output_can_be_read_and_typing_returns_to_the_newest() {
        let (mut runner, commands) = started();
        let first = screens(&commands).pop().expect("a first screen");
        let key = action_id("kb.r0c0");
        let keys_at = layout(&first).rect_of_action(key);
        runner.shell_event(ShellEvent::Opened);
        let lines = (1..=200).fold(String::new(), |mut lines, line| {
            lines.push_str("line ");
            lines.push_str(&line.to_string());
            lines.push_str("\r\n");
            lines
        });
        runner.shell_event(ShellEvent::Output(lines.into_bytes()));

        let back = screens(&runner.action(action_id(EARLIER)))
            .pop()
            .expect("looking back redraws");
        assert_eq!(
            back.top_bar.as_ref().map(|bar| bar.title.as_str()),
            Some("Earlier output")
        );
        assert_eq!(layout(&back).rect_of_action(key), keys_at);
        assert!(layout(&back).rect_of_action(action_id(LATEST)).is_some());
        assert!(runner.app().terminal.lines_back() > 0);

        let commands = runner.action(key);
        assert_eq!(runner.app().terminal.lines_back(), 0);
        assert_eq!(sent(&commands), vec![b"q".to_vec()]);
        let latest = screens(&commands).pop().expect("returning redraws");
        assert_eq!(
            latest.top_bar.as_ref().map(|bar| bar.title.as_str()),
            Some("Terminal")
        );
    }

    /// Back from earlier output is a step inside the terminal, not out of
    /// it: it used to leave the app with the shell still running behind it.
    /// At the newest output Back is the runtime's again, and leaves.
    #[test]
    fn back_from_earlier_output_returns_to_the_newest_rather_than_leaving() {
        let (mut runner, commands) = started();
        let live = screens(&commands).pop().expect("a first screen");
        assert!(!live.owns_back, "Back at the newest output leaves the app");
        runner.shell_event(ShellEvent::Opened);
        let lines = (1..=200).fold(String::new(), |mut lines, line| {
            lines.push_str("line ");
            lines.push_str(&line.to_string());
            lines.push_str("\r\n");
            lines
        });
        runner.shell_event(ShellEvent::Output(lines.into_bytes()));
        let earlier = screens(&runner.action(action_id(EARLIER)))
            .pop()
            .expect("looking back redraws");
        assert!(earlier.owns_back, "Back from earlier output leaves the app");

        let commands = runner.action(kobo_sdk::ActionId::BACK);
        assert_eq!(runner.app().terminal.lines_back(), 0);
        assert!(sent(&commands).is_empty(), "Back types nothing");
        let latest = screens(&commands).pop().expect("returning redraws");
        assert_eq!(
            latest.top_bar.as_ref().map(|bar| bar.title.as_str()),
            Some("Terminal")
        );
        assert!(!latest.owns_back);
    }

    #[test]
    fn a_closed_shell_offers_a_restart_in_words() {
        let (mut runner, _commands) = started();
        let screen = screens(&runner.shell_event(ShellEvent::Closed { status: 1 }))
            .pop()
            .expect("closing redraws");
        let drawn = layout(&screen);
        let restart = drawn
            .nodes
            .iter()
            .find(|node| node.kind.acts_on() == Some(action_id(RESTART)))
            .expect("a way to start again");
        assert_eq!(
            restart.text_lines.first().map(String::as_str),
            Some("Restart")
        );
    }

    /// A build that ran long enough to fill the panel still leaves the battery
    /// on the screen.
    ///
    /// The device band -- clock, radio, battery -- is the runtime's, drawn
    /// above the top bar, and it is withheld only from a reading screen. A
    /// terminal is not a reading screen, so however much a build prints and
    /// however long its title grows, the one reading the owner needs before
    /// they walk away from a slow build must not be the thing that vanishes.
    /// This lays the screen out with the band the daemon supplies and asserts
    /// the battery is still there, rather than trusting that it is.
    #[test]
    fn a_long_build_cannot_hide_the_battery() {
        let (mut runner, _commands) = started();
        let _running = runner.shell_event(ShellEvent::Opened);
        let commands = runner.shell_event(ShellEvent::Output(
            b"compiling one crate after another for what feels like an age\r\n".repeat(64),
        ));
        let screen = screens(&commands)
            .pop()
            .expect("a build that prints redraws");
        let status = kobo_ui::Status::standard(
            "07:20",
            Some(kobo_ui::Percent::new(41)),
            false,
            kobo_ui::Signal::Fair,
            false,
        );
        let chrome = Chrome::with_back(true).with_status(status);
        let drawn = screen.layout_with(&CLARA_BW_METRICS, &chrome);
        assert!(
            drawn.nodes.iter().any(|node| matches!(
                node.kind,
                LayoutKind::StatusMark(kobo_ui::StatusMark::Battery { level: Some(_), .. })
            )),
            "a long build took the battery reading off the panel"
        );
    }

    #[test]
    fn typed_bytes_are_what_a_terminal_expects() {
        // Guards the two encodings a shell notices immediately: return is a
        // carriage return, and the key above it deletes rather than moving.
        let mut keys = kobo_sdk::terminal::TerminalKeys::new();
        assert_eq!(
            keys.press(action_id("kb.enter")),
            Some(Typed::Send(b"\r".to_vec()))
        );
        assert_eq!(
            keys.press(action_id("kb.backspace")),
            Some(Typed::Send(vec![0x7f]))
        );
    }
    /// The whole loop, against a real shell.
    ///
    /// Every other test here mocks the runtime, which proves the application
    /// is consistent with an idea of a terminal rather than with one. This
    /// runs the same host the daemon runs, starts a real `/bin/sh`, types into
    /// it by tapping keys and waits for the answer to appear on the screen.
    ///
    /// It is the test that would have caught every mistake that mattered: a
    /// return that sends a newline, a backspace that moves instead of
    /// deleting, a grid the shell was never told about, or output that never
    /// reaches the panel at all.
    #[test]
    fn typing_echo_into_a_real_shell_puts_its_answer_on_the_screen() {
        use kobo_policy::Capability;
        use kobo_shell::Shells;
        use std::time::{Duration, Instant};

        let mut shells = Shells::new(&[Capability::Shell]);
        let (mut runner, commands) = started();
        let mut latest = screens(&commands).pop();

        // The runtime side of the loop: every request the application made
        // goes to the same host the daemon uses, and everything that comes
        // back goes to the application.
        let serve = |runner: &mut AppRunner<App>,
                     shells: &mut Shells,
                     commands: Vec<Command>,
                     latest: &mut Option<Screen>| {
            let mut queue = commands;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let mut next = Vec::new();
                for command in queue.drain(..) {
                    match command {
                        Command::SetScreen(screen) => *latest = Some(screen),
                        Command::Shell(request) => {
                            if let Some(event) = shells.handle(request) {
                                next.extend(runner.shell_event(event));
                            }
                        }
                        _ => {}
                    }
                }
                for event in shells.drain() {
                    next.extend(runner.shell_event(event));
                }
                if next.is_empty() {
                    return;
                }
                queue = next;
                if Instant::now() > deadline {
                    return;
                }
            }
        };

        serve(&mut runner, &mut shells, commands, &mut latest);
        assert!(shells.is_open(), "a real shell has to have started");

        let grid = |latest: &Option<Screen>| {
            let screen = latest.clone().expect("a screen exists by now");
            layout(&screen)
                .nodes
                .iter()
                .filter(|node| node.kind == LayoutKind::TerminalGrid)
                .flat_map(|node| node.text_lines.clone())
                .collect::<Vec<_>>()
                .join("\n")
        };

        // Typing waits for the shell's first prompt, as a person would. Keys
        // sent before it echo ahead of the prompt, which then lands inside
        // the command or in front of the answer, and the screen comes out
        // differently from one run to the next. The prompt is `$ ` from the
        // shell on a reader or a Mac, and the folder followed by `>` from
        // the one on Windows.
        let prompted = |text: &str| {
            text.lines()
                .any(|line| matches!(line.trim_end().chars().last(), Some('$' | '>')))
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let commands = runner.action(action_id("nothing at all"));
            serve(&mut runner, &mut shells, commands, &mut latest);
            if prompted(&grid(&latest)) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the shell never showed its prompt; screen was:\n{}",
                grid(&latest)
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        for key in [
            "kb.r0c2", "kb.r2c2", "kb.r1c5", "kb.r0c8", "kb.space", "kb.r1c5", "kb.r0c7",
            "kb.enter",
        ] {
            let commands = runner.action(action_id(key));
            serve(&mut runner, &mut shells, commands, &mut latest);
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let commands = runner.action(action_id("nothing at all"));
            serve(&mut runner, &mut shells, commands, &mut latest);
            let text = grid(&latest);
            // The answer is a line that is exactly `hi`. The typed command
            // echoes too, but after the prompt it waited for, never as that
            // whole line, so this tells a shell that ran the line from one
            // still waiting for a line ending it never got.
            if text.lines().any(|line| line.trim_end() == "hi") {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the shell never answered; screen was:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
