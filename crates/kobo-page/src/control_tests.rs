//! Tests of what a program learns of a control, and of what it enters there.

use crate::ask::Ask;
use crate::control::{Control, Keys, Kind};
use crate::fill::{Entry, Picked};
use crate::frame_tests::shown_with;
use crate::{LivePage, Options};

fn page_of(body: &str) -> LivePage {
    shown_with(Options::default(), body, "").0
}
fn node(p: &mut LivePage, id: &str) -> u32 {
    let page = p.page();
    let doc = page.doc();
    page.dom.by_id(doc, &id.into()).expect("it is there").raw()
}
fn control(p: &mut LivePage, id: &str) -> Control {
    let n = node(p, id);
    p.control(n).expect("a control")
}
fn say(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| format!("{e:?}"))
}

const SIGN_IN: &str = "<form onsubmit='sent = 1; return false'>
    <label for=who>Email address</label><input id=who type=email name=who required>
    <input name=trap tabindex=-1><input name=gone style='display:none'>
    <label>Password <input id=secret type=password name=secret maxlength=64></label>
    <input id=code inputmode=numeric placeholder='6 digits' enterkeyhint=Send>
    <button id=go>Sign in</button></form><script>var sent = 0</script>";

#[test]
fn a_disabled_fieldset_receives_clicks_but_its_controls_do_not() {
    let mut p = page_of(
        "<div id=outer><fieldset id=group disabled>
         <legend><button id=first>Open</button></legend>
         <input id=box type=checkbox><button id=inner>Send</button>
         </fieldset></div>
         <script>
         var seen = [];
         group.onclick = e => seen.push(e.target.id);
         outer.onclick = e => seen.push('outer');
         </script>",
    );
    assert_eq!(
        say(
            &mut p,
            "group.click(); box.click(); inner.click(); first.click(); seen.join(',')"
        ),
        "group,outer,first,outer"
    );
    assert_eq!(
        say(&mut p, "group.matches(':disabled') && !box.checked"),
        "true"
    );
}

#[test]
fn a_field_says_its_name_its_keys_and_which_one_comes_next() {
    let mut p = page_of(SIGN_IN);
    let who = control(&mut p, "who");
    assert_eq!(who.kind, Kind::Line(Keys::Email));
    assert_eq!(who.label, "Email address");
    let secret = control(&mut p, "secret");
    assert_eq!(who.next, Some(secret.node));
    assert_eq!(secret.kind, Kind::Secret(Keys::Text));
    assert_eq!(secret.label, "Password");
    assert_eq!(secret.longest, Some(64));
    let code = control(&mut p, "code");
    assert_eq!(code.kind, Kind::Line(Keys::Number));
    assert_eq!((&*code.label, &*code.hint), ("6 digits", "6 digits"));
    assert_eq!((code.next, code.enter.as_deref()), (None, Some("send")));
    let go = node(&mut p, "go");
    assert!(p.control(go).is_none());
}

#[test]
fn a_password_is_entered_and_never_written_down() {
    let mut p = page_of(SIGN_IN);
    let n = node(&mut p, "secret");
    let entry = Entry::Text("hunter two".into());
    assert!(!format!("{entry:?}").contains("hunter"));
    assert!(p.fill(n, &entry));
    assert_eq!(say(&mut p, "secret.value"), "hunter two");
    let c = control(&mut p, "secret");
    assert_eq!(c.value, "hunter two");
    assert!(!format!("{c:?}").contains("hunter"));
    assert!(!p.snapshot().contains("hunter"));
    assert!(!p.html().contains("hunter"));
}

#[test]
fn a_field_that_will_not_do_says_why_when_its_form_is_sent() {
    let mut p = page_of(SIGN_IN);
    let n = node(&mut p, "secret");
    assert!(p.send(n));
    assert_eq!(say(&mut p, "sent"), "0");
    let who = node(&mut p, "who");
    assert!(!p.complaint(who).is_empty());
    p.fill(who, &Entry::Text("reader@example.org".into()));
    assert_eq!(p.complaint(who), "");
    assert!(p.send(n));
    assert_eq!(say(&mut p, "sent"), "1");
}

