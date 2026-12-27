//! Reads the outlines in `assets/shapes.txt`.
//!
//! They are text so that the script that shows them at true size draws from
//! the same numbers as the reader. A line that cannot be read fails a test
//! here and is never met on a reader.
use crate::draw::{polygons, scaled, Mask, Point};
use std::collections::BTreeMap;
use std::sync::OnceLock;

const SOURCE: &str = include_str!("../assets/shapes.txt");

/// Straight pieces to a curve: under a quarter of a pixel out at the largest
/// size a card is drawn.
const CURVE_STEPS: u8 = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Use {
    Ink,
    /// Paints paper over what is under it.
    Clear,
}

#[derive(Clone, Debug)]
struct Part {
    how: Use,
    polygons: Vec<Vec<Point>>,
}

type Book = BTreeMap<&'static str, Vec<Part>>;

fn book() -> &'static Book {
    static BOOK: OnceLock<Book> = OnceLock::new();
    BOOK.get_or_init(|| read(SOURCE).unwrap_or_default())
}

/// The coverage of a named shape in a box of `width` by `height` pixels.
///
/// A name the file does not have gives an empty mask, so a missing drawing
/// leaves a blank rather than stopping a game.
pub fn shape(name: &str, width: i32, height: i32) -> Mask {
    let mut mask = Mask::empty(width, height);
    let Some(parts) = book().get(name) else {
        return mask;
    };
    for part in parts {
        let drawn = Mask::filled(width, height, &scaled(&part.polygons, width, height));
        mask.combine(&drawn, part.how == Use::Ink);
    }
    mask
}

fn read(source: &'static str) -> Result<Book, String> {
    let mut book = Book::new();
    let mut name = None;
    for line in source.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(title) = line.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            if book.insert(title, Vec::new()).is_some() {
                return Err(format!("{title} is there twice"));
            }
            name = Some(title);
            continue;
        }
        let parts = name
            .and_then(|name| book.get_mut(name))
            .ok_or("an outline before the first name")?;
        parts.push(part(line).ok_or_else(|| format!("cannot read: {line}"))?);
    }
    Ok(book)
}

fn part(line: &str) -> Option<Part> {
    let (word, rest) = line.split_once(' ')?;
    let (how, word, rest) = match word {
        "clear" => {
            let (next, rest) = rest.split_once(' ')?;
            (Use::Clear, next, rest)
        }
        _ => (Use::Ink, word, rest),
    };
    let polygons = match word {
        "fill" => outline(rest)?,
        "stroke" => {
            let (width, rest) = rest.split_once(' ')?;
            let width = width.parse::<f32>().ok()?;
            let widened = |line: &Vec<Point>| -> Vec<(f32, f32, f32)> {
                line.iter().map(|&(x, y)| (x, y, width)).collect()
            };
            outline(rest)?
                .iter()
                .flat_map(|line| polygons(&widened(line)))
                .collect()
        }
        _ => return None,
    };
    Some(Part { how, polygons })
}

/// Splits an outline into runs of straight points.
fn outline(text: &str) -> Option<Vec<Vec<Point>>> {
    let mut contours = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    for (at, letter) in text.char_indices().filter(|(_, c)| c.is_ascii_uppercase()) {
        let rest = &text[at + 1..];
        let end = rest
            .find(|c: char| c.is_ascii_uppercase())
            .unwrap_or(rest.len());
        let n = rest[..end]
            .split_whitespace()
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        match (letter, n.as_slice()) {
            ('M', &[x, y]) => {
                if current.len() > 1 {
                    contours.push(std::mem::take(&mut current));
                }
                current = vec![(x, y)];
            }
            ('L', &[x, y]) => current.push((x, y)),
            ('Q', &[cx, cy, x, y]) => {
                let from = *current.last()?;
                current.extend(steps().map(|t| {
                    let u = 1.0 - t;
                    let mix = |a: f32, b: f32, c: f32| u * u * a + 2.0 * u * t * b + t * t * c;
                    (mix(from.0, cx, x), mix(from.1, cy, y))
                }));
            }
            ('C', &[ax, ay, bx, by, x, y]) => {
                let from = *current.last()?;
                current.extend(steps().map(|t| {
                    let u = 1.0 - t;
                    let mix = |a: f32, b: f32, c: f32, d: f32| {
                        u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
                    };
                    (mix(from.0, ax, bx, x), mix(from.1, ay, by, y))
                }));
            }
            ('Z', &[]) => {
                let first = *current.first()?;
                current.push(first);
                contours.push(std::mem::take(&mut current));
            }
            _ => return None,
        }
    }
    if current.len() > 1 {
        contours.push(current);
    }
    (!contours.is_empty()).then_some(contours)
}

fn steps() -> impl Iterator<Item = f32> {
    (1..=CURVE_STEPS).map(|step| f32::from(step) / f32::from(CURVE_STEPS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_outline_in_the_file_reads_and_leaves_ink() {
        let book = read(SOURCE).expect("the drawings can be read");
        assert_eq!(book.len(), 4);
        for name in book.keys() {
            let mask = shape(name, 60, 60);
            assert!(mask.ink() > 200.0, "{name} is nearly empty");
            assert!(mask.ink() < 3400.0, "{name} fills its whole box");
        }
    }

    #[test]
    fn a_line_that_is_not_an_outline_is_refused() {
        for bad in [
            "[a]\nfill M0 0 L5",
            "[a]\nfill",
            "[a]\nstroke x M0 0 L5 5",
            "[a]\npaint M0 0 L5 5 Z",
            "fill M0 0 L5 5 Z",
            "[a]\n[a]",
        ] {
            let bad: &'static str = Box::leak(bad.to_owned().into_boxed_str());
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_name_the_file_does_not_have_is_blank() {
        assert!(shape("joker", 40, 40).ink() == 0.0);
    }
}
