//! Where a newer Cobalt is looked for.
//!
//! There are two ways to find the newest release, and an update check tries
//! the second when the first does not work out.
//!
//! The first way reads the pages every download is served from: the signed
//! manifest of the newest stable release at its fixed address, and the feed
//! of recent releases for the newest beta. The second is the JSON listing.
//!
//! The listing used to be the only way. It allows sixty requests an hour
//! from one internet connection, counting everybody behind it, and answers
//! with a refusal after that. A reader in a home where something else had
//! used the sixty could not check at all. It has also been seen to stop
//! answering while downloads went on working.
//!
//! Neither way is trusted. Whatever names a version here, the release is
//! installed only after its manifest and signature have been checked.

/// The signed manifest of the newest stable release.
pub const NEWEST_STABLE_MANIFEST: &str =
    "https://github.com/BandarLabs/Cobalt/releases/latest/download/cobalt-host-manifest.txt";
/// The newest few releases of both channels, with their descriptions.
pub const RELEASE_FEED: &str = "https://github.com/BandarLabs/Cobalt/releases.atom";
/// The most the feed may be. It lists ten releases and is about 18 KB.
pub const RELEASE_FEED_LIMIT: u32 = 1024 * 1024;

/// Every file of a release is in one folder under this, named by its tag.
const DOWNLOADS: &str = "https://github.com/BandarLabs/Cobalt/releases/download";

/// What the tag of a stable release has before its version.
pub const STABLE_TAG: &str = "v";
/// What the tag of a beta release has before its version.
pub const BETA_TAG: &str = "beta-v";

/// The addresses of the files a reader needs from one release.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Published {
    pub version: String,
    pub archive: String,
    pub manifest: String,
    pub signature: String,
}

impl Published {
    /// The release of `version` whose tag starts with `tag`.
    ///
    /// Nothing for a version that is not three numbers. The version comes
    /// off the network and becomes part of an address.
    #[must_use]
    pub fn at(tag: &str, version: &str) -> Option<Self> {
        numbers(version)?;
        let folder = format!("{DOWNLOADS}/{tag}{version}");
        Some(Self {
            version: version.to_owned(),
            archive: format!("{folder}/cobalt-{version}-KoboRoot.tgz"),
            manifest: format!("{folder}/cobalt-host-manifest.txt"),
            signature: format!("{folder}/cobalt-host-manifest.txt.sig"),
        })
    }
}

/// The newest beta in the feed, and its description as the release has it.
///
/// Newest is by version, not by place in the feed. Nothing when the reply
/// holds no beta, which includes a reply that is not the feed at all, such as
/// the sign-in page of a hotel's Wi-Fi.
#[must_use]
pub fn newest_beta(feed: &str) -> Option<(Published, String)> {
    entries(feed)
        .filter_map(|(tag, entry)| {
            let release = Published::at(BETA_TAG, tag.strip_prefix(BETA_TAG)?)?;
            Some((release, entry))
        })
        .max_by_key(|(release, _)| numbers(&release.version))
        .map(|(release, entry)| (release, description(entry)))
}

/// The description of the stable release `version`, if the feed still holds
/// it. Ten betas after a stable release it does not.
#[must_use]
pub fn stable_description(feed: &str, version: &str) -> Option<String> {
    entries(feed)
        .find(|(tag, _)| tag.strip_prefix(STABLE_TAG) == Some(version))
        .map(|(_, entry)| description(entry))
}

/// Each entry of the feed with the tag of the release it is about.
fn entries(feed: &str) -> impl Iterator<Item = (&str, &str)> {
    feed.split("<entry>").skip(1).filter_map(|entry| {
        let entry = entry.split("</entry>").next()?;
        let id = between(entry, "<id>", "</id>")?;
        Some((id.rsplit_once('/')?.1.trim(), entry))
    })
}

/// An entry's description, in the shape it was written in.
///
/// The feed carries the page made from it: HTML, escaped once more to sit
/// inside the feed. The parts a list of changes is written with go back to
/// what they were, so the reader's one parser reads a description the same
/// from either way. Every other tag is dropped and its words kept.
fn description(entry: &str) -> String {
    let Some(content) = entry
        .split_once("<content")
        .and_then(|(_, rest)| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once("</content>"))
        .map(|(content, _)| unescaped(content))
    else {
        return String::new();
    };
    let mut text = String::with_capacity(content.len());
    let mut rest = content.as_str();
    while let Some((before, after)) = rest.split_once('<') {
        text.push_str(before);
        let Some((tag, beyond)) = after.split_once('>') else {
            rest = "";
            break;
        };
        match tag.split([' ', '\n']).next().unwrap_or_default() {
            "li" => text.push_str("\n- "),
            "strong" | "/strong" | "b" | "/b" => text.push_str("**"),
            "/li" | "p" | "/p" | "/ul" | "/ol" | "br" | "br/" => text.push('\n'),
            "h1" | "h2" | "h3" | "h4" => text.push_str("\n# "),
            _ => {}
        }
        rest = beyond;
    }
    text.push_str(rest);
    unescaped(&text)
}

