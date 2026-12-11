//! Signing in with a username and password, as the other way in beside the
//! QR code.
//!
//! The password is typed on the runtime's own masked keyboard and saved by the
//! runtime as `username:password` under `grimmory-login`, bound to the typed
//! server. This app is told only that it was saved, never what it was, and the
//! login request names it as a Basic credential. So the password is never in
//! this app's memory, screens, store or logs, and there is nothing to wipe.
//! Once the server has answered, the saved copy is overwritten.

use crate::{api, service, App, Auth, Awaiting, Saving, SIGNED_OUT};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, Context, DeviceResult, Screen, ScreenBuilder, SecretTarget, TaskError,
    TaskOutcome,
};
use kobo_ui::FieldKind;

/// The steps of connecting: where, as whom, and the check that it worked.
const STEPS: [&str; 3] = ["Address", "Account", "Check"];
const USERNAME: &str = "login-username";
const PASSWORD: &str = "login-password";
const GO: &str = "login-go";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Stage {
    #[default]
    Closed,
    /// The two fields, and the way back to the QR code.
    Prompt,
    /// The runtime's field is up for the username.
    Username,
    /// The runtime's masked field is up for the password.
    Password,
    /// The login request is out.
    Sending,
}

#[derive(Default)]
pub(crate) struct Login {
    pub stage: Stage,
    entry: TextEntry,
    /// Not a secret: it is shown in its field.
    user: String,
    /// Why the last try did not go through, and whether it is about the
    /// username rather than the password.
    problem: Option<(bool, String)>,
    /// The runtime holds a password this app asked it to keep.
    saved: bool,
}

impl App {
    /// Opens the username and password fields. A QR code being waited for is
    /// let go of; cancelling asks for a fresh one.
    pub(crate) fn begin_password(&mut self) {
        if self.server.is_none() {
            return;
        }
        self.notice = None;
        self.auth = Auth::SignedOut;
        self.login = Login {
            stage: Stage::Prompt,
            ..Login::default()
        };
    }

    /// Replaces the password the runtime holds with one that opens nothing.
    fn scrub_password(&mut self, context: &mut Context) {
        if std::mem::take(&mut self.login.saved) {
            let server = self.server().to_owned();
            context
                .secrets()
                .set_server(api::LOGIN_SECRET, server, SIGNED_OUT);
        }
    }

    /// Back to the QR code.
    fn leave_password(&mut self, context: &mut Context) {
        self.cancel(context, |a| matches!(a, Awaiting::Login));
        self.scrub_password(context);
        self.begin_sign_in(context, None);
    }

    pub(crate) fn login_action(&mut self, context: &mut Context, action: ActionId) {
        match self.login.stage {
            Stage::Username | Stage::Password => {
                if action == ActionId::BACK {
                    self.login.entry.close();
                    self.login.stage = Stage::Prompt;
                } else if let Some(typing) = self.login.entry.handle(action) {
                    self.typed(context, typing);
                }
            }
            Stage::Sending => {
                if action == ActionId::BACK || action == action_id("cancel") {
                    self.cancel(context, |a| matches!(a, Awaiting::Login));
                    self.scrub_password(context);
                    self.auth = Auth::SignedOut;
                    self.login.stage = Stage::Prompt;
                }
            }
            Stage::Prompt => {
                if action == ActionId::BACK || action == action_id("qr") {
                    self.leave_password(context);
                } else if action == action_id(USERNAME) {
                    self.ask_username();
                } else if action == action_id(PASSWORD) || action == action_id(GO) {
                    if self.login.user.is_empty() {
                        self.ask_username();
                    } else {
                        self.ask_password();
                    }
                }
            }
            Stage::Closed => {}
        }
    }

    fn ask_username(&mut self) {
        self.login.problem = None;
        self.login.entry = TextEntry::new();
        self.login.entry.open_with(self.login.user.clone());
        self.login.stage = Stage::Username;
    }

    fn ask_password(&mut self) {
        self.login.problem = None;
        let target = SecretTarget {
            name: api::LOGIN_SECRET.into(),
            server: self.server.clone(),
            username: Some(self.login.user.clone()),
        };
        self.login.entry = TextEntry::new().saved_as(target);
        self.login.entry.open();
        self.login.stage = Stage::Password;
    }

