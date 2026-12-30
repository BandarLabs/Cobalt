//! Match app-owned captions and formatted messages before measuring the screen.
//! Captured values are opaque. They can include filenames, user names or numbers.
use kobo_ui::language::{carried, Language};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

type Word = &'static str;

#[derive(Clone, Copy)]
struct Entry {
    text: Word,
    scope: Word,
}

struct Pattern {
    source: Cow<'static, str>,
    parts: Vec<Cow<'static, str>>,
    /// Which slots were written `{#0}` and take nothing but a number.
    numbers: [bool; 6],
    text: Cow<'static, str>,
}

impl Pattern {
    fn new(source: Word, text: Word) -> Option<Self> {
        let (parts, numbers) = Self::split(source)?;
        Some(Self {
            source: Cow::Borrowed(source),
            parts: parts.into_iter().map(Cow::Borrowed).collect(),
            numbers,
            text: Cow::Borrowed(text),
        })
    }

    /// One an application brought. Its table goes when the application does,
    /// so nothing here may point into it.
    fn brought(source: &str, text: &str) -> Option<Self> {
        let (parts, numbers) = Self::split(source)?;
        Some(Self {
            source: Cow::Owned(source.to_owned()),
            parts: parts
                .into_iter()
                .map(|part| Cow::Owned(part.to_owned()))
                .collect(),
            numbers,
            text: Cow::Owned(text.replace("{#", "{")),
        })
    }

    fn split(source: &str) -> Option<(Vec<&str>, [bool; 6])> {
        let mut parts = Vec::new();
        let mut numbers = [false; 6];
        let mut rest = source;
        for (index, number) in numbers.iter_mut().enumerate() {
            let slot = format!("{{{index}}}");
            let counted = format!("{{#{index}}}");
            let found = rest.split_once(slot.as_str());
            *number = found.is_none();
            let Some((literal, after)) = found.or_else(|| rest.split_once(counted.as_str())) else {
                *number = false;
                break;
            };
            if !parts.is_empty() && literal.is_empty() {
                return None;
            }
            parts.push(literal);
            rest = after;
        }
        if parts.is_empty() {
            return None;
        }
        parts.push(rest);
        Some((parts, numbers))
    }

    /// Longer wording first, so that a short pattern never takes a message
    /// that a more particular one was written for.
    fn longest_first(patterns: &mut [Self]) {
        patterns.sort_by_cached_key(|pattern| {
            std::cmp::Reverse(pattern.parts.iter().map(|part| part.len()).sum::<usize>())
        });
    }

    fn apply(
        &self,
        input: &str,
        translate_field: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        // Anchor both ends and scan in one direction. No regex or repeated
        // substitutions, even when the captured text itself contains "{0}".
        let mut rest = input
            .strip_prefix(&*self.parts[0])?
            .strip_suffix(&**self.parts.last()?)?;
        let mut fields = [""; 6];
        let n = self.parts.len() - 1;
        for (index, sep) in self.parts[1..n].iter().enumerate() {
            (fields[index], rest) = rest.split_once(&**sep)?;
        }
        fields[n - 1] = rest;
        if fields[..n].iter().any(|s| s.is_empty()) {
            return None;
        }
        let mut counted = fields.iter().zip(self.numbers);
        if counted.any(|(field, number)| number && field.parse::<u64>().is_err()) {
            return None;
        }
        // Short counter templates must never match prose, titles or names.
        if matches!(
            &*self.source,
            "{0} squares"
                | "{0} note"
                | "{0} score"
                | "{0} completion"
                | "{0} page"
                | "{0} apps"
                | "{0} articles"
                | "{0} books"
                | "{0} birds"
                | "{0} blanks"
                | "{0} bytes"
                | "{0} cards"
                | "{0} card"
                | "{0} decks"
                | "{0} documents"
                | "{0} islands"
                | "{0} letters"
                | "{0} links"
                | "{0} points"
                | "{0} minutes"
                | "{0} minute"
                | "{0} hr"
                | "{0} question match"
                | "{0} match"
                | "{0} questions match"
                | "{0} notes"
                | "{0} scores"
                | "{0} completions"
                | "{0} pages"
                | "{0} questions"
                | "{0} days"
                | "{0} rows"
                | "{0} seconds"
        ) && fields[0].parse::<u64>().is_err()
        {
            return None;
        }
        if self.source == "{0} of {1}" && fields[..2].iter().any(|s| s.parse::<u64>().is_err()) {
            return None;
        }
        let mut rendered = String::with_capacity(input.len());
        let mut text = &*self.text;
        while let Some((before, tail)) = text.split_once('{') {
            let (index, after) = tail.split_once('}')?;
            let field = fields.get(..n)?.get(index.parse::<usize>().ok()?)?;
            rendered.push_str(before);
            if let Some(value) = translate_field(field) {
                rendered.push_str(&value);
            } else {
                rendered.push_str(field);
            }
            text = after;
        }
        rendered.push_str(text);
        Some(rendered)
    }
}

