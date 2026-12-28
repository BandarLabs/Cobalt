//! Shared-column table paint, independent of HTML tag rewriting.
use kobo_web_document::{
    basic_page::paint_basic_page,
    box_tree::BoxTree,
    css_text_page::FontProvider,
    display_list::{Command, Rgb},
    inline_lines::GlyphBitmap,
    Limits, SupplyBudget,
};

struct Face;
impl FontProvider for Face {
    fn has_glyph(&self, c: char, _: bool) -> Option<bool> {
        Some(c.is_ascii())
    }
    fn advance(&self, _: char, s: u32, _: bool) -> Option<u32> {
        Some(s / 2)
    }
    fn line_height(&self, s: u32, _: bool) -> Option<u32> {
        Some(s + 4)
    }
    fn baseline_offset(&self, s: u32, _: bool) -> Option<i32> {
        i32::try_from(s).ok()
    }
    fn raster(&self, c: char, s: u32, _: bool) -> Option<GlyphBitmap> {
        c.is_ascii().then(|| GlyphBitmap {
            left: 0,
            top: -i32::try_from(s).unwrap(),
            width: s / 2,
            height: s,
            coverage: vec![255; (s * s / 2) as usize],
        })
    }
}

#[test]
fn columns_align_across_rows() {
    let html = br"<!doctype html><style>body{margin:0}.grid{display:table;width:200px}.row{display:table-row}.cell{display:table-cell;background:#123456}</style><table class=grid><tr class=row><td class=cell>A</td><td class=cell>BBBB</td></tr><tr class=row><td class=cell>AAAAAA</td><td class=cell>B</td></tr></table>";
    let mut style = kobo_web_document::parse_style_tree_with_inline_sheets_and_selectors(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
    );
    for node in &mut style.nodes {
        use kobo_web_document::computed_style::Display;
        node.style.display = match node.tag.as_str() {
            "table" => Display::Table,
            "tbody" => Display::TableRowGroup,
            "tr" => Display::TableRow,
            "td" => Display::TableCell,
            _ => node.style.display,
        };
    }
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    let fills: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 4);
    assert_eq!(fills[0].x, fills[2].x);
    assert_eq!(fills[1].x, fills[3].x);
    assert_eq!(fills[0].width, fills[2].width);
    assert_eq!(fills[1].width, fills[3].width);
    assert!(fills[1].x > fills[0].x);
    assert!(fills[2].y > fills[0].y);
}

#[test]
fn unsupported_cell_span_uses_counted_content_preserving_fallback() {
    let html=br"<!doctype html><style>table{display:table}tbody{display:table-row-group}tr{display:table-row}td{display:table-cell;background:#123456}</style><table><tr><td rowspan=2>A</td></tr><tr></tr></table>";
    let mut style = kobo_web_document::parse_style_tree_with_inline_sheets_and_selectors(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
    );
    for node in &mut style.nodes {
        use kobo_web_document::computed_style::Display;
        node.style.display = match node.tag.as_str() {
            "table" => Display::Table,
            "tbody" => Display::TableRowGroup,
            "tr" => Display::TableRow,
            "td" => Display::TableCell,
            _ => node.style.display,
        };
    }
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert_eq!(stats.approximations.get("table-span-not-wired"), Some(&1));
    assert_eq!(stats.approximations.get("table-stacked-fallback"), Some(&1));
    assert_eq!(stats.text_blocks_painted, 1);
    assert!(commands.iter().any(|command| matches!(
        command,
        Command::Fill {
            color: Rgb(0x12, 0x34, 0x56),
            ..
        }
    )));
}

#[test]
fn direct_cells_receive_an_anonymous_row() {
    use kobo_web_document::computed_style::Display;
    let html = br"<!doctype html><grid><cell>A</cell> <cell>B</cell></grid>";
    let mut style = kobo_web_document::parse_style_tree_with_inline_sheets_and_selectors(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
    );
    for node in &mut style.nodes {
        node.style.display = match node.tag.as_str() {
            "grid" => Display::Table,
            "cell" => Display::TableCell,
            _ => node.style.display,
        };
    }
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert_eq!(stats.text_blocks_painted, 2);
    assert!(!commands.is_empty());
}

#[test]
fn cell_backgrounds_fill_the_shared_row_height_and_padding_is_reserved() {
    use kobo_web_document::computed_style::Display;
    let html = br"<!doctype html><style>body{margin:0}td{padding:4px;background:#123456}</style><table><tr><td>A</td><td>A much longer cell that wraps</td></tr></table>";
    let mut style = kobo_web_document::parse_style_tree_with_inline_sheets_and_selectors(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
    );
    for node in &mut style.nodes {
        node.style.display = match node.tag.as_str() {
            "table" => Display::Table,
            "tbody" => Display::TableRowGroup,
            "tr" => Display::TableRow,
            "td" => Display::TableCell,
            _ => node.style.display,
        };
    }
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 110, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].y, cells[1].y);
    assert_eq!(cells[0].height, cells[1].height);
    assert!(cells[0].height > 28, "second cell must wrap");
}

