//! Finding where the owner is: a town from the bundled list, or a latitude
//! and longitude typed in.

static PLACES: &str = include_str!("../data/places.tsv");

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub country: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl Place {
    /// "12.97° N, 77.59° E".
    pub fn position(&self) -> String {
        let half = |value: f64, plus: &str, minus: &str| {
            let side = if value < 0.0 { minus } else { plus };
            format!("{:.2}\u{b0} {side}", value.abs())
        };
        format!(
            "{}, {}",
            half(self.latitude, "N", "S"),
            half(self.longitude, "E", "W")
        )
    }

    /// Whole hours ahead of Greenwich by the Sun, in minutes.
    pub fn clock_by_the_sun(&self) -> i16 {
        (self.longitude / 15.0).round() as i16 * 60
    }

    /// Whether a clock set this far from Greenwich could be the one on the
    /// wall there. The widest honest difference between a country's clock and
    /// its Sun is about three hours, in the west of China.
    pub fn clock_could_be(&self, ahead: i16) -> bool {
        (self.longitude * 4.0 - f64::from(ahead)).abs() <= 190.0
    }
}

fn read(line: &str) -> Option<(Place, &str)> {
    let mut cells = line.split('\t');
    let name = cells.next()?;
    let plain = cells.next()?;
    let country = cells.next()?;
    let latitude = cells.next()?.parse().ok()?;
    let longitude = cells.next()?.parse().ok()?;
    Some((
        Place {
            name: name.to_owned(),
            country: country.to_owned(),
            latitude,
            longitude,
        },
        plain,
    ))
}

/// Towns whose name begins with what was typed, largest first, then those
/// with a later word that does.
///
/// `plain` in the list is the name without its accents, for a keyboard that
/// has none, and is empty where the name has none either.
pub fn search(typed: &str, most: usize) -> Vec<Place> {
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() {
        return Vec::new();
    }
    // "Paris, France" is how a person tells two towns apart.
    let (town, country) = typed
        .split_once(',')
        .map_or((typed.as_str(), ""), |(town, country)| {
            (town.trim(), country.trim())
        });
    if town.is_empty() {
        return Vec::new();
    }
    let (mut first, mut later) = (Vec::new(), Vec::new());
    for (place, plain) in PLACES.lines().filter_map(read) {
        if !place.country.to_lowercase().starts_with(country) {
            continue;
        }
        let names = [place.name.to_lowercase(), plain.to_lowercase()];
        if names.iter().any(|name| name.starts_with(town)) {
            first.push(place);
            if first.len() == most {
                return first;
            }
        } else if later.len() < most
            && names.iter().any(|name| {
                name.split([' ', '-'])
                    .skip(1)
                    .any(|word| word.starts_with(town))
            })
        {
            later.push(place);
        }
    }
    first.extend(later);
    first.truncate(most);
    first
}

/// A latitude and longitude typed as two numbers, or `None` when what was
/// typed is not a pair of numbers at all.
///
/// Takes a minus sign or a letter for the side: "-33.87, 151.21" and
/// "33.87 S 151.21 E" are the same place.
pub fn coordinates(typed: &str) -> Option<Result<Place, &'static str>> {
    let mut numbers: Vec<f64> = Vec::new();
    let mut word = String::new();
    let mut words = Vec::new();
    for letter in typed.chars() {
        let part_of_number = letter.is_ascii_digit() || matches!(letter, '.' | '-' | '\u{2212}');
        let word_is_number = word.starts_with(|first: char| !first.is_alphabetic());
        if letter.is_alphabetic() {
            if word_is_number {
                words.push(std::mem::take(&mut word));
            }
            word.push(letter.to_ascii_lowercase());
        } else if part_of_number {
            if !word_is_number {
                words.push(std::mem::take(&mut word));
            }
            word.push(if letter == '\u{2212}' { '-' } else { letter });
        } else {
            words.push(std::mem::take(&mut word));
        }
    }
    words.push(word);
    for word in words.iter().filter(|word| !word.is_empty()) {
        if let Ok(number) = word.parse::<f64>() {
            numbers.push(number);
            continue;
        }
        let last = numbers.last_mut()?;
        match word.as_str() {
            "n" | "north" | "e" | "east" => {}
            "s" | "south" | "w" | "west" => *last = -last.abs(),
            _ => return None,
        }
    }
    let [latitude, longitude] = numbers.as_slice() else {
        return None;
    };
    let (latitude, longitude) = (*latitude, *longitude);
    if !(-90.0..=90.0).contains(&latitude) {
        return Some(Err("Latitude runs from -90 to 90. Type it first."));
    }
    if !(-180.0..=180.0).contains(&longitude) {
        return Some(Err("Longitude runs from -180 to 180. Type it second."));
    }
    let mut place = Place {
        name: String::new(),
        country: String::new(),
        latitude,
        longitude,
    };
    place.name = place.position();
    Some(Ok(place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_town_in_the_list_is_read_and_stands_on_the_globe() {
        let mut count = 0;
        for line in PLACES.lines() {
            let (place, _) = read(line).unwrap_or_else(|| panic!("{line:?} does not parse"));
            assert!((-90.0..=90.0).contains(&place.latitude), "{line}");
            assert!((-180.0..=180.0).contains(&place.longitude), "{line}");
            assert!(!place.name.is_empty() && !place.country.is_empty());
            count += 1;
        }
        assert!(count > 7_000);
    }

    #[test]
    fn a_town_is_found_without_its_accents_and_the_largest_comes_first() {
        assert_eq!(search("sao pau", 5)[0].name, "São Paulo");
        assert_eq!(search("London", 5)[0].country, "United Kingdom");
        assert!(search("london, can", 5)
            .iter()
            .all(|place| place.country == "Canada"));
        assert!(search("york", 8)
            .iter()
            .any(|place| place.name == "New York"));
        assert!(search("  ", 5).is_empty());
        assert!(search("qqqq", 5).is_empty());
    }

    #[test]
    fn a_position_is_read_with_signs_or_with_letters() {
        let sydney = coordinates("33.87 S, 151.21 E").unwrap().unwrap();
        assert_eq!(sydney, coordinates("-33.87 151.21").unwrap().unwrap());
        assert_eq!(sydney.name, "33.87\u{b0} S, 151.21\u{b0} E");
        let bengaluru = coordinates("12.97N 77.59E").unwrap().unwrap();
        assert!((bengaluru.latitude - 12.97).abs() < 1e-9);
    }

    #[test]
    fn a_position_off_the_globe_says_which_number_is_wrong() {
        assert!(coordinates("95, 10").unwrap().is_err());
        assert!(coordinates("10, 200").unwrap().is_err());
        assert!(coordinates("Paris").is_none());
        assert!(coordinates("10").is_none());
        assert!(coordinates("").is_none());
        assert!(coordinates("10, 20, 30").is_none());
        assert!(coordinates("--1, 2").is_none());
    }

    #[test]
    fn a_clock_from_another_continent_is_noticed() {
        let kashgar = coordinates("39.5, 76.0").unwrap().unwrap();
        assert!(kashgar.clock_could_be(480));
        assert!(!kashgar.clock_could_be(0));
        let sydney = coordinates("-33.87, 151.21").unwrap().unwrap();
        assert_eq!(sydney.clock_by_the_sun(), 600);
    }
}
