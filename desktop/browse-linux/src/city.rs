//! Roughly where this computer is, as the system's location service says it.
//! It is asked only when somebody has pressed the button for it.

use gtk::{gio, glib, prelude::*};
use std::time::Duration;

const SERVICE: &str = "org.freedesktop.GeoClue2";
/// A city, and nothing closer.
const CITY: u32 = 4;
const PATIENCE: Duration = Duration::from_secs(20);
/// Nobody is told more exactly than this where somebody is, in metres.
const ROUGHLY: f64 = 25_000.0;
/// So far a place may move when it is rounded to a tenth of a degree.
const ROUNDED: f64 = 8_000.0;

fn rough(lat: f64, lon: f64, within: f64) -> Option<String> {
    let is_right = (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
        && within.is_finite()
        && within > 0.0;
    let within = (within.ceil() + ROUNDED).max(ROUGHLY);
    is_right.then(|| format!("{lat:.1}, {lon:.1}, {within}"))
}
async fn proxy(path: &str, what: &str) -> Result<gio::DBusProxy, glib::Error> {
    let (on, how) = (gio::BusType::System, gio::DBusProxyFlags::NONE);
    gio::DBusProxy::for_bus_future(on, how, None, SERVICE, path, what).await
}
async fn found() -> Result<Option<String>, glib::Error> {
    let none = gio::DBusCallFlags::NONE;
    let manager = proxy(
        "/org/freedesktop/GeoClue2/Manager",
        "org.freedesktop.GeoClue2.Manager",
    )
    .await?;
    let path = manager.call_future("GetClient", None, none, -1).await?;
    let path = path.child_value(0);
    let Some(path) = path.str() else {
        return Ok(None);
    };
    let client = proxy(path, "org.freedesktop.GeoClue2.Client").await?;
    let sets = |name: &str, value: glib::Variant| {
        let all = ("org.freedesktop.GeoClue2.Client", name, value).to_variant();
        client.call_future("org.freedesktop.DBus.Properties.Set", Some(&all), none, -1)
    };
    sets("DesktopId", crate::NAME.to_variant()).await?;
    sets("RequestedAccuracyLevel", CITY.to_variant()).await?;
    let (say, hear) = async_channel::bounded(1);
    let id = client.connect_local("g-signal", false, move |all| {
        let name = all.get(2).and_then(|v| v.get::<String>().ok());
        let what = all.get(3).and_then(|v| v.get::<glib::Variant>().ok());
        if name.as_deref() == Some("LocationUpdated") {
            let place = what.and_then(|w| w.child_value(1).str().map(String::from));
            let _ = say.try_send(place);
        }
        None
    });
    client.call_future("Start", None, none, -1).await?;
    let place = hear.recv().await.ok().flatten();
    client.disconnect(id);
    let _ = client.call_future("Stop", None, none, -1).await;
    let Some(place) = place else { return Ok(None) };
    let place = proxy(&place, "org.freedesktop.GeoClue2.Location").await?;
    let of = |name| place.cached_property(name).and_then(|v| v.get::<f64>());
    let all = (of("Latitude"), of("Longitude"), of("Accuracy"));
    let (Some(lat), Some(lon), Some(within)) = all else {
        return Ok(None);
    };
    Ok(rough(lat, lon, within))
}
pub async fn city() -> Option<String> {
    let found = glib::future_with_timeout(PATIENCE, found()).await;
    found.ok()?.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::rough;

    #[test]
    fn a_place_is_never_told_closer_than_a_city() {
        assert_eq!(rough(51.5074, -0.1278, 20.0).unwrap(), "51.5, -0.1, 25000");
        assert_eq!(rough(51.5, 0.0, 40_000.5).unwrap(), "51.5, 0.0, 48001");
        for (lat, lon, within) in [
            (91.0, 0.0, 1.0),
            (0.0, 181.0, 1.0),
            (0.0, 0.0, 0.0),
            (0.0, 0.0, f64::NAN),
        ] {
            assert_eq!(rough(lat, lon, within), None);
        }
    }
}
