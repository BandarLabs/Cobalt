//! Turning a feed into stories for the brief.

use crate::{clean, over_tls, Story, STORIES};
use kobo_feed::{feed, head, whole};

/// How much of a feed is asked for.
///
/// The runtime refuses an answer larger than the request allowed rather than
/// cutting it short, and a feed that carries its articles whole runs past a
/// megabyte, so the request allows the most the runtime will carry and the
/// cut to [`FEED_BYTES`] is made here.
pub const FETCH_BYTES: u32 = 4 * 1024 * 1024;

/// How much of a feed is read. The newest dozen articles fit in this many
/// times over, and the whole of it is parsed in one go on one slow core.
const FEED_BYTES: usize = 512 * 1024;

/// The most of an article with no address of its own that is written into the
/// brief. Such an article lives in the brief itself, beside eleven others.
const LINKLESS_BYTES: usize = 16 * 1024;

/// A feed cut to what is read of it, or nothing when the bytes are not one.
pub fn read(bytes: Vec<u8>) -> Option<feed::Feed> {
    feed::parse(&feed::within(bytes, FEED_BYTES)?)
}

/// A number for a story that came without one.
///
/// Stories are kept on the device under a number, because those of the lists
/// have one and every version has read them back as digits. The top bit is
/// set so that none of these can be mistaken for an item of a list.
fn number(address: &str) -> String {
    let hash = address
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    (hash | (1 << 63)).to_string()
}

/// The newest stories of a feed, with the article itself where the feed
/// carries it whole.
///
/// A feed that gives a sentence and a link gets its page fetched like any
/// other story. One that gives the article has already sent everything, and
/// asking its site for the page again would cost the radio twice and lose the
/// article on a site that turns readers away.
///
/// In a feed that carries most of its articles whole, the ones it does not
/// come last. They are what such a feed sends for a slide show or a film,
/// and the page behind one has nothing to read on it either.
pub fn stories(
    parsed: &feed::Feed,
    address: &str,
    name: &str,
    now: Option<kobo_sdk::clock::Snapshot>,
) -> Vec<Story> {
    let home = whole::Home {
        feed: address,
        site: &parsed.site,
    };
    let mut found: Vec<Story> = parsed
        .items
        .iter()
        .filter_map(|item| story(item, home, name, now))
        .take(STORIES)
        .collect();
    let whole = found.iter().filter(|story| !story.body.is_empty()).count();
    if whole * 2 > found.len() {
        found.sort_by_key(|story| story.body.is_empty());
    }
    found
}

/// Plain text as markup, a paragraph to a line.
fn paragraphs(text: &str) -> String {
    let mut markup = String::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        markup.push_str("<p>");
        markup.push_str(&feed::escape_html(line));
        markup.push_str("</p>");
    }
    markup
}

