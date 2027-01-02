//! Which articles share a page of the magazine, and how each is set.
//!
//! A page is chosen for its pictures. Every way of setting the next few
//! articles is tried on paper and scored by how much of each picture would be
//! left after cropping, how far it would have to be enlarged, and how well
//! the page follows the one before it. A wide photograph ends up in a wide
//! space, a tall one in a tall space, a small one small, and an article with
//! none is set as words among the pictures of the others.
//!
//! The shelf's order gives way to this a little. The first article waiting is
//! always on the next page, and the ones beside it may come from a few places
//! further down when their pictures suit it better.

use kobo_sdk::{StoryArea, StoryLook};

/// How many articles waiting are considered for a page.
pub const WINDOW: usize = 6;
/// A picture is not enlarged past this. Twice its size it is soft; much more
/// and it is a blur.
const MOST_ENLARGED: f32 = 2.2;
/// No more than half of a picture is cropped away.
const LEAST_KEPT: f32 = 0.5;

/// One way of dividing a page: the parts in reading order, each as left, top,
/// width and height in hundredths, and the ways that part may be set.
struct Layout {
    parts: &'static [([u32; 4], &'static [StoryLook])],
}

use StoryLook::{Above, Beside, Over, Words};

const LAYOUTS: [Layout; 9] = [
    // One article.
    Layout {
        parts: &[([0, 0, 100, 100], &[Over, Words])],
    },
    // A lead over another article.
    Layout {
        parts: &[
            ([0, 0, 100, 60], &[Over]),
            ([0, 60, 100, 40], &[Beside, Words]),
        ],
    },
    // Two of equal weight, one above the other.
    Layout {
        parts: &[([0, 0, 100, 50], &[Over]), ([0, 50, 100, 50], &[Over])],
    },
    // Two tall pictures side by side.
    Layout {
        parts: &[
            ([0, 0, 50, 100], &[Over, Above]),
            ([50, 0, 50, 100], &[Over, Above]),
        ],
    },
    // A lead over two columns.
    Layout {
        parts: &[
            ([0, 0, 100, 50], &[Over]),
            ([0, 50, 50, 50], &[Above, Words]),
            ([50, 50, 50, 50], &[Above, Words]),
        ],
    },
    // One tall picture, with two articles down the other side.
    Layout {
        parts: &[
            ([0, 0, 50, 100], &[Over]),
            ([50, 0, 50, 50], &[Above, Words]),
            ([50, 50, 50, 50], &[Above, Words]),
        ],
    },
    // A lead over two rows.
    Layout {
        parts: &[
            ([0, 0, 100, 46], &[Over]),
            ([0, 46, 100, 27], &[Beside, Words]),
            ([0, 73, 100, 27], &[Beside, Words]),
        ],
    },
    // Four to a page.
    Layout {
        parts: &[
            ([0, 0, 50, 50], &[Above, Words]),
            ([50, 0, 50, 50], &[Above, Words]),
            ([0, 50, 50, 50], &[Above, Words]),
            ([50, 50, 50, 50], &[Above, Words]),
        ],
    },
    // A lead over three rows.
    Layout {
        parts: &[
            ([0, 0, 100, 40], &[Over]),
            ([0, 40, 100, 20], &[Beside, Words]),
            ([0, 60, 100, 20], &[Beside, Words]),
            ([0, 80, 100, 20], &[Beside, Words]),
        ],
    },
];

/// How many articles each page would like to have. Only a leaning: a page
/// whose pictures suit another number better has that number.
const RHYTHM: [usize; 8] = [1, 3, 2, 4, 1, 3, 4, 2];

/// A page as it was decided: which layout, and what is in each part of it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Spread {
    layout: usize,
    /// The articles in reading order, by library id.
    pub ids: Vec<String>,
    pub looks: Vec<StoryLook>,
}

/// What decides where an article goes: its id, and the size of its picture,
/// or nothing when it has none.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub art: Option<(u32, u32)>,
}

