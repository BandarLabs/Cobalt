//! Signing in: the server's address, the QR code, and the token's way to the
//! runtime.

use crate::{
    api::{self, Poll},
    service, App, Auth, Awaiting, Confirm, Saving, Tab, Waiting, MAX_POLL_FAILURES, POLICY_MISSING,
    SERVER, SESSION, SIGNED_OUT,
};
use kobo_sdk::{action_id, ActionId, BannerLevel, Context, DenyReason, DeviceResult, TaskOutcome};

impl App {
    /// Decides what to show once the runtime and the store have all answered.
    pub(crate) fn decide(&mut self, context: &mut Context) {
        let (Some(key), Some(out), true) =
            (self.key_present, self.signed_out_flag, self.server_known)
        else {
            return;
        };
        if !matches!(self.auth, Auth::Checking) {
            return;
        }
        if self.server.is_none() {
            self.auth = Auth::SignedOut;
            self.ask_for_server("");
        } else if key && !out {
            self.auth = Auth::SignedIn;
            self.enter(context);
        } else {
            self.begin_sign_in(context, None);
        }
    }

    /// Opens the field the server's address is typed into.
    pub(crate) fn ask_for_server(&mut self, note: &str) {
        self.entering = true;
        note.clone_into(&mut self.address_note);
        self.address
            .open_with(self.server.clone().unwrap_or_else(|| "https://".into()));
    }

    /// The owner typed an address. A good one is kept and a code asked for; a
    /// bad one comes back to be mended, with the reason under it.
    pub(crate) fn server_typed(&mut self, context: &mut Context, text: &str) {
        let Some(server) = api::normalize(text).filter(|server| !api::is_ip_literal(server)) else {
            self.address.open_with(text);
            let hint = if api::normalize(text).is_some() {
                "Use the server's hostname: https certificates for bare IP addresses are not accepted."
            } else {
                "Use the address you open Grimmory at, starting with https://. It cannot hold a username, password or question mark."
            };
            hint.clone_into(&mut self.address_note);
            return;
        };
        self.entering = false;
        self.address_note.clear();
        context.store().save(SERVER, server.clone().into_bytes());
        self.server = Some(server);
        self.begin_sign_in(context, None);
    }

    pub(crate) fn cancel_sign_in(&mut self, context: &mut Context) {
        self.cancel(context, |a| {
            matches!(
                a,
                Awaiting::Start | Awaiting::Nap | Awaiting::Poll | Awaiting::Login
            )
        });
    }

    pub(crate) fn begin_sign_in(
        &mut self,
        context: &mut Context,
        note: Option<(BannerLevel, String)>,
    ) {
        self.cancel_sign_in(context);
        self.login = crate::login::Login::default();
        self.notice = note;
        let Some(server) = self.server.clone() else {
            self.auth = Auth::SignedOut;
            self.ask_for_server("");
            return;
        };
        self.auth = Auth::Starting;
        if !self.spawn(context, api::device_code(&server), Awaiting::Start) {
            self.auth = Auth::SignedOut;
        }
    }

    fn signed_out(&mut self, note: &str, level: BannerLevel) {
        self.notice = Some((level, note.into()));
        self.auth = Auth::SignedOut;
    }

