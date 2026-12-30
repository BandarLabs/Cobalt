//! Compare the ink, since the run rectangles line up even when the typefaces
//! place their baselines at different distances from the top of a line.
use kobo_read::{Memory, Reader};
use kobo_ui::{render_with, Chrome, LayoutKind, Surface, TextScale, CLARA_BW_METRICS};

#[test]
fn inline_code_stands_on_the_same_baseline_as_prose() {
    let panel = CLARA_BW_METRICS;
    let _ = kobo_text::install(panel);
    let document = kobo_doc::markdown::parse("# Field notes\n\nH `H` H");
    let mut widths = Vec::new();
    for scale in TextScale::STEPS {
        let reader = Reader::open(
            document.clone(),
            Memory {
                scale,
                ..Memory::default()
            },
            &panel,
        );
        let page = reader.screen("Notes");
        let chrome = Chrome::with_back(true);
        let mut surface = Surface::new(
            panel.width.try_into().unwrap(),
            panel.height.try_into().unwrap(),
        );
        render_with(&page, &panel, &chrome, &mut surface, None);
        let mut bottoms = Vec::new();
        for node in page.layout_with(&panel, &chrome).nodes {
            if !matches!(node.kind, LayoutKind::RichText(_))
                || !node.text_lines.iter().any(|s| s.contains('H'))
            {
                continue;
            }
            let r = node.rect;
            if matches!(node.kind, LayoutKind::RichText(style) if style.code) {
                widths.push(r.width);
            }
            let bottom = (r.y..r.y + r.height)
                .rev()
                .find(|&y| {
                    (r.x..r.x + r.width).any(|x| {
                        surface.pixels[usize::try_from(y * panel.width + x).unwrap()] < 128
                    })
                })
                .expect("the capital H has ink");
            bottoms.push(bottom);
        }
        assert_eq!(bottoms.len(), 3);
        assert!(
            bottoms
                .windows(2)
                .all(|pair| pair[0].abs_diff(pair[1]) <= 1),
            "at {}% the bases of H are at {bottoms:?}",
            scale.percent()
        );
    }
    assert_eq!(widths.len(), TextScale::STEPS.len());
    assert!(
        widths.windows(2).all(|pair| pair[0] < pair[1]),
        "{widths:?}"
    );
}

#[test]
fn checked_and_open_tasks_have_the_same_text_inset() {
    let panel = CLARA_BW_METRICS;
    let _ = kobo_text::install(panel);
    let doc = kobo_doc::markdown::parse("- [x] Check the lamp\n- [ ] Check the wick");
    let reader = Reader::open(doc, Memory::default(), &panel);
    let layout = reader.screen("Tasks").layout_for(&panel);
    let markers: Vec<_> = layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::RichText(style) if style.task.is_some()))
        .map(|node| node.rect)
        .collect();
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0].width, markers[1].width);
    assert!(markers[0].width > markers[0].height / 2);
}

#[test]
fn fenced_code_wraps_and_grows_with_the_reader_size() {
    let panel = CLARA_BW_METRICS;
    let _ = kobo_text::install(panel);
    let mut heights = Vec::new();
    let source = format!("```python\n{}\n```", "test = 42  ".repeat(6));
    for scale in TextScale::STEPS {
        let reader = Reader::open(
            kobo_doc::markdown::parse(&source),
            Memory {
                scale,
                ..Memory::default()
            },
            &panel,
        );
        let page = reader.screen("Code");
        let layout = page.layout_for(&panel);
        let code = layout
            .nodes
            .iter()
            .find(|node| matches!(node.kind, LayoutKind::Quote(_, _)))
            .unwrap();
        let metrics = kobo_ui::DisplayMetrics {
            text_scale: scale,
            ..panel
        };
        let lines = kobo_ui::command_lines(
            "test = 42  ".repeat(6).trim_end(),
            code.rect.width,
            &metrics,
        );
        assert_eq!(
            code.rect.height,
            kobo_ui::command_block_height(lines.len(), &metrics)
        );
        heights.push(code.rect.height);
    }
    assert!(
        heights.windows(2).all(|pair| pair[0] < pair[1]),
        "{heights:?}"
    );
}
