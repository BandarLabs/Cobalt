//! Who has which memory: see [`crate::board`].
//!
//! A page asks for as much as its tiles need. The window opens what is made for
//! it, and only when it says that it has it does the page get it as well.

use super::{tell, Broker};
use crate::board::{place_of, Board, KIND, MOST};
use crate::wire::Msg;
use std::os::unix::net::UnixStream;

/// What the broker knows of the memory of one page.
#[derive(Default)]
pub struct Lent {
    /// Where the page takes it from.
    to: Option<UnixStream>,
    size: usize,
    /// What the page counts its wishes by.
    turn: u64,
    /// None has the number nought.
    number: u64,
    /// Until both have it.
    board: Option<Board>,
}

impl Lent {
    /// For a page that takes it from the other end of this.
    pub fn over(to: UnixStream) -> Lent {
        Lent {
            to: Some(to),
            ..Lent::default()
        }
    }
}

impl Broker {
    pub(super) fn window_says_of_board(&mut self, m: &Msg) {
        if m.bytes(0) == b"can" {
            self.lends = true;
            return;
        }
        let number = m.get::<u64>(1);
        let Some(p) = self.pages.values_mut().map(|p| &mut p.1).find(|p| {
            // Pages that have none are not meant by a message of nothing.
            number > 0 && p.lent.number == number
        }) else {
            return;
        };
        match m.bytes(0) {
            b"yes" => {
                let (Some(board), Some(to)) = (p.lent.board.take(), &p.lent.to) else {
                    return;
                };
                if board.goes_to(to).is_ok() {
                    let news = Msg::new(KIND, 0).with("new").num(number);
                    let _ = p.to.send(news.num(p.lent.size).num(p.lent.turn));
                }
            }
            b"free" => _ = p.to.send(m.clone()),
            _ => {}
        }
    }
    /// A page asks for some, or gives up what it has.
    pub(super) fn page_asks_for_board(&mut self, tab: u32, page: u64, m: &Msg) {
        self.ends_lending(page);
        let size = m.get::<usize>(0);
        if !self.lends || !(1..=MOST).contains(&size) {
            return;
        }
        let Some((_, p)) = self.pages.get_mut(&page) else {
            return;
        };
        let Ok(board) = Board::new(size) else { return };
        self.boards += 1;
        let news = Msg::new(KIND, tab).with("new").num(self.boards);
        tell(&news.num(size).with(&*board.name));
        p.lent.board = Some(board);
        (p.lent.size, p.lent.turn, p.lent.number) = (size, m.get(1), self.boards);
    }
    /// The window lets go of what this page had.
    pub(super) fn ends_lending(&mut self, page: u64) {
        if let Some((tab, p)) = self.pages.get_mut(&page) {
            p.lent.board = None;
            let number = std::mem::take(&mut p.lent.number);
            if number > 0 {
                tell(&Msg::new(KIND, *tab).with("gone").num(number));
            }
        }
    }
    /// The window does not hear of a tile, so its place is free again.
    pub(super) fn is_not_shown(&self, page: u64, m: &Msg) {
        let Some((number, place)) = place_of(m) else {
            return;
        };
        if let Some((_, p)) = self.pages.get(&page) {
            let _ =
                p.to.send(Msg::new(KIND, 0).with("free").num(number).num(place));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::{tests::broker, TOLD};

    fn told() -> Vec<String> {
        let all = TOLD.with(|t| std::mem::take(&mut *t.borrow_mut()));
        let all = all.iter().filter(|m| m.kind == KIND);
        all.map(|m| format!("{} {} {}", m.tab, m.text(0), m.text(1)))
            .collect()
    }
    /// What the page of the first tab hears, of a broker that has two.
    fn lender() -> (Broker, std::sync::mpsc::Receiver<Msg>, UnixStream) {
        let (mut b, _) = broker();
        let (to, hears) = std::sync::mpsc::channel();
        let (gives, takes) = UnixStream::pair().unwrap();
        takes.set_nonblocking(true).unwrap();
        let p = &mut b.pages.get_mut(&1).unwrap().1;
        (p.to, p.lent.to) = (to, Some(gives));
        told();
        (b, hears, takes)
    }
    fn asks(b: &mut Broker, size: usize, turn: u64) {
        b.page(1, Msg::new(KIND, 0).num(size).num(turn));
    }
    fn says(b: &mut Broker, what: &str, number: u64) {
        b.window(Msg::new(KIND, 1).with(what).num(number).num(1));
    }

    #[test]
    fn a_page_gets_memory_once_the_window_has_it_too() {
        let (mut b, hears, takes) = lender();
        let is_given = || std::io::Read::read(&mut &takes, &mut [0]).is_ok();
        // This window does not say that it can read any.
        asks(&mut b, 1 << 20, 1);
        assert!(told().is_empty());
        says(&mut b, "can", 0);
        for size in [0, MOST + 1] {
            asks(&mut b, size, 1);
        }
        assert!(told().is_empty());

        asks(&mut b, 1 << 20, 4);
        assert_eq!(told(), ["1 new 1"]);
        // One that it has not been told of does not help.
        says(&mut b, "yes", 2);
        assert!(hears.try_recv().is_err() && !is_given());
        says(&mut b, "yes", 1);
        assert!(is_given());
        let m = hears.try_recv().unwrap();
        let said: Vec<String> = (0..4).map(|n| m.text(n)).collect();
        assert_eq!(said, ["new", "1", "1048576", "4"]);
        // It is given once.
        says(&mut b, "yes", 1);
        assert!(hears.try_recv().is_err() && !is_given());
        says(&mut b, "free", 1);
        assert_eq!(hears.try_recv().unwrap().text(0), "free");

        // Another takes its place, and the end of the page that of this one.
        asks(&mut b, 2 << 20, 5);
        assert_eq!(told(), ["1 gone 1", "1 new 2"]);
        b.end(1);
        assert_eq!(told(), ["1 gone 2"]);
    }
    #[test]
    fn the_place_of_a_tile_that_nobody_hears_of_is_free_again() {
        let (mut b, hears, _takes) = lender();
        let mut tile = Msg::new(b'i', 0);
        for _ in 0..9 {
            tile = tile.with("");
        }
        let tile = tile.with("3 1 99 9");
        b.page(1, tile.clone());
        assert!(hears.try_recv().is_err());
        b.tabs.get_mut(&1).unwrap().page = None;
        b.page(1, tile);
        let m = hears.try_recv().unwrap();
        assert_eq!(
            (m.text(0), m.text(1), m.text(2)),
            ("free".into(), "3".into(), "1".into())
        );
    }
}
