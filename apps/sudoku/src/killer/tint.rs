//! Colouring the regions of a small map so that no two that touch look alike.
//!
//! Four greys are always enough for a flat map. The search takes the region
//! with the fewest greys left to it next, which on these boards settles nearly
//! every map without having to take anything back.

/// The four greys, lightest first. They are neighbours among the panel's
/// sixteen, so a map stays quiet under what is written on it.
pub const TONES: [u8; 4] = [255, 238, 221, 204];

/// Which of the four greys each region has, for a board `side` squares wide
/// whose squares are in `regions`.
pub fn map(regions: &[usize], side: usize) -> Vec<usize> {
    let count = regions.iter().max().map_or(0, |most| most + 1);
    let mut beside = vec![Vec::new(); count];
    for (square, &region) in regions.iter().enumerate() {
        let right = (square % side + 1 < side).then_some(square + 1);
        for other in [right, Some(square + side)].into_iter().flatten() {
            if let Some(&other) = regions.get(other) {
                if other != region && !beside[region].contains(&other) {
                    beside[region].push(other);
                    beside[other].push(region);
                }
            }
        }
    }
    let mut chosen = vec![None; count];
    settle(&beside, &mut chosen);
    chosen.into_iter().map(|tone| tone.unwrap_or(0)).collect()
}

fn settle(beside: &[Vec<usize>], chosen: &mut [Option<usize>]) -> bool {
    let open = |region: usize, chosen: &[Option<usize>]| -> Vec<usize> {
        // The lightest grey that will do, so that the darkest is kept for the
        // few places where a map cannot do without it.
        (0..TONES.len())
            .filter(|&tone| {
                beside[region]
                    .iter()
                    .all(|&next| chosen[next] != Some(tone))
            })
            .collect()
    };
    let next = (0..chosen.len())
        .filter(|&region| chosen[region].is_none())
        .min_by_key(|&region| {
            (
                open(region, chosen).len(),
                usize::MAX - beside[region].len(),
            )
        });
    let Some(region) = next else {
        return true;
    };
    for tone in open(region, chosen) {
        chosen[region] = Some(tone);
        if settle(beside, chosen) {
            return true;
        }
    }
    chosen[region] = None;
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::killer::game::pack;

    #[test]
    fn no_two_regions_that_touch_have_the_same_grey_on_any_puzzle() {
        for (at, puzzle) in pack().iter().enumerate() {
            let regions = super::super::draw::regions(puzzle);
            let side = super::super::draw::squares(puzzle);
            let tones = map(regions, side);
            for square in 0..side * side {
                for other in [
                    (square % side + 1 < side).then_some(square + 1),
                    (square + side < side * side).then_some(square + side),
                ]
                .into_iter()
                .flatten()
                {
                    if regions[square] != regions[other] {
                        assert_ne!(tones[regions[square]], tones[regions[other]], "{at}");
                    }
                }
            }
        }
    }
}
