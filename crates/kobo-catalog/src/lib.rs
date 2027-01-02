#![forbid(unsafe_code)]
//! First-party metadata shared by simulator and owner tooling.

use kobo_json::Value;

pub mod links;

include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

#[derive(Clone, Debug)]
pub struct App {
    pub id: String,
    pub title: String,
    pub label: String,
    pub summary: String,
    pub version: String,
    pub glyph: String,
    pub capabilities: Vec<String>,
    pub setup: Option<Value>,
    /// The kinds of file `kobo send FILE --to APP` may put on its shelf.
    /// Empty for an app that takes none.
    pub receives: Vec<Receives>,
}

/// The most one sent file may weigh, in kilobytes: the whole of an app's
/// shelf on the reader.
pub const MAX_RECEIVED_KB: u64 = 256 * 1024;

/// One kind of file an app takes from the computer.
///
/// This is read by the owner tools and nowhere else. The publishing tools
/// leave it out of the signed package and the catalog, because a reader in
/// use refuses a catalog with a field it does not know.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receives {
    /// Lowercase extensions without their dot, such as `pgn`.
    pub types: Vec<String>,
    /// What one of them is called in a sentence, such as `game file`.
    pub one: String,
    pub many: String,
    pub max_kb: u64,
    /// Whether the app keeps a single file of this kind, so that a new one
    /// takes the place of the last.
    pub keeps_one: bool,
}

impl Receives {
    fn parse(value: &Value) -> Result<Self, String> {
        let words = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .filter(|words| {
                    !words.trim().is_empty()
                        && words.len() <= 48
                        && !words.chars().any(char::is_control)
                })
                .map(str::to_owned)
                .ok_or_else(|| format!("companion needs {name}, in at most 48 characters"))
        };
        let types = value
            .get("types")
            .and_then(Value::as_array)
            .filter(|types| !types.is_empty())
            .ok_or("companion needs types")?
            .iter()
            .map(|kind| {
                kind.as_str()
                    .filter(|kind| {
                        (1..=16).contains(&kind.len())
                            && kind
                                .bytes()
                                .all(|byte| byte.is_ascii_digit() || byte.is_ascii_lowercase())
                    })
                    .map(str::to_owned)
                    .ok_or("a companion type is a lowercase extension without its dot")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let max_kb = value
            .get("max_kb")
            .and_then(Value::as_i64)
            .and_then(|kilobytes| u64::try_from(kilobytes).ok())
            .filter(|kilobytes| (1..=MAX_RECEIVED_KB).contains(kilobytes))
            .ok_or_else(|| format!("companion max_kb must be from 1 to {MAX_RECEIVED_KB}"))?;
        let keeps_one = match value.get("keep").and_then(Value::as_str) {
            Some("one") => true,
            Some("many") => false,
            _ => return Err("companion keep must be many or one".into()),
        };
        Ok(Self {
            types,
            one: words("one")?,
            many: words("many")?,
            max_kb,
            keeps_one,
        })
    }
}

impl App {
    /// The entry that takes files with this lowercase extension.
    #[must_use]
    pub fn receiving(&self, extension: &str) -> Option<&Receives> {
        self.receives
            .iter()
            .find(|receives| receives.types.iter().any(|kind| kind == extension))
    }

    /// Parses the same manifest used to publish a first-party catalog entry.
    ///
    /// # Errors
    /// Returns an explanation for malformed identity or capability metadata.
    pub fn parse(source: &str) -> Result<Self, String> {
        let value = kobo_json::parse(source).map_err(|e| e.to_string())?;
        let field = |name| {
            value
                .get(name)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| format!("app metadata needs {name}"))
        };
        let id = field("id")?;
        if id.len() > 32
            || !id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err("invalid app identity".into());
        }
        let capabilities = value
            .get("capabilities")
            .and_then(Value::as_array)
            .ok_or("app metadata needs capabilities")?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or("invalid capability".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        kobo_policy::Declared::parse(capabilities.iter().map(String::as_str))
            .map_err(|e| e.to_string())?;
        let receives = match value.get("companion") {
            None => Vec::new(),
            Some(companion) => companion
                .get("receives")
                .and_then(Value::as_array)
                .ok_or("companion needs receives")?
                .iter()
                .map(Receives::parse)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("{id}: {error}"))?,
        };
        Ok(Self {
            id,
            title: field("display_name")?,
            label: field("short_label")?,
            summary: field("summary")?,
            version: field("version")?,
            glyph: field("glyph")?,
            capabilities,
            setup: value.get("setup").cloned(),
            receives,
        })
    }
}

