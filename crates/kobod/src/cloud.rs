//! Book imports run outside the app. A verified app may select an index from
//! its own listing. It cannot supply a URL, remote ID, token or local path.
mod drive;
mod dropbox;
use kobo_protocol::TaskError as Error;
use ring::rand::SecureRandom as _;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

type Result<T> = std::result::Result<T, Error>;
const MAX_FILE: u32 = 64 * 1024 * 1024;
const MAX_LIST: usize = 2000;

#[derive(Clone, Copy)]
enum Provider {
    Dropbox,
    Drive,
}
impl Provider {
    fn folder(self) -> &'static str {
        match self {
            Self::Dropbox => "Dropbox",
            Self::Drive => "Google Drive",
        }
    }
    fn token_url(self) -> &'static str {
        match self {
            Self::Drive => "https://oauth2.googleapis.com/token",
            Self::Dropbox => "https://api.dropboxapi.com/oauth2/token",
        }
    }
    fn list(self, auth: &str, cancel: &AtomicBool) -> Result<Vec<Book>> {
        match self {
            Self::Drive => drive::list(auth, cancel),
            Self::Dropbox => dropbox::list(auth, cancel),
        }
    }
    fn bytes(self, book: &Book, auth: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
        match self {
            Self::Drive => drive::download(book, auth, cancel),
            Self::Dropbox => dropbox::download(book, auth, cancel),
        }
    }
}

struct Book {
    id: String,
    version: String,
    title: String,
    size: u64,
}
impl Book {
    fn file(&self) -> String {
        let (stem, ext) = self.title.rsplit_once('.').expect("checked extension");
        let title = stem
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " -_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(45)
            .collect::<String>();
        let key = format!("{}\0{}", self.id, self.version);
        let hash = ring::digest::digest(&ring::digest::SHA256, key.as_bytes());
        let suffix = hash.as_ref()[..8].iter().fold(String::new(), |mut s, n| {
            use std::fmt::Write as _;
            let _ = write!(s, "{n:02x}");
            s
        });
        format!("{} - {suffix}.{}", title.trim(), ext.to_ascii_lowercase())
    }
    fn supported(&self) -> bool {
        !self.id.is_empty()
            && !self.version.is_empty()
            && self.size > 0
            && self.size <= u64::from(MAX_FILE)
            && self.title.len() <= 512
            && !self.title.chars().any(char::is_control)
            && kobo_policy::library::Kind::from_name(&self.title)
                .is_some_and(kobo_policy::library::Kind::is_readable)
    }
    fn present(&self, dir: &Path) -> bool {
        fs::symlink_metadata(dir.join(self.file()))
            .is_ok_and(|m| m.is_file() && m.len() == self.size)
    }
    fn save(&self, dir: &Path, bytes: &[u8]) -> Result<()> {
        if !self.supported() || bytes.len() as u64 != self.size {
            return Err(Error::Unreachable);
        }
        let format = kobo_policy::library::Kind::from_name(&self.title);
        if (format == Some(kobo_policy::library::Kind::Epub) && !bytes.starts_with(b"PK\x03\x04"))
            || (format == Some(kobo_policy::library::Kind::Pdf) && !bytes.starts_with(b"%PDF-"))
        {
            return Err(Error::Denied);
        }
        let path = dir.join(self.file());
        if path.symlink_metadata().is_ok() {
            return Err(Error::Denied);
        }
        let mut nonce = [0; 8];
        ring::rand::SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| Error::Denied)?;
        let temporary = dir.join(format!(".{:016x}.part", u64::from_le_bytes(nonce)));
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .map_err(|_| Error::Denied)?;
        let result = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|_| Error::Denied)
    }
}

fn json_body(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|_| Error::Unreachable)
}
fn field<'a>(obj: &'a Value, key: &str) -> Result<&'a str> {
    obj[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::Unreachable)
}

