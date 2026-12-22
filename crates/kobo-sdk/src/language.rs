//! Shared first-run and Settings picker. A selection previews the wording.
//! The owner can back out before saving. Only the host confirms persistence.
use crate::{action_id, ActionId, Context, Screen, ScreenBuilder, StoreResult};
pub use kobo_ui::language::{Language, FIRST_RUN, KEY, VARIABLE};

/// Localize built-in help before line wrapping and pagination. Each app embeds
/// only its own paragraphs. Numeric arguments come from the app, never a book.
#[must_use]
pub fn help(text: &str, table: &str) -> String {
    let tag = std::env::var(VARIABLE).unwrap_or_default();
    let Some(column) = Language::all().position(|l| l.tag() == tag && l != Language::ENGLISH)
    else {
        return text.to_owned();
    };
    localize_paragraphs(text, table, column)
}

fn localize_paragraphs(text: &str, table: &str, column: usize) -> String {
    text.split("\n\n")
        .map(|paragraph| {
            table
                .lines()
                .find_map(|line| {
                    let key = line.split_once('\t')?.0;
                    let mut rendered = line.split('\t').nth(column)?.to_owned();
                    let mut rest = paragraph;
                    let mut pattern = key;
                    for slot in ["{0}", "{1}", "{2}", "{3}", "{4}", "{5}"] {
                        let Some((prefix, tail)) = pattern.split_once(slot) else {
                            break;
                        };
                        rest = rest.strip_prefix(prefix)?;
                        let number = &rest[..rest.bytes().take_while(u8::is_ascii_digit).count()];
                        if number.is_empty() {
                            return None;
                        }
                        rendered = rendered.replace(slot, number);
                        rest = rest.strip_prefix(number)?;
                        pattern = tail;
                    }
                    (pattern == rest).then_some(rendered)
                })
                .unwrap_or_else(|| paragraph.to_owned())
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[derive(Default)]
pub struct Picker {
    pub current: Language,
    draft: Option<Language>,
    page: u16,
    first: bool,
    saving: bool,
    failed: bool,
}
impl Picker {
    pub fn start(&mut self, first: bool) {
        let tag = std::env::var(VARIABLE).unwrap_or_default();
        self.current = Language::find(&tag).unwrap_or_default();
        if first && tag == FIRST_RUN {
            self.first = true;
            self.draft = Some(self.current);
        }
    }

    #[must_use]
    pub const fn open(&self) -> bool {
        self.draft.is_some()
    }

    pub fn edit(&mut self, context: &Context) {
        self.draft = Some(self.current);
        self.failed = false;
        let position = Language::all()
            .position(|item| item == self.current)
            .unwrap_or_default();
        self.page =
            u16::try_from(position / kobo_ui::options_per_page(&context.metrics(), false).max(1))
                .unwrap_or_default();
    }

    /// # Panics
    /// Only if a picker label is missing from the embedded table.
    #[must_use]
    pub fn screen(&self, context: &Context) -> Option<Screen> {
        let lang = self.draft?;
        let word = |text| lang.label(text).expect("complete picker labels");
        let mut screen = ScreenBuilder::new("cobalt-language")
            .top_bar(word(if self.first {
                "Choose a language"
            } else {
                "Language"
            }))
            .owns_back(!self.first);
        if !self.first {
            screen = screen.top_bar_action("language-cancel", word("Cancel"));
        }
        let selected = Language::all()
            .position(|item| item == lang)
            .unwrap_or_default();
        let page = self.page.min(Self::last_page(context));
        Some(
            screen
                .option_list(
                    "",
                    page,
                    "language-previous",
                    kobo_ui::language::NEXT_PAGE,
                    Language::all().map(|l| (Self::choice(l), l.name(), "")),
                )
                .chosen(selected)
                .bottom_action(
                    "language-apply",
                    word(if self.failed {
                        "Try again"
                    } else if self.first {
                        "Continue"
                    } else {
                        "Save"
                    }),
                )
                .build(),
        )
    }

    // Action names use lower-case ASCII, even for region tags like pt-BR.
    fn choice(language: Language) -> String {
        format!("language-{}", language.tag().to_ascii_lowercase())
    }

    fn last_page(context: &Context) -> u16 {
        u16::try_from(
            kobo_ui::options_pages(Language::all().count(), &context.metrics(), false)
                .saturating_sub(1),
        )
        .unwrap_or_default()
    }

    pub fn action(&mut self, context: &mut Context, action: ActionId) {
        let Some(lang) = self.draft else { return };
        if self.saving {
            return;
        }
        if action == action_id("language-apply") {
            self.saving = true;
            context.store().save(KEY, lang.tag());
        } else if !self.first
            && (action == ActionId::BACK || action == action_id("language-cancel"))
        {
            self.draft = None;
        } else if action == action_id(kobo_ui::language::NEXT_PAGE) {
            self.page = self.page.saturating_add(1).min(Self::last_page(context));
        } else if action == action_id("language-previous") {
            self.page = self.page.saturating_sub(1);
        } else if let Some(choice) =
            Language::all().find(|l| action == action_id(&Self::choice(*l)))
        {
            self.draft = Some(choice);
            self.failed = false;
        }
    }

    pub fn saved(&mut self, result: &StoreResult) {
        if !self.saving {
            return;
        }
        self.saving = false;
        if matches!(result, StoreResult::Saved { key } if key == KEY) {
            if let Some(lang) = self.draft.take() {
                self.current = lang;
            }
            self.first = false;
        } else {
            self.failed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, StoreRequest};

    #[test]
    fn preview_is_local_until_the_host_confirms_a_save() {
        let mut context = Context::default();
        let mut picker = Picker {
            first: true,
            draft: Some(Language::default()),
            ..Picker::default()
        };
        picker.action(&mut context, ActionId::BACK);
        assert!(picker.open());
        for language in Language::all() {
            picker.action(&mut context, action_id(&Picker::choice(language)));
            let screen = picker.screen(&context).unwrap();
            assert_eq!(
                screen.top_bar.unwrap().title,
                language.label("Choose a language").unwrap()
            );
            assert_eq!(
                screen.bottom_action.unwrap().action.label,
                language.label("Continue").unwrap()
            );
            assert!(context.take_commands().is_empty());
        }
        picker.action(&mut context, action_id("language-apply"));
        assert_eq!(
            context.take_commands(),
            vec![Command::Store(StoreRequest::Save {
                key: KEY.into(),
                value: b"tr".to_vec()
            })]
        );
        picker.saved(&StoreResult::Denied(kobo_protocol::StoreError::Unwritable));
        assert!(picker.open());
        assert_eq!(picker.current.tag(), "en");
        picker.action(&mut context, action_id("language-apply"));
        picker.saved(&StoreResult::Saved { key: KEY.into() });
        assert!(!picker.open());
        assert_eq!(picker.current.tag(), "tr");
        picker.edit(&context);
        picker.action(&mut context, action_id("language-de"));
        picker.action(&mut context, ActionId::BACK);
        assert!(!picker.open());
        assert_eq!(picker.current.tag(), "tr");
    }

    #[test]
    fn help_translates_complete_paragraphs_before_pagination() {
        let table = "Open\tObre\n{0} of {1}\t{1} / {0}";
        let text = "Open\n\n3 of 8\n\nNone of them\n\nA book called Open";
        assert_eq!(
            super::localize_paragraphs(text, table, 1),
            "Obre\n\n8 / 3\n\nNone of them\n\nA book called Open"
        );
    }
}
