//! Signing in by approving the reader on a phone.
//!
//! Typing an account key on e-ink is the worst part of connecting a service,
//! and the owner has a phone in the other hand that is already signed in to
//! it. A service that speaks the OAuth device grant (RFC 8628) can be asked
//! for a short code, which the reader draws as a QR code. The owner scans it,
//! the service asks them on the phone whether this reader may read their
//! account, and the reader, which has been asking every few seconds, is
//! handed a key of its own. Nothing secret is typed or shown, and the owner
//! can take that one key back on the service without changing a password.
//!
//! The reader is introduced to the service each time (RFC 7591), so there is
//! no application identifier to ship and none to leak. A server that knows
//! nothing of this answers that with a refusal, which arrives as
//! [`PhoneEvent::Unsupported`]: the application then asks for a key in the
//! way it always has, with [`crate::credentials::CredentialSetup`].
//!
//! The application saves the key it is handed with
//! [`crate::Secrets::set_server`], and never keeps it.

use crate::failure::Service;
use crate::{
    action_id, ActionId, Chrome, Context, Screen, ScreenBuilder, Task, TaskError, TaskId,
    TaskOutcome,
};
use kobo_json::{ObjectBuilder, Value};
use kobo_protocol::SecretValue;
use std::fmt;
use std::time::Instant;

const AGAIN: &str = "approval.again";
const OTHER: &str = "approval.other";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// Every answer in this exchange is a short record.
const ANSWER_BYTES: u32 = 16 * 1024;
/// How long to leave between asking, where the service does not say.
const INTERVAL: u32 = 5;
/// The longest a code is waited on, whatever the service says it is good for.
const LONGEST: u32 = 30 * 60;
/// The longest the runtime sleeps in one go. A longer wait is taken in parts.
const ONE_SLEEP: u32 = 300;
/// What a service that says "slow down" wants added to every wait from then on.
const SLOWER: u32 = 5;

/// Where a service answers each part of the exchange, as paths on its server.
#[derive(Clone, Copy, Debug)]
pub struct Paths {
    /// Introduces the reader (RFC 7591).
    pub register: &'static str,
    /// Asks for a code.
    pub begin: &'static str,
    /// Trades an approved code for a key.
    pub token: &'static str,
}

/// What came of an interaction or an answer.
#[derive(Debug)]
pub enum PhoneEvent {
    /// The screen has changed and should be drawn again.
    Changed,
    /// The owner approved this reader, and this is its key.
    Approved(SecretValue),
    /// This server has no such sign-in. The flow has closed.
    Unsupported,
    /// The owner chose the other way to sign in. The flow has closed.
    Other,
    /// The owner went back. The flow has closed.
    Cancelled,
}

/// What the service handed out for the owner to approve.
struct Code {
    device: SecretValue,
    user: String,
    /// The page where the code is entered.
    page: String,
    /// The same page with the code already in it, where there is one.
    link: Option<String>,
    interval: u32,
    good_for: u32,
    /// When the code arrived. The time a slow question takes counts against
    /// the code as much as the pauses between them do.
    since: Instant,
}

enum State {
    Closed,
    Introducing(TaskId),
    Beginning {
        client: String,
        task: TaskId,
    },
    Waiting {
        client: String,
        code: Code,
        /// Seconds waited so far, counted in the pauses between asking.
        waited: u32,
        /// What is left of this wait once the sleep that is out has ended.
        rest: u32,
        /// The pause or the question that is out.
        task: TaskId,
        asking: bool,
    },
    Expired,
    /// The owner said no on the phone.
    Refused,
    Failed(TaskError),
}

/// A sign-in the owner approves on a phone.
pub struct PhoneSignIn {
    service: String,
    scope: &'static str,
    paths: Paths,
    /// What the other way to sign in is called, where the app has one.
    other: Option<String>,
    steps: Option<(u8, Vec<String>)>,
    server: String,
    state: State,
}

