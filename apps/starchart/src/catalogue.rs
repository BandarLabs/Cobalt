//! The bundled sky: stars, their names, the constellation figures, the few
//! hazy things the eye can find, and the brightness of the Milky Way.
//!
//! Everything here was packed by `make/build.py` and is compiled in, so a
//! line that does not parse is a mistake in the packing. The reader skips it
//! rather than stopping, and a test checks that none are skipped.

use crate::sky::{direction, Vector};

static STARS: &[u8] = include_bytes!("../data/stars.bin");
static NAMES: &str = include_str!("../data/star-names.tsv");
static CONSTELLATIONS: &str = include_str!("../data/constellations.tsv");
static OBJECTS: &str = include_str!("../data/objects.tsv");
static MILKY_WAY: &[u8] = include_bytes!("../data/milky-way.bin");

/// Columns and rows of the Milky Way map, one degree to a cell.
const MAP: (usize, usize) = (360, 180);
/// Bytes one star takes in the packed list.
const STAR_BYTES: usize = 5;

pub struct Star {
    /// Where it stands in the catalogue's own frame.
    pub place: Vector,
    pub magnitude: f32,
}

pub struct Name {
    pub star: usize,
    /// What it is called, or empty for a star with only a letter.
    pub proper: &'static str,
    /// Bayer's Greek letter, or empty.
    pub letter: &'static str,
    /// The three letter name of the constellation the letter counts in.
    pub constellation: &'static str,
}

pub struct Constellation {
    pub id: &'static str,
    pub name: &'static str,
    pub meaning: &'static str,
    /// 1 for the figures anybody would look for first, up to 3.
    pub rank: u8,
    /// Where its name is centred.
    pub label: Vector,
    /// The figure: runs of stars, each joined to the next.
    pub runs: Vec<Vec<usize>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Cluster,
    Globular,
    Nebula,
    Galaxy,
}

pub struct Object {
    pub kind: Kind,
    pub place: Vector,
    pub name: &'static str,
}

pub struct Catalogue {
    /// Brightest first, so a drawing can stop at the magnitude it wants.
    pub stars: Vec<Star>,
    pub names: Vec<Name>,
    pub constellations: Vec<Constellation>,
    pub objects: Vec<Object>,
}

impl Catalogue {
    pub fn load() -> Self {
        let stars: Vec<Star> = STARS.chunks_exact(STAR_BYTES).map(star).collect();
        let names = NAMES
            .lines()
            .filter_map(name)
            .filter(|name| name.star < stars.len())
            .collect();
        let constellations = CONSTELLATIONS
            .lines()
            .filter_map(|line| constellation(line, stars.len()))
            .collect();
        Self {
            stars,
            names,
            constellations,
            objects: OBJECTS.lines().filter_map(object).collect(),
        }
    }

    /// Which constellation has this name. The name and not the three letters,
    /// because the Serpent's two pieces share those.
    #[cfg(test)]
    pub fn named(&self, name: &str) -> Option<usize> {
        self.constellations
            .iter()
            .position(|entry| entry.name == name)
    }

    /// The constellation whose figure or name comes closest to a direction.
    pub fn nearest(&self, place: Vector) -> usize {
        let close = |entry: &Constellation| {
            entry
                .runs
                .iter()
                .flatten()
                .map(|star| crate::sky::dot(self.stars[*star].place, place))
                .fold(crate::sky::dot(entry.label, place), f64::max)
        };
        self.constellations
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| close(a).total_cmp(&close(b)))
            .map_or(0, |(index, _)| index)
    }
}

fn star(bytes: &[u8]) -> Star {
    let ascension = f64::from(u16::from_le_bytes([bytes[0], bytes[1]])) * 360.0 / 65_536.0;
    let declination = f64::from(i16::from_le_bytes([bytes[2], bytes[3]])) * 90.0 / 32_767.0;
    Star {
        place: direction(ascension, declination),
        // Two is added and the whole multiplied by twenty-five in the
        // packing, so that Sirius is not a negative byte.
        magnitude: f32::from(bytes[4]) / 25.0 - 2.0,
    }
}

fn name(line: &'static str) -> Option<Name> {
    let mut cells = line.split('\t');
    Some(Name {
        star: cells.next()?.parse().ok()?,
        proper: cells.next()?,
        letter: cells.next()?,
        constellation: cells.next()?,
    })
}

