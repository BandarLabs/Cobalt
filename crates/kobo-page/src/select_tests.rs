//! `select` elements as scripts and readers find them.

use crate::glide_tests::{page_of, say};
use crate::net::Offline;
use crate::typing::{self, Key};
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
fn a_list_of_several_shows_all_its_options_before_it_is_on_the_page() {
    let mut p = page_with("<template id=t></template>");
    let script = "t.innerHTML = `<select multiple><button><selectedcontent></selectedcontent>
        </button><option selected>1<option>2</select>`;
        const all = t.content.querySelector('selectedcontent').children;
        [...all].map(o => o.localName + o.text + o.selected).join()";
    assert_eq!(says(&mut p, script), "option1true,option2false");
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

// ---- Controls that the page draws ----

const DRAWN: &str = "<style>select, ::picker(select) { appearance: base-select }</style>
    <button id=before>before</button>
    <select id=s><option id=a>one<option id=b>two<option id=c disabled>three<option id=d>four</select>
    <script>const told = [];
    for (const k of ['input', 'change']) s.addEventListener(k, () => told.push(k));
    const now = () => [s.matches(':open'), document.activeElement.id, s.value].join()</script>";

fn node(p: &mut LivePage, id: &str) -> u32 {
    let id: kobo_dom::Text = id.into();
    let doc = p.page().doc();
    p.page().dom.by_id(doc, &id).expect("it is there").raw()
}
fn touch(p: &mut LivePage, id: &str) -> String {
    let n = node(p, id);
    p.tap(n);
    say(p, "now()")
}
fn key(p: &mut LivePage, name: &str) -> String {
    let key = match name.chars().count() {
        1 => Key::letter(name.chars().next().unwrap_or(' ')),
        _ => Key::named(name),
    };
    p.act(|vm| typing::press(vm, &key, false));
    say(p, "now()")
}

#[test]
fn a_press_opens_a_picker_with_the_focus_on_the_chosen_option_and_another_one_chooses() {
    let mut p = page_of(DRAWN, false);
    assert_eq!(touch(&mut p, "s"), "true,a,one");
    assert_eq!(touch(&mut p, "b"), "false,s,two");
    assert_eq!(say(&mut p, "told.join()"), "input,change");
    // The control itself closes what it opened, and nothing is chosen by that.
    assert_eq!(touch(&mut p, "s"), "true,b,two");
    assert_eq!(touch(&mut p, "s"), "false,s,two");
}
#[test]
fn the_page_around_an_open_picker_can_still_be_touched() {
    let mut p = page_of(DRAWN, false);
    let at = |p: &mut LivePage| {
        let script = "{ const r = before.getBoundingClientRect();
            document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2).id
            + s.matches(':open') }";
        say(p, script)
    };
    assert_eq!(at(&mut p), "beforefalse");
    touch(&mut p, "s");
    assert_eq!(at(&mut p), "beforetrue");
}
#[test]
fn an_option_that_is_off_is_not_chosen_and_the_picker_stays_open() {
    let mut p = page_of(DRAWN, false);
    touch(&mut p, "s");
    assert_eq!(touch(&mut p, "c"), "true,a,one");
}
#[test]
fn a_script_cannot_press_an_option_or_a_control_for_the_person() {
    let mut p = page_of(DRAWN, false);
    let script = "s.click(); s.dispatchEvent(new MouseEvent('mousedown')); now()";
    assert!(say(&mut p, script).starts_with("false,"));
    touch(&mut p, "s");
    assert_eq!(say(&mut p, "b.click(); now()"), "true,a,one");
}
#[test]
fn the_keys_open_a_picker_go_through_its_options_and_choose_one() {
    let mut p = page_of(DRAWN, false);
    say(&mut p, "s.focus()");
    assert_eq!(key(&mut p, "ArrowDown"), "true,a,one");
    assert_eq!(key(&mut p, "ArrowUp"), "true,a,one");
    assert_eq!(key(&mut p, "ArrowDown"), "true,b,one");
    // The one that is off is gone past.
    assert_eq!(key(&mut p, "ArrowDown"), "true,d,one");
    assert_eq!(key(&mut p, "Home"), "true,a,one");
    assert_eq!(key(&mut p, "End"), "true,d,one");
    assert_eq!(key(&mut p, "Enter"), "false,s,four");
    assert_eq!(key(&mut p, " "), "true,d,four");
    assert_eq!(key(&mut p, "Tab"), "false,s,four");
}
#[test]
fn letters_go_to_the_option_that_begins_with_them() {
    let mut p = page_of(DRAWN, false);
    say(&mut p, "s.focus()");
    key(&mut p, " ");
    assert_eq!(key(&mut p, "f"), "true,d,one");
    key(&mut p, "Tab");
    let mut p = page_of(DRAWN, false);
    say(&mut p, "s.focus()");
    assert_eq!(key(&mut p, "t"), "false,s,two");
}
#[test]
fn a_list_that_the_page_draws_is_one_stop_and_a_key_takes_a_choice_back() {
    let html = DRAWN.replace("<select id=s>", "<select id=s size=4>");
    let mut p = page_of(&html, false);
    say(&mut p, "before.focus()");
    assert_eq!(key(&mut p, "Tab"), "false,a,");
    assert_eq!(key(&mut p, " "), "false,a,one");
    assert_eq!(key(&mut p, "ArrowDown"), "false,b,one");
    assert_eq!(key(&mut p, "Enter"), "false,b,two");
    assert_eq!(key(&mut p, "Enter"), "false,b,");
    assert_eq!(touch(&mut p, "d"), "false,d,four");
}
#[test]
fn the_tree_that_a_control_is_drawn_by_is_nothing_a_page_finds() {
    let mut p = page_of(DRAWN, false);
    let script = "[s.shadowRoot, s.childNodes.length, a.assignedSlot,
        s.outerHTML.includes('popover')].join()";
    assert_eq!(say(&mut p, script), ",4,,false");
}
#[test]
fn options_are_off_with_their_control_only_where_they_belong() {
    let mut p = page_with(
        "<select disabled><option id=a>1</option><optgroup id=g><option id=b>2</option>
         </optgroup></select>",
    );
    let script =
        "const o = document.createElement('option'), h = document.createElement('optgroup');
        g.append(h); h.append(o);
        [a, g, b, h, o].map(x => x.matches(':disabled')).join()";
    assert_eq!(says(&mut p, script), "true,true,true,false,false");
}

// ---- Lists that the program draws ----

const LIST: &str = "<body style='margin: 0'><select id=s size=6 style='border: 0; padding: 0'>
    <option id=a>one<optgroup id=g label=more><option id=b>two<option id=c>three</optgroup>
    <hr><option id=d>four</select>";

#[test]
fn the_options_of_a_list_have_places_one_below_the_other() {
    let mut p = page_of(LIST, false);
    let script = "const r = x => x.getBoundingClientRect();
        [r(a).top == r(s).top, r(a).height > 0, r(g).top == r(a).bottom, r(b).top > r(g).top,
         r(c).bottom == r(g).bottom, r(d).top > r(g).bottom, r(d).width == s.clientWidth].join()";
    assert_eq!(say(&mut p, script), "true,true,true,true,true,true,true");
}
#[test]
fn a_press_in_a_list_chooses_what_is_there_and_a_finger_takes_nothing_else_back() {
    let html = LIST.replace("size=6", "size=6 multiple");
    let mut p = page_of(&html, false);
    let script = "const r = d.getBoundingClientRect(); r.top + r.height / 2";
    let low: f64 = say(&mut p, script).parse().expect("a number");
    let n = kobo_dom::NodeId::from_raw(node(&mut p, "s")).expect("it is there");
    let now = "[...s.selectedOptions].map(o => o.id).join()";
    let mut press = |y: f64| {
        p.act(|vm| crate::ui::tap(vm, n, (5.0, y)));
        say(&mut p, now)
    };
    assert_eq!(press(3.0), "a");
    assert_eq!(press(low), "a,d");
    assert_eq!(press(3.0), "d");
}
#[test]
fn a_letter_chooses_in_a_control_that_the_program_draws() {
    let mut p = page_of("<select id=s><option>apple<option>banana</select>", false);
    say(&mut p, "s.focus()");
    p.act(|vm| typing::press(vm, &Key::letter('b'), false));
    assert_eq!(say(&mut p, "s.value"), "banana");
}
#[test]
fn an_option_of_the_first_list_that_a_page_draws_can_have_the_focus() {
    let html = "<style>select { appearance: base-select }</style>
        <select size=4><option id=a>one<option>two</select>";
    let mut p = page_of(html, false);
    let script = "getComputedStyle(a).display + (a.focus(), document.activeElement.id)";
    assert_eq!(say(&mut p, script), "flexa");
}
#[test]
fn a_word_that_is_typed_in_one_control_does_not_go_on_in_the_next() {
    let two = "<select id=s><option>one<option>two</select>";
    let html = format!("{two}{}", two.replace("id=s", "id=t"));
    let mut p = page_of(&html, false);
    for id in ["s", "t"] {
        say(&mut p, &format!("{id}.focus()"));
        for c in ['t', 'w'] {
            p.act(|vm| typing::press(vm, &Key::letter(c), false));
        }
    }
    assert_eq!(say(&mut p, "s.value + t.value"), "twotwo");
}
#[test]
fn the_access_key_of_an_option_chooses_it_and_takes_it_back_among_many() {
    let html = "<select id=s><option>one<option accesskey=b>two</select>
        <select id=m multiple><option accesskey=e selected>three<option accesskey=f>four</select>";
    let mut p = page_of(html, false);
    say(
        &mut p,
        "var told = 0; onchange = () => told++;
         var now = () => [s.value, [...m.selectedOptions].map(o => o.value), told].join()",
    );
    p.act(|vm| {
        for held in ["Alt", "Shift"] {
            typing::key_down(vm, &Key::named(held), false)?;
        }
        Ok(())
    });
    assert_eq!(key(&mut p, "b"), "two,three,1");
    assert_eq!(key(&mut p, "b"), "two,three,1");
    assert_eq!(key(&mut p, "f"), "two,three,four,2");
    assert_eq!(key(&mut p, "e"), "two,four,3");
}
#[test]
fn a_form_that_starts_over_leaves_the_caret_as_far_as_there_is_text() {
    let mut p = page_of("<form id=f><input id=i value=ab></form>", false);
    let script = "i.value = 'abcdef'; i.setSelectionRange(1, 5); f.reset();
        [i.value, i.selectionStart, i.selectionEnd].join()";
    assert_eq!(say(&mut p, script), "ab,1,2");
}
#[test]
fn a_submit_names_its_button_and_stays_in_the_tree_of_that() {
    let html = "<div id=h><template shadowrootmode=open><form><button>go</button></form>
        </template></div>";
    let mut p = page_of(html, false);
    let script = "let seen = [];
        const inside = h.shadowRoot, form = inside.querySelector('form');
        form.addEventListener('submit', e => {
            e.preventDefault(); seen.push(e.submitter.localName, e.composed);
        });
        document.addEventListener('submit', () => seen.push('outside'));
        inside.querySelector('button').click(); seen.join()";
    assert_eq!(say(&mut p, script), "button,true");
}
