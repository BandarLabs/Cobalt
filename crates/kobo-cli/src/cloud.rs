//! Browser sign-in for public desktop clients. Only the reader retains the grant.
use super::account::{self, Destination, Holding, Install};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

struct Provider {
    id: &'static str,
    key: &'static str,
    authorize: &'static str,
    token: &'static str,
    port: u16,
    options: &'static str,
}

fn provider(app: &str) -> Option<Provider> {
    match app {
        "dropbox" => Some(Provider {
            id: "dropbox",
            key: option_env!("COBALT_DROPBOX_APP_KEY").unwrap_or(""),
            authorize: "https://www.dropbox.com/oauth2/authorize",
            token: "https://api.dropboxapi.com/oauth2/token",
            port: 43781,
            options: "token_access_type=offline&scope=files.metadata.read%20files.content.read",
        }),
        "google-drive" => Some(Provider {
            id: "google-drive",
            key: option_env!("COBALT_GOOGLE_CLIENT_ID").unwrap_or(""),
            authorize: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            port: 0,
            options: "access_type=offline&prompt=consent&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fdrive.readonly",
        }),
        _ => None,
    }
}

pub(crate) fn supported(app: &str) -> bool {
    provider(app).is_some()
}

fn nonce() -> Result<String, String> {
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Cannot start a secure sign-in.")?;
    Ok(url64(&bytes))
}

fn url64(bytes: &[u8]) -> String {
    super::base64_encode(bytes)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

fn escape(text: &str) -> String {
    use std::fmt::Write as _;
    let mut output = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            output.push(char::from(b));
        } else {
            let _ = write!(output, "%{b:02X}");
        }
    }
    output
}

fn unescape(input: &str) -> Option<String> {
    let mut bytes = input.bytes();
    let mut result = Vec::new();
    while let Some(b) = bytes.next() {
        result.push(match b {
            b'%' => u8::from_str_radix(
                std::str::from_utf8(&[bytes.next()?, bytes.next()?]).ok()?,
                16,
            )
            .ok()?,
            b'+' => b' ',
            v => v,
        });
    }
    String::from_utf8(result).ok()
}

fn callback(request: &str, host: &str, state: &str) -> Option<Result<String, String>> {
    let mut lines = request.lines();
    let query = lines
        .next()?
        .strip_prefix("GET /callback?")?
        .strip_suffix(" HTTP/1.1")?;
    let hosts = lines
        .filter_map(|s| s.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
        .map(|(_, v)| v.trim())
        .collect::<Vec<_>>();
    if hosts != [host] {
        return None;
    }
    let mut params = std::collections::HashMap::new();
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=')?;
        if params.insert(unescape(k)?, unescape(v)?).is_some() {
            return None;
        }
    }
    if params.get("state")? != state {
        return None;
    }
    if params.contains_key("error") {
        return Some(Err("Sign-in declined. No account changed.".into()));
    }
    let code = params.remove("code")?;
    (!code.is_empty() && !code.contains(char::is_control)).then_some(Ok(code))
}

fn listen(listener: &TcpListener, host: &str, state: &str) -> Result<String, String> {
    let until = Instant::now() + Duration::from_secs(180);
    listener
        .set_nonblocking(true)
        .map_err(|_| "Cannot listen for sign-in.")?;
    while Instant::now() < until {
        let (mut stream, _) = match listener.accept() {
            Ok(value) => value,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }
            Err(_) => return Err("Cannot receive the browser reply.".into()),
        };
        if stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .is_err()
        {
            continue;
        }
        let mut input = BufReader::new((&stream).take(8192));
        let mut request = String::new();
        while let Ok(n) = input.read_line(&mut request) {
            if n == 0 || request.ends_with("\r\n\r\n") {
                break;
            }
        }
        let result = if request.ends_with("\r\n\r\n") {
            callback(&request, host, state)
        } else {
            None
        };
        let (status, message) = match result.as_ref() {
            None => ("400 Bad Request", "This sign-in link is invalid."),
            Some(Err(_)) => ("200 OK", "Cancelled. You can close this tab."),
            Some(Ok(_)) => (
                "200 OK",
                "Return to Cobalt to check the connection. You can close this tab.",
            ),
        };
        let _=write!(stream,"HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{message}");
        if let Some(done) = result {
            return done;
        }
    }
    Err("Sign-in timed out. Try again.".into())
}

