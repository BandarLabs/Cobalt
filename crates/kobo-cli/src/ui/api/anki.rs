//! Optional Anki suggestions. Take a baseline on startup or opt-in and only
//! offer new, regular files. Never import a download until the owner asks.
use super::{
    bad, failed, json, text, Arc, Machine, Path, PathBuf, Request, Response, Shared, Value,
};
use std::collections::BTreeSet;
use std::fs;

const PREFERENCE: &str = "offer-anki-downloads";

#[derive(Debug, Default)]
pub(crate) struct Watch {
    seen: Option<BTreeSet<String>>,
}

fn downloads(home: &Path) -> PathBuf {
    home.join("Downloads")
}

fn names(home: &Path) -> Result<BTreeSet<String>, Response> {
    let folder = downloads(home);
    let files = fs::read_dir(folder)
        .map_err(|_| bad("Cobalt couldn’t read the Downloads folder. Choose the file manually."))?;
    Ok(files
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            !name.starts_with('.')
                && name.rsplit_once('.').is_some_and(|(_, ext)| {
                    ext.eq_ignore_ascii_case("apkg") || ext.eq_ignore_ascii_case("colpkg")
                })
        })
        .collect())
}

impl Watch {
    pub(super) fn start(home: &Path, config: &Path) -> Self {
        let seen = if config.join(PREFERENCE).is_file() {
            names(home).ok()
        } else {
            None
        };
        Self { seen }
    }

    fn list(&self, home: &Path) -> Result<Vec<String>, Response> {
        let Some(seen) = &self.seen else {
            return Ok(vec![]);
        };
        Ok(names(home)?.difference(seen).cloned().collect())
    }
}

fn handle(machine: &Machine, body: &Value, limit: u64) -> Result<Response, Response> {
    let mut watch = machine
        .anki
        .lock()
        .map_err(|_| failed("Couldn’t check Downloads."))?;
    let pref = machine.config.join(PREFERENCE);
    match text(body, "action") {
        Some("enable") => {
            let files = names(&machine.home)?;
            fs::create_dir_all(&machine.config)
                .and_then(|()| fs::write(pref, "on"))
                .map_err(|_| failed("Couldn’t save this setting."))?;
            watch.seen = Some(files);
        }
        Some("disable") => {
            if pref.exists() {
                fs::remove_file(pref).map_err(|_| failed("Couldn’t save this setting."))?;
            }
            watch.seen = None;
        }
        Some("import" | "ignore") => {
            let name = text(body, "name").unwrap_or_default();
            // Resolve only direct children returned by this scan. The page
            // cannot supply a path or a name from before the watch started.
            if !watch.list(&machine.home)?.iter().any(|s| s == name) {
                return Err(bad("That deck is no longer available. Choose it manually."));
            }
            if body["action"] == "import" {
                let file = downloads(&machine.home).join(name);
                let upload = copy_download(machine, &file, name, limit)?;
                if let Some(seen) = &mut watch.seen {
                    seen.insert(name.to_owned());
                }
                return Ok(upload);
            }
            if let Some(seen) = &mut watch.seen {
                seen.insert(name.to_owned());
            }
        }
        Some("list") => {}
        _ => return Err(bad("Choose an Anki download action.")),
    }
    Ok(Response::ok(
        &json!({"enabled":watch.seen.is_some(),"files":watch.list(&machine.home)?}),
    ))
}

pub(super) fn change(shared: &Arc<Shared>, request: &mut Request<'_>) -> Response {
    request
        .json()
        .and_then(|body| handle(&shared.machine, &body, shared.limits.upload))
        .unwrap_or_else(|response| response)
}

fn copy_download(
    machine: &Machine,
    file: &Path,
    name: &str,
    limit: u64,
) -> Result<Response, Response> {
    use super::Malformed;
    use std::io::Read;
    let _receiving = machine
        .receiving
        .lock()
        .map_err(|_| failed("Another file is still arriving."))?;
    let refused = || bad("Choose a completed Anki download.");
    if !fs::symlink_metadata(file).is_ok_and(|m| m.is_file()) {
        return Err(refused());
    }
    let source = fs::File::open(file).map_err(|_| refused())?;
    let meta = source.metadata().map_err(|_| refused())?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(refused());
    }
    if meta.len() > limit {
        return Err(Response::malformed(Malformed::TooLarge));
    }
    let (upload, count) = super::store_upload(machine, super::safe_name(name), |dest| {
        let size =
            std::io::copy(&mut source.take(limit + 1), dest).map_err(|_| Malformed::Incomplete)?;
        if size != meta.len() {
            return Err(Malformed::Incomplete);
        }
        Ok(size)
    })?;
    Ok(super::offer_upload(machine, upload, count))
}