    fn typed(&mut self, context: &mut Context, typing: Typing) {
        match typing {
            Typing::Submitted(text) if self.login.stage == Stage::Username => {
                if text.contains(':') || text.chars().any(char::is_control) {
                    self.login.problem = Some((
                        true,
                        "Enter a username without a colon or line break.".into(),
                    ));
                    self.login.stage = Stage::Prompt;
                } else {
                    self.login.user = text;
                    self.ask_password();
                }
            }
            Typing::Saved => {
                self.login.saved = true;
                self.send_login(context);
            }
            Typing::Refused(result) => {
                let message = if matches!(result, DeviceResult::Denied(_)) {
                    crate::POLICY_MISSING
                } else {
                    "This Kobo could not keep the password. Check its free space and try again."
                };
                self.login.problem = Some((false, message.into()));
                self.login.stage = Stage::Prompt;
            }
            // A password is never handed back, so a typed answer to the masked
            // field is not one this flow asked for. It is dropped unread.
            Typing::Cancelled | Typing::Submitted(_) => self.login.stage = Stage::Prompt,
            Typing::Changed => {}
        }
    }

    fn send_login(&mut self, context: &mut Context) {
        self.login.stage = Stage::Sending;
        self.auth = Auth::LoggingIn;
        let task = api::device_login(self.server());
        if !self.spawn(context, task, Awaiting::Login) {
            self.auth = Auth::SignedOut;
            self.login.stage = Stage::Prompt;
            self.scrub_password(context);
        }
    }

    /// The server's answer to the login. Approval is the QR approval: the
    /// token goes straight to the runtime and the reply bytes are zeroed.
    pub(crate) fn login_arrived(&mut self, context: &mut Context, mut outcome: TaskOutcome) {
        if self.login.stage != Stage::Sending {
            return;
        }
        let answer = match &mut outcome {
            TaskOutcome::Completed(bytes) => {
                let answer = api::parse_poll(bytes).ok();
                bytes.fill(0);
                answer
            }
            _ => None,
        };
        if let Some(api::Poll::Approved(token)) = answer {
            let server = self.server().to_owned();
            context
                .secrets()
                .set_server(api::SECRET, server, token.into_string());
            self.scrub_password(context);
            self.login = Login::default();
            self.auth = Auth::Saving(Saving::SignIn);
            return;
        }
        self.scrub_password(context);
        self.auth = Auth::SignedOut;
        self.login.stage = Stage::Prompt;
        self.login.problem = Some((
            false,
            match outcome {
                TaskOutcome::Failed(TaskError::Unauthorized) => {
                    "Wrong username or password.".into()
                }
                TaskOutcome::Failed(error) => {
                    format!(
                        "Could not sign in. {}",
                        service(self.server.as_deref()).explain(error).message
                    )
                }
                TaskOutcome::Cancelled => String::new(),
                TaskOutcome::Completed(_) => "Grimmory did not give a sign-in. Try again.".into(),
            },
        ));
    }

    pub(crate) fn login_screen(&self, context: &Context) -> Screen {
        let login = &self.login;
        match login.stage {
            Stage::Username | Stage::Password => {
                let (prompt, submit) = if login.stage == Stage::Username {
                    ("Username", "Next")
                } else {
                    ("Password", "Sign in")
                };
                ScreenBuilder::new("grimmory-login-entry")
                    .top_bar("Grimmory")
                    .owns_back(true)
                    .text_entry_with_hint(&login.entry, prompt, "", submit)
                    .build()
            }
            Stage::Sending => ScreenBuilder::new("grimmory-login-wait")
                .top_bar("Grimmory")
                .owns_back(true)
                .steps(2, 3, STEPS)
                .activity("Signing in…", None)
                .button("cancel", "Cancel")
                .build(),
            Stage::Prompt | Stage::Closed => crate::screens::fit(context, 1, |level| {
                let mut screen = ScreenBuilder::new("grimmory-login")
                    .top_bar("Grimmory")
                    .owns_back(true);
                if level == 0 {
                    screen = screen.steps(1, 3, STEPS);
                }
                let problem = |on_username: bool| {
                    login
                        .problem
                        .as_ref()
                        .filter(|(user, text)| *user == on_username && !text.is_empty())
                        .map(|(_, text)| text.clone())
                };
                screen = screen.field(USERNAME, login.user.clone(), "Username");
                if let Some(text) = problem(true) {
                    screen = screen.field_error(text);
                }
                screen = screen
                    .field(PASSWORD, "", "Password")
                    .field_kind(FieldKind::Secret);
                if let Some(text) = problem(false) {
                    screen = screen.field_error(text);
                }
                screen
                    .primary_button(GO, "Sign in")
                    .button("qr", "Use QR code")
                    .build()
            }),
        }
    }
}
