//! Reads a book once and writes down every name in it, with what stood round
//! it. Who the names are is worked out afterwards from these notes alone.

use super::words::{kind, Title, AFTER_NAME, HOUSEHOLD, KINDS, MEN, PARTICLES, TITLES, WOMEN};
use std::collections::HashMap;

/// One thing seen beside a name.
pub mod sign {
    /// Said, or did what only a person does.
    pub const SPOKE: u16 = 1;
    pub const ACTED: u16 = 1 << 1;
    pub const OWNED: u16 = 1 << 2;
    pub const WHO: u16 = 1 << 3;
    pub const KIN: u16 = 1 << 4;
    pub const NAMED: u16 = 1 << 5;
    pub const ADDRESSED: u16 = 1 << 6;
    /// After in, near, through.
    pub const PLACE: u16 = 1 << 7;
    /// After the, a, these.
    pub const THING: u16 = 1 << 8;
    pub const TOWARDS: u16 = 1 << 9;
    pub const HE: u16 = 1 << 10;
    pub const SHE: u16 = 1 << 11;
    /// The capital may be there only because a sentence begins.
    pub const FIRST: u16 = 1 << 12;
}

/// A name as it stands in one place. `units` are the words of it, with a
/// "de" or a "St." kept on the word it belongs to.
#[derive(Clone, Debug)]
pub struct Mention {
    pub title: Option<u8>,
    pub units: [u32; 4],
    pub sentence: u32,
    pub start: u32,
    pub end: u32,
    pub signs: u16,
}

