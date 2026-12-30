//! The two listeners, and the four routes between them.
//!
//! Loopback, plaintext, for the hooks: `POST /ask` blocks until the person
//! decides or patience runs out. LAN, TLS, for the reader: `GET /pending`
//! long-polls for a question, `POST /answer` delivers the tap, and both
//! demand the pairing code so a stranger on the network can watch nothing
//! and answer for nobody.
//!
//! Every connection is one request on one thread. The traffic is a person
//! pressing buttons; there is nothing here worth an event loop.

use crate::board::{Ask, Asking, Board, Choice, Decision};
use crate::deck::Deck;
use crate::http::{read_request, read_request_within, respond_json, Request, MAX_REQUEST};
use crate::mirror::{self, Mirror};
use crate::state;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The longest `/pending` will hold the line. The runtime allows a request
/// three minutes; staying well inside means the reader's poll always ends
/// with an answer rather than a timeout it has to explain.
const LONGEST_POLL: Duration = Duration::from_secs(25);

/// The most connections each listener serves at once. Admission is decided
/// before a thread is spawned and before any TLS work, so a flood of
/// connections -- paired or not -- costs the flooder a handshake apiece and
/// this process a bounded number of threads. Hooks legitimately sit in
/// `/ask` for minutes each, so they get the deeper bench.
const MOST_HOOKS: usize = 64;
const MOST_READERS: usize = 16;

/// How long a connection gets to deliver its request. A request here is a
/// few hundred bytes from the same machine or the same room; a sender that
/// needs longer than this is not one worth holding a thread for.
const READ_PATIENCE: Duration = Duration::from_secs(10);

/// How long a response write may sit unaccepted before the thread is taken
/// back.
const WRITE_PATIENCE: Duration = Duration::from_secs(30);

/// How long since the reader was last in touch before it counts as gone.
///
/// Sidekick asks every few seconds while it is open and naps ten seconds
/// after a failed request, so a minute of silence is a reader that is
/// closed, asleep or out of range. A question asked then goes straight back
/// to the terminal instead of holding the agent for five minutes.
const READER_FRESH: Duration = Duration::from_secs(60);

/// Loads the identity and serves until killed.
///
/// # Errors
///
/// Fails at startup for a missing identity or an unbindable port; after
/// that, individual connections fail individually.
pub fn run() -> Result<(), String> {
    run_mode(false)
}

pub fn sample() -> Result<(), String> {
    run_mode(true)
}

fn sample_question() -> Asking {
    Asking::new(
        "Sidekick sample",
        "Connection check",
        "Choose Received to confirm that this sample reached your reader.",
    )
    .offering(vec![Choice {
        label: "Received".to_owned(),
        description: "Send a confirmation to the computer.".to_owned(),
    }])
    .multiple_choice(false)
}

