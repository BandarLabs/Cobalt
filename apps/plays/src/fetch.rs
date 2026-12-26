//! Brings one play over from Project Gutenberg, reads it, and puts it on the
//! shelf.
//!
//! Only the stretch of the file that holds the play is asked for, which spares
//! a slow connection the licence and, in a volume of eight, the other seven.
//! Should the file have changed since the list was made, the play is not where
//! it was, and the whole file is asked for once instead.

use crate::edition::{self, Edition};
use crate::library::Play;
use kobo_sdk::failure::{Cause, Problem, Service};
use kobo_sdk::{Context, StandardState, Task, TaskId, TaskOutcome};

/// One piece of a file. A slow connection has thirty seconds for each.
const PIECE: u32 = 256 * 1024;

/// The most of a file that is brought over.
const MOST: u32 = 4 * 1024 * 1024;

/// Where the files are. The second is the copy Project Gutenberg keeps for
/// programs.
const HOSTS: [&str; 2] = ["www.gutenberg.org", "gutenberg.pglaf.org"];

fn address(host: usize, file: u32) -> String {
    let host = HOSTS[host.min(HOSTS.len() - 1)];
    format!("https://{host}/cache/epub/{file}/pg{file}.txt")
}

/// A play on its way.
#[derive(Debug)]
pub struct Fetch {
    pub play: &'static Play,
    host: usize,
    /// Whether the whole file is being brought over rather than the stretch
    /// that ought to hold the play.
    whole: bool,
    bytes: Vec<u8>,
    task: Option<TaskId>,
    pub trouble: Option<Problem>,
}

/// What a finished task came to.
#[derive(Debug, Eq, PartialEq)]
pub enum Progress {
    /// The task was somebody else's.
    Elsewhere,
    /// A piece arrived and the next is on its way, or [`Fetch::trouble`] says
    /// why it is not.
    Moving,
    /// The play in the app's own form.
    Done(String),
}

impl Fetch {
    pub const fn new(play: &'static Play) -> Self {
        Self {
            play,
            host: 0,
            whole: false,
            bytes: Vec::new(),
            task: None,
            trouble: None,
        }
    }

    /// How much of the play has arrived, in hundredths.
    pub fn percent(&self) -> u8 {
        let all = usize::try_from(self.play.bytes).unwrap_or(1).max(1);
        u8::try_from((self.bytes.len() * 100 / all).min(100)).unwrap_or(100)
    }

    /// Asks for the first piece, or for the one that did not come.
    pub fn start(&mut self, context: &mut Context) {
        if self.task.is_some() {
            return;
        }
        self.trouble = None;
        let here = u32::try_from(self.bytes.len()).unwrap_or(MOST);
        let (first, left) = if self.whole {
            (0, MOST.saturating_sub(here))
        } else {
            (self.play.first_byte, self.play.bytes.saturating_sub(here))
        };
        self.task = context.spawn_retrying(Task::Fetch {
            url: address(self.host, self.play.file),
            offset: first + here,
            max_bytes: left.clamp(1, PIECE),
            credential: None,
            headers: Vec::new(),
        });
        if self.task.is_none() {
            self.trouble = Some(problem(
                Cause::TimedOut,
                "The reader is busy with other work. Try again in a moment.",
            ));
        }
    }

    pub fn cancel(&mut self, context: &mut Context) {
        if let Some(task) = self.task.take() {
            context.cancel(task);
        }
    }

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
        if let Some(found) = Service::new("Project Gutenberg").problem(outcome) {
            self.stopped(context, found);
            return Progress::Moving;
        }
        let TaskOutcome::Completed(piece) = outcome else {
            self.trouble = Some(problem(Cause::TimedOut, "The download was stopped."));
            return Progress::Moving;
        };
        self.bytes.extend_from_slice(piece);
        let all = if self.whole { MOST } else { self.play.bytes };
        let here = u32::try_from(self.bytes.len()).unwrap_or(MOST);
        let ended = piece.is_empty()
            || here >= all
            || self.whole && u32::try_from(piece.len()).unwrap_or(PIECE) < PIECE;
        if !ended {
            self.start(context);
            return Progress::Moving;
        }
        match read(self.play, &self.bytes, self.whole) {
            Ok(text) => Progress::Done(text),
            Err(_) if !self.whole => {
                self.whole = true;
                self.bytes.clear();
                self.start(context);
                Progress::Moving
            }
            Err(reason) => {
                self.bytes.clear();
                self.trouble = Some(Problem {
                    retryable: false,
                    ..problem(
                        Cause::NotFound,
                        &format!(
                            "{} at Project Gutenberg has changed and cannot be read. {reason} \
                             Check the Store for an update.",
                            self.play.title
                        ),
                    )
                });
                Progress::Moving
            }
        }
    }

    /// Tries the second host when the first will not serve the file. Only at
    /// the start, because the two may hold files made a day apart.
    fn stopped(&mut self, context: &mut Context, found: Problem) {
        let elsewhere = matches!(
            found.cause,
            Cause::Unreachable | Cause::TimedOut | Cause::NotFound | Cause::Forbidden
        );
        if elsewhere && self.bytes.is_empty() && self.host + 1 < HOSTS.len() {
            self.host += 1;
            self.start(context);
            return;
        }
        self.trouble = Some(worded(found));
    }
}

