//! The way somebody took through a tab: whole pages, and the steps that pages
//! made within themselves. Back and Forward go through both alike.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stop {
    pub url: String,
    pub title: String,
    /// How far down it was when it was left.
    pub top: f64,
    /// Which loaded page this step was made in. Only that one can go back to it
    /// by itself.
    page: u32,
}
impl Stop {
    fn at(url: &str, page: u32) -> Stop {
        Stop {
            url: url.into(),
            page,
            ..Stop::default()
        }
    }
}
/// What is to be done to go somewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    Within(isize),
    Load(String),
}
/// What becomes of the list when the page that was asked for arrives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Plan {
    #[default]
    Add,
    Replace,
    Stop(usize),
}
#[derive(Clone, Debug, Default)]
pub struct Trail {
    pub stops: Vec<Stop>,
    at: usize,
    /// Where the first step of the page that is loaded stands in the list.
    base: usize,
    /// Which of its own steps the page is at, and how many it has.
    inner: (usize, usize),
    pages: u32,
    /// What the window itself has asked for last.
    wish: Option<(String, Plan)>,
    plan: Plan,
}
const MOST: usize = 500;

impl Trail {
    /// Begins with what an earlier window had, of which nothing is loaded.
    pub fn from(url: &str, title: &str) -> Trail {
        let mut stop = Stop::at(url, 0);
        stop.title = title.into();
        Trail {
            stops: vec![stop],
            ..Trail::default()
        }
    }
    pub fn here(&self) -> Option<&Stop> {
        self.stops.get(self.at)
    }
    /// Which of the stops that is.
    pub fn at(&self) -> usize {
        self.at
    }
    pub fn url(&self) -> &str {
        self.here().map_or("", |s| &s.url)
    }
    pub fn can_go_back(&self) -> bool {
        self.at > 0
    }
    pub fn can_go_on(&self) -> bool {
        self.at + 1 < self.stops.len()
    }

    /// The way `by` steps on, if there is one.
    pub fn step(&mut self, by: isize) -> Option<Way> {
        let to = self.at.checked_add_signed(by).filter(|_| by != 0)?;
        let stop = self.stops.get(to)?;
        let is_own = (self.base..=self.base + self.inner.1).contains(&to);
        if self.pages > 0 && stop.page == self.pages && is_own {
            return Some(Way::Within(by));
        }
        self.wish = Some((stop.url.clone(), Plan::Stop(to)));
        Some(Way::Load(stop.url.clone()))
    }
    /// The page wants to go further than its own steps reach.
    pub fn leave(&mut self, left: isize) -> Option<Way> {
        let from = match left < 0 {
            true => self.base,
            false => self.base + self.inner.1,
        };
        self.step(from as isize + left - self.at as isize)
    }
    pub fn reload(&mut self) -> Option<String> {
        let url = self.here()?.url.clone();
        self.wish = Some((url.clone(), Plan::Replace));
        Some(url)
    }

