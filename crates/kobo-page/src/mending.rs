//! Rules of our own, mostly for single sites, where a page expects of a browser
//! what this one does not do and shows an error or nothing in place of what is
//! there. All of them are here, so that it is easy to see which there are and to
//! take one away when it is not needed any more.

/// The room that a page keeps for an advertisement. Those are left out, or
/// refused by a frame of another site, and half a screen would stay empty. The
/// name is the one that the most common script for them asks for. What does
/// come into such a box makes it as high as it needs.
pub const EVERYWHERE: &str = "
    [id^=div-gpt-ad] { min-height: 0 !important; height: auto !important }
";

/// A site and the styles that are added to its pages. They are as strong as
/// those of the browser itself, so only what is `!important` in them holds
/// against the page.
pub struct Site {
    /// How the addresses of its pages begin.
    starts: &'static [&'static str],
    pub sheet: &'static str,
}

/// The player says that no video can be played, puts the video out of sight and
/// shows buttons that do nothing. In its place the picture of the video is
/// seen, with the button that every video has here: see [`crate::film`].
///
/// A program that plays what scripts put together has no need of it, and there
/// it would take away the player's own buttons.
#[cfg(not(feature = "streams"))]
const YOUTUBE: Site = Site {
    starts: &["https://www.youtube.com/", "https://m.youtube.com/"],
    sheet: "
        .html5-video-player > :not(.html5-video-container) { display: none !important }
        .html5-video-container { height: 100% !important }
        .html5-main-video { left: 0 !important; top: 0 !important;
            width: 100% !important; height: 100% !important }
    ",
};

/// Around each place for an advertisement stands a grey box, with a word over
/// it and as high as a third of the screen. It is seen when something comes.
const NEW_YORK_TIMES: Site = Site {
    starts: &["https://www.nytimes.com/"],
    sheet: "
        :has(> [data-testid=StandardAd]):not(:has(iframe)) { display: none !important }
    ",
};
const ALL: &[Site] = &[
    #[cfg(not(feature = "streams"))]
    YOUTUBE,
    NEW_YORK_TIMES,
];

/// What there is for the page with this address, by its number in the list.
pub fn of(address: &str) -> Option<(usize, &'static Site)> {
    let is_its = |s: &Site| s.starts.iter().any(|x| address.starts_with(x));
    ALL.iter().enumerate().find(|(_, s)| is_its(s))
}

#[cfg(test)]
mod tests {
    use crate::{net::Offline, LivePage, Options};

    #[test]
    fn room_that_is_kept_for_an_advertisement_closes_when_none_is_there() {
        let options = Options {
            fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
        p.read(
            "<style>.slot { min-height: 330px }</style>
             <div class=slot id=div-gpt-ad-1><div></div></div>
             <div class=slot id=div-gpt-ad-2 style='height: 9px'><p style='height: 50px; margin: 0'>
             </p></div><div class=slot id=other></div>",
        );
        p.end();
        let code = "['div-gpt-ad-1', 'div-gpt-ad-2', 'other']
            .map(i => document.getElementById(i).offsetHeight).join()";
        assert_eq!(p.eval(code).unwrap(), "0,50,330");
    }

    #[test]
    fn the_buttons_of_a_player_are_left_where_films_are_shown() {
        let options = Options {
            fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new(
            "https://www.youtube.com/watch?v=a",
            options,
            Box::new(Offline::new()),
        );
        p.read("<div class=html5-video-player><div id=bar style='height: 40px'></div></div>");
        p.end();
        let shown = if cfg!(feature = "streams") { "40" } else { "0" };
        assert_eq!(
            p.eval("document.getElementById('bar').offsetHeight")
                .unwrap(),
            shown
        );
    }

    #[test]
    fn a_box_around_an_advertisement_is_seen_once_there_is_one() {
        let options = Options {
            fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new(
            "https://www.nytimes.com/",
            options,
            Box::new(Offline::new()),
        );
        p.read(
            "<div id=box style='min-height: 280px'><div data-testid=StandardAd><p>Advertisement</p>
             <div id=dfp-ad-top></div></div></div><p id=news>News",
        );
        p.end();
        let high = "document.getElementById('box').offsetHeight";
        assert_eq!(p.eval(high).unwrap(), "0");
        p.eval("document.getElementById('dfp-ad-top').append(document.createElement('iframe'))")
            .unwrap();
        assert_eq!(p.eval(high).unwrap(), "280");
    }
}
