//! What the runtime has to say to one application.
//!
//! An application reads its socket from its own loop, so one that is laying
//! out a page or running a page's scripts reads nothing meanwhile. The socket
//! holds a fifth of a megabyte; an answer longer than that waited for the
//! application, and the loop that serves the panel, the buttons and every
//! other application waited with it. With a dozen files of a web page arriving
//! at once that was most of the time a page took to load.
//!
//! So each application has a thread that writes to it, in the order things
//! were said, and the loop only leaves them here. Answers wait here instead of
//! in the task runner. There are never more of them than the application has
//! tasks, because its places come free only when it has read them.

use kobo_protocol::channel::Stream;
use kobo_protocol::Frame;
use std::io;
use std::sync::mpsc;
use std::thread;

/// The way to one application. Dropping it leaves what was said to be written.
#[derive(Debug)]
pub struct Outbox {
    frames: mpsc::Sender<Frame>,
}

impl Outbox {
    /// Starts writing to an application.
    ///
    /// When it has exited, or takes longer over a frame than the stream's
    /// write limit, that is passed to `say` once and the stream is closed both
    /// ways, which whoever reads from it sees as its end.
    ///
    /// # Errors
    ///
    /// When there is no thread to be had.
    pub fn new(
        mut stream: Stream,
        name: String,
        say: impl Fn(&str) + Send + 'static,
    ) -> io::Result<Self> {
        let (frames, waiting) = mpsc::channel::<Frame>();
        thread::Builder::new()
            .name("to application".into())
            // It copies bytes from here to there, and calls nothing deep.
            .stack_size(256 * 1024)
            .spawn(move || {
                for frame in waiting {
                    if let Err(error) = kobo_protocol::write_to(&mut stream, &frame) {
                        say(&format!(
                            "{name} did not take a message ({error}); it is closed"
                        ));
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                }
            })?;
        Ok(Self { frames })
    }

    /// Says one thing. To an application that has gone it says nothing, which
    /// is not this caller's to notice: the loop hears of it from the thread
    /// that reads from the application.
    pub fn send(&self, frame: Frame) {
        let _ = self.frames.send(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::Outbox;
    use kobo_protocol::{Frame, Message, TaskId, TaskOutcome, VERSION};
    use std::io::Read;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn frame(message: Message) -> Frame {
        Frame {
            version: VERSION,
            request_id: 0,
            message,
        }
    }

    #[test]
    fn a_long_answer_to_a_busy_application_holds_nobody_up_and_order_is_kept() {
        let (ours, mut theirs) = kobo_protocol::channel::pair().expect("a socket pair");
        let outbox = Outbox::new(ours, "a busy application".into(), |_| {}).expect("a thread");
        let began = Instant::now();
        let said: Vec<Message> = (1..=3)
            .flat_map(|n| {
                [
                    Message::TaskOutcome {
                        task: TaskId(n),
                        outcome: TaskOutcome::Completed(vec![b'x'; 3_000_000]),
                    },
                    Message::PrepareSuspend {
                        generation: u64::from(n),
                    },
                ]
            })
            .collect();
        for message in &said {
            outbox.send(frame(message.clone()));
        }
        assert!(began.elapsed() < Duration::from_secs(2));
        // Everything said is still written after the way to it is dropped.
        drop(outbox);
        for message in said {
            let read = kobo_protocol::read_from(&mut theirs).expect("a frame");
            assert!(read.message == message, "out of order");
        }
        assert!(matches!(theirs.read(&mut [0]), Ok(0)));
    }

    #[test]
    fn an_application_that_stops_reading_is_closed_and_that_is_said_once() {
        let (ours, mut theirs) = kobo_protocol::channel::pair().expect("a socket pair");
        ours.set_write_timeout(Some(Duration::from_millis(50)))
            .expect("a write limit");
        theirs
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("a read limit");
        let (say, said) = mpsc::channel();
        let outbox = Outbox::new(ours, "a stuck application".into(), move |line| {
            say.send(line.to_owned()).expect("the test listens");
        })
        .expect("a thread");
        for _ in 0..3 {
            outbox.send(frame(Message::TaskOutcome {
                task: TaskId(1),
                outcome: TaskOutcome::Completed(vec![0; 3_000_000]),
            }));
        }
        let line = said.recv_timeout(Duration::from_secs(20)).expect("a line");
        assert!(line.starts_with("a stuck application did not take a message"));
        // Its side sees the end once it has read what was sent, which is what
        // tells whoever reads for it that it has gone.
        let mut sent = Vec::new();
        theirs
            .read_to_end(&mut sent)
            .expect("the end of the stream");
        assert!(!sent.is_empty());
        outbox.send(frame(Message::PrepareSuspend { generation: 1 }));
        assert!(said.recv_timeout(Duration::from_secs(1)).is_err());
    }
}
