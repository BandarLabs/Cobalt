//! Pairing by hand, for a computer that could not reach this reader to do it.
//!
//! `kobo sidekick init` pairs a reader by itself when it finds one. When it
//! does not, it prints an address and a code, and these are the two steps
//! that take them.

use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{action_id, ActionId, BannerLevel, Screen, ScreenBuilder};

/// The port the helper listens on for readers, filled in when only the
/// computer was named.
const PORT: u16 = 9331;

const ENTER_ADDRESS: &str = "enter-address";
const ENTER_CODE: &str = "enter-code";

const NOT_AN_ADDRESS: &str =
    "That is not an address. Enter the one kobo sidekick init printed, like 192.168.1.20.";
const NOT_A_CODE: &str =
    "A pairing code is six letters and digits. Enter the one kobo sidekick init printed.";

#[derive(Default)]
pub struct Pairing {
    /// The address, once it has been given.
    address: Option<String>,
    /// The one in use, offered to be changed. The usual repair is a new code
    /// for the same computer.
    known: String,
    entry: TextEntry,
    refused: Option<&'static str>,
}

/// What came of a tap on one of the steps.
#[derive(Debug, Eq, PartialEq)]
pub enum Said {
    Nothing,
    /// Something on the step changed.
    Changed,
    /// Back, from the first step.
    Left,
    Paired {
        address: String,
        code: String,
    },
}

impl Pairing {
    pub fn again(known: &str) -> Self {
        Self {
            known: known.to_owned(),
            ..Self::default()
        }
    }

    /// Whether these steps were opened over a pairing that is still there.
    pub fn is_again(&self) -> bool {
        !self.known.is_empty()
    }

    pub fn act(&mut self, action: ActionId) -> Said {
        if let Some(typing) = self.entry.handle(action) {
            return match typing {
                Typing::Submitted(text) => self.take(&text),
                _ => Said::Changed,
            };
        }
        if action == action_id(ENTER_ADDRESS) {
            self.entry = TextEntry::new().address();
            self.entry.open_with(self.known.clone());
            return Said::Changed;
        }
        if action == action_id(ENTER_CODE) {
            self.entry = TextEntry::new();
            self.entry.open();
            return Said::Changed;
        }
        if action == ActionId::BACK {
            self.refused = None;
            return if self.address.take().is_some() {
                Said::Changed
            } else {
                Said::Left
            };
        }
        Said::Nothing
    }

    /// A refused one stays on its own step with the reason above it, instead
    /// of being saved and failing later as a computer that does not answer.
    fn take(&mut self, typed: &str) -> Said {
        self.refused = None;
        match &self.address {
            None => {
                self.address = kobo_dial::typed_address(typed, PORT);
                if self.address.is_none() {
                    self.refused = Some(NOT_AN_ADDRESS);
                }
                Said::Changed
            }
            Some(address) => {
                if let Some(code) = kobo_dial::typed_code(typed) {
                    return Said::Paired {
                        address: address.clone(),
                        code,
                    };
                }
                self.refused = Some(NOT_A_CODE);
                Said::Changed
            }
        }
    }

    pub fn screen(&self) -> Screen {
        let is_code = self.address.is_some();
        // The reader's keyboard covers the step while somebody types, so
        // where the answer comes from is said in the field's own hint.
        if self.entry.is_open() {
            let (name, hint, done) = if is_code {
                (
                    "Pairing code",
                    "The six letters and digits kobo sidekick init printed.",
                    "Pair",
                )
            } else {
                (
                    "Computer address",
                    "The address kobo sidekick init printed, like 192.168.1.20.",
                    "Next",
                )
            };
            return ScreenBuilder::new("mirror-typing")
                .text_entry_with_hint(&self.entry, name, hint, done)
                .build();
        }
        let mut screen = ScreenBuilder::new("mirror-pairing")
            .top_bar("Mirror")
            .owns_back(is_code || self.is_again())
            .heading(if is_code {
                "Now the pairing code"
            } else {
                "Pair with your computer"
            });
        if let Some(refused) = self.refused {
            screen = screen.banner(BannerLevel::Error, refused);
        }
        if is_code {
            return screen
                .text("The six characters kobo sidekick init printed beside the address.")
                .primary_button(ENTER_CODE, "Enter the code")
                .build();
        }
        screen
            .text("On your computer, run this.")
            .command("kobo sidekick init")
            .secondary("If it cannot reach this reader, enter the address and code it prints.")
            .primary_button(ENTER_ADDRESS, "Enter the address")
            .build()
    }
}
