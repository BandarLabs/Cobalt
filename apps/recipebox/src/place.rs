//! Where the owner is, and what is being cooked, kept on every change.

use crate::amounts::Scale;
use std::collections::BTreeSet;
use std::fmt::Write as _;

const HEADER: &str = "recipebox-place ";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum View {
    #[default]
    Box,
    Recipe,
    Step,
    /// The ingredients, to be ticked off while cooking.
    Ticks,
}

/// A recipe on the stove.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Cooking {
    pub key: String,
    pub scale: Scale,
    pub step: usize,
    pub ticked: BTreeSet<usize>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub view: View,
    /// The recipe on screen, by its key.
    pub key: String,
    pub scale: Scale,
    pub page: usize,
    pub cooking: Option<Cooking>,
}

impl Place {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{HEADER}1\n");
        let view = match self.view {
            View::Box => "box",
            View::Recipe => "recipe",
            View::Step => "step",
            View::Ticks => "ticks",
        };
        // Writing to a string cannot fail.
        let _ = writeln!(
            out,
            "view {view}\nkey {}\nscale {}/{}\npage {}",
            self.key, self.scale.times, self.scale.over, self.page
        );
        if let Some(cooking) = &self.cooking {
            let ticked: Vec<String> = cooking.ticked.iter().map(usize::to_string).collect();
            let _ = writeln!(
                out,
                "cooking {}\namounts {}/{}\nstep {}\nticked {}",
                cooking.key,
                cooking.scale.times,
                cooking.scale.over,
                cooking.step,
                ticked.join(",")
            );
        }
        out.into_bytes()
    }

    /// Reads a place back. Anything missing or unknown is left as it is at
    /// the start: the worst that can be lost is a page number.
    pub fn decode(bytes: &[u8]) -> Self {
        let mut place = Self::default();
        let Ok(text) = std::str::from_utf8(bytes) else {
            return place;
        };
        if !text.starts_with(HEADER) {
            return place;
        }
        for line in text.lines().skip(1) {
            let Some((name, value)) = line.split_once(' ') else {
                continue;
            };
            let number = || value.parse().unwrap_or(0);
            match (name, &mut place.cooking) {
                ("view", _) => {
                    place.view = match value {
                        "recipe" => View::Recipe,
                        "step" => View::Step,
                        "ticks" => View::Ticks,
                        _ => View::Box,
                    }
                }
                ("key", _) => value.clone_into(&mut place.key),
                ("scale", _) => place.scale = scale(value),
                ("page", _) => place.page = number(),
                ("cooking", _) => {
                    place.cooking = Some(Cooking {
                        key: value.to_owned(),
                        ..Cooking::default()
                    });
                }
                ("amounts", Some(cooking)) => cooking.scale = scale(value),
                ("step", Some(cooking)) => cooking.step = number(),
                ("ticked", Some(cooking)) => {
                    cooking.ticked = value.split(',').filter_map(|at| at.parse().ok()).collect();
                }
                _ => {}
            }
        }
        place
    }
}

fn scale(value: &str) -> Scale {
    let numbers = value
        .split_once('/')
        .and_then(|(times, over)| Some((times.parse().ok()?, over.parse().ok()?)));
    numbers.map_or_else(Scale::default, |(times, over)| Scale::new(times, over))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_reads_back_as_it_was_written() {
        let place = Place {
            view: View::Ticks,
            key: "leeksoup~anotebook".to_owned(),
            scale: Scale::new(6, 4),
            page: 2,
            cooking: Some(Cooking {
                key: "leeksoup~".to_owned(),
                scale: Scale::new(1, 2),
                step: 3,
                ticked: BTreeSet::from([0, 4]),
            }),
        };
        assert_eq!(Place::decode(&place.encode()), place);
        assert_eq!(Place::decode(&Place::default().encode()), Place::default());
    }

    #[test]
    fn a_damaged_place_is_the_start_and_an_unknown_line_is_passed_over() {
        for damaged in [
            &b""[..],
            b"\xff",
            b"other 1\nview step",
            b"recipebox-place 1",
        ] {
            assert_eq!(Place::decode(damaged), Place::default());
        }
        let place = Place::decode(
            b"recipebox-place 9\nview shopping\nstep 4\nscale 0/0\ncooking a~b\nstep x\nlight on\n",
        );
        assert_eq!(place.view, View::Box);
        assert_eq!(place.scale, Scale::default());
        assert_eq!(place.cooking.expect("a recipe").step, 0);
    }
}
