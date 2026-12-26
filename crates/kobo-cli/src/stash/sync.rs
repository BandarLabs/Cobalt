//! Merge a durable snapshot of Stash's queue, then mirror the folder.
//! No device-supplied path is used to discover or open a file.
use super::{remote, Manifest, Target};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::Path;

const KEY: &str = "stash-pending-v1";

// The existing body digest is for incremental transfers. It deliberately
// excludes front matter, which is exactly what a sync must protect.
fn source(root: &Path, path: &str, raw: &str) -> String {
    let mut bytes = root.as_os_str().as_encoded_bytes().to_vec();
    bytes.push(0);
    bytes.extend_from_slice(path.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(raw.as_bytes());
    kobo_net::sha256::hex_digest(&bytes)
}

// Keep the revision across identical pushes. If a note goes A -> B -> A
// before the reader reopens, the first A's edit must not apply to the second.
pub(super) fn revision(root: &Path, path: &str, raw: &str, previous: Option<&str>) -> String {
    let hash = source(root, path, raw);
    match previous {
        Some(old) if matches_source(old, &hash) => old.to_owned(),
        Some(old) if !old.is_empty() => {
            let generation = kobo_net::sha256::hex_digest(old.as_bytes());
            format!("{hash}.{}", &generation[..16])
        }
        _ => hash,
    }
}

fn matches_source(revision: &str, hash: &str) -> bool {
    revision.split('.').next() == Some(hash)
}

// The committed queue is the only record of the reader's changes.
fn snapshot(target: &Target) -> Result<Vec<u8>, String> {
    let limit = kobo_sdk::MAX_STORE_VALUE;
    let bytes = match target {
        Target::Sim => {
            let file = kobo_sim::simulated_state_root("stash").join(KEY);
            match fs::symlink_metadata(&file) {
                Ok(m) if m.is_file() && m.len() <= limit as u64 => {
                    fs::read(file).map_err(|e| e.to_string())?
                }
                Ok(_) => return Err("Invalid Stash queue file".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
                Err(e) => return Err(e.to_string()),
            }
        }
        Target::Device(host) => {
            let script = format!("set -eu\nfile=/mnt/onboard/.adds/cobalt/state/stash/{KEY}\ntest ! -L \"$file\"\nif test -e \"$file\"; then test -f \"$file\" && test -s \"$file\" || exit 1\nhead -c {} \"$file\"\nfi\n", limit+1);
            let output = remote(host, &script)?;
            if output.stdout.is_empty() {
                return Ok(vec![]);
            }
            output.stdout
        }
    };
    if bytes.is_empty() || bytes.len() > limit {
        return Err("Invalid Stash queue size".into());
    }
    Ok(bytes)
}

struct Change {
    path: String,
    before: String,
    after: String,
    details: String,
}

#[derive(Default)]
pub(super) struct Plan {
    snapshot: Vec<u8>,
    changes: Vec<Change>,
    conflicts: Vec<String>,
}

pub(super) fn plan(
    root: &Path,
    notes: &mut [(String, String)],
    existing: &Manifest,
    target: &Target,
) -> Result<Plan, String> {
    prepare(root, notes, existing, snapshot(target)?)
}

fn prepare(
    root: &Path,
    notes: &mut [(String, String)],
    existing: &Manifest,
    bytes: Vec<u8>,
) -> Result<Plan, String> {
    if bytes.is_empty() {
        return Ok(Plan::default());
    }
    let invalid = "Cannot read Stash changes. No notes were written.";
    let queue: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
    let rows = queue["edits"].as_array().ok_or(invalid)?;
    let mut plan = Plan {
        snapshot: bytes,
        ..Plan::default()
    };
    let mut seen = BTreeSet::new();
    let previous: BTreeMap<_, _> = existing
        .notes
        .iter()
        .map(|n| (n.path.as_str(), n))
        .collect();
    for row in rows {
        let name = row["path"].as_str().ok_or(invalid)?;
        let read = row["read"].as_bool().ok_or(invalid)?;
        let tags = row["added_tags"]
            .as_array()
            .ok_or(invalid)?
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|s| !s.trim().is_empty() && !s.contains(char::is_control))
                    .ok_or(invalid)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !seen.insert(name) {
            return Err(invalid.into());
        }
        // Nothing else shows what a skipped change was, so each report
        // carries it. A tag-only edit's read state is not a change.
        let tag_only = row.get("tag_only").is_some_and(|v| v == true);
        let wanted = describe((!tag_only).then_some(read), &tags);
        let Ok(index) = notes.binary_search_by(|(path, _)| path.as_str().cmp(name)) else {
            plan.conflicts.push(format!(
                "{name:?} is missing or outside this folder ({wanted})"
            ));
            continue;
        };
        let (path, raw) = &mut notes[index];
        let fingerprint = source(root, path, raw);
        let Some(old) = previous
            .get(name)
            .filter(|n| matches_source(&n.source, &fingerprint))
        else {
            plan.conflicts.push(format!(
                "{path:?} changed or has no matching push ({wanted})"
            ));
            continue;
        };
        // A second sync before the app returns to the foreground may see
        // the same queue. Never replay an already reflected edit.
        let additions: Vec<_> = tags
            .into_iter()
            .filter(|tag| !old.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
            .collect();
        let toggle = (!tag_only && old.read != read).then_some(read);
        if toggle.is_none() && additions.is_empty() {
            continue;
        }
        if row["source"].as_str() != Some(old.source.as_str()) {
            plan.conflicts
                .push(format!("{path:?} was edited on an older copy ({wanted})"));
            continue;
        }

        match merge(raw, toggle, &additions) {
            Ok(after) => {
                plan.changes.push(Change {
                    path: path.clone(),
                    before: std::mem::replace(raw, after.clone()),
                    after,
                    details: describe(toggle, &additions),
                });
            }
            Err(reason) => plan.conflicts.push(format!("{path:?} {reason} ({wanted})")),
        }
    }
    Ok(plan)
}

impl Plan {
    pub(super) fn apply(&self, root: &Path, target: &Target) -> Result<(), String> {
        if !self.changes.is_empty() && snapshot(target)? != self.snapshot {
            return Err("Stash changed during sync. Run sync again.".into());
        }
        for change in &self.changes {
            replace(root, change)
                .map_err(|e| format!("Could not update {:?}: {e}", change.path))?;
            println!("Updated {:?} ({})", change.path, change.details);
        }
        Ok(())
    }

    pub(super) fn report(&self, dry: bool) -> Result<(), String> {
        if dry {
            for change in &self.changes {
                println!("Would update {:?} ({})", change.path, change.details);
            }
        }
        for reason in &self.conflicts {
            eprintln!("Skipped {reason}");
        }
        if !self.conflicts.is_empty() {
            return Err("Make the skipped changes by hand, sync again, then reopen Stash.".into());
        }
        Ok(())
    }
}

fn describe(read: Option<bool>, tags: &[&str]) -> String {
    read.map(|value| format!("read: {value}"))
        .into_iter()
        .chain(tags.iter().map(|tag| format!("+{tag:?}")))
        .collect::<Vec<_>>()
        .join(", ")
}

fn replace(root: &Path, change: &Change) -> std::io::Result<()> {
    let path = root.join(&change.path);
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("invalid note path"))?;
    let check = || {
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file()
            || path.canonicalize()? != path
            || metadata.permissions().readonly()
            || fs::read(&path)? != change.before.as_bytes()
        {
            return Err(std::io::Error::other("note changed or is read-only"));
        }
        Ok(metadata.permissions())
    };
    let permissions = check()?;
    let tmp = parent.join(format!(".{}.stash-writing", super::note_id(&change.path)));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let result = (|| {
        file.write_all(change.after.as_bytes())?;
        file.set_permissions(permissions)?;
        file.sync_all()?;
        drop(file);
        check()?;
        fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result?;
    kobo_protocol::durability::sync_directory(parent)
}

// Only edit unambiguous top-level Web Clipper fields. Keep the body,
// unrelated properties, comments, and newline style byte-for-byte.
fn merge(raw: &str, read: Option<bool>, tags: &[&str]) -> Result<String, &'static str> {
    let unsupported = "has unsupported front matter";
    let nl = if raw.starts_with("---\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = Vec::new();
    let mut tail = raw;
    let has_header = raw.starts_with(&format!("---{nl}"));
    if has_header {
        tail = &raw[3 + nl.len()..];
        while tail != "---" && !tail.starts_with(&format!("---{nl}")) {
            let (line, rest) = tail.split_once(nl).ok_or(unsupported)?;
            if line.contains(['\n', '\r']) {
                return Err(unsupported);
            }
            lines.push(line.to_owned());
            tail = rest;
        }
    } else if raw.starts_with("---") || raw.starts_with('\u{feff}') {
        return Err(unsupported);
    }
    let (mut state, mut list) = (None, None);
    for (i, line) in lines.iter().enumerate() {
        if line.is_empty() || line.starts_with([' ', '#']) {
            continue;
        }
        let (key, _) = line.split_once(':').ok_or(unsupported)?;
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_alphanumeric() || "-_ ".contains(c))
        {
            return Err(unsupported);
        }
        match key {
            "read" if state.is_none() => state = Some(i),
            "tags" if list.is_none() => list = Some(i),
            _ if matches!(key.trim(), "read" | "tags") => return Err(unsupported),
            _ => {}
        }
    }
    if let Some(i) = state {
        let old = lines[i][5..].trim();
        if !matches!(old, "true" | "false") {
            return Err(unsupported);
        }
        if let Some(value) = read {
            lines[i] = format!("read: {value}");
        }
    } else if let Some(value) = read {
        lines.push(format!("read: {value}"));
    }
    if !tags.is_empty() {
        let i = if let Some(i) = list {
            if !matches!(lines[i].trim_end(), "tags:" | "tags: []") {
                return Err(unsupported);
            }
            lines[i] = "tags:".into();
            i
        } else {
            lines.push("tags:".into());
            lines.len() - 1
        };
        let mut end = i + 1;
        while let Some(line) = lines.get(end) {
            if !line.starts_with(char::is_whitespace) || line.trim().is_empty() {
                break;
            }
            if !line.starts_with("  - ") {
                return Err(unsupported);
            }
            end += 1;
        }
        lines.splice(
            end..end,
            tags.iter()
                .map(|tag| format!("  - {}", serde_json::Value::from(*tag))),
        );
    }
    let close = if has_header {
        String::new()
    } else {
        format!("---{nl}")
    };
    Ok(format!("---{nl}{}{nl}{close}{tail}", lines.join(nl)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stash::{note_id, NoteMeta};
    use serde_json::json;

    #[test]
    fn reverting_a_note_does_not_revive_an_old_edit() {
        let root = Path::new("/notes");
        let a = revision(root, "n.md", "A", None);
        let b = revision(root, "n.md", "B", Some(&a));
        let again = revision(root, "n.md", "A", Some(&b));
        assert_ne!(a, again);
        assert_eq!(again, revision(root, "n.md", "A", Some(&again)));
        assert!(matches_source(&again, &a));
    }

    #[test]
    fn preserves_body_properties_and_crlf_and_quotes_tags() {
        let raw = "---\r\ntitle: Example # keep\r\ntags:\r\n  - old\r\nread: false\r\n---\r\n\r\nread: false\r\n";
        let next = merge(raw, Some(true), &["a: b", "a\"b"]).unwrap();
        assert_eq!(next, "---\r\ntitle: Example # keep\r\ntags:\r\n  - old\r\n  - \"a: b\"\r\n  - \"a\\\"b\"\r\nread: true\r\n---\r\n\r\nread: false\r\n");
        assert_eq!(
            super::super::split_frontmatter(&next).1,
            "\r\nread: false\r\n"
        );
        assert_eq!(
            merge("Body\n", None, &["new"]).unwrap(),
            "---\ntags:\n  - \"new\"\n---\nBody\n"
        );
        assert_eq!(
            merge("---\nread: true\n---\ntext", None, &["a"]).unwrap(),
            "---\nread: true\ntags:\n  - \"a\"\n---\ntext"
        );
    }

    #[test]
    fn leaves_ambiguous_notes_alone() {
        for raw in [
            "---\nread: false\nread: true\n---\n",
            "---\ntags: [a]\n---\n",
            "---\nmissing: end\n",
            "---\n'read': true\n---\n",
            "---\nread: maybe\n---\n",
        ] {
            assert!(merge(raw, Some(false), &["tag"]).is_err(), "{raw}");
        }
    }

    #[test]
    fn preview_uses_local_files_and_skips_conflicts_legacy_edits_and_missing_notes() {
        let root = Path::new("/vault/Clippings");
        let raw = "---\nread: false\n---\nBody";
        let path = "A.md";
        let hash = source(root, path, raw);
        let mut previous = Manifest {
            notes: vec![NoteMeta {
                id: note_id(path),
                source: hash.clone(),
                digest: String::new(),
                path: path.to_owned(),
                title: "A".into(),
                tags: vec![],
                read: false,
                created: String::new(),
                published: String::new(),
            }],
        };
        let queue = |name: &str, source: &str| {
            json!({"edits":[{"path":name,"source":source,"read":true,"added_tags":["one"]}]})
                .to_string()
                .into_bytes()
        };
        let mut notes = vec![(path.to_string(), raw.to_string())];
        for (name, fingerprint) in [("../A.md", &hash[..]), (path, ""), (path, "old")] {
            let plan = prepare(root, &mut notes, &previous, queue(name, fingerprint)).unwrap();
            assert_eq!(plan.conflicts.len(), 1);
            assert!(plan.conflicts[0].ends_with(r#"(read: true, +"one")"#));
            assert_eq!(notes[0].1, raw);
        }
        notes[0].1 = raw.replace("false", "true");
        assert_eq!(
            prepare(root, &mut notes, &previous, queue(path, &hash))
                .unwrap()
                .conflicts
                .len(),
            1
        );
        notes[0].1 = raw.to_owned();
        let plan = prepare(root, &mut notes, &previous, queue(path, &hash)).unwrap();
        assert_eq!(plan.changes.len(), 1);
        assert_eq!(notes[0].1, "---\nread: true\ntags:\n  - \"one\"\n---\nBody");
        previous.notes[0].source = source(root, path, &notes[0].1);
        previous.notes[0].read = true;
        previous.notes[0].tags.push("One".into());
        let replay = prepare(root, &mut notes, &previous, queue(path, &hash)).unwrap();
        assert!(replay.changes.is_empty() && replay.conflicts.is_empty());
        assert!(prepare(
            root,
            &mut notes,
            &previous,
            br#"{"edits":[{"path":"A.md"}]}"#.to_vec()
        )
        .is_err());
    }

    #[test]
    fn replace_rechecks_the_file_and_preserves_permissions() {
        let root = super::super::tests::fixture().canonicalize().unwrap();
        let path = root.join("Stash/Alpha.md");
        let change = Change {
            path: "Stash/Alpha.md".into(),
            before: fs::read_to_string(&path).unwrap(),
            after: "New".into(),
            details: String::new(),
        };
        fs::write(&path, "Concurrent change").unwrap();
        assert!(replace(&root, &change).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "Concurrent change");
        fs::write(&path, &change.before).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        replace(&root, &change).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "New");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            std::os::unix::fs::symlink(&path, root.join("alias.md")).unwrap();
            assert_eq!(super::super::collect_notes(&root).unwrap().len(), 2);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