impl fmt::Debug for PhoneSignIn {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PhoneSignIn")
            .field("service", &self.service)
            .field("server", &self.server)
            .field("open", &self.is_open())
            .finish_non_exhaustive()
    }
}

impl PhoneSignIn {
    /// `service` is the name the owner knows it by, and `scope` is what the
    /// reader asks to be allowed, in the service's own words.
    #[must_use]
    pub fn new(service: impl Into<String>, scope: &'static str, paths: Paths) -> Self {
        Self {
            service: service.into(),
            scope,
            paths,
            other: None,
            steps: None,
            server: String::new(),
            state: State::Closed,
        }
    }

    /// Offers another way to sign in under the code, such as "Use an API
    /// token", for an owner without a phone to hand.
    #[must_use]
    pub fn with_other(mut self, label: impl Into<String>) -> Self {
        self.other = Some(label.into());
        self
    }

    /// Shows where this sign-in sits in a longer connect flow, as
    /// [`crate::credentials::CredentialSetup::with_steps`] does.
    #[must_use]
    pub fn with_steps<I, L>(mut self, current: u8, labels: I) -> Self
    where
        I: IntoIterator<Item = L>,
        L: Into<String>,
    {
        self.steps = Some((current, labels.into_iter().map(Into::into).collect()));
        self
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        !matches!(self.state, State::Closed)
    }

    /// Asks `server` for a code. The address is one the application has
    /// already accepted, with no slash at its end.
    pub fn open(&mut self, context: &mut Context, server: &str) {
        self.close(context);
        server.trim_end_matches('/').clone_into(&mut self.server);
        let body = ObjectBuilder::new()
            .set("client_name", format!("Cobalt {}", self.service))
            .set("client_uri", "https://github.com/BandarLabs/Cobalt")
            .set("software_id", "cobalt")
            .set("software_version", "1")
            .set("grant_types", Value::Array(vec![GRANT.into()]))
            // Nothing here can keep a secret, so none is asked for. Left out,
            // a server is to assume one will be sent with every question.
            .set("token_endpoint_auth_method", "none")
            .build()
            .to_json();
        self.state = self
            .post(context, self.paths.register, body, "application/json")
            .map_or(State::Failed(TaskError::TimedOut), State::Introducing);
    }

    /// Forgets the code and stops asking about it.
    pub fn close(&mut self, context: &mut Context) {
        if let Some(task) = self.task() {
            context.cancel(task);
        }
        self.state = State::Closed;
    }

    const fn task(&self) -> Option<TaskId> {
        match self.state {
            State::Introducing(task)
            | State::Beginning { task, .. }
            | State::Waiting { task, .. } => Some(task),
            State::Closed | State::Expired | State::Refused | State::Failed(_) => None,
        }
    }

    fn post(
        &self,
        context: &mut Context,
        path: &str,
        body: String,
        content_type: &str,
    ) -> Option<TaskId> {
        context.spawn(Task::Post {
            url: format!("{}{path}", self.server),
            body,
            content_type: content_type.into(),
            credential: None,
            headers: Vec::new(),
            max_bytes: ANSWER_BYTES,
        })
    }

    fn form(&self, context: &mut Context, path: &str, fields: &[(&str, &str)]) -> Option<TaskId> {
        let body = fields
            .iter()
            .map(|(name, value)| format!("{name}={}", escaped(value)))
            .collect::<Vec<_>>()
            .join("&");
        self.post(context, path, body, "application/x-www-form-urlencoded")
    }

