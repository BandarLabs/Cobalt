//! What the owner chose, and how it is kept between openings.

use crate::moment::Moment;
use crate::places::Place;
use kobo_json::{parse, ObjectBuilder, Value};

/// How faint a star the whole sky shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Faintest {
    Town,
    #[default]
    Suburb,
    Country,
}

impl Faintest {
    pub const ALL: [(Self, &'static str, &'static str); 3] = [
        (Self::Town, "town", "Town"),
        (Self::Suburb, "suburb", "Suburb"),
        (Self::Country, "country", "Country"),
    ];

    /// The faintest magnitude drawn. Four, five and six are what is left to
    /// the eye under a town's lights, on its edge, and well away from it.
    pub const fn magnitude(self) -> f32 {
        match self {
            Self::Town => 4.0,
            Self::Suburb => 5.0,
            Self::Country => 5.8,
        }
    }
}

/// What is printed on the chart besides the stars.
///
/// Five switches the owner sets one by one, and each is asked about on its
/// own while drawing, so they are five flags and not a state.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shown {
    pub figures: bool,
    pub names: bool,
    pub star_names: bool,
    pub milky_way: bool,
    /// White on black, for use under the sky.
    pub dark: bool,
    pub faintest: Faintest,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            figures: true,
            names: true,
            star_names: true,
            milky_way: true,
            dark: true,
            faintest: Faintest::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// Unset until the owner has said where they are.
    pub place: Option<Place>,
    /// Minutes ahead of Greenwich at the place, when that is not the reader's
    /// own clock.
    pub ahead: Option<i16>,
    /// The moment on the chart, or unset while it follows the clock.
    pub chosen: Option<Moment>,
    /// The bearing at the foot of the chart. Unset, it is south in the
    /// northern half of the world and north in the southern.
    pub facing: Option<u16>,
    pub shown: Shown,
}

impl Settings {
    pub fn facing(&self) -> u16 {
        self.facing.unwrap_or_else(|| {
            let south_of_the_line = self
                .place
                .as_ref()
                .is_some_and(|place| place.latitude < 0.0);
            if south_of_the_line {
                0
            } else {
                180
            }
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let faintest = Faintest::ALL
            .iter()
            .find(|(faintest, ..)| *faintest == self.shown.faintest)
            .map_or("suburb", |(_, name, _)| *name);
        let mut saved = ObjectBuilder::new()
            .set("version", 1_i32)
            .set("figures", self.shown.figures)
            .set("names", self.shown.names)
            .set("star_names", self.shown.star_names)
            .set("milky_way", self.shown.milky_way)
            .set("dark", self.shown.dark)
            .set("faintest", faintest);
        if let Some(place) = &self.place {
            saved = saved
                .set("place", place.name.as_str())
                .set("country", place.country.as_str())
                .set("latitude", place.latitude)
                .set("longitude", place.longitude);
        }
        if let Some(ahead) = self.ahead {
            saved = saved.set("ahead", i32::from(ahead));
        }
        if let Some(chosen) = self.chosen {
            saved = saved.set("chosen", chosen.minutes() as f64);
        }
        if let Some(facing) = self.facing {
            saved = saved.set("facing", i32::from(facing));
        }
        saved.build().to_json().into_bytes()
    }

    /// Reads settings back, keeping whatever part of them still makes sense.
    pub fn decode(bytes: &[u8]) -> Self {
        let saved = std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| parse(text).ok());
        let Some(saved) = saved else {
            return Self::default();
        };
        let usual = Shown::default();
        let flag =
            |name: &str, usual: bool| saved.get(name).and_then(Value::as_bool).unwrap_or(usual);
        let whole = |name: &str| saved.get(name).and_then(Value::as_i64);
        let number = |name: &str| saved.get(name).and_then(Value::as_f64);
        let text = |name: &str| saved.get(name).and_then(Value::as_str);
        let faintest = text("faintest")
            .and_then(|kept| Faintest::ALL.iter().find(|(_, name, _)| *name == kept))
            .map_or(usual.faintest, |(faintest, ..)| *faintest);
        let place = match (text("place"), number("latitude"), number("longitude")) {
            (Some(name), Some(latitude), Some(longitude))
                if (-90.0..=90.0).contains(&latitude)
                    && (-180.0..=180.0).contains(&longitude)
                    && !name.is_empty() =>
            {
                Some(Place {
                    name: name.to_owned(),
                    country: text("country").unwrap_or_default().to_owned(),
                    latitude,
                    longitude,
                })
            }
            _ => None,
        };
        Self {
            place,
            ahead: whole("ahead")
                .and_then(|ahead| i16::try_from(ahead).ok())
                .filter(|ahead| (-840..=840).contains(ahead)),
            chosen: whole("chosen").map(Moment::from_minutes),
            facing: whole("facing")
                .and_then(|facing| u16::try_from(facing).ok())
                .filter(|facing| *facing < 360 && *facing % 45 == 0),
            shown: Shown {
                figures: flag("figures", usual.figures),
                names: flag("names", usual.names),
                star_names: flag("star_names", usual.star_names),
                milky_way: flag("milky_way", usual.milky_way),
                dark: flag("dark", usual.dark),
                faintest,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen() -> Settings {
        Settings {
            place: Some(Place {
                name: "São Paulo".to_owned(),
                country: "Brazil".to_owned(),
                latitude: -23.56,
                longitude: -46.63,
            }),
            ahead: Some(-180),
            chosen: Some(Moment::from_minutes(29_900_000)),
            facing: Some(90),
            shown: Shown {
                names: false,
                dark: false,
                faintest: Faintest::Country,
                ..Shown::default()
            },
        }
    }

    #[test]
    fn settings_come_back_as_they_were_kept() {
        assert_eq!(Settings::decode(&chosen().encode()), chosen());
        assert_eq!(
            Settings::decode(&Settings::default().encode()),
            Settings::default()
        );
    }

    #[test]
    fn settings_from_a_first_version_keep_the_place() {
        let first = br#"{"place":"London","latitude":51.5,"longitude":-0.12}"#;
        let read = Settings::decode(first);
        assert_eq!(read.place.map(|place| place.name), Some("London".into()));
        assert_eq!(read.shown, Shown::default());
        assert_eq!(read.chosen, None);
    }

    #[test]
    fn damaged_settings_never_put_the_owner_off_the_globe() {
        for bytes in [
            &b""[..],
            b"{",
            b"\xff\xfe",
            b"[]",
            br#"{"place":"x","latitude":400,"longitude":0}"#,
            br#"{"place":"","latitude":4,"longitude":0}"#,
            br#"{"ahead":99999,"facing":17,"faintest":"moon"}"#,
        ] {
            assert_eq!(Settings::decode(bytes), Settings::default(), "{bytes:?}");
        }
    }

    #[test]
    fn the_foot_of_the_chart_is_where_the_planets_are() {
        let mut settings = Settings::default();
        assert_eq!(settings.facing(), 180);
        settings.place = chosen().place;
        assert_eq!(settings.facing(), 0);
        settings.facing = Some(90);
        assert_eq!(settings.facing(), 90);
    }
}
