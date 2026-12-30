//! Map the book's logical leaves to the current panel without changing IDs.
use super::{index_of, Block, Document, Kind, Locator, Piece, Reader, Screen};
use kobo_doc::epub::PageSide;
use kobo_ui::book::{Axis, Format, Ruby};

pub(super) fn pair(doc: &Document, at: usize, landscape: bool) -> bool {
    let Some(first) = doc.spreads.get(&at) else {
        return false;
    };
    let Some(second) = doc.spreads.get(&(at + 2)) else {
        return false;
    };
    if !matches!(doc.blocks.get(at + 1), Some(Block::Break))
        || !first.policy.enabled(landscape)
        || !second.policy.enabled(landscape)
    {
        return false;
    }
    let order = if doc.right_to_left == Some(true) {
        (PageSide::Right, PageSide::Left)
    } else {
        (PageSide::Left, PageSide::Right)
    };
    (first.side, second.side) == order
}

pub(super) fn vertical(doc: &Document, at: usize) -> Option<bool> {
    doc.blocks.get(at)?.text()?;
    doc.rich.get(&at)?.style.vertical
}

pub(super) fn format(doc: &Document, at: usize, from: usize, length: usize) -> Option<Format> {
    let rich = doc.rich.get(&at)?;
    let style = &rich.style;
    if style.vertical.is_none() && style.readings.is_empty() {
        return None;
    }
    let axis = match style.vertical {
        None => Axis::Horizontal,
        Some(true) => Axis::Rl,
        Some(false) => Axis::Lr,
    };
    let mut positions = std::collections::BTreeMap::new();
    let mut pos = 0;
    for span in &rich.spans {
        let start = pos;
        pos += span.text.len();
        if let Some(key) = span.style.ruby {
            let skip = span.text.len() - span.text.trim_start().len();
            positions.insert(key, (start + skip, pos));
        }
    }
    let mut ruby = Vec::new();
    let mut over = false;
    let mut under = false;
    for (anchor, note) in style.ruby_anchors.iter().zip(&style.readings) {
        under |= anchor.under;
        over |= !anchor.under;
        let (Some(&(start, _)), Some(&(_, end))) =
            (positions.get(&anchor.first), positions.get(&anchor.last))
        else {
            continue;
        };
        if start >= from && end <= from.saturating_add(length) && start < end {
            ruby.push(Ruby {
                start: start - from,
                end: end - from,
                reading: note.clone(),
                under: anchor.under,
            });
        }
    }
    ruby.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    Some(Format {
        axis,
        ruby,
        lane: !style.readings.is_empty(),
        under: under && !over,
        duplex: under && over,
        upright: style.upright,
        leading: style.line_height_percent,
        heading: matches!(doc.blocks.get(at), Some(Block::Heading { .. })),
    })
}

/// Choose the measure once per spine item. Unsupported content on one
/// plate must not turn off facing pages for the rest of the publication.
pub(super) fn facing(
    doc: &Document,
    metrics: &kobo_ui::DisplayMetrics,
    area: kobo_ui::ProseArea,
) -> Vec<bool> {
    let Some(default) = doc.reflow_spread else {
        return Vec::new();
    };
    let landscape = metrics.width > metrics.height;
    let mut flags = vec![false; doc.blocks.len()];
    let mut start = 0;
    let mut prose = false;
    for end in doc
        .spine_policies
        .keys()
        .copied()
        .filter(|&i| i > 0 && i < doc.blocks.len())
        .chain(std::iter::once(doc.blocks.len()))
    {
        let policy = doc.spine_policies.get(&start).copied().unwrap_or(default);
        let fixed = doc.spreads.get(&start);
        let enabled =
            policy.enabled(landscape) && doc.spine_sides.get(&start) != Some(&PageSide::Center);
        let fits = policy != kobo_doc::epub::SpreadPolicy::Auto
            || area.width >= metrics.tenth_mm(1000)
            || !doc.spine_sides.is_empty();
        if enabled
            && (fixed.is_some()
                || fits
                    && (start..end).all(|i| {
                        matches!(
                            doc.blocks[i],
                            Block::Paragraph(_) | Block::Heading { .. } | Block::Break
                        ) && doc.rich.get(&i).is_none_or(|r| {
                            r.style.vertical.is_none()
                                && r.style.readings.is_empty()
                                && !r.style.contents_entry
                                && !r.style.small_print
                        })
                    }))
        {
            flags[start..end].fill(true);
            prose |= fixed.is_none();
        }
        start = end;
    }
    // A fixed-only publication already has precomputed leaf pairs.
    if prose {
        flags
    } else {
        Vec::new()
    }
}

