//! Which application opens a web link, decided from what applications
//! declare in their own `cobalt-app.json`.
//!
//! A phone settles this between two parties: the application names a site,
//! and the site names the application back. The sites Cobalt applications
//! read will never name them, so the second half is a person instead. A
//! declaration is reviewed with the rest of the application and reaches a
//! reader inside a signed Cobalt release, never from the Store by itself.
//!
//! It is deliberately not a field of the signed Store manifest. Every reader
//! already in use refuses a manifest holding a field it does not know, and
//! the whole catalog with it, so one new field there would have closed the
//! Store on all of them.

use kobo_json::Value;
use std::sync::OnceLock;

/// The most hosts, and the most path shapes, one entry may list. An entry is
/// compared with every link somebody taps, and a list longer than this is a
/// sign that a shape was meant.
const MAX_LISTED: usize = 16;

/// One piece of a path between two slashes.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Segment {
    Exactly(String),
    /// `{number}`: digits alone, so `/works/{number}` leaves `/works/new`
    /// and `/works/search` to the browser.
    Number,
    /// `{name}`: letters, digits, `-`, `_` and `.`. Anything escaped is
    /// refused rather than unescaped, because the application would then be
    /// handed an address that reads differently from the one compared here.
    Name,
}

impl Segment {
    fn parse(text: &str) -> Result<Self, String> {
        match text {
            "{number}" => Ok(Self::Number),
            "{name}" => Ok(Self::Name),
            _ if plain(text) => Ok(Self::Exactly(text.to_owned())),
            _ => Err(format!("{text:?} is not a path piece a link can declare")),
        }
    }

    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Exactly(wanted) => wanted == text,
            Self::Number => is_number(text),
            Self::Name => plain(text),
        }
    }

    /// Whether some one piece of text would match both.
    fn meets(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Exactly(text), other) | (other, Self::Exactly(text)) => other.matches(text),
            _ => true,
        }
    }
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.len() <= 20 && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Text that means the same however an address is read: nothing escaped, and
/// not the `.` or `..` that a browser folds away.
fn plain(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().any(|byte| byte != b'.')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

type Shape = Vec<Segment>;

#[derive(Clone, Debug)]
struct Entry {
    hosts: Vec<String>,
    paths: Vec<Shape>,
}

/// What one application declares it opens.
#[derive(Clone, Debug)]
pub struct Claim {
    app: String,
    /// The first version of the application that takes a link. An earlier one
    /// would be brought to the panel and then sit on whatever it last showed,
    /// with the page somebody asked for nowhere to be seen.
    since: String,
    entries: Vec<Entry>,
}

impl Claim {
    /// Reads `opens_links` from an application's own manifest. `None` for an
    /// application that declares nothing.
    ///
    /// # Errors
    /// Explains a declaration that is malformed, or that names a version the
    /// application has not reached.
    pub fn parse(source: &str) -> Result<Option<Self>, String> {
        let manifest = kobo_json::parse(source).map_err(|error| error.to_string())?;
        let Some(declared) = manifest.get("opens_links") else {
            return Ok(None);
        };
        let text = |value: &Value, name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("opens_links needs {name}"))
        };
        let app = text(&manifest, "id")?;
        let since = text(declared, "since")?;
        if !reached(&text(&manifest, "version")?, &since) {
            return Err(format!(
                "{app} declares links from version {since}, which it has not reached"
            ));
        }
        let entries = listed(declared, "links")?
            .iter()
            .map(|entry| {
                Ok(Entry {
                    hosts: strings(entry, "hosts")?
                        .iter()
                        .map(|host| parse_host(host))
                        .collect::<Result<_, _>>()?,
                    paths: strings(entry, "paths")?
                        .iter()
                        .map(|path| parse_path(path))
                        .collect::<Result<_, _>>()?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Some(Self {
            app,
            since,
            entries,
        }))
    }

    #[must_use]
    pub fn app(&self) -> &str {
        &self.app
    }

    fn opens(&self, link: &Link<'_>) -> bool {
        self.entries.iter().any(|entry| {
            entry.hosts.iter().any(|host| link.is_on(host))
                && entry.paths.iter().any(|path| link.has_shape(path))
        })
    }

    /// Whether some one link would open in both applications.
    fn meets(&self, other: &Self) -> bool {
        self.entries.iter().any(|mine| {
            other.entries.iter().any(|theirs| {
                mine.hosts.iter().any(|host| theirs.hosts.contains(host))
                    && mine
                        .paths
                        .iter()
                        .any(|path| theirs.paths.iter().any(|other| shapes_meet(path, other)))
            })
        })
    }
}

fn shapes_meet(left: &Shape, right: &Shape) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.meets(right))
}

