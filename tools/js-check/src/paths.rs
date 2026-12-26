//! Where the downloaded suites live, and how module names are formed.

use std::path::{Component, Path, PathBuf};

/// Finds a downloaded folder: the option if given, then the environment, then
/// the place this project keeps its research.
pub fn folder(option: Option<&str>, variable: &str, usual: &str) -> Result<PathBuf, String> {
    let chosen = match (option, std::env::var_os(variable)) {
        (Some(path), _) => PathBuf::from(path),
        (None, Some(path)) => PathBuf::from(path),
        (None, None) => {
            let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
            Path::new(&home)
                .join("Downloads/cobalt-research")
                .join(usual)
        }
    };
    chosen
        .canonicalize()
        .map_err(|error| format!("{}: {error}", chosen.display()))
}

/// Resolves `.` and `..` by text alone.
///
/// A module is known by its name, so two spellings of one file have to come
/// out as the same name or the file is loaded and evaluated twice. Asking the
/// file system would also follow links, which nothing here needs, and costs a
/// call for every import.
pub fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The program `/usr/bin/time` and the workers start again: this one.
pub fn this_program() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|error| format!("cannot find this program: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_spellings_of_a_module_have_one_name() {
        assert_eq!(tidy(Path::new("/a/b/./c/../d.js")), Path::new("/a/b/d.js"));
        assert_eq!(tidy(Path::new("/a/b/d.js")), Path::new("/a/b/d.js"));
    }
}
