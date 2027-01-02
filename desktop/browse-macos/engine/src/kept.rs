//! What outlives the window: cookies, and what the scripts of a site have put
//! into `localStorage`.
//!
//! The broker is told of a folder when it starts. Without one nothing is kept,
//! which is how a private window has its own. With what is in there one is
//! signed in everywhere, so nobody but the owner of the account may read it.

use crate::wire::Msg;
use kobo_page::cookies::Jar;
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub type Store = BTreeMap<Vec<u8>, Vec<u8>>;

pub struct Folder(PathBuf);

/// Pairs in one message. There may be more pairs than a message has fields.
const PAIRS: usize = 1000;

/// A name for a file that no two sites are likely to share, whatever is in
/// theirs. Whose it is stands in the file as well, and is looked at.
fn name_of(origin: &str) -> String {
    let mut h = [0xcbf2_9ce4_8422_2325_u64, 0x9e37_79b9_7f4a_7c15];
    for b in origin.bytes() {
        for x in &mut h {
            *x = (*x ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            *x ^= *x >> 31;
        }
    }
    format!("{:016x}{:016x}", h[0], h[1])
}

/// Writes all of a file or leaves the old one: a computer may be switched off
/// at any time.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    fs::rename(&new, path)
}

impl Folder {
    pub fn at(path: PathBuf) -> io::Result<Folder> {
        let mut new = DirBuilder::new();
        new.recursive(true).mode(0o700);
        new.create(path.join("storage"))?;
        Ok(Folder(path))
    }

    /// For [`Jar::read`].
    pub fn cookies(&self) -> String {
        fs::read_to_string(self.0.join("cookies")).unwrap_or_default()
    }
    pub fn keep_cookies(&self, jar: &Jar) -> io::Result<()> {
        write(&self.0.join("cookies"), jar.write().as_bytes())
    }

    fn file_of(&self, origin: &str) -> PathBuf {
        self.0.join("storage").join(name_of(origin))
    }
    /// What the scripts of a site left the last time.
    pub fn store(&self, origin: &str) -> Store {
        let mut all = Store::new();
        let Ok(file) = fs::File::open(self.file_of(origin)) else {
            return all;
        };
        let mut from = BufReader::new(file);
        while let Ok(mut m) = Msg::read(&mut from) {
            if m.bytes(0) != origin.as_bytes() {
                return Store::new();
            }
            let mut pairs = m.fields.drain(1..);
            while let (Some(k), Some(v)) = (pairs.next(), pairs.next()) {
                all.insert(k, v);
            }
        }
        all
    }
    pub fn keep_store(&self, origin: &str, all: &Store) -> io::Result<()> {
        let path = self.file_of(origin);
        if all.is_empty() {
            return match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let mut bytes = Vec::new();
        let pairs: Vec<_> = all.iter().collect();
        for some in pairs.chunks(PAIRS) {
            let mut m = Msg::new(b'k', 0).with(origin);
            for (k, v) in some {
                m = m.with(k.as_slice()).with(v.as_slice());
            }
            m.send(&mut bytes)?;
        }
        write(&path, &bytes)
    }
    /// Forgets everything that sites have left.
    pub fn clear(&self) -> io::Result<()> {
        let _ = fs::remove_file(self.0.join("cookies"));
        for file in fs::read_dir(self.0.join("storage"))? {
            fs::remove_file(file?.path())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A folder that is gone with the test.
    struct Aside(PathBuf);
    impl Aside {
        fn new(name: &str) -> Aside {
            let name = format!("smalt-{name}-{}", std::process::id());
            Aside(std::env::temp_dir().join(name))
        }
    }
    impl Drop for Aside {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_reader_is_still_signed_in_after_a_restart_and_nobody_else_can_read_why() {
        let aside = Aside::new("cookies");
        let folder = Folder::at(aside.0.clone()).unwrap();
        let mut jar = Jar::new();
        let line = "session=abc; Secure; HttpOnly; Max-Age=9999";
        jar.set("https://example.com/", line, false);
        folder.keep_cookies(&jar).unwrap();
        let text = Folder::at(aside.0.clone()).unwrap().cookies();
        let mut back = Jar::read(&text);
        assert_eq!(back.get("https://example.com/", false), "session=abc");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&aside.0.join("cookies")), 0o600);
        assert_eq!(mode(&aside.0), 0o700);
    }

    #[test]
    fn what_a_site_keeps_comes_back_to_it_alone_however_much_it_is() {
        let aside = Aside::new("storage");
        let folder = Folder::at(aside.0.clone()).unwrap();
        let all: Store = (0..5000u32)
            .map(|n| (n.to_be_bytes().to_vec(), vec![7; 3]))
            .collect();
        folder.keep_store("https://a.example", &all).unwrap();
        assert_eq!(folder.store("https://a.example"), all);
        assert!(folder.store("https://b.example").is_empty());
        // Even if two names for files were the same.
        fs::rename(
            folder.file_of("https://a.example"),
            folder.file_of("https://b.example"),
        )
        .unwrap();
        assert!(folder.store("https://b.example").is_empty());
        folder.keep_store("https://a.example", &all).unwrap();
        folder
            .keep_store("https://a.example", &Store::new())
            .unwrap();
        assert!(!folder.file_of("https://a.example").exists());
        folder.keep_store("https://a.example", &all).unwrap();
        folder.clear().unwrap();
        assert!(folder.store("https://a.example").is_empty());
    }
}
