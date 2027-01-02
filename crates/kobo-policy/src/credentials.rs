//! Platform-owned allowlists for attaching stored credentials to requests.
//!
//! [`kobo_net`] supplies generic HTTPS transport and URL primitives. This
//! module owns the shipped applications' identities and provider contracts so
//! an application cannot broaden the destinations, methods, or headers that a
//! stored secret may use.

use kobo_net::{has_origin, parse};
use kobo_protocol::{Credential, CredentialUse, SecretHeader};
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

#[path = "linkwarden_credentials.rs"]
mod linkwarden;
#[path = "miniflux_credentials.rs"]
mod miniflux;
#[path = "post_credentials.rs"]
mod post;
#[path = "readeck_credentials.rs"]
mod readeck;
#[path = "readwise_credentials.rs"]
mod readwise;
#[path = "credential_servers.rs"]
pub mod servers;
use std::path::{Path, PathBuf};

/// The directory below the owner secret root reserved for app-entered values.
pub const APP_SECRET_DIRECTORY: &str = "apps";

/// Returns the private namespace for one runtime-verified application.
///
/// The app identity is supplied by the runtime after the executable's path
/// and `Hello` identity agree. A secret name is only one path component, so
/// neither input can select another application's namespace.
#[must_use]
pub fn app_secret_path(root: &Path, app: &str, name: &str) -> Option<PathBuf> {
    if !kobo_protocol::valid_app_id(app) || !valid_secret_name(name) {
        return None;
    }
    Some(root.join(APP_SECRET_DIRECTORY).join(app).join(name))
}

/// Handle credential storage consistently in native and simulated hosts.
/// A success is returned only after the private write has been flushed.
pub fn handle_install(
    root: &Path,
    app: &str,
    request: &kobo_protocol::DeviceRequest,
) -> Option<kobo_protocol::DeviceResult> {
    use kobo_protocol::{DeviceRequest, DeviceResult};
    if let Err(error) = validate_install(app, request)? {
        return Some(error);
    }
    let result = match request {
        DeviceRequest::SetSecret { name, value } => {
            install_app_secret(root, app, name, value.as_str())
        }
        DeviceRequest::SetServerSecret {
            name,
            server,
            value,
        } => servers::install(root, app, name, server, value.as_str()),
        _ => return None,
    };
    Some(result.map_or_else(DeviceResult::Failed, |()| DeviceResult::Done))
}

/// Answer a presence check against real storage, names and booleans only.
///
/// The companion to [`handle_install`]: a value can be written but never
/// read back, so "is it there?" is the only question an application may
/// ask, and only about names its reviewed policy may set. `None` means
/// this request belongs to another device service.
///
/// A key counts wherever a request would find it, including the owner-wide
/// copy `kobo secret set` writes. That command is what every app's README
/// tells the owner to run, and it removes the app's own copy as it goes.
#[must_use]
pub fn handle_check(
    root: &Path,
    app: &str,
    request: &kobo_protocol::DeviceRequest,
) -> Option<kobo_protocol::DeviceResult> {
    use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult};
    let DeviceRequest::CheckSecrets { names } = request else {
        return None;
    };
    // A server-bound account (Readeck, Library, Digest, Post) is the app's own
    // as much as a plain key is. Refusing to say whether one is installed left
    // "Check again" unable to notice a sign-in made from the computer.
    if names.is_empty()
        || names
            .iter()
            .any(|name| !may_set(app, name) && !servers::may_set(app, name))
    {
        return Some(DeviceResult::Denied(DenyReason::PolicyRejected));
    }
    let present = names
        .iter()
        .filter(|name| crate::tasks::secret_resolves(root, app, name))
        .cloned()
        .collect();
    Some(DeviceResult::Secrets { present })
}

/// Validate an account request before either real storage or an injected fault.
/// `None` means this request belongs to another device service.
#[must_use]
pub fn validate_install(
    app: &str,
    request: &kobo_protocol::DeviceRequest,
) -> Option<Result<(), kobo_protocol::DeviceResult>> {
    use kobo_protocol::{DenyReason, DeviceError, DeviceRequest, DeviceResult};
    let (authorized, valid) = match request {
        DeviceRequest::SetSecret { name, value } => (
            may_set(app, name),
            valid_secret_name(name) && valid_value(value.as_str()),
        ),
        DeviceRequest::SetServerSecret {
            name,
            server,
            value,
        } => (
            servers::may_set(app, name),
            servers::valid_server(server) && valid_value(value.as_str()),
        ),
        _ => return None,
    };
    Some(if !authorized {
        Err(DeviceResult::Denied(DenyReason::NotDeclared))
    } else if !valid {
        Err(DeviceResult::Failed(DeviceError::InvalidInput))
    } else {
        Ok(())
    })
}

fn valid_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= kobo_protocol::MAX_APP_SECRET_BYTES
        && !value.chars().any(char::is_control)
}

/// Installs an app-entered credential in the verified caller's namespace.
///
/// Global files directly below `root` remain owner-managed CLI credentials.
/// They are never replaced by this path and are only a fallback at lookup.
///
/// # Errors
///
/// Returns [`kobo_protocol::DeviceError::InvalidInput`] for a caller, name, or
/// value outside policy, and [`kobo_protocol::DeviceError::Backend`] when the
/// private directory cannot be safely created or durably replaced.
pub fn install_app_secret(
    root: &Path,
    app: &str,
    name: &str,
    value: &str,
) -> Result<(), kobo_protocol::DeviceError> {
    if !may_set(app, name) || app_secret_path(root, app, name).is_none() || !valid_value(value) {
        return Err(kobo_protocol::DeviceError::InvalidInput);
    }
    private_directory(root)?;
    let apps = root.join(APP_SECRET_DIRECTORY);
    private_directory(&apps)?;
    let directory = apps.join(app);
    private_directory(&directory)?;

    write_private_record(&directory, name, value.as_bytes())
}

fn write_private_record(
    directory: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), kobo_protocol::DeviceError> {
    let temporary = directory.join(format!(".{name}.new"));
    let destination = directory.join(name);
    if temporary.exists() {
        let kind = fs::symlink_metadata(&temporary)
            .map_err(|_| kobo_protocol::DeviceError::Backend)?
            .file_type();
        if !kind.is_file() && !kind.is_symlink() {
            return Err(kobo_protocol::DeviceError::Backend);
        }
        fs::remove_file(&temporary).map_err(|_| kobo_protocol::DeviceError::Backend)?;
    }
    let result: std::io::Result<()> = (|| {
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        // Unix mode bits keep the record owner-only. Windows has no mode bits;
        // a file under the user profile is restricted to the owning account by
        // its ACL instead, which is the same privacy outcome by the platform's
        // own mechanism.
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temporary)?;
        #[cfg(unix)]
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, &destination)?;
        crate::persistence::sync_directory(directory)
    })();
    if result.is_err() {
        let _ignored = fs::remove_file(&temporary);
    }
    result.map_err(|_| kobo_protocol::DeviceError::Backend)
}

fn private_directory(path: &Path) -> Result<(), kobo_protocol::DeviceError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            #[allow(unused_mut)] // Windows has no mode bits to set.
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            builder
                .create(path)
                .map_err(|_| kobo_protocol::DeviceError::Backend)?;
        }
        Ok(_) | Err(_) => return Err(kobo_protocol::DeviceError::Backend),
    }
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|_| kobo_protocol::DeviceError::Backend)?;
    // The directory flushes go through the persistence boundary, whose Windows
    // half opens directories with FILE_FLAG_BACKUP_SEMANTICS.
    crate::persistence::sync_directory(path).map_err(|_| kobo_protocol::DeviceError::Backend)?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        crate::persistence::sync_directory(parent)
            .map_err(|_| kobo_protocol::DeviceError::Backend)?;
    }
    Ok(())
}