fn run_mode(sample: bool) -> Result<(), String> {
    let identity = state::load()?;
    let directory = state::state_directory()?;
    let home = kobo_abi::home_directory().ok_or("no HOME in the environment")?;
    let tls = kobo_net::serve::TlsServer::from_pem(&identity.certificate, &identity.key)?;
    let board = Arc::new(Board::new());
    let deck = (!sample).then(|| Deck::new(directory.join("deck.toml"), home));
    let (hook_port, reader_port) = state::ports();
    let hooks = if sample {
        None
    } else {
        Some(
            TcpListener::bind(("127.0.0.1", hook_port))
                .map_err(|error| format!("bind 127.0.0.1:{hook_port}: {error}"))?,
        )
    };
    let reader = TcpListener::bind((READER_ADDRESS, reader_port))
        .map_err(|error| format!("bind {READER_ADDRESS}:{reader_port}: {error}"))?;
    if sample {
        println!("Sidekick sample is ready. Open Sidekick on your reader and choose Received.\nNo agent integration is required. This sample cannot run commands.\nPress Ctrl-C to stop.");
        ask_sample(Arc::clone(&board));
    } else {
        println!("sidekick: hooks on 127.0.0.1:{hook_port}, reader on 0.0.0.0:{reader_port} (TLS)");
    }
    let pairing = Arc::new(identity.pairing);
    let shown = Arc::new(Mirror::new());
    if let Some(hooks) = hooks {
        let (board, mirror) = (Arc::clone(&board), Arc::clone(&shown));
        let pairing = Arc::clone(&pairing);
        std::thread::spawn(move || listen_here(&hooks, &board, &mirror, &pairing));
    }
    let tls = Arc::new(tls);
    let crowd = Crowd::new(MOST_READERS);
    for stream in reader.incoming().flatten() {
        let Some(seat) = crowd.admit() else { continue };
        let board = Arc::clone(&board);
        let deck = deck.clone();
        let pairing = Arc::clone(&pairing);
        let mirror = Arc::clone(&shown);
        let tls = Arc::clone(&tls);
        std::thread::spawn(move || {
            let _seat = seat;
            let _ = stream.set_read_timeout(Some(READ_PATIENCE));
            let _ = stream.set_write_timeout(Some(WRITE_PATIENCE));
            let peer = stream.peer_addr().ok().map(|address| address.ip());
            if let Ok(mut stream) = tls.accept(stream) {
                if let Ok(request) = read_request(&mut stream) {
                    if !sample && request.path() == "/browser/live" {
                        crate::browser::live::route(&request, &mut stream);
                        return;
                    }
                    if !sample && request.path() == "/browser/render" {
                        crate::browser::route(&request, &mut stream);
                        return;
                    }
                    if !sample && request.path() == "/browser/export" {
                        crate::browser::export::route(&request, &mut stream);
                        return;
                    }
                    // Not in the sample, which promises the reader nothing
                    // but its own question.
                    if !sample && request.path().starts_with("/mirror") {
                        mirror::reader_route(&mirror, &pairing, peer, &request, &mut stream);
                        return;
                    }
                    if let (Some(peer), "/articles/sync") = (peer, request.path()) {
                        articles_route_with(
                            &pairing,
                            peer,
                            &request,
                            &mut stream,
                            articles_answer(sample),
                        );
                        return;
                    }
                    reader_route_inner(&board, deck.as_ref(), &pairing, &request, &mut stream);
                }
            }
        });
    }
    Ok(())
}

/// Where the reader's listener is bound: every IPv4 interface, so a reader
/// reaches it on the home network and, while Tailscale is on at both ends,
/// at this computer's tailnet name or address from anywhere. Nothing past
/// the TLS handshake is served to a reader that has not paired, so the
/// tailnet is treated no differently from the home network.
const READER_ADDRESS: std::net::Ipv4Addr = std::net::Ipv4Addr::UNSPECIFIED;

/// Puts the sample's question up and says when it is answered.
fn ask_sample(board: Arc<Board>) {
    std::thread::spawn(move || {
        let answer = board.submit(sample_question(), state::ASK_PATIENCE);
        if answer == Decision::Chose(vec!["Received".to_owned()]) {
            println!(
                "Received on your reader. The connection check is complete. Press Ctrl-C to stop."
            );
        } else {
            println!("No confirmation received. Run the sample again when your reader is ready. Press Ctrl-C to stop.");
        }
    });
}

/// Answers the programs on this computer: agents' hooks with a question, and
/// whatever is showing the reader a page.
fn listen_here(
    hooks: &TcpListener,
    board: &Arc<Board>,
    mirror: &Arc<Mirror>,
    pairing: &Arc<String>,
) {
    let crowd = Crowd::new(MOST_HOOKS);
    for stream in hooks.incoming().flatten() {
        // Refusal is closing the connection: the hook errors out, prints
        // nothing, and its agent falls back to the terminal prompt.
        let Some(seat) = crowd.admit() else { continue };
        let board = Arc::clone(board);
        let mirror = Arc::clone(mirror);
        let pairing = Arc::clone(pairing);
        std::thread::spawn(move || {
            let _seat = seat;
            let mut stream = stream;
            let _ = stream.set_read_timeout(Some(READ_PATIENCE));
            let _ = stream.set_write_timeout(Some(WRITE_PATIENCE));
            if let Ok(request) = read_request_within(&mut stream, most_from_here) {
                if request.path().starts_with("/mirror") {
                    mirror::local_route(&mirror, &pairing, &request, &mut stream);
                } else {
                    hook_route(&board, &request, &mut stream);
                }
            }
        });
    }
}