    /// Takes the answer to one of this flow's own requests. `None` when the
    /// task belongs to something else.
    pub fn on_task(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> Option<PhoneEvent> {
        if self.task() != Some(task) {
            return None;
        }
        let answer = match outcome {
            TaskOutcome::Completed(bytes) => Ok(record(bytes)),
            TaskOutcome::Failed(error) => Err(*error),
            TaskOutcome::Cancelled => Err(TaskError::TimedOut),
        };
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Introducing(_) => {
                let client = match answer {
                    Ok(answer) => text(answer.as_ref(), "client_id", 512),
                    // A server without this sign-in has nothing at that
                    // address, or a page of its own that says no.
                    Err(TaskError::NotFound | TaskError::Unauthorized) => None,
                    Err(error) => {
                        self.state = State::Failed(error);
                        return Some(PhoneEvent::Changed);
                    }
                };
                let Some(client) = client else {
                    return Some(PhoneEvent::Unsupported);
                };
                let fields = [("client_id", client.as_str()), ("scope", self.scope)];
                self.state = self
                    .form(context, self.paths.begin, &fields)
                    .map_or(State::Failed(TaskError::TimedOut), |task| {
                        State::Beginning { client, task }
                    });
            }
            State::Beginning { client, .. } => match answer.map(|answer| code(answer.as_ref())) {
                Ok(Some(code)) => self.pause(context, client, code, 0, None),
                Ok(None) | Err(TaskError::NotFound | TaskError::Unauthorized) => {
                    return Some(PhoneEvent::Unsupported)
                }
                Err(error) => self.state = State::Failed(error),
            },
            State::Waiting {
                client,
                code,
                waited,
                rest,
                asking: false,
                ..
            } if rest > 0 => self.sleep(context, client, code, waited, rest),
            State::Waiting {
                client,
                code,
                waited,
                asking: false,
                ..
            } => {
                let fields = [
                    ("grant_type", GRANT),
                    ("client_id", client.as_str()),
                    ("device_code", code.device.as_str()),
                ];
                match self.form(context, self.paths.token, &fields) {
                    Some(task) => {
                        self.state = State::Waiting {
                            client,
                            code,
                            waited,
                            rest: 0,
                            task,
                            asking: true,
                        }
                    }
                    None => self.state = State::Failed(TaskError::TimedOut),
                }
            }
            State::Waiting {
                client,
                code,
                waited,
                ..
            } => {
                if let Some(key) = self.answered(context, client, code, waited, answer) {
                    return Some(PhoneEvent::Approved(key));
                }
            }
            state => self.state = state,
        }
        Some(PhoneEvent::Changed)
    }

    /// Acts on what the service said about the code: the key, or a reason to
    /// wait, or a reason to stop.
    fn answered(
        &mut self,
        context: &mut Context,
        client: String,
        mut code: Code,
        waited: u32,
        answer: Result<Option<Value>, TaskError>,
    ) -> Option<SecretValue> {
        match answer {
            Ok(answer) => {
                if let Some(key) = text(answer.as_ref(), "access_token", 4096) {
                    return Some(SecretValue::new(key));
                }
                match text(answer.as_ref(), "error", 64).as_deref() {
                    Some("access_denied") => self.state = State::Refused,
                    Some("expired_token" | "invalid_grant") => self.state = State::Expired,
                    None | Some("authorization_pending") => {
                        self.pause(context, client, code, waited, None);
                    }
                    Some("slow_down") => {
                        code.interval = code.interval.saturating_add(SLOWER);
                        self.pause(context, client, code, waited, None);
                    }
                    // Nothing asking again would change.
                    Some(_) => self.state = State::Failed(TaskError::Unauthorized),
                }
            }
            Err(TaskError::RateLimited(seconds)) => {
                self.pause(context, client, code, waited, Some(seconds));
            }
            // A runtime older than this flow turns "not yet" and "no" into one
            // refusal, so there both are waited out. A reader that dropped off
            // the Wi-Fi for a moment goes on.
            Err(
                TaskError::NotFound
                | TaskError::Unauthorized
                | TaskError::Offline
                | TaskError::Unreachable
                | TaskError::TimedOut,
            ) => self.pause(context, client, code, waited, None),
            Err(error) => self.state = State::Failed(error),
        }
        None
    }