impl Spread {
    /// The part of a page `size` each article has. Several to a page leave
    /// `foot` at the bottom for the line saying where in the shelf this is.
    pub fn areas(&self, size: (u32, u32), foot: u32) -> Vec<StoryArea> {
        areas(self.layout, size, foot)
    }
}

/// Every part of `layout` on a page `size`. A page held sideways is divided
/// the other way about, so a lead is still the larger and squarer part.
fn areas(layout: usize, size: (u32, u32), foot: u32) -> Vec<StoryArea> {
    let parts = LAYOUTS[layout].parts;
    let (width, height) = size;
    let height = if parts.len() == 1 {
        height
    } else {
        height.saturating_sub(foot)
    };
    // White between two pictures, and none around the page.
    let gap = width.min(height) / 100;
    parts
        .iter()
        .map(|(part, _)| {
            let [mut left, mut top, mut wide, mut tall] = *part;
            if width > height {
                (left, top, wide, tall) = (top, left, tall, wide);
            }
            let at = |share: u32, whole: u32| whole * share / 100;
            let (x, y) = (at(left, width), at(top, height));
            let (right, bottom) = (at(left + wide, width), at(top + tall, height));
            StoryArea {
                x: if left > 0 { x + gap / 2 } else { x },
                y: if top > 0 { y + gap / 2 } else { y },
                width: right - x - gap / 2 * (u32::from(left > 0) + u32::from(left + wide < 100)),
                height: bottom - y - gap / 2 * (u32::from(top > 0) + u32::from(top + tall < 100)),
            }
        })
        .collect()
}

/// A side of a picture or of a place on the page, never nothing. No picture
/// this shelf reads has a side that does not fit.
fn length(pixels: u32) -> f32 {
    f32::from(u16::try_from(pixels.max(1)).unwrap_or(u16::MAX))
}

/// A number of articles, of the few a page is chosen from.
fn few(count: usize) -> f32 {
    f32::from(u8::try_from(count).unwrap_or(u8::MAX))
}

/// How well an article's picture suits one part of a page set one way, or
/// `None` when it should not be set so.
fn suits(art: Option<(u32, u32)>, area: StoryArea, look: StoryLook, page: u32) -> Option<f32> {
    if look == Words {
        // An article that has a picture is worth more with it.
        return Some(if art.is_some() { 0.2 } else { 0.7 });
    }
    let (wide, tall) = art?;
    let place = area.art(look, page, (wide, tall))?;
    let (wide, tall) = (length(wide), length(tall));
    let (across, down) = (length(place.width), length(place.height));
    let shapes = (wide / tall) / (across / down);
    let kept = shapes.min(1.0 / shapes);
    let enlarged = (across / wide).max(down / tall);
    if kept < LEAST_KEPT || enlarged > MOST_ENLARGED {
        return None;
    }
    let sharp = 1.0 - 0.25 * (enlarged - 1.0).max(0.0);
    let weight = match look {
        Over => 1.1,
        Above => 1.0,
        _ => 0.9,
    };
    Some(weight * kept * sharp)
}

/// The best way of setting one article in one part, and its score.
fn best_look(
    art: Option<(u32, u32)>,
    area: StoryArea,
    looks: &[StoryLook],
    page: u32,
) -> Option<(f32, StoryLook)> {
    looks
        .iter()
        .filter_map(|&look| Some((suits(art, area, look, page)?, look)))
        .max_by(|one, other| one.0.total_cmp(&other.0))
}

/// The next page: the first article waiting and up to three of those after
/// it. `None` only when nothing is waiting.
pub fn next(
    waiting: &[Candidate],
    before: &[Spread],
    size: (u32, u32),
    foot: u32,
) -> Option<Spread> {
    let wanted = RHYTHM[before.len() % RHYTHM.len()];
    compose(waiting, before.last(), size, foot, |count| {
        if count == wanted {
            0.25
        } else {
            0.0
        }
    })
}

