//! Optional, read-only HTML snapshots from a paired computer.
//! The app owns task cancellation, timeouts and native fetching.
use kobo_web_document::Url;

pub const KEY: &str = "chromium";
pub const MAX_BYTES: u32 = 512 * 1024;

/// Intentionally has no Debug implementation. The record includes a bearer token.
pub struct Renderer {
    token: String,
    endpoints: Vec<String>,
}

impl Renderer {
    /// The CLI installs one or two TLS authorities after a random token.
    #[must_use]
    pub fn paired(record: &[u8]) -> Option<Self> {
        let mut lines = std::str::from_utf8(record).ok()?.lines();
        let token = lines.next()?;
        if token.len() != 44
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        {
            return None;
        }
        let mut endpoints = Vec::new();
        for host in lines {
            if endpoints.len() == 2
                || host.len() > 260
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
            {
                return None;
            }
            let endpoint = format!("https://{host}/browser/render");
            let parsed = Url::parse(&endpoint).ok()?;
            if parsed.port().is_none() || parsed.port() == Some(0) {
                return None;
            }
            endpoints.push(endpoint);
        }
        (!endpoints.is_empty()).then(|| Self {
            token: token.to_owned(),
            endpoints,
        })
    }

    /// The computer is the owner's own, paired on purpose, so a page's whole
    /// address goes to it, query and port included. Only the fragment stays
    /// behind, since it never leaves a browser anyway. Private names and IP
    /// literals are still refused: the helper's browser may only reach public
    /// addresses, which it checks again on every connection, so that a page's
    /// scripts running on the computer cannot reach the owner's home network.
    #[must_use]
    pub fn request(&self, url: &Url, attempt: usize) -> Option<(&str, &str, String)> {
        if !Self::eligible(url) {
            return None;
        }
        Some((
            self.endpoints.get(attempt)?,
            &self.token,
            url.without_fragment().to_string(),
        ))
    }

    #[must_use]
    pub fn eligible(url: &Url) -> bool {
        let host = url.host();
        if url.scheme().as_str() != "https"
            || !host.contains('.')
            || host.ends_with('.')
            || host.contains(':')
            || host
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .bytes()
                .all(|b| b.is_ascii_digit())
            || [
                ".local",
                ".localhost",
                ".internal",
                ".invalid",
                ".test",
                ".lan",
                ".ts.net",
                ".home.arpa",
            ]
            .iter()
            .any(|suffix| host.ends_with(suffix))
        {
            return false;
        }
        true
    }

    pub fn prefer(&mut self, attempt: usize) {
        if attempt < self.endpoints.len() {
            self.endpoints.swap(0, attempt);
        }
    }
}

#[must_use]
pub fn usable(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_BYTES as usize && bytes.starts_with(b"<html") && bytes.ends_with(b"</html>")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_public_get_only() {
        let record = format!("{}\n192.168.1.8:9331\nmac.tail.ts.net:9331", "x".repeat(44));
        let mut renderer = Renderer::paired(record.as_bytes()).unwrap();
        let page = Url::parse("https://example.org/a#private").unwrap();
        assert_eq!(
            renderer.request(&page, 0).unwrap().2,
            "https://example.org/a"
        );
        renderer.prefer(1);
        assert_eq!(
            renderer.request(&page, 0).unwrap().0,
            "https://mac.tail.ts.net:9331/browser/render"
        );
        assert!(renderer.request(&page, 2).is_none());
        for url in [
            "https://substack.com/?category=science",
            "https://example.org:8443/a?q=x#here",
        ] {
            let page = Url::parse(url).unwrap();
            let sent = renderer.request(&page, 0).unwrap().2;
            assert_eq!(sent, page.without_fragment().to_string(), "{url}");
        }
        for url in [
            "http://example.org",
            "https://127.0.0.1/",
            "https://reader.local",
            "https://a.ts.net",
            "https://printer",
        ] {
            assert!(
                renderer.request(&Url::parse(url).unwrap(), 0).is_none(),
                "{url}"
            );
        }
        assert!(Renderer::paired(b"secret\nwrong").is_none());
        assert!(!usable(b"{}"));
        assert!(!usable(b"<html>truncated"));
        assert!(usable(b"<html><body>Hello</body></html>"));
    }
}