impl super::Batch {
    pub(super) fn paired(&self, at: usize) -> bool {
        self.facing
            .as_ref()
            .and_then(|flags| flags.get(at))
            .copied()
            .unwrap_or(false)
    }
}

/// Hold a trailing leaf until its partner is known. Incremental layout
/// must produce exactly the same turns as paginating the book at once.
pub(super) fn bind(batch: &mut super::Batch, first: usize, doc: &Document) {
    let rtl = doc.right_to_left == Some(true);
    let mut waiting = std::mem::take(&mut batch.pending_leaf);
    for mut leaf in batch.pages.split_off(first) {
        let Some(start) = leaf.first() else { continue };
        let at = index_of(start.block);
        if !batch.paired(at) {
            if !waiting.is_empty() {
                batch.pages.push(std::mem::take(&mut waiting));
            }
            batch.pages.push(leaf);
            continue;
        }
        let specified = doc
            .spine_sides
            .get(&at)
            .filter(|_| start.source_offset.unwrap_or(0) == 0);
        let first_recto = at == 0 && doc.spreads.contains_key(&0);
        let right = specified.map_or_else(
            || {
                if waiting.is_empty() && !first_recto {
                    rtl
                } else {
                    !rtl
                }
            },
            |side| *side == PageSide::Right,
        );
        for p in &mut leaf {
            p.right_leaf = Some(right);
        }
        if right == rtl {
            if !waiting.is_empty() {
                batch.pages.push(std::mem::take(&mut waiting));
            }
            waiting = leaf;
        } else {
            waiting.append(&mut leaf);
            batch.pages.push(std::mem::take(&mut waiting));
        }
    }
    if batch.flow.is_some() {
        batch.pending_leaf = waiting;
    } else if !waiting.is_empty() {
        batch.pages.push(waiting);
    }
}

impl Reader {
    pub(super) fn facing_content(
        &self,
        mut screen: kobo_sdk::ScreenBuilder,
    ) -> kobo_sdk::ScreenBuilder {
        let mut previous = None;
        for piece in self.page() {
            let opening = piece.right_leaf != previous;
            previous = piece.right_leaf;
            screen = match piece.kind {
                Kind::Picture => {
                    if let Some(pic) = self.picture_for(piece.block) {
                        screen.unframed_picture(pic, crate::MAX_PICTURE_MM)
                    } else {
                        screen
                    }
                }
                Kind::Heading(level) => self.display_heading(screen, piece, level, opening),
                Kind::Subhead => self.subhead(screen, piece),
                _ => self.prose(screen, piece),
            };
        }
        screen
    }

    pub(super) fn spread_content(
        &self,
        mut screen: kobo_sdk::ScreenBuilder,
    ) -> kobo_sdk::ScreenBuilder {
        for piece in self.page() {
            if let Some(pic) = self.picture_for(piece.block) {
                screen = screen.unframed_picture(pic, crate::MAX_PICTURE_MM);
            }
        }
        screen
    }

    pub(super) fn book_screen(&self, title: &str) -> Screen {
        let mut screen = self.ordinary_screen(title);
        if self.page().first().is_some_and(|p| p.right_leaf.is_some()) {
            for (node, piece) in screen.nodes.iter().zip(
                self.page()
                    .iter()
                    .filter(|p| p.kind != Kind::Picture || self.picture_for(p.block).is_some()),
            ) {
                let axis = if piece.right_leaf == Some(true) {
                    Axis::Right
                } else {
                    Axis::Left
                };
                screen.book.insert(
                    node.id(),
                    Format {
                        axis,
                        ..Format::default()
                    },
                );
            }
            return screen;
        }
        let spread = self.spread();
        let mut plates = self
            .page()
            .iter()
            .filter(|p| self.picture_for(p.block).is_some());
        for node in &screen.nodes {
            let format = match node {
                kobo_ui::Node::RichText {
                    text,
                    selection: Some(selection),
                    ..
                } => {
                    let Ok(at) = usize::try_from(selection.context) else {
                        continue;
                    };
                    format(&self.document, at, index_of(selection.offset), text.len())
                }
                kobo_ui::Node::Picture { .. } if spread => {
                    let Some(piece) = plates.next() else { continue };
                    let Some(leaf) = self.document.spreads.get(&index_of(piece.block)) else {
                        continue;
                    };
                    let axis = if leaf.side == PageSide::Left {
                        Axis::Left
                    } else {
                        Axis::Right
                    };
                    Some(Format {
                        axis,
                        ..Format::default()
                    })
                }
                _ => None,
            };
            if let Some(format) = format {
                screen.book.insert(node.id(), format);
            }
        }
        screen
    }