/// The words of Cobalt itself, and of the applications whose releases were
/// published before they could bring their own.
pub(super) struct Shared {
    language: Language,
    contextual: HashMap<Word, HashMap<Word, Word>>,
    exact: HashMap<Word, Entry>,
    patterns: HashMap<Word, Vec<Pattern>>,
    /// Every application these words were written for.
    apps: HashSet<Word>,
}

/// A table, the language it was read in, and what was in it.
type Read = (Arc<str>, Language, Arc<Brought>);

/// The words one application brought, in the language of the reader.
struct Brought {
    exact: HashMap<Box<str>, Box<str>>,
    patterns: Vec<Pattern>,
}

impl Brought {
    fn read(table: &str, column: usize) -> Self {
        let mut exact = HashMap::new();
        let mut patterns = Vec::new();
        for (key, text) in carried::rows(table, column) {
            if let Some(pattern) = Pattern::brought(key, text) {
                patterns.push(pattern);
            } else {
                exact.insert(key.into(), text.into());
            }
        }
        Pattern::longest_first(&mut patterns);
        Self { exact, patterns }
    }

    /// The table in `language`, or nothing when the application has none of
    /// it. Read again only for another table or another language: a screen is
    /// put into words each time it is drawn.
    fn of(table: &Arc<str>, language: Language) -> Option<Arc<Self>> {
        static LAST: Mutex<Option<Read>> = Mutex::new(None);
        let column = carried::column(table, language)?;
        let mut last = LAST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((known, spoken, words)) = &*last {
            if Arc::ptr_eq(known, table) && *spoken == language {
                return Some(Arc::clone(words));
            }
        }
        let words = Arc::new(Self::read(table, column));
        *last = Some((Arc::clone(table), language, Arc::clone(&words)));
        Some(words)
    }
}

/// What a screen is translated with: the words its application brought, if
/// any, in front of the shared ones.
#[derive(Clone)]
pub(super) struct Catalog {
    shared: Arc<Shared>,
    brought: Option<Arc<Brought>>,
}

impl std::ops::Deref for Catalog {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.shared
    }
}

const READER: &str = include_str!("../../../../locales/reader.tsv");
const CONTEXT: &str = include_str!("../../../../locales/reader-context.tsv");

/// The two sentences that list what apps may do. Only
/// [`Catalog::permissions`] fills them in, so that a phrase it does not know
/// never ends up in English inside a translated sentence.
const PERMISSIONS: [&str; 2] = ["Can {0}.", "Together these apps can {0}."];

/// Apps in the starter sets that are called the same everywhere.
const SAME_NAME: [&str; 5] = ["Sudoku", "Inkling", "Lichess", "Backgammon", "Tailscale"];

impl Shared {
    fn for_language(language: Language) -> Arc<Self> {
        // A reader has limited RAM. Retain just the current language between frames.
        static CURRENT: Mutex<Option<(Language, Arc<Shared>)>> = Mutex::new(None);
        let mut current = CURRENT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((active, catalog)) = &*current {
            if *active == language {
                return Arc::clone(catalog);
            }
        }
        let index = Language::all()
            .position(|l| l == language)
            .expect("supported language");
        let catalog = Arc::new(Self::load(index));
        *current = Some((language, Arc::clone(&catalog)));
        catalog
    }