#[test]
fn a_part_of_the_page_that_is_written_in_takes_more_and_other_text() {
    let mut p = page_of(
        "<div id=e contenteditable><p>One <b>bold</b> word</p><p>Two</p></div>
         <script>var told = 0; e.addEventListener('input', () => told++)</script>",
    );
    let c = control(&mut p, "e");
    assert_eq!((c.kind, &*c.value), (Kind::Editor, "One bold word\nTwo"));
    p.fill(c.node, &Entry::Text("One bold word\nTwo and\nthree".into()));
    assert_eq!(control(&mut p, "e").value, "One bold word\nTwo and\nthree");
    assert_eq!(say(&mut p, "e.querySelector('b').textContent"), "bold");
    assert!(say(&mut p, "told") != "0");
    p.fill(c.node, &Entry::Text("Else".into()));
    assert_eq!(say(&mut p, "e.textContent"), "Else");
    p.fill(c.node, &Entry::Text(String::new()));
    assert_eq!(say(&mut p, "e.textContent"), "");
}

#[test]
fn a_list_of_options_says_which_are_chosen_and_takes_another() {
    let mut p = page_of(
        "<select id=one><option>Red<option selected>Green</select>
         <select id=many multiple><optgroup label=Warm><option>Red<option selected>Orange
         </optgroup><option disabled>Blue</select>",
    );
    let one = control(&mut p, "one");
    assert_eq!(one.kind, Kind::Choice { several: false });
    assert!(one.options[1].chosen && !one.options[0].chosen);
    p.fill(one.options[0].node, &Entry::Checked(true));
    assert_eq!(say(&mut p, "one.value"), "Red");
    let many = control(&mut p, "many");
    assert_eq!(many.options[0].group.as_deref(), Some("Warm"));
    assert!(many.options[2].disabled && many.options[2].group.is_none());
    p.fill(many.options[0].node, &Entry::Checked(true));
    p.fill(many.options[1].node, &Entry::Checked(true));
    assert_eq!(say(&mut p, "many.selectedOptions.length"), "2");
    p.fill(many.options[1].node, &Entry::Checked(false));
    assert_eq!(say(&mut p, "many.selectedOptions.length"), "1");
}

#[test]
fn a_date_and_a_slider_say_between_what_they_lie() {
    let mut p = page_of(
        "<input id=d type=date min=2026-01-01 value=2026-12-26>
         <input id=r type=range min=0 max=10 step=2 value=4>
         <input id=c type=color value=#336699><input id=f type=file>
         <input id=fixed readonly value=x><input id=off disabled>",
    );
    let d = control(&mut p, "d");
    assert_eq!((d.kind, &*d.value), (Kind::Date, "2026-12-26"));
    assert_eq!(d.min, Some(1_767_225_600_000.0));
    let r = control(&mut p, "r");
    assert_eq!((r.min, r.max, r.step), (Some(0.0), Some(10.0), Some(2.0)));
    assert_eq!(control(&mut p, "c").value, "#336699");
    assert_eq!(control(&mut p, "f").kind, Kind::File);
    assert!(control(&mut p, "fixed").read_only);
    let off = node(&mut p, "off");
    assert!(p.control(off).is_none());
}

#[test]
fn a_box_that_hands_the_focus_on_leads_to_its_field() {
    let mut p = page_of(
        "<div id=box>Code</div><input id=in><script>box.onclick = () => document.getElementById('in').focus()</script>",
    );
    assert_eq!(p.typed_in(), None);
    let b = node(&mut p, "box");
    p.tap(b);
    let n = node(&mut p, "in");
    assert_eq!(p.typed_in(), Some(n));
}

