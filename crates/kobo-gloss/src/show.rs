//! Puts drawn sheets on the runtime's screens, and splits long entries and
//! notices over as many screens as they need.

use crate::Sheet;
use kobo_sdk::{
    Chrome, Context, DisplayMetrics, LayoutIssueKind, Node, PictureHandle, PictureLink, Screen,
    ScreenBuilder, TilePicture,
};
use kobo_ui::{with_text_scale, LayoutKind};

/// Every sheet is type and rules, so on a dark screen it is turned with the
/// text round it.
fn named(number: u32) -> PictureHandle {
    u16::try_from(number).map_or(PictureHandle(number), PictureHandle::typeset)
}

/// Hands a sheet to the runtime under a number of the application's own.
pub fn put(context: &mut Context, number: u32, sheet: Sheet) -> Option<TilePicture> {
    let (width, height) = sheet.size();
    context.put_picture(named(number), width, height, sheet.grey)
}

/// Sheets drawn for a screen that may turn out to be several. All of them
/// are needed to find where each screen ends, and only those on the one that
/// is shown are worth sending to the runtime.
#[derive(Debug)]
pub struct Drawn {
    first: u32,
    sheets: Vec<Sheet>,
}

impl Drawn {
    /// `first` is the number of the first picture; the others follow it.
    #[must_use]
    pub const fn new(first: u32) -> Self {
        Self {
            first,
            sheets: Vec::new(),
        }
    }

    pub fn add(&mut self, sheet: Sheet) -> TilePicture {
        let (width, height) = sheet.size();
        let number = self.first + u32::try_from(self.sheets.len()).unwrap_or(0);
        self.sheets.push(sheet);
        TilePicture::new(named(number), width, height)
    }

    /// Sends the pictures `screen` shows, and gives it back.
    pub fn send(self, context: &mut Context, screen: Screen) -> Screen {
        for (at, sheet) in self.sheets.into_iter().enumerate() {
            let number = self.first + u32::try_from(at).unwrap_or(0);
            let on = screen.nodes.iter().any(
                |node| matches!(node, Node::Picture { handle, .. } if *handle == named(number)),
            );
            if on {
                put(context, number, sheet);
            }
        }
        screen
    }
}

/// Shows a picture at its own size, with what can be tapped on it.
#[must_use]
pub fn picture(
    screen: ScreenBuilder,
    picture: TilePicture,
    links: Vec<PictureLink>,
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    let dots = u32::try_from(metrics.pixels_per_inch.max(1)).unwrap_or(300);
    // A millimetre over, so that rounding never makes the picture smaller.
    let height = picture.source.1 * 254 / dots / 10 + 2;
    screen
        .unframed_picture(picture, u16::try_from(height).unwrap_or(u16::MAX))
        .picture_links(links)
}

/// A link over the whole of a picture.
#[must_use]
pub fn whole(picture: TilePicture, action: &str) -> Vec<PictureLink> {
    vec![PictureLink {
        action: kobo_sdk::action_id(action),
        x: 0,
        y: 0,
        width: picture.source.0,
        height: picture.source.1,
    }]
}

/// The runtime keeps its strip with the time and the battery off a page that
/// is being read.
fn chrome(screen: &Screen) -> Chrome {
    if screen.reading {
        Chrome::with_back(true)
    } else {
        Chrome::measuring(true)
    }
}

/// Whether everything on a screen is drawn, and every picture at its size.
#[must_use]
pub fn all_drawn(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    let chrome = chrome(screen);
    let measured = screen.diagnostics(metrics, &chrome);
    let cut = measured.issues.iter().any(|issue| {
        matches!(
            issue.kind,
            LayoutIssueKind::ContentOverflow { .. }
                | LayoutIssueKind::Clipped
                | LayoutIssueKind::InteractiveOffscreen
                | LayoutIssueKind::TextOverflow
        )
    });
    if cut {
        return false;
    }
    screen.nodes.iter().all(|node| match node {
        Node::Picture { handle, source, .. } => measured.layout.nodes.iter().any(|placed| {
            placed.kind == LayoutKind::Picture(*handle)
                && u32::try_from(placed.rect.height) == Ok(source.1)
        }),
        _ => true,
    })
}

/// Whether a letter belongs to the writing of China, Japan or Korea.
#[must_use]
pub const fn is_east_asian(letter: char) -> bool {
    matches!(letter, '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}' | '\u{ff00}'..='\u{ffef}'
        | '\u{20000}'..='\u{3ffff}')
}

/// The East Asian letters a screen leaves to the runtime. Its only face for
/// them has Chinese shapes, so Japanese has to be drawn by the app: a screen
/// of Japanese passes only when this is empty.
#[must_use]
pub fn left_to_the_runtime(screen: &Screen) -> String {
    format!("{screen:?}")
        .chars()
        .filter(|letter| is_east_asian(*letter))
        .collect()
}

/// The room a screen has left under what is on it, and the white the runtime
/// puts between two pictures there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Room {
    pub height: i32,
    pub gap: i32,
}

