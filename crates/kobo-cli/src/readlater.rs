//! Owner-attended Read Later sign-in: complete Wallabag's OAuth password
//! grant on the computer, where typing is easy, and deliver the resulting
//! session to the reader. The application refreshes the token itself from
//! then on; the CLI is needed again only when the refresh grant is revoked.

use std::fs;
use std::time::Duration;

const DEVICE_ROOT: &str = "/mnt/onboard/.adds/cobalt/data/readlater";
const SESSION_FILE: &str = "session.v1";
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(60);
const USAGE: &str = concat!(
    "usage: kobo readlater login --server URL --client-id ID --client-secret-file PATH \\\n                     \x20      --username EMAIL [--password-env VAR | --password-file PATH] \\\n                     \x20      ",
    crate::targets::target_choice!(),
    "\n\
                     \n\
                     Signs Read Later in to a Wallabag server. The client id and\n\
                     secret come from the server's API client management page\n\
                     (wallabag.it: Settings > API clients). The password is read\n\
                     from KOBO_WALLABAG_PASSWORD unless --password-env or\n\
                     --password-file names another source; it never appears on\n\
                     the command line. The reader renews the session itself\n\
                     after login; run this again only if the grant is revoked.\n",
    crate::targets::saved_reader_note!(),
);

#[derive(Clone)]
enum Target {
    Device(String),
    Sim,
}

pub fn command(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) {
        return super::print_command_help(USAGE);
    }
    match arguments.first().map(String::as_str) {
        Some("login") => login(&arguments[1..]),
        _ => Err(USAGE.to_owned()),
    }
}

struct Options {
    server: String,
    client_id: String,
    client_secret: String,
    username: String,
    password: String,
    target: Target,
}

/// Every flag as typed, none of them required yet. `login` requires them
/// all; `kobo connect readlater` asks for the ones that are missing.
#[derive(Default)]
struct Collected {
    server: Option<String>,
    client_id: Option<String>,
    client_secret_file: Option<String>,
    username: Option<String>,
    password_env: Option<String>,
    password_file: Option<String>,
    stdin: bool,
    target: Option<Target>,
    reader: Option<String>,
}

fn collect(arguments: &[String], readers: bool) -> Result<Collected, String> {
    let mut found = Collected::default();
    let mut rest = arguments;
    while let Some((flag, tail)) = rest.split_first() {
        let (value, tail) = match flag.as_str() {
            "--stdin" if readers && !found.stdin => {
                found.stdin = true;
                (None, tail)
            }
            "--sim" => {
                if found.target.is_some() || found.reader.is_some() {
                    return Err(USAGE.to_owned());
                }
                found.target = Some(Target::Sim);
                (None, tail)
            }
            flag if super::is_device_flag(flag) => {
                if found.target.is_some() || found.reader.is_some() {
                    return Err(USAGE.to_owned());
                }
                let (ip, tail) = tail.split_first().ok_or_else(|| USAGE.to_owned())?;
                if !super::valid_device_host(ip) {
                    return Err("device host contains unsupported characters".to_owned());
                }
                found.target = Some(Target::Device(ip.clone()));
                (None, tail)
            }
            "--reader" if readers && found.target.is_none() && found.reader.is_none() => {
                let (name, tail) = tail.split_first().ok_or_else(|| USAGE.to_owned())?;
                found.reader = Some(name.clone());
                (None, tail)
            }
            "--server"
            | "--client-id"
            | "--client-secret-file"
            | "--username"
            | "--password-env"
            | "--password-file" => {
                let (value, tail) = tail.split_first().ok_or_else(|| USAGE.to_owned())?;
                (Some(value), tail)
            }
            _ => return Err(USAGE.to_owned()),
        };
        if let Some(value) = value {
            let slot = match flag.as_str() {
                "--server" => &mut found.server,
                "--client-id" => &mut found.client_id,
                "--client-secret-file" => &mut found.client_secret_file,
                "--username" => &mut found.username,
                "--password-env" => &mut found.password_env,
                _ => &mut found.password_file,
            };
            *slot = Some(value.clone());
        }
        rest = tail;
    }
    Ok(found)
}

pub(crate) fn checked_server(server: &str) -> Result<String, String> {
    let server = server.trim().trim_end_matches('/');
    if !server.starts_with("https://")
        || !kobo_sdk::permissions::credentials::servers::valid_server(server)
    {
        return Err("the Wallabag server must be an https:// address".to_owned());
    }
    Ok(server.to_owned())
}