#[test]
fn a_password_is_in_no_copy_of_the_page_even_when_the_page_shows_it() {
    let mut p =
        page_of("<input id=a type=password><input id=b autocomplete=new-password value=sesame>");
    let a = node(&mut p, "a");
    p.fill(a, &Entry::Text("sesame".into()));
    assert!(!p.snapshot().contains("sesame"));
    _ = p.eval("a.type = 'text'");
    assert!(!p.snapshot().contains("sesame"));
    assert_eq!(p.eval("a.value").as_deref(), Ok("sesame"));
}

#[test]
fn a_field_tells_what_the_page_suggests_and_takes_one_of_it() {
    let mut p = page_of(
        "<input id=t list=l oninput='said.push(event.inputType)' onchange='said.push(value)'>
        <input id=other><datalist id=l><option value=Bern>Capital<option>Basel
        <option disabled>Bonn<option value=''>none</datalist><script>said = []</script>",
    );
    let t = control(&mut p, "t");
    let all: Vec<_> = t.suggestions.iter().map(|s| &*s.value).collect();
    assert_eq!(all, ["Bern", "Basel"]);
    assert_eq!(t.suggestions[0].label.as_deref(), Some("Capital"));
    assert!(t.suggestions[0].goes_with("cap") && !t.suggestions[1].goes_with("cap"));
    assert!(control(&mut p, "other").suggestions.is_empty());
    assert!(p.fill(t.node, &Entry::Suggested("Bern".into())));
    assert_eq!(say(&mut p, "said.join()"), "insertReplacementText,Bern");
}

fn picked(name: &str, kind: &str, data: &[u8]) -> Picked {
    Picked {
        name: name.into(),
        kind: kind.into(),
        modified: 1_000.0,
        data: std::sync::Arc::new(data.to_vec()),
    }
}

#[test]
fn a_file_field_takes_what_was_picked_and_its_script_hears_of_it() {
    let mut p = page_of(
        "<input id=one type=file accept='image/*, .PDF' onchange='said = one.files[0].name'>
        <input id=many type=file multiple>
        <script>var said = '', text = '';
        one.addEventListener('input', () => one.files[0].text().then(t => text = t))</script>",
    );
    let one = control(&mut p, "one");
    assert_eq!((one.kind, one.several), (Kind::File, false));
    assert_eq!(one.accepts, ["image/*", ".pdf"]);
    let two = [
        picked("a.PNG", "image/PNG", b"one"),
        picked("b", "", b"two"),
    ];
    assert!(p.fill(one.node, &Entry::Files(two.to_vec())));
    p.run(std::time::Duration::from_secs(1));
    assert_eq!(
        say(
            &mut p,
            "[said, text, one.files.length, one.files[0].type, one.files[0].lastModified,
            one.value].join()"
        ),
        "a.PNG,one,1,image/png,1000,C:\\fakepath\\a.PNG"
    );
    assert_eq!(control(&mut p, "one").value, "a.PNG");
    let many = control(&mut p, "many");
    assert!(many.several && many.accepts.is_empty());
    assert!(p.fill(many.node, &Entry::Files(two.to_vec())));
    assert_eq!(control(&mut p, "many").value, "a.PNG, b");
}

#[test]
fn a_form_goes_off_with_the_bytes_of_its_files() {
    let mut p = page_of(
        "<form id=f method=post enctype=multipart/form-data action=https://e.example/up>
        <input id=file type=file name=pic><button id=go>Send</button></form>",
    );
    let file = node(&mut p, "file");
    let bytes = [0, 159, 146, 150];
    p.fill(file, &Entry::Files(vec![picked("a.bin", "", &bytes)]));
    let go = node(&mut p, "go");
    assert!(p.tap(go));
    let asks = p.asks();
    let sent = asks.iter().find_map(|a| match a {
        Ask::Go(to) => Some(to),
        _ => None,
    });
    let sent = sent.expect("the form was sent");
    assert_eq!(sent.method, "POST");
    assert!(sent.body.windows(4).any(|w| w == bytes));
    let head = String::from_utf8_lossy(&sent.body).into_owned();
    assert!(head.contains("name=\"pic\"; filename=\"a.bin\""), "{head}");
}