#[test]
fn page_intake_retains_native_tables_and_stacks_unsupported_spans() {
    use kobo_web_document::basic_page::normalize_for_basic_full;
    let ((bytes, _), _, _) = normalize_for_basic_full(
        br"<!doctype html><table><tr><td rowspan=2>A</td></tr><tr></tr></table><p>After</p>",
        800,
    );
    assert!(String::from_utf8_lossy(&bytes).contains("<table>"));
    let style = kobo_web_document::parse_basic_style_tree(
        &bytes,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert_eq!(stats.approximations.get("table-stacked-fallback"), Some(&1));
    assert_eq!(stats.text_blocks_painted, 2);
    assert!(!commands.is_empty());
}

#[test]
fn native_page_table_has_shared_columns_without_model_overrides() {
    let ((bytes, _), _, _) = kobo_web_document::basic_page::normalize_for_basic_full(
        br"<!doctype html><style>body{margin:0}table{width:200px}td{padding:3px;background:#123456}</style><table><tr><td>A</td><td>BBBBB</td></tr><tr><td>AAAAAA</td><td>B</td></tr></table><p>After</p>",
        800,
    );
    let style = kobo_web_document::parse_basic_style_tree(
        &bytes,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let fills: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 4);
    assert_eq!(fills[0].x, fills[2].x);
    assert_eq!(fills[1].x, fills[3].x);
    assert_eq!(fills[0].width, fills[2].width);
    assert_eq!(stats.text_blocks_painted, 5);
}

#[test]
fn page_table_ua_defaults_do_not_override_authored_display_none() {
    let style = kobo_web_document::parse_basic_style_tree(
        br#"<!doctype html><table style="display:none"><tr><td>Hidden</td></tr></table><p>After</p>"#,
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let boxes = BoxTree::from_style(&style);
    assert!(!boxes
        .boxes
        .iter()
        .any(|node| node.text.as_deref() == Some("Hidden")));
    let (_, stats, _) = paint_basic_page(&boxes, 300, 500, &Face).unwrap();
    assert_eq!(stats.text_blocks_painted, 1);
}

#[test]
fn block_cell_keeps_native_columns_without_losing_text() {
    let html = br"<!doctype html><table><caption>Caption</caption><tr><td><p>Block cell</p></td><td>Peer</td></tr></table><p>After</p>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (_, stats, _) = paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    assert_eq!(stats.text_blocks_painted, 4);
}

#[test]
fn separated_solid_cell_borders_use_the_shared_row_border_box() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}td{padding:4px;border:2px solid #456789;background:#123456}</style><table><tr><td>A</td><td>Longer content wraps over several lines</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 160, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let edges: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x45, 0x67, 0x89),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(edges.len(), 8);
    assert_eq!(edges[0].height, 2);
    assert_eq!(edges[1].width, 2);
    assert_eq!(edges[1].height, edges[5].height);
    assert!(edges[1].height > 28);
}

#[test]
fn native_outer_table_border_surrounds_grid_without_stacking() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:180px;border:3px solid #456789;background:#eeeeee}td{padding:4px}</style><table><tr><td>A</td><td>B</td></tr><tr><td>C</td><td>D</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let edges: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x45, 0x67, 0x89),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(edges.len(), 4);
    assert_eq!(edges[0].width, 180);
    assert_eq!(edges[0].height, 3);
    assert_eq!(edges[1].x, edges[0].x + 177);
    assert!(edges[1].height > 60);
    assert_eq!(stats.text_blocks_painted, 4);
}

#[test]
fn short_rows_leave_empty_slots_without_stacking_or_shifting_columns() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:220px}td{padding:4px;background:#123456}</style><table><tr><td>Short row</td></tr><tr><td>A</td><td>B</td><td>C</td></tr><tr><td>D</td><td>E</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 6);
    assert_eq!(cells[0].x, cells[1].x);
    assert_eq!(cells[1].x, cells[4].x);
    assert_eq!(cells[2].x, cells[5].x);
    assert_eq!(cells[1].width, cells[4].width);
    assert!(cells[3].x > cells[2].x);
    assert_eq!(stats.text_blocks_painted, 6);
}

#[test]
fn stacked_table_fallback_backgrounds_stay_inside_outer_border() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:180px;border:3px solid #456789}td{padding:4px;border:2px solid #666666;background:#123456}</style><table><tr><td rowspan=2>A</td></tr><tr><td>B</td><td>C</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert_eq!(stats.approximations.get("table-stacked-fallback"), Some(&1));
    let fills: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill { rect, color, .. } => Some((rect, color)),
            _ => None,
        })
        .collect();
    let outer = fills
        .iter()
        .find(|(_, c)| **c == Rgb(0x45, 0x67, 0x89))
        .unwrap()
        .0;
    assert_eq!(outer.width, 180);
    for (rect, color) in fills {
        if *color == Rgb(0x12, 0x34, 0x56) {
            assert!(rect.x >= outer.x + 3);
            assert!(rect.x + i32::try_from(rect.width).unwrap() <= outer.x + 177);
        }
    }
    assert_eq!(stats.text_blocks_painted, 3);
}

#[test]
fn colspan_cell_covers_shared_columns_and_internal_gap() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:220px}td{padding:4px;background:#123456}</style><table><tr><td colspan=2>Spanning heading</td></tr><tr><td>A</td><td>B</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 3);
    assert_eq!(cells[0].x, cells[1].x);
    assert_eq!(cells[0].width, cells[1].width + 2 + cells[2].width);
    assert_eq!(stats.text_blocks_painted, 3);
}

#[test]
fn caption_paints_before_native_grid_without_forcing_a_stack() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:220px}td{padding:4px;background:#123456}</style><table><caption>Table caption</caption><tr><td>A</td><td>B</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    assert_eq!(stats.text_blocks_painted, 3);
    let caption_bottom = commands
        .iter()
        .find_map(|command| match command {
            Command::GlyphRun { bounds, .. } => {
                Some(bounds.y + i32::try_from(bounds.height).unwrap())
            }
            _ => None,
        })
        .unwrap();
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].y, cells[1].y);
    assert!(cells[0].y >= caption_bottom);
}