fn parse_options(arguments: &[String]) -> Result<Options, String> {
    let found = collect(arguments, false)?;
    let target = found.target.ok_or_else(|| USAGE.to_owned())?;
    let server = checked_server(&found.server.ok_or_else(|| USAGE.to_owned())?)?;
    let client_secret_file = found.client_secret_file.ok_or_else(|| USAGE.to_owned())?;
    Ok(Options {
        server,
        client_id: found.client_id.ok_or_else(|| USAGE.to_owned())?,
        client_secret: secret_file(&client_secret_file, "client secret")?,
        username: found.username.ok_or_else(|| USAGE.to_owned())?,
        password: password(found.password_env, found.password_file)?,
        target,
    })
}

/// `kobo connect readlater`: the same sign-in, asking at the terminal for
/// whatever was not given as a flag, and going to the saved reader when none
/// is named.
pub(crate) fn connect(arguments: &[String]) -> Result<(), String> {
    if super::wants_help(arguments) && !arguments.is_empty() {
        return super::print_command_help(USAGE);
    }
    // The Mac sends both secrets through one private pipe. Neither belongs
    // in the process list, a temporary file or an error message.
    let found = collect(arguments, true)?;
    if found.stdin
        && (found.client_secret_file.is_some()
            || found.password_file.is_some()
            || found.password_env.is_some())
    {
        return Err(USAGE.to_owned());
    }
    let destination = super::account::destination(
        found.target.map(|target| match target {
            Target::Sim => super::account::Destination::Sim,
            Target::Device(host) => super::account::Destination::Device(host),
        }),
        found.reader.as_deref(),
    )?;
    let target = match destination {
        super::account::Destination::Sim => Target::Sim,
        super::account::Destination::Device(host) => Target::Device(host),
    };
    let interactive = std::io::IsTerminal::is_terminal(&std::io::stdin());
    let missing = |flag: &str| format!("Add {flag}, or run this at a terminal to be asked.");
    let ask = |question: &str, flag: &str, given: Option<String>| match given {
        Some(value) => Ok(value),
        None if interactive => super::account::ask(question),
        None => Err(missing(flag)),
    };
    let server = checked_server(&ask(
        "Wallabag server address (for example https://app.wallabag.it): ",
        "--server URL",
        found.server,
    )?)?;
    let client_id = ask(
        "API client ID (Wallabag: Settings, API clients management): ",
        "--client-id ID",
        found.client_id,
    )?;
    if found.stdin {
        let username = found.username.ok_or_else(|| missing("--username NAME"))?;
        let (client_secret, password) = read_sign_in(std::io::stdin().lock())?;
        return sign_in(Options {
            server,
            client_id,
            client_secret,
            username,
            password,
            target,
        });
    }
    let client_secret = match found.client_secret_file {
        Some(file) => secret_file(&file, "client secret")?,
        None if interactive => super::account::hidden("API client secret: ")?
            .trim()
            .to_owned(),
        None => return Err(missing("--client-secret-file PATH")),
    };
    let username = ask("Wallabag username: ", "--username NAME", found.username)?;
    let password = if found.password_env.is_some() || found.password_file.is_some() || !interactive
    {
        password(found.password_env, found.password_file)?
    } else {
        super::account::hidden("Wallabag password: ")?
            .trim_end_matches(['\r', '\n'])
            .to_owned()
    };
    sign_in(Options {
        server,
        client_id,
        client_secret,
        username,
        password,
        target,
    })
}

pub(crate) fn read_sign_in(input: impl std::io::Read) -> Result<(String, String), String> {
    let invalid = "Enter your Wallabag client secret and password.";
    let pair: (String, String) =
        serde_json::from_reader(input.take(32_768)).map_err(|_| invalid)?;
    if pair.0.is_empty() || pair.1.is_empty() || pair.0.len() > 4096 || pair.1.len() > 4096 {
        return Err(invalid.into());
    }
    Ok(pair)
}

fn login(arguments: &[String]) -> Result<(), String> {
    sign_in(parse_options(arguments)?)
}