#[test]
fn options_deep_within_a_group_are_found_without_looking_up_from_each() {
    let mut p = page_of("<select id=s><optgroup id=g></optgroup><option>last</select>");
    let made = "let at = g; for (let i = 0; i < 20000; i++) {
            at.append(document.createElement('option'));
            at = at.appendChild(document.createElement('i'));
        }
        g.firstChild.append('first'); 'ready'";
    assert_eq!(p.eval(made).as_deref(), Ok("ready"));
    let started = std::time::Instant::now();
    let found = "[s.options.length, s.options[0].text, s.options[20000].text].join()";
    assert_eq!(p.eval(found).as_deref(), Ok("20001,first,last"));
    // It took several seconds when each asked whether it is in the group.
    assert!(started.elapsed().as_millis() < 1000);
}

#[test]
fn a_list_opens_for_a_mouse_and_for_keys_but_a_reader_shows_it_by_itself() {
    use crate::ui::{new_pointer, pointer_down, pointer_move, pointer_up, Key, PointerKind};
    let lists = "<select id=a><option>One<option>Two</select>
         <select id=b disabled><option>One</select>";
    for desk in [true, false] {
        let options = Options {
            desk,
            ..Options::default()
        };
        let mut p = shown_with(options, lists, "").0;
        let [a, b] = ["a", "b"].map(|id| node(&mut p, id));
        let is_asked = |p: &mut LivePage, n: u32| {
            let all = p.asks();
            all.iter()
                .any(|a| matches!(a, Ask::Picker(x) if x.raw() == n))
        };
        for (n, opens) in [(a, desk), (b, false)] {
            let at = kobo_dom::NodeId::from_raw(n);
            p.act(|vm| {
                let id = new_pointer(vm, PointerKind::Mouse);
                pointer_move(vm, id, at, (5.0, 5.0))?;
                pointer_down(vm, id, 0)?;
                pointer_up(vm, id, 0)
            });
            assert_eq!(is_asked(&mut p, n), opens, "{desk}");
        }
        say(&mut p, "a.focus()");
        p.act(|vm| crate::ui::key_down(vm, &Key::named("ArrowDown"), false));
        assert_eq!(is_asked(&mut p, a), desk);
    }
}

#[test]
fn script_focus_after_a_press_depends_on_what_took_focus() {
    for (source, expected) in [
        ("<div id=hit>tap</div>", "true"),
        ("<button id=hit>tap</button>", "false"),
    ] {
        for blur in ["", "document.activeElement.blur();"] {
            let mut p = page_of(&format!(
                "{source}<div id=dest tabindex=0>there</div><script>
                 hit.onclick = () => {{ {blur} dest.focus() }}
                 </script>"
            ));
            let hit = node(&mut p, "hit");
            p.tap(hit);
            assert_eq!(say(&mut p, "document.activeElement.id"), "dest");
            assert_eq!(say(&mut p, "dest.matches(':focus-visible')"), expected);
        }
    }
}

#[test]
fn tab_starts_at_the_press_even_when_nothing_took_focus() {
    let mut p = page_of("<button>before</button><p id=hit>tap</p><button id=after>after</button>");
    let hit = node(&mut p, "hit");
    p.tap(hit);
    let key = crate::ui::Key::named("Tab");
    p.act(|vm| crate::ui::key_down(vm, &key, false).map(|_| ()));
    assert_eq!(say(&mut p, "document.activeElement.id"), "after");
}

