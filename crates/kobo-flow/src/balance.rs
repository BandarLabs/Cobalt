//! Lines of a flexible box that are to be about as long as each other.

use std::ops::Range;

/// How many ways to part the items are looked at before the usual one has to
/// do, and how many places are kept in mind for that. A page may put as many
/// items in one box as it likes.
const TRIES: usize = 4_000_000;
const PLACES: usize = 400_000;
/// What sizes may be off by, as they are sums of many.
const OFF: f64 = 0.01;

/// Items one after the other, a new line wherever the next one does not fit.
fn filled(sizes: &[f64], gap: f64, limit: f64) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let (mut from, mut used) = (0, 0.0);
    for (n, own) in sizes.iter().enumerate() {
        if n > from && used + gap + own > limit + OFF {
            lines.push(from..n);
            (from, used) = (n, *own);
        } else {
            used += own + if n > from { gap } else { 0.0 };
        }
    }
    if !sizes.is_empty() {
        lines.push(from..sizes.len());
    }
    lines
}

/// Which items stand in which line, where there are no more lines than it takes
/// for all to fit, but at least so many, and the longest of them are as short
/// as can be. Among those that are as good as each other the first lines have
/// the most items.
pub(crate) fn split(sizes: &[f64], gap: f64, limit: f64, at_least: usize) -> Vec<Range<usize>> {
    let greedy = filled(sizes, gap, limit);
    let n = sizes.len();
    let count = greedy.len().max(at_least).min(n);
    if count < 2 {
        return greedy;
    }
    if count == n {
        return (0..n).map(|i| i..i + 1).collect();
    }
    if count.saturating_mul(n + 1) > PLACES {
        return greedy;
    }
    // How far it is from the start to each item, with the gaps before it.
    let mut ends = Vec::with_capacity(n + 1);
    let mut at = 0.0;
    ends.push(at);
    for own in sizes {
        at += own + gap;
        ends.push(at);
    }
    let long = |from: usize, to: usize| ends[to] - ends[from] - gap;
    let fits = |from: usize, to: usize| to == from + 1 || long(from, to) <= limit + OFF;
    // The best that the items from one on come to in the last lines, for one
    // more line each time, and where the first of those lines ends.
    let mut best: Vec<f64> = (0..=n)
        .map(|i| match i < n && fits(i, n) {
            true => long(i, n).powi(2),
            false => f64::INFINITY,
        })
        .collect();
    let mut cuts = vec![n as u32; count * (n + 1)];
    let mut tries = 0;
    for rest in 1..count {
        let mut next = vec![f64::INFINITY; n + 1];
        // So many items are left at least for the lines before this one.
        for i in count - 1 - rest..n - rest {
            let mut low = f64::INFINITY;
            let mut cut = n;
            for (to, after) in best.iter().enumerate().take(n - rest + 1).skip(i + 1) {
                tries += 1;
                if !fits(i, to) {
                    break;
                }
                let own = long(i, to).powi(2);
                if own > low * (1.0 + 1e-9) {
                    break;
                }
                let all = own + after;
                if all.is_finite() && all <= low * (1.0 + 1e-9) {
                    (low, cut) = (all.min(low), to);
                }
            }
            next[i] = low;
            cuts[rest * (n + 1) + i] = cut as u32;
            if tries > TRIES {
                return greedy;
            }
        }
        best = next;
    }
    if !best.first().is_some_and(|b| b.is_finite()) {
        return greedy;
    }
    let mut lines = Vec::with_capacity(count);
    let mut from = 0;
    for rest in (0..count).rev() {
        let to = cuts[rest * (n + 1) + from] as usize;
        lines.push(from..to);
        from = to;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::split;

    fn ends(sizes: &[f64], gap: f64, limit: f64, at_least: usize) -> Vec<usize> {
        let lines = split(sizes, gap, limit, at_least);
        lines.iter().map(|r| r.end).collect()
    }

    #[test]
    fn lines_are_as_even_as_they_can_be() {
        // Filled one after the other the last one would stand alone.
        assert_eq!(ends(&[30.0; 4], 0.0, 90.0, 1), [2, 4]);
        assert_eq!(ends(&[80.0, 40.0, 40.0], 20.0, 200.0, 2), [1, 3]);
        assert_eq!(ends(&[10.0, 10.0, 60.0, 50.0], 0.0, 80.0, 1), [3, 4]);
    }

    #[test]
    fn the_first_lines_have_more_items_where_that_is_as_good() {
        assert_eq!(ends(&[20.0; 3], 0.0, 40.0, 1), [2, 3]);
        assert_eq!(ends(&[20.0; 5], 0.0, 40.0, 1), [2, 4, 5]);
        assert_eq!(ends(&[0.0; 3], 0.0, 40.0, 2), [2, 3]);
    }

    #[test]
    fn there_are_as_many_lines_as_asked_for_but_none_without_an_item() {
        assert_eq!(ends(&[10.0; 3], 0.0, f64::INFINITY, 1), [3]);
        assert_eq!(ends(&[10.0; 3], 0.0, f64::INFINITY, 3), [1, 2, 3]);
        assert_eq!(ends(&[10.0; 3], 0.0, f64::INFINITY, 9), [1, 2, 3]);
        assert!(ends(&[], 0.0, 100.0, 4).is_empty());
    }

    #[test]
    fn an_item_that_fits_nowhere_has_a_line_of_its_own() {
        assert_eq!(ends(&[10.0, 300.0, 10.0, 10.0], 0.0, 100.0, 1), [1, 2, 4]);
    }

    #[test]
    fn very_many_items_are_parted_in_a_moment() {
        let lines = split(&vec![10.0; 100_000], 0.0, 100.0, 1);
        assert_eq!(lines.len(), 10_000);
        assert_eq!(lines.last().map(|r| r.end), Some(100_000));
        let lines = split(&vec![1.0; 4000], 0.0, f64::INFINITY, 50);
        assert_eq!(lines.last().map(|r| r.end), Some(4000));
    }
}