fn sign_in(options: Options) -> Result<(), String> {
    let Options {
        server,
        client_id,
        client_secret,
        username,
        password,
        target,
    } = options;

    if matches!(target, Target::Sim) {
        super::account::prepare_sim()?;
    }
    let body = format!(
        "grant_type=password&client_id={}&client_secret={}&username={}&password={}",
        form(&client_id),
        form(&client_secret),
        form(&username),
        form(&password),
    );
    let answer = kobo_net::post(
        &format!("{server}/oauth/v2/token"),
        body.as_bytes(),
        "application/x-www-form-urlencoded",
        None,
        &[],
        16 * 1024,
    )
    .map_err(|error| super::post::login_error("Wallabag", &server, error))?;
    let token = parse_token(&answer)
        .ok_or_else(|| "the Wallabag sign-in answer held no usable tokens (access token: maximum 512 bytes, no control characters)".to_owned())?;

    let session = format!(
        "{{\"version\":\"1\",\"server\":{},\"client_id\":{},\"client_secret\":{},\"refresh_token\":{},\"access_token\":{}}}",
        json_string(&server),
        json_string(&client_id),
        json_string(&client_secret),
        json_string(&token.refresh_token),
        json_string(&token.access_token),
    );
    match target {
        Target::Sim => {
            let root = kobo_sim::simulated_data_root("readlater");
            fs::create_dir_all(&root).map_err(|error| format!("create {root:?}: {error}"))?;
            let path = root.join(SESSION_FILE);
            fs::write(&path, session).map_err(|error| format!("write {path:?}: {error}"))?;
            println!("Signed in to {server}. Open Read Later in the simulator, or tap Check again if it is already open.");
        }
        Target::Device(host) => {
            let encoded = super::base64_encode(session.as_bytes());
            let script = format!(
                "set -eu\n\
                 root='{DEVICE_ROOT}'\n\
                 mkdir -p \"$root\"\n\
                 chmod 700 \"$root\"\n\
                 partial=\"$root/.{SESSION_FILE}.writing\"\n\
                 base64 -d > \"$partial\" <<'KOBO_READLATER_SESSION'\n\
                 {encoded}\n\
                 KOBO_READLATER_SESSION\n\
                 chmod 600 \"$partial\"\n\
                 mv -f \"$partial\" \"$root/{SESSION_FILE}\"\n\
                 sync\n"
            );
            remote(&host, &script)?;
            println!("Signed in to {server}. Open Read Later on {host}, or tap Check again if it is already open.");
        }
    }
    Ok(())
}

fn secret_file(file: &str, label: &str) -> Result<String, String> {
    let metadata = fs::symlink_metadata(file).map_err(|error| format!("read {file}: {error}"))?;
    if !metadata.file_type().is_file() || metadata.len() > 4096 {
        return Err(format!(
            "the {label} file must be a regular file no larger than 4 KiB"
        ));
    }
    let value = fs::read_to_string(file).map_err(|error| format!("read {file}: {error}"))?;
    let value = value.trim_end().to_owned();
    if value.is_empty() {
        return Err(format!("the {label} file is empty"));
    }
    Ok(value)
}

fn password(env: Option<String>, file: Option<String>) -> Result<String, String> {
    if let Some(file) = file {
        return secret_file(&file, "password");
    }
    let variable = env.unwrap_or_else(|| "KOBO_WALLABAG_PASSWORD".to_owned());
    std::env::var(&variable)
        .map_err(|_| format!("the password environment variable {variable} is not set"))
}

struct Tokens {
    access_token: String,
    refresh_token: String,
}

fn parse_token(bytes: &[u8]) -> Option<Tokens> {
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let text = |name: &str| {
        let found = value.get(name)?.as_str()?.trim();
        (!found.is_empty()).then(|| found.to_owned())
    };
    let access_token = text("access_token")?;
    if access_token.len() > kobo_protocol::MAX_APP_SECRET_BYTES
        || access_token.chars().any(char::is_control)
    {
        return None;
    }
    Some(Tokens {
        access_token,
        refresh_token: text("refresh_token")?,
    })
}

