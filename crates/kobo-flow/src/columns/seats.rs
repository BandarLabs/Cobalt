//! Which rows or lanes the items of a flexible box or a grid stand in.
//!
//! Only their layout knows that: an item may be shorter than its row, or
//! reach out of it, so it cannot be told from where things came to stand.

use super::{Flow, Id};
use crate::style::{AlignItems, Len, Look, Track};
use crate::Kind;
use std::rc::Rc;

/// An item and the rows or lanes it goes over, up to the one before `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Seat {
    pub id: Id,
    pub from: usize,
    pub to: usize,
    /// It is as high as its rows are.
    pub stretches: bool,
}
/// Where a row begins, from the upper edge of its box, and how high it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Row {
    pub at: f32,
    pub size: f32,
    /// It gets higher when what is in it does.
    pub grows: bool,
}
#[derive(Debug, Default)]
pub(crate) struct Seats {
    /// Nothing for lanes, in which items follow each other down the page.
    pub rows: Vec<Row>,
    /// How many lanes there are side by side, 0 for rows.
    pub lanes: usize,
    pub all: Vec<Seat>,
}

impl Seats {
    /// Rows from the first one down the page on, whatever order they were laid
    /// out in.
    pub(crate) fn of_rows(rows: Vec<Row>, mut all: Vec<Seat>) -> Seats {
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|&a, &b| rows[a].at.total_cmp(&rows[b].at));
        let mut turned = vec![0; rows.len()];
        for (new, &old) in order.iter().enumerate() {
            turned[old] = new;
        }
        all.retain(|s| s.from < s.to && s.to <= rows.len());
        for s in &mut all {
            let (a, b) = (turned[s.from], turned[s.to - 1]);
            (s.from, s.to) = (a.min(b), a.max(b) + 1);
        }
        all.sort_by_key(|s| s.from);
        Seats {
            rows: order.into_iter().map(|i| rows[i]).collect(),
            lanes: 0,
            all,
        }
    }
    pub(crate) fn of_lanes(lanes: usize, mut all: Vec<Seat>) -> Seats {
        all.retain(|s| s.from < s.to && s.to <= lanes);
        Seats {
            rows: Vec::new(),
            lanes,
            all,
        }
    }
    /// Those that begin in a row.
    pub(crate) fn in_row(&self, row: usize) -> &[Seat] {
        let from = self.all.partition_point(|s| s.from < row);
        let to = self.all.partition_point(|s| s.from <= row);
        &self.all[from..to]
    }
}

impl Flow {
    pub(crate) fn keep_seats(&mut self, id: Id, seats: Seats) {
        self.node_mut(id).rare().seats = Some(Rc::new(seats));
    }
    /// Whether an item of a grid is as high as its area.
    pub(crate) fn fills_area(&self, id: Id, around: &Look) -> bool {
        let n = self.node(id);
        let own = n.look.tracks.as_ref().and_then(|t| t.align_self);
        let up = around.tracks.as_ref().and_then(|t| t.align_items);
        n.look.size[around.mode.block()].is_auto()
            && match AlignItems::of(own, up) {
                Some(AlignItems::Stretch) => true,
                None => !matches!(n.kind, Kind::Replaced(r) if !r.is_field),
                _ => false,
            }
    }
}
/// Whether a row gets higher with what is in it, in a grid whose own height
/// goes by its contents or does not.
pub(crate) fn may_grow(track: Option<&Track>, is_open: bool) -> bool {
    match track.map(|t| t.least) {
        None | Some(Len::Auto | Len::MinContent | Len::MaxContent | Len::FitContent) => true,
        Some(l) => l == Len::ZERO && is_open,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_that_go_up_the_page_are_counted_from_the_top() {
        let row = |at| Row {
            at,
            size: 10.,
            grows: true,
        };
        let seat = |id, from, to| Seat {
            id,
            from,
            to,
            stretches: false,
        };
        let s = Seats::of_rows(
            vec![row(20.), row(10.), row(0.)],
            vec![seat(1, 0, 1), seat(2, 1, 3)],
        );
        assert_eq!(
            s.rows.iter().map(|r| r.at).collect::<Vec<_>>(),
            [0., 10., 20.]
        );
        assert_eq!(s.all, [seat(2, 0, 2), seat(1, 2, 3)]);
        assert_eq!(s.in_row(0), [seat(2, 0, 2)]);
        assert!(s.in_row(1).is_empty());
    }
}
