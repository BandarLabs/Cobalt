use super::tests::PANELS;
use super::*;

fn heading(id: u32, text: &str) -> Node {
    Node::Heading {
        id: NodeId(id),
        text: text.to_owned(),
        level: 1,
    }
}

fn text(id: u32, words: &str) -> Node {
    Node::Text {
        id: NodeId(id),
        text: words.to_owned(),
        links: Vec::new(),
    }
}

fn command(id: u32, depth: u8, words: &str) -> Node {
    Node::Quote {
        id: NodeId(id),
        depth,
        role: QuoteRole::Command,
        text: words.to_owned(),
        fold: None,
    }
}

fn button(id: u32) -> Node {
    Node::Button {
        id: NodeId(id),
        action: ActionId(id),
        label: "Enter the address".to_owned(),
        state: ControlState::Enabled,
        emphasis: Emphasis::Primary,
    }
}

fn pairing() -> Screen {
    Screen::new(
        1,
        vec![
            heading(2, "Pair with your computer"),
            text(3, "On your computer, run these two."),
            heading(4, "If it cannot reach this reader"),
            text(5, "Enter the address and code it prints."),
            button(6),
        ],
    )
    .with_top_bar(TopBar::new(NodeId(90), "Deck"))
}

fn top_of(layout: &Layout, id: u32) -> Rect {
    layout
        .nodes
        .iter()
        .find(|node| node.id == NodeId(id))
        .map(|node| node.rect)
        .expect("laid out")
}

#[test]
fn protocol_seventeen_takes_the_heading_down_and_a_secondary_line_up() {
    let sizes = || {
        [
            FontSize::Caption,
            FontSize::Note,
            FontSize::Body,
            FontSize::Title,
            FontSize::Heading,
        ]
        .map(FontSize::tenth_mm)
    };
    assert_eq!(
        with_typography(Typography::Quiet, sizes),
        [24, 27, 31, 38, 46]
    );
    assert_eq!(
        with_typography(Typography::Folio, sizes),
        [24, 24, 31, 42, 54]
    );
    assert_eq!(
        with_typography(Typography::Paperback, sizes),
        [24, 24, 31, 42, 54]
    );
}

#[test]
fn a_screen_measured_in_folio_keeps_every_block_one_millimetre_from_the_next() {
    for (name, metrics) in PANELS {
        let layout = pairing()
            .with_typography(Typography::Folio)
            .layout_for(&metrics);
        let gap = metrics.space(Space::Tight);
        for (above, below) in [(2, 3), (3, 4), (4, 5), (5, 6)] {
            let above = top_of(&layout, above);
            assert_eq!(
                top_of(&layout, below).y,
                above.y + above.height + gap,
                "{name}"
            );
        }
        assert_eq!(layout.content.y, top_of(&layout, 2).y, "{name}");
    }
}

#[test]
fn a_heading_that_opens_a_second_section_is_set_four_millimetres_below_the_first() {
    for (name, metrics) in PANELS {
        let layout = pairing().layout_for(&metrics);
        let paragraph = top_of(&layout, 3);
        assert_eq!(
            top_of(&layout, 4).y,
            paragraph.y + paragraph.height + metrics.space(Space::Medium),
            "{name}"
        );
        // A heading belongs to what it introduces.
        let opening = top_of(&layout, 2);
        assert_eq!(
            top_of(&layout, 3).y,
            opening.y + opening.height + metrics.space(Space::Tight),
            "{name}"
        );
        let sentence = top_of(&layout, 5);
        assert_eq!(
            top_of(&layout, 6).y,
            sentence.y + sentence.height + metrics.space(Space::Small),
            "{name}"
        );
    }
}

#[test]
fn content_starts_two_millimetres_under_the_bar_except_on_a_page_of_a_book() {
    for (name, metrics) in PANELS {
        let quiet = pairing().layout_for(&metrics).content.y;
        let folio = pairing()
            .with_typography(Typography::Folio)
            .layout_for(&metrics)
            .content
            .y;
        assert_eq!(
            quiet - folio,
            metrics.tenth_mm(20) - metrics.space(Space::Tight),
            "{name}"
        );

        let mut book = pairing();
        book.reading = true;
        let mut folio_book = book.clone().with_typography(Typography::Folio);
        folio_book.reading = true;
        assert_eq!(
            book.layout_for(&metrics).content.y,
            folio_book.layout_for(&metrics).content.y,
            "{name}: a book page lost a line to the bar"
        );
    }
}

