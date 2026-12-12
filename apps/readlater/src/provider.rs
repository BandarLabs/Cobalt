//! The reading services this application can read, and what each one needs.
//!
//! One queue, one reader and one offline copy serve all of them. A service
//! answers four questions: where its list and an article are, what a reply
//! means, and what a change to an article looks like on the way back. Which
//! tabs and controls it offers follows from what it can actually do.

use crate::entry::{Entry, Highlight, Tab};
use crate::{linkwarden, readeck, readwise, wallabag};
use kobo_sdk::{Task, UpdateMethod};

/// The largest reply an article or a list may be.
pub const MAX_REPLY: u32 = 512 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Provider {
    #[default]
    Wallabag,
    Linkwarden,
    Readeck,
    Readwise,
}

/// One change waiting for the service: an article archived, or starred
/// either way.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutboxKind {
    Archive,
    Star,
    Unstar,
}

impl OutboxKind {
    pub const fn encode(self) -> &'static str {
        match self {
            Self::Archive => "a",
            Self::Star => "s",
            Self::Unstar => "u",
        }
    }

    pub fn decode(tag: &str) -> Option<Self> {
        match tag {
            "a" => Some(Self::Archive),
            "s" => Some(Self::Star),
            "u" => Some(Self::Unstar),
            _ => None,
        }
    }
}

impl Provider {
    /// Every service the first-run screen offers, in the order it offers them.
    pub const ALL: [Self; 4] = [
        Self::Wallabag,
        Self::Linkwarden,
        Self::Readeck,
        Self::Readwise,
    ];

    /// Where this service's own address and unsent changes are kept.
    pub const fn index(self) -> usize {
        match self {
            Self::Wallabag => 0,
            Self::Linkwarden => 1,
            Self::Readeck => 2,
            Self::Readwise => 3,
        }
    }