#[test]
fn where_a_script_puts_the_focus_after_pressing_an_input_is_not_drawn() {
    let mut p = page_of(
        "<input id=in><p id=to tabindex=0>x</p><script>in_ = document.getElementById('in');
         in_.onclick = () => to.focus()</script>",
    );
    let b = node(&mut p, "in");
    p.tap(b);
    let look = "[to.matches(':focus'), to.matches(':focus-visible')].join()";
    assert_eq!(p.eval(look).as_deref(), Ok("true,false"));
    // Whoever writes sees where that goes.
    _ = p.eval("in_.focus()");
    assert_eq!(
        p.eval("in_.matches(':focus-visible')").as_deref(),
        Ok("true")
    );
}

#[test]
fn what_is_put_into_another_place_loses_the_focus() {
    let mut p = page_of("<div id=a><input id=in><input id=other></div><div id=b></div>");
    let look = "const e = document.getElementById('in'), now = () => document.activeElement.id;
        e.focus(); b.append(other); const was = now(); b.append(e); [was, now()].join()";
    assert_eq!(p.eval(look).as_deref(), Ok("in,"));
}

#[test]
fn setting_checked_to_the_same_value_still_overrides_the_default() {
    let mut p = page_of("<input id='box' type='checkbox' checked>");
    assert_eq!(
        say(
            &mut p,
            "box.checked=true; box.defaultChecked=false; box.checked"
        ),
        "true"
    );
    assert_eq!(
        say(
            &mut p,
            "box.checked=false; box.defaultChecked=true; box.checked"
        ),
        "false"
    );
    assert_eq!(
        say(
            &mut p,
            "box.indeterminate=true; box.indeterminate=true; box.indeterminate"
        ),
        "true"
    );
}

#[test]
fn a_query_box_can_offer_search_without_changing_ordinary_answers() {
    let mut p = page_of(
        r#"
        <form action="/search?from=home"><textarea id=a name=q></textarea></form>
        <form role=search><input id=b name=q></form>
        <textarea id=c role=searchbox></textarea>
        <textarea id=d inputmode=SEARCH></textarea>
        <textarea id=e role=searchbox enterkeyhint=Done></textarea>
        <form action="/answer"><textarea id=f name=q></textarea></form>
        <form method=post action="/search"><textarea id=g name=q></textarea></form>
        <form action="/search"><input type=password id=h name=q></form>"#,
    );
    for id in ["a", "b", "c", "d"] {
        assert_eq!(control(&mut p, id).enter.as_deref(), Some("search"), "{id}");
    }
    assert_eq!(control(&mut p, "e").enter.as_deref(), Some("done"));
    for id in ["f", "g", "h"] {
        assert_eq!(control(&mut p, id).enter, None, "{id}");
    }
}

#[test]
fn sending_a_multiline_search_respects_handlers_and_uses_the_default_button() {
    let mut p = page_of(
        r#"
        <form onsubmit="sent += event.submitter.id; return false">
        <textarea id=query role=searchbox name=q>tea</textarea>
        <button id=first>Search</button><button id=second>Other</button>
        </form><script>var sent = '', keys = '';
        query.onkeydown = e => { keys += 'd'; e.preventDefault(); };
        query.onkeyup = e => { keys += 'u'; };</script>"#,
    );
    let query = node(&mut p, "query");
    assert!(p.send(query));
    assert_eq!(say(&mut p, "sent + keys"), "du");
    say(
        &mut p,
        "query.onkeydown = null; query.onkeypress = e => e.preventDefault()",
    );
    assert!(p.send(query));
    assert_eq!(say(&mut p, "sent + keys"), "duu");
    say(&mut p, "query.onkeypress = null");
    assert!(p.send(query));
    assert_eq!(say(&mut p, "sent + keys"), "firstduuu");
    assert_eq!(control(&mut p, "query").value, "tea");
}

#[test]
fn only_the_explicit_query_action_can_send_a_lone_textarea() {
    let mut p = page_of(
        r#"
        <form onsubmit="sent++; return false"><textarea id=q enterkeyhint=search></textarea></form>
        <form onsubmit="sent++; return false"><textarea id=note></textarea></form>
        <script>var sent = 0</script>"#,
    );
    let note = node(&mut p, "note");
    assert!(p.send(note));
    assert_eq!(control(&mut p, "note").value, "\n");
    assert_eq!(say(&mut p, "sent"), "0");
    let q = node(&mut p, "q");
    assert!(p.send(q));
    assert_eq!(control(&mut p, "q").value, "");
    assert_eq!(say(&mut p, "sent"), "1");
}