/// Pagination and layout have to agree on where the page starts, or the last
/// line a paginator fitted is drawn under the bottom margin.
#[test]
fn the_prose_area_starts_where_the_first_paragraph_is_drawn() {
    for (name, metrics) in PANELS {
        for reading in [false, true] {
            let mut screen = Screen::new(1, vec![text(2, "One paragraph.")])
                .with_top_bar(TopBar::new(NodeId(90), "Reader"));
            screen.reading = reading;
            let face = if reading { Face::Reading } else { Face::Text };
            let area = metrics.prose_area_in(true, false, face);
            let top = metrics.height - metrics.screen_margin() - area.height;
            assert_eq!(
                screen.layout_for(&metrics).content.y,
                top,
                "{name}, reading {reading}"
            );
        }
    }
}

#[test]
fn a_command_is_set_on_a_panel_the_width_of_the_column_whatever_its_depth() {
    for (name, metrics) in PANELS {
        let screen = Screen::new(
            1,
            vec![
                command(2, 3, "kobo sidekick init"),
                Node::Quote {
                    id: NodeId(3),
                    depth: 0,
                    role: QuoteRole::Body,
                    text: "A paragraph in the same column.".to_owned(),
                    fold: None,
                },
            ],
        );
        let layout = screen.layout_for(&metrics);
        let panel = layout
            .nodes
            .iter()
            .find(|node| node.id == NodeId(2))
            .expect("laid out");
        let column = top_of(&layout, 3);
        assert_eq!(
            panel.kind,
            LayoutKind::Quote(0, QuoteRole::Command),
            "{name}"
        );
        assert_eq!(
            (panel.rect.x, panel.rect.width),
            (column.x, column.width),
            "{name}"
        );
        assert_eq!(panel.text_lines, ["kobo sidekick init"], "{name}");
        let line = FontSize::Body.line_height_in(Face::Mono);
        assert_eq!(
            panel.rect.height,
            max(MIN_TEXT_HEIGHT, line + 2 * metrics.space(Space::Tight)),
            "{name}"
        );
        let issues = screen.validate(&metrics);
        assert!(issues.is_empty(), "{name}: {issues:?}");
    }
}

#[test]
fn a_command_wraps_at_its_spaces_and_never_after_a_slash_or_a_hyphen() {
    let words = "kobo frame push ~/Pictures/Family --device clara-bw";
    let (cell, _) = measure_text_in("0", FontSize::Body, Face::Mono);
    // Wider than the longest word, so every break has a space to fall at.
    for columns in 18..40 {
        let lines = wrap_command(words, cell * columns, FontSize::Body);
        let mut rejoined = lines
            .join(" ")
            .split(' ')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        rejoined.retain(|word| !word.is_empty());
        assert_eq!(
            rejoined,
            words.split(' ').collect::<Vec<_>>(),
            "{columns} columns broke a word: {lines:?}"
        );
        for line in &lines {
            assert!(
                measure_text_in(line, FontSize::Body, Face::Mono).0 <= cell * columns,
                "{line:?} is wider than {columns} columns"
            );
        }
    }
}

#[test]
fn wrapped_listing_keeps_indent_and_combining_marks_with_their_base() {
    let code = "  e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}";
    let width = measure_text_in("000", FontSize::Body, Face::Mono).0;
    let lines = wrap_command(code, width, FontSize::Body);
    assert_eq!(lines.concat(), code);
    assert!(lines.len() > 1);
    assert!(lines.iter().all(|s| !s.starts_with('\u{301}')));
}

#[test]
fn a_word_wider_than_the_column_is_broken_between_characters_and_every_character_kept() {
    let path = "/Users/someone/Library/Application Support/Cobalt";
    let (cell, _) = measure_text_in("0", FontSize::Body, Face::Mono);
    let lines = wrap_command(path, cell * 8, FontSize::Body);
    assert_eq!(lines.concat().replace(' ', ""), path.replace(' ', ""));
    assert!(lines
        .iter()
        .all(|line| measure_text_in(line, FontSize::Body, Face::Mono).0 <= cell * 8));
    // A column narrower than one letter still ends.
    assert_eq!(wrap_command("abc", 1, FontSize::Body), ["a", "b", "c"]);
}