fn escape(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

struct Session {
    provider: Provider,
    secret: PathBuf,
    library: PathBuf,
    books: Vec<Book>,
    fingerprint: Option<ring::digest::Digest>,
    access: Option<(String, std::time::Instant)>,
}
impl Session {
    // A reconnect can replace the grant while the app remains open.
    // Never reuse the previous account's list or access token.
    fn grant(&mut self) -> Result<Vec<u8>> {
        use std::io::Read as _;
        let bytes = (|| {
            if !self.secret.symlink_metadata().ok()?.is_file() {
                return None;
            }
            let mut bytes = Vec::new();
            fs::File::open(&self.secret)
                .ok()?
                .take(16385)
                .read_to_end(&mut bytes)
                .ok()?;
            (1..=16384).contains(&bytes.len()).then_some(bytes)
        })();
        let fingerprint = bytes
            .as_ref()
            .map(|b| ring::digest::digest(&ring::digest::SHA256, b));
        if self.fingerprint.as_ref().map(AsRef::as_ref) != fingerprint.as_ref().map(AsRef::as_ref) {
            self.books.clear();
            self.access = None;
            self.fingerprint = fingerprint;
        }
        bytes.ok_or(Error::NoCredential)
    }

    fn auth(&mut self, bytes: &[u8], cancel: &AtomicBool) -> Result<String> {
        if let Some((token, until)) = &self.access {
            if *until > std::time::Instant::now() {
                return Ok(token.clone());
            }
        }
        let grant = json_body(bytes).map_err(|_| Error::NoCredential)?;
        let body = format!(
            "grant_type=refresh_token&client_id={}&refresh_token={}",
            escape(field(&grant, "client")?),
            escape(field(&grant, "refresh")?)
        );
        let result = kobo_net::post_controlled(
            self.provider.token_url(),
            body.as_bytes(),
            "application/x-www-form-urlencoded",
            None,
            &[],
            16384,
            kobo_net::RequestOptions::default(),
            cancel,
        )
        .map_err(|e| {
            if e == Error::NotFound {
                Error::Unauthorized
            } else {
                e
            }
        })?;
        let json = json_body(&result)?;
        let token = format!("Bearer {}", field(&json, "access_token")?);
        let life = json["expires_in"]
            .as_u64()
            .unwrap_or(60)
            .min(3600)
            .saturating_sub(30);
        self.access = Some((
            token.clone(),
            std::time::Instant::now() + std::time::Duration::from_secs(life),
        ));
        Ok(token)
    }

    fn run(&mut self, action: &[u8], cancel: &AtomicBool) -> Result<Vec<u8>> {
        if action == b"disconnect" {
            self.access = None;
            self.books.clear();
            if let Err(e) = fs::remove_file(&self.secret) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(Error::Denied);
                }
            }
            return Ok(Vec::new());
        }
        let grant = self.grant()?;
        if action == b"status" {
            return Ok(Vec::new());
        }
        let dir = self.library.join(self.provider.folder());
        if dir.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return Err(Error::Denied);
        }
        if action == b"refresh" {
            let auth = self.auth(&grant, cancel)?;
            let mut list = self.provider.list(&auth, cancel)?;
            list.sort_by_cached_key(|b| b.title.to_lowercase());
            self.books = list;
            return Ok(self.books.len().to_string().into_bytes());
        }
        let command = std::str::from_utf8(action).map_err(|_| Error::Denied)?;
        let (verb, index) = command.split_once(' ').ok_or(Error::Denied)?;
        let index = index.parse::<usize>().map_err(|_| Error::Denied)?;
        if verb == "page" {
            let rows = self
                .books
                .iter()
                .skip(index)
                .take(4)
                .map(|b| json!([b.title, b.present(&dir)]))
                .collect::<Vec<_>>();
            return Ok(json!(rows).to_string().into_bytes());
        }
        if verb != "save" {
            return Err(Error::Denied);
        }
        let book = self.books.get(index).ok_or(Error::Denied)?;
        if book.present(&dir) {
            return Ok(Vec::new());
        }
        let auth = self.auth(&grant, cancel)?;
        let bytes = self.provider.bytes(&self.books[index], &auth, cancel)?;
        if self.grant()? != grant {
            return Err(Error::NoCredential);
        }
        let book = &self.books[index];
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Denied);
        }
        if !dir.exists() {
            fs::create_dir_all(&dir).map_err(|_| Error::Denied)?;
        }
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(Error::Denied);
        }
        book.save(&dir, &bytes)?;
        Ok(Vec::new())
    }
}

