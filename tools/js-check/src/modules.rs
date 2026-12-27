//! Loads imported files from beside the file that asked for them.

use crate::paths::tidy;
use kobo_js::{Loaded, ModuleKind, Vm};
use std::path::Path;

/// Installs a loader that reads specifiers as paths relative to the referrer.
///
/// Names handed to the engine are absolute paths, so a referrer's folder can be
/// read back out of its name and no table of loaded files is needed.
pub fn install(vm: &mut Vm) {
    vm.set_module_loader(Box::new(|referrer, specifier, kind| {
        let kind = match kind {
            None => ModuleKind::JavaScript,
            Some("json") => ModuleKind::Json,
            Some("text") => ModuleKind::Text,
            Some(other) => return Err(format!("modules of type {other} are not supported")),
        };
        let folder = Path::new(referrer).parent().unwrap_or(Path::new("/"));
        let path = tidy(&folder.join(specifier));
        let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Loaded {
            name: path.to_string_lossy().into_owned(),
            source: String::from_utf8_lossy(&bytes).into_owned(),
            kind,
        })
    }));
}
