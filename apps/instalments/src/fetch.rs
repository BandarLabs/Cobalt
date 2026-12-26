//! The files of a novel brought over whole.
//!
//! `kobo_classics` cleans a file as it comes and stops at the last words it
//! was told to look for. A novel nobody has read beforehand has to be seen
//! whole, since its headings are judged by each other, so its files are kept
//! in memory until the last of them is here. The longest is three megabytes.

use kobo_classics::{fetch::explain, Progress};
use kobo_sdk::failure::{Cause, Problem};
use kobo_sdk::{Context, StandardState, Task, TaskError, TaskId, TaskOutcome};

/// One piece of a file. A slow connection has thirty seconds for each.
const PIECE: u32 = 256 * 1024;

/// The most that one novel may take, all its files together.
const MOST: usize = 12 * 1024 * 1024;

/// Where the files are, first choice first. The second is the copy that
/// Project Gutenberg keeps for programs.
const HOSTS: [&str; 2] = ["www.gutenberg.org", "gutenberg.pglaf.org"];

fn address(host: usize, id: u32) -> String {
    let host = HOSTS[host.min(HOSTS.len() - 1)];
    format!("https://{host}/cache/epub/{id}/pg{id}.txt")
}

/// The files of one novel on their way.
#[derive(Debug)]
pub struct Files {
    numbers: Vec<u32>,
    host: usize,
    /// The files that are here, and at the end the one that is coming.
    here: Vec<Vec<u8>>,
    task: Option<TaskId>,
}

impl Files {
    /// Nothing is asked for until [`Self::start`].
    pub fn new(numbers: Vec<u32>) -> Self {
        Self {
            numbers,
            host: 0,
            here: vec![Vec::new()],
            task: None,
        }
    }

    /// How many bytes have arrived.
    pub fn received(&self) -> u32 {
        let bytes: usize = self.here.iter().map(Vec::len).sum();
        u32::try_from(bytes).unwrap_or(u32::MAX)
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
        let coming = self.here.len() - 1;
        let id = self.numbers.get(coming).copied().unwrap_or(0);
        self.task = context.spawn_retrying(Task::Fetch {
            url: address(self.host, id),
            offset: u32::try_from(self.here[coming].len()).unwrap_or(u32::MAX),
            max_bytes: PIECE,
            credential: None,
            headers: Vec::new(),
        });
        if self.task.is_some() {
            Ok(())
        } else {
            Err(Problem {
                cause: Cause::TimedOut,
                message: "The reader is busy with other work. Try again in a moment.".to_owned(),
                retryable: true,
                state: StandardState::Error,
            })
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
        let bytes = match outcome {
            TaskOutcome::Completed(bytes) => bytes,
            TaskOutcome::Failed(error) => return self.stopped(context, *error),
            TaskOutcome::Cancelled => return Progress::Failed(explain(TaskError::TimedOut)),
        };
        let coming = self.here.len() - 1;
        self.here[coming].extend_from_slice(bytes);
        let whole = u32::try_from(bytes.len()).unwrap_or(u32::MAX) < PIECE;
        let full = self.here.iter().map(Vec::len).sum::<usize>() >= MOST;
        if whole || full {
            if self.here.len() >= self.numbers.len() || full {
                return Progress::Done;
            }
            self.here.push(Vec::new());
        }
        match self.start(context) {
            Ok(()) => Progress::Moving,
            Err(problem) => Progress::Failed(problem),
        }
    }

    /// Tries the second host when the first will not serve a file.
    ///
    /// Only at the start of the first. The two may hold editions made a day
    /// apart, and the end of one does not fit the beginning of the other.
    fn stopped(&mut self, context: &mut Context, error: TaskError) -> Progress {
        let problem = explain(error);
        let elsewhere = matches!(
            problem.cause,
            Cause::Unreachable | Cause::TimedOut | Cause::NotFound | Cause::Forbidden
        );
        if elsewhere && self.received() == 0 && self.host + 1 < HOSTS.len() {
            self.host += 1;
            if self.start(context).is_ok() {
                return Progress::Moving;
            }
        }
        Progress::Failed(problem)
    }

    /// The files as text, their lines ended one way.
    pub fn finish(self) -> Vec<String> {
        self.here
            .into_iter()
            .map(|bytes| String::from_utf8_lossy(&bytes).replace("\r\n", "\n"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Files, PIECE};
    use kobo_classics::Progress;
    use kobo_sdk::{Command, Context, Task, TaskError, TaskId, TaskOutcome};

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

    #[test]
    fn every_volume_comes_over_one_after_another() {
        let mut context = Context::default();
        let mut files = Files::new(vec![11, 12]);
        files.start(&mut context).unwrap();
        let (task, url, offset) = asked(&mut context);
        assert!(url.ends_with("/11/pg11.txt") && offset == 0);
        let piece = TaskOutcome::Completed(vec![b'a'; PIECE as usize]);
        assert!(matches!(
            files.advance(&mut context, task, &piece),
            Progress::Moving
        ));
        let (task, _, offset) = asked(&mut context);
        assert_eq!(offset, PIECE);
        let end = TaskOutcome::Completed(b"end\r\n".to_vec());
        assert!(matches!(
            files.advance(&mut context, task, &end),
            Progress::Moving
        ));
        let (task, url, offset) = asked(&mut context);
        assert!(url.ends_with("/12/pg12.txt") && offset == 0);
        assert!(matches!(
            files.advance(&mut context, task, &end),
            Progress::Done
        ));
        let files = files.finish();
        assert_eq!(files.len(), 2);
        assert!(files[0].ends_with("end\n") && files[1] == "end\n");
    }

    #[test]
    fn the_second_host_is_tried_once_and_only_at_the_start() {
        let mut context = Context::default();
        let mut files = Files::new(vec![11]);
        files.start(&mut context).unwrap();
        let (task, first, _) = asked(&mut context);
        let refused = TaskOutcome::Failed(TaskError::Unreachable);
        assert!(matches!(
            files.advance(&mut context, task, &refused),
            Progress::Moving
        ));
        let (task, second, _) = asked(&mut context);
        assert_ne!(first, second);
        assert!(matches!(
            files.advance(&mut context, task, &refused),
            Progress::Failed(_)
        ));
        files.start(&mut context).unwrap();
        assert_eq!(asked(&mut context).1, second);
    }
}
