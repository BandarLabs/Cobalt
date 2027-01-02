//! Which hosts are in the house: on the home network, on the tailnet, or this
//! reader itself.
//!
//! The rule is here because both ends of the wire need the same one. What may
//! be saved as the address of a server and what is dialled in the end must not
//! come to differ.
use std::net::IpAddr;

/// Whether an address is this reader, or is reached without leaving the home
/// network or the tailnet.
#[must_use]
pub fn at_home(address: IpAddr) -> bool {
    let v6 = match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            return matches!(
                (a, b),
                (0 | 10 | 127, _) | (100, 64..=127) | (169, 254) | (172, 16..=31) | (192, 168)
            );
        }
        IpAddr::V6(v6) => v6,
    };
    // An IPv4 address written as IPv6: mapped, translated or, in the oldest
    // way, with nothing before it, which covers `::` and `::1` as well.
    if let [0, 0, 0, 0, 0, 0 | 0xffff, high, low]
    | [0, 0, 0, 0, 0xffff, 0, high, low]
    | [0x64, 0xff9b, 0, 0, 0, 0, high, low]
    | [0x2002, high, low, ..] = v6.segments()
    {
        let bits = (u32::from(high) << 16) | u32::from(low);
        return at_home(IpAddr::V4(bits.into()));
    }
    matches!(v6.segments()[0], 0xfc00..=0xfdff | 0xfe80..=0xfebf)
}

/// Whether a host by itself says that it is at home: an address there, or a
/// name of a kind that is never given out in public, so that no stranger can
/// own one and point it here.
#[must_use]
pub fn names_home(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(address) = bare.parse::<IpAddr>() {
        return at_home(address);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    !name.contains('.')
        || [".localhost", ".local", ".home.arpa", ".internal"]
            .iter()
            .any(|kind| name.ends_with(kind))
}

/// [`names_home`], and the endings that home routers hand out by themselves.
///
/// Those are not reserved as the others are, so they alone say nothing. They
/// are good enough here because what they lead to is checked as well.
#[must_use]
pub fn names_home_server(host: &str) -> bool {
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    names_home(host)
        || [".lan", ".home", ".localdomain"]
            .iter()
            .any(|kind| name.ends_with(kind))
}

/// Whether this is a plain `http` address that says it is at home.
#[must_use]
pub fn is_plain_home(server: &str) -> bool {
    let Some(rest) = server.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let host = if authority.starts_with('[') {
        authority
            .split_once(']')
            .map_or(authority, |(address, _)| address)
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    !host.is_empty() && names_home_server(host)
}

/// Whether an app may keep this as the address of a server: `https`, or plain
/// `http` at home. What else is wrong with it is for the runtime to say.
#[must_use]
pub fn is_server_address(server: &str) -> bool {
    server
        .strip_prefix("https://")
        .is_some_and(|rest| !rest.is_empty())
        || is_plain_home(server)
}

/// A server's address as it was typed, with the scheme that was left out.
///
/// An address at home gets `http`, since that is how nearly all of those
/// answer, and any other `https`. What has a scheme keeps it, and one pasted
/// behind a scheme that was there already replaces it.
#[must_use]
pub fn server_address(typed: &str) -> String {
    let mut typed = typed.trim();
    while let Some(rest) = typed
        .strip_prefix("https://")
        .or_else(|| typed.strip_prefix("http://"))
        .filter(|rest| rest.starts_with("https://") || rest.starts_with("http://"))
    {
        typed = rest;
    }
    if typed.is_empty() || typed.contains("://") {
        return typed.to_owned();
    }
    let plain = format!("http://{typed}");
    if is_plain_home(&plain) {
        plain
    } else {
        format!("https://{typed}")
    }
}

#[cfg(test)]
mod tests {
    use super::{is_plain_home, is_server_address, server_address};

    #[test]
    fn an_address_typed_without_a_scheme_gets_the_one_it_most_likely_has() {
        for (typed, meant) in [
            (" 192.168.1.20:8083/opds ", "http://192.168.1.20:8083/opds"),
            ("nas.local", "http://nas.local"),
            ("books.example", "https://books.example"),
            ("https://nas.local", "https://nas.local"),
            ("http://books.example", "http://books.example"),
            ("https://http://nas.local", "http://nas.local"),
            ("", ""),
        ] {
            assert_eq!(server_address(typed), meant, "{typed}");
        }
        assert!(is_server_address("https://books.example"));
        assert!(is_server_address("http://nas.local"));
        assert!(!is_server_address("https://"));
        assert!(!is_server_address("http://books.example"));
    }

    #[test]
    fn only_a_host_in_the_house_is_reached_without_a_certificate() {
        for server in [
            "http://192.168.1.20:8083/opds",
            "http://nas",
            "http://nas.local:80",
            "http://books.lan/library",
            "http://[fd00::4]:8083",
        ] {
            assert!(is_plain_home(server), "{server}");
        }
        for server in [
            "http://books.example",
            "http://192.168.1.20.example.com",
            "http://8.8.8.8",
            "http://",
            "http://:8083",
            "http://user:pass@192.168.1.20",
            "https://192.168.1.20",
        ] {
            assert!(!is_plain_home(server), "{server}");
        }
    }
}
