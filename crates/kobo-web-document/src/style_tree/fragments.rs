//! Split inline ancestors around in-flow blocks only after selector matching.
//! Fragment styles keep the outer edges and lose the edges at the split.
use super::{Direction, Display, Float, Handle, Margin, Position, StyledNode};
use crate::computed_style::BorderStyle;

fn in_flow_block(child: &StyledNode) -> bool {
    child.text.is_none()
        && matches!(
            child.style.display,
            Display::Block | Display::Table | Display::Flex | Display::ListItem
        )
        && child.style.positioned.float == Float::None
        && !matches!(
            child.style.positioned.position,
            Position::Absolute | Position::Fixed
        )
}
fn cut(node: &mut StyledNode, start: bool) {
    let cs = &mut node.style;
    if start == (cs.direction == Direction::Ltr) {
        cs.decor.border_style[3] = BorderStyle::None;
        cs.padding_left = 0;
        cs.margin_left = Margin::Px(0);
    } else {
        cs.decor.border_style[1] = BorderStyle::None;
        cs.padding_right = 0;
        cs.margin_right = Margin::Px(0);
    }
}

pub(super) fn split(nodes: &mut Vec<StyledNode>, mut sources: Option<&mut Vec<Option<Handle>>>) {
    let original = nodes.len();
    // Bound the extra boxes even for deeply nested, interrupted spans.
    let mut remaining = original.saturating_mul(4).min(1024);
    // A parent is visited after its descendants. Rebuild each sibling list
    // once, so repeated inline interruptions never incur quadratic splicing.
    for owner in (0..original).rev() {
        if nodes[owner].children.is_empty()
            || matches!(
                nodes[owner].style.display,
                Display::Flex | Display::InlineFlex
            )
        {
            continue;
        }
        if !nodes[owner]
            .children
            .iter()
            .any(|&id| interrupted(nodes, id))
        {
            continue;
        }
        let old = std::mem::take(&mut nodes[owner].children);
        let mut rebuilt = Vec::with_capacity(old.len());
        for id in old {
            let inline = &nodes[id];
            if inline.children.len() > remaining || !interrupted(nodes, id) {
                rebuilt.push(id);
                continue;
            }
            remaining -= inline.children.len();
            let children = std::mem::take(&mut nodes[id].children);
            let template = nodes[id].clone();
            let mut current = id;
            rebuilt.push(id);
            for child in children {
                if interruption(&nodes[child]) {
                    cut(&mut nodes[current], false);
                    hide_empty_fragment(nodes, current);
                    nodes[child].parent = Some(owner);
                    rebuilt.push(child);
                    current = nodes.len();
                    let mut next = template.clone();
                    cut(&mut next, true);
                    nodes.push(next);
                    if let Some(map) = sources.as_deref_mut() {
                        map.push(map[id]);
                    }
                    rebuilt.push(current);
                } else {
                    nodes[child].parent = Some(current);
                    nodes[current].children.push(child);
                }
            }
            hide_empty_fragment(nodes, current);
        }
        nodes[owner].children = rebuilt;
    }
}

fn interrupted(nodes: &[StyledNode], id: usize) -> bool {
    let node = &nodes[id];
    node.text.is_none()
        && node.style.display == Display::Inline
        && node.tag.len() <= 128
        && node.href.is_none()
        && node.image.is_none()
        && node.style.positioned.float == Float::None
        && node.style.positioned.position == Position::Static
        && node.children.iter().any(|&c| interruption(&nodes[c]))
}
fn hide_empty_fragment(nodes: &mut [StyledNode], id: usize) {
    let cs = nodes[id].style;
    if !cs.white_space_pre
        && !cs.decor.has_painted_border()
        && cs.padding_left == 0
        && cs.padding_right == 0
        && nodes[id].children.iter().all(|&i| {
            nodes[i]
                .text
                .as_deref()
                .is_some_and(|text| text.bytes().all(|b| b.is_ascii_whitespace()))
        })
    {
        nodes[id].style.display = Display::None;
    }
}

fn interruption(node: &StyledNode) -> bool {
    in_flow_block(node) || (node.tag == "br" && node.text.is_some())
}