/// Whether a credential name is exactly one portable path component.
#[must_use]
pub fn valid_secret_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The narration voices the audiobook application may spend its `ElevenLabs`
/// key on: one per offered language, native accents. The application holds
/// the same list in its pipeline; a voice added there must be added here.
const AUDIOBOOK_VOICES: [&str; 6] = [
    "JBFqnCBsd6RMkjVDRZzb", // George, English
    "1qEiC6qsybMkmnNdVMbK", // Monika Sogam, Hindi
    "l1zE9xgNpUTaQCZzpNJa", // Alberto Rodríguez, Spanish
    "aQROLel5sQbj1vuIVi6B", // Nicolas, French
    "7eVMgwCnXydb3CikjV7a", // Lea, German
    "4VZIsMPtgggwNg7OXbPY", // James Gao, Chinese
];

/// Whether an application may install one runtime-owned credential.
///
/// This is deliberately narrower than filesystem access: an app may replace
/// only the exact secret names its reviewed network policy can consume.
#[must_use]
pub fn may_set(app: &str, name: &str) -> bool {
    match app {
        "audiobook" => matches!(name, "exa" | "openai" | "elevenlabs"),
        "chat" => matches!(name, "openai" | "anthropic" | "gemini"),
        "lichess" => name == "lichess",
        "zotero-reader" => name == "zotero",
        // The read-later queue's own key, for the one service whose token is
        // made on its public site rather than on an owner-hosted server.
        "readlater" => name == "readwise",
        _ => false,
    }
}

/// Whether a shipped application may attach one named secret to this request.
///
/// The runtime calls this immediately before resolving the secret. Policies
/// are default-deny and bind a runtime-verified app ID to the credential name,
/// header convention, request kind, exact HTTPS origin, path, and query.
#[must_use]
pub fn allowed(app: &str, credential: &Credential, url: &str, usage: CredentialUse) -> bool {
    allowed_request(app, credential, url, usage, None, None)
}

/// Apply the reviewed provider policy to an atomically loaded server binding,
/// or retain the exact existing rules for legacy owner-managed credentials.
#[must_use]
pub fn allowed_request_with_server(
    app: &str,
    credential: &Credential,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
    server: Option<&str>,
) -> bool {
    server.map_or_else(
        || allowed_request(app, credential, url, usage, body, content_type),
        |server| {
            if app == "readeck" {
                readeck::allowed(credential, server, url, usage, body, content_type)
            } else if app == "linkwarden" {
                linkwarden::allowed(credential, server, url, usage, body, content_type)
            } else if app == "readlater" {
                readlater_server_allowed(credential, server, url, usage, body, content_type)
            } else if app == "rss-miniflux" {
                miniflux::allowed(credential, server, url, usage, body, content_type)
            } else if app == "post" {
                post::allowed(credential, server, url, usage, body, content_type)
            } else {
                servers::allowed(app, credential, server, url, usage)
            }
        },
    )
}

/// The complete credential decision, including the body shape of writes.
///
/// The shorter [`allowed`] entry point remains for read-only callers and
/// tests. A state-changing API must come through this form so permission to
/// POST one route cannot be stretched into arbitrary parameters.
#[must_use]
pub fn allowed_request(
    app: &str,
    credential: &Credential,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    if app == "lichess" {
        return lichess_credential_allowed(credential, url, usage, body, content_type);
    }
    if app == "zotero-reader" {
        return usage == CredentialUse::Fetch && zotero_credential_allowed(credential, url);
    }
    if app == "rss-miniflux" {
        return miniflux::allowed_unbound(credential, url, usage, body, content_type);
    }
    // The read-later queue's one public-origin key, decided with the body and
    // content type its single write needs.
    if app == "readlater" && credential.secret == "readwise" {
        return readwise::allowed(credential, url, usage, body, content_type);
    }
    if let Some(allowed) = store_app_credential_allowed(app, credential, url, usage, body) {
        return allowed;
    }
    // Historical fixed-provider policies predate update tasks. None grants
    // PUT/PATCH; never inherit their existing GET/POST destination authority.
    if matches!(usage, CredentialUse::Put | CredentialUse::Patch) {
        return false;
    }
    if app == "audiobook" {
        return match (&*credential.secret, &credential.header) {
            ("exa", SecretHeader::Named(header)) => {
                header.eq_ignore_ascii_case("x-api-key")
                    && url == "https://api.exa.ai/agent/runs"
                    && has_origin(url, "api.exa.ai", 443)
            }
            ("openai", SecretHeader::Bearer) => {
                url == "https://api.openai.com/v1/responses"
                    && has_origin(url, "api.openai.com", 443)
            }
            ("elevenlabs", SecretHeader::Named(header)) => {
                header.eq_ignore_ascii_case("xi-api-key")
                    && AUDIOBOOK_VOICES.iter().any(|voice| {
                        url == format!(
                            "https://api.elevenlabs.io/v1/text-to-speech/{voice}?output_format=mp3_44100_128"
                        )
                    })
                    && has_origin(url, "api.elevenlabs.io", 443)
            }
            _ => false,
        };
    }
    if app != "chat" {
        return false;
    }
    match (&*credential.secret, &credential.header) {
        ("openai", SecretHeader::Bearer) => {
            url == "https://api.openai.com/v1/chat/completions"
                && has_origin(url, "api.openai.com", 443)
        }
        ("anthropic", SecretHeader::Named(header)) => {
            header.eq_ignore_ascii_case("x-api-key")
                && url == "https://api.anthropic.com/v1/messages"
                && has_origin(url, "api.anthropic.com", 443)
        }
        ("gemini", SecretHeader::Named(header)) => {
            header.eq_ignore_ascii_case("x-goog-api-key")
                && url
                    == "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.6-flash:generateContent"
                && has_origin(url, "generativelanguage.googleapis.com", 443)
        }
        _ => false,
    }
}

fn lichess_credential_allowed(
    credential: &Credential,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    if credential.secret != "lichess"
        || credential.header != SecretHeader::Bearer
        || !has_origin(url, "lichess.org", 443)
    {
        return false;
    }
    let Ok(target) = parse(url) else {
        return false;
    };
    if target.path.contains(['%', '\\', '#'])
        || target.path.starts_with("//")
        || target
            .path
            .split('/')
            .any(|part| matches!(part, "." | ".."))
    {
        return false;
    }
    match usage {
        CredentialUse::Fetch => {
            body.is_none()
                && content_type.is_none()
                && (matches!(
                    target.path.as_str(),
                    "/api/account"
                        | "/api/account/playing"
                        | "/api/stream/event"
                        | "/api/puzzle/batch/mix?nb=32&difficulty=normal"
                ) || target
                    .path
                    .strip_prefix("/api/board/game/stream/")
                    .is_some_and(lichess_id))
        }
        CredentialUse::Post => {
            content_type == Some("application/x-www-form-urlencoded")
                && body.is_some_and(|body| lichess_post(&target.path, body))
        }
        CredentialUse::Put | CredentialUse::Patch => false,
    }
}

/// The clocks the Lichess app offers, as minutes and increment seconds.
///
/// Seeks and challenges are matched against these exact bodies rather than a
/// pattern, so a token handed to Lichess can start the games the app shows
/// and nothing a crafted body could ask for.
const LICHESS_CLOCKS: [(u32, u32); 9] = [
    (3, 0),
    (3, 2),
    (5, 0),
    (5, 3),
    (10, 0),
    (10, 5),
    (15, 10),
    (30, 0),
    (30, 20),
];