    /// Waits before asking again, until the code is no longer good.
    fn pause(
        &mut self,
        context: &mut Context,
        client: String,
        code: Code,
        waited: u32,
        longer: Option<u32>,
    ) {
        let seconds = longer.map_or(code.interval, |longer| longer.max(code.interval));
        let spent = u32::try_from(code.since.elapsed().as_secs()).unwrap_or(u32::MAX);
        let waited = waited.max(spent).saturating_add(seconds);
        if waited > code.good_for {
            self.state = State::Expired;
        } else {
            self.sleep(context, client, code, waited, seconds);
        }
    }

    /// Sleeps as much of `seconds` as the runtime takes in one go.
    fn sleep(
        &mut self,
        context: &mut Context,
        client: String,
        code: Code,
        waited: u32,
        seconds: u32,
    ) {
        let now = seconds.min(ONE_SLEEP);
        self.state = context.spawn(Task::Sleep { seconds: now }).map_or(
            State::Failed(TaskError::TimedOut),
            |task| State::Waiting {
                client,
                code,
                waited,
                rest: seconds - now,
                task,
                asking: false,
            },
        );
    }

    /// Takes a tap on this flow's screen.
    pub fn on_action(&mut self, context: &mut Context, action: ActionId) -> Option<PhoneEvent> {
        if !self.is_open() {
            return None;
        }
        if action == ActionId::BACK {
            self.close(context);
            Some(PhoneEvent::Cancelled)
        } else if action == action_id(OTHER) && self.other.is_some() {
            self.close(context);
            Some(PhoneEvent::Other)
        } else if action == action_id(AGAIN) {
            let server = self.server.clone();
            self.open(context, &server);
            Some(PhoneEvent::Changed)
        } else {
            None
        }
    }

    /// The flow's screen. Draw it while [`Self::is_open`].
    #[must_use]
    pub fn screen(&self, context: &Context, title: &str) -> Screen {
        // Held sideways at large text the steps give way first, and then the
        // words for somebody who cannot scan, before the code does.
        let metrics = context.metrics();
        let fits = |screen: &Screen| {
            !screen
                .diagnostics(&metrics, &Chrome::measuring(true))
                .has_errors()
        };
        [(true, true), (false, true)]
            .into_iter()
            .map(|(steps, spelled)| self.drawn(title, steps, spelled))
            .find(fits)
            .unwrap_or_else(|| self.drawn(title, false, false))
    }

    fn drawn(&self, title: &str, steps: bool, spelled: bool) -> Screen {
        let mut screen = ScreenBuilder::new("phone-sign-in")
            .top_bar(title)
            .owns_back(true);
        if let Some((current, labels)) = self.steps.as_ref().filter(|_| steps) {
            screen = screen.steps(
                *current,
                u8::try_from(labels.len()).unwrap_or(u8::MAX),
                labels.iter().cloned(),
            );
        }
        screen = match &self.state {
            State::Closed | State::Introducing(_) | State::Beginning { .. } => {
                screen.activity(format!("Asking {} for a code", self.service), None)
            }
            State::Waiting { code, .. } => {
                let mut screen = screen.code(
                    code.link.as_deref().unwrap_or(&code.page),
                    format!("Scan with your phone and sign in to {}.", self.service),
                );
                if spelled || code.link.is_none() {
                    screen = screen
                        .secondary(format!("Or open {} and enter this code:", code.page))
                        .command(&code.user);
                }
                screen
            }
            State::Expired => screen
                .text("The code ran out before it was approved.")
                .button(AGAIN, "Get a new code"),
            State::Refused => screen
                .text("The phone turned this reader down.")
                .button(AGAIN, "Get a new code"),
            State::Failed(error) => {
                let problem = Service::new(&self.service).at(&self.server).explain(*error);
                screen.text(problem.message).button(AGAIN, "Try again")
            }
        };
        if let Some(other) = &self.other {
            screen = screen.bottom_action(OTHER, other);
        }
        screen.build()
    }
}

fn record(bytes: &[u8]) -> Option<Value> {
    kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()
}