#[test]
fn a_command_reaching_a_paginated_thread_is_set_as_what_was_said() {
    let metrics = CLARA_BW_METRICS;
    let area = metrics.prose_area(true, false);
    let pages = paginate_tagged(
        &[(0, 0, QuoteRole::Command, "kobo connect hn")],
        &metrics,
        area,
    );
    assert_eq!(pages[0][0].2, QuoteRole::Body);
}

/// Wherever Folio fitted a screen, the quiet edition fits it too: the room it
/// adds is given back before a single line is lost for it.
#[test]
fn a_screen_with_no_room_to_spare_gives_the_room_back_before_it_loses_a_line() {
    let build = |words: usize| {
        Screen::new(
            1,
            vec![
                heading(2, "Pair with your computer"),
                text(3, &"word ".repeat(words)),
                button(4),
            ],
        )
        .with_top_bar(TopBar::new(NodeId(90), "Deck"))
    };
    for (name, metrics) in PANELS {
        let mut given_back = 0;
        let mut spaced = 0;
        for words in (20..4000).step_by(5) {
            let folio = build(words).with_typography(Typography::Folio);
            if !folio.validate(&metrics).is_empty() {
                break;
            }
            let quiet = build(words);
            let issues = quiet.validate(&metrics);
            assert!(issues.is_empty(), "{name}, {words} words: {issues:?}");
            if quiet.layout_for(&metrics).content.y == folio.layout_for(&metrics).content.y {
                given_back += 1;
            } else {
                spaced += 1;
            }
        }
        assert!(spaced > 0, "{name}: the room was never kept");
        // The last whole line can leave more than a millimetre on a
        // particular panel. Exercise the boundary at a smaller usable height.
        if given_back == 0 {
            let quiet = build(20);
            let folio = build(20).with_typography(Typography::Folio);
            let mut panel = metrics;
            while folio.validate(&panel).is_empty() {
                if quiet.layout_for(&panel).content.y == folio.layout_for(&panel).content.y {
                    assert!(quiet.validate(&panel).is_empty(), "{name}");
                    given_back += 1;
                    break;
                }
                panel.height -= 1;
            }
        }
        assert!(given_back > 0, "{name}: the room was never needed back");
    }
}

/// A command that fits is drawn exactly as written: two spaces inside quotes
/// are part of an argument, and a line break the application wrote is kept.
#[test]
fn a_command_keeps_its_own_spaces_and_line_breaks() {
    let (cell, _) = measure_text_in("0", FontSize::Body, Face::Mono);
    assert_eq!(
        wrap_command(
            "printf '%s' 'a  b'\nkobo  sidekick run",
            cell * 40,
            FontSize::Body
        ),
        ["printf '%s' 'a  b'", "kobo  sidekick run"]
    );
    // Only the run of spaces a line breaks at is dropped.
    assert_eq!(
        wrap_command("kobo  frame push", cell * 11, FontSize::Body),
        ["kobo  frame", "push"]
    );
    assert_eq!(
        wrap_command("kobo frame  push\n", cell * 10, FontSize::Body),
        ["kobo frame", "push"]
    );
    assert_eq!(
        wrap_command("kobo deck init\n\nkobo deck run", cell * 20, FontSize::Body),
        ["kobo deck init", "", "kobo deck run"]
    );
}

fn tabbed(typography: Typography, body: Node) -> Screen {
    Screen::new(
        1,
        vec![
            Node::Tabs {
                id: NodeId(2),
                tabs: vec![
                    Chip::new(ActionId(3), "Boards"),
                    Chip::new(ActionId(4), "Tone"),
                ],
                selected: 0,
            },
            body,
        ],
    )
    .with_top_bar(TopBar::new(NodeId(1), "Gallery"))
    .with_typography(typography)
}

fn tab_top(screen: &Screen) -> i32 {
    screen
        .layout()
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Tab(..)))
        .expect("the tabs are drawn")
        .rect
        .y
}

#[test]
fn a_tab_strip_stays_where_it_was_on_a_page_that_gave_its_room_back() {
    let board = || Node::Grid {
        id: NodeId(5),
        columns: 3,
        square: true,
        cells: (0..9)
            .map(|index| Cell::new(ActionId(10 + index), format!("{index}")))
            .collect(),
    };
    let words = || Node::Text {
        id: NodeId(5),
        text: "A page with room to spare.".into(),
        links: Vec::new(),
    };
    // A screen built round a board gives its room back. From Fine the room
    // under the top bar goes last, so the tabs over a board sit where the
    // tabs over a page of words do.
    assert_eq!(
        tab_top(&tabbed(Typography::Fine, board())),
        tab_top(&tabbed(Typography::Fine, words()))
    );
    // An application at an older protocol measured them a step apart, and
    // keeps that.
    assert!(
        tab_top(&tabbed(Typography::Quiet, board())) < tab_top(&tabbed(Typography::Quiet, words()))
    );
}