fn lichess_post(path: &str, body: &str) -> bool {
    if path == "/api/board/seek" {
        // Casual games as well as rated ones: an owner learning the game, or
        // one who just wants a game, should not have to put a rating on it.
        return LICHESS_CLOCKS.iter().any(|(minutes, increment)| {
            ["true", "false"].iter().any(|rated| {
                body == format!(
                    "rated={rated}&time={minutes}&increment={increment}&variant=standard&color=random"
                )
            })
        });
    }
    let parts = path.trim_start_matches('/').split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        // Challenging a named player. The app has always offered it, and the
        // policy refused every one, so the button could only ever fail.
        ["api", "challenge", username] => {
            lichess_username(username)
                && LICHESS_CLOCKS.iter().any(|(minutes, increment)| {
                    ["white", "black", "random"].iter().any(|color| {
                        body == format!(
                            "rated=false&clock.limit={}&clock.increment={increment}\
                             &variant=standard&color={color}",
                            minutes * 60
                        )
                    })
                })
        }
        ["api", "board", "game", game, "move", movement] => {
            body.is_empty() && lichess_id(game) && uci_move(movement)
        }
        ["api", "board", "game", game, action]
            if matches!(*action, "resign" | "abort" | "claim-victory") =>
        {
            body.is_empty() && lichess_id(game)
        }
        ["api", "board", "game", game, "draw", answer] => {
            body.is_empty() && lichess_id(game) && matches!(*answer, "yes" | "no")
        }
        ["api", "challenge", challenge, action] if matches!(*action, "accept" | "decline") => {
            body.is_empty() && lichess_id(challenge)
        }
        _ => false,
    }
}

fn lichess_username(value: &str) -> bool {
    (2..=30).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn lichess_id(value: &str) -> bool {
    (8..=16).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn uci_move(value: &str) -> bool {
    let bytes = value.as_bytes();
    matches!(bytes.len(), 4 | 5)
        && matches!(bytes[0], b'a'..=b'h')
        && matches!(bytes[1], b'1'..=b'8')
        && matches!(bytes[2], b'a'..=b'h')
        && matches!(bytes[3], b'1'..=b'8')
        && (bytes.len() == 4 || matches!(bytes[4], b'q' | b'r' | b'b' | b'n'))
}

#[allow(
    clippy::too_many_lines,
    reason = "one explicit table keeps each Store app's credential boundary visible"
)]
fn store_app_credential_allowed(
    app: &str,
    credential: &Credential,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
) -> Option<bool> {
    let allowed = match app {
        "calibre-web" => {
            // The name is part of the boundary, as it is for every app below.
            // A catalog address is the owner's to choose, so without it any
            // key the owner had installed for another provider could be sent
            // as a password to whichever host a path ending in `/opds` named.
            credential.secret == "calibre"
                && matches!(credential.header, SecretHeader::Basic)
                && usage == CredentialUse::Fetch
                && parsed_path(url).is_some_and(|path| clean_path(&path).ends_with("/opds"))
        }
        "habits" => {
            credential.secret == "habitica"
                && matches!(
                    &credential.header,
                    SecretHeader::Named(header) if header.eq_ignore_ascii_case("x-api-key")
                )
                && usage == CredentialUse::Fetch
                && url == "https://habitica.com/api/v3/tasks/user"
                && has_origin(url, "habitica.com", 443)
        }
        "homepanel" => {
            credential.secret == "homeassistant"
                && credential.header == SecretHeader::Bearer
                && parsed_path(url).is_some_and(|path| {
                    let path = clean_path(&path);
                    match usage {
                        CredentialUse::Fetch => path.ends_with("/api/"),
                        CredentialUse::Post => {
                            path.ends_with("/api/template") || path.contains("/api/services/")
                        }
                        CredentialUse::Put | CredentialUse::Patch => false,
                    }
                })
        }
        "kitchencard" => {
            credential.secret == "mealie"
                && credential.header == SecretHeader::Bearer
                && usage == CredentialUse::Fetch
                && parsed_path(url).is_some_and(|path| {
                    let path = clean_path(&path);
                    path.ends_with("/api/recipes")
                        || path
                            .rsplit("/api/recipes/")
                            .next()
                            .is_some_and(|slug| !slug.is_empty() && !slug.contains('/'))
                })
        }
        "needles" => {
            credential.secret == "ravelry"
                && matches!(credential.header, SecretHeader::Basic)
                && usage == CredentialUse::Fetch
                && matches!(
                    url,
                    "https://api.ravelry.com/people/me/library/list.json"
                        | "https://api.ravelry.com/people/me/queue/list.json"
                        | "https://api.ravelry.com/people/me/favorites/list.json"
                )
                && has_origin(url, "api.ravelry.com", 443)
        }
        "panels" => {
            credential.secret == "komga"
                && matches!(credential.header, SecretHeader::Basic)
                && usage == CredentialUse::Fetch
                && url == "https://komga.local/opds/v1.2/catalog"
                && has_origin(url, "komga.local", 443)
        }
        "post" => {
            credential.secret == "hermes-post"
                && credential.header == SecretHeader::Bearer
                && parsed_path(url).is_some_and(|path| match usage {
                    CredentialUse::Fetch => clean_path(&path).ends_with("/letters"),
                    CredentialUse::Post => clean_path(&path).ends_with("/replies"),
                    CredentialUse::Put | CredentialUse::Patch => false,
                })
        }
        "readlater" => {
            credential.secret == "wallabag"
                && credential.header == SecretHeader::Bearer
                && parsed_path(url).is_some_and(|path| match usage {
                    CredentialUse::Fetch => {
                        (clean_path(&path).ends_with("/api/entries.json")
                            && path.contains("detail=metadata"))
                            || wallabag_entry_document(&path)
                    }
                    CredentialUse::Post => wallabag_entry_document(&path),
                    // Wallabag updates an entry by PATCH; the outbox writes
                    // only these four flag bodies.
                    CredentialUse::Patch => {
                        wallabag_entry_document(&path) && wallabag_flag_body(body)
                    }
                    CredentialUse::Put => false,
                })
        }
        _ => return None,
    };
    Some(allowed)
}

/// A server-bound wallabag account keeps its bearer token on its own host:
/// the same entry routes an owner-installed token may use, never another
/// server, however the application was pointed at it.
fn readlater_server_allowed(
    credential: &Credential,
    server: &str,
    url: &str,
    usage: CredentialUse,
    body: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    // One queue reads three owner-hosted services; each keeps the reviewed
    // routes its own app already had, and each is decided with the body and
    // the content type its own writes carry. Deciding a PATCH without the
    // content type it was sent with would refuse every change the queue
    // sends, which is what this parameter is here to prevent.
    if credential.secret == "readeck" {
        return readeck::allowed(credential, server, url, usage, body, content_type);
    }
    if credential.secret == "linkwarden" {
        return linkwarden::allowed(credential, server, url, usage, body, content_type);
    }
    credential.secret == "wallabag"
        && credential.header == SecretHeader::Bearer
        && servers::contains(server, url)
        && parsed_path(url).is_some_and(|path| match usage {
            CredentialUse::Fetch => {
                (clean_path(&path).ends_with("/api/entries.json")
                    && path.contains("detail=metadata"))
                    || wallabag_entry_document(&path)
            }
            CredentialUse::Post => wallabag_entry_document(&path),
            CredentialUse::Patch => wallabag_entry_document(&path) && wallabag_flag_body(body),
            CredentialUse::Put => false,
        })
}