    pub(crate) fn started(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(bytes) => match api::parse_device_code(bytes, self.server()) {
                Ok(pairing) => {
                    let polls_left = pairing.expires_in / pairing.interval + 1;
                    self.auth = Auth::Waiting(Waiting {
                        pairing,
                        polls_left,
                        failures: 0,
                    });
                    self.wait_then_poll(context);
                }
                Err(error) => self.signed_out(error.message(), BannerLevel::Error),
            },
            TaskOutcome::Failed(error) => {
                let problem = service(self.server.as_deref()).explain(*error);
                self.signed_out(
                    &format!("Could not get a sign-in code. {}", problem.message),
                    problem.level(),
                );
            }
            TaskOutcome::Cancelled => self.auth = Auth::SignedOut,
        }
    }

    fn wait_then_poll(&mut self, context: &mut Context) {
        let Auth::Waiting(waiting) = &self.auth else {
            return;
        };
        let seconds = waiting.pairing.interval;
        self.spawn(context, kobo_sdk::Task::Sleep { seconds }, Awaiting::Nap);
    }

    pub(crate) fn napped(&mut self, context: &mut Context, outcome: &TaskOutcome) {
        let Auth::Waiting(waiting) = &self.auth else {
            return;
        };
        if matches!(outcome, TaskOutcome::Cancelled) {
            return;
        }
        let task = api::device_token(self.server(), &waiting.pairing.device_code);
        self.spawn(context, task, Awaiting::Poll);
    }

    pub(crate) fn polled(&mut self, context: &mut Context, mut outcome: TaskOutcome) {
        let Auth::Waiting(waiting) = &mut self.auth else {
            return;
        };
        let answer = match &mut outcome {
            TaskOutcome::Completed(bytes) => {
                let answer = api::parse_poll(bytes).ok();
                // The reply may carry the token: do not leave it lying in memory.
                bytes.fill(0);
                answer
            }
            TaskOutcome::Failed(_) => None,
            TaskOutcome::Cancelled => return,
        };
        let outcome = &outcome;
        match answer {
            Some(Poll::Approved(token)) => {
                // Straight to the runtime, bound to the server it came from,
                // and out of this app's hands.
                let server = self.server().to_owned();
                context
                    .secrets()
                    .set_server(api::SECRET, server, token.into_string());
                self.auth = Auth::Saving(Saving::SignIn);
            }
            Some(Poll::Denied) => self.signed_out(
                "The sign-in was declined on your phone. Show a new code to try again.",
                BannerLevel::Attention,
            ),
            Some(Poll::Expired) => self.signed_out(
                "That code expired. Show a new code to try again.",
                BannerLevel::Attention,
            ),
            Some(Poll::Pending) | None => {
                waiting.failures = if answer.is_some() {
                    0
                } else {
                    waiting.failures + 1
                };
                waiting.polls_left = waiting.polls_left.saturating_sub(1);
                if waiting.polls_left == 0 {
                    self.signed_out(
                        "That code expired. Show a new code to try again.",
                        BannerLevel::Attention,
                    );
                } else if waiting.failures >= MAX_POLL_FAILURES {
                    let message = match outcome {
                        TaskOutcome::Failed(error) => {
                            service(self.server.as_deref()).explain(*error).message
                        }
                        _ => "Grimmory did not answer.".into(),
                    };
                    self.signed_out(
                        &format!("The sign-in stopped. {message}"),
                        BannerLevel::Attention,
                    );
                } else {
                    self.wait_then_poll(context);
                }
            }
        }
    }

    /// The runtime's answer to saving or replacing the token.
    pub(crate) fn saved_key(
        &mut self,
        context: &mut Context,
        saving: Saving,
        result: &DeviceResult,
    ) {
        match (saving, result) {
            (Saving::SignIn, DeviceResult::Done) => {
                context.store().forget(SESSION);
                self.signed_out_flag = Some(false);
                self.key_present = Some(true);
                self.notice = None;
                self.tab = Tab::Library;
                self.view = None;
                self.guest = false;
                self.auth = Auth::SignedIn;
                self.enter(context);
            }
            (Saving::SignIn, DeviceResult::Denied(_)) => {
                self.signed_out(POLICY_MISSING, BannerLevel::Error);
            }
            (Saving::SignIn, _) => self.signed_out(
                "The sign-in could not be saved on this Kobo. Show a new code to try again.",
                BannerLevel::Error,
            ),
            (Saving::SignOut, result) => {
                let note = if matches!(result, DeviceResult::Done) {
                    "You are signed out of Grimmory on this Kobo."
                } else {
                    "Signed out here, but the old sign-in could not be replaced. Sign in again to be sure."
                };
                self.signed_out(note, BannerLevel::Info);
            }
        }
    }

    pub(crate) fn on_key_check(&mut self, context: &mut Context, result: &DeviceResult) {
        match result {
            DeviceResult::Secrets { present } => {
                self.key_present = Some(present.iter().any(|name| name == api::SECRET));
                self.decide(context);
            }
            DeviceResult::Denied(DenyReason::PolicyRejected | DenyReason::NotDeclared) => {
                self.auth = Auth::SignedOut;
                self.notice = Some((BannerLevel::Error, POLICY_MISSING.into()));
            }
            _ => {
                self.key_present = Some(false);
                self.decide(context);
            }
        }
    }

    /// The server no longer accepts the token, so it is as good as gone.
    pub(crate) fn sign_in_lost(&mut self, context: &mut Context) {
        // Two answers can arrive refused together; the second finds the code
        // already on screen and must not replace it.
        if !self.signed_in() {
            return;
        }
        self.forget_account(context, false);
        context.store().save(SESSION, b"out".to_vec());
        self.signed_out_flag = Some(true);
        self.begin_sign_in(
            context,
            Some((
                BannerLevel::Attention,
                "Grimmory no longer accepts this sign-in. Scan the code to sign in again.".into(),
            )),
        );
    }

    /// Lets go of everything fetched for this account. What is downloaded stays
    /// unless the server is being changed, because its ids mean nothing on
    /// another one.
    pub(crate) fn forget_account(&mut self, context: &mut Context, new_server: bool) {
        self.cancel(context, |_| true);
        self.offline.cancel(context);
        self.leave_reading_for_good(context);
        self.thumbs.clear(context);
        if self.server.is_some() {
            context.store().forget(kobo_sdk::cache_key(self.list_key()));
            for section in [
                crate::settings::Section::Reading,
                crate::settings::Section::Recent,
            ] {
                context
                    .store()
                    .forget(kobo_sdk::cache_key(self.home_key(section)));
            }
        }
        self.later.clear();
        self.lists = crate::HomeLists::default();
        self.listing = crate::Listing::default();
        self.libraries.clear();
        self.shelves.clear();
        self.shelves_loaded = false;
        self.shelf = crate::OpenShelf::default();
        self.library_id = None;
        self.query = None;
        self.book = None;
        self.user.clear();
        self.menu = None;
        self.status_menu = false;
        self.confirm = None;
        self.view = None;
        self.page = 0;
        self.tab = Tab::Library;
        self.unreachable = false;
        self.pending.clear(context);
        if new_server {
            self.offline.clear_all(context);
        }
    }

    fn leave_reading_for_good(&mut self, context: &mut Context) {
        if self.offline.is_open() {
            self.offline.close_quietly(context);
        }
        self.reading_from = None;
    }

    pub(crate) fn sign_out(&mut self, context: &mut Context) {
        self.forget_account(context, false);
        context.store().save(SESSION, b"out".to_vec());
        self.signed_out_flag = Some(true);
        self.notice = None;
        // The runtime has no call to delete a token, so it is replaced by one
        // that opens nothing. Revoking the real one is done in Grimmory.
        let server = self.server().to_owned();
        context
            .secrets()
            .set_server(api::SECRET, server, SIGNED_OUT);
        self.auth = Auth::Saving(Saving::SignOut);
    }

    /// Forgets the server too, and asks for another.
    pub(crate) fn change_server(&mut self, context: &mut Context) {
        self.forget_account(context, true);
        context.store().save(SESSION, b"out".to_vec());
        context.store().forget(SERVER);
        self.signed_out_flag = Some(true);
        self.server = None;
        self.notice = None;
        self.auth = Auth::SignedOut;
        self.ask_for_server("");
    }

    /// A tap while nobody is signed in.
    pub(crate) fn signed_out_action(&mut self, context: &mut Context, action: ActionId) {
        if self.guest {
            self.guest_action(context, action);
            return;
        }
        if action == action_id("sign-in") {
            self.begin_sign_in(context, None);
        } else if action == action_id("password") {
            self.cancel_sign_in(context);
            self.begin_password();
        } else if action == action_id("server") {
            self.ask_for_server("");
        } else if action == action_id("guest") {
            self.guest = true;
            self.page = 0;
            self.notice = None;
        }
    }

    /// Taps on the downloaded books while signed out.
    fn guest_action(&mut self, context: &mut Context, action: ActionId) {
        if self.confirm.is_some() {
            self.confirm_action(context, action);
        } else if self.offline.is_open() {
            self.reading_action(context, action);
        } else if action == ActionId::BACK {
            if self.menu.take().is_none() {
                self.guest = false;
                self.notice = None;
            }
        } else {
            self.downloaded_action(context, action);
        }
    }

    /// Runs when the account is ready to be used.
    pub(crate) fn enter(&mut self, context: &mut Context) {
        self.flush_changes(context);
        self.sync(context);
    }

    /// The answer to the confirmation on screen.
    pub(crate) fn confirm_action(&mut self, context: &mut Context, action: ActionId) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        if action != action_id("confirm-yes") {
            return;
        }
        match confirm {
            Confirm::SignOut => self.sign_out(context),
            Confirm::ChangeServer => self.change_server(context),
            Confirm::Remove(id) => {
                self.menu = None;
                if !self.offline.remove(context, id) {
                    self.notice = Some((
                        BannerLevel::Attention,
                        "That book could not be removed right now. Try again in a moment.".into(),
                    ));
                }
            }
            Confirm::Reset(id) => self.reset_progress(context, id),
            Confirm::GetDictionary(code) => self.install_dictionary(context, code),
            Confirm::RemoveDictionary(file) => {
                context.device().remove_dictionary(file);
            }
        }
    }
}
