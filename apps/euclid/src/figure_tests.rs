//! What the propositions claim, measured on the figures as they are shipped.

use super::*;
use crate::text::{Elements, Part, Set};

const WIDE: usize = 484;
const TALL: usize = 330;
const PER_MM: f32 = 5.9;

fn length(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn turn(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.1 - a.1).atan2(b.0 - a.0).to_degrees()
}

impl Figure {
    fn places(&self, names: &str) -> Vec<(f64, f64)> {
        corners(names)
            .into_iter()
            .map(|name| {
                self.point(name)
                    .unwrap_or_else(|| panic!("no point {name}"))
            })
            .collect()
    }

    /// Adds up "2*L:AB+R:AB.BC-Q:AC": lengths, rectangles, squares, areas,
    /// angles and plain numbers.
    fn measure(&self, sum: &str) -> f64 {
        sum.replace('-', "+-")
            .split('+')
            .filter(|term| !term.is_empty())
            .map(|term| {
                let (sign, term) = term.strip_prefix('-').map_or((1.0, term), |t| (-1.0, t));
                let (times, term) = term
                    .split_once('*')
                    .map_or((1.0, term), |(n, t)| (n.parse().unwrap(), t));
                let (kind, name) = term.split_once(':').expect("a measure has a kind");
                let line = |name: &str| {
                    let ends = self.places(name);
                    length(ends[0], ends[1])
                };
                let value = match kind {
                    "C" => name.parse().unwrap(),
                    "L" => line(name),
                    "Q" => line(name).powi(2),
                    "R" => {
                        let (one, two) = name.split_once('.').expect("two sides");
                        line(one) * line(two)
                    }
                    "P" => area(&self.places(name)),
                    "A" => {
                        let at = self.places(name);
                        let between = (turn(at[1], at[2]) - turn(at[1], at[0])).rem_euclid(360.0);
                        between.min(360.0 - between)
                    }
                    other => panic!("{other} is not a measure"),
                };
                sign * times * value
            })
            .sum()
    }
}