/// The outbox's whole vocabulary: an entry's archive or star flag, either way.
fn wallabag_flag_body(body: Option<&str>) -> bool {
    matches!(
        body,
        Some(r#"{"archive":0}"# | r#"{"archive":1}"# | r#"{"starred":0}"# | r#"{"starred":1}"#)
    )
}

fn wallabag_entry_document(path: &str) -> bool {
    let path = clean_path(path);
    path.contains("/api/entries/")
        && path
            .strip_suffix(".json")
            .and_then(|prefix| prefix.rsplit('/').next())
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

fn parsed_path(url: &str) -> Option<String> {
    parse(url).ok().map(|target| target.path)
}

fn clean_path(path_and_query: &str) -> &str {
    path_and_query
        .split_once('?')
        .map_or(path_and_query, |(path, _)| path)
}

/// Binds a dedicated Zotero key to the exact read endpoints used by Zotero
/// Reader. The app cannot send it to group libraries, key-management routes,
/// file downloads, arbitrary queries, or a lookalike origin.
fn zotero_credential_allowed(credential: &Credential, url: &str) -> bool {
    if credential.secret != "zotero" || credential.header != SecretHeader::Bearer {
        return false;
    }
    parse(url).is_ok_and(|target| {
        target.host.eq_ignore_ascii_case("api.zotero.org")
            && target.port == 443
            && zotero_read_api_path(&target.path)
    })
}

fn zotero_read_api_path(path_and_query: &str) -> bool {
    if path_and_query.contains(['%', '\\']) {
        return false;
    }
    let Some(path_and_query) = path_and_query.strip_prefix('/') else {
        return false;
    };
    if path_and_query.starts_with('/') {
        return false;
    }
    let (path, query) = path_and_query
        .split_once('?')
        .map_or((path_and_query, None), |(path, query)| (path, Some(query)));
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 3
        || parts[0] != "users"
        || parts[1].is_empty()
        || parts[1].len() > 20
        || !parts[1].bytes().all(|byte| byte.is_ascii_digit())
        || parts.iter().any(|part| matches!(*part, "." | ".."))
    {
        return false;
    }
    match parts.as_slice() {
        ["users", _, "collections"] => {
            query == Some("format=json&limit=100&sort=title&direction=asc")
        }
        ["users", _, "collections", collection, "items", "top"] if zotero_key(collection) => {
            let Some(query) = query else {
                return false;
            };
            let fields: Vec<&str> = query.split('&').collect();
            if fields.len() != 6
                || fields[0] != "format=json"
                || fields[1] != "itemType=-attachment"
                || fields[4] != "sort=dateAdded"
                || fields[5] != "direction=desc"
            {
                return false;
            }
            let Some(limit) = fields[2].strip_prefix("limit=") else {
                return false;
            };
            let Some(start) = fields[3].strip_prefix("start=") else {
                return false;
            };
            let Ok(start) = start.parse::<usize>() else {
                return false;
            };
            (limit == "25" && start < 500 && start % 25 == 0) || (limit == "1" && start == 500)
        }
        ["users", _, "items", item] if zotero_key(item) => query == Some("format=json"),
        ["users", _, "items", item, "children"] if zotero_key(item) => {
            query == Some("format=json&itemType=attachment&limit=100")
        }
        ["users", _, "items", item, "fulltext"] if zotero_key(item) => query.is_none(),
        _ => false,
    }
}

fn zotero_key(value: &str) -> bool {
    value.len() == 8
        && value
            .bytes()
            .all(|byte| matches!(byte, b'2'..=b'9' | b'A'..=b'N' | b'P'..=b'Z'))
}

#[cfg(test)]
mod tests {
    use super::{
        allowed, allowed_request, allowed_request_with_server, install_app_secret, may_set,
        AUDIOBOOK_VOICES,
    };
    use kobo_protocol::{Credential, CredentialUse};

    #[test]
    fn shared_install_handler_acknowledges_only_durable_authorized_writes() {
        use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult, SecretValue};
        let root =
            std::env::temp_dir().join(format!("cobalt-credential-handler-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let request = DeviceRequest::SetSecret {
            name: "openai".into(),
            value: SecretValue::new("synthetic-key"),
        };
        assert_eq!(
            super::handle_install(&root, "todo", &request),
            Some(DeviceResult::Denied(DenyReason::NotDeclared))
        );
        assert!(!root.join("apps").exists());
        assert_eq!(
            super::handle_install(&root, "chat", &request),
            Some(DeviceResult::Done)
        );
        assert_eq!(
            std::fs::read(root.join("apps/chat/openai")).unwrap(),
            b"synthetic-key"
        );
        let blocked = root.join("not-a-directory");
        std::fs::write(&blocked, b"preserved").unwrap();
        assert!(matches!(
            super::handle_install(&blocked, "chat", &request),
            Some(DeviceResult::Failed(_))
        ));
        assert_eq!(std::fs::read(&blocked).unwrap(), b"preserved");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_presence_check_names_only_what_the_calling_app_may_set() {
        use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult};
        let root =
            std::env::temp_dir().join(format!("cobalt-credential-check-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let request = DeviceRequest::CheckSecrets {
            names: vec!["exa".into(), "openai".into(), "elevenlabs".into()],
        };
        // Nothing installed: an empty answer, which is a true answer.
        assert_eq!(
            super::handle_check(&root, "audiobook", &request),
            Some(DeviceResult::Secrets { present: vec![] })
        );
        install_app_secret(&root, "audiobook", "openai", "synthetic-key")
            .expect("install one credential");
        assert_eq!(
            super::handle_check(&root, "audiobook", &request),
            Some(DeviceResult::Secrets {
                present: vec!["openai".into()]
            })
        );
        // A name outside the app's reviewed list is refused, not answered.
        let nosy = DeviceRequest::CheckSecrets {
            names: vec!["openai".into(), "zotero".into()],
        };
        assert_eq!(
            super::handle_check(&root, "audiobook", &nosy),
            Some(DeviceResult::Denied(DenyReason::PolicyRejected))
        );
        // Another app asking about the same installed secret is refused too:
        // presence of somebody else's credential is not its business.
        let theirs = DeviceRequest::CheckSecrets {
            names: vec!["openai".into()],
        };
        assert_eq!(
            super::handle_check(&root, "zotero-reader", &theirs),
            Some(DeviceResult::Denied(DenyReason::PolicyRejected))
        );
        // Requests for other services fall through.
        let other = DeviceRequest::ReadBattery;
        assert_eq!(super::handle_check(&root, "audiobook", &other), None);
        // An app may ask after its own server-bound account, and only its own.
        let account = DeviceRequest::CheckSecrets {
            names: vec!["readeck".into()],
        };
        assert_eq!(
            super::handle_check(&root, "readeck", &account),
            Some(DeviceResult::Secrets { present: vec![] })
        );
        assert_eq!(
            super::handle_check(&root, "post", &account),
            Some(DeviceResult::Denied(DenyReason::PolicyRejected))
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_key_set_from_the_computer_counts_as_present_wherever_a_request_would_find_it() {
        use kobo_protocol::{DeviceRequest, DeviceResult};
        let root = std::env::temp_dir().join(format!(
            "cobalt-credential-check-owner-{}",
            std::process::id()
        ));
        let _ignored = std::fs::remove_dir_all(&root);
        std::fs::create_dir(&root).unwrap();
        let request = DeviceRequest::CheckSecrets {
            names: vec!["exa".into(), "openai".into(), "elevenlabs".into()],
        };
        // `kobo secret set` writes the owner-wide file with a trailing newline
        // and leaves no copy under the app.
        std::fs::write(root.join("openai"), b"sk-owner\n").unwrap();
        std::fs::write(root.join("elevenlabs"), b"xi-owner\n").unwrap();
        // A file of nothing but whitespace is not a key to a request, so it is
        // not one to the check either.
        std::fs::write(root.join("exa"), b" \n").unwrap();
        assert_eq!(
            super::handle_check(&root, "audiobook", &request),
            Some(DeviceResult::Secrets {
                present: vec!["openai".into(), "elevenlabs".into()]
            })
        );
        // A link is never followed by a request, so it never counts here.
        // Making one on Windows needs a privilege, so only Unix plants it.
        std::fs::remove_file(root.join("exa")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("openai"), root.join("exa")).unwrap();
        install_app_secret(&root, "audiobook", "exa", "typed-on-the-reader")
            .expect("install the app's own copy");
        assert_eq!(
            super::handle_check(&root, "audiobook", &request),
            Some(DeviceResult::Secrets {
                present: vec!["exa".into(), "openai".into(), "elevenlabs".into()]
            }),
            "the app's own copy counts, ahead of the link beside it"
        );
        std::fs::remove_file(root.join("apps/audiobook/exa")).unwrap();
        assert_eq!(
            super::handle_check(&root, "audiobook", &request),
            Some(DeviceResult::Secrets {
                present: vec!["openai".into(), "elevenlabs".into()]
            })
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn apps_can_install_only_the_credentials_their_policy_consumes() {
        assert!(may_set("zotero-reader", "zotero"));
        assert!(may_set("chat", "anthropic"));
        assert!(may_set("audiobook", "elevenlabs"));
        assert!(may_set("lichess", "lichess"));
        assert!(!may_set("zotero-reader", "openai"));
        assert!(!may_set("lichess", "zotero"));
        assert!(!may_set("other", "zotero"));
    }

    #[test]
    fn app_entered_credentials_are_written_only_under_the_verified_app() {
        let root =
            std::env::temp_dir().join(format!("kobo-policy-app-secrets-{}", std::process::id()));
        let _ignored = std::fs::remove_dir_all(&root);
        install_app_secret(&root, "chat", "openai", "chat-key").expect("chat credential");
        install_app_secret(&root, "audiobook", "openai", "audio-key")
            .expect("audiobook credential");
        assert_eq!(
            std::fs::read(root.join("apps/chat/openai")).expect("chat value"),
            b"chat-key"
        );
        assert_eq!(
            std::fs::read(root.join("apps/audiobook/openai")).expect("audiobook value"),
            b"audio-key"
        );
        assert!(!root.join("openai").exists());
        let _ignored = std::fs::remove_dir_all(root);
    }

    // Symlink fixtures need Unix semantics.
    #[cfg(unix)]
    #[test]
    fn app_identity_and_symlink_boundaries_fail_closed() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!(
            "kobo-policy-app-secret-links-{}",
            std::process::id()
        ));
        let outside = std::env::temp_dir().join(format!(
            "kobo-policy-app-secret-outside-{}",
            std::process::id()
        ));
        let _ignored = std::fs::remove_dir_all(&root);
        let _ignored = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(root.join("apps")).expect("apps");
        std::fs::create_dir_all(&outside).expect("outside");
        symlink(&outside, root.join("apps/chat")).expect("app link");
        assert!(
            install_app_secret(&root, "chat", "openai", "not-written").is_err(),
            "an app namespace symlink was followed"
        );
        assert!(
            install_app_secret(&root, "../audiobook", "openai", "not-written").is_err(),
            "a caller selected another namespace"
        );
        assert!(!outside.join("openai").exists());
        let _ignored = std::fs::remove_dir_all(root);
        let _ignored = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn chat_credentials_are_bound_to_their_exact_service() {
        let openai = Credential::bearer("openai");
        assert!(allowed(
            "chat",
            &openai,
            "https://api.openai.com/v1/chat/completions",
            CredentialUse::Fetch
        ));
        for (app, url) in [
            ("other", "https://api.openai.com/v1/chat/completions"),
            (
                "chat",
                "https://api.openai.com.attacker.invalid/v1/chat/completions",
            ),
            ("chat", "https://attacker.invalid/collect"),
        ] {
            assert!(!allowed(app, &openai, url, CredentialUse::Fetch));
        }
    }

    /// This is the second of two places that name Gemini's exact endpoint --
    /// `examples/chat/src/conversation.rs` is the other -- and the two went
    /// out of sync once already: the application moved to a current model
    /// after Google retired `gemini-2.0-flash`, this allowlist did not, and
    /// every Gemini request was refused as though no key were installed. This
    /// does not close the gap (this crate cannot depend on an application to
    /// compare against), but it does mean an edit to the URL on just one side
    /// fails a test instead of shipping silently.
    #[test]
    fn gemini_credentials_are_bound_to_the_current_model_endpoint() {
        let gemini = Credential::in_header("gemini", "x-goog-api-key");
        assert!(allowed(
            "chat",
            &gemini,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.6-flash:generateContent",
            CredentialUse::Fetch
        ));
        for url in [
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:generateContent",
            "https://generativelanguage.googleapis.com.attacker.invalid/v1beta/models/gemini-3.6-flash:generateContent",
            "https://attacker.invalid/collect",
        ] {
            assert!(!allowed("chat", &gemini, url, CredentialUse::Fetch));
        }
    }

    #[test]
    fn audiobook_credentials_are_bound_to_exact_provider_requests() {
        let requests = [
            (
                Credential::in_header("exa", "x-api-key"),
                "https://api.exa.ai/agent/runs".to_owned(),
            ),
            (
                Credential::bearer("openai"),
                "https://api.openai.com/v1/responses".to_owned(),
            ),
        ];
        let voices = AUDIOBOOK_VOICES.map(|voice| {
            (
                Credential::in_header("elevenlabs", "xi-api-key"),
                format!(
                    "https://api.elevenlabs.io/v1/text-to-speech/{voice}?output_format=mp3_44100_128"
                ),
            )
        });
        for (credential, url) in requests.into_iter().chain(voices) {
            assert!(allowed(
                "audiobook",
                &credential,
                &url,
                CredentialUse::Fetch
            ));
            assert!(!allowed("chat", &credential, &url, CredentialUse::Fetch));
            assert!(!allowed(
                "audiobook",
                &credential,
                "https://attacker.invalid/collect",
                CredentialUse::Fetch
            ));
        }
        let elevenlabs = Credential::in_header("elevenlabs", "xi-api-key");
        for url in [
            "https://api.elevenlabs.io/v1/text-to-speech/AAAAAAAAAAAAAAAAAAAA?output_format=mp3_44100_128",
            "https://api.elevenlabs.io/v1/text-to-speech/JBFqnCBsd6RMkjVDRZzb?output_format=mp3_22050_32",
            "https://api.elevenlabs.io.attacker.invalid/v1/text-to-speech/JBFqnCBsd6RMkjVDRZzb?output_format=mp3_44100_128",
        ] {
            assert!(!allowed(
                "audiobook",
                &elevenlabs,
                url,
                CredentialUse::Fetch
            ));
        }
    }

    #[test]
    fn store_app_credentials_are_bound_to_their_request_shapes() {
        let requests = [
            (
                "calibre-web",
                Credential::basic("calibre"),
                "https://books.example/opds",
                CredentialUse::Fetch,
            ),
            (
                "habits",
                Credential::in_header("habitica", "X-Api-Key"),
                "https://habitica.com/api/v3/tasks/user",
                CredentialUse::Fetch,
            ),
            (
                "homepanel",
                Credential::bearer("homeassistant"),
                "https://home.example/api/template",
                CredentialUse::Post,
            ),
            (
                "kitchencard",
                Credential::bearer("mealie"),
                "https://mealie.example/api/recipes?perPage=24&page=1",
                CredentialUse::Fetch,
            ),
            (
                "kitchencard",
                Credential::bearer("mealie"),
                "https://mealie.example/api/recipes/lemon-chickpeas",
                CredentialUse::Fetch,
            ),
            (
                "needles",
                Credential::basic("ravelry"),
                "https://api.ravelry.com/people/me/library/list.json",
                CredentialUse::Fetch,
            ),
            (
                "panels",
                Credential::basic("komga"),
                "https://komga.local/opds/v1.2/catalog",
                CredentialUse::Fetch,
            ),
            (
                "post",
                Credential::bearer("hermes-post"),
                "https://letters.example/replies",
                CredentialUse::Post,
            ),
            (
                "readlater",
                Credential::bearer("wallabag"),
                "https://read.example/api/entries.json?detail=metadata&perPage=50&page=1&archive=0",
                CredentialUse::Fetch,
            ),
            (
                "readlater",
                Credential::bearer("wallabag"),
                "https://read.example/api/entries/7.json",
                CredentialUse::Fetch,
            ),
            (
                "rss-miniflux",
                Credential::in_header("miniflux", "X-Auth-Token"),
                "https://feeds.example/v1/entries?status=unread&limit=100&order=published_at&direction=desc",
                CredentialUse::Fetch,
            ),
        ];
        for (app, credential, url, usage) in requests {
            assert!(allowed(app, &credential, url, usage), "{app}: {url}");
            assert!(
                !allowed("other", &credential, url, usage),
                "another app used {app}'s credential"
            );
        }
    }

    #[test]
    fn the_library_sends_only_its_own_account_to_a_catalog() {
        // An owner-installed account has no saved server to hold it to, so
        // the catalog address is whatever the application was pointed at.
        // The name is then the only thing between that address and every
        // other key on the reader.
        let catalog = "https://books.example/opds";
        assert!(allowed(
            "calibre-web",
            &Credential::basic("calibre"),
            catalog,
            CredentialUse::Fetch
        ));
        for other in ["openai", "anthropic", "lichess", "komga", "homeassistant"] {
            assert!(
                !allowed(
                    "calibre-web",
                    &Credential::basic(other),
                    catalog,
                    CredentialUse::Fetch
                ),
                "the library sent the {other} key to a catalog"
            );
        }
    }

    #[test]
    fn readlater_patches_only_entry_flags() {
        let credential = Credential::bearer("wallabag");
        let url = "https://read.example/api/entries/7.json";
        for body in [
            r#"{"archive":1}"#,
            r#"{"archive":0}"#,
            r#"{"starred":1}"#,
            r#"{"starred":0}"#,
        ] {
            assert!(
                allowed_request(
                    "readlater",
                    &credential,
                    url,
                    CredentialUse::Patch,
                    Some(body),
                    Some("application/json")
                ),
                "{body}"
            );
        }
        for body in [
            r#"{"title":"overwrite"}"#,
            r#"{"archive":1,"star":1}"#,
            r#"{"archive":2}"#,
        ] {
            assert!(
                !allowed_request(
                    "readlater",
                    &credential,
                    url,
                    CredentialUse::Patch,
                    Some(body),
                    Some("application/json")
                ),
                "{body}"
            );
        }
        assert!(!allowed_request(
            "readlater",
            &credential,
            "https://read.example/api/entries.json?detail=metadata",
            CredentialUse::Patch,
            Some(r#"{"starred":1}"#),
            None
        ));
        assert!(allowed_request_with_server(
            "readlater",
            &credential,
            url,
            CredentialUse::Patch,
            Some(r#"{"archive":1}"#),
            Some("application/json"),
            Some("https://read.example")
        ));
        assert!(!allowed_request_with_server(
            "readlater",
            &credential,
            url,
            CredentialUse::Patch,
            Some(r#"{"title":"x"}"#),
            Some("application/json"),
            Some("https://read.example")
        ));
    }

    #[test]
    fn server_bound_wallabag_stays_on_its_server_and_routes() {
        let credential = Credential::bearer("wallabag");
        let server = "https://read.example";
        assert!(allowed_request_with_server(
            "readlater",
            &credential,
            "https://read.example/api/entries.json?detail=metadata&page=1",
            CredentialUse::Fetch,
            None,
            None,
            Some(server)
        ));
        assert!(allowed_request_with_server(
            "readlater",
            &credential,
            "https://read.example/api/entries/7.json",
            CredentialUse::Post,
            None,
            None,
            Some(server)
        ));
        assert!(!allowed_request_with_server(
            "readlater",
            &credential,
            "https://other.example/api/entries/7.json",
            CredentialUse::Fetch,
            None,
            None,
            Some(server)
        ));
        assert!(!allowed_request_with_server(
            "readlater",
            &credential,
            "https://read.example/api/user.json",
            CredentialUse::Fetch,
            None,
            None,
            Some(server)
        ));
        assert!(!allowed_request_with_server(
            "readlater",
            &Credential::basic("wallabag"),
            "https://read.example/api/entries/7.json",
            CredentialUse::Fetch,
            None,
            None,
            Some(server)
        ));
    }

    #[test]
    fn store_app_credentials_reject_wrong_headers_methods_and_paths() {
        assert!(!allowed(
            "post",
            &Credential::bearer("hermes-post"),
            "http://letters.example/letters",
            CredentialUse::Fetch
        ));
        assert!(!allowed(
            "post",
            &Credential::basic("hermes-post"),
            "https://letters.example/letters",
            CredentialUse::Fetch
        ));
        assert!(!allowed(
            "readlater",
            &Credential::bearer("wallabag"),
            "https://read.example/api/users",
            CredentialUse::Fetch
        ));
        assert!(!allowed(
            "rss-miniflux",
            &Credential::in_header("miniflux", "Authorization"),
            "https://feeds.example/v1/entries?status=unread",
            CredentialUse::Fetch
        ));
        assert!(!allowed(
            "lichess",
            &Credential::bearer("lichess"),
            "https://lichess.org/api/token",
            CredentialUse::Fetch
        ));
    }

    #[test]
    fn lichess_token_is_bound_to_the_board_api_routes_the_app_uses() {
        let token = Credential::bearer("lichess");
        for url in [
            "https://lichess.org/api/account",
            "https://lichess.org/api/account/playing",
            "https://lichess.org/api/stream/event",
            "https://lichess.org/api/board/game/stream/abcdEF12",
            "https://lichess.org/api/puzzle/batch/mix?nb=32&difficulty=normal",
        ] {
            assert!(
                allowed("lichess", &token, url, CredentialUse::Fetch),
                "{url}"
            );
        }
        for body in [
            "rated=true&time=3&increment=0&variant=standard&color=random",
            "rated=true&time=3&increment=2&variant=standard&color=random",
            "rated=true&time=5&increment=0&variant=standard&color=random",
            "rated=true&time=5&increment=3&variant=standard&color=random",
            "rated=true&time=10&increment=0&variant=standard&color=random",
            "rated=true&time=10&increment=5&variant=standard&color=random",
            "rated=true&time=15&increment=10&variant=standard&color=random",
            "rated=true&time=30&increment=0&variant=standard&color=random",
            "rated=true&time=30&increment=20&variant=standard&color=random",
        ] {
            assert!(allowed_request(
                "lichess",
                &token,
                "https://lichess.org/api/board/seek",
                CredentialUse::Post,
                Some(body),
                Some("application/x-www-form-urlencoded"),
            ));
        }
        for (url, body) in [
            ("https://lichess.org/api/board/game/abcdEF12/move/e2e4", ""),
            ("https://lichess.org/api/board/game/abcdEF12/resign", ""),
            ("https://lichess.org/api/board/game/abcdEF12/abort", ""),
            (
                "https://lichess.org/api/board/game/abcdEF12/claim-victory",
                "",
            ),
            ("https://lichess.org/api/board/game/abcdEF12/draw/yes", ""),
            ("https://lichess.org/api/board/game/abcdEF12/draw/no", ""),
            ("https://lichess.org/api/challenge/abcdEF12/accept", ""),
            ("https://lichess.org/api/challenge/abcdEF12/decline", ""),
        ] {
            assert!(
                allowed_request(
                    "lichess",
                    &token,
                    url,
                    CredentialUse::Post,
                    Some(body),
                    Some("application/x-www-form-urlencoded"),
                ),
                "{url}"
            );
        }
    }

    #[test]
    fn lichess_allows_casual_seeks_and_challenges_only_with_the_apps_own_clocks() {
        let token = Credential::bearer("lichess");
        let post = |url: &str, body: &str| {
            allowed_request(
                "lichess",
                &token,
                url,
                CredentialUse::Post,
                Some(body),
                Some("application/x-www-form-urlencoded"),
            )
        };
        assert!(post(
            "https://lichess.org/api/board/seek",
            "rated=false&time=15&increment=10&variant=standard&color=random"
        ));
        assert!(post(
            "https://lichess.org/api/challenge/Reader-Two",
            "rated=false&clock.limit=600&clock.increment=5&variant=standard&color=white"
        ));
        assert!(!post(
            "https://lichess.org/api/board/seek",
            "rated=false&time=1&increment=0&variant=standard&color=random"
        ));
        assert!(!post(
            "https://lichess.org/api/challenge/Reader-Two",
            "rated=true&clock.limit=600&clock.increment=5&variant=standard&color=white"
        ));
        assert!(!post(
            "https://lichess.org/api/challenge/Reader-Two",
            "rated=false&clock.limit=600&clock.increment=5&variant=chess960&color=white"
        ));
        assert!(!post(
            "https://lichess.org/api/challenge/a/b",
            "rated=false&clock.limit=600&clock.increment=5&variant=standard&color=white"
        ));
        assert!(!post(
            "https://lichess.org/api/challenge/x",
            "rated=false&clock.limit=600&clock.increment=5&variant=standard&color=white"
        ));
    }

    #[test]
    fn lichess_policy_refuses_origin_path_method_and_body_expansion() {
        let token = Credential::bearer("lichess");
        for url in [
            "http://lichess.org/api/account",
            "https://lichess.org:8443/api/account",
            "https://lichess.org.attacker.invalid/api/account",
            "https://user@lichess.org/api/account",
            "https://lichess.org/api/token",
            "https://lichess.org/api/board/game/stream/short",
            "https://lichess.org/api/board/game/stream/abcdEF12?token=leak",
            "https://lichess.org/api/board/game/stream/%2e%2e",
        ] {
            assert!(
                !allowed("lichess", &token, url, CredentialUse::Fetch),
                "{url}"
            );
        }
        for (url, body, content_type) in [
            (
                "https://lichess.org/api/board/seek",
                "rated=true&time=10&increment=0&variant=standard&color=random&extra=1",
                "application/x-www-form-urlencoded",
            ),
            (
                "https://lichess.org/api/board/seek",
                "rated=true&time=2&increment=1&variant=standard&color=random",
                "application/x-www-form-urlencoded",
            ),
            (
                "https://lichess.org/api/board/seek",
                "rated=true&time=30&increment=20&variant=standard&color=white",
                "application/x-www-form-urlencoded",
            ),
            (
                "https://lichess.org/api/board/game/abcdEF12/move/e2e4",
                "again=1",
                "application/x-www-form-urlencoded",
            ),
            (
                "https://lichess.org/api/board/game/abcdEF12/move/e2e9",
                "",
                "application/x-www-form-urlencoded",
            ),
            (
                "https://lichess.org/api/board/game/abcdEF12/resign",
                "",
                "application/json",
            ),
        ] {
            assert!(!allowed_request(
                "lichess",
                &token,
                url,
                CredentialUse::Post,
                Some(body),
                Some(content_type),
            ));
        }
        assert!(!allowed_request(
            "other",
            &token,
            "https://lichess.org/api/account",
            CredentialUse::Fetch,
            None,
            None,
        ));
        assert!(!allowed_request(
            "lichess",
            &Credential::bearer("other"),
            "https://lichess.org/api/account",
            CredentialUse::Fetch,
            None,
            None,
        ));
    }

    #[test]
    fn zotero_key_is_bound_to_exact_read_routes() {
        let key = Credential::bearer("zotero");
        for url in [
            "https://api.zotero.org/users/12345/collections?format=json&limit=100&sort=title&direction=asc",
            "https://api.zotero.org/users/12345/collections/ABCD2345/items/top?format=json&itemType=-attachment&limit=25&start=475&sort=dateAdded&direction=desc",
            "https://api.zotero.org/users/12345/collections/ABCD2345/items/top?format=json&itemType=-attachment&limit=1&start=500&sort=dateAdded&direction=desc",
            "https://api.zotero.org/users/12345/items/EFGH6789?format=json",
            "https://api.zotero.org/users/12345/items/EFGH6789/children?format=json&itemType=attachment&limit=100",
            "https://api.zotero.org/users/12345/items/JKLM2345/fulltext",
        ] {
            assert!(allowed(
                "zotero-reader",
                &key,
                url,
                CredentialUse::Fetch
            ));
            assert!(!allowed(
                "zotero-reader",
                &key,
                url,
                CredentialUse::Post
            ));
        }
    }

    #[test]
    fn zotero_key_refuses_other_apps_credentials_and_destinations() {
        let key = Credential::bearer("zotero");
        let item = "https://api.zotero.org/users/12345/items/PAPER001?format=json";
        assert!(!allowed("other", &key, item, CredentialUse::Fetch));
        assert!(!allowed(
            "zotero-reader",
            &Credential::bearer("other"),
            item,
            CredentialUse::Fetch
        ));
        for url in [
            "http://api.zotero.org/users/12345/items/PAPER001?format=json",
            "https://api.zotero.org:8443/users/12345/items/PAPER001?format=json",
            "https://user@api.zotero.org/users/12345/items/PAPER001?format=json",
            "https://api.zotero.org.attacker.invalid/users/12345/items/PAPER001?format=json",
            "https://api.zotero.org/groups/12345/items/PAPER001?format=json",
            "https://api.zotero.org/users/name/items/PAPER001?format=json",
            "https://api.zotero.org/users/12345/items",
            "https://api.zotero.org/users/12345/items/paper001?format=json",
            "https://api.zotero.org/users/12345/items/PAPER001/file",
            "https://api.zotero.org/users/12345/items/PAPER001?format=json&key=leak",
            "https://api.zotero.org/users/12345/items/%2e%2e/fulltext",
            "https://api.zotero.org/users/12345/collections/COLL1234/items/top?format=json&itemType=-attachment&limit=100&start=0&sort=dateAdded&direction=desc",
            "https://api.zotero.org/users/12345/items/ABCD0EFG?format=json",
            "https://api.zotero.org/users/12345/items/ABCD1EFG?format=json",
            "https://api.zotero.org/users/12345/items/ABCDOEFG?format=json",
            "https://api.zotero.org//users/12345/items/ABCD2345?format=json",
        ] {
            assert!(!allowed(
                "zotero-reader",
                &key,
                url,
                CredentialUse::Fetch
            ), "accepted {url}");
        }
    }
}

#[cfg(test)]
mod update_method_tests {
    use super::*;

    #[test]
    fn existing_provider_grants_do_not_authorize_update_methods() {
        for (app, credential, url) in [
            (
                "chat",
                Credential::bearer("openai"),
                "https://api.openai.com/v1/chat/completions",
            ),
            (
                "chat",
                Credential::in_header("anthropic", "x-api-key"),
                "https://api.anthropic.com/v1/messages",
            ),
            (
                "audiobook",
                Credential::bearer("openai"),
                "https://api.openai.com/v1/responses",
            ),
            (
                "readlater",
                Credential::bearer("wallabag"),
                "https://wallabag.example/api/entries/7.json",
            ),
            (
                "homepanel",
                Credential::bearer("homeassistant"),
                "https://home.example/api/services/light/turn_on",
            ),
        ] {
            assert!(
                allowed(app, &credential, url, CredentialUse::Post),
                "existing grant for {app}"
            );
            for usage in [CredentialUse::Put, CredentialUse::Patch] {
                assert!(
                    !allowed_request(
                        app,
                        &credential,
                        url,
                        usage,
                        Some("{}"),
                        Some("application/json")
                    ),
                    "inherited {usage:?} grant for {app}"
                );
            }
        }
    }
}

/// Every request the read-later queue sends, run through the decision the
/// runtime makes.
///
/// `apps/readlater/src` builds each address and body below; they are written
/// out here rather than called because the policy crate cannot depend on an
/// application. The app's own tests pin the same strings from the other side,
/// so a request the app grows without the policy, or a policy that refuses a
/// request the app sends, fails a test on one side or the other.
#[cfg(test)]
mod readlater_queue_routes {
    use super::*;

    const BAG: &str = "https://bag.example";
    const LINKS: &str = "https://links.example";
    const READ: &str = "https://read.example:8443/library";
    const BOOKMARK: &str = "0123456789ABCDEFGH";
    const DOCUMENT: &str = "01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8";

    fn read(app: &str, credential: &Credential, url: &str, server: Option<&str>) -> bool {
        allowed_request_with_server(
            app,
            credential,
            url,
            CredentialUse::Fetch,
            None,
            None,
            server,
        )
    }

    fn write(
        app: &str,
        credential: &Credential,
        url: &str,
        body: &str,
        server: Option<&str>,
    ) -> bool {
        allowed_request_with_server(
            app,
            credential,
            url,
            CredentialUse::Patch,
            Some(body),
            Some("application/json"),
            server,
        )
    }

    #[test]
    fn every_list_and_article_the_queue_reads_is_allowed() {
        let wallabag = Credential::bearer("wallabag");
        for (starred, archived) in [(0, 0), (1, 0), (0, 1)] {
            let url = format!(
                "{BAG}/api/entries.json?detail=metadata&perPage=50&page=1&archive={archived}&starred={starred}"
            );
            assert!(read("readlater", &wallabag, &url, Some(BAG)), "{url}");
        }
        let entry = format!("{BAG}/api/entries/7.json");
        assert!(read("readlater", &wallabag, &entry, Some(BAG)));

        let linkwarden = Credential::bearer("linkwarden");
        for url in [
            format!("{LINKS}/api/v1/search?sort=0"),
            format!("{LINKS}/api/v1/archives/7?format=3"),
        ] {
            assert!(read("readlater", &linkwarden, &url, Some(LINKS)), "{url}");
        }

        let readeck = Credential::bearer("readeck");
        for filter in [
            "is_archived=false&read_status=unread&read_status=reading",
            "is_archived=false&is_marked=true",
            "is_archived=true",
        ] {
            let url = format!(
                "{READ}/api/bookmarks?limit=50&offset=0&{filter}&type=article&type=photo&sort=-created"
            );
            assert!(read("readlater", &readeck, &url, Some(READ)), "{url}");
        }
        let article = format!("{READ}/api/bookmarks/{BOOKMARK}/article");
        assert!(read("readlater", &readeck, &article, Some(READ)));

        let readwise = Credential::in_header("readwise", "Authorization");
        for place in ["new", "later", "shortlist", "archive"] {
            let url = format!("https://readwise.io/api/v3/list/?location={place}&limit=50");
            assert!(read("readlater", &readwise, &url, None), "{url}");
        }
        for url in [
            format!("https://readwise.io/api/v3/list/?id={DOCUMENT}&withHtmlContent=true"),
            "https://readwise.io/api/v2/highlights/?page_size=30".to_owned(),
        ] {
            assert!(read("readlater", &readwise, &url, None), "{url}");
        }
    }

    #[test]
    fn every_change_the_outbox_sends_is_allowed_with_the_body_it_carries() {
        let wallabag = Credential::bearer("wallabag");
        let entry = format!("{BAG}/api/entries/7.json");
        for body in [r#"{"archive":1}"#, r#"{"starred":1}"#, r#"{"starred":0}"#] {
            assert!(
                write("readlater", &wallabag, &entry, body, Some(BAG)),
                "{body}"
            );
        }

        let readeck = Credential::bearer("readeck");
        let bookmark = format!("{READ}/api/bookmarks/{BOOKMARK}");
        for body in [
            r#"{"is_archived":true}"#,
            r#"{"is_marked":true}"#,
            r#"{"is_marked":false}"#,
        ] {
            assert!(
                write("readlater", &readeck, &bookmark, body, Some(READ)),
                "{body}"
            );
        }

        let readwise = Credential::in_header("readwise", "Authorization");
        let update = format!("https://readwise.io/api/v3/update/{DOCUMENT}/");
        assert!(write(
            "readlater",
            &readwise,
            &update,
            r#"{"location":"archive"}"#,
            None
        ));
    }

    #[test]
    fn the_queue_reaches_nothing_else() {
        let readeck = Credential::bearer("readeck");
        // The content type is part of the decision, not a detail of the
        // request: a PATCH without it is refused even on a reviewed route.
        assert!(!allowed_request_with_server(
            "readlater",
            &readeck,
            &format!("{READ}/api/bookmarks/{BOOKMARK}"),
            CredentialUse::Patch,
            Some(r#"{"is_marked":true}"#),
            None,
            Some(READ),
        ));
        // Another server is another account, whichever service asked.
        for (credential, server) in [
            (Credential::bearer("readeck"), "https://other.example"),
            (Credential::bearer("linkwarden"), "https://other.example"),
            (Credential::bearer("wallabag"), "https://other.example"),
        ] {
            let url = format!("{server}/api/bookmarks/{BOOKMARK}");
            assert!(!read("readlater", &credential, &url, Some(READ)), "{url}");
        }
        // Readwise is one origin, and its token is one header.
        let readwise = Credential::in_header("readwise", "Authorization");
        for url in [
            "https://readwise.io/api/v3/list/?location=later&limit=50&withHtmlContent=true",
            "https://readwise.io/api/v3/update/abc/",
            "https://readwise.io.evil.example/api/v3/list/?location=later&limit=50",
        ] {
            assert!(!read("readlater", &readwise, url, None), "{url}");
        }
        assert!(!read(
            "readlater",
            &Credential::bearer("readwise"),
            "https://readwise.io/api/v3/list/?location=later&limit=50",
            None
        ));
        // Every one of them is refused to another application.
        for (credential, url, server) in [
            (
                Credential::bearer("readeck"),
                format!("{READ}/api/bookmarks?limit=50&offset=0&is_archived=true&type=article&type=photo&sort=-created"),
                Some(READ),
            ),
            (
                Credential::bearer("wallabag"),
                format!("{BAG}/api/entries.json?detail=metadata&perPage=50&page=1&archive=0&starred=0"),
                Some(BAG),
            ),
        ] {
            assert!(!read("other", &credential, &url, server), "{url}");
        }
    }
}
