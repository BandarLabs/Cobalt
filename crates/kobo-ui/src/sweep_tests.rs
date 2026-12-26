use super::*;

fn linear(channel: u8) -> f64 {
    let value = f64::from(channel) / 255.0;
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// The WCAG contrast ratio of a colour against ink.
fn against_ink([red, green, blue]: [u8; 3]) -> f64 {
    let lit = 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue);
    (lit + 0.05) / 0.05
}

fn paragraph(id: u32, context: u64, text: &str, spans: Vec<RichTextSpan>) -> Node {
    Node::RichText {
        id: NodeId(id),
        text: text.to_owned(),
        spans,
        links: Vec::new(),
        presentation: ParagraphPresentation::default(),
        selection: Some(TextSelection { context, offset: 0 }),
        formulae: Vec::new(),
    }
}

fn spans_of(screen: &Screen, index: usize) -> Vec<RichTextSpan> {
    match &screen.nodes[index] {
        Node::RichText { spans, .. } => spans.clone(),
        other => panic!("expected a paragraph, got {other:?}"),
    }
}

fn washed(start: usize, end: usize, tint: Option<Accent>) -> RichTextSpan {
    RichTextSpan {
        start,
        end,
        presentation: TextPresentation {
            highlighted: true,
            tint,
            ..TextPresentation::default()
        },
    }
}

fn paint(screen: &Screen, chrome: &Chrome) -> Surface {
    let metrics = CLARA_BW_METRICS;
    let mut surface = Surface::new(metrics.width as usize, metrics.height as usize);
    render_with(screen, &metrics, chrome, &mut surface, None);
    surface
}

fn count_colour(surface: &Surface, colour: [u8; 3]) -> usize {
    (0..surface.pixels.len())
        .filter(|index| surface.rgb_at(*index) == Some(colour))
        .count()
}

const LINE: &str = "Call me Ishmael. Some years ago, never mind how long precisely.";

#[test]
fn every_wash_carries_ink_better_than_the_tint_it_belongs_to() {
    for accent in Accent::ALL {
        let wash = accent.wash();
        let tint = accent.shades().tint;
        assert!(
            against_ink(wash) >= 10.0,
            "{} wash {wash:?} carries ink at only {:.1}:1",
            accent.name(),
            against_ink(wash)
        );
        assert!(
            luma(wash) > luma(tint),
            "{} wash is no lighter than its tint",
            accent.name()
        );
    }
}

#[test]
fn no_two_accents_share_a_wash() {
    for (index, one) in Accent::ALL.iter().enumerate() {
        for other in &Accent::ALL[index + 1..] {
            assert_ne!(
                one.wash(),
                other.wash(),
                "{} and {}",
                one.name(),
                other.name()
            );
        }
    }
}

#[test]
fn a_greyscale_panel_washes_every_highlight_in_the_grey_it_always_had() {
    let grey = Palette::new(Appearance::Grey, Some(Accent::Orange));
    let colour = Palette::new(Appearance::Colour, Some(Accent::Orange));
    for tint in Accent::ALL {
        assert_eq!(grey.highlight(Some(tint)), Paint::Grey(tone::SURFACE));
        assert_eq!(colour.highlight(Some(tint)), Paint::Colour(tint.wash()));
    }
    // A highlight that names no colour is grey everywhere, whatever the
    // screen's own accent is.
    assert_eq!(grey.highlight(None), Paint::Grey(tone::SURFACE));
    assert_eq!(colour.highlight(None), Paint::Grey(tone::SURFACE));
}

#[test]
fn a_coloured_highlight_is_drawn_in_its_wash_on_colour_and_in_grey_elsewhere() {
    let page = |tint| Screen::new(1, vec![paragraph(1, 3, LINE, vec![washed(8, 15, tint)])]);
    let colour = Chrome::measuring(false).with_appearance(Appearance::Colour);
    let grey = Chrome::measuring(false).with_appearance(Appearance::Grey);
    let tinted = paint(&page(Some(Accent::Amber)), &colour);
    assert!(
        count_colour(&tinted, Accent::Amber.wash()) > 0,
        "no wash drawn"
    );
    // On a greyscale panel the colour changes nothing at all.
    let on_grey = paint(&page(Some(Accent::Amber)), &grey);
    assert!(on_grey.chroma.is_none());
    assert_eq!(on_grey.pixels, paint(&page(None), &grey).pixels);
}