/// Every bundled manifest as its app wrote it.
///
/// For a caller that shows more of a manifest than [`App`] keeps. The
/// companion window draws an app's page from what the app says about itself
/// at length and what changed in its latest version, which nothing else here
/// reads, and handing over the text lets it take those without every other
/// user of an [`App`] carrying them.
#[must_use]
pub const fn sources() -> &'static [&'static str] {
    SOURCES
}

/// Catalog contents at build time, sorted by application identity.
///
/// # Errors
/// Refuses malformed or duplicate entries instead of silently omitting them.
pub fn bundled() -> Result<Vec<App>, String> {
    let mut apps = SOURCES
        .iter()
        .map(|s| App::parse(s))
        .collect::<Result<Vec<_>, _>>()?;
    apps.sort_by(|a, b| a.id.cmp(&b.id));
    if apps.windows(2).any(|pair| pair[0].id == pair[1].id) {
        return Err("duplicate app identity".into());
    }
    Ok(apps)
}

#[cfg(test)]
mod tests {
    #[test]
    fn published_manifests_are_valid_and_unique() {
        let apps = super::bundled().expect("valid catalog");
        assert!(apps.len() >= 44);
        assert!(apps.iter().any(|a| a.id == "panels"));
        assert!(apps
            .iter()
            .find(|a| a.id == "sudoku")
            .unwrap()
            .capabilities
            .is_empty());
    }

    const MANIFEST: &str = r#"{
        "id": "games", "display_name": "Games", "short_label": "Games",
        "summary": "Plays through chess games.", "version": "1.0.0",
        "glyph": "book", "capabilities": [] COMPANION
    }"#;

    fn with(companion: &str) -> Result<super::App, String> {
        super::App::parse(&MANIFEST.replace("COMPANION", companion))
    }

    #[test]
    fn an_app_says_which_files_it_takes_from_the_computer() {
        let app = with(
            r#", "companion": {"receives": [{"types": ["pgn", "txt"], "one": "game file",
               "many": "game files", "max_kb": 4096, "keep": "many"}]}"#,
        )
        .expect("a manifest with a companion block");
        let receives = app.receiving("pgn").expect("takes games");
        assert_eq!(receives.many, "game files");
        assert_eq!(receives.max_kb, 4096);
        assert!(!receives.keeps_one);
        assert!(app.receiving("epub").is_none());
        assert!(with("").expect("no block").receives.is_empty());
    }

    #[test]
    fn a_companion_block_the_sender_could_not_follow_is_refused() {
        let entry = |types: &str, max: &str, keep: &str| {
            format!(
                r#", "companion": {{"receives": [{{"types": {types}, "one": "file",
                   "many": "files", "max_kb": {max}, "keep": "{keep}"}}]}}"#
            )
        };
        assert!(with(&entry(r#"["pgn"]"#, "4096", "one")).is_ok());
        for broken in [
            entry(r#"[".pgn"]"#, "4096", "many"),
            entry("[]", "4096", "many"),
            entry(r#"["pgn"]"#, "0", "many"),
            entry(r#"["pgn"]"#, "262145", "many"),
            entry(r#"["pgn"]"#, "4096", "some"),
            r#", "companion": {}"#.to_owned(),
        ] {
            assert!(with(&broken).is_err(), "{broken}");
        }
    }
}
