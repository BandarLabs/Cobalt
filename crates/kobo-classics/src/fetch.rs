//! One file brought over from Project Gutenberg in pieces.
//!
//! A piece is cleaned as it arrives and then let go of, so a novel of three
//! megabytes never sits in memory beside its cleaned copy, and the work of
//! cleaning it is spread over the wait for the next piece. The transfer stops
//! as soon as every work asked for has been found to its last word.

use crate::clean::{Cleaned, Cleaner, Missing};
use kobo_sdk::failure::{Cause, Problem, Service};
use kobo_sdk::{Context, StandardState, Task, TaskError, TaskId, TaskOutcome};

/// One piece of a file. A slow connection has thirty seconds for each.
const PIECE: u32 = 256 * 1024;

/// The most pieces one file may take. The longest novel here needs eleven.
const MOST_PIECES: u32 = 32;

/// Where the files are, first choice first. The second is the copy that
/// Project Gutenberg keeps for programs and names in its rules for them.
const HOSTS: [&str; 2] = ["www.gutenberg.org", "gutenberg.pglaf.org"];

/// The address of a book's plain text on one of the hosts.
fn address(host: usize, id: u32) -> String {
    let host = HOSTS[host.min(HOSTS.len() - 1)];
    format!("https://{host}/cache/epub/{id}/pg{id}.txt")
}

/// A file on its way, and the works being looked for in it.
#[derive(Debug)]
pub struct Download {
    id: u32,
    host: usize,
    received: u32,
    task: Option<TaskId>,
    ended: bool,
    cleaners: Vec<Cleaner>,
}

/// What a finished task meant to a download.
#[derive(Debug)]
pub enum Progress {
    /// The task was somebody else's.
    Elsewhere,
    /// A piece arrived and the next is on its way.
    Moving,
    /// Nothing more is needed. Take the works with [`Download::finish`].
    Done,
    /// The transfer stopped, and this is what to show for it.
    Failed(Problem),
}

impl Download {
    /// A download of one book's file. Nothing is asked for until
    /// [`Self::start`].
    #[must_use]
    pub const fn new(id: u32, cleaners: Vec<Cleaner>) -> Self {
        Self {
            id,
            host: 0,
            received: 0,
            task: None,
            ended: false,
            cleaners,
        }
    }

    /// Which book's file this is.
    #[must_use]
    pub const fn id(&self) -> u32 {
        self.id
    }

    /// How many bytes have arrived.
    #[must_use]
    pub const fn received(&self) -> u32 {
        self.received
    }

    /// Asks for the first piece, or for the next one after a failure.
    ///
    /// # Errors
    ///
    /// When the runtime has no room for another task.
    pub fn start(&mut self, context: &mut Context) -> Result<(), Problem> {
        if self.task.is_some() {
            return Ok(());
        }
        self.task = context.spawn_retrying(Task::Fetch {
            url: address(self.host, self.id),
            offset: self.received,
            max_bytes: PIECE,
            credential: None,
            headers: Vec::new(),
        });
        if self.task.is_some() {
            Ok(())
        } else {
            Err(problem(
                Cause::TimedOut,
                "The reader is busy with other work. Try again in a moment.",
            ))
        }
    }

    /// Lets go of the piece on its way.
    pub fn cancel(&mut self, context: &mut Context) {
        if let Some(task) = self.task.take() {
            context.cancel(task);
        }
    }

    /// Takes a finished task, if it was this download's.
    pub fn advance(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> Progress {
        if self.task != Some(task) {
            return Progress::Elsewhere;
        }
        self.task = None;
        let service = Service::new("Project Gutenberg");
        if let Some(problem) = service.problem(outcome) {
            return self.stopped(context, problem);
        }
        let TaskOutcome::Completed(bytes) = outcome else {
            return Progress::Failed(problem(Cause::TimedOut, "The download was stopped."));
        };
        for cleaner in &mut self.cleaners {
            cleaner.feed(bytes);
        }
        let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        self.received = self.received.saturating_add(length);
        self.ended = length < PIECE || self.received >= PIECE * MOST_PIECES;
        if self.ended || self.cleaners.iter().all(Cleaner::is_done) {
            return Progress::Done;
        }
        match self.start(context) {
            Ok(()) => Progress::Moving,
            Err(problem) => Progress::Failed(problem),
        }
    }

    /// Tries the second host when the first will not serve the file.
    ///
    /// Only at the start. The two hosts may hold editions of the file made a
    /// day apart, and the end of one does not fit the beginning of the other.
    fn stopped(&mut self, context: &mut Context, found: Problem) -> Progress {
        let elsewhere = matches!(
            found.cause,
            Cause::Unreachable | Cause::TimedOut | Cause::NotFound | Cause::Forbidden
        );
        if elsewhere && self.received == 0 && self.host + 1 < HOSTS.len() {
            self.host += 1;
            if self.start(context).is_ok() {
                return Progress::Moving;
            }
        }
        Progress::Failed(worded(found))
    }

    /// Each work asked for, in the order they were given to [`Self::new`].
    #[must_use]
    pub fn finish(self) -> Vec<Result<Cleaned, Missing>> {
        self.cleaners.into_iter().map(Cleaner::finish).collect()
    }
}

/// The shared wording speaks of a server address the owner could check. The
/// address here is the app's own, so these say what the owner can do.
fn worded(mut found: Problem) -> Problem {
    match found.cause {
        Cause::NotFound | Cause::Forbidden => {
            "Project Gutenberg would not send this file. Try again tomorrow."
                .clone_into(&mut found.message);
            found.retryable = true;
        }
        Cause::Unreachable => {
            "Project Gutenberg did not answer. Try again in a few minutes."
                .clone_into(&mut found.message);
        }
        _ => {}
    }
    found
}

fn problem(cause: Cause, message: &str) -> Problem {
    Problem {
        cause,
        message: message.to_owned(),
        retryable: true,
        state: StandardState::Error,
    }
}

/// What to show when a file arrived whole and the work was not in it.
#[must_use]
pub fn changed(title: &str) -> Problem {
    Problem {
        retryable: false,
        ..problem(
            Cause::NotFound,
            &format!(
                "The file for {title} at Project Gutenberg has changed and this version of the \
                 app cannot read it. Check the Store for an update."
            ),
        )
    }
}

/// What to show for a task error that did not come from a download.
#[must_use]
pub fn explain(error: TaskError) -> Problem {
    worded(Service::new("Project Gutenberg").explain(error))
}

#[cfg(test)]
mod tests {
    use super::{address, Cleaner, Download, Progress, PIECE};
    use kobo_sdk::{Command, Context, Task, TaskError, TaskId, TaskOutcome};