#[test]
fn a_dark_screen_turns_a_light_wash_into_a_deep_one_of_the_same_hue() {
    let page = Screen::new(
        1,
        vec![paragraph(
            1,
            3,
            LINE,
            vec![washed(8, 15, Some(Accent::Amber))],
        )],
    );
    let dark = paint(
        &page,
        &Chrome::measuring(false)
            .with_appearance(Appearance::Colour)
            .with_scheme(Scheme::Dark),
    );
    // Every channel moves by 255 minus the brightest and the dimmest: the
    // hue stays, the lightness swaps, and paper-coloured type reads on it.
    let wash = Accent::Amber.wash().map(i32::from);
    let by = 255 - wash.iter().max().unwrap() - wash.iter().min().unwrap();
    let deep = wash.map(|channel| u8::try_from(channel + by).expect("a channel"));
    assert_eq!(count_colour(&dark, Accent::Amber.wash()), 0);
    assert!(count_colour(&dark, deep) > 0, "no deep wash among {deep:?}");
}

#[test]
fn where_two_washes_overlap_the_later_one_gives_the_colour() {
    let spans = washed_spans(
        &[],
        LINE,
        &[
            Wash {
                start: 0,
                end: 10,
                tint: Some(Accent::Amber),
            },
            Wash {
                start: 5,
                end: 15,
                tint: Some(Accent::Blue),
            },
        ],
    );
    assert_eq!(
        spans,
        [
            washed(0, 5, Some(Accent::Amber)),
            washed(5, 15, Some(Accent::Blue))
        ]
    );
}

#[test]
fn a_wash_keeps_the_publishers_style_and_never_cuts_a_character() {
    let text = "Café au lait";
    let emphasis = TextPresentation {
        emphasis: true,
        ..TextPresentation::default()
    };
    let spans = washed_spans(
        &[RichTextSpan {
            start: 0,
            end: 5,
            presentation: emphasis,
        }],
        text,
        // Four is inside the é, which a stored offset from an edition with
        // different bytes can name.
        &[Wash {
            start: 4,
            end: 9,
            tint: None,
        }],
    );
    assert!(spans
        .iter()
        .all(|span| text.is_char_boundary(span.start) && text.is_char_boundary(span.end)));
    assert_eq!(spans[0].presentation, emphasis);
    assert!(spans[1].presentation.emphasis && spans[1].presentation.highlighted);
}

#[test]
fn a_sweep_washes_from_its_start_through_whole_paragraphs_to_its_end() {
    let screen = Screen::new(
        1,
        vec![
            paragraph(1, 3, "First paragraph here.", Vec::new()),
            paragraph(2, 4, "Second one, whole.", Vec::new()),
            paragraph(3, 5, "Third ends the run.", Vec::new()),
            paragraph(4, 6, "Fourth is untouched.", Vec::new()),
        ],
    )
    .with_sweep(Some(Accent::Green));
    let swept = screen.swept(TextSweep {
        start: TextSelection {
            context: 3,
            offset: 6,
        },
        end: TextSelection {
            context: 5,
            offset: 5,
        },
    });
    let tint = Some(Accent::Green);
    assert_eq!(spans_of(&swept, 0), [washed(6, 21, tint)]);
    assert_eq!(spans_of(&swept, 1), [washed(0, 18, tint)]);
    assert_eq!(spans_of(&swept, 2), [washed(0, 5, tint)]);
    assert!(spans_of(&swept, 3).is_empty());
}

#[test]
fn a_sweep_whose_words_are_not_on_the_screen_washes_nothing() {
    let screen = Screen::new(1, vec![paragraph(1, 3, LINE, Vec::new())]).with_sweep(None);
    let elsewhere = TextSweep {
        start: TextSelection {
            context: 9,
            offset: 0,
        },
        end: TextSelection {
            context: 9,
            offset: 4,
        },
    };
    assert_eq!(screen.clone().swept(elsewhere), screen);
}