/// The largest body a program on this computer may post to `path`. Only a
/// page for Mirror is more than a question's worth.
fn most_from_here(path: &str) -> usize {
    if path == "/mirror/show" {
        kobo_mirror_format::MOST_BYTES
    } else {
        MAX_REQUEST
    }
}

/// Admission to one listener: a count of live connection threads, bounded.
struct Crowd {
    live: Arc<AtomicUsize>,
    most: usize,
}

impl Crowd {
    fn new(most: usize) -> Self {
        Self {
            live: Arc::new(AtomicUsize::new(0)),
            most,
        }
    }

    /// A seat if the room is not full, `None` to say "hang up". The seat
    /// frees itself when dropped, however its connection thread ends.
    fn admit(&self) -> Option<Seat> {
        self.live
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |live| {
                (live < self.most).then_some(live + 1)
            })
            .ok()
            .map(|_| Seat(Arc::clone(&self.live)))
    }
}

struct Seat(Arc<AtomicUsize>);

impl Drop for Seat {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// `POST /ask` from a hook: put the question up, wait for the person.
/// `GET /status` says whether a reader is in touch, for `kobo sidekick`.
fn hook_route(board: &Board, request: &Request, stream: &mut (impl Read + Write)) {
    if request.method == "GET" && request.path() == "/status" {
        let mut reply = kobo_json::ObjectBuilder::new();
        if let Some(quiet) = board.reader_quiet_for() {
            reply = reply
                .set(
                    "reader_quiet_seconds",
                    u32::try_from(quiet.as_secs()).unwrap_or(u32::MAX),
                )
                .set("reader_watching", quiet < READER_FRESH);
        } else {
            reply = reply.set("reader_watching", false);
        }
        respond_json(stream, 200, "OK", &reply.build().to_json());
        return;
    }
    if request.method != "POST" || request.path() != "/ask" {
        respond_json(stream, 404, "Not Found", "{}");
        return;
    }
    let body = String::from_utf8_lossy(&request.body);
    let Ok(ask) = kobo_json::parse(&body) else {
        respond_json(stream, 400, "Bad Request", "{}");
        return;
    };
    let field = |name: &str| {
        ask.get(name)
            .and_then(kobo_json::Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let mut asking = Asking::new(&field("source"), &field("tool"), &field("detail"))
        .in_session(&field("session"))
        .offering(read_choices(ask.get("choices")));
    // Absent means a permission, which is what almost every ask is.
    if ask.get("permission").and_then(kobo_json::Value::as_bool) == Some(false) {
        let multi = ask.get("multi").and_then(kobo_json::Value::as_bool) == Some(true);
        asking = asking.multiple_choice(multi);
    }
    // A test from the companion waits for the owner to open Sidekick; an
    // agent's own prompt does not, because the owner is at the terminal.
    let waits_for_reader = ask
        .get("wait_for_reader")
        .and_then(kobo_json::Value::as_bool)
        == Some(true);
    let fresh = (!waits_for_reader).then_some(READER_FRESH);
    let reply = match board.submit_watched(asking, state::ASK_PATIENCE, fresh) {
        Decision::Allow => plain("allow"),
        Decision::Deny => plain("deny"),
        Decision::Pass => plain("pass"),
        // The labels go back whole. A hook that offered choices knows what
        // it offered, and nothing in between needs to understand them.
        Decision::Chose(labels) => kobo_json::ObjectBuilder::new()
            .set("decision", "chose")
            .set(
                "labels",
                kobo_json::Value::Array(labels.into_iter().map(kobo_json::Value::String).collect()),
            )
            .build(),
    };
    respond_json(stream, 200, "OK", &reply.to_json());
}

/// A decision with nothing to say beyond its own name.
fn plain(word: &str) -> kobo_json::Value {
    kobo_json::ObjectBuilder::new()
        .set("decision", word)
        .build()
}

/// The choices in an `/ask` body, if it offered any.
fn read_choices(value: Option<&kobo_json::Value>) -> Vec<Choice> {
    let Some(items) = value.and_then(kobo_json::Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let text = |name: &str| {
                item.get(name)
                    .and_then(kobo_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned()
            };
            let label = text("label");
            // A button with nothing written on it cannot be pressed for a
            // reason, so it is dropped rather than drawn blank.
            (!label.is_empty()).then(|| Choice {
                label,
                description: text("description"),
            })
        })
        .collect()
}

/// `GET /pending` and `POST /answer` from the reader, behind the code.
#[cfg(test)]
fn reader_route(board: &Board, pairing: &str, request: &Request, stream: &mut (impl Read + Write)) {
    reader_route_inner(board, None, pairing, request, stream);
}

#[cfg(test)]
fn reader_route_with_deck(
    board: &Board,
    deck: &Arc<Deck>,
    pairing: &str,
    request: &Request,
    stream: &mut (impl Read + Write),
) {
    reader_route_inner(board, Some(deck), pairing, request, stream);
}

fn reader_route_inner(
    board: &Board,
    deck: Option<&Arc<Deck>>,
    pairing: &str,
    request: &Request,
    stream: &mut (impl Read + Write),
) {
    if request.path().starts_with("/deck") {
        deck_route(deck, pairing, request, stream);
        return;
    }
    match (request.method.as_str(), request.path()) {
        ("GET", "/pending") => {
            if request.query("token") != Some(pairing) {
                respond_json(stream, 403, "Forbidden", "{}");
                return;
            }
            board.reader_seen();
            if request.query("all") == Some("true") {
                let (version, asks) = board.snapshot();
                let reply = kobo_json::ObjectBuilder::new()
                    .set("version", version.to_string())
                    .set(
                        "asks",
                        kobo_json::Value::Array(asks.iter().map(ask_json).collect()),
                    )
                    .build();
                respond_json(stream, 200, "OK", &reply.to_json());
                return;
            }
            let wait = request
                .query("wait")
                .and_then(|value| value.parse::<u64>().ok())
                .map_or(LONGEST_POLL, Duration::from_secs)
                .min(LONGEST_POLL);
            let reply = board.next(wait).map_or_else(
                || "{}".to_owned(),
                |ask| {
                    kobo_json::ObjectBuilder::new()
                        .set("ask", ask_json(&ask))
                        .build()
                        .to_json()
                },
            );
            respond_json(stream, 200, "OK", &reply);
        }
        ("POST", "/answer") => {
            let body = String::from_utf8_lossy(&request.body);
            let Ok(answer) = kobo_json::parse(&body) else {
                respond_json(stream, 400, "Bad Request", "{}");
                return;
            };
            if answer.get("token").and_then(kobo_json::Value::as_str) != Some(pairing) {
                respond_json(stream, 403, "Forbidden", "{}");
                return;
            }
            board.reader_seen();
            let id = answer.get("id").and_then(kobo_json::Value::as_i64);
            // Chosen options arrive under their own name, so a question
            // offering a choice called "allow" still means the choice.
            let chosen: Vec<String> = answer
                .get("labels")
                .and_then(kobo_json::Value::as_array)
                .map(<[kobo_json::Value]>::to_vec)
                .unwrap_or_default()
                .iter()
                .filter_map(|label| label.as_str().map(str::to_owned))
                .filter(|label| !label.is_empty())
                .collect();
            let decision = if chosen.is_empty() {
                match answer.get("choice").and_then(kobo_json::Value::as_str) {
                    Some("allow") => Some(Decision::Allow),
                    Some("deny") => Some(Decision::Deny),
                    Some("pass") => Some(Decision::Pass),
                    _ => None,
                }
            } else {
                Some(Decision::Chose(chosen))
            };
            let landed = match (id, decision) {
                (Some(id), Some(decision)) => {
                    u32::try_from(id).is_ok_and(|id| board.answer(id, decision))
                }
                _ => false,
            };
            let reply = kobo_json::ObjectBuilder::new().set("ok", landed).build();
            respond_json(stream, 200, "OK", &reply.to_json());
        }
        _ => respond_json(stream, 404, "Not Found", "{}"),
    }
}

/// What answers `POST /articles/sync` from Books: sending what is waiting
/// here to the reader that asked, behind the same code as everything else.
///
/// Not in the sample, which promises to run nothing. Books asks on its own
/// each time it opens, so a sample that synced would empty the owner's
/// queue without anyone choosing Sync.
fn articles_answer(sample: bool) -> fn(std::net::IpAddr) -> String {
    if sample {
        |_| crate::articles::not_in_the_sample()
    } else {
        crate::articles::sync_for
    }
}

fn articles_route_with(
    pairing: &str,
    peer: std::net::IpAddr,
    request: &Request,
    stream: &mut (impl Read + Write),
    sync: impl FnOnce(std::net::IpAddr) -> String,
) {
    if request.method != "POST" {
        respond_json(stream, 404, "Not Found", "{}");
        return;
    }
    let body = String::from_utf8_lossy(&request.body);
    let token = kobo_json::parse(&body).ok().and_then(|value| {
        value
            .get("token")
            .and_then(kobo_json::Value::as_str)
            .map(str::to_owned)
    });
    if token.as_deref() != Some(pairing) {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    }
    respond_json(stream, 200, "OK", &sync(peer));
}

fn deck_route(
    deck: Option<&Arc<Deck>>,
    pairing: &str,
    request: &Request,
    stream: &mut (impl Read + Write),
) {
    if request.query("token") != Some(pairing) {
        respond_json(stream, 403, "Forbidden", "{}");
        return;
    }
    let Some(deck) = deck else {
        respond_json(stream, 404, "Not Found", "{}");
        return;
    };
    if !deck.available() {
        respond_json(stream, 404, "Not Found", "{}");
        return;
    }
    match (request.method.as_str(), request.path()) {
        ("GET", "/deck") => {
            let known = request
                .query("version")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or_default();
            let wait = request
                .query("wait")
                .and_then(|value| value.parse::<u64>().ok())
                .map_or(LONGEST_POLL, Duration::from_secs)
                .min(LONGEST_POLL);
            let reply = deck
                .snapshot(known, wait)
                .unwrap_or_else(|| "{}".to_owned());
            respond_json(stream, 200, "OK", &reply);
        }
        ("POST", "/deck/press") => {
            let body = String::from_utf8_lossy(&request.body);
            let Ok(press) = kobo_json::parse(&body) else {
                respond_json(stream, 400, "Bad Request", "{}");
                return;
            };
            let Some(key) = press.get("key").and_then(kobo_json::Value::as_str) else {
                respond_json(stream, 400, "Bad Request", "{}");
                return;
            };
            let confirmed =
                press.get("confirmed").and_then(kobo_json::Value::as_bool) == Some(true);
            let outcome = deck.press_default(key, confirmed);
            let reply = kobo_json::ObjectBuilder::new()
                .set("outcome", outcome.as_str())
                .build();
            respond_json(stream, 200, "OK", &reply.to_json());
        }
        ("GET", "/deck/result") => {
            let Some(key) = request.query("key") else {
                respond_json(stream, 400, "Bad Request", "{}");
                return;
            };
            let reply = deck.result(key).unwrap_or_else(|| {
                kobo_json::ObjectBuilder::new()
                    .set("outcome", "gone")
                    .build()
                    .to_json()
            });
            respond_json(stream, 200, "OK", &reply);
        }
        _ => respond_json(stream, 404, "Not Found", "{}"),
    }
}

/// The question as the reader sees it.
fn ask_json(ask: &Ask) -> kobo_json::Value {
    let choices = ask
        .choices
        .iter()
        .map(|choice| {
            kobo_json::ObjectBuilder::new()
                .set("label", choice.label.as_str())
                .set("description", choice.description.as_str())
                .build()
        })
        .collect();
    kobo_json::ObjectBuilder::new()
        .set("id", ask.id)
        .set("source", ask.source.as_str())
        .set("session", ask.session.as_str())
        .set("tool", ask.tool.as_str())
        .set("detail", ask.detail.as_str())
        .set("choices", kobo_json::Value::Array(choices))
        .set("permission", ask.permission)
        .set("multi", ask.multi)
        .build()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reader_on_the_tailnet_reaches_the_same_listener_as_one_at_home() {
        // Bound to every interface, which includes the tailnet's, rather
        // than to whichever address the home network gave this computer.
        assert!(super::READER_ADDRESS.is_unspecified());
        let listener = std::net::TcpListener::bind((super::READER_ADDRESS, 0)).expect("bound");
        let port = listener.local_addr().expect("an address").port();
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    }

    use super::{
        articles_answer, articles_route_with, hook_route, reader_route, reader_route_with_deck,
    };
    use crate::board::{Board, Decision};
    use crate::deck::Deck;
    use crate::http::Request;
    use std::fs;
    use std::io::Cursor;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn get(target: &str) -> Request {
        Request {
            method: "GET".to_owned(),
            target: target.to_owned(),
            body: Vec::new(),
        }
    }

    fn post(target: &str, body: &str) -> Request {
        Request {
            method: "POST".to_owned(),
            target: target.to_owned(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn body_of(written: &[u8]) -> String {
        let text = String::from_utf8_lossy(written);
        let (_, body) = text.split_once("\r\n\r\n").expect("a response head");
        body.to_owned()
    }

    /// The id inside a `/pending` body, which no test may guess: ids start
    /// somewhere random precisely so that nothing can.
    fn id_of(pending: &str) -> u32 {
        let body = kobo_json::parse(pending).expect("a JSON body");
        let id = body
            .get("ask")
            .and_then(|ask| ask.get("id"))
            .and_then(kobo_json::Value::as_i64)
            .expect("an ask with an id");
        u32::try_from(id).expect("an id that fits")
    }

    fn directory() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "cobalt-deck-route-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn the_sample_answers_sync_without_running_the_companion() {
        // A companion that ran would empty the owner's queue; the sample's
        // answer is a sentence, made here, with nothing started.
        let answer = articles_answer(true)("192.168.1.40".parse().expect("an address"));
        let value = kobo_json::parse(&answer).expect("json");
        assert_eq!(
            value.get("delivered").and_then(kobo_json::Value::as_i64),
            Some(0)
        );
        assert!(value
            .get("problem")
            .and_then(kobo_json::Value::as_str)
            .is_some_and(|problem| problem.contains("sample")));
    }

    #[test]
    fn articles_are_synced_back_to_the_reader_that_asked_and_only_with_the_code() {
        let peer: std::net::IpAddr = "192.168.1.40".parse().expect("an address");
        let mut wire = Cursor::new(Vec::new());
        articles_route_with(
            "code",
            peer,
            &post("/articles/sync", r#"{"token":"wrong"}"#),
            &mut wire,
            |_| panic!("a wrong code reached the companion"),
        );
        assert!(String::from_utf8_lossy(&wire.into_inner()).starts_with("HTTP/1.1 403"));
        let mut asked = None;
        let mut wire = Cursor::new(Vec::new());
        articles_route_with(
            "code",
            peer,
            &post("/articles/sync", r#"{"token":"code"}"#),
            &mut wire,
            |from| {
                asked = Some(from);
                r#"{"delivered":2,"waiting":0}"#.to_owned()
            },
        );
        assert_eq!(asked, Some(peer));
        assert_eq!(
            body_of(&wire.into_inner()),
            r#"{"delivered":2,"waiting":0}"#
        );
        let mut wire = Cursor::new(Vec::new());
        articles_route_with(
            "code",
            peer,
            &get("/articles/sync?token=code"),
            &mut wire,
            |_| panic!("a GET started a delivery"),
        );
        assert!(String::from_utf8_lossy(&wire.into_inner()).starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn a_question_travels_from_hook_to_reader_and_the_tap_travels_back() {
        let board = Arc::new(Board::new());
        // The reader has been polling, as an open Sidekick does.
        board.reader_seen();
        let hook_board = Arc::clone(&board);
        let hook = std::thread::spawn(move || {
            let mut wire = Cursor::new(Vec::new());
            hook_route(
                &hook_board,
                &post(
                    "/ask",
                    r#"{"source":"codex","tool":"shell","detail":"cargo test"}"#,
                ),
                &mut wire,
            );
            body_of(&wire.into_inner())
        });
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &get("/pending?token=code&wait=5"),
            &mut wire,
        );
        let pending = body_of(&wire.into_inner());
        assert!(pending.contains("\"detail\":\"cargo test\""), "{pending}");
        let id = id_of(&pending);
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &post(
                "/answer",
                &format!(r#"{{"token":"code","id":{id},"choice":"allow"}}"#),
            ),
            &mut wire,
        );
        assert!(body_of(&wire.into_inner()).contains("\"ok\":true"));
        assert!(hook
            .join()
            .expect("hook")
            .contains("\"decision\":\"allow\""));
    }

    #[test]
    fn an_agent_asking_while_no_reader_is_open_is_sent_back_to_the_terminal_at_once() {
        let board = Board::new();
        let started = std::time::Instant::now();
        let mut wire = Cursor::new(Vec::new());
        hook_route(
            &board,
            &post(
                "/ask",
                r#"{"source":"claude","tool":"Bash","detail":"cargo test"}"#,
            ),
            &mut wire,
        );
        assert!(body_of(&wire.into_inner()).contains("\"decision\":\"pass\""));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the agent was held"
        );
    }

    #[test]
    fn the_companion_test_waits_for_a_reader_to_open_sidekick() {
        let board = Arc::new(Board::new());
        let hook_board = Arc::clone(&board);
        let hook = std::thread::spawn(move || {
            let mut wire = Cursor::new(Vec::new());
            hook_route(
                &hook_board,
                &post(
                    "/ask",
                    r#"{"source":"kobo sidekick test","tool":"Sample","detail":"x","wait_for_reader":true}"#,
                ),
                &mut wire,
            );
            body_of(&wire.into_inner())
        });
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &get("/pending?token=code&wait=5"),
            &mut wire,
        );
        let id = id_of(&body_of(&wire.into_inner()));
        assert!(board.answer(id, crate::board::Decision::Deny));
        assert!(hook.join().expect("hook").contains("\"decision\":\"deny\""));
    }

    #[test]
    fn status_says_whether_a_paired_reader_is_in_touch() {
        let board = Board::new();
        let mut wire = Cursor::new(Vec::new());
        hook_route(&board, &get("/status"), &mut wire);
        assert!(body_of(&wire.into_inner()).contains("\"reader_watching\":false"));
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &get("/pending?token=wrong&wait=0"),
            &mut wire,
        );
        let mut wire = Cursor::new(Vec::new());
        hook_route(&board, &get("/status"), &mut wire);
        assert!(
            body_of(&wire.into_inner()).contains("\"reader_watching\":false"),
            "a wrong code counted as a reader"
        );
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &get("/pending?token=code&all=true"),
            &mut wire,
        );
        let mut wire = Cursor::new(Vec::new());
        hook_route(&board, &get("/status"), &mut wire);
        assert!(body_of(&wire.into_inner()).contains("\"reader_watching\":true"));
    }

    #[test]
    fn the_wrong_pairing_code_sees_nothing_and_answers_nothing() {
        let board = Board::new();
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &get("/pending?token=wrong&wait=0"),
            &mut wire,
        );
        let text = String::from_utf8_lossy(wire.get_ref()).into_owned();
        assert!(text.starts_with("HTTP/1.1 403"), "{text}");
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &post("/answer", r#"{"token":"wrong","id":1,"choice":"allow"}"#),
            &mut wire,
        );
        let text = String::from_utf8_lossy(wire.get_ref()).into_owned();
        assert!(text.starts_with("HTTP/1.1 403"), "{text}");
    }

    #[test]
    fn deck_routes_share_auth_and_run_only_configured_commands() {
        let directory = directory();
        let config = directory.join("deck.toml");
        // A no-op that succeeds: `true` under sh, a comment line under cmd.
        #[cfg(unix)]
        let run = "true";
        #[cfg(windows)]
        let run = "rem";
        fs::write(
            &config,
            format!(
                r#"[[page]]
name = "Build"
[[page.key]]
label = "Test"
run = "{run}"
confirm = true
"#
            ),
        )
        .unwrap();
        let deck = Deck::new(config, directory.clone());
        let board = Board::new();

        let mut wire = Cursor::new(Vec::new());
        reader_route_with_deck(
            &board,
            &deck,
            "code",
            &get("/deck?version=0&wait=0&token=wrong"),
            &mut wire,
        );
        assert!(
            String::from_utf8_lossy(wire.get_ref()).starts_with("HTTP/1.1 403"),
            "{}",
            String::from_utf8_lossy(wire.get_ref())
        );

        let mut wire = Cursor::new(Vec::new());
        reader_route_with_deck(
            &board,
            &deck,
            "code",
            &get("/deck?version=0&wait=0&token=code"),
            &mut wire,
        );
        let snapshot = body_of(&wire.into_inner());
        let value = kobo_json::parse(&snapshot).unwrap();
        let id = value
            .get("pages")
            .and_then(kobo_json::Value::as_array)
            .and_then(|pages| pages.first())
            .and_then(|page| page.get("keys"))
            .and_then(kobo_json::Value::as_array)
            .and_then(|keys| keys.first())
            .and_then(|key| key.get("id"))
            .and_then(kobo_json::Value::as_str)
            .unwrap();

        let mut wire = Cursor::new(Vec::new());
        reader_route_with_deck(
            &board,
            &deck,
            "code",
            &post(
                "/deck/press?token=code",
                &format!(r#"{{"key":"{id}","confirmed":false}}"#),
            ),
            &mut wire,
        );
        assert!(body_of(&wire.into_inner()).contains("\"outcome\":\"needs-confirm\""));

        let mut wire = Cursor::new(Vec::new());
        reader_route_with_deck(
            &board,
            &deck,
            "code",
            &post(
                "/deck/press?token=code",
                &format!(r#"{{"key":"{id}","confirmed":true}}"#),
            ),
            &mut wire,
        );
        assert!(body_of(&wire.into_inner()).contains("\"outcome\":\"started\""));
        for _ in 0..100 {
            let mut wire = Cursor::new(Vec::new());
            reader_route_with_deck(
                &board,
                &deck,
                "code",
                &get(&format!("/deck/result?key={id}&token=code")),
                &mut wire,
            );
            if body_of(&wire.into_inner()).contains("\"status\":\"ok\"") {
                fs::remove_dir_all(directory).unwrap();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("configured command did not finish");
    }

    #[test]
    fn an_empty_board_long_polls_into_an_empty_object() {
        let board = Board::new();
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &get("/pending?token=code&wait=0"),
            &mut wire,
        );
        assert_eq!(body_of(&wire.into_inner()), "{}");
    }

    #[test]
    fn all_pending_is_a_versioned_snapshot_with_session_identity() {
        let board = Arc::new(Board::new());
        board.reader_seen();
        let hook_board = Arc::clone(&board);
        let hook = std::thread::spawn(move || {
            let mut wire = Cursor::new(Vec::new());
            hook_route(
                &hook_board,
                &post(
                    "/ask",
                    r#"{"source":"claude","session":"cobalt · ab12","tool":"Bash","detail":"cargo test"}"#,
                ),
                &mut wire,
            );
        });
        while board.snapshot().1.is_empty() {}
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &get("/pending?token=code&all=true"),
            &mut wire,
        );
        let reply = body_of(&wire.into_inner());
        assert!(
            reply.contains("\"asks\"") && reply.contains("cobalt · ab12"),
            "{reply}"
        );
        let ask = board.snapshot().1.pop().expect("pending ask");
        assert!(board.answer(ask.id, Decision::Pass));
        hook.join().expect("hook");
    }

    #[test]
    fn answering_a_question_that_already_left_reports_ok_false() {
        let board = Board::new();
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &post("/answer", r#"{"token":"code","id":9,"choice":"deny"}"#),
            &mut wire,
        );
        assert!(body_of(&wire.into_inner()).contains("\"ok\":false"));
    }

    #[test]
    fn an_ignored_question_lets_the_terminal_prompt_have_it() {
        let board = Arc::new(Board::new());
        board.reader_seen();
        let hook_board = Arc::clone(&board);
        let hook = std::thread::spawn(move || {
            let mut wire = Cursor::new(Vec::new());
            hook_route(
                &hook_board,
                &post("/ask", r#"{"source":"claude","tool":"Bash","detail":"ls"}"#),
                &mut wire,
            );
            body_of(&wire.into_inner())
        });
        while board.next(Duration::from_millis(10)).is_none() {}
        let ask = board.next(Duration::from_millis(10)).expect("the question");
        let mut wire = Cursor::new(Vec::new());
        reader_route(
            &board,
            "code",
            &post(
                "/answer",
                &format!(r#"{{"token":"code","id":{},"choice":"pass"}}"#, ask.id),
            ),
            &mut wire,
        );
        assert!(hook.join().expect("hook").contains("\"decision\":\"pass\""));
    }

    #[test]
    fn a_full_room_turns_connections_away_until_a_seat_frees() {
        let crowd = super::Crowd::new(2);
        let first = crowd.admit().expect("an empty room has a seat");
        let second = crowd.admit().expect("a second seat");
        assert!(crowd.admit().is_none(), "a full room admitted a third");
        drop(first);
        let third = crowd.admit().expect("a freed seat can be taken");
        drop(second);
        drop(third);
    }
}
