//! Read-only imports from one top-level Cobalt folder in My Drive.
use super::{escape, field, json_body, AtomicBool, Book, Error, Result, Value, MAX_LIST};
use std::collections::{HashSet, VecDeque};

const FILES: &str = "https://www.googleapis.com/drive/v3/files";
const FOLDER: &str = "application/vnd.google-apps.folder";

fn get(url: &str, max: u32, auth: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    kobo_net::fetch_from_controlled(
        url,
        0,
        max,
        Some(("Authorization", auth)),
        &[],
        kobo_net::RequestOptions::default(),
        cancel,
    )
}

fn id(item: &Value) -> Result<&str> {
    let value = field(item, "id")?;
    if value.len() > 256
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(Error::Unreachable);
    }
    Ok(value)
}

fn query(parent: &str, token: &str) -> String {
    let mut search = format!("'{parent}' in parents and trashed = false");
    if parent == "root" {
        use std::fmt::Write as _;
        let _ = write!(search, " and name = 'Cobalt' and mimeType = '{FOLDER}'");
    }
    let fields = escape("nextPageToken,incompleteSearch,files(id,name,mimeType,size,version)");
    let mut url = format!(
        "{FILES}?spaces=drive&pageSize=100&fields={fields}&q={}",
        escape(&search)
    );
    if !token.is_empty() {
        url.push_str("&pageToken=");
        url.push_str(&escape(token));
    }
    url
}

fn scan(mut page: impl FnMut(&str) -> Result<Value>) -> Result<Vec<Book>> {
    let mut books = Vec::new();
    let mut todo = VecDeque::from(["root".to_owned()]);
    let mut seen = HashSet::from(["root".to_owned()]);
    let mut remaining = 50;
    while let Some(parent) = todo.pop_front() {
        let mut token = String::new();
        loop {
            if remaining == 0 {
                return Err(Error::TooLarge);
            }
            remaining -= 1;
            let data = page(&query(&parent, &token))?;
            if data["incompleteSearch"] == true {
                return Err(Error::Unreachable);
            }
            for item in data["files"].as_array().ok_or(Error::Unreachable)? {
                let mime = field(item, "mimeType")?;
                if mime == FOLDER {
                    if parent == "root" && item["name"] != "Cobalt" {
                        continue;
                    }
                    let folder = id(item)?;
                    if seen.insert(folder.to_owned()) {
                        todo.push_back(folder.to_owned());
                    }
                    if parent == "root" && todo.len() > 1 {
                        return Err(Error::NotFound);
                    }
                    if todo.len() > 50 {
                        return Err(Error::TooLarge);
                    }
                } else if parent != "root" && !mime.starts_with("application/vnd.google-apps.") {
                    let Some(size) = item["size"].as_str().and_then(|v| v.parse().ok()) else {
                        continue;
                    };
                    let book = Book {
                        id: id(item)?.to_owned(),
                        title: field(item, "name")?.to_owned(),
                        version: field(item, "version")?.to_owned(),
                        size,
                    };
                    if book.supported() {
                        books.push(book);
                    }
                    if books.len() > MAX_LIST {
                        return Err(Error::TooLarge);
                    }
                }
            }
            if data["nextPageToken"].is_null() {
                break;
            }
            field(&data, "nextPageToken")?.clone_into(&mut token);
        }
        if parent == "root" && todo.is_empty() {
            return Err(Error::NotFound);
        }
    }
    Ok(books)
}

pub(super) fn list(auth: &str, cancel: &AtomicBool) -> Result<Vec<Book>> {
    scan(|url| json_body(&get(url, 1024 * 1024, auth, cancel)?))
}

pub(super) fn download(book: &Book, auth: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let path = format!("{FILES}/{}", book.id);
    let max = u32::try_from(book.size).map_err(|_| Error::TooLarge)?;
    let bytes = get(&format!("{path}?alt=media"), max, auth, cancel)?;
    // A same-size edit during download must not be filed as an older version.
    let current = json_body(&get(
        &format!("{path}?fields=version%2Ctrashed"),
        4096,
        auth,
        cancel,
    )?)?;
    if current["trashed"] != false || current["version"] != book.version {
        return Err(Error::Unreachable);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_root_required_and_no_shortcut_traversal() {
        let folder = json!({"id":"d_1","name":"Cobalt","mimeType":FOLDER});
        assert!(matches!(
            scan(|_| Ok(json!({"files":[]}))),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            scan(|_| Ok(json!({"files":[folder, {"id":"d_2","name":"Cobalt","mimeType":FOLDER}]}))),
            Err(Error::NotFound)
        ));
        assert!(id(&json!({"id":"a/../b?"})).is_err());
        let mut pages = [
            json!({"files":[folder]}),
            json!({"nextPageToken":"abc+=&","files":[{"mimeType":"application/vnd.google-apps.shortcut"}, {"mimeType":FOLDER,"id":"nested"}]}),
            json!({"files":[]}),
            json!({"files":[{"mimeType":"text/plain","id":"f","version":"18","name":"Book.txt","size":"4"}]}),
        ].into_iter();
        let mut urls = Vec::new();
        let books = scan(|url| {
            urls.push(url.to_owned());
            Ok(pages.next().unwrap())
        })
        .unwrap();
        assert!(urls[0].contains("%27Cobalt%27"));
        assert!(urls[1].contains("%27d_1%27"));
        assert!(urls[2].ends_with("&pageToken=abc%2B%3D%26"));
        assert!(urls[3].contains("%27nested%27"));
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].version, "18");
    }
}
