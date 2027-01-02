//! What windows share, for those that are not written in Rust.
//!
//! There is one way in: a message as it goes to the engine, and an answer like
//! it. So nobody has to agree on more than the bytes of a message, and all that
//! is unsafe is on this one page. Swift finds it declared in
//! desktop/browse-macos/Sources/SmaltC.

use smalt_host::address::{address, Search};
use smalt_host::names::safe;
use smalt_host::trail::{Trail, Way};
use smalt_host::wire::Msg;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// The ways through the tabs, each with the number that its window gave it.
    static TRAILS: RefCell<HashMap<u32, Trail>> = RefCell::default();
}

/// What a message is answered:
///
/// - `a` typed, search: the address that is meant, or nothing
/// - `s` words, search: where a search for them goes
/// - `n` name: one that a file may have
/// - `t` what, and what that needs: of the trail with the number of the tab.
///   The answer begins with what came of it, see [`trail`]
fn answer(m: &Msg) -> Option<Msg> {
    let to = Msg::new(m.kind, m.tab);
    let search = || Search::of(&m.text(1)).unwrap_or_default();
    Some(match m.kind {
        b'a' => match address(&m.text(0), search()) {
            Some(url) => to.with(url),
            None => to,
        },
        b's' => to.with(search().url(&m.text(0))),
        b'n' => to.with(safe(&m.text(0))),
        b't' => TRAILS.with_borrow_mut(|all| trail(all, m, to))?,
        _ => return None,
    })
}
/// The first two fields are what to do now: "load" and an address, "within" and
/// how many steps, "top" and how far down. Then come where it stands, and the
/// address and the name of each stop.
fn trail(all: &mut HashMap<u32, Trail>, m: &Msg, to: Msg) -> Option<Msg> {
    let what = m.text(0);
    if what == "end" {
        all.remove(&m.tab);
        return Some(to);
    }
    let t = all.entry(m.tab).or_default();
    let mut way = None;
    let mut top = None;
    match &*what {
        "from" => *t = Trail::from(&m.text(1), &m.text(2)),
        "step" => way = t.step(m.get(1)),
        "leave" => way = t.leave(m.get(1)),
        "reload" => way = t.reload().map(Way::Load),
        "begins" => t.begins(&m.text(1), m.bytes(2) == b"1"),
        "arrived" => top = t.arrived(&m.text(1), m.get(2)),
        "moved" => {
            let passed: Vec<String> = (5..m.fields.len()).map(|n| m.text(n)).collect();
            t.moved(&m.text(1), m.get(2), m.get(3), m.get(4), &passed);
        }
        "named" => t.named(&m.text(1)),
        _ => return None,
    }
    let to = match (way, top) {
        (Some(Way::Load(url)), _) => to.with("load").with(url),
        (Some(Way::Within(by)), _) => to.with("within").num(by),
        (None, Some(top)) => to.with("top").num(top),
        (None, None) => to.with("").with(""),
    };
    let stops = t.stops.iter();
    let to = to.num(t.at());
    Some(stops.fold(to, |to, s| to.with(&*s.url).with(&*s.title)))
}

/// # Safety
///
/// `message` has to point to `length` bytes, and `answer_length` to a place for
/// a number.
#[no_mangle]
pub unsafe extern "C" fn smalt_ask(
    message: *const u8,
    length: usize,
    answer_length: *mut usize,
) -> *mut u8 {
    if message.is_null() || answer_length.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: whoever calls this has said so.
    let bytes = unsafe { std::slice::from_raw_parts(message, length) };
    // Nothing may go up into a program that knows nothing of it.
    let said = std::panic::catch_unwind(|| {
        let (mut from, mut out) = (bytes, Vec::new());
        answer(&Msg::read(&mut from).ok()?)?.send(&mut out).ok()?;
        Some(out.into_boxed_slice())
    });
    let Ok(Some(out)) = said else {
        return std::ptr::null_mut();
    };
    // SAFETY: as above.
    unsafe { *answer_length = out.len() };
    Box::into_raw(out).cast()
}
/// # Safety
///
/// Only for what [`smalt_ask`] has given, with its length, and once.
#[no_mangle]
pub unsafe extern "C" fn smalt_free(answer: *mut u8, length: usize) {
    if !answer.is_null() {
        // SAFETY: it was made as just this, and whoever calls has no more use
        // for it.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(answer, length)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(m: &Msg) -> Option<Msg> {
        let (mut bytes, mut length) = (Vec::new(), 0);
        m.send(&mut bytes).unwrap();
        // SAFETY: all of it is there, and given back once.
        unsafe {
            let at = smalt_ask(bytes.as_ptr(), bytes.len(), &raw mut length);
            if at.is_null() {
                return None;
            }
            let said = Msg::read(&mut std::slice::from_raw_parts(at, length));
            smalt_free(at, length);
            said.ok()
        }
    }
    fn of(kind: u8, fields: &[&str]) -> Option<Vec<String>> {
        let m = fields.iter().fold(Msg::new(kind, 4), |m, f| m.with(*f));
        let said = asked(&m)?;
        Some((0..said.fields.len()).map(|n| said.text(n)).collect())
    }

    #[test]
    fn words_go_in_and_come_out() {
        assert_eq!(
            of(b'a', &["example.com", ""]).unwrap(),
            ["https://example.com"]
        );
        assert!(of(b'a', &["~/letter", ""]).unwrap().is_empty());
        assert_eq!(
            of(b's', &["a b", "Bing"]).unwrap(),
            ["https://www.bing.com/search?q=a%20b"]
        );
        assert_eq!(of(b'n', &["../x"]).unwrap(), ["_x"]);
        assert_eq!(of(b'?', &[]), None);
    }
    #[test]
    fn a_trail_is_kept_until_it_ends() {
        of(b't', &["begins", "a", "0"]).unwrap();
        assert_eq!(
            of(b't', &["arrived", "a", "0"]).unwrap(),
            ["", "", "0", "a", ""]
        );
        of(b't', &["named", "A"]).unwrap();
        of(b't', &["moved", "a2", "2", "2", "30", "a1"]).unwrap();
        let all = ["within", "-1", "2", "a", "A", "a1", "", "a2", ""];
        assert_eq!(of(b't', &["step", "-1"]).unwrap(), all);
        assert_eq!(of(b't', &["reload"]).unwrap()[..2], ["load", "a2"]);
        of(b't', &["begins", "a2", "0"]).unwrap();
        assert_eq!(
            of(b't', &["arrived", "a2", "70"]).unwrap()[..2],
            ["top", "70"]
        );
        assert!(of(b't', &["end"]).unwrap().is_empty());
        assert_eq!(of(b't', &["step", "-1"]).unwrap(), ["", "", "0"]);
        assert_eq!(of(b't', &["what"]), None);
    }
    #[test]
    fn what_is_no_message_has_no_answer() {
        let mut length = 0;
        // SAFETY: there is nothing at the first, and three bytes at the second.
        unsafe {
            assert!(smalt_ask(std::ptr::null(), 9, &raw mut length).is_null());
            assert!(smalt_ask([1, 2, 3].as_ptr(), 3, &raw mut length).is_null());
            smalt_free(std::ptr::null_mut(), 0);
        }
    }
}
