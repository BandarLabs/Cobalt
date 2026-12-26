//! What a runtime can do beyond what the protocol's number says.
//!
//! The number says how frames are written, and a new one costs every installed
//! application something: it has to be built again to use it, and one built
//! for it opens on no older reader. Running more at once changes no frame. So
//! the runtime names what it offers in the environment it starts an
//! application with, and an application that finds nothing there, or a word it
//! does not know, goes on as it would have before.

use kobo_protocol::{MAX_LARGE_ANSWER, MAX_TASK_BYTES_U32};

/// The variable an application finds the offers in.
pub const VARIABLE: &str = "KOBO_OFFERS";

/// How much one application may have done for it at the same time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Offers {
    /// Tasks at once. Every runtime does four.
    pub tasks: usize,
    /// Timers that may run beside those without taking a place from them.
    pub timers: usize,
    /// The longest answer to a fetch, in bytes.
    pub answer: u32,
}

/// What every runtime does, also one that offers nothing.
impl Default for Offers {
    fn default() -> Self {
        Self {
            tasks: 4,
            timers: 0,
            answer: MAX_TASK_BYTES_U32,
        }
    }
}

impl Offers {
    /// What this runtime does. An application asks for no more timers than
    /// this; the runtime has room for more, because each request that failed
    /// for the moment waits on a timer before it is made again.
    pub const HERE: Self = Self {
        tasks: crate::MAX_TASKS_IN_FLIGHT,
        timers: 4,
        answer: MAX_LARGE_ANSWER,
    };

    /// The offers as the variable carries them.
    #[must_use]
    pub fn to_words(self) -> String {
        format!(
            "tasks={} timers={} answer={}",
            self.tasks, self.timers, self.answer
        )
    }

    /// Reads them, passing over what it does not know. An offer larger than
    /// what this code can use is cut to that, and one smaller than what every
    /// runtime does is a mistake.
    #[must_use]
    pub fn from_words(words: &str) -> Self {
        let mut offers = Self::default();
        for (name, value) in words
            .split_ascii_whitespace()
            .filter_map(|word| word.split_once('='))
        {
            let Ok(value) = value.parse::<u32>() else {
                continue;
            };
            let count = usize::try_from(value).unwrap_or(usize::MAX);
            match name {
                "tasks" => offers.tasks = count.clamp(offers.tasks, Self::HERE.tasks),
                "timers" => offers.timers = count.min(Self::HERE.timers),
                "answer" => offers.answer = value.clamp(offers.answer, Self::HERE.answer),
                _ => {}
            }
        }
        offers
    }

    /// What the runtime that started this application offers it.
    #[must_use]
    pub fn of_the_runtime() -> Self {
        std::env::var(VARIABLE).map_or_else(|_| Self::default(), |words| Self::from_words(&words))
    }
}

#[cfg(test)]
mod tests {
    use super::Offers;

    #[test]
    fn what_a_runtime_offers_reaches_the_application() {
        assert_eq!(Offers::from_words(&Offers::HERE.to_words()), Offers::HERE);
    }

    #[test]
    fn a_runtime_that_offers_nothing_does_what_every_runtime_does() {
        let plain = Offers::default();
        assert_eq!((plain.tasks, plain.timers), (4, 0));
        for words in [
            "",
            "tasks",
            "tasks=",
            "tasks=many",
            "later=9",
            "=",
            "tasks=-1",
        ] {
            assert_eq!(Offers::from_words(words), plain, "{words:?}");
        }
    }

    #[test]
    fn an_offer_is_kept_between_what_every_runtime_does_and_what_is_understood_here() {
        let offers = Offers::from_words("later=1 tasks=900 timers=900 answer=4000000000");
        assert_eq!(offers, Offers::HERE);
        assert_eq!(
            Offers::from_words("tasks=0 answer=1 timers=0"),
            Offers::default()
        );
        assert_eq!(Offers::from_words("tasks=6 later=1").tasks, 6);
    }
}
