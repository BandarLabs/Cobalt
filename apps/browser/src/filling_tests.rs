use super::*;

fn control(kind: Kind) -> Control {
    Control {
        node: 7,
        kind,
        value: String::new(),
        label: String::new(),
        hint: String::new(),
        min: None,
        max: None,
        step: None,
        longest: None,
        several: false,
        accepts: Vec::new(),
        suggestions: Vec::new(),
        options: Vec::new(),
        read_only: false,
        next: None,
        enter: None,
    }
}
fn open(control: Control) -> Filling {
    // The day before the one after Christmas in 2026, at half past nine.
    let today = dates::date_time("2026-12-26T09:30");
    Filling::new(control, today, &kobo_ui::CLARA_BW_METRICS)
}
fn press(f: &mut Filling, name: &str) -> Did {
    f.press(action_id(name), "put aside")
}
/// Types the first letters of the second row, which are on every layer.
fn type_keys(f: &mut Filling, count: usize) {
    for key in 0..count {
        assert_eq!(press(f, &format!("kb.r0c{key}")), Did::Changed);
    }
}
fn over(did: Did) -> String {
    match did {
        Did::Over(entries, _) => match entries.as_slice() {
            [(7, Entry::Text(text))] => text.clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn revealing_a_password_never_copies_it_into_the_painted_page_preview() {
    let mut f = open(control(Kind::Secret(Keys::Text)));
    assert!(f.type_text("never in the picture"));
    assert!(f.preview().is_none());
    assert_eq!(press(&mut f, "fill-show"), Did::Changed);
    assert!(f.preview().is_none());
}

#[test]
fn a_password_is_seen_as_dots_but_for_the_letter_just_typed() {
    let mut f = open(control(Kind::Secret(Keys::Text)));
    type_keys(&mut f, 3);
    let seen = f.seen();
    assert!(seen.starts_with("\u{2022}\u{2022}") && !seen.ends_with('\u{2022}'));
    assert!(f.shows_a_letter());
    f.hide_the_letter();
    assert_eq!(f.seen(), "\u{2022}\u{2022}\u{2022}");
    press(&mut f, "fill-show");
    assert!(!f.seen().contains('\u{2022}'));
    press(&mut f, "fill-show");
    assert_eq!(f.seen(), "\u{2022}\u{2022}\u{2022}");
}

#[test]
fn a_password_that_is_shown_is_covered_when_the_reader_is_put_down() {
    let mut f = open(control(Kind::Secret(Keys::Text)));
    type_keys(&mut f, 2);
    press(&mut f, "fill-show");
    f.cover();
    assert_eq!(f.seen(), "\u{2022}\u{2022}");
}

#[test]
fn a_password_that_was_there_is_not_shown_when_its_field_opens() {
    let mut c = control(Kind::Secret(Keys::Text));
    c.value = "made up".into();
    let mut f = open(c);
    assert!(!f.seen().contains("made"));
    assert_eq!(over(press(&mut f, "fill-close")), "made up");
}

#[test]
fn return_goes_to_the_next_field_and_sends_from_the_last() {
    let mut c = control(Kind::Line(Keys::Email));
    c.next = Some(9);
    let mut f = open(c.clone());
    assert_eq!(f.enter(), "Next");
    assert!(matches!(
        press(&mut f, "kb.enter"),
        Did::Over(_, Then::Next(9))
    ));
    c.next = None;
    let mut f = open(c);
    assert_eq!(f.enter(), "Go");
    assert!(matches!(
        press(&mut f, "kb.enter"),
        Did::Over(_, Then::Send)
    ));
}

#[test]
fn a_field_takes_no_more_than_the_page_says_it_does() {
    let mut c = control(Kind::Line(Keys::Text));
    c.longest = Some(2);
    let mut f = open(c);
    type_keys(&mut f, 5);
    assert_eq!(f.seen().chars().count(), 2);
    press(&mut f, "fill-paste");
    assert_eq!(f.seen().chars().count(), 2);
}

#[test]
fn what_was_put_aside_is_pasted_where_the_caret_is() {
    let mut c = control(Kind::Line(Keys::Text));
    c.value = "ab".into();
    let mut f = open(c);
    press(&mut f, "kb.left");
    press(&mut f, "fill-paste");
    assert_eq!(over(press(&mut f, "fill-close")), "aput asideb");
}

#[test]
fn lines_are_added_and_return_only_puts_the_keyboard_away() {
    let mut f = open(control(Kind::Lines));
    type_keys(&mut f, 1);
    press(&mut f, "fill-line");
    let did = press(&mut f, "kb.enter");
    assert!(matches!(&did, Did::Over(_, Then::Stay)));
    assert!(over(did).ends_with('\n'));
}

#[test]
fn a_day_is_picked_from_its_month_and_the_month_from_its_year() {
    let mut f = open(control(Kind::Date));
    press(&mut f, "fill-later");
    assert_eq!(over(press(&mut f, "fill-day-31")), "2027-01-31");
    let mut f = open(control(Kind::Date));
    press(&mut f, "fill-years");
    press(&mut f, "fill-earlier");
    press(&mut f, "fill-year-1992");
    press(&mut f, "fill-earlier");
    press(&mut f, "fill-earlier");
    for _ in 0..8 {
        press(&mut f, "fill-earlier");
    }
    assert_eq!(over(press(&mut f, "fill-day-29")), "1992-02-29");
    assert_eq!(press(&mut f, "fill-day-30"), Did::Nothing);
}

#[test]
fn a_week_a_month_and_a_time_are_said_as_pages_want_them() {
    let mut f = open(control(Kind::Week));
    assert_eq!(over(press(&mut f, "fill-day-27")), "2026-W52");
    let mut f = open(control(Kind::Month));
    assert_eq!(over(press(&mut f, "fill-month-0")), "2026-01");
    let mut f = open(control(Kind::Time));
    press(&mut f, "fill-hour-7");
    press(&mut f, "fill-more");
    assert_eq!(over(press(&mut f, "fill-set")), "07:31");
    let mut f = open(control(Kind::DateTime));
    assert_eq!(press(&mut f, "fill-day-1"), Did::Changed);
    assert_eq!(over(press(&mut f, "fill-set")), "2026-12-01T09:30");
}

#[test]
fn a_time_is_picked_on_a_12_hour_clock_and_still_sent_as_pages_want_it() {
    let metrics = kobo_ui::CLARA_BW_METRICS;
    let screen = |f: &Filling| {
        let What::Clock(clock) = &f.what else {
            panic!("not a clock")
        };
        let screen = clock
            .screen(ScreenBuilder::new("time"), &control(Kind::Time), &metrics)
            .build();
        let issues = screen.validate(&metrics);
        assert!(issues.is_empty(), "{issues:?}");
        format!("{screen:?}")
    };
    let mut f = open(control(Kind::Time));
    press(&mut f, "fill-hour-19");
    assert!(screen(&f).contains("19:30"));
    kobo_sdk::clock::learn_time_format(kobo_sdk::clock::TimeFormat::Hours12);
    let shown = screen(&f);
    for part in ["7:30 PM", "12 AM", "11 PM"] {
        assert!(shown.contains(part), "{part} in {shown}");
    }
    assert_eq!(over(press(&mut f, "fill-set")), "19:30");
}

#[test]
fn done_is_on_the_panel_however_it_is_held_and_times_are_written() {
    use kobo_sdk::clock::{learn_time_format, TimeFormat};
    let upright = kobo_ui::CLARA_BW_METRICS;
    let mut sideways = upright;
    (sideways.width, sideways.height) = (upright.height, upright.width);
    // With a value there is a Clear button to find room for too.
    let mut filled = control(Kind::Time);
    filled.value = "19:30".into();
    let f = open(filled);
    for metrics in [upright, sideways] {
        for format in [TimeFormat::Hours24, TimeFormat::Hours12] {
            learn_time_format(format);
            let issues = f.picker(&metrics).build().validate(&metrics);
            assert!(issues.is_empty(), "{format:?} {metrics:?}: {issues:?}");
        }
    }
}

#[test]
fn a_slider_moves_by_the_steps_of_the_page_and_stays_between_its_ends() {
    let mut c = control(Kind::Range);
    (c.min, c.max, c.step) = (Some(1.0), Some(10.0), Some(4.0));
    c.value = "5".into();
    let mut f = open(c);
    for _ in 0..3 {
        press(&mut f, "fill-more");
    }
    assert_eq!(over(press(&mut f, "fill-set")), "9");
    let mut c = control(Kind::Range);
    (c.min, c.max, c.step) = (Some(0.0), Some(1.0), Some(0.1));
    c.value = "0.2".into();
    let mut f = open(c);
    press(&mut f, "fill-more");
    assert_eq!(over(press(&mut f, "fill-set")), "0.3");
}

#[test]
fn of_a_list_that_takes_several_all_are_said_at_the_end() {
    let option = |node, chosen| Choice {
        node,
        label: format!("Number {node}"),
        group: None,
        chosen,
        disabled: false,
    };
    let mut c = control(Kind::Choice { several: true });
    c.options = vec![option(1, true), option(2, false)];
    let mut f = open(c.clone());
    assert_eq!(press(&mut f, "fill-option-1"), Did::Changed);
    let all = vec![(1, Entry::Checked(true)), (2, Entry::Checked(true))];
    assert_eq!(press(&mut f, "fill-set"), Did::Over(all, Then::Stay));
    c.kind = Kind::Choice { several: false };
    let mut f = open(c);
    let one = vec![(2, Entry::Checked(true))];
    assert_eq!(press(&mut f, "fill-option-1"), Did::Over(one, Then::Stay));
}

#[test]
fn every_picker_fits_on_the_glass() {
    let metrics = kobo_ui::CLARA_BW_METRICS;
    for kind in [
        Kind::Date,
        Kind::DateTime,
        Kind::Month,
        Kind::Week,
        Kind::Time,
        Kind::Range,
        Kind::Color,
        Kind::File,
    ] {
        let mut c = control(kind);
        // Three months of 2026 need six weeks, and one that is chosen can be
        // cleared as well.
        c.value = match kind {
            Kind::Date => "2026-08-30".into(),
            Kind::Time => "10:35".into(),
            _ => String::new(),
        };
        let mut f = open(c);
        let files = (0..40).map(|n| (format!("key-{n}"), format!("book-{n}.epub"), n << 17));
        f.offer(files, 2 << 20, &metrics);
        assert!(
            kobo_web_layout::fits(&f.picker(&metrics).build(), &metrics),
            "{kind:?}"
        );
    }
}

#[test]
fn what_a_page_suggests_is_shown_as_far_as_it_goes_with_what_is_typed() {
    let suggestion = |value: &str, label: Option<&str>| Suggestion {
        value: value.into(),
        label: label.map(Into::into),
    };
    let mut line = control(Kind::Line(Keys::Text));
    line.suggestions = vec![
        suggestion("Oslo", None),
        suggestion("Lima", Some("On the equator")),
        suggestion("Quito", None),
        suggestion("Rome", None),
    ];
    let mut f = open(line);
    let shown = |f: &Filling| -> Vec<String> { f.suggested().map(|s| s.value.clone()).collect() };
    assert_eq!(shown(&f), ["Oslo", "Lima", "Quito", "Rome"]);
    // A "q" is the first letter of that row.
    type_keys(&mut f, 1);
    assert_eq!(shown(&f), ["Lima", "Quito"]);
    let picked = Entry::Suggested("Quito".into());
    let over = Did::Over(vec![(7, picked)], Then::Stay);
    assert_eq!(press(&mut f, "fill-suggested-1"), over);
}

#[test]
fn nothing_is_suggested_for_a_password() {
    let mut field = control(Kind::Secret(Keys::Text));
    field.suggestions = vec![Suggestion {
        value: "secret".into(),
        label: None,
    }];
    let f = open(field);
    assert_eq!(f.suggested().count(), 0);
}

#[test]
fn the_action_on_return_agrees_with_its_label() {
    for (kind, hint, next, label, expected) in [
        (Kind::Lines, "search", Some(9), "Search", Then::Send),
        (Kind::Lines, "next", Some(9), "Next", Then::Next(9)),
        (Kind::Lines, "send", None, "Send", Then::Send),
        (Kind::Line(Keys::Text), "done", Some(9), "Done", Then::Stay),
        (Kind::Line(Keys::Text), "done", None, "Done", Then::Stay),
        (Kind::Line(Keys::Email), "next", None, "Done", Then::Stay),
        (Kind::Line(Keys::Text), "go", Some(9), "Go", Then::Send),
        (Kind::Editor, "previous", None, "Done", Then::Stay),
    ] {
        let mut c = control(kind);
        c.enter = Some(hint.into());
        c.next = next;
        let mut f = open(c);
        assert_eq!(f.enter(), label);
        assert!(f.type_text("tea"));
        let entry = Entry::Text("tea".into());
        assert_eq!(
            press(&mut f, "kb.enter"),
            Did::Over(vec![(7, entry)], expected)
        );
    }
}

#[test]
fn editing_a_search_textarea_keeps_the_query_visible_until_done_or_cancelled() {
    let mut c = control(Kind::Lines);
    c.enter = Some("search".into());
    c.value = "old query".into();
    let mut f = open(c.clone());
    let screen = |f: &Filling| {
        let above = f.above_page(ScreenBuilder::new("test").reading(true));
        f.below(above, true).build()
    };
    let with_clear = |f: &Filling| {
        screen(f).nodes.iter().any(|n| {
            matches!(
                n,
                kobo_sdk::Node::Field { clear: Some(id), .. }
                    if *id == action_id("fill-clear")
            )
        })
    };
    assert!(kobo_web_layout::fits(
        &screen(&f),
        &kobo_ui::CLARA_BW_METRICS
    ));
    assert!(with_clear(&f));
    assert_eq!(press(&mut f, "fill-clear"), Did::Changed);
    assert!(!with_clear(&f));
    assert_eq!(f.seen(), "");
    assert!(f.type_text("new"));
    assert_eq!(press(&mut f, "fill-cancel"), Did::Over(vec![], Then::Stay));
    let mut f = open(c);
    assert_eq!(press(&mut f, "fill-value"), Did::Changed);
    type_keys(&mut f, 1);
    assert_eq!(f.seen(), "q");
    assert_eq!(
        press(&mut f, "fill-close"),
        Did::Over(vec![(7, Entry::Text("q".into()))], Then::Stay)
    );
}

#[test]
fn replacing_a_selection_counts_the_new_text_in_utf16_units() {
    let mut c = control(Kind::Line(Keys::Text));
    c.value = "AB".into();
    c.longest = Some(2);
    let mut f = open(c);
    press(&mut f, "kb.select-all");
    press(&mut f, "kb.select-all");
    assert!(f.type_text("🌊a"));
    assert_eq!(f.seen(), "AB");
    assert!(!f.complaint().is_empty());
    f.press(action_id("fill-paste"), "🌊");
    assert_eq!(f.seen(), "🌊");
    assert!(f.complaint().is_empty());
    type_keys(&mut f, 1);
    assert_eq!(f.seen(), "🌊");
    press(&mut f, "kb.select-all");
    press(&mut f, "kb.left");
    press(&mut f, "kb.delete");
    assert_eq!(f.seen(), "");
    assert_eq!(press(&mut f, "kb.cancel"), Did::Over(vec![], Then::Stay));
}

#[test]
fn a_refused_character_never_unmasks_an_existing_password_letter() {
    let mut c = control(Kind::Secret(Keys::Text));
    c.value = "AZ".into();
    c.longest = Some(2);
    let mut f = open(c);
    type_keys(&mut f, 1);
    assert_eq!(f.seen(), "••");
    assert!(!f.shows_a_letter());
    press(&mut f, "kb.select-all");
    let sheet = f
        .below(f.above_page(ScreenBuilder::new("test")), false)
        .build();
    assert!(sheet.nodes.iter().any(|node| {
        matches!(node, kobo_sdk::Node::Field { value, .. }
            if value.contains("••") && !value.contains("AZ"))
    }));
    type_keys(&mut f, 1);
    assert!(f.shows_a_letter());
    assert_eq!(press(&mut f, "elsewhere"), Did::Nothing);
    assert!(f.shows_a_letter());
    press(&mut f, "fill-show");
    press(&mut f, "fill-show");
    assert_eq!(f.seen(), "•");
    press(&mut f, "fill-clear");
    f.press(action_id("fill-paste"), "xy");
    assert_eq!(f.seen(), "••");
}

#[test]
fn literal_bars_in_later_lines_do_not_move_the_multiline_preview() {
    let mut c = control(Kind::Lines);
    c.value = "one\ntwo\nthree\nfour\n|five".into();
    let mut f = open(c);
    press(&mut f, "kb.home");
    let What::Typed(t) = &f.what else { panic!() };
    assert_eq!(t.last_lines(), "|one\ntwo\nthree");
}