/// A page made again of the articles it still has, after one left the shelf.
pub fn again(left: &[Candidate], size: (u32, u32), foot: u32) -> Option<Spread> {
    let all = left.len();
    compose(left, None, size, foot, |count| {
        if count == all {
            0.0
        } else {
            f32::NEG_INFINITY
        }
    })
}

fn compose(
    waiting: &[Candidate],
    before: Option<&Spread>,
    size: (u32, u32),
    foot: u32,
    leaning: impl Fn(usize) -> f32,
) -> Option<Spread> {
    let waiting = &waiting[..waiting.len().min(WINDOW)];
    waiting.first()?;
    let page = size.0.min(size.1 * 76 / 100);
    let mut best: Option<(f32, Spread)> = None;
    for (layout, plan) in LAYOUTS.iter().enumerate() {
        let count = plan.parts.len();
        let leaning = leaning(count);
        if count > waiting.len() || leaning == f32::NEG_INFINITY {
            continue;
        }
        let areas = areas(layout, size, foot);
        // What every article waiting would be in every part, worked out once.
        let table: Vec<Vec<Option<(f32, StoryLook)>>> = plan
            .parts
            .iter()
            .zip(&areas)
            .map(|((_, looks), &area)| {
                waiting
                    .iter()
                    .map(|article| best_look(article.art, area, looks, page))
                    .collect()
            })
            .collect();
        let repeats = before.is_some_and(|before| before.layout == layout);
        let base = leaning - if repeats { 0.35 } else { 0.0 };
        let mut chosen = Vec::with_capacity(count);
        search(&table, &mut chosen, 0.0, &mut |score, chosen| {
            let score = base + score / few(count);
            if best.as_ref().is_none_or(|(most, _)| score > *most) {
                let looks = chosen
                    .iter()
                    .enumerate()
                    .filter_map(|(part, &article)| Some(table[part][article]?.1))
                    .collect();
                best = Some((
                    score,
                    Spread {
                        layout,
                        ids: chosen
                            .iter()
                            .map(|&article| waiting[article].id.clone())
                            .collect(),
                        looks,
                    },
                ));
            }
        });
    }
    best.map(|(_, spread)| spread)
}

/// Every way of putting the articles waiting into the parts, the first of
/// them in one part or another.
fn search(
    table: &[Vec<Option<(f32, StoryLook)>>],
    chosen: &mut Vec<usize>,
    score: f32,
    found: &mut impl FnMut(f32, &[usize]),
) {
    let part = chosen.len();
    if part == table.len() {
        if chosen.contains(&0) {
            found(score, chosen);
        }
        return;
    }
    for (article, suited) in table[part].iter().enumerate() {
        let Some((suited, _)) = suited else { continue };
        if chosen.contains(&article) {
            continue;
        }
        chosen.push(article);
        // Coming forward costs a little, so of two pages as good as each
        // other the one nearer the shelf's order is shown.
        let moved = few(article.saturating_sub(part)) * 0.03;
        search(table, chosen, score + suited - moved, found);
        chosen.pop();
    }
}

