//! What an update to a reader's Cobalt would bring, in the words of the
//! releases it would bring.
//!
//! The reader's own Settings shows the lead and first sentence of up to five
//! changes, because that is what fits on its panel. A computer has the room
//! for all of it, so this keeps each release's description whole, and keeps
//! every release between the one installed and the newest, since a reader
//! a few releases behind gets all of their changes in one update.
//!
//! The releases are chosen the way the reader chooses them: stable takes
//! published releases tagged `vX.Y.Z`, beta takes prereleases tagged
//! `beta-vX.Y.Z`, and drafts are never offered.

use serde_json::{json, Value};

/// The newest releases. The newest beta has never been far from the top,
/// and a reader further behind than this is told about the ones listed.
const RELEASES: &str = "https://api.github.com/repos/BandarLabs/Cobalt/releases?per_page=30";

/// One release a reader would take, with its description as written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Release {
    pub version: String,
    pub published: String,
    pub url: String,
    /// The description, Markdown, as it is on the release page.
    pub notes: String,
}

impl Release {
    fn json(&self) -> Value {
        json!({
            "version": self.version,
            "published": self.published,
            "url": self.url,
            "notes": self.notes,
        })
    }
}

/// The releases on `beta` or stable newer than `installed`, newest first.
/// With nothing installed to compare with, only the newest is given.
#[must_use]
pub fn newer(listing: &Value, beta: bool, installed: Option<&str>) -> Vec<Release> {
    let prefix = if beta { "beta-v" } else { "v" };
    let mut found: Vec<Release> = listing
        .as_array()
        .into_iter()
        .flatten()
        .filter(|release| release["draft"].as_bool() != Some(true))
        .filter(|release| release["prerelease"].as_bool() == Some(beta))
        .filter_map(|release| {
            let version = release["tag_name"].as_str()?.strip_prefix(prefix)?;
            kobo_app_store::cobalt_version_at_least(version, "0.0.0").then(|| Release {
                version: version.to_owned(),
                published: release["published_at"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                url: release["html_url"].as_str().unwrap_or_default().to_owned(),
                notes: release["body"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            })
        })
        .filter(|release| {
            installed.is_none_or(|installed| {
                !kobo_app_store::cobalt_version_at_least(installed, &release.version)
            })
        })
        .collect();
    found.sort_by(|a, b| {
        if kobo_app_store::cobalt_version_at_least(&a.version, &b.version) {
            if a.version == b.version {
                std::cmp::Ordering::Equal
            } else {
                std::cmp::Ordering::Less
            }
        } else {
            std::cmp::Ordering::Greater
        }
    });
    if installed.is_none() {
        found.truncate(1);
    }
    found
}

/// The answer `kobo updates notes --json` gives.
#[must_use]
pub fn answer(installed: Option<&str>, beta: bool, releases: &[Release]) -> Value {
    json!({
        "installed": installed,
        "channel": if beta { "beta" } else { "stable" },
        "releases": releases.iter().map(Release::json).collect::<Vec<_>>(),
    })
}

/// Asks GitHub for the newest releases.
///
/// The same `curl` that `kobo update` downloads with, so there is one way
/// this command reaches the internet.
///
/// # Errors
///
/// Returns a sentence when the list cannot be fetched or read.
pub fn fetch() -> Result<Value, String> {
    let output = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "20",
            "-H",
            "Accept: application/vnd.github+json",
            RELEASES,
        ])
        .output()
        .map_err(|error| format!("Could not run curl to read the releases: {error}"))?;
    if !output.status.success() {
        return Err("Could not read the list of Cobalt releases. Check this computer's internet connection and try again.".to_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(|_| {
        "The list of Cobalt releases came back unreadable. Try again later.".to_owned()
    })
}

/// Says the releases the way a terminal shows them.
pub fn print(installed: Option<&str>, beta: bool, releases: &[Release]) {
    let channel = if beta { "beta" } else { "stable" };
    match (installed, releases.is_empty()) {
        (Some(installed), true) => {
            println!("Cobalt {installed} is the newest {channel} release.");
            return;
        }
        (Some(installed), false) => println!(
            "Cobalt {installed} is installed. {} newer {channel} release{}:",
            releases.len(),
            if releases.len() == 1 { "" } else { "s" }
        ),
        (None, _) => println!("The newest {channel} release:"),
    }
    for release in releases {
        println!("\nCobalt {}\n{}", release.version, release.url);
        if !release.notes.is_empty() {
            println!("\n{}", release.notes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing() -> Value {
        json!([
            {"tag_name": "beta-v0.3.66", "draft": true, "prerelease": true, "body": "draft"},
            {"tag_name": "beta-v0.3.65", "draft": false, "prerelease": true, "body": "- **Paperterm.** Colours.", "html_url": "u65", "published_at": "2026-12-09"},
            {"tag_name": "v0.3.64", "draft": false, "prerelease": false, "body": "stable notes", "html_url": "s64"},
            {"tag_name": "beta-v0.3.64", "draft": false, "prerelease": true, "body": "- **Bar.** Taller.\n", "html_url": "u64"},
            {"tag_name": "beta-v0.3.63", "draft": false, "prerelease": true, "body": "old"},
            {"tag_name": "app-catalog-beta", "draft": false, "prerelease": true, "body": "catalog"},
        ])
    }

    #[test]
    fn a_beta_reader_is_told_every_beta_after_its_own_newest_first_without_drafts() {
        let found = newer(&listing(), true, Some("0.3.63"));
        let versions: Vec<&str> = found
            .iter()
            .map(|release| release.version.as_str())
            .collect();
        assert_eq!(versions, ["0.3.65", "0.3.64"]);
        assert_eq!(found[0].notes, "- **Paperterm.** Colours.");
        assert_eq!(found[1].notes, "- **Bar.** Taller.");
    }

    #[test]
    fn a_stable_reader_is_told_only_stable_releases() {
        let found = newer(&listing(), false, Some("0.3.60"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version, "0.3.64");
        assert_eq!(found[0].url, "s64");
    }

    #[test]
    fn a_reader_on_the_newest_release_is_told_nothing() {
        assert!(newer(&listing(), true, Some("0.3.65")).is_empty());
    }

    #[test]
    fn a_reader_whose_version_is_unknown_is_told_the_newest_only() {
        let found = newer(&listing(), true, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version, "0.3.65");
    }

    #[test]
    fn the_answer_names_the_channel_and_what_is_installed() {
        let found = newer(&listing(), true, Some("0.3.64"));
        let said = answer(Some("0.3.64"), true, &found);
        assert_eq!(said["channel"], "beta");
        assert_eq!(said["installed"], "0.3.64");
        assert_eq!(said["releases"][0]["version"], "0.3.65");
    }
}