    fn load(column: usize) -> Self {
        let sources: HashMap<_, _> = CONTEXT
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .collect();
        let mut exact = HashMap::new();
        let mut patterns: HashMap<_, Vec<Pattern>> = HashMap::new();
        for line in READER.lines() {
            let mut row = line.split('\t');
            let Some(key) = row.next() else {
                continue;
            };
            let text = line.split('\t').nth(column).expect("complete catalog");
            let scope = sources.get(key).copied().unwrap_or_default();
            if key.contains("{0}") {
                for source in scope.split(',').filter(|s| !s.is_empty()) {
                    if let Some(pattern) = Pattern::new(key, text) {
                        patterns.entry(source).or_default().push(pattern);
                    }
                }
            } else {
                exact.insert(key, Entry { text, scope });
            }
        }
        for list in patterns.values_mut() {
            Pattern::longest_first(list);
        }
        let mut contextual: HashMap<_, HashMap<_, _>> = HashMap::new();
        for row in include_str!("../../../../locales/reader-overrides.tsv").lines() {
            let (app, row) = row.split_once('\t').expect("app caption");
            let (key, _) = row.split_once('\t').expect("caption key");
            let text = row.split('\t').nth(column).expect("complete caption");
            contextual.entry(app).or_default().insert(key, text);
        }
        Self {
            language: Language::all().nth(column).expect("language column"),
            contextual,
            exact,
            patterns,
            apps: sources.values().flat_map(|apps| apps.split(',')).collect(),
        }
    }
}

impl Catalog {
    pub(super) fn for_language(language: Language) -> Self {
        Self {
            shared: Shared::for_language(language),
            brought: None,
        }
    }

    /// The words for `app`, or nothing when it has none in this language. It
    /// is then shown in English throughout: its buttons are words of ours
    /// that every application shares, and translating only those would leave
    /// a screen in two languages.
    pub(super) fn for_app(language: Language, app: &str, table: Option<&Arc<str>>) -> Option<Self> {
        let shared = Shared::for_language(language);
        let brought = table.and_then(|table| Brought::of(table, language));
        (brought.is_some() || shared.apps.contains(app)).then_some(Self { shared, brought })
    }

    pub(super) fn literal(&self, key: &str) -> Option<Word> {
        self.exact.get(key).map(|entry| entry.text)
    }

    fn lookup(&self, input: &str, app: &str, control: bool) -> Option<String> {
        if let Some(text) = self.brought.as_ref().and_then(|own| own.exact.get(input)) {
            return Some(text.to_string());
        }
        if let Some(text) = self.contextual.get(app).and_then(|words| words.get(input)) {
            return Some((*text).to_owned());
        }
        if let Some(text) = self.date(input) {
            return Some(text);
        }
        if app == "backgammon" {
            if let Some((color @ ("White" | "Black"), count)) = input.split_once(' ') {
                if count.parse::<u8>().is_ok() {
                    let name = self.lookup(color, app, false)?;
                    return Some(format!("{name} {count}"));
                }
            }
        }
        if let Some(entry) = self.exact.get(input) {
            // A button of an application these words were not written for may
            // use one of its own that only looks like another application's.
            let shared = control && self.apps.contains(app);
            let mut scopes = entry.scope.split(',');
            if shared || scopes.any(|s| s == app || control && s == "@shell") {
                return Some(entry.text.to_owned());
            }
        }
        if matches!(app, "launcher" | "store") {
            if let Some(text) = self.permissions(input) {
                return Some(text);
            }
        }
        if app == "sudoku" || app == "nonograms" || app == "inkling" {
            if let Some((name, number)) = input.rsplit_once(' ') {
                if number.parse::<u16>().is_ok() {
                    if let Some(translated) = self.literal(name) {
                        if app == "inkling"
                            && matches!(
                                name,
                                "Jan"
                                    | "Feb"
                                    | "Mar"
                                    | "Apr"
                                    | "May"
                                    | "Jun"
                                    | "Jul"
                                    | "Aug"
                                    | "Sep"
                                    | "Oct"
                                    | "Nov"
                                    | "Dec"
                            )
                        {
                            let dot = self.day_dot();
                            return Some(format!("{number}{dot} {translated}"));
                        }
                        return Some(format!("{translated} {number}"));
                    }
                }
            }
        }
        self.brought
            .iter()
            .flat_map(|own| &own.patterns)
            .chain(self.patterns.get(app).into_iter().flatten())
            .chain(
                self.patterns
                    .get("@shell")
                    .into_iter()
                    .flatten()
                    .filter(|_| control),
            )
            .filter(|p| !PERMISSIONS.contains(&&*p.source))
            .find_map(|p| {
                p.apply(input, |field| match app {
                    "backgammon" => self.backgammon_field(field),
                    "parlor" => self.parlor_field(field),
                    // Keep the external console's checkbox name literal, but
                    // localize the conjunction when a route is also offered.
                    "tailscale"
                        if field == "Use as exit node"
                            || field.starts_with("Use as exit node and ") =>
                    {
                        self.lookup(field, "tailscale", false)
                    }
                    "launcher" | "settings" => self.composed_field(&p.source, field, app),
                    _ => None,
                })
            })
    }

