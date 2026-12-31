//! One explicit IP lookup, separate from pages, history and cookie jars.
//! Only a coarse suggestion may reach the editor. Sharing it is another action.
use kobo_net::{Asking, Exchanged, Verb};

pub(crate) const ENDPOINT: &str = "https://ipaddress.you/api/ip";
pub(crate) const LIMIT: u32 = 8192;

/// Set only for signed Browse by runtimes with a saved weather or time-zone
/// city. A zone's representative city may be far away. Always ask for review.
pub(crate) fn saved_city() -> Option<String> {
    city(&std::env::var("KOBO_BROWSER_CITY").ok()?)
}

fn city(pair: &str) -> Option<String> {
    let (lat, lon) = pair.split_once(',')?;
    let lat = lat.parse::<f64>().ok()?;
    let lon = lon.parse::<f64>().ok()?;
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon))
        .then(|| format!("{lat:.1}, {lon:.1}, 25000"))
}

pub(crate) fn request() -> Option<String> {
    Asking {
        verb: Verb::Get,
        headers: vec![
            ("Accept", "application/json"),
            ("Cache-Control", "no-store"),
        ],
        body: "",
    }
    .framed()
}

pub(crate) fn suggestion(reply: &[u8]) -> Option<String> {
    let response = Exchanged::parse(reply)?;
    if response.status != 200
        || response.address != ENDPOINT
        || response.body.len() > LIMIT as usize
    {
        return None;
    }
    let json = kobo_json::parse(std::str::from_utf8(response.body).ok()?).ok()?;
    let location = json.get("geo_city")?.get("location")?;
    let lat = location.get("latitude")?.as_f64()?;
    let lon = location.get("longitude")?.as_f64()?;
    let km = location.get("accuracy_radius")?.as_f64()?;
    if !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
        || !(1.0..=20_040.0).contains(&km)
    {
        return None;
    }
    // A tenth-degree cell moves the centre by at most 8 km. Never make a
    // network estimate look more precise than the answer or the rounding.
    let radius = (km.ceil() + 8.).max(25.) * 1000.;
    Some(format!("{lat:.1}, {lon:.1}, {radius}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_coordinates_are_checked_and_rounded_again() {
        assert_eq!(
            city("-33.867,151.213").as_deref(),
            Some("-33.9, 151.2, 25000")
        );
        for bad in ["", "NaN,0", "1,inf", "-91,0", "1,181", "1,2,label"] {
            assert_eq!(city(bad), None);
        }
    }

    #[test]
    fn estimate_only_asks_about_the_connection() {
        let text = request().unwrap();
        let request = kobo_net::Exchange::parse(&text).unwrap();
        assert!(!request.signs_in());
        assert_eq!(request.asking.verb, Verb::Get);
        assert!(request.asking.body.is_empty());
        assert_eq!(request.asking.headers.len(), 2);
        assert!(request.asking.headers.iter().all(|(name, _)| matches!(
            name.to_ascii_lowercase().as_str(),
            "accept" | "cache-control"
        )));
    }

    #[test]
    fn estimate_is_rounded_and_respects_the_reported_uncertainty() {
        let body = r#"{"ip":"192.0.2.1","geo_city":{"location":{"latitude":12.345,"longitude":-87.663,"accuracy_radius":50}}}"#;
        let reply = format!("\0Cobalt-Exchange 200 {ENDPOINT}\n\n{body}");
        assert_eq!(
            suggestion(reply.as_bytes()).as_deref(),
            Some("12.3, -87.7, 58000")
        );
        assert_eq!(
            suggestion(reply.replace(":50", ":1").as_bytes()).as_deref(),
            Some("12.3, -87.7, 25000")
        );
        for bad in [
            reply.replace("200 ", "302 "),
            reply.replace(ENDPOINT, "https://example.org/"),
            reply.replace("12.345", "91"),
            reply.replace("-87.663", "-181"),
            reply.replace(":50", ":-1"),
            reply.replace("latitude", "other"),
            reply.replace(body, "{}"),
            format!("{reply}{}", " ".repeat(LIMIT as usize)),
        ] {
            assert_eq!(suggestion(bad.as_bytes()), None);
        }
    }
}