    /// The task a download has just asked for, and where in which file.
    fn asked(context: &mut Context) -> (TaskId, String, u32) {
        context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Spawn {
                    task,
                    work: Task::Fetch { url, offset, .. },
                } => Some((task, url, offset)),
                _ => None,
            })
            .expect("nothing was asked for")
    }

    fn download() -> Download {
        Download::new(12, vec![Cleaner::new("It began", "and ended")])
    }

    #[test]
    fn a_file_is_asked_for_in_pieces_until_the_work_is_whole() {
        let mut context = Context::default();
        let mut download = download();
        download.start(&mut context).unwrap();
        let (task, url, offset) = asked(&mut context);
        assert_eq!(url, address(0, 12));
        assert_eq!(offset, 0);
        let mut first = b"\nIt began in the rain.\n\n".to_vec();
        first.resize(PIECE as usize, b'\n');
        let progress = download.advance(&mut context, task, &TaskOutcome::Completed(first));
        assert!(matches!(progress, Progress::Moving));
        let (task, _, offset) = asked(&mut context);
        assert_eq!(offset, PIECE);
        // Longer than a piece could be short by, so only the last words end it.
        let mut second = b"It rained, and ended.\n\n".to_vec();
        second.resize(PIECE as usize, b'\n');
        let progress = download.advance(&mut context, task, &TaskOutcome::Completed(second));
        assert!(matches!(progress, Progress::Done));
        let works = download.finish();
        assert_eq!(
            works[0].as_ref().unwrap().text,
            "FIt began in the rain.\nPIt rained, and ended.\n"
        );
    }

    #[test]
    fn a_file_that_ends_early_is_done_and_the_work_is_missing() {
        let mut context = Context::default();
        let mut download = download();
        download.start(&mut context).unwrap();
        let (task, ..) = asked(&mut context);
        let bytes = b"It began in the rain.\n\n".to_vec();
        let progress = download.advance(&mut context, task, &TaskOutcome::Completed(bytes));
        assert!(matches!(progress, Progress::Done));
        assert!(download.finish()[0].is_err());
    }

    #[test]
    fn a_host_that_does_not_answer_is_followed_by_the_other() {
        let mut context = Context::default();
        let mut download = download();
        download.start(&mut context).unwrap();
        let (task, ..) = asked(&mut context);
        let failed = TaskOutcome::Failed(TaskError::Unreachable);
        assert!(matches!(
            download.advance(&mut context, task, &failed),
            Progress::Moving
        ));
        let (task, url, _) = asked(&mut context);
        assert_eq!(url, address(1, 12));
        let Progress::Failed(problem) = download.advance(&mut context, task, &failed) else {
            panic!("the second host failed too");
        };
        assert!(problem.retryable);
        assert!(!problem.message.contains("server address"));
    }

    #[test]
    fn a_reader_with_no_network_is_told_so_and_no_second_host_is_tried() {
        let mut context = Context::default();
        let mut download = download();
        download.start(&mut context).unwrap();
        let (task, ..) = asked(&mut context);
        let progress =
            download.advance(&mut context, task, &TaskOutcome::Failed(TaskError::Offline));
        let Progress::Failed(problem) = progress else {
            panic!("there is no network");
        };
        assert!(problem.message.contains("Wi-Fi"));
    }

    #[test]
    fn a_failed_piece_is_asked_for_again_from_where_the_file_had_got_to() {
        let mut context = Context::default();
        let mut download = download();
        download.start(&mut context).unwrap();
        let (task, ..) = asked(&mut context);
        let mut first = b"\nIt began in the rain.\n\n".to_vec();
        first.resize(PIECE as usize, b'\n');
        let _ = download.advance(&mut context, task, &TaskOutcome::Completed(first));
        let (task, ..) = asked(&mut context);
        let failed = TaskOutcome::Failed(TaskError::TimedOut);
        assert!(matches!(
            download.advance(&mut context, task, &failed),
            Progress::Failed(_)
        ));
        download.start(&mut context).unwrap();
        assert_eq!(asked(&mut context).2, PIECE);
    }

    #[test]
    fn a_task_that_is_not_the_downloads_is_left_alone() {
        let mut context = Context::default();
        let mut download = download();
        download.start(&mut context).unwrap();
        let progress = download.advance(
            &mut context,
            TaskId(9_999),
            &TaskOutcome::Completed(Vec::new()),
        );
        assert!(matches!(progress, Progress::Elsewhere));
    }
}