/// The play in the app's own form, out of the stretch of its file that came.
///
/// # Errors
///
/// Says why when what came is not the play the list describes.
pub fn read(play: &Play, bytes: &[u8], is_whole: bool) -> Result<String, String> {
    // A piece may begin in the middle of a letter, but never one of the play.
    let file = String::from_utf8_lossy(bytes);
    let persons: Vec<(&str, &str)> = play
        .persons
        .iter()
        .map(|person| (person.name, person.about))
        .collect();
    let edition = Edition {
        title: play.title,
        author: play.author,
        translator: play.translator,
        // The line after the play is not in the stretch that holds it.
        from: if is_whole { play.from } else { "" },
        to: if is_whole { play.to } else { "" },
        same: &play.same,
        persons: &persons,
    };
    let reading = edition::read(&edition, &file)?;
    // A file that was corrected here and there still reads as the same play.
    // One that comes out a good deal shorter has lost a part of it.
    let size = u32::try_from(reading.text.len()).unwrap_or(u32::MAX);
    if size < play.size / 10 * 9 {
        return Err("A part of the play is missing.".to_owned());
    }
    Ok(reading.text)
}

/// The shared wording speaks of a server address the owner could check. The
/// address here is the app's own, so these say what the owner can do.
fn worded(mut found: Problem) -> Problem {
    match found.cause {
        Cause::NotFound | Cause::Forbidden => {
            "Project Gutenberg would not send this play. Try again tomorrow."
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Kind;
    use crate::Plays;
    use kobo_sdk::{AppRunner, TaskError};

    const BEFORE: &str = "The licence, which is not a part of the play.\n\n";

    fn play_text() -> String {
        let mut text = String::from("ACT I\n\nSCENE I. A room over the harbour.\n\n");
        for _ in 0..6 {
            text.push_str("ANNA. The boat is late again tonight.\n\n");
            text.push_str("PETER. It was late the night he left.\n\n");
        }
        text
    }

    /// A play the list describes as it is in a file with `BEFORE` over it.
    fn listed() -> &'static Play {
        let text = play_text();
        let mut play = Play {
            id: "window",
            file: 7,
            title: "The Window",
            author: "A. Writer",
            translator: "",
            kind: Kind::Drama,
            in_verse: false,
            acts: 1,
            words: 84,
            size: 0,
            from: "ACT I",
            to: "",
            first_byte: u32::try_from(BEFORE.len()).expect("short"),
            bytes: u32::try_from(text.len()).expect("short"),
            same: Vec::new(),
            persons: Vec::new(),
            scenes: Vec::new(),
            speeches: Vec::new(),
        };
        let read = read(&play, text.as_bytes(), false).expect("the play reads");
        play.size = u32::try_from(read.len()).expect("short");
        Box::leak(Box::new(play))
    }

    fn context() -> Context {
        AppRunner::new(Plays::default()).context()
    }

    fn waiting(fetch: &Fetch) -> TaskId {
        fetch.task.expect("a piece is on its way")
    }

    #[test]
    fn a_play_arrives_in_pieces_and_is_read_when_the_last_is_here() {
        let play = listed();
        let text = play_text();
        let (one, two) = text.as_bytes().split_at(200);
        let mut context = context();
        let mut fetch = Fetch::new(play);
        fetch.start(&mut context);
        let task = waiting(&fetch);
        let first = fetch.advance(&mut context, task, &TaskOutcome::Completed(one.to_vec()));
        assert_eq!(first, Progress::Moving);
        assert!(fetch.percent() > 0 && fetch.percent() < 100);
        let task = waiting(&fetch);
        let last = fetch.advance(&mut context, task, &TaskOutcome::Completed(two.to_vec()));
        let Progress::Done(read) = last else {
            panic!("the play is read: {last:?}");
        };
        assert!(read.contains("@Anna\n"), "{read}");
    }

    #[test]
    fn a_file_that_has_changed_is_asked_for_whole() {
        let play = listed();
        let mut context = context();
        let mut fetch = Fetch::new(play);
        fetch.start(&mut context);
        let task = waiting(&fetch);
        let moved = vec![b' '; play.bytes as usize];
        fetch.advance(&mut context, task, &TaskOutcome::Completed(moved));
        assert!(fetch.whole);
        let task = waiting(&fetch);
        let whole = format!("A new note.\n\n{BEFORE}{}", play_text());
        let last = fetch.advance(
            &mut context,
            task,
            &TaskOutcome::Completed(whole.into_bytes()),
        );
        assert!(matches!(last, Progress::Done(_)), "{last:?}");
    }

    #[test]
    fn a_play_with_a_part_missing_is_refused_and_says_so() {
        let play = listed();
        let mut context = context();
        let mut fetch = Fetch::new(play);
        fetch.whole = true;
        fetch.start(&mut context);
        let task = waiting(&fetch);
        let half = play_text()[..300].as_bytes().to_vec();
        let last = fetch.advance(&mut context, task, &TaskOutcome::Completed(half));
        assert_eq!(last, Progress::Moving);
        let trouble = fetch.trouble.expect("it says what is wrong");
        assert!(trouble.message.contains("The Window"), "{trouble:?}");
        assert!(!trouble.retryable);
    }

    #[test]
    fn a_reader_with_no_network_keeps_what_came_and_can_go_on() {
        let play = listed();
        let mut context = context();
        let mut fetch = Fetch::new(play);
        fetch.start(&mut context);
        let task = waiting(&fetch);
        let piece = play_text().as_bytes()[..200].to_vec();
        fetch.advance(&mut context, task, &TaskOutcome::Completed(piece));
        let task = waiting(&fetch);
        fetch.advance(&mut context, task, &TaskOutcome::Failed(TaskError::Offline));
        assert_eq!(
            fetch.trouble.as_ref().map(|trouble| trouble.cause),
            Some(Cause::Offline)
        );
        fetch.start(&mut context);
        assert!(fetch.trouble.is_none() && fetch.task.is_some());
        assert_eq!(fetch.bytes.len(), 200);
    }
}