#[test]
fn row_height_is_a_minimum_shared_by_cells_and_following_rows() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}tr{height:80px}td{padding:4px;background:#123456}</style><table><tr><td>A</td><td>B</td></tr><tr><td>C</td><td>D</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 4);
    assert_eq!(cells[0].height, 80);
    assert_eq!(cells[0].height, cells[1].height);
    assert_eq!(cells[2].y, cells[0].y + 82);
    assert_eq!(cells[2].height, 80);
}

#[test]
fn cell_content_can_grow_beyond_a_declared_short_row_height() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}tr{height:10px}td{height:60px;padding:4px;background:#123456}</style><table><tr><td>A</td><td>Long content wraps across many lines in this narrow table</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 120, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].height, cells[1].height);
    assert!(cells[0].height > 60);
}

#[test]
fn row_group_background_spans_rows_and_internal_spacing_below_row_colors() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:220px}tbody{background:#123456}tr{height:40px}.override{background:#456789}</style><table><tbody><tr><td>A</td><td>B</td></tr><tr class=override><td>C</td><td>D</td></tr></tbody><tbody><tr><td>E</td><td>F</td></tr></tbody></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let groups: Vec<_> = commands
        .iter()
        .enumerate()
        .filter_map(|(index, command)| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some((index, rect)),
            _ => None,
        })
        .collect();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].1.height, 82);
    assert_eq!(groups[1].1.y, groups[0].1.y + 84);
    assert_eq!(groups[1].1.height, 40);
    assert_eq!(groups[0].1.width, 216);
    let (row_index, row) = commands
        .iter()
        .enumerate()
        .find_map(|(i, c)| match c {
            Command::Fill {
                rect,
                color: Rgb(0x45, 0x67, 0x89),
                ..
            } => Some((i, rect)),
            _ => None,
        })
        .unwrap();
    assert!(groups[0].0 < row_index);
    assert_eq!(row.y, groups[0].1.y + 42);
    assert_eq!(stats.text_blocks_painted, 6);
}

#[test]
fn separated_row_group_borders_do_not_force_a_stacked_table() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>tbody{border:2px solid #123456}</style><table><tbody><tr><td>A</td><td>B</td></tr></tbody></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    assert!(!commands
        .iter()
        .any(|cmd| matches!(cmd, Command::Fill {color, ..} if (color.0, color.1, color.2) == (0x12,0x34,0x56))));
    assert_eq!(stats.text_blocks_painted, 2);
}

#[test]
fn undecorated_block_wrappers_in_cells_keep_native_columns() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:220px}td{padding:4px;background:#123456}</style><table><tr><td><div><div>Wrapped text</div></div></td><td>Peer</td></tr><tr><td>A</td><td>B</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 4);
    assert_eq!(cells[0].x, cells[2].x);
    assert_eq!(cells[1].x, cells[3].x);
    assert_eq!(stats.text_blocks_painted, 4);
}

#[test]
fn non_neutral_cell_wrappers_keep_native_columns_without_losing_text() {
    for declaration in [
        "padding:2px",
        "margin:2px",
        "background:#eeeeee",
        "width:100px",
        "font-family:monospace",
        "line-height:30px",
        "font-size:24px",
        "outline:2px solid black",
    ] {
        let html = format!("<!doctype html><table><tr><td><div style='{declaration}'>Wrapped text</div></td><td>Peer</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (_, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
        assert!(
            !stats.approximations.contains_key("table-stacked-fallback"),
            "{declaration}"
        );
        assert_eq!(stats.text_blocks_painted, 2, "{declaration}");
    }
}

#[test]
fn formatted_neutral_cell_wrappers_keep_native_columns() {
    let style = kobo_web_document::parse_basic_style_tree(
        b"<!doctype html><style>body{margin:0}td{padding:4px;background:#123456}</style><table><tr><td>\n  <div>\n    <div>Wrapped text</div>\n  </div>\n</td><td>Peer</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].y, cells[1].y);
    assert_eq!(stats.text_blocks_painted, 2);
}

#[test]
fn visible_text_beside_cell_block_keeps_native_columns() {
    for prefix in ["&nbsp;", "Visible"] {
        let html = format!("<!doctype html><table><tr><td>{prefix}<div>Wrapped text</div></td><td>Peer</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (_, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
        assert!(
            !stats.approximations.contains_key("table-stacked-fallback"),
            "{prefix}"
        );
        assert_eq!(stats.text_blocks_painted, 3, "{prefix}");
    }
}

#[test]
fn padded_solid_caption_keeps_grid_and_its_own_border_box_above_table() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:220px}caption{padding:6px;border:2px solid #456789;background:#dddddd}td{padding:4px;background:#123456}</style><table><caption>Caption text</caption><tr><td>A</td><td>B</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let caption = commands
        .iter()
        .find_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0xdd, 0xdd, 0xdd),
                ..
            } => Some(rect),
            _ => None,
        })
        .unwrap();
    assert_eq!(caption.width, 220);
    assert_eq!(caption.height, 36);
    let edges: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x45, 0x67, 0x89),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(edges.len(), 4);
    assert_eq!(edges[0].y, caption.y);
    assert_eq!(edges[0].width, 220);
    assert_eq!(edges[1].height, 36);
    let cell = commands
        .iter()
        .find_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .unwrap();
    assert_eq!(cell.y, caption.y + 38);
    assert_eq!(stats.text_blocks_painted, 3);
}