fn pinned(typography: Typography) -> (Rect, Rect) {
    pinned_under(
        typography,
        vec![
            Node::Text {
                id: NodeId(2),
                text: "Nothing here yet.".into(),
                links: Vec::new(),
            },
            Node::Flex { id: NodeId(3) },
        ],
    )
}

fn pinned_under(typography: Typography, mut nodes: Vec<Node>) -> (Rect, Rect) {
    nodes.push(Node::Button {
        id: NodeId(4),
        action: ActionId(5),
        label: "Try a sample".into(),
        state: ControlState::Enabled,
        emphasis: Emphasis::Normal,
    });
    let screen = Screen::new(1, nodes)
        .with_top_bar(TopBar::new(NodeId(1), "Shelf"))
        .with_bottom_action(BottomAction::new(
            NodeId(6),
            BarAction::new(ActionId(7), "Browse"),
        ))
        .with_typography(typography);
    let layout = screen.layout();
    let button = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Button(ActionId(5), ..)))
        .expect("the pinned button")
        .rect;
    let bar = layout
        .nodes
        .iter()
        .find(|node| node.kind.acts_on() == Some(ActionId(7)))
        .expect("the bottom action")
        .rect;
    (button, bar)
}

#[test]
fn what_a_fill_pushes_to_the_foot_rests_above_the_bottom_bar_rather_than_on_its_rule() {
    let band_top = CLARA_BW_METRICS.height - CLARA_BW_METRICS.nav_bar_height();
    let (fine, bar) = pinned(Typography::Fine);
    let (quiet, _) = pinned(Typography::Quiet);
    assert!(bar.y >= band_top);
    // An application at an older protocol keeps the foot it measured; from
    // Fine the fill stops two millimetres shorter.
    assert_eq!(
        (quiet.y + quiet.height) - (fine.y + fine.height),
        CLARA_BW_METRICS.space(Space::Small)
    );
    assert!(fine.y + fine.height + CLARA_BW_METRICS.space(Space::Small) <= band_top);
}

#[test]
fn what_follows_an_empty_state_rests_above_the_bottom_bar_rather_than_on_its_rule() {
    let splash = || {
        vec![Node::Splash {
            id: NodeId(2),
            glyph: Some(Glyph::Book),
            title: "Your shelf is empty".into(),
            summary: "Add a comic from your computer.".into(),
        }]
    };
    let (fine, _) = pinned_under(Typography::Fine, splash());
    let (quiet, _) = pinned_under(Typography::Quiet, splash());
    assert_eq!(
        (quiet.y + quiet.height) - (fine.y + fine.height),
        CLARA_BW_METRICS.space(Space::Small)
    );
}

/// What something that packs a page ahead of the layout is told about a
/// command has to be what the layout then draws, or the page it packed is a
/// line too long.
#[test]
fn a_command_is_as_tall_and_breaks_as_the_measures_offered_for_packing_say() {
    let listing = "fn lay(stone: Stone, mortar: Mortar, level: Level) -> Course {\n    \
                   let bed = mortar.spread(level); // and a comment long enough to run past the edge of any panel\n    \
                   bed.set(stone)\n}";
    for (name, metrics) in PANELS {
        let screen = Screen::new(1, vec![command(2, 0, listing), text(3, "After.")]);
        let layout = screen.layout_for(&metrics);
        let panel = layout
            .nodes
            .iter()
            .find(|node| node.id == NodeId(2))
            .expect("laid out");
        let lines = command_lines(listing, panel.rect.width, &metrics);
        assert_eq!(panel.text_lines, lines, "{name}");
        assert_eq!(
            panel.rect.height,
            command_block_height(lines.len(), &metrics),
            "{name}"
        );
        assert!(
            command_lines_within(panel.rect.height, &metrics) >= lines.len(),
            "{name}: a panel has room for the lines it holds"
        );
        assert!(
            command_lines_within(panel.rect.height - 1, &metrics) <= lines.len(),
            "{name}"
        );
    }
}