    /// The name the choice is saved under.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Wallabag => "wallabag",
            Self::Linkwarden => "linkwarden",
            Self::Readeck => "readeck",
            Self::Readwise => "readwise",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.key() == key.trim())
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Wallabag => "Wallabag",
            Self::Linkwarden => "Linkwarden",
            Self::Readeck => "Readeck",
            Self::Readwise => "Readwise Reader",
        }
    }

    /// The credential name the runtime knows this service's key by.
    pub const fn credential(self) -> &'static str {
        self.key()
    }

    /// Whether the owner types the address of their own server.
    pub const fn needs_server(self) -> bool {
        !matches!(self, Self::Readwise)
    }

    /// The example address under the field, for the services that have one.
    pub const fn server_hint(self) -> &'static str {
        match self {
            Self::Linkwarden => "https://linkwarden.example",
            Self::Readeck => "https://readeck.example",
            _ => "https://wallabag.example",
        }
    }

    /// The tabs this service has something to show in.
    pub const fn tabs(self) -> &'static [Tab] {
        match self {
            Self::Linkwarden => &[Tab::Unread, Tab::Starred],
            Self::Readwise => &[Tab::Unread, Tab::Later, Tab::Starred, Tab::Archive],
            Self::Wallabag | Self::Readeck => &[Tab::Unread, Tab::Starred, Tab::Archive],
        }
    }

    /// What a tab is called here: Readwise Reader keeps its inbox, its Later
    /// and its shortlist apart, and calls them by those names.
    pub const fn tab_label(self, tab: Tab) -> &'static str {
        match (self, tab) {
            (Self::Readwise, Tab::Unread) => "Inbox",
            (Self::Readwise, Tab::Starred) => "Shortlist",
            (_, Tab::Unread) => "Unread",
            (_, Tab::Starred) => "Starred",
            (_, Tab::Archive) => "Archive",
            // Readwise keeps this place apart from its inbox and calls it
            // Later; so does every other service here.
            (_, Tab::Later) => "Later",
        }
    }

    /// Where this service's keys are made, said under the field.
    pub const fn token_guidance(self) -> &'static str {
        match self {
            Self::Wallabag => {
                "Your Wallabag password, or an API client's secret, is entered on your computer."
            }
            Self::Linkwarden => {
                "Your Linkwarden access token. Make one on your server under Settings, Access Tokens."
            }
            Self::Readeck => {
                "Your Readeck API token. Make one on your server under Profile, API tokens."
            }
            Self::Readwise => {
                "Type Token, a space, then the access token from readwise.io/access_token. Readwise wants the word Token in front of the key."
            }
        }
    }

    /// The page a phone can open to make the key, and what it says.
    pub const fn key_page(self) -> (&'static str, &'static str) {
        match self {
            Self::Wallabag => (
                "/developer",
                "Opens the page that makes a Wallabag API client.",
            ),
            Self::Linkwarden => (
                "/settings/access-tokens",
                "Opens the API token page on your Linkwarden server.",
            ),
            Self::Readeck => (
                "/profile/tokens",
                "Opens the API token page on your Readeck server.",
            ),
            Self::Readwise => (
                "https://readwise.io/access_token",
                "Opens the page where your Readwise token is made.",
            ),
        }
    }

    /// The computer command that sets this account up, where there is one.
    pub const fn computer_command(self) -> Option<&'static str> {
        match self {
            Self::Wallabag => Some("kobo connect readlater"),
            _ => None,
        }
    }

    /// The fix for an account problem, said where the owner will read it.
    pub const fn account_fix(self) -> &'static str {
        match self {
            Self::Wallabag => "Run kobo connect readlater on your computer.",
            Self::Linkwarden => "Add your Linkwarden token in Settings.",
            Self::Readeck => "Add your Readeck token in Settings.",
            Self::Readwise => "Add your Readwise token in Settings.",
        }
    }

    /// Whether this service keeps a star the reader can set.
    ///
    /// Readwise Reader has no star of its own: its Shortlist is one of its
    /// places, so putting a document there, or taking it out again, moves the
    /// document. The queue shows what is in the Shortlist and leaves where a
    /// document lives to Reader.
    pub const fn can_star(self) -> bool {
        matches!(self, Self::Wallabag | Self::Readeck)
    }

    /// Whether this service has an archive the reader can move an article to.
    pub const fn can_archive(self) -> bool {
        !matches!(self, Self::Linkwarden)
    }

    /// Whether this service reports the highlights an owner made.
    pub const fn has_highlights(self) -> bool {
        matches!(self, Self::Readwise)
    }

    /// The reading list for one tab.
    pub fn queue_url(self, server: &str, depth: u16, tab: Tab) -> String {
        match self {
            Self::Wallabag => wallabag::queue_url(server, depth, tab),
            Self::Linkwarden => linkwarden::list_url(server),
            Self::Readeck => readeck::list_url(server, tab),
            Self::Readwise => readwise::list_url(tab),
        }
    }

    /// The articles in one reply, filed under the tab it was asked for.
    pub fn parse_queue(self, tab: Tab, bytes: &[u8]) -> Option<Vec<Entry>> {
        let entries = match self {
            Self::Wallabag => wallabag::parse_entries(bytes, tab),
            Self::Linkwarden => linkwarden::parse_links(bytes, tab),
            Self::Readeck => readeck::parse_bookmarks(bytes, tab),
            Self::Readwise => readwise::parse_documents(bytes, tab),
        }?;
        // Linkwarden has no archive and one flag, so its Starred tab is the
        // pinned links out of the same search.
        Some(match (self, tab) {
            (Self::Linkwarden, Tab::Starred) => {
                entries.into_iter().filter(|entry| entry.starred).collect()
            }
            _ => entries,
        })
    }

    /// Where one article's text is.
    ///
    /// Every service here keeps the text apart from its list. Readwise is the
    /// one that has to: fifty documents with their extracted HTML do not fit
    /// in one reply, so its list is read without the text and the document is
    /// fetched when the owner opens it.
    pub fn article_url(self, server: &str, id: &str) -> String {
        match self {
            Self::Wallabag => wallabag::entry_url(server, id),
            Self::Linkwarden => linkwarden::article_url(server, id),
            Self::Readeck => readeck::article_url(server, id),
            Self::Readwise => readwise::document_url(id),
        }
    }

    /// The text of one article, from the reply to [`Self::article_url`].
    pub fn parse_article(self, bytes: &[u8]) -> Option<String> {
        match self {
            Self::Wallabag => wallabag::parse_entry_document(bytes).map(|entry| entry.content),
            Self::Linkwarden => linkwarden::parse_article(bytes),
            Self::Readeck => readeck::parse_article(bytes),
            Self::Readwise => readwise::parse_article(bytes),
        }
    }

    /// The request that tells this service about one queued change, or
    /// `None` where the service is read-only here.
    pub fn write(self, server: &str, id: &str, kind: OutboxKind) -> Option<Task> {
        let (url, body) = match (self, kind) {
            (Self::Wallabag, OutboxKind::Archive) => (
                wallabag::entry_url(server, id),
                wallabag::archive_body(true),
            ),
            (Self::Wallabag, OutboxKind::Star) => {
                (wallabag::entry_url(server, id), wallabag::star_body(true))
            }
            (Self::Wallabag, OutboxKind::Unstar) => {
                (wallabag::entry_url(server, id), wallabag::star_body(false))
            }
            (Self::Readeck, OutboxKind::Archive) => {
                (readeck::bookmark_url(server, id), readeck::archive_body())
            }
            (Self::Readeck, OutboxKind::Star) => {
                (readeck::bookmark_url(server, id), readeck::mark_body(true))
            }
            (Self::Readeck, OutboxKind::Unstar) => {
                (readeck::bookmark_url(server, id), readeck::mark_body(false))
            }
            (Self::Readwise, OutboxKind::Archive) => {
                (readwise::update_url(id), readwise::location_body("archive"))
            }
            // Reader's Shortlist is a place, not a flag: there is nothing to
            // set without moving the document, so the queue moves nothing.
            (Self::Readwise | Self::Linkwarden, _) => return None,
        };
        Some(Task::Update {
            method: UpdateMethod::Patch,
            url,
            body,
            content_type: "application/json".to_owned(),
            credential: Some(crate::credential_for(self)),
            headers: Vec::new(),
            max_bytes: MAX_REPLY,
        })
    }

    /// Where this service's highlights are, for the one that reports them.
    pub fn highlights_url(self) -> Option<String> {
        self.has_highlights().then(readwise::highlights_url)
    }

    pub fn parse_highlights(self, bytes: &[u8]) -> Option<Vec<Highlight>> {
        if self.has_highlights() {
            readwise::parse_highlights(bytes)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_service_is_named_once_and_reads_back() {
        for (index, provider) in Provider::ALL.into_iter().enumerate() {
            assert_eq!(Provider::parse(provider.key()), Some(provider));
            assert_eq!(provider.credential(), provider.key());
            assert!(!provider.name().is_empty());
            assert_eq!(provider.index(), index);
        }
        assert_eq!(Provider::parse(" wallabag "), Some(Provider::Wallabag));
        assert_eq!(Provider::parse("instapaper"), None);
    }

    #[test]
    fn a_service_offers_only_the_tabs_and_controls_it_can_fill() {
        assert_eq!(Provider::Linkwarden.tabs(), &[Tab::Unread, Tab::Starred]);
        assert_eq!(
            Provider::Readwise.tabs(),
            &[Tab::Unread, Tab::Later, Tab::Starred, Tab::Archive]
        );
        assert!(!Provider::Linkwarden.can_archive());
        assert!(!Provider::Linkwarden.can_star());
        // A star is a place in Reader, so the queue does not offer one.
        assert!(!Provider::Readwise.can_star());
        for provider in [Provider::Wallabag, Provider::Readeck] {
            assert!(provider.can_archive());
            assert!(provider.can_star());
        }
        for provider in [Provider::Wallabag, Provider::Readeck, Provider::Readwise] {
            assert!(provider.can_archive());
        }
    }

    #[test]
    fn the_outbox_matches_each_service_and_refuses_the_read_only_one() {
        for (provider, server) in [
            (Provider::Wallabag, "https://bag.example"),
            (Provider::Readeck, "https://read.example"),
        ] {
            for kind in [OutboxKind::Archive, OutboxKind::Star, OutboxKind::Unstar] {
                let task = provider.write(server, "7", kind).expect("a write");
                let Task::Update {
                    method, credential, ..
                } = task
                else {
                    panic!("an update")
                };
                assert_eq!(method, UpdateMethod::Patch);
                assert_eq!(credential, Some(crate::credential_for(provider)));
            }
        }
        let Task::Update { url, body, .. } = Provider::Readwise
            .write("", "abc", OutboxKind::Archive)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(url, "https://readwise.io/api/v3/update/abc/");
        assert_eq!(body, r#"{"location":"archive"}"#);
        // Neither a star nor a read-only service has anything to send.
        for kind in [OutboxKind::Star, OutboxKind::Unstar] {
            assert!(Provider::Readwise.write("", "abc", kind).is_none());
        }
        assert!(Provider::Linkwarden
            .write("https://links.example", "7", OutboxKind::Archive)
            .is_none());
    }

    #[test]
    fn the_linkwarden_starred_tab_is_the_pinned_links_of_one_search() {
        let reply = br#"{"data":{"links":[
            {"id":1,"name":"Pinned","url":"https://example.org/a","readable":"available","pinnedBy":[{"id":2}]},
            {"id":2,"name":"Plain","url":"https://example.org/b","readable":"available","pinnedBy":[]}
        ]}}"#;
        let starred = Provider::Linkwarden
            .parse_queue(Tab::Starred, reply)
            .unwrap();
        assert_eq!(starred.len(), 1);
        assert_eq!(starred[0].id, "1");
        let unread = Provider::Linkwarden
            .parse_queue(Tab::Unread, reply)
            .unwrap();
        assert_eq!(unread.len(), 2);
    }

    #[test]
    fn every_service_has_one_address_for_the_text_of_one_article() {
        assert_eq!(
            Provider::Readwise.article_url("", "01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8"),
            "https://readwise.io/api/v3/list/?id=01a1b2c3-d4e5-6f70-8192-a3b4c5d6e7f8&withHtmlContent=true"
        );
        for provider in [Provider::Wallabag, Provider::Linkwarden, Provider::Readeck] {
            assert!(provider
                .article_url("https://example.org", "7")
                .starts_with("https://example.org/"));
        }
        assert_eq!(
            Provider::Readwise.highlights_url().as_deref(),
            Some("https://readwise.io/api/v2/highlights/?page_size=30")
        );
        assert!(Provider::Wallabag.highlights_url().is_none());
    }
}
