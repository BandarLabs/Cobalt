//! Versioned local article data. Bodies are already extracted text, not HTML.
use crate::entry::{Entry, Tab};
use kobo_json::{ObjectBuilder, Value};

pub const LIMIT: usize = 8 * 1024 * 1024;

pub fn encode(entries: &[Entry]) -> Option<Vec<u8>> {
    let size = entries.iter().try_fold(0usize, |size, entry| {
        size.checked_add(entry.id.len())?
            .checked_add(entry.title.len())?
            .checked_add(entry.site.len())?
            .checked_add(entry.content.len())
    })?;
    if size > LIMIT {
        return None;
    }
    let items: Vec<_> = entries
        .iter()
        .map(|entry| {
            ObjectBuilder::new()
                .set("id", entry.id.clone())
                .set("title", entry.title.clone())
                .set("site", entry.site.clone())
                .set("minutes", entry.reading_time.to_string())
                .set("text", entry.content.clone())
                .set("position", entry.position.to_string())
                .set("starred", if entry.starred { "1" } else { "0" })
                .set("archived", if entry.archived { "1" } else { "0" })
                .set("list", entry.list.code())
                .build()
        })
        .collect();
    let bytes = ObjectBuilder::new()
        .set("version", "3")
        .set("items", items)
        .build()
        .to_json()
        .into_bytes();
    (bytes.len() <= LIMIT).then_some(bytes)
}

pub fn decode(bytes: &[u8]) -> Option<Vec<Entry>> {
    if bytes.len() > LIMIT {
        return None;
    }
    let value = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    // Version 1 predates flags; its articles load as unstarred and unread.
    // Version 2 predates the tab an article was fetched for, which is read
    // back from its flags.
    let version = value.get("version")?.as_str()?;
    let flags = match version {
        "1" => false,
        "2" => true,
        "3" => true,
        _ => return None,
    };
    let mut seen = std::collections::BTreeSet::new();
    value
        .get("items")?
        .as_array()?
        .iter()
        .map(|value| {
            let text = |name| value.get(name).and_then(Value::as_str);
            let id = text("id")?.to_owned();
            if !seen.insert(id.clone()) {
                return None;
            }
            let starred = flags && text("starred")? == "1";
            let archived = flags && text("archived")? == "1";
            let list = match (version, text("list")) {
                ("3", Some(code)) => Tab::decode(code)?,
                _ if archived => Tab::Archive,
                _ if starred => Tab::Starred,
                _ => Tab::Unread,
            };
            Some(Entry {
                id,
                title: text("title")?.into(),
                site: text("site")?.into(),
                reading_time: text("minutes")?.parse().ok()?,
                content: text("text")?.into(),
                position: match value.get("position") {
                    None => 0,
                    Some(value) => value.as_str()?.parse().ok()?,
                },
                starred,
                archived,
                list,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracted_text_round_trips_without_being_parsed_as_html_again() {
        let entries = vec![Entry {
            id: "0123456789ABCDEFGH".into(),
            title: "日本語".into(),
            site: "example.org".into(),
            reading_time: 5,
            position: 12,
            content: "Use <section> & preserve \"quotes\".\n\nSecond paragraph.".into(),
            starred: true,
            archived: false,
            list: Tab::Starred,
        }];
        assert_eq!(decode(&encode(&entries).unwrap()), Some(entries));
        assert!(decode(br#"{"version":"4","items":[]}"#).is_none());
        let legacy = br#"{"version":"1","items":[{"id":"7","title":"t","site":"s","minutes":"1","text":"x"}]}"#;
        let legacy = decode(legacy).unwrap();
        assert!(!legacy[0].starred && !legacy[0].archived);
        assert_eq!(legacy[0].list, Tab::Unread);
        assert!(decode(b"broken").is_none());
    }

    #[test]
    fn a_copy_from_before_tabs_existed_files_its_articles_by_their_flags() {
        let reply = br#"{"version":"2","items":[
            {"id":"1","title":"t","site":"s","minutes":"1","text":"x","position":"0","starred":"1","archived":"0"},
            {"id":"2","title":"u","site":"s","minutes":"1","text":"x","position":"0","starred":"0","archived":"1"}
        ]}"#;
        let entries = decode(reply).unwrap();
        assert_eq!(entries[0].list, Tab::Starred);
        assert_eq!(entries[1].list, Tab::Archive);
    }
}