impl Mention {
    pub fn units(&self) -> &[u32] {
        let end = self.units.iter().position(|unit| *unit == 0).unwrap_or(4);
        &self.units[..end]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sentence {
    pub paragraph: u32,
    pub start: u32,
    pub end: u32,
    pub chapter: u16,
    pub speech: bool,
}

/// Every word of the book, numbered, with how it is written.
#[derive(Debug, Default)]
pub struct Words {
    numbers: HashMap<Box<str>, u32>,
    pub text: Vec<Box<str>>,
    pub kinds: Vec<u32>,
    pub gender: Vec<char>,
    /// How often with a small letter, and how often with a capital that no
    /// sentence began with.
    pub small: Vec<u32>,
    pub capital: Vec<u32>,
    titles: HashMap<u32, u8>,
    particles: Vec<u32>,
    after: Vec<u32>,
}

/// The titles a mention's number stands for.
pub fn title(number: u8) -> (&'static str, Title) {
    let number = usize::from(number);
    TITLES
        .get(number)
        .or_else(|| HOUSEHOLD.get(number.wrapping_sub(TITLES.len())))
        .copied()
        .unwrap_or(TITLES[0])
}

impl Words {
    fn new() -> Self {
        let mut words = Self::default();
        // Nought is no word, so an empty place in a name can be told.
        words.number("");
        for (kind, list) in KINDS {
            for word in list.split_whitespace() {
                let number = words.number(word) as usize;
                words.kinds[number] |= kind;
            }
        }
        for (gender, list) in [('m', MEN), ('f', WOMEN)] {
            for word in list.split_whitespace() {
                let number = words.number(word) as usize;
                words.gender[number] = gender;
            }
        }
        for (index, (word, _)) in TITLES.iter().chain(&HOUSEHOLD).enumerate() {
            let number = words.number(word);
            words
                .titles
                .insert(number, u8::try_from(index).unwrap_or(0));
        }
        words.particles = PARTICLES.iter().map(|word| words.number(word)).collect();
        words.after = AFTER_NAME.iter().map(|word| words.number(word)).collect();
        words
    }

    pub fn number(&mut self, word: &str) -> u32 {
        if let Some(number) = self.numbers.get(word) {
            return *number;
        }
        let number = u32::try_from(self.text.len()).unwrap_or(0);
        let gender = self.likely_gender(word);
        self.numbers.insert(word.into(), number);
        self.text.push(word.into());
        self.kinds.push(0);
        self.gender.push(gender);
        self.small.push(0);
        self.capital.push(0);
        number
    }

    /// What a name's own spelling says: Nat\u{e1}sha is Natasha with the stress
    /// marked, and a Russian father's name ends as his child is.
    fn likely_gender(&self, word: &str) -> char {
        if ["evna", "ovna", "ichna"]
            .iter()
            .any(|end| word.ends_with(end))
        {
            return 'f';
        }
        if ["vitch", "vich", "nitch"]
            .iter()
            .any(|end| word.ends_with(end))
        {
            return 'm';
        }
        if word.is_ascii() {
            return '-';
        }
        let plain: String = word
            .chars()
            .map(|letter| match letter {
                '\u{e1}' => 'a',
                '\u{e9}' => 'e',
                '\u{ed}' => 'i',
                '\u{f3}' => 'o',
                '\u{fa}' => 'u',
                '\u{fd}' => 'y',
                other => other,
            })
            .collect();
        self.numbers
            .get(&*plain)
            .map_or('-', |number| self.gender[*number as usize])
    }

    pub fn is(&self, word: u32, kinds: u32) -> bool {
        self.kinds
            .get(word as usize)
            .is_some_and(|held| held & kinds != 0)
    }

    /// Whether this is a father's name, as Russians carry one.
    pub fn is_patronymic(&self, word: u32) -> bool {
        let text = &*self.text[word as usize];
        ["evna", "ovna", "ichna", "vich"]
            .iter()
            .any(|end| text.ends_with(end))
            || text.ends_with("itch") && text.len() > 6
    }

    pub fn title(&self, word: u32) -> Option<u8> {
        self.titles.get(&word).copied()
    }

    /// Whether this is what somebody is and not who: a baron, le maire.
    pub fn is_office(&self, word: u32) -> bool {
        let text = &*self.text[word as usize];
        let last = text.rsplit(' ').next().unwrap_or(text);
        let is_title = self
            .numbers
            .get(last)
            .is_some_and(|number| self.titles.contains_key(number));
        is_title && last != "don" && last != "m" || super::words::OFFICES.contains(&last)
    }

    /// Whether this is an ordinary word that a sentence happened to begin
    /// with, by how the rest of the book writes it.
    pub fn is_ordinary(&self, word: u32) -> bool {
        let at = word as usize;
        self.is(word, kind::PLAIN) && self.capital[at] < 3 || self.small[at] > self.capital[at]
    }
}

// Each is something else a word can be, and none rules out another.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug)]
struct Token {
    start: usize,
    end: usize,
    word: u32,
    capital: bool,
    /// Written all in capitals, which says nothing about a name.
    loud: bool,
    /// Ends in 's, or in s' as the names in s do.
    owns: bool,
    /// The first of a sentence or of a speech.
    first: bool,
    /// What stands between this word and the next.
    after: After,
    sentence: u32,
    speech: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum After {
    Space,
    /// The stop of a title or an initial.
    Stop,
    Comma,
    Other,
    End,
}

#[derive(Debug)]
pub struct Scan {
    pub words: Words,
    pub mentions: Vec<Mention>,
    pub sentences: Vec<Sentence>,
    /// How many words long the book is.
    pub length: usize,
    lower: String,
}

impl Default for Scan {
    fn default() -> Self {
        Self {
            words: Words::new(),
            mentions: Vec::new(),
            sentences: Vec::new(),
            length: 0,
            lower: String::new(),
        }
    }
}

fn is_quote(letter: char) -> bool {
    matches!(letter, '"' | '\u{201c}' | '\u{201d}' | '\u{ab}' | '\u{bb}')
}

fn is_apostrophe(letter: char) -> bool {
    matches!(letter, '\'' | '\u{2019}' | '\u{2018}')
}

impl Scan {
    /// What kind of word this is, for one the book has.
    pub fn kinds(&self, word: &str) -> u32 {
        self.words
            .numbers
            .get(word)
            .map_or(0, |number| self.words.kinds[*number as usize])
    }

    /// Reads one paragraph of a chapter.
    pub fn read(&mut self, number: u32, chapter: u16, text: &str) {
        let tokens = self.tokens(number, chapter, text);
        self.length += tokens.len();
        self.names(&tokens);
    }

    // One pass over the letters, which reads best in one piece.
    #[allow(clippy::too_many_lines)]
    fn tokens(&mut self, paragraph: u32, chapter: u16, text: &str) -> Vec<Token> {
        let mut tokens: Vec<Token> = Vec::with_capacity(text.len() / 5);
        let mut letters = text.char_indices().peekable();
        let mut first = true;
        let mut speech = false;
        let mut sentence_start = 0;
        while let Some((start, letter)) = letters.next() {
            if !letter.is_alphanumeric() {
                if is_quote(letter) {
                    speech = match letter {
                        '\u{201c}' | '\u{ab}' => true,
                        '\u{201d}' | '\u{bb}' => false,
                        _ => !speech,
                    };
                    first |= speech;
                } else if letter == '\u{2018}'
                    || letter == '\''
                        && (start == 0 || text[..start].ends_with([' ', '\n', '\u{2014}']))
                {
                    first = true;
                }
                if let Some(last) = tokens.last_mut() {
                    let here = match letter {
                        ' ' | '\n' | '\t' => After::Space,
                        ',' => After::Comma,
                        _ => After::Other,
                    };
                    if last.after == After::Space
                        || here != After::Space && last.after == After::Comma
                    {
                        last.after = here;
                    }
                    if matches!(letter, '.' | '!' | '?') {
                        let word = &text[last.start..last.end];
                        let is_short = letter == '.'
                            && (word.chars().count() == 1 && last.capital && word != "I"
                                || self.words.titles.contains_key(&last.word)
                                    && last.capital
                                    && last.end - last.start <= 6
                                    && last.end == start
                                || matches!(
                                    word,
                                    "St" | "Esq" | "Jr" | "Ste" | "Messrs" | "No" | "Hon"
                                ));
                        if is_short {
                            last.after = After::Stop;
                        } else {
                            // Something after the mark decides whether the
                            // sentence is over: "What?" said he.
                            let rest =
                                text[start..].trim_start_matches(|c: char| !c.is_alphanumeric());
                            if rest
                                .chars()
                                .next()
                                .is_none_or(|next| next.is_uppercase() || next.is_numeric())
                            {
                                if last.after != After::End {
                                    last.after = After::End;
                                    let tail = text[start..]
                                        .char_indices()
                                        .take_while(|(_, c)| {
                                            !c.is_whitespace()
                                                && !c.is_alphanumeric()
                                                && !matches!(c, '\u{201c}' | '\u{2014}' | '-')
                                        })
                                        .last()
                                        .map_or(start, |(at, c)| start + at + c.len_utf8());
                                    self.sentence(
                                        paragraph,
                                        chapter,
                                        sentence_start,
                                        tail,
                                        speech,
                                        &mut tokens,
                                    );
                                    sentence_start = tail;
                                }
                                first = true;
                            }
                        }
                    } else if letter == ':' {
                        first = true;
                    }
                }
                continue;
            }
            let mut end = start + letter.len_utf8();
            while let Some((at, next)) = letters.peek().copied() {
                let joins = next.is_alphanumeric()
                    || (is_apostrophe(next) || next == '-')
                        && text[at + next.len_utf8()..].starts_with(char::is_alphabetic);
                if !joins {
                    break;
                }
                end = at + next.len_utf8();
                letters.next();
            }
            let mut word = &text[start..end];
            let mut owns = false;
            for ending in ["'s", "\u{2019}s", "'S", "\u{2019}S"] {
                if let Some(stem) = word.strip_suffix(ending) {
                    word = stem;
                    owns = true;
                }
            }
            if !owns && word.ends_with('s') && text[end..].starts_with(is_apostrophe) && !speech {
                owns = true;
            }
            let mut capital = letter.is_uppercase();
            // d'Artagnan, l'Estrange: the capital is on the second part.
            if !capital {
                if let Some(at) = word.find(is_apostrophe).filter(|at| *at <= 2) {
                    capital = word[at..].chars().nth(1).is_some_and(char::is_uppercase);
                }
            }
            // I've and I'll are not names.
            if word.starts_with('I') && word[1..].starts_with(is_apostrophe) {
                capital = false;
            }
            // Nor are They've and You're.
            if let Some(at) = word.rfind(is_apostrophe).filter(|_| letter.is_uppercase()) {
                let end = word[at..].trim_start_matches(is_apostrophe);
                if matches!(end, "ve" | "re" | "ll" | "d" | "m" | "t") {
                    capital = false;
                }
            }
            self.lower.clear();
            for letter in word.chars() {
                if letter == '\u{2019}' {
                    self.lower.push('\'');
                } else {
                    self.lower.extend(letter.to_lowercase());
                }
            }
            let lower = std::mem::take(&mut self.lower);
            let number = self.words.number(&lower);
            self.lower = lower;
            let loud = capital && word.len() > 1 && word.chars().all(|c| !c.is_lowercase());
            if !capital {
                self.words.small[number as usize] += 1;
            } else if !first && !loud {
                self.words.capital[number as usize] += 1;
            }
            tokens.push(Token {
                start,
                end: start + word.len(),
                word: number,
                capital,
                loud,
                owns,
                first,
                after: After::Space,
                sentence: u32::MAX,
                speech,
            });
            first = false;
        }
        self.sentence(
            paragraph,
            chapter,
            sentence_start,
            text.len(),
            speech,
            &mut tokens,
        );
        tokens
    }

    fn sentence(
        &mut self,
        paragraph: u32,
        chapter: u16,
        start: usize,
        end: usize,
        speech: bool,
        tokens: &mut [Token],
    ) {
        let number = u32::try_from(self.sentences.len()).unwrap_or(u32::MAX);
        let mut any = false;
        for token in tokens.iter_mut().rev() {
            if token.sentence != u32::MAX {
                break;
            }
            token.sentence = number;
            any = true;
        }
        if any {
            self.sentences.push(Sentence {
                paragraph,
                start: u32::try_from(start).unwrap_or(0),
                end: u32::try_from(end).unwrap_or(0),
                chapter,
                speech,
            });
        }
    }

    fn names(&mut self, tokens: &[Token]) {
        let mut at = 0;
        while at < tokens.len() {
            if !tokens[at].capital || tokens[at].loud {
                at += 1;
                continue;
            }
            let stop = self.run(tokens, at);
            self.name(tokens, at, stop);
            at = stop;
        }
    }

    /// The end of a run of capitals that could be one name.
    fn run(&self, tokens: &[Token], from: usize) -> usize {
        let mut at = from;
        loop {
            let joined = !tokens[at].owns && matches!(tokens[at].after, After::Space | After::Stop);
            if !joined || at + 1 >= tokens.len() {
                return at + 1;
            }
            let next = at + 1;
            // "Yes Mr. Darcy", "Mr. Darcy I": two things side by side.
            let breaks = self.words.is(tokens[next].word, kind::PLAIN)
                || self.title_of(&tokens[next]).is_some_and(|number| {
                    self.title_of(&tokens[at]).is_none()
                        && matches!(
                            title(number).0,
                            "mr" | "mrs"
                                | "miss"
                                | "sir"
                                | "lady"
                                | "lord"
                                | "prince"
                                | "princess"
                                | "monsieur"
                                | "madame"
                                | "m"
                                | "mademoiselle"
                        )
                });
            if breaks {
                return at + 1;
            }
            if tokens[next].capital && !tokens[next].loud && !tokens[next].first {
                at = next;
                continue;
            }
            // "Lady Catherine de Bourgh", "Count of Monte Cristo".
            let mut ahead = next;
            while ahead < tokens.len()
                && ahead - next < 3
                && self.words.particles.contains(&tokens[ahead].word)
                && tokens[ahead].after == After::Space
            {
                ahead += 1;
            }
            let after_of = ahead == next
                && &*self.words.text[tokens[next].word as usize] == "of"
                && at == from
                && self
                    .title_of(&tokens[at])
                    .is_some_and(|number| title(number).1.of);
            if after_of {
                ahead += 1;
                while ahead < tokens.len()
                    && ahead - next < 3
                    && self.words.is(tokens[ahead].word, kind::ARTICLE)
                {
                    ahead += 1;
                }
            }
            if ahead > next && ahead < tokens.len() && tokens[ahead].capital && !tokens[ahead].loud
            {
                at = ahead;
                continue;
            }
            return at + 1;
        }
    }

    fn title_of(&self, token: &Token) -> Option<u8> {
        self.words.titles.get(&token.word).copied()
    }

    #[allow(clippy::too_many_lines)]
    fn name(&mut self, tokens: &[Token], from: usize, to: usize) {
        let mut from = from;
        let mut to = to;
        let mut title_held = None;
        // Off the front: a word the sentence began with, "Poor", "Old".
        while from < to {
            let token = &tokens[from];
            let is_title = self.title_of(token).is_some();
            let lone = from + 1 == to;
            if token.first && !is_title && self.words.is(token.word, kind::PLAIN)
                || !lone && !is_title && self.words.is(token.word, kind::EPITHET | kind::PLAIN)
                || lone && self.words.is(token.word, kind::PLAIN)
            {
                from += 1;
            } else {
                break;
            }
        }
        let mut whole_with_of = false;
        while from + 1 < to {
            let Some(number) = self.title_of(&tokens[from]) else {
                break;
            };
            // "Major" and "Dean" can be names; before another name they are
            // titles, and the last of several is the one that is used.
            if &*self.words.text[tokens[from + 1].word as usize] == "of" {
                title_held = Some(number);
                whole_with_of = true;
                break;
            }
            title_held = Some(number);
            from += 1;
        }
        if title_held.is_none()
            && from > 0
            && from < to
            && !tokens[from - 1].capital
            && tokens[from - 1].after == After::Space
        {
            // "aunt Polly", and "captain Smith" in older books.
            title_held = self.title_of(&tokens[from - 1]).filter(|_| {
                from < 2
                    || !self
                        .words
                        .is(tokens[from - 2].word, kind::ARTICLE | kind::HE | kind::SHE)
            });
        }
        // "Bart." comes after a comma, so alone, and after "Miss" or "Lily"
        // it is a surname.
        while to > from
            && self.words.after.contains(&tokens[to - 1].word)
            && (&*self.words.text[tokens[to - 1].word as usize] != "bart"
                || title_held.is_none() && from + 1 == to)
        {
            to -= 1;
        }
        if from >= to {
            return;
        }
        let first = &tokens[from];
        let last = &tokens[to - 1];
        // "Father God" and "Lord God Almighty" are in prayers, not in casts.
        if matches!(
            &*self.words.text[last.word as usize],
            "god" | "almighty" | "christ" | "jesus"
        ) {
            return;
        }
        // "I" is a pronoun, and a single letter alone is an initial.
        if from + 1 == to && first.end - first.start < 2 {
            return;
        }
        let mut units = [0; 4];
        let mut count = 0;
        {
            // The Count of Monte Cristo is a count, called Monte Cristo.
            let mut at = from;
            if whole_with_of {
                at += 2;
                while at + 1 < to && self.words.is(tokens[at].word, kind::ARTICLE) {
                    at += 1;
                }
            }
            while at < to {
                let mut stop = at + 1;
                let is_saint =
                    |word: &str| matches!(word, "st" | "ste" | "saint" | "sainte" | "mac" | "mc");
                while stop < to
                    && (self.words.particles.contains(&tokens[stop - 1].word)
                        || is_saint(&self.words.text[tokens[stop - 1].word as usize]))
                {
                    stop += 1;
                }
                if count < units.len() {
                    units[count] = self.joined(&tokens[at..stop]);
                    count += 1;
                }
                at = stop;
            }
        }
        if tokens[from..to]
            .iter()
            .any(|token| self.words.is(token.word, kind::SITE) && token.capital && to - from > 1)
            && !whole_with_of
        {
            return;
        }
        let mut signs = 0;
        // "The island of Monte Cristo" is not the Count.
        if from >= 2
            && &*self.words.text[tokens[from - 1].word as usize] == "of"
            && self.words.is(tokens[from - 2].word, kind::SITE)
        {
            return;
        }
        if first.first && title_held.is_none() {
            signs |= sign::FIRST;
        }
        let before = |back: usize| {
            from.checked_sub(back)
                .map(|at| &tokens[at])
                .filter(|token| token.sentence == first.sentence)
        };
        // Back over a title and "poor", to what the name hangs on.
        let mut back = 1;
        while before(back).is_some_and(|token| {
            self.title_of(token).is_some() || self.words.is(token.word, kind::EPITHET)
        }) {
            back += 1;
        }
        if let Some(token) = before(back) {
            let close = token.after == After::Space;
            let word = token.word;
            if self.words.is(word, kind::SPEECH) && token.after != After::Other {
                signs |= sign::SPOKE;
            }
            if close && self.words.is(word, kind::KIN) {
                signs |= sign::KIN;
            }
            if self.words.is(word, kind::NAMING) {
                signs |= sign::NAMED;
            }
            if close && self.words.is(word, kind::WHERE) {
                signs |= sign::PLACE;
            }
            // "Paul of Tarsus".
            if close
                && title_held.is_none()
                && &*self.words.text[word as usize] == "of"
                && before(back + 1).is_some_and(|token| token.capital)
            {
                signs |= sign::PLACE;
            }
            if close && self.words.is(word, kind::TOWARDS) {
                signs |= sign::TOWARDS;
            }
            if close && self.words.is(word, kind::ARTICLE) && title_held.is_none() && !whole_with_of
            {
                signs |= sign::THING;
            }
            if token.after == After::Comma && first.speech && last.after != After::Space {
                signs |= sign::ADDRESSED;
            }
        }
        if first.first && first.speech && last.after == After::Comma {
            signs |= sign::ADDRESSED;
        }
        let next = |ahead: usize| {
            tokens
                .get(to - 1 + ahead)
                .filter(|token| token.sentence == first.sentence)
        };
        if let Some(token) = next(1) {
            let close = last.after == After::Space;
            let word = &*self.words.text[token.word as usize];
            if last.owns {
                if self.words.is(token.word, kind::OWNED | kind::LOOKS) {
                    signs |= sign::OWNED;
                }
            } else {
                if close && self.words.is(token.word, kind::SPEECH) {
                    signs |= sign::SPOKE;
                }
                if close && self.words.is(token.word, kind::ACT) {
                    signs |= sign::ACTED;
                }
                if matches!(word, "who" | "whose" | "whom") {
                    signs |= sign::WHO;
                }
            }
        }
        for ahead in 1..=9 {
            let Some(token) = next(ahead) else { break };
            if token.capital && !token.first {
                break;
            }
            if self.words.is(token.word, kind::HE) {
                signs |= sign::HE;
                break;
            }
            if self.words.is(token.word, kind::SHE) {
                signs |= sign::SHE;
                break;
            }
        }
        self.mentions.push(Mention {
            title: title_held,
            units,
            sentence: first.sentence,
            start: u32::try_from(first.start).unwrap_or(0),
            end: u32::try_from(last.end).unwrap_or(0),
            signs,
        });
    }

    /// Several words as one: "St. Clare". A "de" is left off, because the
    /// same man is called Morcerf and M. de Morcerf.
    fn joined(&mut self, tokens: &[Token]) -> u32 {
        let start = tokens
            .iter()
            .position(|token| !self.words.particles.contains(&token.word))
            .unwrap_or(0);
        let tokens = &tokens[start..];
        if let [only] = tokens {
            return only.word;
        }
        let word = tokens
            .iter()
            .map(|token| &*self.words.text[token.word as usize])
            .collect::<Vec<_>>()
            .join(" ");
        let number = self.words.number(&word);
        self.words.capital[number as usize] += 1;
        number
    }
}