/// Every way a page can be divided, for tests of what a finger finds on one.
#[cfg(test)]
pub fn every_way(size: (u32, u32), foot: u32) -> Vec<Vec<StoryArea>> {
    (0..LAYOUTS.len())
        .map(|layout| areas(layout, size, foot))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (u32, u32) = (1072, 1448);

    fn article(id: &str, art: Option<(u32, u32)>) -> Candidate {
        Candidate {
            id: id.to_owned(),
            art,
        }
    }

    fn whole_shelf(shelf: &[Candidate], size: (u32, u32)) -> Vec<Spread> {
        let mut left = shelf.to_vec();
        let mut pages: Vec<Spread> = Vec::new();
        while let Some(page) = next(&left, &pages, size, 70) {
            assert!(page.ids.contains(&left[0].id), "the first waiting is next");
            left.retain(|article| !page.ids.contains(&article.id));
            pages.push(page);
        }
        pages
    }

    #[test]
    fn a_picture_goes_where_its_shape_belongs() {
        let tall = next(&[article("tall", Some((1200, 1600)))], &[], PAGE, 70).unwrap();
        assert_eq!(tall.looks, [Over]);
        // Too small to fill a page: enlarged that far it is a blur.
        let small = next(&[article("small", Some((300, 200)))], &[], PAGE, 70).unwrap();
        assert_eq!(small.looks, [Words]);
        // A picture four times as wide as it is tall fits no tall space.
        let strip = [
            article("strip", Some((1600, 400))),
            article("two", None),
            article("three", None),
        ];
        let page = next(&strip, &[], PAGE, 70).unwrap();
        let at = page.ids.iter().position(|id| id == "strip").unwrap();
        let area = page.areas(PAGE, 70)[at];
        assert!(
            page.looks[at] == Words || area.width > area.height,
            "{page:?}"
        );
    }

    #[test]
    fn every_article_is_on_one_page_and_no_two_pages_running_are_alike() {
        let shapes = [
            Some((1200, 1600)),
            Some((1600, 1000)),
            None,
            Some((600, 400)),
            Some((900, 900)),
            None,
            Some((300, 200)),
            Some((700, 1100)),
        ];
        let shelf: Vec<Candidate> = (0..60)
            .map(|n| article(&n.to_string(), shapes[n * 5 % shapes.len()]))
            .collect();
        for size in [PAGE, (1264, 1680), (1448, 1072)] {
            let pages = whole_shelf(&shelf, size);
            let mut ids: Vec<u32> = pages
                .iter()
                .flat_map(|page| page.ids.iter().map(|id| id.parse().unwrap()))
                .collect();
            ids.sort_unstable();
            assert_eq!(ids, (0..60).collect::<Vec<_>>());
            for pair in pages.windows(2) {
                assert_ne!(pair[0].layout, pair[1].layout, "{size:?}");
            }
            let counts: std::collections::BTreeSet<usize> =
                pages.iter().map(|page| page.ids.len()).collect();
            assert!(counts.len() >= 3, "{size:?}: only {counts:?} to a page");
        }
    }

    #[test]
    fn a_shelf_with_no_pictures_at_all_still_varies() {
        let shelf: Vec<Candidate> = (0..12).map(|n| article(&n.to_string(), None)).collect();
        let pages = whole_shelf(&shelf, PAGE);
        assert!(pages.len() > 3 && pages.iter().any(|page| page.ids.len() > 1));
        assert!(pages
            .iter()
            .all(|page| page.looks.iter().all(|look| *look == Words)));
    }

    #[test]
    fn the_parts_of_a_page_stay_on_it_and_never_overlap() {
        for size in [PAGE, (1264, 1680), (1448, 1072), (1680, 1264)] {
            for (layout, plan) in LAYOUTS.iter().enumerate() {
                let foot = if plan.parts.len() == 1 { 0 } else { 70 };
                let areas = areas(layout, size, foot);
                for (at, one) in areas.iter().enumerate() {
                    assert!(one.x + one.width <= size.0, "{layout} {size:?} {one:?}");
                    assert!(
                        one.y + one.height <= size.1 - foot,
                        "{layout} {size:?} {one:?}"
                    );
                    for other in &areas[at + 1..] {
                        let apart = one.x + one.width <= other.x
                            || other.x + other.width <= one.x
                            || one.y + one.height <= other.y
                            || other.y + other.height <= one.y;
                        assert!(apart, "{layout} {size:?} {one:?} {other:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_page_an_article_left_is_set_again_with_all_that_are_left() {
        let left = [
            article("one", Some((1600, 1000))),
            article("two", None),
            article("three", Some((600, 400))),
        ];
        for count in 1..=3 {
            let page = again(&left[..count], PAGE, 70).unwrap();
            assert_eq!(page.ids.len(), count);
        }
        assert_eq!(again(&[], PAGE, 70), None);
    }
}
