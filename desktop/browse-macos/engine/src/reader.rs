//! Reader mode: only the article of a page. Which words those are is found by
//! the same code as in Browse on the Kobo, from the page as its scripts have
//! left it.

use kobo_article::{draft, Refusal};

/// How the article stands in a window, which is wider than a book. The rest of
/// its style is that of the book.
const AROUND: &str = "
html { background: #fbfaf7; color: #1c1c1c; }
body { font: 20px/1.6 Georgia, serif; max-width: 34em; margin: 0 auto; padding: 3.5em 1.5em 6em; }
p { margin-bottom: 1em; }
h2, h3, h4 { line-height: 1.25; margin: 1.6em 0 0.5em; }
pre { overflow-x: auto; }
a { color: inherit; text-decoration-color: #999; }
</style>";

/// The article of a page as a page, or why there is none.
pub fn article(html: &str, url: &str) -> Result<String, String> {
    match draft(html, url) {
        Ok(d) => Ok(d.as_page().replacen("</style>", AROUND, 1)),
        Err(Refusal::NotAnArticle | Refusal::MostlyLeftOut) => {
            Err("There is no article on this page.".into())
        }
        Err(Refusal::Paywalled) => Err("This page only has the start of the article.".into()),
        Err(other) => Err(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_article_is_left_and_its_pictures_stay_where_they_are() {
        let words = "The tide went out before dawn and left the boats on the sand. ".repeat(8);
        let html = format!(
            "<!DOCTYPE html><title>The tide</title><nav><a href=/a>Menu</a></nav><main><article>\
             <h1>The tide</h1><p>{words}</p><figure><img src=/tide.jpg width=900 height=600></figure>\
             <p>{words}</p><p>{words}</p></article></main><footer>Sign up now</footer>"
        );
        let page = article(&html, "https://example.org/news/tide").expect("an article");
        assert!(page.contains("left the boats"), "{page}");
        assert!(page.contains("https://example.org/tide.jpg"), "{page}");
        assert!(
            !page.contains("Menu") && !page.contains("Sign up"),
            "{page}"
        );
        assert!(page.contains("max-width: 34em"));
    }
    #[test]
    fn a_page_with_nothing_to_read_says_so() {
        let html = "<!DOCTYPE html><title>Shop</title><a href=/1>One</a> <a href=/2>Two</a>";
        let why = article(html, "https://example.org/").expect_err("none");
        assert_eq!(why, "There is no article on this page.");
    }
}
