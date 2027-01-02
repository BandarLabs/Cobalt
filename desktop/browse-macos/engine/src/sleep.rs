//! Tabs that nobody has looked at for long.
//!
//! The process of such a page ends, and the page is loaded again when somebody
//! comes back to it. Nobody is to lose anything by that, so a page stays awake
//! while it has something that loading it again would not bring back.

use super::{tell, Broker, Page, Tab};
use crate::wire::Msg;
use std::time::{Duration, Instant};

/// Between the window, the broker and a page: a window says that it can wake
/// its tabs, a page is asked whether it has anything to lose and answers, and a
/// window hears that a tab of it sleeps.
pub const KIND: u8 = b'&';
/// Nobody has looked at a tab for so long.
const AFTER: Duration = Duration::from_secs(30 * 60);
/// One that had something to lose may have sent it off by then.
const AGAIN: Duration = Duration::from_secs(5 * 60);

/// When the tabs of a window sleep. Never, for one that cannot wake them.
#[derive(Default)]
pub struct Sleep {
    after: Option<Duration>,
}
impl Sleep {
    /// The window can wake them. It may know better after how many seconds
    /// they are to sleep, as when the computer is short of memory.
    pub fn hears(&mut self, m: &Msg) {
        let said = m.fields.first().and_then(|_| m.text(0).parse().ok());
        self.after = Some(said.map_or(AFTER, Duration::from_secs));
    }
}

/// What a tab has to do with it.
#[derive(Default)]
pub struct Rest {
    /// Since when nobody has looked at it.
    since: Option<Instant>,
    /// When its page was asked last.
    asked: Option<Instant>,
}
impl Rest {
    pub fn is_seen(&mut self, yes: bool) {
        match yes {
            true => *self = Rest::default(),
            false => _ = self.since.get_or_insert_with(Instant::now),
        }
    }
    fn is_due(&self, after: Duration, now: Instant) -> bool {
        let over = |from: Option<Instant>, than: Duration| {
            from.is_some_and(|f| now.saturating_duration_since(f) >= than)
        };
        over(self.since, after) && (self.asked.is_none() || over(self.asked, AGAIN.min(after)))
    }
}

/// Whether a message of the window puts something into the page that would be
/// gone if it were loaded again.
pub fn leaves_something(m: &Msg) -> bool {
    match m.kind {
        // Written, chosen in a list or as a file, filled in, or allowed.
        b't' | b'p' | b'z' | b'O' | b'A' | b'?' | crate::logins::KIND => true,
        b'k' => {
            let (name, held) = (m.text(0), m.text(1));
            let is_letter = name.chars().count() == 1 && name != " ";
            match held.contains(['m', 'c']) {
                true => matches!(&*name, "v" | "x" | "z"),
                false => is_letter || matches!(&*name, "Backspace" | "Delete" | "Enter"),
            }
        }
        _ => false,
    }
}

/// Whether the page stands still with this until somebody answers. The question
/// is in the window then, and would be about a page that is gone.
pub fn waits_for_answer(m: &Msg) -> bool {
    m.kind == b'A' && matches!(&*m.text(0), "confirm" | "prompt")
}

