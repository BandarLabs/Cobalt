//! `select` elements as scripts and readers find them.

use crate::net::Offline;
use crate::{LivePage, Options};
use std::time::Duration;

fn page_with(body: &str) -> LivePage {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Offline::new()),
    );
    p.read(&format!("<!DOCTYPE html><body>{body}"));
    p.end();
    p.run(Duration::from_millis(100));
    p
}
fn says(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| format!("{e:?}"))
}
/// The answer of a script that waits for the microtasks after it.
fn says_later(p: &mut LivePage, script: &str) -> String {
    says(p, script);
    p.run(Duration::from_millis(100));
    says(p, "out")
}
const SHOWN: &str = "<select id=s><button><selectedcontent id=c></selectedcontent></button>
    <option>one<option>two<option>three</select>";

#[test]
fn a_selectedcontent_shows_the_chosen_option_from_the_start_and_after_every_choice() {
    let mut p = page_with(SHOWN);
    let script = "let all = [c.innerHTML];
        s.value = 'two'; all.push(c.innerHTML);
        s.selectedIndex = 2; all.push(c.innerHTML);
        s.selectedIndex = -1; all.push(c.innerHTML);
        s.options[0].selected = true; all.push(c.innerHTML);
        all.join()";
    assert_eq!(says(&mut p, script), "one,two,three,,one");
}

#[test]
fn a_selectedcontent_shows_an_option_that_ends_along_with_its_select() {
    let mut p = page_with(
        "<select><button><selectedcontent id=c></selectedcontent></button>
         <option>one<option selected>two</select>",
    );
    assert_eq!(says(&mut p, "c.innerHTML"), "two");
}

#[test]
fn taking_options_out_has_one_copy_made_when_the_script_is_done() {
    let mut p = page_with(SHOWN);
    let script = "var out = [], seen = 0;
        new MutationObserver(all => seen += all.length).observe(c, {childList: true});
        s.options[0].remove(); s.options[0].remove();
        out.push(c.innerHTML);
        setTimeout(() => out.push(c.innerHTML, seen))";
    assert_eq!(says_later(&mut p, script), "one,three,1");
}

#[test]
fn options_and_places_that_come_together_are_copied_once() {
    let mut p = page_with("<select id=s></select>");
    let script = "const c = document.createElement('selectedcontent');
        const b = document.createElement('button');
        b.append(c);
        const o = new MutationObserver(() => {});
        o.observe(c, {childList: true});
        s.append(b, new Option('one'), new Option('two', 'two', true, true));
        c.innerHTML + o.takeRecords().length";
    assert_eq!(says(&mut p, script), "two1");
}

#[test]
fn scripts_and_frames_in_an_option_are_not_copied() {
    let mut p = page_with(
        "<script>var runs = 0</script>
         <select><button><selectedcontent id=c></selectedcontent></button>
         <option><script>runs++</script><b>x</b><iframe></iframe><object></object></select>",
    );
    assert_eq!(says(&mut p, "runs + c.innerHTML"), "1<b>x</b>");
}

#[test]
fn a_selectedcontent_in_an_option_or_in_another_one_shows_nothing() {
    let mut p = page_with(SHOWN);
    let script = "const inner = document.createElement('selectedcontent');
        inner.textContent = 'own';
        s.options[1].append(inner);
        s.selectedIndex = 1; s.selectedIndex = 0;
        inner.innerHTML + ' ' + c.innerHTML";
    assert_eq!(says(&mut p, script), "own one");
}

#[test]
fn several_chosen_options_are_copied_whole_with_what_is_chosen() {
    let mut p = page_with(
        "<select id=s multiple><button><selectedcontent id=c></selectedcontent></button>
         <option selected>one<option>two</select>",
    );
    let all = "[...c.children].map(o => o.localName + o.textContent.trim() + o.selected).join()";
    assert_eq!(says(&mut p, all), "optiononetrue,optiontwofalse");
    says(&mut p, "s.options[1].selected = true");
    assert_eq!(says(&mut p, all), "optiononetrue,optiontwotrue");
    assert_eq!(says(&mut p, "s.options.length"), "2");
}

#[test]
fn the_option_that_came_last_is_chosen_wherever_it_was_put() {
    let mut p = page_with("<select id=s><option>one<option>two</select>");
    let script = "const wrap = text => {
            const d = document.createElement('div');
            d.append(new Option(text, text, true, true));
            return d;
        };
        s.append(wrap('late'));
        s.prepend(wrap('later'));
        s.value + ' ' + s.selectedOptions.length";
    assert_eq!(says(&mut p, script), "later 1");
}