/// Bind file imports to this application and the runtime-owned library.
#[must_use]
pub fn poster(app: &str, root: &Path, library: &Path) -> Arc<kobo_policy::tasks::Poster> {
    let provider = match app {
        "dropbox" => Provider::Dropbox,
        "google-drive" => Provider::Drive,
        _ => return Arc::new(kobo_net::post_controlled),
    };
    let session = Mutex::new(Session {
        provider,
        secret: root.join(format!("cloud-{app}")),
        library: library.to_owned(),
        books: Vec::new(),
        fingerprint: None,
        access: None,
    });
    // This reserved task address never reaches DNS. No general POST or
    // arbitrary header forwarding is needed by either shelf.
    Arc::new(
        move |url, body, kind, credential, headers, limit, _, cancel| {
            if url != "https://books.cobalt.invalid/v1"
                || kind != "text/plain"
                || credential.is_some()
                || !headers.is_empty()
                || body.len() > 64
            {
                return Err(Error::Denied);
            }
            let mut session = session.lock().map_err(|_| Error::Denied)?;
            let response = session.run(body, cancel);
            if matches!(response, Err(Error::Unauthorized)) {
                session.access = None;
            }
            let bytes = response?;
            if bytes.len() > limit as usize {
                return Err(Error::TooLarge);
            }
            Ok(bytes)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_book() -> Book {
        Book {
            id: "id:1".into(),
            version: "1".into(),
            title: "../../Folder/雪.txt".into(),
            size: 4,
        }
    }
    #[test]
    fn save_is_bounded_to_one_folder_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("cobalt-test-inbox-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut book = test_book();
        assert!(book.supported());
        assert_eq!(Path::new(&book.file()).components().count(), 1);
        assert!(!book.present(&dir));
        assert!(book.save(&dir, b"bad").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        book.save(&dir, b"read").unwrap();
        assert!(book.present(&dir));
        assert!(book.save(&dir, b"edit").is_err());
        assert_eq!(fs::read(dir.join(book.file())).unwrap(), b"read");
        book.version = "2".into();
        assert!(!book.present(&dir));
        book.size = u64::from(MAX_FILE) + 1;
        assert!(!book.supported());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn post_is_bound_to_the_inbox_and_never_echoes_the_grant() {
        let root = std::env::temp_dir().join(format!("cobalt-test-grant-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let post = poster("dropbox", &root, &root);
        let send = |url: &str, body: &[u8]| {
            post(
                url,
                body,
                "text/plain",
                None,
                &[],
                512,
                kobo_net::RequestOptions::default(),
                &AtomicBool::new(false),
            )
        };
        let local = "https://books.cobalt.invalid/v1";
        assert_eq!(send(local, b"status"), Err(Error::NoCredential));
        fs::write(root.join("cloud-dropbox"), "fake-token").unwrap();
        assert_eq!(send(local, b"status"), Ok(vec![]));
        assert_eq!(send(local, b"page 0"), Ok(b"[]".to_vec()));
        assert_eq!(
            send("https://example.org/", b"disconnect"),
            Err(Error::Denied)
        );
        assert!(root.join("cloud-dropbox").exists());
        assert_eq!(send(local, b"disconnect"), Ok(vec![]));
        assert_eq!(send(local, b"status"), Err(Error::NoCredential));
        fs::remove_dir_all(root).unwrap();
    }
}