#[test]
fn fixed_caption_edges_paint_above_the_grid() {
    let style=kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>caption{width:100px;height:60px;border:2px solid;background:#abcdef}</style><table><caption>Caption</caption><tr><td>A</td><td>B</td></tr></table>",
        &[],&Limits::DEFAULT,None,SupplyBudget::CANONICAL,None);
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    assert_eq!(stats.text_blocks_painted, 3);
    assert!(commands.iter().any(
        |command| matches!(command,Command::Fill{rect,..} if rect.width==104 && rect.height==64)
    ));
}

#[test]
fn unsupported_caption_edges_keep_counted_fallback() {
    for declaration in ["border:2px dashed black", "width:50%", "height:50%"] {
        let html = format!("<!doctype html><table><caption style='{declaration}'>Caption</caption><tr><td>A</td><td>B</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (_, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 300, 500, &Face).unwrap();
        assert_eq!(
            stats.approximations.get("table-stacked-fallback"),
            Some(&1),
            "{declaration}"
        );
        assert_eq!(stats.text_blocks_painted, 3, "{declaration}");
    }
}

#[test]
fn declared_cell_content_width_reserves_padding_and_border_edges() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}td{width:100px;padding:10px;border:2px solid #456789;background:#123456}</style><table><tr><td>A</td><td>B</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].width, 124);
    assert_eq!(cells[1].x, cells[0].x + 126);
}

#[test]
fn declared_border_box_cell_width_already_includes_edges() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}td{box-sizing:border-box;width:100px;padding:10px;border:2px solid #456789;background:#123456}</style><table><tr><td>A</td><td>B</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].width, 100);
    assert_eq!(cells[1].x, cells[0].x + 102);
}

#[test]
fn table_outer_padding_reserves_space_inside_border_without_stacking() {
    let style = kobo_web_document::parse_basic_style_tree(
        br"<!doctype html><style>body{margin:0}table{width:220px;padding:8px;border:3px solid #456789;background:#dddddd}td{padding:4px;background:#123456}</style><table><tr><td>A</td><td>B</td></tr></table>",
        &[], &Limits::DEFAULT, None, SupplyBudget::CANONICAL, None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-stacked-fallback"));
    let outer = commands
        .iter()
        .find_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0xdd, 0xdd, 0xdd),
                ..
            } => Some(rect),
            _ => None,
        })
        .unwrap();
    assert_eq!(outer.width, 220);
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].x, outer.x + 13);
    assert_eq!(cells[0].y, outer.y + 13);
    assert_eq!(
        cells[1].x + i32::try_from(cells[1].width).unwrap(),
        outer.x + 207
    );
    assert_eq!(
        cells[0].y + i32::try_from(cells[0].height).unwrap() + 13,
        outer.y + i32::try_from(outer.height).unwrap()
    );
}

#[test]
fn declared_cell_content_height_reserves_vertical_edges() {
    for (sizing, expected) in [("content-box", 84), ("border-box", 60)] {
        let html = format!("<!doctype html><style>body{{margin:0}}td{{box-sizing:{sizing};height:60px;padding:10px;border:2px solid #456789;background:#123456}}</style><table><tr><td>A</td><td>B</td></tr><tr><td>C</td><td>D</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (commands, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
        assert!(stats.skips.is_empty(), "{:?}", stats.skips);
        assert!(!stats.approximations.contains_key("table-stacked-fallback"));
        let cells: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                Command::Fill {
                    rect,
                    color: Rgb(0x12, 0x34, 0x56),
                    ..
                } => Some(rect),
                _ => None,
            })
            .collect();
        assert_eq!(cells.len(), 4);
        assert_eq!(cells[0].height, expected, "{sizing}");
        assert_eq!(
            cells[2].y,
            cells[0].y + i32::try_from(expected).unwrap() + 2,
            "{sizing}"
        );
    }
}

#[test]
fn cell_pixel_min_width_constrains_auto_columns_with_box_sizing() {
    for (sizing, expected) in [("content-box", 124), ("border-box", 100)] {
        let html = format!("<!doctype html><style>body{{margin:0}}td{{box-sizing:{sizing};min-width:100px;padding:10px;border:2px solid #456789;background:#123456}}</style><table><tr><td>A</td><td>B</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (commands, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
        assert!(stats.skips.is_empty(), "{:?}", stats.skips);
        assert!(!stats.approximations.contains_key("table-stacked-fallback"));
        let cells: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                Command::Fill {
                    rect,
                    color: Rgb(0x12, 0x34, 0x56),
                    ..
                } => Some(rect),
                _ => None,
            })
            .collect();
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].width, expected, "{sizing}");
    }
}

#[test]
fn cell_pixel_min_height_constrains_shared_rows_with_box_sizing() {
    for (sizing, expected) in [("content-box", 84), ("border-box", 60)] {
        let html = format!("<!doctype html><style>body{{margin:0}}td{{box-sizing:{sizing};min-height:60px;padding:10px;border:2px solid #456789;background:#123456}}</style><table><tr><td>A</td><td>B</td></tr><tr><td>C</td><td>D</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (commands, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
        assert!(stats.skips.is_empty(), "{:?}", stats.skips);
        assert!(!stats.approximations.contains_key("table-stacked-fallback"));
        let cells: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                Command::Fill {
                    rect,
                    color: Rgb(0x12, 0x34, 0x56),
                    ..
                } => Some(rect),
                _ => None,
            })
            .collect();
        assert_eq!(cells.len(), 4);
        assert_eq!(cells[0].height, expected, "{sizing}");
        assert_eq!(
            cells[2].y,
            cells[0].y + i32::try_from(expected).unwrap() + 2,
            "{sizing}"
        );
        assert_eq!(stats.approximations.get("table-cell-min-height"), Some(&4));
    }
}

