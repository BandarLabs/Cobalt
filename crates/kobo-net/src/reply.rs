//! An answer that somebody is waiting for without a thread to wait on.

use kobo_protocol::TaskError;

type Waiting = Box<dyn FnOnce(Result<Vec<u8>, TaskError>) + Send>;

/// Where the answer to a task goes that nobody works on.
///
/// Most tasks are a thread that returns. One that only waits for a message to
/// arrive, or for a piece of a body to be wanted, would be a thread that does
/// nothing, so it leaves this instead. It is used once. One that is dropped
/// says that nothing came of it, so that a task is never forgotten.
pub struct Reply(Option<Waiting>);

impl Reply {
    #[must_use]
    pub fn new(waiting: impl FnOnce(Result<Vec<u8>, TaskError>) + Send + 'static) -> Self {
        Self(Some(Box::new(waiting)))
    }

    pub fn give(mut self, answer: Result<Vec<u8>, TaskError>) {
        if let Some(waiting) = self.0.take() {
            waiting(answer);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some(waiting) = self.0.take() {
            waiting(Err(TaskError::Unreachable));
        }
    }
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Reply")
    }
}
