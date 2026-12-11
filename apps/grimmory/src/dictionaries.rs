//! The dictionaries a held word is looked up in, downloaded on the Kobo.
//!
//! Cobalt downloads reader.dict's free Wiktionary dictionaries itself and
//! prepares each for looking words up without Wi-Fi. This lists what is on
//! the Kobo and what can be downloaded, and asks before either.

use crate::{App, Confirm, Row, View};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DeviceError, DeviceRequest, DeviceResult, Glyph,
    Screen, ScreenBuilder,
};

/// reader.dict's languages: code, name, and download size in MB.
const LANGUAGES: [(&str, &str, u16); 26] = [
    ("bg", "Bulgarian", 2),
    ("ca", "Catalan", 4),
    ("zh", "Chinese", 4),
    ("cs", "Czech", 4),
    ("da", "Danish", 1),
    ("nl", "Dutch", 15),
    ("en", "English", 51),
    ("eo", "Esperanto", 2),
    ("fi", "Finnish", 8),
    ("fr", "French", 32),
    ("de", "German", 15),
    ("el", "Greek", 10),
    ("it", "Italian", 7),
    ("ja", "Japanese", 8),
    ("ko", "Korean", 2),
    ("lt", "Lithuanian", 2),
    ("jbo", "Lojban", 1),
    ("pl", "Polish", 9),
    ("pt", "Portuguese", 6),
    ("ro", "Romanian", 6),
    ("ru", "Russian", 36),
    ("es", "Spanish", 10),
    ("sv", "Swedish", 6),
    ("th", "Thai", 2),
    ("tr", "Turkish", 7),
    ("uk", "Ukrainian", 2),
];

/// The file Cobalt keeps reader.dict's dictionary of `code` in.
fn file_of(code: &str) -> String {
    format!("reader-dict-{code}.cdict")
}

/// A language's name, or its code when it is not one of reader.dict's.
pub(crate) fn name_of(code: &str) -> &str {
    LANGUAGES
        .iter()
        .find(|(known, _, _)| *known == code)
        .map_or(code, |(_, name, _)| name)
}

/// The size reader.dict's download of `code` was, in MB.
pub(crate) fn size_of(code: &str) -> u16 {
    LANGUAGES
        .iter()
        .find(|(known, _, _)| *known == code)
        .map_or(0, |(_, _, size)| *size)
}

/// What a tap on a row of the list asks for.
enum Choice {
    Get(&'static str),
    Remove(String),
}

impl App {
    /// Opens the list and asks Cobalt what is installed.
    pub(crate) fn open_dictionaries(&mut self, context: &mut Context) {
        self.view = Some(View::Dictionaries);
        self.definition = None;
        self.page = 0;
        self.notice = None;
        context.device().read_dictionaries();
    }

    /// The rows of the list: what is on the Kobo, then what can be had.
    fn choices(&self) -> Vec<(Choice, Row)> {
        let installed = self.dictionaries.as_deref().unwrap_or_default();
        let row = |at: usize, title: String, summary: String, glyph| Row {
            action: format!("dict-{at}"),
            title,
            summary,
            glyph,
            menu: String::new(),
            cover: None,
        };
        let mut rows = Vec::new();
        for dictionary in installed {
            let title = LANGUAGES
                .iter()
                .find(|(code, _, _)| file_of(code) == dictionary.file)
                .map_or_else(
                    || dictionary.name.clone(),
                    |(_, name, _)| (*name).to_owned(),
                );
            let megabytes = dictionary.bytes.div_ceil(1024 * 1024);
            rows.push((
                Choice::Remove(dictionary.file.clone()),
                row(
                    rows.len(),
                    title,
                    format!("On this Kobo \u{b7} {megabytes} MB"),
                    Glyph::Check,
                ),
            ));
        }
        for (code, name, size) in LANGUAGES {
            if installed
                .iter()
                .any(|dictionary| dictionary.file == file_of(code))
            {
                continue;
            }
            rows.push((
                Choice::Get(code),
                row(
                    rows.len(),
                    name.to_owned(),
                    format!("Download, about {size} MB"),
                    Glyph::Download,
                ),
            ));
        }
        rows
    }