/// The shape of a link-aggregator front page: an outer layout table whose cell holds a story table,
/// whose rows put a rank, a centered vote link wrapping an empty block, and a title side by side.
#[test]
fn story_table_nested_in_a_layout_table_keeps_rank_vote_and_title_on_one_row() {
    let html = br"<!doctype html><style>body{margin:0}.t{background:#123456}</style><center><table width=85%><tr><td><table><tr><td class=t align=right valign=top>1.</td><td valign=top><center><a href=x><div style='width:10px;height:10px'></div></a></center></td><td>Story title</td></tr><tr><td class=t align=right>2.</td><td><center><a href=y><div style='width:10px;height:10px'></div></a></center></td><td>Next title</td></tr></table></td></tr></table>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 600, 500, &Face).unwrap();
    // A block inside an inline link is a separate known limit: the empty vote box is counted and
    // skipped, exactly as before. Nothing else may be skipped.
    assert!(
        stats.skips.keys().all(|k| *k == "other-kind"),
        "{:?}",
        stats.skips
    );
    assert!(
        !stats.approximations.contains_key("table-stacked-fallback"),
        "{:?}",
        stats.approximations
    );
    let ranks: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(ranks.len(), 2);
    // Two compact rows, not one tall stack: the second rank sits one row below the first.
    assert!(ranks[1].y > ranks[0].y);
    assert!(ranks[1].y - ranks[0].y < 40, "{ranks:?}");
    // The story rows stay inside the outer table's 85% width.
    assert!(ranks[0].x + i32::try_from(ranks[0].width).unwrap() < 600);
}

fn normalized_fills_and_glyphs(
    html: &[u8],
    width: u32,
) -> (Vec<kobo_web_document::display_list::Rect>, Vec<i32>) {
    let ((bytes, _), _, _) = kobo_web_document::basic_page::normalize_for_basic_full(html, 800);
    let style = kobo_web_document::parse_basic_style_tree(
        &bytes,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, _, _) =
        paint_basic_page(&BoxTree::from_style(&style), width, 500, &Face).unwrap();
    let fills = commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(*rect),
            _ => None,
        })
        .collect();
    let glyphs = commands
        .iter()
        .filter_map(|c| match c {
            Command::GlyphRun { layout, .. } => Some(layout.x),
            _ => None,
        })
        .collect();
    (fills, glyphs)
}

#[test]
fn legacy_table_width_attribute_sets_the_table_width() {
    let css = "<style>body{margin:0}table{background:#123456}</style>";
    let (wide, _) = normalized_fills_and_glyphs(
        format!("{css}<table width=\"50%\"><tr><td>x</td></tr></table>").as_bytes(),
        400,
    );
    let (px, _) = normalized_fills_and_glyphs(
        format!("{css}<table width=\"120\"><tr><td>x</td></tr></table>").as_bytes(),
        400,
    );
    let (plain, _) = normalized_fills_and_glyphs(
        format!("{css}<table><tr><td>x</td></tr></table>").as_bytes(),
        400,
    );
    let (full, _) = normalized_fills_and_glyphs(
        format!("{css}<table width=\"100%\"><tr><td>x</td></tr></table>").as_bytes(),
        400,
    );
    assert!(
        full[0].width > 100 && wide[0].width * 2 == full[0].width,
        "{wide:?} {full:?}"
    );
    assert_eq!(px[0].width, 120);
    assert!(plain[0].width < 40, "{plain:?}");
}

#[test]
fn legacy_cell_align_attribute_aligns_text_and_stylesheet_text_align_applies() {
    let css = "<style>body{margin:0}table{width:200px}td.r{text-align:right}</style>";
    let (_, left) = normalized_fills_and_glyphs(
        format!("{css}<table><tr><td>ab</td></tr></table>").as_bytes(),
        400,
    );
    let (_, attr) = normalized_fills_and_glyphs(
        format!("{css}<table><tr><td align=\"right\">ab</td></tr></table>").as_bytes(),
        400,
    );
    let (_, sheet) = normalized_fills_and_glyphs(
        format!("{css}<table><tr><td class=r>ab</td></tr></table>").as_bytes(),
        400,
    );
    assert!(attr[0] > left[0] + 100, "{left:?} {attr:?}");
    assert_eq!(attr[0], sheet[0]);
}

#[test]
fn block_cell_background_spans_the_whole_row() {
    let html = b"<style>body{margin:0}.b{background:#123456}</style><table><tr><td class=b><div style=\"padding:1px\">one</div></td><td><div>a</div><div>b</div><div>c</div></td></tr></table>";
    let (fills, _) = normalized_fills_and_glyphs(html, 400);
    // The one-line cell shares a row with a three-line neighbour (60px or more of text).
    assert!(
        fills.iter().map(|r| r.height).max().unwrap() >= 60,
        "{fills:?}"
    );
}

