//! Shared bottom browser controls. Measurement and display use the same nodes.
use kobo_sdk::ScreenBuilder;

pub(crate) const SLIDER_BASE: kobo_sdk::ActionId = kobo_sdk::ActionId(0x7ffe_0000);

pub(crate) fn toolbar(builder: ScreenBuilder, _zoom: u16, typing: bool) -> ScreenBuilder {
    let builder = builder.compact_browser_bar();
    if typing {
        builder
    } else {
        builder.pinch_zoom("zoom-more", "zoom-less")
    }
}

/// The same for a page that lies wherever a finger has drawn it.
pub(crate) fn toolbar_and_drag(builder: ScreenBuilder) -> ScreenBuilder {
    let zoom_in = kobo_ui::PageTurns::ZOOM_IN_AND_DRAG;
    builder
        .compact_browser_bar()
        .pinch_zoom(zoom_in, "zoom-less")
}

pub(crate) fn address_keys(builder: ScreenBuilder, selected: bool) -> ScreenBuilder {
    builder
        .top_bar_action("url-clear", "Clear")
        .top_bar_glyph("kb.cancel", "Close keyboard", kobo_sdk::Glyph::Close)
        .fill()
        .grid_with_selection(
            9,
            false,
            [
                ("kb.select-all", "All", selected),
                ("url-slash", "/", false),
                ("url-dot", ".", false),
                ("url-com", ".com", false),
                ("url-colon", ":", false),
                ("kb.home", "|<", false),
                ("kb.left", "<", false),
                ("kb.right", ">", false),
                ("kb.end", ">|", false),
            ],
        )
}

pub(crate) fn fits(
    builder: ScreenBuilder,
    metrics: &kobo_sdk::DisplayMetrics,
    typing: bool,
) -> bool {
    let screen = builder.build();
    let layout = screen.layout_with(metrics, &kobo_sdk::Chrome::measuring(true));
    let required = if typing { "kb.enter" } else { "browser-more" };
    layout
        .rect_of_action(kobo_sdk::action_id(required))
        .is_some()
        && kobo_web_layout::fits(&screen, metrics)
}

/// Measure the address slot, position indicator and transport controls
/// together so the paginator reserves exactly the space used on screen.
pub(crate) fn reader_page_fits(
    title: &str,
    address: &str,
    pieces: &[kobo_web_layout::Piece],
    metrics: &kobo_sdk::DisplayMetrics,
    scale: Option<kobo_ui::TextScale>,
) -> bool {
    let frame = |content: &[kobo_web_layout::Piece]| {
        toolbar(
            kobo_web_layout::page_screen_with_address(
                title,
                content,
                998,
                Some(999),
                Some(false),
                metrics,
                Some(address),
            ),
            100,
            false,
        )
        .build()
        .with_text_scale(scale)
    };
    page_fits(&frame(pieces), pieces, metrics, |piece| {
        frame(std::slice::from_ref(piece))
    })
}

/// Fit the final browser frame, including picture-alone size guarantees.
pub(crate) fn page_fits(
    screen: &kobo_sdk::Screen,
    pieces: &[kobo_web_layout::Piece],
    metrics: &kobo_sdk::DisplayMetrics,
    alone: impl Fn(&kobo_web_layout::Piece) -> kobo_sdk::Screen,
) -> bool {
    if !kobo_web_layout::fits(screen, metrics) {
        return false;
    }
    pieces.iter().all(|piece| {
        let kobo_web_layout::Piece::Picture { image, .. } = piece else {
            return true;
        };
        let handle = kobo_web_layout::picture_handle(*image);
        let size = |screen: &kobo_sdk::Screen| {
            kobo_web_layout::picture_box(screen, metrics, handle).map(|(_, h)| h)
        };
        match (size(screen), size(&alone(piece))) {
            (Some(drawn), Some(whole)) => drawn >= whole,
            _ => false,
        }
    })
}