fn story(
    item: &feed::Item,
    home: whole::Home<'_>,
    name: &str,
    now: Option<kobo_sdk::clock::Snapshot>,
) -> Option<Story> {
    let title = clean(item.title.trim());
    if title.is_empty() {
        return None;
    }
    let url = over_tls(&clean(item.link.trim()));
    let linked = url.starts_with("https://");
    // Judged by the address it will be fetched from: a plain `http` link can
    // be followed once it is asked for over TLS, and its teaser is still one.
    let item = &feed::Item {
        link: url.clone(),
        ..item.clone()
    };
    // Some feeds give the article as plain text, which the reader is handed
    // as the paragraphs it is.
    let markup = if item.html.trim().is_empty() {
        paragraphs(&item.body)
    } else {
        kobo_html::article::main_content(&item.html)
    };
    let carried = if markup.is_empty() || (linked && whole::is_teaser(item, home)) {
        String::new()
    } else {
        head::headed(&item.title, &head::head(item, now), &markup)
    };
    if !linked && (carried.is_empty() || carried.len() > LINKLESS_BYTES) {
        return None;
    }
    let (url, text, body) = if linked {
        (url, String::new(), carried)
    } else {
        (String::new(), clean(&carried), String::new())
    };
    Some(Story {
        // Without an address, a story is told by its feed, its day and what
        // it says: a feed may call every one of them "Daily update".
        id: number(&if linked {
            url.clone()
        } else {
            [home.feed, &item.title, &item.stamp, &item.body].join("\n")
        }),
        title,
        site: clean(name),
        url,
        text,
        from: clean(name),
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::{number, read, stories};

    fn feed(items: &str) -> Vec<u8> {
        format!(
            "<rss version=\"2.0\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\">\
             <channel><title>The Tide Letter</title><link>https://tide.example/</link>\
             {items}</channel></rss>"
        )
        .into_bytes()
    }

    #[test]
    fn an_article_the_feed_carries_is_not_asked_for_again_and_a_teaser_is() {
        let whole = "word ".repeat(300);
        let parsed = read(feed(&format!(
            "<item><title>Whole</title><link>https://tide.example/whole</link>\
             <content:encoded>&lt;p&gt;{whole}&lt;/p&gt;</content:encoded></item>\
             <item><title>Teaser</title><link>http://tide.example/teaser</link>\
             <description>A sentence.</description></item>"
        )))
        .expect("the feed was not read");
        let found = stories(
            &parsed,
            "https://tide.example/feed",
            "The Tide Letter",
            None,
        );
        assert_eq!(found.len(), 2);
        assert!(found[0].body.contains("word word"));
        assert!(
            found[0].body.contains("<h1>Whole</h1>"),
            "{}",
            found[0].body
        );
        assert_eq!(found[1].url, "https://tide.example/teaser");
        assert!(found[1].body.is_empty());
        assert!(found.iter().all(|story| story.from == "The Tide Letter"));
    }

    #[test]
    fn a_feed_of_plain_text_is_read_like_any_other() {
        let whole = "word ".repeat(300);
        let parsed = read(
            format!(
                r#"{{"version":"https://jsonfeed.org/version/1.1","title":"Tide","items":[
                {{"id":"1","url":"https://tide.example/1","title":"Whole","content_text":"{whole}"}},
                {{"id":"2","title":"A note","content_text":"High <water>\nat six."}}]}}"#
            )
            .into_bytes(),
        )
        .expect("the feed was not read");
        let found = stories(&parsed, "https://tide.example/feed", "Tide", None);
        assert_eq!(found.len(), 2);
        assert!(found[0].body.contains("<p>word word"), "{}", found[0].body);
        let note = &found[1].text;
        assert!(note.contains("High &lt;water&gt;</p><p>at six."), "{note}");
    }

    #[test]
    fn stories_with_one_title_and_no_address_are_told_apart() {
        let notes = "<item><title>Daily update</title><description>High water at six.\
             </description></item><item><title>Daily update</title>\
             <description>High water at seven.</description></item>";
        let parsed = read(feed(notes)).unwrap();
        let ids = |address| -> Vec<String> {
            stories(&parsed, address, "Tide", None)
                .into_iter()
                .map(|story| story.id)
                .collect()
        };
        let here = ids("https://tide.example/feed");
        assert_eq!(here.len(), 2);
        assert_ne!(here[0], here[1]);
        assert_eq!(
            here,
            ids("https://tide.example/feed"),
            "the same every time"
        );
        assert_ne!(here[0], ids("https://other.example/feed")[0]);
    }

    #[test]
    fn an_article_with_no_address_is_read_from_the_brief_and_an_empty_one_is_left_out() {
        let parsed = read(feed(
            "<item><title>A note</title><description>&lt;p&gt;High water at six.&lt;/p&gt;\
             </description></item><item><title>Nothing</title></item>",
        ))
        .unwrap();
        let found = stories(&parsed, "https://tide.example/feed", "Tide", None);
        assert_eq!(found.len(), 1);
        assert!(found[0].url.is_empty());
        assert!(found[0].text.contains("High water at six."));
    }

    #[test]
    fn a_feed_story_is_numbered_by_its_address_and_never_like_a_list_item() {
        let one = number("https://tide.example/a");
        assert_eq!(one, number("https://tide.example/a"));
        assert_ne!(one, number("https://tide.example/b"));
        assert!(one.parse::<u64>().unwrap() > 1 << 62);
    }

    #[test]
    fn a_stub_in_a_feed_of_whole_articles_comes_after_them() {
        let whole = "word ".repeat(300);
        let item = |title: &str, body: &str| {
            format!(
                "<item><title>{title}</title><link>https://tide.example/{title}</link>\
                 <description>{body}</description></item>"
            )
        };
        let titles = |items: &str| -> Vec<String> {
            stories(
                &read(feed(items)).unwrap(),
                "https://tide.example/feed",
                "Tide",
                None,
            )
            .into_iter()
            .map(|story| story.title)
            .collect()
        };
        let (stub, one, two) = (
            item("stub", "Film."),
            item("one", &whole),
            item("two", &whole),
        );
        assert_eq!(titles(&format!("{stub}{one}{two}")), ["one", "two", "stub"]);
        // Where teasers are the rule, the feed's own order is the news.
        let other = item("other", "Also short.");
        assert_eq!(
            titles(&format!("{stub}{one}{other}")),
            ["stub", "one", "other"]
        );
    }

    #[test]
    fn a_page_is_not_a_feed() {
        assert!(read(b"<html><body>Tide</body></html>".to_vec()).is_none());
    }
}