impl Room {
    /// Measured by laying out two small pictures after what `screen` has.
    /// The place of the page number is taken off, whether it is shown or not.
    #[must_use]
    pub fn under(screen: ScreenBuilder, metrics: &DisplayMetrics) -> Self {
        const SIDE: u32 = 8;
        let first = u32::MAX - 1;
        let probe = [first, first + 1]
            .into_iter()
            .fold(screen, |screen, handle| {
                screen.unframed_picture(TilePicture::new(PictureHandle(handle), SIDE, SIDE), 5)
            })
            .build();
        let layout = probe.layout_with(metrics, &chrome(&probe));
        let top = |handle: u32| {
            layout
                .nodes
                .iter()
                .find(|node| node.kind == LayoutKind::Picture(PictureHandle(handle)))
                .map(|node| node.rect.y)
        };
        let band = with_text_scale(metrics.text_scale, || metrics.page_position_band());
        let foot = if probe.nav_bar.is_some() || probe.bottom_action.is_some() {
            metrics.nav_bar_height()
        } else {
            metrics.screen_margin()
        };
        let foot = metrics.height - foot - band;
        let Some(from) = top(first) else {
            return Self { height: 0, gap: 0 };
        };
        let gap = top(first + 1).map_or(0, |next| next - from - 8);
        Self {
            height: (foot - from).max(0),
            gap: gap.max(0),
        }
    }
}

/// A piece of an entry or a notice.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// The name of what follows it. Never left alone at the foot of a screen.
    Section(String),
    Text(String),
    Picture {
        picture: TilePicture,
        links: Vec<PictureLink>,
    },
}

fn add(screen: ScreenBuilder, block: &Block, metrics: &DisplayMetrics) -> ScreenBuilder {
    match block {
        Block::Section(title) => screen.section(title.as_str()),
        Block::Text(text) => screen.text(text.as_str()),
        Block::Picture {
            picture: shown,
            links,
        } => picture(screen, *shown, links.clone(), metrics),
    }
}

/// Where each screen of a run of blocks begins and ends.
#[must_use]
pub fn split(
    base: &ScreenBuilder,
    blocks: &[Block],
    metrics: &DisplayMetrics,
) -> Vec<(usize, usize)> {
    let fits = |from: usize, to: usize| {
        let screen = blocks[from..to]
            .iter()
            .fold(base.clone(), |screen, block| add(screen, block, metrics))
            .page_turns("previous", "next")
            .page_position(1, 9)
            .build();
        all_drawn(&screen, metrics)
    };
    let mut pages = Vec::new();
    let mut from = 0;
    while from < blocks.len() {
        let mut to = from + 1;
        while to < blocks.len() && fits(from, to + 1) {
            to += 1;
        }
        if to < blocks.len() {
            while to > from + 1 && matches!(blocks[to - 1], Block::Section(_)) {
                to -= 1;
            }
        }
        pages.push((from, to));
        from = to;
    }
    if pages.is_empty() {
        pages.push((0, 0));
    }
    pages
}

/// One screen of a run of blocks. `page` is brought back to the last screen
/// if it is past it, which is where a change of type size may leave it.
#[must_use]
pub fn flowed(
    base: &ScreenBuilder,
    blocks: &[Block],
    page: &mut usize,
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    let pages = split(base, blocks, metrics);
    *page = (*page).min(pages.len() - 1);
    let (from, to) = pages[*page];
    let screen = blocks[from..to]
        .iter()
        .fold(base.clone(), |screen, block| add(screen, block, metrics));
    numbered(screen, *page, pages.len())
}

/// Page turns and a page number, for a screen that is one of several.
#[must_use]
pub fn numbered(screen: ScreenBuilder, page: usize, pages: usize) -> ScreenBuilder {
    if pages < 2 {
        return screen;
    }
    let number = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
    screen
        .page_turns("previous", "next")
        .page_position(number(page + 1), number(pages))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::CLARA_BW_METRICS;

    fn base() -> ScreenBuilder {
        ScreenBuilder::new("entry").top_bar("Entry").owns_back(true)
    }

    #[test]
    fn a_long_entry_is_split_and_nothing_of_it_is_lost() {
        let blocks: Vec<Block> = (0..40)
            .map(|at| {
                if at % 4 == 0 {
                    Block::Section(format!("Part {at}"))
                } else {
                    Block::Text("A meaning that takes a line or two of the panel. ".repeat(2))
                }
            })
            .collect();
        let pages = split(&base(), &blocks, &CLARA_BW_METRICS);
        assert!(pages.len() > 1);
        assert_eq!(pages[0].0, 0);
        assert_eq!(pages.last().map(|page| page.1), Some(blocks.len()));
        for pair in pages.windows(2) {
            assert_eq!(pair[0].1, pair[1].0);
            assert!(!matches!(blocks[pair[0].1 - 1], Block::Section(_)));
        }
        let mut page = 99;
        let screen = flowed(&base(), &blocks, &mut page, &CLARA_BW_METRICS).build();
        assert_eq!(page, pages.len() - 1);
        assert!(all_drawn(&screen, &CLARA_BW_METRICS));
    }

    #[test]
    fn the_room_under_a_title_holds_a_picture_of_that_height() {
        let room = Room::under(base(), &CLARA_BW_METRICS);
        let tall = |height: i32| {
            let sheet = TilePicture::new(PictureHandle(7), 900, height.unsigned_abs());
            let screen = picture(base(), sheet, Vec::new(), &CLARA_BW_METRICS);
            all_drawn(&numbered(screen, 0, 2).build(), &CLARA_BW_METRICS)
        };
        assert!(room.height > 900 && room.gap > 0);
        assert!(tall(room.height));
        assert!(!tall(room.height + 2));
    }
}
