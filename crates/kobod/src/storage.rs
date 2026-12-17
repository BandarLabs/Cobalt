//! Account for allocated blocks, including retained app versions. The shared
//! Kobo library and unclassified files remain in the volume's remainder.
use kobo_policy::storage::{Report, Usage};
use std::{collections::BTreeMap, fs, io, os::unix::fs::MetadataExt, path::Path};

fn allocated(path: &Path, budget: &mut usize, depth: u8, device: u64) -> io::Result<u64> {
    if depth == 0 || *budget == 0 {
        return Err(io::Error::other("storage scan limit"));
    }
    *budget -= 1;
    let meta = path.symlink_metadata()?;
    if meta.dev() != device || meta.is_symlink() {
        return Ok(0);
    }
    let mut bytes = meta.blocks().saturating_mul(512);
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            bytes = bytes.saturating_add(allocated(&entry?.path(), budget, depth - 1, device)?);
        }
    }
    Ok(bytes)
}

/// Count only app packages, their private shelves and saved state. Do not
/// traverse the owner's library, credentials or unrelated firmware files.
///
/// # Errors
/// A failed scan is unavailable, never a misleading partial total.
pub fn measure(root: &Path) -> io::Result<Report> {
    let (total, free) =
        kobo_abi::volume_space(root).ok_or_else(|| io::Error::other("volume unavailable"))?;
    let device = root.symlink_metadata()?.dev();

    let mut apps = BTreeMap::<String, Usage>::new();
    for area in ["apps", "bin", "data", "state"] {
        let dir = root.join(area);
        let meta = match dir.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !meta.is_dir() || meta.dev() != device {
            continue;
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let id = match area {
                "bin" if kind.is_file() => name.strip_prefix("kobo-").unwrap_or(""),
                "apps" if kind.is_dir() => name.strip_suffix(".prev").unwrap_or(&name),
                "state" | "data" if kind.is_dir() => &name,
                _ => continue,
            };
            if !kobo_protocol::valid_app_id(id)
                || matches!(id, "library" | "notices" | "app-link" | "power" | "printer")
            {
                continue;
            }
            if apps.len() >= 512 && !apps.contains_key(id) {
                return Err(io::Error::other("too many apps"));
            }
            // A large shelf must not consume another application's scan
            // allowance. Retain the depth, device and per-tree bounds.
            let mut budget = 100_000;
            let used = allocated(&entry.path(), &mut budget, 16, device)?;
            let app = apps.entry(id.to_owned()).or_default();
            let field = match area {
                "apps" if id != name => &mut app.previous,
                "apps" | "bin" => &mut app.program,
                _ => &mut app.data,
            };
            *field = field.saturating_add(used);
        }
    }
    let labels: BTreeMap<_, _> = crate::app_store::installed(root)
        .unwrap_or_default()
        .into_iter()
        .map(|a| (a.id, a.label))
        .collect();
    let mut rows = Vec::new();
    for (id, mut usage) in apps {
        usage.name = labels
            .get(&id)
            .filter(|s| !s.is_empty())
            .cloned()
            .or_else(|| crate::app_store::builtin_label(&id).map(str::to_owned))
            .unwrap_or_else(|| {
                let mut name = id.replace('-', " ");
                name[..1].make_ascii_uppercase();
                name
            });
        rows.push(usage);
    }
    rows.sort_by_key(|app| std::cmp::Reverse(app.bytes()));
    Ok(Report {
        total,
        free,
        apps: rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn joins_app_directories_without_following_links() {
        let root = std::env::temp_dir().join(format!("cobalt-usage-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for path in [
            "apps/example",
            "apps/example.prev",
            "data/example",
            "state/example",
            "data/library",
            "state/notices",
        ] {
            let dir = root.join(path);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("item"), [1; 8192]).unwrap();
        }
        std::os::unix::fs::symlink(root.join("data/library"), root.join("data/example/alias"))
            .unwrap();
        let result = measure(&root).unwrap();
        assert_eq!(result.apps.len(), 1);
        let row = &result.apps[0];
        assert!(row.program > 0 && row.previous > 0);
        assert_eq!(row.data, row.program * 2);
        assert!(result.total >= result.free);
        fs::remove_dir_all(root).unwrap();
    }
}
