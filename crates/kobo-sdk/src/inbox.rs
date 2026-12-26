//! What the runtime has sent and the application has not taken yet.
//!
//! An application hears of a tap when it asks for its next event, and it asks
//! when it is done with the last one. That is fine for work that takes a
//! moment. An application that runs somebody else's program for seconds, as a
//! browser does, has to be able to look up in the middle and see that its
//! owner wants something, without losing what was sent or its order.
use std::cell::RefCell;
use std::io::{self, Read};
use std::rc::{Rc, Weak};

use kobo_protocol::{channel, Message};

/// How much is read ahead at most. More than that is left in the socket.
const AHEAD: usize = 256 * 1024;

thread_local! {
    /// The inbox of the client on this thread. Applications have one of each.
    static CURRENT: RefCell<Weak<RefCell<Inbox>>> = const { RefCell::new(Weak::new()) };
}

/// Whether the owner has done something this application has not answered yet:
/// touched it, turned a page, typed, left it or put the reader to sleep.
///
/// Costs a look at the socket and takes nothing from it that will not still
/// be delivered in its turn. False for an application that is not connected,
/// as in its tests.
#[must_use]
pub fn owner_is_waiting() -> bool {
    let inbox = CURRENT.with(|current| current.borrow().upgrade());
    inbox.is_some_and(|inbox| {
        inbox
            .try_borrow_mut()
            .is_ok_and(|mut inbox| inbox.owner_is_waiting())
    })
}

/// The reading side of a connection, with what was read ahead of its turn.
#[derive(Debug)]
pub(crate) struct Inbox {
    stream: channel::Stream,
    ahead: Vec<u8>,
    /// How much of `ahead` has been handed out.
    taken: usize,
}

impl Inbox {
    pub(crate) fn new(stream: channel::Stream) -> Rc<RefCell<Self>> {
        let inbox = Rc::new(RefCell::new(Self {
            stream,
            ahead: Vec::new(),
            taken: 0,
        }));
        CURRENT.with(|current| *current.borrow_mut() = Rc::downgrade(&inbox));
        inbox
    }

    fn owner_is_waiting(&mut self) -> bool {
        self.read_ahead();
        let mut rest = &self.ahead[self.taken..];
        // A message that has only partly arrived ends this, and is seen whole
        // the next time.
        while let Ok(frame) = kobo_protocol::read_from(&mut rest) {
            if is_from_the_owner(&frame.message) {
                return true;
            }
        }
        false
    }

    /// Takes in what has arrived, without waiting for more. An error is left
    /// for the next real read to meet and report.
    fn read_ahead(&mut self) {
        if self.stream.set_nonblocking(true).is_err() {
            return;
        }
        let mut piece = [0_u8; 4096];
        while self.ahead.len() - self.taken < AHEAD {
            match self.stream.read(&mut piece) {
                Ok(count) if count > 0 => self.ahead.extend_from_slice(&piece[..count]),
                _ => break,
            }
        }
        let _ignored = self.stream.set_nonblocking(false);
    }
}

impl Read for Inbox {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.taken == self.ahead.len() {
            return self.stream.read(into);
        }
        let count = (&self.ahead[self.taken..]).read(into)?;
        self.taken += count;
        if self.taken == self.ahead.len() {
            self.ahead.clear();
            self.taken = 0;
        }
        Ok(count)
    }
}

/// Answers from the network, from storage and from the device arrive all the
/// time and are nobody's impatience.
const fn is_from_the_owner(message: &Message) -> bool {
    matches!(
        message,
        Message::Action { .. }
            | Message::TextHold { .. }
            | Message::TextSweep { .. }
            | Message::PageTurn { .. }
            | Message::Key(_)
            | Message::Launch { .. }
            | Message::Lifecycle(_)
            | Message::PrepareSuspend { .. }
            | Message::Exit
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_protocol::{write_to, Frame, Lifecycle};

    fn send(to: &mut channel::Stream, message: Message) {
        let frame = Frame {
            version: kobo_protocol::VERSION,
            request_id: 1,
            message,
        };
        write_to(to, &frame).expect("a message sent");
    }

    fn next(inbox: &Rc<RefCell<Inbox>>) -> Message {
        kobo_protocol::read_from(&mut *inbox.borrow_mut())
            .expect("a message")
            .message
    }

    #[test]
    fn a_tap_is_seen_while_the_application_works_and_is_still_delivered_in_its_turn() {
        let (ours, mut theirs) = channel::pair().expect("a socket pair");
        let inbox = Inbox::new(ours);
        assert!(!owner_is_waiting());
        let answer = Message::StoreResult(kobo_protocol::StoreResult::Saved {
            key: "a".to_owned(),
        });
        send(&mut theirs, answer.clone());
        assert!(!owner_is_waiting());
        send(&mut theirs, Message::PageTurn { forward: true });
        assert!(owner_is_waiting());
        assert!(owner_is_waiting());
        assert_eq!(next(&inbox), answer);
        assert!(owner_is_waiting());
        assert_eq!(next(&inbox), Message::PageTurn { forward: true });
        assert!(!owner_is_waiting());
        // What comes later is read from the socket again.
        send(&mut theirs, Message::Lifecycle(Lifecycle::Background));
        assert_eq!(next(&inbox), Message::Lifecycle(Lifecycle::Background));
    }

    #[test]
    fn half_a_message_is_waited_for_and_an_ended_connection_is_reported_by_the_next_read() {
        use std::io::Write;
        let (ours, mut theirs) = channel::pair().expect("a socket pair");
        let inbox = Inbox::new(ours);
        let mut bytes = Vec::new();
        let frame = Frame {
            version: kobo_protocol::VERSION,
            request_id: 1,
            message: Message::PageTurn { forward: false },
        };
        write_to(&mut bytes, &frame).expect("bytes");
        let (first, last) = bytes.split_at(bytes.len() - 1);
        theirs.write_all(first).expect("the first part");
        assert!(!owner_is_waiting());
        theirs.write_all(last).expect("the last part");
        assert!(owner_is_waiting());
        drop(theirs);
        assert_eq!(next(&inbox), Message::PageTurn { forward: false });
        assert!(!owner_is_waiting());
        assert!(kobo_protocol::read_from(&mut *inbox.borrow_mut()).is_err());
    }

    #[test]
    fn nobody_waits_for_an_application_that_is_not_connected() {
        assert!(!owner_is_waiting());
        drop(Inbox::new(channel::pair().expect("a socket pair").0));
        assert!(!owner_is_waiting());
    }
}