#[test]
fn a_grey_highlight_on_a_dark_screen_is_a_mid_grey_and_not_one_lost_against_the_ground() {
    let page = Screen::new(1, vec![paragraph(1, 3, LINE, vec![washed(8, 15, None)])]);
    let light = paint(&page, &Chrome::measuring(false));
    let dark = paint(&page, &Chrome::measuring(false).with_scheme(Scheme::Dark));
    let shows = |surface: &Surface, grey: u8| surface.pixels.contains(&grey);
    // The light page keeps the surface grey it always drew.
    assert!(shows(&light, tone::SURFACE));
    // Reversed, that grey would sit a few steps off black. The dark page
    // shows the darker wash reversed instead, well clear of the ground and
    // well clear of the paper-coloured type on it.
    let mid = u8::MAX - scheme::REVERSED_WASH;
    assert!(!shows(&dark, u8::MAX - tone::SURFACE));
    assert!(shows(&dark, mid), "no wash of grey {mid}");
    assert!((48..=96).contains(&mid));
}

#[test]
fn a_popover_hung_from_words_on_two_lines_stands_clear_of_both() {
    let anchor = ActionId(77);
    let mut screen = Screen::new(
        1,
        vec![Node::RichText {
            id: NodeId(1),
            text: LINE.repeat(3),
            spans: Vec::new(),
            links: vec![TextLink {
                action: anchor,
                start: 8,
                end: LINE.len() + 20,
            }],
            presentation: ParagraphPresentation::default(),
            selection: Some(TextSelection {
                context: 3,
                offset: 0,
            }),
            formulae: Vec::new(),
        }],
    );
    screen.overlay = Some(Box::new(Overlay::popover(
        NodeId(9),
        anchor,
        vec![Node::Button {
            id: NodeId(10),
            label: "Highlight".into(),
            action: ActionId(78),
            state: ControlState::Enabled,
            emphasis: Emphasis::Normal,
        }],
    )));
    let layout = screen.layout_for(&CLARA_BW_METRICS);
    let words: Vec<Rect> = layout
        .nodes
        .iter()
        .filter(|node| node.kind.acts_on() == Some(anchor))
        .map(|node| node.rect)
        .collect();
    assert!(words.len() >= 2, "the words wrap onto a second line");
    let menu = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::Overlay)
        .expect("the popover is laid out")
        .rect;
    for word in words {
        assert!(
            menu.intersection(word).is_none(),
            "{menu:?} covers {word:?}"
        );
    }
}

/// A page an application set itself is type, and white paper is what somebody
/// reading at night turned the screen dark to be rid of. A photograph of the
/// same size has to stay the picture it is.
#[test]
fn a_page_of_type_turns_dark_and_a_photograph_does_not() {
    let metrics = CLARA_BW_METRICS;
    let (width, height) = (900_u32, 1100_u32);
    let paint = |handle, scheme| {
        let mut pictures = PictureCache::new(8 << 20);
        let paper = vec![tone::PAPER; (width * height) as usize];
        assert!(pictures.put(handle, width, height, paper));
        let screen = Screen::new(
            1,
            vec![Node::Picture {
                id: NodeId(1),
                handle,
                source: (width, height),
                max_height_tenths_mm: 2000,
                framed: false,
                bleed: false,
                links: Vec::new(),
            }],
        );
        let mut surface = Surface::new(metrics.width as usize, metrics.height as usize);
        render_all(
            &screen,
            &metrics,
            &Chrome::default().with_scheme(scheme),
            &pictures,
            &mut surface,
            None,
        );
        surface.pixels[surface.pixels.len() / 2 + metrics.width as usize / 2]
    };
    assert_eq!(
        paint(PictureHandle::typeset(1), Scheme::Light),
        tone::PAPER,
        "in the light a page of type is as it was drawn"
    );
    assert_eq!(paint(PictureHandle::typeset(1), Scheme::Dark), tone::INK);
    assert_eq!(paint(PictureHandle(1), Scheme::Dark), tone::PAPER);
    assert!(!PictureHandle(0x7fff_0001).is_typeset());
    assert!(!PictureHandle(u32::MAX).is_typeset());
}
