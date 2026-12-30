//! How much a page may keep beside the heap of its scripts: nodes with their
//! boxes and styles, texts, listeners, timers, messages, files and all else a
//! script can make more of without end.
//!
//! Nothing here is exact. What may grow without limit is charged as it comes,
//! and after every collection everything is counted anew from what is really
//! there. A page that needs more than it may have is stopped the way one is
//! whose heap is full: its scripts end, and what is there stays and can be
//! read. The parser stops at the same place.

use crate::page::Page;
use kobo_js::heap::Heap;

/// Bytes for everything beside the heap. The program that shows the page may
/// have to live in 256 MB with the heap, the fonts and the picture of the
/// screen. The largest of fifty well known pages takes a fifth of this.
pub const BESIDE: usize = 60 << 20;
/// How far one step, such as copying a tree, may go over that before what is
/// left over from earlier can be collected.
pub const LEEWAY: usize = 16 << 20;

/// Bytes for everything beside the heap and for text that is laid out. Each has
/// a limit of its own, but a page that comes to both would take more than there
/// is.
const WITH_TEXT: usize = 120 << 20;
/// How much text may be laid out beside so much else.
pub fn for_text(beside: usize) -> usize {
    WITH_TEXT.saturating_sub(beside)
}
/// What of a text counts as something beside the heap: all that takes the room
/// that the rest of a page could have.
pub fn of_text(takes: usize) -> usize {
    takes.saturating_sub(WITH_TEXT - BESIDE)
}

/// What a window costs that has a page of its own.
pub const WINDOW: usize = 200 << 10;
/// What a frame costs with the empty page it begins with: a document, and all
/// that is kept to style it and to lay it out.
pub const FRAME: usize = 5 << 10;
pub const LISTENER: usize = 100;
pub const TASK: usize = 200;
pub const RECORD: usize = 200;

/// Hands what has been made since the last time to the engine, which sees to
/// it that there is not too much.
#[cold]
#[inline(never)]
pub(crate) fn settle(p: &mut Page, heap: &mut Heap) {
    heap.charge_beside(std::mem::take(&mut p.grown) + std::mem::take(&mut p.dom.grown));
    p.dom.room = (p.beside + LEEWAY).saturating_sub(heap.beside);
    if p.dom.is_cut {
        // Not all that was asked for has been made, so nobody may go on.
        heap.shut();
    }
}

impl Page {
    /// Notes that something was made that a script can make more of.
    pub fn charge(&mut self, bytes: usize) {
        self.grown += bytes;
    }
    /// Everything there is, counted anew.
    pub(crate) fn weigh_all(&mut self) -> usize {
        self.grown = 0;
        self.dom.grown = 0;
        let listeners: usize = self.listeners.values().map(Vec::len).sum();
        let parts = |parts: &crate::page::Parts| -> usize {
            parts.iter().flatten().map(|p| p.weigh()).sum()
        };
        let blobs = &self.wire.borrow().blobs;
        let windows = self.windows.iter().flatten();
        let sum = self.dom.weigh()
            + listeners * LISTENER
            + self.tasks.weigh()
            + self.aside.as_ref().map_or(0, |a| a.weigh())
            + self.lists.weigh()
            + self.token_lists.len() * 32
            + self.holders_len() * 64
            + self.console.iter().map(|s| s.len() + 24).sum::<usize>()
            + blobs.values().map(|b| 200 + b.data.weigh()).sum::<usize>()
            + parts(&self.parts)
            + parts(self.shared_parts())
            + windows.map(|w| WINDOW + parts(&w.parts)).sum::<usize>();
        self.dom.room = (self.beside + LEEWAY).saturating_sub(sum);
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options, Status};
    use crate::net::Offline;
    use std::time::Duration;

    const LIMIT: usize = 6 << 20;

