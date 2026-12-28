//! Exercise selection using the same word rectangles and fonts as Books.
use kobo_doc::{Block, Document};
use kobo_read::{action, Memory, Outcome, Reader};
use kobo_ui::{ActionId, Chrome, LayoutKind, TextScale, CLARA_BW_METRICS};

#[test]
fn selection_keeps_the_page_and_both_handles_accessible_at_each_reading_size() {
    let panel = CLARA_BW_METRICS;
    let _ = kobo_text::install(panel);
    let chrome = Chrome::with_back(true);
    for scale in TextScale::STEPS {
        let document = Document {
            blocks: vec![
                Block::Paragraph(
                    "Beyond the platform the river was still hidden by the mist. ".repeat(100)
                );
                10
            ],
            ..Document::default()
        };
        let mut reader = Reader::open_incremental(
            document,
            Memory {
                scale,
                ..Memory::default()
            },
            &panel,
            std::collections::BTreeMap::new(),
        );
        reader.offer_sweeps(true);
        assert!(reader.layout_pending());
        let page = |reader: &Reader| {
            let mut screen = reader.screen("The Towpath");
            screen.top_bar = None;
            let issues = screen.validate(&panel);
            assert!(issues.is_empty(), "{scale:?}: {issues:?}");
            screen.layout_with(&panel, &chrome)
        };
        let before = page(&reader);
        let count = before.text_hits.len();
        let line_starts = |layout: &kobo_ui::Layout| {
            layout
                .text_hits
                .iter()
                .map(|(rect, hit)| (rect.y, *hit))
                .collect::<Vec<_>>()
        };
        for (start, end) in [
            (0, 0),
            (count / 2, count / 2),
            (count - 1, count - 1),
            (1, count - 2),
        ] {
            if start == end {
                assert_eq!(
                    reader.select_word(before.text_hits[start].1, &panel),
                    Outcome::Repaint
                );
            } else {
                assert_eq!(
                    reader.sweep(before.sweep_between(start, end).unwrap(), &panel),
                    Outcome::Save
                );
            }
            let selected = page(&reader);
            assert_eq!(line_starts(&selected), line_starts(&before), "{scale:?}");
            let handles = selected.selection_handles.unwrap();
            assert_eq!((handles.first, handles.last), (start, end));
            let first = selected.text_hits[start].0;
            let last = selected.text_hits[end].0;
            for (x, y) in [
                (first.x, first.y),
                (last.x + last.width, last.y + last.height),
            ] {
                assert!(
                    selected.selection_handle(x, y).is_some(),
                    "{scale:?}, {start}..{end}, ({x},{y})"
                );
            }
            assert!(selected
                .nodes
                .iter()
                .any(|node| node.kind == LayoutKind::Overlay));
            assert!(selected
                .rect_of_action(kobo_sdk::action_id(action::WORD_NOTE))
                .is_some());
            assert_eq!(reader.act_on(ActionId::BACK, &panel), Outcome::Repaint);
        }
        assert!(reader.layout_pending(), "marking paginated the book");
        let id = reader.annotations()[0].id;
        reader.remove_annotation(id, &panel).unwrap();
        assert!(reader.layout_pending(), "erasing paginated the book");
        assert_eq!(page(&reader).text_hits, before.text_hits);
    }
}