#[test]
fn editing_a_decimal_keeps_the_point_and_distinguishes_script_assignments() {
    let mut p = page_of("<input type=number step=any id=n required>");
    say(&mut p, "n.focus()");
    p.act(|vm| crate::typing::type_text(vm, "1."));
    assert_eq!(say(&mut p, "[n.value, n.validity.valid].join()"), "1,true");
    assert_eq!(control(&mut p, "n").value, "1.");
    p.act(|vm| crate::typing::type_text(vm, "5e"));
    let state = "[n.value,n.validity.badInput,n.validity.valueMissing].join()";
    assert_eq!(say(&mut p, state), ",true,true");
    p.act(|vm| crate::typing::type_text(vm, "2"));
    assert_eq!(say(&mut p, "n.valueAsNumber"), "150");
    say(&mut p, "n.value = '1.'");
    assert_eq!(say(&mut p, state), ",false,true");
}

#[test]
fn rejected_exponent_signs_preserve_the_value_cursor_and_input_count() {
    use crate::typing::{key_down, key_up, type_text, Key};
    let mut p = page_of("<input type=number id=n>");
    say(&mut p, "n.focus(); var count=0; n.oninput=()=>count++");
    p.act(|vm| {
        type_text(vm, "1e+1")?;
        let left = Key::named("ArrowLeft");
        for _ in 0..2 {
            key_down(vm, &left, false)?;
            key_up(vm, &left)?;
        }
        type_text(vm, "+-")
    });
    assert_eq!(say(&mut p, "[n.valueAsNumber,count].join()"), "10,4");
    p.act(|vm| {
        let home = Key::named("Home");
        key_down(vm, &home, false)?;
        key_up(vm, &home)?;
        type_text(vm, "+")
    });
    assert_eq!(say(&mut p, "n.valueAsNumber"), "10");
    assert_eq!(control(&mut p, "n").value, "+1e+1");
}

#[test]
fn email_selects_the_displayed_text_and_keeps_range_properties_unavailable() {
    let mut p = page_of("<input type=email id=i>");
    say(&mut p, "i.focus()");
    p.act(|vm| crate::typing::type_text(vm, " foo@bar  "));
    assert_eq!(say(&mut p, "i.value"), "foo@bar");
    let selected = "i.select(); getSelection().toString()";
    assert_eq!(say(&mut p, selected), " foo@bar  ");
    assert_eq!(say(&mut p, "i.selectionStart === null"), "true");
    say(&mut p, "i.value = i.value");
    assert_eq!(say(&mut p, selected), "foo@bar");
}

#[test]
fn reader_edits_keep_drafts_in_separate_fields_until_reset_or_clear() {
    let mut p = page_of("<form id=f><input type=number id=n><input type=email id=i></form>");
    let n = node(&mut p, "n");
    let i = node(&mut p, "i");
    p.fill(n, &Entry::Text("2.".into()));
    assert_eq!(say(&mut p, "n.value"), "2");
    p.fill(n, &Entry::Text("2e".into()));
    p.fill(i, &Entry::Text(" ".into()));
    assert_eq!(
        say(&mut p, "[n.validity.badInput,i.validity.badInput].join()"),
        "true,false"
    );
    assert_eq!(control(&mut p, "n").value, "2e");
    p.fill(n, &Entry::Text(String::new()));
    assert_eq!(say(&mut p, "n.validity.badInput"), "false");
    p.fill(n, &Entry::Text("3e".into()));
    assert_eq!(say(&mut p, "f.reset(); n.validity.badInput"), "false");
    assert_eq!(control(&mut p, "i").value, "");
}