fn area(ring: &[(f64, f64)]) -> f64 {
    let doubled = (0..ring.len())
        .map(|at| {
            let (a, b) = (ring[at], ring[(at + 1) % ring.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>();
    doubled.abs() / 2.0
}

#[test]
fn everything_a_proposition_claims_is_true_of_its_figure() {
    let mut measured = 0;
    for (key, figure) in read() {
        assert!(!figure.claims.is_empty(), "{key} claims nothing");
        for claim in &figure.claims {
            let holds = match claim.kind {
                "|" => {
                    let (one, two) = (figure.places(claim.one), figure.places(claim.two));
                    let off = turn(one[0], one[1]) - turn(two[0], two[1]);
                    off.to_radians().sin().abs() < 1e-5
                }
                "o" => {
                    let arc = figure
                        .arcs
                        .iter()
                        .find(|arc| arc.names.contains(&claim.two))
                        .unwrap_or_else(|| panic!("{key} has no circle {}", claim.two));
                    let from = length(figure.places(claim.one)[0], arc.centre);
                    (from - arc.radius).abs() < 1e-4 * arc.radius
                }
                kind => {
                    let (one, two) = (figure.measure(claim.one), figure.measure(claim.two));
                    let room = 1e-4 * one.abs().max(two.abs()).max(1.0);
                    if kind == "=" {
                        (one - two).abs() < room
                    } else {
                        one > two + room
                    }
                }
            };
            assert!(holds, "{key}: {} {} {}", claim.one, claim.kind, claim.two);
            measured += 1;
        }
    }
    assert!(measured > 800, "only {measured} claims were read");
}

#[test]
fn everything_a_step_marks_is_in_its_figure() {
    let figures = read();
    for proposition in Elements::read().propositions {
        for step in &proposition.steps {
            let key = step.figure;
            let figure = figures
                .get(key)
                .unwrap_or_else(|| panic!("no figure {key}"));
            let read = marks(step.marks);
            assert_eq!(read.len(), step.marks.split_whitespace().count(), "{key}");
            for mark in read {
                let names = match &mark {
                    Mark::Line(a, b) => vec![*a, *b],
                    Mark::Angle(a, vertex, b) => vec![*a, *vertex, *b],
                    Mark::Surface(names) => names.clone(),
                    Mark::Point(name) => vec![*name],
                    Mark::Arc(name) => {
                        assert!(
                            figure.arcs.iter().any(|arc| arc.names.contains(name)),
                            "{key} has no circle {name}"
                        );
                        continue;
                    }
                };
                for name in names {
                    assert!(figure.point(name).is_some(), "{key} has no {name}");
                }
            }
        }
    }
}

#[test]
fn every_letter_a_step_names_can_be_found_in_its_figure() {
    let figures = read();
    for proposition in Elements::read().propositions {
        for step in &proposition.steps {
            if matches!(step.part, Part::Corollary | Part::Definition) {
                continue;
            }
            let figure = &figures[step.figure];
            let set = Set::new(step.words);
            for (start, end) in set.italics {
                let word = &set.text[start..end];
                if word.is_empty() || !word.chars().all(|c| c.is_ascii_uppercase()) {
                    continue;
                }
                for letter in word.chars() {
                    let named = figure
                        .points
                        .iter()
                        .any(|(name, point)| point.letter.is_some() && name.starts_with(letter));
                    let written = figure.words.iter().any(|(_, text)| text.contains(letter));
                    assert!(named || written, "{} has no letter {letter}", step.figure);
                }
            }
        }
    }
}

#[test]
fn no_surface_a_step_fills_crosses_itself() {
    let figures = read();
    let side = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    for proposition in Elements::read().propositions {
        for step in &proposition.steps {
            let figure = &figures[step.figure];
            for mark in marks(step.marks) {
                let Mark::Surface(names) = mark else { continue };
                let ring = names
                    .iter()
                    .map(|name| figure.point(name).unwrap())
                    .collect::<Vec<_>>();
                let count = ring.len();
                for one in 0..count {
                    for two in one + 2..count {
                        if one == 0 && two == count - 1 {
                            continue;
                        }
                        let (a, b) = (ring[one], ring[one + 1]);
                        let (c, d) = (ring[two], ring[(two + 1) % count]);
                        let apart = side(a, b, c) * side(a, b, d) >= 0.0
                            || side(c, d, a) * side(c, d, b) >= 0.0;
                        assert!(
                            apart,
                            "{} crosses itself in {}",
                            names.concat(),
                            step.figure
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_figure_is_drawn_inside_its_picture_and_marking_a_step_changes_it() {
    let figures = read();
    for proposition in Elements::read().propositions {
        for step in &proposition.steps {
            if step.marks.is_empty() {
                continue;
            }
            let figure = &figures[step.figure];
            let plain = figure.draw("", WIDE, TALL, PER_MM);
            let shown = figure.draw(step.marks, WIDE, TALL, PER_MM);
            assert_eq!(shown.len(), WIDE * TALL);
            assert_ne!(plain, shown, "{} {}", step.figure, step.marks);
            let edge = (0..WIDE)
                .flat_map(|x| [x, x + (TALL - 1) * WIDE])
                .chain((0..TALL).flat_map(|y| [y * WIDE, y * WIDE + WIDE - 1]));
            for dot in edge {
                assert_eq!(shown[dot], 255, "{} runs off the paper", step.figure);
            }
        }
    }
}

#[test]
fn a_figure_with_nothing_in_it_is_blank_paper() {
    let blank = Figure::default().draw("L:AB p:A O:BCD", 40, 30, PER_MM);
    assert!(blank.iter().all(|&grey| grey == 255));
}

#[test]
fn a_damaged_line_leaves_out_one_stroke_and_keeps_the_rest() {
    let read =
        parse("P Z 0 0 1 1\n= 9.9\nP A 0 0 1 1\nP B 4 3 1 1\nP C x y\nL A B s\nL A B ?\nO ABC 1\n");
    let figure = &read["9.9"];
    assert_eq!((figure.points.len(), figure.lines.len()), (2, 1));
    assert!(figure.arcs.is_empty());
    assert!((figure.measure("2*L:AB-C:1") - 9.0).abs() < 1e-9);
}

#[test]
fn letters_with_a_number_after_them_are_told_apart() {
    assert_eq!(corners("A2BC12"), ["A2", "B", "C12"]);
    assert_eq!(
        marks("L:AB2 P:ABC O:aGC junk L:ABC"),
        [
            Mark::Line("A", "B2"),
            Mark::Surface(vec!["A", "B", "C"]),
            Mark::Arc("aGC"),
        ]
    );
}

#[test]
fn every_letter_a_figure_needs_has_an_outline() {
    let alphabet = alphabet();
    for (key, figure) in read() {
        let named = figure.points.iter().map(|(name, _)| &name[..1]);
        let words = figure.words.iter().map(|(_, text)| *text);
        for character in named.chain(words).flat_map(str::chars) {
            assert!(
                character == ' ' || alphabet.contains_key(&character),
                "{key} needs {character}"
            );
        }
    }
}
