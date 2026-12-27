//! A body that is sent while it is still arriving from the application.
//!
//! Somebody uploads a photo of ten megabytes. The application holds it, and
//! the runtime would hold it again before the first byte could leave, and once
//! more while it is taken from the frame it came in. So it comes in pieces. The
//! request starts at once, asks for a piece whenever it has sent one, and the
//! application answers with the next. One piece is being sent and one waits,
//! and nothing else of the body is in the runtime.

use super::{Reply, TaskError, IO_POLL};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long the application may take over the next piece. It has the body, so
/// this is only reached by one that has stopped working.
const PATIENCE: Duration = Duration::from_secs(60);

/// The way from the tasks that bring pieces to the request that sends them.
pub struct Upload {
    length: u32,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    waiting: Option<(Vec<u8>, Reply)>,
    /// How much has come, with what waits.
    come: usize,
    is_over: bool,
}

impl Upload {
    #[must_use]
    pub fn new(length: u32) -> Arc<Self> {
        Arc::new(Self {
            length,
            state: Mutex::default(),
            changed: Condvar::new(),
        })
    }

    /// How long all of it is.
    #[must_use]
    pub fn length(&self) -> u32 {
        self.length
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the next piece. `reply` is answered when there is room for
    /// another one, and with a failure when no more are wanted.
    pub fn bring(&self, piece: Vec<u8>, reply: Reply) {
        let mut state = self.state();
        let fits = state.come.saturating_add(piece.len()) <= self.length as usize;
        let refused = if state.is_over {
            Some(TaskError::NotFound)
        } else if piece.is_empty() || !fits || state.waiting.is_some() {
            Some(TaskError::Denied)
        } else {
            None
        };
        if let Some(error) = refused {
            drop(state);
            return reply.give(Err(error));
        }
        state.come += piece.len();
        state.waiting = Some((piece, reply));
        self.changed.notify_all();
    }

    /// Waits for the next piece, which is `None` when all have come.
    pub(crate) fn next(&self, cancelled: &dyn Fn() -> bool) -> Result<Option<Vec<u8>>, TaskError> {
        let since = Instant::now();
        let mut state = self.state();
        loop {
            if cancelled() || state.is_over || since.elapsed() >= PATIENCE {
                return Err(TaskError::TimedOut);
            }
            if let Some((piece, reply)) = state.waiting.take() {
                drop(state);
                reply.give(Ok(Vec::new()));
                return Ok(Some(piece));
            }
            if state.come == self.length as usize {
                return Ok(None);
            }
            state = self
                .changed
                .wait_timeout(state, IO_POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The request is over, however it ended, and wants no more.
    pub fn end(&self) {
        let waiting = {
            let mut state = self.state();
            state.is_over = true;
            state.waiting.take()
        };
        self.changed.notify_all();
        if let Some((_, reply)) = waiting {
            reply.give(Err(TaskError::NotFound));
        }
    }
}

impl std::fmt::Debug for Upload {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Upload({} bytes)", self.length)
    }
}
