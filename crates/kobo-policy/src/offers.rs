//! What a runtime can do beyond what the protocol's number says.
//!
//! The number says how frames are written, and a new one costs every installed
//! application something: it has to be built again to use it, and one built
//! for it opens on no older reader. Running more at once changes no frame. So
//! the runtime names what it offers in the environment it starts an
//! application with, and an application that finds nothing there, or a word it
//! does not know, goes on as it would have before.

use kobo_protocol::sockets::MAX_SOCKETS;
use kobo_protocol::{
    MAX_LARGE_ANSWER, MAX_PIECED_BODY, MAX_TASK_BYTES_U32, MAX_TASK_URL_LEN, MAX_URL_LEN,
};

/// The variable an application finds the offers in.
pub const VARIABLE: &str = "KOBO_OFFERS";

/// How the keys begin that a browser keeps what one site left under.
pub const SITE_PREFIX: &str = "site.";

/// What one application may ask for, and how much of it at the same time.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is one offer, named alone in the words that carry them"
)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Offers {
    /// Tasks at once. Every runtime does four.
    pub tasks: usize,
    /// Timers that may run beside those without taking a place from them.
    pub timers: usize,
    /// The longest answer to a fetch, in bytes.
    pub answer: u32,
    /// The longest address a task may go to, in bytes.
    pub address: usize,
    /// Whether what a browser keeps for each site stays off the card, under
    /// [`SITE_PREFIX`]. A runtime that does not say so would put it there.
    pub sites: bool,
    /// Connections that stay open, at once. None before there were any.
    pub sockets: usize,
    /// The longest body of a framed request that is not the text in its frame,
    /// in bytes. Nothing for a runtime that takes only text.
    pub body: u32,
    /// Whether a name and a password that the owner has typed may go with a
    /// framed request.
    pub sign_in: bool,
    /// Whether a framed request may ask when each step of it was taken. A
    /// runtime that does not say so refuses one that does.
    pub way: bool,
    /// Whether an account may be kept for a server at home that answers plain
    /// `http`. An older runtime takes the address for a damaged message.
    pub home: bool,
}

/// What every runtime does, also one that offers nothing.
impl Default for Offers {
    fn default() -> Self {
        Self {
            tasks: 4,
            timers: 0,
            answer: MAX_TASK_BYTES_U32,
            address: MAX_URL_LEN,
            sites: false,
            sockets: 0,
            body: 0,
            sign_in: false,
            way: false,
            home: false,
        }
    }
}

impl Offers {
    /// What this runtime does. An application asks for no more timers than
    /// this; the runtime has room for more, because each request that failed
    /// for the moment waits on a timer before it is made again.
    ///
    /// Not every application is offered all of it: see [`Self::for_app`].
    pub const HERE: Self = Self {
        tasks: crate::MAX_TASKS_IN_FLIGHT,
        timers: 4,
        answer: MAX_LARGE_ANSWER,
        address: MAX_TASK_URL_LEN,
        sites: true,
        sockets: MAX_SOCKETS,
        body: MAX_PIECED_BODY,
        sign_in: true,
        way: true,
        home: true,
    };

    /// What this runtime does for the application called `name`.
    #[must_use]
    pub fn for_app(name: &str) -> Self {
        Self {
            sign_in: name == kobo_protocol::WEB_BROWSER,
            ..Self::HERE
        }
    }

    /// The offers as the variable carries them.
    #[must_use]
    pub fn to_words(self) -> String {
        format!(
            "tasks={} timers={} answer={} address={} sites={} sockets={} body={} signin={} way={} home={}",
            self.tasks,
            self.timers,
            self.answer,
            self.address,
            u8::from(self.sites),
            self.sockets,
            self.body,
            u8::from(self.sign_in),
            u8::from(self.way),
            u8::from(self.home)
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
                "address" => offers.address = count.clamp(offers.address, Self::HERE.address),
                "sites" => offers.sites = value != 0,
                "sockets" => offers.sockets = count.min(Self::HERE.sockets),
                "body" => offers.body = value.min(Self::HERE.body),
                "signin" => offers.sign_in = value != 0,
                "way" => offers.way = value != 0,
                "home" => offers.home = value != 0,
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
    fn only_the_browser_is_offered_to_send_what_was_typed_for_a_site() {
        assert_eq!(Offers::for_app(kobo_protocol::WEB_BROWSER), Offers::HERE);
        let other = Offers::for_app("rss");
        assert!(!other.sign_in && other.sockets == 6);
        assert_eq!(Offers::from_words(&other.to_words()), other);
    }

    #[test]
    fn a_runtime_that_offers_nothing_does_what_every_runtime_does() {
        let plain = Offers::default();
        assert_eq!((plain.tasks, plain.timers, plain.address), (4, 0, 2048));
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
        let offers = Offers::from_words(
            "later=1 tasks=900 timers=900 answer=4000000000 address=99999 sites=1 \
             sockets=900 body=4000000000 signin=1 way=1 home=1",
        );
        assert_eq!(offers, Offers::HERE);
        assert_eq!(
            Offers::from_words("tasks=0 answer=1 timers=0 address=9"),
            Offers::default()
        );
        assert_eq!(Offers::from_words("tasks=6 later=1").tasks, 6);
    }
}