// CSS 2.1 §17.2.1. Preserve the block container and wrap runs of table
// children without a table parent, including interspersed whitespace.
pub(super) fn tables(nodes: &mut Vec<StyledNode>, mut sources: Option<&mut Vec<Option<Handle>>>) {
    inline_tables(nodes);
    let mut remaining = 256;
    for owner in 0..nodes.len() {
        if remaining == 0 {
            break;
        }
        let row = nodes[owner].style.display == Display::TableRow;
        if !row
            && !matches!(
                nodes[owner].style.display,
                Display::Block | Display::TableCell | Display::ListItem
            )
        {
            continue;
        }
        // In a row, consecutive non-cell children form a single cell.
        // Ignore whitespace between cells, keeping it inside a text run.
        let space = |node: &StyledNode| {
            node.text
                .as_ref()
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_whitespace()))
        };
        let internal = |node: &StyledNode| {
            if row {
                return !space(node)
                    && (node.text.is_some() || node.style.display != Display::TableCell);
            }
            node.text.is_none()
                && matches!(
                    node.style.display,
                    Display::TableRowGroup
                        | Display::TableHeaderGroup
                        | Display::TableFooterGroup
                        | Display::TableRow
                        | Display::TableCell
                        | Display::TableColumn
                        | Display::TableCaption
                )
        };
        if !nodes[owner].children.iter().any(|&id| internal(&nodes[id])) {
            continue;
        }
        let mut table: Option<usize> = None;
        let children = std::mem::take(&mut nodes[owner].children);
        for id in children {
            if !(internal(&nodes[id]) || (row && table.is_some() && space(&nodes[id]))) {
                if table.is_some() && space(&nodes[id]) {
                    continue;
                }
                table = None;
                nodes[owner].children.push(id);
                continue;
            }
            if table.is_none() && remaining == 0 {
                nodes[owner].children.push(id);
                continue;
            }
            let wrapper = *table.get_or_insert_with(|| {
                let next = nodes.len();
                let mut style = super::Computed::cascade(Some(nodes[owner].style), &[]);
                style.display = if row {
                    Display::TableCell
                } else {
                    Display::Table
                };
                nodes.push(StyledNode {
                    tag: String::new(),
                    style,
                    parent: Some(owner),
                    children: Vec::new(),
                    inline_phrase: false,
                    inline_attributes: false,
                    href: None,
                    image: None,
                    table_span: (1, 1),
                    table_cell_spacing: 0,
                    text: None,
                });
                if let Some(map) = sources.as_deref_mut() {
                    map.push(None);
                }
                nodes[owner].children.push(next);
                remaining -= 1;
                next
            });
            nodes[id].parent = Some(wrapper);
            nodes[wrapper].children.push(id);
        }
    }
}

// Generated block text needs a principal box for its dimensions, offsets
// and decorations, just like a block containing a DOM text node.
pub(super) fn generated_blocks(
    nodes: &mut Vec<StyledNode>,
    mut sources: Option<&mut Vec<Option<Handle>>>,
) {
    for index in 0..nodes.len() {
        if nodes[index].style.display != Display::Block
            || nodes[index].text.is_none()
            || !matches!(nodes[index].tag.as_str(), "::before" | "::after")
        {
            continue;
        }
        let mut text = nodes[index].clone();
        text.tag = "#text".into();
        text.style = super::Computed::cascade(Some(nodes[index].style), &[]);
        text.style.display = Display::Inline;
        text.parent = Some(index);
        nodes[index].text = None;
        let child = nodes.len();
        nodes[index].children.push(child);
        nodes.push(text);
        if let Some(map) = sources.as_deref_mut() {
            map.push(map[index]);
        }
    }
}

fn plain(id: usize, nodes: &[StyledNode]) -> bool {
    let cs = nodes[id].style;
    cs.width == crate::computed_style::Length::Auto
        && cs.height == crate::computed_style::Length::Auto
        && !cs.decor.has_painted_border()
        && cs.used_background_color().is_none()
        && cs.padding_left == 0
        && cs.padding_right == 0
        && cs.padding_top == 0
        && cs.padding_bottom == 0
}
fn inline_tables(nodes: &mut [StyledNode]) {
    // A single undecorated, zero-spacing row can lay out on the
    // surrounding baseline without allocating a separate grid.
    for id in 0..nodes.len() {
        let table = &nodes[id];
        if table.style.display != Display::InlineTable
            || table.style.border_spacing != 0
            || table.text.is_some()
        {
            continue;
        }
        let visible = |i: &&usize| {
            !nodes[**i]
                .text
                .as_ref()
                .is_some_and(|s| s.trim().is_empty())
        };
        let mut rows = table.children.iter().filter(visible);
        let Some(&row) = rows.next() else {
            continue;
        };
        if rows.next().is_some() || nodes[row].style.display != Display::TableRow {
            continue;
        }
        if !plain(id, nodes)
            || !plain(row, nodes)
            || !nodes[row]
                .children
                .iter()
                .filter(visible)
                .all(|&i| nodes[i].style.display == Display::TableCell && plain(i, nodes))
        {
            continue;
        }
        nodes[row].style.display = Display::Inline;
        nodes[id].style.display = Display::Inline;
    }
    // In an inline context an anonymous table with just one row of
    // undecorated inline content can share the surrounding line. White
    // space between adjoining cells does not produce another cell.
    for owner in 0..nodes.len() {
        if nodes[owner].style.display != Display::Inline
            || !nodes[owner]
                .children
                .iter()
                .any(|&i| nodes[i].style.display == Display::TableCell)
        {
            continue;
        }
        if !nodes[owner]
            .children
            .iter()
            .all(|&id| nodes[id].style.display != Display::TableCell || plain(id, nodes))
        {
            continue;
        }
        let mut previous = false;
        let mut space: Option<usize> = None;
        for i in 0..nodes[owner].children.len() {
            let id = nodes[owner].children[i];
            if nodes[id].style.display == Display::TableCell {
                if let Some(gap) = space.take() {
                    nodes[gap].text = Some(String::new());
                }
                nodes[id].style.display = Display::Inline;
                previous = true;
            } else if previous && nodes[id].text.as_ref().is_some_and(|s| s.trim().is_empty()) {
                space = Some(id);
            } else {
                previous = false;
                space = None;
            }
        }
    }
}