fn listed<'a>(value: &'a Value, name: &str) -> Result<&'a [Value], String> {
    let list = value
        .get(name)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("opens_links needs a list of {name}"))?;
    if list.is_empty() || list.len() > MAX_LISTED {
        return Err(format!("opens_links takes 1 to {MAX_LISTED} {name}"));
    }
    Ok(list)
}

fn strings(value: &Value, name: &str) -> Result<Vec<String>, String> {
    listed(value, name)?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{name} must be text"))
        })
        .collect()
}

/// A whole host and never a pattern of one. A wildcard would also cover the
/// parts of a site its own users can put pages on.
fn parse_host(host: &str) -> Result<String, String> {
    let sound = host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        });
    if sound {
        Ok(host.to_owned())
    } else {
        Err(format!("{host:?} is not a whole lowercase host name"))
    }
}

fn parse_path(path: &str) -> Result<Shape, String> {
    let shape = path
        .strip_prefix('/')
        .ok_or_else(|| format!("{path:?} must start with a slash"))?
        .split('/')
        .map(Segment::parse)
        .collect::<Result<Shape, _>>()?;
    // A shape of blanks alone would take a site's front pages with it, and
    // leave the browser with no way to be on the site at all.
    if shape
        .iter()
        .any(|segment| matches!(segment, Segment::Exactly(_)))
    {
        Ok(shape)
    } else {
        Err(format!("{path:?} needs at least one fixed piece"))
    }
}

/// An address split only as far as the comparison needs.
struct Link<'a> {
    host: &'a str,
    path: &'a str,
}

impl<'a> Link<'a> {
    /// `None` for an address no application is offered, whatever it declares:
    /// anything but plain https on its own port, and a link to a place within
    /// a page, which only a browser showing that page can go to.
    fn parse(url: &'a str) -> Option<Self> {
        const SCHEME: &str = "https://";
        let scheme = url.get(..SCHEME.len())?;
        if !scheme.eq_ignore_ascii_case(SCHEME) || url.contains(['#', '\\']) {
            return None;
        }
        let rest = &url[SCHEME.len()..];
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let host = authority.strip_suffix(":443").unwrap_or(authority);
        Some(Self {
            host,
            path: tail.split('?').next().unwrap_or_default(),
        })
    }

    fn is_on(&self, host: &str) -> bool {
        self.host.eq_ignore_ascii_case(host)
    }

    fn has_shape(&self, shape: &Shape) -> bool {
        let Some(path) = self.path.strip_prefix('/') else {
            return false;
        };
        let path = path.strip_suffix('/').unwrap_or(path);
        let mut pieces = path.split('/');
        shape
            .iter()
            .all(|segment| pieces.next().is_some_and(|piece| segment.matches(piece)))
            && pieces.next().is_none()
    }
}

/// Whether `version` is `minimum` or later, counting each number between the
/// dots. False for anything that is not such a version, so an application
/// whose version cannot be read is treated as too old for links.
#[must_use]
pub fn reached(version: &str, minimum: &str) -> bool {
    let parse = |text: &str| {
        text.split('.')
            .map(|part| part.parse::<u64>().ok())
            .collect::<Option<Vec<_>>>()
    };
    matches!((parse(version), parse(minimum)), (Some(version), Some(minimum)) if version >= minimum)
}

