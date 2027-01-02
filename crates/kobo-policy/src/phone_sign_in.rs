//! The requests that sign an application in from the owner's phone.
//!
//! They come before there is a credential, so they carry none, and a request
//! without one may not go to a server at home over plain `http`. These few
//! may: what they bring back is what such a server then asks for, and it would
//! travel the same way a moment later. An application gets this for the paths
//! its own service answers and for nothing else, so it is no way to reach the
//! other machines in the house.

/// Where the service that `app` is written for answers each part of the
/// sign-in.
pub(crate) fn paths(app: &str) -> &'static [&'static str] {
    match app {
        "readeck" => &["/api/oauth/client", "/api/oauth/device", "/api/oauth/token"],
        _ => &[],
    }
}

/// Whether `url` is one of `paths` on some server, whatever folder that server
/// keeps the service in.
pub(crate) fn is_step(paths: &[&str], url: &str) -> bool {
    !url.contains(['#', '?', '%', '\\'])
        && kobo_net::parse_server(url).is_ok_and(|address| {
            !address
                .path
                .split('/')
                .any(|part| part == ".." || part == ".")
                && paths.iter().any(|path| address.path.ends_with(path))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sign_in_of_the_applications_own_service_is_let_through() {
        let readeck = paths("readeck");
        for url in [
            "http://192.168.1.20:8000/api/oauth/client",
            "http://nas.local/readeck/api/oauth/device",
            "https://read.example/api/oauth/token",
        ] {
            assert!(is_step(readeck, url), "{url}");
            assert!(!is_step(paths("chat"), url), "{url}");
        }
        for url in [
            "http://192.168.1.1/reboot",
            "http://192.168.1.1/reboot?x=/api/oauth/token",
            "http://192.168.1.1/reboot#/api/oauth/token",
            "http://192.168.1.1/x/../api/oauth/token",
            "http://192.168.1.1/x%2f../api/oauth/token",
            "http://192.168.1.1/api/oauth/token/more",
            "http://192.168.1.1/myapi/oauth/token",
            "http://read.example/api/oauth/token",
        ] {
            assert!(!is_step(readeck, url), "{url}");
        }
    }
}