    /// A tap on the list.
    pub(crate) fn dictionaries_action(&mut self, action: ActionId) {
        if self.installing.is_some() {
            return;
        }
        if action == ActionId::BACK {
            self.view = Some(View::Words);
            self.page = 0;
        } else if action == action_id("previous") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("next") {
            self.page = (self.page + 1).min(self.pages.saturating_sub(1));
        } else if let Some((choice, _)) = self
            .choices()
            .into_iter()
            .find(|(_, row)| action == action_id(&row.action))
        {
            self.notice = None;
            self.confirm = Some(match choice {
                Choice::Get(code) => Confirm::GetDictionary(code),
                Choice::Remove(file) => Confirm::RemoveDictionary(file),
            });
        }
    }

    /// Starts the download, once the panel says the Kobo is busy with it.
    pub(crate) fn install_dictionary(&mut self, context: &mut Context, code: &'static str) {
        self.installing = Some(code);
        // Cobalt is busy until the dictionary is ready and draws nothing
        // meanwhile, so the screen saying so goes first.
        self.show(context);
        if !context.device().install_dictionary(code) {
            self.installing = None;
        }
    }

    /// Cobalt's answer about dictionaries. `false` when it was not one.
    pub(crate) fn dictionaries_answered(
        &mut self,
        context: &mut Context,
        request: &DeviceRequest,
        result: &DeviceResult,
    ) -> bool {
        match (request, result) {
            (_, DeviceResult::Dictionaries { installed }) => {
                self.dictionaries = Some(installed.clone());
            }
            (DeviceRequest::InstallDictionary { language }, result) => {
                self.installing = None;
                let name = name_of(language);
                self.notice = Some(match result {
                    DeviceResult::Done => (
                        BannerLevel::Success,
                        format!(
                            "The {name} dictionary is ready. Hold a finger on a word while reading to look it up."
                        ),
                    ),
                    DeviceResult::Failed(DeviceError::Unreachable | DeviceError::TimedOut) => (
                        BannerLevel::Attention,
                        format!(
                            "The {name} dictionary could not be downloaded. Check the Wi-Fi and try again."
                        ),
                    ),
                    DeviceResult::Failed(DeviceError::Backend) => (
                        BannerLevel::Attention,
                        format!("The {name} dictionary could not be saved on this Kobo."),
                    ),
                    DeviceResult::Denied(_) => (
                        BannerLevel::Attention,
                        "This version of Cobalt cannot download dictionaries.".into(),
                    ),
                    _ => (
                        BannerLevel::Attention,
                        format!("The {name} dictionary could not be prepared."),
                    ),
                });
                context.device().read_dictionaries();
            }
            (DeviceRequest::RemoveDictionary { .. }, _) => {
                context.device().read_dictionaries();
            }
            _ => return false,
        }
        true
    }

    /// The list, or the screen saying a dictionary is being prepared.
    pub(crate) fn dictionaries_screen(&self, context: &Context) -> (Screen, usize) {
        let head = ScreenBuilder::new("grimmory-dictionaries").top_bar("Dictionaries");
        if let Some(code) = self.installing {
            return (
                head.activity(
                    format!("Downloading and preparing the {} dictionary\u{2026}", name_of(code)),
                    None,
                )
                .text("This takes a few minutes, longer for the largest languages. The Kobo is busy until it is ready.")
                .build(),
                1,
            );
        }
        let prefix = || {
            self.banner(
                ScreenBuilder::new("grimmory-dictionaries")
                    .top_bar("Dictionaries")
                    .owns_back(true),
            )
        };
        if self.dictionaries.is_none() {
            return (
                prefix()
                    .activity("Looking for dictionaries\u{2026}", None)
                    .build(),
                1,
            );
        }
        let rows: Vec<Row> = self.choices().into_iter().map(|(_, row)| row).collect();
        let (screen, pages) = self.list(context, prefix, &rows, false);
        (screen.build(), pages)
    }
}