#[test]
fn legacy_table_width_survives_unrelated_inline_style_but_explicit_width_wins() {
    let css = "<style>body{margin:0}table{background:#123456}</style>";
    let (hint, _) = normalized_fills_and_glyphs(
        format!("{css}<table width='100%' style='padding:2px'><tr><td>x</td></tr></table>")
            .as_bytes(),
        400,
    );
    let (explicit, _) = normalized_fills_and_glyphs(
        format!(
            "{css}<table width='100%' style='width:120px;padding:2px'><tr><td>x</td></tr></table>"
        )
        .as_bytes(),
        400,
    );
    assert!(hint[0].width > 350, "{hint:?}");
    assert!(explicit[0].width < 150, "{explicit:?}");
}

#[test]
fn legacy_table_width_loses_to_author_mobile_rule() {
    let html = b"<style>body{margin:0}table{background:#123456}#main{width:100%}</style><table id='main' width='85%'><tr><td>x</td></tr></table>";
    let (fills, _) = normalized_fills_and_glyphs(html, 400);
    assert_eq!(fills[0].width, 400, "{fills:?}");
}

#[test]
fn table_inline_cells_align_top_middle_bottom_inside_row_height() {
    let html=br"<style>body{margin:0}td{height:100px;padding:4px;background:#123456} .t{vertical-align:top}.m{vertical-align:middle}.b{vertical-align:bottom}</style><table><tr><td class=t>A</td><td class=m>B</td><td class=b>C</td></tr></table>";
    let ((bytes, _), _, _) = kobo_web_document::basic_page::normalize_for_basic_full(html, 800);
    let style = kobo_web_document::parse_basic_style_tree(
        &bytes,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(
        !stats.approximations.contains_key("table-cell-top-align"),
        "{:?}",
        stats.approximations
    );
    let ys: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::GlyphRun { layout, .. } => Some(layout.y),
            _ => None,
        })
        .collect();
    assert_eq!(ys.len(), 3);
    assert_eq!(ys[1] - ys[0], 40, "{ys:?}");
    assert_eq!(ys[2] - ys[0], 80, "{ys:?}");
    let fills: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 3);
    assert!(fills.iter().all(|r| r.y == fills[0].y && r.height == 108));
}

#[test]
fn baseline_table_cells_keep_honest_alignment_fallback() {
    let html=br"<table><tr><td><div style='position:relative;padding:2px'>A</div></td><td>C</td></tr></table>";
    let ((bytes, _), _, _) = kobo_web_document::basic_page::normalize_for_basic_full(html, 800);
    let style = kobo_web_document::parse_basic_style_tree(
        &bytes,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (_, stats, _) = paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert_eq!(stats.approximations.get("table-cell-top-align"), Some(&1));
}

#[test]
fn vertical_align_is_noninherited_and_exact_consumers_refuse_noninitial_value() {
    use kobo_web_document::computed_style::VerticalAlign;
    let html=br"<style>table{vertical-align:bottom} .x{vertical-align:inherit}.y{vertical-align:initial}</style><table><tr><td>A</td></tr></table><div style='vertical-align:bottom'><span class=x>X</span><span class=y>Y</span></div>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    assert_eq!(
        style
            .nodes
            .iter()
            .find(|n| n.tag == "td")
            .unwrap()
            .style
            .vertical_align,
        VerticalAlign::Baseline
    );
    let spans: Vec<_> = style
        .nodes
        .iter()
        .filter(|n| n.tag == "span")
        .map(|n| n.style.vertical_align)
        .collect();
    assert_eq!(spans, vec![VerticalAlign::Bottom, VerticalAlign::Baseline]);
    assert!(BoxTree::from_style(&style).unsupported);
}

