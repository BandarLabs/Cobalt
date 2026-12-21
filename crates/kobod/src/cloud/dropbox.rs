use super::{field, json, json_body, AtomicBool, Book, Error, Result, Value, MAX_LIST};

fn entries(page: &Value, books: &mut Vec<Book>) -> Result<()> {
    for item in page["entries"].as_array().ok_or(Error::Unreachable)? {
        if item[".tag"] != "file" || item["is_downloadable"] == false {
            continue;
        }
        let book = Book {
            id: field(item, "id")?.into(),
            version: field(item, "rev")?.into(),
            title: field(item, "name")?.into(),
            size: item["size"].as_u64().ok_or(Error::Unreachable)?,
        };
        if book.supported() {
            books.push(book);
        }
        if books.len() > MAX_LIST {
            return Err(Error::TooLarge);
        }
    }
    Ok(())
}

pub(super) fn list(auth: &str, cancel: &AtomicBool) -> Result<Vec<Book>> {
    let mut books = Vec::new();
    let mut url = "https://api.dropboxapi.com/2/files/list_folder";
    let mut body = json!({"path":"","recursive":true,"limit":200});
    for _ in 0..50 {
        let bytes = kobo_net::post_controlled(
            url,
            body.to_string().as_bytes(),
            "application/json",
            Some(("Authorization", auth)),
            &[],
            1024 * 1024,
            kobo_net::RequestOptions::default(),
            cancel,
        )?;
        let page = json_body(&bytes)?;
        entries(&page, &mut books)?;
        if !page["has_more"].as_bool().ok_or(Error::Unreachable)? {
            return Ok(books);
        }
        url = "https://api.dropboxapi.com/2/files/list_folder/continue";
        body = json!({"cursor":field(&page,"cursor")?});
    }
    Err(Error::TooLarge)
}

pub(super) fn download(book: &Book, auth: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let arg = json!({"path":book.id,"rev":book.version}).to_string();
    kobo_net::post_controlled(
        "https://content.dropboxapi.com/2/files/download",
        &[],
        "application/octet-stream",
        Some(("Authorization", auth)),
        &[("Dropbox-API-Arg", &arg)],
        u32::try_from(book.size).map_err(|_| Error::TooLarge)?,
        kobo_net::RequestOptions::default(),
        cancel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_supported_downloadable_books() {
        let mut books = Vec::new();
        entries(&json!({"entries":[{".tag":"folder"},{".tag":"file","is_downloadable":false},{".tag":"file","id":"a","name":"test.epub","size":16,"rev":"v1"},{".tag":"file","id":"b","name":"test.exe","size":8,"rev":"v2"}]}),&mut books).unwrap();
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].id, "a");
    }
}
