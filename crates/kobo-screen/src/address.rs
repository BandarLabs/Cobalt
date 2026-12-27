//! Addresses as pages write them.

/// An address as it is written in a page, made whole with the page's own.
#[must_use]
pub fn resolved(address: &str, page: &str) -> String {
    if address.is_empty() || address.contains("://") || address.starts_with("data:") {
        return address.to_owned();
    }
    let Some((scheme, rest)) = page.split_once("://") else {
        return address.to_owned();
    };
    if let Some(rest) = address.strip_prefix("//") {
        return format!("{scheme}://{rest}");
    }
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if address.starts_with('/') {
        return format!("{scheme}://{host}{address}");
    }
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    for part in address.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("{scheme}://{host}/{}", parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_address_in_a_page_is_made_whole() {
        let page = "https://example.org/birds/kingfisher.html?from=list#top";
        for (written, whole) in [
            (
                "https://img.example.org/a.jpg",
                "https://img.example.org/a.jpg",
            ),
            ("//img.example.org/a.jpg", "https://img.example.org/a.jpg"),
            ("/a.jpg", "https://example.org/a.jpg"),
            ("a.jpg", "https://example.org/birds/a.jpg"),
            ("./a.jpg", "https://example.org/birds/a.jpg"),
            ("../maps/a.jpg", "https://example.org/maps/a.jpg"),
            ("data:image/png;base64,AA", "data:image/png;base64,AA"),
            ("", ""),
        ] {
            assert_eq!(resolved(written, page), whole);
        }
        assert_eq!(
            resolved("a.jpg", "https://example.org"),
            "https://example.org/a.jpg"
        );
    }
}