/// `text` with the five characters XML escapes, and any given by number, put
/// back. An escape this does not know is left as it stands.
fn unescaped(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        plain.push_str(&rest[..at]);
        rest = &rest[at..];
        let known = rest.find(';').filter(|end| *end <= 9).and_then(|end| {
            let name = &rest[1..end];
            let character = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = number.strip_prefix('x').map_or_else(
                        || number.parse().ok(),
                        |hex| u32::from_str_radix(hex, 16).ok(),
                    )?;
                    char::from_u32(code)?
                }
            };
            Some((character, end + 1))
        });
        if let Some((character, length)) = known {
            plain.push(character);
            rest = &rest[length..];
        } else {
            plain.push('&');
            rest = &rest[1..];
        }
    }
    plain.push_str(rest);
    plain
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    text.split_once(open)?
        .1
        .split_once(close)
        .map(|(inside, _)| inside)
}

fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| {
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(Some(major)), Some(Some(minor)), Some(Some(patch)), None) => {
            Some((major, minor, patch))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{newest_beta, stable_description, unescaped, Published, BETA_TAG, STABLE_TAG};
    use crate::verify_release_manifest;

    /// The feed as it was served on 25 December 2026.
    const FEED: &str = include_str!("../tests/releases/releases.atom");
    const MANIFEST: &[u8] = include_bytes!("../tests/releases/manifest-0.3.86.txt");
    const SIGNATURE: &str = include_str!("../tests/releases/manifest-0.3.86.txt.sig");

    #[test]
    fn the_newest_beta_in_the_feed_is_found_with_its_files_and_its_changes() {
        let (release, description) = newest_beta(FEED).expect("a beta");
        assert_eq!(release.version, "0.3.86");
        assert_eq!(
            release.archive,
            "https://github.com/BandarLabs/Cobalt/releases/download/beta-v0.3.86/cobalt-0.3.86-KoboRoot.tgz"
        );
        assert_eq!(
            release.signature,
            "https://github.com/BandarLabs/Cobalt/releases/download/beta-v0.3.86/cobalt-host-manifest.txt.sig"
        );
        let changes: Vec<&str> = description
            .lines()
            .filter(|line| line.starts_with("- **"))
            .collect();
        assert_eq!(changes.len(), 4, "{description}");
        assert!(
            changes[0].starts_with("- **Power button.** A press now puts the reader to sleep"),
            "{}",
            changes[0]
        );
        assert!(!description.contains(['<', '>']), "{description}");
    }

    #[test]
    fn the_signed_manifest_of_that_beta_vouches_for_the_archive_the_feed_led_to() {
        let (release, _) = newest_beta(FEED).expect("a beta");
        let manifest = verify_release_manifest(MANIFEST, SIGNATURE).expect("signed");
        assert_eq!(manifest.version, release.version);
        let device = manifest.device().expect("an archive for the reader");
        assert!(release.archive.ends_with(&format!("/{}", device.name)));
    }

    #[test]
    fn newest_is_by_version_and_not_by_place_in_the_feed() {
        let feed = |tags: &[&str]| {
            let entries: Vec<String> = tags
                .iter()
                .map(|tag| {
                    format!("<entry><id>tag:github.com,2008:Repository/1/{tag}</id></entry>")
                })
                .collect();
            entries.concat()
        };
        let newest = |tags: &[&str]| newest_beta(&feed(tags)).map(|(release, _)| release.version);
        assert_eq!(
            newest(&["beta-v0.3.9", "v0.4.0", "beta-v0.3.10", "app-catalog-beta"]),
            Some("0.3.10".to_owned())
        );
        assert_eq!(newest(&["v0.4.0", "app-catalog"]), None);
        assert_eq!(newest(&["beta-v0.3", "beta-v0.3.x", "beta-v+1.2.3"]), None);
    }

    #[test]
    fn a_reply_that_is_not_the_feed_names_no_release() {
        for reply in [
            "",
            "<html><body>Sign in to Hotel Wi-Fi</body></html>",
            "<entry>",
        ] {
            assert_eq!(newest_beta(reply), None, "{reply:?}");
        }
        // Cut off in the middle, the feed still names the releases it reached.
        let half = &FEED[..FEED.len() / 2];
        assert_eq!(newest_beta(half).expect("a beta").0.version, "0.3.86");
    }

    #[test]
    fn a_stable_release_has_its_description_while_the_feed_holds_it() {
        let description = stable_description(FEED, "0.3.82").expect("still in the feed");
        assert!(
            description.contains("- **Windows.** Import Anki decks from Reader tools"),
            "{description}"
        );
        assert_eq!(stable_description(FEED, "0.3.40"), None);
        // The beta of the same number is a different release.
        assert_eq!(stable_description(FEED, "0.3.86"), None);
    }

    #[test]
    fn only_a_version_of_three_numbers_becomes_part_of_an_address() {
        assert!(Published::at(STABLE_TAG, "0.3.86").is_some());
        for version in ["", "0.3", "0.3.86.1", "0.3.86/../x", "+0.3.86", "0..3"] {
            assert_eq!(Published::at(BETA_TAG, version), None, "{version:?}");
        }
    }

    #[test]
    fn escapes_are_put_back_once_and_unknown_ones_are_left() {
        assert_eq!(unescaped("a &amp;lt; b"), "a &lt; b");
        assert_eq!(
            unescaped("it&#39;s &#x2019; &eacute; & done"),
            "it's \u{2019} &eacute; & done"
        );
    }
}
