//! Where things go on the drawn library: the book in hand, then every other
//! book as a row, then those there are to download, then how to add more.
//!
//! What goes on a page and where it goes are worked out by the same sums, so
//! a page is never given more than it has room for.

use kobo_sdk::{Drawing, Part, Room};
use std::ops::RangeInclusive;

/// The margin of the page.
pub const EDGE: i32 = 48;
/// Where the page begins under its title.
pub const TOP: i32 = Drawing::UNDER_TITLE + 32;
/// A row is between these, by how many there are to share the page.
const ROW: RangeInclusive<i32> = LEAST..=150;
pub const LEAST: i32 = 132;
/// From the book in hand to what is under it.
const UNDER_LEAD: i32 = 32;
/// The line that says what the rows under it are.
pub const HEAD: i32 = 76;
/// The words on how to add books of one's own.
pub const GUIDE: i32 = 168;
/// The least left bare at the foot of the page.
const FOOT: i32 = 12;
/// Under the art of the book in hand, for how far in it is.
const LISTENED: i32 = 100;

/// What there is to lay out, from which each page follows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stock {
    /// How many books are on the reader. What is counted past them is there
    /// to download.
    pub books: usize,
    /// Whether somebody has put a book of their own here. Until then the
    /// first page says how, and after that the last one does.
    pub own: bool,
    /// Whether it is known how far in the book in hand is, which is a line of
    /// its own under the art. One never opened has none, and a page that kept
    /// room for it had a hole where the next book could be.
    pub placed: bool,
    /// Whether it goes over more than one page, which leaves less of each for
    /// the way to the others.
    pub turns: bool,
}

/// Where everything on one page is.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Plan {
    pub lead: Option<Part>,
    /// One for each of the page's books after the lead, in order.
    pub rows: Vec<Part>,
    /// The top of the line over those to download.
    pub head: Option<i32>,
    /// The top of the words on adding more.
    pub guide: Option<i32>,
}

/// How large the art of the book in hand is.
pub fn art_side(down: i32) -> i32 {
    (down * 300 / 1250).clamp(240, 440)
}

/// `count` rows down from `top`, each as tall as the next.
pub fn rows(across: i32, top: i32, count: usize, each: i32) -> impl Iterator<Item = Part> {
    (0..deep(count)).map(move |nth| Part::new(EDGE, top + nth * each, across - 2 * EDGE, each))
}

/// How tall each of `count` rows is, to share out `room`.
pub fn shared(room: i32, count: usize) -> i32 {
    (room / deep(count).max(1)).clamp(*ROW.start(), *ROW.end())
}

fn deep(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

/// How many of the classics go under one that has the page.
pub fn under(room: Room, top: i32) -> usize {
    let rows = Room::fit(room.down() - top - HEAD - FOOT, *ROW.start(), 1);
    usize::try_from(rows).unwrap_or(1)
}

impl Stock {
    /// How many of a page's rows are books here, and how many are not.
    fn split(self, page: &[usize], first: bool) -> (usize, usize) {
        let rows = &page[usize::from(first).min(page.len())..];
        let here = rows.iter().filter(|index| **index < self.books).count();
        (here, rows.len() - here)
    }

    /// How tall the art and controls of the book in hand are.
    fn lead(self, room: Room) -> i32 {
        let listened = if self.placed { LISTENED } else { 0 };
        art_side(room.down()) + listened
    }

    /// What of a page is not rows.
    fn taken(self, room: Room, page: &[usize], first: bool, guided: bool) -> i32 {
        let (_, offered) = self.split(page, first);
        let mut taken = TOP + FOOT;
        if self.turns {
            taken += Drawing::TURN;
        }
        if first {
            taken += self.lead(room) + UNDER_LEAD;
        }
        if offered > 0 {
            taken += HEAD;
        }
        if guided {
            taken += GUIDE;
        }
        taken
    }

    fn fits(self, room: Room, page: &[usize], first: bool, guided: bool) -> bool {
        let rows = deep(page.len() - usize::from(first));
        self.taken(room, page, first, guided) + rows * ROW.start() <= room.down()
    }

    /// `order` a page at a time.
    pub fn pages(self, room: Room, order: &[usize]) -> Vec<Vec<usize>> {
        let pages = self.over(1).split_up(room, order);
        if pages.len() < 2 {
            return pages;
        }
        self.over(pages.len()).split_up(room, order)
    }

    /// The same books, known to go over so many pages.
    pub fn over(self, pages: usize) -> Self {
        Self {
            turns: pages > 1,
            ..self
        }
    }

    fn split_up(self, room: Room, order: &[usize]) -> Vec<Vec<usize>> {
        let mut pages: Vec<Vec<usize>> = Vec::new();
        let mut rest = order;
        while !rest.is_empty() {
            let first = pages.is_empty();
            let guided = first && !self.own;
            let mut most = 1;
            while most < rest.len() && self.fits(room, &rest[..=most], first, guided) {
                most += 1;
            }
            let (page, after) = rest.split_at(most);
            pages.push(page.to_vec());
            rest = after;
        }
        // Somebody with more than a page of books is told how to add another
        // after the last of them, which moves some of those over if it must.
        if self.own && pages.len() > 1 {
            let last = pages.last_mut().expect("more than one page");
            let mut over = Vec::new();
            while last.len() > 1 && !self.fits(room, last, false, true) {
                over.extend(last.pop());
            }
            if !over.is_empty() {
                over.reverse();
                pages.push(over);
            }
        }
        pages
    }

    /// Whether the words on adding books are on page `nth` of `pages`.
    pub fn guided(self, room: Room, pages: &[Vec<usize>], nth: usize) -> bool {
        if !self.own {
            return nth == 0;
        }
        nth + 1 == pages.len() && self.fits(room, &pages[nth], nth == 0, true)
    }

    /// Where everything on `page` goes.
    pub fn plan(self, room: Room, page: &[usize], first: bool, guided: bool) -> Plan {
        let across = room.across;
        let (here, offered) = self.split(page, first);
        let taken = self.taken(room, page, first, guided);
        let each = shared(room.down() - taken, here + offered);
        let mut plan = Plan::default();
        let mut y = TOP;
        if first {
            let lead = Part::new(EDGE, y, across - 2 * EDGE, self.lead(room));
            y += lead.height + UNDER_LEAD;
            plan.lead = Some(lead);
        }
        plan.rows.extend(rows(across, y, here, each));
        y += deep(here) * each;
        if offered > 0 {
            plan.head = Some(y);
            y += HEAD;
            plan.rows.extend(rows(across, y, offered, each));
            y += deep(offered) * each;
        }
        plan.guide = guided.then_some(y);
        plan
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
pub mod tests;