/// Every declaration in this build, checked against each other.
///
/// # Errors
/// Refuses a malformed declaration, and two applications whose links could be
/// the same one: which of them a tap opened would depend on their names.
pub fn declared(sources: &[&str]) -> Result<Vec<Claim>, String> {
    let mut claims: Vec<Claim> = Vec::new();
    for source in sources {
        let Some(claim) = Claim::parse(source)? else {
            continue;
        };
        if let Some(other) = claims.iter().find(|other| other.meets(&claim)) {
            return Err(format!(
                "{} and {} declare the same links",
                other.app, claim.app
            ));
        }
        claims.push(claim);
    }
    Ok(claims)
}

/// The application a tapped link opens in, if one that is installed takes it.
///
/// `sender` is where the link was tapped, and it is never the answer: an
/// application that links to a page it could show itself means the page, and
/// giving it its own link back would leave nobody a way to reach the site.
///
/// `installed` gives the version of an installed application. It is asked
/// only once an address has matched, because on a reader the answer comes
/// from the card and nearly every link matches nothing.
#[must_use]
pub fn handler(
    url: &str,
    sender: &str,
    installed: impl Fn(&str) -> Option<String>,
) -> Option<&'static str> {
    static CLAIMS: OnceLock<Vec<Claim>> = OnceLock::new();
    // A declaration that cannot be read costs links and nothing else. The
    // test below keeps one from being released.
    let claims = CLAIMS.get_or_init(|| declared(crate::LINK_SOURCES).unwrap_or_default());
    choose(claims, url, sender, installed)
}