#[test]
fn block_border_box_edges_are_reserved_and_painted_once() {
    for (sizing, w, h) in [("content-box", 124, 104), ("border-box", 100, 80)] {
        let html=format!("<style>body{{margin:0}}.box{{box-sizing:{sizing};width:100px;height:80px;padding:10px;border:2px solid #456789;background:#123456}}</style><div class=box>A</div><p>Z</p>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (commands, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
        assert!(stats.skips.is_empty(), "{:?}", stats.skips);
        let background = commands
            .iter()
            .find_map(|c| match c {
                Command::Fill {
                    rect,
                    color: Rgb(0x12, 0x34, 0x56),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            (background.width, background.height),
            (w, h),
            "{sizing} {background:?}"
        );
        let borders: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                Command::Fill {
                    rect,
                    color: Rgb(0x45, 0x67, 0x89),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(borders.len(), 4);
        let bg_index = commands
            .iter()
            .position(|c| {
                matches!(
                    c,
                    Command::Fill {
                        color: Rgb(0x12, 0x34, 0x56),
                        ..
                    }
                )
            })
            .unwrap();
        assert!(commands.iter().enumerate().all(|(i, c)| !matches!(
            c,
            Command::Fill {
                color: Rgb(0x45, 0x67, 0x89),
                ..
            }
        ) || i > bg_index));
        assert!(
            borders.iter().all(|r| r.x >= background.x
                && r.y >= background.y
                && r.x + i32::try_from(r.width).unwrap()
                    <= background.x + i32::try_from(w).unwrap()
                && r.y + i32::try_from(r.height).unwrap()
                    <= background.y + i32::try_from(h).unwrap()),
            "{borders:?}"
        );
        let glyph = commands
            .iter()
            .find_map(|c| match c {
                Command::GlyphRun { layout, .. } => Some(layout),
                _ => None,
            })
            .unwrap();
        assert_eq!((glyph.x - background.x, glyph.y - background.y), (12, 12));
    }
}

#[test]
fn block_cell_alignment_moves_children_not_row_decoration() {
    let render = |align: &str| {
        let html=format!("<style>body{{margin:0}}td{{height:140px;width:120px;padding:4px;border:2px solid #456789;background:#123456;vertical-align:{align}}} .child{{margin:0;background:#abcdef}}</style><table><tr><td><div class=child>A</div><div>B</div></td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap()
    };
    let (top, ts, th) = render("top");
    let glyphs = |cmd: &Vec<Command>| -> Vec<i32> {
        cmd.iter()
            .filter_map(|c| match c {
                Command::GlyphRun { layout, .. } => Some(layout.y),
                _ => None,
            })
            .collect()
    };
    let rects = |cmd: &Vec<Command>, rgb: Rgb| -> Vec<kobo_web_document::display_list::Rect> {
        cmd.iter()
            .filter_map(|c| match c {
                Command::Fill { rect, color, .. } if *color == rgb => Some(*rect),
                _ => None,
            })
            .collect()
    };
    assert_eq!(glyphs(&top).len(), 2);
    for (align, offset) in [("middle", 50), ("bottom", 100)] {
        let (commands, stats, height) = render(align);
        assert!(stats.skips.is_empty(), "{:?}", stats.skips);
        assert!(!stats.approximations.contains_key("table-cell-top-align"));
        assert_eq!(height, th);
        assert_eq!(stats.blocks_painted, ts.blocks_painted);
        assert_eq!(
            rects(&commands, Rgb(0x12, 0x34, 0x56)),
            rects(&top, Rgb(0x12, 0x34, 0x56))
        );
        assert_eq!(
            rects(&commands, Rgb(0x45, 0x67, 0x89)),
            rects(&top, Rgb(0x45, 0x67, 0x89))
        );
        for (a, b) in glyphs(&commands).iter().zip(glyphs(&top)) {
            assert_eq!(*a - b, offset);
        }
        assert_eq!(
            rects(&commands, Rgb(0xab, 0xcd, 0xef))[0].y - rects(&top, Rgb(0xab, 0xcd, 0xef))[0].y,
            offset
        );
    }
}

#[test]
fn inline_table_cell_baselines_share_measured_line_baseline() {
    let html=br"<style>body{margin:0}td{vertical-align:baseline;padding:4px;background:#123456}.big{font-size:32px}.small{font-size:16px}</style><table><tr><td class=big>A</td><td class=small>B</td></tr></table>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-cell-top-align"));
    let glyphs: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::GlyphRun { bounds, .. } => Some(*bounds),
            _ => None,
        })
        .collect();
    assert_eq!(glyphs.len(), 2);
    // Face bitmap ink has top=-size and no descender: ink bottom is the baseline.
    assert_eq!(
        glyphs[0].y + i32::try_from(glyphs[0].height).unwrap(),
        glyphs[1].y + i32::try_from(glyphs[1].height).unwrap(),
        "{glyphs:?}"
    );
    assert!(glyphs[1].y > glyphs[0].y);
}

#[test]
fn legacy_cell_valign_is_low_priority_and_survives_unrelated_inline_style() {
    use kobo_web_document::computed_style::VerticalAlign;
    let html=br"<style>.override{vertical-align:top}</style><table><tr><td valign=' BOTTOM ' style='padding:4px'>A</td><th valign=middle>B</th><td valign=bottom class=override>C</td><td valign=bottom style='vertical-align:middle'>D</td><td valign=garbage>E</td></tr></table>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let cells: Vec<_> = style
        .nodes
        .iter()
        .filter(|n| matches!(n.tag.as_str(), "td" | "th"))
        .map(|n| n.style.vertical_align)
        .collect();
    assert_eq!(
        cells,
        vec![
            VerticalAlign::Bottom,
            VerticalAlign::Middle,
            VerticalAlign::Top,
            VerticalAlign::Middle,
            VerticalAlign::Baseline
        ]
    );
}

#[test]
fn block_cell_baseline_uses_first_line_in_static_block_flow() {
    let html=br"<style>body{margin:0}td{vertical-align:baseline;padding:4px;background:#123456}.big{font-size:32px}.small{font-size:16px}.child{margin-top:7px}</style><table><tr><td class=big><div class=child>A</div><div>Second</div></td><td class=small>B</td></tr></table>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(!stats.approximations.contains_key("table-cell-top-align"));
    let glyphs: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::GlyphRun { bounds, .. } => Some(*bounds),
            _ => None,
        })
        .collect();
    assert_eq!(glyphs.len(), 3);
    assert_eq!(
        glyphs[0].y + i32::try_from(glyphs[0].height).unwrap(),
        glyphs[2].y + i32::try_from(glyphs[2].height).unwrap(),
        "{glyphs:?}"
    );
}

#[test]
fn nested_table_exposes_its_first_row_baseline_not_measurement_or_second_row() {
    let html=br"<style>body{margin:0}td{vertical-align:baseline;padding:4px;background:#123456}.big{font-size:32px}.small{font-size:16px}</style><table><tr><td><table><tr><td class=big>A</td></tr><tr><td>Second</td></tr></table></td><td class=small>B</td></tr></table>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert!(
        !stats.approximations.contains_key("table-cell-top-align"),
        "{:?}",
        stats.approximations
    );
    let glyphs: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::GlyphRun { bounds, .. } => Some(*bounds),
            _ => None,
        })
        .collect();
    assert_eq!(glyphs.len(), 3);
    assert_eq!(
        glyphs[0].y + i32::try_from(glyphs[0].height).unwrap(),
        glyphs[2].y + i32::try_from(glyphs[2].height).unwrap(),
        "{glyphs:?}"
    );
}