impl Broker {
    /// Ends the pages that can sleep by now, and asks those first that may have
    /// something to lose.
    pub(super) fn looks_for_tired_ones(&mut self) {
        let (Some(after), now) = (self.sleep.after, Instant::now()) else {
            return;
        };
        let due = self.tabs.iter().filter(|(_, t)| t.rest.is_due(after, now));
        for tab in due.map(|(tab, _)| *tab).collect::<Vec<_>>() {
            let Some(page) = self.may_sleep(tab) else {
                continue;
            };
            let p = &self.pages[&page].1;
            if !p.is_clicked {
                self.falls_asleep(tab);
                continue;
            }
            // A box may have been ticked, by hand or with a key, which only the
            // page knows.
            let _ = p.to.send(Msg::new(KIND, tab));
            if let Some(t) = self.tabs.get_mut(&tab) {
                t.rest.asked = Some(now);
            }
        }
    }
    /// The page of a tab that nobody looks at, if it is done with all it began.
    fn may_sleep(&self, tab: u32) -> Option<u64> {
        let t: &Tab = self.tabs.get(&tab)?;
        let page = t.page.filter(|p| t.next == *p && t.behind.is_none())?;
        let p: &Page = &self.pages.get(&page)?.1;
        let is_plain = p.paper.is_none() && p.drawer.is_none() && !p.stays;
        let is_busy = !t.wanted.is_empty()
            || self.lines.keys().any(|l| l.0 == page)
            || self.flights.values().any(|f| f.page == page);
        (t.is_hidden && is_plain && !is_busy).then_some(page)
    }
    /// A page says whether it has something to lose.
    pub(super) fn is_tired(&mut self, tab: u32, page: u64, m: &Msg) {
        // Somebody may have come back to it meanwhile.
        if m.text(0) == "0" && self.may_sleep(tab) == Some(page) {
            self.falls_asleep(tab);
        }
    }
    fn falls_asleep(&mut self, tab: u32) {
        self.close(tab);
        if let Some(t) = self.tabs.get_mut(&tab) {
            t.next = 0;
            t.rest = Rest::default();
        }
        tell(&Msg::new(KIND, tab));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_sleeps_when_nobody_has_looked_at_it_for_long_enough() {
        let (now, hour) = (Instant::now(), Duration::from_secs(3600));
        let mut r = Rest::default();
        assert!(!r.is_due(AFTER, now + hour));
        r.is_seen(false);
        assert!(!r.is_due(AFTER, now));
        assert!(r.is_due(AFTER, now + hour));
        // One that had something to lose is asked again, but not at once.
        r.asked = Some(now + hour);
        assert!(!r.is_due(AFTER, now + hour + Duration::from_secs(60)));
        assert!(r.is_due(AFTER, now + hour + AGAIN));
        r.is_seen(true);
        assert!(!r.is_due(AFTER, now + hour + AGAIN));
    }
    #[test]
    fn a_window_that_does_not_say_that_it_can_wake_tabs_keeps_them() {
        let mut s = Sleep::default();
        assert_eq!(s.after, None);
        s.hears(&Msg::new(KIND, 0));
        assert_eq!(s.after, Some(AFTER));
        s.hears(&Msg::new(KIND, 0).num(60));
        assert_eq!(s.after, Some(Duration::from_secs(60)));
    }
    #[test]
    fn what_is_written_is_told_from_what_only_scrolls() {
        let key =
            |name: &str, held: &str| leaves_something(&Msg::new(b'k', 1).with(name).with(held));
        for (name, held) in [
            ("a", ""),
            ("A", "s"),
            ("Backspace", ""),
            ("v", "m"),
            ("v", "c"),
        ] {
            assert!(key(name, held), "{name} {held}");
        }
        for (name, held) in [
            (" ", ""),
            ("ArrowDown", ""),
            ("PageUp", ""),
            ("c", "m"),
            ("Tab", ""),
        ] {
            assert!(!key(name, held), "{name} {held}");
        }
        assert!(leaves_something(&Msg::new(b't', 1).with("word")));
        assert!(!leaves_something(&Msg::new(b'y', 1).num(3)));
    }
    /// The first tab of a broker that has two, which nobody has looked at for
    /// long, and what its page hears.
    fn tired() -> (Broker, std::sync::mpsc::Receiver<Msg>) {
        let (mut b, _) = super::super::tests::broker();
        let (to, hears) = std::sync::mpsc::channel();
        let p = &mut b.pages.get_mut(&1).unwrap().1;
        (p.to, p.stays) = (to, false);
        b.window(Msg::new(KIND, 0).num(0));
        b.tabs.get_mut(&1).unwrap().next = 1;
        b.window(Msg::new(b'Q', 1).num(1));
        hears.try_iter().for_each(drop);
        (b, hears)
    }
    #[test]
    fn a_tab_sleeps_unless_its_page_has_something_to_lose() {
        let (mut b, _hears) = tired();
        b.looks_for_tired_ones();
        assert!(b.tabs[&1].page.is_none() && !b.pages.contains_key(&1));
        // The other one is looked at.
        assert!(b.tabs[&2].page.is_some());

        // Something was written into it.
        let (mut b, _hears) = tired();
        b.window(Msg::new(b't', 1).with("a letter to somebody"));
        b.looks_for_tired_ones();
        assert!(b.tabs[&1].page.is_some());

        // Somebody clicked, so the page is asked first.
        let (mut b, hears) = tired();
        b.window(Msg::new(b'd', 1).num(5).num(5));
        b.looks_for_tired_ones();
        assert!(hears.try_iter().any(|m| m.kind == KIND));
        b.page(1, Msg::new(KIND, 1).num(1));
        assert!(b.tabs[&1].page.is_some());
        b.page(1, Msg::new(KIND, 1).num(0));
        assert!(b.tabs[&1].page.is_none());

        // A key that writes nothing may still have ticked a box.
        let (mut b, hears) = tired();
        b.window(Msg::new(b'k', 1).with(" ").with(""));
        b.looks_for_tired_ones();
        assert!(hears.try_iter().any(|m| m.kind == KIND));
        assert!(b.tabs[&1].page.is_some());

        // It has asked something, and nobody has answered yet.
        let (mut b, _hears) = tired();
        b.page(1, Msg::new(b'A', 1).with("confirm").with("Leave?"));
        b.looks_for_tired_ones();
        assert!(b.tabs[&1].page.is_some());
        let (mut b, _hears) = tired();
        b.page(1, Msg::new(b'A', 1).with("alert").with("Hello"));
        b.looks_for_tired_ones();
        assert!(b.tabs[&1].page.is_none());

        // Somebody has come back before the page could answer.
        let (mut b, _hears) = tired();
        b.window(Msg::new(b'd', 1).num(5).num(5));
        b.looks_for_tired_ones();
        b.window(Msg::new(b'Q', 1).num(0));
        b.page(1, Msg::new(KIND, 1).num(0));
        assert!(b.tabs[&1].page.is_some());
    }
}