    pub(super) fn spread(&self) -> bool {
        let Some(first) = self.page().first().filter(|p| p.kind == Kind::Picture) else {
            return false;
        };
        self.document
            .spreads
            .get(&index_of(first.block))
            .is_some_and(|leaf| {
                leaf.side != PageSide::Center
                    && leaf.policy.enabled(self.panel.width > self.panel.height)
            })
    }
}

pub(super) fn plate(index: Locator, alt: &str) -> Piece {
    Piece {
        block: index,
        kind: Kind::Picture,
        text: alt.to_owned(),
        spans: Vec::new(),
        formulae: Vec::new(),
        presentation: kobo_ui::ParagraphPresentation::PLAIN,
        source_offset: None,
        row: None,
        plate_mm: None,
        right_leaf: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DisplayMetrics, Memory};
    use kobo_doc::{
        epub::{Spread, SpreadPolicy},
        BlockStyle, RichBlock,
    };
    use kobo_ui::{PictureHandle, TilePicture, CLARA_BW_METRICS};

    fn leaves(rtl: bool, policy: SpreadPolicy) -> Document {
        let mut doc = Document {
            is_epub: true,
            right_to_left: Some(rtl),
            ..Default::default()
        };
        for i in 0..4 {
            if i != 0 {
                doc.blocks.push(Block::Break);
            }
            let side = if (i % 2 == 0) == rtl {
                PageSide::Left
            } else {
                PageSide::Right
            };
            doc.spreads
                .insert(doc.blocks.len(), Spread { side, policy });
            doc.blocks.push(Block::Picture {
                name: format!("epub-fixed:{i}"),
                alt: String::new(),
                illustration: true,
            });
        }
        doc
    }

    #[test]
    fn portrait_landscape_and_forced_spreads_preserve_both_locators() {
        for rtl in [false, true] {
            let mut panel = CLARA_BW_METRICS;
            let doc = leaves(rtl, SpreadPolicy::Auto);
            let pics: std::collections::BTreeMap<_, _> = (0..4)
                .map(|i| {
                    (
                        format!("epub-fixed:{i}"),
                        TilePicture {
                            handle: PictureHandle(i + 1),
                            source: (600, 900),
                        },
                    )
                })
                .collect();
            let portrait = Reader::open(doc.clone(), Memory::default(), &panel);
            assert_eq!(portrait.page_count(), 4);
            std::mem::swap(&mut panel.width, &mut panel.height);
            let mut wide = Reader::open_with_pictures(doc, Memory::default(), &panel, pics);
            assert_eq!(wide.page_count(), 3);
            wide.jump_to(4, 0, &panel);
            assert_eq!(
                wide.page().iter().map(|p| p.block).collect::<Vec<_>>(),
                [2, 4]
            );
            let screen = wide.screen("Book");
            let sides = screen.book.values().map(|f| f.axis).collect::<Vec<_>>();
            assert_eq!(
                sides,
                if rtl {
                    [Axis::Right, Axis::Left]
                } else {
                    [Axis::Left, Axis::Right]
                }
            );
            assert!(wide.forward());
            assert_eq!(wide.page()[0].block, 6);
            assert_eq!(
                Reader::open(leaves(rtl, SpreadPolicy::None), Memory::default(), &panel)
                    .page_count(),
                4
            );
            assert!(pair(&leaves(rtl, SpreadPolicy::Both), 2, false));
        }
    }

    #[test]
    fn mixed_layout_only_suppresses_the_requested_spine_item() {
        let mut doc = Document {
            is_epub: true,
            reflow_spread: Some(SpreadPolicy::Both),
            ..Document::default()
        };
        for i in 0..7 {
            if i > 0 {
                doc.blocks.push(Block::Break);
            }
            let at = doc.blocks.len();
            let policy = if i == 2 {
                SpreadPolicy::None
            } else {
                SpreadPolicy::Both
            };
            doc.spine_policies.insert(at, policy);
            let side = match i {
                0 | 3 | 5 => PageSide::Left,
                4 => PageSide::Center,
                _ => PageSide::Right,
            };
            doc.spine_sides.insert(at, side);
            if i == 1 || i == 5 {
                doc.spreads.insert(at, Spread { policy, side });
                doc.blocks.push(Block::Picture {
                    name: format!("epub-fixed:{at}"),
                    alt: String::new(),
                    illustration: true,
                });
            } else {
                doc.blocks.push(Block::Paragraph(format!("Passage {i}")));
            }
        }
        let reader = Reader::open(doc, Memory::default(), &CLARA_BW_METRICS);
        let pages = reader
            .pages
            .iter()
            .map(|page| {
                page.iter()
                    .map(|p| (p.block, p.right_leaf))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            pages,
            [
                vec![(0, Some(false)), (2, Some(true))],
                vec![(4, None)],
                vec![(6, Some(false))],
                vec![(8, None)],
                vec![(10, Some(false)), (12, Some(true))],
            ]
        );
    }

    #[test]
    fn facing_prose_is_stable_across_batches_and_keeps_selection() {
        let panel = DisplayMetrics {
            width: 1000,
            height: 700,
            ..CLARA_BW_METRICS
        };
        let mut doc = Document {
            is_epub: true,
            reflow_spread: Some(SpreadPolicy::Both),
            ..Document::default()
        };
        for chapter in 0..12 {
            doc.blocks.push(Block::Heading {
                level: 1,
                text: format!("Chapter {chapter}"),
            });
            doc.blocks.push(Block::Paragraph(
                "The tide rises along the sea wall. ".repeat(110),
            ));
        }
        let fully = Reader::open(doc.clone(), Memory::default(), &panel);
        let mut reader = Reader::open_incremental(
            doc,
            Memory::default(),
            &panel,
            std::collections::BTreeMap::default(),
        );
        reader.complete_layout();
        assert_eq!(reader.pages, fully.pages);
        assert!(reader.page_count() > 1);
        let screen = reader.screen("Book");
        let layout = screen.layout_with(&panel, &kobo_ui::Chrome::with_back(true));
        assert!(layout.text_hits.iter().any(|(r, _)| r.x < panel.width / 2));
        assert!(layout.text_hits.iter().any(|(r, _)| r.x > panel.width / 2));
        assert!(layout
            .text_hits
            .iter()
            .all(|(r, _)| r.y + r.height <= panel.height));
    }

    #[test]
    fn vertical_columns_keep_source_and_word_hits_across_pages() {
        let text = "山の向こうには青い海が見える。".repeat(100);
        let panel = DisplayMetrics {
            width: 440,
            height: 570,
            ..CLARA_BW_METRICS
        };
        for rtl in [true, false] {
            let mut doc = Document {
                is_epub: true,
                blocks: vec![Block::Paragraph(text.clone())],
                ..Document::default()
            };
            doc.rich.insert(
                0,
                RichBlock {
                    style: BlockStyle {
                        vertical: Some(rtl),
                        ..Default::default()
                    },
                    spans: vec![kobo_doc::InlineSpan {
                        text: text.clone(),
                        ..Default::default()
                    }],
                },
            );
            let mut reader = Reader::open(doc, Memory::default(), &panel);
            assert!(reader.page_count() > 1);
            let mut read = String::new();
            loop {
                let screen = reader.screen("Book");
                assert_eq!(screen.book.len(), 1);
                let layout = screen.layout_with(&panel, &kobo_ui::Chrome::with_back(true));
                assert!(!layout.text_hits.is_empty());
                let (first, hit) = layout.text_hits[0];
                assert_eq!(index_of(hit.start), read.len());
                let last = layout.text_hits.last().unwrap().0;
                if first.x != last.x {
                    assert_eq!(first.x > last.x, rtl);
                }
                read.push_str(&reader.page()[0].text);
                if !reader.forward() {
                    break;
                }
            }
            assert_eq!(read, text);
        }
    }
}