    // What a starter set may do is one sentence made from the permissions its
    // apps declare: "Can go online and use Bluetooth." The set decides which
    // are listed, so the phrases are translated one by one. A sentence with a
    // phrase we do not know is no sentence of ours and is left alone.
    pub(super) fn permissions(&self, sentence: &str) -> Option<String> {
        let frame = PERMISSIONS.into_iter().find_map(|frame| {
            let (before, after) = frame.split_once("{0}")?;
            let phrases = sentence.strip_prefix(before)?.strip_suffix(after)?;
            Some((frame, phrases))
        });
        let (frame, phrases) = frame?;
        let (first, last) = phrases
            .rsplit_once(" and ")
            .map_or((None, phrases), |(first, last)| (Some(first), last));
        let mut said = first
            .into_iter()
            .flat_map(|first| first.split(", "))
            .map(|phrase| self.literal(phrase))
            .collect::<Option<Vec<_>>>()?
            .join(", ");
        if !said.is_empty() {
            said = format!("{said} {} ", self.literal("and")?);
        }
        said.push_str(self.literal(last)?);
        let framed = self.patterns.get("launcher")?;
        let framed = framed.iter().find(|pattern| pattern.source == frame)?;
        Some(framed.text.replacen("{0}", &said, 1))
    }

    // Two sentences of ours carry a reason, which is a third, and three carry
    // the names of our apps. The template says which part is which.
    fn composed_field(&self, template: &str, field: &str, app: &str) -> Option<String> {
        match template {
            "{0} From {1}."
            | "Not installed: {0}. {1}"
            | "{0} apps were not installed. {1}"
            | "1 app was not installed. {0}" => self
                .lookup(field, app, false)
                .or_else(|| self.app_names(field)),
            "Already on your Kobo: {0}." => self.app_names(field),
            _ => None,
        }
    }

    /// "Sudoku, Audiobooks and Verses", by the names the home screen shows
    /// them under. Anything that is not a list of our apps is left alone.
    pub(super) fn app_names(&self, said: &str) -> Option<String> {
        let known = |name: &str| {
            // The names that are the same in every language have no row.
            if let Some(same) = SAME_NAME.iter().find(|same| **same == name) {
                return Some(*same);
            }
            let entry = self.exact.get(name)?;
            entry
                .scope
                .split(',')
                .any(|scope| scope == "launcher")
                .then_some(entry.text)
        };
        let Some((others, last)) = said.rsplit_once(" and ") else {
            return known(said).map(str::to_owned);
        };
        let others = others
            .split(", ")
            .map(known)
            .collect::<Option<Vec<_>>>()?
            .join(", ");
        Some(format!(
            "{others} {} {}",
            self.literal("and")?,
            known(last)?
        ))
    }