fn form(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ch if ch < ' ' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn remote(host: &str, script: &str) -> Result<(), String> {
    let output = super::run_remote_shell(&format!("root@{host}"), script, TRANSFER_TIMEOUT)
        .map_err(super::unreachable_device)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(super::unreachable_if_ssh_gave_up(
            super::remote_shell_error(
                format!(
                    "Read Later session transfer to {host} exited with {}",
                    output.status
                ),
                &output.stdout,
                &output.stderr,
            ),
            &output,
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn private_input_preserves_spaces_and_never_echoes_bad_input() {
        assert_eq!(
            super::read_sign_in(&br#"["secret"," pass "]"#[..])
                .unwrap()
                .1,
            " pass "
        );
        let words = ["--sim", "--stdin"].map(str::to_owned);
        assert!(super::collect(&words, true).unwrap().stdin);
        assert!(super::collect(&words, false).is_err());
        assert!(super::collect(&["--stdin".into(), "--stdin".into()], true).is_err());
        assert!(!super::read_sign_in(&b"private"[..])
            .unwrap_err()
            .contains("private"));
    }

    #[test]
    fn flag_like_hosts_fail_before_input_or_network() {
        let base = [
            "--server",
            "https://bag.example",
            "--client-id",
            "id",
            "--username",
            "user",
            "--client-secret-file",
            "/nonexistent",
        ]
        .map(str::to_owned)
        .to_vec();
        for flag in ["--device", "-s"] {
            for host in ["--sim", "--device", "-s", "-reader", ""] {
                for first in [false, true] {
                    let mut arguments = base.clone();
                    let index = if first { 0 } else { arguments.len() };
                    arguments.splice(index..index, [flag.to_owned(), host.to_owned()]);
                    let error = parse_options(&arguments)
                        .err()
                        .expect("invalid host rejected");
                    assert!(error.contains("device host"), "{arguments:?}: {error}");
                }
            }
        }
    }

    #[test]
    fn access_tokens_must_fit_the_runtime_record() {
        for access in ["x".repeat(513), "a\nb".to_owned(), "a\u{7f}b".to_owned()] {
            let answer = format!(
                "{{\"access_token\":{},\"refresh_token\":\"r\"}}",
                json_string(&access)
            );
            assert!(parse_token(answer.as_bytes()).is_none());
        }
        let answer = format!(
            "{{\"access_token\":\"{}\",\"refresh_token\":\"r\"}}",
            "x".repeat(512)
        );
        assert!(parse_token(answer.as_bytes()).is_some());
    }
    #[test]
    fn ambiguous_destinations_fail_before_input_is_read() {
        for flags in [
            &["--sim", "--sim"][..],
            &["--sim", "--device", "fixture"],
            &["--device", "fixture", "--sim"],
            &["--device", "fixture", "--device", "fixture"],
        ] {
            let mut arguments: Vec<String> = [
                "--server",
                "https://bag.example",
                "--client-id",
                "id",
                "--username",
                "user",
                "--client-secret-file",
                "/nonexistent",
            ]
            .iter()
            .map(|value| (*value).to_owned())
            .collect();
            arguments.extend(flags.iter().map(|value| (*value).to_owned()));
            assert_eq!(parse_options(&arguments).err().unwrap(), USAGE);
        }
    }

    use super::*;

    #[test]
    fn client_secret_is_never_accepted_as_a_command_line_value() {
        let args = [
            "--server",
            "https://wallabag.example",
            "--client-id",
            "owner",
            "--client-secret",
            "visible-in-shell-history",
            "--username",
            "owner@example.com",
            "--sim",
        ]
        .map(str::to_owned);
        let Err(error) = parse_options(&args) else {
            panic!("command-line secret was accepted")
        };
        assert!(error.contains("usage:"));
    }

    #[test]
    fn token_answers_parse_and_bad_answers_do_not() {
        let tokens =
            parse_token(br#"{"access_token":"a","refresh_token":"r","expires_in":3600}"#).unwrap();
        assert_eq!(tokens.access_token, "a");
        assert_eq!(tokens.refresh_token, "r");
        assert!(parse_token(br#"{"error":"invalid_grant"}"#).is_none());
        assert!(parse_token(b"not json").is_none());
    }

    #[test]
    fn form_values_escape_and_json_strings_quote() {
        assert_eq!(form("a b+c/d"), "a%20b%2Bc%2Fd");
        assert_eq!(form("plain-1_2.3~4"), "plain-1_2.3~4");
        assert_eq!(json_string("say \"hi\"\\"), "\"say \\\"hi\\\"\\\\\"");
        assert_eq!(json_string("line\nbreak"), "\"line\\u000abreak\"");
    }
}