fn constellation(line: &'static str, stars: usize) -> Option<Constellation> {
    let mut cells = line.split('\t');
    let (id, name, meaning) = (cells.next()?, cells.next()?, cells.next()?);
    let rank = cells.next()?.parse().ok()?;
    let label = direction(cells.next()?.parse().ok()?, cells.next()?.parse().ok()?);
    let runs = cells
        .next()?
        .split_whitespace()
        .map(|run| {
            run.split(',')
                .filter_map(|star| star.parse().ok())
                .filter(|star| *star < stars)
                .collect()
        })
        .collect();
    Some(Constellation {
        id,
        name,
        meaning,
        rank,
        label,
        runs,
    })
}

fn object(line: &'static str) -> Option<Object> {
    let mut cells = line.split('\t');
    let kind = match cells.next()? {
        "cluster" => Kind::Cluster,
        "globular" => Kind::Globular,
        "nebula" => Kind::Nebula,
        "galaxy" => Kind::Galaxy,
        _ => return None,
    };
    Some(Object {
        kind,
        place: direction(cells.next()?.parse().ok()?, cells.next()?.parse().ok()?),
        name: cells.next()?,
    })
}

/// How bright the Milky Way is at a right ascension and declination in
/// degrees, from 0 to 1, smoothed between the cells of the map.
pub fn milky_way(ascension: f64, declination: f64) -> f32 {
    let across = (ascension - 0.5).rem_euclid(360.0);
    let down = (89.5 - declination).clamp(0.0, 179.0);
    let (column, row) = (across as usize % MAP.0, down as usize);
    let (right, below) = ((column + 1) % MAP.0, (row + 1).min(MAP.1 - 1));
    let (part_across, part_down) = (across.fract() as f32, down.fract() as f32);
    let cell = |column: usize, row: usize| {
        MILKY_WAY
            .get(row * MAP.0 + column)
            .map_or(0.0, |value| f32::from(*value) / 255.0)
    };
    let top = cell(column, row) * (1.0 - part_across) + cell(right, row) * part_across;
    let foot = cell(column, below) * (1.0 - part_across) + cell(right, below) * part_across;
    top * (1.0 - part_down) + foot * part_down
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_bundled_sky_is_read() {
        let sky = Catalogue::load();
        assert_eq!(STARS.len() % STAR_BYTES, 0);
        assert!(sky.stars.len() > 8_000);
        assert_eq!(sky.names.len(), NAMES.lines().count());
        assert_eq!(sky.constellations.len(), CONSTELLATIONS.lines().count());
        assert_eq!(sky.objects.len(), OBJECTS.lines().count());
        assert_eq!(MILKY_WAY.len(), MAP.0 * MAP.1);
        assert!(sky
            .stars
            .windows(2)
            .all(|pair| pair[0].magnitude <= pair[1].magnitude));
    }

    #[test]
    fn all_eighty_eight_constellations_have_a_figure_and_a_name() {
        let sky = Catalogue::load();
        let mut names: Vec<_> = sky.constellations.iter().map(|entry| entry.id).collect();
        names.sort_unstable();
        names.dedup();
        // The Serpent is in two pieces, one each side of its bearer.
        assert_eq!(sky.constellations.len(), 89);
        assert_eq!(names.len(), 88);
        for entry in &sky.constellations {
            assert!(!entry.name.is_empty() && !entry.meaning.is_empty());
            assert!(
                entry.runs.iter().any(|run| run.len() > 1),
                "{} has no figure",
                entry.name
            );
        }
    }

    #[test]
    fn a_direction_finds_the_constellation_it_is_in() {
        let sky = Catalogue::load();
        // The middle star of Orion's belt, and the Pole Star.
        let belt = direction(84.053, -1.202);
        let pole = direction(37.95, 89.26);
        assert_eq!(sky.constellations[sky.nearest(belt)].id, "Ori");
        assert_eq!(sky.constellations[sky.nearest(pole)].id, "UMi");
        assert_eq!(sky.named("Orion"), Some(sky.nearest(belt)));
        assert_eq!(sky.named("Nowhere"), None);
    }

    #[test]
    fn the_milky_way_is_bright_in_sagittarius_and_absent_from_the_dipper() {
        assert!(milky_way(270.0, -29.0) > 0.7);
        assert!(milky_way(180.0, 57.0) < 0.05);
        // The map joins itself where right ascension passes through zero.
        let (left, right) = (milky_way(359.99, 60.0), milky_way(0.01, 60.0));
        assert!((left - right).abs() < 0.02);
    }
}
