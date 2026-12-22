//! Only the built-in launcher and Settings can commit the reader's language.
use kobo_policy::store::Store;
use kobo_protocol::{StoreError, StoreRequest, StoreResult};
use kobo_ui::language::{Language, KEY};
use std::path::Path;

pub fn stored(state: &Path) -> Option<Language> {
    let StoreResult::Loaded {
        value: Some(bytes), ..
    } = Store::new(state.join("settings")).handle(&StoreRequest::Load { key: KEY.into() })
    else {
        return None;
    };
    Language::find(std::str::from_utf8(&bytes).ok()?)
}

pub fn save(
    state: &Path,
    name: &str,
    request: &StoreRequest,
    selected: &mut Language,
) -> Option<StoreResult> {
    let StoreRequest::Save { key, value } = request else {
        return None;
    };
    if key != KEY || !matches!(name, "launcher" | "settings") {
        return None;
    }
    let Some(lang) = std::str::from_utf8(value).ok().and_then(Language::find) else {
        return Some(StoreResult::Denied(StoreError::BadKey));
    };
    let result = Store::new(state.join("settings")).handle(request);
    if matches!(result, StoreResult::Saved { .. }) {
        *selected = lang;
    }
    Some(result)
}

/// Translate UI control captions only. The text in a paragraph, input, book,
/// terminal, quotation or selection is data, even when it matches a label.
pub fn translate(language: Language, screen: &mut kobo_ui::Screen, app: &str) {
    if language == Language::default() {
        return;
    }
    let words = Catalog::for_language(language);
    if let Some(bar) = &mut screen.top_bar {
        if matches!(app, "settings" | "launcher" | "store") {
            words.replace(&mut bar.title);
        }
        for item in &mut bar.actions {
            words.replace(&mut item.label);
        }
    }
    if let Some(nav) = &mut screen.nav_bar {
        for item in &mut nav.destinations {
            words.replace(&mut item.label);
        }
    }
    if let Some(bottom) = &mut screen.bottom_action {
        words.replace(&mut bottom.action.label);
        if let Some(item) = &mut bottom.beside {
            words.replace(&mut item.label);
        }
    }
    words.nodes(&mut screen.nodes, app);
    if let Some(overlay) = &mut screen.overlay {
        words.nodes(&mut overlay.nodes, app);
    }
}

struct Catalog {
    labels: std::collections::HashMap<&'static str, &'static str>,
}

impl Catalog {
    fn for_language(language: Language) -> &'static Self {
        use std::sync::OnceLock;
        static TABLES: OnceLock<Vec<OnceLock<Catalog>>> = OnceLock::new();
        let tables = TABLES.get_or_init(|| Language::all().map(|_| OnceLock::new()).collect());
        let index = Language::all()
            .position(|item| item == language)
            .expect("supported language");
        tables[index].get_or_init(|| Self {
            labels: include_str!("../../../locales/reader.tsv")
                .lines()
                .filter_map(|line| {
                    let key = line.split_once('\t')?.0;
                    Some((key, line.split('\t').nth(index)?))
                })
                .collect(),
        })
    }

    fn replace(&self, word: &mut String) {
        if let Some(&value) = self.labels.get(word.as_str()) {
            value.clone_into(word);
        }
    }

    fn nodes(&self, nodes: &mut [kobo_ui::Node], app: &str) {
        use kobo_ui::Node;
        for node in nodes {
            match node {
                Node::Button { label, .. }
                | Node::Activity { label, .. }
                | Node::Stepper { label, .. } => self.replace(label),
                Node::Card { children, .. } => self.nodes(children, app),
                Node::Band { slots, .. } => {
                    for slot in slots {
                        self.nodes(&mut slot.nodes, app);
                    }
                }
                Node::Chips { chips, .. } | Node::Tabs { tabs: chips, .. } => {
                    for chip in chips {
                        self.replace(&mut chip.label);
                    }
                }
                Node::Field {
                    placeholder,
                    label,
                    hint,
                    error,
                    ..
                } => {
                    self.replace(placeholder);
                    for value in [label, hint, error].into_iter().flatten() {
                        self.replace(value);
                    }
                }
                Node::Section { title, link, .. } => {
                    self.replace(title);
                    if let Some(link) = link {
                        self.replace(&mut link.label);
                    }
                }
                Node::Banner { text, action, .. } => {
                    self.replace(text);
                    if let Some(action) = action {
                        self.replace(&mut action.label);
                    }
                }
                Node::Facts { entries, .. } => {
                    for (key, _) in entries {
                        self.replace(key);
                    }
                }
                Node::Rows { rows, .. } => {
                    for row in rows {
                        if let Some(button) = &mut row.button {
                            self.replace(&mut button.label);
                        }
                        if app == "settings" {
                            self.replace(&mut row.title);
                            self.replace(&mut row.summary);
                            if let Some(value) = &mut row.trailing {
                                self.replace(value);
                            }
                        }
                    }
                }
                Node::Toggle { label, summary, .. } => {
                    self.replace(label);
                    self.replace(summary);
                }
                Node::SelectionBar { actions, .. } => {
                    for action in actions {
                        self.replace(&mut action.label);
                    }
                }
                Node::Choice {
                    prompt, options, ..
                } => {
                    self.replace(prompt);
                    for item in options {
                        self.replace(&mut item.label);
                    }
                }
                Node::Steps { labels, .. } => {
                    for label in labels {
                        self.replace(label);
                    }
                }
                Node::Heading { text, .. } | Node::Secondary { text, .. } if app == "settings" => {
                    self.replace(text);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::{Node, NodeId, Screen};

    #[test]
    fn only_a_saved_supported_choice_changes_the_reader() {
        let root = std::env::temp_dir().join(format!("cobalt-language-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut current = Language::default();
        let request = |tag: &str| StoreRequest::Save {
            key: KEY.into(),
            value: tag.as_bytes().to_vec(),
        };
        assert_eq!(stored(&root), None);
        assert!(save(&root, "books", &request("de"), &mut current).is_none());
        assert_eq!(stored(&root), None);
        for (name, tag) in [("launcher", "de"), ("settings", "pt-BR")] {
            assert!(matches!(
                save(&root, name, &request(tag), &mut current),
                Some(StoreResult::Saved { .. })
            ));
            assert_eq!(stored(&root), Language::find(tag));
            assert_eq!(current.tag(), tag);
        }
        assert!(matches!(
            save(&root, "settings", &request("unlisted"), &mut current),
            Some(StoreResult::Denied(_))
        ));
        assert_eq!(stored(&root), Some(current));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn app_content_is_not_a_settings_caption() {
        let mut screen = Screen::new(
            1,
            vec![Node::Secondary {
                id: NodeId(1),
                text: "Language".into(),
            }],
        );
        let source = screen.clone();
        let german = Language::find("de").unwrap();
        translate(german, &mut screen, "books");
        assert_eq!(source, screen);
        translate(german, &mut screen, "settings");
        assert!(matches!(&screen.nodes[0],Node::Secondary{text,..} if text=="Sprache"));
    }
}