/// A short line of text the service sent, or nothing.
fn text(answer: Option<&Value>, name: &str, most: usize) -> Option<String> {
    let value = answer?.get(name)?.as_str()?;
    (!value.is_empty() && value.len() <= most && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn code(answer: Option<&Value>) -> Option<Code> {
    let address = |name| {
        text(answer, name, crate::MAX_CODE_BYTES)
            .filter(|address| address.starts_with("https://") || address.starts_with("http://"))
    };
    let seconds = |name| {
        answer?
            .get(name)?
            .as_i64()
            .and_then(|seconds| u32::try_from(seconds).ok())
    };
    Some(Code {
        device: SecretValue::new(text(answer, "device_code", 2048)?),
        user: text(answer, "user_code", 32)?,
        page: address("verification_uri")?,
        link: address("verification_uri_complete"),
        interval: seconds("interval").unwrap_or(INTERVAL).max(INTERVAL),
        good_for: seconds("expires_in")?.min(LONGEST),
        since: Instant::now(),
    })
}

fn escaped(value: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;

    const SERVER: &str = "http://192.168.1.20:8000";

    fn flow() -> PhoneSignIn {
        PhoneSignIn::new(
            "Readeck",
            "bookmarks:read bookmarks:write",
            Paths {
                register: "/api/oauth/client",
                begin: "/api/oauth/device",
                token: "/api/oauth/token",
            },
        )
        .with_other("Use an API token")
    }

    /// The one task the flow has out, and where it goes.
    fn sent(context: &mut Context) -> (TaskId, Task) {
        let mut tasks: Vec<_> = context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Spawn { task, work } => Some((task, work)),
                _ => None,
            })
            .collect();
        assert_eq!(tasks.len(), 1, "{tasks:?}");
        tasks.remove(0)
    }

    /// Hands an outcome over the way the runtime does.
    fn deliver(
        flow: &mut PhoneSignIn,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> Option<PhoneEvent> {
        context.settle(task);
        flow.on_task(context, task, outcome)
    }

    fn answer(
        flow: &mut PhoneSignIn,
        context: &mut Context,
        task: TaskId,
        body: &str,
    ) -> PhoneEvent {
        let outcome = TaskOutcome::Completed(body.as_bytes().to_vec());
        deliver(flow, context, task, &outcome).expect("its own task")
    }

    /// Gets as far as the code being on the screen and the first pause.
    fn shown(good_for: u32) -> (PhoneSignIn, Context, TaskId) {
        let (mut flow, mut context) = (flow(), Context::default());
        flow.open(&mut context, SERVER);
        let (task, work) = sent(&mut context);
        let Task::Post {
            url,
            body,
            credential,
            ..
        } = work
        else {
            panic!("{work:?}")
        };
        assert_eq!(url, format!("{SERVER}/api/oauth/client"));
        assert!(body.contains("Cobalt Readeck") && body.contains(GRANT));
        assert!(body.contains(r#""token_endpoint_auth_method":"none""#));
        assert!(credential.is_none());
        answer(
            &mut flow,
            &mut context,
            task,
            r#"{"client_id":"urn:uuid:1"}"#,
        );
        let (task, work) = sent(&mut context);
        let Task::Post { url, body, .. } = work else {
            panic!("{work:?}")
        };
        assert_eq!(url, format!("{SERVER}/api/oauth/device"));
        assert_eq!(
            body,
            "client_id=urn%3Auuid%3A1&scope=bookmarks%3Aread%20bookmarks%3Awrite"
        );
        let code = format!(
            r#"{{"device_code":"private","user_code":"QWZRRVRK","verification_uri":"{SERVER}/device","verification_uri_complete":"{SERVER}/device?user_code=QWZRRVRK","expires_in":{good_for},"interval":5}}"#
        );
        answer(&mut flow, &mut context, task, &code);
        let (task, work) = sent(&mut context);
        assert!(matches!(work, Task::Sleep { seconds: 5 }), "{work:?}");
        (flow, context, task)
    }

    #[test]
    fn the_phone_gets_a_code_and_the_reader_gets_a_key_once_it_is_approved() {
        let (mut flow, mut context, pause) = shown(300);
        let drawn = format!("{:?}", flow.screen(&context, "Connect Readeck"));
        assert!(drawn.contains("/device?user_code=QWZRRVRK"));
        assert!(drawn.contains("Use an API token"));
        assert!(!drawn.contains("private"), "only the service sees that one");

        deliver(
            &mut flow,
            &mut context,
            pause,
            &TaskOutcome::Completed(vec![]),
        );
        let (asked, work) = sent(&mut context);
        let Task::Post { url, body, .. } = work else {
            panic!("{work:?}")
        };
        assert_eq!(url, format!("{SERVER}/api/oauth/token"));
        assert!(body.ends_with("&client_id=urn%3Auuid%3A1&device_code=private"));

        // Not approved yet, which a server says with a refusal.
        deliver(
            &mut flow,
            &mut context,
            asked,
            &TaskOutcome::Failed(TaskError::NotFound),
        );
        let (pause, _) = sent(&mut context);
        deliver(
            &mut flow,
            &mut context,
            pause,
            &TaskOutcome::Completed(vec![]),
        );
        let (asked, _) = sent(&mut context);
        let event = answer(
            &mut flow,
            &mut context,
            asked,
            r#"{"access_token":"a-key"}"#,
        );
        assert!(matches!(&event, PhoneEvent::Approved(key) if key.as_str() == "a-key"));
        assert!(
            !format!("{event:?}{flow:?}").contains("a-key"),
            "never logged"
        );
        assert!(!flow.is_open());
    }

    #[test]
    fn a_code_nobody_approves_runs_out_and_another_can_be_asked_for() {
        let (mut flow, mut context, mut pause) = shown(10);
        deliver(
            &mut flow,
            &mut context,
            pause,
            &TaskOutcome::Completed(vec![]),
        );
        let (asked, _) = sent(&mut context);
        // Dropping off the Wi-Fi for a moment does not lose the code.
        deliver(
            &mut flow,
            &mut context,
            asked,
            &TaskOutcome::Failed(TaskError::Offline),
        );
        (pause, _) = sent(&mut context);
        deliver(
            &mut flow,
            &mut context,
            pause,
            &TaskOutcome::Completed(vec![]),
        );
        let (asked, _) = sent(&mut context);
        deliver(
            &mut flow,
            &mut context,
            asked,
            &TaskOutcome::Failed(TaskError::NotFound),
        );
        assert!(format!("{:?}", flow.screen(&context, "Readeck")).contains("Get a new code"));
        flow.on_action(&mut context, action_id(AGAIN));
        let (_, work) = sent(&mut context);
        assert!(matches!(work, Task::Post { url, .. } if url.ends_with("/client")));
    }

    /// Ends the pause that is out and answers the question after it.
    fn asked(flow: &mut PhoneSignIn, context: &mut Context, pause: TaskId, outcome: &TaskOutcome) {
        deliver(flow, context, pause, &TaskOutcome::Completed(vec![]));
        let (question, work) = sent(context);
        assert!(matches!(work, Task::Post { .. }), "{work:?}");
        deliver(flow, context, question, outcome);
    }

    fn said(error: &str) -> TaskOutcome {
        TaskOutcome::Completed(format!(r#"{{"error":"{error}"}}"#).into_bytes())
    }

    #[test]
    fn what_the_service_says_about_the_code_is_acted_on() {
        for (error, words) in [
            ("access_denied", "turned this reader down"),
            ("expired_token", "ran out"),
            ("invalid_client", "Try again"),
        ] {
            let (mut flow, mut context, pause) = shown(300);
            asked(&mut flow, &mut context, pause, &said(error));
            assert!(
                context.take_commands().is_empty(),
                "{error} was asked again"
            );
            let drawn = format!("{:?}", flow.screen(&context, "Readeck"));
            assert!(drawn.contains(words), "{error}: {drawn}");
        }
        let (mut flow, mut context, pause) = shown(300);
        asked(
            &mut flow,
            &mut context,
            pause,
            &said("authorization_pending"),
        );
        let (pause, work) = sent(&mut context);
        assert!(matches!(work, Task::Sleep { seconds: 5 }), "{work:?}");
        // Once told to slow down, every wait after it is longer too.
        asked(&mut flow, &mut context, pause, &said("slow_down"));
        let (pause, work) = sent(&mut context);
        assert!(matches!(work, Task::Sleep { seconds: 10 }), "{work:?}");
        asked(
            &mut flow,
            &mut context,
            pause,
            &said("authorization_pending"),
        );
        let (_, work) = sent(&mut context);
        assert!(matches!(work, Task::Sleep { seconds: 10 }), "{work:?}");
    }

    #[test]
    fn a_wait_longer_than_one_sleep_is_waited_out_in_full() {
        let (mut flow, mut context, pause) = shown(1800);
        let limited = TaskOutcome::Failed(TaskError::RateLimited(700));
        asked(&mut flow, &mut context, pause, &limited);
        for expected in [300, 300, 100] {
            let (pause, work) = sent(&mut context);
            assert!(
                matches!(work, Task::Sleep { seconds } if seconds == expected),
                "{work:?}"
            );
            deliver(
                &mut flow,
                &mut context,
                pause,
                &TaskOutcome::Completed(vec![]),
            );
        }
        let (_, work) = sent(&mut context);
        assert!(matches!(work, Task::Post { .. }), "{work:?}");
    }

    #[test]
    fn the_time_a_question_takes_counts_against_the_code() {
        let (mut flow, mut context, pause) = shown(20);
        deliver(
            &mut flow,
            &mut context,
            pause,
            &TaskOutcome::Completed(vec![]),
        );
        let (question, _) = sent(&mut context);
        let State::Waiting { code, .. } = &mut flow.state else {
            panic!("{flow:?}")
        };
        code.since = Instant::now()
            .checked_sub(std::time::Duration::from_secs(30))
            .expect("the clock has run for longer");
        deliver(
            &mut flow,
            &mut context,
            question,
            &TaskOutcome::Failed(TaskError::TimedOut),
        );
        assert!(context.take_commands().is_empty());
        assert!(format!("{:?}", flow.screen(&context, "Readeck")).contains("Get a new code"));
    }

    #[test]
    fn a_server_without_this_sign_in_leaves_the_app_to_ask_for_a_key() {
        for refusal in [
            TaskOutcome::Failed(TaskError::NotFound),
            TaskOutcome::Completed(b"<!doctype html>".to_vec()),
        ] {
            let (mut flow, mut context) = (flow(), Context::default());
            flow.open(&mut context, SERVER);
            let (task, _) = sent(&mut context);
            let event = deliver(&mut flow, &mut context, task, &refusal);
            assert!(matches!(event, Some(PhoneEvent::Unsupported)));
            assert!(!flow.is_open());
        }
        // One that did not answer is worth another try instead.
        let (mut flow, mut context) = (flow(), Context::default());
        flow.open(&mut context, SERVER);
        let (task, _) = sent(&mut context);
        deliver(
            &mut flow,
            &mut context,
            task,
            &TaskOutcome::Failed(TaskError::Unreachable),
        );
        assert!(format!("{:?}", flow.screen(&context, "Readeck")).contains("Try again"));
    }

    #[test]
    fn leaving_stops_the_asking() {
        for (action, other) in [(ActionId::BACK, false), (action_id(OTHER), true)] {
            let (mut flow, mut context, pause) = shown(300);
            let event = flow.on_action(&mut context, action);
            assert_eq!(matches!(event, Some(PhoneEvent::Other)), other);
            assert!(context
                .take_commands()
                .iter()
                .any(|command| matches!(command, Command::Cancel(task) if *task == pause)));
            assert!(deliver(&mut flow, &mut context, pause, &TaskOutcome::Cancelled).is_none());
        }
    }
}
