//! Measured catalog pages preserve the server's original action identities.
use super::{Context, Credential, Glyph, Panels, Screen, ScreenBuilder, Task, MAX_IMAGE};
use kobo_bookview::covers::{Cover, Source};
use kobo_opds::{ImageSource, Publication};
use kobo_sdk::{Tile, TileShape};

/// One thing to tap: a section, or a volume by its place in the feed.
pub(super) struct Row {
    pub action: String,
    title: String,
    summary: String,
    volume: Option<usize>,
}

pub(super) fn preview(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut short: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        short.push('…');
    }
    short
}

impl Panels {
    pub(super) fn follow_catalog(&mut self, context: &mut Context, url: String) {
        if self.history.len() >= 16 {
            self.notice = Some("Go back before opening another library page.".into());
            return;
        }
        if let Some(feed) = self.catalog.take() {
            self.history.push((
                self.catalog_url.clone(),
                feed,
                self.catalog_page,
                self.catalog_before,
                self.query.clone(),
            ));
        }
        self.catalog_before = 0;
        self.query.clear();
        self.fetch_catalog(context, url);
    }

    pub(super) fn catalog_rows(&self) -> Vec<Row> {
        let Some(feed) = &self.catalog else {
            return Vec::new();
        };
        let query = self.query.to_lowercase();
        let matches = |title: &str| query.is_empty() || title.to_lowercase().contains(&query);
        feed.navigation
            .iter()
            .enumerate()
            .filter(|(_, item)| matches(&item.title))
            .map(|(index, item)| Row {
                action: format!("section-{index}"),
                title: preview(&item.title, 60),
                summary: preview(item.summary.as_deref().unwrap_or_default(), 80),
                volume: None,
            })
            .chain(
                feed.publications
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| matches(&item.title))
                    .map(|(index, item)| Row {
                        action: format!("volume-{index}"),
                        title: preview(&item.title, 60),
                        summary: preview(&item.authors.join(", "), 80),
                        volume: Some(index),
                    }),
            )
            .collect()
    }

    /// The volumes on the page of the library now on screen, each with the
    /// name its cover is held under.
    pub(super) fn volumes_on_screen(&self, context: &Context) -> Vec<(String, usize)> {
        let rows = self.catalog_rows();
        let pages = self.catalog_pages(context);
        let page = self.catalog_page.min(pages.len().saturating_sub(1));
        pages
            .get(page)
            .into_iter()
            .flatten()
            .filter_map(|&index| rows[index].volume)
            .map(|index| (self.cover_key(index), index))
            .collect()
    }

    fn cover_key(&self, index: usize) -> String {
        format!("{index} {}", self.catalog_url)
    }

    /// The small cover where the server offers one, since a whole page of
    /// them is fetched. The account goes only to the library's own server.
    pub(super) fn volume_cover(&self, publication: &Publication) -> Cover {
        let small = publication.images.iter().find(|image| image.thumbnail);
        let source = small
            .or_else(|| publication.cover())
            .and_then(|image| match &image.href {
                ImageSource::Inline { bytes, .. } => Some(Source::Bytes(bytes.clone())),
                ImageSource::Url(url) => {
                    kobo_opds::same_origin(&self.catalog_url, url).then(|| {
                        Source::Fetch(Task::Fetch {
                            url: url.clone(),
                            offset: 0,
                            max_bytes: MAX_IMAGE,
                            credential: Some(Credential::basic("komga")),
                            headers: Vec::new(),
                        })
                    })
                }
            });
        Cover {
            title: publication.title.clone(),
            author: publication.authors.first().cloned(),
            source,
        }
    }

    fn results_label(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if self.query.is_empty() {
            screen
        } else {
            screen.section("Search results")
        }
    }

    /// Turns a page of the library. Past the last one is the server's next
    /// page of results, which takes the place of this one, so that Back still
    /// leads to the section it came from however far somebody has read.
    pub(super) fn turn_catalog(&mut self, context: &mut Context, forward: bool) {
        let last = self.catalog_pages(context).len().saturating_sub(1);
        let shown = self.catalog_page.min(last);
        let inside = if forward {
            (shown < last).then(|| shown + 1)
        } else {
            shown.checked_sub(1)
        };
        if let Some(page) = inside {
            self.catalog_page = page;
        } else if let Some(url) = self.catalog_link(forward) {
            self.query.clear();
            self.fetch_catalog(context, url);
            if forward {
                self.catalog_before += last + 1;
            } else {
                self.catalog_page = usize::MAX;
            }
        }
    }

    pub(super) fn catalog_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let rows = self.catalog_rows();
        let sections = rows.iter().filter(|row| row.volume.is_none()).count();
        let measured = rows[..sections]
            .iter()
            .map(|row| (row.title.as_str(), row.summary.as_str(), ""))
            .collect::<Vec<_>>();
        let mut pages = context.paginate_rows_below_section(
            &measured,
            true,
            kobo_sdk::Position::AtTheFoot,
            self.notice.as_deref(),
        );
        // Sections are a list and volumes are covers, and a page holds one
        // kind or the other.
        let above = self
            .results_label(
                self.with_notice(ScreenBuilder::new("panels-measure").top_bar("Library")),
            )
            .build();
        let volumes = rows.len() - sections;
        pages.extend(
            context
                .paginate_tiles_under(volumes, TileShape::Portrait, false, &above)
                .into_iter()
                .map(|page| page.into_iter().map(|index| index + sections).collect()),
        );
        pages.retain(|page| !page.is_empty());
        pages
    }

    pub(super) fn catalog_screen(&self, context: &Context) -> Screen {
        let title = self
            .catalog
            .as_ref()
            .and_then(|feed| feed.title.as_deref())
            .unwrap_or("Home library");
        let mut base = ScreenBuilder::new("panels-catalog")
            .top_bar(preview(title, 60))
            .owns_back(true);
        if self.catalog.is_some() {
            base = base.top_bar_glyph("search", "Search", Glyph::Search);
        }
        let screen = self.with_notice(base);
        if self.catalog.is_none() {
            return if self.notice.is_some() {
                screen
                    .splash(
                        Some(Glyph::Reader),
                        "Library unavailable",
                        "Return to Browse to check the server address and account details.",
                    )
                    .primary_button("retry-catalog", "Try again")
                    .build()
            } else {
                screen.activity("Opening library", None).build()
            };
        }
        let rows = self.catalog_rows();
        if rows.is_empty() {
            let screen = screen.splash(
                Some(Glyph::Reader),
                if self.query.is_empty() {
                    "No comics here yet"
                } else {
                    "No matching titles"
                },
                if self.query.is_empty() {
                    "Try another section of your library."
                } else {
                    "Search with fewer words or return to your library."
                },
            );
            // The server may have more behind results with nothing in them.
            return if self.catalog_before > 0 || self.catalog_link(true).is_some() {
                self.with_turns(screen, 0, 1).build()
            } else {
                screen.build()
            };
        }
        let pages = self.catalog_pages(context);
        let page = self.catalog_page.min(pages.len().saturating_sub(1));
        let screen = self.results_label(screen);
        let on_screen = || pages.get(page).into_iter().flatten().map(|&at| &rows[at]);
        let screen = if on_screen().any(|row| row.volume.is_some()) {
            screen.tile_grid(
                TileShape::Portrait,
                on_screen().map(|row| {
                    let picture = row
                        .volume
                        .and_then(|index| self.covers.picture(&self.cover_key(index)));
                    let summary = row.summary.clone();
                    let (action, title) = (row.action.clone(), row.title.clone());
                    (action, title, Glyph::Book, move |item: Tile| {
                        let item = item.with_subtitle(summary);
                        match picture {
                            Some(picture) => item.with_picture(picture),
                            None => item,
                        }
                    })
                }),
            )
        } else {
            screen.rows(on_screen().map(|row| {
                (
                    row.action.clone(),
                    row.title.clone(),
                    row.summary.clone(),
                    Glyph::Folder,
                )
            }))
        };
        self.with_turns(screen, page, pages.len()).build()
    }

    /// The arrows and the count, for screen `page` of the `pages` these results
    /// take up. Results that go on at the server count one screen more, since
    /// there is at least that, and the arrow to it is drawn only for a count.
    fn with_turns(&self, screen: ScreenBuilder, page: usize, pages: usize) -> ScreenBuilder {
        let total = self.catalog_before + pages + usize::from(self.catalog_link(true).is_some());
        screen
            .page_turns("catalog-page-back", "catalog-page-next")
            .page_position(
                u16::try_from(self.catalog_before + page + 1).unwrap_or(u16::MAX),
                u16::try_from(total).unwrap_or(u16::MAX),
            )
    }
}