#[test]
fn small_print_is_as_tall_as_the_measure_offered_for_packing_says() {
    let line = "Saved from estuarypost.example.org/harbour/how-the-quay-was-rebuilt-and-what-it-cost-the-people-who-did-it";
    for (name, metrics) in PANELS {
        for reading in [false, true] {
            let mut screen = Screen::new(
                1,
                vec![Node::Quote {
                    id: NodeId(2),
                    depth: 0,
                    role: QuoteRole::Byline,
                    text: line.to_owned(),
                    fold: None,
                }],
            );
            screen.reading = reading;
            let layout = screen.layout_for(&metrics);
            let drawn = layout
                .nodes
                .iter()
                .find(|node| node.id == NodeId(2))
                .expect("laid out");
            assert_eq!(
                drawn.rect.height,
                byline_block_height(drawn.text_lines.len(), layout.prose_face, &metrics),
                "{name}, reading {reading}"
            );
        }
    }
}

/// A table of eight columns cannot be drawn as columns on a six inch panel,
/// and is stacked with each value beside its heading. One that is only the
/// row of headings has no values to stack, and was drawn as nothing at all:
/// a page whose only block it was came out with a node and no place for it.
#[test]
fn a_table_that_is_only_its_heading_row_and_too_wide_for_columns_is_still_drawn() {
    let cells: Vec<String> = [
        "Maker",
        "Model",
        "Intro year",
        "Screen size",
        "Lit",
        "Touch screen",
        "Radio",
        "Notes on the firmware",
    ]
    .iter()
    .map(|cell| (*cell).to_owned())
    .collect();
    for (name, metrics) in PANELS {
        let screen = Screen::new(
            1,
            vec![Node::Table {
                id: NodeId(2),
                rows: vec![TableRow {
                    header: true,
                    cells: cells.clone(),
                    spans: Vec::new(),
                }],
                weights: Vec::new(),
            }],
        );
        let layout = screen.layout_for(&metrics);
        // Stacked on a narrow panel and in columns on a wide one: either
        // way every word of every heading is on the page.
        let drawn: Vec<&str> = layout
            .nodes
            .iter()
            .filter(|node| node.kind == LayoutKind::TableHeaderCell)
            .flat_map(|node| node.text_lines.iter())
            .flat_map(|line| line.split_whitespace())
            .collect();
        for word in cells.iter().flat_map(|cell| cell.split_whitespace()) {
            assert!(
                drawn.contains(&word),
                "{name}: {word} is not on the page, which holds {drawn:?}"
            );
        }
        let issues = screen.validate(&metrics);
        assert!(issues.is_empty(), "{name}: {issues:?}");
    }
}

/// A note's number is drawn small, so what follows it has to start where
/// the small figures end. Placed by the width the number would have had at
/// the size of the text, every citation in a paragraph was followed by a gap
/// that read as two spaces.
#[test]
fn what_follows_a_raised_run_starts_where_the_small_figures_end() {
    let text = "The tide came in.[12] It went out again.";
    let raised = (17, 21);
    for (name, metrics) in PANELS {
        let screen = Screen::new(
            1,
            vec![Node::RichText {
                id: NodeId(2),
                text: text.to_owned(),
                spans: vec![RichTextSpan {
                    start: raised.0,
                    end: raised.1,
                    presentation: TextPresentation {
                        superscript: true,
                        ..TextPresentation::default()
                    },
                }],
                links: Vec::new(),
                presentation: ParagraphPresentation::default(),
                selection: None,
                formulae: Vec::new(),
            }],
        );
        let layout = screen.layout_for(&metrics);
        let runs: Vec<&LayoutNode> = layout
            .nodes
            .iter()
            .filter(|node| {
                matches!(node.kind, LayoutKind::RichText(_)) && !node.text_lines.is_empty()
            })
            .collect();
        let number = runs
            .iter()
            .position(|run| run.text_lines == ["[12]"])
            .unwrap_or_else(|| panic!("{name}: the number is a run of its own: {runs:?}"));
        let (small, full) = (
            measure_text_in("[12]", FontSize::Caption, layout.prose_face).0,
            measure_text_in("[12]", FontSize::Body, layout.prose_face).0,
        );
        assert!(small < full, "{name}");
        assert_eq!(runs[number].rect.width, small, "{name}");
        assert_eq!(
            runs[number + 1].rect.x,
            runs[number].rect.x + small,
            "{name}"
        );
    }
}
