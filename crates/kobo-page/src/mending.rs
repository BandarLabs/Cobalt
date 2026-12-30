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

/// Boxes for advertisements by the names that pages give them, for a program
/// that lets none through.
///
/// A name has to begin a word, as `ad-slot` also ends that of a thing to
/// upload with. One that has a heading, a form or a film in it is no such box
/// but something around the page that is called after one.
pub fn ads() -> String {
    const NAMES: [&str; 17] = [
        "ad-slot",
        "ad_slot",
        "adslot",
        "AdSlot",
        "ad-container",
        "ad-wrapper",
        "ad-unit",
        "ad-banner",
        "ad-placeholder",
        "ad-leaderboard",
        "ads-container",
        "ads-wrapper",
        "top-banner-ad",
        "advert-",
        "advertisement",
        "adsbygoogle",
        "dfp-ad",
    ];
    const OTHERS: [&str; 11] = [
        "[id^=google_ads_]",
        "[id^=div-gpt-ad]",
        "[id^=ad-slot]",
        "[id^=taboola-]",
        "[data-ad-slot]",
        "[data-ad-unit]",
        "[data-google-query-id]",
        "[data-component=ad-slot]",
        "[data-testid=ad-unit]",
        "[data-concert]",
        "amp-ad",
    ];
    let names = NAMES.map(|n| format!("[class^=\"{n}\"], [class*=\" {n}\"]"));
    let names = names.join(", ");
    let holds = "h1, h2, h3, main, article, form, video, iframe[allowfullscreen]";
    let not = "html, body, main, article, form, video, input, button, a, h1, h2, h3";
    // Every element of every page is held against these. Each kind stands alone,
    // so that one without such an attribute is passed over at once, and most
    // classes are left at the first look, as all the names have these letters.
    let classes = format!(":is([class*=ad], [class*=Ad]):is({names})");
    let all = std::iter::once(classes).chain(OTHERS.map(String::from));
    let all: Vec<String> = all
        .map(|one| format!("{one}:not({not}):not(:has({holds}))"))
        .collect();
    format!("{} {{ display: none !important }}", all.join(", "))
}

/// A site and the styles that are added to its pages. They are as strong as
/// those of the browser itself, so only what is `!important` in them holds
/// against the page.
pub struct Site {
    /// How the addresses of its pages begin.
    starts: &'static [&'static str],
    pub sheet: &'static str,
    pub ads: &'static str,
}

/// The player says that no video can be played, puts the video out of sight and
/// shows buttons that do nothing. In its place the picture of the video is
/// seen, with the button that every video has here: see [`crate::film`].
///
/// A program that plays what scripts put together has no need of it, and there
/// it would take away the player's own buttons.
const YOUTUBE: Site = Site {
    starts: &[
        "https://www.youtube.com/",
        "https://youtube.com/",
        "https://m.youtube.com/",
        "https://music.youtube.com/",
        "https://www.youtube-nocookie.com/",
    ],
    // Keep the player, progress bar, captions and skip controls intact.
    ads: "
        ytd-ad-slot-renderer, ytm-ad-slot-renderer, ytd-promoted-video-renderer,
        ytd-promoted-sparkles-web-renderer, ytd-display-ad-renderer,
        ytd-in-feed-ad-layout-renderer, ytd-companion-slot-renderer,
        ytd-action-companion-ad-renderer, ytm-promoted-sparkles-web-renderer,
        ytm-companion-slot-renderer, #player-ads, #masthead-ad {
            display: none !important
        }
    ",
    #[cfg(feature = "streams")]
    sheet: "",
    #[cfg(not(feature = "streams"))]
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
    ads: "",
    sheet: "
        :has(> [data-testid=StandardAd]):not(:has(iframe)) { display: none !important }
    ",
};
const ALL: &[Site] = &[YOUTUBE, NEW_YORK_TIMES];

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
    fn youtube_sponsored_cards_follow_the_switch_and_the_site() {
        let heights = |url, closes_ads| {
            let options = Options {
                fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
                closes_ads,
                ..Options::default()
            };
            let mut p = LivePage::new(url, options, Box::new(Offline::new()));
            p.read(
                "<style>body > * {display:block; height:20px}</style>
                <ytd-ad-slot-renderer></ytd-ad-slot-renderer>
                <div id=player-ads></div><div id=movie_player></div>
                <ytd-video-renderer></ytd-video-renderer>",
            );
            p.end();
            p.eval(
                "document.body.append(document.createElement('ytm-ad-slot-renderer'));
                 Array.from(document.body.children, n => n.offsetHeight).join()",
            )
            .unwrap()
        };
        for url in [
            "https://www.youtube.com/watch?v=a",
            "https://m.youtube.com/",
        ] {
            assert_eq!(heights(url, true), "0,0,20,20,0");
            assert_eq!(heights(url, false), "20,20,20,20,20");
        }
        assert_eq!(
            heights("https://www.youtube.com.example/", true),
            "20,20,20,20,20"
        );
    }

    #[test]
    fn boxes_for_advertisements_are_closed_where_none_come() {
        let look = |closes_ads| {
            let options = Options {
                fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
                closes_ads,
                ..Options::default()
            };
            let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
            p.read(
                "<style>div { height: 9px }</style>
                 <div class='ad-slot-header__wrapper'><p>Advertisement</p></div>
                 <div class='x ad-container'></div><div data-ad-slot=1></div>
                 <div class='AdSlot-styles__Box-sc-1'></div>
                 <div class='upload-slot load-slot'></div><div class='head-container'></div>
                 <div class='ad-wrapper'><h2>News</h2></div><div class='adsorption'></div>",
            );
            p.end();
            let code =
                "[...document.querySelectorAll('body > div')].map(e => e.offsetHeight).join()";
            p.eval(code).unwrap()
        };
        assert_eq!(look(true), "0,0,0,0,9,9,9,9");
        assert_eq!(look(false), "9,9,9,9,9,9,9,9");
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