    /// Another page has been asked for, by the window or by the page itself.
    pub fn begins(&mut self, url: &str, replaces: bool) {
        self.plan = match self.wish.take() {
            Some((wished, plan)) if wished == url => plan,
            _ if replaces => Plan::Replace,
            _ => Plan::Add,
        };
    }
    /// It is there. Gives how far down it was when it was last left, if it is
    /// one that somebody went back to.
    pub fn arrived(&mut self, url: &str, leaving: f64) -> Option<f64> {
        if self.pages > 0 {
            if let Some(s) = self.stops.get_mut(self.at) {
                s.top = leaving;
            }
        }
        self.pages += 1;
        self.inner = (0, 0);
        let mut restored = None;
        match std::mem::take(&mut self.plan) {
            Plan::Stop(to) if to < self.stops.len() => {
                self.at = to;
                restored = Some(self.stops[to].top);
            }
            Plan::Replace if self.at < self.stops.len() => {
                let was = &self.stops[self.at];
                restored = (was.url == url).then_some(was.top);
            }
            _ => {
                self.stops.truncate(self.at + 1);
                let over = self.stops.len().saturating_sub(MOST);
                self.stops.drain(..over);
                self.stops.push(Stop::at(url, self.pages));
                self.at = self.stops.len() - 1;
            }
        }
        let here = &mut self.stops[self.at];
        (here.url, here.page) = (url.into(), self.pages);
        self.base = self.at;
        restored
    }
    /// The page has another address, or has made or taken a step of its own.
    /// `passed` are the addresses of the steps between the last one and this.
    pub fn moved(&mut self, url: &str, now: usize, all: usize, top: f64, passed: &[String]) {
        if self.at >= self.stops.len() || now > all || all > MOST * 20 || self.pages == 0 {
            return;
        }
        let to = self.base + now;
        if now != self.inner.0 {
            self.stops[self.at].top = top;
        }
        // A step that is new ends what lay ahead. Going forward to the last
        // one that there is looks the same but for the addresses on the way.
        let is = |s: Option<&Stop>, url: &str| s.is_some_and(|s| s.url == url);
        let from = self.base + self.inner.0 + 1;
        let is_known = self.stops.get(to).is_some_and(|s| s.page == self.pages)
            && is(self.stops.get(to), url)
            && all == self.inner.1;
        let mut way = passed.iter().enumerate();
        let is_same_way = way.all(|(n, url)| is(self.stops.get(from + n), url));
        let is_new = now == all && now > self.inner.0 && !(is_known && is_same_way);
        if is_new || to >= self.stops.len() {
            self.stops.truncate(to.min(from));
            while self.stops.len() <= to {
                let passed = passed.get(self.stops.len().wrapping_sub(from));
                let url = passed.map_or(url, |u| u);
                self.stops.push(Stop::at(url, self.pages));
            }
        }
        self.at = to;
        let here = &mut self.stops[to];
        (here.url, here.page) = (url.into(), self.pages);
        self.inner = (now, all);
    }
    pub fn named(&mut self, title: &str) {
        if let Some(s) = self.stops.get_mut(self.at) {
            s.title = title.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A trail through whole pages, each of them loaded.
    fn trail(urls: &[&str]) -> Trail {
        let mut t = Trail::default();
        for u in urls {
            t.begins(u, false);
            t.arrived(u, 0.0);
        }
        t
    }
    fn urls(t: &Trail) -> Vec<&str> {
        t.stops.iter().map(|s| &*s.url).collect()
    }
    fn load(url: &str) -> Option<Way> {
        Some(Way::Load(url.into()))
    }
    fn passed(all: &[&str]) -> Vec<String> {
        all.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn back_goes_through_the_steps_of_a_page_and_then_leaves_it() {
        let mut t = trail(&["a", "b"]);
        t.moved("b1", 1, 1, 30.0, &[]);
        t.moved("b2", 2, 2, 60.0, &[]);
        assert_eq!(urls(&t), ["a", "b", "b1", "b2"]);
        assert_eq!(t.step(-1), Some(Way::Within(-1)));
        t.moved("b1", 1, 2, 0.0, &[]);
        assert_eq!((t.url(), t.can_go_on()), ("b1", true));
        assert_eq!(t.step(1), Some(Way::Within(1)));
        assert_eq!(t.step(-2), load("a"));
        t.begins("a", false);
        t.arrived("a", 0.0);
        assert_eq!(
            (t.url(), t.can_go_back(), t.can_go_on()),
            ("a", false, true)
        );
        assert_eq!(t.stops.len(), 4);
    }
    #[test]
    fn steps_that_were_made_at_once_each_have_their_own_address() {
        let mut t = trail(&["a"]);
        t.moved("a3", 3, 3, 0.0, &passed(&["a1", "a2"]));
        assert_eq!(urls(&t), ["a", "a1", "a2", "a3"]);
        t.moved("a1", 1, 3, 0.0, &[]);
        // Three new ones from the first on end the two that lay ahead.
        t.moved("c", 4, 4, 0.0, &passed(&["x", "b"]));
        assert_eq!(urls(&t), ["a", "a1", "x", "b", "c"]);
    }
    #[test]
    fn a_step_of_a_page_ends_what_lay_ahead() {
        let mut t = trail(&["a", "b"]);
        t.step(-1);
        t.begins("a", false);
        t.arrived("a", 0.0);
        t.moved("a1", 1, 1, 0.0, &[]);
        assert_eq!(urls(&t), ["a", "a1"]);
        t.moved("a", 0, 1, 0.0, &[]);
        assert_eq!(t.step(1), Some(Way::Within(1)));
        t.moved("a1", 1, 1, 0.0, &[]);
        assert_eq!(urls(&t), ["a", "a1"]);
        t.moved("a", 0, 1, 0.0, &[]);
        t.moved("other", 1, 1, 0.0, &[]);
        assert_eq!(urls(&t), ["a", "other"]);
    }
    #[test]
    fn an_address_that_is_only_replaced_is_no_step() {
        let mut t = trail(&["a"]);
        t.moved("a?x", 0, 0, 0.0, &[]);
        assert_eq!(urls(&t), ["a?x"]);
        t.begins("b", true);
        t.arrived("b", 0.0);
        assert_eq!(urls(&t), ["b"]);
        assert!(!t.can_go_back());
    }
    #[test]
    fn whoever_goes_back_is_where_they_were() {
        let mut t = trail(&["a"]);
        t.begins("b", false);
        assert_eq!(t.arrived("b", 740.0), None);
        t.step(-1);
        t.begins("a", false);
        assert_eq!(t.arrived("a", 5.0), Some(740.0));
        assert_eq!(t.reload().as_deref(), Some("a"));
        t.begins("a", false);
        assert_eq!(t.arrived("a", 90.0), Some(90.0));
        assert_eq!(urls(&t), ["a", "b"]);
    }
    #[test]
    fn going_back_that_comes_to_nothing_leaves_the_list_as_it_was() {
        let mut t = trail(&["a", "b", "c"]);
        t.step(-1);
        // Another address is typed before that one has come.
        t.begins("b", false);
        t.begins("d", false);
        t.arrived("d", 0.0);
        assert_eq!(urls(&t), ["a", "b", "c", "d"]);
        assert_eq!(t.step(-1), load("c"));
    }
    #[test]
    fn new_steps_that_end_where_old_ones_did_replace_those_between() {
        let mut t = trail(&["a"]);
        t.moved("b", 1, 1, 0.0, &[]);
        t.moved("c", 2, 2, 0.0, &[]);
        t.moved("a", 0, 2, 0.0, &[]);
        // Both were made before the window looked again.
        t.moved("c", 2, 2, 0.0, &passed(&["d"]));
        assert_eq!(urls(&t), ["a", "d", "c"]);
        // Going back and forward over them is no new way.
        t.moved("a", 0, 2, 0.0, &[]);
        t.moved("c", 2, 2, 0.0, &passed(&["d"]));
        assert_eq!(urls(&t), ["a", "d", "c"]);
        assert_eq!(t.step(-1), Some(Way::Within(-1)));
    }
    #[test]
    fn a_page_that_wants_to_leave_goes_on_from_its_own_steps() {
        let mut t = trail(&["a", "b"]);
        t.moved("b1", 1, 1, 0.0, &[]);
        assert_eq!(t.leave(-1), load("a"));
        assert_eq!((t.leave(1), t.leave(-5)), (None, None));
    }
    #[test]
    fn what_an_earlier_window_had_is_loaded_anew() {
        let mut t = Trail::from("a", "A");
        assert_eq!(t.reload().as_deref(), Some("a"));
        t.begins("a", false);
        t.arrived("a", 0.0);
        assert_eq!(urls(&t), ["a"]);
    }
    #[test]
    fn a_page_cannot_make_the_list_grow_without_end() {
        let mut t = trail(&["a"]);
        t.moved("x", usize::MAX / 2, usize::MAX / 2, 0.0, &[]);
        assert_eq!(urls(&t), ["a"]);
    }
}