    fn page() -> LivePage {
        let options = Options {
            beside: LIMIT,
            patience: Duration::from_secs(60),
            ..Options::default()
        };
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read("<!DOCTYPE html><title>t</title><style>a {}</style><p id=p>To be read.");
        p.end();
        p.run(Duration::from_millis(100));
        p
    }
    fn can_be_read(p: &mut LivePage) -> bool {
        let page = p.page();
        let doc = page.doc();
        page.dom.text_of(doc).to_string().contains("To be read.")
    }
    /// Runs something that never ends by itself, and sees that it was the
    /// budget that ended it and that the page can still be read.
    fn is_ended(code: &str) {
        let mut p = page();
        let done = p.eval(code);
        for _ in 0..200_000 {
            if p.step(Duration::ZERO) == Status::Stopped {
                break;
            }
        }
        assert_eq!(p.step(Duration::ZERO), Status::Stopped, "{code}: {done:?}");
        let heap = p.vm.heap.bytes;
        assert!(can_be_read(&mut p), "{code}");
        let after = p.page().weigh_all();
        assert!(after < LIMIT + LEEWAY * 2, "{code}: {after} bytes");
        assert!(heap < 110 << 20, "{code}: {heap} bytes in the heap");
    }

    #[test]
    fn nodes_without_end_stop_the_script() {
        is_ended("for (;;) p.append(document.createElement('div'), 'text')");
        is_ended("var q = p; for (;;) q.append(q.cloneNode(true))");
        is_ended("var l = []; for (;;) l.push(document.createComment('unseen'))");
        is_ended("var d = document.createElement('div'); d.innerHTML = '<b>x<table><td>'.repeat(300000); for (;;) p.append('y')");
    }
    #[test]
    fn a_page_that_fills_its_heap_cannot_replace_its_article_with_an_error() {
        let options = Options {
            heap: 16 << 20,
            patience: Duration::from_secs(60),
            ..Options::default()
        };
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read("<!DOCTYPE html><title>t</title><p id=p>To be read.");
        p.end();
        let code =
            "var kept = []; try { for (;;) kept.push({ a: [1, 2, 3], b: 'x' + kept.length }); }
                    catch (e) { p.textContent = 'Something went wrong.'; }";
        assert!(p.eval(code).is_err());
        assert_eq!(p.step(Duration::ZERO), Status::Stopped);
        assert!(can_be_read(&mut p));
    }
    #[test]
    fn writing_into_the_document_without_end_stops_the_script() {
        let mut p = page();
        let code = "document.open(); document.write('To be read.'); 1";
        assert_eq!(p.eval(code).as_deref(), Ok("1"));
        assert!(p.eval("for (;;) document.write('<b><i>x')").is_err());
        assert_eq!(p.step(Duration::ZERO), Status::Stopped);
        assert!(can_be_read(&mut p));
    }
    #[test]
    fn texts_and_attributes_without_end_stop_the_script() {
        is_ended("for (;;) p.firstChild.appendData('x'.repeat(1000))");
        is_ended("for (var i = 0; ; i++) p.setAttribute('a' + i, 'x'.repeat(100))");
    }
    #[test]
    fn what_waits_without_end_stops_the_script() {
        is_ended("for (;;) setTimeout(alert, 1e8)");
        is_ended("for (;;) requestAnimationFrame(alert)");
        is_ended("for (;;) requestIdleCallback(alert)");
        is_ended("for (;;) postMessage('x'.repeat(1000), '*')");
        is_ended("var c = new MessageChannel; for (;;) c.port1.postMessage([1, 2, {a: 'b'}])");
        is_ended("for (;;) fetch('https://example.org/')");
    }
    #[test]
    fn listeners_without_end_stop_the_script() {
        is_ended("for (var i = 0; ; i++) p.addEventListener('e' + i % 1000, {})");
    }
    #[test]
    fn records_for_observers_without_end_stop_the_script() {
        is_ended(
            "new MutationObserver(alert).observe(p, {attributes: true});
             for (;;) p.setAttribute('a', 'b')",
        );
        is_ended(
            "new MutationObserver(() => p.append('x')).observe(p, {childList: true});
             p.append('x')",
        );
    }
    #[test]
    fn styles_without_end_stop_the_script() {
        is_ended("for (;;) document.styleSheets[0].insertRule('a.b > c { color: red }')");
        is_ended(
            "var l = []; for (;;) { var s = new CSSStyleSheet;
             s.replaceSync('a { color: red }'.repeat(100)); l.push(s) }",
        );
    }
    #[test]
    fn files_without_end_stop_the_script() {
        is_ended("var l = []; for (;;) l.push(new Blob(['x'.repeat(10000)]))");
        is_ended("for (;;) URL.createObjectURL(new Blob(['x'.repeat(10000)]))");
        is_ended("for (;;) history.pushState('x'.repeat(200000), '')");
    }
    #[test]
    fn lists_of_nodes_without_end_stop_the_script() {
        is_ended(
            "for (var i = 0; i < 2000; i++) p.append(document.createElement('b'));
             var l = []; for (;;) l.push(document.querySelectorAll('b'))",
        );
    }
    #[test]
    fn what_was_thrown_away_is_not_held_against_the_page() {
        let mut p = page();
        let code = "for (var i = 0; i < 100000; i++) { p.append(document.createElement('div'));
                    p.lastChild.remove(); } p.textContent";
        assert_eq!(p.eval(code).as_deref(), Ok("To be read."));
        let code = "for (var i = 0; i < 100000; i++) clearTimeout(setTimeout(alert, 1e6)); 1";
        assert_eq!(p.eval(code).as_deref(), Ok("1"));
        assert_ne!(p.step(Duration::ZERO), Status::Stopped);
    }
    #[test]
    fn a_page_just_under_its_budget_is_not_collected_all_the_time() {
        let mut p = page();
        let fill = "for (var i = 0; i < 100; i++) p.append(document.createElement('i')); 1";
        while p.vm.heap.beside < LIMIT - (200 << 10) {
            assert_eq!(p.eval(fill).as_deref(), Ok("1"));
            p.vm.collect_garbage();
        }
        let (before, beside) = (p.vm.heap.collections, p.vm.heap.beside);
        assert!(beside < LIMIT, "{beside}");
        let code = "for (var i = 0; i < 100000; i++) { p.append(document.createElement('div'));
                    p.lastChild.remove(); } 1";
        assert_eq!(p.eval(code).as_deref(), Ok("1"));
        // That made 140 MB, and collecting whenever the budget is passed would
        // come to more than a thousand.
        let times = p.vm.heap.collections - before;
        assert!((1..200).contains(&times), "{times} collections");
    }
    #[test]
    fn a_document_that_is_too_large_is_shown_as_far_as_it_goes() {
        let options = Options {
            beside: LIMIT,
            ..Options::default()
        };
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read("<title>t</title><p>To be read.");
        for _ in 0..100 {
            p.read(&"<p>and <b>so</b> on".repeat(2000));
        }
        p.end();
        for _ in 0..10_000 {
            p.step(Duration::ZERO);
        }
        assert_eq!(p.step(Duration::ZERO), Status::Stopped);
        let weight = p.page().weigh_all();
        assert!(weight > LIMIT && weight < LIMIT + LEEWAY * 2, "{weight}");
        assert!(can_be_read(&mut p));
    }

    #[test]
    fn a_long_chain_of_trees_that_scripts_hold_is_looked_through_in_a_moment() {
        // Each node leads to the next one by a property of an object of
        // another node, and by what it does when it is told of an event.
        let mut p = page();
        let script = "
            var first = null;
            for (let i = 0; i < 2000; i++) {
                const a = document.createElement('div');
                const b = a.appendChild(document.createElement('b'));
                const next = first;
                if (i % 2) b.next = next;
                else b.addEventListener('next', e => { e.found = next; });
                first = a;
            }
            0";
        p.eval(script).expect("there is room");
        for _ in 0..5 {
            p.vm.collect_garbage();
            assert!(p.page().rounds() < 10);
        }
        let script = "
            var n = 0;
            for (let a = first; a; n++) {
                const e = new Event('next');
                a.firstChild.dispatchEvent(e);
                a = a.firstChild.next ?? e.found;
            }
            n";
        assert_eq!(p.eval(script).as_deref(), Ok("2000"));
    }
}