    /// Whether this language sets a full stop after the day in "26. Dez".
    fn day_dot(&self) -> &'static str {
        if matches!(self.language.tag(), "cs" | "da" | "de" | "fi" | "nb") {
            "."
        } else {
            ""
        }
    }

    // Every app says a date the way the SDK writes it: "Today, 08:13",
    // "3 Nov" or "3 Nov 2025". Nothing else has that shape, so a date needs
    // no app named beside it.
    fn date(&self, input: &str) -> Option<String> {
        let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if let Some(time) = input.strip_prefix("Today, ") {
            let (hour, minute) = time.split_once(':')?;
            let clock = hour.len() == 2 && minute.len() == 2 && number(hour) && number(minute);
            return clock
                .then(|| self.literal("Today"))
                .flatten()
                .map(|today| format!("{today}, {time}"));
        }
        let mut parts = input.split(' ');
        let (day, month, year) = (parts.next()?, parts.next()?, parts.next());
        if day.len() > 2
            || !number(day)
            || parts.next().is_some()
            || year.is_some_and(|year| year.len() != 4 || !number(year))
            || !matches!(
                month,
                "Jan"
                    | "Feb"
                    | "Mar"
                    | "Apr"
                    | "May"
                    | "Jun"
                    | "Jul"
                    | "Aug"
                    | "Sep"
                    | "Oct"
                    | "Nov"
                    | "Dec"
            )
        {
            return None;
        }
        let date = format!("{day}{} {}", self.day_dot(), self.literal(month)?);
        Some(match year {
            Some(year) => format!("{date} {year}"),
            None => date,
        })
    }

    // Only the game's own side names, turns and dice are nested captions.
    // Never run arbitrary captures (e.g. book titles) through the catalog.
    fn backgammon_field(&self, field: &str) -> Option<String> {
        match field {
            "You" | "Computer" | "Black" | "White" | "Your" | "Your roll."
            | "Computer to roll." | "White to roll." | "Black to roll." => {
                return self.lookup(field, "backgammon", false);
            }
            _ => {}
        }
        let dice = field
            .strip_prefix("rolled ")
            .or_else(|| field.strip_prefix("opened with "))
            .unwrap_or(field);
        let number = |n: &str| matches!(n, "1" | "2" | "3" | "4" | "5" | "6");
        if let Some((first, last)) = dice.split_once(" and ") {
            if first.split(", ").all(number) && number(last) {
                return self.lookup(field, "backgammon", false);
            }
        }
        if dice != field
            && (number(dice)
                || dice
                    .strip_prefix("double ")
                    .and_then(|n| n.strip_suffix('s'))
                    .is_some_and(number))
        {
            return self.lookup(field, "backgammon", false);
        }
        None
    }

    // Parlor composes turn reports from board coordinates and piece counts.
    // Restrict nested lookups to those game-generated phrases.
    fn parlor_field(&self, field: &str) -> Option<String> {
        if let Some(word) = self
            .contextual
            .get("parlor")
            .and_then(|words| words.get(field))
        {
            return Some((*word).to_owned());
        }
        if matches!(
            field,
            "You" | "Computer" | "Black" | "White" | "The computer" | "Player 1" | "Player 2"
        ) {
            return self.lookup(field, "parlor", false);
        }
        if field.starts_with("the ") && field.contains(" square") {
            return self.lookup(field, "parlor", false);
        }
        let (count, rest) = field.split_once(' ')?;
        if count != "one" && count.parse::<u16>().is_err() {
            return None;
        }
        if rest.starts_with("of ") {
            return self.lookup(field, "parlor", false);
        }
        let (side, noun) = rest.split_once(' ')?;
        if !matches!(side, "black" | "white")
            || !matches!(noun, "piece" | "pieces" | "disc" | "discs")
        {
            return None;
        }
        let count = if count == "one" { "1" } else { count };
        Some(format!(
            "{} · {} · {count}",
            self.lookup(side, "parlor", false)?,
            self.lookup(noun, "parlor", false)?
        ))
    }

    pub(super) fn replace(&self, word: &mut String, app: &str, control: bool) {
        if word.is_empty()
            || word.len() > 2048
            || word.starts_with("https://")
            || word.starts_with("http://")
            || word.starts_with("kobo ")
            || word.starts_with('/')
        {
            return;
        }
        let normal = word.contains('\u{a0}').then(|| word.replace('\u{a0}', " "));
        let source = normal.as_deref().unwrap_or(word);
        // Games compose independent counters with a middle dot. Translate
        // the parts before a wider pattern can consume them as opaque data.
        let counters = (app == "backgammon"
            && (source.starts_with("Off · ") || source.starts_with("Bar · ")))
            || source.contains(" · ")
                && matches!(
                    app,
                    "logicpack"
                        | "crossword"
                        | "sudoku"
                        | "pubquiz"
                        | "nonograms"
                        | "inkling"
                        | "needles"
                );
        if !counters {
            if let Some(text) = self.lookup(source, app, control) {
                *word = text;
                return;
            }
        }
        if source.contains(" · ") {
            let parts = source
                .split(" · ")
                .map(|part| {
                    self.lookup(part, app, control)
                        .unwrap_or_else(|| part.to_owned())
                })
                .collect::<Vec<_>>();
            *word = parts.join(" · ");
        } else if let Some(key) = source.strip_suffix('…') {
            if let Some(label) = self.lookup(key, app, control) {
                *word = format!("{label}…");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_reject_prose_and_accept_numbers() {
        for (key, example) in [
            ("{0} of {1}", "It copies none of them"),
            ("{0} squares", "Fill the white squares"),
            ("{0} match", "414 questions match"),
        ] {
            assert!(Pattern::new(key, key)
                .unwrap()
                .apply(example, |_| None)
                .is_none());
        }
        assert_eq!(
            Pattern::new("{0} of {1}", "{0}/{1}")
                .unwrap()
                .apply("2 of 4", |_| None)
                .as_deref(),
            Some("2/4")
        );
    }

    #[test]
    fn a_value_written_as_a_number_takes_nothing_else() {
        let rows = Pattern::brought("{#0} rows in {1}", "{1}: {#0} Reihen").unwrap();
        assert_eq!(
            rows.apply("12 rows in Scarf", |_| None).as_deref(),
            Some("Scarf: 12 Reihen")
        );
        assert!(rows.apply("Some rows in Scarf", |_| None).is_none());
    }

    #[test]
    fn parameters_are_opaque_and_may_change_order() {
        let message = Pattern::new("Send {0} to {1}", "{1} erhält {0}").unwrap();
        assert_eq!(
            message.apply("Send book {1} to Ana", |_| None).unwrap(),
            "Ana erhält book {1}"
        );
        assert!(message.apply("Do not Send book to Ana", |_| None).is_none());
        assert!(message.apply("Send  to Ana", |_| None).is_none());
    }
    #[test]
    fn commands_and_options_remain_copyable() {
        for row in READER.lines() {
            let mut columns = row.split('\t');
            let english = columns.next().unwrap();
            for command in [
                "kobo deck init --preset build",
                "kobo connect",
                "kobo flashcards",
                "kobo connect calibre-web",
                "kobo connect homepanel",
                "kobo connect kitchencard",
                "kobo connect linkwarden",
                "kobo connect post",
                "kobo connect readeck",
                "kobo connect readlater",
                "kobo connect rss-miniflux",
                "kobo connect zotero-reader",
                "kobo secret set {0}",
                "kobo secret set {1}",
                "kobo secret set {2}",
                "kobo secret set openai",
                "kobo secret set ravelry",
                "--ca",
                "kobo birds listen",
                "kobo fieldbook export",
                "kobo fieldbook push",
                "kobo musicstand push",
                "kobo needles push",
                "kobo needles setup",
                "kobo secret set",
                "kobo clip",
                "kobo ui --browser",
                "kobo setup",
                "kobo send",
                "kobo sidekick init",
                "kobo sidekick run",
                "kobo sleep-picture add",
                "kobo stream init",
                "kobo stream terminal",
                "kobo sync run",
                "kobo sync setup",
                "kobo vault push ~/Notes",
                "kobo wallpaper agenda",
                "kobo wallpaper location",
            ] {
                if english.contains(command) {
                    for translation in columns.clone() {
                        assert!(
                            translation.contains(command),
                            "{command} missing in {translation}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn app_context_and_counts_are_preserved() {
        for lang in Language::all().skip(1) {
            let catalog = Catalog::for_language(lang);
            assert_ne!(
                catalog.lookup("Off", "backgammon", true),
                catalog.lookup("Off", "settings", true)
            );
            for (app, input, number) in [
                ("habits", "0 completions", "0"),
                ("pubquiz", "414 questions match", "414"),
                ("musicstand", "1 score", "1"),
                ("musicstand", "2 scores", "2"),
                ("vault", "1 note", "1"),
                ("vault", "5 notes did not import.", "5"),
                ("morse", "27 seconds to send.", "27"),
            ] {
                let text = catalog.lookup(input, app, false).unwrap();
                assert!(
                    text.contains(number) && !text.contains('{'),
                    "{app}: {text}"
                );
            }
        }
    }

    #[test]
    fn composed_game_messages_translate_only_game_values() {
        for language in Language::all().skip(1) {
            let c = Catalog::for_language(language);
            for (app, input, english) in [
                (
                    "habits",
                    "This week: 1 of 1 due day completed, 0 skipped.",
                    "day",
                ),
                (
                    "habits",
                    "This week: 1 of 2 due days completed, 1 skipped.",
                    "days",
                ),
                (
                    "parlor",
                    "White: placed on the outer square's top left corner",
                    "outer",
                ),
                (
                    "parlor",
                    "White placed the marked disc and turned 2 black discs.",
                    "black discs",
                ),
                (
                    "parlor",
                    "You placed the marked disc and turned one of the computer's discs.",
                    "computer's",
                ),
                ("backgammon", "You offer the cube at 2.", "You"),
                ("backgammon", "White still offers the cube.", "White"),
                ("backgammon", "You take. Computer to roll.", "to roll"),
                ("backgammon", "Black takes. White to roll.", "White"),
                (
                    "backgammon",
                    "White rolled 3 and 4 and cannot move.",
                    "rolled",
                ),
                ("backgammon", "1 and 5 left to play.", " and "),
            ] {
                let value = c.lookup(input, app, false).expect(input);
                assert!(!value.contains(english), "{input} -> {value}");
            }
        }
    }

    #[test]
    fn route_prompt_preserves_console_label_and_route() {
        for language in Language::all().skip(1) {
            let catalog = Catalog::for_language(language);
            let input = "On the page that opens, choose Edit route settings, tick Use as exit node and 192.168.1.0/24 and save.";
            let output = catalog.lookup(input, "tailscale", false).unwrap();
            for literal in ["Edit route settings", "Use as exit node", "192.168.1.0/24"] {
                assert!(output.contains(literal), "{output}");
            }
            assert!(!output.contains(" and "), "{output}");
        }
    }

    #[test]
    fn morse_warnings_translate_each_tense_and_keep_the_typed_characters() {
        for language in Language::all().skip(1) {
            let catalog = Catalog::for_language(language);
            for tense in ["was", "will be"] {
                let input = format!("Morse has no code for !?, so it {tense} left out.");
                let output = catalog.lookup(&input, "morse", false).unwrap();
                assert!(output.contains("!?"), "{output}");
                assert!(!output.contains(&format!(" {tense} ")), "{output}");
                assert!(!output.contains("left out"), "{output}");
            }
        }
    }

    #[test]
    fn typed_dates_and_section_names() {
        let french = Catalog::for_language(Language::find("fr").unwrap());
        let mut value = "Body · row 0".to_owned();
        french.replace(&mut value, "needles", false);
        assert_eq!(value, "Corps · rang 0");
        let mut bar = "Off · White 3 · Black 2".to_owned();
        french.replace(&mut bar, "backgammon", false);
        assert!(!bar.contains("Off") && !bar.contains("White") && !bar.contains("Black"));
        assert!(french
            .lookup("Dec 22", "inkling", false)
            .unwrap()
            .starts_with("22 "));
    }

    #[test]
    fn contextual_captions_cover_all_languages() {
        let mut keys = std::collections::HashSet::new();
        for row in include_str!("../../../../locales/reader-overrides.tsv").lines() {
            let (app, caption) = row.split_once('\t').unwrap();
            let key = caption.split_once('\t').unwrap().0;
            assert!(keys.insert((app, key)), "duplicate {app}: {key}");
            assert_eq!(caption.split('\t').count(), Language::all().count());
            assert!(caption.split('\t').all(|word| !word.trim().is_empty()));
        }
    }
}
