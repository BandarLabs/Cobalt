//! Only the built-in launcher and Settings can commit the reader's language.
use kobo_policy::store::Store;
use kobo_protocol::{StoreError, StoreRequest, StoreResult};
use kobo_ui::language::{Language, KEY};
use std::path::Path;

/// Load the reader preference, or ask on first launch.
#[must_use]
pub fn stored(state: &Path) -> Option<Language> {
    let StoreResult::Loaded {
        value: Some(bytes), ..
    } = Store::new(state.join("settings")).handle(&StoreRequest::Load { key: KEY.into() })
    else {
        return None;
    };
    Language::find(std::str::from_utf8(&bytes).ok()?)
}

/// Handle a language write from a system app. Other requests stay in the ordinary app store.
#[must_use]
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

mod catalog;
use catalog::Catalog;

/// Translate a shell message without touching associated data such as a book title.
pub fn shell_message(language: Language, text: &mut String) {
    if language != Language::default() {
        Catalog::for_language(language).replace(text, "@shell", false);
    }
}

/// Translate the temporary display copy. The app and the retained screen keep
/// their original values, so returning to an app after a language change is safe.
///
/// `brought` is the table the app carries in its program, if it carries one.
/// See [`kobo_ui::language::carried`].
pub fn translate(
    language: Language,
    screen: &mut kobo_ui::Screen,
    app: &str,
    brought: Option<&std::sync::Arc<str>>,
) {
    if language == Language::default()
        || screen.id == kobo_ui::ActionId::from_name("cobalt-language").0
    {
        return;
    }
    let keyboard = screen.id == kobo_ui::ActionId::from_name("cobalt.keyboard").0;
    let own = Catalog::for_app(language, app, brought);
    let words = if keyboard {
        // The keys belong to the shell, whoever asked for them.
        Captions {
            catalog: Catalog::for_language(language),
            app: "@shell",
        }
    } else {
        let Some(catalog) = own.clone() else {
            return;
        };
        Captions { catalog, app }
    };
    if let Some(bar) = &mut screen.top_bar {
        if keyboard {
            words.replace(&mut bar.title);
        } else if !screen.reading {
            words.owned(&mut bar.title);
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
    // Only the Settings home list is entirely made of fixed control titles.
    // Subpages can include network names and other owner data.
    let home = app == "settings" && screen.id == kobo_ui::ActionId::from_name("settings").0;
    if keyboard {
        // The app owns the prompt and hint. Plain text here is the user's
        // input, even when it happens to match a catalog entry.
        for node in &mut screen.nodes {
            match node {
                kobo_ui::Node::Heading { text, .. } | kobo_ui::Node::Secondary { text, .. } => {
                    if let Some(own) = &own {
                        own.replace(text, app, true);
                    }
                }
                kobo_ui::Node::Text { .. } => {}
                _ => words.nodes(std::slice::from_mut(node), false, false),
            }
        }
    } else {
        // Browse keeps the page behind its keyboard, so these two count as
        // reading. The page is a picture there and every word is Browse's own.
        let field = app == "browser"
            && ["browser-who", "browser-painted-page"]
                .iter()
                .any(|name| screen.id == kobo_ui::ActionId::from_name(name).0);
        words.nodes(&mut screen.nodes, home, screen.reading && !field);
    }
    if let Some(overlay) = &mut screen.overlay {
        words.replace(&mut overlay.title);
        words.nodes(&mut overlay.nodes, false, false);
    }
}

struct Captions<'a> {
    catalog: Catalog,
    app: &'a str,
}

impl Captions<'_> {
    // The role identifies these as controls. Labels shared by all apps are OK.
    fn replace(&self, value: &mut String) {
        self.catalog.replace(value, self.app, true);
    }

    // Text mixed with content must be a known message from this specific app.
    fn owned(&self, value: &mut String) {
        self.catalog.replace(value, self.app, false);
    }

    // The paragraph with every sentence translated, or nothing: half of it in
    // each language would be worse than leaving it whole.
    fn sentences(&self, paragraph: &str) -> Option<String> {
        if let Some(text) = self.catalog.literal(paragraph) {
            return Some(text.to_owned());
        }
        // A permission is listed without its full stop and shown with one.
        if let Some(text) = paragraph
            .strip_suffix('.')
            .and_then(|bare| self.catalog.literal(bare))
        {
            return Some(format!("{text}."));
        }
        if let Some(text) = self.catalog.permissions(paragraph) {
            return Some(text);
        }
        paragraph.rmatch_indices(". ").find_map(|(at, _)| {
            let first = self.sentences(&paragraph[..=at])?;
            let rest = self.sentences(&paragraph[at + 2..])?;
            Some(format!("{first} {rest}"))
        })
    }

    fn keyboard(&self, label: &mut String) {
        // Compact terminal keys share one row. Use standard key symbols
        // where a translated word would run into the next control.
        if matches!(self.app, "terminal" | "paperterm") {
            let short = match label.as_str() {
                "shift" => Some("⇧"),
                "SHIFT" => Some("⇧•"),
                "back" => Some("⌫"),
                "left" => Some("←"),
                "right" => Some("→"),
                "up" => Some("↑"),
                "down" => Some("↓"),
                "esc" => Some("Esc"),
                "ctrl" => Some("Ctrl"),
                "tab" => Some("Tab"),
                "enter" => Some("↵"),
                "space" => Some("␣"),
                _ => None,
            };
            if let Some(key) = short {
                key.clone_into(label);
                return;
            }
        }
        let key = match label.as_str() {
            "space" => "Space",
            "shift" => "Shift",
            "enter" => "Enter",
            _ => label.as_str(),
        };
        if let Some(word) = self.catalog.literal(key) {
            word.clone_into(label);
        }
    }

    fn setting(&self, action: kobo_ui::ActionId, value: &mut String) {
        use kobo_ui::ActionId;
        // A connected network is named by its owner. Only translate status words.
        if action == ActionId::from_name("wifi")
            && !matches!(
                value.as_str(),
                "Not connected" | "On" | "Off" | "Unavailable" | "Reading" | "Connecting"
            )
        {
            return;
        }
        if action == ActionId::from_name("light") || action == ActionId::from_name("battery") {
            if let Some((level, status)) = value.split_once(" · ") {
                if let Some(scale) = status.strip_prefix("Warmth ") {
                    if let Some(word) = self.catalog.literal("Warmth") {
                        *value = format!("{level} · {word} {}", scale.replace(" of ", "/"));
                    }
                } else if let Some(word) = self.catalog.literal(status) {
                    *value = format!("{level} · {word}");
                }
                return;
            }
        }
        self.replace(value);
    }

    fn rows(&self, rows: &mut [kobo_ui::Row], home: bool) {
        for row in rows {
            if let Some(button) = &mut row.button {
                self.replace(&mut button.label);
            }
            if home {
                self.replace(&mut row.title);
                self.setting(row.action, &mut row.summary);
                if let Some(value) = &mut row.trailing {
                    self.setting(row.action, value);
                }
            } else {
                // Books lists titles as rows too, and "Open" is one somebody
                // may own. Only the row that opens a book is a caption.
                if row.action == kobo_ui::ActionId::from_name("held-open") {
                    self.replace(&mut row.title);
                } else {
                    self.owned(&mut row.title);
                }
                // A starter set lists an app's own words and then what the
                // app may do, as one summary. The set itself lists its apps.
                let summary = self
                    .sentences(&row.summary)
                    .or_else(|| self.catalog.app_names(&row.summary));
                match summary {
                    Some(text) if matches!(self.app, "launcher" | "store") => row.summary = text,
                    _ => self.owned(&mut row.summary),
                }
                if let Some(value) = &mut row.trailing {
                    self.owned(value);
                }
            }
        }
    }

    fn rich(&self, text: &mut String, spans: &mut [kobo_ui::RichTextSpan]) {
        // Ranges are byte offsets in the source. Only remap a full run or
        // the emphasized lead of a release note, never a book's annotations.
        match spans {
            [] => self.owned(text),
            [span] if span.start == 0 && span.end == text.len() => {
                self.owned(text);
                span.end = text.len();
            }
            [span] if self.app == "launcher" && span.start == 0 => {
                self.owned(text);
                span.end = text.find(':').map_or(text.len(), |end| end + 1);
            }
            _ => {}
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one traversal of the screen's controls"
    )]
    fn nodes(&self, nodes: &mut [kobo_ui::Node], home: bool, reading: bool) {
        use kobo_ui::Node;
        for node in nodes {
            match node {
                Node::Button { label, .. } => self.replace(label),
                Node::Stepper {
                    label, less, more, ..
                } => {
                    self.replace(label);
                    self.replace(&mut less.label);
                    self.replace(&mut more.label);
                }
                Node::Activity {
                    label,
                    cancel,
                    failure,
                    ..
                } => {
                    self.replace(label);
                    if let Some(cancel) = cancel {
                        self.replace(&mut cancel.label);
                    }
                    if let Some(failure) = failure {
                        self.replace(&mut failure.reason);
                    }
                }
                Node::Splash { title, summary, .. } => {
                    self.replace(title);
                    // The launcher sets an app's summary and what it needs as
                    // one paragraph. The catalog knows each sentence.
                    // So is the list of apps an owner already has.
                    let names = summary
                        .strip_suffix('.')
                        .and_then(|list| self.catalog.app_names(list))
                        .map(|names| format!("{names}."));
                    match self.sentences(summary).or(names) {
                        Some(text) if self.app == "launcher" => *summary = text,
                        _ => self.replace(summary),
                    }
                }
                // Who is speaking is the app's word; what they said is not.
                Node::Quote {
                    role: kobo_ui::QuoteRole::Byline,
                    text,
                    ..
                } if self.app == "chat" => self.owned(text),
                Node::Code { caption, .. } => self.replace(caption),
                // These two games encode geometry and counts in their cell labels.
                // Keep the wire format intact until layout has decoded it.
                Node::Grid {
                    square: true,
                    columns: 12,
                    cells,
                    ..
                } if self.app == "backgammon" && cells.len() == 24 => {}
                Node::Grid {
                    square: true,
                    columns: 8,
                    cells,
                    ..
                } if self.app == "parlor" && cells.len() == 16 => {
                    for cell in cells {
                        if let Some((owner, count)) = cell
                            .label
                            .strip_prefix("Store ")
                            .and_then(|s| s.rsplit_once(' '))
                        {
                            if let Some(name) = self.catalog.literal(owner) {
                                cell.label = format!("Store {name} {count}");
                            }
                        }
                    }
                }
                Node::Grid { cells, .. }
                    if !reading
                        || matches!(self.app, "draft" | "@shell" | "terminal" | "paperterm") =>
                {
                    for cell in cells {
                        if cell.label.len() > 1 {
                            if matches!(
                                self.app,
                                "terminal" | "paperterm" | "draft" | "morse" | "@shell"
                            ) {
                                self.keyboard(&mut cell.label);
                            } else {
                                self.owned(&mut cell.label);
                            }
                        }
                    }
                }
                Node::Table { rows, .. } if !reading => {
                    for row in rows
                        .iter_mut()
                        .filter(|row| row.header && row.spans.is_empty())
                    {
                        for cell in &mut row.cells {
                            self.owned(cell);
                        }
                    }
                }
                Node::TileGrid { tiles, .. } => {
                    for tile in tiles {
                        if self.app == "launcher" {
                            self.replace(&mut tile.label);
                        } else {
                            self.owned(&mut tile.label);
                        }
                        self.owned(&mut tile.badge);
                        self.owned(&mut tile.subtitle);
                        self.owned(&mut tile.value);
                    }
                }
                Node::PagedList { items, .. } if !reading => {
                    for item in items {
                        self.owned(item);
                    }
                }
                Node::Card { children, .. } => self.nodes(children, home, reading),
                Node::Band { slots, .. } => {
                    for slot in slots {
                        self.nodes(&mut slot.nodes, home, reading);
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
                Node::Section {
                    title, value, link, ..
                } => {
                    if let Some(v) = value {
                        self.owned(v);
                    }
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
                    for (key, value) in entries {
                        self.replace(key);
                        self.owned(value);
                    }
                }
                Node::Rows { rows, .. } => self.rows(rows, home),
                Node::Options {
                    prompt, options, ..
                } => {
                    self.replace(prompt);
                    for option in options {
                        self.owned(&mut option.label);
                        self.owned(&mut option.summary);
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
                    prompt,
                    options,
                    freeform,
                    ..
                } => {
                    if let Some(input) = freeform {
                        self.replace(&mut input.placeholder);
                    }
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
                Node::Heading { text, .. } | Node::Secondary { text, .. } if home => {
                    self.replace(text);
                }
                Node::Heading { text, .. } | Node::Secondary { text, .. } if !reading => {
                    self.owned(text);
                }
                Node::Text { text, links, .. } if !reading && links.is_empty() => self.owned(text),
                Node::RichText {
                    text,
                    spans,
                    links,
                    selection,
                    formulae,
                    ..
                } if (!reading || self.app == "draft")
                    && links.is_empty()
                    && selection.is_none()
                    && formulae.is_empty() =>
                {
                    self.rich(text, spans);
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
        screen.id = kobo_ui::ActionId::from_name("settings").0;
        let source = screen.clone();
        let german = Language::find("de").unwrap();
        translate(german, &mut screen, "books", None);
        assert_eq!(source, screen);
        translate(german, &mut screen, "settings", None);
        assert!(matches!(&screen.nodes[0],Node::Secondary{text,..} if text=="Sprache"));
    }
    #[test]
    fn the_launch_caption_is_translated_whole_or_left_alone() {
        let shown = |app: &str, summary: &str| {
            let mut screen = Screen::new(
                1,
                vec![Node::Splash {
                    id: NodeId(1),
                    glyph: None,
                    title: "Books".into(),
                    summary: summary.into(),
                }],
            );
            translate(Language::find("pt-PT").unwrap(), &mut screen, app, None);
            match screen.nodes.remove(0) {
                Node::Splash { summary, .. } => summary,
                _ => unreachable!(),
            }
        };
        let caption = "Open your library. Reads books without changing the files.";
        assert_eq!(
            shown("launcher", caption),
            "Abra a sua biblioteca. Lê livros sem alterar os ficheiros."
        );
        for untouched in [
            "Open your library. A sentence no catalog has.",
            "A sentence no catalog has. Open your library.",
        ] {
            assert_eq!(shown("launcher", untouched), untouched);
        }
        assert_eq!(shown("books", caption), caption);
        assert_eq!(
            shown("launcher", "Open a shell. Can play sound."),
            "Abra uma linha de comandos. Pode reproduzir som."
        );
        for language in Language::all().skip(1) {
            let words = Captions {
                catalog: Catalog::for_language(language),
                app: "launcher",
            };
            for permission in kobo_policy::Capability::ALL {
                let caption = format!("Open a shell. {}.", permission.plain_wording());
                assert!(words.sentences(&caption).is_some(), "{caption}");
            }
        }
    }

    #[test]
    fn a_starter_set_says_what_its_apps_may_do_in_one_sentence() {
        let shown = |language: Language, app: &str, summary: &str| {
            let mut screen = Screen::new(
                1,
                vec![Node::Rows {
                    id: NodeId(1),
                    rows: vec![kobo_ui::Row::new(
                        kobo_ui::ActionId(1),
                        "Lichess",
                        summary,
                        kobo_ui::Glyph::App,
                    )],
                }],
            );
            translate(language, &mut screen, app, None);
            match screen.nodes.remove(0) {
                Node::Rows { mut rows, .. } => rows.remove(0).summary,
                _ => unreachable!(),
            }
        };
        let note = "Chess against the Kobo, or people online.";
        for language in Language::all().skip(1) {
            let catalog = Catalog::for_language(language);
            let word = |key| catalog.literal(key).unwrap();
            let may = "Can go online, read the battery level and use Bluetooth.";
            let row = shown(language, "store", &format!("{note} {may}"));
            assert!(row.starts_with(word(note)), "{}: {row}", language.tag());
            for phrase in ["go online", "read the battery level", "use Bluetooth"] {
                assert!(row.contains(word(phrase)), "{}: {row}", language.tag());
            }
            assert!(!row.contains('{'), "{}: {row}", language.tag());
            let mut together = "Together these apps can go online.".to_owned();
            catalog.replace(&mut together, "launcher", false);
            assert!(
                together.contains(word("go online")),
                "{}: {together}",
                language.tag()
            );
        }
        // One unknown phrase, and none of it is touched.
        let odd = "Can go online and make tea.";
        assert_eq!(shown(Language::find("de").unwrap(), "store", odd), odd);
    }

    #[test]
    fn a_date_is_said_the_same_way_in_every_app() {
        let said = |tag: &str, date: &str| {
            let mut text = date.to_owned();
            Catalog::for_language(Language::find(tag).unwrap()).replace(&mut text, "books", false);
            text
        };
        assert_eq!(said("de", "Slow Pages · 28 Dec"), "Slow Pages · 28. Dez");
        assert_eq!(said("fr", "3 Nov 2025"), "3 nov. 2025");
        assert_eq!(said("nl", "Today, 06:10"), "Vandaag, 06:10");
        for title in ["Today, tomorrow", "11 May songs", "300 Dec", "3 Nov 25"] {
            assert_eq!(said("de", title), title);
        }
    }

    #[test]
    fn apps_named_in_a_welcome_sentence_keep_their_names() {
        let german = Catalog::for_language(Language::find("de").unwrap());
        let mut text = "Already on your Kobo: Sudoku, Lichess and Inkling.".to_owned();
        german.replace(&mut text, "launcher", false);
        assert!(text.contains("Sudoku, Lichess und Inkling"), "{text}");
        // An app goes by the name the home screen gives it, and a list with
        // something else in it is not one of ours.
        assert_eq!(
            german.app_names("Audiobooks and Verses").as_deref(),
            Some("Hörbücher und Verse")
        );
        assert_eq!(german.app_names("Audiobooks and tea"), None);
        let mut text =
            "Not installed: Sudoku and Lichess. Check that Wi-Fi is connected.".to_owned();
        german.replace(&mut text, "launcher", true);
        assert!(text.contains("Sudoku und Lichess"), "{text}");
        assert!(!text.contains("Check that"), "{text}");
    }

    #[test]
    fn chat_translates_who_spoke_and_not_what_was_said() {
        let turn = |id, role, text: &str| Node::Quote {
            id: NodeId(id),
            depth: 0,
            role,
            text: text.into(),
            fold: None,
        };
        let mut screen = Screen::new(
            1,
            vec![
                turn(1, kobo_ui::QuoteRole::Byline, "You"),
                turn(2, kobo_ui::QuoteRole::Body, "You"),
            ],
        );
        translate(Language::find("pt-PT").unwrap(), &mut screen, "chat", None);
        let said = |node: &Node| match node {
            Node::Quote { text, .. } => text.clone(),
            _ => unreachable!(),
        };
        assert_eq!(said(&screen.nodes[0]), "Eu");
        assert_eq!(said(&screen.nodes[1]), "You");
    }

    #[test]
    fn app_labels_and_nested_counters_follow_the_selected_language() {
        use super::catalog::Catalog;
        let german = Catalog::for_language(Language::find("de").unwrap());
        for (app, source, expected) in [
            ("sudoku", "Sudoku · Easy 1", "Sudoku · Leicht 1"),
            (
                "sudoku",
                "Choose a square · 53 left",
                "Feld auswählen · Noch 53",
            ),
            (
                "logicpack",
                "One loop · 0 of 105 solved",
                "Eine Schleife · Gelöst: 0/105",
            ),
            ("store", "Installed 52", "Installiert: 52"),
            (
                "flashcards",
                "6 cards · Due today",
                "Karten: 6 · Heute fällig",
            ),
            ("flashcards", "4 due · 2 new", "Fällig 4 · Neu 2"),
            ("flashcards", "3 of 5 selected", "Ausgewählt: 3 von 5"),
            ("flashcards", "Across 3 decks", "Aus 3 Stapeln"),
            // A deck's own name is never a counter.
            ("flashcards", "Kanji cards", "Kanji cards"),
            (
                "magnet",
                "Sweep the bottom edge",
                "Am unteren Rand entlangführen",
            ),
            ("settings", "News from my book", "News from my book"),
        ] {
            let mut word = source.to_string();
            german.replace(&mut word, app, app == "store");
            assert_eq!(word, expected);
        }
    }

    #[test]
    fn every_language_covers_launcher_and_app_controls() {
        for lang in Language::all().skip(1) {
            let catalog = Catalog::for_language(lang);
            for key in [
                "App Store",
                "Settings",
                "Choose a language",
                "Open apps",
                "Add",
                "Save",
                "Cancel",
                "Delete",
                "Choose a square",
                "How to play",
                "Search",
                "Remove",
                "Try again",
                "Return to Kobo",
            ] {
                let word = catalog
                    .literal(key)
                    .unwrap_or_else(|| panic!("missing {key}"));
                assert_ne!(word, key, "{}: {key}", lang.tag());
            }
        }
    }
    #[test]
    fn translating_board_captions_preserves_stacks_stores_and_taps() {
        use kobo_ui::{ActionId, Cell, Chrome, DisplayMetrics, Glyph, LayoutKind};
        for language in Language::all().skip(1) {
            for (app, columns) in [("backgammon", 12_u8), ("parlor", 8)] {
                let cells = (0..columns * 2)
                    .map(|index| {
                        let action = ActionId(100 + u32::from(index));
                        if app == "parlor" {
                            return Cell::new(
                                action,
                                match index {
                                    0 => "Store Computer 12",
                                    15 => "Store You 7",
                                    _ => "4",
                                },
                            );
                        }
                        if index == 0 {
                            Cell::new(action, "Point 1 white 5 checkers")
                                .with_glyph(Glyph::WhiteDisc)
                        } else {
                            Cell::new(action, format!("Point {} empty", index + 1))
                        }
                    })
                    .collect();
                let mut screen = Screen::new(
                    1,
                    vec![Node::Grid {
                        id: NodeId(1),
                        square: true,
                        columns,
                        cells,
                    }],
                );
                translate(language, &mut screen, app, None);
                let chrome = Chrome::for_screen(&screen, false, None).with_language(language);
                let layout = screen.layout_with(&DisplayMetrics::default(), &chrome);
                let has = |kind: fn(&LayoutKind) -> bool| {
                    layout.nodes.iter().any(|node| kind(&node.kind))
                };
                if app == "parlor" {
                    assert!(has(|kind| matches!(kind, LayoutKind::MancalaBoard)));
                    let you = Catalog::for_language(language).literal("You").unwrap();
                    assert!(layout
                        .nodes
                        .iter()
                        .any(|node| matches!(node.kind, LayoutKind::StoreLabel)
                            && node.text_lines == [you]));
                } else {
                    assert!(has(|kind| matches!(
                        kind,
                        LayoutKind::BackgammonStack(Glyph::WhiteDisc, 5, _)
                    )));
                }
                assert!(has(|kind| matches!(
                    kind,
                    LayoutKind::Cell(ActionId(101), _, _)
                )));
            }
        }
    }

    const TABLE: &str = "en\tde\nSow {0}\t{0} säen\nSeeds\tSamen\nSave\tAufheben\n";

    /// What a button and a line of text from `app` say in `tag`.
    fn said(app: &str, tag: &str, table: Option<&str>, words: [&str; 2]) -> [String; 2] {
        let [button, line] = words.map(str::to_owned);
        let mut screen = Screen::new(
            1,
            vec![
                Node::Button {
                    id: NodeId(1),
                    action: kobo_ui::ActionId(1),
                    label: button,
                    state: kobo_ui::ControlState::Enabled,
                    emphasis: kobo_ui::Emphasis::default(),
                },
                Node::Secondary {
                    id: NodeId(2),
                    text: line,
                },
            ],
        );
        let table = table.map(std::sync::Arc::from);
        let language = Language::find(tag).unwrap();
        translate(language, &mut screen, app, table.as_ref());
        match <[Node; 2]>::try_from(screen.nodes) {
            Ok([Node::Button { label, .. }, Node::Secondary { text, .. }]) => [label, text],
            _ => unreachable!(),
        }
    }

    #[test]
    fn an_app_is_shown_in_the_words_it_brings() {
        let table = Some(TABLE);
        assert_eq!(
            said("garden", "de", table, ["Seeds", "Sow Beans"]),
            ["Samen", "Beans säen"]
        );
        // Its own word for a button stands before the one every app shares,
        // and a shared one it did not translate is still there for it.
        assert_eq!(
            said("garden", "de", table, ["Save", "Unknown"]),
            ["Aufheben", "Unknown"]
        );
        let cancel = said("garden", "de", table, ["Cancel", "Seeds"]);
        assert_eq!(cancel, ["Abbrechen", "Samen"]);
    }

    #[test]
    fn an_app_without_the_language_is_in_english_throughout() {
        let words = ["Cancel", "Seeds"];
        for tag in ["fr", "tr"] {
            assert_eq!(said("garden", tag, Some(TABLE), words), words);
        }
        for table in [None, Some("en\n")] {
            assert_eq!(said("garden", "de", table, words), words);
        }
    }

    #[test]
    fn an_app_published_before_it_could_bring_words_keeps_its_translations() {
        let words = ["New game", "Paused"];
        let earlier = said("sudoku", "de", None, words);
        assert_ne!(earlier[0], words[0]);
        // A later version that brings one language does not lose the others.
        assert_eq!(said("sudoku", "de", Some("en\tfr\n"), words), earlier);
        assert_eq!(said("sudoku", "de", Some(TABLE), words), earlier);
    }

    #[test]
    fn the_tables_the_apps_bring_say_what_their_earlier_versions_said() {
        for (app, table) in [
            (
                "backgammon",
                include_str!("../../../apps/backgammon/words.tsv"),
            ),
            (
                "crossword",
                include_str!("../../../apps/crossword/words.tsv"),
            ),
            ("grimoire", include_str!("../../../apps/grimoire/words.tsv")),
            (
                "paperterm",
                include_str!("../../../apps/paperterm/words.tsv"),
            ),
            ("sudoku", include_str!("../../../apps/sudoku/words.tsv")),
        ] {
            for language in Language::all().skip(1) {
                let tag = language.tag();
                for row in table.lines().skip(1) {
                    let key = row.split('\t').next().unwrap();
                    let mut line = key.to_owned();
                    for (slot, value) in ["3", "4", "5", "6", "2", "1"].iter().enumerate() {
                        line = line
                            .replace(&format!("{{{slot}}}"), value)
                            .replace(&format!("{{#{slot}}}"), value);
                    }
                    let earlier = said(app, tag, None, [&line, &line]);
                    let now = said(app, tag, Some(table), [&line, &line]);
                    // The rules of a game were only ever in the app itself.
                    if earlier[1] != line {
                        assert_eq!(now, earlier, "{app}, {tag}: {line}");
                    }
                    assert!(!now[1].contains('{'), "{app}, {tag}: {}", now[1]);
                }
            }
        }
    }
}