fn choose<'a>(
    claims: &'a [Claim],
    url: &str,
    sender: &str,
    installed: impl Fn(&str) -> Option<String>,
) -> Option<&'a str> {
    let link = Link::parse(url)?;
    claims
        .iter()
        .find(|claim| claim.app != sender && claim.opens(&link))
        .filter(|claim| {
            installed(&claim.app).is_some_and(|version| reached(&version, &claim.since))
        })
        .map(Claim::app)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORIES: &str = r#"{"id":"stories","version":"1.2.0","opens_links":{"since":"1.1.0",
        "links":[{"hosts":["stories.example","www.stories.example"],
        "paths":["/works/{number}","/collections/{name}/works/{number}"]}]}}"#;

    fn opens(url: &str) -> bool {
        let claims = declared(&[STORIES]).unwrap();
        choose(&claims, url, "browser", |_| Some("1.2.0".into())).is_some()
    }

    #[test]
    fn a_link_opens_in_the_app_only_when_its_host_and_whole_path_match() {
        for url in [
            "https://stories.example/works/42",
            "https://stories.example/works/42/",
            "HTTPS://WWW.Stories.Example:443/works/42?view_adult=true",
            "https://stories.example/collections/Summer_2026/works/42",
        ] {
            assert!(opens(url), "{url}");
        }
        for url in [
            "https://stories.example/",
            "https://stories.example/works",
            "https://stories.example/works/new",
            "https://stories.example/works/42/bookmarks",
            "https://stories.example/works/42abc",
            "https://stories.example/works//42",
            "https://stories.example/collections/%2e%2e/works/42",
            "https://stories.example/collections/../works/42",
        ] {
            assert!(!opens(url), "{url}");
        }
    }

    #[test]
    fn a_host_that_only_looks_like_the_declared_one_stays_in_the_browser() {
        for url in [
            "https://stories.example.evil.test/works/42",
            "https://evilstories.example/works/42",
            "https://m.stories.example/works/42",
            "https://stories.example./works/42",
            "https://stories.example@evil.test/works/42",
            "https://user@stories.example/works/42",
            "https://stories.example:8443/works/42",
            "https://stоries.example/works/42",
            "https://evil.test/https://stories.example/works/42",
            "https://evil.test/?to=https://stories.example/works/42",
            "https://evil.test\\@stories.example/works/42",
        ] {
            assert!(!opens(url), "{url}");
        }
    }

    #[test]
    fn plain_http_and_places_within_a_page_stay_in_the_browser() {
        assert!(!opens("http://stories.example/works/42"));
        assert!(!opens("https://stories.example/works/42#comments"));
        assert!(!opens("stories.example/works/42"));
        assert!(!opens(""));
    }

    #[test]
    fn an_app_that_is_missing_too_old_or_the_sender_is_never_chosen() {
        let claims = declared(&[STORIES]).unwrap();
        let url = "https://stories.example/works/42";
        let ask = |sender: &str, version: Option<&str>| {
            choose(&claims, url, sender, |app| {
                assert_eq!(app, "stories");
                version.map(str::to_owned)
            })
        };
        assert_eq!(ask("browser", Some("1.1.0")), Some("stories"));
        assert_eq!(ask("browser", Some("1.10.0")), Some("stories"));
        assert_eq!(ask("browser", Some("1.0.9")), None);
        assert_eq!(ask("browser", Some("unreadable")), None);
        assert_eq!(ask("browser", None), None);
        assert_eq!(ask("stories", Some("1.2.0")), None);
    }

    #[test]
    fn the_card_is_not_read_for_a_link_nothing_declares() {
        let claims = declared(&[STORIES]).unwrap();
        let chosen = choose(&claims, "https://news.example/works/42", "browser", |_| {
            panic!("asked which version is installed")
        });
        assert_eq!(chosen, None);
    }

    #[test]
    fn a_declaration_that_would_take_too_much_is_refused() {
        let with = |hosts: &str, paths: &str, since: &str| {
            Claim::parse(&format!(
                r#"{{"id":"a","version":"1.0.0","opens_links":{{"since":"{since}",
                "links":[{{"hosts":[{hosts}],"paths":[{paths}]}}]}}}}"#
            ))
        };
        assert!(with(r#""a.example""#, r#""/x/{name}""#, "1.0.0").is_ok());
        for (hosts, paths, since) in [
            (r#""*.example""#, r#""/x""#, "1.0.0"),
            (r#""A.example""#, r#""/x""#, "1.0.0"),
            (r#""example""#, r#""/x""#, "1.0.0"),
            (r#""a.example/x""#, r#""/x""#, "1.0.0"),
            ("", r#""/x""#, "1.0.0"),
            (r#""a.example""#, "", "1.0.0"),
            (r#""a.example""#, r#""/""#, "1.0.0"),
            (r#""a.example""#, r#""/{name}""#, "1.0.0"),
            (r#""a.example""#, r#""/x/*""#, "1.0.0"),
            (r#""a.example""#, r#""x""#, "1.0.0"),
            (r#""a.example""#, r#""/x""#, "1.0.1"),
        ] {
            assert!(
                with(hosts, paths, since).is_err(),
                "{hosts} {paths} {since}"
            );
        }
    }

    #[test]
    fn two_apps_cannot_declare_the_same_link() {
        let other = |path: &str| {
            format!(
                r#"{{"id":"other","version":"1.0.0","opens_links":{{"since":"1.0.0",
                "links":[{{"hosts":["stories.example"],"paths":["{path}"]}}]}}}}"#
            )
        };
        assert!(declared(&[STORIES, &other("/works/42")]).is_err());
        assert!(declared(&[STORIES, &other("/{name}/{number}/x")]).is_ok());
        assert!(declared(&[STORIES, &other("/series/{number}")]).is_ok());
    }

    #[test]
    fn every_declaration_in_this_build_can_be_read() {
        let claims = declared(crate::LINK_SOURCES).expect("sound declarations");
        assert_eq!(claims.len(), crate::LINK_SOURCES.len());
        // The two lists are made by the build script. One that missed an app
        // would leave its links in the browser with nothing to say why.
        let every = declared(crate::SOURCES).expect("sound declarations");
        assert_eq!(claims.len(), every.len());
    }
}