pub(crate) fn connect(app: &str, args: &[String]) -> Result<(), String> {
    let p = provider(app).ok_or("Unknown account.")?;
    let (named, reader) = match args {
        [] => (None, None),
        [flag] if flag == "--sim" => (Some(Destination::Sim), None),
        [flag, value] if flag == "--device" && super::valid_device_host(value) => {
            (Some(Destination::Device(value.clone())), None)
        }
        [flag, value] if flag == "--reader" => (None, Some(value.as_str())),
        _ => {
            return Err(format!(
                "Usage: kobo connect {app} [--reader NAME | --device HOST | --sim]"
            ))
        }
    };
    if p.key.is_empty() {
        return Err(format!(
            "This build has no {app} public client ID. See apps/{app}/README.md."
        ));
    }
    let destination = account::destination(named, reader)?;
    if destination == Destination::Sim {
        account::prepare_sim()?;
    }
    let listener = TcpListener::bind(("127.0.0.1", p.port))
        .map_err(|_| "Close any other Cobalt sign-in window and try again.")?;
    let host = listener
        .local_addr()
        .map_err(|_| "Cannot open a local sign-in window.")?
        .to_string();
    let redirect = escape(&format!("http://{host}/callback"));
    let state = nonce()?;
    let verifier = nonce()?;
    let challenge = url64(digest::digest(&digest::SHA256, verifier.as_bytes()).as_ref());
    let key = escape(p.key);
    let url=format!("{}?response_type=code&client_id={key}&redirect_uri={redirect}&code_challenge={challenge}&code_challenge_method=S256&state={state}&{}",p.authorize,p.options);
    if app == "google-drive" {
        println!("Google grants read access to all Drive files. Cobalt looks for books in the Cobalt folder at the top of My Drive and its subfolders.");
    }
    println!("Finish sign-in in your browser. Keep Cobalt open.");
    super::ui::open_in_browser(&url).map_err(|_| "Could not open the default browser.")?;
    let code = listen(&listener, &host, &state)?;
    drop(listener);
    let body=format!("grant_type=authorization_code&client_id={key}&redirect_uri={redirect}&code_verifier={verifier}&code={}",escape(&code));
    let reply = kobo_net::post(
        p.token,
        body.as_bytes(),
        "application/x-www-form-urlencoded",
        None,
        &[],
        16384,
    )
    .map_err(|_| "Sign-in exchange failed. Check the registered redirect and try again.")?;
    let json: serde_json::Value =
        serde_json::from_slice(&reply).map_err(|_| "Unexpected sign-in reply.")?;
    let refresh = json["refresh_token"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 4096 && !v.contains(char::is_control))
        .ok_or("Offline access was not granted. Reconnect and allow offline access.")?;
    let value = serde_json::json!({"client":p.key,"refresh":refresh}).to_string();
    let secret = format!("cloud-{}", p.id);
    account::deliver(
        &Install {
            app: p.id,
            secret: &secret,
            holding: Holding::Owner,
            server: "",
            value: &value,
        },
        &destination,
        &[],
    )?;
    println!("Connected. Open {app} on the reader and tap Refresh.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_callback_requires_the_right_state_and_host() {
        let reply = |s: &str| {
            callback(
                &format!("GET /callback?{s} HTTP/1.1\r\nHost: 127.0.0.1:80\r\n\r\n"),
                "127.0.0.1:80",
                "123",
            )
        };
        assert_eq!(reply("state=123&code=x%2Fy%2Bz"), Some(Ok("x/y+z".into())));
        assert_eq!(reply("state=wrong&code=test"), None);
        assert_eq!(reply("state=123&code=test&code=duplicate"), None);
        assert_eq!(reply("state=123&code=%0A"), None);
        assert!(reply("state=123&error=access_denied").unwrap().is_err());
        assert!(callback(
            "GET /callback?state=123&code=a HTTP/1.1\r\nHost: elsewhere\r\n",
            "localhost",
            "123"
        )
        .is_none());
        assert_eq!(nonce().unwrap().len(), 43);
        assert_eq!(escape("a b+/"), "a%20b%2B%2F");
    }
}