#[test]
fn missing_nested_baseline_does_not_capture_a_later_sibling_line() {
    let html=br"<table><tr><td><table><tr><td><div style='position:relative;padding:2px'>A</div></td></tr></table><div>Later</div></td><td>B</td></tr></table>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (_, stats, _) = paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(stats.approximations.contains_key("table-cell-top-align"));
}

#[test]
fn empty_cell_baseline_is_its_bottom_content_edge() {
    let html=br"<style>body{margin:0}td{vertical-align:baseline;padding:4px;background:#123456}.empty{height:40px}</style><table><tr><td class=empty></td><td>B</td></tr></table>";
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
    assert!(!stats.approximations.contains_key("table-cell-top-align"));
    let ink = commands
        .iter()
        .find_map(|c| match c {
            Command::GlyphRun { bounds, .. } => Some(bounds),
            _ => None,
        })
        .unwrap();
    let fill = commands
        .iter()
        .find_map(|c| match c {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .unwrap();
    assert_eq!(ink.y + i32::try_from(ink.height).unwrap(), fill.y + 44);
}

#[test]
fn nested_row_without_baseline_cells_uses_lowest_content_edge() {
    for alignment in ["top", "middle", "bottom"] {
        let html=format!("<style>body{{margin:0}}td{{padding:4px;background:#123456}}.inner td{{vertical-align:{alignment}}}.inner tr{{height:80px}}.edge{{background:#abcdef}}</style><table><tr><td><table class=inner><tr><td><div class=edge>A</div></td></tr></table></td><td>B</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (commands, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
        assert!(stats.skips.is_empty(), "{:?}", stats.skips);
        assert!(
            !stats.approximations.contains_key("table-cell-top-align"),
            "{alignment} {:?}",
            stats.approximations
        );
        let edge = commands
            .iter()
            .find_map(|c| match c {
                Command::Fill {
                    rect,
                    color: Rgb(0xab, 0xcd, 0xef),
                    ..
                } => Some(rect),
                _ => None,
            })
            .unwrap();
        let glyphs: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                Command::GlyphRun { bounds, .. } => Some(bounds),
                _ => None,
            })
            .collect();
        assert_eq!(glyphs.len(), 2);
        assert_eq!(
            glyphs[1].y + i32::try_from(glyphs[1].height).unwrap(),
            edge.y + i32::try_from(edge.height).unwrap(),
            "{alignment} {glyphs:?} {edge:?}"
        );
    }
}

#[test]
fn no_baseline_row_uses_lowest_of_multiple_cells_and_keeps_height_guard() {
    for extra in ["", "height:60px"] {
        let html=format!("<style>body{{margin:0}}td{{padding:4px}}.inner td{{vertical-align:top}}.edge{{background:#abcdef}}</style><table><tr><td><table class=inner><tr><td>X</td><td style='{extra}'><div>First</div><div class=edge>Second</div></td></tr></table></td><td>B</td></tr></table>");
        let style = kobo_web_document::parse_basic_style_tree(
            html.as_bytes(),
            &[],
            &Limits::DEFAULT,
            None,
            SupplyBudget::CANONICAL,
            None,
        );
        let (commands, stats, _) =
            paint_basic_page(&BoxTree::from_style(&style), 400, 500, &Face).unwrap();
        assert!(stats.skips.is_empty(), "{:?}", stats.skips);
        if !extra.is_empty() {
            assert!(stats.approximations.contains_key("table-cell-top-align"));
            continue;
        }
        assert!(!stats.approximations.contains_key("table-cell-top-align"));
        let edge = commands
            .iter()
            .find_map(|c| match c {
                Command::Fill {
                    rect,
                    color: Rgb(0xab, 0xcd, 0xef),
                    ..
                } => Some(rect),
                _ => None,
            })
            .unwrap();
        let last = commands
            .iter()
            .filter_map(|c| match c {
                Command::GlyphRun { bounds, .. } => Some(bounds),
                _ => None,
            })
            .last()
            .unwrap();
        assert_eq!(
            last.y + i32::try_from(last.height).unwrap(),
            edge.y + i32::try_from(edge.height).unwrap()
        );
    }
}

#[test]
fn a_linked_logo_and_right_aligned_login_share_the_navigation_row() {
    let html = br#"<!doctype html><style>
        body {margin:0} table {width:100%} td {background:#123456}
        span {display:block;margin:3px 5px} b {display:block}
        </style><table><tr>
        <td style="width:18px;padding-right:4px"><a href="/"><img src="logo.svg" width="18" height="18" style="display:block"></a></td>
        <td><span><b>Site</b><a href="/new">New</a> | <a href="/past">Past</a></span></td>
        <td style="text-align:right"><span><a href="/login">Login</a></span></td>
        </tr></table>"#;
    let style = kobo_web_document::parse_basic_style_tree(
        html,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
        None,
    );
    let (commands, stats, _) =
        paint_basic_page(&BoxTree::from_style(&style), 320, 400, &Face).unwrap();
    assert!(
        !stats.approximations.contains_key("table-stacked-fallback"),
        "{stats:?}"
    );
    let cells: Vec<_> = commands
        .iter()
        .filter_map(|cmd| match cmd {
            Command::Fill {
                rect,
                color: Rgb(0x12, 0x34, 0x56),
                ..
            } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 3);
    assert_eq!(cells[0].width, 22);
    assert!(cells.windows(2).all(|pair| pair[0].y == pair[1].y
        && i64::from(pair[0].x) + i64::from(pair[0].width) <= i64::from(pair[1].x)));
    assert_eq!(stats.text_blocks_painted, 3);
}
